//! Project-local configuration for MCORE's editable 3D music view.
//!
//! The file stores only presentation mappings. Musical events remain owned by
//! `mcore-application`; changing a point in the view must therefore cross the
//! same structured command API as every other editor.

#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

pub const VIEW3D_MANIFEST_FILE: &str = "view3d.mcore";
const MAX_VIEW3D_MANIFEST_BYTES: u64 = 16 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MusicParameter {
    Time,
    Degree,
    Duration,
    Velocity,
    Pan,
}

impl MusicParameter {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Degree => "degree",
            Self::Duration => "duration",
            Self::Velocity => "velocity",
            Self::Pan => "pan",
        }
    }
}

impl fmt::Display for MusicParameter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for MusicParameter {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "time" => Ok(Self::Time),
            "degree" => Ok(Self::Degree),
            "duration" => Ok(Self::Duration),
            "velocity" => Ok(Self::Velocity),
            "pan" => Ok(Self::Pan),
            other => Err(format!(
                "unknown music parameter {other:?}; expected time, degree, duration, velocity, or pan"
            )),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct View3dConfig {
    x: MusicParameter,
    y: MusicParameter,
    z: MusicParameter,
    size: MusicParameter,
    color: MusicParameter,
}

impl Default for View3dConfig {
    fn default() -> Self {
        Self {
            x: MusicParameter::Time,
            y: MusicParameter::Degree,
            z: MusicParameter::Pan,
            size: MusicParameter::Velocity,
            color: MusicParameter::Duration,
        }
    }
}

impl View3dConfig {
    pub const fn x(&self) -> MusicParameter {
        self.x
    }

    pub const fn y(&self) -> MusicParameter {
        self.y
    }

    pub const fn z(&self) -> MusicParameter {
        self.z
    }

    pub const fn size(&self) -> MusicParameter {
        self.size
    }

    pub const fn color(&self) -> MusicParameter {
        self.color
    }

    pub fn parse(source: &str) -> Result<Self, View3dError> {
        let mut config = Self::default();
        let mut seen = [false; 5];
        for (line_index, raw_line) in source.lines().enumerate() {
            let line_number = line_index + 1;
            let line = raw_line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            let (property, raw_value) =
                line.split_once('=').ok_or_else(|| View3dError::Syntax {
                    line: line_number,
                    message: "expected <x|y|z|size|color> = <music-parameter>".to_owned(),
                })?;
            let property = property.trim();
            let parameter = raw_value
                .trim()
                .parse::<MusicParameter>()
                .map_err(|message| View3dError::Syntax {
                    line: line_number,
                    message,
                })?;
            let (index, slot) = match property {
                "x" => (0, &mut config.x),
                "y" => (1, &mut config.y),
                "z" => (2, &mut config.z),
                "size" => (3, &mut config.size),
                "color" => (4, &mut config.color),
                other => {
                    return Err(View3dError::Syntax {
                        line: line_number,
                        message: format!(
                            "unknown visual property {other:?}; expected x, y, z, size, or color"
                        ),
                    });
                }
            };
            if seen[index] {
                return Err(View3dError::Syntax {
                    line: line_number,
                    message: format!("visual property {property:?} is declared more than once"),
                });
            }
            seen[index] = true;
            *slot = parameter;
        }
        Ok(config)
    }

    pub fn with_mapping(
        &self,
        property: &str,
        parameter: MusicParameter,
    ) -> Result<Self, View3dError> {
        let mut next = self.clone();
        match property {
            "x" => next.x = parameter,
            "y" => next.y = parameter,
            "z" => next.z = parameter,
            "size" => next.size = parameter,
            "color" => next.color = parameter,
            other => {
                return Err(View3dError::InvalidProperty(other.to_owned()));
            }
        }
        Ok(next)
    }

