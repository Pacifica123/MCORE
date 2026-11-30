//! Native Linux shell; no HTTP server or WebView.
mod editor;
mod mixer;
mod score;
mod transport;
use editor::Ide;
use eframe::egui;
use egui_dock::{DockArea, DockState, NodeIndex, TabViewer};
use mcore_application::EditingSession;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Panel {
    Project,
    Code,
    Problems,
    Outline,
    Help,
    Score,
    Timeline,
    PianoRoll,
    Mixer,
    Transport,
}

impl Panel {
    fn title(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Code => "Code",
            Self::Problems => "Problems",
            Self::Outline => "Outline",
            Self::Help => "Language",
            Self::Score => "Score",
            Self::Timeline => "Timeline",
            Self::PianoRoll => "Piano Roll",
            Self::Mixer => "Mixer",
            Self::Transport => "Transport / Export",
        }
    }
}

fn default_dock() -> DockState<Panel> {
    let mut dock = DockState::new(vec![Panel::Code, Panel::PianoRoll, Panel::Timeline]);
    let [code, _] = dock.main_surface_mut().split_left(
        NodeIndex::root(),
        0.22,
        vec![Panel::Project, Panel::Outline],
    );
    let [code, _] = dock.main_surface_mut().split_below(
        code,
        0.28,
        vec![Panel::Problems, Panel::Score, Panel::Transport],
    );
    dock.main_surface_mut()
        .split_right(code, 0.25, vec![Panel::Mixer, Panel::Help]);
    dock
}

struct Desktop {
    ide: Ide,
    dock: DockState<Panel>,
}

impl Desktop {
    fn new(cc: &eframe::CreationContext<'_>, initial: Option<PathBuf>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = egui::Color32::from_rgb(24, 29, 36);
        visuals.extreme_bg_color = egui::Color32::from_rgb(16, 20, 27);
        visuals.selection.bg_fill = egui::Color32::from_rgb(40, 78, 110);
        cc.egui_ctx.set_visuals(visuals);
        let dock = cc
            .storage
            .and_then(|s| eframe::get_value(s, "desktop-layout-v2"))
            .unwrap_or_else(default_dock);
        let recent = cc
            .storage
            .and_then(|s| eframe::get_value(s, "desktop-recent-v1"))
            .unwrap_or_default();
        let mut ide = Ide::new(recent);
        if let Some(path) = initial {
            ide.open(path);
        }
        Self { ide, dock }
    }
}

struct Viewer<'a>(&'a mut Ide);
impl TabViewer for Viewer<'_> {
    type Tab = Panel;
    fn title(&mut self, tab: &mut Panel) -> egui::WidgetText {
        tab.title().into()
    }
    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Panel) {
        match tab {
            Panel::Project => self.0.project(ui),
            Panel::Code => self.0.code(ui),
            Panel::Problems => self.0.problems(ui),
            Panel::Outline => self.0.outline(ui),
            Panel::Help => self.0.help(ui),
            Panel::Score => self.0.score(ui),
            Panel::Timeline => self.0.timeline_panel(ui),
            Panel::PianoRoll => self.0.piano_panel(ui),
            Panel::Mixer => self.0.mixer_panel(ui),
            Panel::Transport => self.0.transport_panel(ui),
        }
    }
    fn scroll_bars(&self, _tab: &Panel) -> [bool; 2] {
        [false, false]
    }
}

impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ide.tick(ctx);
        let mut reset = false;
        let mut show = None;
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::O)) {
            self.ide.pick();
        }
        if ctx.input_mut(|i| {
            i.consume_key(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::S,
            )
        }) {
            self.ide.save(true);
        } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            self.ide.save(false);
        }
        if ctx.input_mut(|i| {
            i.consume_key(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::Z,
            )
        }) || ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Y))
        {
            self.ide.history(true);
        } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Z)) {
            self.ide.history(false);
        }
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.strong("MCORE / Desktop");
                ui.menu_button("File", |ui| {
                    if ui.button("Open project…   Ctrl+O").clicked() {
                        self.ide.pick();
                        ui.close_menu();
                    }
                    for path in self.ide.recent.clone() {
                        if ui.button(path.display().to_string()).clicked() {
                            self.ide.open(path);
                            ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button("Save file   Ctrl+S").clicked() {
                        self.ide.save(false);
                        ui.close_menu();
                    }
                    if ui.button("Save all   Ctrl+Shift+S").clicked() {
                        self.ide.save(true);
                        ui.close_menu();
                    }
                    if ui.button("Reopen / recover").clicked() {
                        self.ide.reopen();
                        ui.close_menu();
                    }
                });
                ui.menu_button("Edit", |ui| {
                    if ui.button("Undo   Ctrl+Z").clicked() {
                        self.ide.history(false);
                        ui.close_menu();
                    }
                    if ui.button("Redo   Ctrl+Shift+Z").clicked() {
                        self.ide.history(true);
                        ui.close_menu();
                    }
                    if ui.button("Validate draft").clicked() {
                        self.ide.request_validation();
                        ui.close_menu();
                    }
                });
                ui.menu_button("View", |ui| {
                    for panel in [
                        Panel::Project,
                        Panel::Code,
                        Panel::Outline,
                        Panel::Problems,
                        Panel::Help,
                        Panel::Score,
                        Panel::Timeline,
                        Panel::PianoRoll,
                        Panel::Mixer,
                        Panel::Transport,
                    ] {
                        if ui.button(panel.title()).clicked() {
                            show = Some(panel);
                            ui.close_menu();
                        }
                    }
                    if ui.button("Reset layout").clicked() {
                        reset = true;
                        ui.close_menu();
                    }
                    if ui.button("Larger UI").clicked() {
                        ctx.set_zoom_factor((ctx.zoom_factor() + 0.1).min(2.0));
                    }
                    if ui.button("Smaller UI").clicked() {
                        ctx.set_zoom_factor((ctx.zoom_factor() - 0.1).max(0.7));
                    }
                });
                ui.separator();
                ui.label(self.ide.title());
                ui.label("Native workstation");
            });
        });
        egui::TopBottomPanel::top("transport-bar").show(ctx, |ui| self.ide.transport_toolbar(ui));
        if reset {
            self.dock = default_dock();
        }
        if let Some(panel) = show {
            if !self.dock.iter_all_tabs().any(|(_, tab)| *tab == panel) {
                self.dock.push_to_focused_leaf(panel);
            }
        }
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(self.ide.status());
                ui.separator();
                ui.label(&self.ide.message);
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            DockArea::new(&mut self.dock).show_inside(ui, &mut Viewer(&mut self.ide));
        });
    }
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "desktop-layout-v2", &self.dock);
        eframe::set_value(storage, "desktop-recent-v1", &self.ide.recent);
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--check-session") {
        let Some(path) = args.get(1) else {
            eprintln!("--check-session requires a project folder");
            return ExitCode::FAILURE;
        };
        return match EditingSession::open(PathBuf::from(path)) {
            Ok(session) if session.diagnostics().is_empty() && session.valid().is_some() => {
                println!("session valid: {} source file(s)", session.buffers().len());
                ExitCode::SUCCESS
            }
            Ok(session) => {
                for d in session.diagnostics() {
                    eprintln!("{}", d.render());
                }
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().is_some_and(|a| a == "--help" || a == "-h") {
        println!("mcore-desktop [PROJECT]\nmcore-desktop --check-session PROJECT");
        return ExitCode::SUCCESS;
    }
    if args.len() > 1 {
        eprintln!("usage: mcore-desktop [PROJECT]");
        return ExitCode::FAILURE;
    }
    if cfg!(target_os = "linux")
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
    {
        eprintln!(
            "MCORE Desktop requires a Wayland or X11 display; use mcore CLI or --check-session headlessly."
        );
        return ExitCode::FAILURE;
    }
    let initial = args.first().map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([720.0, 480.0]),
        ..Default::default()
    };
    match eframe::run_native(
        "MCORE Desktop",
        options,
        Box::new(move |cc| Ok(Box::new(Desktop::new(cc, initial)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("native launch failed: {e}");
            ExitCode::FAILURE
        }
    }
}
