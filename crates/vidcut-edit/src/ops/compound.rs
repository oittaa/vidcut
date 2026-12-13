use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

use super::{Source, clear_range, linked, locate, split_at, tracks, unlocked};
use vidcut_project::error::{Error, Result};
use vidcut_project::model::Tracks;
use vidcut_project::model::{
    Clip, ClipAudio, Clips, Compound, CompoundTarget, ElasticWave, MarkPart, Marker, Marks,
    OpenCompound, Project, Settings, Track, TrackClip, TrackKind,
};
use vidcut_project::model::{TrackView, block_clip};
use vidcut_project::nesting::{end_of, kept, length, plays_track};
use vidcut_project::shared::SharedVec;
use vidcut_project::time::{Rational, TimeSpec, format_timecode, rescale};

#[derive(Debug, Default)]
pub struct Nested {
    pub clips: Vec<String>,
    pub warnings: Vec<String>,
}

fn holds(t: TrackView<'_>, ids: &HashSet<String>) -> bool {
    t.every_clip().any(|c| ids.contains(&c.id))
}

fn extent(c: &Clip) -> (i64, i64) {
    (c.start, c.end())
}

fn span_of(p: &Project, ids: &HashSet<String>) -> (i64, i64) {
    p.tracks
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

fn lift(p: &mut Project, ids: &HashSet<String>, kind: TrackKind, first: i64) -> Tracks {
    let order = p.tracks_of(kind);
    let selected = |&i: &usize| holds(p.tracks.at(i), ids);
    let (Some(lowest), Some(highest)) = (
        order.iter().position(selected),
        order.iter().rposition(selected),
    ) else {
        return Tracks::default();
    };
    let mut lifted = Tracks::default();
    for (n, &i) in order[lowest..=highest].iter().enumerate() {
        let mut track = p.tracks.track_mut(i);
        let id = format!("{}{}", tracks::prefix(kind), n + 1);
        let mut inner = Track::new(id, kind);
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
        let within = |side: &Option<String>| side.as_ref().is_none_or(|id| ids.contains(id));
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

fn picture_target(p: &mut Project, lowest: usize, span: (i64, i64)) -> String {
    if free(p.tracks.at(lowest), span) {
        return p.tracks.at(lowest).id.clone();
    }
    tracks::insert_at(p, TrackKind::Video, lowest + 1)
}

fn sound_target(p: &mut Project, lowest: Option<String>, span: (i64, i64)) -> String {
    let order = p.tracks_of(TrackKind::Audio);
    let from = lowest
        .and_then(|id| order.iter().position(|&i| p.tracks.at(i).id == id))
        .unwrap_or(0);
    if let Some(&i) = order.get(from)
        && free_below(p.tracks.at(i), span)
    {
        return p.tracks.at(i).id.clone();
    }
    match order[from..].iter().find(|&&i| free(p.tracks.at(i), span)) {
        Some(&i) => p.tracks.at(i).id.clone(),
        None => tracks::add_track(p, TrackKind::Audio),
    }
}

fn given_name(p: &Project, name: Option<&str>) -> String {
    match name.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => {
            let made = p
                .tracks
                .every_clip()
                .filter(|c| c.video && c.compound.is_some())
                .count();
            format!("Compound Clip {}", made.max(p.compounds.len()) + 1)
        }
    }
}

pub fn nest(
    p: &mut Project,
    ids: &[String],
    name: Option<&str>,
    bin: &str,
    start_tc: i64,
) -> Result<Nested> {
    checked_bin(p, bin)?;
    if ids.is_empty() {
        return Err(Error::usage("name the clips to make a compound clip of"));
    }
    let ids = nestable(p, ids);
    if ids.is_empty() {
        return Err(Error::invalid("the clips are on locked tracks"));
    }
    let span = span_of(p, &ids);
    build(p, &ids, span, name, bin, start_tc)
}

pub fn nestable(p: &Project, ids: &[String]) -> HashSet<String> {
    linked::with_ties(p, ids)
        .into_iter()
        .filter(|id| {
            p.find_clip(id)
                .is_some_and(|(ti, _)| !p.tracks.at(ti).locked)
        })
        .collect()
}

fn checked_bin(p: &Project, bin: &str) -> Result<()> {
    if bin.is_empty() || p.bins.iter().any(|b| b == bin) {
        return Ok(());
    }
    Err(Error::not_found(format!("no bin {bin}")))
}

pub fn pool_range(
    p: &mut Project,
    span: (i64, i64),
    name: Option<&str>,
    bin: &str,
    start_tc: i64,
) -> Result<(String, Vec<String>)> {
    checked_bin(p, bin)?;
    let mut copy = p.clone();
    let nested = nest_range(&mut copy, span, name, bin, start_tc)?;
    let mut made = copy.compounds.pop().expect("a nest keeps a copy");
    let id = p.alloc_compound_id();
    made.id = id.clone();
    p.compounds.push(made);
    Ok((id, nested.warnings))
}

pub fn remove_pooled(p: &mut Project, id: &str) -> Result<()> {
    if p.pooled_compound(id).is_none() {
        return Err(Error::not_found(format!("no compound clip {id}")));
    }
    if p.compound_path
        .first()
        .is_some_and(|c| matches!(&c.target, CompoundTarget::Pooled { compound } if compound == id))
    {
        close_all(p)?;
    }
    if let Some(k) = p.compound_mut(id) {
        k.removed = true;
        k.bin.clear();
    }
    Ok(())
}

pub(crate) fn landed(p: &mut Project, ids: Vec<String>, src: &Source) -> Result<Vec<String>> {
    if !src.decompose {
        return linked::with_sound(p, ids, src);
    }
    let mut blocks = Vec::new();
    for id in &ids {
        let (ti, ci) = locate(p, id)?;
        blocks.push((
            p.tracks.at(ti).id.clone(),
            p.tracks.clips_mut(ti).remove(ci),
        ));
    }
    spread_blocks(p, blocks, src)
}

pub(crate) fn spread_blocks(
    p: &mut Project,
    blocks: Vec<(String, Clip)>,
    src: &Source,
) -> Result<Vec<String>> {
    let audio = p.tracks_of(TrackKind::Audio).len();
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
            (&block, &block),
            hosts,
            &[],
            Lay::OnEdit,
            &src.inner_tracks,
        )?);
    }
    vidcut_project::transitions::prune(p);
    while p.tracks_of(TrackKind::Audio).len() > audio
        && (p.tracks.last()).is_some_and(|t| t.kind == TrackKind::Audio && !t.has_clips())
    {
        p.tracks.remove(p.tracks.len() - 1);
    }
    if made.is_empty() {
        return Err(Error::invalid(
            "the marked part of the compound clip holds no clips",
        ));
    }
    Ok(made)
}

