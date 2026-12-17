use crate::time::Rational;

mod audio;
mod clip;
mod clip_table;
mod comp;
mod copied;
mod edits;
mod effects;
mod files;
mod ids;
mod keys;
pub use edits::*;
pub use files::Files;
mod gallery;
mod grade;
mod key_owner;
mod media;
mod media_pool;
mod pages;
mod picture;
mod project;
mod qualifier;
mod sequence;
mod sheet;
mod source;
mod subtitles;
mod text_modifiers;
mod titles;
mod track;
mod track_transitions;
mod tracks;
mod transitions;

pub use audio::*;
pub use clip::*;
pub(crate) use clip_table::ClipMut;
pub use clip_table::{Changed, ClipNo, Inside, OnRow, Placed, RowNo};
pub use comp::*;
pub use copied::{Copied, CopiedNode};
pub use effects::*;
pub use gallery::*;
pub use grade::*;
pub use ids::{
    AlbumId, BusId, ChangedId, ClipId, ColorGroupId, CueId, FIRST_BUS, FIRST_VCA, KeyHolder,
    MarkerId, MediaId, PoolItemId, RenderJobId, StillId, Strip, StripId, SubtitleSlot,
    SubtitleTrackId, SyncGroupId, TimelineId, TrackId, TrackOrBus, TrackOrVca, TrackOrVcaId,
    TrackSlot, TransitionId, VCAS_MOST, VcaId, is_not_found,
};
pub use key_owner::{KeyOwner, KeyTimes};
pub use keys::{CopiedKey, EffectParam, KeyParam, KeyValue};
pub use media::*;
pub use media_pool::{MediaNo, MediaPool};
pub use picture::*;
pub use project::*;
pub use qualifier::*;
pub use sheet::*;
pub use source::ClipSource;
pub use subtitles::*;
pub use text_modifiers::*;
pub use titles::*;
pub use track::*;
pub use track_transitions::Transitions;
pub use tracks::{
    ClipAt, Clips, Edited, Head, NamedTrack, Order, RowAt, RowMut, Spot, TrackMut, TrackView,
    Tracks,
};
pub use transitions::*;

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn on() -> bool {
    true
}

fn is_on(v: &bool) -> bool {
    *v
}

fn white() -> [u8; 3] {
    WHITE
}

fn is_white(c: &[u8; 3]) -> bool {
    *c == WHITE
}

mod hex_rgb {
    pub(crate) fn serialize<S: serde::Serializer>(c: &[u8; 3], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::hex(*c))
    }

    pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[u8; 3], D::Error> {
        let text = <String as serde::Deserialize>::deserialize(d)?;
        crate::cue_text::rgb(&text).ok_or_else(|| serde::de::Error::custom("a color is #rrggbb"))
    }
}

pub(crate) fn is_zero_pair(p: &[f64; 2]) -> bool {
    *p == [0.0, 0.0]
}

fn middle_pair() -> [f64; 2] {
    Picture::MIDDLE
}

fn is_middle_pair(p: &[f64; 2]) -> bool {
    *p == Picture::MIDDLE
}

fn mask_size() -> [f64; 2] {
    EffectMask::SIZE
}

fn is_mask_size(p: &[f64; 2]) -> bool {
    *p == EffectMask::SIZE
}

fn mask_soft() -> f64 {
    EffectMask::SOFT
}

fn is_mask_soft(s: &f64) -> bool {
    *s == EffectMask::SOFT
}

fn is_zero_frames(n: &i64) -> bool {
    *n == 0
}

fn is_zero_u8(n: &u8) -> bool {
    *n == 0
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

fn is_zero_i64(n: &i64) -> bool {
    *n == 0
}

pub fn is_zero_f64(n: &f64) -> bool {
    *n == 0.0
}

pub(crate) fn frames_at(secs: f64, rate: Rational) -> i64 {
    (secs * rate.as_f64() + 0.05).floor().max(0.0) as i64
}

pub(crate) fn clip_secs(media: &Media) -> f64 {
    media.subclip.map_or_else(
        || file_secs(media),
        |s| s.rate.frames_to_secs(s.end - s.start),
    )
}

fn file_secs(media: &Media) -> f64 {
    match (&media.info.video, media.info.audio.first()) {
        (Some(v), _) if v.still => media.still_secs.unwrap_or_default(),
        (Some(v), _) => v.duration,
        (None, Some(a)) => a.duration,
        (None, None) => 0.0,
    }
}

pub(crate) fn float_bits(v: f64) -> u64 {
    (v + 0.0).to_bits()
}

fn floats_bits(v: Option<f64>) -> Option<u64> {
    v.map(float_bits)
}

fn pair_bits(v: Option<[f64; 2]>) -> Option<[u64; 2]> {
    v.map(|[a, b]| [float_bits(a), float_bits(b)])
}

#[cfg(test)]
mod tests;
