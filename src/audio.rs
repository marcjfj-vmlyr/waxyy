use std::{
    io::Cursor,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use rodio::{
    ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source,
};

use crate::{analysis::SampleTap, mood::Mood};

#[derive(Debug)]
pub enum AudioError {
    Device(rodio::DeviceSinkError),
    Decode(rodio::decoder::DecoderError),
    NoTrack,
}

impl std::fmt::Display for AudioError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Device(error) => write!(formatter, "audio output unavailable: {error}"),
            Self::Decode(error) => write!(formatter, "unsupported audio stream: {error}"),
            Self::NoTrack => formatter.write_str("no record is loaded"),
        }
    }
}

impl std::error::Error for AudioError {}

pub struct AudioEngine {
    _device: MixerDeviceSink,
    player: Player,
    tap: SampleTap,
    sample_rate: u32,
    media_frames: Arc<AtomicU64>,
    source_bytes: Option<Arc<[u8]>>,
}

impl AudioEngine {
    pub fn open() -> Result<Self, AudioError> {
        let mut device = DeviceSinkBuilder::open_default_sink().map_err(AudioError::Device)?;
        device.log_on_drop(false);
        let player = Player::connect_new(device.mixer());
        let tap = SampleTap::new();
        let media_frames = Arc::new(AtomicU64::new(0));
        Ok(Self {
            _device: device,
            player,
            tap,
            sample_rate: 44_100,
            media_frames,
            source_bytes: None,
        })
    }

    pub fn load(&mut self, bytes: Vec<u8>, mood: Mood) -> Result<(), AudioError> {
        self.load_shared(bytes.into(), mood)
    }

    pub fn load_shared(&mut self, bytes: Arc<[u8]>, mood: Mood) -> Result<(), AudioError> {
        self.load_from_bytes(bytes.clone(), mood, Duration::ZERO)?;
        self.source_bytes = Some(bytes);
        Ok(())
    }

    pub fn seek(&mut self, position: Duration, mood: Mood) -> Result<(), AudioError> {
        let bytes = self.source_bytes.clone().ok_or(AudioError::NoTrack)?;
        self.load_from_bytes(bytes, mood, position)
    }

    fn load_from_bytes(
        &mut self,
        bytes: Arc<[u8]>,
        mood: Mood,
        position: Duration,
    ) -> Result<(), AudioError> {
        let decoder = Decoder::try_from(Cursor::new(bytes)).map_err(AudioError::Decode)?;
        self.sample_rate = decoder.sample_rate().get();
        self.media_frames.store(
            (position.as_secs_f64() * self.sample_rate as f64).round() as u64,
            Ordering::Release,
        );
        self.player.clear();
        self.player.append(VinylSource::new(
            decoder.skip_duration(position),
            mood,
            self.tap.clone(),
            self.media_frames.clone(),
        ));
        self.player.play();
        Ok(())
    }

    pub fn set_playing(&self, playing: bool) {
        if playing {
            self.player.play();
        } else {
            self.player.pause();
        }
    }

    pub fn set_volume(&self, volume: f32) {
        self.player.set_volume(volume.clamp(0.0, 1.0));
    }

    pub fn set_speed(&self, speed: f32) {
        self.player.set_speed(speed.clamp(0.05, 1.0));
    }

    pub fn position(&self) -> Duration {
        Duration::from_secs_f64(
            self.media_frames.load(Ordering::Acquire) as f64 / self.sample_rate.max(1) as f64,
        )
    }

    pub fn empty(&self) -> bool {
        self.player.empty()
    }

