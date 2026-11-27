use crate::{ClockTable, ScheduleError};
use mcore_domain::{
    AutomationId, BusId, BusKind, MusicalTime, ParameterKind, ProjectDocument, SendId, TimeUnit,
};
use std::collections::{BTreeSet, HashMap};

pub const MAX_MIXER_BUSES: usize = 64;
pub const MAX_MIXER_ROUTES: usize = 256;
pub const MAX_AUTOMATION_LANES: usize = 256;
pub const MAX_DELAY_FRAMES: usize = 262_144;
pub const MAX_MIXER_PARAMETERS: usize = MAX_MIXER_BUSES * 2;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ParameterIndex(u32);

impl ParameterIndex {
    pub const fn get(self) -> u32 {
        self.0
    }

    pub const fn as_usize(self) -> usize {
        self.0 as usize
    }
}

impl std::fmt::Display for ParameterIndex {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "#{}", self.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedParameter {
    index: ParameterIndex,
    bus_id: BusId,
    kind: ParameterKind,
    base: f32,
}

impl PreparedParameter {
    pub const fn index(&self) -> ParameterIndex {
        self.index
    }

    pub fn bus_id(&self) -> &BusId {
        &self.bus_id
    }

    pub const fn kind(&self) -> ParameterKind {
        self.kind
    }

