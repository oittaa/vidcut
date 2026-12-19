use vidcut_plan::render::{Placed, RenderPlan, Shape};
use vidcut_plan::render_cache::{Look, Setup};
use vidcut_project::model::{MediaId, RenderCache, Upscale};
use vidcut_project::time::Rational;
use vidcut_settings::preferences::{CacheCodec, ProxyCodec, RenderCachePrefs};

#[test]
fn setup_stem_invalidates_when_project_fonts_change() {
    use vidcut_project::model::ResizeFilter;

    let mut f = crate::test_support::Fixture::new(&[]);
    let prefs = RenderCachePrefs::default();
    let look = Look::of(
        f.editor.project(),
        (1920, ProxyCodec::Auto),
        CacheCodec::Auto,
    );
    let slow = |_: MediaId| false;
    let up = |_: Shape, _: (u32, u32), _: &[Placed], _: Upscale| None;
    let lut_stamp = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let plan = RenderPlan {
        fps: Rational::new(24, 1).unwrap(),
        width: 320,
        height: 180,
        sample_rate: 48_000,
        channels: 2,
        frames: 1,
        video: Vec::new(),
        audio: Vec::new(),
        ducking: Vec::new(),
        strips: Vec::new(),
        buses: Vec::new(),
        bus: 0,
        range: (0, 1),
        lead: 0,
        name: "stem".into(),
        colors: vidcut_project::model::TimelineSpace::Sdr,
        output_colors: None,
        resize_filter: ResizeFilter::Sharper,
        output_lut: None,
        timeline_grade: None,
        fields: false,
        fonts: Vec::new(),
    };
    let setup_none = Setup {
        mode: RenderCache::Smart,
        prefs: &prefs,
        project: f.editor.project(),
        slow: &slow,
        upscaled: &up,
        lut_stamp: &lut_stamp,
        font_present: &std::path::Path::is_file,
        look: &look,
    };
    let s0 = setup_none.stem(&plan);
    let c0 = setup_none.clip_stem(&plan, (320, 180));
    let dir = tempfile::tempdir().unwrap();
    let font_path = dir.path().join("a.ttf");
    let font_key = font_path.to_string_lossy().into_owned();
    let font = vidcut_project::model::FontFile {
        family: "FontA".into(),
        families: Vec::new(),
        weight: 400,
        italic: false,
        style: "Regular".into(),
    };
    f.env = std::mem::take(&mut f.env).with_font(&font_key, font);
    f.ok(serde_json::json!({"method": "media.add", "params": {"paths": [font_key]}}));
    let setup_offline = Setup {
        mode: RenderCache::Smart,
        prefs: &prefs,
        project: f.editor.project(),
        slow: &slow,
        upscaled: &up,
        lut_stamp: &lut_stamp,
        font_present: &std::path::Path::is_file,
        look: &look,
    };
    assert_eq!(setup_offline.stem(&plan), s0);
    assert_eq!(setup_offline.clip_stem(&plan, (320, 180)), c0);
    std::fs::write(&font_path, b"font").unwrap();
    let setup_online = Setup {
        mode: RenderCache::Smart,
        prefs: &prefs,
        project: f.editor.project(),
        slow: &slow,
        upscaled: &up,
        lut_stamp: &lut_stamp,
        font_present: &std::path::Path::is_file,
        look: &look,
    };
    assert_ne!(setup_online.stem(&plan), s0);
    assert_ne!(setup_online.clip_stem(&plan, (320, 180)), c0);
}
