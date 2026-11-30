//! Source-preserving piano roll and route timeline. No UI-owned musical state.
use super::transport::Transport;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use mcore_application::{ApplicationCommand as C, EditingSession};
use mcore_domain::{EventOrigin, PerformanceGesture, Pitch, Rational, TimeUnit};
use mcore_language::Declaration;
use mcore_scheduler::ExecutionSnapshot;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub enum Action {
    Commands(u64, Vec<C>),
    Append(u64, String),
    Source(String),
}
fn q(n: i64, d: u64) -> Rational {
    Rational::new(n, d).expect("nonzero grid")
}
pub fn parse_exact(s: &str) -> Option<Rational> {
    let (n, d) = s.trim().split_once('/').unwrap_or((s.trim(), "1"));
    Rational::new(n.trim().parse().ok()?, d.trim().parse().ok()?).ok()
}
pub fn local(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, name)| name)
}
pub fn identifier(s: &str) -> bool {
    let mut c = s.chars();
    c.next()
        .is_some_and(|x| x.is_ascii_alphabetic() || x == '_')
        && c.all(|x| x.is_ascii_alphanumeric() || matches!(x, '-' | '_'))
        && s.len() <= 80
}
fn snap(value: f64, denominator: u64) -> Rational {
    q((value * denominator as f64).round() as i64, denominator)
}

