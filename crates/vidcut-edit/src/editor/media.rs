use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use vidcut_project::model::{MediaId, SheetId};

use crate::ops::{self};
use crate::validate;
use vidcut_base::error::{Error, Result};
use vidcut_commands::{
    ClipRef, GeneratedProxyInfo, MediaRelinkAnswer, OneOrMany, ProjectSet, ProxyGenerateAnswer,
    ProxyRemoveAnswer, RawGetAnswer, RawSidecarAnswer, RelinkDifferent, RelinkMissing,
    RelinkedItem, SkippedFile,
};
use vidcut_project::conform::Retimed;
use vidcut_project::folder::Folder;
use vidcut_project::model::{
    Clip, ClipId, ImageSequence, Media, MediaInfo, MediaNo, Project, Proxy, VideoInfo,
};
use vidcut_project::time::{Rational, TimeContext};

use super::resolve::{forget_tape_marks, resolve_clip, resolve_clips};
use super::{EditSettings, *};
use vidcut_project::lookup;

pub(super) fn first_video_sets_format(p: &mut Project, info: &MediaInfo) {
    if p.settings.auto_format
        && let Some(v) = info.video.as_ref().filter(|v| !v.still)
    {
        if p.timelines.is_empty() && p.compound_path.is_empty() {
            vidcut_project::conform::project(p, v.fps);
            let drop = v.fps.has_drop_frame() && info.timecode.is_some_and(|t| t.drop_frame);
            p.settings
                .set_drop_frame(drop)
                .expect("the rate has drop-frame");
        }
        adopt_size(p, v);
    }
}

pub(super) struct PoolFiles(HashMap<PathBuf, Vec<MediaNo>>);

impl PoolFiles {
    pub(super) fn of(p: &Project) -> Self {
        let mut files = Self(HashMap::new());
        for i in p.media.numbers() {
            files.note(p, i);
        }
        files
    }

    pub(super) fn find<'p>(
        &self,
        p: &'p Project,
        (path, sequence): (&Path, &Option<ImageSequence>),
        matte: Option<&vidcut_project::model::Matte>,
    ) -> Option<&'p Media> {
        self.0
            .get(path)?
            .iter()
            .map(|&i| &p.media[i])
            .filter(|m| &m.sequence == sequence && m.matte.as_ref() == matte)
            .min_by_key(|m| m.removed)
    }

    pub(super) fn note(&mut self, p: &Project, i: MediaNo) {
        if p.media[i].subclip.is_none() {
            self.0.entry(p.media[i].path.clone()).or_default().push(i);
        }
    }
}

pub(super) fn pool_items(media: &[MediaId]) -> Vec<vidcut_project::model::PoolItemId> {
    media
        .iter()
        .map(|&id| vidcut_project::model::PoolItemId::Media(id))
        .collect()
}

pub(super) fn add_media(
    p: &mut Project,
    sheet_id: &SheetId,
    files: &mut PoolFiles,
    (probed, matte): (ProbedMedia, Option<&vidcut_project::model::Matte>),
    still: f64,
) -> (MediaId, Vec<MediaId>) {
    let removed: Vec<(MediaId, bool)> = (p.media.iter())
        .filter(|m| m.removed && m.path == probed.path && m.sequence == probed.sequence)
        .filter(|m| m.matte.as_ref() == matte)
        .map(|m| (m.id, m.subclip.is_some()))
        .collect();
    let mut subclips = Vec::new();
    for (id, subclip) in removed {
        if bring_back(p, sheet_id, id, &probed) && subclip {
            subclips.push(id);
        }
    }
    if let Some(existing) = files.find(p, (&probed.path, &probed.sequence), matte)
        && !existing.removed
    {
        return (existing.id, subclips);
    }
    first_video_sets_format(p, &probed.info);
    let still_secs = probed
        .info
        .video
        .as_ref()
        .filter(|v| v.still)
        .map(|_| still);
    let id = p.alloc_media_id();
    let name = match &probed.sequence {
        Some(s) => s.display(),
        None => probed
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| id.to_string()),
    };
    let no = p.media.push(Media {
        name,
        size: probed.size,
        mtime_ns: probed.mtime_ns,
        info: probed.info,
        still_secs,
        sequence: probed.sequence,
        camera: probed.tags.camera,
        reel: probed.tags.reel,
        scene: probed.tags.scene,
        take: probed.tags.take,
        comment: probed.tags.comment,
        fingerprint: probed.fingerprint,
        subtitles: probed.subtitles,
        font: probed.font,
        matte: matte.cloned(),
        ..Media::new(id, probed.path)
    });
    files.note(p, no);
    (id, subclips)
}

