use std::path::Path;

use crate::error::{Error, Result};

struct FloatImage {
    width: usize,
    height: usize,
    rgba: Vec<f32>,
}

pub fn exr_floats(path: &Path) -> Result<(u32, u32, Vec<f32>)> {
    use ::exr::prelude::{RgbaChannels, Vec2, read_first_rgba_layer_from_file};
    let image = read_first_rgba_layer_from_file(
        path,
        |from: Vec2<usize>, _: &RgbaChannels| {
            let w = from.0.max(1);
            let h = from.1.max(1);
            FloatImage {
                width: w,
                height: h,
                rgba: vec![0.0; w * h * 4],
            }
        },
        |img: &mut FloatImage, at: Vec2<usize>, (r, g, b, a): (f32, f32, f32, f32)| {
            if at.0 >= img.width || at.1 >= img.height {
                return;
            }
            let base = (at.1 * img.width + at.0) * 4;
            let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
            img.rgba[base] = clean(r);
            img.rgba[base + 1] = clean(g);
            img.rgba[base + 2] = clean(b);
            img.rgba[base + 3] = if a.is_finite() { a } else { 1.0 };
        },
    )
    .map_err(|e| Error::Invalid(format!("reading {}: {e}", path.display())))?;
    let out = image.layer_data.channel_data.pixels;
    Ok((out.width as u32, out.height as u32, out.rgba))
}