    pub const fn base(&self) -> f32 {
        self.base
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedReverb {
    pub offsets: [usize; 6],
    pub lengths: [usize; 6],
    pub feedback: [f32; 4],
    pub lowpass: f32,
    pub diffusion: f32,
    pub mix: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedBus {
    id: BusId,
    kind: BusKind,
    gain_parameter: ParameterIndex,
    pan_parameter: ParameterIndex,
    first_route: usize,
    route_count: usize,
    reverb: Option<PreparedReverb>,
}

impl PreparedBus {
    pub fn id(&self) -> &BusId {
        &self.id
    }

    pub const fn kind(&self) -> BusKind {
        self.kind
    }

    pub const fn gain_parameter(&self) -> ParameterIndex {
        self.gain_parameter
    }

    pub const fn pan_parameter(&self) -> ParameterIndex {
        self.pan_parameter
    }

    pub fn reverb(&self) -> Option<&PreparedReverb> {
        self.reverb.as_ref()
    }

    pub fn route_range(&self) -> std::ops::Range<usize> {
        self.first_route..self.first_route + self.route_count
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreparedRouteKind {
    MainOutput,
    Send(SendId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedRoute {
    kind: PreparedRouteKind,
    source_bus: usize,
    destination_bus: usize,
    gain: f32,
    delay_frames: usize,
    delay_offset: usize,
}

impl PreparedRoute {
    pub const fn kind(&self) -> &PreparedRouteKind {
        &self.kind
    }

    pub const fn source_bus(&self) -> usize {
        self.source_bus
    }

    pub const fn destination_bus(&self) -> usize {
        self.destination_bus
    }

    pub const fn gain(&self) -> f32 {
        self.gain
    }

    pub const fn delay_frames(&self) -> usize {
        self.delay_frames
    }

    pub const fn delay_offset(&self) -> usize {
        self.delay_offset
    }

    pub const fn is_delayed(&self) -> bool {
        self.delay_frames > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreparedAutomationPoint {
    frame: i64,
    value: f32,
}

impl PreparedAutomationPoint {
    pub const fn frame(self) -> i64 {
        self.frame
    }

    pub const fn value(self) -> f32 {
        self.value
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreparedAutomationLane {
    id: AutomationId,
    target: ParameterIndex,
    depth: f32,
    points: Vec<PreparedAutomationPoint>,
}

impl PreparedAutomationLane {
    pub fn id(&self) -> &AutomationId {
        &self.id
    }

    pub const fn target(&self) -> ParameterIndex {
        self.target
    }

    pub const fn depth(&self) -> f32 {
        self.depth
    }

    pub fn points(&self) -> &[PreparedAutomationPoint] {
        &self.points
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MixerSnapshot {
    buses: Vec<PreparedBus>,
    routes: Vec<PreparedRoute>,
    parameters: Vec<PreparedParameter>,
    automation: Vec<PreparedAutomationLane>,
    processing_order: Vec<usize>,
    master_bus: usize,
    total_delay_frames: usize,
}

impl MixerSnapshot {
    pub fn buses(&self) -> &[PreparedBus] {
        &self.buses
    }

    pub fn routes(&self) -> &[PreparedRoute] {
        &self.routes
    }

    pub fn parameters(&self) -> &[PreparedParameter] {
        &self.parameters
    }

    pub fn automation(&self) -> &[PreparedAutomationLane] {
        &self.automation
    }

    pub fn processing_order(&self) -> &[usize] {
        &self.processing_order
    }

    pub const fn master_bus(&self) -> usize {
        self.master_bus
    }

    pub const fn total_delay_frames(&self) -> usize {
        self.total_delay_frames
    }

    pub fn bus_index(&self, id: &BusId) -> Option<usize> {
        self.buses.iter().position(|bus| bus.id() == id)
    }

    pub fn parameter_address(&self, bus_id: &BusId, kind: ParameterKind) -> Option<ParameterIndex> {
        self.parameters
            .iter()
            .find(|parameter| parameter.bus_id() == bus_id && parameter.kind() == kind)
            .map(PreparedParameter::index)
    }
}

#[derive(Clone)]
struct RouteDraft {
    kind: PreparedRouteKind,
    source_bus: usize,
    destination_bus: usize,
    gain: f32,
    delay_frames: usize,
}

pub(crate) fn prepare_mixer(
    document: &ProjectDocument,
    clocks: &ClockTable,
    block_frames: usize,
    sample_rate: u32,
) -> Result<MixerSnapshot, ScheduleError> {
    if block_frames == 0 {
        return Err(ScheduleError::ZeroBlockSize);
    }
    if document.buses.len() > MAX_MIXER_BUSES {
        return Err(ScheduleError::MixerLimit {
            resource: "buses",
            actual: document.buses.len(),
            maximum: MAX_MIXER_BUSES,
        });
    }

    let mut buses = document.buses.iter().collect::<Vec<_>>();
    buses.sort_by(|left, right| left.id().cmp(right.id()));
    let bus_indices = buses
        .iter()
        .enumerate()
        .map(|(index, bus)| (bus.id().as_str(), index))
        .collect::<HashMap<_, _>>();

    let mut parameters = Vec::with_capacity(buses.len() * 2);
    for (bus_index, bus) in buses.iter().enumerate() {
        let gain_index = parameter_index(bus_index * 2)?;
        parameters.push(PreparedParameter {
            index: gain_index,
            bus_id: bus.id().clone(),
            kind: ParameterKind::Gain,
            base: bus.gain().get().to_f64() as f32,
        });
        parameters.push(PreparedParameter {
            index: parameter_index(bus_index * 2 + 1)?,
            bus_id: bus.id().clone(),
            kind: ParameterKind::Pan,
            base: bus.pan().get().to_f64() as f32,
        });
    }

    let mut drafts = Vec::new();
    for bus in &buses {
        if let Some(output) = bus.output() {
            drafts.push(RouteDraft {
                kind: PreparedRouteKind::MainOutput,
                source_bus: bus_indices[bus.id().as_str()],
                destination_bus: *bus_indices
                    .get(output.as_str())
                    .ok_or_else(|| ScheduleError::MissingBus(output.clone()))?,
                gain: 1.0,
                delay_frames: 0,
            });
        }
    }
    for send in &document.sends {
        drafts.push(RouteDraft {
            kind: PreparedRouteKind::Send(send.id().clone()),
            source_bus: *bus_indices
                .get(send.source().as_str())
                .ok_or_else(|| ScheduleError::MissingBus(send.source().clone()))?,
            destination_bus: *bus_indices
                .get(send.destination().as_str())
                .ok_or_else(|| ScheduleError::MissingBus(send.destination().clone()))?,
            gain: send.gain().get().to_f64() as f32,
            delay_frames: if let Some((clock, duration)) = &send.musical_delay {
                let frames = clocks.duration_in_frames(clock, *duration)?;
                usize::try_from(
                    crate::time::round_frame(frames)
                        .map_err(|_| ScheduleError::DelaySizeOverflow)?
                        .max(1),
                )
                .map_err(|_| ScheduleError::DelaySizeOverflow)?
            } else {
                (send.delay_blocks() as usize)
                    .checked_mul(block_frames)
                    .ok_or(ScheduleError::DelaySizeOverflow)?
            },
        });
    }
    if drafts.len() > MAX_MIXER_ROUTES {
        return Err(ScheduleError::MixerLimit {
            resource: "routes",
            actual: drafts.len(),
            maximum: MAX_MIXER_ROUTES,
        });
    }
    drafts.sort_by(|left, right| {
        left.source_bus
            .cmp(&right.source_bus)
            .then_with(|| left.destination_bus.cmp(&right.destination_bus))
            .then_with(|| route_key(&left.kind).cmp(route_key(&right.kind)))
    });

    let mut routes = Vec::with_capacity(drafts.len());
    let mut total_delay_frames = 0usize;
    for draft in drafts {
        let delay_frames = draft.delay_frames;
        let delay_offset = total_delay_frames;
        total_delay_frames = total_delay_frames
            .checked_add(delay_frames)
            .ok_or(ScheduleError::DelaySizeOverflow)?;
        if total_delay_frames > MAX_DELAY_FRAMES {
            return Err(ScheduleError::MixerLimit {
                resource: "total delayed route frames",
                actual: total_delay_frames,
                maximum: MAX_DELAY_FRAMES,
            });
        }
        routes.push(PreparedRoute {
            kind: draft.kind,
            source_bus: draft.source_bus,
            destination_bus: draft.destination_bus,
            gain: draft.gain,
            delay_frames,
            delay_offset,
        });
    }

    let processing_order = topological_order(buses.len(), &routes)?;
    let master_bus = buses
        .iter()
        .position(|bus| bus.kind() == BusKind::Master)
        .expect("domain validation guarantees one master");

    let mut prepared_buses = Vec::with_capacity(buses.len());
    let mut route_cursor = 0usize;
    for (index, bus) in buses.iter().enumerate() {
        let first_route = route_cursor;
        while route_cursor < routes.len() && routes[route_cursor].source_bus == index {
            route_cursor += 1;
        }
        let reverb = if bus.reverb().mix > 0 {
            Some(prepare_reverb(
                bus.reverb(),
                sample_rate,
                &mut total_delay_frames,
            )?)
        } else {
            None
        };
        prepared_buses.push(PreparedBus {
            id: bus.id().clone(),
            kind: bus.kind(),
            gain_parameter: parameter_index(index * 2)?,
            pan_parameter: parameter_index(index * 2 + 1)?,
            first_route,
            route_count: route_cursor - first_route,
            reverb,
        });
    }

    if document.automation.len() > MAX_AUTOMATION_LANES {
        return Err(ScheduleError::MixerLimit {
            resource: "automation lanes",
            actual: document.automation.len(),
            maximum: MAX_AUTOMATION_LANES,
        });
    }
    let mut lanes = document.automation.iter().collect::<Vec<_>>();
    lanes.sort_by(|left, right| left.id().cmp(right.id()));
    let mut automation = Vec::with_capacity(lanes.len());
    for lane in lanes {
        let bus_index = *bus_indices
            .get(lane.target().bus().as_str())
            .ok_or_else(|| ScheduleError::MissingBus(lane.target().bus().clone()))?;
        let target_offset = match lane.target().kind() {
            ParameterKind::Gain => 0,
            ParameterKind::Pan => 1,
        };
        let target = parameter_index(bus_index * 2 + target_offset)?;
        let mut points = Vec::with_capacity(lane.points().len());
        let mut previous_frame = None;
        for point in lane.points() {
            let exact = clocks.position_in_frames(&MusicalTime::new(
                lane.clock().clone(),
                point.position_beats(),
                TimeUnit::Beats,
            ))?;
            let frame = crate::time::round_frame(exact).map_err(|source| {
                ScheduleError::AutomationFrameBoundary {
                    lane_id: lane.id().clone(),
                    source,
                }
            })?;
            if previous_frame.is_some_and(|previous| frame <= previous) {
                return Err(ScheduleError::AutomationPointCollision {
                    lane_id: lane.id().clone(),
                    frame,
                });
            }
            previous_frame = Some(frame);
            points.push(PreparedAutomationPoint {
                frame,
                value: point.value().get().to_f64() as f32,
            });
        }
        automation.push(PreparedAutomationLane {
            id: lane.id().clone(),
            target,
            depth: lane.depth().get().to_f64() as f32,
            points,
        });
    }

    Ok(MixerSnapshot {
        buses: prepared_buses,
        routes,
        parameters,
        automation,
        processing_order,
        master_bus,
        total_delay_frames,
    })
}

fn prepare_reverb(
    config: mcore_domain::Reverb,
    rate: u32,
    total: &mut usize,
) -> Result<PreparedReverb, ScheduleError> {
    // Two stereo input allpasses, then four mutually mixed feedback delays.
    let mut offsets = [0; 6];
    let mut lengths = [0; 6];
    let mut feedback = [0.0; 4];
    for (i, ms) in [5u64, 11, 29, 37, 43, 53].into_iter().enumerate() {
        let length = usize::try_from((u64::from(rate) * ms / 1000).max(1))
            .map_err(|_| ScheduleError::DelaySizeOverflow)?;
        offsets[i] = *total;
        lengths[i] = length;
        *total = total
            .checked_add(length)
            .ok_or(ScheduleError::DelaySizeOverflow)?;
        if *total > MAX_DELAY_FRAMES {
            return Err(ScheduleError::MixerLimit {
                resource: "delays and reverb frames",
                actual: *total,
                maximum: MAX_DELAY_FRAMES,
            });
        }
        if i >= 2 {
            feedback[i - 2] =
                10f32.powf(-3000.0 * length as f32 / (rate as f32 * config.decay_ms as f32));
        }
    }
    let cutoff = (12000.0f32 * (500.0f32 / 12000.0).powf(f32::from(config.damping) / 100.0))
        .min(rate as f32 * 0.45);
    Ok(PreparedReverb {
        offsets,
        lengths,
        feedback,
        lowpass: 1.0 - (-std::f32::consts::TAU * cutoff / rate as f32).exp(),
        diffusion: f32::from(config.diffusion) * 0.007,
        mix: f32::from(config.mix) / 100.0,
    })
}

fn parameter_index(index: usize) -> Result<ParameterIndex, ScheduleError> {
    u32::try_from(index)
        .map(ParameterIndex)
        .map_err(|_| ScheduleError::ParameterAddressOverflow)
}

fn route_key(kind: &PreparedRouteKind) -> &str {
    match kind {
        PreparedRouteKind::MainOutput => "",
        PreparedRouteKind::Send(id) => id.as_str(),
    }
}

fn topological_order(
    bus_count: usize,
    routes: &[PreparedRoute],
) -> Result<Vec<usize>, ScheduleError> {
    let mut indegree = vec![0usize; bus_count];
    let mut destinations = vec![Vec::new(); bus_count];
    for route in routes.iter().filter(|route| !route.is_delayed()) {
        destinations[route.source_bus].push(route.destination_bus);
        indegree[route.destination_bus] += 1;
    }

    let mut ready = indegree
        .iter()
        .enumerate()
        .filter_map(|(index, degree)| (*degree == 0).then_some(index))
        .collect::<BTreeSet<_>>();
    let mut order = Vec::with_capacity(bus_count);
    while let Some(index) = ready.pop_first() {
        order.push(index);
        for destination in &destinations[index] {
            indegree[*destination] -= 1;
            if indegree[*destination] == 0 {
                ready.insert(*destination);
            }
        }
    }
    if order.len() != bus_count {
        return Err(ScheduleError::ImmediateRouteCycle);
    }
    Ok(order)
}
