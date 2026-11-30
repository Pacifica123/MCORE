use mcore_engine::{EngineConfigError, ProcessError, SineEngine};
use mcore_scheduler::ExecutionSnapshot;
use std::error::Error;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;
const PCM_HEADER_BYTES: u64 = 44;
const FLOAT_HEADER_BYTES: u64 = 56;
const MAX_RIFF_SIZE: u64 = u32::MAX as u64;

static TEMPORARY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WavEncoding {
    Float32,
    Pcm16,
}

impl WavEncoding {
    pub const fn bits_per_sample(self) -> u16 {
        match self {
            Self::Float32 => 32,
            Self::Pcm16 => 16,
        }
    }

    pub const fn bytes_per_frame(self, channels: u16) -> u16 {
        channels * (self.bits_per_sample() / 8)
    }

    const fn format_tag(self) -> u16 {
        match self {
            Self::Float32 => 3,
            Self::Pcm16 => 1,
        }
    }

    const fn header_bytes(self) -> u64 {
        match self {
            Self::Float32 => FLOAT_HEADER_BYTES,
            Self::Pcm16 => PCM_HEADER_BYTES,
        }
    }
}

impl fmt::Display for WavEncoding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Float32 => write!(formatter, "float32"),
            Self::Pcm16 => write!(formatter, "pcm16"),
        }
    }
}

