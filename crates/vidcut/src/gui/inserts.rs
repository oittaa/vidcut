use eframe::egui::{self, Align, Layout, RichText, Sense, Stroke, StrokeKind, UiBuilder, vec2};
use egui_phosphor::regular::{ARROWS_LEFT_RIGHT, PLUS, X};
use serde_json::{Value, json};
use vidcut_core::equalizer::track as equalizer;
use vidcut_core::model::{Insert, InsertEffect, Project, Track, TrackDynamics, TrackEqualizer};
use vidcut_core::ops::inserts::INSERTS_MOST;

use super::theme;
use super::track_leveler::ON;
use super::workspace::{Workspace, dim};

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
        let Some(now) = p.and_then(|p| p.track(track)).map(|t| &t.inserts) else {
            return true;
        };
        let kinds = |l: &[Insert]| l.iter().map(Insert::effect).collect::<Vec<_>>();
        kinds(now) != kinds(was) || now.get(n - 1) != was.get(n - 1)
    }
}

#[derive(Debug, Clone)]
pub struct Copied {
    inserts: Vec<Insert>,
    volume_db: f64,
    pan: f64,
    pan_on: bool,
    dynamics: Option<TrackDynamics>,
    equalizer: Option<TrackEqualizer>,
}

impl Copied {
    fn of(t: &Track) -> Self {
        Self {
            inserts: t.inserts.clone(),
            volume_db: t.volume_db,
            pan: t.pan,
            pan_on: t.pan_on,
            dynamics: t.dynamics.clone(),
            equalizer: t.equalizer.clone(),
        }
    }

