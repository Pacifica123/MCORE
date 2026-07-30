use mcore_domain::ClockId;
use mcore_engine::{SineEngine, SnapshotSwapError};
use mcore_scheduler::{ClockBoundaryUnit, ExecutionSnapshot};
use rtrb::{Consumer, PopError, Producer, PushError, RingBuffer};
use std::error::Error;
use std::fmt;
use std::sync::Arc;

const EXCHANGE_CAPACITY: usize = 1;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReloadBoundary {
    NextBlock,
    NextBeat(ClockId),
    NextBar(ClockId),
    NextCycle(ClockId),
}

impl ReloadBoundary {
    pub fn clock(&self) -> Option<&ClockId> {
        match self {
            Self::NextBlock => None,
            Self::NextBeat(clock) | Self::NextBar(clock) | Self::NextCycle(clock) => Some(clock),
        }
    }

    fn resolve(&self, snapshot: &ExecutionSnapshot, current_frame: i64) -> Option<i64> {
        let (clock, unit) = match self {
            Self::NextBlock => return Some(current_frame),
            Self::NextBeat(clock) => (clock, ClockBoundaryUnit::Beat),
            Self::NextBar(clock) => (clock, ClockBoundaryUnit::Bar),
            Self::NextCycle(clock) => (clock, ClockBoundaryUnit::Cycle),
        };
        if !snapshot.has_clock(clock) {
            return None;
        }
        snapshot
            .next_clock_boundary(clock, unit, current_frame)
            .ok()
    }
}

impl fmt::Display for ReloadBoundary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NextBlock => write!(formatter, "next block"),
            Self::NextBeat(clock) => write!(formatter, "next beat of {clock}"),
            Self::NextBar(clock) => write!(formatter, "next bar of {clock}"),
            Self::NextCycle(clock) => write!(formatter, "next cycle of {clock}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct PreparedReload {
    generation: u64,
    snapshot: Arc<ExecutionSnapshot>,
    boundary: ReloadBoundary,
}

impl PreparedReload {
    pub fn new(
        generation: u64,
        snapshot: Arc<ExecutionSnapshot>,
        boundary: ReloadBoundary,
    ) -> Result<Self, ReloadConfigError> {
        if generation == 0 {
            return Err(ReloadConfigError::ZeroGeneration);
        }
        match snapshot.end_frame() {
            None => return Err(ReloadConfigError::EmptySnapshot),
            Some(end_frame) if end_frame <= 0 => {
                return Err(ReloadConfigError::EndsBeforeTransportEpoch);
            }
            Some(_) => {}
        }
        if let Some(clock) = boundary.clock() {
            if !snapshot.has_clock(clock) {
                return Err(ReloadConfigError::MissingClock(clock.clone()));
            }
        }
        Ok(Self {
            generation,
            snapshot,
            boundary,
        })
    }

    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub fn snapshot(&self) -> &Arc<ExecutionSnapshot> {
        &self.snapshot
    }

    pub const fn boundary(&self) -> &ReloadBoundary {
        &self.boundary
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReloadConfigError {
    ZeroGeneration,
    EmptySnapshot,
    EndsBeforeTransportEpoch,
    MissingClock(ClockId),
}

impl fmt::Display for ReloadConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroGeneration => write!(formatter, "reload generation must be positive"),
            Self::EmptySnapshot => write!(formatter, "cannot publish an empty execution snapshot"),
            Self::EndsBeforeTransportEpoch => {
                write!(formatter, "reload snapshot ends before frame zero")
            }
            Self::MissingClock(clock) => {
                write!(formatter, "reload boundary refers to missing clock {clock}")
            }
        }
    }
}

impl Error for ReloadConfigError {}

#[derive(Clone, Debug)]
pub struct AppliedReload {
    generation: u64,
    frame: i64,
    boundary_fallback: bool,
    retired_snapshot: Arc<ExecutionSnapshot>,
}

impl AppliedReload {
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub const fn frame(&self) -> i64 {
        self.frame
    }

    pub const fn used_boundary_fallback(&self) -> bool {
        self.boundary_fallback
    }

    pub fn retired_snapshot(&self) -> &Arc<ExecutionSnapshot> {
        &self.retired_snapshot
    }
}

pub struct ReloadPublisher {
    ready: Producer<PreparedReload>,
    applied: Consumer<AppliedReload>,
    in_flight: bool,
}

impl ReloadPublisher {
    pub fn try_publish(&mut self, reload: PreparedReload) -> Result<(), PreparedReload> {
        if self.in_flight {
            return Err(reload);
        }
        match self.ready.push(reload) {
            Ok(()) => {
                self.in_flight = true;
                Ok(())
            }
            Err(PushError::Full(reload)) => Err(reload),
        }
    }

