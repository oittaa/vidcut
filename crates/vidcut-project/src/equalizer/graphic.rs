use std::f64::consts::{FRAC_1_SQRT_2, PI, SQRT_2};

use super::{Biquad, Curve};

const LOWEST_HZ: f64 = 62.5;
const TOP: f64 = 0.45;
const BELL_Q: f64 = 0.7;
const TRIAL_DB: f64 = 17.0;
const LEAST_DB: f64 = 1e-3;
const LOWEST_SEEN_HZ: f64 = 10.0;
const SEEN_STEPS: f64 = 48.0;

#[derive(Debug, Clone)]
pub struct Graphic {
    pub gain: f64,
    pub stages: Vec<Biquad>,
}

impl Graphic {
    pub(crate) fn loudest(&self, rate: f64) -> f64 {
        let top = rate / 2.0;
        let steps = (SEEN_STEPS * (top / LOWEST_SEEN_HZ).log2()).ceil() as i32;
        (0..=steps)
            .map(|k| (LOWEST_SEEN_HZ * 2f64.powf(f64::from(k) / SEEN_STEPS)).min(top))
            .map(|f| {
                let w = 2.0 * PI * f / rate;
                self.stages.iter().map(|s| s.magnitude(w)).product::<f64>()
            })
            .fold(0.0, f64::max)
            * self.gain
    }
}

impl Curve for Graphic {
    fn stages(&self, _rate: f64) -> Vec<Biquad> {
        self.stages.clone()
    }
}

fn band(k: usize, n: usize, gain: f64, center: f64, rate: f64) -> Biquad {
    if k == 0 {
        Biquad::shelf(false, gain, center * SQRT_2, FRAC_1_SQRT_2, rate)
    } else if k + 1 == n {
        Biquad::shelf(true, gain, center * FRAC_1_SQRT_2, FRAC_1_SQRT_2, rate)
    } else {
        Biquad::peak(gain, center, BELL_Q, rate)
    }
}

fn db(stage: &Biquad, freq: f64, rate: f64) -> f64 {
    20.0 * stage.magnitude(2.0 * PI * freq / rate).log10()
}

fn solve(mut m: Vec<Vec<f64>>, mut v: Vec<f64>) -> Vec<f64> {
    let n = v.len();
    for c in 0..n {
        let p = (c..n)
            .max_by(|a, b| m[*a][c].abs().total_cmp(&m[*b][c].abs()))
            .unwrap_or(c);
        m.swap(c, p);
        v.swap(c, p);
        if m[c][c].abs() < f64::EPSILON {
            continue;
        }
        for r in c + 1..n {
            let k = m[r][c] / m[c][c];
            for j in c..n {
                m[r][j] -= k * m[c][j];
            }
            v[r] -= k * v[c];
        }
    }
    let mut x = vec![0.0; n];
    for c in (0..n).rev() {
        let rest: f64 = (c + 1..n).map(|j| m[c][j] * x[j]).sum();
        x[c] = if m[c][c].abs() < f64::EPSILON {
            0.0
        } else {
            (v[c] - rest) / m[c][c]
        };
    }
    x
}

fn fit(points: &[(f64, f64)], centers: &[f64], trial: &[f64], rate: f64) -> Vec<f64> {
    let n = centers.len();
    let columns: Vec<Vec<f64>> = (0..n)
        .map(|k| {
            let stage = band(k, n, trial[k], centers[k], rate);
            points
                .iter()
                .map(|(f, _)| db(&stage, *f, rate) / trial[k])
                .collect()
        })
        .collect();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let wanted: Vec<f64> = points.iter().map(|(_, t)| *t).collect();
    let normal = (0..n)
        .map(|a| (0..n).map(|b| dot(&columns[a], &columns[b])).collect())
        .collect();
    let right = (0..n).map(|a| dot(&columns[a], &wanted)).collect();
    solve(normal, right)
}

pub(crate) fn graphic(levels_db: &[f64], rate: f64) -> Graphic {
    let centers: Vec<f64> = (0..levels_db.len())
        .map(|k| LOWEST_HZ * 2f64.powi(k as i32))
        .take_while(|c| *c < TOP * rate)
        .collect();
    let n = centers.len();
    if n == 0 {
        return Graphic {
            gain: 1.0,
            stages: Vec::new(),
        };
    }
    let mean = levels_db[..n].iter().sum::<f64>() / n as f64;
    let mut points = Vec::with_capacity(2 * n);
    for k in 0..n {
        points.push((centers[k], levels_db[k] - mean));
        if k + 1 < n {
            let between = (levels_db[k] + levels_db[k + 1]) / 2.0 - mean;
            points.push((centers[k] * SQRT_2, between));
        }
    }
    let mut above = centers[n - 1] * SQRT_2;
    while above < TOP * rate {
        points.push((above, levels_db[n - 1] - mean));
        above *= SQRT_2;
    }
    let first = fit(&points, &centers, &vec![TRIAL_DB; n], rate);
    let trial: Vec<f64> = first
        .iter()
        .map(|g| if g.abs() > LEAST_DB { *g } else { TRIAL_DB })
        .collect();
    let gains = fit(&points, &centers, &trial, rate);
    Graphic {
        gain: 10f64.powf(mean / 20.0),
        stages: (0..n)
            .map(|k| band(k, n, gains[k], centers[k], rate))
            .collect(),
    }
}
