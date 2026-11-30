use crate::graph::GraphVoice;
use crate::pulse::PulseVoice;
use mcore_capture::CaptureProcessor;
use mcore_domain::{Articulation, InstrumentKind};
use mcore_mixer::{MixerConfigError, MixerRuntime, StereoFrame};
use mcore_plugin::{PluginGraphRuntime, PluginRuntimeConfigError};
use mcore_scheduler::ExecutionSnapshot;
use mcore_spatial::MAX_OUTPUT_CHANNELS;
use std::error::Error;
use std::f64::consts::TAU;
use std::fmt;
use std::sync::Arc;

#[path = "physical.rs"]
mod physical;
use physical::{PerformanceAction, PhysicalVoice};
#[path = "body.rs"]
mod body;
use crate::physics_runtime::PhysicsRuntime;
use body::BodyRuntime;
use mcore_physics::PhysicsError;

#[derive(Clone, Copy, Debug)]
struct Voice {
    active: bool,
    note_index: usize,
    gate_frame: i64,
    end_frame: i64,
    phase: f64,
    phase_step: f64,
    source: VoiceSource,
    bus_index: usize,
    left_gain: f32,
    right_gain: f32,
    target_left_gain: f32,
    target_right_gain: f32,
    gain_ramp: u32,
}

#[derive(Clone, Copy, Debug)]
enum VoiceSource {
    Graph(GraphVoice),
    Pulse(PulseVoice),
    Sine,
    Synth(ModalVoice),
    Physical(PhysicalVoice),
    Sample {
        asset_index: usize,
        position: f64,
        step: f64,
    },
}

// Frequencies and mode weights are prepared once per note, outside the sample loop.
#[derive(Clone, Copy, Debug, Default)]
struct Mode {
    hz: f64,
    weight: f64,
    weight_end: f64,
    damping: f64,
    phase_offset: f64,
    previous_weight: f64,
}

