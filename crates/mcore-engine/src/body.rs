//! Linear modal radiation, independent of the lifetime of any note.
use super::Resonator;
use mcore_domain::BodyModel;
use mcore_mixer::StereoFrame;
use mcore_scheduler::InstrumentBody;

#[derive(Clone, Copy, Debug)]
pub(super) struct BodyRuntime {
    pub bus_index: usize,
    modes: [Resonator; 32],
    gains: [f64; 32],
    dry: f32,
    coupling: f64,
    drive: f64,
}

impl BodyRuntime {
    pub fn new(spec: &InstrumentBody, rate: f64) -> Self {
        Self::from_model(spec.bus_index, spec.model, rate)
    }

    fn from_model(bus_index: usize, model: BodyModel, rate: f64) -> Self {
        let mut modes = [Resonator::default(); 32];
        let mut gains = [0.0; 32];
        for (i, m) in model.modes.iter().enumerate() {
            if m.frequency_hz > 0 && f64::from(m.frequency_hz) < rate / 2.0 {
                let radius = (-6.90775527898 / (rate * f64::from(m.t60_ms) / 1000.0)).exp();
                let (sin, cos) =
                    (std::f64::consts::TAU * f64::from(m.frequency_hz) / rate).sin_cos();
                modes[i] = Resonator {
                    real: 0.0,
                    imag: 0.0,
                    cos: radius * cos,
                    sin: radius * sin,
                    drive_gain: 1.0 - radius,
                };
                gains[i] = f64::from(m.signed_gain) / 1000.0;
            }
        }
        // Fixed gain normalization at preparation, never per frame or per note.
        let scale = gains.iter().map(|g| g.abs()).sum::<f64>().max(1.0);
        for g in &mut gains {
            *g /= scale;
        }
        Self {
            bus_index,
            modes,
            gains,
            dry: f32::from(model.dry_pct) / 100.0,
            coupling: f64::from(model.coupling_pct) / 100.0,
            drive: 0.0,
        }
    }

    pub fn input(&mut self, frame: StereoFrame) -> StereoFrame {
        self.drive += f64::from(frame.left + frame.right) * std::f64::consts::FRAC_1_SQRT_2;
        StereoFrame {
            left: frame.left * self.dry,
            right: frame.right * self.dry,
        }
    }

    pub fn next(&mut self) -> StereoFrame {
        let drive = std::mem::take(&mut self.drive);
        let mut sample = 0.0;
        for (mode, gain) in self.modes.iter_mut().zip(self.gains) {
            if gain != 0.0 {
                sample += gain * mode.next(drive);
            }
        }
        let center = (sample * self.coupling * std::f64::consts::FRAC_1_SQRT_2) as f32;
        StereoFrame {
            left: center,
            right: center,
        }
    }

    pub fn reset(&mut self) {
        self.drive = 0.0;
        for mode in &mut self.modes {
            mode.real = 0.0;
            mode.imag = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcore_domain::BodyMode;

    #[test]
    fn impulse_is_linear_stable_and_has_a_tail() {
        for rate in [44100.0, 48000.0, 96000.0] {
            let mut model = BodyModel {
                enabled: true,
                dry_pct: 0,
                coupling_pct: 100,
                ..BodyModel::default()
            };
            model.modes[0] = BodyMode {
                frequency_hz: 1000,
                t60_ms: 100,
                signed_gain: 1000,
            };
            let mut body = BodyRuntime::from_model(0, model, rate);
            let mut twice = body;
            let impulse = StereoFrame {
                left: 0.25,
                right: 0.25,
            };
            body.input(impulse);
            twice.input(impulse);
            twice.input(impulse);
            let mut peak = 0.0f32;
            let mut late = 0.0f32;
            for i in 0..(rate as usize / 5) {
                let x = body.next().left;
                assert!(x.is_finite());
                assert!((twice.next().left - 2.0 * x).abs() < 1e-7);
                peak = peak.max(x.abs());
                if i >= rate as usize / 10 {
                    late = late.max(x.abs());
                }
            }
            assert!(peak > 0.0 && late < peak * 0.002);
            body.reset();
            assert_eq!(body.next().left, 0.0);
        }
    }
}
