pub mod omarchy;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use vidcut_system::dirs;

use serde::{Deserialize, Serialize};
use vidcut_base::{Error, Result};

pub const DEFAULT: &str = "classic";

const BUILT_IN: &[(&str, &str)] = &[
    ("starship", include_str!("../themes/starship.toml")),
    ("neon", include_str!("../themes/neon.toml")),
    ("cybertruck", include_str!("../themes/cybertruck.toml")),
    ("midnight", include_str!("../themes/midnight.toml")),
    ("studio", include_str!("../themes/studio.toml")),
    ("native", include_str!("../themes/native.toml")),
    ("omarchy", include_str!("../themes/omarchy.toml")),
    ("native-dark", include_str!("../themes/native-dark.toml")),
    ("native-light", include_str!("../themes/native-light.toml")),
    ("classic", include_str!("../themes/classic.toml")),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub title: String,
    pub light: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors_from: Option<ColorsFrom>,
    pub colors: Colors,
    pub shape: Shape,
    pub fonts: Fonts,
    pub decoration: Decoration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorsFrom {
    Omarchy,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colors<C = Rgba> {
    pub background: C,
    pub panel: C,
    pub panel_dark: C,
    pub track: C,
    pub track_target: C,
    pub panel_target: C,
    pub text: C,
    pub text_dim: C,
    pub accent: C,
    pub playhead: C,
    pub clip: C,
    pub clip_disabled: C,
    pub offline: C,
    pub audio: C,
    pub waveform: C,
    pub waveform_low: C,
    pub waveform_mid: C,
    pub waveform_high: C,
    pub generator: C,
    pub adjustment: C,
    pub compound: C,
    pub marked: C,
    pub error: C,
    pub ok: C,
    pub selection: C,
    pub selected_text: C,
    pub field: C,
    pub faint: C,
    pub line: C,
    pub button: C,
    pub button_line: C,
    pub button_hovered: C,
    pub button_pressed: C,
    pub shadow: C,
}

impl<C> Colors<C> {
    pub fn map<D>(self, f: impl Fn(C) -> D) -> Colors<D> {
        Colors {
            background: f(self.background),
            panel: f(self.panel),
            panel_dark: f(self.panel_dark),
            track: f(self.track),
            track_target: f(self.track_target),
            panel_target: f(self.panel_target),
            text: f(self.text),
            text_dim: f(self.text_dim),
            accent: f(self.accent),
            playhead: f(self.playhead),
            clip: f(self.clip),
            clip_disabled: f(self.clip_disabled),
            offline: f(self.offline),
            audio: f(self.audio),
            waveform: f(self.waveform),
            waveform_low: f(self.waveform_low),
            waveform_mid: f(self.waveform_mid),
            waveform_high: f(self.waveform_high),
            generator: f(self.generator),
            adjustment: f(self.adjustment),
            compound: f(self.compound),
            marked: f(self.marked),
            error: f(self.error),
            ok: f(self.ok),
            selection: f(self.selection),
            selected_text: f(self.selected_text),
            field: f(self.field),
            faint: f(self.faint),
            line: f(self.line),
            button: f(self.button),
            button_line: f(self.button_line),
            button_hovered: f(self.button_hovered),
            button_pressed: f(self.button_pressed),
            shadow: f(self.shadow),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    pub corners: u8,
    pub windows: u8,
    pub menus: u8,
    pub panels: u8,
    pub clips: u8,
    pub gap: i8,
    pub padding: i8,
    pub bar_padding: [i8; 2],
    pub spacing: [f32; 2],
    pub button_padding: [f32; 2],
    pub button_height: f32,
    pub buttons: Buttons,
    pub panel_border: bool,
    pub shadow: [u8; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Buttons {
    Filled,
    Outlined,
    Flat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fonts {
    pub ui: Vec<String>,
    pub mono: Vec<String>,
    pub size: f32,
    pub small: f32,
    pub heading: f32,
    pub mono_size: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decoration {
    pub style: Style,
    #[serde(default)]
    pub cut: f32,
    #[serde(default)]
    pub color: Rgba,
    #[serde(default)]
    pub color2: Rgba,
    #[serde(default)]
    pub top: Rgba,
    #[serde(default)]
    pub bottom: Rgba,
    #[serde(default)]
    pub edge: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    None,
    Glow,
    Hud,
    Steel,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub(crate) const BLACK: Self = Self::rgb(0, 0, 0);
    pub(crate) const WHITE: Self = Self::rgb(255, 255, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self([r, g, b, 255])
    }

    pub(crate) const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self([r, g, b, a])
    }

    fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if !matches!(digits.len(), 6 | 8) || !digits.is_ascii() {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
        let a = if digits.len() == 8 { byte(6)? } else { 255 };
        Some(Self([byte(0)?, byte(2)?, byte(4)?, a]))
    }

    fn mix(self, b: Self, t: f32) -> Self {
        let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
        Self::rgb(
            m(self.0[0], b.0[0]),
            m(self.0[1], b.0[1]),
            m(self.0[2], b.0[2]),
        )
    }
}

impl std::fmt::Display for Rgba {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [r, g, b, a] = self.0;
        write!(f, "#{r:02X}{g:02X}{b:02X}")?;
        if a == 255 {
            Ok(())
        } else {
            write!(f, "{a:02X}")
        }
    }
}

impl Serialize for Rgba {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "{text:?} is no color: write it as #RRGGBB or #RRGGBBAA"
            ))
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub light: bool,
    pub accent: Accent,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Accent {
    pub base: Rgba,
    pub light: Rgba,
    pub dark: Rgba,
}

impl Accent {
    pub fn from_base(base: Rgba) -> Self {
        Self {
            base,
            light: base.mix(Rgba::WHITE, 0.45),
            dark: base.mix(Rgba::BLACK, 0.15),
        }
    }
}

impl Look {
    pub const USUAL: Self = Self {
        light: false,
        accent: Accent {
            base: Rgba::rgb(0, 120, 212),
            light: Rgba::rgb(76, 194, 255),
            dark: Rgba::rgb(0, 103, 192),
        },
    };
}
pub fn dir() -> PathBuf {
    dirs::config().join("themes")
}

fn user_path(name: &str) -> PathBuf {
    dir().join(format!("{name}.toml"))
}

fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(Error::usage(format!(
            "theme name {name:?}: use letters, digits, '-', '_' and '.'"
        )))
    }
}

pub fn default_theme() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| builtin(DEFAULT, &Look::USUAL).expect("the default theme loads"))
}

pub fn colors_from(name: &str, look: &Look) -> Option<ColorsFrom> {
    written(name, look).ok()?.colors_from
}

pub fn load(name: &str, look: &Look) -> Result<Theme> {
    let mut theme = written(name, look)?;
    if theme.colors_from == Some(ColorsFrom::Omarchy) {
        omarchy::apply(&mut theme)?;
    }
    Ok(theme)
}

fn written(name: &str, look: &Look) -> Result<Theme> {
    check_name(name)?;
    let path = user_path(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            parse(&text, name, look).map_err(|e| Error::usage(format!("{}: {e}", path.display())))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => builtin(name, look),
        Err(e) => Err(Error::usage(format!("{}: {e}", path.display()))),
    }
}

fn builtin(name: &str, look: &Look) -> Result<Theme> {
    let Some((_, text)) = BUILT_IN.iter().find(|(n, _)| *n == name) else {
        return Err(Error::usage(format!(
            "there is no theme called {name:?}. `vidcut preferences get` lists them"
        )));
    };
    parse(text, name, look).map_err(|e| Error::internal(format!("theme {name}: {e}")))
}

fn parse(text: &str, name: &str, look: &Look) -> std::result::Result<Theme, String> {
    let mut table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    match table.remove("light_mode") {
        Some(toml::Value::Table(light)) if look.light => merge(&mut table, light),
        Some(toml::Value::Table(_)) | None => {}
        Some(_) => return Err("`light_mode` is a table of keys".into()),
    }
    table
        .entry("title")
        .or_insert_with(|| toml::Value::String(name.into()));
    system_colors(&mut table, look);
    toml::Value::Table(table)
        .try_into()
        .map_err(|e: toml::de::Error| {
            format!("{e}\nA theme file needs every key: start from a copy of a built-in one.")
        })
}

fn system_colors(theme: &mut toml::Table, look: &Look) {
    for group in ["colors", "decoration"] {
        let Some(toml::Value::Table(colors)) = theme.get_mut(group) else {
            continue;
        };
        for (_, value) in colors.iter_mut() {
            let color = match value.as_str() {
                Some("system") => look.accent.base,
                Some("system-light") => look.accent.light,
                Some("system-dark") => look.accent.dark,
                _ => continue,
            };
            *value = toml::Value::String(color.to_string());
        }
    }
}

fn merge(base: &mut toml::Table, over: toml::Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub name: String,
    pub title: String,
    pub path: Option<PathBuf>,
    pub error: Option<String>,
}

pub fn list(look: &Look) -> Vec<Listed> {
    let mut names: Vec<String> = BUILT_IN.iter().map(|(n, _)| n.to_string()).collect();
    let mut user: Vec<String> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .filter(|n| check_name(n).is_ok() && !names.contains(n))
        .collect();
    user.sort();
    names.extend(user);
    names
        .into_iter()
        .map(|name| {
            let path = user_path(&name);
            let path = path.exists().then_some(path);
            match load(&name, look) {
                Ok(t) => Listed {
                    name,
                    title: t.title,
                    path,
                    error: None,
                },
                Err(e) => Listed {
                    title: name.clone(),
                    name,
                    path,
                    error: Some(e.message),
                },
            }
        })
        .collect()
}

pub fn is_file(value: &str) -> bool {
    value.ends_with(".toml") || value.contains(['/', '\\'])
}

pub fn import(path: &Path, look: &Look, dry_run: bool) -> Result<String> {
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    check_name(&name)?;
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    parse(&text, &name, look).map_err(|e| Error::usage(format!("{}: {e}", path.display())))?;
    let to = user_path(&name);
    if !dry_run && std::fs::canonicalize(path).ok() != std::fs::canonicalize(&to).ok() {
        std::fs::create_dir_all(dir())
            .and_then(|()| vidcut_system::temp::write(&to, text.as_bytes()))
            .map_err(|e| Error::internal(format!("{}: {e}", to.display())))?;
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: Look = Look::USUAL;
    const LIGHT: Look = Look {
        light: true,
        ..Look::USUAL
    };

    fn text(name: &str) -> &'static str {
        BUILT_IN.iter().find(|(n, _)| *n == name).unwrap().1
    }

    #[test]
    fn colors_are_written_in_hex() {
        assert_eq!(Rgba::parse("#FF2EC4"), Some(Rgba::rgb(255, 46, 196)));
    }

    #[test]
    fn hex_colors_take_an_opacity() {
        assert_eq!(Rgba::parse("#00789640"), Some(Rgba::new(0, 120, 150, 64)));
    }

    #[test]
    fn a_color_without_its_hash_is_none() {
        assert_eq!(Rgba::parse("FF2EC4"), None);
    }

    #[test]
    fn every_built_in_theme_loads_in_dark_and_light_mode() {
        let failed: Vec<String> = BUILT_IN
            .iter()
            .flat_map(|(name, _)| [builtin(name, &DARK), builtin(name, &LIGHT)])
            .filter_map(|t| t.err().map(|e| e.message))
            .collect();
        assert_eq!(failed, Vec::<String>::new());
    }

    #[test]
    fn a_theme_file_without_every_key_fails() {
        assert!(parse("title = \"Mine\"\n", "mine", &DARK).is_err());
    }

    #[test]
    fn a_misspelled_key_fails() {
        let misspelled = text("neon").replace("accent =", "accnet =");
        assert!(parse(&misspelled, "mine", &DARK).is_err());
    }

    #[test]
    fn a_system_color_is_the_computers_accent() {
        let look = Look {
            accent: Accent::from_base(Rgba::rgb(200, 30, 90)),
            ..DARK
        };
        let t = parse(text("native"), "native", &look).unwrap();
        assert_eq!(t.colors.accent, look.accent.light);
    }

    #[test]
    fn native_takes_its_light_mode_keys_in_light_mode() {
        let t = parse(text("native"), "native", &LIGHT).unwrap();
        assert_eq!(
            (t.light, t.colors.panel),
            (true, Rgba::rgb(0xFA, 0xFA, 0xFA))
        );
    }

    #[test]
    fn the_omarchy_theme_takes_its_colors_from_omarchy() {
        assert_eq!(
            builtin("omarchy", &DARK).unwrap().colors_from,
            Some(ColorsFrom::Omarchy)
        );
    }

    #[test]
    fn native_leaves_its_light_mode_keys_in_dark_mode() {
        let t = parse(text("native"), "native", &DARK).unwrap();
        assert_eq!(
            (t.light, t.colors.panel),
            (false, Rgba::rgb(0x28, 0x28, 0x28))
        );
    }

    #[test]
    fn an_accents_shades_mix_toward_white_and_black() {
        let a = Accent::from_base(Rgba::rgb(100, 0, 200));
        assert_eq!(
            (a.light, a.dark),
            (Rgba::rgb(170, 115, 225), Rgba::rgb(85, 0, 170))
        );
    }
}
