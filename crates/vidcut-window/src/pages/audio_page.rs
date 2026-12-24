use vidcut_commands::GuiPanel;

pub(crate) const METERS_HEIGHT: f32 = 220.0;
pub(crate) const METERS_LEAST: f32 = 120.0;
pub(crate) const VIEWER_WIDTH: f32 = 380.0;
pub(crate) const VIEWER_LEAST: f32 = 200.0;
pub(crate) const MIXER_WIDTH: f32 = 360.0;
pub(crate) const SIDE_WIDTH: f32 = 380.0;
pub(crate) const SIDE_LEAST: f32 = 260.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AudioPage {
    pub(crate) mixer: bool,
    pub(crate) meters: bool,
    pub(crate) loudness_history: bool,
    pub(crate) media: bool,
    pub(crate) inspector: bool,
}

impl Default for AudioPage {
    fn default() -> Self {
        Self {
            mixer: true,
            meters: true,
            loudness_history: false,
            media: false,
            inspector: false,
        }
    }
}

impl AudioPage {
    pub(crate) fn open(mut self, panel: GuiPanel) -> Option<bool> {
        self.panel(panel).map(|on| *on)
    }

    pub(crate) fn panel(&mut self, panel: GuiPanel) -> Option<&mut bool> {
        match panel {
            GuiPanel::Mixer => Some(&mut self.mixer),
            GuiPanel::Meters => Some(&mut self.meters),
            GuiPanel::LoudnessHistory => Some(&mut self.loudness_history),
            GuiPanel::Media => Some(&mut self.media),
            GuiPanel::Inspector => Some(&mut self.inspector),
            _ => None,
        }
    }
}
