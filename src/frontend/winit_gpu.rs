//! [`Frontend`] on winit and wgpu: the window is drawn by the GPU.
//!
//! The monitor's frame is uploaded as a texture; for a CRT display the pass
//! of `bemu::display::CrtPass` (the one of the GPU filter: the CubeCL kernels of the
//! `bemu-crt` crate, which run on this device) draws the tube's picture in a texture of its own size, and a
//! blit scales it, letterboxed, to the window with a linear filter. Nothing is
//! read back: the CPU never sees the filtered picture (a recording asks for a
//! CPU filter next to it).
//!
//! winit 0.30 wants to own the event loop; `pump_app_events` lets the
//! emulator keep its own loop, polling the events once per frame.
//!
//! The CPC shows 50 frames a second. When the screen the window is on runs at a multiple of
//! that (50, 100, 150 or 200 Hz), in a window as in fullscreen, the presents follow the screen's
//! vertical sync (FIFO), each CPC frame shown on 1, 2, 3 or 4 refreshes, and the frontend stops
//! pacing on its own clock: every frame is shown once, for the same time, and the sound follows
//! the screen's clock (`bemu::audio_mix::ScreenSound`). At any other rate the
//! clock paces the frames, 20 ms apart (`bemu::audio_mix::FrameGrid`): a screen with a variable
//! refresh rate follows them at 50 Hz, another one shows some of them twice.
//!
//! The fullscreen command, or Ctrl+Cmd+F (macOS's own), toggles fullscreen, and looks for
//! such a rate. On Windows and X11, when the monitor offers a video mode at a multiple of
//! 50 Hz, that mode is taken (exclusive fullscreen), at the monitor's own size and the lowest
//! rate first. macOS (whose exclusive mode captures the display: nothing shown) goes borderless
//! fullscreen and puts the screen at such a rate for as long as the fullscreen lasts, the
//! picture's size unchanged (see `display_rate`). Wayland, which lets no program choose the
//! mode, and a screen without such a mode stay at the desktop's rate. The toggle again goes
//! back to the window, as does the window's own control (macOS's green button).
//!
//! Keyboard: the keys held are the *logical* ones (what the layout says the
//! key is), as the minifb frontend reports them, with the characters typed:
//! see `bemu::input` for how the two are combined. Right Alt is the shortcuts'
//! (`bemu::commands::Modifier`): neither it nor the keys pressed with it are the CPC's.

use super::display_rate::{outruns_50_hz, refreshes_per_frame};
use super::Frontend;
use bemu::commands::{ChordKey, KeyPressed, Modifier, Press, Shortcuts, Taken};
use bemu::display::{
    gpu_backends, wait_for, DisplayMode, GpuContext, Picture,
};
use bemu::input::{HostInput, HostKey};
use bemu::joystick::Joysticks;
use gilrs::{EventType, GamepadId, Gilrs};
use image::RgbImage;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::ModifiersState;
use winit::keyboard::{Key, KeyCode, KeyLocation, NamedKey, PhysicalKey};
use winit::monitor::VideoModeHandle;
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

/// The window's initial width, in logical pixels.
const INITIAL_WIDTH: f64 = 1152.0;

/// `attributes` where `geometry` says, if that is still on a screen (one may have been unplugged
/// since).
#[cfg(feature = "gui")]
fn placed(
    attributes: winit::window::WindowAttributes,
    geometry: bemu::ui::workspace::Geometry,
    event_loop: &ActiveEventLoop,
) -> winit::window::WindowAttributes {
    let [x, y] = geometry.position;
    let on_a_screen = event_loop.available_monitors().any(|monitor| {
        let (at, size) = (monitor.position(), monitor.size());
        (at.x..at.x + size.width as i32).contains(&x) && (at.y..at.y + size.height as i32).contains(&y)
    });
    if on_a_screen {
        attributes.with_position(winit::dpi::PhysicalPosition::new(x, y))
    } else {
        attributes
    }
}

/// The title of the window that shows `title` (macOS says whose it is in its menu bar).
#[cfg(feature = "gui")]
fn titled(title: &str) -> String {
    if cfg!(target_os = "macos") {
        title.to_owned()
    } else {
        format!("bemu: {title}")
    }
}

/// `attributes` for a question, of `size`: at `place` of the `main` window, over it as long as it
/// is open where the system does that.
#[cfg(feature = "gui")]
fn over(
    attributes: winit::window::WindowAttributes,
    place: egui::Align2,
    size: LogicalSize<f32>,
    main: &Window,
) -> winit::window::WindowAttributes {
    let mut attributes = attributes.with_enabled_buttons(winit::window::WindowButtons::CLOSE);
    if let Ok(at) = main.inner_position() {
        let (whole, size) = (main.inner_size(), size.to_physical::<i32>(main.scale_factor()));
        let along = |at: i32, whole: u32, size: i32, align: egui::Align| {
            at + ((whole as i32 - size) as f32 * align.to_factor()) as i32
        };
        attributes = attributes.with_position(winit::dpi::PhysicalPosition::new(
            along(at.x, whole.width, size.width, place.x()),
            along(at.y, whole.height, size.height, place.y()),
        ));
    }
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(RawWindowHandle::Win32(handle)) = main.window_handle().map(|handle| handle.as_raw()) {
            attributes = attributes.with_owner_window(handle.hwnd.get());
        }
    }
    #[cfg(target_os = "macos")]
    {
        use winit::raw_window_handle::HasWindowHandle;
        if let Ok(handle) = main.window_handle() {
            // SAFETY: the main window is there while this one is made (then AppKit holds what it needs)
            attributes = unsafe { attributes.with_parent_window(Some(handle.as_raw())) };
        }
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
    {
        use winit::platform::x11::{WindowAttributesExtX11, WindowType};
        attributes = attributes.with_x11_window_type(vec![WindowType::Dialog]);
    }
    attributes
}

/// The user interface (egui) of the window: its input, and the last frame to draw.
struct UiLayer {
    ctx: egui::Context,
    state: Option<egui_winit::State>,
    painter: Option<bemu::ui::Painter>,
    output: Option<egui::FullOutput>,
    /// The last frame's shapes, drawn again on the extra refreshes of a 100-200 Hz fullscreen.
    shapes: Vec<egui::epaint::ClippedShape>,
    pixels_per_point: f32,
    /// Where the CPC's picture goes, in points (`None`: hidden behind a docked window).
    picture: Option<egui::Rect>,
}

impl Drop for UiLayer {
    /// An interface frame never drawn (the window covered, or bemu ending): its texture
    /// updates are dropped with it, as egui asks.
    fn drop(&mut self) {
        if let Some(output) = &mut self.output {
            output.textures_delta.clear();
        }
    }
}

/// A window of the interface, one of the system: its surface on the main window's GPU device,
/// its own interface.
struct ViewWindow {
    window: Arc<Window>,
    title: String,
    /// It has changes that no file has, as the window says it (macOS).
    edited: bool,
    question: bool,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    state: egui_winit::State,
    ctx: egui::Context,
    painter: Option<bemu::ui::Painter>,
    /// Texture updates from frames whose surface was unavailable.
    pending_textures: PendingTextures,
    fitting: Fitting,
    /// When its scale factor changed (another screen, a Retina one): a `Resized` just after is
    /// the system's.
    scale_changed: Option<std::time::Instant>,
    /// Where it is, as its last move or resize left it (for the workspace).
    geometry: Option<bemu::ui::workspace::Geometry>,
}

#[derive(Default)]
struct PendingTextures(egui::TexturesDelta);

impl PendingTextures {
    fn append(&mut self, textures: egui::TexturesDelta) {
        self.0.append(textures);
    }

    fn take(&mut self) -> egui::TexturesDelta {
        std::mem::take(&mut self.0)
    }
}

impl Drop for PendingTextures {
    fn drop(&mut self) {
        self.0.clear();
    }
}

/// A window sized to its content until the user resizes it.
#[derive(Debug)]
struct Fitting {
    /// Still fitted (the user has not resized it).
    enabled: bool,
    /// The size last asked for its content, in logical pixels.
    fitted: Option<egui::Vec2>,
    /// When that size was asked, until the window reaches it: a `Resized` meanwhile is the
    /// system's (the window's first size, a late event), not the user's.
    pending: Option<std::time::Instant>,
    /// The size the window had before the size asked (at first: the one it was made with): a
    /// `Resized` reporting it, however late, is the system's news of it, not the user's.
    previous: Option<egui::Vec2>,
}

impl Fitting {
    /// `initial`: the size the window is made with (logical pixels).
    fn new(enabled: bool, initial: egui::Vec2) -> Self {
        Self {
            enabled,
            fitted: None,
            pending: None,
            previous: Some(initial),
        }
    }

    /// The size to ask for a content of `size` (logical pixels), if any: none once the user
    /// resized it, nor for a change of a few pixels (a scroll bar coming and going).
    fn request(&mut self, size: egui::Vec2) -> Option<egui::Vec2> {
        if !self.enabled
            || self
                .fitted
                .is_some_and(|fitted| (fitted - size).abs().max_elem() < 4.0)
        {
            return None;
        }
        if let Some(fitted) = self.fitted {
            self.previous = Some(fitted);
        }
        self.fitted = Some(size);
        self.pending = Some(std::time::Instant::now());
        Some(size)
    }

    /// The window has `size` (logical pixels) now: the size asked reached, or, with no request
    /// pending, the user resized it - it keeps that size from now on.
    fn resized(&mut self, size: egui::Vec2) {
        let near = |other: Option<egui::Vec2>| {
            other.is_some_and(|other| (other - size).abs().max_elem() < 8.0)
        };
        // a request is pending until reached, or for half a second (a system that changes it)
        let pending = self
            .pending
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500));
        if near(self.fitted) {
            self.pending = None;
        } else if near(self.previous) {
            // the size it had, reported late (macOS: the first frame can take a second)
        } else if !pending && self.fitted.is_some() {
            self.enabled = false;
        }
    }
}

