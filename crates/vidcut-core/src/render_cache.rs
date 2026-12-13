use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::lru::ByBytes;
use crate::model::{
    AlphaMode, ClipCache, CompositeMode, Effect, Grade, Media, MediaFile, Project, RenderCache,
    Retime, Upscale, Upscaler,
};
use crate::preferences::{CacheCodec, ProxyCodec, RenderCachePrefs};
use crate::render::{CacheFrames, Image, MatteFile, Placed, RenderPlan, Shape, VideoPiece};

pub type Key = [u8; 16];

pub const KEYS: &str = "keys";
pub const MADE: &str = "made";
pub const MARKS: &str = "marks";

pub const FILE: &str = "mkv";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    On,
    Effect,
    Media,
    Speed,
    Retime(Retime),
    AiRetime(Retime),
    Upscale(Upscaler),
    Transition,
    Opacity,
    Composite,
    Drops,
}

impl Reason {
    pub fn title(self) -> &'static str {
        match self {
            Self::On => "Render Cache On",
            Self::Effect => "Render Cache Effect",
            Self::Media => "Slow Media",
            Self::Speed => "Speed Change",
            Self::Retime(_) => "Retime Process",
            Self::AiRetime(_) => "AI Retime Process",
            Self::Upscale(_) => "AI Upscale",
            Self::Transition => "Transition",
            Self::Opacity => "Opacity",
            Self::Composite => "Composite Mode",
            Self::Drops => "Drops Frames",
        }
    }

    fn clip(self) -> bool {
        matches!(
            self,
            Self::On
                | Self::Effect
                | Self::Media
                | Self::Speed
                | Self::Retime(_)
                | Self::AiRetime(_)
                | Self::Upscale(_)
        )
    }

    fn user(self, prefs: &RenderCachePrefs) -> bool {
        match self {
            Self::On | Self::Effect => true,
            Self::Transition => prefs.transitions,
            Self::Opacity | Self::Composite => prefs.composites,
            Self::AiRetime(_) | Self::Upscale(_) => prefs.ai,
            Self::Media | Self::Speed | Self::Retime(_) | Self::Drops => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Look {
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub longest: Option<u32>,
}

impl Look {
    pub fn of(project: &Project, proxies: (u32, ProxyCodec), chosen: CacheCodec) -> Self {
        let s = &project.flat_settings();
        let (width, height) = match s.use_proxies {
            true => crate::model::proxy_size(s.width, s.height, proxies.0),
            false => (s.width, s.height),
        };
        let codec = match (chosen, s.use_proxies) {
            (CacheCodec::Auto, true) => format!("proxy {}", serde_json::json!(proxies.1)),
            (CacheCodec::Auto, false) => "auto".to_string(),
            (c, _) => serde_json::json!(c).to_string(),
        };
        Self {
            width,
            height,
            codec,
            longest: s.use_proxies.then_some(proxies.0),
        }
    }
}

pub struct Setup<'a> {
    pub mode: RenderCache,
    pub prefs: &'a RenderCachePrefs,
    pub project: &'a Project,
    pub slow: &'a dyn Fn(&str) -> bool,
    pub upscaled: &'a Upscaled,
    pub look: &'a Look,
}

pub type Upscaled = dyn Fn(Shape, (u32, u32), &[Placed], Upscale) -> Option<(u32, u32)>;

impl Setup<'_> {
    fn kept(&self, r: &Reason) -> bool {
        match self.mode {
            RenderCache::Off => false,
            RenderCache::Smart => true,
            RenderCache::User => r.user(self.prefs),
        }
    }

    pub fn reasons(&self, piece: &VideoPiece) -> Vec<Reason> {
        let mut out = reasons(piece, self.slow, self.mode == RenderCache::User);
        out.retain(|r| self.kept(r));
        out
    }

    fn levels(&self, piece: &VideoPiece) -> (bool, Vec<bool>) {
        let user = self.mode == RenderCache::User;
        let mut whole = false;
        let clips = piece
            .layers()
            .iter()
            .zip(layered(piece, self.slow, user))
            .map(|((layer, _), found)| {
                let mut clip = false;
                let single = lone(layer) && (self.opaque(layer) || self.keeps_alpha(layer));
                let own = single
                    && !matches!(
                        layer,
                        VideoPiece::Source {
                            cache: ClipCache::Off,
                            ..
                        }
                    );
                for r in found.iter().filter(|r| self.kept(r)) {
                    let here = match r {
                        Reason::Effect => single,
                        _ => own,
                    };
                    match r.clip() && here {
                        true => clip = true,
                        false => whole = true,
                    }
                }
                clip
            })
            .collect();
        (whole, clips)
    }

    fn opaque(&self, layer: &VideoPiece) -> bool {
        let VideoPiece::Source { media, .. } = layer else {
            return false;
        };
        self.project.media(media).is_some_and(Media::opaque)
    }

    fn keeps_alpha(&self, layer: &VideoPiece) -> bool {
        let alpha = matches!(
            self.prefs.codec,
            CacheCodec::Float16 | CacheCodec::Prores4444 | CacheCodec::Prores4444Xq
        );
        let holds = !matches!(
            layer,
            VideoPiece::Source {
                alpha_mode: AlphaMode::Premultiplied,
                ..
            }
        );
        alpha && holds && !placing(layer)
    }

    fn sized(&self, layer: &VideoPiece) -> Option<(u32, u32)> {
        let VideoPiece::Source {
            media,
            upscale,
            placed,
            ..
        } = layer
        else {
            return None;
        };
        let v = self.project.media(media)?.info.video.as_ref()?;
        let (w, h) = v.display_size();
        let out = (self.look.width, self.look.height);
        if placing(layer) {
            return Some(out);
        }
        let (size, shape) = match self.look.longest {
            Some(l) => {
                let size = crate::model::proxy_size(w, h, l);
                let shape = Shape {
                    size,
                    sar: (1, 1),
                    rotation: 0,
                };
                (size, shape)
            }
            None => {
                let shape = Shape {
                    size: (v.width, v.height),
                    sar: (v.sar[0], v.sar[1]),
                    rotation: v.rotation,
                };
                ((w, h), shape)
            }
        };
        Some((self.upscaled)(shape, out, placed, *upscale).unwrap_or(size))
    }

    fn shape(&self, layer: &VideoPiece) -> Option<Shape> {
        let VideoPiece::Source { media, placed, .. } = layer else {
            return None;
        };
        if !placing(layer) || placed.is_empty() {
            return None;
        }
        let v = self.project.media(media)?.info.video.as_ref()?;
        Some(Shape {
            size: (v.width, v.height),
            sar: (v.sar[0], v.sar[1]),
            rotation: v.rotation,
        })
    }

    fn name(&self, media: &str, path: &Path) -> String {
        self.project
            .media(media)
            .and_then(|m| m.fingerprint.clone())
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    }

    fn fonts_stamp(&self) -> String {
        let fonts = self.project.fonts();
        let named = fonts
            .iter()
            .map(|f| format!("{}|{}|{}", f.path.display(), f.size, f.mtime_ns));
        named.collect::<Vec<_>>().join(";")
    }

    fn with_fonts(&self, base: String) -> String {
        let fonts = self.fonts_stamp();
        if fonts.is_empty() {
            base
        } else {
            format!("{base}|fonts:{fonts}")
        }
    }

    fn stem(&self, plan: &RenderPlan) -> String {
        let base = format!(
            "{}x{}|{}|{:?}|{:?}|{}|{}",
            self.look.width,
            self.look.height,
            plan.fps,
            plan.colors,
            plan.resize_filter,
            self.look.codec,
            env!("CARGO_PKG_VERSION")
        );
        self.with_fonts(base)
    }

    fn piece_name(&self, piece: &VideoPiece, plan: &RenderPlan) -> Key {
        let mut whole = piece.clone();
        plain(&mut whole, &|m: &str, p: &Path| self.name(m, p), false);
        let whole = serde_json::to_vec(&whole).unwrap_or_default();
        digest(&[self.stem(plan).as_bytes(), &whole])
    }

    fn clip_stem(&self, plan: &RenderPlan, (w, h): (u32, u32)) -> String {
        let base = format!(
            "clip|{w}x{h}|{}|{:?}|{:?}|{}|{}",
            plan.fps,
            plan.colors,
            plan.resize_filter,
            self.look.codec,
            env!("CARGO_PKG_VERSION")
        );
        self.with_fonts(base)
    }
}

