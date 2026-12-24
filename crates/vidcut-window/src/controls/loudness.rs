use eframe::egui::Color32;
use vidcut_project::loudness::INTEGRATED_TOLERANCE;
use vidcut_project::model::LoudnessScale;

use crate::bridge::Snapshot;
use crate::controls::theme;

pub(crate) const LOW: Color32 = Color32::from_rgb(90, 150, 230);

pub(crate) const WITHIN: Color32 = Color32::from_rgb(220, 200, 60);

pub(crate) const HIGH: Color32 = Color32::from_rgb(225, 70, 60);

pub(crate) struct Scale {
    target: f64,
    low: f64,
    high: f64,
    absolute: bool,
}

impl Scale {
    pub(crate) fn new(target: f64, scale: LoudnessScale, absolute: bool) -> Self {
        let (low, high) = scale.span();
        Self {
            target,
            low,
            high,
            absolute,
        }
    }

    pub(crate) fn lu(&self, lufs: Option<f64>) -> Option<f64> {
        lufs.map(|l| l - self.target).filter(|lu| *lu >= self.low)
    }

    pub(crate) fn place(&self, lufs: Option<f64>) -> f32 {
        lufs.map_or(0.0, |l| self.height(l))
    }

    pub(crate) fn height(&self, lufs: f64) -> f32 {
        let lu = lufs - self.target;
        ((lu - self.low) / (self.high - self.low)).clamp(0.0, 1.0) as f32
    }

    pub(crate) fn ends(&self) -> [f64; 3] {
        [self.low, 0.0, self.high].map(|lu| lu + self.target)
    }

    pub(crate) fn text(&self, lufs: Option<f64>) -> String {
        match self.lu(lufs) {
            None => "--".into(),
            Some(lu) if self.absolute => format!("{:.1}", lu + self.target),
            Some(lu) if lu.abs() < 0.05 => "0.0".into(),
            Some(lu) => format!("{lu:+.1}"),
        }
    }

    pub(crate) fn unit(&self) -> &'static str {
        if self.absolute { "LUFS" } else { "LU" }
    }
}

pub(crate) fn integrated_color(lu: Option<f64>) -> Color32 {
    match lu {
        None => theme::colors().text,
        Some(x) if x < -INTEGRATED_TOLERANCE => LOW,
        Some(x) if x > INTEGRATED_TOLERANCE => HIGH,
        Some(_) => WITHIN,
    }
}

pub(crate) fn loudness_scale(snap: &Snapshot) -> (f64, LoudnessScale, bool) {
    let (target, scale) = snap.project().map_or(
        (vidcut_project::loudness::TARGET, LoudnessScale::Ebu9),
        |p| (p.settings.target_loudness, p.settings.loudness_scale),
    );
    (target, scale, snap.loudness_absolute)
}
