//! The kernels on a GPU adapter against the CPU backend (a software Vulkan like lavapipe will do),
//! and the whole path of the application's frame: [`GpuFrame`], [`CrtPass`], a render pass, a
//! readback. Skipped where there is no adapter, unless `BEMU_GPU_TESTS=required`.

use super::crt::{CrtProfile, Warp, SRC_HEIGHT, SRC_WIDTH};
use super::gpu::wait_for;
use super::{CrtPass, GpuContext, GpuFrame};
use super::{Backend, KernelCrt};
use image::{Rgb, RgbImage};

/// A test that cannot run says so; with `BEMU_GPU_TESTS=required` (the CI, which has a software
/// Vulkan) it fails instead of passing for nothing.
fn skipped(why: &str) {
    assert!(std::env::var("BEMU_GPU_TESTS").as_deref() != Ok("required"), "BEMU_GPU_TESTS=required: {why}");
    eprintln!("skipped: {why}");
}

fn pattern() -> RgbImage {
    RgbImage::from_fn(SRC_WIDTH as u32, SRC_HEIGHT as u32, |x, y| {
        Rgb([(x * 7 % 256) as u8, (y * 5 % 256) as u8, ((x / 3 + y) * 11 % 256) as u8])
    })
}

/// A pseudo-random frame (a fixed LCG): no structure for the kernels to hide behind.
fn noise() -> RgbImage {
    let mut state = 0x2545_f491u32;
    RgbImage::from_fn(SRC_WIDTH as u32, SRC_HEIGHT as u32, |_, _| {
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        Rgb([next(), next(), next()])
    })
}

/// The worst difference of two pictures, and how many channel values differ by more than 3.
fn compare(a: &[u32], b: &[u32]) -> (i32, usize) {
    let (mut worst, mut off) = (0, 0);
    for (p, q) in a.iter().zip(b) {
        for shift in [0, 8, 16] {
            let d = (((p >> shift) & 255) as i32 - ((q >> shift) & 255) as i32).abs();
            worst = worst.max(d);
            off += (d > 3) as usize;
        }
    }
    (worst, off)
}

#[test]
fn the_gpu_gives_the_cpu_backends_picture() {
    for (profile, curvature) in [(CrtProfile::Ctm644, 0.0), (CrtProfile::Ctm644, 1.0), (CrtProfile::Gt65, 1.0)] {
        let warp = Warp::of(profile, curvature);
        let Ok(mut gpu) = KernelCrt::new(profile.params(), warp, Backend::Gpu) else {
            skipped("no GPU adapter");
            return;
        };
        let mut cpu = KernelCrt::new(profile.params(), warp, Backend::Cpu).unwrap();
        let (w, h) = cpu.output_size();
        for src in [pattern(), noise()] {
            let (mut a, mut b) = (vec![0; w * h], vec![0; w * h]);
            cpu.render(&src, &mut a);
            gpu.render(&src, &mut b);
            let (worst, off) = compare(&a, &b);
            assert!(worst <= 6 && off < w * h * 3 / 1000, "{profile:?} {curvature}: worst {worst}, {off} values off by more than 3");
        }
    }
}

/// What the window and the page draw: the frame uploaded as bytes, the kernels, the pass that
/// shows their buffer in a texture, read back here.
#[test]
fn the_application_path_draws_the_kernels_picture() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = wait_for(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        skipped("no GPU adapter");
        return;
    };
    let (device, queue) = wait_for(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
    let Ok(ctx) = GpuContext::new(&instance, &adapter, &device, &queue) else {
        skipped("no compute shaders");
        return;
    };
    let params = CrtProfile::Ctm644.params();
    let warp = Warp::of(CrtProfile::Ctm644, 1.0);
    let mut pass = CrtPass::new(&ctx, &device, &params, warp).unwrap();
    // with the phosphors' persistence: what they keep is the same on both backends
    pass.set_afterglow(1.0);
    let mut frame = GpuFrame::new(&ctx).unwrap();
    let (w, h) = params.output_size();
    let target = CrtPass::create_target(&device, &params, wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let padded = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut cpu = KernelCrt::new(params.clone(), warp, Backend::Cpu).unwrap().with_afterglow(1.0);
    // frames in a row: each must replace the one before (the buffers are shared), the last, black,
    // shows only what the phosphors kept of the noise
    let black = RgbImage::new(SRC_WIDTH as u32, SRC_HEIGHT as u32);
    for src in [pattern(), noise(), black] {
        frame.upload(&queue, &src);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        pass.encode(&mut encoder, &view, &frame, 1);
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded as u32), rows_per_image: None },
            },
            wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let shown: Vec<u32> = {
            let data = staging.slice(..).get_mapped_range().unwrap();
            (0..h)
                .flat_map(|y| (0..w).map(move |x| (y, x)))
                .map(|(y, x)| {
                    let p = &data[y * padded + x * 4..][..4];
                    (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32
                })
                .collect()
        };
        staging.unmap();
        let mut want = vec![0; w * h];
        cpu.render(&src, &mut want);
        let (worst, off) = compare(&want, &shown);
        assert!(worst <= 6 && off < w * h * 3 / 1000, "worst {worst}, {off} values off by more than 3");
    }
}

