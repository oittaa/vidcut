#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub label: String,
    pub at: [f32; 2],
    pub align: [f32; 2],
    pub shift: [f32; 2],
    pub color: Option<[u8; 3]>,
}

pub const CURVE_HIST_BINS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShotsOf {
    Clip(crate::model::ClipId),
    Timeline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotsWanted {
    pub of: ShotsOf,
    pub height: u32,
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveHistWanted {
    pub of: ShotsOf,
    pub node: u32,
    pub output: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CurveHistogramBins {
    pub rgb_y: [[f32; CURVE_HIST_BINS]; 4],
    pub hue: [f32; CURVE_HIST_BINS],
    pub sat: [f32; CURVE_HIST_BINS],
}
