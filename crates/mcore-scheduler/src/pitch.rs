use mcore_domain::{Interval, Pitch, Rational, Tuning};
use std::collections::HashMap;
use std::error::Error;
use std::fmt;

pub(crate) fn resolve_pitch(
    pitch: &Pitch,
    tunings: &HashMap<&str, &Tuning>,
) -> Result<f64, PitchResolutionError> {
    let frequency = match pitch {
        Pitch::Hertz(frequency) => frequency.to_f64(),
        Pitch::Relative {
            reference,
            interval,
        } => reference.to_f64() * interval_multiplier(*interval),
        Pitch::Degree { tuning, degree } => {
            let tuning = tunings
                .get(tuning.as_str())
                .copied()
                .ok_or_else(|| PitchResolutionError::MissingTuning(tuning.as_str().to_owned()))?;
            degree_frequency(tuning, *degree)?
        }
    };

    if !frequency.is_finite() || frequency <= 0.0 {
        return Err(PitchResolutionError::NonFiniteOrNonPositive);
    }
    Ok(frequency)
}

fn degree_frequency(tuning: &Tuning, degree: i64) -> Result<f64, PitchResolutionError> {
    let step_count = i64::try_from(tuning.steps().len())
        .map_err(|_| PitchResolutionError::StepCountOutsideI64)?;
    let delta = degree
        .checked_sub(tuning.reference().degree())
        .ok_or(PitchResolutionError::DegreeDifferenceOverflow)?;
    let period_count = delta.div_euclid(step_count);
    let step_index = usize::try_from(delta.rem_euclid(step_count))
        .map_err(|_| PitchResolutionError::StepCountOutsideI64)?;
    let period_multiplier = interval_multiplier(tuning.period());
    let step_multiplier = interval_multiplier(tuning.steps()[step_index]);

    Ok(tuning.reference().frequency().to_f64()
        * period_multiplier.powf(period_count as f64)
        * step_multiplier)
}

fn interval_multiplier(interval: Interval) -> f64 {
    match interval {
        Interval::Ratio {
            numerator,
            denominator,
        } => numerator.get() as f64 / denominator.get() as f64,
        Interval::Cents(cents) => cents_to_multiplier(cents),
    }
}

fn cents_to_multiplier(cents: Rational) -> f64 {
    2.0_f64.powf(cents.to_f64() / 1200.0)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PitchResolutionError {
    MissingTuning(String),
    StepCountOutsideI64,
    DegreeDifferenceOverflow,
    NonFiniteOrNonPositive,
}

impl fmt::Display for PitchResolutionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingTuning(id) => write!(formatter, "missing tuning {id:?}"),
            Self::StepCountOutsideI64 => {
                write!(formatter, "tuning step count exceeds the supported range")
            }
            Self::DegreeDifferenceOverflow => {
                write!(formatter, "degree is too far from the tuning reference")
            }
            Self::NonFiniteOrNonPositive => {
                write!(formatter, "resolved frequency is not finite and positive")
            }
        }
    }
}

impl Error for PitchResolutionError {}

#[cfg(test)]
mod tests {
    use super::resolve_pitch;
    use mcore_domain::{Frequency, Interval, Pitch, Rational, Tuning, TuningId, TuningReference};
    use std::collections::HashMap;

    #[test]
    fn exact_ratio_pitch_is_resolved_without_midi() {
        let pitch = Pitch::Relative {
            reference: Frequency::from_hertz(440).expect("positive frequency"),
            interval: Interval::ratio(3, 2).expect("valid interval"),
        };

        assert_eq!(
            resolve_pitch(&pitch, &HashMap::new()).expect("pitch must resolve"),
            660.0
        );
    }

    #[test]
    fn negative_equal_division_degree_crosses_periods_correctly() {
        let id = TuningId::parse("tuning:19edo").expect("valid id");
        let tuning = Tuning::equal_division(
            id.clone(),
            19,
            Rational::from_integer(1200),
            TuningReference::new(0, Frequency::from_hertz(440).expect("positive frequency")),
        )
        .expect("valid tuning");
        let tunings = HashMap::from([(tuning.id().as_str(), &tuning)]);
        let pitch = Pitch::Degree {
            tuning: id,
            degree: -19,
        };

        assert!(
            (resolve_pitch(&pitch, &tunings).expect("pitch must resolve") - 220.0).abs() < 1e-9
        );
    }
}