fn retimed(layer: &VideoPiece) -> bool {
    matches!(
        layer,
        VideoPiece::Source { image, retime, pace, .. }
            if !retime.is_nearest() && !matches!(image, Some(Image::Still)) && pace.speed() > 0.0
    )
}

fn placing(layer: &VideoPiece) -> bool {
    retimed(layer) || matches!(layer, VideoPiece::Source { placed, .. } if checked_on_own(placed))
}

fn lone(layer: &VideoPiece) -> bool {
    matches!(
        layer,
        VideoPiece::Source {
            image: None | Some(Image::Still),
            ..
        }
    )
}

fn alone(layer: &VideoPiece) -> VideoPiece {
    let placing = placing(layer);
    let retimed = retimed(layer);
    let mut out = layer.clone();
    if let VideoPiece::Source {
        upscale,
        placed,
        cache,
        excluded,
        ..
    } = &mut out
    {
        match (placing, upscale.ai()) {
            (true, _) => {}
            (false, true) => upscale.sharpness = Default::default(),
            (false, false) => *upscale = Default::default(),
        }
        match placing {
            false => placed.clear(),
            true => {
                for p in placed.iter_mut() {
                    p.picture.opacity = None;
                    p.picture.opacity_keys.clear();
                    p.picture.composite_mode = None;
                }
                held(placed, retimed);
            }
        }
        *cache = ClipCache::Auto;
        *excluded = false;
    }
    out
}

fn own_effects(placed: &mut [Placed]) {
    for p in placed.iter_mut().skip(1) {
        p.picture.effects.clear();
        p.picture.composition = None;
        p.picture.grade = None;
        p.picture.pre_clip_grade = None;
    }
}

pub fn held(placed: &mut [Placed], whole: bool) {
    own_effects(placed);
    if whole {
        return;
    }
    if let Some(own) = placed.first_mut()
        && let Some(j) = own
            .picture
            .effects
            .iter()
            .rposition(|e| e.on && e.render_cache)
    {
        own.picture.effects.truncate(j + 1);
        own.picture.grade = None;
    }
}

fn checked(placed: &[Placed]) -> bool {
    placed
        .iter()
        .any(|p| p.picture.effects.iter().any(|e| e.on && e.render_cache))
}

fn checked_on_own(placed: &[Placed]) -> bool {
    checked(placed.get(..1).unwrap_or_default())
}

