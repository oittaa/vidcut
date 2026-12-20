use vidcut_base::lru::ByBytes;
use vidcut_plan::place::Inking;
use vidcut_project::model::{ImageEdges, ImageSampling};

use super::super::{Gpu, begin};
use super::{
    BORDER_BLACK, Pass, REACH, Texture, Views, Worked, blurred_between, draw_step_in, flag,
    float_bytes, passes,
};
use crate::burn::{Imaged, Inked, Inks, Lettering};

const SOFT_STAGING_KEEP_BYTES: u64 = 4 << 20;

const SOFT_STAGING_SLOTS: usize = 4;

const LETTERS_BYTES: usize = 64 << 20;

const LETTERS_ENTRY_BYTES: usize = 1 << 10;

const SOFT_BATCH_BYTES: u64 = 64 << 20;

pub(super) struct Lettered {
    texture: Texture,
    at: (u32, u32),
    size: (u32, u32),
}

pub(super) type Letters = ByBytes<Vec<Lettering>, Option<Lettered>>;

#[derive(Default)]
pub(super) struct SoftScratch {
    back: Option<Texture>,
    out: Option<Texture>,
    sharp: Option<Texture>,
    pair: Option<[Texture; 2]>,
    colored: Option<Texture>,
    staging: Vec<wgpu::Buffer>,
    staging_next: usize,
    upload: Vec<u8>,
}

impl SoftScratch {
    pub(super) fn reset(&mut self) {
        self.staging_next = 0;
    }

    fn reuse_texture<'a>(
        slot: &'a mut Option<Texture>,
        gpu: &Gpu,
        min_size: (u32, u32),
    ) -> &'a Texture {
        if slot
            .as_ref()
            .is_none_or(|t| t.texture.width() < min_size.0 || t.texture.height() < min_size.1)
        {
            *slot = Some(Texture::new(gpu, min_size));
        }
        slot.as_ref().expect("made above")
    }

    fn reuse_pair<'a>(
        slot: &'a mut Option<[Texture; 2]>,
        gpu: &Gpu,
        min_size: (u32, u32),
    ) -> &'a [Texture; 2] {
        if slot
            .as_ref()
            .is_none_or(|p| p[0].texture.width() < min_size.0 || p[0].texture.height() < min_size.1)
        {
            *slot = Some([Texture::new(gpu, min_size), Texture::new(gpu, min_size)]);
        }
        slot.as_ref().expect("made above")
    }
}

pub(super) fn write_rgba_bytes(src: &[[f32; 4]], dst: &mut [u8]) {
    #[cfg(target_endian = "little")]
    {
        // SAFETY: `[f32; 4]` has no padding and matches little-endian byte order.
        let bytes = unsafe {
            std::slice::from_raw_parts(src.as_ptr().cast::<u8>(), std::mem::size_of_val(src))
        };
        dst[..bytes.len()].copy_from_slice(bytes);
    }
    #[cfg(not(target_endian = "little"))]
    {
        for (chunk, px) in dst.chunks_exact_mut(16).zip(src) {
            for (c, v) in chunk.chunks_exact_mut(4).zip(px) {
                c.copy_from_slice(&v.to_le_bytes());
            }
        }
    }
}

fn uploaded(gpu: &Gpu, texture: &Texture, inked: &Inked, scratch: &mut Vec<u8>) {
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(inked.width * 16),
        rows_per_image: Some(inked.height),
    };
    let extent = wgpu::Extent3d {
        width: inked.width,
        height: inked.height,
        depth_or_array_layers: 1,
    };
    #[cfg(target_endian = "little")]
    {
        let _ = scratch;
        // SAFETY: `[f32; 4]` has no padding and matches little-endian byte order.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                inked.rgba.as_ptr().cast::<u8>(),
                std::mem::size_of_val(inked.rgba.as_slice()),
            )
        };
        gpu.queue
            .write_texture(texture.texture.as_image_copy(), bytes, layout, extent);
    }
    #[cfg(not(target_endian = "little"))]
    {
        scratch.resize(inked.rgba.len() * 16, 0);
        write_rgba_bytes(&inked.rgba, scratch);
        gpu.queue
            .write_texture(texture.texture.as_image_copy(), scratch, layout, extent);
    }
}

fn lettered(gpu: &Gpu, inked: Inked, scratch: &mut Vec<u8>) -> Lettered {
    let texture = Texture::new(gpu, (inked.width, inked.height));
    uploaded(gpu, &texture, &inked, scratch);
    Lettered {
        texture,
        at: (inked.left, inked.top),
        size: (inked.width, inked.height),
    }
}