/// The first kernel's output (the light of every slot) is the same on both backends: a read of the
/// line above the picture (the top rows) once differed on a GPU, whose rule for a read out of
/// bounds is not the CPU's.
#[test]
fn the_slot_lights_are_the_same_on_both_backends() {
    let profile = CrtProfile::Ctm644;
    let Ok(mut gpu) = KernelCrt::new(profile.params(), Warp::FLAT, Backend::Gpu) else {
        skipped("no GPU adapter");
        return;
    };
    let mut cpu = KernelCrt::new(profile.params(), Warp::FLAT, Backend::Cpu).unwrap();
    let w = profile.params().output_size().0;
    for (name, src) in [("pattern", pattern()), ("noise", noise())] {
        let (a, b) = (cpu.slot_lights(&src), gpu.slot_lights(&src));
        let differing: Vec<(usize, f32)> = a
            .iter()
            .zip(&b)
            .enumerate()
            .filter(|(_, (p, q))| (**p - **q).abs() > 0.02)
            .map(|(i, (p, q))| (i, (p - q).abs()))
            .collect();
        let worst = differing.iter().map(|d| d.1).fold(0.0, f32::max);
        let first = differing.first().map(|d| (d.0 % w, d.0 / w));
        // a pixel's phase on the edge of a table bucket now and then (the two backends round
        // differently): rare, and small (the weight of one far tap)
        // a smooth picture is nearly the same on both; the noise puts more phases on an edge
        let (largest, share) = if name == "pattern" { (0.06, 5000) } else { (0.1, 1000) };
        assert!(
            worst < largest && differing.len() * share < a.len(),
            "{name}: {} slot lights differ, by {worst} at worst, first at {first:?}",
            differing.len()
        );
    }
}