pub fn pooled_id(p: &Project, query: &str) -> Result<String> {
    p.pool_compounds()
        .find(|x| x.id == query)
        .or_else(|| p.pool_compounds().find(|x| x.name == query))
        .map(|x| x.id.clone())
        .ok_or_else(|| Error::not_found(format!("no compound clip {query:?}")))
}

pub fn set_marks(
    p: &mut Project,
    id: &str,
    part: Option<MarkPart>,
    mark_in: Option<Option<i64>>,
    mark_out: Option<Option<i64>>,
) -> Result<Marks> {
    let k = p
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let open = p.checked_out_compound() == Some(id);
    let frames = length(p, k);
    let held = p.compound_sheet(k).marks;
    let marks = super::merged_marks(held, part, mark_in, mark_out, frames, &k.name)?;
    match open {
        true => p.marks = marks.clone(),
        false => p.compound_mut(id).expect("found above").marks = marks.clone(),
    }
    Ok(marks)
}

pub fn marked(p: &Project, k: &Compound) -> (i64, i64) {
    let marks = p.compound_sheet(k).marks;
    let len = length(p, k);
    (
        marks.mark_in.unwrap_or(0).min(len),
        marks.mark_out.unwrap_or(len).min(len),
    )
}

pub fn host_span(p: &Project, k: &Compound, (a, b): (i64, i64)) -> (i64, i64) {
    let to = p.fps();
    (
        rescale(a, k.fps, to),
        rescale(b, k.fps, to).min(p.compound_frames(k)),
    )
}

pub fn placeable(p: &Project, id: &str) -> Result<i64> {
    let item = p
        .pooled_compound(id)
        .ok_or_else(|| Error::not_found(format!("no compound clip {id}")))?;
    let open_ids = open_ids(p);
    let open_seq = open_sequence_ids(p);
    if (!open_ids.is_empty() || !open_seq.is_empty())
        && holds_compound(p, &item.id, &open_ids, &open_seq)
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

fn cut_every_track(p: &mut Project, points: [i64; 2]) {
    for ti in 0..p.tracks.len() {
        if p.tracks.at(ti).locked {
            continue;
        }
        super::layers::each_row(p, ti, |p| {
            for at in points {
                split_at(p, ti, at);
            }
        });
    }
    for at in points {
        super::subtitles::cut_all(p, at);
    }
}

pub fn nest_range(
    p: &mut Project,
    (a, b): (i64, i64),
    name: Option<&str>,
    bin: &str,
    start_tc: i64,
) -> Result<Nested> {
    checked_bin(p, bin)?;
    if a >= b {
        return Err(Error::usage(format!("empty range {a}..{b}")));
    }
    let within = |c: &Clip| c.start < b && c.end() > a;
    let locked = |t: TrackView<'_>| t.locked && t.every_clip().any(within);
    if !p
        .tracks
        .iter()
        .any(|t| !t.locked && t.every_clip().any(within))
    {
        return Err(Error::invalid(if p.tracks.iter().any(locked) {
            "the clips between In and Out are on locked tracks"
        } else {
            "no clips between In and Out"
        }));
    }
    cut_every_track(p, [a, b]);
    let ids: HashSet<String> = p
        .tracks
        .iter()
        .filter(|t| !t.locked)
        .flat_map(TrackView::every_clip)
        .filter(|c| c.start >= a && c.end() <= b)
        .map(|c| c.id.clone())
        .collect();
    linked::end_lone(p);
    build(p, &ids, (a, b), name, bin, start_tc)
}

fn build(
    p: &mut Project,
    ids: &HashSet<String>,
    span: (i64, i64),
    name: Option<&str>,
    bin: &str,
    start_tc: i64,
) -> Result<Nested> {
    let frames = span.1 - span.0;
    let name = given_name(p, name);
    let lowest_picture = p
        .tracks_of(TrackKind::Video)
        .into_iter()
        .find(|&i| holds(p.tracks.at(i), ids));
    let lowest_sound = p
        .tracks_of(TrackKind::Audio)
        .into_iter()
        .find(|&i| holds(p.tracks.at(i), ids))
        .map(|i| p.tracks.at(i).id.clone());
    let mut whole = lift(p, ids, TrackKind::Video, span.0);
    whole.append(lift(p, ids, TrackKind::Audio, span.0));
    let (picture, sound) = (picture_tracks(&whole), sound_tracks(&whole));
    let cid = p.alloc_compound_id();
    let seq_id = vidcut_project::otio_json::stack_id(&json!({
        "id": cid,
        "name": name,
        "frames": frames,
        "tracks": whole,
    }));
    let mut clips = Vec::new();
    let link = (!picture.is_empty() && !sound.is_empty()).then(|| p.free_link());
    let mut put = |p: &mut Project, track: String, video: bool| {
        let mut host = block_clip(p.alloc_clip_id(), (span.0, frames), None, None, false);
        host.video = video;
        host.audio = (!video).then(|| ClipAudio::of(0));
        host.compound = Some(cid.clone());
        host.link = link;
        clips.push(host.id.clone());
        let mut t = p.rows_mut(&track).expect("a track of the project");
        t.clips().push(host);
        t.clips().sort();
    };
    if !picture.is_empty() {
        let lowest = lowest_picture.expect("a picture comes from a video track");
        let track = picture_target(p, lowest, span);
        put(p, track, true);
    }
    if !sound.is_empty() {
        let track = sound_target(p, lowest_sound, span);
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
        fps,
        drop_frame,
        start_tc,
        frames,
        tracks: whole,
        marks: Marks::default(),
        markers: Default::default(),
        kept_otio: None,
        multicam: false,
        multicam_audio: Default::default(),
    });
    let mut warnings = Vec::new();
    let dropped = vidcut_project::transitions::prune(p);
    if dropped > 0 {
        warnings.push(vidcut_project::transitions::dropped(dropped));
    }
    Ok(Nested { clips, warnings })
}

