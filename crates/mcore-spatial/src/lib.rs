//! Prepared spatial scenes and allocation-stable first-order Ambisonics decoding.
//!
//! `spatial.mcore` is parsed outside the audio callback. The scheduler resolves
//! bus IDs to numeric mixer indices and precomputes all trigonometric encoder
//! coefficients. Runtime processing only reads post-fader bus frames, sums four
//! first-order Ambisonics components, and applies a fixed decoder matrix.

#![forbid(unsafe_code)]

use mcore_domain::BusId;
use std::collections::HashSet;
use std::error::Error;
use std::f32::consts::{FRAC_1_SQRT_2, PI, SQRT_2};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;

pub const SPATIAL_MANIFEST_FILE: &str = "spatial.mcore";
pub const MAX_SPATIAL_SOURCES: usize = 32;
pub const MAX_OUTPUT_CHANNELS: usize = 6;
const MAX_SOURCE_GAIN: f32 = 4.0;
const MAX_MOTION_POINTS: usize = 64;
const MAX_MOTION_SECONDS: f64 = 86_400.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct MotionPoint {
    seconds: f64,
    azimuth: f32,
    elevation: f32,
    distance: f32,
}

fn coefficients(azimuth: f32, elevation: f32, gain: f32, distance: f32) -> AmbisonicCoefficients {
    let azimuth = azimuth * PI / 180.0;
    let elevation = elevation * PI / 180.0;
    let horizontal = elevation.cos();
    let gain = gain / distance.max(1.0);
    AmbisonicCoefficients {
        w: gain * FRAC_1_SQRT_2,
        x: gain * horizontal * azimuth.cos(),
        y: gain * horizontal * azimuth.sin(),
        z: gain * elevation.sin(),
    }
}

const MAX_SPATIAL_MANIFEST_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpatialDecoder {
    Stereo,
    Binaural,
    AmbisonicFirstOrder,
    Surround51,
}

impl SpatialDecoder {
    pub const fn channel_count(self) -> usize {
        match self {
            Self::Stereo | Self::Binaural => 2,
            Self::AmbisonicFirstOrder => 4,
            Self::Surround51 => 6,
        }
    }

    pub const fn channel_labels(self) -> &'static [&'static str] {
        match self {
            Self::Stereo | Self::Binaural => &["left", "right"],
            Self::AmbisonicFirstOrder => &["W", "Y", "Z", "X"],
            Self::Surround51 => &[
                "front-left",
                "front-right",
                "center",
                "lfe",
                "side-left",
                "side-right",
            ],
        }
    }
}

impl fmt::Display for SpatialDecoder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stereo => write!(formatter, "stereo"),
            Self::Binaural => write!(formatter, "binaural"),
            Self::AmbisonicFirstOrder => write!(formatter, "ambisonic-foa"),
            Self::Surround51 => write!(formatter, "surround-5.1"),
        }
    }
}

