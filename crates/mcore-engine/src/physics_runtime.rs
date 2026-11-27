//! PH5 offline reference instrument. Score gates prescribe force; resonators
//! belong to the instrument instance, not the legacy voice allocator.
use mcore_domain::{InstrumentId, InstrumentKind, TrackId};
use mcore_mixer::StereoFrame;
use mcore_physics::{
    PhysicsError, coupling, mechanics, oscillator::OperatingEnvelope, string, units::*,
};
use mcore_scheduler::ExecutionSnapshot;

const GRID: usize = 16;
const LENGTH: f64 = 0.65;
const DENSITY: f64 = 0.004;
const FORCE_N: f64 = 0.01;
const OBSERVATION_GAIN: f64 = 240.0;

type Result<T> = std::result::Result<T, PhysicsError>;

/// Stable identity within a prepared score. Exact resolved Hz bits identify
/// a fixed resonator; no MIDI rounding and no hidden retuning of state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct InstrumentInstanceId {
    track: TrackId,
    instrument: InstrumentId,
    bus: usize,
}

#[derive(Debug, Clone, Copy)]
struct Gate {
    on: i64,
    off: i64,
    amplitude: f64,
    pressure_start: f64,
    pressure_end: f64,
}

impl Gate {
    fn force(self, frame: i64, rate: f64) -> f64 {
        if frame < self.on || frame >= self.off {
            return 0.0;
        }
        let elapsed = (frame - self.on) as f64 + 0.5;
        let duration = (self.off - self.on) as f64;
        let edge = (rate * 0.001).min(duration * 0.5);
        let ramp = (elapsed.min(duration - elapsed) / edge).min(1.0);
        let envelope = 0.5 - 0.5 * (std::f64::consts::PI * ramp).cos();
        let pressure =
            self.pressure_start + (self.pressure_end - self.pressure_start) * elapsed / duration;
        FORCE_N * self.amplitude * pressure * envelope
    }
}

pub(crate) struct Resonator {
    instance: InstrumentInstanceId,
    hz_bits: u64,
    rate: f64,
    substeps: usize,
    model: coupling::Model<1>,
    state: coupling::State<1>,
    initial: coupling::State<1>,
    gates: Vec<Gate>,
    cursor: usize,
}

impl Resonator {
    fn prepare(instance: InstrumentInstanceId, hz: f64, rate: f64) -> Result<Self> {
        if !(40.0..=800.0).contains(&hz) || !(44100.0..=96000.0).contains(&rate) {
            return Err(PhysicsError::OutsideEnvelope);
        }
        // Unloaded pinned/free string: c = 4 L f. Coupling shifts the actual
        // resonances; the requested pitch is not a calibrated sounding pitch.
        let speed = 4.0 * LENGTH * hz;
        let substeps = (speed * GRID as f64 / (LENGTH * rate * 0.8))
            .ceil()
            .max(1.0) as usize;
        let dt = Seconds::new(1.0 / (rate * substeps as f64))?;
        let string_model = string::Model::prepare(string::Config {
            length: Meters::new(LENGTH)?,
            density: KilogramsPerMeter::new(DENSITY)?,
            tension: Newtons::new(DENSITY * speed * speed)?,
            rigidity: NewtonMetersSquared::new(0.0)?,
            sigma0: PerSecond::new(5.0)?,
            sigma1: SquareMetersPerSecond::new(0.001)?,
            left: string::Boundary::Pinned,
            right: string::Boundary::Free,
            intervals: GRID,
            dt,
            max_displacement: Meters::new(0.05)?,
            max_velocity: MetersPerSecond::new(100.0)?,
            max_force: Newtons::new(10.0)?,
            max_slope: 0.2,
        })?;
        let body = mechanics::Model::prepare(
            [mechanics::Coordinate::mode(
                Kilograms::new(0.012)?,
                Hertz::new(137.0)?,
                0.025,
            )?],
            &[],
            OperatingEnvelope {
                max_displacement: Meters::new(0.05)?,
                max_velocity: MetersPerSecond::new(100.0)?,
                max_force: Newtons::new(10.0)?,
            },
            dt,
        )?;
        let ss = string_model.initialize(&[0.0; GRID + 1], &[0.0; GRID + 1], &[])?;
        let bs = body.initialize([Meters::new(0.0)?], [MetersPerSecond::new(0.0)?])?;
        let model = coupling::Model::prepare(
            string_model,
            body,
            coupling::Link {
                position: Meters::new(LENGTH)?,
                body_weights: [1.0],
                stiffness: NewtonsPerMeter::new(120.0)?,
                damping: NewtonSecondsPerMeter::new(0.025)?,
                radiation_resistance: NewtonSecondsPerMeter::new(0.03)?,
            },
        )?;
        let state = model.initialize(ss, bs)?;
        Ok(Self {
            instance,
            hz_bits: hz.to_bits(),
            rate,
            substeps,
            model,
            initial: state.clone(),
            state,
            gates: Vec::new(),
            cursor: 0,
        })
    }

    pub(crate) fn bus_index(&self) -> usize {
        self.instance.bus
    }

