use eframe::egui::{self, Align, Layout, RichText, Sense, Stroke, StrokeKind, UiBuilder, vec2};
use egui_phosphor::regular::{ARROWS_LEFT_RIGHT, PLUS, X};
use vidcut_commands::{
    BusSet, ClipRef, EditCommand, InsertAdd, InsertMove, InsertSet, OneOrMany, ProjectCommand,
    Request, SoundCommand, TimelineCommand, TrackOrBusRef, TrackSet,
};
use vidcut_project::equalizer::track as equalizer;
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    AudioPlugin, Bus, BusOrTrack, ClipId, EffectsOrder, Insert, InsertEffect, NoiseReduction,
    Project, Reverb, Sidechain, Strip, TrackDynamics, TrackEqualizer, TrackView,
};
use vidcut_project::sound_sets::{
    AudioPluginSet, CompressorSet, ExpanderSet, LimiterSet, NoiseReductionSet, ReverbSet,
    SidechainSet, TrackDynamicsSet, TrackEqualizerSet,
};

use super::track_leveler::ON;
use crate::controls::theme;
use crate::controls::theme::dim;
use crate::frame::workspace::Workspace;
use vidcut_project::lookup;
use vidcut_project::lookup::inserts::INSERTS_MOST;

const EFFECTS: [InsertEffect; 2] = [InsertEffect::NoiseReduction, InsertEffect::Reverb];

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Applies {
    Clips(Vec<ClipId>),
    Insert {
        track: BusOrTrack,
        n: usize,
        was: Vec<Insert>,
    },
}

impl Applies {
    pub(crate) fn noise_reduction(&self, set: NoiseReductionSet) -> Request {
        self.apply_set(
            set,
            |c, set| c.noise_reduction = Some(Some(set)),
            |i, set| i.noise_reduction = Some(set),
        )
    }

    pub(crate) fn reverb(&self, set: ReverbSet) -> Request {
        self.apply_set(
            set,
            |c, set| c.reverb = Some(Some(set)),
            |i, set| i.reverb = Some(set),
        )
    }

    fn apply_set<T>(
        &self,
        val: T,
        for_clips: impl FnOnce(&mut vidcut_commands::ClipSet, T),
        for_insert: impl FnOnce(&mut InsertSet, T),
    ) -> Request {
        match self {
            Self::Clips(clips) => {
                let mut cmd = vidcut_commands::ClipSet::new(OneOrMany::Many(
                    clips.iter().copied().map(ClipRef::Id).collect(),
                ));
                for_clips(&mut cmd, val);
                Request::Edit(EditCommand::ClipSet(cmd))
            }
            Self::Insert { track, n, .. } => {
                let mut cmd = InsertSet::new(TrackOrBusRef::Id(*track), *n);
                for_insert(&mut cmd, val);
                Request::Edit(EditCommand::InsertSet(cmd))
            }
        }
    }

