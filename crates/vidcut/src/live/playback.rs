use crate::env::AvEnv;
use crate::paths;
use crate::threads::Work;
use serde_json::json;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use vidcut_av::burn::FontSet;
use vidcut_core::Error;
use vidcut_core::Project;
use vidcut_core::Response;
use vidcut_core::Result;
use vidcut_core::disk_cache;
use vidcut_core::disk_cache::Kind;
use vidcut_core::duck::Unmeasured;
use vidcut_core::editor::Env;
use vidcut_core::model::Title;
use vidcut_core::ops::ClipSpans;
use vidcut_core::render;
use vidcut_core::render::RenderPlan;
use vidcut_core::request::ViewerMode;

use super::helpers::*;
use super::player::skipped_to;
use super::project;
use super::project::OpenProject;
use super::snapshot;
use super::*;

impl Live {
    pub(super) fn open_path(&self) -> Option<PathBuf> {
        self.project.as_ref().map(|p| p.store.path().to_path_buf())
    }

    pub(super) fn open_project(&mut self, path: &Path, create: Option<project::New>) -> Result<()> {
        if let Some(old) = self.project.as_mut() {
            old.close();
        }
        let open = OpenProject::open(path, create, self.tx.clone())?;
        self.render.open(open.store.path());
        let proxies = AvEnv::for_project(open.store.path()).proxy_dir();
        for m in &open.project().media {
            if let Some(proxy) = &m.proxy {
                disk_cache::used(&proxy.path_in(&proxies));
            }
        }
        self.project = Some(open);
        self.selection = Selection::default();
        self.source_media = None;
        self.source_generator = None;
        self.source_compound = None;
        self.source_loaded_timeline = None;
        self.source_timeline = None;
        self.generator_position = 0;
        self.multi_marks = Default::default();
        self.multi_alone = false;
        self.multi_bin = None;
        self.multi_position = 0;
        self.multi_media = None;
        self.source_content = None;
        self.source_positions.clear();
        self.tape_position = 0;
        self.player.unload(SOURCE);
        self.player.unload(TIMELINE);
        self.skipping = None;
        self.player.end_audition();
        self.free_title = None;
        self.free_pictures.clear();
        self.title_preview = None;
        self.timeline_base = None;
        self.source_cache = None;
        self.thumbs = Arc::new(HashSet::new());
        self.thumbs_wanted.clear();
        self.waveforms = Arc::new(HashMap::new());
        self.waveforms_wanted.clear();
        self.duck_kept.clear();
        self.duck_failed.clear();
        self.remember_recent(path);
        self.register();
        self.refresh_registers();
        self.project_changed(None);
        Ok(())
    }

    pub(super) fn remember_recent(&self, path: &Path) {
        let file = paths::state_dir().join("recent.json");
        let canonical = vidcut_core::dirs::canonical(path).unwrap_or(path.to_path_buf());
        let held = vidcut_core::temp::lock(&file);
        let mut recent: Vec<PathBuf> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        recent.retain(|p| p != &canonical);
        recent.insert(0, canonical);
        recent.truncate(10);
        if held.is_ok() {
            let _ = vidcut_core::temp::write(&file, json!(recent).to_string().as_bytes());
        }
        crate::render_caches::remember(path);
    }

