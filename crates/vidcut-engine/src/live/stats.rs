use std::time::Duration;

use vidcut_ai::{interpolate, upscale as scaler};
use vidcut_bridge::{
    CopiedStats, DecodingStats, KeptStats, LayerMade, MadeStats, PictureStats, PlaybackStats,
    PlayerStats, RetimeStats, SoundStats, UpscaleStats, ViewerStats,
};
use vidcut_draw::screen::{Made, Upscaled};
use vidcut_media::card::Layout;
use vidcut_media::color::Matrix;
use vidcut_plan::render::BLACK;
use vidcut_play::player::{self as engine, PlaysOn};
use vidcut_project::model::{Hdr, Retime, Upscale, hex};

pub fn player(engine: &engine::Player, viewer: Option<ViewerStats>) -> PlayerStats {
    let s = engine.stats();
    let mb = |(used, budget): (usize, usize)| [used >> 20, budget >> 20];
    let decoding = s
        .shown
        .as_ref()
        .and_then(|shown| shown.picture.decoding())
        .map(|d| DecodingStats {
            codec: d.codec.clone(),
            profile: d.profile.clone(),
            fps: d.fps,
            interlaced: d.interlaced,
            rotation: d.rotation,
            decoder: d.decoder.clone(),
            runs_on: d.gpu.clone().unwrap_or_else(|| "CPU".into()),
            why_cpu: d
                .why
                .clone()
                .or(s.cpu.map(String::from))
                .filter(|_| d.gpu.is_none()),
        });
    let picture = s.shown.as_ref().map(|shown| {
        let p = &shown.picture;
        let c = p.colors();
        let layout = match p.layout() {
            Layout::Yuv420p => "YUV420P",
            Layout::Nv12 => "NV12",
            Layout::P010 => "P010",
            Layout::Yuv420p10 => "YUV420P10",
            Layout::Yuv422p => "YUV422P",
            Layout::Yuv422p10 => "YUV422P10",
            Layout::P210 => "P210",
            Layout::Yuv444p12 => "YUV444P12",
            Layout::P416 => "P416",
            Layout::Ayuv64 => "AYUV64",
            Layout::Rgb => "RGB24",
            Layout::Rgb48 => "RGB48",
            Layout::Gbrp16 => "GBRP16",
            Layout::Gbrpf16 => "GBRPF16",
            Layout::Gbrpf32 => "GBRPF32",
            Layout::Rgbaf32 => "RGBAF32",
        };
        let matrix = match c.matrix {
            Matrix::Bt601 => "BT.601",
            Matrix::Bt709 => "BT.709",
            Matrix::Bt2020 => "BT.2020",
        };
        PictureStats {
            frame: shown.frame,
            exact: shown.exact,
            size: [p.width(), p.height()],
            layout: layout.into(),
            matrix: matrix.into(),
            range: if c.full_range { "full" } else { "video" }.into(),
            hdr: c.hdr.map(|h| {
                match h {
                    Hdr::Pq => "PQ",
                    Hdr::Hlg => "HLG",
                }
                .into()
            }),
            memory: match p.gpu() {
                Some(k) => format!("{} memory", k.label()),
                None if p.held() => "GPU memory".into(),
                None => "memory".into(),
            },
        }
    });
    let made = s.shown.as_ref().and_then(|shown| made(&shown.picture));
    let device = match &s.plays_on {
        PlaysOn::Default => "System default".into(),
        PlaysOn::Chosen(id) => id.clone(),
        PlaysOn::Missing(id) => format!("System default ({id} isn't connected)"),
    };
    let upscale = upscale(s.upscales.first().copied(), &scaler::report());
    let retime = retime(s.retimes.first().copied(), &interpolate::report());
    PlayerStats {
        decoding,
        picture,
        made,
        render_cache: None,
        upscale,
        retime,
        viewer,
        playback: PlaybackStats {
            frames: s.frames,
            late: s.late,
            skipped: s.skipped,
            copied_down: CopiedStats {
                frames: s.copies.down,
                bytes: s.copies.down_bytes,
            },
            copied_up: CopiedStats {
                frames: s.copies.up,
                bytes: s.copies.up_bytes,
            },
        },
        kept: KeptStats {
            ahead: s.ahead,
            behind: s.behind,
            pictures: s.kept,
            memory_mb: mb(s.memory),
            video_mb: mb(s.video),
            shared: s.shared,
        },
        sound: SoundStats {
            device,
            rate: s.rate,
            channels: s.channels,
            latency_ms: s.latency.map(|l| (l.as_secs_f64() * 1000.0).round()),
        },
    }
}

fn made(picture: &vidcut_draw::screen::Picture) -> Option<MadeStats> {
    let origins: Vec<_> = std::iter::once(picture.origin())
        .chain(picture.over().iter().map(|o| o.picture.origin()))
        .collect();
    origins.iter().any(Option::is_some).then(|| MadeStats {
        layers: origins
            .iter()
            .flat_map(|o| match o.and_then(|o| o.cached.as_deref()) {
                Some(c) => c
                    .layers
                    .iter()
                    .map(|l| l.map_or_else(not_recorded, |(m, u)| layer_made(m, u, None)))
                    .collect(),
                None => vec![o.map_or_else(not_recorded, layer)],
            })
            .collect(),
        written: origins
            .iter()
            .flatten()
            .find_map(|o| o.cached.as_ref())
            .map(|c| c.written),
    })
}

