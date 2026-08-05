//! Background compilation and realtime-safe snapshot publication.
//!
//! File access, parsing, scheduling, diagnostics, and snapshot destruction all
//! happen on the worker thread. The audio side only receives a fully prepared
//! immutable snapshot through `mcore-audio`'s fixed-capacity SPSC exchange.

#![forbid(unsafe_code)]

use mcore_assets::{AssetError, load_and_prepare};
use mcore_audio::{
    AppliedReload, PreparedReload, ReloadBoundary, ReloadConfigError, ReloadPublisher,
    ReloadReceiver, StopToken, reload_channel,
};
use mcore_domain::ClockId;
use mcore_plugin::{PluginManifestError, PreparedPluginGraph, load_and_prepare as load_plugins};
use mcore_project::{Diagnostic, LoadedProject, ProjectWatchEvent, ProjectWatcher};
use mcore_scheduler::{
    ExecutionSnapshot, SampleRate, ScheduleError,
    prepare_snapshot_with_assets_plugins_spatial_for_route,
};
use mcore_spatial::{SpatialManifestError, SpatialScene, load as load_spatial};
use std::error::Error;
use std::fmt;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReloadPolicy {
    NextBlock,
    NextBeat(Option<ClockId>),
    NextBar(Option<ClockId>),
    NextCycle(ClockId),
}

impl Default for ReloadPolicy {
    fn default() -> Self {
        Self::NextBar(None)
    }
}

impl FromStr for ReloadPolicy {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        if raw == "block" {
            return Ok(Self::NextBlock);
        }
        if raw == "beat" {
            return Ok(Self::NextBeat(None));
        }
        if raw == "bar" {
            return Ok(Self::NextBar(None));
        }
        if let Some(clock) = raw.strip_prefix("beat:") {
            return parse_clock(clock).map(|clock| Self::NextBeat(Some(clock)));
        }
        if let Some(clock) = raw.strip_prefix("bar:") {
            return parse_clock(clock).map(|clock| Self::NextBar(Some(clock)));
        }
        if let Some(clock) = raw.strip_prefix("cycle:") {
            return parse_clock(clock).map(Self::NextCycle);
        }
        Err(format!(
            "unknown reload boundary {raw:?}; expected block, beat[:CLOCK], bar[:CLOCK], or cycle:CLOCK"
        ))
    }
}

impl fmt::Display for ReloadPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NextBlock => write!(formatter, "block"),
            Self::NextBeat(None) => write!(formatter, "beat"),
            Self::NextBeat(Some(clock)) => write!(formatter, "beat:{clock}"),
            Self::NextBar(None) => write!(formatter, "bar"),
            Self::NextBar(Some(clock)) => write!(formatter, "bar:{clock}"),
            Self::NextCycle(clock) => write!(formatter, "cycle:{clock}"),
        }
    }
}

impl ReloadPolicy {
    fn resolve(&self, project: &LoadedProject) -> Result<ReloadBoundary, LiveStartError> {
        let document = project.document();
        let default_clock = || {
            document
                .clocks
                .iter()
                .find(|clock| clock.relation().is_none())
                .or_else(|| document.clocks.first())
                .map(|clock| clock.id().clone())
                .ok_or(LiveStartError::NoClockForBoundary)
        };
        let boundary = match self {
            Self::NextBlock => ReloadBoundary::NextBlock,
            Self::NextBeat(clock) => {
                ReloadBoundary::NextBeat(clock.clone().map_or_else(default_clock, Ok)?)
            }
            Self::NextBar(clock) => {
                ReloadBoundary::NextBar(clock.clone().map_or_else(default_clock, Ok)?)
            }
            Self::NextCycle(clock) => ReloadBoundary::NextCycle(clock.clone()),
        };
        if let Some(clock) = boundary.clock() {
            if !document.clocks.iter().any(|item| item.id() == clock) {
                return Err(LiveStartError::MissingBoundaryClock(clock.clone()));
            }
        }
        Ok(boundary)
    }
}

fn parse_clock(raw: &str) -> Result<ClockId, String> {
    if raw.is_empty() {
        return Err("reload boundary clock must not be empty".to_owned());
    }
    let normalized = if raw.starts_with("clock:") {
        raw.to_owned()
    } else {
        format!("clock:{raw}")
    };
    ClockId::parse(normalized).map_err(|error| format!("invalid reload boundary clock: {error}"))
}

