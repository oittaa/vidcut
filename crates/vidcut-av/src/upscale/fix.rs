use crate::compute::Gpu;

pub(crate) const LEVELS: u32 = 5;

pub(crate) enum Pictures<'a> {
    Packed {
        frames: &'a wgpu::Buffer,
        made: &'a wgpu::Buffer,
        out: &'a wgpu::Buffer,
        wm: u32,
        base: u32,
    },
    #[cfg(any(target_os = "macos", test))]
    FloatTexture {
        frames: &'a wgpu::Buffer,
        made: &'a wgpu::Texture,
        out: &'a wgpu::Buffer,
        source_size: (u32, u32),
    },
}

fn shader(form: &str) -> String {
    format!("{form}\n{}", include_str!("fix.wgsl"))
}

pub(crate) fn run(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    pictures: &Pictures,
    (a, b): (&wgpu::Buffer, &wgpu::Buffer),
    (w, h): (u32, u32),
) {
    let pixels = w * h;
    let mut steps = vec![(0, 0, (b, a))];
    for level in 0..LEVELS {
        steps.push((1, 1 << level, (a, b)));
        steps.push((2, 1 << level, (b, a)));
    }
    steps.push((3, 0, (a, b)));
    match pictures {
        Pictures::Packed {
            frames,
            made,
            out,
            wm,
            base,
        } => {
            let pipe = gpu.pipe("fix", || shader(include_str!("fix_packed.wgsl")));
            for (stage, step, (low, lower)) in steps {
                let p = gpu.uniform(&[w, h, *wm, *base, 0, stage, step, pixels]);
                let buffers = [*frames, *made, low, lower, *out];
                gpu.dispatch(pass, &pipe, p, &buffers, pixels.div_ceil(256));
            }
        }
        #[cfg(any(target_os = "macos", test))]
        Pictures::FloatTexture {
            frames,
            made,
            out,
            source_size: (sw, sh),
        } => {
            let pipe = gpu.pipe("fix textures", || shader(include_str!("fix_textures.wgsl")));
            let made_view = made.create_view(&Default::default());
            for (stage, step, (low, lower)) in steps {
                let p = gpu.uniform(&[w, h, *sw, *sh, 0, stage, step, pixels]);
                let resources = vec![
                    frames.as_entire_binding(),
                    wgpu::BindingResource::TextureView(&made_view),
                    low.as_entire_binding(),
                    lower.as_entire_binding(),
                    out.as_entire_binding(),
                ];
                gpu.dispatch_bound(pass, &pipe, p, resources, pixels.div_ceil(256));
            }
        }
    }
}

