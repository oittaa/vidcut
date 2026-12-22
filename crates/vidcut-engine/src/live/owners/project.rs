use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use vidcut_base::Result;
use vidcut_bridge::{HistoryPreview, PreviewAt, ProjectSnap, RegistersSnapshot};
use vidcut_commands::history::WriteSlice;
use vidcut_commands::project_diff::ProjectDiff;
use vidcut_commands::steps::Steps;
use vidcut_commands::{
    Client, ClipAttribute, ClipRef, Envelope, OneOrMany, PasteKeyTiming, RegisterScope, Response,
};
use vidcut_edit::Editor;
use vidcut_project::Project;
use vidcut_project::model::{ClipId, PowerGrades, Settings, SheetId, TimelineSpace};
use vidcut_project::time::Rational;
use vidcut_storage::Store;
use vidcut_storage::live_file::{LiveFile, Saved, Saving, Written};

use crate::env::AvEnv;
use crate::live::{HistoryPreviewWork, Msg};

type PgStamp = u64;

struct HeadlessProject {
    path: Option<PathBuf>,
    loaded: Option<(PathBuf, Editor)>,
    last_rev: Option<u64>,
}

struct OpenProject {
    store: Arc<Store>,
    editor: Editor,
    file: LiveFile,
}

pub(in crate::live) struct Opening(OpenProject);

pub(crate) struct New {
    pub settings: Settings,
    pub replace: bool,
}

pub(in crate::live) enum ProjectChange {
    Opened,
    Edited(Box<ProjectDiff>),
    ProxyDirChanged,
}

pub(in crate::live) struct ProjectSnapshot {
    pub(in crate::live) project: Option<ProjectSnap>,
    pub(in crate::live) powergrades: Arc<PowerGrades>,
    pub(in crate::live) powergrades_dir: Arc<Path>,
    pub(in crate::live) history_preview: Option<Arc<HistoryPreview>>,
    pub(in crate::live) registers: Arc<RegistersSnapshot>,
}

pub(in crate::live) struct ProjectRefresh {
    pub(in crate::live) path: PathBuf,
    pub(in crate::live) project: Arc<Project>,
    pub(in crate::live) had_snap: bool,
    pub(in crate::live) fonts_changed: bool,
    pub(in crate::live) colors: TimelineSpace,
    pub(in crate::live) prev_colors: Option<TimelineSpace>,
    pub(in crate::live) before_fps: Option<Rational>,
    pub(in crate::live) same_media: bool,
    pub(in crate::live) same_settings: bool,
    pub(in crate::live) errors: Vec<String>,
}

pub(in crate::live) struct HeadlessCommit<'a> {
    pub(in crate::live) output: Box<vidcut_edit::editor::EditOutput>,
    pub(in crate::live) envelope: &'a Envelope,
    pub(in crate::live) now_ms: u64,
    pub(in crate::live) settings: &'a vidcut_edit::EditSettings,
    pub(in crate::live) known: &'a mut vidcut_edit::editor::KnownValues,
    pub(in crate::live) env: &'a AvEnv,
    pub(in crate::live) file_effects: &'a vidcut_edit::editor::EditEffects,
    pub(in crate::live) dry_run: bool,
}

pub(in crate::live) struct RegisterSaveArgs {
    pub(in crate::live) sheet_id: SheetId,
    pub(in crate::live) slot: u8,
    pub(in crate::live) scope: RegisterScope,
    pub(in crate::live) clip_id: ClipId,
    pub(in crate::live) name: Option<String>,
    pub(in crate::live) attributes: Option<Vec<ClipAttribute>>,
    pub(in crate::live) keyframes: PasteKeyTiming,
    pub(in crate::live) ripple: bool,
    pub(in crate::live) dry_run: bool,
}

pub(in crate::live) struct RegisterPasteArgs<'a> {
    pub(in crate::live) meta: (Option<u64>, bool, Option<Client>),
    pub(in crate::live) slot: u8,
    pub(in crate::live) scope: RegisterScope,
    pub(in crate::live) clips: OneOrMany<ClipRef>,
    pub(in crate::live) attributes: Option<&'a [ClipAttribute]>,
    pub(in crate::live) keyframes: Option<PasteKeyTiming>,
    pub(in crate::live) ripple: Option<bool>,
}

