use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use vidcut_settings::themes::{self, Buttons, Fonts, Rgba, Style, Theme};

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Shape, Stroke, TextStyle, Visuals,
    pos2, vec2,
};

use vidcut_project::lookup;

pub(crate) const KEY_ON: Color32 = Color32::from_rgb(240, 140, 0);
pub(crate) const SPEED_KEY_ON: Color32 = Color32::from_rgb(230, 50, 50);
pub(crate) const LANE_LINE: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 60);
pub(crate) const WINDOW_ON: Color32 = Color32::from_rgb(220, 50, 50);
pub(crate) const SOLO_SAFE: Color32 = Color32::from_rgb(70, 130, 230);
pub(crate) const AUTOMATION: Color32 = Color32::from_rgb(90, 220, 120);
pub(crate) const RECORDING: Color32 = Color32::from_rgb(235, 70, 60);
pub(crate) const TRIM: Color32 = Color32::from_rgb(235, 200, 60);
pub(crate) const REMOTE_LINK: Color32 = Color32::from_rgb(235, 110, 170);
pub(crate) const ACTIVE_ORANGE: Color32 = Color32::from_rgb(235, 130, 35);

pub(crate) type Colors = themes::Colors<Color32>;

thread_local! {
    static CURRENT: RefCell<(Rc<Theme>, Colors)> = RefCell::new(dressed(themes::default_theme()));
    static FONTS: RefCell<Option<Fonts>> = const { RefCell::new(None) };
}

fn egui_color(c: Rgba) -> Color32 {
    let [r, g, b, a] = c.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn dressed(theme: &Theme) -> (Rc<Theme>, Colors) {
    (Rc::new(theme.clone()), theme.colors.map(egui_color))
}

pub(crate) fn current() -> Rc<Theme> {
    CURRENT.with(|t| t.borrow().0.clone())
}

pub(crate) fn colors() -> Colors {
    CURRENT.with(|t| t.borrow().1)
}

pub(crate) fn waveform_bands(
    style: vidcut_commands::WaveformStyle,
    bg: Color32,
) -> Option<[Color32; 3]> {
    let c = colors();
    match style {
        vidcut_commands::WaveformStyle::Classic => None,
        vidcut_commands::WaveformStyle::Spectral => {
            Some([c.waveform_low, c.waveform_mid, c.waveform_high])
        }
        vidcut_commands::WaveformStyle::Tonal => Some(tonal_bands(bg)),
    }
}

fn tonal_bands(bg: Color32) -> [Color32; 3] {
    let luma =
        (0.2126 * f32::from(bg.r()) + 0.7152 * f32::from(bg.g()) + 0.0722 * f32::from(bg.b()))
            / 255.0;
    if luma >= 0.65 {
        [
            Color32::from_rgb(32, 36, 42),
            Color32::from_rgb(96, 102, 112),
            Color32::from_rgb(154, 160, 170),
        ]
    } else {
        [
            Color32::from_rgb(36, 38, 42),
            Color32::from_rgb(186, 190, 196),
            Color32::from_rgb(248, 250, 252),
        ]
    }
}

pub(crate) fn clip_corners() -> CornerRadius {
    CornerRadius::same(current().shape.clips)
}

pub(crate) fn apply(ctx: &egui::Context, theme: &Theme) {
    CURRENT.with(|t| *t.borrow_mut() = dressed(theme));
    if FONTS.with(|f| f.borrow().as_ref() != Some(&theme.fonts)) {
        ctx.set_fonts(font_definitions(&theme.fonts));
        FONTS.with(|f| *f.borrow_mut() = Some(theme.fonts.clone()));
    }
    let style = Arc::new(style(theme));
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

fn style(t: &Theme) -> egui::Style {
    let (s, f) = (&t.shape, &t.fonts);
    let mut style = egui::Style {
        visuals: visuals(t),
        ..Default::default()
    };
    style.spacing.item_spacing = vec2(s.spacing[0], s.spacing[1]);
    style.spacing.button_padding = vec2(s.button_padding[0], s.button_padding[1]);
    style.spacing.interact_size.y = s.button_height;
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(f.small)),
        (TextStyle::Body, FontId::proportional(f.size)),
        (TextStyle::Button, FontId::proportional(f.size)),
        (TextStyle::Heading, FontId::proportional(f.heading)),
        (TextStyle::Monospace, FontId::monospace(f.mono_size)),
    ]
    .into();
    style
}