    pub fn tap(&self) -> &SampleTap {
        &self.tap
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

struct VinylSource<S> {
    input: S,
    tap: SampleTap,
    channel: usize,
    low: Vec<f32>,
    frame_sum: f32,
    batch: Vec<f32>,
    bass_gain: f32,
    warmth: f32,
    low_alpha: f32,
    rng: u32,
    click: f32,
    media_frames: Arc<AtomicU64>,
}

impl<S: Source> VinylSource<S> {
    fn new(input: S, mood: Mood, tap: SampleTap, media_frames: Arc<AtomicU64>) -> Self {
        let channels = input.channels().get() as usize;
        let low_alpha =
            (std::f32::consts::TAU * 170.0 / input.sample_rate().get() as f32).clamp(0.001, 0.12);
        let (bass_gain, warmth) = match mood {
            Mood::Calm => (0.12, 0.035),
            Mood::Focused => (0.10, 0.025),
            Mood::Energetic => (0.19, 0.020),
            Mood::Passionate => (0.16, 0.040),
            Mood::FeverDream => (0.14, 0.055),
        };
        Self {
            input,
            tap,
            channel: 0,
            low: vec![0.0; channels],
            frame_sum: 0.0,
            batch: Vec::with_capacity(256),
            bass_gain,
            warmth,
            low_alpha,
            rng: 0x71c8_4f2d,
            click: 0.0,
            media_frames,
        }
    }
}

impl<S: Source> Iterator for VinylSource<S> {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let dry = self.input.next()?;
        let channels = self.low.len();
        let low = &mut self.low[self.channel];
        // One-pole low shelf centered around roughly 170 Hz. Its
        // sample-rate-dependent coefficient is precomputed at load time; this
        // iterator is the real-time audio hot path.
        *low += self.low_alpha * (dry - *low);

        self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        if self.click.abs() < 0.000_01 && self.rng > 0xfff7_0000 {
            let polarity = if self.rng & 1 == 0 { 1.0 } else { -1.0 };
            self.click = polarity * self.warmth * (0.35 + (self.rng & 0xff) as f32 / 255.0);
        }
        let crackle = self.click;
        self.click *= 0.72;
        let output = (dry * 0.94 + *low * self.bass_gain + crackle).clamp(-1.0, 1.0);

        self.frame_sum += output;
        self.channel += 1;
        if self.channel == channels {
            self.media_frames.fetch_add(1, Ordering::Relaxed);
            self.batch.push(self.frame_sum / channels as f32);
            self.frame_sum = 0.0;
            self.channel = 0;
            if self.batch.len() == self.batch.capacity() {
                self.tap.push_batch(&self.batch);
                self.batch.clear();
            }
        }
        Some(output)
    }
}

impl<S: Source> Source for VinylSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.input.current_span_len()
    }

    fn channels(&self) -> ChannelCount {
        self.input.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.input.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.input.total_duration()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{atomic::AtomicU64, Arc},
        thread,
        time::Duration,
    };

    use rodio::{source::SineWave, Source};

    use super::{AudioEngine, VinylSource};
    use crate::{
        analysis::{Analyzer, SampleTap},
        mood::Mood,
    };

    fn test_wav(duration_secs: f32) -> Vec<u8> {
        const RATE: u32 = 44_100;
        const CHANNELS: u16 = 2;
        const BITS: u16 = 16;
        let frames = (RATE as f32 * duration_secs) as u32;
        let data_len = frames * CHANNELS as u32 * (BITS as u32 / 8);
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&CHANNELS.to_le_bytes());
        wav.extend_from_slice(&RATE.to_le_bytes());
        wav.extend_from_slice(&(RATE * CHANNELS as u32 * BITS as u32 / 8).to_le_bytes());
        wav.extend_from_slice(&(CHANNELS * BITS / 8).to_le_bytes());
        wav.extend_from_slice(&BITS.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for frame in 0..frames {
            let time = frame as f32 / RATE as f32;
            let envelope = (time * 3.7).sin() * 0.08 + 0.72;
            let left = ((std::f32::consts::TAU * 110.0 * time).sin() * 0.32
                + (std::f32::consts::TAU * 440.0 * time).sin() * 0.18)
                * envelope;
            let right = ((std::f32::consts::TAU * 146.83 * time).sin() * 0.28
                + (std::f32::consts::TAU * 880.0 * time).sin() * 0.14)
                * envelope;
            for sample in [left, right] {
                wav.extend_from_slice(&((sample * i16::MAX as f32) as i16).to_le_bytes());
            }
        }
        wav
    }

    #[test]
    fn vinyl_processing_stays_in_sample_range() {
        let source = SineWave::new(110.0)
            .amplify(0.7)
            .take_duration(Duration::from_millis(100));
        let processed = VinylSource::new(
            source,
            Mood::Energetic,
            SampleTap::new(),
            Arc::new(AtomicU64::new(0)),
        );
        let samples = processed.collect::<Vec<_>>();
        assert!(!samples.is_empty());
        assert!(samples.iter().all(|sample| (-1.0..=1.0).contains(sample)));
    }

    #[test]
    #[ignore = "requires a live desktop audio device"]
    fn live_audio_device_opens() {
        AudioEngine::open().expect("default desktop audio output should open");
    }

    #[test]
    #[ignore = "requires a live desktop audio device"]
    fn live_pipeline_drives_analyzer_and_obeys_slowdown() {
        let mut audio = AudioEngine::open().expect("default desktop audio output should open");
        audio
            .load(test_wav(3.0), Mood::FeverDream)
            .expect("generated WAV should decode");
        audio.set_volume(0.0);
        thread::sleep(Duration::from_millis(300));

        let mut analyzer = Analyzer::new();
        let bands = analyzer.update(audio.tap(), audio.sample_rate(), 1.0 / 30.0);
        assert!(
            bands.iter().copied().fold(0.0, f32::max) > 0.05,
            "real playback did not reach the FFT sample tap"
        );

        let before = audio.position();
        audio.set_speed(0.2);
        thread::sleep(Duration::from_millis(350));
        let slowed_delta = audio.position().saturating_sub(before);
        assert!(
            slowed_delta < Duration::from_millis(180),
            "transport position advanced {slowed_delta:?} while slowed to 20%"
        );

        audio.set_speed(1.0);
        audio
            .seek(Duration::from_secs(2), Mood::FeverDream)
            .expect("the decoded source should support recreating the stream at a new position");
        thread::sleep(Duration::from_millis(80));
        assert!(
            audio.position() >= Duration::from_secs(2),
            "seek did not advance the reported transport: {:?}",
            audio.position()
        );
    }
}
