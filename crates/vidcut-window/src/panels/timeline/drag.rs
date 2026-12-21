use super::geometry::{Hit, Rows, Scale, Snap, hit_rows};
use super::gesture::{Ctx, Drag, Gesture, HELD_FRAME, LeastStart, Preview, swipe};
use crate::bridge;
use crate::bridge::PlayerId;
use crate::controls::new_compound::NewCompound;
use crate::controls::subclip::NewSubclip;
use crate::frame::shortcuts::Fired;
use crate::frame::workspace::Workspace;
use eframe::egui;
use eframe::egui::{Key, Pos2, Rect, vec2};
use std::sync::Arc;
use std::time::{Duration, Instant};
use vidcut_commands::{
    ClipRef, ClipSet, EditCommand, EditTool, HolderRef, KeyPicks, KeyframesAdd, KeyframesPick,
    KeyframesSet, MediaCommand, OneOrMany, Page, PictureCommand, Request, SelectionSet, TakeAdd,
    TimelineCommand, TimelineRef, ViewerLoad, WindowCommand,
};
use vidcut_project::model::SheetId;
use vidcut_project::model::{
    ClipId, Ease, KeyParam, PictureTransition, PoolItemId, Project, Timed, TrackKind, TrackSlot,
    USUAL_X_LEVEL, USUAL_X_POINT,
};
use vidcut_project::sound_sets::SoundFadeSet;
use vidcut_project::time::TimeSpec;
use vidcut_settings::shortcuts::Action;

use super::edit_points::{
    WHEEL_ZOOM_POINTS, ZOOM, audio_edge, blade_at, gap_grab, hit_edit, repaint_in,
};
use super::widgets::{mark_grab, on_badge};
use super::{ActiveDrag, Layout, SectionSpeed, drag_moved_with, edits, geometry, track_of_clip};
use vidcut_project::lookup;
use vidcut_project::model::Edge;