#[derive(Clone)]
struct Note {
    id: String,
    position: Rational,
    duration: Rational,
    degree: i64,
    velocity: Rational,
    pan: Rational,
    editable: bool,
    performance: PerformanceGesture,
}
impl Note {
    fn add(&self, track: &str, position: Rational) -> C {
        C::AddEvent {
            track_id: track.into(),
            position,
            duration: self.duration,
            degree: self.degree,
            velocity: self.velocity,
            pan: self.pan,
            source_event: Some(self.id.clone()),
            performance: self.performance,
        }
    }
}
#[derive(Default)]
struct Roll {
    revision: Option<u64>,
    track: String,
    notes: Vec<Note>,
    end_prefix: Vec<f64>,
    ids: BTreeMap<String, usize>,
    unsupported: usize,
    tuning: String,
    clock: String,
    steps: usize,
}
impl Roll {
    fn rebuild(&mut self, session: &EditingSession, track: &str) {
        let Some((revision, loaded)) = session.valid() else {
            return;
        };
        if self.revision == Some(revision) && self.track == track {
            return;
        }
        *self = Self {
            revision: Some(revision),
            track: track.into(),
            ..Default::default()
        };
        let doc = loaded.document();
        let Some(t) = doc.tracks.iter().find(|t| t.id().as_str() == track) else {
            return;
        };
        self.clock = t.default_clock().as_str().into();
        if let Some(decl) = loaded.syntax().declarations().iter().find_map(|d| match d {
            Declaration::Track(t) if t.name.text == local(track) => Some(t),
            _ => None,
        }) {
            if let Some(tuning) = &decl.tuning {
                self.tuning = format!("tuning:{}", tuning.text);
            }
        }
        for note in t.notes() {
            if let Pitch::Degree { tuning, degree } = note.pitch() {
                if self.tuning.is_empty() {
                    self.tuning = tuning.as_str().into();
                }
                if tuning.as_str() == self.tuning
                    && note.start().unit() == TimeUnit::Beats
                    && note.duration().unit() == TimeUnit::Beats
                    && note.start().clock() == t.default_clock()
                {
                    self.notes.push(Note {
                        id: note.id().as_str().into(),
                        position: note.start().value(),
                        duration: note.duration().value(),
                        degree: *degree,
                        velocity: note.velocity().get(),
                        pan: note.pan().get(),
                        editable: matches!(note.origin(), EventOrigin::Materialized { .. }),
                        performance: note.performance(),
                    });
                    continue;
                }
            }
            self.unsupported += 1;
        }
        self.steps = doc
            .tunings
            .iter()
            .find(|t| t.id().as_str() == self.tuning)
            .map_or(0, |t| t.steps().len());
        self.notes
            .sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));
        self.ids = self
            .notes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.clone(), i))
            .collect();
        let mut end = f64::NEG_INFINITY;
        self.end_prefix = self
            .notes
            .iter()
            .map(|n| {
                end = end.max(n.position.to_f64() + n.duration.to_f64());
                end
            })
            .collect();
    }
    fn visible(&self, left: f64, right: f64) -> &[Note] {
        let a = self.end_prefix.partition_point(|x| *x < left);
        let b = self.notes.partition_point(|n| n.position.to_f64() <= right);
        &self.notes[a.min(b)..b]
    }
}
struct Gesture {
    revision: u64,
    notes: Vec<Note>,
    resize: bool,
    origin: Pos2,
    delta: Vec2,
}
pub struct Piano {
    pub track: String,
    roll: Roll,
    selection: BTreeSet<String>,
    gesture: Option<Gesture>,
    left: f64,
    top: i64,
    ppb: f32,
    row: f32,
    denominator: u64,
    snap_on: bool,
    duration: String,
    position: String,
    degree: i64,
    velocity: String,
    pan: String,
    clipboard: Vec<Note>,
    clipboard_tuning: String,
    status: String,
    new_name: String,
    new_clock: String,
    new_tuning: String,
    new_instrument: String,
    new_bus: String,
}
impl Default for Piano {
    fn default() -> Self {
        Self {
            track: String::new(),
            roll: Roll::default(),
            selection: BTreeSet::new(),
            gesture: None,
            left: 0.0,
            top: 24,
            ppb: 120.0,
            row: 19.0,
            denominator: 4,
            snap_on: true,
            duration: "1/4".into(),
            position: "0".into(),
            degree: 0,
            velocity: "4/5".into(),
            pan: "0".into(),
            clipboard: Vec::new(),
            clipboard_tuning: String::new(),
            status: String::new(),
            new_name: "notes".into(),
            new_clock: String::new(),
            new_tuning: String::new(),
            new_instrument: String::new(),
            new_bus: String::new(),
        }
    }
}
fn combo(ui: &mut egui::Ui, id: &str, value: &mut String, choices: &[String]) {
    if !choices.contains(value) {
        *value = choices.first().cloned().unwrap_or_default();
    }
    egui::ComboBox::from_id_salt(id)
        .selected_text(if value.is_empty() {
            "—"
        } else {
            value.as_str()
        })
        .show_ui(ui, |ui| {
            for choice in choices {
                ui.selectable_value(value, choice.clone(), choice);
            }
        });
}
impl Piano {
    pub fn select_track(&mut self, id: String) {
        if self.track != id {
            self.track = id;
            self.selection.clear();
            self.gesture = None;
            self.left = 0.0;
            self.roll.revision = None;
        }
    }
    fn chosen(&self) -> Vec<Note> {
        self.selection
            .iter()
            .filter_map(|id| self.roll.ids.get(id).map(|i| self.roll.notes[*i].clone()))
            .collect()
    }
    fn selected_editable(&self) -> bool {
        !self.selection.is_empty()
            && self.selection.iter().all(|id| {
                self.roll
                    .ids
                    .get(id)
                    .is_some_and(|i| self.roll.notes[*i].editable)
            })
    }
    fn select_note(&mut self, note: &Note, additive: bool) {
        if !additive {
            self.selection.clear();
        }
        if self.selection.len() < 256 {
            self.selection.insert(note.id.clone());
        }
        self.position = note.position.to_string();
        self.duration = note.duration.to_string();
        self.degree = note.degree;
        self.velocity = note.velocity.to_string();
        self.pan = note.pan.to_string();
    }
    fn denominator(&self) -> u64 {
        if self.snap_on { self.denominator } else { 4096 }
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, session: &EditingSession) -> Option<Action> {
        let Some((revision, loaded)) = session.valid() else {
            ui.label("No valid score");
            return None;
        };
        let current = revision == session.revision();
        let doc = loaded.document();
        let tracks: Vec<_> = doc
            .tracks
            .iter()
            .map(|t| t.id().as_str().to_owned())
            .collect();
        let old = self.track.clone();
        ui.horizontal_wrapped(|ui| {
            ui.label("Track");
            combo(ui, "roll-track", &mut self.track, &tracks);
        });
        if old != self.track {
            let new = std::mem::replace(&mut self.track, old);
            self.select_track(new);
        }
        let mut action = None;
        ui.collapsing("New explicit-event track", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.text_edit_singleline(&mut self.new_name);
                combo(
                    ui,
                    "new-clock",
                    &mut self.new_clock,
                    &doc.clocks
                        .iter()
                        .map(|c| c.id().as_str().to_owned())
                        .collect::<Vec<_>>(),
                );
                combo(
                    ui,
                    "new-tuning",
                    &mut self.new_tuning,
                    &doc.tunings
                        .iter()
                        .map(|t| t.id().as_str().to_owned())
                        .collect::<Vec<_>>(),
                );
                combo(
                    ui,
                    "new-inst",
                    &mut self.new_instrument,
                    &doc.instruments
                        .iter()
                        .map(|i| i.id().as_str().to_owned())
                        .collect::<Vec<_>>(),
                );
                combo(
                    ui,
                    "new-bus",
                    &mut self.new_bus,
                    &doc.buses
                        .iter()
                        .map(|b| b.id().as_str().to_owned())
                        .collect::<Vec<_>>(),
                );
                if ui
                    .add_enabled(
                        current
                            && identifier(&self.new_name)
                            && !self.new_clock.is_empty()
                            && !self.new_tuning.is_empty()
                            && !self.new_instrument.is_empty()
                            && !self.new_bus.is_empty(),
                        egui::Button::new("Create"),
                    )
                    .clicked()
                {
                    action = Some(Action::Append(
                        revision,
                        format!(
                            "track {}(clock: {}, tuning: {}, instrument: {}) -> {} {{\n}}",
                            self.new_name,
                            local(&self.new_clock),
                            local(&self.new_tuning),
                            local(&self.new_instrument),
                            local(&self.new_bus)
                        ),
                    ));
                }
            });
        });
        if self.track.is_empty() {
            ui.label("No tracks");
            return action;
        }
        self.roll.rebuild(session, &self.track);
        self.selection.retain(|id| self.roll.ids.contains_key(id));
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{} · {} · {} steps/period · local beats",
                self.roll.clock, self.roll.tuning, self.roll.steps
            ));
            if !current {
                ui.colored_label(Color32::YELLOW, "Stale / read-only");
            }
            if ui.button("Source").clicked() {
                action = Some(Action::Source(self.track.clone()));
            }
            if ui
                .add_enabled(current, egui::Button::new("Materialize copy"))
                .clicked()
            {
                action = Some(Action::Commands(
                    revision,
                    vec![C::MaterializeTrack {
                        track_id: self.track.clone(),
                    }],
                ));
            }
        });
        if self.roll.unsupported > 0 {
            ui.label(format!(
                "{} notes outside this degree / beat view; preserved in DSL",
                self.roll.unsupported
            ));
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Beat offset");
            ui.add(
                egui::DragValue::new(&mut self.left)
                    .range(0.0..=1_000_000.0)
                    .speed(0.25),
            );
            ui.label("Top degree");
            ui.add(egui::DragValue::new(&mut self.top).range(-100_000..=100_000));
            ui.add(egui::Slider::new(&mut self.ppb, 24.0..=600.0).text("px/beat"));
            ui.add(egui::Slider::new(&mut self.row, 12.0..=38.0).text("row"));
            ui.checkbox(&mut self.snap_on, "Snap");
            ui.add(
                egui::DragValue::new(&mut self.denominator)
                    .range(1..=96)
                    .prefix("1/"),
            );
        });
        ui.label("Click/select · Ctrl+click add (max 256) · drag move · right edge resize · double-click blank adds explicit note. Gray = procedural.");
        let (outer, response) = ui.allocate_exact_size(
            Vec2::new(
                ui.available_width().max(120.0),
                (ui.available_height() - 110.0).max(200.0),
            ),
            Sense::click_and_drag(),
        );
        let painter = ui.painter_at(outer);
        let grid = Rect::from_min_max(
            Pos2::new(outer.left() + 64.0, outer.top() + 18.0),
            outer.max,
        );
        let right = self.left + f64::from(grid.width() / self.ppb);
        let rows = (grid.height() / self.row).ceil() as i64;
        painter.rect_filled(outer, 0.0, Color32::from_rgb(17, 22, 30));
        for row in 0..rows {
            let y = grid.top() + row as f32 * self.row;
            let deg = self.top - row;
            let accent = self.roll.steps > 0 && deg.rem_euclid(self.roll.steps as i64) == 0;
            if accent {
                painter.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(outer.left(), y),
                        Vec2::new(outer.width(), self.row),
                    ),
                    0.0,
                    Color32::from_rgb(35, 43, 54),
                );
            }
            painter.line_segment(
                [Pos2::new(grid.left(), y), Pos2::new(grid.right(), y)],
                Stroke::new(0.5_f32, Color32::from_gray(60)),
            );
            painter.text(
                Pos2::new(outer.left() + 5.0, y + self.row / 2.0),
                egui::Align2::LEFT_CENTER,
                deg,
                egui::FontId::monospace(11.0),
                Color32::GRAY,
            );
        }
        let den = if self.snap_on && self.ppb / self.denominator as f32 >= 6.0 {
            self.denominator
        } else {
            1
        };
        let from_tick = (self.left * den as f64).floor() as i64;
        let to_tick = (right * den as f64).ceil() as i64;
        for tick in from_tick..=to_tick.min(from_tick + 3000) {
            let x = grid.left() + ((tick as f64 / den as f64 - self.left) as f32) * self.ppb;
            if x < grid.left() || x > grid.right() {
                continue;
            }
            let major = tick.rem_euclid(den as i64) == 0;
            painter.line_segment(
                [Pos2::new(x, grid.top()), Pos2::new(x, grid.bottom())],
                Stroke::new(
                    if major { 1.0_f32 } else { 0.5_f32 },
                    Color32::from_gray(if major { 100 } else { 45 }),
                ),
            );
            if major {
                painter.text(
                    Pos2::new(x + 2.0, outer.top()),
                    egui::Align2::LEFT_TOP,
                    format!("{}", tick / den as i64),
                    egui::FontId::monospace(10.0),
                    Color32::GRAY,
                );
            }
        }
        let rect_for = |n: &Note| {
            let x = grid.left() + ((n.position.to_f64() - self.left) as f32) * self.ppb;
            let y = grid.top() + self.top.saturating_sub(n.degree) as f32 * self.row;
            Rect::from_min_size(
                Pos2::new(x, y + 1.0),
                Vec2::new(
                    (n.duration.to_f64() as f32 * self.ppb).max(2.0),
                    self.row - 2.0,
                ),
            )
        };
        let mut hit = None;
        let pointer = response.interact_pointer_pos();
        let pointer_start = if response.drag_started() {
            ui.input(|i| i.pointer.press_origin()).or(pointer)
        } else {
            pointer
        };
        let mut drawn = 0;
        for note in self.roll.visible(self.left, right) {
            let rect = rect_for(note);
            if !rect.intersects(grid) {
                continue;
            }
            drawn += 1;
            if drawn > 8000 {
                break;
            }
            let selected = self.selection.contains(&note.id);
            let color = if selected {
                Color32::from_rgb(210, 163, 80)
            } else if note.editable {
                Color32::from_rgb(65, 135, 180)
            } else {
                Color32::from_gray(95)
            };
            painter.rect_filled(rect.intersect(grid), 2.0, color);
            if note.editable && rect.right() < grid.right() {
                painter.line_segment(
                    [
                        Pos2::new(rect.right() - 3.0, rect.top()),
                        Pos2::new(rect.right() - 3.0, rect.bottom()),
                    ],
                    Stroke::new(1.0_f32, Color32::BLACK),
                );
            }
            if pointer_start.is_some_and(|p| grid.contains(p) && rect.contains(p)) {
                hit = Some((note.clone(), pointer_start.unwrap().x >= rect.right() - 6.0));
            }
        }
        if let Some(g) = &mut self.gesture {
            if let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
                g.delta = p - g.origin;
            }
        }
        let delta = self.gesture.as_ref().map_or(Vec2::ZERO, |g| g.delta);
        let drag_time = snap(f64::from(delta.x / self.ppb), self.denominator());
        let drag_degree = (-delta.y / self.row).round() as i64;
        if let Some(g) = &self.gesture {
            for note in &g.notes {
                let mut ghost = note.clone();
                if g.resize {
                    ghost.duration = note
                        .duration
                        .checked_add(drag_time)
                        .unwrap_or(note.duration);
                } else {
                    ghost.position = note
                        .position
                        .checked_add(drag_time)
                        .unwrap_or(note.position);
                    ghost.degree = note.degree.saturating_add(drag_degree);
                }
                if ghost.duration.is_positive() {
                    let r = rect_for(&ghost).intersect(grid);
                    if r.is_positive() {
                        painter.rect_filled(
                            r,
                            2.0,
                            Color32::from_rgba_unmultiplied(230, 200, 100, 130),
                        );
                    }
                }
            }
        }
        if response.drag_started() && current {
            if let Some((note, resize)) = &hit {
                if !self.selection.contains(&note.id) {
                    self.select_note(note, ui.input(|i| i.modifiers.command));
                }
                if self.selected_editable() {
                    self.gesture = Some(Gesture {
                        revision,
                        notes: self.chosen(),
                        resize: *resize,
                        origin: pointer_start.unwrap_or(Pos2::ZERO),
                        delta: Vec2::ZERO,
                    });
                }
            }
        }
        if response.drag_stopped() {
            if let Some(g) = self.gesture.take() {
                let mut commands = Vec::new();
                let mut valid = current && g.revision == revision;
                for note in g.notes {
                    if g.resize {
                        if let Ok(duration) = note.duration.checked_add(drag_time) {
                            if duration.is_positive() {
                                commands.push(C::SetEventDuration {
                                    event_id: note.id,
                                    duration,
                                });
                            } else {
                                valid = false;
                            }
                        } else {
                            valid = false;
                        }
                    } else if let Ok(position) = note.position.checked_add(drag_time) {
                        if position.is_negative() {
                            valid = false;
                        } else {
                            commands.push(C::SetEventPosition {
                                event_id: note.id.clone(),
                                position,
                            });
                            commands.push(C::SetEventDegree {
                                event_id: note.id,
                                degree: note.degree.saturating_add(drag_degree),
                            });
                        }
                    } else {
                        valid = false;
                    }
                }
                if valid
                    && !commands.is_empty()
                    && (drag_time != Rational::ZERO || drag_degree != 0)
                {
                    action = Some(Action::Commands(g.revision, commands));
                } else if !valid {
                    self.status = "Gesture rejected: stale or invalid geometry".into();
                }
            }
        } else if response.clicked() || response.double_clicked() {
            if let Some((note, _)) = hit {
                self.select_note(&note, ui.input(|i| i.modifiers.command));
            } else if let Some(p) = pointer.filter(|p| grid.contains(*p)) {
                self.selection.clear();
                if response.double_clicked() && current {
                    let position = snap(
                        self.left + f64::from((p.x - grid.left()) / self.ppb),
                        self.denominator(),
                    );
                    let degree = self.top - ((p.y - grid.top()) / self.row).floor() as i64;
                    if let Some(duration) = parse_exact(&self.duration) {
                        action = Some(Action::Commands(
                            revision,
                            vec![C::AddEvent {
                                track_id: self.track.clone(),
                                position,
                                duration,
                                degree,
                                velocity: parse_exact(&self.velocity).unwrap_or(q(4, 5)),
                                pan: parse_exact(&self.pan).unwrap_or(Rational::ZERO),
                                source_event: None,
                                performance: PerformanceGesture::DEFAULT,
                            }],
                        ));
                    }
                }
            }
        }
        if drawn > 8000 {
            ui.label("Dense viewport: only first 8000 visible notes drawn; zoom in");
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{} selected", self.selection.len()));
            if ui
                .add_enabled(!self.selection.is_empty(), egui::Button::new("Copy"))
                .clicked()
            {
                self.clipboard = self.chosen();
                self.clipboard_tuning = self.roll.tuning.clone();
            }
            if ui
                .add_enabled(
                    current
                        && !self.clipboard.is_empty()
                        && self.clipboard_tuning == self.roll.tuning,
                    egui::Button::new("Paste at offset"),
                )
                .clicked()
            {
                let start = self.clipboard.iter().map(|n| n.position).min().unwrap();
                let target = snap(self.left, self.denominator());
                let commands: Option<Vec<_>> = self
                    .clipboard
                    .iter()
                    .map(|n| {
                        n.position
                            .checked_sub(start)
                            .ok()?
                            .checked_add(target)
                            .ok()
                            .map(|p| n.add(&self.track, p))
                    })
                    .collect();
                if let Some(commands) = commands {
                    action = Some(Action::Commands(revision, commands));
                }
            }
            if ui
                .add_enabled(
                    current && self.selected_editable(),
                    egui::Button::new("Duplicate +1 beat"),
                )
                .clicked()
            {
                let commands: Option<Vec<_>> = self
                    .chosen()
                    .iter()
                    .map(|n| {
                        n.position
                            .checked_add(Rational::ONE)
                            .ok()
                            .map(|p| n.add(&self.track, p))
                    })
                    .collect();
                if let Some(c) = commands {
                    action = Some(Action::Commands(revision, c));
                }
            }
            if ui
                .add_enabled(
                    current && self.selected_editable(),
                    egui::Button::new("Delete"),
                )
                .clicked()
            {
                action = Some(Action::Commands(
                    revision,
                    self.chosen()
                        .into_iter()
                        .map(|n| C::DeleteEvent { event_id: n.id })
                        .collect(),
                ));
            }
            for step in [-1, 1] {
                if ui
                    .add_enabled(
                        current && self.selected_editable(),
                        egui::Button::new(format!("Transpose {step:+}")),
                    )
                    .clicked()
                {
                    action = Some(Action::Commands(
                        revision,
                        self.chosen()
                            .into_iter()
                            .map(|n| C::SetEventDegree {
                                event_id: n.id,
                                degree: n.degree.saturating_add(step),
                            })
                            .collect(),
                    ));
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("At");
            ui.add(egui::TextEdit::singleline(&mut self.position).desired_width(62.0));
            ui.label("Duration");
            ui.add(egui::TextEdit::singleline(&mut self.duration).desired_width(62.0));
            ui.label("Degree");
            ui.add(egui::DragValue::new(&mut self.degree));
            ui.label("Velocity");
            ui.add(egui::TextEdit::singleline(&mut self.velocity).desired_width(62.0));
            ui.label("Pan");
            ui.add(egui::TextEdit::singleline(&mut self.pan).desired_width(62.0));
            if ui
                .add_enabled(
                    current && self.selected_editable(),
                    egui::Button::new("Set exact"),
                )
                .clicked()
            {
                if let (Some(position), Some(duration), Some(velocity), Some(pan)) = (
                    parse_exact(&self.position),
                    parse_exact(&self.duration),
                    parse_exact(&self.velocity),
                    parse_exact(&self.pan),
                ) {
                    let mut commands = Vec::new();
                    for n in self.chosen() {
                        if self.selection.len() == 1 {
                            commands.push(C::SetEventPosition {
                                event_id: n.id.clone(),
                                position,
                            });
                            commands.push(C::SetEventDegree {
                                event_id: n.id.clone(),
                                degree: self.degree,
                            });
                        }
                        commands.extend([
                            C::SetEventDuration {
                                event_id: n.id.clone(),
                                duration,
                            },
                            C::SetEventVelocity {
                                event_id: n.id.clone(),
                                velocity,
                            },
                            C::SetEventPan {
                                event_id: n.id,
                                pan,
                            },
                        ]);
                    }
                    action = Some(Action::Commands(revision, commands));
                } else {
                    self.status = "Use exact integer or fraction".into();
                }
            }
        });
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
        action
    }
}

