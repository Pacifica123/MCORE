use crate::{
    AudioError, BackendKind, OutputBackend, OutputDescriptor, OutputRequest, PlaybackReport,
    RealtimeCounters, RealtimeRenderer, RenderState, StopToken,
};
use jack::{
    AudioOut, Client, ClientOptions, Control, NotificationHandler, Port, PortFlags, ProcessHandler,
    ProcessScope,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const CALLBACK_STALL_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) struct JackBackend {
    client: Client,
    left: Port<AudioOut>,
    right: Port<AudioOut>,
    left_name: String,
    right_name: String,
    playback_ports: Vec<String>,
    descriptor: OutputDescriptor,
}

impl JackBackend {
    pub(crate) fn open(request: OutputRequest) -> Result<Self, AudioError> {
        let (client, _) =
            Client::new("mcore", ClientOptions::NO_START_SERVER).map_err(|error| {
                AudioError::BackendUnavailable {
                    backend: BackendKind::Jack,
                    reason: error.to_string(),
                }
            })?;
        let sample_rate = client.sample_rate();
        let block_frames =
            usize::try_from(client.buffer_size()).map_err(|_| AudioError::BackendFailed {
                backend: BackendKind::Jack,
                reason: "server block size does not fit this platform".to_owned(),
            })?;
        if let Some(requested) = request.sample_rate {
            if requested != sample_rate {
                return Err(AudioError::GeometryMismatch {
                    backend: BackendKind::Jack,
                    parameter: "sample rate",
                    requested: u64::from(requested),
                    actual: u64::from(sample_rate),
                });
            }
        }
        if let Some(requested) = request.block_frames {
            if requested != block_frames {
                return Err(AudioError::GeometryMismatch {
                    backend: BackendKind::Jack,
                    parameter: "block size",
                    requested: requested as u64,
                    actual: block_frames as u64,
                });
            }
        }

        let left = client
            .register_port("out_left", AudioOut::default())
            .map_err(|error| AudioError::BackendFailed {
                backend: BackendKind::Jack,
                reason: format!("cannot register left output: {error}"),
            })?;
        let right = client
            .register_port("out_right", AudioOut::default())
            .map_err(|error| AudioError::BackendFailed {
                backend: BackendKind::Jack,
                reason: format!("cannot register right output: {error}"),
            })?;
        let left_name = left.name().map_err(|error| AudioError::BackendFailed {
            backend: BackendKind::Jack,
            reason: format!("cannot read left port name: {error}"),
        })?;
        let right_name = right.name().map_err(|error| AudioError::BackendFailed {
            backend: BackendKind::Jack,
            reason: format!("cannot read right port name: {error}"),
        })?;
        let playback_ports = client.ports(
            None,
            Some("audio"),
            PortFlags::IS_PHYSICAL | PortFlags::IS_INPUT,
        );
        if playback_ports.is_empty() {
            return Err(AudioError::BackendUnavailable {
                backend: BackendKind::Jack,
                reason: "server exposes no physical audio playback ports".to_owned(),
            });
        }

        Ok(Self {
            client,
            left,
            right,
            left_name,
            right_name,
            playback_ports,
            descriptor: OutputDescriptor {
                backend: BackendKind::Jack,
                implementation: "JACK realtime callback",
                sample_rate,
                block_frames,
            },
        })
    }
}

impl OutputBackend for JackBackend {
    fn descriptor(&self) -> OutputDescriptor {
        self.descriptor
    }