pub fn leads(p: &Project, ids: &[String]) -> Vec<String> {
    let mut held = HashSet::new();
    let mut kept: Vec<String> = Vec::new();
    for id in ids {
        if !block_of(p, id).iter().any(|x| held.contains(x.as_str())) {
            held.insert(id.as_str());
            kept.push(id.clone());
        }
    }
    kept
}

pub fn block_of(p: &Project, id: &str) -> Vec<String> {
    let mut block = vec![id.to_string()];
    let Some(c) = p.clip(id).filter(|c| c.compound.is_some()) else {
        return block;
    };
    let mut kin: Vec<(usize, &Clip)> = (p.tied(id).iter().chain(&block))
        .filter_map(|x| Some((p.find_clip(x)?.0, p.clip(x)?)))
        .filter(|(_, x)| x.compound == c.compound)
        .collect();
    kin.sort_by_key(|(ti, x)| (*ti, x.start));
    let pictured = kin.iter().any(|(_, x)| x.video);
    let first = kin[0].0;
    let leads: Vec<Vec<&Clip>> = kin
        .chunk_by(|a, b| a.0 == b.0)
        .map(|t| {
            let leads = t.iter().filter(|(ti, x)| match pictured {
                true => x.video,
                false => *ti == first,
            });
            leads.map(|(_, x)| *x).collect()
        })
        .filter(|t: &Vec<&Clip>| !t.is_empty())
        .collect();
    let lead = |x: &Clip| match leads.iter().flatten().find(|l| l.id == x.id) {
        Some(own) => Some(&own.id),
        None => linked::lead_of(x, &leads).map(|l| &l.id),
    };
    let own = lead(c);
    let same = |x: &&Clip| x.id != id && own.is_some() && lead(x) == own;
    block.extend((kin.iter().map(|(_, x)| *x).filter(same)).map(|x| x.id.clone()));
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
    inner: TrackView<'_>,
    (n, host): (usize, Option<usize>),
    span: (i64, i64),
    lay: Lay,
) -> Result<usize> {
    let had = p.tracks_of(inner.kind).len();
    let ti = tracks::nth(p, inner.kind, n);
    let made = match lay {
        Lay::OnEdit => {
            unlocked(p, ti)?;
            false
        }
        Lay::InPlace => {
            let t = p.tracks.at(ti);
            let fits = free(t, span) || (host == Some(n) && free_below(t, span));
            if !fits {
                tracks::insert_at(p, inner.kind, ti);
            }
            !fits
        }
    };
    if made || p.tracks.at(ti).number() > had {
        p.tracks.head_mut(ti).format = inner.format;
    }
    Ok(ti)
}

fn pieces(block: &Clip) -> Vec<Clip> {
    let cut = vidcut_project::nesting::stretches(block, TrackKind::Audio);
    match cut.is_empty() {
        true => vec![block.clone()],
        false => cut,
    }
}

fn shown(row: Clips<'_>, parts: &[Clip]) -> Vec<Clip> {
    let inside = row.iter().flat_map(|x| {
        let on = parts
            .iter()
            .map(move |part| vidcut_project::nesting::inside(x, part));
        on.flatten().map(|(y, _)| y)
    });
    inside.collect()
}

fn shows(inner: TrackView<'_>, parts: &[Clip]) -> bool {
    inner.rows().any(|row| !shown(row, parts).is_empty())
}