pub fn reasons(piece: &VideoPiece, slow: &dyn Fn(&str) -> bool, user: bool) -> Vec<Reason> {
    let mut out: Vec<Reason> = layered(piece, slow, user).into_iter().flatten().collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn faded(placed: &[Placed]) -> bool {
    placed
        .iter()
        .any(|p| p.picture.opaque() < 1.0 || !p.picture.opacity_keys.is_empty())
}

fn composited(placed: &[Placed]) -> bool {
    placed
        .iter()
        .any(|p| p.picture.mode() != CompositeMode::Normal)
}

fn layered(piece: &VideoPiece, slow: &dyn Fn(&str) -> bool, user: bool) -> Vec<Vec<Reason>> {
    let mut out = Vec::new();
    let layers = piece.layers();
    let smooths = piece.smooths();
    for (i, (layer, ramp)) in layers.iter().enumerate() {
        let crossed = layer.placed().iter().any(|p| p.crossing);
        let moved = i > 0 && (ramp.is_some() || crossed || smooths[i].is_some());
        let VideoPiece::Source {
            media,
            image,
            pace,
            upscale,
            retime,
            placed,
            cache,
            excluded,
            ..
        } = layer
        else {
            let excluded = matches!(
                layer,
                VideoPiece::Generated { excluded: true, .. }
                    | VideoPiece::Flat { excluded: true, .. }
                    | VideoPiece::Adjustment { excluded: true, .. }
            );
            let mixed = !(user && excluded);
            let placed = layer.placed();
            out.push(
                [
                    (checked_on_own(placed), Reason::Effect),
                    (mixed && moved, Reason::Transition),
                    (mixed && faded(placed), Reason::Opacity),
                    (mixed && composited(placed), Reason::Composite),
                ]
                .into_iter()
                .filter(|(on, _)| *on)
                .map(|(_, r)| r)
                .collect(),
            );
            continue;
        };
        let own = *cache != ClipCache::Off;
        let mixed = !(user && *excluded);
        let still = matches!(image, Some(crate::render::Image::Still));
        let found = [
            (*cache == ClipCache::On, Reason::On),
            (checked_on_own(placed), Reason::Effect),
            (own && image.is_none() && slow(media), Reason::Media),
            (mixed && !still && !pace.is_normal(), Reason::Speed),
            (
                mixed && !still && !retime.is_nearest() && !retime.ai(),
                Reason::Retime(*retime),
            ),
            (mixed && !still && retime.ai(), Reason::AiRetime(*retime)),
            (own && upscale.ai(), Reason::Upscale(upscale.upscaler)),
            (mixed && moved, Reason::Transition),
            (mixed && faded(placed), Reason::Opacity),
            (mixed && composited(placed), Reason::Composite),
        ];
        out.push(
            found
                .into_iter()
                .filter(|(on, _)| *on)
                .map(|(_, r)| r)
                .collect(),
        );
    }
    out
}

pub(crate) fn shown(piece: &VideoPiece, from: i64, frames: i64) -> Vec<u8> {
    let mut part = piece.part(from, frames);
    plain(
        &mut part,
        &|_, path| path.to_string_lossy().into_owned(),
        false,
    );
    serde_json::to_vec(&part).unwrap_or_default()
}

fn plain(piece: &mut VideoPiece, name: &dyn Fn(&str, &Path) -> String, one: bool) {
    let at = piece.position(0);
    match piece {
        VideoPiece::Source {
            media,
            path,
            placed,
            cache,
            excluded,
            input_lut,
            ..
        } => {
            *media = name(media, path);
            *path = MediaFile::default();
            *cache = ClipCache::Auto;
            *excluded = false;
            placed.iter_mut().for_each(|p| plain_placed(p, name, one));
            if let Some(lut) = input_lut {
                *lut = PathBuf::from(crate::cube::stamp(lut));
            }
        }
        VideoPiece::Black { .. } => {}
        VideoPiece::Generated {
            placed, excluded, ..
        }
        | VideoPiece::Adjustment {
            placed, excluded, ..
        } => {
            *excluded = false;
            placed.iter_mut().for_each(|p| plain_placed(p, name, one));
        }
        VideoPiece::Flat {
            pieces,
            skip,
            placed,
            excluded,
            grade_from,
            grade_pace,
            ..
        } => {
            *excluded = false;
            placed.iter_mut().for_each(|p| plain_placed(p, name, one));
            let mut inner = pieces.to_vec();
            if one {
                inner = Vec::from_iter(frame_of(pieces, at));
                *skip = 0;
                *grade_from += grade_pace.offset(at);
                *grade_pace = Default::default();
            }
            inner.iter_mut().for_each(|p| plain(p, name, one));
            *pieces = inner.into();
        }
        VideoPiece::Mix { under, over } => {
            plain(under, name, one);
            for o in over {
                plain(&mut o.piece, name, one);
            }
        }
    }
}

fn frame_of(pieces: &[VideoPiece], mut at: i64) -> Option<VideoPiece> {
    for piece in pieces {
        if at < piece.frames() {
            return Some(piece.part(at, 1));
        }
        at -= piece.frames();
    }
    None
}

fn plain_placed(p: &mut Placed, name: &dyn Fn(&str, &Path) -> String, one: bool) {
    for piece in p.mattes.iter_mut().flat_map(MatteFile::pieces_mut) {
        plain(piece, name, false);
    }
    match p
        .picture
        .composition
        .as_ref()
        .filter(|c| c.uses_comp_name())
    {
        Some(c) => {
            if let Some(name) = c.comp_name_tag() {
                p.clip = name.to_string();
            }
        }
        None => p.clip.clear(),
    }
    p.hold(one);
    let follows = !one && (p.follow.is_some() || !p.effect_follows.is_empty());
    if p.ready && !follows {
        p.start = 0;
    }
    let moves = p.picture.effects.iter().any(Effect::moves_by_itself)
        || p.picture.grade.as_ref().is_some_and(Grade::moves_by_itself)
        || p.picture
            .pre_clip_grade
            .as_ref()
            .is_some_and(Grade::moves_by_itself)
        || p.picture
            .composition
            .as_ref()
            .is_some_and(|c| c.moves_by_itself());
    if !moves && !follows {
        p.frame = 0;
    }
    p.picture
        .effects
        .iter_mut()
        .for_each(|e| e.render_cache = false);
    for g in [p.picture.grade.as_mut(), p.picture.pre_clip_grade.as_mut()]
        .into_iter()
        .flatten()
    {
        g.visit_nodes_mut(&mut |d| {
            if let Some(e) = d.effect.as_mut() {
                e.render_cache = false;
            }
        });
    }
}

fn digest(parts: &[&[u8]]) -> Key {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    let full = h.finalize();
    let mut key = [0; 16];
    key.copy_from_slice(&full[..16]);
    key
}

pub fn hex(key: &Key) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub start: i64,
    pub frames: i64,
    pub reasons: Vec<Reason>,
    pub cached: Vec<(i64, i64)>,
    pub upscales: Vec<Upscale>,
    pub retimes: Vec<Retime>,
}

impl Part {
    pub fn cached_frames(&self) -> i64 {
        self.cached.iter().map(|(a, b)| b - a).sum()
    }

    pub fn holds(&self, frame: i64) -> bool {
        (self.start..self.start + self.frames).contains(&frame)
    }

    pub fn has(&self, frame: i64) -> bool {
        self.cached.iter().any(|&(a, b)| (a..b).contains(&frame))
    }
}

const KEYS_BYTES: usize = 64 << 20;

#[derive(Default)]
struct PieceKeys {
    pieces: ByBytes<Key, Arc<[Key]>>,
}

