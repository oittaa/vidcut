use eframe::egui::{self, Align, Layout, RichText, Sense, Stroke, StrokeKind, UiBuilder, vec2};
use egui_phosphor::regular::{ARROWS_LEFT_RIGHT, PLUS, X};
use serde_json::{Value, json};
use vidcut_project::equalizer::track as equalizer;
use vidcut_project::model::{
    AudioPlugin, Bus, EffectsOrder, Insert, InsertEffect, NoiseReduction, Project, Reverb,
    Sidechain, TrackDynamics, TrackEqualizer, TrackView,
};

use super::theme;
use super::track_leveler::ON;
use super::workspace::{Workspace, dim};
use vidcut_project::lookup;
use vidcut_project::lookup::inserts::INSERTS_MOST;

const EFFECTS: [InsertEffect; 2] = [InsertEffect::NoiseReduction, InsertEffect::Reverb];

#[derive(Debug, Clone, PartialEq)]
pub enum Applies {
    Clips(Vec<String>),
    Insert {
        track: String,
        n: usize,
        was: Vec<Insert>,
    },
}

impl Applies {
    pub(super) fn request(&self, key: &str, settings: Value) -> (&'static str, Value) {
        match self {
            Self::Clips(clips) => ("clip.set", json!({ "clips": clips, key: settings })),
            Self::Insert { track, n, .. } => (
                "insert.set",
                json!({ "track": track, "insert": n, key: settings }),
            ),
        }
    }

