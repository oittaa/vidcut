use std::collections::HashSet;
use vidcut_project::model::SheetId;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{ColorCommand, EditCommand, PictureCommand, Request, TimelineCommand};
use vidcut_edit::ops::{self};
use vidcut_project::analysis::Look;
use vidcut_project::measure::PlanSpec;
use vidcut_project::model::{Clip, ClipId, Media, Project, Subject, Timed};
use vidcut_project::time::TimeSpec;

use super::edit::{Pass, run};
use super::resolve::{
    comp_frame, grade_of, need, resolve, resolve_clip, resolve_clips, speed_at, target_of,
    time_or_playhead,
};
use super::*;
use vidcut_project::lookup;
use vidcut_project::lookup::grade::GradeOf;

pub type Models = (
    Vec<vidcut_project::model::Retime>,
    Vec<vidcut_project::model::Upscaler>,
);

pub fn models_used(p: &Project, sheet_id: &SheetId) -> Models {
    let clips: Vec<ClipId> = p.tracks(sheet_id).every_clip().map(|c| c.id).collect();
    let media = p.files_played(p.tracks(sheet_id).every_clip().map(|c| c.clip));
    let mut retimes = ops::ai_retimes(p, sheet_id, &clips);
    for r in ops::smooth_retimes(p, sheet_id) {
        if !retimes.contains(&r) {
            retimes.push(r);
        }
    }
    (
        retimes,
        lookup::ai_upscalers(p, &media, &lookup::UpscaleSet::default()),
    )
}

pub fn models_after(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    settings: &EditSettings,
    pg: &vidcut_project::model::PowerGrades,
    now_ms: u64,
    playhead: Option<i64>,
) -> Result<Models> {
    let mut working = p.clone();
    let mut pg = pg.clone();
    let known = KnownValues::default();
    let mut used = Vec::new();
    let mut file_writes = Vec::new();
    let mut render_stills = Vec::new();
    let mut import_stills = Vec::new();
    let mut copy_stills = Vec::new();
    let mut export_stills = Vec::new();
    let mut write_sidecars = Vec::new();
    let mut remove_transcripts = Vec::new();
    let mut mask_puts = Vec::new();
    let mut remove_files = Vec::new();
    let mut save_voices = Vec::new();
    let mut calc = CalcCtx {
        settings,
        known: &known,
        used: &mut used,
        file_writes: &mut file_writes,
        render_stills: &mut render_stills,
        import_stills: &mut import_stills,
        copy_stills: &mut copy_stills,
        export_stills: &mut export_stills,
        write_sidecars: &mut write_sidecars,
        remove_transcripts: &mut remove_transcripts,
        mask_puts: &mut mask_puts,
        remove_files: &mut remove_files,
        save_voices: &mut save_voices,
        now_ms,
        step: 0,
    };
    match run(
        &mut working,
        &mut pg,
        request,
        &mut calc,
        playhead,
        Pass::DryRun,
        None,
    ) {
        Ok(_) => {}
        Err(Missing::Need(need)) => {
            return Err(Error::usage(need.conflict_message()));
        }
        Err(Missing::Err(e)) => return Err(e),
    }
    let (retimes, upscalers) = models_used(p, sheet_id);
    let (after, scaled) = models_used(&working, &working.open_sheet());
    Ok((
        after.into_iter().filter(|r| !retimes.contains(r)).collect(),
        scaled
            .into_iter()
            .filter(|u| !upscalers.contains(u))
            .collect(),
    ))
}

pub(crate) type SubjectLook = (Media, Subject, Look, bool);

pub(super) fn close_up_at(
    p: &Project,
    sheet_id: &SheetId,
    at: Option<&TimeSpec>,
    playhead: Option<i64>,
) -> Result<i64> {
    let at = match at {
        Some(t) => Some(resolve(p, sheet_id, t, playhead)?),
        None => playhead,
    };
    match p.marks(sheet_id).is_empty() {
        true => need(at, "at"),
        false => Ok(at.unwrap_or(0)),
    }
}

pub(super) fn close_up_look(p: &Project, clip: Timed<&Clip>) -> Option<(Media, Look, [f64; 4])> {
    let media = p.clip_media(&clip)?.clone();
    let v = media.info.video.as_ref()?;
    let sar = (v.sar[0], v.sar[1]);
    let frame = (p.width(), p.height());
    let fit =
        vidcut_project::place::mapped(p.scaling(), (v.width, v.height), sar, v.rotation, frame);
    let play = vidcut_project::pace::ClipPlay::of(p, &clip);
    let first = match media.is_still() {
        true => play.raw_media_frame(0),
        false => play.media_frame(0, p.clip_frames(&media).max(1)),
    };
    let rate = media.rate(p.settings.fps).as_f64();
    let look = subject_look(&media, rate, (first, first + 1));
    Some((media, look, fit))
}

pub(super) fn close_up_framing(
    calc: &CalcCtx<'_>,
    p: &Project,
    clip: Timed<&Clip>,
    zoom: f64,
    download: bool,
) -> Ask<ops::close_up::Framing> {
    let size = p.frame_size();
    let Some((media, look, fit)) = close_up_look(p, clip) else {
        return Ok(ops::close_up::framing(&[], [0.0; 4], size, zoom));
    };
    let found = calc.subjects(&media, Subject::Face, look, download)??;
    let faces = found.found.first().map_or(&[][..], Vec::as_slice);
    Ok(ops::close_up::framing(faces, fit, size, zoom))
}