    pub(super) fn project_changed(&mut self, response: Option<&Response>) {
        let Some(open) = &self.project else {
            self.project_snap = None;
            self.missing_watch.watch(Vec::new(), Vec::new());
            self.playheads.clear();
            self.open_timeline = None;
            return;
        };
        let env = AvEnv::for_project(open.store.path());
        let folder = env.proxy_dir();
        self.still_dir = Arc::from(env.stills_dir());
        self.powergrades_dir = Arc::from(env.powergrades_dir());
        let pg_file = self.powergrades_dir.join("library.json");
        let stamp = std::fs::metadata(&pg_file)
            .ok()
            .map(|m| (m.modified().ok(), m.len()));
        let mut pg_err = None;
        if self.powergrades_stamp != Some(stamp) {
            match env.load_powergrades() {
                Ok(pg) => {
                    self.powergrades = Arc::new(pg);
                    self.powergrades_stamp = Some(stamp);
                }
                Err(e) => pg_err = Some(e.message),
            }
        }
        let p = open.project();
        let fonts = FontSet::of(&p.fonts());
        let fonts_changed = (self.project_snap.as_ref()).is_none_or(|s| s.fonts != fonts);
        self.missing_watch.watch(
            p.pool_media()
                .map(|m| (m.id.clone(), m.path.clone()))
                .collect(),
            p.pool_media()
                .filter_map(|m| Some((m.id.clone(), m.proxy.as_ref()?.path_in(&folder))))
                .collect(),
        );
        let proxy_dir_changed = *self.proxy_dir != *folder;
        self.proxy_dir = Arc::from(folder);
        let mut fresh = p.clone();
        vidcut_core::editor::masks_refreshed(&mut fresh);
        let project = Arc::new(fresh);
        let path = open.store.path().to_path_buf();
        if let Some(msg) = pg_err {
            self.notice(msg, true);
        }
        let history = match self.project.as_mut().map(OpenProject::steps) {
            Some(Ok(steps)) => Arc::new(steps),
            Some(Err(e)) => {
                self.notice(e.message, true);
                self.project_snap
                    .as_ref()
                    .map(|s| s.history.clone())
                    .unwrap_or_default()
            }
            None => Default::default(),
        };
        let prev_project = self.project_snap.as_ref().map(|s| s.project.clone());
        let prev_colors = self.project_snap.as_ref().map(|s| s.colors);
        let colors = vidcut_core::render::timeline_colors(&project);
        self.history_preview = None;
        self.preview_wanted = None;
        self.project_snap = Some(ProjectSnap {
            path,
            colors,
            project: project.clone(),
            history,
            fonts,
        });
        let p = &*project;
        let media: HashSet<String> = p.pool_media().map(|m| m.id.clone()).collect();
        self.selection.media.retain(|m| media.contains(m));
        self.selection.clips.retain(|c| p.clip(c).is_some());
        self.selection.thumbnails.retain(|c| p.clip(c).is_some());
        self.selection.stills.retain(|s| p.still(s).is_some());
        self.selection.cues.retain(|c| p.cue(c).is_some());
        self.selection.keep_order();
        if let Some(t) = self.source_timeline.as_mut()
            && let Some(c) = p.clip(&t.clip)
        {
            if let Some(id) = t.timeline.as_deref()
                && let Some(k) = p.compound(id)
            {
                t.marks = nested_timeline_marks(p, c, k);
                self.sync_loop();
            } else if let Some(m) = p.media(&t.media) {
                t.marks = timeline_marks(p, c, m);
                self.sync_loop();
            }
        }
        if self
            .source_media
            .as_ref()
            .is_some_and(|m| !media.contains(m))
        {
            self.source_media = None;
        }
        let compound_open = self.source_compound.is_some();
        if self
            .source_compound
            .as_ref()
            .is_some_and(|k| p.pooled_compound(k).is_none())
        {
            self.source_compound = None;
        }
        let source_timeline_open = self.source_loaded_timeline.is_some();
        if self
            .source_loaded_timeline
            .as_ref()
            .is_some_and(|id| p.find_timeline(id).is_none())
        {
            self.source_loaded_timeline = None;
        }
        let _ = response;
        self.check_media();
        self.schedule_timeline();
        self.switch_playhead();
        if fonts_changed
            || source_needs_refresh(
                prev_project.as_deref(),
                &project,
                proxy_dir_changed,
                compound_open || source_timeline_open,
                self.source_generator.is_some(),
                prev_colors != Some(colors),
            )
        {
            self.refresh_source();
        }
        self.dirty = true;
    }

