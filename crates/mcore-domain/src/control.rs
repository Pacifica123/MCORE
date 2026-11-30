//! Bounded linear control curves on normalized time [0, 1]. Exact source points.
use crate::Rational;

pub const MAX_CONTROL_POINTS: usize = 8;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControlCurve {
    points: [(Rational, Rational); MAX_CONTROL_POINTS],
    len: u8,
}
impl ControlCurve {
    pub const fn constant(value: Rational) -> Self {
        Self {
            points: [(Rational::ZERO, value); MAX_CONTROL_POINTS],
            len: 1,
        }
    }
    pub fn linear(points: &[(Rational, Rational)]) -> Option<Self> {
        if !(2..=MAX_CONTROL_POINTS).contains(&points.len())
            || points.first()?.0 != Rational::ZERO
            || points.last()?.0 != Rational::ONE
            || points
                .windows(2)
                .any(|p| p[0].0 >= p[1].0 || p[0].0.to_f64() >= p[1].0.to_f64())
        {
            return None;
        }
        let mut curve = Self::constant(Rational::ZERO);
        curve.points[..points.len()].copy_from_slice(points);
        curve.len = points.len() as u8;
        Some(curve)
    }
    pub fn points(&self) -> &[(Rational, Rational)] {
        &self.points[..usize::from(self.len)]
    }
    pub fn within(&self, min: Rational, max: Rational) -> bool {
        self.points().iter().all(|(_, v)| *v >= min && *v <= max)
    }
    pub fn at(&self, position: f64) -> f64 {
        let x = position.clamp(0.0, 1.0);
        for p in self.points().windows(2) {
            let (a, b) = (p[0].0.to_f64(), p[1].0.to_f64());
            if x <= b {
                let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
                return p[0].1.to_f64() * (1.0 - t) + p[1].1.to_f64() * t;
            }
        }
        self.points()[usize::from(self.len) - 1].1.to_f64()
    }
    /// Integral from zero to normalized position. Constant extension outside the endpoint.
    pub fn integral(&self, position: f64) -> f64 {
        let x = position.max(0.0);
        let mut sum = 0.0;
        for p in self.points().windows(2) {
            let (a, b) = (p[0].0.to_f64(), p[1].0.to_f64());
            let width = (x - a).clamp(0.0, b - a);
            let (v, w) = (p[0].1.to_f64(), p[1].1.to_f64());
            sum += width * (v + (w - v) * width / (2.0 * (b - a)));
            if x <= b {
                return sum;
            }
        }
        let (end, value) = self.points()[usize::from(self.len) - 1];
        sum + (x - end.to_f64()).max(0.0) * value.to_f64()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linear_and_integral() {
        let c = ControlCurve::linear(&[
            (Rational::ZERO, Rational::from_integer(2)),
            (Rational::ONE, Rational::from_integer(6)),
        ])
        .unwrap();
        assert_eq!(c.at(0.5), 4.0);
        assert_eq!(c.integral(0.5), 1.5);
        assert_eq!(c.integral(1.0), 4.0);
        assert!(
            ControlCurve::linear(&[
                (Rational::ZERO, Rational::ONE),
                (Rational::ZERO, Rational::ONE)
            ])
            .is_none()
        );
    }
}