pub fn close_up_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<SubjectLook> {
    let Request::Edit(EditCommand::EditCloseUp { at, download, .. }) = request else {
        return Vec::new();
    };
    let at = close_up_at(p, sheet_id, at.as_ref(), playhead).ok();
    let clip = at.and_then(|at| ops::close_up::target(p, sheet_id, at).ok().flatten());
    let look = clip.and_then(|c| close_up_look(p, c.view()));
    look.map(|(media, look, _)| (media, Subject::Face, look, *download))
        .into_iter()
        .collect()
}

pub(super) fn subject_look(media: &Media, fps: f64, frames: (i64, i64)) -> Look {
    let seen = if media.is_still() { (0, 1) } else { frames };
    vidcut_project::motion::look(media.origin(), fps, seen)
}

pub(super) fn track_start(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    (tracker, k, frame): (&str, u32, Option<i64>),
    playhead: Option<i64>,
    (way, length): (vidcut_project::model::TrackWay, Option<u32>),
) -> Result<(
    Media,
    ops::motion::Start,
    PlanSpec,
    vidcut_project::analysis::Follow,
)> {
    let frame = comp_frame(p, sheet_id, id, frame, playhead).ok_or_else(|| {
        Error::usage("motion.track needs `frame` (--frame): there is no playhead")
    })?;
    let start = ops::motion::start(p, sheet_id, id, (tracker, k), (frame, length))?;
    let media = p
        .clip(sheet_id, id)
        .and_then(|c| p.clip_media(c.clip))
        .cloned();
    let media = media.ok_or_else(|| Error::not_found(format!("{id} has no media")))?;
    let plan = PlanSpec::NodeInput {
        sheet: *sheet_id,
        clip: id,
        node: tracker.to_string(),
    };
    let (lo, hi) = start.reach.unwrap_or(start.frames);
    let follow = vidcut_project::analysis::Follow {
        at: start.frame - start.base,
        frames: (lo - start.base, hi - start.base),
        area: start.bounds.map(|v| v as f32),
        backward: way.backward(),
        forward: way.forward(),
        point: start.point.clone(),
        from: (start.select)
            .filter(|s| *s != start.frame)
            .map(|s| s - start.base),
    };
    Ok((media, start, plan, follow))
}

pub(crate) type TrackLook = (Media, PlanSpec, vidcut_project::analysis::Follow, bool);

pub fn still_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<PlanSpec> {
    let Request::Color(ColorCommand::GalleryGrab { at, .. }) = request else {
        return Vec::new();
    };
    let t = time_or_playhead(p, sheet_id, at.as_ref(), playhead)
        .ok()
        .flatten();
    let t = t.filter(|t| lookup::gallery::color_clip(p, sheet_id, *t).is_some());
    let t = t.filter(|_| p.compound_path.is_empty());
    t.and_then(|t| still_plan(p, sheet_id, t).ok())
        .into_iter()
        .collect()
}

pub(super) fn still_plan(_p: &Project, sheet_id: &SheetId, t: i64) -> Result<PlanSpec> {
    Ok(PlanSpec::FlattenVideo {
        sheet: *sheet_id,
        from: t,
        to: t + 1,
    })
}

pub fn auto_color_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
    use_legacy: bool,
) -> Vec<(PlanSpec, bool)> {
    let Request::Color(ColorCommand::GradeAutoColor {
        target,
        node,
        at,
        tool,
    }) = request
    else {
        return Vec::new();
    };
    let of = target_of(p, sheet_id, target, playhead);
    let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead);
    let legacy = !*tool && use_legacy;
    let plan =
        of.and_then(|of| auto_color_plan(p, sheet_id, &of, (node.unwrap_or(1), legacy), at?));
    plan.into_iter().map(|p| (p, legacy)).collect()
}

pub fn qualifier_pick_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<PlanSpec> {
    let Request::Color(ColorCommand::GradeQualifierPick(vidcut_commands::GradeQualifierPick {
        target,
        node,
        at,
        ..
    })) = request
    else {
        return Vec::new();
    };
    let of = target_of(p, sheet_id, target, playhead);
    let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead);
    let plan = of.and_then(|of| pick_plan(p, sheet_id, &of, node.unwrap_or(1), at?));
    plan.into_iter().collect()
}

pub(super) fn pick_plan(
    p: &Project,
    sheet_id: &SheetId,
    of: &lookup::grade::GradeOf,
    n: u32,
    at: Option<i64>,
) -> Result<PlanSpec> {
    let reads = ("the picker", "grade.qualifier.pick");
    node_input_plan(p, sheet_id, of, (n, at, reads), |c, q| {
        if q.mode == vidcut_project::model::QualifierMode::Hsl {
            return Err(Error::invalid(format!(
                "node {n} has the HSL qualifier: the picker works in RGB, LUM and 3D"
            )));
        }
        *c = vidcut_project::model::Corrector::default();
        Ok(())
    })
}