pub(super) fn bring_back(
    p: &mut Project,
    sheet_id: &SheetId,
    id: MediaId,
    probed: &ProbedMedia,
) -> bool {
    let Some(old) = p.media(id).cloned() else {
        return false;
    };
    let mut back = p.clone();
    let Some(m) = back.media.get_mut(id) else {
        return false;
    };
    m.removed = false;
    m.size = probed.size;
    m.mtime_ns = probed.mtime_ns;
    m.info = probed.info.clone();
    m.fingerprint = probed.fingerprint.clone();
    m.subtitles = probed.subtitles.clone();
    m.font = probed.font.clone();
    if validate::lacking(&back, sheet_id, &old, id).is_some()
        || !validate::violations(&back, sheet_id).is_empty()
    {
        return false;
    }
    *p = back;
    true
}

pub(super) fn still_secs(p: &Project, sheet_id: &SheetId, settings: &EditSettings) -> Result<f64> {
    let c = TimeContext {
        start_tc: 0,
        ..p.time_context(sheet_id, None)
    };
    let secs = p
        .settings
        .fps
        .frames_to_secs(c.resolve(&settings.still_duration)?);
    if !(secs > 0.0 && secs <= vidcut_project::model::STILL_LIMIT_SECS) {
        return Err(Error::invalid(
            "the still duration of the preferences is not from a frame to 17 h 40 min",
        ));
    }
    Ok(secs)
}

#[derive(Default)]
pub(super) struct FolderImport {
    pub(super) sequence: bool,
    pub(super) fps: Option<Rational>,
    pub(super) media: Vec<MediaId>,
    pub(super) named: HashSet<MediaId>,
    pub(super) skipped: Vec<SkippedFile>,
}

