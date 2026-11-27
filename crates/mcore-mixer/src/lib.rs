//! Allocation-stable mixer execution for an already prepared MCORE snapshot.
//!
//! Textual parameter paths, route validation, clock conversion, and buffer
//! sizing are scheduler work. This crate receives numeric addresses and fixed
//! limits, then processes one stereo frame at a time without allocation,
//! locking, file access, or string lookup.

#![forbid(unsafe_code)]

use mcore_domain::ParameterKind;
use mcore_scheduler::{
    MAX_AUTOMATION_LANES, MAX_DELAY_FRAMES, MAX_MIXER_BUSES, MAX_MIXER_PARAMETERS,
    MAX_MIXER_ROUTES, MixerSnapshot, PreparedAutomationLane,
};
use std::error::Error;
use std::fmt;

const FEEDBACK_ABSOLUTE_LIMIT: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StereoFrame {
    pub left: f32,
    pub right: f32,
}

impl StereoFrame {
    pub const ZERO: Self = Self {
        left: 0.0,
        right: 0.0,
    };

    fn add(&mut self, other: Self) {
        self.left += other.left;
        self.right += other.right;
    }

    fn scaled(self, gain: f32) -> Self {
        Self {
            left: self.left * gain,
            right: self.right * gain,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct DelayCell {
    frame: StereoFrame,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MixerFrameReport {
    pub feedback_clamps: u64,
}

pub struct MixerRuntime {
    bus_frames: Vec<StereoFrame>,
    post_fader_bus_frames: Vec<StereoFrame>,
    parameter_values: Vec<f32>,
    lane_cursors: Vec<usize>,
    route_cursors: Vec<usize>,
    delay_cells: Vec<DelayCell>,
    delay_generation: u64,
    reverb_cursors: Vec<[usize; 6]>,
    reverb_filters: Vec<[f32; 4]>,
}

impl MixerRuntime {
    pub fn new(snapshot: &MixerSnapshot) -> Result<Self, MixerConfigError> {
        validate_snapshot(snapshot)?;
        let mut runtime = Self {
            bus_frames: vec![StereoFrame::ZERO; MAX_MIXER_BUSES],
            post_fader_bus_frames: vec![StereoFrame::ZERO; MAX_MIXER_BUSES],
            parameter_values: vec![0.0; MAX_MIXER_PARAMETERS],
            lane_cursors: vec![0; MAX_AUTOMATION_LANES],
            route_cursors: vec![0; MAX_MIXER_ROUTES],
            delay_cells: vec![DelayCell::default(); MAX_DELAY_FRAMES],
            delay_generation: 1,
            reverb_cursors: vec![[0; 6]; MAX_MIXER_BUSES],
            reverb_filters: vec![[0.0; 4]; MAX_MIXER_BUSES],
        };
        runtime.reset(snapshot);
        Ok(runtime)
    }

    pub fn reset(&mut self, snapshot: &MixerSnapshot) {
        debug_assert!(validate_snapshot(snapshot).is_ok());
        self.bus_frames[..snapshot.buses().len()].fill(StereoFrame::ZERO);
        self.post_fader_bus_frames[..snapshot.buses().len()].fill(StereoFrame::ZERO);
        self.lane_cursors[..snapshot.automation().len()].fill(0);
        self.route_cursors[..snapshot.routes().len()].fill(0);
        self.delay_generation = self.delay_generation.wrapping_add(1).max(1);
        self.reverb_cursors.fill([0; 6]);
        self.reverb_filters.fill([0.0; 4]);
    }

    pub fn begin_frame(&mut self, snapshot: &MixerSnapshot, frame: i64) {
        debug_assert!(validate_snapshot(snapshot).is_ok());
        self.bus_frames[..snapshot.buses().len()].fill(StereoFrame::ZERO);
        self.post_fader_bus_frames[..snapshot.buses().len()].fill(StereoFrame::ZERO);

        for parameter in snapshot.parameters() {
            self.parameter_values[parameter.index().as_usize()] = parameter.base();
        }
        for (index, lane) in snapshot.automation().iter().enumerate() {
            let value = automation_value(lane, frame, &mut self.lane_cursors[index]);
            self.parameter_values[lane.target().as_usize()] += value * lane.depth();
        }
        for parameter in snapshot.parameters() {
            let value = &mut self.parameter_values[parameter.index().as_usize()];
            *value = match parameter.kind() {
                ParameterKind::Gain => value.clamp(0.0, 1.0),
                ParameterKind::Pan => value.clamp(-1.0, 1.0),
            };
        }

        for (route_index, route) in snapshot.routes().iter().enumerate() {
            if !route.is_delayed() {
                continue;
            }
            let cursor = self.route_cursors[route_index];
            let cell = self.delay_cells[route.delay_offset() + cursor];
            if cell.generation == self.delay_generation {
                self.bus_frames[route.destination_bus()].add(cell.frame);
            }
        }
    }

    pub fn add_input(&mut self, bus_index: usize, frame: StereoFrame) {
        debug_assert!(bus_index < MAX_MIXER_BUSES);
        self.bus_frames[bus_index].add(frame);
    }

    pub fn post_fader_bus(&self, bus_index: usize) -> StereoFrame {
        debug_assert!(bus_index < MAX_MIXER_BUSES);
        self.post_fader_bus_frames[bus_index]
    }

    fn reverb_frame(
        &mut self,
        bus: usize,
        config: &mcore_scheduler::PreparedReverb,
        dry: StereoFrame,
    ) -> StereoFrame {
        let cursors = &mut self.reverb_cursors[bus];
        let filters = &mut self.reverb_filters[bus];
        let mut taps = [StereoFrame::ZERO; 6];
        for i in 0..6 {
            let cell = self.delay_cells[config.offsets[i] + cursors[i]];
            if cell.generation == self.delay_generation {
                taps[i] = cell.frame;
            }
        }
        let mut input = dry;
        let mut writes = [StereoFrame::ZERO; 6];
        for i in 0..2 {
            // A(z) = (-g + z^-N)/(1 - g*z^-N).
            let g = config.diffusion;
            let mut out = taps[i];
            out.add(input.scaled(-g));
            writes[i] = input;
            writes[i].add(out.scaled(g));
            input = if g == 0.0 { input } else { out };
        }
        for i in 0..4 {
            filters[i] += config.lowpass * (taps[i + 2].left - filters[i]);
        }
        let [a, b, c, d] = *filters;
        // Orthogonal Hadamard feedback; per-line decay gains are < 1.
        let feedback = [
            (a + b + c + d) * 0.5,
            (a - b + c - d) * 0.5,
            (a + b - c - d) * 0.5,
            (a - b - c + d) * 0.5,
        ];
        let inject = [input.left, input.right, -input.left, -input.right];
        for i in 0..4 {
            writes[i + 2].left = inject[i] * 0.5 + feedback[i] * config.feedback[i];
        }
        for i in 0..6 {
            let index = config.offsets[i] + cursors[i];
            self.delay_cells[index] = DelayCell {
                frame: writes[i],
                generation: self.delay_generation,
            };
            cursors[i] = (cursors[i] + 1) % config.lengths[i];
        }
        let wet = StereoFrame {
            left: (taps[2].left + taps[3].left - taps[4].left - taps[5].left) * 0.5,
            right: (taps[2].left - taps[3].left + taps[4].left - taps[5].left) * 0.5,
        };
        let mut result = dry.scaled(1.0 - config.mix);
        result.add(wet.scaled(config.mix));
        result
    }

    pub fn finish_frame(&mut self, snapshot: &MixerSnapshot) -> (StereoFrame, MixerFrameReport) {
        let (output, _, report) = self.finish_frame_with_tap(snapshot, None);
        (output, report)
    }

    pub fn finish_frame_with_tap(
        &mut self,
        snapshot: &MixerSnapshot,
        tap_bus: Option<usize>,
    ) -> (StereoFrame, Option<StereoFrame>, MixerFrameReport) {
        let mut output = StereoFrame::ZERO;
        let mut tap = None;
        let mut feedback_clamps = 0u64;

        for bus_index in snapshot.processing_order() {
            let bus = &snapshot.buses()[*bus_index];
            let gain = self.parameter_values[bus.gain_parameter().as_usize()];
            let pan = self.parameter_values[bus.pan_parameter().as_usize()];
            let left_balance = if pan > 0.0 { 1.0 - pan } else { 1.0 };
            let right_balance = if pan < 0.0 { 1.0 + pan } else { 1.0 };
            let mut input = self.bus_frames[*bus_index];
            if let Some(reverb) = bus.reverb() {
                input = self.reverb_frame(*bus_index, reverb, input);
            }
            let processed = StereoFrame {
                left: input.left * gain * left_balance,
                right: input.right * gain * right_balance,
            };
            self.post_fader_bus_frames[*bus_index] = processed;

            if tap_bus == Some(*bus_index) {
                tap = Some(processed);
            }

            if *bus_index == snapshot.master_bus() {
                output.add(processed);
            }
            for route_index in bus.route_range() {
                let route = &snapshot.routes()[route_index];
                let routed = processed.scaled(route.gain());
                if route.is_delayed() {
                    let (bounded, clamped) = bound_feedback(routed);
                    feedback_clamps += u64::from(clamped);
                    let cursor = self.route_cursors[route_index];
                    self.delay_cells[route.delay_offset() + cursor] = DelayCell {
                        frame: bounded,
                        generation: self.delay_generation,
                    };
                } else {
                    self.bus_frames[route.destination_bus()].add(routed);
                }
            }
        }

        for (route_index, route) in snapshot.routes().iter().enumerate() {
            if route.is_delayed() {
                let next = self.route_cursors[route_index] + 1;
                self.route_cursors[route_index] = if next == route.delay_frames() {
                    0
                } else {
                    next
                };
            }
        }

        (output, tap, MixerFrameReport { feedback_clamps })
    }
}

fn automation_value(lane: &PreparedAutomationLane, frame: i64, cursor: &mut usize) -> f32 {
    let points = lane.points();
    debug_assert!(!points.is_empty());
    if *cursor >= points.len() || frame < points[*cursor].frame() {
        *cursor = 0;
    }
    while *cursor + 1 < points.len() && points[*cursor + 1].frame() <= frame {
        *cursor += 1;
    }

    let left = points[*cursor];
    let Some(right) = points.get(*cursor + 1).copied() else {
        return left.value();
    };
    if frame <= left.frame() {
        return left.value();
    }
    let span = (right.frame() - left.frame()) as f32;
    let offset = (frame - left.frame()) as f32;
    left.value() + (right.value() - left.value()) * (offset / span)
}

fn bound_feedback(frame: StereoFrame) -> (StereoFrame, bool) {
    let left = finite_clamp(frame.left);
    let right = finite_clamp(frame.right);
    (
        StereoFrame { left, right },
        left.to_bits() != frame.left.to_bits() || right.to_bits() != frame.right.to_bits(),
    )
}

fn finite_clamp(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-FEEDBACK_ABSOLUTE_LIMIT, FEEDBACK_ABSOLUTE_LIMIT)
    } else if value.is_sign_negative() {
        -FEEDBACK_ABSOLUTE_LIMIT
    } else {
        FEEDBACK_ABSOLUTE_LIMIT
    }
}

fn validate_snapshot(snapshot: &MixerSnapshot) -> Result<(), MixerConfigError> {
    check_limit("buses", snapshot.buses().len(), MAX_MIXER_BUSES)?;
    check_limit("routes", snapshot.routes().len(), MAX_MIXER_ROUTES)?;
    check_limit(
        "parameters",
        snapshot.parameters().len(),
        MAX_MIXER_PARAMETERS,
    )?;
    check_limit(
        "automation lanes",
        snapshot.automation().len(),
        MAX_AUTOMATION_LANES,
    )?;
    check_limit(
        "delay frames",
        snapshot.total_delay_frames(),
        MAX_DELAY_FRAMES,
    )
}

fn check_limit(
    resource: &'static str,
    actual: usize,
    maximum: usize,
) -> Result<(), MixerConfigError> {
    if actual > maximum {
        Err(MixerConfigError {
            resource,
            actual,
            maximum,
        })
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MixerConfigError {
    resource: &'static str,
    actual: usize,
    maximum: usize,
}

impl fmt::Display for MixerConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "mixer {} count {} exceeds realtime capacity {}",
            self.resource, self.actual, self.maximum
        )
    }
}

impl Error for MixerConfigError {}

#[cfg(test)]
mod tests {
    use super::{MixerRuntime, StereoFrame};
    use mcore_domain::{
        AutomationId, AutomationLane, AutomationPoint, BipolarValue, Bus, BusId, BusKind, BusSend,
        Clock, ClockId, Meter, ParameterKind, ParameterTarget, ProjectDocument, ProjectId,
        ProjectMetadata, Rational, SendId, Tempo, UnitValue,
    };
    use mcore_scheduler::{SampleRate, prepare_snapshot_with_block};