impl PieceKeys {
    fn get(&mut self, memo: &Key) -> Option<Arc<[Key]>> {
        self.pieces.get(memo).cloned()
    }

    fn insert(&mut self, memo: Key, keys: Arc<[Key]>) {
        let bytes = (keys.len() + 1) * size_of::<Key>();
        self.pieces.insert(memo, keys, bytes);
        self.pieces.fit(KEYS_BYTES);
    }
}

#[derive(Default)]
pub struct Cache {
    keys: PieceKeys,
    index: Index,
    blocked: HashSet<Key>,
}

impl Cache {
    pub fn index(&self) -> &Index {
        &self.index
    }

    pub fn index_mut(&mut self) -> &mut Index {
        &mut self.index
    }

    pub fn block(&mut self, keys: &[Key]) {
        self.blocked.extend(keys.iter().copied());
    }

    pub fn unblock(&mut self) {
        self.blocked.clear();
    }

    fn open_key(&self, key: &Key) -> bool {
        !self.index.has(key) && !self.blocked.contains(key)
    }

    pub fn keys(&mut self, piece: &VideoPiece, setup: &Setup, plan: &RenderPlan) -> Arc<[Key]> {
        let stem = setup.stem(plan);
        let name = |m: &str, p: &Path| setup.name(m, p);
        let memo = setup.piece_name(piece, plan);
        if let Some(keys) = self.keys.get(&memo) {
            return keys;
        }
        let keys: Arc<[Key]> = (0..piece.frames())
            .map(|k| {
                let mut one = piece.part(k, 1);
                plain(&mut one, &name, true);
                let json = serde_json::to_vec(&one).unwrap_or_default();
                digest(&[stem.as_bytes(), &json])
            })
            .collect();
        self.keys.insert(memo, keys.clone());
        keys
    }

    pub fn clip_keys(
        &mut self,
        layer: &VideoPiece,
        setup: &Setup,
        plan: &RenderPlan,
    ) -> Option<Arc<[Key]>> {
        let size = setup.sized(layer)?;
        let stem = setup.clip_stem(plan, size);
        let name = |m: &str, p: &Path| setup.name(m, p);
        let alone = alone(layer);
        let mut whole = alone.clone();
        plain(&mut whole, &name, false);
        let whole = serde_json::to_vec(&whole).unwrap_or_default();
        let memo = digest(&[stem.as_bytes(), &whole]);
        if let Some(keys) = self.keys.get(&memo) {
            return Some(keys);
        }
        let retimed = retimed(&alone);
        let keys: Arc<[Key]> = (0..alone.frames())
            .map(|k| {
                let mut one = alone.part(k, 1);
                if let VideoPiece::Source { pace, .. } = &mut one {
                    *pace = Default::default();
                }
                plain(&mut one, &name, true);
                let json = serde_json::to_vec(&one).unwrap_or_default();
                let at = ((alone.exact(k) * 1e6).round() as i64).to_le_bytes();
                match retimed {
                    true => digest(&[stem.as_bytes(), &json, &at]),
                    false => digest(&[stem.as_bytes(), &json]),
                }
            })
            .collect();
        self.keys.insert(memo, keys.clone());
        Some(keys)
    }

    fn marked(&self, piece: &VideoPiece, setup: &Setup, plan: &RenderPlan) -> bool {
        if !self.index.has_marks() || !setup.kept(&Reason::Drops) {
            return false;
        }
        self.index.marked(&setup.piece_name(piece, plan))
    }

    pub fn mark(&mut self, plan: &RenderPlan, setup: &Setup, (from, to): (i64, i64)) -> bool {
        let mut marked = false;
        let mut t = plan.range.0;
        for piece in &plan.video {
            let frames = piece.frames();
            if t < to && t + frames > from {
                marked |= self.index.mark(setup.piece_name(piece, plan));
            }
            t += frames;
        }
        marked
    }

    fn levels(&mut self, piece: &VideoPiece, setup: &Setup, plan: &RenderPlan) -> Levels {
        let (mut whole, clips) = setup.levels(piece);
        whole |= self.marked(piece, setup, plan);
        let clips: Vec<Option<Arc<[Key]>>> = piece
            .layers()
            .iter()
            .zip(clips)
            .map(|((layer, _), clip)| {
                let keys = clip.then(|| self.clip_keys(layer, setup, plan)).flatten();
                whole |= clip && keys.is_none();
                keys
            })
            .collect();
        let whole = whole.then(|| self.keys(piece, setup, plan));
        (whole, clips)
    }

    pub fn names(
        &mut self,
        piece: &VideoPiece,
        setup: &Setup,
        plan: &RenderPlan,
        media: Option<&[String]>,
    ) -> Vec<Arc<[Key]>> {
        let mut out = vec![self.keys(piece, setup, plan)];
        for (layer, _) in piece.layers() {
            let mine = match (layer, media) {
                (_, None) => true,
                (VideoPiece::Source { media, .. }, Some(m)) => m.contains(media),
                _ => false,
            };
            if mine
                && lone(layer)
                && let Some(keys) = self.clip_keys(layer, setup, plan)
            {
                out.push(keys);
            }
        }
        out
    }

    pub fn parts(&mut self, plan: &RenderPlan, setup: &Setup) -> Vec<Part> {
        let mut out = Vec::new();
        let mut t = plan.range.0;
        for piece in &plan.video {
            let frames = piece.frames();
            let mut reasons = setup.reasons(piece);
            if self.marked(piece, setup, plan) {
                reasons.push(Reason::Drops);
            }
            if !reasons.is_empty() {
                let (whole, clips) = self.levels(piece, setup, plan);
                let mut cached: Vec<(i64, i64)> = Vec::new();
                for k in 0..frames as usize {
                    let played = match &whole {
                        Some(keys) => self.index.has(&keys[k]),
                        None => clips.iter().flatten().all(|keys| self.index.has(&keys[k])),
                    };
                    if !played {
                        continue;
                    }
                    let at = t + k as i64;
                    match cached.last_mut() {
                        Some((_, end)) if *end == at => *end += 1,
                        _ => cached.push((at, at + 1)),
                    }
                }
                out.push(Part {
                    start: t,
                    frames,
                    reasons,
                    cached,
                    upscales: piece.upscales(),
                    retimes: piece.retimes(),
                });
            }
            t += frames;
        }
        out
    }

