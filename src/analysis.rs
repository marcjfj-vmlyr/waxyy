use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use rustfft::{num_complex::Complex, Fft, FftPlanner};

pub const BAND_COUNT: usize = 32;
const FFT_SIZE: usize = 2048;

#[derive(Clone)]
pub struct SampleTap {
    inner: Arc<Mutex<VecDeque<f32>>>,
}

impl SampleTap {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(VecDeque::with_capacity(FFT_SIZE))),
        }
    }

    pub fn push_batch(&self, samples: &[f32]) {
        if let Ok(mut ring) = self.inner.lock() {
            for sample in samples {
                if ring.len() == FFT_SIZE {
                    ring.pop_front();
                }
                ring.push_back(*sample);
            }
        }
    }

    fn snapshot(&self) -> Vec<f32> {
        self.inner
            .lock()
            .map(|ring| ring.iter().copied().collect())
            .unwrap_or_default()
    }
}

impl Default for SampleTap {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    input: Vec<Complex<f32>>,
    displayed: [f32; BAND_COUNT],
    velocity: [f32; BAND_COUNT],
    ceiling: f32,
}

impl Analyzer {
    pub fn new() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(FFT_SIZE);
        Self {
            fft,
            input: vec![Complex::default(); FFT_SIZE],
            displayed: [0.0; BAND_COUNT],
            velocity: [0.0; BAND_COUNT],
            ceiling: 0.01,
        }
    }

    pub fn update(&mut self, tap: &SampleTap, sample_rate: u32, dt: f32) -> [f32; BAND_COUNT] {
        let snapshot = tap.snapshot();
        let padding = FFT_SIZE.saturating_sub(snapshot.len());
        for (index, value) in self.input.iter_mut().enumerate() {
            let sample = if index < padding {
                0.0
            } else {
                snapshot[index - padding]
            };
            let hann =
                0.5 - 0.5 * (std::f32::consts::TAU * index as f32 / (FFT_SIZE - 1) as f32).cos();
            *value = Complex::new(sample * hann, 0.0);
        }
        self.fft.process(&mut self.input);

        let min_mel = hz_to_mel(30.0);
        let max_mel = hz_to_mel(16_000.0_f32.min(sample_rate as f32 * 0.48));
        let mut targets = [0.0; BAND_COUNT];
        for (band, target) in targets.iter_mut().enumerate() {
            let low_hz = mel_to_hz(min_mel + (max_mel - min_mel) * band as f32 / BAND_COUNT as f32);
            let high_hz =
                mel_to_hz(min_mel + (max_mel - min_mel) * (band + 1) as f32 / BAND_COUNT as f32);
            let low_bin = ((low_hz * FFT_SIZE as f32 / sample_rate as f32) as usize).max(1);
            let high_bin = ((high_hz * FFT_SIZE as f32 / sample_rate as f32) as usize)
                .max(low_bin + 1)
                .min(FFT_SIZE / 2);
            let energy = self.input[low_bin..high_bin]
                .iter()
                .map(|value| value.norm_sqr())
                .sum::<f32>()
                / (high_bin - low_bin) as f32;
            // Approximate A-weighting keeps sub-bass from dominating the picture.
            let center = (low_hz * high_hz).sqrt();
            let weighting = (center / 650.0).sqrt().clamp(0.28, 1.0);
            *target = energy.sqrt() * weighting;
        }

        let frame_peak = targets.iter().copied().fold(0.0001, f32::max);
        self.ceiling = if frame_peak > self.ceiling {
            frame_peak
        } else {
            self.ceiling * (-dt / 1.8).exp() + frame_peak * (1.0 - (-dt / 1.8).exp())
        }
        .max(0.0005);

        // Critical-ish spring dynamics and lateral diffusion inspired by lookas.
        let previous = self.displayed;
        for (band, energy) in targets.iter().enumerate() {
            let normalized = (energy / self.ceiling).sqrt().clamp(0.0, 1.0);
            let neighbors = match band {
                0 => previous[1],
                n if n == BAND_COUNT - 1 => previous[n - 1],
                n => (previous[n - 1] + previous[n + 1]) * 0.5,
            };
            let target = normalized * 0.82 + neighbors * 0.18;
            let force = 58.0 * (target - self.displayed[band]) - 14.5 * self.velocity[band];
            self.velocity[band] += force * dt;
            self.displayed[band] =
                (self.displayed[band] + self.velocity[band] * dt).clamp(0.0, 1.0);
        }
        self.displayed
    }
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

fn hz_to_mel(hz: f32) -> f32 {
    2595.0 * (1.0 + hz / 700.0).log10()
}

fn mel_to_hz(mel: f32) -> f32 {
    700.0 * (10.0_f32.powf(mel / 2595.0) - 1.0)
}

#[cfg(test)]
mod tests {
    use super::{Analyzer, SampleTap, BAND_COUNT};

    #[test]
    fn mel_analyzer_responds_to_a_tone() {
        let tap = SampleTap::new();
        let samples = (0..2048)
            .map(|index| (std::f32::consts::TAU * 440.0 * index as f32 / 44_100.0).sin() * 0.5)
            .collect::<Vec<_>>();
        tap.push_batch(&samples);
        let mut analyzer = Analyzer::new();
        let bands = analyzer.update(&tap, 44_100, 1.0 / 30.0);
        assert_eq!(bands.len(), BAND_COUNT);
        assert!(bands.iter().copied().fold(0.0, f32::max) > 0.01);
    }
}
