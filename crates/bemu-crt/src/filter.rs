//! The CRT filter that reads the picture back: recordings, screenshots, the examples. It runs the
//! CubeCL kernels of `kernel.rs` on a client of its own, on the GPU (wgpu) or on CubeCL's CPU
//! backend (LLVM, where a build of it exists: Linux x86_64 / aarch64, macOS aarch64,
//! Windows x86_64). The window and the web page draw the kernels' picture directly instead
//! (`CrtPass`).

use crate::kernel::{frame_bytes, Pipeline};
use crate::params::{CrtParams, Warp};
use cubecl_runtime::runtime::Runtime;
use image::RgbImage;
use std::sync::OnceLock;

/// Where the kernels run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// A GPU adapter, through wgpu.
    Gpu,
    /// CubeCL's CPU backend: no adapter, the same picture on any machine (to rounding).
    Cpu,
}

type Client = cubecl::client::Client;

fn gpu_client() -> Result<Client, String> {
    static GPU: OnceLock<Result<Client, String>> = OnceLock::new();
    GPU.get_or_init(|| {
        use cubecl::wgpu::{wgpu::Backends, WgpuBackend, WgpuDevice};
        let mut error = String::from("no GPU adapter");
        for backends in crate::gpu_backends() {
            let api = if backends == Backends::DX12 {
                WgpuBackend::Dx12
            } else if backends == Backends::VULKAN {
                WgpuBackend::Vulkan
            } else {
                WgpuBackend::Auto
            };
            let device = WgpuDevice::default().on(api);
            match cubecl::wgpu::try_init_setup::<cubecl::wgpu::AutoGraphicsApi>(
                &device,
                Default::default(),
            ) {
                Ok(_) => return Ok(<cubecl::wgpu::WgpuRuntime as Runtime>::client(&device)),
                Err(e) => error = format!("no GPU adapter: {e:?}"),
            }
        }
        Err(error)
    })
    .clone()
}

#[cfg(crt_cpu)]
fn cpu_client() -> Result<Client, String> {
    static CPU: OnceLock<Client> = OnceLock::new();
    Ok(CPU
        .get_or_init(|| <cubecl::cpu::CpuRuntime as Runtime>::client(&Default::default()))
        .clone())
}

#[cfg(not(crt_cpu))]
fn cpu_client() -> Result<Client, String> {
    Err("this build has no software rendering of the CRT on this platform".into())
}

/// The CRT model of [`CrtParams`], through the glass `warp`, computed by the kernels of
/// `kernel.rs`.
pub struct KernelCrt {
    params: CrtParams,
    backend: Backend,
    client: Client,
    pipeline: Pipeline,
    /// The tube's persistence scaled by this ([`CrtParams::decay`]); 0: none.
    afterglow: f32,
}

impl KernelCrt {
    /// Fails (with a message) where `backend` is not available.
    pub fn new(params: CrtParams, warp: Warp, backend: Backend) -> Result<Self, String> {
        params.validate()?;
        let client = match backend {
            Backend::Gpu => gpu_client()?,
            Backend::Cpu => cpu_client()?,
        };
        let mut pipeline = Pipeline::new(&client, &params, warp);
        // a cube runs on one thread of the CPU backend: small ones spread the picture over them
        pipeline.cube_dim = if backend == Backend::Cpu { 32 } else { 256 };
        Ok(Self {
            params,
            backend,
            client,
            pipeline,
            afterglow: 0.0,
        })
    }

    /// The phosphors' persistence, `afterglow` times the tube's (0, the default: none). Each
    /// [`Self::render`] is the monitor's next frame.
    pub fn with_afterglow(mut self, afterglow: f32) -> Self {
        self.set_afterglow(afterglow);
        self
    }

    /// See [`Self::with_afterglow`].
    pub fn set_afterglow(&mut self, afterglow: f32) {
        self.afterglow = afterglow.max(0.0);
    }

    /// The light of every slot of the picture of `src` (floats, row after row): what the first
    /// kernel makes, for the tests that compare the backends.
    #[doc(hidden)]
    pub fn slot_lights(&mut self, src: &RgbImage) -> Vec<f32> {
        let (bytes, sw, sh) = frame_bytes(src);
        let frame = self.client.create_from_slice(&bytes);
        let decay = self.params.decay(self.afterglow, 1);
        self.pipeline.run(&self.client, &frame, bytes.len() / 4, sw, sh, decay);
        let raw = self.client.read_one(self.pipeline.lights().clone()).expect("the lights");
        raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
    }

    pub fn backend(&self) -> Backend {
        self.backend
    }
}

impl KernelCrt {
    /// `(width, height)` of the pictures: [`CrtParams::output_size`].
    pub fn output_size(&self) -> (usize, usize) {
        self.params.output_size()
    }

    /// The picture of the monitor's next frame `src` into `dst` (`0xRRGGBB`, `width * height`).
    pub fn render(&mut self, src: &RgbImage, dst: &mut [u32]) {
        self.render_frames(src, dst, 1);
    }

    /// [`Self::render`] of a frame coming `frames` of the monitor's frames after the last one
    /// rendered (0: the same frame again, the phosphors' light kept as it is).
    pub fn render_frames(&mut self, src: &RgbImage, dst: &mut [u32], frames: u32) {
        let (w, h) = self.params.output_size();
        assert_eq!(dst.len(), w * h);
        let (bytes, sw, sh) = frame_bytes(src);
        let frame = self.client.create_from_slice(&bytes);
        let decay = self.params.decay(self.afterglow, frames);
        self.pipeline.run(&self.client, &frame, bytes.len() / 4, sw, sh, decay);
        let picture = self
            .client
            .read_one(self.pipeline.out().clone())
            .expect("cannot read the CRT picture");
        for (pixel, word) in dst.iter_mut().zip(picture.chunks_exact(4)) {
            *pixel = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        }
    }
}
