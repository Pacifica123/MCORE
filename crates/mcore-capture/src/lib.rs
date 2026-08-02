//! Preallocated internal-bus capture and immediate in-memory looping.
//!
//! Configuration, buffer allocation, asset materialization, and WAV writing
//! happen on ordinary threads. During DSP, [`CaptureProcessor`] only indexes a
//! fixed buffer and never touches the filesystem, locks, or allocators.

#![forbid(unsafe_code)]

use mcore_assets::{AssetError, PreparedAudioAsset, SampleFrame};
use mcore_domain::{AudioAssetId, BusId};
use std::error::Error;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_CAPTURE_FRAMES: usize = 10_000_000;
const WAV_FRAME_BYTES: u64 = 8;
static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CaptureConfig {
    source_bus: BusId,
    source_bus_index: usize,
    return_bus: BusId,
    return_bus_index: usize,
    sample_rate: u32,
    frame_count: usize,
}

impl CaptureConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        source_bus: BusId,
        source_bus_index: usize,
        return_bus: BusId,
        return_bus_index: usize,
        sample_rate: u32,
        frame_count: usize,
        bus_count: usize,
    ) -> Result<Self, CaptureError> {
        if sample_rate == 0 {
            return Err(CaptureError::ZeroSampleRate);
        }
        if frame_count == 0 {
            return Err(CaptureError::ZeroFrames);
        }
        if frame_count > MAX_CAPTURE_FRAMES {
            return Err(CaptureError::TooManyFrames {
                actual: frame_count,
                maximum: MAX_CAPTURE_FRAMES,
            });
        }
        if source_bus_index >= bus_count {
            return Err(CaptureError::BusIndexOutsideSnapshot {
                bus_id: source_bus,
                index: source_bus_index,
                bus_count,
            });
        }
        if return_bus_index >= bus_count {
            return Err(CaptureError::BusIndexOutsideSnapshot {
                bus_id: return_bus,
                index: return_bus_index,
                bus_count,
            });
        }
        Ok(Self {
            source_bus,
            source_bus_index,
            return_bus,
            return_bus_index,
            sample_rate,
            frame_count,
        })
    }

    pub fn source_bus(&self) -> &BusId {
        &self.source_bus
    }

    pub const fn source_bus_index(&self) -> usize {
        self.source_bus_index
    }

    pub fn return_bus(&self) -> &BusId {
        &self.return_bus
    }

    pub const fn return_bus_index(&self) -> usize {
        self.return_bus_index
    }

    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub const fn frame_count(&self) -> usize {
        self.frame_count
    }
}

pub struct CaptureProcessor {
    config: CaptureConfig,
    frames: Vec<SampleFrame>,
    write_position: usize,
    loop_position: usize,
    looped_frames: u64,
    completed_loops: u64,
}

impl CaptureProcessor {
    pub fn new(config: CaptureConfig) -> Self {
        let frame_count = config.frame_count();
        Self {
            config,
            frames: vec![SampleFrame::default(); frame_count],
            write_position: 0,
            loop_position: 0,
            looped_frames: 0,
            completed_loops: 0,
        }
    }

    pub const fn config(&self) -> &CaptureConfig {
        &self.config
    }

    pub const fn captured_frames(&self) -> usize {
        self.write_position
    }

    pub const fn looped_frames(&self) -> u64 {
        self.looped_frames
    }

    pub const fn completed_loops(&self) -> u64 {
        self.completed_loops
    }

    pub fn is_complete(&self) -> bool {
        !self.frames.is_empty() && self.write_position == self.frames.len()
    }

    pub fn next_loop_frame(&mut self) -> Option<SampleFrame> {
        if !self.is_complete() {
            return None;
        }
        let frame = self.frames[self.loop_position];
        self.loop_position += 1;
        self.looped_frames = self.looped_frames.saturating_add(1);
        if self.loop_position == self.frames.len() {
            self.loop_position = 0;
            self.completed_loops = self.completed_loops.saturating_add(1);
        }
        Some(frame)
    }

