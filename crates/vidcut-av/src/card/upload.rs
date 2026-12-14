#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

#[cfg(any(target_os = "linux", windows))]
use super::acquire;
#[cfg(target_os = "macos")]
use super::import::videotoolbox_formats;
#[cfg(windows)]
use super::import::{d3d11_formats, d3d11_shared_for};
#[cfg(any(target_os = "linux", windows))]
use super::import::{import_vulkan_frame, vulkan_layout};
use super::import::{nvdec_bytes, write_plane};
#[cfg(target_os = "linux")]
use super::import::{vaapi_formats, wrap_vulkan_plane};
use super::layout::chroma_size;
#[cfg(any(target_os = "linux", windows))]
use super::vulkan;
use super::{Card, Layout, MAX_SHARED, Pixels, held, shared, sixteen};
use crate::cuda::PlaneCopy;
use crate::hw::Kind;

type Written = (Arc<Pixels>, Option<Arc<Pixels>>);

type PlanesKey = (Layout, u32, u32, bool, bool, Option<(u32, u32, bool)>);

pub(crate) struct Planes {
    key: PlanesKey,
    pub(crate) y: wgpu::Texture,
    pub(crate) u: wgpu::Texture,
    v: wgpu::Texture,
    a: wgpu::Texture,
    pub(crate) y_view: wgpu::TextureView,
    pub(crate) u_view: wgpu::TextureView,
    pub(crate) v_view: wgpu::TextureView,
    pub(crate) a_view: wgpu::TextureView,
}

impl Planes {
    fn new(
        key: PlanesKey,
        y: wgpu::Texture,
        u: wgpu::Texture,
        v: wgpu::Texture,
        a: wgpu::Texture,
    ) -> Self {
        let y_view = y.create_view(&Default::default());
        let u_view = u.create_view(&Default::default());
        let v_view = v.create_view(&Default::default());
        let a_view = a.create_view(&Default::default());
        Self {
            key,
            y,
            u,
            v,
            a,
            y_view,
            u_view,
            v_view,
            a_view,
        }
    }
}

#[derive(Default)]
pub(crate) struct Upload {
    pub(crate) remade: bool,
    pub(crate) planes: Option<Planes>,
    pub(crate) shared: Vec<shared::Shared>,
    pub(crate) filled: Option<usize>,
    pub(crate) unshared: bool,
    pub(crate) unimported: Vec<Layout>,
    pub(crate) source: Option<Arc<vidcut_project::export::notes::Decoding>>,
    pub(crate) imported: Vec<Arc<Pixels>>,
    pub(crate) views: Option<(wgpu::TextureView, wgpu::TextureView, (u32, u32))>,
    pub(crate) v_view: Option<wgpu::TextureView>,
    pub(crate) a_view: Option<wgpu::TextureView>,
    pub(crate) acquired: Option<wgpu::CommandBuffer>,
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) kept: vulkan::Imports,
    #[cfg(any(target_os = "linux", windows))]
    pub(crate) computes: bool,
    pub(crate) released: Option<wgpu::CommandBuffer>,
    #[cfg(windows)]
    pub(crate) d3d11_used: Option<Arc<AtomicBool>>,
    pub(crate) imports: u64,
    pub(crate) last_shared: bool,
    pub(crate) held_shared: bool,
    pub(crate) held_lent: bool,
    pub(crate) written: Option<Written>,
    pub(crate) rgb: Option<wgpu::Buffer>,
    pub(crate) rgb_matte: Option<wgpu::Buffer>,
}

impl Upload {
    pub(crate) fn submitted(&mut self, queue: &wgpu::Queue) {
        if let Some(i) = self.filled.take() {
            self.shared[i].used(queue);
        }
        #[cfg(windows)]
        if let Some(busy) = self.d3d11_used.take() {
            queue.on_submitted_work_done(move || busy.store(false, Ordering::Release));
        }
        if !self.imported.is_empty() {
            let held = std::mem::take(&mut self.imported);
            queue.on_submitted_work_done(move || drop(held));
        }
    }

