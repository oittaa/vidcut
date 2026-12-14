#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};

use crate::player::Layout;
#[cfg(windows)]
use crate::player::Picture;

use super::gpu::Can;
#[cfg(any(target_os = "linux", windows))]
use super::gpu::Gpu;
#[cfg(windows)]
use super::gpu::MAX_SHARED;
#[cfg(any(target_os = "linux", windows))]
use super::vulkan;

#[cfg(windows)]
pub(super) struct D3d11Shared {
    pub(super) texture: crate::hw::d3d11::Shared,
    pub(super) image: ash::vk::Image,
    pub(super) y: wgpu::TextureView,
    pub(super) uv: wgpu::TextureView,
    pub(super) size: (u32, u32),
    pub(super) busy: Arc<AtomicBool>,
    pub(super) holds: std::sync::Weak<Picture>,
}

#[cfg(windows)]
pub(super) type D3d11Pool = vidcut_project::lru::Uncapped<ash::vk::Image, D3d11Shared>;

#[cfg(windows)]
pub(super) type D3d11Formats = (
    wgpu::TextureFormat,
    wgpu::TextureFormat,
    wgpu::TextureFormat,
);

#[cfg(windows)]
pub(super) fn d3d11_shared_for(
    gpu: &Gpu,
    pool: &mut D3d11Pool,
    picture: &Arc<Picture>,
    formats: D3d11Formats,
) -> Result<(ash::vk::Image, bool), String> {
    let frame = picture.frame();
    let held = pool
        .iter()
        .find(|(_, s)| {
            std::ptr::eq(s.holds.as_ptr(), Arc::as_ptr(picture)) && !s.busy.load(Ordering::Acquire)
        })
        .map(|(image, _)| *image);
    if let Some(image) = held {
        return Ok((image, false));
    }
    let free = |pool: &D3d11Pool| {
        pool.iter()
            .find(|(_, s)| s.texture.fits(frame) && !s.busy.load(Ordering::Acquire))
            .map(|(image, _)| *image)
    };
    if let Some(image) = free(pool) {
        return Ok((image, false));
    }
    if pool.iter().filter(|(_, s)| s.texture.fits(frame)).count() >= MAX_SHARED {
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        return free(pool)
            .map(|image| (image, false))
            .ok_or_else(|| "no shared texture came free".into());
    }
    while pool.len() >= 2 * MAX_SHARED {
        let oldest = pool
            .iter()
            .find(|(_, s)| !s.busy.load(Ordering::Acquire))
            .map(|(image, _)| *image);
        let Some(oldest) = oldest else {
            break;
        };
        pool.remove(&oldest);
    }
    let shared = share_d3d11(gpu, frame, formats)?;
    let image = shared.image;
    pool.insert(image, shared);
    vidcut_project::debug!(
        "viewer",
        "imported a {}x{} {:?} Direct3D 11 texture ({} in all)",
        frame.width(),
        frame.height(),
        formats.0,
        pool.len()
    );
    Ok((image, true))
}

