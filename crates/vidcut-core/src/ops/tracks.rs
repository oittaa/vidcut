use crate::error::{Error, Result};
use crate::model::TrackView;
use crate::model::{Project, Track, TrackKind};

pub(super) fn prefix(kind: TrackKind) -> char {
    match kind {
        TrackKind::Video => 'V',
        TrackKind::Audio => 'A',
    }
}

pub fn add_track(p: &mut Project, kind: TrackKind) -> String {
    let n = p.tracks_of(kind).len() + 1;
    let id = format!("{}{n}", prefix(kind));
    let track = Track::new(id.clone(), kind);
    match kind {
        TrackKind::Video => {
            let at = p.tracks_of(TrackKind::Video).last().map_or(0, |i| i + 1);
            p.tracks.insert(at, track);
        }
        TrackKind::Audio => p.tracks.push(track),
    }
    id
}

pub(crate) fn nth(p: &mut Project, kind: TrackKind, n: usize) -> usize {
    while p.tracks_of(kind).len() <= n {
        add_track(p, kind);
    }
    p.tracks_of(kind)[n]
}

pub(crate) fn resolve(p: &mut Project, id: &str) -> Result<usize> {
    if let Some(i) = p.track_index(id) {
        return Ok(i);
    }
    let kind = match id.chars().next() {
        Some('V') => TrackKind::Video,
        Some('A') => TrackKind::Audio,
        _ => return Err(Error::not_found(format!("no track {id}"))),
    };
    let n: usize = id[1..]
        .parse()
        .map_err(|_| Error::not_found(format!("no track {id}")))?;
    if n == p.tracks_of(kind).len() + 1 {
        add_track(p, kind);
        return Ok(p.track_index(id).expect("just added"));
    }
    Err(Error::not_found(format!(
        "no track {id} (the next new {} track is {}{})",
        match kind {
            TrackKind::Video => "video",
            TrackKind::Audio => "audio",
        },
        prefix(kind),
        p.tracks_of(kind).len() + 1
    )))
}

fn renumber(p: &mut Project) {
    for kind in [TrackKind::Video, TrackKind::Audio] {
        for (k, i) in p.tracks_of(kind).into_iter().enumerate() {
            p.tracks.head_mut(i).id = format!("{}{}", prefix(kind), k + 1);
        }
    }
}

pub(crate) fn insert_at(p: &mut Project, kind: TrackKind, at: usize) -> String {
    let before: Vec<String> = p.tracks.iter().map(|t| t.id.clone()).collect();
    p.tracks.insert(at, Track::new(String::new(), kind));
    renumber(p);
    let names: std::collections::HashMap<String, String> = before
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            let now = if i >= at { i + 1 } else { i };
            (id, p.tracks.at(now).id.clone())
        })
        .collect();
    if p.compound_path.is_empty()
        && let Some(tl) = p.timeline_mut()
        && let Some(mon) = tl.monitor.as_deref()
        && let Some(next) = names.get(mon)
    {
        tl.monitor = Some(next.clone());
    }
    crate::duck::renamed(p, &names);
    crate::dynamics::renamed(p, &names);
    p.tracks.at(at).id.clone()
}

pub fn last_of_kind(p: &Project, t: TrackView<'_>) -> bool {
    p.tracks_of(t.kind).len() < 2
}

pub fn remove_track(p: &mut Project, id: &str, force: bool) -> Result<()> {
    let ti = p
        .track_index(id)
        .ok_or_else(|| Error::not_found(format!("no track {id}")))?;
    let t = &p.tracks.at(ti);
    if last_of_kind(p, *t) {
        let kind = match t.kind {
            TrackKind::Video => "video",
            TrackKind::Audio => "audio",
        };
        return Err(Error::invalid(format!(
            "the last {kind} track can't be removed"
        )));
    }
    if t.locked {
        return Err(Error::invalid(format!("track {id} is locked")));
    }
    let held = t.clip_count();
    if held > 0 && !force {
        return Err(Error::invalid(format!(
            "{id} has {held} clip(s); pass force to delete them too"
        )));
    }
    retain_tracks(p, |t| t.id != id);
    Ok(())
}

