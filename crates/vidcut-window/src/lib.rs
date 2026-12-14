#![recursion_limit = "256"]

mod app;
mod bridge;
mod color;
mod desk;
mod dialog;
mod dialogs;
mod export;
mod file_manager;
mod folders;
mod inspector;
mod kept;
mod keyboard;
mod keyframe_editor;
mod library;
mod number;
mod pages;
mod pool;
mod reach;
mod row;
mod shortcuts;
mod sound;
mod text;
mod theme;
mod tiles;
mod timeline;
mod video;
mod viewer;
mod window;
mod workspace;

use eframe::egui;
use vidcut_project::{Error, ErrorCode, Result};

pub type Wrap =
    Box<dyn FnOnce(Box<dyn eframe::App>, bridge::Bridge) -> Box<dyn eframe::App> + 'static>;

pub fn run(start: bridge::Start, wrap: Wrap) -> Result<()> {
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
                        required_features: bridge::ask().features(adapter),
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
            app::App::new(cc, start, window)
                .map(|a| {
                    let live = a.live();
                    wrap(Box::new(a), live)
                })
                .map_err(Into::into)
        }),
    );
    vidcut_project::threads::ending("the closing threads");
    vidcut_project::threads::join_closing();
    vidcut_project::threads::ending("the process's exit");
    if ran.is_ok() {
        vidcut_project::threads::exit_now(0);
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