fn visuals(t: &Theme) -> Visuals {
    let (c, s) = (&t.colors.map(egui_color), &t.shape);
    let mut v = if t.light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    v.panel_fill = c.panel;
    v.window_fill = c.panel;
    v.extreme_bg_color = c.field;
    v.code.bg_color = c.field;
    v.faint_bg_color = c.faint;
    v.override_text_color = None;
    v.selection.bg_fill = c.selection;
    v.selection.stroke = Stroke::new(1.0, c.selected_text);
    v.hyperlink_color = c.accent;
    v.window_stroke = Stroke::new(1.0, c.line);
    v.window_corner_radius = CornerRadius::same(s.windows);
    v.menu_corner_radius = CornerRadius::same(s.menus);
    let i8 = |n: u8| i8::try_from(n).unwrap_or(i8::MAX);
    let [x, y, blur] = s.shadow;
    v.window_shadow = egui::Shadow {
        offset: [i8(x), i8(y)],
        blur,
        spread: 0,
        color: c.shadow,
    };
    v.popup_shadow = egui::Shadow {
        offset: [i8(x / 2), i8(y / 2)],
        blur: blur / 2,
        spread: 0,
        color: c.shadow,
    };
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = c.panel;
    w.noninteractive.weak_bg_fill = c.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, c.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, c.text);
    w.noninteractive.corner_radius = CornerRadius::same(s.corners);
    for (state, fill) in [
        (&mut w.inactive, c.button),
        (&mut w.hovered, c.button_hovered),
        (&mut w.active, c.button_pressed),
        (&mut w.open, c.button_pressed),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, c.button_line);
        state.fg_stroke = Stroke::new(1.0, c.text);
        state.corner_radius = CornerRadius::same(s.corners);
    }
    match s.buttons {
        Buttons::Filled => w.inactive.bg_stroke = Stroke::NONE,
        Buttons::Outlined => w.inactive.weak_bg_fill = Color32::TRANSPARENT,
        Buttons::Flat => {
            w.inactive.weak_bg_fill = Color32::TRANSPARENT;
            w.inactive.bg_stroke = Stroke::NONE;
        }
    }
    v
}

#[cfg(windows)]
const SYSTEM_UI: &[&str] = &["Segoe UI Variable", "Segoe UI"];
#[cfg(target_os = "macos")]
const SYSTEM_UI: &[&str] = &[
    "SF Pro",
    "SF Pro Text",
    "System Font",
    ".SF NS",
    "Helvetica Neue",
];
#[cfg(not(any(windows, target_os = "macos")))]
const SYSTEM_UI: &[&str] = &[
    "Ubuntu Sans",
    "Adwaita Sans",
    "Cantarell",
    "Noto Sans",
    "DejaVu Sans",
];

#[cfg(windows)]
const SYSTEM_MONO: &[&str] = &["Cascadia Mono", "Consolas"];
#[cfg(target_os = "macos")]
const SYSTEM_MONO: &[&str] = &["SF Mono", "Menlo"];
#[cfg(not(any(windows, target_os = "macos")))]
const SYSTEM_MONO: &[&str] = &[
    "Ubuntu Sans Mono",
    "Ubuntu Mono",
    "Adwaita Mono",
    "Noto Sans Mono",
    "DejaVu Sans Mono",
];

fn font_definitions(f: &Fonts) -> egui::FontDefinitions {
    let mut defs = egui::FontDefinitions::default();
    add_phosphor(&mut defs);
    add_fallback(&mut defs);
    for (family, wanted, system, fallback) in [
        (FontFamily::Proportional, &f.ui, SYSTEM_UI, "Geist"),
        (FontFamily::Monospace, &f.mono, SYSTEM_MONO, "Geist Mono"),
    ] {
        if wanted.is_empty() {
            continue;
        }
        let names = wanted.iter().flat_map(|w| match w.as_str() {
            "system" => system.to_vec(),
            name => vec![name],
        });
        if let Some((name, data)) = names
            .chain([fallback])
            .find_map(|name| font(name).map(|data| (name, data)))
        {
            let key = format!("theme {name}");
            defs.font_data.insert(key.clone(), Arc::new(data));
            defs.families.entry(family).or_default().insert(0, key);
        }
    }
    defs
}

