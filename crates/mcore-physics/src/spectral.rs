//! PH9-A signal representation, not a mechanical or calibrated radiation model.
use crate::PhysicsError;

pub const MAX_HARMONICS: usize = 64;

#[derive(Debug, Clone)]
pub struct Knot {
    pub frame: usize,
    pub hz: f64,
    /// Peak amplitudes in digital full-scale units, not harmonic power.
    pub amplitudes: Vec<f64>,
}

/// Piecewise linear controls on an integer sample grid. Phase is integrated
/// continuously, including across silent intervals. No per-note phase reset.
pub fn render(rate: u32, frames: usize, knots: &[Knot]) -> Result<Vec<f32>, PhysicsError> {
    if !(8000..=192000).contains(&rate)
        || frames < 2
        || frames > rate as usize * 60
        || knots.len() < 2
        || knots.len() > frames
        || knots[0].frame != 0
        || knots.last().map(|k| k.frame) != Some(frames - 1)
    {
        return Err(PhysicsError::InvalidParameter);
    }
    let count = knots[0].amplitudes.len();
    if !(1..=MAX_HARMONICS).contains(&count)
        || knots.windows(2).any(|k| k[0].frame >= k[1].frame)
        || knots.iter().any(|k| {
            !k.hz.is_finite()
                || k.hz <= 0.0
                || k.hz >= 0.45 * rate as f64
                || k.amplitudes.len() != count
                || k.amplitudes
                    .iter()
                    .any(|a| !a.is_finite() || *a < 0.0 || *a > 16.0)
        })
    {
        return Err(PhysicsError::InvalidParameter);
    }
    let fs = rate as f64;
    let mut out = Vec::with_capacity(frames);
    let mut index = 0;
    let mut phase: f64 = 0.0;
    let mut previous_hz = knots[0].hz;
    for frame in 0..frames {
        while index + 2 < knots.len() && frame > knots[index + 1].frame {
            index += 1;
        }
        let a = &knots[index];
        let b = &knots[index + 1];
        let t = (frame - a.frame) as f64 / (b.frame - a.frame) as f64;
        let hz = a.hz + t * (b.hz - a.hz);
        if frame > 0 {
            phase = (phase + std::f64::consts::TAU * (previous_hz + hz) / (2.0 * fs))
                .rem_euclid(std::f64::consts::TAU);
        }
        previous_hz = hz;
        let mut value = 0.0;
        for (i, (&left, &right)) in a.amplitudes.iter().zip(&b.amplitudes).enumerate() {
            let harmonic = (i + 1) as f64;
            let taper = ((0.48 - harmonic * hz / fs) / 0.03).clamp(0.0, 1.0);
            let gain = taper * taper * (3.0 - 2.0 * taper);
            let amplitude = left + t * (right - left);
            let offset = 1.6 * (i as f64 * 1.84).sin();
            value += amplitude * gain * (harmonic * phase + offset).sin();
        }
        if !value.is_finite() {
            return Err(PhysicsError::NumericalFailure);
        }
        out.push(value as f32);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_and_invalid() {
        let mut knots = vec![
            Knot {
                frame: 0,
                hz: 1000.0,
                amplitudes: vec![0.5],
            },
            Knot {
                frame: 15,
                hz: 1000.0,
                amplitudes: vec![0.5],
            },
        ];
        let x = render(8000, 16, &knots).unwrap();
        assert!(x[0].abs() < 1e-7);
        assert!((x[2] - 0.5).abs() < 1e-7);
        assert!((x[6] + 0.5).abs() < 1e-7);
        knots[1].amplitudes[0] = f64::NAN;
        assert!(render(8000, 16, &knots).is_err());
    }
}