    pub(crate) fn bring(
        &mut self,
        gpu: &Card,
        (picture, matte): (&Arc<Pixels>, Option<&Arc<Pixels>>),
        encoder: &mut wgpu::CommandEncoder,
    ) {
        if self.source.as_ref().map(Arc::as_ptr) != picture.decoding().map(Arc::as_ptr) {
            self.source = picture.decoding().cloned();
            self.unshared = false;
            self.unimported.clear();
        }
        self.held_lent = false;
        self.remade = self.make_planes(gpu, picture, matte);
        self.write_matte(gpu, matte, encoder);
        if self.held_lent {
            self.imported.extend(matte.cloned());
        }
        let now = || Some((Arc::clone(picture), matte.cloned()));
        let written = self.written.take();
        if picture.gpu().is_some()
            && written
                .as_ref()
                .is_some_and(|(w, _)| Arc::ptr_eq(w, picture))
        {
            self.written = written;
            return;
        }
        self.last_shared = false;
        if picture.gpu().is_some() {
            self.held_shared = false;
        }
        match picture.gpu() {
            None => {
                if !written.is_some_and(|(w, _)| w.same_data(picture)) {
                    self.write_planes(gpu, picture, encoder);
                }
                if self.held_lent {
                    self.imported.push(Arc::clone(picture));
                }
                self.written = now();
                return;
            }
            Some(Kind::Nvdec) => {}
            Some(kind) => {
                let layout = picture.layout();
                if !self.unimported.contains(&layout) {
                    let imported = match kind {
                        #[cfg(target_os = "linux")]
                        Kind::Vaapi => self.import_on_gpu(gpu, picture, encoder),
                        #[cfg(windows)]
                        Kind::D3d11va => self.import_d3d11(gpu, picture),
                        #[cfg(target_os = "macos")]
                        Kind::VideoToolbox => self.import_videotoolbox(gpu, picture),
                        #[cfg(any(target_os = "linux", windows))]
                        Kind::Vulkan => self.import_vulkan(gpu, picture),
                        _ => Err(format!("{} pictures aren't this system's", kind.label())),
                    };
                    match imported {
                        Ok(()) => {
                            self.last_shared = true;
                            return;
                        }
                        Err(e) => {
                            eprintln!(
                                "vidcut: {layout:?} pictures come down from the GPU to be shown: {e}"
                            );
                            self.unimported.push(layout);
                        }
                    }
                }
                if self.copy_down(gpu, picture, encoder) {
                    self.written = now();
                }
                return;
            }
        }
        if !self.unshared {
            match self.copy_on_gpu(gpu, picture, encoder) {
                Ok(true) => {
                    self.last_shared = true;
                    self.written = now();
                    return;
                }
                Ok(false) => {}
                Err(e) => {
                    eprintln!("vidcut: pictures come down from the GPU to be shown: {e}");
                    self.unshared = true;
                    self.shared.clear();
                }
            }
        }
        if self.copy_down(gpu, picture, encoder) {
            self.written = now();
        }
    }