fn add_phosphor(defs: &mut egui::FontDefinitions) {
    let name = "phosphor";
    defs.font_data.insert(
        name.into(),
        Arc::new(egui::FontData::from_static(
            egui_phosphor::Variant::Regular.font_bytes(),
        )),
    );
    let mut keys = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    keys.insert(keys.len().min(1), name.into());
    defs.families.insert(FontFamily::Name(name.into()), keys);
    if let Some(font_keys) = defs.families.get_mut(&FontFamily::Proportional) {
        let at = font_keys.len().min(1);
        font_keys.insert(at, name.into());
    }
}

fn add_fallback(defs: &mut egui::FontDefinitions) {
    let Some(data) = font("Geist") else {
        return;
    };
    let name = "fallback Geist";
    defs.font_data.insert(name.into(), Arc::new(data));
    if let Some(font_keys) = defs.families.get_mut(&FontFamily::Proportional) {
        font_keys.push(name.into());
        font_keys.push("Hack".into());
    }
}

fn font(name: &str) -> Option<egui::FontData> {
    let (y_offset_factor, mut data) = if let Some(bytes) = built_in_font(name) {
        (centering(bytes, 0), egui::FontData::from_static(bytes))
    } else {
        let (owned, index) = installed_font(name)?;
        let y_offset_factor = centering(&owned, index);
        let mut data = egui::FontData::from_owned(owned.into_owned());
        data.index = index;
        (y_offset_factor, data)
    };
    data.tweak = egui::FontTweak {
        y_offset_factor,
        coords: egui::epaint::text::VariationCoords::new([(b"wght", 400.0)]),
        ..Default::default()
    };
    Some(data)
}

fn built_in_font(name: &str) -> Option<&'static [u8]> {
    let files: &shadcn_egui_core::FontFiles = match name {
        "Geist" => &shadcn_egui_font_geist::FONT,
        "Geist Mono" => &shadcn_egui_font_geist_mono::FONT,
        "Space Grotesk" => &shadcn_egui_font_space_grotesk::FONT,
        _ => return None,
    };
    Some(files.face(400).data)
}

fn installed_font(name: &str) -> Option<(Cow<'static, [u8]>, u32)> {
    static DATABASE: OnceLock<fontdb::Database> = OnceLock::new();
    let db = DATABASE.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    });
    let id = db.query(&fontdb::Query {
        families: &[fontdb::Family::Name(name)],
        ..Default::default()
    })?;
    db.with_face_data(id, |data, index| (Cow::Owned(data.to_vec()), index))
}

fn centering(data: &[u8], index: u32) -> f32 {
    use skrifa::MetadataProvider;
    let Ok(font) = skrifa::FontRef::from_index(data, index) else {
        return 0.0;
    };
    let m = font.metrics(
        skrifa::instance::Size::unscaled(),
        skrifa::instance::LocationRef::default(),
    );
    match m.cap_height {
        Some(cap) => capitals_down(
            m.ascent,
            m.descent,
            m.leading,
            cap,
            f32::from(m.units_per_em),
        ),
        None => 0.0,
    }
}

fn capitals_down(ascent: f32, descent: f32, gap: f32, cap: f32, em: f32) -> f32 {
    let line_middle = (ascent - descent + gap) / 2.0;
    let capitals_middle = ascent - cap / 2.0;
    (line_middle - capitals_middle) / em
}

pub(crate) fn bar() -> egui::Frame {
    let t = current();
    let [x, y] = t.shape.bar_padding;
    egui::Frame::new()
        .fill(colors().background)
        .inner_margin(egui::Margin::symmetric(x, y))
}

