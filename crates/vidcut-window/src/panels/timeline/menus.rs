use super::geometry::{Rows, Scale};
use super::gesture::{Drag, Gesture, Preview};
use crate::bridge;
use crate::controls::new_compound::NewCompound;
use crate::controls::theme;
use crate::frame::workspace::Workspace;
use eframe::egui;
use eframe::egui::{Align2, Color32, FontId, Pos2, Rect, pos2, vec2};
use std::collections::HashSet;
use vidcut_commands::{
    ClipRef, ClipSet, EditCommand, EditCopy, EditCut, EditDeleteRange, EditDetectSceneCuts,
    EffectChange, HolderRef, KeyframesAdd, KeyframesPick, OneOrMany, Page, PictureCommand, Request,
    Resync, SelectionSet, TimelineCommand, TrackRef, WindowCommand,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    ClipCache, ClipId, ElasticWave, MediaId, PictureTool, Project, TimelineId, TrackId,
};
use vidcut_project::sound_sets::FadeEnd;
use vidcut_project::time::{RangeEnd, RangeSpec, TimeSpec};
use vidcut_settings::shortcuts::Action;

use super::edit_points::{EditSel, Side, gap_at};
use super::{ActiveDrag, geometry};
use vidcut_project::lookup;

impl Workspace {
    pub(super) fn gap_under(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
    ) -> Option<(TrackId, i64, i64)> {
        let r = rows.at(pos.y)?;
        let track = r.track.track()?;
        let t = p.tracks(sheet_id).by_id(track).filter(|t| !t.locked)?;
        if self.desk.page != Page::Edit && !t.is_main() {
            return None;
        }
        let (a, b) = gap_at(t, scale.under(pos.x))?;
        Some((track, a, b))
    }

