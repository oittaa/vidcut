use std::cell::Cell;
use std::collections::BTreeMap;

use vidcut_project::image::Image;

use super::{MEMORY, TileKey};
use crate::live::draw::Card;

const SIDE: usize = 2048;
const MOST: usize = MEMORY / (SIDE * SIDE * 4);

pub trait Sheets {
    fn made(&mut self, sheet: &wgpu::TextureView) -> u64;
    fn gone(&mut self, sheet: u64);
}

type Host<'a> = (Option<&'a Card>, &'a mut dyn Sheets);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Picture {
    pub sheet: u64,
    pub from: [u16; 2],
    pub size: [u16; 2],
    pub side: [usize; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    page: u64,
    from: [u16; 2],
    size: [u16; 2],
}

struct Shelf {
    top: usize,
    height: usize,
    right: usize,
}

struct Page {
    texture: Option<wgpu::Texture>,
    sheet: u64,
    side: [usize; 2],
    shelves: Vec<Shelf>,
    held: Vec<TileKey>,
    used: Cell<u64>,
}

#[derive(Default)]
pub struct Pages {
    pages: BTreeMap<u64, Page>,
    made: u64,
}

impl Page {
    fn new((card, sheets): Host<'_>, side: [usize; 2]) -> Self {
        let texture = card.map(|card| {
            card.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("thumbnails"),
                size: wgpu::Extent3d {
                    width: side[0] as u32,
                    height: side[1] as u32,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        });
        let sheet =
            (texture.as_ref()).map_or(0, |t| sheets.made(&t.create_view(&Default::default())));
        Self {
            texture,
            sheet,
            side,
            shelves: Vec::new(),
            held: Vec::new(),
            used: Cell::new(0),
        }
    }

    fn write(&self, card: &Card, [x, y]: [usize; 2], image: &Image, [w, h]: [usize; 2]) {
        let Some(texture) = &self.texture else {
            return;
        };
        card.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d {
                    x: x as u32,
                    y: y as u32,
                    z: 0,
                },
                ..texture.as_image_copy()
            },
            &edged(image, [w, h]),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: w as u32,
                height: h as u32,
                depth_or_array_layers: 1,
            },
        );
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

fn edged(image: &Image, [w, h]: [usize; 2]) -> Vec<u8> {
    let [wide, high] = [image.width as usize, image.height as usize];
    let mut pixels = Vec::with_capacity(4 * w * h);
    for y in 0..h {
        let row = y.saturating_sub(1).min(high - 1) * wide;
        for x in 0..w {
            let at = 4 * (row + x.saturating_sub(1).min(wide - 1));
            let [r, g, b, a] = [0, 1, 2, 3].map(|k| image.rgba[at + k]);
            let over = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
            pixels.extend([over(r), over(g), over(b), a]);
        }
    }
    pixels
}

impl Pages {
    pub fn add(
        &mut self,
        key: &TileKey,
        image: &Image,
        clock: u64,
        (card, sheets): Host<'_>,
    ) -> Option<(Spot, Vec<TileKey>)> {
        if image.width == 0 || image.height == 0 {
            return None;
        }
        let size = [image.width, image.height].map(|v| v as usize + 2);
        let (page, at, gone) = self.place(size, clock, (card, sheets));
        let held = self.pages.get_mut(&page)?;
        held.used.set(clock);
        held.held.push(key.clone());
        if let Some(card) = card {
            held.write(card, at, image, size);
        }
        let spot = Spot {
            page,
            from: at.map(|v| v as u16 + 1),
            size: [image.width as u16, image.height as u16],
        };
        Some((spot, gone))
    }

    fn oldest(&self, clock: u64, fits: impl Fn(&Page) -> bool) -> Option<u64> {
        let resting = |p: &Page| p.used.get() + 1 < clock;
        (self.pages.iter())
            .filter(|(_, p)| resting(p) && fits(p))
            .min_by_key(|(_, p)| p.used.get())
            .map(|(&made, _)| made)
    }

    pub fn shrink(&mut self, clock: u64, sheets: &mut dyn Sheets) -> Vec<TileKey> {
        let mut gone = Vec::new();
        while self.pages.len() > MOST
            && let Some(made) = self.oldest(clock, |_| true)
            && let Some(page) = self.pages.remove(&made)
        {
            sheets.gone(page.sheet);
            gone.extend(page.held);
        }
        gone
    }

    fn place(
        &mut self,
        size: [usize; 2],
        clock: u64,
        host: Host<'_>,
    ) -> (u64, [usize; 2], Vec<TileKey>) {
        for (&made, page) in &mut self.pages {
            if let Some(at) = page.room(size) {
                return (made, at, Vec::new());
            }
        }
        let fits = |p: &Page| size[0] <= p.side[0] && size[1] <= p.side[1];
        let oldest = (self.oldest(clock, fits)).filter(|_| self.pages.len() >= MOST);
        let mut page = match oldest.and_then(|made| self.pages.remove(&made)) {
            Some(page) => page,
            None => Page::new(host, size.map(|v| v.max(SIDE))),
        };
        page.shelves.clear();
        let gone = std::mem::take(&mut page.held);
        let at = page.room(size).expect("an empty page holds it");
        self.made += 1;
        self.pages.insert(self.made, page);
        (self.made, at, gone)
    }

    pub fn show(&self, spot: Spot, clock: u64) -> Picture {
        let page = &self.pages[&spot.page];
        page.used.set(clock);
        Picture {
            sheet: page.sheet,
            from: spot.from,
            size: spot.size,
            side: page.side,
        }
    }

    pub fn holds(&self, spot: Spot) -> bool {
        self.pages.contains_key(&spot.page)
    }

    pub fn use_again(&self, spots: &[Spot], clock: u64) -> bool {
        let held = spots.iter().all(|&s| self.holds(s));
        if held {
            (spots.iter()).for_each(|s| self.pages[&s.page].used.set(clock));
        }
        held
    }
}
