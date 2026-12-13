use std::collections::HashMap;

use roxmltree::{Document, Node, ParsingOptions};

use super::{Read, Timed, clock};
use crate::cue_text::{self as text, Tag, Token, escape_xml};
use crate::error::{Error, Result};
use crate::model::hex;
use crate::model::{Place, SubtitleAlign, SubtitleStyle, Title, TitleAnchor};

const TTP: &str = "http://www.w3.org/ns/ttml#parameter";
const TTS: &str = "http://www.w3.org/ns/ttml#styling";
const EBUTTS: &str = "urn:ebu:tt:style";
const XML: &str = "http://www.w3.org/XML/1998/namespace";

#[derive(Debug, Clone, Default)]
struct Style {
    italic: Option<bool>,
    bold: Option<bool>,
    underline: Option<bool>,
    color: Option<String>,
    across: Option<f64>,
    rows: Option<Option<f64>>,
}

fn side(v: &str) -> Option<f64> {
    match v {
        "start" | "left" => Some(0.0),
        "center" => Some(0.5),
        "end" | "right" => Some(1.0),
        _ => None,
    }
}

impl Style {
    fn over(&self, base: &Style) -> Style {
        Style {
            italic: self.italic.or(base.italic),
            bold: self.bold.or(base.bold),
            underline: self.underline.or(base.underline),
            color: self.color.clone().or_else(|| base.color.clone()),
            across: self.across.or(base.across),
            rows: self.rows.or(base.rows),
        }
    }

    fn of_attributes(n: Node) -> Style {
        let get = |name: &str| n.attribute((TTS, name));
        Style {
            italic: get("fontStyle").map(|v| v == "italic" || v == "oblique"),
            bold: get("fontWeight").map(|v| v == "bold"),
            underline: get("textDecoration")
                .map(|v| v.contains("underline") && !v.contains("noUnderline")),
            color: get("color").and_then(text::color),
            across: get("textAlign").and_then(side),
            rows: n.attribute((EBUTTS, "multiRowAlign")).map(side),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropMode {
    None,
    Ntsc,
    Pal,
}

struct Clock {
    nominal: f64,
    frame_rate: f64,
    sub_rate: f64,
    tick_rate: f64,
    smpte: bool,
    drop: DropMode,
}

impl Clock {
    fn of(root: Node) -> Clock {
        let number = |name: &str| {
            root.attribute((TTP, name))
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| *v > 0.0)
        };
        let nominal = number("frameRate").unwrap_or(30.0);
        let multiplier = root
            .attribute((TTP, "frameRateMultiplier"))
            .and_then(|v| {
                let mut it = v.split_whitespace().filter_map(|x| x.parse::<f64>().ok());
                Some(it.next()? / it.next()?)
            })
            .filter(|m| *m > 0.0)
            .unwrap_or(1.0);
        let frame_rate = nominal * multiplier;
        let sub_rate = number("subFrameRate").unwrap_or(1.0);
        let tick_rate = number("tickRate").unwrap_or(if number("frameRate").is_some() {
            frame_rate * sub_rate
        } else {
            1.0
        });
        Clock {
            nominal,
            frame_rate,
            sub_rate,
            tick_rate,
            smpte: root.attribute((TTP, "timeBase")) == Some("smpte"),
            drop: match root.attribute((TTP, "dropMode")) {
                Some("dropNTSC") => DropMode::Ntsc,
                Some("dropPAL") => DropMode::Pal,
                _ => DropMode::None,
            },
        }
    }

    fn time(&self, v: &str) -> Option<f64> {
        let v = v.trim();
        if v.contains(':') {
            let parts: Vec<&str> = v.split(':').collect();
            let h: f64 = parts.first()?.parse().ok()?;
            let m: f64 = parts.get(1)?.parse().ok()?;
            let s: f64 = parts.get(2)?.parse().ok()?;
            let (frames, sub) = match parts.get(3) {
                Some(f) => {
                    let (whole, sub) = f.split_once('.').unwrap_or((f, "0"));
                    (whole.parse::<f64>().ok()?, sub.parse::<f64>().ok()?)
                }
                None => (0.0, 0.0),
            };
            let frames = frames + sub / self.sub_rate;
            if !self.smpte {
                return Some(h * 3600.0 + m * 60.0 + s + frames / self.frame_rate);
            }
            let counted = (3600.0 * h + 60.0 * m + s) * self.nominal + frames;
            let dropped = match self.drop {
                DropMode::None => 0.0,
                DropMode::Ntsc => (h * 54.0 + m - (m / 10.0).floor()) * 2.0,
                DropMode::Pal => (h * 27.0 + (m / 2.0).floor() - (m / 20.0).floor()) * 4.0,
            };
            return Some((counted - dropped) / self.frame_rate);
        }
        let unit_at = v.find(|c: char| c.is_ascii_alphabetic())?;
        let n: f64 = v[..unit_at].parse().ok()?;
        Some(match &v[unit_at..] {
            "h" => n * 3600.0,
            "m" => n * 60.0,
            "s" => n,
            "ms" => n / 1000.0,
            "f" => n / self.frame_rate,
            "t" => n / self.tick_rate,
            _ => return None,
        })
    }
}

struct Sheet<'a> {
    styles: HashMap<&'a str, Node<'a, 'a>>,
    regions: HashMap<&'a str, Node<'a, 'a>>,
    extent: Option<(f64, f64)>,
}

impl<'a> Sheet<'a> {
    fn style(&self, id: &str, depth: usize) -> Style {
        let Some(n) = self.styles.get(id) else {
            return Style::default();
        };
        let own = Style::of_attributes(*n);
        if depth > 8 {
            return own;
        }
        let referenced = self.referenced(*n, depth + 1);
        own.over(&referenced)
    }