impl ViewWindow {
    fn open(
        event_loop: &ActiveEventLoop,
        gfx: &Gfx,
        view: &bemu::ui::NativeView,
        main: &Window,
    ) -> Result<Self, String> {
        let (title, ctx) = (view.title.as_str(), view.ctx.clone());
        // a window sized by the user starts at its size; the others are fitted to their content;
        // a window of the last session's workspace where it was, as large as it was made
        let sized = view.geometry.and_then(|g| g.size).or(view.resizable);
        // else at the size its content had (last time), clamped to a sensible screen
        let initial_size = match sized.or(view
            .size_hint
            .map(|[w, h]| [w.clamp(160.0, 1600.0), h.clamp(60.0, 1000.0)]))
        {
            Some([width, height]) => LogicalSize::new(width, height),
            None => LogicalSize::new(460.0, 520.0),
        };
        let mut attributes = super::icon::with_icon(Window::default_attributes())
            .with_title(titled(title))
            .with_inner_size(initial_size);
        // where it was
        if let Some(geometry) = view.geometry {
            attributes = placed(attributes, geometry, event_loop);
        }
        if let Some(place) = view.over_main {
            attributes = over(attributes, place, initial_size, main);
        }
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| format!("cannot open the {title} window: {e}"))?,
        );
        let surface = gfx
            .instance
            .create_surface(window.clone())
            .map_err(|e| format!("cannot draw in the {title} window: {e}"))?;
        let capabilities = surface.get_capabilities(&gfx.adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(capabilities.formats[0]);
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            // it must not hold back the emulation: no wait for the refresh
            present_mode: if capabilities
                .present_modes
                .contains(&wgpu::PresentMode::Mailbox)
            {
                wgpu::PresentMode::Mailbox
            } else if capabilities
                .present_modes
                .contains(&wgpu::PresentMode::Immediate)
            {
                wgpu::PresentMode::Immediate
            } else {
                wgpu::PresentMode::Fifo
            },
            alpha_mode: capabilities.alpha_modes[0],
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::default(),
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&gfx.device, &config);
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            Some(gfx.device.limits().max_texture_dimension_2d as usize),
        );
        Ok(Self {
            title: title.to_owned(),
            edited: false,
            question: view.over_main.is_some(),
            window,
            surface,
            config,
            state,
            ctx,
            painter: None,
            pending_textures: PendingTextures::default(),
            // the keyboard scales to its window; the others, the joystick's included (one or two
            // sticks), are as large as their content
            scale_changed: None,
            geometry: None,
            fitting: Fitting::new(
                sized.is_none(),
                egui::vec2(initial_size.width, initial_size.height),
            ),
        })
    }

    /// As large as its content (`wanted` points at the interface's `zoom`), up to most of its
    /// screen: a larger content scrolls. Until the user resizes it.
    fn fit(&mut self, wanted: egui::Vec2, zoom: f32) {
        // most of the screen it is on, in logical pixels
        let max = self
            .window
            .current_monitor()
            .map(|monitor| {
                let size: LogicalSize<f32> = monitor.size().to_logical(monitor.scale_factor());
                egui::vec2(size.width, size.height) * 0.9
            })
            .unwrap_or(egui::vec2(1000.0, 900.0));
        let size = (wanted * zoom).max(egui::vec2(160.0, 60.0)).min(max).ceil();
        // BEMU_FIT_DEBUG=1: what each window measured and asked (to report a wrong size)
        if std::env::var_os("BEMU_FIT_DEBUG").is_some() {
            eprintln!(
                "fit {:?}: wanted {wanted:?} zoom {zoom} -> {size:?} {:?}",
                self.window.title(),
                self.fitting
            );
        }
        if let Some(size) = self.fitting.request(size) {
            // applied at once (some systems): reached
            if self
                .window
                .request_inner_size(LogicalSize::new(f64::from(size.x), f64::from(size.y)))
                .is_some()
            {
                self.fitting.resized(size);
            }
        }
    }

    /// Note where it is: its position, its size when the user made it (a fitted one is fitted
    /// again).
    fn note_geometry(&mut self) {
        let Ok(position) = self.window.outer_position() else {
            return;
        };
        let size = (!self.fitting.enabled).then(|| {
            let size = self
                .window
                .inner_size()
                .to_logical::<f32>(self.window.scale_factor());
            [size.width, size.height]
        });
        self.geometry = Some(bemu::ui::workspace::Geometry {
            position: [position.x, position.y],
            size,
        });
    }

    fn resize(&mut self, gfx: &Gfx, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(&gfx.device, &self.config);
    }

    /// Draw a frame of its interface.
    fn draw(&mut self, gfx: &Gfx, mut output: egui::FullOutput) {
        self.state
            .handle_platform_output(&self.window, std::mem::take(&mut output.platform_output));
        self.pending_textures
            .append(std::mem::take(&mut output.textures_delta));
        // the surface at the window's size now (a resize may not have been reported yet: a
        // surface of the old size would be stretched to the window)
        let size = self.window.inner_size();
        if (size.width, size.height) != (self.config.width, self.config.height)
            && size.width > 0
            && size.height > 0
        {
            self.resize(gfx, size.width, size.height);
        }
        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&gfx.device, &self.config);
                return;
            }
            _ => return,
        };
        let view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gfx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        // the panel covers it all: a clear, then the shapes
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("view"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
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
        }));
        let format = self.config.format;
        let painter = self
            .painter
            .get_or_insert_with(|| bemu::ui::Painter::new(&gfx.device, format));
        let mut textures = self.pending_textures.take();
        painter.paint_shapes(
            &gfx.device,
            &gfx.queue,
            &mut encoder,
            &view,
            [self.config.width, self.config.height],
            &self.ctx,
            output.shapes,
            output.pixels_per_point,
            &mut textures,
        );
        gfx.queue.submit([encoder.finish()]);
        gfx.queue.present(surface_texture);
    }
}

struct Gfx {
    /// Kept for the surfaces of the other windows.
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    /// The monitor's picture, drawn as the web page's.
    picture: Picture,
    /// How curved the CRTs' glass is, see `DisplayMode::warp`.
    curvature: f32,
    /// What the last frame showed, for [`Frontend::redraw`].
    shown: Option<DisplayMode>,
}