#[cfg(any(target_os = "macos", test))]
const CLAMP_TO_TEXTURE: &str = "
struct P { w: u32, h: u32, count: u32, unused: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = (wg.x + wg.y * nwg.x) * 256u + li;
    if (i >= p.count) {
        return;
    }
    let v = clamp(src[i].rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    textureStore(dst, vec2<u32>(i % p.w, i / p.w), vec4<f32>(v, 1.0));
}
";

#[cfg(any(target_os = "macos", test))]
const SHRINK_FLOAT: &str = "
struct P { w_in: u32, h_in: u32, w_out: u32, h_out: u32, vertical: u32, count: u32, pad0: u32, pad1: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> dst: array<vec4<f32>>;

fn sinc(x: f32) -> f32 {
    let a = abs(x);
    if (a < 1e-6) {
        return 1.0;
    }
    let pix = 3.14159265359 * a;
    return sin(pix) / pix;
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = (wg.x + wg.y * nwg.x) * 256u + li;
    if (i >= p.count) {
        return;
    }
    let out_w = select(p.w_out, p.w_in, p.vertical != 0u);
    let ox = i % out_w;
    let oy = i / out_w;
    let src_len = select(p.w_in, p.h_in, p.vertical != 0u);
    let dst_len = select(p.w_out, p.h_out, p.vertical != 0u);
    let dst_coord = select(ox, oy, p.vertical != 0u);
    let scale = max(1.0, f32(src_len) / f32(dst_len));
    let radius = 3.0 * scale;
    let center = (f32(dst_coord) + 0.5) * f32(src_len) / f32(dst_len) - 0.5;
    let lo_idx = max(0, i32(ceil(center - radius)));
    let hi_idx = min(i32(src_len) - 1, i32(floor(center + radius)));
    if (hi_idx < lo_idx) {
        let nearest = u32(clamp(i32(round(center)), 0, i32(src_len) - 1));
        let idx = select(oy * p.w_in + nearest, nearest * p.w_in + ox, p.vertical != 0u);
        dst[i] = vec4<f32>(src[idx].rgb, 1.0);
        return;
    }
    var acc = vec3<f32>(0.0);
    var lo = vec3<f32>(0.0);
    var hi = vec3<f32>(0.0);
    var wsum = 0.0;
    for (var k = lo_idx; k <= hi_idx; k++) {
        let d = (f32(k) - center) / scale;
        let w = sinc(d) * sinc(d / 3.0);
        let idx = select(oy * p.w_in + u32(k), u32(k) * p.w_in + ox, p.vertical != 0u);
        let px = src[idx].rgb;
        if (k == lo_idx) {
            lo = px;
            hi = px;
        } else {
            lo = min(lo, px);
            hi = max(hi, px);
        }
        acc += px * w;
        wsum += w;
    }
    let v = select(lo, clamp(acc / wsum, lo, hi), wsum != 0.0);
    dst[i] = vec4<f32>(v, 1.0);
}
";

#[cfg(any(target_os = "macos", test))]
const WARP_FLOAT_RETIME: &str = "
struct P { w: u32, h: u32, fw: u32, fh: u32, t_bits: u32, count: u32, pad0: u32, pad1: u32 }
@group(0) @binding(0) var<uniform> p: P;
@group(0) @binding(1) var<storage, read> a_buf: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> b_buf: array<vec4<f32>>;
@group(0) @binding(3) var made: texture_2d<f32>;
@group(0) @binding(4) var fwd: texture_2d<f32>;
@group(0) @binding(5) var bwd: texture_2d<f32>;
@group(0) @binding(6) var<storage, read_write> out: array<vec4<f32>>;

fn sample_flow(tex: texture_2d<f32>, x: u32, y: u32) -> vec2<f32> {
    let fx = clamp((f32(x) + 0.5) * f32(p.fw) / f32(p.w) - 0.5, 0.0, f32(p.fw - 1u));
    let fy = clamp((f32(y) + 0.5) * f32(p.fh) / f32(p.h) - 0.5, 0.0, f32(p.fh - 1u));
    let x0 = u32(floor(fx));
    let y0 = u32(floor(fy));
    let x1 = min(x0 + 1u, p.fw - 1u);
    let y1 = min(y0 + 1u, p.fh - 1u);
    let v00 = textureLoad(tex, vec2<u32>(x0, y0), 0).xy;
    let v10 = textureLoad(tex, vec2<u32>(x1, y0), 0).xy;
    let v01 = textureLoad(tex, vec2<u32>(x0, y1), 0).xy;
    let v11 = textureLoad(tex, vec2<u32>(x1, y1), 0).xy;
    return mix(mix(v00, v10, fx - f32(x0)), mix(v01, v11, fx - f32(x0)), fy - f32(y0));
}

fn sample_a(pos: vec2<f32>) -> vec3<f32> {
    let fx = clamp(pos.x, 0.0, f32(p.w - 1u));
    let fy = clamp(pos.y, 0.0, f32(p.h - 1u));
    let x0 = u32(floor(fx));
    let y0 = u32(floor(fy));
    let x1 = min(x0 + 1u, p.w - 1u);
    let y1 = min(y0 + 1u, p.h - 1u);
    let c00 = a_buf[y0 * p.w + x0].rgb;
    let c10 = a_buf[y0 * p.w + x1].rgb;
    let c01 = a_buf[y1 * p.w + x0].rgb;
    let c11 = a_buf[y1 * p.w + x1].rgb;
    return mix(mix(c00, c10, fx - f32(x0)), mix(c01, c11, fx - f32(x0)), fy - f32(y0));
}

fn sample_b(pos: vec2<f32>) -> vec3<f32> {
    let fx = clamp(pos.x, 0.0, f32(p.w - 1u));
    let fy = clamp(pos.y, 0.0, f32(p.h - 1u));
    let x0 = u32(floor(fx));
    let y0 = u32(floor(fy));
    let x1 = min(x0 + 1u, p.w - 1u);
    let y1 = min(y0 + 1u, p.h - 1u);
    let c00 = b_buf[y0 * p.w + x0].rgb;
    let c10 = b_buf[y0 * p.w + x1].rgb;
    let c01 = b_buf[y1 * p.w + x0].rgb;
    let c11 = b_buf[y1 * p.w + x1].rgb;
    return mix(mix(c00, c10, fx - f32(x0)), mix(c01, c11, fx - f32(x0)), fy - f32(y0));
}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let i = (wg.x + wg.y * nwg.x) * 256u + li;
    if (i >= p.count) {
        return;
    }
    let x = i % p.w;
    let y = i / p.w;
    let f = sample_flow(fwd, x, y);
    let b = sample_flow(bwd, x, y);
    let t = bitcast<f32>(p.t_bits);
    let om = 1.0 - t;
    let f_t0 = -(om * t) * f + (t * t) * b;
    let f_t1 = (om * om) * f - (t * om) * b;
    let pos = vec2<f32>(f32(x), f32(y));
    let sa = sample_a(pos + f_t0);
    let sb = sample_b(pos + f_t1);
    let ca = clamp(sa, vec3<f32>(0.0), vec3<f32>(1.0));
    let cb = clamp(sb, vec3<f32>(0.0), vec3<f32>(1.0));
    let m = clamp(textureLoad(made, vec2<u32>(x, y), 0).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let wa = om / (length(ca - m) + 1e-3);
    let wb = t / (length(cb - m) + 1e-3);
    let over = (wa * (sa - ca) + wb * (sb - cb)) / (wa + wb);
    out[i] = vec4<f32>(m + over, 1.0);
}
";

#[cfg(any(target_os = "macos", test))]
pub(crate) fn clamp_to_texture(
    gpu: &Gpu,
    src: &wgpu::Buffer,
    dst: &wgpu::Texture,
) -> crate::error::Result<()> {
    let (w, h) = (dst.width(), dst.height());
    let pixels = w * h;
    let pipe = gpu.pipe("clamp to texture", || CLAMP_TO_TEXTURE.into());
    let view = dst.create_view(&Default::default());
    let p = gpu.uniform(&[w, h, pixels, 0]);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        let resources = vec![
            src.as_entire_binding(),
            wgpu::BindingResource::TextureView(&view),
        ];
        gpu.dispatch_bound(&mut pass, &pipe, p, resources, pixels.div_ceil(256));
    }
    gpu.flush();
    let done = gpu.queue.submit([encoder.finish()]);
    gpu.wait_for(done)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn on_float_texture(
    gpu: &Gpu,
    src: &wgpu::Buffer,
    from: (u32, u32),
    made: &wgpu::Texture,
    out_size: (u32, u32),
) -> crate::error::Result<wgpu::Buffer> {
    let (ew, eh) = (made.width(), made.height());
    let fix_bytes = usize::try_from(u64::from(ew) * u64::from(eh) * 16).expect("size");
    let scratch_bytes = u64::from(ew) * u64::from(eh) * 12;
    let (a, b) = gpu.scratch(scratch_bytes, scratch_bytes);
    let fixed = gpu.buffer(fix_bytes);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        let pictures = Pictures::FloatTexture {
            frames: src,
            made,
            out: &fixed,
            source_size: from,
        };
        run(gpu, &mut pass, &pictures, (&a, &b), (ew, eh));
    }
    let result = if out_size == (ew, eh) {
        fixed
    } else {
        let (ow, oh) = out_size;
        let tmp = gpu.buffer(usize::try_from(u64::from(ow) * u64::from(eh) * 16).expect("size"));
        let out = gpu.buffer(usize::try_from(u64::from(ow) * u64::from(oh) * 16).expect("size"));
        let pipe = gpu.pipe("shrink float", || SHRINK_FLOAT.into());
        let p_h = gpu.uniform(&[ew, eh, ow, eh, 0, ow * eh, 0, 0]);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            gpu.dispatch(
                &mut pass,
                &pipe,
                p_h,
                &[&fixed, &tmp],
                (ow * eh).div_ceil(256),
            );
        }
        let p_v = gpu.uniform(&[ow, eh, ow, oh, 1, ow * oh, 0, 0]);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            gpu.dispatch(
                &mut pass,
                &pipe,
                p_v,
                &[&tmp, &out],
                (ow * oh).div_ceil(256),
            );
        }
        out
    };
    gpu.flush();
    let done = gpu.queue.submit([encoder.finish()]);
    gpu.wait_for(done)?;
    Ok(result)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn warp_float_retime(
    gpu: &Gpu,
    a: &wgpu::Buffer,
    b: &wgpu::Buffer,
    made: &wgpu::Texture,
    fwd: &wgpu::Texture,
    bwd: &wgpu::Texture,
    t: f32,
) -> crate::error::Result<wgpu::Buffer> {
    let (w, h) = (made.width(), made.height());
    let (fw, fh) = (fwd.width(), fwd.height());
    let pixels = w * h;
    let out = gpu.buffer(usize::try_from(u64::from(pixels) * 16).expect("size"));
    let pipe = gpu.pipe("warp float retime", || WARP_FLOAT_RETIME.into());
    let made_view = made.create_view(&Default::default());
    let fwd_view = fwd.create_view(&Default::default());
    let bwd_view = bwd.create_view(&Default::default());
    let p = gpu.uniform(&[w, h, fw, fh, t.to_bits(), pixels, 0, 0]);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        let resources = vec![
            a.as_entire_binding(),
            b.as_entire_binding(),
            wgpu::BindingResource::TextureView(&made_view),
            wgpu::BindingResource::TextureView(&fwd_view),
            wgpu::BindingResource::TextureView(&bwd_view),
            out.as_entire_binding(),
        ];
        gpu.dispatch_bound(&mut pass, &pipe, p, resources, pixels.div_ceil(256));
    }
    gpu.flush();
    let done = gpu.queue.submit([encoder.finish()]);
    gpu.wait_for(done)?;
    Ok(out)
}

