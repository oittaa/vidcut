use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Play,
    Mark,
    Edit,
    Clips,
    Trim,
    Nodes,
    Color,
    Keyframes,
    App,
}

impl Group {
    pub const ALL: [Group; 9] = [
        Group::Play,
        Group::Mark,
        Group::Edit,
        Group::Clips,
        Group::Trim,
        Group::Nodes,
        Group::Color,
        Group::Keyframes,
        Group::App,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Group::Play => "Play and move",
            Group::Mark => "Mark",
            Group::Edit => "Put clips in",
            Group::Clips => "Change clips",
            Group::Trim => "Select and trim",
            Group::Nodes => "Effects page",
            Group::Color => "Color page",
            Group::Keyframes => "Keyframes",
            Group::App => "Project and app",
        }
    }

    pub fn level(self) -> Option<Panel> {
        match self {
            Group::Nodes => Some(Panel::Effects),
            Group::Color => Some(Panel::Color),
            Group::Keyframes => Some(Panel::Keyframes),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Panel {
    App,
    Transcription,
    Effects,
    Color,
    Keyframes,
}

impl Panel {
    pub const ALL: [Panel; 5] = [
        Panel::App,
        Panel::Transcription,
        Panel::Effects,
        Panel::Color,
        Panel::Keyframes,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Panel::App => "app",
            Panel::Transcription => "transcription",
            Panel::Effects => "effects",
            Panel::Color => "color",
            Panel::Keyframes => "keyframes",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Panel::App => "Application",
            Panel::Transcription => "Transcription",
            Panel::Effects => "Effects Page",
            Panel::Color => "Color Page",
            Panel::Keyframes => "Keyframes",
        }
    }
}

macro_rules! actions {
    ($($variant:ident $name:literal,)*) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
        )]
        pub enum Action {
            $(#[serde(rename = $name)] $variant,)*
        }

        impl Action {
            pub const ALL: &'static [Action] = &[$(Action::$variant,)*];

            pub fn name(self) -> &'static str {
                match self {
                    $(Action::$variant => $name,)*
                }
            }
        }
    };
}

actions! {
    PlayOrStop "play_or_stop",
    PlayBackward "play_backward",
    Stop "stop",
    PlayForward "play_forward",
    FrameBack "frame_back",
    FrameForward "frame_forward",
    SecondBack "second_back",
    SecondForward "second_forward",
    PreviousCut "previous_cut",
    NextCut "next_cut",
    PreviousGap "previous_gap",
    NextGap "next_gap",
    PreviousMarker "previous_marker",
    NextMarker "next_marker",
    TimelineStart "timeline_start",
    TimelineEnd "timeline_end",
    GoToTimecode "go_to_timecode",
    JumpForward "jump_forward",
    JumpBack "jump_back",
    TimelineOrSource "timeline_or_source",
    SourceTimeline "source_timeline",
    SwapTimelineSource "swap_timeline_source",
    AudioScrubbing "audio_scrubbing",
    Loop "loop",
    Skim "skim",
    FullScreen "full_screen",
    EnhancedViewer "enhanced_viewer",
    LeaveFullScreen "leave_full_screen",
    MarkIn "mark_in",
    MarkOut "mark_out",
    MarkClip "mark_clip",
    GoToIn "go_to_in",
    GoToOut "go_to_out",
    ClearMarks "clear_marks",
    MarkVideoIn "mark_video_in",
    MarkVideoOut "mark_video_out",
    MarkAudioIn "mark_audio_in",
    MarkAudioOut "mark_audio_out",
    ClearVideoMarks "clear_video_marks",
    ClearAudioMarks "clear_audio_marks",
    AddMarker "add_marker",
    DeleteMarker "delete_marker",
    CreateSubclip "create_subclip",
    MatchFrame "match_frame",
    AddFlag "add_flag",
    FlagBlue "flag_blue",
    FlagCyan "flag_cyan",
    FlagGreen "flag_green",
    FlagYellow "flag_yellow",
    FlagRed "flag_red",
    FlagPink "flag_pink",
    FlagPurple "flag_purple",
    FlagFuchsia "flag_fuchsia",
    FlagRose "flag_rose",
    FlagLavender "flag_lavender",
    FlagSky "flag_sky",
    FlagMint "flag_mint",
    FlagLemon "flag_lemon",
    FlagSand "flag_sand",
    FlagCocoa "flag_cocoa",
    FlagCream "flag_cream",
    SmartInsert "smart_insert",
    Overwrite "overwrite",
    RippleOverwrite "ripple_overwrite",
    FitToFill "fit_to_fill",
    ReplaceClip "replace_clip",
    CloseUp "close_up",
    PlaceOnTop "place_on_top",
    Append "append",
    Split "split",
    Dissolve "dissolve",
    Delete "delete",
    DeleteSelected "delete_selected",
    Lift "lift",
    Copy "copy",
    Cut "cut",
    RippleCut "ripple_cut",
    Paste "paste",
    PasteInsert "paste_insert",
    PasteAttributes "paste_attributes",
    SaveToRegister "save_to_register",
    PasteFromRegister "paste_from_register",
    PinInspector "pin_inspector",
    PictureOff "picture_off",
    CutToAngle1 "cut_to_angle_1",
    CutToAngle2 "cut_to_angle_2",
    CutToAngle3 "cut_to_angle_3",
    CutToAngle4 "cut_to_angle_4",
    CutToAngle5 "cut_to_angle_5",
    CutToAngle6 "cut_to_angle_6",
    CutToAngle7 "cut_to_angle_7",
    CutToAngle8 "cut_to_angle_8",
    CutToAngle9 "cut_to_angle_9",
    SwitchToAngle1 "switch_to_angle_1",
    SwitchToAngle2 "switch_to_angle_2",
    SwitchToAngle3 "switch_to_angle_3",
    SwitchToAngle4 "switch_to_angle_4",
    SwitchToAngle5 "switch_to_angle_5",
    SwitchToAngle6 "switch_to_angle_6",
    SwitchToAngle7 "switch_to_angle_7",
    SwitchToAngle8 "switch_to_angle_8",
    SwitchToAngle9 "switch_to_angle_9",
    PreviousAngle "previous_angle",
    NextAngle "next_angle",
    AngleVideoAndAudio "angle_video_and_audio",
    AngleVideoOnly "angle_video_only",
    AngleAudioOnly "angle_audio_only",
    PreviousAnglePage "previous_angle_page",
    NextAnglePage "next_angle_page",
    Transform "transform",
    Crop "crop",
    DynamicZoom "dynamic_zoom",
    ViewerOverlay "viewer_overlay",
    Automation "automation",
    BusAssign "bus_assign",
    VoiceIsolation "voice_isolation",
    Ducking "ducking",
    ChangeDuration "change_duration",
    ChangeSpeed "change_speed",
    EditSubtitle "edit_subtitle",
    NextKeyframe "next_keyframe",
    PreviousKeyframe "previous_keyframe",
    AddKeyframe "add_keyframe",
    DeleteKeyframe "delete_keyframe",
    CopyKeyframes "copy_keyframes",
    CutKeyframes "cut_keyframes",
    PasteKeyframes "paste_keyframes",
    DeleteKeyframes "delete_keyframes",
    SelectAll "select_all",
    SelectNothing "select_nothing",
    SelectAtPlayhead "select_at_playhead",
    SelectClipAtPlayhead "select_clip_at_playhead",
    SelectPrevious "select_previous",
    SelectNext "select_next",
    SelectAbove "select_above",
    SelectBelow "select_below",
    NearestCut "nearest_cut",
    CutSide "cut_side",
    TrimLeft "trim_left",
    TrimRight "trim_right",
    TrimMultiLeft "trim_multi_left",
    TrimMultiRight "trim_multi_right",
    SelectSentence "select_sentence",
    DynamicTrim "dynamic_trim",
    SelectionTool "selection_tool",
    TrimTool "trim_tool",
    BladeTool "blade_tool",
    ExtendEdit "extend_edit",
    TrimStart "trim_start",
    TrimEnd "trim_end",
    RippleStart "ripple_start",
    RippleEnd "ripple_end",
    FadeInToPlayhead "fade_in_to_playhead",
    FadeOutToPlayhead "fade_out_to_playhead",
    LouderBy1 "increase_audio_level_1db",
    QuieterBy1 "decrease_audio_level_1db",
    LouderBy3 "increase_audio_level_3db",
    QuieterBy3 "decrease_audio_level_3db",
    Snapping "snapping",
    LinkedSelection "linked_selection",
    LinkClips "link_clips",
    AutoSelectVideo1 "auto_select_video_1",
    AutoSelectVideo2 "auto_select_video_2",
    AutoSelectVideo3 "auto_select_video_3",
    AutoSelectVideo4 "auto_select_video_4",
    AutoSelectVideo5 "auto_select_video_5",
    AutoSelectVideo6 "auto_select_video_6",
    AutoSelectVideo7 "auto_select_video_7",
    AutoSelectVideo8 "auto_select_video_8",
    AutoSelectAllVideo "auto_select_all_video",
    AutoSelectAudio1 "auto_select_audio_1",
    AutoSelectAudio2 "auto_select_audio_2",
    AutoSelectAudio3 "auto_select_audio_3",
    AutoSelectAudio4 "auto_select_audio_4",
    AutoSelectAudio5 "auto_select_audio_5",
    AutoSelectAudio6 "auto_select_audio_6",
    AutoSelectAudio7 "auto_select_audio_7",
    AutoSelectAudio8 "auto_select_audio_8",
    AutoSelectAllAudio "auto_select_all_audio",
    LockVideo1 "lock_video_1",
    LockVideo2 "lock_video_2",
    LockVideo3 "lock_video_3",
    LockVideo4 "lock_video_4",
    LockVideo5 "lock_video_5",
    LockVideo6 "lock_video_6",
    LockVideo7 "lock_video_7",
    LockVideo8 "lock_video_8",
    LockAllVideo "lock_all_video",
    LockAudio1 "lock_audio_1",
    LockAudio2 "lock_audio_2",
    LockAudio3 "lock_audio_3",
    LockAudio4 "lock_audio_4",
    LockAudio5 "lock_audio_5",
    LockAudio6 "lock_audio_6",
    LockAudio7 "lock_audio_7",
    LockAudio8 "lock_audio_8",
    LockAllAudio "lock_all_audio",
    PassThrough "pass_through",
    LockNode "lock_node",
    RenameNode "rename_node",
    ViewLeft "view_left",
    ViewRight "view_right",
    SelectTool "select_tool",
    ClearViewers "clear_viewers",
    PreviousNodeKeyframe "previous_node_keyframe",
    NextNodeKeyframe "next_node_keyframe",
    NodeOriginalSize "node_original_size",
    AddSerialNode "add_serial_node",
    AddNodeBefore "add_node_before",
    AddParallelNode "add_parallel_node",
    AddLayerNode "add_layer_node",
    AppendNode "append_node",
    AddOutsideNode "add_outside_node",
    AddSplitterCombiner "add_splitter_combiner",
    AddCircleNode "add_circle_node",
    AddLinearNode "add_linear_node",
    AddPolygonNode "add_polygon_node",
    AddCurveNode "add_curve_node",
    ExtractNode "extract_node",
    DeleteNode "delete_node",
    SwitchSelectedNodes "switch_selected_nodes",
    SwitchAllNodes "switch_all_nodes",
    PreviousNode "previous_node",
    NextNode "next_node",
    ResetNodeGrade "reset_node_grade",
    ResetGradesKeepNodes "reset_grades_keep_nodes",
    ResetAllGrades "reset_all_grades",
    AddStaticKeyframe "add_static_keyframe",
    AutoColor "auto_color",
    GrabStill "grab_still",
    ApplyGradeOneClipPrior "apply_grade_one_clip_prior",
    ApplyGradeTwoClipsPrior "apply_grade_two_clips_prior",
    GradeVersionPrevious "grade_version_previous",
    GradeVersionNext "grade_version_next",
    GradeVersionAdd "grade_version_add",
    GradeVersionDefault "grade_version_default",
    SaveMemoryA "save_memory_a",
    SaveMemoryB "save_memory_b",
    SaveMemoryC "save_memory_c",
    SaveMemoryD "save_memory_d",
    SaveMemoryE "save_memory_e",
    SaveMemoryF "save_memory_f",
    SaveMemoryG "save_memory_g",
    SaveMemoryH "save_memory_h",
    LoadMemoryA "load_memory_a",
    LoadMemoryB "load_memory_b",
    LoadMemoryC "load_memory_c",
    LoadMemoryD "load_memory_d",
    LoadMemoryE "load_memory_e",
    LoadMemoryF "load_memory_f",
    LoadMemoryG "load_memory_g",
    LoadMemoryH "load_memory_h",
    PreviewMemory "preview_memory",
    ImageWipe "image_wipe",
    InvertWipe "invert_wipe",
    SplitScreen "split_screen",
    PreviousStill "previous_still",
    NextStill "next_still",
    TrackForward "track_forward",
    TrackReverse "track_reverse",
    TrackStop "track_stop",
    TrackOneForward "track_one_forward",
    TrackOneReverse "track_one_reverse",
    SourceStart "source_start",
    SourceEnd "source_end",
    ClipIn "clip_in",
    ClipOut "clip_out",
    InsertAndModify "insert_and_modify",
    ModifyOnly "modify_only",
    Undo "undo",
    Redo "redo",
    Import "import",
    EffectsSearch "effects_search",
    NewBin "new_bin",
    NewTimeline "new_timeline",
    Preferences "preferences",
    CommandPalette "command_palette",
    Help "help",
}

