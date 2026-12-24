use std::sync::Arc;

use vidcut_plan::render::{Placed, Run, ShownTitle};
use vidcut_project::generators::in_timeline;
use vidcut_project::model::{
    Picture, TimelineSpace, Title, TitleLine, TitleMoment, TitleMotion, TitlePart,
};

use crate::{TitleKey, TitlePictures, keep_titles, title_pictures};
use vidcut_draw::burn::FontSet;
use vidcut_draw::screen::TitlePicture;
use vidcut_media::ffmpeg::{format, frame};

pub type Key = (Title, (u32, u32), u32, u64, Option<usize>);

pub type Placing = (Key, TimelineSpace, Option<Run>, bool);

const PIXEL: usize = 16;

const LARGEST: u32 = 8192;

const PLANES: [usize; 4] = [1, 2, 0, 3];

fn pictures(key: &Key, fonts: &FontSet) -> TitlePictures {
    let whole = TitleKey::Title(Box::new(key.clone()));
    if let Some(pictures) = title_pictures(&whole) {
        return pictures;
    }
    let pictures = drawn(key, fonts);
    keep_titles(whole, pictures.clone());
    pictures
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    by: [i32; 2],
    pivot: [f64; 2],
    turn: f64,
    moment: Option<TitleMoment>,
}

impl Move {
    const STILL: Self = Self {
        by: [0, 0],
        pivot: [0.0, 0.0],
        turn: 0.0,
        moment: None,
    };

    fn joins(&self, other: &Self) -> bool {
        self.by == other.by
            && self.turn == other.turn
            && (self.turn == 0.0 || self.pivot == other.pivot)
    }
}

fn steady(t: &Title, size: (u32, u32), timeline: u32) -> Title {
    let bare = Title {
        position: None,
        rotation: None,
        upper: t.upper.clone().map(|u| TitleLine {
            position: None,
            rotation: None,
            ..u
        }),
        ..t.clone()
    };
    let cut = t.shape_past_edge(size, timeline) || bare.shape_past_edge(size, timeline);
    Title {
        position: t.position.filter(|_| cut),
        ..bare
    }
}

fn moves(
    from: &Title,
    to: &Title,
    pictures: &TitlePictures,
    run: Run,
    size: (u32, u32),
) -> Option<Move> {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let mut each = pictures
        .iter()
        .zip(from.blocks())
        .zip(to.blocks())
        .filter_map(|((p, from_block), now)| {
            let p = p.as_ref()?;
            let [x0, y0] = from_block.pivot;
            let [x, y] = now.pivot;
            let boxes = (now.part == TitlePart::Shape)
                .then(|| from.shape_pixels(from_block.pivot, (w, h)))
                .flatten()
                .zip(to.shape_pixels(now.pivot, (w, h)));
            let by = match boxes {
                Some((a, b)) => [(b[0] - a[0]) as i32, (b[1] - a[1]) as i32],
                None if to.moves() => {
                    let top = run.top(0, h, (f64::from(p.lift), f64::from(p.travel)));
                    [((x - x0) * w).round() as i32, top.round() as i32 - p.top]
                }
                None => [
                    ((x * w).round() - (x0 * w).round()) as i32,
                    ((y * h).round() - (y0 * h).round()) as i32,
                ],
            };
            Some(Move {
                by,
                pivot: [x * w, y * h],
                turn: now.turn - from_block.turn,
                moment: None,
            })
        });
    let Some(first) = each.next() else {
        return Some(Move::STILL);
    };
    each.all(|m| m.joins(&first)).then_some(first)
}

fn bounds(pictures: &TitlePictures, at: &[[i32; 2]]) -> [i32; 4] {
    let shown: Vec<_> = pictures.iter().flatten().zip(at).collect();
    let x0 = shown.iter().map(|(_, [l, _])| *l).min().unwrap_or(0);
    let y0 = shown.iter().map(|(_, [_, t])| *t).min().unwrap_or(0);
    let x1 = shown.iter().map(|(p, [l, _])| l + p.width as i32).max();
    let y1 = shown.iter().map(|(p, [_, t])| t + p.height as i32).max();
    [
        x0,
        y0,
        x1.unwrap_or(x0 + 1).max(x0 + 1),
        y1.unwrap_or(y0 + 1).max(y0 + 1),
    ]
}