    pub fn next(&mut self, plan: &RenderPlan, setup: &Setup, from: i64, most: i64) -> Option<Job> {
        let mut whole: Vec<(i64, Key)> = Vec::new();
        let mut ahead: Option<(i64, usize, usize, usize)> = None;
        let mut first: Option<(i64, usize, usize, usize)> = None;
        let mut t = plan.range.0;
        for (p, piece) in plan.video.iter().enumerate() {
            let (keys, clips) = self.levels(piece, setup, plan);
            if let Some(keys) = keys {
                whole.extend(
                    keys.iter()
                        .enumerate()
                        .filter(|(_, key)| self.open_key(key))
                        .map(|(k, key)| (t + k as i64, *key)),
                );
            }
            for (i, keys) in clips.iter().enumerate() {
                let Some(keys) = keys else {
                    continue;
                };
                let missing = |k: &usize| self.open_key(&keys[*k]);
                let at = |k: usize| (t + k as i64, p, i, k);
                if let Some(k) = (0..keys.len()).find(missing).map(at) {
                    first = first.filter(|f| f.0 <= k.0).or(Some(k));
                }
                let soon = |k: &usize| t + *k as i64 >= from && missing(k);
                if let Some(k) = (0..keys.len()).find(soon).map(at) {
                    ahead = ahead.filter(|a| a.0 <= k.0).or(Some(k));
                }
            }
            t += piece.frames();
        }
        let later = whole.iter().position(|(t, _)| *t >= from);
        let clip = match (ahead, later) {
            (Some(a), Some(w)) => (a.0 <= whole[w].0).then_some(a),
            (Some(a), None) => Some(a),
            (None, Some(_)) => None,
            (None, None) => first.filter(|f| whole.first().is_none_or(|w| f.0 <= w.0)),
        };
        if let Some((start, p, i, k)) = clip {
            let layer = plan.video[p].layers()[i].0.clone();
            let keys = self.clip_keys(&layer, setup, plan)?;
            let size = setup.sized(&layer)?;
            let run: Vec<Key> = keys[k..]
                .iter()
                .take_while(|key| self.open_key(key))
                .take(most.max(1) as usize)
                .copied()
                .collect();
            let alone = alone(&layer.part(k as i64, run.len() as i64));
            return Some(Job {
                start,
                plan: clip_plan(plan, alone, size),
                keys: run,
                layer: Some(i),
                alpha: !setup.opaque(&layer),
            });
        }
        let first = later.or((!whole.is_empty()).then_some(0))?;
        let start = whole[first].0;
        let run: Vec<Key> = whole[first..]
            .iter()
            .enumerate()
            .take_while(|(i, (t, _))| *t == start + *i as i64 && (*i as i64) < most)
            .map(|(_, (_, key))| *key)
            .collect();
        Some(Job {
            start,
            plan: segment(plan, setup.look, start, run.len() as i64),
            keys: run,
            layer: None,
            alpha: false,
        })
    }

    pub fn apply(&mut self, plan: &mut RenderPlan, setup: &Setup, exists: &dyn Fn(&Path) -> bool) {
        self.applied(plan, setup, exists, true);
    }

    pub fn apply_clips(
        &mut self,
        plan: &mut RenderPlan,
        setup: &Setup,
        exists: &dyn Fn(&Path) -> bool,
    ) {
        self.applied(plan, setup, exists, false);
    }

    fn applied(
        &mut self,
        plan: &mut RenderPlan,
        setup: &Setup,
        exists: &dyn Fn(&Path) -> bool,
        timeline: bool,
    ) {
        if setup.mode == RenderCache::Off || self.index.is_empty() {
            return;
        }
        let pieces = std::mem::take(&mut plan.video);
        let mut video = Vec::with_capacity(pieces.len());
        let mut seen: HashMap<Arc<Path>, bool> = HashMap::new();
        for piece in pieces {
            let (whole, clips) = self.levels(&piece, setup, plan);
            let whole = whole.filter(|_| timeline);
            if whole.is_none() && clips.iter().all(Option::is_none) {
                video.push(piece);
                continue;
            }
            let index = &self.index;
            let mut found = |key: &Key| {
                let (f, i) = index.find(key)?;
                let there = *seen.entry(f.clone()).or_insert_with(|| exists(&f));
                there.then_some((f, i))
            };
            let n = piece.frames() as usize;
            let mut k = 0;
            while k < n {
                if let Some(keys) = &whole
                    && let Some((f, i)) = found(&keys[k])
                {
                    let m = index.run(&f, i, &keys[k..]);
                    video.push(cached(&f, i, m as i64));
                    k += m;
                    continue;
                }
                let at: Vec<Option<(Arc<Path>, u32)>> = clips
                    .iter()
                    .map(|keys| keys.as_ref().and_then(|keys| found(&keys[k])))
                    .collect();
                let mut m = 1;
                while k + m < n {
                    let j = k + m;
                    if whole.as_ref().is_some_and(|keys| found(&keys[j]).is_some()) {
                        break;
                    }
                    let goes_on = clips.iter().zip(&at).all(|(keys, a)| match (keys, a) {
                        (Some(keys), Some((f, i))) => {
                            index.run(f, *i + m as u32, &keys[j..=j]) == 1
                        }
                        (Some(keys), None) => found(&keys[j]).is_none(),
                        (None, _) => true,
                    });
                    if !goes_on {
                        break;
                    }
                    m += 1;
                }
                let mut part = piece.part(k as i64, m as i64);
                for (layer, a) in part.layers_mut().into_iter().zip(&at) {
                    if let Some((f, i)) = a {
                        let shape = setup.shape(layer);
                        from_file(layer, f, *i, shape);
                    }
                }
                video.push(part);
                k += m;
            }
        }
        plan.video = video;
        let gone: Vec<Arc<Path>> = seen
            .into_iter()
            .filter(|(_, there)| !there)
            .map(|(f, _)| f)
            .collect();
        for f in &gone {
            self.index.remove(f);
        }
    }
}

type Levels = (Option<Arc<[Key]>>, Vec<Option<Arc<[Key]>>>);