fn row_over(p: &mut Project, ti: usize, below: usize, clips: &[Clip]) -> usize {
    let k = below + 1;
    let open = (p.tracks.at(ti).row(k))
        .is_some_and(|row| clips.iter().all(|c| !row.any_within(c.start, c.end())));
    if !open {
        p.tracks.track_mut(ti).insert_layer(below, Vec::new());
    }
    k
}

fn put_back(
    p: &mut Project,
    (ti, lay): (usize, Lay),
    inner: TrackView<'_>,
    parts: &[Clip],
    made: &mut Vec<String>,
    all_renamed: &mut HashMap<String, String>,
) {
    let mut renamed = HashMap::new();
    let fresh = (parts.first().and_then(|c| c.compound.as_deref()))
        .is_some_and(|id| vidcut_project::nesting::is_nested(p, id));
    let rows: Vec<Vec<Clip>> = inner.rows().map(|row| shown(row, parts)).collect();
    if lay == Lay::OnEdit {
        for y in rows.iter().flatten() {
            clear_range(p, ti, y.start, y.end());
        }
    }
    let mut at = 0;
    for (layer, clips) in rows.into_iter().enumerate() {
        if layer > 0 && !clips.is_empty() {
            at = row_over(p, ti, at, &clips);
        }
        for mut y in clips {
            if fresh || p.any_clip(&y.id).is_some() {
                let id = p.alloc_clip_id();
                renamed.insert(y.id.clone(), id.clone());
                all_renamed.insert(y.id.clone(), id.clone());
                y.id = id;
            }
            for k in &mut y.markers {
                if fresh || p.marker(&k.id).is_some() {
                    k.id = p.alloc_marker_id();
                }
            }
            made.push(y.id.clone());
            p.tracks.row_mut(ti, at).place(y);
        }
    }
    for x in &inner.transitions {
        let mut x = x.clone();
        for side in [&mut x.from, &mut x.to].into_iter().flatten() {
            if let Some(id) = renamed.get(side) {
                side.clone_from(id);
            }
        }
        if fresh
            || p.tracks
                .iter()
                .flat_map(|t| &t.head.transitions)
                .any(|t| t.id == x.id)
        {
            x.id = p.alloc_transition_id();
        }
        p.tracks.head_mut(ti).transitions.push(x);
    }
}

pub fn unnest(
    p: &mut Project,
    id: &str,
    lay: Lay,
    warnings: &mut Vec<String>,
) -> Result<(Clip, Vec<String>)> {
    let parts = block_of(p, id);
    for x in &parts {
        locate(p, x)?;
    }
    let mut hosts = Vec::new();
    for x in &parts {
        let (ti, ci) = locate(p, x)?;
        hosts.push((
            p.tracks.at(ti).id.clone(),
            p.tracks.clips_mut(ti).remove(ci),
        ));
    }
    let lead = hosts.iter().find(|(_, c)| c.video).unwrap_or(&hosts[0]);
    let block = lead.1.clone();
    let picture = hosts.iter().find(|(_, c)| c.video).map(|(t, _)| t.as_str());
    let audio_hosts: Vec<(&str, &Clip)> = hosts
        .iter()
        .filter(|(_, c)| !c.video)
        .map(|(t, c)| (t.as_str(), c))
        .collect();
    let heard = audio_hosts
        .first()
        .map_or_else(|| block.clone(), |(_, c)| (*c).clone());
    let made = spread(
        p,
        (&block, &heard),
        (picture, audio_hosts.first().map(|(t, _)| *t)),
        &audio_hosts,
        lay,
        &BTreeMap::new(),
    )?;
    let dropped = vidcut_project::transitions::prune(p);
    if dropped > 0 {
        warnings.push(vidcut_project::transitions::dropped(dropped));
    }
    Ok((block, made))
}

