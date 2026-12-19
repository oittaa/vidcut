use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::RenderPlan;

#[derive(Debug, Clone)]
pub struct Shown(RenderPlan);

impl Shown {
    pub fn of(plan: &RenderPlan, stamp: &dyn Fn(&Path) -> String) -> Self {
        let mut plan = plan.clone();
        let mut stamps: HashMap<PathBuf, PathBuf> = HashMap::new();
        let mut stamp = |path: &mut PathBuf| {
            let stamped = stamps
                .entry(path.clone())
                .or_insert_with_key(|p| stamp(p).into());
            path.clone_from(stamped);
        };
        for piece in &mut plan.video {
            piece.each_file(&mut stamp);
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
            let stamped = |path: &Path| path.to_string_lossy().into_owned();
            if crate::render_cache::shown(p, x.1, n, &stamped)
                != crate::render_cache::shown(q, y.1, n, &stamped)
            {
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
    use crate::render::{VideoPiece, flatten_video};
    use vidcut_project::model::{Project, Settings, TimelineSpace};

    use super::*;

    #[test]
    fn a_range_start_color_or_field_change_changes_every_frame() {
        let p = Project::new(Settings::default());
        let mut base = flatten_video(&p, &p.open_sheet(), 0, 48).unwrap();
        base.video = vec![VideoPiece::black(48)];
        let same = |change: &dyn Fn(&mut RenderPlan)| {
            let mut changed = base.clone();
            change(&mut changed);
            let stamp = |p: &Path| format!("{}|None|None", p.display());
            Shown::of(&base, &stamp).same_frames(&Shown::of(&changed, &stamp))
        };
        assert_eq!(same(&|_| {}), 48);
        assert_eq!(same(&|p| p.range = (10, 58)), 0);
        assert_eq!(same(&|p| p.output_colors = Some(TimelineSpace::P3D65)), 0);
        assert_eq!(same(&|p| p.fields = true), 0);
    }
}