    pub(super) fn gone(&self, p: Option<&Project>) -> bool {
        let Self::Insert { track, n, was } = self else {
            return false;
        };
        let Some(now) = p.and_then(|p| {
            p.track(track)
                .map(|t| t.inserts.clone())
                .or_else(|| p.bus(track).map(|b| b.inserts))
        }) else {
            return true;
        };
        let kinds = |l: &[Insert]| l.iter().map(Insert::effect).collect::<Vec<_>>();
        kinds(&now) != kinds(was) || now.get(n - 1) != was.get(n - 1)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CopiedEffect {
    NoiseReduction(NoiseReduction),
    Reverb(Reverb),
    Plugin(AudioPlugin),
}

#[derive(Debug, Clone)]
pub enum Copied {
    Track(Box<CopiedTrack>),
    Bus(Box<CopiedBus>),
}

#[derive(Debug, Clone)]
pub struct CopiedTrack {
    inserts: Vec<Insert>,
    effects_order: EffectsOrder,
    trim_db: f64,
    polarity: bool,
    volume_db: f64,
    pan: f64,
    pan_on: bool,
    dynamics: Option<TrackDynamics>,
    equalizer: Option<TrackEqualizer>,
}

#[derive(Debug, Clone)]
pub struct CopiedBus {
    inserts: Vec<Insert>,
    effects_order: EffectsOrder,
    volume_db: f64,
    pan: f64,
    dynamics: Option<TrackDynamics>,
}

fn dynamics_request(
    p: Option<&Project>,
    target: &str,
    bus: bool,
    copied: Option<&TrackDynamics>,
    had: bool,
) -> Option<Value> {
    let Some(copied) = copied else {
        return had.then_some(Value::Null);
    };
    let mut to = copied.clone();
    if bus {
        to.expander.on = false;
    }
    if let Some(p) = p {
        let valid = match bus {
            false => {
                vidcut_project::dynamics::checked_source(p, target, to.sidechain.source.as_deref())
                    .is_ok()
            }
            true => {
                let mut buses = p.buses().into_owned();
                let ok = vidcut_project::dynamics::checked_bus_source(
                    p,
                    &buses,
                    target,
                    to.sidechain.source.as_deref(),
                )
                .is_ok();
                if ok && let Some(i) = Bus::position(&buses, target) {
                    buses[i].dynamics = Some(to.clone());
                    lookup::buses::order(&buses).is_some()
                } else {
                    ok
                }
            }
        };
        if !valid {
            to.sidechain = Sidechain::default();
        }
    }
    let mut v = json!({
        "on": to.on,
        "compressor": to.compressor,
        "limiter": to.limiter,
        "makeup_db": to.makeup_db,
        "sidechain": {
            "on": to.sidechain.on,
            "source": to.sidechain.source,
        },
    });
    if !bus {
        v["expander"] = json!(to.expander);
    }
    Some(v)
}

impl Copied {
    fn of_track(t: TrackView<'_>) -> Self {
        Self::Track(Box::new(CopiedTrack {
            inserts: t.inserts.clone(),
            effects_order: t.effects_order,
            trim_db: t.trim_db,
            polarity: t.polarity,
            volume_db: t.volume_db,
            pan: t.pan,
            pan_on: t.pan_on,
            dynamics: t.dynamics.clone(),
            equalizer: t.equalizer.clone(),
        }))
    }

    fn of_bus(b: &Bus) -> Self {
        Self::Bus(Box::new(CopiedBus {
            inserts: b.inserts.clone(),
            effects_order: b.effects_order,
            volume_db: b.volume_db,
            pan: b.pan,
            dynamics: b.dynamics.clone(),
        }))
    }

    fn track_request(&self, p: Option<&Project>, t: TrackView<'_>) -> Option<Value> {
        let Self::Track(c) = self else {
            return None;
        };
        let mut v = json!({
            "track": t.id,
            "inserts": c.inserts,
            "effects_order": c.effects_order,
            "trim_db": c.trim_db,
            "polarity": c.polarity,
            "volume_db": c.volume_db,
            "pan": c.pan,
            "pan_on": c.pan_on,
        });
        if let Some(d) =
            dynamics_request(p, &t.id, false, c.dynamics.as_ref(), t.dynamics.is_some())
        {
            v["dynamics"] = d;
        }
        match (&c.equalizer, &t.equalizer) {
            (None, None) => {}
            (None, Some(_)) => v["equalizer"] = Value::Null,
            (Some(to), from) => {
                let base = from.clone().unwrap_or_else(equalizer::first);
                match (super::track_equalizer::change(&base, to), from) {
                    (Some(set), _) => v["equalizer"] = set,
                    (None, None) => v["equalizer"] = json!({}),
                    (None, Some(_)) => {}
                }
            }
        }
        Some(v)
    }

    fn bus_request(&self, p: Option<&Project>, b: &Bus) -> Option<Value> {
        let Self::Bus(c) = self else {
            return None;
        };
        let id = b.id();
        let mut v = json!({
            "bus": id,
            "inserts": c.inserts,
            "effects_order": c.effects_order,
            "volume_db": c.volume_db,
            "pan": c.pan,
        });
        if let Some(d) = dynamics_request(p, &id, true, c.dynamics.as_ref(), b.dynamics.is_some()) {
            v["dynamics"] = d;
        }
        Some(v)
    }

    pub(super) fn paste_selected_request(
        &self,
        p: &Project,
        selected: &[String],
    ) -> Option<(&'static str, Value)> {
        let mut commands = Vec::new();
        match self {
            Self::Track(_) => {
                for t in p.tracks.iter().filter(|t| t.has_sound()) {
                    if selected.iter().any(|id| id == &t.id)
                        && let Some(params) = self.track_request(Some(p), t)
                    {
                        commands.push(("track.set", params));
                    }
                }
            }
            Self::Bus(_) => {
                let buses = p.buses();
                for b in buses.iter() {
                    let id = b.id();
                    if selected.iter().any(|s| s == &id)
                        && let Some(params) = self.bus_request(Some(p), b)
                    {
                        commands.push(("bus.set", params));
                    }
                }
            }
        }
        match commands.len() {
            0 => None,
            1 => commands.into_iter().next(),
            _ => {
                let batch: Vec<Value> = commands
                    .into_iter()
                    .map(|(method, params)| json!({ "method": method, "params": params }))
                    .collect();
                Some((
                    "apply",
                    json!({ "commands": batch, "label": "Paste to Selected" }),
                ))
            }
        }
    }
}

struct StripInserts<'a> {
    id: String,
    bus: bool,
    channels: usize,
    effects_in: bool,
    inserts: &'a [Insert],
}

impl<'a> StripInserts<'a> {
    fn track(t: TrackView<'a>) -> Self {
        Self {
            id: t.id.clone(),
            bus: false,
            channels: t.format.channels(),
            effects_in: t.effects_in,
            inserts: &t.head.inserts,
        }
    }

    fn bus(b: &'a Bus) -> Self {
        Self {
            id: b.id(),
            bus: true,
            channels: b.format.channels(),
            effects_in: b.effects_in,
            inserts: &b.inserts,
        }
    }

