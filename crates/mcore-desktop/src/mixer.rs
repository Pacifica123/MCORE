//! Mixer actions are validated DSL edits. Audition flags affect only playback.
use super::score::{Action, identifier, local, parse_exact};
use super::transport::Transport;
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use mcore_application::{ApplicationCommand as C, EditingSession};
use mcore_domain::{BusKind, ProjectDocument, Rational};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Mixer {
    revision: Option<u64>,
    faders: BTreeMap<String, f32>,
    bus_name: String,
    bus_kind: String,
    bus_output: String,
    send_name: String,
    send_source: String,
    send_dest: String,
    send_delay: u32,
    lane: String,
    point: usize,
    point_pos: String,
    point_value: String,
    point_key: Option<(String, usize, u64)>,
    status: String,
}
fn choice(ui: &mut egui::Ui, id: &str, value: &mut String, choices: &[String]) {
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
            for c in choices {
                ui.selectable_value(value, c.clone(), c);
            }
        });
}
fn route_selector(ui: &mut egui::Ui, id: &str, now: &str, buses: &[String]) -> Option<String> {
    let mut selected = now.to_owned();
    choice(ui, id, &mut selected, buses);
    (selected != now && !selected.is_empty()).then_some(selected)
}
impl Mixer {
    fn fader(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        value: Rational,
        min: f32,
        max: f32,
        label: &str,
    ) -> Option<Rational> {
        let pending = self
            .faders
            .entry(id.into())
            .or_insert(value.to_f64() as f32);
        let r = ui.add(
            egui::Slider::new(pending, min..=max)
                .text(label)
                .fixed_decimals(3),
        );
        // One transaction at release, not one per pointer move.
        if r.drag_stopped() || (r.changed() && !r.dragged() && !r.is_pointer_button_down_on()) {
            Rational::new((*pending * 1000.0).round() as i64, 1000).ok()
        } else {
            None
        }
    }
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        session: &EditingSession,
        transport: &mut Transport,
    ) -> Option<Action> {
        let (revision, loaded) = session.valid()?;
        let doc = loaded.document();
        let current = revision == session.revision();
        if self.revision != Some(revision) {
            self.revision = Some(revision);
            self.faders.clear();
        }
        let buses: Vec<_> = doc
            .buses
            .iter()
            .map(|b| b.id().as_str().to_owned())
            .collect();
        let mut action = None;
        ui.label(format!(
            "Mixer r{revision} · base gain/pan · {}",
            if current {
                "editable"
            } else {
                "stale; edits disabled"
            }
        ));
        ui.label("Mute / Solo are transient audition settings. Apply latest to hear changes; WAV export ignores them.");
        if ui.button("Clear audition flags").clicked() {
            transport.monitor = Default::default();
        }
        egui::ScrollArea::vertical().show(ui,|ui|{
            egui::ScrollArea::horizontal().id_salt("channel-strips").show(ui,|ui|{
                ui.horizontal_top(|ui|{
                    for bus in &doc.buses {
                        let id=bus.id().as_str();
                        ui.push_id(id,|ui|{
                            ui.group(|ui|{
                                ui.set_min_width(150.0);ui.set_max_width(180.0);
                                ui.strong(local(id));ui.label(format!("{:?}",bus.kind()));
                                if let Some(peak)=transport.meter(id){ui.add(egui::ProgressBar::new(peak.min(1.0)).text(format!("{peak:.3} peak")));}else{ui.label("Peak unavailable");}
                                let mut mute=transport.monitor.muted.contains(id);
                                if ui.checkbox(&mut mute,"Mute").changed(){if mute{transport.monitor.muted.insert(id.into());}else{transport.monitor.muted.remove(id);}}
                                let solo=transport.monitor.solo.as_deref()==Some(id);
                                if ui.selectable_label(solo,"Solo input subtree").clicked(){transport.monitor.solo=if solo{None}else{Some(id.into())};}
                                ui.add_enabled_ui(current,|ui|{
                                    ui.label(format!("Gain {}",bus.gain().get()));
                                    if let Some(gain)=self.fader(ui,&format!("{id}/gain"),bus.gain().get(),0.0,1.0,"gain") {action=Some(Action::Commands(revision,vec![C::SetBusGain{bus_id:id.into(),gain}]));}
                                    ui.label(format!("Pan {}",bus.pan().get()));
                                    if let Some(pan)=self.fader(ui,&format!("{id}/pan"),bus.pan().get(),-1.0,1.0,"pan") {action=Some(Action::Commands(revision,vec![C::SetBusPan{bus_id:id.into(),pan}]));}
                                    if let Some(out)=bus.output(){ui.label("Output");let choices:Vec<_>=buses.iter().filter(|b|b.as_str()!=id).cloned().collect();if let Some(output)=route_selector(ui,"output",out.as_str(),&choices){action=Some(Action::Commands(revision,vec![C::SetBusOutput{bus_id:id.into(),output}]));}}else{ui.label("Terminal output");}
                                });
                                if doc.automation.iter().any(|a|a.target().bus()==bus.id()){ui.label("Automated · fader is base");}
                            });
                        });
                    }
                });
            });
            ui.separator();
            ui.collapsing("Routing graph",|ui|{routing(ui,doc);});
            ui.collapsing("Track outputs",|ui|{
                for track in &doc.tracks {ui.push_id(track.id().as_str(),|ui|{ui.horizontal(|ui|{ui.label(track.id().as_str());ui.add_enabled_ui(current,|ui|{if let Some(output)=route_selector(ui,"track-out",track.output().as_str(),&buses){action=Some(Action::Commands(revision,vec![C::SetTrackOutput{track_id:track.id().as_str().into(),output}]));}});});});}
            });
            ui.collapsing("Sends",|ui|{
                for send in &doc.sends {let id=send.id().as_str();ui.push_id(id,|ui|{ui.horizontal_wrapped(|ui|{
                    ui.label(format!("{}: {} →",local(id),local(send.source().as_str())));
                    ui.add_enabled_ui(current,|ui|{if let Some(destination)=route_selector(ui,"dest",send.destination().as_str(),&buses){action=Some(Action::Commands(revision,vec![C::SetSendDestination{send_id:id.into(),destination}]));}if let Some(gain)=self.fader(ui,id,send.gain().get(),0.0,1.0,"send"){action=Some(Action::Commands(revision,vec![C::SetSendGain{send_id:id.into(),gain}]));}});
                    ui.label(if send.is_delayed(){"delayed"}else{"direct"});
                });});}
            });
            ui.collapsing("Create bus / send",|ui|{
                ui.horizontal_wrapped(|ui|{
                    ui.label("Bus name");ui.text_edit_singleline(&mut self.bus_name);choice(ui,"kind",&mut self.bus_kind,&["channel".into(),"group".into(),"aux".into()]);choice(ui,"parent",&mut self.bus_output,&buses);
                    if ui.add_enabled(current&&identifier(&self.bus_name)&&!self.bus_output.is_empty(),egui::Button::new("Create bus")).clicked(){action=Some(Action::Append(revision,format!("bus {} = {}(output: {}, gain: 1, pan: 0)",self.bus_name,self.bus_kind,local(&self.bus_output))));}
                });
                ui.horizontal_wrapped(|ui|{
                    ui.label("Send name");ui.text_edit_singleline(&mut self.send_name);choice(ui,"send-src",&mut self.send_source,&buses);ui.label("→");choice(ui,"send-dst",&mut self.send_dest,&buses);ui.add(egui::DragValue::new(&mut self.send_delay).range(0..=64).suffix(" blocks"));
                    if ui.add_enabled(current&&identifier(&self.send_name)&&!self.send_source.is_empty()&&!self.send_dest.is_empty(),egui::Button::new("Create send")).clicked(){let delay=if self.send_delay==0{String::new()}else{format!(", delay: {} blocks",self.send_delay)};action=Some(Action::Append(revision,format!("send {} = {} -> {}(gain: 1/4{})",self.send_name,local(&self.send_source),local(&self.send_dest),delay)));}
                });
                ui.label("Domain validation rejects invalid routing and feedback; no partial commit.");
            });
            ui.collapsing("Automation lanes",|ui|{
                let lanes:Vec<_>=doc.automation.iter().map(|a|a.id().as_str().to_owned()).collect();choice(ui,"lane",&mut self.lane,&lanes);
                if let Some(lane)=doc.automation.iter().find(|l|l.id().as_str()==self.lane){
                    ui.label(format!("{}.{:?} · {} · depth {}",lane.target().bus().as_str(),lane.target().kind(),lane.clock().as_str(),lane.depth().get()));
                    let points=lane.points();
                    if !points.is_empty(){
                        self.point=self.point.min(points.len()-1);
                        let (rect,response)=ui.allocate_exact_size(Vec2::new(ui.available_width().max(120.0),100.0),egui::Sense::click());let painter=ui.painter_at(rect);
                        let end=points.last().unwrap().position_beats().to_f64().max(0.001);
                        let coords:Vec<_>=points.iter().map(|p|Pos2::new(rect.left()+((p.position_beats().to_f64()/end) as f32)*rect.width(),rect.center().y-(p.value().get().to_f64() as f32)*rect.height()/2.0)).collect();
                        painter.rect_filled(rect,0.0,Color32::from_gray(25));painter.line_segment([rect.left_center(),rect.right_center()],Stroke::new(1.0_f32,Color32::GRAY));
                        for pair in coords.windows(2){painter.line_segment([pair[0],pair[1]],Stroke::new(2.0_f32,Color32::LIGHT_BLUE));}
                        for (i,p) in coords.iter().enumerate(){painter.circle_filled(*p,4.0,if i==self.point{Color32::YELLOW}else{Color32::LIGHT_BLUE});if response.clicked()&&response.interact_pointer_pos().is_some_and(|q|q.distance(*p)<8.0){self.point=i;}}
                        ui.add(egui::DragValue::new(&mut self.point).range(0..=points.len()-1).prefix("Point "));
                        let key=(self.lane.clone(),self.point,revision);if self.point_key.as_ref()!=Some(&key){self.point_key=Some(key);self.point_pos=points[self.point].position_beats().to_string();self.point_value=points[self.point].value().get().to_string();}
                        ui.horizontal_wrapped(|ui|{ui.label("Beat");ui.text_edit_singleline(&mut self.point_pos);ui.label("Value");ui.text_edit_singleline(&mut self.point_value);if ui.add_enabled(current,egui::Button::new("Set point")).clicked(){if let(Some(position),Some(value))=(parse_exact(&self.point_pos),parse_exact(&self.point_value)){action=Some(Action::Commands(revision,vec![C::SetAutomationPoint{lane_id:self.lane.clone(),index:self.point,position,value}]));}else{self.status="Use exact rational numbers".into();}}});
                    }
                    if ui.button("Source lane").clicked(){action=Some(Action::Source(self.lane.clone()));}
                }else{ui.label("No automation lanes");}
            });
            ui.collapsing("CLAP / plugin graph",|ui|{
                if let Some(p)=&transport.prepared {
                    for (name,present) in &p.plugin_names {
                        ui.horizontal(|ui| {
                            ui.label(format!("{} · {}",name,if *present{"binary present (not proof of successful host)"}else{"missing / fail-open"}));
                            let mut disabled=transport.monitor.bypassed_plugins.contains(name);
                            if ui.checkbox(&mut disabled,"Audition bypass").changed(){if disabled{transport.monitor.bypassed_plugins.insert(name.clone());}else{transport.monitor.bypassed_plugins.remove(name);}}
                        });
                    }
                }
                if let Some((processed,bypassed,failed))=transport.plugin_counts(){ui.label(format!("Live chain counters: processed {processed} · bypassed {bypassed} · failed {failed}"));}
                if ui.button("Open plugins.mcore").clicked(){action=Some(Action::Source("plugins.mcore".into()));}
                ui.label("Plugin execution uses the existing isolated host. No ABI/parameter automation changes.");
            });
            if !self.status.is_empty(){ui.label(&self.status);}
        });
        action
    }
}
fn routing(ui: &mut egui::Ui, doc: &ProjectDocument) {
    if doc.buses.is_empty() {
        return;
    }
    let mut depths = BTreeMap::new();
    for bus in &doc.buses {
        let mut depth = 0;
        let mut cursor = bus.output();
        while let Some(id) = cursor {
            depth += 1;
            if depth > doc.buses.len() {
                break;
            }
            cursor = doc
                .buses
                .iter()
                .find(|b| b.id() == id)
                .and_then(|b| b.output());
        }
        depths.insert(bus.id().as_str(), depth);
    }
    let max = depths.values().copied().max().unwrap_or(0);
    let mut counts = BTreeMap::<usize, usize>::new();
    let mut positions = BTreeMap::new();
    for bus in &doc.buses {
        let depth = depths[bus.id().as_str()];
        let n = counts.entry(depth).or_default();
        positions.insert(
            bus.id().as_str(),
            Vec2::new((max - depth) as f32 * 160.0 + 65.0, *n as f32 * 50.0 + 25.0),
        );
        *n += 1;
    }
    let height = counts.values().copied().max().unwrap_or(1) as f32 * 50.0;
    egui::ScrollArea::both().max_height(250.0).show(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(
            Vec2::new((max + 1) as f32 * 160.0, height),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(rect);
        for bus in &doc.buses {
            if let Some(out) = bus.output() {
                if let (Some(a), Some(b)) = (
                    positions.get(bus.id().as_str()),
                    positions.get(out.as_str()),
                ) {
                    let start = rect.min + *a;
                    let end = rect.min + *b;
                    painter.arrow(
                        start,
                        end - start,
                        Stroke::new(1.5_f32, Color32::LIGHT_BLUE),
                    );
                }
            }
        }
        for send in &doc.sends {
            if let (Some(a), Some(b)) = (
                positions.get(send.source().as_str()),
                positions.get(send.destination().as_str()),
            ) {
                let start = rect.min + *a + Vec2::new(0.0, 12.0);
                let end = rect.min + *b + Vec2::new(0.0, 12.0);
                painter.arrow(
                    start,
                    end - start,
                    Stroke::new(
                        1.0_f32,
                        if send.is_delayed() {
                            Color32::YELLOW
                        } else {
                            Color32::LIGHT_GREEN
                        },
                    ),
                );
            }
        }
        for bus in &doc.buses {
            let center = rect.min + positions[bus.id().as_str()];
            painter.rect_filled(
                egui::Rect::from_center_size(center, Vec2::new(112.0, 26.0)),
                3.0,
                if bus.kind() == BusKind::Master {
                    Color32::from_rgb(78, 90, 120)
                } else {
                    Color32::from_gray(55)
                },
            );
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                local(bus.id().as_str()),
                egui::FontId::monospace(11.0),
                Color32::WHITE,
            );
        }
    });
    ui.label("Blue: main output · Green: send · Yellow: delayed send");
}
