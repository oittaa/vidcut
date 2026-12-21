use std::sync::PoisonError;
use vidcut_bridge::{FontNames, Fonts, Titles};
use vidcut_project::image::Image;

use super::Answers;
use vidcut_base::lru::Lru;
use vidcut_project::letters::{Letters, Sprite};
use vidcut_project::model::{Place, SubtitleStyle, TextPlus, Title};
use vidcut_project::subtitles::Shown;
use vidcut_render::burn::{self, Arrangement, Painted};

const LETTERS_KEPT: usize = 8;

pub(super) type Laid = Lru<(u64, Arrangement), Option<Letters>, LETTERS_KEPT>;

impl Titles for Answers {
    fn font_names(&self, fonts: &Fonts) -> FontNames {
        let fonts = self.caches.render.font_set(fonts);
        FontNames {
            all: fonts.families(),
            project: fonts.project_families(),
            known: fonts.known_families(),
        }
    }

    fn usual_font(&self, fonts: &Fonts) -> Option<String> {
        self.caches.render.font_set(fonts).usual_family()
    }

    fn font_styles(&self, fonts: &Fonts, family: Option<&str>) -> Vec<String> {
        self.caches.render.font_set(fonts).styles(family)
    }

    fn title_picture(
        &self,
        fonts: &Fonts,
        t: &Title,
        (w, h): (u32, u32),
        timeline: u32,
    ) -> Option<Sprite> {
        let drawn = burn::title(&self.caches.render.font_set(fonts), t, w, h, timeline);
        drawn.into_iter().next()
    }

    fn title_letters(&self, fonts: &Fonts, t: &Title, (w, h): (u32, u32)) -> Vec<Letters> {
        burn::title_letters(&self.caches.render.font_set(fonts), t, w, h, h)
    }

    fn text_plus_letters(&self, fonts: &Fonts, t: &TextPlus, size: (u32, u32)) -> Option<Letters> {
        let fonts = self.caches.render.font_set(fonts);
        let key = (fonts.id(), Arrangement::of(t, size));
        let mut laid = self.laid.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(l) = laid.get(&key) {
            return l.clone();
        }
        let made = burn::text_plus_letters(&fonts, &key.1);
        laid.insert(key, made.clone());
        made
    }

    fn subtitle_picture(
        &self,
        fonts: &Fonts,
        shown: &Shown,
        style: &SubtitleStyle,
        (w, h): (u32, u32),
    ) -> Vec<Sprite> {
        let cue = Painted {
            shown,
            place: Place::Middle,
            style,
        };
        burn::paint(&self.caches.render.font_set(fonts), &[cue], w, h, 1080).all()
    }

    fn still_picture(&self, path: &std::path::Path, height: u32) -> Option<Image> {
        vidcut_export::export::still::exr_rgba(path, height).ok()
    }
}
