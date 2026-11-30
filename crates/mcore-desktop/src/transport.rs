//! Desktop control plane. Compilation, asset preparation, DSP construction, device
//! I/O and file rendering are worker operations; the GUI polls bounded results.
use eframe::egui;
use mcore_application::{EditingSession, SourceBuffers};
use mcore_audio::{
    BackendKind, CaptureConfig, CaptureProcessor, OutputRequest, RealtimeRenderer, StopToken,
    TransportControl, open_output,
};
use mcore_domain::{
    Bus, BusId, ClockId, ParameterKind, ProjectDocument, Rational, Track, UnitValue,
};
use mcore_engine::SineEngine;
use mcore_project::LoadedProject;
use mcore_render::{WavEncoding, WavRenderOptions, render_snapshot_to_wav_controlled};
use mcore_scheduler::{
    ExecutionSnapshot, SampleRate, prepare_snapshot_with_assets_plugins_spatial_for_route,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub backend: BackendKind,
    pub rate: u32,
    pub block: usize,
    pub voices: usize,
    pub route: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            backend: BackendKind::Auto,
            rate: 48_000,
            block: 256,
            voices: 64,
            route: String::new(),
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Monitor {
    pub muted: BTreeSet<String>,
    pub solo: Option<String>,
    pub bypassed_plugins: BTreeSet<String>,
}

/// Solo auditions the input subtree (including sends/feedback), leaving the
/// downstream graph intact. Unrelated track inputs are silent, not deleted on disk.
fn monitor_document(doc: &mut ProjectDocument, monitor: &Monitor) {
    if let Some(solo) = &monitor.solo {
        let mut upstream = BTreeSet::from([solo.clone()]);
        loop {
            let before = upstream.len();
            for bus in &doc.buses {
                if bus
                    .output()
                    .is_some_and(|out| upstream.contains(out.as_str()))
                {
                    upstream.insert(bus.id().as_str().to_owned());
                }
            }
            for send in &doc.sends {
                if upstream.contains(send.destination().as_str()) {
                    upstream.insert(send.source().as_str().to_owned());
                }
            }
            if upstream.len() == before {
                break;
            }
        }
        for track in &mut doc.tracks {
            if !upstream.contains(track.output().as_str()) {
                *track = Track::new(
                    track.id().clone(),
                    track.default_clock().clone(),
                    track.instrument().clone(),
                    track.output().clone(),
                    Vec::new(),
                );
            }
        }
    }
    for bus in &mut doc.buses {
        if monitor.muted.contains(bus.id().as_str()) {
            *bus = Bus::with_mixer(
                bus.id().clone(),
                bus.kind(),
                bus.output().cloned(),
                UnitValue::new(Rational::ZERO).expect("zero"),
                bus.pan(),
            )
            .with_reverb(bus.reverb());
        }
    }
    // A mute must not be counteracted by gain automation.
    doc.automation.retain(|lane| {
        lane.target().kind() != ParameterKind::Gain
            || !monitor.muted.contains(lane.target().bus().as_str())
    });
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    generation: u64,
    revision: u64,
    settings: Settings,
    monitor: Monitor,
}
#[derive(Clone)]
struct Input {
    key: Key,
    project: LoadedProject,
    sidecars: SourceBuffers,
}
#[derive(Clone)]
pub struct Prepared {
    key: Key,
    pub snapshot: Arc<ExecutionSnapshot>,
    root: PathBuf,
    pub plugin_names: Vec<(String, bool)>,
}
impl Prepared {
    pub fn revision(&self) -> u64 {
        self.key.revision
    }
}
fn prepare(input: Input) -> Result<Prepared, String> {
    let root = input.project.root();
    let mut doc = input.project.document().clone();
    monitor_document(&mut doc, &input.key.monitor);
    let s = &input.key.settings;
    let rate = SampleRate::new(s.rate).map_err(|e| e.to_string())?;
    let assets = mcore_assets::load_and_prepare(root, &doc, s.rate).map_err(|e| e.to_string())?;
    let plugins = match input.sidecars.get(&root.join("plugins.mcore")) {
        Some(source) => mcore_plugin::prepare_source(root, source).map_err(|e| e.to_string())?,
        None => mcore_plugin::PreparedPluginGraph::empty(),
    };
    let plugin_names = plugins
        .nodes()
        .iter()
        .map(|n| (n.name().to_owned(), n.present_at_prepare()))
        .collect();
    let plugins = plugins.without_names(&input.key.monitor.bypassed_plugins);
    let spatial = match input.sidecars.get(&root.join("spatial.mcore")) {
        Some(source) => mcore_spatial::SpatialScene::parse(source).map_err(|e| e.to_string())?,
        None => mcore_spatial::SpatialScene::stereo_passthrough(),
    };
    let route = (!s.route.is_empty()).then_some(s.route.as_str());
    let snapshot = prepare_snapshot_with_assets_plugins_spatial_for_route(
        &doc, rate, s.block, assets, plugins, spatial, route,
    )
    .map_err(|e| e.to_string())?;
    Ok(Prepared {
        key: input.key,
        snapshot: Arc::new(snapshot),
        root: root.to_path_buf(),
        plugin_names,
    })
}
struct Playing {
    prepared: Prepared,
    control: Arc<TransportControl>,
    stop: StopToken,
    worker: JoinHandle<Result<String, String>>,
}
#[derive(Clone, Default)]
struct CapturePlan {
    source: String,
    destination: String,
    clock: String,
    beats: String,
    file: String,
}
struct Start {
    prepared: Prepared,
    from: f64,
    looping: bool,
    loop_from: f64,
    loop_to: f64,
    paused: bool,
    capture: Option<CapturePlan>,
    require_current: bool,
}
struct Export {
    stop: StopToken,
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    worker: JoinHandle<Result<String, String>>,
}

pub struct Transport {
    pub settings: Settings,
    pub monitor: Monitor,
    generation: u64,
    pending: Option<(Key, JoinHandle<Result<Prepared, String>>)>,
    rejected: Option<Key>,
    pub prepared: Option<Prepared>,
    playing: Option<Playing>,
    next: Option<Start>,
    exporting: Option<Export>,
    pub message: String,
    pub cursor_seconds: f64,
    looping: bool,
    loop_from: f64,
    loop_to: f64,
    tail: f64,
    pcm16: bool,
    overwrite: bool,
    capture_enabled: bool,
    capture: CapturePlan,
}
impl Default for Transport {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            monitor: Monitor::default(),
            generation: 0,
            pending: None,
            rejected: None,
            prepared: None,
            playing: None,
            next: None,
            exporting: None,
            message: "Open a score to prepare playback".into(),
            cursor_seconds: 0.0,
            looping: false,
            loop_from: 0.0,
            loop_to: 2.0,
            tail: 1.0,
            pcm16: false,
            overwrite: false,
            capture_enabled: false,
            capture: CapturePlan {
                beats: "4".into(),
                ..Default::default()
            },
        }
    }
}
impl Transport {
    pub fn project_changed(&mut self) {
        self.stop();
        self.generation += 1;
        self.prepared = None;
        self.rejected = None;
        self.monitor = Monitor::default();
        self.settings.route.clear();
        self.cursor_seconds = 0.0;
        self.capture_enabled = false;
        self.capture = CapturePlan {
            beats: "4".into(),
            ..Default::default()
        };
        if let Some(export) = &self.exporting {
            export.stop.request_stop();
        }
    }
    fn key(&self, session: &EditingSession) -> Option<Key> {
        let (revision, _) = session.valid()?;
        // A draft that is invalid/pending must not trigger a fresh apply.
        (revision == session.revision()).then(|| Key {
            generation: self.generation,
            revision,
            settings: self.settings.clone(),
            monitor: self.monitor.clone(),
        })
    }
    fn input(&self, session: &EditingSession, key: Key) -> Option<Input> {
        Some(Input {
            key,
            project: session.valid()?.1.clone(),
            sidecars: session.valid_sidecars().clone(),
        })
    }
    pub fn ready(&self, session: &EditingSession) -> bool {
        self.key(session)
            .is_some_and(|key| self.prepared.as_ref().is_some_and(|p| p.key == key))
    }
    pub fn audio_revision(&self) -> Option<u64> {
        self.playing
            .as_ref()
            .filter(|p| p.prepared.key.generation == self.generation && p.control.blocks() > 0)
            .map(|p| p.prepared.key.revision)
    }
    pub fn position(&self) -> f64 {
        self.playing
            .as_ref()
            .filter(|p| p.control.blocks() > 0)
            .map_or(self.cursor_seconds, |p| {
                p.control.frame() as f64 / f64::from(p.prepared.snapshot.sample_rate().get())
            })
    }
    pub fn plugin_counts(&self) -> Option<(u64, u64, u64)> {
        self.playing
            .as_ref()
            .filter(|p| p.control.blocks() > 0)
            .map(|p| p.control.plugin_counts())
    }
    pub fn meter(&self, bus: &str) -> Option<f32> {
        let p = self
            .playing
            .as_ref()
            .filter(|p| p.control.blocks() > 0 && p.prepared.key.generation == self.generation)?;
        let index = p
            .prepared
            .snapshot
            .mixer()
            .buses()
            .iter()
            .position(|b| b.id().as_str() == bus)?;
        p.control.bus_peak(index)
    }
    pub fn stop(&mut self) {
        self.next = None;
        if let Some(p) = &self.playing {
            p.stop.request_stop();
        }
        self.cursor_seconds = 0.0;
    }
    fn queue(&mut self, start: Start) {
        if let Some(p) = &self.playing {
            p.stop.request_stop();
        }
        self.cursor_seconds = start.from;
        self.next = Some(start);
    }
    fn start_current(&mut self, session: &EditingSession, from: f64) {
        if !self.ready(session) {
            self.message = "Wait for a current valid prepared score".into();
            return;
        }
        let p = self.prepared.as_ref().unwrap().clone();
        let paused = self.playing.as_ref().is_some_and(|p| p.control.paused());
        self.queue(Start {
            prepared: p,
            from,
            looping: self.looping,
            loop_from: self.loop_from,
            loop_to: self.loop_to,
            paused,
            capture: self.capture_enabled.then(|| self.capture.clone()),
            require_current: true,
        });
    }
    pub fn seek_to(&mut self, seconds: f64) {
        self.cursor_seconds = seconds.max(0.0);
        self.seek();
    }
    fn seek(&mut self) {
        if let Some(p) = &self.playing {
            let prepared = p.prepared.clone();
            let paused = p.control.paused();
            self.queue(Start {
                prepared,
                from: self.cursor_seconds,
                looping: self.looping,
                loop_from: self.loop_from,
                loop_to: self.loop_to,
                paused,
                capture: None,
                require_current: false,
            });
        }
    }
    pub fn tick(&mut self, session: Option<&mut EditingSession>, ctx: &egui::Context) {
        let desired = session.as_deref().and_then(|s| self.key(s));
        if self.pending.as_ref().is_some_and(|(_, w)| w.is_finished()) {
            let (key, worker) = self.pending.take().unwrap();
            let result = worker
                .join()
                .unwrap_or_else(|_| Err("prepare worker panicked".into()));
            if desired.as_ref() == Some(&key) {
                match result {
                    Ok(p) => {
                        self.prepared = Some(p);
                        self.message = "Snapshot prepared; Apply is manual".into();
                    }
                    Err(e) => {
                        self.rejected = Some(key);
                        self.message = format!("Preparation rejected: {e}");
                    }
                }
            }
        }
        if let (Some(s), Some(key)) = (session.as_deref(), desired.as_ref()) {
            if self.pending.is_none()
                && self.rejected.as_ref() != Some(key)
                && self.prepared.as_ref().is_none_or(|p| &p.key != key)
            {
                if let Some(input) = self.input(s, key.clone()) {
                    self.pending = Some((key.clone(), thread::spawn(move || prepare(input))));
                }
            }
        }
        if self
            .playing
            .as_ref()
            .is_some_and(|p| p.worker.is_finished())
        {
            let p = self.playing.take().unwrap();
            let result = p
                .worker
                .join()
                .unwrap_or_else(|_| Err("playback worker panicked".into()));
            self.message = result.unwrap_or_else(|e| format!("Audio: {e}"));
        }
        if self.playing.is_none() {
            if let Some(next) = self.next.take() {
                if next.prepared.key.generation == self.generation
                    && (!next.require_current || desired.as_ref() == Some(&next.prepared.key))
                {
                    self.launch(next);
                } else {
                    self.message = "Stale queued start discarded".into();
                }
            }
        }
        if self
            .exporting
            .as_ref()
            .is_some_and(|e| e.worker.is_finished())
        {
            let e = self.exporting.take().unwrap();
            self.message = e
                .worker
                .join()
                .unwrap_or_else(|_| Err("export worker panicked".into()))
                .unwrap_or_else(|e| format!("Export: {e}"));
        }
        if let Some(s) = session {
            s.set_audio_revision(self.audio_revision());
        }
        if self.pending.is_some()
            || self.playing.is_some()
            || self.next.is_some()
            || self.exporting.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }
    fn launch(&mut self, start: Start) {
        let prepared = start.prepared.clone();
        let stop = StopToken::new();
        let control = Arc::new(TransportControl::default());
        control.pause(start.paused);
        let worker_stop = stop.clone();
        let worker_control = control.clone();
        let worker = thread::spawn(move || {
            let s = &start.prepared.key.settings;
            let snapshot = start.prepared.snapshot;
            let rate = f64::from(s.rate);
            let end = snapshot.end_frame().ok_or("empty score")?;
            let to_frame = |seconds: f64| -> i64 { (seconds.max(0.0) * rate).round() as i64 };
            let mut from = to_frame(start.from);
            let mut to = end;
            let loop_start = if start.looping {
                let left = to_frame(start.loop_from);
                to = to_frame(start.loop_to).min(end);
                if from < left || from >= to {
                    from = left;
                }
                Some(left)
            } else {
                None
            };
            if from >= to || from < 0 {
                return Err("playback range is empty or cursor is past end".into());
            }
            let backend = open_output(
                OutputRequest::new(s.backend, Some(s.rate), Some(s.block))
                    .map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let engine = SineEngine::new(snapshot.clone(), s.voices).map_err(|e| e.to_string())?;
            let capture = if let Some(plan) = &start.capture {
                let src = BusId::parse(&plan.source).map_err(|e| e.to_string())?;
                let dst = BusId::parse(&plan.destination).map_err(|e| e.to_string())?;
                let clock = ClockId::parse(&plan.clock).map_err(|e| e.to_string())?;
                let beats =
                    super::score::parse_exact(&plan.beats).ok_or("invalid capture beats")?;
                let count = usize::try_from(
                    snapshot
                        .clock_duration_frames(&clock, beats)
                        .map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
                let si = snapshot
                    .mixer()
                    .bus_index(&src)
                    .ok_or("missing capture source")?;
                let di = snapshot
                    .mixer()
                    .bus_index(&dst)
                    .ok_or("missing capture return")?;
                let config = CaptureConfig::new(
                    src,
                    si,
                    dst,
                    di,
                    s.rate,
                    count,
                    snapshot.mixer().buses().len(),
                )
                .map_err(|e| e.to_string())?;
                Some(CaptureProcessor::new(config))
            } else {
                None
            };
            let mut renderer = RealtimeRenderer::controlled(
                engine,
                snapshot,
                from,
                to,
                loop_start,
                worker_control,
            )?;
            if let Some(capture) = capture {
                renderer.attach_capture(capture);
            }
            if worker_stop.is_stop_requested() {
                return Ok("Stopped before playback".into());
            }
            let report = backend
                .play(renderer, worker_stop)
                .map_err(|e| e.to_string())?;
            let mut status = format!(
                "{} · {} rendered frames · {} underruns",
                report.output.backend, report.counters.engine_frames, report.counters.underruns
            );
            if let Some(plan) = start.capture {
                if let Some(captured) = report.captured {
                    status.push_str(&format!(" · captured {} frames", captured.frames().len()));
                    if !plan.file.is_empty() {
                        let output = captured
                            .write_project_wav(
                                &start.prepared.root,
                                PathBuf::from(plan.file),
                                false,
                            )
                            .map_err(|e| e.to_string())?;
                        status.push_str(&format!(" to {}", output.display()));
                    }
                } else {
                    status.push_str(" · capture incomplete");
                }
            }
            Ok(status)
        });
        self.playing = Some(Playing {
            prepared,
            control,
            stop,
            worker,
        });
        self.message = "Opening output / preparing DSP".into();
    }
    fn export(&mut self, session: &EditingSession) {
        if self.exporting.is_some() {
            return;
        }
        let Some(mut key) = self.key(session) else {
            self.message = "Export requires a current valid draft".into();
            return;
        };
        key.monitor = Monitor::default(); // export canonical musical state, never audition flags
        let Some(input) = self.input(session, key) else {
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("WAV", &["wav"])
            .set_file_name("mcore.wav")
            .save_file()
        else {
            return;
        };
        let stop = StopToken::new();
        let done = Arc::new(AtomicU64::new(0));
        let total = Arc::new(AtomicU64::new(0));
        let (worker_stop, worker_done, worker_total) = (stop.clone(), done.clone(), total.clone());
        let tail = self.tail;
        let encoding = if self.pcm16 {
            WavEncoding::Pcm16
        } else {
            WavEncoding::Float32
        };
        let overwrite = self.overwrite;
        let worker = thread::spawn(move || {
            let prepared = prepare(input)?;
            let revision = prepared.revision();
            let s = &prepared.key.settings;
            let options = WavRenderOptions::new(
                encoding,
                s.voices,
                (tail * f64::from(s.rate)).round() as u64,
                overwrite,
            )
            .map_err(|e| e.to_string())?;
            let report =
                render_snapshot_to_wav_controlled(prepared.snapshot, path, options, |n, max| {
                    worker_done.store(n, Ordering::Relaxed);
                    worker_total.store(max, Ordering::Relaxed);
                    !worker_stop.is_stop_requested()
                })
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "Exported r{revision}: {} ({} frames, peak {:.3})",
                report.output.display(),
                report.output_frames,
                report.peak
            ))
        });
        self.exporting = Some(Export {
            stop,
            done,
            total,
            worker,
        });
    }
    pub fn toolbar(&mut self, ui: &mut egui::Ui, session: Option<&EditingSession>) {
        let ready = session.is_some_and(|s| self.ready(s));
        ui.horizontal_wrapped(|ui| {
            if let Some(p) = &self.playing {
                let paused = p.control.paused();
                if ui.button(if paused { "Resume" } else { "Pause" }).clicked() {
                    p.control.pause(!paused);
                }
            } else if ui
                .add_enabled(ready && self.next.is_none(), egui::Button::new("Play"))
                .clicked()
            {
                self.start_current(session.unwrap(), self.cursor_seconds);
            }
            if ui.button("Stop").clicked() {
                self.stop();
            }
            if ui
                .add_enabled(
                    ready && self.playing.is_some(),
                    egui::Button::new("Apply latest (reset)"),
                )
                .clicked()
            {
                self.start_current(session.unwrap(), self.position());
            }
            if ui.button("Reprepare").clicked() {
                self.rejected = None;
                self.prepared = None;
            }
            ui.label(format!("{:.3} s", self.position()));
            if let Some(p) = &self.playing {
                if p.control.blocks() > 0 {
                    ui.label(format!(
                        "r{} · peak {:.3}",
                        p.prepared.revision(),
                        p.control.peak()
                    ));
                } else {
                    ui.label("Starting / device not confirmed");
                }
            }
            if let Some(p) = &self.prepared {
                ui.label(format!(
                    "Prepared r{}{}",
                    p.revision(),
                    if ready { "" } else { " (stale)" }
                ));
            }
            ui.label(&self.message);
        });
    }
    pub fn panel(&mut self, ui: &mut egui::Ui, session: Option<&EditingSession>) {
        self.toolbar(ui, session);
        ui.separator();
        ui.label("Rendered cursor (not DAC position); seek and loop reset DSP history.");
        ui.horizontal_wrapped(|ui| {
            ui.label("Cursor seconds");
            ui.add(
                egui::DragValue::new(&mut self.cursor_seconds)
                    .range(0.0..=86_400.0)
                    .speed(0.05),
            );
            if ui.button("Seek").clicked() {
                self.seek();
            }
            ui.checkbox(&mut self.looping, "Loop");
            ui.add(
                egui::DragValue::new(&mut self.loop_from)
                    .range(0.0..=86_400.0)
                    .speed(0.05),
            );
            ui.label("to");
            ui.add(
                egui::DragValue::new(&mut self.loop_to)
                    .range(0.0..=86_400.0)
                    .speed(0.05),
            );
            if ui.button("Apply range / seek").clicked() {
                self.seek();
            }
        });
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("backend")
                .selected_text(self.settings.backend.to_string())
                .show_ui(ui, |ui| {
                    for backend in [BackendKind::Auto, BackendKind::PipeWire, BackendKind::Jack] {
                        ui.selectable_value(
                            &mut self.settings.backend,
                            backend,
                            backend.to_string(),
                        );
                    }
                });
            ui.label("Hz");
            ui.add(
                egui::DragValue::new(&mut self.settings.rate)
                    .range(8_000..=192_000)
                    .speed(100),
            );
            ui.label("Block");
            ui.add(
                egui::DragValue::new(&mut self.settings.block)
                    .range(16..=16_384)
                    .speed(16),
            );
            ui.label("Voices");
            ui.add(egui::DragValue::new(&mut self.settings.voices).range(1..=256));
        });
        if let Some((_, p)) = session.and_then(|s| s.valid()) {
            if let Some(graph) = &p.document().arrangement {
                ui.horizontal(|ui| {
                    ui.label("Route (empty = default)");
                    egui::ComboBox::from_id_salt("route")
                        .selected_text(if self.settings.route.is_empty() {
                            graph.default_route()
                        } else {
                            &self.settings.route
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.settings.route, String::new(), "Default");
                            for t in graph.transitions() {
                                if let mcore_domain::ArrangementTransitionKind::Route(route) =
                                    t.kind()
                                {
                                    ui.selectable_value(
                                        &mut self.settings.route,
                                        route.clone(),
                                        route,
                                    );
                                }
                            }
                        });
                });
            }
        }
        ui.collapsing("Internal bus capture / live loop", |ui| {
            ui.checkbox(&mut self.capture_enabled,"Arm capture on next Play / Apply");
            if let Some((_,loaded))=session.and_then(|s|s.valid()) {
                let buses:Vec<_>=loaded.document().buses.iter().map(|b|b.id().as_str().to_owned()).collect();
                let clocks:Vec<_>=loaded.document().clocks.iter().map(|c|c.id().as_str().to_owned()).collect();
                fn pick(ui:&mut egui::Ui,id:&str,value:&mut String,values:&[String]) {
                    if !values.contains(value){*value=values.first().cloned().unwrap_or_default();}
                    egui::ComboBox::from_id_salt(id).selected_text(value.clone()).show_ui(ui,|ui|{for v in values{ui.selectable_value(value,v.clone(),v);}});
                }
                ui.horizontal_wrapped(|ui| {ui.label("Capture from");pick(ui,"capture-source",&mut self.capture.source,&buses);ui.label("Return to");pick(ui,"capture-return",&mut self.capture.destination,&buses);ui.label("Clock");pick(ui,"capture-clock",&mut self.capture.clock,&clocks);ui.label("Beats");ui.text_edit_singleline(&mut self.capture.beats);});
                ui.horizontal_wrapped(|ui| {ui.label("Optional project-relative WAV (saved on stop; never overwrite)");ui.text_edit_singleline(&mut self.capture.file);});
                ui.label("Internal post-fader bus only. Capture repeats into return bus after buffer fills; enable transport Loop to continue past score end. Seek disarms current capture.");
            }
        });
        ui.separator();
        ui.label("Export canonical score (ignores transient audition flags)");
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.pcm16, "PCM16 (otherwise float32)");
            ui.checkbox(&mut self.overwrite, "Allow overwrite");
            ui.label("Tail seconds");
            ui.add(
                egui::DragValue::new(&mut self.tail)
                    .range(0.0..=60.0)
                    .speed(0.1),
            );
            if ui
                .add_enabled(
                    session.is_some_and(|s| self.key(s).is_some()) && self.exporting.is_none(),
                    egui::Button::new("Export WAV…"),
                )
                .clicked()
            {
                self.export(session.unwrap());
            }
        });
        if let Some(e) = &self.exporting {
            let total = e.total.load(Ordering::Relaxed);
            let done = e.done.load(Ordering::Relaxed);
            if total > 0 {
                ui.add(egui::ProgressBar::new(done as f32 / total as f32).show_percentage());
            } else {
                ui.label("Preparing export");
            }
            if ui.button("Cancel export").clicked() {
                e.stop.request_stop();
            }
        }
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        self.stop();
        if let Some(e) = self.exporting.take() {
            e.stop.request_stop();
            let _ = e.worker.join();
        }
        if let Some(p) = self.playing.take() {
            let _ = p.worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepare_modular_score_and_transient_mute() {
        let root =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/language-modules");
        let session = EditingSession::open(root).unwrap();
        let t = Transport::default();
        let key = t.key(&session).unwrap();
        let prepared = prepare(t.input(&session, key.clone()).unwrap()).unwrap();
        assert!(!prepared.snapshot.notes().is_empty());
        assert_eq!(prepared.revision(), session.revision());
        let mut monitor_key = key;
        monitor_key.monitor.muted.insert("bus:master".into());
        let muted = prepare(t.input(&session, monitor_key).unwrap()).unwrap();
        assert_eq!(
            prepared.snapshot.notes().len(),
            muted.snapshot.notes().len()
        );
        assert_eq!(
            session.valid().unwrap().1.document().buses[0].gain().get(),
            Rational::new(1, 2).unwrap()
        );
    }
}