    fn takes(&self, e: InsertEffect) -> bool {
        e != InsertEffect::Reverb || self.channels <= vidcut_project::reverb::MOST_CHANNELS
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Dragged {
    track: String,
    bus: bool,
    insert: usize,
}

type Asked = Option<(&'static str, Value)>;

pub(super) fn title(e: InsertEffect) -> &'static str {
    match e {
        InsertEffect::NoiseReduction => "Noise Reduction",
        InsertEffect::Reverb => "Reverb",
        InsertEffect::Plugin => "Audio Plugin",
    }
}

fn moved(d: &Dragged, track: &str, to: Option<usize>, copy: bool) -> Asked {
    if d.track == track && to == Some(d.insert) && !copy {
        return None;
    }
    let mut params = json!({ "track": d.track, "insert": d.insert });
    if d.track != track {
        params["to_track"] = json!(track);
    }
    if let Some(n) = to {
        params["to"] = json!(n);
    }
    if copy {
        params["copy"] = json!(true);
    }
    Some(("insert.move", params))
}

fn dropped(
    ui: &egui::Ui,
    r: &egui::Response,
    strip: &StripInserts<'_>,
    to: Option<usize>,
) -> Asked {
    if let Some(d) = r.dnd_hover_payload::<Dragged>()
        && d.bus == strip.bus
    {
        let stroke = Stroke::new(2.0, theme::colors().accent);
        ui.painter()
            .rect_stroke(r.rect, 2.0, stroke, StrokeKind::Inside);
    }
    let d = r.dnd_release_payload::<Dragged>()?;
    if d.bus != strip.bus {
        return None;
    }
    let copy = ui.input(|i| i.modifiers.alt);
    moved(&d, &strip.id, to, copy)
}

impl Workspace {
    pub(super) fn inserts_row(&mut self, ui: &mut egui::Ui, t: TrackView<'_>) {
        self.strip_inserts_row(ui, &StripInserts::track(t));
    }

    pub(super) fn bus_inserts_row(&mut self, ui: &mut egui::Ui, b: &Bus) {
        self.strip_inserts_row(ui, &StripInserts::bus(b));
    }

    fn strip_inserts_row(&mut self, ui: &mut egui::Ui, s: &StripInserts<'_>) {
        let mut asked: Asked = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.label(dim("Effects"));
            let text = RichText::new("In").small();
            let text = if s.effects_in { text.color(ON) } else { text };
            let r = ui.selectable_label(s.effects_in, text);
            if r.on_hover_text("Effects In").clicked() {
                asked = Some(if s.bus {
                    (
                        "bus.set",
                        json!({ "bus": s.id, "effects_in": !s.effects_in }),
                    )
                } else {
                    (
                        "track.set",
                        json!({ "track": s.id, "effects_in": !s.effects_in }),
                    )
                });
            }
        });
        for (k, i) in s.inserts.iter().enumerate() {
            if let Some(a) = self.insert_slot(ui, s, k + 1, i) {
                asked = Some(a);
            }
        }
        if s.inserts.len() < INSERTS_MOST {
            let plugin_groups = self.plugins_ui.enabled_by_category();
            let r = ui
                .menu_button(PLUS, |ui| {
                    for e in EFFECTS {
                        if ui
                            .add_enabled(s.takes(e), egui::Button::new(title(e)))
                            .clicked()
                        {
                            asked = Some(("insert.add", json!({ "track": s.id, "effect": e })));
                            ui.close();
                        }
                    }
                    ui.separator();
                    super::plugin_window::plugin_category_menu(ui, &plugin_groups, |info| {
                        asked = Some((
                            "insert.add",
                            json!({
                                "track": s.id,
                                "effect": InsertEffect::Plugin,
                                "plugin": info.id,
                                "format": info.format,
                            }),
                        ));
                    });
                })
                .response
                .on_hover_text("Add Effect");
            if let Some(a) = dropped(ui, &r, s, None) {
                asked = Some(a);
            }
        }
        if let Some((method, params)) = asked {
            self.send(method, params);
        }
    }