    pub fn poll_applied(&mut self) -> Option<AppliedReload> {
        match self.applied.pop() {
            Ok(applied) => {
                self.in_flight = false;
                Some(applied)
            }
            Err(PopError::Empty) => None,
        }
    }

    pub const fn has_in_flight_reload(&self) -> bool {
        self.in_flight
    }
}

pub struct ReloadReceiver {
    ready: Consumer<PreparedReload>,
    applied: Producer<AppliedReload>,
    pending: Option<PendingReload>,
    retained_receipt: Option<AppliedReload>,
}

struct PendingReload {
    reload: PreparedReload,
    apply_frame: i64,
    boundary_fallback: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct ReloadBlockState {
    pub(crate) applied: u64,
    pub(crate) boundary_fallbacks: u64,
    pub(crate) last_generation: u64,
    pub(crate) last_frame: i64,
}

pub fn reload_channel() -> (ReloadPublisher, ReloadReceiver) {
    let (ready_producer, ready_consumer) = RingBuffer::new(EXCHANGE_CAPACITY);
    let (applied_producer, applied_consumer) = RingBuffer::new(EXCHANGE_CAPACITY);
    (
        ReloadPublisher {
            ready: ready_producer,
            applied: applied_consumer,
            in_flight: false,
        },
        ReloadReceiver {
            ready: ready_consumer,
            applied: applied_producer,
            pending: None,
            retained_receipt: None,
        },
    )
}

impl ReloadReceiver {
    pub(crate) fn begin_block(&mut self, engine: &SineEngine) {
        self.flush_retained_receipt();
        if self.pending.is_some() {
            return;
        }
        let Ok(reload) = self.ready.pop() else {
            return;
        };
        let current_frame = engine.frame();
        let (apply_frame, boundary_fallback) =
            match reload.boundary.resolve(engine.snapshot(), current_frame) {
                Some(frame) => (frame, false),
                None => (current_frame, true),
            };
        self.pending = Some(PendingReload {
            reload,
            apply_frame,
            boundary_fallback,
        });
    }

    pub(crate) fn frames_until_apply(&self, current_frame: i64) -> Option<usize> {
        let pending = self.pending.as_ref()?;
        if pending.apply_frame <= current_frame {
            return Some(0);
        }
        usize::try_from(pending.apply_frame - current_frame).ok()
    }

    pub(crate) fn apply_if_due(
        &mut self,
        engine: &mut SineEngine,
    ) -> Result<ReloadBlockState, SnapshotSwapError> {
        let Some(pending) = self.pending.as_ref() else {
            return Ok(ReloadBlockState::default());
        };
        if pending.apply_frame > engine.frame() {
            return Ok(ReloadBlockState::default());
        }
        if pending.reload.snapshot.sample_rate() != engine.snapshot().sample_rate() {
            return Err(SnapshotSwapError::SampleRateMismatch {
                current: engine.snapshot().sample_rate().get(),
                replacement: pending.reload.snapshot.sample_rate().get(),
            });
        }

        let pending = self.pending.take().expect("pending reload was checked");
        let generation = pending.reload.generation;
        let frame = engine.frame();
        let retired_snapshot = engine.replace_snapshot(pending.reload.snapshot)?;
        let receipt = AppliedReload {
            generation,
            frame,
            boundary_fallback: pending.boundary_fallback,
            retired_snapshot,
        };
        match self.applied.push(receipt) {
            Ok(()) => {}
            Err(PushError::Full(receipt)) => {
                self.retained_receipt = Some(receipt);
            }
        }

        Ok(ReloadBlockState {
            applied: 1,
            boundary_fallbacks: u64::from(pending.boundary_fallback),
            last_generation: generation,
            last_frame: frame,
        })
    }

    pub(crate) fn transport_reset(&mut self, engine: &SineEngine) {
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        let current_frame = engine.frame();
        match pending
            .reload
            .boundary
            .resolve(engine.snapshot(), current_frame)
        {
            Some(frame) => {
                pending.apply_frame = frame;
                pending.boundary_fallback = false;
            }
            None => {
                pending.apply_frame = current_frame;
                pending.boundary_fallback = true;
            }
        }
    }

    fn flush_retained_receipt(&mut self) {
        let Some(receipt) = self.retained_receipt.take() else {
            return;
        };
        if let Err(PushError::Full(receipt)) = self.applied.push(receipt) {
            self.retained_receipt = Some(receipt);
        }
    }
}
