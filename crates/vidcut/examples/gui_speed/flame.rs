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

const HEAD: &str = r#"<!DOCTYPE html><html lang="en"><meta charset="utf-8">
<title>Where the time of a vidcut frame goes</title><style>
:root{color-scheme:light;--page:#f7f7f7;--box:#fff;--ink:#191919;--faint:#666;--timeline:#257de0;--window:#f47230;--library:#00b894}
@media (prefers-color-scheme:dark){:root{color-scheme:dark;--page:#111;--box:#191919;--ink:#efefef;--faint:#9c9c9c;--timeline:#338ced;--window:#e76624;--library:#00a888}}
body{margin:0;padding:24px;background:var(--page);color:var(--ink);font:14px/1.45 system-ui,sans-serif}
h1{font-size:22px;margin:0}h2{font-size:16px;margin:0}p{margin:4px 0 12px;color:var(--faint)}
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

pub enum Sum {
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
    kept: Spent,
}

#[derive(Default)]
struct Flame {
    on: bool,
    keep: bool,
    parts: Vec<Part>,
    open: Vec<(usize, Instant)>,
    waited: Spent,
    page: String,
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
                t if t.starts_with("vidcut::gui::timeline") => "timeline",
                t if t.starts_with("vidcut") => "window",
                _ => "library",
            },
            inside: Vec::new(),
            now: Spent::default(),
            kept: Spent::default(),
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
        if WAITS.contains(&part.name.as_str()) {
            if self.keep {
                self.waited.add(Spent { time, times: 1 });
            }
            for (_, start) in &mut self.open {
                *start += time;
            }
        } else {
            part.now.add(Spent { time, times: 1 });
        }
        if self.open.is_empty() {
            for part in &mut self.parts {
                let now = std::mem::take(&mut part.now);
                if self.keep {
                    part.kept.add(now);
                }
            }
        }
    }

    fn own(&self, part: &Part) -> Duration {
        let inside = part.inside.iter().map(|&at| self.parts[at].kept.time);
        part.kept.time.saturating_sub(inside.sum())
    }

    fn draw(&self, at: usize, left: f64, row: usize, frames: f64, out: &mut String) -> usize {
        let part = &self.parts[at];
        let whole = self.parts[0].kept.time.as_secs_f64();
        let share = |time: Duration| time.as_secs_f64() / whole * 100.0;
        let width = share(part.kept.time);
        if width < THINNEST {
            return row;
        }
        let _ = write!(
            out,
            "<div class=\"{}\" style=\"left:{left:.3}%;width:{width:.3}%;top:{}px\" \
             title=\"{name}: {ms:.3} ms, {width:.1}% of the time, {:.1} times\">{name} {ms:.2} ms</div>",
            part.side,
            row * ROW,
            f64::from(part.kept.times) / frames,
            name = plain(&part.name),
            ms = part.kept.time.as_secs_f64() * 1000.0 / frames,
        );
        let mut left = left;
        let mut rows = row + 1;
        for &below in &part.inside {
            rows = rows.max(self.draw(below, left, row + 1, frames, out));
            left += share(self.parts[below].kept.time);
        }
        rows
    }

    fn section(&self, title: &str, sum: Sum) -> String {
        let whole = self.parts[0].kept;
        let (frames, per) = match sum {
            Sum::EachFrame => (f64::from(whole.times), "each frame"),
            Sum::AllFrames => (1.0, "all frames"),
        };
        let ms = |time: Duration| time.as_secs_f64() * 1000.0 / frames;
        let mut bars = String::new();
        let rows = self.draw(0, 0.0, 0, frames, &mut bars);
        let mut slowest: HashMap<&str, Spent> = HashMap::new();
        for part in self.parts.iter().filter(|p| p.kept.times > 0) {
            slowest.entry(&part.name).or_default().add(Spent {
                time: self.own(part),
                times: part.kept.times,
            });
        }
        let mut slowest: Vec<(&str, Spent)> = slowest.into_iter().collect();
        slowest.sort_by_key(|(_, spent)| std::cmp::Reverse(spent.time));
        let lines: String = slowest[..slowest.len().min(SLOWEST)]
            .iter()
            .map(|(name, spent)| {
                format!(
                    "<tr><td>{}<td>{:.2} ms<td>{:.0}%<td>{:.1}",
                    plain(name),
                    ms(spent.time),
                    spent.time.as_secs_f64() / whole.time.as_secs_f64() * 100.0,
                    f64::from(spent.times) / frames,
                )
            })
            .collect();
        format!(
            "<section><h2>{title}</h2><p>{:.2} ms of CPU time for {per} (frames: {}). \
             Not in it: {:.2} ms to hand over to the graphics card and to wait for the screen.</p>\
             <div class=\"flame\" style=\"height:{}px\">{bars}</div>\
             <table><tr><th>slowest parts, without the parts inside them<th>{per}<th>share<th>times\
             {lines}</table></section>\n",
            ms(whole.time),
            whole.times,
            ms(self.waited.time),
            rows * ROW,
        )
    }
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

pub fn start() -> anyhow::Result<()> {
    FLAME.with_borrow_mut(|f| f.on = true);
    Ok(tracing::subscriber::set_global_default(Recorder)?)
}

pub fn keep(this_frame: bool) {
    FLAME.with_borrow_mut(|f| f.keep = this_frame);
}

pub fn finish(title: &str, sum: Sum) {
    FLAME.with_borrow_mut(|f| {
        if f.parts.first().is_some_and(|whole| whole.kept.times > 0) {
            let section = f.section(title, sum);
            f.page.push_str(&section);
        }
        f.waited = Spent::default();
        for part in &mut f.parts {
            part.kept = Spent::default();
        }
    });
}

pub fn save(file: &Path) -> std::io::Result<()> {
    FLAME.with_borrow(|f| std::fs::write(file, format!("{HEAD}{}</html>\n", f.page)))
}
