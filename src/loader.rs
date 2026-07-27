use std::{
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    thread::{self, JoinHandle},
};

use crate::{
    jamendo::{self, Track},
    mood::Mood,
};

pub struct LoadedMood {
    pub tracks: Vec<Track>,
    pub audio: Vec<u8>,
}

pub enum LoadRequest {
    Mood {
        generation: u64,
        mood: Mood,
        offset: usize,
    },
    Track {
        generation: u64,
        mood: Mood,
        index: usize,
        track: Track,
    },
}

pub enum LoadEvent {
    Mood {
        generation: u64,
        mood: Mood,
        result: Result<LoadedMood, jamendo::JamendoError>,
    },
    Track {
        generation: u64,
        mood: Mood,
        index: usize,
        track: Track,
        audio: Result<Vec<u8>, jamendo::JamendoError>,
    },
}

impl LoadEvent {
    pub fn is_current(&self, generation: u64, mood: Mood) -> bool {
        match self {
            Self::Mood {
                generation: event_generation,
                mood: event_mood,
                ..
            }
            | Self::Track {
                generation: event_generation,
                mood: event_mood,
                ..
            } => *event_generation == generation && *event_mood == mood,
        }
    }
}

pub struct Loader {
    mood_tx: Option<SyncSender<LoadRequest>>,
    track_tx: Option<SyncSender<LoadRequest>>,
    event_rx: Receiver<LoadEvent>,
    workers: Vec<JoinHandle<()>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmitError {
    Busy,
    Stopped,
}

impl Loader {
    pub fn spawn() -> Self {
        // Catalog/current-track work and speculative next-track downloads use
        // independent bounded lanes. A slow prefetch must never hold a mood
        // change behind an obsolete full-file download.
        let (mood_tx, mood_rx) = mpsc::sync_channel(1);
        let (track_tx, track_rx) = mpsc::sync_channel(1);
        let (event_tx, event_rx) = mpsc::sync_channel(4);
        let mood_events = event_tx.clone();
        let workers = vec![
            thread::spawn(move || worker(mood_rx, mood_events)),
            thread::spawn(move || worker(track_rx, event_tx)),
        ];
        Self {
            mood_tx: Some(mood_tx),
            track_tx: Some(track_tx),
            event_rx,
            workers,
        }
    }

    pub fn submit(&self, request: LoadRequest) -> Result<(), SubmitError> {
        let sender = match &request {
            LoadRequest::Mood { .. } => self.mood_tx.as_ref(),
            LoadRequest::Track { .. } => self.track_tx.as_ref(),
        };
        let Some(sender) = sender else {
            return Err(SubmitError::Stopped);
        };
        sender.try_send(request).map_err(|error| match error {
            TrySendError::Full(_) => SubmitError::Busy,
            TrySendError::Disconnected(_) => SubmitError::Stopped,
        })
    }

    pub fn try_recv(&self) -> Result<LoadEvent, TryRecvError> {
        self.event_rx.try_recv()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // Disconnect both sides before joining so a worker blocked on either
        // bounded channel wakes and exits.
        self.mood_tx.take();
        self.track_tx.take();
        let (_dummy_tx, dummy_rx) = mpsc::channel();
        let event_rx = std::mem::replace(&mut self.event_rx, dummy_rx);
        drop(event_rx);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn worker(request_rx: Receiver<LoadRequest>, event_tx: SyncSender<LoadEvent>) {
    let client = jamendo::Client::from_environment();
    while let Ok(request) = request_rx.recv() {
        if let Err(error) = &client {
            let event = error_event(
                request,
                jamendo::JamendoError::Unavailable(error.to_string()),
            );
            if event_tx.send(event).is_err() {
                return;
            }
            continue;
        }
        let client = match client.as_ref() {
            Ok(client) => client,
            Err(_) => continue,
        };
        let event = match request {
            LoadRequest::Mood {
                generation,
                mood,
                offset,
            } => {
                let result = client.tracks_for(mood, offset).and_then(|tracks| {
                    let first =
                        tracks
                            .first()
                            .ok_or_else(|| jamendo::JamendoError::EmptyResults {
                                mood: mood.name().to_owned(),
                                query: mood.search_tags().to_owned(),
                            })?;
                    let audio = client.download(first)?;
                    Ok(LoadedMood { tracks, audio })
                });
                LoadEvent::Mood {
                    generation,
                    mood,
                    result,
                }
            }
            LoadRequest::Track {
                generation,
                mood,
                index,
                track,
            } => {
                let audio = client.download(&track);
                LoadEvent::Track {
                    generation,
                    mood,
                    index,
                    track,
                    audio,
                }
            }
        };
        if event_tx.send(event).is_err() {
            return;
        }
    }
}

fn error_event(request: LoadRequest, error: jamendo::JamendoError) -> LoadEvent {
    match request {
        LoadRequest::Mood {
            generation, mood, ..
        } => LoadEvent::Mood {
            generation,
            mood,
            result: Err(error),
        },
        LoadRequest::Track {
            generation,
            mood,
            index,
            track,
        } => LoadEvent::Track {
            generation,
            mood,
            index,
            track,
            audio: Err(error),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{LoadEvent, LoadRequest, Loader};
    use crate::{jamendo::Track, mood::Mood};

    #[test]
    fn request_queue_is_bounded_and_non_blocking() {
        let (sender, _receiver) = std::sync::mpsc::sync_channel(1);
        let request = || LoadRequest::Mood {
            generation: 1,
            mood: Mood::Calm,
            offset: 0,
        };
        sender.try_send(request()).unwrap();
        assert!(matches!(
            sender.try_send(request()),
            Err(std::sync::mpsc::TrySendError::Full(_))
        ));
    }

    #[test]
    fn stale_generation_and_mood_events_are_rejected() {
        let event = LoadEvent::Mood {
            generation: 4,
            mood: Mood::Focused,
            result: Err(crate::jamendo::JamendoError::MissingClientId),
        };
        assert!(event.is_current(4, Mood::Focused));
        assert!(!event.is_current(3, Mood::Focused));
        assert!(!event.is_current(4, Mood::Calm));
    }

    #[test]
    fn mood_request_is_not_blocked_by_track_prefetch() {
        let (mood_tx, _mood_rx) = std::sync::mpsc::sync_channel(1);
        let (track_tx, _track_rx) = std::sync::mpsc::sync_channel(1);
        let (_event_tx, event_rx) = std::sync::mpsc::channel();
        let loader = Loader {
            mood_tx: Some(mood_tx),
            track_tx: Some(track_tx),
            event_rx,
            workers: Vec::new(),
        };
        loader
            .submit(LoadRequest::Track {
                generation: 1,
                mood: Mood::Calm,
                index: 1,
                track: Track {
                    id: "1".to_owned(),
                    name: "prefetch".to_owned(),
                    duration: 60,
                    artist_id: "artist".to_owned(),
                    artist_name: "artist".to_owned(),
                    audio: "https://example.invalid/audio".to_owned(),
                },
            })
            .unwrap();

        assert_eq!(
            loader.submit(LoadRequest::Mood {
                generation: 2,
                mood: Mood::Focused,
                offset: 0,
            }),
            Ok(())
        );
    }
}
