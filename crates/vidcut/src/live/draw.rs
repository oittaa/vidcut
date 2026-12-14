mod cells;
mod frame;
mod sound;
mod strips;
mod viewer;

use std::sync::Arc;

use vidcut_plan::render::VideoPiece;
use vidcut_project::model::{Media, Project};

pub use cells::{CellFrame, CellLook, Cells, Counts};
pub(crate) use frame::{render, scope};
pub use sound::{SoundState, SyncSound};
pub use strips::{Picture, Sheets, Spot, Strips, TileKey};
pub use viewer::{Drawn, OfflineFrame, Shots, Viewer, ViewerHandle, Wanted, WipeSource};

pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct Card {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter: wgpu::AdapterInfo,
}

#[derive(Clone)]
pub struct Target {
    pub generation: u64,
    pub view: wgpu::TextureView,
}

pub use vidcut_av::screen::scope::marks as scope_marks;
pub use vidcut_plan::render::auto_colors;

pub fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
    vidcut_av::screen::features(adapter)
}

fn offline_ref_piece(p: &Project, m: &Media, frame: i64) -> (VideoPiece, bool) {
    let total = p.media_frames(m);
    let in_range = frame >= 0 && frame < total;
    let piece = match in_range {
        true => vidcut_plan::render::media_frame(p, m, frame),
        false => VideoPiece::black(1),
    };
    (piece, in_range)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn offline_ref_piece_uses_timeline_fps_bounds_without_double_scaling() {
        use vidcut_project::model::{Project, Settings};
        use vidcut_project::time::Rational;

        let p = Project::new(Settings {
            fps: Rational::new(24, 1).unwrap(),
            ..Settings::default()
        });
        let m: Media = serde_json::from_value(json!({
            "id": "m1",
            "path": "/ref60.mov",
            "name": "ref60.mov",
            "size": 1,
            "mtime_ns": 0,
            "info": {
                "format": "mov",
                "duration": 2.0,
                "start_time": 0.0,
                "video": {
                    "codec": "h264",
                    "width": 1920,
                    "height": 1080,
                    "sar": [1, 1],
                    "pix_fmt": "yuv420p",
                    "fps": "60/1",
                    "vfr": false,
                    "first_pts": 0.0,
                    "duration": 2.0,
                    "rotation": 0
                },
                "audio": []
            }
        }))
        .unwrap();
        let (piece, in_range) = offline_ref_piece(&p, &m, 24);
        assert!(in_range);
        match piece {
            VideoPiece::Source {
                source_frame,
                phase,
                per_frame,
                ..
            } => {
                assert_eq!(source_frame, 24);
                assert_eq!(phase, 0.0);
                assert_eq!(per_frame, Rational::new(5, 2).unwrap());
            }
            other => panic!("expected source piece, got {other:?}"),
        }
        let (past, in_range_past) = offline_ref_piece(&p, &m, 48);
        assert!(!in_range_past);
        assert_eq!(past, VideoPiece::black(1));
    }
}
