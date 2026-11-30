//! Streaming measurements of native decoded floating-point audio, before WAV quantization.
use mcore_engine::SineEngine;
use mcore_scheduler::ExecutionSnapshot;
use std::f64::consts::PI;
use std::sync::Arc;

const FFT: usize = 1024;
const SILENCE: f64 = 0.0001; // -80 dBFS amplitude, all channels
const MAX_SECONDS: u64 = 600;

#[derive(Clone, Debug, PartialEq)]
pub struct AudioAnalysis {
    pub sample_rate: u32,
    pub channels: usize,
    pub from_frame: u64,
    pub to_frame: u64,
    pub peak: f64,
    pub rms: f64,
    pub dc_offset: f64,
    pub silence_fraction: f64,
    pub stereo_correlation: Option<f64>,
    pub spectral_centroid_hz: Option<f64>,
    pub low_fraction: Option<f64>,
    pub mid_fraction: Option<f64>,
    pub high_fraction: Option<f64>,
    pub overload_samples: u64,
    pub nonfinite_samples: u64,
    pub started_notes: u64,
    pub stolen_voices: u64,
    pub feedback_clamps: u64,
    pub plugin_failed_nodes: u64,
}

impl AudioAnalysis {
    /// Fixed, versioned names for CLI output and assertion evaluation.
    pub const METRICS: &[&str] = &[
        "duration_s",
        "peak",
        "rms",
        "dc_offset",
        "silence_fraction",
        "stereo_correlation",
        "spectral_centroid_hz",
        "low_fraction",
        "mid_fraction",
        "high_fraction",
        "overload_samples",
        "nonfinite_samples",
        "started_notes",
        "stolen_voices",
        "feedback_clamps",
        "plugin_failed_nodes",
    ];
    pub fn metric(&self, key: &str) -> Option<f64> {
        match key {
            "duration_s" => {
                Some((self.to_frame - self.from_frame) as f64 / f64::from(self.sample_rate))
            }
            "peak" => Some(self.peak),
            "rms" => Some(self.rms),
            "dc_offset" => Some(self.dc_offset),
            "silence_fraction" => Some(self.silence_fraction),
            "stereo_correlation" => self.stereo_correlation,
            "spectral_centroid_hz" => self.spectral_centroid_hz,
            "low_fraction" => self.low_fraction,
            "mid_fraction" => self.mid_fraction,
            "high_fraction" => self.high_fraction,
            "overload_samples" => Some(self.overload_samples as f64),
            "nonfinite_samples" => Some(self.nonfinite_samples as f64),
            "started_notes" => Some(self.started_notes as f64),
            "stolen_voices" => Some(self.stolen_voices as f64),
            "feedback_clamps" => Some(self.feedback_clamps as f64),
            "plugin_failed_nodes" => Some(self.plugin_failed_nodes as f64),
            _ => None,
        }
        .filter(|v| v.is_finite())
    }
}

/// Range is in absolute transport frames; prefix is rendered but excluded from audio metrics.
/// Engine counters cover the entire rendered prefix and selected interval.
pub fn analyze_snapshot(
    snapshot: Arc<ExecutionSnapshot>,
    voices: usize,
    tail_frames: u64,
    range: Option<(u64, u64)>,
) -> Result<AudioAnalysis, String> {
    let rate = snapshot.sample_rate().get();
    let block = snapshot.block_frames();
    let channels = snapshot.spatial().output_channels();
    if !(8000..=192000).contains(&rate)
        || !(1..=16384).contains(&block)
        || !(1..=256).contains(&voices)
        || !(1..=6).contains(&channels)
    {
        return Err("analysis geometry exceeds limits: rate 8000..192000, block 1..16384, voices 1..256, channels 1..6".into());
    }
    let timeline = snapshot
        .end_frame()
        .and_then(|n| u64::try_from(n).ok())
        .filter(|n| *n > 0)
        .ok_or("analysis needs a positive finite timeline")?;
    let total = timeline
        .checked_add(tail_frames)
        .ok_or("analysis frame overflow")?;
    let (from, to) = range.unwrap_or((0, total));
    if from >= to || to > total || to > u64::from(rate) * MAX_SECONDS {
        return Err("analysis range must be nonempty, within timeline plus tail, and end within 600 seconds".into());
    }
    let mut engine = SineEngine::new_offline(snapshot, voices).map_err(|e| e.to_string())?;
    let mut buffer = vec![0.0; block * channels];
    let mut accumulator = Accumulator::new(channels, rate);
    let mut cursor = 0u64;
    let (mut started, mut stolen, mut clamps, mut plugins) = (0u64, 0u64, 0u64, 0u64);
    while cursor < to {
        let count = (to - cursor).min(block as u64) as usize;
        let report = engine
            .process_interleaved(&mut buffer[..count * channels])
            .map_err(|e| e.to_string())?;
        started += report.started_notes;
        stolen += report.stolen_voices;
        clamps += report.feedback_clamps;
        plugins += report.plugin_failed_nodes;
        let begin = from.saturating_sub(cursor).min(count as u64) as usize;
        for frame in buffer[begin * channels..count * channels].chunks_exact(channels) {
            accumulator.push(frame);
        }
        cursor += count as u64;
    }
    let mut report = accumulator.finish(from, to);
    report.started_notes = started;
    report.stolen_voices = stolen;
    report.feedback_clamps = clamps;
    report.plugin_failed_nodes = plugins;
    Ok(report)
}