fn remap_multicam_audio(p: &Project, inner: TrackView<'_>, sound_channels: &[u32]) -> Tracks {
    let rows = inner.rows().count();
    let mut passes: Vec<(Vec<Vec<Clip>>, usize)> = Vec::new();
    let mut put = |pass: usize, width: usize, row: usize, c: Clip| {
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
            let Some(m) = p.media(&y.media).filter(|_| !chs.is_empty()) else {
                put(0, inner.format.channels(), row, y.clone());
                continue;
            };
            let streams = vidcut_project::model::streams_of(&m.info, chs);
            for (pass, (stream, chs, _)) in streams.into_iter().enumerate() {
                let mut cp = y.clone();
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
    (block, heard): (&Clip, &Clip),
    (picture, sound): (Option<&str>, Option<&str>),
    audio_hosts: &[(&str, &Clip)],
    lay: Lay,
    inner_tracks: &BTreeMap<String, Option<String>>,
) -> Result<Vec<String>> {
    let cid = block.compound.as_deref().expect("a compound clip");
    let mut k = p.compound(cid).expect("compound exists").clone();
    if let Some(r) = vidcut_project::conform::Rates::new(k.fps, p.fps()) {
        for ti in 0..k.tracks.len() {
            vidcut_project::conform::track(p, k.tracks.track_mut(ti), r);
        }
    }
    let mut links = linked::Relink::new(p);
    let mut made = Vec::new();
    let mut all_renamed = HashMap::new();
    let mut taken = HashSet::new();
    if k.multicam && !audio_hosts.is_empty() && inner_tracks.is_empty() {
        let shown = pieces(block);
        if let Some(base) = picture {
            for inner in k
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Video && plays_track(&k, block, *t))
            {
                if !shows(inner, &shown) {
                    continue;
                }
                let n = slot(base);
                let ti = target(p, inner, (n, Some(n)), (block.start, block.end()), lay)?;
                put_back(p, (ti, lay), inner, &shown, &mut made, &mut all_renamed);
            }
        }
        for &(base, host) in audio_hosts {
            let played = pieces(&host.heard());
            let own = slot(base);
            let mut next_slot = own;
            for inner in k
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Audio && plays_track(&k, host, *t))
            {
                let remapped = remap_multicam_audio(p, inner, &host.sound_channels);
                for pass in &remapped {
                    if !shows(pass, &played) {
                        continue;
                    }
                    while !taken.insert((false, next_slot)) {
                        next_slot += 1;
                    }
                    let at = (next_slot, Some(own));
                    let ti = target(p, pass, at, (host.start, host.end()), lay)?;
                    put_back(p, (ti, lay), pass, &played, &mut made, &mut all_renamed);
                    next_slot += 1;
                }
            }
        }
    } else {
        let source = match (picture, sound) {
            (Some(_), Some(_)) => k.tracks.clone(),
            (Some(_), None) => picture_tracks(&k.tracks),
            _ => sound_tracks(&k.tracks),
        };
        let mut source = source;
        if k.multicam {
            source.retain(|t| match t.kind {
                TrackKind::Video => plays_track(&k, block, t),
                TrackKind::Audio => plays_track(&k, heard, t),
            });
            for t in source.heads_mut() {
                t.id = format!("{}1", &t.id[..1]);
            }
        }
        let (shown, played) = (pieces(block), pieces(&heard.heard()));
        for inner in &source {
            let (base, host, parts) = match inner.kind {
                TrackKind::Video => (picture, block, &shown),
                TrackKind::Audio => (sound, heard, &played),
            };
            if !shows(inner, parts) {
                continue;
            }
            let n = match (inner_tracks.get(&inner.id), base) {
                (Some(None), _) | (None, None) => continue,
                (Some(Some(to)), _) => slot(to),
                (None, Some(base)) => slot(base) + inner.number() - 1,
            };
            if !taken.insert((inner.kind == TrackKind::Video, n)) {
                return Err(Error::invalid(format!(
                    "two tracks inside {} go to {}{}",
                    k.name,
                    &inner.id[..1],
                    n + 1
                )));
            }
            let at = (n, base.map(slot));
            let ti = target(p, inner, at, (host.start, host.end()), lay)?;
            put_back(p, (ti, lay), inner, parts, &mut made, &mut all_renamed);
        }
    }
    super::motion::remap_follows(p, &made, false, &all_renamed);
    let keyed = |c: &Clip| c.speed.as_ref().is_some_and(|s| s.sections.len() > 1);
    let mode = keyed(heard).then(|| {
        heard
            .audio
            .as_ref()
            .map_or(ElasticWave::Voice, |a| a.elastic_wave)
    });
    for id in &made {
        if let Some(at) = p.tracks.find(id) {
            let mut c = p.tracks.edit(at);
            links.clip(&mut c);
            if let (true, Some(w), Some(a)) = (keyed(&c), mode, c.audio.as_mut())
                && a.elastic_wave.is_off()
            {
                a.elastic_wave = w;
            }
        }
    }
    if vidcut_project::nesting::is_nested(p, cid) && p.compound_path.is_empty() {
        spread_subtitles(p, cid, k.fps, block, lay)?;
    }
    Ok(made)
}

fn spread_subtitles(
    p: &mut Project,
    cid: &str,
    inner_fps: vidcut_project::time::Rational,
    block: &Clip,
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
                if let Some(m) = super::nested::map_cue(q, part) {
                    mapped.push(m);
                }
            }
        }
        if mapped.is_empty() {
            continue;
        }
        let any_shown = p.subtitles.iter().any(|t| t.shown);
        let mut fresh_track = false;
        let si = if next_slot >= p.subtitles.len() {
            while p.subtitles.len() <= next_slot {
                super::subtitles::add_track(p, None);
                p.subtitles.last_mut().expect("added").shown = false;
            }
            let t = &mut p.subtitles[next_slot];
            t.name = sub.name.clone();
            t.language = sub.language.clone();
            t.style = sub.style.clone();
            t.shown = !any_shown && sub.shown;
            fresh_track = true;
            next_slot
        } else {
            match lay {
                Lay::OnEdit => {
                    super::subtitles::unlocked(p, next_slot)?;
                    super::subtitles::overwrite(p, next_slot, [(block.start, block.end())]);
                    next_slot
                }
                Lay::InPlace => {
                    let busy = p.subtitles[next_slot].locked
                        || p.subtitles[next_slot]
                            .cues
                            .iter()
                            .any(|c| c.start < block.end() && c.end() > block.start);
                    if busy {
                        let mut tr = vidcut_project::model::SubtitleTrack::new(format!(
                            "S{}",
                            next_slot + 1
                        ));
                        tr.name = sub.name.clone();
                        tr.language = sub.language.clone();
                        tr.style = sub.style.clone();
                        tr.shown = !any_shown && sub.shown;
                        fresh_track = true;
                        super::subtitles::insert_track_at(p, next_slot, tr)
                    } else {
                        next_slot
                    }
                }
            }
        };
        if !fresh_track && p.subtitles[si].style != sub.style {
            for m in &mut mapped {
                let merged = sub.style.for_cue(m.style.as_ref());
                m.style = (!merged.is_empty()).then_some(merged);
            }
        }
        for m in &mut mapped {
            m.id = p.alloc_cue_id();
        }
        super::subtitles::place_cues(&mut p.subtitles[si], mapped);
        next_slot += 1;
    }
    Ok(())
}

