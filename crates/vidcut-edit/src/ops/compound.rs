use std::collections::{BTreeMap, HashMap, HashSet};
use vidcut_project::model::SheetId;

use serde_json::{Value, json};

use super::{Source, clear_range, linked, split_at, tracks};
use vidcut_project::edited::{self, Of};
use vidcut_project::error::{Error, Result};
use vidcut_project::lookup;
use vidcut_project::lookup::compound::{
    any_holds, holds_compound, nestable, open_ids, open_sequence_ids,
};
use vidcut_project::lookup::{locate, unlocked};
use vidcut_project::model::{
    Clip, ClipAudio, ClipId, ClipSource, Clips, Compound, CompoundTarget, ElasticWave, MarkPart,
    Marker, MarkerId, Marks, OpenCompound, Played, Project, Settings, Sheet, Timed, TimelineId,
    Track, TrackClip, TrackKind, TrackView, Tracks, TransitionId, block_clip,
};
use vidcut_project::nesting::{end_of, kept, length, plays_track};
use vidcut_project::shared::SharedVec;
use vidcut_project::time::{Rational, TimeSpec, format_timecode};

#[derive(Debug, Default)]
pub struct Nested {
    pub clips: Vec<ClipId>,
    pub warnings: Vec<String>,
}

fn holds(t: TrackView<'_>, ids: &HashSet<ClipId>) -> bool {
    t.every_clip().any(|c| ids.contains(&c.id))
}

fn extent(c: Timed<&Clip>) -> (i64, i64) {
    (c.start, c.end())
}

fn span_of(p: &Project, sheet_id: &SheetId, ids: &HashSet<ClipId>) -> (i64, i64) {
    p.tracks(sheet_id)
        .every_clip()
        .filter(|c| ids.contains(&c.id))
        .map(extent)
        .fold((i64::MAX, i64::MIN), |(lo, hi), (a, b)| {
            (lo.min(a), hi.max(b))
        })
}

fn free(t: TrackView<'_>, (a, b): (i64, i64)) -> bool {
    !t.locked && t.rows().all(|row| !row.any_within(a, b))
}

fn free_below(t: TrackView<'_>, (a, b): (i64, i64)) -> bool {
    !t.locked && !t.clips.any_within(a, b)
}

fn lift(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &HashSet<ClipId>,
    kind: TrackKind,
    first: i64,
) -> Tracks {
    let order = p.tracks_of(sheet_id, kind);
    let selected = |&i: &usize| holds(p.tracks(sheet_id).at(i), ids);
    let (Some(lowest), Some(highest)) = (
        order.iter().position(selected),
        order.iter().rposition(selected),
    ) else {
        return Tracks::default();
    };
    let mut lifted = Tracks::default();
    for &i in &order[lowest..=highest] {
        let mut track = p.tracks_mut(sheet_id).track_mut(i);
        let mut inner = Track::new(lifted.new_id(), kind);
        inner.format = track.format;
        for layer in 0..=track.layers.len() {
            let mut moved = track.row(layer).take_if(|c| ids.contains(&c.id));
            for c in &mut moved {
                c.start -= first;
            }
            match layer {
                0 => inner.clips = moved.into(),
                _ if moved.is_empty() => {}
                _ => inner.layers.push(moved.into()),
            }
        }
        let within = |side: &Option<ClipId>| side.as_ref().is_none_or(|id| ids.contains(id));
        let (inside, outside) = std::mem::take(&mut track.transitions)
            .into_iter()
            .partition(|x| within(&x.from) && within(&x.to));
        inner.transitions = inside;
        track.transitions = outside;
        lifted.push(inner);
    }
    lifted
}

pub(crate) fn picture_tracks(whole: &Tracks) -> Tracks {
    kept(whole, TrackKind::Video)
}

pub fn sound_tracks(whole: &Tracks) -> Tracks {
    kept(whole, TrackKind::Audio)
}

fn picture_target(p: &mut Project, sheet_id: &SheetId, lowest: usize, span: (i64, i64)) -> String {
    if free(p.tracks(sheet_id).at(lowest), span) {
        return p.tracks(sheet_id).at(lowest).place();
    }
    tracks::insert_at(p, sheet_id, TrackKind::Video, lowest + 1)
}

fn sound_target(
    p: &mut Project,
    sheet_id: &SheetId,
    lowest: Option<String>,
    span: (i64, i64),
) -> String {
    let order = p.tracks_of(sheet_id, TrackKind::Audio);
    let from = lowest
        .and_then(|id| {
            order
                .iter()
                .position(|&i| p.tracks(sheet_id).at(i).place() == id)
        })
        .unwrap_or(0);
    if let Some(&i) = order.get(from)
        && free_below(p.tracks(sheet_id).at(i), span)
    {
        return p.tracks(sheet_id).at(i).place();
    }
    match order[from..]
        .iter()
        .find(|&&i| free(p.tracks(sheet_id).at(i), span))
    {
        Some(&i) => p.tracks(sheet_id).at(i).place(),
        None => tracks::add_track(p, sheet_id, TrackKind::Audio),
    }
}

fn given_name(p: &Project, sheet_id: &SheetId, name: Option<&str>) -> String {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => {
            let made = p
                .tracks(sheet_id)
                .every_clip()
                .filter(|c| c.video && c.compound().is_some())
                .count();
            format!("Compound Clip {}", made.max(p.compounds.len()) + 1)
        }
    }
}

pub fn nest(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &[ClipId],
    name: Option<&str>,
    bin: &str,
    start_tc: i64,
) -> Result<Nested> {
    checked_bin(p, bin)?;
    if ids.is_empty() {
        return Err(Error::usage("name the clips to make a compound clip of"));
    }
    let ids = nestable(p, sheet_id, ids);
    if ids.is_empty() {
        return Err(Error::invalid("the clips are on locked tracks"));
    }
    let span = span_of(p, sheet_id, &ids);
    build(p, sheet_id, &ids, span, name, bin, start_tc)
}

fn checked_bin(p: &Project, bin: &str) -> Result<()> {
    if bin.is_empty() || p.bins.iter().any(|b| b == bin) {
        return Ok(());
    }
    Err(Error::not_found(format!("no bin {bin}")))
}

pub fn pool_range(
    p: &mut Project,
    sheet_id: &SheetId,
    span: (i64, i64),
    name: Option<&str>,
    bin: &str,
    start_tc: i64,
) -> Result<(TimelineId, Vec<String>)> {
    checked_bin(p, bin)?;
    let mut copy = p.clone();
    let nested = nest_range(&mut copy, sheet_id, span, name, bin, start_tc)?;
    let mut made = copy.compounds.pop().expect("a nest keeps a copy");
    let id = p.alloc_compound_id();
    made.id = id;
    p.compounds.push(made);
    Ok((id, nested.warnings))
}

