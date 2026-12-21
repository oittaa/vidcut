use std::any::Any;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use eframe::egui::Color32;
use eframe::wgpu;
use vidcut_project::model::{ClipNo, RowNo, SubtitleTrackId};

use super::gpu::{Gpu, Store};
use super::scene::{NONE, frame};

const CUT: u32 = 1;
const FLAG: u32 = 2;
const CUE: u32 = 3;
const SPEAKER: u32 = 4;
const CHOSEN: u32 = 5;
const KEYED: u32 = 6;
const VOLUME_KEY: u32 = 7;
const DOT: u32 = 8;
const HATCHED: u32 = 9;
const STRIPED: u32 = 10;

const RETIMED: u32 = 1 << 4;
const PICTURED: u32 = 1 << 5;
const NOTED: u32 = 1 << 6;
const BENT: u32 = 1 << 7;
const LANE: u32 = 8;
const LANES: u32 = 20;
const MOST_LANES: usize = (1 << (LANES - LANE)) - 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub(in crate::panels::timeline) struct Item {
    start: i32,
    end: i32,
    at: i32,
    part: f32,
    level: f32,
    shape: u32,
    color: [u8; 4],
    no: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::panels::timeline) enum Of {
    Cuts(RowNo),
    SoundCuts(RowNo),
    Keys(RowNo),
    PartKeys(RowNo),
    Cues(SubtitleTrackId),
    Markers,
    CacheLine,
    Boring(RowNo),
    Silence(RowNo),
    Automation(RowNo),
}

#[derive(Debug, Clone, Copy)]
pub(in crate::panels::timeline) struct Lane {
    pub(in crate::panels::timeline) at: usize,
    pub(in crate::panels::timeline) of: usize,
}

#[derive(Debug, Clone, Copy, Default)]
pub(in crate::panels::timeline) struct Keyed {
    pub(in crate::panels::timeline) pictured: bool,
    pub(in crate::panels::timeline) retimed: bool,
    pub(in crate::panels::timeline) bent: bool,
}

impl Item {
    fn new(shape: u32, (start, end): (i64, i64), color: Color32) -> Self {
        Self {
            start: frame(start),
            end: frame(end),
            at: frame(start),
            part: 0.0,
            level: 0.0,
            shape,
            color: color.to_array(),
            no: NONE,
        }
    }

    pub(in crate::panels::timeline) fn cut(span: (i64, i64), at: i64) -> Self {
        Self {
            at: frame(at),
            ..Self::new(CUT, span, Color32::WHITE)
        }
    }

    pub(in crate::panels::timeline) fn marker(at: i64, color: Color32, noted: bool) -> Self {
        let noted = if noted { NOTED } else { 0 };
        Self::new(FLAG | noted, (at, at), color)
    }

    fn in_lane(shape: u32, span: (i64, i64), lane: Lane, color: Color32) -> Self {
        let of = lane.of.clamp(1, MOST_LANES);
        let at = lane.at.min(of - 1);
        let lane = (at as u32) << LANE | (of as u32) << LANES;
        Self::new(shape | lane, span, color)
    }

    pub(in crate::panels::timeline) fn cue(span: (i64, i64), lane: Lane, color: Color32) -> Self {
        Self::in_lane(CUE, span, lane, color)
    }

    pub(in crate::panels::timeline) fn speaker(
        span: (i64, i64),
        lane: Lane,
        color: Color32,
    ) -> Self {
        Self::in_lane(SPEAKER, span, lane, color)
    }

    pub(in crate::panels::timeline) fn chosen(
        span: (i64, i64),
        lane: Lane,
        color: Color32,
    ) -> Self {
        Self::in_lane(CHOSEN, span, lane, color)
    }

    pub(in crate::panels::timeline) fn keyed(
        span: (i64, i64),
        no: ClipNo,
        how: Keyed,
        color: Color32,
    ) -> Self {
        let flags = [
            (how.pictured, PICTURED),
            (how.retimed, RETIMED),
            (how.bent, BENT),
        ];
        let shape = flags.iter().filter(|f| f.0).fold(KEYED, |s, f| s | f.1);
        Self {
            no: no.index() as u32,
            ..Self::new(shape, span, color)
        }
    }

    pub(in crate::panels::timeline) fn volume_key(
        span: (i64, i64),
        no: ClipNo,
        time: f64,
        level: f64,
    ) -> Self {
        let whole = time.floor();
        Self {
            at: frame(whole as i64),
            part: (time - whole) as f32,
            level: level as f32,
            no: no.index() as u32,
            ..Self::new(VOLUME_KEY, span, Color32::WHITE)
        }
    }

    pub(in crate::panels::timeline) fn dot(at: i64, level: f64, color: Color32) -> Self {
        Self {
            level: level as f32,
            ..Self::new(DOT, (at, at), color)
        }
    }

    pub(in crate::panels::timeline) fn filled(
        span: (i64, i64),
        least: f32,
        color: Color32,
    ) -> Self {
        Self {
            level: least,
            ..Self::new(0, span, color)
        }
    }

    pub(in crate::panels::timeline) fn hatched(span: (i64, i64), color: Color32) -> Self {
        Self::new(HATCHED, span, color)
    }

    pub(in crate::panels::timeline) fn striped(span: (i64, i64), color: Color32) -> Self {
        Self::new(STRIPED, span, color)
    }
}

pub(in crate::panels::timeline) struct List {
    from: Box<dyn Any>,
    items: Vec<Item>,
    longest: i64,
    pub(in crate::panels::timeline) store: Store<Item>,
    pub(in crate::panels::timeline) bound: Option<(u64, wgpu::BindGroup)>,
    pub(in crate::panels::timeline) used: u64,
}

impl List {
    pub(in crate::panels::timeline) fn new(gpu: &Gpu) -> Self {
        Self {
            from: Box::new(()),
            items: Vec::new(),
            longest: 0,
            store: Store::new(gpu, "timeline items"),
            bound: None,
            used: 0,
        }
    }

    pub(in crate::panels::timeline) fn from<S: 'static>(&self) -> Option<&S> {
        self.from.downcast_ref()
    }

    pub(in crate::panels::timeline) fn fill<S: 'static>(
        &mut self,
        gpu: &Gpu,
        from: S,
        mut items: Vec<Item>,
    ) {
        self.from = Box::new(from);
        items.sort_by_key(|x| x.start);
        let lengths = items.iter().map(|x| i64::from(x.end) - i64::from(x.start));
        self.longest = lengths.max().unwrap_or(0);
        if items != self.items {
            items.push(Item::zeroed());
            self.store.write(gpu, &items, 0..items.len());
            items.pop();
            self.items = items;
        }
    }

    pub(in crate::panels::timeline) fn range(&self, (a, b): (i64, i64)) -> Range<usize> {
        let start = |x: &Item| i64::from(x.start);
        let first = self.items.partition_point(|x| start(x) + self.longest < a);
        let last = self.items.partition_point(|x| start(x) <= b);
        first..last.max(first)
    }
}
