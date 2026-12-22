use vidcut_project::lookup::motion::PathOption;
use vidcut_project::model::{CompositeMode, Ease};

pub(crate) fn ease_label(e: Ease) -> &'static str {
    match e {
        Ease::Linear => "Linear",
        Ease::EaseIn => "Ease In",
        Ease::EaseOut => "Ease Out",
        Ease::EaseInOut => "Ease In and Out",
    }
}

pub(crate) fn mode_label(m: CompositeMode) -> &'static str {
    use CompositeMode as M;
    match m {
        M::Normal => "Normal",
        M::Add => "Add",
        M::Subtract => "Subtract",
        M::Difference => "Difference",
        M::Multiply => "Multiply",
        M::Screen => "Screen",
        M::Overlay => "Overlay",
        M::Hardlight => "Hardlight",
        M::Softlight => "Softlight",
        M::Darken => "Darken",
        M::Lighten => "Lighten",
        M::ColorDodge => "Color Dodge",
        M::ColorBurn => "Color Burn",
        M::Exclusion => "Exclusion",
        M::Hue => "Hue",
        M::Saturation => "Saturation",
        M::Color => "Color",
        M::Luminosity => "Luminosity",
        M::Divide => "Divide",
        M::LinearDodge => "Linear Dodge",
        M::LinearBurn => "Linear Burn",
        M::LinearLight => "Linear Light",
        M::VividLight => "Vivid Light",
        M::PinLight => "Pin Light",
        M::HardMix => "Hard Mix",
        M::LighterColor => "Lighter Color",
        M::DarkerColor => "Darker Color",
        M::Foreground => "Foreground",
        M::Alpha => "Alpha",
        M::InvertedAlpha => "Inverted Alpha",
        M::Lum => "Lum",
        M::InvertedLum => "Inverted Lum",
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum LeftTab {
    #[default]
    Pool,
    SyncBin,
    Transitions,
    Titles,
    Effects,
    Inspector,
    Keyframes,
    Hidden,
}

pub(crate) fn path_option_label(o: &PathOption) -> String {
    let base = format!("{} - {} - {}", o.clip_name, o.node, o.pattern_name);
    match o.has_path {
        true => base,
        false => format!("{base} (Empty)"),
    }
}

pub(crate) fn tab_after_click(open: LeftTab, clicked: LeftTab) -> LeftTab {
    if open == LeftTab::Pool && clicked == LeftTab::Pool {
        LeftTab::Hidden
    } else {
        clicked
    }
}