pub fn remove_pooled(p: &mut Project, id: TimelineId) -> Result<()> {
    if p.pooled_compound(id).is_none() {
        return Err(Error::not_found(format!("no compound clip {id}")));
    }
    if p.compound_path
        .first()
        .is_some_and(|c| c.target == CompoundTarget::Pooled { compound: id })
    {
        close_all(p)?;
    }
    if let Some(k) = p.compound_mut(id) {
        k.removed = true;
        k.bin.clear();
    }
    Ok(())
}

pub(crate) fn landed(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: Vec<ClipId>,
    src: &Source,
) -> Result<Vec<ClipId>> {
    if !src.decompose {
        return linked::with_sound(p, sheet_id, ids, src);
    }
    let mut blocks = Vec::new();
    for &id in &ids {
        let (ti, ci) = locate(p, sheet_id, id)?;
        blocks.push((
            p.tracks(sheet_id).at(ti).place(),
            p.tracks_mut(sheet_id).clips_mut(ti).remove(ci),
        ));
    }
    spread_blocks(p, sheet_id, blocks, src)
}

pub(crate) fn spread_blocks(
    p: &mut Project,
    sheet_id: &SheetId,
    blocks: Vec<(String, Timed)>,
    src: &Source,
) -> Result<Vec<ClipId>> {
    let audio = p.tracks_of(sheet_id, TrackKind::Audio).len();
    let mut made = Vec::new();
    for (track, block) in blocks {
        let sound = match (block.video, src.video_only) {
            (true, true) => None,
            (true, false) => Some(format!("A{}", &track[1..])),
            (false, _) => Some(track.clone()),
        };
        let picture = block.video.then_some(track);
        let hosts = (picture.as_deref(), sound.as_deref());
        made.extend(spread(
            p,
            sheet_id,
            (block.view(), block.view()),
            hosts,
            &[],
            Lay::OnEdit,
            &src.inner_tracks,
        )?);
    }
    vidcut_project::transitions::prune(p, sheet_id);
    while p.tracks_of(sheet_id, TrackKind::Audio).len() > audio
        && (p.tracks(sheet_id).last()).is_some_and(|t| t.kind == TrackKind::Audio && !t.has_clips())
    {
        let last = p.tracks(sheet_id).len() - 1;
        p.tracks_mut(sheet_id).remove(last);
    }
    if made.is_empty() {
        return Err(Error::invalid(
            "the marked part of the compound clip holds no clips",
        ));
    }
    Ok(made)
}