impl FolderImport {
    fn skip(&mut self, path: &Path, why: &str) {
        self.skipped.push(SkippedFile {
            path: path.to_path_buf(),
            why: why.to_string(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn add_folder(
    p: &mut Project,
    sheet_id: &SheetId,
    calc: &CalcCtx<'_>,
    files: &mut PoolFiles,
    folder: &Folder,
    bin: &str,
    out: &mut FolderImport,
) -> Ask<()> {
    let settings = calc.settings;
    if let Some(e) = &folder.error {
        out.skip(&folder.path, e);
        return Ok(());
    }
    ops::add_bin(p, bin)?;
    let runs: HashMap<PathBuf, ImageSequence> = match out.sequence {
        true => folder.runs_here().into_iter().collect(),
        false => HashMap::new(),
    };
    let taken: HashSet<PathBuf> = runs
        .iter()
        .flat_map(|(file, s)| {
            (0..s.count)
                .map(|k| s.file(&folder.path, k))
                .filter(move |f| f != file)
        })
        .collect();
    let items: Vec<(PathBuf, Option<Rational>)> = folder
        .files
        .iter()
        .filter(|file| {
            !taken.contains(*file)
                && (vidcut_project::folder::is_media(file)
                    || vidcut_project::subtitles::is_file(file)
                    || vidcut_project::folder::is_font(file))
        })
        .map(|file| {
            let rate = runs.contains_key(file).then(|| out.fps.unwrap_or(p.fps()));
            (file.clone(), rate)
        })
        .collect();
    calc.probe_all(&items)?;
    for file in &folder.files {
        if taken.contains(file) {
            continue;
        }
        if !vidcut_project::folder::is_media(file)
            && !vidcut_project::subtitles::is_file(file)
            && !vidcut_project::folder::is_font(file)
        {
            out.skip(file, vidcut_project::folder::NOT_MEDIA);
            continue;
        }
        let rate = runs.contains_key(file).then(|| out.fps.unwrap_or(p.fps()));
        let probed = calc.probe(file, rate)?;
        let probed = match probed {
            Ok(probed) => probed,
            Err(_) if vidcut_project::folder::extension(file) == "xml" => {
                out.skip(file, vidcut_project::folder::NOT_MEDIA);
                continue;
            }
            Err(e) => {
                match runs.get(file) {
                    Some(s) => out.skip(&folder.path.join(s.display()), &e.message),
                    None => out.skip(file, &e.message),
                }
                continue;
            }
        };
        let still = still_secs(p, sheet_id, settings)?;
        let (id, subclips) = add_media(p, sheet_id, files, (probed, None), still);
        let added: Vec<MediaId> = std::iter::once(id).chain(subclips).collect();
        ops::move_media(p, &pool_items(&added), bin)?;
        for id in added {
            if out.named.insert(id) {
                out.media.push(id);
            }
        }
    }
    for sub in &folder.folders {
        let name = sub.name();
        if name.trim().is_empty() {
            out.skip(&sub.path, "a folder with a blank name can't be a bin");
            continue;
        }
        let inner = format!("{bin}/{}", name.trim());
        add_folder(p, sheet_id, calc, files, sub, &inner, out)?;
    }
    Ok(())
}

pub(super) fn no_media(path: &Path, skipped: &[SkippedFile]) -> String {
    let mut text = format!("no media in {} or the folders in it", path.display());
    let shown: Vec<String> = skipped
        .iter()
        .take(3)
        .map(|s| {
            let name = s.path.file_name().unwrap_or_default().to_string_lossy();
            format!("{name}: {}", s.why)
        })
        .collect();
    if !shown.is_empty() {
        text.push_str(&format!(" (skipped {}", shown.join("; ")));
        if skipped.len() > shown.len() {
            text.push_str(&format!(" and {} more", skipped.len() - shown.len()));
        }
        text.push(')');
    }
    text
}

#[allow(clippy::too_many_arguments)]
pub(super) fn relink(
    p: &mut Project,
    sheet_id: &SheetId,
    calc: &mut CalcCtx<'_>,
    media: Option<&OneOrMany<MediaId>>,
    path: Option<&Path>,
    search: &[PathBuf],
    dry_run: bool,
) -> Ask<MediaRelinkAnswer> {
    let settings = calc.settings;
    let ids = match media {
        Some(m) => m.to_vec(),
        None => {
            calc.present_all(p.pool_media())?;
            let mut missing = Vec::new();
            for m in p.pool_media() {
                if !calc.is_present(m)? {
                    missing.push(m.id);
                }
            }
            missing
        }
    };
    let targets: Vec<Media> = ids
        .iter()
        .map(|&id| {
            p.pooled(id)
                .cloned()
                .ok_or_else(|| Error::not_found(format!("no media {id}")))
        })
        .collect::<Result<_>>()?;
    let (mut relinked, mut different, mut not_found) = (Vec::new(), Vec::new(), Vec::new());
    match (path, search.is_empty()) {
        (Some(path), true) => {
            let [m] = targets.as_slice() else {
                return Err(Error::usage("media.relink with a `path` takes one media id").into());
            };
            let probed = probed_as(calc, m, path)??;
            let why = differs(m, &probed);
            let same = why.is_none();
            relinked.push(RelinkedItem {
                media: m.id,
                path: probed.path.clone(),
                same,
                why,
            });
            replace_file(p, sheet_id, calc, settings, m.id, probed, same, dry_run)?;
        }
        (None, false) => {
            let name = |m: &Media| m.path.file_name().map(OsStr::to_os_string);
            let names: HashSet<OsString> = targets.iter().filter_map(name).collect();
            let found = calc.find_files(search, &names)?;
            for m in &targets {
                let matched = match name(m).and_then(|n| found.get(&n)) {
                    Some(paths) => best_match(calc, m, paths)?,
                    None => None,
                };
                match matched {
                    Some((probed, None)) => {
                        relinked.push(RelinkedItem {
                            media: m.id,
                            path: probed.path.clone(),
                            same: true,
                            why: None,
                        });
                        replace_file(p, sheet_id, calc, settings, m.id, probed, true, dry_run)?;
                    }
                    Some((probed, Some(why))) => {
                        different.push(RelinkDifferent {
                            media: m.id,
                            path: probed.path,
                            why,
                        });
                    }
                    None => not_found.push(RelinkMissing {
                        media: m.id,
                        name: m.name.clone(),
                    }),
                }
            }
        }
        _ => {
            return Err(Error::usage(
                "media.relink takes either a `path` for one item or `search` folders",
            )
            .into());
        }
    }
    Ok(MediaRelinkAnswer {
        relinked,
        different,
        not_found,
    })
}

fn probed_as(calc: &CalcCtx<'_>, m: &Media, path: &Path) -> Ask<Result<ProbedMedia>> {
    let rate = match (&m.sequence, &m.info.video) {
        (Some(_), Some(v)) => Some(v.fps),
        _ => None,
    };
    calc.probe(path, rate)
}

pub(super) fn best_match(
    calc: &CalcCtx<'_>,
    m: &Media,
    paths: &[PathBuf],
) -> Ask<Option<(ProbedMedia, Option<String>)>> {
    let mut paths: Vec<&PathBuf> = paths.iter().filter(|c| **c != m.path).collect();
    paths.sort_by_key(|c| std::cmp::Reverse(common_tail(&m.path, c)));
    let mut other = None;
    for path in paths {
        let Ok(probed) = probed_as(calc, m, path)? else {
            continue;
        };
        match differs(m, &probed) {
            None => return Ok(Some((probed, None))),
            why => other = other.or(Some((probed, why))),
        }
    }
    Ok(other)
}

pub(super) fn differs(m: &Media, probed: &ProbedMedia) -> Option<String> {
    let (a, b) = (&m.info, &probed.info);
    match (&m.sequence, &probed.sequence) {
        (Some(s), Some(t)) if s.count != t.count => {
            return Some(format!("{} pictures, not {}", t.count, s.count));
        }
        (Some(_), None) | (None, Some(_)) => {
            return Some("an image sequence and a single file".into());
        }
        _ => {}
    }
    if m.subtitles.is_some() != probed.subtitles.is_some() {
        return Some("a subtitle file and a media file".into());
    }
    if m.font.is_some() != probed.font.is_some() {
        return Some("a font file and a media file".into());
    }
    if probed.size != m.size {
        return Some(format!("{} bytes, not {}", probed.size, m.size));
    }
    match (&a.video, &b.video) {
        (Some(v), Some(w)) => {
            if (v.codec.as_str(), v.width, v.height) != (w.codec.as_str(), w.width, w.height) {
                return Some(format!(
                    "{} {}×{}, not {} {}×{}",
                    w.codec, w.width, w.height, v.codec, v.width, v.height
                ));
            }
            if v.fps != w.fps {
                return Some(format!("{} fps, not {}", w.fps, v.fps));
            }
        }
        (None, None) => {}
        _ => return Some("one has pictures, the other not".into()),
    }
    let sound = |i: &MediaInfo| -> Vec<(String, u32, u16)> {
        i.audio
            .iter()
            .map(|s| (s.codec.clone(), s.sample_rate, s.channels))
            .collect()
    };
    if sound(a) != sound(b) {
        return Some("other audio streams".into());
    }
    let slack = a.video.as_ref().map_or(0.001, |v| 0.5 / v.fps.as_f64());
    if (a.duration - b.duration).abs() > slack {
        return Some(format!("{:.3} s long, not {:.3}", b.duration, a.duration));
    }
    if a.timecode != b.timecode {
        return Some("another start timecode".into());
    }
    match (&m.fingerprint, &probed.fingerprint) {
        (Some(x), Some(y)) if x != y => Some("other content (fingerprint)".into()),
        _ => None,
    }
}

pub(super) fn common_tail(a: &Path, b: &Path) -> usize {
    let dirs = |p: &Path| -> Vec<OsString> {
        p.parent()
            .into_iter()
            .flat_map(Path::components)
            .map(|c| c.as_os_str().to_os_string())
            .collect()
    };
    let (a, b) = (dirs(a), dirs(b));
    a.iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn replace_file(
    p: &mut Project,
    sheet_id: &SheetId,
    calc: &mut CalcCtx<'_>,
    settings: &EditSettings,
    id: MediaId,
    probed: ProbedMedia,
    same: bool,
    dry_run: bool,
) -> Result<()> {
    let old = p
        .media(id)
        .ok_or_else(|| Error::not_found(format!("no media {id}")))?
        .clone();
    let frames = p.media_frames(&old);
    let m = p.media.get_mut(id).expect("found above");
    let proxy = m.proxy.take();
    m.path = probed.path;
    m.size = probed.size;
    m.mtime_ns = probed.mtime_ns;
    m.info = probed.info;
    m.sequence = probed.sequence;
    m.fingerprint = probed.fingerprint;
    m.subtitles = probed.subtitles;
    m.font = probed.font;
    let file = m.path.display().to_string();
    if let Some(why) = validate::lacking(p, sheet_id, &old, id) {
        return Err(Error::invalid(format!(
            "{file} {why}: choose another file, or remove the clip first"
        )));
    }
    match proxy {
        Some(mut proxy) if same => {
            (proxy.source_size, proxy.source_mtime_ns) = (probed.size, probed.mtime_ns);
            p.media.get_mut(id).expect("found above").proxy = Some(proxy);
        }
        Some(old) if !dry_run => calc.remove_proxy(&settings.proxy_dir, &old.file),
        _ => {}
    }
    if p.media(id).map(|m| p.media_frames(m)) != Some(frames) {
        forget_tape_marks(p, id);
    }
    Ok(())
}

pub(super) fn adopt_size(p: &mut Project, v: &VideoInfo) {
    let (width, height) = vidcut_project::model::timeline_size_for(v.display_size());
    p.settings.set_size(width, height);
}

pub(super) fn ready_retimes(
    calc: &CalcCtx<'_>,
    p: &Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
) -> Ask<()> {
    for r in ops::ai_retimes(p, sheet_id, ids) {
        calc.interpolator(r, true)??;
    }
    Ok(())
}

pub(super) fn ready_smooth(
    calc: &CalcCtx<'_>,
    kind: &vidcut_project::model::PictureTransition,
) -> Ask<()> {
    if let vidcut_project::model::PictureTransition::SmoothCut { process, .. } = kind
        && process.retime().ai()
    {
        calc.interpolator(process.retime(), true)??;
    }
    Ok(())
}

pub(super) fn checked_lut(calc: &CalcCtx<'_>, path: &Path) -> Ask<Option<PathBuf>> {
    if path.as_os_str().is_empty() {
        return Ok(None);
    }
    let bytes = calc.read_file(path)??;
    vidcut_project::cube::read(path, &bytes).map_err(Error::invalid)?;
    Ok(Some(path.to_path_buf()))
}

pub(super) fn monitor_lut(
    calc: &CalcCtx<'_>,
    (path, follows): (Option<&Path>, bool),
    (lut_key, follow_key): (&str, &str),
) -> Ask<Option<vidcut_project::model::MonitorLut>> {
    use vidcut_project::model::MonitorLut;
    Ok(match (path, follows) {
        (Some(_), true) => {
            return Err(Error::usage(format!("give {lut_key} or {follow_key}, not both")).into());
        }
        (Some(path), false) => Some(match checked_lut(calc, path)? {
            Some(path) => MonitorLut::File(path),
            None => MonitorLut::None,
        }),
        (None, true) => Some(MonitorLut::VideoMonitor),
        (None, false) => None,
    })
}

pub(super) fn set_drop_frame(p: &mut Project, on: bool) -> Result<()> {
    p.settings.set_drop_frame(on)?;
    let fps = p.settings.fps;
    let to: Vec<_> = (p.timelines.iter())
        .filter(|t| t.own.is_none())
        .map(|t| (t.id, fps, on))
        .collect();
    vidcut_project::conform::retime(p, &to);
    Ok(())
}

pub(super) fn project_set(
    p: &mut Project,
    set: &ProjectSet,
    calc: &CalcCtx<'_>,
) -> Ask<Option<Retimed>> {
    macro_rules! set_opt {
        ($($field:ident),+ $(,)?) => {
            $(if let Some(v) = set.$field { p.settings.$field = v; })+
        };
    }
    let mut retimed = None;
    if let Some(fps) = set.fps.filter(|&f| f != p.settings.fps) {
        retimed = Some(ops::timelines::project_rate(p, fps)?);
        p.settings.auto_format = false;
    }
    if set.width.is_some() || set.height.is_some() {
        p.settings.set_size(
            set.width.unwrap_or(p.settings.width),
            set.height.unwrap_or(p.settings.height),
        );
    }
    if let Some(sr) = set.sample_rate {
        if !(8_000..=192_000).contains(&sr) {
            return Err(Error::invalid("sample rate must be 8000..192000").into());
        }
        p.settings.sample_rate = sr;
    }
    if let Some(ch) = set.channels {
        let most = vidcut_project::model::Settings::MOST_CHANNELS;
        if !(1..=most).contains(&ch) {
            return Err(Error::invalid(format!("channels must be 1..{most}")).into());
        }
        p.settings.channels = ch;
    }
    set_opt!(
        position_lock,
        ripple_on,
        automation_follows_edit,
        automation_mode,
        automation_touch,
        automation_on_stop,
        use_proxies,
        timeline_colors,
        output_colors,
        scaling,
        resize_filter,
        retime,
        upscaler,
        render_cache,
        remote_versions,
        loudness_scale,
    );
    if let Some(list) = &set.automation_enables {
        p.settings.automation_enables = (vidcut_project::automation::Param::ALL.into_iter())
            .filter(|x| list.contains(x))
            .collect();
    }
    if let Some(d) = set.drop_frame.filter(|&d| d != p.settings.drop_frame) {
        set_drop_frame(p, d)?;
    }
    for (src, dst) in [
        (&set.input_lut, &mut p.settings.input_lut),
        (&set.output_lut, &mut p.settings.output_lut),
        (&set.video_monitor_lut, &mut p.settings.video_monitor_lut),
    ] {
        if let Some(path) = src {
            *dst = checked_lut(calc, path)?;
        }
    }
    let viewer = (set.color_viewer_lut.as_deref(), set.color_viewer_follows);
    if let Some(lut) = monitor_lut(calc, viewer, ("color_viewer_lut", "color_viewer_follows"))? {
        p.settings.color_viewer_lut = lut;
    }
    let scopes = (set.scopes_lut.as_deref(), set.scopes_follow);
    if let Some(lut) = monitor_lut(calc, scopes, ("scopes_lut", "scopes_follow"))? {
        p.settings.scopes_lut = lut;
    }
    if let Some(profile) = set.dynamics_profile {
        let last = vidcut_project::grade_keys::LAST_PROFILE;
        if profile.start > last || profile.end > last {
            return Err(Error::invalid(format!(
                "the dynamics profile's start and end must be from 0 to {last}"
            ))
            .into());
        }
        p.settings.dynamics_profile = profile;
    }
    if let Some(keys) = set.apply_keys {
        if keys == vidcut_project::model::ApplyKeys::CurrentFrame {
            return Err(Error::invalid(
                "apply_keys is `none`, `source_timecode` or `start_frames`",
            )
            .into());
        }
        p.settings.apply_keys = keys;
    }
    if let Some(n) = set.preserve_nodes {
        let most = lookup::grade::PRESERVED_NODES;
        if n > most {
            return Err(Error::invalid(format!("preserve_nodes is from 0 to {most}")).into());
        }
        p.settings.preserve_nodes = n;
    }
    if let Some(use_labels) = set.use_labels_on_still_export {
        p.settings.use_labels_on_still_export = use_labels;
    }
    if let Some(names) = &set.version_names {
        let names: Vec<String> = (names.iter())
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .collect();
        let most = lookup::grade_versions::VERSION_NAMES;
        if names.len() > most {
            return Err(Error::invalid(format!("give {most} version names at most")).into());
        }
        p.settings.version_names = names;
    }
    if let Some(names) = &set.node_stack_layers {
        let most = lookup::grade::NODE_STACK_LAYERS;
        if names.is_empty() || names.len() > most {
            return Err(Error::invalid(format!("give 1 to {most} node stack layer names")).into());
        }
        if names.iter().any(|n| n.trim().is_empty()) {
            return Err(Error::invalid("a node stack layer needs a name").into());
        }
        let count = names.len();
        if count != p.settings.node_stack_layers.len() {
            ops::grade::count_layers(p, count);
        }
        p.settings.node_stack_layers = names.iter().map(|n| n.trim().to_owned()).collect();
    }
    if let Some(target) = set.target_loudness {
        let range = vidcut_project::loudness::LOUDNESS;
        if !range.contains(&target) {
            return Err(Error::invalid(format!(
                "target_loudness {target} LUFS is outside {}..{}",
                range.start(),
                range.end()
            ))
            .into());
        }
        p.settings.target_loudness = target;
    }
    if let Some(fillers) = &set.fillers {
        vidcut_settings::preferences::set_fillers(&mut p.settings.fillers, fillers)?;
    }
    if let Some(raw) = &set.camera_raw {
        p.settings.camera_raw.change(raw)?;
    }
    Ok(retimed)
}

pub(super) fn raw_target(
    p: &Project,
    sheet_id: &SheetId,
    clip: Option<&ClipRef>,
    playhead: Option<i64>,
) -> Result<ClipId> {
    match clip {
        Some(r) => resolve_clip(p, sheet_id, r, playhead),
        None => {
            let t = playhead.ok_or_else(|| Error::usage("give `clip`: there is no playhead"))?;
            ops::gallery::graded_clip(p, sheet_id, t)
        }
    }
}

pub(super) fn raw_targets(
    p: &Project,
    sheet_id: &SheetId,
    clips: Option<&OneOrMany<ClipRef>>,
    playhead: Option<i64>,
) -> Result<Vec<ClipId>> {
    match clips {
        Some(refs) => resolve_clips(p, sheet_id, &refs.to_vec(), playhead),
        None => Ok(vec![raw_target(p, sheet_id, None, playhead)?]),
    }
}

pub(super) fn clip_raw_media<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    id: ClipId,
) -> Result<(&'a Clip, &'a Media, &'a vidcut_project::camera_raw::RawInfo)> {
    let clip = p
        .clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if !clip.video || clip.media().is_none() {
        return Err(Error::invalid(format!(
            "clip {id} is not a Camera Raw clip"
        )));
    }
    let media = p.clip_media(clip.clip).ok_or_else(|| {
        let id = clip.media().map(|m| m.to_string()).unwrap_or_default();
        Error::not_found(format!("no media {id}"))
    })?;
    let info = media
        .info
        .video
        .as_ref()
        .and_then(|v| v.raw.as_ref())
        .ok_or_else(|| Error::invalid(format!("clip {id} is not a Camera Raw clip")))?;
    Ok((clip.clip, media, info))
}

pub(super) fn raw_get_clip(p: &Project, sheet_id: &SheetId, id: ClipId) -> Result<RawGetAnswer> {
    let (clip, media, info) = clip_raw_media(p, sheet_id, id)?;
    let resolved = vidcut_project::camera_raw::ResolvedCameraRaw::resolve(
        &p.settings.camera_raw,
        clip.camera_raw.as_ref(),
        info,
        false,
    );
    let sidecar_path = (info.format == vidcut_project::camera_raw::RawFormat::BlackmagicRaw)
        .then(|| vidcut_project::camera_raw::sidecar_path(&media.path));
    Ok(RawGetAnswer {
        clip: clip.id,
        media: media.id,
        format: info.format,
        info: info.clone(),
        raw: clip.camera_raw.clone(),
        resolved,
        project: p.settings.camera_raw.clone(),
        sidecar_path,
    })
}

pub(super) fn raw_set_clip(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    edits: &vidcut_project::camera_raw::ClipRawChange,
) -> Result<()> {
    let (clip, _, info) = clip_raw_media(p, sheet_id, id)?;
    let mut raw = clip.camera_raw.clone().unwrap_or_default();
    raw.change(edits, &p.settings.camera_raw, info)?;
    let (ti, ci) = p
        .find_clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    p.tracks_mut(sheet_id).clip_mut(ti, ci).camera_raw = (!raw.is_default()).then_some(raw);
    Ok(())
}

pub(super) fn raw_reset_clip(p: &mut Project, sheet_id: &SheetId, id: ClipId) -> Result<()> {
    let _ = clip_raw_media(p, sheet_id, id)?;
    let (ti, ci) = p
        .find_clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    p.tracks_mut(sheet_id).clip_mut(ti, ci).camera_raw = None;
    Ok(())
}

pub(super) fn raw_sidecar(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    action: vidcut_commands::SidecarAction,
    calc: &mut CalcCtx<'_>,
    dry_run: bool,
) -> Ask<RawSidecarAnswer> {
    let (media_id, media_path, resolved_braw, base_braw) = {
        let (clip, media, info) = clip_raw_media(p, sheet_id, id)?;
        if info.format != vidcut_project::camera_raw::RawFormat::BlackmagicRaw {
            return Err(Error::invalid("sidecar files apply only to Blackmagic RAW clips").into());
        }
        let resolved = vidcut_project::camera_raw::ResolvedCameraRaw::resolve(
            &p.settings.camera_raw,
            clip.camera_raw.as_ref(),
            info,
            false,
        );
        let vidcut_project::camera_raw::ResolvedRawParams::BlackmagicRaw(braw) = resolved.params
        else {
            return Err(Error::invalid("sidecar files apply only to Blackmagic RAW clips").into());
        };
        (media.id, media.path.clone(), braw, info.default_braw())
    };
    let path = vidcut_project::camera_raw::sidecar_path(&media_path);
    match action {
        vidcut_commands::SidecarAction::Save => {
            let bytes = vidcut_project::camera_raw::format_braw_sidecar(&resolved_braw)?;
            if !dry_run {
                calc.write_file(super::calc::FileWriteKind::BrawSidecar, path.clone(), bytes);
            }
            if let Some(m) = p.media.get_mut(media_id)
                && let Some(raw) = m.info.video.as_mut().and_then(|v| v.raw.as_mut())
            {
                raw.sidecar = true;
                raw.braw_default = Some(resolved_braw.clone());
                raw.exposure = resolved_braw.exposure;
                raw.color_temp = resolved_braw.color_temp;
                raw.tint = resolved_braw.tint;
                if let Some(iso) = resolved_braw.iso {
                    raw.iso = Some(iso);
                }
            }
            Ok(RawSidecarAnswer {
                path,
                action: vidcut_commands::SidecarAction::Save,
                settings: None,
            })
        }
        vidcut_commands::SidecarAction::Reload => {
            let bytes = calc.read_file(&path)??;
            let parsed = vidcut_project::camera_raw::parse_braw_sidecar(&bytes, &base_braw)?;
            if let Some(m) = p.media.get_mut(media_id)
                && let Some(raw) = m.info.video.as_mut().and_then(|v| v.raw.as_mut())
            {
                raw.sidecar = true;
                raw.braw_default = Some(parsed.clone());
                raw.exposure = parsed.exposure;
                raw.color_temp = parsed.color_temp;
                raw.tint = parsed.tint;
                if let Some(iso) = parsed.iso {
                    raw.iso = Some(iso);
                }
            }
            Ok(RawSidecarAnswer {
                path,
                action: vidcut_commands::SidecarAction::Reload,
                settings: Some(parsed),
            })
        }
    }
}

pub(super) fn proxy_longest(width: Option<u32>, default: u32) -> Result<u32> {
    match width {
        None => Ok(default),
        Some(n) if (16..=7680).contains(&n) && n % 2 == 0 => Ok(n),
        Some(n) => Err(Error::invalid(format!(
            "proxy width {n} must be even, from 16 to 7680"
        ))),
    }
}

pub(super) fn proxy_targets(
    p: &Project,
    media: Option<&OneOrMany<MediaId>>,
) -> Result<Vec<MediaId>> {
    let mut ids = match media {
        None => p
            .pool_media()
            .filter(|m| m.info.video.is_some() && !m.is_still())
            .map(|m| m.id)
            .collect(),
        Some(listed) => {
            let ids = listed.to_vec();
            if ids.is_empty() {
                return Err(Error::usage(
                    "name the media to proxy, or omit them to proxy every video",
                ));
            }
            for &id in &ids {
                let m = p
                    .pooled(id)
                    .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
                if m.info.video.is_none() {
                    return Err(Error::invalid(format!(
                        "{id} has no picture to make a proxy of"
                    )));
                }
                if m.is_still() {
                    return Err(Error::invalid(format!(
                        "{id} is a still; stills play from the original picture"
                    )));
                }
            }
            ids
        }
    };
    let mut seen = Vec::new();
    ids.retain(|id| {
        if seen.contains(id) {
            false
        } else {
            seen.push(*id);
            true
        }
    });
    Ok(ids)
}

pub(super) fn proxy_generate(
    p: &mut Project,
    calc: &mut CalcCtx<'_>,
    settings: &EditSettings,
    media: Option<&OneOrMany<MediaId>>,
    width: Option<u32>,
    auto: bool,
    dry_run: bool,
) -> Ask<ProxyGenerateAnswer> {
    let rules = &settings.proxy_rules;
    let longest = proxy_longest(width, rules.size)?;
    let mut ids = proxy_targets(p, media)?;
    let dir = &settings.proxy_dir;
    if auto {
        let mut keep = Vec::new();
        for id in ids {
            let Some(m) = p.media(id) else {
                continue;
            };
            if !rules.wants(m) {
                continue;
            }
            let fresh = m.fresh_proxy();
            let lost = match fresh {
                Some(x) => !calc.proxy_file(dir, &x.file)?.1,
                None => false,
            };
            if fresh.is_none() || lost {
                keep.push(id);
            }
        }
        ids = keep;
    }
    let mut proxies = Vec::new();
    for id in ids {
        let item = p.media(id).expect("checked").clone();
        let like = if auto {
            match item.fresh_proxy() {
                Some(x) if !calc.proxy_file(dir, &x.file)?.1 => Some(x.clone()),
                _ => None,
            }
        } else {
            None
        };
        let (size, codec) = match &like {
            Some(x) => (x.width.max(x.height), Some(x.codec.as_str())),
            None => (longest, None),
        };
        let made = calc.generate_proxy(&item, size, codec, dir, dry_run)??;
        let file = made
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let entry = Proxy {
            file,
            source_size: item.size,
            source_mtime_ns: item.mtime_ns,
            width: made.width,
            height: made.height,
            codec: made.codec,
            color_space: item.color_space,
        };
        let m = p.media.get_mut(id).expect("checked");
        if let Some(old) = m.proxy.take()
            && old.file != entry.file
            && !dry_run
        {
            calc.remove_proxy(dir, &old.file);
        }
        m.proxy = Some(entry);
        proxies.push(GeneratedProxyInfo {
            media: id,
            path: made.path,
            width: made.width,
            height: made.height,
            made_with: made.made_with,
            copies: made.copies,
        });
    }
    Ok(ProxyGenerateAnswer { proxies })
}

pub(super) fn proxy_remove(
    p: &mut Project,
    calc: &mut CalcCtx<'_>,
    settings: &EditSettings,
    media: Option<&OneOrMany<MediaId>>,
    dry_run: bool,
) -> Result<ProxyRemoveAnswer> {
    let ids = match media {
        None => p
            .media
            .iter()
            .filter(|m| m.proxy.is_some())
            .map(|m| m.id)
            .collect(),
        Some(listed) => {
            let ids = listed.to_vec();
            if ids.is_empty() {
                return Err(Error::usage(
                    "name the media whose proxies to remove, or omit them to remove every proxy",
                ));
            }
            for &id in &ids {
                p.pooled(id)
                    .ok_or_else(|| Error::not_found(format!("no media {id}")))?;
            }
            ids
        }
    };
    let mut cleared = Vec::new();
    let dir = &settings.proxy_dir;
    for id in ids {
        let m = p.media.get_mut(id).expect("checked");
        let Some(old) = m.proxy.take() else {
            continue;
        };
        if !dry_run {
            calc.remove_proxy(dir, &old.file);
        }
        cleared.push(id);
    }
    Ok(ProxyRemoveAnswer { cleared })
}
