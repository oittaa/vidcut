use std::sync::Arc;
use vidcut_project::model::SheetId;

use vidcut_project::analysis::{self, AudioLevels, VoiceActivity, linear};
use vidcut_project::duck::{Dip, DipGrid, THRESHOLD_DB, reach};
use vidcut_project::error::{Error, Result};
use vidcut_project::model::MediaId;
use vidcut_project::model::{Duck, DuckDetect, Media, Project, TrackId};
use vidcut_project::sources::Sources;

use super::audio::{AudioPiece, BusMix, Ducking, SoundMix, Strip, levelled_tracks};
use super::plan::{LaneTrack, RenderPlan, with_prepared};

pub fn sounds<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    target: &str,
    d: &Duck,
) -> Result<Vec<(&'a Media, u32)>> {
    let target = target_of(p, sheet_id, target)?;
    with_prepared(p, sheet_id, |prepared| {
        let sources = sources_of(prepared, sheet_id, target, d);
        Ok(levelled_tracks(prepared, sheet_id, &sources, (0, prepared.end(sheet_id)))?.files(p))
    })
}

fn target_of(p: &Project, sheet_id: &SheetId, target: &str) -> Result<TrackId> {
    (p.tracks(sheet_id).id_at_place(target))
        .ok_or_else(|| Error::not_found(format!("no track {target}")))
}

fn sources_of(p: &Project, sheet_id: &SheetId, target: TrackId, d: &Duck) -> Vec<TrackId> {
    (p.tracks(sheet_id).iter())
        .filter(|t| t.id != target && d.sources.contains(&t.id))
        .map(|t| t.id)
        .collect()
}

pub fn measure(
    p: &Project,
    sheet_id: &SheetId,
    target: &str,
    d: &Duck,
    env: &dyn Sources,
    download: bool,
) -> Result<()> {
    for (m, stream) in sounds(p, sheet_id, target, d)?
        .into_iter()
        .filter(|(m, _)| env.present(m))
    {
        match d.detect() {
            DuckDetect::Speech => env.voice_activity(m, stream, download).map(drop)?,
            DuckDetect::Level => env.fine_audio_levels(m, stream).map(drop)?,
        }
    }
    Ok(())
}

pub(crate) fn planned(
    p: &Project,
    sheet_id: &SheetId,
    lanes: &[LaneTrack],
    span: (i64, i64),
) -> Result<Vec<Ducking>> {
    let mut seen: Vec<TrackId> = Vec::new();
    let mut out = Vec::new();
    for t in p.tracks(sheet_id) {
        let Some(d) = t.duck.as_ref().filter(|d| d.on && d.amount() > 0.0) else {
            continue;
        };
        if seen.contains(&t.id) {
            continue;
        }
        seen.push(t.id);
        let place = t.place();
        let ducked: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| l.track == place)
            .map(|(i, _)| i)
            .collect();
        if ducked.is_empty() {
            continue;
        }
        out.push(ducking_of(p, sheet_id, t.id, d, ducked, span)?);
    }
    Ok(out)
}

fn ducking_of(
    p: &Project,
    sheet_id: &SheetId,
    target: TrackId,
    d: &Duck,
    lanes: Vec<usize>,
    (a, b): (i64, i64),
) -> Result<Ducking> {
    let s = &p.flat_settings();
    let fps = s.fps.as_f64();
    let rate = f64::from(s.sample_rate);
    let samples = |ms: f64| ms * rate / 1000.0;
    let frames = |ms: f64| (ms * fps / 1000.0).ceil() as i64 + 1;
    let any_solo = p.any_solo(sheet_id);
    let (before, after) = reach(d);
    let from = (a - frames(before)).max(0);
    let mut heard = sources_of(p, sheet_id, target, d);
    heard.retain(|&id| (p.tracks(sheet_id).by_id(id)).is_some_and(|t| p.audible(t, any_solo)));
    let mut sources = levelled_tracks(p, sheet_id, &heard, (from, b + frames(after)))?;
    sources.lead = s.fps.frame_to_sample(a - from, s.sample_rate);
    Ok(Ducking {
        lanes,
        dip: Dip {
            amount_db: d.amount(),
            lookahead: samples(d.lookahead()),
            rise: samples(d.rise()),
            hold: samples(d.hold()),
            recovery: samples(d.recovery()),
            active: Vec::new(),
            grid: (d.detect() == DuckDetect::Level).then(|| DipGrid {
                at: (a as f64 * rate / fps).round() as i64,
                rate: s.sample_rate,
            }),
            steps: None,
        },
        detect: d.detect(),
        threshold_db: d.threshold(),
        sources,
    })
}

