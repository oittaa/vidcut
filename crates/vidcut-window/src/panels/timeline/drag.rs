use super::geometry::{Hit, Rows, Scale, Snap, hit_rows};
use super::gesture::{Ctx, Drag, Gesture, HELD_FRAME, LeastStart, Preview, swipe};
use crate::bridge;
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

use super::edit_points::{
    WHEEL_ZOOM_POINTS, ZOOM, audio_edge, blade_at, gap_grab, gap_side, hit_edit, hit_gap,
    linked_gaps, repaint_in,
};
use super::widgets::{mark_grab, on_badge};
use super::{
    ActiveDrag, EditSel, Layout, SectionSpeed, drag_moved_with, edits, geometry, track_of_clip,
};
use vidcut_project::lookup;
use vidcut_project::model::Edge;

#[derive(Clone, Copy, Default)]
pub(crate) struct DragKeys {
    pub(crate) snapping: bool,
    pub(crate) flip_ripple: bool,
}

pub(crate) struct DragEnv<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) shown: Option<&'a Project>,
    pub(crate) snap: &'a bridge::Snapshot,
    pub(crate) live: &'a bridge::Bridge,
    pub(crate) page: Page,
    pub(crate) layout_locked: bool,
    pub(crate) keys: DragKeys,
    pub(crate) subtitle_looks: &'a dyn Fn() -> Vec<vidcut_settings::looks::Look>,
    pub(crate) grade_key_times: Option<&'a [i64]>,
    pub(crate) has_source_timeline: bool,
    pub(crate) stacked_active: bool,
    pub(crate) playheads: &'a std::collections::HashMap<vidcut_project::model::SheetKey, i64>,
    pub(crate) preview_mark: Option<(
        vidcut_project::model::MediaId,
        vidcut_project::lookup::implied::Implied,
    )>,
    pub(crate) linked_request: &'a dyn Fn(Request) -> Request,
}

#[derive(Default)]
pub(crate) struct DragOut {
    pub(crate) send: Vec<(Vec<Request>, Option<String>)>,
    pub(crate) send_drag: Vec<Request>,
    pub(crate) send_asking: Vec<Request>,
    pub(crate) seek: Vec<(i64, bool)>,
    pub(crate) show_timeline: bool,
    pub(crate) open_inspector: bool,
    pub(crate) open_title: Option<ClipId>,
    pub(crate) open_edit_subclip: Option<vidcut_project::model::MediaId>,
    pub(crate) open_speed_dialog: bool,
    pub(crate) open_paste_attributes: Option<Vec<ClipId>>,
    pub(crate) ask_compound: Option<Vec<ClipId>>,
    pub(crate) ask_compound_marks: bool,
    pub(crate) ask_compound_pool: bool,
    pub(crate) ask_subclip: Option<(vidcut_project::model::MediaId, (i64, i64))>,
    pub(crate) show_tool: Option<crate::controls::picture::Overlay>,
    pub(crate) clip_selection: Option<super::clipboard::Clipping>,
    pub(crate) say: Vec<String>,
    pub(crate) overlay_drop: Option<(usize, crate::controls::edit_source::OverlayDrag)>,
    pub(crate) split_at_playhead: bool,
    pub(crate) delete_key: bool,
    pub(crate) open_cue: Option<vidcut_project::model::CueId>,
    pub(crate) add_subtitle: Option<Option<vidcut_project::model::SubtitleTrackId>>,
    pub(crate) export_subtitle: Option<Option<vidcut_project::model::SubtitleTrackId>>,
    pub(crate) time_words: Option<vidcut_project::model::SubtitleTrackId>,
    pub(crate) open_track_dialog: Option<(usize, vidcut_project::model::SubtitleTrackId)>,
    pub(crate) cross_pane_drop: Option<super::stacked::StackedOut>,
}

impl DragOut {
    fn send_one(&mut self, req: Request) {
        self.send.push((vec![req], None));
    }

    fn send_many(&mut self, reqs: Vec<Request>, label: Option<String>) {
        self.send.push((reqs, label));
    }

    fn absorb_cues(&mut self, cout: super::cues::CuesOut) {
        self.send.extend(cout.send);
        if let Some(s) = cout.seek {
            self.seek.push(s);
        }
        self.show_timeline |= cout.show_timeline;
        if cout.open_cue.is_some() {
            self.open_cue = cout.open_cue;
        }
        self.split_at_playhead |= cout.split_at_playhead;
        self.delete_key |= cout.delete_key;
        if cout.add_subtitle.is_some() {
            self.add_subtitle = cout.add_subtitle;
        }
        if let Some(tid) = cout.export_subtitle {
            self.export_subtitle = Some(Some(tid));
        }
        if cout.time_words.is_some() {
            self.time_words = cout.time_words;
        }
        if cout.open_track_dialog.is_some() {
            self.open_track_dialog = cout.open_track_dialog;
        }
    }

    fn absorb_dialogs(&mut self, dout: super::dialogs::DialogsOut) {
        for r in dout.send {
            self.send_one(r);
        }
        self.send_asking.extend(dout.send_asking);
        self.show_timeline |= dout.show_timeline;
    }

    fn absorb_menus(&mut self, mout: super::menus::MenusOut) {
        self.send.extend(mout.send);
        self.say.extend(mout.say);
        if mout.clip_selection.is_some() {
            self.clip_selection = mout.clip_selection;
        }
        if mout.open_title.is_some() {
            self.open_title = mout.open_title;
        }
        if mout.open_edit_subclip.is_some() {
            self.open_edit_subclip = mout.open_edit_subclip;
        }
        self.open_speed_dialog |= mout.open_speed_dialog;
        if mout.open_paste_attributes.is_some() {
            self.open_paste_attributes = mout.open_paste_attributes;
        }
        if mout.ask_compound.is_some() {
            self.ask_compound = mout.ask_compound;
        }
        if mout.show_tool.is_some() {
            self.show_tool = mout.show_tool;
        }
    }
}