#[cfg(target_os = "macos")]
const WHAT: &str = "the float pictures of macOS";

#[cfg(target_os = "macos")]
pub(crate) fn upload_clamped(
    gpu: &Gpu,
    src: &wgpu::Buffer,
    dst: &objc2_core_video::CVPixelBuffer,
) -> crate::error::Result<()> {
    let dst_tex = crate::compute::checked(&gpu.device, WHAT, || imported_half(gpu, dst, true))?;
    clamp_to_texture(gpu, src, &dst_tex)
}

#[cfg(target_os = "macos")]
pub(crate) fn on_macos_buffers(
    gpu: &Gpu,
    src: &wgpu::Buffer,
    from: (u32, u32),
    enlarged: &objc2_core_video::CVPixelBuffer,
    out_size: (u32, u32),
) -> crate::error::Result<wgpu::Buffer> {
    let made = crate::compute::checked(&gpu.device, WHAT, || imported_half(gpu, enlarged, false))?;
    on_float_texture(gpu, src, from, &made, out_size)
}

#[cfg(target_os = "macos")]
pub(crate) fn warp_macos_retime(
    gpu: &Gpu,
    (a, b): (&wgpu::Buffer, &wgpu::Buffer),
    made: &objc2_core_video::CVPixelBuffer,
    (fwd, bwd): (
        &objc2_core_video::CVPixelBuffer,
        &objc2_core_video::CVPixelBuffer,
    ),
    t: f32,
) -> crate::error::Result<wgpu::Buffer> {
    let [made, fwd, bwd] = crate::compute::checked(&gpu.device, WHAT, || {
        Ok([
            imported_half(gpu, made, false)?,
            imported_flow(gpu, fwd)?,
            imported_flow(gpu, bwd)?,
        ])
    })?;
    warp_float_retime(gpu, a, b, &made, &fwd, &bwd, t)
}

