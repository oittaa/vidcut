use serde_json::Value;

use vidcut_commands::{Answer, Response};

mod color;
mod edit;
mod export;
mod media;
mod picture;
mod project;
mod sound;
mod subtitles;
mod timeline;
mod window;

pub fn print(method: &str, r: &Response, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&vidcut_json::response_to_public_json(r))
                .unwrap_or_default()
        );
        return;
    }
    match &r.result {
        Answer::Color(c) => color::print(method, r, c),
        Answer::Edit(e) => edit::print(method, r, e),
        Answer::Export(e) => export::print(method, r, e),
        Answer::Media(m) => media::print(method, r, m),
        Answer::Picture(p) => picture::print(method, r, p),
        Answer::Sound(s) => sound::print(r, s),
        Answer::Subtitles(sub) => subtitles::print(r, sub),
        Answer::Timeline(tl) => timeline::print(method, r, tl),
        Answer::Project(proj) => project::print(method, r, proj),
        Answer::Window(win) => window::print(method, r, win),
    }
}

fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub(super) fn rate(v: &Value) -> String {
    let text = v.as_str().unwrap_or_default();
    text.parse::<vidcut_project::time::Rational>()
        .map_or_else(|_| text.to_string(), |r| r.decimal())
}

pub(super) fn flatten(prefix: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(&key, v, out);
            }
        }
        v => out.push(format!("{prefix} = {v}")),
    }
}

pub(super) fn number(v: f64) -> String {
    match v.fract() == 0.0 && v.abs() < 1e15 {
        true => format!("{}", v as i64),
        false => v.to_string(),
    }
}

pub(super) fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "kB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1000.0 && unit < UNITS.len() - 1 {
        v /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} bytes")
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}
