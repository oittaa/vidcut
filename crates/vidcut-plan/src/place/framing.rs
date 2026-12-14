use crate::render::Placed;
use vidcut_project::model::InputSizing;

use super::effects::Working;
use super::transform::Placing;

pub fn whole_frame(placed: &[Vec<Placed>], frame: (f64, f64)) -> bool {
    placed.iter().flatten().any(|p| {
        Placing::whole(std::slice::from_ref(&*p.for_effects()), frame)
            .effects
            .iter()
            .any(Working::at_frame_size)
    })
}

pub fn detail(placed: &[Placed]) -> f64 {
    placed.first().map_or(1.0, |p| {
        let near = p.picture.dynamic_zoom.map_or(1.0, |z| z.closest());
        let [mx, my] = p.mapped.unwrap_or([1.0, 1.0]);
        let sizing = (p.picture.input_sizing.as_ref()).map_or(1.0, InputSizing::largest_scale);
        p.picture.largest_zoom() * sizing * mx.max(my) / near
    })
}