impl Gfx {
    /// The first graphics API of [`gpu_backends`] (DX12 before Vulkan on Windows) that has an
    /// adapter able to draw in `window`.
    fn adapter(
        window: Arc<Window>,
    ) -> Result<(wgpu::Instance, wgpu::Surface<'static>, wgpu::Adapter), String> {
        let mut error = String::from("no GPU adapter");
        for backends in gpu_backends() {
            let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
            descriptor.backends = backends;
            let instance = wgpu::Instance::new(descriptor);
            let surface = match instance.create_surface(window.clone()) {
                Ok(surface) => surface,
                Err(e) => {
                    error = format!("cannot draw in the window: {e}");
                    continue;
                }
            };
            match wait_for(instance.request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })) {
                Ok(adapter) => return Ok((instance, surface, adapter)),
                Err(e) => error = format!("no GPU adapter ({backends:?}): {e}"),
            }
        }
        Err(error)
    }

    fn new(window: Arc<Window>, curvature: f32) -> Result<Self, String> {
        let size = window.inner_size();
        let (instance, surface, adapter) = Self::adapter(window)?;
        let (device, queue) = wait_for(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map_err(|e| format!("cannot use the GPU: {e}"))?;

        let capabilities = surface.get_capabilities(&adapter);
        // The picture is already encoded: no automatic sRGB conversion.
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(capabilities.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: capabilities.alpha_modes[0],
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::default(),
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        // the CRT's kernel runs on this device; without compute shaders the picture stays raw
        let cube = match GpuContext::new(&instance, &adapter, &device, &queue) {
            Ok(cube) => Some(cube),
            Err(e) => {
                eprintln!("no CRT picture: {e}");
                None
            }
        };
        let mut picture = Picture::new(&device, format, cube);
        picture.adapter = adapter.get_info().name;
        Ok(Self {
            instance,
            adapter,
            surface,
            device,
            queue,
            config,
            picture,
            curvature,
            shown: None,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 && (width, height) != (self.config.width, self.config.height) {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Draw `mode`'s picture of the frame already uploaded (`again`: the same frame shown on
    /// one more refresh, the CRT's picture of it already drawn). Whether it was shown: not when
    /// the surface had to be configured again (a resize, a fullscreen switch).
    fn draw(
        &mut self,
        mode: DisplayMode,
        again: bool,
        ui: Option<&mut UiLayer>,
    ) -> Result<bool, String> {
        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return Ok(false);
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(false)
            }
            other => return Err(format!("cannot draw in the window: {other:?}")),
        };
        let view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());

        // the picture, as large as the interface allows, centred
        let window = [0.0, 0.0, self.config.width as f32, self.config.height as f32];
        let area = match &ui {
            // no frame of the interface yet
            Some(ui) if ui.output.is_none() && ui.shapes.is_empty() => window,
            Some(ui) => bemu::ui::pixels(ui.picture, ui.ctx.pixels_per_point()),
            None => window,
        };
        self.picture.draw(
            &self.device,
            &self.queue,
            &mut encoder,
            &view,
            area,
            mode,
            mode.warp(self.curvature),
            again,
        );
        // the menus and windows over it
        if let Some(ui) = ui {
            // a new frame of the interface (its texture updates once), else the last one again
            let mut textures = match ui.output.take() {
                Some(output) => {
                    ui.shapes = output.shapes;
                    ui.pixels_per_point = output.pixels_per_point;
                    output.textures_delta
                }
                None => egui::TexturesDelta::default(),
            };
            let painter = ui
                .painter
                .get_or_insert_with(|| bemu::ui::Painter::new(&self.device, self.config.format));
            painter.paint_shapes(
                &self.device,
                &self.queue,
                &mut encoder,
                &view,
                [self.config.width, self.config.height],
                &ui.ctx,
                ui.shapes.clone(),
                ui.pixels_per_point,
                &mut textures,
            );
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(surface_texture);
        self.shown = Some(mode);
        Ok(true)
    }
}

/// The key of a shortcut: a letter as the layout has it, a digit by its place.
fn chord_key(event: &KeyEvent) -> Option<ChordKey> {
    if let PhysicalKey::Code(code) = event.physical_key {
        let digits = [
            KeyCode::Digit0,
            KeyCode::Digit1,
            KeyCode::Digit2,
            KeyCode::Digit3,
            KeyCode::Digit4,
            KeyCode::Digit5,
            KeyCode::Digit6,
            KeyCode::Digit7,
            KeyCode::Digit8,
            KeyCode::Digit9,
        ];
        if let Some(digit) = digits.iter().position(|key| *key == code) {
            return ChordKey::named(&digit.to_string());
        }
    }
    match event.key_without_modifiers() {
        Key::Character(text) => ChordKey::named(&text),
        // (the names are the same: F5, Enter, PageUp...)
        Key::Named(named) => ChordKey::named(&format!("{named:?}")),
        _ => None,
    }
}

/// Ctrl+Cmd+F: macOS's own fullscreen shortcut.
fn is_fullscreen_toggle(event: &KeyEvent, modifiers: ModifiersState) -> bool {
    modifiers.control_key()
        && modifiers.super_key()
        && event.physical_key == PhysicalKey::Code(KeyCode::KeyF)
}

/// The physical key, by its place on a US keyboard (`HostInput::placed`), whatever the layout.
fn placed_key(key: PhysicalKey) -> Option<HostKey> {
    use HostKey as H;
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    Some(match code {
        KeyCode::KeyA => H::A,
        KeyCode::KeyB => H::B,
        KeyCode::KeyC => H::C,
        KeyCode::KeyD => H::D,
        KeyCode::KeyE => H::E,
        KeyCode::KeyF => H::F,
        KeyCode::KeyG => H::G,
        KeyCode::KeyH => H::H,
        KeyCode::KeyI => H::I,
        KeyCode::KeyJ => H::J,
        KeyCode::KeyK => H::K,
        KeyCode::KeyL => H::L,
        KeyCode::KeyM => H::M,
        KeyCode::KeyN => H::N,
        KeyCode::KeyO => H::O,
        KeyCode::KeyP => H::P,
        KeyCode::KeyQ => H::Q,
        KeyCode::KeyR => H::R,
        KeyCode::KeyS => H::S,
        KeyCode::KeyT => H::T,
        KeyCode::KeyU => H::U,
        KeyCode::KeyV => H::V,
        KeyCode::KeyW => H::W,
        KeyCode::KeyX => H::X,
        KeyCode::KeyY => H::Y,
        KeyCode::KeyZ => H::Z,
        KeyCode::Digit0 => H::Key0,
        KeyCode::Digit1 => H::Key1,
        KeyCode::Digit2 => H::Key2,
        KeyCode::Digit3 => H::Key3,
        KeyCode::Digit4 => H::Key4,
        KeyCode::Digit5 => H::Key5,
        KeyCode::Digit6 => H::Key6,
        KeyCode::Digit7 => H::Key7,
        KeyCode::Digit8 => H::Key8,
        KeyCode::Digit9 => H::Key9,
        KeyCode::Backquote => H::Backquote,
        KeyCode::Minus => H::Minus,
        KeyCode::Equal => H::Equal,
        KeyCode::BracketLeft => H::LeftBracket,
        KeyCode::BracketRight => H::RightBracket,
        KeyCode::Backslash => H::Backslash,
        KeyCode::Semicolon => H::Semicolon,
        KeyCode::Quote => H::Apostrophe,
        KeyCode::Comma => H::Comma,
        KeyCode::Period => H::Period,
        KeyCode::Slash => H::Slash,
        KeyCode::IntlBackslash => H::IntlBackslash,
        KeyCode::Space => H::Space,
        KeyCode::Enter => H::Enter,
        KeyCode::Tab => H::Tab,
        KeyCode::CapsLock => H::CapsLock,
        KeyCode::Escape => H::Escape,
        KeyCode::Backspace => H::Backspace,
        KeyCode::Delete => H::Delete,
        KeyCode::ShiftLeft => H::LeftShift,
        KeyCode::ShiftRight => H::RightShift,
        KeyCode::ControlLeft => H::LeftCtrl,
        KeyCode::ControlRight => H::RightCtrl,
        KeyCode::AltLeft => H::LeftAlt,
        KeyCode::AltRight => H::RightAlt,
        KeyCode::ArrowUp => H::Up,
        KeyCode::ArrowDown => H::Down,
        KeyCode::ArrowLeft => H::Left,
        KeyCode::ArrowRight => H::Right,
        KeyCode::Numpad0 => H::NumPad0,
        KeyCode::Numpad1 => H::NumPad1,
        KeyCode::Numpad2 => H::NumPad2,
        KeyCode::Numpad3 => H::NumPad3,
        KeyCode::Numpad4 => H::NumPad4,
        KeyCode::Numpad5 => H::NumPad5,
        KeyCode::Numpad6 => H::NumPad6,
        KeyCode::Numpad7 => H::NumPad7,
        KeyCode::Numpad8 => H::NumPad8,
        KeyCode::Numpad9 => H::NumPad9,
        KeyCode::NumpadDecimal => H::NumPadDot,
        KeyCode::NumpadEnter => H::NumPadEnter,
        KeyCode::F1 => H::F1,
        KeyCode::F2 => H::F2,
        KeyCode::F3 => H::F3,
        KeyCode::F4 => H::F4,
        KeyCode::F5 => H::F5,
        KeyCode::F6 => H::F6,
        KeyCode::F7 => H::F7,
        KeyCode::F8 => H::F8,
        KeyCode::F9 => H::F9,
        KeyCode::F10 => H::F10,
        _ => return None,
    })
}

/// The logical key as the CPC keyboard table (`bemu::input`) knows it.
fn host_key(event: &KeyEvent) -> Option<HostKey> {
    use HostKey as H;
    let numpad = event.location == KeyLocation::Numpad;
    match &event.logical_key {
        Key::Named(named) => Some(match named {
            NamedKey::Space => H::Space,
            NamedKey::Enter if numpad => H::NumPadEnter,
            NamedKey::Enter => H::Enter,
            NamedKey::Shift if event.location == KeyLocation::Right => H::RightShift,
            NamedKey::Shift => H::LeftShift,
            NamedKey::Control if event.location == KeyLocation::Right => H::RightCtrl,
            NamedKey::Control => H::LeftCtrl,
            // (right Alt is the shortcuts', taken before)
            NamedKey::Alt => H::LeftAlt,
            NamedKey::CapsLock => H::CapsLock,
            NamedKey::Tab => H::Tab,
            NamedKey::Escape => H::Escape,
            NamedKey::Backspace => H::Backspace,
            NamedKey::Delete => H::Delete,
            NamedKey::ArrowUp => H::Up,
            NamedKey::ArrowDown => H::Down,
            NamedKey::ArrowLeft => H::Left,
            NamedKey::ArrowRight => H::Right,
            NamedKey::F1 => H::F1,
            NamedKey::F2 => H::F2,
            NamedKey::F3 => H::F3,
            NamedKey::F4 => H::F4,
            NamedKey::F5 => H::F5,
            NamedKey::F6 => H::F6,
            NamedKey::F7 => H::F7,
            NamedKey::F8 => H::F8,
            NamedKey::F9 => H::F9,
            NamedKey::F10 => H::F10,
            _ => return None,
        }),
        Key::Character(text) => {
            let mut chars = text.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return None;
            };
            let numpad_digits = [
                H::NumPad0,
                H::NumPad1,
                H::NumPad2,
                H::NumPad3,
                H::NumPad4,
                H::NumPad5,
                H::NumPad6,
                H::NumPad7,
                H::NumPad8,
                H::NumPad9,
            ];
            let digits = [
                H::Key0,
                H::Key1,
                H::Key2,
                H::Key3,
                H::Key4,
                H::Key5,
                H::Key6,
                H::Key7,
                H::Key8,
                H::Key9,
            ];
            let letters = [
                H::A,
                H::B,
                H::C,
                H::D,
                H::E,
                H::F,
                H::G,
                H::H,
                H::I,
                H::J,
                H::K,
                H::L,
                H::M,
                H::N,
                H::O,
                H::P,
                H::Q,
                H::R,
                H::S,
                H::T,
                H::U,
                H::V,
                H::W,
                H::X,
                H::Y,
                H::Z,
            ];
            let c = c.to_ascii_lowercase();
            Some(match c {
                'a'..='z' => letters[c as usize - 'a' as usize],
                '0'..='9' if numpad => numpad_digits[c as usize - '0' as usize],
                '0'..='9' => digits[c as usize - '0' as usize],
                '.' if numpad => H::NumPadDot,
                '-' => H::Minus,
                '[' => H::LeftBracket,
                ']' => H::RightBracket,
                '\\' => H::Backslash,
                ';' => H::Semicolon,
                '\'' => H::Apostrophe,
                ',' => H::Comma,
                '.' => H::Period,
                '/' => H::Slash,
                '`' => H::Backquote,
                '=' => H::Equal,
                _ => return None,
            })
        }
        _ => None,
    }
}

struct App {
    /// Logical size of the window to open.
    size: (f64, f64),
    /// Where the window was last seen, neither fullscreen nor maximised.
    #[cfg(feature = "gui")]
    main: Option<bemu::ui::workspace::Geometry>,
    /// See `Gfx::curvature`.
    curvature: f32,
    /// See `Picture::set_afterglow`: given to the picture once the window is made.
    afterglow: f32,
    /// See `Picture::size`.
    picture_size: bemu::display::PictureSize,
    /// The CRT is made by the GPU (Video > GPU acceleration).
    hardware: bool,
    window: Option<Arc<Window>>,
    gfx: Option<Gfx>,
    /// Keys held, by physical key, so that a release is matched with its
    /// press whatever the modifiers made of the logical key meanwhile.
    held: HashMap<PhysicalKey, HostKey>,
    /// The physical keys held, by their place (the positional mapping's).
    placed: HashMap<PhysicalKey, HostKey>,
    typed: Vec<char>,
    /// Those of the keys' auto-repeat.
    repeated: Vec<char>,
    /// Right Alt, the emulator's modifier.
    modifier: Modifier,
    shortcuts: Shortcuts,
    /// The next chord is asked, whatever it runs.
    chord_asked: bool,
    /// The shortcuts pressed since the last call.
    presses: Vec<Press>,
    #[cfg(all(feature = "gui", target_os = "macos"))]
    menu: Option<super::macos_menu::SystemMenu>,
    /// The files dropped on the window, not yet taken.
    dropped: Vec<std::path::PathBuf>,
    /// The keys pressed since the last poll, held or not by then (a press and its release
    /// between two frames still counts).
    pressed: Vec<HostKey>,
    /// The state of both joysticks, from host-connected joysticks.
    joysticks: Joysticks,
    /// The mouse over the window, for the CPC's pointing devices.
    mouse: MouseTrack,
    /// A device plugged follows the mouse's moves: a click on the picture captures the pointer.
    capture_wanted: bool,
    /// The pointer is captured (hidden, held in the window): the mouse's raw moves are the CPC's.
    captured: bool,
    /// gilrs polls the host's joypads; `None` when it could not start.
    gilrs: Option<Gilrs>,
    /// The gamepads that are the joysticks, in the order they came.
    pads: [Option<GamepadId>; 4],
    /// The d-pad buttons held (up, down, left, right) of each gamepad.
    dpad: [[bool; 4]; 4],
    closed: bool,
    error: Option<String>,
    /// Fullscreen was asked for (kept here: the window manager may refuse it).
    fullscreen: bool,
    /// The modifiers held, for Ctrl+Cmd+F.
    modifiers: ModifiersState,
    /// On a screen at a multiple of 50 Hz (the CPC's rate): how many refreshes show a CPC
    /// frame (1 at 50 Hz, 2 at 100 Hz...), the vertical sync pacing the emulation. `None`: the
    /// clock paces it.
    refreshes_per_frame: Option<u32>,
    /// The fullscreen chose the screen's mode, which gives `refreshes_per_frame`: the desktop's
    /// rate is not asked.
    mode_paced: bool,
    /// The desktop's rate last read, and whether in fullscreen: said when it changes.
    rate_said: Option<(Option<u32>, bool)>,
    /// The desktop's rate (a multiple of 50 Hz) that the frames shown did not wait for: the
    /// clock paces them until the rate changes.
    rate_outrun: Option<u32>,
    /// Puts the screen at a multiple of 50 Hz for the fullscreen; dropped, its own rate is back.
    #[cfg(target_os = "macos")]
    rate_switcher: Option<super::display_rate::RateSwitcher>,
    /// The fullscreen asked it for such a rate.
    #[cfg(target_os = "macos")]
    rate_asked: bool,
    ui: Option<UiLayer>,
    /// Fullscreen asked by a command: done on the next events.
    wanted_fullscreen: Option<bool>,
    /// The other windows open, and the ones to have (opened in the event loop).
    views: HashMap<bemu::ui::WindowKey, ViewWindow>,
    wanted_views: Vec<bemu::ui::NativeView>,
    /// The windows the user closed.
    closed_views: Vec<bemu::ui::WindowKey>,
}

/// A video mode of `window`'s monitor at a multiple of 50 Hz, and how many of its refreshes
/// show a CPC frame: at the monitor's own size (or the largest), the fewest refreshes per frame,
/// the deepest colours first.
fn paced_mode(window: &Window) -> Option<(VideoModeHandle, u32)> {
    let monitor = window.current_monitor()?;
    let size = monitor.size();
    monitor
        .video_modes()
        .filter_map(|mode| refreshes_per_frame(mode.refresh_rate_millihertz()).map(|k| (mode, k)))
        .max_by_key(|(mode, k)| {
            (
                mode.size() == size,
                std::cmp::Reverse(*k),
                mode.size().width * mode.size().height,
                mode.bit_depth(),
            )
        })
}

impl App {
    /// Fullscreen in a 50 Hz mode when there is one (and the system has an exclusive
    /// mode that shows us), borderless otherwise; back to the window.
    fn toggle_fullscreen(&mut self, event_loop: &ActiveEventLoop) {
        let Some(window) = self.window.clone() else {
            return;
        };
        // fullscreen too when the system put the window there (macOS's green button)
        if self.fullscreen || window.fullscreen().is_some() {
            window.set_fullscreen(None);
            self.left_fullscreen();
            return;
        }
        self.fullscreen = true;
        self.refreshes_per_frame = None;
        self.mode_paced = false;
        let exclusive = if exclusive_fullscreen_works(event_loop) {
            paced_mode(&window)
        } else {
            None
        };
        if let Some((mode, k)) = exclusive {
            window.set_fullscreen(Some(Fullscreen::Exclusive(mode.clone())));
            // a mode the system turned down: borderless
            if matches!(window.fullscreen(), Some(Fullscreen::Exclusive(_))) {
                self.refreshes_per_frame = Some(k);
                self.mode_paced = true;
                eprintln!(
                    "fullscreen {}x{} at {:.3} Hz: a CPC frame every {k} refresh(es)",
                    mode.size().width,
                    mode.size().height,
                    f64::from(mode.refresh_rate_millihertz()) / 1000.0
                );
            }
        }
        if !self.mode_paced {
            window.set_fullscreen(Some(Fullscreen::Borderless(None)));
            self.entered_borderless();
        }
        window.set_cursor_visible(false);
    }

    /// In borderless fullscreen (asked for, or by the system): the desktop's own rate paces the
    /// emulation if it is a multiple of 50 Hz, the clock if not. macOS is asked for the screen
    /// at such a rate, which paces once it is there (see [`Self::settle_display_rate`]).
    fn entered_borderless(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        self.fullscreen = true;
        #[cfg(target_os = "macos")]
        if !self.rate_asked {
            use winit::platform::macos::MonitorHandleExtMacOS;
            if let Some(monitor) = window.current_monitor() {
                self.rate_asked = true;
                self.rate_switcher
                    .get_or_insert_with(Default::default)
                    .fifty(monitor.native_id());
            }
        }
        self.follow_desktop_rate();
        window.set_cursor_visible(false);
    }

    /// macOS: the screen is at the multiple of 50 Hz asked for the fullscreen, or stays as it is.
    #[cfg(target_os = "macos")]
    fn settle_display_rate(&mut self) {
        let answer = self
            .rate_switcher
            .as_mut()
            .and_then(|switcher| switcher.answer());
        let Some(answer) = answer else {
            return;
        };
        // (the fullscreen left meanwhile: the rate was asked back, after this answer was made)
        let (Some((hertz, k)), true) = (answer, self.fullscreen && self.rate_asked) else {
            return;
        };
        eprintln!(
            "fullscreen: the screen at {hertz:.3} Hz while it lasts: a CPC frame every {k} refresh(es)"
        );
        self.refreshes_per_frame = Some(k);
        self.mode_paced = true;
    }

    /// Outside a video mode the fullscreen chose: the rate of the screen the window is on paces
    /// the emulation when it is a multiple of 50 Hz, in a window as in borderless fullscreen,
    /// the clock when it is not. Asked again now and then: the window goes to another screen,
    /// the system's settings change the rate.
    fn follow_desktop_rate(&mut self) {
        if self.mode_paced {
            return;
        }
        // (macOS is changing the screen's rate: read once it is done)
        #[cfg(target_os = "macos")]
        if self.rate_switcher.as_ref().is_some_and(|switcher| switcher.busy()) {
            return;
        }
        let Some(window) = &self.window else {
            return;
        };
        let desktop = window
            .current_monitor()
            .and_then(|monitor| monitor.refresh_rate_millihertz());
        if desktop != self.rate_outrun {
            self.rate_outrun = None;
        }
        self.refreshes_per_frame = desktop
            .filter(|_| self.rate_outrun.is_none())
            .and_then(refreshes_per_frame);
        let said = Some((desktop, self.fullscreen));
        if std::mem::replace(&mut self.rate_said, said) == said {
            return;
        }
        let place = if self.fullscreen {
            "fullscreen: borderless"
        } else {
            "window:"
        };
        match (desktop, self.refreshes_per_frame) {
            (Some(rate), Some(k)) => eprintln!(
                "{place} at the desktop's {:.3} Hz: a CPC frame every {k} refresh(es)",
                f64::from(rate) / 1000.0
            ),
            (Some(rate), None) => eprintln!(
                "{place} at the desktop's {:.3} Hz, not a multiple of 50 Hz: the clock paces the frames",
                f64::from(rate) / 1000.0
            ),
            (None, _) => {
                eprintln!("{place} at a rate the system does not tell: the clock paces the frames")
            }
        }
    }

    /// The frames came faster than 50 a second: whatever rate the system tells for the desktop,
    /// the presents do not wait for its refreshes (a compositor that follows another screen).
    /// The clock paces them, until that rate changes.
    fn distrust_desktop_rate(&mut self) {
        let Some((Some(rate), _)) = self.rate_said.filter(|_| !self.mode_paced) else {
            return;
        };
        self.rate_outrun = Some(rate);
        self.refreshes_per_frame = None;
        eprintln!(
            "window: the frames do not wait for the refreshes of the desktop's {:.3} Hz: the clock paces them",
            f64::from(rate) / 1000.0
        );
    }

    /// Capture the pointer: held in the window (locked where the system can, else confined) and
    /// hidden; the mouse's raw moves go to the CPC's mouse.
    fn capture_pointer(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        let grabbed = window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
        if let Err(e) = grabbed {
            eprintln!("mouse: the pointer cannot be captured ({e})");
            return;
        }
        window.set_cursor_visible(false);
        self.captured = true;
    }

    /// Where the last draw put the CPC's picture in the window: left, top, width, height.
    fn placed_picture(&self) -> Option<[f32; 4]> {
        self.gfx.as_ref().and_then(|gfx| gfx.picture.placed())
    }

    /// Give the pointer back (Ctrl+Alt, the window left, no mouse plugged any more).
    fn release_pointer(&mut self) {
        if !self.captured {
            return;
        }
        self.captured = false;
        eprintln!("mouse: given back");
        if let Some(window) = &self.window {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            // fullscreen hides it anyway
            window.set_cursor_visible(!self.fullscreen);
        }
    }

    /// Out of fullscreen, by the toggle or by the window's own control.
    fn left_fullscreen(&mut self) {
        self.fullscreen = false;
        self.refreshes_per_frame = None;
        self.mode_paced = false;
        #[cfg(target_os = "macos")]
        if std::mem::take(&mut self.rate_asked) {
            if let Some(switcher) = &mut self.rate_switcher {
                switcher.back();
            }
        }
        self.follow_desktop_rate();
        if let Some(window) = &self.window {
            window.set_cursor_visible(true);
        }
    }
}

/// Whether an exclusive (video mode) fullscreen shows the picture: Windows' and X11's do;
/// Wayland has none (the request is ignored) and macOS's captures the display, where the
/// window's Metal layer shows nothing; its borderless fullscreen is the idiomatic one.
fn exclusive_fullscreen_works(event_loop: &ActiveEventLoop) -> bool {
    #[cfg(target_os = "windows")]
    {
        let _ = event_loop;
        true
    }
    #[cfg(all(
        unix,
        not(target_os = "macos"),
        not(target_os = "android"),
        not(target_os = "ios")
    ))]
    {
        use winit::platform::x11::ActiveEventLoopExtX11;
        event_loop.is_x11()
    }
    #[cfg(not(any(
        target_os = "windows",
        all(
            unix,
            not(target_os = "macos"),
            not(target_os = "android"),
            not(target_os = "ios")
        )
    )))]
    {
        let _ = event_loop;
        false
    }
}

