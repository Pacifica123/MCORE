use super::{
    mixer::Mixer,
    score::{Action, Piano, Timeline},
    transport::Transport,
};
use eframe::egui::{self, Color32, Key, Modifiers, RichText, TextEdit, TextStyle};
use mcore_application::{ApplicationCommand, EditingSession, SourceBuffers, ValidationResult};
use mcore_language::{
    Diagnostic, SyntaxTokenKind as K, TextSpan,
    ide::{self, SourceIndex, Symbol},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const EDIT_LIMIT: usize = 512 * 1024; // TextEdit lays out whole documents, not virtualized.
const DEBOUNCE: Duration = Duration::from_millis(250);

#[derive(Default)]
struct EditorCache {
    source: String,
    index: Option<SourceIndex>,
    lines: String,
}
impl EditorCache {
    fn update(&mut self, path: &Path, text: &str) {
        if self.index.is_some() && self.source == text {
            return;
        }
        self.source = text.to_owned();
        self.index = Some(ide::index(&path.display().to_string(), text));
        self.lines = (1..=text.bytes().filter(|b| *b == b'\n').count() + 1)
            .map(|i| format!("{i:>5}"))
            .collect::<Vec<_>>()
            .join("\n");
    }
}

pub struct Ide {
    session: Option<EditingSession>,
    transport: Transport,
    piano: Piano,
    timeline: Timeline,
    mixer: Mixer,
    pub recent: Vec<PathBuf>,
    pub message: String,
    tabs: Vec<PathBuf>,
    active: Option<PathBuf>,
    jump: Option<(PathBuf, TextSpan)>,
    cursor: usize,
    selection: TextSpan,
    cache: EditorCache,
    // Only cached sources from the last *current* validated import graph participate across files.
    global_symbols: Vec<(PathBuf, Symbol)>,
    indexed_revision: Option<u64>,
    std_sources: BTreeMap<PathBuf, String>,
    worker: Option<Receiver<ValidationResult>>,
    validate_at: Option<Instant>,
    last_conflict_check: Instant,
    conflicts: Vec<PathBuf>,
    search: String,
    replacement: String,
    line: String,
    complete_open: bool,
    help_filter: String,
    folded: BTreeMap<PathBuf, BTreeSet<usize>>,
    structural_gain: String,
    last_typing: Option<(PathBuf, Instant, u64)>,
    next_group: u64,
    confirm_reload: bool,
}

impl Ide {
    pub fn new(recent: Vec<PathBuf>) -> Self {
        Self {
            session: None,
            transport: Transport::default(),
            piano: Piano::default(),
            timeline: Timeline::default(),
            mixer: Mixer::default(),
            recent,
            message: "Open a project folder containing mcore.toml".into(),
            tabs: Vec::new(),
            active: None,
            jump: None,
            cursor: 0,
            selection: TextSpan::empty(0),
            cache: EditorCache::default(),
            global_symbols: Vec::new(),
            indexed_revision: None,
            std_sources: BTreeMap::new(),
            worker: None,
            validate_at: None,
            last_conflict_check: Instant::now(),
            conflicts: Vec::new(),
            search: String::new(),
            replacement: String::new(),
            line: String::new(),
            complete_open: false,
            help_filter: String::new(),
            folded: BTreeMap::new(),
            structural_gain: "1/2".into(),
            last_typing: None,
            next_group: 0,
            confirm_reload: false,
        }
    }
    pub fn title(&self) -> String {
        self.session
            .as_ref()
            .map_or_else(|| "No project".into(), |s| s.root().display().to_string())
    }
    pub fn status(&self) -> String {
        let Some(s) = &self.session else {
            return "No session".into();
        };
        let state = if s.checked_revision() != Some(s.revision()) {
            "pending"
        } else if s.valid().map(|v| v.0) == Some(s.revision()) {
            "valid"
        } else {
            "invalid"
        };
        format!(
            "draft r{} {state} | valid {} | audio {} | saved {} | {} conflict(s)",
            s.revision(),
            s.valid().map_or("—".into(), |v| format!("r{}", v.0)),
            s.audio_revision().map_or("—".into(), |r| format!("r{r}")),
            s.saved_revision()
                .map_or("mixed/dirty".into(), |v| format!("r{v}")),
            self.conflicts.len()
        )
    }
    pub fn pick(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Open MCORE project folder")
            .pick_folder()
        {
            self.open(path);
        }
    }
    pub fn reopen(&mut self) {
        if let Some(root) = self.session.as_ref().map(|s| s.root().to_path_buf()) {
            self.open(root);
        }
    }
    pub fn open(&mut self, path: PathBuf) {
        // Dirty drafts already have a durable journal. Switching never discards them.
        match EditingSession::open(&path) {
            Ok(session) => {
                let root = session.root().to_path_buf();
                let entry = session.entry().to_path_buf();
                self.recent.retain(|p| p != &root);
                self.recent.insert(0, root);
                self.recent.truncate(12);
                self.tabs = vec![entry.clone()];
                self.active = Some(entry);
                self.cursor = 0;
                self.selection = TextSpan::empty(0);
                self.cache = EditorCache::default();
                self.global_symbols.clear();
                self.std_sources.clear();
                self.indexed_revision = None;
                self.worker = None;
                self.validate_at = None;
                self.jump = None;
                self.folded.clear();
                self.last_typing = None;
                self.confirm_reload = false;
                self.conflicts.clear();
                self.transport.project_changed();
                self.piano = Piano::default();
                self.timeline = Timeline::default();
                self.mixer = Mixer::default();
                self.session = Some(session);
                self.rebuild_symbols();
                self.message = "Project opened; unsaved edits are recovered automatically".into();
            }
            Err(e) => self.message = format!("Open rejected: {e}"),
        }
    }
    fn text(&self, path: &Path) -> Option<&str> {
        self.session
            .as_ref()?
            .buffers()
            .get(path)
            .or_else(|| self.std_sources.get(path))
            .map(String::as_str)
    }
    fn select(&mut self, path: PathBuf, span: Option<TextSpan>) {
        if self.text(&path).is_none() {
            self.message = format!("Source unavailable: {}", path.display());
            return;
        }
        if !self.tabs.contains(&path) {
            self.tabs.push(path.clone());
        }
        if self.active.as_ref() != Some(&path) {
            self.cursor = 0;
            self.selection = TextSpan::empty(0);
        }
        self.active = Some(path.clone());
        self.complete_open = false;
        if let Some(span) = span {
            self.folded.remove(&path);
            self.jump = Some((path, span));
        }
    }
    fn label(&self, path: &Path) -> String {
        let label = self
            .session
            .as_ref()
            .and_then(|s| path.strip_prefix(s.root()).ok())
            .unwrap_or(path)
            .display()
            .to_string();
        let dirty = self.session.as_ref().is_some_and(|s| s.dirty(path));
        if dirty { format!("{label} *") } else { label }
    }
    pub fn save(&mut self, all: bool) {
        self.last_typing = None;
        let Some(session) = &mut self.session else {
            return;
        };
        if !all
            && self
                .active
                .as_ref()
                .is_some_and(|p| !session.buffers().contains_key(p))
        {
            self.message = "Standard library is read-only".into();
            return;
        }
        let path = if all { None } else { self.active.as_deref() };
        self.message = match session.save(path) {
            Ok(()) => "Saved requested source(s) — validation is independent".into(),
            Err(e) => format!("Save rejected/interrupted: {e}"),
        };
    }
    pub fn history(&mut self, redo: bool) {
        self.last_typing = None;
        let Some(session) = &mut self.session else {
            return;
        };
        match if redo { session.redo() } else { session.undo() } {
            Ok(()) => {
                self.complete_open = false;
                self.folded.clear();
                self.request_validation();
                self.message = if redo { "Redo" } else { "Undo" }.into();
            }
            Err(e) => self.message = e,
        }
    }
    fn change(&mut self, path: PathBuf, text: String) -> bool {
        self.last_typing = None;
        let Some(session) = &mut self.session else {
            return false;
        };
        let changes = SourceBuffers::from([(path.clone(), text)]);
        match session.replace(session.revision(), changes) {
            Ok(()) => {
                self.folded.remove(&path);
                self.request_validation();
                true
            }
            Err(e) => {
                self.message = format!("Edit rejected: {e}");
                false
            }
        }
    }
    fn typing(&mut self, path: PathBuf, text: String) -> bool {
        let Some(session) = &mut self.session else {
            return false;
        };
        let now = Instant::now();
        let group = self
            .last_typing
            .as_ref()
            .filter(|(previous, time, _)| {
                previous == &path && now.duration_since(*time) < Duration::from_millis(450)
            })
            .map(|(_, _, id)| *id)
            .unwrap_or_else(|| {
                self.next_group += 1;
                self.next_group
            });
        match session.type_text(session.revision(), path.clone(), text, group) {
            Ok(()) => {
                self.last_typing = Some((path.clone(), now, group));
                self.folded.remove(&path);
                self.request_validation();
                true
            }
            Err(e) => {
                self.message = format!("Edit rejected: {e}");
                false
            }
        }
    }
    pub fn request_validation(&mut self) {
        self.validate_at = Some(Instant::now());
    }
    fn rebuild_symbols(&mut self) {
        self.global_symbols.clear();
        let Some(session) = &self.session else {
            return;
        };
        for segment in session.resolved_sources() {
            let path = PathBuf::from(&segment.path);
            if !path.is_absolute() {
                self.std_sources
                    .insert(path.clone(), segment.original.clone());
            }
            for symbol in ide::index(&segment.path, &segment.original)
                .symbols
                .into_iter()
                .filter(|s| s.global)
            {
                self.global_symbols.push((path.clone(), symbol));
            }
        }
        self.indexed_revision = session.checked_revision();
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        if let Some(receiver) = &self.worker {
            match receiver.try_recv() {
                Ok(result) => {
                    self.worker = None;
                    if self
                        .session
                        .as_mut()
                        .is_some_and(|s| s.accept_validation(result))
                    {
                        self.rebuild_symbols();
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.message = "Validation worker terminated".into();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(30))
                }
            }
        }
        if let Some(session) = &self.session {
            if session.checked_revision() != Some(session.revision())
                && self.validate_at.is_none()
                && self.worker.is_none()
            {
                self.validate_at = Some(Instant::now());
            }
            if self.worker.is_none() && self.validate_at.is_some_and(|t| t.elapsed() >= DEBOUNCE) {
                let input = session.validation_input();
                let (tx, rx) = mpsc::sync_channel(1);
                let context = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(input.run());
                    context.request_repaint();
                });
                self.worker = Some(rx);
                self.validate_at = None;
            }
            if self.last_conflict_check.elapsed() >= Duration::from_secs(2) {
                self.conflicts = session.conflicts();
                self.last_conflict_check = Instant::now();
            }
        }
        if self.validate_at.is_some() {
            ctx.request_repaint_after(DEBOUNCE);
        }
        self.transport.tick(self.session.as_mut(), ctx);
        ctx.request_repaint_after(Duration::from_secs(2));
    }
    pub fn transport_toolbar(&mut self, ui: &mut egui::Ui) {
        self.transport.toolbar(ui, self.session.as_ref());
    }
    pub fn transport_panel(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| self.transport.panel(ui, self.session.as_ref()));
    }
    pub fn timeline_panel(&mut self, ui: &mut egui::Ui) {
        if let Some(session) = &self.session {
            self.timeline
                .ui(ui, session, &mut self.transport, &mut self.piano);
        } else {
            ui.label("No project");
        }
    }
    pub fn piano_panel(&mut self, ui: &mut egui::Ui) {
        let action = if let Some(session) = &self.session {
            self.piano.ui(ui, session)
        } else {
            ui.label("No project");
            None
        };
        self.workstation_action(action);
    }
    pub fn mixer_panel(&mut self, ui: &mut egui::Ui) {
        let action = if let Some(session) = &self.session {
            self.mixer.ui(ui, session, &mut self.transport)
        } else {
            ui.label("No project");
            None
        };
        self.workstation_action(action);
    }
    fn workstation_action(&mut self, action: Option<Action>) {
        let Some(action) = action else {
            return;
        };
        if let Action::Source(id) = &action {
            if id.ends_with(".mcore") {
                if let Some(path) = self.session.as_ref().map(|s| s.root().join(id)) {
                    self.select(path, None);
                }
            } else {
                let name = super::score::local(id);
                if let Some((path, span)) = self
                    .global_symbols
                    .iter()
                    .find(|(_, symbol)| symbol.name == name)
                    .map(|(p, s)| (p.clone(), s.span))
                {
                    self.select(path, Some(span));
                }
            }
            return;
        }
        let Some(session) = &mut self.session else {
            return;
        };
        let result = match action {
            Action::Commands(revision, commands) => session.structural_many(revision, commands),
            Action::Append(revision, source) => session.append_declaration(revision, &source),
            Action::Source(_) => unreachable!(),
        };
        self.last_typing = None;
        self.message = match result {
            Ok(()) => "Structural transaction committed".into(),
            Err(e) => format!("Edit rejected: {e}"),
        };
        self.folded.clear();
        self.rebuild_symbols();
    }
    pub fn project(&mut self, ui: &mut egui::Ui) {
        let Some(session) = &self.session else {
            if ui.button("Open project…").clicked() {
                self.pick();
            }
            return;
        };
        let paths: Vec<_> = session.buffers().keys().cloned().collect();
        let std_paths: Vec<_> = self.std_sources.keys().cloned().collect();
        ui.heading("Sources");
        let mut selected = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for path in paths {
                if ui
                    .selectable_label(self.active.as_ref() == Some(&path), self.label(&path))
                    .clicked()
                {
                    selected = Some(path);
                }
            }
            ui.separator();
            ui.label("Standard library · read-only");
            for path in std_paths {
                if ui
                    .selectable_label(self.active.as_ref() == Some(&path), self.label(&path))
                    .clicked()
                {
                    selected = Some(path);
                }
            }
            ui.separator();
            for path in &self.conflicts {
                ui.colored_label(
                    Color32::LIGHT_RED,
                    format!("External change: {}", self.label(path)),
                );
            }
        });
        if let Some(path) = selected {
            self.select(path, None);
        }
        if !self.conflicts.is_empty() {
            if ui.button("Reload disk / keep recovery backup…").clicked() {
                self.confirm_reload = true;
            }
            if self.confirm_reload {
                ui.label("Local draft will no longer be active; a recovery backup is retained.");
                if ui.button("Confirm reload").clicked() {
                    let result = self.session.as_ref().unwrap().archive_recovery();
                    match result {
                        Ok(backup) => {
                            self.reopen();
                            if let Some(path) = backup {
                                self.message = format!("Recovery backup: {}", path.display());
                            }
                        }
                        Err(e) => self.message = e,
                    }
                    self.confirm_reload = false;
                }
                if ui.button("Cancel").clicked() {
                    self.confirm_reload = false;
                }
            }
        }
    }
    pub fn problems(&mut self, ui: &mut egui::Ui) {
        let Some(session) = &self.session else {
            ui.label("No project");
            return;
        };
        let current = session.checked_revision() == Some(session.revision());
        let diagnostics = session.diagnostics().to_vec();
        if !current {
            ui.label("Validation pending; previous diagnostics are stale");
        } else if diagnostics.is_empty() {
            ui.label("No score / sidecar diagnostics");
        }
        let mut jump = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for d in diagnostics {
                let path = PathBuf::from(&d.range.path);
                let label = format!(
                    "{}:{}:{} [{}] {}",
                    self.label(&path),
                    d.range.start.line,
                    d.range.start.column,
                    d.code,
                    d.message
                );
                if ui
                    .add_enabled(
                        current,
                        egui::Button::new(RichText::new(label).color(Color32::LIGHT_RED)),
                    )
                    .clicked()
                {
                    jump = Some((path, TextSpan::new(d.range.start.byte, d.range.end.byte)));
                }
            }
        });
        if let Some((path, span)) = jump {
            self.select(path, Some(span));
        }
    }
    pub fn outline(&mut self, ui: &mut egui::Ui) {
        let Some(path) = self.active.clone() else {
            ui.label("Select a source");
            return;
        };
        let Some(text) = self.text(&path) else {
            return;
        };
        if text.len() > EDIT_LIMIT {
            ui.label("Large file: outline unavailable");
            return;
        }
        let text = text.to_owned();
        self.cache.update(&path, &text);
        let index = self.cache.index.as_ref().unwrap();
        let symbols = index.symbols.clone();
        let folds = index.folds.clone();
        let mut jump = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.label("Declarations / lexical scope");
            for symbol in symbols {
                if ui
                    .button(format!("{} {}", symbol.kind, symbol.name))
                    .clicked()
                {
                    jump = Some(symbol.span);
                }
            }
            ui.separator();
            ui.label("Fold preview (read-only while folded)");
            for span in folds.iter().filter(|s| text[s.start..s.end].contains('\n')) {
                let folded = self.folded.entry(path.clone()).or_default();
                let line = text[..span.start].bytes().filter(|b| *b == b'\n').count() + 1;
                let mut active = folded.contains(&span.start);
                if ui
                    .checkbox(&mut active, format!("Block at line {line}"))
                    .changed()
                {
                    if active {
                        folded.insert(span.start);
                    } else {
                        folded.remove(&span.start);
                    }
                }
            }
        });
        if let Some(span) = jump {
            self.select(path, Some(span));
        }
    }
    pub fn help(&mut self, ui: &mut egui::Ui) {
        ui.label("Language catalog · same source as mcore describe");
        ui.text_edit_singleline(&mut self.help_filter);
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (name, info) in ide::catalog().filter(|(name, info)| {
                name.contains(&self.help_filter) || info.contains(&self.help_filter)
            }) {
                ui.collapsing(name, |ui| {
                    show_doc(ui, info);
                });
            }
        });
    }
    pub fn score(&mut self, ui: &mut egui::Ui) {
        let Some(session) = &self.session else {
            ui.label("No project");
            return;
        };
        let Some((revision, project)) = session.valid() else {
            ui.label("No validated score");
            return;
        };
        let current = revision == session.revision();
        ui.label(format!(
            "Last valid score r{revision}{}",
            if current {
                ""
            } else {
                " (stale; edits disabled)"
            }
        ));
        let mut command = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let doc = project.document();
            ui.label(format!(
                "{} clocks · {} tunings · {} tracks",
                doc.clocks.len(),
                doc.tunings.len(),
                doc.tracks.len()
            ));
            for track in &doc.tracks {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "{} | {} | {} notes",
                        track.id().as_str(),
                        track.default_clock().as_str(),
                        track.notes().len()
                    ));
                    if ui
                        .add_enabled(current, egui::Button::new("Materialize copy"))
                        .clicked()
                    {
                        command = Some(ApplicationCommand::MaterializeTrack {
                            track_id: track.id().as_str().to_owned(),
                        });
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Exact bus gain");
                ui.text_edit_singleline(&mut self.structural_gain);
            });
            for bus in &doc.buses {
                ui.horizontal(|ui| {
                    ui.label(bus.id().as_str());
                    if ui
                        .add_enabled(current, egui::Button::new("Set gain"))
                        .clicked()
                    {
                        match rational(&self.structural_gain) {
                            Some(gain) => {
                                command = Some(ApplicationCommand::SetBusGain {
                                    bus_id: bus.id().as_str().to_owned(),
                                    gain,
                                })
                            }
                            None => self.message = "Enter rational gain e.g. 1/2".into(),
                        }
                    }
                });
            }
        });
        if let Some(command) = command {
            self.last_typing = None;
            let session = self.session.as_mut().unwrap();
            self.message = match session.structural(session.revision(), command) {
                Ok(()) => "Structural edit committed to draft".into(),
                Err(e) => e,
            };
            self.folded.clear();
            self.rebuild_symbols();
        }
    }
    fn global_visible(&self, path: &Path, cursor: usize) -> Vec<(PathBuf, Symbol)> {
        let Some(session) = &self.session else {
            return Vec::new();
        };
        if self.indexed_revision != Some(session.revision()) {
            return Vec::new();
        }
        let order = |p: &Path| {
            session
                .resolved_sources()
                .iter()
                .position(|s| Path::new(&s.path) == p)
        };
        let Some(current) = order(path) else {
            return Vec::new();
        };
        self.global_symbols
            .iter()
            .filter(|(p, s)| {
                p != path
                    && order(p).is_some_and(|i| {
                        i < current || !matches!(s.kind.as_str(), "pattern" | "const" | "curve")
                    })
                    && cursor <= EDIT_LIMIT
            })
            .cloned()
            .collect()
    }
    fn definitions(&self, path: &Path, source: &str, cursor: usize) -> Vec<(PathBuf, Symbol)> {
        let span = ide::word(source, cursor);
        let word = &source[span.start..span.end];
        let mut local: Vec<_> = self
            .cache
            .index
            .as_ref()
            .into_iter()
            .flat_map(|idx| idx.visible(cursor))
            .filter(|s| s.name == word)
            .cloned()
            .collect();
        local.sort_by_key(|s| (s.global, s.scope.len(), std::cmp::Reverse(s.span.start)));
        if let Some(symbol) = local.into_iter().next() {
            return vec![(path.to_path_buf(), symbol)];
        }
        self.global_visible(path, cursor)
            .into_iter()
            .filter(|(_, s)| s.name == word)
            .collect()
    }
    pub fn code(&mut self, ui: &mut egui::Ui) {
        if self.session.is_none() {
            ui.centered_and_justified(|ui| {
                if ui.button("Open MCORE project").clicked() {
                    self.pick();
                }
            });
            return;
        }
        let mut choose = None;
        let mut close = None;
        egui::ScrollArea::horizontal()
            .id_salt("code-tabs")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for path in &self.tabs {
                        if ui
                            .selectable_label(self.active.as_ref() == Some(path), self.label(path))
                            .clicked()
                        {
                            choose = Some(path.clone());
                        }
                        if ui.small_button("×").clicked() {
                            close = Some(path.clone());
                        }
                    }
                });
            });
        if let Some(path) = close {
            self.tabs.retain(|p| p != &path);
            if self.active.as_ref() == Some(&path) {
                self.active = self.tabs.last().cloned();
                self.cursor = 0;
                self.selection = TextSpan::empty(0);
            }
        }
        if let Some(path) = choose {
            self.select(path, None);
        }
        let Some(path) = self.active.clone() else {
            ui.label("Select a file from Project");
            return;
        };
        let Some(mut text) = self.text(&path).map(str::to_owned) else {
            ui.label("Source no longer available");
            return;
        };
        let writable = self
            .session
            .as_ref()
            .is_some_and(|s| s.buffers().contains_key(&path));
        if text.len() > EDIT_LIMIT {
            ui.label("Source exceeds 512 KiB native TextEdit limit. Use external editor; session and compiler still support larger inputs.");
            return;
        }
        self.cache.update(&path, &text);
        self.cursor =
            ide::char_to_byte(&text, ide::byte_to_char(&text, self.cursor.min(text.len())));
        let before = text.clone();
        let mut goto = false;
        let mut find = false;
        let mut replace = false;
        let mut move_dir = 0;
        let mut definition = false;
        let mut unfold = false;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Save").clicked() {
                self.save(false);
            }
            if ui.button("Complete Ctrl+Space").clicked() {
                self.complete_open = !self.complete_open;
            }
            if ui.button("Definition F12").clicked() {
                definition = true;
            }
            if ui.button("Unfold all").clicked() {
                unfold = true;
            }
            if ui
                .add_enabled(writable, egui::Button::new("Block ↑"))
                .clicked()
            {
                move_dir = -1;
            }
            if ui
                .add_enabled(writable, egui::Button::new("Block ↓"))
                .clicked()
            {
                move_dir = 1;
            }
            if !writable {
                ui.label("Read-only standard module");
            }
        });
        if unfold {
            self.folded.remove(&path);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Find");
            ui.add(TextEdit::singleline(&mut self.search).desired_width(100.0));
            if ui.button("Next").clicked() {
                find = true;
            }
            ui.add(
                TextEdit::singleline(&mut self.replacement)
                    .hint_text("replacement")
                    .desired_width(100.0),
            );
            if ui
                .add_enabled(writable, egui::Button::new("Replace all"))
                .clicked()
            {
                replace = true;
            }
            ui.add(
                TextEdit::singleline(&mut self.line)
                    .hint_text("line")
                    .desired_width(45.0),
            );
            if ui.button("Go").clicked() {
                goto = true;
            }
        });
        if goto {
            if let Ok(line) = self.line.parse::<usize>() {
                if let Some(byte) = line_start(&text, line) {
                    self.jump = Some((path.clone(), TextSpan::empty(byte)));
                }
            }
        }
        if find && !self.search.is_empty() {
            let at = if self.selection.is_empty() {
                self.cursor
            } else {
                self.selection.end
            }
            .min(text.len());
            let at = ide::char_to_byte(&text, ide::byte_to_char(&text, at));
            if let Some(byte) = text[at..]
                .find(&self.search)
                .map(|i| at + i)
                .or_else(|| text.find(&self.search))
            {
                self.jump = Some((path.clone(), TextSpan::new(byte, byte + self.search.len())));
            }
        }
        if replace && !self.search.is_empty() {
            self.change(path.clone(), text.replace(&self.search, &self.replacement));
            return;
        }
        if move_dir != 0 {
            if let Some((next, selection)) = move_lines(&text, self.selection, move_dir) {
                if self.change(path.clone(), next) {
                    self.jump = Some((path.clone(), selection));
                }
            }
            return;
        }
        if let Some(folds) = self.folded.get(&path).filter(|f| !f.is_empty()) {
            let mut spans: Vec<_> = self
                .cache
                .index
                .as_ref()
                .unwrap()
                .folds
                .iter()
                .copied()
                .filter(|s| folds.contains(&s.start))
                .collect();
            spans.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
            let mut result = String::new();
            let mut at = 0;
            for span in spans {
                if span.start < at {
                    continue;
                }
                result.push_str(&text[at..span.start]);
                result.push_str("{ … }");
                at = span.end;
            }
            result.push_str(&text[at..]);
            ui.label("Folded preview; unfold to edit");
            egui::ScrollArea::both().show(ui, |ui| {
                ui.monospace(result);
            });
            return;
        }
        let id = egui::Id::new(("source-editor", &path));
        let focused = ui.memory(|m| m.has_focus(id));
        if focused && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Space)) {
            self.complete_open = !self.complete_open;
        }
        if focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F12)) {
            definition = true;
        }
        let current_diagnostics = self
            .session
            .as_ref()
            .filter(|s| s.checked_revision() == Some(s.revision()))
            .map(|s| {
                s.diagnostics()
                    .iter()
                    .filter(|d| Path::new(&d.range.path) == path)
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let symbols: BTreeSet<_> = self
            .global_visible(&path, self.cursor)
            .into_iter()
            .map(|(_, s)| s.name)
            .chain(
                self.cache
                    .index
                    .as_ref()
                    .unwrap()
                    .visible(self.cursor)
                    .map(|s| s.name.clone()),
            )
            .collect();
        let mut pending = self.jump.take().filter(|(p, _)| p == &path).map(|(_, s)| s);
        let idx = self.cache.index.as_ref().unwrap();
        let numbers = &self.cache.lines;
        let mut selected = self.selection;
        let mut next_cursor = self.cursor;
        let mut layouter = |ui: &egui::Ui, source: &str, _wrap: f32| {
            let fresh;
            let index = if source == before {
                idx
            } else {
                fresh = ide::index("", source);
                &fresh
            };
            let job = layout(
                ui,
                source,
                index,
                &symbols,
                if source == before {
                    &current_diagnostics
                } else {
                    &[]
                },
            );
            ui.fonts(|fonts| fonts.layout_job(job))
        };
        let available = (ui.available_height() - 36.0).max(80.0);
        egui::ScrollArea::both()
            .id_salt(("source-scroll", &path))
            .max_height(available)
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.add(
                        egui::Label::new(RichText::new(numbers).monospace().color(Color32::GRAY))
                            .wrap_mode(egui::TextWrapMode::Extend),
                    );
                    if let Some(span) = pending {
                        let mut state =
                            egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(ide::byte_to_char(&text, span.start)),
                                egui::text::CCursor::new(ide::byte_to_char(&text, span.end)),
                            )));
                        state.store(ui.ctx(), id);
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                    let mut output = TextEdit::multiline(&mut text)
                        .id(id)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .frame(false)
                        .interactive(writable)
                        .layouter(&mut layouter)
                        .show(ui);
                    if let Some(range) = output.cursor_range {
                        let a = ide::char_to_byte(&text, range.primary.ccursor.index);
                        let b = ide::char_to_byte(&text, range.secondary.ccursor.index);
                        next_cursor = a;
                        selected = TextSpan::new(a.min(b), a.max(b));
                        if pending.take().is_some() {
                            let rect = output
                                .galley
                                .pos_from_cursor(&range.primary)
                                .translate(output.galley_pos.to_vec2());
                            ui.scroll_to_rect(rect, Some(egui::Align::Center));
                        }
                    }
                    if let Some(pos) = output.response.hover_pos() {
                        let byte = ide::char_to_byte(
                            &text,
                            output
                                .galley
                                .cursor_from_pos(pos - output.galley_pos)
                                .ccursor
                                .index,
                        );
                        let span = ide::word(&text, byte);
                        if let Some(info) = ide::documentation(&text[span.start..span.end]) {
                            output.response.clone().on_hover_ui(|ui| show_doc(ui, info));
                        }
                    }
                    if output.response.changed() {
                        // TextEdit owns input/IME; only supplement an unambiguous single-character insertion.
                        if let Some(cursor) = smart_insert(&before, &mut text, next_cursor) {
                            next_cursor = cursor;
                            selected = TextSpan::empty(cursor);
                            output.state.cursor.set_char_range(Some(
                                egui::text::CCursorRange::one(egui::text::CCursor::new(
                                    ide::byte_to_char(&text, cursor),
                                )),
                            ));
                        }
                        output.state.clear_undoer(); // session history is the authority
                        output.state.store(ui.ctx(), output.response.id);
                    }
                });
            });
        self.cursor = next_cursor;
        self.selection = selected;
        if text != before && writable {
            if self.typing(path.clone(), text.clone()) {
                self.cache.update(&path, &text);
                let word = ide::word(&text, self.cursor);
                if self.cursor > word.start + 1 {
                    self.complete_open = true;
                }
            } else {
                return;
            }
        }
        if definition {
            let defs = self.definitions(&path, &text, self.cursor);
            if defs.len() == 1 {
                self.select(defs[0].0.clone(), Some(defs[0].1.span));
            } else {
                self.message = if defs.is_empty() {
                    "No unambiguous definition in current scope (validate imported modules first)"
                } else {
                    "Ambiguous definition"
                }
                .into();
            }
        }
        let calls = ide::calls_with_tokens(
            &text,
            self.cursor,
            &self.cache.index.as_ref().unwrap().tokens,
        );
        if let Some((name, arg)) = calls.last() {
            if let Some(info) = ide::documentation(name).or_else(|| {
                name.rsplit_once('.')
                    .and_then(|(_, member)| ide::documentation(member))
            }) {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Argument {} · {}", arg + 1, signature(info)));
                });
            }
        }
        if self.complete_open && writable {
            let span = ide::word(&text, self.cursor);
            let cursor =
                ide::char_to_byte(&text, ide::byte_to_char(&text, self.cursor.min(text.len())));
            let prefix = &text[span.start..cursor.min(span.end).max(span.start)];
            let in_graph = calls.iter().any(|(name, _)| name == "builtin.graph");
            let mut candidates: BTreeSet<String> = ide::complete(prefix, in_graph)
                .into_iter()
                .map(str::to_owned)
                .collect();
            if !in_graph {
                for s in self.cache.index.as_ref().unwrap().visible(self.cursor) {
                    if s.name.starts_with(prefix) {
                        candidates.insert(s.name.clone());
                    }
                }
                for (_, s) in self.global_visible(&path, self.cursor) {
                    if s.name.starts_with(prefix) {
                        candidates.insert(s.name);
                    }
                }
            }
            let mut apply = None;
            let mut open = true;
            if !candidates.is_empty() {
                egui::Window::new("Completion")
                    .id(egui::Id::new("completion"))
                    .open(&mut open)
                    .collapsible(false)
                    .resizable(true)
                    .default_width(360.0)
                    .show(ui.ctx(), |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                for candidate in candidates.into_iter().take(60) {
                                    let response = ui.button(&candidate);
                                    if let Some(info) = ide::documentation(&candidate) {
                                        response.clone().on_hover_ui(|ui| show_doc(ui, info));
                                    }
                                    if response.clicked() {
                                        apply = Some(candidate);
                                    }
                                }
                            });
                    });
            }
            if !open {
                self.complete_open = false;
            }
            if let Some(candidate) = apply {
                let mut next = text;
                let insertion = if in_graph && !next[span.end..].trim_start().starts_with('(') {
                    format!("{candidate}()")
                } else {
                    candidate.clone()
                };
                let caret = span.start + candidate.len() + usize::from(insertion.ends_with("()"));
                next.replace_range(span.start..span.end, &insertion);
                if self.change(path.clone(), next) {
                    self.jump = Some((path, TextSpan::empty(caret)));
                }
                self.complete_open = false;
            }
        }
    }
}