#[derive(Debug, Clone)]
pub enum Measured {
    Speech(Arc<VoiceActivity>),
    Levels(Arc<AudioLevels>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Unmeasured {
    pub media: MediaId,
    pub stream: u32,
    pub detect: DuckDetect,
}

type Measure<'a> = dyn FnMut(&Media, u32, DuckDetect) -> Result<Option<Measured>> + 'a;

pub fn any(plan: &RenderPlan) -> bool {
    plan.mixes().iter().any(|m| !m.ducking.is_empty())
}

pub fn hear(plan: &mut RenderPlan, p: &Project, measured: &mut Measure) -> Result<Vec<Unmeasured>> {
    let mut hearing = Hearing {
        p,
        rate: plan.sample_rate,
        measured,
        missing: Vec::new(),
    };
    hearing.mix(
        &mut plan.audio,
        &mut plan.strips,
        &mut plan.buses,
        &mut plan.ducking,
    )?;
    Ok(hearing.missing)
}

struct Hearing<'a, 'm> {
    p: &'a Project,
    rate: u32,
    measured: &'a mut Measure<'m>,
    missing: Vec<Unmeasured>,
}

impl Hearing<'_, '_> {
    fn mix(
        &mut self,
        audio: &mut [Vec<AudioPiece>],
        strips: &mut [Strip],
        buses: &mut [BusMix],
        ducking: &mut [Ducking],
    ) -> Result<()> {
        for d in ducking {
            let active = self.active(&d.sources, d.detect, d.threshold_db)?;
            d.dip.heard(active);
        }
        let keys = (strips.iter_mut().filter_map(|s| s.key.as_mut()))
            .chain(buses.iter_mut().filter_map(|b| b.key.as_mut()));
        for key in keys {
            self.inner(key)?;
        }
        let mut last: Option<(Arc<SoundMix>, Arc<SoundMix>)> = None;
        for mix in audio.iter_mut().flatten().filter_map(AudioPiece::mix_mut) {
            if let Some((_, heard)) = last.as_ref().filter(|(was, _)| Arc::ptr_eq(was, mix)) {
                *mix = Arc::clone(heard);
                continue;
            }
            if mix
                .parts()
                .with_inner()
                .iter()
                .all(|m| m.ducking.is_empty())
            {
                continue;
            }
            let was = Arc::clone(mix);
            self.inner(Arc::make_mut(mix))?;
            last = Some((was, Arc::clone(mix)));
        }
        Ok(())
    }

    fn inner(&mut self, mix: &mut SoundMix) -> Result<()> {
        self.mix(
            &mut mix.audio,
            &mut mix.strips,
            &mut mix.buses,
            &mut mix.ducking,
        )
    }

    fn active(
        &mut self,
        mix: &SoundMix,
        detect: DuckDetect,
        threshold_db: f64,
    ) -> Result<Vec<(i64, i64)>> {
        let mut active = Vec::new();
        for s in mix.parts().sounds(self.rate) {
            let Some(m) = sounding(self.p, s.file.media, s.file.stream) else {
                continue;
            };
            let Some(measured) = (self.measured)(m, s.file.stream, detect)? else {
                let u = Unmeasured {
                    media: s.file.media,
                    stream: s.file.stream,
                    detect,
                };
                if !self.missing.contains(&u) {
                    self.missing.push(u);
                }
                continue;
            };
            let sample = |x: f64| x.round() as i64 - mix.lead;
            let found = s.parts((s.from, s.to), |from, to| match &measured {
                Measured::Speech(va) => analysis::speech_parts(va, from, to),
                Measured::Levels(l) => analysis::loud_parts(l, from, to, s.limit(threshold_db)),
            });
            active.extend(found.into_iter().map(|(x, y)| (sample(x), sample(y))));
        }
        active.sort_unstable();
        let mut merged: Vec<(i64, i64)> = Vec::new();
        for (x, y) in active {
            match merged.last_mut() {
                Some(last) if x <= last.1 => last.1 = last.1.max(y),
                _ => merged.push((x, y)),
            }
        }
        Ok(merged)
    }
}

fn sounding(p: &Project, media: MediaId, stream: u32) -> Option<&Media> {
    p.media(media)
        .filter(|m| m.info.audio.iter().any(|x| x.index == stream))
}

pub fn speech_in(
    p: &Project,
    mix: &SoundMix,
    env: &dyn Sources,
    download: bool,
) -> Result<Vec<(i64, i64)>> {
    let mut hearing = Hearing {
        p,
        rate: p.settings.sample_rate,
        measured: &mut measuring(env, download),
        missing: Vec::new(),
    };
    hearing.active(mix, DuckDetect::Speech, THRESHOLD_DB)
}

pub fn measuring(
    env: &dyn Sources,
    download: bool,
) -> impl FnMut(&Media, u32, DuckDetect) -> Result<Option<Measured>> + '_ {
    move |m, stream, detect| {
        Ok(Some(match detect {
            DuckDetect::Speech => Measured::Speech(env.voice_activity(m, stream, download)?),
            DuckDetect::Level => Measured::Levels(env.fine_audio_levels(m, stream)?),
        }))
    }
}

pub fn hear_with(
    plan: &mut RenderPlan,
    p: &Project,
    env: &dyn Sources,
    download: bool,
) -> Result<()> {
    if !any(plan) {
        return Ok(());
    }
    hear(plan, p, &mut measuring(env, download)).map(drop)
}

pub const GRAPH_POINTS_PER_SECOND: u32 = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub source_db: Vec<Option<f64>>,
    pub duck_db: Vec<f64>,
}