#[cfg(windows)]
fn share_d3d11(
    gpu: &Gpu,
    frame: &crate::ffmpeg::frame::Video,
    (format, one, two): D3d11Formats,
) -> Result<D3d11Shared, String> {
    use ::windows::Win32::Foundation::CloseHandle;
    use ::windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Texture2D};
    use ::windows::Win32::Graphics::Dxgi::{DXGI_SHARED_RESOURCE_READ, IDXGIResource1};
    use ::windows::core::Interface;
    use wgpu::hal::api::Vulkan;
    let shared = crate::hw::d3d11::Shared::new(frame).map_err(|e| e.to_string())?;
    let raw_texture = shared.texture();
    // SAFETY: the shared texture, alive as long as `shared`.
    let texture = unsafe { ID3D11Texture2D::from_raw_borrowed(&raw_texture) }
        .ok_or("a shared picture without a texture")?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: fills the description it is given.
    unsafe { texture.GetDesc(&mut desc) };
    let size = wgpu::Extent3d {
        width: desc.Width,
        height: desc.Height,
        depth_or_array_layers: 1,
    };
    let resource: IDXGIResource1 = texture.cast().map_err(|e| e.to_string())?;
    // SAFETY: a texture made shareable by NT handles.
    let handle = unsafe { resource.CreateSharedHandle(None, DXGI_SHARED_RESOURCE_READ.0, None) }
        .map_err(|e| format!("sharing a Direct3D 11 texture: {e}"))?;
    let label = Some("vidcut Direct3D 11 picture");
    // SAFETY: `handle` is the texture's, as described, and stays open until the import is done.
    let raw = unsafe {
        let raw = gpu
            .device
            .as_hal::<Vulkan>()
            .ok_or("not Vulkan")
            .map(|hal| {
                hal.texture_from_d3d11_shared_handle(
                    ::windows::Win32::Foundation::HANDLE(handle.0),
                    &wgpu::hal::TextureDescriptor {
                        label,
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUses::RESOURCE,
                        memory_flags: wgpu::hal::MemoryFlags::empty(),
                        view_formats: Vec::new(),
                    },
                )
            });
        let _ = CloseHandle(handle);
        raw?.map_err(|e| format!("importing a Direct3D 11 texture: {e}"))?
    };
    let (image, y, uv) = gpu.checked(|| {
        // SAFETY: `raw` is this device's, as described; acquired into `RESOURCE` before each use.
        let imported = unsafe {
            wrap_vulkan_plane(
                &gpu.device,
                raw,
                label,
                (size, format),
                (
                    wgpu::TextureUsages::TEXTURE_BINDING,
                    wgpu::TextureUses::RESOURCE,
                ),
            )
        };
        // SAFETY: wgpu's own texture; only its handle is read.
        let image = unsafe { imported.as_hal::<Vulkan>().map(|t| t.raw_handle()) };
        let plane = |format, aspect| {
            imported.create_view(&wgpu::TextureViewDescriptor {
                label,
                format: Some(format),
                aspect,
                ..Default::default()
            })
        };
        (
            image,
            plane(one, wgpu::TextureAspect::Plane0),
            plane(two, wgpu::TextureAspect::Plane1),
        )
    })?;
    let image = image.ok_or("not Vulkan")?;
    // SAFETY: this device's new image, which nothing has used yet.
    let released = unsafe {
        gpu.release(
            &[image],
            (
                ash::vk::ImageLayout::UNDEFINED,
                ash::vk::ImageLayout::GENERAL,
            ),
            ash::vk::PipelineStageFlags::TOP_OF_PIPE,
            ash::vk::AccessFlags::empty(),
        )?
    };
    let index = gpu.submit([released]);
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(index),
            timeout: None,
        })
        .map_err(|e| format!("handing a texture to Direct3D 11: {e}"))?;
    Ok(D3d11Shared {
        texture: shared,
        image,
        y,
        uv,
        size: (desc.Width, desc.Height),
        busy: Arc::default(),
        holds: std::sync::Weak::new(),
    })
}

pub(super) fn nvdec_bytes(can: &Can, layout: Layout) -> Result<u64, String> {
    match layout {
        Layout::Nv12 => Ok(1),
        Layout::P010 | Layout::P210 if can.wide => Ok(2),
        Layout::P010 | Layout::P210 => Err(format!("no 16-bit textures for {layout:?}")),
        Layout::P416 | Layout::Ayuv64 | Layout::Rgb | Layout::Rgb48 | Layout::Rgbaf32 => {
            Err(format!("{layout:?} pictures aren't NVDEC's"))
        }
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => Err("planar pictures aren't NVDEC's".into()),
    }
}

