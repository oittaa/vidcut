use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use vidcut_base::lru::ByBytes;

pub trait MaskCache: Send + Sync {
    fn read(&self, name: &str) -> Option<Vec<u8>>;
    fn write(&self, name: &str, bytes: &[u8]);
    fn has(&self, name: &str) -> bool;
}

static CACHE: OnceLock<&'static dyn MaskCache> = OnceLock::new();

pub fn set_cache(cache: &'static dyn MaskCache) {
    let _ = CACHE.set(cache);
}

pub const SIDE: usize = 256;
const CELLS: usize = SIDE * SIDE;
const MAPS_BYTES: usize = 256 << 20;
pub const MOST_CLICKS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    pub joins: bool,
    pub clicked_stays: bool,
}

pub const RULES: Rules = Rules {
    joins: true,
    clicked_stays: true,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Tiny,
    Large,
}

impl Size {
    pub fn of(quality: crate::model::MaskQuality) -> Self {
        match quality {
            crate::model::MaskQuality::Faster => Self::Tiny,
            crate::model::MaskQuality::Better => Self::Large,
        }
    }

    pub fn model(self) -> &'static crate::catalog::Model {
        match self {
            Self::Tiny => &crate::catalog::SAM21_TINY,
            Self::Large => &crate::catalog::SAM21_LARGE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub at: [f64; 2],
    pub negative: bool,
}

type Maps = ByBytes<String, Arc<[f32]>>;

#[derive(Clone, Default)]
pub struct MaskMaps(Arc<Mutex<Maps>>);

impl MaskMaps {
    fn hold(&self, name: &str, map: Arc<[f32]>) {
        let mut k = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        k.insert(name.to_string(), map, CELLS * std::mem::size_of::<f32>());
        k.fit(MAPS_BYTES);
    }

    pub fn put(&self, name: &str, map: Arc<[f32]>) {
        if map.len() != CELLS {
            return;
        }
        put(name, map.clone());
        self.hold(name, map);
    }

    pub fn get(&self, name: &str) -> Option<Arc<[f32]>> {
        if let Some(m) = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
        {
            return Some(m.clone());
        }
        let map = get(name)?;
        self.hold(name, map.clone());
        Some(map)
    }

    pub fn has(&self, name: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(name)
            || has(name)
    }
}

pub const UNMADE: &str = "";

pub fn name(model: &str, picture: &str, points: &[Point]) -> String {
    let mut text = format!("{model}\n{picture}");
    for p in points {
        let [x, y] = p.at;
        text.push_str(&format!("\n{x:?} {y:?} {}", p.negative));
    }
    crate::fingerprint::short_digest(text.as_bytes())
}

pub fn put(name: &str, map: Arc<[f32]>) {
    if map.len() != CELLS {
        return;
    }
    let bytes: Vec<u8> = map.iter().flat_map(|v| v.to_le_bytes()).collect();
    if let Some(cache) = CACHE.get() {
        cache.write(name, &bytes);
    }
}

pub fn get(name: &str) -> Option<Arc<[f32]>> {
    let bytes = CACHE.get()?.read(name)?;
    if bytes.len() != CELLS * std::mem::size_of::<f32>() {
        return None;
    }
    Some(
        (bytes.as_chunks::<4>().0.iter())
            .map(|c| f32::from_le_bytes(*c))
            .collect(),
    )
}

pub fn has(name: &str) -> bool {
    CACHE.get().is_some_and(|cache| cache.has(name))
}

pub fn value(map: &[f32], [x, y]: [f64; 2]) -> f32 {
    let last = SIDE - 1;
    let cell = |v: f64| (v * SIDE as f64 - 0.5).max(0.0);
    let (u, v) = (cell(x), cell(y));
    let (x0, y0) = ((u as usize).min(last), (v as usize).min(last));
    let (x1, y1) = ((x0 + 1).min(last), (y0 + 1).min(last));
    let (tx, ty) = ((u - x0 as f64) as f32, (v - y0 as f64) as f32);
    let at = |x: usize, y: usize| map[y * SIDE + x];
    let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * tx;
    let bottom = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * tx;
    top + (bottom - top) * ty
}

pub const MOST_STROKES: usize = 256;