// Counter-based noise: no global RNG or dependency on block size.
fn mix_bits(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

fn noise_at(seed: u64, frame: u64) -> f64 {
    let bits = mix_bits(seed.wrapping_add(frame.wrapping_mul(0x9e3779b97f4a7c15)));
    (bits >> 11) as f64 * (2.0 / 9007199254740992.0) - 1.0
}

fn variation(seed: u64, lane: u64) -> f64 {
    noise_at(seed ^ 0x7afed9019264b1d5, lane)
}

fn note_seed(id: &str, start: i64) -> u64 {
    let hash = id.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    mix_bits(hash ^ start as u64)
}

#[derive(Clone, Copy, Debug, Default)]
struct Resonator {
    real: f64,
    imag: f64,
    cos: f64,
    sin: f64,
    drive_gain: f64,
}

impl Resonator {
    fn new(hz: u32, decay_ms: u32, rate: f64) -> Self {
        if hz == 0 || f64::from(hz) >= rate * 0.45 {
            return Self::default();
        }
        let radius = (-6.90775527898 / (rate * f64::from(decay_ms.max(1)) / 1000.0)).exp();
        let (sin, cos) = (TAU * f64::from(hz) / rate).sin_cos();
        Self {
            real: 0.0,
            imag: 0.0,
            cos: radius * cos,
            sin: radius * sin,
            drive_gain: 1.0 - radius,
        }
    }

    fn next(&mut self, drive: f64) -> f64 {
        let real = self.real * self.cos - self.imag * self.sin + drive * self.drive_gain;
        self.imag = self.real * self.sin + self.imag * self.cos;
        self.real = real;
        self.imag
    }
}

#[derive(Clone, Copy, Debug)]
struct ModalVoice {
    modes: [Mode; 32],
    count: usize,
    age: f64,
    dt: f64,
    duration: f64,
    attack: f64,
    release: f64,
    vibrato: f64,
    vibrato_start: f64,
    vibrato_omega: f64,
    pitch_start: f64,
    pitch_end: f64,
    excitation_start: f64,
    excitation_end: f64,
    seed: u64,
    noise_frame: u64,
    harmonic_mix: f64,
    noise_mix: f64,
    noise_color: f64,
    transient_mix: f64,
    transient_decay: f64,
    resonance_mix: f64,
    resonators: [Resonator; 2],
    linked_from: bool,
    linked_to: bool,
    glide_time: f64,
    glide_delta: f64,
    transition: f64,
    fundamental: f64,
    gate: f64,
}

impl ModalVoice {
    fn new(
        mut t: mcore_domain::Timbre,
        mut hz: f64,
        rate: f64,
        elapsed: f64,
        frames: f64,
        strength: f64,
        seed: u64,
        articulation: Articulation,
    ) -> Self {
        let attack_factor = 1.0 + variation(seed, 0) * f64::from(t.human_attack_pct) / 100.0;
        hz *= 2f64.powf(variation(seed, 1) * f64::from(t.human_pitch_cents) / 1200.0);
        let gate = if articulation == Articulation::Staccato {
            (frames * 0.55).max(1.0) / rate
        } else {
            frames / rate
        };
        match articulation {
            Articulation::Accent => {
                t.attack_ms = (f64::from(t.attack_ms) * 0.6) as u32;
                t.brightness = t.brightness.saturating_add(12).min(100);
                t.brightness_end = t.brightness_end.map(|v| v.saturating_add(12).min(100));
            }
            Articulation::Tenuto => t.release_ms = t.release_ms.min(12),
            Articulation::Staccato => t.release_ms = t.release_ms.min(35),
            _ => {}
        }
        let mut v = Self {
            modes: [Mode::default(); 32],
            count: 0,
            age: elapsed / rate,
            dt: 1.0 / rate,
            duration: frames / rate,
            attack: f64::from(t.attack_ms) / 1000.0 * attack_factor,
            release: f64::from(t.release_ms) / 1000.0,
            vibrato: 2f64.powf(f64::from(t.vibrato_cents) / 1200.0) - 1.0,
            vibrato_start: 2f64
                .powf(f64::from(t.vibrato_start_cents.unwrap_or(t.vibrato_cents)) / 1200.0)
                - 1.0,
            vibrato_omega: TAU * f64::from(t.vibrato_rate_mhz.clamp(100, 20000)) / 1000.0,
            pitch_start: 2f64.powf(f64::from(t.pitch_start_cents.clamp(-1200, 1200)) / 1200.0),
            pitch_end: 2f64.powf(f64::from(t.pitch_end_cents.clamp(-1200, 1200)) / 1200.0),
            excitation_start: f64::from(t.excitation_start.min(100)) / 100.0,
            excitation_end: f64::from(t.excitation_end.min(100)) / 100.0,
            seed,
            noise_frame: elapsed as u64,
            harmonic_mix: f64::from(t.harmonic_mix),
            noise_mix: f64::from(t.noise_mix),
            noise_color: f64::from(t.noise_color) / 100.0,
            transient_mix: f64::from(t.transient_mix),
            transient_decay: 1000.0 / f64::from(t.transient_ms.max(1)),
            resonance_mix: f64::from(t.resonance_mix),
            resonators: [
                Resonator::new(t.resonator1_hz, t.resonator_decay_ms, rate),
                Resonator::new(t.resonator2_hz, t.resonator_decay_ms, rate),
            ],
            linked_from: false,
            linked_to: false,
            glide_time: (f64::from(t.glide_ms) / 1000.0).min(frames / rate),
            glide_delta: 0.0,
            transition: (frames / rate).min(0.005),
            fundamental: hz,
            gate,
        };
        let mix_total =
            (v.harmonic_mix + v.noise_mix + v.transient_mix + v.resonance_mix).max(100.0);
        v.harmonic_mix /= mix_total;
        v.noise_mix /= mix_total;
        v.transient_mix /= mix_total;
        v.resonance_mix /= mix_total;
        let stiffness = f64::from(t.stiffness) * 0.000004;
        let mut power = 0.0;
        let mut power_end = 0.0;
        for harmonic in 1..=t.harmonics.min(32) {
            let h = f64::from(harmonic);
            let freq = hz * h * ((1.0 + stiffness * h * h) / (1.0 + stiffness)).sqrt();
            // Conservative band limit for the entire modulation envelope.
            if freq * (v.pitch_start.max(v.pitch_end) + v.vibrato.max(v.vibrato_start))
                >= rate / 2.0
            {
                break;
            }
            let weight_at = |brightness: u8, pitch: f64, body: u8| {
                let mut weight = h.powf(
                    -2.4 + 1.95 * f64::from(brightness.min(100)) / 100.0 * (0.5 + 0.5 * strength),
                );
                if t.body_hz > 0 {
                    let distance = (freq * pitch / f64::from(t.body_hz)).log2();
                    weight *= 1.0
                        + 3.0 * f64::from(body.min(100)) / 100.0
                            * (-5.0 * distance * distance).exp();
                }
                if t.pick > 0 {
                    weight *= (std::f64::consts::PI * h * f64::from(t.pick) / 101.0).sin();
                }
                weight
            };
            let explicit = t.partials[usize::from(harmonic - 1)];
            let weight = explicit.map_or_else(
                || weight_at(t.brightness, v.pitch_start, 100),
                |p| f64::from(p.start) / 1000.0,
            );
            let weight_end = explicit.map_or_else(
                || {
                    weight_at(
                        t.brightness_end.unwrap_or(t.brightness),
                        v.pitch_end,
                        t.body_end,
                    )
                },
                |p| f64::from(p.end) / 1000.0,
            );
            let damping = if t.decay_ms == 0 {
                0.0
            } else {
                (1.0 + 0.32 * (h - 1.0)) * 1000.0 / f64::from(t.decay_ms)
            };
            v.modes[v.count] = Mode {
                hz: freq,
                weight,
                weight_end,
                damping,
                phase_offset: explicit.map_or_else(
                    || {
                        variation(seed, 10 + u64::from(harmonic)) * TAU * f64::from(t.phase_spread)
                            / 100.0
                    },
                    |p| f64::from(p.phase_mrad) / 1000.0,
                ),
                previous_weight: 0.0,
            };
            v.count += 1;
            power += weight.abs();
            power_end += weight_end.abs();
        }
        // Opt-in source/body coefficients share a fixed gain for both endpoints.
        let fixed = t.acoustic_body.enabled || t.partials.iter().any(Option::is_some);
        let shared = power.max(power_end).max(1.0);
        for m in &mut v.modes[..v.count] {
            m.weight /= if fixed { shared } else { power.max(1.0) };
            m.weight_end /= if fixed { shared } else { power_end.max(1.0) };
        }
        v
    }
    fn next(&mut self) -> f32 {
        let t = self.age;
        self.age += self.dt;
        if t >= self.gate {
            return 0.0;
        }
        let progress = (t / self.duration.max(self.dt)).clamp(0.0, 1.0);
        let phase_time = self.phase_time(t);
        let attack = if self.linked_from {
            1.0
        } else {
            (t / self.attack.max(self.dt)).clamp(0.0, 1.0)
        };
        let release = if self.linked_to {
            1.0
        } else {
            ((self.gate - t) / self.release.max(self.dt)).clamp(0.0, 1.0)
        };
        let transition = (t / self.transition.max(self.dt)).clamp(0.0, 1.0);
        let ratio = self.frequency_ratio(t);
        let sample: f64 = self.modes[..self.count]
            .iter()
            .map(|m| {
                let weight =
                    (m.weight + (m.weight_end - m.weight) * progress) * (-m.damping * t).exp();
                let weight = if self.linked_from {
                    m.previous_weight + (weight - m.previous_weight) * transition
                } else {
                    weight
                };
                // Smooth taper near Nyquist during a downward glide from a high note.
                let limit = ((0.5 / self.dt - m.hz * ratio) / (0.025 / self.dt)).clamp(0.0, 1.0);
                weight
                    * (if self.glide_delta == 0.0 { 1.0 } else { limit })
                    * (TAU * m.hz * phase_time + m.phase_offset).sin()
            })
            .sum();
        let excitation =
            self.excitation_start + (self.excitation_end - self.excitation_start) * progress;
        let harmonic = sample * self.harmonic_mix;
        if self.noise_mix == 0.0 && self.transient_mix == 0.0 && self.resonance_mix == 0.0 {
            return (harmonic * attack * release * excitation) as f32;
        }
        let white = noise_at(self.seed, self.noise_frame);
        let previous = noise_at(self.seed, self.noise_frame.wrapping_sub(1));
        self.noise_frame = self.noise_frame.wrapping_add(1);
        let color = 2.0 * self.noise_color - 1.0;
        let noise = (white - color * previous) / (1.0 + color.abs());
        let transient = if self.linked_from {
            0.0
        } else {
            white * (-self.transient_decay * t).exp()
        };
        let mut resonant = 0.0;
        if self.resonance_mix > 0.0 {
            for resonator in &mut self.resonators {
                resonant += resonator.next(noise + transient) * 0.5;
            }
        }
        // Transient has its own short anti-click onset instead of the bow envelope.
        let transient_attack = (t / 0.001).clamp(0.0, 1.0);
        ((harmonic + self.noise_mix * noise + self.resonance_mix * resonant) * attack
            + self.transient_mix * transient * transient_attack) as f32
            * (release * excitation) as f32
    }

    // Integral of a linear frequency ratio plus a linearly scaled sinusoidal vibrato.
    // Analytic evaluation keeps seeking and block subdivision independent.
    fn phase_time(&self, t: f64) -> f64 {
        let duration = self.duration.max(self.dt);
        let w = self.vibrato_omega;
        let (sin, cos) = (w * t).sin_cos();
        let glide = if self.glide_time > 0.0 {
            let elapsed = t.min(self.glide_time);
            self.glide_delta * (elapsed - elapsed * elapsed / (2.0 * self.glide_time))
        } else {
            0.0
        };
        glide
            + self.pitch_start * t
            + (self.pitch_end - self.pitch_start) * t * t / (2.0 * duration)
            + self.vibrato_start * (1.0 - cos) / w
            + (self.vibrato - self.vibrato_start) / duration * (sin / (w * w) - t * cos / w)
    }

    fn frequency_ratio(&self, t: f64) -> f64 {
        let progress = (t / self.duration.max(self.dt)).clamp(0.0, 1.0);
        let glide = if self.glide_time > 0.0 {
            self.glide_delta * (1.0 - t / self.glide_time).max(0.0)
        } else {
            0.0
        };
        self.pitch_start
            + (self.pitch_end - self.pitch_start) * progress
            + glide
            + (self.vibrato_start + (self.vibrato - self.vibrato_start) * progress)
                * (self.vibrato_omega * t).sin()
    }

    fn continue_from(&mut self, previous: Self) {
        self.linked_from = true;
        let previous_time = previous.phase_time(previous.age);
        if self.glide_time > 0.0 {
            self.glide_delta = previous.fundamental * previous.frequency_ratio(previous.age)
                / self.fundamental
                - self.pitch_start;
        }
        for (mode, old) in self.modes[..self.count]
            .iter_mut()
            .zip(&previous.modes[..previous.count])
        {
            mode.phase_offset = (TAU * old.hz * previous_time + old.phase_offset) % TAU;
            mode.previous_weight = old.weight_end * (-old.damping * previous.age).exp();
        }
        self.seed = previous.seed;
        self.noise_frame = previous.noise_frame;
        self.resonators = previous.resonators;
    }
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            active: false,
            note_index: 0,
            gate_frame: 0,
            end_frame: 0,
            phase: 0.0,
            phase_step: 0.0,
            source: VoiceSource::Sine,
            bus_index: 0,
            left_gain: 0.0,
            right_gain: 0.0,
            target_left_gain: 0.0,
            target_right_gain: 0.0,
            gain_ramp: 0,
        }
    }
}

