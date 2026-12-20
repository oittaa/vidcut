use std::collections::VecDeque;
use std::sync::Arc;

use vidcut_bridge::{Flash, Notice};
use vidcut_commands::steps::Span;
use vidcut_project::model::ClipId;

const NOTICE_CAP: usize = 20;

pub(in crate::live) struct MessagesSnapshot {
    pub(in crate::live) notices: Arc<VecDeque<Notice>>,
    pub(in crate::live) flash: Option<Arc<Flash>>,
}

pub(in crate::live) struct MessagesOwner {
    notices: Arc<VecDeque<Notice>>,
    notice_seq: u64,
    audio_noticed: Option<String>,
    flash: Option<Arc<Flash>>,
    flash_seq: u64,
}

impl MessagesOwner {
    pub(in crate::live) fn new() -> Self {
        Self {
            notices: Arc::new(VecDeque::new()),
            notice_seq: 0,
            audio_noticed: None,
            flash: None,
            flash_seq: 0,
        }
    }

    pub(in crate::live) fn notice(&mut self, text: String, error: bool) {
        if error {
            vidcut_log::error!("{text}");
        }
        self.notice_seq += 1;
        let notices = Arc::make_mut(&mut self.notices);
        notices.push_back(Notice {
            seq: self.notice_seq,
            text,
            error,
        });
        while notices.len() > NOTICE_CAP {
            notices.pop_front();
        }
    }

    pub(in crate::live) fn flash(&mut self, rev: u64, clips: Vec<ClipId>, spans: Vec<Span>) {
        self.flash_seq += 1;
        self.flash = Some(Arc::new(Flash {
            seq: self.flash_seq,
            rev,
            clips,
            spans,
        }));
    }

    pub(in crate::live) fn sync_audio_notice(&mut self, audio: Option<String>) -> bool {
        if audio == self.audio_noticed {
            return false;
        }
        if let Some(n) = &audio {
            self.notice(n.clone(), true);
        }
        self.audio_noticed = audio;
        true
    }

    pub(in crate::live) fn snapshot_part(&self) -> MessagesSnapshot {
        MessagesSnapshot {
            notices: self.notices.clone(),
            flash: self.flash.clone(),
        }
    }
}
