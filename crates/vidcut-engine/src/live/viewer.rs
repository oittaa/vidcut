use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use vidcut_base::{Error, Result};
use vidcut_commands::{
    ClipRef, CueRef, EditCommand, Envelope, GeneratorSettings, MediaCommand, OneOrMany,
    ProjectCommand, Request, Response, TimecodeDisplay, TimelineCommand, TrimEdge, ViewerMode,
};
use vidcut_edit::editor::{
    compound_context, media_context, resolve_any_clip, resolve_clip, resolve_cue, source_context,
};
use vidcut_edit::ops::match_frame::{self, Opens};
use vidcut_plan::render;
use vidcut_project::image::Image;
use vidcut_project::model::{
    ClipId, Generator, GeneratorKind, Marks, MediaId, Played, StillId, TimelineId,
};
use vidcut_project::time::{DurationSpec, Rational, TimeContext, TimeSpec, format_timecode};
use vidcut_system::threads::Work;

use super::helpers::*;
use super::player;
use super::*;
use vidcut_project::lookup;
use vidcut_project::lookup::filmstrip;
use vidcut_project::model::Edge;

impl Live {
    pub(super) fn refresh_source(&mut self) -> Option<u64> {
        let sheet_id = &self.sheet();
        let project = match self.project_snap.as_ref() {
            Some(s) => s.project.clone(),
            None => Arc::new(self.project.as_ref()?.project().clone()),
        };
        let p = &*project;
        self.workspace.normalize_pool_bin(p);
        let pool_same = self.workspace.source_cache_matches(p);
        let all = (!pool_same || self.workspace.last_source() == ViewerMode::SourceTape)
            .then(|| self.workspace.pool().media(p));
        if !pool_same {
            let list = all.as_deref().unwrap_or(&[]);
            let tape = render::tape(p, list).map(|(_, e)| e).unwrap_or_default();
            let grid = vidcut_edit::multicam::source_grid(p, list);
            self.workspace
                .store_source_cache(project.clone(), tape, grid);
        }
        let grid = self.workspace.source_grid().clone();
        self.workspace.sync_multi_bin();
        self.workspace
            .refresh_generator_frames(lookup::titles::default_length(p));
        let Some(want) = self.workspace.desired_source_content() else {
            self.stash_source_position();
            self.workspace.clear_source_timeline();
            self.workspace.set_source_content(None);
            self.playback.set_source_subtitles(None);
            self.playback.unload(SOURCE);
            return None;
        };
        if !matches!(
            want,
            SourceContent::TimelineClip(_) | SourceContent::TimelineNestedClip(_)
        ) {
            self.workspace.clear_source_timeline();
        }
        if matches!(want, SourceContent::Multi(_)) {
            self.workspace.ensure_multi_media();
        }
        let made = match &want {
            SourceContent::Tape => render::tape(p, all.as_deref().unwrap_or(&[])),
            SourceContent::Clip(m) | SourceContent::TimelineClip(m) => render::clip_tape(p, *m),
            SourceContent::Multi(_) => self
                .workspace
                .source_media()
                .and_then(|m| grid.camera_of(m))
                .ok_or_else(|| Error::invalid("This bin has no video files"))
                .and_then(|c| render::camera_tape(p, c, grid.frames)),
            SourceContent::Generator => self
                .workspace
                .source_generator()
                .ok_or_else(|| Error::invalid("no generator is open"))
                .and_then(|g| render::generator_tape(p, sheet_id, &g.generator, 0, g.frames))
                .map(|plan| (plan, Vec::new())),
            SourceContent::Compound(k) => {
                crate::tapes::compound_tape(p, *k).map(|plan| (plan, Vec::new()))
            }
            SourceContent::Timeline(id) | SourceContent::TimelineNestedClip(id) => {
                crate::tapes::timeline_tape(p, *id).map(|plan| (plan, Vec::new()))
            }
        };
        let Ok((mut plan, entries)) = made else {
            self.workspace.set_source_content(None);
            self.playback.set_source_subtitles(None);
            self.playback.unload(SOURCE);
            return None;
        };
        plan.fonts = crate::present_fonts(p);
        if matches!(want, SourceContent::Multi(_)) {
            self.workspace.set_multi_tape(entries);
        }
        let at = if self.workspace.source_content() == Some(&want) {
            None
        } else {
            self.stash_source_position();
            Some(self.workspace.source_position_for(&want))
        };
        let source_subs = match &want {
            SourceContent::Timeline(id) | SourceContent::TimelineNestedClip(id) => {
                vidcut_edit::ops::nested::shown_subtitles_of(p, *id)
                    .map(|(style, cues)| vidcut_project::playback::SubtitleView { style, cues })
            }
            _ => None,
        };
        self.playback.set_source_subtitles(source_subs);
        let plan = self.preview_plan(plan);
        self.workspace.set_source_content(Some(want));
        self.playback.load(SOURCE, plan, None, at)
    }

    pub(super) fn stash_source_position(&mut self) {
        self.workspace
            .stash_source_position(self.playback.position(SOURCE));
    }

    pub(super) fn sync_tape_selection(&mut self) {
        if self.workspace.viewer() != ViewerMode::SourceTape
            || self.workspace.source_content() != Some(&SourceContent::Tape)
        {
            self.workspace.clear_tape_media();
            return;
        }
        let under = tape_at(self.workspace.tape(), self.playback.position(SOURCE)).map(|e| e.media);
        if self.workspace.sync_tape_media(under) {
            self.dirty = true;
        }
    }

    pub(super) fn sync_camera(&mut self) {
        if self.workspace.viewer() != ViewerMode::MultiSource
            || !matches!(
                self.workspace.source_content(),
                Some(SourceContent::Multi(_))
            )
        {
            return;
        }
        let at = self.playback.position(SOURCE);
        let grid = self.workspace.source_grid().clone();
        let camera = self
            .workspace
            .source_media()
            .and_then(|m| grid.camera_of(m));
        let same = camera.and_then(|c| c.file_at(at));
        if same.is_none() && self.workspace.multi_alone() {
            return;
        }
        let Some(file) = same.or_else(|| grid.shown(at).next().map(|(.., f)| f)) else {
            return;
        };
        if !self.workspace.set_camera_media(file.media) {
            return;
        }
        self.dirty = true;
        if same.is_none() {
            self.refresh_source();
        }
    }

    pub(super) fn open_camera(&mut self) -> Result<()> {
        let Some(media) = self.workspace.source_media() else {
            return Ok(());
        };
        let tape = self
            .workspace
            .source_grid()
            .file_marks(media, self.workspace.multi_marks());
        let Some(p) = self.project.as_ref().map(|o| o.project()) else {
            return Ok(());
        };
        let Some(m) = p.media(media) else {
            return Ok(());
        };
        let want = Marks {
            mark_in: tape.mark_in.map(|i| p.clip_span(m, (i, i)).0),
            mark_out: tape.mark_out.map(|o| p.clip_span(m, (o - 1, o)).1),
            audio: None,
        };
        let have = m.marks.clone();
        if want == have {
            return Ok(());
        }
        let dropped = (want.mark_in.is_none() && have.mark_in.is_some())
            || (want.mark_out.is_none() && have.mark_out.is_some());
        if dropped {
            let clear = Request::Media(MediaCommand::MediaMarksClear {
                media: Some(media),
                compound: None,
                timeline: None,
                part: None,
            });
            self.edit(Envelope::new(clear), Origin::Session)?;
        }
        if !want.is_empty() {
            let set = Request::Media(MediaCommand::MediaMarksSet(
                vidcut_commands::MediaMarksSet {
                    media: Some(media),
                    mark_in: want.mark_in.map(TimeSpec::Frames),
                    out: want.mark_out.map(TimeSpec::Frames),
                    ..Default::default()
                },
            ));
            self.edit(Envelope::new(set), Origin::Session)?;
        }
        Ok(())
    }