#[cfg(target_os = "macos")]
fn imported_half(
    gpu: &Gpu,
    buffer: &objc2_core_video::CVPixelBuffer,
    write: bool,
) -> crate::error::Result<wgpu::Texture> {
    use objc2_metal::MTLPixelFormat;
    imported_as(
        gpu,
        buffer,
        (
            MTLPixelFormat::RGBA16Float,
            wgpu::TextureFormat::Rgba16Float,
        ),
        write,
    )
}

#[cfg(target_os = "macos")]
fn imported_flow(
    gpu: &Gpu,
    buffer: &objc2_core_video::CVPixelBuffer,
) -> crate::error::Result<wgpu::Texture> {
    use objc2_core_video::{
        CVPixelBufferGetPixelFormatType, kCVPixelFormatType_64RGBAHalf,
        kCVPixelFormatType_TwoComponent16Half, kCVPixelFormatType_TwoComponent32Float,
    };
    use objc2_metal::MTLPixelFormat;
    let format = CVPixelBufferGetPixelFormatType(buffer);
    let pair = if format == kCVPixelFormatType_TwoComponent16Half {
        (MTLPixelFormat::RG16Float, wgpu::TextureFormat::Rg16Float)
    } else if format == kCVPixelFormatType_TwoComponent32Float {
        (MTLPixelFormat::RG32Float, wgpu::TextureFormat::Rg32Float)
    } else if format == kCVPixelFormatType_64RGBAHalf {
        (
            MTLPixelFormat::RGBA16Float,
            wgpu::TextureFormat::Rgba16Float,
        )
    } else {
        return Err(crate::error::Error::Invalid(format!(
            "{WHAT}: optical flow pixel format {} is unsupported",
            crate::frame_processor::fourcc(format)
        )));
    };
    imported_as(gpu, buffer, pair, false)
}

