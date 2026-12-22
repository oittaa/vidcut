use vidcut_base::error::{Error, Result};
use vidcut_project::lookup::tracks::last_of_kind;
use vidcut_project::model::SheetId;
use vidcut_project::model::{BusOrTrack, Project, Track, TrackId, TrackKind, TrackSlot, TrackView};

pub(crate) fn add_index(p: &mut Project, sheet_id: &SheetId, kind: TrackKind) -> usize {
    let at = match kind {
        TrackKind::Video => p
            .tracks_of(sheet_id, TrackKind::Video)
            .last()
            .map_or(0, |i| i + 1),
        TrackKind::Audio => p.tracks(sheet_id).len(),
    };
    let id = p.alloc_track_id();
    p.tracks_mut(sheet_id).insert(at, Track::new(id, kind));
    at
}

pub fn add_track(p: &mut Project, sheet_id: &SheetId, kind: TrackKind) -> String {
    let at = add_index(p, sheet_id, kind);
    p.tracks(sheet_id).at(at).place()
}

pub(crate) fn nth(p: &mut Project, sheet_id: &SheetId, kind: TrackKind, n: usize) -> usize {
    while p.tracks_of(sheet_id, kind).len() <= n {
        add_index(p, sheet_id, kind);
    }
    p.tracks_of(sheet_id, kind)[n]
}

pub(crate) fn resolve(p: &mut Project, sheet_id: &SheetId, slot: TrackSlot) -> Result<usize> {
    let list = p.tracks_of(sheet_id, slot.kind);
    if let Some(&i) = list.get(slot.index()) {
        return Ok(i);
    }
    if slot.number == list.len() + 1 {
        return Ok(add_index(p, sheet_id, slot.kind));
    }
    Err(Error::not_found(format!(
        "no track {slot} (the next new {} track is {}{})",
        match slot.kind {
            TrackKind::Video => "video",
            TrackKind::Audio => "audio",
        },
        slot.kind.letter(),
        list.len() + 1
    )))
}

pub(crate) fn insert_index(
    p: &mut Project,
    sheet_id: &SheetId,
    kind: TrackKind,
    at: usize,
) -> usize {
    let id = p.alloc_track_id();
    p.tracks_mut(sheet_id).insert(at, Track::new(id, kind));
    at
}

#[cfg(test)]
pub fn insert_at(p: &mut Project, sheet_id: &SheetId, kind: TrackKind, at: usize) -> String {
    let at = insert_index(p, sheet_id, kind, at);
    p.tracks(sheet_id).at(at).place()
}

pub fn remove_track(p: &mut Project, sheet_id: &SheetId, id: TrackId, force: bool) -> Result<()> {
    let ti = p
        .tracks(sheet_id)
        .index_of(id)
        .ok_or_else(|| Error::not_found(format!("no track {id}")))?;
    let t = &p.tracks(sheet_id).at(ti);
    let place = t.place();
    if last_of_kind(p, sheet_id, *t) {
        let kind = match t.kind {
            TrackKind::Video => "video",
            TrackKind::Audio => "audio",
        };
        return Err(Error::invalid(format!(
            "the last {kind} track can't be removed"
        )));
    }
    if t.locked {
        return Err(Error::invalid(format!("track {place} is locked")));
    }
    let held = t.clip_count();
    if held > 0 && !force {
        return Err(Error::invalid(format!(
            "{place} has {held} clip(s); pass force to delete them too"
        )));
    }
    let gone = t.id;
    retain_tracks(p, sheet_id, |t| t.id != gone);
    Ok(())
}