pub fn pooled_id(p: &Project, query: &str) -> Result<TimelineId> {
    let id = query.parse::<TimelineId>().ok();
    p.pool_compounds()
        .find(|x| Some(x.id) == id)
        .or_else(|| p.pool_compounds().find(|x| x.name == query))
        .map(|x| x.id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {query:?}")))
}

pub fn set_marks(
    p: &mut Project,
    sheet_id: &SheetId,
    id: TimelineId,
    part: Option<MarkPart>,
    mark_in: Option<Option<i64>>,
    mark_out: Option<Option<i64>>,
) -> Result<Marks> {
    let k = p
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let frames = length(p, sheet_id, k);
    let held = k.contents().marks;
    let marks = super::merged_marks(held, part, mark_in, mark_out, frames, &k.name)?;
    p.compound_mut(id).expect("found above").sheet.marks = marks.clone();
    Ok(marks)
}

pub fn placeable(p: &Project, id: TimelineId) -> Result<i64> {
    let item = p
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let open_ids = open_ids(p);
    let open_seq = open_sequence_ids(p);
    if (!open_ids.is_empty() || !open_seq.is_empty())
        && holds_compound(p, item.id, &open_ids, &open_seq)
    {
        return Err(Error::invalid("a compound clip cannot hold itself"));
    }
    if item.frames < 1 {
        return Err(Error::invalid("compound clip is empty"));
    }
    let frames = p.compound_frames(item);
    if frames < 1 {
        return Err(Error::invalid(
            "compound clip is shorter than one timeline frame",
        ));
    }
    Ok(frames)
}

fn cut_every_track(p: &mut Project, sheet_id: &SheetId, points: [i64; 2]) {
    for ti in 0..p.tracks(sheet_id).len() {
        if p.tracks(sheet_id).at(ti).locked {
            continue;
        }
        super::layers::each_row(p, sheet_id, ti, |p| {
            for at in points {
                split_at(p, sheet_id, ti, at);
            }
        });
    }
    for at in points {
        super::subtitles::cut_all(p, sheet_id, at);
    }
}

pub fn nest_range(
    p: &mut Project,
    sheet_id: &SheetId,
    (a, b): (i64, i64),
    name: Option<&str>,
    bin: &str,
    start_tc: i64,
) -> Result<Nested> {
    checked_bin(p, bin)?;
    if a >= b {
        return Err(Error::usage(format!("empty range {a}..{b}")));
    }
    let within = |c: Timed<&Clip>| c.start < b && c.end() > a;
    let locked = |t: TrackView<'_>| t.locked && t.every_clip().any(within);
    if !p
        .tracks(sheet_id)
        .iter()
        .any(|t| !t.locked && t.every_clip().any(within))
    {
        return Err(Error::invalid(if p.tracks(sheet_id).iter().any(locked) {
            "the clips between In and Out are on locked tracks"
        } else {
            "no clips between In and Out"
        }));
    }
    cut_every_track(p, sheet_id, [a, b]);
    let ids: HashSet<ClipId> = p
        .tracks(sheet_id)
        .iter()
        .filter(|t| !t.locked)
        .flat_map(TrackView::every_clip)
        .filter(|c| c.start >= a && c.end() <= b)
        .map(|c| c.id)
        .collect();
    linked::end_lone(p, sheet_id);
    build(p, sheet_id, &ids, (a, b), name, bin, start_tc)
}

fn build(
    p: &mut Project,
    sheet_id: &SheetId,
    ids: &HashSet<ClipId>,
    span: (i64, i64),
    name: Option<&str>,
    bin: &str,
    start_tc: i64,
) -> Result<Nested> {
    let frames = span.1 - span.0;
    let name = given_name(p, sheet_id, name);
    let lowest_picture = p
        .tracks_of(sheet_id, TrackKind::Video)
        .into_iter()
        .find(|&i| holds(p.tracks(sheet_id).at(i), ids));
    let lowest_sound = p
        .tracks_of(sheet_id, TrackKind::Audio)
        .into_iter()
        .find(|&i| holds(p.tracks(sheet_id).at(i), ids))
        .map(|i| p.tracks(sheet_id).at(i).place());
    let mut whole = lift(p, sheet_id, ids, TrackKind::Video, span.0);
    whole.append(lift(p, sheet_id, ids, TrackKind::Audio, span.0));
    let (picture, sound) = (picture_tracks(&whole), sound_tracks(&whole));
    let cid = p.alloc_compound_id();
    let seq_id = vidcut_project::otio_json::stack_id(&json!({
        "id": cid,
        "name": name,
        "frames": frames,
        "tracks": whole,
    }));
    let mut clips = Vec::new();
    let link = (!picture.is_empty() && !sound.is_empty()).then(|| p.free_link(sheet_id));
    let mut put = |p: &mut Project, track: String, video: bool| {
        let played = ClipSource::Timeline {
            id: cid,
            angle: None,
        };
        let mut host = block_clip(p.alloc_clip_id(), (span.0, frames), played);
        host.video = video;
        host.audio = (!video).then(|| ClipAudio::of(0));
        host.link = link;
        clips.push(host.id);
        let mut t = p
            .rows_mut(sheet_id, &track)
            .expect("a track of the project");
        t.clips().push(host);
        t.clips().sort();
    };
    if !picture.is_empty() {
        let lowest = lowest_picture.expect("a picture comes from a video track");
        let track = picture_target(p, sheet_id, lowest, span);
        put(p, track, true);
    }
    if !sound.is_empty() {
        let track = sound_target(p, sheet_id, lowest_sound, span);
        put(p, track, false);
    }
    let fps = p.fps();
    let drop_frame = p.counts_drop_frame();
    p.compounds.push(Compound {
        id: cid,
        name,
        bin: bin.to_string(),
        removed: false,
        sequence_id: seq_id,
        frames,
        sheet: Sheet::new(fps, drop_frame, start_tc, whole),
        kept_otio: None,
        multicam: false,
        multicam_audio: Default::default(),
    });
    let mut warnings = Vec::new();
    let dropped = vidcut_project::transitions::prune(p, sheet_id);
    if dropped > 0 {
        warnings.push(vidcut_project::transitions::dropped(dropped));
    }
    Ok(Nested { clips, warnings })
}

pub fn leads(p: &Project, sheet_id: &SheetId, ids: &[ClipId]) -> Vec<ClipId> {
    let mut held = HashSet::new();
    let mut kept: Vec<ClipId> = Vec::new();
    for &id in ids {
        if !block_of(p, sheet_id, id).iter().any(|x| held.contains(x)) {
            held.insert(id);
            kept.push(id);
        }
    }
    kept
}

pub fn block_of(p: &Project, sheet_id: &SheetId, id: ClipId) -> Vec<ClipId> {
    let mut block = vec![id];
    let Some(c) = p.clip(sheet_id, id).filter(|c| c.compound().is_some()) else {
        return block;
    };
    let mut kin: Vec<(usize, Timed<&Clip>)> = (p.tied(sheet_id, id).iter().chain(&block))
        .filter_map(|&x| Some((p.find_clip(sheet_id, x)?.0, p.clip(sheet_id, x)?)))
        .filter(|(_, x)| x.compound() == c.compound())
        .collect();
    kin.sort_by_key(|(ti, x)| (*ti, x.start));
    let pictured = kin.iter().any(|(_, x)| x.video);
    let first = kin[0].0;
    let leads: Vec<Vec<Timed<&Clip>>> = kin
        .chunk_by(|a, b| a.0 == b.0)
        .map(|t| {
            let leads = t.iter().filter(|(ti, x)| match pictured {
                true => x.video,
                false => *ti == first,
            });
            leads.map(|(_, x)| *x).collect()
        })
        .filter(|t: &Vec<Timed<&Clip>>| !t.is_empty())
        .collect();
    let lead = |x: Timed<&Clip>| match leads.iter().flatten().find(|l| l.id == x.id) {
        Some(own) => Some(own.id),
        None => linked::lead_of(x, &leads).map(|l| l.id),
    };
    let own = lead(c);
    let same = |x: &Timed<&Clip>| x.id != id && own.is_some() && lead(*x) == own;
    block.extend((kin.iter().map(|(_, x)| *x).filter(same)).map(|x| x.id));
    block
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lay {
    InPlace,
    OnEdit,
}

fn slot(id: &str) -> usize {
    id[1..].parse::<usize>().map_or(0, |n| n.saturating_sub(1))
}

fn target(
    p: &mut Project,
    sheet_id: &SheetId,
    inner: TrackView<'_>,
    (n, host): (usize, Option<usize>),
    span: (i64, i64),
    lay: Lay,
) -> Result<usize> {
    let had = p.tracks_of(sheet_id, inner.kind).len();
    let ti = tracks::nth(p, sheet_id, inner.kind, n);
    let made = match lay {
        Lay::OnEdit => {
            unlocked(p, sheet_id, ti)?;
            false
        }
        Lay::InPlace => {
            let t = p.tracks(sheet_id).at(ti);
            let fits = free(t, span) || (host == Some(n) && free_below(t, span));
            if !fits {
                tracks::insert_at(p, sheet_id, inner.kind, ti);
            }
            !fits
        }
    };
    if made || p.tracks(sheet_id).at(ti).number() > had {
        p.tracks_mut(sheet_id).head_mut(ti).format = inner.format;
    }
    Ok(ti)
}

fn pieces(block: Timed<&Clip>) -> Vec<Timed> {
    let cut = vidcut_project::nesting::stretches(block, TrackKind::Audio);
    match cut.is_empty() {
        true => vec![block.cloned()],
        false => cut,
    }
}

fn shown(row: Clips<'_>, parts: &[Timed], inner_frames: i64) -> Vec<(Timed, bool)> {
    let inside = row.iter().flat_map(|x| {
        let on = parts.iter().map(move |part| {
            vidcut_project::nesting::inside_at(
                x,
                part.view(),
                Rational::ONE,
                Rational::ONE,
                inner_frames,
            )
        });
        on.flatten().map(|(y, run)| (y, run.held))
    });
    inside.collect()
}

fn shows(inner: TrackView<'_>, parts: &[Timed], inner_frames: i64) -> bool {
    inner
        .rows()
        .any(|row| !shown(row, parts, inner_frames).is_empty())
}

fn row_over(
    p: &mut Project,
    sheet_id: &SheetId,
    ti: usize,
    below: usize,
    clips: &[Timed],
) -> usize {
    let k = below + 1;
    let open = (p.tracks(sheet_id).at(ti).row(k))
        .is_some_and(|row| clips.iter().all(|c| !row.any_within(c.start, c.end())));
    if !open {
        p.tracks_mut(sheet_id)
            .track_mut(ti)
            .insert_layer(below, Vec::new());
    }
    k
}

fn put_back(
    p: &mut Project,
    sheet_id: &SheetId,
    (ti, lay): (usize, Lay),
    inner: TrackView<'_>,
    (parts, inner_frames): (&[Timed], i64),
    made: &mut Vec<ClipId>,
    all_renamed: &mut HashMap<ClipId, ClipId>,
) {
    let mut renamed = HashMap::new();
    let mut renamed_held = HashMap::new();
    let fresh = (parts.first().and_then(|c| c.compound()))
        .is_some_and(|id| vidcut_project::nesting::is_nested(p, id));
    let rows: Vec<Vec<(Timed, bool)>> = inner
        .rows()
        .map(|row| shown(row, parts, inner_frames))
        .collect();
    if lay == Lay::OnEdit {
        for (y, _) in rows.iter().flatten() {
            clear_range(p, sheet_id, ti, y.start, y.end());
        }
    }
    let mut at = 0;
    for (layer, clips) in rows.into_iter().enumerate() {
        if layer > 0 && !clips.is_empty() {
            at = row_over(
                p,
                sheet_id,
                ti,
                at,
                &clips.iter().map(|(y, _)| y.clone()).collect::<Vec<_>>(),
            );
        }
        for (mut y, held) in clips {
            if fresh || p.any_clip(sheet_id, y.id).is_some() {
                let orig = y.id;
                let id = p.alloc_clip_id();
                if !renamed.contains_key(&orig) || (renamed_held.get(&orig) == Some(&true) && !held)
                {
                    renamed.insert(orig, id);
                    renamed_held.insert(orig, held);
                    all_renamed.insert(orig, id);
                }
                y.id = id;
            }
            for k in &mut y.markers {
                if fresh || p.marker(sheet_id, k.id).is_some() {
                    k.id = p.alloc_marker_id();
                }
            }
            made.push(y.id);
            p.tracks_mut(sheet_id).row_mut(ti, at).place(y);
        }
    }
    for x in &inner.transitions {
        let mut x = x.clone();
        for side in [&mut x.from, &mut x.to].into_iter().flatten() {
            if let Some(&id) = renamed.get(side) {
                *side = id;
            }
        }
        if fresh
            || p.tracks(sheet_id)
                .iter()
                .flat_map(|t| &t.head.transitions)
                .any(|t| t.id == x.id)
        {
            x.id = p.alloc_transition_id();
        }
        p.tracks_mut(sheet_id).head_mut(ti).transitions.push(x);
    }
}

pub fn unnest(
    p: &mut Project,
    sheet_id: &SheetId,
    id: ClipId,
    lay: Lay,
    warnings: &mut Vec<String>,
) -> Result<(Timed, Vec<ClipId>)> {
    let parts = block_of(p, sheet_id, id);
    for &x in &parts {
        locate(p, sheet_id, x)?;
    }
    let mut hosts = Vec::new();
    for &x in &parts {
        let (ti, ci) = locate(p, sheet_id, x)?;
        hosts.push((
            p.tracks(sheet_id).at(ti).place(),
            p.tracks_mut(sheet_id).clips_mut(ti).remove(ci),
        ));
    }
    let lead = hosts.iter().find(|(_, c)| c.video).unwrap_or(&hosts[0]);
    let block = lead.1.clone();
    let picture = hosts.iter().find(|(_, c)| c.video).map(|(t, _)| t.as_str());
    let audio_hosts: Vec<(&str, Timed<&Clip>)> = hosts
        .iter()
        .filter(|(_, c)| !c.video)
        .map(|(t, c)| (t.as_str(), c.view()))
        .collect();
    let heard = audio_hosts
        .first()
        .map_or_else(|| block.clone(), |(_, c)| c.cloned());
    let made = spread(
        p,
        sheet_id,
        (block.view(), heard.view()),
        (picture, audio_hosts.first().map(|(t, _)| *t)),
        &audio_hosts,
        lay,
        &BTreeMap::new(),
    )?;
    let dropped = vidcut_project::transitions::prune(p, sheet_id);
    if dropped > 0 {
        warnings.push(vidcut_project::transitions::dropped(dropped));
    }
    Ok((block, made))
}

fn remap_multicam_audio(p: &Project, inner: TrackView<'_>, sound_channels: &[u32]) -> Tracks {
    let rows = inner.rows().count();
    let mut passes: Vec<(Vec<Vec<Timed>>, usize)> = Vec::new();
    let mut put = |pass: usize, width: usize, row: usize, c: Timed| {
        if passes.len() <= pass {
            passes.push((vec![Vec::new(); rows], width));
        }
        passes[pass].0[row].push(c);
    };
    for (row, clips) in inner.rows().enumerate() {
        for y in &clips {
            let chs: &[u32] = if !sound_channels.is_empty() {
                sound_channels
            } else {
                &y.sound_channels
            };
            let Some(m) = p.clip_media(&y).filter(|_| !chs.is_empty()) else {
                put(0, inner.format.channels(), row, y.cloned());
                continue;
            };
            let streams = vidcut_project::model::streams_of(&m.info, chs);
            for (pass, (stream, chs, _)) in streams.into_iter().enumerate() {
                let mut cp = y.cloned();
                cp.sound_channels.clear();
                let width = chs.len();
                if let Some(au) = cp.audio.as_mut() {
                    au.stream = stream;
                    au.channels = chs;
                }
                put(pass, width, row, cp);
            }
        }
    }
    passes
        .into_iter()
        .map(|(rows, width)| {
            let mut tr = inner.bare();
            tr.format = vidcut_project::model::TrackFormat::of_stream(width.max(1) as u16);
            let mut rows = rows.into_iter().map(SharedVec::from);
            tr.clips = rows.next().expect("the bottom row");
            tr.layers = rows.filter(|l| !l.is_empty()).collect();
            tr
        })
        .collect::<Vec<_>>()
        .into()
}

fn spread(
    p: &mut Project,
    sheet_id: &SheetId,
    (block, heard): (Timed<&Clip>, Timed<&Clip>),
    (picture, sound): (Option<&str>, Option<&str>),
    audio_hosts: &[(&str, Timed<&Clip>)],
    lay: Lay,
    inner_tracks: &BTreeMap<String, Option<String>>,
) -> Result<Vec<ClipId>> {
    let cid = block.compound().expect("a compound clip");
    let mut k = p.played(cid).expect("compound exists").owned(p);
    if let Some(r) = vidcut_project::conform::Rates::new(k.sheet.fps, p.fps()) {
        vidcut_project::conform::content(p, &mut k.sheet.tracks, r);
    }
    let inner_frames = k.sheet.tracks.iter().map(|t| t.end()).max().unwrap_or(0);
    let mut links = linked::Relink::new(p, sheet_id);
    let mut made = Vec::new();
    let mut all_renamed = HashMap::new();
    let mut taken = HashSet::new();
    if k.multicam && !audio_hosts.is_empty() && inner_tracks.is_empty() {
        let shown = pieces(block);
        if let Some(base) = picture {
            for inner in k
                .sheet
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Video && plays_track(&k, &block, *t))
            {
                if !shows(inner, &shown, inner_frames) {
                    continue;
                }
                let n = slot(base);
                let ti = target(
                    p,
                    sheet_id,
                    inner,
                    (n, Some(n)),
                    (block.start, block.end()),
                    lay,
                )?;
                put_back(
                    p,
                    sheet_id,
                    (ti, lay),
                    inner,
                    (&shown, inner_frames),
                    &mut made,
                    &mut all_renamed,
                );
            }
        }
        for &(base, host) in audio_hosts {
            let played = pieces(host.heard().view());
            let own = slot(base);
            let mut next_slot = own;
            for inner in k
                .sheet
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Audio && plays_track(&k, &host, *t))
            {
                let remapped = remap_multicam_audio(p, inner, &host.sound_channels);
                for pass in &remapped {
                    if !shows(pass, &played, inner_frames) {
                        continue;
                    }
                    while !taken.insert((false, next_slot)) {
                        next_slot += 1;
                    }
                    let at = (next_slot, Some(own));
                    let ti = target(p, sheet_id, pass, at, (host.start, host.end()), lay)?;
                    put_back(
                        p,
                        sheet_id,
                        (ti, lay),
                        pass,
                        (&played, inner_frames),
                        &mut made,
                        &mut all_renamed,
                    );
                    next_slot += 1;
                }
            }
        }
    } else {
        let wanted = |t: TrackView<'_>| match (picture, sound) {
            (Some(_), Some(_)) => true,
            (Some(_), None) => t.kind == TrackKind::Video && t.has_clips(),
            _ => t.kind == TrackKind::Audio && t.has_clips(),
        };
        let plays = |t: TrackView<'_>| match t.kind {
            TrackKind::Video => plays_track(&k, &block, t),
            TrackKind::Audio => plays_track(&k, &heard, t),
        };
        let (shown, played) = (pieces(block), pieces(heard.heard().view()));
        let source = k.sheet.tracks.iter();
        for inner in source.filter(|&t| wanted(t) && (!k.multicam || plays(t))) {
            let (base, host, parts) = match inner.kind {
                TrackKind::Video => (picture, block, &shown),
                TrackKind::Audio => (sound, heard, &played),
            };
            if !shows(inner, parts, inner_frames) {
                continue;
            }
            let (number, place) = match k.multicam {
                true => (1, format!("{}1", inner.kind.letter())),
                false => (inner.number(), inner.place()),
            };
            let n = match (inner_tracks.get(&place), base) {
                (Some(None), _) | (None, None) => continue,
                (Some(Some(to)), _) => slot(to),
                (None, Some(base)) => slot(base) + number - 1,
            };
            if !taken.insert((inner.kind == TrackKind::Video, n)) {
                return Err(Error::invalid(format!(
                    "two tracks inside {} go to {}{}",
                    k.name,
                    inner.kind.letter(),
                    n + 1
                )));
            }
            let at = (n, base.map(slot));
            let ti = target(p, sheet_id, inner, at, (host.start, host.end()), lay)?;
            put_back(
                p,
                sheet_id,
                (ti, lay),
                inner,
                (parts, inner_frames),
                &mut made,
                &mut all_renamed,
            );
        }
    }
    super::motion::remap_follows(p, sheet_id, &made, false, &all_renamed);
    let keyed = |c: &Clip| c.speed.as_ref().is_some_and(|s| s.sections.len() > 1);
    let mode = keyed(&heard).then(|| {
        heard
            .audio
            .as_ref()
            .map_or(ElasticWave::Voice, |a| a.elastic_wave)
    });
    for &id in &made {
        if let Some(at) = p.tracks(sheet_id).find(id) {
            let mut c = p.tracks_mut(sheet_id).edit(at);
            links.clip(&mut c);
            if let (true, Some(w), Some(a)) = (keyed(&c), mode, c.audio.as_mut())
                && a.elastic_wave.is_off()
            {
                a.elastic_wave = w;
            }
        }
    }
    if vidcut_project::nesting::is_nested(p, cid) && p.compound_path.is_empty() {
        spread_subtitles(p, sheet_id, cid, k.sheet.fps, block, lay)?;
    }
    Ok(made)
}

