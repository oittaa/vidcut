use super::Answers;
use vidcut_bridge::{Place, Places};
use vidcut_plan::place::{Mixes, Placing};
use vidcut_plan::render::{self, Placed, VideoPiece};
use vidcut_project::keyframes::PictureValue;
use vidcut_project::model::{
    Clip, ClipScaling, DynamicZoom, Grade, GradeWindow, Picture, Project, Timed, ZoomBox,
};
use vidcut_project::model::{MediaId, SheetId};
use vidcut_project::motion::FollowedPath;
use vidcut_project::nesting::Run;
use vidcut_project::place::{
    Extent, Level, OnFrame, anchored, fitted, flipped, frame_back, map_of, mapped_rect,
    upright_pixels, window_back,
};

struct Spot<'a> {
    c: Timed<&'a Clip>,
    at: i64,
    size: (f64, f64),
    fit: [f64; 4],
    pixels: (f64, f64),
    extent: Extent,
    follow: Option<FollowedPath>,
}

impl<'a> Spot<'a> {
    fn new(p: &Project, sheet_id: &SheetId, c: Timed<&'a Clip>, shown: &Picture, at: i64) -> Self {
        let size = (f64::from(p.width()), f64::from(p.height()));
        let fit = mapped_content(p, &c, shown.scaling, size);
        let pixels = pixels_of(p, c.media(), size);
        Self {
            c,
            at,
            size,
            fit,
            pixels,
            extent: Extent {
                rect: fit,
                grid: pixels,
            },
            follow: render::follow_for(p, sheet_id, c, shown.follow.as_ref(), at),
        }
    }

    fn mixed(
        p: &Project,
        sheet_id: &SheetId,
        c: Timed<&'a Clip>,
        shown: &Picture,
        at: i64,
    ) -> Self {
        let mut spot = Self::new(p, sheet_id, c, shown, at);
        if let Some(extent) = mixed_extent(p, sheet_id, &c, at, spot.size) {
            spot.extent = extent;
        }
        spot
    }

    fn placed(&self, x: Picture) -> Placed {
        let run = Run {
            at: self.at - self.c.start,
            of: self.c.duration,
            held: false,
        };
        let mut one = Placed::at(self.c, x, run, self.at);
        one.follow = self.follow.clone();
        one
    }

    fn placing(&self, one: &Placed) -> Placing {
        let one = std::slice::from_ref(one);
        Placing::over(one, self.size, (self.fit, self.pixels), self.extent)
    }

    fn level(&self, x: Picture) -> Level {
        self.placing(&self.placed(x)).level
    }
}

fn content(p: &Project, media: Option<MediaId>, (w, h): (f64, f64)) -> [f64; 4] {
    (media.and_then(|id| p.media(id)))
        .and_then(|m| m.info.video.as_ref())
        .filter(|v| v.width > 0 && v.height > 0)
        .map_or([0.0, 0.0, w, h], |v| {
            let sar = (v.sar[0], v.sar[1]);
            fitted(
                (v.width, v.height),
                sar,
                v.rotation,
                (p.width(), p.height()),
            )
        })
}

fn mapped_content(p: &Project, c: &Clip, scaling: ClipScaling, frame: (f64, f64)) -> [f64; 4] {
    let to = scaling.or(p.scaling());
    let map = p
        .clip_media(c)
        .and_then(|m| m.info.video.as_ref())
        .and_then(|v| map_of(v, to, (p.width(), p.height())));
    mapped_rect(content(p, c.media(), frame), map, frame)
}

fn pixels_of(p: &Project, media: Option<MediaId>, frame: (f64, f64)) -> (f64, f64) {
    (media.and_then(|id| p.media(id)))
        .and_then(|m| m.info.video.as_ref())
        .filter(|v| v.width > 0 && v.height > 0)
        .map_or(frame, |v| upright_pixels((v.width, v.height), v.rotation))
}