impl Action {
    pub const FLAGS: [Action; 16] = [
        Action::FlagBlue,
        Action::FlagCyan,
        Action::FlagGreen,
        Action::FlagYellow,
        Action::FlagRed,
        Action::FlagPink,
        Action::FlagPurple,
        Action::FlagFuchsia,
        Action::FlagRose,
        Action::FlagLavender,
        Action::FlagSky,
        Action::FlagMint,
        Action::FlagLemon,
        Action::FlagSand,
        Action::FlagCocoa,
        Action::FlagCream,
    ];

    pub const AUTO_SELECT_VIDEO: [Action; 8] = [
        Action::AutoSelectVideo1,
        Action::AutoSelectVideo2,
        Action::AutoSelectVideo3,
        Action::AutoSelectVideo4,
        Action::AutoSelectVideo5,
        Action::AutoSelectVideo6,
        Action::AutoSelectVideo7,
        Action::AutoSelectVideo8,
    ];

    pub const AUTO_SELECT_AUDIO: [Action; 8] = [
        Action::AutoSelectAudio1,
        Action::AutoSelectAudio2,
        Action::AutoSelectAudio3,
        Action::AutoSelectAudio4,
        Action::AutoSelectAudio5,
        Action::AutoSelectAudio6,
        Action::AutoSelectAudio7,
        Action::AutoSelectAudio8,
    ];

    pub const LOCK_VIDEO: [Action; 8] = [
        Action::LockVideo1,
        Action::LockVideo2,
        Action::LockVideo3,
        Action::LockVideo4,
        Action::LockVideo5,
        Action::LockVideo6,
        Action::LockVideo7,
        Action::LockVideo8,
    ];

    pub const LOCK_AUDIO: [Action; 8] = [
        Action::LockAudio1,
        Action::LockAudio2,
        Action::LockAudio3,
        Action::LockAudio4,
        Action::LockAudio5,
        Action::LockAudio6,
        Action::LockAudio7,
        Action::LockAudio8,
    ];

    pub fn panel(self) -> Panel {
        match self {
            Action::SelectSentence => Panel::Transcription,
            Action::PassThrough
            | Action::LockNode
            | Action::RenameNode
            | Action::ViewLeft
            | Action::ViewRight
            | Action::SelectTool
            | Action::ClearViewers
            | Action::PreviousNodeKeyframe
            | Action::NextNodeKeyframe
            | Action::NodeOriginalSize
            | Action::SourceStart
            | Action::SourceEnd
            | Action::ClipIn
            | Action::ClipOut
            | Action::InsertAndModify
            | Action::ModifyOnly => Panel::Effects,
            Action::AddSerialNode
            | Action::AddNodeBefore
            | Action::AddParallelNode
            | Action::AddLayerNode
            | Action::AppendNode
            | Action::AddOutsideNode
            | Action::AddSplitterCombiner
            | Action::AddCircleNode
            | Action::AddLinearNode
            | Action::AddPolygonNode
            | Action::AddCurveNode
            | Action::ExtractNode
            | Action::DeleteNode
            | Action::SwitchSelectedNodes
            | Action::SwitchAllNodes
            | Action::PreviousNode
            | Action::NextNode
            | Action::ResetNodeGrade
            | Action::ResetGradesKeepNodes
            | Action::ResetAllGrades
            | Action::AddStaticKeyframe
            | Action::AutoColor
            | Action::GrabStill
            | Action::ApplyGradeOneClipPrior
            | Action::ApplyGradeTwoClipsPrior
            | Action::GradeVersionPrevious
            | Action::GradeVersionNext
            | Action::GradeVersionAdd
            | Action::GradeVersionDefault
            | Action::SaveMemoryA
            | Action::SaveMemoryB
            | Action::SaveMemoryC
            | Action::SaveMemoryD
            | Action::SaveMemoryE
            | Action::SaveMemoryF
            | Action::SaveMemoryG
            | Action::SaveMemoryH
            | Action::LoadMemoryA
            | Action::LoadMemoryB
            | Action::LoadMemoryC
            | Action::LoadMemoryD
            | Action::LoadMemoryE
            | Action::LoadMemoryF
            | Action::LoadMemoryG
            | Action::LoadMemoryH
            | Action::PreviewMemory
            | Action::ImageWipe
            | Action::InvertWipe
            | Action::SplitScreen
            | Action::PreviousStill
            | Action::NextStill
            | Action::TrackForward
            | Action::TrackReverse
            | Action::TrackStop
            | Action::TrackOneForward
            | Action::TrackOneReverse => Panel::Color,
            Action::CopyKeyframes
            | Action::CutKeyframes
            | Action::PasteKeyframes
            | Action::DeleteKeyframes => Panel::Keyframes,
            _ => Panel::App,
        }
    }

    pub fn title(self) -> &'static str {
        SHORTCUTS
            .iter()
            .find(|s| matches!(s.keys, Keys::Own(a, _) if a == self))
            .map_or(self.name(), |s| s.title)
    }

    pub fn named(name: &str) -> Option<Action> {
        Action::ALL.iter().copied().find(|a| a.name() == name)
    }

    pub fn default_keys(self) -> Vec<Combo> {
        SHORTCUTS
            .iter()
            .find_map(|s| match s.keys {
                Keys::Own(a, keys) if a == self => Some(keys),
                _ => None,
            })
            .unwrap_or_default()
            .iter()
            .map(|k| k.parse().expect("the table holds valid keys"))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keys {
    Own(Action, &'static [&'static str]),
    Same(Action),
    Hold(Action, Action),
    Pointer(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub group: Group,
    pub keys: Keys,
    pub title: &'static str,
    pub explanation: Option<&'static str>,
}

#[cfg(target_os = "macos")]
pub fn key_name(key: &str) -> &str {
    match key {
        "Ctrl" => "Cmd",
        "Alt" => "Option",
        _ => key,
    }
}

#[cfg(not(target_os = "macos"))]
pub fn key_name(key: &str) -> &str {
    key
}

const SIGNS: [(&str, &str); 18] = [
    (",", "Comma"),
    (".", "Period"),
    ("=", "Equals"),
    ("+", "Plus"),
    ("-", "Minus"),
    ("/", "Slash"),
    ("\\", "Backslash"),
    ("[", "OpenBracket"),
    ("]", "CloseBracket"),
    (";", "Semicolon"),
    ("'", "Quote"),
    ("`", "Backtick"),
    (":", "Colon"),
    ("?", "Questionmark"),
    ("!", "Exclamationmark"),
    ("|", "Pipe"),
    ("{", "OpenCurlyBracket"),
    ("}", "CloseCurlyBracket"),
];

const NAMED_KEYS: &[&str] = &[
    "Space",
    "Enter",
    "Tab",
    "Backspace",
    "Delete",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Left",
    "Right",
    "Up",
    "Down",
    "Escape",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    "F13",
    "F14",
    "F15",
    "F16",
    "F17",
    "F18",
    "F19",
    "F20",
    "F21",
    "F22",
    "F23",
    "F24",
    "F25",
    "F26",
    "F27",
    "F28",
    "F29",
    "F30",
    "F31",
    "F32",
    "F33",
    "F34",
    "F35",
    "BrowserBack",
    "BrowserForward",
    "BrowserRefresh",
    "BrowserSearch",
    "BrowserHome",
    "BrowserFavorites",
    "BrowserStop",
    "MediaPlayPause",
    "MediaTrackNext",
    "MediaTrackPrevious",
    "MediaStop",
    "AudioVolumeMute",
    "AudioVolumeDown",
    "AudioVolumeUp",
    "IntlBackslash",
    "PrintScreen",
    "Pause",
    "Menu",
    "Help",
    "Clear",
    "CapsLock",
    "NumLock",
    "ScrollLock",
    "LaunchMail",
    "LaunchApp1",
    "LaunchApp2",
    "Fn",
    "Eject",
    "Power",
    "Sleep",
];

pub fn key_named(name: &str) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("Esc") {
        return Some("Escape");
    }
    SIGNS
        .iter()
        .find(|(sign, long)| *sign == name || long.eq_ignore_ascii_case(name))
        .map(|(sign, _)| *sign)
        .or_else(|| {
            NAMED_KEYS
                .iter()
                .find(|k| k.eq_ignore_ascii_case(name))
                .copied()
        })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Held {
    pub ctrl: bool,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Combo {
    pub held: Held,
    pub key: &'static str,
}

impl Combo {
    pub fn parts(&self) -> Vec<&'static str> {
        let h = self.held;
        [
            (h.ctrl, "Ctrl"),
            (h.control, "Control"),
            (h.alt, "Alt"),
            (h.shift, "Shift"),
            (true, self.key),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, name)| name)
        .collect()
    }

    pub fn shown(&self) -> String {
        self.parts()
            .into_iter()
            .map(key_name)
            .collect::<Vec<_>>()
            .join("+")
    }
}

impl fmt::Display for Combo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.parts().join("+"))
    }
}

impl FromStr for Combo {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let mut held = Held::default();
        let mut rest = text.trim();
        while let Some((name, after)) = rest.split_once('+')
            && !after.is_empty()
        {
            match name.to_ascii_lowercase().as_str() {
                "ctrl" | "cmd" | "command" => held.ctrl = true,
                "control" if cfg!(target_os = "macos") => held.control = true,
                "control" => held.ctrl = true,
                "meta" if cfg!(target_os = "macos") => held.control = true,
                "alt" | "option" => held.alt = true,
                "shift" => held.shift = true,
                _ => {
                    return Err(Error::usage(format!(
                        "{text:?}: {name:?} is not Ctrl, Alt or Shift"
                    )));
                }
            }
            rest = after;
        }
        let key = key_named(rest)
            .ok_or_else(|| Error::usage(format!("{text:?}: there is no key named {rest:?}")))?;
        Ok(Self { held, key })
    }
}