/// The picture with the hardware acceleration off is made on the CPU (and says so), and is the
/// picture the GPU makes (to rounding); with it on again, the GPU makes it.
#[test]
fn the_picture_is_made_on_the_cpu_when_the_acceleration_is_off() {
    use super::picture::Picture;
    use super::DisplayMode;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = wait_for(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        skipped("no GPU adapter");
        return;
    };
    let (device, queue) = wait_for(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
    let Ok(ctx) = GpuContext::new(&instance, &adapter, &device, &queue) else {
        skipped("no compute shaders");
        return;
    };
    let profile = CrtProfile::Ctm644;
    let (w, h) = profile.params().output_size();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut picture = Picture::new(&device, format, Some(ctx));
    picture.adapter = "test adapter".into();
    // the frames without the phosphors' persistence (see `the_picture_fades_by_the_monitors_frames`)
    picture.set_afterglow(0.0);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let padded = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let draw = |picture: &mut Picture| -> Vec<u32> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        picture.draw(
            &device, &queue, &mut encoder, &view, [0.0, 0.0, w as f32, h as f32],
            DisplayMode::Crt(profile), Warp::FLAT, false,
        );
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded as u32), rows_per_image: None },
            },
            wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let shown = {
            let data = staging.slice(..).get_mapped_range().unwrap();
            (0..h)
                .flat_map(|y| (0..w).map(move |x| (y, x)))
                .map(|(y, x)| {
                    let p = &data[y * padded + x * 4..][..4];
                    (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32
                })
                .collect()
        };
        staging.unmap();
        shown
    };
    let src = pattern();
    let mut cpu = KernelCrt::new(profile.params(), Warp::FLAT, Backend::Cpu).unwrap();
    let mut want = vec![0; w * h];
    cpu.render(&src, &mut want);

    picture.upload(&queue, &src);
    let on_gpu = draw(&mut picture);
    assert_eq!(picture.renderer(), "GPU · test adapter");
    let (worst, off) = compare(&want, &on_gpu);
    assert!(worst <= 6 && off < w * h * 3 / 1000, "GPU: worst {worst}, {off} off");

    // off: the CPU backend's picture itself (a paused picture is made from the frame kept)
    picture.hardware = false;
    let on_cpu = draw(&mut picture);
    assert_eq!(picture.renderer(), "CPU (software rendering)");
    assert_eq!(compare(&want, &on_cpu).1, 0, "the CPU's picture is the CPU backend's");
    picture.upload(&queue, &noise());
    let _ = draw(&mut picture);
    assert_eq!(picture.renderer(), "CPU (software rendering)");

    // on again: the GPU draws the last frame (noise), not a stale one
    picture.hardware = true;
    let back = draw(&mut picture);
    assert_eq!(picture.renderer(), "GPU · test adapter");
    let mut want_noise = vec![0; w * h];
    cpu.render(&noise(), &mut want_noise);
    let (worst, off) = compare(&want_noise, &back);
    assert!(worst <= 6 && off < w * h * 3 / 1000, "back on the GPU: worst {worst}, {off} off");
}

