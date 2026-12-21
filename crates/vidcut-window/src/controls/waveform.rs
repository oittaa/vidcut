use eframe::egui::{Color32, Painter, Rect, Stroke, pos2};

use crate::controls::theme;

pub(crate) fn wave_columns(
    painter: &Painter,
    rect: Rect,
    style: vidcut_commands::WaveformStyle,
    column_at: impl Fn(f32) -> Option<vidcut_project::waveform::Column>,
) {
    let visible = painter.clip_rect().intersect(rect);
    if visible.width() <= 0.0 {
        return;
    }
    let colors = theme::colors();
    let band_colors = theme::waveform_bands(style, colors.audio);
    let mut x = visible.left().floor();
    while x < visible.right() {
        if let Some(col) = column_at(x) {
            paint_wave_column(
                painter,
                x + 0.5,
                column_bounds(rect, true, (col.lo, col.hi)),
                col.bands,
                band_colors,
                colors.waveform,
            );
        }
        x += 1.0;
    }
}

pub(crate) fn band_fractions(bands: [f32; 3]) -> Option<(f32, f32)> {
    let low = bands[0].max(0.0);
    let mid = bands[1].max(0.0) * 1.25;
    let high = bands[2].max(0.0) * 1.8;
    let total = low + mid + high;
    if total <= 0.0 {
        return None;
    }
    let f_low = low / total;
    let f_mid = (low + mid) / total;
    Some((f_low, f_mid))
}

pub(crate) fn paint_wave_column(
    painter: &Painter,
    x: f32,
    (top, bottom, anchor): (f32, f32, f32),
    bands: [f32; 3],
    colors: Option<[Color32; 3]>,
    fallback: Color32,
) {
    let Some(([low_c, mid_c, high_c], (f_low, f_mid))) = colors.zip(band_fractions(bands)) else {
        painter.line_segment([pos2(x, top), pos2(x, bottom)], Stroke::new(1.0, fallback));
        return;
    };
    let span = |frac: f32| {
        [
            pos2(x, anchor + (top - anchor) * frac),
            pos2(x, anchor + (bottom - anchor) * frac),
        ]
    };
    if f_mid < 1.0 {
        painter.line_segment([pos2(x, top), pos2(x, bottom)], Stroke::new(1.0, high_c));
    }
    if f_mid > f_low {
        painter.line_segment(span(f_mid), Stroke::new(1.0, mid_c));
    }
    if f_low > 0.0 {
        painter.line_segment(span(f_low), Stroke::new(1.0, low_c));
    }
}

pub(crate) fn column_bounds(rect: Rect, centered: bool, (lo, hi): (f32, f32)) -> (f32, f32, f32) {
    match centered {
        true => {
            let (mid, half) = (rect.center().y, (rect.height() / 2.0 - 1.0).max(0.0));
            let (top, bottom) = (mid - hi * half, mid - lo * half + 0.5);
            (top, bottom, mid.clamp(top.min(bottom), top.max(bottom)))
        }
        false => {
            let peak = hi.abs().max(lo.abs());
            let top = rect.bottom() - peak * (rect.height() - 1.0).max(0.0);
            (top, rect.bottom(), rect.bottom())
        }
    }
}

pub(crate) fn playhead(painter: &Painter, x: f32, ruler: Rect, bottom: f32, color: Color32) {
    theme::playhead_glow(painter, [pos2(x, ruler.top()), pos2(x, bottom)], color);
    painter.line_segment(
        [pos2(x, ruler.top()), pos2(x, bottom)],
        Stroke::new(1.5, color),
    );
    painter.add(eframe::egui::Shape::convex_polygon(
        vec![
            pos2(x - 5.0, ruler.top()),
            pos2(x + 5.0, ruler.top()),
            pos2(x, ruler.top() + 7.0),
        ],
        color,
        Stroke::NONE,
    ));
}