fn spread_subtitles(
    p: &mut Project,
    sheet_id: &SheetId,
    cid: TimelineId,
    inner_fps: vidcut_project::time::Rational,
    block: Timed<&Clip>,
    lay: Lay,
) -> Result<()> {
    let mut inner_subs: Vec<vidcut_project::model::SubtitleTrack> = p
        .whole_timeline(cid)
        .map(|t| t.subtitles.to_vec())
        .unwrap_or_default();
    if inner_subs.is_empty() {
        return Ok(());
    }
    if let Some(r) = vidcut_project::conform::Rates::new(inner_fps, p.fps()) {
        for sub in &mut inner_subs {
            for cue in &mut sub.cues {
                vidcut_project::conform::cue(cue, r);
            }
        }
    }
    let parts = pieces(block);
    let mut next_slot = 0usize;
    for sub in inner_subs {
        let mut mapped: Vec<vidcut_project::model::Cue> = Vec::new();
        for q in &sub.cues {
            for part in &parts {
                if let Some(m) = lookup::nested::map_cue(q, part.view()) {
                    mapped.push(m);
                }
            }
        }
        if mapped.is_empty() {
            continue;
        }
        let any_shown = p.subtitles(sheet_id).iter().any(|t| t.shown);
        let mut fresh_track = false;
        let si = if next_slot >= p.subtitles(sheet_id).len() {
            while p.subtitles(sheet_id).len() <= next_slot {
                super::subtitles::add_track(p, sheet_id, None)?;
                p.subtitles_mut(sheet_id)?.last_mut().expect("added").shown = false;
            }
            let t = &mut p.subtitles_mut(sheet_id)?[next_slot];
            t.name = sub.name.clone();
            t.language = sub.language.clone();
            t.style = sub.style.clone();
            t.shown = !any_shown && sub.shown;
            fresh_track = true;
            next_slot
        } else {
            match lay {
                Lay::OnEdit => {
                    super::subtitles::unlocked(p, sheet_id, next_slot)?;
                    super::subtitles::overwrite(
                        p,
                        sheet_id,
                        next_slot,
                        [(block.start, block.end())],
                    );
                    next_slot
                }
                Lay::InPlace => {
                    let busy = p.subtitles(sheet_id)[next_slot].locked
                        || p.subtitles(sheet_id)[next_slot]
                            .cues
                            .iter()
                            .any(|c| c.start < block.end() && c.end() > block.start);
                    if busy {
                        let id = p.subtitles_mut(sheet_id)?.new_id();
                        let mut tr = vidcut_project::model::SubtitleTrack::new(id);
                        tr.name = sub.name.clone();
                        tr.language = sub.language.clone();
                        tr.style = sub.style.clone();
                        tr.shown = !any_shown && sub.shown;
                        fresh_track = true;
                        super::subtitles::insert_track_at(p, sheet_id, next_slot, tr)?
                    } else {
                        next_slot
                    }
                }
            }
        };
        if !fresh_track && p.subtitles(sheet_id)[si].style != sub.style {
            for m in &mut mapped {
                let merged = sub.style.for_cue(m.style.as_ref());
                m.style = (!merged.is_empty()).then_some(merged);
            }
        }
        for m in &mut mapped {
            m.id = p.alloc_cue_id();
        }
        super::subtitles::place_cues(&mut p.subtitles_mut(sheet_id)?[si], mapped);
        next_slot += 1;
    }
    Ok(())
}