pub(crate) fn retain_tracks(
    p: &mut Project,
    sheet_id: &SheetId,
    keep: impl Fn(TrackView<'_>) -> bool,
) {
    p.tracks_mut(sheet_id).retain(keep);
    let tracks = p.tracks(sheet_id);
    let gone = (p.timeline_of(sheet_id))
        .and_then(|tl| tl.monitor.as_ref()?.track())
        .is_some_and(|id| tracks.index_of(id).is_none());
    if gone && let Some(tl) = p.timeline_of_mut(sheet_id) {
        tl.monitor = None;
    }
    vidcut_project::duck::tidy(p, sheet_id);
    vidcut_project::dynamics::tidy(p, sheet_id);
}

pub(crate) fn move_track(
    p: &mut Project,
    sheet_id: &SheetId,
    from: TrackId,
    to: TrackId,
) -> Result<()> {
    let tracks = p.tracks(sheet_id);
    let fi = tracks
        .index_of(from)
        .ok_or_else(|| Error::not_found(format!("no track {from}")))?;
    let ti = tracks
        .index_of(to)
        .ok_or_else(|| Error::not_found(format!("no track {to}")))?;
    let from_t = tracks.at(fi);
    let to_t = tracks.at(ti);
    if from_t.kind != to_t.kind {
        return Err(Error::invalid(format!(
            "cannot move {} to {}: tracks must have the same kind",
            from_t.place(),
            to_t.place()
        )));
    }
    if fi == ti {
        return Ok(());
    }
    let track = p.tracks_mut(sheet_id).remove(fi);
    p.tracks_mut(sheet_id).insert(ti, track);
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackProps {
    pub locked: Option<bool>,
    pub muted: Option<bool>,
    pub solo: Option<bool>,
    pub solo_safe: Option<bool>,
    pub exclusive: bool,
    pub volume_db: Option<f64>,
    pub voice_isolation: Option<f64>,
    pub voice_isolation_on: Option<bool>,
    pub dialogue_leveler: Option<Option<vidcut_project::sound_sets::DialogueLevelerSet>>,
    pub duck: Option<Option<vidcut_project::model::Duck>>,
    pub dynamics: Option<Option<Box<vidcut_project::sound_sets::TrackDynamicsSet>>>,
    pub sidechain_source: Option<Option<BusOrTrack>>,
    pub equalizer: Option<Option<vidcut_project::sound_sets::TrackEqualizerSet>>,
    pub pan: Option<f64>,
    pub pan_on: Option<bool>,
    pub format: Option<vidcut_project::model::TrackFormat>,
    pub effects_in: Option<bool>,
    pub effects_order: Option<vidcut_project::model::EffectsOrder>,
    pub trim_db: Option<f64>,
    pub polarity: Option<bool>,
    pub inserts: Option<Vec<vidcut_project::model::Insert>>,
    pub automation_armed: Option<bool>,
    pub video_enabled: Option<bool>,
    pub render_cache: Option<bool>,
    pub name: Option<Option<String>>,
    pub sync_lock: Option<bool>,
    pub auto_select: Option<bool>,
    pub color: Option<Option<String>>,
    pub position_lock: Option<bool>,
    pub monitor: Option<bool>,
    pub adc: Option<bool>,
}

#[cfg(test)]
pub fn set_track(
    p: &mut Project,
    sheet_id: &SheetId,
    id: TrackId,
    props: &TrackProps,
) -> Result<()> {
    set_track_with(p, sheet_id, id, props, &[])
}

pub(crate) fn set_track_with(
    p: &mut Project,
    sheet_id: &SheetId,
    id: TrackId,
    props: &TrackProps,
    users: &[vidcut_settings::dynamics::DynamicsUserPreset],
) -> Result<()> {
    if let Some(v) = props.volume_db
        && !vidcut_project::fader::FADER.contains(&v)
    {
        return Err(Error::invalid(format!("volume {v} dB outside -100..10 dB")));
    }
    if let Some(v) = props.trim_db
        && !vidcut_project::fader::TRIM_DB.contains(&v)
    {
        return Err(Error::invalid(format!("trim {v} dB outside -18..24 dB")));
    }
    let pan = props
        .pan
        .map(vidcut_project::keyframes::clamped_pan)
        .transpose()?;
    if let Some(Some(c)) = &props.color {
        super::check_track_color(c)?;
    }
    let ti = p.tracks(sheet_id).index_of(id);
    if let Some(Some(d)) = &props.duck {
        let _ = ti.ok_or_else(|| Error::not_found(format!("no track {id}")))?;
        vidcut_project::duck::checked(p.tracks(sheet_id), id, d)?;
    }
    if let Some(Some(set)) = &props.dynamics {
        let old = ti.and_then(|i| p.tracks(sheet_id).at(i).head.dynamics.as_ref());
        vidcut_settings::dynamics::check(old, set, props.sidechain_source, users)?;
        if let Some(src) = &props.sidechain_source {
            vidcut_project::dynamics::checked_track_source(p.tracks(sheet_id), id, src.as_ref())?;
        }
    }
    if let Some(Some(set)) = &props.equalizer {
        vidcut_project::equalizer::track::check(set)?;
    }
    if let Some(Some(set)) = &props.dialogue_leveler {
        vidcut_project::leveler::check(set)?;
        let i = ti.ok_or_else(|| Error::not_found(format!("no track {id}")))?;
        let t = p.tracks(sheet_id).at(i);
        vidcut_project::leveler::on_track(props.format.unwrap_or(t.format))?;
    }
    if let Some(list) = &props.inserts {
        let i = ti.ok_or_else(|| Error::not_found(format!("no track {id}")))?;
        let t = p.tracks(sheet_id).at(i);
        super::inserts::checked(t, props.format.unwrap_or(t.format), list)?;
    }
    if props.automation_armed.is_some() && !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: automation is on the tracks of a timeline",
        ));
    }
    if props.monitor.is_some() && !p.compound_path.is_empty() {
        return Err(Error::invalid(
            "close the open compound clip first: monitoring is on the tracks of a timeline",
        ));
    }
    let i = ti.ok_or_else(|| Error::not_found(format!("no track {id}")))?;
    let place = p.tracks(sheet_id).at(i).place();
    let t = p.tracks_mut(sheet_id).head_mut(i);
    if (props.video_enabled.is_some() || props.render_cache.is_some()) && t.kind != TrackKind::Video
    {
        return Err(Error::invalid(format!("{place} is an audio track")));
    }
    let sound = props.muted.is_some()
        || props.solo.is_some()
        || props.solo_safe.is_some()
        || props.exclusive
        || props.volume_db.is_some()
        || props.voice_isolation.is_some()
        || props.voice_isolation_on.is_some()
        || props.dialogue_leveler.is_some()
        || props.duck.is_some()
        || props.dynamics.is_some()
        || props.equalizer.is_some()
        || props.pan.is_some()
        || props.pan_on.is_some()
        || props.format.is_some()
        || props.effects_in.is_some()
        || props.effects_order.is_some()
        || props.trim_db.is_some()
        || props.polarity.is_some()
        || props.inserts.is_some()
        || props.automation_armed.is_some()
        || props.monitor.is_some()
        || props.adc.is_some();
    if sound && t.kind == TrackKind::Video {
        return Err(Error::invalid(format!(
            "{place} is a video track: it has no sound"
        )));
    }
    if let Some(l) = props.locked {
        t.locked = l;
    }
    if let Some(m) = props.muted {
        t.muted = m;
    }
    if let Some(s) = props.solo {
        t.solo = s;
    }
    if let Some(s) = props.solo_safe {
        t.solo_safe = s;
    }
    if let Some(v) = props.volume_db {
        t.volume_db = v;
    }
    t.voice_isolation = super::changed_isolation(
        t.voice_isolation,
        props.voice_isolation_on,
        props.voice_isolation,
    );
    if let Some(change) = &props.dialogue_leveler {
        t.dialogue_leveler = change
            .as_ref()
            .map(|set| vidcut_project::leveler::patched(t.dialogue_leveler, set))
            .transpose()?;
    }
    if let Some(d) = &props.duck {
        t.duck = d.clone();
    }
    if let Some(change) = &props.dynamics {
        t.dynamics = change
            .as_ref()
            .map(|set| {
                vidcut_settings::dynamics::patched(
                    t.dynamics.as_ref(),
                    set,
                    props.sidechain_source,
                    users,
                )
            })
            .transpose()?;
    }
    if let Some(change) = &props.equalizer {
        t.equalizer = change
            .as_ref()
            .map(|set| vidcut_project::equalizer::track::patched(t.equalizer.as_ref(), set))
            .transpose()?;
    }
    if let Some(v) = pan {
        t.pan = v;
    }
    if let Some(on) = props.pan_on {
        t.pan_on = on;
    }
    if let Some(f) = props.format {
        t.format = f;
    }
    if let Some(on) = props.effects_in {
        t.effects_in = on;
    }
    if let Some(order) = props.effects_order {
        t.effects_order = order;
    }
    if let Some(v) = props.trim_db {
        t.trim_db = v;
    }
    if let Some(on) = props.polarity {
        t.polarity = on;
    }
    if let Some(list) = &props.inserts {
        t.inserts.clone_from(list);
    }
    if let Some(on) = props.automation_armed {
        t.automation_armed = on;
    }
    if let Some(v) = props.video_enabled {
        t.video_enabled = v;
    }
    if let Some(v) = props.render_cache {
        t.render_cache = v;
    }
    if let Some(s) = props.sync_lock {
        t.sync_lock = s;
    }
    if let Some(s) = props.auto_select {
        t.auto_select = s;
    }
    if let Some(c) = &props.color {
        t.color = c.clone();
    }
    if let Some(l) = props.position_lock {
        t.position_lock = l;
    }
    if let Some(n) = &props.name {
        t.name = n.clone();
    }
    if let Some(m) = props.monitor {
        t.monitor = m;
    }
    if let Some(a) = props.adc {
        t.adc = a;
    }
    if props.monitor == Some(false)
        && let Some(tl) = p.timeline_of_mut(sheet_id)
        && tl.monitor.and_then(BusOrTrack::track) == Some(id)
    {
        tl.monitor = None;
    }
    if props.exclusive && props.solo == Some(true) {
        for other in p
            .tracks_mut(sheet_id)
            .heads_mut()
            .filter(|o| o.id != id && !o.solo_safe)
        {
            other.solo = false;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TrackProps, set_track};

    use vidcut_project::model::{EffectsOrder, Project, Settings};

    fn project() -> Project {
        let mut p = Project::new(Settings::default());
        crate::ops::timelines::new(&mut p, &Default::default()).unwrap();
        let a1 = vidcut_project::model::TrackSlot::new(vidcut_project::model::TrackKind::Audio, 1)
            .unwrap();
        if p.tracks(&p.open_sheet()).by_slot(a1).is_none() {
            let sheet = p.open_sheet();
            super::add_track(&mut p, &sheet, vidcut_project::model::TrackKind::Audio);
        }
        p
    }

    #[test]
    fn track_trim_accepts_bounds_and_refuses_out_of_range() {
        let mut p = project();
        let slot =
            vidcut_project::model::TrackSlot::new(vidcut_project::model::TrackKind::Audio, 1)
                .unwrap();
        let a1 = p.tracks(&p.open_sheet()).id_of_slot(slot).unwrap();
        let p_sheet = &p.open_sheet();
        assert!(
            set_track(
                &mut p,
                p_sheet,
                a1,
                &TrackProps {
                    trim_db: Some(-18.0),
                    ..Default::default()
                }
            )
            .is_ok()
        );
        let p_sheet = &p.open_sheet();
        assert!(
            set_track(
                &mut p,
                p_sheet,
                a1,
                &TrackProps {
                    trim_db: Some(24.0),
                    ..Default::default()
                }
            )
            .is_ok()
        );
        let p_sheet = &p.open_sheet();
        assert!(
            set_track(
                &mut p,
                p_sheet,
                a1,
                &TrackProps {
                    trim_db: Some(-18.1),
                    ..Default::default()
                }
            )
            .is_err()
        );
        let p_sheet = &p.open_sheet();
        assert!(
            set_track(
                &mut p,
                p_sheet,
                a1,
                &TrackProps {
                    trim_db: Some(24.1),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn video_track_refuses_effects_order_trim_and_polarity() {
        let mut p = project();
        let v1 = p
            .tracks(&p.open_sheet())
            .id_of_slot(vidcut_project::model::TrackSlot::MAIN)
            .unwrap();
        let p_sheet = &p.open_sheet();
        assert!(
            set_track(
                &mut p,
                p_sheet,
                v1,
                &TrackProps {
                    effects_order: Some(EffectsOrder::DyEqFx),
                    ..Default::default()
                }
            )
            .is_err()
        );
        let p_sheet = &p.open_sheet();
        assert!(
            set_track(
                &mut p,
                p_sheet,
                v1,
                &TrackProps {
                    trim_db: Some(3.0),
                    ..Default::default()
                }
            )
            .is_err()
        );
        let p_sheet = &p.open_sheet();
        assert!(
            set_track(
                &mut p,
                p_sheet,
                v1,
                &TrackProps {
                    polarity: Some(true),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
}
