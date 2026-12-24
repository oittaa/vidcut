use vidcut_plan::render::RenderPlan;
use vidcut_project::analysis::{BusLoudness, Loudness};
use vidcut_project::loudness::Meter;

use vidcut_media::control::RenderControl;
use vidcut_media::error::Result;
use vidcut_media::sound::{DECLICK_MS, loudness_weights};
use vidcut_render::ScanConfig;
use vidcut_render::audio::AudioMix;

pub fn buses_loudness(
    plan: &RenderPlan,
    history: bool,
    plugins: &ScanConfig,
    caches: &vidcut_render::Caches,
) -> Result<Vec<BusLoudness>> {
    let others = (0..plan.buses.len()).filter(|&k| k != plan.bus);
    let tracks: Vec<(usize, u16)> = std::iter::once(plan.bus)
        .chain(others)
        .map(|k| {
            let own = plan.buses.get(k).map(|b| b.format.channels());
            (k, own.map_or(plan.channels, |n| n as u16))
        })
        .collect();
    let keep = |m: Meter| if history { m.with_history() } else { m };
    let each = measured(plan, &tracks, DECLICK_MS, None, plugins, caches, keep)?;
    let mut found: Vec<(usize, Meter)> = tracks.iter().map(|t| t.0).zip(each).collect();
    found.sort_by_key(|(k, _)| *k);
    Ok((found.into_iter())
        .map(|(k, meter)| BusLoudness {
            bus: plan.buses.get(k).map(|b| b.id),
            loudness: meter.loudness(),
            history: meter.into_history(),
        })
        .collect())
}

fn go_on(control: Option<&RenderControl>) -> Result<()> {
    vidcut_media::cancel::stop()?;
    control.map_or(Ok(()), RenderControl::wait_if_paused)
}

pub fn tracks_loudness(
    plan: &RenderPlan,
    tracks: &[(usize, u16)],
    declick_ms: u32,
    control: Option<&RenderControl>,
    plugins: &ScanConfig,
    caches: &vidcut_render::Caches,
) -> Result<Vec<Loudness>> {
    let meters = measured(plan, tracks, declick_ms, control, plugins, caches, |m| m)?;
    Ok(meters.iter().map(Meter::loudness).collect())
}

fn measured(
    plan: &RenderPlan,
    tracks: &[(usize, u16)],
    declick_ms: u32,
    control: Option<&RenderControl>,
    plugins: &ScanConfig,
    caches: &vidcut_render::Caches,
    keep: impl Fn(Meter) -> Meter,
) -> Result<Vec<Meter>> {
    go_on(control)?;
    vidcut_media::init();
    let rate = plan.sample_rate;
    let total = plan.samples();
    let channels: Vec<u16> = tracks.iter().map(|t| t.1.max(1)).collect();
    let first = channels.first().copied().unwrap_or(1);
    let mut mix = AudioMix::planned_cached(
        plan,
        rate,
        first,
        declick_ms,
        plugins,
        caches.plugin_cache(),
    );
    let more: Vec<(usize, u16)> = (tracks.iter().zip(&channels).skip(1))
        .map(|(t, &c)| (t.0, c))
        .collect();
    mix.add_tracks(&more);
    mix.skip_lead(plan)?;
    let mut meters: Vec<Meter> = (tracks.iter().zip(&channels))
        .map(|(t, &c)| {
            let format = plan.buses.get(t.0).map(|b| b.format);
            keep(Meter::new(rate, loudness_weights(format, c)))
        })
        .collect();
    let mut done = 0i64;
    while done < total {
        go_on(control)?;
        let n = (total - done).min(4096) as usize;
        let sounds = mix.read_tracks(n)?;
        for ((meter, sound), &c) in meters.iter_mut().zip(&sounds).zip(&channels) {
            meter.push(&sound[..(n * usize::from(c)).min(sound.len())]);
        }
        done += n as i64;
    }
    meters.iter_mut().for_each(Meter::finish);
    Ok(meters)
}
