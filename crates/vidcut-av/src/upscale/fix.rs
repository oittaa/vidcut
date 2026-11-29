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
    #[cfg(target_os = "macos")]
    Textures {
        source: &'a wgpu::Texture,
        made: &'a wgpu::Texture,
        out: &'a wgpu::Texture,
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
        #[cfg(target_os = "macos")]
        Pictures::Textures { source, made, out } => {
            let pipe = gpu.pipe("fix textures", || shader(include_str!("fix_textures.wgsl")));
            let view = |t: &wgpu::Texture| t.create_view(&Default::default());
            let (source_view, made_view, out_view) = (view(source), view(made), view(out));
            let (sw, sh) = (source.width(), source.height());
            for (stage, step, (low, lower)) in steps {
                let p = gpu.uniform(&[w, h, sw, sh, 0, stage, step, pixels]);
                let resources = vec![
                    wgpu::BindingResource::TextureView(&source_view),
                    wgpu::BindingResource::TextureView(&made_view),
                    low.as_entire_binding(),
                    lower.as_entire_binding(),
                    wgpu::BindingResource::TextureView(&out_view),
                ];
                gpu.dispatch_bound(pass, &pipe, p, resources, pixels.div_ceil(256));
            }
        }
    }
}

#[cfg(target_os = "macos")]
const WHAT: &str = "the color fix of the scaler of macOS";

#[cfg(target_os = "macos")]
pub(crate) fn on_buffers(
    gpu: &Gpu,
    (source, made, fixed): (
        &objc2_core_video::CVPixelBuffer,
        &objc2_core_video::CVPixelBuffer,
        &objc2_core_video::CVPixelBuffer,
    ),
    from: (&wgpu::Buffer, (u32, u32)),
    to: (u32, u32),
) -> crate::error::Result<wgpu::Buffer> {
    use crate::surface::{Use, imported};
    let [source, made, fixed] = crate::compute::checked(&gpu.device, WHAT, || {
        Ok([
            imported(gpu, source, Use::Read, WHAT)?,
            imported(gpu, made, Use::Read, WHAT)?,
            imported(gpu, fixed, Use::Both, WHAT)?,
        ])
    })?;
    let (w, h) = (made.width(), made.height());
    let bytes = u64::from(w * h * 3 * 4);
    let (a, b) = gpu.scratch(bytes, bytes);
    let out = gpu.buffer(to.0 as usize * to.1 as usize * crate::screen::held::RGBAF32);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        let pictures = Pictures::Textures {
            source: &source,
            made: &made,
            out: &fixed,
        };
        run(gpu, &mut pass, &pictures, (&a, &b), (w, h));
        rest(gpu, &mut pass, (&fixed, &a), from, to, &out);
    }
    gpu.flush();
    let done = gpu.queue.submit([encoder.finish()]);
    gpu.wait_for(done)?;
    Ok(out)
}

#[cfg(target_os = "macos")]
fn rest(
    gpu: &Gpu,
    pass: &mut wgpu::ComputePass,
    (fixed, across): (&wgpu::Texture, &wgpu::Buffer),
    (source, (sw, sh)): (&wgpu::Buffer, (u32, u32)),
    (w, h): (u32, u32),
    out: &wgpu::Buffer,
) {
    let pipe = gpu.pipe("fix rest", || include_str!("fix_rest.wgsl").into());
    let view = fixed.create_view(&Default::default());
    let (fw, fh) = (fixed.width(), fixed.height());
    for (stage, count) in [(0, w * fh), (1, w * h)] {
        let p = gpu.uniform(&[sw, sh, w, h, fw, fh, stage, count]);
        let resources = vec![
            source.as_entire_binding(),
            wgpu::BindingResource::TextureView(&view),
            across.as_entire_binding(),
            out.as_entire_binding(),
        ];
        gpu.dispatch_bound(pass, &pipe, p, resources, count.div_ceil(256));
    }
}

#[cfg(test)]
mod tests {
    fn compiles(source: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }

    #[test]
    fn the_shaders_of_the_ai_of_macos_compile() {
        compiles(&super::shader(include_str!("fix_textures.wgsl")));
        compiles(include_str!("fix_rest.wgsl"));
        compiles(include_str!("../surface_fill.wgsl"));
        compiles(include_str!("../interpolate/rest.wgsl"));
    }
}
