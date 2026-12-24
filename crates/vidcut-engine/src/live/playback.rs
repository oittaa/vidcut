use crate::env::AvEnv;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vidcut_base::{Error, Result};
use vidcut_commands::{Response, ViewerMode};
use vidcut_plan::render;
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::model::SheetId;
use vidcut_project::model::{Media, TimelineSpace};
use vidcut_project::time::rescale;
use vidcut_project::{Project, fingerprint};
use vidcut_storage::cache;

use super::helpers::*;
use super::owners::playback::player::skipped_to;
use super::owners::project::{self, ProjectChange, ProjectOwner};
use super::*;
use vidcut_project::lookup;
use vidcut_project::lookup::ClipSpans;

impl Live {
    pub(super) fn open_path(&self) -> Option<PathBuf> {
        self.project.open_path()
    }

    pub(super) fn open_tag(&self) -> Option<(PathBuf, u64)> {
        self.project.open_tag()
    }

    pub(super) fn open_project(&mut self, path: &Path, create: Option<project::New>) -> Result<()> {
        let again = vidcut_system::dirs::canonical(path).ok() == self.open_path();
        if again {
            self.close_project();
        }
        let opening = ProjectOwner::prepare_open(path, create, self.tx.clone())?;
        if !again {
            self.close_project();
        }
        let open_path = self.project.install(opening);
        self.playback.render_open(&open_path);
        self.flush_render_actions();
        let proxies = AvEnv::for_project(
            &open_path,
            self.settings.prefs_arc(),
            self.media_facts.caches(),
        )
        .proxy_dir();
        if let Some(p) = self.project.project() {
            for m in &p.media {
                if let Some(proxy) = &m.proxy {
                    cache::touch_proxy(&proxies, proxy);
                }
            }
        }
        self.workspace.reset_for_project();
        self.playback.reset_for_project();
        self.media_facts.reset_for_project();
        self.remember_recent(path);
        self.register();
        self.refresh_registers();
        self.refresh_powergrades();
        self.project_changed(ProjectChange::Opened);
        Ok(())
    }

    pub(super) fn remember_recent(&self, path: &Path) {
        let canonical = vidcut_system::dirs::canonical(path).unwrap_or(path.to_path_buf());
        if let Err(e) = vidcut_storage::app_db::AppDb::remember_recent_project(&canonical) {
            vidcut_log::warn!("recent projects: {e}");
        }
        crate::render_caches::remember(path);
    }

    pub(super) fn project_changed(&mut self, change: ProjectChange) {
        if matches!(&change, ProjectChange::Edited(diff) if diff.powergrades_changed) {
            self.refresh_powergrades();
        }
        let sheet_id = &self.sheet();
        self.playback.leave_voiceover(Some(*sheet_id));
        let Some(updated) = self.project.refresh(&change, sheet_id) else {
            self.media_facts.clear_watch();
            self.workspace.clear_playheads();
            return;
        };
        self.start_color_work();
        let home = updated.path.parent();
        let Some(files) = self.playback.render_files() else {
            return;
        };
        let folder = cache::proxies_dir(files, home);
        self.media_facts
            .set_still_dir(cache::stills_dir(files, home));
        let p = &*updated.project;
        let proxy_dir_changed = self.media_facts.set_proxy_dir(folder.clone());
        if !updated.same_media || proxy_dir_changed {
            let proxy =
                |m: &Media| Some((m.id, cache::proxy_file_path(&folder, m.proxy.as_ref()?)));
            self.media_facts.watch_files(
                p.pool_media().map(|m| (m.id, m.path.clone())).collect(),
                p.pool_media().filter_map(proxy).collect(),
            );
        }
        for msg in updated.errors {
            self.notice(msg, true);
        }
        let marks = self.workspace.source_timeline().and_then(|t| {
            let c = p.clip(sheet_id, t.clip)?;
            if let Some(id) = t.timeline
                && let Some(k) = p.played(id)
            {
                Some(nested_timeline_marks(p, &c, k))
            } else {
                let m = t.media.and_then(|id| p.media(id))?;
                Some(timeline_marks(p, &c, m))
            }
        });
        if let Some(marks) = marks {
            self.workspace.set_source_timeline_marks(marks);
            self.sync_loop();
        }
        match &change {
            ProjectChange::Edited(diff) if !diff.open_sheet_changed && !diff.sheet_key_changed => {
                self.workspace.deselect_deleted(&diff.changes.deleted);
            }
            ProjectChange::Edited(_) | ProjectChange::Opened => {
                self.workspace.deselect_missing(p, sheet_id);
            }
            ProjectChange::ProxyDirChanged => {}
        }
        let (compound_open, source_timeline_open, has_generator) =
            self.workspace.prune_for_project(p, sheet_id);
        if !updated.same_media || !updated.same_settings {
            self.check_media();
        }
        let diff = match (&change, updated.had_snap) {
            (ProjectChange::Edited(diff), true) => Some(diff.as_ref()),
            _ => None,
        };
        let at = self.playback.position(TIMELINE);
        self.schedule_timeline();
        if let (Some(was_fps), Some(diff)) = (updated.before_fps, diff) {
            self.retimed_playheads(was_fps, p.fps(), diff, at);
        }
        self.switch_playhead();
        if updated.fonts_changed
            || source_needs_refresh(
                diff,
                proxy_dir_changed,
                compound_open || source_timeline_open,
                has_generator,
                updated.prev_colors != Some(updated.colors),
            )
        {
            self.refresh_source();
        }
        self.dirty = true;
    }