pub(in crate::live) struct ProjectOwner {
    open: Option<OpenProject>,
    snap: Option<ProjectSnap>,
    open_epoch: u64,
    history_preview: Option<Arc<HistoryPreview>>,
    preview_wanted: Option<(PreviewAt, u64)>,
    preview_pending: Option<(PreviewAt, u64, Instant)>,
    preview_running: bool,
    past: Option<vidcut_edit::past::Past>,
    coloring: Option<Arc<Project>>,
    uncolored: Option<Arc<Project>>,
    powergrades: Arc<PowerGrades>,
    powergrades_dir: Arc<Path>,
    powergrades_stamp: Option<PgStamp>,
    registers: Arc<RegistersSnapshot>,
    headless: Option<HeadlessProject>,
    registers_dir: Option<Arc<Path>>,
}

impl ProjectOwner {
    pub(in crate::live) fn new(registers_dir: Option<Arc<Path>>) -> Self {
        let env = AvEnv::with_prefs(Arc::default(), Arc::default());
        let (powergrades, powergrades_stamp) = match env.load_powergrades_with_rev() {
            Ok((pg, rev)) => (pg, Some(rev)),
            Err(_) => (Default::default(), None),
        };
        let (proj_regs, glob_regs) =
            crate::registers::load_summaries(None, registers_dir.as_deref());
        Self {
            open: None,
            snap: None,
            open_epoch: 0,
            history_preview: None,
            preview_wanted: None,
            preview_pending: None,
            preview_running: false,
            past: Some(Default::default()),
            coloring: None,
            uncolored: None,
            powergrades: Arc::new(powergrades),
            powergrades_dir: Arc::from(env.powergrades_dir()),
            powergrades_stamp,
            registers: Arc::new(RegistersSnapshot {
                project: proj_regs,
                global: glob_regs,
            }),
            headless: None,
            registers_dir,
        }
    }

    pub(in crate::live) fn headless(path: Option<PathBuf>) -> Self {
        Self {
            open: None,
            snap: None,
            open_epoch: 0,
            history_preview: None,
            preview_wanted: None,
            preview_pending: None,
            preview_running: false,
            past: Some(Default::default()),
            coloring: None,
            uncolored: None,
            powergrades: Arc::default(),
            powergrades_dir: Arc::from(Path::new("")),
            powergrades_stamp: None,
            registers: Arc::new(RegistersSnapshot {
                project: Vec::new(),
                global: Vec::new(),
            }),
            headless: Some(HeadlessProject {
                path,
                loaded: None,
                last_rev: None,
            }),
            registers_dir: None,
        }
    }

    pub(in crate::live) fn no_project_error(&self) -> vidcut_base::Error {
        if self.headless.is_some() {
            vidcut_base::Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT")
        } else {
            vidcut_base::Error::usage(
                "no project is open in this vidcut GUI (project.open opens one)",
            )
        }
    }

    pub(in crate::live) fn load_headless(&mut self, envelope: &Envelope) -> Result<u64> {
        let Some(h) = self.headless.as_mut() else {
            return Ok(self.open.as_ref().map_or(0, |o| o.project().rev));
        };
        if let Some((_, editor)) = &h.loaded {
            return Ok(editor.project().rev);
        }
        let path = h.path.as_deref().ok_or_else(|| {
            vidcut_base::Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT")
        })?;
        let store = Store::open(path)?;
        let editor = crate::project_file::load_project_editor(&store)?;
        let rev = editor.project().rev;
        envelope.check_rev(rev)?;
        let canonical = store.path().to_path_buf();
        drop(store);
        h.loaded = Some((canonical, editor));
        h.last_rev = Some(rev);
        self.open_epoch = self.open_epoch.wrapping_add(1);
        Ok(rev)
    }

    pub(in crate::live) fn reload_headless(&mut self) -> Result<()> {
        let Some(h) = self.headless.as_mut() else {
            return Ok(());
        };
        let path = h.path.as_deref().ok_or_else(|| {
            vidcut_base::Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT")
        })?;
        h.loaded = None;
        let store = Store::open(path)?;
        let editor = crate::project_file::load_project_editor(&store)?;
        let rev = editor.project().rev;
        let canonical = store.path().to_path_buf();
        drop(store);
        h.loaded = Some((canonical, editor));
        h.last_rev = Some(rev);
        self.open_epoch = self.open_epoch.wrapping_add(1);
        Ok(())
    }

    pub(in crate::live) fn prepare_open(
        path: &Path,
        create: Option<New>,
        inbox: Sender<Msg>,
    ) -> Result<Opening> {
        OpenProject::open(path, create, inbox).map(Opening)
    }

    pub(in crate::live) fn install(&mut self, opening: Opening) -> PathBuf {
        let path = opening.0.store.path().to_path_buf();
        self.open = Some(opening.0);
        self.open_epoch = self.open_epoch.wrapping_add(1);
        path
    }

