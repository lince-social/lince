use super::{COUNT, PixelMap, WEIGHTS, render::Scene};
use futures_lite::future::block_on;
use std::sync::Arc;
use wgpu::{Buffer, BufferUsages as Use};

pub(super) struct Device {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    scene: Buffer,
    noise: Buffer,
    seed: Option<u32>,
    pixels: Buffer,
    input: Buffer,
    uploaded: Option<std::sync::Weak<[u32]>>,
    bindings: Option<wgpu::BindGroup>,
    download: Buffer,
}
fn buffer(device: &wgpu::Device, size: u64, usage: Use) -> Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Iridescence"),
        size,
        usage,
        mapped_at_creation: false,
    })
}
impl Device {
    pub fn open() -> Option<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .ok()?;
        if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            return None;
        }
        let (device, queue) = block_on(adapter.request_device(&Default::default())).ok()?;
        let mut shader = format!("const WAVE_COUNT = {COUNT}u;\nconst MAX_COLORS = 8u;\n");
        for (i, w) in WEIGHTS.iter().enumerate() {
            shader.push_str(&format!("const K_{} = {i}u;\n", w.key.to_uppercase()));
        }
        shader.push_str(include_str!("paint.wgsl"));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Iridescence"),
            source: wgpu::ShaderSource::Wgsl(shader.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Iridescence"),
            layout: None,
            module: &module,
            entry_point: Some("paint"),
            compilation_options: Default::default(),
            cache: None,
        });
        let storage = Use::STORAGE | Use::COPY_DST;
        let scene = buffer(&device, 4096, storage);
        let noise = buffer(&device, 65536 * 4, storage);
        let pixels = buffer(&device, 65536, Use::STORAGE | Use::COPY_SRC);
        let input = buffer(&device, 4, storage);
        let download = buffer(&device, 65536, Use::MAP_READ | Use::COPY_DST);
        Some(Self {
            device,
            queue,
            pipeline,
            scene,
            noise,
            seed: None,
            pixels,
            input,
            uploaded: None,
            bindings: None,
            download,
        })
    }
    pub fn render(&mut self, s: &Scene, map: &PixelMap) -> Option<Arc<[u8]>> {
        let count = map.count() as u32;
        let bytes = 4 * u64::from(count);
        let d = &self.device;
        if self.pixels.size() < bytes {
            self.bindings = None;
            let size = bytes.next_power_of_two();
            self.pixels = buffer(d, size, Use::STORAGE | Use::COPY_SRC);
            self.download = buffer(d, size, Use::MAP_READ | Use::COPY_DST);
        }
        if let PixelMap::Surface(points) | PixelMap::Pair(_, points) = map
            && self
                .uploaded
                .as_ref()
                .is_none_or(|uv| !std::ptr::eq(uv.as_ptr(), Arc::as_ptr(points)))
        {
            self.uploaded = Some(Arc::downgrade(points));
            let bytes = 4 * points.len() as u64;
            if self.input.size() < bytes {
                self.bindings = None;
                self.input = buffer(d, bytes.next_power_of_two(), Use::STORAGE | Use::COPY_DST)
            }
            self.queue
                .write_buffer(&self.input, 0, bytemuck::cast_slice(points.as_ref()));
        }
        self.queue
            .write_buffer(&self.scene, 0, bytemuck::cast_slice(&s.packed(map)));
        if self.seed != Some(s.seed) {
            self.queue
                .write_buffer(&self.noise, 0, bytemuck::cast_slice(s.knots.as_ref()));
            self.seed = Some(s.seed);
        }
        let group = self.bindings.get_or_insert_with(|| {
            let entries = [&self.scene, &self.noise, &self.input, &self.pixels]
                .into_iter()
                .enumerate()
                .map(|(i, b)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: b.as_entire_binding(),
                })
                .collect::<Vec<_>>();
            d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &entries,
            })
        });
        let mut encoder = d.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &*group, &[]);
            pass.dispatch_workgroups(count.div_ceil(64).min(1024), count.div_ceil(65536), 1);
        }
        encoder.copy_buffer_to_buffer(&self.pixels, 0, &self.download, 0, bytes);
        self.queue.submit([encoder.finish()]);
        let slice = self.download.slice(..bytes);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        d.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(std::time::Duration::from_secs(10)),
        })
        .ok()?;
        rx.try_recv().ok()?.ok()?;
        let data = Arc::from(&*slice.get_mapped_range().ok()?);
        self.download.unmap();
        Some(data)
    }
}
