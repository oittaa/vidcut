use vidcut_commands::{ClipRef, ClipSet, EditCommand, OneOrMany, Request};
use vidcut_project::model::SheetId;
use vidcut_project::model::{ClipId, ClipRetime};

use crate::frame::workspace::Workspace;

impl Workspace {
    pub(crate) fn set_retime(&mut self, sheet_id: &SheetId, clips: &[ClipId], retime: ClipRetime) {
        let clips = clips.iter().copied().map(ClipRef::Id).collect();
        self.send_asking_request(
            sheet_id,
            Request::Edit(EditCommand::ClipSet(ClipSet {
                retime: Some(retime),
                ..ClipSet::new(OneOrMany::Many(clips))
            })),
        );
    }
}