impl Workspace {
    pub(super) fn ctx_for<'a>(
        &'a self,
        p: &'a Project,
        upper: bool,
        layout: &'a Layout,
        snap: Option<&'a Snap>,
    ) -> Ctx<'a> {
        Ctx {
            project: p,
            scale: if upper {
                layout.upper_scale
            } else {
                layout.lower_scale
            },
            rows: if upper { &layout.upper } else { &layout.lower },
            snap: snap.filter(|_| self.timeline.snapping()),
            safe_edit: self.timeline.options.safe_edit,
            alone: !self.linked_selection(),
            edit_page: self.desk.page == Page::Edit,
            ripple: self.trim_ripple(),
            selected: (&self.snap.selection.clips, &self.snap.selection.cues),
        }
    }

    pub(super) fn start_drag(
        &mut self,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        layout: &Layout,
    ) {
        let Some(press) = ui.input(|i| i.pointer.press_origin()) else {
            return;
        };
        if !upper && press.x < layout.lower_ruler.left() {
            return;
        }
        let mods = ui.input(|i| i.modifiers);
        let (ruler, rows, scale) = if upper {
            (layout.upper_ruler, &layout.upper, layout.upper_scale)
        } else {
            (layout.lower_ruler, &layout.lower, layout.lower_scale)
        };
        let fixed = !upper && self.timeline.options.fixed_playhead;
        let playhead = self.drawn_playhead();
        let (track, what) = hit_rows(p, sheet_id, rows, &scale, press);
        let gesture = if ruler.expand2(vec2(0.0, 2.0)).contains(press) || track.is_none() && !upper
        {
            mark_grab(
                p,
                sheet_id,
                ruler,
                &scale,
                press,
                self.preview_mark(p, sheet_id).as_ref(),
            )
            .unwrap_or(Gesture::Scrub {
                drag_content: fixed,
                from: playhead as f64,
            })
        } else if let Some(g) =
            self.cue_gesture(p, sheet_id, rows, &scale, press, upper, mods.command)
        {
            g
        } else if let Some(g) = self
            .elastic_on(p, sheet_id, rows, &scale, press, upper)
            .and_then(|(clip, on)| match on {
                geometry::OnElastic::Key(at) => Some(Gesture::Elastic {
                    clip,
                    at,
                    slide: mods.command,
                }),
                geometry::OnElastic::Edge(at) => Some(Gesture::Elastic {
                    clip,
                    at,
                    slide: false,
                }),
                geometry::OnElastic::Close | geometry::OnElastic::Clip(_) => None,
            })
        {
            g
        } else if let Some((track, at, end, x, sound)) = rows.at(press.y).and_then(|r| {
            let tid = r.track.track()?;
            let t = p.tracks(sheet_id).by_id(tid)?;
            let (at, end) = geometry::fade_edge_at(p, t, &scale, &r.rect, press)?;
            let x = geometry::track_transition(p, t, at)?;
            let sound =
                t.kind == TrackKind::Audio || bridge::ask().sound_paired(p, sheet_id, x.from, x.to);
            Some((tid, at, end, x.clone(), sound))
        }) {
            self.select_transition(track, at);
            Gesture::Fade {
                track,
                at,
                end,
                before: x.before,
                after: x.after,
                sound,
            }
        } else if let Some((clip, on)) = self.fade_on(p, sheet_id, rows, &scale, press, upper) {
            match on {
                geometry::OnFade::Length(falling) => Gesture::FadeLength { clip, falling },
                geometry::OnFade::Curve(falling) => Gesture::FadeCurve { clip, falling },
            }
        } else if let Some((clip, band, on)) = rows
            .at(press.y)
            .filter(|_| self.volume_shown())
            .and_then(|r| {
                let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
                geometry::volume_target(t, &scale, &r.rect, press, &self.timeline.keys)
            })
        {
            match on {
                geometry::OnVolume::Line if mods.alt => Gesture::NewKey { clip, across: None },
                geometry::OnVolume::Line => {
                    self.volume_gesture(p, sheet_id, clip, band, press, scale.frame(press.x))
                }
                geometry::OnVolume::Key(frame) => {
                    self.timeline.key_gesture(p, sheet_id, clip, frame)
                }
                geometry::OnVolume::Handle(frame, out) => Gesture::KeyHandle { clip, frame, out },
            }
        } else if let Some(g) = self.edits_gesture(p, sheet_id, &what, mods.command) {
            g
        } else {
            let track = track
                .and_then(super::RowTrack::track)
                .or_else(|| p.tracks(sheet_id).id_of_slot(TrackSlot::MAIN));
            let tool = self.edit_tool();
            let ripple = match self.trim_ripple() {
                edits::Ripple::Setting if mods.alt && p.settings.ripple_on => edits::Ripple::Off,
                r => r,
            };
            let hit = self.tool_hit(rows, press, what);
            let open = matches!(hit, Hit::Empty | Hit::AudioEdit { .. });
            let gap = (tool == Some(EditTool::Trim) && !upper && open)
                .then(|| gap_grab(p, sheet_id, rows, &scale, press))
                .flatten();
            if let Some(g) = gap {
                self.start_gesture(g, press, upper);
                return;
            }
            if self.desk.page == Page::Edit
                && mods.command
                && mods.alt
                && !upper
                && matches!(hit, Hit::Empty | Hit::Clip(_) | Hit::Slip(_))
            {
                self.start_gesture(
                    Gesture::RangeSelect {
                        anchor: scale.boundary(press.x).max(0),
                        additive: mods.shift,
                    },
                    press,
                    upper,
                );
                return;
            }
            if let Some((_, acted)) = &mut self.timeline.rate_stretch_hold {
                let stretch = match hit {
                    Hit::Edge(clip, edge) => p
                        .clip(sheet_id, clip)
                        .filter(|c| lookup::speed::paced(p, c))
                        .map(|c| {
                            let from = if edge == Edge::Head { c.start } else { c.end() };
                            (clip, edge, from)
                        }),
                    Hit::Roll { outgoing, .. } => p
                        .clip(sheet_id, outgoing)
                        .filter(|c| lookup::speed::paced(p, c))
                        .map(|c| (outgoing, Edge::Tail, c.end())),
                    _ => None,
                };
                if let Some((clip, edge, from)) = stretch {
                    *acted = true;
                    self.start_gesture(
                        Gesture::RateStretch {
                            clip,
                            edge,
                            from,
                            ripple,
                        },
                        press,
                        upper,
                    );
                    return;
                }
            }
            match hit {
                Hit::Edge(clip, edge) => Gesture::Trim {
                    from: p
                        .clip(sheet_id, clip)
                        .map_or(0, |c| if edge == Edge::Head { c.start } else { c.end() }),
                    ripple,
                    clip,
                    edge,
                },
                Hit::Roll { outgoing, .. } => Gesture::Roll {
                    from: p.clip(sheet_id, outgoing).map_or(0, |c| c.end()),
                    outgoing,
                },
                Hit::Slip(clip) => Gesture::Slip {
                    clips: if self.snap.selection.clips.contains(&clip) {
                        self.snap.selection.clips.to_vec()
                    } else {
                        vec![clip]
                    },
                },
                Hit::AudioEdit { clip, edge } => Gesture::AudioRoll {
                    from: audio_edge(p, sheet_id, clip, edge).unwrap_or(0),
                    clip,
                    edge,
                },
                Hit::Clip(_) if tool == Some(EditTool::Blade) => return,
                Hit::Clip(clip) if tool == Some(EditTool::Trim) => {
                    let clips = if self.snap.selection.clips.contains(&clip) {
                        if !self.snap.selection.ranges.is_empty() {
                            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                                SelectionSet {
                                    ranges: Some(Vec::new()),
                                    ..SelectionSet::default()
                                },
                            )));
                        }
                        self.snap.selection.clips.to_vec()
                    } else {
                        vec![clip]
                    };
                    Gesture::Slide {
                        room: bridge::ask().slide_room(
                            p,
                            sheet_id,
                            &clips,
                            !self.linked_selection(),
                        ),
                        clip,
                        clips,
                    }
                }
                Hit::Clip(id) => {
                    let mut clips = if self.snap.selection.clips.contains(&id) {
                        if !self.snap.selection.ranges.is_empty() {
                            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                                SelectionSet {
                                    ranges: Some(Vec::new()),
                                    ..SelectionSet::default()
                                },
                            )));
                        }
                        self.snap.selection.clips.to_vec()
                    } else {
                        self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                            SelectionSet {
                                clips: Some(OneOrMany::One(ClipRef::Id(id))),
                                cues: Some(OneOrMany::Many(Vec::new())),
                                ranges: Some(Vec::new()),
                                ..SelectionSet::default()
                            },
                        )));
                        vec![id]
                    };
                    clips.sort_by_key(|&c| p.any_clip(sheet_id, c).map_or(0, |c| c.start));
                    let start = (clips.first().and_then(|&c| p.any_clip(sheet_id, c)))
                        .map_or(0, |c| c.start);
                    let len = clips
                        .iter()
                        .filter_map(|&c| p.any_clip(sheet_id, c))
                        .map(|c| c.duration)
                        .sum();
                    let gap = self.desk.page == Page::Edit;
                    let least = match self.linked_selection() {
                        true => LeastStart::of(p, sheet_id, &clips, start, gap),
                        false => LeastStart::default(),
                    };
                    let Some(from) = track.or_else(|| track_of_clip(p, sheet_id, id)) else {
                        return;
                    };
                    Gesture::Move {
                        clips,
                        from,
                        grab: scale.frame(press.x),
                        start,
                        len,
                        least,
                    }
                }
                Hit::Empty if upper => Gesture::Scrub {
                    drag_content: false,
                    from: playhead as f64,
                },
                Hit::Empty => Gesture::Marquee {
                    additive: mods.command,
                    edits: tool == Some(EditTool::Trim),
                },
            }
        };
        self.start_gesture(gesture, press, upper);
    }

    pub(super) fn start_gesture(&mut self, gesture: Gesture, press: Pos2, upper: bool) {
        vidcut_log::debug!("gesture {gesture:?}");
        self.show_timeline();
        self.timeline.snap_flipped = false;
        self.timeline.ripple_flipped = false;
        self.timeline.scrub_sent = None;
        self.timeline.drag = Some(ActiveDrag::new(Drag::new(gesture, press), upper));
    }

    pub(super) fn volume_gesture(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clip: ClipId,
        band: Rect,
        press: Pos2,
        at: f64,
    ) -> Gesture {
        let sounding = |id: ClipId| {
            p.find_clip(sheet_id, id).is_some_and(|(ti, ci)| {
                !p.tracks(sheet_id).at(ti).locked
                    && p.tracks(sheet_id).at(ti).clips[ci].audio.is_some()
            })
        };
        let clips = if self.snap.selection.clips.contains(&clip) {
            self.snap
                .selection
                .clips
                .iter()
                .copied()
                .filter(|&id| sounding(id))
                .collect()
        } else {
            vec![clip]
        };
        let gain = p
            .clip(sheet_id, clip)
            .and_then(|c| c.gain_at(at))
            .unwrap_or(0.0);
        Gesture::Volume {
            clips,
            clip,
            level: geometry::volume_level(gain),
            last: press.y,
            span: geometry::volume_span(band),
            at,
        }
    }

    pub(super) fn elastic_on(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
        upper: bool,
    ) -> Option<(ClipId, geometry::OnElastic)> {
        if upper || self.desk.page != Page::Audio {
            return None;
        }
        let r = rows.at(pos.y)?;
        let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
        geometry::elastic_target(t, scale, &r.rect, pos, self.timeline.elastic_clip(p))
    }

    pub(crate) fn show_elastic(&mut self, clip: Option<ClipId>) -> Result<(), String> {
        let p = self.project().ok_or("Open a project first")?;
        if let Some(id) = clip {
            let c = p
                .clip(&p.open_sheet(), id)
                .ok_or_else(|| format!("there is no clip {id}"))?;
            if !geometry::elastic(&c) {
                return Err(format!("{id} has Elastic Wave off"));
            }
        }
        self.timeline.elastic_view = p.open_id().zip(clip);
        Ok(())
    }

    pub(super) fn clear_timing_dialog(&mut self, ctx: &egui::Context) {
        let Some(clips) = self.timeline.clear_timing.clone() else {
            return;
        };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("clear-timing-points")).show(ctx, |ui| {
            ui.set_width(crate::controls::dialog::WIDTH);
            ui.heading("Clear Timing Points?");
            crate::controls::dialog::footer(ui, |ui| {
                if crate::controls::dialog::main_button(ui, "Clear", true) {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        if crate::controls::dialog::escape_cancels(ctx, &modal) {
            answer = Some(false);
        }
        if let Some(clear) = answer {
            self.timeline.clear_timing = None;
            if clear {
                self.send_request(Request::Edit(EditCommand::SpeedClear {
                    clips: OneOrMany::Many(clips.into_iter().map(ClipRef::Id).collect()),
                }));
            }
        }
    }

    pub(super) fn fade_on(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
        upper: bool,
    ) -> Option<(ClipId, geometry::OnFade)> {
        if upper || !self.fades_shown() {
            return None;
        }
        let r = rows.at(pos.y)?;
        let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
        geometry::fade_target(t, scale, &r.rect, pos)
    }

    pub(super) fn edits_gesture(
        &mut self,
        p: &Project,
        sheet_id: &SheetId,
        what: &Hit,
        command: bool,
    ) -> Option<Gesture> {
        let hit = hit_edit(p, sheet_id, what)?;
        let edits = self.timeline.selected_edits();
        if edits.len() < 2 {
            return None;
        }
        let Some(lead) = edits.iter().find(|e| e.same(&hit)).copied() else {
            self.timeline.set_edit(None);
            return None;
        };
        let alone = !self.linked_selection();
        let plan = edits::Plan::new(p, sheet_id, &edits, lead, alone);
        let clips = plan.map_or_else(|_| Vec::new(), |x| x.clips(p, sheet_id));
        let each = command && self.edit_tool() == Some(EditTool::Trim);
        Some(Gesture::Edits {
            edits,
            lead,
            clips,
            each,
        })
    }

    pub(crate) fn run_empty_pane_drag(&mut self, ui: &egui::Ui) {
        let _ = self.run_non_timeline_drag(ui, true);
    }

    pub(super) fn run_non_timeline_drag(&mut self, ui: &egui::Ui, clear_on_release: bool) -> bool {
        let Some(mut d) = self.timeline.drag.take() else {
            return true;
        };
        let fresh = std::mem::take(&mut d.just_started);
        let bindings = self.snap.bindings.clone();
        let (pos, released, n, flip_ripple, escape) = ui.input(|i| {
            let fired = Fired::of(&bindings, i);
            (
                i.pointer.latest_pos(),
                i.pointer.any_released(),
                fired.struck(Action::Snapping),
                fired.struck(Action::TrimTool),
                i.key_pressed(Key::Escape),
            )
        });
        if escape {
            self.timeline.snap_flipped = false;
            self.timeline.ripple_flipped = false;
            if let Some(f) = self.timeline.scrub_sent.take() {
                self.seek(PlayerId::Timeline, f, false);
            }
            return true;
        }
        if !fresh && n {
            self.timeline.snap_flipped = !self.timeline.snap_flipped;
        }
        if !fresh
            && flip_ripple
            && matches!(
                d.drag.gesture,
                Gesture::Trim { .. } | Gesture::RateStretch { .. }
            )
        {
            self.timeline.ripple_flipped = !self.timeline.ripple_flipped;
        }
        let Some(pos) = pos else {
            if clear_on_release && released {
                self.timeline.snap_flipped = false;
                self.timeline.ripple_flipped = false;
            } else {
                self.timeline.drag = Some(d);
            }
            return true;
        };
        if let Gesture::Bin { path } = &d.drag.gesture {
            let path = path.clone();
            if released {
                if let Some(to) = self.pool.bin_rename_to(&path, pos) {
                    self.send_request(Request::Media(MediaCommand::BinsRename { path, to }));
                }
                self.timeline.snap_flipped = false;
                self.timeline.ripple_flipped = false;
            } else {
                self.timeline.drag = Some(d);
                repaint_in(ui.ctx(), HELD_FRAME);
            }
            return true;
        }
        if released
            && let Gesture::Media { media, .. } | Gesture::Subtitles { media, .. } = &d.drag.gesture
            && let Some(bin) = self.pool.bin_target_at(pos)
        {
            let ids = if self.snap.selection.media.contains(media) {
                self.snap.selection.media.clone()
            } else {
                vec![*media]
            };
            self.send_request(Request::Media(MediaCommand::MediaMove {
                media: OneOrMany::Many(ids.into_iter().map(PoolItemId::Media).collect()),
                bin,
            }));
            self.timeline.snap_flipped = false;
            return true;
        }
        if released
            && d.drag.from_source_clip
            && self.pool.over_bins(pos)
            && let Gesture::Media { media, range, .. } = &d.drag.gesture
        {
            self.pool.ask_subclip(NewSubclip::new(*media, *range));
            self.timeline.snap_flipped = false;
            return true;
        }
        if released && !d.drag.from_source_clip && self.viewer.over_source(pos) {
            let load = match &d.drag.gesture {
                Gesture::Compound {
                    compound,
                    nested: true,
                    ..
                } => Some(ViewerLoad {
                    timeline: Some(TimelineRef::Id(*compound)),
                    ..ViewerLoad::default()
                }),
                Gesture::Compound {
                    compound,
                    nested: false,
                    ..
                } => Some(ViewerLoad {
                    compound: Some(TimelineRef::Id(*compound)),
                    ..ViewerLoad::default()
                }),
                Gesture::Media { media, .. } => Some(ViewerLoad {
                    media: Some(*media),
                    ..ViewerLoad::default()
                }),
                _ => None,
            };
            if let Some(params) = load {
                self.send_request(Request::Window(WindowCommand::ViewerLoad(params)));
                self.timeline.snap_flipped = false;
                return true;
            }
        }
        if clear_on_release {
            if released {
                self.timeline.snap_flipped = false;
            } else {
                self.timeline.drag = Some(d);
                repaint_in(ui.ctx(), HELD_FRAME);
            }
            return true;
        }
        self.timeline.drag = Some(d);
        false
    }

    pub(super) fn run_drag(
        &mut self,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        p: &Arc<Project>,
        layout: &Layout,
        now: Instant,
    ) {
        if self.run_non_timeline_drag(ui, false) {
            return;
        }
        let Some(mut d) = self.timeline.drag.take() else {
            return;
        };
        let (pos, released) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_released()));
        let Some(pos) = pos else {
            self.timeline.drag = Some(d);
            return;
        };
        if released
            && let Some(src) =
                crate::panels::timeline::gesture::overlay_drag(&d.drag.gesture).map(|o| o.source())
            && let Some(clip) = self.timeline.take_drop(pos)
        {
            self.send_request(Request::Edit(EditCommand::TakeAdd(TakeAdd {
                media: src.media,
                compound: src.compound,
                timeline: src.timeline,
                range: src.range,
                ..TakeAdd::new(ClipRef::Id(clip))
            })));
            self.timeline.snap_flipped = false;
            return;
        }
        if let Gesture::Move {
            clips,
            from,
            grab,
            start,
            len,
            ..
        } = &d.drag.gesture
            && self.cross_pane_drop_from_active(
                p,
                sheet_id,
                clips,
                *from,
                ((*grab - *start as f64).max(0.0), *len),
                (pos, released),
            )
        {
            if released {
                self.timeline.snap_flipped = false;
                return;
            }
            d.preview = Preview::default();
            self.timeline.drag = Some(d);
            repaint_in(ui.ctx(), HELD_FRAME);
            return;
        }
        if let Some(drag) = crate::panels::timeline::gesture::overlay_drag(&d.drag.gesture)
            && let Some(item) = self.overlay_item(pos, drag)
        {
            if released {
                self.overlay_drop(sheet_id, item, drag);
                self.timeline.snap_flipped = false;
                return;
            }
            d.preview = Preview::default();
            self.timeline.drag = Some(d);
            repaint_in(ui.ctx(), HELD_FRAME);
            return;
        }
        if matches!(
            d.drag.gesture,
            Gesture::Media { .. }
                | Gesture::Compound { .. }
                | Gesture::Title { .. }
                | Gesture::Generator { .. }
                | Gesture::Adjustment { .. }
                | Gesture::Transition { .. }
                | Gesture::AudioTransition { .. }
                | Gesture::Effect { .. }
                | Gesture::AudioPlugin { .. }
                | Gesture::Look { .. }
                | Gesture::Subtitles { .. }
        ) {
            d.upper = layout.upper.area.expand(8.0).contains(pos);
        }
        let scrubbing = matches!(d.drag.gesture, Gesture::Scrub { .. });
        let fixed = !d.upper && self.timeline.options.fixed_playhead;
        d.snap.playhead = (!fixed && !scrubbing).then_some(self.snap.timeline.position);
        d.drag.fine = ui.input(|i| i.modifiers.shift);
        d.drag.keys = ui.input(|i| i.modifiers);
        d.drag.ripple_flipped = self.timeline.ripple_flipped;
        d.drag
            .selected_ranges
            .clone_from(&self.snap.selection.ranges);
        let (preview, request) = {
            let ctx = self.ctx_for(p, d.upper, layout, Some(&d.snap));
            let preview = d.drag.update(sheet_id, pos, now, &ctx);
            let request = if released {
                d.drag.finish(sheet_id, pos, now, &ctx)
            } else {
                None
            };
            (preview, request)
        };
        d.preview = preview;
        if let Some(f) = d.preview.seek
            && self.timeline.scrub_sent != Some(f)
        {
            self.timeline.scrub_sent = Some(f);
            self.seek(PlayerId::Timeline, f, !released);
        }
        if released {
            if let Some(r) = request {
                match &r {
                    Request::Edit(EditCommand::EditDissolve(p))
                        if matches!(p.transition, PictureTransition::SmoothCut { .. }) =>
                    {
                        self.send_asking_request(sheet_id, r);
                    }
                    Request::Edit(EditCommand::EditTransition(p))
                        if matches!(p.transition, Some(PictureTransition::SmoothCut { .. })) =>
                    {
                        self.send_asking_request(sheet_id, r);
                    }
                    _ => self.send_request_drag(r),
                }
                if (d.preview.gains.is_some()
                    || d.preview.fades.is_some()
                    || !d.preview.trims.is_empty())
                    && let Some(q) =
                        drag_moved_with(sheet_id, &mut self.timeline.drag_cache, p, &d.preview)
                {
                    self.trim_sent_shared(q);
                }
                self.timeline.drag_cache = None;
                if let Some(g) = d.preview.gains.as_ref().filter(|g| !g.picked.is_empty()) {
                    self.timeline.keys.clone_from(&g.picked);
                }
            }
            if scrubbing && let Some(f) = self.timeline.scrub_sent.take() {
                self.seek(PlayerId::Timeline, f, false);
            }
            if matches!(d.drag.gesture, Gesture::Edits { .. }) {
                self.timeline.set_edit(None);
            }
            if let (Some(found), Gesture::Marquee { additive, .. }) =
                (d.preview.edits.clone(), &d.drag.gesture)
            {
                self.marquee_edits(sheet_id, found, *additive);
            }
            self.timeline.snap_flipped = false;
            self.timeline.ripple_flipped = false;
            return;
        }
        self.timeline.drag = Some(d);
        repaint_in(ui.ctx(), HELD_FRAME);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn wheel(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        layout: &Layout,
        now: Instant,
    ) {
        if !resp.hovered() || self.timeline.drag.is_some() {
            return;
        }
        if !upper && self.height_wheel(ui, p, sheet_id, layout) {
            return;
        }
        let speed = ui.ctx().options(|o| o.input_options.scroll_zoom_speed);
        let (zoom, mut scroll, alt, command) = ui.input(|i| {
            let pinch: f32 = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Zoom(z) => Some(*z),
                    _ => None,
                })
                .product();
            (
                (pinch, i.zoom_delta()),
                i.smooth_scroll_delta,
                i.modifiers.alt && !i.modifiers.command,
                i.modifiers.command,
            )
        });
        let (pinch, all) = zoom;
        let zoom = match command {
            true => {
                scroll.x += (all / pinch).ln() / speed;
                pinch
            }
            false => all,
        };
        let zoom = match alt {
            true => zoom * (scroll.y / WHEEL_ZOOM_POINTS).exp(),
            false => zoom,
        };
        if !upper && zoom != 1.0 {
            let o = &mut self.timeline.options;
            o.ppf = (o.ppf * f64::from(zoom)).clamp(*ZOOM.start(), *ZOOM.end());
            self.timeline.zoomed = Some(now);
            return;
        }
        if scroll.x == 0.0 {
            return;
        }
        if !upper && !self.timeline.options.fixed_playhead {
            self.timeline.scroll =
                (self.timeline.scroll - f64::from(scroll.x) / layout.lower_scale.ppf).max(0.0);
            return;
        }
        let ppf = if upper {
            layout.upper_scale.ppf
        } else {
            layout.lower_scale.ppf
        };
        let from = self
            .timeline
            .swipe
            .map_or(self.drawn_playhead() as f64, |(f, _)| f);
        let to = swipe(from, scroll.x, ppf, !upper, p.end(sheet_id));
        if to.round() != from.round() {
            self.seek(PlayerId::Timeline, to.round() as i64, true);
        }
        self.timeline.swipe = Some((to, now));
    }

    pub(super) fn end_swipe(&mut self, ctx: &egui::Context, now: Instant) {
        const QUIET: Duration = Duration::from_millis(300);
        let Some((frame, last)) = self.timeline.swipe else {
            return;
        };
        if now.duration_since(last) < QUIET {
            ctx.request_repaint_after(QUIET);
            return;
        }
        self.timeline.swipe = None;
        self.seek(PlayerId::Timeline, frame.round() as i64, false);
    }

    pub(super) fn clicks(
        &mut self,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        layout: &Layout,
    ) {
        let (ruler, rows, scale) = if upper {
            (layout.upper_ruler, &layout.upper, layout.upper_scale)
        } else {
            (layout.lower_ruler, &layout.lower, layout.lower_scale)
        };
        let keys = self.timeline.keys.clone();
        let volume = self.volume_shown();
        let on_volume = |pos: Pos2| {
            rows.at(pos.y).filter(|_| volume).and_then(|r| {
                let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
                geometry::volume_target(t, &scale, &r.rect, pos, &keys)
                    .map(|(clip, _, on)| (clip, on))
            })
        };
        let key_hit = resp
            .interact_pointer_pos()
            .and_then(|pos| match on_volume(pos) {
                Some((clip, geometry::OnVolume::Key(f))) => Some((clip, f)),
                _ => None,
            });
        if resp.secondary_clicked() {
            self.timeline.ruler_menu = None;
            self.timeline.range_menu = None;
            self.timeline.elastic_key = resp
                .interact_pointer_pos()
                .and_then(|pos| self.elastic_on(p, sheet_id, rows, &scale, pos, upper))
                .and_then(|(clip, on)| match on {
                    geometry::OnElastic::Key(at) => Some((clip, at)),
                    _ => None,
                });
        }
        if resp.secondary_clicked()
            && self.timeline.elastic_key.is_none()
            && let Some((clip, f)) = key_hit
        {
            if !self.timeline.keys.contains(&(clip, f)) {
                self.timeline.keys = vec![(clip, f)];
            }
            self.timeline.key_menu = Some((upper, clip, f));
            self.timeline.clip_menu = None;
            self.timeline.transition_menu = None;
            self.timeline.cue_menu = None;
        } else if resp.secondary_clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && ruler.expand2(vec2(0.0, 2.0)).contains(pos)
        {
            let marked =
                p.marks(sheet_id).mark_in.is_some() || p.marks(sheet_id).mark_out.is_some();
            self.timeline.ruler_menu = marked.then_some(upper);
            self.timeline.key_menu = None;
            self.timeline.clip_menu = None;
            self.timeline.transition_menu = None;
            self.timeline.cue_menu = None;
        } else if resp.secondary_clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && !self.cue_secondary(p, sheet_id, rows, &scale, pos, upper)
        {
            self.timeline.key_menu = None;
            self.timeline.cue_menu = None;
            let faded = rows.at(pos.y).and_then(|r| {
                let tid = r.track.track()?;
                let at = geometry::transition_at(
                    p,
                    p.tracks(sheet_id).by_id(tid)?,
                    &scale,
                    &r.rect,
                    pos,
                )?;
                Some((tid, at))
            });
            if let Some((track, at)) = faded {
                self.select_transition(track, at);
                self.timeline.transition_menu = Some(upper);
                self.timeline.clip_menu = None;
            } else {
                self.timeline.transition_menu = None;
                let id = match hit_rows(p, sheet_id, rows, &scale, pos).1 {
                    Hit::Clip(id) | Hit::Slip(id) | Hit::Edge(id, _) => Some(id),
                    _ => None,
                };
                if let Some(id) = id
                    && !self.snap.selection.clips.contains(&id)
                {
                    self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            clips: Some(OneOrMany::One(ClipRef::Id(id))),
                            cues: Some(OneOrMany::Many(Vec::new())),
                            ..SelectionSet::default()
                        },
                    )));
                }
                self.timeline.clip_menu = id.map(|id| (upper, id));
                if self.timeline.clip_menu.is_none() && !self.snap.selection.ranges.is_empty() {
                    self.timeline.range_menu = Some(upper);
                }
            }
        }
        if self.timeline.range_menu == Some(upper)
            && resp
                .context_menu(|ui| self.range_menu(sheet_id, ui))
                .is_none()
        {
            self.timeline.range_menu = None;
        }
        if self.timeline.ruler_menu == Some(upper)
            && resp.context_menu(|ui| self.ruler_menu(ui)).is_none()
        {
            self.timeline.ruler_menu = None;
        }
        if self.timeline.transition_menu == Some(upper)
            && resp
                .context_menu(|ui| self.transition_menu(sheet_id, ui))
                .is_none()
        {
            self.timeline.transition_menu = None;
        }
        if let Some((on_upper, clip, f)) = self.timeline.key_menu
            && on_upper == upper
            && resp
                .context_menu(|ui| self.key_menu(ui, p, sheet_id, clip, f))
                .is_none()
        {
            self.timeline.key_menu = None;
        }
        if let Some((on_upper, id)) = self.timeline.clip_menu
            && on_upper == upper
        {
            let shown = p
                .clip(sheet_id, id)
                .map(Timed::cloned)
                .and_then(|c| resp.context_menu(|ui| self.clip_menu(sheet_id, ui, c.view())));
            if shown.is_none() {
                self.timeline.clip_menu = None;
            }
        }
        self.cue_menus(resp, p, sheet_id, upper);
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        let mods = ui.input(|i| i.modifiers);
        let on_ruler = ruler.expand2(vec2(0.0, 2.0)).contains(pos);
        if !on_ruler && self.cue_click(resp, p, sheet_id, (rows, &scale), pos, upper, mods) {
            return;
        }
        if !on_ruler
            && resp.clicked()
            && self.timeline.options.speed_keyframes
            && let Some((clip, l)) = geometry::speed_label_at(p, sheet_id, rows, &scale, pos)
                .filter(|(_, l)| l.speed > 0.0)
        {
            self.timeline.section_list = Some(SectionSpeed {
                clip,
                at: l.at,
                percent: l.speed * 100.0,
                anchor: l.rect,
            });
            return;
        }
        if !on_ruler
            && resp.clicked()
            && let Some((clip, on)) = self.elastic_on(p, sheet_id, rows, &scale, pos, upper)
        {
            match on {
                geometry::OnElastic::Close => {
                    self.timeline.elastic_view = None;
                    return;
                }
                geometry::OnElastic::Clip(at) if mods.command => {
                    self.send_request(Request::Picture(PictureCommand::KeyframesAdd(
                        KeyframesAdd {
                            param: KeyParam::Speed,
                            at: Some(TimeSpec::Frames(at)),
                            ..KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(clip))))
                        },
                    )));
                    return;
                }
                _ => {}
            }
        }
        let what = hit_rows(p, sheet_id, rows, &scale, pos).1;
        let faded = rows
            .at(pos.y)
            .filter(|_| !on_ruler && !matches!(what, Hit::Roll { .. }))
            .and_then(|r| {
                let tid = r.track.track()?;
                let at = geometry::transition_at(
                    p,
                    p.tracks(sheet_id).by_id(tid)?,
                    &scale,
                    &r.rect,
                    pos,
                )?;
                Some((tid, at))
            });
        if resp.double_clicked() || resp.triple_clicked() {
            let fade = self
                .fade_on(p, sheet_id, rows, &scale, pos, upper)
                .filter(|_| !on_ruler);
            if let Some((clip, on)) = fade {
                let (falling, set) = match on {
                    geometry::OnFade::Length(falling) => (falling, None),
                    geometry::OnFade::Curve(falling) => (
                        falling,
                        Some(SoundFadeSet {
                            x_level: Some(USUAL_X_LEVEL),
                            x_point: Some(USUAL_X_POINT),
                            ..SoundFadeSet::default()
                        }),
                    ),
                };
                let faded = p
                    .clip(sheet_id, clip)
                    .and_then(|c| c.clip.audio.as_ref())
                    .is_some_and(|a| {
                        if falling {
                            a.fade_out.is_some()
                        } else {
                            a.fade_in.is_some()
                        }
                    });
                if faded {
                    let mut clip_set = ClipSet::new(OneOrMany::One(ClipRef::Id(clip)));
                    if falling {
                        clip_set.fade_out = Some(set);
                    } else {
                        clip_set.fade_in = Some(set);
                    }
                    self.send_request(Request::Edit(EditCommand::ClipSet(clip_set)));
                }
            } else if on_ruler {
                if let Some(k) = p
                    .markers(sheet_id)
                    .iter()
                    .find(|k| (scale.xf(k.at) - pos.x).abs() <= 5.0)
                {
                    self.timeline.open_marker(k.id, p, sheet_id);
                }
            } else if let Some((track, at)) = faded {
                self.select_transition(track, at);
                self.open_inspector();
            } else if let Hit::Clip(id) | Hit::Slip(id) = what
                && p.clip(sheet_id, id).is_some_and(|c| c.title().is_some())
            {
                self.open_title(sheet_id, id);
            } else if let Hit::Roll { outgoing, .. } | Hit::Edge(outgoing, Edge::Tail) = what
                && let Some(c) = p.clip(sheet_id, outgoing)
                && let Some(track) = track_of_clip(p, sheet_id, outgoing)
            {
                self.open_trim_editor(c.end(), track);
            } else if let Hit::Clip(id) | Hit::Slip(id) = what
                && self.desk.page == Page::Edit
                && let Some(c) = p
                    .clip(sheet_id, id)
                    .filter(|c| c.takes.is_some() && c.speed.is_none())
                && let Some(row) = rows.at(pos.y)
                && on_badge(&c, &row.rect, pos, scale.xf(c.start))
            {
                let c = c.clip.clone();
                self.open_takes(&c);
            } else if let Hit::Clip(id) | Hit::Slip(id) = what
                && self.desk.page == Page::Edit
                && ui.input(|i| i.modifiers.alt)
                && p.clip(sheet_id, id)
                    .is_some_and(|c| c.compound().is_some() || !c.is_generator())
            {
                self.send_request(Request::Window(WindowCommand::ViewerMatchFrame {
                    clip: Some(ClipRef::Id(id)),
                    viewer: None,
                    inner: false,
                }));
            } else if let Hit::Clip(id) | Hit::Slip(id) = what
                && self.desk.page == Page::Edit
                && p.clip(sheet_id, id).is_some_and(|c| {
                    !c.is_generator()
                        && c.title().is_none()
                        && (c
                            .compound()
                            .is_some_and(|cid| vidcut_project::nesting::is_nested(p, cid))
                            || (c.compound().is_none()
                                && c.media().is_some_and(|m| p.pooled(m).is_some())))
                })
            {
                self.send_request(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                    clip: Some(ClipRef::Id(id)),
                    ..ViewerLoad::default()
                })));
            }
            return;
        }
        if resp.clicked() {
            self.show_timeline();
            if on_ruler {
                let f = scale.under(pos.x).clamp(0, p.end(sheet_id));
                if upper || !self.timeline.options.fixed_playhead {
                    self.seek(PlayerId::Timeline, f, false);
                }
                return;
            }
            self.timeline.transition = None;
            if let Some((track, at)) = faded {
                self.select_transition(track, at);
                return;
            }
            match on_volume(pos) {
                Some((clip, geometry::OnVolume::Line)) if mods.alt => {
                    self.add_key(p, sheet_id, clip, scale.under(pos.x));
                    return;
                }
                Some((clip, geometry::OnVolume::Key(f))) => {
                    self.timeline.click_key(p, sheet_id, clip, f, mods);
                    return;
                }
                Some((_, geometry::OnVolume::Handle(..))) => return,
                _ => self.timeline.keys.clear(),
            }
            if self.edit_tool() == Some(EditTool::Blade)
                && let Hit::Clip(id) | Hit::Slip(id) | Hit::Edge(id, _) = what
            {
                if let Some(at) = blade_at(p, sheet_id, id, &scale, pos.x, self.blade_snap()) {
                    self.send_request(Request::Edit(EditCommand::EditSplit {
                        at: OneOrMany::One(TimeSpec::Frames(at)),
                        clips: vec![ClipRef::Id(id)],
                        alone: false,
                    }));
                    if let Some(hold) = &mut self.timeline.tool_hold {
                        hold.acted = true;
                    }
                }
                return;
            }
            match what {
                Hit::Clip(id) | Hit::Slip(id) => self.click_clip(id, mods, p, sheet_id),
                Hit::Edge(..) | Hit::Roll { .. } | Hit::AudioEdit { .. } => {
                    if let Some(e) = hit_edit(p, sheet_id, &what) {
                        if !self.snap.selection.clips.is_empty()
                            || !self.snap.selection.ranges.is_empty()
                        {
                            self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                                SelectionSet {
                                    clips: Some(OneOrMany::Many(Vec::new())),
                                    ranges: Some(Vec::new()),
                                    ..SelectionSet::default()
                                },
                            )));
                        }
                        let held = self.timeline.selected_edits();
                        let kept =
                            !mods.shift && held.iter().any(|x| x.same(&e) && x.side == e.side);
                        if mods.command {
                            self.timeline.toggle_edit(e);
                        } else if !kept {
                            self.timeline.set_edit(Some(e));
                        }
                    }
                }
                Hit::Empty => {
                    if !mods.command {
                        self.timeline.set_edit(None);
                        self.send_request(Request::Timeline(TimelineCommand::SelectionSet(
                            SelectionSet {
                                clips: Some(OneOrMany::Many(Vec::new())),
                                cues: Some(OneOrMany::Many(Vec::new())),
                                ranges: Some(Vec::new()),
                                ..SelectionSet::default()
                            },
                        )));
                        if !upper {
                            self.timeline.gap = self.gap_under(p, sheet_id, rows, &scale, pos);
                        }
                    }
                    if upper {
                        self.seek(
                            PlayerId::Timeline,
                            scale.under(pos.x).clamp(0, p.end(sheet_id)),
                            false,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn add_key(&mut self, p: &Project, sheet_id: &SheetId, clip: ClipId, at: i64) {
        let Some(c) = p.clip(sheet_id, clip).filter(|c| c.sounds_at(at)) else {
            return;
        };
        self.send_request(Request::Picture(PictureCommand::KeyframesAdd(
            KeyframesAdd {
                at: Some(TimeSpec::Frames(at)),
                ..KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(clip))))
            },
        )));
        self.timeline.keys = vec![(clip, c.content_at(at))];
    }

    pub(super) fn line_keys(&self, p: &Project, sheet_id: &SheetId) -> Option<(ClipId, Vec<i64>)> {
        let &(last, _) = self.timeline.keys.last()?;
        self.chosen_keys(p, sheet_id)
            .into_iter()
            .find(|(id, _)| *id == last)
    }

    pub(crate) fn copy_line_keys(&mut self, sheet_id: &SheetId, cut: bool) -> bool {
        let Some(p) = self.project_shared() else {
            return false;
        };
        let Some((clip, frames)) = self.line_keys(&p, sheet_id) else {
            return false;
        };
        let clip_ref = HolderRef::Clip(ClipRef::Id(clip));
        let keys = Some(vec![KeyPicks {
            param: KeyParam::Volume,
            frames: Some(OneOrMany::Many(frames)),
        }]);
        let cmd = if cut {
            PictureCommand::KeyframesCut {
                clip: clip_ref,
                keys,
            }
        } else {
            PictureCommand::KeyframesCopy {
                clip: clip_ref,
                keys,
            }
        };
        self.send_request(Request::Picture(cmd));
        if cut {
            self.timeline.keys.retain(|(id, _)| *id != clip);
        }
        self.timeline.keys_copied = Some(clip);
        true
    }

    pub(crate) fn paste_line_keys(&mut self, sheet_id: &SheetId) -> bool {
        let Some(from) = self.timeline.keys_copied else {
            return false;
        };
        if self.snap.key_clipboard == 0 || !self.volume_shown() {
            return false;
        }
        let Some(p) = self.project_shared() else {
            return false;
        };
        let clip = match self.line_keys(&p, sheet_id) {
            Some((clip, _)) => clip,
            None if p.clip(sheet_id, from).is_some() => from,
            None => return false,
        };
        self.send_request(Request::Picture(PictureCommand::KeyframesPaste {
            clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(clip))),
            at: None,
            keyframes: None,
            fps: None,
        }));
        true
    }

    pub(super) fn chosen_keys(&self, p: &Project, sheet_id: &SheetId) -> Vec<(ClipId, Vec<i64>)> {
        let mut out: Vec<(ClipId, Vec<i64>)> = Vec::new();
        for &(id, f) in self.timeline.keys.iter().filter(|_| self.volume_shown()) {
            let there = p
                .clip(sheet_id, id)
                .and_then(|c| c.clip.audio.as_ref())
                .is_some_and(|a| a.gain_keys.iter().any(|k| k.frame == f));
            if !there {
                continue;
            }
            match out.iter_mut().find(|(c, _)| *c == id) {
                Some((_, v)) => v.push(f),
                None => out.push((id, vec![f])),
            }
        }
        out
    }

    pub(crate) fn delete_keys(&mut self, sheet_id: &SheetId) -> bool {
        let Some(p) = self.project_shared() else {
            return false;
        };
        let chosen = self.chosen_keys(&p, sheet_id);
        self.timeline.keys.clear();
        let commands: Vec<Request> = chosen
            .into_iter()
            .map(|(id, frames)| {
                Request::Picture(PictureCommand::KeyframesRemove {
                    target: KeyframesPick {
                        frames: Some(OneOrMany::Many(frames)),
                        ..KeyframesPick::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(id))))
                    },
                })
            })
            .collect();
        if commands.is_empty() {
            return false;
        }
        self.send_requests(commands, None);
        true
    }

    pub(super) fn ruler_menu(&mut self, ui: &mut egui::Ui) {
        self.mark_split_menu(ui, None, self.snap.timeline.position);
        if ui.button("Convert In and Out to Compound Clip…").clicked() {
            let (fps, drop) = self.new_compound_rate();
            self.pool.ask_compound(NewCompound::of_marks(fps, drop));
            ui.close();
        }
        if ui.button("Create Compound Clip…").clicked() {
            let (fps, drop) = self.new_compound_rate();
            self.pool.ask_compound(NewCompound::in_pool(fps, drop));
            ui.close();
        }
    }

    pub(super) fn key_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        clip: ClipId,
        frame: i64,
    ) {
        let Some(keys) = p
            .clip(sheet_id, clip)
            .and_then(|c| c.clip.audio.as_ref())
            .map(|a| a.gain_keys.clone())
        else {
            return;
        };
        let Some(i) = keys.iter().position(|k| k.frame == frame) else {
            return;
        };
        let current = vidcut_project::keyframes::ease_of(&keys, i);
        for e in vidcut_project::keyframes::eases(&keys, i) {
            let label = match e {
                Ease::Linear => "Linear",
                Ease::EaseIn => "Ease In",
                Ease::EaseOut => "Ease Out",
                Ease::EaseInOut => "Ease In and Out",
            };
            if ui.selectable_label(current == Some(e), label).clicked() {
                let commands = self
                    .chosen_keys(p, sheet_id)
                    .into_iter()
                    .map(|(id, frames)| {
                        Request::Picture(PictureCommand::KeyframesSet(KeyframesSet {
                            ease: Some(e),
                            ..KeyframesSet::new(KeyframesPick {
                                frames: Some(OneOrMany::Many(frames)),
                                ..KeyframesPick::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(
                                    id,
                                ))))
                            })
                        }))
                    })
                    .collect();
                self.send_requests(commands, None);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Delete Keyframes").clicked() {
            self.delete_keys(sheet_id);
            ui.close();
        }
    }

    pub(crate) fn step_keys(&mut self, sheet_id: &SheetId, dir: i64) {
        let Some(p) = self.shown_project() else {
            return;
        };
        let at = self.drawn_playhead();
        let times = self.grade_key_times(sheet_id).unwrap_or_else(|| {
            let mut times: Vec<i64> = (self.snap.selection.clips.iter())
                .filter(|_| self.volume_shown())
                .filter_map(|&id| p.clip(sheet_id, id))
                .flat_map(|c| {
                    let keys = c.audio.as_ref().map_or(&[][..], |a| &a.gain_keys[..]);
                    keys.iter()
                        .map(|k| c.key_time(k.frame).round() as i64)
                        .filter(|t| (c.start..c.end()).contains(t))
                        .collect::<Vec<_>>()
                })
                .collect();
            times.sort_unstable();
            times.dedup();
            times
        });
        let to = if dir < 0 {
            times.iter().rev().find(|&&t| t < at)
        } else {
            times.iter().find(|&&t| t > at)
        };
        if let Some(&to) = to {
            self.show_timeline();
            self.seek(PlayerId::Timeline, to, false);
        }
    }
}

