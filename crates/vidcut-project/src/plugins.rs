use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{AudioPlugin, PluginFormat};

pub const CATEGORIES: [&str; 14] = [
    "Channel",
    "Delay",
    "Dynamics",
    "EQ",
    "Harmonic",
    "Instruments",
    "Metering",
    "Modulation",
    "Noise Reduction",
    "Pitch",
    "Reverb",
    "Surround",
    "Tools",
    "Other",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginStatus {
    Enabled,
    Disabled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginParamInfo {
    pub id: u32,
    pub name: String,
    pub units: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub step_count: u32,
    pub read_only: bool,
    pub bypass: bool,
    pub display: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub format: PluginFormat,
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub category: String,
    pub version: String,
    pub path: PathBuf,
    pub has_editor: bool,
    pub parameters: Vec<PluginParamInfo>,
}

impl PluginInfo {
    pub fn category_name(&self) -> &'static str {
        normalize_category(&self.category)
    }

    pub fn effective_category<'a>(&'a self, overrides: &'a BTreeMap<String, String>) -> &'a str {
        overrides
            .get(&self.id)
            .map(String::as_str)
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| self.category_name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedPlugin {
    pub format: PluginFormat,
    pub path: PathBuf,
    pub name: String,
    pub error: String,
    pub mtime_secs: u64,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScannedFile {
    pub format: PluginFormat,
    pub path: PathBuf,
    pub mtime_secs: u64,
    pub size: u64,
    pub plugins: Vec<PluginInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginCatalog {
    pub scanned: Vec<ScannedFile>,
    pub plugins: Vec<PluginInfo>,
    pub failed: Vec<FailedPlugin>,
}

impl PluginCatalog {
    pub fn cache_path() -> PathBuf {
        crate::dirs::cache().join("audio-plugins.json")
    }

    pub fn load() -> Self {
        let path = Self::cache_path();
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::cache_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::temp::write(&path, text.as_bytes())
    }

    pub fn find(&self, format: PluginFormat, id: &str) -> Option<&PluginInfo> {
        self.plugins
            .iter()
            .find(|p| p.format == format && p.id.eq_ignore_ascii_case(id))
    }

    pub fn find_by_query(&self, query: &str, format: Option<PluginFormat>) -> Option<&PluginInfo> {
        let q = query.trim();
        let matching = |p: &&PluginInfo| format.is_none_or(|f| p.format == f);
        self.plugins
            .iter()
            .filter(matching)
            .find(|p| p.id.eq_ignore_ascii_case(q))
            .or_else(|| {
                self.plugins
                    .iter()
                    .filter(matching)
                    .find(|p| p.name.eq_ignore_ascii_case(q))
            })
    }

    pub fn status(&self, id: &str, disabled: &[String]) -> PluginStatus {
        if disabled.iter().any(|d| d.eq_ignore_ascii_case(id)) {
            PluginStatus::Disabled
        } else {
            PluginStatus::Enabled
        }
    }

    pub fn enabled_plugins(&self, disabled: &[String]) -> Vec<&PluginInfo> {
        self.plugins
            .iter()
            .filter(|p| !disabled.iter().any(|d| d.eq_ignore_ascii_case(&p.id)))
            .collect()
    }
}

pub fn default_paths(format: PluginFormat) -> Vec<PathBuf> {
    match format {
        PluginFormat::Vst3 => default_vst3_paths(),
        PluginFormat::Clap => default_clap_paths(),
        PluginFormat::Au => Vec::new(),
    }
}

fn default_vst3_paths() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        let common = std::env::var_os("COMMONPROGRAMFILES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Common Files"));
        out.push(common.join("VST3"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            out.push(
                PathBuf::from(local)
                    .join("Programs")
                    .join("Common")
                    .join("VST3"),
            );
        }
        out
    }
    #[cfg(target_os = "macos")]
    {
        vec![
            PathBuf::from("/Library/Audio/Plug-Ins/VST3"),
            crate::dirs::home()
                .join("Library")
                .join("Audio")
                .join("Plug-Ins")
                .join("VST3"),
        ]
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        vec![
            PathBuf::from("/usr/lib/vst3"),
            PathBuf::from("/usr/local/lib/vst3"),
            crate::dirs::home().join(".vst3"),
        ]
    }
}

fn default_clap_paths() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut out = Vec::new();
        let common = std::env::var_os("COMMONPROGRAMFILES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\Common Files"));
        out.push(common.join("CLAP"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            out.push(
                PathBuf::from(local)
                    .join("Programs")
                    .join("Common")
                    .join("CLAP"),
            );
        }
        out
    }
    #[cfg(target_os = "macos")]
    {
        vec![
            PathBuf::from("/Library/Audio/Plug-Ins/CLAP"),
            crate::dirs::home()
                .join("Library")
                .join("Audio")
                .join("Plug-Ins")
                .join("CLAP"),
        ]
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        vec![
            PathBuf::from("/usr/lib/clap"),
            PathBuf::from("/usr/local/lib/clap"),
            crate::dirs::home().join(".clap"),
        ]
    }
}

pub fn normalize_category(raw: &str) -> &'static str {
    let lower = raw.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let has = |word: &str| tokens.contains(&word);
    let has_prefix = |prefix: &str| tokens.iter().any(|t| t.starts_with(prefix));
    if has("eq") || has("equalizer") || has("equaliser") || has("filter") {
        "EQ"
    } else if has("dynamics")
        || has_prefix("compress")
        || has_prefix("limit")
        || has("gate")
        || has("expander")
        || has("deess")
        || has("deesser")
        || lower.contains("de-ess")
    {
        "Dynamics"
    } else if has("reverb") {
        "Reverb"
    } else if has("delay") || has("echo") {
        "Delay"
    } else if has("restoration") || has("noise") || has("denoise") || has("denoiser") {
        "Noise Reduction"
    } else if has("modulation")
        || has("chorus")
        || has("flanger")
        || has("phaser")
        || has("tremolo")
    {
        "Modulation"
    } else if has("pitch") || has("shifter") {
        "Pitch"
    } else if has("distortion") || has("harmonic") || has_prefix("saturat") || has("overdrive") {
        "Harmonic"
    } else if has("analyzer") || has("analyser") || has_prefix("meter") {
        "Metering"
    } else if has("spatial") || has("surround") || has("pan") || has("panner") {
        "Surround"
    } else if has("instrument") || has_prefix("synth") {
        "Instruments"
    } else if has("channel") {
        "Channel"
    } else if has("tool") || has("tools") || has("utility") {
        "Tools"
    } else {
        "Other"
    }
}

