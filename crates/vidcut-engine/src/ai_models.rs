use std::collections::HashMap;
use std::path::Path;

use vidcut_ai::interpolate;
use vidcut_ai::upscale::{self, flashvsr, nanovsr};
use vidcut_media::error::{Error, Result};
use vidcut_plan::render::{RenderPlan, Shape, VideoPiece};
use vidcut_project::model::{Media, MediaFile, MediaId, Project, Retime, Upscaler};
use vidcut_render::upscale_sizes;

struct Enlarging<'a> {
    media: &'a Media,
    upscaler: Upscaler,
    from: (u32, u32),
    made: (u32, u32),
}

fn off(files: &str) -> Error {
    Error::Invalid(format!(
        "AI Fast and AI Slow are off on macOS: set the Upscaler of {files} to AI or Classic"
    ))
}

fn refused(upscaler: Upscaler, files: &str) -> Error {
    Error::Invalid(format!(
        "{} can't take {files}: set their Upscaler to Classic, or their Upscale to Off",
        upscaler.model_name()
    ))
}

fn listed(files: impl Iterator<Item = String>) -> String {
    let mut files: Vec<String> = files.collect();
    files.sort();
    files.dedup();
    files.join(", ")
}

fn enlarging<'a>(p: &'a Project, plans: &[&RenderPlan]) -> Vec<Enlarging<'a>> {
    let mut probed: HashMap<MediaFile, Option<Shape>> = HashMap::new();
    let mut work = Vec::new();
    for plan in plans {
        for (layer, _) in plan
            .video
            .iter()
            .flat_map(VideoPiece::with_flat_pieces)
            .flat_map(VideoPiece::layers)
        {
            let VideoPiece::Source {
                media,
                path,
                upscale,
                placed,
                ..
            } = layer
            else {
                continue;
            };
            if !upscale.ai() {
                continue;
            }
            let Some(m) = media.and_then(|id| p.media(id)) else {
                continue;
            };
            let shape = if **path == *m.path {
                let Some(v) = m.video_as_read() else {
                    continue;
                };
                upscale_sizes::shape_of(&v)
            } else {
                let entry = probed.entry(path.clone()).or_insert_with(|| {
                    vidcut_media::probe::probe(path, None)
                        .ok()
                        .and_then(|i| i.video)
                        .map(|v| Shape {
                            size: (v.width, v.height),
                            sar: v.sar,
                            rotation: v.rotation,
                        })
                });
                match *entry {
                    Some(found) => found,
                    None => match m.fresh_proxy() {
                        Some(proxy) => Shape {
                            size: (proxy.width, proxy.height),
                            sar: (1, 1),
                            rotation: 0,
                        },
                        None => continue,
                    },
                }
            };
            let out = (plan.width, plan.height);
            let sizes = upscale_sizes::ai_sizes(shape, out, placed, *upscale);
            if let Some((from, made)) = sizes {
                work.push(Enlarging {
                    media: m,
                    upscaler: upscale.upscaler,
                    from,
                    made,
                });
            }
        }
    }
    work
}

pub(crate) fn check_upscale<'a>(
    p: &Project,
    plans: impl IntoIterator<Item = &'a RenderPlan>,
    dir: &Path,
    download: bool,
) -> Result<()> {
    let plans: Vec<&RenderPlan> = plans.into_iter().collect();
    let work = enlarging(p, &plans);
    let files = listed(
        work.iter()
            .filter(|w| upscale::off_here(w.upscaler))
            .map(|w| w.media.name.clone()),
    );
    if !files.is_empty() {
        return Err(off(&files));
    }
    for upscaler in [Upscaler::AiSlow, Upscaler::Macos] {
        let files = listed(
            work.iter()
                .filter(|w| w.upscaler == upscaler)
                .filter_map(|w| {
                    upscale::why_not(upscaler, w.from)
                        .map(|why| format!("{} ({why})", w.media.name))
                }),
        );
        if !files.is_empty() {
            return Err(refused(upscaler, &files));
        }
    }
    let mut fast_sizes: Vec<(u32, u32)> = work
        .iter()
        .filter(|w| w.upscaler == Upscaler::AiFast)
        .map(|w| w.from)
        .collect();
    fast_sizes.sort();
    fast_sizes.dedup();
    if !fast_sizes.is_empty() {
        nanovsr::check(&fast_sizes, dir, download)?;
    }
    let mut sizes: Vec<flashvsr::Sizes> = work
        .iter()
        .filter(|w| w.upscaler == Upscaler::AiSlow)
        .map(|w| (w.from, w.made))
        .collect();
    sizes.sort();
    sizes.dedup();
    if !sizes.is_empty() {
        flashvsr::check(&sizes, dir, download)?;
    }
    if work.iter().any(|w| w.upscaler == Upscaler::Macos) {
        upscale::macos::get_ready(download)?;
    }
    Ok(())
}

pub(crate) fn check_interpolate<'a>(
    p: &Project,
    plans: impl IntoIterator<Item = &'a RenderPlan>,
    dir: &Path,
    download: bool,
) -> Result<()> {
    let mut used: Vec<(Retime, Option<MediaId>)> = Vec::new();
    let mut smooth: Vec<Retime> = Vec::new();
    for plan in plans {
        for piece in plan.video.iter().flat_map(VideoPiece::with_flat_pieces) {
            for (layer, _) in piece.layers() {
                if let VideoPiece::Source { media, retime, .. } = layer
                    && !retime.is_nearest()
                    && !used.iter().any(|(r, m)| r == retime && m == media)
                {
                    used.push((*retime, *media));
                }
            }
            for s in piece.smooths().into_iter().flatten() {
                if !smooth.contains(&s.retime) {
                    smooth.push(s.retime);
                }
            }
        }
    }
    if let Some(r) = smooth.iter().find(|r| interpolate::off_here(**r)) {
        return Err(Error::Invalid(format!(
            "{} doesn't run on this computer: set the Process of each Smooth Cut that uses it \
             to another process",
            r.model_name()
        )));
    }
    let mut off: Vec<String> = used
        .iter()
        .filter(|(r, _)| interpolate::off_here(*r))
        .filter_map(|(_, id)| p.media((*id)?).map(|m| m.name.clone()))
        .collect();
    off.sort();
    off.dedup();
    if !off.is_empty() {
        #[cfg(target_os = "macos")]
        let (which, instead) = ("AI Fast and AI Slow are off on macOS for now", "AI");
        #[cfg(not(target_os = "macos"))]
        let (which, instead) = ("AI of macOS is on macOS only", "AI Fast or AI Slow");
        return Err(Error::Invalid(format!(
            "{which}: set the Retime Process of {} to {instead}",
            off.join(", ")
        )));
    }
    let mut models: Vec<Retime> = used
        .iter()
        .map(|(r, _)| *r)
        .chain(smooth)
        .filter(Retime::ai)
        .collect();
    models.sort_by_key(|r| *r as u8);
    models.dedup();
    for r in models {
        interpolate::get_ready(dir, r, download)?;
    }
    Ok(())
}