pub fn path_ids(p: &Project) -> impl Iterator<Item = String> + '_ {
    p.compound_path.iter().map(|c| c.compound.clone())
}

pub(crate) fn open_ids(p: &Project) -> HashSet<String> {
    path_ids(p).chain(p.open_id().map(str::to_string)).collect()
}

pub fn open_sequence_ids(p: &Project) -> HashSet<String> {
    path_ids(p)
        .filter_map(|id| p.compound(&id).map(|k| k.sequence_id.clone()))
        .collect()
}

fn holds_compound_inner(
    p: &Project,
    cid: &str,
    open_ids: &HashSet<String>,
    open_seq: &HashSet<String>,
    seen: &mut HashSet<String>,
) -> bool {
    if open_ids.contains(cid) || !seen.insert(cid.to_string()) {
        return open_ids.contains(cid);
    }
    let Some(k) = p.compound(cid) else {
        return false;
    };
    if open_seq.contains(&k.sequence_id)
        || k.kept_otio
            .as_ref()
            .is_some_and(|s| vidcut_project::otio_json::stack_holds_any(s, open_seq))
    {
        return true;
    }
    p.compound_tracks(k)
        .compounds_held()
        .any(|inner| holds_compound_inner(p, inner, open_ids, open_seq, seen))
}

pub(crate) fn holds_compound(
    p: &Project,
    cid: &str,
    open_ids: &HashSet<String>,
    open_seq: &HashSet<String>,
) -> bool {
    any_holds(p, [cid], open_ids, open_seq)
}

pub(crate) fn any_holds<'a>(
    p: &Project,
    ids: impl IntoIterator<Item = &'a str>,
    open_ids: &HashSet<String>,
    open_seq: &HashSet<String>,
) -> bool {
    let mut seen = HashSet::new();
    (ids.into_iter()).any(|cid| holds_compound_inner(p, cid, open_ids, open_seq, &mut seen))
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

pub fn check_clips_no_cycle(p: &Project, clip_ids: &[String]) -> Result<()> {
    let open_ids = open_ids(p);
    let open_seq = open_sequence_ids(p);
    if open_ids.is_empty() && open_seq.is_empty() {
        return Ok(());
    }
    let clips = clip_ids.iter().filter_map(|id| p.any_clip(id));
    if any_holds(p, clips.flat_map(Clip::compound_refs), &open_ids, &open_seq) {
        return Err(Error::invalid("a compound clip cannot hold itself"));
    }
    Ok(())
}

pub fn copied_compounds(p: &Project, clips: &[TrackClip]) -> Vec<Compound> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut pending: Vec<String> = (clips.iter())
        .flat_map(|tc| tc.clip.compound_refs().map(str::to_string))
        .collect();
    while let Some(cid) = pending.pop() {
        if !seen.insert(cid.clone()) {
            continue;
        }
        let Some(k) = p.compound(&cid) else {
            continue;
        };
        let sheet = p.compound_sheet(k);
        pending.extend(sheet.tracks.compounds_held().map(str::to_string));
        let mut copy = k.clone();
        copy.tracks = sheet.tracks.to_vec().into();
        copy.marks = sheet.marks.clone();
        out.push(copy);
    }
    out
}