    pub(in crate::live) fn close(&mut self) -> Vec<Saved> {
        self.preview_pending = None;
        let saved = self.open.take().map(|mut open| open.close());
        self.open_epoch = self.open_epoch.wrapping_add(1);
        saved.unwrap_or_default()
    }

    pub(in crate::live) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(in crate::live) fn project(&self) -> Option<&Project> {
        self.open.as_ref().map(OpenProject::project).or_else(|| {
            self.headless
                .as_ref()
                .and_then(|h| h.loaded.as_ref())
                .map(|(_, e)| e.project())
        })
    }

    pub(in crate::live) fn snap(&self) -> Option<&ProjectSnap> {
        self.snap.as_ref()
    }

    pub(in crate::live) fn open_path(&self) -> Option<PathBuf> {
        self.open_path_ref().map(Path::to_path_buf)
    }

    pub(in crate::live) fn open_path_ref(&self) -> Option<&Path> {
        self.open.as_ref().map(|p| p.store.path()).or_else(|| {
            self.headless.as_ref().and_then(|h| {
                h.loaded
                    .as_ref()
                    .map(|(p, _)| p.as_path())
                    .or(h.path.as_deref())
            })
        })
    }

    pub(in crate::live) fn open_tag(&self) -> Option<(PathBuf, u64)> {
        self.open_path().map(|p| (p, self.open_epoch))
    }

    pub(in crate::live) fn open_sheet(&self) -> SheetId {
        self.project().map_or(SheetId::Draft, Project::open_sheet)
    }

    pub(in crate::live) fn rev(&self) -> Option<u64> {
        self.open.as_ref().map(|p| p.project().rev).or_else(|| {
            self.headless.as_ref().and_then(|h| {
                h.loaded
                    .as_ref()
                    .map(|(_, e)| e.project().rev)
                    .or(h.last_rev)
            })
        })
    }

    pub(in crate::live) fn saved(&mut self) -> Vec<Saved> {
        self.open
            .as_mut()
            .map(OpenProject::saved)
            .unwrap_or_default()
    }

    pub(in crate::live) fn compact_store(&self) -> Option<Arc<Store>> {
        self.open.as_ref().map(|o| Arc::clone(&o.store))
    }

    pub(in crate::live) fn untold_save(&self) -> Option<u64> {
        self.open.as_ref().and_then(OpenProject::untold_save)
    }

    pub(in crate::live) fn apply(
        &mut self,
        envelope: Envelope,
        settings: &vidcut_edit::EditSettings,
        env: &AvEnv,
        playhead: Option<i64>,
    ) -> (Result<Response>, Option<Box<ProjectDiff>>) {
        if let Some(h) = &mut self.headless {
            let Some(path) = h.path.as_deref() else {
                return (
                    Err(vidcut_base::Error::usage(
                        "no project: pass -p FILE or set VIDCUT_PROJECT",
                    )),
                    None,
                );
            };
            let result = (|| {
                let store = Store::open(path)?;
                let rev = store.rev()?;
                h.last_rev = Some(rev);
                envelope.check_rev(rev)?;
                let res = crate::project_file::transact(&store, |editor| {
                    crate::env::apply_sync(editor, envelope, settings, env, None)
                });
                drop(store);
                res.map(|mut r| {
                    r.rev = r.rev.max(rev);
                    h.last_rev = Some(r.rev);
                    r
                })
            })();
            return (result, None);
        }
        let Some(open) = self.open.as_mut() else {
            return (Err(vidcut_base::Error::invalid("no project is open")), None);
        };
        open.apply(envelope, settings, env, playhead)
    }

    pub(in crate::live) fn calculate(
        &mut self,
        envelope: Envelope,
        now_ms: u64,
        settings: &vidcut_edit::EditSettings,
        known: &vidcut_edit::editor::KnownValues,
        playhead: Option<i64>,
    ) -> Result<vidcut_edit::editor::EditOutcome> {
        if let Some(h) = &mut self.headless {
            let Some((_, editor)) = h.loaded.as_mut() else {
                return Err(vidcut_base::Error::usage(
                    "no project: pass -p FILE or set VIDCUT_PROJECT",
                ));
            };
            return editor.calculate(envelope, now_ms, settings, known, playhead);
        }
        let Some(open) = self.open.as_mut() else {
            return Err(vidcut_base::Error::invalid("no project is open"));
        };
        open.editor
            .calculate(envelope, now_ms, settings, known, playhead)
    }