    fn referenced(&self, n: Node, depth: usize) -> Style {
        let mut s = Style::default();
        for id in n.attribute("style").unwrap_or("").split_whitespace() {
            s = self.style(id, depth).over(&s);
        }
        s
    }

    fn of(&self, n: Node) -> Style {
        let mut s = self.referenced(n, 0);
        for c in n.children().filter(|c| c.has_tag_name("style")) {
            s = Style::of_attributes(c).over(&s);
        }
        Style::of_attributes(n).over(&s)
    }

    fn named(&self, n: Node<'a, 'a>, name: &str, depth: usize) -> Option<&'a str> {
        if depth > 8 {
            return None;
        }
        n.attribute("style")?.split_whitespace().find_map(|id| {
            let s = self.styles.get(id)?;
            s.attribute((TTS, name))
                .or_else(|| self.named(*s, name, depth + 1))
        })
    }

    fn percent(&self, v: &str, axis: usize) -> Option<f64> {
        let parts: Vec<&str> = v.split_whitespace().collect();
        let p = parts.get(axis)?;
        if let Some(x) = p.strip_suffix('%') {
            return x.parse().ok();
        }
        let px: f64 = p.strip_suffix("px")?.parse().ok()?;
        let (w, h) = self.extent?;
        Some(100.0 * px / if axis == 0 { w } else { h })
    }

    fn region_attr(&self, r: Node<'a, 'a>, name: &str) -> Option<&'a str> {
        r.attribute((TTS, name))
            .or_else(|| {
                r.children()
                    .filter(|c| c.has_tag_name("style"))
                    .find_map(|c| c.attribute((TTS, name)))
            })
            .or_else(|| self.named(r, name, 0))
    }

    fn text_align(&self, region: &str) -> Option<f64> {
        self.region_attr(*self.regions.get(region)?, "textAlign")
            .and_then(side)
    }

    fn position(&self, region: &str, place: Place, across: f64) -> Option<SubtitleStyle> {
        let r = *self.regions.get(region)?;
        let attr = |name: &str| self.region_attr(r, name);
        let origin = attr("origin")?;
        let (left, top) = (self.percent(origin, 0)?, self.percent(origin, 1)?);
        let size = |axis: usize| {
            attr("extent")
                .and_then(|e| self.percent(e, axis))
                .unwrap_or(0.0)
        };
        let (width, height) = (size(0), size(1));
        let middle = [left + width / 2.0, top + height / 2.0].map(|v| v / 100.0);
        if super::close(middle, SubtitleStyle::default().usual_position(place)) {
            return None;
        }
        let down = match attr("displayAlign") {
            Some("center") => 0.5,
            Some("after") => 1.0,
            _ => 0.0,
        };
        let point = [left + across * width, top + down * height].map(|v| v / 100.0);
        Title::places(point).then(|| SubtitleStyle {
            position: Some(point),
            anchor: Some(TitleAnchor::at([across, down])),
            ..SubtitleStyle::default()
        })
    }

    fn place(&self, region: &str) -> Place {
        let Some(r) = self.regions.get(region) else {
            return Place::Bottom;
        };
        let attr = |name: &str| self.region_attr(*r, name);
        let top = attr("origin").and_then(|o| self.percent(o, 1));
        let height = attr("extent").and_then(|e| self.percent(e, 1));
        let Some(top) = top else {
            return match attr("displayAlign") {
                Some("before") => Place::Top,
                Some("center") => Place::Middle,
                _ => Place::Bottom,
            };
        };
        let middle = top + height.unwrap_or(0.0) / 2.0;
        match middle {
            m if m < 40.0 => Place::Top,
            m if m <= 60.0 => Place::Middle,
            _ => Place::Bottom,
        }
    }
}

