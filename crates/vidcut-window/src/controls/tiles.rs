use std::collections::HashSet;

use eframe::egui::{self, Color32, Painter, Rect, TextureId, pos2, vec2};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use vidcut_project::model::{Media, MediaId, Project};
use vidcut_project::pace::Pace;

use crate::bridge::{Picture, Sheets, Strips, TileKey, Tiled};

pub(crate) trait TilePages {
    fn add_page(&mut self, id: TextureId, view: &wgpu::TextureView);
    fn drop_page(&mut self, id: TextureId);
}

struct Registered<'a> {
    render: &'a RenderState,
    board: &'a mut dyn TilePages,
}

impl Sheets for Registered<'_> {
    fn made(&mut self, sheet: &wgpu::TextureView) -> u64 {
        let id = self.render.renderer.write().register_native_texture(
            &self.render.device,
            sheet,
            wgpu::FilterMode::Linear,
        );
        self.board.add_page(id, sheet);
        match id {
            TextureId::User(id) | TextureId::Managed(id) => id,
        }
    }

    fn gone(&mut self, sheet: u64) {
        let id = TextureId::User(sheet);
        self.board.drop_page(id);
        self.render.renderer.write().free_texture(&id);
    }
}

pub(crate) fn begin_frame(
    strips: &mut dyn Strips,
    (render, board): (&RenderState, &mut dyn TilePages),
    p: Option<&Project>,
    thumbs: &HashSet<MediaId>,
) {
    strips.begin_frame(p, thumbs, &mut Registered { render, board });
}

pub(crate) fn texture(picture: &Picture) -> TextureId {
    TextureId::User(picture.sheet)
}

pub(crate) fn uv(picture: &Picture) -> Rect {
    let part = |at: u16, axis: usize| f32::from(at) / picture.side[axis] as f32;
    let from = pos2(part(picture.from[0], 0), part(picture.from[1], 1));
    Rect::from_min_size(
        from,
        vec2(part(picture.size[0], 0), part(picture.size[1], 1)),
    )
}

pub(crate) fn paint(picture: &Picture, painter: &Painter, rect: Rect, tint: Color32) {
    painter.image(texture(picture), rect, uv(picture), tint);
}

pub(crate) fn tile_step(frames_per_tile: f64) -> i64 {
    if frames_per_tile.is_nan() || frames_per_tile < 2.0 {
        return 1;
    }
    let exp = frames_per_tile.log2().floor().min(40.0) as u32;
    1i64 << exp
}

pub(crate) fn tile_frame(source_in: i64, phase: f64, pace: &Pace, edge: f64, frames: i64) -> i64 {
    vidcut_project::pace::ClipPlay::new(
        source_in,
        phase,
        pace.clone(),
        vidcut_project::time::Rational::ONE,
    )
    .raw_media_frame((edge.floor() as i64).clamp(0, (frames - 1).max(0)))
    .max(0)
}

pub(crate) fn tile_height(px: f32) -> u32 {
    ((px / 16.0).ceil().max(1.0) as u32) * 16
}

pub(crate) fn tile_key(
    ctx: &egui::Context,
    m: &Media,
    frame: i64,
    px: f32,
) -> Option<(TileKey, u32)> {
    let aspect = m.aspect()?;
    let height = tile_height(px * ctx.pixels_per_point());
    let width = (height as f32 * aspect).round().max(1.0) as u32;
    let key = TileKey {
        of: Tiled::Media(m.id),
        frame,
        height,
    };
    Some((key, width))
}

pub(crate) fn tile_picture(
    t: &dyn Strips,
    ctx: &egui::Context,
    p: &Project,
    m: &Media,
    frame: i64,
    px: f32,
    within: i64,
) -> Option<Picture> {
    let (key, width) = tile_key(ctx, m, frame, px)?;
    t.want(p, m, &key, width)
        .or_else(|| t.nearest(m.id, key.height, frame, within))
        .or_else(|| t.nearest_any_height(m.id, frame))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_powers_of_two_a_tile_wide_at_most() {
        assert_eq!(tile_step(0.3), 1);
        assert_eq!(tile_step(1.0), 1);
        assert_eq!(tile_step(2.0), 2);
        assert_eq!(tile_step(7.9), 4);
        assert_eq!(tile_step(8.0), 8);
        assert_eq!(tile_step(300.0), 256);
        assert_eq!(tile_step(f64::NAN), 1);
    }

    #[test]
    fn a_tile_shows_the_frame_under_its_left_edge() {
        assert_eq!(tile_frame(100, 0.0, &Pace::of(1.0, 0), 0.0, 1000), 100);
        assert_eq!(tile_frame(100, 0.0, &Pace::of(1.0, 0), 80.9, 1000), 180);
        assert_eq!(tile_frame(100, 0.0, &Pace::of(1.0, 0), 2000.0, 1000), 1099);
        assert_eq!(tile_frame(100, 0.0, &Pace::of(0.25, 0), 81.0, 1000), 120);
        assert_eq!(tile_frame(500, 0.0, &Pace::of(-1.0, 0), 80.5, 1000), 419);
        assert_eq!(tile_frame(500, 0.0, &Pace::of(0.0, 0), 80.0, 1000), 500);
        assert_eq!(tile_frame(-1, 0.75, &Pace::of(1.0, 0), 0.0, 10), 0);
    }

    #[test]
    fn heights_round_up_to_sixteen() {
        assert_eq!(tile_height(1.0), 16);
        assert_eq!(tile_height(36.0), 48);
        assert_eq!(tile_height(48.0), 48);
        assert_eq!(tile_height(49.0), 64);
    }
}