    pub(in crate::live) fn commit_with(
        &mut self,
        output: vidcut_edit::editor::EditOutput,
        mutation: bool,
        after_pg: impl FnOnce(Option<&vidcut_project::model::PowerGradesDelta>) -> Result<()>,
    ) -> (Result<Response>, Option<Box<ProjectDiff>>) {
        let Some(open) = self.open.as_mut() else {
            return (Err(vidcut_base::Error::invalid("no project is open")), None);
        };
        open.commit_with(output, mutation, after_pg)
    }

    pub(in crate::live) fn commit_headless(
        &mut self,
        args: HeadlessCommit<'_>,
    ) -> Result<Response> {
        let Some(h) = self.headless.as_mut() else {
            return Err(vidcut_base::Error::internal("not in headless mode"));
        };
        let Some((canonical, editor)) = h.loaded.as_ref() else {
            return Err(vidcut_base::Error::usage(
                "no project: pass -p FILE or set VIDCUT_PROJECT",
            ));
        };
        let canonical = canonical.clone();
        let base_rev = editor.project().rev;
        let HeadlessCommit {
            output,
            envelope,
            now_ms,
            settings,
            known,
            env,
            file_effects,
            dry_run,
        } = args;
        let store = Store::open(&canonical)?;
        let res = crate::project_file::transact(&store, |fresh| {
            if fresh.project().rev == base_rev {
                let expected_pg = known.powergrades.as_ref().and_then(|r| r.as_ref().ok());
                return fresh.commit_with(*output, |pg| {
                    crate::env::commit_effects(env, pg, expected_pg, file_effects, dry_run)
                });
            }
            loop {
                match fresh.calculate(envelope.clone(), now_ms, settings, known, None)? {
                    vidcut_edit::editor::EditOutcome::Need(need) if !need.is_async() => {
                        crate::env::fetch_sync_need(need, env, known)?;
                    }
                    vidcut_edit::editor::EditOutcome::Need(need) => {
                        return Err(vidcut_base::Error::conflict(need.conflict_message()));
                    }
                    vidcut_edit::editor::EditOutcome::Done(mut again) => {
                        crate::env::verify_transcripts(&again.effects.used_transcripts)?;
                        let effects = std::mem::take(&mut again.effects);
                        again.effects.pg = effects.pg;
                        let again_effects = vidcut_edit::editor::EditEffects {
                            used_transcripts: Vec::new(),
                            pg: None,
                            file_writes: effects.file_writes,
                            render_stills: effects.render_stills,
                            import_stills: effects.import_stills,
                            copy_stills: effects.copy_stills,
                            export_stills: effects.export_stills,
                            write_sidecars: effects.write_sidecars,
                            remove_transcripts: effects.remove_transcripts,
                            mask_puts: effects.mask_puts,
                            remove_proxies: effects.remove_proxies,
                            save_voices: effects.save_voices,
                        };
                        if !again.commits() {
                            if !dry_run {
                                crate::env::apply_file_effects(env, &again_effects)?;
                            }
                            break Ok(again.response);
                        }
                        let expected_pg = known.powergrades.as_ref().and_then(|r| r.as_ref().ok());
                        break fresh.commit_with(*again, |pg| {
                            crate::env::commit_effects(
                                env,
                                pg,
                                expected_pg,
                                &again_effects,
                                dry_run,
                            )
                        });
                    }
                }
            }
        });
        drop(store);
        let resp = res?;
        h.last_rev = Some(resp.rev);
        Ok(resp)
    }