struct Walk<'a, 'b> {
    sheet: &'b Sheet<'a>,
    clock: Clock,
    cues: Vec<Timed>,
    warnings: Vec<String>,
}

#[derive(Clone)]
struct Scope {
    begin: f64,
    end: Option<f64>,
    style: Style,
    region: Option<String>,
    preserve: bool,
}

impl Walk<'_, '_> {
    fn scope(&self, n: Node, parent: &Scope) -> Scope {
        let begin = n
            .attribute("begin")
            .and_then(|v| self.clock.time(v))
            .map_or(parent.begin, |b| parent.begin + b);
        let end = match (n.attribute("end"), n.attribute("dur")) {
            (Some(e), _) => self.clock.time(e).map(|e| parent.begin + e),
            (None, Some(d)) => self.clock.time(d).map(|d| begin + d),
            (None, None) => parent.end,
        };
        let end = match (end, parent.end) {
            (Some(e), Some(p)) => Some(e.min(p)),
            (e, p) => e.or(p),
        };
        Scope {
            begin,
            end,
            style: self.sheet.of(n).over(&parent.style),
            region: n
                .attribute("region")
                .map(String::from)
                .or_else(|| parent.region.clone()),
            preserve: match n.attribute((XML, "space")) {
                Some(v) => v == "preserve",
                None => parent.preserve,
            },
        }
    }

    fn block(&mut self, n: Node, parent: &Scope) {
        let scope = self.scope(n, parent);
        if n.has_tag_name("p") {
            self.paragraph(n, &scope);
            return;
        }
        for c in n.children().filter(Node::is_element) {
            if c.has_tag_name("div") || c.has_tag_name("p") {
                self.block(c, &scope);
            }
        }
    }

    fn paragraph(&mut self, n: Node, scope: &Scope) {
        let Some(end) = scope.end else {
            self.warnings.push(format!(
                "a paragraph without an end, left out (line {})",
                line(n)
            ));
            return;
        };
        let mut runs = Vec::new();
        inline(self.sheet, n, scope, &mut runs);
        let text = runs_to_text(&runs, scope.preserve);
        if text.trim().is_empty() {
            return;
        }
        let region = scope.region.as_deref();
        let place = region.map_or(Place::Bottom, |r| self.sheet.place(r));
        let across = scope
            .style
            .across
            .or_else(|| region.and_then(|r| self.sheet.text_align(r)))
            .unwrap_or(0.0);
        let mut style = region
            .and_then(|r| self.sheet.position(r, place, across))
            .unwrap_or_default();
        style.align = Some(match scope.style.rows.flatten().unwrap_or(across) {
            r if r <= 0.0 => SubtitleAlign::Left,
            r if r >= 1.0 => SubtitleAlign::Right,
            _ => SubtitleAlign::Center,
        });
        self.cues.push(Timed {
            start: scope.begin,
            end,
            text,
            place,
            words: Vec::new(),
            speaker: None,
            style: Some(style),
            word_styles: Vec::new(),
        });
    }
}

fn line(n: Node) -> u32 {
    n.document().text_pos_at(n.range().start).row
}

struct Run {
    text: String,
    style: Style,
    line_break: bool,
}

fn inline(sheet: &Sheet, n: Node, scope: &Scope, runs: &mut Vec<Run>) {
    for c in n.children() {
        if c.is_text() {
            runs.push(Run {
                text: c.text().unwrap_or("").to_string(),
                style: scope.style.clone(),
                line_break: false,
            });
        } else if c.has_tag_name("br") {
            runs.push(Run {
                text: String::new(),
                style: Style::default(),
                line_break: true,
            });
        } else if c.has_tag_name("span") {
            let mut inner = scope.clone();
            inner.style = sheet.of(c).over(&scope.style);
            if let Some(v) = c.attribute((XML, "space")) {
                inner.preserve = v == "preserve";
            }
            inline(sheet, c, &inner, runs);
        }
    }
}

