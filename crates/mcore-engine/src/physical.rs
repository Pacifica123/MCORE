//! Opt-in continuous instrument state. Score time is owned by the scheduler;
//! a performance action supplies targets, not oscillator or resonator history.
use super::{ModalVoice, Resonator, TAU, noise_at};
use mcore_domain::{PerformanceGesture, Timbre};

#[derive(Clone, Copy, Debug, Default)]
struct ModeTarget {
    hz: f64,
    start: f64,
    end: f64,
    damping: f64,
    initial_phase: f64,
}

/// Immutable per-event targets plus the local offset used for transport rebuild.
#[derive(Clone, Copy, Debug)]
pub(super) struct PerformanceAction {
    modes: [ModeTarget; 32],
    dt: f64,
    duration: f64,
    elapsed: f64,
    attack: f64,
    release_frames: i64,
    body_frames: i64,
    fundamental: f64,
    pitch_start: f64,
    pitch_end: f64,
    vibrato_start: f64,
    vibrato_end: f64,
    vibrato_omega: f64,
    excitation_start: f64,
    excitation_end: f64,
    glide: f64,
    smooth: f64,
    harmonic_mix: f64,
    noise_mix: f64,
    noise_color: f64,
    transient_mix: f64,
    transient_decay: f64,
    resonance_mix: f64,
    body_drive: f64,
    resonator_hz: [u32; 2],
    resonator_decay_ms: u32,
    seed: u64,
    lanes: [mcore_domain::GestureLane; 10],
}

impl PerformanceAction {
    pub(super) fn new(
        t: Timbre,
        modal: ModalVoice,
        elapsed_frames: f64,
        gesture: PerformanceGesture,
    ) -> Self {
        let mut modes = [ModeTarget::default(); 32];
        for (target, source) in modes.iter_mut().zip(&modal.modes[..modal.count]) {
            *target = ModeTarget {
                hz: source.hz,
                start: source.weight,
                end: source.weight_end,
                damping: source.damping,
                initial_phase: source.phase_offset,
            };
        }
        let body_frames = if t.resonance_mix > 0 {
            (f64::from(t.resonator_decay_ms) / (1000.0 * modal.dt)).ceil() as i64
        } else {
            0
        };
        Self {
            modes,
            dt: modal.dt,
            duration: modal.duration,
            elapsed: elapsed_frames * modal.dt,
            attack: modal.attack,
            release_frames: (modal.release / modal.dt).ceil() as i64,
            body_frames,
            fundamental: modal.fundamental,
            pitch_start: modal.pitch_start,
            pitch_end: modal.pitch_end,
            vibrato_start: modal.vibrato_start,
            vibrato_end: modal.vibrato,
            vibrato_omega: modal.vibrato_omega,
            excitation_start: modal.excitation_start * f64::from(gesture.pressure_start) / 100.0,
            excitation_end: modal.excitation_end * f64::from(gesture.pressure_end) / 100.0,
            glide: modal.glide_time,
            smooth: 1.0 - (-modal.dt * 1000.0 / f64::from(t.control_ms.max(1))).exp(),
            harmonic_mix: modal.harmonic_mix,
            noise_mix: modal.noise_mix,
            noise_color: modal.noise_color,
            transient_mix: modal.transient_mix,
            transient_decay: modal.transient_decay,
            resonance_mix: modal.resonance_mix,
            body_drive: f64::from(t.body_drive) / 100.0,
            resonator_hz: [t.resonator1_hz, t.resonator2_hz],
            resonator_decay_ms: t.resonator_decay_ms,
            seed: modal.seed,
            lanes: gesture.lanes,
        }
    }

    fn excitation_at(&self, p: f64) -> f64 {
        let mut value = lerp(self.excitation_start, self.excitation_end, p);
        for index in [0, 7, 8] {
            if self.lanes[index].len != 0 {
                value *= self.lanes[index].value(p, 100.0) / 100.0;
            }
        }
        value
    }

