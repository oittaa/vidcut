use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use vidcut_project::model::{
    ColorGroupId, MarkerId, MediaId, SheetId, Timed, TimelineId, TransitionId,
};

use serde_json::Value;

use vidcut_base::error::{Error, Result};
use vidcut_commands::{ImportMode, OneOrMany};
use vidcut_edit::{ops, validate};
use vidcut_project::imported as otio;
use vidcut_project::model::{
    Bus, Clip, ClipFilter, ClipId, ClipSource, Compound, Format, Grade, GradeTool, Marker, Media,
    MediaInfo, Project, Sheet, Strips, SubtitleTrack, Subtitles, Timeline, TimelineSettings, Track,
    TrackKind, TrackSlot, Tracks, Transition, Vca,
};
use vidcut_project::renumber::Moved;
use vidcut_project::time::{Rational, TimeSpec, rescale};

use super::media::{
    PoolFiles, add_media, adopt_size, best_match, first_video_sets_format, replace_file,
    set_drop_frame, still_secs,
};
use super::resolve::{ctx, resolve};
use super::*;
use vidcut_project::lookup;

#[derive(Default)]
pub(super) struct Import<'a> {
    pub(super) path: Option<&'a Path>,
    pub(super) doc: Option<&'a Value>,
    pub(super) mode: ImportMode,
    pub(super) bin: &'a str,
    pub(super) name: Option<&'a str>,
    pub(super) search: &'a [PathBuf],
    pub(super) unpack: Option<&'a Path>,
    pub(super) write: bool,
    pub(super) flatten: bool,
    pub(super) adopt_rate: bool,
}

pub(super) type MediaIds = HashMap<(String, bool, Option<MediaId>), MediaId>;

pub(super) fn media_key(c: &otio::ImportedClip) -> (String, bool, Option<MediaId>) {
    (
        c.media.url.clone(),
        c.media.sequence.is_some(),
        c.clip.media(),
    )
}

pub(super) fn find_media<'a>(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: impl IntoIterator<Item = &'a otio::ImportedClip>,
    calc: &CalcCtx<'_>,
    dirs: &[PathBuf],
    hint: bool,
) -> Ask<(MediaIds, Vec<MediaId>)> {
    let settings = calc.settings;
    let mut ids = MediaIds::new();
    let mut media = Vec::new();
    let mut found: HashSet<MediaId> = HashSet::new();
    let mut files = PoolFiles::of(p);
    let mut missing: Vec<&str> = Vec::new();
    for c in clips.into_iter().filter(|c| !c.is_block()) {
        let m = &c.media;
        if ids.contains_key(&media_key(c)) || missing.contains(&m.shown.as_str()) {
            continue;
        }
        let mut probed = None;
        for path in &m.paths {
            if let Ok(pr) = calc.probe(path, m.sequence)? {
                probed = Some(pr);
                break;
            }
        }
        if probed.is_none() && !m.file_name.is_empty() {
            for path in calc.find_file(dirs, std::ffi::OsStr::new(&m.file_name))? {
                if let Ok(pr) = calc.probe(&path, m.sequence)? {
                    probed = Some(pr);
                    break;
                }
            }
        }
        match probed {
            Some(probed) => {
                let still = still_secs(p, sheet_id, settings)?;
                let (id, _) = add_media(p, sheet_id, &mut files, (probed, None), still);
                if found.insert(id) {
                    media.push(id);
                }
                ids.insert(media_key(c), id);
            }
            None => missing.push(&m.shown),
        }
    }
    if !missing.is_empty() {
        return Err(Error::media(format!(
            "{} media file(s) not found: {}{}",
            missing.len(),
            missing.join(", "),
            if hint {
                "; pass `search` folders to look for them by name (subfolders too)"
            } else {
                ""
            }
        ))
        .into());
    }
    Ok((ids, media))
}

pub(super) fn at_project_rate(p: &Project, t: &mut otio::Imported, ids: &MediaIds) {
    to_rate(p, t, ids, false);
}

pub(super) fn frames_kept(p: &Project, t: &mut otio::Imported, ids: &MediaIds) {
    to_rate(p, t, ids, true);
}

pub(super) fn kept_frames_note(from: Rational, to: Rational) -> String {
    let speed = vidcut_project::model::Speed::percent(to.as_f64() / from.as_f64());
    format!(
        "the {from} fps file keeps its frame numbers in the {to} fps timeline: it plays at {speed}% speed"
    )
}

pub(super) fn faster(
    speed: Option<&vidcut_project::model::Speed>,
    ratio: f64,
) -> (vidcut_project::model::Speed, f64, f64) {
    use vidcut_project::model::{Section, Speed};
    use vidcut_project::pace::Pace;
    let old = speed.cloned().unwrap_or_else(|| Speed::constant(1.0));
    let sections: Vec<Section> = (old.sections.iter())
        .map(|s| Section {
            from: s.from * ratio,
            speed: s.speed * ratio,
            ..*s
        })
        .collect();
    let new = Speed {
        sections: sections.into(),
        skip: old.skip,
        effect: None,
    };
    let was = match speed {
        Some(_) => Pace::mapped(old.sections.clone(), old.skip).position(old.skip as f64),
        None => 0.0,
    };
    let now = Pace::mapped(new.sections.clone(), new.skip).position(new.skip as f64);
    (new, was, now)
}

pub(super) fn on_grid(exact: f64, den: i64) -> (i64, f64) {
    let units = (exact * den as f64).round() as i64;
    (
        units.div_euclid(den),
        units.rem_euclid(den) as f64 / den as f64,
    )
}

pub(super) fn exact_parts(exact: f64, den: i64) -> (i64, f64) {
    let (whole, rest) = on_grid(exact, den);
    if (whole as f64 + rest - exact).abs() <= vidcut_project::pace::TIME_EPS {
        (whole, rest)
    } else {
        vidcut_project::pace::split_source_pos(exact)
    }
}

pub(super) fn to_rate(p: &Project, t: &mut otio::Imported, ids: &MediaIds, keep: bool) {
    let pool: HashMap<MediaId, &Media> = p.media.iter().map(|m| (m.id, m)).collect();
    let (from, to) = (t.fps, p.fps());
    let scaled = vidcut_project::conform::Rates::new(from, to).filter(|_| !keep);
    let keep = keep && from != to;
    let ratio = to.as_f64() / from.as_f64();
    let pictures = scaled.map_or_else(HashMap::new, |r| {
        vidcut_project::conform::pictures(t.clips.iter().map(|c| c.clip.view()), r)
    });
    for c in &mut t.clips {
        let m = match c.is_block() {
            true => None,
            false => pool.get(&ids[&media_key(c)]).copied(),
        };
        let tc = match (m, c.counted) {
            (Some(m), otio::Counted::ByTimecode) if m.sequence.is_none() => m.timecode_at(from),
            (Some(m), otio::Counted::ByTimecode) => m.skipped_at(from),
            (Some(m), otio::Counted::InFile { skipped }) => m.skipped_at(from) - skipped,
            _ => 0.0,
        };
        c.counted = otio::Counted::InItem;
        let clip = &mut c.clip;
        if let Some(m) = m {
            clip.source = ClipSource::Media(m.id);
        }
        let origin = clip.content_at(clip.start);
        let den = m.map_or(1, |m| {
            let at = if keep { to } else { from };
            at.over(m.rate(at)).den()
        });
        let plays = c.compound.is_some() || m.is_some_and(|m| !m.is_still());
        let scale = if keep && plays { ratio } else { 1.0 };
        let marked = |frame: i64| ((frame as f64 - tc) * scale).round() as i64;
        for k in &mut c.markers {
            let end = marked(k.at + k.duration);
            k.at = marked(k.at).max(0);
            k.duration = (end - k.at).max(1);
        }
        if keep && plays {
            let (speed, was, now) = faster(clip.speed.as_ref(), ratio);
            let exact = (clip.source_pos() - was - tc) * ratio + now;
            let (whole, rest) = exact_parts(exact, den);
            (clip.source_in, clip.phase) = (whole, rest);
            clip.speed = (speed.scalar() != Some(1.0)).then_some(speed);
        } else {
            let exact = clip.source_in as f64 + clip.phase - tc;
            (clip.source_in, clip.phase) = exact_parts(exact, den);
        }
        let by = clip.content_at(clip.start) - origin;
        if by != 0 {
            clip.renumber(&Moved(by));
        }
        if let Some(r) = scaled {
            vidcut_project::conform::clip(p, clip, r, &pictures);
            for k in &mut c.markers {
                vidcut_project::conform::on_clip(&mut k.at, &mut k.duration, r);
            }
        }
        if let Some(ic) = c.compound.as_mut() {
            let play = vidcut_project::pace::ClipPlay::new(
                clip.source_in,
                clip.phase,
                clip.pace(),
                ic.fps.over(to),
            );
            let (_, hi) = play.shown_range(clip.duration, None);
            ic.frames = ic.frames.max(hi);
        }
    }
    if let Some(r) = scaled {
        for x in &mut t.transitions {
            (x.before, x.after) = (r.frame(x.before), r.frame(x.after));
            vidcut_project::transitions::scale_curve(&mut x.kind, |f| r.frame(f), ratio);
        }
        t.markers
            .iter_mut()
            .for_each(|k| vidcut_project::conform::marked(&mut k.at, &mut k.duration, r));
        for track in &mut t.tracks {
            track.automation.retimed(|f| r.frame(f));
        }
    }
    t.fps = to;
}

