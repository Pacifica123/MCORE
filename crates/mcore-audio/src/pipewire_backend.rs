use crate::{
    AudioError, BackendKind, DEFAULT_BLOCK_FRAMES, DEFAULT_SAMPLE_RATE, OutputBackend,
    OutputDescriptor, OutputRequest, PlaybackReport, RealtimeCounters, RealtimeRenderer,
    RenderState, StopToken,
};
use std::env;
use std::io::Write;
use std::mem::size_of;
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
        let arguments = player_arguments(self.descriptor);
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
        let mut left = vec![0.0f32; self.descriptor.block_frames];
        let mut right = vec![0.0f32; self.descriptor.block_frames];
        let mut interleaved = vec![0u8; self.descriptor.block_frames * 2 * size_of::<f32>()];
        let block_deadline = Duration::from_secs_f64(
            self.descriptor.block_frames as f64 / f64::from(self.descriptor.sample_rate),
        );

        loop {
            if stop.is_stop_requested() {
                break;
            }
            let started_at = Instant::now();
            let report = renderer.process_stereo(&mut left, &mut right)?;
            counters.record_block(report);
            interleave_f32(&left, &right, &mut interleaved);
            if let Err(source) = input.write_all(&interleaved) {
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

fn player_arguments(descriptor: OutputDescriptor) -> Vec<String> {
    vec![
        "--playback".to_owned(),
        "--raw".to_owned(),
        format!("--rate={}", descriptor.sample_rate),
        "--channels=2".to_owned(),
        "--channel-map=stereo".to_owned(),
        "--format=f32".to_owned(),
        format!("--latency={}", descriptor.block_frames),
        "--media-role=Music".to_owned(),
        r#"--properties={"node.name":"mcore","node.description":"MCORE"}"#.to_owned(),
        "-".to_owned(),
    ]
}

fn interleave_f32(left: &[f32], right: &[f32], destination: &mut [u8]) {
    debug_assert_eq!(left.len(), right.len());
    debug_assert_eq!(destination.len(), left.len() * 2 * size_of::<f32>());
    for ((left, right), frame) in left
        .iter()
        .zip(right)
        .zip(destination.chunks_exact_mut(2 * size_of::<f32>()))
    {
        let (left_bytes, right_bytes) = frame.split_at_mut(size_of::<f32>());
        left_bytes.copy_from_slice(&left.to_ne_bytes());
        right_bytes.copy_from_slice(&right.to_ne_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::{interleave_f32, player_arguments};
    use crate::{BackendKind, OutputDescriptor};

    #[test]
    fn pipewire_arguments_fix_raw_stereo_geometry() {
        let arguments = player_arguments(OutputDescriptor {
            backend: BackendKind::PipeWire,
            implementation: "test",
            sample_rate: 44_100,
            block_frames: 127,
        });

        assert!(arguments.iter().any(|value| value == "--raw"));
        assert!(arguments.iter().any(|value| value == "--rate=44100"));
        assert!(arguments.iter().any(|value| value == "--channels=2"));
        assert!(arguments.iter().any(|value| value == "--format=f32"));
        assert!(arguments.iter().any(|value| value == "--latency=127"));
        assert_eq!(arguments.last().map(String::as_str), Some("-"));
    }

    #[test]
    fn interleaving_preserves_left_right_order() {
        let mut bytes = [0u8; 16];
        interleave_f32(&[0.25, -0.5], &[0.75, 1.0], &mut bytes);

        let samples = bytes
            .chunks_exact(4)
            .map(|chunk| f32::from_ne_bytes(chunk.try_into().expect("four bytes")))
            .collect::<Vec<_>>();
        assert_eq!(samples, vec![0.25, 0.75, -0.5, 1.0]);
    }
}