#[cfg(target_os = "macos")]
fn imported_as(
    gpu: &Gpu,
    buffer: &objc2_core_video::CVPixelBuffer,
    (mtl, wgpu_fmt): (objc2_metal::MTLPixelFormat, wgpu::TextureFormat),
    write: bool,
) -> crate::error::Result<wgpu::Texture> {
    use objc2_metal::MTLTextureUsage;
    let surface = objc2_core_video::CVPixelBufferGetIOSurface(Some(buffer)).ok_or_else(|| {
        crate::error::Error::Invalid(format!("{WHAT}: a picture buffer without an IOSurface"))
    })?;
    let uses = match write {
        true => (
            MTLTextureUsage::ShaderWrite,
            wgpu::TextureUsages::STORAGE_BINDING,
            wgpu::TextureUses::STORAGE_WRITE_ONLY,
        ),
        false => (
            MTLTextureUsage::ShaderRead,
            wgpu::TextureUsages::TEXTURE_BINDING,
            wgpu::TextureUses::RESOURCE,
        ),
    };
    crate::metal::imported(&gpu.device, &surface, (0, mtl, wgpu_fmt), uses, WHAT)
}

#[cfg(test)]
mod tests {
    use super::{Gpu, clamp_to_texture, on_float_texture, warp_float_retime};

    fn gpu() -> Option<Gpu> {
        Gpu::start("test", 0)
            .or_else(|_| Gpu::start_soft("test", 0))
            .ok()
    }

    fn f32_to_f16(v: f32) -> u16 {
        let b = v.to_bits();
        let sign = ((b >> 16) & 0x8000) as u16;
        let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
        let mant = b & 0x7fffff;
        if exp <= 0 {
            sign
        } else if exp >= 31 {
            sign | 0x7c00
        } else {
            sign | ((exp as u16) << 10) | ((mant >> 13) as u16)
        }
    }

    fn f16_to_f32(h: u16) -> f32 {
        let sign = u32::from(h & 0x8000) << 16;
        let exp = u32::from((h >> 10) & 0x1f);
        let mant = u32::from(h & 0x3ff);
        let bits = match exp {
            0 if mant == 0 => sign,
            0 => {
                let shift = mant.leading_zeros() - 22;
                sign | ((127 - 15 - shift) << 23) | ((mant << (shift + 13)) & 0x7fffff)
            }
            31 => sign | 0x7f80_0000 | (mant << 13),
            _ => sign | ((exp + 127 - 15) << 23) | (mant << 13),
        };
        f32::from_bits(bits)
    }

    fn upload_vec4(gpu: &Gpu, pixels: &[[f32; 4]]) -> wgpu::Buffer {
        let bytes: Vec<u8> = pixels
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        gpu.upload(&bytes)
    }

