use std::{
    sync::{
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc, Condvar, Mutex,
    },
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
    mood_requests: Option<Arc<MoodRequests>>,
    track_tx: Option<SyncSender<LoadRequest>>,
    event_rx: Receiver<LoadEvent>,
    workers: Vec<JoinHandle<()>>,
}

struct MoodRequests {
    state: Mutex<MoodRequestState>,
    ready: Condvar,
}

struct MoodRequestState {
    latest: Option<LoadRequest>,
    stopped: bool,
}

const MOOD_WORKER_COUNT: usize = 2;

impl MoodRequests {
    fn new() -> Self {
        Self {
            state: Mutex::new(MoodRequestState {
                latest: None,
                stopped: false,
            }),
            ready: Condvar::new(),
        }
    }

    fn submit(&self, request: LoadRequest) -> Result<(), SubmitError> {
        let mut state = self.state.lock().expect("mood request lock poisoned");
        if state.stopped {
            return Err(SubmitError::Stopped);
        }
        state.latest = Some(request);
        self.ready.notify_one();
        Ok(())
    }

    fn receive(&self) -> Option<LoadRequest> {
        let mut state = self.state.lock().expect("mood request lock poisoned");
        while state.latest.is_none() && !state.stopped {
            state = self
                .ready
                .wait(state)
                .expect("mood request lock poisoned while waiting");
        }
        if state.stopped {
            return None;
        }
        state.latest.take()
    }

    fn stop(&self) {
        let mut state = self.state.lock().expect("mood request lock poisoned");
        state.latest = None;
        state.stopped = true;
        self.ready.notify_all();
    }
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
        let mood_requests = Arc::new(MoodRequests::new());
        let (track_tx, track_rx) = mpsc::sync_channel(1);
        let (event_tx, event_rx) = mpsc::sync_channel(4);
        // A catalog request also downloads its first stream. Keeping two
        // latest-wins workers means selecting another mood (or pressing retry)
        // is responsive even while an obsolete request is stuck in a network
        // timeout. The shared request slot keeps the work bounded.
        let mut workers = Vec::with_capacity(MOOD_WORKER_COUNT + 1);
        for _ in 0..MOOD_WORKER_COUNT {
            let mood_events = event_tx.clone();
            let worker_mood_requests = Arc::clone(&mood_requests);
            workers.push(thread::spawn(move || {
                mood_worker(worker_mood_requests, mood_events)
            }));
        }
        workers.push(thread::spawn(move || track_worker(track_rx, event_tx)));
        Self {
            mood_requests: Some(mood_requests),
            track_tx: Some(track_tx),
            event_rx,
            workers,
        }
    }

    pub fn submit(&self, request: LoadRequest) -> Result<(), SubmitError> {
        match request {
            request @ LoadRequest::Mood { .. } => self
                .mood_requests
                .as_ref()
                .ok_or(SubmitError::Stopped)?
                .submit(request),
            request @ LoadRequest::Track { .. } => self
                .track_tx
                .as_ref()
                .ok_or(SubmitError::Stopped)?
                .try_send(request)
                .map_err(|error| match error {
                    TrySendError::Full(_) => SubmitError::Busy,
                    TrySendError::Disconnected(_) => SubmitError::Stopped,
                }),
        }
    }

    pub fn try_recv(&self) -> Result<LoadEvent, TryRecvError> {
        self.event_rx.try_recv()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // Stop the latest-wins lane and disconnect the bounded track lane
        // before joining so both workers wake and exit.
        if let Some(requests) = self.mood_requests.take() {
            requests.stop();
        }
        self.track_tx.take();
        let (_dummy_tx, dummy_rx) = mpsc::channel();
        let event_rx = std::mem::replace(&mut self.event_rx, dummy_rx);
        drop(event_rx);
        for worker in self.workers.drain(..) {
            // A blocking HTTP request cannot be interrupted by std channels.
            // Joining it here would make Q/Esc hang for the request timeout;
            // detached unfinished workers end with the process instead.
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

fn mood_worker(requests: Arc<MoodRequests>, event_tx: SyncSender<LoadEvent>) {
    let client = jamendo::Client::from_environment();
    while let Some(request) = requests.receive() {
        if event_tx.send(load(&client, request)).is_err() {
            return;
        }
    }
}

fn track_worker(request_rx: Receiver<LoadRequest>, event_tx: SyncSender<LoadEvent>) {
    let client = jamendo::Client::from_environment();
    while let Ok(request) = request_rx.recv() {
        if event_tx.send(load(&client, request)).is_err() {
            return;
        }
    }
}

fn load(
    client: &Result<jamendo::Client, jamendo::JamendoError>,
    request: LoadRequest,
) -> LoadEvent {
    if let Err(error) = client {
        return error_event(
            request,
            jamendo::JamendoError::Unavailable(error.to_string()),
        );
    }
    let client = client
        .as_ref()
        .expect("checked Jamendo initialization immediately above");
    match request {
        LoadRequest::Mood {
            generation,
            mood,
            offset,
        } => {
            let result = client.tracks_for(mood, offset).and_then(|tracks| {
                let first = tracks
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
    use std::sync::Arc;

    use super::{LoadEvent, LoadRequest, Loader, MoodRequests};
    use crate::{jamendo::Track, mood::Mood};

    #[test]
    fn track_request_queue_is_bounded_and_non_blocking() {
        let (sender, _receiver) = std::sync::mpsc::sync_channel(1);
        let request = || LoadRequest::Track {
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
        let mood_requests = Arc::new(MoodRequests::new());
        let (track_tx, _track_rx) = std::sync::mpsc::sync_channel(1);
        let (_event_tx, event_rx) = std::sync::mpsc::channel();
        let loader = Loader {
            mood_requests: Some(mood_requests),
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

    #[test]
    fn reported_regression_latest_mood_request_replaces_obsolete_pending_request() {
        let mood_requests = Arc::new(MoodRequests::new());
        let (track_tx, _track_rx) = std::sync::mpsc::sync_channel(1);
        let (_event_tx, event_rx) = std::sync::mpsc::channel();
        let loader = Loader {
            mood_requests: Some(Arc::clone(&mood_requests)),
            track_tx: Some(track_tx),
            event_rx,
            workers: Vec::new(),
        };
        loader
            .submit(LoadRequest::Mood {
                generation: 2,
                mood: Mood::Focused,
                offset: 0,
            })
            .unwrap();

        assert_eq!(
            loader.submit(LoadRequest::Mood {
                generation: 3,
                mood: Mood::Energetic,
                offset: 0,
            }),
            Ok(()),
            "a newer mood selection was discarded while an obsolete request was pending"
        );
        let state = mood_requests
            .state
            .lock()
            .expect("mood request lock poisoned");
        assert!(matches!(
            state.latest,
            Some(LoadRequest::Mood {
                generation: 3,
                mood: Mood::Energetic,
                ..
            })
        ));
    }
}
