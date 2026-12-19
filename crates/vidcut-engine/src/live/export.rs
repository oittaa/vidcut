use crate::env::{AvEnv, Hand};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use vidcut_base::{Error, Result};
use vidcut_commands::{
    ClipRef, ColorCommand, EditCommand, Envelope, ExportCommand, MediaCommand, OneOrMany,
    PictureCommand, ProjectCommand, Request, Response, SoundCommand, TimelineCommand,
    WindowCommand,
};
use vidcut_core::editor::{Env, resolve_clip};
use vidcut_project::Project;
use vidcut_project::export::ExportParams;
use vidcut_project::model::{ChangedId, ClipId, MediaId, RenderJobId, RenderStatus};
use vidcut_project::sources::Sources;
use vidcut_project::speech::Detect;
use vidcut_project::time::TimeSpec;
use vidcut_system::dirs;
use vidcut_system::threads::Work;

use super::helpers::*;
use super::*;
use vidcut_project::lookup;

impl Live {
    pub(super) fn models_missing(&self, request: &Request) -> vidcut_core::editor::Models {
        let sheet_id = &self.sheet();
        let Some(open) = self.project.as_ref() else {
            return Default::default();
        };
        let playhead = Some(self.player.position(TIMELINE));
        let env = AvEnv::new();
        let settings = env.settings_for(request);
        let after = vidcut_core::editor::models_after(
            open.project(),
            sheet_id,
            request,
            &settings,
            &env,
            playhead,
        );
        let (retimes, upscalers) = after.unwrap_or_default();
        let dir = dirs::models();
        (
            retimes
                .into_iter()
                .filter(|r| !vidcut_ai::interpolate::needed(&dir, *r).is_empty())
                .collect(),
            upscalers
                .into_iter()
                .filter(|u| !vidcut_ai::upscale::needed(&dir, *u).is_empty())
                .collect(),
        )
    }

    pub(super) fn ai_missing(
        &self,
        media: &[MediaId],
        on: Option<bool>,
        upscaler: Option<vidcut_project::model::MediaUpscaler>,
    ) -> Vec<vidcut_project::model::Upscaler> {
        let Some(open) = self.project.as_ref() else {
            return Vec::new();
        };
        let set = lookup::UpscaleSet {
            on,
            sharpness: None,
            upscaler,
        };
        lookup::ai_upscalers(open.project(), media, &set)
            .into_iter()
            .filter(|u| !vidcut_ai::upscale::needed(&dirs::models(), *u).is_empty())
            .collect()
    }

    pub(super) fn duck_measure(&self, envelope: &Envelope) -> Option<Measure> {
        let sheet_id = &self.sheet();
        let p = self.project.as_ref()?.project();
        let Request::Timeline(TimelineCommand::TrackSet(vidcut_commands::TrackSet {
            track,
            duck: Some(Some(set)),
            download,
            voice_isolation,
            voice_isolation_on,
            ..
        })) = &envelope.request
        else {
            return None;
        };
        let track_ref = match track {
            vidcut_commands::AnyTrackRef::Id(vidcut_project::model::AnyTrackId::Track(id)) => {
                vidcut_commands::TrackRef::Id(*id)
            }
            vidcut_commands::AnyTrackRef::Slot(vidcut_project::model::AnyTrackSlot::Track(
                slot,
            )) => vidcut_commands::TrackRef::Slot(*slot),
            vidcut_commands::AnyTrackRef::Name(name) => {
                vidcut_commands::TrackRef::Name(name.clone())
            }
            vidcut_commands::AnyTrackRef::Id(vidcut_project::model::AnyTrackId::Subtitle(_))
            | vidcut_commands::AnyTrackRef::Slot(vidcut_project::model::AnyTrackSlot::Subtitle(
                _,
            )) => return None,
        };
        let track_id = vidcut_core::editor::resolve_track(p, sheet_id, &track_ref).ok()?;
        let d = vidcut_core::editor::patch_duck(p, sheet_id, track_id, set).ok()?;
        let isolate = lookup::isolation_runs(*voice_isolation_on, *voice_isolation)
            && *download
            && !vidcut_ai::isolate::needed(&dirs::models()).is_empty();
        let detect = d.detect();
        let kept = self.duck_kept.lock();
        let kept = kept.unwrap_or_else(PoisonError::into_inner);
        let needed: Vec<(vidcut_project::model::Media, u32)> = match d.on {
            true => vidcut_plan::render::ducking::sounds(p, sheet_id, track_id, &d)
                .ok()?
                .into_iter()
                .filter(|(m, _)| !self.missing.contains(&m.id))
                .filter(|(m, s)| !kept.contains(&crate::env::measure_key(m, *s, detect)))
                .map(|(m, s)| (m.clone(), s))
                .collect(),
            false => Vec::new(),
        };
        if needed.is_empty() && !isolate {
            return None;
        }
        let download = *download;
        let tx = self.tx.clone();
        Some(plain(move || {
            if isolate {
                vidcut_ai::isolate::get_ready(&dirs::models(), true).map_err(|e| {
                    crate::export::av_error(&e, vidcut_base::ErrorCode::Media, String::new())
                })?;
            }
            let kept = needed
                .iter()
                .map(|(m, stream)| crate::env::measure_duck(m, *stream, detect, download))
                .collect::<Result<Vec<_>>>()?;
            let _ = tx.send(Msg::DuckHeard {
                measured: Vec::new(),
                kept,
                failed: None,
                failed_ids: Vec::new(),
            });
            Ok(())
        }))
    }

    pub(super) fn loudness_measure(&self, envelope: &Envelope) -> Option<Measure> {
        let sheet_id = &self.sheet();
        let p = self.project.as_ref()?.project();
        let Request::Edit(EditCommand::ClipNormalize(vidcut_commands::ClipNormalize {
            clips, ..
        })) = &envelope.request
        else {
            return None;
        };
        let playhead = Some(self.player.position(TIMELINE));
        let plans: Vec<_> = clips
            .to_vec()
            .iter()
            .filter_map(|r| resolve_clip(p, sheet_id, r, playhead).ok())
            .filter_map(|id| {
                let spec = vidcut_project::measure::PlanSpec::SoundAlone {
                    sheet: *sheet_id,
                    clip: id,
                };
                vidcut_plan::render::spec::build(p, &spec)
                    .ok()
                    .map(|_| spec)
            })
            .collect();
        if plans.is_empty() {
            return None;
        }
        let project = p.clone();
        Some(plain(move || {
            let env = AvEnv::new();
            for plan in &plans {
                env.loudness(&project, plan)?;
            }
            Ok(())
        }))
    }

