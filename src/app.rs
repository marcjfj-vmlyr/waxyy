use std::{
    fmt,
    time::{Duration, Instant},
};

use crate::{
    analysis::{Analyzer, SampleTap, BAND_COUNT},
    audio::AudioEngine,
    discovery::Discovery,
    frame::{FrameRequest, Worker as FrameWorker},
    jamendo::Track,
    kitty,
    loader::{LoadEvent, LoadRequest, Loader, SubmitError},
    mood::Mood,
    scene::{self, render_scene, SceneData},
};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, MouseButton,
        MouseEvent, MouseEventKind,
    },
    execute,
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    widgets::Paragraph,
    DefaultTerminal, Frame,
};

pub const FRAME_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Debug)]
pub enum AppError {
    Io(std::io::Error),
    Image(image::ImageError),
    ParseFloat(std::num::ParseFloatError),
    Usage(&'static str),
}

impl fmt::Display for AppError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "terminal I/O failed: {error}"),
            Self::Image(error) => write!(formatter, "image operation failed: {error}"),
            Self::ParseFloat(error) => write!(formatter, "invalid preview value: {error}"),
            Self::Usage(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<image::ImageError> for AppError {
    fn from(error: image::ImageError) -> Self {
        Self::Image(error)
    }
}

impl From<std::num::ParseFloatError> for AppError {
    fn from(error: std::num::ParseFloatError) -> Self {
        Self::ParseFloat(error)
    }
}

pub fn main_entry() -> Result<(), AppError> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.get(1).is_some_and(|arg| arg == "--render-preview") {
        let output = args.get(2).ok_or(AppError::Usage(
            "usage: waxyy --render-preview <output.png> [spin]",
        ))?;
        let spin = args
            .get(3)
            .and_then(|value| value.to_str())
            .map(str::parse::<f32>)
            .transpose()?
            .unwrap_or(0.75);
        let bands = std::array::from_fn(|index| {
            ((index as f32 * 1.71).sin() * 0.34 + 0.56).clamp(0.08, 1.0)
        });
        render_scene(SceneData {
            mood: Mood::Calm,
            song: "A Place Beyond the Pines",
            artist: "waxyy preview",
            bands: &bands,
            spin,
            needle_phase: spin,
            progress: 0.5,
            volume: 0.72,
            playing: true,
        })
        .save(output)?;
        return Ok(());
    }

    let mut terminal = ratatui::init();
    let _cleanup = TerminalCleanup;
    execute!(std::io::stdout(), EnableMouseCapture)?;
    run(&mut terminal)
}

struct TerminalCleanup;

impl Drop for TerminalCleanup {
    fn drop(&mut self) {
        let _ = execute!(std::io::stdout(), DisableMouseCapture);
        ratatui::restore();
    }
}

struct App {
    mood: Mood,
    playing: bool,
    volume: f32,
    progress: f32,
    spin: f32,
    needle_phase: f32,
    quit: bool,
    last_tick: Instant,
    last_render: Instant,
    image_rect: Rect,
    audio: Option<AudioEngine>,
    silent_tap: SampleTap,
    analyzer: Analyzer,
    bands: [f32; BAND_COUNT],
    loader: Loader,
    playlist: Vec<Track>,
    track_index: usize,
    current: Option<Track>,
    queued: Option<(usize, Track, Vec<u8>)>,
    prefetching: bool,
    advance_when_queued: bool,
    discovery: Discovery,
    load_generation: u64,
    loading: bool,
    status: String,
    dragging_volume: bool,
    static_dirty: bool,
    frame_worker: FrameWorker,
    kitty_renderer: kitty::Renderer,
}

