use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use vidcut_bridge::JobId;
use vidcut_plan::render::RenderPlan;
use vidcut_plan::render_cache::{Cache, Index, Key, Look, Setup};
use vidcut_project::model::{MediaId, Project, SheetId};
use vidcut_project::render_cache::Part;
use vidcut_settings::preferences::{Proxies, RenderCachePrefs};

const SECONDS_EACH: i64 = 2;
const FAIL_STREAK: u32 = 3;

pub(crate) type Planned = (Arc<RenderPlan>, BTreeMap<PathBuf, String>);

pub(crate) struct RenderWhole {
    pub(in crate::live) changed: Option<Planned>,
    pub(in crate::live) parts: Vec<Part>,
}

pub(crate) enum RenderProgress {
    Deleted(Vec<Arc<Path>>),
    Slow(HashMap<PathBuf, bool>),
    Written { path: PathBuf, keys: Vec<Key> },
    Problem { keys: Vec<Key>, error: String },
}

pub(in crate::live) struct RenderPlanWork {
    pub(in crate::live) edits: u64,
    pub(in crate::live) project: Project,
    pub(in crate::live) edited: bool,
    pub(in crate::live) upscale: bool,
    pub(in crate::live) held: Option<Planned>,
    pub(in crate::live) cache: Cache,
    pub(in crate::live) prefs: RenderCachePrefs,
    pub(in crate::live) proxies: Proxies,
    pub(in crate::live) decodes: Arc<HashMap<PathBuf, bool>>,
}

pub(in crate::live) struct RenderCacheWork {
    pub(in crate::live) cache: Cache,
    pub(in crate::live) base: Arc<RenderPlan>,
    pub(in crate::live) project: Arc<Project>,
    pub(in crate::live) prefs: RenderCachePrefs,
    pub(in crate::live) proxies: Proxies,
    pub(in crate::live) decodes: Arc<HashMap<PathBuf, bool>>,
    pub(in crate::live) gpu_decoding: crate::system::GpuDecoding,
    pub(in crate::live) gpu_acceleration: bool,
    pub(in crate::live) caches: vidcut_render::Caches,
    pub(in crate::live) look: Look,
    pub(in crate::live) dir: PathBuf,
    pub(in crate::live) from: i64,
}

pub(in crate::live) enum RenderAction {
    Cancel(JobId),
    StartIndex { dir: PathBuf },
    StartPlan(Box<RenderPlanWork>),
}

pub(in crate::live) fn planned(
    project: &Project,
    sheet_id: &SheetId,
    upscale: bool,
) -> vidcut_base::Result<Planned> {
    let mut plan = vidcut_plan::render::flatten_video(project, sheet_id, 0, project.end(sheet_id))?;
    plan.fonts = crate::present_fonts(project);
    let plan = crate::live::shown(plan, upscale);
    let luts = vidcut_media::files::lut_stamps(plan.lut_files());
    Ok((plan.into(), luts))
}

pub(in crate::live) fn slow_media(
    project: &Project,
    proxies: &Proxies,
    decodes: &HashMap<PathBuf, bool>,
    id: MediaId,
) -> bool {
    project.media(id).is_some_and(|m| {
        decodes.get(&m.path).copied().unwrap_or(false)
            || (proxies.wants(m) && !(project.settings.use_proxies && m.fresh_proxy().is_some()))
    })
}

pub(in crate::live) fn find_slow(
    project: &Project,
    gpu: Option<&vidcut_media::hw::GpuDecoder>,
    caches: &vidcut_render::Caches,
    decodes: &mut HashMap<PathBuf, bool>,
) -> bool {
    let held = decodes.len();
    let paths: HashSet<&Path> = project.media.iter().map(|m| m.path.as_path()).collect();
    decodes.retain(|path, _| paths.contains(path.as_path()));
    let mut found = decodes.len() != held;
    for m in &project.media {
        let Some(v) = m.info.video.as_ref().filter(|v| !v.still) else {
            continue;
        };
        if !decodes.contains_key(&m.path) {
            let slow = vidcut_export::render_cache::slow_cached(gpu, &m.path, &v.codec, caches);
            decodes.insert(m.path.clone(), slow);
            found = true;
        }
    }
    found
}

pub(in crate::live) fn parts_of(
    cache: &mut Cache,
    project: &Project,
    plan: &RenderPlan,
    prefs: &RenderCachePrefs,
    proxies: &Proxies,
    decodes: &HashMap<PathBuf, bool>,
) -> Vec<Part> {
    let look = Look::of(project, (proxies.size, proxies.codec), prefs.codec);
    let slow = |id: MediaId| slow_media(project, proxies, decodes, id);
    let setup = Setup {
        mode: project.settings.render_cache,
        prefs,
        project,
        slow: &slow,
        upscaled: &vidcut_render::upscale_sizes::ai_size,
        lut_stamp: &vidcut_media::files::lut_stamp,
        font_present: &Path::is_file,
        look: &look,
    };
    let mut at = plan.range.0;
    plan.video
        .iter()
        .filter_map(|piece| {
            let start = at;
            at += piece.frames();
            cache.part(piece, start, plan, &setup)
        })
        .collect()
}

pub(in crate::live) fn scan_index(dir: &Path) -> Index {
    crate::cache_store::ready();
    vidcut_export::render_cache::scan(dir)
}

