//! The CRT on the application's own wgpu device: [`GpuContext`] runs the kernels of `kernel.rs` on
//! it, [`GpuFrame`] holds the monitor's frame there, and [`CrtPass`] runs the kernels on that frame
//! and draws their picture (a buffer of the device) into a texture, without any readback.

use crate::params::{CrtParams, Warp, SRC_HEIGHT, SRC_WIDTH};
use cubecl::wgpu::wgpu;
use image::RgbImage;

type Server = cubecl::wgpu::WgpuServer<cubecl::wgpu::AutoCompiler>;

/// CubeCL running on the application's own wgpu device: the kernel's picture is a buffer of that
/// device, which a render pass of the application then reads.
#[derive(Clone)]
pub struct GpuContext {
    client: cubecl::client::Client,
}

impl GpuContext {
    /// Fails (with a message) when the device cannot run compute shaders (a WebGL page).
    pub fn new(
        instance: &wgpu::Instance,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<Self, String> {
        use cubecl_runtime::runtime::Runtime;
        if !adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
        {
            return Err("this GPU cannot run compute shaders".into());
        }
        let setup = cubecl::wgpu::WgpuSetup {
            instance: instance.clone(),
            backend: adapter.get_info().backend,
            adapter: adapter.clone(),
            device: device.clone(),
            queue: queue.clone(),
        };
        let cube = cubecl::wgpu::try_init_device(setup, cubecl::wgpu::RuntimeOptions::default())
            .map_err(|e| format!("cannot start CubeCL on this device: {e:?}"))?;
        Ok(Self {
            client: <cubecl::wgpu::WgpuRuntime as Runtime>::client(&cube),
        })
    }

    /// The buffer of the device behind `handle`, and where the handle starts in it.
    fn buffer(&self, handle: &cubecl::server::Handle) -> (wgpu::Buffer, u64) {
        let managed = self
            .client
            .get_resource::<Server>(handle.clone())
            .expect("a buffer of the device");
        let resource = managed.resource();
        (resource.buffer.clone(), resource.offset)
    }
}

/// Draws the words of a buffer (`0xRRGGBB`, row after row) in a texture of the picture's size.
const SHOW: &str = r#"
@group(0) @binding(0) var<storage, read> pixels: array<u32>;
struct Size { w: u32, h: u32 }
@group(0) @binding(1) var<uniform> size: Size;
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}
@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let v = pixels[u32(pos.y) * size.w + u32(pos.x)];
    return vec4<f32>(f32((v >> 16u) & 255u), f32((v >> 8u) & 255u), f32(v & 255u), 255.0) / 255.0;
}
"#;

/// The CRT pass: the CubeCL kernel of `kernel.rs` computes the picture of the frame uploaded, in a
/// buffer, and a pass draws it into a `Rgba8Unorm` target of [`CrtParams::output_size`].
pub struct CrtPass {
    ctx: GpuContext,
    pipeline_cube: crate::kernel::Pipeline,
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    /// The tube's, for its persistence.
    params: CrtParams,
    /// The tube's persistence scaled by this ([`CrtParams::decay`]); 0: none.
    afterglow: f32,
}

/// The monitor's frame on the GPU: its RGB bytes as they are (no conversion on the CPU), for the
/// kernels of [`CrtPass`].
pub struct GpuFrame {
    ctx: GpuContext,
    handle: cubecl::server::Handle,
    buffer: (wgpu::Buffer, u64),
    /// The words of the buffer.
    words: usize,
    /// The size of the frame in it.
    size: (u32, u32),
}

impl GpuFrame {
    /// Fails when the frame's buffer is not where `write_buffer` can fill it (4-byte aligned): the
    /// buffer is CubeCL's, which keeps it where it is for as long as the handle lives.
    pub fn new(ctx: &GpuContext) -> Result<Self, String> {
        let words = SRC_WIDTH * SRC_HEIGHT * 3 / 4 + 1;
        let handle = ctx.client.create_from_slice(&vec![0u8; words * 4]);
        let buffer = ctx.buffer(&handle);
        if buffer.1 % wgpu::COPY_BUFFER_ALIGNMENT != 0 {
            return Err(format!("the frame's buffer is at {}, not a multiple of 4", buffer.1));
        }
        Ok(Self {
            ctx: ctx.clone(),
            handle,
            buffer,
            words,
            size: (SRC_WIDTH as u32, SRC_HEIGHT as u32),
        })
    }