pub(super) fn auto_color_plan(
    p: &Project,
    sheet_id: &SheetId,
    of: &lookup::grade::GradeOf,
    (n, legacy): (u32, bool),
    at: Option<i64>,
) -> Result<PlanSpec> {
    let reads = ("Auto Color", "grade.auto_color");
    node_input_plan(p, sheet_id, of, (n, at, reads), |c, _| {
        match legacy {
            false => *c = vidcut_project::model::Corrector::default(),
            true => {
                let usual = vidcut_project::model::Corrector::default();
                (c.lift, c.gain) = (usual.lift, usual.gain);
            }
        }
        Ok(())
    })
}

pub(super) fn node_input_plan(
    p: &Project,
    sheet_id: &SheetId,
    of: &lookup::grade::GradeOf,
    (n, at, (what, method)): (u32, Option<i64>, (&str, &str)),
    reset: impl FnOnce(
        &mut vidcut_project::model::Corrector,
        &vidcut_project::model::Qualifier,
    ) -> Result<()>,
) -> Result<PlanSpec> {
    let Some(id) = of.clip() else {
        return Err(Error::invalid(format!(
            "{what} works on the grade of a clip"
        )));
    };
    let t = at
        .ok_or_else(|| Error::usage(format!("{method} needs `at` (--at): there is no playhead")))?;
    let c = p
        .clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if t < c.start || t >= c.end() {
        return Err(Error::invalid(format!(
            "{id} is not at frame {t}: {what} reads a frame of the clip"
        )));
    }
    let frame = ops::grade::frame_of(p, sheet_id, of, t)?;
    let mut g = lookup::grade::stored(p, sheet_id, of)?
        .at(frame as f64)
        .into_owned();
    let d = g.node_mut(n).ok_or_else(|| lookup::grade::no_node(n))?;
    if d.locked {
        return Err(lookup::grade::locked(n));
    }
    let q = d.qualifier.clone();
    match &mut d.tool {
        vidcut_project::model::GradeTool::Corrector(c) => reset(c, &q)?,
        _ => return Err(Error::invalid(format!("node {n} is a mixer"))),
    }
    g.output = Some(vidcut_project::model::GradeLink::picture(n));
    g.alpha = None;
    solo_plan(p, sheet_id, of, (Some(frame), (t, t + 1)), g)
}

pub(super) fn solo_plan(
    p: &Project,
    sheet_id: &SheetId,
    of: &lookup::grade::GradeOf,
    (frame, (t0, t1)): (Option<i64>, (i64, i64)),
    g: vidcut_project::model::Grade,
) -> Result<PlanSpec> {
    use vidcut_project::grade::GroupGrade;
    use vidcut_project::model::Grade;
    let id = (of.clip()).ok_or_else(|| Error::invalid("the timeline grade has no clip to read"))?;
    let size = p.frame_size();
    let at = |w: &Grade| match frame {
        Some(f) => w.at(f as f64).into_owned(),
        None => w.clone(),
    };
    let own = lookup::grade::whole(p, sheet_id, id)?.map(|w| at(&w));
    let group = lookup::color_groups::side_of(p, sheet_id, id, GroupGrade::Pre).ok();
    let pre = group.flatten().map(|g| at(&g));
    let (pre, g) = match of {
        GradeOf::Clip(_, layer) => {
            let clip = (own.unwrap_or_else(|| Grade::usual(size))).below(*layer, g, size);
            (pre, Some(clip))
        }
        GradeOf::Group(_, GroupGrade::Pre) => (Some(g), None),
        GradeOf::Timeline => (None, Some(g)),
        GradeOf::Group(_, GroupGrade::Post) => (
            pre,
            vidcut_project::grade::around(None, own.as_ref(), Some(&g), size),
        ),
    };
    let first = matches!(of, GradeOf::Group(_, GroupGrade::Pre));
    solo_render(p, sheet_id, id, (pre, g, first), (t0, t1))
}

pub(super) fn ungraded_plan(
    p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    frames: (i64, i64),
) -> Result<PlanSpec> {
    solo_render(p, sheet_id, id, (None, None, true), frames)
}

pub(super) fn solo_render(
    _p: &Project,
    sheet_id: &SheetId,
    id: ClipId,
    (pre, g, first): (
        Option<vidcut_project::model::Grade>,
        Option<vidcut_project::model::Grade>,
        bool,
    ),
    (t0, t1): (i64, i64),
) -> Result<PlanSpec> {
    Ok(PlanSpec::Solo {
        sheet: *sheet_id,
        clip: id,
        pre,
        grade: g,
        first,
        from: t0,
        to: t1,
    })
}

pub(super) struct FindPlan {
    pub(super) id: ClipId,
    pub(super) media: Media,
    pub(super) subject: Subject,
    pub(super) rules: vidcut_project::motion::Join,
    pub(super) frames: (i64, i64),
    pub(super) rate: f64,
    pub(super) look: Look,
}

