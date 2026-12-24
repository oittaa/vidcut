use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::keyframes::scale_channel;
use crate::masks::MOST_STROKES;
use crate::model::{
    Clip, ClipAudio, ClipSource, Cue, Effect, EffectKeys, EffectMask, Effects, Generator, Grade,
    GradeNode, GradeTool, GradeWindow, Gradient, InputSizing, Keyframe, MagicMask, MaskMap,
    MaskStroke, PathFollow, Picture, PositionHandles, Timed, Title, TitleLine, WindowTrack,
};
use crate::model::{CopiedKey, CopiedNode};
use crate::pace::TIME_EPS;

pub trait Renumber {
    fn key(&self, frame: i64) -> i64;

    fn ratio(&self, frame: i64) -> f64;

    fn seen(&self, frame: i64) -> f64;

    fn time(&self, t: i64) -> i64;

    fn tracked(&self) -> &dyn Renumber;

    fn reach(&self, first: i64, last: i64) -> (i64, i64) {
        let shows = |n: i64| (self.seen(n) + TIME_EPS).floor() as i64;
        let mut lo = self.key(first);
        while shows(lo - 1) >= first {
            lo -= 1;
        }
        while shows(lo) < first {
            lo += 1;
        }
        let mut hi = lo.max(self.key(last));
        while shows(hi + 1) <= last {
            hi += 1;
        }
        while hi > lo && shows(hi) > last {
            hi -= 1;
        }
        (lo, hi)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved(pub i64);

impl Moved {
    pub fn between(old: Timed<&Clip>, new: Timed<&Clip>) -> Self {
        Self(new.key_at(old.key_time(0)).round() as i64)
    }
}

impl Renumber for Moved {
    fn key(&self, frame: i64) -> i64 {
        frame + self.0
    }

    fn ratio(&self, _: i64) -> f64 {
        1.0
    }

    fn seen(&self, frame: i64) -> f64 {
        (frame - self.0) as f64
    }

    fn time(&self, t: i64) -> i64 {
        t
    }

    fn tracked(&self) -> &dyn Renumber {
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretched {
    pub from: i64,
    pub to: i64,
    pub ratio: f64,
}

impl Renumber for Stretched {
    fn key(&self, frame: i64) -> i64 {
        self.to + ((frame - self.from) as f64 * self.ratio).round() as i64
    }

    fn ratio(&self, _: i64) -> f64 {
        self.ratio
    }

    fn seen(&self, frame: i64) -> f64 {
        self.from as f64 + (frame - self.to) as f64 / self.ratio
    }

    fn time(&self, t: i64) -> i64 {
        t
    }

    fn tracked(&self) -> &dyn Renumber {
        self
    }
}

pub fn channel(keys: &mut Vec<Keyframe>, y: Option<&mut Vec<f64>>, by: &dyn Renumber) {
    scale_channel(keys, y, &|f| by.key(f), &|f| by.ratio(f));
}

fn marks<K>(keys: &mut Vec<K>, frame: impl Fn(&mut K) -> &mut i64, by: &dyn Renumber) {
    let mut rows = BTreeMap::new();
    for mut k in std::mem::take(keys) {
        let at = frame(&mut k);
        *at = by.key(*at);
        let at = *at;
        rows.entry(at).or_insert(k);
    }
    keys.extend(rows.into_values());
}

impl Clip {
    pub fn renumber(&mut self, by: &dyn Renumber) {
        let shared = self.shares_grade();
        let Clip {
            id: _,
            source,
            duration: _,
            source_in: _,
            phase: _,
            video: _,
            audio,
            enabled: _,
            name: _,
            effects,
            picture,
            speed: _,
            retime: _,
            color: _,
            render_cache: _,
            link: _,
            linked_at: _,
            color_group: _,
            versions,
            takes: _,
            camera_raw: _,
            rendered: _,
            grade_modified: _,
            sound_channels: _,
            markers: _,
        } = self;
        if let Some(a) = audio {
            a.renumber(by);
        }
        if let Some(e) = effects {
            e.renumber(by);
        }
        match source {
            ClipSource::Generator(g) => g.renumber(by),
            ClipSource::Title(t) => t.renumber(by),
            ClipSource::Media(_)
            | ClipSource::Offline
            | ClipSource::Timeline { .. }
            | ClipSource::Adjustment => {}
        }
        if let Some(picture) = picture {
            picture.keeping_grade(shared, |p| p.renumber(by));
        }
        for g in versions.iter_mut().flat_map(|v| v.grades_mut()) {
            g.renumber(by);
        }
    }
}

impl Cue {
    pub(crate) fn renumber(&mut self, by: &dyn Renumber) {
        if let Some(picture) = self.picture.as_mut() {
            picture.renumber(by);
        }
    }
}

impl ClipAudio {
    fn renumber(&mut self, by: &dyn Renumber) {
        let ClipAudio {
            stream: _,
            channels: _,
            gain_db: _,
            gain_keys,
            muted: _,
            pan: _,
            pan_on: _,
            pan_keys,
            equalizer: _,
            dialogue_leveler: _,
            compressor: _,
            noise_reduction: _,
            reverb: _,
            plugins: _,
            effects,
            voice_isolation: _,
            fade_in: _,
            fade_out: _,
            elastic_wave: _,
        } = self;
        channel(gain_keys, None, by);
        channel(pan_keys, None, by);
        if let Some(e) = effects {
            e.renumber(by);
        }
    }
}

impl Effects {
    fn renumber(&mut self, by: &dyn Renumber) {
        let Effects {
            from,
            list: _,
            items: _,
            ops: _,
        } = self;
        let ratio = by.ratio(*from);
        *from = by.key(*from);
        self.stretch(ratio);
    }
}

impl Generator {
    fn renumber(&mut self, by: &dyn Renumber) {
        match self {
            Self::FourColorGradient(g) => g.renumber(by),
            Self::SolidColor { color: _ }
            | Self::TenStep
            | Self::HundredMvSteps
            | Self::GreyScale
            | Self::YcbcrRamp
            | Self::EbuColorBar { level: _ }
            | Self::SmpteColorBar
            | Self::Bt2111HlgNarrow
            | Self::Bt2111PqFull
            | Self::Bt2111PqNarrow
            | Self::Window
            | Self::Carried { .. } => {}
        }
    }
}

impl Gradient {
    fn renumber(&mut self, by: &dyn Renumber) {
        let Gradient {
            center_x: _,
            center_x_keys,
            center_y: _,
            center_y_keys,
            upper_left: _,
            upper_right: _,
            lower_left: _,
            lower_right: _,
        } = self;
        channel(center_x_keys, None, by);
        channel(center_y_keys, None, by);
    }
}

impl Title {
    pub(crate) fn renumber(&mut self, by: &dyn Renumber) {
        let Title {
            kind: _,
            align: _,
            anchor: _,
            text: _,
            style: _,
            position: _,
            position_keys,
            position_y,
            position_handles,
            zoom: _,
            zoom_keys,
            zoom_y,
            zoom_link: _,
            rotation: _,
            rotation_keys,
            upper,
            keys,
            animation_in: _,
            animation_out: _,
        } = self;
        place(position_keys, position_y, position_handles, by);
        channel(zoom_keys, Some(zoom_y), by);
        channel(rotation_keys, None, by);
        if let Some(line) = upper {
            line.renumber(by);
        }
        for k in keys {
            k.renumber(by);
        }
    }
}

impl TitleLine {
    fn renumber(&mut self, by: &dyn Renumber) {
        let TitleLine {
            anchor: _,
            position: _,
            position_keys,
            position_y,
            position_handles,
            zoom: _,
            zoom_keys,
            zoom_y,
            zoom_link: _,
            rotation: _,
            rotation_keys,
        } = self;
        place(position_keys, position_y, position_handles, by);
        channel(zoom_keys, Some(zoom_y), by);
        channel(rotation_keys, None, by);
    }
}

fn place(
    keys: &mut Vec<Keyframe>,
    y: &mut Vec<f64>,
    handles: &mut Vec<PositionHandles>,
    by: &dyn Renumber,
) {
    channel(keys, Some(y), by);
    marks(handles, |h| &mut h.frame, by);
}

impl Picture {
    pub fn renumber(&mut self, by: &dyn Renumber) {
        let Picture {
            position: _,
            position_keys,
            position_y_keys,
            zoom: _,
            zoom_keys,
            zoom_y_keys,
            zoom_link: _,
            rotation: _,
            rotation_keys,
            anchor: _,
            anchor_keys,
            anchor_y_keys,
            pitch: _,
            pitch_keys,
            yaw: _,
            yaw_keys,
            flip_horizontal: _,
            flip_vertical: _,
            transform_off: _,
            crop: _,
            crop_left_keys,
            crop_right_keys,
            crop_top_keys,
            crop_bottom_keys,
            crop_softness: _,
            crop_softness_keys,
            crop_off: _,
            distortion: _,
            distortion_keys,
            lens_correction_off: _,
            scaling: _,
            resize_filter: _,
            dynamic_zoom: _,
            composite_mode: _,
            opacity: _,
            opacity_keys,
            effects,
            composition: _,
            grade,
            stabilization: _,
            rate: _,
            input_sizing,
            pre_clip_grade,
            follow,
        } = self;
        for keys in [
            position_keys,
            position_y_keys,
            zoom_keys,
            zoom_y_keys,
            rotation_keys,
            anchor_keys,
            anchor_y_keys,
            pitch_keys,
            yaw_keys,
            crop_left_keys,
            crop_right_keys,
            crop_top_keys,
            crop_bottom_keys,
            crop_softness_keys,
            distortion_keys,
            opacity_keys,
        ] {
            channel(keys, None, by);
        }
        for e in effects {
            e.renumber(by);
        }
        for g in grade.iter_mut().chain(pre_clip_grade) {
            g.renumber(by);
        }
        if let Some(s) = input_sizing {
            s.renumber(by);
        }
        if let Some(f) = follow {
            f.renumber(by);
        }
    }
}

impl PathFollow {
    fn renumber(&mut self, by: &dyn Renumber) {
        let PathFollow {
            on: _,
            clip: _,
            node: _,
            pattern: _,
            position: _,
            scale: _,
            rotation: _,
            relative: _,
            offset: _,
            reference,
        } = self;
        *reference = reference.map(|t| by.time(t));
    }
}

impl InputSizing {
    fn renumber(&mut self, by: &dyn Renumber) {
        let InputSizing { values: _, keys } = self;
        marks(keys, |k| &mut k.frame, by);
    }
}

impl Effect {
    pub fn renumber(&mut self, by: &dyn Renumber) {
        let Effect {
            on: _,
            kind: _,
            blend: _,
            use_alpha: _,
            render_cache: _,
            mask,
            keys,
        } = self;
        for k in keys {
            k.renumber(by);
        }
        if let Some(m) = mask {
            m.renumber(by);
        }
    }
}

impl EffectKeys {
    fn renumber(&mut self, by: &dyn Renumber) {
        let (keys, y) = self.channel();
        channel(keys, y, by);
    }
}

impl EffectMask {
    fn renumber(&mut self, by: &dyn Renumber) {
        let EffectMask {
            on: _,
            shape: _,
            center: _,
            size: _,
            points: _,
            rotation: _,
            soft: _,
            invert: _,
            follow,
        } = self;
        if let Some(f) = follow {
            f.renumber(by);
        }
    }
}

impl Grade {
    pub fn renumber(&mut self, by: &dyn Renumber) {
        let Grade {
            nodes,
            output: _,
            alpha: _,
            layers,
            kept_layers,
        } = self;
        for d in nodes {
            d.renumber(by);
        }
        for layer in layers.iter_mut().chain(kept_layers) {
            layer.renumber(by);
        }
    }
}

impl CopiedKey {
    pub(crate) fn renumber(&mut self, by: &dyn Renumber) {
        let CopiedKey {
            param: _,
            kind: _,
            offset,
            value: _,
            ease: _,
            in_handle,
            out_handle,
            in_point: _,
            out_point: _,
        } = self;
        let was = *offset;
        *offset = by.key(was);
        if let Some(h) = in_handle {
            h.frames *= by.ratio(was - 1);
        }
        if let Some(h) = out_handle {
            h.frames *= by.ratio(was + 1);
        }
    }
}

impl CopiedNode {
    pub fn renumber(&mut self, by: &dyn Renumber) {
        let CopiedNode {
            values: _,
            keys,
            label: _,
            on: _,
            animated: _,
            key: _,
            key_input: _,
            qualifier: _,
            windows,
            effect,
            shared: _,
        } = self;
        marks(keys, |k| &mut k.frame, by);
        for w in windows {
            w.renumber(by);
        }
        if let Some(e) = effect {
            e.renumber(by);
        }
    }
}

impl GradeNode {
    pub(crate) fn renumber(&mut self, by: &dyn Renumber) {
        let GradeNode {
            tool,
            inputs: _,
            on: _,
            place: _,
            label: _,
            keys,
            animated: _,
            key: _,
            key_from: _,
            key_input: _,
            qualifier: _,
            locked: _,
            auto_key: _,
            windows,
            magic_mask,
            effect,
            shared: _,
        } = self;
        match tool {
            GradeTool::Compound { grade } => grade.renumber(by),
            GradeTool::Corrector(_)
            | GradeTool::ParallelMixer
            | GradeTool::LayerMixer { .. }
            | GradeTool::KeyMixer { .. }
            | GradeTool::Splitter
            | GradeTool::Combiner
            | GradeTool::Matte(_) => {}
        }
        marks(keys, |k| &mut k.frame, by);
        for w in windows {
            w.renumber(by);
        }
        if let Some(m) = magic_mask {
            m.renumber(by.tracked());
        }
        if let Some(e) = effect {
            e.renumber(by);
        }
    }
}

impl GradeWindow {
    pub(crate) fn renumber(&mut self, by: &dyn Renumber) {
        let GradeWindow {
            shape: _,
            on: _,
            name: _,
            invert: _,
            mask: _,
            size: _,
            aspect: _,
            pan: _,
            tilt: _,
            rotate: _,
            opacity: _,
            track,
            follow,
            moves,
            keys,
            auto_key: _,
        } = self;
        if let Some(t) = track {
            t.renumber(by.tracked());
        }
        if let Some(f) = follow {
            f.renumber(by);
        }
        marks(moves, |m| &mut m.frame, by.tracked());
        marks(keys, |k| &mut k.frame, by);
    }
}

impl WindowTrack {
    fn renumber(&mut self, by: &dyn Renumber) {
        let WindowTrack { first, matrices } = self.clone();
        let Some(more) = (matrices.len() as i64).checked_sub(1).filter(|n| *n >= 0) else {
            self.first = by.key(first);
            return;
        };
        let (lo, hi) = by.reach(first, first + more);
        self.first = lo;
        let same = |n: i64| by.seen(n) == (n - lo + first) as f64;
        if hi - lo == more && (lo..=hi).all(same) {
            return;
        }
        let old = WindowTrack { first, matrices };
        let filled = |f: f64| old.matrices[(f as i64 - first) as usize].is_some();
        let shown = |n: i64| {
            let at = by.seen(n).clamp(first as f64, (first + more) as f64);
            let ends = n == lo || n == hi;
            (ends || (filled(at.floor()) && filled(at.ceil()))).then(|| old.between(at))?
        };
        self.matrices = Arc::new((lo..=hi).map(shown).collect());
    }
}

struct Shown(BTreeMap<i64, Vec<i64>>);

impl Shown {
    fn of(by: &dyn Renumber, first: i64, last: i64) -> Self {
        let (lo, hi) = by.reach(first, last);
        let mut out: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
        for n in lo..=hi {
            out.entry((by.seen(n) + TIME_EPS).floor() as i64)
                .or_default()
                .push(n);
        }
        Self(out)
    }

    fn frames(&self, f: i64) -> &[i64] {
        self.0.get(&f).map_or(&[], Vec::as_slice)
    }

    fn near(&self, f: i64) -> (i64, i64) {
        let next = self.0.range(f..).next();
        let (old, all) = next.or_else(|| self.0.last_key_value()).expect("a frame");
        ((old - f).abs(), all[0])
    }

    fn place(&self, f: i64) -> i64 {
        self.near(f).1
    }

    fn span(&self, [a, b]: [i64; 2]) -> [i64; 2] {
        let end = self.frames(b).last().copied();
        let (a, b) = (self.place(a), end.unwrap_or_else(|| self.place(b)));
        [a.min(b), a.max(b)]
    }
}

impl MagicMask {
    fn renumber(&mut self, by: &dyn Renumber) {
        let MagicMask {
            clicks,
            invert: _,
            quality: _,
            finesse: _,
            reference,
            tracked,
            current,
            maps,
            strokes,
        } = self;
        let used: Vec<i64> = (clicks.iter().map(|c| c.frame))
            .chain(maps.iter().map(|m| m.frame))
            .chain(strokes.iter().map(|s| s.frame))
            .chain(*reference)
            .chain(tracked.iter().chain(&*current).flatten().copied())
            .collect();
        let (Some(first), Some(last)) = (used.iter().min(), used.iter().max()) else {
            return;
        };
        let shown = Shown::of(by, *first, *last);
        let mut nearest: HashMap<(i64, u32), (i64, i64)> = HashMap::new();
        for c in clicks.iter() {
            let (away, n) = shown.near(c.frame);
            let one = nearest.entry((n, c.subject)).or_insert((away, c.frame));
            *one = (*one).min((away, c.frame));
        }
        clicks.retain_mut(|c| {
            let was = c.frame;
            c.frame = shown.place(was);
            nearest[&(c.frame, c.subject)].1 == was
        });
        *maps = (maps.iter())
            .flat_map(|m| {
                let from = shown.place(m.from.unwrap_or(m.frame));
                shown.frames(m.frame).iter().map(move |n| MaskMap {
                    frame: *n,
                    from: (from != *n).then_some(from),
                    ..m.clone()
                })
            })
            .collect();
        let drawn = |most: usize| -> Vec<MaskStroke> {
            let on = |s: &MaskStroke| shown.frames(s.frame).iter().take(most);
            let each = strokes.iter().flat_map(|s| {
                on(s).map(|n| MaskStroke {
                    frame: *n,
                    ..s.clone()
                })
            });
            each.collect()
        };
        let all = drawn(usize::MAX);
        *strokes = match all.len() > MOST_STROKES {
            true => drawn(1),
            false => all,
        };
        *reference = reference.map(|f| shown.place(f));
        *tracked = tracked.map(|range| shown.span(range));
        *current = current.map(|range| shown.span(range));
    }
}