#[derive(Clone, Debug)]
pub enum LiveEvent {
    Compiled {
        generation: u64,
        note_count: usize,
    },
    Prepared {
        generation: u64,
        note_count: usize,
        boundary: ReloadBoundary,
    },
    Applied {
        generation: u64,
        frame: i64,
        boundary_fallback: bool,
    },
    Superseded {
        generation: u64,
    },
    SourceRejected {
        diagnostics: Vec<Diagnostic>,
    },
    ScheduleRejected {
        reason: String,
    },
    Stopped,
}

pub struct LiveSession {
    initial_project: LoadedProject,
    initial_snapshot: Arc<ExecutionSnapshot>,
    boundary: ReloadBoundary,
    reload_receiver: Option<ReloadReceiver>,
    events: Option<Receiver<LiveEvent>>,
    worker: Option<JoinHandle<()>>,
    stop: StopToken,
}

impl LiveSession {
    pub fn start(
        root: impl AsRef<Path>,
        sample_rate: SampleRate,
        block_frames: usize,
        route: Option<String>,
        policy: ReloadPolicy,
        poll_interval: Duration,
        stop: StopToken,
    ) -> Result<Self, LiveStartError> {
        if poll_interval.is_zero() {
            return Err(LiveStartError::ZeroPollInterval);
        }
        let watcher = ProjectWatcher::new(root).map_err(LiveStartError::Project)?;
        let initial_project = watcher.last_good().clone();
        let boundary = policy.resolve(&initial_project)?;
        let initial_assets = load_and_prepare(
            initial_project.root(),
            initial_project.document(),
            sample_rate.get(),
        )
        .map_err(LiveStartError::Assets)?;
        let initial_plugins =
            load_plugins(initial_project.root()).map_err(LiveStartError::Plugins)?;
        let initial_spatial =
            load_spatial(initial_project.root()).map_err(LiveStartError::Spatial)?;
        let initial_snapshot = Arc::new(
            prepare_snapshot_with_assets_plugins_spatial_for_route(
                initial_project.document(),
                sample_rate,
                block_frames,
                initial_assets,
                initial_plugins.clone(),
                initial_spatial.clone(),
                route.as_deref(),
            )
            .map_err(LiveStartError::Schedule)?,
        );
        validate_reload_snapshot(Arc::clone(&initial_snapshot), boundary.clone())?;

        let (publisher, reload_receiver) = reload_channel();
        let (event_sender, events) = mpsc::channel();
        let worker_stop = stop.clone();
        let worker_boundary = boundary.clone();
        let worker = thread::Builder::new()
            .name("mcore-live-compiler".to_owned())
            .spawn(move || {
                let context = WorkerContext {
                    sample_rate,
                    block_frames,
                    route,
                    plugin_graph: initial_plugins,
                    spatial_scene: initial_spatial,
                    boundary: worker_boundary,
                    poll_interval,
                    stop: worker_stop,
                    events: event_sender,
                };
                run_worker(watcher, publisher, context);
            })
            .map_err(LiveStartError::Worker)?;

        Ok(Self {
            initial_project,
            initial_snapshot,
            boundary,
            reload_receiver: Some(reload_receiver),
            events: Some(events),
            worker: Some(worker),
            stop,
        })
    }

    pub const fn initial_project(&self) -> &LoadedProject {
        &self.initial_project
    }

    pub fn initial_snapshot(&self) -> &Arc<ExecutionSnapshot> {
        &self.initial_snapshot
    }

    pub const fn boundary(&self) -> &ReloadBoundary {
        &self.boundary
    }

    pub fn take_reload_receiver(&mut self) -> ReloadReceiver {
        self.reload_receiver
            .take()
            .expect("reload receiver can only be taken once")
    }

    pub fn take_events(&mut self) -> Receiver<LiveEvent> {
        self.events
            .take()
            .expect("live events can only be taken once")
    }

    pub fn finish(mut self) -> Result<(), LiveJoinError> {
        self.stop.request_stop();
        self.join_worker()
    }

    fn join_worker(&mut self) -> Result<(), LiveJoinError> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        worker.thread().unpark();
        worker.join().map_err(|_| LiveJoinError)
    }
}

impl Drop for LiveSession {
    fn drop(&mut self) {
        self.stop.request_stop();
        let _ = self.join_worker();
    }
}

struct QueuedReload {
    prepared: PreparedReload,
    note_count: usize,
}

struct WorkerContext {
    sample_rate: SampleRate,
    block_frames: usize,
    route: Option<String>,
    plugin_graph: PreparedPluginGraph,
    spatial_scene: SpatialScene,
    boundary: ReloadBoundary,
    poll_interval: Duration,
    stop: StopToken,
    events: Sender<LiveEvent>,
}

