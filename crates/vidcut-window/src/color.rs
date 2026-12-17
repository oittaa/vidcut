pub(crate) mod color_groups;
pub(crate) mod color_page;
pub(crate) mod effects_page;
pub(crate) mod gallery;
mod grade_curves;
mod grade_keys;
mod grade_windows;
mod magic_mask;
mod node_editor;
pub(crate) mod registers;
mod scopes;
mod tracker_graph;
mod tracker_paths;
pub(crate) mod versions;
pub(crate) mod window_overlay;
mod window_tracker;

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
