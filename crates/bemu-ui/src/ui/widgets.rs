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
    let registers = mb.crtc_registers();
    let video_base =
        cpclib_dap::inspect::crtc_screen_start_address(registers[12], registers[13]) as u16;
    let ma = mb.crtc_vma();
    let raster = mb.crtc_counters().vlc & 7;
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

/// What went wrong, in the error colour.
pub(crate) fn error(ui: &mut egui::Ui, text: impl Into<egui::RichText>) -> egui::Response {
    ui.colored_label(ui.visuals().error_fg_color, text)
}

/// What to mind, in the warning colour.
pub(crate) fn warning(ui: &mut egui::Ui, text: impl Into<egui::RichText>) -> egui::Response {
    ui.colored_label(ui.visuals().warn_fg_color, text)
}

/// A separator that takes no width: in a column, a line across what is shown of the window
/// (the window is sized to its content: a `ui.separator()` would take the window's whole width
/// and keep it from ever getting narrower); in a row, the usual one. In a column narrower than
/// the window (a cell of a grid, a column beside another), the line stays in the column.
pub fn rule(ui: &mut egui::Ui) {
    if ui.layout().main_dir().is_horizontal() {
        ui.separator();
        return;
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(0.0, 6.0), egui::Sense::hover());
    let span = rule_span(ui.clip_rect().x_range(), ui.max_rect().x_range());
    let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter().hline(span, rect.center().y, stroke);
}

/// Where a [`rule`] is drawn: across `clip` (what is shown of the window, its margins too), or
/// from and to the edges of `column` (the room of the rule's own column) that are well inside.
fn rule_span(clip: egui::Rangef, column: egui::Rangef) -> egui::Rangef {
    // (a window's own column is its margin inside the clip: the line still goes edge to edge)
    const MARGIN: f32 = 16.0;
    let min = if column.min > clip.min + MARGIN { column.min } else { clip.min };
    let max = if column.max < clip.max - MARGIN { column.max } else { clip.max };
    egui::Rangef::new(min, max.max(min))
}

/// The icons the debugger's buttons draw (the fonts have no such glyphs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Icon {
    Run,
    Pause,
    /// Into: an arrow down to a bar.
    Step,
    /// Over: an arc over a dot.
    StepOver,
    /// Out: an arrow up from a bar.
    StepOut,
    /// A frame: a screen.
    Frame,
    /// Back an instruction: a bar, a triangle pointing to it.
    #[cfg_attr(not(feature = "rewind"), allow(dead_code))]
    Back,
    /// Back a raster line: an arrow pointing left over a line.
    #[cfg_attr(not(feature = "rewind"), allow(dead_code))]
    BackLine,
    /// Back a frame: a screen, a triangle pointing left in it.
    #[cfg_attr(not(feature = "rewind"), allow(dead_code))]
    BackFrame,
    /// Back to the previous breakpoint (a run backwards): two triangles pointing left.
    #[cfg_attr(not(feature = "rewind"), allow(dead_code))]
    BackBreakpoint,
    /// The machine's past kept: a clock, an arrow turning back around it.
    #[cfg_attr(not(feature = "rewind"), allow(dead_code))]
    Past,
}