    pub(super) fn viewer_marks_set(
        &mut self,
        mark_in: Option<&TimeSpec>,
        out: Option<&TimeSpec>,
        duration: Option<&DurationSpec>,
    ) -> Result<Response> {
        if !self.has_viewer_marks() {
            return Err(Error::usage(
                "viewer.marks.set goes with the Multi Source viewer, a generator, a timeline clip, a compound clip or a timeline",
            ));
        }
        if let Some(k) = self.open_compound() {
            let set = Request::Media(MediaCommand::MediaMarksSet(
                vidcut_commands::MediaMarksSet {
                    compound: Some(vidcut_commands::TimelineRef::Id(k)),
                    mark_in: mark_in.cloned(),
                    out: out.cloned(),
                    duration: duration.cloned(),
                    ..Default::default()
                },
            ));
            let mut done = self.edit(Envelope::new(set), Origin::Session)?;
            if let vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaMarksSet(m)) =
                done.result
            {
                done.result = vidcut_commands::Answer::Window(
                    vidcut_commands::WindowAnswer::ViewerMarksSet(Some(m)),
                );
            }
            return Ok(done);
        }
        if let Some(t) = self.open_source_timeline() {
            let set = Request::Media(MediaCommand::MediaMarksSet(
                vidcut_commands::MediaMarksSet {
                    timeline: Some(vidcut_commands::TimelineRef::Id(t)),
                    mark_in: mark_in.cloned(),
                    out: out.cloned(),
                    duration: duration.cloned(),
                    ..Default::default()
                },
            ));
            let mut done = self.edit(Envelope::new(set), Origin::Session)?;
            if let vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaMarksSet(m)) =
                done.result
            {
                done.result = vidcut_commands::Answer::Window(
                    vidcut_commands::WindowAnswer::ViewerMarksSet(Some(m)),
                );
            }
            return Ok(done);
        }
        let held = self.workspace.viewer_marks();
        let marks = self.wanted_marks(held, mark_in, out, duration)?;
        self.workspace.set_viewer_marks(marks.clone());
        self.sync_loop();
        self.dirty = true;
        Ok(Response {
            result: vidcut_commands::Answer::Window(vidcut_commands::WindowAnswer::ViewerMarksSet(
                Some(vidcut_commands::MediaMarksAnswer::from(&marks)),
            )),
            ..Response::default()
        })
    }

    pub(super) fn trim_timeline_clip(
        &mut self,
        t: &vidcut_bridge::TimelineSource,
        (mark_in, out, duration): (Option<&TimeSpec>, Option<&TimeSpec>, Option<&DurationSpec>),
        (ripple, slip, alone): (bool, bool, bool),
    ) -> Result<Response> {
        let sheet_id = &self.sheet();
        if slip && ripple {
            return Err(Error::usage("a slip takes no `ripple`"));
        }
        let held = t.marks.clone();
        let (head, tail) = if slip {
            let ctx = self.viewer_context()?;
            let (given, was) = match (mark_in, out, duration) {
                (Some(i), None, None) => (ctx.resolve(i)?, held.mark_in),
                (None, Some(o), None) => (ctx.resolve(o)?, held.mark_out),
                _ => return Err(Error::usage("a slip takes `in` or `out`")),
            };
            let by = given - was.unwrap_or(given);
            (held.mark_in.map(|i| i + by), None)
        } else {
            let marks = self.wanted_marks(held.clone(), mark_in, out, duration)?;
            (
                marks.mark_in.filter(|&i| Some(i) != held.mark_in),
                marks.mark_out.filter(|&o| Some(o) != held.mark_out),
            )
        };
        let p = self.project.as_ref().ok_or_else(no_project)?.project();
        let c = p
            .clip(sheet_id, t.clip)
            .ok_or_else(|| Error::not_found(format!("{} is no longer in the timeline", t.clip)))?;
        if c.speed.is_some() {
            return Err(Error::invalid(format!(
                "{} plays at another speed: trim it in the timeline",
                t.clip
            )));
        }
        let (lo, hi) = c.shown();
        let (head, tail) = if let Some(tid) = t.timeline {
            let k = p
                .played(tid)
                .ok_or_else(|| Error::not_found(format!("no timeline {tid}")))?;
            let to = |x: i64| vidcut_project::time::rescale(x, p.fps(), k.sheet().fps);
            let whole = Marks {
                mark_in: Some(to(lo)),
                mark_out: Some(to(hi)),
                audio: None,
            };
            if nested_timeline_marks(p, &c, k) != whole {
                return Err(Error::invalid(format!(
                    "{} is longer than the viewer: trim it in the timeline",
                    t.clip
                )));
            }
            let first_at = |f: i64| {
                let b = vidcut_project::time::rescale(f, k.sheet().fps, p.fps());
                (b - 2..=b + 2).find(|&x| to(x) >= f).unwrap_or(b)
            };
            (
                head.map(|i| first_at(i) - lo),
                tail.map(|o| first_at(o) - hi).filter(|&n| n != 0),
            )
        } else {
            let m = lookup::media_of(p, t.media)?;
            let (first, end) = p.clip_span(m, (lo, hi));
            let whole = Marks {
                mark_in: Some(first),
                mark_out: Some(end),
                audio: None,
            };
            if timeline_marks(p, &c, m) != whole {
                return Err(Error::invalid(format!(
                    "{} is longer than the viewer: trim it in the timeline",
                    t.clip
                )));
            }
            let first_at = |f: i64| {
                let k = p.on_timeline(m, (f, f)).0.0;
                (k - 2..=k + 2)
                    .find(|&k| p.clip_frame_at(m, k as f64) >= f)
                    .unwrap_or(k)
            };
            (
                head.map(|i| first_at(i) - lo),
                tail.map(|o| first_at(o) - hi).filter(|&n| n != 0),
            )
        };
        let parts: Vec<ClipId> = std::iter::once(t.clip)
            .chain(if alone {
                Vec::new()
            } else {
                p.tied(sheet_id, t.clip)
            })
            .collect();
        let free: Vec<ClipId> = parts
            .iter()
            .filter(|&&id| {
                p.find_clip(sheet_id, id)
                    .is_some_and(|(ti, _)| !p.tracks(sheet_id).at(ti).locked)
            })
            .copied()
            .collect();
        let (targets, alone) = if free.len() == parts.len() {
            (vec![t.clip], alone)
        } else {
            (free, true)
        };
        let reach = |edge| filmstrip::trim_reach(p, sheet_id, &targets, edge, alone, ripple);
        let stop = |by: Option<i64>, (least, most): (i64, i64)| {
            by.map(|n| n.clamp(least, most)).filter(|&n| n != 0)
        };
        let tail = stop(tail, reach(Edge::Tail));
        let (least, most) = match slip {
            true => filmstrip::slip_reach(p, sheet_id, &targets, alone),
            false => reach(Edge::Head),
        };
        let head = stop(head, (least, most + tail.unwrap_or(0)));
        let edges = [(Edge::Tail, tail), (Edge::Head, head)];
        let trim = |clip: ClipId, edge, n, with| {
            Request::Edit(EditCommand::EditTrim(vidcut_commands::EditTrim {
                by: Some(TimeSpec::Frames(n)),
                ripple: Some(ripple),
                alone,
                across: ripple,
                with,
                ..vidcut_commands::EditTrim::new(ClipRef::Id(clip), edge)
            }))
        };
        let mut commands: Vec<Request> = Vec::new();
        match (slip, ripple, targets.split_first()) {
            (true, ..) => commands.extend(targets.iter().filter_map(|clip| {
                head.map(|n| {
                    Request::Edit(EditCommand::EditSlip {
                        clip: ClipRef::Id(*clip),
                        by: TimeSpec::Frames(n),
                        alone,
                    })
                })
            })),
            (false, true, Some((clip, rest))) => {
                for &(edge, n) in &edges {
                    let with = rest.iter().map(|&c| TrimEdge {
                        clip: ClipRef::Id(c),
                        edge,
                    });
                    commands.extend(n.map(|n| trim(*clip, edge, n, with.collect())));
                }
            }
            _ => {
                for &clip in &targets {
                    let one = edges.iter().filter_map(|&(edge, n)| n.map(|n| (edge, n)));
                    commands.extend(one.map(|(edge, n)| trim(clip, edge, n, Vec::new())));
                }
            }
        }
        let request = match commands.len() {
            0 => {
                return Ok(Response {
                    result: vidcut_commands::Answer::Window(
                        vidcut_commands::WindowAnswer::ViewerMarksSet(Some(
                            vidcut_commands::MediaMarksAnswer::from(&held),
                        )),
                    ),
                    ..Response::default()
                });
            }
            1 => commands.remove(0),
            _ => Request::Project(ProjectCommand::Apply {
                commands,
                label: None,
            }),
        };
        let mut done = self.edit(Envelope::new(request), Origin::Session)?;
        let marks = self
            .workspace
            .source_timeline()
            .map(|t| vidcut_commands::MediaMarksAnswer::from(&t.marks));
        done.result =
            vidcut_commands::Answer::Window(vidcut_commands::WindowAnswer::ViewerMarksSet(marks));
        Ok(done)
    }

    pub(super) fn wanted_marks(
        &self,
        held: Marks,
        mark_in: Option<&TimeSpec>,
        out: Option<&TimeSpec>,
        duration: Option<&DurationSpec>,
    ) -> Result<Marks> {
        let ctx = self.viewer_context()?;
        let mut i = mark_in.map(|t| ctx.resolve(t)).transpose()?;
        let mut o = out.map(|t| ctx.resolve(t)).transpose()?;
        if let Some(d) = duration {
            (i, o) = vidcut_edit::editor::mark_duration(d, &ctx, i.or(held.mark_in), o, &held)?;
        }
        if i.is_none() && o.is_none() {
            return Err(Error::usage(
                "viewer.marks.set needs `in`, `out` or `duration`",
            ));
        }
        let mut marks = held;
        marks.mark_in = i.or(marks.mark_in);
        marks.mark_out = o.or(marks.mark_out);
        if let (Some(i), Some(o)) = (marks.mark_in, marks.mark_out)
            && i >= o
        {
            return Err(Error::invalid(format!("In ({i}) must be before Out ({o})")));
        }
        let end = ctx.end;
        if marks.mark_in.is_some_and(|i| i < 0 || i >= end)
            || marks.mark_out.is_some_and(|o| o < 1 || o > end)
        {
            return Err(Error::invalid(format!(
                "marks must be inside the viewer (0..{end} frames)"
            )));
        }
        Ok(marks)
    }

    pub(super) fn has_viewer_marks(&self) -> bool {
        self.workspace.viewer() == ViewerMode::MultiSource
            || (self.workspace.viewer() == ViewerMode::SourceClip
                && self.workspace.source_generator().is_some())
            || self.open_compound().is_some()
            || self.open_source_timeline().is_some()
            || self.open_timeline_clip().is_some()
    }

    pub(super) fn open_timeline_clip(&self) -> Option<&vidcut_bridge::TimelineSource> {
        self.workspace.open_timeline_clip()
    }

    pub(super) fn viewer_set(
        &mut self,
        mode: Option<ViewerMode>,
        display: Option<TimecodeDisplay>,
        reset_timer1: bool,
        paste: Option<String>,
        angle: Option<MediaId>,
        alone: Option<bool>,
    ) -> Step {
        let sheet_id = &self.sheet();
        if mode.is_none()
            && display.is_none()
            && !reset_timer1
            && paste.is_none()
            && angle.is_none()
            && alone.is_none()
        {
            return Step::Now(Err(Error::usage(
                "viewer.set needs mode, display, reset_timer1, paste, angle, alone, multicam, tracks, multicam_grid or multicam_page",
            )));
        }
        let viewer = mode.unwrap_or_else(|| self.workspace.viewer());
        let picks = angle.is_some() || alone.is_some();
        if picks && viewer != ViewerMode::MultiSource {
            return Step::Now(Err(Error::usage(
                "angle and alone go with the Multi Source viewer",
            )));
        }
        if viewer == ViewerMode::MultiSource
            && (picks || mode.is_some())
            && let Err(e) = self.pick_angle(angle)
        {
            return Step::Now(Err(e));
        }
        if viewer == ViewerMode::MultiSource {
            self.workspace
                .set_multi_alone(alone.unwrap_or(self.workspace.multi_alone() && mode.is_none()));
            if alone == Some(true)
                && let Err(e) = self.open_camera()
            {
                return Step::Now(Err(e));
            }
        }
        let shown = display.unwrap_or_else(|| self.settings.timecode_display());
        let id = PlayerId::of(viewer);
        let playhead = self.playback.position(id);
        let zero = if reset_timer1 {
            playhead
        } else {
            self.settings.timer1_zero(id)
        };
        let target = if let Some(text) = &paste {
            let mut view = timecode_view(
                sheet_id,
                self.project.as_ref().map(|open| open.project()),
                viewer,
                playhead,
                self.workspace.tape().as_slice(),
                shown,
                zero,
                self.workspace.source_media(),
            );
            if viewer == ViewerMode::SourceClip
                && self.workspace.source_media().is_none()
                && self.workspace.source_compound().is_none()
                && self.workspace.source_generator().is_none()
                && let (Some(open), Some(id)) =
                    (&self.project, self.workspace.source_loaded_timeline())
                && let Some(t) = open.project().find_timeline(id)
            {
                vidcut_bridge::apply_source_timeline_timecode(&mut view, open.project(), t);
            }
            match seek_frame(text, &view) {
                Ok(frame) => Some(frame),
                Err(e) => return Step::Now(Err(e)),
            }
        } else {
            None
        };
        let before = self.workspace.viewer();
        let motion = mode.and_then(|mode| self.set_viewer(mode));
        let motion = if picks && before == self.workspace.viewer() {
            self.refresh_source()
        } else {
            motion
        };
        if reset_timer1 {
            let id = PlayerId::of(self.workspace.viewer());
            self.settings.reset_timer1(id, self.playback.position(id));
        }
        if let Some(display) = display {
            self.settings.set_timecode_display(display);
        }
        let Some(mut frame) = target else {
            return self.shown_as(motion, vidcut_commands::WindowAnswer::ViewerSet);
        };
        if reset_timer1 && shown == TimecodeDisplay::Timer1 {
            let id = PlayerId::of(self.workspace.viewer());
            frame = frame - zero + self.settings.timer1_zero(id);
        }
        let id = PlayerId::of(self.workspace.viewer());
        let motion = self.seek(id, frame, true).or(motion);
        self.shown_as(motion, vidcut_commands::WindowAnswer::ViewerSet)
    }

    pub(super) fn pick_angle(&mut self, angle: Option<MediaId>) -> Result<()> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let grid = vidcut_edit::multicam::source_grid(p, &self.workspace.pool().media(p));
        if let Some(a) = angle {
            if grid.camera_of(a).is_none() {
                return Err(Error::invalid(format!("{a} is not in this bin")));
            }
            self.workspace.pick_angle(a);
        }
        Ok(())
    }

    pub(super) fn use_viewer(&mut self, viewer: Option<ViewerMode>) -> Result<()> {
        let Some(v) = viewer else {
            return Ok(());
        };
        if v == ViewerMode::MultiSource {
            self.pick_angle(None)?;
        }
        self.set_viewer(v);
        Ok(())
    }

    pub(super) fn set_viewer(&mut self, mode: ViewerMode) -> Option<u64> {
        let (changed, opens_grid) = self.workspace.switch_viewer_mode(mode);
        if !changed {
            return None;
        }
        if mode.is_source() {
            let loaded = self.refresh_source();
            if opens_grid && self.workspace.select_source_media() {
                self.dirty = true;
            }
            return self.playback.show(SOURCE).or(loaded);
        }
        self.playback.show(TIMELINE)
    }

    pub(super) fn load_source(
        &mut self,
        media: MediaId,
        at: Option<&TimeSpec>,
    ) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let m = p
            .pooled(media)
            .ok_or_else(|| Error::not_found(format!("no media {media}")))?;
        let position = match at {
            Some(t) => {
                let current = self.workspace.peek_source_position(&Shown::Media(media));
                Some(media_context(p, m, Some(current)).resolve_from(t, current)?)
            }
            None => None,
        };
        self.stash_source_position();
        self.workspace.show_source_media(media, position);
        let loaded = self.refresh_source();
        let motion = self.playback.show(SOURCE).or(loaded);
        Ok(match (motion, position) {
            (Some(m), _) => Some(m),
            (None, Some(pos)) => self.seek(SOURCE, pos, true),
            (None, None) => None,
        })
    }

    pub(super) fn load_timeline_clip(
        &mut self,
        clip: &ClipRef,
        at: Option<&TimeSpec>,
    ) -> Result<Option<u64>> {
        let sheet_id = &self.sheet();
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let playhead = self.playback.position(TIMELINE);
        let id = resolve_clip(p, sheet_id, clip, Some(playhead))?;
        let c = p
            .clip(sheet_id, id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        let timeline_name = p.timeline().map_or("", |t| t.name.as_str());
        let name = format!("{} - {timeline_name}", p.clip_name(&c).unwrap_or_default());
        if let Some(tid) = c
            .compound()
            .filter(|&cid| vidcut_project::nesting::is_nested(p, cid))
        {
            let k = p
                .played(tid)
                .ok_or_else(|| Error::invalid(format!("{id} plays no file")))?;
            let marks = nested_timeline_marks(p, &c, k);
            let mark_in = marks.mark_in.unwrap_or(0);
            let lined =
                vidcut_project::time::rescale(c.source_at(playhead), p.fps(), k.sheet().fps);
            let position = match at {
                Some(t) => {
                    let base = vidcut_edit::editor::timeline_context(p, tid, Some(lined))
                        .ok_or_else(|| Error::not_found(format!("no timeline {tid}")))?;
                    let context = TimeContext {
                        mark_in: marks.mark_in,
                        mark_out: marks.mark_out,
                        ..base
                    };
                    context.resolve_from(t, lined)?
                }
                None if lined < 0 || lined >= k.frames(p).max(1) => mark_in,
                None => lined,
            };
            self.stash_source_position();
            self.workspace.show_source_timeline_clip(
                vidcut_bridge::TimelineSource {
                    clip: id,
                    media: None,
                    timeline: Some(tid),
                    name,
                    marks,
                    position,
                },
                None,
                Some(tid),
            );
            let loaded = self.refresh_source();
            let shown = self.playback.show(SOURCE);
            let motion = match loaded {
                Some(m) => Some(m),
                None => self.seek(SOURCE, position, true).or(shown),
            };
            self.sync_loop();
            self.dirty = true;
            return Ok(motion);
        }
        let m = (c.media().and_then(|id| p.pooled(id)))
            .filter(|_| c.compound().is_none() && !c.is_generator() && c.title().is_none())
            .ok_or_else(|| Error::invalid(format!("{id} plays no file")))?;
        let marks = timeline_marks(p, &c, m);
        let mark_in = marks.mark_in.unwrap_or(0);
        let lined = p.clip_frame_at(m, c.source_at(playhead) as f64);
        let position = match at {
            Some(t) => {
                let context = TimeContext {
                    mark_in: marks.mark_in,
                    mark_out: marks.mark_out,
                    ..media_context(p, m, Some(lined))
                };
                context.resolve_from(t, lined)?
            }
            None if lined < 0 || lined >= p.clip_frames(m) => mark_in,
            None => lined,
        };
        let media = c.media();
        self.stash_source_position();
        self.workspace.show_source_timeline_clip(
            vidcut_bridge::TimelineSource {
                clip: id,
                media,
                timeline: None,
                name,
                marks,
                position,
            },
            media,
            None,
        );
        let loaded = self.refresh_source();
        let shown = self.playback.show(SOURCE);
        let motion = match loaded {
            Some(m) => Some(m),
            None => self.seek(SOURCE, position, true).or(shown),
        };
        self.sync_loop();
        self.dirty = true;
        Ok(motion)
    }

    pub(super) fn swap_timeline_source(&mut self) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let src_tid = self
            .workspace
            .source_loaded_timeline()
            .filter(|_| self.workspace.is_plain_source_timeline())
            .filter(|&id| p.find_timeline(id).is_some())
            .ok_or_else(|| Error::usage("no timeline is loaded in the Source Viewer"))?;
        let open_tid = p
            .open_id()
            .ok_or_else(|| Error::usage("no timeline is open"))?;
        let src_pos = self.playback.position(SOURCE);
        let tl_pos = self.playback.position(TIMELINE);
        if src_tid == open_tid {
            self.workspace.clear_source_timeline();
            let a = self.seek(TIMELINE, src_pos, false);
            let b = self.seek(SOURCE, tl_pos, false);
            self.sync_loop();
            self.dirty = true;
            return Ok(match self.workspace.viewer() {
                ViewerMode::Timeline => a.or(b),
                _ => b.or(a),
            });
        }
        self.workspace.clear_source_timeline();
        self.workspace
            .insert_playhead(vidcut_project::model::SheetKey::from(src_tid), src_pos);
        self.workspace
            .set_source_position(Shown::Timeline(open_tid), tl_pos);
        self.edit(
            Envelope::new(Request::Timeline(TimelineCommand::TimelineOpen {
                timeline: src_tid.into(),
            })),
            Origin::Session,
        )?;
        self.workspace.complete_timeline_swap(open_tid);
        let src_loaded = self.refresh_source();
        let src_seek = self.seek(SOURCE, tl_pos, false);
        let tl_seek = self.seek(TIMELINE, src_pos, false);
        self.sync_loop();
        self.dirty = true;
        Ok(match self.workspace.viewer() {
            ViewerMode::Timeline => tl_seek.or(src_seek).or(src_loaded),
            _ => src_seek.or(src_loaded).or(tl_seek),
        })
    }

    pub(super) fn viewer_load(
        &mut self,
        media: Option<MediaId>,
        clip: Option<&ClipRef>,
        compound: Option<&vidcut_commands::TimelineRef>,
        timeline: Option<&vidcut_commands::TimelineRef>,
        (generator, settings): (Option<GeneratorKind>, &GeneratorSettings),
        at: Option<&TimeSpec>,
    ) -> Result<Option<u64>> {
        if let Some(c) = clip {
            if media.is_some() || generator.is_some() || compound.is_some() || timeline.is_some() {
                return Err(Error::usage(
                    "give one of media, clip, generator, compound or timeline",
                ));
            }
            return self.load_timeline_clip(c, at);
        }
        if let Some(t) = timeline {
            if media.is_some() || generator.is_some() || compound.is_some() {
                return Err(Error::usage(
                    "give one of media, clip, generator, compound or timeline",
                ));
            }
            return self.load_source_timeline(t, at);
        }
        if let Some(k) = compound {
            if media.is_some() || generator.is_some() {
                return Err(Error::usage("give one of media, generator or compound"));
            }
            return self.load_compound(k, at);
        }
        let made = vidcut_edit::ops::generators::source_of(generator, settings)?;
        match (generator.zip(made), media) {
            (Some(_), Some(_)) => Err(Error::usage("give media or generator, not both")),
            (Some((kind, made)), None) => self.load_generator(kind, made, settings, at),
            (None, None) => Err(Error::usage(
                "viewer.load needs media, clip, compound, timeline or generator",
            )),
            (None, Some(media)) => self.load_source(media, at),
        }
    }

    pub(super) fn match_frame(
        &mut self,
        clip: Option<&ClipRef>,
        inner: bool,
    ) -> Result<Option<u64>> {
        let sheet_id = &self.sheet();
        if clip.is_none() && self.workspace.viewer() != ViewerMode::Timeline {
            return match inner {
                true => self.match_inside(),
                false => self.match_to_timeline(),
            };
        }
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let playhead = self.playback.position(TIMELINE);
        let id = match clip {
            Some(c) => resolve_clip(p, sheet_id, c, Some(playhead))?,
            None => match_frame::target(p, sheet_id, &self.workspace.selection().clips, playhead)
                .ok_or_else(|| Error::not_found("no clip at the playhead to match"))?,
        };
        let source = match_frame::source_of(p, sheet_id, id, playhead, inner)?;
        let compound = (self.workspace.last_source() == ViewerMode::SourceClip
            && self.workspace.source_media().is_none())
        .then(|| {
            self.workspace
                .source_compound()
                .and_then(|k| p.pooled_compound(k))
                .map(Played::Compound)
                .or_else(|| {
                    self.workspace
                        .source_loaded_timeline()
                        .and_then(|t| p.played(t))
                })
        })
        .flatten();
        if let Some(at) = compound.and_then(|k| match_frame::in_compound(p, k, &source)) {
            let shown = self.set_viewer(ViewerMode::SourceClip);
            return Ok(self.seek(SOURCE, at, true).or(shown));
        }
        self.show_match(source)
    }

    fn open_source_compound<'a>(&self, p: &'a Project) -> Option<Played<'a>> {
        self.open_compound()
            .and_then(|k| p.pooled_compound(k))
            .map(Played::Compound)
            .or_else(|| {
                self.open_source_timeline()
                    .or_else(|| self.open_timeline_clip().and_then(|t| t.timeline))
                    .and_then(|t| p.played(t))
            })
    }

    pub(super) fn match_inside(&mut self) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let k = self.open_source_compound(p).ok_or_else(|| {
            Error::usage("Match Frame to Source Clip needs a compound clip or timeline")
        })?;
        let source = match_frame::inside(p, k, self.playback.position(SOURCE))?;
        self.show_match(source)
    }

    pub(super) fn show_match(&mut self, source: match_frame::Source) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let held = match source.opens {
            Opens::Compound(k) => p.pooled_compound(k).map(|k| k.contents().marks),
            Opens::Timeline(t) => p
                .timeline_contents()
                .find(|(tl, _)| tl.id == t)
                .map(|(_, s)| s.marks),
            Opens::Media(m) => p.media(m).map(|m| &m.marks),
        };
        if held != Some(&source.marks) {
            let (media, compound, timeline) = match source.opens {
                Opens::Media(m) => (Some(m), None, None),
                Opens::Compound(k) => (None, Some(vidcut_commands::TimelineRef::Id(k)), None),
                Opens::Timeline(t) => (None, None, Some(vidcut_commands::TimelineRef::Id(t))),
            };
            let set = Request::Media(MediaCommand::MediaMarksSet(
                vidcut_commands::MediaMarksSet {
                    media,
                    compound,
                    timeline,
                    mark_in: source.marks.mark_in.map(TimeSpec::Frames),
                    out: source.marks.mark_out.map(TimeSpec::Frames),
                    ..Default::default()
                },
            ));
            self.edit(Envelope::new(set), Origin::Session)?;
        }
        let at = TimeSpec::Frames(source.frame);
        match source.opens {
            Opens::Compound(k) => self.load_compound_id(k, Some(&at)),
            Opens::Timeline(t) => self.load_source_timeline_id(t, Some(&at)),
            Opens::Media(m) => self.load_source(m, Some(&at)),
        }
    }

    pub(super) fn match_to_timeline(&mut self) -> Result<Option<u64>> {
        let sheet_id = &self.sheet();
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let after = self.playback.position(TIMELINE);
        let at = self.playback.position(SOURCE);
        let found = match self.open_source_compound(p) {
            Some(k) => match_frame::compound_on_timeline(p, sheet_id, k, at, after)?,
            None => {
                let media = self
                    .workspace
                    .source_media()
                    .filter(|_| self.workspace.viewer() == ViewerMode::SourceClip)
                    .ok_or_else(|| Error::usage("Match Frame needs a clip in the Source Viewer"))?;
                let source = match_frame::Source {
                    opens: Opens::Media(media),
                    frame: at,
                    marks: Marks::default(),
                };
                match_frame::on_timeline(p, sheet_id, &source, after)
                    .ok_or_else(match_frame::unmatched)?
            }
        };
        Ok(self.seek(TIMELINE, found, true))
    }

    pub(super) fn load_compound(
        &mut self,
        query: &vidcut_commands::TimelineRef,
        at: Option<&TimeSpec>,
    ) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let id = vidcut_edit::ops::compound::pooled_id(open.project(), query)?;
        self.load_compound_id(id, at)
    }

    fn load_compound_id(&mut self, id: TimelineId, at: Option<&TimeSpec>) -> Result<Option<u64>> {
        let sheet_id = &self.sheet();
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let k = p
            .pooled_compound(id)
            .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
        let position = match at {
            Some(t) => {
                let current = self.workspace.peek_source_position(&Shown::Compound(id));
                Some(compound_context(p, sheet_id, k, Some(current)).resolve_from(t, current)?)
            }
            None => None,
        };
        self.stash_source_position();
        self.workspace.show_source_compound(id, position);
        self.dirty = true;
        let loaded = self.refresh_source();
        let motion = self.playback.show(SOURCE).or(loaded);
        Ok(match (motion, position) {
            (Some(m), _) => Some(m),
            (None, Some(pos)) => self.seek(SOURCE, pos, true),
            (None, None) => None,
        })
    }

    pub(super) fn open_compound(&self) -> Option<TimelineId> {
        self.workspace.open_compound()
    }

    pub(super) fn open_source_timeline(&self) -> Option<TimelineId> {
        self.workspace.open_source_timeline()
    }

    pub(super) fn load_source_timeline(
        &mut self,
        query: &vidcut_commands::TimelineRef,
        at: Option<&TimeSpec>,
    ) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let id = lookup::timelines::find(open.project(), query)?;
        self.load_source_timeline_id(id, at)
    }

    fn load_source_timeline_id(
        &mut self,
        id: TimelineId,
        at: Option<&TimeSpec>,
    ) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let key = Shown::Timeline(id);
        let position = match at {
            Some(t) => {
                let current = self.workspace.peek_source_position(&key);
                let ctx = vidcut_edit::editor::timeline_context(p, id, Some(current))
                    .ok_or_else(|| Error::not_found(format!("no timeline {id}")))?;
                Some(ctx.resolve_from(t, current)?)
            }
            None => None,
        };
        self.stash_source_position();
        self.workspace.show_source_timeline(id, position);
        self.dirty = true;
        let loaded = self.refresh_source();
        let motion = self.playback.show(SOURCE).or(loaded);
        Ok(match (motion, position) {
            (Some(m), _) => Some(m),
            (None, Some(pos)) => self.seek(SOURCE, pos, true),
            (None, None) => None,
        })
    }

    pub(super) fn load_generator(
        &mut self,
        kind: GeneratorKind,
        generator: Generator,
        settings: &GeneratorSettings,
        at: Option<&TimeSpec>,
    ) -> Result<Option<u64>> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let frames = lookup::titles::default_length(p);
        let marks = Marks::default();
        let position = match at {
            Some(t) => Some(source_context(p, frames, &marks, Some(0)).resolve_from(t, 0)?),
            None => None,
        };
        self.stash_source_position();
        self.workspace.show_source_generator(
            vidcut_bridge::SourceGenerator {
                kind,
                settings: settings.clone(),
                generator,
                frames,
                marks,
            },
            position.unwrap_or(0).clamp(0, frames - 1),
        );
        self.dirty = true;
        let loaded = self.refresh_source();
        Ok(self.playback.show(SOURCE).or(loaded))
    }

    pub(super) fn seek(&mut self, id: PlayerId, frame: i64, sound: bool) -> Option<u64> {
        if id == TIMELINE
            && self.playback.timeline_due()
            && let Some(motion) = self.refresh_timeline(Some(frame.max(0)))
        {
            return Some(motion);
        }
        self.playback.seek(id, frame, sound)
    }

    pub(super) fn viewer_context(&self) -> Result<TimeContext> {
        let sheet_id = &self.sheet();
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        Ok(match self.workspace.viewer() {
            ViewerMode::Timeline => {
                p.time_context(sheet_id, Some(self.playback.position(TIMELINE)))
            }
            ViewerMode::SourceClip => {
                let position = self.playback.position(SOURCE);
                match (
                    self.workspace.source_media().and_then(|m| p.media(m)),
                    self.open_compound().and_then(|k| p.pooled_compound(k)),
                    self.open_source_timeline(),
                    self.workspace.source_generator(),
                ) {
                    (Some(m), _, _, _) => {
                        let context = media_context(p, m, Some(position));
                        match self.open_timeline_clip() {
                            Some(t) => TimeContext {
                                mark_in: t.marks.mark_in,
                                mark_out: t.marks.mark_out,
                                ..context
                            },
                            None => context,
                        }
                    }
                    (None, Some(k), _, _) => compound_context(p, sheet_id, k, Some(position)),
                    (None, None, Some(id), _) => {
                        vidcut_edit::editor::timeline_context(p, id, Some(position))
                            .ok_or_else(|| Error::usage("no source timeline is open"))?
                    }
                    (None, None, None, Some(g)) => {
                        source_context(p, g.frames, &g.marks, Some(position))
                    }
                    (None, None, None, None) => {
                        let Some(t) = self.open_timeline_clip() else {
                            return Err(Error::usage("no source clip is open"));
                        };
                        let Some(id) = t.timeline else {
                            return Err(Error::usage("no source clip is open"));
                        };
                        let base = vidcut_edit::editor::timeline_context(p, id, Some(position))
                            .ok_or_else(|| Error::usage("no source timeline is open"))?;
                        TimeContext {
                            mark_in: t.marks.mark_in,
                            mark_out: t.marks.mark_out,
                            ..base
                        }
                    }
                }
            }
            ViewerMode::MultiSource => {
                let position = self.playback.position(SOURCE);
                let marks = if self.workspace.multi_alone() {
                    vidcut_bridge::source_entry(
                        self.workspace.viewer(),
                        self.workspace.tape(),
                        position,
                    )
                    .and_then(|e| Some((e, p.media(e.media)?)))
                    .map(|(e, m)| vidcut_project::model::Marks {
                        mark_in: m.marks.mark_in.map(|i| e.start + p.tape_frame(m, i)),
                        mark_out: m.marks.mark_out.map(|o| e.start + p.tape_frame(m, o)),
                        audio: None,
                    })
                    .unwrap_or_default()
                } else {
                    self.workspace.multi_marks().clone()
                };
                TimeContext {
                    fps: p.fps(),
                    start_tc: self.workspace.source_grid().start,
                    drop_frame: p.counts_drop_frame(),
                    end: self.workspace.source_grid().frames,
                    mark_in: marks.mark_in,
                    mark_out: marks.mark_out,
                    playhead: Some(position),
                }
            }
            ViewerMode::SourceTape => {
                let position = self.playback.position(SOURCE);
                let entry = tape_at(self.workspace.tape(), position);
                let marks = entry
                    .and_then(|e| Some((e, p.media(e.media)?)))
                    .map(|(e, m)| {
                        (
                            m.marks.mark_in.map(|i| e.start + p.tape_frame(m, i)),
                            m.marks.mark_out.map(|o| e.start + p.tape_frame(m, o)),
                        )
                    })
                    .unwrap_or_default();
                TimeContext {
                    fps: p.fps(),
                    start_tc: 0,
                    drop_frame: p.counts_drop_frame(),
                    end: self
                        .workspace
                        .tape()
                        .last()
                        .map_or(0, |e| e.start + e.frames),
                    mark_in: marks.0,
                    mark_out: marks.1,
                    playhead: Some(position),
                }
            }
        })
    }

    pub(super) fn sync_loop(&mut self) {
        let marks = self.playback.looping().then(|| self.loop_marks()).flatten();
        self.playback.set_loop(self.playback.looping(), marks);
    }

    pub(super) fn loop_marks(&self) -> Option<(i64, i64)> {
        let p = self.project.as_ref()?.project();
        let tm = &p.tape_marks;
        let span = (self.workspace.viewer() == ViewerMode::SourceTape
            && tm
                .order
                .iter()
                .eq(self.workspace.tape().iter().map(|e| &e.media)))
        .then(|| render::crossing_span(self.workspace.tape(), tm.mark_in, tm.mark_out))
        .flatten();
        let (a, b) = match span {
            Some(span) => span,
            None => {
                let c = self.viewer_context().ok()?;
                (c.mark_in?, c.mark_out?)
            }
        };
        (b > a).then_some((a, b))
    }

    pub(super) fn source_frame_of(&self, media: MediaId) -> Option<i64> {
        let position = self.playback.position(SOURCE);
        match (self.workspace.source_content(), self.workspace.viewer()) {
            (
                Some(SourceContent::Clip(m) | SourceContent::TimelineClip(m)),
                ViewerMode::SourceClip,
            ) if *m == media => Some(position),
            (Some(SourceContent::Tape), ViewerMode::SourceTape)
            | (Some(SourceContent::Multi(_)), ViewerMode::MultiSource) => {
                let p = self.project.as_ref()?.project();
                let m = p.media(media)?;
                vidcut_bridge::source_entry(
                    self.workspace.viewer(),
                    self.workspace.tape(),
                    position,
                )
                .filter(|e| e.media == media)
                .map(|e| p.clip_frame_at(m, (position - e.start) as f64))
            }
            _ => None,
        }
    }

    pub(super) fn set_selection(
        &mut self,
        clips: Option<OneOrMany<ClipRef>>,
        cues: Option<OneOrMany<CueRef>>,
        media: Option<OneOrMany<MediaId>>,
        (thumbnails, stills): (Option<OneOrMany<ClipRef>>, Option<OneOrMany<StillId>>),
        ranges: Option<Vec<vidcut_project::time::RangeSpec>>,
    ) -> Result<()> {
        let sheet_id = &self.sheet();
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let p = open.project();
        let playhead = Some(self.playback.position(TIMELINE));
        let resolve = |refs: Option<OneOrMany<ClipRef>>| {
            refs.map(|c| {
                c.to_vec()
                    .iter()
                    .map(|r| resolve_clip(p, sheet_id, r, playhead))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()
        };
        let clips = (clips.map(|c| {
            (c.to_vec().iter())
                .map(|r| resolve_any_clip(p, sheet_id, r, playhead))
                .collect::<Result<Vec<_>>>()
        }))
        .transpose()?;
        let thumbnails = resolve(thumbnails)?;
        let cues = cues
            .map(|c| {
                c.to_vec()
                    .iter()
                    .map(|r| resolve_cue(p, sheet_id, r, playhead))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        if let Some(m) = &media {
            for id in m.to_vec() {
                p.pooled(id)
                    .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
            }
        }
        if let Some(s) = &stills {
            for id in s.to_vec() {
                p.still(id)
                    .ok_or_else(|| Error::not_found(format!("no still {id}")))?;
            }
        }
        let ranges = ranges
            .map(|list| {
                let tc = p.time_context(sheet_id, playhead);
                let mut out = Vec::with_capacity(list.len());
                for r in list {
                    let (a, b) = tc.range(&r)?;
                    out.push(vidcut_commands::FrameRange { start: a, end: b });
                }
                Ok::<_, Error>(vidcut_commands::FrameRange::coalesce(out))
            })
            .transpose()?;
        let stills = stills.map(|s| s.to_vec());
        let media = media.map(|m| m.to_vec());
        self.workspace
            .update_selection(clips, cues, media, thumbnails, stills, ranges);
        Ok(())
    }

    pub(super) fn gui_state_change(
        &self,
        changes: Vec<GuiChange>,
        wrap: fn(Box<vidcut_commands::GuiStateAnswer>) -> vidcut_commands::WindowAnswer,
    ) -> Step {
        let tracks = self
            .project
            .as_ref()
            .map(|o| {
                let p = o.project();
                p.tracks(&p.open_sheet())
                    .iter()
                    .map(|t| (t.id, t.place()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        self.gui_change_typed(changes, move |s| {
            let (state, names) = gui_state_answer(s, &tracks);
            (
                vidcut_commands::Answer::Window(wrap(Box::new(state))),
                names,
            )
        })
    }

    pub(super) fn gui_change_typed(
        &self,
        changes: Vec<GuiChange>,
        reply: impl FnOnce(GuiState) -> (vidcut_commands::Answer, vidcut_commands::TrackNames)
        + Send
        + 'static,
    ) -> Step {
        let rx = enqueue_gui(&*self.renderer, changes);
        Step::Task(
            Work::Interactive,
            Box::new(move |_| {
                let state = await_gui(rx)?;
                let (result, track_names) = reply(state);
                Ok(Response {
                    result,
                    track_names,
                    ..Response::default()
                })
            }),
        )
    }

    pub(super) fn captured(&mut self, id: u64, result: Result<Image>) {
        let Some(i) = self
            .waits
            .iter()
            .position(|w| matches!(w.until, Until::Capture { id: c, .. } if c == id))
        else {
            return;
        };
        let w = self.waits.swap_remove(i);
        let Until::Capture { out, player, .. } = w.until else {
            return;
        };
        let blank = player.is_some_and(|p| !self.playback.is_loaded(p));
        let result = result.map(|mut image| {
            if blank {
                image.rgba.as_chunks_mut::<4>().0.fill([0, 0, 0, 255]);
            }
            image
        });
        let (state, track_names) = self.state_answer();
        let rev = self.project.as_ref().map_or(0, |p| p.project().rev);
        self.spawn_task(
            w.job,
            Work::Interactive,
            Box::new(move |_| {
                let image = result?;
                vidcut_play::export::still::write_rgba_png(
                    &out,
                    image.width,
                    image.height,
                    &image.rgba,
                )
                .map_err(|e| Error::usage(format!("{}: {e}", out.display())))?;
                Ok(Response {
                    rev,
                    result: vidcut_commands::Answer::Window(
                        vidcut_commands::WindowAnswer::GuiScreenshot(Box::new(
                            vidcut_commands::GuiScreenshotAnswer {
                                path: out,
                                width: image.width,
                                height: image.height,
                                state: Box::new(state),
                            },
                        )),
                    ),
                    track_names,
                    ..Response::default()
                })
            }),
        );
    }

    pub(super) fn settled(&self) -> bool {
        self.coloring.is_none()
            && (self.playback.shown() >= self.playback.motion()
                || self.playback.failure().is_some())
    }

    pub(super) fn capture_viewer(&mut self) -> u64 {
        let id = self.next_capture;
        self.next_capture += 1;
        let tx = self.tx.clone();
        let done: Capture = Box::new(move |result| {
            let _ = tx.send(Msg::Captured { id, result });
        });
        self.playback.capture(done);
        id
    }

    pub(super) fn loudness_response(
        &self,
        which: fn(vidcut_commands::LoudnessAnswer) -> vidcut_commands::SoundAnswer,
    ) -> Response {
        let reading = self.playback.loudness_reading();
        let settings = self.project.as_ref().map(|o| &o.project().settings);
        let target = settings.map_or(vidcut_project::loudness::TARGET, |s| s.target_loudness);
        let scale = settings.map(|s| s.loudness_scale).unwrap_or_default();
        Response {
            result: vidcut_commands::Answer::Sound(which(vidcut_commands::LoudnessAnswer {
                reading,
                absolute: self.settings.loudness_absolute(),
                target,
                scale,
            })),
            ..Response::default()
        }
    }

    pub(super) fn grid_angles(&self) -> u32 {
        let sheet_id = &self.sheet();
        self.project.as_ref().map_or(0, |o| {
            let p = o.project();
            lookup::multicam::multicam_at(p, sheet_id, self.playback.position(TIMELINE))
                .and_then(|c| lookup::multicam::angle_count(p, &c))
                .unwrap_or(0)
        })
    }

    pub(super) fn grid_pages(&self) -> u32 {
        self.workspace.multicam_grid().pages(self.grid_angles())
    }

    pub(super) fn held_now(&self) -> Option<TimelineId> {
        let sheet_id = &self.sheet();
        self.project.as_ref().and_then(|o| {
            let p = o.project();
            lookup::multicam::multicam_at(p, sheet_id, self.playback.position(TIMELINE))
                .and_then(|c| c.compound())
        })
    }

    pub(super) fn follow_page(&mut self) {
        self.workspace.follow_page(self.held_now());
    }

    pub(super) fn shown_page(&self) -> u32 {
        self.workspace
            .shown_page(self.held_now(), self.grid_angles())
    }

    pub(super) fn end_multicam(&mut self) -> &mut Self {
        if self.workspace.end_multicam() {
            self.dirty = true;
        }
        self
    }

    pub(super) fn state_response_as(
        &self,
        wrap: fn(Box<vidcut_commands::PlayerStateAnswer>) -> vidcut_commands::WindowAnswer,
    ) -> Response {
        let rev = self.project.as_ref().map_or(0, |p| p.project().rev);
        let (state, track_names) = self.state_answer();
        Response {
            rev,
            result: vidcut_commands::Answer::Window(wrap(Box::new(state))),
            track_names,
            ..Response::default()
        }
    }

    pub(super) fn state_answer(
        &self,
    ) -> (
        vidcut_commands::PlayerStateAnswer,
        vidcut_commands::TrackNames,
    ) {
        let sheet_id = &self.sheet();
        let (late, skipped) = self.playback.misses();
        let p = self.project.as_ref().map(|o| o.project());
        let viewer = self.workspace.viewer();
        let id = PlayerId::of(viewer);
        let timecode = format_timecode_field(&timecode_view(
            sheet_id,
            p,
            viewer,
            self.playback.position(id),
            self.workspace.tape().as_slice(),
            self.settings.timecode_display(),
            self.settings.timer1_zero(id),
            self.workspace.source_media(),
        ))
        .unwrap_or_else(|| "-".into());
        let fps = p.map_or(Rational::new(30, 1).expect("valid"), |p| p.fps());
        let drop = p.is_some_and(|p| p.counts_drop_frame());
        let player_snap = |id: PlayerId, (fps, drop, stc): (Rational, bool, i64)| {
            let snap = self.playback.snap(id);
            vidcut_commands::PlayerStateSnap {
                loaded: snap.loaded,
                frames: snap.frames,
                position: snap.position,
                position_tc: format_timecode(snap.position, fps, stc, drop),
                ready: snap.ready,
                playing: snap.playing,
                speed: snap.speed,
                hwdec: snap.hwdec,
                error: snap.error,
            }
        };
        let clip = match (self.workspace.source_content(), p) {
            (Some(SourceContent::Clip(m) | SourceContent::TimelineClip(m)), Some(p)) => p.media(*m),
            _ => None,
        };
        let shown_compound = match (self.workspace.source_content(), p) {
            (Some(SourceContent::Compound(k)), Some(p)) => p.pooled_compound(*k),
            _ => None,
        };
        let shown_timeline = match (self.workspace.source_content(), p) {
            (
                Some(SourceContent::Timeline(id) | SourceContent::TimelineNestedClip(id)),
                Some(p),
            ) => p.find_timeline(*id),
            _ => None,
        };
        let source_rate = match (clip, shown_compound, shown_timeline, p) {
            (Some(m), _, _, Some(p)) => {
                let (rate, drop) = p.clip_rate(m);
                (rate, drop, 0)
            }
            (None, Some(k), _, _) => (k.sheet.fps, k.sheet.counts_drop_frame(), 0),
            (None, None, Some(t), Some(p)) => {
                let own = t.format(&p.settings);
                (own.fps, own.counts_drop_frame(), t.sheet.start_tc)
            }
            _ => (fps, drop, 0),
        };
        let src_snap = player_snap(SOURCE, source_rate);
        let mut source = vidcut_commands::SourcePlayerState {
            loaded: src_snap.loaded,
            frames: src_snap.frames,
            position: src_snap.position,
            position_tc: src_snap.position_tc,
            ready: src_snap.ready,
            playing: src_snap.playing,
            speed: src_snap.speed,
            hwdec: src_snap.hwdec,
            error: src_snap.error,
            clip: None,
            name: None,
            marks: None,
            bin: None,
            cameras: None,
            generator: None,
            compound: None,
            timeline: None,
            media: None,
            source_frame: None,
            content: match self.workspace.source_content() {
                Some(SourceContent::Clip(_)) => "source_clip",
                Some(SourceContent::TimelineClip(_) | SourceContent::TimelineNestedClip(_)) => {
                    "timeline_clip"
                }
                Some(SourceContent::Tape) => "source_tape",
                Some(SourceContent::Multi(_)) => "multi_source",
                Some(SourceContent::Generator) => "generator",
                Some(SourceContent::Compound(_)) => "compound",
                Some(SourceContent::Timeline(_)) => "timeline",
                None => "none",
            }
            .to_string(),
        };
        let position = self.playback.position(SOURCE);
        let in_clip = |media: MediaId, k: i64| match p.and_then(|p| Some((p, p.media(media)?))) {
            Some((p, m)) => p.clip_frame_at(m, k as f64),
            None => k,
        };
        let under = match self.workspace.source_content() {
            Some(SourceContent::Clip(m)) => Some((*m, position)),
            Some(SourceContent::TimelineClip(m)) => {
                if let Some(t) = self.workspace.source_timeline() {
                    source.clip = Some(t.clip);
                    source.name = Some(t.name.clone());
                    source.marks = Some(vidcut_commands::MediaMarksAnswer::from(&t.marks));
                }
                Some((*m, position))
            }
            Some(SourceContent::Tape) => tape_at(self.workspace.tape(), position)
                .map(|e| (e.media, in_clip(e.media, position - e.start))),
            Some(SourceContent::Multi(bin)) => {
                source.bin = Some(bin.clone());
                source.cameras = Some(
                    self.workspace
                        .source_grid()
                        .cameras
                        .iter()
                        .map(|c| vidcut_commands::GridCameraAnswer {
                            label: c.label.clone(),
                            files: c
                                .files
                                .iter()
                                .map(|f| vidcut_commands::GridFileAnswer {
                                    media: f.media,
                                    at: f.at,
                                    frames: f.frames,
                                })
                                .collect(),
                        })
                        .collect(),
                );
                source.marks = Some(vidcut_commands::MediaMarksAnswer::from(
                    self.workspace.multi_marks(),
                ));
                vidcut_bridge::source_entry(
                    ViewerMode::MultiSource,
                    self.workspace.tape(),
                    position,
                )
                .map(|e| (e.media, in_clip(e.media, position - e.start)))
            }
            Some(SourceContent::Generator) => {
                if let Some(g) = self.workspace.source_generator() {
                    let range = (!g.marks.is_empty()).then(|| {
                        let (a, b) = g.range();
                        format!("{a}f..{b}f")
                    });
                    source.generator = Some(Box::new(vidcut_commands::SourceGeneratorAnswer {
                        settings: g.settings.clone(),
                        generator: g.kind,
                        range,
                    }));
                    source.marks = Some(vidcut_commands::MediaMarksAnswer::from(&g.marks));
                    source.source_frame = Some(position);
                }
                None
            }
            Some(SourceContent::Compound(k)) => {
                source.compound = Some(*k);
                if let Some(c) = shown_compound {
                    source.marks =
                        Some(vidcut_commands::MediaMarksAnswer::from(c.contents().marks));
                }
                source.source_frame = Some(position);
                None
            }
            Some(SourceContent::TimelineNestedClip(id)) => {
                source.timeline = Some(*id);
                if let Some(t) = self.workspace.source_timeline() {
                    source.clip = Some(t.clip);
                    source.name = Some(t.name.clone());
                    source.marks = Some(vidcut_commands::MediaMarksAnswer::from(&t.marks));
                }
                source.source_frame = Some(position);
                None
            }
            Some(SourceContent::Timeline(id)) => {
                source.timeline = Some(*id);
                if let (Some(t), Some(p)) = (shown_timeline, p) {
                    source.name = Some(t.name.clone());
                    if let Some((_, sheet)) = p.timeline_contents().find(|(tl, _)| tl.id == t.id) {
                        source.marks = Some(vidcut_commands::MediaMarksAnswer::from(sheet.marks));
                    }
                }
                source.source_frame = Some(position);
                None
            }
            None => None,
        };
        if let Some((m, f)) = under {
            source.media = Some(m);
            source.source_frame = Some(f);
        }
        let mut names = vidcut_commands::TrackNames::default();
        let automation_clipboard = (self.workspace.clipboard_automation()).map(|(t, c)| {
            let track = match *t {
                vidcut_project::model::TrackOrVca::Track(id) => {
                    if let Some(open) = self.project.as_ref()
                        && let Some(place) = open
                            .project()
                            .tracks(&open.project().open_sheet())
                            .place_of(id)
                    {
                        names.tracks.insert(id, place);
                    }
                    vidcut_commands::AutomationTargetAnswer::Track(id)
                }
                vidcut_project::model::TrackOrVca::Vca(id) => {
                    vidcut_commands::AutomationTargetAnswer::Vca(id)
                }
            };
            vidcut_commands::AutomationClipboardAnswer {
                track,
                param: c.param,
                params: c.params().to_vec(),
            }
        });
        let two_up = self
            .renderer
            .two_up()
            .map(|two_up| vidcut_commands::TwoUpStatsAnswer {
                shown: two_up.shown.map(|s| vidcut_commands::TwoUpShownAnswer {
                    mode: s.mode,
                    cells: s
                        .cells
                        .into_iter()
                        .map(|c| {
                            c.map(|c| vidcut_commands::TwoUpCellAnswer {
                                frame: c.frame,
                                source_frame: c.source_frame,
                                exact: c.exact,
                            })
                        })
                        .collect(),
                }),
                asked: two_up.asked,
                passed_over: two_up.passed_over,
            });
        let stats = self
            .playback
            .stats()
            .map(|s| {
                match self
                    .project
                    .as_ref()
                    .filter(|_| self.workspace.viewer() == ViewerMode::Timeline)
                {
                    Some(open) => s.with_cache(
                        open.project().settings.render_cache,
                        &self.playback.render_line(),
                        vidcut_system::time::now_ms(),
                    ),
                    None => s,
                }
            })
            .map(Box::new);
        let sel = self.workspace.selection();
        let pool = self.workspace.pool();
        let answer = vidcut_commands::PlayerStateAnswer {
            project: self.project.as_ref().map(|o| o.store.path().to_path_buf()),
            viewer: self.workspace.viewer(),
            viewer_frame: self.workspace.viewer_frame(),
            last_source: self.workspace.last_source(),
            multicam: self.workspace.multicam(),
            angle_tracks: self.workspace.angle_tracks(),
            multicam_grid: self.workspace.multicam_grid(),
            multicam_page: self.shown_page(),
            source_media: self.workspace.source_media(),
            source,
            timeline: player_snap(TIMELINE, (fps, drop, p.map_or(0, |p| p.start_tc()))),
            late,
            skipped,
            selection: vidcut_commands::SelectionState {
                clips: sel.clips.iter().copied().collect(),
                cues: sel.cues.iter().copied().collect(),
                media: sel.media.clone(),
                thumbnails: sel.thumbnails.clone(),
                stills: sel.stills.clone(),
                ranges: sel.ranges.clone(),
                first: sel.first,
            },
            pool: vidcut_commands::PoolViewState {
                bin: pool.bin.clone(),
                sort: pool.sort,
                descending: pool.descending,
                view: pool.view,
                search: pool.search.clone(),
            },
            muted: self.playback.muted(),
            audio_device: self.playback.audio_device().map(str::to_owned),
            audio_error: self.playback.audio_error(),
            audio_scrubbing: self.playback.audio_scrubbing(),
            post_roll: self.playback.playback_post_roll(),
            looping: self.playback.looping(),
            bounds: self.playback.bounds().map(|((from, to), wrap)| {
                vidcut_commands::PlayerBoundsState {
                    from,
                    to,
                    looping: wrap != player::Wrap::Stop,
                    ping_pong: wrap == player::Wrap::PingPong,
                }
            }),
            fast_review: self.playback.fast_review(),
            video_only: self.workspace.video_only(),
            audio_only: self.workspace.audio_only(),
            source_tracks: self.workspace.source_controls().clone(),
            timecode_display: self.settings.timecode_display(),
            timer1_origin: vidcut_commands::Timer1OriginState {
                source: self.settings.timer1_origin().source,
                timeline: self.settings.timer1_origin().timeline,
            },
            timecode,
            stats,
            stats_shown: self.settings.stats(),
            guides: self.settings.guides(),
            scopes: self.settings.scopes(),
            two_up,
            clipboard: self.workspace.clipboard_clips(),
            keyframe_clipboard: self.workspace.clipboard_keys(),
            automation_clipboard,
            node_clipboard: self.workspace.has_copied_node(),
            grade_clipboard: self.workspace.has_copied_grade(),
            window_clipboard: self.workspace.copied_window_kind(),
            cue_clipboard: self.workspace.clipboard_cues(),
            preview: self
                .playback
                .preview_error()
                .map_or(vidcut_commands::PreviewStatus::Ok(true), |e| {
                    vidcut_commands::PreviewStatus::Error(e.to_string())
                }),
            warnings: None,
        };
        (answer, names)
    }
}

pub(super) fn gui_state_answer(
    s: GuiState,
    tracks: &[(vidcut_project::model::TrackId, String)],
) -> (vidcut_commands::GuiStateAnswer, vidcut_commands::TrackNames) {
    let mut names = vidcut_commands::TrackNames::default();
    let mut track_id = |place: &str| {
        let &(id, ref name) = tracks.iter().find(|(_, p)| p == place)?;
        names.tracks.insert(id, name.clone());
        Some(id)
    };
    let mut convert_edit = |e: vidcut_bridge::EditPoint| {
        Some(vidcut_commands::EditPointAnswer {
            at: e.at,
            track: track_id(&e.track)?,
            side: e.side,
        })
    };
    let edit = s.edit.and_then(&mut convert_edit);
    let edits = s.edits.into_iter().filter_map(&mut convert_edit).collect();
    let target = track_id(&s.target);
    let base = s.timeline.base;
    let track_heights = base
        .track_heights
        .into_iter()
        .filter_map(|(k, v)| Some((track_id(&k)?, v)))
        .collect();
    let inspected_track = s.inspected_track.as_deref().and_then(&mut track_id);
    let automation_rows = s
        .automation_rows
        .into_iter()
        .filter_map(|(k, param)| {
            let target = if let Some(id) = track_id(&k) {
                vidcut_commands::AutomationTargetAnswer::Track(id)
            } else {
                let id = vidcut_project::model::VcaId::all().find(|id| id.matches_name(&k))?;
                vidcut_commands::AutomationTargetAnswer::Vca(id)
            };
            Some(vidcut_commands::AutomationRowEntry { target, param })
        })
        .collect();
    (
        vidcut_commands::GuiStateAnswer {
            page: s.page,
            grade: s.grade,
            layer: s.layer,
            palette: s.palette,
            primaries: s.primaries,
            curve: s.curve,
            curve_mode: s.curve_mode,
            curve_splines: s.curve_splines,
            curve_histogram: s.curve_histogram,
            curve_expanded: s.curve_expanded,
            soft_clip: s.soft_clip,
            window: s.window,
            tracker_finds: s.tracker_finds,
            tracker_frame: s.tracker_frame,
            tracker_height: s.tracker_height,
            tracker_zoom: s.tracker_zoom,
            mask_settings: s.mask_settings,
            mask_overlay: s.mask_overlay,
            show_strokes: s.show_strokes,
            clip: s.clip,
            nodes: s.nodes,
            node: s.node,
            element: s.element,
            path: s.path,
            path_tool: s.path_tool,
            edit_tool: s.edit_tool,
            grade_nodes: s.grade_nodes,
            grade_node: s.grade_node,
            node_zoom: s.node_zoom,
            node_list: s.node_list,
            node_wide: s.node_wide,
            album: s.album,
            albums: s.albums,
            album_sort: s.album_sort,
            album_sort_order: s.album_sort_order,
            preview_memory: s.preview_memory,
            wipe_on: s.wipe_on,
            wipe_still: s.wipe_still,
            wipe: s.wipe,
            split_screen_on: s.split_screen_on,
            split_screen_mode: s.split_screen_mode,
            split_screen_outline: s.split_screen_outline,
            color_group: s.color_group,
            memories: s.memories,
            viewers: vidcut_commands::ViewerStateAnswer {
                left: s.viewers.left,
                right: s.viewers.right,
                shown: s.viewers.shown,
            },
            time: s.time.map(|t| vidcut_commands::PageClockAnswer {
                at: t.at,
                first: t.first,
                last: t.last,
                out: t.out,
                speed: t.speed,
                looping: t.looping,
                ping_pong: t.ping_pong,
                mark_in: t.mark_in,
            }),
            edit,
            edits,
            target,
            timeline: vidcut_commands::TimelineViewAnswer {
                base: vidcut_commands::TimelineAnswerState {
                    zoom: base.zoom,
                    fixed_playhead: base.fixed_playhead,
                    snap: base.snap,
                    trim_to_audio: base.trim_to_audio,
                    linked_selection: base.linked_selection,
                    safe_edit: base.safe_edit,
                    names: base.names,
                    durations: base.durations,
                    status: base.status,
                    speed_keyframes: base.speed_keyframes,
                    clip_view: base.clip_view,
                    waveforms: base.waveforms,
                    subtitle_tracks: base.subtitle_tracks,
                    stacked_timelines: base.stacked_timelines,
                    video_height: base.video_height,
                    audio_height: base.audio_height,
                    track_heights,
                    fixed_at: base.fixed_at,
                    non_rectified: base.non_rectified,
                    full_waveforms: base.full_waveforms,
                    waveform_borders: base.waveform_borders,
                    waveform_style: base.waveform_style,
                    waveform_zoom: base.waveform_zoom,
                    boring: base.boring,
                    boring_secs: base.boring_secs,
                    jump_frames: base.jump_frames,
                    minimize_subtitles: base.minimize_subtitles,
                    exclusive_solo: base.exclusive_solo,
                    multiview: base.multiview,
                    layers: base.layers,
                    layered: base.layered,
                    preview_marks: base.preview_marks,
                    selection_follows_playhead: base.selection_follows_playhead,
                    flag_color: base.flag_color,
                    hidden_flags: base.hidden_flags,
                    scrollbar_mode: base.scrollbar_mode,
                    offline_compare: base.offline_compare,
                },
                viewer_background: s.timeline.viewer_background,
            },
            audio_zoom: s.audio_zoom,
            dual_screen: s.dual_screen,
            full_screen_timeline: s.full_screen_timeline,
            primary_display: s.primary_display,
            windows: s.windows,
            hidden_overlay: s.hidden_overlay,
            jobs: s.jobs,
            job_details: s.job_details,
            show_all_projects: s.show_all_projects,
            review_before_upload: s.review_before_upload,
            pending_review: s
                .pending_review
                .into_iter()
                .map(|r| vidcut_commands::PendingReviewAnswer {
                    job: r.job,
                    title: r.title,
                    outputs: r.outputs,
                })
                .collect(),
            media_storage: s.media_storage,
            clips: s.clips,
            clip_label: s.clip_label,
            edit_job: s.edit_job,
            automation_rows,
            automation_pencil: s.automation_pencil,
            mixer_vca: s.mixer_vca,
            elastic_view: s.elastic_view,
            inspected_track,
            keyframes: vidcut_commands::KeyframesAnswer {
                tab_filter: s.keyframes.tab_filter,
                tray_filter: s.keyframes.tray_filter,
                params: s.keyframes.params,
                ruler: s.keyframes.ruler,
                legacy_speed_mode: s.keyframes.legacy_speed_mode,
            },
            stacked_timelines: vidcut_commands::StackedTimelinesAnswer {
                active_pane: s.stacked_timelines.active_pane,
                panes: s
                    .stacked_timelines
                    .panes
                    .into_iter()
                    .map(|p| vidcut_commands::StackedPaneAnswer {
                        tabs: p.tabs,
                        active_tab: p.active_tab,
                    })
                    .collect(),
                source_open: s.stacked_timelines.source_open,
                source_timeline: s.stacked_timelines.source_timeline,
            },
            offline_ref: vidcut_commands::OfflineRefAnswer {
                compare: s.offline_ref.compare,
                position: s.offline_ref.position,
                invert: s.offline_ref.invert,
            },
            layout_locked: s.layout_locked,
            active_layout: s.active_layout,
            layout_modified: s.layout_modified,
            saved_layouts: s.saved_layouts,
            pinned_clip: s.pinned_clip,
        },
        names,
    )
}

pub(super) fn enqueue_gui(
    renderer: &dyn Renderer,
    changes: Vec<GuiChange>,
) -> std::sync::mpsc::Receiver<std::result::Result<GuiState, String>> {
    let (tx, rx) = channel();
    renderer.gui(
        changes,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    rx
}

pub(super) fn await_gui(
    rx: std::sync::mpsc::Receiver<std::result::Result<GuiState, String>>,
) -> Result<GuiState> {
    match rx.recv_timeout(WAIT_LIMIT) {
        Ok(Ok(state)) => Ok(state),
        Ok(Err(why)) => Err(Error::usage(why)),
        Err(RecvTimeoutError::Timeout) => Err(Error::internal("timed out waiting for the GUI")),
        Err(RecvTimeoutError::Disconnected) => Err(Error::no_instance("this vidcut has no GUI")),
    }
}

pub(super) fn gui_roundtrip(renderer: &dyn Renderer, changes: Vec<GuiChange>) -> Result<GuiState> {
    await_gui(enqueue_gui(renderer, changes))
}
