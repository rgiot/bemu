//! The Memory and Disassembly windows: several of each can be open, each with its own address,
//! paging and options (a [`MemoryWindow`], a [`DisassemblyWindow`]). What one window asks of
//! another (show this address in the memory, disassemble from there, in a new window or not) is
//! a [`Link`] the interface follows after the frame.

use bemu_commands::commands::{Arg, CommandBus, CommandTarget, View};
use serde::Deserialize as _;

use super::views::{breakpoint_dot, controls};
use super::widgets::{address_field, fmt, resolve_address};

/// A window asked to show `address` in a window of `view`: a new one (`new`), or the first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    pub view: View,
    pub address: u16,
    pub new: bool,
}

/// A Memory window's own settings (a workspace keeps the ones serialised).
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MemoryWindow {
    /// The bytes changed lately (see [`super::heat`]), for each paging the window showed.
    #[serde(skip)]
    heat: super::heat::Heats,
    pub address: String,
    paging: super::paging::Paging,
    /// The byte last clicked.
    #[serde(skip)]
    selected: Option<u16>,
    /// A few rows around each register that points.
    follow: bool,
    #[serde(skip)]
    poke: String,
    /// The height of what is under the bytes, as last drawn.
    #[serde(skip)]
    below: f32,
}

/// A Disassembly window's own settings (a workspace keeps the ones serialised).
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DisassemblyWindow {
    paging: super::paging::Paging,
    /// Where it starts: empty, the PC (it follows it).
    pub address: String,
    /// Its remembered addresses.
    bookmarks: Vec<u16>,
    /// The numbers, not the labels.
    no_labels: bool,
    /// The instructions shown (the list's height, in rows).
    rows: usize,
    /// The first row, once the list was scrolled (the wheel, the scroll bar): `None`, placed
    /// around the start (the PC a third of the way down, when following it).
    #[serde(skip)]
    top: Option<u16>,
    /// The PC the list was placed for: following it, a new PC places it again.
    #[serde(skip)]
    placed_for: Option<u16>,
    /// The wheel's movement not yet a whole row.
    #[serde(skip)]
    wheel: f32,
    /// The registers changed lately (its Registers section).
    #[serde(skip)]
    heat: super::chips::RegisterHeat,
    /// Its Registers section is unfolded.
    registers_open: bool,
    /// Its fold to apply at the next drawing (as a workspace restored it).
    #[serde(skip)]
    restore_registers: Option<bool>,
    /// Its Memory configuration section is unfolded.
    paging_open: bool,
    #[serde(skip)]
    restore_paging: Option<bool>,
    /// The address a row's menu was opened on: the menu acts on it, whatever the row shows
    /// since (following the PC, the list moves under an open menu).
    #[serde(skip)]
    menu_at: Option<u16>,
    /// The label or the comment being written, asked from a row's menu.
    #[serde(skip)]
    note: Option<NoteEdit>,
}

/// A label or a comment of an address, being written in the disassembly window.
#[derive(Clone, Debug)]
struct NoteEdit {
    /// The label (`true`) or the comment.
    label: bool,
    at: u16,
    text: String,
    /// Its field takes the keyboard, once.
    focus: bool,
}

impl MemoryWindow {
    /// Show `address` (a text: a number or a symbol), not the registers.
    pub(crate) fn go_to(&mut self, address: String) {
        self.address = address;
        self.follow = false;
    }
}

impl DisassemblyWindow {
    /// Disassemble from `address` (a text: a number or a symbol).
    pub(crate) fn go_to(&mut self, address: String) {
        self.address = address;
        self.top = None;
    }
}

impl MemoryWindow {
    /// Its settings, for a workspace.
    pub fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    /// Its settings from a workspace (left as they are when unreadable).
    pub fn load(&mut self, saved: &serde_json::Value) {
        if let Ok(saved) = Self::deserialize(saved) {
            *self = saved;
        }
    }
}

impl DisassemblyWindow {
    /// Its settings, for a workspace.
    pub fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    /// Its settings from a workspace (left as they are when unreadable).
    pub fn load(&mut self, saved: &serde_json::Value) {
        if let Ok(saved) = Self::deserialize(saved) {
            *self = saved;
            self.restore_registers = Some(self.registers_open);
            self.restore_paging = Some(self.paging_open);
            self.rows = self.rows.clamp(MIN_ROWS, MAX_ROWS);
        }
    }
}

impl Default for DisassemblyWindow {
    fn default() -> Self {
        Self {
            paging: super::paging::Paging::default(),
            address: String::new(),
            bookmarks: Vec::new(),
            no_labels: false,
            rows: 24,
            top: None,
            placed_for: None,
            wheel: 0.0,
            heat: Default::default(),
            registers_open: true,
            restore_registers: None,
            paging_open: true,
            restore_paging: None,
            menu_at: None,
            note: None,
        }
    }
}

/// Bytes a Z80 instruction takes at most (a prefix, an opcode, a displacement, an operand).
const LONGEST: u16 = 4;

/// Where to decode from to show `count` instructions before `anchor`, `anchor` itself starting
/// an instruction: the farthest start (more bytes to fall into step) whose instructions lead
/// exactly to it. `read` gives a byte. `None` when no start leads there (data, not code).
pub(crate) fn start_before(anchor: u16, count: usize, read: impl Fn(u16) -> u8) -> Option<u16> {
    if count == 0 {
        return Some(anchor);
    }
    let reach = (count as u16 + 4) * LONGEST;
    for back in (1..=reach).rev() {
        let start = anchor.wrapping_sub(back);
        let bytes: Vec<u8> = (0..back + LONGEST)
            .map(|i| read(start.wrapping_add(i)))
            .collect();
        let decoded = cpclib_dap::disassemble::decode(start, &bytes, usize::from(back) + 1);
        // the instructions up to the anchor: they must land on it
        let addresses: Vec<u16> = decoded
            .iter()
            .map(|i| i.address)
            .take_while(|a| a.wrapping_sub(start) < back)
            .collect();
        let next = decoded.get(addresses.len()).map(|i| i.address);
        if next == Some(anchor) && addresses.len() >= count {
            return Some(addresses[addresses.len() - count]);
        }
    }
    None
}

/// Why a Memory window with a paging of its own does not poke.
const POKE_ELSEWHERE: &str = "A poke writes through the emulator's paging, not this window's: \
                              tick \"Follow the emulator's paging\" to write";