fn row_bytes(width: u32) -> u32 {
    (width * 16).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

fn layer_bytes(b: &[u32; 4]) -> u64 {
    u64::from(row_bytes(b[2] - b[0])) * u64::from(b[3] - b[1])
}

fn batched(boxes: &[[u32; 4]]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let mut held = 0;
    for (k, b) in boxes.iter().enumerate() {
        let more = layer_bytes(b);
        match out.last_mut() {
            Some(last) if held + more <= SOFT_BATCH_BYTES => {
                last.end = k + 1;
                held += more;
            }
            _ => {
                out.push(k..k + 1);
                held = more;
            }
        }
    }
    out
}

fn pack_layers(
    drawn: &mut dyn Iterator<Item = Inked>,
    count: usize,
    mut write_row: impl FnMut(usize, &[[f32; 4]]),
) -> Vec<Inked> {
    let mut layers: Vec<Inked> = Vec::with_capacity(count);
    let mut at = 0;
    for mut layer in drawn.take(count) {
        let row = row_bytes(layer.width) as usize;
        let wide = layer.width.max(1) as usize;
        for (j, line) in layer.rgba.chunks(wide).enumerate() {
            write_row(at + j * row, line);
        }
        at += row * layer.height as usize;
        layer.rgba = Vec::new();
        layers.push(layer);
    }
    layers
}

fn write_rgba_view(src: &[[f32; 4]], dst: &mut wgpu::BufferViewMut, at: usize) {
    #[cfg(target_endian = "little")]
    {
        // SAFETY: `[f32; 4]` has no padding and matches little-endian byte order.
        let bytes = unsafe {
            std::slice::from_raw_parts(src.as_ptr().cast::<u8>(), std::mem::size_of_val(src))
        };
        dst.slice(at..at + bytes.len()).copy_from_slice(bytes);
    }
    #[cfg(not(target_endian = "little"))]
    {
        let mut row = vec![0u8; src.len() * 16];
        write_rgba_bytes(src, &mut row);
        dst.slice(at..at + row.len()).copy_from_slice(&row);
    }
}

fn staged(
    gpu: &Gpu,
    soft: &mut SoftScratch,
    drawn: &mut dyn Iterator<Item = Inked>,
    boxes: &[[u32; 4]],
    reuse: bool,
) -> (wgpu::Buffer, Vec<Inked>) {
    let size = boxes.iter().map(layer_bytes).sum::<u64>().max(16);
    if reuse && size <= SOFT_STAGING_KEEP_BYTES && soft.staging_next < SOFT_STAGING_SLOTS {
        let idx = soft.staging_next;
        soft.staging_next += 1;
        if idx == soft.staging.len() || soft.staging[idx].size() < size {
            let cap = size
                .max(1024)
                .next_power_of_two()
                .min(SOFT_STAGING_KEEP_BYTES);
            let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("vidcut layers"),
                size: cap,
                usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            if idx == soft.staging.len() {
                soft.staging.push(buf);
            } else {
                soft.staging[idx] = buf;
            }
        }
        soft.upload.resize(size as usize, 0);
        let dst = &mut soft.upload[..size as usize];
        let layers = pack_layers(drawn, boxes.len(), |at, line| {
            write_rgba_bytes(line, &mut dst[at..at + line.len() * 16]);
        });
        let buf = soft.staging[idx].clone();
        gpu.queue
            .write_buffer(&buf, 0, &soft.upload[..size as usize]);
        return (buf, layers);
    }
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vidcut layers"),
        size,
        usage: wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: true,
    });
    let mut layers = Vec::new();
    if let Ok(mut range) = buffer.get_mapped_range_mut(..) {
        layers = pack_layers(drawn, boxes.len(), |at, line| {
            write_rgba_view(line, &mut range, at);
        });
    }
    buffer.unmap();
    (buffer, layers)
}

fn image_codes(i: Imaged) -> [f64; 2] {
    let edges = match i.edges {
        ImageEdges::Black => 0.0,
        ImageEdges::Wrap => 1.0,
        ImageEdges::Duplicate => 2.0,
    };
    let sampling = match i.sampling {
        ImageSampling::None => 0.0,
        ImageSampling::Pixel => 1.0,
        ImageSampling::Area => 2.0,
    };
    [edges, sampling]
}