    fn unit(value: Rational) -> UnitValue {
        UnitValue::new(value).expect("unit value")
    }

    fn bipolar(value: Rational) -> BipolarValue {
        BipolarValue::new(value).expect("bipolar value")
    }

    fn mixer_document(with_delay: bool) -> ProjectDocument {
        let clock = ClockId::parse("clock:main").expect("clock");
        let master = BusId::parse("bus:master").expect("bus");
        let channel = BusId::parse("bus:channel").expect("bus");
        let aux = BusId::parse("bus:aux").expect("bus");
        let mut sends = Vec::new();
        if with_delay {
            sends.push(BusSend::new(
                SendId::parse("send:echo").expect("send"),
                channel.clone(),
                aux.clone(),
                unit(Rational::new(1, 2).expect("fraction")),
                1,
            ));
        }
        ProjectDocument {
            metadata: ProjectMetadata::new(
                ProjectId::parse("project:mixer-test").expect("project"),
                "Mixer test",
                1,
            ),
            clocks: vec![Clock::new(
                clock.clone(),
                Tempo::new(Rational::from_integer(60)).expect("tempo"),
                Meter::new(4, 4).expect("meter"),
                None,
            )],
            tunings: vec![],
            audio_assets: vec![],
            instruments: vec![],
            buses: vec![
                Bus::with_mixer(
                    master.clone(),
                    BusKind::Master,
                    None,
                    unit(Rational::ONE),
                    bipolar(Rational::ZERO),
                ),
                Bus::with_mixer(
                    channel.clone(),
                    BusKind::Channel,
                    Some(master.clone()),
                    unit(Rational::new(1, 2).expect("fraction")),
                    bipolar(Rational::ZERO),
                ),
                Bus::with_mixer(
                    aux,
                    BusKind::Aux,
                    Some(master),
                    unit(Rational::ONE),
                    bipolar(Rational::ZERO),
                ),
            ],
            sends,
            automation: vec![
                AutomationLane::new(
                    AutomationId::parse("automation:slow").expect("lane"),
                    ParameterTarget::new(channel.clone(), ParameterKind::Gain),
                    clock.clone(),
                    bipolar(Rational::new(1, 4).expect("fraction")),
                    vec![AutomationPoint::new(Rational::ZERO, bipolar(Rational::ONE))],
                ),
                AutomationLane::new(
                    AutomationId::parse("automation:pulse").expect("lane"),
                    ParameterTarget::new(channel, ParameterKind::Gain),
                    clock,
                    bipolar(Rational::new(1, 4).expect("fraction")),
                    vec![AutomationPoint::new(Rational::ZERO, bipolar(Rational::ONE))],
                ),
            ],
            tracks: vec![],
            arrangement: None,
        }
    }