    pub(in crate::live) fn refresh(
        &mut self,
        change: &ProjectChange,
        sheet_id: &SheetId,
    ) -> Option<ProjectRefresh> {
        let Some(open) = self.open.as_mut() else {
            self.snap = None;
            return None;
        };
        let path = open.store.path().to_path_buf();
        let env = AvEnv::for_project(&path, Arc::default(), Arc::default());
        self.powergrades_dir = Arc::from(env.powergrades_dir());
        let stamp = vidcut_storage::app_db::AppDb::powergrades_rev();
        let mut errors = Vec::new();
        let stale = match stamp {
            Ok(rev) => self.powergrades_stamp != Some(rev),
            Err(_) => true,
        };
        if stale {
            match env.load_powergrades_with_rev() {
                Ok((pg, rev)) => {
                    self.powergrades = Arc::new(pg);
                    self.powergrades_stamp = Some(rev);
                }
                Err(e) => errors.push(e.message),
            }
        }
        let p = open.project();
        let shown = self.snap.as_ref().filter(|s| s.path == path);
        let had_snap = shown.is_some();
        let (same_media, same_settings) = match (change, shown) {
            (ProjectChange::ProxyDirChanged, Some(_)) => (true, true),
            (ProjectChange::Edited(diff), Some(_)) => (!diff.media.changed, !diff.settings_changed),
            _ => (false, false),
        };
        let fonts = match (shown, same_media) {
            (Some(s), true) => s.fonts.clone(),
            _ => crate::present_fonts(p).into(),
        };
        let fonts_changed = self.snap.as_ref().is_none_or(|s| s.fonts != fonts);
        let mut fresh = p.clone();
        vidcut_edit::editor::masks_refreshed(&mut fresh, sheet_id);
        let project = Arc::new(fresh);
        let history = match open.steps() {
            Ok(steps) => steps,
            Err(e) => {
                errors.push(e.message);
                self.snap
                    .as_ref()
                    .map(|s| s.history.clone())
                    .unwrap_or_default()
            }
        };
        let was = self.snap.as_ref().filter(|s| s.path == path);
        let prev_colors = was.map(|s| s.colors);
        let before_fps = was.map(|s| s.project.fps());
        let colors = self.colors_of(sheet_id, &project, prev_colors);
        self.history_preview = None;
        self.preview_wanted = None;
        self.preview_pending = None;
        self.snap = Some(ProjectSnap {
            path: path.clone(),
            colors,
            project: project.clone(),
            history,
            fonts,
        });
        Some(ProjectRefresh {
            path,
            project,
            had_snap,
            fonts_changed,
            colors,
            prev_colors,
            before_fps,
            same_media,
            same_settings,
            errors,
        })
    }

    pub(in crate::live) fn update_snap_fonts(&mut self) -> bool {
        if let (Some(open), Some(snap)) = (&self.open, &mut self.snap) {
            snap.fonts = crate::present_fonts(open.project()).into();
            true
        } else {
            false
        }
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
        if let Some(colors) = vidcut_plan::render::unpictured_colors(p) {
            return colors;
        }
        let Some(was) = was else {
            return vidcut_plan::render::timeline_colors(p, sheet_id);
        };
        self.uncolored = Some(p.clone());
        was
    }

    pub(in crate::live) fn take_color_work(&mut self) -> Option<Arc<Project>> {
        if self.coloring.is_some() {
            return None;
        }
        let p = self.uncolored.take()?;
        self.coloring = Some(p.clone());
        Some(p)
    }

    pub(in crate::live) fn colored(&mut self, of: &Arc<Project>, colors: TimelineSpace) -> bool {
        if !(self.coloring.as_ref()).is_some_and(|p| Arc::ptr_eq(p, of)) {
            return false;
        }
        self.coloring = None;
        if self.uncolored.is_some() {
            return false;
        }
        if let Some(snap) = &mut self.snap
            && vidcut_plan::render::unpictured_colors(&snap.project).is_none()
            && snap.colors != colors
        {
            snap.colors = colors;
            return true;
        }
        false
    }

    pub(in crate::live) fn is_coloring(&self) -> bool {
        self.coloring.is_some()
    }

    pub(in crate::live) fn color_failed(&mut self) {
        self.coloring = None;
    }

    pub(in crate::live) fn preview_failed(&mut self) {
        self.preview_running = false;
        if self.preview_pending.is_none() {
            self.preview_wanted = None;
        }
    }

    pub(in crate::live) fn preview_step(&mut self, at: Option<PreviewAt>, now: Instant) -> bool {
        let (Some(open), Some(at)) = (&mut self.open, at) else {
            self.preview_wanted = None;
            self.preview_pending = None;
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
            self.preview_pending = None;
            let past = self.past.get_or_insert_with(Default::default);
            let result = open.read(|editor| match at {
                PreviewAt::Step(step) => past.project_at(editor, step),
                PreviewAt::Version(id, k) => past.version_at(editor, id, k),
            });
            return self.previewed(at, rev, result, None);
        }
        let due = self
            .preview_pending
            .map_or(now + Duration::from_millis(30), |(_, _, d)| d);
        self.preview_pending = Some((at, rev, due));
        false
    }

    pub(in crate::live) fn take_due_preview(
        &mut self,
        now: Instant,
    ) -> (Option<Instant>, Option<HistoryPreviewWork>) {
        if self.preview_running {
            return (None, None);
        }
        let Some((at, rev, due)) = self.preview_pending else {
            return (None, None);
        };
        if now < due {
            return (Some(due), None);
        }
        self.preview_pending = None;
        let Some(open) = self.open.as_ref().filter(|o| o.project().rev == rev) else {
            return (None, None);
        };
        self.preview_running = true;
        let work = HistoryPreviewWork {
            store: (*open.store).clone(),
            saving: open.until_saved(),
            project: open.project().clone(),
            at,
            rev,
            past: self.past.take().unwrap_or_default(),
        };
        (None, Some(work))
    }

