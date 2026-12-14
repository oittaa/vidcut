use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use vidcut_project::model::MediaTags;

use crate::sound_header::{be32, boxes, child, moov};

const IXML_MOST: u64 = 1 << 20;

const BMD_DETAIL_KEYS: [&str; 5] = [
    "com.blackmagic-design.camera.cameraType",
    "com.blackmagic-design.camera.dayNight",
    "com.blackmagic-design.camera.environment",
    "com.blackmagic-design.camera.lensType",
    "com.blackmagic-design.camera.projectName",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileTags {
    pub media: MediaTags,
    pub details: BTreeMap<String, String>,
}

pub(crate) fn read(path: &Path, format: &str) -> FileTags {
    if is_mov_family(format) {
        return File::open(path)
            .ok()
            .and_then(|mut file| moov(&mut file))
            .map(|data| parse_moov(&data))
            .unwrap_or_default();
    }
    if format == "wav" {
        return File::open(path)
            .ok()
            .and_then(|mut file| wav_ixml(&mut file))
            .map(|xml| parse_ixml(&xml))
            .unwrap_or_default();
    }
    FileTags::default()
}

fn is_mov_family(format: &str) -> bool {
    format.starts_with("mov,")
        || matches!(
            format,
            "mov" | "mp4" | "m4a" | "3gp" | "3g2" | "mj2" | "braw" | "Blackmagic RAW"
        )
}

fn parse_moov(data: &[u8]) -> FileTags {
    let Some(meta) = child(data, b"meta") else {
        return FileTags::default();
    };
    let body = if child(meta, b"hdlr").is_some() {
        meta
    } else if meta.len() >= 12 && meta[0] == 0 && child(&meta[4..], b"hdlr").is_some() {
        &meta[4..]
    } else {
        return FileTags::default();
    };
    let Some(hdlr) = child(body, b"hdlr") else {
        return FileTags::default();
    };
    if hdlr.get(8..12) != Some(b"mdta".as_slice()) {
        return FileTags::default();
    }
    let Some(keys_box) = child(body, b"keys") else {
        return FileTags::default();
    };
    let Some(ilst) = child(body, b"ilst") else {
        return FileTags::default();
    };
    let keys = parse_keys(keys_box);
    let mut raw: BTreeMap<&str, String> = BTreeMap::new();
    for (kind, item) in boxes(ilst) {
        let Ok(bytes) = <[u8; 4]>::try_from(kind) else {
            continue;
        };
        let index = u32::from_be_bytes(bytes) as usize;
        let Some(&(is_mdta, key)) = index.checked_sub(1).and_then(|i| keys.get(i)) else {
            continue;
        };
        if !is_mdta || key.is_empty() {
            continue;
        }
        let Some(data) = child(item, b"data") else {
            continue;
        };
        let Some(value) = decode_data(data) else {
            continue;
        };
        raw.entry(key).or_insert(value);
    }
    map_mdta(&raw)
}

fn parse_keys(data: &[u8]) -> Vec<(bool, &str)> {
    let Some(count) = be32(data, 4) else {
        return Vec::new();
    };
    let Some(mut rest) = data.get(8..) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity((count as usize).min(rest.len() / 8));
    for _ in 0..count {
        let Some(size) = be32(rest, 0).and_then(|n| usize::try_from(n).ok()) else {
            break;
        };
        if size < 8 || size > rest.len() {
            break;
        }
        let is_mdta = &rest[4..8] == b"mdta";
        let name = std::str::from_utf8(&rest[8..size]).unwrap_or("");
        out.push((is_mdta, name));
        rest = &rest[size..];
    }
    out
}

fn decode_data(data: &[u8]) -> Option<String> {
    let kind = be32(data, 0)? & 0x00FF_FFFF;
    let payload = data.get(8..)?;
    let raw = match kind {
        0 | 1 => std::str::from_utf8(payload).ok()?.to_string(),
        2 => {
            if !payload.len().is_multiple_of(2) {
                return None;
            }
            let words: Vec<u16> = payload
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| u16::from_be_bytes(b))
                .collect();
            String::from_utf16(&words).ok()?
        }
        21 | 65 | 66 | 67 => match payload.len() {
            1 => i8::from_be_bytes([payload[0]]).to_string(),
            2 => i16::from_be_bytes(payload.try_into().ok()?).to_string(),
            4 => i32::from_be_bytes(payload.try_into().ok()?).to_string(),
            8 => i64::from_be_bytes(payload.try_into().ok()?).to_string(),
            _ => return None,
        },
        22 | 75 | 76 | 77 => match payload.len() {
            1 => payload[0].to_string(),
            2 => u16::from_be_bytes(payload.try_into().ok()?).to_string(),
            4 => u32::from_be_bytes(payload.try_into().ok()?).to_string(),
            8 => u64::from_be_bytes(payload.try_into().ok()?).to_string(),
            _ => return None,
        },
        23 if payload.len() == 4 => f32::from_be_bytes(payload.try_into().ok()?).to_string(),
        24 if payload.len() == 8 => f64::from_be_bytes(payload.try_into().ok()?).to_string(),
        _ => return None,
    };
    let clean = raw.trim_end_matches('\0').trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

fn map_mdta(raw: &BTreeMap<&str, String>) -> FileTags {
    let mut out = FileTags::default();
    if let Some(v) = raw.get("com.arri.camera.CameraIndex") {
        out.media.camera = Some(v.clone());
        out.details.insert("Camera #".into(), v.clone());
        out.details
            .insert("Camera Manufacturer".into(), "ARRI".into());
    } else if let Some(v) = raw.get("com.apple.proapps.cameraName") {
        out.media.camera = Some(v.clone());
        out.details.insert("Camera #".into(), v.clone());
    }
    if let Some(v) = raw.get("com.apple.proapps.cameraID") {
        out.details.insert("Camera ID".into(), v.clone());
    }
    if let Some(v) = raw.get("com.apple.proapps.angle") {
        out.details.insert("Angle".into(), v.clone());
    }
    if let Some(v) = raw.get("com.apple.proapps.reel") {
        out.media.reel = Some(v.clone());
        out.details.insert("Reel Number".into(), v.clone());
    } else if let Some(v) = raw.get("com.apple.quicktime.reel") {
        out.media.reel = Some(v.clone());
        out.details.insert("Reel Number".into(), v.clone());
    }
    if let Some(v) = raw.get("com.apple.proapps.scene") {
        out.media.scene = Some(v.clone());
        out.details.insert("Scene".into(), v.clone());
    }
    if let Some(v) = raw.get("com.apple.proapps.shot") {
        out.media.take = Some(v.clone());
        out.details.insert("Take".into(), v.clone());
    }
    if let Some(v) = raw.get("com.apple.proapps.clipID") {
        out.details.insert("Clip Number".into(), v.clone());
    }
    for key in ["com.apple.quicktime.make", "com.apple.quicktime.model"] {
        if let Some(v) = raw.get(key) {
            out.details.insert(key.into(), v.clone());
        }
    }
    if let Some(v) = raw.get("com.apple.quicktime.comment") {
        out.details
            .insert("com.apple.quicktime.comment".into(), v.clone());
        out.media.comment = Some(v.clone());
        out.details.insert("Comments".into(), v.clone());
    }
    if let Some(v) = raw.get("com.apple.quicktime.description") {
        out.details
            .insert("com.apple.quicktime.description".into(), v.clone());
        if out.media.comment.is_none() {
            out.media.comment = Some(v.clone());
            out.details.insert("Comments".into(), v.clone());
        }
    }
    for key in BMD_DETAIL_KEYS {
        if let Some(v) = raw.get(key) {
            out.details.insert(key.into(), v.clone());
        }
    }
    out
}

fn wav_ixml(file: &mut File) -> Option<String> {
    let mut head = [0u8; 12];
    file.read_exact(&mut head).ok()?;
    let riff = matches!(&head[..4], b"RIFF" | b"RF64" | b"BW64");
    if !riff || &head[8..12] != b"WAVE" {
        return None;
    }
    let mut data_size_64: Option<u64> = None;
    let mut table: Vec<([u8; 4], u64)> = Vec::new();
    loop {
        let mut chunk = [0u8; 8];
        file.read_exact(&mut chunk).ok()?;
        let id: [u8; 4] = chunk[..4].try_into().ok()?;
        let raw_size = u32::from_le_bytes(chunk[4..8].try_into().ok()?);
        let size = if raw_size == u32::MAX {
            if &id == b"data" {
                data_size_64?
            } else {
                table.iter().find(|(k, _)| k == &id).map(|(_, s)| *s)?
            }
        } else {
            u64::from(raw_size)
        };
        if &id == b"ds64" && (28..=IXML_MOST).contains(&size) {
            let mut buf = vec![0u8; size as usize];
            file.read_exact(&mut buf).ok()?;
            data_size_64 = Some(u64::from_le_bytes(buf[8..16].try_into().ok()?));
            let entries = u32::from_le_bytes(buf[24..28].try_into().ok()?) as usize;
            let mut pos = 28;
            for _ in 0..entries {
                if pos + 12 > buf.len() {
                    break;
                }
                let key: [u8; 4] = buf[pos..pos + 4].try_into().ok()?;
                let val = u64::from_le_bytes(buf[pos + 4..pos + 12].try_into().ok()?);
                table.push((key, val));
                pos += 12;
            }
            if size & 1 == 1 {
                file.seek(SeekFrom::Current(1)).ok()?;
            }
            continue;
        }
        if &id == b"iXML" {
            if size > IXML_MOST {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            file.read_exact(&mut buf).ok()?;
            while buf.last() == Some(&0) {
                buf.pop();
            }
            return String::from_utf8(buf).ok();
        }
        let step = i64::try_from(size.checked_add(size & 1)?).ok()?;
        file.seek(SeekFrom::Current(step)).ok()?;
    }
}

fn parse_ixml(xml: &str) -> FileTags {
    let mut out = FileTags::default();
    let mut stack: Vec<String> = Vec::new();
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    let bytes = xml.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if xml[i..].starts_with("<!--") {
                if let Some(end) = xml[i + 4..].find("-->") {
                    i += 4 + end + 3;
                    continue;
                }
                break;
            }
            if xml[i..].starts_with("<?") {
                if let Some(end) = xml[i + 2..].find("?>") {
                    i += 2 + end + 2;
                    continue;
                }
                break;
            }
            let Some(rel_end) = xml[i + 1..].find('>') else {
                break;
            };
            let raw_tag = xml[i + 1..i + 1 + rel_end].trim();
            i += rel_end + 2;
            if let Some(closing) = raw_tag.strip_prefix('/') {
                let name = closing.trim().to_ascii_uppercase();
                if let Some(pos) = stack.iter().rposition(|t| t == &name) {
                    stack.truncate(pos);
                }
            } else if !raw_tag.ends_with('/') {
                let name = raw_tag
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_uppercase();
                if !name.is_empty() {
                    stack.push(name);
                }
            }
        } else {
            let next = xml[i..].find('<').map_or(bytes.len(), |n| i + n);
            let text = unescape_xml(&xml[i..next]);
            let clean = text.trim();
            if !clean.is_empty() {
                let target = match stack.as_slice() {
                    [tag] => Some(tag.as_str()),
                    [root, tag] if root == "BWFXML" => Some(tag.as_str()),
                    _ => None,
                };
                if let Some(tag) = target {
                    values
                        .entry(tag.to_string())
                        .or_insert_with(|| clean.to_string());
                }
            }
            i = next;
        }
    }
    if let Some(v) = values.get("SCENE") {
        out.media.scene = Some(v.clone());
        out.details.insert("Scene".into(), v.clone());
    }
    if let Some(v) = values.get("TAKE") {
        out.media.take = Some(v.clone());
        out.details.insert("Take".into(), v.clone());
    }
    if let Some(v) = values.get("TAPE") {
        out.media.reel = Some(v.clone());
        out.details.insert("Sound Roll #".into(), v.clone());
    }
    if let Some(v) = values.get("PROJECT") {
        out.details.insert("Production Name".into(), v.clone());
    }
    if let Some(v) = values.get("NOTE") {
        out.media.comment = Some(v.clone());
        out.details.insert("Comments".into(), v.clone());
    }
    out
}

