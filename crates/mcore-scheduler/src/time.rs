use crate::{SampleRate, ScheduleError};
use mcore_domain::{
    Clock, ClockId, Meter, MusicalDuration, MusicalTime, Rational, RationalError, TimeUnit,
};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;

#[derive(Clone, Copy, Debug)]
struct ClockTiming {
    root_beats_per_minute: Rational,
    root_offset: Rational,
    root_beats_per_local_beat: Rational,
    meter: Meter,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ClockBoundaryGrid {
    pub(crate) clock_id: ClockId,
    pub(crate) phase_frames: Rational,
    pub(crate) beat_frames: Rational,
    pub(crate) beats_per_cycle: u16,
}

pub(crate) struct ClockTable {
    sample_rate: SampleRate,
    timings: HashMap<String, ClockTiming>,
}

impl ClockTable {
    pub(crate) fn new(clocks: &[Clock], sample_rate: SampleRate) -> Result<Self, ScheduleError> {
        let definitions = clocks
            .iter()
            .map(|clock| (clock.id().as_str(), clock))
            .collect::<HashMap<_, _>>();
        let mut timings = HashMap::with_capacity(clocks.len());
        let mut visiting = HashSet::new();

        for clock in clocks {
            resolve_clock(clock.id(), &definitions, &mut timings, &mut visiting)?;
        }

        Ok(Self {
            sample_rate,
            timings,
        })
    }

    pub(crate) fn position_in_frames(
        &self,
        position: &MusicalTime,
    ) -> Result<Rational, ScheduleError> {
        let timing = self.timing(position.clock())?;
        match position.unit() {
            TimeUnit::Beats => self.local_beats_position(timing, position.value()),
            TimeUnit::Cycles => {
                let local_beats = multiply(
                    position.value(),
                    Rational::from_integer(i64::from(timing.meter.beats_per_bar())),
                    "converting cycles to local beats",
                )?;
                self.local_beats_position(timing, local_beats)
            }
            TimeUnit::Seconds => self.seconds_to_frames(position.value()),
            TimeUnit::Samples => Ok(position.value()),
        }
    }

    pub(crate) fn duration_in_frames(
        &self,
        clock: &ClockId,
        duration: MusicalDuration,
    ) -> Result<Rational, ScheduleError> {
        let timing = self.timing(clock)?;
        match duration.unit() {
            TimeUnit::Beats => self.local_beats_duration(timing, duration.value()),
            TimeUnit::Cycles => {
                let local_beats = multiply(
                    duration.value(),
                    Rational::from_integer(i64::from(timing.meter.beats_per_bar())),
                    "converting a cycle duration to local beats",
                )?;
                self.local_beats_duration(timing, local_beats)
            }
            TimeUnit::Seconds => self.seconds_to_frames(duration.value()),
            TimeUnit::Samples => Ok(duration.value()),
        }
    }

    pub(crate) fn boundary_grids(
        &self,
        clocks: &[Clock],
    ) -> Result<Vec<ClockBoundaryGrid>, ScheduleError> {
        let mut grids = Vec::with_capacity(clocks.len());
        for clock in clocks {
            let timing = self.timing(clock.id())?;
            grids.push(ClockBoundaryGrid {
                clock_id: clock.id().clone(),
                phase_frames: self
                    .root_beats_to_frames(timing.root_offset, timing.root_beats_per_minute)?,
                beat_frames: self.root_beats_to_frames(
                    timing.root_beats_per_local_beat,
                    timing.root_beats_per_minute,
                )?,
                beats_per_cycle: timing.meter.beats_per_bar(),
            });
        }
        Ok(grids)
    }

    fn timing(&self, clock: &ClockId) -> Result<ClockTiming, ScheduleError> {
        self.timings
            .get(clock.as_str())
            .copied()
            .ok_or_else(|| ScheduleError::MissingClock(clock.as_str().to_owned()))
    }

    fn local_beats_position(
        &self,
        timing: ClockTiming,
        local_beats: Rational,
    ) -> Result<Rational, ScheduleError> {
        let scaled = multiply(
            local_beats,
            timing.root_beats_per_local_beat,
            "mapping a local beat position to root beats",
        )?;
        let root_beats = add(
            timing.root_offset,
            scaled,
            "applying a clock phase to a beat position",
        )?;
        self.root_beats_to_frames(root_beats, timing.root_beats_per_minute)
    }

    fn local_beats_duration(
        &self,
        timing: ClockTiming,
        local_beats: Rational,
    ) -> Result<Rational, ScheduleError> {
        let root_beats = multiply(
            local_beats,
            timing.root_beats_per_local_beat,
            "mapping a local beat duration to root beats",
        )?;
        self.root_beats_to_frames(root_beats, timing.root_beats_per_minute)
    }

    fn root_beats_to_frames(
        &self,
        root_beats: Rational,
        beats_per_minute: Rational,
    ) -> Result<Rational, ScheduleError> {
        let minutes = divide(
            root_beats,
            beats_per_minute,
            "converting root beats to minutes",
        )?;
        let seconds = multiply(
            minutes,
            Rational::from_integer(60),
            "converting minutes to seconds",
        )?;
        self.seconds_to_frames(seconds)
    }

