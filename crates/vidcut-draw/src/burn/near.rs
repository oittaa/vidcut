use zeno::{Command, Vector};

const BESIDE: f32 = 1024.0;
const LONGEST: f32 = 16_384.0;
const HALVES: u32 = 64;

struct Room {
    least: Vector,
    most: Vector,
}

pub(super) fn near(path: &[Command], [w, h]: [u32; 2]) -> Vec<Command> {
    use Command::{Close, CurveTo, LineTo, MoveTo, QuadTo};
    let room = Room {
        least: Vector::new(-BESIDE, -BESIDE),
        most: Vector::new(w as f32 + BESIDE, h as f32 + BESIDE),
    };
    let mut out = Vec::with_capacity(path.len());
    let (mut start, mut now) = (Vector::ZERO, Vector::ZERO);
    for command in path {
        match *command {
            MoveTo(p) => {
                room.line(now, start, &mut out);
                out.push(MoveTo(room.nearest(p)));
                (start, now) = (p, p);
            }
            LineTo(p) => {
                room.line(now, p, &mut out);
                now = p;
            }
            QuadTo(c, p) => {
                room.keep([now, c, p], &|[_, c, p]| QuadTo(c, p), HALVES, &mut out);
                now = p;
            }
            CurveTo(c, d, p) => {
                let curve = |[_, c, d, p]: [Vector; 4]| CurveTo(c, d, p);
                room.keep([now, c, d, p], &curve, HALVES, &mut out);
                now = p;
            }
            Close => {
                room.line(now, start, &mut out);
                out.push(Close);
                now = start;
            }
        }
    }
    room.line(now, start, &mut out);
    out
}

impl Room {
    fn nearest(&self, p: Vector) -> Vector {
        Vector::new(
            p.x.clamp(self.least.x, self.most.x),
            p.y.clamp(self.least.y, self.most.y),
        )
    }

    fn line(&self, from: Vector, to: Vector, out: &mut Vec<Command>) {
        if from != to {
            self.keep([from, to], &|[_, p]| Command::LineTo(p), HALVES, out);
        }
    }

    fn beside(&self, p: &[Vector]) -> bool {
        p.iter().all(|p| p.x <= self.least.x)
            || p.iter().all(|p| p.x >= self.most.x)
            || p.iter().all(|p| p.y <= self.least.y)
            || p.iter().all(|p| p.y >= self.most.y)
    }

    fn keep<const N: usize>(
        &self,
        p: [Vector; N],
        drawn: &impl Fn([Vector; N]) -> Command,
        halves: u32,
        out: &mut Vec<Command>,
    ) {
        let held = p.map(|p| self.nearest(p));
        let span = |side: fn(&Vector) -> f32| {
            let most = held.iter().map(side).fold(f32::MIN, f32::max);
            most - held.iter().map(side).fold(f32::MAX, f32::min)
        };
        let short = span(|p| p.x) <= LONGEST && span(|p| p.y) <= LONGEST;
        if short && held == p {
            out.push(drawn(p));
        } else if halves == 0 || short && self.beside(&p) {
            out.push(Command::LineTo(held[N - 1]));
        } else {
            for half in halved(p) {
                self.keep(half, drawn, halves - 1, out);
            }
        }
    }
}

fn halved<const N: usize>(mut p: [Vector; N]) -> [[Vector; N]; 2] {
    let (mut first, mut last) = (p, p);
    for k in 1..N {
        for i in 0..N - k {
            p[i] = p[i] * 0.5 + p[i + 1] * 0.5;
        }
        first[k] = p[0];
        last[N - 1 - k] = p[N - 1 - k];
    }
    [first, last]
}
