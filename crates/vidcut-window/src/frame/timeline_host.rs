use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use eframe::egui::{self, Align2, Color32, FontId, Key, Pos2, Rect, RichText, pos2, vec2};
use vidcut_commands::{
    AnyTrackRef, ClipRef, ClipSet, CueRef, EditChangeDuration, EditCommand, EditCopy, EditCut,
    EditDeleteRange, EditDetectSceneCuts, EditTool, EditTrim, EditTrimToPlayhead, EffectChange,
    HolderRef, KeyframesAdd, KeyframesPick, MarkersSet, NewTrack, OneOrMany, Page, PictureCommand,
    ProjectCommand, Request, Resync, SelectionSet, SubtitlesCommand, SubtitlesSet, TimelineCommand,
    TrackAdd, TrackRef, TrackSet, ViewerMode, WindowCommand,
};
use vidcut_project::analysis;
use vidcut_project::catalog::listed;
use vidcut_project::lookup;
use vidcut_project::model::{
    ClipCache, ClipId, ClipRetime, Cue, CueId, Edge, ElasticWave, MediaId, PictureTool, Place,
    Project, SheetId, SubtitleTrack, SubtitleTrackId, TrackId, TrackKind, TrackSlot,
};
use vidcut_project::sound_sets::FadeEnd;
use vidcut_project::speech::Detect;
use vidcut_project::time::{Keyword, RangeEnd, RangeSpec, TimeSpec};
use vidcut_settings::looks::{LookKind, Styled};
use vidcut_settings::shortcuts::Action;

use crate::bridge::{self, PlayerId};
use crate::controls::ask::Ask;
use crate::controls::jkl::Jkl;
use crate::controls::new_compound::NewCompound;
use crate::controls::new_cue::new_cue;
use crate::controls::number::Number;
use crate::controls::theme::{self, dim};
use crate::frame::shortcuts::Fired;
use crate::frame::workspace::Workspace;
use crate::panels::timeline::cues::{CueHit, CueMenu, DESTINATION, hit, unlocked, unlocked_clips};
use crate::panels::timeline::dialogs::track_toggle_plan;
use crate::panels::timeline::edit_points::{
    BORING_SECS, EditSel, JUMP_FRAMES, Side, ZOOM, audio_points, closest_cut, gap_at, linked_edits,
    nearest_edit, nearest_edit_on, repaint_in,
};
use crate::panels::timeline::geometry::{Row, RowTrack, Rows, Scale, header_parts};
use crate::panels::timeline::gesture::{Drag, Gesture, Preview};
use crate::panels::timeline::tools::{
    Around, Dynamic, DynamicMode, DynamicTarget, SilenceDialog, Stripe, dynamic_preview, faster,
    first_clip, heard, landing, nearer_end, next_step_in, silence_reads,
};
use crate::panels::timeline::widgets::{marker_colors, marker_field};
use crate::panels::timeline::{
    ActiveDrag, EDGE_GLOW, RING, SectionSpeed, SpeedDialog, edits, geometry, header_button, icon,
    paint,
};