impl FromStr for WavEncoding {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "float32" | "f32" => Ok(Self::Float32),
            "pcm16" | "s16" => Ok(Self::Pcm16),
            other => Err(format!(
                "unknown WAV encoding {other:?}; expected float32 or pcm16"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WavRenderOptions {
    pub encoding: WavEncoding,
    pub maximum_voices: usize,
    pub tail_frames: u64,
    pub overwrite: bool,
}

impl WavRenderOptions {
    pub fn new(
        encoding: WavEncoding,
        maximum_voices: usize,
        tail_frames: u64,
        overwrite: bool,
    ) -> Result<Self, WavRenderError> {
        if maximum_voices == 0 {
            return Err(WavRenderError::ZeroVoices);
        }
        Ok(Self {
            encoding,
            maximum_voices,
            tail_frames,
            overwrite,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderReport {
    pub output: PathBuf,
    pub encoding: WavEncoding,
    pub sample_rate: u32,
    pub output_channels: u16,
    pub block_frames: usize,
    pub timeline_frames: u64,
    pub tail_frames: u64,
    pub output_frames: u64,
    pub data_bytes: u64,
    pub file_bytes: u64,
    pub peak: f32,
    pub rms: f64,
    pub overload_samples: u64,
    pub clipped_samples: u64,
    pub started_notes: u64,
    pub stolen_voices: u64,
    pub feedback_clamps: u64,
    pub plugin_processed_nodes: u64,
    pub plugin_bypassed_nodes: u64,
    pub plugin_failed_nodes: u64,
    pub audio_checksum: u64,
}

pub fn render_snapshot_to_wav(
    snapshot: Arc<ExecutionSnapshot>,
    output: impl AsRef<Path>,
    options: WavRenderOptions,
) -> Result<RenderReport, WavRenderError> {
    render_snapshot_to_wav_controlled(snapshot, output, options, |_, _| true)
}

/// Callback runs on the rendering worker; false cancels before publication.
pub fn render_snapshot_to_wav_controlled(
    snapshot: Arc<ExecutionSnapshot>,
    output: impl AsRef<Path>,
    options: WavRenderOptions,
    mut progress: impl FnMut(u64, u64) -> bool,
) -> Result<RenderReport, WavRenderError> {
    validate_output_path(output.as_ref())?;
    if options.maximum_voices == 0 {
        return Err(WavRenderError::ZeroVoices);
    }

    let end_frame = snapshot.end_frame().ok_or(WavRenderError::EmptySnapshot)?;
    if end_frame <= 0 {
        return Err(WavRenderError::EndsBeforeTransportEpoch);
    }
    let timeline_frames =
        u64::try_from(end_frame).map_err(|_| WavRenderError::FrameCountOutsideU64)?;
    let output_frames = timeline_frames
        .checked_add(options.tail_frames)
        .ok_or(WavRenderError::FrameCountOverflow)?;
    let output_channels = u16::try_from(snapshot.spatial().output_channels())
        .map_err(|_| WavRenderError::TooManyChannels)?;
    let sizes = WaveSizes::new(
        output_frames,
        options.encoding,
        snapshot.sample_rate().get(),
        output_channels,
    )?;

    let output = output.as_ref().to_path_buf();
    if !options.overwrite && output.exists() {
        return Err(WavRenderError::OutputExists(output));
    }

    let temporary = TemporaryOutput::create(&output)?;
    let file = temporary.file.try_clone().map_err(WavRenderError::Io)?;
    let mut writer = BufWriter::new(file);
    write_header(
        &mut writer,
        options.encoding,
        snapshot.sample_rate().get(),
        output_channels,
        output_frames,
        sizes,
    )?;

    let block_frames = snapshot.block_frames();
    if block_frames == 0 {
        return Err(WavRenderError::ZeroBlockSize);
    }
    let channel_count = usize::from(output_channels);
    let block_samples = block_frames
        .checked_mul(channel_count)
        .ok_or(WavRenderError::FrameCountOverflow)?;
    let mut interleaved = vec![0.0f32; block_samples];
    let mut engine = SineEngine::new_offline(snapshot, options.maximum_voices)
        .map_err(WavRenderError::Engine)?;
    let mut remaining = output_frames;
    let mut accumulator = RenderAccumulator::new(options.encoding);

    while remaining > 0 {
        if !progress(output_frames - remaining, output_frames) {
            return Err(WavRenderError::Cancelled);
        }
        let frames = usize::try_from(remaining.min(block_frames as u64))
            .map_err(|_| WavRenderError::FrameCountOutsideU64)?;
        let samples = frames
            .checked_mul(channel_count)
            .ok_or(WavRenderError::FrameCountOverflow)?;
        let report = engine
            .process_interleaved(&mut interleaved[..samples])
            .map_err(WavRenderError::Process)?;
        accumulator.started_notes += report.started_notes;
        accumulator.stolen_voices += report.stolen_voices;
        accumulator.feedback_clamps += report.feedback_clamps;
        accumulator.plugin_processed_nodes += report.plugin_processed_nodes;
        accumulator.plugin_bypassed_nodes += report.plugin_bypassed_nodes;
        accumulator.plugin_failed_nodes += report.plugin_failed_nodes;

        let labels = engine.output_channel_labels();
        for (frame_index, frame) in interleaved[..samples]
            .chunks_exact(channel_count)
            .enumerate()
        {
            for (channel_index, sample) in frame.iter().enumerate() {
                accumulator.write_sample(
                    &mut writer,
                    *sample,
                    frame_index,
                    labels[channel_index],
                )?;
            }
        }
        remaining -= frames as u64;
    }

    writer.flush().map_err(WavRenderError::Io)?;
    let file = writer
        .into_inner()
        .map_err(|error| WavRenderError::Io(error.into_error()))?;
    file.sync_all().map_err(WavRenderError::Io)?;
    drop(file);
    if !progress(output_frames, output_frames) {
        return Err(WavRenderError::Cancelled);
    }
    temporary.publish(&output, options.overwrite)?;

    let sample_count = output_frames.saturating_mul(u64::from(output_channels));
    let rms = if sample_count == 0 {
        0.0
    } else {
        (accumulator.sum_squares / sample_count as f64).sqrt()
    };

    Ok(RenderReport {
        output,
        encoding: options.encoding,
        sample_rate: engine.snapshot().sample_rate().get(),
        output_channels,
        block_frames,
        timeline_frames,
        tail_frames: options.tail_frames,
        output_frames,
        data_bytes: sizes.data_bytes,
        file_bytes: sizes.file_bytes,
        peak: accumulator.peak,
        rms,
        overload_samples: accumulator.overload_samples,
        clipped_samples: accumulator.clipped_samples,
        started_notes: accumulator.started_notes,
        stolen_voices: accumulator.stolen_voices,
        feedback_clamps: accumulator.feedback_clamps,
        plugin_processed_nodes: accumulator.plugin_processed_nodes,
        plugin_bypassed_nodes: accumulator.plugin_bypassed_nodes,
        plugin_failed_nodes: accumulator.plugin_failed_nodes,
        audio_checksum: accumulator.checksum,
    })
}

fn validate_output_path(output: &Path) -> Result<(), WavRenderError> {
    let extension = output
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default();
    if !extension.eq_ignore_ascii_case("wav") {
        return Err(WavRenderError::WrongExtension(output.to_path_buf()));
    }
    if output.file_name().is_none() {
        return Err(WavRenderError::MissingFileName(output.to_path_buf()));
    }
    let parent = output_parent(output);
    if !parent.is_dir() {
        return Err(WavRenderError::MissingParent(parent.to_path_buf()));
    }
    Ok(())
}

fn output_parent(output: &Path) -> &Path {
    output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

#[derive(Clone, Copy, Debug)]
struct WaveSizes {
    data_bytes: u64,
    file_bytes: u64,
    riff_size: u32,
    byte_rate: u32,
    block_align: u16,
}

impl WaveSizes {
    fn new(
        output_frames: u64,
        encoding: WavEncoding,
        sample_rate: u32,
        channels: u16,
    ) -> Result<Self, WavRenderError> {
        let block_align = encoding.bytes_per_frame(channels);
        let data_bytes = output_frames
            .checked_mul(u64::from(block_align))
            .ok_or(WavRenderError::WaveTooLarge)?;
        let file_bytes = encoding
            .header_bytes()
            .checked_add(data_bytes)
            .ok_or(WavRenderError::WaveTooLarge)?;
        let riff_size = file_bytes
            .checked_sub(8)
            .and_then(|size| u32::try_from(size).ok())
            .ok_or(WavRenderError::WaveTooLarge)?;
        if data_bytes > MAX_RIFF_SIZE {
            return Err(WavRenderError::WaveTooLarge);
        }
        let byte_rate = sample_rate
            .checked_mul(u32::from(block_align))
            .ok_or(WavRenderError::WaveTooLarge)?;
        Ok(Self {
            data_bytes,
            file_bytes,
            riff_size,
            byte_rate,
            block_align,
        })
    }
}

fn write_header(
    writer: &mut impl Write,
    encoding: WavEncoding,
    sample_rate: u32,
    channels: u16,
    output_frames: u64,
    sizes: WaveSizes,
) -> Result<(), WavRenderError> {
    writer.write_all(b"RIFF").map_err(WavRenderError::Io)?;
    write_u32(writer, sizes.riff_size)?;
    writer.write_all(b"WAVE").map_err(WavRenderError::Io)?;
    writer.write_all(b"fmt ").map_err(WavRenderError::Io)?;
    write_u32(writer, 16)?;
    write_u16(writer, encoding.format_tag())?;
    write_u16(writer, channels)?;
    write_u32(writer, sample_rate)?;
    write_u32(writer, sizes.byte_rate)?;
    write_u16(writer, sizes.block_align)?;
    write_u16(writer, encoding.bits_per_sample())?;

    if encoding == WavEncoding::Float32 {
        writer.write_all(b"fact").map_err(WavRenderError::Io)?;
        write_u32(writer, 4)?;
        let frame_count = u32::try_from(output_frames).map_err(|_| WavRenderError::WaveTooLarge)?;
        write_u32(writer, frame_count)?;
    }

    writer.write_all(b"data").map_err(WavRenderError::Io)?;
    let data_bytes = u32::try_from(sizes.data_bytes).map_err(|_| WavRenderError::WaveTooLarge)?;
    write_u32(writer, data_bytes)?;
    Ok(())
}

fn write_u16(writer: &mut impl Write, value: u16) -> Result<(), WavRenderError> {
    writer
        .write_all(&value.to_le_bytes())
        .map_err(WavRenderError::Io)
}

fn write_u32(writer: &mut impl Write, value: u32) -> Result<(), WavRenderError> {
    writer
        .write_all(&value.to_le_bytes())
        .map_err(WavRenderError::Io)
}

struct RenderAccumulator {
    encoding: WavEncoding,
    peak: f32,
    sum_squares: f64,
    overload_samples: u64,
    clipped_samples: u64,
    started_notes: u64,
    stolen_voices: u64,
    feedback_clamps: u64,
    plugin_processed_nodes: u64,
    plugin_bypassed_nodes: u64,
    plugin_failed_nodes: u64,
    checksum: u64,
}

impl RenderAccumulator {
    const fn new(encoding: WavEncoding) -> Self {
        Self {
            encoding,
            peak: 0.0,
            sum_squares: 0.0,
            overload_samples: 0,
            clipped_samples: 0,
            started_notes: 0,
            stolen_voices: 0,
            feedback_clamps: 0,
            plugin_processed_nodes: 0,
            plugin_bypassed_nodes: 0,
            plugin_failed_nodes: 0,
            checksum: FNV_OFFSET_BASIS,
        }
    }

    fn write_sample(
        &mut self,
        writer: &mut impl Write,
        sample: f32,
        frame_in_block: usize,
        channel: &'static str,
    ) -> Result<(), WavRenderError> {
        if !sample.is_finite() {
            return Err(WavRenderError::NonFiniteSample {
                frame_in_block,
                channel,
            });
        }
        self.peak = self.peak.max(sample.abs());
        self.sum_squares += f64::from(sample) * f64::from(sample);
        if !(-1.0..=1.0).contains(&sample) {
            self.overload_samples += 1;
        }

        match self.encoding {
            WavEncoding::Float32 => {
                let bytes = sample.to_le_bytes();
                writer.write_all(&bytes).map_err(WavRenderError::Io)?;
                self.hash_bytes(&bytes);
            }
            WavEncoding::Pcm16 => {
                let clamped = sample.clamp(-1.0, 1.0);
                if clamped != sample {
                    self.clipped_samples += 1;
                }
                let scale = if clamped.is_sign_negative() {
                    32_768.0
                } else {
                    32_767.0
                };
                let quantized = (clamped * scale).round() as i16;
                let bytes = quantized.to_le_bytes();
                writer.write_all(&bytes).map_err(WavRenderError::Io)?;
                self.hash_bytes(&bytes);
            }
        }
        Ok(())
    }

    fn hash_bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.checksum ^= u64::from(*byte);
            self.checksum = self.checksum.wrapping_mul(FNV_PRIME);
        }
    }
}

struct TemporaryOutput {
    path: Option<PathBuf>,
    file: File,
}

impl TemporaryOutput {
    fn create(output: &Path) -> Result<Self, WavRenderError> {
        let parent = output_parent(output);
        let file_name = output
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| WavRenderError::MissingFileName(output.to_path_buf()))?;

        for _ in 0..100 {
            let sequence = TEMPORARY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(
                ".{file_name}.mcore-render-{}-{sequence}.tmp",
                std::process::id()
            ));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        path: Some(path),
                        file,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(WavRenderError::Io(error)),
            }
        }
        Err(WavRenderError::TemporaryNameExhausted)
    }

    fn publish(mut self, output: &Path, overwrite: bool) -> Result<(), WavRenderError> {
        let path = self
            .path
            .as_ref()
            .expect("temporary output remains armed before publish");
        if overwrite {
            fs::rename(path, output).map_err(WavRenderError::Io)?;
        } else {
            match fs::hard_link(path, output) {
                Ok(()) => {
                    fs::remove_file(path).map_err(WavRenderError::Io)?;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(WavRenderError::OutputExists(output.to_path_buf()));
                }
                Err(error) => return Err(WavRenderError::Io(error)),
            }
        }
        self.path = None;
        Ok(())
    }
}

impl Drop for TemporaryOutput {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

#[derive(Debug)]
pub enum WavRenderError {
    Cancelled,
    ZeroVoices,
    ZeroBlockSize,
    EmptySnapshot,
    EndsBeforeTransportEpoch,
    FrameCountOutsideU64,
    FrameCountOverflow,
    WaveTooLarge,
    TooManyChannels,
    WrongExtension(PathBuf),
    MissingFileName(PathBuf),
    MissingParent(PathBuf),
    OutputExists(PathBuf),
    TemporaryNameExhausted,
    NonFiniteSample {
        frame_in_block: usize,
        channel: &'static str,
    },
    Engine(EngineConfigError),
    Process(ProcessError),
    Io(io::Error),
}

impl fmt::Display for WavRenderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(formatter, "render cancelled before publication"),
            Self::ZeroVoices => write!(formatter, "maximum voice count must be greater than zero"),
            Self::ZeroBlockSize => write!(formatter, "offline render block size must be positive"),
            Self::EmptySnapshot => write!(formatter, "cannot render an empty execution snapshot"),
            Self::EndsBeforeTransportEpoch => {
                write!(formatter, "execution snapshot ends before frame zero")
            }
            Self::FrameCountOutsideU64 => {
                write!(formatter, "offline render frame count is out of range")
            }
            Self::FrameCountOverflow => write!(formatter, "render tail exceeds the frame timeline"),
            Self::TooManyChannels => {
                write!(formatter, "spatial decoder channel count does not fit WAV")
            }
            Self::WaveTooLarge => {
                write!(
                    formatter,
                    "classic RIFF/WAV output would exceed its 4 GiB size limit"
                )
            }
            Self::WrongExtension(path) => {
                write!(
                    formatter,
                    "WAV output path must end in .wav: {}",
                    path.display()
                )
            }
            Self::MissingFileName(path) => {
                write!(
                    formatter,
                    "WAV output path has no file name: {}",
                    path.display()
                )
            }
            Self::MissingParent(path) => {
                write!(
                    formatter,
                    "WAV output directory does not exist: {}",
                    path.display()
                )
            }
            Self::OutputExists(path) => write!(
                formatter,
                "WAV output already exists: {}; pass --force to replace it",
                path.display()
            ),
            Self::TemporaryNameExhausted => {
                write!(formatter, "cannot reserve a temporary WAV output name")
            }
            Self::NonFiniteSample {
                frame_in_block,
                channel,
            } => write!(
                formatter,
                "DSP produced a non-finite {channel} sample at block frame {frame_in_block}"
            ),
            Self::Engine(error) => error.fmt(formatter),
            Self::Process(error) => error.fmt(formatter),
            Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl Error for WavRenderError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Engine(error) => Some(error),
            Self::Process(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::Cancelled
            | Self::ZeroVoices
            | Self::ZeroBlockSize
            | Self::EmptySnapshot
            | Self::EndsBeforeTransportEpoch
            | Self::FrameCountOutsideU64
            | Self::FrameCountOverflow
            | Self::WaveTooLarge
            | Self::TooManyChannels
            | Self::WrongExtension(_)
            | Self::MissingFileName(_)
            | Self::MissingParent(_)
            | Self::OutputExists(_)
            | Self::TemporaryNameExhausted
            | Self::NonFiniteSample { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FLOAT_HEADER_BYTES, PCM_HEADER_BYTES, WavEncoding, WavRenderError, WavRenderOptions,
        WaveSizes, render_snapshot_to_wav, validate_output_path,
    };
    use mcore_domain::{
        BipolarValue, Bus, BusId, Clock, ClockId, EventId, Frequency, Instrument, InstrumentId,
        InstrumentKind, Meter, MusicalDuration, MusicalTime, NoteEvent, Pitch, ProjectDocument,
        ProjectId, ProjectMetadata, Rational, Tempo, TimeUnit, Track, TrackId, Tuning, TuningId,
        TuningReference, UnitValue,
    };
    use mcore_scheduler::{SampleRate, prepare_snapshot_with_block};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let sequence = TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "mcore-render-test-{}-{sequence}",
                std::process::id()
            ));
            fs::create_dir(&path).expect("test directory must be created");
            Self(path)
        }

        fn join(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn snapshot(block_frames: usize) -> Arc<mcore_scheduler::ExecutionSnapshot> {
        let clock_id = ClockId::parse("clock:main").expect("valid id");
        let tuning_id = TuningId::parse("tuning:19edo").expect("valid id");
        let instrument_id = InstrumentId::parse("instrument:sine").expect("valid id");
        let bus_id = BusId::parse("bus:master").expect("valid id");
        let document = ProjectDocument {
            metadata: ProjectMetadata::new(
                ProjectId::parse("project:wav-test").expect("valid id"),
                "WAV test",
                1,
            ),
            clocks: vec![Clock::new(
                clock_id.clone(),
                Tempo::new(Rational::from_integer(60)).expect("positive tempo"),
                Meter::new(4, 4).expect("valid meter"),
                None,
            )],
            tunings: vec![
                Tuning::equal_division(
                    tuning_id.clone(),
                    19,
                    Rational::from_integer(1200),
                    TuningReference::new(
                        0,
                        Frequency::from_hertz(440).expect("positive frequency"),
                    ),
                )
                .expect("valid tuning"),
            ],
            audio_assets: vec![],
            instruments: vec![Instrument::new(
                instrument_id.clone(),
                InstrumentKind::BuiltinSine,
            )],
            buses: vec![Bus::new(bus_id.clone(), None)],
            sends: vec![],
            automation: vec![],
            tracks: vec![Track::new(
                TrackId::parse("track:test").expect("valid id"),
                clock_id.clone(),
                instrument_id,
                bus_id,
                vec![NoteEvent::new(
                    EventId::parse("event:one").expect("valid id"),
                    MusicalTime::new(clock_id, Rational::ZERO, TimeUnit::Beats),
                    MusicalDuration::new(
                        Rational::new(1, 100).expect("valid fraction"),
                        TimeUnit::Beats,
                    )
                    .expect("positive duration"),
                    Pitch::Degree {
                        tuning: tuning_id,
                        degree: 0,
                    },
                    UnitValue::new(Rational::new(4, 5).expect("valid fraction"))
                        .expect("unit velocity"),
                    BipolarValue::new(Rational::ZERO).expect("valid pan"),
                )],
            )],
            arrangement: None,
        };
        Arc::new(
            prepare_snapshot_with_block(
                &document,
                SampleRate::new(8_000).expect("valid sample rate"),
                block_frames,
            )
            .expect("valid snapshot"),
        )
    }

    fn options(encoding: WavEncoding, tail_frames: u64) -> WavRenderOptions {
        WavRenderOptions::new(encoding, 8, tail_frames, false).expect("valid options")
    }

    fn u16_at(bytes: &[u8], offset: usize) -> u16 {
        u16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("two bytes"))
    }

    fn u32_at(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
    }

    #[test]
    fn cancelled_render_never_publishes_or_overwrites() {
        let directory = TestDirectory::new();
        let output = directory.join("cancel.wav");
        let result = super::render_snapshot_to_wav_controlled(
            snapshot(16),
            &output,
            options(WavEncoding::Float32, 0),
            |_, _| false,
        );
        assert!(matches!(result, Err(WavRenderError::Cancelled)));
        assert!(!output.exists());
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 0);
        fs::write(&output, b"original").unwrap();
        let result = super::render_snapshot_to_wav_controlled(
            snapshot(16),
            &output,
            WavRenderOptions::new(WavEncoding::Float32, 8, 0, true).unwrap(),
            |_, _| false,
        );
        assert!(matches!(result, Err(WavRenderError::Cancelled)));
        assert_eq!(fs::read(&output).unwrap(), b"original");
    }

