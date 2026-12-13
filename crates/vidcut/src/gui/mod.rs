mod app;
mod attributes;
mod audio_page;
mod audio_track;
mod bar;
mod batch_fades;
mod bus_assign;
mod bus_format;
mod bus_sends;
mod cache_manager;
mod camera_raw;
mod cells;
mod clip_filter;
mod clip_info;
mod clipboard;
mod color_groups;
mod color_page;
mod compound;
mod compressor;
mod dialog;
mod ducking;
mod edit_index;
mod edit_page;
mod effect_browser;
mod effect_overlay;
mod effects_page;
mod effects_search;
mod equalizer;
pub mod export;
mod export_page;
mod file_manager;
mod fillers;
mod flags;
mod folders;
pub mod frame;
mod gallery;
mod generator_browser;
mod grade_curves;
mod grade_keys;
mod grade_windows;
mod help;
mod history;
mod import;
mod input_sizing;
mod inserts;
mod inspector;
mod isolation;
mod kept;
mod key_sets;
mod keyboard;
mod keyframe_editor;
mod layouts;
mod leveler;
mod library;
mod look_tiles;
mod looks;
mod loudness;
mod luts;
mod magic_mask;
mod mixer;
mod multicam;
mod node_editor;
mod noise;
mod normalize;
mod number;
mod offline_ref;
mod onscreen;
mod palette;
mod path_settings;
mod placing;
mod plugin_window;
mod pool;
mod preferences;
mod project;
mod reach;
mod recording;
mod reframe;
mod registers;
mod relink;
mod retime;
mod retime_process;
mod reverb;
mod row;
mod scopes;
mod screens;
pub(crate) mod shortcuts;
mod shuttle;
mod speech;
mod stabilize;
mod subclip;
mod subtitles;
mod sync_bin;
mod sync_clips;
mod text_plus_text;
mod theme;
mod thumbnail_timeline;
mod tiles;
mod timeline;
mod timelines;
mod title_browser;
mod title_text;
mod titles;
mod track_dynamics;
mod track_equalizer;
mod track_leveler;
mod track_pan;
mod tracker_graph;
mod tracker_paths;
mod transcription;
mod transition_browser;
mod trim_strips;
mod trim_views;
mod upscale;
mod vca_assign;
mod vca_tracks;
mod versions;
mod video;
mod viewer;
mod voices;
mod window;
mod window_overlay;
mod window_tracker;
pub mod workspace;

use crate::bridge;
use std::path::PathBuf;

use eframe::egui;
use vidcut_project::{Error, ErrorCode, Result};

pub fn run(project: Option<PathBuf>) -> Result<()> {
    run_wrapped(project, |app, _| app)
}

pub fn run_wrapped(
    project: Option<PathBuf>,
    wrap: impl FnOnce(Box<dyn eframe::App>, bridge::Bridge) -> Box<dyn eframe::App> + 'static,
) -> Result<()> {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    use eframe::wgpu;
    let window = window::Window::load();
    let viewport = window.builder(
        egui::ViewportBuilder::default()
            .with_title("vidcut")
            .with_app_id("vidcut")
            .with_inner_size([1600.0, 980.0])
            .with_min_inner_size([960.0, 600.0]),
    );
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: WgpuConfiguration {
            surface: eframe::SurfaceConfig {
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: Some(1),
            },
            wgpu_setup: WgpuSetup::CreateNew(WgpuSetupCreateNew {
                instance_descriptor: wgpu::InstanceDescriptor {
                    backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
                    ..wgpu::InstanceDescriptor::new_without_display_handle_from_env()
                },
                device_descriptor: std::sync::Arc::new(|adapter| {
                    let most = adapter.limits();
                    wgpu::DeviceDescriptor {
                        label: Some("vidcut"),
                        required_features: vidcut_av::screen::features(adapter),
                        required_limits: wgpu::Limits {
                            max_texture_dimension_2d: most.max_texture_dimension_2d,
                            max_storage_buffer_binding_size: most.max_storage_buffer_binding_size,
                            max_buffer_size: most.max_buffer_size,
                            ..wgpu::Limits::default()
                        },
                        ..Default::default()
                    }
                }),
                ..WgpuSetupCreateNew::without_display_handle()
            }),
            ..Default::default()
        },
        viewport,
        ..Default::default()
    };
    let ran = eframe::run_native(
        "vidcut",
        options,
        Box::new(move |cc| {
            app::App::new(cc, project, window)
                .map(|a| {
                    let live = a.live();
                    wrap(Box::new(a), live)
                })
                .map_err(Into::into)
        }),
    );
    crate::threads::ending("the closing threads");
    crate::threads::join_closing();
    crate::threads::ending("the process's exit");
    if ran.is_ok() {
        crate::threads::exit_now(0);
    }
    ran.map_err(|e| {
        #[cfg(all(unix, not(target_os = "macos")))]
        let hint = " (is a Wayland or X11 display available?)";
        #[cfg(any(windows, target_os = "macos"))]
        let hint = "";
        Error::new(
            ErrorCode::Dependency,
            format!("can't start the GUI{hint}: {e}"),
        )
    })
}
