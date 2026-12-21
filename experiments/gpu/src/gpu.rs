use crc32fast::Hasher;
use pollster::block_on;
use serde_json::{Value, json};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use wgpu::BufferUsages as Usage;

pub const CHUNK: u32 = 8 << 20;
pub const BLOCK: u32 = 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    lost: Arc<AtomicBool>,
    pub bytes: AtomicU64,
    pub dispatches: AtomicU64,
}

fn supported(info: &wgpu::AdapterInfo) -> bool {
    info.backend == wgpu::Backend::Vulkan
        && info.device_type == wgpu::DeviceType::IntegratedGpu
        && info.vendor == 0x1002
        && info.device == 0x1586
        && info.name.contains("Radeon 8060S")
        && info.driver == "radv"
}

impl Gpu {
    pub fn open() -> io::Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN))
            .into_iter()
            .find(|a| supported(&a.get_info()))
            .ok_or_else(|| io::Error::other("no Vulkan Radeon 8060S (RADV); inconclusive"))?;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map_err(io::Error::other)?;
        let lost = Arc::new(AtomicBool::new(false));
        let signal = Arc::clone(&lost);
        device.set_device_lost_callback(move |reason, message| {
            signal.store(true, Ordering::SeqCst);
            eprintln!("GPU device lost ({reason:?}): {message}");
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("crc.wgsl"));
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("IEEE CRC32"),
            layout: None,
            module: &module,
            entry_point: Some("crc32"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("block_bytes", f64::from(BLOCK))],
                ..wgpu::PipelineCompilationOptions::default()
            },
            cache: None,
        });
        Ok(Self {
            device,
            queue,
            pipeline,
            lost,
            bytes: AtomicU64::new(0),
            dispatches: AtomicU64::new(0),
        })
    }

    pub fn adapter(&self) -> Value {
        let info = self.device.adapter_info();
        json!({
            "name": info.name, "vendor": info.vendor, "device": info.device,
            "pci": info.device_pci_bus_id, "type": format!("{:?}", info.device_type),
            "backend": format!("{:?}", info.backend),
            "driver": info.driver, "driver_info": info.driver_info,
        })
    }

    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }

    pub fn inject_loss(&self) -> io::Result<()> {
        self.device.destroy();
        self.device
            .poll(wgpu::PollType::Poll)
            .map_err(io::Error::other)?;
        if !self.lost() {
            return Err(io::Error::other("missing device loss callback"));
        }
        Ok(())
    }
}

// Readers share only the device, queue and immutable pipeline. Each owns one
// in-flight chunk and waits for its own readback before reusing any buffer.
pub struct Worker<'a> {
    gpu: &'a Gpu,
    input: wgpu::Buffer,
    length: wgpu::Buffer,
    output: wgpu::Buffer,
    staging: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl<'a> Worker<'a> {
    pub fn new(gpu: &'a Gpu) -> Self {
        let buffer = |size: u32, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(size),
                usage,
                mapped_at_creation: false,
            })
        };
        let result_bytes = CHUNK.div_ceil(BLOCK) * 4;
        let input = buffer(CHUNK, Usage::STORAGE | Usage::COPY_DST);
        let length = buffer(4, Usage::UNIFORM | Usage::COPY_DST);
        let output = buffer(result_bytes, Usage::STORAGE | Usage::COPY_SRC);
        let staging = buffer(result_bytes, Usage::MAP_READ | Usage::COPY_DST);
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &gpu.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: length.as_entire_binding(),
                },
            ],
        });
        Self {
            gpu,
            input,
            length,
            output,
            staging,
            group,
        }
    }

    pub fn append(&mut self, padded: &[u8], len: u32, file: &mut Hasher) -> io::Result<()> {
        let gpu = self.gpu;
        let blocks = len.div_ceil(BLOCK);
        let size = u64::from(blocks) * 4;
        gpu.queue.write_buffer(&self.input, 0, padded);
        gpu.queue.write_buffer(&self.length, 0, &len.to_le_bytes());
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&gpu.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.dispatch_workgroups(blocks.div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&self.output, 0, &self.staging, 0, size);
        let submission_index = gpu.queue.submit([encoder.finish()]);
        let slice = self.staging.slice(..size);
        let (send, receive) = mpsc::sync_channel(1);
        slice.map_async(wgpu::MapMode::Read, move |status| {
            if send.send(status).is_err() {
                eprintln!("GPU readback receiver closed");
            }
        });
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index,
                timeout: Some(TIMEOUT),
            })
            .map_err(io::Error::other)?;
        receive
            .recv_timeout(TIMEOUT)
            .map_err(io::Error::other)?
            .map_err(io::Error::other)?;
        {
            let mapped = slice.get_mapped_range().map_err(io::Error::other)?;
            for (i, &word) in (0..blocks).zip(mapped.as_chunks::<4>().0) {
                let bytes = BLOCK.min(len - i * BLOCK);
                file.combine(&Hasher::new_with_initial_len(
                    u32::from_le_bytes(word),
                    u64::from(bytes),
                ));
            }
        }
        self.staging.unmap();
        gpu.bytes.fetch_add(u64::from(len), Ordering::SeqCst);
        gpu.dispatches.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}