/// Draw `icon` in `rect` (a square), in `color`.
pub(crate) fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: egui::Color32) {
    let c = rect.center();
    let h = rect.height().min(rect.width()) * 0.5;
    let stroke = egui::Stroke::new((h * 0.22).max(1.2), color);
    let p = |x: f32, y: f32| c + egui::vec2(x * h, y * h);
    let arrow = |painter: &egui::Painter, tip: egui::Pos2, down: bool| {
        let d = if down { -1.0 } else { 1.0 };
        painter.add(egui::Shape::convex_polygon(
            vec![
                tip,
                tip + egui::vec2(-0.42 * h, 0.42 * h * d),
                tip + egui::vec2(0.42 * h, 0.42 * h * d),
            ],
            color,
            egui::Stroke::NONE,
        ));
    };
    match icon {
        Icon::Run => {
            painter.add(egui::Shape::convex_polygon(
                vec![p(-0.5, -0.75), p(0.75, 0.0), p(-0.5, 0.75)],
                color,
                egui::Stroke::NONE,
            ));
        }
        Icon::Pause => {
            for x in [-0.38, 0.38] {
                painter.rect_filled(
                    egui::Rect::from_center_size(p(x, 0.0), egui::vec2(0.36 * h, 1.5 * h)),
                    1.0,
                    color,
                );
            }
        }
        Icon::Step => {
            painter.line_segment([p(0.0, -0.85), p(0.0, 0.2)], stroke);
            arrow(painter, p(0.0, 0.55), true);
            painter.line_segment([p(-0.7, 0.85), p(0.7, 0.85)], stroke);
        }
        Icon::StepOut => {
            painter.line_segment([p(0.0, 0.5), p(0.0, -0.3)], stroke);
            arrow(painter, p(0.0, -0.85), false);
            painter.line_segment([p(-0.7, 0.85), p(0.7, 0.85)], stroke);
        }
        Icon::StepOver => {
            let points: Vec<egui::Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
                    p(0.6 * a.cos(), 0.15 + 0.6 * a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(points, stroke));
            arrow(painter, p(0.6, 0.45), true);
            painter.circle_filled(p(0.0, 0.75), 0.18 * h, color);
        }
        Icon::Frame => {
            painter.rect_stroke(
                egui::Rect::from_center_size(p(0.0, -0.1), egui::vec2(1.6 * h, 1.2 * h)),
                1.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.line_segment([p(-0.4, 0.85), p(0.4, 0.85)], stroke);
        }
        Icon::Back => {
            painter.line_segment([p(-0.7, -0.7), p(-0.7, 0.7)], stroke);
            painter.add(egui::Shape::convex_polygon(
                vec![p(-0.45, 0.0), p(0.7, -0.7), p(0.7, 0.7)],
                color,
                egui::Stroke::NONE,
            ));
        }
        Icon::BackLine => {
            painter.line_segment([p(0.8, -0.2), p(-0.2, -0.2)], stroke);
            painter.add(egui::Shape::convex_polygon(
                vec![p(-0.8, -0.2), p(-0.2, -0.65), p(-0.2, 0.25)],
                color,
                egui::Stroke::NONE,
            ));
            painter.line_segment([p(-0.8, 0.7), p(0.8, 0.7)], stroke);
        }
        Icon::BackFrame => {
            painter.rect_stroke(
                egui::Rect::from_center_size(p(0.0, -0.1), egui::vec2(1.6 * h, 1.2 * h)),
                1.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![p(-0.35, -0.1), p(0.3, -0.45), p(0.3, 0.25)],
                color,
                egui::Stroke::NONE,
            ));
            painter.line_segment([p(-0.4, 0.85), p(0.4, 0.85)], stroke);
        }
        Icon::BackBreakpoint => {
            for x in [-0.75, 0.05] {
                painter.add(egui::Shape::convex_polygon(
                    vec![p(x, 0.0), p(x + 0.7, -0.65), p(x + 0.7, 0.65)],
                    color,
                    egui::Stroke::NONE,
                ));
            }
        }
        Icon::Past => {
            // most of a circle, open at the top left, its arrow head there turning back
            let r = 0.78;
            let points: Vec<egui::Pos2> = (0..=20)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 - 0.6 + (i as f32 / 20.0) * 5.4;
                    p(r * a.cos(), r * a.sin())
                })
                .collect();
            let start = points[0];
            painter.add(egui::Shape::line(points, stroke));
            painter.add(egui::Shape::convex_polygon(
                vec![
                    start + egui::vec2(-0.42 * h, -0.05 * h),
                    start + egui::vec2(0.2 * h, -0.4 * h),
                    start + egui::vec2(0.12 * h, 0.3 * h),
                ],
                color,
                egui::Stroke::NONE,
            ));
            // the hands
            painter.line_segment([p(0.0, 0.0), p(0.0, -0.45)], stroke);
            painter.line_segment([p(0.0, 0.0), p(0.32, 0.18)], stroke);
        }
    }
}

/// A button with a drawn icon before its label: the icon has its own room (whatever the font).
pub(crate) fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    enabled: bool,
) -> egui::Response {
    icon_toggle(ui, icon, label, enabled, false)
}

/// [`icon_button`], lit when `selected` (a switch that is on).
pub(crate) fn icon_toggle(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    enabled: bool,
    selected: bool,
) -> egui::Response {
    let padding = ui.spacing().button_padding;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), egui::Color32::PLACEHOLDER);
    let side = ui.text_style_height(&egui::TextStyle::Button);
    let gap = 5.0;
    let size = egui::vec2(
        padding.x * 2.0 + side + gap + galley.size().x,
        (padding.y * 2.0 + galley.size().y.max(side)).max(ui.spacing().interact_size.y),
    );
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let visuals = if enabled {
            ui.style().interact_selectable(&response, selected)
        } else {
            ui.visuals().widgets.noninteractive
        };
        let fill = if selected {
            ui.visuals().selection.bg_fill
        } else if enabled {
            visuals.weak_bg_fill
        } else {
            ui.visuals().widgets.inactive.weak_bg_fill
        };
        ui.painter().rect(
            rect.expand(visuals.expansion),
            visuals.corner_radius,
            fill,
            visuals.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let color = if selected {
            ui.visuals().selection.stroke.color
        } else if enabled {
            visuals.text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left() + padding.x, rect.center().y - side / 2.0),
            egui::vec2(side, side),
        )
        .shrink(side * 0.12);
        paint_icon(ui.painter(), icon_rect, icon, color);
        ui.painter().galley(
            egui::pos2(
                rect.left() + padding.x + side + gap,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            color,
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rule goes across the window from its own column, and stays in a column that is
    /// narrower (a cell of a grid: it does not cross the cells beside).
    #[test]
    fn a_rule_stays_in_its_column() {
        let range = egui::Rangef::new;
        let clip = range(0.0, 400.0);
        // the window's own column, its margin inside the clip: edge to edge
        assert_eq!(rule_span(clip, range(8.0, 392.0)), clip);
        // a cell at the right, a column at the left
        assert_eq!(rule_span(clip, range(120.0, 392.0)), range(120.0, 400.0));
        assert_eq!(rule_span(clip, range(8.0, 180.0)), range(0.0, 180.0));
        // a column out of what is shown: nothing backwards
        assert_eq!(rule_span(clip, range(500.0, 300.0)), range(500.0, 500.0));
    }
}