impl crate::panels::timeline::TimelineView {
    pub(super) fn key_gesture(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clip: ClipId,
        frame: i64,
    ) -> Gesture {
        let pressed = (clip, frame);
        let keys = if self.keys.contains(&pressed) {
            self.keys
                .iter()
                .filter(|&&(id, f)| {
                    p.find_clip(sheet_id, id).is_some_and(|(ti, ci)| {
                        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
                        !p.tracks(sheet_id).at(ti).locked
                            && c.audio
                                .as_ref()
                                .is_some_and(|a| a.gain_keys.iter().any(|k| k.frame == f))
                    })
                })
                .copied()
                .collect()
        } else {
            vec![pressed]
        };
        Gesture::Key {
            clip,
            frame,
            keys,
            across: None,
        }
    }

    pub(crate) fn elastic_clip(&self, p: &Project) -> Option<ClipId> {
        let (timeline, clip) = self.elastic_view?;
        (p.open_id() == Some(timeline)).then_some(clip)
    }

    pub(crate) fn view_elastic(&mut self, p: &Project, clip: Option<ClipId>) {
        self.elastic_view = p.open_id().zip(clip);
    }

    pub(super) fn click_key(
        &mut self,
        p: &Project,
        sheet_id: &SheetId,
        clip: ClipId,
        frame: i64,
        mods: egui::Modifiers,
    ) {
        let key = (clip, frame);
        if mods.shift
            && !mods.command
            && let Some(from) = self.keys.last().filter(|a| a.0 == key.0).copied()
        {
            let (lo, hi) = (from.1.min(frame), from.1.max(frame));
            let frames: Vec<i64> = p
                .clip(sheet_id, key.0)
                .and_then(|c| c.clip.audio.as_ref())
                .map(|a| a.gain_keys.iter().map(|k| k.frame).collect())
                .unwrap_or_default();
            for f in frames.into_iter().filter(|f| (lo..=hi).contains(f)) {
                let k = (key.0, f);
                if !self.keys.contains(&k) {
                    self.keys.push(k);
                }
            }
            self.keys.retain(|k| *k != from);
            self.keys.push(from);
            return;
        }
        let at = self.keys.iter().position(|k| *k == key);
        match at {
            Some(i) if mods.command => {
                self.keys.remove(i);
            }
            Some(_) if mods.shift => {}
            None if mods.command || mods.shift => self.keys.push(key),
            _ => self.keys = vec![key],
        }
    }
}
