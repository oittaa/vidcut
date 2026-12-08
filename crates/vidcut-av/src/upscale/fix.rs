use crate::compute::Gpu;

pub(crate) const LEVELS: u32 = 5;

pub(crate) enum Pictures<'a> {
    Packed {
        frames: &'a wgpu::Buffer,
        made: &'a wgpu::Buffer,
        out: &'a wgpu::Buffer,
        wm: u32,
        base: u32,
        space: u32,
    },
    #[cfg(target_os = "macos")]
    Textures {
        source: &'a wgpu::Texture,
        made: &'a wgpu::Texture,
        out: &'a wgpu::Texture,
    },
}

fn packed_shader() -> String {
    format!(
        "{}\n{}\n{}",
        include_str!("flashvsr/space.wgsl"),
        include_str!("fix_packed.wgsl"),
        include_str!("fix.wgsl")
    )
}

#[cfg(any(target_os = "macos", test))]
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
    let linear_fix = matches!(pictures, Pictures::Packed { space, .. } if *space != 0);
    let mut steps = vec![(0, 0, (b, a))];
    for level in 0..LEVELS {
        steps.push((1, 1 << level, (a, b)));
        steps.push((2, 1 << level, (b, a)));
    }
    if linear_fix {
        steps.push((4, 0, (a, b)));
        for level in 0..LEVELS {
            steps.push((1, 1 << level, (b, a)));
            steps.push((2, 1 << level, (a, b)));
        }
        steps.push((5, 0, (b, a)));
        for level in 0..LEVELS {
            steps.push((1, 1 << level, (a, b)));
            steps.push((2, 1 << level, (b, a)));
        }
        steps.push((6, 0, (a, b)));
    } else {
        steps.push((3, 0, (a, b)));
    }
    match pictures {
        Pictures::Packed {
            frames,
            made,
            out,
            wm,
            base,
            space,
        } => {
            let pipe = gpu.pipe("fix", packed_shader);
            for (stage, step, (low, lower)) in steps {
                let p = gpu.uniform(&[w, h, *wm, *base, *space, stage, step, pixels]);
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
        compiles(&super::packed_shader());
        compiles(&super::shader(include_str!("fix_textures.wgsl")));
        compiles(include_str!("fix_rest.wgsl"));
        compiles(include_str!("../surface_fill.wgsl"));
        compiles(include_str!("../interpolate/rest.wgsl"));
    }

    #[test]
    #[ignore]
    fn gpu_fix_packed_preserves_flat_colors_and_out_of_range_floats() {
        use super::{Pictures, run};
        use crate::compute::{Gpu, bytes, floats};

        let gpu = Gpu::start("fix packed test", 16 * 1024).unwrap();
        let (w, h) = (8u32, 8u32);
        let n = (w * h) as usize;
        let low_bytes = n * 3 * 4;
        let low_a = gpu.buffer(low_bytes);
        let low_b = gpu.buffer(low_bytes);
        let out = gpu.buffer(n * 4 * 4);
        let cases = [
            (0u32, [0.25f32, 0.5, 0.75], [0.35f32, 0.4, 0.65]),
            (1u32, [0.25, 0.5, 0.75], [0.4, 0.6, 0.8]),
            (2u32, [0.25, 0.5, 0.75], [0.4, 0.6, 0.8]),
            (3u32, [0.25, 0.5, 0.75], [0.4, 0.6, 0.8]),
            (1u32, [-0.25, 0.0, 4.0], [0.1, 0.1, 0.9]),
            (2u32, [-0.25, 1.0, 4.0], [0.1, 0.9, 0.9]),
            (3u32, [-0.25, 0.0, 1.0], [0.1, 0.1, 0.9]),
        ];
        for (space, src_px, made_px) in cases {
            let src_data: Vec<f32> = std::iter::repeat_n(src_px, n).flatten().collect();
            let made_data: Vec<f32> = std::iter::repeat_n(made_px, n).flatten().collect();
            let frames = gpu.upload(&bytes(&src_data));
            let made = gpu.upload(&bytes(&made_data));
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                let pics = Pictures::Packed {
                    frames: &frames,
                    made: &made,
                    out: &out,
                    wm: w,
                    base: 0,
                    space,
                };
                run(&gpu, &mut pass, &pics, (&low_a, &low_b), (w, h));
            }
            gpu.flush();
            let done = gpu.queue.submit([enc.finish()]);
            gpu.wait_for(done).unwrap();
            let got = floats(&gpu.read(&out, 0, (n * 4 * 4) as u64).unwrap());
            for px in got.as_chunks::<4>().0 {
                for c in 0..3 {
                    assert!(
                        px[c].is_finite() && (px[c] - src_px[c]).abs() < 1e-3,
                        "space={space} ch={c}: got {} expected {}",
                        px[c],
                        src_px[c]
                    );
                }
                assert_eq!(px[3], 1.0);
            }
        }
    }
}