pub(super) fn reach(most: i64, ok: impl Fn(i64) -> bool) -> i64 {
    let (mut low, mut high) = (0, most.max(0));
    while low < high {
        let mid = (low + high + 1) / 2;
        if ok(mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}

pub(super) fn fit_frames(hi: i64, host_fps: Rational, own_fps: Rational) -> i64 {
    let mut f = rescale(hi, host_fps, own_fps);
    if own_fps != host_fps && rescale(f, own_fps, host_fps) < hi {
        f += 1;
    }
    f
}

fn kept_or_new(k: lookup::NewMarker, keep: bool) -> lookup::NewMarker {
    lookup::NewMarker {
        kept: k.kept.filter(|_| keep),
        ..k
    }
}

fn with_new_marker_ids(p: &mut Project, markers: &[Marker]) -> Vec<Marker> {
    let new = |k: &Marker| Marker {
        id: p.alloc_marker_id(),
        ..k.clone()
    };
    markers.iter().map(new).collect()
}

pub(super) fn register_imported_compound(
    p: &mut Project,
    c: &otio::ImportedClip,
    ic: &otio::ImportedCompound,
    hi: i64,
    keep_ids: bool,
    joined: &mut Joined,
) -> TimelineId {
    let need = fit_frames(hi, p.fps(), ic.fps);
    let frames = ic.frames.max(need);
    let known = (ic.own.as_ref())
        .map(|k| k.id)
        .filter(|&id| keep_ids && p.played(id).is_some())
        .or_else(|| joined.compounds.get(&ic.sequence_id).copied());
    if let Some(id) = known {
        if let Some(k) = p.compound_mut(id) {
            k.frames = k.frames.max(frames);
        }
        return id;
    }
    let id = p.alloc_compound_id();
    let markers = with_new_marker_ids(p, ic.own.as_ref().map_or(&[], |own| &own.sheet.markers));
    let made = match &ic.own {
        Some(own) => Compound {
            id,
            bin: match own.removed {
                true => String::new(),
                false => joined.bin_for(p, &own.bin),
            },
            frames: own.frames.max(need),
            sheet: Sheet {
                tracks: vidcut_project::model::Tracks::default(),
                markers: markers.into(),
                ..own.sheet.clone()
            },
            kept_otio: Some(ic.stack.clone()),
            kept: Some(ic.kept.clone()),
            ..own.clone()
        },
        None => Compound {
            id,
            name: ic.name(c).to_string(),
            bin: String::new(),
            removed: true,
            sequence_id: ic.sequence_id.clone(),
            frames,
            sheet: Sheet::new(ic.fps, false, 0, vidcut_project::model::Tracks::default()),
            kept_otio: Some(ic.stack.clone()),
            kept: Some(ic.kept.clone()),
            multicam: false,
            multicam_audio: Default::default(),
        },
    };
    p.compounds.push(made);
    if let (Some(own), Some(from)) = (&ic.own, joined.from)
        && let Some(t) = from.timelines.iter().find(|t| t.id == own.id)
    {
        joined.nested.insert(id, t);
    }
    joined.compounds.insert(ic.sequence_id.clone(), id);
    id
}

#[derive(Debug, Default)]
pub(super) struct Joined<'a> {
    from: Option<&'a Project>,
    bin: String,
    media: HashMap<MediaId, MediaId>,
    groups: HashMap<ColorGroupId, ColorGroupId>,
    compounds: HashMap<String, TimelineId>,
    nested: HashMap<TimelineId, &'a Timeline>,
    strips: Strips<String>,
    clips: HashMap<ClipId, ClipId>,
    unshared: bool,
    lost: BTreeSet<&'static str>,
    others: Vec<(String, String)>,
}

impl<'a> Joined<'a> {
    pub(super) fn pool(
        p: &mut Project,
        sheet_id: &SheetId,
        from: &'a Project,
        wanted: &HashSet<MediaId>,
        bin: String,
        (calc, dirs): (&mut CalcCtx<'_>, &[PathBuf]),
    ) -> Ask<Self> {
        let settings = calc.settings;
        let mut joined = Self {
            from: Some(from),
            bin,
            ..Self::default()
        };
        let mut files = PoolFiles::of(p);
        calc.present_all(from.media.iter().filter(|m| wanted.contains(&m.id)))?;
        let name = |m: &Media| m.path.file_name().map(OsStr::to_os_string);
        let mut names: HashSet<OsString> = HashSet::new();
        for m in from.media.iter().filter(|m| wanted.contains(&m.id)) {
            if !calc.is_present(m)?
                && let Some(n) = name(m)
            {
                names.insert(n);
            }
        }
        let named = match names.is_empty() {
            true => HashMap::new(),
            false => calc.find_files(dirs, &names)?,
        };
        for m in from.media.iter().filter(|m| wanted.contains(&m.id)) {
            let matte = (m.matte.as_ref()).map(|x| vidcut_project::model::Matte {
                of: x.of.and_then(|of| joined.media.get(&of).copied()),
            });
            let near = if !calc.is_present(m)?
                && let Some(paths) = name(m).and_then(|n| named.get(&n))
            {
                best_match(calc, m, paths)?
            } else {
                None
            };
            let path = (near.as_ref()).map_or_else(|| m.path.clone(), |(x, _)| x.path.clone());
            let same = match m.subclip {
                Some(s) => p
                    .media
                    .iter()
                    .find(|x| x.path == path && x.subclip.is_some_and(|own| own.same_part(s))),
                None => files.find(p, (&path, &m.sequence), matte.as_ref()),
            };
            let same = same.map(|x| (x.id, x.removed));
            let id = match same {
                Some((id, removed)) => {
                    if removed && !m.removed {
                        let bin = joined.bin_for(p, &m.bin);
                        let x = p.media.get_mut(id).expect("found");
                        (x.removed, x.bin) = (false, bin);
                    }
                    id
                }
                None => {
                    let bin = joined.bin_for(p, &m.bin);
                    first_video_sets_format(p, near.as_ref().map_or(&m.info, |(x, _)| &x.info));
                    let id = p.alloc_media_id();
                    let markers = (m.markers.iter())
                        .map(|k| Marker {
                            id: p.alloc_marker_id(),
                            ..k.clone()
                        })
                        .collect();
                    let no = p.media.push(Media {
                        id,
                        path,
                        markers,
                        bin,
                        proxy: None,
                        matte,
                        remote_versions: Vec::new(),
                        ..m.clone()
                    });
                    if let Some((found, other)) = near {
                        replace_file(
                            p,
                            sheet_id,
                            calc,
                            settings,
                            id,
                            found,
                            other.is_none(),
                            false,
                        )?;
                        joined.others.extend(other.map(|why| (m.name.clone(), why)));
                    }
                    files.note(p, no);
                    id
                }
            };
            joined.media.insert(m.id, id);
        }
        for m in from.media.iter().filter(|m| wanted.contains(&m.id)) {
            let mut versions = m.remote_versions.clone();
            for g in versions
                .iter_mut()
                .filter_map(|v| v.raw_mut().grade.as_mut())
            {
                joined.grade(g);
            }
            let x = p.media.get_mut(joined.media[&m.id]).expect("joined");
            if x.remote_versions.is_empty() {
                x.remote_versions = versions;
            }
        }
        Ok(joined)
    }

    pub(super) fn kept(p: &Project) -> Self {
        let removed = p.compounds.iter().filter(|k| k.removed);
        Self {
            compounds: removed.map(|k| (k.sequence_id.clone(), k.id)).collect(),
            ..Self::default()
        }
    }

    fn file(&self, c: &otio::ImportedClip) -> Option<&MediaId> {
        self.media.get(&own_file(self.from?, c)?.id)
    }

    fn bin_for(&self, p: &mut Project, own: &str) -> String {
        let bin = [self.bin.as_str(), own]
            .into_iter()
            .filter(|b| !b.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        match ops::add_bin(p, &bin) {
            Ok(()) => bin,
            Err(_) => String::new(),
        }
    }

    fn grade(&mut self, g: &mut Grade) {
        g.visit_nodes_mut(&mut |d| {
            self.unshared |= d.shared.take().is_some();
            if let GradeTool::Matte(m) = &mut d.tool {
                let held = self
                    .from
                    .is_none_or(|p| m.media.and_then(|id| p.media(id)).is_some());
                let file = m.media.and_then(|id| self.media.get(&id).copied());
                if held && file.is_none() && m.media.is_some() {
                    self.lost.insert("mattes of grades");
                }
                m.media = file;
            }
        });
    }

    fn group(&mut self, p: &mut Project, id: ColorGroupId) -> Option<ColorGroupId> {
        if let Some(made) = self.groups.get(&id) {
            return Some(*made);
        }
        let mut g = self.from?.color_group(id)?.clone();
        g.id = p.alloc_color_group_id();
        g.grades_mut().for_each(|g| self.grade(g.raw_mut()));
        self.groups.insert(id, g.id);
        let made = g.id;
        p.color_groups.push(g);
        Some(made)
    }

    fn clip(&mut self, p: &mut Project, c: &mut Clip) {
        c.rendered = false;
        if let Some(id) = c.color_group.take() {
            c.color_group = self.group(p, id);
            if c.color_group.is_none() {
                self.lost.insert("color groups");
            }
        }
        c.grades_mut().for_each(|g| self.grade(g));
        let mut known = true;
        for s in (c.takes.iter_mut())
            .flat_map(|t| &mut t.list)
            .filter_map(|t| t.source.as_mut())
        {
            match s.media.and_then(|id| self.media.get(&id)) {
                Some(&id) => s.media = Some(id),
                None => known = false,
            }
        }
        if !known {
            c.takes = None;
            self.lost.insert("takes of some clips");
        }
        if let Some(v) = c.versions.take() {
            let live = c.picture.as_ref().and_then(|x| x.grade.as_ref());
            c.versions = Some(ops::grade_versions::imported(p, c.media(), v, live));
        }
    }

    fn notes(&self) -> Vec<String> {
        let lost: Vec<&str> = self.lost.iter().copied().collect();
        let unshared = "shared nodes came in as plain nodes with the same settings";
        (self.unshared.then(|| unshared.to_string()).into_iter())
            .chain((!lost.is_empty()).then(|| format!("left out: {}", lost.join(", "))))
            .chain((self.others.iter()).map(|(name, why)| {
                format!("{name} was found by its name, but it is another file: {why}")
            }))
            .collect()
    }

    fn left_out(&self) -> Option<String> {
        let source = self.from?;
        let t = source.timeline()?;
        let parts = [
            (
                "subtitles",
                source
                    .subtitles(&source.open_sheet())
                    .iter()
                    .any(|t| !t.cues.is_empty()),
            ),
            ("timeline grade", t.grade.is_some()),
            (
                "mixer settings",
                self.strips.0.is_some() || self.strips.1.is_some() || !t.vcas.is_empty(),
            ),
            ("offline reference", t.offline_ref.is_some()),
        ];
        let names: Vec<&str> = (parts.into_iter()).filter(|x| x.1).map(|x| x.0).collect();
        (!names.is_empty()).then(|| {
            format!(
                "left out, as they belong to the whole timeline of the file: {}",
                names.join(", ")
            )
        })
    }

    fn dress(
        &mut self,
        p: &mut Project,
        (id, named): (TimelineId, Strips<String>),
        source: &Timeline,
        (from, to): (Rational, Rational),
    ) {
        let Timeline {
            id: _,
            name: _,
            bin: _,
            own: _,
            mut grade,
            render,
            mut clip_filter,
            buses: _,
            monitor: _,
            vcas,
            automation,
            nested_end: _,
            offline_ref,
            sheet: _,
            subtitles: _,
        } = source.clone();
        if let Some(g) = grade.as_mut() {
            self.grade(g);
        }
        let grade = grade.filter(|g| !g.is_usual(p.frame_size()));
        if let ClipFilter::Grouped { group } = clip_filter {
            clip_filter = match self.group(p, group) {
                Some(group) => ClipFilter::Grouped { group },
                None => ClipFilter::All,
            };
        }
        let offline_ref = offline_ref.and_then(|mut r| {
            r.media = *self.media.get(&r.media)?;
            r.offset = rescale(r.offset, from, to);
            Some(r)
        });
        if let Some(t) = p.timelines.iter_mut().find(|t| t.id == id) {
            (t.grade, t.render, t.clip_filter) = (grade, render, clip_filter);
            t.vcas = vcas;
            t.keep_strips(named);
            (t.automation, t.offline_ref) = (automation, offline_ref);
        }
    }

    fn timeline(
        &mut self,
        p: &mut Project,
        sheet_id: &SheetId,
        from: Rational,
        replace: bool,
        warnings: &mut Vec<String>,
    ) {
        let (Some(source), Some(id)) = (self.from, p.recent.first().copied()) else {
            return;
        };
        let Some(open) = source.timeline() else {
            return;
        };
        let to = p.fps();
        self.dress(p, (id, self.strips.clone()), open, (from, to));
        let shown = &source.open_sheet();
        *p.marks_mut(sheet_id) = source.marks(shown).clone();
        if !source.subtitles(shown).is_empty() {
            if replace || p.subtitles(sheet_id).iter().all(|t| t.cues.is_empty()) {
                let renamed = with_new_ids(p, source.subtitles(shown));
                if let Ok(tracks) = p.subtitles_mut(sheet_id) {
                    *tracks = renamed;
                }
            } else {
                warnings.push("the subtitles of the file were left out".into());
            }
        }
        let (theirs, ours) = (source.flat_settings(), p.flat_settings());
        let shape = |s: &vidcut_project::model::Settings| TimelineSettings {
            fps: ours.fps,
            drop_frame: ours.drop_frame,
            ..TimelineSettings::of(s)
        };
        if shape(&theirs) != shape(&ours) {
            warnings.push(format!(
                "the timeline of the file is {}x{} with its own settings; here it follows this \
                 project's",
                theirs.width, theirs.height
            ));
        }
    }

    fn filter(&self, t: &mut Timeline) {
        if let ClipFilter::Selected { clips } = &mut t.clip_filter {
            clips.retain_mut(|id| self.clips.get(id).map(|new| *id = *new).is_some());
        }
    }

    fn nested(&mut self, p: &mut Project, adopted: &BTreeMap<TimelineId, TimelineId>) {
        let Some(from) = self.from else {
            return;
        };
        for (&cid, &id) in adopted {
            let Some(source) = self.nested.get(&cid).copied() else {
                continue;
            };
            let usual = TimelineSettings::of(&p.settings);
            let own = source.format(&from.settings);
            let named = source.write_strips(&source.sheet.tracks);
            self.dress(p, (id, named), source, (own.fps, own.fps));
            let subtitles = with_new_ids(p, &source.subtitles);
            if let Some(t) = p.timelines.iter_mut().find(|t| t.id == id) {
                t.set_own((own != usual).then_some(own), &p.settings);
                t.subtitles = subtitles;
                self.filter(t);
            }
        }
    }
}

fn with_new_ids(p: &mut Project, tracks: &[SubtitleTrack]) -> Subtitles {
    let mut tracks: Subtitles = tracks.iter().cloned().collect();
    for t in tracks.iter_mut() {
        t.id = p.alloc_subtitle_track_id();
        for c in &mut t.cues {
            c.id = p.alloc_cue_id();
        }
    }
    tracks
}

fn imported_sound(info: &MediaInfo, c: &otio::ImportedClip) -> (u32, Vec<u32>) {
    let streams = info.audio.len() as u32;
    let fits = |stream: u32, ch: &u32| *ch < u32::from(info.stream_channels(stream));
    if let Some(a) = (c.clip.audio.as_ref()).filter(|a| c.own && a.stream < streams) {
        let channels = a.channels.iter().copied().filter(|ch| fits(a.stream, ch));
        return (a.stream, channels.collect());
    }
    let found: Vec<(u32, u32)> = c
        .sources
        .iter()
        .filter_map(|&(track, ch)| info.of_sound_track(track as usize, ch))
        .collect();
    let Some(&(stream, _)) = found.first() else {
        return (0, Vec::new());
    };
    let channels: Vec<u32> = found
        .iter()
        .filter(|&&(s, _)| s == stream)
        .map(|&(_, ch)| ch)
        .collect();
    let all = (0..u32::from(info.stream_channels(stream))).collect::<Vec<_>>();
    match channels == all {
        true => (stream, Vec::new()),
        false => (stream, channels),
    }
}

fn fit_media(
    p: &Project,
    c: &otio::ImportedClip,
    clip: &mut Timed,
    warnings: &mut Vec<String>,
) -> bool {
    let m = p.clip_media(clip).expect("in the pool");
    let frames = p.media_limit(m);
    let label = clip.name.clone().unwrap_or_else(|| m.name.clone());
    if clip.video && m.info.video.is_none() {
        warnings.push(format!("{label}: {} has no video; left out", m.name));
        return false;
    }
    let still = m.is_still();
    let duration = if still {
        let whole = clip.duration;
        let d = whole.min(frames);
        if d < whole {
            warnings.push(format!(
                "{label}: {} frame(s) past the end of {} were left out",
                whole - d.max(0),
                m.name
            ));
        }
        d
    } else {
        let (_, limit) = p.media_limit_at(m, p.fps());
        let whole = clip.duration;
        let play = vidcut_project::pace::ClipPlay::heard_of(p, clip);
        let head = (0..whole)
            .find(|&k| play.frame_overlaps(k, limit))
            .unwrap_or(whole);
        if head > 0 {
            let side = match play.frame_pos(0) < 0.0 {
                true => "before the start",
                false => "past the end",
            };
            warnings.push(format!(
                "{label}: {head} frame(s) {side} of {} were left out",
                m.name
            ));
            clip.move_head(head);
        }
        if clip.duration < 1 {
            return false;
        }
        let whole = clip.duration;
        let play = vidcut_project::pace::ClipPlay::heard_of(p, clip);
        let d = if play.pace.map.len() == 1 {
            reach(whole, |d| d < 1 || play.frame_overlaps(d - 1, limit))
        } else {
            (0..whole)
                .find(|&k| !play.frame_overlaps(k, limit))
                .unwrap_or(whole)
        };
        if d < whole {
            let side = match play.frame_pos(d) < 0.0 {
                true => "before the start",
                false => "past the end",
            };
            warnings.push(format!(
                "{label}: {} frame(s) {side} of {} were left out",
                whole - d.max(0),
                m.name
            ));
        }
        d
    };
    clip.duration = duration;
    if duration < 1 {
        return false;
    }
    if m.info.audio.is_empty() {
        clip.audio = None;
    }
    if let Some(a) = clip.audio.as_mut() {
        (a.stream, a.channels) = imported_sound(&m.info, c);
    }
    if !clip.video && clip.audio.is_none() {
        warnings.push(format!("{label}: {} has no audio; left out", m.name));
        return false;
    }
    let usual = [m.name.as_str(), c.media.file_name.as_str()];
    if !c.named {
        clip.name.take_if(|n| usual.contains(&n.as_str()));
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub(super) fn place_imported(
    p: &mut Project,
    sheet_id: &SheetId,
    t: &otio::Imported,
    offset: i64,
    keep_ids: bool,
    calc: &CalcCtx<'_>,
    joined: &mut Joined,
    warnings: &mut Vec<String>,
) -> Ask<(Vec<ClipId>, Vec<MarkerId>)> {
    let mut taken: HashSet<TransitionId> = HashSet::new();
    let mut taken_clips: HashSet<ClipId> = HashSet::new();
    if keep_ids {
        for t in p.tracks(sheet_id) {
            taken_clips.extend(t.every_clip().map(|c| c.id));
            taken.extend(t.transitions.iter().map(|x| x.id));
        }
    }
    let mut placed: HashSet<&str> = HashSet::new();
    debug_assert_eq!(t.fps, p.fps(), "converted first (at_project_rate)");

    let mut clips = Vec::new();
    let mut loose = Vec::new();
    let mut made: HashMap<usize, (ClipId, &str)> = HashMap::new();
    let mut links = ops::linked::Relink::new(p, sheet_id);
    for c in &t.clips {
        let mut clip = c.clip.clone();
        clip.start += offset;
        clip.linked_at = clip.linked_at.map(|x| x + offset);
        let fits = match c.is_block() {
            true => clip.duration > 0,
            false => fit_media(p, c, &mut clip, warnings),
        };
        if !fits {
            continue;
        }
        clip.id = match keep_ids && c.own && taken_clips.insert(clip.id) {
            true => clip.id,
            false => p.alloc_clip_id(),
        };
        if c.own {
            (joined.clips).insert(c.clip.id, clip.id);
        } else {
            loose.push(clip.id);
        }
        clip.link = c.link.map(|l| links.of(l));
        clip.linked_at = clip.link.and(clip.linked_at);
        let shown = clip.shown_color(p.clip_media(&clip));
        if c.color.as_deref() != shown {
            clip.color.clone_from(&c.color);
        }
        let markers = (c.markers.iter().cloned())
            .map(|k| kept_or_new(k, keep_ids))
            .collect();
        clip.markers = ops::build_markers(p, sheet_id, markers)?;
        let read = match c.title_from.as_ref() {
            Some(kept) => calc.parse_editor_title(kept, p.height())?,
            None => None,
        };
        if let (Some(read), Some(title)) = (read, clip.title_mut()) {
            *title = otio::title_with_keys_of(read, title);
        }
        if !keep_ids {
            joined.clip(p, &mut clip);
        }
        let size = p.frame_size();
        clip.picture =
            (clip.picture.take()).and_then(|x| ops::picture::ungraded_usual(x.into_inner(), size));
        if !clip.takes_speed() {
            clip.speed = None;
        }
        if let Some(ic) = c.compound.as_ref() {
            let hi = clip.shown().1;
            let id = register_imported_compound(p, c, ic, hi, keep_ids, joined);
            let usual = p.played(id).map(|k| k.name());
            if !c.named {
                clip.name.take_if(|n| Some(n.as_str()) == usual);
            }
            let angle = clip.angle();
            clip.source = ClipSource::Timeline { id, angle };
        }
        clips.push(clip.id);
        made.insert(c.key, (clip.id, &c.track));
        put_imported(p, sheet_id, &c.track, c, clip)?;
        placed.insert(&c.track);
    }
    for id in &placed {
        if let Some(at) = TrackSlot::parse(id)
            .ok()
            .and_then(|slot| p.tracks(sheet_id).index_of_slot(slot))
        {
            let mut track = p.tracks_mut(sheet_id).track_mut(at);
            for k in 0..=track.layers.len() {
                track.row(k).sort();
            }
        }
    }
    ops::linked::link_blocks(p, sheet_id, &loose);
    ops::motion::remap_follows(p, sheet_id, &clips, false, &joined.clips);
    if !t.has_audio_tracks {
        let pictures: Vec<ClipId> = clips
            .iter()
            .copied()
            .filter(|&id| {
                p.find_clip(sheet_id, id).is_some_and(|(ti, ci)| {
                    let c = &p.tracks(sheet_id).at(ti).clips[ci];
                    c.video && !c.is_block()
                })
            })
            .collect();
        let sounds =
            ops::linked::with_sound(p, sheet_id, pictures.clone(), &ops::Source::default())?;
        clips.extend(sounds.into_iter().skip(pictures.len()));
    }
    for x in &t.transitions {
        let side = |k: Option<usize>| match k {
            None => Some(None),
            Some(k) => made.get(&k).map(Some),
        };
        let (Some(from), Some(to)) = (side(x.from), side(x.to)) else {
            continue;
        };
        let track = match (from, to) {
            (Some(f), Some(g)) if f.1 != g.1 => continue,
            (_, Some(g)) => g.1,
            (Some(f), None) => f.1,
            (None, None) => continue,
        };
        let id = match x.id.filter(|id| keep_ids && taken.insert(*id)) {
            Some(id) => id,
            None => p.alloc_transition_id(),
        };
        let at = TrackSlot::parse(track)
            .ok()
            .and_then(|slot| p.tracks(sheet_id).index_of_slot(slot))
            .expect("made above");
        p.tracks_mut(sheet_id)
            .head_mut(at)
            .transitions
            .push(Transition {
                id,
                from: from.map(|f| f.0),
                to: to.map(|g| g.0),
                before: x.before,
                after: x.after,
                kind: x.kind.clone(),
                name: x.name.clone(),
                kept_otio: x.kept_otio.clone(),
            });
    }
    let dropped = vidcut_project::transitions::prune(p, sheet_id);
    if dropped > 0 {
        warnings.push(vidcut_project::transitions::dropped(dropped));
    }
    let markers = (t.markers.iter().cloned())
        .map(|mut k| {
            k.at += offset;
            kept_or_new(k, keep_ids)
        })
        .collect();
    let markers = ops::add_markers(p, sheet_id, markers)?;
    Ok((clips, markers))
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Lookup<'a> {
    pub(super) base: Option<&'a Path>,
    pub(super) dirs: &'a [PathBuf],
    pub(super) played: &'a [MediaId],
}

#[allow(clippy::too_many_arguments)]
pub(super) fn nested_media(
    p: &mut Project,
    sheet_id: &SheetId,
    clips: &[otio::ImportedClip],
    calc: &CalcCtx<'_>,
    at: Lookup,
    joined: &Joined,
) -> Ask<MediaIds> {
    let among: Vec<&Media> = (at.played.iter()).filter_map(|&id| p.media(id)).collect();
    let mut ids: MediaIds = clips
        .iter()
        .filter(|c| !c.is_block())
        .filter_map(|c| {
            let known = joined.file(c).cloned();
            let id = known.or_else(|| Some(otio::same_media(&c.media, &among)?.id))?;
            Some((media_key(c), id))
        })
        .collect();
    let others = clips.iter().filter(|c| !ids.contains_key(&media_key(c)));
    let (found, _) = find_media(p, sheet_id, others, calc, at.dirs, false)?;
    ids.extend(found);
    Ok(ids)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn unpack_compound(
    p: &mut Project,
    sheet_id: &SheetId,
    cid: TimelineId,
    calc: &CalcCtx<'_>,
    at: Lookup,
    depth: usize,
    joined: &mut Joined,
    warnings: &mut Vec<String>,
) -> Ask<()> {
    let Some(k) = p.compound(cid).cloned() else {
        return Ok(());
    };
    if !k.sheet.tracks.is_empty() {
        return Ok(());
    }
    let Some(kept) = k.kept_otio.as_ref() else {
        return Ok(());
    };
    let mut t = calc.parse_compound_stack(kept, None, at.base, k.sheet.fps)??;
    if t.clips.is_empty() {
        return Ok(());
    }
    let ids = nested_media(p, sheet_id, &t.clips, calc, at, joined)?;
    let mut inner = Project::new(vidcut_project::model::Settings {
        fps: k.sheet.fps,
        drop_frame: k.sheet.counts_drop_frame(),
        ..p.flat_settings()
    });
    inner.media = std::mem::take(&mut p.media);
    inner.compounds = std::mem::take(&mut p.compounds);
    inner.next_id = p.next_id.clone();
    inner.draft.tracks = Tracks::from(vec![Track::new(inner.alloc_track_id(), TrackKind::Video)]);
    at_project_rate(&inner, &mut t, &ids);
    let nested = joined.nested.get(&cid).copied();
    if nested.is_none() {
        for s in &mut t.tracks {
            s.automation = Default::default();
            s.automation_armed = false;
        }
    }
    let routes = match nested {
        Some(t) => Routes::of(t.buses.as_deref(), &t.vcas),
        None => Routes::of(None, &[]),
    };
    inner.bins = std::mem::take(&mut p.bins);
    inner.color_groups = std::mem::take(&mut p.color_groups);
    let into = inner.open_sheet();
    let ready = add_tracks(&mut inner, &into, &t, Some(routes))
        .map_err(Missing::from)
        .and_then(|()| place_imported(&mut inner, &into, &t, 0, false, calc, joined, warnings));
    if !k.multicam {
        let written = |id: &str| t.own && t.tracks.iter().any(|x| x.id == id);
        ops::retain_tracks(&mut inner, &into, |tr| {
            tr.has_clips() || written(&tr.place())
        });
    }
    p.media = std::mem::take(&mut inner.media);
    p.compounds = std::mem::take(&mut inner.compounds);
    p.bins = std::mem::take(&mut inner.bins);
    p.color_groups = std::mem::take(&mut inner.color_groups);
    p.next_id = std::mem::take(&mut inner.next_id);
    ready?;
    let children: Vec<TimelineId> = inner
        .tracks(&inner.open_sheet())
        .every_clip()
        .filter_map(|c| c.compound())
        .collect();
    let tracks = std::mem::take(inner.tracks_mut(&inner.open_sheet()));
    let inner_end = vidcut_project::nesting::end_of(&tracks);
    if let Some(target) = p.compound_mut(cid) {
        target.sheet.tracks = tracks;
        target.frames = target.frames.max(inner_end);
        for m in inner.markers(&inner.open_sheet()) {
            let same = target.sheet.markers.iter().any(|x| {
                x.at == m.at
                    && x.duration == m.duration
                    && x.name == m.name
                    && x.color == m.color
                    && x.note == m.note
            });
            if !same {
                target.sheet.markers.push(m.clone());
            }
        }
    }
    if depth > 0 {
        let mut seen = HashSet::new();
        for child_id in children {
            if seen.insert(child_id) {
                match unpack_compound(p, sheet_id, child_id, calc, at, depth - 1, joined, warnings)
                {
                    Ok(()) => {}
                    Err(Missing::Need(n)) => return Err(Missing::Need(n)),
                    Err(Missing::Err(e)) => {
                        let label = p
                            .played(child_id)
                            .map(|ck| ck.name().to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| child_id.to_string());
                        warnings.push(format!(
                            "{label}: its clips weren't found, so it plays as a gap: {}",
                            e.message
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn fill_contents(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    calc: &CalcCtx<'_>,
    at: Lookup,
    joined: &mut Joined,
    warnings: &mut Vec<String>,
) -> Ask<()> {
    let ids: HashSet<ClipId> = ids.iter().copied().collect();
    let mut seen = HashSet::new();
    let pending: Vec<(TimelineId, String)> = p
        .tracks(sheet_id)
        .every_clip()
        .filter(|c| ids.contains(&c.id))
        .filter_map(|c| {
            let cid = c.compound()?;
            let k = p.compound(cid)?;
            (k.sheet.tracks.is_empty() && k.kept_otio.is_some() && seen.insert(cid))
                .then(|| (cid, p.clip_name(&c).unwrap_or_else(|| c.id.to_string())))
        })
        .collect();
    for (cid, label) in pending {
        match unpack_compound(p, sheet_id, cid, calc, at, 8, joined, warnings) {
            Ok(()) => {}
            Err(Missing::Need(n)) => return Err(Missing::Need(n)),
            Err(Missing::Err(e)) => {
                warnings.push(format!(
                    "{label}: its clips weren't found, so it plays as a gap: {}",
                    e.message
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn automation_pick(
    p: &Project,
    sheet_id: &SheetId,
    playhead: Option<i64>,
    at: Option<&OneOrMany<TimeSpec>>,
    range: Option<&vidcut_project::time::RangeSpec>,
) -> Result<ops::automation::Pick> {
    match (at, range) {
        (Some(_), Some(_)) => Err(Error::usage("give `at` or `range`, not both")),
        (None, Some(r)) => Ok(ops::automation::Pick::Range(
            ctx(p, sheet_id, playhead).range(r)?,
        )),
        (Some(a), None) => {
            let mut frames = (a.to_vec().iter())
                .map(|t| resolve(p, sheet_id, t, playhead))
                .collect::<Result<Vec<_>>>()?;
            frames.sort_unstable();
            frames.dedup();
            Ok(ops::automation::Pick::At(frames))
        }
        (None, None) => Ok(ops::automation::Pick::All),
    }
}

pub(super) fn marked_span(
    p: &Project,
    sheet_id: &SheetId,
    playhead: Option<i64>,
    range: Option<&vidcut_project::time::RangeSpec>,
) -> Result<(i64, i64)> {
    match range {
        Some(range) => Ok(ctx(p, sheet_id, playhead).range(range)?),
        None => match (p.marks(sheet_id).mark_in, p.marks(sheet_id).mark_out) {
            (None, None) => Err(Error::usage("set In or Out, or give `range`")),
            (a, b) => Ok((a.unwrap_or(0), b.unwrap_or(p.end(sheet_id)))),
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn decompose(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    calc: &CalcCtx<'_>,
    (at, import): (Lookup, bool),
    joined: &mut Joined,
    warnings: &mut Vec<String>,
) -> Ask<Vec<ClipId>> {
    let (ti, ci) = p
        .find_clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    if p.tracks(sheet_id).at(ti).locked && !import {
        return Err(Error::invalid(format!(
            "track {} is locked",
            p.tracks(sheet_id).at(ti).place()
        ))
        .into());
    }
    let cid = p.tracks(sheet_id).at(ti).clips[ci]
        .compound()
        .ok_or_else(|| Error::invalid(format!("{id} isn't a compound clip")))?;
    if !import {
        for pid in ops::compound::block_of(p, sheet_id, id) {
            if let Some((pi, _)) = p.find_clip(sheet_id, pid)
                && p.tracks(sheet_id).at(pi).locked
            {
                return Err(Error::invalid(format!(
                    "track {} is locked",
                    p.tracks(sheet_id).at(pi).place()
                ))
                .into());
            }
        }
    }
    if p.compound(cid)
        .is_some_and(|k| k.sheet.tracks.is_empty() && k.kept_otio.is_some())
    {
        unpack_compound(p, sheet_id, cid, calc, at, 8, joined, warnings)?;
    }
    let (block, made) =
        ops::compound::unnest(p, sheet_id, id, ops::compound::Lay::InPlace, warnings)?;
    finish_decompose(id, &block, warnings);
    Ok(made)
}

pub(super) fn finish_decompose(id: ClipId, block: &Clip, warnings: &mut Vec<String>) {
    if let Some(e) = &block.effects {
        warnings.push(format!(
            "{id}'s own effects were dropped: {}",
            e.names().join(", ")
        ));
    }
    if block.picture.as_ref().is_some_and(|x| !x.is_usual()) {
        warnings.push(format!("{id}'s own picture settings were dropped"));
    }
}

pub(super) fn import_timeline(
    p: &mut Project,
    sheet_id: &SheetId,
    import: &Import,
    calc: &mut CalcCtx<'_>,
) -> Ask<vidcut_commands::TimelineImportAnswer> {
    let Import {
        path,
        doc,
        mode,
        bin: timeline_bin,
        name: new_name,
        search,
        unpack,
        write,
        flatten,
        adopt_rate,
    } = *import;
    if mode == ImportMode::New && !ops::has_bin(p, timeline_bin) {
        return Err(
            Error::not_found(format!("no bin {timeline_bin:?}; add it with bins.add")).into(),
        );
    }
    if flatten && mode == ImportMode::Compound {
        return Err(
            Error::usage("flatten decomposes compound clips: it can't import as one").into(),
        );
    }
    let (text, file) = match (path, doc) {
        (Some(path), None) => {
            let file = calc.open_timeline(path, unpack, write)??;
            let text = file.text.clone();
            (text, Some(file))
        }
        (None, Some(doc)) => {
            let text = serde_json::to_string(doc).map_err(|e| Error::usage(e.to_string()))?;
            (text, None)
        }
        _ => {
            return Err(
                Error::usage("timeline.import needs exactly one of `path` and `otio`").into(),
            );
        }
    };
    let base = file.as_ref().map(|f| f.base.as_path());
    let prefix_err = |e: Error| match path {
        Some(p) if !e.message.starts_with(&p.display().to_string()) => {
            Error::new(e.code, format!("{}: {}", p.display(), e.message))
        }
        _ => e,
    };
    let mut t = calc.parse_otio(&text, base, None)?.map_err(prefix_err)?;
    let stem = path
        .and_then(Path::file_stem)
        .map(|s| s.to_string_lossy().into_owned());
    let name = match (t.name.as_str(), &stem) {
        ("", Some(stem)) => stem.clone(),
        (name, _) => name.to_string(),
    };
    let new_name = match (new_name.map(str::trim), &stem, t.name.trim()) {
        (Some(named), ..) => named.to_string(),
        (None, Some(stem), _) => stem.clone(),
        (None, None, "") => p.next_timeline_name(),
        (None, None, own) => own.to_string(),
    };
    if mode == ImportMode::New {
        ops::timelines::free_name(p, &new_name, None)?;
    }
    let source = t.project.take();
    let strips = std::mem::take(&mut t.strips);
    let wanted = (source.as_ref()).map(|s| wanted_media(s, &t, mode == ImportMode::Media));
    if mode == ImportMode::Compound {
        let warnings = std::mem::take(&mut t.warnings);
        t = calc
            .parse_otio(&text, base, Some(&name))?
            .map_err(prefix_err)?;
        t.warnings = warnings;
    }
    let bundle = file.as_ref().and_then(|f| f.bundle.clone());
    let pool = (source.as_ref()).is_some_and(|s| mode == ImportMode::Media && !s.media.is_empty());
    let empties = matches!(mode, ImportMode::Replace | ImportMode::New) && t.warnings.is_empty();
    if t.clips.is_empty() && !pool && !empties {
        return Err(Error::invalid(format!(
            "nothing to import: the timeline has no clips{}",
            if t.warnings.is_empty() {
                String::new()
            } else {
                format!(" ({})", t.warnings.join("; "))
            }
        ))
        .into());
    }
    let mut warnings = t.warnings.clone();
    if let Some(b) = bundle.as_ref().filter(|b| !b.unpacked) {
        warnings.push(format!(
            "the media weren't probed: a dry run doesn't unpack the bundle's {} file(s) into {}",
            b.files,
            b.folder.display()
        ));
        return Ok(vidcut_commands::TimelineImportAnswer {
            name,
            fps: t.fps,
            clips: Vec::new(),
            media: Vec::new(),
            markers: Vec::new(),
            clips_in_file: Some(t.clips.len()),
            warnings,
            bundle: bundle.map(|b| vidcut_commands::UnpackedBundleAnswer {
                folder: b.folder,
                files: b.files,
                bytes: b.bytes,
                unpacked: b.unpacked,
            }),
        });
    }

    let mut dirs = search.to_vec();
    if let Some(b) = &bundle {
        dirs.push(b.folder.clone());
    }
    let at = Lookup {
        base,
        dirs: &dirs,
        ..Lookup::default()
    };
    let bin = stem.as_deref().unwrap_or(&name).trim().replace('/', "-");
    let bin = match bin.is_empty() {
        true => "Imported".into(),
        false => bin,
    };
    let mut joined = match (&source, &wanted) {
        (Some(s), Some(wanted)) => Joined::pool(p, sheet_id, s, wanted, bin, (calc, &dirs))?,
        _ => Joined::default(),
    };
    joined.strips = strips;
    let mut ids = MediaIds::new();
    for c in t.clips.iter().filter(|c| !c.is_block()) {
        if let Some(id) = joined.file(c) {
            ids.insert(media_key(c), *id);
        }
    }
    let others = t.clips.iter().filter(|c| !ids.contains_key(&media_key(c)));
    let (found, mut media) = find_media(p, sheet_id, others, calc, &dirs, search.is_empty())?;
    ids.extend(found);
    let pooled = |id: &MediaId| p.media.iter().position(|m| m.id == *id);
    let mut moved: Vec<MediaId> = joined.media.values().copied().collect();
    moved.sort_by_key(pooled);
    for id in moved {
        if !media.contains(&id) {
            media.push(id);
        }
    }
    warnings.extend(not_found(p, &media, calc)?);
    if mode == ImportMode::Media {
        compound_media(p, sheet_id, &t, calc, at, &mut media)?;
        return Ok(vidcut_commands::TimelineImportAnswer {
            name,
            fps: p.fps(),
            clips: Vec::new(),
            media,
            markers: Vec::new(),
            clips_in_file: None,
            warnings,
            bundle: None,
        });
    }

    let kept = p.timelines.is_empty() && p.compound_path.is_empty() && mode != ImportMode::New;
    let sheet_id = &match kept {
        true => p.keep_sheet(),
        false => *sheet_id,
    };
    if mode == ImportMode::Replace {
        for track in 0..p.tracks(sheet_id).len() {
            p.tracks_mut(sheet_id)
                .track_mut(track)
                .retain_clips(|_| false);
        }
        p.markers_mut(sheet_id).clear();
        *p.marks_mut(sheet_id) = Default::default();
    }
    let made = mode == ImportMode::New;
    let sheet_id = &match made {
        true => {
            ops::compound::close_all(p)?;
            let new = p.new_timeline(new_name, timeline_bin.to_string());
            let id = SheetId::Timeline(new.id);
            p.add_timeline(new);
            id
        }
        false => *sheet_id,
    };
    let empty = !p.tracks(sheet_id).has_clips();
    if empty {
        if p.settings.auto_format
            && let Some(v) = t
                .clips
                .iter()
                .filter(|c| !c.is_block())
                .find_map(|c| p.media(ids[&media_key(c)])?.info.video.clone())
        {
            adopt_size(p, &v);
        }
        if p.compound_path.is_empty() {
            let drop = t.clips.iter().filter(|c| !c.is_block()).any(|c| {
                p.media(ids[&media_key(c)])
                    .and_then(|m| m.info.timecode)
                    .is_some_and(|tc| tc.drop_frame)
            });
            let alone = p.timelines.len() <= usize::from(made) + usize::from(kept);
            let drop = drop && t.fps.has_drop_frame();
            match p
                .timeline()
                .map(|tl| (tl.id, tl.own.is_some(), tl.sheet.drop_frame))
            {
                Some((id, true, was_drop)) => {
                    if adopt_rate {
                        let drop_frame = (was_drop && t.fps.has_drop_frame()) || drop;
                        vidcut_project::conform::retime(p, &[(id, t.fps, drop_frame)]);
                    }
                }
                _ if adopt_rate && alone => {
                    vidcut_project::conform::project(p, t.fps);
                    if drop {
                        set_drop_frame(p, true)?;
                    }
                }
                _ => {}
            }
            p.set_start_tc(t.start_tc);
            p.settings.auto_format = false;
        }
    }
    if t.fps != p.fps() {
        warnings.push(kept_frames_note(t.fps, p.fps()));
    }
    check_imported_no_cycle(p, &t.clips)?;
    let file_fps = t.fps;
    frames_kept(p, &mut t, &ids);
    let offset = if empty { 0 } else { p.end(sheet_id) };
    let fresh = empty && p.compound_path.is_empty() && mode != ImportMode::Compound;
    if fresh {
        ensure_tracks(p, sheet_id, &t)?;
        joined.timeline(
            p,
            sheet_id,
            file_fps,
            mode == ImportMode::Replace,
            &mut warnings,
        );
    } else {
        warnings.extend(joined.left_out());
    }
    add_tracks(p, sheet_id, &t, empty.then(|| Routes::open(p)))?;
    let (mut clips, markers) = place_imported(
        p,
        sheet_id,
        &t,
        offset,
        false,
        calc,
        &mut joined,
        &mut warnings,
    )?;
    if fresh {
        ops::motion::remap_follows(p, sheet_id, &[], true, &joined.clips);
        p.timeline_mut().into_iter().for_each(|t| joined.filter(t));
    }
    let mut pending = compounds_among(p, sheet_id, &clips);
    while flatten && !pending.is_empty() {
        let mut next = Vec::new();
        for id in pending {
            if p.find_clip(sheet_id, id).is_none() {
                continue;
            }
            let mut gone = vec![id];
            gone.extend(p.tied(sheet_id, id));
            let made = decompose(
                p,
                sheet_id,
                id,
                calc,
                (at, true),
                &mut joined,
                &mut warnings,
            )?;
            clips.retain(|c| !gone.contains(c));
            next.extend(compounds_among(p, sheet_id, &made));
            clips.extend(made);
        }
        pending = next;
    }
    if mode == ImportMode::Compound || flatten && compounds_among(p, sheet_id, &clips).is_empty() {
        warnings.retain(|w| !w.starts_with(otio::COMPOUNDS_KEPT));
    }
    ops::compound::check_clips_no_cycle(p, sheet_id, &clips)?;
    fill_contents(p, sheet_id, &clips, calc, at, &mut joined, &mut warnings)?;
    let adopted = ops::nested::adopted(p, timeline_bin);
    joined.nested(p, &adopted);
    warnings.extend(joined.notes());
    Ok(vidcut_commands::TimelineImportAnswer {
        name,
        fps: p.fps(),
        clips,
        media,
        markers,
        clips_in_file: None,
        warnings,
        bundle: bundle.map(|b| vidcut_commands::UnpackedBundleAnswer {
            folder: b.folder,
            files: b.files,
            bytes: b.bytes,
            unpacked: b.unpacked,
        }),
    })
}

pub(super) fn compounds_among(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<ClipId> {
    let all: HashSet<ClipId> = p
        .tracks(sheet_id)
        .every_clip()
        .filter(|c| c.compound().is_some())
        .map(|c| c.id)
        .collect();
    ids.iter().filter(|id| all.contains(id)).copied().collect()
}

pub(super) fn same_file(r: &otio::MediaRef, m: &Media) -> bool {
    r.paths.contains(&m.path) && r.sequence.is_some() == m.sequence.is_some()
}

fn own_file<'a>(from: &'a Project, c: &otio::ImportedClip) -> Option<&'a Media> {
    (from.clip_media(&c.clip)).filter(|m| c.own && same_file(&c.media, m))
}

fn wanted_media(from: &Project, t: &otio::Imported, all: bool) -> HashSet<MediaId> {
    let mut moved: HashSet<MediaId> = HashSet::new();
    let mut clips: Vec<Timed> = Vec::new();
    for c in t.clips.iter().filter(|c| c.own) {
        let mut clip = c.clip.clone();
        let own = (c.compound.as_ref()).and_then(|k| k.own.as_ref().map(|o| o.id));
        match own {
            Some(id) => {
                clip.source = ClipSource::Timeline {
                    id,
                    angle: clip.angle(),
                }
            }
            None if clip.compound().is_some() => clip.source = ClipSource::Offline,
            None => {}
        }
        if !c.is_block() && own_file(from, c).is_none() {
            moved.extend(c.clip.media());
            if clip.media().is_some() {
                clip.source = ClipSource::Offline;
            }
        }
        clips.push(clip);
    }
    let clips: Vec<&Clip> = clips.iter().map(|c| &c.clip).collect();
    let held = otio::pool_of(from, &from.open_sheet(), &clips, None);
    (from.media.iter().map(|m| m.id))
        .filter(|id| held.contains(id) || all && !moved.contains(id))
        .collect()
}

fn not_found(p: &Project, media: &[MediaId], calc: &CalcCtx<'_>) -> Ask<Option<String>> {
    calc.present_all(
        media
            .iter()
            .filter_map(|&id| p.media(id))
            .filter(|m| !m.removed),
    )?;
    let mut gone = Vec::new();
    for &id in media {
        if let Some(m) = p.media(id).filter(|m| !m.removed)
            && !calc.is_present(m)?
        {
            gone.push(m.name.as_str());
        }
    }
    Ok((!gone.is_empty()).then(|| {
        format!(
            "{} media file(s) not found: {}; pass `search` folders to look for them by name",
            gone.len(),
            gone.join(", ")
        )
    }))
}

pub(super) fn compound_media(
    p: &mut Project,
    sheet_id: &SheetId,
    t: &otio::Imported,
    calc: &CalcCtx<'_>,
    at: Lookup,
    media: &mut Vec<MediaId>,
) -> Ask<()> {
    for c in &t.clips {
        let Some(k) = &c.compound else { continue };
        let inner = calc.parse_compound_stack(&k.stack, Some(c.clip.video), at.base, k.fps)??;
        let (_, found) = find_media(p, sheet_id, &inner.clips, calc, at.dirs, false)?;
        for id in found {
            if !media.contains(&id) {
                media.push(id);
            }
        }
        compound_media(p, sheet_id, &inner, calc, at, media)?;
    }
    Ok(())
}

fn put_imported(
    p: &mut Project,
    sheet_id: &SheetId,
    track: &str,
    from: &otio::ImportedClip,
    clip: Timed,
) -> Result<()> {
    if let Some(why) = vidcut_project::values::alone(clip.view()) {
        let name = from.label();
        return Err(Error::invalid(format!(
            "clip {name:?} of the OTIO file: {why}"
        )));
    }
    let at = TrackSlot::parse(track)
        .ok()
        .and_then(|slot| p.tracks(sheet_id).index_of_slot(slot))
        .expect("made above");
    let mut t = p.tracks_mut(sheet_id).track_mut(at);
    while t.layers.len() < from.layer {
        t.insert_layer(t.layers.len(), Vec::new());
    }
    t.row(from.layer).push(clip);
    Ok(())
}

pub(super) struct Routes {
    buses: Vec<Bus>,
    vcas: Vec<Vca>,
}

impl Routes {
    fn of(buses: Option<&[Bus]>, vcas: &[Vca]) -> Self {
        Self {
            buses: buses.map_or_else(|| vec![Bus::first()], <[Bus]>::to_vec),
            vcas: vcas.to_vec(),
        }
    }

    fn open(p: &Project) -> Self {
        Self {
            buses: p.buses().into_owned(),
            vcas: p.vcas().to_vec(),
        }
    }
}

fn ensure_tracks(p: &mut Project, sheet_id: &SheetId, t: &otio::Imported) -> Result<()> {
    for s in &t.tracks {
        let slot = TrackSlot::parse(&s.id)?;
        ops::ensure_track(p, sheet_id, slot);
    }
    Ok(())
}

pub(super) fn add_tracks(
    p: &mut Project,
    sheet_id: &SheetId,
    t: &otio::Imported,
    routes: Option<Routes>,
) -> Result<()> {
    ensure_tracks(p, sheet_id, t)?;
    if let Some(Routes { buses, vcas }) = routes {
        for s in &t.tracks {
            let tracks = p.tracks(sheet_id);
            let Some(at) = TrackSlot::parse(&s.id)
                .ok()
                .and_then(|slot| tracks.index_of_slot(slot))
            else {
                continue;
            };
            let mut head = s.clone();
            let duck = head.duck.take().map(|d| tracks.kept_duck(d));
            let dynamics = head.dynamics.take().map(|d| tracks.kept_dynamics(d));
            head.outputs
                .retain(|&id| Bus::position(&buses, id).is_some());
            let sends = std::mem::take(&mut head.sends);
            head.vca = head.vca.filter(|&id| Vca::position(&vcas, id).is_some());
            let head = head.with_refs(tracks.at(at).id, duck, dynamics);
            let mut track = p.tracks_mut(sheet_id).track_mut(at);
            track.set_head(head);
            for send in sends {
                track.sends.push(send);
                if ops::buses::sends_problem(&buses, &track).is_some() {
                    track.sends.pop();
                }
            }
        }
        vidcut_project::duck::tidy(p, sheet_id);
        vidcut_project::dynamics::tidy(p, sheet_id);
    }
    Ok(())
}

pub(crate) fn open_otio_calc(
    text: &str,
    base: Option<&Path>,
    calc: &CalcCtx<'_>,
) -> Ask<Option<(Project, Vec<String>)>> {
    let mut t = calc.parse_otio(text, base, None)??;
    let Some(mut p) = t.project.take() else {
        return Ok(None);
    };
    if p.timeline().is_none() {
        let name = match t.name.trim() {
            "" => p.next_timeline_name(),
            own => own.to_string(),
        };
        let timeline = p.new_timeline(name, String::new());
        p.add_timeline(timeline);
    }
    p.set_start_tc(t.start_tc);
    let mut warnings = t.warnings.clone();
    let mut ids = MediaIds::new();
    for c in t.clips.iter().filter(|c| !c.is_block()) {
        if let Some(m) = own_file(&p, c) {
            ids.insert(media_key(c), m.id);
        }
    }
    let others = t.clips.iter().filter(|c| !ids.contains_key(&media_key(c)));
    let sheet_id = &p.open_sheet();
    let (found, _) = find_media(&mut p, sheet_id, others, calc, &[], false)?;
    ids.extend(found);
    if t.fps != p.fps() {
        warnings.push(kept_frames_note(t.fps, p.fps()));
    }
    frames_kept(&p, &mut t, &ids);
    ensure_tracks(&mut p, sheet_id, &t)?;
    if let Some(open) = p.timeline_mut() {
        open.keep_strips(std::mem::take(&mut t.strips));
    }
    let routes = Routes::open(&p);
    add_tracks(&mut p, sheet_id, &t, Some(routes))?;
    let mut joined = Joined::kept(&p);
    let (clips, _) = place_imported(
        &mut p,
        sheet_id,
        &t,
        0,
        true,
        calc,
        &mut joined,
        &mut warnings,
    )?;
    ops::motion::remap_follows(&mut p, sheet_id, &[], true, &joined.clips);
    let at = Lookup {
        base,
        ..Lookup::default()
    };
    fill_contents(
        &mut p,
        sheet_id,
        &clips,
        calc,
        at,
        &mut joined,
        &mut warnings,
    )?;
    warnings.extend(joined.notes());
    ops::nested::adopted(&mut p, "");
    ops::takes::kept(&mut p, sheet_id, &mut warnings);
    let problems = validate::violations(&p, sheet_id);
    if !problems.is_empty() {
        return Err(Error::invalid(format!(
            "the file's project is inconsistent: {}",
            problems.join("; ")
        ))
        .into());
    }
    Ok(Some((p, warnings)))
}

pub fn project_from_otio_step(
    path: &Path,
    format: &Format,
    write: bool,
    settings: &EditSettings,
    known: &KnownValues,
) -> Result<std::result::Result<(Project, Vec<String>), Need>> {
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
        known,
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
        now_ms: 0,
        step: 0,
    };
    match project_from_otio_ask(path, format, write, &mut calc) {
        Ok(v) => Ok(Ok(v)),
        Err(Missing::Need(n)) => Ok(Err(*n)),
        Err(Missing::Err(e)) => Err(e),
    }
}

fn project_from_otio_ask(
    path: &Path,
    format: &Format,
    write: bool,
    calc: &mut CalcCtx<'_>,
) -> Ask<(Project, Vec<String>)> {
    let file = calc.open_timeline(path, None, write)??;
    if calc.parse_otio_holds_project(&file.text)? {
        if !format.is_empty() {
            return Err(Error::usage(format!(
                "{} holds a vidcut project, with its own format: leave out the format",
                path.display()
            ))
            .into());
        }
        if let Some(opened) =
            open_otio_calc(&file.text, Some(&file.base), calc).map_err(|m| match m {
                Missing::Err(e) if !e.message.starts_with(&path.display().to_string()) => {
                    Missing::Err(Error::new(
                        e.code,
                        format!("{}: {}", path.display(), e.message),
                    ))
                }
                other => other,
            })?
        {
            return Ok(opened);
        }
    }
    let first = Format {
        drop_frame: None,
        ..format.clone()
    };
    let mut p = Project::new(first.settings()?);
    let import = Import {
        path: Some(path),
        mode: ImportMode::New,
        bin: "",
        search: &[],
        write,
        adopt_rate: format.fps.is_none(),
        ..Import::default()
    };
    let opened = p.open_sheet();
    let result = import_timeline(&mut p, &opened, &import, calc)?;
    if let Some(d) = format.drop_frame {
        set_drop_frame(&mut p, d)?;
    }
    let mut warnings = result.warnings;
    let opened = p.open_sheet();
    let dropped = vidcut_project::transitions::prune(&mut p, &opened);
    if dropped > 0 {
        warnings.push(vidcut_project::transitions::dropped(dropped));
    }
    let problems = validate::violations(&p, &p.open_sheet());
    if !problems.is_empty() {
        return Err(Error::internal(format!(
            "the imported project breaks invariants (a vidcut bug): {}",
            problems.join("; ")
        ))
        .into());
    }
    Ok((p, warnings))
}

fn check_imported_no_cycle(p: &Project, clips: &[otio::ImportedClip]) -> Result<()> {
    let open_ids: HashSet<TimelineId> = lookup::compound::path_ids(p).collect();
    let open_seq = lookup::compound::open_sequence_ids(p);
    if open_ids.is_empty() && open_seq.is_empty() {
        return Ok(());
    }
    let hit = clips.iter().filter_map(|c| c.compound.as_ref()).any(|k| {
        (k.own.as_ref()).is_some_and(|own| open_ids.contains(&own.id))
            || open_seq.contains(&k.sequence_id)
            || k.kept.sequence_ids.iter().any(|id| open_seq.contains(id))
    });
    if hit {
        return Err(Error::invalid("a compound clip cannot hold itself"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Fixture;
    use serde_json::json;
    use vidcut_interop::otio;

    #[test]
    fn to_rate_scales_track_automation_when_not_kept() {
        let mut f = Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 50);
        f.ok(json!({"method": "vca.assign", "params": {"strip": "A1", "vca": "VCA1"}}));
        f.ok(json!({"method": "automation.button", "params": {"on": true}}));
        f.ok(json!({"method": "automation.add", "params": {
            "track": "A1", "param": "fader", "at": "10f", "value": -3.0
        }}));
        f.ok(json!({"method": "automation.add", "params": {
            "track": "VCA1", "param": "fader", "at": "10f", "value": -6.0
        }}));
        f.ok(json!({"method": "automation.add", "params": {
            "track": "VCA1", "param": "mute", "at": "20f", "value": 1.0
        }}));
        let doc = otio::export(
            f.editor.project(),
            &f.sheet(),
            "t",
            None,
            otio::Locations::Absolute,
        )
        .unwrap();
        let mut p = f.editor.project().clone();
        p.set_open_fps(Rational::new(50, 1).unwrap());
        let mut kept = otio::import(&doc, None).unwrap();
        let m1 = p.media.iter().next().unwrap().id;
        let ids: MediaIds = kept.clips.iter().map(|c| (media_key(c), m1)).collect();
        frames_kept(&p, &mut kept, &ids);
        let a1_kept = kept.tracks.iter().find(|t| t.id == "A1").unwrap();
        assert_eq!(a1_kept.automation.fader[0].frame, 10);
        let vca = &kept.project.as_ref().unwrap().vcas()[0].automation;
        assert_eq!((vca.fader[0].frame, vca.mute[0].frame), (10, 20));

        let mut scaled = otio::import(&doc, None).unwrap();
        at_project_rate(&p, &mut scaled, &ids);
        let a1_scaled = scaled.tracks.iter().find(|t| t.id == "A1").unwrap();
        assert_eq!(a1_scaled.automation.fader[0].frame, 20);
    }
}
