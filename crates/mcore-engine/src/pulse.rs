//! Fixed-work periodic DSP. Frequency changes are integrated analytically.
use mcore_domain::PulseSpec;
use std::f64::consts::{PI, TAU};
#[derive(Clone, Copy, Debug)]
pub(crate) struct PulseVoice {
    spec: PulseSpec,
    weights: [f64; 32],
    norm: f64,
    sample_rate: f64,
    elapsed: f64,
    duration: f64,
}
impl PulseVoice {
    pub(crate) fn new(spec: PulseSpec, sample_rate: f64, elapsed: f64, duration: f64) -> Self {
        let mut weights = [0.0; 32];
        let mut norm = 0.0;
        for (i, w) in weights
            .iter_mut()
            .take(usize::from(spec.harmonics()))
            .enumerate()
        {
            let n = (i + 1) as f64;
            let coefficient = 2.0 * (PI * n * spec.duty().to_f64()).sin() / (PI * n);
            *w = if spec.is_difference() {
                coefficient * coefficient / 2.0
            } else {
                coefficient
            };
            norm += w.abs();
        }
        Self {
            spec,
            weights,
            norm: norm.max(1e-12),
            sample_rate,
            elapsed,
            duration: duration.max(1.0),
        }
    }
    pub(crate) fn next(&mut self) -> f32 {
        let p = self.elapsed / self.duration;
        let hz = self.spec.rate().at(p);
        let phase =
            (self.spec.rate().integral(p) * self.duration / self.sample_rate).rem_euclid(1.0) * TAU;
        let mut value = 0.0;
        for (i, w) in self
            .weights
            .iter()
            .take(usize::from(self.spec.harmonics()))
            .enumerate()
        {
            let n = (i + 1) as f64;
            // Smooth fade between 40% and 45% of sample rate; no partial at Nyquist.
            let taper = ((0.45 - n * hz / self.sample_rate) / 0.05).clamp(0.0, 1.0);
            value += w * (phase * n).cos() * taper;
        }
        // 2ms edge ramp removes gate clicks. Envelope is evaluated at sample time.
        let edge = (self.elapsed / (0.002 * self.sample_rate))
            .min((self.duration - self.elapsed) / (0.002 * self.sample_rate))
            .clamp(0.0, 1.0);
        self.elapsed += 1.0;
        (value / self.norm * self.spec.amplitude().at(p) * edge) as f32
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use mcore_domain::{ControlCurve, Rational};
    fn spec() -> PulseSpec {
        PulseSpec::new(
            ControlCurve::constant(Rational::from_integer(1760)),
            Rational::new(1, 10).unwrap(),
            ControlCurve::constant(Rational::ONE),
            16,
        )
        .unwrap()
    }
    #[test]
    fn finite_bounded_and_seek_consistent() {
        let mut a = PulseVoice::new(spec(), 48000.0, 0.0, 48000.0);
        let mut peak = 0.0_f32;
        for _ in 0..10000 {
            let x = a.next();
            assert!(x.is_finite());
            peak = peak.max(x.abs());
        }
        let mut b = PulseVoice::new(spec(), 48000.0, 10000.0, 48000.0);
        for _ in 0..1000 {
            assert_eq!(a.next(), b.next());
        }
        assert!(peak > 0.01 && peak <= 1.0);
    }
    #[test]
    fn difference_matches_frequency() {
        let p = PulseSpec::heterodyne(
            Rational::from_integer(42000),
            Rational::from_integer(42880),
            Rational::new(1, 10).unwrap(),
            ControlCurve::constant(Rational::ONE),
            8,
        )
        .unwrap();
        assert_eq!(p.rate().at(0.5), 880.0);
        assert!(p.is_difference());
    }
}