pub(super) fn find_plan(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Result<FindPlan> {
    let Request::Picture(PictureCommand::MotionFind(vidcut_commands::MotionFind {
        clip,
        node,
        subject,
        model,
        replace,
        size,
        start,
        keep,
        overlap,
        wait,
        shortest,
        steady,
        ..
    })) = request
    else {
        return Err(Error::invalid("not a motion.find request"));
    };
    let asked = vidcut_project::model::FindValues {
        subject: *subject,
        model: *model,
        size: *size,
        start: *start,
        keep: *keep,
        overlap: *overlap,
        wait: *wait,
        shortest: *shortest,
        steady: *steady,
    };
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let kept = ops::motion::find_values(p, sheet_id, id, node).unwrap_or_default();
    let values = asked.over(kept);
    let subject = values.subject.unwrap_or_default();
    let rules = vidcut_project::motion::Join::of(subject).with(&values);
    if let Some(why) = rules.problem() {
        return Err(Error::usage(why));
    }
    let model = match model {
        Some(m) => *m,
        None => kept.model.unwrap_or_default().for_subject(subject),
    };
    finder_checked(model, subject, values.size)?;
    ops::motion::findable(p, sheet_id, id, node, subject, *replace)?;
    let c = p.clip(sheet_id, id);
    let media = c.and_then(|c| Some((p.clip_media(&c).cloned()?, c)));
    let (media, c) = media.ok_or_else(|| Error::not_found(format!("{id} has no media")))?;
    let (frames, rate) = ops::motion::file_frames(p, &c);
    let look = Look {
        side: values.size,
        model,
        ..subject_look(&media, rate, frames)
    };
    Ok(FindPlan {
        id,
        media,
        subject,
        rules,
        frames,
        rate,
        look,
    })
}

pub fn subject_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<SubjectLook> {
    let Request::Picture(PictureCommand::MotionFind(vidcut_commands::MotionFind {
        download, ..
    })) = request
    else {
        return Vec::new();
    };
    let plan = find_plan(p, sheet_id, request, playhead).ok();
    plan.map(|f| (f.media, f.subject, f.look, *download))
        .into_iter()
        .collect()
}

pub fn smart_switch_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> ops::smart_switch::SmartSwitchLooks {
    match smart_switch_asked(p, sheet_id, request, playhead) {
        Some(Ok((ids, at, settings))) => ops::smart_switch::looks(p, sheet_id, &ids, at, &settings),
        _ => Default::default(),
    }
}

type SmartSwitchAsked = (
    Vec<ClipId>,
    Option<i64>,
    vidcut_commands::SmartSwitchSettings,
);

pub(super) fn smart_switch_asked(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Option<Result<SmartSwitchAsked>> {
    let Request::Timeline(TimelineCommand::MulticamSmartSwitch(
        vidcut_commands::MulticamSmartSwitch {
            clips,
            at,
            min_duration,
            delay,
            auto_wide,
            wide_angle,
            wide_frequency,
            wide_intro_outro,
            wide_silence,
            switch,
            quality,
            audio_only,
            download,
        },
    )) = request
    else {
        return None;
    };
    let settings = vidcut_commands::SmartSwitchSettings {
        min_duration: *min_duration,
        delay: *delay,
        auto_wide: *auto_wide,
        wide_angle: wide_angle.clone(),
        wide_frequency: *wide_frequency,
        wide_intro_outro: *wide_intro_outro,
        wide_silence: *wide_silence,
        switch: *switch,
        quality: *quality,
        audio_only: *audio_only,
        download: *download,
    };
    let asked = match clips.is_empty() {
        true => speed_at(p, sheet_id, at.as_ref(), playhead, "multicam.smart_switch")
            .map(|at| (Vec::new(), Some(at))),
        false => resolve_clips(p, sheet_id, clips, playhead).map(|ids| (ids, None)),
    };
    Some(asked.map(|(ids, at)| (ids, at, settings)))
}

pub fn find_subject(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Option<Subject> {
    find_plan(p, sheet_id, request, playhead)
        .ok()
        .map(|f| f.subject)
}

pub(super) struct StabilizePlan {
    pub(super) id: ClipId,
    pub(super) media: Vec<Media>,
    pub(super) plan: PlanSpec,
    pub(super) look: vidcut_project::analysis::Shaky,
    pub(super) stabilization: vidcut_project::model::Stabilization,
    pub(super) shot: vidcut_project::stabilize::Shot,
}

pub(super) fn stabilize_plan(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Result<StabilizePlan> {
    let Request::Picture(PictureCommand::PictureStabilize(vidcut_commands::PictureStabilize {
        clip,
        mode,
        camera_lock,
        zoom,
        cropping_ratio,
        smooth,
        strength,
    })) = request
    else {
        return Err(Error::invalid("not a picture.stabilize request"));
    };
    let id = resolve_clip(p, sheet_id, clip, playhead)?;
    let set = vidcut_commands::StabilizationSet {
        mode: *mode,
        camera_lock: *camera_lock,
        zoom: *zoom,
        cropping_ratio: *cropping_ratio,
        smooth: *smooth,
        strength: *strength,
        on: None,
    };
    let (media, stabilization) = ops::picture::stabilizable(p, sheet_id, id, &set)?;
    let c = p
        .clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let frames = vidcut_project::composition::Frames::of(p, c);
    let plan = PlanSpec::OwnPicture {
        sheet: *sheet_id,
        clip: id,
    };
    let look = vidcut_project::analysis::Shaky {
        mode: stabilization.values.mode,
        frames: (
            frames.mark_in - frames.first,
            frames.mark_out - frames.first + 1,
        ),
    };
    let height = vidcut_project::composition::composition_size(p, &c).1;
    let fps = frames
        .clock
        .rates
        .filter(|_| !c.is_adjustment())
        .map_or(p.flat_settings().fps, |[_, to]| to);
    let shot = vidcut_project::stabilize::Shot {
        first: frames.zero + frames.mark_in,
        fps: fps.as_f64(),
        height: f64::from(height),
    };
    Ok(StabilizePlan {
        id,
        media,
        plan,
        look,
        stabilization,
        shot,
    })
}

pub(crate) type StabilizeLook = (Vec<Media>, PlanSpec, vidcut_project::analysis::Shaky);

pub(super) struct LensPlan {
    pub(super) id: ClipId,
    pub(super) media: Vec<Media>,
    pub(super) plan: PlanSpec,
    pub(super) frame: i64,
    pub(super) at: Option<i64>,
}

pub(super) fn lens_plans(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Result<Vec<LensPlan>> {
    let Request::Picture(PictureCommand::PictureAnalyzeLens { clips, at }) = request else {
        return Err(Error::invalid("not a picture.analyze_lens request"));
    };
    let ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let at = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let media = lookup::picture::lens_analyzable(p, sheet_id, id)?;
        let c = p
            .clip(sheet_id, id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        let frames = vidcut_project::composition::Frames::of(p, c);
        let plan = PlanSpec::LensSource {
            sheet: *sheet_id,
            clip: id,
        };
        let max_frame = (frames.last - frames.first).max(0);
        let effective_at = at
            .filter(|&t| t >= c.start && t < c.end())
            .unwrap_or_else(|| c.start + (c.duration - 1).max(0) / 2);
        let target = frames.clock.frame(c.content_at(effective_at)) - frames.zero;
        let frame = (target - frames.first).clamp(0, max_frame);
        out.push(LensPlan {
            id,
            media,
            plan,
            frame,
            at: Some(effective_at),
        });
    }
    Ok(out)
}

pub(crate) type LensLook = (Vec<Media>, PlanSpec, i64);

pub fn lens_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<LensLook> {
    lens_plans(p, sheet_id, request, playhead)
        .unwrap_or_default()
        .into_iter()
        .map(|l| (l.media, l.plan, l.frame))
        .collect()
}

pub(super) struct WindowRun {
    pub(super) of: lookup::grade::GradeOf,
    pub(super) n: u32,
    pub(super) i: usize,
    pub(super) start: i64,
    pub(super) media: Vec<Media>,
    pub(super) plan: PlanSpec,
    pub(super) look: vidcut_project::analysis::WindowLook,
}

pub(super) fn window_run(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Result<WindowRun> {
    let Request::Color(ColorCommand::GradeWindowTrackRun(vidcut_commands::GradeWindowTrackRun {
        clip,
        layer,
        node,
        window,
        at,
        way,
        length,
        finds,
    })) = request
    else {
        return Err(Error::invalid("not a grade.window.track.run request"));
    };
    let finds = (finds.clone()).unwrap_or_else(|| vidcut_project::model::WindowFind::ALL.to_vec());
    if finds.is_empty() {
        return Err(Error::usage(
            "give at least one move in `finds`: pan, tilt, zoom, rotate or perspective",
        ));
    }
    let of = grade_of(p, sheet_id, clip, (false, *layer, None), playhead)?;
    let lookup::grade::GradeOf::Clip(id, _) = &of else {
        return Err(Error::invalid("the tracker works on the grade of a clip"));
    };
    let c = p
        .clip(sheet_id, *id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let t = time_or_playhead(p, sheet_id, at.as_ref(), playhead)?
        .ok_or_else(|| Error::usage("give `at`, the frame where the run starts"))?;
    if t < c.start || t >= c.end() {
        return Err(Error::invalid(format!(
            "{id} is not at frame {t}: the run starts on a frame of the clip"
        )));
    }
    let g = lookup::grade::stored(p, sheet_id, &of)?;
    let d = g.node(*node).ok_or_else(|| lookup::grade::no_node(*node))?;
    if d.locked {
        return Err(lookup::grade::locked(*node));
    }
    let w = d.windows.get(*window).ok_or_else(|| {
        Error::not_found(format!(
            "node {node} has {} windows: there is no window {window}",
            d.windows.len()
        ))
    })?;
    if matches!(w.shape, vidcut_project::model::WindowShape::Gradient { .. }) {
        return Err(Error::invalid("a gradient window takes no track"));
    }
    let reach = length.map_or(i64::MAX, i64::from);
    let t0 = match way.backward() {
        true => t.saturating_sub(reach).max(c.start),
        false => t,
    };
    let t1 = match way.forward() {
        true => t.saturating_add(reach).min(c.end() - 1) + 1,
        false => t + 1,
    };
    if t1 - t0 < 2 {
        return Err(Error::invalid(format!(
            "the run from frame {t} reaches no other frame of {id}"
        )));
    }
    let start = ops::grade::frame_of(p, sheet_id, &of, t)?;
    let shown = vidcut_project::model::GradeWindow {
        track: w.track.as_ref().and_then(|k| k.held(start)),
        ..w.placed_at(start as f64).bounded()
    };
    let region = vidcut_project::window_key::region(&shown, p.frame_size());
    if region.len() < 3 {
        return Err(Error::invalid(format!(
            "window {window} of node {node} has no area to track"
        )));
    }
    let plan = ungraded_plan(p, sheet_id, *id, (t0, t1))?;
    let media = p.clip_media(&c).cloned().into_iter().collect();
    let look = vidcut_project::analysis::WindowLook {
        at: t - t0,
        frames: (0, t1 - t0),
        way: *way,
        finds,
        region,
        middle: vidcut_project::window_key::middle(&shown, p.frame_size()),
    };
    Ok(WindowRun {
        of,
        n: *node,
        i: *window,
        start: t0,
        media,
        plan,
        look,
    })
}

pub(crate) type WindowTrackLook = (Vec<Media>, PlanSpec, vidcut_project::analysis::WindowLook);

pub fn window_track_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<WindowTrackLook> {
    let run = window_run(p, sheet_id, request, playhead).ok();
    run.map(|r| (r.media, r.plan, r.look)).into_iter().collect()
}

pub(super) fn window_tracked(
    p: &mut Project,
    sheet_id: &SheetId,
    request: &Request,
    calc: &CalcCtx<'_>,
    playhead: Option<i64>,
) -> Ask<vidcut_commands::GradeWindowTrackRunAnswer> {
    let run = window_run(p, sheet_id, request, playhead)?;
    let flow = calc.window_flow(p, &run.media, &run.plan, run.look.clone())??;
    let size = p.frame_size();
    let at = run.start + run.look.at;
    let first = ops::grade::frame_of(p, sheet_id, &run.of, at)?;
    let g = lookup::grade::stored(p, sheet_id, &run.of)?;
    let held = (g.node(run.n).and_then(|d| d.windows.get(run.i)))
        .and_then(|w| w.track.as_ref())
        .and_then(|k| k.at(first))
        .unwrap_or(vidcut_project::stabilize::SAME);
    let ahead = (run.look.at..flow.first + flow.matrices.len() as i64).map(|k| k - flow.first);
    let behind = (flow.first..run.look.at).rev().map(|k| k - flow.first);
    let mut put: Vec<(i64, [f64; 9])> = Vec::new();
    for k in ahead.chain(behind) {
        let Some(m) = flow.matrices.get(k as usize) else {
            continue;
        };
        let f = ops::grade::frame_of(p, sheet_id, &run.of, run.start + flow.first + k)?;
        if put.iter().any(|v| v.0 == f) {
            continue;
        }
        let moved = vidcut_project::window_key::on_middle(m, size);
        put.push((f, vidcut_project::stabilize::times(&moved, &held)));
    }
    let [lo, hi] =
        ops::grade_windows::track_run(p, sheet_id, &run.of, (run.n, run.i), (first, &put))?;
    Ok(vidcut_commands::GradeWindowTrackRunAnswer {
        first: lo,
        last: hi,
        whole: flow.whole,
    })
}

pub fn stabilize_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<StabilizeLook> {
    let plan = stabilize_plan(p, sheet_id, request, playhead).ok();
    plan.map(|s| (s.media, s.plan, s.look))
        .into_iter()
        .collect()
}

pub(super) enum Follows {
    Subject {
        subject: Option<Subject>,
        look: Look,
        span: (i64, i64),
        rate: f64,
    },
    Reference {
        plan: Box<PlanSpec>,
        follow: vidcut_project::analysis::Follow,
        base: i64,
    },
}

pub(super) struct ReframePlan {
    pub(super) id: ClipId,
    pub(super) media: Media,
    pub(super) follows: Follows,
    pub(super) files: Vec<i64>,
    pub(super) frames: Vec<vidcut_project::reframe::Frame>,
    pub(super) shape: vidcut_project::reframe::Shape,
    pub(super) rules: vidcut_project::reframe::Rules,
    pub(super) download: bool,
}

pub(super) fn finder_checked(
    model: vidcut_project::model::FindModel,
    subject: Subject,
    size: Option<u32>,
) -> Result<()> {
    if !model.finds(subject) {
        return Err(Error::usage(format!(
            "the {} model (--model) finds only faces",
            model.name()
        )));
    }
    let sides = vidcut_project::analysis::SIDES;
    if size.is_some_and(|s| !(sides.0..=sides.1).contains(&s)) {
        return Err(Error::usage(format!(
            "size (--size) is from {} to {} pixels",
            sides.0, sides.1
        )));
    }
    Ok(())
}

pub(super) fn reframe_rules(request: &Request) -> Result<vidcut_project::reframe::Rules> {
    let Request::Picture(PictureCommand::PictureReframe(vidcut_commands::PictureReframe {
        mode,
        smooth,
        tolerance,
        ..
    })) = request
    else {
        return Err(Error::invalid("not a picture.reframe request"));
    };
    let (sl, sh) = vidcut_project::motion::Reframed::SMOOTH;
    let smooth = smooth.unwrap_or(vidcut_project::motion::Reframed::USUAL_SMOOTH);
    if !(sl..=sh).contains(&smooth) {
        return Err(Error::usage(format!(
            "smooth (--smooth) is from {sl} to {sh} seconds"
        )));
    }
    let (tl, th) = vidcut_project::reframe::TOLERANCE;
    let tolerance = tolerance.unwrap_or(vidcut_project::reframe::USUAL_TOLERANCE);
    if !(tl..=th).contains(&tolerance) {
        return Err(Error::usage(format!(
            "tolerance (--tolerance) is from {tl} to {th} pixels"
        )));
    }
    Ok(vidcut_project::reframe::Rules {
        mode: *mode,
        smooth,
        tolerance,
    })
}

pub(super) fn reframe_frames(
    p: &Project,
    c: Timed<&Clip>,
) -> (Vec<i64>, Vec<vidcut_project::reframe::Frame>) {
    let f = vidcut_project::composition::Frames::of(p, c);
    let (fps, pace) = (p.fps().as_f64(), c.pace());
    let picture = c.picture.clone().unwrap_or_default();
    let mut files = Vec::new();
    let mut frames = Vec::new();
    let whole = vidcut_project::model::ZoomBox {
        center: vidcut_project::model::Picture::MIDDLE,
        size: 1.0,
    };
    let file = |t: i64| f.file(f.at(t)) as f64;
    let source = |t: i64| (c.source_pos() + pace.walk((t - c.start) as f64)) / fps;
    let (first, last) = (c.start, c.end() - 1);
    let (file_from, file_to) = (file(first), file(last));
    let (source_from, source_to) = (source(first), source(last));
    let span = (last - first).max(1) as f64;
    for t in c.start..c.end() {
        let key = c.key_at(t as f64).round() as i64;
        let at = key as f64;
        let share = (t - c.start) as f64 / c.duration.max(1) as f64;
        let even = (t - first) as f64 / span;
        files.push((file_from + (file_to - file_from) * even).round() as i64);
        frames.push(vidcut_project::reframe::Frame {
            key,
            source: source_from + (source_to - source_from) * even,
            seen: None,
            cut: false,
            zoom: picture.scale_at(at),
            anchor: picture.pivot_at(at),
            turn: picture.turn_at(at).to_radians(),
            zoomed: picture.dynamic_zoom.map_or(whole, |z| z.at(share)),
            now: picture.place_at(at),
        });
    }
    (files, frames)
}

pub(super) fn reframe_shape(
    p: &Project,
    c: &Clip,
    media: &Media,
) -> vidcut_project::reframe::Shape {
    let (w, h) = (p.width(), p.height());
    let picture = c.picture.clone().unwrap_or_default();
    let size = media.info.video.as_ref().map_or([1.0; 2], |v| {
        let scaling = picture.scaling.or(p.scaling());
        let sar = (v.sar[0], v.sar[1]);
        let [_, _, mw, mh] =
            vidcut_project::place::mapped(scaling, (v.width, v.height), sar, v.rotation, (w, h));
        [mw / f64::from(w), mh / f64::from(h)]
    });
    vidcut_project::reframe::Shape {
        size,
        flip: [picture.flip_horizontal, picture.flip_vertical],
        pixels: [f64::from(w), f64::from(h)],
        fps: p.fps().as_f64(),
    }
}

pub(super) fn reframe_reference(
    p: &Project,
    sheet_id: &SheetId,
    c: Timed<&Clip>,
    (shape, frames): (
        &vidcut_project::reframe::Shape,
        &[vidcut_project::reframe::Frame],
    ),
    area: &vidcut_project::speech::ReframeBox,
    at: i64,
) -> Result<Follows> {
    let inside = |v: f64| v.is_finite() && v > 0.0 && v <= 1.0;
    if !area.center.iter().all(|v| v.is_finite()) || !area.size.iter().all(|&v| inside(v)) {
        return Err(Error::usage(
            "the reference box (--reference) has a center and a size above 0 and at most 1",
        ));
    }
    if at < c.start || at >= c.end() {
        return Err(Error::invalid(format!(
            "{} is not at frame {at}: the reference box is on a frame of the clip",
            c.id
        )));
    }
    let frame = frames[(at - c.start) as usize];
    let seen = vidcut_project::reframe::Seen {
        center: area.center,
        size: area.size,
    };
    let picked = shape.picked(&frame, seen);
    let f = vidcut_project::composition::Frames::of(p, c);
    let base = f.file(f.first);
    let follow = vidcut_project::analysis::Follow {
        at: f.file(f.at(at)) - base,
        frames: (f.file(f.mark_in) - base, f.file(f.mark_out) + 1 - base),
        area: [
            picked.center[0],
            picked.center[1],
            picked.size[0],
            picked.size[1],
        ]
        .map(|v| v as f32),
        backward: true,
        forward: true,
        point: None,
        from: None,
    };
    let plan = Box::new(PlanSpec::OwnPicture {
        sheet: *sheet_id,
        clip: c.id,
    });
    Ok(Follows::Reference { plan, follow, base })
}

pub(super) fn reframe_plans(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Result<Vec<ReframePlan>> {
    let Request::Picture(PictureCommand::PictureReframe(vidcut_commands::PictureReframe {
        clips,
        reference,
        at,
        subject,
        model,
        size,
        download,
        ..
    })) = request
    else {
        return Err(Error::invalid("not a picture.reframe request"));
    };
    let rules = reframe_rules(request)?;
    if reference.is_some() && subject.is_some() {
        return Err(Error::usage(
            "give a reference box (--reference) or a subject (--subject), not both",
        ));
    }
    if at.is_some() && reference.is_none() {
        return Err(Error::usage(
            "a frame (--at) goes with a reference box (--reference)",
        ));
    }
    match subject {
        Some(subject) => finder_checked(*model, *subject, *size)?,
        None if size.is_some() || *model != vidcut_project::model::FindModel::Fast => {
            return Err(Error::usage(
                "model (--model) and size (--size) go with a subject (--subject)",
            ));
        }
        None => {}
    }
    let mut ids = resolve_clips(p, sheet_id, &clips.to_vec(), playhead)?;
    let mut seen = HashSet::new();
    ids.retain(|id| seen.insert(*id));
    if reference.is_some() && ids.len() != 1 {
        return Err(Error::usage(
            "a reference box (--reference) frames one clip",
        ));
    }
    let mut out = Vec::new();
    for id in ids {
        let media = lookup::picture::reframable(p, sheet_id, id)?;
        let c = p
            .clip(sheet_id, id)
            .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
        let (files, frames) = reframe_frames(p, c);
        let shape = reframe_shape(p, &c, &media);
        let follows = match reference {
            Some(area) => {
                let at = match at {
                    Some(t) => resolve(p, sheet_id, t, playhead)?,
                    None => need(playhead, "at")?,
                };
                reframe_reference(p, sheet_id, c, (&shape, &frames), area, at)?
            }
            None => {
                let (span, rate) = ops::motion::file_frames(p, &c);
                let look = Look {
                    side: *size,
                    model: *model,
                    ..subject_look(&media, rate, span)
                };
                Follows::Subject {
                    subject: *subject,
                    look,
                    span,
                    rate,
                }
            }
        };
        out.push(ReframePlan {
            id,
            media,
            follows,
            files,
            frames,
            shape,
            rules,
            download: *download,
        });
    }
    Ok(out)
}

pub(super) fn reframe_move(
    p: &Project,
    calc: &CalcCtx<'_>,
    r: &ReframePlan,
) -> Ask<vidcut_project::motion::Reframed> {
    let mut frames = r.frames.clone();
    let seen = match &r.follows {
        Follows::Subject {
            subject,
            look,
            span,
            rate,
        } => {
            let found = match subject {
                Some(s) => calc.subjects(&r.media, *s, *look, r.download)??,
                None => calc.salience(&r.media, *look, r.download)??,
            };
            let origin = r.media.origin();
            let shown = |f: i64| vidcut_project::motion::shown_time(origin, *rate, f);
            let cuts: Vec<bool> = (0..r.files.len())
                .map(|t| t > 0 && found.cut(shown(r.files[t - 1]), shown(r.files[t])))
                .collect();
            for (f, cut) in frames.iter_mut().zip(&cuts) {
                f.cut = *cut;
            }
            match subject {
                Some(s) => {
                    let rules = vidcut_project::motion::Join::of(*s);
                    let paths =
                        vidcut_project::motion::joined(&found, origin, *rate, *span, &rules);
                    vidcut_project::reframe::found(&paths, &r.files, &cuts)
                }
                None => {
                    let times: Vec<f64> = r.files.iter().map(|&f| shown(f)).collect();
                    vidcut_project::reframe::salient(&found, &times)
                }
            }
        }
        Follows::Reference { plan, follow, base } => {
            let found = calc.tracked(p, &r.media, plan, follow.clone(), r.download)??;
            vidcut_project::reframe::tracked(&found, *base, &r.files)
        }
    };
    for (f, s) in frames.iter_mut().zip(seen) {
        f.seen = s;
    }
    Ok(vidcut_project::reframe::moved(&frames, &r.shape, &r.rules))
}

pub(crate) type SalientLook = (Media, Look, bool);

pub enum ReframeLook {
    Subject(SubjectLook),
    Salient(SalientLook),
    Track(Box<TrackLook>),
}

pub fn reframe_looks(
    p: &Project,
    sheet_id: &SheetId,
    request: &Request,
    playhead: Option<i64>,
) -> Vec<ReframeLook> {
    let plans = reframe_plans(p, sheet_id, request, playhead).unwrap_or_default();
    plans
        .into_iter()
        .map(|r| match r.follows {
            Follows::Subject {
                subject: Some(subject),
                look,
                ..
            } => ReframeLook::Subject((r.media, subject, look, r.download)),
            Follows::Subject {
                subject: None,
                look,
                ..
            } => ReframeLook::Salient((r.media, look, r.download)),
            Follows::Reference { plan, follow, .. } => {
                ReframeLook::Track(Box::new((r.media, *plan, follow, r.download)))
            }
        })
        .collect()
}