fn run_worker(mut watcher: ProjectWatcher, mut publisher: ReloadPublisher, context: WorkerContext) {
    let WorkerContext {
        sample_rate,
        block_frames,
        route,
        plugin_graph,
        spatial_scene,
        boundary,
        poll_interval,
        stop,
        events,
    } = context;
    let mut generation = 0u64;
    let mut queued: Option<QueuedReload> = None;

    while !stop.is_stop_requested() {
        drain_applied(&mut publisher, &events);
        publish_queued(&mut publisher, &mut queued, &events);

        match watcher.poll() {
            ProjectWatchEvent::Unchanged => {}
            ProjectWatchEvent::Rejected { diagnostics } => {
                let _ = events.send(LiveEvent::SourceRejected { diagnostics });
            }
            ProjectWatchEvent::Reloaded => {
                let snapshot = load_and_prepare(
                    watcher.last_good().root(),
                    watcher.last_good().document(),
                    sample_rate.get(),
                )
                .map_err(|error| error.to_string())
                .and_then(|assets| {
                    load_plugins(watcher.last_good().root())
                        .map_err(|error| error.to_string())
                        .and_then(|plugins| {
                            if plugins != plugin_graph {
                                return Err(
                                    "plugin graph changed; restart live playback to rebuild isolated hosts"
                                        .to_owned(),
                                );
                            }
                            load_spatial(watcher.last_good().root())
                                .map_err(|error| error.to_string())
                                .and_then(|spatial| {
                                    if spatial != spatial_scene {
                                        return Err(
                                            "spatial scene changed; restart live playback to rebuild output geometry"
                                                .to_owned(),
                                        );
                                    }
                                    prepare_snapshot_with_assets_plugins_spatial_for_route(
                                        watcher.last_good().document(),
                                        sample_rate,
                                        block_frames,
                                        assets,
                                        plugins,
                                        spatial,
                                        route.as_deref(),
                                    )
                                    .map_err(|error| error.to_string())
                                })
                        })
                });
                match snapshot {
                    Ok(snapshot) => {
                        generation = generation.saturating_add(1).max(1);
                        match PreparedReload::new(generation, Arc::new(snapshot), boundary.clone())
                        {
                            Ok(prepared) => {
                                let note_count = prepared.snapshot().notes().len();
                                let _ = events.send(LiveEvent::Compiled {
                                    generation,
                                    note_count,
                                });
                                if let Some(superseded) = queued.replace(QueuedReload {
                                    note_count,
                                    prepared,
                                }) {
                                    let _ = events.send(LiveEvent::Superseded {
                                        generation: superseded.prepared.generation(),
                                    });
                                }
                                publish_queued(&mut publisher, &mut queued, &events);
                            }
                            Err(error) => {
                                let _ = events.send(LiveEvent::ScheduleRejected {
                                    reason: error.to_string(),
                                });
                            }
                        }
                    }
                    Err(error) => {
                        let _ = events.send(LiveEvent::ScheduleRejected {
                            reason: error.to_string(),
                        });
                    }
                }
            }
        }

        thread::park_timeout(poll_interval);
    }

    drain_applied(&mut publisher, &events);
    let _ = events.send(LiveEvent::Stopped);
}

fn publish_queued(
    publisher: &mut ReloadPublisher,
    queued: &mut Option<QueuedReload>,
    events: &Sender<LiveEvent>,
) {
    if publisher.has_in_flight_reload() {
        return;
    }
    let Some(candidate) = queued.take() else {
        return;
    };
    let generation = candidate.prepared.generation();
    let boundary = candidate.prepared.boundary().clone();
    let note_count = candidate.note_count;
    match publisher.try_publish(candidate.prepared) {
        Ok(()) => {
            let _ = events.send(LiveEvent::Prepared {
                generation,
                note_count,
                boundary,
            });
        }
        Err(prepared) => {
            *queued = Some(QueuedReload {
                prepared,
                note_count,
            });
        }
    }
}

fn drain_applied(publisher: &mut ReloadPublisher, events: &Sender<LiveEvent>) {
    while let Some(applied) = publisher.poll_applied() {
        send_applied_event(&applied, events);
        drop(applied);
    }
}

fn send_applied_event(applied: &AppliedReload, events: &Sender<LiveEvent>) {
    let _ = events.send(LiveEvent::Applied {
        generation: applied.generation(),
        frame: applied.frame(),
        boundary_fallback: applied.used_boundary_fallback(),
    });
}