    fn insert_slot(
        &mut self,
        ui: &mut egui::Ui,
        s: &StripInserts<'_>,
        n: usize,
        i: &Insert,
    ) -> Asked {
        let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let drag = ui.interact(rect, egui::Id::unique(("insert", &s.id, n)), Sense::drag());
        if drag.drag_started() {
            drag.dnd_set_drag_payload(Dragged {
                track: s.id.clone(),
                bus: s.bus,
                insert: n,
            });
        }
        let mut asked = dropped(ui, &drag, s, Some(n));
        let carrying = egui::DragAndDrop::has_any_payload(ui.ctx());
        let mut slot = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        slot.spacing_mut().item_spacing.x = 2.0;
        let effect = i.effect();
        let menu = (self.mixer.menu.as_ref()).is_some_and(|(id, k)| *id == s.id && *k == n);
        if carrying || !(menu || slot.rect_contains_pointer(rect)) {
            let text = RichText::new(i.label()).small();
            slot.add(
                egui::Label::new(match s.effects_in && i.heard() && s.takes(effect) {
                    true => text.color(ON),
                    false => text.italics().color(theme::colors().text_dim),
                })
                .truncate()
                .selectable(false),
            );
            return asked;
        }
        let on = i.on();
        let dot = RichText::new("●")
            .small()
            .color(if on { ON } else { theme::colors().text_dim });
        let tip = if on { "Disable" } else { "Enable" };
        if slot.small_button(dot).on_hover_text(tip).clicked() {
            asked = Some((
                "insert.set",
                json!({ "track": s.id, "insert": n, "on": !on }),
            ));
        }
        if slot.small_button("Controls").clicked() {
            let _ = self.open_insert(&s.id, n, None);
        }
        let plugin_groups = self.plugins_ui.enabled_by_category();
        let r = slot.menu_button(RichText::new(ARROWS_LEFT_RIGHT).small(), |ui| {
            for e in EFFECTS.into_iter().filter(|&e| e != effect) {
                if ui
                    .add_enabled(s.takes(e), egui::Button::new(title(e)))
                    .clicked()
                {
                    asked = Some((
                        "insert.set",
                        json!({ "track": s.id, "insert": n, "effect": e }),
                    ));
                    ui.close();
                }
            }
            ui.separator();
            super::plugin_window::plugin_category_menu(ui, &plugin_groups, |info| {
                asked = Some((
                    "insert.set",
                    json!({
                        "track": s.id,
                        "insert": n,
                        "effect": InsertEffect::Plugin,
                        "plugin": {
                            "id": info.id,
                            "format": info.format,
                            "name": info.name,
                        },
                    }),
                ));
            });
        });
        r.response.on_hover_text("Replace");
        match r.inner.is_some() {
            true => self.mixer.menu = Some((s.id.clone(), n)),
            false if menu => self.mixer.menu = None,
            false => {}
        }
        if slot
            .small_button(RichText::new(X).small())
            .on_hover_text("Delete")
            .clicked()
        {
            asked = Some(("insert.remove", json!({ "track": s.id, "insert": n })));
        }
        asked
    }

    pub(super) fn open_insert(
        &mut self,
        track: &str,
        n: usize,
        native: Option<bool>,
    ) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let (list, channels): (Vec<Insert>, usize) = if let Some(b) = p.bus(track) {
            (b.inserts, b.format.channels())
        } else if let Some(t) = p.track(track) {
            (t.inserts.clone(), t.format.channels())
        } else {
            return Err(format!("no track or bus {track}"));
        };
        let i = n
            .checked_sub(1)
            .and_then(|k| list.get(k))
            .ok_or_else(|| format!("{track} has no insert {n}"))?
            .clone();
        let applies = Applies::Insert {
            track: track.to_string(),
            n,
            was: list,
        };
        let rate = p.flat_settings().sample_rate.max(8_000);
        let ch = (channels as u16).max(1);
        match &i {
            Insert::NoiseReduction(settings) => self.open_noise_with(applies, *settings),
            Insert::Reverb(settings) => self.open_reverb_with(applies, *settings),
            Insert::Plugin(plug) => {
                self.open_insert_plugin(track, n, plug.clone(), rate, ch, native)
            }
        }
        Ok(())
    }

    pub(super) fn close_insert(&mut self) {
        if self.timeline.reverb.as_ref().is_some_and(|d| d.on_insert()) {
            self.timeline.reverb = None;
        }
        if self.timeline.noise.as_ref().is_some_and(|d| d.on_insert()) {
            self.timeline.noise = None;
        }
        if self.timeline.plugin.as_ref().is_some_and(|d| d.on_insert()) {
            self.timeline.plugin = None;
        }
    }