fn unescape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        let Some(semi) = rest.find(';') else {
            out.push('&');
            break;
        };
        let entity = &rest[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            s if s.starts_with("#x") || s.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&s[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    out.push(ch);
                }
            }
            s if s.starts_with('#') => {
                if let Some(ch) = s[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            other => {
                out.push('&');
                out.push_str(other);
                out.push(';');
            }
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_of(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn mdta_meta(iso: bool, entries: &[(&str, &str)]) -> Vec<u8> {
        let mut hdlr = vec![0u8; 25];
        hdlr[8..12].copy_from_slice(b"mdta");
        let mut keys = Vec::new();
        keys.extend_from_slice(&0u32.to_be_bytes());
        keys.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        let mut ilst = Vec::new();
        for (i, (k, v)) in entries.iter().enumerate() {
            keys.extend_from_slice(&((8 + k.len()) as u32).to_be_bytes());
            keys.extend_from_slice(b"mdta");
            keys.extend_from_slice(k.as_bytes());
            let mut data = Vec::new();
            data.extend_from_slice(&1u32.to_be_bytes());
            data.extend_from_slice(&0u32.to_be_bytes());
            data.extend_from_slice(v.as_bytes());
            let idx = (i as u32 + 1).to_be_bytes();
            ilst.extend_from_slice(&box_of(&idx, &box_of(b"data", &data)));
        }
        let mut body = Vec::new();
        if iso {
            body.extend_from_slice(&0u32.to_be_bytes());
        }
        body.extend_from_slice(&box_of(b"hdlr", &hdlr));
        body.extend_from_slice(&box_of(b"keys", &keys));
        body.extend_from_slice(&box_of(b"ilst", &ilst));
        box_of(b"meta", &body)
    }

    #[test]
    fn reads_classic_qtff_moov_meta_camera_and_proapps_tags() {
        let moov = mdta_meta(
            false,
            &[
                ("com.apple.proapps.cameraName", "A"),
                ("com.apple.proapps.cameraID", "CAM-01"),
                ("com.apple.proapps.angle", "Wide"),
                ("com.apple.proapps.reel", "R001"),
                ("com.apple.proapps.scene", "14B"),
                ("com.apple.proapps.shot", "5"),
                ("com.apple.proapps.take", "99"),
                ("com.apple.proapps.clipID", "C012"),
                ("com.apple.quicktime.comment", "Best take"),
                ("com.apple.quicktime.description", "Fallback"),
                ("com.blackmagic-design.camera.lensType", "35mm"),
            ],
        );
        let parsed = parse_moov(&moov);
        assert_eq!(parsed.media.camera.as_deref(), Some("A"));
        assert_eq!(parsed.media.reel.as_deref(), Some("R001"));
        assert_eq!(parsed.media.scene.as_deref(), Some("14B"));
        assert_eq!(parsed.media.take.as_deref(), Some("5"));
        assert_eq!(parsed.media.comment.as_deref(), Some("Best take"));
        assert_eq!(
            parsed.details.get("Camera #").map(String::as_str),
            Some("A")
        );
        assert_eq!(
            parsed.details.get("Camera ID").map(String::as_str),
            Some("CAM-01")
        );
        assert_eq!(
            parsed.details.get("Angle").map(String::as_str),
            Some("Wide")
        );
        assert_eq!(
            parsed.details.get("Reel Number").map(String::as_str),
            Some("R001")
        );
        assert_eq!(
            parsed.details.get("Clip Number").map(String::as_str),
            Some("C012")
        );
        assert_eq!(
            parsed
                .details
                .get("com.blackmagic-design.camera.lensType")
                .map(String::as_str),
            Some("35mm")
        );
    }

    #[test]
    fn reads_iso_fullbox_moov_meta_with_arri_camera_index_priority() {
        let moov = mdta_meta(
            true,
            &[
                ("com.apple.proapps.cameraName", "A"),
                ("com.arri.camera.CameraIndex", "B"),
            ],
        );
        let parsed = parse_moov(&moov);
        assert_eq!(parsed.media.camera.as_deref(), Some("B"));
        assert_eq!(
            parsed.details.get("Camera #").map(String::as_str),
            Some("B")
        );
        assert_eq!(
            parsed
                .details
                .get("Camera Manufacturer")
                .map(String::as_str),
            Some("ARRI")
        );
    }

    #[test]
    fn ignores_udta_meta_and_unmapped_camera_keys() {
        let udta_only = box_of(
            b"udta",
            &mdta_meta(true, &[("com.apple.proapps.cameraName", "X")]),
        );
        assert_eq!(parse_moov(&udta_only), FileTags::default());
        let unmapped = mdta_meta(
            true,
            &[
                ("com.apple.quicktime.camera.identifier", "Q1"),
                ("com.apple.proapps.cameraID", "ID1"),
                ("com.blackmagic-design.camera.cameraNumber", "7"),
                ("com.blackmagic-design.camera.cameraName", "Cam7"),
                ("com.blackmagic-design.camera.cameraID", "B7"),
                ("com.blackmagic-design.camera.cameraIndex", "I7"),
            ],
        );
        let parsed = parse_moov(&unmapped);
        assert_eq!(parsed.media.camera, None);
        assert_eq!(parsed.details.get("Camera #"), None);
        assert_eq!(
            parsed.details.get("Camera ID").map(String::as_str),
            Some("ID1")
        );
    }

    #[test]
    fn reads_wav_ixml_chunk_and_unescapes_entities() {
        let xml = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
            "<BWFXML><SCENE>12A</SCENE><TAKE>3</TAKE><TAPE>SR01</TAPE>",
            "<PROJECT>Film &amp; Cut</PROJECT><NOTE>Good &quot;take&quot;</NOTE></BWFXML>"
        );
        let mut wav = Vec::new();
        let body_len = 4 + 8 + xml.len() + (xml.len() & 1);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(body_len as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"iXML");
        wav.extend_from_slice(&(xml.len() as u32).to_le_bytes());
        wav.extend_from_slice(xml.as_bytes());
        if xml.len() & 1 == 1 {
            wav.push(0);
        }
        let path =
            std::env::temp_dir().join(format!("vidcut-ixml-test-{}.wav", std::process::id()));
        std::fs::write(&path, &wav).unwrap();
        let parsed = read(&path, "wav");
        let _ = std::fs::remove_file(&path);
        assert_eq!(parsed.media.scene.as_deref(), Some("12A"));
        assert_eq!(parsed.media.take.as_deref(), Some("3"));
        assert_eq!(parsed.media.reel.as_deref(), Some("SR01"));
        assert_eq!(parsed.media.comment.as_deref(), Some("Good \"take\""));
        assert_eq!(
            parsed.details.get("Sound Roll #").map(String::as_str),
            Some("SR01")
        );
        assert_eq!(
            parsed.details.get("Production Name").map(String::as_str),
            Some("Film & Cut")
        );
    }
}
