use crate::{
    AudioError, BackendKind, DEFAULT_BLOCK_FRAMES, DEFAULT_SAMPLE_RATE, OutputBackend,
    OutputDescriptor, OutputRequest, PlaybackReport, RealtimeCounters, RealtimeRenderer,
    RenderState, StopToken,
};
use std::env;
use std::io::Write;
use std::mem::{size_of, size_of_val};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) struct PipeWireBackend {
    program: PathBuf,
    descriptor: OutputDescriptor,
}

impl PipeWireBackend {
    pub(crate) fn open(request: OutputRequest) -> Result<Self, AudioError> {
        let program = find_pipewire_player().ok_or_else(|| AudioError::BackendUnavailable {
            backend: BackendKind::PipeWire,
            reason: "neither pw-cat nor pw-play was found in PATH".to_owned(),
        })?;
        Ok(Self {
            program,
            descriptor: OutputDescriptor {
                backend: BackendKind::PipeWire,
                implementation: "pw-cat raw-f32 stream",
                sample_rate: request.sample_rate.unwrap_or(DEFAULT_SAMPLE_RATE),
                block_frames: request.block_frames.unwrap_or(DEFAULT_BLOCK_FRAMES),
            },
        })
    }
}

impl OutputBackend for PipeWireBackend {
    fn descriptor(&self) -> OutputDescriptor {
        self.descriptor
    }

    fn play(
        self: Box<Self>,
        mut renderer: RealtimeRenderer,
        stop: StopToken,
    ) -> Result<PlaybackReport, AudioError> {
        let channels = renderer.output_channels();
        let arguments = player_arguments(self.descriptor, channels);
        let mut child = Command::new(&self.program)
            .args(&arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|source| AudioError::Io {
                action: "cannot start PipeWire player",
                source,
            })?;
        let mut input = child
            .stdin
            .take()
            .ok_or_else(|| AudioError::BackendFailed {
                backend: BackendKind::PipeWire,
                reason: "pw-cat did not expose its standard input".to_owned(),
            })?;

        let counters = Arc::new(RealtimeCounters::default());
        let sample_count = self
            .descriptor
            .block_frames
            .checked_mul(channels)
            .ok_or_else(|| {
                AudioError::InvalidConfiguration(
                    "PipeWire block geometry exceeds addressable memory".to_owned(),
                )
            })?;
        let byte_count = sample_count.checked_mul(size_of::<f32>()).ok_or_else(|| {
            AudioError::InvalidConfiguration(
                "PipeWire encoded block exceeds addressable memory".to_owned(),
            )
        })?;
        let mut interleaved = vec![0.0f32; sample_count];
        let mut encoded = vec![0u8; byte_count];
        let block_deadline = Duration::from_secs_f64(
            self.descriptor.block_frames as f64 / f64::from(self.descriptor.sample_rate),
        );

        loop {
            if stop.is_stop_requested() {
                break;
            }
            let started_at = Instant::now();
            let report = renderer.process_interleaved(&mut interleaved)?;
            counters.record_block(report);
            encode_f32(&interleaved, &mut encoded);
            if let Err(source) = input.write_all(&encoded) {
                drop(input);
                let _ = child.wait();
                return Err(AudioError::Io {
                    action: "PipeWire stream stopped while writing audio",
                    source,
                });
            }
            if started_at.elapsed() > block_deadline {
                counters.record_underrun();
            }
            if report.state == RenderState::Finished {
                break;
            }
        }

        drop(input);
        let status = child.wait().map_err(|source| AudioError::Io {
            action: "cannot wait for PipeWire player",
            source,
        })?;
        if !status.success() {
            return Err(AudioError::BackendFailed {
                backend: BackendKind::PipeWire,
                reason: format!("pw-cat exited with {status}"),
            });
        }
        let captured = renderer.take_completed_capture();

        Ok(PlaybackReport {
            output: self.descriptor,
            counters: counters.snapshot(),
            stopped: stop.is_stop_requested(),
            captured,
        })
    }
}

fn find_pipewire_player() -> Option<PathBuf> {
    find_executable("pw-cat").or_else(|| find_executable("pw-play"))
}

fn find_executable(name: &str) -> Option<PathBuf> {
    let candidate = Path::new(name);
    if candidate.components().count() > 1 {
        return is_executable(candidate).then(|| candidate.to_path_buf());
    }
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn player_arguments(descriptor: OutputDescriptor, channels: usize) -> Vec<String> {
    let mut arguments = vec![
        "--playback".to_owned(),
        "--raw".to_owned(),
        format!("--rate={}", descriptor.sample_rate),
        format!("--channels={channels}"),
        "--format=f32".to_owned(),
        format!("--latency={}", descriptor.block_frames),
        "--media-role=Music".to_owned(),
        r#"--properties={"node.name":"mcore","node.description":"MCORE"}"#.to_owned(),
    ];
    let channel_map = match channels {
        2 => Some("stereo"),
        4 => Some("AUX0,AUX1,AUX2,AUX3"),
        6 => Some("FL,FR,FC,LFE,SL,SR"),
        _ => None,
    };
    if let Some(channel_map) = channel_map {
        arguments.insert(4, format!("--channel-map={channel_map}"));
    }
    arguments.push("-".to_owned());
    arguments
}

fn encode_f32(samples: &[f32], destination: &mut [u8]) {
    debug_assert_eq!(destination.len(), size_of_val(samples));
    for (sample, bytes) in samples
        .iter()
        .zip(destination.chunks_exact_mut(size_of::<f32>()))
    {
        bytes.copy_from_slice(&sample.to_ne_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::{encode_f32, player_arguments};
    use crate::{BackendKind, OutputDescriptor};

    #[test]
    fn pipewire_arguments_fix_raw_stereo_geometry() {
        let arguments = player_arguments(
            OutputDescriptor {
                backend: BackendKind::PipeWire,
                implementation: "test",
                sample_rate: 44_100,
                block_frames: 127,
            },
            2,
        );

        assert!(arguments.iter().any(|value| value == "--raw"));
        assert!(arguments.iter().any(|value| value == "--rate=44100"));
        assert!(arguments.iter().any(|value| value == "--channels=2"));
        assert!(arguments.iter().any(|value| value == "--format=f32"));
        assert!(arguments.iter().any(|value| value == "--latency=127"));
        assert_eq!(arguments.last().map(String::as_str), Some("-"));
    }

    #[test]
    fn pipewire_arguments_expose_foa_channel_geometry() {
        let arguments = player_arguments(
            OutputDescriptor {
                backend: BackendKind::PipeWire,
                implementation: "test",
                sample_rate: 48_000,
                block_frames: 256,
            },
            4,
        );
        assert!(arguments.iter().any(|value| value == "--channels=4"));
        assert!(
            arguments
                .iter()
                .any(|value| value == "--channel-map=AUX0,AUX1,AUX2,AUX3")
        );
    }

    #[test]
    fn encoding_preserves_interleaved_order() {
        let mut bytes = [0u8; 16];
        encode_f32(&[0.25, 0.75, -0.5, 1.0], &mut bytes);

        let samples = bytes
            .chunks_exact(4)
            .map(|chunk| f32::from_ne_bytes(chunk.try_into().expect("four bytes")))
            .collect::<Vec<_>>();
        assert_eq!(samples, vec![0.25, 0.75, -0.5, 1.0]);
    }
}