#[derive(Clone)]
struct TimelineNote {
    start: i64,
    end: i64,
    hz: f64,
    id: String,
}
#[derive(Default)]
struct TimelineTrack {
    notes: Vec<TimelineNote>,
    end_prefix: Vec<i64>,
}
#[derive(Default)]
pub struct Timeline {
    snapshot: Option<Arc<ExecutionSnapshot>>,
    tracks: BTreeMap<String, TimelineTrack>,
    start: f64,
    zoom: f32,
}
impl Timeline {
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        session: &EditingSession,
        transport: &mut Transport,
        piano: &mut Piano,
    ) {
        let Some(prepared) = transport.prepared.as_ref() else {
            ui.label("Waiting for prepared route geometry");
            return;
        };
        let snapshot = &prepared.snapshot;
        if self
            .snapshot
            .as_ref()
            .is_none_or(|s| !Arc::ptr_eq(s, snapshot))
        {
            self.tracks.clear();
            self.snapshot = Some(snapshot.clone());
            for n in snapshot.notes() {
                self.tracks
                    .entry(n.track_id().as_str().into())
                    .or_default()
                    .notes
                    .push(TimelineNote {
                        start: n.start_frame(),
                        end: n.end_frame(),
                        hz: n.frequency_hz(),
                        id: n.event_id().as_str().into(),
                    });
            }
            for track in self.tracks.values_mut() {
                track.notes.sort_by_key(|n| n.start);
                let mut end = i64::MIN;
                track.end_prefix = track
                    .notes
                    .iter()
                    .map(|n| {
                        end = end.max(n.end);
                        end
                    })
                    .collect();
            }
        }
        if self.zoom == 0.0 {
            self.zoom = 100.0;
        }
        let rate = f64::from(snapshot.sample_rate().get());
        ui.label(format!(
            "Prepared route r{} · {} Hz · seconds · {}",
            prepared.revision(),
            snapshot.sample_rate().get(),
            if transport.ready(session) {
                "current"
            } else {
                "stale"
            }
        ));
        if transport.monitor.solo.is_some() {
            ui.label("Audition geometry can omit unsoloed inputs");
        }
        ui.horizontal(|ui| {
            ui.label("Offset s");
            ui.add(
                egui::DragValue::new(&mut self.start)
                    .range(0.0..=86_400.0)
                    .speed(0.1),
            );
            ui.add(egui::Slider::new(&mut self.zoom, 20.0..=500.0).text("px/s"));
        });
        let playhead = transport.position();
        let mut seek = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let width = ui.available_width().max(160.0);
            let label_width = 140.0;
            let height = 30.0 + 30.0 * self.tracks.len() as f32;
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(width, height.max(80.0)), Sense::click());
            let painter = ui.painter_at(rect);
            let x0 = rect.left() + label_width;
            let to_x = |frame: i64| x0 + ((frame as f64 / rate - self.start) as f32) * self.zoom;
            let left = (self.start * rate) as i64;
            let right = ((self.start + f64::from((width - label_width) / self.zoom)) * rate) as i64;
            painter.rect_filled(rect, 0.0, Color32::from_rgb(17, 22, 30));
            if let Some(arr) = snapshot.arrangement() {
                for visit in arr.visits() {
                    if visit.end_frame() < left || visit.start_frame() > right {
                        continue;
                    }
                    let r = Rect::from_min_max(
                        Pos2::new(to_x(visit.start_frame()).max(x0), rect.top()),
                        Pos2::new(to_x(visit.end_frame()).min(rect.right()), rect.top() + 25.0),
                    );
                    if r.is_positive() {
                        painter.rect_filled(r, 2.0, Color32::from_rgb(62, 73, 92));
                        painter.text(
                            r.left_top() + Vec2::new(2.0, 2.0),
                            egui::Align2::LEFT_TOP,
                            format!(
                                "{} #{}",
                                local(visit.section_id().as_str()),
                                visit.visit_index()
                            ),
                            egui::FontId::monospace(10.0),
                            Color32::WHITE,
                        );
                    }
                }
            }
            for (i, (name, track)) in self.tracks.iter().enumerate() {
                let y = rect.top() + 30.0 + i as f32 * 30.0;
                let label =
                    Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(label_width, 29.0));
                painter.rect_filled(
                    label,
                    1.0,
                    if piano.track == *name {
                        Color32::from_rgb(48, 80, 110)
                    } else {
                        Color32::from_gray(40)
                    },
                );
                painter.text(
                    label.left_center() + Vec2::new(3.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    local(name),
                    egui::FontId::monospace(12.0),
                    Color32::WHITE,
                );
                if response.clicked()
                    && response
                        .interact_pointer_pos()
                        .is_some_and(|p| label.contains(p))
                {
                    piano.select_track(name.clone());
                }
                let a = track.end_prefix.partition_point(|n| *n < left);
                let b = track.notes.partition_point(|n| n.start <= right);
                for n in track.notes[a.min(b)..b].iter().take(8000) {
                    let r = Rect::from_min_max(
                        Pos2::new(to_x(n.start).max(x0), y + 3.0),
                        Pos2::new(
                            to_x(n.end)
                                .min(rect.right())
                                .max(to_x(n.start).max(x0) + 1.0),
                            y + 25.0,
                        ),
                    );
                    painter.rect_filled(r, 1.0, Color32::from_rgb(52, 113, 152));
                    if response.hover_pos().is_some_and(|p| r.contains(p)) {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        painter.text(
                            r.left_top(),
                            egui::Align2::LEFT_BOTTOM,
                            format!("{} {:.2} Hz", n.id, n.hz),
                            egui::FontId::monospace(10.0),
                            Color32::WHITE,
                        );
                    }
                }
            }
            let px = x0 + ((playhead - self.start) as f32) * self.zoom;
            if px >= x0 && px <= rect.right() {
                painter.line_segment(
                    [Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())],
                    Stroke::new(1.0_f32, Color32::LIGHT_RED),
                );
            }
            if response.double_clicked() {
                if let Some(p) = response.interact_pointer_pos().filter(|p| p.x >= x0) {
                    seek = Some(self.start + f64::from((p.x - x0) / self.zoom));
                }
            }
        });
        if let Some(seconds) = seek {
            transport.seek_to(seconds);
        }
        ui.label("Click track header to select in Piano Roll. Double-click time to seek. Arrangement visits are projections, not copies.");
    }
}
