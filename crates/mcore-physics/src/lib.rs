//! PH1: independent, deterministic f64 physical reference models.
//! No score, sample rate, audio device, or implicit state reset.

pub mod bowed;
pub mod coupling;
pub mod diagnostics;
pub mod duffing;
pub mod mechanics;
pub mod oscillator;
pub mod plucked;
pub mod ports;
pub mod radiation;
pub mod spectral;
pub mod string;
pub mod units;

/// Stable diagnostic categories; no silent saturation or divergent state commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicsError {
    NonFinite,
    InvalidParameter,
    OutsideEnvelope,
    NumericalFailure,
}

impl std::fmt::Display for PhysicsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for PhysicsError {}
