use std::marker::PhantomData;
use std::ops::Range;

use bytemuck::Pod;
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;

#[derive(Clone)]
pub(in crate::panels::timeline) struct Gpu {
    pub(in crate::panels::timeline) device: wgpu::Device,
    pub(in crate::panels::timeline) queue: wgpu::Queue,
}

impl Gpu {
    pub(in crate::panels::timeline) fn of(render: &RenderState) -> Self {
        Self {
            device: render.device.clone(),
            queue: render.queue.clone(),
        }
    }

    pub(in crate::panels::timeline) fn copy(
        &self,
        from: &wgpu::Buffer,
        to: &wgpu::Buffer,
        bytes: u64,
    ) {
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(from, 0, to, 0, bytes);
        self.queue.submit([encoder.finish()]);
    }
}

pub(in crate::panels::timeline) struct Store<T> {
    label: &'static str,
    buffer: wgpu::Buffer,
    made: u64,
    of: PhantomData<T>,
}

const LEAST: u64 = 256;

fn buffer(gpu: &Gpu, label: &'static str, size: u64) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

impl<T: Pod> Store<T> {
    pub(in crate::panels::timeline) fn new(gpu: &Gpu, label: &'static str) -> Self {
        Self {
            label,
            buffer: buffer(gpu, label, LEAST),
            made: 0,
            of: PhantomData,
        }
    }

    pub(in crate::panels::timeline) fn made(&self) -> u64 {
        self.made
    }

    pub(in crate::panels::timeline) fn holds(&self, count: usize) -> bool {
        (count * size_of::<T>()) as u64 <= self.buffer.size()
    }

    pub(in crate::panels::timeline) fn capacity(&self) -> u64 {
        match self.made {
            0 => 0,
            _ => self.buffer.size(),
        }
    }

    pub(in crate::panels::timeline) fn binding(&self) -> wgpu::BindingResource<'_> {
        self.buffer.as_entire_binding()
    }

    pub(in crate::panels::timeline) fn write(
        &mut self,
        gpu: &Gpu,
        all: &[T],
        changed: Range<usize>,
    ) {
        let bytes: &[u8] = bytemuck::cast_slice(all);
        let size = size_of::<T>();
        if bytes.len() as u64 > self.buffer.size() {
            let room = (bytes.len() as u64).next_power_of_two();
            let most = gpu.device.limits().max_storage_buffer_binding_size;
            self.buffer = buffer(gpu, self.label, room.min(most).max(bytes.len() as u64));
            self.made += 1;
            gpu.queue.write_buffer(&self.buffer, 0, bytes);
            return;
        }
        if !changed.is_empty() {
            let part = changed.start * size..changed.end * size;
            (gpu.queue).write_buffer(&self.buffer, part.start as u64, &bytes[part]);
        }
    }

    pub(in crate::panels::timeline) fn write_bytes(&self, gpu: &Gpu, at: u64, bytes: &[u8]) {
        gpu.queue.write_buffer(&self.buffer, at, bytes);
    }

    pub(in crate::panels::timeline) fn grow(&mut self, gpu: &Gpu, size: u64) {
        let wider = buffer(gpu, self.label, size);
        if self.made > 0 {
            gpu.copy(&self.buffer, &wider, self.buffer.size());
        }
        self.buffer = wider;
        self.made += 1;
    }
}

pub(in crate::panels::timeline) struct Sheet {
    pub(in crate::panels::timeline) buffer: wgpu::Buffer,
    pub(in crate::panels::timeline) bound: Option<([u64; 2], wgpu::BindGroup)>,
}

pub(in crate::panels::timeline) struct Sheets<T> {
    label: &'static str,
    usage: wgpu::BufferUsages,
    each: usize,
    rows: Vec<T>,
    sent: usize,
    pub(in crate::panels::timeline) sheets: Vec<Sheet>,
}

impl<T: Pod> Sheets<T> {
    pub(in crate::panels::timeline) fn new(
        label: &'static str,
        usage: wgpu::BufferUsages,
        each: usize,
    ) -> Self {
        Self {
            label,
            usage,
            each,
            rows: Vec::new(),
            sent: 0,
            sheets: Vec::new(),
        }
    }

    pub(in crate::panels::timeline) fn begin(&mut self) {
        self.rows.clear();
        self.sent = 0;
    }

    pub(in crate::panels::timeline) fn room(&self) -> usize {
        self.each - self.rows.len() % self.each
    }

    pub(in crate::panels::timeline) fn add(&mut self, gpu: &Gpu, rows: &[T]) -> (usize, usize) {
        let at = self.rows.len();
        let sheet = at / self.each;
        if sheet == self.sheets.len() {
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size: (self.each * size_of::<T>()) as u64,
                usage: self.usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.sheets.push(Sheet {
                buffer,
                bound: None,
            });
        }
        self.rows.extend_from_slice(rows);
        (sheet, at % self.each)
    }

    pub(in crate::panels::timeline) fn send(&mut self, gpu: &Gpu) {
        while self.sent < self.rows.len() {
            let sheet = self.sent / self.each;
            let first = sheet * self.each;
            let to = (first + self.each).min(self.rows.len());
            let at = ((self.sent - first) * size_of::<T>()) as u64;
            let rows = bytemuck::cast_slice(&self.rows[self.sent..to]);
            (gpu.queue).write_buffer(&self.sheets[sheet].buffer, at, rows);
            self.sent = to;
        }
    }
}