    pub(super) fn measuring(&self, envelope: &Envelope) -> Option<Measure> {
        let sheet_id = &self.sheet();
        let p = self.project.as_ref()?.project();
        let playhead = Some(self.player.position(TIMELINE));
        if let Request::Picture(PictureCommand::MotionFind { .. })
        | Request::Edit(EditCommand::EditCloseUp { .. }) = &envelope.request
        {
            let mut looks =
                vidcut_core::editor::subject_looks(p, sheet_id, &envelope.request, playhead);
            looks.extend(vidcut_core::editor::close_up_looks(
                p,
                sheet_id,
                &envelope.request,
                playhead,
            ));
            return Some(plain(move || {
                for (media, subject, span, download) in &looks {
                    AvEnv::new().subjects(media, *subject, *span, *download)?;
                }
                Ok(())
            }));
        }
        if let Request::Timeline(TimelineCommand::MulticamSmartSwitch { .. }) = &envelope.request {
            let looks =
                vidcut_core::editor::smart_switch_looks(p, sheet_id, &envelope.request, playhead);
            if looks.envelopes.is_empty() && looks.faces.is_empty() {
                return None;
            }
            return Some(plain(move || {
                let env = AvEnv::new();
                for (media, stream, better) in &looks.envelopes {
                    env.smart_switch_envelope(media, *stream, *better)
                        .map(drop)?;
                }
                for (media, look, download) in &looks.faces {
                    env.subjects(
                        media,
                        vidcut_project::model::Subject::Face,
                        *look,
                        *download,
                    )
                    .map(drop)?;
                }
                Ok(())
            }));
        }
        if let Request::Color(ColorCommand::GalleryGrab { .. }) = &envelope.request {
            let looks = vidcut_core::editor::still_looks(p, sheet_id, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            let path = self.project.as_ref()?.store.path().to_path_buf();
            let project = p.clone();
            return Some(plain(move || {
                use vidcut_core::Env;
                let env = AvEnv::for_project(&path);
                for plan in &looks {
                    env.still(&project, plan, false)?;
                }
                Ok(())
            }));
        }
        if let Request::Color(ColorCommand::GradeAutoColor { .. }) = &envelope.request {
            let use_legacy =
                crate::preferences::load().is_ok_and(|p| p.color.use_legacy_auto_color);
            let looks = vidcut_core::editor::auto_color_looks(
                p,
                sheet_id,
                &envelope.request,
                playhead,
                use_legacy,
            );
            if looks.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(plain(move || {
                use vidcut_core::Env;
                for (plan, legacy) in &looks {
                    AvEnv::new().auto_balance(&project, plan, *legacy)?;
                }
                Ok(())
            }));
        }
        if let Request::Color(ColorCommand::GradeQualifierPick(
            vidcut_commands::GradeQualifierPick { place, places, .. },
        )) = &envelope.request
        {
            let mut pts = Vec::new();
            if let Some(p0) = place {
                pts.push(*p0);
            }
            pts.extend_from_slice(places);
            let looks =
                vidcut_core::editor::qualifier_pick_looks(p, sheet_id, &envelope.request, playhead);
            if looks.is_empty() || pts.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(plain(move || {
                use vidcut_core::Env;
                for plan in &looks {
                    AvEnv::new().picked_colors(&project, plan, &pts)?;
                }
                Ok(())
            }));
        }
        if let Request::Color(
            ColorCommand::GradeMaskClick { .. }
            | ColorCommand::GradeMaskSet { .. }
            | ColorCommand::GradeMaskClear { .. },
        ) = &envelope.request
        {
            let looks = vidcut_core::editor::mask_looks(p, sheet_id, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(plain(move || {
                let env = AvEnv::new();
                for need in &looks {
                    vidcut_core::editor::mask_made(&project, &env, need)?;
                }
                Ok(())
            }));
        }
        if let Request::Color(ColorCommand::GradeMaskRetrack { download }) = &envelope.request {
            let (_, looks) = vidcut_core::editor::mask_retrack_looks(p, sheet_id, *download);
            if looks.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(plain(move || {
                let env = AvEnv::new();
                for need in &looks {
                    vidcut_core::editor::mask_tracked(&project, &env, need)?;
                }
                Ok(())
            }));
        }
        if let Request::Color(ColorCommand::GradeMaskTrack { .. }) = &envelope.request {
            let looks =
                vidcut_core::editor::mask_track_looks(p, sheet_id, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(plain(move || {
                let env = AvEnv::new();
                for need in &looks {
                    vidcut_core::editor::mask_tracked(&project, &env, need)?;
                }
                Ok(())
            }));
        }
        if let Request::Picture(PictureCommand::PictureStabilize { .. }) = &envelope.request {
            let looks =
                vidcut_core::editor::stabilize_looks(p, sheet_id, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(plain(move || {
                use vidcut_core::Env;
                for (media, plan, look) in &looks {
                    AvEnv::new().shake(&project, media, plan, *look)?;
                }
                Ok(())
            }));
        }
        if let Request::Picture(PictureCommand::PictureAnalyzeLens { .. }) = &envelope.request {
            let looks = vidcut_core::editor::lens_looks(p, sheet_id, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(plain(move || {
                use vidcut_core::Env;
                for (media, plan, frame) in &looks {
                    AvEnv::new().lens_distortion(&project, media, plan, *frame)?;
                }
                Ok(())
            }));
        }
        if let Request::Picture(PictureCommand::PictureReframe { .. }) = &envelope.request {
            use vidcut_core::editor::ReframeLook;
            let looks =
                vidcut_core::editor::reframe_looks(p, sheet_id, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(Box::new(move || {
                use vidcut_core::Env;
                let env = AvEnv::new();
                let mut handed = Vec::new();
                for look in &looks {
                    match look {
                        ReframeLook::Subject((media, subject, span, download)) => {
                            env.subjects(media, *subject, *span, *download)?;
                        }
                        ReframeLook::Salient((media, span, download)) => {
                            env.salience(media, *span, *download)?;
                        }
                        ReframeLook::Track(t) => {
                            let (media, spec, follow, download) = t.as_ref();
                            let plan = vidcut_plan::render::spec::build(&project, spec)?;
                            let (key, track) =
                                env.track(media, &plan, follow.clone(), *download)?;
                            handed.push((key, Hand::Track(track)));
                        }
                    }
                }
                Ok(handed.into_iter().collect())
            }));
        }
        if let Request::Picture(PictureCommand::MotionTrack { .. }) = &envelope.request {
            let looks: Vec<_> =
                vidcut_core::editor::track_looks(p, sheet_id, &envelope.request, playhead)
                    .into_iter()
                    .filter(|(_, spec, _, _)| vidcut_plan::render::spec::build(p, spec).is_ok())
                    .collect();
            if looks.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(Box::new(move || {
                let env = AvEnv::new();
                let found = looks.iter().map(|(media, spec, follow, download)| {
                    let plan = vidcut_plan::render::spec::build(&project, spec)?;
                    let (key, track) = env.track(media, &plan, follow.clone(), *download)?;
                    Ok((key, Hand::Track(track)))
                });
                found.collect()
            }));
        }
        if let Request::Color(ColorCommand::GradeWindowTrackRun { .. }) = &envelope.request {
            let looks =
                vidcut_core::editor::window_track_looks(p, sheet_id, &envelope.request, playhead);
            if looks.is_empty() {
                return None;
            }
            let project = p.clone();
            return Some(Box::new(move || {
                let env = AvEnv::new();
                let found = looks.iter().map(|(media, spec, look)| {
                    let plan = vidcut_plan::render::spec::build(&project, spec)?;
                    let (key, flow) = env.window_flow(media, &plan, look.clone())?;
                    Ok((key, Hand::Flow(flow)))
                });
                found.collect()
            }));
        }
        let (clips, sound, speech, download) = match &envelope.request {
            Request::Edit(EditCommand::EditRippleDeleteSilence(
                vidcut_commands::EditRippleDeleteSilence { parts: Some(_), .. },
            )) => {
                return None;
            }
            Request::Edit(EditCommand::EditRippleDeleteSilence(
                vidcut_commands::EditRippleDeleteSilence {
                    clips,
                    detect,
                    download,
                    ..
                },
            )) => (clips.to_vec(), true, *detect == Detect::Speech, *download),
            Request::Edit(EditCommand::EditDetectSceneCuts(
                vidcut_commands::EditDetectSceneCuts { clips, .. },
            )) => (clips.to_vec(), false, false, false),
            Request::Edit(EditCommand::EditRippleDeleteWords {
                words, quiet: true, ..
            }) => {
                let context = p.time_context(sheet_id, playhead);
                let spans: Vec<(i64, i64)> = words
                    .iter()
                    .filter_map(|w| {
                        Some((
                            context.resolve(&w.start).ok()?,
                            context.resolve(&w.end).ok()?,
                        ))
                    })
                    .collect();
                let near = p.fps().as_f64().round() as i64;
                let solo = p.any_solo(sheet_id);
                let clips = p
                    .tracks(sheet_id)
                    .iter()
                    .filter(|t| p.audible(*t, solo))
                    .flat_map(vidcut_project::model::TrackView::every_clip)
                    .filter(|c| {
                        spans
                            .iter()
                            .any(|&(s, e)| c.start <= e + near && c.end() >= s - near)
                    })
                    .map(|c| ClipRef::Id(c.id))
                    .collect();
                (clips, true, false, false)
            }
            _ => return None,
        };
        let mut needed = Vec::new();
        for r in &clips {
            let c = match r {
                ClipRef::Id(id) => p.any_clip(sheet_id, *id),
                ClipRef::At(_) => resolve_clip(p, sheet_id, r, playhead)
                    .ok()
                    .and_then(|id| p.clip(sheet_id, id)),
            };
            let Some(c) = c else {
                continue;
            };
            if sound {
                let mix = vidcut_plan::render::sound_of_clip(p, sheet_id, c.id).ok()?;
                let files = mix.files(p).into_iter();
                needed.extend(files.map(|(m, stream)| (m.clone(), Some(stream))));
            } else if let Some(m) = p.clip_media(&c).filter(|m| m.info.video.is_some()) {
                needed.push((m.clone(), None));
            }
        }
        Some(plain(move || {
            use vidcut_core::Env;
            for (m, stream) in &needed {
                match stream {
                    Some(s) if speech => AvEnv::new().voice_activity(m, *s, download).map(drop)?,
                    Some(s) => AvEnv::new().audio_levels(m, *s).map(drop)?,
                    None => AvEnv::new().picture_stats(m).map(drop)?,
                }
            }
            Ok(())
        }))
    }

    pub(super) fn masks_first(&self, envelope: &Envelope) -> Option<Request> {
        let sheet_id = &self.sheet();
        let picture = matches!(
            envelope.request,
            Request::Export(ExportCommand::ExportStart(_) | ExportCommand::RenderStart { .. })
        );
        if envelope.dry_run || !picture {
            return None;
        }
        let open = self.project.as_ref()?;
        let p = open.project();
        if !vidcut_core::editor::masked(p, sheet_id) {
            return None;
        }
        let proxies = AvEnv::for_project(open.store.path()).proxy_dir();
        match &envelope.request {
            Request::Export(ExportCommand::ExportStart(_)) => {
                let context = p.time_context(sheet_id, Some(self.player.position(TIMELINE)));
                let Request::Export(ExportCommand::ExportStart(params)) =
                    bind_playhead(envelope.clone(), &context).request
                else {
                    return None;
                };
                crate::session::masks_first(p, sheet_id, &proxies, std::iter::once((p, &params)))
            }
            Request::Export(ExportCommand::RenderStart {
                jobs,
                again,
                replace,
            }) => {
                let jobs = jobs.as_ref().map(|j| j.to_vec());
                let plan = crate::queue::plan(p, &proxies, jobs.as_deref(), *again, *replace);
                let plan = plan.ok()?;
                let exports = plan.render.iter().map(|j| (&j.project, &j.params));
                crate::session::masks_first(p, sheet_id, &proxies, exports)
            }
            _ => None,
        }
    }

    pub(super) fn track_first(&mut self, first: Request, then: Envelope, job: Job) {
        let sheet_id = &self.sheet();
        let envelope = Envelope {
            request: first,
            if_rev: None,
            dry_run: false,
            client: then.client.clone(),
        };
        let Some(measure) = self.measuring(&envelope) else {
            return self.start_after(then, job);
        };
        let p = self.project.as_ref().map(|o| o.project());
        let said = vidcut_core::describe::describe(sheet_id, &envelope.request, p);
        let first = Job {
            started: Instant::now(),
            request: envelope.request.clone(),
            origin: job.origin,
            reply: None,
            rev: p.map(|p| p.rev),
            dry_run: false,
            said: Some(said),
            notes: Vec::new(),
        };
        let title = MASKS_FIRST.into();
        let id = self.start_encode(first, measure, envelope, title, "mask_retrack");
        self.after_tracks.push((id, then, job));
    }

    pub(super) fn start_after(&mut self, then: Envelope, job: Job) {
        match &then.request {
            Request::Export(ExportCommand::RenderStart { .. }) => self.start_queue(then, job),
            _ => self.start_export(then, job),
        }
    }

    pub(super) fn start_export(&mut self, envelope: Envelope, job: Job) {
        let sheet_id = &self.sheet();
        let Some(open) = &self.project else {
            return self.finish(job, Err(no_project()));
        };
        let project = open.project().clone();
        let project_path = open.store.path().to_path_buf();
        let context = open
            .project()
            .time_context(sheet_id, Some(self.player.position(TIMELINE)));
        let Request::Export(ExportCommand::ExportStart(mut params)) =
            bind_playhead(envelope, &context).request
        else {
            unreachable!("checked by the caller");
        };
        let background = params.background || job.reply.is_none();
        params.background = false;
        let id = format!("j{}", self.next_job);
        self.next_job += 1;
        let cancel = match (&job.reply, background) {
            (Some(r), false) => r.cancel.clone(),
            _ => Arc::new(AtomicBool::new(false)),
        };
        let progress_tx = job
            .reply
            .as_ref()
            .filter(|_| !background)
            .map(|r| r.tx.clone());
        let mut info = JobInfo::new(id.clone(), job.origin.name(), job.request.clone());
        let timeline = project
            .compound_path
            .is_empty()
            .then(|| project.open_id())
            .flatten();
        info.timeline = timeline;
        info.project_path = Some(project_path.clone());
        info.notes = job.notes.clone();
        let title = info.title.clone();
        let export_ctrl = jobs::ExportControl {
            render: vidcut_media::control::RenderControl::new(cancel.clone()),
            latest_project: Arc::new(std::sync::Mutex::new(None)),
            project_path: project_path.clone(),
            timeline,
        };
        let control = jobs::JobControl {
            cancel: cancel.clone(),
            export: Some(export_ctrl.clone()),
        };
        self.add_job(info, control);
        let gate = self.take_turn(&id, true, &title, progress_tx.as_ref());
        if job.reply.is_some() {
            self.job_replies.insert(id.clone(), (job, background));
        } else {
            self.finish(
                job,
                Ok(Response {
                    result: vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::Start(
                        Box::new(vidcut_commands::ExportStartAnswer::Queued {
                            job: id.clone(),
                            notes: Vec::new(),
                        }),
                    )),
                    ..Response::default()
                }),
            );
        }
        self.spawn_export(
            id,
            project,
            project_path,
            params,
            cancel,
            export_ctrl,
            progress_tx,
            gate,
        );
    }

    pub(super) fn preview_vca(
        &mut self,
        id: vidcut_project::model::VcaId,
        volume_db: f64,
    ) -> Option<bool> {
        let sheet_id = &self.sheet();
        use vidcut_project::automation::Param;
        use vidcut_project::model::{BusId, Vca, VcaId};
        let at = self.player.position(TIMELINE) as f64;
        let p = self.project.as_ref()?.project();
        let vcas = p.vcas();
        let Some(i) = Vca::position(vcas, id) else {
            return Some(false);
        };
        let above = p.vca_level_at(vcas[i].vca, at).volume_db;
        let own = p
            .followed_vca(&vcas[i])
            .at(Param::Fader, at)
            .unwrap_or(vcas[i].volume_db);
        let silent = vidcut_project::fader::fader_silent(volume_db);
        let moved = volume_db - (own + above);
        let restored = !silent && moved.abs() < 1e-9;
        let under = |on: Option<VcaId>| Vca::under(vcas, on, id);
        let tracks: Vec<(vidcut_project::model::TrackId, f64)> = (p.tracks(sheet_id).iter())
            .filter(|t| under(t.vca))
            .map(|t| {
                let db = if silent {
                    volume_db
                } else {
                    p.fader_db(t) + moved
                };
                (t.id, db)
            })
            .collect();
        let buses: Vec<(BusId, f64)> = (p.buses().iter())
            .filter(|b| under(b.vca))
            .map(|b| {
                let db = if silent {
                    volume_db
                } else {
                    p.bus_db_at(b, at) + moved
                };
                (b.id, db)
            })
            .collect();
        for (id, db) in tracks {
            self.player.preview_fader(id, db)?;
        }
        for (id, db) in buses {
            if restored {
                self.player.clear_bus_preview(id)?;
            } else {
                self.player.preview_bus(id, db)?;
            }
        }
        Some(true)
    }

    pub(super) fn rendering(&self, request: &Request) -> Option<RenderJobId> {
        let gone = match request {
            Request::Export(ExportCommand::RenderRemove { jobs }) => jobs.to_vec(),
            Request::Export(ExportCommand::RenderUpdate { job, .. }) => vec![*job],
            Request::Export(ExportCommand::RenderClear { all }) => {
                let p = self.project.as_ref()?.project();
                (p.queue.iter())
                    .filter(|j| *all || matches!(j.status, Some(RenderStatus::Completed { .. })))
                    .map(|j| j.id)
                    .collect()
            }
            _ => return None,
        };
        (self.jobs.iter())
            .filter(|j| j.unfinished())
            .filter_map(|j| j.render)
            .find(|r| gone.contains(r))
    }

    pub(super) fn start_queue(&mut self, envelope: Envelope, job: Job) {
        let Some(open) = &self.project else {
            return self.finish(job, Err(no_project()));
        };
        let Request::Export(ExportCommand::RenderStart {
            jobs,
            again,
            replace,
        }) = &envelope.request
        else {
            unreachable!("checked by the caller");
        };
        let busy: Vec<RenderJobId> = (self.jobs.iter())
            .filter(|j| j.unfinished())
            .filter_map(|j| j.render)
            .collect();
        let proxies = AvEnv::for_project(open.store.path()).proxy_dir();
        let jobs = jobs.as_ref().map(|j| j.to_vec());
        let plan =
            match crate::queue::plan(open.project(), &proxies, jobs.as_deref(), *again, *replace) {
                Ok(plan) => plan,
                Err(e) => return self.finish(job, Err(e)),
            };
        if envelope.dry_run {
            return self.finish(
                job,
                Ok(Response {
                    result: vidcut_commands::Answer::Export(plan.dry_run_answer()),
                    ..Response::default()
                }),
            );
        }
        if let Err(e) = plan.refuse(*again) {
            return self.finish(job, Err(e));
        }
        let project_path = open.store.path().to_path_buf();
        let mut started = Vec::new();
        for picked in plan.render {
            if busy.contains(&picked.job) {
                continue;
            }
            let id = format!("j{}", self.next_job);
            self.next_job += 1;
            let cancel = Arc::new(AtomicBool::new(false));
            let params = Request::Export(ExportCommand::ExportStart(picked.params.clone()));
            let mut info = JobInfo::new(id.clone(), job.origin.name(), params);
            let timeline = picked.project.open_id();
            info.render = Some(picked.job);
            info.timeline = timeline;
            info.project_path = Some(project_path.clone());
            info.notes = job.notes.clone();
            let title = info.title.clone();
            let export_ctrl = jobs::ExportControl {
                render: vidcut_media::control::RenderControl::new(cancel.clone()),
                latest_project: Arc::new(std::sync::Mutex::new(None)),
                project_path: project_path.clone(),
                timeline,
            };
            let control = jobs::JobControl {
                cancel: cancel.clone(),
                export: Some(export_ctrl.clone()),
            };
            self.add_job(info, control);
            let gate = self.take_turn(&id, true, &title, None);
            started.push(vidcut_commands::StartedRender {
                job: picked.job,
                id: id.clone(),
            });
            self.spawn_export(
                id,
                picked.project,
                project_path.clone(),
                picked.params,
                cancel,
                export_ctrl,
                None,
                gate,
            );
        }
        self.finish(
            job,
            Ok(Response {
                result: vidcut_commands::Answer::Export(
                    vidcut_commands::ExportAnswer::RenderStart(
                        vidcut_commands::RenderStartAnswer::Started {
                            started,
                            skipped: plan.skipped,
                            notes: Vec::new(),
                        },
                    ),
                ),
                ..Response::default()
            }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn_export(
        &mut self,
        id: String,
        project: Project,
        project_path: PathBuf,
        params: ExportParams,
        cancel: Arc<AtomicBool>,
        export_ctrl: jobs::ExportControl,
        progress_tx: Option<Sender<ReplyEvent>>,
        gate: Receiver<()>,
    ) {
        let tx = self.tx.clone();
        let _ = vidcut_system::threads::spawn(format!("vidcut-{id}"), Work::Job, move || {
            let _noting = job_notes(&tx, &id);
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut report =
                |i: usize, n: usize, out: &Path, p: vidcut_project::export::notes::Progress| {
                    if p.frames != p.total && last.elapsed() < Duration::from_millis(100) {
                        return;
                    }
                    last = Instant::now();
                    let _ = tx.send(Msg::JobProgress {
                        id: id.clone(),
                        output: i,
                        progress: p,
                    });
                    if let Some(ptx) = &progress_tx {
                        let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
                            job: Some(id.clone()),
                            title: None,
                            queued: None,
                            output: Some(i),
                            outputs: Some(n),
                            path: Some(out.to_path_buf()),
                            frames: Some(p.frames),
                            total: Some(p.total),
                            pass: Some(p.pass),
                            passes: Some(p.passes),
                            measuring: Some(p.measuring),
                            stage: None,
                            elapsed: Some(p.elapsed.as_secs_f64()),
                        }));
                    }
                };
            let _guard = vidcut_media::cancel::Guard::set(cancel.clone());
            let mut rendered_clips = Vec::new();
            let result = crate::session::export_media(
                &project,
                &project.open_sheet(),
                &project_path,
                &params,
                &mut crate::session::Hooks {
                    cancel: &cancel,
                    control: Some(export_ctrl.render.clone()),
                    latest_project: Some(export_ctrl.latest_project.clone()),
                    progress: &mut report,
                },
                &mut rendered_clips,
                &mut |plan| {
                    let _ = tx.send(Msg::JobPlanned {
                        id: id.clone(),
                        plan,
                    });
                    let _ = gate.recv();
                    if cancel.load(Ordering::Relaxed) {
                        return Err(cancelled());
                    }
                    Ok(())
                },
            );
            let _ = tx.send(Msg::JobDone {
                id,
                result,
                rendered_clips,
            });
        });
    }

    pub(super) fn add_job(&mut self, info: JobInfo, control: jobs::JobControl) {
        self.job_controls.insert(info.id.clone(), control);
        let jobs = Arc::make_mut(&mut self.jobs);
        jobs.push(info);
        let finished = jobs.iter().filter(|j| !j.unfinished()).count();
        if finished > JOBS_KEPT {
            let mut drop = finished - JOBS_KEPT;
            jobs.retain(|j| {
                let gone = drop > 0 && !j.unfinished();
                drop -= usize::from(gone);
                !gone
            });
        }
        self.dirty = true;
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn follow_budget(&mut self) {
        vidcut_play::player::set_budget(crate::preferences::player_budget());
    }

    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    pub(super) fn follow_budget(&mut self) {
        let mut budget = crate::preferences::player_budget();
        if self.hearing > 0 {
            budget.video = Some(budget.video.map_or(HEARING_VIDEO, |v| v.min(HEARING_VIDEO)));
        }
        vidcut_play::player::set_budget(budget);
    }

    pub(super) fn start_encode(
        &mut self,
        job: Job,
        encode: Measure,
        then: Envelope,
        title: String,
        kind: &'static str,
    ) -> String {
        if HEARS.contains(&kind) {
            self.hearing += 1;
            self.follow_budget();
        }
        let id = format!("j{}", self.next_job);
        self.next_job += 1;
        let cancel = job
            .reply
            .as_ref()
            .map(|r| r.cancel.clone())
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let progress = job.reply.as_ref().map(|r| r.tx.clone());
        let info = JobInfo::task(
            id.clone(),
            kind,
            job.origin.name(),
            job.request.clone(),
            title.clone(),
        );
        self.add_job(info, jobs::JobControl::simple(cancel.clone()));
        let gate = self.take_turn(&id, false, &title, progress.as_ref());
        let tx = self.tx.clone();
        let project = self.open_tag();
        let started = id.clone();
        let _ = vidcut_system::threads::spawn(format!("vidcut-{id}"), Work::Job, move || {
            let _ = gate.recv();
            let stopped = cancel.load(Ordering::Relaxed);
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let _noting = job_notes(&tx, &id);
            let _report = {
                let (tx, id) = (tx.clone(), id.clone());
                let mut last = Instant::now() - Duration::from_secs(1);
                let mut stage = None;
                let mut file: Option<PathBuf> = None;
                let mut output = 0;
                vidcut_media::progress::Guard::set(Box::new(
                    move |out: &Path, p: vidcut_project::export::notes::Progress| {
                        match &file {
                            Some(f) if f == out => {}
                            Some(_) => {
                                output += 1;
                                file = Some(out.to_path_buf());
                            }
                            None => file = Some(out.to_path_buf()),
                        }
                        if p.frames != p.total
                            && p.stage == stage
                            && last.elapsed() < Duration::from_millis(100)
                        {
                            return;
                        }
                        last = Instant::now();
                        stage = p.stage;
                        let _ = tx.send(Msg::JobProgress {
                            id: id.clone(),
                            output,
                            progress: p,
                        });
                        if let Some(ptx) = &progress {
                            let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
                                job: Some(id.clone()),
                                title: None,
                                queued: None,
                                output: Some(output),
                                outputs: None,
                                path: Some(out.to_path_buf()),
                                frames: Some(p.frames),
                                total: Some(p.total),
                                pass: None,
                                passes: None,
                                measuring: None,
                                stage: p.stage,
                                elapsed: Some(p.elapsed.as_secs_f64()),
                            }));
                        }
                    },
                ))
            };
            let result = if stopped { Err(cancelled()) } else { encode() };
            let _ = tx.send(Msg::Measured {
                job: Box::new(job),
                envelope: then,
                result,
                encode: Some(id),
                project,
                playhead: None,
            });
        });
        started
    }

    pub(super) fn start_need(
        &mut self,
        job: Job,
        need: vidcut_core::editor::Need,
        mut inflight: InFlight,
    ) {
        let (title, kind) = need_job(&inflight.envelope.request);
        if HEARS.contains(&kind) {
            self.hearing += 1;
            self.follow_budget();
        }
        let id = format!("j{}", self.next_job);
        self.next_job += 1;
        let cancel = job
            .reply
            .as_ref()
            .map(|r| r.cancel.clone())
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let progress = job.reply.as_ref().map(|r| r.tx.clone());
        let info = JobInfo::task(
            id.clone(),
            kind,
            job.origin.name(),
            job.request.clone(),
            title.to_string(),
        );
        self.add_job(info, jobs::JobControl::simple(cancel.clone()));
        let gate = self.take_turn(&id, false, title, progress.as_ref());
        inflight.job = Some(job);
        let tx = self.tx.clone();
        inflight.encode_id = Some(id.clone());
        inflight.fetched_steps.insert(need.key());
        let _ = vidcut_system::threads::spawn(format!("vidcut-{id}"), Work::Job, move || {
            let _ = gate.recv();
            let stopped = cancel.load(Ordering::Relaxed);
            let _guard = vidcut_media::cancel::Guard::set(cancel);
            let _noting = job_notes(&tx, &id);
            let _report = {
                let (tx, id) = (tx.clone(), id.clone());
                let mut last = Instant::now() - Duration::from_secs(1);
                let mut stage = None;
                let mut file: Option<PathBuf> = None;
                let mut output = 0;
                vidcut_media::progress::Guard::set(Box::new(
                    move |out: &Path, p: vidcut_project::export::notes::Progress| {
                        match &file {
                            Some(f) if f == out => {}
                            Some(_) => {
                                output += 1;
                                file = Some(out.to_path_buf());
                            }
                            None => file = Some(out.to_path_buf()),
                        }
                        if p.frames != p.total
                            && p.stage == stage
                            && last.elapsed() < Duration::from_millis(100)
                        {
                            return;
                        }
                        last = Instant::now();
                        stage = p.stage;
                        let _ = tx.send(Msg::JobProgress {
                            id: id.clone(),
                            output,
                            progress: p,
                        });
                        if let Some(ptx) = &progress {
                            let _ = ptx.send(ReplyEvent::Progress(ProgressReport {
                                job: Some(id.clone()),
                                title: None,
                                queued: None,
                                output: Some(output),
                                outputs: None,
                                path: Some(out.to_path_buf()),
                                frames: Some(p.frames),
                                total: Some(p.total),
                                pass: None,
                                passes: None,
                                measuring: None,
                                stage: p.stage,
                                elapsed: Some(p.elapsed.as_secs_f64()),
                            }));
                        }
                    },
                ))
            };
            let result = if stopped {
                Err(cancelled())
            } else {
                crate::env::fetch_need(need)
            };
            let _ = tx.send(Msg::NeedDone {
                inflight: Box::new(inflight),
                result,
            });
        });
    }

    pub(super) fn take_turn(
        &mut self,
        id: &str,
        export: bool,
        title: &str,
        progress: Option<&Sender<ReplyEvent>>,
    ) -> Receiver<()> {
        let (go, gate) = channel();
        if self.turns.ask(id, export) {
            let _ = go.send(());
            return gate;
        }
        self.gates.insert(id.to_string(), go);
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.state = JobState::Queued;
        }
        if let Some(p) = progress {
            let _ = p.send(ReplyEvent::Progress(ProgressReport {
                job: Some(id.to_string()),
                title: Some(title.to_string()),
                queued: Some(true),
                output: None,
                outputs: None,
                path: None,
                frames: None,
                total: None,
                pass: None,
                passes: None,
                measuring: None,
                stage: None,
                elapsed: None,
            }));
        }
        gate
    }

    pub(super) fn start_turn(&mut self, id: &str) {
        if let Some(go) = self.gates.remove(id) {
            let _ = go.send(());
        }
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.begin();
        }
    }

    pub(super) fn job_planned(&mut self, id: String, plan: JobPlan) {
        if let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        {
            j.planned(plan);
            self.dirty = true;
        }
        if self.job_replies.get(&id).is_some_and(|(_, bg)| *bg)
            && let Some((job, _)) = self.job_replies.remove(&id)
        {
            let r = self.job_report(&id).map(|r| Response {
                result: vidcut_commands::Answer::Export(vidcut_commands::ExportAnswer::Start(
                    Box::new(vidcut_commands::ExportStartAnswer::Job(Box::new(r))),
                )),
                ..Response::default()
            });
            self.finish(job, r);
        }
    }

    pub(super) fn job_done(
        &mut self,
        id: String,
        result: Result<Response>,
        rendered_clips: Vec<ClipId>,
    ) {
        self.job_ended(&id, &result, rendered_clips);
        if let Some((job, _)) = self.job_replies.remove(&id) {
            self.answered(job, result);
        }
    }

    pub(super) fn pause_job(&mut self, id: &str) -> Result<JobReport> {
        let Some(ctrl) = self.job_controls.get(id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = &ctrl.export else {
            return Err(Error::invalid(format!("job {id} cannot be paused")));
        };
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return Err(Error::not_found(format!("no job {id}")));
        };
        if j.state != JobState::Running {
            return Err(Error::invalid(format!("job {id} is not running")));
        }
        exp.render.pause();
        j.pause();
        let out = j.report();
        self.dirty = true;
        Ok(out)
    }

    pub(super) fn resume_job(&mut self, id: &str) -> Result<JobReport> {
        let Some(ctrl) = self.job_controls.get(id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = &ctrl.export else {
            return Err(Error::invalid(format!("job {id} cannot be resumed")));
        };
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return Err(Error::not_found(format!("no job {id}")));
        };
        if j.state != JobState::Paused {
            return Err(Error::invalid(format!("job {id} is not paused")));
        }
        exp.render.resume();
        j.resume();
        let out = j.report();
        self.dirty = true;
        Ok(out)
    }

    pub(super) fn rewind_job(&mut self, id: &str, to: &TimeSpec) -> Result<JobReport> {
        let open = self.project.as_ref().ok_or_else(no_project)?;
        let Some(ctrl) = self.job_controls.get(id) else {
            return Err(Error::not_found(format!("no running job {id}")));
        };
        let Some(exp) = ctrl.export.clone() else {
            return Err(Error::invalid(format!("job {id} cannot be rewound")));
        };
        if open.store.path() != exp.project_path.as_path() {
            return Err(Error::invalid(format!(
                "job {id} belongs to another project; open it before rewinding"
            )));
        }
        let mut snapshot = lookup::render::top(open.project());
        if let Some(tid) = exp.timeline
            && snapshot.open_id() != Some(tid)
        {
            vidcut_edit::ops::timelines::open_id(&mut snapshot, tid)?;
        }
        let on_same = open.project().compound_path.is_empty()
            && open.project().open_id() == snapshot.open_id();
        let playhead = on_same.then(|| self.player.position(TIMELINE));
        let resolved = snapshot
            .time_context(&snapshot.open_sheet(), playhead)
            .resolve(to)?;
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return Err(Error::not_found(format!("no job {id}")));
        };
        if !j.rewindable || !matches!(j.state, JobState::Running | JobState::Paused) {
            return Err(Error::invalid(format!(
                "job {id} does not support mid-export rewind"
            )));
        }
        let span_a = j.range.map_or(0, |(a, _)| a);
        let target_j = (resolved - span_a).clamp(0, j.total.saturating_sub(1));
        *exp.latest_project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(snapshot);
        exp.render.request_rewind(target_j);
        j.resume();
        let out = j.report();
        self.dirty = true;
        Ok(out)
    }

