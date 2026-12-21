use eframe::egui::{Rect, vec2};
use vidcut_project::model::{MediaId, Project};

use crate::controls::theme::fit;

pub(crate) const SNAP_PX: f32 = 8.0;

pub(crate) struct GridCell {
    pub(crate) number: Option<usize>,
    pub(crate) label: Option<String>,
    pub(crate) media: Option<MediaId>,
    pub(crate) frame: Option<f64>,
    pub(crate) active: bool,
    pub(crate) outlined: bool,
}

pub(crate) fn grid_pictures(
    area: Rect,
    p: &Project,
    count: usize,
    shape: Option<(usize, usize)>,
) -> Vec<Rect> {
    let aspect = p.width() as f32 / p.height().max(1) as f32;
    let (cols, rows) = shape.unwrap_or_else(|| {
        let cols = (1..=count).find(|c| c * c >= count).unwrap_or(1);
        (cols, count.div_ceil(cols).max(1))
    });
    let size = vec2(area.width() / cols as f32, area.height() / rows as f32);
    (0..count)
        .map(|i| {
            let cell = Rect::from_min_size(
                area.min + vec2(size.x * (i % cols) as f32, size.y * (i / cols) as f32),
                size,
            );
            fit(cell.shrink(6.0), aspect)
        })
        .collect()
}