pub(crate) fn card(fill: Color32) -> egui::Frame {
    let t = current();
    let s = &t.shape;
    let fill = match t.decoration.style {
        Style::Hud | Style::Steel => Color32::TRANSPARENT,
        Style::None | Style::Glow => fill,
    };
    egui::Frame::new()
        .fill(fill)
        .inner_margin(s.padding)
        .outer_margin(s.gap)
        .corner_radius(s.panels)
        .stroke(if s.panel_border {
            Stroke::new(1.0, colors().line)
        } else {
            Stroke::NONE
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deco {
    Bar,
    Status,
    Card,
    Viewer,
}

pub(crate) fn decorated<R>(
    ui: &mut egui::Ui,
    deco: Deco,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let t = current();
    if t.decoration.style == Style::None {
        return add(ui);
    }
    let slot = ui.painter().add(Shape::Noop);
    let max = ui.max_rect();
    let r = add(ui);
    let rect = match deco {
        Deco::Bar | Deco::Status => {
            let [x, y] = t.shape.bar_padding;
            Rect::from_x_y_ranges(max.x_range(), ui.min_rect().y_range())
                .expand2(vec2(f32::from(x), f32::from(y)))
        }
        Deco::Card | Deco::Viewer => max.expand(f32::from(t.shape.padding)),
    };
    ui.painter()
        .set(slot, Shape::Vec(decoration(&t, rect, deco)));
    r
}

pub(crate) fn playhead_glow(painter: &egui::Painter, line: [Pos2; 2], color: Color32) {
    if current().decoration.style == Style::None {
        return;
    }
    for (width, alpha) in [(9.0, 22), (5.0, 50)] {
        painter.line_segment(line, Stroke::new(width, with_alpha(color, alpha)));
    }
}

fn with_alpha(c: Color32, a: u8) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn decoration(t: &Theme, r: Rect, deco: Deco) -> Vec<Shape> {
    let d = &t.decoration;
    let [color, color2, top, bottom, edge] =
        [d.color, d.color2, d.top, d.bottom, d.edge].map(egui_color);
    let mut out = Vec::new();
    match (d.style, deco) {
        (Style::None, _) => {}
        (Style::Glow, Deco::Card) => glow(r, f32::from(t.shape.panels), color, &mut out),
        (Style::Glow, Deco::Viewer) => {
            grid(r.shrink(2.0), color, color2, &mut out);
            glow(r, f32::from(t.shape.panels), color2, &mut out);
        }
        (Style::Glow, Deco::Bar) => {
            let y = r.bottom() - 2.0;
            let (a, b) = (r.left(), r.right());
            out.push(band(
                y,
                a,
                b,
                7.0,
                with_alpha(color, 45),
                with_alpha(color2, 45),
            ));
            out.push(band(y, a, b, 2.0, color, color2));
        }
        (Style::Glow, Deco::Status) => out.push(band(
            r.top() + 1.0,
            r.left(),
            r.right(),
            1.0,
            with_alpha(color2, 140),
            with_alpha(color, 140),
        )),
        (Style::Hud, Deco::Card | Deco::Viewer) => {
            let viewer = deco == Deco::Viewer;
            let fill = if viewer {
                colors().panel_dark
            } else {
                colors().panel
            };
            let points = chamfer(r, d.cut, [true, false, true, false]);
            out.push(Shape::convex_polygon(
                points,
                fill,
                Stroke::new(1.0, with_alpha(color, 90)),
            ));
            brackets(
                r.shrink(3.0),
                16.0,
                color,
                [false, true, false, true],
                &mut out,
            );
            if viewer {
                marks(
                    r.shrink(f32::from(t.shape.padding)),
                    with_alpha(color, 26),
                    &mut out,
                );
                let s = Stroke::new(2.0, color2);
                out.push(Shape::line_segment(
                    [
                        pos2(r.left(), r.top() + d.cut),
                        pos2(r.left() + d.cut, r.top()),
                    ],
                    s,
                ));
                out.push(Shape::line_segment(
                    [
                        pos2(r.right(), r.bottom() - d.cut),
                        pos2(r.right() - d.cut, r.bottom()),
                    ],
                    s,
                ));
            }
        }
        (Style::Hud, Deco::Bar) => {
            let y = r.bottom() - 1.0;
            out.push(Shape::line_segment(
                [pos2(r.left(), y), pos2(r.right(), y)],
                Stroke::new(1.0, with_alpha(color, 110)),
            ));
            let ruler = r.left() + 220.0;
            out.push(Shape::line_segment(
                [pos2(r.left(), y), pos2(ruler, y)],
                Stroke::new(3.0, color),
            ));
            let mut x = ruler + 8.0;
            while x < ruler + 120.0 {
                out.push(Shape::line_segment(
                    [pos2(x, y - 3.0), pos2(x, y)],
                    Stroke::new(1.0, with_alpha(color, 150)),
                ));
                x += 8.0;
            }
            out.push(Shape::line_segment(
                [pos2(r.right() - 80.0, y), pos2(r.right(), y)],
                Stroke::new(3.0, color2),
            ));
        }
        (Style::Hud, Deco::Status) => out.push(Shape::line_segment(
            [r.left_top(), r.right_top()],
            Stroke::new(1.0, with_alpha(color, 80)),
        )),
        (Style::Steel, Deco::Card) => {
            let points = chamfer(r, d.cut, [true; 4]);
            out.push(shaded(&points, top, bottom));
            brushed(r, d.cut, &mut out);
            out.push(Shape::closed_line(points, Stroke::new(1.0, edge)));
        }
        (Style::Steel, Deco::Viewer) => out.push(Shape::convex_polygon(
            chamfer(r, d.cut, [true; 4]),
            colors().panel_dark,
            Stroke::new(1.0, edge),
        )),
        (Style::Steel, Deco::Bar) => {
            let y = r.bottom() - 3.0;
            let line = [pos2(r.left(), y), pos2(r.right(), y)];
            for (width, alpha) in [(16.0, 14), (8.0, 40), (4.0, 120)] {
                out.push(Shape::line_segment(
                    line,
                    Stroke::new(width, with_alpha(color, alpha)),
                ));
            }
            out.push(Shape::line_segment(line, Stroke::new(1.5, color)));
        }
        (Style::Steel, Deco::Status) => {}
    }
    out
}

fn chamfer(r: Rect, cut: f32, corners: [bool; 4]) -> Vec<Pos2> {
    let (l, t, rr, b) = (r.left(), r.top(), r.right(), r.bottom());
    let mut p = Vec::with_capacity(8);
    let mut corner = |on: bool, at: Pos2, before: Pos2, after: Pos2| {
        if on {
            p.extend([before, after]);
        } else {
            p.push(at);
        }
    };
    corner(corners[0], pos2(l, t), pos2(l, t + cut), pos2(l + cut, t));
    corner(
        corners[1],
        pos2(rr, t),
        pos2(rr - cut, t),
        pos2(rr, t + cut),
    );
    corner(
        corners[2],
        pos2(rr, b),
        pos2(rr, b - cut),
        pos2(rr - cut, b),
    );
    corner(corners[3], pos2(l, b), pos2(l + cut, b), pos2(l, b - cut));
    p
}

fn shaded(points: &[Pos2], top: Color32, bottom: Color32) -> Shape {
    let mut mesh = egui::Mesh::default();
    let (y0, y1) = points
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
    let at = |y: f32| top.lerp_to_gamma(bottom, ((y - y0) / (y1 - y0).max(1.0)).clamp(0.0, 1.0));
    let center = points.iter().fold(egui::Vec2::ZERO, |s, p| s + p.to_vec2()) / points.len() as f32;
    mesh.colored_vertex(center.to_pos2(), at(center.y));
    for p in points {
        mesh.colored_vertex(*p, at(p.y));
    }
    let n = points.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    Shape::mesh(mesh)
}

fn brushed(r: Rect, cut: f32, out: &mut Vec<Shape>) {
    let mut y = r.top() + 2.0;
    let mut i = 0u32;
    while y < r.bottom() - 1.0 {
        let inset = (cut - (y - r.top())).max(cut - (r.bottom() - y)).max(0.0) + 1.0;
        let n = i.wrapping_mul(2_654_435_761) >> 27;
        let alpha = 3 + (n % 7) as u8;
        let color = if n.is_multiple_of(2) {
            Color32::from_white_alpha(alpha)
        } else {
            Color32::from_black_alpha(alpha * 2)
        };
        out.push(Shape::line_segment(
            [pos2(r.left() + inset, y), pos2(r.right() - inset, y)],
            Stroke::new(1.0, color),
        ));
        y += 3.0;
        i += 1;
    }
}

fn band(y: f32, x0: f32, x1: f32, width: f32, a: Color32, b: Color32) -> Shape {
    let mut mesh = egui::Mesh::default();
    let h = width / 2.0;
    mesh.colored_vertex(pos2(x0, y - h), a);
    mesh.colored_vertex(pos2(x1, y - h), b);
    mesh.colored_vertex(pos2(x1, y + h), b);
    mesh.colored_vertex(pos2(x0, y + h), a);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    Shape::mesh(mesh)
}

fn glow(r: Rect, radius: f32, color: Color32, out: &mut Vec<Shape>) {
    for (width, alpha) in [(10.0, 12), (6.0, 30), (3.0, 70), (1.2, 230)] {
        out.push(Shape::rect_stroke(
            r,
            radius,
            Stroke::new(width, with_alpha(color, alpha)),
            egui::StrokeKind::Middle,
        ));
    }
}

fn grid(r: Rect, a: Color32, b: Color32, out: &mut Vec<Shape>) {
    let horizon = r.top() + r.height() * 0.58;
    for i in 1..=12 {
        let t = (i as f32 / 12.0).powi(2);
        let y = horizon + (r.bottom() - horizon) * t;
        out.push(Shape::line_segment(
            [pos2(r.left(), y), pos2(r.right(), y)],
            Stroke::new(1.0, with_alpha(a, (30.0 + 90.0 * t) as u8)),
        ));
    }
    let vanish = pos2(r.center().x, horizon);
    for i in -14..=14 {
        let x = r.center().x + i as f32 * r.width() / 9.0;
        out.push(Shape::line_segment(
            [vanish, pos2(x, r.bottom())],
            Stroke::new(1.0, with_alpha(a, 70)),
        ));
    }
    out.push(band(
        horizon,
        r.left(),
        r.right(),
        2.0,
        with_alpha(a, 200),
        with_alpha(b, 200),
    ));
}

fn brackets(r: Rect, len: f32, color: Color32, which: [bool; 4], out: &mut Vec<Shape>) {
    let s = Stroke::new(2.0, color);
    let corners = [
        (r.left_top(), 1.0, 1.0),
        (r.right_top(), -1.0, 1.0),
        (r.right_bottom(), -1.0, -1.0),
        (r.left_bottom(), 1.0, -1.0),
    ];
    for ((c, dx, dy), on) in corners.into_iter().zip(which) {
        if on {
            out.push(Shape::line(
                vec![c + vec2(0.0, dy * len), c, c + vec2(dx * len, 0.0)],
                s,
            ));
        }
    }
}

fn marks(r: Rect, color: Color32, out: &mut Vec<Shape>) {
    let s = Stroke::new(1.0, color);
    let step = 48.0;
    let mut y = r.top() + step / 2.0;
    while y < r.bottom() {
        let mut x = r.left() + step / 2.0;
        while x < r.right() {
            out.push(Shape::line_segment([pos2(x - 3.0, y), pos2(x + 3.0, y)], s));
            out.push(Shape::line_segment([pos2(x, y - 3.0), pos2(x, y + 3.0)], s));
            x += step;
        }
        y += step;
    }
}

pub(crate) fn clip_color(name: &str) -> Option<Color32> {
    lookup::CLIP_COLORS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, [r, g, b])| Color32::from_rgb(*r, *g, *b))
}

pub(crate) fn marker_color(name: &str) -> Color32 {
    match name {
        "red" => Color32::from_rgb(220, 70, 60),
        "green" => Color32::from_rgb(90, 190, 90),
        "yellow" => Color32::from_rgb(230, 200, 60),
        "purple" => Color32::from_rgb(160, 100, 220),
        "cyan" => Color32::from_rgb(80, 200, 210),
        "pink" => Color32::from_rgb(230, 120, 180),
        "fuchsia" => Color32::from_rgb(200, 70, 200),
        "rose" => Color32::from_rgb(230, 110, 130),
        "lavender" => Color32::from_rgb(170, 150, 230),
        "sky" => Color32::from_rgb(120, 190, 240),
        "mint" => Color32::from_rgb(120, 220, 170),
        "lemon" => Color32::from_rgb(240, 240, 120),
        "sand" => Color32::from_rgb(210, 180, 130),
        "cocoa" => Color32::from_rgb(150, 100, 70),
        "cream" => Color32::from_rgb(240, 230, 200),
        _ => Color32::from_rgb(80, 140, 230),
    }
}

pub(crate) fn marquee(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_white_alpha(20));
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, Color32::from_white_alpha(120)),
        egui::StrokeKind::Inside,
    );
}

