use vidcut_commands::{
    ClipRef, DynamicZoomSet, GuiPanel, OneOrMany, PathFollowSet, PictureChange, PictureCommand,
    Request, ZoomBoxSet,
};
use vidcut_project::lookup::picture::has_picture;
use vidcut_project::model::{
    Clip, ClipId, DynamicZoom, EffectType, PathFollow, Picture, PictureTool, Project, SheetId,
    Timed, TrackKind, ZoomBox,
};
use vidcut_project::time::TimeSpec;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Overlay {
    Tool(PictureTool),
    Speed,
    Color,
    Reframe,
    Effects,
}

impl Overlay {
    pub(crate) fn needed_by(request: &Request) -> Option<Self> {
        let keyer = matches!(
            request,
            Request::Picture(PictureCommand::EffectsAdd {
                kind: EffectType::Keyer,
                ..
            })
        );
        keyer.then_some(Self::Effects)
    }

    pub(crate) fn panel(self) -> Option<GuiPanel> {
        match self {
            Self::Tool(PictureTool::Transform) => Some(GuiPanel::Transform),
            Self::Tool(PictureTool::Crop) => Some(GuiPanel::Crop),
            Self::Tool(PictureTool::DynamicZoom) => Some(GuiPanel::DynamicZoom),
            Self::Tool(
                PictureTool::Composite
                | PictureTool::Composition
                | PictureTool::Stabilization
                | PictureTool::LensCorrection,
            ) => None,
            Self::Speed => Some(GuiPanel::SpeedTool),
            Self::Color => Some(GuiPanel::ColorTool),
            Self::Reframe => Some(GuiPanel::SmartReframe),
            Self::Effects => Some(GuiPanel::EffectsOverlay),
        }
    }
}

pub(crate) fn target<'a>(
    p: &'a Project,
    sheet_id: &SheetId,
    mut selected: impl Iterator<Item = ClipId>,
    at: i64,
) -> Option<Timed<&'a Clip>> {
    let shows = |ti: usize, c: Timed<&Clip>| {
        let t = p.tracks(sheet_id).at(ti);
        t.kind == TrackKind::Video
            && t.video_enabled
            && c.enabled
            && c.start <= at
            && at < c.end()
            && has_picture(&c)
    };
    selected.find_map(|id| {
        let (ti, ci) = p.find_clip(sheet_id, id)?;
        let c = p.tracks(sheet_id).at(ti).clips.at(ci);
        shows(ti, c).then_some(c)
    })
}

pub(crate) fn zoom_set(z: &DynamicZoom) -> DynamicZoomSet {
    let zoom_box = |b: ZoomBox| ZoomBoxSet {
        center: Some(b.center),
        size: Some(b.size),
    };
    DynamicZoomSet {
        start: Some(zoom_box(z.start)),
        end: Some(zoom_box(z.end)),
        ease: Some(z.ease),
    }
}

pub(crate) fn follow_set(f: &PathFollow) -> PathFollowSet {
    PathFollowSet {
        on: Some(f.on),
        clip: Some(ClipRef::Id(f.clip)),
        node: Some(f.node.clone()),
        pattern: Some(f.pattern),
        position: Some(f.position),
        scale: Some(f.scale),
        rotation: Some(f.rotation),
        relative: Some(f.relative),
        offset: Some(f.offset),
        reference: Some(f.reference.map(TimeSpec::Frames)),
    }
}

pub(crate) fn picture_change(from: &Picture, to: &Picture) -> Option<PictureChange> {
    let (a, b) = (from, to);
    let mut c = PictureChange::default();
    if a.dynamic_zoom != b.dynamic_zoom {
        c.dynamic_zoom = Some(b.dynamic_zoom.as_ref().map(zoom_set));
    }
    if a.place() != b.place() {
        c.position = Some(b.place().to_vec());
    }
    if a.scale() != b.scale() {
        c.zoom = Some(OneOrMany::Many(b.scale().to_vec()));
    }
    if a.turn() != b.turn() {
        c.rotation = Some(b.turn());
    }
    if a.pivot() != b.pivot() {
        c.anchor = Some(b.pivot().to_vec());
    }
    if a.pitch() != b.pitch() {
        c.pitch = Some(b.pitch());
    }
    if a.yaw() != b.yaw() {
        c.yaw = Some(b.yaw());
    }
    if a.zoom_link != b.zoom_link {
        c.zoom_link = Some(b.zoom_link != Some(false));
    }
    if a.flip_horizontal != b.flip_horizontal {
        c.flip_horizontal = Some(b.flip_horizontal);
    }
    if a.flip_vertical != b.flip_vertical {
        c.flip_vertical = Some(b.flip_vertical);
    }
    if a.transform_off != b.transform_off {
        c.transform_off = Some(b.transform_off);
    }
    if a.crop_off != b.crop_off {
        c.crop_off = Some(b.crop_off);
    }
    if a.lens_correction_off != b.lens_correction_off {
        c.lens_correction_off = Some(b.lens_correction_off);
    }
    if a.mode() != b.mode() {
        c.composite_mode = Some(b.mode());
    }
    if a.scaling != b.scaling {
        c.scaling = Some(b.scaling);
    }
    if a.resize_filter != b.resize_filter {
        c.resize_filter = Some(b.resize_filter);
    }
    if a.follow != b.follow {
        c.follow = Some(b.follow.as_ref().map(|f| Box::new(follow_set(f))));
    }
    if a.crop.left != b.crop.left {
        c.crop_left = Some(b.crop.left);
    }
    if a.crop.right != b.crop.right {
        c.crop_right = Some(b.crop.right);
    }
    if a.crop.top != b.crop.top {
        c.crop_top = Some(b.crop.top);
    }
    if a.crop.bottom != b.crop.bottom {
        c.crop_bottom = Some(b.crop.bottom);
    }
    if a.softness() != b.softness() {
        c.crop_softness = Some(b.softness());
    }
    if a.distortion() != b.distortion() {
        c.distortion = Some(b.distortion());
    }
    if a.opaque() != b.opaque() {
        c.opacity = Some(b.opaque());
    }
    (c != PictureChange::default()).then_some(c)
}