fn check_cycle_from<'a>(
    p: &'a Project,
    cid: &'a str,
    state: &mut HashMap<&'a str, u8>,
) -> Result<()> {
    match state.get(cid).copied() {
        Some(1) => return Err(Error::invalid("a compound clip cannot hold itself")),
        Some(_) => return Ok(()),
        None => {}
    }
    state.insert(cid, 1);
    if let Some(k) = p.compound(cid) {
        for inner in p.compound_tracks(k).compounds_held() {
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
    let mut remap: HashMap<String, String> = HashMap::new();
    let mut added = Vec::new();
    for k in compounds {
        if remap.contains_key(&k.id) {
            continue;
        }
        let existing = p
            .compound(&k.id)
            .filter(|e| e.sequence_id == k.sequence_id)
            .or_else(|| p.compounds.iter().find(|e| e.sequence_id == k.sequence_id));
        if let Some(e) = existing {
            remap.insert(k.id.clone(), e.id.clone());
            continue;
        }
        let new_id = p.alloc_compound_id();
        let mut copy = k.clone();
        copy.id = new_id.clone();
        copy.removed = true;
        copy.bin.clear();
        p.compounds.push(copy);
        remap.insert(k.id.clone(), new_id.clone());
        added.push(new_id);
    }
    for id in &added {
        let k = p.compound_mut(id).expect("added above");
        k.tracks.each_clip(
            |c| c.compound_refs().any(|id| remap.contains_key(id)),
            |c| {
                for cid in c.compound_refs_mut() {
                    if let Some(new_id) = remap.get(cid.as_str()) {
                        cid.clone_from(new_id);
                    }
                }
            },
        );
    }
    for tc in clips.iter_mut() {
        for cid in tc.clip.compound_refs_mut() {
            if let Some(new_id) = remap.get(cid.as_str()) {
                cid.clone_from(new_id);
            }
        }
    }
    if added.is_empty() {
        return Ok(());
    }
    for id in &added {
        let k = p.compound(id).expect("added above");
        for c in k.tracks.every_clip() {
            if let Some(cid) = &c.compound {
                let child = p
                    .compound(cid)
                    .ok_or_else(|| Error::invalid(format!("{}: unknown compound {cid}", c.id)))?;
                let (lo, hi) = c.shown();
                let frames = vidcut_project::time::rescale(child.frames, child.fps, k.fps);
                if lo < 0 || hi > frames {
                    return Err(Error::invalid(format!(
                        "{}: source {lo}..{hi} outside its compound (0..{frames})",
                        c.id
                    )));
                }
            } else if !c.is_block() && p.media(&c.media).is_none() {
                return Err(Error::not_found(format!(
                    "no media {} in this project",
                    c.media
                )));
            }
        }
    }
    let mut state = HashMap::new();
    for id in &added {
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
        let name = p.compound(&oc.compound).map_or("", |k| k.name.as_str());
        let mut entry = json!({ "kind": "compound", "depth": i, "name": name });
        match &oc.target {
            CompoundTarget::Clip { clip } => entry["clip"] = json!(clip),
            CompoundTarget::Pooled { compound } => entry["compound"] = json!(compound),
        }
        out.push(entry);
    }
    out
}

pub fn path_json(p: &Project) -> Value {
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
    skip_compound: Option<&str>,
    clips: &mut HashSet<String>,
    transitions: &mut HashSet<String>,
    markers: &mut HashSet<String>,
) {
    let mut scan = |ts: &Tracks, ms: &mut HashSet<String>| {
        for t in ts {
            clips.extend(t.every_clip().map(|c| c.id.clone()));
            transitions.extend(t.transitions.iter().map(|x| x.id.clone()));
            ms.extend(
                t.every_clip()
                    .flat_map(|c| c.markers.iter().map(|m| m.id.clone())),
            );
        }
    };
    scan(&p.tracks, markers);
    markers.extend(p.markers.iter().map(|k| k.id.clone()));
    markers.extend(
        p.media
            .iter()
            .flat_map(|m| m.markers.iter().map(|k| k.id.clone())),
    );
    let open_tl = p.checked_out_timeline();
    for t in &p.timelines {
        if Some(t.id.as_str()) == open_tl {
            continue;
        }
        scan(&t.tracks, markers);
        markers.extend(t.markers.iter().map(|k| k.id.clone()));
    }
    let open_k = p.checked_out_compound();
    for k in &p.compounds {
        if Some(k.id.as_str()) == open_k || Some(k.id.as_str()) == skip_compound {
            continue;
        }
        scan(&k.tracks, markers);
        markers.extend(k.markers.iter().map(|m| m.id.clone()));
    }
}

fn renumber_list(video: &mut [Track], audio: &mut [Track]) {
    for (n, t) in video.iter_mut().enumerate() {
        t.id = format!("V{}", n + 1);
    }
    for (n, t) in audio.iter_mut().enumerate() {
        t.id = format!("A{}", n + 1);
    }
}

fn prepare_open_tracks(
    p: &mut Project,
    skip_compound: &str,
    raw_tracks: Vec<Track>,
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

    let (mut video, mut audio): (Vec<Track>, Vec<Track>) = raw_tracks
        .into_iter()
        .partition(|t| t.kind == TrackKind::Video);
    if video.is_empty() {
        video.push(Track::new("V1", TrackKind::Video));
    }
    renumber_list(&mut video, &mut audio);
    let mut out: Vec<Track> = video.into_iter().chain(audio).collect();

    let mut renamed_clips = HashMap::new();
    for t in &mut out {
        for c in t.every_clip_mut() {
            if !used_clips.insert(c.id.clone()) {
                let id = p.alloc_clip_id();
                used_clips.insert(id.clone());
                renamed_clips.insert(std::mem::replace(&mut c.id, id.clone()), id);
            }
            for k in &mut c.markers {
                if !used_markers.insert(k.id.clone()) {
                    k.id = p.alloc_marker_id();
                    used_markers.insert(k.id.clone());
                }
            }
        }
        t.sort();
    }
    for t in &mut out {
        t.transitions.change(|list| {
            for x in list {
                for side in [&mut x.from, &mut x.to].into_iter().flatten() {
                    if let Some(new) = renamed_clips.get(side) {
                        side.clone_from(new);
                    }
                }
                if !used_transitions.insert(x.id.clone()) {
                    x.id = p.alloc_transition_id();
                    used_transitions.insert(x.id.clone());
                }
            }
        });
    }
    let mut markers = raw_markers;
    for k in &mut markers {
        if !used_markers.insert(k.id.clone()) {
            k.id = p.alloc_marker_id();
            used_markers.insert(k.id.clone());
        }
    }
    (out, markers)
}

fn push_open(p: &mut Project, cid: String, target: CompoundTarget, missing: &str) -> Result<Value> {
    if p.compound_path.iter().any(|oc| oc.compound == cid) {
        return Err(Error::invalid("that compound clip is already open"));
    }
    let k = p
        .compound(&cid)
        .cloned()
        .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
    if open_sequence_ids(p).contains(&k.sequence_id) {
        return Err(Error::invalid("that compound clip is already open"));
    }
    if k.tracks.is_empty() && k.kept_otio.as_ref().is_some_and(|s| otio_has_items(s)) {
        return Err(Error::invalid(format!("{missing}'s clips weren't found")));
    }
    let (tracks, markers) = prepare_open_tracks(p, &cid, k.tracks.into_vec(), k.markers);
    if let Some(k) = p.compound_mut(&cid) {
        k.tracks = tracks.into();
        k.markers = markers;
    }
    p.check_in();
    p.compound_path.push(OpenCompound {
        compound: cid,
        target,
    });
    p.check_out();
    Ok(path_json(p))
}

pub fn open_clip(p: &mut Project, id: &str) -> Result<Value> {
    let clip = p
        .any_clip(id)
        .ok_or_else(|| Error::not_found(format!("no clip {id}")))?;
    let Some(held) = clip.compound.clone() else {
        return Err(Error::invalid(format!("{id} isn't a compound clip")));
    };
    if vidcut_project::nesting::is_nested(p, &held) {
        super::timelines::open(p, &held)?;
        return Ok(path_json(p));
    }
    let lead_id = block_of(p, id)
        .into_iter()
        .find(|x| p.clip(x).is_some_and(|c| c.video))
        .unwrap_or_else(|| id.to_string());
    push_open(
        p,
        held,
        CompoundTarget::Clip {
            clip: lead_id.clone(),
        },
        &lead_id,
    )
}

pub fn open_alone(p: &mut Project, id: &str) -> Result<Value> {
    if !p.compound_path.is_empty() {
        close_all(p)?;
    }
    let target = CompoundTarget::Pooled {
        compound: id.to_string(),
    };
    push_open(p, id.to_string(), target, id)
}

pub fn open_pooled(p: &mut Project, query: &str) -> Result<Value> {
    let id = pooled_id(p, query)?;
    let found = (
        id.clone(),
        p.compound(&id).map(|k| k.name.clone()).unwrap_or(id),
    );
    if p.compound_path.len() == 1
        && matches!(&p.compound_path[0].target, CompoundTarget::Pooled { compound } if compound == &found.0)
    {
        return Ok(path_json(p));
    }
    if !p.compound_path.is_empty() {
        close_all(p)?;
    }
    let cid = found.0.clone();
    push_open(
        p,
        cid,
        CompoundTarget::Pooled { compound: found.0 },
        &found.1,
    )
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

fn normalize_tracks(tracks: Vec<Track>) -> Vec<Track> {
    let (mut video, mut audio): (Vec<Track>, Vec<Track>) =
        tracks.into_iter().partition(|t| t.kind == TrackKind::Video);
    for list in [&mut video, &mut audio] {
        if let [one] = &list[..]
            && !one.has_clips()
            && one.transitions.is_empty()
        {
            list.clear();
        }
    }
    renumber_list(&mut video, &mut audio);
    video.into_iter().chain(audio).collect()
}

fn close_one(p: &mut Project) -> Result<()> {
    let cid = p
        .checked_out_compound()
        .map(str::to_string)
        .ok_or_else(|| Error::invalid("no compound clip is open"))?;
    let whole = normalize_tracks(std::mem::take(&mut p.tracks).into_vec());
    let empty = whole.is_empty();
    p.tracks = whole.into();
    let inner_frames = end_of(&p.tracks);
    p.subtitles.clear();
    if let Some(k) = p.compound_mut(&cid) {
        k.frames = k.frames.max(inner_frames);
        if empty {
            k.kept_otio = None;
        }
    }
    p.check_in();
    p.compound_path.pop();
    p.check_out();
    Ok(())
}

pub enum SetTarget<'a> {
    Open,
    Pooled(&'a str),
    Clip(&'a str),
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
            .checked_out_compound()
            .ok_or_else(|| Error::invalid("no compound clip is open"))?
            .to_string(),
        SetTarget::Pooled(query) => pooled_id(p, query)?,
        SetTarget::Clip(query_id) => {
            let (ti, ci) = locate(p, query_id)?;
            p.tracks.at(ti).clips[ci]
                .compound
                .clone()
                .ok_or_else(|| Error::invalid(format!("{query_id} isn't a compound clip")))?
        }
    };
    if vidcut_project::nesting::is_nested(p, &cid) {
        return Err(Error::invalid(
            "a nested timeline takes its name and timecode from its timeline",
        ));
    }
    let k = p
        .compound(&cid)
        .ok_or_else(|| Error::not_found(format!("no compound clip {cid}")))?;
    let fmt = settings_with(&p.settings, k.fps, k.counts_drop_frame());
    let frames = match tc {
        Some(tc) => fmt.start_frames(tc)?,
        None => k.start_tc,
    };
    let k = p.compound_mut(&cid).expect("found above");
    k.start_tc = frames;
    if let Some(n) = name {
        k.name = n.to_string();
    }
    Ok(json!({
        "name": k.name,
        "start_tc": format_timecode(0, fmt.fps, frames, fmt.counts_drop_frame()),
        "frames": frames,
    }))
}