pub(crate) struct DragUi<'a> {
    pub(crate) hit_bin_rename: &'a dyn Fn(&str, Pos2) -> Option<String>,
    pub(crate) hit_bin_target: &'a dyn Fn(Pos2) -> Option<String>,
    pub(crate) hit_over_bins: &'a dyn Fn(Pos2) -> bool,
    pub(crate) hit_over_source: &'a dyn Fn(Pos2) -> bool,
    pub(crate) hit_overlay_item:
        &'a dyn Fn(Pos2, crate::controls::edit_source::OverlayDrag) -> Option<usize>,
    pub(crate) mark_split_menu: &'a mut dyn FnMut(&mut egui::Ui, i64),
    pub(crate) clip_menu_ui: &'a mut super::menus::ClipMenuUi<'a>,
    pub(crate) multicam_env: &'a super::multicam::MulticamEnv<'a>,
}

impl crate::panels::timeline::TimelineView {
    fn cues_env_from<'a>(&self, env: &'a DragEnv<'a>) -> super::cues::CuesEnv<'a> {
        super::cues::CuesEnv {
            project: env.project,
            snap: env.snap,
            drawn_playhead: self.drawn_playhead(env.snap.timeline.position),
            subtitle_looks: env.subtitle_looks,
        }
    }

    fn dialogs_env_from<'a>(&self, env: &'a DragEnv<'a>) -> super::dialogs::DialogsEnv<'a> {
        let dropped = env.project.map_or(0, |p| {
            if p.counts_drop_frame() {
                p.fps().dropped_per_minute()
            } else {
                0
            }
        });
        let frame_digits = env
            .project
            .map_or(
                vidcut_project::time::Rational::new(30, 1).expect("valid"),
                |p| p.fps(),
            )
            .frame_digits();
        super::dialogs::DialogsEnv {
            project: env.project,
            shown: env.shown,
            snap: env.snap,
            live: env.live,
            page: env.page,
            dropped,
            frame_digits,
            asked: false,
            has_source_timeline: env.has_source_timeline,
            offline_compare: vidcut_commands::OfflineCompare::Off,
            linked_request: env.linked_request,
        }
    }

