pub(crate) mod fillers;
pub(crate) mod speech;
pub(crate) mod subtitles;
mod transcription;
mod voices;

use eframe::egui;
use vidcut_commands::GuiPanel;
use vidcut_settings::shortcuts::Bindings;

#[derive(Default)]
pub(crate) struct TextUi {
    speech: crate::panels::text::speech::SpeechUi,
    transcription: crate::panels::text::transcription::TranscriptionUi,
    voices: crate::panels::text::voices::VoicesUi,
    adding: Option<crate::panels::export::Ask>,
    cue_dialog: Option<crate::panels::text::subtitles::CueDialog>,
    cue_landings: Vec<crate::panels::text::subtitles::Landing>,
    cue_listed: Option<vidcut_project::model::CueId>,
    track_dialog: Option<crate::panels::text::subtitles::TrackDialog>,
    files: Option<crate::panels::text::subtitles::Files>,
    subtitles_sent: Option<crate::panels::text::subtitles::SubtitlesKey>,
}

impl TextUi {
    pub(crate) fn opened(&self, panel: GuiPanel) -> Option<bool> {
        Some(match panel {
            GuiPanel::Transcription => self.transcription.open,
            GuiPanel::Voices => self.voices.open,
            _ => return None,
        })
    }

    pub(crate) fn switch_project(&mut self) {
        self.adding = None;
        self.cue_dialog = None;
        self.cue_landings.clear();
        self.cue_listed = None;
        self.track_dialog = None;
        self.files = None;
        self.subtitles_sent = None;
    }

    pub(crate) fn close(&mut self, panel: GuiPanel) -> bool {
        match panel {
            GuiPanel::Transcription => self.transcription.open = false,
            GuiPanel::Voices => self.voices.open = false,
            _ => return false,
        }
        true
    }

    pub(crate) fn open_voices(&mut self, live: &crate::bridge::Bridge, ctx: &egui::Context) {
        self.voices.open_list(live, ctx);
    }

    pub(crate) fn open_transcription(&mut self) {
        self.transcription.open = true;
    }

    pub(crate) fn transcription_button(&mut self, ui: &mut egui::Ui) -> egui::Response {
        ui.toggle_value(&mut self.transcription.open, "Transcription")
    }

    pub(crate) fn take_keys(&mut self, ctx: &egui::Context, bindings: &Bindings) {
        if self.transcription.over {
            self.transcription.take_keys(ctx, bindings);
        }
    }

    pub(crate) fn select_sentence(&mut self) {
        if self.transcription.open {
            self.transcription.trigger_select_sentence();
        }
    }

    pub(crate) fn track_dialog_open(&self) -> bool {
        self.track_dialog.is_some()
    }

    pub(crate) fn add_after(&mut self, ask: crate::panels::export::Ask) {
        self.adding = Some(ask);
    }

    pub(crate) fn flush(&mut self) {
        self.transcription.window.flush();
    }
}

impl TextUi {
    pub(crate) fn typed_cues(&self) -> impl Iterator<Item = (vidcut_project::model::CueId, &str)> {
        let typing = self.cue_dialog.as_ref();
        (self.cue_landings.iter().map(subtitles::Landing::cue_text))
            .chain(typing.map(|d| (d.cue, d.text.as_str())))
    }
}
