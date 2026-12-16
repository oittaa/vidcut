use std::path::Path;

use crate::render::{RenderPlan, VideoPiece};
use vidcut_project::model::{ColorSpace, Media, MediaId, Project, Upscale};

pub fn apply_proxies(
    plan: &mut RenderPlan,
    project: &Project,
    proxies: &Path,
    exists: impl Fn(&Path) -> bool,
    unfit: impl Fn(&Media, Upscale) -> bool,
) {
    if !project.settings.use_proxies {
        return;
    }
    use_proxies(plan, project, proxies, exists, unfit);
}

pub fn use_proxies(
    plan: &mut RenderPlan,
    project: &Project,
    proxies: &Path,
    exists: impl Fn(&Path) -> bool,
    unfit: impl Fn(&Media, Upscale) -> bool,
) -> Vec<MediaId> {
    let mut used = Vec::new();
    for piece in plan.video.iter_mut().flat_map(VideoPiece::flat_layers_mut) {
        let VideoPiece::Source {
            media,
            path,
            image,
            color_space,
            upscale,
            camera_raw,
            ..
        } = piece
        else {
            continue;
        };
        let Some(m) = media
            .and_then(|id| project.media(id))
            .filter(|m| !unfit(m, *upscale))
        else {
            continue;
        };
        let Some(proxy) = m.fresh_proxy() else {
            continue;
        };
        let file = proxy.path_in(proxies);
        if exists(&file) {
            vidcut_project::disk_cache::used(&file);
            *path = file.into();
            *image = None;
            *color_space = ColorSpace::Tagged;
            *camera_raw = None;
            if !used.contains(&m.id) {
                used.push(m.id);
            }
        }
    }
    used
}