/// A Memory window: ACE's form (the paging looked through, where to go), the bytes (the
/// changed ones highlighted, as their characters), the byte clicked, a poke.
pub fn memory(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    window: &mut MemoryWindow,
    links: &mut Vec<Link>,
    id: &str,
) {
    let mb = target.motherboard();
    super::paging::show(ui, id, mb, &mut window.paging);
    super::widgets::rule(ui);
    let symbols = target.debugger().map(|d| d.symbols());
    // where it is (a symbol's address too): `None`, what is typed is neither
    let resolve = |text: &str| resolve_address(text, symbols);
    ui.horizontal(|ui| {
        ui.label("Go to");
        address_field(
            ui,
            &mut window.address,
            "0xC000 or a symbol",
            110.0,
            symbols,
            "Not an address nor a symbol: the memory is shown from 0x0000",
        );
        ui.checkbox(&mut window.follow, "Follow the registers")
            .on_hover_text("PC, SP, HL, DE, BC, IX and IY: the bytes around each");
        if ui
            .button("Another window")
            .on_hover_text("A memory window of its own (another address, another paging)")
            .clicked()
        {
            let address = resolve(&window.address).unwrap_or(0);
            links.push(Link {
                view: View::Memory,
                address,
                new: true,
            });
        }
    });
    ui.horizontal(|ui| {
        ui.label("Pointed by");
        if let Some(address) = super::widgets::goto_buttons(ui, mb) {
            window.address = fmt::address(address);
            window.follow = false;
        }
    });
    let paging = window.paging.clone();
    if window.follow {
        super::chips::follow_registers(
            ui,
            mb,
            |address| symbols.and_then(|s| s.describe(address)),
            |named, address| {
                super::counters::countable(named, target, bus, || vec![address]);
            },
            |address| paging.read(mb, address),
        );
        return;
    }
    let start = resolve(&window.address).unwrap_or(0) & 0xfff0;
    // docked, the bytes fill the pane; else a window of 512 bytes
    let row_height = ui.text_style_height(&egui::TextStyle::Monospace).max(ui.spacing().interact_size.y);
    let shown = if super::widgets::in_pane(ui) {
        super::widgets::rows_in_pane(ui, row_height, window.below, MIN_ROWS..=256) as u16
    } else {
        32
    };
    let bytes: Vec<u8> = (0..usize::from(shown) * 16)
        .map(|i| paging.read(mb, start.wrapping_add(i as u16)))
        .collect();
    // the bytes changed lately, lit (and their characters)
    let values: Vec<u32> = bytes.iter().map(|&b| u32::from(b)).collect();
    // what the window shows: its address and the paging at this moment
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (start, &paging).hash(&mut hasher);
        hasher.finish()
    };
    let heats: Vec<f32> = {
        let heat = window.heat.observe(ui, key, mb, &values);
        (0..values.len()).map(|i| heat.heat(i)).collect()
    };
    let normal = ui.visuals().text_color();
    // who wrote each byte last, while the Access map and profile window follows the program
    let writers = target
        .debugger()
        .and_then(|debugger| debugger.activity())
        // (the addresses are the CPU's)
        .filter(|_| paging == super::paging::Paging::default());
    egui::Grid::new((id, "bytes"))
        .spacing([6.0, 0.0])
        .min_col_width(0.0)
        .show(ui, |ui| {
            for row in 0..shown {
                let at = start.wrapping_add(row * 16);
                ui.monospace(format!("{at:04X}"));
                let mut ascii = egui::text::LayoutJob::default();
                for column in 0..16u16 {
                    let index = usize::from(row) * 16 + usize::from(column);
                    let byte = bytes[index];
                    let heat = heats[index];
                    let mut text = super::heat::text(
                        ui.visuals(),
                        egui::RichText::new(format!("{byte:02X}")).monospace(),
                        heat,
                    );
                    let address = at.wrapping_add(column);
                    // a byte a label starts at: underlined, the label in its tooltip
                    let label = symbols.and_then(|s| s.name_at(address));
                    if label.is_some() {
                        text = text.underline().strong();
                    }
                    let tooltip = match label {
                        Some(label) => format!("{label}: 0x{address:04X}: {} ({})", fmt::value(byte), fmt::bin8(byte)),
                        None => format!("0x{address:04X}: {} ({})", fmt::value(byte), fmt::bin8(byte)),
                    };
                    let writer = writers.and_then(|activity| activity.writer(address));
                    let tooltip = match writer {
                        Some(pc) => format!("{tooltip}\nlast written by the instruction at 0x{pc:04X}"),
                        None => tooltip,
                    };
                    let mut shown = ui
                        .add(egui::Label::new(text).sense(egui::Sense::click()))
                        .on_hover_text(tooltip);
                    if label.is_some() {
                        shown = super::counters::countable(shown, target, bus, || vec![address]);
                    }
                    // a click: that address in the poke field
                    if shown.clicked() {
                        window.poke = format!("0x{address:04X} ");
                        window.selected = Some(address);
                    }
                    let character = if (0x20..0x7f).contains(&byte) {
                        byte as char
                    } else {
                        '.'
                    };
                    ascii.append(
                        &character.to_string(),
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::monospace(12.0),
                            color: normal,
                            background: if heat > 0.0 {
                                super::heat::fill(ui.visuals(), heat)
                            } else {
                                egui::Color32::TRANSPARENT
                            },
                            ..Default::default()
                        },
                    );
                }
                ui.label(ascii);
                ui.end_row();
            }
        });
    let under = ui.cursor().top();
    // the byte clicked: its address, and the disassembly from it
    if let Some(address) = window.selected {
        ui.horizontal(|ui| {
            ui.label(format!("Address 0x{address:04X} ({address})"));
            if ui.button("» Disassemble…").clicked() {
                links.push(Link {
                    view: View::Disassembly,
                    address,
                    new: false,
                });
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label("Poke");
        let field = ui.add(
            egui::TextEdit::singleline(&mut window.poke)
                .hint_text("0x4000 3E 01 C9")
                .desired_width(200.0),
        );
        // Enter in the field writes, as the button does
        let entered = window.paging.follow && super::widgets::submitted(&field);
        // the poke is the CPU's write: through the emulator's paging, not another the window
        // looks through
        let write = ui
            .add_enabled(window.paging.follow, egui::Button::new("Write"))
            .on_hover_text(super::widgets::command_hover(ui.ctx(), name!("memory-poke")))
            .on_disabled_hover_text(POKE_ELSEWHERE);
        if write.clicked() || entered {
            bus.push_with(id!("memory-poke"), Some(Arg::Text(window.poke.clone())));
        }
    });
    window.below = ui.cursor().top() - under + ui.spacing().item_spacing.y;
}

/// The list's heights, in rows.
const MIN_ROWS: usize = 8;
const MAX_ROWS: usize = 200;
/// A row of the list, in points.
const ROW: f32 = 18.0;
/// The columns of the list: the arcs, the breakpoint, the address, the labels, the bytes, the
/// instruction (the room left, this at least), its cost, the button to where it goes; then the
/// scroll bar. Between two columns, `GAP`.
const GUTTER: f32 = 44.0;
const DOT: f32 = 16.0;
const ADDRESS: f32 = 36.0;
const LABEL: f32 = 140.0;
const BYTES: f32 = 84.0;
const TEXT: f32 = 220.0;
/// The labels' and the instructions' columns where the window is narrow.
const LABEL_NARROW: f32 = 60.0;
const TEXT_NARROW: f32 = 150.0;
const COST: f32 = 56.0;
const BRANCH: f32 = 70.0;
const BAR: f32 = 10.0;
const GAP: f32 = 6.0;
/// How far after a label an operand is still written `label+N` (a byte of an instruction it
/// patches, an entry of a table).
const OPERAND_NEAR: u16 = 3;

/// The instruction before `address`, falling into step with it (`None`: data before it).
fn previous(address: u16, read: impl Fn(u16) -> u8) -> Option<u16> {
    start_before(address, 1, read)
}

/// `address` moved by `rows` instructions (back: each falling into step with the next one; a
/// byte at a time over data).
fn moved(address: u16, rows: i32, read: impl Fn(u16) -> u8 + Copy) -> u16 {
    if rows < 0 {
        (0..rows.unsigned_abs()).fold(address, |at, _| {
            previous(at, read).unwrap_or(at.wrapping_sub(1))
        })
    } else if rows > 0 {
        let count = rows as usize;
        let bytes: Vec<u8> = (0..(count as u16 + 1) * LONGEST)
            .map(|i| read(address.wrapping_add(i)))
            .collect();
        cpclib_dap::disassemble::decode(address, &bytes, count + 1)
            .get(count)
            .map_or(address.wrapping_add(rows as u16), |i| i.address)
    } else {
        address
    }
}

/// `count` instructions from `top`, the PC starting one of them: when the PC is inside an
/// instruction of the list (a jump into the middle of one: code that is read two ways), the
/// instructions after that one are decoded from the PC instead, the PC's row then lit.
pub(crate) fn list_rows(
    top: u16,
    count: usize,
    pc: u16,
    read: impl Fn(u16) -> u8,
) -> Vec<cpclib_dap::disassemble::Instruction> {
    let decode = |from: u16, count: usize| {
        let bytes: Vec<u8> = (0..(count as u16 + 4) * LONGEST)
            .map(|i| read(from.wrapping_add(i)))
            .collect();
        cpclib_dap::disassemble::decode(from, &bytes, count)
    };
    let mut rows = decode(top, count);
    let inside = rows.iter().position(|row| {
        let into = pc.wrapping_sub(row.address);
        into > 0 && usize::from(into) < row.bytes.len()
    });
    if let Some(index) = inside {
        rows.truncate(index + 1);
        // the PC's row at least, in the same height (the first row leaves for it)
        if rows.len() >= count {
            rows.remove(0);
        }
        let rest = count - rows.len();
        rows.extend(decode(pc, rest));
    }
    rows
}

/// The names of a row: the label of its address, and those of the bytes inside it, as
/// `label-N` (the instruction is N bytes before the label: a `label+*` or `label+N` of basm,
/// the byte a self-modifying code patches).
pub(crate) fn row_labels(at: u16, length: usize, name_at: impl Fn(u16) -> Option<String>) -> String {
    let mut names = Vec::new();
    if let Some(name) = name_at(at) {
        names.push(name);
    }
    for inside in 1..length as u16 {
        if let Some(name) = name_at(at.wrapping_add(inside)) {
            names.push(format!("{name}-{inside}"));
        }
    }
    names.join(", ")
}

/// Instructions as they were once (`rows`: each address and its bytes), drawn as the
/// Disassembly window draws them: the arrows of the jumps among them, the labels, the bytes,
/// the coloured instructions and their cost, `pc`'s row lit, its jump told taken or not by the
/// flags `f`.
pub(super) fn frozen_listing(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    debugger: &bemu_debug_server::debug_server::DebugServer,
    rows: &[(u16, Vec<u8>)],
    pc: u16,
    f: u8,
) {
    let (symbols, notes) = (debugger.symbols(), debugger.notes());
    let name_at = |address: u16| symbols.name_at(address).map(str::to_owned);
    let operand_name = |address: u16| {
        name_at(address).or_else(|| {
            (1..=OPERAND_NEAR)
                .find_map(|back| name_at(address.wrapping_sub(back)).map(|name| format!("{name}+{back}")))
        })
    };
    let labels: Vec<String> = rows.iter().map(|(at, bytes)| row_labels(*at, bytes.len(), name_at)).collect();
    let label_width = if labels.iter().all(String::is_empty) { 0.0 } else { LABEL };
    let visuals = ui.visuals().clone();
    // (the addresses with their `0x`, as everywhere in the monitor)
    let widths = [GUTTER, ADDRESS + 16.0, label_width, BYTES, TEXT, COST];
    let width = widths.iter().sum::<f32>() + GAP * widths.len() as f32;
    let (list, _) = ui.allocate_exact_size(egui::vec2(width, ROW * rows.len() as f32), egui::Sense::hover());
    let mut list_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let mut rows_y = Vec::with_capacity(rows.len());
    for (index, ((at, bytes), labels)) in rows.iter().zip(&labels).enumerate() {
        let (at, here) = (*at, *at == pc);
        let row = egui::Rect::from_min_size(list.min + egui::vec2(0.0, ROW * index as f32), egui::vec2(width, ROW));
        rows_y.push(row.center().y);
        if !list_ui.is_rect_visible(row) {
            continue;
        }
        if here {
            list_ui.painter().rect_filled(row, 2.0, super::theme::current_line(&visuals));
        } else if index % 2 == 1 {
            list_ui.painter().rect_filled(row, 0.0, visuals.faint_bg_color);
        }
        let cell = |ui: &mut egui::Ui, column: usize| {
            let x = widths[..column].iter().sum::<f32>() + GAP * column as f32;
            let id = ui.scope_id().with(("frozen", index, column));
            ui.new_child(
                egui::UiBuilder::new()
                    .scope_id(id)
                    .max_rect(egui::Rect::from_min_size(row.min + egui::vec2(x, 0.0), egui::vec2(widths[column], ROW)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            )
        };
        let weak = |text: String| egui::RichText::new(text).monospace().color(visuals.weak_text_color());
        cell(&mut list_ui, 1).label(egui::RichText::new(format!("0x{at:04X}")).monospace());
        if !labels.is_empty() {
            let named = super::marquee::Marquee::new(format!("{labels}:"))
                .monospace()
                .color(super::theme::symbol(&visuals))
                .width(LABEL)
                .show(&mut cell(&mut list_ui, 2));
            let named = super::counters::countable(named, target, bus, || vec![at]);
            super::counters::to_source(named, target, bus, at);
        }
        let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
        cell(&mut list_ui, 3).label(weak(hex.join(" ")));
        let Some(instruction) = cpclib_dap::disassemble::decode(at, bytes, 1).into_iter().next() else {
            continue;
        };
        let keeps_number = notes.keeps_number(at);
        let mut text = super::chips::with_labels(&instruction.text, at, &instruction.bytes, |address| {
            operand_name(address).filter(|_| !keeps_number)
        });
        if let Some((_, Some(taken))) = super::chips::branch(at, bytes, f) {
            if here {
                text.push_str(if taken { "  (taken)" } else { "  (not taken)" });
            }
        }
        let mut pieces = super::listing::instruction(&visuals, &text);
        if let Some(comment) = notes.comment_at(at) {
            let start = text.len();
            text.push_str(&format!("  ; {comment}"));
            pieces.push((start..text.len(), visuals.weak_text_color()));
        }
        let code = text.clone();
        let shown = super::marquee::Marquee::new(text)
            .pieces(pieces)
            .monospace()
            .color(visuals.text_color())
            .width(TEXT)
            .show(&mut cell(&mut list_ui, 4));
        super::counters::countable(shown, target, bus, || super::counters::labels_in(target, &code));
        if let Some(nops) = instruction.cost {
            cell(&mut list_ui, 5).label(weak(fmt::plural(nops as usize, "NOP")));
        }
    }
    let arc_rows: Vec<(u16, &[u8])> = rows.iter().map(|(at, bytes)| (*at, bytes.as_slice())).collect();
    let arcs = super::chips::arcs(&arc_rows, 6);
    let gutter = egui::Rect::from_min_size(list.min, egui::vec2(GUTTER, list.height()));
    super::chips::paint_arcs(ui.painter(), gutter, &rows_y, &arcs, rows.iter().position(|(at, _)| *at == pc));
}

/// A Disassembly window: the controls, the registers, the paging (both foldable), where to
/// start and the remembered addresses, then the instructions: a list of its own height,
/// scrolled by the wheel or its bar, the PC kept on its row (a third of the way down) while it
/// follows it, and lit.
pub fn disassembly(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    window: &mut DisassemblyWindow,
    links: &mut Vec<Link>,
    id: &str,
) {
    let mb = target.motherboard();
    controls(ui, target, bus);
    // the registers where it stopped, those changed lately lit: folded away when not wanted
    let registers = egui::CollapsingHeader::new("Registers")
        .id_salt((id, "registers"))
        .default_open(true)
        .open(window.restore_registers.take())
        .show(ui, |ui| {
            super::chips::registers(ui, mb, bus, &mut window.heat);
        });
    window.registers_open = registers.openness > 0.5;
    // the paging looked through: folded away as well
    let paging = egui::CollapsingHeader::new("Memory configuration")
        .id_salt((id, "paging"))
        .default_open(true)
        .open(window.restore_paging.take())
        .show(ui, |ui| {
            super::paging::show(ui, id, mb, &mut window.paging);
        });
    window.paging_open = paging.openness > 0.5;
    super::widgets::rule(ui);
    let pc = mb.pc();
    // a symbol typed is an address whatever is shown: "no labels" is about the listing
    let all_symbols = target.debugger().map(|d| d.symbols());
    let resolve = |text: &str| resolve_address(text, all_symbols);
    ui.horizontal(|ui| {
        ui.label("Go to");
        let (field, _) = address_field(
            ui,
            &mut window.address,
            "PC",
            90.0,
            all_symbols,
            "Not an address nor a symbol: the list is the PC's",
        );
        if field.changed() {
            window.top = None;
        }
        let mut follow = window.address.trim().is_empty();
        if ui.checkbox(&mut follow, "Follow PC").changed() {
            window.go_to(if follow {
                String::new()
            } else {
                fmt::address(pc)
            });
        }
        ui.checkbox(&mut window.no_labels, "Numbers, no labels");
    });
    ui.horizontal(|ui| {
        ui.label("Pointed by");
        if let Some(address) = super::widgets::goto_buttons(ui, mb) {
            window.go_to(fmt::address(address));
        }
    });
    let symbols = all_symbols.filter(|_| !window.no_labels);
    let notes = target.debugger().map(|d| d.notes());
    let following = window.address.trim().is_empty();
    let anchor = match window.address.trim() {
        "" => pc,
        text => resolve(text).unwrap_or(pc),
    };
    // the addresses remembered: a click goes there, + remembers this one
    ui.horizontal(|ui| {
        ui.label("Remembered");
        let mut forget = None;
        let mut go = None;
        for (index, address) in window.bookmarks.iter().enumerate() {
            let response = ui
                .small_button(fmt::address(*address))
                .on_hover_text("Go there (right click: forget it)");
            if response.clicked() {
                go = Some(*address);
            }
            if response.secondary_clicked() {
                forget = Some(index);
            }
        }
        if let Some(address) = go {
            window.go_to(fmt::address(address));
        }
        if let Some(index) = forget {
            window.bookmarks.remove(index);
        }
        if ui
            .small_button("+")
            .on_hover_text(format!("Remember 0x{anchor:04X}"))
            .clicked()
            && !window.bookmarks.contains(&anchor)
        {
            window.bookmarks.push(anchor);
            if window.bookmarks.len() > 8 {
                window.bookmarks.remove(0);
            }
        }
        if ui
            .button("Another window")
            .on_hover_text("A disassembly window of its own (another address, another paging)")
            .clicked()
        {
            links.push(Link {
                view: View::Disassembly,
                address: anchor,
                new: true,
            });
        }
    });
    // the label or the comment a row's menu asked for: written here, RETURN keeps it
    if let Some(mut note) = window.note.take() {
        let mut keep = true;
        ui.horizontal(|ui| {
            ui.label(format!("{} of 0x{:04X}", if note.label { "Label" } else { "Comment" }, note.at));
            let field = ui.add(
                egui::TextEdit::singleline(&mut note.text)
                    .desired_width(if note.label { 160.0 } else { 320.0 })
                    .hint_text(if note.label { "none" } else { "no comment" }),
            );
            if std::mem::take(&mut note.focus) {
                field.request_focus();
            }
            let entered = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            if entered || ui.button("OK").clicked() {
                let id = if note.label { id!("label-set") } else { id!("comment-set") };
                bus.push_with(id, Some(Arg::Text(format!("0x{:04X} {}", note.at, note.text.trim()))));
                keep = false;
            }
            if ui.button("Cancel").clicked() || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                keep = false;
            }
        });
        if keep {
            window.note = Some(note);
        }
    }
    let mut note_asked: Option<(bool, u16)> = None;
    let paging = window.paging.clone();
    let read = |address: u16| paging.read(mb, address);
    let docked = super::widgets::in_pane(ui);
    ui.horizontal(|ui| {
        if !docked {
            ui.label("Rows");
            ui.add(egui::DragValue::new(&mut window.rows).range(MIN_ROWS..=MAX_ROWS))
                .on_hover_text("The height of the list (the wheel scrolls it)");
        }
        if window.top.is_some()
            && ui
                .small_button(if following { "Back to the PC" } else { "Back to the start" })
                .on_hover_text("The list as it was before it was scrolled")
                .clicked()
        {
            window.top = None;
        }
    });
    window.rows = window.rows.clamp(MIN_ROWS, MAX_ROWS);
    // following the PC: each new PC places the list again, the PC on the same row (the
    // instruction executed leaves at the top, a new one comes at the bottom)
    if following && window.placed_for != Some(pc) {
        window.top = None;
    }
    window.placed_for = Some(pc);
    // docked, the list fills the pane, the line of its address kept under it
    let rows = if docked {
        let below = ui.spacing().interact_size.y + 2.0 * ui.spacing().item_spacing.y;
        super::widgets::rows_in_pane(ui, ROW, below, MIN_ROWS..=MAX_ROWS)
    } else {
        window.rows
    };
    let lead = if following { rows / 3 } else { 0 };
    let placed = || moved(anchor, -(lead as i32), read);
    let top = window.top.unwrap_or_else(placed);
    let instructions = list_rows(top, rows, pc, read);
    let pc_row = instructions.iter().position(|i| i.address == pc);
    let arc_rows: Vec<(u16, &[u8])> = instructions
        .iter()
        .map(|i| (i.address, i.bytes.as_slice()))
        .collect();
    let arcs = super::chips::arcs(&arc_rows, 6);
    let name_at = |address: u16| symbols.and_then(|s| s.name_at(address)).map(str::to_owned);
    // an operand: the label at it, or just before it (`label+1`: the byte an instruction patches)
    let operand_name = |address: u16| {
        name_at(address).or_else(|| {
            (1..=OPERAND_NEAR).find_map(|back| {
                name_at(address.wrapping_sub(back)).map(|name| format!("{name}+{back}"))
            })
        })
    };
    let f = bemu_chips::z80::HasValue::value(mb.cpu().reg8(bemu_chips::z80::Reg8::F));
    let visuals = ui.visuals().clone();
    // the PC's row: plain to see (a background, a bar at the left, strong text)
    let pc_fill = super::theme::current_line(&visuals);
    let pc_bar = super::theme::current_line_bar(&visuals);
    // the list takes the window's width: the instruction column what is left
    let room = ui.available_width() - BAR - GAP;
    let others = GUTTER + DOT + ADDRESS + BYTES + COST + BRANCH + 7.0 * GAP;
    // (a narrow window: the labels give way first, then the instructions)
    let label_width = (room - others - TEXT).clamp(LABEL_NARROW, LABEL);
    let fixed = others + label_width;
    let width = room.max(fixed + TEXT_NARROW);
    let text_width = width - fixed;
    let (list, list_response) = ui.allocate_exact_size(
        egui::vec2(width + GAP + BAR, ROW * rows as f32),
        egui::Sense::hover(),
    );
    let mut rows_y = Vec::with_capacity(instructions.len());
    let gutter = egui::Rect::from_min_size(list.min, egui::vec2(GUTTER, list.height()));
    // the columns' left edges, from the list's
    let columns: Vec<(f32, f32)> = {
        let widths = [GUTTER, DOT, ADDRESS, label_width, BYTES, text_width, COST, BRANCH];
        let mut x = 0.0;
        widths
            .iter()
            .map(|&w| {
                let at = (x, w);
                x += w + GAP;
                at
            })
            .collect()
    };
    let mut list_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(egui::Rect::from_min_size(list.min, egui::vec2(width, list.height())))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    list_ui.set_clip_rect(list.intersect(ui.clip_rect()));
    let ui_list = &mut list_ui;
    // (stopped, nothing moves: the PC's label scrolls under the pointer, as the others)
    let paused = target.debugger().is_some_and(|d| d.paused());
    let activity = target.debugger().and_then(|debugger| debugger.activity());
    let mut new_address = None;
    let mut menu_at = window.menu_at;
    for (index, instruction) in instructions.iter().enumerate() {
        let at = instruction.address;
        let here = Some(index) == pc_row;
        let row = egui::Rect::from_min_size(
            list.min + egui::vec2(0.0, ROW * index as f32),
            egui::vec2(width, ROW),
        );
        rows_y.push(row.center().y);
        if here {
            ui_list.painter().rect_filled(row, 2.0, pc_fill);
            ui_list.painter().rect_filled(
                egui::Rect::from_min_size(row.min, egui::vec2(3.0, ROW)),
                0.0,
                pc_bar,
            );
        } else if index % 2 == 1 {
            ui_list.painter().rect_filled(row, 0.0, visuals.faint_bg_color);
        }
        // run since the program is followed (the Access map and profile window)
        let times = activity.map_or(0, |activity| activity.executed(at));
        if times > 0 && !here {
            ui_list.painter().rect_filled(
                egui::Rect::from_min_size(row.min, egui::vec2(2.0, ROW)),
                0.0,
                super::theme::active(&visuals),
            );
        }
        // a column of the row, as a Ui of its own, named by its place in the list: a row with
        // more in it (a branch's button) does not rename those below, whose menu may be open
        let cell = |ui: &mut egui::Ui, column: usize| {
            let (x, w) = columns[column];
            let id = ui.scope_id().with(("cell", index, column));
            ui.new_child(
                egui::UiBuilder::new()
                    .scope_id(id)
                    .max_rect(egui::Rect::from_min_size(
                        row.min + egui::vec2(x, 0.0),
                        egui::vec2(w, ROW),
                    ))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            )
        };
        let strong = |text: egui::RichText| if here { text.strong() } else { text };
        let marked = target
            .debugger()
            .is_some_and(|d| d.has_exec_breakpoint(at, mb));
        if breakpoint_dot(&mut cell(ui_list, 1), marked)
            .on_hover_text(if marked {
                "Remove the breakpoint"
            } else {
                "Breakpoint here"
            })
            .clicked()
        {
            bus.push_with(id!("breakpoint-toggle"), Some(Arg::Number(i64::from(at))));
        }
        // (the address the menu was opened on, not this row's of this frame)
        let mut menu = |ui: &mut egui::Ui,
                        at: u16,
                        new_address: &mut Option<u16>,
                        note_asked: &mut Option<(bool, u16)>,
                        links: &mut Vec<Link>| {
            let marked = target
                .debugger()
                .is_some_and(|d| d.has_exec_breakpoint(at, mb));
            if ui.button("Run to here").clicked() {
                bus.push_with(id!("debug-run-to-address"), Some(Arg::Number(i64::from(at))));
                ui.close();
            }
            if ui.button("Set the PC here").clicked() {
                bus.push_with(id!("debug-set-pc"), Some(Arg::Number(i64::from(at))));
                ui.close();
            }
            if ui
                .button(if marked {
                    "Remove the breakpoint"
                } else {
                    "Add a breakpoint"
                })
                .clicked()
            {
                bus.push_with(id!("breakpoint-toggle"), Some(Arg::Number(i64::from(at))));
                ui.close();
            }
            if ui.button("Disassemble from here").clicked() {
                *new_address = Some(at);
                ui.close();
            }
            if ui
                .button("Disassemble from here, in another window")
                .clicked()
            {
                links.push(Link {
                    view: View::Disassembly,
                    address: at,
                    new: true,
                });
                ui.close();
            }
            if ui.button("Show in the memory window").clicked() {
                links.push(Link {
                    view: View::Memory,
                    address: at,
                    new: false,
                });
                ui.close();
            }
            super::counters::label_entries(ui, target, bus, at);
            ui.separator();
            if ui.button("Label…").on_hover_text("Name this address (Debug > Code and memory > Label)").clicked() {
                *note_asked = Some((true, at));
                ui.close();
            }
            if ui.button("Comment…").on_hover_text("Write a comment on this address, shown beside its instruction").clicked() {
                *note_asked = Some((false, at));
                ui.close();
            }
            let number = notes.is_some_and(|notes| notes.keeps_number(at));
            if ui
                .button(if number { "Operand as a label" } else { "Operand as a number" })
                .on_hover_text("The operand of this instruction: a number, where a label happens to have its value")
                .clicked()
            {
                bus.push_with(id!("operand-number-toggle"), Some(Arg::Number(i64::from(at))));
                ui.close();
            }
        };
        // the instruction the PC jumped into the middle of: the code is read two ways
        let overlapped = {
            let into = pc.wrapping_sub(at);
            into > 0 && usize::from(into) < instruction.bytes.len()
        };
        let mut address_text = strong(egui::RichText::new(format!("{at:04X}")).monospace());
        if overlapped {
            address_text = address_text.italics().color(pc_bar);
        }
        let address = cell(ui_list, 2)
            .add(egui::Label::new(address_text).sense(egui::Sense::click()))
            .on_hover_text(if overlapped {
                format!(
                    "The PC (0x{pc:04X}) is inside this instruction: the next rows are decoded from it.\nRight click: run to here, set the PC, breakpoint, memory"
                )
            } else {
                "Right click: run to here, set the PC, breakpoint, memory".to_owned()
            });
        if address.secondary_clicked() {
            menu_at = Some(at);
        }
        address.context_menu(|ui| menu(ui, menu_at.unwrap_or(at), &mut new_address, &mut note_asked, links));
        // the labels: a column of its own width, a long one scrolling under the pointer (and
        // always on the PC's row while the machine runs)
        let labels = row_labels(at, instruction.bytes.len(), name_at);
        let label_color = if here {
            visuals.strong_text_color()
        } else {
            super::theme::symbol(&visuals)
        };
        let label = super::marquee::Marquee::new(if labels.is_empty() {
            String::new()
        } else {
            format!("{labels}:")
        })
        .monospace()
        .color(label_color)
        .width(label_width)
        .always(here && !paused)
        .show(&mut cell(ui_list, 3));
        if !labels.is_empty() {
            // (what scrolls senses no click by itself)
            let label = label.interact(egui::Sense::click()).on_hover_text(format!(
                "{labels}\n(label-N: a label N bytes inside the instruction)"
            ));
            if label.secondary_clicked() {
                menu_at = Some(at);
            }
            label.context_menu(|ui| menu(ui, menu_at.unwrap_or(at), &mut new_address, &mut note_asked, links));
            super::counters::to_source(label, target, bus, at);
        }
        let hex: Vec<String> = instruction
            .bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        cell(ui_list, 4).add(
            egui::Label::new(
                egui::RichText::new(hex.join(" "))
                    .monospace()
                    .color(visuals.weak_text_color()),
            ),
        );
        // (an operand kept as a number names no label)
        let keeps_number = notes.is_some_and(|notes| notes.keeps_number(at));
        let mut text = super::chips::with_labels(&instruction.text, at, &instruction.bytes, |address| {
            operand_name(address).filter(|_| !keeps_number)
        });
        let branch = super::chips::branch(at, &instruction.bytes, f);
        if let Some((_, Some(taken))) = branch {
            if here {
                text.push_str(if taken { "  (taken)" } else { "  (not taken)" });
            }
        }
        // (the row of the PC in one colour, on its own background)
        let mut pieces = if here { Vec::new() } else { super::listing::instruction(&visuals, &text) };
        // the comment written on the address, after the instruction
        if let Some(comment) = notes.and_then(|notes| notes.comment_at(at)) {
            let start = text.len();
            text.push_str(&format!("  ; {comment}"));
            if !here {
                pieces.push((start..text.len(), visuals.weak_text_color()));
            }
        }
        let code = text.clone();
        let shown = super::marquee::Marquee::new(text)
            .pieces(pieces)
            .monospace()
            .color(if here {
                visuals.strong_text_color()
            } else {
                visuals.text_color()
            })
            .width(text_width)
            .show(&mut cell(ui_list, 5));
        super::counters::countable(shown, target, bus, || super::counters::labels_in(target, &code));
        cell(ui_list, 6).add(
            egui::Label::new(
                egui::RichText::new(match instruction.cost {
                    Some(nops) => fmt::plural(nops as usize, "NOP"),
                    None => String::new(),
                })
                .color(visuals.weak_text_color()),
            ),
        )
        .on_hover_text(match times {
            0 => "Not seen run (Debug > Code and memory > Access map and profile)".to_owned(),
            _ => format!("Run {}", fmt::plural(times as usize, "time")),
        });
        // ACE's "» &1F25": the disassembly from where it goes
        if let Some(destination) = branch.and_then(|(target, _)| target) {
            let there = cell(ui_list, 7)
                .small_button(format!("» 0x{destination:04X}"))
                .on_hover_text("Disassemble from there");
            if super::counters::countable(there, target, bus, || vec![destination]).clicked() {
                new_address = Some(destination);
            }
        }
    }
    window.menu_at = menu_at;
    if let Some((label, at)) = note_asked {
        // what it has now, to change
        let text = match label {
            true => all_symbols.and_then(|symbols| symbols.own_name_at(at)).unwrap_or_default().to_owned(),
            false => notes.and_then(|notes| notes.comment_at(at)).unwrap_or_default().to_owned(),
        };
        window.note = Some(NoteEdit { label, at, text, focus: true });
    }
    if !rows_y.is_empty() {
        super::chips::paint_arcs(ui.painter(), gutter, &rows_y, &arcs, pc_row);
    }
    if let Some(address) = new_address {
        window.go_to(fmt::address(address));
    }
    // the wheel over the list scrolls it, not the window
    let mut scroll_rows = 0;
    if list_response.contains_pointer() {
        let delta = ui.input(|i| i.smooth_scroll_delta.y);
        if delta != 0.0 {
            ui.input_mut(|i| i.smooth_scroll_delta.y = 0.0);
            window.wheel += delta;
            scroll_rows = -(window.wheel / ROW).trunc() as i32;
            window.wheel %= ROW;
        }
    }
    // the bar: the 64K, the rows shown on it; a click or a drag goes there
    let bar = egui::Rect::from_min_max(egui::pos2(list.right() - BAR, list.top()), list.max);
    let bar_response = ui.interact(
        bar,
        ui.make_persistent_id((id, "bar")),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter();
    painter.rect_filled(bar, 3.0, visuals.extreme_bg_color);
    let span = instructions
        .last()
        .map_or(1, |i| i.address.wrapping_sub(top) as usize + i.bytes.len())
        .max(1);
    let y = |address: f32| bar.top() + bar.height() * address / 65536.0;
    let thumb = egui::Rect::from_x_y_ranges(
        bar.x_range(),
        // at least 6 points high, within the bar (rows shown up to &FFFF and over)
        {
            let start = y(f32::from(top)).min(bar.bottom() - 6.0);
            start..=y(f32::from(top) + span as f32).clamp(start + 6.0, bar.bottom())
        },
    );
    let thumb_color = if bar_response.hovered() || bar_response.dragged() {
        visuals.widgets.hovered.fg_stroke.color
    } else {
        visuals.widgets.inactive.bg_fill
    };
    painter.rect_filled(thumb, 3.0, thumb_color);
    painter.hline(bar.x_range(), y(f32::from(pc)), egui::Stroke::new(2.0, pc_bar));
    let mut new_top = None;
    if let Some(pointer) = bar_response.interact_pointer_pos() {
        if bar_response.clicked() || bar_response.dragged() {
            let at = ((pointer.y - bar.top()) / bar.height()).clamp(0.0, 1.0) * 65535.0;
            new_top = Some(at as u16);
        }
    }
    bar_response.on_hover_text("The memory: the rows shown, the PC (a line); click or drag");
    if scroll_rows != 0 {
        new_top = Some(moved(top, scroll_rows, read));
    }
    if let Some(top) = new_top {
        window.top = Some(top);
    }
    let first = instructions.first().map_or(anchor, |i| i.address);
    ui.horizontal(|ui| {
        ui.label(format!("From 0x{first:04X} ({first})"));
        if ui
            .button("» Edit…")
            .on_hover_text("The memory window there")
            .clicked()
        {
            links.push(Link {
                view: View::Memory,
                address: first,
                new: false,
            });
        }
    });
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::ui::tests::Target;

    fn target() -> Target {
        Target(
            bemu_core::motherboard::Motherboard::default(),
            bemu_commands::commands::debugger(),
            bemu_commands::commands::HostSettings::default(),
        )
    }

    /// A frame of `show` in a large page, with `events`.
    fn frame(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        mut show: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 1800.0),
            )),
            events,
            focused: true,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |root| {
            egui::CentralPanel::default().show(root, |ui| show(ui));
        });
        output.textures_delta.clear();
        output
    }

    /// The texts `text` drawn in `output`: where (their centre), and their first colour.
    fn texts(output: &egui::FullOutput, text: &str) -> Vec<(egui::Pos2, egui::Color32)> {
        fn find(shape: &egui::Shape, text: &str, found: &mut Vec<(egui::Pos2, egui::Color32)>) {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    let color = t.galley.job.sections.first().map(|s| s.format.color);
                    found.push((
                        t.pos + t.galley.rect.center().to_vec2(),
                        color.unwrap_or(t.fallback_color),
                    ));
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| find(s, text, found)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for clipped in &output.shapes {
            find(&clipped.shape, text, &mut found);
        }
        found
    }

    /// A click of `button` at `at`: the events of its two frames.
    fn click(at: egui::Pos2, button: egui::PointerButton) -> [Vec<egui::Event>; 2] {
        let event = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        [
            vec![egui::Event::PointerMoved(at), event(true)],
            vec![event(false)],
        ]
    }

    /// A Memory window that looks through a paging of its own does not poke (the poke is the
    /// CPU's write, somewhere else); following the emulator's, it does.
    #[test]
    fn a_poke_is_written_only_through_the_emulators_paging() {
        let mut target = target();
        let mut bus = CommandBus::default();
        let mut window = MemoryWindow::default();
        window.poke = "&4000 A5".to_owned();
        let before = target.0.read_byte(0x4000);
        assert_ne!(before, 0xa5);
        for (follow, written) in [(false, before), (true, 0xa5)] {
            window.paging.follow = follow;
            let ctx = egui::Context::default();
            let mut links = Vec::new();
            let mut draw = |events| {
                frame(&ctx, events, |ui| {
                    memory(ui, &target, &mut bus, &mut window, &mut links, "m")
                })
            };
            draw(Vec::new());
            let output = draw(Vec::new());
            // (the paging's form has a Write of its own, above)
            let at = texts(&output, "Write")
                .into_iter()
                .map(|(at, _)| at)
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .expect("the poke's button");
            for events in click(at, egui::PointerButton::Primary) {
                draw(events);
            }
            bus.run(&mut target);
            assert_eq!(target.0.read_byte(0x4000), written, "follow: {follow}");
        }
    }

    /// What is typed in Go to that is no address nor symbol is in the error colour.
    #[test]
    fn an_address_not_understood_is_in_the_error_colour() {
        let target = target();
        let mut bus = CommandBus::default();
        let mut window = MemoryWindow::default();
        let ctx = egui::Context::default();
        let error = ctx.global_style().visuals.error_fg_color;
        let mut links = Vec::new();
        for (text, wrong) in [("nowhere", true), ("&4321", false)] {
            window.address = text.to_owned();
            let output = frame(&ctx, Vec::new(), |ui| {
                memory(ui, &target, &mut bus, &mut window, &mut links, "m")
            });
            let colours = texts(&output, text);
            assert_eq!(colours.len(), 1, "{text}");
            assert_eq!(colours[0].1 == error, wrong, "{text}");
        }
    }

    /// The menu of a row acts on the address it was opened on: following the PC, the list
    /// moves under the menu, and the row shows another address since.
    #[test]
    fn a_row_menu_acts_on_the_address_it_was_opened_on() {
        let mut target = target();
        // NOPs around the PC, in RAM: each row an instruction of one byte
        for address in 0x7f00..0x8100 {
            target.0.write_byte(address, 0);
        }
        target.0.set_pc(0x8000);
        target.1.set_paused(true);
        let mut bus = CommandBus::default();
        let mut window = DisassemblyWindow::default();
        // (the registers folded away: lit when they change, they would close the menu)
        window.restore_registers = Some(false);
        let ctx = egui::Context::default();
        let mut links = Vec::new();
        macro_rules! draw {
            ($events:expr) => {
                frame(&ctx, $events, |ui| {
                    disassembly(ui, &target, &mut bus, &mut window, &mut links, "d")
                })
            };
        }
        for _ in 0..40 {
            draw!(Vec::new());
        }
        let output = draw!(Vec::new());
        let row = texts(&output, "8003")[0].0;
        for events in click(row, egui::PointerButton::Secondary) {
            draw!(events);
        }
        // the machine moves on: the row is another instruction's
        target.0.set_pc(0x8010);
        draw!(Vec::new());
        let output = draw!(Vec::new());
        assert!(texts(&output, "8003").is_empty(), "the list moved");
        let item = texts(&output, "Set the PC here")[0].0;
        for events in click(item, egui::PointerButton::Primary) {
            draw!(events);
        }
        bus.run(&mut target);
        assert_eq!(target.0.pc(), 0x8003);
    }

    /// The menu of a row writes a comment on its address (shown after the instruction), names
    /// it, and keeps the operand of its instruction as a number.
    #[test]
    fn a_row_menu_comments_names_and_keeps_a_number() {
        let mut target = target();
        for address in 0x7f00..0x8100 {
            target.0.write_byte(address, 0);
        }
        // LD HL,&8003 at &8000: its operand is the address named below
        for (at, byte) in [0x21, 0x03, 0x80].into_iter().enumerate() {
            target.0.write_byte(0x8000 + at as u16, byte);
        }
        target.0.set_pc(0x8000);
        target.1.set_paused(true);
        let mut bus = CommandBus::default();
        let mut window = DisassemblyWindow::default();
        window.restore_registers = Some(false);
        let ctx = egui::Context::default();
        let mut links = Vec::new();
        macro_rules! draw {
            ($events:expr) => {
                frame(&ctx, $events, |ui| {
                    disassembly(ui, &target, &mut bus, &mut window, &mut links, "d")
                })
            };
        }
        // an item of the menu of the row at `address` clicked, and what it asks typed
        macro_rules! choose {
            ($address:expr, $item:expr, $typed:expr) => {{
                for _ in 0..3 {
                    draw!(Vec::new());
                }
                let output = draw!(Vec::new());
                let row = texts(&output, $address)[0].0;
                for events in click(row, egui::PointerButton::Secondary) {
                    draw!(events);
                }
                let output = draw!(Vec::new());
                let item = texts(&output, $item)[0].0;
                for events in click(item, egui::PointerButton::Primary) {
                    draw!(events);
                }
                let typed: Option<&str> = $typed;
                if let Some(typed) = typed {
                    // (its field has the keyboard once drawn)
                    draw!(Vec::new());
                    draw!(vec![egui::Event::Text(typed.to_owned())]);
                    draw!(vec![egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }]);
                }
                bus.run(&mut target);
            }};
        }
        for _ in 0..40 {
            draw!(Vec::new());
        }
        choose!("8003", "Comment…", Some("the loop starts here"));
        assert_eq!(target.1.notes().comment_at(0x8003), Some("the loop starts here"));
        assert!(window.note.is_none(), "written: its field is gone");
        let output = draw!(Vec::new());
        let shown = |output: &egui::FullOutput, wanted: &str| {
            fn any(shape: &egui::Shape, wanted: &str) -> bool {
                match shape {
                    egui::Shape::Text(text) => text.galley.text().contains(wanted),
                    egui::Shape::Vec(shapes) => shapes.iter().any(|shape| any(shape, wanted)),
                    _ => false,
                }
            }
            output.shapes.iter().any(|clipped| any(&clipped.shape, wanted))
        };
        assert!(shown(&output, "; the loop starts here"), "the comment is after its instruction");

        choose!("8003", "Label…", Some("again"));
        assert_eq!(target.1.symbols().own_name_at(0x8003), Some("again"));
        let output = draw!(Vec::new());
        assert!(shown(&output, "again:") && shown(&output, "LD HL, again"), "the label, and the operand named after it");

        // the operand of the instruction at &8000: the number it is
        choose!("8000", "Operand as a number", None);
        assert!(target.1.notes().keeps_number(0x8000));
        let output = draw!(Vec::new());
        assert!(shown(&output, "again:") && !shown(&output, "LD HL, again") && shown(&output, "LD HL, 0x8003"));
        choose!("8000", "Operand as a label", None);
        assert!(!target.1.notes().keeps_number(0x8000));
    }

    /// A row that gets a branch's button (its bytes changed) leaves the menu open on a row
    /// below it as it is.
    #[test]
    fn a_row_with_more_in_it_keeps_the_menus_below() {
        let mut target = target();
        for address in 0x7f00..0x8100 {
            target.0.write_byte(address, 0);
        }
        target.0.set_pc(0x8000);
        target.1.set_paused(true);
        let mut bus = CommandBus::default();
        let mut window = DisassemblyWindow::default();
        window.restore_registers = Some(false);
        let ctx = egui::Context::default();
        let mut links = Vec::new();
        macro_rules! draw {
            ($events:expr) => {
                frame(&ctx, $events, |ui| {
                    disassembly(ui, &target, &mut bus, &mut window, &mut links, "d")
                })
            };
        }
        for _ in 0..40 {
            draw!(Vec::new());
        }
        let output = draw!(Vec::new());
        let row = texts(&output, "8006")[0].0;
        for events in click(row, egui::PointerButton::Secondary) {
            draw!(events);
        }
        assert!(!texts(&draw!(Vec::new()), "Set the PC here").is_empty());
        // JP &8020 above it: a row with a button (three NOPs less, but the same row stays below)
        for (address, byte) in [(0x7ffd, 0xc3), (0x7ffe, 0x20), (0x7fff, 0x80)] {
            target.0.write_byte(address, byte);
        }
        draw!(Vec::new());
        assert!(!texts(&draw!(Vec::new()), "Set the PC here").is_empty(), "the menu closed");
    }

    /// Following the PC, the list starts a fixed number of instructions before it: one
    /// instruction executed, the list moves by one (the first row leaves, one comes at the end).
    #[test]
    fn the_list_moves_by_one_instruction_with_the_pc() {
        // LD A,1 (2 bytes), NOPs, LD HL,&1234 (3 bytes), NOPs
        let mut memory = vec![0u8; 0x100];
        memory[0x10..0x12].copy_from_slice(&[0x3e, 0x01]);
        memory[0x14..0x17].copy_from_slice(&[0x21, 0x34, 0x12]);
        let read = |address: u16| memory[usize::from(address) & 0xff];
        // the PC on &17, 4 rows before it: &14 (LD HL), &13, &12, &10 (LD A)
        assert_eq!(moved(0x17, -4, read), 0x10);
        // the PC one instruction further (&18): the first row is now the next one, &12
        assert_eq!(moved(0x18, -4, read), 0x12);
        assert_eq!(moved(0x10, 1, read), 0x12);
        assert_eq!(moved(0x12, 3, read), 0x17);
        assert_eq!(moved(0x12, 0, read), 0x12);
    }

    /// The list goes on through the relative jumps, wherever they are and wherever they go:
    /// each is a row, written with the address it jumps to. (An instruction measured as if it
    /// were at address 0 has no length when its jump is too far from there: the list stopped
    /// at the first one.)
    #[test]
    fn the_list_goes_through_the_relative_jumps() {
        #[rustfmt::skip]
        let program = [
            0x06, 0x10, // 8000 LD B,&10
            0x3c,       // 8002 INC A
            0x10, 0xfd, // 8003 DJNZ &8002
            0x28, 0x04, // 8005 JR Z,&800B
            0x38, 0xf7, // 8007 JR C,&8000
            0x18, 0xfe, // 8009 JR &8009
            0x30, 0xf3, // 800B JR NC,&8000
            0x20, 0x00, // 800D JR NZ,&800F
            0xc9,       // 800F RET
        ];
        let read = |address: u16| program.get(usize::from(address.wrapping_sub(0x8000))).copied().unwrap_or(0);
        let rows = list_rows(0x8000, 9, 0x8000, read);
        let rows: Vec<_> = rows.iter().map(|row| (row.address, row.text.as_str(), row.cost)).collect();
        assert_eq!(
            rows,
            [
                (0x8000, "LD B, 0x10", Some(2)),
                (0x8002, "INC A", Some(1)),
                (0x8003, "DJNZ 0x8002", Some(3)),
                (0x8005, "JR Z, 0x800b", Some(2)),
                (0x8007, "JR C, 0x8000", Some(2)),
                (0x8009, "JR 0x8009", Some(3)),
                (0x800b, "JR NC, 0x8000", Some(2)),
                (0x800d, "JR NZ, 0x800f", Some(2)),
                (0x800f, "RET", Some(3)),
            ]
        );
        // and the rows above an address are found through them
        assert_eq!(moved(0x800f, -3, read), 0x8009);
        assert_eq!(moved(0x8003, 4, read), 0x800b);
    }

    /// The PC in the middle of an instruction of the list: from it, the instructions are those
    /// decoded from the PC, whose row is in the list.
    #[test]
    fn a_pc_inside_an_instruction_starts_a_row() {
        // &10: LD HL,&003E (21 3E 00)... the PC jumps to &11: LD A,0 (3E 00)
        let mut memory = vec![0u8; 0x100];
        memory[0x10..0x13].copy_from_slice(&[0x21, 0x3e, 0x00]);
        let read = |address: u16| memory[usize::from(address) & 0xff];
        let rows = list_rows(0x0e, 6, 0x11, read);
        let addresses: Vec<u16> = rows.iter().map(|r| r.address).collect();
        assert_eq!(addresses, vec![0x0e, 0x0f, 0x10, 0x11, 0x13, 0x14]);
        assert_eq!(rows[3].bytes, vec![0x3e, 0x00]);
        // the instruction it is in on the last row: the first row leaves for the PC's
        let rows = list_rows(0x0e, 3, 0x11, read);
        let addresses: Vec<u16> = rows.iter().map(|r| r.address).collect();
        assert_eq!(addresses, vec![0x0f, 0x10, 0x11]);
        // a PC starting a row, or out of the list: the plain decoding
        let rows = list_rows(0x0e, 4, 0x10, read);
        assert_eq!(rows.iter().map(|r| r.address).collect::<Vec<_>>(), vec![0x0e, 0x0f, 0x10, 0x13]);
        assert_eq!(list_rows(0x0e, 4, 0x80, read).len(), 4);
    }

    /// A label inside an instruction (basm's `label+*`, `label+1`) is shown on its row as
    /// `label-N`, N bytes after the instruction's start.
    #[test]
    fn a_label_inside_an_instruction_is_written_with_its_distance() {
        let name_at = |address: u16| match address {
            0x4000 => Some("loop".to_owned()),
            0x4001 => Some("value".to_owned()),
            0x4003 => Some("next".to_owned()),
            _ => None,
        };
        // LD A,n at &4000: its byte n is `value`
        assert_eq!(row_labels(0x4000, 2, name_at), "loop, value-1");
        // LD HL,nn at &4001: `value` is the instruction itself; `next` is its high byte
        assert_eq!(row_labels(0x4001, 3, name_at), "value, next-2");
        assert_eq!(row_labels(0x4010, 1, name_at), "");
    }

    #[test]
    fn the_rows_before_a_start_fall_into_step_with_it() {
        // NOPs, then LD HL,&2121 (21 21 21) right before the start: from far enough back the
        // decoding must take 21 21 21 as one instruction and land on the start
        let mut memory = vec![0u8; 0x100];
        memory[0x40..0x43].copy_from_slice(&[0x21, 0x21, 0x21]);
        memory[0x43] = 0xc9; // the start: RET
        let read = |address: u16| memory[usize::from(address) & 0xff];
        let start = start_before(0x43, 2, read).unwrap();
        // two instructions before: a NOP at &3F, the LD at &40
        assert_eq!(start, 0x3f);
        let one = start_before(0x43, 1, read).unwrap();
        assert_eq!(one, 0x40);
        assert_eq!(start_before(0x43, 0, read), Some(0x43));
    }
}