impl FromStr for SpatialDecoder {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "stereo" => Ok(Self::Stereo),
            "binaural" => Ok(Self::Binaural),
            "ambisonic" | "ambisonic-foa" | "foa" => Ok(Self::AmbisonicFirstOrder),
            "surround-5.1" | "surround51" | "5.1" => Ok(Self::Surround51),
            other => Err(format!(
                "unknown spatial decoder {other:?}; expected stereo, binaural, ambisonic-foa, or surround-5.1"
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpatialSource {
    name: String,
    bus: BusId,
    azimuth_degrees: f32,
    elevation_degrees: f32,
    gain: f32,
    motion: Vec<MotionPoint>,
}

impl SpatialSource {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn bus(&self) -> &BusId {
        &self.bus
    }

    pub const fn azimuth_degrees(&self) -> f32 {
        self.azimuth_degrees
    }

    pub const fn elevation_degrees(&self) -> f32 {
        self.elevation_degrees
    }

    pub const fn gain(&self) -> f32 {
        self.gain
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpatialScene {
    decoder: SpatialDecoder,
    sources: Vec<SpatialSource>,
    explicit: bool,
}

impl SpatialScene {
    pub fn stereo_passthrough() -> Self {
        Self {
            decoder: SpatialDecoder::Stereo,
            sources: Vec::new(),
            explicit: false,
        }
    }

    pub const fn decoder(&self) -> SpatialDecoder {
        self.decoder
    }

    pub fn sources(&self) -> &[SpatialSource] {
        &self.sources
    }

    pub const fn is_explicit(&self) -> bool {
        self.explicit
    }

    pub fn parse(source: &str) -> Result<Self, SpatialManifestError> {
        let mut decoder = None;
        let mut sources: Vec<SpatialSource> = Vec::new();
        let mut names = HashSet::new();

        for (line_index, raw_line) in source.lines().enumerate() {
            let line_number = line_index + 1;
            let line = raw_line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            let fields = line.split_whitespace().collect::<Vec<_>>();
            match fields.first().copied() {
                Some("decoder") => {
                    if fields.len() != 2 {
                        return Err(SpatialManifestError::Syntax {
                            line: line_number,
                            message:
                                "decoder syntax is: decoder <stereo|binaural|ambisonic-foa|surround-5.1>"
                                    .to_owned(),
                        });
                    }
                    if decoder.is_some() {
                        return Err(SpatialManifestError::Syntax {
                            line: line_number,
                            message: "decoder may be declared only once".to_owned(),
                        });
                    }
                    decoder = Some(fields[1].parse().map_err(|message| {
                        SpatialManifestError::Syntax {
                            line: line_number,
                            message,
                        }
                    })?);
                }
                Some("source") => {
                    if fields.len() < 3 {
                        return Err(SpatialManifestError::Syntax {
                            line: line_number,
                            message: concat!(
                                "source syntax is: source <name> <bus:id> ",
                                "azimuth=<degrees> elevation=<degrees> gain=<linear>"
                            )
                            .to_owned(),
                        });
                    }
                    if sources.len() == MAX_SPATIAL_SOURCES {
                        return Err(SpatialManifestError::TooManySources {
                            maximum: MAX_SPATIAL_SOURCES,
                        });
                    }
                    let name = fields[1].to_owned();
                    if !names.insert(name.clone()) {
                        return Err(SpatialManifestError::DuplicateSource {
                            line: line_number,
                            name,
                        });
                    }
                    let bus =
                        BusId::parse(fields[2]).map_err(|error| SpatialManifestError::Syntax {
                            line: line_number,
                            message: format!("invalid source bus: {error}"),
                        })?;
                    let mut azimuth = None;
                    let mut elevation = 0.0f32;
                    let mut gain = 1.0f32;
                    let mut distance = 1.0f32;
                    for option in &fields[3..] {
                        let (key, value) =
                            option
                                .split_once('=')
                                .ok_or_else(|| SpatialManifestError::Syntax {
                                    line: line_number,
                                    message: format!(
                                        "invalid source option {option:?}; expected key=value"
                                    ),
                                })?;
                        let value =
                            value
                                .parse::<f32>()
                                .map_err(|error| SpatialManifestError::Syntax {
                                    line: line_number,
                                    message: format!(
                                        "invalid numeric value in {option:?}: {error}"
                                    ),
                                })?;
                        if !value.is_finite() {
                            return Err(SpatialManifestError::Syntax {
                                line: line_number,
                                message: format!("source option {key:?} must be finite"),
                            });
                        }
                        match key {
                            "azimuth" => azimuth = Some(value),
                            "elevation" => elevation = value,
                            "gain" => gain = value,
                            "distance" => distance = value,
                            other => {
                                return Err(SpatialManifestError::Syntax {
                                    line: line_number,
                                    message: format!(
                                        "unknown source option {other:?}; expected azimuth, elevation, gain, or distance"
                                    ),
                                });
                            }
                        }
                    }
                    let azimuth = azimuth.ok_or_else(|| SpatialManifestError::Syntax {
                        line: line_number,
                        message: "spatial source requires azimuth=<degrees>".to_owned(),
                    })?;
                    if !(-180.0..=180.0).contains(&azimuth) {
                        return Err(SpatialManifestError::Syntax {
                            line: line_number,
                            message: "azimuth must be between -180 and 180 degrees".to_owned(),
                        });
                    }
                    if !(-90.0..=90.0).contains(&elevation) {
                        return Err(SpatialManifestError::Syntax {
                            line: line_number,
                            message: "elevation must be between -90 and 90 degrees".to_owned(),
                        });
                    }
                    if !(0.0..=MAX_SOURCE_GAIN).contains(&gain) {
                        return Err(SpatialManifestError::Syntax {
                            line: line_number,
                            message: format!("gain must be between 0 and {MAX_SOURCE_GAIN}"),
                        });
                    }
                    if !(1.0..=1000.0).contains(&distance) {
                        return Err(SpatialManifestError::Syntax {
                            line: line_number,
                            message: "distance must be 1..1000 metres".to_owned(),
                        });
                    }
                    sources.push(SpatialSource {
                        name,
                        bus,
                        azimuth_degrees: azimuth,
                        elevation_degrees: elevation,
                        gain,
                        motion: vec![MotionPoint {
                            seconds: 0.0,
                            azimuth,
                            elevation,
                            distance,
                        }],
                    });
                }
                Some("motion") => {
                    let invalid = || {
                        SpatialManifestError::Syntax { line: line_number, message: "motion syntax: motion NAME SECONDS AZIMUTH ELEVATION DISTANCE; source must precede motion, times strictly increasing (0,86400], angles -180..180/-90..90, distance 1..1000 m, max 64 points including initial source".to_owned() }
                    };
                    if fields.len() != 6 {
                        return Err(invalid());
                    }
                    let source = sources
                        .iter_mut()
                        .find(|s| s.name == fields[1])
                        .ok_or_else(invalid)?;
                    let seconds = fields[2].parse::<f64>().map_err(|_| invalid())?;
                    let azimuth = fields[3].parse::<f32>().map_err(|_| invalid())?;
                    let elevation = fields[4].parse::<f32>().map_err(|_| invalid())?;
                    let distance = fields[5].parse::<f32>().map_err(|_| invalid())?;
                    if !seconds.is_finite()
                        || seconds <= source.motion.last().expect("initial point").seconds
                        || seconds > MAX_MOTION_SECONDS
                        || !(-180.0..=180.0).contains(&azimuth)
                        || !(-90.0..=90.0).contains(&elevation)
                        || !(1.0..=1000.0).contains(&distance)
                        || source.motion.len() >= MAX_MOTION_POINTS
                    {
                        return Err(invalid());
                    }
                    source.motion.push(MotionPoint {
                        seconds,
                        azimuth,
                        elevation,
                        distance,
                    });
                }
                Some(other) => {
                    return Err(SpatialManifestError::Syntax {
                        line: line_number,
                        message: format!(
                            "unknown spatial declaration {other:?}; expected decoder, source, or motion"
                        ),
                    });
                }
                None => {}
            }
        }

        let decoder = decoder.ok_or_else(|| SpatialManifestError::Syntax {
            line: 1,
            message: "spatial.mcore requires one decoder declaration".to_owned(),
        })?;
        if sources.is_empty() {
            return Err(SpatialManifestError::Syntax {
                line: 1,
                message: "an explicit spatial scene requires at least one source".to_owned(),
            });
        }
        Ok(Self {
            decoder,
            sources,
            explicit: true,
        })
    }
}

pub fn load(project_root: &Path) -> Result<SpatialScene, SpatialManifestError> {
    let path = project_root.join(SPATIAL_MANIFEST_FILE);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(SpatialScene::stereo_passthrough());
        }
        Err(error) => {
            return Err(SpatialManifestError::Io {
                path,
                message: error.to_string(),
            });
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(SpatialManifestError::Io {
            path,
            message: "spatial manifest must be a regular non-symlink file".to_owned(),
        });
    }
    if metadata.len() > MAX_SPATIAL_MANIFEST_BYTES {
        return Err(SpatialManifestError::Io {
            path,
            message: format!(
                "spatial manifest is {} bytes; limit is {MAX_SPATIAL_MANIFEST_BYTES}",
                metadata.len()
            ),
        });
    }
    let source = fs::read_to_string(&path).map_err(|error| SpatialManifestError::Io {
        path,
        message: error.to_string(),
    })?;
    SpatialScene::parse(&source)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AmbisonicCoefficients {
    pub w: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedSpatialSource {
    name: String,
    bus: BusId,
    bus_index: usize,
    coefficients: AmbisonicCoefficients,
    motion: Vec<MotionPoint>,
    gain: f32,
}

impl PreparedSpatialSource {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn bus(&self) -> &BusId {
        &self.bus
    }

    pub const fn bus_index(&self) -> usize {
        self.bus_index
    }

    pub const fn coefficients(&self) -> AmbisonicCoefficients {
        self.coefficients
    }

    pub fn coefficients_at(&self, seconds: f64) -> AmbisonicCoefficients {
        if self.motion.len() <= 1 || seconds <= 0.0 || !seconds.is_finite() {
            return self.coefficients;
        }
        let i = self.motion.partition_point(|p| p.seconds <= seconds);
        let a = self.motion[i.saturating_sub(1)];
        let Some(b) = self.motion.get(i) else {
            return coefficients(a.azimuth, a.elevation, self.gain, a.distance);
        };
        let u = ((seconds - a.seconds) / (b.seconds - a.seconds)) as f32;
        // Interpolate the shortest azimuth arc, not the Cartesian encoder vector.
        let delta = (b.azimuth - a.azimuth + 180.0).rem_euclid(360.0) - 180.0;
        coefficients(
            a.azimuth + u * delta,
            a.elevation + u * (b.elevation - a.elevation),
            self.gain,
            a.distance + u * (b.distance - a.distance),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedSpatialScene {
    decoder: SpatialDecoder,
    sources: Vec<PreparedSpatialSource>,
    passthrough_master_bus: Option<usize>,
}

impl PreparedSpatialScene {
    pub fn prepare<F>(
        scene: SpatialScene,
        master_bus_index: usize,
        mut bus_index: F,
    ) -> Result<Self, SpatialPrepareError>
    where
        F: FnMut(&BusId) -> Option<usize>,
    {
        if !scene.explicit {
            return Ok(Self {
                decoder: SpatialDecoder::Stereo,
                sources: Vec::new(),
                passthrough_master_bus: Some(master_bus_index),
            });
        }

        let mut sources = Vec::with_capacity(scene.sources.len());
        for source in scene.sources {
            let resolved = bus_index(&source.bus)
                .ok_or_else(|| SpatialPrepareError::MissingBus(source.bus.clone()))?;
            let initial = source.motion[0];
            sources.push(PreparedSpatialSource {
                name: source.name,
                bus: source.bus,
                bus_index: resolved,
                coefficients: coefficients(
                    initial.azimuth,
                    initial.elevation,
                    source.gain,
                    initial.distance,
                ),
                motion: source.motion,
                gain: source.gain,
            });
        }

        Ok(Self {
            decoder: scene.decoder,
            sources,
            passthrough_master_bus: None,
        })
    }

    pub const fn decoder(&self) -> SpatialDecoder {
        self.decoder
    }

    pub const fn output_channels(&self) -> usize {
        self.decoder.channel_count()
    }

    pub const fn channel_labels(&self) -> &'static [&'static str] {
        self.decoder.channel_labels()
    }

    pub fn sources(&self) -> &[PreparedSpatialSource] {
        &self.sources
    }

    pub const fn passthrough_master_bus(&self) -> Option<usize> {
        self.passthrough_master_bus
    }

    pub const fn is_passthrough(&self) -> bool {
        self.passthrough_master_bus.is_some()
    }

    pub fn decode_frame<F>(&self, source_frame: F, output: &mut [f32])
    where
        F: FnMut(usize, usize) -> (f32, f32),
    {
        self.decode_frame_at(0.0, source_frame, output);
    }

    /// Stateless absolute transport time: deterministic across block partitions and seeks.
    pub fn decode_frame_at<F>(&self, seconds: f64, mut source_frame: F, output: &mut [f32])
    where
        F: FnMut(usize, usize) -> (f32, f32),
    {
        debug_assert!(output.len() >= self.output_channels());
        let output_channels = self.output_channels();
        output[..output_channels].fill(0.0);

        if let Some(master) = self.passthrough_master_bus {
            let (left, right) = source_frame(usize::MAX, master);
            output[0] = left;
            output[1] = right;
            return;
        }

        let mut w = 0.0f32;
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let mut z = 0.0f32;
        for (source_index, source) in self.sources.iter().enumerate() {
            let (left, right) = source_frame(source_index, source.bus_index);
            let mono = 0.5 * (left + right);
            let coefficients = source.coefficients_at(seconds);
            w += mono * coefficients.w;
            x += mono * coefficients.x;
            y += mono * coefficients.y;
            z += mono * coefficients.z;
        }

        match self.decoder {
            SpatialDecoder::Stereo => {
                output[0] = speaker_decode(w, x, y, 0.866_025_4, -0.5);
                output[1] = speaker_decode(w, x, y, 0.866_025_4, 0.5);
            }
            SpatialDecoder::Binaural => {
                output[0] = 0.5 * (w * SQRT_2 + 0.65 * x - 0.9 * y + 0.25 * z);
                output[1] = 0.5 * (w * SQRT_2 + 0.65 * x + 0.9 * y + 0.25 * z);
            }
            SpatialDecoder::AmbisonicFirstOrder => {
                output[0] = w;
                output[1] = y;
                output[2] = z;
                output[3] = x;
            }
            SpatialDecoder::Surround51 => {
                output[0] = speaker_decode(w, x, y, 0.866_025_4, -0.5);
                output[1] = speaker_decode(w, x, y, 0.866_025_4, 0.5);
                output[2] = speaker_decode(w, x, y, 1.0, 0.0);
                output[3] = 0.0;
                output[4] = speaker_decode(w, x, y, -0.342_020_15, -0.939_692_6);
                output[5] = speaker_decode(w, x, y, -0.342_020_15, 0.939_692_6);
            }
        }
    }
}

fn speaker_decode(w: f32, x: f32, y: f32, x_weight: f32, y_weight: f32) -> f32 {
    0.5 * (w * SQRT_2 + x * x_weight + y * y_weight)
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpatialManifestError {
    Io { path: PathBuf, message: String },
    Syntax { line: usize, message: String },
    DuplicateSource { line: usize, name: String },
    TooManySources { maximum: usize },
}

impl fmt::Display for SpatialManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, message } => {
                write!(formatter, "cannot read {}: {message}", path.display())
            }
            Self::Syntax { line, message } => {
                write!(
                    formatter,
                    "invalid {SPATIAL_MANIFEST_FILE}:{line}: {message}"
                )
            }
            Self::DuplicateSource { line, name } => write!(
                formatter,
                "invalid {SPATIAL_MANIFEST_FILE}:{line}: duplicate source {name:?}"
            ),
            Self::TooManySources { maximum } => write!(
                formatter,
                "spatial scene exceeds the realtime limit of {maximum} sources"
            ),
        }
    }
}

impl Error for SpatialManifestError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SpatialPrepareError {
    MissingBus(BusId),
}

impl fmt::Display for SpatialPrepareError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingBus(bus) => write!(formatter, "spatial source references missing {bus}"),
        }
    }
}

impl Error for SpatialPrepareError {}

#[cfg(test)]
mod tests {
    use super::{PreparedSpatialScene, SpatialDecoder, SpatialManifestError, SpatialScene};
    use mcore_domain::BusId;

    #[test]
    fn motion_interpolates_angles_distance_and_holds_end() {
        let scene = SpatialScene::parse(
            "decoder foa\nsource lead bus:lead azimuth=0 distance=1\nmotion lead 2 90 0 3\n",
        )
        .unwrap();
        let prepared = PreparedSpatialScene::prepare(scene, 0, |_| Some(1)).unwrap();
        let source = &prepared.sources()[0];
        let middle = source.coefficients_at(1.0);
        assert!((middle.x - 0.5 * std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!((middle.y - middle.x).abs() < 1e-6);
        assert!((source.coefficients_at(2.0).y - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(source.coefficients_at(2.0), source.coefficients_at(20.0));
        let mut output = [0.0; 6];
        prepared.decode_frame_at(1.0, |_, _| (1.0, 1.0), &mut output);
        assert!((output[1] - middle.y).abs() < 1e-6);
    }

    #[test]
    fn motion_rejects_invalid_time_distance_and_unknown_source() {
        for line in [
            "motion lead 0 90 0 2",
            "motion lead 1 90 0 0",
            "motion missing 1 90 0 2",
            "motion lead NaN 90 0 2",
            "motion lead 1 90 91 2",
        ] {
            let text = format!("decoder stereo\nsource lead bus:lead azimuth=0\n{line}\n");
            assert!(SpatialScene::parse(&text).is_err(), "{line}");
        }
    }

    #[test]
    fn parses_explicit_foa_scene() {
        let scene = SpatialScene::parse(
            "decoder ambisonic-foa\nsource lead bus:lead azimuth=-35 elevation=12 gain=0.8\n",
        )
        .expect("scene");
        assert_eq!(scene.decoder(), SpatialDecoder::AmbisonicFirstOrder);
        assert_eq!(scene.sources().len(), 1);
        assert_eq!(scene.sources()[0].bus().as_str(), "bus:lead");
    }

    #[test]
    fn rejects_out_of_range_elevation() {
        let error = SpatialScene::parse(
            "decoder stereo\nsource lead bus:lead azimuth=0 elevation=91 gain=1\n",
        )
        .expect_err("range must fail");
        assert!(matches!(error, SpatialManifestError::Syntax { .. }));
    }

    #[test]
    fn absent_scene_is_exact_stereo_passthrough() {
        let master = BusId::parse("bus:master").expect("bus");
        let scene = PreparedSpatialScene::prepare(SpatialScene::stereo_passthrough(), 3, |bus| {
            (bus == &master).then_some(3)
        })
        .expect("prepared");
        let mut output = [0.0; 6];
        scene.decode_frame(
            |_, bus| {
                assert_eq!(bus, 3);
                (0.25, -0.75)
            },
            &mut output,
        );
        assert_eq!(&output[..2], &[0.25, -0.75]);
    }

    #[test]
    fn ambisonic_channel_order_is_w_y_z_x() {
        let bus = BusId::parse("bus:lead").expect("bus");
        let scene = SpatialScene::parse(
            "decoder ambisonic-foa\nsource lead bus:lead azimuth=90 elevation=0 gain=1\n",
        )
        .expect("scene");
        let prepared =
            PreparedSpatialScene::prepare(scene, 0, |candidate| (candidate == &bus).then_some(1))
                .expect("prepared");
        let mut output = [0.0; 6];
        prepared.decode_frame(
            |_, index| {
                assert_eq!(index, 1);
                (1.0, 1.0)
            },
            &mut output,
        );
        assert!((output[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert!((output[1] - 1.0).abs() < 1e-6);
        assert!(output[2].abs() < 1e-6);
        assert!(output[3].abs() < 1e-6);
    }
}