    pub(crate) fn gone(&self, sheet_id: &SheetId, p: Option<&Project>) -> bool {
        let Self::Insert { track, n, was } = self else {
            return false;
        };
        let Some(now) = p.and_then(|p| match track {
            BusOrTrack::Track(id) => p.tracks(sheet_id).by_id(*id).map(|t| t.inserts.clone()),
            BusOrTrack::Bus(id) => p.bus(*id).map(|b| b.inserts),
        }) else {
            return true;
        };
        let kinds = |l: &[Insert]| l.iter().map(Insert::effect).collect::<Vec<_>>();
        kinds(&now) != kinds(was) || now.get(n - 1) != was.get(n - 1)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CopiedEffect {
    NoiseReduction(NoiseReduction),
    Reverb(Reverb),
    Plugin(AudioPlugin),
}

#[derive(Debug, Clone)]
pub(super) enum Copied {
    Track(Box<CopiedTrack>),
    Bus(Box<CopiedBus>),
}

#[derive(Debug, Clone)]
pub(super) struct CopiedTrack {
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
pub(super) struct CopiedBus {
    inserts: Vec<Insert>,
    effects_order: EffectsOrder,
    volume_db: f64,
    pan: f64,
    dynamics: Option<TrackDynamics>,
}

fn dynamics_set(
    sheet_id: &SheetId,
    p: Option<&Project>,
    target: BusOrTrack,
    copied: Option<&TrackDynamics>,
    had: bool,
) -> Option<Option<Box<TrackDynamicsSet>>> {
    let Some(copied) = copied else {
        return had.then_some(None);
    };
    let bus = target.is_bus();
    let mut to = copied.clone();
    if bus {
        to.expander.on = false;
    }
    if let Some(p) = p {
        let tracks = p.tracks(sheet_id);
        let valid = match target {
            BusOrTrack::Track(id) => vidcut_project::dynamics::checked_track_source(
                tracks,
                id,
                to.sidechain.source.as_ref(),
            )
            .is_ok(),
            BusOrTrack::Bus(id) => {
                let mut buses = p.buses().into_owned();
                let source = vidcut_project::dynamics::checked_bus_strip(
                    tracks,
                    &buses,
                    id,
                    to.sidechain.source.as_ref(),
                );
                match (source, Bus::position(&buses, id)) {
                    (Ok(()), Some(i)) => {
                        buses[i].dynamics = Some(to.clone());
                        lookup::buses::order(&buses).is_some()
                    }
                    (ok, None) => ok.is_ok(),
                    (Err(_), Some(_)) => false,
                }
            }
        };
        if !valid {
            to.sidechain = Sidechain::default();
        }
    }
    Some(Some(Box::new(TrackDynamicsSet {
        on: Some(to.on),
        expander: (!bus).then_some(ExpanderSet {
            on: Some(to.expander.on),
            gate: Some(to.expander.gate),
            threshold_db: Some(to.expander.threshold_db),
            range_db: Some(to.expander.range_db),
            ratio: Some(to.expander.ratio),
            attack_ms: Some(to.expander.attack_ms),
            hold_ms: Some(to.expander.hold_ms),
            release_ms: Some(to.expander.release_ms),
        }),
        compressor: Some(CompressorSet {
            on: Some(to.compressor.on),
            threshold_db: Some(to.compressor.threshold_db),
            ratio: Some(to.compressor.ratio),
            knee: Some(to.compressor.knee),
            mix: Some(to.compressor.mix),
            attack_ms: Some(to.compressor.attack_ms),
            hold_ms: Some(to.compressor.hold_ms),
            release_ms: Some(to.compressor.release_ms),
            makeup_db: None,
        }),
        limiter: Some(LimiterSet {
            on: Some(to.limiter.on),
            threshold_db: Some(to.limiter.threshold_db),
            attack_ms: Some(to.limiter.attack_ms),
            hold_ms: Some(to.limiter.hold_ms),
            release_ms: Some(to.limiter.release_ms),
        }),
        makeup_db: Some(to.makeup_db),
        sidechain: Some(SidechainSet {
            on: Some(to.sidechain.on),
            source: Some(to.sidechain.source.map(TrackOrBusRef::Id)),
        }),
        ..TrackDynamicsSet::default()
    })))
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

    fn track_request(
        &self,
        sheet_id: &SheetId,
        p: Option<&Project>,
        t: TrackView<'_>,
    ) -> Option<TrackSet> {
        let Self::Track(c) = self else {
            return None;
        };
        let equalizer = match (&c.equalizer, &t.equalizer) {
            (None, None) => None,
            (None, Some(_)) => Some(None),
            (Some(to), from) => {
                let base = from.clone().unwrap_or_else(equalizer::first);
                match (super::track_equalizer::change(&base, to), from) {
                    (Some(set), _) => Some(Some(set)),
                    (None, None) => Some(Some(TrackEqualizerSet::default())),
                    (None, Some(_)) => None,
                }
            }
        };
        Some(TrackSet {
            inserts: Some(c.inserts.clone()),
            effects_order: Some(c.effects_order),
            trim_db: Some(c.trim_db),
            polarity: Some(c.polarity),
            volume_db: Some(c.volume_db),
            pan: Some(c.pan),
            pan_on: Some(c.pan_on),
            dynamics: dynamics_set(
                sheet_id,
                p,
                BusOrTrack::Track(t.id),
                c.dynamics.as_ref(),
                t.dynamics.is_some(),
            ),
            equalizer,
            ..TrackSet::new(t.id.into())
        })
    }

    fn bus_request(&self, sheet_id: &SheetId, p: Option<&Project>, b: &Bus) -> Option<BusSet> {
        let Self::Bus(c) = self else {
            return None;
        };
        Some(BusSet {
            inserts: Some(c.inserts.clone()),
            effects_order: Some(c.effects_order),
            volume_db: Some(c.volume_db),
            pan: Some(c.pan),
            dynamics: dynamics_set(
                sheet_id,
                p,
                BusOrTrack::Bus(b.id),
                c.dynamics.as_ref(),
                b.dynamics.is_some(),
            ),
            ..BusSet::new(b.id)
        })
    }

    pub(super) fn paste_selected_request(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        selected: &[Strip],
    ) -> Option<Request> {
        let mut commands = Vec::new();
        match self {
            Self::Track(_) => {
                for t in p.tracks(sheet_id).iter().filter(|t| t.has_sound()) {
                    if selected.contains(&Strip::Track(t.id))
                        && let Some(set) = self.track_request(sheet_id, Some(p), t)
                    {
                        commands.push(Request::Timeline(TimelineCommand::TrackSet(set)));
                    }
                }
            }
            Self::Bus(_) => {
                let buses = p.buses();
                for b in buses.iter() {
                    if selected.contains(&Strip::Bus(b.id))
                        && let Some(set) = self.bus_request(sheet_id, Some(p), b)
                    {
                        commands.push(Request::Sound(SoundCommand::BusSet(set)));
                    }
                }
            }
        }
        match commands.len() {
            0 => None,
            1 => commands.into_iter().next(),
            _ => Some(Request::Project(ProjectCommand::Apply {
                commands,
                label: Some("Paste to Selected".into()),
            })),
        }
    }
}

struct StripInserts<'a> {
    id: BusOrTrack,
    channels: usize,
    effects_in: bool,
    inserts: &'a [Insert],
}

impl<'a> StripInserts<'a> {
    fn track(t: TrackView<'a>) -> Self {
        Self {
            id: BusOrTrack::Track(t.id),
            channels: t.format.channels(),
            effects_in: t.effects_in,
            inserts: &t.head.inserts,
        }
    }

    fn bus(b: &'a Bus) -> Self {
        Self {
            id: BusOrTrack::Bus(b.id),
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
    track: BusOrTrack,
    insert: usize,
}

type Asked = Option<Request>;

pub(super) fn title(e: InsertEffect) -> &'static str {
    match e {
        InsertEffect::NoiseReduction => "Noise Reduction",
        InsertEffect::Reverb => "Reverb",
        InsertEffect::Plugin => "Audio Plugin",
    }
}

fn moved(d: &Dragged, track: BusOrTrack, to: Option<usize>, copy: bool) -> Asked {
    if d.track == track && to == Some(d.insert) && !copy {
        return None;
    }
    Some(Request::Edit(EditCommand::InsertMove(InsertMove {
        to_track: (d.track != track).then_some(TrackOrBusRef::Id(track)),
        to,
        copy,
        ..InsertMove::new(TrackOrBusRef::Id(d.track), d.insert)
    })))
}

fn dropped(
    ui: &egui::Ui,
    r: &egui::Response,
    strip: &StripInserts<'_>,
    to: Option<usize>,
) -> Asked {
    if let Some(d) = r.dnd_hover_payload::<Dragged>()
        && d.track.is_bus() == strip.id.is_bus()
    {
        let stroke = Stroke::new(2.0, theme::colors().accent);
        ui.painter()
            .rect_stroke(r.rect, 2.0, stroke, StrokeKind::Inside);
    }
    let d = r.dnd_release_payload::<Dragged>()?;
    if d.track.is_bus() != strip.id.is_bus() {
        return None;
    }
    let copy = ui.input(|i| i.modifiers.alt);
    moved(&d, strip.id, to, copy)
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
                asked = Some(match s.id {
                    BusOrTrack::Bus(id) => Request::Sound(SoundCommand::BusSet(BusSet {
                        effects_in: Some(!s.effects_in),
                        ..BusSet::new(id)
                    })),
                    BusOrTrack::Track(id) => {
                        Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                            effects_in: Some(!s.effects_in),
                            ..TrackSet::new(id.into())
                        }))
                    }
                });
            }
        });
        for (k, i) in s.inserts.iter().enumerate() {
            if let Some(a) = self.insert_slot(ui, s, k + 1, i) {
                asked = Some(a);
            }
        }
        if s.inserts.len() < INSERTS_MOST {
            let plugin_groups = self.sound.plugins.enabled_by_category();
            let r = ui
                .menu_button(PLUS, |ui| {
                    for e in EFFECTS {
                        if ui
                            .add_enabled(s.takes(e), egui::Button::new(title(e)))
                            .clicked()
                        {
                            asked = Some(Request::Edit(EditCommand::InsertAdd(InsertAdd::new(
                                TrackOrBusRef::Id(s.id),
                                e,
                            ))));
                            ui.close();
                        }
                    }
                    ui.separator();
                    super::plugin_window::plugin_category_menu(ui, &plugin_groups, |info| {
                        asked = Some(Request::Edit(EditCommand::InsertAdd(InsertAdd {
                            plugin: Some(info.id.clone()),
                            format: Some(info.format),
                            ..InsertAdd::new(TrackOrBusRef::Id(s.id), InsertEffect::Plugin)
                        })));
                    });
                })
                .response
                .on_hover_text("Add Effect");
            if let Some(a) = dropped(ui, &r, s, None) {
                asked = Some(a);
            }
        }
        if let Some(req) = asked {
            self.send_request(req);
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
        let drag = ui.interact(rect, egui::Id::unique(("insert", s.id, n)), Sense::drag());
        if drag.drag_started() {
            drag.dnd_set_drag_payload(Dragged {
                track: s.id,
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
        let menu = (self.sound.mixer.menu.as_ref()).is_some_and(|(id, k)| *id == s.id && *k == n);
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
            asked = Some(Request::Edit(EditCommand::InsertSet(InsertSet {
                on: Some(!on),
                ..InsertSet::new(TrackOrBusRef::Id(s.id), n)
            })));
        }
        if slot.small_button("Controls").clicked() {
            let _ = self.open_insert(s.id, n, None);
        }
        let plugin_groups = self.sound.plugins.enabled_by_category();
        let r = slot.menu_button(RichText::new(ARROWS_LEFT_RIGHT).small(), |ui| {
            for e in EFFECTS.into_iter().filter(|&e| e != effect) {
                if ui
                    .add_enabled(s.takes(e), egui::Button::new(title(e)))
                    .clicked()
                {
                    asked = Some(Request::Edit(EditCommand::InsertSet(InsertSet {
                        effect: Some(e),
                        ..InsertSet::new(TrackOrBusRef::Id(s.id), n)
                    })));
                    ui.close();
                }
            }
            ui.separator();
            super::plugin_window::plugin_category_menu(ui, &plugin_groups, |info| {
                asked = Some(Request::Edit(EditCommand::InsertSet(InsertSet {
                    effect: Some(InsertEffect::Plugin),
                    plugin: Some(Box::new(AudioPluginSet {
                        id: Some(info.id.clone()),
                        format: Some(info.format),
                        name: Some(info.name.clone()),
                        ..AudioPluginSet::default()
                    })),
                    ..InsertSet::new(TrackOrBusRef::Id(s.id), n)
                })));
            });
        });
        r.response.on_hover_text("Replace");
        match r.inner.is_some() {
            true => self.sound.mixer.menu = Some((s.id, n)),
            false if menu => self.sound.mixer.menu = None,
            false => {}
        }
        if slot
            .small_button(RichText::new(X).small())
            .on_hover_text("Delete")
            .clicked()
        {
            asked = Some(Request::Edit(EditCommand::InsertRemove {
                track: TrackOrBusRef::Id(s.id),
                insert: n,
            }));
        }
        asked
    }

    pub(crate) fn open_insert(
        &mut self,
        track: BusOrTrack,
        n: usize,
        native: Option<bool>,
    ) -> Result<(), String> {
        let p = self.project_shared().ok_or("Open a project first")?;
        let sheet = p.open_sheet();
        let (list, channels): (Vec<Insert>, usize) = match track {
            BusOrTrack::Bus(id) => {
                let b = p.bus(id).ok_or_else(|| format!("no track or bus {id}"))?;
                (b.inserts, b.format.channels())
            }
            BusOrTrack::Track(id) => {
                let t = p
                    .tracks(&sheet)
                    .by_id(id)
                    .ok_or_else(|| format!("no track or bus {id}"))?;
                (t.inserts.clone(), t.format.channels())
            }
        };
        let i = n
            .checked_sub(1)
            .and_then(|k| list.get(k))
            .ok_or_else(|| format!("{} has no insert {n}", track.place(p.tracks(&sheet))))?
            .clone();
        let applies = Applies::Insert {
            track,
            n,
            was: list,
        };
        let rate = p.flat_settings().sample_rate.max(8_000);
        let ch = (channels as u16).max(1);
        match &i {
            Insert::NoiseReduction(settings) => self.inspector.open_noise_with(applies, *settings),
            Insert::Reverb(settings) => self.inspector.open_reverb_with(applies, *settings),
            Insert::Plugin(plug) => {
                self.sound
                    .open_insert_plugin(track, n, plug.clone(), rate, ch, native)
            }
        }
        Ok(())
    }

    pub(crate) fn close_insert(&mut self) {
        self.inspector.close_inserts();
        if self.sound.plugin.as_ref().is_some_and(|d| d.on_insert()) {
            self.sound.plugin = None;
        }
    }

    pub(crate) fn insert_open(&self) -> bool {
        self.inspector.insert_open() || self.sound.plugin.as_ref().is_some_and(|d| d.on_insert())
    }

    pub(super) fn strip_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, t: TrackView<'_>) {
        if ui.button("Inspect Track").clicked() {
            let _ = self.inspect_audio_track(sheet_id, Some(t.id), ui.ctx());
            ui.close();
        }
        ui.separator();
        if ui.button("Copy").clicked() {
            self.sound.mixer.copied = Some(Copied::of_track(t));
            ui.close();
        }
        let project = self.project_shared();
        let pasted = self
            .sound
            .mixer
            .copied
            .as_ref()
            .and_then(|c| c.track_request(sheet_id, project.as_deref(), t));
        if ui
            .add_enabled(pasted.is_some(), egui::Button::new("Paste"))
            .clicked()
        {
            if let Some(params) = pasted {
                self.send_request(Request::Timeline(TimelineCommand::TrackSet(params)));
            }
            ui.close();
        }
        self.paste_to_selected(sheet_id, ui, project.as_deref());
    }

    fn paste_to_selected(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        project: Option<&vidcut_project::model::Project>,
    ) {
        let pasted_selected = self
            .sound
            .mixer
            .copied
            .as_ref()
            .zip(project)
            .and_then(|(c, p)| c.paste_selected_request(p, sheet_id, &self.sound.mixer.selected));
        if ui
            .add_enabled(
                pasted_selected.is_some(),
                egui::Button::new("Paste to Selected"),
            )
            .clicked()
        {
            if let Some(req) = pasted_selected {
                self.send_request(req);
            }
            ui.close();
        }
    }

    pub(super) fn bus_strip_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, b: &Bus) {
        if ui.button("Copy").clicked() {
            self.sound.mixer.copied = Some(Copied::of_bus(b));
            ui.close();
        }
        let project = self.project_shared();
        let pasted = self
            .sound
            .mixer
            .copied
            .as_ref()
            .and_then(|c| c.bus_request(sheet_id, project.as_deref(), b));
        if ui
            .add_enabled(pasted.is_some(), egui::Button::new("Paste"))
            .clicked()
        {
            if let Some(params) = pasted {
                self.send_request(Request::Sound(SoundCommand::BusSet(params)));
            }
            ui.close();
        }
        self.paste_to_selected(sheet_id, ui, project.as_deref());
        ui.separator();
        ui.menu_button("Change Bus Color", |ui| {
            if let Some(color) = crate::controls::theme::track_color_menu(ui, b.color.as_deref()) {
                self.send_request(Request::Sound(SoundCommand::BusSet(BusSet {
                    color: Some(color),
                    ..BusSet::new(b.id)
                })));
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
    use vidcut_commands::{
        BusSet, ProjectCommand, Request, SoundCommand, TimelineCommand, TrackSet,
    };
    use vidcut_project::model::{
        Bus, BusOrTrack, NextIds, Project, Settings, Sidechain, Track, TrackDynamics, TrackFormat,
        TrackKind, Tracks,
    };
    use vidcut_project::sound_sets::SidechainSet;

    #[test]
    fn pasting_track_without_sidechain_explicitly_clears_target_sidechain() {
        let mut p = Project::new(Settings::default());
        let a1 = p.alloc_track_id();
        let a2 = p.alloc_track_id();
        let tracks = p.tracks_mut(&p.open_sheet());
        tracks.push(Track::new(a1, TrackKind::Audio));
        tracks.push(Track::new(a2, TrackKind::Audio));
        let mut src = Track::new(NextIds::first().alloc_track(), TrackKind::Audio);
        src.dynamics = Some(vidcut_project::dynamics::first());
        let at = tracks.index_of(a2).unwrap();
        tracks.head_mut(at).dynamics = Some(TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some(BusOrTrack::Track(a1)),
            },
            ..vidcut_project::dynamics::first()
        });
        let sheet = p.open_sheet();
        let req = Copied::of_track(Tracks::from(vec![src]).at(0))
            .track_request(&sheet, Some(&p), p.tracks(&sheet).at(at))
            .unwrap();
        let dy = req.dynamics.flatten().unwrap();
        assert_eq!(
            dy.sidechain,
            Some(SidechainSet {
                on: Some(false),
                source: Some(None),
            })
        );
    }

    #[test]
    fn pasting_track_clears_self_sidechain_instead_of_failing() {
        let mut p = Project::new(Settings::default());
        let a1 = p.alloc_track_id();
        let a2 = p.alloc_track_id();
        let tracks = p.tracks_mut(&p.open_sheet());
        tracks.push(Track::new(a1, TrackKind::Audio));
        tracks.push(Track::new(a2, TrackKind::Audio));
        let mut src = Track::new(NextIds::first().alloc_track(), TrackKind::Audio);
        src.dynamics = Some(TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some(BusOrTrack::Track(a2)),
            },
            ..vidcut_project::dynamics::first()
        });
        let sheet = p.open_sheet();
        let dst = p.tracks(&sheet).by_id(a2).unwrap();
        let req = Copied::of_track(Tracks::from(vec![src]).at(0))
            .track_request(&sheet, Some(&p), dst)
            .unwrap();
        let dy = req.dynamics.flatten().unwrap();
        assert_eq!(
            dy.sidechain,
            Some(SidechainSet {
                on: Some(false),
                source: Some(None),
            })
        );
    }

    #[test]
    fn pasting_bus_clears_cyclic_sidechain_instead_of_failing() {
        let mut p = Project::new(Settings::default());
        let b1 = Bus::first();
        let mut b2 = Bus::next(std::slice::from_ref(&b1), TrackFormat::Stereo);
        b2.outputs = vec![b1.id];
        let mut b3 = Bus::next(&[b1.clone(), b2.clone()], TrackFormat::Stereo);
        b3.dynamics = Some(TrackDynamics {
            sidechain: Sidechain {
                on: true,
                source: Some(BusOrTrack::Bus(b1.id)),
            },
            ..vidcut_project::dynamics::first()
        });
        let mut tl = p.new_timeline("Timeline 1".into(), String::new());
        tl.buses = Some(vec![b1, b2.clone(), b3.clone()]);
        p.add_timeline(tl);
        let req = Copied::of_bus(&b3)
            .bus_request(&p.open_sheet(), Some(&p), &b2)
            .unwrap();
        let dy = req.dynamics.flatten().unwrap();
        assert_eq!(
            dy.sidechain,
            Some(SidechainSet {
                on: Some(false),
                source: Some(None),
            })
        );
        assert!(dy.expander.is_none());
    }

    #[test]
    fn paste_to_selected_batches_selected_tracks_and_skips_buses() {
        let mut p = Project::new(Settings::default());
        bridge::given(&mut p, json!([{ "method": "timeline.new", "params": {} }]));
        let a1 = vidcut_project::model::TrackSlot::new(TrackKind::Audio, 1).unwrap();
        if p.tracks(&p.open_sheet()).by_slot(a1).is_none() {
            let id = p.alloc_track_id();
            p.tracks_mut(&p.open_sheet())
                .push(Track::new(id, TrackKind::Audio));
        }
        let a2_id = p.alloc_track_id();
        p.tracks_mut(&p.open_sheet())
            .push(Track::new(a2_id, TrackKind::Audio));
        let a3_id = p.alloc_track_id();
        p.tracks_mut(&p.open_sheet())
            .push(Track::new(a3_id, TrackKind::Audio));
        use vidcut_project::model::{FIRST_BUS, Strip};
        let mut src = Track::new(NextIds::first().alloc_track(), TrackKind::Audio);
        src.volume_db = -6.0;
        let copied = Copied::of_track(Tracks::from(vec![src]).at(0));
        let one = copied
            .paste_selected_request(
                &p,
                &p.open_sheet(),
                &[Strip::Track(a2_id), Strip::Bus(FIRST_BUS)],
            )
            .unwrap();
        let Request::Timeline(TimelineCommand::TrackSet(set)) = one else {
            panic!("expected track.set");
        };
        assert_eq!(set.track, a2_id.into());
        assert_eq!(set.volume_db, Some(-6.0));
        let many = copied
            .paste_selected_request(
                &p,
                &p.open_sheet(),
                &[
                    Strip::Track(a2_id),
                    Strip::Track(a3_id),
                    Strip::Bus(FIRST_BUS),
                ],
            )
            .unwrap();
        let Request::Project(ProjectCommand::Apply { commands, label }) = many else {
            panic!("expected apply");
        };
        assert_eq!(label.as_deref(), Some("Paste to Selected"));
        assert_eq!(commands.len(), 2);
        assert!(matches!(
            &commands[0],
            Request::Timeline(TimelineCommand::TrackSet(TrackSet { track, .. })) if *track == a2_id.into()
        ));
        assert!(matches!(
            &commands[1],
            Request::Timeline(TimelineCommand::TrackSet(TrackSet { track, .. })) if *track == a3_id.into()
        ));
        assert!(
            copied
                .paste_selected_request(&p, &p.open_sheet(), &[Strip::Bus(FIRST_BUS)])
                .is_none()
        );
    }

    #[test]
    fn paste_to_selected_batches_selected_buses_and_skips_tracks() {
        use vidcut_project::model::Strip;
        let mut p = Project::new(Settings::default());
        bridge::given(&mut p, json!([{ "method": "timeline.new", "params": {} }]));
        let a1_slot = vidcut_project::model::TrackSlot::new(TrackKind::Audio, 1).unwrap();
        let a1_id = p.tracks(&p.open_sheet()).id_of_slot(a1_slot).unwrap();
        let mut b1 = Bus::first();
        b1.volume_db = -3.5;
        let b2 = Bus::next(std::slice::from_ref(&b1), TrackFormat::Stereo);
        let b3 = Bus::next(&[b1.clone(), b2.clone()], TrackFormat::Mono);
        let (b2_id, b3_id) = (b2.id, b3.id);
        *p.buses_mut().unwrap() = vec![b1.clone(), b2, b3];
        let copied = Copied::of_bus(&b1);
        let many = copied
            .paste_selected_request(
                &p,
                &p.open_sheet(),
                &[Strip::Track(a1_id), Strip::Bus(b2_id), Strip::Bus(b3_id)],
            )
            .unwrap();
        let Request::Project(ProjectCommand::Apply { commands, .. }) = many else {
            panic!("expected apply");
        };
        assert_eq!(commands.len(), 2);
        assert!(matches!(
            &commands[0],
            Request::Sound(SoundCommand::BusSet(BusSet { bus, volume_db: Some(v), .. })) if *bus == b2_id && *v == -3.5
        ));
        assert!(matches!(
            &commands[1],
            Request::Sound(SoundCommand::BusSet(BusSet { bus, .. })) if *bus == b3_id
        ));
        assert!(
            copied
                .paste_selected_request(&p, &p.open_sheet(), &[Strip::Track(a1_id)])
                .is_none()
        );
    }
}