    fn menus_env_from<'a>(
        &self,
        env: &'a DragEnv<'a>,
        multicam: &'a super::multicam::MulticamEnv<'a>,
    ) -> super::menus::MenusEnv<'a> {
        super::menus::MenusEnv {
            project: env.project,
            snap: env.snap,
            page: env.page,
            fps: env.project.map_or(
                vidcut_project::time::Rational::new(30, 1).expect("valid"),
                |p| p.fps(),
            ),
            bin_drag_label: None,
            multicam: super::multicam::MulticamEnv {
                project: multicam.project,
                has_project: multicam.has_project,
                selected_clips: multicam.selected_clips,
                timeline_pos: multicam.timeline_pos,
                timeline_playing: multicam.timeline_playing,
                timeline_speed: multicam.timeline_speed,
                angle_tracks: multicam.angle_tracks,
                multicam: multicam.multicam,
                viewer_mode: multicam.viewer_mode,
                two_viewers: multicam.two_viewers,
                multicam_grid: multicam.multicam_grid,
                multicam_page: multicam.multicam_page,
                pool_syncing: multicam.pool_syncing,
                bindings: multicam.bindings,
            },
        }
    }

    fn ctx_for<'a>(
        &'a self,
        env: &'a DragEnv<'a>,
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
            snap: snap.filter(|_| self.snapping()),
            safe_edit: self.options.safe_edit,
            alone: !self.linked_selection(env.page),
            edit_page: env.page == Page::Edit,
            ripple: (match (env.page == Page::Edit).then_some(self.tool) {
                None => edits::Ripple::Setting,
                Some(EditTool::Trim) => edits::Ripple::Across,
                Some(_) => edits::Ripple::Off,
            }),
            selected: &env.snap.selection.items,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_drag(
        &mut self,
        env: &DragEnv<'_>,
        ui: &egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        layout: &Layout,
    ) -> DragOut {
        let mut out = DragOut::default();
        let Some(press) = ui.input(|i| i.pointer.press_origin()) else {
            return out;
        };
        if !upper && press.x < layout.lower_ruler.left() {
            return out;
        }
        let mods = ui.input(|i| i.modifiers);
        let (ruler, rows, scale) = if upper {
            (layout.upper_ruler, &layout.upper, layout.upper_scale)
        } else {
            (layout.lower_ruler, &layout.lower, layout.lower_scale)
        };
        let fixed = !upper && self.options.fixed_playhead;
        let playhead = self.drawn_playhead(env.snap.timeline.position);
        let (track, what) = hit_rows(p, sheet_id, rows, &scale, press);
        let gesture = if ruler.expand2(vec2(0.0, 2.0)).contains(press) || track.is_none() && !upper
        {
            mark_grab(p, sheet_id, ruler, &scale, press, env.preview_mark.as_ref()).unwrap_or(
                Gesture::Scrub {
                    drag_content: fixed,
                    from: playhead as f64,
                },
            )
        } else if let Some(g) = {
            let (g, cout) = self.cue_gesture(
                &self.cues_env_from(env),
                p,
                sheet_id,
                rows,
                &scale,
                press,
                upper,
                mods.command,
            );
            out.absorb_cues(cout);
            g
        } {
            g
        } else if let Some(g) = self
            .elastic_on(env.page, p, sheet_id, rows, &scale, press, upper)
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
            let dout = self.select_transition(&self.dialogs_env_from(env), track, at);
            out.absorb_dialogs(dout);
            Gesture::Fade {
                track,
                at,
                end,
                before: x.before,
                after: x.after,
                sound,
            }
        } else if let Some((clip, on)) =
            self.fade_on(env.page, p, sheet_id, rows, &scale, press, upper)
        {
            match on {
                geometry::OnFade::Length(falling) => Gesture::FadeLength { clip, falling },
                geometry::OnFade::Curve(falling) => Gesture::FadeCurve { clip, falling },
            }
        } else if let Some((clip, band, on)) = rows
            .at(press.y)
            .filter(|_| env.page != Page::Cut)
            .and_then(|r| {
                let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
                geometry::volume_target(t, &scale, &r.rect, press, &self.keys)
            })
        {
            match on {
                geometry::OnVolume::Line if mods.alt => Gesture::NewKey { clip, across: None },
                geometry::OnVolume::Line => {
                    self.volume_gesture(env, p, sheet_id, clip, band, press, scale.frame(press.x))
                }
                geometry::OnVolume::Key(frame) => self.key_gesture(p, sheet_id, clip, frame),
                geometry::OnVolume::Handle(frame, out) => Gesture::KeyHandle { clip, frame, out },
            }
        } else if let Some(g) = self.edits_gesture(env, p, sheet_id, &what, mods.command) {
            g
        } else {
            let track = track
                .and_then(super::RowTrack::track)
                .or_else(|| p.tracks(sheet_id).id_of_slot(TrackSlot::MAIN));
            let tool = (env.page == Page::Edit).then_some(self.tool);
            let ripple = match match (env.page == Page::Edit).then_some(self.tool) {
                None => edits::Ripple::Setting,
                Some(EditTool::Trim) => edits::Ripple::Across,
                Some(_) => edits::Ripple::Off,
            } {
                edits::Ripple::Setting if mods.alt && p.settings.ripple_on => edits::Ripple::Off,
                r => r,
            };
            let hit = self.tool_hit_on(env.page, rows, press, what);
            let open = matches!(hit, Hit::Empty | Hit::AudioEdit { .. });
            let gap = (tool == Some(EditTool::Trim) && !upper && open)
                .then(|| gap_grab(p, sheet_id, rows, &scale, press))
                .flatten();
            if let Some(g) = gap {
                self.start_gesture(g, press, upper, &mut out);
                return out;
            }
            if env.page == Page::Edit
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
                    &mut out,
                );
                return out;
            }
            if let Some((_, acted)) = &mut self.rate_stretch_hold {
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
                        &mut out,
                    );
                    return out;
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
                    clips: if env.snap.selection.clips().contains(clip) {
                        env.snap.selection.clips().to_vec()
                    } else {
                        vec![clip]
                    },
                },
                Hit::AudioEdit { clip, edge } => Gesture::AudioRoll {
                    from: audio_edge(p, sheet_id, clip, edge).unwrap_or(0),
                    clip,
                    edge,
                },
                Hit::Clip(_) if tool == Some(EditTool::Blade) => return out,
                Hit::Clip(clip) if tool == Some(EditTool::Trim) => {
                    let clips = if env.snap.selection.clips().contains(clip) {
                        if !env.snap.selection.ranges.is_empty() {
                            out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
                                SelectionSet {
                                    ranges: Some(Vec::new()),
                                    ..SelectionSet::default()
                                },
                            )));
                        }
                        env.snap.selection.clips().to_vec()
                    } else {
                        vec![clip]
                    };
                    Gesture::Slide {
                        room: bridge::ask().slide_room(
                            p,
                            sheet_id,
                            &clips,
                            !self.linked_selection(env.page),
                        ),
                        clip,
                        clips,
                    }
                }
                Hit::Clip(id) => {
                    let mut clips = if env.snap.selection.clips().contains(id) {
                        if !env.snap.selection.ranges.is_empty() {
                            out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
                                SelectionSet {
                                    ranges: Some(Vec::new()),
                                    ..SelectionSet::default()
                                },
                            )));
                        }
                        env.snap.selection.clips().to_vec()
                    } else {
                        out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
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
                    let gap = env.page == Page::Edit;
                    let least = match self.linked_selection(env.page) {
                        true => LeastStart::of(p, sheet_id, &clips, start, gap),
                        false => LeastStart::default(),
                    };
                    let Some(from) = track.or_else(|| track_of_clip(p, sheet_id, id)) else {
                        return out;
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
        self.start_gesture(gesture, press, upper, &mut out);
        out
    }

    fn start_gesture(&mut self, gesture: Gesture, press: Pos2, upper: bool, out: &mut DragOut) {
        vidcut_log::debug!("gesture {gesture:?}");
        out.show_timeline = true;
        self.snap_flipped = false;
        self.ripple_flipped = false;
        self.scrub_sent = None;
        self.drag = Some(ActiveDrag::new(Drag::new(gesture, press), upper));
    }

    #[allow(clippy::too_many_arguments)]
    fn volume_gesture(
        &self,
        env: &DragEnv<'_>,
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
        let clips = if env.snap.selection.clips().contains(clip) {
            env.snap
                .selection
                .clips()
                .iter()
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

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn elastic_on(
        &self,
        page: Page,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
        upper: bool,
    ) -> Option<(ClipId, geometry::OnElastic)> {
        if upper || page != Page::Audio {
            return None;
        }
        let r = rows.at(pos.y)?;
        let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
        geometry::elastic_target(t, scale, &r.rect, pos, self.elastic_clip(p))
    }

    pub(crate) fn show_elastic(
        &mut self,
        project: Option<&Project>,
        clip: Option<ClipId>,
    ) -> Result<(), String> {
        let p = project.ok_or("Open a project first")?;
        if let Some(id) = clip {
            let c = p
                .clip(&p.open_sheet(), id)
                .ok_or_else(|| format!("there is no clip {id}"))?;
            if !geometry::elastic(&c) {
                return Err(format!("{id} has Elastic Wave off"));
            }
        }
        self.elastic_view = p.open_id().zip(clip);
        Ok(())
    }

    pub(crate) fn clear_timing_dialog(&mut self, ctx: &egui::Context) -> Option<Request> {
        let clips = self.clear_timing.clone()?;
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
            self.clear_timing = None;
            if clear {
                return Some(Request::Edit(EditCommand::SpeedClear {
                    clips: OneOrMany::Many(clips.into_iter().map(ClipRef::Id).collect()),
                }));
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fade_on(
        &self,
        page: Page,
        p: &Project,
        sheet_id: &SheetId,
        rows: &Rows,
        scale: &Scale,
        pos: Pos2,
        upper: bool,
    ) -> Option<(ClipId, geometry::OnFade)> {
        if upper || !matches!(page, Page::Audio | Page::Edit) {
            return None;
        }
        let r = rows.at(pos.y)?;
        let t = p.tracks(sheet_id).by_id(r.track.track()?)?;
        geometry::fade_target(t, scale, &r.rect, pos)
    }

    fn edits_gesture(
        &mut self,
        env: &DragEnv<'_>,
        p: &Project,
        sheet_id: &SheetId,
        what: &Hit,
        command: bool,
    ) -> Option<Gesture> {
        let hit = hit_edit(p, sheet_id, what)?;
        let edits = self.selected_edits();
        if edits.len() < 2 {
            return None;
        }
        let lead =
            (edits.iter().copied()).find(|e| e.same(&hit) && gap_side(p, sheet_id, e).is_none());
        let Some(lead) = lead else {
            self.set_edit(None);
            return None;
        };
        let alone = !self.linked_selection(env.page);
        let ripple = self.trim_ripple_on(env.page);
        let plan = edits::Plan::new(p, sheet_id, &edits, lead, alone, ripple);
        let clips = plan.map_or_else(|_| Vec::new(), |x| x.clips(p, sheet_id));
        let each = command && (env.page == Page::Edit).then_some(self.tool) == Some(EditTool::Trim);
        Some(Gesture::Edits {
            edits,
            lead,
            clips,
            each,
        })
    }

    fn click_edit(
        &mut self,
        env: &DragEnv<'_>,
        p: &Project,
        sheet_id: &SheetId,
        e: EditSel,
        mods: egui::Modifiers,
        out: &mut DragOut,
    ) {
        if !env.snap.selection.clips().is_empty() || !env.snap.selection.ranges.is_empty() {
            out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
                SelectionSet {
                    clips: Some(OneOrMany::Many(Vec::new())),
                    ranges: Some(Vec::new()),
                    ..SelectionSet::default()
                },
            )));
        }
        let held = self.selected_edits().contains(&e);
        if mods.command {
            self.toggle_edit(e);
        } else if mods.shift || !held {
            self.set_edit(Some(e));
        }
        if !self.linked_selection(env.page) {
            return;
        }
        let mates = linked_gaps(p, sheet_id, &e);
        if self.edit == Some(e) {
            let held = self.selected_edits();
            let new = mates.into_iter().filter(|m| !held.contains(m));
            self.edits.extend(new);
        } else if mods.command {
            self.edits.retain(|x| !mates.contains(x));
        }
    }

    pub(crate) fn run_empty_pane_drag(
        &mut self,
        env: &DragEnv<'_>,
        ui: &egui::Ui,
        slots: &DragUi<'_>,
    ) -> DragOut {
        let mut out = DragOut::default();
        let _ = self.run_non_timeline_drag(env, ui, slots, true, &mut out);
        out
    }

    fn run_non_timeline_drag(
        &mut self,
        env: &DragEnv<'_>,
        ui: &egui::Ui,
        slots: &DragUi<'_>,
        clear_on_release: bool,
        out: &mut DragOut,
    ) -> bool {
        let Some(mut d) = self.drag.take() else {
            return true;
        };
        let fresh = std::mem::take(&mut d.just_started);
        let (n, flip_ripple) = (env.keys.snapping, env.keys.flip_ripple);
        let (pos, released, escape) = ui.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.any_released(),
                i.key_pressed(Key::Escape),
            )
        });
        if escape {
            self.snap_flipped = false;
            self.ripple_flipped = false;
            if let Some(f) = self.scrub_sent.take() {
                out.seek.push((f, false));
            }
            return true;
        }
        if !fresh && n {
            self.snap_flipped = !self.snap_flipped;
        }
        if !fresh
            && flip_ripple
            && matches!(
                d.drag.gesture,
                Gesture::Trim { .. } | Gesture::RateStretch { .. }
            )
        {
            self.ripple_flipped = !self.ripple_flipped;
        }
        let Some(pos) = pos else {
            if clear_on_release && released {
                self.snap_flipped = false;
                self.ripple_flipped = false;
            } else {
                self.drag = Some(d);
            }
            return true;
        };
        if let Gesture::Bin { path } = &d.drag.gesture {
            let path = path.clone();
            if released {
                if let Some(to) = (slots.hit_bin_rename)(&path, pos) {
                    out.send_one(Request::Media(MediaCommand::BinsRename { path, to }));
                }
                self.snap_flipped = false;
                self.ripple_flipped = false;
            } else {
                self.drag = Some(d);
                repaint_in(ui.ctx(), HELD_FRAME);
            }
            return true;
        }
        if released
            && let Gesture::Media { media, .. } | Gesture::Subtitles { media, .. } = &d.drag.gesture
            && let Some(bin) = (slots.hit_bin_target)(pos)
        {
            let ids = if env.snap.selection.media.contains(media) {
                env.snap.selection.media.clone()
            } else {
                vec![*media]
            };
            out.send_one(Request::Media(MediaCommand::MediaMove {
                media: OneOrMany::Many(ids.into_iter().map(PoolItemId::Media).collect()),
                bin,
            }));
            self.snap_flipped = false;
            return true;
        }
        if released
            && d.drag.from_source_clip
            && (slots.hit_over_bins)(pos)
            && let Gesture::Media { media, range, .. } = &d.drag.gesture
        {
            out.ask_subclip = Some((*media, *range));
            self.snap_flipped = false;
            return true;
        }
        if released && !d.drag.from_source_clip && (slots.hit_over_source)(pos) {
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
                out.send_one(Request::Window(WindowCommand::ViewerLoad(params)));
                self.snap_flipped = false;
                return true;
            }
        }
        if clear_on_release {
            if released {
                self.snap_flipped = false;
            } else {
                self.drag = Some(d);
                repaint_in(ui.ctx(), HELD_FRAME);
            }
            return true;
        }
        self.drag = Some(d);
        false
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_drag(
        &mut self,
        env: &DragEnv<'_>,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        p: &Arc<Project>,
        layout: &Layout,
        now: Instant,
        slots: &DragUi<'_>,
    ) -> DragOut {
        let mut out = DragOut::default();
        if self.run_non_timeline_drag(env, ui, slots, false, &mut out) {
            return out;
        }
        let Some(mut d) = self.drag.take() else {
            return out;
        };
        let (pos, released) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_released()));
        let Some(pos) = pos else {
            self.drag = Some(d);
            return out;
        };
        if released
            && let Some(src) =
                crate::panels::timeline::gesture::overlay_drag(&d.drag.gesture).map(|o| o.source())
            && let Some(clip) = self.take_drop(pos)
        {
            out.send_one(Request::Edit(EditCommand::TakeAdd(TakeAdd {
                media: src.media,
                compound: src.compound,
                timeline: src.timeline,
                range: src.range,
                ..TakeAdd::new(ClipRef::Id(clip))
            })));
            self.snap_flipped = false;
            return out;
        }
        if let Gesture::Move {
            clips,
            from,
            grab,
            start,
            len,
            ..
        } = &d.drag.gesture
            && {
                let (hit, s_out) = self.cross_pane_drop_from_active(
                    p,
                    sheet_id,
                    clips,
                    *from,
                    ((*grab - *start as f64).max(0.0), *len),
                    (pos, released),
                    env.stacked_active,
                    env.playheads,
                );
                if hit {
                    out.cross_pane_drop = Some(s_out);
                }
                hit
            }
        {
            if released {
                self.snap_flipped = false;
                return out;
            }
            d.preview = Preview::default();
            self.drag = Some(d);
            repaint_in(ui.ctx(), HELD_FRAME);
            return out;
        }
        if let Some(drag) = crate::panels::timeline::gesture::overlay_drag(&d.drag.gesture)
            && let Some(item) = (slots.hit_overlay_item)(pos, drag)
        {
            if released {
                out.overlay_drop = Some((item, drag));
                self.snap_flipped = false;
                return out;
            }
            d.preview = Preview::default();
            self.drag = Some(d);
            repaint_in(ui.ctx(), HELD_FRAME);
            return out;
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
        let fixed = !d.upper && self.options.fixed_playhead;
        d.snap.playhead = (!fixed && !scrubbing).then_some(env.snap.timeline.position);
        d.drag.fine = ui.input(|i| i.modifiers.shift);
        d.drag.keys = ui.input(|i| i.modifiers);
        d.drag.ripple_flipped = self.ripple_flipped;
        d.drag
            .selected_ranges
            .clone_from(&env.snap.selection.ranges);
        let (preview, request) = {
            let ctx = self.ctx_for(env, p, d.upper, layout, Some(&d.snap));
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
            && self.scrub_sent != Some(f)
        {
            self.scrub_sent = Some(f);
            out.seek.push((f, !released));
        }
        if released {
            if let Some(r) = request {
                match &r {
                    Request::Edit(EditCommand::EditDissolve(p))
                        if matches!(p.transition, PictureTransition::SmoothCut { .. }) =>
                    {
                        out.send_asking.push(r);
                    }
                    Request::Edit(EditCommand::EditTransition(p))
                        if matches!(p.transition, Some(PictureTransition::SmoothCut { .. })) =>
                    {
                        out.send_asking.push(r);
                    }
                    _ => out.send_drag.push(r),
                }
                if (d.preview.gains.is_some()
                    || d.preview.fades.is_some()
                    || !d.preview.trims.is_empty())
                    && let Some(q) = drag_moved_with(sheet_id, &mut self.drag_cache, p, &d.preview)
                {
                    self.trim_sent_shared(env.project, q);
                }
                self.drag_cache = None;
                if let Some(g) = d.preview.gains.as_ref().filter(|g| !g.picked.is_empty()) {
                    self.keys.clone_from(&g.picked);
                }
            }
            if scrubbing && let Some(f) = self.scrub_sent.take() {
                out.seek.push((f, false));
            }
            if matches!(d.drag.gesture, Gesture::Edits { .. }) {
                self.set_edit(None);
            }
            if let (Some(found), Gesture::Marquee { additive, .. }) =
                (d.preview.edits.clone(), &d.drag.gesture)
            {
                let dout =
                    self.marquee_edits(&self.dialogs_env_from(env), sheet_id, found, *additive);
                out.absorb_dialogs(dout);
            }
            self.snap_flipped = false;
            self.ripple_flipped = false;
            return out;
        }
        self.drag = Some(d);
        repaint_in(ui.ctx(), HELD_FRAME);
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn wheel(
        &mut self,
        env: &DragEnv<'_>,
        ui: &egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        layout: &Layout,
        now: Instant,
    ) -> Option<(i64, bool)> {
        if !resp.hovered() || self.drag.is_some() {
            return None;
        }
        if !upper
            && self.height_wheel(
                ui,
                p,
                super::view::shown_key(p),
                sheet_id,
                layout,
                env.page == Page::Edit,
                env.layout_locked,
            )
        {
            return None;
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
            let o = &mut self.options;
            o.ppf = (o.ppf * f64::from(zoom)).clamp(*ZOOM.start(), *ZOOM.end());
            self.zoomed = Some(now);
            return None;
        }
        if scroll.x == 0.0 {
            return None;
        }
        if !upper && !self.options.fixed_playhead {
            self.scroll = (self.scroll - f64::from(scroll.x) / layout.lower_scale.ppf).max(0.0);
            return None;
        }
        let ppf = if upper {
            layout.upper_scale.ppf
        } else {
            layout.lower_scale.ppf
        };
        let from = self.swipe.map_or(
            self.drawn_playhead(env.snap.timeline.position) as f64,
            |(f, _)| f,
        );
        let to = swipe(from, scroll.x, ppf, !upper, p.end(sheet_id));
        self.swipe = Some((to, now));
        (to.round() != from.round()).then_some((to.round() as i64, true))
    }

    pub(crate) fn end_swipe(&mut self, ctx: &egui::Context, now: Instant) -> Option<(i64, bool)> {
        const QUIET: Duration = Duration::from_millis(300);
        let (frame, last) = self.swipe?;
        if now.duration_since(last) < QUIET {
            ctx.request_repaint_after(QUIET);
            return None;
        }
        self.swipe = None;
        Some((frame.round() as i64, false))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn clicks(
        &mut self,
        env: &DragEnv<'_>,
        ui: &mut egui::Ui,
        resp: &egui::Response,
        p: &Project,
        sheet_id: &SheetId,
        upper: bool,
        layout: &Layout,
        slots: &mut DragUi<'_>,
    ) -> DragOut {
        let mut out = DragOut::default();
        let (ruler, rows, scale) = if upper {
            (layout.upper_ruler, &layout.upper, layout.upper_scale)
        } else {
            (layout.lower_ruler, &layout.lower, layout.lower_scale)
        };
        let keys = self.keys.clone();
        let volume = env.page != Page::Cut;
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
            self.ruler_menu = None;
            self.range_menu = None;
            self.elastic_key = resp
                .interact_pointer_pos()
                .and_then(|pos| self.elastic_on(env.page, p, sheet_id, rows, &scale, pos, upper))
                .and_then(|(clip, on)| match on {
                    geometry::OnElastic::Key(at) => Some((clip, at)),
                    _ => None,
                });
        }
        if resp.secondary_clicked()
            && self.elastic_key.is_none()
            && let Some((clip, f)) = key_hit
        {
            if !self.keys.contains(&(clip, f)) {
                self.keys = vec![(clip, f)];
            }
            self.key_menu = Some((upper, clip, f));
            self.clip_menu = None;
            self.transition_menu = None;
            self.cue_menu = None;
        } else if resp.secondary_clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && ruler.expand2(vec2(0.0, 2.0)).contains(pos)
        {
            let marked =
                p.marks(sheet_id).mark_in.is_some() || p.marks(sheet_id).mark_out.is_some();
            self.ruler_menu = marked.then_some(upper);
            self.key_menu = None;
            self.clip_menu = None;
            self.transition_menu = None;
            self.cue_menu = None;
        } else if resp.secondary_clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && !{
                let (hit, cout) = self.cue_secondary(
                    &self.cues_env_from(env),
                    p,
                    sheet_id,
                    rows,
                    &scale,
                    pos,
                    upper,
                );
                out.absorb_cues(cout);
                hit
            }
        {
            self.key_menu = None;
            self.cue_menu = None;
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
                let dout = self.select_transition(&self.dialogs_env_from(env), track, at);
                out.absorb_dialogs(dout);
                self.transition_menu = Some(upper);
                self.clip_menu = None;
            } else {
                self.transition_menu = None;
                let id = match hit_rows(p, sheet_id, rows, &scale, pos).1 {
                    Hit::Clip(id) | Hit::Slip(id) | Hit::Edge(id, _) => Some(id),
                    _ => None,
                };
                if let Some(id) = id
                    && !env.snap.selection.clips().contains(id)
                {
                    out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
                        SelectionSet {
                            clips: Some(OneOrMany::One(ClipRef::Id(id))),
                            cues: Some(OneOrMany::Many(Vec::new())),
                            ..SelectionSet::default()
                        },
                    )));
                }
                self.clip_menu = id.map(|id| (upper, id));
                if self.clip_menu.is_none() && !env.snap.selection.ranges.is_empty() {
                    self.range_menu = Some(upper);
                }
            }
        }
        if self.range_menu == Some(upper)
            && resp
                .context_menu(|ui| {
                    let mout = self.range_menu(&self.menus_env_from(env, slots.multicam_env), ui);
                    out.absorb_menus(mout);
                })
                .is_none()
        {
            self.range_menu = None;
        }
        if self.ruler_menu == Some(upper)
            && resp
                .context_menu(|ui| self.ruler_menu(env, ui, slots, &mut out))
                .is_none()
        {
            self.ruler_menu = None;
        }
        if self.transition_menu == Some(upper)
            && resp
                .context_menu(|ui| {
                    if let Some(req) = self.transition_menu(env.project, sheet_id, ui) {
                        out.send_one(req);
                    }
                })
                .is_none()
        {
            self.transition_menu = None;
        }
        if let Some((on_upper, clip, f)) = self.key_menu
            && on_upper == upper
            && resp
                .context_menu(|ui| self.key_menu(env, ui, p, sheet_id, clip, f, &mut out))
                .is_none()
        {
            self.key_menu = None;
        }
        if let Some((on_upper, id)) = self.clip_menu
            && on_upper == upper
        {
            let shown = p.clip(sheet_id, id).map(Timed::cloned).and_then(|c| {
                resp.context_menu(|ui| {
                    let mout = self.clip_menu(
                        &self.menus_env_from(env, slots.multicam_env),
                        sheet_id,
                        ui,
                        c.view(),
                        slots.clip_menu_ui,
                    );
                    out.absorb_menus(mout);
                })
            });
            if shown.is_none() {
                self.clip_menu = None;
            }
        }
        let cout = self.cue_menus(&self.cues_env_from(env), resp, p, sheet_id, upper);
        out.absorb_cues(cout);
        let Some(pos) = resp.interact_pointer_pos() else {
            return out;
        };
        let mods = ui.input(|i| i.modifiers);
        let on_ruler = ruler.expand2(vec2(0.0, 2.0)).contains(pos);
        if !on_ruler {
            let (hit, cout) = self.cue_click(
                &self.cues_env_from(env),
                resp,
                p,
                sheet_id,
                (rows, &scale),
                pos,
                upper,
                mods,
            );
            out.absorb_cues(cout);
            if hit {
                return out;
            }
        }
        if !on_ruler
            && resp.clicked()
            && self.options.speed_keyframes
            && let Some((clip, l)) = geometry::speed_label_at(p, sheet_id, rows, &scale, pos)
                .filter(|(_, l)| l.speed > 0.0)
        {
            self.section_list = Some(SectionSpeed {
                clip,
                at: l.at,
                percent: l.speed * 100.0,
                anchor: l.rect,
            });
            return out;
        }
        if !on_ruler
            && resp.clicked()
            && let Some((clip, on)) =
                self.elastic_on(env.page, p, sheet_id, rows, &scale, pos, upper)
        {
            match on {
                geometry::OnElastic::Close => {
                    self.elastic_view = None;
                    return out;
                }
                geometry::OnElastic::Clip(at) if mods.command => {
                    out.send_one(Request::Picture(PictureCommand::KeyframesAdd(
                        KeyframesAdd {
                            param: KeyParam::Speed,
                            at: Some(TimeSpec::Frames(at)),
                            ..KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(clip))))
                        },
                    )));
                    return out;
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
                .fade_on(env.page, p, sheet_id, rows, &scale, pos, upper)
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
                    out.send_one(Request::Edit(EditCommand::ClipSet(clip_set)));
                }
            } else if on_ruler {
                if let Some(k) = p
                    .markers(sheet_id)
                    .iter()
                    .find(|k| (scale.xf(k.at) - pos.x).abs() <= 5.0)
                {
                    self.open_marker(k.id, p, sheet_id);
                }
            } else if let Some((track, at)) = faded {
                let dout = self.select_transition(&self.dialogs_env_from(env), track, at);
                out.absorb_dialogs(dout);
                out.open_inspector = true;
            } else if let Hit::Clip(id) | Hit::Slip(id) = what
                && p.clip(sheet_id, id).is_some_and(|c| c.title().is_some())
            {
                out.open_title = Some(id);
            } else if let Hit::Roll { outgoing, .. } | Hit::Edge(outgoing, Edge::Tail) = what
                && let Some(c) = p.clip(sheet_id, outgoing)
                && let Some(track) = track_of_clip(p, sheet_id, outgoing)
            {
                let dout = self.open_trim_editor(c.end(), track);
                out.absorb_dialogs(dout);
            } else if let Hit::Clip(id) | Hit::Slip(id) = what
                && env.page == Page::Edit
                && let Some(c) = p
                    .clip(sheet_id, id)
                    .filter(|c| c.takes.is_some() && c.speed.is_none())
                && let Some(row) = rows.at(pos.y)
                && on_badge(&c, &row.rect, pos, scale.xf(c.start))
            {
                let c = c.clip.clone();
                if let Some(req) = self.open_takes(&c) {
                    out.send_one(req);
                }
            } else if let Hit::Clip(id) | Hit::Slip(id) = what
                && env.page == Page::Edit
                && ui.input(|i| i.modifiers.alt)
                && p.clip(sheet_id, id)
                    .is_some_and(|c| c.compound().is_some() || !c.is_generator())
            {
                out.send_one(Request::Window(WindowCommand::ViewerMatchFrame {
                    clip: Some(ClipRef::Id(id)),
                    viewer: None,
                    inner: false,
                }));
            } else if let Hit::Clip(id) | Hit::Slip(id) = what
                && env.page == Page::Edit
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
                out.send_one(Request::Window(WindowCommand::ViewerLoad(ViewerLoad {
                    clip: Some(ClipRef::Id(id)),
                    ..ViewerLoad::default()
                })));
            }
            return out;
        }
        if resp.clicked() {
            out.show_timeline = true;
            if on_ruler {
                let f = scale.under(pos.x).clamp(0, p.end(sheet_id));
                if upper || !self.options.fixed_playhead {
                    out.seek.push((f, false));
                }
                return out;
            }
            self.transition = None;
            if let Some((track, at)) = faded {
                let dout = self.select_transition(&self.dialogs_env_from(env), track, at);
                out.absorb_dialogs(dout);
                return out;
            }
            match on_volume(pos) {
                Some((clip, geometry::OnVolume::Line)) if mods.alt => {
                    self.add_key(p, sheet_id, clip, scale.under(pos.x), &mut out);
                    return out;
                }
                Some((clip, geometry::OnVolume::Key(f))) => {
                    self.click_key(p, sheet_id, clip, f, mods);
                    return out;
                }
                Some((_, geometry::OnVolume::Handle(..))) => return out,
                _ => self.keys.clear(),
            }
            if (env.page == Page::Edit).then_some(self.tool) == Some(EditTool::Blade)
                && let Hit::Clip(id) | Hit::Slip(id) | Hit::Edge(id, _) = what
            {
                if let Some(at) = blade_at(
                    p,
                    sheet_id,
                    id,
                    &scale,
                    pos.x,
                    self.snapping().then_some(env.snap.timeline.position),
                ) {
                    out.send_one(Request::Edit(EditCommand::EditSplit {
                        at: OneOrMany::One(TimeSpec::Frames(at)),
                        clips: vec![ClipRef::Id(id)],
                        alone: false,
                    }));
                    if let Some(hold) = &mut self.tool_hold {
                        hold.acted = true;
                    }
                }
                return out;
            }
            let open = matches!(what, Hit::Empty | Hit::AudioEdit { .. });
            let gap = (self.edit_tool_on(env.page) == Some(EditTool::Trim) && !upper && open)
                .then(|| hit_gap(p, sheet_id, rows, &scale, pos))
                .flatten();
            match what {
                _ if let Some(e) = gap => {
                    self.click_edit(env, p, sheet_id, e, mods, &mut out);
                }
                Hit::Clip(id) | Hit::Slip(id) => {
                    let mout = self.click_clip(
                        &self.menus_env_from(env, slots.multicam_env),
                        id,
                        mods,
                        p,
                        sheet_id,
                    );
                    out.absorb_menus(mout);
                }
                Hit::Edge(..) | Hit::Roll { .. } | Hit::AudioEdit { .. } => {
                    if let Some(e) = hit_edit(p, sheet_id, &what) {
                        self.click_edit(env, p, sheet_id, e, mods, &mut out);
                    }
                }
                Hit::Empty => {
                    if !mods.command {
                        self.set_edit(None);
                        out.send_one(Request::Timeline(TimelineCommand::SelectionSet(
                            SelectionSet {
                                clips: Some(OneOrMany::Many(Vec::new())),
                                cues: Some(OneOrMany::Many(Vec::new())),
                                ranges: Some(Vec::new()),
                                ..SelectionSet::default()
                            },
                        )));
                        if !upper {
                            self.gap = Self::gap_under(env.page, p, sheet_id, rows, &scale, pos);
                        }
                    }
                    if upper {
                        out.seek
                            .push((scale.under(pos.x).clamp(0, p.end(sheet_id)), false));
                    }
                }
            }
        }
        out
    }

    fn add_key(
        &mut self,
        p: &Project,
        sheet_id: &SheetId,
        clip: ClipId,
        at: i64,
        out: &mut DragOut,
    ) {
        let Some(c) = p.clip(sheet_id, clip).filter(|c| c.sounds_at(at)) else {
            return;
        };
        out.send_one(Request::Picture(PictureCommand::KeyframesAdd(
            KeyframesAdd {
                at: Some(TimeSpec::Frames(at)),
                ..KeyframesAdd::new(OneOrMany::One(HolderRef::Clip(ClipRef::Id(clip))))
            },
        )));
        self.keys = vec![(clip, c.content_at(at))];
    }

    fn line_keys(&self, page: Page, p: &Project, sheet_id: &SheetId) -> Option<(ClipId, Vec<i64>)> {
        let &(last, _) = self.keys.last()?;
        self.chosen_keys(page, p, sheet_id)
            .into_iter()
            .find(|(id, _)| *id == last)
    }

    pub(crate) fn copy_line_keys(
        &mut self,
        env: &DragEnv<'_>,
        sheet_id: &SheetId,
        cut: bool,
    ) -> (bool, DragOut) {
        let mut out = DragOut::default();
        let Some(p) = env.project else {
            return (false, out);
        };
        let Some((clip, frames)) = self.line_keys(env.page, p, sheet_id) else {
            return (false, out);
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
        out.send_one(Request::Picture(cmd));
        if cut {
            self.keys.retain(|(id, _)| *id != clip);
        }
        self.keys_copied = Some(clip);
        (true, out)
    }

    pub(crate) fn paste_line_keys(
        &mut self,
        env: &DragEnv<'_>,
        sheet_id: &SheetId,
    ) -> (bool, DragOut) {
        let mut out = DragOut::default();
        let Some(from) = self.keys_copied else {
            return (false, out);
        };
        if env.snap.key_clipboard == 0 || env.page == Page::Cut {
            return (false, out);
        }
        let Some(p) = env.project else {
            return (false, out);
        };
        let clip = match self.line_keys(env.page, p, sheet_id) {
            Some((clip, _)) => clip,
            None if p.clip(sheet_id, from).is_some() => from,
            None => return (false, out),
        };
        out.send_one(Request::Picture(PictureCommand::KeyframesPaste {
            clips: OneOrMany::One(HolderRef::Clip(ClipRef::Id(clip))),
            at: None,
            keyframes: None,
            fps: None,
        }));
        (true, out)
    }

    fn chosen_keys(&self, page: Page, p: &Project, sheet_id: &SheetId) -> Vec<(ClipId, Vec<i64>)> {
        let mut out: Vec<(ClipId, Vec<i64>)> = Vec::new();
        for &(id, f) in self.keys.iter().filter(|_| page != Page::Cut) {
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

    pub(crate) fn delete_keys(&mut self, env: &DragEnv<'_>, sheet_id: &SheetId) -> (bool, DragOut) {
        let mut out = DragOut::default();
        let Some(p) = env.project else {
            return (false, out);
        };
        let chosen = self.chosen_keys(env.page, p, sheet_id);
        self.keys.clear();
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
            return (false, out);
        }
        out.send_many(commands, None);
        (true, out)
    }

    fn ruler_menu(
        &self,
        env: &DragEnv<'_>,
        ui: &mut egui::Ui,
        slots: &mut DragUi<'_>,
        out: &mut DragOut,
    ) {
        (slots.mark_split_menu)(ui, env.snap.timeline.position);
        if ui.button("Convert In and Out to Compound Clip…").clicked() {
            out.ask_compound_marks = true;
            ui.close();
        }
        if ui.button("Create Compound Clip…").clicked() {
            out.ask_compound_pool = true;
            ui.close();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn key_menu(
        &mut self,
        env: &DragEnv<'_>,
        ui: &mut egui::Ui,
        p: &Project,
        sheet_id: &SheetId,
        clip: ClipId,
        frame: i64,
        out: &mut DragOut,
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
                    .chosen_keys(env.page, p, sheet_id)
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
                out.send_many(commands, None);
                ui.close();
            }
        }
        ui.separator();
        if ui.button("Delete Keyframes").clicked() {
            let (_, dout) = self.delete_keys(env, sheet_id);
            out.send.extend(dout.send);
            ui.close();
        }
    }

    pub(crate) fn step_keys(
        &self,
        env: &DragEnv<'_>,
        sheet_id: &SheetId,
        dir: i64,
    ) -> Option<(i64, bool)> {
        let p = env.shown?;
        let at = self.drawn_playhead(env.snap.timeline.position);
        let owned;
        let times: &[i64] = match env.grade_key_times {
            Some(t) => t,
            None => {
                let mut t: Vec<i64> = (env.snap.selection.clips().iter())
                    .filter(|_| env.page != Page::Cut)
                    .filter_map(|id| p.clip(sheet_id, id))
                    .flat_map(|c| {
                        let keys = c.audio.as_ref().map_or(&[][..], |a| &a.gain_keys[..]);
                        keys.iter()
                            .map(|k| c.key_time(k.frame).round() as i64)
                            .filter(|t| (c.start..c.end()).contains(t))
                            .collect::<Vec<_>>()
                    })
                    .collect();
                t.sort_unstable();
                t.dedup();
                owned = t;
                &owned
            }
        };
        let to = if dir < 0 {
            times.iter().rev().find(|&&t| t < at)
        } else {
            times.iter().find(|&&t| t > at)
        };
        to.map(|&to| (to, false))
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

    pub(super) fn view_elastic(&mut self, p: &Project, clip: Option<ClipId>) {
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