    pub(super) fn switch_playhead(&mut self) {
        let Some(open) = &self.project else { return };
        let p = open.project();
        let path = open.store.path().to_path_buf();
        let now = p.sheet_key().map(|id| (path.clone(), id));
        if self
            .open_timeline
            .as_ref()
            .is_some_and(|(at, _)| *at != path)
        {
            self.playheads.clear();
        }
        let active_key = p.sheet_key();
        let stale: Vec<String> = self
            .playheads
            .iter()
            .filter_map(|(id, _)| {
                let keep = p.timelines.iter().any(|t| t.id == *id)
                    || active_key.as_deref() == Some(id.as_str())
                    || id.contains("::");
                (!keep).then(|| id.clone())
            })
            .collect();
        for id in stale {
            self.playheads.remove(&id);
        }
        if now == self.open_timeline {
            return;
        }
        let was = std::mem::replace(&mut self.open_timeline, now.clone());
        let same_project = was.as_ref().is_some_and(|(at, _)| *at == path);
        if let Some((_, old)) = was.filter(|_| same_project) {
            self.playheads.insert(old, self.player.position(TIMELINE));
        }
        if same_project {
            self.selection.clips.clear();
            self.selection.thumbnails.clear();
            self.selection.cues.clear();
            self.selection.ranges.clear();
        }
        let Some((_, id)) = now else { return };
        if same_project {
            let at = self.playheads.get(&id).copied().unwrap_or(0);
            self.seek(TIMELINE, at, false);
        }
    }

    pub(super) fn refresh_transcribed(&mut self, job_ended: bool) {
        let Some(open) = &self.project else { return };
        let now = crate::env::transcribed(open.project().media.iter());
        if job_ended || *self.transcribed != now {
            self.transcribed = Arc::new(now);
            self.dirty = true;
        }
    }

    pub(super) fn forget_removed(&mut self, media: &[vidcut_core::model::Media]) {
        let ids: HashSet<&str> = media.iter().map(|m| m.id.as_str()).collect();
        let stays = |id: &String| ids.contains(id.as_str());
        if !self.thumbs.iter().all(stays) {
            Arc::make_mut(&mut self.thumbs).retain(stays);
        }
        self.thumbs_wanted.retain(|id, _| stays(id));
        if !self.waveforms.keys().all(stays) {
            Arc::make_mut(&mut self.waveforms).retain(|id, _| stays(id));
        }
        self.waveforms_wanted.retain(|id, _| stays(id));
        self.duck_failed.retain(|u| stays(&u.media));
        if !self.duck_kept.is_empty() {
            let origins: HashSet<_> = media.iter().map(paths::media_origin).collect();
            let stale: Vec<_> = self
                .duck_kept
                .iter()
                .filter(|((_, origin), _)| !origins.contains(origin))
                .map(|(k, _)| k.clone())
                .collect();
            for k in stale {
                self.duck_kept.remove(&k);
            }
        }
    }