fn validate_reload_snapshot(
    snapshot: Arc<ExecutionSnapshot>,
    boundary: ReloadBoundary,
) -> Result<(), LiveStartError> {
    PreparedReload::new(1, snapshot, boundary)
        .map(|_| ())
        .map_err(LiveStartError::Reload)
}

#[derive(Debug)]
pub enum LiveStartError {
    ZeroPollInterval,
    Project(Vec<Diagnostic>),
    Assets(AssetError),
    Plugins(PluginManifestError),
    Spatial(SpatialManifestError),
    Schedule(ScheduleError),
    Reload(ReloadConfigError),
    NoClockForBoundary,
    MissingBoundaryClock(ClockId),
    Worker(std::io::Error),
}

impl fmt::Display for LiveStartError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroPollInterval => write!(formatter, "live poll interval must be positive"),
            Self::Project(diagnostics) => {
                write!(
                    formatter,
                    "initial project has {} diagnostic(s)",
                    diagnostics.len()
                )
            }
            Self::Assets(error) => write!(formatter, "initial audio assets rejected: {error}"),
            Self::Plugins(error) => write!(formatter, "initial plugin graph rejected: {error}"),
            Self::Spatial(error) => write!(formatter, "initial spatial scene rejected: {error}"),
            Self::Schedule(error) => write!(formatter, "initial schedule rejected: {error}"),
            Self::Reload(error) => write!(formatter, "invalid live reload configuration: {error}"),
            Self::NoClockForBoundary => {
                write!(
                    formatter,
                    "reload boundary needs a clock, but the project has none"
                )
            }
            Self::MissingBoundaryClock(clock) => {
                write!(formatter, "project has no reload boundary clock {clock}")
            }
            Self::Worker(error) => write!(formatter, "cannot start live compiler thread: {error}"),
        }
    }
}

impl Error for LiveStartError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Assets(error) => Some(error),
            Self::Plugins(error) => Some(error),
            Self::Spatial(error) => Some(error),
            Self::Schedule(error) => Some(error),
            Self::Reload(error) => Some(error),
            Self::Worker(error) => Some(error),
            Self::ZeroPollInterval
            | Self::Project(_)
            | Self::NoClockForBoundary
            | Self::MissingBoundaryClock(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LiveJoinError;

impl fmt::Display for LiveJoinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "live compiler thread panicked")
    }
}

impl Error for LiveJoinError {}

#[cfg(test)]
mod tests {
    use super::{LiveEvent, LiveSession, ReloadPolicy};
    use mcore_audio::{PlaybackMode, RealtimeRenderer, StopToken};
    use mcore_engine::SineEngine;
    use mcore_scheduler::SampleRate;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::Receiver;
    use std::time::{Duration, Instant};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempProject {
        root: PathBuf,
    }

    impl TempProject {
        fn new() -> Self {
            let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let root =
                std::env::temp_dir().join(format!("mcore-live-{}-{unique}", std::process::id()));
            fs::create_dir_all(root.join("score")).expect("create fixture");
            fs::write(
                root.join("mcore.toml"),
                r#"format = "mcore-project"
format_version = 0
project_id = "project:live-test"
title = "Live Test"
entry = "score/main.mcore"
deterministic_seed = 42
"#,
            )
            .expect("write manifest");
            fs::write(root.join("score/main.mcore"), score(2)).expect("write score");
            Self { root }
        }

        fn root(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn score(repeat: u32) -> String {
        format!(
            r#"tuning edo12 = edo(12, period: 2/1, reference: 440 Hz)
clock main = tempo(60 bpm) * meter(4/4)
instrument sine = builtin.sine()
track lead(clock: main, tuning: edo12, instrument: sine) -> master {{
    play note(0, duration: 1).repeat({repeat})
}}
"#
        )
    }

    fn receive_until(
        events: &Receiver<LiveEvent>,
        predicate: impl Fn(&LiveEvent) -> bool,
    ) -> LiveEvent {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let event = events
                .recv_timeout(remaining)
                .expect("expected live event before timeout");
            if predicate(&event) {
                return event;
            }
        }
    }

    #[test]
    fn policy_parser_supports_all_documented_boundaries() {
        assert_eq!("block".parse(), Ok(ReloadPolicy::NextBlock));
        assert_eq!("beat".parse(), Ok(ReloadPolicy::NextBeat(None)));
        assert_eq!("bar".parse(), Ok(ReloadPolicy::NextBar(None)));
        assert_eq!(
            "cycle:poly".parse(),
            Ok(ReloadPolicy::NextCycle(
                mcore_domain::ClockId::parse("clock:poly").expect("valid clock id")
            ))
        );
        assert!("cycle".parse::<ReloadPolicy>().is_err());
    }