pub struct Job {
    pub start: i64,
    pub keys: Vec<Key>,
    pub plan: RenderPlan,
    pub layer: Option<usize>,
    pub alpha: bool,
}

fn cached(file: &Path, at: u32, frames: i64) -> VideoPiece {
    crate::disk_cache::used(file);
    VideoPiece::Source {
        media: String::new(),
        path: file.into(),
        origin: 0.0,
        source_frame: i64::from(at),
        phase: 0.0,
        per_frame: crate::time::Rational::ONE,
        frames,
        image: None,
        pace: Default::default(),
        color_space: Default::default(),
        alpha_mode: Default::default(),
        upscale: Default::default(),
        retime: Default::default(),
        placed: Vec::new(),
        cache: ClipCache::Auto,
        excluded: false,
        made: None,
        input_lut: None,
        camera_raw: None,
    }
}

fn from_file(layer: &mut VideoPiece, file: &Path, at: u32, shape: Option<Shape>) {
    crate::disk_cache::used(file);
    let placing = placing(layer);
    let retimed = retimed(layer);
    if let VideoPiece::Source {
        media,
        path,
        origin,
        source_frame,
        phase,
        per_frame,
        image,
        pace,
        color_space,
        alpha_mode,
        upscale,
        retime,
        made,
        input_lut,
        camera_raw,
        ..
    } = layer
    {
        media.clear();
        *path = file.into();
        *origin = 0.0;
        *source_frame = i64::from(at);
        *phase = 0.0;
        *per_frame = crate::time::Rational::ONE;
        *image = None;
        *pace = Default::default();
        *color_space = Default::default();
        *alpha_mode = Default::default();
        *retime = Default::default();
        *input_lut = None;
        *camera_raw = None;
        match placing {
            false if upscale.ai() => upscale.upscaler = Upscaler::Classic,
            false => {}
            true => {
                *upscale = Default::default();
                *made = shape.map(|shape| CacheFrames {
                    shape,
                    whole: retimed,
                });
            }
        }
    }
}

fn clip_plan(plan: &RenderPlan, layer: VideoPiece, (width, height): (u32, u32)) -> RenderPlan {
    let frames = layer.frames();
    RenderPlan {
        fps: plan.fps,
        width,
        height,
        sample_rate: plan.sample_rate,
        channels: plan.channels,
        frames,
        video: vec![layer],
        audio: Vec::new(),
        ducking: Vec::new(),
        strips: Vec::new(),
        buses: Vec::new(),
        bus: 0,
        range: (0, frames),
        lead: 0,
        name: plan.name.clone(),
        colors: plan.colors,
        output_colors: None,
        resize_filter: plan.resize_filter,
        output_lut: None,
        timeline_grade: None,
        fields: plan.fields,
        fonts: plan.fonts.clone(),
    }
}

pub fn segment(plan: &RenderPlan, look: &Look, start: i64, frames: i64) -> RenderPlan {
    let mut video = Vec::new();
    let mut t = plan.range.0;
    for piece in &plan.video {
        let n = piece.frames();
        let (a, b) = (start.max(t), (start + frames).min(t + n));
        if a < b {
            video.push(piece.part(a - t, b - a));
        }
        t += n;
    }
    RenderPlan {
        fps: plan.fps,
        width: look.width,
        height: look.height,
        sample_rate: plan.sample_rate,
        channels: plan.channels,
        frames,
        video,
        audio: Vec::new(),
        ducking: Vec::new(),
        strips: Vec::new(),
        buses: Vec::new(),
        bus: 0,
        range: (start, start + frames),
        lead: 0,
        name: plan.name.clone(),
        colors: plan.colors,
        output_colors: None,
        resize_filter: plan.resize_filter,
        output_lut: None,
        timeline_grade: None,
        fields: plan.fields,
        fonts: plan.fonts.clone(),
    }
}

#[derive(Default)]
pub struct Index {
    frames: HashMap<Key, (Arc<Path>, u32)>,
    files: HashMap<Arc<Path>, Arc<[Key]>>,
    marks: HashSet<Key>,
    dir: Option<PathBuf>,
}

impl Index {
    pub fn scan(dir: &Path) -> Self {
        Self::listed(dir, |keys| {
            let _ = std::fs::remove_file(keys);
            let _ = std::fs::remove_file(keys.with_extension(MADE));
        })
    }

    pub fn read(dir: &Path) -> Self {
        Self::listed(dir, |_| {})
    }