    pub fn record_stereo(&mut self, left: f32, right: f32) -> bool {
        self.record(SampleFrame { left, right })
    }

    fn record(&mut self, frame: SampleFrame) -> bool {
        if self.frames.is_empty() || self.is_complete() {
            return false;
        }
        self.frames[self.write_position] = finite_frame(frame);
        self.write_position += 1;
        self.is_complete()
    }

    pub fn take_completed(&mut self) -> Option<CapturedBus> {
        if !self.is_complete() {
            return None;
        }
        let frames = std::mem::take(&mut self.frames);
        self.write_position = 0;
        self.loop_position = 0;
        Some(CapturedBus {
            source_bus: self.config.source_bus.clone(),
            return_bus: self.config.return_bus.clone(),
            sample_rate: self.config.sample_rate,
            checksum: checksum_frames(&frames),
            frames,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CapturedBus {
    source_bus: BusId,
    return_bus: BusId,
    sample_rate: u32,
    checksum: u64,
    frames: Vec<SampleFrame>,
}

impl CapturedBus {
    pub fn source_bus(&self) -> &BusId {
        &self.source_bus
    }

    pub fn return_bus(&self) -> &BusId {
        &self.return_bus
    }

    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn frames(&self) -> &[SampleFrame] {
        &self.frames
    }

    pub const fn checksum(&self) -> u64 {
        self.checksum
    }

    pub fn into_prepared_asset(self, id: AudioAssetId) -> Result<PreparedAudioAsset, AssetError> {
        PreparedAudioAsset::from_frames(id, self.sample_rate, self.frames)
    }

    pub fn write_project_wav(
        &self,
        project_root: impl AsRef<Path>,
        relative_path: impl AsRef<Path>,
        overwrite: bool,
    ) -> Result<PathBuf, CaptureWriteError> {
        write_float32_wav(
            project_root.as_ref(),
            relative_path.as_ref(),
            self.sample_rate,
            &self.frames,
            overwrite,
        )
    }
}

fn finite_frame(frame: SampleFrame) -> SampleFrame {
    SampleFrame {
        left: finite_sample(frame.left),
        right: finite_sample(frame.right),
    }
}

fn finite_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

fn checksum_frames(frames: &[SampleFrame]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for frame in frames {
        for byte in frame
            .left
            .to_le_bytes()
            .into_iter()
            .chain(frame.right.to_le_bytes())
        {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

fn write_float32_wav(
    project_root: &Path,
    relative_path: &Path,
    sample_rate: u32,
    frames: &[SampleFrame],
    overwrite: bool,
) -> Result<PathBuf, CaptureWriteError> {
    if relative_path.as_os_str().is_empty()
        || relative_path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
        || relative_path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_none_or(|extension| !extension.eq_ignore_ascii_case("wav"))
    {
        return Err(CaptureWriteError::UnsafeOutputPath(
            relative_path.to_path_buf(),
        ));
    }
    let canonical_root =
        fs::canonicalize(project_root).map_err(|source| CaptureWriteError::Io {
            operation: "resolve project root",
            path: project_root.to_path_buf(),
            source,
        })?;
    let parent = relative_path.parent().unwrap_or_else(|| Path::new("."));
    let absolute_parent = canonical_root.join(parent);
    let canonical_parent =
        fs::canonicalize(&absolute_parent).map_err(|source| CaptureWriteError::Io {
            operation: "resolve capture output directory",
            path: absolute_parent,
            source,
        })?;
    if !canonical_parent.starts_with(&canonical_root) {
        return Err(CaptureWriteError::EscapesProject(canonical_parent));
    }
    let file_name = relative_path
        .file_name()
        .expect("normal relative WAV path has a file name");
    let output = canonical_parent.join(file_name);
    if output.exists() && !overwrite {
        return Err(CaptureWriteError::AlreadyExists(output));
    }

    let data_bytes = u64::try_from(frames.len())
        .ok()
        .and_then(|count| count.checked_mul(WAV_FRAME_BYTES))
        .ok_or(CaptureWriteError::WavTooLarge)?;
    let riff_size = 36u64
        .checked_add(data_bytes)
        .ok_or(CaptureWriteError::WavTooLarge)?;
    let data_bytes_u32 = u32::try_from(data_bytes).map_err(|_| CaptureWriteError::WavTooLarge)?;
    let riff_size_u32 = u32::try_from(riff_size).map_err(|_| CaptureWriteError::WavTooLarge)?;
    let sequence = NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed);
    let temporary = canonical_parent.join(format!(
        ".{}.mcore-capture-{}-{sequence}.tmp",
        file_name.to_string_lossy(),
        std::process::id()
    ));
    let result = (|| {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|source| CaptureWriteError::Io {
                operation: "create temporary capture WAV",
                path: temporary.clone(),
                source,
            })?;
        let mut writer = BufWriter::new(file);
        write_wav_header(&mut writer, sample_rate, riff_size_u32, data_bytes_u32).map_err(
            |source| CaptureWriteError::Io {
                operation: "write capture WAV",
                path: temporary.clone(),
                source,
            },
        )?;
        for frame in frames {
            writer
                .write_all(&frame.left.to_le_bytes())
                .and_then(|()| writer.write_all(&frame.right.to_le_bytes()))
                .map_err(|source| CaptureWriteError::Io {
                    operation: "write capture WAV",
                    path: temporary.clone(),
                    source,
                })?;
        }
        writer.flush().map_err(|source| CaptureWriteError::Io {
            operation: "flush capture WAV",
            path: temporary.clone(),
            source,
        })?;
        writer
            .get_ref()
            .sync_all()
            .map_err(|source| CaptureWriteError::Io {
                operation: "sync capture WAV",
                path: temporary.clone(),
                source,
            })?;
        fs::rename(&temporary, &output).map_err(|source| CaptureWriteError::Io {
            operation: "publish capture WAV",
            path: output.clone(),
            source,
        })?;
        Ok(output.clone())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn write_wav_header(
    writer: &mut impl Write,
    sample_rate: u32,
    riff_size: u32,
    data_bytes: u32,
) -> io::Result<()> {
    writer.write_all(b"RIFF")?;
    writer.write_all(&riff_size.to_le_bytes())?;
    writer.write_all(b"WAVEfmt ")?;
    writer.write_all(&16u32.to_le_bytes())?;
    writer.write_all(&3u16.to_le_bytes())?;
    writer.write_all(&2u16.to_le_bytes())?;
    writer.write_all(&sample_rate.to_le_bytes())?;
    writer.write_all(&(sample_rate * WAV_FRAME_BYTES as u32).to_le_bytes())?;
    writer.write_all(&(WAV_FRAME_BYTES as u16).to_le_bytes())?;
    writer.write_all(&32u16.to_le_bytes())?;
    writer.write_all(b"data")?;
    writer.write_all(&data_bytes.to_le_bytes())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CaptureError {
    ZeroSampleRate,
    ZeroFrames,
    TooManyFrames {
        actual: usize,
        maximum: usize,
    },
    BusIndexOutsideSnapshot {
        bus_id: BusId,
        index: usize,
        bus_count: usize,
    },
}

impl fmt::Display for CaptureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroSampleRate => write!(formatter, "capture sample rate must be positive"),
            Self::ZeroFrames => write!(formatter, "capture length must be at least one frame"),
            Self::TooManyFrames { actual, maximum } => write!(
                formatter,
                "capture requests {actual} frames; realtime limit is {maximum}"
            ),
            Self::BusIndexOutsideSnapshot {
                bus_id,
                index,
                bus_count,
            } => write!(
                formatter,
                "capture bus {bus_id} has index {index}, but the snapshot has {bus_count} buses"
            ),
        }
    }
}

impl Error for CaptureError {}

#[derive(Debug)]
pub enum CaptureWriteError {
    UnsafeOutputPath(PathBuf),
    EscapesProject(PathBuf),
    AlreadyExists(PathBuf),
    WavTooLarge,
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for CaptureWriteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsafeOutputPath(path) => write!(
                formatter,
                "capture output must be a normal project-relative .wav path, got {:?}",
                path
            ),
            Self::EscapesProject(path) => write!(
                formatter,
                "capture output directory escapes the project: {}",
                path.display()
            ),
            Self::AlreadyExists(path) => write!(
                formatter,
                "capture output already exists: {}; pass --force to replace it",
                path.display()
            ),
            Self::WavTooLarge => write!(
                formatter,
                "captured loop does not fit a classic RIFF/WAV file"
            ),
            Self::Io {
                operation,
                path,
                source,
            } => write!(formatter, "cannot {operation} {}: {source}", path.display()),
        }
    }
}

impl Error for CaptureWriteError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CaptureConfig, CaptureProcessor, CaptureWriteError};
    use mcore_domain::{AudioAssetId, BusId};
    use std::fs;

    #[test]
    fn capture_becomes_an_immediate_exact_loop_and_sampler_asset() {
        let source = BusId::parse("bus:music").expect("bus");
        let returned = BusId::parse("bus:loop-return").expect("bus");
        let config =
            CaptureConfig::new(source, 1, returned, 2, 48_000, 3, 3).expect("capture config");
        let mut capture = CaptureProcessor::new(config);
        assert_eq!(capture.next_loop_frame(), None);
        assert!(!capture.record_stereo(1.0, -1.0));
        assert!(!capture.record_stereo(0.5, -0.5));
        assert!(capture.record_stereo(0.25, -0.25));

        let looped = (0..4)
            .map(|_| capture.next_loop_frame().expect("completed loop"))
            .collect::<Vec<_>>();
        assert_eq!(looped[0], looped[3]);
        assert_eq!(capture.completed_loops(), 1);
        let captured = capture.take_completed().expect("captured bus");
        assert_eq!(capture.next_loop_frame(), None);
        assert!(!capture.record_stereo(1.0, 1.0));
        let asset = captured
            .into_prepared_asset(AudioAssetId::parse("asset:captured").expect("asset"))
            .expect("prepared sampler asset");
        assert_eq!(asset.frames().len(), 3);
        assert_ne!(asset.checksum(), 0);
    }

    #[test]
    fn captured_wav_is_project_local_atomic_and_explicitly_overwritable() {
        let root = std::env::temp_dir().join(format!(
            "mcore-capture-wav-{}-{}",
            std::process::id(),
            super::NEXT_TEMPORARY.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("temporary project");
        let bus = BusId::parse("bus:master").expect("bus");
        let config =
            CaptureConfig::new(bus.clone(), 0, bus, 0, 48_000, 2, 1).expect("capture config");
        let mut capture = CaptureProcessor::new(config);
        capture.record_stereo(0.25, -0.25);
        capture.record_stereo(0.5, -0.5);
        let captured = capture.take_completed().expect("capture");

        let output = captured
            .write_project_wav(&root, "loop.wav", false)
            .expect("first write");
        let bytes = fs::read(&output).expect("read WAV");
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(bytes.len(), 44 + 2 * 8);
        assert!(matches!(
            captured.write_project_wav(&root, "loop.wav", false),
            Err(CaptureWriteError::AlreadyExists(_))
        ));
        captured
            .write_project_wav(&root, "loop.wav", true)
            .expect("explicit overwrite");
        assert!(matches!(
            captured.write_project_wav(&root, "../escape.wav", false),
            Err(CaptureWriteError::UnsafeOutputPath(_))
        ));
        fs::remove_dir_all(root).expect("remove temporary project");
    }
}
