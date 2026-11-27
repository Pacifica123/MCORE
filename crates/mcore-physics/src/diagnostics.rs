//! Energy/work ledger. Fixed-parameter PH1 has zero parameter work.
use crate::PhysicsError;
use crate::units::Joules;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StepReport {
    pub energy_before: Joules,
    pub energy_after: Joules,
    pub input_work: Joules,
    pub loss: Joules,
    pub parameter_work: Joules,
    pub residual: Joules,
}

impl StepReport {
    pub(crate) fn new(
        before: f64,
        after: f64,
        work: f64,
        loss: f64,
        parameter_work: f64,
    ) -> Result<Self, PhysicsError> {
        if before < 0.0 || after < 0.0 || loss < 0.0 {
            return Err(PhysicsError::NumericalFailure);
        }
        Ok(Self {
            energy_before: Joules::new(before)?,
            energy_after: Joules::new(after)?,
            input_work: Joules::new(work)?,
            loss: Joules::new(loss)?,
            parameter_work: Joules::new(parameter_work)?,
            residual: Joules::new(after - before - work + loss - parameter_work)?,
        })
    }
}