pub(crate) fn retain_tracks(p: &mut Project, keep: impl Fn(TrackView<'_>) -> bool) {
    p.tracks.retain(keep);
    let before: Vec<String> = p.tracks.iter().map(|t| t.id.clone()).collect();
    renumber(p);
    let now = p.tracks.iter().map(|t| t.id.clone());
    let names: std::collections::HashMap<String, String> = before.into_iter().zip(now).collect();
    if p.compound_path.is_empty()
        && let Some(tl) = p.timeline_mut()
        && let Some(mon) = tl.monitor.as_deref()
        && mon.starts_with('A')
    {
        tl.monitor = names.get(mon).cloned();
    }
    crate::duck::renamed(p, &names);
    crate::dynamics::renamed(p, &names);
}

pub fn move_track(p: &mut Project, from: &str, to: &str) -> Result<()> {
    if from.starts_with('S') || to.starts_with('S') {
        if !(from.starts_with('S') && to.starts_with('S')) {
            return Err(Error::invalid(format!(
                "cannot move {from} to {to}: tracks must have the same kind"
            )));
        }
        return super::subtitles::move_track(p, from, to);
    }
    let fi = p
        .track_index(from)
        .ok_or_else(|| Error::not_found(format!("no track {from}")))?;
    let ti = p
        .track_index(to)
        .ok_or_else(|| Error::not_found(format!("no track {to}")))?;
    if p.tracks.at(fi).kind != p.tracks.at(ti).kind {
        return Err(Error::invalid(format!(
            "cannot move {from} to {to}: tracks must have the same kind"
        )));
    }
    if fi == ti {
        return Ok(());
    }
    let before: Vec<String> = p.tracks.iter().map(|t| t.id.clone()).collect();
    let mut order: Vec<usize> = (0..before.len()).collect();
    let moved_idx = order.remove(fi);
    order.insert(ti, moved_idx);
    let track = p.tracks.remove(fi);
    p.tracks.insert(ti, track);
    renumber(p);
    let names: std::collections::HashMap<String, String> = order
        .into_iter()
        .enumerate()
        .map(|(new_i, old_i)| (before[old_i].clone(), p.tracks.at(new_i).id.clone()))
        .collect();
    if p.compound_path.is_empty()
        && let Some(tl) = p.timeline_mut()
        && let Some(mon) = tl.monitor.as_deref()
        && let Some(next) = names.get(mon)
    {
        tl.monitor = Some(next.clone());
    }
    crate::duck::renamed(p, &names);
    crate::dynamics::renamed(p, &names);
    Ok(())
}

pub fn denoise_latency_samples(sample_rate: u32) -> u32 {
    let wanted = (1024.0 * f64::from(sample_rate) / 48000.0).round() as u32;
    wanted.max(256).next_power_of_two() / 2
}

pub fn track_latency_samples<C>(t: &Track<C>, sample_rate: u32) -> u32 {
    if t.kind != TrackKind::Audio || !t.effects_in {
        return 0;
    }
    let mut total = 0u32;
    for ins in &t.inserts {
        if let crate::model::Insert::NoiseReduction(nr) = ins
            && nr.on
        {
            total = total.saturating_add(denoise_latency_samples(sample_rate));
        }
    }
    total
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
    pub dialogue_leveler: Option<Option<crate::request::DialogueLevelerSet>>,
    pub duck: Option<Option<crate::model::Duck>>,
    pub dynamics: Option<Option<Box<crate::request::TrackDynamicsSet>>>,
    pub equalizer: Option<Option<crate::request::TrackEqualizerSet>>,
    pub pan: Option<f64>,
    pub pan_on: Option<bool>,
    pub format: Option<crate::model::TrackFormat>,
    pub effects_in: Option<bool>,
    pub effects_order: Option<crate::model::EffectsOrder>,
    pub trim_db: Option<f64>,
    pub polarity: Option<bool>,
    pub inserts: Option<Vec<crate::model::Insert>>,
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

pub fn set_track(p: &mut Project, id: &str, props: &TrackProps) -> Result<()> {
    if let Some(v) = props.volume_db
        && !crate::validate::FADER.contains(&v)
    {
        return Err(Error::invalid(format!("volume {v} dB outside -100..10 dB")));
    }
    if let Some(v) = props.trim_db
        && !crate::validate::TRIM_DB.contains(&v)
    {
        return Err(Error::invalid(format!("trim {v} dB outside -18..24 dB")));
    }
    let pan = props.pan.map(crate::keyframes::clamped_pan).transpose()?;
    if let Some(Some(c)) = &props.color {
        super::check_track_color(c)?;
    }
    if let Some(Some(d)) = &props.duck {
        crate::duck::checked(p, id, d)?;
    }
    if let Some(Some(set)) = &props.dynamics {
        crate::dynamics::check(p.track(id).and_then(|t| t.head.dynamics.as_ref()), set)?;
        let source = set
            .sidechain
            .as_ref()
            .and_then(|c| c.source.as_ref())
            .and_then(Option::as_deref);
        crate::dynamics::checked_source(p, id, source)?;
    }
    if let Some(Some(set)) = &props.equalizer {
        crate::equalizer::track::check(set)?;
    }
    if let Some(Some(set)) = &props.dialogue_leveler {
        crate::leveler::check(set)?;
        let t = p
            .track(id)
            .ok_or_else(|| Error::not_found(format!("no track {id}")))?;
        crate::leveler::on_track(props.format.unwrap_or(t.format))?;
    }
    if let Some(list) = &props.inserts {
        let t = p
            .track(id)
            .ok_or_else(|| Error::not_found(format!("no track {id}")))?;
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
    let t = p
        .track_mut(id)
        .ok_or_else(|| Error::not_found(format!("no track {id}")))?;
    if (props.video_enabled.is_some() || props.render_cache.is_some()) && t.kind != TrackKind::Video
    {
        return Err(Error::invalid(format!("{id} is an audio track")));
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
            "{id} is a video track: it has no sound"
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
            .map(|set| crate::leveler::patched(t.dialogue_leveler, set))
            .transpose()?;
    }
    if let Some(d) = &props.duck {
        t.duck = d.clone();
    }
    if let Some(change) = &props.dynamics {
        t.dynamics = change
            .as_ref()
            .map(|set| crate::dynamics::patched(t.dynamics.as_ref(), set))
            .transpose()?;
    }
    if let Some(change) = &props.equalizer {
        t.equalizer = change
            .as_ref()
            .map(|set| crate::equalizer::track::patched(t.equalizer.as_ref(), set))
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
        && p.compound_path.is_empty()
        && let Some(tl) = p.timeline_mut()
        && tl.monitor.as_deref() == Some(id)
    {
        tl.monitor = None;
    }
    if props.exclusive && props.solo == Some(true) {
        for other in p.tracks.heads_mut().filter(|o| o.id != id && !o.solo_safe) {
            other.solo = false;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TrackProps, set_track};
    use crate::model::{EffectsOrder, InsertEffect, Project, Settings};
    use crate::ops::{buses, inserts};
    use crate::otio;

    fn project() -> Project {
        let mut p = Project::new(Settings::default());
        crate::ops::timelines::new(&mut p, &Default::default()).unwrap();
        if p.track("A1").is_none() {
            p.tracks.push(crate::model::Track::new(
                "A1",
                crate::model::TrackKind::Audio,
            ));
        }
        p
    }

    #[test]
    fn track_trim_accepts_bounds_and_refuses_out_of_range() {
        let mut p = project();
        assert!(
            set_track(
                &mut p,
                "A1",
                &TrackProps {
                    trim_db: Some(-18.0),
                    ..Default::default()
                },
            )
            .is_ok()
        );
        assert!(
            set_track(
                &mut p,
                "A1",
                &TrackProps {
                    trim_db: Some(24.0),
                    ..Default::default()
                },
            )
            .is_ok()
        );
        assert!(
            set_track(
                &mut p,
                "A1",
                &TrackProps {
                    trim_db: Some(-18.1),
                    ..Default::default()
                },
            )
            .is_err()
        );
        assert!(
            set_track(
                &mut p,
                "A1",
                &TrackProps {
                    trim_db: Some(24.1),
                    ..Default::default()
                },
            )
            .is_err()
        );
    }

    #[test]
    fn video_track_refuses_effects_order_trim_and_polarity() {
        let mut p = project();
        assert!(
            set_track(
                &mut p,
                "V1",
                &TrackProps {
                    effects_order: Some(EffectsOrder::DyEqFx),
                    ..Default::default()
                },
            )
            .is_err()
        );
        assert!(
            set_track(
                &mut p,
                "V1",
                &TrackProps {
                    trim_db: Some(3.0),
                    ..Default::default()
                },
            )
            .is_err()
        );
        assert!(
            set_track(
                &mut p,
                "V1",
                &TrackProps {
                    polarity: Some(true),
                    ..Default::default()
                },
            )
            .is_err()
        );
    }

    #[test]
    fn effects_order_trim_polarity_and_bus_inserts_round_trip_otio() {
        let mut f = crate::test_support::Fixture::new(&[(4.0, true)]);
        f.append("m1", 0, 50);
        let mut p = f.editor.project().clone();
        set_track(
            &mut p,
            "A1",
            &TrackProps {
                effects_order: Some(EffectsOrder::EqDyFx),
                trim_db: Some(-6.0),
                polarity: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        inserts::add(&mut p, "B1", InsertEffect::Reverb, None).unwrap();
        buses::set(
            &mut p,
            "B1",
            &buses::BusProps {
                effects_order: Some(EffectsOrder::DyFxEq),
                effects_in: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        let doc = otio::export(&p, "test", None, otio::Locations::Absolute).unwrap();
        let imported = otio::import(&doc, None).unwrap();
        let a1 = imported.tracks.iter().find(|t| t.id == "A1").unwrap();
        assert_eq!(a1.effects_order, EffectsOrder::EqDyFx);
        assert_eq!(a1.trim_db, -6.0);
        assert!(a1.polarity);
        let project = imported.project.unwrap();
        let b1 = &project.buses()[0];
        assert_eq!(b1.effects_order, EffectsOrder::DyFxEq);
        assert!(!b1.effects_in);
        assert_eq!(b1.inserts.len(), 1);
    }
}
