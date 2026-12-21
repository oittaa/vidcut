use std::path::{Path, PathBuf};
use std::sync::Arc;

use vidcut_commands::{Page, ProjectCommand, Request};

#[derive(Default)]
pub(super) struct Luts {
    asked: bool,
    folders: Arc<Vec<PathBuf>>,
    read: u64,
}

impl Luts {
    pub(crate) fn frame(
        &mut self,
        snap: &crate::bridge::Snapshot,
        live: &crate::bridge::Bridge,
    ) -> bool {
        if !self.asked || self.folders != snap.lut_folders {
            self.folders = snap.lut_folders.clone();
            self.update(live);
        }
        if self.read != snap.luts_read {
            self.read = snap.luts_read;
            return true;
        }
        false
    }

    pub(crate) fn update(&mut self, live: &crate::bridge::Bridge) {
        self.asked = true;
        live.send(vidcut_commands::Envelope::new(Request::Project(
            ProjectCommand::LutsList {},
        )));
    }

    pub(crate) fn monitor_luts(snap: &crate::bridge::Snapshot, page: Page) -> [Option<PathBuf>; 2] {
        let Some(p) = snap.project() else {
            return [None, None];
        };
        let display = match page {
            Page::Color => p.settings.viewer_lut_file(),
            _ => None,
        };
        [display, p.settings.scopes_lut_file()].map(|p| p.map(Path::to_path_buf))
    }

    pub(crate) fn open_folder(live: &crate::bridge::Bridge) -> Option<String> {
        match crate::bridge::ask().ensure_lut_folder() {
            Ok(folder) => {
                live.reveal_file(folder);
                None
            }
            Err(e) => Some(e.message),
        }
    }
}