impl Serialize for Combo {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Combo {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

pub type Custom = BTreeMap<Action, Vec<Combo>>;

#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub panel: Panel,
    pub combo: Combo,
    pub actions: Vec<Action>,
}

type Resolved = (
    BTreeMap<Action, Vec<Combo>>,
    BTreeMap<(Panel, Combo), Action>,
);

fn resolve(custom: &Custom) -> Result<Resolved> {
    let mut keys = BTreeMap::new();
    let mut listed: BTreeMap<(Panel, Combo), Vec<Action>> = BTreeMap::new();
    for (&action, combos) in custom {
        for &combo in combos {
            let place = listed.entry((action.panel(), combo)).or_default();
            if !place.contains(&action) {
                place.push(action);
            }
        }
        keys.insert(action, combos.clone());
    }
    let mut owners: BTreeMap<(Panel, Combo), Action> = listed
        .iter()
        .filter_map(|(&place, actions)| match actions.as_slice() {
            [one] => Some((place, *one)),
            _ => None,
        })
        .collect();
    for &action in Action::ALL {
        if custom.contains_key(&action) {
            continue;
        }
        let mut free = Vec::new();
        for combo in action.default_keys() {
            let place = (action.panel(), combo);
            if listed.contains_key(&place) {
                continue;
            }
            if let Some(other) = owners.insert(place, action) {
                return Err(Error::internal(format!(
                    "the default keys give {combo} to both {} and {}",
                    other.name(),
                    action.name(),
                )));
            }
            free.push(combo);
        }
        keys.insert(action, free);
    }
    Ok((keys, owners))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bindings {
    keys: BTreeMap<Action, Vec<Combo>>,
    owners: BTreeMap<(Panel, Combo), Action>,
    custom: Custom,
    set_name: Option<String>,
    set_keys: BTreeMap<Action, Vec<Combo>>,
    set_custom: Custom,
}

impl Default for Bindings {
    fn default() -> Self {
        Self::of(&Custom::new()).expect("the table gives each key to one action")
    }
}

impl Bindings {
    pub fn of(custom: &Custom) -> Result<Self> {
        Self::in_set(None, &Custom::new(), custom)
    }

    pub fn in_set(set_name: Option<String>, set: &Custom, custom: &Custom) -> Result<Self> {
        let (keys, owners) = resolve(custom)?;
        let (set_keys, _) = resolve(set)?;
        Ok(Self {
            keys,
            owners,
            custom: custom.clone(),
            set_name,
            set_keys,
            set_custom: set.clone(),
        })
    }

    pub fn with(&self, custom: &Custom) -> Result<Self> {
        Self::in_set(self.set_name.clone(), &self.set_custom, custom)
    }

    pub fn keys(&self, action: Action) -> &[Combo] {
        self.keys.get(&action).map_or(&[], Vec::as_slice)
    }

    pub fn set_keys(&self, action: Action) -> &[Combo] {
        self.set_keys.get(&action).map_or(&[], Vec::as_slice)
    }

    pub fn set_name(&self) -> Option<&str> {
        self.set_name.as_deref()
    }

    pub fn owner(&self, panel: Panel, combo: Combo) -> Option<Action> {
        self.owners.get(&(panel, combo)).copied()
    }

    pub fn owners(&self, panel: Panel, combo: Combo) -> Vec<Action> {
        Action::ALL
            .iter()
            .copied()
            .filter(|&a| a.panel() == panel && self.keys(a).contains(&combo))
            .collect()
    }

    pub fn conflicting(&self, action: Action) -> Vec<Combo> {
        self.keys(action)
            .iter()
            .copied()
            .filter(|&c| self.owners(action.panel(), c).len() > 1)
            .collect()
    }

    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut found: BTreeMap<(Panel, Combo), Vec<Action>> = BTreeMap::new();
        for (&action, combos) in &self.keys {
            for &combo in combos {
                found
                    .entry((action.panel(), combo))
                    .or_default()
                    .push(action);
            }
        }
        found
            .into_iter()
            .filter(|(_, actions)| actions.len() > 1)
            .map(|((panel, combo), actions)| Conflict {
                panel,
                combo,
                actions,
            })
            .collect()
    }

    pub fn is_custom(&self, action: Action) -> bool {
        self.keys(action) != self.set_keys(action)
    }

    pub fn any_custom(&self) -> bool {
        Action::ALL.iter().any(|&a| self.is_custom(a))
    }

    pub fn changes(&self) -> Custom {
        Action::ALL
            .iter()
            .filter(|&&a| self.keys(a) != a.default_keys() || !self.conflicting(a).is_empty())
            .map(|&a| (a, self.keys(a).to_vec()))
            .collect()
    }

    pub fn first(&self, action: Action) -> Option<String> {
        self.keys(action).first().map(Combo::shown)
    }

    pub fn first_or_none(&self, action: Action) -> String {
        self.first(action).unwrap_or_else(|| "no key".into())
    }

    pub fn named(&self, label: &str, action: Action) -> String {
        match self.first(action) {
            Some(key) => format!("{label}  ({key})"),
            None => label.to_string(),
        }
    }

    pub fn combos(&self, s: &Shortcut) -> Vec<Combo> {
        match s.keys {
            Keys::Own(action, _) | Keys::Same(action) => self.keys(action).to_vec(),
            Keys::Hold(..) | Keys::Pointer(_) => Vec::new(),
        }
    }

    pub fn row(&self, s: &Shortcut) -> Vec<Vec<&'static str>> {
        match s.keys {
            Keys::Own(action, _) | Keys::Same(action) => {
                self.keys(action).iter().map(Combo::parts).collect()
            }
            Keys::Hold(first, then) => match (self.keys(first).first(), self.keys(then).first()) {
                (Some(a), Some(b)) => vec![[a.parts(), b.parts()].concat()],
                _ => Vec::new(),
            },
            Keys::Pointer(parts) => vec![parts.to_vec()],
        }
    }

    pub fn explain(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('{') {
            out.push_str(before);
            let Some((name, tail)) = after.split_once('}') else {
                rest = after;
                break;
            };
            match Action::named(name) {
                Some(action) => out.push_str(&self.first_or_none(action)),
                None => out.push_str(name),
            }
            rest = tail;
        }
        out.push_str(rest);
        out
    }

    fn refuse_taken(&self, action: Action, combos: &[Combo]) -> Result<()> {
        for &combo in combos {
            if self.keys(action).contains(&combo) {
                continue;
            }
            let others = self.owners(action.panel(), combo);
            if let Some(&other) = others.iter().find(|&&o| o != action) {
                return Err(Error::usage(format!(
                    "{} belongs to {} ({}): give it another key first",
                    combo.shown(),
                    other.title(),
                    other.name(),
                )));
            }
        }
        Ok(())
    }

    pub fn set(&self, action: Action, combos: &[Combo]) -> Result<Custom> {
        self.refuse_taken(action, combos)?;
        let mut unique = Vec::new();
        for &combo in combos {
            if !unique.contains(&combo) {
                unique.push(combo);
            }
        }
        let mut custom = self.custom.clone();
        let shared = unique
            .iter()
            .any(|&c| self.owners(action.panel(), c).iter().any(|&o| o != action));
        if unique == action.default_keys() && !shared {
            custom.remove(&action);
        } else {
            custom.insert(action, unique);
        }
        Ok(custom)
    }

    pub fn reset(&self, action: Option<Action>) -> Result<Custom> {
        let Some(action) = action else {
            return Ok(self.set_custom.clone());
        };
        self.set(action, self.set_keys(action))
    }
}

const fn own(
    group: Group,
    action: Action,
    keys: &'static [&'static str],
    title: &'static str,
    explanation: Option<&'static str>,
) -> Shortcut {
    Shortcut {
        group,
        keys: Keys::Own(action, keys),
        title,
        explanation,
    }
}

const fn same(
    group: Group,
    action: Action,
    title: &'static str,
    explanation: Option<&'static str>,
) -> Shortcut {
    Shortcut {
        group,
        keys: Keys::Same(action),
        title,
        explanation,
    }
}

const fn hold(
    group: Group,
    first: Action,
    then: Action,
    title: &'static str,
    explanation: Option<&'static str>,
) -> Shortcut {
    Shortcut {
        group,
        keys: Keys::Hold(first, then),
        title,
        explanation,
    }
}

const fn pointer(
    group: Group,
    parts: &'static [&'static str],
    title: &'static str,
    explanation: Option<&'static str>,
) -> Shortcut {
    Shortcut {
        group,
        keys: Keys::Pointer(parts),
        title,
        explanation,
    }
}

use Group::{App, Clips, Color, Edit, Keyframes, Mark, Nodes, Play, Trim};