pub(crate) fn check_no_cycle(
    p: &Project,
    clips: &[vidcut_project::model::TrackClip],
) -> Result<()> {
    let open_ids = open_ids(p);
    let open_seq = open_sequence_ids(p);
    if open_ids.is_empty() && open_seq.is_empty() {
        return Ok(());
    }
    let held = clips.iter().flat_map(|tc| tc.clip.compound_refs());
    if any_holds(p, held, &open_ids, &open_seq) {
        return Err(Error::invalid("a compound clip cannot hold itself"));
    }
    Ok(())
}

pub fn check_clips_no_cycle(p: &Project, sheet_id: &SheetId, clip_ids: &[ClipId]) -> Result<()> {
    let open_ids = open_ids(p);
    let open_seq = open_sequence_ids(p);
    if open_ids.is_empty() && open_seq.is_empty() {
        return Ok(());
    }
    let clips = clip_ids.iter().filter_map(|&id| p.any_clip(sheet_id, id));
    if any_holds(
        p,
        clips.flat_map(|c| c.clip.compound_refs()),
        &open_ids,
        &open_seq,
    ) {
        return Err(Error::invalid("a compound clip cannot hold itself"));
    }
    Ok(())
}

fn check_cycle_from(
    p: &Project,
    cid: TimelineId,
    state: &mut HashMap<TimelineId, u8>,
) -> Result<()> {
    match state.get(&cid).copied() {
        Some(1) => return Err(Error::invalid("a compound clip cannot hold itself")),
        Some(_) => return Ok(()),
        None => {}
    }
    state.insert(cid, 1);
    if let Some(k) = p.played(cid) {
        for inner in k.contents().tracks.compounds_held() {
            check_cycle_from(p, inner, state)?;
        }
    }
    state.insert(cid, 2);
    Ok(())
}