struct Accumulator {
    channels: usize,
    rate: u32,
    peak: f64,
    sum_sq: f64,
    sums: Vec<f64>,
    channel_sq: Vec<f64>,
    cross: f64,
    silence: u64,
    overload: u64,
    nonfinite: u64,
    spectrum: Spectrum,
}
impl Accumulator {
    fn new(channels: usize, rate: u32) -> Self {
        Self {
            channels,
            rate,
            peak: 0.,
            sum_sq: 0.,
            sums: vec![0.; channels],
            channel_sq: vec![0.; channels],
            cross: 0.,
            silence: 0,
            overload: 0,
            nonfinite: 0,
            spectrum: Spectrum::new(channels, rate),
        }
    }
    fn push(&mut self, frame: &[f32]) {
        let mut clean = [0.; 6];
        let mut quiet = true;
        for (i, &sample) in frame.iter().enumerate() {
            if !sample.is_finite() {
                self.nonfinite += 1;
                quiet = false;
                continue;
            }
            let x = f64::from(sample);
            clean[i] = x;
            self.peak = self.peak.max(x.abs());
            self.sum_sq += x * x;
            self.sums[i] += x;
            self.channel_sq[i] += x * x;
            if x.abs() > 1. {
                self.overload += 1;
            }
            quiet &= x.abs() <= SILENCE;
        }
        if quiet {
            self.silence += 1;
        }
        if self.channels == 2 {
            self.cross += clean[0] * clean[1];
        }
        self.spectrum.push(&clean[..self.channels]);
    }
    fn finish(mut self, from: u64, to: u64) -> AudioAnalysis {
        let n = (to - from) as f64;
        let correlation = if self.channels == 2 {
            let a = (self.channel_sq[0] - self.sums[0] * self.sums[0] / n).max(0.);
            let b = (self.channel_sq[1] - self.sums[1] * self.sums[1] / n).max(0.);
            let denominator = (a * b).sqrt();
            (denominator > 1e-30).then(|| {
                ((self.cross - self.sums[0] * self.sums[1] / n) / denominator).clamp(-1., 1.)
            })
        } else {
            None
        };
        self.spectrum.flush();
        let total = self.spectrum.power;
        let ratio = |x: f64| (total > 0.).then(|| x / total);
        AudioAnalysis {
            sample_rate: self.rate,
            channels: self.channels,
            from_frame: from,
            to_frame: to,
            peak: self.peak,
            rms: (self.sum_sq / (n * self.channels as f64)).sqrt(),
            dc_offset: self.sums.iter().map(|s| (s / n).abs()).fold(0., f64::max),
            silence_fraction: self.silence as f64 / n,
            stereo_correlation: correlation,
            spectral_centroid_hz: ratio(self.spectrum.weighted),
            low_fraction: ratio(self.spectrum.bands[0]),
            mid_fraction: ratio(self.spectrum.bands[1]),
            high_fraction: ratio(self.spectrum.bands[2]),
            overload_samples: self.overload,
            nonfinite_samples: self.nonfinite,
            started_notes: 0,
            stolen_voices: 0,
            feedback_clamps: 0,
            plugin_failed_nodes: 0,
        }
    }
}