    fn seconds_to_frames(&self, seconds: Rational) -> Result<Rational, ScheduleError> {
        multiply(
            seconds,
            Rational::from_integer(i64::from(self.sample_rate.get())),
            "converting seconds to sample frames",
        )
    }
}

fn resolve_clock(
    id: &ClockId,
    definitions: &HashMap<&str, &Clock>,
    timings: &mut HashMap<String, ClockTiming>,
    visiting: &mut HashSet<String>,
) -> Result<ClockTiming, ScheduleError> {
    if let Some(timing) = timings.get(id.as_str()) {
        return Ok(*timing);
    }
    let clock = definitions
        .get(id.as_str())
        .copied()
        .ok_or_else(|| ScheduleError::MissingClock(id.as_str().to_owned()))?;
    if !visiting.insert(id.as_str().to_owned()) {
        return Err(ScheduleError::InvalidDocument(
            mcore_domain::DocumentError::Cycle {
                entity: "clock",
                id: id.as_str().to_owned(),
            },
        ));
    }

    let timing = match clock.relation() {
        None => ClockTiming {
            root_beats_per_minute: clock.tempo().beats_per_minute(),
            root_offset: Rational::ZERO,
            root_beats_per_local_beat: Rational::ONE,
            meter: clock.meter(),
        },
        Some(relation) => {
            let parent = resolve_clock(relation.parent(), definitions, timings, visiting)?;
            let root_beats_per_local_beat = divide(
                parent.root_beats_per_local_beat,
                relation.rate(),
                "resolving a derived clock rate",
            )?;
            let phase_in_root_beats = multiply(
                parent.root_beats_per_local_beat,
                relation.phase(),
                "mapping a derived clock phase to root beats",
            )?;
            let root_offset = add(
                parent.root_offset,
                phase_in_root_beats,
                "combining clock phases",
            )?;
            ClockTiming {
                root_beats_per_minute: parent.root_beats_per_minute,
                root_offset,
                root_beats_per_local_beat,
                meter: clock.meter(),
            }
        }
    };

    visiting.remove(id.as_str());
    timings.insert(id.as_str().to_owned(), timing);
    Ok(timing)
}

fn add(left: Rational, right: Rational, context: &'static str) -> Result<Rational, ScheduleError> {
    left.checked_add(right)
        .map_err(|source| ScheduleError::Arithmetic { context, source })
}

fn multiply(
    left: Rational,
    right: Rational,
    context: &'static str,
) -> Result<Rational, ScheduleError> {
    left.checked_mul(right)
        .map_err(|source| ScheduleError::Arithmetic { context, source })
}

fn divide(
    left: Rational,
    right: Rational,
    context: &'static str,
) -> Result<Rational, ScheduleError> {
    left.checked_div(right)
        .map_err(|source| ScheduleError::Arithmetic { context, source })
}

pub(crate) fn round_frame(value: Rational) -> Result<i64, FrameBoundaryError> {
    let numerator = i128::from(value.numerator());
    let denominator = u128::from(value.denominator());
    let absolute = numerator.unsigned_abs();
    let quotient = absolute / denominator;
    let remainder = absolute % denominator;
    let rounded = if remainder * 2 >= denominator {
        quotient
            .checked_add(1)
            .ok_or(FrameBoundaryError::OutsideI64)?
    } else {
        quotient
    };

    if numerator < 0 {
        let minimum_magnitude = (i64::MAX as u128) + 1;
        if rounded == minimum_magnitude {
            Ok(i64::MIN)
        } else {
            let positive = i64::try_from(rounded).map_err(|_| FrameBoundaryError::OutsideI64)?;
            positive.checked_neg().ok_or(FrameBoundaryError::OutsideI64)
        }
    } else {
        i64::try_from(rounded).map_err(|_| FrameBoundaryError::OutsideI64)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameBoundaryError {
    OutsideI64,
}

impl fmt::Display for FrameBoundaryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideI64 => write!(formatter, "rounded frame lies outside the i64 timeline"),
        }
    }
}

impl Error for FrameBoundaryError {}

impl From<RationalError> for FrameBoundaryError {
    fn from(_: RationalError) -> Self {
        Self::OutsideI64
    }
}

#[cfg(test)]
mod tests {
    use super::round_frame;
    use mcore_domain::Rational;

    #[test]
    fn rounding_is_nearest_with_half_away_from_zero() {
        assert_eq!(
            round_frame(Rational::new(1, 2).expect("valid fraction")),
            Ok(1)
        );
        assert_eq!(
            round_frame(Rational::new(-1, 2).expect("valid fraction")),
            Ok(-1)
        );
        assert_eq!(
            round_frame(Rational::new(49, 100).expect("valid fraction")),
            Ok(0)
        );
        assert_eq!(
            round_frame(Rational::new(-49, 100).expect("valid fraction")),
            Ok(0)
        );
    }
}