pub fn restore_copied(
    p: &mut Project,
    clips: &mut [TrackClip],
    compounds: &[Compound],
) -> Result<()> {
    if compounds.is_empty() {
        return Ok(());
    }
    let mut remap: HashMap<TimelineId, TimelineId> = HashMap::new();
    let mut added = Vec::new();
    for k in compounds {
        if remap.contains_key(&k.id) {
            continue;
        }
        let same = |e: Played<'_>| match e {
            Played::Compound(e) => e.sequence_id == k.sequence_id,
            Played::Timeline(t) => vidcut_project::nesting::sequence_id(t) == k.sequence_id,
        };
        let existing = (p.played(k.id).filter(|&e| same(e)).map(|e| e.id())).or_else(|| {
            (p.compounds.iter().find(|e| e.sequence_id == k.sequence_id)).map(|e| e.id)
        });
        if let Some(e) = existing {
            remap.insert(k.id, e);
            continue;
        }
        let new_id = p.alloc_compound_id();
        let mut copy = k.clone();
        copy.id = new_id;
        copy.removed = true;
        copy.bin.clear();
        p.compounds.push(copy);
        remap.insert(k.id, new_id);
        added.push(new_id);
    }
    for &id in &added {
        let k = p.compound_mut(id).expect("added above");
        k.sheet.tracks.each_clip(
            |c| c.compound_refs().any(|id| remap.contains_key(&id)),
            |c| {
                for cid in c.compound_refs_mut() {
                    if let Some(&new_id) = remap.get(cid) {
                        *cid = new_id;
                    }
                }
            },
        );
    }
    for tc in clips.iter_mut() {
        for cid in tc.clip.compound_refs_mut() {
            if let Some(&new_id) = remap.get(cid) {
                *cid = new_id;
            }
        }
    }
    if added.is_empty() {
        return Ok(());
    }
    for &id in &added {
        let k = p.played(id).expect("added above");
        let fps = k.sheet().fps;
        for c in k.sheet().tracks.every_clip() {
            if let Some(cid) = c.compound() {
                let child = p
                    .played(cid)
                    .ok_or_else(|| Error::invalid(format!("{}: unknown compound {cid}", c.id)))?;
                let frames = child.frames(p);
                if frames <= 0 {
                    return Err(Error::invalid(format!(
                        "{}: compound {cid} has no frames",
                        c.id
                    )));
                }
                let h = c.heard();
                let play = vidcut_project::pace::ClipPlay::new(
                    h.source_in,
                    h.phase,
                    h.pace(),
                    child.sheet().fps.over(fps),
                );
                let audio_ok = !(c.video && c.audio.is_some() && c.unretimed())
                    || vidcut_project::pace::ClipPlay::new(
                        c.source_in,
                        c.phase,
                        vidcut_project::pace::Pace::default(),
                        child.sheet().fps.over(fps),
                    )
                    .fits_clamped(c.duration, frames as f64);
                if !play.fits_clamped(c.duration, frames as f64) || !audio_ok {
                    let (lo, hi) = play.shown_range(c.duration, None);
                    return Err(Error::invalid(format!(
                        "{}: compound {cid} has frames 0..{frames}, not {lo}..{hi}",
                        c.id
                    )));
                }
            } else if !c.is_block() {
                let Some(m) = p.clip_media(&c) else {
                    return Err(Error::not_found(format!(
                        "no media {} in this project",
                        c.media().map(|m| m.to_string()).unwrap_or_default()
                    )));
                };
                if !m.is_still() {
                    let (_, limit) = p.media_limit_at(m, fps);
                    let have_end = limit.ceil() as i64;
                    let h = c.heard();
                    let play = p.clip_play_at(&h, fps);
                    if !play.fits_clamped(h.duration, limit) {
                        let (lo, hi) = play.shown_range(h.duration, None);
                        return Err(Error::invalid(format!(
                            "{}: {} has frames 0..{have_end}, not {lo}..{hi}",
                            c.id, m.id
                        )));
                    }
                }
            }
        }
    }
    let mut state = HashMap::new();
    for &id in &added {
        check_cycle_from(p, id, &mut state)?;
    }
    Ok(())
}

