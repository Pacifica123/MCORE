use crate::{Rational, RationalError, TuningId};
use std::cmp::Ordering;
use std::error::Error;
use std::fmt;
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Frequency(Rational);

impl Frequency {
    pub fn new(hertz: Rational) -> Result<Self, PitchError> {
        if !hertz.is_positive() {
            return Err(PitchError::NonPositiveFrequency(hertz));
        }
        Ok(Self(hertz))
    }

    pub fn from_hertz(hertz: u32) -> Result<Self, PitchError> {
        Self::new(Rational::from_integer(i64::from(hertz)))
    }

    pub const fn hertz(self) -> Rational {
        self.0
    }

    pub fn to_f64(self) -> f64 {
        self.0.to_f64()
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Interval {
    Ratio {
        numerator: NonZeroU64,
        denominator: NonZeroU64,
    },
    Cents(Rational),
}

impl Interval {
    pub fn ratio(numerator: u64, denominator: u64) -> Result<Self, PitchError> {
        let numerator = NonZeroU64::new(numerator).ok_or(PitchError::ZeroRatioNumerator)?;
        let denominator = NonZeroU64::new(denominator).ok_or(PitchError::ZeroRatioDenominator)?;
        Ok(Self::Ratio {
            numerator,
            denominator,
        })
    }

    pub const fn cents(value: Rational) -> Self {
        Self::Cents(value)
    }

    pub fn compare_with_unison(self) -> Ordering {
        match self {
            Self::Ratio {
                numerator,
                denominator,
            } => numerator.get().cmp(&denominator.get()),
            Self::Cents(value) => value.cmp(&Rational::ZERO),
        }
    }

    pub fn is_unison(self) -> bool {
        self.compare_with_unison().is_eq()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TuningReference {
    degree: i64,
    frequency: Frequency,
}

impl TuningReference {
    pub const fn new(degree: i64, frequency: Frequency) -> Self {
        Self { degree, frequency }
    }

    pub const fn degree(self) -> i64 {
        self.degree
    }

    pub const fn frequency(self) -> Frequency {
        self.frequency
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tuning {
    id: TuningId,
    period: Interval,
    steps: Vec<Interval>,
    reference: TuningReference,
}

impl Tuning {
    pub fn new(
        id: TuningId,
        period: Interval,
        steps: Vec<Interval>,
        reference: TuningReference,
    ) -> Result<Self, PitchError> {
        if period.compare_with_unison() != Ordering::Greater {
            return Err(PitchError::PeriodMustBeAboveUnison);
        }
        let first = steps.first().ok_or(PitchError::EmptyTuning)?;
        if !first.is_unison() {
            return Err(PitchError::FirstStepMustBeUnison);
        }

        Ok(Self {
            id,
            period,
            steps,
            reference,
        })
    }

    pub fn equal_division(
        id: TuningId,
        divisions: u16,
        period_cents: Rational,
        reference: TuningReference,
    ) -> Result<Self, PitchError> {
        if divisions == 0 {
            return Err(PitchError::ZeroDivisionCount);
        }
        if !period_cents.is_positive() {
            return Err(PitchError::PeriodMustBeAboveUnison);
        }

        let divisor = Rational::from_integer(i64::from(divisions));
        let mut steps = Vec::with_capacity(usize::from(divisions));
        for index in 0..divisions {
            let position = period_cents
                .checked_mul(Rational::from_integer(i64::from(index)))?
                .checked_div(divisor)?;
            steps.push(Interval::cents(position));
        }

        Self::new(id, Interval::cents(period_cents), steps, reference)
    }

    pub fn id(&self) -> &TuningId {
        &self.id
    }

    pub const fn period(&self) -> Interval {
        self.period
    }

    pub fn steps(&self) -> &[Interval] {
        &self.steps
    }

    pub const fn reference(&self) -> TuningReference {
        self.reference
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Pitch {
    Degree {
        tuning: TuningId,
        degree: i64,
    },
    Relative {
        reference: Frequency,
        interval: Interval,
    },
    Hertz(Frequency),
}

impl Pitch {
    pub fn tuning(&self) -> Option<&TuningId> {
        match self {
            Self::Degree { tuning, .. } => Some(tuning),
            Self::Relative { .. } | Self::Hertz(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PitchError {
    NonPositiveFrequency(Rational),
    ZeroRatioNumerator,
    ZeroRatioDenominator,
    EmptyTuning,
    FirstStepMustBeUnison,
    PeriodMustBeAboveUnison,
    ZeroDivisionCount,
    Arithmetic(RationalError),
}

impl fmt::Display for PitchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonPositiveFrequency(value) => {
                write!(formatter, "frequency must be positive, got {value} Hz")
            }
            Self::ZeroRatioNumerator => write!(formatter, "ratio numerator must not be zero"),
            Self::ZeroRatioDenominator => write!(formatter, "ratio denominator must not be zero"),
            Self::EmptyTuning => write!(formatter, "tuning must contain at least one step"),
            Self::FirstStepMustBeUnison => {
                write!(formatter, "the first tuning step must be unison")
            }
            Self::PeriodMustBeAboveUnison => {
                write!(formatter, "tuning period must be above unison")
            }
            Self::ZeroDivisionCount => {
                write!(formatter, "equal division must contain at least one step")
            }
            Self::Arithmetic(error) => error.fmt(formatter),
        }
    }
}

impl Error for PitchError {}

impl From<RationalError> for PitchError {
    fn from(error: RationalError) -> Self {
        Self::Arithmetic(error)
    }
}

#[cfg(test)]
mod tests {
    use super::{Frequency, Interval, Pitch, Tuning, TuningReference};
    use crate::{Rational, TuningId};

    #[test]
    fn nineteen_edo_keeps_all_nineteen_exact_steps() {
        let id = TuningId::parse("tuning:19edo").expect("valid id");
        let reference = TuningReference::new(0, Frequency::from_hertz(440).expect("positive"));
        let tuning = Tuning::equal_division(id, 19, Rational::from_integer(1200), reference)
            .expect("valid tuning");

        assert_eq!(tuning.steps().len(), 19);
        assert_eq!(
            tuning.steps()[1],
            Interval::cents(Rational::new(1200, 19).expect("valid fraction"))
        );
    }

    #[test]
    fn degree_pitch_is_not_reduced_to_a_midi_note_number() {
        let tuning = TuningId::parse("tuning:bohlen-pierce").expect("valid id");
        let pitch = Pitch::Degree {
            tuning: tuning.clone(),
            degree: 17,
        };
        assert_eq!(pitch.tuning(), Some(&tuning));
    }

    #[test]
    fn exact_just_interval_can_be_represented_as_a_ratio() {
        assert_eq!(
            Interval::ratio(3, 2)
                .expect("valid ratio")
                .compare_with_unison(),
            std::cmp::Ordering::Greater
        );
    }
}
