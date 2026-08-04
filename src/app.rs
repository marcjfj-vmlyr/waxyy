use std::{
    collections::VecDeque,
    fmt,
    sync::Arc,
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
    preferences::Preferences,
    scene::{self, render_scene, SceneData},
};
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, MouseButton,
        MouseEvent, MouseEventKind,
    },
    execute, terminal,
};
use ratatui::{
    layout::{Constraint, Layout, Rect},
    style::{Color, Style},
    widgets::Paragraph,
    DefaultTerminal, Frame,
};

pub const FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(50);
const PLATTER_RADIANS_PER_SECOND: f32 = std::f32::consts::TAU * 5.0 / 9.0;
const BACKSTACK_LIMIT: usize = 20;
const BACKSTACK_BYTE_LIMIT: usize = 48 * 1024 * 1024;
const MIN_TERMINAL_WIDTH: u16 = 40;
const MIN_TERMINAL_HEIGHT: u16 = 16;
const HELP: &str = "waxyy — a mood-driven pixel-art record player

USAGE:
    waxyy
    waxyy --render-preview <output.png> [spin] [progress] [volume] [mood]

CONTROLS:
    1-5     select mood
    M       cycle moods
    Space   play/pause
    Left/Right  seek 10 seconds
    N/Enter next unheard record
    B       previous record
    Up/Down adjust volume
    R       retry the current mood catalog
    Q/Esc   quit

