use std::cell::RefCell;

use eframe::egui::{self, TextureHandle, TextureId, TextureOptions};
use vidcut_base::lru::Uncapped;
use vidcut_project::letters::Sprite;
use vidcut_project::model::{Clip, ClipId, Project, SheetKey, Title};

use crate::bridge::{self, Fonts};
use crate::controls::fonts::shown_fonts;
use crate::controls::look_tiles::picture;

const THUMB_HEIGHT: u32 = 90;
const KEPT: usize = 256;

pub(crate) fn scrolled(sprite: Option<&Sprite>, h: u32, fraction: f64) -> i32 {
    sprite.map_or(0, |s| {
        let top = f64::from(h) + f64::from(s.lift) - fraction * f64::from(s.travel);
        top.round() as i32 - s.y
    })
}

#[derive(Clone, PartialEq)]
struct Drawing {
    fonts: Fonts,
    title: Title,
    size: (u32, u32),
    timeline: u32,
}

struct Thumb {
    of: Drawing,
    texture: Option<TextureHandle>,
    used: u64,
}

type PendingTitle = (
    (Option<SheetKey>, ClipId),
    Drawing,
    bridge::Pending<Option<Sprite>>,
);

#[derive(Default)]
pub(crate) struct Thumbs {
    fonts: Fonts,
    kept: RefCell<Uncapped<(Option<SheetKey>, ClipId), Thumb>>,
    live: Option<bridge::Bridge>,
    pending: RefCell<Option<PendingTitle>>,
}

impl Thumbs {
    pub(crate) fn begin_frame(&mut self, ctx: &egui::Context, live: &bridge::Bridge) {
        self.live = Some(live.clone());
        let kept = self.kept.get_mut();
        let fonts = shown_fonts(ctx);
        if self.fonts != fonts {
            kept.clear();
            *self.pending.get_mut() = None;
            self.fonts = fonts;
        }
        if let Some((clip, of, pending)) = self.pending.get_mut().take() {
            match pending.take() {
                Some(sprite) => {
                    let dy = match of.title.moves() {
                        true => scrolled(sprite.as_ref(), of.size.1, 0.5),
                        false => 0,
                    };
                    let image = picture(sprite.as_ref(), of.size, dy);
                    if let Some(thumb) = kept.get_mut(&clip).filter(|t| t.of == of) {
                        let texture =
                            ctx.load_texture("title-thumb", image, TextureOptions::LINEAR);
                        thumb.texture = Some(texture);
                    }
                }
                None => *self.pending.get_mut() = Some((clip, of, pending)),
            }
        }
        let frame = ctx.cumulative_frame_nr();
        let unused = |(_, t): (&(Option<SheetKey>, ClipId), &Thumb)| t.used + 1 < frame;
        while kept.len() > KEPT && kept.iter().next().is_some_and(unused) {
            kept.pop_oldest();
        }
    }

    pub(crate) fn of(
        &self,
        ctx: &egui::Context,
        p: &Project,
        sheet: Option<&SheetKey>,
        clip: &Clip,
    ) -> Option<TextureId> {
        let title = clip.title()?;
        let shape = f64::from(p.width()) / f64::from(p.height().max(1));
        let width = (f64::from(THUMB_HEIGHT) * shape).round() as u32;
        let size = (width.max(1), THUMB_HEIGHT);
        let (timeline, used) = (p.height(), ctx.cumulative_frame_nr());
        let key = (sheet.cloned(), clip.id);
        let mut kept = self.kept.borrow_mut();
        let was = kept.get_mut(&key).map(|thumb| {
            thumb.used = used;
            let of = &thumb.of;
            let same = (of.size, of.timeline) == (size, timeline) && of.title == *title;
            (same, thumb.texture.clone())
        });
        let (same, texture) = was.unwrap_or_default();
        let shown = texture.as_ref().map(TextureHandle::id);
        if !same
            && self.pending.borrow().is_none()
            && let Some(live) = &self.live
        {
            let of = Drawing {
                fonts: self.fonts.clone(),
                title: title.clone(),
                size,
                timeline,
            };
            let pending = live.title_picture_bg(
                of.fonts.clone(),
                of.title.clone(),
                of.size,
                of.timeline,
                crate::controls::video::wake(ctx),
            );
            *self.pending.borrow_mut() = Some((key.clone(), of.clone(), pending));
            kept.insert(key, Thumb { of, texture, used });
        }
        shown
    }
}