    #[test]
    fn multiple_lanes_add_into_one_numeric_parameter() {
        let snapshot = prepare_snapshot_with_block(
            &mixer_document(false),
            SampleRate::new(1_000).expect("rate"),
            2,
        )
        .expect("snapshot");
        let channel = BusId::parse("bus:channel").expect("bus");
        let channel_index = snapshot.mixer().bus_index(&channel).expect("channel");
        let mut mixer = MixerRuntime::new(snapshot.mixer()).expect("runtime");

        mixer.begin_frame(snapshot.mixer(), 0);
        mixer.add_input(
            channel_index,
            StereoFrame {
                left: 1.0,
                right: 1.0,
            },
        );
        let (output, report) = mixer.finish_frame(snapshot.mixer());

        assert_eq!(
            output,
            StereoFrame {
                left: 1.0,
                right: 1.0
            }
        );
        assert_eq!(report.feedback_clamps, 0);
    }

    #[test]
    fn automation_interpolates_between_exact_sample_points() {
        let mut document = mixer_document(false);
        let clock = ClockId::parse("clock:main").expect("clock");
        let channel = BusId::parse("bus:channel").expect("bus");
        document.automation = vec![AutomationLane::new(
            AutomationId::parse("automation:ramp").expect("lane"),
            ParameterTarget::new(channel.clone(), ParameterKind::Gain),
            clock,
            bipolar(Rational::new(1, 2).expect("fraction")),
            vec![
                AutomationPoint::new(Rational::ZERO, bipolar(Rational::from_integer(-1))),
                AutomationPoint::new(Rational::ONE, bipolar(Rational::ONE)),
            ],
        )];
        let snapshot = prepare_snapshot_with_block(&document, SampleRate::new(4).expect("rate"), 2)
            .expect("snapshot");
        let channel_index = snapshot.mixer().bus_index(&channel).expect("channel");
        let mut mixer = MixerRuntime::new(snapshot.mixer()).expect("runtime");
        let mut levels = Vec::new();

        for frame in [0, 2, 4] {
            mixer.begin_frame(snapshot.mixer(), frame);
            mixer.add_input(
                channel_index,
                StereoFrame {
                    left: 1.0,
                    right: 1.0,
                },
            );
            levels.push(mixer.finish_frame(snapshot.mixer()).0.left);
        }

        assert_eq!(levels, vec![0.0, 0.5, 1.0]);
    }