    pub(in crate::live) fn previewed(
        &mut self,
        at: PreviewAt,
        rev: u64,
        result: Result<Arc<Project>>,
        past: Option<vidcut_edit::past::Past>,
    ) -> bool {
        if let Some(p) = past {
            self.past = Some(p);
            self.preview_running = false;
        }
        let now = self.open.as_ref().map(|o| o.project().rev);
        if self.preview_wanted != Some((at, rev)) || now != Some(rev) {
            return false;
        }
        self.preview_wanted = None;
        self.history_preview = result
            .ok()
            .map(|project| Arc::new(HistoryPreview { at, rev, project }));
        true
    }

    pub(in crate::live) fn refresh_registers(&mut self) -> bool {
        let store = self.open.as_ref().map(OpenProject::store_between_saves);
        let (project, global) =
            crate::registers::load_summaries(store, self.registers_dir.as_deref());
        let next = RegistersSnapshot { project, global };
        if *self.registers != next {
            self.registers = Arc::new(next);
            return true;
        }
        false
    }

    pub(in crate::live) fn registers_list(
        &mut self,
        scope: Option<RegisterScope>,
        envelope: &Envelope,
    ) -> Result<vidcut_commands::RegistersListAnswer> {
        if let Some(h) = &mut self.headless {
            let store = match scope {
                Some(RegisterScope::Global) => None,
                Some(RegisterScope::Project) => {
                    let path = h.path.as_deref().ok_or_else(|| {
                        vidcut_base::Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT")
                    })?;
                    let store = Store::open(path)?;
                    let rev = store.rev()?;
                    h.last_rev = Some(rev);
                    envelope.check_rev(rev)?;
                    Some(store)
                }
                None => match h.path.as_deref() {
                    Some(path) => {
                        let store = Store::open(path)?;
                        let rev = store.rev()?;
                        h.last_rev = Some(rev);
                        envelope.check_rev(rev)?;
                        Some(store)
                    }
                    None => None,
                },
            };
            return crate::registers::list(store.as_ref(), scope, None);
        }
        let store = self.open.as_ref().map(OpenProject::store_between_saves);
        crate::registers::list(store, scope, self.registers_dir.as_deref())
    }

    pub(in crate::live) fn registers_clear(
        &mut self,
        slot: u8,
        scope: RegisterScope,
        envelope: &Envelope,
    ) -> Result<(vidcut_commands::RegistersClearAnswer, bool)> {
        if let Some(h) = &mut self.headless {
            let store = match scope {
                RegisterScope::Project => {
                    let path = h.path.as_deref().ok_or_else(|| {
                        vidcut_base::Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT")
                    })?;
                    let store = Store::open(path)?;
                    let rev = store.rev()?;
                    h.last_rev = Some(rev);
                    envelope.check_rev(rev)?;
                    Some(store)
                }
                RegisterScope::Global => None,
            };
            let (reply, _) =
                crate::registers::clear(store.as_ref(), None, slot, scope, envelope.dry_run)?;
            return Ok((reply, false));
        }
        let store = self.open.as_ref().map(OpenProject::store_between_saves);
        let (reply, updated) = crate::registers::clear(
            store,
            self.registers_dir.as_deref(),
            slot,
            scope,
            envelope.dry_run,
        )?;
        let changed = if let Some(list) = updated {
            let regs = Arc::make_mut(&mut self.registers);
            match scope {
                RegisterScope::Project => regs.project = list,
                RegisterScope::Global => regs.global = list,
            }
            true
        } else {
            false
        };
        Ok((reply, changed))
    }

    pub(in crate::live) fn registers_save(
        &mut self,
        args: RegisterSaveArgs,
    ) -> Result<(vidcut_commands::RegistersSaveAnswer, bool)> {
        if let Some(h) = &self.headless {
            let Some((canonical, editor)) = &h.loaded else {
                return Err(vidcut_base::Error::usage(
                    "no project: pass -p FILE or set VIDCUT_PROJECT",
                ));
            };
            let store = Store::open(canonical)?;
            let (reply, _) = crate::registers::save(
                Some(&store),
                editor.project(),
                &args.sheet_id,
                None,
                args.slot,
                args.scope,
                args.clip_id,
                args.name,
                args.attributes,
                args.keyframes,
                args.ripple,
                args.dry_run,
            )?;
            return Ok((reply, false));
        }
        let Some(open) = &self.open else {
            return Err(vidcut_base::Error::invalid("no project is open"));
        };
        let (reply, updated) = crate::registers::save(
            Some(open.store_between_saves()),
            open.project(),
            &args.sheet_id,
            self.registers_dir.as_deref(),
            args.slot,
            args.scope,
            args.clip_id,
            args.name,
            args.attributes,
            args.keyframes,
            args.ripple,
            args.dry_run,
        )?;
        let changed = if let Some(list) = updated {
            let regs = Arc::make_mut(&mut self.registers);
            match args.scope {
                RegisterScope::Project => regs.project = list,
                RegisterScope::Global => regs.global = list,
            }
            true
        } else {
            false
        };
        Ok((reply, changed))
    }