struct Spectrum {
    rate: u32,
    windows: Vec<Vec<f64>>,
    hann: Vec<f64>,
    filled: usize,
    power: f64,
    weighted: f64,
    bands: [f64; 3],
}
impl Spectrum {
    fn new(channels: usize, rate: u32) -> Self {
        Self {
            rate,
            windows: vec![vec![0.; FFT]; channels],
            hann: (0..FFT)
                .map(|i| 0.5 - 0.5 * (2. * PI * i as f64 / (FFT - 1) as f64).cos())
                .collect(),
            filled: 0,
            power: 0.,
            weighted: 0.,
            bands: [0.; 3],
        }
    }
    fn push(&mut self, frame: &[f64]) {
        for (window, &x) in self.windows.iter_mut().zip(frame) {
            window[self.filled] = x;
        }
        self.filled += 1;
        if self.filled == FFT {
            self.flush();
        }
    }
    fn flush(&mut self) {
        if self.filled == 0 {
            return;
        }
        for window in &mut self.windows {
            window[self.filled..].fill(0.);
            let mut re = [0.; FFT];
            let mut im = [0.; FFT];
            for i in 0..FFT {
                re[i] = window[i] * self.hann[i];
            }
            fft(&mut re, &mut im);
            // One-sided power with DC excluded, Nyquist not doubled.
            for k in 1..=FFT / 2 {
                let p = (re[k] * re[k] + im[k] * im[k]) * if k == FFT / 2 { 1. } else { 2. };
                let f = k as f64 * f64::from(self.rate) / FFT as f64;
                self.power += p;
                self.weighted += p * f;
                let band = if f < 250. {
                    0
                } else if f < 4000. {
                    1
                } else {
                    2
                };
                self.bands[band] += p;
            }
        }
        self.filled = 0;
    }
}

fn fft(re: &mut [f64; FFT], im: &mut [f64; FFT]) {
    let mut j = 0;
    for i in 1..FFT {
        let mut bit = FFT >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= FFT {
        let angle = -2. * PI / size as f64;
        let (ws, wc) = angle.sin_cos();
        for start in (0..FFT).step_by(size) {
            let (mut wr, mut wi) = (1., 0.);
            for i in start..start + size / 2 {
                let j = i + size / 2;
                let (r, t) = (wr * re[j] - wi * im[j], wr * im[j] + wi * re[j]);
                re[j] = re[i] - r;
                im[j] = im[i] - t;
                re[i] += r;
                im[i] += t;
                (wr, wi) = (wr * wc - wi * ws, wr * ws + wi * wc);
            }
        }
        size *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_tone_has_expected_spectrum_and_correlation() {
        let mut a = Accumulator::new(2, 48000);
        for i in 0..FFT * 4 {
            let v = (0.5 * (2. * PI * 1000. * i as f64 / 48000.).sin()) as f32;
            a.push(&[v, -v]);
        }
        let a = a.finish(0, (FFT * 4) as u64);
        assert!((a.peak - 0.5).abs() < 1e-5);
        assert!((a.rms - 0.5 / 2f64.sqrt()).abs() < 0.002);
        assert!((a.stereo_correlation.unwrap() + 1.).abs() < 1e-9);
        assert!((a.spectral_centroid_hz.unwrap() - 1000.).abs() < 20.);
        assert!(a.mid_fraction.unwrap() > 0.99);
        assert_eq!(a.overload_samples, 0);
    }
    #[test]
    fn silence_and_nonfinite_are_explicit() {
        let mut a = Accumulator::new(2, 48000);
        a.push(&[0., 0.]);
        a.push(&[f32::NAN, 2.]);
        let a = a.finish(0, 2);
        assert_eq!(a.nonfinite_samples, 1);
        assert_eq!(a.overload_samples, 1);
        assert_eq!(a.silence_fraction, 0.5);
        let mut silent = Accumulator::new(2, 48000);
        silent.push(&[0., 0.]);
        let silent = silent.finish(0, 1);
        assert_eq!(silent.spectral_centroid_hz, None);
        assert_eq!(silent.stereo_correlation, None);
    }
}
