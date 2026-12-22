use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::{Debug, Write as _};
use std::path::Path;
use std::time::{Duration, Instant};

use tracing::callsite::Identifier;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

const FRAME: &str = "run_ui_and_paint";
const WAITS: [&str; 3] = ["get_current_texture", "Queue::submit", "present"];
const OUTSIDE: u64 = u64::MAX;
const THINNEST: f64 = 0.1;
const ROW: usize = 22;
const SLOWEST: usize = 10;
const SMALL: f64 = 1.0;

const HEAD: &str = r#"<!DOCTYPE html><html lang="en"><meta charset="utf-8">
<title>Where the time of a vidcut frame goes</title><style>
:root{color-scheme:light;--page:#f7f7f7;--box:#fff;--ink:#191919;--faint:#666;--timeline:#257de0;--window:#f47230;--library:#00b894}
@media (prefers-color-scheme:dark){:root{color-scheme:dark;--page:#111;--box:#191919;--ink:#efefef;--faint:#9c9c9c;--timeline:#338ced;--window:#e76624;--library:#00a888}}
body{margin:0;padding:24px;background:var(--page);color:var(--ink);font:14px/1.45 system-ui,sans-serif}
h1{font-size:22px;margin:0}h2{font-size:16px;margin:0}p{margin:4px 0 12px;color:var(--faint)}h3{font-size:14px;font-weight:400;margin:14px 0 4px}
section{background:var(--box);border-radius:10px;padding:16px;margin:16px 0}
i{display:inline-block;width:12px;height:12px;border-radius:3px;margin:0 6px 0 16px;vertical-align:-1px}
.flame{position:relative;overflow:hidden}
.flame div{position:absolute;box-sizing:border-box;height:21px;text-indent:5px;border-right:1px solid var(--box);border-radius:3px;color:#111;font-size:12px;line-height:21px;white-space:nowrap;overflow:hidden}
.timeline{background:var(--timeline)}.window{background:var(--window)}.library{background:var(--library)}
table{border-collapse:collapse;margin-top:14px;font-variant-numeric:tabular-nums}
th,td{padding:2px 24px 2px 0;text-align:right;font-weight:400}th{color:var(--faint)}th:first-child,td:first-child{text-align:left}
</style><h1>Where the time of a vidcut frame goes</h1>
<p>Each bar is a part of the frame and its width is its CPU time. The bars below it are the parts inside it. Point at a bar for its numbers.</p>
<p><i class="timeline"></i>the timeline of vidcut<i class="window"></i>the rest of vidcut<i class="library"></i>egui, eframe and wgpu</p>
"#;

pub(crate) enum Sum {
    EachFrame,
    AllFrames,
}

#[derive(Clone, Copy, Default)]
struct Spent {
    time: Duration,
    times: u32,
}

impl Spent {
    fn add(&mut self, more: Self) {
        self.time += more.time;
        self.times += more.times;
    }
}

struct Part {
    from: Identifier,
    name: String,
    side: &'static str,
    inside: Vec<usize>,
    now: Spent,
}

impl Part {
    fn waits(&self) -> bool {
        WAITS.contains(&self.name.as_str())
    }
}

struct Frame {
    spent: Vec<Spent>,
    waited: Duration,
}

struct View {
    title: String,
    spent: Vec<Spent>,
    frames: f64,
}

#[derive(Default)]
struct Flame {
    on: bool,
    keep: bool,
    parts: Vec<Part>,
    open: Vec<(usize, Instant)>,
    waited: Duration,
    frames: Vec<Frame>,
    page: String,
    list: String,
}

struct Line<'a> {
    name: &'a str,
    side: &'static str,
    times: Vec<Duration>,
    count: u32,
}

thread_local! {
    static FLAME: RefCell<Flame> = RefCell::default();
}

#[derive(Default)]
struct Said(String);

impl Visit for Said {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        }
    }
}

fn name(span: &Attributes<'_>) -> String {
    let mut said = Said::default();
    span.record(&mut said);
    let function = said.0.rsplit("::").find(|part| !part.starts_with('{'));
    match function {
        Some(function) if !function.is_empty() => function.to_string(),
        _ => span.metadata().name().to_string(),
    }
}

fn plain(name: &str) -> String {
    (name.replace('&', "&amp;").replace('<', "&lt;")).replace('"', "&quot;")
}

impl Flame {
    fn part(&mut self, span: &Attributes<'_>) -> Option<usize> {
        if !self.on {
            return None;
        }
        let from = span.metadata().callsite();
        let above = self.open.last().map(|(at, _)| *at);
        if above.is_some_and(|at| self.parts[at].waits()) {
            return None;
        }
        let known = match above {
            Some(at) => {
                let mut inside = self.parts[at].inside.iter().copied();
                inside.find(|&at| self.parts[at].from == from)
            }
            None if self.parts.first().is_some_and(|p| p.from == from) => Some(0),
            None if self.parts.is_empty() && name(span) == FRAME => None,
            None => return None,
        };
        if known.is_some() {
            return known;
        }
        let new = self.parts.len();
        let target = span.metadata().target();
        self.parts.push(Part {
            from,
            name: name(span),
            side: match target {
                t if t.starts_with("vidcut_window::panels::timeline") => "timeline",
                t if t.starts_with("vidcut") => "window",
                _ => "library",
            },
            inside: Vec::new(),
            now: Spent::default(),
        });
        if let Some(at) = above {
            self.parts[at].inside.push(new);
        }
        Some(new)
    }

    fn close(&mut self, end: Instant) {
        let Some((at, start)) = self.open.pop() else {
            return;
        };
        let time = end - start;
        let part = &mut self.parts[at];
        if part.waits() {
            self.waited += time;
            for (_, start) in &mut self.open {
                *start += time;
            }
        } else {
            part.now.add(Spent { time, times: 1 });
        }
        if self.open.is_empty() {
            let spent = (self.parts.iter_mut())
                .map(|part| std::mem::take(&mut part.now))
                .collect();
            let waited = std::mem::take(&mut self.waited);
            if self.keep {
                self.frames.push(Frame { spent, waited });
            }
        }
    }

    fn own(&self, at: usize, spent: &[Spent]) -> Duration {
        let inside = self.parts[at].inside.iter().map(|&at| spent[at].time);
        spent[at].time.saturating_sub(inside.sum())
    }

    fn draw(&self, at: usize, left: f64, row: usize, view: &View, out: &mut String) -> usize {
        let part = &self.parts[at];
        let spent = view.spent[at];
        let whole = view.spent[0].time.as_secs_f64();
        let share = |time: Duration| time.as_secs_f64() / whole * 100.0;
        let width = share(spent.time);
        if width < THINNEST {
            return row;
        }
        let _ = write!(
            out,
            "<div class=\"{}\" style=\"left:{left:.3}%;width:{width:.3}%;top:{}px\" \
             title=\"{name}: {ms:.3} ms, {width:.1}% of the time, {:.2} times\">{name} {ms:.2} ms</div>",
            part.side,
            row * ROW,
            f64::from(spent.times) / view.frames,
            name = plain(&part.name),
            ms = view.ms(spent.time),
        );
        let mut left = left;
        let mut rows = row + 1;
        for &below in &part.inside {
            rows = rows.max(self.draw(below, left, row + 1, view, out));
            left += share(view.spent[below].time);
        }
        rows
    }

    fn views(&self, sum: Sum) -> Vec<View> {
        let all = |frame: &Frame| {
            let mut spent = frame.spent.clone();
            spent.resize(self.parts.len(), Spent::default());
            spent
        };
        let one = |title: &str, frame: &Frame| View {
            title: title.to_string(),
            spent: all(frame),
            frames: 1.0,
        };
        let mut order: Vec<&Frame> = self.frames.iter().collect();
        order.sort_by_key(|frame| frame.spent[0].time);
        let mut total = vec![Spent::default(); self.parts.len()];
        for frame in &order {
            for (sum, more) in total.iter_mut().zip(&frame.spent) {
                sum.add(*more);
            }
        }
        let (title, frames) = match sum {
            Sum::EachFrame => ("Mean", order.len() as f64),
            Sum::AllFrames => ("All frames together", 1.0),
        };
        let mut views = vec![View {
            title: title.to_string(),
            spent: total,
            frames,
        }];
        let (p99, last) = (p99(order.len()), order.len() - 1);
        if p99 < last {
            views.push(one("p99", order[p99]));
        }
        views.push(one("Slowest frame", order[last]));
        views
    }

    fn lines(&self, views: &[View]) -> Vec<Line<'_>> {
        let mut lines: HashMap<(&str, &str), Line<'_>> = HashMap::new();
        for (at, part) in self.parts.iter().enumerate() {
            let line = lines.entry((&part.name, part.side)).or_insert(Line {
                name: &part.name,
                side: part.side,
                times: vec![Duration::ZERO; views.len()],
                count: 0,
            });
            for (time, view) in line.times.iter_mut().zip(views) {
                *time += self.own(at, &view.spent);
            }
            line.count += views[0].spent[at].times;
        }
        let mut lines: Vec<Line<'_>> = lines.into_values().filter(|l| l.count > 0).collect();
        lines.sort_by_key(|line| std::cmp::Reverse(line.times[0]));
        lines
    }

    fn told(&self, title: &str, views: &[View]) -> String {
        let mean = &views[0];
        let whole = mean.ms(mean.spent[0].time);
        let mut out = format!("\n{title}: {whole:.2} ms, {} frames\n", self.frames.len());
        let mut row = |ms: f64, side: &str, name: &str| {
            let share = ms / whole * 100.0;
            let _ = writeln!(out, "{ms:>9.3} ms {share:>5.1}%  {side:<9} {name}");
        };
        let (mut small, mut count) = (0.0, 0);
        for line in self.lines(views) {
            let ms = mean.ms(line.times[0]);
            if ms / whole * 100.0 >= SMALL {
                row(ms, line.side, line.name);
            } else {
                small += ms;
                count += 1;
            }
        }
        row(small, "", &format!("{count} parts under {SMALL:.0}% each"));
        out
    }

    fn section(&self, title: &str, views: &[View]) -> String {
        let waited: Duration = self.frames.iter().map(|frame| frame.waited).sum();
        let mut out = format!(
            "<section><h2>{title}</h2><p>Frames: {}. Not in the times: {:.2} ms for each frame \
             to hand over to the graphics card and to wait for the screen.</p>",
            self.frames.len(),
            waited.as_secs_f64() * 1000.0 / self.frames.len() as f64,
        );
        for view in views {
            let mut bars = String::new();
            let rows = self.draw(0, 0.0, 0, view, &mut bars);
            let _ = write!(
                out,
                "<h3>{}: {:.2} ms</h3><div class=\"flame\" style=\"height:{}px\">{bars}</div>",
                view.title,
                view.ms(view.spent[0].time),
                rows * ROW,
            );
        }
        let lines = self.lines(views);
        out += "<table><tr><th>slowest parts, without the parts inside them";
        for view in views {
            let _ = write!(out, "<th>{}", view.title);
        }
        out += "<th>times";
        for line in &lines[..lines.len().min(SLOWEST)] {
            let _ = write!(out, "<tr><td>{}", plain(line.name));
            for (time, view) in line.times.iter().zip(views) {
                let _ = write!(out, "<td>{:.2} ms", view.ms(*time));
            }
            let _ = write!(out, "<td>{:.2}", f64::from(line.count) / views[0].frames);
        }
        out + "</table></section>\n"
    }
}