    pub(super) fn check_media(&mut self) {
        self.refresh_transcribed(false);
        let Some(open) = &self.project else { return };
        let media: Vec<_> = open.project().media.to_vec();
        let settings = open.project().settings.clone();
        let channels = settings.channels;
        self.forget_removed(&media);
        for m in media {
            let version = media_version(&m);
            let lut = m.input_lut_in(&settings).map(Path::to_path_buf);
            let look = crate::thumbcache::look(&m, lut.as_deref());
            let pictures = format!("{version}|{look}");
            if self.thumbs_on
                && m.info.video.is_some()
                && self.thumbs_wanted.get(&m.id) != Some(&pictures)
            {
                self.thumbs_wanted.insert(m.id.clone(), pictures.clone());
                if self.thumbs.contains(&m.id) {
                    Arc::make_mut(&mut self.thumbs).remove(&m.id);
                }
                let (tx, id, media) = (self.tx.clone(), m.id.clone(), m.clone());
                let wanted = pictures;
                self.workers.run(move || {
                    let _ = tx.send(Msg::Thumbs {
                        media: id,
                        wanted,
                        result: make_thumbs(&media, (lut.as_deref(), &look)),
                    });
                });
            }
            let sound = format!("{version}|{channels}ch");
            if !m.info.audio.is_empty() && self.waveforms_wanted.get(&m.id) != Some(&sound) {
                self.waveforms_wanted.insert(m.id.clone(), sound.clone());
                if self.waveforms.contains_key(&m.id) {
                    let mut map = (*self.waveforms).clone();
                    map.remove(&m.id);
                    self.waveforms = Arc::new(map);
                }
                let (tx, id, path) = (self.tx.clone(), m.id.clone(), m.path.clone());
                let streams = m.info.audio.len();
                let wanted = sound;
                let origin = paths::media_origin(&m);
                let cache = Kind::Waveforms.file(&origin, &format!("peaks-{channels}ch"));
                self.workers.run(move || {
                    let cached = disk_cache::read(&cache)
                        .and_then(|b| vidcut_av::waveform::Waveform::from_bytes(origin.check(&b)?));
                    let result = match cached {
                        Some(w) => Ok(w),
                        None => vidcut_av::waveform::waveform(&path, 0, WAVEFORM_RATE, channels)
                            .map(|mut w| {
                                w.sources =
                                    vidcut_av::waveform::sources(&path, streams, WAVEFORM_RATE);
                                w
                            })
                            .map_err(|e| e.to_string())
                            .inspect(|w| {
                                let _ = disk_cache::write(&cache, &origin.stamp(&w.to_bytes()));
                            }),
                    };
                    let _ = tx.send(Msg::Waveform {
                        media: id,
                        wanted,
                        result,
                    });
                });
            }
        }
    }

    pub(super) fn play(&mut self, speed: f64) {
        self.play_with(speed, false);
    }

    pub(super) fn play_with(&mut self, speed: f64, smooth: bool) {
        if smooth && self.player.skipping() {
            self.player.smooth_play(speed);
            return;
        }
        if !(self.viewer == ViewerMode::Timeline && self.play_skipping(speed)) {
            self.player.play_with(speed, smooth);
        }
    }

    pub(super) fn play_reviewed(&mut self) {
        let rate = self.review_rate();
        self.review_speed = Some(rate);
        self.play(rate);
    }

    pub(super) fn follow_review(&mut self) {
        let Some(applied) = self.review_speed else {
            return;
        };
        if !self.player.playing() {
            return;
        }
        let rate = self.review_rate();
        if (rate - applied).abs() > 0.001 {
            self.review_speed = Some(rate);
            self.play(rate);
        }
    }

    pub(super) fn review_rate(&self) -> f64 {
        fast_review_rate(self.reviewed_frames(), self.project_fps())
    }

    pub(super) fn project_fps(&self) -> f64 {
        self.project
            .as_ref()
            .map_or(30.0, |o| o.project().fps().as_f64())
    }

    pub(super) fn reviewed_frames(&self) -> i64 {
        let Some(open) = &self.project else {
            return 0;
        };
        let p = open.project();
        match self.viewer {
            ViewerMode::Timeline => {
                let at = self.player.position(TIMELINE);
                p.tracks
                    .iter()
                    .rev()
                    .filter(|t| t.kind == vidcut_core::model::TrackKind::Video && t.video_enabled)
                    .find_map(|t| {
                        t.clip_at(at)
                            .map(|i| (t.clips[i].end() - t.clips[i].start).max(0))
                    })
                    .unwrap_or(0)
            }
            ViewerMode::SourceClip => self
                .source_media
                .as_ref()
                .and_then(|id| p.media(id).map(|m| p.media_frames(m)))
                .or(self.source_generator.as_ref().map(|g| g.frames))
                .or(self
                    .source_compound
                    .as_ref()
                    .and_then(|k| p.pooled_compound(k))
                    .map(|k| vidcut_core::ops::compound::length(p, k)))
                .or(self
                    .source_loaded_timeline
                    .as_deref()
                    .and_then(|id| timeline_source_length(p, id)))
                .unwrap_or(0),
            ViewerMode::SourceTape | ViewerMode::MultiSource => {
                let at = self.player.position(SOURCE);
                snapshot::source_entry(self.viewer, &self.tape, at)
                    .map(|e| e.frames.max(0))
                    .unwrap_or(0)
            }
        }
    }