fn hundredths(v: f64) -> f64 {
    (v * 100.0).round() / 100.0 + 0.0
}

pub fn graph(
    p: &Project,
    sheet_id: &SheetId,
    target: &str,
    d: &Duck,
    (a, b): (i64, i64),
    env: &dyn Sources,
) -> Result<Graph> {
    let rate = p.settings.sample_rate;
    let target = target_of(p, sheet_id, target)?;
    let mut ducking = with_prepared(p, sheet_id, |p| {
        ducking_of(p, sheet_id, target, d, Vec::new(), (a, b))
    })?;
    let mut present = measuring(env, false);
    let mut hearing = Hearing {
        p,
        rate,
        measured: &mut |m, stream, detect| match env.present(m) {
            true => present(m, stream, detect),
            false => Ok(None),
        },
        missing: Vec::new(),
    };
    let active = hearing.active(&ducking.sources, d.detect(), d.threshold())?;
    ducking.dip.heard(active);
    let mut heard = Vec::new();
    for s in ducking.sources.parts().sounds(rate) {
        if let Some(m) = sounding(p, s.file.media, s.file.stream).filter(|m| env.present(m)) {
            heard.push((env.audio_levels(m, s.file.stream)?, s));
        }
    }
    let rate = f64::from(rate);
    let every = f64::from(GRAPH_POINTS_PER_SECOND);
    let points = ((b - a) as f64 / p.fps().as_f64() * every).ceil() as usize;
    let mut out = Graph {
        source_db: Vec::with_capacity(points),
        duck_db: Vec::with_capacity(points),
    };
    for i in 0..points {
        let secs = i as f64 / every;
        let at = ducking.sources.lead as f64 + secs * rate;
        let peak = (heard.iter())
            .filter(|(_, s)| (s.from..s.to).contains(&at))
            .filter_map(|(levels, s)| Some(levels.peak(s.time(at))? * linear(s.db(at))))
            .fold(0.0_f64, f64::max);
        out.source_db
            .push((peak > 0.0).then(|| hundredths(20.0 * peak.log10())));
        out.duck_db.push(hundredths(
            ducking.dip.gain_db((secs * rate).round() as i64),
        ));
    }
    Ok(out)
}