impl App {
    /// Open the windows wanted, close the others.
    fn sync_views(&mut self, event_loop: &ActiveEventLoop) {
        let wanted = &self.wanted_views;
        self.views
            .retain(|key, _| wanted.iter().any(|wanted| wanted.key == *key));
        let (Some(gfx), Some(main)) = (&self.gfx, &self.window) else { return };
        for wanted in wanted {
            if let Some(view) = self.views.get_mut(&wanted.key) {
                if view.title != wanted.title {
                    view.title.clone_from(&wanted.title);
                    view.window.set_title(&titled(&wanted.title));
                }
                if view.edited != wanted.edited {
                    view.edited = wanted.edited;
                    #[cfg(target_os = "macos")]
                    winit::platform::macos::WindowExtMacOS::set_document_edited(&*view.window, wanted.edited);
                }
                continue;
            }
            match ViewWindow::open(event_loop, gfx, wanted, main) {
                Ok(view) => {
                    self.views.insert(wanted.key, view);
                }
                Err(e) => {
                    eprintln!("{e}");
                    self.closed_views.push(wanted.key);
                }
            }
        }
    }

    /// An event of another window than the main one: `true` when `id` is one.
    fn view_event(&mut self, id: WindowId, event: &WindowEvent) -> bool {
        let Some((&key, view)) = self.views.iter_mut().find(|(_, v)| v.window.id() == id) else {
            return false;
        };
        // Cmd+W closes a window
        let command_w = cfg!(target_os = "macos")
            && self.modifiers == ModifiersState::SUPER
            && matches!(event, WindowEvent::KeyboardInput { event: key, .. }
                if key.state == ElementState::Pressed && key.logical_key == Key::Character("w".into()));
        let event = if command_w { &WindowEvent::CloseRequested } else { event };
        // the shortcuts: their function keys work there without the modifier
        match event {
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::Focused(false) => self.modifier.reset(),
            WindowEvent::MouseInput { .. } => self.modifier.used(),
            WindowEvent::KeyboardInput { event: pressed, .. } => {
                // (Enter answers a question, whatever has the focus in it)
                let in_field = view.question || view.ctx.egui_wants_keyboard_input();
                let taken = shortcut(
                    pressed,
                    self.modifiers,
                    (false, in_field, self.chord_asked),
                    &mut self.modifier,
                    &self.shortcuts,
                );
                match taken {
                    Shortcut::Pressed(press @ Press::Chord { .. }) => {
                        self.presses.push(press);
                        return true;
                    }
                    Shortcut::Pressed(Press::Modifier) | Shortcut::Dropped => return true,
                    Shortcut::Character(_) | Shortcut::No => {}
                }
            }
            _ => {}
        }
        let _ = view.state.on_window_event(&view.window, event);
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                self.views.remove(&key);
                self.wanted_views.retain(|wanted| wanted.key != key);
                self.closed_views.push(key);
            }
            WindowEvent::Resized(size) => {
                if let Some(gfx) = &self.gfx {
                    view.resize(gfx, size.width, size.height);
                }
                let logical: LogicalSize<f32> = size.to_logical(view.window.scale_factor());
                let by_scale = view
                    .scale_changed
                    .take()
                    .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500));
                if by_scale {
                    if std::env::var_os("BEMU_FIT_DEBUG").is_some() {
                        eprintln!(
                            "fit {:?}: resized by a scale change, {logical:?}",
                            view.window.title()
                        );
                    }
                } else {
                    let fitted = view.fitting.enabled;
                    view.fitting
                        .resized(egui::vec2(logical.width, logical.height));
                    if fitted
                        && !view.fitting.enabled
                        && std::env::var_os("BEMU_FIT_DEBUG").is_some()
                    {
                        eprintln!(
                            "fit {:?}: {logical:?} taken as the user's size, no longer fitted {:?}",
                            view.window.title(),
                            view.fitting
                        );
                    }
                }
                // (after: a size the user made is kept)
                view.note_geometry();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                view.scale_changed = Some(std::time::Instant::now());
            }
            WindowEvent::Moved(_) => view.note_geometry(),
            _ => {}
        }
        true
    }
}

