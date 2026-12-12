use std::collections::HashMap;
use std::path::PathBuf;

use super::{RenderPlan, VideoPiece};

#[derive(Debug, Clone)]
pub struct Shown(RenderPlan);

impl Shown {
    pub fn of(plan: &RenderPlan) -> Self {
        let mut plan = plan.clone();
        let mut stamps: HashMap<PathBuf, PathBuf> = HashMap::new();
        let mut stamp = |path: &mut PathBuf| {
            let stamped = stamps
                .entry(path.clone())
                .or_insert_with_key(|p| crate::cube::stamp(p).into());
            path.clone_from(stamped);
        };
        for layer in plan.video.iter_mut().flat_map(VideoPiece::flat_layers_mut) {
            if let VideoPiece::Source {
                path, input_lut, ..
            } = layer
            {
                stamp(path);
                input_lut.iter_mut().for_each(&mut stamp);
            }
        }
        plan.output_lut.iter_mut().for_each(&mut stamp);
        Self(plan)
    }

    pub fn same_frames(&self, other: &Self) -> i64 {
        let (a, b) = (&self.0, &other.0);
        if every_frame(a) != every_frame(b) {
            return 0;
        }
        let (mut same, mut x, mut y) = (0, (0, 0), (0, 0));
        while let (Some(p), Some(q)) = (a.video.get(x.0), b.video.get(y.0)) {
            let n = (p.frames() - x.1).min(q.frames() - y.1);
            if crate::render_cache::shown(p, x.1, n) != crate::render_cache::shown(q, y.1, n) {
                break;
            }
            same += n;
            for (at, piece) in [(&mut x, p), (&mut y, q)] {
                at.1 += n;
                if at.1 >= piece.frames() {
                    *at = (at.0 + 1, 0);
                }
            }
        }
        same
    }
}

fn every_frame(p: &RenderPlan) -> impl PartialEq + use<'_> {
    let RenderPlan {
        fps,
        width,
        height,
        range: (start, _),
        colors,
        output_colors,
        resize_filter,
        output_lut,
        timeline_grade,
        fields,
        fonts,
        sample_rate: _,
        channels: _,
        frames: _,
        video: _,
        audio: _,
        ducking: _,
        strips: _,
        buses: _,
        bus: _,
        lead: _,
        name: _,
    } = p;
    (
        (fps, width, height, start, fields),
        (colors, output_colors, resize_filter),
        (output_lut, timeline_grade, fonts),
    )
}

#[cfg(test)]
mod tests {
    use crate::model::{Project, Settings, TimelineSpace};
    use crate::render::flatten_video;

    use super::*;

    #[test]
    fn a_range_start_color_or_field_change_changes_every_frame() {
        let mut base = flatten_video(&Project::new(Settings::default()), 0, 48).unwrap();
        base.video = vec![VideoPiece::black(48)];
        let same = |change: &dyn Fn(&mut RenderPlan)| {
            let mut changed = base.clone();
            change(&mut changed);
            Shown::of(&base).same_frames(&Shown::of(&changed))
        };
        assert_eq!(same(&|_| {}), 48);
        assert_eq!(same(&|p| p.range = (10, 58)), 0);
        assert_eq!(same(&|p| p.output_colors = Some(TimelineSpace::P3D65)), 0);
        assert_eq!(same(&|p| p.fields = true), 0);
    }
}
