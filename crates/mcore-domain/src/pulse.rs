//! A bounded periodic signal, independent of the note-event rate.
use crate::{ControlCurve, Rational};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PulseSpec {
    rate: ControlCurve,
    duty: Rational,
    amplitude: ControlCurve,
    harmonics: u8,
    difference: bool,
}
impl PulseSpec {
    pub fn new(
        rate: ControlCurve,
        duty: Rational,
        amplitude: ControlCurve,
        harmonics: u8,
    ) -> Option<Self> {
        if !rate.within(Rational::new(1, 100).ok()?, Rational::from_integer(20000))
            || duty <= Rational::ZERO
            || duty >= Rational::ONE
            || !amplitude.within(Rational::ZERO, Rational::ONE)
            || !(1..=32).contains(&harmonics)
        {
            return None;
        }
        Some(Self {
            rate,
            duty,
            amplitude,
            harmonics,
            difference: false,
        })
    }
    /// Analytic matched-order difference components of two ultrasonic pulse spectra.
    /// Does not synthesize or emit ultrasonic carriers.
    pub fn heterodyne(
        a: Rational,
        b: Rational,
        duty: Rational,
        amplitude: ControlCurve,
        harmonics: u8,
    ) -> Option<Self> {
        let min = Rational::from_integer(20000);
        let max = Rational::from_integer(96000);
        if a < min || a > max || b < min || b > max {
            return None;
        }
        let delta = a.max(b).checked_sub(a.min(b)).ok()?;
        let mut spec = Self::new(ControlCurve::constant(delta), duty, amplitude, harmonics)?;
        spec.difference = true;
        Some(spec)
    }
    pub const fn rate(&self) -> &ControlCurve {
        &self.rate
    }
    pub const fn duty(&self) -> Rational {
        self.duty
    }
    pub const fn amplitude(&self) -> &ControlCurve {
        &self.amplitude
    }
    pub const fn harmonics(&self) -> u8 {
        self.harmonics
    }
    pub const fn is_difference(&self) -> bool {
        self.difference
    }
}