    pub(super) fn colored(&mut self, of: &Arc<Project>, colors: TimelineSpace) {
        let changed = self.project.colored(of, colors);
        self.start_color_work();
        if changed {
            self.schedule_preview();
            self.refresh_source();
        }
    }

    fn retimed_playheads(
        &mut self,
        was_fps: vidcut_project::time::Rational,
        now_fps: vidcut_project::time::Rational,
        diff: &vidcut_commands::project_diff::ProjectDiff,
        at: i64,
    ) {
        self.workspace.retime_playheads(&diff.retimed);
        if !diff.sheet_key_changed && was_fps != now_fps {
            self.seek(TIMELINE, rescale(at, was_fps, now_fps), false);
        }
    }

    pub(super) fn switch_playhead(&mut self) {
        let (Some(p), Some(path)) = (self.project.project(), self.project.open_path_ref()) else {
            return;
        };
        let seek_to = self.workspace.switch_playhead(
            path,
            p.sheet_key(),
            |t| p.find_timeline(t).is_some(),
            self.playback.position(TIMELINE),
        );
        if let Some(at) = seek_to {
            self.seek(TIMELINE, at, false);
        }
    }

    pub(super) fn refresh_transcribed(&mut self, job_ended: bool) {
        let Some(p) = self.project.project() else {
            return;
        };
        let now = crate::env::transcribed(p.media.iter());
        if self.media_facts.set_transcribed(now, job_ended) {
            self.dirty = true;
        }
    }

    pub(super) fn forget_removed(&mut self, media: &[vidcut_project::model::Media]) {
        self.media_facts.forget_removed(media);
    }

    pub(super) fn check_media(&mut self) {
        self.refresh_transcribed(false);
        if self.headless {
            return;
        }
        let Some(p) = self.project.project() else {
            return;
        };
        let media: Vec<_> = p.media.to_vec();
        let settings = p.settings.clone();
        let channels = settings.channels;
        self.forget_removed(&media);
        for m in media {
            let version = media_version(&m);
            let lut = m.input_lut_in(&settings).map(Path::to_path_buf);
            let lut_stamp = lut.as_deref().map(vidcut_media::files::lut_stamp);
            let look = vidcut_project::fingerprint::picture_look(&m, lut_stamp.as_deref());
            let pictures = format!("{version}|{look}");
            if self.settings.thumbs_on()
                && m.info.video.is_some()
                && self.media_facts.want_thumbs(m.id, pictures.clone())
            {
                self.jobs.start_background(
                    JobKind::Thumbnails,
                    "media_facts",
                    owners::jobs::JobWork::Thumbnails {
                        media: Box::new(m.clone()),
                        lut,
                        look,
                        wanted: pictures,
                        gpu_decoding: self.settings.gpu_decoding(),
                        caches: self.media_facts.caches().render.clone(),
                    },
                    &self.tx,
                );
            }
            let sound = format!("{version}|{channels}ch");
            if !m.info.audio.is_empty() && self.media_facts.want_waveform(m.id, sound.clone()) {
                let origin = fingerprint::media_origin(&m);
                let key = format!("peaks-{channels}ch");
                self.jobs.start_background(
                    JobKind::Waveforms,
                    "media_facts",
                    owners::jobs::JobWork::Waveforms {
                        media: m.id,
                        path: m.path.clone(),
                        streams: m.info.audio.len(),
                        channels,
                        origin,
                        key,
                        wanted: sound,
                    },
                    &self.tx,
                );
            }
        }
    }

    pub(super) fn play(&mut self, speed: f64) {
        self.play_with(speed, false);
    }