pub(in crate::live) fn run_plan(work: RenderPlanWork) -> (u64, Option<RenderWhole>, Cache) {
    let RenderPlanWork {
        edits,
        project,
        edited,
        upscale,
        held,
        mut cache,
        prefs,
        proxies,
        decodes,
    } = work;
    let same = held.clone().filter(|_| !edited);
    let base = same
        .map_or_else(|| planned(&project, &project.open_sheet(), upscale), Ok)
        .ok();
    let whole = base.map(|base| RenderWhole {
        parts: parts_of(&mut cache, &project, &base.0, &prefs, &proxies, &decodes),
        changed: (held.as_ref() != Some(&base)).then_some(base),
    });
    (edits, whole, cache)
}

fn drop_deleted(cache: &mut Cache) -> Vec<Arc<Path>> {
    let held: Vec<Arc<Path>> = cache
        .index()
        .files()
        .map(|(file, _)| file.clone())
        .collect();
    let gone: Vec<Arc<Path>> = held.into_iter().filter(|f| !f.is_file()).collect();
    for file in &gone {
        vidcut_export::render_cache::remove(cache.index_mut(), file);
    }
    gone
}

pub(in crate::live) fn run_cache(
    work: &mut RenderCacheWork,
    cancel: &AtomicBool,
    on_step: &mut dyn FnMut(RenderProgress),
) -> std::result::Result<bool, String> {
    let gone = drop_deleted(&mut work.cache);
    if !gone.is_empty() {
        on_step(RenderProgress::Deleted(gone));
    }
    let gpu = work.gpu_decoding.own_decoder();
    let mut decodes = (*work.decodes).clone();
    if find_slow(&work.project, gpu.as_ref(), &work.caches, &mut decodes) {
        on_step(RenderProgress::Slow(decodes.clone()));
    }
    let proxies = work
        .project
        .settings
        .use_proxies
        .then_some(work.proxies.codec);
    let encoders = crate::env::cache_encoders(
        &[(work.prefs.codec, proxies)],
        work.gpu_acceleration,
        work.gpu_decoding.on,
    )
    .concat();
    let project = &*work.project;
    let slow = |id: MediaId| slow_media(project, &work.proxies, &decodes, id);
    let setup = Setup {
        mode: project.settings.render_cache,
        prefs: &work.prefs,
        project,
        slow: &slow,
        upscaled: &vidcut_render::upscale_sizes::ai_size,
        lut_stamp: &vidcut_media::files::lut_stamp,
        font_present: &Path::is_file,
        look: &work.look,
    };
    let most = (work.base.fps.as_f64() * SECONDS_EACH as f64)
        .round()
        .max(1.0) as i64;
    let mut shown = (*work.base).clone();
    for file in work.cache.apply_clips(&mut shown, &setup, &Path::is_file) {
        vidcut_export::render_cache::touch_video(&file);
    }
    let kept = vidcut_play::player::Kept::of(&work.base, &shown);
    struct PlayerKept(vidcut_play::player::Kept);
    impl vidcut_export::render_cache::KeptPictures for PlayerKept {
        fn fits(&self, job: &RenderPlan, layer: Option<usize>) -> bool {
            self.0.fits(job, layer)
        }
        fn at(
            &self,
            t: i64,
            layer: Option<usize>,
            size: (u32, u32),
        ) -> Option<std::sync::Arc<vidcut_render::screen::Picture>> {
            self.0.at(t, layer, size)
        }
    }
    let mut from = kept.played_from(work.from);
    let kept = PlayerKept(kept);
    let mut failed: Option<String> = None;
    let mut streak = 0u32;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let next = work.cache.next(&work.base, &setup, from, most);
        vidcut_export::render_cache::flush_drops(work.cache.index_mut());
        let Some(job) = next else {
            return match failed {
                Some(e) => Err(e),
                None => Ok(true),
            };
        };
        full(&work.dir)?;
        let written = vidcut_export::render_cache::write(
            (&job.plan, job.start, job.layer, job.alpha),
            &job.keys,
            &encoders,
            (gpu.as_ref(), Some(&kept)),
            &work.dir,
            &work.caches,
            cancel,
        );
        match written {
            Ok(w) => {
                streak = 0;
                let count = job.keys.len() as i64;
                work.cache.index_mut().add(&w.path, &job.keys);
                on_step(RenderProgress::Written {
                    path: w.path,
                    keys: job.keys,
                });
                from = match job.layer {
                    Some(_) => job.start,
                    None => job.start + count,
                };
            }
            Err(_) if cancel.load(Ordering::Relaxed) => return Ok(false),
            Err(e) => {
                let message = e.to_string();
                work.cache.block(&job.keys);
                on_step(RenderProgress::Problem {
                    keys: job.keys,
                    error: message.clone(),
                });
                streak += 1;
                if streak >= FAIL_STREAK {
                    return Err(message);
                }
                failed = Some(message);
            }
        }
    }
}

pub(in crate::live) fn full(dir: &Path) -> std::result::Result<(), String> {
    let keep = vidcut_storage::cache::KEEP_FREE_PERCENT;
    if vidcut_storage::cache::is_in_cache(dir) {
        return Ok(());
    }
    match vidcut_storage::cache::Disk::of(dir) {
        Some(d) if d.free < d.size / 100 * keep => Err(format!(
            "{}: the disk has less than {keep}% free; free some space, or set \
             playback_files.render_cache to another disk",
            dir.display()
        )),
        _ => Ok(()),
    }
}
