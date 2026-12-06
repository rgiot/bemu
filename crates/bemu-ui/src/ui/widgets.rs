//! Small pieces the debugger's windows share: colour swatches, the ink picker, a register's
//! go-to buttons.

/// The colour of firmware ink `firmware` (0-26).
pub(crate) fn ink_color(firmware: u8) -> egui::Color32 {
    let levels = bemu_chips::ga::RgbLevels::from(bemu_chips::ga::Ink::from(firmware.min(26)));
    let byte = |level: f32| (level * 255.0 / 100.0).round().clamp(0.0, 255.0) as u8;
    egui::Color32::from_rgb(byte(levels.r()), byte(levels.g()), byte(levels.b()))
}

/// A coloured cell to click, outlined when `outlined` (or hovered).
pub(crate) fn swatch(ui: &mut egui::Ui, color: egui::Color32, outlined: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(20.0, 16.0), egui::Sense::click());
    ui.painter().rect_filled(rect, 2.0, color);
    let stroke = if outlined || response.hovered() {
        egui::Stroke::new(2.0_f32, ui.visuals().selection.stroke.color)
    } else {
        egui::Stroke::new(1.0_f32, ui.visuals().weak_text_color())
    };
    ui.painter()
        .rect_stroke(rect, 2.0, stroke, egui::StrokeKind::Outside);
    response
}

/// What the ink picker gave.
pub(crate) enum Picked {
    Ink(u8),
    /// Back to what it was (the Gate Array's).
    Reset,
}

/// A swatch of ink `ink` that opens, on a click, the 27 inks on two lines (under it, over the
/// rest of the window) and "Its own" when `resettable`. `id` keeps the open picker apart from the
/// others of the window.
pub(crate) fn ink_picker(
    ui: &mut egui::Ui,
    id: egui::Id,
    ink: u8,
    outlined: bool,
    resettable: bool,
    tooltip: &str,
) -> Option<Picked> {
    colour_picker(ui, id, ink_color(ink), outlined, resettable, tooltip)
}

/// [`ink_picker`] for a swatch of any colour (a CPC+'s 12-bit one): the 27 inks to pick from.
pub(crate) fn colour_picker(
    ui: &mut egui::Ui,
    id: egui::Id,
    colour: egui::Color32,
    outlined: bool,
    resettable: bool,
    tooltip: &str,
) -> Option<Picked> {
    let response = swatch(ui, colour, outlined).on_hover_text(tooltip);
    let open_id = id.with("open");
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    if response.clicked() {
        open = !open;
    }
    let mut picked = None;
    if open {
        let area = egui::Area::new(id.with("inks"))
            .order(egui::Order::Foreground)
            .fixed_pos(response.rect.left_bottom() + egui::vec2(0.0, 4.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                    // 27 inks: 14 then 13
                    for row in [0..14u8, 14..27] {
                        ui.horizontal(|ui| {
                            for ink in row {
                                if swatch(ui, ink_color(ink), false)
                                    .on_hover_text(format!("ink {ink}"))
                                    .clicked()
                                {
                                    picked = Some(Picked::Ink(ink));
                                }
                            }
                        });
                    }
                    if resettable && ui.small_button("Its own").clicked() {
                        picked = Some(Picked::Reset);
                    }
                });
            });
        // a choice, or a click elsewhere, closes it
        let clicked_elsewhere =
            ui.input(|i| i.pointer.any_click()) && !area.response.hovered() && !response.clicked();
        if picked.is_some() || clicked_elsewhere {
            open = false;
        }
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    picked
}