    fn listed(dir: &Path, mut unusable: impl FnMut(&Path)) -> Self {
        let mut index = Self {
            marks: read_keys(&marks_file(dir))
                .unwrap_or_default()
                .into_iter()
                .collect(),
            dir: Some(dir.to_path_buf()),
            ..Self::default()
        };
        let Ok(listing) = std::fs::read_dir(dir) else {
            return index;
        };
        for e in listing.flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != KEYS) || !is_named_cache(&path) {
                continue;
            }
            let file = path.with_extension(FILE);
            match (file.is_file(), read_keys(&path)) {
                (true, Some(keys)) => index.add(&file, &keys),
                _ => unusable(&path),
            }
        }
        index
    }

    pub fn add(&mut self, file: &Path, keys: &[Key]) {
        let file: Arc<Path> = file.into();
        for (i, k) in keys.iter().enumerate().rev() {
            self.frames.insert(*k, (file.clone(), i as u32));
        }
        self.files.insert(file, keys.into());
    }

    pub fn has(&self, key: &Key) -> bool {
        self.frames.contains_key(key)
    }

    pub fn run(&self, file: &Path, at: u32, keys: &[Key]) -> usize {
        self.files.get(file).map_or(0, |held| {
            held.iter()
                .skip(at as usize)
                .zip(keys)
                .take_while(|(a, b)| a == b)
                .count()
        })
    }

    pub fn find(&self, key: &Key) -> Option<(Arc<Path>, u32)> {
        self.frames.get(key).cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn files(&self) -> impl Iterator<Item = (&Arc<Path>, &Arc<[Key]>)> {
        self.files.iter()
    }

    pub fn frames(&self) -> usize {
        self.frames.len()
    }

    pub fn remove(&mut self, file: &Path) {
        let Some(keys) = self.files.remove(file) else {
            return;
        };
        for k in keys.iter() {
            if self.frames.get(k).is_some_and(|(f, _)| &**f == file) {
                self.frames.remove(k);
            }
        }
        let _ = std::fs::remove_file(file);
        let _ = std::fs::remove_file(file.with_extension(KEYS));
        let _ = std::fs::remove_file(file.with_extension(MADE));
    }

    pub fn clear(&mut self) {
        let files: Vec<Arc<Path>> = self.files.keys().cloned().collect();
        for f in files {
            self.remove(&f);
        }
        self.marks.clear();
        if let Some(dir) = &self.dir {
            let _ = std::fs::remove_file(marks_file(dir));
        }
    }

    pub fn mark(&mut self, mark: Key) -> bool {
        if !self.marks.insert(mark) {
            return false;
        }
        if let Some(dir) = &self.dir {
            let all: Vec<u8> = self.marks.iter().flatten().copied().collect();
            let _ = std::fs::create_dir_all(dir)
                .and_then(|()| crate::temp::write(&marks_file(dir), &all));
        }
        true
    }

    pub fn folder(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    pub fn marked(&self, mark: &Key) -> bool {
        self.marks.contains(mark)
    }

    pub fn has_marks(&self) -> bool {
        !self.marks.is_empty()
    }

    pub fn holding(&self, gone: &std::collections::HashSet<Key>) -> usize {
        self.files
            .values()
            .filter(|keys| keys.iter().any(|k| gone.contains(k)))
            .count()
    }

    pub fn sparing(&self, keep: &std::collections::HashSet<Key>) -> usize {
        self.files
            .values()
            .filter(|keys| keys.iter().all(|k| !keep.contains(k)))
            .count()
    }

    pub fn keep_only(&mut self, keep: &std::collections::HashSet<Key>) -> usize {
        let unused: Vec<Arc<Path>> = self
            .files
            .iter()
            .filter(|(_, keys)| !keys.iter().any(|k| keep.contains(k)))
            .map(|(f, _)| f.clone())
            .collect();
        for f in &unused {
            self.remove(f);
        }
        unused.len()
    }

    pub fn drop_with(&mut self, gone: &std::collections::HashSet<Key>) -> usize {
        let hit: Vec<Arc<Path>> = self
            .files
            .iter()
            .filter(|(_, keys)| keys.iter().any(|k| gone.contains(k)))
            .map(|(f, _)| f.clone())
            .collect();
        for f in &hit {
            self.remove(f);
        }
        hit.len()
    }

    pub fn bytes(&self) -> u64 {
        self.files
            .keys()
            .filter_map(|f| std::fs::metadata(f).ok())
            .map(|m| m.len())
            .sum()
    }
}

pub fn name_of(keys: &[Key]) -> String {
    let all: Vec<u8> = keys.iter().flatten().copied().collect();
    hex(&digest(&[&all]))
}

fn marks_file(dir: &Path) -> PathBuf {
    dir.join("drops").with_extension(MARKS)
}

pub fn write_keys(file: &Path, keys: &[Key]) -> std::io::Result<()> {
    let all: Vec<u8> = keys.iter().flatten().copied().collect();
    crate::temp::write(&file.with_extension(KEYS), &all)
}

fn read_keys(path: &Path) -> Option<Vec<Key>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() || !bytes.len().is_multiple_of(16) {
        return None;
    }
    Some(bytes.as_chunks::<16>().0.to_vec())
}

pub fn is_cache_file(path: &Path) -> bool {
    part_target(path).is_some_and(|target| is_named_cache(Path::new(target)))
        || is_named_cache(path)
}

pub fn is_cache_video(path: &Path) -> bool {
    is_named_cache(path) && path.extension().is_some_and(|ext| ext == FILE)
}

fn is_named_cache(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if name == format!("drops.{MARKS}") {
        return true;
    }
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    is_lower_hex(stem, 32)
        && path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|ext| ext == FILE || ext == KEYS || ext == MADE)
}

fn part_target(path: &Path) -> Option<&str> {
    let name = path.file_name().and_then(|s| s.to_str())?;
    let rest = name.strip_prefix('.')?;
    let (front, _) = rest.rsplit_once(".part")?;
    let (base, rand) = front.rsplit_once('.')?;
    is_lower_hex(rand, 16).then_some(base)
}