pub struct SineEngine {
    snapshot: Arc<ExecutionSnapshot>,
    voices: Vec<Voice>,
    bodies: Vec<BodyRuntime>,
    physics: PhysicsRuntime,
    physics_failed: bool,
    mixer: MixerRuntime,
    plugins: PluginGraphRuntime,
    spatial_source_blocks: Vec<Vec<StereoFrame>>,
    meter_enabled: bool,
    bus_peaks: [f32; mcore_scheduler::MAX_MIXER_BUSES],
    master_left: Vec<f32>,
    master_right: Vec<f32>,
    output_blocks: Vec<Vec<f32>>,
    next_note: usize,
    frame: i64,
    stolen_voices: u64,
}

/// A reset point computed on a control thread, not in the audio callback.
/// Only the matching immutable snapshot can consume it.
pub struct PreparedReset {
    snapshot: Arc<ExecutionSnapshot>,
    frame: i64,
    next: usize,
    active: Vec<usize>,
}

impl PreparedReset {
    pub fn new(
        snapshot: Arc<ExecutionSnapshot>,
        frame: i64,
        voices: usize,
    ) -> Result<Self, String> {
        if frame < 0 || snapshot.end_frame().is_none_or(|end| frame >= end) {
            return Err("reset point outside playback interval".into());
        }
        let next = snapshot
            .notes()
            .partition_point(|n| n.performance_gate().on_frame < frame);
        let mut active = Vec::new();
        for (i, note) in snapshot.notes()[..next].iter().enumerate() {
            if note.performance_gate().off_frame > frame {
                if active.len() >= voices {
                    return Err("too many active notes at reset point".into());
                }
                active.push(i);
            }
        }
        Ok(Self {
            snapshot,
            frame,
            next,
            active,
        })
    }
    pub fn frame(&self) -> i64 {
        self.frame
    }
}

impl SineEngine {
    pub fn new(
        snapshot: Arc<ExecutionSnapshot>,
        maximum_voices: usize,
    ) -> Result<Self, EngineConfigError> {
        Self::new_with_plugin_mode(snapshot, maximum_voices, false)
    }

    pub fn new_offline(
        snapshot: Arc<ExecutionSnapshot>,
        maximum_voices: usize,
    ) -> Result<Self, EngineConfigError> {
        Self::new_with_plugin_mode(snapshot, maximum_voices, true)
    }

    fn new_with_plugin_mode(
        snapshot: Arc<ExecutionSnapshot>,
        maximum_voices: usize,
        offline_plugins: bool,
    ) -> Result<Self, EngineConfigError> {
        if maximum_voices == 0 {
            return Err(EngineConfigError::ZeroVoices);
        }

        if !offline_plugins && PhysicsRuntime::has_notes(&snapshot) {
            return Err(EngineConfigError::PhysicsOfflineOnly);
        }
        let physics = PhysicsRuntime::prepare(&snapshot).map_err(EngineConfigError::Physics)?;
        let mixer = MixerRuntime::new(snapshot.mixer()).map_err(EngineConfigError::Mixer)?;
        let plugins = if offline_plugins {
            PluginGraphRuntime::new_offline(
                snapshot.plugins(),
                snapshot.sample_rate().get(),
                snapshot.block_frames(),
            )
        } else {
            PluginGraphRuntime::new(
                snapshot.plugins(),
                snapshot.sample_rate().get(),
                snapshot.block_frames(),
            )
        }
        .map_err(EngineConfigError::Plugins)?;
        let block_frames = snapshot.block_frames();
        let spatial_sources = snapshot.spatial().sources().len();
        let output_channels = snapshot.spatial().output_channels();
        let bodies = snapshot
            .bodies()
            .iter()
            .map(|b| BodyRuntime::new(b, f64::from(snapshot.sample_rate().get())))
            .collect();
        let mut engine = Self {
            snapshot,
            bodies,
            physics,
            physics_failed: false,
            voices: vec![Voice::default(); maximum_voices],
            mixer,
            plugins,
            spatial_source_blocks: vec![vec![StereoFrame::ZERO; block_frames]; spatial_sources],
            meter_enabled: false,
            bus_peaks: [0.0; mcore_scheduler::MAX_MIXER_BUSES],
            master_left: vec![0.0; block_frames],
            master_right: vec![0.0; block_frames],
            output_blocks: vec![vec![0.0; block_frames]; output_channels],
            next_note: 0,
            frame: 0,
            stolen_voices: 0,
        };
        engine.prepare_transport_epoch();
        Ok(engine)
    }

    pub fn enable_bus_meters(&mut self) {
        self.meter_enabled = true;
    }
    pub fn clear_bus_meters(&mut self) {
        self.bus_peaks.fill(0.0);
    }
    pub fn bus_peaks(&self) -> &[f32] {
        &self.bus_peaks[..self.snapshot.mixer().buses().len()]
    }
    pub fn snapshot(&self) -> &ExecutionSnapshot {
        &self.snapshot
    }

    pub const fn frame(&self) -> i64 {
        self.frame
    }

    /// PH5 uses an allocating reference solver and is offline-only.
    pub fn requires_offline_physics(&self) -> bool {
        PhysicsRuntime::has_notes(&self.snapshot)
    }

