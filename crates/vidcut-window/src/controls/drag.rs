use vidcut_project::model::StillId;

#[derive(Clone)]
pub(crate) struct DraggedStills(pub(crate) Vec<StillId>);
