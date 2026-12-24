use crate::loudness::{HISTORY_POINTS, LoudnessPoint, MOMENTARY_STEPS, MeteredBus, SHORT_STEPS};
use crate::model::{BusOrTrack, TimelineId};

const GROUP: usize = 8;

const PART: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reach {
    low: f32,
    high: f32,
}

impl Reach {
    const NONE: Self = Self {
        low: f32::INFINITY,
        high: f32::NEG_INFINITY,
    };

    fn of(lufs: Option<f64>) -> Self {
        lufs.map_or(Self::NONE, |l| Self {
            low: l as f32,
            high: l as f32,
        })
    }

    fn join(self, other: Self) -> Self {
        Self {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
        }
    }

    pub fn ends(self) -> Option<(f32, f32)> {
        (self.low <= self.high).then_some((self.low, self.high))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveSpan {
    pub integrated: Reach,
    pub momentary: Reach,
    pub short: Reach,
}

impl CurveSpan {
    const NONE: Self = Self {
        integrated: Reach::NONE,
        momentary: Reach::NONE,
        short: Reach::NONE,
    };

    fn of(point: LoudnessPoint) -> Self {
        Self {
            integrated: Reach::of(point.integrated),
            momentary: Reach::of(point.momentary),
            short: Reach::of(point.short),
        }
    }

    fn join(self, other: Self) -> Self {
        Self {
            integrated: self.integrated.join(other.integrated),
            momentary: self.momentary.join(other.momentary),
            short: self.short.join(other.short),
        }
    }

    fn joined(spans: &[Self]) -> Self {
        spans.iter().copied().fold(Self::NONE, Self::join)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    point: LoudnessPoint,
    momentary: bool,
    short: bool,
}

impl CurvePoint {
    pub fn after(point: LoudnessPoint, steps: usize, from_start: bool) -> Self {
        Self {
            point,
            momentary: from_start || steps >= MOMENTARY_STEPS,
            short: from_start || steps >= SHORT_STEPS,
        }
    }

    fn over(self, old: CurveSpan) -> CurveSpan {
        let mut span = CurveSpan::of(self.point);
        if !self.momentary {
            span.momentary = old.momentary;
            if self.point.integrated.is_none() {
                span.integrated = old.integrated;
            }
        }
        if !self.short {
            span.short = old.short;
        }
        span
    }
}

fn put(level: &mut Vec<CurveSpan>, at: usize, span: CurveSpan) {
    if level.len() <= at {
        level.resize(at + 1, CurveSpan::NONE);
    }
    level[at] = span;
}

#[derive(Debug, Clone, Default)]
pub struct BusCurves {
    levels: Vec<Vec<CurveSpan>>,
    written: Vec<u64>,
}

impl BusCurves {
    pub fn len(&self) -> usize {
        self.levels.first().map_or(0, Vec::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn last_write(&self, a: usize, b: usize) -> Option<u64> {
        let end = b.div_ceil(PART).min(self.written.len());
        let parts = self.written.get(a / PART..end)?;
        parts.iter().copied().max().filter(|&n| n > 0)
    }

    fn write(&mut self, no: u64, from: usize, points: impl IntoIterator<Item = CurvePoint>) {
        if self.levels.is_empty() {
            self.levels.push(Vec::new());
        }
        let mut to = from;
        for point in (points.into_iter()).take(HISTORY_POINTS.saturating_sub(from)) {
            let old = self.levels[0].get(to).copied().unwrap_or(CurveSpan::NONE);
            put(&mut self.levels[0], to, point.over(old));
            to += 1;
        }
        if from < to {
            let parts = from / PART..to.div_ceil(PART);
            self.written.resize(self.written.len().max(parts.end), 0);
            self.written[parts].fill(no);
        }
        let (mut a, mut b) = (from, to);
        let mut depth = 0;
        while a < b && self.levels[depth].len() > 1 {
            if depth + 1 == self.levels.len() {
                self.levels.push(Vec::new());
                (a, b) = (0, self.levels[depth].len());
            }
            (a, b) = (a / GROUP, b.div_ceil(GROUP));
            let (below, above) = self.levels.split_at_mut(depth + 1);
            let below = &below[depth];
            for k in a..b {
                let end = ((k + 1) * GROUP).min(below.len());
                put(&mut above[0], k, CurveSpan::joined(&below[k * GROUP..end]));
            }
            depth += 1;
        }
    }

    pub fn over(&self, a: usize, b: usize) -> CurveSpan {
        let (mut a, mut b) = (a, b.min(self.len()));
        let mut sum = CurveSpan::NONE;
        for level in &self.levels {
            if a >= b {
                break;
            }
            let (x, y) = (a.next_multiple_of(GROUP), b / GROUP * GROUP);
            if x >= y {
                return sum.join(CurveSpan::joined(&level[a..b]));
            }
            sum = (sum.join(CurveSpan::joined(&level[a..x]))).join(CurveSpan::joined(&level[y..b]));
            (a, b) = (x / GROUP, y / GROUP);
        }
        sum
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewPoint {
    pub bus: BusOrTrack,
    pub at: usize,
    pub point: CurvePoint,
}

#[derive(Debug, Clone, Default)]
pub struct LoudnessCurves {
    timeline: Option<TimelineId>,
    writes: u64,
    buses: Vec<(BusOrTrack, BusCurves)>,
}

impl LoudnessCurves {
    pub fn of(&self, timeline: TimelineId, bus: BusOrTrack) -> Option<&BusCurves> {
        if self.timeline != Some(timeline) {
            return None;
        }
        let (_, curves) = self.buses.iter().find(|(id, _)| *id == bus)?;
        Some(curves)
    }

    pub fn clear(&mut self) {
        self.buses.clear();
    }

    pub fn write(
        &mut self,
        timeline: TimelineId,
        bus: BusOrTrack,
        from: usize,
        points: impl IntoIterator<Item = CurvePoint>,
    ) {
        if self.timeline.replace(timeline) != Some(timeline) {
            self.clear();
        }
        let at = (self.buses.iter().position(|(id, _)| *id == bus)).unwrap_or_else(|| {
            self.buses.push((bus, BusCurves::default()));
            self.buses.len() - 1
        });
        self.writes += 1;
        self.buses[at].1.write(self.writes, from, points);
    }

    pub fn add(&mut self, timeline: TimelineId, buses: &[MeteredBus], points: Vec<NewPoint>) {
        if points.is_empty() {
            return;
        }
        (self.buses).retain(|(id, _)| buses.iter().any(|b| b.bus == Some(*id)));
        for p in points {
            self.write(timeline, p.bus, p.at, [p.point]);
        }
    }
}
