use serde::{Deserialize, Serialize};

use crate::{ClipView, OfflineCompare, ScrollbarMode, ViewerBackground, WaveformStyle};
use vidcut_project::lookup;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DynamicMode {
    #[default]
    Slip,
    Slide,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimelineOptions {
    pub fixed_playhead: bool,
    pub snapping: bool,
    pub trim_to_audio: bool,
    pub linked_selection: bool,
    pub safe_edit: bool,
    pub names: bool,
    pub durations: bool,
    pub status: bool,
    pub speed_keyframes: bool,
    pub clip_view: ClipView,
    pub waveforms: bool,
    pub subtitle_tracks: bool,
    pub stacked_timelines: bool,
    pub fixed_at: f32,
    pub non_rectified: bool,
    pub full_waveforms: bool,
    pub waveform_borders: bool,
    pub waveform_style: WaveformStyle,
    pub waveform_zoom: f32,
    pub ppf: f64,
    pub boring: bool,
    pub boring_secs: f64,
    pub jump_frames: i64,
    pub dynamic_mode: DynamicMode,
    pub minimize_subtitles: bool,
    pub extend_beyond: bool,
    pub exclusive_solo: bool,
    pub multiview: bool,
    pub layers: bool,
    pub layered: bool,
    pub preview_marks: bool,
    pub selection_follows_playhead: bool,
    pub flag_color: String,
    pub hidden_flags: Vec<String>,
    pub scrollbar_mode: ScrollbarMode,
    pub offline_compare: OfflineCompare,
}

impl Default for TimelineOptions {
    fn default() -> Self {
        Self {
            fixed_playhead: true,
            snapping: true,
            trim_to_audio: false,
            linked_selection: true,
            safe_edit: false,
            names: true,
            durations: true,
            status: true,
            speed_keyframes: true,
            clip_view: ClipView::Filmstrip,
            waveforms: true,
            subtitle_tracks: true,
            stacked_timelines: false,
            fixed_at: 0.5,
            non_rectified: true,
            full_waveforms: true,
            waveform_borders: false,
            waveform_style: WaveformStyle::Spectral,
            waveform_zoom: 1.0,
            ppf: 4.0,
            boring: false,
            boring_secs: 30.0,
            jump_frames: 10,
            dynamic_mode: DynamicMode::Slip,
            minimize_subtitles: false,
            extend_beyond: false,
            exclusive_solo: false,
            multiview: true,
            layers: false,
            layered: false,
            preview_marks: true,
            selection_follows_playhead: false,
            flag_color: lookup::MARKER_COLORS[0].to_string(),
            hidden_flags: Vec::new(),
            scrollbar_mode: ScrollbarMode::Standard,
            offline_compare: OfflineCompare::Off,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindowState {
    pub timeline: TimelineOptions,
    pub viewer_background: ViewerBackground,
}