impl ApplicationHandler for App {
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.sync_views(event_loop);
        #[cfg(target_os = "macos")]
        if super::macos_app::quit_asked() {
            self.closed = true;
        }
        #[cfg(target_os = "macos")]
        self.settle_display_rate();
        if let Some(on) = self.wanted_fullscreen.take() {
            let now = self.fullscreen
                || self
                    .window
                    .as_ref()
                    .is_some_and(|window| window.fullscreen().is_some());
            if on != now {
                self.toggle_fullscreen(event_loop);
            }
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            // each window is its own: not a tab of the main one, whatever the system prefers
            winit::platform::macos::ActiveEventLoopExtMacOS::set_allows_automatic_window_tabbing(event_loop, false);
            super::icon::in_the_dock();
            #[cfg(feature = "gui")]
            match super::macos_menu::SystemMenu::new() {
                Ok(menu) => self.menu = Some(menu),
                Err(e) => eprintln!("no menu in the menu bar: {e}"),
            }
        }
        let mut attributes = super::icon::with_icon(Window::default_attributes()).with_title("bemu");
        // where it was, as large as it was
        let (mut width, mut height) = self.size;
        #[cfg(feature = "gui")]
        if let Some(geometry) = self.main {
            if let Some([w, h]) = geometry.size {
                (width, height) = (f64::from(w), f64::from(h));
            }
            attributes = placed(attributes, geometry, event_loop);
        }
        attributes = attributes.with_inner_size(LogicalSize::new(width, height));
        match event_loop.create_window(attributes) {
            Ok(window) => {
                let window = Arc::new(window);
                match Gfx::new(window.clone(), self.curvature) {
                    Ok(mut gfx) => {
                        gfx.picture.set_afterglow(self.afterglow);
                        if let Some(ui) = &mut self.ui {
                            ui.state = Some(egui_winit::State::new(
                                ui.ctx.clone(),
                                egui::ViewportId::ROOT,
                                &window,
                                Some(window.scale_factor() as f32),
                                None,
                                Some(gfx.device.limits().max_texture_dimension_2d as usize),
                            ));
                        }
                        self.gfx = Some(gfx)
                    }
                    Err(e) => self.error = Some(e),
                }
                self.window = Some(window);
                self.follow_desktop_rate();
            }
            Err(e) => self.error = Some(format!("failed to open a window: {e}")),
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _device: DeviceId, event: DeviceEvent) {
        // the mouse's raw moves, while the pointer is captured
        if let (DeviceEvent::MouseMotion { delta }, true) = (event, self.captured) {
            self.mouse.moved_by(delta);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // another window: its own interface, nothing for the CPC
        if self.view_event(id, &event) {
            return;
        }
        // the shortcuts first: their keys are neither a field's nor the CPC's
        let (on_picture, in_field) = self.ui.as_ref().map_or((true, false), |ui| {
            (bemu::ui::keys_on_picture(&ui.ctx), ui.ctx.egui_wants_keyboard_input() || ui.ctx.any_popup_open())
        });
        if let WindowEvent::MouseInput { .. } = &event {
            self.modifier.used();
        }
        if let WindowEvent::KeyboardInput { event: key, .. } = &event {
            let taken = shortcut(
                key,
                self.modifiers,
                (on_picture, in_field, self.chord_asked),
                &mut self.modifier,
                &self.shortcuts,
            );
            match taken {
                Shortcut::No => {}
                Shortcut::Dropped => {
                    // Windows makes AltGr a Control key too: it is not the CPC's CONTROL
                    if cfg!(target_os = "windows") && self.modifier.held() {
                        self.held.remove(&PhysicalKey::Code(KeyCode::ControlLeft));
                        self.placed.remove(&PhysicalKey::Code(KeyCode::ControlLeft));
                    }
                    return;
                }
                Shortcut::Pressed(press) => return self.presses.push(press),
                // a field takes it from the system as any other character
                Shortcut::Character(_) if in_field => {}
                Shortcut::Character(c) => return self.typed.push(c),
            }
        }
        // the interface first: what it takes (a click on a menu, a key in a field) is not the CPC's
        let over_ui = self
            .ui
            .as_ref()
            .is_some_and(|ui| bemu::ui::over_interface(&ui.ctx) || ui.ctx.egui_is_using_pointer());
        if let (Some(ui), Some(window)) = (&mut self.ui, &self.window) {
            if let Some(state) = &mut ui.state {
                // TAB is the CPC's unless a field takes the keys: egui-winit counts every Tab as
                // consumed (egui would focus its first widget with it, which then takes every key)
                let typing = in_field || !on_picture;
                let cpc_tab = !typing
                    && matches!(&event, WindowEvent::KeyboardInput { event: key, .. }
                        if key.logical_key == Key::Named(NamedKey::Tab));
                let response = if cpc_tab {
                    egui_winit::EventResponse {
                        repaint: false,
                        consumed: false,
                    }
                } else {
                    state.on_window_event(window, &event)
                };
                let typing = ui.ctx.egui_wants_keyboard_input() || ui.ctx.any_popup_open();
                if let WindowEvent::KeyboardInput { event: key, .. } = &event {
                    if key.state == ElementState::Pressed
                        && (response.consumed || typing)
                    {
                        return;
                    }
                }
            }
        }
        match event {
            WindowEvent::CloseRequested => self.closed = true,
            WindowEvent::Resized(size) => {
                if let Some(gfx) = &mut self.gfx {
                    gfx.resize(size.width, size.height);
                }
                // in or out of fullscreen by the window's own control (macOS's green button, a
                // window manager's shortcut)
                let system = self
                    .window
                    .as_ref()
                    .is_some_and(|window| window.fullscreen().is_some());
                if self.fullscreen && !system {
                    self.left_fullscreen();
                } else if !self.fullscreen && system {
                    self.entered_borderless();
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                match event.state {
                    ElementState::Pressed if is_fullscreen_toggle(&event, self.modifiers) => {
                        if !event.repeat {
                            self.toggle_fullscreen(event_loop);
                        }
                    }
                    ElementState::Pressed => {
                        if let Some(key) = host_key(&event) {
                            self.held.insert(event.physical_key, key);
                            self.pressed.push(key);
                        }
                        // Ctrl+Alt gives the captured pointer back
                        if self.captured && ctrl_and_alt_held(self.held.keys()) {
                            self.release_pointer();
                        }
                        if let Some(key) = placed_key(event.physical_key) {
                            self.placed.insert(event.physical_key, key);
                        }
                        // what the layout makes of the key and the modifiers
                        if let Some(text) = &event.text {
                            let typed = if event.repeat { &mut self.repeated } else { &mut self.typed };
                            typed.extend(text.chars().filter(|c| !c.is_control()));
                        }
                    }
                    ElementState::Released => {
                        self.held.remove(&event.physical_key);
                        self.placed.remove(&event.physical_key);
                    }
                }
            }
            WindowEvent::DroppedFile(path) => self.dropped.push(path),
            // captured: the raw moves count (device_event), the pointer stays where it is
            WindowEvent::CursorMoved { position, .. } if !self.captured => {
                self.mouse.moved((position.x, position.y), over_ui)
            }
            WindowEvent::CursorLeft { .. } if !self.captured => self.mouse.left(),
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                let on_picture = !over_ui && self.mouse.on_picture(self.placed_picture());
                if down && button == MouseButton::Left && self.capture_wanted && !self.captured && on_picture {
                    // the click that captures is not the CPC's
                    self.capture_pointer();
                } else {
                    self.mouse.button(button, down, over_ui && !self.captured)
                }
            }
            WindowEvent::Focused(false) => {
                self.held.clear();
                self.placed.clear();
                self.modifier.reset();
                self.joysticks = Joysticks::default();
                self.release_pointer();
                self.mouse.left();
            }
            _ => {}
        }
    }
}

/// What the shortcuts make of a key.
enum Shortcut {
    No,
    Dropped,
    Character(char),
    Pressed(Press),
}

/// `event`, pressed or released: a shortcut's, or not. `on_picture`, `in_field`, `asked`: see
/// [`KeyPressed`].
fn shortcut(
    event: &KeyEvent,
    modifiers: ModifiersState,
    (on_picture, in_field, asked): (bool, bool, bool),
    modifier: &mut Modifier,
    shortcuts: &Shortcuts,
) -> Shortcut {
    if event.physical_key == PhysicalKey::Code(KeyCode::AltRight) {
        if event.state == ElementState::Pressed {
            modifier.press();
        } else if modifier.release() {
            return Shortcut::Pressed(Press::Modifier);
        }
        return Shortcut::Dropped;
    }
    // the others of the modifiers go with it (Shift, and Windows' Control of AltGr)
    let modifies = matches!(event.logical_key, Key::Named(NamedKey::Shift | NamedKey::Control));
    if event.state == ElementState::Released || modifies {
        return Shortcut::No;
    }
    let taken = modifier.take(
        KeyPressed {
            key: chord_key(event),
            shift: modifiers.shift_key(),
            typed: event.text.as_ref().and_then(|text| text.chars().next()),
            on_picture,
            in_field,
            asked,
        },
        shortcuts,
    );
    match taken {
        Taken::No => Shortcut::No,
        Taken::Character(c) => Shortcut::Character(c),
        // once a press
        Taken::Chord(chord) if !event.repeat => Shortcut::Pressed(Press::Chord { chord, on_picture }),
        Taken::Dropped | Taken::Chord(_) => Shortcut::Dropped,
    }
}

/// A Control key and an Alt key are held (both sides count).
fn ctrl_and_alt_held<'a>(keys: impl IntoIterator<Item = &'a PhysicalKey>) -> bool {
    let (mut ctrl, mut alt) = (false, false);
    for key in keys {
        match key {
            PhysicalKey::Code(KeyCode::ControlLeft | KeyCode::ControlRight) => ctrl = true,
            PhysicalKey::Code(KeyCode::AltLeft) => alt = true,
            _ => {}
        }
    }
    ctrl && alt
}

