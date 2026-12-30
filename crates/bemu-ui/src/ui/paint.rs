//! Draws the interface with wgpu, over what is already in the target (the picture).

/// egui's renderer, on the device of the window or the page.
pub struct Painter {
    renderer: egui_wgpu::Renderer,
    /// Not used any more, but by the last frame drawn: destroyed once it is submitted, so when the
    /// next one is drawn.
    freed: Vec<egui::TextureId>,
}

impl Painter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self {
            renderer: egui_wgpu::Renderer::new(
                device,
                format,
                egui_wgpu::RendererOptions::default(),
            ),
            freed: Vec::new(),
        }
    }

    /// Draw `output` (from [`Gui::run`](super::Gui::run)) on `view`, `size` pixels, keeping what
    /// is there.
    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: [u32; 2],
        ctx: &egui::Context,
        mut output: egui::FullOutput,
    ) {
        self.paint_shapes(
            device,
            queue,
            encoder,
            view,
            size,
            ctx,
            output.shapes,
            output.pixels_per_point,
            &mut output.textures_delta,
        );
    }

    /// Draw `shapes` at `pixels_per_point`, after `textures`' updates (a frame drawn again on
    /// another refresh gives the same shapes with no update).
    #[allow(clippy::too_many_arguments)]
    pub fn paint_shapes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: [u32; 2],
        ctx: &egui::Context,
        shapes: Vec<egui::epaint::ClippedShape>,
        pixels_per_point: f32,
        textures: &mut egui::TexturesDelta,
    ) {
        for id in self.freed.drain(..) {
            self.renderer.free_texture(&id);
        }
        let jobs = ctx.tessellate(shapes, pixels_per_point);
        for (id, deltas) in &textures.set {
            for delta in deltas {
                self.renderer.update_texture(device, queue, *id, delta);
            }
        }
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point,
        };
        let commands = self
            .renderer
            .update_buffers(device, queue, encoder, &jobs, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            self.renderer.render(&mut pass, &jobs, &screen);
        }
        if !commands.is_empty() {
            queue.submit(commands);
        }
        self.freed.extend(textures.free.iter().copied());
        textures.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    /// What the device without a card answers: it never waits.
    fn now<T>(answer: impl std::future::Future<Output = T>) -> T {
        let mut answer = std::pin::pin!(answer);
        match answer.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
            std::task::Poll::Ready(answer) => answer,
            std::task::Poll::Pending => panic!("not answered at once"),
        }
    }

    /// A device that draws nothing, but checks what it is asked, and a target of 1400x900.
    fn nothing_drawn() -> (wgpu::Device, wgpu::Queue, wgpu::TextureView) {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::NOOP;
        descriptor.backend_options.noop.enable = true;
        let instance = wgpu::Instance::new(descriptor);
        let adapter =
            now(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap();
        let (device, queue) =
            now(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 1400, height: 900, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        (device, queue, view)
    }

    /// A docked window closed leaves its pictures in the frame that closes it: they are still there
    /// when the frame is submitted. (On wgpu's own backend that draws nothing: it checks the same.)
    #[test]
    fn a_texture_freed_by_a_frame_is_there_until_it_is_submitted() {
        let (device, queue, view) = nothing_drawn();
        let ctx = egui::Context::default();
        let mut painter = Painter::new(&device, FORMAT);
        let mut picture = None;
        for frame in 0..3 {
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                if frame < 2 {
                    let picture = picture.get_or_insert_with(|| {
                        let image = egui::ColorImage::filled([8, 8], egui::Color32::RED);
                        ui.ctx().load_texture("picture", image, egui::TextureOptions::default())
                    });
                    ui.image(&*picture);
                }
                if frame == 1 {
                    picture = None;
                }
            });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            // (an error of wgpu panics)
            painter.paint(&device, &queue, &mut encoder, &view, [1400, 900], &ctx, output);
            assert_eq!(painter.freed.len(), usize::from(frame == 1));
            queue.submit([encoder.finish()]);
        }
    }

    /// The texts drawn, and where.
    fn tabs(shape: &egui::Shape, texts: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => texts.push((text.galley.text().to_owned(), text.galley.rect.translate(text.pos.to_vec2()))),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| tabs(shape, texts)),
            _ => {}
        }
    }

    /// The visible docked window is closed by the button of its tab, the others being tabs that were
    /// never drawn; then each of them.
    #[test]
    fn docked_windows_are_closed_by_their_tabs() {
        use crate::ui::{Gui, ViewKey};
        use bemu_commands::commands::{Arrange, HostRequest, HostSettings, View};
        let (device, queue, view) = nothing_drawn();
        let target = crate::ui::tests::Target(Default::default(), bemu_commands::commands::debugger(), HostSettings::default());
        let mut bus = bemu_commands::commands::CommandBus::default();
        let mut gui = Gui::new();
        gui.set_native_views(true);
        let views = [View::Screen, View::MemoryMap, View::Disc, View::Crtc, View::Printer];
        for view in views {
            gui.handle(&HostRequest::OpenAt(view, "a".into()));
        }
        gui.handle(&HostRequest::Arrange(Arrange::DockAll));
        let mut painter = Painter::new(&device, FORMAT);
        let mut time = 0.0;
        // a frame, submitted: the textures it freed, and where `title` is
        let mut draw = |gui: &mut Gui, events: Vec<egui::Event>, title: &str| {
            time += 0.02;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            let output = gui.run(raw, &target, &mut bus);
            let mut texts = Vec::new();
            for clipped in &output.shapes {
                tabs(&clipped.shape, &mut texts);
            }
            let tab = texts.iter().find(|(text, _)| text == title).map(|(_, rect)| *rect);
            let ctx = gui.context().clone();
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            painter.paint(&device, &queue, &mut encoder, &view, [1400, 900], &ctx, output);
            queue.submit([encoder.finish()]);
            (painter.freed.len(), tab, texts)
        };
        let mut freed = 0;
        for view in views {
            let key = ViewKey::of(view);
            gui.open(key);
            let title = gui.windows.title(key);
            draw(&mut gui, Vec::new(), &title);
            draw(&mut gui, Vec::new(), &title);
            let (_, tab, texts) = draw(&mut gui, Vec::new(), &title);
            let tab = tab.unwrap_or_else(|| panic!("no tab {title} among {texts:?}"));
            // the button follows the title
            let pos = tab.right_center() + egui::vec2(10.0, 0.0);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(&mut gui, vec![egui::Event::PointerMoved(pos)], &title);
            draw(&mut gui, vec![button(true)], &title);
            freed += draw(&mut gui, vec![button(false)], &title).0;
            assert!(!gui.views.contains(&key), "{title} is closed");
            draw(&mut gui, Vec::new(), &title);
        }
        assert!(freed > 0, "no window had a texture");
    }
}