    #[test]
    fn invalid_edit_keeps_audio_alive_and_repaired_edit_is_applied() {
        let fixture = TempProject::new();
        let stop = StopToken::new();
        let mut session = LiveSession::start(
            fixture.root(),
            SampleRate::new(1_000).expect("sample rate"),
            64,
            None,
            ReloadPolicy::NextBlock,
            Duration::from_millis(5),
            stop.clone(),
        )
        .expect("live session");
        let initial = Arc::clone(session.initial_snapshot());
        let receiver = session.take_reload_receiver();
        let events = session.take_events();
        let engine = SineEngine::new(initial, 8).expect("engine");
        let mut renderer =
            RealtimeRenderer::with_reload(engine, PlaybackMode::Loop, receiver).expect("renderer");

        fs::write(fixture.root().join("score/main.mcore"), "track broken {")
            .expect("write invalid edit");
        receive_until(&events, |event| {
            matches!(event, LiveEvent::SourceRejected { .. })
        });

        let mut left = [0.0; 64];
        let mut right = [0.0; 64];
        let report = renderer
            .process_stereo(&mut left, &mut right)
            .expect("last good audio remains valid");
        assert_eq!(report.applied_reloads, 0);
        assert!(left.iter().any(|sample| *sample != 0.0));

        fs::write(fixture.root().join("score/main.mcore"), score(3)).expect("write repaired edit");
        receive_until(&events, |event| matches!(event, LiveEvent::Prepared { .. }));
        let report = renderer
            .process_stereo(&mut left, &mut right)
            .expect("repaired snapshot renders");
        assert_eq!(report.applied_reloads, 1);
        receive_until(&events, |event| matches!(event, LiveEvent::Applied { .. }));

        stop.request_stop();
        session.finish().expect("worker stops");
    }

    #[test]
    fn rapid_valid_edits_keep_only_the_latest_waiting_generation() {
        let fixture = TempProject::new();
        let stop = StopToken::new();
        let mut session = LiveSession::start(
            fixture.root(),
            SampleRate::new(1_000).expect("sample rate"),
            64,
            None,
            ReloadPolicy::NextBlock,
            Duration::from_millis(5),
            stop.clone(),
        )
        .expect("live session");
        let initial = Arc::clone(session.initial_snapshot());
        let receiver = session.take_reload_receiver();
        let events = session.take_events();
        let engine = SineEngine::new(initial, 8).expect("engine");
        let mut renderer =
            RealtimeRenderer::with_reload(engine, PlaybackMode::Loop, receiver).expect("renderer");

        fs::write(fixture.root().join("score/main.mcore"), score(3)).expect("write generation one");
        receive_until(&events, |event| {
            matches!(
                event,
                LiveEvent::Compiled {
                    generation: 1,
                    note_count: 3
                }
            )
        });
        receive_until(&events, |event| {
            matches!(event, LiveEvent::Prepared { generation: 1, .. })
        });

        fs::write(fixture.root().join("score/main.mcore"), score(4)).expect("write generation two");
        receive_until(&events, |event| {
            matches!(
                event,
                LiveEvent::Compiled {
                    generation: 2,
                    note_count: 4
                }
            )
        });
        fs::write(fixture.root().join("score/main.mcore"), score(5))
            .expect("write generation three");
        receive_until(&events, |event| {
            matches!(
                event,
                LiveEvent::Compiled {
                    generation: 3,
                    note_count: 5
                }
            )
        });
        receive_until(&events, |event| {
            matches!(event, LiveEvent::Superseded { generation: 2 })
        });

        let mut left = [0.0; 64];
        let mut right = [0.0; 64];
        let first = renderer
            .process_stereo(&mut left, &mut right)
            .expect("first generation renders");
        assert_eq!(first.last_reload_generation, 1);
        receive_until(&events, |event| {
            matches!(event, LiveEvent::Applied { generation: 1, .. })
        });
        receive_until(&events, |event| {
            matches!(
                event,
                LiveEvent::Prepared {
                    generation: 3,
                    note_count: 5,
                    ..
                }
            )
        });

        let latest = renderer
            .process_stereo(&mut left, &mut right)
            .expect("latest generation renders");
        assert_eq!(latest.last_reload_generation, 3);
        receive_until(&events, |event| {
            matches!(event, LiveEvent::Applied { generation: 3, .. })
        });

        stop.request_stop();
        session.finish().expect("worker stops");
    }
}
