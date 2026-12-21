use vidcut_commands::{GuiPanel, Page};
use vidcut_project::model::ClipId;

use crate::bridge::Picked;
use crate::pages::screens::Browsers;
use crate::panels::library::Bin;
use crate::panels::timeline::edit_index::IndexTab;

pub(crate) const SIDE_WIDTH: f32 = 380.0;
pub(crate) const SIDE_LEAST: f32 = 260.0;
pub(crate) const KEYS_WIDTH: f32 = 560.0;
pub(crate) const MIXER_WIDTH: f32 = 320.0;
pub(crate) const VIEWERS_LEAST: f32 = 220.0;
pub(crate) const LOWER_SHARE: f32 = 0.45;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Pool,
    Library,
    Index,
    Mixer,
    Keys,
}

pub(crate) fn parts(all: &[(bool, Side, Part)]) -> Vec<(Side, Part)> {
    all.iter()
        .filter(|(on, _, _)| *on)
        .map(|&(_, side, part)| (side, part))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditLeft {
    Media,
    Effects,
    Index,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditPage {
    pub(crate) left: Option<EditLeft>,
    pub(crate) inspector: bool,
    pub(crate) source: bool,
    pub(crate) audio_track: bool,
    pub(crate) offline: bool,
    pub(crate) keyframes: bool,
    pub(crate) key_window: bool,
    pub(crate) bin: Bin,
    pub(crate) bins: bool,
    pub(crate) index: IndexTab,
    pub(crate) dual: bool,
    pub(crate) full_timeline: bool,
    pub(crate) second: Browsers,
}

impl Default for EditPage {
    fn default() -> Self {
        Self {
            left: Some(EditLeft::Media),
            inspector: false,
            source: true,
            audio_track: false,
            offline: false,
            keyframes: false,
            key_window: false,
            bin: Bin::Toolbox,
            bins: true,
            index: IndexTab::Edits,
            dual: false,
            full_timeline: false,
            second: Browsers::default(),
        }
    }
}

impl EditPage {
    pub(crate) fn shows(&self, left: EditLeft) -> bool {
        self.left == Some(left)
    }

    pub(crate) fn flip(&mut self, left: EditLeft) {
        if self.dual {
            let on = self.second.slot(left);
            *on = !*on;
            return;
        }
        self.left = match self.left == Some(left) {
            true => None,
            false => Some(left),
        };
    }

    fn place(panel: GuiPanel) -> Option<(EditLeft, Option<Bin>, Option<IndexTab>)> {
        Some(match panel {
            GuiPanel::Media => (EditLeft::Media, None, None),
            GuiPanel::EffectsLibrary => (EditLeft::Effects, None, None),
            GuiPanel::Transitions => (EditLeft::Effects, Some(Bin::VideoTransitions), None),
            GuiPanel::AudioTransitions => (EditLeft::Effects, Some(Bin::AudioTransitions), None),
            GuiPanel::Titles => (EditLeft::Effects, Some(Bin::Titles), None),
            GuiPanel::Generators => (EditLeft::Effects, Some(Bin::Generators), None),
            GuiPanel::Effects => (EditLeft::Effects, Some(Bin::Filters), None),
            GuiPanel::EditIndex => (EditLeft::Index, None, Some(IndexTab::Edits)),
            GuiPanel::TrackIndex => (EditLeft::Index, None, Some(IndexTab::Tracks)),
            GuiPanel::MarkerIndex => (EditLeft::Index, None, Some(IndexTab::Markers)),
            _ => return None,
        })
    }

    pub(crate) fn show(&mut self, panel: GuiPanel) -> bool {
        match panel {
            GuiPanel::Inspector => self.inspector = true,
            GuiPanel::SourceViewer => self.source = true,
            GuiPanel::AudioTrack => {
                self.audio_track = true;
                self.offline = false;
            }
            GuiPanel::Offline => {
                self.offline = true;
                self.audio_track = false;
            }
            GuiPanel::Keyframes => self.keyframes = true,
            _ => {
                let Some((left, bin, index)) = Self::place(panel) else {
                    return false;
                };
                match self.dual {
                    true => *self.second.slot(left) = true,
                    false => self.left = Some(left),
                }
                if let Some(b) = bin {
                    self.bin = b;
                }
                if let Some(t) = index {
                    self.index = t;
                }
            }
        }
        true
    }

    pub(crate) fn close(&mut self, panel: GuiPanel) -> bool {
        match panel {
            GuiPanel::Inspector => self.inspector = false,
            GuiPanel::SourceViewer => self.source = false,
            GuiPanel::AudioTrack => self.audio_track = false,
            GuiPanel::Offline => self.offline = false,
            GuiPanel::Keyframes => {
                self.keyframes = false;
                self.key_window = false;
            }
            _ => {
                let Some(place) = Self::place(panel) else {
                    return false;
                };
                if self.is_open(place) {
                    match self.dual {
                        true => *self.second.slot(place.0) = false,
                        false => self.left = None,
                    }
                }
            }
        }
        true
    }

    fn is_open(&self, (left, bin, index): (EditLeft, Option<Bin>, Option<IndexTab>)) -> bool {
        self.visible(left)
            && bin.is_none_or(|b| b == self.bin)
            && index.is_none_or(|t| t == self.index)
    }

    pub(crate) fn open(&self, panel: GuiPanel) -> Option<bool> {
        match panel {
            GuiPanel::Inspector => Some(self.inspector),
            GuiPanel::SourceViewer => Some(self.source),
            GuiPanel::AudioTrack => Some(self.audio_track),
            GuiPanel::Offline => Some(self.offline),
            GuiPanel::Keyframes => Some(self.keyframes),
            _ => Self::place(panel).map(|place| self.is_open(place)),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct PageClips {
    pub(crate) path: std::path::PathBuf,
    pub(crate) cut: Picked<ClipId>,
    pub(crate) edit: Picked<ClipId>,
}

impl PageClips {
    pub(crate) fn slot(&mut self, page: Page) -> Option<&mut Picked<ClipId>> {
        match page {
            Page::Cut => Some(&mut self.cut),
            Page::Edit => Some(&mut self.edit),
            _ => None,
        }
    }
}
