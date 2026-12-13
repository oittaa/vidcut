use std::sync::Arc;

use super::held::{self, Depth, Held, RGB48};
use super::params::chroma_site;
use super::{Gpu, Slot};
use crate::ffmpeg::{format, frame};
use crate::player::{Layout, Picture};
use vidcut_project::model::TimelineSpace;

pub(super) fn pipeline(device: &wgpu::Device) -> wgpu::ComputePipeline {
    crate::compute::pipeline(
        device,
        "vidcut reshape",
        concat!(include_str!("transfer.wgsl"), include_str!("reshape.wgsl")).into(),
    )
}

#[derive(Default)]
pub(crate) struct Reshaper {
    slot: Slot,
}

fn source_of(f: &frame::Video) -> Option<(Layout, f32)> {
    match crate::hw::sw_format(f) {
        format::Pixel::P010LE => Some((Layout::P010, 65535.0 / 64.0 / 1023.0)),
        format::Pixel::YUV420P10LE => Some((Layout::Yuv420p10, 65535.0 / 1023.0)),
        _ => None,
    }
}

impl Reshaper {
    pub(crate) fn takes(gpu: &Gpu, f: &frame::Video) -> bool {
        gpu.can.wide && source_of(f).is_some()
    }

    pub(crate) fn reshaped(
        &mut self,
        gpu: &Gpu,
        f: &frame::Video,
        reshaping: &[f32],
    ) -> Result<frame::Video, String> {
        let (layout, scale) = source_of(f).ok_or("pictures of this layout")?;
        crate::cuda::share::wait_for(f).map_err(|e| e.to_string())?;
        let frame = crate::export::video::frame_ref(f).map_err(|e| e.to_string())?;
        let picture = Arc::new(Picture::new(frame, 0, None, None));
        let (w, h) = (f.width(), f.height());
        let device = &gpu.device;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("vidcut reshape"),
        });
        #[cfg(any(target_os = "linux", windows))]
        {
            self.slot.computes = true;
        }
        self.slot.upload(gpu, &picture, &mut encoder);
        if !self.slot.last_shared && self.slot.written.is_none() {
            return Err("the picture didn't come to the GPU".into());
        }
        let planes = self
            .slot
            .planes
            .as_ref()
            .ok_or("no planes for the picture")?;
        let (y, u) = match self.slot.views.take() {
            Some((y, u, _)) => (y, u),
            None => (planes.y_view.clone(), planes.u_view.clone()),
        };
        let [across, down] = chroma_site(f, (2, 2)).map(|v| v as f32);
        let source: Vec<u8> = [w, h]
            .into_iter()
            .chain(
                [
                    across,
                    down,
                    scale,
                    f32::from(u8::from(layout == Layout::P010)),
                ]
                .map(f32::to_bits),
            )
            .flat_map(u32::to_le_bytes)
            .collect();
        let pairs = (w * h).div_ceil(2);
        let rgb = super::checked(device, || {
            let source = crate::compute::buffer_with(
                device,
                "vidcut reshape source",
                &source,
                wgpu::BufferUsages::UNIFORM,
            );
            let reshaping = crate::compute::buffer_with(
                device,
                "vidcut reshape curves",
                &crate::compute::bytes(reshaping),
                wgpu::BufferUsages::STORAGE,
            );
            let rgb = crate::compute::buffer(
                device,
                "vidcut held picture",
                pairs as usize * 2 * RGB48,
                wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
            );
            let pipeline = gpu.reshape.get_or_init(|| pipeline(device));
            let view = |binding, view| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            };
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vidcut reshape"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: source.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: reshaping.as_entire_binding(),
                    },
                    view(2, &y),
                    view(3, &u),
                    view(4, &planes.v_view),
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: rgb.as_entire_binding(),
                    },
                ],
            });
            let groups = pairs.div_ceil(256);
            let wide = groups.clamp(1, 65535);
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(wide, groups.div_ceil(wide), 1);
            drop(pass);
            rgb
        })?;
        let acquired = self.slot.acquired.take();
        let released = self.slot.released.take();
        gpu.submit(
            acquired
                .into_iter()
                .chain([encoder.finish()])
                .chain(released),
        );
        self.slot.submitted(gpu);
        let held = Held::new(rgb, (&gpu.device, &gpu.queue), gpu.id);
        held::picture_like(held, f, (Depth::Sixteen, TimelineSpace::Pq)).map_err(|e| e.to_string())
    }
}