pub(crate) fn color_title(name: &str) -> String {
    let mut title = name.to_string();
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    title
}

pub(crate) fn same_color<'a>(mut colors: impl Iterator<Item = Option<&'a str>>) -> Option<&'a str> {
    let first = colors.next()??;
    colors.all(|c| c == Some(first)).then_some(first)
}

pub(crate) fn clip_color_menu(ui: &mut egui::Ui, current: Option<&str>) -> Option<String> {
    let mut picked = None;
    for (name, [r, g, b]) in lookup::CLIP_COLORS {
        let title = color_title(name);
        let clicked = ui
            .horizontal(|ui| {
                let (swatch, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(
                    swatch,
                    CornerRadius::same(2),
                    Color32::from_rgb(*r, *g, *b),
                );
                ui.add(egui::Button::selectable(current == Some(*name), title))
                    .clicked()
            })
            .inner;
        if clicked {
            picked = Some(name.to_string());
        }
    }
    ui.separator();
    if ui.button("Clear Color").clicked() {
        picked = Some(String::new());
    }
    picked
}

pub(crate) fn track_color_menu(ui: &mut egui::Ui, current: Option<&str>) -> Option<String> {
    let mut picked = None;
    if ui
        .add(egui::Button::selectable(current.is_none(), "Default Color"))
        .clicked()
    {
        picked = Some(String::new());
    }
    for (name, [r, g, b]) in lookup::track_colors() {
        let title = color_title(name);
        let clicked = ui
            .horizontal(|ui| {
                let (swatch, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(
                    swatch,
                    CornerRadius::same(2),
                    Color32::from_rgb(*r, *g, *b),
                );
                ui.add(egui::Button::selectable(current == Some(*name), title))
                    .clicked()
            })
            .inner;
        if clicked {
            picked = Some(name.to_string());
        }
    }
    picked
}

pub(crate) const ACTIVE_ANGLE: Color32 = Color32::from_rgb(230, 50, 50);

pub(crate) fn fit(avail: egui::Rect, aspect: f32) -> egui::Rect {
    let (w, h) = (avail.width(), avail.height());
    let size = if w / h.max(1.0) > aspect {
        egui::vec2(h * aspect, h)
    } else {
        egui::vec2(w, w / aspect.max(0.01))
    };
    egui::Rect::from_center_size(avail.center(), size)
}

pub(crate) fn dim(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(colors().text_dim)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_text_falls_back_to_geist_then_hack() {
        let fonts = Fonts {
            ui: vec!["Space Grotesk".into()],
            mono: Vec::new(),
            size: 13.0,
            small: 11.0,
            heading: 16.0,
            mono_size: 12.0,
        };
        assert_eq!(
            font_definitions(&fonts).families[&FontFamily::Proportional],
            [
                "theme Space Grotesk",
                "Ubuntu-Light",
                "phosphor",
                "egui-icons",
                "NotoEmoji-Regular",
                "emoji-icon-font",
                "fallback Geist",
                "Hack",
            ]
        );
    }

    #[test]
    fn clips_of_one_color_show_it_in_the_menu() {
        assert_eq!(
            same_color([Some("teal"), Some("teal")].into_iter()),
            Some("teal")
        );
    }

    #[test]
    fn clips_of_mixed_colors_show_none_in_the_menu() {
        assert_eq!(same_color([Some("teal"), None].into_iter()), None);
    }

    #[test]
    fn capitals_low_in_their_line_move_up() {
        assert_eq!(capitals_down(2000.0, -500.0, 0.0, 1400.0, 1000.0), -0.05);
    }

    #[test]
    fn a_cut_corner_takes_two_points() {
        let r = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 50.0));
        assert_eq!(
            chamfer(r, 10.0, [true, false, false, false]),
            vec![
                pos2(0.0, 10.0),
                pos2(10.0, 0.0),
                pos2(100.0, 0.0),
                pos2(100.0, 50.0),
                pos2(0.0, 50.0),
            ]
        );
    }

    #[test]
    fn waveform_bands_follow_style_and_surface_luminance() {
        use vidcut_commands::WaveformStyle;

        let dark = Color32::from_rgb(20, 20, 22);
        let light = Color32::from_rgb(230, 230, 230);
        assert_eq!(waveform_bands(WaveformStyle::Classic, dark), None);
        let c = colors();
        assert_eq!(
            waveform_bands(WaveformStyle::Spectral, dark),
            Some([c.waveform_low, c.waveform_mid, c.waveform_high])
        );
        let on_dark = waveform_bands(WaveformStyle::Tonal, dark).unwrap();
        let on_light = waveform_bands(WaveformStyle::Tonal, light).unwrap();
        assert!(on_dark[2].r() > on_dark[0].r());
        assert!(on_light[2].r() > on_light[0].r());
        assert_ne!(on_dark, on_light);
    }
}