pub fn breadcrumbs(p: &Project) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(t) = p.timeline() {
        out.push(json!({ "kind": "timeline", "id": t.id, "name": t.name }));
    }
    for (i, oc) in p.compound_path.iter().enumerate() {
        let name = p.played(oc.compound).map_or("", |k| k.name());
        let mut entry = json!({ "kind": "compound", "depth": i, "name": name });
        match &oc.target {
            CompoundTarget::Clip { clip } => entry["clip"] = json!(clip),
            CompoundTarget::Pooled { compound } => entry["compound"] = json!(compound),
        }
        out.push(entry);
    }
    out
}

fn path_json(p: &Project) -> Value {
    json!({
        "name": p.open_compound().map_or("", |k| k.name.as_str()),
        "fps": p.fps(),
        "start_tc": p.timecode(0),
        "path": breadcrumbs(p),
    })
}

pub(crate) fn otio_has_items(v: &Value) -> bool {
    v["children"]
        .as_array()
        .into_iter()
        .flatten()
        .any(otio_node_has_items)
}

fn otio_node_has_items(v: &Value) -> bool {
    let s = v["OTIO_SCHEMA"].as_str().unwrap_or("");
    if s.starts_with("Clip.") || s.starts_with("Stack.") {
        return true;
    }
    otio_has_items(v)
}

fn collect_ids(
    p: &Project,
    skip_compound: Option<TimelineId>,
    clips: &mut HashSet<ClipId>,
    transitions: &mut HashSet<TransitionId>,
    markers: &mut HashSet<MarkerId>,
) {
    for (_, of, s) in edited::contents(p) {
        if skip_compound.is_some_and(|id| of == Some(Of::Compound(id))) {
            continue;
        }
        for t in s.tracks {
            clips.extend(t.every_clip().map(|c| c.id));
            transitions.extend(t.transitions.iter().map(|x| x.id));
            markers.extend(
                t.every_clip()
                    .flat_map(|c| c.clip.markers.iter().map(|m| m.id)),
            );
        }
        markers.extend(s.markers.iter().map(|k| k.id));
    }
    markers.extend(p.media.iter().flat_map(|m| m.markers.iter().map(|k| k.id)));
}

fn prepare_open_tracks(
    p: &mut Project,
    skip_compound: TimelineId,
    mut raw_tracks: Tracks,
    raw_markers: SharedVec<Marker>,
) -> (Vec<Track>, SharedVec<Marker>) {
    let (mut used_clips, mut used_transitions, mut used_markers) =
        (HashSet::new(), HashSet::new(), HashSet::new());
    collect_ids(
        p,
        Some(skip_compound),
        &mut used_clips,
        &mut used_transitions,
        &mut used_markers,
    );

    let has_video = raw_tracks.iter().any(|t| t.kind == TrackKind::Video);
    let fresh = (!has_video).then(|| raw_tracks.new_id());
    let (mut video, audio): (Vec<Track>, Vec<Track>) = raw_tracks
        .into_vec()
        .into_iter()
        .partition(|t| t.kind == TrackKind::Video);
    video.extend(fresh.map(|id| Track::new(id, TrackKind::Video)));
    let mut out: Vec<Track> = video.into_iter().chain(audio).collect();

    let mut renamed_clips = HashMap::new();
    for t in &mut out {
        for c in t.every_clip_mut() {
            if !used_clips.insert(c.id) {
                let id = p.alloc_clip_id();
                used_clips.insert(id);
                renamed_clips.insert(std::mem::replace(&mut c.id, id), id);
            }
            for k in &mut c.markers {
                if !used_markers.insert(k.id) {
                    k.id = p.alloc_marker_id();
                    used_markers.insert(k.id);
                }
            }
        }
        t.sort();
    }
    for t in &mut out {
        t.transitions.change(|list| {
            for x in list {
                for side in [&mut x.from, &mut x.to].into_iter().flatten() {
                    if let Some(&new) = renamed_clips.get(side) {
                        *side = new;
                    }
                }
                if !used_transitions.insert(x.id) {
                    x.id = p.alloc_transition_id();
                    used_transitions.insert(x.id);
                }
            }
        });
    }
    let mut markers = raw_markers;
    for k in &mut markers {
        if !used_markers.insert(k.id) {
            k.id = p.alloc_marker_id();
            used_markers.insert(k.id);
        }
    }
    (out, markers)
}

fn push_open(
    p: &mut Project,
    cid: TimelineId,
    target: CompoundTarget,
    missing: impl std::fmt::Display,
) -> Result<Value> {
    if p.compound_path.iter().any(|oc| oc.compound == cid) {
        return Err(Error::invalid("that compound clip is already open"));
    }
    let k = p
        .compound(cid)
        .cloned()
        .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
    if open_sequence_ids(p).contains(&k.sequence_id) {
        return Err(Error::invalid("that compound clip is already open"));
    }
    if k.sheet.tracks.is_empty() && k.kept_otio.as_ref().is_some_and(|s| otio_has_items(s)) {
        return Err(Error::invalid(format!("{missing}'s clips weren't found")));
    }
    let (tracks, markers) = prepare_open_tracks(p, cid, k.sheet.tracks, k.sheet.markers);
    if let Some(k) = p.compound_mut(cid) {
        k.sheet.tracks = tracks.into();
        k.sheet.markers = markers;
    }
    p.compound_path.push(OpenCompound {
        compound: cid,
        target,
    });
    Ok(path_json(p))
}

