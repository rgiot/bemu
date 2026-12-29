# bemu-crt: the CRT model of bemu, written once

All of bemu's CRT rendering lives here. One Rust source serves every backend:
- the parameters of the tubes (`params.rs`): CTM644, CM14, Trinitron, GT65, MM12 and Atari, with the glass and the slot mask (none on the monochrome GT65 and MM12);
- the CubeCL kernels (`kernel.rs`, feature `kernels`), which run:
  - on a GPU through wgpu (Vulkan, Metal, DX12, a page's WebGPU),
  - or on CubeCL's CPU backend (LLVM; where tracel publishes it: Linux x86_64/aarch64, macOS aarch64, Windows x86_64).

bemu uses it in two ways:
- `KernelCrt` reads the picture back, for recordings and screenshots, on the GPU or the CPU backend;
- `CrtPass` runs the kernels on the application's own wgpu device (`GpuContext`) and draws their buffer into a texture with no readback, for the window and the web page.

## The phosphors' persistence (afterglow)

A pixel that goes dark keeps a fading light. Per channel and in linear light, the kernels keep:

    light = max(new light, decay * light kept)
    decay = exp(-frames * 20 ms / (tau * afterglow))

- `tau` is the tube's `CrtParams::persistence`, per phosphor: red longest, blue shortest.
- `afterglow` is the user's scale: 0 means none, 1 the tube's own.
- The phosphors' state is the padded linear frame that `glow_cells` already writes; it stays in the `Pipeline` between frames. Every later stage (beam, mask, halation) is linear in it, so the trail goes through the whole model, at no cost beyond one read per source pixel.
- `max` leaves a still picture exactly as it was, and a one-frame flash is shown at its full light.
- `frames` counts the monitor's frames, not the host's refreshes. Drawing the same frame again (`frames = 0`) changes nothing, so a 50 Hz frame shown on several 60 Hz refreshes never fades twice. A recording does not depend on the host either.

The physical decay of P22 (about 1 ms) leaves nothing a frame (20 ms) later. The `tau` are perceptual, eyeballed values (5 to 10 ms) that give the trail seen on a real monitor.

## Checks

- `cargo test --features kernels` runs the model's tests on the CPU backend; no GPU is needed.
- `cargo run --release --features kernels --example checks` needs a GPU adapter; lavapipe will do. It runs:
  - the GPU against the CPU backend;
  - timings, launch by launch;
  - the path of a frame without readback.

Notes:
- cubecl 0.11.4 uses wgpu 30, so the application's wgpu must be the same; `bemu_crt::wgpu` re-exports it.
- The kernels also run in a page (wasm32, `init_setup_async::<WebGpu>`).
- The CPU backend's build script downloads an LLVM bundle (about 45-60 MB).
