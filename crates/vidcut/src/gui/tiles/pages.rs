use std::cell::Cell;

use eframe::egui::{Color32, ColorImage, Context, Painter, Rect, TextureHandle, TextureId, pos2};
use eframe::egui::{TextureOptions, vec2};
use vidcut_av::thumbs::Image;

use super::{MEMORY, TileKey};

const SIDE: usize = 2048;
const MOST: usize = MEMORY / (SIDE * SIDE * 4);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picture {
    pub texture: TextureId,
    pub from: [u16; 2],
    pub size: [u16; 2],
    side: [usize; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub page: usize,
    made: u64,
    from: [u16; 2],
    size: [u16; 2],
}

struct Shelf {
    top: usize,
    height: usize,
    right: usize,
}

struct Page {
    texture: TextureHandle,
    side: [usize; 2],
    shelves: Vec<Shelf>,
    held: Vec<TileKey>,
    used: Cell<u64>,
    made: u64,
}

#[derive(Default)]
pub struct Pages {
    pages: Vec<Page>,
    made: u64,
}

impl Picture {
    pub fn uv(&self) -> Rect {
        let part = |at: u16, axis: usize| f32::from(at) / self.side[axis] as f32;
        let from = pos2(part(self.from[0], 0), part(self.from[1], 1));
        Rect::from_min_size(from, vec2(part(self.size[0], 0), part(self.size[1], 1)))
    }

    pub fn paint(&self, painter: &Painter, rect: Rect, tint: Color32) {
        painter.image(self.texture, rect, self.uv(), tint);
    }
}

impl Page {
    fn new(ctx: &Context, side: [usize; 2], made: u64) -> Self {
        let empty = ColorImage::filled(side, Color32::TRANSPARENT);
        Self {
            texture: ctx.load_texture("thumbnails", empty, TextureOptions::LINEAR),
            side,
            shelves: Vec::new(),
            held: Vec::new(),
            used: Cell::new(0),
            made,
        }
    }

    fn room(&mut self, [w, h]: [usize; 2]) -> Option<[usize; 2]> {
        let fits = |s: &&mut Shelf| s.height == h && s.right + w <= self.side[0];
        if let Some(shelf) = self.shelves.iter_mut().find(fits) {
            let at = [shelf.right, shelf.top];
            shelf.right += w;
            return Some(at);
        }
        let top = self.shelves.last().map_or(0, |s| s.top + s.height);
        if top + h > self.side[1] || w > self.side[0] {
            return None;
        }
        self.shelves.push(Shelf {
            top,
            height: h,
            right: w,
        });
        Some([0, top])
    }
}

fn edged(image: &Image, [w, h]: [usize; 2]) -> ColorImage {
    let [wide, high] = [image.width as usize, image.height as usize];
    let pixels = (0..h).flat_map(|y| {
        let row = y.saturating_sub(1).min(high - 1) * wide;
        (0..w).map(move |x| {
            let at = 4 * (row + x.saturating_sub(1).min(wide - 1));
            let [r, g, b, a] = [0, 1, 2, 3].map(|k| image.rgba[at + k]);
            Color32::from_rgba_unmultiplied(r, g, b, a)
        })
    });
    ColorImage::new([w, h], pixels.collect())
}

impl Pages {
    pub fn add(
        &mut self,
        ctx: &Context,
        key: &TileKey,
        image: &Image,
        clock: u64,
    ) -> Option<(Spot, Vec<TileKey>)> {
        if image.width == 0 || image.height == 0 {
            return None;
        }
        let size = [image.width, image.height].map(|v| v as usize + 2);
        let (page, at, gone) = self.place(ctx, size, clock);
        let held = &mut self.pages[page];
        held.used.set(clock);
        held.held.push(key.clone());
        (held.texture).set_partial(at, edged(image, size), TextureOptions::LINEAR);
        let spot = Spot {
            page,
            made: held.made,
            from: at.map(|v| v as u16 + 1),
            size: [image.width as u16, image.height as u16],
        };
        Some((spot, gone))
    }

    fn place(
        &mut self,
        ctx: &Context,
        size: [usize; 2],
        clock: u64,
    ) -> (usize, [usize; 2], Vec<TileKey>) {
        for (i, page) in self.pages.iter_mut().enumerate() {
            if let Some(at) = page.room(size) {
                return (i, at, Vec::new());
            }
        }
        self.made += 1;
        let resting = |p: &Page| p.used.get() + 1 < clock;
        let fits = |p: &Page| size[0] <= p.side[0] && size[1] <= p.side[1];
        let oldest = (self.pages.iter().enumerate())
            .filter(|(_, p)| resting(p) && fits(p))
            .min_by_key(|(_, p)| p.used.get())
            .map(|(i, _)| i)
            .filter(|_| self.pages.len() >= MOST);
        let Some(i) = oldest else {
            let side = size.map(|v| v.max(SIDE));
            let mut page = Page::new(ctx, side, self.made);
            let at = page.room(size).expect("made to hold it");
            self.pages.push(page);
            return (self.pages.len() - 1, at, Vec::new());
        };
        let page = &mut self.pages[i];
        page.made = self.made;
        page.shelves.clear();
        let gone = std::mem::take(&mut page.held);
        let at = page.room(size).expect("an empty page holds it");
        (i, at, gone)
    }

    pub fn show(&self, spot: Spot, clock: u64) -> Picture {
        let page = &self.pages[spot.page];
        page.used.set(clock);
        Picture {
            texture: page.texture.id(),
            from: spot.from,
            size: spot.size,
            side: page.side,
        }
    }

    pub fn holds(&self, spot: Spot) -> bool {
        self.pages[spot.page].made == spot.made
    }

    pub fn use_again(&self, spots: &[Spot], clock: u64) -> bool {
        let held = spots.iter().all(|&s| self.holds(s));
        if held {
            (spots.iter()).for_each(|s| self.pages[s.page].used.set(clock));
        }
        held
    }
}