    pub(in crate::live) fn registers_paste_envelope(
        &mut self,
        args: RegisterPasteArgs<'_>,
        envelope: &Envelope,
    ) -> Result<(Envelope, vidcut_commands::RegistersPasteAnswer)> {
        if let Some(h) = &mut self.headless {
            let path = h.path.as_deref().ok_or_else(|| {
                vidcut_base::Error::usage("no project: pass -p FILE or set VIDCUT_PROJECT")
            })?;
            let store = Store::open(path)?;
            let rev = store.rev()?;
            h.last_rev = Some(rev);
            envelope.check_rev(rev)?;
            return crate::registers::paste_envelope(
                Some(&store),
                None,
                args.meta,
                args.slot,
                args.scope,
                args.clips,
                args.attributes,
                args.keyframes,
                args.ripple,
            );
        }
        let store = self.open.as_ref().map(OpenProject::store_between_saves);
        crate::registers::paste_envelope(
            store,
            self.registers_dir.as_deref(),
            args.meta,
            args.slot,
            args.scope,
            args.clips,
            args.attributes,
            args.keyframes,
            args.ripple,
        )
    }

    pub(in crate::live) fn snapshot_part(&self) -> ProjectSnapshot {
        ProjectSnapshot {
            project: self.snap.clone(),
            powergrades: self.powergrades.clone(),
            powergrades_dir: self.powergrades_dir.clone(),
            history_preview: self.history_preview.clone(),
            registers: self.registers.clone(),
        }
    }
}

impl OpenProject {
    fn open(path: &Path, create: Option<New>, inbox: Sender<Msg>) -> Result<Self> {
        if let Some(new) = create {
            let project = Project::new(new.settings);
            if new.replace {
                Store::replace(path, &project)?;
            } else {
                Store::create(path, &project)?;
            }
        }
        let opened = vidcut_system::time::now_ms();
        let saved = inbox.clone();
        let (file, loaded) =
            LiveFile::open(path, vidcut_edit::validate::check_loaded, move || {
                let _ = saved.send(Msg::Saved);
            })?;
        let editor = crate::project_file::editor_from_loaded(loaded, Some(opened));
        let store = file.store().clone();
        Ok(Self {
            store,
            editor,
            file,
        })
    }

    fn apply_written(&mut self, written: Vec<Written>) {
        apply_written(&mut self.editor, written);
    }

    fn project(&self) -> &Project {
        self.editor.project()
    }

    fn steps(&mut self) -> Result<Arc<Steps>> {
        match self.editor.known_steps() {
            Some(steps) => Ok(steps),
            None => {
                let editor = &mut self.editor;
                self.file.read(|written| {
                    apply_written(editor, written);
                    editor.history_steps()
                })
            }
        }
    }

    fn apply(
        &mut self,
        envelope: Envelope,
        settings: &vidcut_edit::EditSettings,
        env: &AvEnv,
        playhead: Option<i64>,
    ) -> (Result<Response>, Option<Box<ProjectDiff>>) {
        let mutation = envelope.request.is_mutation();
        let history = envelope.request.reads_history();
        let apply =
            |editor: &mut Editor| crate::env::apply_sync(editor, envelope, settings, env, playhead);
        if !mutation {
            let result = match history {
                true => {
                    let editor = &mut self.editor;
                    self.file.read(|written| {
                        apply_written(editor, written);
                        apply(editor)
                    })
                }
                false => apply(&mut self.editor),
            };
            return (result, None);
        }
        let editor = &mut self.editor;
        let mut diff = None;
        match self.file.edit(|written| {
            apply_written(editor, written);
            let was = editor.unsaved();
            let result = apply(editor);
            let slices = match editor.unsaved() != was {
                true => editor.take_writes(),
                false => Vec::new(),
            };
            diff = take_diff(&slices);
            (result, slices)
        }) {
            Ok(edited) => (edited.result, diff),
            Err(e) => (Err(e), None),
        }
    }