fn layer(origin: &vidcut_draw::screen::Origin) -> LayerMade {
    let secs = origin.when.elapsed().as_secs_f64();
    layer_made(origin.made, origin.upscaled, Some(secs))
}

fn layer_made(how: Made, upscaled: Option<Upscaled>, secs_ago: Option<f64>) -> LayerMade {
    let frame =
        |f: Option<i64>| f.map_or_else(|| "A source frame".into(), |f| format!("Frame {f}"));
    let made = |r: Retime, at: f64, took: Duration| {
        format!(
            "{} at {at:.2}, in {:.0} ms",
            r.model_name(),
            took.as_secs_f64() * 1e3
        )
    };
    let (source, retime, smooth_cut) = match how {
        Made::Solid(BLACK) => ("Black".into(), None, None),
        Made::Solid(color) => (format!("Color {}", hex(color)), None, None),
        Made::Generated => ("A generator".into(), None, None),
        Made::Still => ("A still image".into(), None, None),
        Made::Source(f) => (format!("{}, as it is", frame(f)), None, None),
        Made::Between {
            retime,
            frames,
            at,
            took,
        } => {
            let frames = match frames {
                [Some(a), Some(b)] => format!("Frames {a} and {b}"),
                _ => "Two source frames".into(),
            };
            (frames, Some(made(retime, at, took)), None)
        }
        Made::Nearer {
            retime,
            frame: f,
            at,
        } => {
            let nearer = format!(
                "{}, nearer frame at {at:.2}: a shot change",
                retime.model_name()
            );
            (frame(f), Some(nearer), None)
        }
        Made::Smooth { retime, at, took } => (
            "Both sides of the cut".into(),
            None,
            Some(made(retime, at, took)),
        ),
    };
    let upscaler = upscaled.map(|u| {
        let name = u.upscaler.model_name();
        match u.sizes {
            Some([(w, h), (mw, mh)]) => format!("{name}, {w}×{h} → {mw}×{mh}"),
            None => format!("{name}, not used: the frame needs no enlarging"),
        }
    });
    LayerMade {
        secs_ago,
        source,
        retime,
        smooth_cut,
        upscaler,
    }
}

fn not_recorded() -> LayerMade {
    LayerMade {
        secs_ago: None,
        source: "Not recorded".into(),
        retime: None,
        smooth_cut: None,
        upscaler: None,
    }
}

fn retime(retime: Option<Retime>, report: &interpolate::Report) -> Option<RetimeStats> {
    let retime = retime?;
    let last = report
        .made
        .as_ref()
        .filter(|m| m.retime == retime)
        .map(|m| {
            let (w, h) = m.size;
            match m.took {
                Some(took) => format!(
                    "{w}×{h} at {:.2} in {:.0} ms",
                    m.at,
                    took.as_secs_f64() * 1e3
                ),
                None => format!("Nearer frame at {:.2}: a shot change", m.at),
            }
        });
    Some(RetimeStats {
        process: retime.model_name().to_string(),
        runs_on: report.runs_on.clone(),
        last,
    })
}

fn upscale(s: Option<Upscale>, report: &scaler::Report) -> Option<UpscaleStats> {
    if s.is_none() && report.making.is_none() {
        return None;
    }
    let upscaler = s.map(|s| s.model_name());
    let mine = |w: &Option<scaler::Work>| {
        w.clone()
            .filter(|w| s.map(|s| s.upscaler) == Some(w.upscaler))
    };
    let (making, made) = (mine(&report.making), mine(&report.made));
    let working = s.map_or(report.making.as_ref().map(|w| w.upscaler), |s| {
        Some(s.upscaler)
    });
    let size = |(w, h): (u32, u32)| format!("{w}×{h}");
    let frames = |(a, b): (i64, i64)| match a == b {
        true => format!("Source frame {a}"),
        false => format!("Source frames {a}–{b}"),
    };
    let secs = |d: std::time::Duration| format!("{:.1} s", d.as_secs_f64());
    Some(UpscaleStats {
        upscaler,
        scale: s,
        runs_on: report
            .devices
            .iter()
            .find(|(u, _)| Some(*u) == working)
            .map(|(_, d)| d.clone()),
        sizes: making
            .as_ref()
            .or(made.as_ref())
            .or(report.making.as_ref().filter(|_| s.is_none()))
            .map(|w| format!("{} → {}", size(w.from), size(w.made))),
        state: match (&making, &report.making) {
            (Some(w), _) => Some(format!(
                "Making {} · {} so far",
                frames(w.frames).to_lowercase(),
                secs(w.started.elapsed())
            )),
            (None, Some(w)) => Some(format!(
                "{} still making {} · {} so far",
                w.upscaler.model_name(),
                frames(w.frames).to_lowercase(),
                secs(w.started.elapsed())
            )),
            (None, None) => s.is_some_and(|s| s.ai()).then(|| "Idle".into()),
        },
        last: made.map(|w| {
            format!(
                "{} in {}",
                frames(w.frames),
                secs(w.took.unwrap_or_default())
            )
        }),
    })
}
