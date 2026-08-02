use std::error::Error;
use std::fmt;
use std::str::FromStr;

const MAX_ID_BYTES: usize = 128;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IdError {
    Empty,
    TooLong { actual: usize, maximum: usize },
    InvalidCharacter { byte_index: usize, character: char },
}

impl fmt::Display for IdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(formatter, "identifier must not be empty"),
            Self::TooLong { actual, maximum } => write!(
                formatter,
                "identifier is {actual} bytes long; the maximum is {maximum}"
            ),
            Self::InvalidCharacter {
                byte_index,
                character,
            } => write!(
                formatter,
                "identifier contains unsupported character {character:?} at byte {byte_index}"
            ),
        }
    }
}

impl Error for IdError {}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
struct StableId(String);

impl StableId {
    fn parse(value: impl Into<String>) -> Result<Self, IdError> {
        let value = value.into();
        if value.is_empty() {
            return Err(IdError::Empty);
        }
        if value.len() > MAX_ID_BYTES {
            return Err(IdError::TooLong {
                actual: value.len(),
                maximum: MAX_ID_BYTES,
            });
        }

        for (byte_index, character) in value.char_indices() {
            let supported =
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | ':');
            if !supported {
                return Err(IdError::InvalidCharacter {
                    byte_index,
                    character,
                });
            }
        }

        Ok(Self(value))
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

macro_rules! define_id {
    ($name:ident) => {
        #[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub struct $name(StableId);

        impl $name {
            pub fn parse(value: impl Into<String>) -> Result<Self, IdError> {
                StableId::parse(value).map(Self)
            }

            pub fn as_str(&self) -> &str {
                self.0.as_str()
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(self.as_str())
            }
        }

        impl FromStr for $name {
            type Err = IdError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::parse(value)
            }
        }
    };
}

define_id!(ProjectId);
define_id!(ClockId);
define_id!(TuningId);
define_id!(TrackId);
define_id!(EventId);
define_id!(AudioAssetId);
define_id!(InstrumentId);
define_id!(BusId);
define_id!(SendId);
define_id!(AutomationId);
define_id!(ArrangementId);
define_id!(SectionId);

#[cfg(test)]
mod tests {
    use super::{ClockId, IdError, ProjectId};

    #[test]
    fn readable_namespaced_ids_are_supported() {
        let id = ProjectId::parse("project:first-pulse").expect("valid id");
        assert_eq!(id.as_str(), "project:first-pulse");
    }

    #[test]
    fn whitespace_is_rejected() {
        let error = ClockId::parse("main clock").expect_err("space must be rejected");
        assert!(matches!(
            error,
            IdError::InvalidCharacter {
                byte_index: 4,
                character: ' '
            }
        ));
    }
}