impl View {
    fn ms(&self, time: Duration) -> f64 {
        time.as_secs_f64() * 1000.0 / self.frames
    }
}

pub(crate) fn p99(count: usize) -> usize {
    (count * 99).div_ceil(100).saturating_sub(1)
}

struct Recorder;

impl Subscriber for Recorder {
    fn enabled(&self, data: &Metadata<'_>) -> bool {
        data.is_span()
    }

    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let part = FLAME.with_borrow_mut(|f| f.part(span));
        Id::from_u64(part.map_or(OUTSIDE, |at| at as u64 + 1))
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {}

    fn enter(&self, id: &Id) {
        let id = id.into_u64();
        if id != OUTSIDE {
            FLAME.with_borrow_mut(|f| {
                if f.on {
                    f.open.push((id as usize - 1, Instant::now()));
                }
            });
        }
    }

    fn exit(&self, id: &Id) {
        let end = Instant::now();
        if id.into_u64() != OUTSIDE {
            FLAME.with_borrow_mut(|f| f.close(end));
        }
    }
}

pub(crate) fn start() -> anyhow::Result<()> {
    FLAME.with_borrow_mut(|f| f.on = true);
    Ok(tracing::subscriber::set_global_default(Recorder)?)
}

pub(crate) fn keep(this_frame: bool) {
    FLAME.with_borrow_mut(|f| f.keep = this_frame);
}

pub(crate) fn finish(title: &str, sum: Sum) {
    FLAME.with_borrow_mut(|f| {
        if !f.frames.is_empty() {
            let views = f.views(sum);
            let (section, list) = (f.section(title, &views), f.told(title, &views));
            f.page.push_str(&section);
            f.list.push_str(&list);
            f.frames.clear();
        }
    });
}

pub(crate) fn save(file: &Path) -> std::io::Result<()> {
    FLAME.with_borrow(|f| std::fs::write(file, format!("{HEAD}{}</html>\n", f.page)))
}

pub(crate) fn list() -> String {
    FLAME.with_borrow(|f| f.list.clone())
}
