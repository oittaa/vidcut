use vidcut_plan::render::RenderPlan;
use vidcut_project::analysis::{BusLoudness, Loudness};
use vidcut_project::loudness::{HISTORY_POINTS, LoudnessPoint, Meter};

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
    let mut points: Vec<Vec<LoudnessPoint>> = vec![Vec::new(); tracks.len()];
    let stepped = |k: usize, meter: &Meter| {
        if history && points[k].len() < HISTORY_POINTS {
            points[k].extend(meter.point());
        }
    };
    let each = measured(plan, &tracks, DECLICK_MS, None, plugins, caches, stepped)?;
    let mut found: Vec<(usize, Meter, Vec<LoudnessPoint>)> = (tracks.iter().zip(each))
        .zip(points)
        .map(|((t, meter), points)| (t.0, meter, points))
        .collect();
    found.sort_by_key(|(k, ..)| *k);
    Ok((found.into_iter())
        .map(|(k, meter, points)| BusLoudness {
            bus: plan.buses.get(k).map(|b| b.id),
            loudness: meter.loudness(),
            history: history.then_some(points),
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
    let meters = measured(
        plan,
        tracks,
        declick_ms,
        control,
        plugins,
        caches,
        |_, _| (),
    )?;
    Ok(meters.iter().map(Meter::loudness).collect())
}

fn measured(
    plan: &RenderPlan,
    tracks: &[(usize, u16)],
    declick_ms: u32,
    control: Option<&RenderControl>,
    plugins: &ScanConfig,
    caches: &vidcut_render::Caches,
    mut stepped: impl FnMut(usize, &Meter),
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
            Meter::new(rate, loudness_weights(format, c))
        })
        .collect();
    let mut done = 0i64;
    while done < total {
        go_on(control)?;
        let n = (total - done).min(4096) as usize;
        let sounds = mix.read_tracks(n)?;
        for (k, ((meter, sound), &c)) in (meters.iter_mut().zip(&sounds).zip(&channels)).enumerate()
        {
            let sound = &sound[..(n * usize::from(c)).min(sound.len())];
            meter.push(sound, |_, meter| stepped(k, meter));
        }
        done += n as i64;
    }
    meters.iter_mut().for_each(Meter::finish);
    Ok(meters)
}
