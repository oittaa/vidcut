use crate::env::AvEnv;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use vidcut_commands::{Response, ViewerMode};
use vidcut_core::editor::Env;
use vidcut_plan::render;
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render::ducking::Unmeasured;
use vidcut_project::disk_cache::Kind;
use vidcut_project::model::TimelineSpace;
use vidcut_project::sources::Sources;
use vidcut_project::threads::Work;
use vidcut_project::{Error, Project, Result, dirs, disk_cache, fingerprint};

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

    pub(super) fn open_project(&mut self, path: &Path, create: Option<project::New>) -> Result<()> {
        let target = vidcut_project::dirs::canonical(path).unwrap_or_else(|_| path.to_path_buf());
        let replacing_same = self
            .project
            .as_ref()
            .is_some_and(|old| old.store.path() == target);
        let open = if replacing_same {
            if let Some(old) = self.project.as_mut() {
                old.close();
            }
            match OpenProject::open(path, create, self.tx.clone()) {
                Ok(open) => open,
                Err(err) => {
                    if let Some(old) = self.project.as_mut() {
                        let _ = old.reopen_writer(self.tx.clone());
                    }
                    return Err(err);
                }
            }
        } else {
            let open = OpenProject::open(path, create, self.tx.clone())?;
            if let Some(old) = self.project.as_mut() {
                old.close();
            }
            open
        };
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
        self.color_gen += 1;
        self.uncolored = None;
        self.sound_gen += 1;
        self.sound_ready = None;
        self.sound_source = None;
        self.sound_next = None;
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
        let canonical = vidcut_project::dirs::canonical(path).unwrap_or(path.to_path_buf());
        let held = vidcut_project::temp::lock(&file);
        let mut recent: Vec<PathBuf> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        recent.retain(|p| p != &canonical);
        recent.insert(0, canonical);
        recent.truncate(10);
        if held.is_ok() {
            let _ = vidcut_project::temp::write(&file, json!(recent).to_string().as_bytes());
        }
        crate::render_caches::remember(path);
    }

    pub(super) fn project_changed(&mut self, response: Option<&Response>) {
        let Some(open) = self.project.as_mut() else {
            self.project_snap = None;
            self.missing_watch.watch(Vec::new(), Vec::new());
            self.playheads.clear();
            self.open_timeline = None;
            return;
        };
        let (steps_res, drain) = open.steps_drained();
        if let Some(w) = drain.warning {
            self.notice(w, true);
        }
        if drain.external_reloaded {
            self.refresh_registers();
        }
        let Some(open) = &self.project else {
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
        let prev_snap = self.project_snap.as_ref();
        let prev_project = prev_snap.map(|s| s.project.clone());
        let media_unchanged = prev_project
            .as_deref()
            .is_some_and(|prev| prev.media.same(&p.media));
        let settings_unchanged = prev_project
            .as_deref()
            .is_some_and(|prev| prev.settings == p.settings);
        let fonts: Arc<[_]> = match prev_snap.filter(|_| media_unchanged) {
            Some(s) => s.fonts.clone(),
            None => p.fonts().into(),
        };
        let fonts_changed = prev_snap.is_none_or(|s| s.fonts != fonts);
        let proxy_dir_changed = *self.proxy_dir != *folder;
        self.proxy_dir = Arc::from(folder.clone());
        if !media_unchanged || proxy_dir_changed {
            self.missing_watch.watch(
                p.pool_media()
                    .map(|m| (m.id.clone(), m.path.clone()))
                    .collect(),
                p.pool_media()
                    .filter_map(|m| Some((m.id.clone(), m.proxy.as_ref()?.path_in(&folder))))
                    .collect(),
            );
        }
        let mut fresh = p.clone();
        vidcut_core::editor::masks_refreshed(&mut fresh);
        let project = Arc::new(fresh);
        let path = open.store.path().to_path_buf();
        if let Some(msg) = pg_err {
            self.notice(msg, true);
        }
        let history = match steps_res {
            Ok(steps) => steps,
            Err(e) => {
                self.notice(e.message, true);
                self.project_snap
                    .as_ref()
                    .map(|s| s.history.clone())
                    .unwrap_or_default()
            }
        };
        let was = self.project_snap.as_ref().filter(|s| s.path == path);
        let prev_colors = was.map(|s| s.colors);
        let colors = self.colors_of(&project, prev_colors);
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
        let same_sheet = prev_project
            .as_deref()
            .is_some_and(|prev| prev.sheet_key() == p.sheet_key());
        let clips_unchanged = same_sheet
            && prev_project.as_deref().is_some_and(|prev| {
                !p.tracks.changed_columns(&prev.tracks).intersects(
                    vidcut_project::model::ColMask::SLOTS | vidcut_project::model::ColMask::CORE,
                )
            });
        let cues_unchanged = same_sheet
            && prev_project.as_deref().is_some_and(|prev| {
                vidcut_project::shared::SharedVec::ptr_eq(&prev.subtitles, &p.subtitles)
            });
        if !media_unchanged {
            let media: HashSet<String> = p.pool_media().map(|m| m.id.clone()).collect();
            self.selection.media.retain(|m| media.contains(m));
            if self
                .source_media
                .as_ref()
                .is_some_and(|m| !media.contains(m))
            {
                self.source_media = None;
            }
        }
        if !self.selection.clips.is_empty() && !clips_unchanged {
            self.selection.clips.retain(|c| p.clip(c).is_some());
        }
        if !self.selection.thumbnails.is_empty() && !clips_unchanged {
            self.selection.thumbnails.retain(|c| p.clip(c).is_some());
        }
        self.selection.stills.retain(|s| p.still(s).is_some());
        if !self.selection.cues.is_empty() && !cues_unchanged {
            self.selection.cues.retain(|c| p.cue(c).is_some());
        }
        if !clips_unchanged || !cues_unchanged {
            self.selection.keep_order();
        }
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
        if !media_unchanged || !settings_unchanged || proxy_dir_changed {
            self.check_media();
        }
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

    fn colors_of(&mut self, p: &Arc<Project>, was: Option<TimelineSpace>) -> TimelineSpace {
        self.uncolored = None;
        self.color_gen += 1;
        if let Some(colors) = render::unpictured_colors(p) {
            return colors;
        }
        let Some(was) = was else {
            return render::timeline_colors(p);
        };
        self.uncolored = Some((self.color_gen, p.clone()));
        self.color_next();
        was
    }

    fn color_next(&mut self) {
        if self.coloring {
            return;
        }
        let Some((serial, p)) = self.uncolored.take() else {
            return;
        };
        let tx = self.tx.clone();
        let job = move || {
            let _ = tx.send(Msg::Colors {
                serial,
                colors: render::timeline_colors(&p),
            });
        };
        self.coloring = vidcut_project::threads::spawn("vidcut-colors", Work::Job, job).is_ok();
    }

    pub(super) fn colored(&mut self, serial: u64, colors: TimelineSpace) {
        self.coloring = false;
        if self.uncolored.is_some() {
            return self.color_next();
        }
        if serial != self.color_gen {
            return;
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

    pub(super) fn forget_removed(&mut self, media: &[vidcut_project::model::Media]) {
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
            let look = vidcut_project::fingerprint::picture_look(&m, lut.as_deref());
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
                let origin = fingerprint::media_origin(&m);
                let cache = Kind::Waveforms.file(&origin, &format!("peaks-{channels}ch"));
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
                    .filter(|t| {
                        t.kind == vidcut_project::model::TrackKind::Video && t.video_enabled
                    })
                    .find_map(|t| {
                        t.clip_at(at)
                            .map(|i| (t.clips.at(i).end() - t.clips.at(i).start).max(0))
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
                    .map(|k| vidcut_project::nesting::length(p, k)))
                .or(self
                    .source_loaded_timeline
                    .as_deref()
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
        let (Some(parts), Some(open)) = (&self.skipping, &self.project) else {
            return false;
        };
        let p = open.project();
        let mut q = p.clone();
        if vidcut_edit::ops::remove_parts(&mut q, parts).is_err() {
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
        let Ok((mut plan, _)) = render::flatten_lanes(q, 0, q.end()) else {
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
        let _ = vidcut_project::threads::spawn("vidcut-masks", Work::Job, move || {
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
            .filter_map(|u| Some((u.clone(), p.media(&u.media)?.clone())))
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.duck_measuring.extend(missing.iter().cloned());
        let tx = self.tx.clone();
        let _ = vidcut_project::threads::spawn("vidcut-measure", Work::Job, move || {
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
        use vidcut_commands::CacheDelete;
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
                        let media = p.files_played([c]).into_iter().map(String::from);
                        ranges.push((c.start, c.end(), Some(media.collect())));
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

    fn tail_frames(&self, p: &Project) -> i64 {
        match self.playback_post_roll {
            true => (self.post_roll_secs * p.fps().as_f64()).round() as i64,
            false => 0,
        }
        .max(0)
            + 1
    }

    pub(super) fn invalidate_sound(&mut self) {
        self.sound_source = None;
    }

    pub(super) fn schedule_sound_from_open(&mut self) {
        if let Some(p) = self.project_snap.as_ref().map(|s| s.project.clone()) {
            let tail = self.tail_frames(&p);
            self.schedule_sound(&p, tail);
        }
    }

    fn schedule_sound(&mut self, p: &Arc<Project>, tail: i64) {
        let end = p.end();
        if end == 0 {
            self.sound_gen += 1;
            self.sound_ready = None;
            self.sound_source = Some((p.clone(), tail));
            self.sound_next = None;
            return;
        }
        let unchanged = self
            .sound_source
            .as_ref()
            .is_some_and(|(prev, t)| *t == tail && timeline::audio_unchanged(prev, p));
        if unchanged
            && (self.sound_ready.is_some()
                || self.sound_planning.is_some()
                || self.sound_next.is_some())
        {
            self.sound_source = Some((p.clone(), tail));
            return;
        }
        self.sound_gen += 1;
        self.sound_source = Some((p.clone(), tail));
        self.sound_next = Some((self.sound_gen, p.clone(), tail));
        self.plan_next_sound();
    }

    fn plan_next_sound(&mut self) {
        if self.sound_planning.is_some() {
            return;
        }
        let Some((serial, p, tail)) = self.sound_next.take() else {
            return;
        };
        let end = p.end();
        if end == 0 {
            return;
        }
        let (tx, ducks) = (self.tx.clone(), self.duck_kept.clone());
        let job = move || {
            let (sound, missing, error) = timeline::build_sound(&p, end, tail, &ducks);
            let _ = tx.send(Msg::SoundPlanned {
                serial,
                sound,
                missing,
                error,
            });
        };
        if vidcut_project::threads::spawn("vidcut-sound-plan", Work::Job, job).is_ok() {
            self.sound_planning = Some(serial);
        }
    }

    pub(super) fn sound_planned(
        &mut self,
        serial: u64,
        sound: Arc<render::Sound>,
        missing: Vec<Unmeasured>,
        error: Option<String>,
    ) {
        self.sound_planning = None;
        self.plan_next_sound();
        if serial != self.sound_gen {
            return;
        }
        if let Some(e) = error {
            self.notice(format!("timeline preview: {e}"), true);
        }
        if !missing.is_empty() {
            self.measure_ducking(missing);
        }
        self.sound_ready = Some(sound);
        self.schedule_preview();
    }

    fn sound_for(&self, p: &Project, end: i64, tail: i64) -> Arc<render::Sound> {
        let format = (p.fps(), p.settings.sample_rate, p.settings.channels);
        let ready = self
            .sound_ready
            .as_ref()
            .filter(|s| (s.plan.fps, s.plan.sample_rate, s.plan.channels) == format);
        match ready {
            Some(sound) if sound.plan.frames == end + tail => sound.clone(),
            Some(sound) if sound.plan.frames < end + tail => {
                let mut plan = (*sound.plan).clone();
                timeline::lengthen(&mut plan, end + tail - sound.plan.frames);
                Arc::new(render::Sound {
                    plan: plan.into(),
                    lanes: sound.lanes.clone(),
                })
            }
            Some(sound) if end + tail > 0 => {
                let mut plan = (*sound.plan).clone();
                timeline::shorten(&mut plan, sound.plan.frames - (end + tail));
                Arc::new(render::Sound {
                    plan: plan.into(),
                    lanes: sound.lanes.clone(),
                })
            }
            _ => timeline::empty_sound(p, end, tail),
        }
    }

    pub(super) fn schedule_timeline(&mut self) {
        self.schedule_sound_from_open();
        if let Some(p) = self.project_snap.as_ref().map(|s| s.project.clone()) {
            self.dirty |= self.render.plan(&p, self.show_upscale);
        }
        self.schedule_preview();
    }

    pub(super) fn recount_render_cache(&mut self) {
        if let Some(p) = self.project_snap.as_ref().map(|s| s.project.clone()) {
            self.render.recount(&p);
        }
        self.schedule_preview();
    }

    pub(super) fn schedule_preview(&mut self) {
        self.timeline_due = true;
    }

    pub(super) fn refresh_timeline(&mut self, at: Option<i64>) -> Option<u64> {
        self.timeline_due = false;
        let snap = self.project_snap.as_ref()?.project.clone();
        let has_masks = vidcut_core::editor::masked(&snap);
        let has_preview = !self.free_pictures.is_empty()
            || self.title_preview.is_some()
            || self.free_title.is_some();
        let mut scrolled = None;
        let project = if !has_masks && !has_preview {
            snap.clone()
        } else {
            let mut p = (*snap).clone();
            if has_masks {
                self.make_masks(&mut p);
            }
            for (id, picture) in &self.free_pictures {
                if let Some((t, c)) = p.find_clip(id) {
                    p.tracks.clip_mut(t, c).picture = picture.clone().stored();
                }
            }
            if let Some((id, title)) = &self.title_preview
                && let Some((t, c)) = p.find_clip(id)
                && p.tracks.at(t).clips.at(c).title.is_some()
            {
                p.tracks.clip_mut(t, c).title = Some(title.clone());
            }
            if let Some(FreeTitle {
                title,
                at,
                fraction,
                gap,
            }) = &self.free_title
            {
                let len = lookup::titles::default_length(&p);
                let added =
                    vidcut_edit::ops::titles::add(&mut p, None, *at, len, title, None, *gap);
                if let Ok((id, _)) = added
                    && let Some(c) = p.clip(&id)
                    && let Some(shown) = c.title.as_ref().filter(|t| t.moves())
                {
                    scrolled = Some(timeline::Scrolled {
                        title: shown.clone(),
                        span: (c.start, c.end()),
                        off: (fraction * len as f64).round() as i64 - (at - c.start),
                    });
                }
            }
            if has_masks || !self.free_pictures.is_empty() {
                vidcut_core::editor::masks_made_only(&mut p);
            }
            Arc::new(p)
        };
        let end = project.end();
        if end == 0 {
            self.player.unload(TIMELINE);
            return None;
        }
        let tail = self.tail_frames(&project);
        let sound = self.sound_for(&project, end, tail);
        let mut head = render::framed(&project, (0, end + tail));
        head.colors = (self.project_snap.as_ref())
            .map_or_else(|| render::timeline_colors(&project), |s| s.colors);
        let shown = timeline::Shown {
            project,
            head: head.clone(),
            end,
            scrolled,
            upscale: self.show_upscale,
            cache: self.render.kept(&snap),
            proxies: self.proxy_dir.clone(),
            sound,
        };
        self.player.load(TIMELINE, head, Some(Arc::new(shown)), at)
    }
}