    pub(super) fn job_ended(
        &mut self,
        id: &str,
        result: &Result<Response>,
        rendered_clips: Vec<ClipId>,
    ) {
        self.job_controls.remove(id);
        self.gates.remove(id);
        if let Some(next) = self.turns.ended(id) {
            self.start_turn(&next);
        }
        self.dirty = true;
        if self.jobs.iter().any(|j| {
            j.id == id
                && HEARS.contains(&j.kind)
                && matches!(j.state, JobState::Queued | JobState::Running)
        }) {
            self.hearing = self.hearing.saturating_sub(1);
            self.follow_budget();
        }
        let Some(j) = Arc::make_mut(&mut self.jobs)
            .iter_mut()
            .find(|j| j.id == id)
        else {
            return;
        };
        let took = j.ended(result);
        vidcut_log::info!(
            job = j.kind,
            error = result.as_ref().err().map(|e| e.message.as_str()),
            nanos = took.as_nanos(),
            "{}",
            j.title
        );
        if j.kind == "proxy" {
            self.missing_watch.look_again();
        }
        let output = match j.params.as_ref() {
            Request::Export(ExportCommand::ExportStart(p)) => Some(p.output.clone()),
            _ => None,
        };
        let rendered = j.render;
        let queued = j.render.map(|job| {
            Request::Export(ExportCommand::RenderEnded {
                job,
                status: crate::queue::status(result, j.elapsed),
                rendered_clips,
            })
        });
        let told =
            j.origin == (Origin::Gui { drag: false }).name() || j.origin == Origin::Session.name();
        let kind = j.kind;
        if let Some(ended) = queued
            && let Request::Export(ExportCommand::RenderEnded { job, .. }) = &ended
            && self.project.as_ref().is_some_and(|o| {
                (o.project().queue.iter())
                    .any(|q| q.id == *job && Some(&q.export.output) == output.as_ref())
            })
        {
            let _ = self.edit(Envelope::new(ended), Origin::Session);
        }
        if result.is_ok()
            && let Some(at) = rendered.and_then(|job| self.rendered_from(job))
        {
            self.seek(TIMELINE, at, false);
        }
        if !told {
            return;
        }
        match result {
            Ok(r) => {
                self.notice(format!("{kind} {id} finished"), false);
                for w in r
                    .result
                    .warning_messages()
                    .iter()
                    .map(String::as_str)
                    .chain(r.warnings.iter().map(String::as_str))
                {
                    self.notice(format!("{kind} {id}: {w}"), false);
                }
            }
            Err(e) if e.code == vidcut_base::ErrorCode::Cancelled => {
                self.notice(format!("{kind} {id} cancelled"), false)
            }
            Err(e) => self.notice(format!("{kind} {id} failed: {}", e.message), true),
        }
    }