    pub(super) fn play_skipping(&mut self, speed: f64) -> bool {
        let (Some(parts), Some(open)) = (&self.skipping, &self.project) else {
            return false;
        };
        let p = open.project();
        let mut q = p.clone();
        if vidcut_core::ops::remove_parts(&mut q, parts).is_err() {
            return false;
        }
        let skips = vidcut_core::ops::removed_time(parts);
        let at = skipped_to(&skips, self.player.position(TIMELINE));
        self.audition(Some(Audition {
            timeline: Box::new(q),
            at,
            speed,
            skips: Some(skips),
        }))
    }

    pub(super) fn set_skipping(&mut self, parts: Option<Vec<ClipSpans>>) -> bool {
        self.skipping = parts;
        let skipping = self.player.skipping();
        let starts = self.skipping.is_some()
            && self.viewer == ViewerMode::Timeline
            && !self.player.auditioning();
        if self.player.playing() && (skipping || starts) {
            let speed = self.player.snap(TIMELINE).speed;
            self.play(speed);
            return true;
        }
        skipping && self.player.end_audition().is_some()
    }

    pub(super) fn audition(&mut self, audition: Option<Audition>) -> bool {
        let Some(a) = audition else {
            return self.player.end_audition().is_some();
        };
        let q = &a.timeline;
        let Ok((mut plan, _)) = render::flatten_lanes(q, 0, q.end()) else {
            return false;
        };
        self.hear_ducking(&mut plan, q);
        let mut plan = self.preview_plan(plan);
        if a.skips.is_none() {
            plan.video = vec![render::VideoPiece::black(plan.frames)];
        }
        self.player.audition(plan, a.at, a.speed, a.skips).is_some()
    }

    pub(super) fn make_masks(&mut self, p: &mut Project) {
        if !vidcut_core::editor::masked(p) {
            return;
        }
        vidcut_core::editor::masks_refreshed(p);
        if self.masks_making {
            return;
        }
        let (clicks, tracks) = vidcut_core::editor::mask_remakes(p, false);
        let failed = &self.masks_failed;
        let clicks: Vec<_> = (clicks.into_iter())
            .filter(|n| !n.subjects.iter().any(|(v, _)| failed.contains(v)))
            .collect();
        let tracks: Vec<_> = (tracks.into_iter())
            .filter(|n| !n.names.iter().any(|(_, _, v)| failed.contains(v)))
            .collect();
        if clicks.is_empty() && tracks.is_empty() {
            return;
        }
        self.masks_making = true;
        let tx = self.tx.clone();
        let _ = crate::threads::spawn("vidcut-masks", Work::Job, move || {
            let env = AvEnv::new();
            let mut failed = Vec::new();
            let mut error = None;
            for need in &clicks {
                if let Err(e) = vidcut_core::editor::mask_made(&env, need) {
                    error.get_or_insert(e.message);
                    failed.extend(need.subjects.iter().map(|(v, _)| v.clone()));
                }
            }
            for need in &tracks {
                if let Err(e) = vidcut_core::editor::mask_tracked(&env, need) {
                    error.get_or_insert(e.message);
                    failed.extend(need.names.iter().map(|(_, _, v)| v.clone()));
                }
            }
            let _ = tx.send(Msg::MasksMade { failed, error });
        });
    }

