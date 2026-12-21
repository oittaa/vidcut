#![recursion_limit = "256"]

mod bridge;
mod controls;
mod frame;
mod pages;
mod panels;

use eframe::egui;
use vidcut_base::{Error, ErrorCode, Result};

pub type Wrap =
    Box<dyn FnOnce(Box<dyn eframe::App>, bridge::Bridge) -> Box<dyn eframe::App> + 'static>;

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn run(start: bridge::Start, wrap: Wrap) -> Result<()> {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    use eframe::wgpu;
    let window = frame::window::Window::load();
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
            frame::app::App::new(cc, start, window)
                .map(|a| {
                    let live = a.live();
                    wrap(Box::new(a), live)
                })
                .map_err(Into::into)
        }),
    );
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