    pub(super) fn rendered_from(&self, job: RenderJobId) -> Option<i64> {
        let p = self.project.as_ref()?.project();
        let q = p.queue.iter().find(|q| q.id == job)?;
        if p.open_id() != Some(q.timeline) {
            return None;
        }
        match q.export.range.as_ref()?.start {
            TimeSpec::Frames(a) => Some(a),
            _ => None,
        }
    }

    pub(super) fn job_report(&self, id: &str) -> Result<JobReport> {
        self.jobs
            .iter()
            .find(|j| j.id == id)
            .map(JobInfo::report)
            .ok_or_else(|| Error::not_found(format!("no job {id}")))
    }

    pub(super) fn open_rev(&self) -> u64 {
        self.project.as_ref().map_or(0, |p| p.project().rev)
    }

    pub(super) fn finish(&mut self, job: Job, result: Result<Response>) {
        let rev = self.open_rev();
        self.answered(job, result.map(|r| Response { rev, ..r }));
    }

    pub(super) fn rejected(
        &mut self,
        started: Instant,
        method: &str,
        origin: Origin,
        reply: Option<Reply>,
        error: Error,
    ) {
        let command = vidcut_log::Command {
            name: method.into(),
            origin: origin.name().into(),
            summary: method.into(),
            error: Some(error.message.clone()),
            rev: self.open_rev(),
            changed: false,
            took: started.elapsed(),
        };
        vidcut_log::command!(command);
        if let Origin::Gui { .. } = origin
            && reply.as_ref().is_none_or(|r| r.notice)
            && error.code != vidcut_base::ErrorCode::Conflict
        {
            self.notice(format!("{method}: {}", error.message), true);
        }
        self.dirty = true;
        if let Some(reply) = reply {
            self.answers.push(Answering {
                reply,
                result: Err(error),
                save: None,
            });
        }
    }