    /// The monitor's next frame (what is larger than the monitor's picture is cut).
    pub fn upload(&mut self, queue: &wgpu::Queue, src: &RgbImage) {
        // what the kernels still have to read is submitted before the new frame is written
        let _ = self.ctx.client.flush();
        let (bytes, w, h) = crate::kernel::frame_bytes(src);
        debug_assert!(bytes.len() <= self.words * 4);
        queue.write_buffer(&self.buffer.0, self.buffer.1, &bytes);
        self.size = (w, h);
    }
}

impl CrtPass {
    /// Seen through the glass `warp`: the beam's raster bends under the fixed mask.
    pub fn new(
        ctx: &GpuContext,
        device: &wgpu::Device,
        params: &CrtParams,
        warp: Warp,
    ) -> Result<Self, String> {
        params.validate()?;
        let (w, h) = params.output_size();
        let pipeline_cube = crate::kernel::Pipeline::new(&ctx.client, params, warp);
        let out_buffer = ctx.buffer(pipeline_cube.out());

        let align = device.limits().min_storage_buffer_offset_alignment as u64;
        if out_buffer.1 % align != 0 {
            return Err(format!("the picture's buffer is at {}, not a multiple of {align}", out_buffer.1));
        }
        let size = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("crt picture size"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        size.slice(..)
            .get_mapped_range_mut()
            .expect("mapped range")
            .copy_from_slice(bytemuck::cast_slice(&[w as u32, h as u32, 0u32, 0u32]));
        size.unmap();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("crt picture"),
            source: wgpu::ShaderSource::Wgsl(SHOW.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &out_buffer.0,
                        offset: out_buffer.1,
                        size: wgpu::BufferSize::new((w * h * 4) as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: size.as_entire_binding(),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("crt picture"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Ok(Self {
            ctx: ctx.clone(),
            pipeline_cube,
            pipeline,
            bind_group,
            params: params.clone(),
            afterglow: 0.0,
        })
    }

    /// The glow cells the kernels worked out last (four floats a cell), read back: for the tests.
    pub fn glow_cells(&self) -> Vec<f32> {
        let bytes = self.ctx.client.read_one(self.pipeline_cube.glow().clone()).expect("the glow");
        bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
    }

    /// Seen through another glass: only the parameters' buffer changes (nothing is rebuilt).
    pub fn set_warp(&self, queue: &wgpu::Queue, params: &CrtParams, warp: Warp) {
        let (buffer, offset) = self.ctx.buffer(self.pipeline_cube.params_handle());
        let packed = crate::kernel::pack(params, warp);
        // what the kernels still have to read is submitted before the new parameters are written
        let _ = self.ctx.client.flush();
        queue.write_buffer(&buffer, offset, bytemuck::cast_slice(&packed));
    }

    /// The phosphors' persistence, `afterglow` times the tube's (0, the default: none).
    pub fn set_afterglow(&mut self, afterglow: f32) {
        self.afterglow = afterglow.max(0.0);
    }

    /// A texture the pass can draw in, of the picture's size.
    pub fn create_target(
        device: &wgpu::Device,
        params: &CrtParams,
        extra: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        let (w, h) = params.output_size();
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("crt picture"),
            size: wgpu::Extent3d {
                width: w as u32,
                height: h as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | extra,
            view_formats: &[],
        })
    }

    /// Run the kernels on `frame` (submitted now), then draw the picture into `target` with
    /// `encoder`. The picture's buffer is shared: draw it before the next `encode` of the same
    /// pass (one `encode` per frame, its `encoder` submitted before the next).
    ///
    /// `frames`: how many of the monitor's frames have come since the last `encode` (1 for the
    /// next one, 0 for the same frame drawn again): how much the phosphors' light falls.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, frame: &GpuFrame, frames: u32) {
        let decay = self.params.decay(self.afterglow, frames);
        self.pipeline_cube
            .run(&self.ctx.client, &frame.handle, frame.words, frame.size.0, frame.size.1, decay);
        let _ = self.ctx.client.flush();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("crt"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