    fn commit_with(
        &mut self,
        output: vidcut_edit::editor::EditOutput,
        mutation: bool,
        after_pg: impl FnOnce(Option<&vidcut_project::model::PowerGradesDelta>) -> Result<()>,
    ) -> (Result<Response>, Option<Box<ProjectDiff>>) {
        if !mutation || !output.commits() {
            return (Ok(output.response), None);
        }
        let editor = &mut self.editor;
        let mut diff = None;
        match self.file.edit(|written| {
            apply_written(editor, written);
            let was = editor.unsaved();
            let result = editor.commit_with(output, after_pg);
            let slices = match editor.unsaved() != was {
                true => editor.take_writes(),
                false => Vec::new(),
            };
            diff = take_diff(&slices);
            (result, slices)
        }) {
            Ok(edited) => (edited.result, diff),
            Err(e) => (Err(e), None),
        }
    }

    fn read<T>(&mut self, f: impl FnOnce(&mut Editor) -> T) -> T {
        let editor = &mut self.editor;
        self.file.read(|written| {
            apply_written(editor, written);
            f(editor)
        })
    }

    fn untold_save(&self) -> Option<u64> {
        self.file.untold()
    }

    fn store_between_saves(&self) -> &Store {
        self.file.store_between_saves()
    }

    fn save_failed(&self) -> bool {
        self.file.failed()
    }

    fn until_saved(&self) -> Saving {
        self.file.until_saved()
    }

    fn saved(&mut self) -> Vec<Saved> {
        let (written, saved) = self.file.saved();
        self.apply_written(written);
        saved
    }

    fn close(&mut self) -> Vec<Saved> {
        let (written, saved) = self.file.close();
        self.apply_written(written);
        self.editor.close_db();
        saved
    }
}

fn take_diff(slices: &[WriteSlice]) -> Option<Box<ProjectDiff>> {
    match slices {
        [] => None,
        [slice] => {
            assert!(slice.diff.is_some(), "WriteSlice missing diff");
            slice.diff.clone().map(Box::new)
        }
        other => panic!(
            "expected at most one WriteSlice per edit, got {}",
            other.len()
        ),
    }
}

fn apply_written(editor: &mut Editor, written: Vec<Written>) {
    for w in written {
        editor.saved(w.moves, &w.meta, w.added);
    }
}

pub(in crate::live) fn unsaved_warning(e: &vidcut_base::Error) -> String {
    format!(
        "the edit isn't saved ({}); the next edit tries again",
        e.message
    )
}

#[cfg(test)]
mod tests {
    use vidcut_base::Error;

    use super::*;

    #[test]
    fn a_failed_write_says_the_edit_is_made_but_not_saved() {
        assert_eq!(
            unsaved_warning(&Error::internal("disk full")),
            "the edit isn't saved (disk full); the next edit tries again"
        );
    }

    fn opened(dir: &Path) -> OpenProject {
        let (inbox, _) = std::sync::mpsc::channel();
        let new = New {
            settings: Settings::default(),
            replace: false,
        };
        OpenProject::open(&dir.join("p.vidcut"), Some(new), inbox).unwrap()
    }

    #[test]
    fn reload_rejects_external_writer_while_open() {
        let dir = tempfile::tempdir().unwrap();
        let open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path(), Arc::default(), Arc::default());
        let ext = Store::open(open.store.path()).unwrap();
        let add_b = vidcut_json::envelope_from_json(
            serde_json::json!({"method": "bins.add", "params": {"path": "b"}}),
        )
        .unwrap();
        let settings = env.settings_for(&add_b.request);
        let err = crate::project_file::transact(&ext, |ed| {
            crate::env::apply_sync(ed, add_b, &settings, &env, None)
        })
        .err()
        .unwrap();
        assert_eq!(err.code, vidcut_base::error::ErrorCode::Conflict);
        assert!(open.project().bins.is_empty());
    }

    #[test]
    fn close_releases_history_handle_so_replace_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let mut open = opened(dir.path());
        let env = crate::env::AvEnv::for_project(open.store.path(), Arc::default(), Arc::default());
        let add = vidcut_json::envelope_from_json(
            serde_json::json!({"method": "bins.add", "params": {"path": "a"}}),
        )
        .unwrap();
        let settings = env.settings_for(&add.request);
        open.apply(add, &settings, &env, None).0.unwrap();
        let _ = open.steps().unwrap();
        let path = open.store.path().to_path_buf();
        open.close();
        let (inbox, _) = std::sync::mpsc::channel();
        let replaced = OpenProject::open(
            &path,
            Some(New {
                settings: Settings::default(),
                replace: true,
            }),
            inbox,
        )
        .unwrap();
        assert!(replaced.project().bins.is_empty());
    }
}