/// The addresses ACE's memory and disassembly windows go to: the registers that point (and
/// the shadow ones), the screen's start (the CRTC's R12/R13) and the address it outputs now.
pub(crate) fn goto_buttons(ui: &mut egui::Ui, mb: &bemu_core::motherboard::Motherboard) -> Option<u16> {
    use bemu_chips::z80::{HasValue, Reg16};
    let cpu = mb.cpu();
    let crtc = mb.crtc();
    let registers = crtc.registers();
    let video_base =
        cpclib_dap::inspect::crtc_screen_start_address(registers[12], registers[13]) as u16;
    let ma = crtc.vma();
    let raster = crtc.counters().vlc & 7;
    let video_now = ((ma >> 12) & 3) * 0x4000 + ((ma & 0x3ff) << 1) + u16::from(raster) * 0x800;
    let mut chosen = None;
    let mut button = |ui: &mut egui::Ui, name: &str, value: u16| {
        if ui
            .small_button(name)
            .on_hover_text(format!("&{value:04X}"))
            .clicked()
        {
            chosen = Some(value);
        }
    };
    ui.horizontal(|ui| {
        for (name, reg) in [("BC", Reg16::Bc), ("DE", Reg16::De), ("HL", Reg16::Hl)] {
            button(ui, name, cpu.reg16(reg).value());
        }
        for (name, reg) in [
            ("BC'", Reg16::Bc2),
            ("DE'", Reg16::De2),
            ("HL'", Reg16::Hl2),
        ] {
            button(ui, name, cpu.reg16(reg).value());
        }
        ui.separator();
        for (name, reg) in [
            ("IX", Reg16::Ix),
            ("IY", Reg16::Iy),
            ("SP", Reg16::Sp),
            ("PC", Reg16::Pc),
        ] {
            button(ui, name, cpu.reg16(reg).value());
        }
        ui.separator();
        button(ui, "Video base", video_base);
        button(ui, "Video now", video_now);
    });
    chosen
}

/// A separator that takes no width: in a column, a line across what is shown of the window
/// (the window is sized to its content: a `ui.separator()` would take the window's whole width
/// and keep it from ever getting narrower); in a row, the usual one.
pub fn rule(ui: &mut egui::Ui) {
    if ui.layout().main_dir().is_horizontal() {
        ui.separator();
        return;
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(0.0, 6.0), egui::Sense::hover());
    let clip = ui.clip_rect();
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter()
        .hline(clip.left()..=clip.right(), rect.center().y, stroke);
}

/// The icon of a run control, drawn (the fonts have no play / pause glyphs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Run,
    Pause,
    /// A step: a bar and a triangle.
    Step,
}

/// Paint `icon` in `rect` with `color`.
pub(crate) fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: egui::Color32) {
    let c = rect.center();
    let h = rect.height().min(rect.width()) * 0.5;
    match icon {
        Icon::Run => {
            let points = vec![
                c + egui::vec2(-0.45 * h, -0.6 * h),
                c + egui::vec2(0.6 * h, 0.0),
                c + egui::vec2(-0.45 * h, 0.6 * h),
            ];
            painter.add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
        }
        Icon::Pause => {
            for x in [-0.35 * h, 0.35 * h] {
                painter.rect_filled(
                    egui::Rect::from_center_size(c + egui::vec2(x, 0.0), egui::vec2(0.3 * h, 1.2 * h)),
                    1.0,
                    color,
                );
            }
        }
        Icon::Step => {
            let points = vec![
                c + egui::vec2(-0.6 * h, -0.55 * h),
                c + egui::vec2(0.3 * h, 0.0),
                c + egui::vec2(-0.6 * h, 0.55 * h),
            ];
            painter.add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
            painter.rect_filled(
                egui::Rect::from_center_size(c + egui::vec2(0.5 * h, 0.0), egui::vec2(0.22 * h, 1.1 * h)),
                0.0,
                color,
            );
        }
    }
}

/// A button with a drawn icon before its label.
pub(crate) fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    enabled: bool,
) -> egui::Response {
    // room for the icon: spaces before the label
    let response = ui.add_enabled(enabled, egui::Button::new(format!("     {label}")));
    let size = ui.text_style_height(&egui::TextStyle::Button);
    let left = response.rect.left() + ui.spacing().button_padding.x;
    let rect = egui::Rect::from_min_size(
        egui::pos2(left, response.rect.center().y - size / 2.0),
        egui::vec2(size, size),
    );
    let color = if enabled {
        ui.visuals().widgets.style(&response).text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    paint_icon(ui.painter(), rect, icon, color);
    response
}