pub(super) fn image_fill_bytes(image: Imaged, unmasked: bool, within: [u32; 4]) -> Vec<u8> {
    let [edges, sampling] = image_codes(image);
    let mut bytes = float_bytes(&[edges, sampling, flag(unmasked), 0.0]);
    bytes.extend(within.iter().flat_map(|v| v.to_le_bytes()));
    bytes
}

pub(super) fn soft_over_bytes(gain: f64, blend: f64, unmasked: bool, at: [u32; 4]) -> Vec<u8> {
    let mut bytes = float_bytes(&[gain, blend, flag(unmasked), 0.0]);
    bytes.extend(at.iter().flat_map(|v| v.to_le_bytes()));
    bytes
}

struct SoftOutput {
    back: Option<Texture>,
    at: (u32, u32),
    size: (u32, u32),
}

fn soft_composite_into(
    gpu: &Gpu,
    soft: &mut SoftScratch,
    inks: Inks,
    pictures: &[Option<&Texture>],
    target: Option<&Texture>,
    encoder: &mut wgpu::CommandEncoder,
) -> Option<SoftOutput> {
    let all = inks.bounds()?;
    let size = (all[2] - all[0], all[3] - all[1]);
    let owned_back = target.is_none().then(|| Texture::new(gpu, size));
    let largest = inks.largest();
    let boxes: Vec<[u32; 4]> = inks.boxes().collect();
    let batches = batched(&boxes);
    let single_batch = batches.len() == 1;
    let imaged = inks.imaged();
    let mut drawn = inks.drawn();
    for (b, batch) in batches.iter().enumerate() {
        let (buffer, layers) = staged(gpu, soft, &mut drawn, &boxes[batch.clone()], single_batch);
        let out = SoftScratch::reuse_texture(&mut soft.out, gpu, size);
        let sharp = SoftScratch::reuse_texture(&mut soft.sharp, gpu, largest);
        let pair = SoftScratch::reuse_pair(&mut soft.pair, gpu, largest);
        let colored = imaged.then(|| SoftScratch::reuse_texture(&mut soft.colored, gpu, largest));
        let back = target.or(owned_back.as_ref()).expect("target or owned");
        if b == 0 {
            drop(begin(encoder, &back.view, Some(wgpu::Color::TRANSPARENT)));
        }
        let mut offset = 0_u64;
        for inked in layers {
            let region = wgpu::Extent3d {
                width: inked.width,
                height: inked.height,
                depth_or_array_layers: 1,
            };
            let row = row_bytes(inked.width);
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(inked.height),
                    },
                },
                sharp.texture.as_image_copy(),
                region,
            );
            offset += u64::from(row) * u64::from(inked.height);
            let [across, down, gain, blend] = inked.soft;
            let unmasked =
                inked.image.is_some_and(|(_, i)| !i.soft_fill) && (across > 0.0 || down > 0.0);
            let start = match (inked.image, colored) {
                (Some((k, image)), Some(colored)) => {
                    let Some(picture) = pictures.get(k).copied().flatten() else {
                        continue;
                    };
                    let within = [0, 0, inked.width, inked.height];
                    let bytes = image_fill_bytes(image, unmasked, within);
                    let views = Views {
                        source: &sharp.view,
                        start: &sharp.view,
                        second: &picture.view,
                        mask: &picture.view,
                        cells: None,
                    };
                    let step = (&gpu.blur().image_fill, &bytes[..]);
                    draw_step_in(gpu, step, views, (&colored.view, Some(within)), encoder);
                    colored
                }
                _ => sharp,
            };
            let ways: Vec<(Pass, bool)> = (passes([across; 4]).into_iter())
                .map(|p| (p, false))
                .chain(passes([down; 4]).into_iter().map(|p| (p, true)))
                .collect();
            let at = [
                inked.left - all[0],
                inked.top - all[1],
                inked.width,
                inked.height,
            ];
            let blur_in = if unmasked { sharp } else { start };
            let blurred = match ways.is_empty() {
                true => blur_in,
                false => {
                    drop(begin(
                        encoder,
                        &pair[0].view,
                        Some(wgpu::Color::TRANSPARENT),
                    ));
                    encoder.copy_texture_to_texture(
                        blur_in.texture.as_image_copy(),
                        pair[0].texture.as_image_copy(),
                        region,
                    );
                    let none = ([0.0; 4], [0.0; 4]);
                    let between = (&pair[0], &pair[1]);
                    blurred_between(gpu, (&ways, BORDER_BLACK), none, between, encoder)
                }
            };
            let bytes = soft_over_bytes(gain, blend, unmasked, at);
            let views = Views {
                source: &blurred.view,
                start: &start.view,
                second: &back.view,
                mask: if unmasked { &sharp.view } else { &back.view },
                cells: None,
            };
            let step = (&gpu.blur().soft_over, &bytes[..]);
            draw_step_in(gpu, step, views, (&out.view, Some(at)), encoder);
            let corner = wgpu::Origin3d {
                x: at[0],
                y: at[1],
                z: 0,
            };
            let spot = |texture| wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: corner,
                aspect: wgpu::TextureAspect::All,
            };
            encoder.copy_texture_to_texture(spot(&out.texture), spot(&back.texture), region);
        }
        if !single_batch && b + 1 < batches.len() {
            let fresh = gpu.device.create_command_encoder(&Default::default());
            let done = std::mem::replace(encoder, fresh);
            gpu.submit([done.finish()]);
        }
    }
    Some(SoftOutput {
        back: owned_back,
        at: (all[0], all[1]),
        size,
    })
}