/// The keys pressed are over the finished picture: each of their pixels is there, neither bent by
/// the glass, nor behind its edge, nor under the mask; the rest of the picture is as without them.
#[test]
fn the_keys_are_drawn_over_the_glass() {
    use super::picture::Picture;
    use super::DisplayMode;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = wait_for(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    else {
        skipped("no GPU adapter");
        return;
    };
    let (device, queue) =
        wait_for(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
    let Ok(ctx) = GpuContext::new(&instance, &adapter, &device, &queue) else {
        skipped("no compute shaders");
        return;
    };
    let profile = CrtProfile::Ctm644;
    let (w, h) = profile.params().output_size();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut picture = Picture::new(&device, format, Some(ctx));
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let padded = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize)
        * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let draw = |picture: &mut Picture| -> Vec<u32> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        picture.draw(
            &device,
            &queue,
            &mut encoder,
            &view,
            [0.0, 0.0, w as f32, h as f32],
            DisplayMode::Crt(profile),
            Warp::of(profile, 1.0),
            false,
        );
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: w as u32,
                height: h as u32,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let shown = {
            let data = staging.slice(..).get_mapped_range().unwrap();
            (0..h)
                .flat_map(|y| (0..w).map(move |x| (y, x)))
                .map(|(y, x)| {
                    let p = &data[y * padded + x * 4..][..4];
                    (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32
                })
                .collect::<Vec<u32>>()
        };
        staging.unmap();
        shown
    };
    use bemu_input::keyboard::{CpcKey, KeyboardLayout, KeyboardMatrix};
    let mut matrix = KeyboardMatrix::default();
    for key in [CpcKey::Shift, CpcKey::A, CpcKey::Return] {
        matrix.set_pressed(key, true);
    }
    let mut keys = crate::keys_shown::KeysShown::default();
    keys.frame(&matrix, KeyboardLayout::Uk);

    picture.upload(&queue, &pattern());
    let mut want = draw(&mut picture);
    assert_eq!(
        want[(h - 1) * w],
        0,
        "the corner is behind the edge of the glass"
    );
    picture.set_keys(keys.strip());
    let shown = draw(&mut picture);
    let without = want.clone();
    keys.draw_packed(&mut want, (w, h));
    let covered = want
        .iter()
        .zip(&without)
        .filter(|(with, without)| with != without)
        .count();
    assert!(covered > 1000, "{covered} pixels of the keys");
    let (worst, off) = compare(&want, &shown);
    assert!(worst <= 1, "the keys: worst {worst}, {off} off");
    // and they go
    picture.set_keys(None);
    assert_eq!(draw(&mut picture), without);
}

/// The window's picture fades by the monitor's frames, not by its own redraws: a frame drawn again
/// (the interface's sake, a refresh of the host faster than the monitor) is the same picture, the
/// next frame (black) shows what the phosphors kept of the one before, as `KernelCrt` makes it.
#[test]
fn the_picture_fades_by_the_monitors_frames() {
    use super::picture::Picture;
    use super::DisplayMode;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = wait_for(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        skipped("no GPU adapter");
        return;
    };
    let (device, queue) = wait_for(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
    let Ok(ctx) = GpuContext::new(&instance, &adapter, &device, &queue) else {
        skipped("no compute shaders");
        return;
    };
    let profile = CrtProfile::Ctm644;
    let (w, h) = profile.params().output_size();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut picture = Picture::new(&device, format, Some(ctx));
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let padded = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let draw = |picture: &mut Picture| -> Vec<u32> {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        picture.draw(
            &device, &queue, &mut encoder, &view, [0.0, 0.0, w as f32, h as f32],
            DisplayMode::Crt(profile), Warp::FLAT, false,
        );
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded as u32), rows_per_image: None },
            },
            wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let shown = {
            let data = staging.slice(..).get_mapped_range().unwrap();
            (0..h)
                .flat_map(|y| (0..w).map(move |x| (y, x)))
                .map(|(y, x)| {
                    let p = &data[y * padded + x * 4..][..4];
                    (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32
                })
                .collect::<Vec<u32>>()
        };
        staging.unmap();
        shown
    };
    let black = RgbImage::new(SRC_WIDTH as u32, SRC_HEIGHT as u32);
    let mut cpu = KernelCrt::new(profile.params(), Warp::FLAT, Backend::Cpu).unwrap().with_afterglow(1.0);
    let mut want = vec![0; w * h];
    cpu.render(&pattern(), &mut want);
    cpu.render(&black, &mut want);

    picture.upload(&queue, &pattern());
    draw(&mut picture);
    picture.upload(&queue, &black);
    let faded = draw(&mut picture);
    let (worst, off) = compare(&want, &faded);
    assert!(worst <= 6 && off < w * h * 3 / 1000, "the trail: worst {worst}, {off} off");
    assert!(faded.iter().any(|&p| p != 0), "something is left of the pattern");
    // more refreshes of the host, no new frame: the same picture
    assert_eq!(draw(&mut picture), faded);
    assert_eq!(draw(&mut picture), faded);
    // off: a black frame is black
    picture.set_afterglow(0.0);
    picture.upload(&queue, &black);
    assert!(draw(&mut picture).iter().all(|&p| p == 0));
}