fn mixed_extent(
    p: &Project,
    sheet_id: &SheetId,
    c: &Clip,
    at: i64,
    frame: (f64, f64),
) -> Option<Extent> {
    p.clip_played(c)?;
    let own = |media: Option<MediaId>| Extent {
        rect: content(p, media, frame),
        grid: pixels_of(p, media, frame),
    };
    let video = render::video_span(p, sheet_id, at, at + 1).ok()?;
    let piece = video.first()?;
    let chains: Vec<(&[Placed], Extent)> = piece
        .layers()
        .into_iter()
        .map(|(l, _)| match l {
            VideoPiece::Source { media, .. } => (l.placed(), own(*media)),
            _ => (l.placed(), own(None)),
        })
        .collect();
    let mixes = Mixes::of(&chains, frame);
    let outer = mixes.outer.into_iter().find(|o| {
        let (from, to) = o.layers;
        from < to
            && chains
                .get(from)
                .and_then(|(chain, _)| chain.last())
                .is_some_and(|l| l.clip == Some(c.id))
    });
    outer.map(|o| o.mix.extent)
}

impl Places for Answers {
    fn effect_frame(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        c: Timed<&Clip>,
        shown: Picture,
        at: i64,
    ) -> OnFrame {
        let spot = Spot::mixed(p, sheet_id, c, &shown, at);
        let placed = spot.placed(Picture {
            effects: Vec::new(),
            composition: None,
            grade: None,
            pre_clip_grade: None,
            ..shown
        });
        spot.placing(&placed.for_effects()).on
    }

    fn place(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        c: Timed<&Clip>,
        shown: &Picture,
        at: i64,
    ) -> Place {
        let spot = Spot::mixed(p, sheet_id, c, shown, at);
        let placed = spot.placed(shown.clone());
        let mut unzoomed = Picture {
            zoom: None,
            ..shown.clone()
        };
        unzoomed.clear_channel(PictureValue::Zoom);
        let z = shown.dynamic_zoom.unwrap_or_default();
        let zoomed = |dynamic_zoom: Option<DynamicZoom>| {
            spot.level(Picture {
                dynamic_zoom,
                ..shown.clone()
            })
        };
        let fixed = |b: ZoomBox| {
            zoomed(Some(DynamicZoom {
                start: b,
                end: b,
                ..z
            }))
        };
        Place {
            level: spot.placing(&placed).level,
            unzoomed: spot.level(unzoomed),
            plain: zoomed(None),
            ends: [fixed(z.start), fixed(z.end)],
            middle: placed
                .zoomed()
                .map_or(Picture::MIDDLE, |b| flipped(shown, b.center)),
            anchor: anchored(&shown.sampled(c.content_at(at) as f64), spot.fit),
            within: spot.extent.within(spot.fit),
            size: spot.size,
            fit: spot.fit,
        }
    }

    fn grade_windows(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clip: Option<Timed<&Clip>>,
        at: i64,
    ) -> [f64; 8] {
        let size = (f64::from(p.width()), f64::from(p.height()));
        let Some(c) = clip else {
            return frame_back(size);
        };
        let shown = c.picture.as_deref().cloned().unwrap_or_default();
        let spot = Spot::new(p, sheet_id, c, &shown, at);
        let placed = spot.placed(shown);
        window_back(
            &spot.placing(&placed.for_effects()).level.back,
            spot.fit,
            size,
        )
    }

    fn window_follow(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clip: Option<Timed<&Clip>>,
        w: &GradeWindow,
        at: i64,
    ) -> Option<[f64; 9]> {
        render::window_follow_matrix(p, sheet_id, clip, w, at)
    }

    fn settle_picture(
        &self,
        p: &Project,
        sheet_id: &SheetId,
        clip: Timed<&Clip>,
        pic: &mut Picture,
        at: i64,
    ) {
        let mut c = clip.cloned();
        c.picture = Some(pic.clone().into());
        let follow = render::follow_for(p, sheet_id, c.view(), pic.follow.as_ref(), at);
        let (key, target) = (c.content_at(at), Some((c.view(), follow.as_ref())));
        for g in [pic.grade.as_mut(), pic.pre_clip_grade.as_mut()] {
            let Some(g) = g else { continue };
            render::resolve_grade_follows(p, sheet_id, g, (at, at + 1), key, target);
        }
    }

    fn settle_grade(&self, p: &Project, sheet_id: &SheetId, g: &mut Grade, at: i64) {
        render::resolve_grade_follows(p, sheet_id, g, (at, at + 1), at, None);
    }
}