pub fn open_clip(p: &mut Project, sheet_id: &SheetId, id: ClipId) -> Result<Value> {
    let clip = p
        .any_clip(sheet_id, id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let Some(held) = clip.compound() else {
        return Err(Error::invalid(format!("{id} isn't a compound clip")));
    };
    if vidcut_project::nesting::is_nested(p, held) {
        super::timelines::open_id(p, held)?;
        return Ok(path_json(p));
    }
    let lead_id = block_of(p, sheet_id, id)
        .into_iter()
        .find(|&x| p.clip(sheet_id, x).is_some_and(|c| c.video))
        .unwrap_or(id);
    push_open(p, held, CompoundTarget::Clip { clip: lead_id }, lead_id)
}

pub fn open_alone(p: &mut Project, id: TimelineId) -> Result<Value> {
    if !p.compound_path.is_empty() {
        close_all(p)?;
    }
    let target = CompoundTarget::Pooled { compound: id };
    push_open(p, id, target, id)
}

pub fn open_pooled(p: &mut Project, query: &str) -> Result<Value> {
    let id = pooled_id(p, query)?;
    open_pooled_id(p, id)
}

pub fn open_pooled_id(p: &mut Project, id: TimelineId) -> Result<Value> {
    let name = p
        .played(id)
        .map_or_else(|| id.to_string(), |k| k.name().to_string());
    let target = CompoundTarget::Pooled { compound: id };
    if p.compound_path.len() == 1 && p.compound_path[0].target == target {
        return Ok(path_json(p));
    }
    if !p.compound_path.is_empty() {
        close_all(p)?;
    }
    push_open(p, id, target, &name)
}

pub fn close(p: &mut Project, to: Option<usize>) -> Result<Value> {
    if p.compound_path.is_empty() {
        return Err(Error::invalid("no compound clip is open"));
    }
    let target = to.unwrap_or(p.compound_path.len() - 1);
    if target >= p.compound_path.len() {
        return Err(Error::usage(format!("no ancestor {target} to close to")));
    }
    while p.compound_path.len() > target {
        close_one(p)?;
    }
    let name = p
        .open_compound()
        .map(|k| k.name.as_str())
        .or_else(|| p.timeline().map(|t| t.name.as_str()));
    Ok(json!({
        "open": p.open_id(),
        "name": name,
        "path": breadcrumbs(p),
    }))
}

pub fn close_all(p: &mut Project) -> Result<()> {
    while !p.compound_path.is_empty() {
        close_one(p)?;
    }
    Ok(())
}

fn normalize_tracks(mut tracks: Tracks) -> Tracks {
    let lone_empty = |kind: TrackKind| {
        let mut of_kind = tracks.iter().filter(|t| t.kind == kind);
        match (of_kind.next(), of_kind.next()) {
            (Some(one), None) => !one.has_clips() && one.transitions.is_empty(),
            _ => false,
        }
    };
    let gone = [TrackKind::Video, TrackKind::Audio].map(|kind| (kind, lone_empty(kind)));
    tracks.retain(|t| !gone.contains(&(t.kind, true)));
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    order.sort_by_key(|&i| tracks.at(i).kind != TrackKind::Video);
    tracks.arrange(&order);
    tracks
}

fn close_one(p: &mut Project) -> Result<()> {
    let cid = p
        .place_compound()
        .ok_or_else(|| Error::invalid("no compound clip is open"))?;
    let sheet_id = &SheetId::Compound(cid);
    let whole = normalize_tracks(std::mem::take(p.tracks_mut(sheet_id)));
    let empty = whole.is_empty();
    *p.tracks_mut(sheet_id) = whole;
    let inner_frames = end_of(p.tracks(sheet_id));
    if let Some(k) = p.compound_mut(cid) {
        k.frames = k.frames.max(inner_frames);
        if empty {
            k.kept_otio = None;
        }
    }
    p.compound_path.pop();
    Ok(())
}

pub enum SetTarget<'a> {
    Open,
    Pooled(&'a str),
    Clip(ClipId),
}

fn settings_with(base: &Settings, fps: Rational, drop_frame: bool) -> Settings {
    Settings {
        fps,
        drop_frame: drop_frame && fps.has_drop_frame(),
        ..base.clone()
    }
}

pub fn set(
    p: &mut Project,
    sheet_id: &SheetId,
    target: SetTarget<'_>,
    name: Option<&str>,
    tc: Option<&TimeSpec>,
) -> Result<Value> {
    if name.is_none() && tc.is_none() {
        return Err(Error::usage("give `name` or `start_tc`"));
    }
    if name.is_some_and(|n| n.trim().is_empty()) {
        return Err(Error::usage("a compound clip needs a name"));
    }
    let cid = match target {
        SetTarget::Open => p
            .place_compound()
            .ok_or_else(|| Error::invalid("no compound clip is open"))?,
        SetTarget::Pooled(query) => pooled_id(p, query)?,
        SetTarget::Clip(query_id) => {
            let (ti, ci) = locate(p, sheet_id, query_id)?;
            p.tracks(sheet_id).at(ti).clips[ci]
                .compound()
                .ok_or_else(|| Error::invalid(format!("{query_id} isn't a compound clip")))?
        }
    };
    if vidcut_project::nesting::is_nested(p, cid) {
        return Err(Error::invalid(
            "a nested timeline takes its name and timecode from its timeline",
        ));
    }
    let k = p
        .compound(cid)
        .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
    let fmt = settings_with(&p.settings, k.sheet.fps, k.sheet.counts_drop_frame());
    let frames = match tc {
        Some(tc) => fmt.start_frames(tc)?,
        None => k.sheet.start_tc,
    };
    let k = p.compound_mut(cid).expect("found above");
    k.sheet.start_tc = frames;
    if let Some(n) = name {
        k.name = n.to_string();
    }
    Ok(json!({
        "name": k.name,
        "start_tc": format_timecode(0, fmt.fps, frames, fmt.counts_drop_frame()),
        "frames": frames,
    }))
}
