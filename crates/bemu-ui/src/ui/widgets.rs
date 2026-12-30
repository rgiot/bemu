//! Small pieces the windows share: how a number is written ([`fmt`]) and read
//! ([`parse_number`], [`resolve_address`]), the fields for an address, a number and a filter,
//! the buttons of a command (which say its shortcut), tables, tabs, colour swatches, the ink
//! picker, a register's go-to buttons.

use bemu_base::symbols::SymbolTable;
use bemu_commands::commands::{self, Arg, CommandBus, CommandTarget, Kind};

/// The tag of a docked window's `Ui`.
pub(super) const PANE: &str = "bemu-pane";

/// The tag of a `Ui` that draws a machine as it was once (a chip in the monitor's console):
/// nothing there lights as changed.
pub(super) const FROZEN: &str = "bemu-frozen";

/// Whether `ui` draws a [`FROZEN`] machine.
pub(super) fn is_frozen(ui: &egui::Ui) -> bool {
    ui.stack().iter().any(|stack| stack.tags().contains(FROZEN))
}

/// Whether `ui` is in a docked window: it has the room of its pane, whatever its content.
pub(super) fn in_pane(ui: &egui::Ui) -> bool {
    ui.stack().iter().any(|stack| stack.tags().contains(PANE))
}

/// How many rows of `row` points fit in the rest of a pane, `below` points kept under them.
pub(super) fn rows_in_pane(ui: &egui::Ui, row: f32, below: f32, range: std::ops::RangeInclusive<usize>) -> usize {
    (((ui.available_height() - below) / row).max(0.0) as usize).clamp(*range.start(), *range.end())
}

/// How the windows write numbers: one way each.
pub(crate) mod fmt {
    /// An address: `&C000`.
    pub(crate) fn address(address: u16) -> String {
        format!("0x{address:04X}")
    }

    /// A byte of RAM by its bank: `B01:0010`.
    pub(crate) fn bank_address(bank: usize, offset: usize) -> String {
        format!("B{bank:02X}:{offset:04X}")
    }

    /// A byte or a word with its digits in hexadecimal.
    pub(crate) trait Hex: Copy + Into<u32> {
        const DIGITS: usize;
    }
    impl Hex for u8 {
        const DIGITS: usize = 2;
    }
    impl Hex for u16 {
        const DIGITS: usize = 4;
    }

    /// A value, in hexadecimal then in decimal: `&3E 62`, `&C000 49152`.
    pub(crate) fn value<T: Hex>(value: T) -> String {
        let value: u32 = value.into();
        format!("0x{value:0digits$X} {value}", digits = T::DIGITS)
    }

    /// A byte's bits: `%00101101`.
    pub(crate) fn bin8(byte: u8) -> String {
        format!("%{byte:08b}")
    }

    /// A count and what it counts: `1 line`, `3 lines`.
    pub(crate) fn plural(count: usize, noun: &str) -> String {
        if count == 1 {
            format!("1 {noun}")
        } else {
            format!("{count} {noun}s")
        }
    }

    /// A switch, a line, a bit that is on or off.
    pub(crate) fn on_off(on: bool) -> &'static str {
        if on {
            "on"
        } else {
            "off"
        }
    }
}

/// `text` as a number: hexadecimal after `&`, `#`, `$` or `0x`, else in `radix` (10 where a
/// number is typed as [`Arg::number`] reads it, 16 in the fields that are all hexadecimal).
pub(crate) fn parse_number(text: &str, radix: u32) -> Option<u32> {
    bemu_base::numbers::parse_in(text, radix)
}

/// The address `text` names, the same in every field: `&C000`, `#C000`, `0xC000`, `49152`
/// (bare digits are decimal), or a symbol of `symbols`.
pub(crate) fn resolve_address(text: &str, symbols: Option<&SymbolTable>) -> Option<u16> {
    let text = text.trim();
    parse_number(text, 10)
        .and_then(|n| u16::try_from(n).ok())
        .or_else(|| symbols.and_then(|s| s.resolve(text)))
}

/// A field for an address, a number or a name: what is typed in the error colour, with `why`
/// under the pointer, when it is not `valid` (the window then shows what it falls back to).
pub(crate) fn checked_field(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    width: f32,
    valid: bool,
    why: &str,
) -> egui::Response {
    let mut field = egui::TextEdit::singleline(text)
        .hint_text(hint)
        .desired_width(width);
    if !valid {
        field = field.text_color(ui.visuals().error_fg_color);
    }
    let response = ui.add(field);
    if valid {
        response
    } else {
        response.on_hover_text(why)
    }
}