pub fn laid(
    shown: &ShownTitle,
    size: (u32, u32),
    colors: TimelineSpace,
    fonts: &FontSet,
) -> (Placing, Move) {
    let timeline = shown.height;
    let moment = shown.moment();
    let mut to = shown.title.sampled(shown.frame());
    let letters = to.letters_shown(moment);
    to.cut(true, true);
    let key = (
        steady(&to, size, timeline),
        size,
        timeline,
        fonts.id(),
        letters,
    );
    let pictures = pictures(&key, fonts);
    let [x0, y0, x1, y1] = bounds(&pictures, &places(&pictures, &key, None));
    let small = (x1 - x0) as u32 <= LARGEST && (y1 - y0) as u32 <= LARGEST;
    let (placing, still) = match moves(&key.0, &to, &pictures, shown.run, size).filter(|_| small) {
        Some(m) => ((key, colors, None, false), m),
        None => {
            let run = to.moves().then_some(shown.run);
            let key = (to, size, timeline, fonts.id(), letters);
            ((key, colors, run, true), Move::STILL)
        }
    };
    (placing, Move { moment, ..still })
}

fn slid(moment: TitleMoment, [x0, y0, x1, y1]: [f64; 4], (w, h): (f64, f64)) -> [f64; 2] {
    let (left, up) = (-x1.max(0.0), -y1.max(0.0));
    let (right, down) = ((w - x0).max(0.0), (h - y0).max(0.0));
    let past = match (moment.motion, moment.leaving) {
        (TitleMotion::SlideLeft, true) | (TitleMotion::SlideRight, false) => [left, 0.0],
        (TitleMotion::SlideRight, true) | (TitleMotion::SlideLeft, false) => [right, 0.0],
        (TitleMotion::SlideUp, true) | (TitleMotion::SlideDown, false) => [0.0, up],
        (TitleMotion::SlideDown, true) | (TitleMotion::SlideUp, false) => [0.0, down],
        _ => [0.0, 0.0],
    };
    past.map(|v| v * (1.0 - moment.eased()))
}

pub fn placed(origin: [i32; 2], made: (u32, u32), size: (u32, u32), m: Move) -> Placed {
    let (w, h) = (f64::from(size.0), f64::from(size.1));
    let (bw, bh) = (f64::from(made.0), f64::from(made.1));
    let [fx, fy, fw, fh] = vidcut_project::place::fitted(made, (1, 1), 0, size);
    let [bx, by] = origin.map(f64::from);
    let [dx, dy] = m.by.map(f64::from);
    let corner = [bx + dx, by + dy];
    let (sin, cos) = m.turn.to_radians().sin_cos();
    let turned = |[x, y]: [f64; 2]| {
        let (u, v) = (x - m.pivot[0], y - m.pivot[1]);
        [
            m.pivot[0] + u * cos + v * sin,
            m.pivot[1] - u * sin + v * cos,
        ]
    };
    let share = |motion| m.moment.filter(|n| n.motion == motion).map(|n| n.eased());
    let grown = share(TitleMotion::Zoom);
    let (held, [px, py]) = match (grown, m.turn == 0.0) {
        (Some(_), _) => {
            let middle = [corner[0] + bw / 2.0, corner[1] + bh / 2.0];
            (middle, turned(middle))
        }
        (None, true) => (corner, corner),
        (None, false) => (m.pivot, m.pivot),
    };
    let anchor = [(held[0] - corner[0]) / bw, (held[1] - corner[1]) / bh];
    let [sx, sy] = m.moment.map_or([0.0, 0.0], |moment| {
        let [x, y] = corner;
        let at = [[x, y], [x + bw, y], [x, y + bh], [x + bw, y + bh]].map(turned);
        let least = |i: usize| at.iter().map(|p| p[i]).fold(f64::MAX, f64::min);
        let most = |i: usize| at.iter().map(|p| p[i]).fold(f64::MIN, f64::max);
        slid(moment, [least(0), least(1), most(0), most(1)], (w, h))
    });
    let (px, py) = (px + sx, py + sy);
    let scale = grown.unwrap_or(1.0);
    let picture = Picture {
        position: Some([
            0.5 + (px - fx - anchor[0] * fw) / fw,
            0.5 + (py - fy - anchor[1] * fh) / fh,
        ]),
        zoom: Some([bw / fw * scale, bh / fh * scale]),
        opacity: share(TitleMotion::Fade),
        rotation: (m.turn != 0.0).then_some(m.turn),
        anchor: Some(anchor),
        ..Picture::default()
    };
    Placed {
        picture,
        ready: true,
        ..Placed::default()
    }
}

