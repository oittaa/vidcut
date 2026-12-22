use std::fmt;

use serde::ser::{Impossible, Serialize, Serializer};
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
        println!("{}", vidcut_json::pretty_response_json(r));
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

fn print_mutation_header(method: &str, r: &Response) {
    if r.dry_run {
        println!(
            "dry run: {method} would make these changes (project stays at rev {})",
            r.rev
        );
    } else {
        println!("ok {method} (rev {})", r.rev);
    }
    for (label, ids) in [
        ("created", &r.changes.created),
        ("modified", &r.changes.modified),
        ("deleted", &r.changes.deleted),
    ] {
        if !ids.is_empty() {
            let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
            println!("  {label:<9}{}", ids.join(" "));
        }
    }
}

#[derive(Debug)]
struct NameErr;

impl fmt::Display for NameErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a scalar name")
    }
}

impl std::error::Error for NameErr {}

impl serde::ser::Error for NameErr {
    fn custom<T: fmt::Display>(_: T) -> Self {
        Self
    }
}

struct NameSer;

impl Serializer for NameSer {
    type Ok = String;
    type Error = NameErr;
    type SerializeSeq = Impossible<String, NameErr>;
    type SerializeTuple = Impossible<String, NameErr>;
    type SerializeTupleStruct = Impossible<String, NameErr>;
    type SerializeTupleVariant = Impossible<String, NameErr>;
    type SerializeMap = Impossible<String, NameErr>;
    type SerializeStruct = Impossible<String, NameErr>;
    type SerializeStructVariant = Impossible<String, NameErr>;

    fn serialize_bool(self, v: bool) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_i8(self, v: i8) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_i16(self, v: i16) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_i32(self, v: i32) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_i64(self, v: i64) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_u8(self, v: u8) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_u16(self, v: u16) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_u32(self, v: u32) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_u64(self, v: u64) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_f32(self, v: f32) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_f64(self, v: f64) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_char(self, v: char) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_str(self, v: &str) -> Result<String, NameErr> {
        Ok(v.to_string())
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<String, NameErr> {
        Err(NameErr)
    }
    fn serialize_none(self) -> Result<String, NameErr> {
        Ok(String::new())
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<String, NameErr> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<String, NameErr> {
        Ok(String::new())
    }
    fn serialize_unit_struct(self, name: &'static str) -> Result<String, NameErr> {
        Ok(name.to_string())
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<String, NameErr> {
        Ok(variant.to_string())
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<String, NameErr> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: &T,
    ) -> Result<String, NameErr> {
        Ok(variant.to_string())
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, NameErr> {
        Err(NameErr)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, NameErr> {
        Err(NameErr)
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, NameErr> {
        Err(NameErr)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, NameErr> {
        Err(NameErr)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, NameErr> {
        Err(NameErr)
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Self::SerializeStruct, NameErr> {
        Err(NameErr)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, NameErr> {
        Err(NameErr)
    }
}

pub fn value_name<T: Serialize>(v: &T) -> String {
    v.serialize(NameSer).unwrap_or_default()
}

fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub(super) fn rate(text: &str) -> String {
    text.parse::<vidcut_project::time::Rational>()
        .map_or_else(|_| text.to_string(), |r| r.decimal())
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