    pub fn maximum_voices(&self) -> usize {
        self.voices.len()
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|voice| voice.active).count()
    }

    pub const fn stolen_voices(&self) -> u64 {
        self.stolen_voices
    }

    pub fn output_channels(&self) -> usize {
        self.snapshot.spatial().output_channels()
    }

    pub fn output_channel_labels(&self) -> &'static [&'static str] {
        self.snapshot.spatial().channel_labels()
    }

    pub fn replace_snapshot(
        &mut self,
        snapshot: Arc<ExecutionSnapshot>,
    ) -> Result<Arc<ExecutionSnapshot>, SnapshotSwapError> {
        if PhysicsRuntime::has_notes(&snapshot) || PhysicsRuntime::has_notes(&self.snapshot) {
            return Err(SnapshotSwapError::PhysicsSnapshotUnsupported);
        }
        if snapshot.sample_rate() != self.snapshot.sample_rate() {
            return Err(SnapshotSwapError::SampleRateMismatch {
                current: self.snapshot.sample_rate().get(),
                replacement: snapshot.sample_rate().get(),
            });
        }
        if snapshot.block_frames() != self.snapshot.block_frames() {
            return Err(SnapshotSwapError::BlockSizeMismatch {
                current: self.snapshot.block_frames(),
                replacement: snapshot.block_frames(),
            });
        }
        if snapshot.plugins() != self.snapshot.plugins() {
            return Err(SnapshotSwapError::PluginGraphMismatch);
        }
        if snapshot.spatial() != self.snapshot.spatial() {
            return Err(SnapshotSwapError::SpatialSceneMismatch);
        }

        if snapshot.bodies() != self.snapshot.bodies() {
            return Err(SnapshotSwapError::BodyLayoutMismatch);
        }
        let previous = std::mem::replace(&mut self.snapshot, snapshot);
        self.voices.fill(Voice::default());
        for body in &mut self.bodies {
            body.reset();
        }
        self.next_note = 0;
        self.mixer.reset(self.snapshot.mixer());
        self.plugins.reset();
        self.prepare_current_frame();
        Ok(previous)
    }

    pub fn process_block(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<ProcessReport, ProcessError> {
        self.process_block_inner(left, right, None)
    }

    pub fn process_block_with_capture(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        capture: &mut CaptureProcessor,
    ) -> Result<ProcessReport, ProcessError> {
        self.process_block_inner(left, right, Some(capture))
    }

    fn process_block_inner(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        capture: Option<&mut CaptureProcessor>,
    ) -> Result<ProcessReport, ProcessError> {
        if left.len() != right.len() {
            return Err(ProcessError::ChannelLengthMismatch {
                left: left.len(),
                right: right.len(),
            });
        }
        if self.output_channels() != 2 {
            return Err(ProcessError::OutputChannelCountMismatch {
                expected: 2,
                actual: self.output_channels(),
            });
        }
        self.validate_timeline_advance(left.len())?;
        let mut capture = capture;
        let mut report = ProcessReport::default();
        let maximum = self.snapshot.block_frames();
        for offset in (0..left.len()).step_by(maximum) {
            let end = offset.saturating_add(maximum).min(left.len());
            let frames = end - offset;
            let chunk = self.process_internal(frames, capture.as_deref_mut())?;
            left[offset..end].copy_from_slice(&self.output_blocks[0][..frames]);
            right[offset..end].copy_from_slice(&self.output_blocks[1][..frames]);
            report.accumulate(chunk);
        }
        Ok(report)
    }

    pub fn process_interleaved(
        &mut self,
        output: &mut [f32],
    ) -> Result<ProcessReport, ProcessError> {
        self.process_interleaved_inner(output, None)
    }

    pub fn process_interleaved_with_capture(
        &mut self,
        output: &mut [f32],
        capture: &mut CaptureProcessor,
    ) -> Result<ProcessReport, ProcessError> {
        self.process_interleaved_inner(output, Some(capture))
    }

    fn process_interleaved_inner(
        &mut self,
        output: &mut [f32],
        capture: Option<&mut CaptureProcessor>,
    ) -> Result<ProcessReport, ProcessError> {
        let channels = self.output_channels();
        if output.len() % channels != 0 {
            return Err(ProcessError::InterleavedLengthMismatch {
                samples: output.len(),
                channels,
            });
        }
        let frames = output.len() / channels;
        self.validate_timeline_advance(frames)?;
        let mut capture = capture;
        let mut report = ProcessReport::default();
        let maximum = self.snapshot.block_frames();
        for frame_offset in (0..frames).step_by(maximum) {
            let frame_end = frame_offset.saturating_add(maximum).min(frames);
            let chunk_frames = frame_end - frame_offset;
            let chunk = self.process_internal(chunk_frames, capture.as_deref_mut())?;
            let sample_start = frame_offset * channels;
            let sample_end = frame_end * channels;
            for (local_frame, frame) in output[sample_start..sample_end]
                .chunks_exact_mut(channels)
                .enumerate()
            {
                for (channel_index, sample) in frame.iter_mut().enumerate() {
                    *sample = self.output_blocks[channel_index][local_frame];
                }
            }
            report.accumulate(chunk);
        }
        Ok(report)
    }

    fn validate_timeline_advance(&self, frames: usize) -> Result<(), ProcessError> {
        let frame_count = i64::try_from(frames).map_err(|_| ProcessError::BlockLengthOutsideI64)?;
        self.frame
            .checked_add(frame_count)
            .ok_or(ProcessError::TimelineOverflow)?;
        Ok(())
    }

    fn process_internal(
        &mut self,
        frames: usize,
        mut capture: Option<&mut CaptureProcessor>,
    ) -> Result<ProcessReport, ProcessError> {
        if self.physics_failed {
            return Err(ProcessError::PhysicsResetRequired);
        }
        if frames > self.snapshot.block_frames() {
            return Err(ProcessError::BlockExceedsPreparedSize {
                requested: frames,
                maximum: self.snapshot.block_frames(),
            });
        }
        let frame_count = i64::try_from(frames).map_err(|_| ProcessError::BlockLengthOutsideI64)?;
        self.frame
            .checked_add(frame_count)
            .ok_or(ProcessError::TimelineOverflow)?;

        self.master_left[..frames].fill(0.0);
        self.master_right[..frames].fill(0.0);
        for channel in &mut self.output_blocks {
            channel[..frames].fill(0.0);
        }
        for source in &mut self.spatial_source_blocks {
            source[..frames].fill(StereoFrame::ZERO);
        }

        let stolen_before = self.stolen_voices;
        let mut started_notes = 0u64;
        let mut ended_voices = 0u64;
        let mut feedback_clamps = 0u64;
        let captured_before = capture
            .as_deref()
            .map_or(0, |capture| capture.captured_frames() as u64);
        let looped_before = capture
            .as_deref()
            .map_or(0, CaptureProcessor::looped_frames);
        let capture_loops_before = capture
            .as_deref()
            .map_or(0, CaptureProcessor::completed_loops);

        for frame_offset in 0..frames {
            ended_voices += self.release_finished(self.frame);
            started_notes += self.trigger_ready(self.frame);

            self.mixer.begin_frame(self.snapshot.mixer(), self.frame);
            if let Some(capture) = capture.as_deref_mut() {
                if let Some(frame) = capture.next_loop_frame() {
                    self.mixer.add_input(
                        capture.config().return_bus_index(),
                        StereoFrame {
                            left: frame.left,
                            right: frame.right,
                        },
                    );
                }
            }
            for voice in &mut self.voices {
                if !voice.active {
                    continue;
                }
                if voice.gain_ramp > 0 {
                    voice.left_gain +=
                        (voice.target_left_gain - voice.left_gain) / voice.gain_ramp as f32;
                    voice.right_gain +=
                        (voice.target_right_gain - voice.right_gain) / voice.gain_ramp as f32;
                    voice.gain_ramp -= 1;
                }
                let input = match &mut voice.source {
                    VoiceSource::Graph(graph) => {
                        let sample = graph.next();
                        StereoFrame {
                            left: sample * voice.left_gain,
                            right: sample * voice.right_gain,
                        }
                    }
                    VoiceSource::Pulse(pulse) => {
                        let sample = pulse.next();
                        StereoFrame {
                            left: sample * voice.left_gain,
                            right: sample * voice.right_gain,
                        }
                    }
                    VoiceSource::Sine => {
                        let sample = voice.phase.sin() as f32;
                        voice.phase = (voice.phase + voice.phase_step) % TAU;
                        StereoFrame {
                            left: sample * voice.left_gain,
                            right: sample * voice.right_gain,
                        }
                    }
                    VoiceSource::Synth(synth) => {
                        let sample = synth.next();
                        StereoFrame {
                            left: sample * voice.left_gain,
                            right: sample * voice.right_gain,
                        }
                    }
                    VoiceSource::Physical(physical) => {
                        let sample = physical.next();
                        StereoFrame {
                            left: sample * voice.left_gain,
                            right: sample * voice.right_gain,
                        }
                    }
                    VoiceSource::Sample {
                        step,
                        asset_index,
                        position,
                    } => {
                        let Some(asset) = self.snapshot.assets().get(*asset_index) else {
                            voice.active = false;
                            ended_voices += 1;
                            continue;
                        };
                        let Some(sample) = asset.frames().get(*position as usize) else {
                            voice.active = false;
                            ended_voices += 1;
                            continue;
                        };
                        let next = asset
                            .frames()
                            .get((*position as usize).saturating_add(1))
                            .unwrap_or(sample);
                        let alpha = position.fract() as f32;
                        let sample = StereoFrame {
                            left: sample.left + (next.left - sample.left) * alpha,
                            right: sample.right + (next.right - sample.right) * alpha,
                        };
                        *position += *step;
                        StereoFrame {
                            left: sample.left * voice.left_gain,
                            right: sample.right * voice.right_gain,
                        }
                    }
                };
                let input =
                    if let Some(index) = self.snapshot.notes()[voice.note_index].body_index() {
                        self.bodies[index].input(input)
                    } else {
                        input
                    };
                self.mixer.add_input(voice.bus_index, input);
            }
            for body in &mut self.bodies {
                let output = body.next();
                self.mixer.add_input(body.bus_index, output);
            }
            for resonator in self.physics.resonators_mut() {
                let output = match resonator.step(self.frame) {
                    Ok(output) => output,
                    Err(error) => {
                        self.physics_failed = true;
                        return Err(ProcessError::Physics(error));
                    }
                };
                self.mixer.add_input(resonator.bus_index(), output);
            }
            for guitar in self.physics.guitars_mut() {
                let output = match guitar.step(self.frame) {
                    Ok(output) => output,
                    Err(error) => {
                        self.physics_failed = true;
                        return Err(ProcessError::Physics(error));
                    }
                };
                self.mixer.add_input(guitar.bus_index(), output);
            }
            let tap_bus = capture
                .as_deref()
                .map(|capture| capture.config().source_bus_index());
            let (mixed, captured, mixer_report) = self
                .mixer
                .finish_frame_with_tap(self.snapshot.mixer(), tap_bus);
            if self.meter_enabled {
                for i in 0..self.snapshot.mixer().buses().len() {
                    let sample = self.mixer.post_fader_bus(i);
                    self.bus_peaks[i] = self.bus_peaks[i]
                        .max(sample.left.abs())
                        .max(sample.right.abs());
                }
            }
            if let Some(capture) = capture.as_deref_mut() {
                if let Some(captured) = captured {
                    capture.record_stereo(captured.left, captured.right);
                }
            }
            self.master_left[frame_offset] = mixed.left;
            self.master_right[frame_offset] = mixed.right;
            for (source_index, source) in self.snapshot.spatial().sources().iter().enumerate() {
                self.spatial_source_blocks[source_index][frame_offset] =
                    self.mixer.post_fader_bus(source.bus_index());
            }
            feedback_clamps += mixer_report.feedback_clamps;
            self.frame += 1;
        }

        let plugin_report = self.plugins.process_stereo(
            &mut self.master_left[..frames],
            &mut self.master_right[..frames],
        );
        let spatial = self.snapshot.spatial();
        let master_bus = self.snapshot.mixer().master_bus();
        let source_blocks = &self.spatial_source_blocks;
        let master_left = &self.master_left;
        let master_right = &self.master_right;
        let output_blocks = &mut self.output_blocks;
        let mut decoded = [0.0f32; MAX_OUTPUT_CHANNELS];
        for frame_index in 0..frames {
            spatial.decode_frame_at(
                (self.frame - frames as i64 + frame_index as i64) as f64
                    / f64::from(self.snapshot.sample_rate().get()),
                |source_index, bus_index| {
                    if bus_index == master_bus {
                        (master_left[frame_index], master_right[frame_index])
                    } else {
                        let frame = source_blocks[source_index][frame_index];
                        (frame.left, frame.right)
                    }
                },
                &mut decoded,
            );
            for (channel, sample) in output_blocks
                .iter_mut()
                .zip(decoded.iter())
                .take(spatial.output_channels())
            {
                channel[frame_index] = *sample;
            }
        }

        Ok(ProcessReport {
            frames,
            started_notes,
            ended_voices,
            stolen_voices: self.stolen_voices - stolen_before,
            feedback_clamps,
            captured_frames: capture
                .as_deref()
                .map_or(0, |capture| capture.captured_frames() as u64)
                .saturating_sub(captured_before),
            looped_capture_frames: capture
                .as_deref()
                .map_or(0, CaptureProcessor::looped_frames)
                .saturating_sub(looped_before),
            completed_capture_loops: capture
                .as_deref()
                .map_or(0, CaptureProcessor::completed_loops)
                .saturating_sub(capture_loops_before),
            plugin_processed_nodes: plugin_report.processed_nodes,
            plugin_bypassed_nodes: plugin_report.bypassed_nodes,
            plugin_failed_nodes: plugin_report.failed_nodes,
        })
    }

    pub fn reset(&mut self) {
        self.reset_state(0);
        self.prepare_current_frame();
    }

    /// Reset DSP history, then restore only voices active at the prepared point.
    /// The active list is bounded by the voice pool. No seek scan in the callback.
    pub fn reset_prepared(&mut self, point: &PreparedReset) -> bool {
        if !Arc::ptr_eq(&self.snapshot, &point.snapshot) || point.active.len() > self.voices.len() {
            return false;
        }
        self.reset_state(point.frame);
        self.next_note = point.next;
        for &index in &point.active {
            self.activate(index, point.frame);
        }
        true
    }

    fn reset_state(&mut self, frame: i64) {
        self.physics.reset();
        self.physics_failed = false;
        self.voices.fill(Voice::default());
        for body in &mut self.bodies {
            body.reset();
        }
        self.next_note = 0;
        self.frame = frame;
        self.stolen_voices = 0;
        self.mixer.reset(self.snapshot.mixer());
        self.plugins.reset();
    }

    fn prepare_transport_epoch(&mut self) {
        self.prepare_current_frame();
    }

    fn prepare_current_frame(&mut self) {
        while self.next_note < self.snapshot.notes().len()
            && self.snapshot.notes()[self.next_note]
                .performance_gate()
                .on_frame
                < self.frame
        {
            let note_index = self.next_note;
            let note = &self.snapshot.notes()[note_index];
            if note.performance_gate().off_frame > self.frame {
                self.activate(note_index, self.frame);
            }
            self.next_note += 1;
        }
    }

    fn release_finished(&mut self, frame: i64) -> u64 {
        let mut ended = 0;
        for voice in &mut self.voices {
            if !voice.active {
                continue;
            }
            let next_start = self.snapshot.notes()[voice.note_index]
                .legato_to()
                .map(|index| self.snapshot.notes()[index].performance_gate().on_frame);
            let continues_now = next_start == Some(frame);
            if continues_now {
                continue;
            }
            if voice.end_frame <= frame {
                voice.active = false;
                ended += 1;
            } else if voice.gate_frame <= frame {
                if let VoiceSource::Physical(physical) = &mut voice.source {
                    physical.release();
                }
            }
        }
        ended
    }

    fn trigger_ready(&mut self, frame: i64) -> u64 {
        let mut started = 0;
        while self.next_note < self.snapshot.notes().len()
            && self.snapshot.notes()[self.next_note]
                .performance_gate()
                .on_frame
                <= frame
        {
            let note_index = self.next_note;
            if self.snapshot.notes()[note_index]
                .performance_gate()
                .off_frame
                > frame
            {
                self.activate(note_index, frame);
                started += 1;
            }
            self.next_note += 1;
        }
        started
    }

    fn activate(&mut self, note_index: usize, frame: i64) {
        let note = &self.snapshot.notes()[note_index];
        // PH gates are consumed by the persistent resonator schedule, never the
        // note voice pool. trigger_ready still counts them exactly once.
        if matches!(
            note.instrument_kind_ref(),
            InstrumentKind::BuiltinPhysics | InstrumentKind::BuiltinGuitar
        ) {
            return;
        }
        let gate_frame = note.performance_gate().off_frame;
        if frame >= gate_frame {
            return;
        }
        let mut end_frame = gate_frame;
        let predecessor = note.legato_from().and_then(|index| {
            self.voices.iter().position(|voice| {
                voice.active && voice.note_index == index && voice.gate_frame <= frame
            })
        });
        let previous = predecessor.map(|index| self.voices[index].source);
        let (slot, stolen) = predecessor.map_or_else(|| self.voice_slot(), |index| (index, false));
        if stolen {
            self.stolen_voices += 1;
        }
        let elapsed_frames = frame.saturating_sub(note.performance_gate().on_frame) as f64;
        let phase = (elapsed_frames * note.phase_step_radians()) % TAU;
        let mut left_gain = note.left_gain();
        let mut right_gain = note.right_gain();
        let source = match note.instrument_kind_ref() {
            InstrumentKind::Graph(spec) => VoiceSource::Graph(GraphVoice::new(
                **spec,
                f64::from(self.snapshot.sample_rate().get()),
                note.frequency_hz(),
                elapsed_frames,
                (gate_frame - note.performance_gate().on_frame) as f64,
                note_seed(note.event_id().as_str(), note.start_frame()),
            )),
            InstrumentKind::Pulse(spec) => VoiceSource::Pulse(PulseVoice::new(
                *spec,
                f64::from(self.snapshot.sample_rate().get()),
                elapsed_frames,
                (gate_frame - note.performance_gate().on_frame) as f64,
            )),
            InstrumentKind::BuiltinSine => VoiceSource::Sine,
            InstrumentKind::BuiltinPhysics | InstrumentKind::BuiltinGuitar => {
                unreachable!("PH note bypasses voice pool")
            }
            InstrumentKind::Synth(t) => {
                let seed = note_seed(note.event_id().as_str(), note.start_frame());
                let seed = if t.human_seed == 0 {
                    seed
                } else {
                    mix_bits(seed ^ u64::from(t.human_seed))
                };
                let accent = if note.articulation() == Articulation::Accent {
                    1.15
                } else {
                    1.0
                };
                let amplitude = f64::from(left_gain.hypot(right_gain));
                let factor =
                    (1.0 + variation(seed, 2) * f64::from(t.human_velocity_pct) / 100.0) * accent;
                let factor = if amplitude > 0.0 {
                    factor.min(1.0 / amplitude)
                } else {
                    factor
                } as f32;
                if t.human_velocity_pct != 0 || note.articulation() == Articulation::Accent {
                    left_gain *= factor;
                    right_gain *= factor;
                }
                let mut synth = ModalVoice::new(
                    *t,
                    note.frequency_hz(),
                    f64::from(self.snapshot.sample_rate().get()),
                    elapsed_frames,
                    if note.performance().has_extended_controls() {
                        (gate_frame - note.performance_gate().on_frame) as f64
                    } else {
                        (note.end_frame() - note.start_frame()) as f64
                    },
                    f64::from(left_gain.hypot(right_gain)).min(1.0),
                    seed,
                    note.articulation(),
                );
                if t.physical_voice {
                    let action =
                        PerformanceAction::new(*t, synth, elapsed_frames, note.performance());
                    let physical = match previous {
                        Some(VoiceSource::Physical(mut physical)) => {
                            physical.retarget(action);
                            physical
                        }
                        _ => PhysicalVoice::new(action),
                    };
                    end_frame = gate_frame.saturating_add(physical.tail_frames());
                    if let Some(index) = note.legato_to() {
                        end_frame =
                            end_frame.max(self.snapshot.notes()[index].performance_gate().on_frame);
                    }
                    VoiceSource::Physical(physical)
                } else {
                    synth.linked_to = note.legato_to().is_some();
                    if let Some(VoiceSource::Synth(previous)) = previous {
                        synth.continue_from(previous);
                    }
                    VoiceSource::Synth(synth)
                }
            }
            InstrumentKind::BuiltinSampler => VoiceSource::Sample {
                asset_index: note
                    .sample_asset_index()
                    .expect("scheduler resolves sampler asset indices"),
                position: elapsed_frames * note.sample_step,
                step: note.sample_step,
            },
        };
        let (initial_left, initial_right, gain_ramp) = if let Some(index) = predecessor {
            (
                self.voices[index].left_gain,
                self.voices[index].right_gain,
                (self.snapshot.sample_rate().get() / 200).max(1),
            )
        } else {
            (left_gain, right_gain, 0)
        };
        self.voices[slot] = Voice {
            active: true,
            note_index,
            gate_frame,
            end_frame,
            phase,
            phase_step: note.phase_step_radians(),
            source,
            bus_index: note.output_bus_index(),
            left_gain: initial_left,
            right_gain: initial_right,
            target_left_gain: left_gain,
            target_right_gain: right_gain,
            gain_ramp,
        };
    }

    fn voice_slot(&self) -> (usize, bool) {
        if let Some(index) = self.voices.iter().position(|voice| !voice.active) {
            return (index, false);
        }

        let index = self
            .voices
            .iter()
            .enumerate()
            .min_by_key(|(index, voice)| {
                let reserved = voice.gate_frame <= self.frame
                    && self.snapshot.notes()[voice.note_index]
                        .legato_to()
                        .is_some_and(|next| {
                            self.snapshot.notes()[next].performance_gate().on_frame >= self.frame
                        });
                let held = voice.gate_frame > self.frame;
                (reserved, held, voice.end_frame, voice.note_index, *index)
            })
            .map(|(index, _)| index)
            .expect("engine configuration guarantees at least one voice");
        (index, true)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EngineConfigError {
    ZeroVoices,
    PhysicsOfflineOnly,
    Physics(PhysicsError),
    Mixer(MixerConfigError),
    Plugins(PluginRuntimeConfigError),
}

impl fmt::Display for EngineConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PhysicsOfflineOnly => write!(
                formatter,
                "PH5 requires offline rendering; realtime solver is not qualified"
            ),
            Self::Physics(error) => write!(formatter, "PH5 preparation failed: {error}"),
            Self::ZeroVoices => write!(formatter, "maximum voice count must be greater than zero"),
            Self::Mixer(error) => error.fmt(formatter),
            Self::Plugins(error) => error.fmt(formatter),
        }
    }
}