    pub(super) fn play_with(&mut self, speed: f64, smooth: bool) {
        if smooth && self.playback.player_skipping() {
            self.playback.smooth_play(speed);
            return;
        }
        if !(self.workspace.viewer() == ViewerMode::Timeline && self.play_skipping(speed)) {
            self.playback.play_with(speed, smooth);
        }
    }

    pub(super) fn play_reviewed(&mut self) {
        let rate = self.review_rate();
        self.playback.set_review_speed(Some(rate));
        self.play(rate);
    }

    pub(super) fn follow_review(&mut self) {
        let Some(applied) = self.playback.review_speed() else {
            return;
        };
        if !self.playback.playing() {
            return;
        }
        let rate = self.review_rate();
        if (rate - applied).abs() > 0.001 {
            self.playback.set_review_speed(Some(rate));
            self.play(rate);
        }
    }

    pub(super) fn review_rate(&self) -> f64 {
        fast_review_rate(self.reviewed_frames(), self.project_fps())
    }

    pub(super) fn project_fps(&self) -> f64 {
        self.project.project().map_or(30.0, |p| p.fps().as_f64())
    }

    pub(super) fn reviewed_frames(&self) -> i64 {
        let sheet_id = &self.sheet();
        let Some(p) = self.project.project() else {
            return 0;
        };
        match self.workspace.viewer() {
            ViewerMode::Timeline => {
                let at = self.playback.position(TIMELINE);
                p.tracks(sheet_id)
                    .iter()
                    .rev()
                    .filter(|t| {
                        t.kind == vidcut_project::model::TrackKind::Video && t.video_enabled
                    })
                    .find_map(|t| {
                        t.clip_at(at)
                            .map(|i| t.clips.at(i))
                            .map(|c| (c.end() - c.start).max(0))
                    })
                    .unwrap_or(0)
            }
            ViewerMode::SourceClip => self
                .workspace
                .source_media()
                .and_then(|id| p.media(id).map(|m| p.media_frames(m)))
                .or(self.workspace.source_generator().map(|g| g.frames))
                .or(self
                    .workspace
                    .source_compound()
                    .and_then(|k| p.pooled_compound(k))
                    .map(|k| vidcut_project::nesting::length(p, sheet_id, k)))
                .or(self
                    .workspace
                    .source_loaded_timeline()
                    .and_then(|id| timeline_source_length(p, id)))
                .unwrap_or(0),
            ViewerMode::SourceTape | ViewerMode::MultiSource => {
                let at = self.playback.position(SOURCE);
                vidcut_bridge::source_entry(self.workspace.viewer(), self.workspace.tape(), at)
                    .map(|e| e.frames.max(0))
                    .unwrap_or(0)
            }
        }
    }

    pub(super) fn play_skipping(&mut self, speed: f64) -> bool {
        let sheet_id = &self.sheet();
        let (Some(parts), Some(p)) = (self.playback.skipping(), self.project.project()) else {
            return false;
        };
        let mut q = p.clone();
        if vidcut_edit::ops::remove_parts(&mut q, sheet_id, parts).is_err() {
            return false;
        }
        let skips = vidcut_edit::ops::removed_time(parts);
        let at = skipped_to(&skips, self.playback.position(TIMELINE));
        self.audition(Some(Audition {
            timeline: Box::new(q),
            at,
            speed,
            skips: Some(skips),
        }))
    }

    pub(super) fn set_skipping(&mut self, parts: Option<Vec<ClipSpans>>) -> bool {
        let has_parts = parts.is_some();
        self.playback.set_skipping(parts);
        let skipping = self.playback.player_skipping();
        let starts =
            has_parts && self.workspace.viewer() == ViewerMode::Timeline && !self.playback.held();
        if self.playback.playing() && (skipping || starts) {
            let speed = self.playback.snap(TIMELINE).speed;
            self.play(speed);
            return true;
        }
        skipping && self.playback.end_audition().is_some()
    }

    pub(super) fn audition(&mut self, audition: Option<Audition>) -> bool {
        let Some(a) = audition else {
            return self.playback.end_audition().is_some();
        };
        let q = &a.timeline;
        let sheet_id = &q.open_sheet();
        let Ok((mut plan, _)) = render::flatten_lanes(q, sheet_id, 0, q.end(sheet_id)) else {
            return false;
        };
        plan.fonts = crate::present_fonts(q);
        let missing = timeline::hear(&mut plan, q, &self.media_facts.duck_kept());
        let mut plan = self.preview_plan(plan);
        if a.skips.is_none() {
            plan.video = vec![render::VideoPiece::black(plan.frames)];
        }
        let heard = self
            .playback
            .audition(plan, a.at, a.speed, a.skips)
            .is_some();
        self.measure_ducking(missing);
        heard
    }

