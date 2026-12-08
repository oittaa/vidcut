use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::*;

/// A modifier attached to the Styled Text of a `text_plus` node. Modifiers run
/// in list order: text generators (`comp_name`, `time_code`, `text_timer`) and
/// `text_scramble` produce the displayed string, while `follower` and
/// `character_level_styling` override properties on individual characters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TextModifier {
    /// Overrides text, transform and shading properties on selected character
    /// ranges.
    CharacterLevelStyling(Box<CharacterLevelStyling>),
    /// Replaces the text with the clip or composition name.
    CompName,
    /// Animates text, transform and shading properties per character with a
    /// timed delay across the string.
    Follower(Box<FollowerModifier>),
    /// Replaces characters in the text with random characters from a
    /// substitute set while keeping length.
    TextScramble(TextScrambleModifier),
    /// Generates a countdown, count-up timer, or formatted clock string.
    TextTimer(TextTimerModifier),
    /// Generates a formatted timecode or frame counter from the composition
    /// frame.
    TimeCode(TimeCodeModifier),
}

/// Per-character style overrides on a `text_plus` node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CharacterLevelStyling {
    /// Non-overlapping character style spans in ascending order of `start`.
    /// Overlapping edits merge so modified attributes overwrite earlier ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<CharacterStyle>,
    /// Keyframed style snapshots on composition frames, held until the next
    /// keyframe. Left out when static.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub style_keys: Vec<CharacterStyleKey>,
}

/// One keyframed snapshot of character styles on a composition frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CharacterStyleKey {
    /// Frame of the composition.
    pub frame: i64,
    /// Active character styles from this frame until the next keyframe.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<CharacterStyle>,
}

/// Style overrides applied to the half-open 0-based character range
/// `[start, end)`, counting spaces and newlines. Any field left out inherits
/// the base `text_plus` value; any field set replaces it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CharacterStyle {
    /// First 0-based Unicode character index (inclusive).
    pub start: usize,
    /// End 0-based Unicode character index (exclusive); must exceed `start`.
    pub end: usize,
    /// Font family override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    /// Font style or face override, such as `Regular` or `Italic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Character size override, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Tracking override after each character in the range, from -1000000 to
    /// 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    /// Draws an underline under characters in this range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    /// Draws a strikeout line through characters in this range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikeout: Option<bool>,
    /// Per-character position offset `[x, y]` in units of S × W, y up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// Per-character depth offset away from the viewer in units of S × W.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_z: Option<f64>,
    /// Per-character transform overrides replacing fields of `character`.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub transform: TextTransform,
    /// Per-element shading overrides for elements 1 to 8.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shading: Vec<CharacterShading>,
}

/// Per-character overrides for one shading element (1 to 8). Any field left
/// out inherits the base shading element value; any field set replaces it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CharacterShading {
    /// Shading element number, from 1 to 8.
    pub element: u8,
    /// Overrides whether the shading element draws on these characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Overrides what the shading element draws.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<Appearance>,
    /// Overrides `[r, g, b]`, each from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
    /// Overrides opacity, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// Overrides outline thickness, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// Overrides whether an outline keeps only its outer half.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_only: Option<bool>,
    /// Overrides outline corner join style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_style: Option<JoinStyle>,
    /// Overrides border level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_level: Option<BorderLevel>,
    /// Overrides border horizontal extension, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extend_horizontal: Option<f64>,
    /// Overrides border vertical extension, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extend_vertical: Option<f64>,
    /// Overrides border corner rounding, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<f64>,
    /// Overrides horizontal softness, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_x: Option<f64>,
    /// Overrides vertical softness, from 0 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_y: Option<f64>,
    /// Overrides softness glow, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_glow: Option<f64>,
    /// Overrides softness blend, from 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_blend: Option<f64>,
    /// Overrides whether softness blurs image fill colors with alpha.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softness_on_fill: Option<bool>,
    /// Overrides shading offset `[x, y]` in units of S × W, y up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
    /// Overrides shading depth offset in units of S × W.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_z: Option<f64>,
    /// Overrides element draw priority, from -1000000 to 1000000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<f64>,
    /// Overrides shading element transform fields.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub transform: TextTransform,
    /// Overrides gradient or image mapping angle in degrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_angle: Option<f64>,
    /// Overrides gradient or image mapping size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_size: Option<f64>,
    /// Overrides gradient or image mapping aspect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapping_aspect: Option<f64>,
}

