//! The CRT model of bemu, written once.
//!
//! * [`params`]: the tubes ([`CrtProfile`]), their parameters ([`CrtParams`]), the glass
//!   ([`Warp`]) and the geometry of the phosphor mask, from which the kernels' tables are made.
//! * `kernel` (feature `kernels`): the model as CubeCL kernels, one Rust source for every backend:
//!   a GPU through wgpu (Vulkan, Metal, DX12, a page's WebGPU) or CubeCL's CPU backend.
//! * [`KernelCrt`] (feature `kernels`): the kernels' picture read back (recordings, screenshots).
//! * [`CrtPass`] (feature `kernels`): the kernels run on the application's own wgpu device, their
//!   picture drawn into a texture without any readback.
//!
//! The phosphors' persistence (afterglow) is part of the model: see [`CrtParams::decay`].

// wgpu's types are deep: proving them `Send` (cubecl's `get_resource`) goes past the default 128
#![recursion_limit = "256"]

// the geometry the kernels make their tables of: unused without them
#[cfg_attr(not(feature = "kernels"), allow(dead_code))]
pub mod params;

#[cfg(feature = "kernels")]
pub mod kernel;
// a page has no readback filter (no CPU backend, no blocking read)
#[cfg(all(feature = "kernels", not(target_arch = "wasm32")))]
mod filter;
#[cfg(all(feature = "kernels", not(target_arch = "wasm32")))]
pub use filter::{Backend, KernelCrt};
#[cfg(feature = "kernels")]
mod pass;
#[cfg(feature = "kernels")]
pub use pass::{CrtPass, GpuContext, GpuFrame};
/// The wgpu of the kernels (CubeCL's): the application's must be the same version.
#[cfg(feature = "kernels")]
pub use cubecl::wgpu::wgpu;

/// The graphics APIs to try for a GPU, best first: those of `WGPU_BACKEND` when it is set
/// (`dx12`, `vulkan`...), else DX12 then Vulkan on Windows, where Intel's Vulkan driver for
/// older chips (igvk64.dll) crashes, and wgpu's own choice elsewhere.
#[cfg(feature = "kernels")]
pub fn gpu_backends() -> Vec<wgpu::Backends> {
    if let Some(backends) = wgpu::Backends::from_env() {
        return vec![backends];
    }
    if cfg!(windows) {
        vec![wgpu::Backends::DX12, wgpu::Backends::VULKAN]
    } else {
        vec![wgpu::Backends::default()]
    }
}

#[cfg(all(test, feature = "kernels", crt_cpu))]
mod kernel_tests;

pub use params::{CrtParams, CrtProfile, Warp, SRC_HEIGHT, SRC_WIDTH};
