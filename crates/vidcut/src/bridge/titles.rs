use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use vidcut_project::image::Image;

use vidcut_av::burn::{self, Arrangement, FontSet, Painted};
use vidcut_project::letters::{Letters, Sprite};
use vidcut_project::lru::Lru;
use vidcut_project::model::{Place, ProjectFont, SubtitleStyle, TextPlus, Title};
use vidcut_project::subtitles::Shown;

pub type Fonts = Arc<[ProjectFont]>;

const LETTERS_KEPT: usize = 8;

type Laid = Lru<(u64, Arrangement), Option<Letters>, LETTERS_KEPT>;

#[derive(Debug)]
pub struct FontNames {
    pub all: Vec<String>,
    pub project: Vec<String>,
    pub known: HashSet<String>,
}

pub fn font_names(fonts: &Fonts) -> FontNames {
    let fonts = FontSet::of(fonts);
    FontNames {
        all: fonts.families(),
        project: fonts.project_families(),
        known: fonts.known_families(),
    }
}

pub fn usual_font(fonts: &Fonts) -> Option<String> {
    FontSet::of(fonts).usual_family()
}

pub fn font_styles(fonts: &Fonts, family: Option<&str>) -> Vec<String> {
    FontSet::of(fonts).styles(family)
}

pub fn title_picture(
    fonts: &Fonts,
    t: &Title,
    (w, h): (u32, u32),
    timeline: u32,
) -> Option<Sprite> {
    let drawn = burn::title(&FontSet::of(fonts), t, w, h, timeline);
    drawn.into_iter().next()
}

pub fn title_letters(fonts: &Fonts, t: &Title, (w, h): (u32, u32)) -> Vec<Letters> {
    burn::title_letters(&FontSet::of(fonts), t, w, h, h)
}

pub fn text_plus_letters(fonts: &Fonts, t: &TextPlus, size: (u32, u32)) -> Option<Letters> {
    static LAID: Mutex<Laid> = Mutex::new(Lru::new());
    let fonts = FontSet::of(fonts);
    let key = (fonts.id(), Arrangement::of(t, size));
    let mut laid = LAID.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(l) = laid.get(&key) {
        return l.clone();
    }
    let made = burn::text_plus_letters(&fonts, &key.1);
    laid.insert(key, made.clone());
    made
}

pub fn subtitle_picture(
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
    burn::paint(&FontSet::of(fonts), &[cue], w, h, 1080).all()
}

pub fn still_picture(path: &std::path::Path, height: u32) -> Option<Image> {
    vidcut_av::export::still::exr_rgba(path, height).ok()
}