    #[test]
    fn float32_wave_has_fact_chunk_and_exact_frame_count() {
        let directory = TestDirectory::new();
        let output = directory.join("float.wav");
        let report =
            render_snapshot_to_wav(snapshot(7), &output, options(WavEncoding::Float32, 13))
                .expect("render succeeds");
        let bytes = fs::read(&output).expect("wave can be read");

        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u16_at(&bytes, 20), 3);
        assert_eq!(u16_at(&bytes, 22), 2);
        assert_eq!(u32_at(&bytes, 24), 8_000);
        assert_eq!(u16_at(&bytes, 34), 32);
        assert_eq!(&bytes[36..40], b"fact");
        assert_eq!(u32_at(&bytes, 44), report.output_frames as u32);
        assert_eq!(&bytes[48..52], b"data");
        assert_eq!(bytes.len() as u64, FLOAT_HEADER_BYTES + report.data_bytes);
        assert_eq!(report.timeline_frames, 80);
        assert_eq!(report.tail_frames, 13);
        assert_eq!(report.output_frames, 93);
        assert_eq!(report.clipped_samples, 0);
    }

    #[test]
    fn pcm16_wave_is_byte_reproducible() {
        let directory = TestDirectory::new();
        let first = directory.join("first.wav");
        let second = directory.join("second.wav");
        let first_report =
            render_snapshot_to_wav(snapshot(11), &first, options(WavEncoding::Pcm16, 0))
                .expect("first render succeeds");
        let second_report =
            render_snapshot_to_wav(snapshot(11), &second, options(WavEncoding::Pcm16, 0))
                .expect("second render succeeds");
        let first_bytes = fs::read(&first).expect("first wave can be read");
        let second_bytes = fs::read(&second).expect("second wave can be read");

        assert_eq!(first_bytes, second_bytes);
        assert_eq!(first_report.audio_checksum, second_report.audio_checksum);
        assert_eq!(&first_bytes[36..40], b"data");
        assert_eq!(u16_at(&first_bytes, 20), 1);
        assert_eq!(u16_at(&first_bytes, 34), 16);
        assert_eq!(
            first_bytes.len() as u64,
            PCM_HEADER_BYTES + first_report.data_bytes
        );
    }

    #[test]
    fn existing_output_is_preserved_without_overwrite() {
        let directory = TestDirectory::new();
        let output = directory.join("existing.wav");
        fs::write(&output, b"keep me").expect("fixture is written");

        let error = render_snapshot_to_wav(snapshot(8), &output, options(WavEncoding::Float32, 0))
            .expect_err("existing output must be rejected");

        assert!(matches!(error, WavRenderError::OutputExists(path) if path == output));
        assert_eq!(fs::read(&output).expect("fixture remains"), b"keep me");
    }

    #[test]
    fn force_replaces_an_existing_wave_after_success() {
        let directory = TestDirectory::new();
        let output = directory.join("replace.wav");
        fs::write(&output, b"old").expect("fixture is written");
        let options = WavRenderOptions::new(WavEncoding::Pcm16, 8, 0, true).expect("valid options");

        render_snapshot_to_wav(snapshot(8), &output, options).expect("render replaces fixture");

        let bytes = fs::read(&output).expect("wave can be read");
        assert_eq!(&bytes[0..4], b"RIFF");
    }

    #[test]
    fn output_path_must_be_a_wave_in_an_existing_directory() {
        let directory = TestDirectory::new();
        let wrong_extension = directory.join("audio.raw");
        let missing_parent = directory.join("missing/audio.wav");

        assert!(matches!(
            render_snapshot_to_wav(
                snapshot(8),
                &wrong_extension,
                options(WavEncoding::Float32, 0)
            ),
            Err(WavRenderError::WrongExtension(path)) if path == wrong_extension
        ));
        assert!(matches!(
            render_snapshot_to_wav(
                snapshot(8),
                &missing_parent,
                options(WavEncoding::Float32, 0)
            ),
            Err(WavRenderError::MissingParent(path)) if path == directory.join("missing")
        ));
    }

    #[test]
    fn bare_relative_output_uses_the_current_directory() {
        assert!(validate_output_path(Path::new("mix.wav")).is_ok());
    }

    #[test]
    fn classic_wave_limit_is_checked_before_rendering() {
        assert!(matches!(
            WaveSizes::new(u64::from(u32::MAX), WavEncoding::Float32, 48_000, 2),
            Err(WavRenderError::WaveTooLarge)
        ));
    }

    #[test]
    fn encoding_parser_has_documented_names() {
        assert_eq!("float32".parse(), Ok(WavEncoding::Float32));
        assert_eq!("f32".parse(), Ok(WavEncoding::Float32));
        assert_eq!("pcm16".parse(), Ok(WavEncoding::Pcm16));
        assert_eq!("s16".parse(), Ok(WavEncoding::Pcm16));
        assert!("pcm24".parse::<WavEncoding>().is_err());
    }

    #[test]
    fn no_temporary_file_remains_after_success() {
        let directory = TestDirectory::new();
        let output = directory.join("clean.wav");
        render_snapshot_to_wav(snapshot(8), &output, options(WavEncoding::Float32, 0))
            .expect("render succeeds");

        let names = fs::read_dir(&directory.0)
            .expect("directory can be read")
            .map(|entry| {
                entry
                    .expect("entry can be read")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["clean.wav"]);
    }

    #[test]
    fn published_output_reports_its_exact_path() {
        let directory = TestDirectory::new();
        let output = directory.join("path.wav");
        let report = render_snapshot_to_wav(snapshot(8), &output, options(WavEncoding::Float32, 0))
            .expect("render succeeds");
        assert_eq!(report.output, Path::new(&output));
    }
}
