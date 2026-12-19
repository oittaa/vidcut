use std::collections::BTreeMap;
use std::io::Write;
use vidcut_project::model::SheetId;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use vidcut_project::lookup::index::MarkerRow;
use vidcut_project::model::Project;

#[derive(Debug, Clone)]
pub struct ThumbRgb {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

const PAGE_W: f32 = 792.0;
const PAGE_H: f32 = 612.0;
const MARGIN: f32 = 36.0;
const TABLE_W: f32 = PAGE_W - MARGIN * 2.0;
const BOTTOM_Y: f32 = 44.0;
const HEAD_H: f32 = 20.0;
const BASE_ROW_H: f32 = 52.0;
const THUMB_W: f32 = 76.0;
const THUMB_H: f32 = 43.0;

const COL_WIDTHS: [f32; 9] = [26.0, 86.0, 52.0, 96.0, 72.0, 44.0, 40.0, 194.0, 110.0];
const COL_TITLES: [&str; 9] = [
    "#",
    "Frame Reference",
    "Color",
    "Marker Name",
    "Timecode",
    "Duration",
    "Track",
    "Notes",
    "Keywords",
];

fn marker_rgb(color: &str) -> (f32, f32, f32) {
    let [r, g, b]: [u8; 3] = match color {
        "blue" => [55, 130, 235],
        "cyan" => [55, 195, 220],
        "green" => [65, 185, 95],
        "yellow" => [235, 200, 45],
        "red" => [225, 65, 65],
        "pink" => [235, 110, 175],
        "purple" => [155, 95, 225],
        "fuchsia" => [215, 65, 205],
        "rose" => [225, 120, 135],
        "lavender" => [175, 145, 230],
        "sky" => [115, 185, 245],
        "mint" => [105, 210, 165],
        "lemon" => [235, 225, 95],
        "sand" => [205, 180, 130],
        "cocoa" => [140, 100, 70],
        "cream" => [235, 225, 195],
        _ => [130, 135, 145],
    };
    (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
}

fn title_case(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn pdf_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        let b = match ch {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201C}' | '\u{201D}' => '"',
            '\u{2013}' | '\u{2014}' => '-',
            '\u{2026}' => '.',
            c if (' '..='~').contains(&c) => c,
            c if (c as u32) < 256 && !c.is_control() => c,
            '\n' | '\r' | '\t' => ' ',
            _ => '?',
        };
        match b {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if (c as u32) >= 128 => out.push_str(&format!("\\{:03o}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn wrap_lines(text: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let cap = max_chars.max(4);
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut cur = String::new();
        for word in para.split_whitespace() {
            if cur.is_empty() {
                if word.chars().count() <= cap {
                    cur.push_str(word);
                } else {
                    for chunk in word.chars().collect::<Vec<_>>().chunks(cap) {
                        lines.push(chunk.iter().collect());
                    }
                }
            } else if cur.chars().count() + 1 + word.chars().count() <= cap {
                cur.push(' ');
                cur.push_str(word);
            } else {
                lines.push(std::mem::take(&mut cur));
                if word.chars().count() <= cap {
                    cur.push_str(word);
                } else {
                    for chunk in word.chars().collect::<Vec<_>>().chunks(cap) {
                        lines.push(chunk.iter().collect());
                    }
                }
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let mut trimmed: String = last.chars().take(cap.saturating_sub(3)).collect();
            trimmed.push_str("...");
            *last = trimmed;
        }
    }
    lines
}

fn format_utc_timestamp(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hour = sod / 3600;
    let min = (sod % 3600) / 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02} UTC")
}

fn draw_text(stream: &mut String, font: &str, size: f32, x: f32, y: f32, text: &str) {
    if text.is_empty() {
        return;
    }
    let esc = pdf_escape(text);
    stream.push_str(&format!(
        "BT /{font} {size:.1} Tf {x:.2} {y:.2} Td ({esc}) Tj ET\n"
    ));
}

fn draw_table_header(stream: &mut String, y_top: f32) -> f32 {
    let y_bot = y_top - HEAD_H;
    stream.push_str(&format!(
        "0.18 0.20 0.23 rg {MARGIN:.2} {y_bot:.2} {TABLE_W:.2} {HEAD_H:.2} re f\n"
    ));
    stream.push_str("1 1 1 rg\n");
    let mut x = MARGIN;
    for (&w, &title) in COL_WIDTHS.iter().zip(&COL_TITLES) {
        draw_text(stream, "F2", 8.0, x + 4.0, y_bot + 6.5, title);
        x += w;
    }
    stream.push_str("0 0 0 rg\n");
    y_bot
}

pub fn render(
    p: &Project,
    sheet_id: &SheetId,
    project_name: &str,
    rows: &[MarkerRow],
    thumbs: &[Option<ThumbRgb>],
    created_ms: u64,
) -> Vec<u8> {
    let timeline_name = p.timeline().map(|t| t.name.as_str()).unwrap_or("Timeline");
    let created = format_utc_timestamp(created_ms);
    let fps = format!("{:.3}", p.fps().as_f64());
    let marker_count = rows.len().to_string();
    let duration = p.length_timecode(p.end(sheet_id));

    let mut color_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in rows {
        *color_counts.entry(r.color.as_str()).or_insert(0) += 1;
    }

    struct ImageObj {
        name: String,
        width: u32,
        height: u32,
        compressed: Vec<u8>,
    }

    let mut images: Vec<ImageObj> = Vec::new();
    let mut row_images: Vec<Option<String>> = vec![None; rows.len()];
    for (i, thumb) in thumbs.iter().enumerate().take(rows.len()) {
        if let Some(t) = thumb
            && t.width > 0
            && t.height > 0
            && t.rgb.len() == (t.width as usize) * (t.height as usize) * 3
        {
            let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
            if enc.write_all(&t.rgb).is_ok()
                && let Ok(compressed) = enc.finish()
            {
                let name = format!("Im{}", images.len() + 1);
                images.push(ImageObj {
                    name: name.clone(),
                    width: t.width,
                    height: t.height,
                    compressed,
                });
                row_images[i] = Some(name);
            }
        }
    }

    let mut pages: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut y = PAGE_H - MARGIN;

    cur.push_str("0.10 0.12 0.15 rg\n");
    draw_text(&mut cur, "F2", 16.0, MARGIN, y - 14.0, "MARKERS REPORT");
    cur.push_str("0.35 0.38 0.42 rg\n");
    draw_text(&mut cur, "F1", 10.0, MARGIN + 170.0, y - 13.0, project_name);
    y -= 26.0;

    let bar_h = 34.0;
    let bar_bot = y - bar_h;
    cur.push_str(&format!(
        "0.95 0.96 0.97 rg {MARGIN:.2} {bar_bot:.2} {TABLE_W:.2} {bar_h:.2} re f\n"
    ));
    cur.push_str(&format!(
        "0.80 0.82 0.85 RG 0.6 w {MARGIN:.2} {bar_bot:.2} {TABLE_W:.2} {bar_h:.2} re S\n"
    ));
    let meta: [(&str, &str, f32); 5] = [
        ("TIMELINE NAME", timeline_name, 220.0),
        ("REPORT CREATED", &created, 160.0),
        ("FPS", &fps, 80.0),
        ("MARKERS", &marker_count, 90.0),
        ("DURATION", &duration, 170.0),
    ];
    let mut mx = MARGIN;
    for (label, val, w) in meta {
        cur.push_str("0.42 0.45 0.50 rg\n");
        draw_text(&mut cur, "F2", 7.0, mx + 6.0, bar_bot + 21.0, label);
        cur.push_str("0.10 0.12 0.15 rg\n");
        let clipped = wrap_lines(val, ((w - 12.0) / 5.5) as usize, 1)
            .into_iter()
            .next()
            .unwrap_or_default();
        draw_text(&mut cur, "F1", 9.5, mx + 6.0, bar_bot + 7.5, &clipped);
        mx += w;
    }
    y = bar_bot - 10.0;

    if !color_counts.is_empty() {
        let mut lx = MARGIN;
        for (color, count) in &color_counts {
            let label = format!("{} ({count})", title_case(color));
            let need = 16.0 + label.len() as f32 * 4.8 + 10.0;
            if lx + need > PAGE_W - MARGIN {
                lx = MARGIN;
                y -= 15.0;
            }
            let sy = y - 10.0;
            let (r, g, b) = marker_rgb(color);
            cur.push_str(&format!(
                "{r:.3} {g:.3} {b:.3} rg {lx:.2} {:.2} 9.0 9.0 re f\n",
                sy - 1.0
            ));
            cur.push_str("0.15 0.17 0.20 rg\n");
            draw_text(&mut cur, "F1", 8.0, lx + 12.0, sy + 1.0, &label);
            lx += need;
        }
        y -= 20.0;
    }

    y = draw_table_header(&mut cur, y);

    if rows.is_empty() {
        cur.push_str("0.45 0.48 0.52 rg\n");
        draw_text(
            &mut cur,
            "F1",
            9.0,
            MARGIN + 8.0,
            y - 18.0,
            "No markers to display.",
        );
    }

    for (idx, row) in rows.iter().enumerate() {
        let name_lines = wrap_lines(&row.name, 17, 4);
        let note_lines = wrap_lines(&row.note, 38, 5);
        let kw_text = row.keywords.join(", ");
        let kw_lines = wrap_lines(&kw_text, 20, 4);
        let max_text_lines = name_lines.len().max(note_lines.len()).max(kw_lines.len());
        let row_h = BASE_ROW_H.max(12.0 + max_text_lines as f32 * 10.5);

        if y - row_h < BOTTOM_Y {
            pages.push(std::mem::take(&mut cur));
            y = PAGE_H - MARGIN;
            y = draw_table_header(&mut cur, y);
        }

        let y_bot = y - row_h;
        if idx % 2 == 1 {
            cur.push_str(&format!(
                "0.97 0.97 0.98 rg {MARGIN:.2} {y_bot:.2} {TABLE_W:.2} {row_h:.2} re f\n"
            ));
        }
        cur.push_str(&format!(
            "0.86 0.88 0.90 RG 0.5 w {MARGIN:.2} {y_bot:.2} m {:.2} {y_bot:.2} l S\n",
            MARGIN + TABLE_W
        ));

        let mut x = MARGIN;
        let text_top = y - 13.0;

        cur.push_str("0.15 0.17 0.20 rg\n");
        draw_text(
            &mut cur,
            "F1",
            8.5,
            x + 4.0,
            text_top,
            &row.number.to_string(),
        );
        x += COL_WIDTHS[0];

        let tx = x + (COL_WIDTHS[1] - THUMB_W) * 0.5;
        let ty = y_bot + (row_h - THUMB_H) * 0.5;
        if let Some(im) = &row_images[idx] {
            cur.push_str(&format!(
                "q {THUMB_W:.2} 0 0 {THUMB_H:.2} {tx:.2} {ty:.2} cm /{im} Do Q\n"
            ));
            cur.push_str(&format!(
                "0.65 0.68 0.72 RG 0.5 w {tx:.2} {ty:.2} {THUMB_W:.2} {THUMB_H:.2} re S\n"
            ));
        } else {
            cur.push_str(&format!(
                "0.16 0.18 0.20 rg {tx:.2} {ty:.2} {THUMB_W:.2} {THUMB_H:.2} re f\n"
            ));
            cur.push_str("0.75 0.78 0.82 rg\n");
            draw_text(
                &mut cur,
                "F1",
                7.0,
                tx + 11.0,
                ty + THUMB_H * 0.45,
                &row.start_tc,
            );
        }
        x += COL_WIDTHS[1];

        let (r, g, b) = marker_rgb(&row.color);
        cur.push_str(&format!(
            "{r:.3} {g:.3} {b:.3} rg {:.2} {:.2} 8.0 8.0 re f\n",
            x + 4.0,
            text_top - 1.0
        ));
        cur.push_str("0.15 0.17 0.20 rg\n");
        draw_text(
            &mut cur,
            "F1",
            8.0,
            x + 15.0,
            text_top,
            &title_case(&row.color),
        );
        x += COL_WIDTHS[2];

        for (li, line) in name_lines.iter().enumerate() {
            draw_text(
                &mut cur,
                "F2",
                8.0,
                x + 4.0,
                text_top - li as f32 * 10.0,
                line,
            );
        }
        x += COL_WIDTHS[3];

        draw_text(&mut cur, "F1", 8.0, x + 4.0, text_top, &row.start_tc);
        x += COL_WIDTHS[4];

        let dur = format!("{}f", row.duration);
        draw_text(&mut cur, "F1", 8.0, x + 4.0, text_top, &dur);
        x += COL_WIDTHS[5];

        if let Some(track) = &row.track {
            draw_text(&mut cur, "F1", 8.0, x + 4.0, text_top, track);
        }
        x += COL_WIDTHS[6];

        for (li, line) in note_lines.iter().enumerate() {
            draw_text(
                &mut cur,
                "F1",
                8.0,
                x + 4.0,
                text_top - li as f32 * 10.0,
                line,
            );
        }
        x += COL_WIDTHS[7];

        for (li, line) in kw_lines.iter().enumerate() {
            draw_text(
                &mut cur,
                "F1",
                8.0,
                x + 4.0,
                text_top - li as f32 * 10.0,
                line,
            );
        }

        y = y_bot;
    }

    pages.push(cur);
    let page_count = pages.len();
    for (pi, page) in pages.iter_mut().enumerate() {
        page.push_str("0.45 0.48 0.52 rg\n");
        let foot = format!("Page {} of {page_count}", pi + 1);
        draw_text(page, "F1", 8.0, PAGE_W - MARGIN - 54.0, 22.0, &foot);
    }

    let first_image_id = 5usize;
    let first_page_id = first_image_id + images.len();

    let mut xobj_dict = String::new();
    if !images.is_empty() {
        xobj_dict.push_str(" /XObject <<");
        for (i, im) in images.iter().enumerate() {
            xobj_dict.push_str(&format!(" /{} {} 0 R", im.name, first_image_id + i));
        }
        xobj_dict.push_str(" >>");
    }

    let mut objs: Vec<Vec<u8>> = Vec::new();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());

    let mut kids = String::new();
    for i in 0..page_count {
        kids.push_str(&format!(" {} 0 R", first_page_id + i * 2));
    }
    objs.push(format!("<< /Type /Pages /Kids [{kids} ] /Count {page_count} >>").into_bytes());
    objs.push(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    );
    objs.push(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>"
            .to_vec(),
    );

    for im in &images {
        let mut obj = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
            im.width,
            im.height,
            im.compressed.len()
        )
        .into_bytes();
        obj.extend_from_slice(&im.compressed);
        obj.extend_from_slice(b"\nendstream");
        objs.push(obj);
    }

    for (i, content) in pages.iter().enumerate() {
        let content_id = first_page_id + i * 2 + 1;
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.0} {PAGE_H:.0}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >>{xobj_dict} >> /Contents {content_id} 0 R >>"
            )
            .into_bytes(),
        );
        let bytes = content.as_bytes();
        let mut obj = format!("<< /Length {} >>\nstream\n", bytes.len()).into_bytes();
        obj.extend_from_slice(bytes);
        obj.extend_from_slice(b"endstream");
        objs.push(obj);
    }

    let mut pdf: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::with_capacity(objs.len() + 1);
    offsets.push(0);
    for (i, body) in objs.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    let xref_pos = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets[1..] {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    pdf
}