fn softened(
    gpu: &Gpu,
    soft: &mut SoftScratch,
    inks: Inks,
    pictures: &[Option<&Texture>],
    encoder: &mut wgpu::CommandEncoder,
) -> Option<Lettered> {
    if inks.sharp() {
        return inks
            .drawn()
            .next()
            .map(|inked| lettered(gpu, inked, &mut soft.upload));
    }
    let out = soft_composite_into(gpu, soft, inks, pictures, None, encoder)?;
    Some(Lettered {
        texture: out.back.expect("owned"),
        at: out.at,
        size: out.size,
    })
}

fn copy_lettered_into(
    src: &Texture,
    at: (u32, u32),
    size: (u32, u32),
    to: &Texture,
    encoder: &mut wgpu::CommandEncoder,
) {
    encoder.copy_texture_to_texture(
        src.texture.as_image_copy(),
        wgpu::TexelCopyTextureInfo {
            texture: &to.texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: at.0,
                y: at.1,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
    );
}

fn lettered_into(made: &Lettered, to: &Texture, encoder: &mut wgpu::CommandEncoder) {
    copy_lettered_into(&made.texture, made.at, made.size, to, encoder);
}

pub(super) fn letters_into(
    gpu: &Gpu,
    worked: &mut Worked,
    (inking, to, pictures): (&Inking, &Texture, &[Option<&Texture>]),
    encoder: &mut wgpu::CommandEncoder,
) {
    drop(begin(encoder, &to.view, Some(wgpu::Color::TRANSPARENT)));
    let size = to.texture.size();
    let key: Vec<Lettering> = (inking.elements.iter())
        .map(|e| Lettering::of(&inking.text, e, (size.width, size.height)))
        .collect();
    if key.iter().any(Lettering::imaged) {
        let Some(inks) = crate::burn::inked(&worked.fonts, &key, REACH, worked.gpu_decoding())
        else {
            return;
        };
        if inks.sharp() {
            if let Some(made) = inks
                .drawn()
                .next()
                .map(|inked| lettered(gpu, inked, &mut worked.soft.upload))
            {
                lettered_into(&made, to, encoder);
            }
            return;
        }
        let Some(all) = inks.bounds() else {
            return;
        };
        let bounds_size = (all[2] - all[0], all[3] - all[1]);
        let back = worked.soft.back.take();
        let back = match back {
            Some(t)
                if t.texture.width() >= bounds_size.0 && t.texture.height() >= bounds_size.1 =>
            {
                t
            }
            _ => Texture::new(gpu, bounds_size),
        };
        let done = soft_composite_into(gpu, &mut worked.soft, inks, pictures, Some(&back), encoder);
        if let Some(out) = done {
            copy_lettered_into(&back, out.at, out.size, to, encoder);
        }
        worked.soft.back = Some(back);
        return;
    }
    if !worked.letters.contains(&key) {
        let made = crate::burn::inked(&worked.fonts, &key, REACH, worked.gpu_decoding())
            .and_then(|inks| softened(gpu, &mut worked.soft, inks, &[], encoder));
        let pixels = made.as_ref().map_or(0, |m| {
            let s = m.texture.texture.size();
            (s.width * s.height) as usize
        });
        worked
            .letters
            .insert(key.clone(), made, pixels * 16 + LETTERS_ENTRY_BYTES);
        worked.letters.fit(LETTERS_BYTES);
    }
    if let Some(Some(made)) = worked.letters.get(&key) {
        lettered_into(made, to, encoder);
    }
}