    #[test]
    fn a_delayed_send_arrives_after_exactly_one_declared_block() {
        let snapshot = prepare_snapshot_with_block(
            &mixer_document(true),
            SampleRate::new(1_000).expect("rate"),
            2,
        )
        .expect("snapshot");
        let channel = BusId::parse("bus:channel").expect("bus");
        let channel_index = snapshot.mixer().bus_index(&channel).expect("channel");
        let mut mixer = MixerRuntime::new(snapshot.mixer()).expect("runtime");
        let mut outputs = Vec::new();

        for frame in 0..3 {
            mixer.begin_frame(snapshot.mixer(), frame);
            if frame == 0 {
                mixer.add_input(
                    channel_index,
                    StereoFrame {
                        left: 1.0,
                        right: 1.0,
                    },
                );
            }
            outputs.push(mixer.finish_frame(snapshot.mixer()).0);
        }

        assert_eq!(
            outputs[0],
            StereoFrame {
                left: 1.0,
                right: 1.0
            }
        );
        assert_eq!(outputs[1], StereoFrame::ZERO);
        assert_eq!(
            outputs[2],
            StereoFrame {
                left: 0.5,
                right: 0.5
            }
        );
    }

    #[test]
    fn feedback_is_bounded_before_entering_the_delay_ring() {
        let snapshot = prepare_snapshot_with_block(
            &mixer_document(true),
            SampleRate::new(1_000).expect("rate"),
            2,
        )
        .expect("snapshot");
        let channel = BusId::parse("bus:channel").expect("bus");
        let channel_index = snapshot.mixer().bus_index(&channel).expect("channel");
        let mut mixer = MixerRuntime::new(snapshot.mixer()).expect("runtime");

        mixer.begin_frame(snapshot.mixer(), 0);
        mixer.add_input(
            channel_index,
            StereoFrame {
                left: 20.0,
                right: -20.0,
            },
        );
        let (_, first_report) = mixer.finish_frame(snapshot.mixer());
        assert_eq!(first_report.feedback_clamps, 1);

        mixer.begin_frame(snapshot.mixer(), 1);
        let _ = mixer.finish_frame(snapshot.mixer());
        mixer.begin_frame(snapshot.mixer(), 2);
        let (delayed, delayed_report) = mixer.finish_frame(snapshot.mixer());

        assert_eq!(
            delayed,
            StereoFrame {
                left: 4.0,
                right: -4.0
            }
        );
        assert_eq!(delayed_report.feedback_clamps, 0);
    }
}