/// The mouse over the main window, between two polls.
#[derive(Default)]
struct MouseTrack {
    /// Where it is, in the window's pixels (`None`: out of it).
    position: Option<(f64, f64)>,
    /// Over the interface (a menu, a window): its moves and clicks are not the CPC's.
    over_ui: bool,
    /// How far it moved since the last poll, in the window's pixels.
    moved: (f64, f64),
    /// Left, right, middle: held.
    held: [bool; 3],
    /// Pressed since the last poll (a click between two frames counts).
    pressed: [bool; 3],
}

impl MouseTrack {
    fn moved(&mut self, to: (f64, f64), over_ui: bool) {
        if let (Some(from), false) = (self.position, over_ui) {
            self.moved.0 += to.0 - from.0;
            self.moved.1 += to.1 - from.1;
        }
        self.position = Some(to);
        self.over_ui = over_ui;
    }

    /// A raw move (the pointer captured), in about the window's pixels.
    fn moved_by(&mut self, (dx, dy): (f64, f64)) {
        self.moved.0 += dx;
        self.moved.1 += dy;
    }

    /// The pointer is on the picture drawn at `placed` (left, top, width, height).
    fn on_picture(&self, placed: Option<[f32; 4]>) -> bool {
        match (self.position, placed) {
            (Some((x, y)), Some([left, top, width, height])) => {
                let (x, y) = (x as f32 - left, y as f32 - top);
                (0.0..width).contains(&x) && (0.0..height).contains(&y)
            }
            _ => false,
        }
    }

    fn left(&mut self) {
        self.position = None;
        self.held = [false; 3];
    }

    fn button(&mut self, button: MouseButton, down: bool, over_ui: bool) {
        let index = match button {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
            _ => return,
        };
        if !down {
            self.held[index] = false;
        } else if !over_ui && self.position.is_some() {
            self.held[index] = true;
            self.pressed[index] = true;
        }
    }

    /// What moved since the last poll, measured on the picture drawn at `placed` (left, top,
    /// width, height, in the window's pixels).
    fn take(&mut self, placed: Option<[f32; 4]>) -> bemu::mice::Pointer {
        let moved = std::mem::take(&mut self.moved);
        let pressed = std::mem::take(&mut self.pressed);
        let Some([left, top, width, height]) = placed.filter(|p| p[2] > 0.0 && p[3] > 0.0) else {
            return bemu::mice::Pointer::default();
        };
        let at = self
            .position
            .filter(|_| !self.over_ui)
            .map(|(x, y)| ((x as f32 - left) / width, (y as f32 - top) / height))
            .filter(|(x, y)| (0.0..1.0).contains(x) && (0.0..1.0).contains(y));
        bemu::mice::Pointer {
            dx: moved.0 as f32 / width,
            dy: moved.1 as f32 / height,
            buttons: std::array::from_fn(|b| self.held[b] || pressed[b]),
            at,
        }
    }
}

pub struct WinitGpuFrontend {
    event_loop: EventLoop<()>,
    app: App,
    /// Time between two presents, if capped.
    frame_time: Option<Duration>,
    deadline: Instant,
    /// Not at the real speed: the clock paces, not the vertical sync.
    speed_factor: bool,
    /// The frames shown, to ask the screen's rate again every second.
    presents: u32,
    /// The frames shown in a row that the vertical sync timed, and when the first was: they
    /// are not to come faster than 50 a second.
    timed: (u32, Instant),
}

impl Drop for WinitGpuFrontend {
    /// Out of an exclusive fullscreen first: X11 keeps a video mode the program set (winit
    /// restores the desktop's only when the window leaves it), Windows reverts it at exit.
    fn drop(&mut self) {
        if let Some(window) = &self.app.window {
            if matches!(window.fullscreen(), Some(Fullscreen::Exclusive(_))) {
                window.set_fullscreen(None);
            }
        }
    }
}

impl WinitGpuFrontend {
    /// A window for pictures of `picture` pixels (for its shape and size).
    /// CRTs are seen through their glass, curved `curvature` times their bulge (0: flat).
    pub fn open(
        picture: (usize, usize),
        curvature: f32,
        ui: Option<egui::Context>,
        #[cfg(feature = "gui")] main: Option<bemu::ui::workspace::Geometry>,
    ) -> Result<Self, String> {
        let mut event_loop = EventLoop::builder();
        #[cfg(all(feature = "gui", target_os = "macos"))]
        // (bemu's own menu: macos_menu.rs)
        winit::platform::macos::EventLoopBuilderExtMacOS::with_default_menu(&mut event_loop, false);
        let event_loop = event_loop.build().map_err(|e| format!("cannot start the event loop: {e}"))?;
        #[cfg(target_os = "macos")]
        super::macos_app::answer();
        let width = INITIAL_WIDTH;
        let size = (width, width * picture.1 as f64 / picture.0 as f64);
        let mut frontend = Self {
            event_loop,
            app: App {
                size,
                #[cfg(feature = "gui")]
                main,
                curvature,
                afterglow: 1.0,
                picture_size: bemu::display::PictureSize::default(),
                hardware: true,
                window: None,
                gfx: None,
                held: HashMap::new(),
                placed: HashMap::new(),
                typed: Vec::new(),
                repeated: Vec::new(),
                modifier: Modifier::default(),
                shortcuts: Shortcuts::default(),
                chord_asked: false,
                presses: Vec::new(),
                #[cfg(all(feature = "gui", target_os = "macos"))]
                menu: None,
                dropped: Vec::new(),
                pressed: Vec::new(),
                joysticks: Joysticks::default(),
                mouse: MouseTrack::default(),
                capture_wanted: false,
                captured: false,
                gilrs: Gilrs::new().ok(),
                pads: [None; 4],
                dpad: [[false; 4]; 4],
                closed: false,
                error: None,
                fullscreen: false,
                modifiers: ModifiersState::empty(),
                refreshes_per_frame: None,
                mode_paced: false,
                rate_said: None,
                rate_outrun: None,
                #[cfg(target_os = "macos")]
                rate_switcher: None,
                #[cfg(target_os = "macos")]
                rate_asked: false,
                wanted_fullscreen: None,
                views: HashMap::new(),
                wanted_views: Vec::new(),
                closed_views: Vec::new(),
                ui: ui.map(|ctx| UiLayer {
                    ctx,
                    state: None,
                    painter: None,
                    output: None,
                    shapes: Vec::new(),
                    pixels_per_point: 1.0,
                    picture: None,
                }),
            },
            frame_time: None,
            deadline: Instant::now(),
            speed_factor: false,
            presents: 0,
            timed: (0, Instant::now()),
        };
        // the window and the GPU come up on the first events
        for _ in 0..100 {
            frontend.pump();
            if frontend.app.gfx.is_some() || frontend.app.error.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        match frontend.app.error.take() {
            Some(e) => Err(e),
            None if frontend.app.gfx.is_none() => Err("the window did not open".to_owned()),
            None => Ok(frontend),
        }
    }

    fn pump(&mut self) {
        if let PumpStatus::Exit(_) = self
            .event_loop
            .pump_app_events(Some(Duration::ZERO), &mut self.app)
        {
            self.app.closed = true;
        }
    }

    /// Wait for the end of the frame when the rate is capped (not on a screen at a multiple
    /// of 50 Hz: the vertical sync, FIFO, does it).
    fn pace(&mut self) {
        // the vertical sync paces the real speed only: 25 % or 200 % go by the clock
        if self.app.refreshes_per_frame.is_some() && !self.speed_factor {
            // a present that didn't wait for the refresh (a hidden window, another Space):
            // the clock's frame, so that the emulation doesn't run free
            const FRAME: Duration = Duration::from_millis(20);
            let took = self.deadline.elapsed();
            if took < FRAME / 2 {
                std::thread::sleep(FRAME - took);
            }
            self.deadline = Instant::now();
            return;
        }
        if let Some(frame_time) = self.frame_time {
            self.deadline += frame_time;
            let now = Instant::now();
            if self.deadline > now {
                std::thread::sleep(self.deadline - now);
            } else {
                self.deadline = now;
            }
        }
    }

    fn gfx(&mut self) -> Result<&mut Gfx, String> {
        self.app.gfx.as_mut().ok_or_else(|| "no window".to_owned())
    }
}

impl Frontend for WinitGpuFrontend {
    fn set_shortcuts(&mut self, shortcuts: &Shortcuts, asked: bool) {
        self.app.shortcuts = shortcuts.clone();
        self.app.chord_asked = asked;
    }

    fn take_presses(&mut self) -> Vec<Press> {
        std::mem::take(&mut self.app.presses)
    }

    fn is_open(&self) -> bool {
        !self.app.closed
    }

    fn keep_open(&mut self) -> bool {
        self.app.closed = self.app.gfx.is_none();
        !self.app.closed
    }

    fn shows_after_close(&self) -> bool {
        self.app.gfx.is_some()
    }

    fn set_speed_factor(&mut self, on: bool) {
        self.speed_factor = on;
    }

    fn paced_by_refresh(&self) -> bool {
        self.app.refreshes_per_frame.is_some() && !self.speed_factor
    }

    fn set_target_fps(&mut self, fps: usize) {
        self.frame_time = (fps > 0).then(|| Duration::from_secs_f64(1.0 / fps as f64));
        self.deadline = Instant::now();
    }

    fn knows_key_places(&self) -> bool {
        true
    }