    pub(crate) fn step(&mut self, frame: i64) -> Result<StereoFrame> {
        while self.cursor < self.gates.len() && frame >= self.gates[self.cursor].off {
            self.cursor += 1;
        }
        // Skip only the exact zero prehistory before the first gate. Once
        // excited, the same state advances through silence and all later gates.
        if self.cursor == 0 && self.gates.first().is_none_or(|gate| frame < gate.on) {
            return Ok(StereoFrame::ZERO);
        }
        let force = self
            .gates
            .get(self.cursor)
            .map_or(0.0, |gate| gate.force(frame, self.rate));
        let load = [string::PointForce {
            position: Meters::new(LENGTH * 0.313)?,
            force: Newtons::new(force)?,
        }];
        let mut velocity = 0.0;
        for _ in 0..self.substeps {
            let report = self
                .model
                .step(&mut self.state, &load, [Newtons::new(0.0)?])?;
            velocity += report.body_velocity.get();
        }
        // Uncalibrated velocity observation, not pressure in Pa. Simple box
        // average across substeps (not a qualified anti-aliasing filter).
        let sample = (OBSERVATION_GAIN * velocity / self.substeps as f64
            * std::f64::consts::FRAC_1_SQRT_2) as f32;
        if !sample.is_finite() {
            return Err(PhysicsError::NumericalFailure);
        }
        Ok(StereoFrame {
            left: sample,
            right: sample,
        })
    }

    fn reset(&mut self) {
        self.state = self.initial.clone();
        self.cursor = 0;
    }
}

pub(crate) struct PhysicsRuntime {
    resonators: Vec<Resonator>,
}

impl PhysicsRuntime {
    pub(crate) fn has_notes(snapshot: &ExecutionSnapshot) -> bool {
        snapshot.physics_resonator_count() != 0
    }

    pub(crate) fn prepare(snapshot: &ExecutionSnapshot) -> Result<Self> {
        let mut resonators = Vec::<Resonator>::with_capacity(snapshot.physics_resonator_count());
        let rate = f64::from(snapshot.sample_rate().get());
        for note in snapshot.notes() {
            if note.instrument_kind() != InstrumentKind::BuiltinPhysics {
                continue;
            }
            let instance = InstrumentInstanceId {
                track: note.track_id().clone(),
                instrument: note.instrument_id().clone(),
                bus: note.output_bus_index(),
            };
            let index = match resonators
                .iter()
                .position(|r| r.instance == instance && r.hz_bits == note.frequency_hz().to_bits())
            {
                Some(index) => index,
                None => {
                    if resonators.len() >= 32 {
                        return Err(PhysicsError::OutsideEnvelope);
                    }
                    resonators.push(Resonator::prepare(instance, note.frequency_hz(), rate)?);
                    resonators.len() - 1
                }
            };
            let timing = note.performance_gate();
            let gesture = note.performance();
            let amplitude = f64::from(note.left_gain()).hypot(f64::from(note.right_gain()));
            let gates = &mut resonators[index].gates;
            if timing.on_frame < 0
                || timing.on_frame >= timing.off_frame
                || gates.last().is_some_and(|g| g.off > timing.on_frame)
                || !amplitude.is_finite()
                || amplitude > 1.000001
            {
                return Err(PhysicsError::InvalidParameter);
            }
            gates.push(Gate {
                on: timing.on_frame,
                off: timing.off_frame,
                amplitude,
                pressure_start: f64::from(gesture.pressure_start) / 100.0,
                pressure_end: f64::from(gesture.pressure_end) / 100.0,
            });
        }
        if resonators.len() != snapshot.physics_resonator_count() {
            return Err(PhysicsError::InvalidParameter);
        }
        Ok(Self { resonators })
    }

    pub(crate) fn resonators_mut(&mut self) -> &mut [Resonator] {
        &mut self.resonators
    }
    pub(crate) fn reset(&mut self) {
        for resonator in &mut self.resonators {
            resonator.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn force_is_bounded_and_gate_does_not_own_state() {
        let gate = Gate {
            on: 20,
            off: 100,
            amplitude: 0.8,
            pressure_start: 0.2,
            pressure_end: 0.9,
        };
        assert_eq!(gate.force(19, 48000.0), 0.0);
        assert_eq!(gate.force(100, 48000.0), 0.0);
        for i in 20..100 {
            assert!((0.0..=FORCE_N).contains(&gate.force(i, 48000.0)));
        }
        let mut resonator = Resonator::prepare(
            InstrumentInstanceId {
                track: TrackId::parse("track:ph5").unwrap(),
                instrument: InstrumentId::parse("instrument:ph5").unwrap(),
                bus: 0,
            },
            110.0,
            48000.0,
        )
        .unwrap();
        resonator.gates.extend([
            gate,
            Gate {
                on: 200,
                off: 280,
                ..gate
            },
        ]);
        let mut output = Vec::new();
        for frame in 0..400 {
            output.push(resonator.step(frame).unwrap().left);
        }
        assert!(output[..20].iter().all(|v| *v == 0.0));
        assert!(output[100..200].iter().any(|v| v.abs() > 1e-8));
        assert!(output[280..].iter().any(|v| v.abs() > 1e-8));
        resonator.reset();
        for (i, expected) in output.iter().enumerate() {
            assert_eq!(resonator.step(i as i64).unwrap().left, *expected);
        }
    }
}