    pub(super) fn insert_open(&self) -> bool {
        self.timeline.reverb.as_ref().is_some_and(|d| d.on_insert())
            || self.timeline.noise.as_ref().is_some_and(|d| d.on_insert())
            || self.timeline.plugin.as_ref().is_some_and(|d| d.on_insert())
    }

    pub(super) fn strip_menu(&mut self, ui: &mut egui::Ui, t: TrackView<'_>) {
        if ui.button("Inspect Track").clicked() {
            let _ = self.inspect_audio_track(Some(&t.id), ui.ctx());
            ui.close();
        }
        ui.separator();
        if ui.button("Copy").clicked() {
            self.mixer.copied = Some(Copied::of_track(t));
            ui.close();
        }
        let project = self.project_shared();
        let pasted = self
            .mixer
            .copied
            .as_ref()
            .and_then(|c| c.track_request(project.as_deref(), t));
        if ui
            .add_enabled(pasted.is_some(), egui::Button::new("Paste"))
            .clicked()
        {
            if let Some(params) = pasted {
                self.send("track.set", params);
            }
            ui.close();
        }
        let pasted_selected = self
            .mixer
            .copied
            .as_ref()
            .zip(project.as_deref())
            .and_then(|(c, p)| c.paste_selected_request(p, &self.mixer.selected));
        if ui
            .add_enabled(
                pasted_selected.is_some(),
                egui::Button::new("Paste to Selected"),
            )
            .clicked()
        {
            if let Some((method, params)) = pasted_selected {
                self.send(method, params);
            }
            ui.close();
        }
    }

    pub(super) fn bus_strip_menu(&mut self, ui: &mut egui::Ui, b: &Bus) {
        if ui.button("Copy").clicked() {
            self.mixer.copied = Some(Copied::of_bus(b));
            ui.close();
        }
        let project = self.project_shared();
        let pasted = self
            .mixer
            .copied
            .as_ref()
            .and_then(|c| c.bus_request(project.as_deref(), b));
        if ui
            .add_enabled(pasted.is_some(), egui::Button::new("Paste"))
            .clicked()
        {
            if let Some(params) = pasted {
                self.send("bus.set", params);
            }
            ui.close();
        }
        let pasted_selected = self
            .mixer
            .copied
            .as_ref()
            .zip(project.as_deref())
            .and_then(|(c, p)| c.paste_selected_request(p, &self.mixer.selected));
        if ui
            .add_enabled(
                pasted_selected.is_some(),
                egui::Button::new("Paste to Selected"),
            )
            .clicked()
        {
            if let Some((method, params)) = pasted_selected {
                self.send(method, params);
            }
            ui.close();
        }
        ui.separator();
        ui.menu_button("Change Bus Color", |ui| {
            if let Some(color) = super::theme::track_color_menu(ui, b.color.as_deref()) {
                self.send("bus.set", json!({ "bus": b.id(), "color": color }));
                ui.close();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::Copied;
    use crate::bridge;
    use serde_json::json;
    use vidcut_project::model::{
        Bus, Project, Settings, Sidechain, Track, TrackDynamics, TrackFormat, TrackKind, Tracks,
    };

    #[test]
    fn pasting_track_without_sidechain_explicitly_clears_target_sidechain() {
        let mut p = Project::new(Settings::default());
        p.tracks.push(Track::new("A1", TrackKind::Audio));
        p.tracks.push(Track::new("A2", TrackKind::Audio));
        let mut src = Track::new("A1", TrackKind::Audio);
        src.dynamics = Some(vidcut_project::dynamics::first());
        let mut dst = Track::new("A2", TrackKind::Audio);
        dst.dynamics = Some(TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some("A1".into()),
            },
            ..vidcut_project::dynamics::first()
        });
        let req = Copied::of_track(Tracks::from(vec![src]).at(0))
            .track_request(Some(&p), Tracks::from(vec![dst]).at(0))
            .unwrap();
        assert_eq!(
            req["dynamics"]["sidechain"],
            json!({ "on": false, "source": null })
        );
    }

    #[test]
    fn pasting_track_clears_self_sidechain_instead_of_failing() {
        let mut p = Project::new(Settings::default());
        p.tracks.push(Track::new("A1", TrackKind::Audio));
        p.tracks.push(Track::new("A2", TrackKind::Audio));
        let mut src = Track::new("A1", TrackKind::Audio);
        src.dynamics = Some(TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some("A2".into()),
            },
            ..vidcut_project::dynamics::first()
        });
        let dst = Track::new("A2", TrackKind::Audio);
        let req = Copied::of_track(Tracks::from(vec![src]).at(0))
            .track_request(Some(&p), Tracks::from(vec![dst]).at(0))
            .unwrap();
        assert_eq!(
            req["dynamics"]["sidechain"],
            json!({ "on": false, "source": null })
        );
    }