    pub(super) fn selected_gap(
        &self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> Option<(TrackId, i64, i64)> {
        let (track, a, b) = self.timeline.gap?;
        let sel = &self.snap.selection;
        let alone =
            sel.clips.is_empty() && sel.cues.is_empty() && self.timeline.lead_edit().is_none();
        let t = p.tracks(sheet_id).by_id(track)?;
        (alone && !t.locked && gap_at(t, a) == Some((a, b))).then_some((track, a, b))
    }

    pub(super) fn paint_gap(
        &self,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        let Some((track, a, b)) = self.selected_gap(p, sheet_id) else {
            return;
        };
        let Some(row) = rows.get_track(track) else {
            return;
        };
        let rect = Rect::from_x_y_ranges(scale.xf(a)..=scale.xf(b), row.rect.rect.y_range());
        match self.desk.page {
            Page::Edit => painter.rect_filled(rect, 0.0, Color32::from_white_alpha(40)),
            _ => painter.rect_stroke(
                rect.shrink(1.0),
                0.0,
                egui::Stroke::new(2.0, Color32::from_rgb(240, 70, 70)),
                egui::StrokeKind::Inside,
            ),
        };
    }

    pub(crate) fn delete_edit(&mut self, sheet_id: &SheetId, lift: bool, clears: bool) -> bool {
        let edits = self.timeline.selected_edits();
        if edits.is_empty() {
            return false;
        }
        let both: Vec<EditSel> = edits.into_iter().filter(|e| e.side == Side::Both).collect();
        if both.is_empty() && clears && !lift {
            self.timeline.edit = None;
            self.timeline.edits.clear();
        }
        let Some(p) = self.project_shared().filter(|_| !lift) else {
            return true;
        };
        let join = |q: &Project, e: &EditSel| {
            let t = q.tracks(sheet_id).by_id(e.track)?;
            let clips = [t.clips.ending(e.at), t.clips.starting(e.at)];
            let clips: Vec<ClipRef> = (clips.into_iter().flatten())
                .map(|c| ClipRef::Id(c.id))
                .collect();
            Some(Request::Edit(EditCommand::EditJoin {
                at: Some(TimeSpec::Frames(e.at)),
                clips,
            }))
        };
        let mut q = (*p).clone();
        let mut joins = Vec::new();
        for e in &both {
            let Some(command) = join(&q, e) else { continue };
            if bridge::ask()
                .preview(&mut q, std::slice::from_ref(&command))
                .is_ok()
            {
                joins.push(command);
            }
        }
        if joins.is_empty() {
            joins.extend(both.last().and_then(|e| join(&p, e)));
        }
        self.send_requests(joins, None);
        true
    }

    pub(crate) fn delete_gap(&self, sheet_id: &SheetId, lift: bool) -> bool {
        let Some(p) = self.project() else {
            return false;
        };
        let Some((track, a, b)) = self.selected_gap(p, sheet_id) else {
            return false;
        };
        let edit = self.desk.page == Page::Edit;
        if lift || !(edit || p.settings.ripple_on) {
            return true;
        }
        if p.tracks(sheet_id).by_id(track).is_none() {
            return false;
        }
        match self.desk.page {
            Page::Edit => self.send_request(Request::Edit(EditCommand::EditDeleteRange(
                EditDeleteRange {
                    across: true,
                    track: Some(TrackRef::Id(track)),
                    ..EditDeleteRange::new(RangeSpec {
                        start: TimeSpec::Frames(a),
                        end: RangeEnd::At(TimeSpec::Frames(b)),
                    })
                },
            ))),
            _ => self.send_request(Request::Edit(EditCommand::EditCloseGap {
                at: TimeSpec::Frames(a),
            })),
        }
        true
    }

    pub(super) fn click_clip(
        &mut self,
        id: ClipId,
        mods: egui::Modifiers,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        self.timeline.gap = None;
        let mut sel = self.snap.selection.clips.to_vec();
        if mods.command {
            match sel.iter().position(|&c| c == id) {
                Some(i) => {
                    sel.remove(i);
                }
                None => sel.push(id),
            }
        } else if mods.shift
            && let Some(&last) = sel.last()
            && let Some((ti, _)) = p.find_clip(sheet_id, id)
            && let Some(t) = p.tracks(sheet_id).get(ti)
        {
            if let (Some(a), Some(b)) = (t.index_of(last), t.index_of(id)) {
                let between = t.clips.part(a.min(b)..a.max(b) + 1);
                sel = between.iter().map(|c| c.id).collect();
            }
        } else if !sel.contains(&id) {
            sel = vec![id];
        }
        self.timeline.set_edit(None);
        let clips = Some(OneOrMany::Many(sel.into_iter().map(ClipRef::Id).collect()));
        let set = if mods.command {
            SelectionSet {
                clips,
                ..SelectionSet::default()
            }
        } else {
            SelectionSet {
                clips,
                cues: Some(OneOrMany::Many(Vec::new())),
                ranges: Some(Vec::new()),
                ..SelectionSet::default()
            }
        };
        self.send_request(Request::Timeline(TimelineCommand::SelectionSet(set)));
    }

    pub(super) fn link_action(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clips: &[ClipId],
    ) -> Option<(bool, Vec<ClipId>)> {
        let ids = if self.linked_selection() {
            lookup::linked::with_ties(p, sheet_id, clips)
        } else {
            clips.to_vec()
        };
        let chosen: HashSet<ClipId> = ids.iter().copied().collect();
        if chosen.len() < 2 {
            return None;
        }
        let tied = p.tied(sheet_id, *ids.first()?);
        let whole = tied.len() + 1 == chosen.len() && tied.iter().all(|o| chosen.contains(o));
        Some((whole, ids))
    }

    pub(super) fn range_specs(&self) -> Vec<RangeSpec> {
        self.snap
            .selection
            .ranges
            .iter()
            .map(|r| RangeSpec {
                start: TimeSpec::Frames(r.start),
                end: RangeEnd::At(TimeSpec::Frames(r.end)),
            })
            .collect()
    }

    pub(super) fn range_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
        let specs = self.range_specs();
        if specs.is_empty() {
            return;
        }
        let edit = self.desk.page == Page::Edit;
        if ui.button("Delete Ranges").clicked() {
            self.send_request(Request::Edit(EditCommand::EditDeleteRanges {
                ranges: specs.clone(),
                lift: true,
                across: false,
                auto_select: edit,
            }));
            ui.close();
        }
        if ui.button("Ripple Delete Ranges").clicked() {
            self.send_request(Request::Edit(EditCommand::EditDeleteRanges {
                ranges: specs,
                lift: false,
                across: true,
                auto_select: edit,
            }));
            ui.close();
        }
        if ui.button("Copy Ranges").clicked() {
            self.clip_selection(
                sheet_id,
                ui.ctx(),
                crate::panels::timeline::clipboard::Clipping::Copy,
            );
            ui.close();
        }
        if ui.button("Clear Ranges").clicked() {
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    ranges: Some(Vec::new()),
                    ..SelectionSet::default()
                },
            )));
            ui.close();
        }
    }

    pub(super) fn clip_menu(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        c: vidcut_project::model::Timed<&vidcut_project::model::Clip>,
    ) {
        if !self.snap.selection.ranges.is_empty() {
            self.range_menu(sheet_id, ui);
            ui.separator();
        }
        let clips = if self.snap.selection.clips.contains(&c.id) {
            self.snap.selection.clips.to_vec()
        } else {
            vec![c.id]
        };
        let sounding: Vec<ClipId> = self
            .project()
            .map(|p| {
                lookup::linked::sounds(p, sheet_id, &clips)
                    .into_iter()
                    .filter(|&id| p.clip(sheet_id, id).is_some_and(|x| x.audio.is_some()))
                    .collect()
            })
            .unwrap_or_default();
        let muted = self.project().and_then(|p| {
            let first = p.clip(sheet_id, *sounding.first()?)?;
            first.audio.as_ref().map(|a| a.muted)
        });
        if c.title().is_some() && ui.button("Edit Title…").clicked() {
            self.open_title(sheet_id, c.id);
            ui.close();
        }
        let subclip = self
            .project()
            .and_then(|p| p.clip_media(&c))
            .filter(|m| m.subclip.is_some())
            .map(|m| m.id);
        if let Some(media) = subclip
            && ui.button("Edit Subclip…").clicked()
        {
            self.open_edit_subclip(media);
            ui.close();
        }
        let bindings = self.snap.bindings.clone();
        let clip_refs =
            |ids: &[ClipId]| OneOrMany::Many(ids.iter().copied().map(ClipRef::Id).collect());
        let item = |ui: &mut egui::Ui, label: &str, req: Request| {
            if ui.button(label).clicked() {
                self.send_request(req);
                ui.close();
            }
        };
        item(
            ui,
            &bindings.named(
                if c.enabled { "Disable" } else { "Enable" },
                Action::PictureOff,
            ),
            Request::Edit(EditCommand::ClipSet(ClipSet {
                enabled: Some(!c.enabled),
                ..ClipSet::new(clip_refs(&clips))
            })),
        );
        if let Some(muted) = muted {
            item(
                ui,
                if muted { "Unmute" } else { "Mute" },
                Request::Edit(EditCommand::ClipSet(ClipSet {
                    muted: Some(!muted),
                    ..ClipSet::new(clip_refs(&sounding))
                })),
            );
        }
        let current = self.project().and_then(|p| {
            let shown = clips
                .iter()
                .map(|&id| p.clip(sheet_id, id).and_then(|c| p.clip_color(c.clip)));
            theme::same_color(shown).map(str::to_string)
        });
        ui.menu_button("Clip Color", |ui| {
            if let Some(color) = theme::clip_color_menu(ui, current.as_deref()) {
                self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                    color: Some(color),
                    ..ClipSet::new(clip_refs(&clips))
                })));
                ui.close();
            }
        });
        ui.separator();
        item(
            ui,
            &bindings.named("Copy", Action::Copy),
            Request::Edit(EditCommand::EditCopy(EditCopy {
                clips: Some(clip_refs(&clips)),
                ..EditCopy::default()
            })),
        );
        item(
            ui,
            &bindings.named("Cut", Action::Cut),
            Request::Edit(EditCommand::EditCut(EditCut {
                clips: Some(clip_refs(&clips)),
                lift: self.desk.page == Page::Edit,
                ..EditCut::default()
            })),
        );
        let pasted = self.snap.copied_clip.is_some();
        let paste = bindings.named("Paste Attributes…", Action::PasteAttributes);
        let mut attributes = None;
        if ui.add_enabled(pasted, egui::Button::new(paste)).clicked() {
            attributes = Some(true);
            ui.close();
        }
        if ui.button("Remove Attributes…").clicked() {
            attributes = Some(false);
            ui.close();
        }
        item(
            ui,
            &bindings.named("Delete", Action::Delete),
            Request::Edit(EditCommand::EditDelete {
                clips: clip_refs(&clips),
                lift: self.desk.page == Page::Edit,
                alone: false,
                across: false,
            }),
        );
        item(
            ui,
            &bindings.named("Lift", Action::Lift),
            Request::Edit(EditCommand::EditDelete {
                clips: clip_refs(&clips),
                lift: true,
                alone: false,
                across: false,
            }),
        );
        let linkable = self.project().filter(|_| self.desk.page != Page::Cut);
        let linking = linkable.and_then(|p| self.link_action(p, sheet_id, &clips));
        let fixes = linkable.and_then(|p| lookup::linked::fixes(p, sheet_id, c.id));
        if linking.is_some() || fixes.is_some() {
            ui.separator();
        }
        if let Some((mut linked, ids)) = linking {
            let label = bindings.named("Link Clips", Action::LinkClips);
            if ui.checkbox(&mut linked, label).clicked() {
                let clips = clip_refs(&ids);
                let cmd = if linked {
                    EditCommand::ClipLink { clips }
                } else {
                    EditCommand::ClipUnlink { clips }
                };
                self.send_request(Request::Edit(cmd));
                ui.close();
            }
        }
        if let Some(on) = fixes {
            let names = [
                ("Slip Into Place", Resync::Slip),
                ("Move Into Place", Resync::Move),
                ("Slip Others Into Place", Resync::SlipOthers),
                ("Move Others Into Place", Resync::MoveOthers),
            ];
            for ((label, how), on) in names.into_iter().zip(on) {
                if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                    let gap = self.desk.page == Page::Edit;
                    self.send_request(Request::Edit(EditCommand::EditResync {
                        clip: Some(ClipRef::Id(c.id)),
                        how,
                        at: None,
                        gap,
                    }));
                    ui.close();
                }
            }
        }
        if c.compound().is_some() {
            ui.separator();
            let cut_page = self.desk.page == Page::Cut;
            if !cut_page {
                item(
                    ui,
                    "Open in Timeline",
                    Request::Edit(EditCommand::CompoundOpen {
                        clip: Some(ClipRef::Id(c.id)),
                        compound: None,
                    }),
                );
            }
            let decompose = egui::Button::new("Decompose in Place");
            if ui.add_enabled(!cut_page, decompose).clicked() {
                self.send_request(Request::Edit(EditCommand::EditDecompose {
                    clips: OneOrMany::One(ClipRef::Id(c.id)),
                }));
                ui.close();
            }
            self.clip_angle_menu(sheet_id, ui, &c);
        }
        let able = (self.project()).is_some_and(|p| lookup::takes::able(p, sheet_id, &c).is_ok());
        if self.desk.page == Page::Edit && able {
            ui.separator();
            if ui.button("Take Selector").clicked() {
                self.open_takes(&c);
                ui.close();
            }
            let more = c.takes.as_ref().is_some_and(|t| t.list.len() > 1);
            if more && ui.button("Finalize Take").clicked() {
                self.send_request(Request::Edit(EditCommand::TakeFinalize {
                    clip: ClipRef::Id(c.id),
                }));
                ui.close();
            }
        }
        match attributes {
            Some(true) => self.open_paste_attributes(clips.clone()),
            Some(false) => self.timeline.open_remove_attributes(clips.clone()),
            None => {}
        }
        ui.separator();
        let nestable = self
            .project()
            .is_some_and(|p| !lookup::compound::nestable(p, sheet_id, &clips).is_empty());
        if ui
            .add_enabled(nestable, egui::Button::new("New Compound Clip…"))
            .clicked()
        {
            let (fps, drop) = self.new_compound_rate();
            self.pool
                .ask_compound(NewCompound::new(clips.clone(), fps, drop));
            ui.close();
        }
        if lookup::picture::has_picture(&c) {
            ui.separator();
            let at = self.snap.player(crate::bridge::PlayerId::Timeline).position;
            for (label, action, tool) in [
                ("Transform", Action::Transform, PictureTool::Transform),
                ("Crop", Action::Crop, PictureTool::Crop),
                (
                    "Dynamic Zoom",
                    Action::DynamicZoom,
                    PictureTool::DynamicZoom,
                ),
            ] {
                let label = match (action, self.desk.page) {
                    (Action::Transform, Page::Cut) => label.to_string(),
                    _ => bindings.named(label, action),
                };
                if ui.button(label).clicked() {
                    self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            clips: Some(OneOrMany::One(ClipRef::Id(c.id))),
                            ..SelectionSet::default()
                        },
                    )));
                    if !(c.start..c.end()).contains(&at) {
                        self.send_request(Request::Window(WindowCommand::PlayerSeek {
                            at: TimeSpec::Frames(c.start),
                            viewer: None,
                            fast: false,
                        }));
                    }
                    let shown = crate::controls::picture::Overlay::Tool(tool);
                    self.viewer.show_tool(shown);
                    ui.close();
                }
            }
            for (label, tool) in [
                ("Reset Transform", PictureTool::Transform),
                ("Reset Crop", PictureTool::Crop),
                ("Reset Dynamic Zoom", PictureTool::DynamicZoom),
            ] {
                if ui.button(label).clicked() {
                    self.send_request(Request::Picture(PictureCommand::PictureClear {
                        clips: clip_refs(&clips),
                        tool: Some(tool),
                    }));
                    ui.close();
                }
            }
        }
        ui.separator();
        if ui
            .button(bindings.named("Change Clip Duration…", Action::ChangeDuration))
            .clicked()
        {
            self.timeline.duration_dialog = Some(String::new());
            ui.close();
        }
        let change_speed = bindings.named("Change Speed…", Action::ChangeSpeed);
        if c.generator().is_some() && !c.takes_speed() {
            ui.add_enabled(false, egui::Button::new(change_speed));
            ui.add_enabled(false, egui::Button::new("Add Speed Point"));
        } else if c.takes_speed() && ui.button(change_speed).clicked() {
            self.open_speed_dialog(sheet_id);
            ui.close();
        }
        if crate::controls::keyframe::takes_speed(self.project(), &c) {
            let play = self.snap.timeline.position;
            let why = crate::controls::keyframe::add_speed_key_why(&[c], play);
            let r = ui.add_enabled(why.is_none(), egui::Button::new("Add Speed Point"));
            let r = match why {
                Some(why) => r.on_disabled_hover_text(why),
                None => r,
            };
            if r.clicked() {
                self.send_request(Request::Picture(PictureCommand::KeyframesAdd(
                    KeyframesAdd {
                        param: vidcut_project::model::KeyParam::Speed,
                        at: Some(TimeSpec::Frames(play)),
                        ..KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(c.id))))
                    },
                )));
                ui.close();
            }
        }
        if self.desk.page == Page::Audio && c.takes_speed() && !sounding.is_empty() {
            self.elastic_menu(sheet_id, ui, &sounding);
        }
        if let Some(&first) = sounding.first() {
            let heard = self
                .project()
                .and_then(|p| crate::controls::isolation::heard(p, sheet_id, first))
                .flatten();
            let on = crate::controls::isolation::Isolate::Clips(sounding.clone());
            let label = bindings.named("Voice Isolation", Action::VoiceIsolation);
            if self.isolation_controls(sheet_id, ui, on, heard, &label) {
                ui.close();
            }
            ui.menu_button("Audio Operations", |ui| {
                if ui.button("Ripple Delete Silence…").clicked() {
                    self.timeline.open_silence(clips.clone());
                    ui.close();
                }
                if ui.button("Normalize Audio Levels…").clicked() {
                    self.timeline.open_normalize(sounding.clone());
                    ui.close();
                }
                ui.separator();
                for (label, action, fade) in [
                    ("Fade In to Playhead", Action::FadeInToPlayhead, FadeEnd::In),
                    (
                        "Fade Out to Playhead",
                        Action::FadeOutToPlayhead,
                        FadeEnd::Out,
                    ),
                ] {
                    if ui.button(bindings.named(label, action)).clicked() {
                        self.send_request(Request::Edit(EditCommand::ClipFadeToPlayhead {
                            clips: clip_refs(&sounding),
                            fade,
                            at: None,
                        }));
                        ui.close();
                    }
                }
                if ui.button("Batch Fades…").clicked() {
                    self.timeline.open_batch_fades(sounding.clone());
                    ui.close();
                }
            });
        }
        if c.video && ui.button("Detect Scene Cuts").clicked() {
            self.send_request(Request::Edit(EditCommand::EditDetectSceneCuts(
                EditDetectSceneCuts::new(clip_refs(&clips)),
            )));
            ui.close();
        }
        let media: Vec<MediaId> = self.project().map_or(Vec::new(), |p| {
            clips
                .iter()
                .filter_map(|&id| p.clip(sheet_id, id))
                .filter_map(|c| c.media())
                .collect()
        });
        self.alpha_mode_menu(ui, &media);
        self.render_cache_menu(sheet_id, ui, &clips);
        self.cached_effects_menu(ui, &c);
        self.audio_channel_menu(ui, &c);
    }

    pub(super) fn elastic_menu(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        sounding: &[ClipId],
    ) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(&first) = sounding.first() else {
            return;
        };
        let waves: Vec<ElasticWave> = sounding
            .iter()
            .filter_map(|&id| p.clip(sheet_id, id)?.audio.as_ref().map(|a| a.elastic_wave))
            .collect();
        let current = waves
            .first()
            .copied()
            .filter(|w| waves.iter().all(|x| x == w));
        let shown = self
            .timeline
            .elastic_clip(&p)
            .is_some_and(|v| sounding.contains(&v));
        let keyed = sounding
            .iter()
            .filter_map(|&id| p.clip(sheet_id, id))
            .any(|c| !geometry::elastic_keys(c).is_empty());
        let key = self
            .timeline
            .elastic_key
            .filter(|(clip, _)| sounding.contains(clip));
        ui.separator();
        ui.menu_button("Elastic Wave", |ui| {
            for w in ElasticWave::ALL {
                if ui.selectable_label(current == Some(w), w.title()).clicked() {
                    if current != Some(w) {
                        self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                            elastic_wave: Some(w),
                            ..ClipSet::new(OneOrMany::Many(
                                sounding.iter().copied().map(ClipRef::Id).collect(),
                            ))
                        })));
                    }
                    if !w.is_off() {
                        self.timeline.view_elastic(&p, Some(first));
                    } else if shown {
                        self.timeline.elastic_view = None;
                    }
                    ui.close();
                }
            }
            if current.is_none_or(|w| w.is_off()) {
                return;
            }
            ui.separator();
            if ui.selectable_label(shown, "Elastic View").clicked() {
                self.timeline.view_elastic(&p, (!shown).then_some(first));
                ui.close();
            }
            if ui
                .add_enabled(keyed, egui::Button::new("Clear Timing Points"))
                .clicked()
            {
                self.timeline.clear_timing = Some(sounding.to_vec());
                ui.close();
            }
            if ui
                .add_enabled(key.is_some(), egui::Button::new("Remove Speed Keyframe"))
                .clicked()
                && let Some((clip, at)) = &key
            {
                self.send_request(Request::Picture(PictureCommand::KeyframesRemove {
                    target: KeyframesPick {
                        param: vidcut_project::model::KeyParam::Speed,
                        at: Some(OneOrMany::One(TimeSpec::Frames(*at))),
                        ..KeyframesPick::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(*clip))))
                    },
                }));
                ui.close();
            }
        });
    }

    pub(super) fn render_cache_menu(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        clips: &[ClipId],
    ) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let pictured: Vec<vidcut_project::model::Timed<&vidcut_project::model::Clip>> = clips
            .iter()
            .filter_map(|&id| p.clip(sheet_id, id))
            .filter(|c| c.video && c.media().is_some())
            .collect();
        let Some(first) = pictured.first() else {
            return;
        };
        let current = pictured
            .iter()
            .all(|c| c.render_cache == first.render_cache)
            .then_some(first.render_cache);
        let ids: Vec<ClipId> = pictured.iter().map(|c| c.id).collect();
        ui.separator();
        ui.menu_button("Render Cache", |ui| {
            for v in [ClipCache::Auto, ClipCache::On, ClipCache::Off] {
                if ui.selectable_label(current == Some(v), v.title()).clicked() {
                    if current != Some(v) {
                        self.send_request(Request::Edit(EditCommand::ClipSet(ClipSet {
                            render_cache: Some(v),
                            ..ClipSet::new(OneOrMany::Many(
                                ids.iter().copied().map(ClipRef::Id).collect(),
                            ))
                        })));
                    }
                    ui.close();
                }
            }
        });
    }

    pub(super) fn cached_effects_menu(
        &mut self,
        ui: &mut egui::Ui,
        c: &vidcut_project::model::Clip,
    ) {
        let effects = c.picture.as_ref().map_or(&[][..], |x| &x.effects);
        if effects.is_empty() {
            return;
        }
        ui.menu_button("Render Cache Effects", |ui| {
            for (i, e) in effects.iter().enumerate() {
                let mut on = e.render_cache;
                if ui.checkbox(&mut on, e.kind().name()).changed() {
                    self.send_request(Request::Picture(PictureCommand::EffectsSet {
                        clip: ClipRef::Id(c.id),
                        effect: i,
                        at: None,
                        change: Box::new(EffectChange {
                            render_cache: Some(on),
                            ..EffectChange::default()
                        }),
                    }));
                    ui.close();
                }
            }
        });
    }

    pub(super) fn drag_tooltip(&self, ui: &egui::Ui, pv: &Preview) {
        let Some(pos) = ui.input(|i| i.pointer.latest_pos()) else {
            return;
        };
        let (text, pos) = if let Some(g) = &pv.gains {
            (
                format!("{:+.1} dB", g.shown),
                pos2(pos.x, g.y.unwrap_or(pos.y)),
            )
        } else if let Some((delta, duration)) = pv.delta {
            let text = match duration {
                Some(d) => format!("{delta:+}  ({})", self.src_tc(d)),
                None => format!("{delta:+}"),
            };
            (text, pos)
        } else if pv.request.is_some()
            && let Some(note) = &pv.note
        {
            (note.clone(), pos)
        } else {
            return;
        };
        let text = if pv.blocked {
            format!("{text}  ⏱ keep dragging to overwrite")
        } else {
            text
        };
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("timeline-drag-tip"),
        ));
        let galley = painter.layout_no_wrap(text, FontId::monospace(11.0), Color32::WHITE);
        let at = pos + vec2(14.0, -24.0);
        painter.rect_filled(
            Rect::from_min_size(at - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)),
            3.0,
            Color32::from_black_alpha(200),
        );
        painter.galley(at, galley, Color32::WHITE);
    }

    pub(crate) fn start_subtitle_drag(&mut self, media: MediaId, press: Pos2) {
        let Some(p) = self.project_shared() else {
            return;
        };
        let Some(m) = p.media(media) else { return };
        let read = match bridge::ask().subtitle_file(&m.path) {
            Ok(read) => read,
            Err(e) => {
                self.say(format!("{}: {}", m.name, e.message));
                return;
            }
        };
        let first = read
            .cues
            .iter()
            .map(|c| c.start)
            .fold(f64::INFINITY, f64::min);
        let fps = p.fps().as_f64();
        let frame = |t: f64| ((t - first) * fps).round() as i64;
        let cues: Vec<(i64, i64)> = read
            .cues
            .iter()
            .map(|c| (frame(c.start), frame(c.end).max(frame(c.start) + 1)))
            .collect();
        if cues.is_empty() {
            return;
        }
        self.timeline.snap_flipped = false;
        self.timeline.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::Subtitles { media, cues }, press),
            false,
        ));
    }

    pub(crate) fn media_drag_overlay(&self, ctx: &egui::Context) {
        if let Some(text) = self.bin_drag_label()
            && let Some(pos) = ctx.input(|i| i.pointer.latest_pos())
        {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique("bin-drag"),
            ));
            let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
            let at = pos + vec2(12.0, 10.0);
            painter.rect_filled(
                Rect::from_min_size(at - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)),
                3.0,
                theme::colors().clip,
            );
            painter.galley(at, galley, Color32::WHITE);
            return;
        }
        let Some(d) = &self.timeline.drag else { return };
        let (name, range) = match &d.drag.gesture {
            Gesture::Media { media, range, .. } => (
                self.project()
                    .and_then(|p| p.media(*media))
                    .map_or_else(|| media.to_string(), |m| m.name.clone()),
                Some(*range),
            ),
            Gesture::Subtitles { media, cues } => (
                self.project()
                    .and_then(|p| p.media(*media))
                    .map_or_else(|| media.to_string(), |m| m.name.clone()),
                Some((0, cues.iter().map(|c| c.1).max().unwrap_or(0))),
            ),
            Gesture::Compound { name, len, .. } => (name.clone(), Some((0, *len))),
            Gesture::Title { template, len } => (template.label.clone(), Some((0, *len))),
            Gesture::Generator { label, len, .. } => (label.clone(), Some((0, *len))),
            Gesture::Adjustment { len } => (
                vidcut_project::model::Clip::ADJUSTMENT_CLIP.to_string(),
                Some((0, *len)),
            ),
            Gesture::Transition { label, kind } => (
                (*label).to_string(),
                Some((
                    0,
                    self.project()
                        .map_or(0, |p| lookup::transition::default_length(p, kind)),
                )),
            ),
            Gesture::AudioTransition { label, .. } => (
                (*label).to_string(),
                Some((
                    0,
                    self.project()
                        .map_or(0, lookup::transition::default_audio_length),
                )),
            ),
            Gesture::Effect { label, .. } => ((*label).to_string(), None),
            Gesture::AudioPlugin { label, .. } => (label.clone(), None),
            Gesture::Look { name } => (name.clone(), None),
            _ => return,
        };
        let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) else {
            return;
        };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("media-drag"),
        ));
        let name = crate::controls::text::elide(&name, 30);
        let length = |n: i64| match &d.drag.gesture {
            Gesture::Media { media, .. } => self
                .project()
                .and_then(|p| Some(p.clip_timecode(p.media(*media)?, n)))
                .unwrap_or_else(|| self.src_tc(n)),
            _ => self.src_tc(n),
        };
        let text = match range {
            Some((a, b)) => format!("{name}  {}", length(b - a)),
            None => name,
        };
        let galley = painter.layout_no_wrap(text, FontId::proportional(12.0), Color32::WHITE);
        let at = pos + vec2(12.0, 10.0);
        painter.rect_filled(
            Rect::from_min_size(at - vec2(4.0, 2.0), galley.size() + vec2(8.0, 4.0)),
            3.0,
            theme::colors().clip,
        );
        painter.galley(at, galley, Color32::WHITE);
        let extra_y = if d.preview.request.is_none()
            && let Some(note) = &d.preview.note
        {
            painter.text(
                at + vec2(0.0, 20.0),
                Align2::LEFT_TOP,
                note,
                FontId::proportional(10.0),
                theme::colors().accent,
            );
            14.0
        } else {
            0.0
        };
        if d.preview.request.is_none()
            && crate::panels::timeline::gesture::overlay_drag(&d.drag.gesture)
                .and_then(|o| self.overlay_item(pos, o))
                .is_none()
        {
            painter.text(
                at + vec2(0.0, 20.0 + extra_y),
                Align2::LEFT_TOP,
                match (&d.drag.gesture, range) {
                    (Gesture::Look { .. }, _) => "drop on a subtitle track header",
                    (_, Some(_)) => "drop on the timeline",
                    (_, None) => "drop on a clip",
                },
                FontId::proportional(10.0),
                theme::colors().text_dim,
            );
        }
    }
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn start_bin_drag(&mut self, path: &str, press: Pos2) {
        if path.is_empty() {
            return;
        }
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Bin {
                    path: path.to_string(),
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_media_drag(
        &mut self,
        (media, range): (MediaId, (i64, i64)),
        rest: Vec<(MediaId, (i64, i64))>,
        grab: usize,
        press: Pos2,
    ) {
        self.start_media_stream_drag((media, range), rest, grab, None, press);
    }

    pub(crate) fn start_media_stream_drag(
        &mut self,
        (media, range): (MediaId, (i64, i64)),
        rest: Vec<(MediaId, (i64, i64))>,
        grab: usize,
        audio_stream: Option<u32>,
        press: Pos2,
    ) {
        if range.1 <= range.0 {
            return;
        }
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Media {
                    media,
                    range,
                    video_only: audio_stream.is_none() && self.video_only,
                    audio_only: audio_stream.is_some() || self.audio_only,
                    audio_stream,
                    rest,
                    grab,
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_compound_drag(
        &mut self,
        (compound, nested): (TimelineId, bool),
        name: &str,
        len: i64,
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Compound {
                    compound,
                    name: name.to_string(),
                    len,
                    nested,
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_title_drag(
        &mut self,
        p: &Project,
        template: crate::controls::title::Template,
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Title {
                    template: Box::new(template),
                    len: lookup::titles::default_length(p),
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_generator_drag(
        &mut self,
        (kind, settings, label): (
            vidcut_project::model::GeneratorKind,
            vidcut_commands::GeneratorSettings,
            String,
        ),
        len: i64,
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Generator {
                    kind,
                    settings,
                    label,
                    len,
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_adjustment_drag(&mut self, len: i64, press: Pos2) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::Adjustment { len }, press),
            false,
        ));
    }

    pub(crate) fn start_transition_drag(
        &mut self,
        (kind, label): (vidcut_project::model::PictureTransition, &'static str),
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::Transition { kind, label }, press),
            false,
        ));
    }

    pub(crate) fn start_audio_transition_drag(
        &mut self,
        (kind, label): (vidcut_project::model::AudioTransition, &'static str),
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::AudioTransition { kind, label }, press),
            false,
        ));
    }

    pub(crate) fn start_effect_drag(
        &mut self,
        (kind, label): (vidcut_project::model::EffectType, &'static str),
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::Effect { kind, label }, press),
            false,
        ));
    }

    pub(crate) fn start_audio_plugin_drag(
        &mut self,
        format: vidcut_project::model::PluginFormat,
        id: String,
        label: String,
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::AudioPlugin { format, id, label }, press),
            false,
        ));
    }

    pub(crate) fn start_look_drag(&mut self, name: String, press: Pos2) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::Look { name }, press),
            false,
        ));
    }
}
