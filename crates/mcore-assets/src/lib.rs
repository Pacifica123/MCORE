//! Safe project-local WAV loading and sample-rate preparation.
//!
//! This crate is deliberately used only from ordinary threads. It validates
//! every catalog path, decodes incrementally from a buffered file, and builds
//! immutable stereo buffers before an execution snapshot reaches audio code.

#![forbid(unsafe_code)]

use mcore_domain::{AudioAsset, AudioAssetId, ProjectDocument};
use std::error::Error;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub const MAX_AUDIO_ASSETS: usize = 4_096;
pub const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_PREPARED_FRAMES: usize = 100_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SampleFrame {
    pub left: f32,
    pub right: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedAudioAsset {
    id: AudioAssetId,
    source_sample_rate: u32,
    frames: Arc<[SampleFrame]>,
    checksum: u64,
}

impl PreparedAudioAsset {
    pub fn from_frames(
        id: AudioAssetId,
        sample_rate: u32,
        frames: Vec<SampleFrame>,
    ) -> Result<Self, AssetError> {
        if sample_rate == 0 {
            return Err(AssetError::ZeroTargetSampleRate);
        }
        if frames.is_empty() {
            return Err(AssetError::EmptyPreparedAsset { asset_id: id });
        }
        if frames.len() > MAX_PREPARED_FRAMES {
            return Err(AssetError::TooManyFrames {
                actual: frames.len(),
                maximum: MAX_PREPARED_FRAMES,
            });
        }
        if let Some(index) = frames
            .iter()
            .position(|frame| !frame.left.is_finite() || !frame.right.is_finite())
        {
            return Err(AssetError::NonFinitePreparedFrame {
                asset_id: id,
                index,
            });
        }
        let checksum = checksum_frames(&frames);
        Ok(Self {
            id,
            source_sample_rate: sample_rate,
            frames: Arc::from(frames),
            checksum,
        })
    }

    pub fn id(&self) -> &AudioAssetId {
        &self.id
    }

    pub const fn source_sample_rate(&self) -> u32 {
        self.source_sample_rate
    }

    pub fn frames(&self) -> &[SampleFrame] {
        &self.frames
    }

    pub const fn checksum(&self) -> u64 {
        self.checksum
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedAssetBank {
    sample_rate: u32,
    assets: Vec<PreparedAudioAsset>,
}

impl PreparedAssetBank {
    pub fn empty(sample_rate: u32) -> Result<Self, AssetError> {
        if sample_rate == 0 {
            return Err(AssetError::ZeroTargetSampleRate);
        }
        Ok(Self {
            sample_rate,
            assets: Vec::new(),
        })
    }

    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn assets(&self) -> &[PreparedAudioAsset] {
        &self.assets
    }

    pub fn index_of(&self, id: &AudioAssetId) -> Option<usize> {
        self.assets.iter().position(|asset| asset.id() == id)
    }

    pub fn get(&self, index: usize) -> Option<&PreparedAudioAsset> {
        self.assets.get(index)
    }

    pub fn insert(&mut self, asset: PreparedAudioAsset) -> Result<usize, AssetError> {
        if self.assets.len() >= MAX_AUDIO_ASSETS {
            return Err(AssetError::TooManyAssets {
                actual: self.assets.len() + 1,
                maximum: MAX_AUDIO_ASSETS,
            });
        }
        if asset.source_sample_rate() != self.sample_rate {
            return Err(AssetError::PreparedAssetRateMismatch {
                asset_id: asset.id().clone(),
                asset_rate: asset.source_sample_rate(),
                bank_rate: self.sample_rate,
            });
        }
        if self.index_of(asset.id()).is_some() {
            return Err(AssetError::DuplicatePreparedAsset(asset.id().clone()));
        }
        let index = self.assets.len();
        self.assets.push(asset);
        Ok(index)
    }
}

#[derive(Clone, Debug)]
struct DecodedAudioAsset {
    id: AudioAssetId,
    source_sample_rate: u32,
    frames: Vec<SampleFrame>,
}

#[derive(Clone, Debug)]
pub struct AssetCatalog {
    assets: Vec<DecodedAudioAsset>,
}

impl AssetCatalog {
    pub fn load(root: impl AsRef<Path>, document: &ProjectDocument) -> Result<Self, AssetError> {
        Self::load_assets(root, &document.audio_assets)
    }

    pub fn load_assets(root: impl AsRef<Path>, assets: &[AudioAsset]) -> Result<Self, AssetError> {
        if assets.len() > MAX_AUDIO_ASSETS {
            return Err(AssetError::TooManyAssets {
                actual: assets.len(),
                maximum: MAX_AUDIO_ASSETS,
            });
        }
        let root = root.as_ref();
        let canonical_root = fs::canonicalize(root).map_err(|source| AssetError::Io {
            operation: "resolve project root",
            path: root.to_path_buf(),
            source,
        })?;
        let mut decoded = Vec::with_capacity(assets.len());
        for asset in assets {
            let path = resolve_asset_path(&canonical_root, asset)?;
            let wav = decode_wav(&path)?;
            decoded.push(DecodedAudioAsset {
                id: asset.id().clone(),
                source_sample_rate: wav.sample_rate,
                frames: wav.frames,
            });
        }
        Ok(Self { assets: decoded })
    }

    pub fn prepare(&self, target_sample_rate: u32) -> Result<PreparedAssetBank, AssetError> {
        if target_sample_rate == 0 {
            return Err(AssetError::ZeroTargetSampleRate);
        }
        let mut assets = Vec::with_capacity(self.assets.len());
        for source in &self.assets {
            let frames = resample(
                &source.frames,
                source.source_sample_rate,
                target_sample_rate,
            )?;
            let checksum = checksum_frames(&frames);
            assets.push(PreparedAudioAsset {
                id: source.id.clone(),
                source_sample_rate: source.source_sample_rate,
                frames: Arc::from(frames),
                checksum,
            });
        }
        Ok(PreparedAssetBank {
            sample_rate: target_sample_rate,
            assets,
        })
    }
}

pub fn load_and_prepare(
    root: impl AsRef<Path>,
    document: &ProjectDocument,
    target_sample_rate: u32,
) -> Result<PreparedAssetBank, AssetError> {
    AssetCatalog::load(root, document)?.prepare(target_sample_rate)
}

fn resolve_asset_path(root: &Path, asset: &AudioAsset) -> Result<PathBuf, AssetError> {
    let relative = Path::new(asset.relative_path());
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(AssetError::UnsafePath {
            asset_id: asset.id().clone(),
            path: asset.relative_path().to_owned(),
        });
    }
    if relative
        .extension()
        .and_then(|extension| extension.to_str())
        .is_none_or(|extension| !extension.eq_ignore_ascii_case("wav"))
    {
        return Err(AssetError::NotWav {
            asset_id: asset.id().clone(),
            path: asset.relative_path().to_owned(),
        });
    }
    let joined = root.join(relative);
    let link_metadata = fs::symlink_metadata(&joined).map_err(|source| AssetError::Io {
        operation: "inspect audio asset",
        path: joined.clone(),
        source,
    })?;
    if link_metadata.file_type().is_symlink() || !link_metadata.is_file() {
        return Err(AssetError::UnsafeFileType {
            asset_id: asset.id().clone(),
            path: joined,
        });
    }
    if link_metadata.len() > MAX_ASSET_BYTES {
        return Err(AssetError::AssetTooLarge {
            asset_id: asset.id().clone(),
            actual: link_metadata.len(),
            maximum: MAX_ASSET_BYTES,
        });
    }
    let canonical = fs::canonicalize(&joined).map_err(|source| AssetError::Io {
        operation: "resolve audio asset",
        path: joined.clone(),
        source,
    })?;
    if !canonical.starts_with(root) {
        return Err(AssetError::EscapesProject {
            asset_id: asset.id().clone(),
            path: canonical,
        });
    }
    Ok(canonical)
}

#[derive(Clone, Copy, Debug)]
struct WavFormat {
    encoding: u16,
    channels: u16,
    sample_rate: u32,
    block_align: u16,
    bits_per_sample: u16,
}

struct DecodedWav {
    sample_rate: u32,
    frames: Vec<SampleFrame>,
}

fn decode_wav(path: &Path) -> Result<DecodedWav, AssetError> {
    let file = File::open(path).map_err(|source| AssetError::Io {
        operation: "open audio asset",
        path: path.to_path_buf(),
        source,
    })?;
    let mut reader = BufReader::new(file);
    let mut riff = [0u8; 12];
    reader
        .read_exact(&mut riff)
        .map_err(|source| wav_io(path, source))?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return Err(AssetError::InvalidWav {
            path: path.to_path_buf(),
            reason: "expected classic RIFF/WAVE header",
        });
    }

    let mut format = None;
    let mut data = None;
    loop {
        let mut header = [0u8; 8];
        match reader.read_exact(&mut header) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(source) => return Err(wav_io(path, source)),
        }
        let length = u64::from(u32::from_le_bytes(
            header[4..8].try_into().expect("four bytes"),
        ));
        let payload = reader
            .stream_position()
            .map_err(|source| wav_io(path, source))?;
        match &header[0..4] {
            b"fmt " => {
                if !(16..=128).contains(&length) {
                    return Err(AssetError::InvalidWav {
                        path: path.to_path_buf(),
                        reason: "fmt chunk must contain 16..128 bytes",
                    });
                }
                let mut bytes = vec![0u8; usize::try_from(length).expect("small fmt chunk")];
                reader
                    .read_exact(&mut bytes)
                    .map_err(|source| wav_io(path, source))?;
                format = Some(WavFormat {
                    encoding: u16::from_le_bytes([bytes[0], bytes[1]]),
                    channels: u16::from_le_bytes([bytes[2], bytes[3]]),
                    sample_rate: u32::from_le_bytes(bytes[4..8].try_into().expect("four bytes")),
                    block_align: u16::from_le_bytes([bytes[12], bytes[13]]),
                    bits_per_sample: u16::from_le_bytes([bytes[14], bytes[15]]),
                });
            }
            b"data" => {
                data = Some((payload, length));
                reader
                    .seek(SeekFrom::Current(i64::try_from(length).map_err(|_| {
                        AssetError::InvalidWav {
                            path: path.to_path_buf(),
                            reason: "data chunk is too large",
                        }
                    })?))
                    .map_err(|source| wav_io(path, source))?;
            }
            _ => {
                reader
                    .seek(SeekFrom::Current(i64::try_from(length).map_err(|_| {
                        AssetError::InvalidWav {
                            path: path.to_path_buf(),
                            reason: "chunk is too large",
                        }
                    })?))
                    .map_err(|source| wav_io(path, source))?;
            }
        }
        if length % 2 == 1 {
            reader
                .seek(SeekFrom::Current(1))
                .map_err(|source| wav_io(path, source))?;
        }
    }

    let format = format.ok_or_else(|| AssetError::InvalidWav {
        path: path.to_path_buf(),
        reason: "missing fmt chunk",
    })?;
    let (offset, length) = data.ok_or_else(|| AssetError::InvalidWav {
        path: path.to_path_buf(),
        reason: "missing data chunk",
    })?;
    validate_format(path, format, length)?;
    reader
        .seek(SeekFrom::Start(offset))
        .map_err(|source| wav_io(path, source))?;
    let frame_count = length / u64::from(format.block_align);
    let frame_count = usize::try_from(frame_count).map_err(|_| AssetError::InvalidWav {
        path: path.to_path_buf(),
        reason: "frame count exceeds addressable memory",
    })?;
    if frame_count == 0 {
        return Err(AssetError::InvalidWav {
            path: path.to_path_buf(),
            reason: "audio data is empty",
        });
    }
    if frame_count > MAX_PREPARED_FRAMES {
        return Err(AssetError::TooManyFrames {
            actual: frame_count,
            maximum: MAX_PREPARED_FRAMES,
        });
    }
    let mut frames = Vec::with_capacity(frame_count);
    let bytes_per_sample = usize::from(format.bits_per_sample / 8);
    let frame_bytes = usize::from(format.block_align);
    let mut buffer = [0u8; 8];
    for _ in 0..frame_count {
        reader
            .read_exact(&mut buffer[..frame_bytes])
            .map_err(|source| wav_io(path, source))?;
        let left = decode_sample(path, format, &buffer[..bytes_per_sample])?;
        let right = if format.channels == 1 {
            left
        } else {
            decode_sample(
                path,
                format,
                &buffer[bytes_per_sample..bytes_per_sample * 2],
            )?
        };
        frames.push(SampleFrame { left, right });
    }
    Ok(DecodedWav {
        sample_rate: format.sample_rate,
        frames,
    })
}