    pub(super) fn hear_ducking(&mut self, plan: &mut RenderPlan, p: &Project) {
        if !vidcut_core::duck::any(plan) {
            trim_duck_kept(&mut self.duck_kept, &HashSet::new(), DUCK_KEPT);
            return;
        }
        let mut active = HashSet::new();
        let held = &mut self.duck_kept;
        let mut kept = |m: &vidcut_core::model::Media,
                        stream: u32,
                        detect: vidcut_core::model::DuckDetect|
         -> Result<Option<vidcut_core::duck::Measured>> {
            let key = crate::env::measure_key(m, stream, detect);
            let got = held.get(&key).cloned();
            active.insert(key);
            Ok(got)
        };
        let Ok(missing) = vidcut_core::duck::hear(plan, p, &mut kept) else {
            return;
        };
        trim_duck_kept(&mut self.duck_kept, &active, DUCK_KEPT);
        let missing: Vec<Unmeasured> = missing
            .into_iter()
            .filter(|m| !self.duck_measuring.contains(m) && !self.duck_failed.contains(m))
            .filter(|m| !self.missing.contains(&m.media))
            .collect();
        let wanted: Vec<_> = missing
            .iter()
            .filter_map(|u| Some((u.clone(), p.media(&u.media)?.clone())))
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.duck_measuring.extend(missing.iter().cloned());
        let tx = self.tx.clone();
        let _ = crate::threads::spawn("vidcut-measure", Work::Job, move || {
            let mut failed = None;
            let mut failed_ids = Vec::new();
            let mut kept = Vec::new();
            for (u, m) in &wanted {
                match crate::env::measure_duck(m, u.stream, u.detect, false) {
                    Ok(one) => kept.push(one),
                    Err(e) => {
                        failed.get_or_insert(e.message);
                        failed_ids.push(u.clone());
                    }
                }
            }
            let _ = tx.send(Msg::DuckHeard {
                measured: missing,
                kept,
                failed,
                failed_ids,
            });
        });
    }

    pub(super) fn preview_plan(&self, plan: RenderPlan) -> RenderPlan {
        self.proxied(self.shown_plan(plan))
    }

    pub(super) fn shown_plan(&self, plan: RenderPlan) -> RenderPlan {
        shown(plan, self.show_upscale)
    }

    pub(super) fn proxied(&self, mut plan: RenderPlan) -> RenderPlan {
        if let Some(open) = &self.project {
            let timeline = plan.colors;
            vidcut_core::preview::apply_proxies(
                &mut plan,
                open.project(),
                &self.proxy_dir,
                Path::is_file,
                |m, s| s.ai() && vidcut_av::upscale::unfit(m, s.upscaler, timeline).is_some(),
            );
        }
        plan
    }

    pub(super) fn cache_delete(
        &mut self,
        what: vidcut_core::request::CacheDelete,
        clips: Option<vidcut_core::request::OneOrMany<vidcut_core::request::ClipRef>>,
        dry_run: bool,
    ) -> Result<Response> {
        use vidcut_core::request::CacheDelete;
        let p = self.project.as_ref().ok_or_else(no_project)?.project();
        let playhead = Some(self.player.position(TIMELINE));
        let deleted = match (what, clips) {
            (CacheDelete::All, None) => self.render.delete_all(dry_run),
            (CacheDelete::Unused, None) => self.render.delete_unused(p, dry_run),
            (CacheDelete::Clips, Some(refs)) => {
                let mut ranges = Vec::new();
                for r in refs.to_vec() {
                    let id = vidcut_core::editor::resolve_clip(p, &r, playhead)?;
                    if let Some(c) = p.clip(&id) {
                        let media = match p.clip_compound(c) {
                            Some(k) => vidcut_core::otio::played_by(p, k),
                            None => vec![c.media.clone()],
                        };
                        ranges.push((c.start, c.end(), Some(media)));
                    }
                }
                self.render.delete_frames(p, &ranges, dry_run)
            }
            (CacheDelete::Clips, None) => {
                return Err(Error::usage("cache.delete clips needs the clips"));
            }
            (_, Some(_)) => {
                return Err(Error::usage("clips go with cache.delete clips only"));
            }
        };
        if !dry_run {
            self.schedule_timeline();
        }
        let mut r = answer(json!({ "deleted": deleted }));
        r.dry_run = dry_run;
        Ok(r)
    }