/// Which characters a `follower` modifier affects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FollowerRange {
    /// All characters in the text.
    #[default]
    All,
    /// Inclusive range from `first_character` to `last_character`.
    Range,
}

/// Order in which characters receive staggered delays in a `follower` modifier.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FollowerOrder {
    /// Follows reading direction (left to right for LTR, right to left for RTL).
    #[default]
    Automatic,
    /// First character to last character.
    LeftToRight,
    /// Last character to first character.
    RightToLeft,
    /// Center characters first, progressing outward to both ends.
    InsideOut,
    /// Outer end characters first, progressing inward to the center.
    OutsideIn,
    /// Random permutation of evenly spaced steps across the range.
    RandomOneByOne,
    /// Continuous random delay per character within the total span.
    CompletelyRandom,
    /// Explicit delay per character index from `manual_delays`.
    ManualCurve,
}

/// How `delay` scales across characters in a `follower` modifier.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FollowerDelayType {
    /// Zero delay on all characters.
    None,
    /// `delay` frames between each adjacent character step.
    #[default]
    BetweenEach,
    /// `delay` frames spread from the first to the last character.
    BetweenFirstAndLast,
}

/// Delays keyframed text, transform and shading curves per character. Only
/// animated properties (those with entries in `keys`) take effect, replacing
/// the base `text_plus` values at `frame - delay_i`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FollowerModifier {
    /// Which characters are affected. Usual: `all`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<FollowerRange>,
    /// First 0-based character index when `range` is `range`. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_character: Option<u32>,
    /// Last 0-based character index (inclusive) when `range` is `range`.
    /// Usual: 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_character: Option<u32>,
    /// Order of character delays. Usual: `automatic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<FollowerOrder>,
    /// How `delay` is distributed across characters. Usual: `between_each`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_type: Option<FollowerDelayType>,
    /// Delay in frames, from -1000000 to 1000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<f64>,
    /// Per-character frame delays when `order` is `manual_curve`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual_delays: Vec<f64>,
    /// Animated size value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Animated tracking value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracking: Option<f64>,
    /// Animated line spacing value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
    /// Animated vertical anchor value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_anchor: Option<f64>,
    /// Animated horizontal anchor value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizontal_anchor: Option<f64>,
    /// Animated word spacing value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_spacing: Option<f64>,
    /// Animated character position offset `[x, y]` in units of S × W, y up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_offset: Option<[f64; 2]>,
    /// Animated character depth offset in units of S × W.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character_offset_z: Option<f64>,
    /// Animated character transform values.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub character: TextTransform,
    /// Animated word transform values.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub word: TextTransform,
    /// Animated line transform values.
    #[serde(default, skip_serializing_if = "TextTransform::is_usual")]
    pub line: TextTransform,
    /// Shading elements (1 to 8) carrying animated shading curves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shading: Vec<ShadingElement>,
    /// Keyframes for this follower's text and transform values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
}

/// Replaces characters in the upstream text with random substitute characters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextScrambleModifier {
    /// Scramble fraction from 0 (none) to 1 (all), typed up to 1000000.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub randomness: Option<f64>,
    /// On, the scramble changes on each frame. Off, it holds steady across
    /// frames. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub animate_on_time: bool,
    /// On, changing `randomness` reseeds the scramble. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub animate_on_randomness: bool,
    /// On, spaces and tabs stay unchanged; newlines are always kept. Usual:
    /// on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub keep_spaces: bool,
    /// Substitute character pool. Left out, ASCII letters and digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub substitute_chars: Option<String>,
    /// Keyframes for `randomness`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<EffectKeys>,
}