fn validate_format(path: &Path, format: WavFormat, data_length: u64) -> Result<(), AssetError> {
    let valid_encoding = (format.encoding == 1 && format.bits_per_sample == 16)
        || (format.encoding == 3 && format.bits_per_sample == 32);
    let expected_align = format.channels.saturating_mul(format.bits_per_sample / 8);
    if !valid_encoding
        || !matches!(format.channels, 1 | 2)
        || format.sample_rate == 0
        || format.block_align != expected_align
        || data_length % u64::from(format.block_align.max(1)) != 0
    {
        return Err(AssetError::UnsupportedWav {
            path: path.to_path_buf(),
            encoding: format.encoding,
            channels: format.channels,
            bits_per_sample: format.bits_per_sample,
            sample_rate: format.sample_rate,
        });
    }
    Ok(())
}

fn decode_sample(path: &Path, format: WavFormat, bytes: &[u8]) -> Result<f32, AssetError> {
    let sample = match format.encoding {
        1 => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32_768.0,
        3 => f32::from_le_bytes(bytes.try_into().expect("validated float32 sample")),
        _ => unreachable!("format validated before decoding"),
    };
    if !sample.is_finite() || sample.abs() > 16.0 {
        return Err(AssetError::InvalidWav {
            path: path.to_path_buf(),
            reason: "sample is non-finite or outside the safety range -16..16",
        });
    }
    Ok(sample)
}