    pub fn to_source(&self) -> String {
        format!(
            "# MCORE editable 3D view mapping\nx = {}\ny = {}\nz = {}\nsize = {}\ncolor = {}\n",
            self.x, self.y, self.z, self.size, self.color
        )
    }
}

pub fn load(project_root: &Path) -> Result<View3dConfig, View3dError> {
    let path = project_root.join(VIEW3D_MANIFEST_FILE);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(View3dConfig::default()),
        Err(error) => return Err(View3dError::Io { path, error }),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(View3dError::UnsafePath(path));
    }
    if metadata.len() > MAX_VIEW3D_MANIFEST_BYTES {
        return Err(View3dError::TooLarge {
            path,
            bytes: metadata.len(),
            maximum: MAX_VIEW3D_MANIFEST_BYTES,
        });
    }
    let source = fs::read_to_string(&path).map_err(|error| View3dError::Io {
        path: path.clone(),
        error,
    })?;
    View3dConfig::parse(&source)
}

pub fn save(project_root: &Path, config: &View3dConfig) -> Result<(), View3dError> {
    let path = project_root.join(VIEW3D_MANIFEST_FILE);
    if let Ok(metadata) = fs::symlink_metadata(&path) {
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(View3dError::UnsafePath(path));
        }
    }
    let source = config.to_source();
    for _ in 0..128 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = project_root.join(format!(
            ".{VIEW3D_MANIFEST_FILE}.{}-{sequence}.tmp",
            std::process::id()
        ));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(View3dError::Io {
                    path: temporary,
                    error,
                });
            }
        };
        if let Err(error) = file
            .write_all(source.as_bytes())
            .and_then(|()| file.sync_all())
        {
            let _ = fs::remove_file(&temporary);
            return Err(View3dError::Io {
                path: temporary,
                error,
            });
        }
        if let Err(error) = fs::rename(&temporary, &path) {
            let _ = fs::remove_file(&temporary);
            return Err(View3dError::Io { path, error });
        }
        return Ok(());
    }
    Err(View3dError::TemporaryNameExhausted)
}

#[derive(Debug)]
pub enum View3dError {
    Io {
        path: PathBuf,
        error: io::Error,
    },
    UnsafePath(PathBuf),
    TooLarge {
        path: PathBuf,
        bytes: u64,
        maximum: u64,
    },
    Syntax {
        line: usize,
        message: String,
    },
    InvalidProperty(String),
    TemporaryNameExhausted,
}

impl fmt::Display for View3dError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, error } => {
                write!(formatter, "cannot access {}: {error}", path.display())
            }
            Self::UnsafePath(path) => write!(
                formatter,
                "{} must be a regular project-local file, not a symlink or directory",
                path.display()
            ),
            Self::TooLarge {
                path,
                bytes,
                maximum,
            } => write!(
                formatter,
                "{} is {bytes} bytes; maximum view3d manifest size is {maximum}",
                path.display()
            ),
            Self::Syntax { line, message } => {
                write!(
                    formatter,
                    "invalid {VIEW3D_MANIFEST_FILE}:{line}: {message}"
                )
            }
            Self::InvalidProperty(property) => {
                write!(formatter, "unknown 3D visual property {property:?}")
            }
            Self::TemporaryNameExhausted => {
                formatter.write_str("could not reserve a temporary view3d filename")
            }
        }
    }
}

impl Error for View3dError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { error, .. } => Some(error),
            Self::UnsafePath(_)
            | Self::TooLarge { .. }
            | Self::Syntax { .. }
            | Self::InvalidProperty(_)
            | Self::TemporaryNameExhausted => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MusicParameter, View3dConfig};

    #[test]
    fn default_mapping_is_musically_useful() {
        let config = View3dConfig::default();
        assert_eq!(config.x(), MusicParameter::Time);
        assert_eq!(config.y(), MusicParameter::Degree);
        assert_eq!(config.z(), MusicParameter::Pan);
        assert_eq!(config.size(), MusicParameter::Velocity);
        assert_eq!(config.color(), MusicParameter::Duration);
    }

    #[test]
    fn mapping_round_trips() {
        let source = "x = duration\ny = degree\nz = time\nsize = velocity\ncolor = pan\n";
        let config = View3dConfig::parse(source).expect("config");
        assert_eq!(config.x(), MusicParameter::Duration);
        let reparsed = View3dConfig::parse(&config.to_source()).expect("round trip");
        assert_eq!(reparsed, config);
    }

    #[test]
    fn duplicate_visual_property_is_rejected() {
        let error = View3dConfig::parse("x = time\nx = degree\n").expect_err("duplicate");
        assert!(error.to_string().contains("declared more than once"));
    }
}
