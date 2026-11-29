use objc2_core_video::CVPixelBuffer;
use objc2_metal::{MTLPixelFormat, MTLTextureUsage};

use crate::compute::Gpu;
use crate::error::{Error, Result};

#[derive(Clone, Copy)]
pub(crate) enum Use {
    Read,
    Write,
    Both,
}

pub(crate) fn imported(
    gpu: &Gpu,
    buffer: &CVPixelBuffer,
    usage: Use,
    what: &str,
) -> Result<wgpu::Texture> {
    let half = (
        MTLPixelFormat::RGBA16Float,
        wgpu::TextureFormat::Rgba16Float,
    );
    imported_as(gpu, buffer, half, usage, what)
}

pub(crate) fn imported_as(
    gpu: &Gpu,
    buffer: &CVPixelBuffer,
    (mtl, format): (MTLPixelFormat, wgpu::TextureFormat),
    usage: Use,
    what: &str,
) -> Result<wgpu::Texture> {
    let surface = objc2_core_video::CVPixelBufferGetIOSurface(Some(buffer))
        .ok_or_else(|| Error::Invalid(format!("{what}: a picture buffer without an IOSurface")))?;
    let (read, write) = (
        wgpu::TextureUsages::TEXTURE_BINDING,
        wgpu::TextureUsages::STORAGE_BINDING,
    );
    let uses = match usage {
        Use::Read => (
            MTLTextureUsage::ShaderRead,
            read,
            wgpu::TextureUses::RESOURCE,
        ),
        Use::Write => (
            MTLTextureUsage::ShaderWrite,
            write,
            wgpu::TextureUses::STORAGE_WRITE_ONLY,
        ),
        Use::Both => (
            MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite,
            read | write,
            wgpu::TextureUses::STORAGE_WRITE_ONLY,
        ),
    };
    crate::metal::imported(&gpu.device, &surface, (0, mtl, format), uses, what)
}

pub(crate) fn fill(
    gpu: &Gpu,
    (from, (w, h)): (&wgpu::Buffer, (u32, u32)),
    to: &CVPixelBuffer,
    what: &str,
) -> Result<()> {
    let texture =
        crate::compute::checked(&gpu.device, what, || imported(gpu, to, Use::Write, what))?;
    let view = texture.create_view(&Default::default());
    let pipe = gpu.pipe("surface fill", || include_str!("surface_fill.wgsl").into());
    let count = w * h;
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        let p = gpu.uniform(&[w, h, count, 0]);
        let resources = vec![
            from.as_entire_binding(),
            wgpu::BindingResource::TextureView(&view),
        ];
        gpu.dispatch_bound(&mut pass, &pipe, p, resources, count.div_ceil(256));
    }
    gpu.flush();
    let done = gpu.queue.submit([encoder.finish()]);
    gpu.wait_for(done)
}