fn resample(
    source: &[SampleFrame],
    source_rate: u32,
    target_rate: u32,
) -> Result<Vec<SampleFrame>, AssetError> {
    if source_rate == target_rate {
        return Ok(source.to_vec());
    }
    let numerator = (source.len() as u128)
        .checked_mul(u128::from(target_rate))
        .ok_or(AssetError::ResampleOverflow)?;
    let output_len = numerator.div_ceil(u128::from(source_rate));
    let output_len = usize::try_from(output_len).map_err(|_| AssetError::ResampleOverflow)?;
    if output_len == 0 || output_len > MAX_PREPARED_FRAMES {
        return Err(AssetError::TooManyFrames {
            actual: output_len,
            maximum: MAX_PREPARED_FRAMES,
        });
    }
    let mut output = Vec::with_capacity(output_len);
    for index in 0..output_len {
        let position = (index as f64) * f64::from(source_rate) / f64::from(target_rate);
        let lower = position.floor() as usize;
        let upper = lower.saturating_add(1).min(source.len() - 1);
        let fraction = (position - lower as f64) as f32;
        let first = source[lower.min(source.len() - 1)];
        let second = source[upper];
        output.push(SampleFrame {
            left: first.left + (second.left - first.left) * fraction,
            right: first.right + (second.right - first.right) * fraction,
        });
    }
    Ok(output)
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

fn wav_io(path: &Path, source: io::Error) -> AssetError {
    AssetError::Io {
        operation: "read WAV",
        path: path.to_path_buf(),
        source,
    }
}

#[derive(Debug)]
pub enum AssetError {
    ZeroTargetSampleRate,
    TooManyAssets {
        actual: usize,
        maximum: usize,
    },
    UnsafePath {
        asset_id: AudioAssetId,
        path: String,
    },
    NotWav {
        asset_id: AudioAssetId,
        path: String,
    },
    UnsafeFileType {
        asset_id: AudioAssetId,
        path: PathBuf,
    },
    EscapesProject {
        asset_id: AudioAssetId,
        path: PathBuf,
    },
    AssetTooLarge {
        asset_id: AudioAssetId,
        actual: u64,
        maximum: u64,
    },
    InvalidWav {
        path: PathBuf,
        reason: &'static str,
    },
    UnsupportedWav {
        path: PathBuf,
        encoding: u16,
        channels: u16,
        bits_per_sample: u16,
        sample_rate: u32,
    },
    TooManyFrames {
        actual: usize,
        maximum: usize,
    },
    EmptyPreparedAsset {
        asset_id: AudioAssetId,
    },
    NonFinitePreparedFrame {
        asset_id: AudioAssetId,
        index: usize,
    },
    DuplicatePreparedAsset(AudioAssetId),
    PreparedAssetRateMismatch {
        asset_id: AudioAssetId,
        asset_rate: u32,
        bank_rate: u32,
    },
    ResampleOverflow,
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for AssetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroTargetSampleRate => write!(formatter, "target sample rate must be positive"),
            Self::TooManyAssets { actual, maximum } => {
                write!(
                    formatter,
                    "audio catalog has {actual} assets; limit is {maximum}"
                )
            }
            Self::UnsafePath { asset_id, path } => write!(
                formatter,
                "audio asset {asset_id} uses unsafe non-normal relative path {path:?}"
            ),
            Self::NotWav { asset_id, path } => {
                write!(
                    formatter,
                    "audio asset {asset_id} is not a .wav file: {path:?}"
                )
            }
            Self::UnsafeFileType { asset_id, path } => write!(
                formatter,
                "audio asset {asset_id} must be a regular non-symlink file: {}",
                path.display()
            ),
            Self::EscapesProject { asset_id, path } => write!(
                formatter,
                "audio asset {asset_id} resolves outside the project: {}",
                path.display()
            ),
            Self::AssetTooLarge {
                asset_id,
                actual,
                maximum,
            } => write!(
                formatter,
                "audio asset {asset_id} is {actual} bytes; limit is {maximum}"
            ),
            Self::InvalidWav { path, reason } => {
                write!(formatter, "invalid WAV {}: {reason}", path.display())
            }
            Self::UnsupportedWav {
                path,
                encoding,
                channels,
                bits_per_sample,
                sample_rate,
            } => write!(
                formatter,
                "unsupported WAV {}: encoding={encoding}, channels={channels}, bits={bits_per_sample}, rate={sample_rate}",
                path.display()
            ),
            Self::TooManyFrames { actual, maximum } => {
                write!(
                    formatter,
                    "prepared asset has {actual} frames; limit is {maximum}"
                )
            }
            Self::EmptyPreparedAsset { asset_id } => {
                write!(formatter, "prepared audio asset {asset_id} has no frames")
            }
            Self::NonFinitePreparedFrame { asset_id, index } => write!(
                formatter,
                "prepared audio asset {asset_id} has a non-finite sample at frame {index}"
            ),
            Self::DuplicatePreparedAsset(asset_id) => {
                write!(formatter, "prepared audio asset {asset_id} is duplicated")
            }
            Self::PreparedAssetRateMismatch {
                asset_id,
                asset_rate,
                bank_rate,
            } => write!(
                formatter,
                "prepared audio asset {asset_id} is {asset_rate} Hz but the bank is {bank_rate} Hz"
            ),
            Self::ResampleOverflow => write!(formatter, "resampled asset length overflow"),
            Self::Io {
                operation,
                path,
                source,
            } => {
                write!(formatter, "cannot {operation} {}: {source}", path.display())
            }
        }
    }
}