WAXYY needs Kitty graphics for the interactive player. Set JAMENDO_CLIENT_ID
in your environment or .env to use the catalog.";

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
    if args
        .get(1)
        .is_some_and(|arg| arg == "--help" || arg == "-h")
    {
        println!("{HELP}");
        return Ok(());
    }
    if args.get(1).is_some_and(|arg| arg == "--render-preview") {
        let output = args.get(2).ok_or(AppError::Usage(
            "usage: waxyy --render-preview <output.png> [spin] [progress] [volume] [mood]",
        ))?;
        let preview_value =
            |index: usize, fallback: f32| -> Result<f32, std::num::ParseFloatError> {
                args.get(index)
                    .and_then(|value| value.to_str())
                    .map(str::parse::<f32>)
                    .transpose()
                    .map(|value| value.unwrap_or(fallback))
            };
        let spin = preview_value(3, 0.75)?;
        let progress = preview_value(4, 0.5)?.clamp(0.0, 1.0);
        let volume = preview_value(5, 0.75)?.clamp(0.0, 1.0);
        let mood_index = (preview_value(6, 1.0)?.round() as usize).clamp(1, 5) - 1;
        let mood = Mood::ALL[mood_index];
        let bands = std::array::from_fn(|index| {
            ((index as f32 * 1.71).sin() * 0.34 + 0.56).clamp(0.08, 1.0)
        });
        render_scene(SceneData {
            mood,
            song: "A Place Beyond the Pines",
            artist: "waxyy preview",
            bands: &bands,
            spin,
            progress,
            volume,
            playing: true,
        })
        .save(output)?;
        return Ok(());
    }
    if args.get(1).is_some() {
        return Err(AppError::Usage("unknown option; run waxyy --help"));
    }
    if !is_kitty_terminal() {
        return Err(AppError::Usage(
            "waxyy's interactive player needs Kitty graphics (Kitty, Ghostty, or WezTerm); use --render-preview for a PNG export",
        ));
    }
    let (width, height) = terminal::size()?;
    if !terminal_size_supported(width, height) {
        return Err(AppError::Usage(
            "waxyy needs a terminal at least 40 columns by 16 rows",
        ));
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
    preferences: Preferences,
    progress: f32,
    spin: f32,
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
    current_audio: Option<Arc<[u8]>>,
    history: PlaybackHistory,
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
    let preferences = Preferences::load();
    let mood = preferences.mood();
    let volume = preferences.volume();
    let loader = Loader::spawn();
    let audio = AudioEngine::open();
    let status = audio
        .as_ref()
        .map(|_| format!("LOADING {}", mood.name()))
        .unwrap_or_else(|error| error.to_string());
    let discovery = Discovery::load();
    let initial_offset = discovery.offset();
    let mut app = App {
        mood,
        playing: true,
        volume,
        preferences,
        progress: 0.0,
        spin: 0.0,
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
        current_audio: None,
        history: PlaybackHistory::default(),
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
        mood,
        offset: initial_offset,
    }) {
        app.loading = false;
        app.status = load_submit_status(error).to_owned();
    }

    // Ratatui only owns the one-line footer; the full scene is streamed by
    // Kitty independently. Redrawing that footer on every 5 ms input poll
    // wastes terminal bandwidth and can make the image transport jitter.
    let mut displayed_footer = String::new();
    while !app.quit {
        app.tick();
        let footer = footer_for(&app, terminal.size()?.width as usize);
        if footer != displayed_footer {
            terminal.draw(|frame| ui(frame, &app))?;
            displayed_footer = footer;
        }
        app.render_kitty()?;
        if event::poll(app.event_poll_timeout())? {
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
        // Exactly 33⅓ RPM: one revolution every 1.8 seconds.
        self.spin = (self.spin + dt * PLATTER_RADIANS_PER_SECOND * motion)
            .rem_euclid(std::f32::consts::TAU);

        if let Some(audio) = &self.audio {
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

    fn event_poll_timeout(&self) -> Duration {
        if self.playing && (self.current.is_some() || self.loading) {
            FRAME_INTERVAL
                .saturating_sub(self.last_render.elapsed())
                .max(Duration::from_millis(1))
        } else {
            IDLE_POLL_INTERVAL
        }
    }

    fn key(&mut self, key: KeyCode) {
        self.static_dirty = true;
        match key {
            KeyCode::Char('q' | 'Q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char(' ') => self.toggle_playback(),
            KeyCode::Char('m' | 'M') => self.select_mood(self.mood.next(1)),
            KeyCode::Char('r' | 'R') => self.retry(),
            KeyCode::Char(c @ '1'..='5') => {
                self.select_mood(Mood::ALL[(c as u8 - b'1') as usize]);
            }
            KeyCode::Char('n' | 'N') | KeyCode::Enter => self.skip_new(),
            KeyCode::Char('b' | 'B') => self.previous_track(),
            KeyCode::Left => self.seek_by(-10),
            KeyCode::Right => self.seek_by(10),
            KeyCode::Up => {
                self.adjust_volume(1);
                self.persist_preferences();
            }
            KeyCode::Down => {
                self.adjust_volume(-1);
                self.persist_preferences();
            }
            _ => {}
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let (x, y) = self.design_position(mouse.column, mouse.row);
                if let Some(volume) = scene::volume_at_design_position(x, y) {
                    self.dragging_volume = true;
                    self.set_volume(volume);
                } else {
                    self.dragging_volume = false;
                    if scene::record_at_design_position(x, y) {
                        self.toggle_playback();
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging_volume => {
                let (_, y) = self.design_position(mouse.column, mouse.row);
                if let Some(volume) = scene::volume_at_design_y(y) {
                    self.set_volume(volume);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if self.dragging_volume {
                    self.persist_preferences();
                }
                self.dragging_volume = false;
            }
            MouseEventKind::ScrollUp => {
                self.adjust_volume(1);
                self.persist_preferences();
                self.static_dirty = true;
            }
            MouseEventKind::ScrollDown => {
                self.adjust_volume(-1);
                self.persist_preferences();
                self.static_dirty = true;
            }
            _ => {}
        }
    }

    fn adjust_volume(&mut self, direction: i32) {
        let level = scene::volume_level(self.volume) as i32;
        let next = (level + direction).clamp(0, scene::VOLUME_TICKS.len() as i32 - 1) as usize;
        self.set_volume(scene::volume_for_level(next));
    }

    fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(audio) = &self.audio {
            audio.set_volume(self.volume);
        }
        self.static_dirty = true;
    }

    fn toggle_playback(&mut self) {
        self.playing = !self.playing;
        if let Some(audio) = &self.audio {
            audio.set_playing(self.playing);
        }
        self.status = if self.playing {
            "PLAYING".to_owned()
        } else {
            "PAUSED".to_owned()
        };
        self.static_dirty = true;
    }

    fn persist_preferences(&mut self) {
        if let Err(error) = self.preferences.save(self.mood, self.volume) {
            self.status = error;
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

    fn select_mood(&mut self, mood: Mood) {
        if self.loading && mood == self.mood {
            return;
        }
        self.mood = mood;
        self.persist_preferences();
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

    fn retry(&mut self) {
        self.load_generation = self.load_generation.wrapping_add(1);
        self.loading = true;
        self.queued = None;
        self.prefetching = false;
        self.advance_when_queued = false;
        self.status = format!("RETRYING {} CATALOG", self.mood.name());
        if let Err(error) = self.loader.submit(LoadRequest::Mood {
            generation: self.load_generation,
            mood: self.mood,
            offset: self.discovery.offset(),
        }) {
            self.loading = false;
            self.status = load_submit_status(error).to_owned();
        }
    }

    fn seek_by(&mut self, seconds: i64) {
        let Some(track) = &self.current else {
            self.status = "LOAD A RECORD BEFORE SEEKING".to_owned();
            return;
        };
        let Some(audio) = &mut self.audio else {
            self.status = "AUDIO OUTPUT UNAVAILABLE".to_owned();
            return;
        };
        let duration = Duration::from_secs(track.duration.max(1));
        let current = audio.position();
        let target = if seconds.is_negative() {
            current.saturating_sub(Duration::from_secs(seconds.unsigned_abs()))
        } else {
            current
                .saturating_add(Duration::from_secs(seconds as u64))
                .min(duration)
        };
        match audio.seek(target, self.mood) {
            Ok(()) => {
                audio.set_volume(self.volume);
                audio.set_playing(self.playing);
                self.progress = target.as_secs_f32() / duration.as_secs_f32();
                self.status = format!(
                    "SEEK {} / {}",
                    format_duration(target),
                    format_duration(duration)
                );
            }
            Err(error) => self.status = format!("SEEK FAILED: {error}"),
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

    fn previous_track(&mut self) {
        let Some((index, track, audio)) = self.history.pop() else {
            self.status = "NO PREVIOUS RECORD IN THIS SESSION".to_owned();
            return;
        };
        // A queued stream belongs to the record we are leaving. Ignore it and
        // start the correct successor for the restored position instead.
        self.load_generation = self.load_generation.wrapping_add(1);
        self.queued = None;
        self.prefetching = false;
        self.advance_when_queued = false;
        self.track_index = index;
        self.start_cached_track(track, audio);
        self.prefetch_next();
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
                    self.status = retry_status(error);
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
                    index,
                    track,
                    audio: Err(error),
                    ..
                } => {
                    self.prefetching = false;
                    self.track_index = index;
                    self.status = format!("SKIPPED {} ({error}) — FINDING ANOTHER", track.name);
                    self.prefetch_next();
                    self.static_dirty = true;
                }
            }
        }
    }

    fn start_track(&mut self, track: Track, bytes: Vec<u8>) {
        self.start_cached_track(track, bytes.into());
    }

    fn start_cached_track(&mut self, track: Track, bytes: Arc<[u8]>) {
        if let Some(audio) = &mut self.audio {
            if let Err(error) = audio.load_shared(Arc::clone(&bytes), self.mood) {
                self.loading = false;
                self.status = retry_status(error);
                return;
            }
            audio.set_volume(self.volume);
            audio.set_speed(1.0);
            audio.set_playing(self.playing);
        }
        self.remember_current();
        self.discovery.record(&track);
        let history_warning = self.discovery.take_persistence_error();
        self.current = Some(track);
        self.current_audio = Some(bytes);
        self.progress = 0.0;
        self.loading = false;
        self.status = history_warning.unwrap_or_else(|| self.mood.subtitle().to_owned());
    }

    fn remember_current(&mut self) {
        let Some(track) = self.current.clone() else {
            return;
        };
        let Some(audio) = self.current_audio.clone() else {
            return;
        };
        self.history.push(self.track_index, track, audio);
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
        if !needs_frame(
            self.playing,
            self.current.is_some(),
            self.loading,
            self.static_dirty,
        ) {
            return Ok(());
        }
        self.last_render = Instant::now();
        let (song, artist) = self
            .current
            .as_ref()
            .map(|track| (track.name.as_str(), track.artist_name.as_str()))
            .unwrap_or(("Finding a record...", "Jamendo catalog"));
        let request = FrameRequest {
            mood: self.mood,
            song: song.to_owned(),
            artist: artist.to_owned(),
            bands: self.bands,
            spin: self.spin,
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

type CachedTrack = (usize, Track, Arc<[u8]>);

struct PlaybackHistory {
    entries: VecDeque<CachedTrack>,
    bytes: usize,
    byte_limit: usize,
}

impl Default for PlaybackHistory {
    fn default() -> Self {
        Self::with_byte_limit(BACKSTACK_BYTE_LIMIT)
    }
}

impl PlaybackHistory {
    fn with_byte_limit(byte_limit: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            byte_limit,
        }
    }

    fn push(&mut self, index: usize, track: Track, audio: Arc<[u8]>) {
        self.bytes = self.bytes.saturating_add(audio.len());
        self.entries.push_front((index, track, audio));
        while self.entries.len() > BACKSTACK_LIMIT || self.bytes > self.byte_limit {
            let Some((_, _, audio)) = self.entries.pop_back() else {
                break;
            };
            self.bytes = self.bytes.saturating_sub(audio.len());
        }
    }

    fn pop(&mut self) -> Option<CachedTrack> {
        let entry = self.entries.pop_front()?;
        self.bytes = self.bytes.saturating_sub(entry.2.len());
        Some(entry)
    }
}

fn load_submit_status(error: SubmitError) -> &'static str {
    match error {
        SubmitError::Busy => "JAMENDO WORKER BUSY",
        SubmitError::Stopped => "JAMENDO WORKER STOPPED",
    }
}

fn retry_status(error: impl std::fmt::Display) -> String {
    format!("{error} — PRESS R TO RETRY")
}

fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn needs_frame(playing: bool, has_track: bool, loading: bool, static_dirty: bool) -> bool {
    static_dirty || (playing && (has_track || loading))
}

// Terminals other than Kitty that implement the Kitty graphics protocol. WezTerm
// leaves TERM at xterm-256color, so TERM_PROGRAM is the only reliable signal.
const KITTY_GRAPHICS_TERMINALS: [&str; 3] = ["kitty", "ghostty", "wezterm"];

fn is_kitty_terminal() -> bool {
    kitty_terminal(
        std::env::var("TERM").ok().as_deref(),
        std::env::var("TERM_PROGRAM").ok().as_deref(),
        std::env::var_os("KITTY_WINDOW_ID").is_some(),
    )
}

fn kitty_terminal(
    term: Option<&str>,
    term_program: Option<&str>,
    has_kitty_window_id: bool,
) -> bool {
    let known = |value: Option<&str>| {
        value.is_some_and(|value| {
            let value = value.to_ascii_lowercase();
            KITTY_GRAPHICS_TERMINALS
                .iter()
                .any(|name| value.contains(name))
        })
    };
    has_kitty_window_id || known(term) || known(term_program)
}

const fn terminal_size_supported(width: u16, height: u16) -> bool {
    width >= MIN_TERMINAL_WIDTH && height >= MIN_TERMINAL_HEIGHT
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

fn ui(frame: &mut Frame<'_>, app: &App) {
    let [_image_area, help_area] =
        Layout::vertical([Constraint::Min(12), Constraint::Length(1)]).areas(frame.area());
    frame.render_widget(
        Paragraph::new(footer_for(app, help_area.width as usize))
            .style(Style::default().fg(Color::Rgb(196, 216, 217))),
        help_area,
    );
}

fn footer_for(app: &App, width: usize) -> String {
    let duration = app.current.as_ref().map(|track| track.duration.max(1));
    footer_text(
        app.playing,
        app.mood,
        &app.status,
        app.progress,
        duration,
        width,
    )
}

fn footer_text(
    playing: bool,
    mood: Mood,
    status: &str,
    progress: f32,
    duration: Option<u64>,
    width: usize,
) -> String {
    let transport = if playing { "PLAYING" } else { "PAUSED" };
    let elapsed = duration.map(|duration| {
        let elapsed = Duration::from_secs_f32(progress.clamp(0.0, 1.0) * duration as f32);
        format!(
            " · {} / {}",
            format_duration(elapsed),
            format_duration(Duration::from_secs(duration))
        )
    });
    let text = format!(
        " {transport} · {}{} · {} · 1-5 mood · space pause · ←/→ seek · N next · B back · ↑/↓ volume · R retry · Q quit ",
        mood.name(), elapsed.unwrap_or_default(), status
    );
    text.chars().take(width).collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        footer_text, format_duration, kitty_terminal, needs_frame, terminal_size_supported,
        PlaybackHistory, BACKSTACK_LIMIT, FRAME_INTERVAL, HELP, IDLE_POLL_INTERVAL,
        MIN_TERMINAL_HEIGHT, MIN_TERMINAL_WIDTH, PLATTER_RADIANS_PER_SECOND,
    };
    use crate::jamendo::Track;

    #[test]
    fn platter_advances_exactly_one_of_108_poses_per_sixty_hz_frame() {
        let advance = PLATTER_RADIANS_PER_SECOND * FRAME_INTERVAL.as_secs_f32();
        let pose = std::f32::consts::TAU / 108.0;
        assert!((advance - pose).abs() < 0.000_001);
    }

    #[test]
    fn footer_includes_recovery_and_transport_controls() {
        let footer = footer_text(true, crate::mood::Mood::Calm, "READY", 0.5, Some(245), 240);
        assert!(footer.contains("PLAYING"));
        assert!(footer.contains("2:02 / 4:05"));
        assert!(footer.contains("R retry"));
    }

    #[test]
    fn transport_time_is_human_readable() {
        assert_eq!(format_duration(Duration::from_secs(0)), "0:00");
        assert_eq!(format_duration(Duration::from_secs(125)), "2:05");
    }

    #[test]
    fn playback_history_is_lifo_and_bounded() {
        let mut history = PlaybackHistory::default();
        for index in 0..=BACKSTACK_LIMIT {
            history.push(
                index,
                Track {
                    id: index.to_string(),
                    name: format!("record {index}"),
                    duration: 60,
                    artist_id: "artist".to_owned(),
                    artist_name: "artist".to_owned(),
                    audio: "https://example.invalid/audio".to_owned(),
                },
                vec![index as u8].into(),
            );
        }
        assert_eq!(history.entries.len(), BACKSTACK_LIMIT);
        assert_eq!(
            history.pop().map(|(_, track, _)| track.id),
            Some(BACKSTACK_LIMIT.to_string())
        );
        assert_eq!(
            history
                .entries
                .back()
                .map(|(_, track, _)| track.id.as_str()),
            Some("1")
        );
    }

    #[test]
    fn playback_history_evicts_old_entries_to_respect_its_byte_budget() {
        let mut history = PlaybackHistory::with_byte_limit(5);
        for index in 0..3 {
            history.push(
                index,
                Track {
                    id: index.to_string(),
                    name: format!("record {index}"),
                    duration: 60,
                    artist_id: "artist".to_owned(),
                    artist_name: "artist".to_owned(),
                    audio: "https://example.invalid/audio".to_owned(),
                },
                vec![index as u8; 3].into(),
            );
        }
        assert_eq!(history.bytes, 3);
        assert_eq!(history.entries.len(), 1);
        assert_eq!(
            history.pop().map(|(_, track, _)| track.id),
            Some("2".to_owned())
        );
    }

    #[test]
    fn paused_scene_is_idle_after_its_final_state_is_published() {
        assert!(!needs_frame(false, true, false, false));
        assert!(needs_frame(false, true, false, true));
        assert!(needs_frame(true, true, false, false));
        assert!(needs_frame(true, false, true, false));
    }

    #[test]
    fn idle_input_polling_does_not_busy_loop() {
        assert_eq!(IDLE_POLL_INTERVAL, Duration::from_millis(50));
    }

    #[test]
    fn help_documents_the_interactive_recovery_and_navigation_paths() {
        assert!(HELP.contains("N/Enter"));
        assert!(HELP.contains("B       previous"));
        assert!(HELP.contains("R       retry"));
    }

    #[test]
    fn kitty_detection_accepts_native_and_multiplexed_sessions_only_when_supported() {
        assert!(kitty_terminal(Some("xterm-kitty"), None, false));
        assert!(kitty_terminal(Some("screen"), None, true));
        assert!(!kitty_terminal(Some("xterm-256color"), None, false));
    }

    #[test]
    fn kitty_detection_accepts_other_terminals_speaking_the_graphics_protocol() {
        assert!(kitty_terminal(Some("xterm-ghostty"), Some("ghostty"), false));
        // WezTerm keeps a generic TERM, so only TERM_PROGRAM identifies it.
        assert!(kitty_terminal(
            Some("xterm-256color"),
            Some("WezTerm"),
            false
        ));
        assert!(!kitty_terminal(
            Some("xterm-256color"),
            Some("Apple_Terminal"),
            false
        ));
    }

    #[test]
    fn terminal_size_guard_preserves_a_usable_fixed_aspect_canvas() {
        assert!(terminal_size_supported(
            MIN_TERMINAL_WIDTH,
            MIN_TERMINAL_HEIGHT
        ));
        assert!(!terminal_size_supported(
            MIN_TERMINAL_WIDTH - 1,
            MIN_TERMINAL_HEIGHT
        ));
        assert!(!terminal_size_supported(
            MIN_TERMINAL_WIDTH,
            MIN_TERMINAL_HEIGHT - 1
        ));
    }
}