    fn read_vec4(gpu: &Gpu, buf: &wgpu::Buffer, count: usize) -> Vec<[f32; 4]> {
        let size = (count * 16) as u64;
        let staging = gpu.staging(size);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(buf, 0, &staging, 0, size);
        let done = gpu.queue.submit([enc.finish()]);
        let raw = gpu.fetch(&staging, size, Some(done)).expect("fetch");
        raw.as_chunks::<4>()
            .0
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| c.map(f32::from_le_bytes))
            .collect()
    }

    fn tex_rgba16f(
        gpu: &Gpu,
        (w, h): (u32, u32),
        usage: wgpu::TextureUsages,
        data: Option<&[[f32; 4]]>,
    ) -> wgpu::Texture {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage,
            view_formats: &[],
        });
        if let Some(pixels) = data {
            let bytes: Vec<u8> = pixels
                .iter()
                .flat_map(|p| p.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()))
                .collect();
            gpu.queue.write_texture(
                tex.as_image_copy(),
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 8),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        tex
    }

    fn tex_rg16f(gpu: &Gpu, (w, h): (u32, u32), data: &[[f32; 2]]) -> wgpu::Texture {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: Vec<u8> = data
            .iter()
            .flat_map(|p| p.iter().flat_map(|v| f32_to_f16(*v).to_le_bytes()))
            .collect();
        gpu.queue.write_texture(
            tex.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        tex
    }

    #[test]
    fn clamp_to_texture_clips_out_of_range_values() {
        let Some(gpu) = gpu() else { return };
        let px = [-0.25_f32, 0.5, 4.0, 1.0];
        let src = upload_vec4(&gpu, &vec![px; 64]);
        let dst = tex_rgba16f(
            &gpu,
            (64, 1),
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            None,
        );
        clamp_to_texture(&gpu, &src, &dst).expect("clamp");
        let staging = gpu.staging(512);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            dst.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(512),
                    rows_per_image: Some(1),
                },
            },
            wgpu::Extent3d {
                width: 64,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let done = gpu.queue.submit([enc.finish()]);
        let raw = gpu.fetch(&staging, 512, Some(done)).expect("fetch");
        let got: Vec<f32> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .take(4)
            .map(|c| f16_to_f32(u16::from_le_bytes(*c)))
            .collect();
        assert!((got[0] - 0.0).abs() < 1e-3);
        assert!((got[1] - 0.5).abs() < 1e-3);
        assert!((got[2] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn on_float_texture_preserves_float_and_fixes_low_freq_shift() {
        let Some(gpu) = gpu() else { return };
        const LEVELS: [f32; 4] = [-0.25, 0.5, 4.0, 16.0];
        let src_px: Vec<[f32; 4]> = (0..64)
            .flat_map(|y| {
                let v = LEVELS[y / 16];
                std::iter::repeat_n([v, v, v, 1.0], 64)
            })
            .collect();
        let made_px: Vec<[f32; 4]> = (0..256)
            .flat_map(|y| {
                let v = (LEVELS[y / 64].clamp(0.0, 1.0) - 0.1).max(0.0);
                std::iter::repeat_n([v, v, v, 1.0], 256)
            })
            .collect();
        let src = upload_vec4(&gpu, &src_px);
        let made = tex_rgba16f(
            &gpu,
            (256, 256),
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            Some(&made_px),
        );
        let out = on_float_texture(&gpu, &src, (64, 64), &made, (256, 256)).expect("fix");
        let got = read_vec4(&gpu, &out, 256 * 256);
        assert!(got.iter().flatten().all(|v| v.is_finite()));
        for (b, &want) in LEVELS.iter().enumerate() {
            let mut sum = 0.0_f64;
            let mut n = 0usize;
            for y in (b * 64 + 16)..(b * 64 + 48) {
                for x in 16..240 {
                    sum += f64::from(got[y * 256 + x][0]);
                    n += 1;
                }
            }
            let mean = (sum / n as f64) as f32;
            assert!((mean - want).abs() < 1e-2, "band {want}: got {mean}");
        }
    }

    #[test]
    fn on_float_texture_shrinks_without_ringing() {
        let Some(gpu) = gpu() else { return };
        let step = |x: usize, w: usize| if x * 2 < w { 0.5_f32 } else { 16.0 };
        let src_px: Vec<[f32; 4]> = (0..64 * 64)
            .map(|i| {
                let v = step(i % 64, 64);
                [v, v, v, 1.0]
            })
            .collect();
        let made_px: Vec<[f32; 4]> = (0..128 * 128)
            .map(|i| {
                let v = step(i % 128, 128).clamp(0.0, 1.0);
                [v, v, v, 1.0]
            })
            .collect();
        let src = upload_vec4(&gpu, &src_px);
        let made = tex_rgba16f(
            &gpu,
            (128, 128),
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            Some(&made_px),
        );
        let out = on_float_texture(&gpu, &src, (64, 64), &made, (80, 80)).expect("shrink");
        let got = read_vec4(&gpu, &out, 80 * 80);
        let min = got.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
        let max = got.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
        assert!(min >= 0.49 && max <= 16.01, "range [{min}, {max}]");
        assert!((got[40 * 80 + 16][0] - 0.5).abs() < 1e-2);
        assert!((got[40 * 80 + 64][0] - 16.0).abs() < 1e-2);
    }

    #[test]
    fn warp_float_retime_tracks_moving_out_of_range_bars() {
        let Some(gpu) = gpu() else { return };
        let (w, h) = (256usize, 64usize);
        let bar = |x: usize, shift: usize| -> f32 {
            if (64 + shift..96 + shift).contains(&x) {
                4.0
            } else if (160 + shift..192 + shift).contains(&x) {
                -0.25
            } else {
                0.5
            }
        };
        let to_vec = |shift: usize, clamp01: bool| -> Vec<[f32; 4]> {
            (0..h)
                .flat_map(|_| {
                    (0..w).map(move |x| {
                        let v = bar(x, shift);
                        let v = if clamp01 { v.clamp(0.0, 1.0) } else { v };
                        [v, v, v, 1.0]
                    })
                })
                .collect()
        };
        let flow = |from: usize, dir: f32| -> Vec<[f32; 2]> {
            (0..h)
                .flat_map(|_| {
                    (0..w).map(move |x| {
                        if (64 + from..96 + from).contains(&x)
                            || (160 + from..192 + from).contains(&x)
                        {
                            [dir, 0.0]
                        } else {
                            [0.0, 0.0]
                        }
                    })
                })
                .collect()
        };
        let a = upload_vec4(&gpu, &to_vec(0, false));
        let b = upload_vec4(&gpu, &to_vec(16, false));
        let made = tex_rgba16f(
            &gpu,
            (w as u32, h as u32),
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            Some(&to_vec(8, true)),
        );
        let fwd = tex_rg16f(&gpu, (w as u32, h as u32), &flow(0, 16.0));
        let bwd = tex_rg16f(&gpu, (w as u32, h as u32), &flow(16, -16.0));
        let out = warp_float_retime(&gpu, &a, &b, &made, &fwd, &bwd, 0.5).expect("warp");
        let got = read_vec4(&gpu, &out, w * h);
        assert!(got.iter().flatten().all(|v| v.is_finite()));
        for x in 72..104 {
            assert!((got[32 * w + x][0] - 4.0).abs() < 1e-2, "hi at {x}");
        }
        for x in 168..200 {
            assert!((got[32 * w + x][0] - -0.25).abs() < 1e-2, "lo at {x}");
        }
        assert!((got[32 * w + 24][0] - 0.5).abs() < 1e-3);
    }

    #[test]
    fn warp_float_retime_keeps_in_range_made_exact() {
        let Some(gpu) = gpu() else { return };
        let a = upload_vec4(&gpu, &vec![[0.2, 0.4, 0.6, 1.0]; 64 * 64]);
        let b = upload_vec4(&gpu, &vec![[0.8, 0.5, 0.1, 1.0]; 64 * 64]);
        let made = tex_rgba16f(
            &gpu,
            (64, 64),
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            Some(&vec![[0.37, 0.52, 0.71, 1.0]; 64 * 64]),
        );
        let zero = tex_rg16f(&gpu, (64, 64), &vec![[0.0, 0.0]; 64 * 64]);
        let out = warp_float_retime(&gpu, &a, &b, &made, &zero, &zero, 0.5).expect("warp");
        let got = read_vec4(&gpu, &out, 64 * 64);
        assert!((got[0][0] - 0.37).abs() < 1e-3);
        assert!((got[0][1] - 0.52).abs() < 1e-3);
        assert!((got[0][2] - 0.71).abs() < 1e-3);
    }
}