    fn copy_down(
        &mut self,
        gpu: &Card,
        picture: &Pixels,
        encoder: &mut wgpu::CommandEncoder,
    ) -> bool {
        match picture.in_memory() {
            Ok(down) => {
                self.write_planes(gpu, &down, encoder);
                true
            }
            Err(e) => {
                eprintln!("vidcut: a picture didn't come down from the GPU: {e}");
                false
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn import_on_gpu(
        &mut self,
        gpu: &Card,
        picture: &Arc<Pixels>,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(), String> {
        use wgpu::hal::api::Vulkan;
        if !gpu.can.dma_buf {
            return Err("the display's device imports no DMA-BUFs".into());
        }
        let (one, two) = vaapi_formats(&gpu.can, picture.layout())?;
        let drm = crate::hw::vaapi::DrmFrame::export(picture.frame()).map_err(|e| e.to_string())?;
        let planes = drm.planes();
        let [y, uv, ..] = planes[..] else {
            return Err(format!("a surface exported in {} planes", planes.len()));
        };
        let (w, h) = (picture.width(), picture.height());
        let ours = self.planes.as_ref().expect("made by upload");
        let label = Some("vidcut VA-API plane");
        let mut held = HeldPlanes {
            gpu,
            raws: Vec::new(),
        };
        let mut specs = Vec::new();
        for (plane, (width, height), format, texture) in [
            (y, (w, h), one, &ours.y),
            (uv, (w.div_ceil(2), h.div_ceil(2)), two, &ours.u),
        ] {
            let size = wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            let fd = plane
                .fd
                .try_clone_to_owned()
                .map_err(|e| format!("a surface's file: {e}"))?;
            // SAFETY: `fd` is the plane's DMA-BUF, at its modifier, pitch and offset, as described.
            let raw = unsafe {
                let hal = gpu.device.as_hal::<Vulkan>().ok_or("not Vulkan")?;
                hal.texture_from_dmabuf_fd(
                    fd,
                    &wgpu::hal::TextureDescriptor {
                        label,
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUses::COPY_SRC,
                        memory_flags: wgpu::hal::MemoryFlags::empty(),
                        view_formats: Vec::new(),
                    },
                    plane.modifier,
                    plane.pitch,
                    plane.offset,
                )
                .map_err(|e| format!("importing a VA-API surface: {e}"))?
            };
            held.raws.push(raw);
            specs.push((size, format, texture));
        }
        let textures = gpu.checked(|| {
            held.raws
                .drain(..)
                .zip(specs)
                .map(|(raw, (size, format, texture))| {
                    // SAFETY: `raw` is this device's, as described; acquired below into `COPY_SRC`.
                    let imported = unsafe {
                        wrap_vulkan_plane(
                            &gpu.device,
                            raw,
                            label,
                            (size, format),
                            (wgpu::TextureUsages::COPY_SRC, wgpu::TextureUses::COPY_SRC),
                        )
                    };
                    (imported, size, texture)
                })
                .collect::<Vec<_>>()
        })?;
        // SAFETY: this device's images on memory VA-API wrote, which wgpu hasn't used yet.
        unsafe {
            let images: Vec<_> = textures
                .iter()
                .filter_map(|(imported, ..)| imported.as_hal::<Vulkan>().map(|t| t.raw_handle()))
                .collect();
            if images.len() != textures.len() {
                return Err("not Vulkan".into());
            }
            self.acquired = Some(gpu.acquire(
                &images,
                ash::vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                ash::vk::PipelineStageFlags::TRANSFER,
                ash::vk::AccessFlags::TRANSFER_READ,
                acquire::Source::Api,
            )?);
        }
        for (imported, size, texture) in textures {
            encoder.copy_texture_to_texture(
                imported.as_image_copy(),
                texture.as_image_copy(),
                size,
            );
        }
        self.imported.push(picture.clone());
        self.imports += 1;
        Ok(())
    }

    #[cfg(any(target_os = "linux", windows))]
    fn reading_stage(&self) -> ash::vk::PipelineStageFlags {
        if self.computes {
            ash::vk::PipelineStageFlags::COMPUTE_SHADER
        } else {
            ash::vk::PipelineStageFlags::FRAGMENT_SHADER
        }
    }

    #[cfg(windows)]
    fn import_d3d11(&mut self, gpu: &Card, picture: &Arc<Pixels>) -> Result<(), String> {
        use ash::vk::{AccessFlags, ImageLayout};
        if !gpu.can.d3d11 {
            return Err("the display's device imports no Direct3D 11 textures".into());
        }
        let formats = d3d11_formats(&gpu.can, picture.layout())?;
        let frame = picture.frame();
        let mut pool = gpu.d3d11_shared.lock().unwrap_or_else(|e| e.into_inner());
        let (image, new) = d3d11_shared_for(gpu, &mut pool, picture, formats)?;
        if new {
            self.imports += 1;
        }
        let shared = pool.get_mut(&image).ok_or("no shared texture")?;
        if !std::ptr::eq(shared.holds.as_ptr(), Arc::as_ptr(picture)) {
            shared.texture.fill(frame).map_err(|e| e.to_string())?;
            shared.holds = Arc::downgrade(picture);
        }
        let stage = self.reading_stage();
        // SAFETY: this device's image, released to Direct3D 11 in `GENERAL`, which wrote it last.
        let (acquired, released) = unsafe {
            (
                gpu.acquire(
                    &[shared.image],
                    ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    stage,
                    AccessFlags::SHADER_READ,
                    acquire::Source::Api,
                )?,
                gpu.release(
                    &[shared.image],
                    (ImageLayout::SHADER_READ_ONLY_OPTIMAL, ImageLayout::GENERAL),
                    stage,
                    AccessFlags::SHADER_READ,
                )?,
            )
        };
        shared.busy.store(true, Ordering::Release);
        self.acquired = Some(acquired);
        self.released = Some(released);
        self.views = Some((shared.y.clone(), shared.uv.clone(), shared.size));
        self.d3d11_used = Some(shared.busy.clone());
        Ok(())
    }

    #[cfg(any(target_os = "linux", windows))]
    fn import_vulkan(&mut self, gpu: &Card, picture: &Arc<Pixels>) -> Result<(), String> {
        if !gpu.can.shares {
            return Err("the display's device imports no Vulkan memory".into());
        }
        vulkan_layout(&gpu.can, picture.layout())?;
        let frame = picture.frame();
        let identity = crate::hw::vulkan::Identity::of(frame).map_err(|e| e.to_string())?;
        let stage = self.reading_stage();
        let (import, new) = self
            .kept
            .get_or_import(identity, || import_vulkan_frame(gpu, frame))?;
        if picture.alpha_plane() && import.alpha.is_none() {
            return Err("a picture with alpha came without its alpha plane".into());
        }
        let left_in = crate::hw::vulkan::layout(frame).map_err(|e| e.to_string())?;
        // SAFETY: this device's images on FFmpeg's memory; wgpu left any it used shader-readable.
        let acquired = unsafe {
            gpu.acquire(
                &import.images,
                ash::vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                stage,
                ash::vk::AccessFlags::SHADER_READ,
                acquire::Source::Vulkan {
                    concurrent: import.concurrent,
                    layout: left_in,
                },
            )?
        };
        crate::hw::vulkan::acquired_outside(frame, ash::vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .map_err(|e| e.to_string())?;
        let [y, u, v] = &import.views;
        self.views = Some((y.clone(), u.clone(), import.size));
        self.v_view = Some(v.clone());
        self.a_view = import.alpha.clone();
        self.acquired = Some(acquired);
        self.imported.push(picture.clone());
        if new {
            self.imports += 1;
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn import_videotoolbox(&mut self, gpu: &Card, picture: &Arc<Pixels>) -> Result<(), String> {
        use objc2_io_surface::IOSurfaceRef;
        use objc2_metal::MTLTextureUsage;
        #[link(name = "CoreVideo", kind = "framework")]
        unsafe extern "C" {
            fn CVPixelBufferGetIOSurface(buffer: *mut std::ffi::c_void) -> *const IOSurfaceRef;
        }
        if !gpu.can.metal {
            return Err("the display's device isn't Metal".into());
        }
        let formats = videotoolbox_formats(&gpu.can, picture.layout())?;
        // SAFETY: a VideoToolbox frame's `data[3]` is its pixel buffer, alive as long as the frame.
        let surface = unsafe {
            let buffer = (*picture.frame().as_ptr()).data[3].cast();
            CVPixelBufferGetIOSurface(buffer).as_ref()
        }
        .ok_or("a pixel buffer without an IOSurface")?;
        if surface.plane_count().max(1) != formats.len() {
            return Err(format!("an IOSurface of {} planes", surface.plane_count()));
        }
        let plane = |index: usize| -> Result<(wgpu::TextureView, (u32, u32)), String> {
            let (mtl, format) = formats[index];
            let texture = crate::metal::imported(
                &gpu.device,
                surface,
                (index, mtl, format),
                (
                    MTLTextureUsage::ShaderRead,
                    wgpu::TextureUsages::TEXTURE_BINDING,
                    wgpu::TextureUses::RESOURCE,
                ),
                "vidcut VideoToolbox picture",
            )
            .map_err(|e| e.to_string())?;
            let size = (texture.width(), texture.height());
            Ok((texture.create_view(&Default::default()), size))
        };
        let mut planes = gpu
            .checked(|| (0..formats.len()).map(plane).collect::<Result<Vec<_>, _>>())??
            .into_iter();
        let (y, size) = planes.next().ok_or("an IOSurface of no planes")?;
        let uv = planes.next().map_or_else(|| y.clone(), |(uv, _)| uv);
        self.views = Some((y, uv, size));
        self.imported.push(picture.clone());
        self.imports += 1;
        Ok(())
    }

    fn copy_on_gpu(
        &mut self,
        gpu: &Card,
        picture: &Pixels,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<bool, String> {
        let cuda = gpu.cuda()?;
        let layout = picture.layout();
        let bytes = nvdec_bytes(&gpu.can, layout)?;
        let (w, h) = (u64::from(picture.width()), u64::from(picture.height()));
        let (cw, ch) = chroma_size(layout, picture.width(), picture.height());
        let (cw, ch) = (u64::from(cw), u64::from(ch));
        let align = |n: u64| n.div_ceil(256) * 256;
        let y = PlaneCopy {
            offset: 0,
            pitch: align(w * bytes),
            row_bytes: w * bytes,
            rows: h,
        };
        let uv = PlaneCopy {
            offset: align(y.pitch * h),
            pitch: align(cw * 2 * bytes),
            row_bytes: cw * 2 * bytes,
            rows: ch,
        };
        let need = uv.offset + uv.pitch * ch;
        self.shared
            .retain(|s| shared_kept(s.size(), need, s.free()));
        let free = |shared: &[shared::Shared]| {
            shared
                .iter()
                .position(|s| shared_usable(s.size(), need, s.free()))
        };
        let i = match free(&self.shared) {
            Some(i) => i,
            None if self.shared.len() < MAX_SHARED => {
                let made = shared::Shared::new(&gpu.device, cuda, need)?;
                self.shared.push(made);
                self.shared.len() - 1
            }
            None => {
                let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
                match free(&self.shared) {
                    Some(i) => i,
                    None => return Ok(false),
                }
            }
        };
        let shared = &mut self.shared[i];
        shared.fill(picture.frame(), &[y, uv])?;
        self.filled = Some(i);
        let planes = self.planes.as_ref().expect("made by upload");
        for (texture, p, width) in [(&planes.y, y, w), (&planes.u, uv, cw)] {
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: shared.buffer(),
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: p.offset,
                        bytes_per_row: Some(p.pitch as u32),
                        rows_per_image: Some(p.rows as u32),
                    },
                },
                texture.as_image_copy(),
                wgpu::Extent3d {
                    width: width as u32,
                    height: p.rows as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        Ok(true)
    }

    fn make_planes(&mut self, gpu: &Card, picture: &Pixels, matte: Option<&Arc<Pixels>>) -> bool {
        let (w, h) = (picture.width(), picture.height());
        let layout = picture.layout();
        let (cw, ch) = chroma_size(layout, w, h);
        let wide = gpu.can.wide && sixteen(layout);
        let alpha = picture.alpha_plane();
        let matte = matte.map(|m| (m.width(), m.height(), held::is_float(m.frame())));
        let key = (layout, w, h, wide, alpha, matte);
        let remade = self.planes.as_ref().is_none_or(|p| p.key != key);
        if remade {
            self.written = None;
            let (one, two, four) = if wide {
                (
                    wgpu::TextureFormat::R16Unorm,
                    wgpu::TextureFormat::Rg16Unorm,
                    wgpu::TextureFormat::Rgba16Unorm,
                )
            } else {
                (
                    wgpu::TextureFormat::R8Unorm,
                    wgpu::TextureFormat::Rg8Unorm,
                    wgpu::TextureFormat::Rgba8Unorm,
                )
            };
            let made = |size: (u32, u32), format, usage| {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("vidcut plane"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_DST
                        | usage,
                    view_formats: &[],
                })
            };
            let make = |size: (u32, u32), format| made(size, format, wgpu::TextureUsages::empty());
            let a = |plain| match matte {
                Some((mw, mh, true)) => made(
                    (mw, mh),
                    wgpu::TextureFormat::Rgba32Float,
                    wgpu::TextureUsages::STORAGE_BINDING,
                ),
                Some((mw, mh, false)) => made(
                    (mw, mh),
                    gpu.held.deep,
                    wgpu::TextureUsages::STORAGE_BINDING,
                ),
                None => make(if alpha { (w, h) } else { (1, 1) }, plain),
            };
            self.planes = Some(match layout {
                Layout::Yuv420p
                | Layout::Yuv420p10
                | Layout::Yuv422p
                | Layout::Yuv422p10
                | Layout::Yuv444p12
                | Layout::Gbrp16 => Planes::new(
                    key,
                    make((w, h), one),
                    make((cw, ch), one),
                    make((cw, ch), one),
                    a(match layout {
                        Layout::Gbrp16 => one,
                        _ => wgpu::TextureFormat::R8Unorm,
                    }),
                ),
                Layout::Nv12 | Layout::P010 | Layout::P210 | Layout::P416 => Planes::new(
                    key,
                    make((w, h), one),
                    make((cw, ch), two),
                    make((1, 1), one),
                    a(wgpu::TextureFormat::R8Unorm),
                ),
                Layout::Ayuv64 => Planes::new(
                    key,
                    make((w, h), four),
                    make((1, 1), one),
                    make((1, 1), one),
                    a(wgpu::TextureFormat::R8Unorm),
                ),
                Layout::Gbrpf16 | Layout::Gbrpf32 => {
                    let float = match layout {
                        Layout::Gbrpf16 => wgpu::TextureFormat::R16Float,
                        _ => wgpu::TextureFormat::R32Float,
                    };
                    Planes::new(
                        key,
                        make((w, h), float),
                        make((w, h), float),
                        make((w, h), float),
                        a(float),
                    )
                }
                Layout::Rgbaf32 => Planes::new(
                    key,
                    made(
                        (w, h),
                        wgpu::TextureFormat::Rgba32Float,
                        wgpu::TextureUsages::STORAGE_BINDING,
                    ),
                    make((1, 1), one),
                    make((1, 1), one),
                    a(wgpu::TextureFormat::R8Unorm),
                ),
                Layout::Rgb | Layout::Rgb48 => Planes::new(
                    key,
                    made(
                        (w, h),
                        match layout {
                            Layout::Rgb48 => gpu.held.deep,
                            _ => wgpu::TextureFormat::Rgba8Unorm,
                        },
                        wgpu::TextureUsages::STORAGE_BINDING,
                    ),
                    make((1, 1), one),
                    make((1, 1), one),
                    a(wgpu::TextureFormat::R8Unorm),
                ),
            });
        }
        remade
    }

    fn write_planes(&mut self, gpu: &Card, picture: &Pixels, encoder: &mut wgpu::CommandEncoder) {
        let (w, h) = (picture.width(), picture.height());
        let layout = picture.layout();
        if matches!(layout, Layout::Rgb | Layout::Rgb48)
            || (layout == Layout::Rgbaf32 && held::of(picture.frame()).is_some())
        {
            return self.write_rgb(gpu, picture.frame(), false, encoder);
        }
        self.held_shared = false;
        let (cw, ch) = chroma_size(layout, w, h);
        let wide = gpu.can.wide && sixteen(layout);
        let planes = self.planes.as_ref().expect("made for it");
        let frame = picture.frame();
        crate::copies::up(frame);
        let put = |texture: &wgpu::Texture, plane: usize, size: (u32, u32), bytes: u32| {
            let stride = frame.stride(plane);
            let data = frame.data(plane);
            write_plane(&gpu.queue, texture, data, stride, size, bytes);
        };
        match (layout, wide) {
            (Layout::Yuv420p | Layout::Yuv422p, _) => {
                put(&planes.y, 0, (w, h), 1);
                put(&planes.u, 1, (cw, ch), 1);
                put(&planes.v, 2, (cw, ch), 1);
            }
            (Layout::Yuv420p10 | Layout::Yuv422p10 | Layout::Yuv444p12 | Layout::Gbrp16, true) => {
                put(&planes.y, 0, (w, h), 2);
                put(&planes.u, 1, (cw, ch), 2);
                put(&planes.v, 2, (cw, ch), 2);
                match (picture.alpha_plane(), layout) {
                    (true, Layout::Gbrp16) => put(&planes.a, 3, (w, h), 2),
                    (true, _) => write_alpha(gpu, &planes.a, frame, (w, h)),
                    (false, _) => {}
                }
            }
            (Layout::Yuv420p10 | Layout::Yuv422p10 | Layout::Yuv444p12 | Layout::Gbrp16, false) => {
                let shift = match layout {
                    Layout::Gbrp16 => 8,
                    Layout::Yuv444p12 => 4,
                    _ => 2,
                };
                if picture.alpha_plane() {
                    write_alpha(gpu, &planes.a, frame, (w, h));
                }
                for (texture, plane, size) in [
                    (&planes.y, 0, (w, h)),
                    (&planes.u, 1, (cw, ch)),
                    (&planes.v, 2, (cw, ch)),
                ] {
                    let stride = frame.stride(plane);
                    let data = frame.data(plane);
                    let row = size.0 as usize;
                    let mut top = Vec::with_capacity(row * size.1 as usize);
                    for y in 0..size.1 as usize {
                        let line = &data[y * stride..y * stride + row * 2];
                        top.extend(
                            line.as_chunks::<2>()
                                .0
                                .iter()
                                .map(|s| (u16::from_le_bytes(*s) >> shift) as u8),
                        );
                    }
                    write_plane(&gpu.queue, texture, &top, row, size, 1);
                }
            }
            (Layout::Nv12, _) => {
                put(&planes.y, 0, (w, h), 1);
                put(&planes.u, 1, (cw, ch), 2);
            }
            (Layout::P010 | Layout::P210 | Layout::P416, true) => {
                put(&planes.y, 0, (w, h), 2);
                put(&planes.u, 1, (cw, ch), 4);
            }
            (Layout::Rgb | Layout::Rgb48, _) => {}
            (Layout::Gbrpf16 | Layout::Gbrpf32, _) => {
                let bytes = match layout {
                    Layout::Gbrpf16 => 2,
                    _ => 4,
                };
                put(&planes.y, 0, (w, h), bytes);
                put(&planes.u, 1, (w, h), bytes);
                put(&planes.v, 2, (w, h), bytes);
                if picture.alpha_plane() {
                    put(&planes.a, 3, (w, h), bytes);
                }
            }
            (Layout::Rgbaf32, _) => put(&planes.y, 0, (w, h), 16),
            (Layout::Ayuv64, true) => put(&planes.y, 0, (w, h), 8),
            (Layout::P010 | Layout::P210 | Layout::P416 | Layout::Ayuv64, false) => {
                let textures = match layout {
                    Layout::Ayuv64 => vec![(&planes.y, 0, (w, h), 4)],
                    _ => vec![(&planes.y, 0, (w, h), 1), (&planes.u, 1, (cw, ch), 2)],
                };
                for (texture, plane, size, samples) in textures {
                    let stride = frame.stride(plane);
                    let data = frame.data(plane);
                    let row = (size.0 * samples) as usize;
                    let mut high = Vec::with_capacity(row * size.1 as usize);
                    for y in 0..size.1 as usize {
                        let line = &data[y * stride..y * stride + row * 2];
                        high.extend(line.as_chunks::<2>().0.iter().map(|s| s[1]));
                    }
                    write_plane(&gpu.queue, texture, &high, row, size, samples);
                }
            }
        }
    }

    fn write_matte(
        &mut self,
        gpu: &Card,
        matte: Option<&Arc<Pixels>>,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let Some(matte) = matte else {
            return;
        };
        let last = self.written.as_ref().and_then(|(_, m)| m.as_ref());
        if !last.is_some_and(|w| w.same_data(matte)) {
            self.write_rgb(gpu, matte.frame(), true, encoder);
        }
    }

    fn write_rgb(
        &mut self,
        gpu: &Card,
        frame: &crate::ffmpeg::frame::Video,
        matte: bool,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let kept = if matte {
            &mut self.rgb_matte
        } else {
            &mut self.rgb
        };
        let Some((source, lent)) = rgb_source(gpu, frame, kept) else {
            return;
        };
        if !matte {
            self.held_shared = lent;
        }
        if lent {
            self.held_lent = true;
        }
        let depth = held::Depth::of(frame);
        let planes = self.planes.as_ref().expect("made for it");
        let plane = if matte { &planes.a } else { &planes.y };
        gpu.held.unpack(&gpu.device, encoder, &source, plane, depth);
    }
}

pub(crate) fn rgb_source(
    gpu: &Card,
    frame: &crate::ffmpeg::frame::Video,
    kept: &mut Option<wgpu::Buffer>,
) -> Option<(wgpu::Buffer, bool)> {
    let found = held::of(frame);
    let lent = match found {
        Some(h) if h.on(gpu) => Some(h.buffer().clone()),
        Some(h) => match h.share_key() {
            Some((id, weak)) => match h.wait_ready() {
                Ok(()) => {
                    let cached = gpu
                        .held_imports
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(&id)
                        .map(|(_, buffer)| buffer.clone());
                    match cached {
                        Some(buffer) => Some(buffer),
                        None => match h.imported_on(&gpu.device) {
                            Some(Ok(buffer)) => {
                                let mut cache = gpu
                                    .held_imports
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner);
                                let dead: Vec<u64> = cache
                                    .iter()
                                    .filter(|(_, (w, _))| w.strong_count() == 0)
                                    .map(|(&k, _)| k)
                                    .collect();
                                for k in dead {
                                    cache.remove(&k);
                                }
                                cache.insert(id, (weak, buffer.clone()));
                                Some(buffer)
                            }
                            Some(Err(e)) => {
                                held::stop_sharing(&e);
                                None
                            }
                            None => None,
                        },
                    }
                }
                Err(e) => {
                    held::stop_sharing(&e);
                    None
                }
            },
            None => match h.imported_on(&gpu.device) {
                Some(Ok(buffer)) => Some(buffer),
                Some(Err(e)) => {
                    held::stop_sharing(&e);
                    None
                }
                None => None,
            },
        },
        None => None,
    };
    if let Some(buffer) = lent {
        return Some((buffer, true));
    }
    let depth = held::Depth::of(frame);
    let bytes = match found {
        Some(_) => held::rgb(frame),
        None => Ok(crate::buffers::packed(frame, held::rgb_pixel(depth).1)),
    };
    let mut bytes = match bytes {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("vidcut: an RGB picture didn't reach the GPU: {e}");
            return None;
        }
    };
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    let size = bytes.len() as u64;
    if kept.as_ref().is_none_or(|b| b.size() != size) {
        *kept = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vidcut rgb picture"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    let buffer = kept.clone().expect("made above");
    gpu.queue.write_buffer(&buffer, 0, &bytes);
    crate::copies::up(frame);
    Some((buffer, false))
}

pub(crate) fn shared_kept(size: u64, need: u64, free: bool) -> bool {
    size >= need || !free
}

pub(crate) fn shared_usable(size: u64, need: u64, free: bool) -> bool {
    free && size >= need
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn reclaim<T>(raws: &mut Vec<T>, mut destroy: impl FnMut(T)) {
    for raw in raws.drain(..) {
        destroy(raw);
    }
}

#[cfg(target_os = "linux")]
struct HeldPlanes<'a> {
    gpu: &'a Card,
    raws: Vec<wgpu::hal::vulkan::Texture>,
}

#[cfg(target_os = "linux")]
impl Drop for HeldPlanes<'_> {
    fn drop(&mut self) {
        let Some(hal) = (unsafe { self.gpu.device.as_hal::<wgpu::hal::api::Vulkan>() }) else {
            return;
        };
        reclaim(&mut self.raws, |raw| {
            // SAFETY: each image was made on this device and was not given to wgpu.
            unsafe { wgpu::hal::Device::destroy_texture(&*hal, raw) };
        });
    }
}

pub(crate) fn write_alpha(
    gpu: &Card,
    texture: &wgpu::Texture,
    frame: &crate::ffmpeg::frame::Video,
    (w, h): (u32, u32),
) {
    let shift = match Layout::of(frame.format()) {
        Layout::Gbrp16 => 8,
        _ => 4,
    };
    let (stride, data) = (frame.stride(3), frame.data(3));
    let row = w as usize;
    let mut top = Vec::with_capacity(row * h as usize);
    for y in 0..h as usize {
        let line = &data[y * stride..y * stride + row * 2];
        top.extend(
            line.as_chunks::<2>()
                .0
                .iter()
                .map(|s| (u16::from_le_bytes(*s) >> shift) as u8),
        );
    }
    write_plane(&gpu.queue, texture, &top, row, (w, h), 1);
}