/// A field for an address ([`resolve_address`]: a number or a symbol) and the address typed:
/// none while it is empty, or names none (it is then in the error colour, `why` under the
/// pointer).
pub(crate) fn address_field(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    width: f32,
    symbols: Option<&SymbolTable>,
    why: &str,
) -> (egui::Response, Option<u16>) {
    let address = resolve_address(text, symbols);
    let valid = text.trim().is_empty() || address.is_some();
    (checked_field(ui, text, hint, width, valid, why), address)
}

/// A field for a number ([`parse_number`], bare digits in `radix`) and the number typed: none
/// while it is empty, or is none (it is then in the error colour, `why` under the pointer).
pub(crate) fn number_field(
    ui: &mut egui::Ui,
    text: &mut String,
    hint: &str,
    width: f32,
    radix: u32,
    why: &str,
) -> (egui::Response, Option<u32>) {
    let number = parse_number(text, radix);
    let valid = text.trim().is_empty() || number.is_some();
    (checked_field(ui, text, hint, width, valid, why), number)
}

/// Enter typed in the field of `response` (which gives up the keyboard then).
pub(crate) fn submitted(response: &egui::Response) -> bool {
    // (the focus lost is seen for two frames, the key for one)
    response.lost_focus() && response.ctx.input(|i| i.key_pressed(egui::Key::Enter))
}

/// A field that filters a list, and what it looks for: [`matches`] tells the rows to keep.
pub(crate) fn filter_field(ui: &mut egui::Ui, text: &mut String, hint: &str) -> String {
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(160.0),
    );
    needle(text)
}

/// What a filter's text looks for: whatever the case, the spaces around it aside.
pub(crate) fn needle(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Whether `text` has what the filter looks for (`needle`, from [`filter_field`]), whatever the
/// case. An empty filter keeps everything.
pub(crate) fn matches(needle: &str, text: &str) -> bool {
    needle.is_empty() || text.to_lowercase().contains(needle)
}

/// Said in place of a list its filter emptied.
pub(crate) fn nothing_matches(ui: &mut egui::Ui) {
    ui.weak("Nothing matches the filter");
}

/// The shortcut of command `id` as its keys are pressed now: without the modifier where the
/// keys are not the CPC's.
pub(crate) fn chord(ctx: &egui::Context, id: &str) -> Option<String> {
    let bare = !super::keys_on_picture(ctx);
    ctx.data(|data| data.get_temp::<commands::Shortcuts>(egui::Id::unique(super::SHORTCUTS)))
        .unwrap_or_default()
        .of(id)
        .first()
        .map(|chord| chord.shown(bare))
}

/// `text` with the shortcut of command `id` after it, as the menu shows it: a button says the
/// chord of its action.
pub(crate) fn with_chord(ctx: &egui::Context, id: &str, text: &str) -> String {
    match chord(ctx, id) {
        Some(chord) if text.is_empty() => chord,
        Some(chord) => format!("{text} ({chord})"),
        None => text.to_owned(),
    }
}

/// What the pointer reads on a control of command `id`: what it is for and when (the menu's
/// words), and its shortcut.
pub(crate) fn command_hover(ctx: &egui::Context, id: &str) -> String {
    let Some(spec) = commands::spec(id) else {
        return String::new();
    };
    let mut text = with_chord(ctx, id, spec.aim);
    if !spec.note.is_empty() {
        text.push_str("\n\n");
        text.push_str(spec.note);
    }
    text
}

/// A button of command `id`: enabled when the command is, its aim and its shortcut under the
/// pointer; a click queues it.
pub(crate) fn command_button(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    id: &str,
    label: &str,
) -> egui::Response {
    command_button_with(ui, target, bus, id, label, None)
}

/// [`command_button`], the command given `arg`.
pub(crate) fn command_button_with(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    id: &str,
    label: &str,
    arg: Option<Arg>,
) -> egui::Response {
    let enabled = commands::state(id, target).enabled;
    let response = ui
        .add_enabled(enabled, egui::Button::new(label))
        .on_hover_text(command_hover(ui.ctx(), id))
        .on_disabled_hover_text(command_hover(ui.ctx(), id));
    if response.clicked() {
        bus.push_with(id, arg);
    }
    response
}

/// [`command_button`] with a drawn icon before its label.
pub(crate) fn command_icon_button(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    id: &str,
    icon: Icon,
    label: &str,
) -> egui::Response {
    let enabled = commands::state(id, target).enabled;
    let response = icon_button(ui, icon, label, enabled).on_hover_text(command_hover(ui.ctx(), id));
    if response.clicked() {
        bus.push_id(id);
    }
    response
}

/// A check box of command `id` (a switch): checked and enabled as the command is; a click
/// queues it (the command that stops it, for one that starts and stops).
pub(crate) fn command_checkbox(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    id: &str,
    label: &str,
) -> egui::Response {
    let state = commands::state(id, target);
    let mut checked = state.checked;
    let response = ui
        .add_enabled(state.enabled, egui::Checkbox::new(&mut checked, label))
        .on_hover_text(command_hover(ui.ctx(), id))
        .on_disabled_hover_text(command_hover(ui.ctx(), id));
    if response.changed() {
        let spec = commands::spec(id);
        let stop = spec
            .filter(|spec| spec.kind == Kind::StartStop && state.checked)
            .and_then(|spec| spec.stop_id);
        bus.push_id(stop.unwrap_or(id));
    }
    response
}

/// A radio button of command `id` (one choice of a group): checked and enabled as the command
/// is; a click queues it.
pub(crate) fn command_radio(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    id: &str,
    label: &str,
) -> egui::Response {
    let state = commands::state(id, target);
    let response = ui
        .add_enabled(state.enabled, egui::RadioButton::new(state.checked, label))
        .on_hover_text(command_hover(ui.ctx(), id))
        .on_disabled_hover_text(command_hover(ui.ctx(), id));
    if response.clicked() {
        bus.push_id(id);
    }
    response
}

/// A table: a striped grid, its rows of the same spacing in every window. Its first row may be
/// a [`table_header`].
pub(crate) fn table(id: impl egui::AsIdSalt) -> egui::Grid {
    egui::Grid::new(id).striped(true).spacing([10.0, 3.0])
}

/// The header row of a [`table`]: the names of its columns, weak.
pub(crate) fn table_header(ui: &mut egui::Ui, columns: &[&str]) {
    for column in columns {
        ui.weak(*column);
    }
    ui.end_row();
}

/// A table of names and their values (the values in monospace).
pub(crate) fn kv_grid<N: Into<egui::WidgetText>, V: Into<String>>(
    ui: &mut egui::Ui,
    id: impl egui::AsIdSalt,
    rows: impl IntoIterator<Item = (N, V)>,
) {
    table(id).num_columns(2).show(ui, |ui| {
        for (name, value) in rows {
            // (a name stays on its line where the values fold)
            ui.add(egui::Label::new(name).extend());
            ui.monospace(value.into());
            ui.end_row();
        }
    });
}

/// The tabs of a window, in the row they are added to: `current` is the one shown, a click on
/// another shows it. Each is its value, its name and what the pointer reads on it (or nothing).
/// Whether it changed.
pub(crate) fn tabs<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    current: &mut T,
    items: &[(T, &str, &str)],
) -> bool {
    let mut changed = false;
    for (tab, name, hover) in items {
        let response = ui.selectable_value(current, *tab, *name);
        changed |= response.changed();
        if !hover.is_empty() {
            response.on_hover_text(*hover);
        }
    }
    changed
}

