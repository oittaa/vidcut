pub(crate) mod fillers;
pub(crate) mod speech;
pub(crate) mod subtitles;
pub(crate) mod transcription;
mod voices;

use eframe::egui;
use vidcut_commands::GuiPanel;

#[derive(Default)]
pub(crate) struct TextUi {
    speech: crate::panels::text::speech::SpeechUi,
    transcription: crate::panels::text::transcription::TranscriptionUi,
    voices: crate::panels::text::voices::VoicesUi,
    adding: Option<crate::controls::ask::Ask>,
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

    pub(crate) fn transcription_key_state(&self) -> Option<(bool, bool)> {
        self.transcription.key_state()
    }

    pub(crate) fn push_transcription_keys(&mut self, keys: Vec<transcription::Pressed>) {
        self.transcription.push_keys(keys);
    }

    pub(crate) fn select_sentence(&mut self) {
        if self.transcription.open {
            self.transcription.trigger_select_sentence();
        }
    }

    pub(crate) fn filler_words_tick(&mut self) -> bool {
        self.transcription.filler_words_tick()
    }

    pub(crate) fn filler_words_parts(
        &mut self,
    ) -> (Option<&mut fillers::FillerEditor>, Option<&str>, bool) {
        self.transcription.filler_words_parts()
    }

    pub(crate) fn close_filler_words(&mut self) {
        self.transcription.close_filler_words();
    }

    pub(crate) fn save_filler_words(
        &mut self,
        live: &crate::bridge::Bridge,
        ctx: &egui::Context,
        change: fillers::Change,
    ) {
        self.transcription.save_filler_words(live, ctx, change);
    }

    pub(crate) fn track_dialog_open(&self) -> bool {
        self.track_dialog.is_some()
    }

    pub(crate) fn add_after(&mut self, ask: crate::controls::ask::Ask) {
        self.adding = Some(ask);
    }
}

impl TextUi {
    pub(crate) fn typed_cues(&self) -> impl Iterator<Item = (vidcut_project::model::CueId, &str)> {
        let typing = self.cue_dialog.as_ref();
        (self.cue_landings.iter().map(subtitles::Landing::cue_text))
            .chain(typing.map(|d| (d.cue, d.text.as_str())))
    }

    pub(crate) fn voices_window(
        &mut self,
        live: &crate::bridge::Bridge,
        ctx: &egui::Context,
        has_project: bool,
    ) -> voices::VoicesReply {
        self.voices.window(live, ctx, has_project)
    }

    pub(crate) fn open_speech(&mut self, has_project: bool) -> bool {
        self.speech.open(has_project)
    }

    pub(crate) fn speech_open(&self) -> bool {
        self.speech.is_open()
    }

    pub(crate) fn open_transcribe(
        &mut self,
        has_project: bool,
        media: Vec<vidcut_project::model::MediaId>,
    ) -> bool {
        self.speech.open_transcribe(has_project, media)
    }

    pub(crate) fn time_words(
        &mut self,
        project: Option<&vidcut_project::model::Project>,
        sheet_id: &vidcut_project::model::SheetId,
        track: vidcut_project::model::SubtitleTrackId,
    ) -> speech::SpeechReply {
        self.speech.time_words(project, sheet_id, track)
    }

    pub(crate) fn update_word_timings(
        &mut self,
        project: Option<&vidcut_project::model::Project>,
        sheet_id: &vidcut_project::model::SheetId,
        track: vidcut_project::model::SubtitleTrackId,
        cue: vidcut_project::model::CueId,
    ) -> speech::SpeechReply {
        self.speech
            .update_word_timings(project, sheet_id, track, cue)
    }

    pub(crate) fn speech_window(
        &mut self,
        project: Option<&vidcut_project::model::Project>,
        sheet_id: &vidcut_project::model::SheetId,
        transcribed: &std::collections::HashSet<vidcut_project::model::MediaId>,
        looks: &[vidcut_settings::looks::Look],
        ctx: &egui::Context,
    ) -> speech::SpeechReply {
        self.speech
            .window(project, sheet_id, transcribed, looks, ctx)
    }
}