fn rational(text: &str) -> Option<mcore_domain::Rational> {
    let (n, d) = text.trim().split_once('/').unwrap_or((text.trim(), "1"));
    mcore_domain::Rational::new(n.parse().ok()?, d.parse().ok()?).ok()
}

fn signature(info: &str) -> String {
    serde_json::from_str::<serde_json::Value>(info)
        .ok()
        .and_then(|v| v["signature"].as_str().map(str::to_owned))
        .unwrap_or_default()
}
fn show_doc(ui: &mut egui::Ui, info: &str) {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(info) {
        for key in ["signature", "returns", "contract", "example"] {
            if let Some(s) = v[key].as_str() {
                if matches!(key, "signature" | "example") {
                    ui.monospace(s);
                } else {
                    ui.label(s);
                }
            }
        }
    }
}
fn layout(
    ui: &egui::Ui,
    source: &str,
    index: &SourceIndex,
    symbols: &BTreeSet<String>,
    diagnostics: &[Diagnostic],
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let font = TextStyle::Monospace.resolve(ui.style());
    let base = ui.visuals().text_color();
    let names: BTreeSet<_> = ide::catalog().map(|(name, _)| name).collect();
    for t in &index.tokens {
        if t.span.is_empty() {
            continue;
        }
        let color = match t.kind {
            K::LineComment => Color32::from_rgb(117, 140, 128),
            K::Integer => Color32::from_rgb(225, 179, 126),
            K::String => Color32::from_rgb(173, 205, 141),
            K::Identifier if symbols.contains(&t.text) => Color32::from_rgb(133, 211, 221),
            K::Identifier
                if names.contains(t.text.as_str())
                    || matches!(
                        t.text.as_str(),
                        "builtin"
                            | "Hz"
                            | "ms"
                            | "s"
                            | "bpm"
                            | "beats"
                            | "cents"
                            | "blocks"
                            | "in"
                            | "from"
                            | "at"
                    ) =>
            {
                Color32::from_rgb(160, 169, 244)
            }
            K::Unknown => Color32::LIGHT_RED,
            _ => base,
        };
        let mut format = egui::text::TextFormat {
            font_id: font.clone(),
            color,
            ..Default::default()
        };
        if diagnostics.iter().any(|d| {
            t.span.start < d.range.end.byte.max(d.range.start.byte + 1)
                && d.range.start.byte < t.span.end
        }) {
            format.underline = egui::Stroke::new(1.0_f32, Color32::LIGHT_RED);
        }
        job.append(&source[t.span.start..t.span.end], 0.0, format);
    }
    job
}
fn line_start(text: &str, line: usize) -> Option<usize> {
    if line == 0 {
        None
    } else if line == 1 {
        Some(0)
    } else {
        text.match_indices('\n').nth(line - 2).map(|(i, _)| i + 1)
    }
}
fn smart_insert(before: &str, text: &mut String, cursor: usize) -> Option<usize> {
    if !text.is_char_boundary(cursor) || cursor == 0 {
        return None;
    }
    let previous = text[..cursor].chars().next_back()?;
    let start = cursor - previous.len_utf8();
    if before.len() + previous.len_utf8() != text.len()
        || !before.is_char_boundary(start)
        || before[..start] != text[..start]
        || before[start..] != text[cursor..]
    {
        return None;
    }
    if matches!(previous, ')' | '}' | '"') && before[start..].starts_with(previous) {
        text.remove(start);
        return Some(cursor);
    }
    // Avoid injecting delimiters while typing inside an existing string/comment.
    if ide::index("", before).tokens.iter().any(|t| {
        matches!(t.kind, K::String | K::LineComment)
            && t.span.start < start
            && (start < t.span.end || t.kind == K::LineComment && start == t.span.end)
    }) {
        return None;
    }
    let closing = match previous {
        '(' => Some(')'),
        '{' => Some('}'),
        '"' => Some('"'),
        _ => None,
    };
    if let Some(closing) = closing {
        text.insert(cursor, closing);
        return Some(cursor);
    }
    if previous == '\n' {
        let line = before[..start].rsplit('\n').next().unwrap_or("");
        let mut indent: String = line
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .collect();
        if line.trim_end().ends_with('{') {
            indent.push_str("    ");
        }
        text.insert_str(cursor, &indent);
        return Some(cursor + indent.len());
    }
    None
}
fn move_lines(text: &str, span: TextSpan, direction: i32) -> Option<(String, TextSpan)> {
    let a = span.start.min(text.len());
    let b = span.end.min(text.len());
    if !text.is_char_boundary(a) || !text.is_char_boundary(b) || a > b {
        return None;
    }
    let first = text[..a].bytes().filter(|c| *c == b'\n').count();
    let exclusive = if b > a && text.as_bytes().get(b - 1) == Some(&b'\n') {
        b - 1
    } else {
        b
    };
    let last = text[..exclusive].bytes().filter(|c| *c == b'\n').count() + 1;
    let mut lines: Vec<&str> = text.split('\n').collect();
    let limit = lines.len() - usize::from(text.ends_with('\n'));
    if first >= limit || last > limit {
        return None;
    }
    let new_first = if direction < 0 {
        if first == 0 {
            return None;
        }
        lines[first - 1..last].rotate_left(1);
        first - 1
    } else {
        if last >= limit {
            return None;
        }
        lines[first..=last].rotate_right(1);
        first + 1
    };
    let result = lines.join("\n");
    let new_start = line_start(&result, new_first + 1)?;
    let new_end = line_start(&result, new_first + last - first + 1).unwrap_or(result.len());
    Some((result, TextSpan::new(new_start, new_end)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_line_move_and_pairs() {
        let (text, _) = move_lines("// α\nsecond\nlast", TextSpan::empty(0), 1).unwrap();
        assert_eq!(text, "second\n// α\nlast");
        let mut text = "// α\n(".to_owned();
        let cursor = text.len();
        assert_eq!(smart_insert("// α\n", &mut text, cursor), Some(cursor));
        assert_eq!(text, "// α\n()");
    }
}