    pub(super) fn make_masks(&mut self, p: &Project, sheet_id: &SheetId) {
        if !vidcut_edit::editor::masked(p, sheet_id) {
            return;
        }
        if self.media_facts.masks_making() {
            return;
        }
        let (clicks, tracks) =
            vidcut_edit::editor::mask_remakes(p, sheet_id, false, &vidcut_render::has_stored_mask);
        let clicks: Vec<_> = (clicks.into_iter())
            .filter(|n| {
                !n.subjects
                    .iter()
                    .any(|(v, _)| self.media_facts.mask_failed(v))
            })
            .collect();
        let tracks: Vec<_> = (tracks.into_iter())
            .filter(|n| {
                !n.names
                    .iter()
                    .any(|(_, _, v)| self.media_facts.mask_failed(v))
            })
            .collect();
        if clicks.is_empty() && tracks.is_empty() {
            return;
        }
        self.media_facts.set_masks_making(true);
        self.jobs.start_background(
            JobKind::Masks,
            "media_facts",
            owners::jobs::JobWork::Masks {
                project: Box::new(p.clone()),
                clicks,
                tracks,
                prefs: self.settings.prefs_arc(),
            },
            &self.tx,
        );
    }

    pub(super) fn measure_ducking(&mut self, missing: Vec<Unmeasured>) {
        let Some(p) = self.project.project() else {
            return;
        };
        let missing = self.media_facts.unmeasured_duck(missing);
        let wanted: Vec<_> = missing
            .iter()
            .filter_map(|u| Some((u.clone(), p.media(u.media)?.clone())))
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.media_facts.mark_duck_measuring(&missing);
        self.jobs.start_background(
            JobKind::Ducking,
            "media_facts",
            owners::jobs::JobWork::Ducking {
                measured: missing,
                wanted,
                prefs: self.settings.prefs_arc(),
            },
            &self.tx,
        );
    }

    pub(super) fn preview_plan(&self, plan: RenderPlan) -> RenderPlan {
        let plan = shown(plan, self.settings.show_upscale());
        match self.project.project() {
            Some(p) => timeline::proxied(plan, p, self.media_facts.proxy_dir_path()),
            None => plan,
        }
    }

