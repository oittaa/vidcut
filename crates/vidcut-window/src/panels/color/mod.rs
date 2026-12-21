pub(crate) mod grade_curves;
pub(crate) mod grade_keys;
pub(crate) mod grade_windows;
pub(crate) mod magic_mask;
pub(crate) mod registers;
pub(crate) mod tracker_graph;
pub(crate) mod tracker_paths;
pub(crate) mod versions;
pub(crate) mod window_overlay;
pub(crate) mod window_tracker;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ScopePictures {
    pub(crate) textures: Vec<(vidcut_settings::preferences::Scope, eframe::egui::TextureId)>,
    pub(crate) colors: vidcut_project::model::TimelineSpace,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct NodeShots {
    pub(crate) texture: Option<eframe::egui::TextureId>,
    pub(crate) cells: Vec<(u32, eframe::egui::Rect, eframe::egui::Vec2)>,
}
