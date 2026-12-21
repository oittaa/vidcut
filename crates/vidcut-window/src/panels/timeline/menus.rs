use super::gesture::{Drag, Gesture};
use eframe::egui::Pos2;
use vidcut_project::model::{MediaId, Project, TimelineId};

use super::ActiveDrag;
use vidcut_project::lookup;

impl crate::panels::timeline::TimelineView {
    pub(crate) fn start_bin_drag(&mut self, path: &str, press: Pos2) {
        if path.is_empty() {
            return;
        }
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Bin {
                    path: path.to_string(),
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_media_drag(
        &mut self,
        (media, range): (MediaId, (i64, i64)),
        rest: Vec<(MediaId, (i64, i64))>,
        grab: usize,
        press: Pos2,
    ) {
        self.start_media_stream_drag((media, range), rest, grab, None, press);
    }

    pub(crate) fn start_media_stream_drag(
        &mut self,
        (media, range): (MediaId, (i64, i64)),
        rest: Vec<(MediaId, (i64, i64))>,
        grab: usize,
        audio_stream: Option<u32>,
        press: Pos2,
    ) {
        if range.1 <= range.0 {
            return;
        }
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Media {
                    media,
                    range,
                    video_only: audio_stream.is_none() && self.video_only,
                    audio_only: audio_stream.is_some() || self.audio_only,
                    audio_stream,
                    rest,
                    grab,
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_compound_drag(
        &mut self,
        (compound, nested): (TimelineId, bool),
        name: &str,
        len: i64,
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Compound {
                    compound,
                    name: name.to_string(),
                    len,
                    nested,
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_title_drag(
        &mut self,
        p: &Project,
        template: crate::controls::title::Template,
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Title {
                    template: Box::new(template),
                    len: lookup::titles::default_length(p),
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_generator_drag(
        &mut self,
        (kind, settings, label): (
            vidcut_project::model::GeneratorKind,
            vidcut_commands::GeneratorSettings,
            String,
        ),
        len: i64,
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(
                Gesture::Generator {
                    kind,
                    settings,
                    label,
                    len,
                },
                press,
            ),
            false,
        ));
    }

    pub(crate) fn start_adjustment_drag(&mut self, len: i64, press: Pos2) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::Adjustment { len }, press),
            false,
        ));
    }

    pub(crate) fn start_transition_drag(
        &mut self,
        (kind, label): (vidcut_project::model::PictureTransition, &'static str),
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::Transition { kind, label }, press),
            false,
        ));
    }

    pub(crate) fn start_audio_transition_drag(
        &mut self,
        (kind, label): (vidcut_project::model::AudioTransition, &'static str),
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::AudioTransition { kind, label }, press),
            false,
        ));
    }

    pub(crate) fn start_effect_drag(
        &mut self,
        (kind, label): (vidcut_project::model::EffectType, &'static str),
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::Effect { kind, label }, press),
            false,
        ));
    }

    pub(crate) fn start_audio_plugin_drag(
        &mut self,
        format: vidcut_project::model::PluginFormat,
        id: String,
        label: String,
        press: Pos2,
    ) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::AudioPlugin { format, id, label }, press),
            false,
        ));
    }

    pub(crate) fn start_look_drag(&mut self, name: String, press: Pos2) {
        self.snap_flipped = false;
        self.drag = Some(ActiveDrag::new(
            Drag::new(Gesture::Look { name }, press),
            false,
        ));
    }
}