    #[test]
    fn pasting_bus_clears_cyclic_sidechain_instead_of_failing() {
        let mut p = Project::new(Settings::default());
        let b1 = Bus::first();
        let mut b2 = Bus::new(2, TrackFormat::Stereo);
        b2.outputs = vec!["B1".into()];
        let mut b3 = Bus::new(3, TrackFormat::Stereo);
        b3.dynamics = Some(TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some("B1".into()),
            },
            ..vidcut_project::dynamics::first()
        });
        let mut tl = p.new_timeline("Timeline 1".into(), String::new());
        tl.buses = Some(vec![b1, b2.clone(), b3.clone()]);
        p.add_timeline(tl);
        let req = Copied::of_bus(&b3).bus_request(Some(&p), &b2).unwrap();
        assert_eq!(
            req["dynamics"]["sidechain"],
            json!({ "on": false, "source": null })
        );
        assert!(req["dynamics"].get("expander").is_none());
    }

    #[test]
    fn paste_to_selected_batches_selected_tracks_and_skips_buses() {
        let mut p = Project::new(Settings::default());
        bridge::given(&mut p, json!([{ "method": "timeline.new", "params": {} }]));
        if p.track("A1").is_none() {
            p.tracks.push(Track::new("A1", TrackKind::Audio));
        }
        p.tracks.push(Track::new("A2", TrackKind::Audio));
        p.tracks.push(Track::new("A3", TrackKind::Audio));
        let mut src = Track::new("A1", TrackKind::Audio);
        src.volume_db = -6.0;
        let copied = Copied::of_track(Tracks::from(vec![src]).at(0));
        let one = copied
            .paste_selected_request(&p, &["A2".into(), "B1".into()])
            .unwrap();
        assert_eq!(one.0, "track.set");
        assert_eq!(one.1["track"], json!("A2"));
        assert_eq!(one.1["volume_db"], json!(-6.0));
        let many = copied
            .paste_selected_request(&p, &["A2".into(), "A3".into(), "B1".into()])
            .unwrap();
        assert_eq!(many.0, "apply");
        assert_eq!(many.1["label"], json!("Paste to Selected"));
        let cmds = many.1["commands"].as_array().unwrap();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0]["method"], json!("track.set"));
        assert_eq!(cmds[0]["params"]["track"], json!("A2"));
        assert_eq!(cmds[1]["params"]["track"], json!("A3"));
        assert!(copied.paste_selected_request(&p, &["B1".into()]).is_none());
    }

    #[test]
    fn paste_to_selected_batches_selected_buses_and_skips_tracks() {
        let mut p = Project::new(Settings::default());
        bridge::given(&mut p, json!([{ "method": "timeline.new", "params": {} }]));
        let mut b1 = Bus::first();
        b1.volume_db = -3.5;
        let b2 = Bus::new(2, TrackFormat::Stereo);
        let b3 = Bus::new(3, TrackFormat::Mono);
        *p.buses_mut().unwrap() = vec![b1.clone(), b2, b3];
        let copied = Copied::of_bus(&b1);
        let many = copied
            .paste_selected_request(&p, &["A1".into(), "B2".into(), "B3".into()])
            .unwrap();
        assert_eq!(many.0, "apply");
        let cmds = many.1["commands"].as_array().unwrap();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0]["method"], json!("bus.set"));
        assert_eq!(cmds[0]["params"]["bus"], json!("B2"));
        assert_eq!(cmds[0]["params"]["volume_db"], json!(-3.5));
        assert_eq!(cmds[1]["params"]["bus"], json!("B3"));
        assert!(copied.paste_selected_request(&p, &["A1".into()]).is_none());
    }
}