impl Error for AssetError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AssetCatalog, AssetError};
    use mcore_domain::{AudioAsset, AudioAssetId, ProjectDocument, ProjectId, ProjectMetadata};
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("mcore-assets-{}-{unique}", std::process::id()));
            fs::create_dir_all(root.join("assets")).expect("create fixture");
            Self(root)
        }

        fn root(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn document(path: &str) -> ProjectDocument {
        ProjectDocument {
            metadata: ProjectMetadata::new(
                ProjectId::parse("project:asset-test").expect("id"),
                "Asset test",
                1,
            ),
            clocks: vec![],
            tunings: vec![],
            audio_assets: vec![AudioAsset::new(
                AudioAssetId::parse("asset:pulse").expect("id"),
                path,
            )],
            instruments: vec![],
            buses: vec![],
            sends: vec![],
            automation: vec![],
            tracks: vec![],
            arrangement: None,
        }
    }

    fn write_pcm16(path: &Path, rate: u32, samples: &[i16]) {
        let data_bytes = u32::try_from(samples.len() * 2).expect("small fixture");
        let mut file = fs::File::create(path).expect("create WAV");
        file.write_all(b"RIFF").expect("write");
        file.write_all(&(36 + data_bytes).to_le_bytes())
            .expect("write");
        file.write_all(b"WAVEfmt ").expect("write");
        file.write_all(&16u32.to_le_bytes()).expect("write");
        file.write_all(&1u16.to_le_bytes()).expect("write");
        file.write_all(&1u16.to_le_bytes()).expect("write");
        file.write_all(&rate.to_le_bytes()).expect("write");
        file.write_all(&(rate * 2).to_le_bytes()).expect("write");
        file.write_all(&2u16.to_le_bytes()).expect("write");
        file.write_all(&16u16.to_le_bytes()).expect("write");
        file.write_all(b"data").expect("write");
        file.write_all(&data_bytes.to_le_bytes()).expect("write");
        for sample in samples {
            file.write_all(&sample.to_le_bytes()).expect("write sample");
        }
    }

    #[test]
    fn mono_pcm16_is_streamed_and_resampled_before_runtime() {
        let fixture = Fixture::new();
        write_pcm16(
            &fixture.root().join("assets/pulse.wav"),
            24_000,
            &[0, i16::MAX, 0, i16::MIN],
        );
        let catalog = AssetCatalog::load(fixture.root(), &document("assets/pulse.wav"))
            .expect("load catalog");
        let prepared = catalog.prepare(48_000).expect("prepare");

        assert_eq!(prepared.assets().len(), 1);
        assert_eq!(prepared.assets()[0].frames().len(), 8);
        assert_eq!(
            prepared.assets()[0].frames()[2].left,
            prepared.assets()[0].frames()[2].right
        );
        assert_ne!(prepared.assets()[0].checksum(), 0);
    }

    #[test]
    fn traversal_is_rejected_before_file_access() {
        let fixture = Fixture::new();
        let error = AssetCatalog::load(fixture.root(), &document("../escape.wav"))
            .expect_err("traversal must fail");
        assert!(matches!(error, AssetError::UnsafePath { .. }));
    }
}
