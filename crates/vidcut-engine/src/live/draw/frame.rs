use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use vidcut_project::model::SheetId;

use vidcut_base::{Error, Result};
use vidcut_media::card::Offscreen;
use vidcut_play::player::{Config, ManualOutput, Player};
use vidcut_project::playback::SubtitleView;
use vidcut_project::time::TimeSpec;
use vidcut_project::{Project, lookup};
use vidcut_render::screen::scope::{LARGEST, SMALLEST, marks};
use vidcut_render::screen::{Screen, Shown, drawing};
use vidcut_settings::preferences::Scope;

const WAIT: Duration = Duration::from_secs(60);

fn failed(what: &str) -> Error {
    Error::internal(format!("the viewer's frame: {what}"))
}

struct Frame {
    at: i64,
    hardware: bool,
    offscreen: Arc<Offscreen>,
    shown: Shown,
    _player: Player,
}

impl Frame {
    fn of(
        p: &Project,
        sheet_id: &SheetId,
        at: &TimeSpec,
        playhead: Option<i64>,
        hardware: bool,
        caches: &vidcut_render::Caches,
    ) -> Result<Self> {
        let t = p.time_context(sheet_id, playhead).resolve(at)?;
        if t < 0 || t >= p.end(sheet_id).max(1) {
            return Err(Error::invalid(format!(
                "frame {t} is outside the timeline (0..{})",
                p.end(sheet_id)
            )));
        }
        vidcut_media::card::retry_lost();
        let offscreen = vidcut_media::card::offscreen().map_err(|e| failed(&e))?;
        let (info, gpu) = (&offscreen.adapter, drawing(&offscreen));
        vidcut_media::gpus::set_viewer_gpu(vidcut_media::gpus::adapter_id(
            info.vendor,
            info.device,
            &info.device_pci_bus_id,
        ));
        let mut plan = vidcut_plan::render::flatten_video(p, sheet_id, t, t + 1)?;
        plan.fonts = crate::present_fonts(p);
        if let Some(lut) = &plan.output_lut {
            vidcut_render::load_lut(lut).map_err(|e| Error::invalid(e.to_string()))?;
        }
        let config = Config {
            audio_scrubbing: false,
            hardware,
            gpu_pictures: gpu.gpu_pictures(),
            caches: caches.clone(),
            ..Config::default()
        };
        let player = Player::new(plan, config, Box::new(ManualOutput::new()))
            .map_err(|e| failed(&e.to_string()))?;
        player.set_subtitles(
            lookup::nested::shown_subtitles(p, sheet_id)
                .map(|(style, cues)| SubtitleView { style, cues }),
        );
        player.follow(t, 0.0);
        let started = Instant::now();
        let shown = loop {
            if let Some(shown) = player.present(Instant::now()).filter(|s| s.exact) {
                break shown;
            }
            let status = player.status();
            if status.failed.is_some() {
                return Err(Error::media(status.error.unwrap_or_default()));
            }
            if started.elapsed() > WAIT {
                return Err(failed("the player gave no picture"));
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        Ok(Self {
            at: t,
            hardware,
            offscreen,
            shown,
            _player: player,
        })
    }

    fn draw(&self, screen: &mut Screen, width: u32, height: u32, preview: bool) {
        let shown = &self.shown;
        let kernels: Vec<u32> = match preview {
            true => shown
                .scales
                .iter()
                .map(|&k| vidcut_render::screen::kernel(k))
                .collect(),
            false => Vec::new(),
        };
        screen.set_shown(Some(shown));
        screen.set_gpu_decoding(self.hardware);
        screen.draw(
            drawing(&self.offscreen),
            Some(&shown.picture),
            &shown.titles,
            (&shown.placed, &kernels, shown.colors),
            width,
            height,
        );
    }

    fn renderer(&self) -> String {
        let info = &self.offscreen.adapter;
        format!("{:?} on {}", info.backend, info.name)
    }
}

fn write_png(out: &Path, image: &vidcut_project::image::Image) -> Result<()> {
    vidcut_export::export::still::write_rgba_png(out, image.width, image.height, &image.rgba)
        .map_err(|e| failed(&e.to_string()))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    p: &Project,
    sheet_id: &SheetId,
    at: &TimeSpec,
    out: &Path,
    width: Option<u32>,
    playhead: Option<i64>,
    (hardware, upscale): (bool, bool),
    caches: &vidcut_render::Caches,
) -> Result<vidcut_commands::FrameRenderAnswer> {
    let frame = Frame::of(p, sheet_id, at, playhead, hardware, caches)?;
    let s = &p.settings;
    let w = width.unwrap_or(s.width).max(2);
    let h = ((u64::from(w) * u64::from(s.height) / u64::from(s.width.max(1))) as u32).max(2);
    let mut screen = caches.screen();
    frame.draw(&mut screen, w, h, upscale);
    let image = screen
        .read(drawing(&frame.offscreen))
        .ok_or_else(|| failed("the GPU gave no picture back"))?;
    write_png(out, &image)?;
    let picture = &frame.shown.picture;
    let layers: Vec<vidcut_commands::FrameRenderLayer> = std::iter::once(&**picture)
        .chain(picture.over().iter().map(|o| &*o.picture))
        .map(layer)
        .collect();
    Ok(vidcut_commands::FrameRenderAnswer {
        path: out.to_path_buf(),
        frame: frame.at,
        width: image.width,
        height: image.height,
        viewer: Some(true),
        renderer: Some(frame.renderer().to_string()),
        layers: Some(layers),
    })
}

fn scope_size(scope: Scope, (width, height): (Option<u32>, Option<u32>)) -> Result<(u32, u32)> {
    let square = scope == Scope::Vectorscope;
    let (w, h) = match (width, height, square) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, true) => (w, w),
        (Some(w), None, false) => (w, w / 2),
        (None, Some(h), true) => (h, h),
        (None, Some(h), false) => (h.saturating_mul(2), h),
        (None, None, true) => (512, 512),
        (None, None, false) => (1024, 512),
    };
    if [w, h].iter().any(|v| !(SMALLEST..=LARGEST).contains(v)) {
        return Err(Error::invalid(format!(
            "a scope of {w}x{h}: each side is {SMALLEST} to {LARGEST} pixels"
        )));
    }
    Ok((w, h))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn scope(
    p: &Project,
    sheet_id: &SheetId,
    at: &TimeSpec,
    out: &Path,
    scope: Scope,
    size: (Option<u32>, Option<u32>),
    (hardware, upscale, prefs): (bool, bool, vidcut_settings::preferences::Scopes),
    caches: &vidcut_render::Caches,
) -> Result<vidcut_commands::FrameScopeAnswer> {
    let size = scope_size(scope, size)?;
    let frame = Frame::of(p, sheet_id, at, None, hardware, caches)?;
    let gpu = drawing(&frame.offscreen);
    let lut = p.settings.scopes_lut_file().map(vidcut_render::load_lut);
    let lut = lut.transpose().map_err(|e| Error::invalid(e.to_string()))?;
    let mut screen = caches.screen();
    screen.set_scopes_lut(lut);
    screen.scoping(true);
    frame.draw(&mut screen, p.width(), p.height(), upscale);
    screen.scopes(gpu, &[(scope, size)], prefs);
    let image = screen
        .read_scope(gpu, scope)
        .ok_or_else(|| failed("the GPU gave no scope back"))?;
    write_png(out, &image)?;
    let colors = frame.shown.colors;
    let marks: Vec<vidcut_commands::ScopeMark> = marks(scope, (colors, prefs), size)
        .into_iter()
        .map(|m| vidcut_commands::ScopeMark {
            label: m.label,
            x: m.at[0],
            y: m.at[1],
        })
        .collect();
    Ok(vidcut_commands::FrameScopeAnswer {
        path: out.to_path_buf(),
        scope,
        frame: frame.at,
        width: image.width,
        height: image.height,
        colors: colors.name().to_string(),
        scale: prefs.scale,
        video_levels: prefs.video_levels,
        marks,
        renderer: frame.renderer().to_string(),
    })
}

fn layer(picture: &vidcut_render::screen::Picture) -> vidcut_commands::FrameRenderLayer {
    vidcut_commands::FrameRenderLayer {
        layout: format!("{:?}", picture.layout()),
        held_in: picture.gpu().map_or("memory".into(), |k| format!("{k:?}")),
    }
}
