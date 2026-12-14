use std::sync::{Mutex, PoisonError};

use crate::error::{Error, Result};

mod gpu;
pub mod kernels;
pub mod ops;
pub mod taps;
#[cfg(feature = "dev-tools")]
pub(crate) mod verify;

pub use gpu::{Gpu, PendingPair, coop_disabled, floats, ref_math};

pub(crate) fn gpu_error(what: &str, e: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("{what} on the GPU: {e}"))
}

pub fn checked<T>(device: &wgpu::Device, what: &str, run: impl FnOnce() -> Result<T>) -> Result<T> {
    let scopes = [
        wgpu::ErrorFilter::OutOfMemory,
        wgpu::ErrorFilter::Validation,
        wgpu::ErrorFilter::Internal,
    ]
    .map(|f| device.push_error_scope(f));
    let out = run();
    let found: Vec<wgpu::Error> = scopes
        .into_iter()
        .rev()
        .filter_map(|scope| pollster::block_on(scope.pop()))
        .collect();
    if found
        .iter()
        .any(|e| matches!(e, wgpu::Error::OutOfMemory { .. }))
    {
        return Err(gpu_error(what, "not enough GPU memory"));
    }
    match found.into_iter().next() {
        Some(e) => Err(gpu_error(what, e)),
        None => out,
    }
}

pub fn pipeline(device: &wgpu::Device, label: &str, source: String) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    entry(device, label, None, (&module, "main"))
}

pub fn entry(
    device: &wgpu::Device,
    label: &str,
    layout: Option<&wgpu::PipelineLayout>,
    (module, entry): (&wgpu::ShaderModule, &str),
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout,
        module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

pub fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: usize,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (size.max(4) as u64).next_multiple_of(4),
        usage,
        mapped_at_creation: false,
    })
}

pub fn buffer_with(
    device: &wgpu::Device,
    label: &str,
    contents: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (contents.len().max(4) as u64).next_multiple_of(4),
        usage,
        mapped_at_creation: true,
    });
    if let Ok(mut mapped) = buffer.get_mapped_range_mut(..) {
        mapped.slice(..contents.len()).copy_from_slice(contents);
    }
    buffer.unmap();
    buffer
}

pub fn group(
    device: &wgpu::Device,
    pipeline: &wgpu::ComputePipeline,
    buffers: &[&wgpu::Buffer],
) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry> = buffers
        .iter()
        .enumerate()
        .map(|(i, b)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: b.as_entire_binding(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    })
}

pub fn bytes(v: &[f32]) -> Vec<u8> {
    let mut out = vec![0u8; v.len() * 4];
    for (f, d) in v.iter().zip(out.as_chunks_mut::<4>().0) {
        *d = f.to_le_bytes();
    }
    out
}

pub fn words(v: &[u32]) -> Vec<u8> {
    let mut out = vec![0u8; v.len() * 4];
    for (f, d) in v.iter().zip(out.as_chunks_mut::<4>().0) {
        *d = f.to_le_bytes();
    }
    out
}

pub(crate) fn half(v: f32) -> u16 {
    let b = v.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xff) as i32 - 112;
    let man = b & 0x7f_ffff;
    let (bits, rest, shift) = if exp >= 31 {
        return sign | 0x7c00;
    } else if exp > 0 {
        (((exp as u32) << 10) | (man >> 13), man & 0x1fff, 13)
    } else if exp > -11 {
        let m = man | 0x80_0000;
        let shift = (14 - exp) as u32;
        (m >> shift, m & ((1 << shift) - 1), shift)
    } else {
        return sign;
    };
    let middle = 1 << (shift - 1);
    let up = rest > middle || (rest == middle && bits & 1 == 1);
    sign | (bits + u32::from(up)) as u16
}

const SERIAL: usize = 1 << 16;
const PARALLEL_COPY_MIN: usize = 1 << 20;

struct SendWriteOnly<'a>(wgpu::WriteOnly<'a, [u8]>);

// SAFETY: `WriteOnly<[u8]>` has exclusive access to bytes (`u8: Send`).
unsafe impl Send for SendWriteOnly<'_> {}

pub(crate) fn copy_write_only(src: &[u8], mut dst: wgpu::WriteOnly<'_, [u8]>) {
    assert_eq!(src.len(), dst.len());
    if src.len() < PARALLEL_COPY_MIN {
        dst.copy_from_slice(src);
        return;
    }
    let parts = crate::pool::threads().max(1);
    if parts <= 1 {
        dst.copy_from_slice(src);
        return;
    }
    let each = src.len().div_ceil(parts).max(1);
    let mut slices = Vec::with_capacity(parts);
    let mut rest_src = src;
    let mut rest_dst = dst;
    while !rest_src.is_empty() {
        let take = each.min(rest_src.len());
        let (s, sr) = rest_src.split_at(take);
        let (d, dr) = rest_dst.split_at(take);
        slices.push(Mutex::new((s, SendWriteOnly(d))));
        rest_src = sr;
        rest_dst = dr;
    }
    crate::pool::run(slices.len(), &|i| {
        let mut part = slices[i].lock().unwrap_or_else(PoisonError::into_inner);
        let (from, to) = &mut *part;
        to.0.copy_from_slice(from);
    });
}

pub fn copy_bytes(src: &[u8], dst: &mut [u8]) {
    copy_write_only(src, wgpu::WriteOnly::from_mut(dst));
}

pub fn halves(v: &[f32]) -> Vec<u8> {
    let mut out = vec![0u8; v.len() * 2];
    let parts = if v.len() < SERIAL {
        1
    } else {
        crate::pool::threads()
    };
    let each = v.len().div_ceil(parts.max(1)).max(1);
    let slices: Vec<Mutex<(&[f32], &mut [u8])>> = v
        .chunks(each)
        .zip(out.chunks_mut(each * 2))
        .map(Mutex::new)
        .collect();
    crate::pool::run(slices.len(), &|i| {
        let mut part = slices[i].lock().unwrap_or_else(PoisonError::into_inner);
        let (src, dst) = &mut *part;
        for (f, d) in src.iter().zip(dst.as_chunks_mut::<2>().0) {
            *d = half(*f).to_le_bytes();
        }
    });
    drop(slices);
    out
}

pub fn from_halves(raw: &[u8]) -> Vec<f32> {
    raw.as_chunks::<2>()
        .0
        .iter()
        .map(|b| exr::prelude::f16::from_bits(u16::from_le_bytes(*b)).to_f32())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{PARALLEL_COPY_MIN, bytes, copy_bytes, from_halves, halves};

    #[test]
    fn half_roundtrip_fixed_values() {
        let vals = [
            0.0f32,
            -0.0,
            1.0,
            -2.5,
            65504.0,
            6.103_515_6e-5,
            5.960_464_5e-8,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        let raw = halves(&vals);
        let got = from_halves(&raw);
        assert_eq!(got, vals);
        assert_eq!(bytes(&[1.0f32, -2.0]), [0, 0, 128, 63, 0, 0, 0, 192]);
    }

    #[test]
    fn copy_bytes_handles_small_and_parallel_slices() {
        let small_src = [11u8, 22, 33, 44, 55, 66, 77];
        let mut small_dst = [0u8; 7];
        copy_bytes(&small_src, &mut small_dst);
        assert_eq!(small_dst, small_src);

        let n = PARALLEL_COPY_MIN + 17;
        let big_src: Vec<u8> = (0..n).map(|i| (i.wrapping_mul(31) & 0xff) as u8).collect();
        let mut big_dst = vec![0u8; n];
        copy_bytes(&big_src, &mut big_dst);
        assert_eq!(big_dst, big_src);
    }
}