/// What a window shows in place of a thing that is not there (a card not plugged, no tape),
/// and a button to get it when `action` names one. Whether the button was clicked.
pub(crate) fn missing(ui: &mut egui::Ui, text: &str, action: Option<&str>) -> bool {
    ui.weak(text);
    action.is_some_and(|action| ui.button(action).clicked())
}

/// The name of drive `unit` (0: A).
pub(crate) fn drive_letter(unit: usize) -> &'static str {
    if unit == 0 {
        "A"
    } else {
        "B"
    }
}

/// The raw values of the debug server's API, folded, last in a chip's window: `names` are
/// what `/api/<name>` serves.
pub(crate) fn raw_section(ui: &mut egui::Ui, target: &dyn CommandTarget, names: &[&str]) {
    let paths: Vec<String> = names.iter().map(|name| format!("/api/{name}")).collect();
    ui.collapsing(format!("Raw (as {})", paths.join(", ")), |ui| {
        for (index, name) in names.iter().enumerate() {
            if index > 0 {
                rule(ui);
            }
            super::views::json_grid(ui, name, &super::views::inspect(target, name));
        }
    });
}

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
            .on_hover_text(format!("0x{value:04X}"))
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

/// The content of an [`egui::Area`] may be as wide as the window: egui lays it out in the size it
/// had before, where a text longer than the last one is cut in small lines.
pub fn whole_width(ui: &mut egui::Ui) {
    ui.set_max_width(ui.ctx().content_rect().width() - 32.0);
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

    /// One grammar for an address, wherever it is typed: `&`, `#`, `$` and `0x` before
    /// hexadecimal digits, bare digits decimal (as a command's argument reads them), a symbol.
    #[test]
    fn an_address_is_read_the_same_everywhere() {
        let mut symbols = SymbolTable::default();
        symbols.insert("start", 0x4000);
        let read = |text: &str| resolve_address(text, Some(&symbols));
        for text in ["&C000", "#C000", "$C000", "0xC000", "0Xc000", "49152", " &c000 "] {
            assert_eq!(read(text), Some(0xc000), "{text}");
            // what a command given the same text reads
            let argument = Arg::Text(text.to_owned()).number().ok();
            assert_eq!(argument, Some(0xc000), "{text}");
        }
        // bare digits are decimal, never hexadecimal
        assert_eq!(read("1000"), Some(1000));
        assert_eq!(read("C000"), None);
        assert_eq!(read("start"), Some(0x4000));
        assert_eq!(resolve_address("start", None), None);
        // not an address: too large, nothing, a sign
        for text in ["&10000", "65536", "", "&", "-1", "nowhere"] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    /// A field that is all hexadecimal reads bare digits so, and the prefixes as elsewhere.
    #[test]
    fn a_number_is_read_in_its_field_s_radix() {
        assert_eq!(parse_number("41", 16), Some(0x41));
        assert_eq!(parse_number("41", 10), Some(41));
        assert_eq!(parse_number("&41", 10), Some(0x41));
        assert_eq!(parse_number("0x41", 16), Some(0x41));
        assert_eq!(parse_number("zz", 16), None);
        assert_eq!(parse_number("", 10), None);
    }

    #[test]
    fn numbers_are_written_one_way() {
        assert_eq!(fmt::address(0xc0), "0x00C0");
        assert_eq!(fmt::bank_address(1, 0x10), "B01:0010");
        assert_eq!(fmt::value(0x3e_u8), "0x3E 62");
        assert_eq!(fmt::value(0xc000_u16), "0xC000 49152");
        assert_eq!(fmt::bin8(0x2d), "%00101101");
        assert_eq!(fmt::plural(1, "line"), "1 line");
        assert_eq!(fmt::plural(0, "line"), "0 lines");
        assert_eq!(fmt::plural(3, "byte"), "3 bytes");
        assert_eq!(fmt::on_off(true), "on");
        assert_eq!(fmt::on_off(false), "off");
    }

    /// A filter looks for its text whatever the case; empty, it keeps everything.
    #[test]
    fn a_filter_ignores_the_case() {
        let looked_for = needle("  Main ");
        assert_eq!(looked_for, "main");
        assert!(matches(&looked_for, "MAIN_LOOP"));
        assert!(matches(&looked_for, "remain"));
        assert!(!matches(&looked_for, "start"));
        assert!(matches(&needle("  "), "anything"));
    }

    /// A button says the shortcut of its action, the one it has now, with the modifier only
    /// where the keys are the CPC's; a command without one says what it is for.
    #[test]
    fn a_command_s_button_says_its_shortcut() {
        let ctx = egui::Context::default();
        let mut shortcuts = commands::Shortcuts::default();
        for spec in commands::all() {
            let hover = command_hover(&ctx, spec.id);
            assert!(hover.starts_with(spec.aim), "{}", spec.id);
            match shortcuts.of(spec.id).first() {
                Some(chord) => assert!(hover.contains(&chord.shown(true)), "{}: {hover}", spec.id),
                None => assert_eq!(with_chord(&ctx, spec.id, "Run"), "Run"),
            }
        }
        assert_eq!(with_chord(&ctx, name!("debug-step-over"), "Step"), "Step (F10)");
        shortcuts.set(name!("debug-step-over"), commands::parse_chords("Emu+T").unwrap());
        let set = |ctx: &egui::Context, shortcuts: commands::Shortcuts| {
            ctx.data_mut(|data| data.insert_temp(egui::Id::unique(crate::ui::SHORTCUTS), shortcuts));
        };
        set(&ctx, shortcuts);
        assert!(with_chord(&ctx, name!("debug-step-over"), "Step").ends_with("+T)"));
        assert_eq!(command_hover(&ctx, "no-such-command"), "");
    }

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

    /// The rows are those of the height left in a pane, and a pane only is one.
    #[test]
    fn rows_fill_a_pane() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            assert!(!in_pane(ui));
            let tagged = egui::UiBuilder::new()
                .max_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 400.0)))
                .ui_stack_info(egui::UiStackInfo::default().with_tag(PANE));
            ui.scope_builder(tagged, |ui| {
                egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                    assert!(in_pane(ui));
                    assert_eq!(rows_in_pane(ui, 18.0, 40.0, 8..=200), 20);
                    assert_eq!(rows_in_pane(ui, 18.0, 380.0, 8..=200), 8);
                });
            });
        });
        output.textures_delta.clear();
    }
}
