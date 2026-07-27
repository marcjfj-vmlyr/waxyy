use std::{
    io::Cursor,
    sync::{
        mpsc::{self, Receiver, SyncSender, TryRecvError},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
};

use image::{
    codecs::png::{CompressionType, FilterType, PngEncoder},
    ColorType, ImageEncoder,
};

use crate::{
    analysis::BAND_COUNT,
    mood::Mood,
    scene::{SceneData, SceneRenderer},
};

pub struct FrameRequest {
    pub mood: Mood,
    pub song: String,
    pub artist: String,
    pub bands: [f32; BAND_COUNT],
    pub spin: f32,
    pub needle_phase: f32,
    pub progress: f32,
    pub volume: f32,
    pub playing: bool,
}

pub struct CompletedFrame {
    pub png: Vec<u8>,
}

pub struct Worker {
    requests: Arc<Requests>,
    frame_rx: Receiver<Result<CompletedFrame, image::ImageError>>,
    thread: Option<JoinHandle<()>>,
}

struct Requests {
    state: Mutex<RequestState>,
    ready: Condvar,
}

struct RequestState {
    latest: Option<FrameRequest>,
    stopped: bool,
}

impl Requests {
    fn new() -> Self {
        Self {
            state: Mutex::new(RequestState {
                latest: None,
                stopped: false,
            }),
            ready: Condvar::new(),
        }
    }

    fn submit(&self, request: FrameRequest) -> bool {
        let mut state = self.state.lock().expect("frame request lock poisoned");
        if state.stopped {
            return false;
        }
        state.latest = Some(request);
        self.ready.notify_one();
        true
    }
}

impl Worker {
    pub fn spawn() -> Self {
        let requests = Arc::new(Requests::new());
        let (frame_tx, frame_rx) = mpsc::sync_channel(1);
        let worker_requests = Arc::clone(&requests);
        let thread = thread::spawn(move || render_frames(worker_requests, frame_tx));
        Self {
            requests,
            frame_rx,
            thread: Some(thread),
        }
    }

    pub fn submit(&self, request: FrameRequest) -> bool {
        self.requests.submit(request)
    }

    pub fn try_recv(&self) -> Result<Result<CompletedFrame, image::ImageError>, TryRecvError> {
        self.frame_rx.try_recv()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        {
            let mut state = self
                .requests
                .state
                .lock()
                .expect("frame request lock poisoned");
            state.latest = None;
            state.stopped = true;
            self.requests.ready.notify_one();
        }
        let (_dummy_tx, dummy_rx) = mpsc::channel();
        let frame_rx = std::mem::replace(&mut self.frame_rx, dummy_rx);
        drop(frame_rx);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn render_frames(
    requests: Arc<Requests>,
    frame_tx: SyncSender<Result<CompletedFrame, image::ImageError>>,
) {
    let mut renderer = SceneRenderer::new();
    loop {
        let request = {
            let mut state = requests.state.lock().expect("frame request lock poisoned");
            while state.latest.is_none() && !state.stopped {
                state = requests
                    .ready
                    .wait(state)
                    .expect("frame request lock poisoned while waiting");
            }
            if state.stopped {
                return;
            }
            state
                .latest
                .take()
                .expect("latest frame request disappeared")
        };
        let frame = renderer.render(&SceneData {
            mood: request.mood,
            song: &request.song,
            artist: &request.artist,
            bands: &request.bands,
            spin: request.spin,
            needle_phase: request.needle_phase,
            progress: request.progress,
            volume: request.volume,
            playing: request.playing,
        });
        let mut png = Cursor::new(Vec::new());
        let result = PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Sub)
            .write_image(
                frame.as_raw(),
                frame.width(),
                frame.height(),
                ColorType::Rgba8.into(),
            )
            .map(|()| CompletedFrame {
                png: png.into_inner(),
            });
        if frame_tx.send(result).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FrameRequest, Requests};
    use crate::{analysis::BAND_COUNT, mood::Mood};

    fn request() -> FrameRequest {
        FrameRequest {
            mood: Mood::Calm,
            song: "song".to_owned(),
            artist: "artist".to_owned(),
            bands: [0.0; BAND_COUNT],
            spin: 0.0,
            needle_phase: 0.0,
            progress: 0.5,
            volume: 0.7,
            playing: true,
        }
    }

    #[test]
    fn pending_frame_requests_are_bounded_and_latest_wins() {
        let requests = Requests::new();
        assert!(requests.submit(request()));
        let mut latest = request();
        latest.spin = 2.5;
        assert!(requests.submit(latest));
        let state = requests.state.lock().expect("frame request lock poisoned");
        assert_eq!(state.latest.as_ref().map(|request| request.spin), Some(2.5));
    }
}