fn is_lower_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::{Cache, Index, Look, Reason, Setup, is_cache_file, is_cache_video, reasons};
    use crate::model::{Project, RenderCache, Settings, Upscale};
    use crate::preferences::{CacheCodec, ProxyCodec, RenderCachePrefs};
    use crate::render::{Placed, RenderPlan, Shape, VideoPiece};
    use crate::time::Rational;

    #[test]
    fn a_checked_effect_on_a_clip_is_a_cache_reason() {
        let piece: VideoPiece = serde_json::from_str(
            r#"{"kind":"source","media":"m1","path":"a.mov","origin":0.0,"source_frame":0,"frames":1,"placed":[{"clip":"c1","picture":{"effects":[{"kind":"gaussian_blur","render_cache":true}]}}]}"#,
        )
        .unwrap();
        assert_eq!(reasons(&piece, &|_| false, false), vec![Reason::Effect]);
    }

    #[test]
    fn a_blocked_frame_stays_out_of_the_cache_and_is_not_scheduled() {
        let piece: VideoPiece = serde_json::from_str(
            r#"{"kind":"source","media":"m1","path":"a.mov","origin":0.0,"source_frame":0,"frames":2,"cache":"on"}"#,
        )
        .unwrap();
        let frames = piece.frames();
        let plan = RenderPlan {
            fps: Rational::new(25, 1).unwrap(),
            width: 320,
            height: 180,
            sample_rate: 48_000,
            channels: 2,
            frames,
            video: vec![piece],
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, frames),
            lead: 0,
            name: "blocked".into(),
            colors: crate::model::TimelineSpace::Sdr,
            output_colors: None,
            resize_filter: Default::default(),
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
        };
        let project = Project::new(Settings::default());
        let prefs = RenderCachePrefs::default();
        let look = Look::of(&project, (1920, ProxyCodec::Auto), CacheCodec::Auto);
        let slow = |_: &str| false;
        let up = |_: Shape, _: (u32, u32), _: &[Placed], _: Upscale| None;
        let setup = Setup {
            mode: RenderCache::Smart,
            prefs: &prefs,
            project: &project,
            slow: &slow,
            upscaled: &up,
            look: &look,
        };
        let mut cache = Cache::default();
        let job = cache.next(&plan, &setup, 0, 1).unwrap();
        assert_eq!(job.keys.len(), 1);
        let key = job.keys[0];
        cache.block(&job.keys);
        assert!(!cache.index().has(&key));
        let again = cache.next(&plan, &setup, 0, 1).unwrap();
        assert_ne!(again.keys[0], key);
    }

    #[test]
    fn a_stopped_write_leaves_a_cache_part_file() {
        let hex = "0123456789abcdef0123456789abcdef";
        let video = format!("{hex}.mkv");
        let part = format!(".{hex}.mkv.0123456789abcdef.part.mkv");
        assert!(is_cache_video(std::path::Path::new(&video)));
        assert!(is_cache_file(std::path::Path::new(&part)));
        assert!(!is_cache_video(std::path::Path::new(&part)));
        assert!(!is_cache_file(std::path::Path::new("clip.mkv")));
        assert!(!is_cache_file(std::path::Path::new("notes.keys")));
    }

    #[test]
    fn scan_leaves_a_keys_file_that_is_not_a_cache() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.keys"), b"keep").unwrap();
        std::fs::write(dir.path().join("notes.made"), b"side").unwrap();
        assert!(Index::scan(dir.path()).is_empty());
        assert_eq!(
            std::fs::read(dir.path().join("notes.keys")).unwrap(),
            b"keep"
        );
        assert_eq!(
            std::fs::read(dir.path().join("notes.made")).unwrap(),
            b"side"
        );
    }

    #[test]
    fn render_cache_stems_include_resize_filter() {
        use crate::model::ResizeFilter;

        let project = Project::new(Settings::default());
        let prefs = RenderCachePrefs::default();
        let look = Look::of(&project, (1920, ProxyCodec::Auto), CacheCodec::Auto);
        let slow = |_: &str| false;
        let up = |_: Shape, _: (u32, u32), _: &[Placed], _: Upscale| None;
        let setup = Setup {
            mode: RenderCache::Smart,
            prefs: &prefs,
            project: &project,
            slow: &slow,
            upscaled: &up,
            look: &look,
        };
        let sharper = RenderPlan {
            fps: Rational::new(25, 1).unwrap(),
            width: 320,
            height: 180,
            sample_rate: 48_000,
            channels: 2,
            frames: 1,
            video: Vec::new(),
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 1),
            lead: 0,
            name: "stem".into(),
            colors: crate::model::TimelineSpace::Sdr,
            output_colors: None,
            resize_filter: ResizeFilter::Sharper,
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
        };
        let boxed = RenderPlan {
            resize_filter: ResizeFilter::Box,
            ..sharper.clone()
        };
        let faster = RenderPlan {
            fps: Rational::new(30, 1).unwrap(),
            ..sharper.clone()
        };
        assert_ne!(setup.stem(&sharper), setup.stem(&boxed));
        assert_ne!(
            setup.clip_stem(&sharper, (320, 180)),
            setup.clip_stem(&boxed, (320, 180))
        );
        assert_ne!(
            setup.clip_stem(&sharper, (320, 180)),
            setup.clip_stem(&faster, (320, 180))
        );
    }

    #[test]
    fn setup_stem_invalidates_when_project_fonts_change() {
        use crate::model::ResizeFilter;

        let mut f = crate::test_support::Fixture::new(&[]);
        let prefs = RenderCachePrefs::default();
        let look = Look::of(
            f.editor.project(),
            (1920, ProxyCodec::Auto),
            CacheCodec::Auto,
        );
        let slow = |_: &str| false;
        let up = |_: Shape, _: (u32, u32), _: &[Placed], _: Upscale| None;
        let plan = RenderPlan {
            fps: Rational::new(24, 1).unwrap(),
            width: 320,
            height: 180,
            sample_rate: 48_000,
            channels: 2,
            frames: 1,
            video: Vec::new(),
            audio: Vec::new(),
            ducking: Vec::new(),
            strips: Vec::new(),
            buses: Vec::new(),
            bus: 0,
            range: (0, 1),
            lead: 0,
            name: "stem".into(),
            colors: crate::model::TimelineSpace::Sdr,
            output_colors: None,
            resize_filter: ResizeFilter::Sharper,
            output_lut: None,
            timeline_grade: None,
            fields: false,
            fonts: Vec::new(),
        };
        let setup_none = Setup {
            mode: RenderCache::Smart,
            prefs: &prefs,
            project: f.editor.project(),
            slow: &slow,
            upscaled: &up,
            look: &look,
        };
        let s0 = setup_none.stem(&plan);
        let c0 = setup_none.clip_stem(&plan, (320, 180));
        let dir = tempfile::tempdir().unwrap();
        let font_path = dir.path().join("a.ttf");
        let font_key = font_path.to_string_lossy().into_owned();
        let font = crate::model::FontFile {
            family: "FontA".into(),
            families: Vec::new(),
            weight: 400,
            italic: false,
            style: "Regular".into(),
        };
        f.env = std::mem::take(&mut f.env).with_font(&font_key, font);
        f.ok(serde_json::json!({"method": "media.add", "params": {"paths": [font_key]}}));
        let setup_offline = Setup {
            mode: RenderCache::Smart,
            prefs: &prefs,
            project: f.editor.project(),
            slow: &slow,
            upscaled: &up,
            look: &look,
        };
        assert_eq!(setup_offline.stem(&plan), s0);
        assert_eq!(setup_offline.clip_stem(&plan, (320, 180)), c0);
        std::fs::write(&font_path, b"font").unwrap();
        let setup_online = Setup {
            mode: RenderCache::Smart,
            prefs: &prefs,
            project: f.editor.project(),
            slow: &slow,
            upscaled: &up,
            look: &look,
        };
        assert_ne!(setup_online.stem(&plan), s0);
        assert_ne!(setup_online.clip_stem(&plan, (320, 180)), c0);
    }
}