fn places(pictures: &TitlePictures, (t, (_, h), ..): &Key, run: Option<Run>) -> Vec<[i32; 2]> {
    pictures
        .iter()
        .zip(t.blocks())
        .filter_map(|(p, b)| Some((p.as_ref()?, b.part)))
        .map(|(p, part)| match run.filter(|_| part != TitlePart::Shape) {
            Some(run) => {
                let top = run.top(0, f64::from(*h), (f64::from(p.lift), f64::from(p.travel)));
                [p.left, top.round() as i32]
            }
            None => [p.left, p.top],
        })
        .collect()
}

fn recolored(cells: &mut [[f32; 4]], space: TimelineSpace) {
    let mut last = ([f32::NAN; 3], [0.0; 3]);
    for cell in cells.iter_mut().filter(|c| c[3] > 0.0) {
        let [r, g, b, a] = *cell;
        let color = [r / a, g / a, b / a];
        if color != last.0 {
            last = (
                color,
                in_timeline(color.map(f64::from), space).map(|v| v as f32),
            );
        }
        let [r, g, b] = last.1;
        *cell = [r * a, g * a, b * a, a];
    }
}

fn color(p: &TitlePicture, i: usize) -> [f32; 4] {
    match p.float {
        true => read(&p.rgba.as_chunks::<PIXEL>().0[i]),
        false => p.rgba.as_chunks::<4>().0[i].map(|v| f32::from(v) / 255.0),
    }
}

fn over(under: [f32; 4], top: [f32; 4]) -> [f32; 4] {
    let keep = 1.0 - top[3];
    std::array::from_fn(|c| top[c] + under[c] * keep)
}

fn read(cell: &[u8; PIXEL]) -> [f32; 4] {
    let (floats, _) = cell.as_chunks::<4>();
    std::array::from_fn(|c| f32::from_le_bytes(floats[c]))
}

pub fn frame((key, colors, run, within): &Placing, fonts: &FontSet) -> (frame::Video, [i32; 2]) {
    let pictures = pictures(key, fonts);
    let at = places(&pictures, key, *run);
    let [mut x0, mut y0, mut x1, mut y1] = bounds(&pictures, &at);
    if *within {
        let (fw, fh) = (key.1.0 as i32, key.1.1 as i32);
        (x0, y0) = (x0.clamp(0, fw - 1), y0.clamp(0, fh - 1));
        (x1, y1) = (x1.clamp(x0 + 1, fw), y1.clamp(y0 + 1, fh));
    }
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let shown: Vec<_> = pictures.iter().flatten().zip(at).collect();
    let mut f = frame::Video::new(format::Pixel::GBRAPF32LE, w, h);
    let mut row = vec![[0.0f32; 4]; w as usize];
    for y in 0..h as i32 {
        row.fill([0.0; 4]);
        for (p, [left, top]) in &shown {
            let (left, top) = (left - x0, top - y0);
            if y < top || y >= top + p.height as i32 {
                continue;
            }
            let from = (y - top) as usize * p.width as usize;
            for x in left.max(0)..(left + p.width as i32).min(w as i32) {
                let cell = &mut row[x as usize];
                *cell = over(*cell, color(p, from + (x - left) as usize));
            }
        }
        if !colors.is_sdr() {
            recolored(&mut row, *colors);
        }
        for (plane, c) in PLANES.into_iter().enumerate() {
            let start = y as usize * f.stride(plane);
            let data = &mut f.data_mut(plane)[start..start + w as usize * 4];
            for (cell, v) in data.as_chunks_mut::<4>().0.iter_mut().zip(&row) {
                *cell = v[c].to_le_bytes();
            }
        }
    }
    vidcut_media::card::held::tag(&mut f, *colors);
    (f, [x0, y0])
}

fn drawn((t, size, timeline, _, letters): &Key, fonts: &FontSet) -> TitlePictures {
    vidcut_draw::burn::title_blocks(fonts, t, *size, *timeline, *letters)
        .into_iter()
        .map(|sprite| {
            sprite.map(|sprite| {
                Arc::new(TitlePicture {
                    left: sprite.x,
                    top: sprite.y,
                    width: sprite.width,
                    height: sprite.height,
                    lift: sprite.lift,
                    travel: sprite.travel,
                    frame: *size,
                    float: sprite.float,
                    rgba: sprite.premultiplied(),
                })
            })
        })
        .collect()
}
