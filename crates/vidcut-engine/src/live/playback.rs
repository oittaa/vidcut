use crate::env::AvEnv;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use vidcut_base::{Error, Result};
use vidcut_commands::{Response, ViewerMode};
use vidcut_plan::render;
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::model::{Media, MediaId, TimelineSpace};
use vidcut_project::model::{SheetId, SheetKey};
use vidcut_project::time::rescale;
use vidcut_project::{Project, fingerprint};
use vidcut_system::disk_cache::Kind;
use vidcut_system::threads::Work;
use vidcut_system::{dirs, disk_cache};

use super::helpers::*;
use super::player::skipped_to;
use super::project;
use super::project::OpenProject;
use super::*;
use vidcut_project::lookup;
use vidcut_project::lookup::ClipSpans;

impl Live {
    pub(super) fn open_path(&self) -> Option<PathBuf> {
        self.project.as_ref().map(|p| p.store.path().to_path_buf())
    }

    pub(super) fn open_tag(&self) -> Option<(PathBuf, u64)> {
        self.open_path().map(|p| (p, self.open_epoch))
    }

    pub(super) fn open_project(&mut self, path: &Path, create: Option<project::New>) -> Result<()> {
        let again = vidcut_system::dirs::canonical(path).ok() == self.open_path();
        if again {
            self.close_project();
        }
        let open = OpenProject::open(path, create, self.tx.clone())?;
        if !again {
            self.close_project();
        }
        self.render.open(open.store.path());
        let proxies = AvEnv::for_project(open.store.path()).proxy_dir();
        for m in &open.project().media {
            if let Some(proxy) = &m.proxy {
                disk_cache::used(&proxy.path_in(&proxies));
            }
        }
        self.project = Some(open);
        self.open_epoch = self.open_epoch.wrapping_add(1);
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
        self.heard = None;
        self.source_cache = None;
        self.thumbs = Arc::new(HashSet::new());
        self.thumbs_wanted.clear();
        self.waveforms = Arc::new(HashMap::new());
        self.waveforms_wanted.clear();
        (self
            .duck_kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner))
        .clear();
        self.duck_failed.clear();
        self.remember_recent(path);
        self.register();
        self.refresh_registers();
        self.project_changed(None);
        Ok(())
    }

    pub(super) fn remember_recent(&self, path: &Path) {
        let file = dirs::state().join("recent.json");
        let canonical = vidcut_system::dirs::canonical(path).unwrap_or(path.to_path_buf());
        let held = vidcut_system::temp::lock(&file);
        let mut recent: Vec<PathBuf> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        recent.retain(|p| p != &canonical);
        recent.insert(0, canonical);
        recent.truncate(10);
        if held.is_ok() {
            let _ = vidcut_system::temp::write(&file, json!(recent).to_string().as_bytes());
        }
        crate::render_caches::remember(path);
    }

    pub(super) fn project_changed(&mut self, response: Option<&Response>) {
        let sheet_id = &self.sheet();
        let Some(open) = &self.project else {
            self.project_snap = None;
            self.missing_watch.watch(Vec::new(), Vec::new());
            self.playheads.clear();
            self.open_timeline = None;
            return;
        };
        let env = AvEnv::for_project(open.store.path());
        let home = (open.store.path().parent()).map_or_else(dirs::cache, Path::to_path_buf);
        let folder = self.render.files().proxies_in(&home);
        self.still_dir = Arc::from(self.render.files().stills_in(&home));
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
        let shown = (self.project_snap.as_ref()).filter(|s| s.path == open.store.path());
        let p_diff = shown.map(|s| vidcut_commands::project_diff::compare(&s.project, p));
        let same_media = p_diff.as_ref().is_some_and(|d| !d.media.changed);
        let same_settings = p_diff.as_ref().is_some_and(|d| !d.settings_changed);
        let fonts = match (shown, same_media) {
            (Some(s), true) => s.fonts.clone(),
            _ => crate::present_fonts(p).into(),
        };
        let fonts_changed = (self.project_snap.as_ref()).is_none_or(|s| s.fonts != fonts);
        let proxy_dir_changed = *self.proxy_dir != *folder;
        if !same_media || proxy_dir_changed {
            let proxy = |m: &Media| Some((m.id, m.proxy.as_ref()?.path_in(&folder)));
            self.missing_watch.watch(
                p.pool_media().map(|m| (m.id, m.path.clone())).collect(),
                p.pool_media().filter_map(proxy).collect(),
            );
        }
        self.proxy_dir = Arc::from(folder);
        let mut fresh = p.clone();
        vidcut_edit::editor::masks_refreshed(&mut fresh, sheet_id);
        let project = Arc::new(fresh);
        let path = open.store.path().to_path_buf();
        if let Some(msg) = pg_err {
            self.notice(msg, true);
        }
        let history = match self.project.as_mut().map(OpenProject::steps) {
            Some(Ok(steps)) => steps,
            Some(Err(e)) => {
                self.notice(e.message, true);
                self.project_snap
                    .as_ref()
                    .map(|s| s.history.clone())
                    .unwrap_or_default()
            }
            None => Default::default(),
        };
        let was = self.project_snap.as_ref().filter(|s| s.path == path);
        let prev_colors = was.map(|s| s.colors);
        let before_fps = was.map(|s| s.project.fps());
        let colors = self.colors_of(sheet_id, &project, prev_colors);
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
        let in_pool = |m: &MediaId| p.media(*m).is_some_and(|m| !m.removed);
        self.selection.media.retain(in_pool);
        self.selection
            .clips
            .retain(|&c| p.clip(sheet_id, c).is_some());
        self.selection
            .thumbnails
            .retain(|&c| p.clip(sheet_id, c).is_some());
        self.selection.stills.retain(|s| p.still(*s).is_some());
        self.selection
            .cues
            .retain(|&c| p.cue(sheet_id, c).is_some());
        self.selection.keep_order();
        if let Some(t) = self.source_timeline.as_mut()
            && let Some(c) = p.clip(sheet_id, t.clip)
        {
            if let Some(id) = t.timeline
                && let Some(k) = p.played(id)
            {
                t.marks = nested_timeline_marks(p, &c, k);
                self.sync_loop();
            } else if let Some(m) = t.media.and_then(|id| p.media(id)) {
                t.marks = timeline_marks(p, &c, m);
                self.sync_loop();
            }
        }
        if self.source_media.as_ref().is_some_and(|m| !in_pool(m)) {
            self.source_media = None;
        }
        let compound_open = self.source_compound.is_some();
        if self
            .source_compound
            .is_some_and(|k| p.pooled_compound(k).is_none())
        {
            self.source_compound = None;
        }
        let source_timeline_open = self.source_loaded_timeline.is_some();
        if self
            .source_loaded_timeline
            .is_some_and(|id| p.find_timeline(id).is_none())
        {
            self.source_loaded_timeline = None;
        }
        let _ = response;
        if !same_media || !same_settings {
            self.check_media();
        }
        let at = self.player.position(TIMELINE);
        self.schedule_timeline();
        if let (Some(was_fps), Some(diff)) = (before_fps, p_diff.as_ref()) {
            self.retimed_playheads(was_fps, p.fps(), diff, at);
        }
        self.switch_playhead();
        if fonts_changed
            || source_needs_refresh(
                p_diff.as_ref(),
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

    fn colors_of(
        &mut self,
        sheet_id: &SheetId,
        p: &Arc<Project>,
        was: Option<TimelineSpace>,
    ) -> TimelineSpace {
        self.uncolored = None;
        if was.is_none() {
            self.coloring = None;
        }
        if let Some(colors) = render::unpictured_colors(p) {
            return colors;
        }
        let Some(was) = was else {
            return render::timeline_colors(p, sheet_id);
        };
        self.uncolored = Some(p.clone());
        self.color_next();
        was
    }

    fn color_next(&mut self) {
        if self.coloring.is_some() {
            return;
        }
        let Some(p) = self.uncolored.take() else {
            return;
        };
        let (tx, of) = (self.tx.clone(), p.clone());
        let job = move || {
            let colors = render::timeline_colors(&of, &of.open_sheet());
            let _ = tx.send(Msg::Colors(of, colors));
        };
        let spawned = vidcut_system::threads::spawn("vidcut-colors", Work::Job, job);
        self.coloring = spawned.is_ok().then_some(p);
    }

    pub(super) fn colored(&mut self, of: &Arc<Project>, colors: TimelineSpace) {
        if !(self.coloring.as_ref()).is_some_and(|p| Arc::ptr_eq(p, of)) {
            return;
        }
        self.coloring = None;
        if self.uncolored.is_some() {
            return self.color_next();
        }
        if let Some(snap) = &mut self.project_snap
            && render::unpictured_colors(&snap.project).is_none()
            && snap.colors != colors
        {
            snap.colors = colors;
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
        if !diff.retimed.is_empty() {
            let held: Vec<(SheetKey, i64)> = (self.playheads.iter())
                .map(|(key, &at)| (key.clone(), at))
                .collect();
            let moved = |key: &SheetKey| {
                let id = key.timeline.filter(|_| key.path.is_empty())?;
                diff.retimed
                    .iter()
                    .find(|(t, _, _)| *t == id)
                    .map(|(_, a, b)| (*a, *b))
            };
            if held.iter().any(|(key, _)| moved(key).is_some()) {
                for (key, at) in held {
                    let at = moved(&key).map_or(at, |(a, b)| rescale(at, a, b));
                    self.playheads.insert(key, at);
                }
            }
        }
        if !diff.sheet_key_changed && was_fps != now_fps {
            self.seek(TIMELINE, rescale(at, was_fps, now_fps), false);
        }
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
        let stale: Vec<SheetKey> = self
            .playheads
            .iter()
            .filter_map(|(key, _)| {
                let keep = !key.path.is_empty()
                    || active_key.as_ref() == Some(key)
                    || key.timeline.is_some_and(|t| p.find_timeline(t).is_some());
                (!keep).then(|| key.clone())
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

    pub(super) fn forget_removed(&mut self, media: &[vidcut_project::model::Media]) {
        let ids: HashSet<MediaId> = media.iter().map(|m| m.id).collect();
        let stays = |id: &MediaId| ids.contains(id);
        if !self.thumbs.iter().all(stays) {
            Arc::make_mut(&mut self.thumbs).retain(stays);
        }
        self.thumbs_wanted.retain(|id, _| stays(id));
        if !self.waveforms.keys().all(stays) {
            Arc::make_mut(&mut self.waveforms).retain(|id, _| stays(id));
        }
        self.waveforms_wanted.retain(|id, _| stays(id));
        self.duck_failed.retain(|u| stays(&u.media));
        let mut duck_kept = (self.duck_kept.lock()).unwrap_or_else(PoisonError::into_inner);
        if !duck_kept.is_empty() {
            let origins: HashSet<_> = media.iter().map(fingerprint::media_origin).collect();
            let stale: Vec<_> = duck_kept
                .iter()
                .filter(|((_, origin), _)| !origins.contains(origin))
                .map(|(k, _)| k.clone())
                .collect();
            for k in stale {
                duck_kept.remove(&k);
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
            let lut_stamp = lut.as_deref().map(vidcut_media::files::lut_stamp);
            let look = vidcut_project::fingerprint::picture_look(&m, lut_stamp.as_deref());
            let pictures = format!("{version}|{look}");
            if self.thumbs_on
                && m.info.video.is_some()
                && self.thumbs_wanted.get(&m.id) != Some(&pictures)
            {
                self.thumbs_wanted.insert(m.id, pictures.clone());
                if self.thumbs.contains(&m.id) {
                    Arc::make_mut(&mut self.thumbs).remove(&m.id);
                }
                let (tx, id, media) = (self.tx.clone(), m.id, m.clone());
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
                self.waveforms_wanted.insert(m.id, sound.clone());
                if self.waveforms.contains_key(&m.id) {
                    let mut map = (*self.waveforms).clone();
                    map.remove(&m.id);
                    self.waveforms = Arc::new(map);
                }
                let (tx, id, path) = (self.tx.clone(), m.id, m.path.clone());
                let streams = m.info.audio.len();
                let wanted = sound;
                let origin = fingerprint::media_origin(&m);
                let cache = Kind::Waveforms.file(&origin.name, &format!("peaks-{channels}ch"));
                self.workers.run(move || {
                    let cached = disk_cache::read(&cache).and_then(|b| {
                        vidcut_project::waveform::Waveform::from_bytes(origin.check(&b)?)
                    });
                    let result = match cached {
                        Some(w) => Ok(w),
                        None => vidcut_media::waveform::waveform(&path, 0, WAVEFORM_RATE, channels)
                            .map(|mut w| {
                                w.sources =
                                    vidcut_media::waveform::sources(&path, streams, WAVEFORM_RATE);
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
        let sheet_id = &self.sheet();
        let Some(open) = &self.project else {
            return 0;
        };
        let p = open.project();
        match self.viewer {
            ViewerMode::Timeline => {
                let at = self.player.position(TIMELINE);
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
                .source_media
                .as_ref()
                .and_then(|&id| p.media(id).map(|m| p.media_frames(m)))
                .or(self.source_generator.as_ref().map(|g| g.frames))
                .or(self
                    .source_compound
                    .and_then(|k| p.pooled_compound(k))
                    .map(|k| vidcut_project::nesting::length(p, sheet_id, k)))
                .or(self
                    .source_loaded_timeline
                    .and_then(|id| timeline_source_length(p, id)))
                .unwrap_or(0),
            ViewerMode::SourceTape | ViewerMode::MultiSource => {
                let at = self.player.position(SOURCE);
                vidcut_bridge::source_entry(self.viewer, &self.tape, at)
                    .map(|e| e.frames.max(0))
                    .unwrap_or(0)
            }
        }
    }

    pub(super) fn play_skipping(&mut self, speed: f64) -> bool {
        let sheet_id = &self.sheet();
        let (Some(parts), Some(open)) = (&self.skipping, &self.project) else {
            return false;
        };
        let p = open.project();
        let mut q = p.clone();
        if vidcut_edit::ops::remove_parts(&mut q, sheet_id, parts).is_err() {
            return false;
        }
        let skips = vidcut_edit::ops::removed_time(parts);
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
        let sheet_id = &q.open_sheet();
        let Ok((mut plan, _)) = render::flatten_lanes(q, sheet_id, 0, q.end(sheet_id)) else {
            return false;
        };
        let missing = timeline::hear(&mut plan, q, &self.duck_kept);
        let mut plan = self.preview_plan(plan);
        if a.skips.is_none() {
            plan.video = vec![render::VideoPiece::black(plan.frames)];
        }
        let heard = self.player.audition(plan, a.at, a.speed, a.skips).is_some();
        self.measure_ducking(missing);
        heard
    }

    pub(super) fn make_masks(&mut self, p: &mut Project, sheet_id: &SheetId) {
        if !vidcut_edit::editor::masked(p, sheet_id) {
            return;
        }
        vidcut_edit::editor::masks_refreshed(p, sheet_id);
        if self.masks_making {
            return;
        }
        let (clicks, tracks) = vidcut_edit::editor::mask_remakes(p, sheet_id, false);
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
        let project = p.clone();
        let _ = vidcut_system::threads::spawn("vidcut-masks", Work::Job, move || {
            let env = AvEnv::new();
            let mut failed = Vec::new();
            let mut error = None;
            for need in &clicks {
                if let Err(e) = crate::env::mask_made(&project, &env, need) {
                    error.get_or_insert(e.message);
                    failed.extend(need.subjects.iter().map(|(v, _)| v.clone()));
                }
            }
            for need in &tracks {
                if let Err(e) = crate::env::mask_tracked(&project, &env, need) {
                    error.get_or_insert(e.message);
                    failed.extend(need.names.iter().map(|(_, _, v)| v.clone()));
                }
            }
            let _ = tx.send(Msg::MasksMade { failed, error });
        });
    }

    pub(super) fn measure_ducking(&mut self, missing: Vec<Unmeasured>) {
        let Some(open) = &self.project else { return };
        let p = open.project();
        let missing: Vec<Unmeasured> = missing
            .into_iter()
            .filter(|m| !self.duck_measuring.contains(m) && !self.duck_failed.contains(m))
            .filter(|m| !self.missing.contains(&m.media))
            .collect();
        let wanted: Vec<_> = missing
            .iter()
            .filter_map(|u| Some((u.clone(), p.media(u.media)?.clone())))
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.duck_measuring.extend(missing.iter().cloned());
        let tx = self.tx.clone();
        let _ = vidcut_system::threads::spawn("vidcut-measure", Work::Job, move || {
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
        let plan = shown(plan, self.show_upscale);
        match &self.project {
            Some(open) => timeline::proxied(plan, open.project(), &self.proxy_dir),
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
        let p = self.project.as_ref().ok_or_else(no_project)?.project();
        let playhead = Some(self.player.position(TIMELINE));
        let deleted = match (what, clips) {
            (CacheDelete::All, None) => self.render.delete_all(dry_run),
            (CacheDelete::Unused, None) => self.render.delete_unused(p, sheet_id, dry_run),
            (CacheDelete::Clips, Some(refs)) => {
                let mut ranges = Vec::new();
                for r in refs.to_vec() {
                    let id = vidcut_edit::editor::resolve_clip(p, sheet_id, &r, playhead)?;
                    if let Some(c) = p.clip(sheet_id, id) {
                        ranges.push((c.start, c.end(), Some(p.files_played([c.clip]))));
                    }
                }
                self.render.delete_frames(p, sheet_id, &ranges, dry_run)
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
        let open = self.project.is_some().then(|| self.render.folder());
        let render = &mut self.render;
        let cleared = crate::render_caches::clear(projects, dry_run, |dir| {
            (open.as_deref() == Some(dir)).then(|| render.delete_all(false))
        })?;
        if open.is_some() && !dry_run {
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
        self.heard = None;
        self.schedule_preview();
    }

    pub(super) fn recount_render_cache(&mut self) {
        if let Some(heard) = &self.heard {
            self.render.recount(&heard.project);
        }
        self.schedule_preview();
    }

    pub(super) fn schedule_preview(&mut self) {
        self.timeline_due = true;
    }

    fn heard(&mut self) -> Option<Arc<timeline::Heard>> {
        if let Some(heard) = &self.heard {
            return Some(heard.clone());
        }
        let mut p = self.project.as_ref()?.project().clone();
        let sheet_id = &p.open_sheet();
        self.make_masks(&mut p, sheet_id);
        vidcut_edit::editor::masks_made_only(&mut p);
        self.dirty |= self.render.plan(&p, sheet_id, self.show_upscale);
        let roll = match self.playback_post_roll {
            true => (self.post_roll_secs * p.fps().as_f64()).round() as i64,
            false => 0,
        };
        let (ducks, tx) = (self.duck_kept.clone(), self.tx.clone());
        let heard = Arc::new(timeline::Heard::of(sheet_id, p, roll.max(0) + 1, ducks, tx));
        self.heard = Some(heard.clone());
        Some(heard)
    }

    pub(super) fn refresh_timeline(&mut self, at: Option<i64>) -> Option<u64> {
        self.timeline_due = false;
        let mut heard = self.heard()?;
        let mut p = heard.project.clone();
        let sheet = heard.sheet;
        let sheet_id = &sheet;
        for (id, picture) in &self.free_pictures {
            if let Some((t, c)) = p.find_clip(sheet_id, *id) {
                p.tracks_mut(sheet_id).clip_mut(t, c).picture = picture.clone().stored();
            }
        }
        if let Some((id, title)) = &self.title_preview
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
        }) = &self.free_title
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
                let (ducks, tx) = (self.duck_kept.clone(), self.tx.clone());
                let longer = timeline::Heard::of(sheet_id, p.clone(), heard.tail, ducks, tx);
                heard = Arc::new(longer);
            }
        }
        if !self.free_pictures.is_empty() {
            vidcut_edit::editor::masks_made_only(&mut p);
        }
        let end = heard.end;
        if end == 0 {
            self.player.unload(TIMELINE);
            return None;
        }
        let mut head = render::framed(&p, (0, end + heard.tail));
        head.colors = (self.project_snap.as_ref())
            .map_or_else(|| render::timeline_colors(&p, sheet_id), |s| s.colors);
        let shown = timeline::Shown {
            end,
            scrolled,
            upscale: self.show_upscale,
            cache: self.render.kept(&p),
            proxies: self.proxy_dir.clone(),
            heard,
            head: head.clone(),
            project: p,
        };
        self.player.load(TIMELINE, head, Some(Arc::new(shown)), at)
    }
}