/// The flat panel's picture drawn by the GPU is its filter's (the panel's samples, each line
/// twice), from a frame of the panel's size; the raw picture and the panel's follow each other
/// on the last frame, whichever was shown when it arrived.
#[test]
fn the_flat_panel_is_drawn_as_its_filter_makes_it() {
    use super::picture::Picture;
    use super::{DisplayFilter, DisplayMode, LcdFilter, RawFilter, LCD_HEIGHT, LCD_WIDTH, RAW_HEIGHT, RAW_WIDTH};
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = wait_for(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        skipped("no GPU adapter");
        return;
    };
    let (device, queue) = wait_for(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut picture = Picture::new(&device, format, None);
    let draw = |picture: &mut Picture, mode: DisplayMode| -> Vec<u32> {
        let (w, h) = mode.output_size();
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let padded = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        picture.draw(&device, &queue, &mut encoder, &view, [0.0, 0.0, w as f32, h as f32], mode, Warp::FLAT, false);
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded as u32), rows_per_image: None },
            },
            wgpu::Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = staging.slice(..).get_mapped_range().unwrap();
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (y, x)))
            .map(|(y, x)| {
                let p = &data[y * padded + x * 4..][..4];
                (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32
            })
            .collect()
    };
    // a frame of the panel's: stripes a tick wide, a ramp, and a mark in its last corner
    let panel_frame = |seed: u32| {
        RgbImage::from_fn(832, 288, |x, y| {
            if x >= 824 && y >= 280 {
                image::Rgb([255, 255, 255])
            } else {
                image::Rgb([((x * 3 + seed) % 256) as u8, if x % 2 == 0 { 255 } else { 0 }, ((y + seed) % 256) as u8])
            }
        })
    };
    let filtered = |filter: &mut dyn DisplayFilter, frame: &RgbImage| {
        let (w, h) = filter.output_size();
        let mut want = vec![0; w * h];
        filter.render(frame, &mut want);
        want
    };
    let lcd = DisplayMode::Lcd;
    assert_eq!(lcd.output_size(), (LCD_WIDTH, LCD_HEIGHT));

    // the frame arrives while the raw picture is shown, then the panel comes on
    let first = panel_frame(0);
    picture.upload(&queue, &first);
    let raw = draw(&mut picture, DisplayMode::RAW);
    assert_eq!(raw.len(), RAW_WIDTH * RAW_HEIGHT);
    let shown = draw(&mut picture, lcd);
    assert_eq!(picture.renderer(), "flat panel's picture");
    let (worst, off) = compare(&filtered(&mut LcdFilter::default(), &first), &shown);
    assert!(worst <= 1, "the panel coming on: worst {worst}, {off} off");
    // its last corner is in the picture
    assert_eq!(shown[LCD_WIDTH * LCD_HEIGHT - 1], 0xFFFFFF);

    // a frame arriving while the panel is shown
    let second = panel_frame(91);
    picture.upload(&queue, &second);
    let shown = draw(&mut picture, lcd);
    let (worst, off) = compare(&filtered(&mut LcdFilter::default(), &second), &shown);
    assert!(worst <= 1, "the panel shown: worst {worst}, {off} off");

    // back to the raw picture: the last frame, not the one it had when the panel came on
    let raw = draw(&mut picture, DisplayMode::RAW);
    assert_eq!(picture.renderer(), "raw picture");
    let (worst, off) = compare(&filtered(&mut RawFilter, &second), &raw);
    assert!(worst <= 1, "the raw picture back: worst {worst}, {off} off");
}

/// Where a sync pulse is can be told from a black ink through the glass of every tube: at the default
/// black level, on a black screen and among white text (its glow lifts both).
#[test]
fn a_sync_is_told_from_a_black_ink_through_every_tube() {
    use bemu_core::monitor::DEFAULT_BLACK_KNOB;
    for profile in [
        CrtProfile::Ctm644,
        CrtProfile::CtmKrusty,
        CrtProfile::Cm14Krusty,
        CrtProfile::Trinitron,
        CrtProfile::Gt65,
        CrtProfile::Mm12,
        CrtProfile::AtariColor,
    ] {
        for text in [false, true] {
            let is_text = |y: usize| text && (y / 8).is_multiple_of(2);
            // a pulse of 4 usec in every line
            let src = RgbImage::from_fn(SRC_WIDTH as u32, SRC_HEIGHT as u32, |x, y| {
                if (350..414).contains(&x) {
                    Rgb([0; 3])
                } else if is_text(y as usize) && (x / 4).is_multiple_of(2) {
                    Rgb([255; 3])
                } else {
                    Rgb([DEFAULT_BLACK_KNOB; 3])
                }
            });
            let mut crt =
                KernelCrt::new(profile.params(), Warp::of(profile, 0.0), Backend::Cpu).unwrap();
            let (w, h) = crt.output_size();
            let mut out = vec![0; w * h];
            crt.render(&src, &mut out);
            // the mean level of a part of the lines without text
            let mean = |columns: std::ops::Range<usize>| {
                let columns = columns.start * w / SRC_WIDTH..columns.end * w / SRC_WIDTH;
                let levels: Vec<u32> = (h * 45 / 100..h * 55 / 100)
                    .filter(|y| !is_text(y * SRC_HEIGHT / h))
                    .flat_map(|y| out[y * w..][columns.clone()].iter())
                    .flat_map(|p| [p >> 16 & 255, p >> 8 & 255, p & 255])
                    .collect();
                f64::from(levels.iter().sum::<u32>()) / levels.len() as f64
            };
            let (ink, sync) = (mean(280..340), mean(362..402));
            assert!(
                ink > sync + 8.0,
                "{profile:?}, text {text}: ink {ink}, sync {sync}"
            );
        }
    }
}