impl Error for EngineConfigError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotSwapError {
    SampleRateMismatch { current: u32, replacement: u32 },
    BlockSizeMismatch { current: usize, replacement: usize },
    PluginGraphMismatch,
    SpatialSceneMismatch,
    BodyLayoutMismatch,
    PhysicsSnapshotUnsupported,
}

impl fmt::Display for SnapshotSwapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SampleRateMismatch {
                current,
                replacement,
            } => write!(
                formatter,
                "cannot replace a {current} Hz snapshot with a {replacement} Hz snapshot"
            ),
            Self::BlockSizeMismatch {
                current,
                replacement,
            } => write!(
                formatter,
                "cannot replace a {current}-frame mixer snapshot with a {replacement}-frame snapshot"
            ),
            Self::PluginGraphMismatch => write!(
                formatter,
                "cannot replace the prepared plugin graph inside the audio callback; restart the realtime session"
            ),
            Self::PhysicsSnapshotUnsupported => write!(
                formatter,
                "PH5 snapshot replacement is unsupported; restart the offline render"
            ),
            Self::BodyLayoutMismatch => write!(
                formatter,
                "acoustic body layout changed; restart realtime session"
            ),
            Self::SpatialSceneMismatch => write!(
                formatter,
                "cannot replace the prepared spatial scene inside the audio callback; restart the realtime session"
            ),
        }
    }
}

