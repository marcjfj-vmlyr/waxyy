use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::jamendo::Track;
use crate::storage::write_atomically;

const TRACK_HISTORY_LIMIT: usize = 500;
const ARTIST_COOLDOWN: usize = 12;
const PAGE_SIZE: usize = 50;
const WINDOW_SPAN: usize = 500;

pub struct Discovery {
    track_history: VecDeque<String>,
    seen_tracks: HashSet<String>,
    artist_history: VecDeque<String>,
    recent_artists: HashSet<String>,
    offset: usize,
    history_path: Option<PathBuf>,
    persistence_error: Option<String>,
}

impl Discovery {
    pub fn load() -> Self {
        let history_path = history_path();
        let track_history = history_path
            .as_ref()
            .and_then(|path| fs::read_to_string(path).ok())
            .map(|contents| {
                contents
                    .lines()
                    .filter(|line| !line.is_empty())
                    .take(TRACK_HISTORY_LIMIT)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        Self::from_history(track_history, history_path)
    }

    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn advance_window(&mut self) -> usize {
        self.offset = (self.offset + PAGE_SIZE) % WINDOW_SPAN;
        self.offset
    }

    pub fn record(&mut self, track: &Track) {
        if self.seen_tracks.insert(track.id.clone()) {
            self.track_history.push_front(track.id.clone());
            while self.track_history.len() > TRACK_HISTORY_LIMIT {
                if let Some(id) = self.track_history.pop_back() {
                    self.seen_tracks.remove(&id);
                }
            }
            self.persist();
        }

        if self.recent_artists.insert(track.artist_id.clone()) {
            self.artist_history.push_front(track.artist_id.clone());
            while self.artist_history.len() > ARTIST_COOLDOWN {
                if let Some(id) = self.artist_history.pop_back() {
                    self.recent_artists.remove(&id);
                }
            }
        }
    }

    pub fn take_persistence_error(&mut self) -> Option<String> {
        self.persistence_error.take()
    }

    pub fn accepts(&self, track: &Track) -> bool {
        !self.seen_tracks.contains(&track.id) && !self.recent_artists.contains(&track.artist_id)
    }

    pub fn next(&self, playlist: &[Track], start: usize) -> Option<(usize, Track)> {
        playlist
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, track)| self.accepts(track))
            .map(|(index, track)| (index, track.clone()))
    }

    fn from_history(track_history: VecDeque<String>, history_path: Option<PathBuf>) -> Self {
        let seen_tracks = track_history.iter().cloned().collect();
        let offset = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| {
                duration.as_secs() as usize / 60 % 10 * PAGE_SIZE
            });
        Self {
            track_history,
            seen_tracks,
            artist_history: VecDeque::new(),
            recent_artists: HashSet::new(),
            offset,
            history_path,
            persistence_error: None,
        }
    }

    fn persist(&mut self) {
        let Some(path) = &self.history_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                self.persistence_error = Some(format!("Discovery history directory: {error}"));
                return;
            }
        }
        let contents = self
            .track_history
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        if let Err(error) = write_atomically(path, &contents) {
            self.persistence_error = Some(format!("Discovery history: {error}"));
        }
    }
}

fn history_path() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .map(|state| state.join("waxyy/history"))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::{Discovery, ARTIST_COOLDOWN, TRACK_HISTORY_LIMIT};
    use crate::jamendo::Track;

    fn track(id: usize, artist: usize) -> Track {
        Track {
            id: id.to_string(),
            name: format!("track {id}"),
            duration: 180,
            artist_id: artist.to_string(),
            artist_name: format!("artist {artist}"),
            audio: "https://example.invalid/audio".to_owned(),
        }
    }

    fn memory_only() -> Discovery {
        Discovery::from_history(VecDeque::new(), None)
    }

    #[test]
    fn rejects_heard_tracks_and_recent_artists() {
        let mut discovery = memory_only();
        discovery.record(&track(1, 10));
        assert!(!discovery.accepts(&track(1, 20)));
        assert!(!discovery.accepts(&track(2, 10)));
        assert!(discovery.accepts(&track(2, 20)));
    }

    #[test]
    fn track_history_is_bounded_but_long_lived() {
        let mut discovery = memory_only();
        for id in 0..TRACK_HISTORY_LIMIT + 1 {
            discovery.record(&track(id, id));
        }
        assert!(discovery.accepts(&track(0, 10_000)));
        assert!(!discovery.accepts(&track(TRACK_HISTORY_LIMIT, 10_000)));
    }

    #[test]
    fn artist_cooldown_relaxes_before_track_history() {
        let mut discovery = memory_only();
        discovery.record(&track(1, 1));
        for id in 2..=ARTIST_COOLDOWN + 1 {
            discovery.record(&track(id, id));
        }
        assert!(!discovery.accepts(&track(1, 10_000)));
        assert!(discovery.accepts(&track(10_000, 1)));
    }
}