    pub(super) fn answered(&mut self, job: Job, result: Result<Response>) {
        if matches!(job.request, Request::Project(ProjectCommand::LutsList {})) {
            if let Ok(r) = &result
                && let vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::LutsList(
                    list,
                )) = &r.result
            {
                self.luts = Arc::new(list.clone());
            }
            self.luts_read += 1;
            self.check_media();
            self.schedule_timeline();
            self.player.reread_luts();
        }
        let rev = self.open_rev();
        let result = result.map(|mut r| {
            r.via = format!("gui:{}", std::process::id());
            for note in job.notes.iter().rev() {
                crate::session::noted(&mut r, Some(note.clone()));
            }
            r
        });
        let quiet = matches!(
            &job.request,
            Request::Window(
                WindowCommand::PlayerState {}
                    | WindowCommand::GuiLog { .. }
                    | WindowCommand::GuiState {}
            ) | Request::Sound(SoundCommand::LoudnessGet {})
                | Request::Timeline(TimelineCommand::SelectionGet {})
        ) || (matches!(job.origin, Origin::Gui { .. })
            && (job.dry_run
                || matches!(
                    &job.request,
                    Request::Export(
                        ExportCommand::ExportPlan(_)
                            | ExportCommand::RenderList { .. }
                            | ExportCommand::JobsList {}
                    ) | Request::Project(
                        ProjectCommand::PresetsList {}
                            | ProjectCommand::PresetsGet { .. }
                            | ProjectCommand::LutsList {}
                            | ProjectCommand::EncodersList { .. }
                            | ProjectCommand::PreferencesGet {}
                    ) | Request::Picture(PictureCommand::LooksList { .. })
                        | Request::Window(WindowCommand::PlayerBounds { .. })
                        | Request::Sound(SoundCommand::MixerPreview { .. })
                        | Request::Media(MediaCommand::PoolSet(vidcut_commands::PoolSet {
                            search: Some(_),
                            ..
                        }))
                )))
            || matches!(
                &job.request,
                Request::Window(
                    WindowCommand::PlayerPlay { smooth: true, .. }
                        | WindowCommand::PlayerSeek { fast: true, .. }
                        | WindowCommand::GuiPageTime { fast: true, .. }
                )
            );
        if !quiet || vidcut_log::enabled!(vidcut_log::Level::DEBUG) {
            let command = vidcut_log::Command {
                name: job.request.method(),
                origin: job.origin.name().into(),
                summary: self.summary(&job, &result),
                error: result.as_ref().err().map(|e| e.message.clone()),
                rev,
                changed: !job.dry_run
                    && (result.as_ref().is_ok_and(|r| !r.changes.is_empty())
                        || (result.is_ok()
                            && !matches!(
                                job.request,
                                Request::Project(ProjectCommand::ProjectOpen(_))
                            )
                            && job.rev.is_some_and(|before| before != rev))),
                took: job.started.elapsed(),
            };
            match quiet {
                true => vidcut_log::command!(quiet: command),
                false => vidcut_log::command!(command),
            }
        }
        if let (Err(e), Origin::Gui { .. }) = (&result, job.origin)
            && job.reply.as_ref().is_none_or(|r| r.notice)
            && e.code != vidcut_base::ErrorCode::Conflict
        {
            self.notice(format!("{}: {}", job.request.method(), e.message), true);
        }
        self.dirty = true;
        self.tool_notice(&job, &result);
        self.history_notice(&job, &result);
        self.auto_proxies(&job, &result);
        if let Some(reply) = job.reply {
            let edit = job.said.is_some() && !job.dry_run && matches!(job.origin, Origin::Ipc);
            let open = self.project.as_ref().filter(|_| edit && result.is_ok());
            self.answers.push(Answering {
                reply,
                result,
                save: open.and_then(OpenProject::untold_save),
            });
        }
    }

    pub(super) fn summary(&self, job: &Job, result: &Result<Response>) -> String {
        let sheet_id = &self.sheet();
        let said = job.said.clone().unwrap_or_else(|| {
            let project = self.project.as_ref().map(|o| o.project());
            vidcut_core::describe::describe(sheet_id, &job.request, project)
        });
        match (&job.request, result.as_ref().ok().map(|r| &r.result)) {
            (
                Request::Project(ProjectCommand::HistoryUndo(_)),
                Some(vidcut_commands::Answer::Project(
                    vidcut_commands::ProjectAnswer::HistoryUndo(a),
                )),
            ) => format!("Undo: {}", a.undone.join("; ")),
            (
                Request::Project(ProjectCommand::HistoryRedo(_)),
                Some(vidcut_commands::Answer::Project(
                    vidcut_commands::ProjectAnswer::HistoryRedo(a),
                )),
            ) => format!("Redo: {}", a.redone.join("; ")),
            _ => said,
        }
    }

    pub(super) fn preview_step(&mut self, at: Option<PreviewAt>) -> bool {
        let (Some(open), Some(at)) = (&mut self.project, at) else {
            self.preview_wanted = None;
            return self.history_preview.take().is_some();
        };
        let rev = open.project().rev;
        if self
            .history_preview
            .as_ref()
            .is_some_and(|p| p.at == at && p.rev == rev)
            || self.preview_wanted == Some((at, rev))
        {
            return false;
        }
        self.preview_wanted = Some((at, rev));
        if open.save_failed() {
            let past = &mut self.past;
            let result = open.read(|editor| match at {
                PreviewAt::Step(step) => past.project_at(editor, step),
                PreviewAt::Version(id, k) => past.version_at(editor, id, k),
            });
            return self.previewed(at, rev, result);
        }
        let job = Preview {
            store: (*open.store).clone(),
            saving: open.until_saved(),
            project: open.project().clone(),
            at,
            rev,
        };
        if self.previews.is_none() {
            self.previews = start_previews(self.tx.clone(), self.notify.clone());
        }
        if let Some(tx) = &self.previews
            && tx.send(job).is_err()
        {
            self.previews = None;
        }
        false
    }

    pub(super) fn previewed(
        &mut self,
        at: PreviewAt,
        rev: u64,
        result: Result<Arc<Project>>,
    ) -> bool {
        let now = self.project.as_ref().map(|o| o.project().rev);
        if self.preview_wanted != Some((at, rev)) || now != Some(rev) {
            return false;
        }
        self.preview_wanted = None;
        self.history_preview = result
            .ok()
            .map(|project| Arc::new(HistoryPreview { at, rev, project }));
        self.dirty = true;
        true
    }

    pub(super) fn history_notice(&mut self, job: &Job, result: &Result<Response>) {
        let Ok(r) = result else {
            return;
        };
        if !matches!(job.origin, Origin::Gui { .. }) || job.dry_run {
            return;
        }
        let vidcut_commands::Answer::Project(proj) = &r.result else {
            return;
        };
        let (verb, labels, clips, spans) = match proj {
            vidcut_commands::ProjectAnswer::HistoryMark(a) => {
                return self.notice(
                    format!(
                        "Marked step {}: \u{201c}{}\u{201d}",
                        a.step,
                        a.name.as_deref().unwrap_or_default()
                    ),
                    false,
                );
            }
            vidcut_commands::ProjectAnswer::HistoryUnmark(a) => {
                return self.notice(format!("Took the name off step {}", a.step), false);
            }
            vidcut_commands::ProjectAnswer::HistoryRestore(a) => {
                let text = match a.restored.len() {
                    1 => "Restored a version: 1 step".to_string(),
                    n => format!("Restored a version: {n} steps"),
                };
                return self.notice(text, false);
            }
            vidcut_commands::ProjectAnswer::HistoryUndo(a) => {
                ("Undid", &a.undone, &a.clips, &a.spans)
            }
            vidcut_commands::ProjectAnswer::HistoryRedo(a) => {
                ("Redid", &a.redone, &a.clips, &a.spans)
            }
            vidcut_commands::ProjectAnswer::HistoryGo(go) => match &**go {
                vidcut_commands::HistoryGoAnswer::Undone(a) => {
                    ("Undid", &a.undone, &a.clips, &a.spans)
                }
                vidcut_commands::HistoryGoAnswer::Redone(a) => {
                    ("Redid", &a.redone, &a.clips, &a.spans)
                }
                vidcut_commands::HistoryGoAnswer::At { .. } => return,
            },
            _ => return,
        };
        let text = match labels.as_slice() {
            [] => return,
            [one] => format!("{verb}: {one}"),
            many => format!("{verb} {} steps", many.len()),
        };
        self.notice(text, false);
        self.flash_seq += 1;
        self.flash = Some(Arc::new(Flash {
            seq: self.flash_seq,
            rev: r.rev,
            clips: clips.clone(),
            spans: spans.clone(),
        }));
    }

    pub(super) fn tool_notice(&mut self, job: &Job, result: &Result<Response>) {
        let Ok(r) = result else {
            return;
        };
        if !matches!(job.origin, Origin::Gui { .. }) || job.dry_run {
            return;
        }
        let text = match &job.request {
            Request::Edit(EditCommand::EditDetectSceneCuts { .. }) => {
                let vidcut_commands::Answer::Edit(
                    vidcut_commands::EditAnswer::EditDetectSceneCuts(a),
                ) = &r.result
                else {
                    return;
                };
                match a.cuts.len() {
                    0 => "Detect Scene Cuts: no shot changes in the selected clips".to_string(),
                    1 => "Detect Scene Cuts: split at 1 shot change".to_string(),
                    n => format!("Detect Scene Cuts: split at {n} shot changes"),
                }
            }
            Request::Picture(PictureCommand::MotionFind { .. }) => {
                let vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::MotionFind(a)) =
                    &r.result
                else {
                    return;
                };
                let many = a.subject.many();
                match a.patterns.len() {
                    0 => format!("Find {many}: none found"),
                    n => format!("Find {many}: {n} found"),
                }
            }
            Request::Picture(PictureCommand::MotionTrack { .. }) => {
                let vidcut_commands::Answer::Picture(vidcut_commands::PictureAnswer::MotionTrack(
                    a,
                )) = &r.result
                else {
                    return;
                };
                let frames = a.last.unwrap_or(0) - a.first.unwrap_or(0) + 1;
                match a.backward == "stopped" || a.forward == "stopped" {
                    true => format!("Track: {frames} frames, then stopped"),
                    false => format!("Track: {frames} frames"),
                }
            }
            Request::Picture(PictureCommand::PictureStabilize { .. }) => {
                let vidcut_commands::Answer::Picture(
                    vidcut_commands::PictureAnswer::PictureStabilize(a),
                ) = &r.result
                else {
                    return;
                };
                let zoom = a.zoom * 100.0;
                format!("Stabilize: {} frames, zoom {zoom:.0}%", a.frames)
            }
            Request::Picture(PictureCommand::PictureAnalyzeLens { .. }) => {
                let vidcut_commands::Answer::Picture(
                    vidcut_commands::PictureAnswer::PictureAnalyzeLens(a),
                ) = &r.result
                else {
                    return;
                };
                match a.clips.as_slice() {
                    [one] => format!("Lens Correction: {:.3}", one.distortion),
                    many => format!("Lens Correction: {} clips", many.len()),
                }
            }
            Request::Picture(PictureCommand::PictureReframe { .. }) => {
                let vidcut_commands::Answer::Picture(
                    vidcut_commands::PictureAnswer::PictureReframe(a),
                ) = &r.result
                else {
                    return;
                };
                let keys: usize = a.clips.iter().map(|c| c.keys).sum();
                format!("Smart Reframe: {keys} keyframes")
            }
            Request::Media(MediaCommand::MediaAddFolder { .. }) => {
                let vidcut_commands::Answer::Media(vidcut_commands::MediaAnswer::MediaAddFolder(a)) =
                    &r.result
                else {
                    return;
                };
                folder_notice(a)
            }
            Request::Project(ProjectCommand::ProjectSet(_))
            | Request::Timeline(TimelineCommand::TimelineSet(_)) => {
                let (dropped_clips, dropped_transitions) = match &r.result {
                    vidcut_commands::Answer::Timeline(vidcut_commands::TimelineAnswer::Set(
                        Some(retimed),
                    )) => (retimed.dropped_clips, retimed.dropped_transitions),
                    vidcut_commands::Answer::Timeline(_) => return,
                    vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::Set(
                        Some(retimed),
                    )) => (retimed.dropped_clips, retimed.dropped_transitions),
                    vidcut_commands::Answer::Project(_) => return,
                    _ => return,
                };
                let removed = |n: usize, one: &str| match n {
                    0 => None,
                    1 => Some(format!("1 {one}")),
                    n => Some(format!("{n} {one}s")),
                };
                let gone: Vec<String> = [
                    removed(dropped_clips, "clip"),
                    removed(dropped_transitions, "transition"),
                ]
                .into_iter()
                .flatten()
                .collect();
                if gone.is_empty() {
                    return;
                }
                format!("Frame Rate: removed {}", gone.join(" and "))
            }
            Request::Edit(EditCommand::EditRippleDeleteSilence { .. }) => {
                let vidcut_commands::Answer::Edit(
                    vidcut_commands::EditAnswer::EditRippleDeleteSilence(a),
                ) = &r.result
                else {
                    return;
                };
                match a.removed.len() {
                    0 => "Ripple Delete Silence: no silences in the selected clips".to_string(),
                    n => {
                        let secs = a.frames as f64
                            / self
                                .project
                                .as_ref()
                                .map_or(1.0, |p| p.project().fps().as_f64());
                        format!("Ripple Delete Silence: cut {n} silence(s), {secs:.1} s")
                    }
                }
            }
            _ => return,
        };
        self.notice(text, false);
    }

    pub(super) fn auto_proxies(&mut self, job: &Job, result: &Result<Response>) {
        let Ok(response) = result else {
            return;
        };
        let added: Option<Vec<MediaId>> = match &job.request {
            _ if job.dry_run => return,
            Request::Media(MediaCommand::MediaAdd { .. } | MediaCommand::MediaAddFolder { .. })
            | Request::Timeline(TimelineCommand::TimelineImport { .. })
            | Request::Project(ProjectCommand::Apply { .. }) => Some(
                (response.changes.created.iter())
                    .filter_map(|id| match id {
                        ChangedId::Media(id) => Some(*id),
                        _ => None,
                    })
                    .collect(),
            ),
            Request::Project(ProjectCommand::ProjectSet(s)) if s.use_proxies == Some(true) => None,
            _ => return,
        };
        self.make_proxies(added.as_deref());
    }

    pub(super) fn proxy_folder(&self) -> PathBuf {
        self.project
            .as_ref()
            .map(|open| AvEnv::for_project(open.store.path()).proxy_dir())
            .unwrap_or_default()
    }

    pub(super) fn make_proxies(&self, only: Option<&[MediaId]>) {
        let Some(open) = &self.project else {
            return;
        };
        let p = open.project();
        if !p.settings.use_proxies {
            return;
        }
        let rules = match crate::preferences::load() {
            Ok(prefs) if prefs.proxies.auto => prefs.proxies,
            _ => return,
        };
        let busy = self.proxies_encoding(p);
        let ids: Vec<MediaId> = p
            .pool_media()
            .filter(|m| only.is_none_or(|a| a.contains(&m.id)))
            .filter(|m| {
                let made = m.fresh_proxy().is_some() && !self.lost_proxies.contains_key(&m.id);
                rules.wants(m) && !made && !busy.contains(&m.id)
            })
            .map(|m| m.id)
            .collect();
        if ids.is_empty() {
            return;
        }
        let envelope = Envelope::new(Request::Media(MediaCommand::ProxyGenerate {
            media: Some(OneOrMany::Many(ids)),
            width: None,
            auto: true,
        }));
        let _ = self.tx.send(Msg::Request {
            envelope,
            origin: Origin::Session,
            project: None,
            reply: None,
        });
    }

    pub(super) fn proxies_encoding(&self, p: &Project) -> HashSet<MediaId> {
        let mut ids = HashSet::new();
        for j in self
            .jobs
            .iter()
            .filter(|j| j.kind == "proxy" && j.unfinished())
        {
            match j.params.as_ref() {
                Request::Media(MediaCommand::ProxyGenerate {
                    media: Some(list), ..
                }) => {
                    ids.extend(
                        list.to_vec()
                            .into_iter()
                            .filter(|id| p.media.iter().any(|m| m.id == *id)),
                    );
                }
                _ => ids.extend(p.media.iter().map(|m| m.id)),
            }
        }
        ids
    }

    pub(super) fn spawn_task(&mut self, mut job: Job, work: Work, task: Task) {
        let tx = self.tx.clone();
        let reply = job.reply.take();
        let progress = reply.as_ref().map(|r| (r.tx.clone(), r.cancel.clone()));
        let rev = self.open_rev();
        let _ = vidcut_system::threads::spawn("vidcut-task", work, move || {
            let result = task(progress).map(|r| Response { rev, ..r });
            job.reply = reply;
            let _ = tx.send(Msg::TaskDone {
                job,
                result: Box::new(result),
            });
        });
    }
}