impl Error for SnapshotSwapError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessError {
    ChannelLengthMismatch { left: usize, right: usize },
    OutputChannelCountMismatch { expected: usize, actual: usize },
    InterleavedLengthMismatch { samples: usize, channels: usize },
    BlockExceedsPreparedSize { requested: usize, maximum: usize },
    BlockLengthOutsideI64,
    TimelineOverflow,
    SnapshotSampleRateMismatch { current: u32, replacement: u32 },
    SnapshotBlockSizeMismatch { current: usize, replacement: usize },
    SnapshotPluginGraphMismatch,
    SnapshotSpatialSceneMismatch,
    SnapshotBodyLayoutMismatch,
    SnapshotPhysicsUnsupported,
    PhysicsResetRequired,
    Physics(PhysicsError),
}

impl fmt::Display for ProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChannelLengthMismatch { left, right } => {
                write!(
                    formatter,
                    "stereo channel lengths differ: left={left}, right={right}"
                )
            }
            Self::OutputChannelCountMismatch { expected, actual } => write!(
                formatter,
                "audio API expected {expected} output channels but the spatial decoder has {actual}"
            ),
            Self::InterleavedLengthMismatch { samples, channels } => write!(
                formatter,
                "interleaved output has {samples} samples, not a whole number of {channels}-channel frames"
            ),
            Self::BlockExceedsPreparedSize { requested, maximum } => write!(
                formatter,
                "audio block has {requested} frames but the snapshot prepared only {maximum}"
            ),
            Self::BlockLengthOutsideI64 => {
                write!(formatter, "audio block length exceeds the i64 timeline")
            }
            Self::TimelineOverflow => write!(formatter, "audio transport timeline overflow"),
            Self::SnapshotSampleRateMismatch {
                current,
                replacement,
            } => write!(
                formatter,
                "realtime snapshot rate mismatch: current={current} Hz, replacement={replacement} Hz"
            ),
            Self::SnapshotBlockSizeMismatch {
                current,
                replacement,
            } => write!(
                formatter,
                "realtime snapshot block mismatch: current={current} frames, replacement={replacement} frames"
            ),
            Self::SnapshotPluginGraphMismatch => write!(
                formatter,
                "realtime plugin graph changed; restart the session to rebuild isolated hosts"
            ),
            Self::PhysicsResetRequired => write!(
                formatter,
                "PH5 aborted a frame; reset before processing again"
            ),
            Self::SnapshotPhysicsUnsupported => {
                write!(formatter, "PH5 snapshot replacement is unsupported")
            }
            Self::Physics(error) => write!(formatter, "PH5 simulation failed: {error}"),
            Self::SnapshotBodyLayoutMismatch => write!(
                formatter,
                "acoustic body layout changed; restart realtime session"
            ),
            Self::SnapshotSpatialSceneMismatch => write!(
                formatter,
                "realtime spatial scene changed; restart the session to rebuild output geometry"
            ),
        }
    }
}