pub fn problem(plugin: &AudioPlugin) -> Option<String> {
    if plugin.id.trim().is_empty() {
        return Some("an audio plugin needs an id".into());
    }
    for (&param, &value) in &plugin.params {
        if !value.is_finite() {
            return Some(format!("parameter {param} must be finite"));
        }
    }
    if let Some(state) = &plugin.state
        && decode_base64(state).is_none()
    {
        return Some("plugin state is not valid base64".into());
    }
    None
}

pub fn tuid_to_canonical_hex(raw: &[u8; 16], com_compatible: bool) -> String {
    let bytes = if com_compatible {
        [
            raw[3], raw[2], raw[1], raw[0], raw[5], raw[4], raw[7], raw[6], raw[8], raw[9],
            raw[10], raw[11], raw[12], raw[13], raw[14], raw[15],
        ]
    } else {
        *raw
    };
    let mut out = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

pub fn canonical_hex_to_tuid(hex: &str, com_compatible: bool) -> Option<[u8; 16]> {
    let hex = hex.trim();
    if hex.len() != 32 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for (i, slot) in bytes.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(if com_compatible {
        [
            bytes[3], bytes[2], bytes[1], bytes[0], bytes[5], bytes[4], bytes[7], bytes[6],
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15],
        ]
    } else {
        bytes
    })
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode_base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64[((n >> 18) & 63) as usize] as char);
        out.push(B64[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let bytes: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let chunks = bytes.as_chunks::<4>().0;
    let last = chunks.len() - 1;
    let mut out = Vec::with_capacity(chunks.len() * 3);
    for (i, chunk) in chunks.iter().enumerate() {
        let a = b64_val(chunk[0])?;
        let b = b64_val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] == b'=' {
            if chunk[3] != b'=' || i != last {
                return None;
            }
            continue;
        }
        let c = b64_val(chunk[2])?;
        out.push((b << 4) | (c >> 2));
        if chunk[3] == b'=' {
            if i != last {
                return None;
            }
            continue;
        }
        let d = b64_val(chunk[3])?;
        out.push((c << 6) | d);
    }
    Some(out)
}

pub fn file_stamp(path: &Path) -> (u64, u64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    (mtime, meta.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encodes_and_decodes_fixed_bytes() {
        assert_eq!(encode_base64(b"vidcut"), "dmlkY3V0");
        assert_eq!(encode_base64(b"a"), "YQ==");
        assert_eq!(encode_base64(b"ab"), "YWI=");
        assert_eq!(decode_base64("dmlkY3V0"), Some(b"vidcut".to_vec()));
        assert_eq!(decode_base64("YQ=="), Some(b"a".to_vec()));
        assert_eq!(decode_base64("YWI="), Some(b"ab".to_vec()));
        assert_eq!(decode_base64("not!valid"), None);
        assert_eq!(decode_base64("YQ==YQ=="), None);
        assert_eq!(decode_base64("YWI=YWI="), None);
    }

    #[test]
    fn com_tuid_round_trips_to_canonical_hex() {
        let canonical = "ABCDEF019182FAEB4D616E754232626D";
        let com = canonical_hex_to_tuid(canonical, true).expect("valid");
        assert_eq!(
            com,
            [
                0x01, 0xEF, 0xCD, 0xAB, 0x82, 0x91, 0xEB, 0xFA, 0x4D, 0x61, 0x6E, 0x75, 0x42, 0x32,
                0x62, 0x6D
            ]
        );
        assert_eq!(tuid_to_canonical_hex(&com, true), canonical);
    }

    #[test]
    fn unix_tuid_round_trips_unchanged() {
        let canonical = "ABCDEF019182FAEB4D616E754232626D";
        let raw = canonical_hex_to_tuid(canonical, false).expect("valid");
        assert_eq!(raw[0..4], [0xAB, 0xCD, 0xEF, 0x01]);
        assert_eq!(tuid_to_canonical_hex(&raw, false), canonical);
    }

    #[test]
    fn normalize_category_maps_subcategories() {
        assert_eq!(normalize_category("Fx|Dynamics"), "Dynamics");
        assert_eq!(normalize_category("Fx|EQ"), "EQ");
        assert_eq!(normalize_category("Fx|Restoration"), "Noise Reduction");
        assert_eq!(normalize_category("Fx|Reverb"), "Reverb");
        assert_eq!(normalize_category("expander"), "Dynamics");
        assert_eq!(normalize_category("frequency-shifter"), "Pitch");
        assert_eq!(normalize_category("Fx"), "Other");
    }

    #[test]
    fn problem_rejects_empty_id_and_bad_state() {
        let mut p = AudioPlugin::new(PluginFormat::Vst3, "", "Test");
        assert!(problem(&p).is_some());
        p.id = "ABCDEF019182FAEB4D616E754232626D".into();
        assert_eq!(problem(&p), None);
        p.state = Some("bad!".into());
        assert!(problem(&p).is_some());
    }
}