    fn progress(&self, age: f64) -> f64 {
        (age / self.duration.max(self.dt)).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ModeState {
    phase: f64,
    ratio: f64,
    weight: f64,
}

/// The state is owned by a fixed voice slot, not by the scheduled note.
/// Retarget replaces only performance targets; release closes the excitation gate.
#[derive(Clone, Copy, Debug)]
pub(super) struct PhysicalVoice {
    action: PerformanceAction,
    modes: [ModeState; 32],
    resonators: [Resonator; 2],
    age: f64,
    physical_age: f64,
    pitch_hz: f64,
    glide_from: f64,
    vibrato_phase: f64,
    vibrato_depth: f64,
    excitation: f64,
    envelope: f64,
    release_from: f64,
    released: Option<i64>,
    noise_frame: u64,
    seed: u64,
    linked: bool,
    color_control: f64,
    noise_control: f64,
    position_control: f64,
    vibrato_rate: f64,
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

impl PhysicalVoice {
    pub(super) fn new(action: PerformanceAction) -> Self {
        let p = action.progress(action.elapsed);
        let pitch_hz = action.fundamental * lerp(action.pitch_start, action.pitch_end, p);
        let mut modes = [ModeState::default(); 32];
        for (state, target) in modes.iter_mut().zip(&action.modes) {
            if target.hz > 0.0 {
                state.ratio = target.hz / action.fundamental;
                state.weight = lerp(target.start, target.end, p);
                state.phase = (target.initial_phase + TAU * target.hz * action.elapsed) % TAU;
            }
        }
        let resonators = action
            .resonator_hz
            .map(|hz| Resonator::new(hz, action.resonator_decay_ms, 1.0 / action.dt));
        Self {
            action,
            modes,
            resonators,
            age: action.elapsed,
            physical_age: action.elapsed,
            pitch_hz,
            glide_from: pitch_hz,
            vibrato_phase: (action.elapsed * action.vibrato_omega) % TAU,
            vibrato_depth: if action.lanes[4].len != 0 {
                2f64.powf(action.lanes[4].value(p, 0.0) / 1200.0) - 1.0
            } else {
                lerp(action.vibrato_start, action.vibrato_end, p)
            },
            excitation: action.excitation_at(p),
            envelope: (action.elapsed / action.attack.max(action.dt)).clamp(0.0, 1.0),
            release_from: 0.0,
            released: None,
            noise_frame: (action.elapsed / action.dt) as u64,
            seed: action.seed,
            linked: false,
            color_control: action.lanes[1].value(p, 50.0),
            noise_control: action.lanes[2].value(p, 100.0),
            position_control: action.lanes[9].value(p, 0.0),
            vibrato_rate: action.lanes[5].value(p, action.vibrato_omega * 1000.0 / TAU),
        }
    }

    pub(super) fn retarget(&mut self, action: PerformanceAction) {
        self.glide_from = self.pitch_hz;
        self.action = action;
        self.age = 0.0;
        self.linked = true;
        self.released = None;
        // Do not reset amplitude, vibrato LFO, mode phases, noise or body state.
    }

    pub(super) fn tail_frames(&self) -> i64 {
        self.action
            .release_frames
            .saturating_add(self.action.body_frames)
    }

    pub(super) fn release(&mut self) {
        if self.released.is_none() {
            self.release_from = self.envelope;
            self.released = Some(0);
        }
    }

    pub(super) fn next(&mut self) -> f32 {
        let a = &self.action;
        let p = a.progress(self.age);
        let k = a.smooth;
        if self.released.is_none() {
            let pitch_offset = a.lanes[3].value(p, 0.0);
            let target_hz = a.fundamental
                * lerp(a.pitch_start, a.pitch_end, p)
                * if pitch_offset == 0.0 {
                    1.0
                } else {
                    2f64.powf(pitch_offset / 1200.0)
                };
            let glide = if self.linked && a.glide > 0.0 {
                (self.age / a.glide).clamp(0.0, 1.0)
            } else {
                1.0
            };
            self.pitch_hz = lerp(self.glide_from, target_hz, glide);
            self.vibrato_depth = lerp(
                self.vibrato_depth,
                if a.lanes[4].len != 0 {
                    2f64.powf(a.lanes[4].value(p, 0.0) / 1200.0) - 1.0
                } else {
                    lerp(a.vibrato_start, a.vibrato_end, p)
                },
                k,
            );
            self.excitation = lerp(self.excitation, a.excitation_at(p), k);
            self.color_control = lerp(self.color_control, a.lanes[1].value(p, 50.0), k);
            self.noise_control = lerp(self.noise_control, a.lanes[2].value(p, 100.0), k);
            self.position_control = lerp(self.position_control, a.lanes[9].value(p, 0.0), k);
            self.vibrato_rate = lerp(
                self.vibrato_rate,
                a.lanes[5].value(p, a.vibrato_omega * 1000.0 / TAU),
                k,
            );
            self.envelope = (self.envelope + a.dt / a.attack.max(a.dt)).min(1.0);
        } else if let Some(n) = self.released {
            self.envelope =
                self.release_from * (1.0 - n as f64 / a.release_frames.max(1) as f64).max(0.0);
            if a.release_frames == 0 {
                self.envelope = 0.0;
            }
        }
        let frequency = self.pitch_hz * (1.0 + self.vibrato_depth * self.vibrato_phase.sin());
        let omega = if a.lanes[5].len == 0 {
            a.vibrato_omega
        } else {
            TAU * self.vibrato_rate / 1000.0
        };
        self.vibrato_phase = (self.vibrato_phase + omega * a.dt) % TAU;
        let mut harmonic = 0.0;
        // Modes that enter/leave the band are smoothly faded, never abruptly reset.
        for (state, target) in self.modes.iter_mut().zip(&a.modes) {
            if target.hz > 0.0 {
                state.ratio = target.hz / a.fundamental;
            }
            if state.ratio == 0.0 {
                continue;
            }
            let damping = if target.damping == 0.0 {
                1.0
            } else {
                (-target.damping * self.physical_age).exp()
            };
            let weight = lerp(target.start, target.end, p) * damping;
            state.weight = lerp(state.weight, weight, k);
            let hz = frequency * state.ratio;
            let limit = ((0.5 / a.dt - hz) / (0.025 / a.dt)).clamp(0.0, 1.0);
            let tilt = if a.lanes[1].len == 0 {
                1.0
            } else {
                // Bounded tilt, not frame normalization: high partials change more.
                let alpha = (self.color_control / 100.0).clamp(0.0, 1.0);
                lerp(1.0 / state.ratio.max(1.0), 1.0, alpha)
            };
            let bow = if a.lanes[9].len == 0 {
                1.0
            } else {
                let pos = 0.02 + 0.38 * self.position_control / 100.0;
                (std::f64::consts::PI * state.ratio * pos).sin().abs()
            };
            harmonic += state.phase.sin() * state.weight * limit * tilt * bow;
            state.phase = (state.phase + TAU * hz * a.dt) % TAU;
        }
        let white = noise_at(self.seed, self.noise_frame);
        let prior = noise_at(self.seed, self.noise_frame.wrapping_sub(1));
        self.noise_frame = self.noise_frame.wrapping_add(1);
        let color = 2.0 * a.noise_color - 1.0;
        let noise = (white - color * prior) / (1.0 + color.abs());
        let noise = if a.lanes[2].len == 0 {
            noise
        } else {
            noise * (self.noise_control / 100.0)
        };
        let transient = if self.linked || self.released.is_some() {
            0.0
        } else {
            white
                * (-a.transient_decay * self.physical_age).exp()
                * (self.physical_age / 0.001).min(1.0)
                * (a.lanes[6].value(p, 100.0) / 100.0)
        };
        let excitation = self.envelope * self.excitation;
        let source =
            (a.harmonic_mix * harmonic + a.noise_mix * noise + a.transient_mix * transient)
                * excitation;
        let drive = (a.body_drive * harmonic + (1.0 - a.body_drive) * (noise + transient) * 0.5)
            * excitation;
        let mut body = 0.0;
        if a.resonance_mix > 0.0 {
            for resonator in &mut self.resonators {
                body += resonator.next(drive) * 0.5;
            }
        }
        let fade = if let Some(n) = self.released {
            let remaining = a
                .release_frames
                .saturating_add(a.body_frames)
                .saturating_sub(n);
            self.released = Some(n.saturating_add(1));
            (remaining as f64 * a.dt / 0.005).clamp(0.0, 1.0)
        } else {
            self.age += a.dt;
            1.0
        };
        self.physical_age += a.dt;
        ((source + a.resonance_mix * body) * fade) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcore_domain::Articulation;

    fn action(t: Timbre, hz: f64, seed: u64) -> PerformanceAction {
        let modal = ModalVoice::new(
            t,
            hz,
            48_000.0,
            0.0,
            24_000.0,
            0.8,
            seed,
            Articulation::Normal,
        );
        PerformanceAction::new(t, modal, 0.0, PerformanceGesture::DEFAULT)
    }

    #[test]
    fn retarget_preserves_physical_state() {
        let t = Timbre {
            physical_voice: true,
            harmonics: 12,
            resonance_mix: 25,
            resonator1_hz: 440,
            vibrato_cents: 20,
            glide_ms: 30,
            ..Timbre::default()
        };
        let mut voice = PhysicalVoice::new(action(t, 440.0, 1));
        for _ in 0..5000 {
            assert!(voice.next().is_finite());
        }
        let before = voice;
        voice.retarget(action(t, 660.0, 2));
        assert_eq!(voice.age, 0.0);
        assert_eq!(voice.physical_age, before.physical_age);
        assert_eq!(voice.envelope, before.envelope);
        assert_eq!(voice.excitation, before.excitation);
        assert_eq!(voice.vibrato_phase, before.vibrato_phase);
        assert_eq!(voice.vibrato_depth, before.vibrato_depth);
        assert_eq!(voice.noise_frame, before.noise_frame);
        assert_eq!(voice.seed, before.seed);
        assert_eq!(voice.modes[0].phase, before.modes[0].phase);
        assert_eq!(voice.modes[0].weight, before.modes[0].weight);
        assert_eq!(voice.resonators[0].real, before.resonators[0].real);
        assert_eq!(voice.resonators[0].imag, before.resonators[0].imag);
        assert_eq!(voice.released, None);
        assert!(voice.next().is_finite());
        assert_eq!(voice.pitch_hz, before.pitch_hz);
    }

    #[test]
    fn release_is_independent_and_idempotent() {
        let t = Timbre {
            physical_voice: true,
            release_ms: 50,
            resonance_mix: 25,
            resonator1_hz: 440,
            resonator_decay_ms: 120,
            ..Timbre::default()
        };
        let mut voice = PhysicalVoice::new(action(t, 440.0, 1));
        for _ in 0..24000 {
            voice.next();
        }
        voice.release();
        let tail = voice.tail_frames();
        let mut power = 0.0;
        for _ in 0..tail {
            voice.release();
            let x = voice.next();
            assert!(x.is_finite());
            power += x * x;
        }
        assert!(power > 0.0);
        assert_eq!(voice.released, Some(tail));
        assert_eq!(voice.next(), 0.0);
    }
}