impl Default for TextScrambleModifier {
    fn default() -> Self {
        Self {
            randomness: None,
            animate_on_time: true,
            animate_on_randomness: true,
            keep_spaces: true,
            substitute_chars: None,
            keys: Vec::new(),
        }
    }
}

/// Counting mode of a `text_timer` modifier.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextTimerMode {
    /// Counts down from the start time and stops at 00:00:00.
    #[default]
    CountDown,
    /// Counts up from the start time.
    Timer,
    /// Formats a calendar date and wall-clock time.
    Clock,
}

/// Generates a countdown, count-up timer, or clock string.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextTimerModifier {
    /// Counting mode. Usual: `count_down`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<TextTimerMode>,
    /// Shows the weekday name (`Sun` to `Sat`) in `clock` mode. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub day: bool,
    /// Shows the two-digit day of the month in `clock` mode. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub days: bool,
    /// Shows the three-letter month name in `clock` mode. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub month: bool,
    /// Shows the four-digit year in `clock` mode. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub year: bool,
    /// Shows the hours field. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub hrs: bool,
    /// Shows the minutes field. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub mins: bool,
    /// Shows the seconds field. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub secs: bool,
    /// On, uses 24-hour clock format; off, uses 12-hour AM/PM format. Usual:
    /// on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub hour_24: bool,
    /// Starting hours (0 to 23). Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_hrs: Option<u32>,
    /// Starting minutes (0 to 59). Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_mins: Option<u32>,
    /// Starting seconds (0 to 59). Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_secs: Option<u32>,
    /// Composition frame where elapsed time begins, from -1000000 to 1000000.
    /// Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_frame: Option<i64>,
    /// Fixed Unix timestamp in seconds for `clock` mode at `start_frame`. Left
    /// out, uses current UTC time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock_epoch: Option<i64>,
}

impl Default for TextTimerModifier {
    fn default() -> Self {
        Self {
            mode: None,
            day: false,
            days: false,
            month: false,
            year: false,
            hrs: true,
            mins: true,
            secs: true,
            hour_24: true,
            start_hrs: None,
            start_mins: None,
            start_secs: None,
            start_frame: None,
            clock_epoch: None,
        }
    }
}

/// Generates a timecode or frame counter from the composition frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimeCodeModifier {
    /// Shows hours. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub hrs: bool,
    /// Shows minutes. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub mins: bool,
    /// Shows seconds. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub secs: bool,
    /// Shows frames. Usual: on.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub frms: bool,
    /// Appends `*` on odd half-frames. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flds: bool,
    /// Frame offset added to the composition frame, from -1000000 to
    /// 1000000000. Usual: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_offset: Option<f64>,
    /// Frames per second for timecode counting, from 1 to 1000. Usual: 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    /// Minimum digits when showing only frames, from 1 to 8. Usual: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_digits: Option<u32>,
    /// Skips frames 00 and 01 on non-10th minutes at 29.97/30 fps, keeping
    /// `:` separators. Usual: off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_frame: bool,
}

impl Default for TimeCodeModifier {
    fn default() -> Self {
        Self {
            hrs: true,
            mins: true,
            secs: true,
            frms: true,
            flds: false,
            start_offset: None,
            fps: None,
            pad_digits: None,
            drop_frame: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResolvedChar {
    pub font: Option<String>,
    pub style: Option<String>,
    pub size: Option<f64>,
    pub tracking: Option<f64>,
    pub line_spacing: Option<f64>,
    pub word_spacing: Option<f64>,
    pub vertical_anchor: Option<f64>,
    pub horizontal_anchor: Option<f64>,
    pub underline: bool,
    pub strikeout: bool,
    pub offset: Option<[f64; 2]>,
    pub offset_z: Option<f64>,
    pub character: TextTransform,
    pub word: TextTransform,
    pub line: TextTransform,
    pub shading: Vec<CharacterShading>,
}