    pub(super) fn cache_clear(&mut self, projects: &[PathBuf], dry_run: bool) -> Result<Response> {
        let open = self.project.is_some().then(|| self.render.folder());
        let render = &mut self.render;
        let cleared = crate::render_caches::clear(projects, dry_run, |dir| {
            (open.as_deref() == Some(dir)).then(|| render.delete_all(false))
        })?;
        if open.is_some() && !dry_run {
            self.schedule_timeline();
        }
        let mut r = answer(cleared);
        r.dry_run = dry_run;
        Ok(r)
    }

    pub(super) fn proxied_video(
        &self,
        video: Vec<render::VideoPiece>,
        colors: vidcut_core::model::TimelineSpace,
    ) -> Vec<render::VideoPiece> {
        let Some(open) = &self.project else {
            return video;
        };
        if !open.project().settings.use_proxies {
            return video;
        }
        let p = open.project();
        let mut stub = RenderPlan {
            fps: p.fps(),
            width: p.width(),
            height: p.height(),
            sample_rate: p.settings.sample_rate,
            channels: p.settings.channels,
            frames: 0,
            video,
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 0),
            lead: 0,
            name: String::new(),
            colors,
            output_colors: None,
            resize_filter: p.resize_filter(),
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: p.fonts(),
        };
        vidcut_core::preview::apply_proxies(
            &mut stub,
            p,
            &self.proxy_dir,
            Path::is_file,
            |m, s| s.ai() && vidcut_av::upscale::unfit(m, s.upscaler, colors).is_some(),
        );
        stub.video
    }

    pub(super) fn schedule_timeline(&mut self) {
        self.timeline_base = None;
        self.schedule_preview();
    }

    pub(super) fn schedule_preview(&mut self) {
        let now = Instant::now();
        let due = match self.timeline_loaded_at {
            Some(at) if now < at + RELOAD_EVERY => at + RELOAD_EVERY,
            _ => now,
        };
        self.timeline_due = Some(self.timeline_due.map_or(due, |d| d.min(due)));
    }

    pub(super) fn refresh_timeline(&mut self) -> Option<u64> {
        self.refresh_timeline_at(None)
    }

    pub(super) fn build_timeline_base(&mut self) -> Option<TimelineBase> {
        let mut p = self.project.as_ref()?.project().clone();
        self.make_masks(&mut p);
        let end = p.end();
        if end == 0 {
            return None;
        }
        vidcut_core::editor::masks_made_only(&mut p);
        let built = match self.project_snap.as_ref() {
            Some(s) => render::flatten_lanes_in_colors(&p, 0, end, s.colors),
            None => render::flatten_lanes(&p, 0, end),
        };
        let (mut plan, lanes) = match built {
            Ok(planned) => planned,
            Err(e) => {
                self.notice(format!("timeline preview: {}", e.message), true);
                return None;
            }
        };
        self.hear_ducking(&mut plan, &p);
        let mut plan = self.shown_plan(plan);
        if self.render.apply(&mut plan, &p) {
            self.dirty = true;
        }
        let plan = self.proxied(plan);
        Some(TimelineBase {
            prepared: p,
            plan,
            lanes,
        })
    }

    pub(super) fn refresh_timeline_at(&mut self, at: Option<i64>) -> Option<u64> {
        let has_preview = !self.free_pictures.is_empty()
            || self.title_preview.is_some()
            || self.free_title.is_some();
        if self.timeline_base.is_none() {
            self.timeline_base = self.build_timeline_base();
        }
        if let Some(mut base) = self.timeline_base.take() {
            if !has_preview {
                let mut plan = base.plan.clone();
                let lanes = base.lanes.clone();
                self.timeline_base = Some(base);
                self.timeline_loaded_at = Some(Instant::now());
                apply_post_roll(&mut plan, self.playback_post_roll, self.post_roll_secs);
                return self.player.load(TIMELINE, plan, lanes, at);
            }
            let patched = patch_preview_plan(
                &mut base,
                &self.free_pictures,
                self.title_preview.as_ref(),
                self.free_title.as_ref(),
                |video, colors| {
                    let mut video = video;
                    shown_pieces(&mut video, self.show_upscale);
                    self.proxied_video(video, colors)
                },
            );
            let lanes = base.lanes.clone();
            self.timeline_base = Some(base);
            match patched {
                Ok(Some(mut plan)) => {
                    self.timeline_loaded_at = Some(Instant::now());
                    apply_post_roll(&mut plan, self.playback_post_roll, self.post_roll_secs);
                    return self.player.load(TIMELINE, plan, lanes, at);
                }
                Ok(None) => {}
                Err(e) => {
                    self.notice(format!("timeline preview: {}", e.message), true);
                    return None;
                }
            }
        }
        self.refresh_timeline_full(at)
    }

    pub(super) fn refresh_timeline_full(&mut self, at: Option<i64>) -> Option<u64> {
        self.timeline_base = None;
        let mut p = self.project.as_ref()?.project().clone();
        self.make_masks(&mut p);
        for (id, picture) in &self.free_pictures {
            if let Some((t, c)) = p.find_clip(id) {
                p.tracks.clip_mut(t, c).picture =
                    (!picture.is_usual()).then(|| picture.clone().into());
            }
        }
        if let Some((id, title)) = &self.title_preview
            && let Some((t, c)) = p.find_clip(id)
            && p.tracks.at(t).clips[c].title.is_some()
        {
            p.tracks.clip_mut(t, c).title = Some(title.clone());
        }
        let mut scrolled: Option<(Title, (i64, i64), i64)> = None;
        if let Some(FreeTitle {
            title,
            at,
            fraction,
            gap,
        }) = &self.free_title
        {
            let len = vidcut_core::ops::titles::default_length(&p);
            if let Ok((id, _)) =
                vidcut_core::ops::titles::add(&mut p, None, *at, len, title, None, *gap)
                && let Some(c) = p.clip(&id)
                && let Some(shown) = c.title.as_ref().filter(|t| t.moves())
            {
                let off = (fraction * len as f64).round() as i64 - (at - c.start);
                scrolled = Some((shown.clone(), (c.start, c.end()), off));
            }
        }
        let end = p.end();
        if end == 0 {
            self.player.unload(TIMELINE);
            return None;
        }
        vidcut_core::editor::masks_made_only(&mut p);
        let (mut plan, lanes) = match render::flatten_lanes(&p, 0, end) {
            Ok(planned) => planned,
            Err(e) => {
                self.notice(format!("timeline preview: {}", e.message), true);
                return None;
            }
        };
        if let Some((shown, (a, b), off)) = &scrolled {
            let mut from = 0;
            for piece in &mut plan.video {
                let frames = piece.frames();
                if from < *b && from + frames > *a {
                    scroll_by(piece, shown, *off);
                }
                from += frames;
            }
        }
        self.hear_ducking(&mut plan, &p);
        let mut plan = self.shown_plan(plan);
        if self.render.apply(&mut plan, &p) {
            self.dirty = true;
        }
        let mut plan = self.proxied(plan);
        apply_post_roll(&mut plan, self.playback_post_roll, self.post_roll_secs);
        self.timeline_loaded_at = Some(Instant::now());
        self.player.load(TIMELINE, plan, lanes, at)
    }
}