pub const SHORTCUTS: &[Shortcut] = &[
    own(
        Play,
        Action::PlayOrStop,
        &["Space"],
        "Play or stop",
        Some(
            "In Dynamic Trim, it plays from 2 seconds before the playhead to 2 seconds after \
             and puts the playhead back, or stops a trim. While Ripple Delete Silence is \
             open, it plays the timeline as Remove would leave it.",
        ),
    ),
    own(
        Play,
        Action::PlayBackward,
        &["J"],
        "Play backward",
        Some("Press {play_backward} again to play backward faster."),
    ),
    own(
        Play,
        Action::Stop,
        &["K"],
        "Stop",
        Some(
            "Hold {stop} and tap {play_backward} or {play_forward} to step one frame. Hold \
             {stop}, then hold {play_backward} or {play_forward}, to play at half speed until \
             you let go.",
        ),
    ),
    own(
        Play,
        Action::PlayForward,
        &["L"],
        "Play forward",
        Some(
            "Press {play_forward} again to play faster. Editors keep three fingers on \
             {play_backward}, {stop} and {play_forward} to find a cut by eye and ear.",
        ),
    ),
    own(Play, Action::FrameBack, &["Left"], "One frame back", None),
    own(
        Play,
        Action::FrameForward,
        &["Right"],
        "One frame forward",
        None,
    ),
    own(
        Play,
        Action::SecondBack,
        &["Shift+Left"],
        "One second back",
        None,
    ),
    own(
        Play,
        Action::SecondForward,
        &["Shift+Right"],
        "One second forward",
        None,
    ),
    own(
        Play,
        Action::PreviousCut,
        &["Up"],
        "Previous cut",
        Some("In Dynamic Trim, it applies the trim and trims that cut next."),
    ),
    own(
        Play,
        Action::NextCut,
        &["Down"],
        "Next cut",
        Some("In Dynamic Trim, it applies the trim and trims that cut next."),
    ),
    own(
        Play,
        Action::PreviousGap,
        &["Ctrl+Alt+;"],
        "Previous gap",
        Some("The playhead goes to the start of the gap before it on tracks with Auto Select on."),
    ),
    own(
        Play,
        Action::NextGap,
        &["Ctrl+Alt+'"],
        "Next gap",
        Some("The playhead goes to the start of the next gap on tracks with Auto Select on."),
    ),
    own(
        Play,
        Action::PreviousMarker,
        &["Shift+Up"],
        "Previous marker",
        None,
    ),
    own(
        Play,
        Action::NextMarker,
        &["Shift+Down"],
        "Next marker",
        None,
    ),
    own(
        Play,
        Action::TimelineStart,
        &["Home"],
        "Start of the timeline",
        None,
    ),
    own(
        Play,
        Action::TimelineEnd,
        &["End"],
        "End of the timeline",
        None,
    ),
    own(
        Play,
        Action::GoToTimecode,
        &["="],
        "Go to a timecode",
        Some(
            "Type the digits after {go_to_timecode}. They fill from the right, so 100 goes to \
             00:00:01:00.",
        ),
    ),
    own(
        Play,
        Action::JumpForward,
        &["+"],
        "Jump forward",
        Some("Type how far after {jump_forward}, as for {go_to_timecode}: 100 jumps one second."),
    ),
    own(
        Play,
        Action::JumpBack,
        &["-"],
        "Jump back",
        Some("Type how far after {jump_back}, as for {go_to_timecode}."),
    ),
    own(
        Play,
        Action::TimelineOrSource,
        &["Q"],
        "Timeline or source in the viewer",
        Some(
            "The viewer shows one thing at a time: the timeline, or the source you pick clips \
             from. {timeline_or_source} switches to the one you looked at last.",
        ),
    ),
    own(
        Play,
        Action::SourceTimeline,
        &["Alt+Q"],
        "Source timeline view",
        Some(
            "On the Edit page, shows or hides the read-only timeline for the timeline loaded in \
             the Source Viewer.",
        ),
    ),
    own(
        Play,
        Action::SwapTimelineSource,
        &["Ctrl+PageUp"],
        "Swap Timeline and Source Viewer",
        Some(
            "Swaps the timeline loaded in the Source Viewer with the open timeline, keeping each \
             timeline's playhead and marks.",
        ),
    ),
    own(
        Play,
        Action::AudioScrubbing,
        &["Shift+S"],
        "Audio scrubbing on or off",
        Some(
            "With scrubbing on, you hear the sound under the playhead as you drag it or step \
             frames. It helps to find a cut on a word.",
        ),
    ),
    own(
        Play,
        Action::Loop,
        &["Ctrl+/"],
        "Loop on or off",
        Some(
            "Playing past the end goes on from the start. With both In and Out marked, the \
             part between them plays over and over.",
        ),
    ),
    own(
        Play,
        Action::Skim,
        &["C"],
        "Skim",
        Some("Hold {skim} and move the pointer across the picture. The playhead follows."),
    ),
    own(
        Play,
        Action::FullScreen,
        &["Shift+F"],
        "Full screen",
        Some(
            "The viewer fills the display. Press {full_screen} again, or {leave_full_screen}, to \
             leave.",
        ),
    ),
    own(
        Play,
        Action::EnhancedViewer,
        &["Alt+F"],
        "Enhanced viewer",
        Some(
            "The viewer fills the page. Press {enhanced_viewer} again, or {leave_full_screen}, to \
             leave.",
        ),
    ),
    own(
        Play,
        Action::LeaveFullScreen,
        &["Escape"],
        "Leave full screen",
        Some("Also leaves the enhanced viewer."),
    ),
    own(
        Mark,
        Action::MarkIn,
        &["I"],
        "Mark In",
        Some(
            "Marks pick a part. In the source they pick the part of a clip to edit in. In the \
             timeline they pick the stretch to replace or delete.",
        ),
    ),
    own(Mark, Action::MarkOut, &["O"], "Mark Out", None),
    own(
        Mark,
        Action::MarkClip,
        &["X"],
        "Mark Clip",
        Some(
            "Marks In and Out around the clip or gap under the playhead on the lowest track with \
             Auto Select on.",
        ),
    ),
    own(Mark, Action::GoToIn, &["Shift+I"], "Go to In", None),
    own(Mark, Action::GoToOut, &["Shift+O"], "Go to Out", None),
    own(
        Mark,
        Action::ClearMarks,
        &["Alt+X"],
        "Clear In and Out",
        None,
    ),
    own(
        Mark,
        Action::MarkVideoIn,
        &["Alt+Shift+I"],
        "Mark Video In",
        Some("Split marks give the video and the audio their own In and Out."),
    ),
    own(
        Mark,
        Action::MarkVideoOut,
        &["Alt+Shift+O"],
        "Mark Video Out",
        None,
    ),
    own(
        Mark,
        Action::MarkAudioIn,
        &["Ctrl+Alt+I"],
        "Mark Audio In",
        None,
    ),
    own(
        Mark,
        Action::MarkAudioOut,
        &["Ctrl+Alt+O"],
        "Mark Audio Out",
        None,
    ),
    own(
        Mark,
        Action::ClearVideoMarks,
        &["Alt+Shift+X"],
        "Clear Video In and Out",
        None,
    ),
    own(
        Mark,
        Action::ClearAudioMarks,
        &["Ctrl+Alt+X"],
        "Clear Audio In and Out",
        None,
    ),
    own(
        Mark,
        Action::AddMarker,
        &["M"],
        "Add a marker",
        Some("On a marker, {add_marker} opens it for editing."),
    ),
    own(
        Mark,
        Action::DeleteMarker,
        &["Alt+M"],
        "Delete the marker",
        None,
    ),
    own(
        Mark,
        Action::CreateSubclip,
        &["Alt+B"],
        "Create a subclip",
        Some("In the Source Clip viewer, from the In and Out of the clip."),
    ),
    own(
        Mark,
        Action::MatchFrame,
        &["F"],
        "Match Frame",
        Some(
            "On the Edit page. From the timeline, opens the file of the clip at the playhead in \
             the Source Viewer, at the same frame. From the Source Viewer, moves the timeline \
             playhead to the next frame that shows the source frame.",
        ),
    ),
    own(
        Mark,
        Action::AddFlag,
        &["G"],
        "Add a flag",
        Some("The current flag color, on the media of the selected clips."),
    ),
    own(Mark, Action::FlagBlue, &[], "Add a blue flag", None),
    own(Mark, Action::FlagCyan, &[], "Add a cyan flag", None),
    own(Mark, Action::FlagGreen, &[], "Add a green flag", None),
    own(Mark, Action::FlagYellow, &[], "Add a yellow flag", None),
    own(Mark, Action::FlagRed, &[], "Add a red flag", None),
    own(Mark, Action::FlagPink, &[], "Add a pink flag", None),
    own(Mark, Action::FlagPurple, &[], "Add a purple flag", None),
    own(Mark, Action::FlagFuchsia, &[], "Add a fuchsia flag", None),
    own(Mark, Action::FlagRose, &[], "Add a rose flag", None),
    own(Mark, Action::FlagLavender, &[], "Add a lavender flag", None),
    own(Mark, Action::FlagSky, &[], "Add a sky flag", None),
    own(Mark, Action::FlagMint, &[], "Add a mint flag", None),
    own(Mark, Action::FlagLemon, &[], "Add a lemon flag", None),
    own(Mark, Action::FlagSand, &[], "Add a sand flag", None),
    own(Mark, Action::FlagCocoa, &[], "Add a cocoa flag", None),
    own(Mark, Action::FlagCream, &[], "Add a cream flag", None),
    own(
        Edit,
        Action::SmartInsert,
        &["F9"],
        "Smart Insert",
        Some(
            "Puts the source in at the cut nearest the playhead, so you never split a shot by \
             accident. On Track 1 everything after it moves right to make room. On the Edit \
             page, it is Insert: the source goes in at the playhead, and every track moves \
             right.",
        ),
    ),
    own(
        Edit,
        Action::Overwrite,
        &["F10"],
        "Overwrite",
        Some(
            "Writes the source over whatever is at the playhead. Nothing else moves, so the \
             timeline keeps its length.",
        ),
    ),
    own(
        Edit,
        Action::RippleOverwrite,
        &["Shift+F10"],
        "Ripple Overwrite",
        Some(
            "Swaps the clip under the playhead for the source, even when they're different \
             lengths. Everything after it moves, so nothing is cut short or left over. Use it \
             to try a better take.",
        ),
    ),
    own(
        Edit,
        Action::FitToFill,
        &["Shift+F11"],
        "Fit to Fill",
        Some(
            "On the Edit page, changes the speed of the source so it fills the timeline In and \
             Out, or the clip or gap under the playhead. Nothing else moves.",
        ),
    ),
    own(
        Edit,
        Action::ReplaceClip,
        &["F11"],
        "Replace Clip",
        Some(
            "On the Edit page, puts the frame at the source playhead on the frame at the \
             timeline playhead. The clip fills the timeline In and Out, or the clip under \
             the playhead. Nothing else moves.",
        ),
    ),
    own(
        Edit,
        Action::CloseUp,
        &[],
        "Close Up",
        Some(
            "Puts a zoomed-in copy of the clip under the playhead on a track above, \
             in sync. Use it to make a closer shot from a wide one.",
        ),
    ),
    own(
        Edit,
        Action::PlaceOnTop,
        &["F12"],
        "Place On Top",
        Some(
            "Puts the source on a track above, lined up with the playhead, and leaves the \
             story underneath alone. Use it for cutaways and B-roll.",
        ),
    ),
    own(
        Edit,
        Action::Append,
        &["Shift+F12"],
        "Append",
        Some("Adds the source after the last clip, wherever the playhead is."),
    ),
    own(
        Clips,
        Action::Split,
        &["Ctrl+B", "Ctrl+\\"],
        "Split at the playhead",
        Some(
            "It splits the selected clips and subtitles the playhead is over, or with nothing \
             selected, every clip there.",
        ),
    ),
    own(
        Clips,
        Action::Dissolve,
        &["Ctrl+T"],
        "Dissolve",
        Some(
            "A one-second dissolve on the selected cut, else on each cut of the selected clips, else \
             on Track 1's cut nearest the playhead: one picture fades out as the next fades in. Where the clips' sounds meet at the cut, \
             they cross fade. Next to a gap it fades from or to black. It is shorter where the clips have fewer frames past \
             the cut. {cut_side} picks whether it ends on the cut, starts on it or sits across it.",
        ),
    ),
    own(
        Clips,
        Action::LinkedSelection,
        &["Ctrl+Shift+L"],
        "Linked Selection on or off",
        Some("Off, the picture and the sound of a clip show and edit apart."),
    ),
    own(
        Clips,
        Action::LinkClips,
        &["Ctrl+Alt+L"],
        "Link or unlink the selected clips",
        Some("Linked clips act as one clip in each edit."),
    ),
    own(
        Clips,
        Action::Delete,
        &["Delete", "Shift+Backspace"],
        "Delete",
        Some(
            "Removes the selected clips and subtitles. On Track 1 the gap closes where no other \
             track has a clip. On the Edit page, the frames of the clips go out of every track. \
             With volume keyframes selected, it removes only them. With a dissolve selected, it \
             removes the dissolve and its Cross Fade. After a click in the Media tab, it removes \
             the selected media from the pool instead, after asking.",
        ),
    ),
    own(
        Clips,
        Action::DeleteSelected,
        &["Backspace"],
        "Delete Selected",
        Some("Acts as Delete. On the Edit page, it lifts the selected clips and leaves their gap."),
    ),
    own(
        Clips,
        Action::Lift,
        &["Alt+Delete", "Alt+Backspace"],
        "Lift",
        Some("Removes the selected clips and leaves the gap, so nothing after them moves."),
    ),
    own(
        Clips,
        Action::Copy,
        &["Ctrl+C"],
        "Copy",
        Some("Copies the selected clips."),
    ),
    own(
        Clips,
        Action::Cut,
        &["Ctrl+X"],
        "Cut",
        Some("Copies the selected clips and removes them. On Track 1 the gap closes."),
    ),
    own(
        Clips,
        Action::RippleCut,
        &["Ctrl+Shift+X"],
        "Ripple Cut",
        Some(
            "On the Edit page. Copies the selected clips and removes them, and the clips after \
             them move back to close the gap, as Delete does.",
        ),
    ),
    own(
        Clips,
        Action::Paste,
        &["Ctrl+V"],
        "Paste",
        Some("Pastes copied clips at the playhead on the clips' own track, over what is there."),
    ),
    own(
        Clips,
        Action::PasteInsert,
        &["Ctrl+Shift+V"],
        "Paste Insert",
        Some(
            "On the Edit page. Pastes copied clips at the playhead as an insert: the clips after \
             the playhead move on by the length of the paste.",
        ),
    ),
    own(
        Clips,
        Action::PasteAttributes,
        &["Alt+V"],
        "Paste attributes",
        Some(
            "Opens Paste Attributes for the selected clips: the chosen parts of the first copied clip go to them.",
        ),
    ),
    own(
        Clips,
        Action::SaveToRegister,
        &["Ctrl+Alt+Shift+C"],
        "Save to register",
        Some(
            "Opens Attribute Registers to save the selected clip's attributes into a persistent slot.",
        ),
    ),
    own(
        Clips,
        Action::PasteFromRegister,
        &["Ctrl+Alt+Shift+V"],
        "Paste from register",
        Some(
            "Opens Attribute Registers to paste attributes from a saved slot onto selected clips.",
        ),
    ),
    own(
        Clips,
        Action::PinInspector,
        &[],
        "Pin inspector",
        Some("Locks the Inspector to the active clip so selection changes do not retarget it."),
    ),
    own(
        Clips,
        Action::PictureOff,
        &["D"],
        "Picture off or on",
        Some("The clip stays in place with its picture off, so you see what's under it."),
    ),
    own(
        Clips,
        Action::CutToAngle1,
        &["1"],
        "Cut to Angle 1",
        Some(
            "Cuts the multicam clip at the playhead. The part after the cut shows Angle 1. The key acts while the multicam grid shows.",
        ),
    ),
    own(
        Clips,
        Action::CutToAngle2,
        &["2"],
        "Cut to Angle 2",
        Some(
            "Cuts the multicam clip at the playhead. The part after the cut shows Angle 2. The key acts while the multicam grid shows.",
        ),
    ),
    own(
        Clips,
        Action::CutToAngle3,
        &["3"],
        "Cut to Angle 3",
        Some(
            "Cuts the multicam clip at the playhead. The part after the cut shows Angle 3. The key acts while the multicam grid shows.",
        ),
    ),
    own(
        Clips,
        Action::CutToAngle4,
        &["4"],
        "Cut to Angle 4",
        Some(
            "Cuts the multicam clip at the playhead. The part after the cut shows Angle 4. The key acts while the multicam grid shows.",
        ),
    ),
    own(
        Clips,
        Action::CutToAngle5,
        &["5"],
        "Cut to Angle 5",
        Some(
            "Cuts the multicam clip at the playhead. The part after the cut shows Angle 5. The key acts while the multicam grid shows.",
        ),
    ),
    own(
        Clips,
        Action::CutToAngle6,
        &["6"],
        "Cut to Angle 6",
        Some(
            "Cuts the multicam clip at the playhead. The part after the cut shows Angle 6. The key acts while the multicam grid shows.",
        ),
    ),
    own(
        Clips,
        Action::CutToAngle7,
        &["7"],
        "Cut to Angle 7",
        Some(
            "Cuts the multicam clip at the playhead. The part after the cut shows Angle 7. The key acts while the multicam grid shows.",
        ),
    ),
    own(
        Clips,
        Action::CutToAngle8,
        &["8"],
        "Cut to Angle 8",
        Some(
            "Cuts the multicam clip at the playhead. The part after the cut shows Angle 8. The key acts while the multicam grid shows.",
        ),
    ),
    own(
        Clips,
        Action::CutToAngle9,
        &["9"],
        "Cut to Angle 9",
        Some(
            "Cuts the multicam clip at the playhead. The part after the cut shows Angle 9. The key acts while the multicam grid shows.",
        ),
    ),
    own(
        Clips,
        Action::SwitchToAngle1,
        &["Alt+1"],
        "Switch to Angle 1",
        Some("The selected parts of multicam clips, else the part at the playhead, show Angle 1."),
    ),
    own(
        Clips,
        Action::SwitchToAngle2,
        &["Alt+2"],
        "Switch to Angle 2",
        Some("The selected parts of multicam clips, else the part at the playhead, show Angle 2."),
    ),
    own(
        Clips,
        Action::SwitchToAngle3,
        &["Alt+3"],
        "Switch to Angle 3",
        Some("The selected parts of multicam clips, else the part at the playhead, show Angle 3."),
    ),
    own(
        Clips,
        Action::SwitchToAngle4,
        &["Alt+4"],
        "Switch to Angle 4",
        Some("The selected parts of multicam clips, else the part at the playhead, show Angle 4."),
    ),
    own(
        Clips,
        Action::SwitchToAngle5,
        &["Alt+5"],
        "Switch to Angle 5",
        Some("The selected parts of multicam clips, else the part at the playhead, show Angle 5."),
    ),
    own(
        Clips,
        Action::SwitchToAngle6,
        &["Alt+6"],
        "Switch to Angle 6",
        Some("The selected parts of multicam clips, else the part at the playhead, show Angle 6."),
    ),
    own(
        Clips,
        Action::SwitchToAngle7,
        &["Alt+7"],
        "Switch to Angle 7",
        Some("The selected parts of multicam clips, else the part at the playhead, show Angle 7."),
    ),
    own(
        Clips,
        Action::SwitchToAngle8,
        &["Alt+8"],
        "Switch to Angle 8",
        Some("The selected parts of multicam clips, else the part at the playhead, show Angle 8."),
    ),
    own(
        Clips,
        Action::SwitchToAngle9,
        &["Alt+9"],
        "Switch to Angle 9",
        Some("The selected parts of multicam clips, else the part at the playhead, show Angle 9."),
    ),
    own(
        Clips,
        Action::PreviousAngle,
        &["Ctrl+Shift+Left"],
        "Previous angle",
        Some("The part of the multicam clip at the playhead shows the angle before its own."),
    ),
    own(
        Clips,
        Action::NextAngle,
        &["Ctrl+Shift+Right"],
        "Next angle",
        Some("The part of the multicam clip at the playhead shows the angle after its own."),
    ),
    own(
        Clips,
        Action::AngleVideoAndAudio,
        &["Alt+Shift+["],
        "Cut and switch video and audio",
        Some("Cuts and switches of angle change the picture and the sound."),
    ),
    own(
        Clips,
        Action::AngleVideoOnly,
        &["Alt+Shift+]"],
        "Cut and switch video only",
        Some("Cuts and switches of angle change only the parts on video tracks."),
    ),
    own(
        Clips,
        Action::AngleAudioOnly,
        &["Alt+Shift+\\"],
        "Cut and switch audio only",
        Some("Cuts and switches of angle change only the parts on audio tracks."),
    ),
    own(
        Clips,
        Action::PreviousAnglePage,
        &["Alt+Shift+Left"],
        "Previous page of angles",
        Some("The multicam grid shows the set of angles before."),
    ),
    own(
        Clips,
        Action::NextAnglePage,
        &["Alt+Shift+Right"],
        "Next page of angles",
        Some("The multicam grid shows the next set of angles."),
    ),
    own(
        Clips,
        Action::Transform,
        &[],
        "Transform",
        Some(
            "Shows the selected clip's handles in the viewer: drag inside to move it, a corner \
             to zoom, a side to stretch, the handle above or just outside a corner to turn it. \
             Transform again hides them.",
        ),
    ),
    own(
        Clips,
        Action::Crop,
        &["Shift+T"],
        "Crop",
        Some("Shows a handle on each side of the selected clip in the viewer to crop it."),
    ),
    own(
        Clips,
        Action::DynamicZoom,
        &["Alt+T"],
        "Dynamic Zoom",
        Some(
            "Shows the selected clip's whole picture in the viewer with a green start box and \
             a red end box. Drag inside a box to move it and a corner to resize it; Shift \
             keeps a move to one axis. The clip zooms and pans from the start box to the end box.",
        ),
    ),
    own(
        Clips,
        Action::ViewerOverlay,
        &["Shift+`"],
        "Viewer handles off or on",
        Some("Hides the handles of the viewer's tool, or shows them again."),
    ),
    pointer(
        Clips,
        &["Wheel"],
        "Zoom the clip's picture",
        Some(
            "While Transform's handles show, over the viewer's picture. A trackpad pinch zooms it too.",
        ),
    ),
    pointer(
        Clips,
        &["Alt", "Wheel"],
        "Turn the clip's picture",
        Some("While Transform's handles show, 1° a notch; with Shift too, 15°."),
    ),
    own(
        Clips,
        Action::Automation,
        &["F4"],
        "Automation on or off",
        Some("On the Audio page, the rows of the audio tracks show their automation."),
    ),
    own(
        Clips,
        Action::BusAssign,
        &[],
        "Bus Assign",
        Some("Opens the Bus Assign window for the open timeline."),
    ),
    own(
        Clips,
        Action::VoiceIsolation,
        &["Alt+A"],
        "Voice Isolation on or off",
        Some("Takes background noise out of the selected clips' voices."),
    ),
    own(
        Clips,
        Action::LouderBy1,
        &["Ctrl+Alt+="],
        "Increase Audio Level 1dB",
        Some("Raises the volume of the selected clips by 1 dB."),
    ),
    own(
        Clips,
        Action::QuieterBy1,
        &["Ctrl+Alt+-"],
        "Decrease Audio Level 1dB",
        Some("Lowers the volume of the selected clips by 1 dB."),
    ),
    own(
        Clips,
        Action::LouderBy3,
        &["Alt+Shift+="],
        "Increase Audio Level 3dB",
        Some("Raises the volume of the selected clips by 3 dB."),
    ),
    own(
        Clips,
        Action::QuieterBy3,
        &["Alt+Shift+-"],
        "Decrease Audio Level 3dB",
        Some("Lowers the volume of the selected clips by 3 dB."),
    ),
    own(
        Clips,
        Action::Ducking,
        &["Alt+D"],
        "Ducking on or off",
        Some(
            "The selected clip's track dips under the speech of the other tracks with sound, \
             at the usual settings. The Mixer changes them.",
        ),
    ),
    own(
        Clips,
        Action::ChangeDuration,
        &["Ctrl+D"],
        "Change duration",
        Some("Of the selected clips, or of the selected dissolve, as a timecode or in frames."),
    ),
    own(
        Clips,
        Action::ChangeSpeed,
        &["R"],
        "Change speed",
        Some("A speed in percent, played backward, or one frame held still."),
    ),
    own(
        Clips,
        Action::EditSubtitle,
        &["Enter"],
        "Edit the selected subtitle",
        Some("Shows its text and position in the Inspector."),
    ),
    own(
        Clips,
        Action::NextKeyframe,
        &["]"],
        "Next keyframe",
        Some(
            "The playhead goes to the next volume keyframe of the selected clips. While Ripple \
             Delete Silence is open, {next_keyframe} goes to its next stripe instead.",
        ),
    ),
    own(
        Clips,
        Action::PreviousKeyframe,
        &["["],
        "Previous keyframe",
        Some("The playhead goes to the volume keyframe of the selected clips before it."),
    ),
    own(
        Clips,
        Action::AddKeyframe,
        &["Ctrl+["],
        "Add a keyframe",
        Some("On the selected rows of the Keyframes tab or the keyframe tray."),
    ),
    own(
        Clips,
        Action::DeleteKeyframe,
        &["Alt+]"],
        "Delete a keyframe",
        Some("On the selected rows of the Keyframes tab or the keyframe tray."),
    ),
    same(
        Clips,
        Action::NextKeyframe,
        "Next silence stripe",
        Some("While Ripple Delete Silence is open: the playhead goes to the next stripe."),
    ),
    same(
        Clips,
        Action::PreviousKeyframe,
        "Previous silence stripe",
        Some("While Ripple Delete Silence is open: the playhead goes to the stripe before."),
    ),
    same(
        Clips,
        Action::MarkClip,
        "Keep or cut the silence stripe at the playhead",
        Some(
            "While Ripple Delete Silence is open. A kept stripe turns gray and hatched and \
             stays when Remove cuts the red ones. A click on a stripe does the same, and its \
             edges drag to cut less or more.",
        ),
    ),
    own(
        Trim,
        Action::SelectAll,
        &["Ctrl+A"],
        "Select all",
        Some(
            "Every clip and subtitle on the timeline. After a click in the Media tab, all it \
             shows. After a click in the Keyframes tab or the keyframe tray, all its \
             keyframes.",
        ),
    ),
    own(
        Trim,
        Action::SelectNothing,
        &["Ctrl+Shift+A"],
        "Select nothing",
        None,
    ),
    own(
        Trim,
        Action::SelectAtPlayhead,
        &["Alt+Shift+V"],
        "Select the clips at the playhead",
        Some("Every clip under the playhead, on every track."),
    ),
    own(
        Trim,
        Action::SelectClipAtPlayhead,
        &["Shift+V"],
        "Select the clip at the playhead",
        Some("The clip under the playhead on the lowest track that has one."),
    ),
    own(
        Trim,
        Action::SelectPrevious,
        &["Ctrl+Left"],
        "Select the previous clip",
        Some("The clip before the selected one on its track."),
    ),
    own(
        Trim,
        Action::SelectNext,
        &["Ctrl+Right"],
        "Select the next clip",
        Some("The clip after the selected one on its track."),
    ),
    own(
        Trim,
        Action::SelectAbove,
        &["Ctrl+Up"],
        "Select the clip above",
        Some("On the nearest track above, the clip nearest the start of the selected one."),
    ),
    own(
        Trim,
        Action::SelectBelow,
        &["Ctrl+Down"],
        "Select the clip below",
        Some("On the nearest track below, the clip nearest the start of the selected one."),
    ),
    own(
        Trim,
        Action::NearestCut,
        &["V"],
        "Select the nearest cut",
        Some(
            "Selects the cut nearest the playhead, ready to trim with {trim_left} and \
             {trim_right}.",
        ),
    ),
    own(
        Trim,
        Action::CutSide,
        &["U"],
        "Switch the side of the cut",
        Some(
            "A cut has two sides: the end of the clip going out and the start of the one \
             coming in. {cut_side} goes from rolling both, which moves the cut and keeps the \
             length, to the clip coming in, to the clip going out. In Dynamic Trim too.",
        ),
    ),
    own(
        Trim,
        Action::TrimLeft,
        &[","],
        "Trim the cut a frame left",
        None,
    ),
    own(
        Trim,
        Action::TrimRight,
        &["."],
        "Trim the cut a frame right",
        None,
    ),
    own(
        Trim,
        Action::TrimMultiLeft,
        &["Shift+,"],
        "Trim the cut 5 frames left",
        None,
    ),
    own(
        Trim,
        Action::TrimMultiRight,
        &["Shift+."],
        "Trim the cut 5 frames right",
        None,
    ),
    own(
        Trim,
        Action::SelectSentence,
        &["X"],
        "Select the sentence",
        Some(
            "While the pointer is over the Transcription window: the sentence around a word, \
             with In and Out on it.",
        ),
    ),
    pointer(
        Trim,
        &["Click"],
        "Trim Editor",
        Some(
            "Click a cut: while it is selected and the player is stopped, the viewer shows \
             the last frame going out beside the first frame coming in, over their \
             filmstrips. Drag a filmstrip's handle, or use the -1 and +1 buttons beside the \
             transport, to trim the clip going out, the one coming in, or both. Click a \
             dissolve to see it between the filmstrips and drag its ends to change its \
             length. {play_or_stop} plays as usual; Esc closes it.",
        ),
    ),
    own(
        Trim,
        Action::FadeInToPlayhead,
        &["Alt+Shift+D"],
        "Fade In to Playhead",
        Some("The sound of the selected clips fades in from their start to the playhead."),
    ),
    own(
        Trim,
        Action::FadeOutToPlayhead,
        &["Alt+Shift+G"],
        "Fade Out to Playhead",
        Some("The sound of the selected clips fades out from the playhead to their end."),
    ),
    own(
        Trim,
        Action::SelectionTool,
        &["A"],
        "Selection Mode",
        Some("On the Edit page, a drag of a clip's edge trims it with no ripple."),
    ),
    own(
        Trim,
        Action::TrimTool,
        &["T"],
        "Trim Edit Mode",
        Some(
            "On the Edit page, a drag of a clip's edge ripples. A drag of its upper half slips it, and of its lower half slides it.",
        ),
    ),
    own(
        Trim,
        Action::BladeTool,
        &["B"],
        "Blade Edit Mode",
        Some("On the Edit page, a click on a clip cuts it at the frame under the pointer."),
    ),
    own(
        Trim,
        Action::ExtendEdit,
        &["E"],
        "Extend Edit",
        Some(
            "On the Edit page, the selected edits go to the playhead. The Trim tool ripples. With one clip selected and no edit, the frame at the playhead slips to its start.",
        ),
    ),
    own(
        Trim,
        Action::TrimStart,
        &["Shift+["],
        "Trim Start",
        Some(
            "On the Edit page, the start of each clip under the playhead on a track with Auto Select goes to the playhead. The Trim tool ripples.",
        ),
    ),
    own(
        Trim,
        Action::TrimEnd,
        &["Shift+]"],
        "Trim End",
        Some(
            "On the Edit page, the end of each clip under the playhead on a track with Auto Select goes to the playhead. The Trim tool ripples.",
        ),
    ),
    own(
        Trim,
        Action::RippleStart,
        &["Ctrl+Shift+["],
        "Ripple Start to Playhead",
        Some("As Trim Start, and it always ripples."),
    ),
    own(
        Trim,
        Action::RippleEnd,
        &["Ctrl+Shift+]"],
        "Ripple End to Playhead",
        Some("As Trim End, and it always ripples."),
    ),
    own(
        Trim,
        Action::DynamicTrim,
        &["W"],
        "Dynamic Trim",
        Some(
            "Trims with {play_backward}, {stop} and {play_forward}. Press {dynamic_trim} on a \
             selected cut, or on the cut nearest the playhead: the playhead turns yellow and \
             goes to the cut, and the Trim Editor shows it. {play_backward} and {play_forward} \
             now move the cut instead of the playhead, playing it with sound while the viewer \
             shows the frames on both sides, so you see and hear the timing change and stop \
             where it looks right. With clips selected instead, it slips or slides them: \
             right-click its button to choose. Press {dynamic_trim} again to finish.",
        ),
    ),
    same(
        Trim,
        Action::PlayForward,
        "Dynamic Trim forward",
        Some("Press {play_forward} again to trim faster: 2, 4, 8, 16, 32 and 64 times."),
    ),
    same(
        Trim,
        Action::PlayBackward,
        "Dynamic Trim backward",
        Some("Press {play_backward} again to trim faster."),
    ),
    same(
        Trim,
        Action::Stop,
        "Dynamic Trim: stop",
        Some(
            "Stops the trim where it is. A trim also stops where a clip runs out: the cut turns \
             red and the viewer says why.",
        ),
    ),
    hold(
        Trim,
        Action::Stop,
        Action::PlayForward,
        "Dynamic Trim one frame forward",
        Some("Hold {play_forward} too to trim at half speed until you let go."),
    ),
    hold(
        Trim,
        Action::Stop,
        Action::PlayBackward,
        "Dynamic Trim one frame backward",
        Some("Hold {play_backward} too to trim at half speed until you let go."),
    ),
    own(
        Trim,
        Action::Snapping,
        &["N"],
        "Snapping on or off",
        Some("Edges, markers and the playhead pull each other into line while you drag."),
    ),
    own(
        Trim,
        Action::AutoSelectVideo1,
        &["Alt+F1"],
        "Auto Select Video 1",
        Some("On the Edit page, turns Auto Select on or off for V1."),
    ),
    own(
        Trim,
        Action::AutoSelectVideo2,
        &["Alt+F2"],
        "Auto Select Video 2",
        Some("On the Edit page, turns Auto Select on or off for V2."),
    ),
    own(
        Trim,
        Action::AutoSelectVideo3,
        &["Alt+F3"],
        "Auto Select Video 3",
        Some("On the Edit page, turns Auto Select on or off for V3."),
    ),
    own(
        Trim,
        Action::AutoSelectVideo4,
        &["Alt+F4"],
        "Auto Select Video 4",
        Some("On the Edit page, turns Auto Select on or off for V4."),
    ),
    own(
        Trim,
        Action::AutoSelectVideo5,
        &["Alt+F5"],
        "Auto Select Video 5",
        Some("On the Edit page, turns Auto Select on or off for V5."),
    ),
    own(
        Trim,
        Action::AutoSelectVideo6,
        &["Alt+F6"],
        "Auto Select Video 6",
        Some("On the Edit page, turns Auto Select on or off for V6."),
    ),
    own(
        Trim,
        Action::AutoSelectVideo7,
        &["Alt+F7"],
        "Auto Select Video 7",
        Some("On the Edit page, turns Auto Select on or off for V7."),
    ),
    own(
        Trim,
        Action::AutoSelectVideo8,
        &["Alt+F8"],
        "Auto Select Video 8",
        Some("On the Edit page, turns Auto Select on or off for V8."),
    ),
    own(
        Trim,
        Action::AutoSelectAllVideo,
        &["Alt+F9"],
        "Auto Select All Video",
        Some("On the Edit page, turns Auto Select on or off for all video tracks."),
    ),
    own(
        Trim,
        Action::AutoSelectAudio1,
        &["Ctrl+Alt+F1"],
        "Auto Select Audio 1",
        Some("On the Edit page, turns Auto Select on or off for A1."),
    ),
    own(
        Trim,
        Action::AutoSelectAudio2,
        &["Ctrl+Alt+F2"],
        "Auto Select Audio 2",
        Some("On the Edit page, turns Auto Select on or off for A2."),
    ),
    own(
        Trim,
        Action::AutoSelectAudio3,
        &["Ctrl+Alt+F3"],
        "Auto Select Audio 3",
        Some("On the Edit page, turns Auto Select on or off for A3."),
    ),
    own(
        Trim,
        Action::AutoSelectAudio4,
        &["Ctrl+Alt+F4"],
        "Auto Select Audio 4",
        Some("On the Edit page, turns Auto Select on or off for A4."),
    ),
    own(
        Trim,
        Action::AutoSelectAudio5,
        &["Ctrl+Alt+F5"],
        "Auto Select Audio 5",
        Some("On the Edit page, turns Auto Select on or off for A5."),
    ),
    own(
        Trim,
        Action::AutoSelectAudio6,
        &["Ctrl+Alt+F6"],
        "Auto Select Audio 6",
        Some("On the Edit page, turns Auto Select on or off for A6."),
    ),
    own(
        Trim,
        Action::AutoSelectAudio7,
        &["Ctrl+Alt+F7"],
        "Auto Select Audio 7",
        Some("On the Edit page, turns Auto Select on or off for A7."),
    ),
    own(
        Trim,
        Action::AutoSelectAudio8,
        &["Ctrl+Alt+F8"],
        "Auto Select Audio 8",
        Some("On the Edit page, turns Auto Select on or off for A8."),
    ),
    own(
        Trim,
        Action::AutoSelectAllAudio,
        &["Ctrl+Alt+F9"],
        "Auto Select All Audio",
        Some("On the Edit page, turns Auto Select on or off for all audio tracks."),
    ),
    own(
        Trim,
        Action::LockVideo1,
        &["Alt+Shift+1"],
        "Lock Video 1",
        Some("Locks or unlocks V1."),
    ),
    own(
        Trim,
        Action::LockVideo2,
        &["Alt+Shift+2"],
        "Lock Video 2",
        Some("Locks or unlocks V2."),
    ),
    own(
        Trim,
        Action::LockVideo3,
        &["Alt+Shift+3"],
        "Lock Video 3",
        Some("Locks or unlocks V3."),
    ),
    own(
        Trim,
        Action::LockVideo4,
        &["Alt+Shift+4"],
        "Lock Video 4",
        Some("Locks or unlocks V4."),
    ),
    own(
        Trim,
        Action::LockVideo5,
        &["Alt+Shift+5"],
        "Lock Video 5",
        Some("Locks or unlocks V5."),
    ),
    own(
        Trim,
        Action::LockVideo6,
        &["Alt+Shift+6"],
        "Lock Video 6",
        Some("Locks or unlocks V6."),
    ),
    own(
        Trim,
        Action::LockVideo7,
        &["Alt+Shift+7"],
        "Lock Video 7",
        Some("Locks or unlocks V7."),
    ),
    own(
        Trim,
        Action::LockVideo8,
        &["Alt+Shift+8"],
        "Lock Video 8",
        Some("Locks or unlocks V8."),
    ),
    own(
        Trim,
        Action::LockAllVideo,
        &["Alt+Shift+9"],
        "Lock All Video",
        Some("Locks or unlocks all video tracks."),
    ),
    own(
        Trim,
        Action::LockAudio1,
        &["Alt+Shift+F1"],
        "Lock Audio 1",
        Some("Locks or unlocks A1."),
    ),
    own(
        Trim,
        Action::LockAudio2,
        &["Alt+Shift+F2"],
        "Lock Audio 2",
        Some("Locks or unlocks A2."),
    ),
    own(
        Trim,
        Action::LockAudio3,
        &["Alt+Shift+F3"],
        "Lock Audio 3",
        Some("Locks or unlocks A3."),
    ),
    own(
        Trim,
        Action::LockAudio4,
        &["Alt+Shift+F4"],
        "Lock Audio 4",
        Some("Locks or unlocks A4."),
    ),
    own(
        Trim,
        Action::LockAudio5,
        &["Alt+Shift+F5"],
        "Lock Audio 5",
        Some("Locks or unlocks A5."),
    ),
    own(
        Trim,
        Action::LockAudio6,
        &["Alt+Shift+F6"],
        "Lock Audio 6",
        Some("Locks or unlocks A6."),
    ),
    own(
        Trim,
        Action::LockAudio7,
        &["Alt+Shift+F7"],
        "Lock Audio 7",
        Some("Locks or unlocks A7."),
    ),
    own(
        Trim,
        Action::LockAudio8,
        &["Alt+Shift+F8"],
        "Lock Audio 8",
        Some("Locks or unlocks A8."),
    ),
    own(
        Trim,
        Action::LockAllAudio,
        &["Alt+Shift+F9"],
        "Lock All Audio",
        Some("Locks or unlocks all audio tracks."),
    ),
    pointer(Trim, &["Ctrl", "Wheel"], "Zoom the timeline", None),
    own(
        App,
        Action::Undo,
        &["Ctrl+Z", "`"],
        "Undo",
        Some("While Ripple Delete Silence is open, it undoes a change to its stripes or settings."),
    ),
    own(
        App,
        Action::Redo,
        &["Ctrl+Shift+Z"],
        "Redo",
        Some("While Ripple Delete Silence is open, it redoes a change to its stripes or settings."),
    ),
    own(App, Action::Import, &["Ctrl+I"], "Import media", None),
    own(
        App,
        Action::EffectsSearch,
        &["Shift+Space"],
        "Effects Search",
        Some("Adds an effect, found by its name or group, to the selected clip."),
    ),
    own(
        Nodes,
        Action::PassThrough,
        &["Ctrl+P"],
        "Pass through",
        Some("The selected nodes do nothing, or work again."),
    ),
    own(
        Nodes,
        Action::LockNode,
        &["Ctrl+L"],
        "Lock",
        Some("The values of the selected nodes do not change, or change again."),
    ),
    own(
        Nodes,
        Action::RenameNode,
        &["F2"],
        "Rename the selected nodes",
        None,
    ),
    own(
        Nodes,
        Action::ViewLeft,
        &["1"],
        "Node in the left viewer",
        Some("The active node goes in the left viewer, or leaves it."),
    ),
    own(
        Nodes,
        Action::ViewRight,
        &["2"],
        "Node in the right viewer",
        Some("The active node goes in the right viewer, or leaves it."),
    ),
    own(
        Nodes,
        Action::ClearViewers,
        &["`"],
        "Empty the viewers",
        Some("Empties the active viewer, or both viewers."),
    ),
    own(
        Nodes,
        Action::SelectTool,
        &["Shift+Space"],
        "Select Tool",
        Some("Finds a tool by its name or its kind, and adds it."),
    ),
    own(
        Nodes,
        Action::PreviousNodeKeyframe,
        &["Alt+["],
        "Previous keyframe of the node",
        Some("The playhead goes to the keyframe of the active node before it."),
    ),
    own(
        Nodes,
        Action::NextNodeKeyframe,
        &["Alt+]"],
        "Next keyframe of the node",
        Some("The playhead goes to the next keyframe of the active node."),
    ),
    own(
        Nodes,
        Action::NodeOriginalSize,
        &["Ctrl+1"],
        "Original Size",
        Some("The node editor goes back to its usual scale."),
    ),
    own(
        Nodes,
        Action::SourceStart,
        &["Shift+Left"],
        "First frame of the source",
        Some("The playhead goes to the start of the head of the clip."),
    ),
    own(
        Nodes,
        Action::SourceEnd,
        &["Shift+Right"],
        "Last frame of the source",
        Some("The playhead goes to the end of the tail of the clip."),
    ),
    own(
        Nodes,
        Action::ClipIn,
        &["Ctrl+Left"],
        "In of the clip",
        None,
    ),
    own(
        Nodes,
        Action::ClipOut,
        &["Ctrl+Right"],
        "Out of the clip",
        None,
    ),
    own(
        Nodes,
        Action::InsertAndModify,
        &["Shift+I"],
        "Insert and Modify",
        Some("A click on a gap of the selected path adds a point."),
    ),
    own(
        Nodes,
        Action::ModifyOnly,
        &["Shift+M"],
        "Modify Only",
        Some("A click on the selected path adds no point."),
    ),
    same(
        Nodes,
        Action::Delete,
        "Delete the selected nodes",
        Some("With points of a path selected, it deletes only those points."),
    ),
    same(
        Nodes,
        Action::DeleteSelected,
        "Delete the selected nodes",
        Some("With points of a path selected, it deletes only those points."),
    ),
    same(Nodes, Action::Copy, "Copy the selected nodes", None),
    same(Nodes, Action::Cut, "Cut the selected nodes", None),
    same(
        Nodes,
        Action::Paste,
        "Paste nodes",
        Some("The copies go after the active node."),
    ),
    same(Nodes, Action::SelectAll, "Select all nodes", None),
    same(Nodes, Action::SelectNothing, "Select no node", None),
    own(
        Color,
        Action::AddSerialNode,
        &["Alt+S"],
        "Add a serial node",
        Some("A corrector after the current node."),
    ),
    own(
        Color,
        Action::AddNodeBefore,
        &["Shift+S"],
        "Add a node before the current node",
        Some("A corrector before the current node."),
    ),
    own(
        Color,
        Action::AddParallelNode,
        &["Alt+P"],
        "Add a parallel node",
        Some("A corrector beside the current node, into a parallel mixer."),
    ),
    own(
        Color,
        Action::AddLayerNode,
        &["Alt+L"],
        "Add a layer node",
        Some("A corrector beside the current node, into a layer mixer."),
    ),
    own(
        Color,
        Action::AppendNode,
        &["Alt+K"],
        "Append a node",
        Some("A corrector after the node whose picture goes out."),
    ),
    own(
        Color,
        Action::AddOutsideNode,
        &[],
        "Add an outside node",
        Some("A corrector after the current node, on the inverse of its key."),
    ),
    own(
        Color,
        Action::AddSplitterCombiner,
        &["Alt+Y"],
        "Add a splitter and a combiner",
        Some("After the current node: a corrector for each channel, joined again."),
    ),
    own(
        Color,
        Action::AddCircleNode,
        &["Alt+C"],
        "Add a serial node with a circle window",
        Some("A corrector after the current node, with its circle window on."),
    ),
    own(
        Color,
        Action::AddLinearNode,
        &["Alt+Q"],
        "Add a serial node with a linear window",
        Some("A corrector after the current node, with its linear window on."),
    ),
    own(
        Color,
        Action::AddPolygonNode,
        &["Alt+G"],
        "Add a serial node with a polygon window",
        Some("A corrector after the current node, with its polygon window on."),
    ),
    own(
        Color,
        Action::AddCurveNode,
        &["Alt+B"],
        "Add a serial node with a curve window",
        Some("A corrector after the current node, with its curve window on."),
    ),
    own(
        Color,
        Action::ExtractNode,
        &["E"],
        "Extract the current node",
        Some("The nodes at its two sides join. It stays, joined to nothing."),
    ),
    own(
        Color,
        Action::DeleteNode,
        &["Shift+Backspace", "Delete"],
        "Delete the selected nodes",
        Some(
            "The nodes after them get lower numbers. The last corrector becomes current. With selected points of a curve window, it deletes those points.",
        ),
    ),
    own(
        Color,
        Action::SwitchSelectedNodes,
        &["Ctrl+D"],
        "Turn the selected nodes off or on",
        Some("Each selected node gets the opposite of the state of the current node."),
    ),
    own(
        Color,
        Action::SwitchAllNodes,
        &["Alt+D"],
        "Turn all nodes off or on",
        Some("With any node on, all go off. Else all go on."),
    ),
    same(
        Color,
        Action::Copy,
        "Copy the settings of the current node",
        None,
    ),
    same(
        Color,
        Action::Paste,
        "Paste node settings",
        Some("The current node takes the copied settings."),
    ),
    own(
        Color,
        Action::PreviousNode,
        &["Alt+Shift+;"],
        "Previous node",
        Some("The corrector before the current node. The first goes to the last."),
    ),
    own(
        Color,
        Action::NextNode,
        &["Alt+Shift+'"],
        "Next node",
        Some("The corrector after the current node. The last goes to the first."),
    ),
    own(
        Color,
        Action::ResetNodeGrade,
        &["Shift+Home"],
        "Reset the current node",
        None,
    ),
    own(
        Color,
        Action::ResetGradesKeepNodes,
        &["Ctrl+Shift+Home"],
        "Reset the grades and keep the nodes",
        None,
    ),
    own(
        Color,
        Action::ResetAllGrades,
        &["Ctrl+Home"],
        "Reset all grades and nodes",
        Some("One node at its usual values stays."),
    ),
    own(
        Color,
        Action::AddStaticKeyframe,
        &["Ctrl+]"],
        "Add a static keyframe",
        Some("On each corrector in All mode, or on the current node in Color mode."),
    ),
    own(
        Color,
        Action::AutoColor,
        &["Alt+Shift+C"],
        "Auto Color on the current node",
        Some("Balances the blacks and the whites from the frame at the playhead."),
    ),
    own(
        Color,
        Action::GrabStill,
        &["Ctrl+Alt+G"],
        "Grab a still",
        Some("The Gallery keeps the frame at the playhead and its grades."),
    ),
    own(
        Color,
        Action::ApplyGradeOneClipPrior,
        &["="],
        "Apply grade from one clip prior",
        Some("The clip at the playhead takes the grade of the clip before it."),
    ),
    own(
        Color,
        Action::ApplyGradeTwoClipsPrior,
        &["-"],
        "Apply grade from two clips prior",
        Some("The clip at the playhead takes the grade of the clip two places before it."),
    ),
    own(
        Color,
        Action::GradeVersionPrevious,
        &["Ctrl+B"],
        "Load the previous grade version",
        Some("The selected clips load the version before the one in use."),
    ),
    own(
        Color,
        Action::GradeVersionNext,
        &["Ctrl+N"],
        "Load the next grade version",
        Some("The selected clips load the version after the one in use."),
    ),
    own(
        Color,
        Action::GradeVersionAdd,
        &["Ctrl+Y"],
        "Add a grade version",
        Some("A copy of the version in use, on the selected clips."),
    ),
    own(
        Color,
        Action::GradeVersionDefault,
        &["Ctrl+U"],
        "Load the default grade version",
        Some("The selected clips use version 1 of the kind in use."),
    ),
    own(
        Color,
        Action::SaveMemoryA,
        &["Alt+1"],
        "Save memory A",
        None,
    ),
    own(
        Color,
        Action::SaveMemoryB,
        &["Alt+2"],
        "Save memory B",
        None,
    ),
    own(
        Color,
        Action::SaveMemoryC,
        &["Alt+3"],
        "Save memory C",
        None,
    ),
    own(
        Color,
        Action::SaveMemoryD,
        &["Alt+4"],
        "Save memory D",
        None,
    ),
    own(
        Color,
        Action::SaveMemoryE,
        &["Alt+5"],
        "Save memory E",
        None,
    ),
    own(
        Color,
        Action::SaveMemoryF,
        &["Alt+6"],
        "Save memory F",
        None,
    ),
    own(
        Color,
        Action::SaveMemoryG,
        &["Alt+7"],
        "Save memory G",
        None,
    ),
    own(
        Color,
        Action::SaveMemoryH,
        &["Alt+8"],
        "Save memory H",
        None,
    ),
    own(
        Color,
        Action::LoadMemoryA,
        &["Ctrl+1"],
        "Load memory A",
        None,
    ),
    own(
        Color,
        Action::LoadMemoryB,
        &["Ctrl+2"],
        "Load memory B",
        None,
    ),
    own(
        Color,
        Action::LoadMemoryC,
        &["Ctrl+3"],
        "Load memory C",
        None,
    ),
    own(
        Color,
        Action::LoadMemoryD,
        &["Ctrl+4"],
        "Load memory D",
        None,
    ),
    own(
        Color,
        Action::LoadMemoryE,
        &["Ctrl+5"],
        "Load memory E",
        None,
    ),
    own(
        Color,
        Action::LoadMemoryF,
        &["Ctrl+6"],
        "Load memory F",
        None,
    ),
    own(
        Color,
        Action::LoadMemoryG,
        &["Ctrl+7"],
        "Load memory G",
        None,
    ),
    own(
        Color,
        Action::LoadMemoryH,
        &["Ctrl+8"],
        "Load memory H",
        None,
    ),
    own(
        Color,
        Action::PreviewMemory,
        &["Alt+Shift+P"],
        "Preview memory",
        Some("Hold the current grade while auditioning memories and stills."),
    ),
    own(
        Color,
        Action::ImageWipe,
        &["Ctrl+W"],
        "Image wipe",
        Some("Toggle the Gallery still wipe in the Color viewer."),
    ),
    own(
        Color,
        Action::InvertWipe,
        &["Alt+W"],
        "Invert wipe",
        Some("Swap the two sides of the active Gallery wipe."),
    ),
    own(
        Color,
        Action::SplitScreen,
        &["Ctrl+Alt+W"],
        "Split screen",
        Some("Toggle split screen comparison in the Color viewer."),
    ),
    own(
        Color,
        Action::PreviousStill,
        &["Ctrl+Alt+B"],
        "Previous still",
        Some("Show the previous still in the Gallery wipe."),
    ),
    own(
        Color,
        Action::NextStill,
        &["Ctrl+Alt+N"],
        "Next still",
        Some("Show the next still in the Gallery wipe."),
    ),
    own(
        Color,
        Action::TrackForward,
        &["Ctrl+T"],
        "Track forward",
        Some("The current window follows the picture."),
    ),
    own(
        Color,
        Action::TrackReverse,
        &["Alt+T"],
        "Track in reverse",
        None,
    ),
    own(
        Color,
        Action::TrackStop,
        &["Ctrl+Alt+T"],
        "Stop the track",
        None,
    ),
    own(
        Color,
        Action::TrackOneForward,
        &["Alt+Right"],
        "Track one frame forward",
        None,
    ),
    own(
        Color,
        Action::TrackOneReverse,
        &["Alt+Left"],
        "Track one frame in reverse",
        None,
    ),
    own(
        Keyframes,
        Action::CopyKeyframes,
        &["Ctrl+C"],
        "Copy keyframes",
        Some(
            "Copies the selected keyframes in the Keyframes tab, the Keyframe Editor window or the keyframe tray. Keyframes and clips share one clipboard.",
        ),
    ),
    own(
        Keyframes,
        Action::CutKeyframes,
        &["Ctrl+X"],
        "Cut keyframes",
        Some("Copies the selected keyframes and removes them."),
    ),
    own(
        Keyframes,
        Action::PasteKeyframes,
        &["Ctrl+V"],
        "Paste keyframes",
        Some(
            "Pastes copied keyframes on the selected clips: the first at the playhead, the others at their distance.",
        ),
    ),
    own(
        Keyframes,
        Action::DeleteKeyframes,
        &["Delete", "Backspace", "Shift+Backspace"],
        "Delete keyframes",
        Some("Removes the selected keyframes."),
    ),
    own(App, Action::NewBin, &["Ctrl+Shift+N"], "New bin", None),
    own(App, Action::NewTimeline, &["Ctrl+N"], "New timeline", None),
    own(App, Action::Preferences, &["Ctrl+,"], "Preferences", None),
    own(
        App,
        Action::CommandPalette,
        &["Ctrl+Shift+P"],
        "Command palette",
        None,
    ),
    own(App, Action::Help, &["F1"], "Help", None),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_actions_sit_on_keyframes_panel_without_app_conflicts() {
        let b = Bindings::of(&Custom::new()).unwrap();
        assert!(b.conflicts().is_empty());
        assert_eq!(
            b.owner(Panel::Keyframes, "Ctrl+C".parse().unwrap()),
            Some(Action::CopyKeyframes)
        );
        assert_eq!(
            b.owner(Panel::Keyframes, "Ctrl+X".parse().unwrap()),
            Some(Action::CutKeyframes)
        );
        assert_eq!(
            b.owner(Panel::Keyframes, "Ctrl+V".parse().unwrap()),
            Some(Action::PasteKeyframes)
        );
        assert_eq!(
            b.owner(Panel::Keyframes, "Delete".parse().unwrap()),
            Some(Action::DeleteKeyframes)
        );
        assert_eq!(
            b.owner(Panel::Keyframes, "Backspace".parse().unwrap()),
            Some(Action::DeleteKeyframes)
        );
        assert_eq!(
            b.owner(Panel::Keyframes, "Shift+Backspace".parse().unwrap()),
            Some(Action::DeleteKeyframes)
        );
        assert_eq!(
            b.owner(Panel::App, "Ctrl+C".parse().unwrap()),
            Some(Action::Copy)
        );
        assert_eq!(
            b.owner(Panel::App, "Delete".parse().unwrap()),
            Some(Action::Delete)
        );
    }

    #[test]
    fn rebinding_copy_keyframes_leaves_app_copy_unchanged() {
        let b = Bindings::of(&Custom::new()).unwrap();
        let alt_c: Combo = "Alt+C".parse().unwrap();
        let ctrl_c: Combo = "Ctrl+C".parse().unwrap();
        let custom = b.set(Action::CopyKeyframes, &[alt_c]).unwrap();
        let updated = Bindings::of(&custom).unwrap();
        assert_eq!(
            updated.owner(Panel::Keyframes, alt_c),
            Some(Action::CopyKeyframes)
        );
        assert_eq!(updated.owner(Panel::Keyframes, ctrl_c), None);
        assert_eq!(updated.owner(Panel::App, ctrl_c), Some(Action::Copy));
    }

    #[test]
    fn key_file_round_trips_rebound_keyframe_actions() {
        let base = crate::key_sets::built_in()
            .into_iter()
            .find(|s| s.name == crate::key_sets::OWN)
            .unwrap();
        let mut custom = Custom::new();
        custom.insert(Action::CopyKeyframes, vec!["Alt+C".parse().unwrap()]);
        custom.insert(
            Action::DeleteKeyframes,
            vec!["Shift+Delete".parse().unwrap()],
        );
        let exported = crate::key_file::text(&custom, &base).unwrap();
        assert!(exported.contains("#vidcut copy_keyframes := Alt+C"));
        assert!(exported.contains("#vidcut delete_keyframes := Shift+Del"));
        let parsed = crate::key_file::parse(&exported, |_| Ok(Custom::new())).unwrap();
        assert_eq!(parsed.keys, custom);
    }

    #[test]
    fn track_auto_select_lock_mark_clip_and_gap_shortcuts_have_no_conflicts() {
        let b = Bindings::of(&Custom::new()).unwrap();
        assert!(b.conflicts().is_empty());
        for (combo, action) in [
            ("Alt+F1", Action::AutoSelectVideo1),
            ("Alt+F8", Action::AutoSelectVideo8),
            ("Alt+F9", Action::AutoSelectAllVideo),
            ("Ctrl+Alt+F1", Action::AutoSelectAudio1),
            ("Ctrl+Alt+F8", Action::AutoSelectAudio8),
            ("Ctrl+Alt+F9", Action::AutoSelectAllAudio),
            ("Alt+Shift+1", Action::LockVideo1),
            ("Alt+Shift+8", Action::LockVideo8),
            ("Alt+Shift+9", Action::LockAllVideo),
            ("Alt+Shift+F1", Action::LockAudio1),
            ("Alt+Shift+F8", Action::LockAudio8),
            ("Alt+Shift+F9", Action::LockAllAudio),
            ("X", Action::MarkClip),
            ("Ctrl+Alt+;", Action::PreviousGap),
            ("Ctrl+Alt+'", Action::NextGap),
        ] {
            assert_eq!(
                b.owner(Panel::App, combo.parse().unwrap()),
                Some(action),
                "{combo}"
            );
        }
    }

    #[test]
    fn built_in_key_sets_and_key_file_keep_new_edit_actions() {
        let sets = crate::key_sets::built_in();
        assert_eq!(sets.len(), 5);
        let base = sets
            .into_iter()
            .find(|s| s.name == crate::key_sets::OWN)
            .unwrap();
        let mut custom = Custom::new();
        custom.insert(Action::AutoSelectVideo1, vec!["Alt+F10".parse().unwrap()]);
        custom.insert(Action::LockAudio1, vec!["Alt+Shift+F10".parse().unwrap()]);
        custom.insert(Action::MarkClip, vec!["Shift+X".parse().unwrap()]);
        let exported = crate::key_file::text(&custom, &base).unwrap();
        assert!(exported.contains("#vidcut auto_select_video_1 := Alt+F10"));
        assert!(exported.contains("#vidcut lock_audio_1 := Alt+Shift+F10"));
        assert!(exported.contains("#vidcut mark_clip := Shift+X"));
        let parsed = crate::key_file::parse(&exported, |_| Ok(Custom::new())).unwrap();
        assert_eq!(parsed.keys, custom);
    }
}
