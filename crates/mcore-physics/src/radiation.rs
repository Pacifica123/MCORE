//! PH4 compact free-space monopole observation, separate from radiation load.
use crate::{PhysicsError, units::*};

type Result<T> = std::result::Result<T, PhysicsError>;

/// Compact equivalent monopole volume flow Q=A*v. Effective signed area
/// maps one velocity coordinate to net outward volume injection; no geometry
/// or backreaction inferred by this observation map.
pub fn volume_flow(
    velocity: MetersPerSecond,
    effective_area: SquareMeters,
) -> Result<CubicMetersPerSecond> {
    CubicMetersPerSecond::new(velocity.get() * effective_area.get())
}

/// Offline calibrated-unit witness: a sequence of equally spaced volume-flow
/// samples; assume zero prehistory and linear interpolation of centered dQ/dt.
/// Returned pressure samples are at half-step times (i+1/2)*dt, i=0..len-2.
/// Not a general body radiation model. Caller must ensure compact source,
/// far field, and bandwidth below the plane/compact-source validity limit.
pub fn monopole(
    flow: &[CubicMetersPerSecond],
    dt: Seconds,
    radius: Meters,
    density: KilogramsPerCubicMeter,
    sound_speed: MetersPerSecond,
) -> Result<Vec<Pascals>> {
    let (dt, r, c, density) = (dt.get(), radius.get(), sound_speed.get(), density.get());
    if dt <= 0.0 || r <= 0.0 || c <= 0.0 || !density.is_finite() || density <= 0.0 || flow.len() < 2
    {
        return Err(PhysicsError::InvalidParameter);
    }
    let delay = r / (c * dt);
    let gain = density / (4.0 * std::f64::consts::PI * r * dt);
    if !delay.is_finite() || !gain.is_finite() {
        return Err(PhysicsError::NumericalFailure);
    }
    let mut derivative = Vec::with_capacity(flow.len() - 1);
    for w in flow.windows(2) {
        derivative.push(Pascals::new(gain * (w[1].get() - w[0].get()))?.get());
    }
    let mut pressure = Vec::with_capacity(derivative.len());
    for i in 0..derivative.len() {
        let t = i as f64 - delay;
        let j = t.floor();
        let a = t - j;
        let sample = |k: f64| if k < 0.0 { 0.0 } else { derivative[k as usize] };
        pressure.push(Pascals::new(
            (1.0 - a) * sample(j) + if a > 0.0 { a * sample(j + 1.0) } else { 0.0 },
        )?);
    }
    Ok(pressure)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delay_distance_and_invalid_input() {
        let flow = (0..30)
            .map(|i| CubicMetersPerSecond::new((i * i) as f64 * 1e-8).unwrap())
            .collect::<Vec<_>>();
        let dt = Seconds::new(0.001).unwrap();
        let c = MetersPerSecond::new(340.0).unwrap();
        let p = monopole(
            &flow,
            dt,
            Meters::new(0.34).unwrap(),
            KilogramsPerCubicMeter::new(1.2).unwrap(),
            c,
        )
        .unwrap();
        let far = monopole(
            &flow,
            dt,
            Meters::new(0.68).unwrap(),
            KilogramsPerCubicMeter::new(1.2).unwrap(),
            c,
        )
        .unwrap();
        assert!(p[0].get().abs() < 1e-15);
        for i in 3..far.len() {
            assert!((far[i].get() * 2.0 - p[i - 1].get()).abs() < 1e-13);
        }
        assert!(
            monopole(
                &flow,
                dt,
                Meters::new(0.0).unwrap(),
                KilogramsPerCubicMeter::new(1.2).unwrap(),
                c
            )
            .is_err()
        );
    }
}