impl Error for ProcessError {}

impl From<SnapshotSwapError> for ProcessError {
    fn from(error: SnapshotSwapError) -> Self {
        match error {
            SnapshotSwapError::SampleRateMismatch {
                current,
                replacement,
            } => Self::SnapshotSampleRateMismatch {
                current,
                replacement,
            },
            SnapshotSwapError::BlockSizeMismatch {
                current,
                replacement,
            } => Self::SnapshotBlockSizeMismatch {
                current,
                replacement,
            },
            SnapshotSwapError::PluginGraphMismatch => Self::SnapshotPluginGraphMismatch,
            SnapshotSwapError::SpatialSceneMismatch => Self::SnapshotSpatialSceneMismatch,
            SnapshotSwapError::BodyLayoutMismatch => Self::SnapshotBodyLayoutMismatch,
            SnapshotSwapError::PhysicsSnapshotUnsupported => Self::SnapshotPhysicsUnsupported,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProcessReport {
    pub frames: usize,
    pub started_notes: u64,
    pub ended_voices: u64,
    pub stolen_voices: u64,
    pub feedback_clamps: u64,
    pub captured_frames: u64,
    pub looped_capture_frames: u64,
    pub completed_capture_loops: u64,
    pub plugin_processed_nodes: u64,
    pub plugin_bypassed_nodes: u64,
    pub plugin_failed_nodes: u64,
}

impl ProcessReport {
    fn accumulate(&mut self, other: Self) {
        self.frames += other.frames;
        self.started_notes += other.started_notes;
        self.ended_voices += other.ended_voices;
        self.stolen_voices += other.stolen_voices;
        self.feedback_clamps += other.feedback_clamps;
        self.captured_frames += other.captured_frames;
        self.looped_capture_frames += other.looped_capture_frames;
        self.completed_capture_loops += other.completed_capture_loops;
        self.plugin_processed_nodes += other.plugin_processed_nodes;
        self.plugin_bypassed_nodes += other.plugin_bypassed_nodes;
        self.plugin_failed_nodes += other.plugin_failed_nodes;
    }
}

#[cfg(test)]
mod tests {
    use super::{ProcessError, SineEngine};
    use mcore_domain::{
        BipolarValue, Bus, BusId, Clock, ClockId, EventId, Frequency, Instrument, InstrumentId,
        InstrumentKind, Meter, MusicalDuration, MusicalTime, NoteEvent, Pitch, ProjectDocument,
        ProjectId, ProjectMetadata, Rational, Tempo, TimeUnit, Track, TrackId, Tuning, TuningId,
        TuningReference, UnitValue,
    };
    use mcore_scheduler::{SampleRate, prepare_snapshot, prepare_snapshot_with_spatial};
    use mcore_spatial::SpatialScene;
    use std::sync::Arc;

    fn overlapping_document() -> ProjectDocument {
        let clock_id = ClockId::parse("clock:main").expect("valid id");
        let tuning_id = TuningId::parse("tuning:19edo").expect("valid id");
        let instrument_id = InstrumentId::parse("instrument:sine").expect("valid id");
        let bus_id = BusId::parse("bus:master").expect("valid id");
        let note = |id: &str, degree: i64| {
            NoteEvent::new(
                EventId::parse(id).expect("valid id"),
                MusicalTime::new(clock_id.clone(), Rational::ZERO, TimeUnit::Beats),
                MusicalDuration::new(Rational::ONE, TimeUnit::Beats).expect("positive duration"),
                Pitch::Degree {
                    tuning: tuning_id.clone(),
                    degree,
                },
                UnitValue::new(Rational::ONE).expect("unit velocity"),
                BipolarValue::new(Rational::ZERO).expect("center pan"),
            )
        };

        ProjectDocument {
            metadata: ProjectMetadata::new(
                ProjectId::parse("project:engine-test").expect("valid id"),
                "Engine test",
                1,
            ),
            clocks: vec![Clock::new(
                clock_id.clone(),
                Tempo::new(Rational::from_integer(120)).expect("positive tempo"),
                Meter::new(4, 4).expect("valid meter"),
                None,
            )],
            tunings: vec![
                Tuning::equal_division(
                    tuning_id.clone(),
                    19,
                    Rational::from_integer(1200),
                    TuningReference::new(
                        0,
                        Frequency::from_hertz(440).expect("positive frequency"),
                    ),
                )
                .expect("valid tuning"),
            ],
            audio_assets: vec![],
            instruments: vec![Instrument::new(
                instrument_id.clone(),
                InstrumentKind::BuiltinSine,
            )],
            buses: vec![Bus::new(bus_id.clone(), None)],
            sends: vec![],
            automation: vec![],
            tracks: vec![Track::new(
                TrackId::parse("track:test").expect("valid id"),
                clock_id.clone(),
                instrument_id,
                bus_id,
                vec![
                    note("event:first", 0),
                    note("event:second", 7),
                    note("event:third", 11),
                ],
            )],
            arrangement: None,
        }
    }

    fn engine(maximum_voices: usize) -> SineEngine {
        let snapshot = prepare_snapshot(
            &overlapping_document(),
            SampleRate::new(48_000).expect("valid sample rate"),
        )
        .expect("valid schedule");
        SineEngine::new(Arc::new(snapshot), maximum_voices).expect("valid engine")
    }

    #[test]
    fn acoustic_profile() {
        use mcore_domain::{BodyModel, Timbre};
        use mcore_scheduler::prepare_snapshot_with_block;
        use std::time::Instant;
        let mut document = overlapping_document();
        let id = document.instruments[0].id().clone();
        document.instruments[0] = Instrument::new(
            id,
            InstrumentKind::Synth(Timbre {
                physical_voice: true,
                acoustic_body: BodyModel::synthetic_violin(),
                harmonics: 24,
                release_ms: 80,
                ..Timbre::default()
            }),
        );
        for rate in [44_100, 48_000, 96_000] {
            for block in [64, 256, 1024] {
                let snapshot =
                    prepare_snapshot_with_block(&document, SampleRate::new(rate).unwrap(), block)
                        .unwrap();
                assert_eq!(snapshot.bodies().len(), 1);
                assert!(
                    snapshot
                        .notes()
                        .iter()
                        .all(|note| note.body_index() == Some(0))
                );
                let mut engine = SineEngine::new(Arc::new(snapshot), 64).unwrap();
                let mut output = vec![0.0; block * 2];
                let mut samples = Vec::new();
                let mut started = 0;
                for _ in 0..(rate as usize / block) {
                    let before = Instant::now();
                    let report = engine.process_interleaved(&mut output).unwrap();
                    samples.push(before.elapsed().as_nanos());
                    started += report.started_notes;
                    assert_eq!(report.stolen_voices, 0);
                    assert!(output.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
                }
                assert_eq!(started, 3);
                samples.sort_unstable();
                let percentile = |p: usize| samples[(samples.len() - 1) * p / 100];
                println!(
                    "P6 DSP rate={rate} block={block} peak_polyphony=3 voices=64 p50_ns={} p95_ns={} p99_ns={}",
                    percentile(50),
                    percentile(95),
                    percentile(99)
                );
            }
        }
    }

    #[test]
    fn unequal_channel_buffers_are_rejected_without_moving_transport() {
        let mut engine = engine(4);
        let mut left = [0.0; 8];
        let mut right = [0.0; 7];

        assert_eq!(
            engine.process_block(&mut left, &mut right),
            Err(ProcessError::ChannelLengthMismatch { left: 8, right: 7 })
        );
        assert_eq!(engine.frame(), 0);
    }

    #[test]
    fn fixed_voice_pool_steals_deterministically() {
        let mut engine = engine(1);
        let capacity = engine.maximum_voices();
        let mut left = [0.0; 32];
        let mut right = [0.0; 32];

        let report = engine
            .process_block(&mut left, &mut right)
            .expect("block must render");

        assert_eq!(capacity, 1);
        assert_eq!(engine.maximum_voices(), capacity);
        assert_eq!(report.started_notes, 3);
        assert_eq!(report.stolen_voices, 2);
        assert_eq!(engine.active_voices(), 1);
        assert!(left.iter().any(|sample| *sample != 0.0));
    }

    #[test]
    fn ambisonic_scene_uses_four_channel_interleaved_output() {
        let spatial = SpatialScene::parse(
            "decoder ambisonic-foa
source master bus:master azimuth=45 elevation=10 gain=1
",
        )
        .expect("spatial scene");
        let snapshot = prepare_snapshot_with_spatial(
            &overlapping_document(),
            SampleRate::new(48_000).expect("valid sample rate"),
            64,
            spatial,
        )
        .expect("valid spatial schedule");
        let mut engine = SineEngine::new(Arc::new(snapshot), 4).expect("engine");
        let mut interleaved = vec![0.0; 64 * 4];

        let report = engine
            .process_interleaved(&mut interleaved)
            .expect("FOA block");

        assert_eq!(report.frames, 64);
        assert_eq!(engine.output_channels(), 4);
        assert!(interleaved.iter().any(|sample| *sample != 0.0));
        let mut left = [0.0; 1];
        let mut right = [0.0; 1];
        assert_eq!(
            engine.process_block(&mut left, &mut right),
            Err(ProcessError::OutputChannelCountMismatch {
                expected: 2,
                actual: 4,
            })
        );
    }

    #[test]
    fn replacing_a_snapshot_preserves_transport_and_rebuilds_active_voices() {
        let mut engine = engine(4);
        let mut left = [0.0; 128];
        let mut right = [0.0; 128];
        engine
            .process_block(&mut left, &mut right)
            .expect("initial block renders");
        let replacement = Arc::new(
            prepare_snapshot(
                &overlapping_document(),
                SampleRate::new(48_000).expect("valid sample rate"),
            )
            .expect("valid schedule"),
        );

        let previous = engine
            .replace_snapshot(Arc::clone(&replacement))
            .expect("matching sample rate");

        assert_eq!(engine.frame(), 128);
        assert_eq!(engine.active_voices(), 3);
        assert_eq!(engine.snapshot(), replacement.as_ref());
        assert_eq!(previous.sample_rate(), replacement.sample_rate());
    }
}
