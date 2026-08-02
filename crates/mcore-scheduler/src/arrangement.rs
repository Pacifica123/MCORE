use crate::time::{ClockTable, round_frame};
use crate::{ScheduleError, ScheduledNote};
use mcore_domain::{
    ArrangementGraph, ArrangementId, ArrangementTransitionKind, MusicalDuration, ProjectDocument,
    SectionId, TimeUnit,
};
use std::collections::{HashMap, HashSet};

pub const MAX_ARRANGEMENT_VISITS: usize = 10_000;
const MAX_ARRANGED_NOTES: usize = 1_000_000;

pub(crate) struct ResolvedArrangement {
    pub(crate) notes: Vec<ScheduledNote>,
    pub(crate) arrangement: Option<PreparedArrangement>,
    pub(crate) end_frame: Option<i64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedArrangementVisit {
    section_id: SectionId,
    visit_index: usize,
    start_frame: i64,
    end_frame: i64,
}

impl PreparedArrangementVisit {
    pub fn section_id(&self) -> &SectionId {
        &self.section_id
    }

    pub const fn visit_index(&self) -> usize {
        self.visit_index
    }

    pub const fn start_frame(&self) -> i64 {
        self.start_frame
    }

    pub const fn end_frame(&self) -> i64 {
        self.end_frame
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedArrangement {
    id: ArrangementId,
    route: String,
    visits: Vec<PreparedArrangementVisit>,
}

impl PreparedArrangement {
    pub fn id(&self) -> &ArrangementId {
        &self.id
    }

    pub fn route(&self) -> &str {
        &self.route
    }

    pub fn visits(&self) -> &[PreparedArrangementVisit] {
        &self.visits
    }
}

pub(crate) fn resolve(
    document: &ProjectDocument,
    clocks: &ClockTable,
    scheduled: Vec<ScheduledNote>,
    requested_route: Option<&str>,
) -> Result<ResolvedArrangement, ScheduleError> {
    let Some(graph) = &document.arrangement else {
        if let Some(route) = requested_route {
            return Err(ScheduleError::RouteWithoutArrangement(route.to_owned()));
        }
        return Ok(ResolvedArrangement {
            notes: scheduled,
            arrangement: None,
            end_frame: None,
        });
    };
    let route = requested_route.unwrap_or(graph.default_route());
    validate_selected_route(graph, route)?;
    let visits = resolve_visits(graph, clocks, route)?;
    let end_frame = visits.last().map(PreparedArrangementVisit::end_frame);
    let notes = arrange_notes(graph, &visits, &scheduled)?;
    Ok(ResolvedArrangement {
        notes,
        arrangement: Some(PreparedArrangement {
            id: graph.id().clone(),
            route: route.to_owned(),
            visits,
        }),
        end_frame,
    })
}

fn validate_selected_route(graph: &ArrangementGraph, route: &str) -> Result<(), ScheduleError> {
    let labels = graph
        .transitions()
        .iter()
        .filter_map(|transition| {
            if let ArrangementTransitionKind::Route(route) = transition.kind() {
                Some(route.as_str())
            } else {
                None
            }
        })
        .collect::<HashSet<_>>();
    if labels.is_empty() {
        if route == graph.default_route() {
            return Ok(());
        }
    } else if labels.contains(route) {
        return Ok(());
    }
    Err(ScheduleError::UnknownArrangementRoute {
        arrangement_id: graph.id().clone(),
        route: route.to_owned(),
    })
}

fn resolve_visits(
    graph: &ArrangementGraph,
    clocks: &ClockTable,
    route: &str,
) -> Result<Vec<PreparedArrangementVisit>, ScheduleError> {
    let sections = graph
        .sections()
        .iter()
        .map(|section| (section.id().as_str(), section))
        .collect::<HashMap<_, _>>();
    let mut visits = Vec::new();
    let mut repeat_counts = HashMap::<&str, u32>::new();
    let mut current = graph.start();
    let mut cursor = 0i64;

    loop {
        if visits.len() >= MAX_ARRANGEMENT_VISITS {
            return Err(ScheduleError::TooManyArrangementVisits {
                maximum: MAX_ARRANGEMENT_VISITS,
            });
        }
        let section = sections
            .get(current.as_str())
            .copied()
            .ok_or_else(|| ScheduleError::MissingArrangementSection(current.clone()))?;
        let exact_duration = clocks.duration_in_frames(
            graph.clock(),
            MusicalDuration::new(section.duration_beats(), TimeUnit::Beats)
                .expect("domain validation guarantees a positive section duration"),
        )?;
        let duration = round_frame(exact_duration).map_err(|source| {
            ScheduleError::ArrangementFrameBoundary {
                section_id: section.id().clone(),
                source,
            }
        })?;
        if duration <= 0 {
            return Err(ScheduleError::ArrangementSectionBelowOneFrame {
                section_id: section.id().clone(),
            });
        }
        let end_frame = cursor
            .checked_add(duration)
            .ok_or(ScheduleError::ArrangementTimelineOverflow)?;
        visits.push(PreparedArrangementVisit {
            section_id: section.id().clone(),
            visit_index: visits.len(),
            start_frame: cursor,
            end_frame,
        });
        cursor = end_frame;

        let transitions = graph
            .transitions()
            .iter()
            .filter(|transition| transition.source() == section.id())
            .collect::<Vec<_>>();
        let next = transitions
            .iter()
            .find(|transition| {
                matches!(
                    transition.kind(),
                    ArrangementTransitionKind::Route(candidate) if candidate == route
                )
            })
            .map(|transition| transition.destination())
            .or_else(|| {
                transitions.iter().find_map(|transition| {
                    let ArrangementTransitionKind::Repeat { times } = transition.kind() else {
                        return None;
                    };
                    let count = repeat_counts.entry(section.id().as_str()).or_default();
                    if *count < *times {
                        *count += 1;
                        Some(transition.destination())
                    } else {
                        None
                    }
                })
            })
            .or_else(|| {
                transitions
                    .iter()
                    .find(|transition| {
                        matches!(transition.kind(), ArrangementTransitionKind::Always)
                    })
                    .map(|transition| transition.destination())
            });
        let Some(next) = next else {
            break;
        };
        current = next;
    }
    Ok(visits)
}

fn arrange_notes(
    graph: &ArrangementGraph,
    visits: &[PreparedArrangementVisit],
    source: &[ScheduledNote],
) -> Result<Vec<ScheduledNote>, ScheduleError> {
    let sections = graph
        .sections()
        .iter()
        .map(|section| (section.id().as_str(), section))
        .collect::<HashMap<_, _>>();
    let mut notes = Vec::new();
    for visit in visits {
        let section = sections
            .get(visit.section_id().as_str())
            .copied()
            .ok_or_else(|| ScheduleError::MissingArrangementSection(visit.section_id().clone()))?;
        let duration = visit.end_frame() - visit.start_frame();
        for note in source {
            if !section
                .tracks()
                .iter()
                .any(|track| track == note.track_id())
                || note.start_frame() < 0
                || note.start_frame() >= duration
            {
                continue;
            }
            if notes.len() >= MAX_ARRANGED_NOTES {
                return Err(ScheduleError::TooManyEvents);
            }
            let mut arranged = note.clone();
            arranged.start_frame = visit
                .start_frame()
                .checked_add(note.start_frame())
                .ok_or(ScheduleError::ArrangementTimelineOverflow)?;
            let local_end = note.end_frame().min(duration);
            arranged.end_frame = visit
                .start_frame()
                .checked_add(local_end)
                .ok_or(ScheduleError::ArrangementTimelineOverflow)?;
            if arranged.end_frame <= arranged.start_frame {
                continue;
            }
            arranged.arrangement_visit = Some(visit.visit_index());
            notes.push(arranged);
        }
    }
    Ok(notes)
}
