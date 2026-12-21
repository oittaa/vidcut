use vidcut_plan::render::RenderPlan;
use vidcut_project::analysis::Loudness;
use vidcut_project::loudness::Meter;

use vidcut_media::control::RenderControl;
use vidcut_media::error::Result;
use vidcut_media::sound::{DECLICK_MS, loudness_weights};
use vidcut_render::ScanConfig;
use vidcut_render::audio::AudioMix;

pub fn loudness(plan: &RenderPlan, plugins: &ScanConfig) -> Result<Loudness> {
    loudness_cached(plan, plugins, &vidcut_render::Caches::default())
}

pub fn loudness_cached(
    plan: &RenderPlan,
    plugins: &ScanConfig,
    caches: &vidcut_render::Caches,
) -> Result<Loudness> {
    let tracks = [(plan.bus, plan.channels)];
    let mut each = tracks_loudness(plan, &tracks, DECLICK_MS, None, plugins, caches)?;
    Ok(each.swap_remove(0))
}

fn go_on(control: Option<&RenderControl>) -> Result<()> {
    vidcut_media::cancel::stop()?;
    control.map_or(Ok(()), RenderControl::wait_if_paused)
}

pub(crate) fn tracks_loudness(
    plan: &RenderPlan,
    tracks: &[(usize, u16)],
    declick_ms: u32,
    control: Option<&RenderControl>,
    plugins: &ScanConfig,
    caches: &vidcut_render::Caches,
) -> Result<Vec<Loudness>> {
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
        for ((meter, sound), &c) in meters.iter_mut().zip(&sounds).zip(&channels) {
            meter.push(&sound[..(n * usize::from(c)).min(sound.len())]);
        }
        done += n as i64;
    }
    Ok((meters.into_iter())
        .map(|mut m| {
            m.finish();
            m.loudness()
        })
        .collect())
}