    pub(super) fn cache_delete(
        &mut self,
        what: vidcut_commands::CacheDelete,
        clips: Option<vidcut_commands::OneOrMany<vidcut_commands::ClipRef>>,
        dry_run: bool,
    ) -> Result<Response> {
        let sheet_id = &self.sheet();
        use vidcut_commands::CacheDelete;
        let p = self.project.project().ok_or_else(no_project)?;
        let playhead = Some(self.playback.position(TIMELINE));
        let deleted = match (what, clips) {
            (CacheDelete::All, None) => {
                if !dry_run && let Some(id) = self.playback.render_stop() {
                    self.jobs.cancel_unlisted(id);
                }
                self.playback.render_delete_all(dry_run)
            }
            (CacheDelete::Unused, None) => {
                if !dry_run && let Some(id) = self.playback.render_stop() {
                    self.jobs.cancel_unlisted(id);
                }
                self.playback.render_delete_unused(p, sheet_id, dry_run)
            }
            (CacheDelete::Clips, Some(refs)) => {
                let mut ranges = Vec::new();
                for r in refs.to_vec() {
                    let id = vidcut_edit::editor::resolve_clip(p, sheet_id, &r, playhead)?;
                    if let Some(c) = p.clip(sheet_id, id) {
                        ranges.push((c.start, c.end(), Some(p.files_played([c.clip]))));
                    }
                }
                if !dry_run && let Some(id) = self.playback.render_stop() {
                    self.jobs.cancel_unlisted(id);
                }
                self.playback
                    .render_delete_frames(p, sheet_id, &ranges, dry_run)
            }
            (CacheDelete::Clips, None) => {
                return Err(Error::usage("cache.delete clips needs the clips"));
            }
            (_, Some(_)) => {
                return Err(Error::usage("clips go with cache.delete clips only"));
            }
        };
        self.flush_render_actions();
        if !dry_run {
            self.schedule_timeline();
        }
        let mut r = Response {
            result: vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::CacheDelete(
                vidcut_commands::CacheDeleteAnswer { deleted },
            )),
            dry_run,
            ..Response::default()
        };
        r.dry_run = dry_run;
        Ok(r)
    }

    pub(super) fn cache_clear(&mut self, projects: &[PathBuf], dry_run: bool) -> Result<Response> {
        let has_project = self.project.is_open();
        if !dry_run && let Some(id) = self.playback.render_stop() {
            self.jobs.cancel_unlisted(id);
        }
        let files = self.settings.checked_playback_files()?;
        let cleared = self
            .playback
            .render_clear(projects, files, has_project, dry_run)?;
        self.flush_render_actions();
        if has_project && !dry_run {
            self.schedule_timeline();
        }
        Ok(Response {
            result: vidcut_commands::Answer::Project(vidcut_commands::ProjectAnswer::CacheClear(
                cleared,
            )),
            dry_run,
            ..Response::default()
        })
    }

    pub(super) fn schedule_timeline(&mut self) {
        self.playback.schedule_timeline();
    }

    pub(super) fn recount_render_cache(&mut self) {
        self.playback.render_recount();
        self.flush_render_actions();
    }

    pub(super) fn schedule_preview(&mut self) {
        self.playback.schedule_preview();
    }

    fn heard(&mut self) -> Option<Arc<timeline::Heard>> {
        if let Some(heard) = self.playback.heard() {
            return Some(heard);
        }
        let mut p = self.project.project()?.clone();
        let sheet_id = &p.open_sheet();
        self.make_masks(&p, sheet_id);
        vidcut_edit::editor::masks_made_only(&mut p, &vidcut_render::has_stored_mask);
        self.dirty |= self
            .playback
            .render_plan(&p, sheet_id, self.settings.show_upscale());
        self.flush_render_actions();
        let roll = match self.playback.playback_post_roll() {
            true => (self.settings.post_roll_secs() * p.fps().as_f64()).round() as i64,
            false => 0,
        };
        let (ducks, tx) = (self.media_facts.duck_kept(), self.tx.clone());
        let heard = Arc::new(timeline::Heard::of(sheet_id, p, roll.max(0) + 1, ducks, tx));
        self.playback.set_heard(heard.clone());
        Some(heard)
    }

    pub(super) fn refresh_timeline(&mut self, at: Option<i64>) -> Option<u64> {
        self.playback.set_timeline_due(false);
        let mut heard = self.heard()?;
        let mut p = heard.project.clone();
        let sheet = heard.sheet;
        let sheet_id = &sheet;
        for (id, picture) in self.playback.free_pictures() {
            if let Some((t, c)) = p.find_clip(sheet_id, *id) {
                p.tracks_mut(sheet_id).clip_mut(t, c).picture = picture.clone().stored();
            }
        }
        if let Some((id, title)) = self.playback.title_preview()
            && let Some((t, c)) = p.find_clip(sheet_id, *id)
            && p.tracks(sheet_id).at(t).clips[c].title().is_some()
        {
            p.tracks_mut(sheet_id).clip_mut(t, c).source =
                vidcut_project::model::ClipSource::Title(Box::new(title.clone()));
        }
        let mut scrolled = None;
        if let Some(FreeTitle {
            title,
            at,
            fraction,
            gap,
        }) = self.playback.free_title()
        {
            let len = lookup::titles::default_length(&p);
            let added =
                vidcut_edit::ops::titles::add(&mut p, sheet_id, None, *at, len, title, None, *gap);
            if let Ok((id, _)) = added
                && let Some(c) = p.clip(sheet_id, id)
                && let Some(shown) = c.title().filter(|t| t.moves())
            {
                scrolled = Some(timeline::Scrolled {
                    title: shown.clone(),
                    span: (c.start, c.end()),
                    off: (fraction * len as f64).round() as i64 - (at - c.start),
                });
            }
            if p.end(sheet_id) != heard.end {
                let (ducks, tx) = (self.media_facts.duck_kept(), self.tx.clone());
                let longer = timeline::Heard::of(sheet_id, p.clone(), heard.tail, ducks, tx);
                heard = Arc::new(longer);
            }
        }
        if !self.playback.free_pictures().is_empty() {
            vidcut_edit::editor::masks_made_only(&mut p, &vidcut_render::has_stored_mask);
        }
        let end = heard.end;
        if end == 0 {
            self.playback.unload(TIMELINE);
            return None;
        }
        let mut head = render::framed(&p, (0, end + heard.tail));
        head.fonts = crate::present_fonts(&p);
        head.colors = self
            .project
            .snap()
            .map_or_else(|| render::timeline_colors(&p, sheet_id), |s| s.colors);
        let cache = self.playback.render_kept(&p);
        self.flush_render_actions();
        let shown = timeline::Shown {
            end,
            scrolled,
            upscale: self.settings.show_upscale(),
            cache,
            proxies: self.media_facts.proxy_dir(),
            heard,
            head: head.clone(),
            project: p,
        };
        self.playback
            .load(TIMELINE, head, Some(Arc::new(shown)), at)
    }
}