#[cfg(target_os = "linux")]
pub(super) fn vaapi_formats(
    can: &Can,
    layout: Layout,
) -> Result<(wgpu::TextureFormat, wgpu::TextureFormat), String> {
    match layout {
        Layout::Nv12 => Ok((wgpu::TextureFormat::R8Unorm, wgpu::TextureFormat::Rg8Unorm)),
        Layout::P010 if can.wide => Ok((
            wgpu::TextureFormat::R16Unorm,
            wgpu::TextureFormat::Rg16Unorm,
        )),
        Layout::P010 => Err("no 16-bit textures for P010".into()),
        Layout::P210
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Rgbaf32 => Err(format!("{layout:?} pictures aren't VA-API's")),
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => Err("planar pictures aren't VA-API's".into()),
    }
}

#[cfg(windows)]
pub(super) fn d3d11_formats(
    can: &Can,
    layout: Layout,
) -> Result<
    (
        wgpu::TextureFormat,
        wgpu::TextureFormat,
        wgpu::TextureFormat,
    ),
    String,
> {
    match layout {
        Layout::Nv12 => Ok((
            wgpu::TextureFormat::NV12,
            wgpu::TextureFormat::R8Unorm,
            wgpu::TextureFormat::Rg8Unorm,
        )),
        Layout::P010 if can.wide && can.p010 => Ok((
            wgpu::TextureFormat::P010,
            wgpu::TextureFormat::R16Unorm,
            wgpu::TextureFormat::Rg16Unorm,
        )),
        Layout::P010 => Err("no P010 or 16-bit textures for P010".into()),
        Layout::P210
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Rgbaf32 => Err(format!("{layout:?} pictures aren't Direct3D 11's")),
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => Err("planar pictures aren't Direct3D 11's".into()),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn videotoolbox_formats(
    can: &Can,
    layout: Layout,
) -> Result<&'static [(objc2_metal::MTLPixelFormat, wgpu::TextureFormat)], String> {
    use objc2_metal::MTLPixelFormat;
    use wgpu::TextureFormat as F;
    match layout {
        Layout::Nv12 => Ok(&[
            (MTLPixelFormat::R8Unorm, F::R8Unorm),
            (MTLPixelFormat::RG8Unorm, F::Rg8Unorm),
        ]),
        Layout::P010 | Layout::P210 | Layout::P416 if can.wide => Ok(&[
            (MTLPixelFormat::R16Unorm, F::R16Unorm),
            (MTLPixelFormat::RG16Unorm, F::Rg16Unorm),
        ]),
        Layout::Ayuv64 if can.wide => Ok(&[(MTLPixelFormat::RGBA16Unorm, F::Rgba16Unorm)]),
        Layout::P010 | Layout::P210 | Layout::P416 | Layout::Ayuv64 => {
            Err(format!("no 16-bit textures for {layout:?}"))
        }
        Layout::Rgb | Layout::Rgb48 | Layout::Rgbaf32 => {
            Err("RGB pictures aren't VideoToolbox's".into())
        }
        Layout::Yuv420p
        | Layout::Yuv420p10
        | Layout::Yuv422p
        | Layout::Yuv422p10
        | Layout::Yuv444p12
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32 => Err("planar pictures aren't VideoToolbox's".into()),
    }
}

pub(super) fn vulkan_layout(can: &Can, layout: Layout) -> Result<(), String> {
    match layout {
        Layout::Yuv420p10 | Layout::Yuv422p10 | Layout::Yuv444p12 if can.wide => Ok(()),
        Layout::Yuv420p10 | Layout::Yuv422p10 | Layout::Yuv444p12 => {
            Err("no 16-bit textures for 10- and 12-bit planes".into())
        }
        Layout::Nv12
        | Layout::P010
        | Layout::P210
        | Layout::P416
        | Layout::Ayuv64
        | Layout::Rgb
        | Layout::Rgb48
        | Layout::Rgbaf32
        | Layout::Gbrp16
        | Layout::Gbrpf16
        | Layout::Gbrpf32
        | Layout::Yuv420p
        | Layout::Yuv422p => Err(format!("{layout:?} pictures aren't Vulkan's")),
    }
}

#[cfg(any(target_os = "linux", windows))]
pub(super) unsafe fn wrap_vulkan_plane(
    device: &wgpu::Device,
    raw: <wgpu::hal::api::Vulkan as wgpu::hal::Api>::Texture,
    label: Option<&str>,
    (size, format): (wgpu::Extent3d, wgpu::TextureFormat),
    (usage, uses): (wgpu::TextureUsages, wgpu::TextureUses),
) -> wgpu::Texture {
    // SAFETY: caller guarantees `raw` belongs to `device` and matches the descriptor and layout.
    unsafe {
        device.create_texture_from_hal::<wgpu::hal::api::Vulkan>(
            raw,
            &wgpu::TextureDescriptor {
                label,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            },
            uses,
        )
    }
}

#[cfg(any(target_os = "linux", windows))]
pub(super) fn import_vulkan_frame(
    gpu: &Gpu,
    frame: &crate::ffmpeg::frame::Video,
) -> Result<vulkan::Import, String> {
    use wgpu::hal::api::Vulkan;
    let exported = crate::hw::vulkan::Exported::of(frame).map_err(|e| e.to_string())?;
    if !(3..=4).contains(&exported.planes.len()) {
        return Err(format!("a picture of {} planes", exported.planes.len()));
    }
    let families = exported.planes[0].families.clone();
    let concurrent = families.len() > 1;
    let label = Some("vidcut Vulkan plane");
    // SAFETY: `hal` is wgpu's live device, on the GPU and driver of FFmpeg's (checked first).
    let raws = unsafe {
        let hal = gpu.device.as_hal::<Vulkan>().ok_or("not Vulkan")?;
        if vulkan::uuids(&hal) != (exported.device_uuid, exported.driver_uuid) {
            return Err("FFmpeg's Vulkan device isn't on the display's GPU".into());
        }
        if concurrent && !families.contains(&hal.queue_family_index()) {
            return Err("FFmpeg's planes aren't shared with the display's queue".into());
        }
        let imported = exported
            .planes
            .into_iter()
            .map(|plane| vulkan::import(&hal, plane))
            .collect::<Result<Vec<_>, _>>()?;
        imported
            .into_iter()
            .map(|plane| plane.into_hal(&hal, label))
            .collect::<Vec<_>>()
    };
    let textures = gpu.checked(|| {
        raws.into_iter()
            .map(|(raw, size, format)| {
                // SAFETY: `raw` is this device's, as described; draws acquire it into `RESOURCE`.
                unsafe {
                    wrap_vulkan_plane(
                        &gpu.device,
                        raw,
                        label,
                        (size, format),
                        (
                            wgpu::TextureUsages::TEXTURE_BINDING,
                            wgpu::TextureUses::RESOURCE,
                        ),
                    )
                }
            })
            .collect::<Vec<_>>()
    })?;
    // SAFETY: wgpu's own textures; only their handles are read.
    let images: Vec<_> = unsafe {
        textures
            .iter()
            .filter_map(|t| t.as_hal::<Vulkan>().map(|t| t.raw_handle()))
            .collect()
    };
    if images.len() != textures.len() {
        return Err("not Vulkan".into());
    }
    let [y, u, v, ..] = &textures[..] else {
        return Err(format!("a picture of {} planes", textures.len()));
    };
    let view = |t: &wgpu::Texture| t.create_view(&Default::default());
    Ok(vulkan::Import {
        images,
        views: [view(y), view(u), view(v)],
        alpha: textures.get(3).map(view),
        size: (y.width(), y.height()),
        concurrent,
        _textures: textures,
    })
}

pub(super) fn write_plane(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    data: &[u8],
    stride: usize,
    size: (u32, u32),
    bytes: u32,
) {
    let row = (size.0 * bytes) as usize;
    let needed = stride * (size.1 as usize).saturating_sub(1) + row;
    if data.len() < needed {
        return;
    }
    queue.write_texture(
        texture.as_image_copy(),
        &data[..needed],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(stride as u32),
            rows_per_image: Some(size.1),
        },
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
    );
}