impl Workspace {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn cue_gesture(
        &mut self,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        press: Pos2,
        upper: bool,
        additive: bool,
    ) -> Option<Gesture> {
        let row = rows.at(press.y)?;
        let sub_id = row.track.subtitle()?;
        let t = p.subtitle_by_id(sheet_id, sub_id)?;
        let under = hit(t, scale, row.rect.rect, press).filter(|_| !t.locked);
        Some(match under {
            Some(CueHit::Edge(cue, edge)) => {
                let c = p.cue(sheet_id, cue)?;
                Gesture::CueTrim {
                    from: if edge == Edge::Head { c.start } else { c.end() },
                    cue,
                    edge,
                }
            }
            Some(CueHit::Body(id)) => {
                let mut cues = if self.snap.selection.cues.contains(&id) {
                    self.snap.selection.cues.to_vec()
                } else {
                    self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            cues: Some(OneOrMany::One(CueRef::Id(id))),
                            clips: Some(OneOrMany::Many(Vec::new())),
                            ..SelectionSet::default()
                        },
                    )));
                    vec![id]
                };
                cues.retain(|&c| p.cue(sheet_id, c).is_some());
                let start = cues
                    .iter()
                    .filter_map(|&c| p.cue(sheet_id, c))
                    .map(|c| c.start)
                    .min()?;
                let end = cues
                    .iter()
                    .filter_map(|&c| p.cue(sheet_id, c))
                    .map(Cue::end)
                    .max()?;
                Gesture::CueMove {
                    cues,
                    from: sub_id,
                    grab: scale.frame(press.x),
                    start,
                    len: end - start,
                }
            }
            None if upper => Gesture::Scrub {
                drag_content: false,
                from: self.drawn_playhead() as f64,
            },
            None => Gesture::Marquee {
                additive,
                edits: false,
            },
        })
    }

    pub(crate) fn cue_hover(
        &self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        row: &Row,
        scale: &Scale,
        pos: Pos2,
    ) {
        let Some(t) = row
            .track
            .subtitle()
            .and_then(|id| p.subtitle_by_id(sheet_id, id))
            .filter(|t| !t.locked)
        else {
            return;
        };
        let Some(CueHit::Edge(id, edge)) = hit(t, scale, row.rect.rect, pos) else {
            return;
        };
        let Some(c) = p.cue(sheet_id, id) else {
            return;
        };
        let (x, side, kind) = match edge {
            Edge::Head => (scale.xf(c.start), 1.0, paint::TrimPointer::Start),
            Edge::Tail => (scale.xf(c.end()), -1.0, paint::TrimPointer::End),
        };
        let green = Color32::from_rgb(90, 220, 120);
        let ys = row.rect.rect.y_range();
        let span = |w: f32| {
            let far = x + side * w;
            Rect::from_x_y_ranges(x.min(far)..=x.max(far), ys)
        };
        ui.painter()
            .rect_filled(span(18.0), 0.0, green.gamma_multiply(0.25));
        ui.painter().rect_filled(span(4.0), 0.0, green);
        ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("timeline-pointer"),
        ));
        paint::trim_pointer(&painter, pos, kind);
    }

    pub(crate) fn cue_secondary(
        &mut self,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
        upper: bool,
    ) -> bool {
        let Some(row) = rows.at(pos.y) else {
            return false;
        };
        let Some(sub_id) = row.track.subtitle() else {
            return false;
        };
        let cue = p
            .subtitle_by_id(sheet_id, sub_id)
            .and_then(|t| hit(t, scale, row.rect.rect, pos))
            .map(|h| h.cue());
        if let Some(id) = &cue {
            *self.timeline.host_transition_mut() = None;
            self.timeline.set_edit(None);
            if !self.snap.selection.cues.contains(id) {
                self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                    SelectionSet {
                        cues: Some(OneOrMany::One(CueRef::Id(*id))),
                        clips: Some(OneOrMany::Many(Vec::new())),
                        ..SelectionSet::default()
                    },
                )));
            }
        }
        *self.timeline.host_cue_menu_mut() = Some(CueMenu {
            upper,
            track: sub_id,
            cue,
        });
        *self.timeline.host_clip_menu_mut() = None;
        *self.timeline.host_transition_menu_mut() = None;
        true
    }

    pub(crate) fn cue_menus(
        &mut self,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
    ) {
        let Some(m) = self
            .timeline
            .host_cue_menu()
            .clone()
            .filter(|m| m.upper == upper)
        else {
            return;
        };
        if resp
            .context_menu(|ui| self.cue_menu(ui, p, sheet_id, &m))
            .is_none()
        {
            *self.timeline.host_cue_menu_mut() = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn cue_click(
        &mut self,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        (rows, scale): (&Rows, &Scale),
        pos: Pos2,
        upper: bool,
        mods: egui::Modifiers,
    ) -> bool {
        let Some(row) = rows.at(pos.y) else {
            return false;
        };
        let Some(sub_id) = row.track.subtitle() else {
            return false;
        };
        let under = p
            .subtitle_by_id(sheet_id, sub_id)
            .and_then(|t| hit(t, scale, row.rect.rect, pos))
            .map(|h| h.cue());
        if resp.double_clicked() || resp.triple_clicked() {
            if let Some(id) = under {
                self.open_cue(sheet_id, id);
            }
            return true;
        }
        if !resp.clicked() {
            return false;
        }
        self.show_timeline();
        *self.timeline.host_transition_mut() = None;
        self.timeline.set_edit(None);
        match under {
            Some(id) => self.click_cue(id, mods, p, sheet_id),
            None => {
                if !mods.command {
                    self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            clips: Some(OneOrMany::Many(Vec::new())),
                            cues: Some(OneOrMany::Many(Vec::new())),
                            ..SelectionSet::default()
                        },
                    )));
                }
                if upper {
                    self.seek(
                        crate::bridge::PlayerId::Timeline,
                        scale.under(pos.x).clamp(0, p.end(sheet_id)),
                        false,
                    );
                }
            }
        }
        true
    }

    fn click_cue(&mut self, id: CueId, mods: egui::Modifiers, p: &Project, sheet_id: &SheetId) {
        let mut sel = self.snap.selection.cues.to_vec();
        if mods.command {
            match sel.iter().position(|&c| c == id) {
                Some(i) => {
                    sel.remove(i);
                }
                None => sel.push(id),
            }
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    cues: Some(OneOrMany::Many(
                        sel.iter().copied().map(CueRef::Id).collect(),
                    )),
                    ..SelectionSet::default()
                },
            )));
            return;
        }
        if mods.shift
            && let Some(&last) = sel.last()
            && let (Some((ta, a)), Some((tb, b))) =
                (p.find_cue(sheet_id, last), p.find_cue(sheet_id, id))
            && ta == tb
        {
            sel = p.subtitles(sheet_id)[ta].cues[a.min(b)..=a.max(b)]
                .iter()
                .map(|c| c.id)
                .collect();
        } else {
            sel = vec![id];
        }
        self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
            SelectionSet {
                cues: Some(OneOrMany::Many(
                    sel.iter().copied().map(CueRef::Id).collect(),
                )),
                clips: Some(OneOrMany::Many(Vec::new())),
                ..SelectionSet::default()
            },
        )));
    }

    fn cue_menu(&mut self, ui: &mut egui::Ui, p: &Project, sheet_id: &SheetId, m: &CueMenu) {
        let at = self.snap.timeline.position;
        if let Some(id) = m.cue
            && let Some(c) = p.cue(sheet_id, id)
        {
            let cues = if self.snap.selection.cues.contains(&id) {
                self.snap.selection.cues.to_vec()
            } else {
                vec![id]
            };
            if ui.button("Edit Subtitle…").clicked() {
                self.open_cue(sheet_id, id);
                ui.close();
            }
            ui.menu_button("Position", |ui| {
                for (place, label) in [
                    (Place::Top, "Top"),
                    (Place::Middle, "Middle"),
                    (Place::Bottom, "Bottom"),
                ] {
                    if ui.radio(c.place == place, label).clicked() {
                        let commands = unlocked(p, sheet_id, &cues)
                            .into_iter()
                            .map(|q| {
                                Request::Subtitles(SubtitlesCommand::SubtitlesSet(SubtitlesSet {
                                    place: Some(place),
                                    ..SubtitlesSet::new(CueRef::Id(q))
                                }))
                            })
                            .collect();
                        self.send_requests(
                            commands,
                            Some(format!(
                                "Show {} subtitles at the {}",
                                cues.len(),
                                label.to_lowercase()
                            )),
                        );
                        ui.close();
                    }
                }
            });
            ui.separator();
            let inside = c.start < at && at < c.end();
            let bindings = self.snap.bindings.clone();
            if ui
                .add_enabled(
                    inside,
                    egui::Button::new(bindings.named("Split at Playhead", Action::Split)),
                )
                .clicked()
            {
                self.split_at_playhead(sheet_id);
                ui.close();
            }
            if !inside {
                crate::controls::dialog::why(ui, "the playhead isn't inside it");
            }
            let track = p.find_cue(sheet_id, id).map(|(t, _)| t);
            let joinable = cues.len() > 1
                && cues
                    .iter()
                    .all(|&q| p.find_cue(sheet_id, q).map(|(t, _)| t) == track);
            let join = ui.add_enabled(joinable, egui::Button::new("Join Subtitles"));
            if !joinable {
                crate::controls::dialog::why(ui, "select two or more on one track");
            }
            if join.clicked() {
                let cues = cues.into_iter().map(CueRef::Id).collect();
                self.send_request(Request::Subtitles(SubtitlesCommand::SubtitlesJoin {
                    cues: OneOrMany::Many(cues),
                }));
                ui.close();
            }
            if ui
                .button(bindings.named("Delete", Action::Delete))
                .clicked()
            {
                self.delete_key(sheet_id, false, false);
                ui.close();
            }
            ui.separator();
        }
        self.subtitle_track_items(sheet_id, ui, m.track);
    }

    fn subtitle_track_items(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        track: SubtitleTrackId,
    ) {
        if ui.button("Add Subtitle").clicked() {
            self.add_subtitle(sheet_id, ui.ctx(), Some(track));
            ui.close();
        }
        if ui.button("Export Subtitle…").clicked() {
            self.export_subtitle(sheet_id, ui.ctx(), Some(track));
            ui.close();
        }
        if ui.button("Re-time to Speech…").clicked() {
            self.timeline.open_retime(track);
            ui.close();
        }
        if ui.button("Synchronize Word Timings").clicked() {
            self.time_words(sheet_id, track);
            ui.close();
        }
        let style = self
            .project()
            .and_then(|p| p.subtitle_by_id(sheet_id, track))
            .map(|t| t.style.clone());
        let looks = self.inspector.looks(LookKind::Subtitles).to_vec();
        ui.menu_button("Apply Look", |ui| {
            for (i, l) in looks.iter().enumerate() {
                let Styled::Subtitles(s) = &l.styled else {
                    continue;
                };
                if i > 0 && looks[i - 1].built_in && !l.built_in {
                    ui.separator();
                }
                let r = ui.selectable_label(style.as_ref() == Some(&s.style), &l.name);
                if r.clicked() {
                    if style.is_some() {
                        self.send_request(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                            look: Some(l.name.clone()),
                            ..TrackSet::new(AnyTrackRef::from(track))
                        })));
                    }
                    ui.close();
                }
            }
        });
    }

    fn send_batch(&self, p: &Project, sheet_id: &SheetId, commands: Vec<Request>) {
        let names: Vec<String> = commands
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let name = bridge::ask().label(c, p, sheet_id);
                match (i, name.chars().next()) {
                    (0, _) | (_, None) => name,
                    (_, Some(first)) => first.to_lowercase().chain(name.chars().skip(1)).collect(),
                }
            })
            .collect();
        let label = match names.as_slice() {
            [rest @ .., last] if !rest.is_empty() => format!("{}, and {last}", rest.join(", ")),
            _ => names.concat(),
        };
        self.send_requests(commands, Some(label));
    }

    pub(crate) fn delete_selected(&self, sheet_id: &SheetId, lift: bool, across: bool) {
        let Some(p) = self.project() else {
            return;
        };
        let selection = &self.snap.selection;
        let cues = unlocked(p, sheet_id, &selection.cues);
        let (cues, clips) = if selection.clips.is_empty() {
            (selection.cues.to_vec(), Vec::new())
        } else if cues.is_empty() {
            (Vec::new(), selection.clips.to_vec())
        } else {
            (cues, unlocked_clips(p, sheet_id, &selection.clips, None))
        };
        let mut commands = Vec::new();
        if !cues.is_empty() {
            commands.push(Request::Subtitles(SubtitlesCommand::SubtitlesRemove {
                cues: OneOrMany::Many(cues.into_iter().map(CueRef::Id).collect()),
            }));
        }
        if !clips.is_empty() {
            commands.push(Request::Edit(EditCommand::EditDelete {
                clips: OneOrMany::Many(clips.into_iter().map(ClipRef::Id).collect()),
                lift,
                alone: false,
                across,
            }));
        }
        self.send_batch(p, sheet_id, commands);
    }

    pub(crate) fn add_subtitle(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        track: Option<SubtitleTrackId>,
    ) {
        let at = self.snap.timeline.position;
        let Some(batch) = self.project().map(|p| new_cue(p, sheet_id, track, at)) else {
            return;
        };
        self.text
            .add_after(Ask::send_request(&self.live, ctx, batch));
    }

    pub(crate) fn split_at_playhead(&self, sheet_id: &SheetId) {
        let Some(p) = self.project() else {
            return;
        };
        let at = self.snap.timeline.position;
        let selection = &self.snap.selection;
        let under = |cues: &[CueId]| -> Vec<Request> {
            cues.iter()
                .filter(|&&q| {
                    p.cue(sheet_id, q)
                        .is_some_and(|c| c.start < at && at < c.end())
                })
                .map(|&q| {
                    Request::Subtitles(SubtitlesCommand::SubtitlesSplit {
                        cue: CueRef::Id(q),
                        at: Some(TimeSpec::Frames(at)),
                    })
                })
                .collect()
        };
        let split = |clips: &[ClipId]| {
            Request::Edit(EditCommand::EditSplit {
                at: OneOrMany::One(TimeSpec::Frames(at)),
                clips: clips.iter().copied().map(ClipRef::Id).collect(),
                alone: false,
            })
        };
        let commands = if selection.cues.is_empty() {
            vec![split(&selection.clips)]
        } else if selection.clips.is_empty() {
            under(&selection.cues)
        } else {
            let cues = under(&unlocked(p, sheet_id, &selection.cues));
            let clips = unlocked_clips(p, sheet_id, &selection.clips, Some(at));
            match (cues.is_empty(), clips.is_empty()) {
                (true, _) => vec![split(&selection.clips)],
                (false, true) => cues,
                (false, false) => std::iter::once(split(&clips)).chain(cues).collect(),
            }
        };
        self.send_batch(p, sheet_id, commands);
    }

    fn track_name_field(
        &mut self,
        ui: &mut egui::Ui,
        (ti, t): (usize, &SubtitleTrack),
        field: egui::Id,
    ) {
        let Some((_, text)) = self.timeline.host_track_naming_mut().as_mut() else {
            return;
        };
        let r = ui.add(
            egui::TextEdit::singleline(text)
                .id(field)
                .font(egui::TextStyle::Small)
                .desired_width(f32::INFINITY),
        );
        if r.has_focus() {
            return;
        }
        let text = text.trim().to_string();
        *self.timeline.host_track_naming_mut() = None;
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) && text != t.display_name(ti) {
            self.send_request(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                name: Some(text),
                ..TrackSet::new(AnyTrackRef::from(t.id))
            })));
        }
    }

    fn track_name_button(
        &mut self,
        sheet_id: &SheetId,
        ui: &mut egui::Ui,
        (ti, t): (usize, &SubtitleTrack),
        field: egui::Id,
    ) {
        let r = ui.add(
            egui::Button::selectable(false, RichText::new(t.display_name(ti)).strong().small())
                .truncate(),
        );
        if r.double_clicked() {
            *self.timeline.host_track_naming_mut() =
                Some((RowTrack::Subtitle(t.id), t.display_name(ti)));
            ui.memory_mut(|m| m.request_focus(field));
        }
        r.context_menu(|ui| {
            self.subtitle_track_items(sheet_id, ui, t.id);
            if ui.button("Name and Style…").clicked() {
                self.open_track_dialog(sheet_id, ti, t);
                ui.close();
            }
            if ui.button("Add Subtitle Track").clicked() {
                self.send_request(Request::Timeline(TimelineCommand::TrackAdd(TrackAdd::new(
                    NewTrack::Subtitle,
                ))));
                ui.close();
            }
            ui.separator();
            let n = t.cues.len();
            let text = if n == 0 {
                "Remove Track".to_string()
            } else {
                format!("Remove Track and Its {n} Subtitle(s)")
            };
            if ui.button(text).clicked() {
                self.send_request(Request::Timeline(TimelineCommand::TrackRemove {
                    track: AnyTrackRef::from(t.id),
                    force: true,
                }));
                ui.close();
            }
        });
    }

    pub(crate) fn subtitle_header(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        ti: usize,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        let (t, id) = (&p.subtitles(sheet_id)[ti], SubtitleTrack::place(ti));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(rect.intersect(child.clip_rect()));
        child.spacing_mut().button_padding.x = 3.0;
        let parts = header_parts(rect);
        crate::panels::timeline::label_line(&child, parts.label);
        self.track_label(
            &mut child,
            parts.label,
            RowTrack::Subtitle(t.id),
            p,
            sheet_id,
            false,
        );
        let destination = parts.name.with_max_x(parts.name.left() + DESTINATION);
        let label = format!("ST{}", id.trim_start_matches('S'));
        let r = child.put(
            destination,
            egui::Button::selectable(t.destination, RichText::new(&label).small()),
        );
        let what = format!("Destination {id}");
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, t.destination, &what)
        });
        if r.on_hover_text("Destination").clicked() {
            self.send_request(Request::Timeline(TimelineCommand::TrackSet(TrackSet {
                destination: Some(!t.destination),
                ..TrackSet::new(AnyTrackRef::from(t.id))
            })));
        }
        let mut name = child.new_child(
            egui::UiBuilder::new()
                .max_rect(parts.name.with_min_x(destination.right() + 4.0))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let field = egui::Id::unique(("subtitle-track-name", t.id));
        if self
            .timeline
            .host_track_naming()
            .as_ref()
            .is_some_and(|(naming, _)| *naming == RowTrack::Subtitle(t.id))
        {
            self.track_name_field(&mut name, (ti, t), field);
        } else {
            self.track_name_button(sheet_id, &mut name, (ti, t), field);
        }
        let lock = if t.locked {
            icon::LOCKED
        } else {
            icon::UNLOCKED
        };
        let shown = if t.shown {
            icon::VIDEO_ON
        } else {
            icon::VIDEO_OFF
        };
        let buttons = [
            (
                "Lock",
                "Lock Track",
                t.locked,
                lock,
                TrackSet {
                    locked: Some(!t.locked),
                    ..TrackSet::new(AnyTrackRef::from(t.id))
                },
                parts.icons[1],
            ),
            (
                "Show",
                "Hide Track",
                !t.shown,
                shown,
                TrackSet {
                    shown: Some(!t.shown),
                    ..TrackSet::new(AnyTrackRef::from(t.id))
                },
                parts.icons[4],
            ),
        ];
        for (what, tip, lit, glyph, change, at) in buttons {
            let name = format!("{what} {id}");
            if header_button(&mut child, at, glyph, &name, lit)
                .on_hover_text(tip)
                .clicked()
            {
                self.send_request(Request::Timeline(TimelineCommand::TrackSet(change)));
            }
        }
    }

    pub(crate) fn silence_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.host_silence_mut().take() else {
            return;
        };
        let bindings = self.snap.bindings.clone();
        let rev = self.project().map(|p| p.rev);
        if std::mem::replace(&mut d.rev, rev) != rev {
            let reads = self.project().map(|p| silence_reads(p, sheet_id, &d.clips));
            if d.reads != reads {
                d.reads = reads;
                d.forget_found();
            }
        }
        if let Some((params, ask)) = &d.asked
            && let Some(result) = ask.take()
        {
            match result {
                Ok(r) => {
                    d.stripes = match &r.result {
                        vidcut_commands::Answer::Edit(
                            vidcut_commands::EditAnswer::EditRippleDeleteSilence(a),
                        ) => a
                            .removed
                            .iter()
                            .map(|p| Stripe {
                                clip: p.clip,
                                start: p.start,
                                end: p.end,
                                keep: false,
                            })
                            .collect(),
                        _ => Default::default(),
                    };
                    d.error = None;
                }
                Err(e) => {
                    d.stripes.clear();
                    d.error = Some(e.message);
                }
            }
            d.found = d.stripes.clone();
            d.held = None;
            d.found_for = Some(params.clone());
            d.asked = None;
        }
        let params = d.params();
        let needs = match d.detect == Detect::Speech && !d.download {
            true => bridge::ask().missing_for_speech(&[]),
            false => Vec::new(),
        };
        if d.asked.is_none() && !d.current() && needs.is_empty() {
            d.asked = Some((
                params.clone(),
                Ask::send_request_dry(
                    &self.live,
                    ctx,
                    Request::Edit(EditCommand::EditRippleDeleteSilence(params.clone())),
                ),
            ));
        }
        self.silence_skips(&mut d);
        let mut open = true;
        let (mut remove, mut select_ranges, mut cancel) = (false, false, false);
        let fps = self.fps().as_f64().max(1.0);
        let what = match d.clips.as_slice() {
            [one] => one.to_string(),
            many => format!("{} clips", many.len()),
        };
        let speech = d.detect == Detect::Speech;
        let (cut, kept, finding) = match speech {
            false => ("the silent parts", "audible", "Finding silence…"),
            true => ("what isn't speech", "spoken", "Finding speech…"),
        };
        let edited = d.edited();
        let others = self.project().is_some_and(|p| {
            d.cut().any(|s| {
                let own = p.find_clip(sheet_id, s.clip).map(|(ti, _)| ti);
                p.tracks(sheet_id).iter().enumerate().any(|(ti, t)| {
                    Some(ti) != own && !t.locked && t.clips.any_within(s.start, s.end)
                })
            })
        });
        let settled = d.current();
        let before = d.shot();
        use crate::controls::dialog;
        dialog::window(ctx, "Ripple Delete Silence", &mut open, |ui| {
            dialog::form(ui, "silence-form", |ui| {
                dialog::row(ui, "Cuts", |ui| ui.label(format!("{cut} of {what}")));
                dialog::row(ui, "Detect", |ui| {
                    dialog::switch(ui, |ui| {
                        ui.selectable_value(&mut d.detect, Detect::Level, "Sound Level");
                        ui.selectable_value(&mut d.detect, Detect::Speech, "Speech");
                    });
                });
                dialog::row(ui, "Threshold", |ui| {
                    if speech {
                        ui.add(
                            Number::new(&mut d.speech_threshold)
                                .update_while_editing(false)
                                .range(0.0..=1.0)
                                .speed(0.01)
                                .fixed_decimals(2),
                        );
                        ui.label(dim("speech from this probability"));
                    } else {
                        ui.add(
                            Number::new(&mut d.threshold_db)
                                .update_while_editing(false)
                                .range(analysis::SILENCE_LEVELS)
                                .speed(0.5)
                                .suffix(" dB"),
                        );
                        ui.label(dim("quieter is silence"));
                    }
                });
                if speech {
                    dialog::row(ui, "Shortest Speech", |ui| {
                        ui.add(
                            Number::new(&mut d.min_speech)
                                .update_while_editing(false)
                                .range(0.0..=5.0)
                                .speed(0.01)
                                .suffix(" s"),
                        );
                    });
                }
                let seconds = |ui: &mut egui::Ui, v: &mut f64, low: f64, high: f64| {
                    ui.add(
                        Number::new(v)
                            .update_while_editing(false)
                            .range(low..=high)
                            .speed(0.01)
                            .suffix(" s"),
                    );
                };
                let frames = |ui: &mut egui::Ui, v: &mut i64, range| {
                    ui.add(
                        Number::new(v)
                            .update_while_editing(false)
                            .range(range)
                            .speed(0.25)
                            .suffix(" frames"),
                    );
                };
                dialog::row(ui, "Pre Head", |ui| {
                    match speech {
                        true => seconds(ui, &mut d.pre_head, 0.0, 5.0),
                        false => frames(ui, &mut d.pre_frames, analysis::SILENCE_MARGINS),
                    }
                    ui.label(dim(format!("kept before each {kept} part")));
                });
                dialog::row(ui, "Post Tail", |ui| {
                    match speech {
                        true => seconds(ui, &mut d.post_tail, 0.0, 5.0),
                        false => frames(ui, &mut d.post_frames, analysis::SILENCE_MARGINS),
                    }
                    ui.label(dim(format!("kept after each {kept} part")));
                });
                dialog::row(ui, "Minimum", |ui| match speech {
                    true => seconds(ui, &mut d.min, 1.0 / fps, 60.0),
                    false => frames(ui, &mut d.min_frames, analysis::SILENCE_MINS),
                });
                dialog::row(ui, "Cross Fade Audio", |ui| {
                    ui.checkbox(&mut d.cross_fade, "")
                });
            });
            if edited {
                dialog::warn(
                    ui,
                    match bindings.first(Action::Undo) {
                        Some(key) => {
                            format!(
                                "A changed setting finds stripes again; {key} brings edits back"
                            )
                        }
                        None => "A changed setting finds stripes again".to_string(),
                    },
                );
            }
            if others {
                dialog::warn(ui, "Other unlocked tracks lose these parts too");
            }
            let all = d.stripes.len();
            let n = d.cut().count();
            let frames: i64 = d.cut().map(|s| s.end - s.start).sum();
            if !needs.is_empty() {
                dialog::note(
                    ui,
                    format!("Speech needs {}, downloaded once.", listed(&needs)),
                );
                if ui.button("Download and Find").clicked() {
                    d.download = true;
                }
            } else {
                match (&d.error, d.current(), d.asked.is_some()) {
                    (Some(e), _, _) => {
                        dialog::warn(ui, e.clone());
                    }
                    (None, _, true) | (None, false, _) => {
                        dialog::note(ui, finding);
                    }
                    (None, true, false) if all == 0 => {
                        dialog::note(ui, "Nothing to remove.");
                    }
                    (None, true, false) => {
                        let of = match n == all {
                            true => String::new(),
                            false => format!(" of {all}"),
                        };
                        ui.label(format!(
                            "Removes {n}{of} parts, {}: the red stripes.",
                            self.src_tc(frames),
                        ));
                    }
                }
            }
            let ready = d.current() && all > 0;
            dialog::form(ui, "silence-stripes", |ui| {
                dialog::row(ui, "Stripes", |ui| {
                    if ui
                        .add_enabled(ready, egui::Button::new("Keep All"))
                        .clicked()
                    {
                        d.mark();
                        d.stripes.iter_mut().for_each(|s| s.keep = true);
                    }
                    if ui
                        .add_enabled(ready, egui::Button::new("Cut All"))
                        .clicked()
                    {
                        d.mark();
                        d.stripes.iter_mut().for_each(|s| s.keep = false);
                    }
                    ui.label(dim(match bindings.first(Action::MarkClip) {
                        Some(key) => format!("click one to keep it; {key} at the playhead"),
                        None => "click one to keep it".to_string(),
                    }));
                });
            });
            dialog::footer(ui, |ui| {
                remove = dialog::main_button(ui, "Remove", ready && n > 0);
                select_ranges = ui
                    .add_enabled(ready && n > 0, egui::Button::new("Select Ranges"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
                if ready && n == 0 {
                    dialog::why(ui, "every part is kept");
                }
            });
        });
        if settled && d.params() != params {
            d.keep(before);
        }
        if remove || select_ranges || cancel || !open {
            self.live.preview(crate::bridge::Preview::Skip(None));
        }
        if remove {
            self.send_request(Request::Edit(EditCommand::EditRippleDeleteSilence(
                d.remove_params(),
            )));
        } else if select_ranges {
            let ranges = d
                .cut()
                .map(|s| RangeSpec {
                    start: TimeSpec::Frames(s.start),
                    end: RangeEnd::At(TimeSpec::Frames(s.end)),
                })
                .collect();
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    ranges: Some(ranges),
                    ..Default::default()
                },
            )));
        } else if open && !cancel {
            *self.timeline.host_silence_mut() = Some(d);
        }
    }

    fn silence_skips(&mut self, d: &mut SilenceDialog) {
        if d.held.is_some() || d.skipped.as_ref() == Some(&d.stripes) {
            return;
        }
        d.skipped = Some(d.stripes.clone());
        let spans = d.spans();
        self.live.preview(crate::bridge::Preview::Skip(
            (!spans.is_empty()).then_some(spans),
        ));
    }

    pub(crate) fn silence_keys(&mut self, fired: &Fired) {
        let at = self.drawn_playhead();
        let Some(d) = self.timeline.host_silence_mut() else {
            return;
        };
        if fired.pressed(Action::MarkClip)
            && let Some(i) = d.at(at)
        {
            d.mark();
            d.stripes[i].keep ^= true;
        }
        let dir = match (
            fired.pressed(Action::PreviousKeyframe),
            fired.pressed(Action::NextKeyframe),
        ) {
            (true, false) => -1,
            (false, true) => 1,
            _ => return,
        };
        if let Some(to) = d.next(at, dir) {
            self.show_timeline();
            self.seek(PlayerId::Timeline, to, false);
            let from = self.snap.timeline.position;
            *self.timeline.host_landing_mut() = Some((to, std::time::Instant::now(), from));
        }
    }

    pub(crate) fn dynamic_way(
        &self,
    ) -> (DynamicMode, bool, crate::panels::timeline::edits::Ripple) {
        (
            self.timeline.host_options().dynamic_mode,
            !self.linked_selection(),
            self.trim_ripple(),
        )
    }

    pub(crate) fn dynamic_target(&self, sheet_id: &SheetId) -> Option<DynamicTarget> {
        let edits = self.timeline.selected_edits();
        if !edits.is_empty() {
            return Some(DynamicTarget::Edits(edits));
        }
        let clips = &self.snap.selection.clips;
        let clips = match self.project() {
            Some(p) if self.linked_selection() => lookup::linked::leads(p, sheet_id, clips),
            _ => clips.to_vec(),
        };
        (!clips.is_empty()).then_some(DynamicTarget::Clips(clips))
    }

    pub(crate) fn toggle_dynamic(&mut self, sheet_id: &SheetId) {
        if self.timeline.host_dynamic().is_some() {
            self.dynamic_stop(sheet_id);
            *self.timeline.host_dynamic_mut() = None;
            self.timeline.set_edit(None);
            return;
        }
        if self.dynamic_target(sheet_id).is_none()
            && let Some(p) = self.project()
            && p.end(sheet_id) > 0
        {
            let sel = if self.desk.page == Page::Edit {
                crate::panels::timeline::nearest_edit_on(
                    p,
                    sheet_id,
                    self.snap.timeline.position,
                    true,
                )
                .map(|(_, s)| s)
            } else {
                let at = lookup::nearest_edit(p, sheet_id, self.snap.timeline.position);
                p.tracks(sheet_id)
                    .id_of_slot(TrackSlot::MAIN)
                    .map(|track| EditSel {
                        at,
                        side: Side::Both,
                        track,
                    })
            };
            self.timeline.set_edit(sel);
        }
        *self.timeline.host_dynamic_mut() = Some(Dynamic::default());
        self.show_timeline();
        self.dynamic_edge(sheet_id);
        self.dynamic_to_head(sheet_id);
    }

    fn dynamic_edge(&mut self, sheet_id: &SheetId) {
        let position = self.snap.timeline.position;
        let end = match (self.dynamic_target(sheet_id), self.shown_project()) {
            (Some(DynamicTarget::Clips(ids)), Some(p)) => first_clip(&p, sheet_id, &ids)
                .is_some_and(|c| nearer_end(position, c.start, c.end())),
            _ => false,
        };
        if let Some(d) = self.timeline.host_dynamic_mut() {
            d.end_edge = end;
        }
    }

    pub(crate) fn dynamic_trim_request(
        &mut self,
        sheet_id: &SheetId,
        r: crate::bridge::DynamicTrim,
        now: f64,
    ) {
        use vidcut_commands::DynamicTrimMode;
        if let Some(mode) = r.mode {
            self.timeline.host_options_mut().dynamic_mode = match mode {
                DynamicTrimMode::Slip => DynamicMode::Slip,
                DynamicTrimMode::Slide => DynamicMode::Slide,
            };
            crate::panels::timeline::save_options(self.timeline.host_options());
        }
        if let Some(on) = r.on
            && on != self.timeline.host_dynamic().is_some()
        {
            self.toggle_dynamic(sheet_id);
        }
        if let Some(side) = r.side
            && self.timeline.lead_edit().is_some()
        {
            let _ = self.set_edit_side(side.into());
        }
        if self.timeline.host_dynamic().is_none() {
            return;
        }
        if let Some(step) = r.step {
            if let Some(d) = self.timeline.host_dynamic_mut() {
                d.pending += step;
            }
            self.dynamic_stop(sheet_id);
        }
        match r.run {
            Some(0.0) => self.dynamic_stop(sheet_id),
            Some(speed) => self.dynamic_start(sheet_id, speed, now),
            None => {}
        }
    }

    pub(crate) fn trim_drawn(&self, p: &Project, sheet_id: &SheetId) -> Option<(Project, i64)> {
        self.dynamic_drawn(p, sheet_id)
            .or_else(|| self.strip_drawn(p, sheet_id))
    }

    pub(crate) fn strip_drawn(&self, p: &Project, sheet_id: &SheetId) -> Option<(Project, i64)> {
        let (e, by) = (*self.timeline.host_strip_drag())?;
        let selected = (*self.timeline.host_edit())?;
        if (selected.at, selected.track) != (e.at, e.track) {
            return None;
        }
        let mut trimmed = p.clone();
        let mode = self.dynamic_way();
        let at = dynamic_preview(
            &mut trimmed,
            sheet_id,
            &DynamicTarget::Edits(vec![e]),
            mode,
            by,
        )
        .ok()?;
        Some((trimmed, at))
    }

    pub(crate) fn dynamic_drawn(&self, p: &Project, sheet_id: &SheetId) -> Option<(Project, i64)> {
        let pending = self.timeline.host_dynamic().as_ref()?.pending;
        if pending == 0 {
            return None;
        }
        let target = self.dynamic_target(sheet_id)?;
        let mut trimmed = p.clone();
        let at =
            dynamic_preview(&mut trimmed, sheet_id, &target, self.dynamic_way(), pending).ok()?;
        let at = match &target {
            DynamicTarget::Clips(ids) if self.timeline.dynamic_end_edge() => {
                first_clip(&trimmed, sheet_id, ids).map_or(at, |c| c.end())
            }
            _ => at,
        };
        Some((trimmed, at))
    }

    pub(crate) fn dynamic_stopped(&self, sheet_id: &SheetId) -> Option<&str> {
        let d = self.timeline.host_dynamic().as_ref()?;
        let (target, why) = d.stopped.as_ref()?;
        (!d.running() && self.dynamic_target(sheet_id).as_ref() == Some(target))
            .then_some(why.as_str())
    }

    fn dynamic_head(&mut self, sheet_id: &SheetId) -> Option<i64> {
        match self.dynamic_target(sheet_id)? {
            DynamicTarget::Edits(all) => all.last().map(|e| e.at),
            DynamicTarget::Clips(ids) => {
                let end = self.timeline.dynamic_end_edge();
                let p = self.shown_project()?;
                first_clip(&p, sheet_id, &ids).map(|c| if end { c.end() } else { c.start })
            }
        }
    }

    fn dynamic_to_head(&mut self, sheet_id: &SheetId) {
        if let Some(at) = self.dynamic_head(sheet_id)
            && at != self.snap.timeline.position
        {
            self.seek(PlayerId::Timeline, at, false);
            let from = self.snap.timeline.position;
            *self.timeline.host_landing_mut() = Some((at, std::time::Instant::now(), from));
        }
    }

    fn dynamic_start(&mut self, sheet_id: &SheetId, speed: f64, now: f64) {
        if self.dynamic_target(sheet_id).is_none() {
            return;
        }
        let playing = self.snap.timeline.playing;
        let fresh = !self
            .timeline
            .host_dynamic()
            .as_ref()
            .is_some_and(Dynamic::running);
        if fresh {
            self.dynamic_edge(sheet_id);
        }
        let Some(d) = self.timeline.host_dynamic_mut() else {
            return;
        };
        d.around = None;
        d.stopped = None;
        d.run = Some((speed, now, d.pending));
        if playing && fresh {
            self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
        }
        self.show_timeline();
        self.dynamic_to_head(sheet_id);
        self.dynamic_sound(sheet_id, speed);
    }

    fn dynamic_sound(&mut self, sheet_id: &SheetId, speed: f64) {
        let (Some(target), Some(p), Some(d)) = (
            self.dynamic_target(sheet_id),
            self.shown_project(),
            self.timeline.host_dynamic().as_ref(),
        ) else {
            return;
        };
        let mode = self.dynamic_way();
        let a = heard(&p, sheet_id, &target, mode, d.end_edge, d.pending, speed);
        *self.timeline.host_heard_mut() = a.is_some();
        self.live.preview(crate::bridge::Preview::Audition(a));
    }

    fn dynamic_hush(&mut self) {
        if std::mem::take(self.timeline.host_heard_mut()) {
            self.live.preview(crate::bridge::Preview::Audition(None));
        }
    }

    pub(crate) fn dynamic_stop(&mut self, sheet_id: &SheetId) {
        self.dynamic_commit(sheet_id);
        self.dynamic_to_head(sheet_id);
    }

    pub(crate) fn dynamic_commit(&mut self, sheet_id: &SheetId) {
        let playing = self.snap.timeline.playing;
        if let Some(d) = self.timeline.host_dynamic_mut()
            && d.around.take().is_some()
            && playing
        {
            self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
        }
        self.dynamic_hush();
        let trimmed = self
            .shown_project()
            .and_then(|p| self.dynamic_drawn(&p, sheet_id))
            .map(|(q, _)| q);
        let Some(d) = self.timeline.host_dynamic_mut() else {
            return;
        };
        d.run = None;
        let by = std::mem::take(&mut d.pending);
        if by == 0 {
            return;
        }
        d.stopped = None;
        if let Some(DynamicTarget::Clips(_)) = self.dynamic_target(sheet_id)
            && let Some(q) = trimmed
        {
            self.trim_sent(q);
        }
        match self.dynamic_target(sheet_id) {
            Some(DynamicTarget::Edits(_)) => self.nudge_edits(sheet_id, by),
            Some(DynamicTarget::Clips(ids)) => {
                let by = match self.timeline.host_options().dynamic_mode {
                    DynamicMode::Slip => -by,
                    DynamicMode::Slide => {
                        let attached = self.desk.page != Page::Edit;
                        self.send_request(Request::Edit(EditCommand::EditSlide {
                            clips: OneOrMany::Many(ids.into_iter().map(ClipRef::Id).collect()),
                            by: TimeSpec::Frames(by),
                            alone: false,
                            attached,
                        }));
                        return;
                    }
                };
                let commands = ids
                    .into_iter()
                    .map(|id| {
                        Request::Edit(EditCommand::EditSlip {
                            clip: ClipRef::Id(id),
                            by: TimeSpec::Frames(by),
                            alone: false,
                        })
                    })
                    .collect();
                self.send_requests(commands, Some("Dynamic Trim".into()));
            }
            None => {}
        }
    }

    pub(crate) fn dynamic_jkl(&mut self, sheet_id: &SheetId, jkl: Jkl, now: f64) {
        let running = self
            .timeline
            .host_dynamic()
            .as_ref()
            .is_some_and(Dynamic::running);
        let step = self.snap.shuttle_step;
        match jkl {
            Jkl::Play(dir) => {
                let speed = self
                    .timeline
                    .host_dynamic()
                    .as_ref()
                    .map_or(0.0, Dynamic::speed);
                self.dynamic_start(sheet_id, faster(speed, dir, step), now);
            }
            Jkl::Ramp(speed) => self.dynamic_start(sheet_id, speed, now),
            Jkl::Step(dir) => {
                if let Some(d) = self.timeline.host_dynamic_mut() {
                    d.pending += dir as i64;
                }
                self.dynamic_stop(sheet_id);
            }
            Jkl::Slow(speed) => self.dynamic_start(sheet_id, speed, now),
            Jkl::Stop if running => self.dynamic_stop(sheet_id),
            Jkl::Stop => {
                if self.snap.timeline.playing {
                    self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
                }
            }
        }
    }

    pub(crate) fn dynamic_keys(&mut self, sheet_id: &SheetId, fired: &Fired) {
        let running = self
            .timeline
            .host_dynamic()
            .as_ref()
            .is_some_and(Dynamic::running);
        let playing = self.snap.timeline.playing;
        if fired.struck(Action::Stop) && self.dynamic_target(sheet_id).is_some() {
            if running {
                self.dynamic_stop(sheet_id);
            } else if playing {
                self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
            }
        }
        if fired.pressed(Action::PlayOrStop) {
            if running {
                self.dynamic_stop(sheet_id);
            } else if playing {
                self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
            } else {
                self.play_around();
            }
        }
    }

    fn play_around(&mut self) {
        let at = self.drawn_playhead();
        let fps = self.fps().as_f64();
        let pre = (self.snap.pre_roll_secs * fps).round() as i64;
        let post = (self.snap.post_roll_secs * fps).round() as i64;
        self.seek(PlayerId::Timeline, (at - pre).max(0), false);
        self.send_request(Request::Window(WindowCommand::PlayerPlay {
            speed: Some(1.0),
            viewer: Some(ViewerMode::Timeline),
            smooth: false,
        }));
        if let Some(d) = self.timeline.host_dynamic_mut() {
            d.around = Some(Around {
                until: at + post,
                back: at,
                playing: false,
            });
        }
    }

    pub(crate) fn dynamic_tick(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        profiling::function_scope!();
        if !self
            .timeline
            .host_dynamic()
            .as_ref()
            .is_some_and(Dynamic::running)
        {
            self.dynamic_hush();
        }
        let fps = self.fps().as_f64();
        let now = ctx.input(|i| i.time);
        let playing = self.snap.timeline.playing;
        let position = self.snap.timeline.position;
        let mut ended = None;
        let mode = self.dynamic_way();
        if let Some((speed, t0, base)) = self.timeline.host_dynamic().as_ref().and_then(|d| d.run)
            && let (Some(target), Some(p)) = (self.dynamic_target(sheet_id), self.shown_project())
            && let Some(d) = self.timeline.host_dynamic_mut()
        {
            let tried =
                |by: i64| dynamic_preview(&mut Project::clone(&p), sheet_id, &target, mode, by);
            let want = base + (speed * fps * (now - t0)).round() as i64;
            if want != d.pending
                && let Err(e) = tried(want)
            {
                let step = if want > d.pending { 1 } else { -1 };
                let mut why = e.message;
                while d.pending != want {
                    match tried(d.pending + step) {
                        Ok(_) => d.pending += step,
                        Err(e) => {
                            why = e.message;
                            break;
                        }
                    }
                }
                ended = Some(why);
            } else {
                d.pending = want;
                if let Some(wait) = next_step_in(speed, fps, now - t0) {
                    crate::panels::timeline::repaint_in(
                        ctx,
                        std::time::Duration::from_secs_f64(wait),
                    );
                }
            }
        }
        if let Some(why) = ended {
            self.dynamic_stop(sheet_id);
            let target = self.dynamic_target(sheet_id);
            if let (Some(d), Some(target)) = (self.timeline.host_dynamic_mut(), target) {
                d.stopped = Some((target, why));
            }
            ctx.request_repaint();
        }
        let Some(d) = self.timeline.host_dynamic_mut() else {
            return;
        };
        let Some(a) = &mut d.around else {
            return;
        };
        a.playing |= playing;
        if a.playing && (!playing || position >= a.until) {
            let back = a.back;
            d.around = None;
            if playing {
                self.send_request(Request::Window(WindowCommand::PlayerPause { viewer: None }));
            }
            self.seek(PlayerId::Timeline, back, false);
        }
    }

    pub(crate) fn gap_under(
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

    pub(crate) fn selected_gap(
        &self,
        p: &Project,
        sheet_id: &SheetId,
    ) -> Option<(TrackId, i64, i64)> {
        let (track, a, b) = (*self.timeline.host_gap())?;
        let sel = &self.snap.selection;
        let alone =
            sel.clips.is_empty() && sel.cues.is_empty() && self.timeline.lead_edit().is_none();
        let t = p.tracks(sheet_id).by_id(track)?;
        (alone && !t.locked && gap_at(t, a) == Some((a, b))).then_some((track, a, b))
    }

    pub(crate) fn paint_gap(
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
            *self.timeline.host_edit_mut() = None;
            self.timeline.host_edits_mut().clear();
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

    pub(crate) fn click_clip(
        &mut self,
        id: ClipId,
        mods: egui::Modifiers,
        p: &Project,
        sheet_id: &SheetId,
    ) {
        *self.timeline.host_gap_mut() = None;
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

    pub(crate) fn link_action(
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

    pub(crate) fn range_specs(&self) -> Vec<RangeSpec> {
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

    pub(crate) fn range_menu(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui) {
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

    pub(crate) fn clip_menu(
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
            *self.timeline.host_duration_dialog_mut() = Some(String::new());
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

    pub(crate) fn elastic_menu(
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
            .host_elastic_key()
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
                        *self.timeline.host_elastic_view_mut() = None;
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
                *self.timeline.host_clear_timing_mut() = Some(sounding.to_vec());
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

    pub(crate) fn render_cache_menu(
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

    pub(crate) fn cached_effects_menu(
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

    pub(crate) fn drag_tooltip(&self, ui: &egui::Ui, pv: &Preview) {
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
        *self.timeline.host_snap_flipped_mut() = false;
        *self.timeline.host_drag_mut() = Some(ActiveDrag::new(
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
        let Some(d) = self.timeline.host_drag() else {
            return;
        };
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

    pub(crate) fn timeline_keys(&mut self, sheet_id: &SheetId, fired: &Fired) {
        let Some(p) = self.project_shared() else {
            return;
        };
        if fired.pressed(Action::Snapping) && self.timeline.host_drag().is_none() {
            let snapping = !self.timeline.host_options().snapping;
            self.timeline.host_options_mut().snapping = snapping;
            crate::panels::timeline::save_options(self.timeline.host_options());
        }
        let cut = self.desk.page == Page::Cut;
        if fired.pressed(Action::LinkedSelection) && self.timeline.host_drag().is_none() && !cut {
            let linked = !self.timeline.host_options().linked_selection;
            self.timeline.host_options_mut().linked_selection = linked;
            crate::panels::timeline::save_options(self.timeline.host_options());
        }
        if fired.pressed(Action::LinkClips)
            && !cut
            && let Some((unlink, ids)) = self.link_action(&p, sheet_id, &self.snap.selection.clips)
        {
            let clips = OneOrMany::Many(ids.into_iter().map(ClipRef::Id).collect());
            let cmd = if unlink {
                EditCommand::ClipUnlink { clips }
            } else {
                EditCommand::ClipLink { clips }
            };
            self.send_request(Request::Edit(cmd));
        }
        if fired.pressed(Action::NearestCut) {
            let now = self.snap.timeline.position;
            let edit = self.desk.page == Page::Edit;
            if let Some((at, sel)) = nearest_edit_on(&p, sheet_id, now, edit) {
                self.timeline.set_edit(Some(sel));
                *self.timeline.host_transition_mut() = None;
                self.send_request(Request::Window(WindowCommand::PlayerSeek {
                    at: TimeSpec::Frames(at),
                    viewer: None,
                    fast: false,
                }));
            }
        }
        if fired.pressed(Action::CutSide) {
            self.timeline.cycle_edit_sides();
        }
        if fired.pressed(Action::SelectNothing) {
            self.timeline.set_edit(None);
        }
        let fast = self.fast_nudge();
        let nudge = [
            (Action::TrimLeft, -1),
            (Action::TrimRight, 1),
            (Action::TrimMultiLeft, -fast),
            (Action::TrimMultiRight, fast),
        ]
        .into_iter()
        .find_map(|(action, by)| fired.pressed(action).then_some(by))
        .unwrap_or(0);
        if nudge != 0 && self.timeline.lead_edit().is_some() {
            if self
                .timeline
                .host_dynamic()
                .as_ref()
                .is_some_and(Dynamic::running)
            {
                self.dynamic_stop(sheet_id);
            }
            let all = self.timeline.selected_edits();
            self.trim_edits(sheet_id, &all, nudge);
        } else if nudge != 0 && self.nudge_automation(sheet_id, nudge) {
        } else if nudge != 0 && matches!(self.desk.page, Page::Cut | Page::Edit) {
            self.nudge_clips(nudge);
        }
        if self.desk.page == Page::Edit {
            if fired.pressed(Action::ExtendEdit) {
                self.extend_edit(sheet_id);
            }
            for (action, edge, ripple) in [
                (Action::TrimStart, Edge::Head, None),
                (Action::TrimEnd, Edge::Tail, None),
                (Action::RippleStart, Edge::Head, Some(true)),
                (Action::RippleEnd, Edge::Tail, Some(true)),
            ] {
                if fired.pressed(action) {
                    self.trim_start_end(edge, ripple);
                }
            }
        }
        if fired.pressed(Action::ChangeDuration) {
            if !self.snap.selection.clips.is_empty() {
                *self.timeline.host_duration_dialog_mut() = Some(String::new());
            } else if self.selected_transition(sheet_id).is_some() {
                self.open_fade_dialog(sheet_id);
            }
        }
        if fired.pressed(Action::DynamicTrim) {
            self.toggle_dynamic(sheet_id);
        }
        if self.timeline.host_silence().is_none() {
            if fired.pressed(Action::PreviousKeyframe) {
                self.step_keys(sheet_id, -1);
            }
            if fired.pressed(Action::NextKeyframe) {
                self.step_keys(sheet_id, 1);
            }
        }
        self.track_shortcut_keys(fired, &p, sheet_id);
        self.silence_keys(fired);
    }

    fn track_shortcut_keys(&mut self, fired: &Fired, p: &Project, sheet_id: &SheetId) {
        if self.active_tab_empty() {
            return;
        }
        let page = self.desk.page;
        if page == Page::Edit {
            let video = Action::AUTO_SELECT_VIDEO
                .into_iter()
                .enumerate()
                .map(|(i, a)| (a, TrackKind::Video, Some(i + 1)))
                .chain(std::iter::once((
                    Action::AutoSelectAllVideo,
                    TrackKind::Video,
                    None,
                )));
            let audio = Action::AUTO_SELECT_AUDIO
                .into_iter()
                .enumerate()
                .map(|(i, a)| (a, TrackKind::Audio, Some(i + 1)))
                .chain(std::iter::once((
                    Action::AutoSelectAllAudio,
                    TrackKind::Audio,
                    None,
                )));
            for (action, kind, track) in video.chain(audio) {
                if fired.pressed(action) {
                    let (change, label) = track_toggle_plan(p, sheet_id, kind, track, true);
                    self.set_tracks(&change, |s, on| s.auto_select = Some(on), label);
                }
            }
        }
        if matches!(page, Page::Edit | Page::Cut | Page::Audio | Page::Color) {
            let video = Action::LOCK_VIDEO
                .into_iter()
                .enumerate()
                .map(|(i, a)| (a, TrackKind::Video, Some(i + 1)))
                .chain(std::iter::once((
                    Action::LockAllVideo,
                    TrackKind::Video,
                    None,
                )));
            let audio = Action::LOCK_AUDIO
                .into_iter()
                .enumerate()
                .map(|(i, a)| (a, TrackKind::Audio, Some(i + 1)))
                .chain(std::iter::once((
                    Action::LockAllAudio,
                    TrackKind::Audio,
                    None,
                )));
            for (action, kind, track) in video.chain(audio) {
                if fired.pressed(action) {
                    let (change, label) = track_toggle_plan(p, sheet_id, kind, track, false);
                    self.set_tracks(&change, |s, on| s.locked = Some(on), label);
                }
            }
        }
    }

    pub(crate) fn trim_start_end(&self, edge: Edge, ripple: Option<bool>) {
        let ripple = ripple.unwrap_or(self.edit_tool() == Some(EditTool::Trim));
        let at = self.snap.timeline.position;
        self.send_request(Request::Edit(EditCommand::EditTrimToPlayhead(
            EditTrimToPlayhead {
                ripple: Some(ripple),
                across: true,
                ..EditTrimToPlayhead::new(edge, TimeSpec::Frames(at))
            },
        )));
    }

    pub(crate) fn marquee_edits(
        &mut self,
        sheet_id: &SheetId,
        found: Vec<EditSel>,
        additive: bool,
    ) {
        if !additive {
            self.timeline.set_edit(None);
        }
        self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
            SelectionSet {
                clips: Some(OneOrMany::Many(Vec::new())),
                cues: Some(OneOrMany::Many(Vec::new())),
                ..SelectionSet::default()
            },
        )));
        let found = match self.shown_project() {
            Some(p) if self.linked_selection() => linked_edits(&p, sheet_id, found),
            _ => found,
        };
        for e in found {
            if !self.timeline.selected_edits().iter().any(|x| x.same(&e)) {
                self.timeline.toggle_edit(e);
            }
        }
        *self.timeline.host_transition_mut() = None;
    }

    pub(crate) fn extend_edit(&mut self, sheet_id: &SheetId) {
        let Some(p) = self.shown_project() else {
            return;
        };
        let at = self.snap.timeline.position;
        let all = self.timeline.selected_edits();
        let Some(&lead) = all.last() else {
            if let &[id] = &self.snap.selection.clips[..]
                && let Some(c) = p.clip(sheet_id, id)
                && c.start < at
                && at < c.end()
            {
                self.send_request(Request::Edit(EditCommand::EditSlip {
                    clip: ClipRef::Id(id),
                    by: TimeSpec::Frames(at - c.start),
                    alone: false,
                }));
            }
            return;
        };
        let ripple = self.trim_ripple();
        let alone = !self.linked_selection();
        let Ok(plan) = edits::Plan::new(&p, sheet_id, &all, lead, alone) else {
            return;
        };
        let trims: Vec<edits::Trim> = (plan.each(1).into_iter())
            .map(|(e, c, _)| (e, c, at - e.at))
            .collect();
        let Some(r) = self.extend_request(&p, sheet_id, &trims, ripple) else {
            return;
        };
        let linked = self.linked_request(r);
        let tried = bridge::ask().outcome(&p, &linked).ok();
        self.send_request(linked);
        let Some(q) = tried else {
            return;
        };
        let moved = edits::moved(&trims, &q, sheet_id);
        self.trim_sent(q);
        let place = |x: &EditSel| {
            moved
                .iter()
                .find(|(old, _)| old.same(x))
                .map_or(*x, |(_, new)| *new)
        };
        let tv = &mut self.timeline;
        *tv.host_edit_mut() = tv.host_edit().map(|x| place(&x));
        *tv.host_edits_mut() = tv.host_edits().iter().map(place).collect();
    }

    pub(crate) fn extend_request(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        trims: &[edits::Trim],
        ripple: edits::Ripple,
    ) -> Option<Request> {
        let mut frames: Vec<i64> = trims.iter().map(|(e, ..)| e.at).collect();
        frames.sort_unstable();
        frames.dedup();
        if ripple != edits::Ripple::Across || frames.len() < 2 || trims.iter().any(|t| t.1.rolls())
        {
            return edits::request(trims, ripple);
        }
        let order = |e: &EditSel| {
            let t = p.tracks(sheet_id).by_id(e.track);
            (
                t.is_some_and(|t| t.kind == TrackKind::Audio),
                !t.is_some_and(|t| t.auto_select),
                t.map_or(usize::MAX, |t| t.number()),
            )
        };
        let lead = trims.iter().min_by_key(|(e, ..)| order(e))?.0.at;
        let moving = trims.iter().filter(|(.., by)| *by != 0).cloned();
        let (group, rest): (Vec<edits::Trim>, Vec<edits::Trim>) =
            moving.partition(|(e, ..)| e.at == lead);
        let to = self.snap.timeline.position;
        let commands: Vec<Request> = edits::request(&group, ripple)
            .into_iter()
            .chain(rest.iter().map(|(_, c, _)| {
                let edge = if matches!(c, edits::Cut::Head(_)) {
                    Edge::Head
                } else {
                    Edge::Tail
                };
                Request::Edit(EditCommand::EditTrim(EditTrim {
                    to: Some(TimeSpec::Frames(to)),
                    ripple: Some(false),
                    ..EditTrim::new(ClipRef::Id(c.clip()), edge)
                }))
            }))
            .collect();
        Some(Request::Project(ProjectCommand::Apply {
            commands,
            label: Some("Extend Edit".to_owned()),
        }))
    }

    pub(crate) fn nudge_clips(&self, by: i64) {
        let clips = &self.snap.selection.clips;
        if clips.is_empty() {
            return;
        }
        let attached = self.desk.page == Page::Cut;
        self.send_request(Request::Edit(EditCommand::EditNudge {
            clips: OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect()),
            by: TimeSpec::Frames(by),
            attached,
            alone: false,
        }));
    }

    pub(crate) fn nudge_edit(&mut self, sheet_id: &SheetId, side: Side, by: i64) {
        if let Some(e) = self.timeline.host_edit() {
            self.trim_edits(sheet_id, &[EditSel { side, ..*e }], by);
        }
    }

    pub(crate) fn nudge_edits(&mut self, sheet_id: &SheetId, by: i64) {
        let all = self.timeline.selected_edits();
        self.trim_edits(sheet_id, &all, by);
    }

    pub(crate) fn trim_edits(&mut self, sheet_id: &SheetId, all: &[EditSel], by: i64) {
        let (Some(&lead), Some(p)) = (all.last(), self.shown_project()) else {
            return;
        };
        let ripple = self.trim_ripple();
        let alone = !self.linked_selection();
        let Ok(plan) = edits::Plan::new(&p, sheet_id, all, lead, alone) else {
            return;
        };
        let trims = plan.each(by);
        let Some(r) = edits::request(&trims, ripple) else {
            return;
        };
        let tried = edits::applied(&p, &trims, alone, ripple);
        self.send_request(r);
        let Ok(q) = tried else {
            return;
        };
        let moved = edits::moved(&trims, &q, sheet_id);
        self.trim_sent(q);
        let place = |x: &EditSel| {
            moved
                .iter()
                .find(|(old, _)| old.same(x))
                .map_or(*x, |(_, new)| *new)
        };
        let tv = &mut self.timeline;
        let carried = tv
            .host_edit()
            .filter(|m| *tv.host_transition() == Some((m.track, m.at)));
        *tv.host_edit_mut() = tv.host_edit().map(|x| place(&x));
        *tv.host_edits_mut() = tv.host_edits().iter().map(place).collect();
        if let (Some(_), Some(m)) = (carried, *tv.host_edit()) {
            *tv.host_transition_mut() = Some((m.track, m.at));
        }
    }

    pub(crate) fn marker_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.host_marker_dialog_mut().take() else {
            return;
        };
        let mut open = true;
        let mut done = false;
        let field = marker_field();
        let width = crate::controls::dialog::form_width(field + RING);
        crate::controls::dialog::window_of(ctx, "Marker", &mut open, width, |ui| {
            crate::controls::dialog::form(ui, "marker-form", |ui| {
                crate::controls::dialog::row(ui, "Name", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(field));
                });
                crate::controls::dialog::tall_row(ui, "Notes", |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut d.note)
                            .desired_rows(3)
                            .desired_width(field),
                    );
                });
                crate::controls::dialog::row(ui, "Keywords", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.keywords).desired_width(field));
                });
                crate::controls::dialog::tall_row(ui, "Color", |ui| {
                    marker_colors(ui, &mut d.color)
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                if crate::controls::dialog::main_button(ui, "Done", true) {
                    let keywords: Vec<String> = d
                        .keywords
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    self.send_request(Request::Timeline(TimelineCommand::MarkersSet(MarkersSet {
                        name: Some(d.name.clone()),
                        note: Some(d.note.clone()),
                        keywords: Some(keywords),
                        color: Some(d.color.clone()),
                        ..MarkersSet::new(d.id)
                    })));
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
                if ui.button("Remove Marker").clicked() {
                    self.send_request(Request::Timeline(TimelineCommand::MarkersRemove {
                        marker: d.id,
                    }));
                    done = true;
                }
            });
        });
        if open && !done {
            *self.timeline.host_marker_dialog_mut() = Some(d);
        }
    }

    pub(crate) fn duration_window(&mut self, ctx: &egui::Context) {
        let Some(mut text) = self.timeline.host_duration_dialog_mut().take() else {
            return;
        };
        let clips = self.snap.selection.clips.clone();
        let mut open = !clips.is_empty();
        let mut done = false;
        let mut extend = self.timeline.host_options().extend_beyond;
        let tool = self.edit_tool();
        crate::controls::dialog::window(ctx, "Change Clip Duration", &mut open, |ui| {
            let set = |duration: TimeSpec, extend: bool| {
                let mut cmd = EditChangeDuration {
                    extend,
                    ..EditChangeDuration::new(
                        OneOrMany::Many(clips.iter().copied().map(ClipRef::Id).collect()),
                        duration,
                    )
                };
                if let Some(tool) = tool {
                    let ripple = tool == EditTool::Trim;
                    cmd.ripple = Some(ripple);
                    cmd.across = ripple;
                }
                self.send_request(Request::Edit(EditCommand::EditChangeDuration(cmd)));
            };
            let typed = crate::controls::timecode::timecode_input(
                &text,
                "",
                self.dropped(),
                self.frame_digits(),
            )
            .and_then(|s| TimeSpec::parse(&s).ok());
            let mut enter = false;
            crate::controls::dialog::form(ui, "duration-form", |ui| {
                crate::controls::dialog::row(ui, "Clips", |ui| ui.label(clips.len().to_string()));
                crate::controls::dialog::row(ui, "Duration", |ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .hint_text("90f, 3s or a timecode")
                            .desired_width(200.0),
                    );
                    r.request_focus();
                    enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });
                crate::controls::dialog::row(ui, "Or", |ui| {
                    for s in [1, 5, 15] {
                        if ui.button(format!("{s} s")).clicked() {
                            set(TimeSpec::Seconds(f64::from(s)), extend);
                            done = true;
                        }
                    }
                    if ui.button("To the End").clicked() {
                        set(TimeSpec::Keyword(Keyword::End), extend);
                        done = true;
                    }
                });
                crate::controls::dialog::row(ui, "", |ui| {
                    ui.checkbox(&mut extend, "Extend Beyond Clip Length");
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                let invalid = typed.is_none() && !text.trim().is_empty();
                let change = crate::controls::dialog::main_button(ui, "Change", typed.is_some());
                if (change || enter)
                    && let Some(spec) = typed
                {
                    set(spec, extend);
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
                if invalid {
                    crate::controls::dialog::why(ui, "not a duration");
                }
            });
        });
        if extend != self.timeline.host_options().extend_beyond {
            self.timeline.host_options_mut().extend_beyond = extend;
            crate::panels::timeline::save_options(self.timeline.host_options());
        }
        if open && !done {
            *self.timeline.host_duration_dialog_mut() = Some(text);
        }
    }

    pub(crate) fn open_speed_dialog(&mut self, sheet_id: &SheetId) {
        let Some(p) = self.project() else {
            return;
        };
        let speed = lookup::speed::changes(p, sheet_id, &self.snap.selection.clips)
            .first()
            .and_then(|&id| p.clip(sheet_id, id))
            .map_or(1.0, |c| c.speed_at(c.start));
        let retime = self
            .pictured(sheet_id, &self.snap.selection.clips)
            .first()
            .and_then(|&id| p.clip(sheet_id, id))
            .map_or(ClipRetime::Project, |c| c.retime);
        let ripple = match self.desk.page {
            Page::Edit => *self.timeline.host_speed_ripple(),
            _ => p.settings.ripple_on,
        };
        *self.timeline.host_speed_dialog_mut() = Some(SpeedDialog {
            retime,
            ..SpeedDialog::of(speed, ripple)
        });
    }

    pub(crate) fn section_list(&mut self, sheet_id: &SheetId, ui: &egui::Ui) {
        let Some(s) = self.timeline.host_section_list().clone() else {
            return;
        };
        let mut open = true;
        let mut chosen = None;
        egui::Popup::new(
            egui::Id::unique("section-speeds"),
            ui.ctx().clone(),
            s.anchor,
            ui.layer_id(),
        )
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .open_bool(&mut open)
        .show(|ui| {
            for percent in [20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 100.0] {
                if ui.button(format!("{percent}%")).clicked() {
                    chosen = Some(Some(percent));
                }
            }
            ui.separator();
            if ui.button("Set…").clicked() {
                chosen = Some(None);
            }
        });
        match chosen {
            Some(Some(percent)) => self.set_section(sheet_id, &s, percent),
            Some(None) => *self.timeline.host_section_dialog_mut() = Some(s),
            None => {}
        }
        if !open || chosen.is_some() {
            *self.timeline.host_section_list_mut() = None;
        }
    }

    pub(crate) fn set_section(&mut self, sheet_id: &SheetId, s: &SectionSpeed, percent: f64) {
        let mut params = vidcut_commands::SpeedSet {
            at: Some(vidcut_project::time::TimeSpec::Frames(s.at)),
            ..vidcut_commands::SpeedSet::new(
                vidcut_commands::OneOrMany::One(vidcut_commands::ClipRef::Id(s.clip)),
                percent / 100.0,
            )
        };
        self.retime_fit(&mut params);
        self.send_asking_request(
            sheet_id,
            vidcut_commands::Request::Edit(vidcut_commands::EditCommand::SpeedSet(params)),
        );
    }

    pub(crate) fn retime_fit(&self, params: &mut vidcut_commands::SpeedSet) {
        match self.edit_tool() {
            Some(EditTool::Trim) => {
                params.ripple = Some(true);
                params.across = true;
            }
            Some(_) => params.overwrite = true,
            None => {}
        }
    }

    pub(crate) fn section_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut s) = self.timeline.host_section_dialog_mut().take() else {
            return;
        };
        let asking = self.desk.asked;
        let mut open = true;
        let mut done = false;
        crate::controls::dialog::window(ctx, "Set Speed Change", &mut open, |ui| {
            crate::controls::dialog::form(ui, "section-speed-form", |ui| {
                crate::controls::dialog::row(ui, "Speed", |ui| {
                    ui.add(
                        Number::new(&mut s.percent)
                            .range(SpeedDialog::PERCENT)
                            .speed(1.0)
                            .suffix(" %"),
                    )
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                let set = crate::controls::dialog::main_button(ui, "Set", true)
                    || (!asking && ui.input(|i| i.key_pressed(Key::Enter)));
                if set {
                    self.set_section(sheet_id, &s, s.percent);
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
        if open && !done {
            *self.timeline.host_section_dialog_mut() = Some(s);
        }
    }

    pub(crate) fn pictured(&self, sheet_id: &SheetId, clips: &[ClipId]) -> Vec<ClipId> {
        let Some(p) = self.project() else {
            return Vec::new();
        };
        clips
            .iter()
            .copied()
            .filter(|&id| {
                p.clip(sheet_id, id)
                    .is_some_and(|c| c.video && c.media().is_some())
            })
            .collect()
    }

    pub(crate) fn speed_window(&mut self, sheet_id: &SheetId, ctx: &egui::Context) {
        let Some(mut d) = self.timeline.host_speed_dialog_mut().take() else {
            return;
        };
        let asking = self.desk.asked;
        let clips = self.snap.selection.clips.clone();
        let pictured = self.pictured(sheet_id, &clips);
        let mut open = !clips.is_empty();
        let mut done = false;
        crate::controls::dialog::window(ctx, "Change Clip Speed", &mut open, |ui| {
            crate::controls::dialog::form(ui, "speed-form", |ui| {
                crate::controls::dialog::row(ui, "Clips", |ui| ui.label(clips.len().to_string()));
                crate::controls::dialog::row(ui, "Speed", |ui| {
                    ui.add_enabled(
                        !d.freeze,
                        Number::new(&mut d.percent)
                            .range(SpeedDialog::PERCENT)
                            .speed(1.0)
                            .suffix(" %"),
                    );
                    ui.add_enabled(!d.freeze, egui::Checkbox::new(&mut d.reverse, "Reverse"));
                    if d.freeze {
                        crate::controls::dialog::why(ui, "a freeze frame holds one picture");
                    }
                });
                crate::controls::dialog::row(ui, "Freeze Frame", |ui| {
                    ui.checkbox(&mut d.freeze, "")
                });
                if !pictured.is_empty() {
                    let project = self.project().and_then(|p| {
                        let c = p.clip(sheet_id, pictured[0])?;
                        let m = p.clip_media(&c)?;
                        let chosen = ClipRetime::Project;
                        Some(vidcut_project::pace::retime_at(
                            chosen,
                            d.speed(),
                            m,
                            &p.settings,
                        ))
                    });
                    let project = project.unwrap_or(vidcut_project::model::Retime::Nearest);
                    let text = |r| crate::controls::upscale::clip_text(r, project);
                    crate::controls::dialog::row(ui, "Retime Process", |ui| {
                        ui.add_enabled_ui(!d.freeze, |ui| {
                            crate::controls::dialog::pick(
                                ui,
                                "speed-retime",
                                &mut d.retime,
                                crate::controls::upscale::PROCESSES,
                                text,
                            );
                        });
                    });
                }
                crate::controls::dialog::row(ui, "Keyframes", |ui| {
                    ui.add_enabled_ui(!d.freeze, |ui| {
                        crate::controls::dialog::switch(ui, |ui| {
                            ui.selectable_value(&mut d.stretch, false, "Maintain Timing");
                            ui.selectable_value(&mut d.stretch, true, "Stretch to Fit");
                        });
                    });
                });
                crate::controls::dialog::row(ui, "Ripple Timeline", |ui| {
                    ui.checkbox(&mut d.ripple, "")
                });
            });
            crate::controls::dialog::footer(ui, |ui| {
                let change = crate::controls::dialog::main_button(ui, "Change", true)
                    || (!asking && ui.input(|i| i.key_pressed(Key::Enter)));
                if change {
                    if self.desk.page == Page::Edit {
                        *self.timeline.host_speed_ripple_mut() = d.ripple;
                    }
                    let retimed: Vec<ClipId> = self.project().map_or(Vec::new(), |p| {
                        pictured
                            .iter()
                            .copied()
                            .filter(|&id| {
                                p.clip(sheet_id, id).is_some_and(|c| c.retime != d.retime)
                            })
                            .collect()
                    });
                    let across = self.desk.page == Page::Edit;
                    let change = d.params(&clips, across);
                    if d.freeze || retimed.is_empty() {
                        self.send_asking_request(
                            sheet_id,
                            vidcut_commands::Request::Edit(
                                vidcut_commands::EditCommand::EditChangeSpeed(change),
                            ),
                        );
                    } else {
                        let set = vidcut_commands::ClipSet {
                            retime: Some(d.retime),
                            ..vidcut_commands::ClipSet::new(vidcut_commands::OneOrMany::Many(
                                retimed
                                    .into_iter()
                                    .map(vidcut_commands::ClipRef::Id)
                                    .collect(),
                            ))
                        };
                        let commands = vec![
                            vidcut_commands::Request::Edit(
                                vidcut_commands::EditCommand::EditChangeSpeed(change),
                            ),
                            vidcut_commands::Request::Edit(vidcut_commands::EditCommand::ClipSet(
                                set,
                            )),
                        ];
                        self.send_asking_request(
                            sheet_id,
                            vidcut_commands::Request::Project(
                                vidcut_commands::ProjectCommand::Apply {
                                    commands,
                                    label: None,
                                },
                            ),
                        );
                    }
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    done = true;
                }
            });
        });
        if open && !done {
            *self.timeline.host_speed_dialog_mut() = Some(d);
        }
    }

    pub(crate) fn open_trim_editor(&mut self, at: i64, track: TrackId) {
        self.timeline.set_edit(Some(EditSel {
            at,
            side: Side::Both,
            track,
        }));
        *self.timeline.host_trim_open_mut() = true;
        *self.timeline.host_transition_mut() = None;
        self.show_timeline();
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_edit_selection(
        &self,
        (sheet_id, drawn_sheet): (&SheetId, &SheetId),
        ctx: &egui::Context,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        (p, drawn): (&Project, &Project),
        reach: f32,
    ) {
        profiling::function_scope!();
        let edits = self.timeline.selected_edits();
        if edits.is_empty() {
            return;
        }
        let stopped = self.dynamic_stopped(sheet_id).is_some();
        let glow = paint::pulse(ctx.input(|i| i.time));
        for e in edits {
            let at = edits::Cut::of(p, drawn_sheet, &e)
                .and_then(|c| c.at(drawn, drawn_sheet))
                .unwrap_or(e.at);
            self.paint_edit(
                painter,
                rows,
                scale,
                drawn,
                drawn_sheet,
                (e, at),
                (stopped, glow, reach),
            );
        }
        repaint_in(ctx, paint::PULSE_STEP);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_edit(
        &self,
        painter: &egui::Painter,
        rows: &Rows,
        scale: &Scale,
        p: &Project,
        sheet_id: &SheetId,
        (e, at): (EditSel, i64),
        (stopped, glow, reach): (bool, f32, f32),
    ) {
        let Some(row) = rows.get_track(e.track) else {
            return;
        };
        let x = scale.xf(at);
        let y = if e.side == Side::Audio {
            egui::Rangef::new(row.rect.audio_top, row.rect.rect.bottom())
        } else {
            row.rect.rect.y_range()
        };
        let (out_ok, in_ok) = match (e.side, p.tracks(sheet_id).by_id(e.track)) {
            (Side::Audio, _) | (_, None) => (true, true),
            (_, Some(t)) => lookup::filmstrip::extends(p, t, at),
        };
        let tint = |ok: bool| match stopped || !ok {
            true => Color32::from_rgb(240, 70, 70),
            false => Color32::from_rgb(60, 230, 60),
        };
        let span = |a: f32, b: f32| a.min(b)..=a.max(b);
        let shade = |side: f32, color: Color32| {
            let steps = reach.round().max(1.0) as usize;
            for i in 0..steps {
                let fade = 1.0 - i as f32 / steps as f32;
                let a = x + side * (2.0 + i as f32);
                painter.rect_filled(
                    Rect::from_x_y_ranges(span(a, a + side), y),
                    0.0,
                    color.gamma_multiply(EDGE_GLOW * glow * fade),
                );
            }
        };
        let k = (reach / 12.0).clamp(0.5, 1.0);
        let (bar, serif, thick) = (3.0 * k, 9.5 * k, 3.0 * k);
        let bracket = |side: f32| {
            let near = x + side * 0.5;
            let inner = |len: f32| span(near, near + side * len);
            let outer = |len: f32| span(near - side, near + side * (len + 1.0));
            let top = |grow: f32| y.min..=y.min + thick + grow;
            let bottom = |grow: f32| y.max - thick - grow..=y.max;
            [
                (
                    Rect::from_x_y_ranges(inner(bar), y),
                    Rect::from_x_y_ranges(outer(bar), y),
                ),
                (
                    Rect::from_x_y_ranges(inner(serif), top(0.0)),
                    Rect::from_x_y_ranges(outer(serif), top(1.0)),
                ),
                (
                    Rect::from_x_y_ranges(inner(serif), bottom(0.0)),
                    Rect::from_x_y_ranges(outer(serif), bottom(1.0)),
                ),
            ]
        };
        let (out_side, in_side) = match e.side {
            Side::Out => (true, false),
            Side::In => (false, true),
            Side::Both | Side::Audio => (true, true),
        };
        let sides: Vec<(f32, Color32)> = [(out_side, -1.0, out_ok), (in_side, 1.0, in_ok)]
            .into_iter()
            .filter(|(on, ..)| *on)
            .map(|(_, side, ok)| (side, tint(ok)))
            .collect();
        for &(side, color) in &sides {
            shade(side, color);
        }
        for &(side, _) in &sides {
            for (_, outline) in bracket(side) {
                painter.rect_filled(outline, 0.0, Color32::from_black_alpha(150));
            }
        }
        for &(side, color) in &sides {
            for (fill, _) in bracket(side) {
                painter.rect_filled(fill, 0.0, color);
            }
        }
    }

    pub(crate) fn select_transition(&mut self, track: TrackId, at: i64) {
        self.open_trim_editor(at, track);
        *self.timeline.host_transition_mut() = Some((track, at));
        if !self.snap.selection.clips.is_empty() {
            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::Many(Vec::new())),
                    ..SelectionSet::default()
                },
            )));
        }
    }

    pub(crate) fn trim_transition(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        e: EditSel,
    ) -> Option<vidcut_project::model::Transition> {
        geometry::track_transition(p, p.tracks(sheet_id).by_id(e.track)?, e.at).cloned()
    }

    pub(crate) fn drawn_playhead(&self) -> i64 {
        let position = self.snap.timeline.position;
        self.timeline
            .host_landing()
            .and_then(|(at, since, from)| landing(at, since.elapsed(), from, position))
            .unwrap_or(position)
    }

    pub(crate) fn glided_playhead(&self, at: i64) -> f64 {
        let s = &self.snap.timeline;
        match s.glide {
            Some(g) if s.playing && at == s.position => {
                let ahead = g.fraction + g.at.elapsed().as_secs_f64() * g.rate;
                at as f64 + ahead.clamp(0.0, 1.0)
            }
            _ => at as f64,
        }
    }

    pub(crate) fn glide_repaint(&self, ctx: &egui::Context, ppf: f64) {
        let s = &self.snap.timeline;
        let Some(g) = s.glide.filter(|_| s.playing) else {
            return;
        };
        let shown = ctx.input(|i| {
            let v = i.viewport();
            v.minimized != Some(true) && v.occluded != Some(true)
        });
        let pixels_per_second = ppf * g.rate.abs() * f64::from(ctx.pixels_per_point());
        if shown && pixels_per_second > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(1.0 / pixels_per_second));
        }
    }

    pub(crate) fn landed_playhead(&mut self) -> i64 {
        let drawn = self.drawn_playhead();
        if drawn == self.snap.timeline.position {
            *self.timeline.host_landing_mut() = None;
        }
        drawn
    }

    pub(crate) fn trim_editor_edit(&self) -> Option<EditSel> {
        let e = self.timeline.host_edit().filter(|e| {
            e.side != Side::Audio
                && self
                    .project()
                    .and_then(|p| p.tracks(&self.shown_sheet()).by_id(e.track))
                    .is_some_and(|t| t.kind == TrackKind::Video)
        })?;
        let running = self
            .timeline
            .host_dynamic()
            .as_ref()
            .is_some_and(Dynamic::running);
        let stopped = !self.snap.timeline.playing && !running;
        let shown = self.desk.page != Page::Edit || *self.timeline.host_trim_open();
        (stopped && shown && self.snap.viewer == ViewerMode::Timeline).then_some(e)
    }

    pub(crate) fn trim_editor_request(&mut self, sheet_id: &SheetId, r: crate::bridge::TrimEditor) {
        let crate::bridge::TrimEditor::Open {
            at,
            track,
            by,
            side,
            transition,
        } = r
        else {
            self.timeline.set_edit(None);
            return;
        };
        let Some(p) = self.shown_project() else {
            return;
        };
        let nearest = |at: i64| {
            p.tracks(sheet_id).by_id(track).and_then(|tr| {
                tr.clips
                    .iter()
                    .flat_map(|c| {
                        transition
                            .then_some(c.start)
                            .into_iter()
                            .chain(Some(c.end()))
                    })
                    .min_by_key(|&e| ((e - at).abs(), e))
            })
        };
        let shown = self
            .timeline
            .host_edit()
            .filter(|e| e.side != Side::Audio && e.track == track);
        let edit = match (at, shown) {
            (Some(at), _) => nearest(at),
            (None, Some(e)) => Some(e.at),
            (None, None) => nearest(self.snap.timeline.position),
        };
        let Some(edit) = edit else { return };
        if shown.map(|e| e.at) == Some(edit) {
            *self.timeline.host_trim_open_mut() = true;
            self.show_timeline();
        } else {
            self.open_trim_editor(edit, track);
        }
        *self.timeline.host_transition_mut() = transition.then_some((track, edit));
        if let Some(by) = by {
            self.timeline.set_edit(Some(EditSel {
                at: edit,
                side: Side::Both,
                track,
            }));
            if self.set_edit_side(side.into()).is_ok() {
                self.nudge_edit(sheet_id, side.into(), by);
            }
        }
    }

    pub(crate) fn select_edit(
        &mut self,
        near: i64,
        track: TrackId,
        side: Side,
        add: bool,
    ) -> Result<(), String> {
        let p = self.shown_project().ok_or("No project is open")?;
        let sheet = p.open_sheet();
        let tr = p
            .tracks(&sheet)
            .by_id(track)
            .ok_or_else(|| "Track is no longer on the timeline".to_string())?;
        let place = tr.place();
        let at = match side {
            Side::Audio => closest_cut(audio_points(&p, &sheet, tr), near),
            _ => nearest_edit(tr, near, side),
        };
        let at = at.ok_or_else(|| match side {
            Side::Audio => format!("{place} has no clip with sound"),
            _ => format!("{place} has no clips"),
        })?;
        let e = EditSel { at, side, track };
        if add {
            self.timeline.toggle_edit(e);
        } else {
            self.timeline.set_edit(Some(e));
        }
        *self.timeline.host_transition_mut() = None;
        Ok(())
    }

    pub(crate) fn set_edit_side(&mut self, side: Side) -> Result<(), String> {
        if self.timeline.lead_edit().is_none() {
            return Err("No edit is selected".into());
        }
        let p = self.shown_project().ok_or("No project is open")?;
        let sheet = p.open_sheet();
        let sided = |e: &EditSel| -> Result<EditSel, String> {
            let t = p
                .tracks(&sheet)
                .by_id(e.track)
                .ok_or_else(|| "Selected edit track is no longer on the timeline".to_string())?;
            let at = match (e.side, side) {
                (Side::Audio, Side::Audio) => e.at,
                (Side::Audio, _) => audio_points(&p, &sheet, t)
                    .into_iter()
                    .find(|&(_, at)| at == e.at)
                    .map_or(e.at, |(cut, _)| cut),
                (_, Side::Audio) => audio_points(&p, &sheet, t)
                    .into_iter()
                    .find(|&(cut, _)| cut == e.at)
                    .map(|(_, at)| at)
                    .ok_or("No audio edit here: no clip has sound")?,
                _ => e.at,
            };
            Ok(EditSel { at, side, ..*e })
        };
        let edit = self.timeline.host_edit().as_ref().map(sided).transpose()?;
        let edits = self
            .timeline
            .host_edits()
            .iter()
            .map(sided)
            .collect::<Result<_, _>>()?;
        *self.timeline.host_edit_mut() = edit;
        *self.timeline.host_edits_mut() = edits;
        Ok(())
    }

    pub(crate) fn set_timeline_options(
        &mut self,
        sheet_id: &SheetId,
        set: &vidcut_commands::TimelineOptions,
        track_heights: &BTreeMap<TrackId, f32>,
    ) -> Result<(), String> {
        if set.zoom.is_some_and(|z| !ZOOM.contains(&z)) {
            return Err("The zoom goes from 0.01 to 40 pixels a frame".into());
        }
        if set.boring_secs.is_some_and(|s| !BORING_SECS.contains(&s)) {
            return Err("Boring Clips goes from 1 to 300 seconds".into());
        }
        if set.jump_frames.is_some_and(|f| !JUMP_FRAMES.contains(&f)) {
            return Err("Jump Cuts goes from 1 to 120 frames".into());
        }
        self.check_view(sheet_id, set, track_heights)?;
        let mut colors = (set.flag_color.iter()).chain(set.hidden_flags.iter().flatten());
        if let Some(c) = colors.find(|c| !lookup::MARKER_COLORS.contains(&c.as_str())) {
            return Err(format!(
                "unknown flag color {c:?}; use one of {}",
                lookup::MARKER_COLORS.join(", ")
            ));
        }
        let o = self.timeline.host_options_mut();
        let before = o.clone();
        o.ppf = set.zoom.unwrap_or(o.ppf);
        o.fixed_playhead = set.fixed_playhead.unwrap_or(o.fixed_playhead);
        o.snapping = set.snap.unwrap_or(o.snapping);
        o.trim_to_audio = set.trim_to_audio.unwrap_or(o.trim_to_audio);
        o.linked_selection = set.linked_selection.unwrap_or(o.linked_selection);
        o.safe_edit = set.safe_edit.unwrap_or(o.safe_edit);
        o.names = set.names.unwrap_or(o.names);
        o.durations = set.durations.unwrap_or(o.durations);
        o.status = set.status.unwrap_or(o.status);
        o.speed_keyframes = set.speed_keyframes.unwrap_or(o.speed_keyframes);
        o.clip_view = set.clip_view.unwrap_or(o.clip_view);
        o.waveforms = set.waveforms.unwrap_or(o.waveforms);
        o.boring = set.boring.unwrap_or(o.boring);
        o.boring_secs = set.boring_secs.unwrap_or(o.boring_secs);
        o.jump_frames = set.jump_frames.unwrap_or(o.jump_frames);
        o.minimize_subtitles = set.minimize_subtitles.unwrap_or(o.minimize_subtitles);
        o.exclusive_solo = set.exclusive_solo.unwrap_or(o.exclusive_solo);
        o.multiview = set.multiview.unwrap_or(o.multiview);
        o.layers = set.layers.unwrap_or(o.layers);
        o.layered = set.layered.unwrap_or(o.layered);
        o.preview_marks = set.preview_marks.unwrap_or(o.preview_marks);
        if let Some(follow) = set.selection_follows_playhead {
            if follow != o.selection_follows_playhead {
                *self.timeline.host_follow_key_mut() = None;
            }
            self.timeline.host_options_mut().selection_follows_playhead = follow;
        }
        let o = self.timeline.host_options_mut();
        if let Some(c) = &set.flag_color {
            o.flag_color.clone_from(c);
        }
        if let Some(hidden) = &set.hidden_flags {
            o.hidden_flags = (lookup::MARKER_COLORS.iter())
                .filter(|c| hidden.iter().any(|h| h == *c))
                .map(|c| c.to_string())
                .collect();
        }
        if *o != before {
            crate::panels::timeline::save_options(o);
        }
        self.set_view_options(sheet_id, set, track_heights);
        Ok(())
    }

    pub(crate) fn timeline_state(&self, sheet_id: &SheetId) -> crate::bridge::TimelineState {
        let o = self.timeline.host_options();
        let track_heights = match (self.shown_heights(), self.project()) {
            (Some(h), Some(p)) => h
                .tracks()
                .iter()
                .filter_map(|(&k, &v)| Some((p.tracks(sheet_id).place_of(k)?, v)))
                .collect(),
            _ => BTreeMap::new(),
        };
        crate::bridge::TimelineState {
            zoom: o.ppf,
            fixed_playhead: o.fixed_playhead,
            snap: o.snapping,
            trim_to_audio: o.trim_to_audio,
            linked_selection: o.linked_selection,
            safe_edit: o.safe_edit,
            names: o.names,
            durations: o.durations,
            status: o.status,
            speed_keyframes: o.speed_keyframes,
            clip_view: o.clip_view,
            waveforms: o.waveforms,
            subtitle_tracks: o.subtitle_tracks,
            stacked_timelines: o.stacked_timelines,
            video_height: self.kind_row(TrackKind::Video),
            audio_height: self.kind_row(TrackKind::Audio),
            track_heights,
            fixed_at: o.fixed_at,
            non_rectified: o.non_rectified,
            full_waveforms: o.full_waveforms,
            waveform_borders: o.waveform_borders,
            waveform_style: o.waveform_style,
            waveform_zoom: o.waveform_zoom,
            boring: o.boring,
            boring_secs: o.boring_secs,
            jump_frames: o.jump_frames,
            minimize_subtitles: o.minimize_subtitles,
            exclusive_solo: o.exclusive_solo,
            multiview: o.multiview,
            layers: o.layers,
            layered: o.layered,
            preview_marks: o.preview_marks,
            selection_follows_playhead: o.selection_follows_playhead,
            flag_color: o.flag_color.clone(),
            hidden_flags: o.hidden_flags.clone(),
            scrollbar_mode: o.scrollbar_mode,
            offline_compare: self.viewer.offline_compare(),
        }
    }
}