fn run(terminal: &mut DefaultTerminal) -> Result<(), AppError> {
    let terminal_area = terminal.size()?;
    let image_rect = kitty_rect(terminal_area.into());
    let bands = [0.0; BAND_COUNT];
    let loader = Loader::spawn();
    let audio = AudioEngine::open();
    let status = audio
        .as_ref()
        .map(|_| "LOADING CALM".to_owned())
        .unwrap_or_else(|error| error.to_string());
    let discovery = Discovery::load();
    let initial_offset = discovery.offset();
    let mut app = App {
        mood: Mood::Calm,
        playing: true,
        volume: 0.72,
        progress: 0.0,
        spin: 0.0,
        needle_phase: 0.0,
        quit: false,
        last_tick: Instant::now(),
        last_render: Instant::now() - Duration::from_secs(1),
        image_rect,
        audio: audio.ok(),
        silent_tap: SampleTap::new(),
        analyzer: Analyzer::new(),
        bands,
        loader,
        playlist: Vec::new(),
        track_index: 0,
        current: None,
        queued: None,
        prefetching: false,
        advance_when_queued: false,
        discovery,
        load_generation: 1,
        loading: true,
        status,
        dragging_volume: false,
        static_dirty: false,
        frame_worker: FrameWorker::spawn(),
        kitty_renderer: kitty::Renderer::new(),
    };
    if let Err(error) = app.loader.submit(LoadRequest::Mood {
        generation: app.load_generation,
        mood: Mood::Calm,
        offset: initial_offset,
    }) {
        app.loading = false;
        app.status = load_submit_status(error).to_owned();
    }

    while !app.quit {
        app.tick();
        terminal.draw(|frame| ui(frame, &app))?;
        app.render_kitty()?;
        if event::poll(Duration::from_millis(5))? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    app.key(key.code);
                }
                Event::Mouse(mouse) => app.mouse(mouse),
                Event::Resize(width, height) => {
                    app.image_rect = kitty_rect(Rect::new(0, 0, width, height));
                    app.static_dirty = true;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

impl App {
    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        self.receive_loaded();

        let motion = if self.playing { 1.0 } else { 0.0 };
        // A 33 RPM platter completes one revolution in roughly 1.82 seconds.
        self.spin = (self.spin + dt * 3.45 * motion).rem_euclid(std::f32::consts::TAU);
        self.needle_phase =
            (self.needle_phase + dt * 0.9 * motion).rem_euclid(std::f32::consts::TAU);

        if let Some(audio) = &self.audio {
            audio.set_speed(1.0);
            audio.set_volume(self.volume);
            audio.set_playing(self.playing);
            if let Some(track) = &self.current {
                self.progress =
                    (audio.position().as_secs_f32() / track.duration.max(1) as f32).clamp(0.0, 1.0);
            }
            self.bands = self
                .analyzer
                .update(audio.tap(), audio.sample_rate(), dt.max(0.001));
            if !self.loading && self.current.is_some() && audio.empty() {
                self.skip_new();
            }
        } else {
            self.bands = self
                .analyzer
                .update(&self.silent_tap, 44_100, dt.max(0.001));
        }
    }

    fn key(&mut self, key: KeyCode) {
        self.static_dirty = true;
        match key {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char(' ') => self.playing = !self.playing,
            KeyCode::Char('m') => self.select_mood(self.mood.next(1)),
            KeyCode::Char(c @ '1'..='5') => {
                self.select_mood(Mood::ALL[(c as u8 - b'1') as usize]);
            }
            KeyCode::Left | KeyCode::Right => self.skip_new(),
            KeyCode::Up => self.volume = (self.volume + 0.05).min(1.0),
            KeyCode::Down => self.volume = (self.volume - 0.05).max(0.0),
            _ => {}
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let (x, y) = self.design_position(mouse.column, mouse.row);
                self.dragging_volume =
                    (1040.0..=1170.0).contains(&x) && (880.0..=1010.0).contains(&y);
                if self.dragging_volume {
                    self.set_volume_at(y);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging_volume => {
                let (_, y) = self.design_position(mouse.column, mouse.row);
                self.set_volume_at(y);
            }
            MouseEventKind::Up(MouseButton::Left) => self.dragging_volume = false,
            MouseEventKind::ScrollUp => {
                self.volume = (self.volume + 0.03).min(1.0);
                self.static_dirty = true;
            }
            MouseEventKind::ScrollDown => {
                self.volume = (self.volume - 0.03).max(0.0);
                self.static_dirty = true;
            }
            _ => {}
        }
    }

    fn design_position(&self, column: u16, row: u16) -> (f32, f32) {
        (
            (column as f32 + 0.5 - self.image_rect.x as f32) / self.image_rect.width.max(1) as f32
                * scene::WIDTH as f32,
            (row as f32 + 0.5 - self.image_rect.y as f32) / self.image_rect.height.max(1) as f32
                * scene::HEIGHT as f32,
        )
    }

    fn set_volume_at(&mut self, y: f32) {
        self.volume = (1.0 - (y - 904.0) / 93.0).clamp(0.0, 1.0);
        self.static_dirty = true;
    }

    fn select_mood(&mut self, mood: Mood) {
        if self.loading && mood == self.mood {
            return;
        }
        self.mood = mood;
        self.load_generation = self.load_generation.wrapping_add(1);
        self.loading = true;
        self.queued = None;
        self.prefetching = false;
        self.advance_when_queued = false;
        self.status = format!("FINDING {} RECORDS", mood.name());
        if let Err(error) = self.loader.submit(LoadRequest::Mood {
            generation: self.load_generation,
            mood,
            offset: self.discovery.offset(),
        }) {
            self.loading = false;
            self.status = load_submit_status(error).to_owned();
        }
    }

    fn skip_new(&mut self) {
        if let Some((index, track, audio)) = self.queued.take() {
            self.track_index = index;
            self.start_track(track, audio);
            self.prefetch_next();
        } else if self.prefetching {
            self.advance_when_queued = true;
            self.status = "NEXT RECORD IS ON THE SLIPMAT".to_owned();
        } else {
            self.prefetch_next();
            self.advance_when_queued = true;
        }
    }

    fn receive_loaded(&mut self) {
        while let Ok(event) = self.loader.try_recv() {
            if !event.is_current(self.load_generation, self.mood) {
                continue;
            }
            match event {
                LoadEvent::Mood {
                    result: Ok(loaded), ..
                } => {
                    self.playlist = loaded.tracks;
                    self.track_index = 0;
                    let Some(track) = self.playlist.first().cloned() else {
                        self.loading = false;
                        self.status = "JAMENDO RETURNED NO RECORDS".to_owned();
                        continue;
                    };
                    if !self.discovery.accepts(&track) {
                        self.loading = false;
                        self.advance_when_queued = true;
                        self.prefetch_next();
                    } else {
                        self.start_track(track, loaded.audio);
                        self.prefetch_next();
                    }
                }
                LoadEvent::Mood {
                    result: Err(error), ..
                } => {
                    self.loading = false;
                    self.status = error.to_string();
                    self.static_dirty = true;
                }
                LoadEvent::Track {
                    index,
                    track,
                    audio: Ok(bytes),
                    ..
                } => {
                    self.prefetching = false;
                    if self.advance_when_queued {
                        self.advance_when_queued = false;
                        self.track_index = index;
                        self.start_track(track, bytes);
                        self.prefetch_next();
                    } else {
                        self.queued = Some((index, track, bytes));
                        self.status = "NEXT RECORD QUEUED".to_owned();
                    }
                }
                LoadEvent::Track {
                    audio: Err(error), ..
                } => {
                    self.prefetching = false;
                    self.loading = false;
                    self.status = error.to_string();
                    self.static_dirty = true;
                }
            }
        }
    }

    fn start_track(&mut self, track: Track, bytes: Vec<u8>) {
        self.discovery.record(&track);
        let history_warning = self.discovery.take_persistence_error();
        if let Some(audio) = &mut self.audio {
            match audio.load(bytes, self.mood) {
                Ok(()) => {
                    audio.set_volume(self.volume);
                    audio.set_speed(1.0);
                    audio.set_playing(self.playing);
                    self.current = Some(track);
                    self.progress = 0.0;
                    self.loading = false;
                    self.status =
                        history_warning.unwrap_or_else(|| self.mood.subtitle().to_owned());
                }
                Err(error) => {
                    self.loading = false;
                    self.status = error.to_string();
                }
            }
        } else {
            self.current = Some(track);
            self.loading = false;
            if let Some(warning) = history_warning {
                self.status = warning;
            }
        }
    }

    fn prefetch_next(&mut self) {
        if self.prefetching || self.queued.is_some() {
            return;
        }
        let candidate = self
            .discovery
            .next(&self.playlist, self.track_index.saturating_add(1));
        let Some((index, track)) = candidate else {
            self.refill_discovery();
            return;
        };
        self.prefetching = true;
        if let Err(error) = self.loader.submit(LoadRequest::Track {
            generation: self.load_generation,
            mood: self.mood,
            index,
            track,
        }) {
            self.prefetching = false;
            self.status = load_submit_status(error).to_owned();
        }
    }

    fn refill_discovery(&mut self) {
        self.load_generation = self.load_generation.wrapping_add(1);
        let offset = self.discovery.advance_window();
        self.loading = true;
        self.status = format!("FINDING FRESH {} RECORDS", self.mood.name());
        if let Err(error) = self.loader.submit(LoadRequest::Mood {
            generation: self.load_generation,
            mood: self.mood,
            offset,
        }) {
            self.loading = false;
            self.status = load_submit_status(error).to_owned();
        }
    }

    fn render_kitty(&mut self) -> std::io::Result<()> {
        while let Ok(result) = self.frame_worker.try_recv() {
            match result {
                Ok(frame) => self
                    .kitty_renderer
                    .display_png(&frame.png, self.image_rect)?,
                Err(error) => self.status = format!("FRAME ENCODING FAILED: {error}"),
            }
        }
        if self.last_render.elapsed() < FRAME_INTERVAL {
            return Ok(());
        }
        if self.current.is_none() && !self.loading && !self.static_dirty {
            return Ok(());
        }
        self.last_render = Instant::now();
        let (song, artist) = self
            .current
            .as_ref()
            .map(|track| (track.name.as_str(), track.artist_name.as_str()))
            .unwrap_or(("Finding a record...", "Jamendo"));
        let request = FrameRequest {
            mood: self.mood,
            song: song.to_owned(),
            artist: artist.to_owned(),
            bands: self.bands,
            spin: self.spin,
            needle_phase: self.needle_phase,
            progress: self.progress,
            volume: self.volume,
            playing: self.playing,
        };
        if self.frame_worker.submit(request) {
            self.static_dirty = false;
        } else {
            self.status = "FRAME WORKER STOPPED".to_owned();
        }
        Ok(())
    }
}

fn load_submit_status(error: SubmitError) -> &'static str {
    match error {
        SubmitError::Busy => "JAMENDO WORKER BUSY",
        SubmitError::Stopped => "JAMENDO WORKER STOPPED",
    }
}

fn kitty_rect(area: Rect) -> Rect {
    let image_area = Rect::new(0, 0, area.width, area.height.saturating_sub(1));
    // Kitty computes the unconstrained axis from the real font metrics. The
    // estimate is used only to choose the limiting axis and center the placement.
    let cell_aspect = 0.5_f32;
    let available_aspect = image_area.width as f32 * cell_aspect / image_area.height.max(1) as f32;
    let image_aspect = scene::WIDTH as f32 / scene::HEIGHT as f32;
    let (width, height) = if available_aspect <= image_aspect {
        let width = image_area.width;
        let height = (width as f32 * cell_aspect / image_aspect).ceil().max(1.0) as u16;
        (width, height.min(image_area.height))
    } else {
        let height = image_area.height;
        let width = (height as f32 * image_aspect / cell_aspect).ceil().max(1.0) as u16;
        (width.min(image_area.width), height)
    };
    Rect::new(
        image_area.width.saturating_sub(width) / 2,
        image_area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

fn ui(frame: &mut Frame<'_>, _app: &App) {
    let [_image_area, help_area] =
        Layout::vertical([Constraint::Min(12), Constraint::Length(1)]).areas(frame.area());
    frame.render_widget(
        Paragraph::new(" 1-5 mood   space play/pause   ←/→ discover next   ↑/↓ volume   q quit ")
            .style(Style::default().fg(Color::Rgb(196, 216, 217))),
        help_area,
    );
}