fn collapse(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut space = false;
    for c in t.chars() {
        if c.is_whitespace() {
            space = true;
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

fn runs_to_text(runs: &[Run], preserve: bool) -> String {
    let mut lines: Vec<Vec<(String, Style)>> = vec![Vec::new()];
    for r in runs {
        if r.line_break {
            lines.push(Vec::new());
            continue;
        }
        let line = lines.last_mut().expect("a line");
        let mut t = if preserve {
            r.text.clone()
        } else {
            collapse(&r.text)
        };
        let ends_in_space = line.last().is_none_or(|(prev, _)| prev.ends_with(' '));
        if !preserve && ends_in_space {
            t = t.trim_start().to_string();
        }
        if !t.is_empty() {
            line.push((t, r.style.clone()));
        }
    }
    let mut tokens = Vec::new();
    let mut open: Vec<Tag> = Vec::new();
    for (k, mut l) in lines.into_iter().enumerate() {
        if !preserve && let Some((last, _)) = l.last_mut() {
            *last = last.trim_end().to_string();
        }
        if k > 0 {
            tokens.push(Token::Text("\n".into()));
        }
        for (t, s) in &l {
            if t.is_empty() {
                continue;
            }
            let want = wanted(s);
            if want != open {
                for o in open.iter().rev() {
                    tokens.push(Token::Close(o.clone()));
                }
                for w in &want {
                    tokens.push(Token::Open(w.clone()));
                }
                open = want;
            }
            tokens.push(Token::Text(t.clone()));
        }
    }
    for o in open.iter().rev() {
        tokens.push(Token::Close(o.clone()));
    }
    text::clean(&text::render(&text::balance(tokens)))
}

fn wanted(s: &Style) -> Vec<Tag> {
    let mut v = Vec::new();
    if s.bold == Some(true) {
        v.push(Tag::B);
    }
    if s.italic == Some(true) {
        v.push(Tag::I);
    }
    if s.underline == Some(true) {
        v.push(Tag::U);
    }
    if let Some(c) = &s.color
        && c != "#ffffff"
    {
        v.push(Tag::Color(c.clone()));
    }
    v
}

pub fn read(source: &str) -> Result<Read> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(source, options)
        .map_err(|e| Error::invalid(format!("not a TTML file: {e}")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "tt" {
        return Err(Error::invalid("not a TTML file: its root isn't <tt>"));
    }
    let extent = root.attribute((TTS, "extent")).and_then(|e| {
        let mut it = e
            .split_whitespace()
            .filter_map(|p| p.strip_suffix("px")?.parse::<f64>().ok());
        Some((it.next()?, it.next()?))
    });
    let mut styles = HashMap::new();
    let mut regions = HashMap::new();
    for n in root.descendants().filter(Node::is_element) {
        let Some(id) = n.attribute((XML, "id")) else {
            continue;
        };
        if n.has_tag_name("style") && n.parent().is_some_and(|p| p.has_tag_name("styling")) {
            styles.insert(id, n);
        } else if n.has_tag_name("region") {
            regions.insert(id, n);
        }
    }
    let sheet = Sheet {
        styles,
        regions,
        extent,
    };
    let mut walk = Walk {
        sheet: &sheet,
        clock: Clock::of(root),
        cues: Vec::new(),
        warnings: Vec::new(),
    };
    let top = Scope {
        begin: 0.0,
        end: None,
        style: Style::default(),
        region: None,
        preserve: root.attribute((XML, "space")) == Some("preserve"),
    };
    let Some(body) = root.children().find(|c| c.has_tag_name("body")) else {
        return Err(Error::invalid("a TTML file without a <body>"));
    };
    walk.block(body, &top);
    let Walk {
        mut cues, warnings, ..
    } = walk;
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    let language = root
        .attribute((XML, "lang"))
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from);
    Ok(Read {
        cues,
        warnings,
        language,
    })
}

fn span_style(tags: &[Tag]) -> String {
    let mut attrs = String::new();
    for t in tags {
        match t {
            Tag::I => attrs.push_str(" tts:fontStyle=\"italic\""),
            Tag::B => attrs.push_str(" tts:fontWeight=\"bold\""),
            Tag::U => attrs.push_str(" tts:textDecoration=\"underline\""),
            Tag::Color(c) => attrs.push_str(&format!(" tts:color=\"{c}\"")),
        }
    }
    attrs
}

fn word_open(cue: &SubtitleStyle, word: &SubtitleStyle) -> String {
    let look = cue.for_cue(Some(word));
    let mut attrs = String::new();
    if word.color.is_some() {
        attrs.push_str(&format!(" tts:color=\"{}\"", hex(look.ink())));
    }
    if word.size.is_some() {
        attrs.push_str(&format!(
            " tts:fontSize=\"{}%\"",
            plain_number(look.text_fraction() * 10_000.0)
        ));
    }
    match word.bold {
        Some(true) => attrs.push_str(" tts:fontWeight=\"bold\""),
        Some(false) => attrs.push_str(" tts:fontWeight=\"normal\""),
        None => {}
    }
    if let Some(font) = &word.font {
        attrs.push_str(&format!(" tts:fontFamily=\"{}\"", escape_xml(font)));
    }
    format!("<span{attrs}>")
}

fn styled_body(text: &str, cue: &SubtitleStyle, words: &[Option<SubtitleStyle>]) -> String {
    if words.iter().all(|s| s.is_none()) {
        return paragraph(&super::cased_markup(text, cue.case));
    }
    let mut out = String::new();
    let mut open = false;
    let mut current = None;
    for (piece, word) in super::parts(text) {
        let over = word.and_then(|i| words.get(i)).and_then(|s| s.as_ref());
        if word != current {
            if open {
                out.push_str("</span>");
                open = false;
            }
            current = word;
            if let Some(over) = over {
                out.push_str(&word_open(cue, over));
                open = true;
            }
        }
        let case = over.and_then(|s| s.case).or(cue.case);
        out.push_str(&escape_xml(&super::cased(&piece.text, case)));
    }
    if open {
        out.push_str("</span>");
    }
    out
}

fn paragraph(text: &str) -> String {
    let mut out = String::new();
    let mut open: Vec<Tag> = Vec::new();
    let mut in_span = false;
    for t in text::tokens(text) {
        match t {
            Token::Text(x) => {
                for (i, part) in x.split('\n').enumerate() {
                    if i > 0 {
                        if in_span {
                            out.push_str("</span>");
                            in_span = false;
                        }
                        out.push_str("<br/>");
                    }
                    if part.is_empty() {
                        continue;
                    }
                    if !open.is_empty() && !in_span {
                        out.push_str(&format!("<span{}>", span_style(&open)));
                        in_span = true;
                    }
                    out.push_str(&escape_xml(part));
                }
            }
            Token::Open(tag) => {
                if in_span {
                    out.push_str("</span>");
                    in_span = false;
                }
                open.push(tag);
            }
            Token::Close(tag) => {
                if in_span {
                    out.push_str("</span>");
                    in_span = false;
                }
                if let Some(i) = open.iter().rposition(|o| o.same(&tag)) {
                    open.remove(i);
                }
            }
        }
    }
    if in_span {
        out.push_str("</span>");
    }
    out
}

const GRID: f64 = 100_000.0;
const PLACES: [Place; 3] = [Place::Top, Place::Middle, Place::Bottom];

fn rate_attr(frame_rate: Option<f64>) -> String {
    match frame_rate {
        Some(r) if (r - r.round()).abs() < 1e-6 => format!(" ttp:frameRate=\"{}\"", r.round()),
        Some(r) => format!(
            " ttp:frameRate=\"{}\" ttp:frameRateMultiplier=\"1000 1001\"",
            (r * 1001.0 / 1000.0).round()
        ),
        None => String::new(),
    }
}

fn plain_number(x: f64) -> String {
    let r = (x * 1000.0).round() / 1000.0;
    if (r - r.round()).abs() < 1e-9 {
        format!("{}", r.round() as i64)
    } else {
        let s = format!("{r:.3}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn percent(units: i64) -> String {
    plain_number(units as f64 / 1000.0)
}

fn slot(place: Place) -> usize {
    match place {
        Place::Top => 0,
        Place::Middle => 1,
        Place::Bottom => 2,
    }
}

fn name(place: Place) -> &'static str {
    match place {
        Place::Top => "top",
        Place::Middle => "middle",
        Place::Bottom => "bottom",
    }
}

fn stacks(cues: &[Timed], of: &[usize], n: usize) -> (Vec<usize>, Vec<Vec<bool>>, usize) {
    let lines = |c: &Timed| c.text.split('\n').count();
    let mut order: Vec<usize> = (0..cues.len()).collect();
    order.sort_by(|&a, &b| cues[a].start.total_cmp(&cues[b].start));
    let mut stacked = vec![0; cues.len()];
    let mut together = vec![vec![false; n]; n];
    let mut most = 0;
    let mut showing: Vec<usize> = Vec::new();
    for i in order {
        let c = &cues[i];
        showing.retain(|&j| cues[j].end > c.start);
        stacked[i] = lines(c);
        for &j in &showing {
            let (a, b) = (of[j], of[i]);
            if a == b {
                stacked[i] += lines(&cues[j]);
            } else {
                together[a.min(b)][a.max(b)] = true;
            }
        }
        showing.push(i);
        let mut shown: Vec<usize> = showing.iter().map(|&j| of[j]).collect();
        shown.sort_unstable();
        shown.dedup();
        most = most.max(shown.len());
    }
    (stacked, together, most)
}

struct Spot {
    place: Place,
    own: Option<f64>,
    at: f64,
    above: f64,
    left: i64,
    width: i64,
}

impl Spot {
    fn id(&self, index: usize) -> String {
        match self.own {
            Some(_) => format!("p{}", index + 1 - PLACES.len()),
            None => name(self.place).to_string(),
        }
    }

    fn named(&self) -> String {
        match self.own {
            Some(x) => format!(
                "at {}% across and {}% down",
                plain_number(x * 100.0),
                plain_number(self.at * 100.0)
            ),
            None => format!("at the {}", name(self.place)),
        }
    }

    fn shares_width(&self, other: &Spot) -> bool {
        self.left < other.left + other.width && other.left < self.left + self.width
    }
}

fn across(x: f64, wrap: f64, side: f64) -> (i64, i64) {
    let grid = GRID as i64;
    let wide = ((wrap * GRID).floor() as i64).min(grid);
    let at = (x * GRID).round() as i64;
    let least = wide / 2;
    let (left, right) = match side {
        s if s <= 0.0 => (at.max(0), (at + wide).min(grid)),
        s if s >= 1.0 => ((at - wide).max(0), at.min(grid)),
        _ => {
            let half = (wide / 2).min(at).min(grid - at);
            (at - half, at + half)
        }
    };
    if right - left >= least {
        return (left, right - left);
    }
    let start = match side {
        s if s <= 0.0 => at,
        s if s >= 1.0 => at - least,
        _ => at - least / 2,
    };
    (start.clamp(0, grid - least), least)
}

fn text_side(style: &SubtitleStyle) -> &'static str {
    match style.anchor_across() {
        s if s <= 0.0 => "start",
        s if s >= 1.0 => "end",
        _ => "center",
    }
}

fn spots(cues: &[Timed], style: &SubtitleStyle) -> (Vec<Spot>, Vec<usize>) {
    let inset = (style.inset() * GRID).round() as i64;
    let side = style.anchor_across();
    let (left, width) = match text_side(style) {
        "center" => (inset, GRID as i64 - 2 * inset),
        _ => across(0.5, 1.0 - 2.0 * style.inset(), side),
    };
    let mut spots: Vec<Spot> = PLACES
        .map(|place| {
            let (at, above) = style.anchor(place);
            Spot {
                place,
                own: None,
                at,
                above,
                left,
                width,
            }
        })
        .into();
    let mut of = Vec::with_capacity(cues.len());
    for c in cues {
        let look = style.for_cue(c.style.as_ref());
        if look.position.is_none() && look.anchor == style.anchor {
            of.push(slot(c.place));
            continue;
        }
        let (at, above) = look.anchor(c.place);
        let [x, y] = look.position.unwrap_or([0.5, at]);
        let (left, width) = across(x, 1.0 - 2.0 * look.inset(), look.anchor_across());
        let spot = Spot {
            place: c.place,
            own: Some(x),
            at: y,
            above,
            left,
            width,
        };
        let same = |s: &Spot| {
            s.own.is_some()
                && s.at == spot.at
                && s.above == spot.above
                && (s.left, s.width) == (spot.left, spot.width)
        };
        match spots.iter().position(same) {
            Some(i) => of.push(i),
            None => {
                of.push(spots.len());
                spots.push(spot);
            }
        }
    }
    (spots, of)
}

struct Region {
    top: i64,
    height: i64,
    align: &'static str,
}

fn layout(
    cues: &[Timed],
    style: &SubtitleStyle,
    spots: &[Spot],
    of: &[usize],
) -> (Vec<Region>, Vec<String>) {
    let line = style.text_fraction() * SubtitleStyle::LINE;
    let n = spots.len();
    let (stacked, together, most) = stacks(cues, of, n);
    let mut need = vec![0.0f64; n];
    for (&s, &k) in of.iter().zip(&stacked) {
        need[s] = need[s].max(k as f64 * line);
    }
    let ats: Vec<f64> = spots
        .iter()
        .zip(&need)
        .map(|(spot, &need)| match spot.own {
            Some(_) if need <= 1.0 => spot
                .at
                .clamp(spot.above * need, 1.0 - (1.0 - spot.above) * need),
            _ => spot.at,
        })
        .collect();
    let mut h: Vec<f64> = spots
        .iter()
        .zip(need.iter().zip(&ats))
        .map(|(spot, (&need, &at))| {
            let above = spot.above;
            let below = if above < 1.0 {
                (1.0 - at) / (1.0 - above)
            } else {
                f64::INFINITY
            };
            let fits = below
                .min(if above > 0.0 {
                    at / above
                } else {
                    f64::INFINITY
                })
                .max(0.0);
            let tilt = 0.5 - above;
            let read = match (spot.own, spot.place) {
                (None, Place::Top) if tilt > 0.0 => (0.399 - at) / tilt,
                (None, Place::Bottom) if tilt < 0.0 => (at - 0.601) / -tilt,
                _ => f64::INFINITY,
            };
            if need <= read { read.min(fits) } else { fits }
        })
        .collect();
    let later = (PLACES.len()..n).flat_map(|b| (0..b).map(move |a| (a, b)));
    for (a, b) in [(0, 1), (1, 2), (0, 2)].into_iter().chain(later) {
        if !together[a][b] || !spots[a].shares_width(&spots[b]) {
            continue;
        }
        let (a, b) = if ats[a] <= ats[b] { (a, b) } else { (b, a) };
        let (ka, kb) = (1.0 - spots[a].above, spots[b].above);
        let gap = ats[b] - ats[a] - 1.0 / GRID;
        let want = ka * h[a] + kb * h[b];
        if want <= gap {
            continue;
        }
        let kept = [need[a].min(h[a]), need[b].min(h[b])];
        let firm = ka * kept[0] + kb * kept[1];
        let (fa, fb) = if firm <= gap {
            let k = (gap - firm) / (want - firm);
            (
                kept[0] + k * (h[a] - kept[0]),
                kept[1] + k * (h[b] - kept[1]),
            )
        } else {
            let k = match firm > 0.0 {
                true => gap.max(0.0) / firm,
                false => 1.0,
            };
            (kept[0] * k, kept[1] * k)
        };
        h[a] = fa;
        h[b] = fb;
    }
    let regions: Vec<Region> = (0..n)
        .map(|s| {
            let (at, above) = (ats[s], spots[s].above);
            let y0 = at - above * h[s];
            let top = (y0 * GRID - 1e-6).ceil().max(0.0) as i64;
            let bottom = ((y0 + h[s]) * GRID + 1e-6).floor().min(GRID) as i64;
            Region {
                top,
                height: (bottom - top).max(0),
                align: if above < 0.25 {
                    "before"
                } else if above > 0.75 {
                    "after"
                } else {
                    "center"
                },
            }
        })
        .collect();
    let mut warnings = Vec::new();
    for (s, region) in regions.iter().enumerate() {
        let room = region.height as f64 / GRID;
        let over: Vec<&Timed> = cues
            .iter()
            .zip(of.iter().zip(&stacked))
            .filter(|&(_, (&at, &k))| at == s && k as f64 * line > room + 2.0 / GRID)
            .map(|(c, _)| c)
            .collect();
        if let Some(first) = over.iter().min_by(|a, b| a.start.total_cmp(&b.start)) {
            warnings.push(format!(
                "{} cue(s) {} need more lines than the IMSC1 file's region there holds \
                 ({}), the first at {}; players may cut them off",
                over.len(),
                spots[s].named(),
                (room / line + 1e-9).floor(),
                clock(first.start, '.')
            ));
        }
    }
    if most > 4 {
        warnings.push(format!(
            "{most} regions of the IMSC1 file show at once, more than the 4 that IMSC1 allows"
        ));
    }
    (regions, warnings)
}

const OUTLINE_MOST: f64 = 0.1;

fn outline_share(style: &SubtitleStyle, height: u32) -> Option<f64> {
    let stroke = style.stroke()?;
    Some(stroke.past_letter() / (style.text_fraction() * f64::from(height.max(1))))
}

fn style_attrs(style: &SubtitleStyle, height: u32) -> String {
    let font = match &style.font {
        Some(f) if f.contains(char::is_whitespace) => {
            format!("'{}',proportionalSansSerif", escape_xml(f))
        }
        Some(f) => format!("{},proportionalSansSerif", escape_xml(f)),
        None => "proportionalSansSerif".into(),
    };
    let mut attrs = format!(
        "tts:color=\"{}\" tts:fontFamily=\"{font}\" tts:fontSize=\"{}%\" tts:lineHeight=\"{}%\" \
         tts:textAlign=\"{}\"",
        hex(style.ink()),
        plain_number(style.text_fraction() * 10_000.0),
        plain_number(SubtitleStyle::LINE * 100.0),
        text_side(style),
    );
    if row_align(style.line_align()) != text_side(style) {
        attrs.push_str(&format!(
            " ebutts:multiRowAlign=\"{}\"",
            row_align(style.line_align())
        ));
    }
    if style.bold == Some(true) {
        attrs.push_str(" tts:fontWeight=\"bold\"");
    }
    if let (Some(stroke), Some(share)) = (style.stroke(), outline_share(style, height)) {
        attrs.push_str(&format!(
            " tts:textOutline=\"{} {}%\"",
            hex(stroke.ink),
            plain_number(share.min(OUTLINE_MOST) * 100.0)
        ));
    }
    attrs
}

fn row_align(align: SubtitleAlign) -> &'static str {
    match align {
        SubtitleAlign::Left => "start",
        SubtitleAlign::Center => "center",
        SubtitleAlign::Right => "end",
    }
}

fn rows_aligned(cues: &[Timed], style: &SubtitleStyle) -> bool {
    row_align(style.line_align()) != text_side(style)
        || cues.iter().any(|c| {
            c.style
                .as_ref()
                .is_some_and(|s| s.align.is_some() || s.anchor.is_some())
        })
}

fn cue_attrs(track: &SubtitleStyle, cue: &Timed) -> String {
    let Some(over) = &cue.style else {
        return String::new();
    };
    let look = track.over(over);
    let mut attrs = String::new();
    if over.anchor.is_some() {
        attrs.push_str(&format!(" tts:textAlign=\"{}\"", text_side(&look)));
    }
    if over.align.is_some() || over.anchor.is_some() {
        attrs.push_str(&format!(
            " ebutts:multiRowAlign=\"{}\"",
            row_align(look.line_align())
        ));
    }
    if over.color.is_some() {
        attrs.push_str(&format!(" tts:color=\"{}\"", hex(look.ink())));
    }
    if over.size.is_some() {
        attrs.push_str(&format!(
            " tts:fontSize=\"{}%\"",
            plain_number(look.text_fraction() * 10_000.0)
        ));
    }
    match over.bold {
        Some(true) => attrs.push_str(" tts:fontWeight=\"bold\""),
        Some(false) => attrs.push_str(" tts:fontWeight=\"normal\""),
        None => {}
    }
    if let Some(font) = &over.font {
        attrs.push_str(&format!(" tts:fontFamily=\"{}\"", escape_xml(font)));
    }
    attrs
}

fn background(style: &SubtitleStyle) -> Option<String> {
    let (rgb, opacity) = style.backing()?;
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(if alpha == 255 {
        hex(rgb)
    } else {
        format!("{}{alpha:02x}", hex(rgb))
    })
}

pub fn write(
    cues: &[Timed],
    language: Option<&str>,
    frame_rate: Option<f64>,
    style: &SubtitleStyle,
    height: u32,
) -> (String, Vec<String>) {
    let (spots, of) = spots(cues, style);
    let (placed, mut warnings) = layout(cues, style, &spots, &of);
    if outline_share(style, height).is_some_and(|share| share > OUTLINE_MOST) {
        warnings.push(
            "the outline is wider than the IMSC1 file holds, a tenth of the text height; \
             the file has a tenth"
                .to_string(),
        );
    }
    let order = [Place::Bottom, Place::Middle, Place::Top]
        .map(slot)
        .into_iter()
        .chain(PLACES.len()..spots.len());
    let regions: String = order
        .map(|s| {
            let (spot, r) = (&spots[s], &placed[s]);
            format!(
                "      <region xml:id=\"{}\" tts:origin=\"{}% {}%\" tts:extent=\"{}% {}%\" \
                 tts:displayAlign=\"{}\"/>\n",
                spot.id(s),
                percent(spot.left),
                percent(r.top),
                percent(spot.width),
                percent(r.height),
                r.align
            )
        })
        .collect();
    let rows = match rows_aligned(cues, style) {
        true => format!(" xmlns:ebutts=\"{EBUTTS}\""),
        false => String::new(),
    };
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<tt xml:lang=\"{}\" \
         xmlns=\"http://www.w3.org/ns/ttml\" xmlns:ttp=\"{TTP}\" xmlns:tts=\"{TTS}\"{rows} \
         xmlns:ittp=\"http://www.w3.org/ns/ttml/profile/imsc1#parameter\" \
         ttp:profile=\"http://www.w3.org/ns/ttml/profile/imsc1/text\" \
         ttp:timeBase=\"media\"{} ttp:cellResolution=\"100 100\">\n  <head>\n    <styling>\n      \
         <style xml:id=\"s\" {}/>\n    </styling>\n    <layout>\n{regions}    </layout>\n  \
         </head>\n  <body style=\"s\">\n    <div>\n",
        escape_xml(language.unwrap_or("")),
        rate_attr(frame_rate),
        style_attrs(style, height),
    );
    let track_background = background(style);
    for (c, &s) in cues.iter().zip(&of) {
        let look = style.for_cue(c.style.as_ref());
        let body = styled_body(&c.text, &look, &c.word_styles);
        let backing = match c.style.as_ref().and_then(|s| s.background.as_ref()) {
            Some(_) => background(&look),
            None => track_background.clone(),
        };
        let text = match &backing {
            Some(color) => format!("<span tts:backgroundColor=\"{color}\">{body}</span>"),
            None => body,
        };
        out.push_str(&format!(
            "      <p begin=\"{}\" end=\"{}\" region=\"{}\"{}>{text}</p>\n",
            clock(c.start, '.'),
            clock(c.end, '.'),
            spots[s].id(s),
            cue_attrs(style, c)
        ));
    }
    out.push_str("    </div>\n  </body>\n</tt>\n");
    (out, warnings)
}