    fn request(&self, t: &Track) -> Value {
        let mut v = json!({
            "track": t.id,
            "inserts": self.inserts,
            "volume_db": self.volume_db,
            "pan": self.pan,
            "pan_on": self.pan_on,
            "dynamics": self.dynamics,
        });
        match (&self.equalizer, &t.equalizer) {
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
        v
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Dragged {
    track: String,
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

fn takes(t: &Track, e: InsertEffect) -> bool {
    e != InsertEffect::Reverb || t.format.channels() <= vidcut_core::reverb::MOST_CHANNELS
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

fn dropped(ui: &egui::Ui, r: &egui::Response, track: &str, to: Option<usize>) -> Asked {
    if r.dnd_hover_payload::<Dragged>().is_some() {
        let stroke = Stroke::new(2.0, theme::colors().accent);
        ui.painter()
            .rect_stroke(r.rect, 2.0, stroke, StrokeKind::Inside);
    }
    let d = r.dnd_release_payload::<Dragged>()?;
    let copy = ui.input(|i| i.modifiers.alt);
    moved(&d, track, to, copy)
}

impl Workspace {
    pub(super) fn inserts_row(&mut self, ui: &mut egui::Ui, t: &Track) {
        let mut asked: Asked = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.label(dim("Effects"));
            let text = RichText::new("In").small();
            let text = if t.effects_in { text.color(ON) } else { text };
            let r = ui.selectable_label(t.effects_in, text);
            if r.on_hover_text("Effects In").clicked() {
                asked = Some((
                    "track.set",
                    json!({ "track": t.id, "effects_in": !t.effects_in }),
                ));
            }
        });
        for (k, i) in t.inserts.iter().enumerate() {
            if let Some(a) = self.insert_slot(ui, t, k + 1, i) {
                asked = Some(a);
            }
        }
        if t.inserts.len() < INSERTS_MOST {
            let plugin_groups = self.plugins_ui.enabled_by_category();
            let r = ui
                .menu_button(PLUS, |ui| {
                    for e in EFFECTS {
                        if ui
                            .add_enabled(takes(t, e), egui::Button::new(title(e)))
                            .clicked()
                        {
                            asked = Some(("insert.add", json!({ "track": t.id, "effect": e })));
                            ui.close();
                        }
                    }
                    ui.separator();
                    super::plugin_window::plugin_category_menu(ui, &plugin_groups, |info| {
                        asked = Some((
                            "insert.add",
                            json!({
                                "track": t.id,
                                "effect": InsertEffect::Plugin,
                                "plugin": info.id,
                                "format": info.format,
                            }),
                        ));
                    });
                })
                .response
                .on_hover_text("Add Effect");
            if let Some(a) = dropped(ui, &r, &t.id, None) {
                asked = Some(a);
            }
        }
        if let Some((method, params)) = asked {
            self.send(method, params);
        }
    }

    fn insert_slot(&mut self, ui: &mut egui::Ui, t: &Track, n: usize, i: &Insert) -> Asked {
        let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let drag = ui.interact(rect, egui::Id::unique(("insert", &t.id, n)), Sense::drag());
        if drag.drag_started() {
            drag.dnd_set_drag_payload(Dragged {
                track: t.id.clone(),
                insert: n,
            });
        }
        let mut asked = dropped(ui, &drag, &t.id, Some(n));
        let carrying = egui::DragAndDrop::has_any_payload(ui.ctx());
        let mut slot = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        slot.spacing_mut().item_spacing.x = 2.0;
        let effect = i.effect();
        let menu = (self.mixer.menu.as_ref()).is_some_and(|(id, k)| *id == t.id && *k == n);
        if carrying || !(menu || slot.rect_contains_pointer(rect)) {
            let text = RichText::new(i.label()).small();
            slot.add(
                egui::Label::new(match t.effects_in && i.heard() && takes(t, effect) {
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
                json!({ "track": t.id, "insert": n, "on": !on }),
            ));
        }
        if slot.small_button("Controls").clicked() {
            let _ = self.open_insert(&t.id, n, None);
        }
        let plugin_groups = self.plugins_ui.enabled_by_category();
        let r = slot.menu_button(RichText::new(ARROWS_LEFT_RIGHT).small(), |ui| {
            for e in EFFECTS.into_iter().filter(|&e| e != effect) {
                if ui
                    .add_enabled(takes(t, e), egui::Button::new(title(e)))
                    .clicked()
                {
                    asked = Some((
                        "insert.set",
                        json!({ "track": t.id, "insert": n, "effect": e }),
                    ));
                    ui.close();
                }
            }
            ui.separator();
            super::plugin_window::plugin_category_menu(ui, &plugin_groups, |info| {
                asked = Some((
                    "insert.set",
                    json!({
                        "track": t.id,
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
            true => self.mixer.menu = Some((t.id.clone(), n)),
            false if menu => self.mixer.menu = None,
            false => {}
        }
        if slot
            .small_button(RichText::new(X).small())
            .on_hover_text("Delete")
            .clicked()
        {
            asked = Some(("insert.remove", json!({ "track": t.id, "insert": n })));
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
        let t = p.track(track).ok_or_else(|| format!("no track {track}"))?;
        let i = n
            .checked_sub(1)
            .and_then(|k| t.inserts.get(k))
            .ok_or_else(|| format!("{track} has no insert {n}"))?;
        let applies = Applies::Insert {
            track: track.to_string(),
            n,
            was: t.inserts.clone(),
        };
        let rate = p.flat_settings().sample_rate.max(8_000);
        let ch = (t.format.channels() as u16).max(1);
        match i {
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

    pub(super) fn strip_menu(&mut self, ui: &mut egui::Ui, t: &Track) {
        if ui.button("Copy").clicked() {
            self.mixer.copied = Some(Copied::of(t));
            ui.close();
        }
        let pasted = self.mixer.copied.as_ref().map(|c| c.request(t));
        if ui
            .add_enabled(pasted.is_some(), egui::Button::new("Paste"))
            .clicked()
        {
            if let Some(params) = pasted {
                self.send("track.set", params);
            }
            ui.close();
        }
    }
}