    #[cfg(all(feature = "gui", target_os = "macos"))]
    fn has_system_menu(&self) -> bool {
        self.app.menu.is_some()
    }

    #[cfg(all(feature = "gui", target_os = "macos"))]
    fn take_menu_actions(&mut self) -> Vec<bemu::ui::MenuAction> {
        self.app.menu.as_mut().map_or(Vec::new(), |menu| menu.take_actions())
    }

    #[cfg(all(feature = "gui", target_os = "macos"))]
    fn set_system_menu(&mut self, menus: &mut dyn FnMut() -> Vec<bemu::ui::SystemItem>) {
        if let Some(menu) = &mut self.app.menu {
            menu.show(menus);
        }
    }

    fn take_dropped(&mut self) -> Vec<std::path::PathBuf> {
        #[cfg(target_os = "macos")]
        self.app.dropped.extend(super::macos_app::take_opened());
        std::mem::take(&mut self.app.dropped)
    }

    fn poll_input(&mut self) -> HostInput {
        self.pump();
        let mut down: Vec<HostKey> = self.app.held.values().copied().collect();
        for key in self.app.pressed.drain(..) {
            if !down.contains(&key) {
                down.push(key);
            }
        }
        // poll gilrs for host joypads: buttons -> fire, axes -> digital direction
        if let Some(gilrs) = &mut self.app.gilrs {
            while let Some(gilrs::Event { id, event, .. }) = gilrs.next_event() {
                match event {
                    EventType::Connected => pad_came(&mut self.app.pads, id),
                    EventType::Disconnected => {
                        if let Some(slot) = pad_slot(&self.app.pads, id) {
                            self.app.pads[slot] = None;
                            self.app.dpad[slot] = [false; 4];
                            *stick(&mut self.app.joysticks, slot) = Default::default();
                        }
                    }
                    EventType::ButtonPressed(button, _) => {
                        let Some(slot) = pad_slot(&self.app.pads, id) else { continue };
                        let joy = stick(&mut self.app.joysticks, slot);
                        // the main button is Fire 2 (bit 4), the one of a one-button joystick
                        // (pin 6): the fire games and Amstrad Diagnostics read
                        match button {
                            gilrs::Button::South => joy.fire[1] = true,
                            gilrs::Button::East => joy.fire[0] = true,
                            gilrs::Button::West => joy.fire[2] = true,
                            _ => {}
                        }
                        match button {
                            gilrs::Button::DPadUp => self.app.dpad[slot][0] = true,
                            gilrs::Button::DPadDown => self.app.dpad[slot][1] = true,
                            gilrs::Button::DPadLeft => self.app.dpad[slot][2] = true,
                            gilrs::Button::DPadRight => self.app.dpad[slot][3] = true,
                            _ => {}
                        }
                    }
                    EventType::ButtonReleased(button, _) => {
                        let Some(slot) = pad_slot(&self.app.pads, id) else { continue };
                        let joy = stick(&mut self.app.joysticks, slot);
                        match button {
                            gilrs::Button::South => joy.fire[1] = false,
                            gilrs::Button::East => joy.fire[0] = false,
                            gilrs::Button::West => joy.fire[2] = false,
                            _ => {}
                        }
                        match button {
                            gilrs::Button::DPadUp => self.app.dpad[slot][0] = false,
                            gilrs::Button::DPadDown => self.app.dpad[slot][1] = false,
                            gilrs::Button::DPadLeft => self.app.dpad[slot][2] = false,
                            gilrs::Button::DPadRight => self.app.dpad[slot][3] = false,
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            // a gamepad that was plugged in before the window's first poll gets no Connected event
            for (id, _) in gilrs.gamepads() {
                pad_came(&mut self.app.pads, id);
            }
            // digital direction: one axis at a time, from current axis state
            for (id, gamepad) in gilrs.gamepads() {
                let Some(slot) = pad_slot(&self.app.pads, id) else { continue };
                let dpad = self.app.dpad[slot];
                let joy = stick(&mut self.app.joysticks, slot);
                let raw_x = gamepad.value(gilrs::Axis::LeftStickX) as f64;
                // gilrs has up positive; the joystick's Y is -1 for up
                let raw_y = -(gamepad.value(gilrs::Axis::LeftStickY) as f64);
                let dead = 0.5;
                let dx = if raw_x.abs() > dead {
                    raw_x.signum() as i8
                } else {
                    0
                };
                let dy = if raw_y.abs() > dead {
                    raw_y.signum() as i8
                } else {
                    0
                };
                if dx != 0 && dy != 0 {
                    if raw_x.abs() >= raw_y.abs() {
                        joy.x = dx;
                        joy.y = 0;
                    } else {
                        joy.x = 0;
                        joy.y = dy;
                    }
                } else {
                    joy.x = dx;
                    joy.y = dy;
                }
                // the d-pad's buttons, where the stick is centred
                if joy.x == 0 {
                    joy.x = i8::from(dpad[3]) - i8::from(dpad[2]);
                }
                if joy.y == 0 {
                    joy.y = i8::from(dpad[1]) - i8::from(dpad[0]);
                }
            }
        }
        HostInput {
            down,
            typed: std::mem::take(&mut self.app.typed),
            repeated: std::mem::take(&mut self.app.repeated),
            placed: self.app.placed.values().copied().collect(),
            joysticks: self.app.joysticks,
            mouse: self
                .app
                .mouse
                .take(self.app.placed_picture()),
        }
    }

    fn present(&mut self, _pixels: &[u32], _size: (usize, usize)) -> Result<(), String> {
        Err("this frontend draws the monitor's frames itself (present_frame)".to_owned())
    }

    fn direct(&self) -> bool {
        true
    }

    fn set_keys_shown(&mut self, strip: Option<RgbImage>) {
        if let Some(gfx) = &mut self.app.gfx {
            gfx.picture.set_keys(strip);
        }
    }

    fn present_frame(&mut self, frame: &RgbImage, mode: DisplayMode) -> Result<(), String> {
        self.presents = self.presents.wrapping_add(1);
        if self.presents.is_multiple_of(50) {
            self.app.follow_desktop_rate();
        }
        if !self.paced_by_refresh() {
            self.timed.0 = 0;
        } else if self.timed.0 == 0 {
            self.timed = (1, Instant::now());
        } else if self.timed.0 < 50 {
            self.timed.0 += 1;
        } else {
            if outruns_50_hz(self.timed.1.elapsed() / 50) {
                self.app.distrust_desktop_rate();
            }
            self.timed.0 = 0;
        }
        let picture_size = self.app.picture_size;
        let hardware = self.app.hardware;
        let size = self.app.window.as_ref().map(|w| w.inner_size());
        let gfx = self.gfx()?;
        gfx.picture.size = picture_size;
        gfx.picture.hardware = hardware;
        // the surface at the window's size now: one of the old size would be stretched
        if let Some(size) = size {
            gfx.resize(size.width, size.height);
        }
        gfx.picture.upload(&gfx.queue, frame);
        let gfx = self
            .app
            .gfx
            .as_mut()
            .ok_or_else(|| "no window".to_owned())?;
        let mut shown = gfx.draw(mode, false, self.app.ui.as_mut())?;
        // at 100 Hz (or more) the frame on each refresh of its own: the vertical sync paces 50
        // (the CRT's picture drawn by the first draw that was shown)
        let refreshes = if self.speed_factor {
            1
        } else {
            self.app.refreshes_per_frame.unwrap_or(1)
        };
        for _ in 1..refreshes {
            let gfx = self
                .app
                .gfx
                .as_mut()
                .ok_or_else(|| "no window".to_owned())?;
            shown |= gfx.draw(mode, shown, self.app.ui.as_mut())?;
        }
        self.pace();
        Ok(())
    }

    fn ui_input(&mut self) -> Option<egui::RawInput> {
        let window = self.app.window.as_ref()?;
        Some(
            self.app
                .ui
                .as_mut()?
                .state
                .as_mut()?
                .take_egui_input(window),
        )
    }

    fn set_ui_output(
        &mut self,
        mut output: egui::FullOutput,
        picture: Option<egui::Rect>,
        surround: [u8; 3],
    ) {
        let (Some(ui), Some(window)) = (self.app.ui.as_mut(), self.app.window.as_ref()) else {
            return;
        };
        if let Some(state) = &mut ui.state {
            state.handle_platform_output(window, std::mem::take(&mut output.platform_output));
        }
        ui.picture = picture;
        if let Some(gfx) = self.app.gfx.as_mut() {
            gfx.picture.surround = surround;
        }
        // textures not drawn yet are kept for the next draw
        if let Some(previous) = ui.output.take() {
            let mut textures = previous.textures_delta;
            textures.append(std::mem::take(&mut output.textures_delta));
            output.textures_delta = textures;
        }
        ui.output = Some(output);
    }

    fn has_view_windows(&self) -> bool {
        true
    }

    fn sync_view_windows(&mut self, views: &[bemu::ui::NativeView]) -> Vec<bemu::ui::WindowKey> {
        let closed = std::mem::take(&mut self.app.closed_views);
        self.app.wanted_views = views
            .iter()
            .filter(|view| !closed.contains(&view.key))
            .cloned()
            .collect();
        closed
    }

    fn view_geometry(&self, key: bemu::ui::WindowKey) -> Option<bemu::ui::workspace::Geometry> {
        self.app.views.get(&key)?.geometry
    }

    fn main_geometry(&mut self) -> Option<bemu::ui::workspace::Geometry> {
        let app = &mut self.app;
        if let Some(window) = &app.window {
            let as_it_is = !app.fullscreen
                && window.fullscreen().is_none()
                && !window.is_maximized()
                && !window.is_minimized().unwrap_or(false);
            let size = window.inner_size().to_logical::<f32>(window.scale_factor());
            // (Wayland does not say where a window is: its size alone is kept, from the corner)
            let position = window.outer_position().map_or([0, 0], |at| [at.x, at.y]);
            if as_it_is && size.width >= 1.0 && size.height >= 1.0 {
                app.main = Some(bemu::ui::workspace::Geometry {
                    position,
                    size: Some([size.width, size.height]),
                });
            }
        }
        app.main
    }

    fn view_point_on_main(&self, key: bemu::ui::WindowKey, pos: egui::Pos2) -> bool {
        let (Some(view), Some(main)) = (self.app.views.get(&key), self.app.window.as_ref()) else {
            return false;
        };
        let (Ok(origin), Ok(main_origin)) = (view.window.inner_position(), main.inner_position()) else {
            return false;
        };
        let scale = view.ctx.pixels_per_point();
        let x = f64::from(origin.x) + f64::from(pos.x * scale);
        let y = f64::from(origin.y) + f64::from(pos.y * scale);
        let size = main.inner_size();
        x >= f64::from(main_origin.x)
            && y >= f64::from(main_origin.y)
            && x < f64::from(main_origin.x) + f64::from(size.width)
            && y < f64::from(main_origin.y) + f64::from(size.height)
    }

    fn focus_view_window(&mut self, key: bemu::ui::WindowKey) {
        if let Some(view) = self.app.views.get(&key) {
            view.window.set_minimized(false);
            view.window.set_visible(true);
            view.window.focus_window();
        }
    }

    fn view_input(&mut self, key: bemu::ui::WindowKey) -> Option<egui::RawInput> {
        let view = self.app.views.get_mut(&key)?;
        Some(view.state.take_egui_input(&view.window))
    }

    fn set_view_output(&mut self, key: bemu::ui::WindowKey, output: egui::FullOutput, wanted: egui::Vec2) {
        if let (Some(view), Some(gfx)) = (self.app.views.get_mut(&key), self.app.gfx.as_ref()) {
            let zoom = view.ctx.zoom_factor();
            view.fit(wanted, zoom);
            view.draw(gfx, output);
        }
    }

    fn set_picture_size(&mut self, size: bemu::display::PictureSize) {
        self.app.picture_size = size;
        if let Some(gfx) = &mut self.app.gfx {
            gfx.picture.size = size;
        }
    }

    fn set_hardware(&mut self, on: bool) {
        self.app.hardware = on;
    }

    fn renderer(&self) -> Option<String> {
        let gfx = self.app.gfx.as_ref()?;
        Some(gfx.picture.renderer().to_owned()).filter(|r| !r.is_empty())
    }

    fn set_curvature(&mut self, curvature: f32) {
        if let Some(gfx) = &mut self.app.gfx {
            if gfx.curvature != curvature {
                // the CRT pass is made again with its new glass, at the next frame
                gfx.curvature = curvature;
            }
        }
    }

    fn set_afterglow(&mut self, afterglow: f32) {
        self.app.afterglow = afterglow;
        if let Some(gfx) = &mut self.app.gfx {
            gfx.picture.set_afterglow(afterglow);
        }
    }

    fn clipboard_text(&mut self) -> Option<String> {
        self.app.ui.as_mut()?.state.as_mut()?.clipboard_text()
    }

    fn set_fullscreen(&mut self, on: bool) {
        if on != self.fullscreen() {
            self.app.wanted_fullscreen = Some(on);
            self.pump();
        }
    }

    fn fullscreen(&self) -> bool {
        self.app.fullscreen
    }

    fn set_pointer_capture(&mut self, wanted: bool) {
        self.app.capture_wanted = wanted;
        if !wanted {
            self.app.release_pointer();
        }
    }

    fn pointer_captured(&self) -> bool {
        self.app.captured
    }
}

/// The gamepad `id` takes the first free place, if it has none.
fn pad_came(pads: &mut [Option<GamepadId>; 4], id: GamepadId) {
    if pad_slot(pads, id).is_none() {
        if let Some(free) = pads.iter_mut().find(|pad| pad.is_none()) {
            *free = Some(id);
        }
    }
}

fn pad_slot(pads: &[Option<GamepadId>; 4], id: GamepadId) -> Option<usize> {
    pads.iter().position(|pad| *pad == Some(id))
}

/// The joystick of the gamepad in the place `slot`.
fn stick(joysticks: &mut Joysticks, slot: usize) -> &mut bemu::joystick::JoystickState {
    match slot {
        0 => &mut joysticks.joy0,
        1 => &mut joysticks.joy1,
        more => &mut joysticks.more[more - 2],
    }
}

#[cfg(test)]
mod test {
    use super::{MouseButton, MouseTrack, PendingTextures};

    fn image_delta(pos: Option<[usize; 2]>) -> egui::epaint::ImageDelta {
        let image = egui::ColorImage::new([2, 2], vec![egui::Color32::WHITE; 4]);
        match pos {
            Some(pos) => {
                egui::epaint::ImageDelta::partial(pos, image, egui::TextureOptions::LINEAR)
            }
            None => egui::epaint::ImageDelta::full(image, egui::TextureOptions::LINEAR),
        }
    }

    #[test]
    fn skipped_view_frames_keep_texture_allocation_and_updates() {
        let id = egui::TextureId::Managed(0);
        let mut pending = PendingTextures::default();
        for pos in [None, Some([2, 0]), Some([4, 0])] {
            let mut delta = egui::TexturesDelta::default();
            delta.push(id, image_delta(pos));
            pending.append(delta);
        }
        let mut textures = pending.take();
        let updates = textures.set.get(&id).unwrap();
        assert_eq!(
            updates.iter().map(|delta| delta.pos).collect::<Vec<_>>(),
            [None, Some([2, 0]), Some([4, 0])]
        );
        assert!(pending.take().is_empty());
        textures.clear();

        let mut new_allocation = egui::TexturesDelta::default();
        new_allocation.push(id, image_delta(None));
        pending.append(new_allocation);
        let mut freed = egui::TexturesDelta::default();
        freed.free(id);
        pending.append(freed);
        let mut textures = pending.take();
        assert!(!textures.set.contains_key(&id));
        assert!(textures.free.contains(&id));
        textures.clear();

        let mut abandoned = egui::TexturesDelta::default();
        abandoned.push(id, image_delta(None));
        pending.append(abandoned);
        drop(pending);
    }

    #[test]
    fn skipped_view_texture_updates_can_be_painted() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = bemu::display::wait_for(
            instance.request_adapter(&wgpu::RequestAdapterOptions::default()),
        ) else {
            eprintln!("skipped: no GPU adapter");
            return;
        };
        let (device, queue) =
            bemu::display::wait_for(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .unwrap();
        let id = egui::TextureId::Managed(0);
        let mut pending = PendingTextures::default();
        for pos in [None, Some([0, 0])] {
            let mut delta = egui::TexturesDelta::default();
            delta.push(id, image_delta(pos));
            pending.append(delta);
        }
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let ctx = egui::Context::default();
        let mut initial_output = ctx.run_ui(egui::RawInput::default(), |_| {});
        initial_output.textures_delta.clear();
        let mut painter = bemu::ui::Painter::new(&device, format);
        let mut textures = pending.take();
        painter.paint_shapes(
            &device,
            &queue,
            &mut encoder,
            &view,
            [4, 4],
            &ctx,
            vec![],
            1.0,
            &mut textures,
        );
        assert!(textures.is_empty());
        queue.submit([encoder.finish()]);
    }

    #[test]
    fn a_window_is_fitted_until_the_user_resizes_it() {
        use super::Fitting;
        let content = egui::vec2(803.0, 415.0);
        let mut fitting = Fitting::new(true, egui::vec2(460.0, 520.0));
        assert_eq!(fitting.request(content), Some(content));
        // the window's first size, reported late (macOS): not the user's
        fitting.resized(egui::vec2(460.0, 520.0));
        assert!(fitting.enabled);
        // the size asked, reached
        fitting.resized(egui::vec2(803.0, 415.0));
        assert!(fitting.enabled);
        // the content grows: fitted again; a scroll bar's few pixels are left
        assert_eq!(fitting.request(egui::vec2(803.0, 417.0)), None);
        assert!(fitting.request(egui::vec2(803.0, 600.0)).is_some());
        fitting.resized(egui::vec2(803.0, 600.0));
        // the user resizes it: it keeps that size
        fitting.resized(egui::vec2(500.0, 300.0));
        assert!(!fitting.enabled);
        assert_eq!(fitting.request(egui::vec2(900.0, 900.0)), None);
    }

    /// The window's first size reported long after (a first frame that took a second, as
    /// macOS compiling its shaders): still fitted.
    #[test]
    fn a_late_report_of_the_first_size_is_not_the_user() {
        use super::Fitting;
        let mut fitting = Fitting::new(true, egui::vec2(460.0, 520.0));
        fitting.request(egui::vec2(803.0, 415.0));
        // what was asked is not reached yet, half a second is over
        fitting.pending = None;
        fitting.resized(egui::vec2(460.0, 520.0));
        assert!(fitting.enabled, "{fitting:?}");
        fitting.resized(egui::vec2(803.0, 415.0));
        // a grown content, then the previous size reported late
        fitting.request(egui::vec2(803.0, 600.0));
        fitting.pending = None;
        fitting.resized(egui::vec2(803.0, 415.0));
        assert!(fitting.enabled, "{fitting:?}");
        // a size neither: the user's
        fitting.resized(egui::vec2(600.0, 300.0));
        assert!(!fitting.enabled);
    }

    /// A picture of 768x544 window pixels at (100, 50).
    const PLACED: Option<[f32; 4]> = Some([100.0, 50.0, 768.0, 544.0]);

    #[test]
    fn the_mouse_moves_on_the_picture() {
        let mut mouse = MouseTrack::default();
        mouse.moved((200.0, 200.0), false);
        mouse.moved((220.0, 190.0), false);
        let host = mouse.take(PLACED);
        // in the picture's widths and heights
        assert_eq!((host.dx, host.dy), (20.0 / 768.0, -10.0 / 544.0));
        assert_eq!(host.moved_in_pixels(), (10.0, -5.0), "10 mode 1 pixels, 5 lines");
        assert_eq!(host.at, Some((120.0 / 768.0, 140.0 / 544.0)));
        assert_eq!(mouse.take(PLACED).dx, 0.0, "taken");
    }

    #[test]
    fn the_interface_keeps_its_moves_and_clicks() {
        let mut mouse = MouseTrack::default();
        mouse.moved((200.0, 200.0), true);
        mouse.moved((300.0, 200.0), true);
        mouse.button(MouseButton::Left, true, true);
        let host = mouse.take(PLACED);
        assert_eq!((host.dx, host.at, host.buttons), (0.0, None, [false; 3]));
    }

    #[test]
    fn a_click_between_two_polls_counts() {
        let mut mouse = MouseTrack::default();
        mouse.moved((200.0, 200.0), false);
        mouse.button(MouseButton::Right, true, false);
        mouse.button(MouseButton::Right, false, false);
        assert_eq!(mouse.take(PLACED).buttons, [false, true, false]);
        assert_eq!(mouse.take(PLACED).buttons, [false; 3]);
        // off the picture: not on the CPC's screen
        mouse.moved((10.0, 10.0), false);
        assert_eq!(mouse.take(PLACED).at, None);
    }

    #[test]
    fn a_captured_mouse_moves_by_its_raw_moves() {
        let mut mouse = MouseTrack::default();
        mouse.moved((200.0, 200.0), false);
        assert!(mouse.on_picture(PLACED), "a click there captures the pointer");
        mouse.moved((50.0, 200.0), false);
        assert!(!mouse.on_picture(PLACED), "left of the picture");
        mouse.take(PLACED);
        // captured: the raw moves, wherever the pointer is
        mouse.moved_by((8.0, -4.0));
        mouse.moved_by((8.0, 0.0));
        let host = mouse.take(PLACED);
        assert_eq!(host.moved_in_pixels(), (8.0, -2.0), "16 window pixels: 8 mode 1 ones");
    }
}