    fn play(
        self: Box<Self>,
        renderer: RealtimeRenderer,
        stop: StopToken,
    ) -> Result<PlaybackReport, AudioError> {
        if renderer.output_channels() != 2 {
            return Err(AudioError::UnsupportedOutputChannels {
                backend: BackendKind::Jack,
                channels: renderer.output_channels(),
            });
        }
        let counters = Arc::new(RealtimeCounters::default());
        let finished = Arc::new(AtomicBool::new(false));
        let geometry_changed = Arc::new(AtomicBool::new(false));
        let process = JackProcess {
            renderer,
            left: self.left,
            right: self.right,
            stop: stop.clone(),
            counters: Arc::clone(&counters),
            finished: Arc::clone(&finished),
            expected_block_frames: self.descriptor.block_frames,
            geometry_changed: Arc::clone(&geometry_changed),
        };
        let notifications = JackNotifications {
            expected_sample_rate: self.descriptor.sample_rate,
            stop: stop.clone(),
            counters: Arc::clone(&counters),
            geometry_changed: Arc::clone(&geometry_changed),
        };
        let active = self
            .client
            .activate_async(notifications, process)
            .map_err(|error| AudioError::BackendFailed {
                backend: BackendKind::Jack,
                reason: format!("cannot activate realtime client: {error}"),
            })?;

        if let Err(error) = connect_playback_ports(
            active.as_client(),
            &self.left_name,
            &self.right_name,
            &self.playback_ports,
        ) {
            let _ = active.deactivate();
            return Err(error);
        }

        let mut last_block_count = 0u64;
        let mut last_progress = Instant::now();
        let mut stalled = false;
        while !finished.load(Ordering::Acquire) && !geometry_changed.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(2));
            let block_count = counters.block_count();
            if block_count != last_block_count {
                last_block_count = block_count;
                last_progress = Instant::now();
            } else if last_progress.elapsed() >= CALLBACK_STALL_TIMEOUT {
                stop.request_stop();
                stalled = true;
                break;
            }
        }

        let (_, _, mut process) =
            active
                .deactivate()
                .map_err(|error| AudioError::BackendFailed {
                    backend: BackendKind::Jack,
                    reason: format!("cannot deactivate realtime client: {error}"),
                })?;
        let snapshot = counters.snapshot();
        if geometry_changed.load(Ordering::Acquire) {
            return Err(AudioError::BackendFailed {
                backend: BackendKind::Jack,
                reason: "server sample rate or block size changed during playback".to_owned(),
            });
        }
        if stalled {
            return Err(AudioError::BackendFailed {
                backend: BackendKind::Jack,
                reason: "realtime callback made no progress for two seconds".to_owned(),
            });
        }
        if snapshot.process_errors > 0 {
            return Err(AudioError::BackendFailed {
                backend: BackendKind::Jack,
                reason: "DSP callback rejected an audio block".to_owned(),
            });
        }
        let captured = process.renderer.take_completed_capture();

        Ok(PlaybackReport {
            output: self.descriptor,
            counters: snapshot,
            stopped: stop.is_stop_requested(),
            captured,
        })
    }
}

fn connect_playback_ports(
    client: &Client,
    left_name: &str,
    right_name: &str,
    destinations: &[String],
) -> Result<(), AudioError> {
    let left_destination = &destinations[0];
    let right_destination = destinations.get(1).unwrap_or(left_destination);
    client
        .connect_ports_by_name(left_name, left_destination)
        .map_err(|error| AudioError::BackendFailed {
            backend: BackendKind::Jack,
            reason: format!("cannot connect left output to {left_destination}: {error}"),
        })?;
    client
        .connect_ports_by_name(right_name, right_destination)
        .map_err(|error| AudioError::BackendFailed {
            backend: BackendKind::Jack,
            reason: format!("cannot connect right output to {right_destination}: {error}"),
        })?;
    Ok(())
}

struct JackProcess {
    renderer: RealtimeRenderer,
    left: Port<AudioOut>,
    right: Port<AudioOut>,
    stop: StopToken,
    counters: Arc<RealtimeCounters>,
    finished: Arc<AtomicBool>,
    expected_block_frames: usize,
    geometry_changed: Arc<AtomicBool>,
}

impl ProcessHandler for JackProcess {
    fn process(&mut self, _: &Client, process_scope: &ProcessScope) -> Control {
        let Self {
            renderer,
            left,
            right,
            stop,
            counters,
            finished,
            expected_block_frames: _,
            geometry_changed: _,
        } = self;
        let left = left.as_mut_slice(process_scope);
        let right = right.as_mut_slice(process_scope);

        if stop.is_stop_requested() {
            left.fill(0.0);
            right.fill(0.0);
            finished.store(true, Ordering::Release);
            return Control::Continue;
        }

        match renderer.process_stereo(left, right) {
            Ok(report) => {
                counters.record_block(report);
                if report.state == RenderState::Finished {
                    finished.store(true, Ordering::Release);
                }
            }
            Err(_) => {
                left.fill(0.0);
                right.fill(0.0);
                counters.record_process_error();
                finished.store(true, Ordering::Release);
            }
        }
        Control::Continue
    }

    fn buffer_size(&mut self, _: &Client, block_frames: u32) -> Control {
        let actual = usize::try_from(block_frames).unwrap_or(usize::MAX);
        if actual != self.expected_block_frames {
            self.geometry_changed.store(true, Ordering::Release);
            self.stop.request_stop();
        }
        Control::Continue
    }
}

struct JackNotifications {
    expected_sample_rate: u32,
    stop: StopToken,
    counters: Arc<RealtimeCounters>,
    geometry_changed: Arc<AtomicBool>,
}

impl NotificationHandler for JackNotifications {
    fn sample_rate(&mut self, _: &Client, sample_rate: u32) -> Control {
        if sample_rate != self.expected_sample_rate {
            self.geometry_changed.store(true, Ordering::Release);
            self.stop.request_stop();
        }
        Control::Continue
    }

    fn xrun(&mut self, _: &Client) -> Control {
        self.counters.record_underrun();
        Control::Continue
    }
}
