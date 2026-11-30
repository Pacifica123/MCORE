//! Exact compile-time quantities. Dimensions use seconds, beats, cents and blocks.
use mcore_domain::Rational;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Dimension([i8; 4]);

impl Dimension {
    pub const SCALAR: Self = Self([0, 0, 0, 0]);
    pub const TIME: Self = Self([1, 0, 0, 0]);
    pub const HZ: Self = Self([-1, 0, 0, 0]);
    pub const BEATS: Self = Self([0, 1, 0, 0]);
    pub const BPM: Self = Self([-1, 1, 0, 0]);
    pub const CENTS: Self = Self([0, 0, 1, 0]);
    pub const BLOCKS: Self = Self([0, 0, 0, 1]);

    fn combine(self, other: Self, divide: bool) -> Option<Self> {
        let mut dimensions = [0; 4];
        for (i, exponent) in dimensions.iter_mut().enumerate() {
            *exponent = if divide {
                self.0[i].checked_sub(other.0[i])?
            } else {
                self.0[i].checked_add(other.0[i])?
            };
            if !(-16..=16).contains(exponent) {
                return None;
            }
        }
        Some(Self(dimensions))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Quantity {
    pub value: Rational,
    pub dimension: Dimension,
}

impl Quantity {
    pub fn scalar(value: Rational) -> Self {
        Self {
            value,
            dimension: Dimension::SCALAR,
        }
    }

    pub fn unit(self, name: &str) -> Option<Self> {
        if self.dimension != Dimension::SCALAR {
            return None;
        }
        let (dimension, divisor) = match name {
            "Hz" => (Dimension::HZ, 1),
            "s" => (Dimension::TIME, 1),
            "ms" => (Dimension::TIME, 1000),
            "beat" | "beats" => (Dimension::BEATS, 1),
            "bpm" => (Dimension::BPM, 60),
            "cent" | "cents" => (Dimension::CENTS, 1),
            "block" | "blocks" => (Dimension::BLOCKS, 1),
            _ => return None,
        };
        Some(Self {
            value: self
                .value
                .checked_div(Rational::from_integer(divisor))
                .ok()?,
            dimension,
        })
    }

    pub fn binary(self, op: &str, rhs: Self) -> Option<Self> {
        let (value, dimension) = match op {
            "+" | "-" if self.dimension == rhs.dimension => {
                let value = if op == "+" {
                    self.value.checked_add(rhs.value)
                } else {
                    self.value.checked_sub(rhs.value)
                }
                .ok()?;
                (value, self.dimension)
            }
            "*" => (
                self.value.checked_mul(rhs.value).ok()?,
                self.dimension.combine(rhs.dimension, false)?,
            ),
            "/" => (
                self.value.checked_div(rhs.value).ok()?,
                self.dimension.combine(rhs.dimension, true)?,
            ),
            "%" if self.dimension == Dimension::SCALAR
                && rhs.dimension == Dimension::SCALAR
                && self.value.denominator() == 1
                && rhs.value.denominator() == 1 =>
            {
                (
                    Rational::from_integer(
                        self.value.numerator().checked_rem(rhs.value.numerator())?,
                    ),
                    Dimension::SCALAR,
                )
            }
            _ => return None,
        };
        Some(Self { value, dimension })
    }
}
