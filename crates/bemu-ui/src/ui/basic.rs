//! The BASIC debugger: the program as the interpreter runs it (the lines hidden from `LIST`
//! too), its line and statement breakpoints, the statement run, its run controls (BASIC
//! statements, not Z80 instructions), the interpreter's buffers and `GOSUB` / `FOR` / `WHILE`
//! stack; and the BASIC variables window. What they show is cpclib-basic's reading of the
//! memory ([`bemu_basic`]), what they change goes through the commands.

use std::hash::{Hash, Hasher};

use bemu_api::{BasicStackKind, BasicValue, BasicVarKind};
use bemu_basic::basic_program::{self, Hidden, ListedLine};
use bemu_commands::commands::{self, Arg, CommandBus, CommandTarget};
use bemu_core::motherboard::Motherboard;

use super::views::push;
use super::widgets::{icon_button, Icon};
use super::window::{Cx, ViewWindow};

/// The program decoded, kept while its bytes do not change.
struct Program {
    hash: Option<u64>,
    lines: Result<Vec<ListedLine>, String>,
}

impl Default for Program {
    fn default() -> Self {
        Self {
            hash: None,
            lines: Ok(Vec::new()),
        }
    }
}

impl Program {
    /// The program in `mb`, decoded again only when its bytes changed.
    fn refresh(&mut self, mb: &Motherboard) -> &Result<Vec<ListedLine>, String> {
        let state = basic_program::state(mb);
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        state.prog_start.hash(&mut hasher);
        for address in state.prog_start..state.txttop.max(state.prog_start) {
            mb.read_video_ram_byte(address).hash(&mut hasher);
        }
        let hash = hasher.finish();
        if self.hash != Some(hash) {
            self.hash = Some(hash);
            self.lines = basic_program::listing(mb);
        }
        &self.lines
    }
}

/// The lines of the program in `mb` whose number starts with `query` (all of them for an
/// empty one), with the start of their text: what a BASIC line argument offers.
pub(super) fn line_choices(mb: &Motherboard, query: &str) -> Vec<(u16, String)> {
    let query = query.trim();
    basic_program::listing(mb)
        .unwrap_or_default()
        .iter()
        .filter(|line| line.number.to_string().starts_with(query))
        .map(|line| {
            let text: Vec<&str> = line.statements.iter().map(|s| s.text.as_str()).collect();
            let mut text = text.join(":");
            if text.chars().count() > 48 {
                text = text.chars().take(47).collect::<String>() + "…";
            }
            (line.number, text)
        })
        .collect()
}

/// A field to type a line number in, the program's lines that match listed under it (the
/// arrows choose one, a click or Enter takes it): the line taken, if one is.
pub(super) fn line_picker(
    ui: &mut egui::Ui,
    mb: &Motherboard,
    query: &mut String,
    selected: &mut usize,
    focus: &mut bool,
) -> Option<u16> {
    let field = ui.add(
        egui::TextEdit::singleline(query)
            .hint_text("a line of the program: type its number")
            .desired_width(f32::INFINITY),
    );
    if *focus {
        field.request_focus();
        *focus = false;
    }
    if field.changed() {
        *selected = 0;
    }
    let choices = line_choices(mb, query);
    let (up, down, enter) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowUp),
            i.key_pressed(egui::Key::ArrowDown),
            i.key_pressed(egui::Key::Enter),
        )
    });
    if down && *selected + 1 < choices.len() {
        *selected += 1;
    }
    if up {
        *selected = selected.saturating_sub(1);
    }
    *selected = (*selected).min(choices.len().saturating_sub(1));
    let mut taken = None;
    if choices.is_empty() {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            if query.trim().is_empty() {
                "No program in memory"
            } else {
                "No line of the program starts so"
            },
        );
    }
    egui::ScrollArea::vertical()
        .max_height(220.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (index, (number, text)) in choices.iter().enumerate() {
                let label = egui::RichText::new(format!("{number:>5}  {text}")).monospace();
                let response = ui.add(egui::Button::selectable(index == *selected, label));
                if index == *selected && (up || down) {
                    response.scroll_to_me(None);
                }
                if response.clicked() {
                    taken = Some(*number);
                }
            }
        });
    if enter {
        // the line typed exactly, else the one chosen in the list
        let exact = query.trim().parse::<u16>().ok().filter(|n| choices.iter().any(|(c, _)| c == n));
        taken = exact.or_else(|| choices.get(*selected).map(|(n, _)| *n));
    }
    taken
}

/// The BASIC run controls: Run, Pause, the steps (of BASIC statements), run to a line.
fn basic_controls(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    ui.horizontal_wrapped(|ui| {
        let enabled = |id: &str| commands::state(id, target).enabled;
        if icon_button(ui, Icon::Run, "Run", enabled("debug-run"))
            .on_hover_text("Resume the emulation")
            .clicked()
        {
            push(bus, "debug-run", None);
        }
        if icon_button(ui, Icon::Pause, "Pause", enabled("basic-pause"))
            .on_hover_text("Stop the BASIC program at its next statement")
            .clicked()
        {
            push(bus, "basic-pause", None);
        }
        for (id, icon, label, help) in [
            ("basic-step", Some(Icon::Step), "Statement", "Run to the next statement"),
            ("basic-step-line", None, "Line", "Run to the next line"),
            ("basic-step-over", Some(Icon::StepOver), "Over", "Run to the next statement, a GOSUB as a whole"),
            ("basic-step-out", Some(Icon::StepOut), "Out", "Run until the GOSUB returns"),
        ] {
            let clicked = match icon {
                Some(icon) => icon_button(ui, icon, label, enabled(id)),
                None => ui.add_enabled(enabled(id), egui::Button::new(label)),
            }
            .on_hover_text(help)
            .clicked();
            if clicked {
                push(bus, id, None);
            }
        }
        if ui
            .add_enabled(enabled("basic-run-to"), egui::Button::new("Run to line…"))
            .on_hover_text("Run to a line of the program, once")
            .clicked()
        {
            push(bus, "basic-run-to", None);
        }
    });
    super::widgets::rule(ui);
}

/// The BASIC debugger window.
#[derive(Default)]
pub(super) struct BasicWindow {
    program: Program,
    /// The statement shown as run, to scroll to it when it changes.
    shown: Option<u16>,
    /// The interpreter's areas and stack shown.
    details: bool,
    /// Go to a line.
    find: String,
    find_line: Option<u16>,
    /// The bytes of each line not shown.
    no_bytes: bool,
}

/// The bytes of a line shown on a row of the listing, and the width of their column.
const BYTES_PER_ROW: usize = 8;
const BYTES_WIDTH: f32 = 186.0;
/// The bytes of a line shown at most (a length read from a damaged program can be anything).
const BYTES_SHOWN: u16 = 256;

impl ViewWindow for BasicWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        let mb = target.motherboard();
        let Some(debugger) = target.debugger() else {
            ui.weak("The BASIC debugger needs the debugger (Debug > Debugger)");
            return;
        };
        basic_controls(ui, target, bus);
        let paused = debugger.paused();
        let state = basic_program::state(mb);
        let lines = match self.program.refresh(mb) {
            Ok(lines) => lines.clone(),
            Err(error) => {
                ui.colored_label(ui.visuals().error_fg_color, format!("The program cannot be read: {error}"));
                return;
            }
        };
        let info = bemu_basic::basic_info::program_info(mb, &lines);

        // the summary
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("BASIC 1.{}", info.basic_ver % 10));
            ui.separator();
            ui.label(format!("{} lines", info.lines));
            if info.hidden_lines > 0 {
                ui.label(
                    egui::RichText::new(format!("({} hidden from LIST)", info.hidden_lines))
                        .color(ui.visuals().warn_fg_color),
                );
            }
            ui.separator();
            ui.label(format!("{} bytes", info.size));
            ui.separator();
            match info.line {
                Some(line) => {
                    let index = lines
                        .iter()
                        .find(|l| l.number == line)
                        .and_then(|l| l.statements.iter().position(|s| s.addr == info.stmt_addr));
                    let statement = index.map(|i| format!(", statement {}", i + 1)).unwrap_or_default();
                    ui.strong(format!("line {line}{statement}"));
                    ui.label(if paused { "(paused)" } else { "(running)" });
                }
                None => {
                    ui.weak("direct mode (no program running)");
                }
            }
            if info.trace {
                ui.separator();
                ui.label("TRON");
            }
            if info.protected {
                ui.separator();
                ui.label("protected");
            }
        });
        ui.horizontal(|ui| {
            ui.toggle_value(&mut self.details, "Interpreter")
                .on_hover_text("Its buffers and pointers, its GOSUB / FOR / WHILE stack");
            let mut bytes = !self.no_bytes;
            if ui
                .toggle_value(&mut bytes, "Bytes")
                .on_hover_text("The bytes each line is encoded in (its length, number, tokens and 0)")
                .changed()
            {
                self.no_bytes = !bytes;
            }
            ui.separator();
            ui.label("Go to line");
            let field = ui.add(egui::TextEdit::singleline(&mut self.find).desired_width(60.0));
            if field.changed() {
                self.find_line = self.find.trim().parse::<u16>().ok().and_then(|n| {
                    lines.iter().find(|l| l.number >= n).map(|l| l.number)
                });
            }
            let lines_bp = debugger.basic_line_breakpoints();
            let statements_bp = debugger.basic_statement_breakpoints();
            if !lines_bp.is_empty() || !statements_bp.is_empty() {
                ui.separator();
                ui.weak(format!(
                    "{} line, {} statement breakpoints",
                    lines_bp.len(),
                    statements_bp.len()
                ));
            }
        });
        if self.details {
            interpreter(ui, &info);
        }
        super::widgets::rule(ui);

        // the listing
        let current = state.line.map(|_| state.stmt_addr);
        let scroll_to_current = paused && current.is_some() && current != self.shown;
        self.shown = if paused { current } else { None };
        let line_bps = debugger.basic_line_breakpoints().clone();
        let statement_bps = debugger.basic_statement_breakpoints().clone();
        let find_line = self.find_line.take();
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if lines.is_empty() {
                    ui.weak("No program in memory");
                }
                let show_bytes = !self.no_bytes;
                for line in &lines {
                    let row = ui.horizontal_top(|ui| {
                        let marked = line_bps.contains(&line.number);
                        if super::views::breakpoint_dot(ui, marked)
                            .on_hover_text("Breakpoint on the line (its first statement)")
                            .clicked()
                        {
                            push(bus, "breakpoint-toggle-basic", Some(Arg::Text(line.number.to_string())));
                        }
                        // a hidden line: in italics, its number as its content
                        let number = egui::RichText::new(format!("{:>5}", line.number)).monospace().strong();
                        let number = match line.hidden {
                            Some(_) => number.italics(),
                            None => number,
                        };
                        let response = ui.label(number);
                        if let Some(hidden) = line.hidden {
                            response.on_hover_text(match hidden {
                                Hidden::Length => {
                                    "Hidden from LIST: the length of an earlier line covers it (it runs all the same)"
                                }
                                Hidden::LineZero => "Hidden from LIST: line 0 (LIST starts at 1)",
                            });
                        }
                        // its bytes, in a column of their own width, on as many rows as they need
                        if show_bytes {
                            let bytes: Vec<String> = (0..line.length.min(BYTES_SHOWN))
                                .map(|i| format!("{:02X}", mb.read_video_ram_byte(line.addr.wrapping_add(i))))
                                .collect();
                            let mut text = bytes
                                .chunks(BYTES_PER_ROW)
                                .map(|row| row.join(" "))
                                .collect::<Vec<_>>()
                                .join("\n");
                            if line.length > BYTES_SHOWN {
                                text.push_str(&format!("\n… {} more", line.length - BYTES_SHOWN));
                            }
                            ui.allocate_ui_with_layout(
                                egui::vec2(BYTES_WIDTH, 0.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(BYTES_WIDTH);
                                    let mut text = egui::RichText::new(text)
                                        .monospace()
                                        .color(ui.visuals().weak_text_color());
                                    if line.hidden.is_some() {
                                        text = text.italics();
                                    }
                                    ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend))
                                        .on_hover_text(format!(
                                            "&{:04X}: {} bytes (length field {})",
                                            line.addr,
                                            line.length,
                                            u16::from_le_bytes([
                                                mb.read_video_ram_byte(line.addr),
                                                mb.read_video_ram_byte(line.addr.wrapping_add(1)),
                                            ])
                                        ));
                                },
                            );
                        }
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let mut current_rect = None;
                        for (index, statement) in line.statements.iter().enumerate() {
                            if index > 0 {
                                ui.label(egui::RichText::new(":").monospace().weak());
                            }
                            let is_current = current == Some(statement.addr);
                            let has_bp = statement_bps.contains(&statement.addr);
                            let mut text = egui::RichText::new(&statement.text).monospace();
                            if line.hidden.is_some() {
                                text = text.italics();
                            }
                            if is_current {
                                text = text
                                    .background_color(egui::Color32::from_rgb(250, 220, 90))
                                    .color(egui::Color32::BLACK);
                            } else if has_bp {
                                text = text
                                    .background_color(egui::Color32::from_rgb(220, 50, 50))
                                    .color(egui::Color32::WHITE);
                            }
                            let response = ui
                                .add(egui::Label::new(text).sense(egui::Sense::click()))
                                .on_hover_text(format!(
                                    "Statement {} at &{:04X}{}. Double-click: a breakpoint on it; right click: more",
                                    index + 1,
                                    statement.addr,
                                    if statement.vars.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" ({})", statement.vars.join(", "))
                                    }
                                ));
                            let toggle = |bus: &mut CommandBus| {
                                push(
                                    bus,
                                    "breakpoint-toggle-basic",
                                    Some(Arg::Text(format!("&{:04X}", statement.addr))),
                                )
                            };
                            if response.double_clicked() {
                                toggle(bus);
                            }
                            response.context_menu(|ui| {
                                if ui
                                    .button(if has_bp {
                                        "Remove the statement's breakpoint"
                                    } else {
                                        "Breakpoint on this statement"
                                    })
                                    .clicked()
                                {
                                    toggle(bus);
                                    ui.close();
                                }
                                if ui
                                    .button(if line_bps.contains(&line.number) {
                                        "Remove the line's breakpoint"
                                    } else {
                                        "Breakpoint on this line"
                                    })
                                    .clicked()
                                {
                                    push(
                                        bus,
                                        "breakpoint-toggle-basic",
                                        Some(Arg::Text(line.number.to_string())),
                                    );
                                    ui.close();
                                }
                                if ui.button("Run to this line").clicked() {
                                    push(bus, "basic-run-to", Some(Arg::Number(i64::from(line.number))));
                                    ui.close();
                                }
                            });
                            if is_current {
                                current_rect = Some(response.rect);
                            }
                        }
                        if line.hidden.is_some() {
                            ui.add_space(8.0);
                            ui.weak("hidden");
                        }
                        current_rect
                    });
                    if scroll_to_current {
                        if let Some(rect) = row.inner {
                            ui.scroll_to_rect(rect, Some(egui::Align::Center));
                        }
                    }
                    if find_line == Some(line.number) {
                        ui.scroll_to_rect(row.response.rect, Some(egui::Align::TOP));
                    }
                }
            });
    }
}

/// The interpreter's areas and pointers, and its stack.
fn interpreter(ui: &mut egui::Ui, info: &bemu_api::BasicProgramInfo) {
    egui::Grid::new("basic-areas").striped(true).show(ui, |ui| {
        ui.strong("Area / pointer");
        ui.strong("Address");
        ui.strong("Size");
        ui.strong("Kept at");
        ui.end_row();
        for area in &info.areas {
            ui.label(&area.name);
            ui.monospace(format!("&{:04X}", area.addr));
            ui.monospace(area.size.map(|s| s.to_string()).unwrap_or_default());
            ui.monospace(area.pointer.map(|p| format!("&{p:04X}")).unwrap_or_default());
            ui.end_row();
        }
    });
    ui.add_space(4.0);
    if info.stack.is_empty() {
        ui.weak("GOSUB / FOR / WHILE stack: empty");
        return;
    }
    ui.strong("GOSUB / FOR / WHILE stack (innermost first)");
    egui::Grid::new("basic-stack").striped(true).show(ui, |ui| {
        for entry in &info.stack {
            ui.monospace(match entry.kind {
                BasicStackKind::Gosub => "GOSUB",
                BasicStackKind::For => "FOR",
                BasicStackKind::While => "WHILE",
            });
            ui.label(
                entry
                    .line
                    .map(|l| format!("line {l}"))
                    .unwrap_or_else(|| "direct mode".to_owned()),
            );
            ui.weak(match entry.kind {
                BasicStackKind::Gosub => format!("returns to &{:04X}", entry.resume),
                BasicStackKind::For => format!(
                    "loops at &{:04X}, variable at &{:04X}",
                    entry.resume,
                    entry.detail.unwrap_or_default()
                ),
                BasicStackKind::While => format!("leaves to &{:04X}", entry.resume),
            });
            ui.end_row();
        }
    });
}

/// The BASIC variables window.
#[derive(Default)]
pub(super) struct BasicVariablesWindow {
    filter: String,
}

/// The elements of an array shown at most.
const ELEMENTS_SHOWN: usize = 2000;

fn value_text(value: &BasicValue) -> String {
    match value {
        BasicValue::Integer(v) => v.to_string(),
        BasicValue::Real(v) => {
            // as PRINT would: no trailing .0
            if v.fract() == 0.0 && v.abs() < 1e9 {
                format!("{v:.0}")
            } else {
                format!("{v}")
            }
        }
        BasicValue::String(v) => format!("{v:?}"),
    }
}

fn kind_text(kind: BasicVarKind) -> &'static str {
    match kind {
        BasicVarKind::Integer => "integer",
        BasicVarKind::Real => "real",
        BasicVarKind::String => "string",
        BasicVarKind::DefFn => "DEF FN",
    }
}

/// `DEFINT a-c, i` from the 26 marks of the defaults (the real ones left out).
fn defaults_text(defaults: &str) -> String {
    let mut parts = Vec::new();
    for (mark, word) in [('%', "DEFINT"), ('$', "DEFSTR")] {
        let letters: Vec<usize> = defaults
            .chars()
            .enumerate()
            .filter(|(_, c)| *c == mark)
            .map(|(i, _)| i)
            .collect();
        if letters.is_empty() {
            continue;
        }
        let mut ranges = Vec::new();
        let mut start = letters[0];
        let mut end = start;
        for &i in &letters[1..] {
            if i == end + 1 {
                end = i;
            } else {
                ranges.push((start, end));
                start = i;
                end = i;
            }
        }
        ranges.push((start, end));
        let letter = |i: usize| (b'a' + i as u8) as char;
        let ranges: Vec<String> = ranges
            .iter()
            .map(|&(s, e)| if s == e { letter(s).to_string() } else { format!("{}-{}", letter(s), letter(e)) })
            .collect();
        parts.push(format!("{word} {}", ranges.join(",")));
    }
    parts.join("; ")
}

impl ViewWindow for BasicVariablesWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let mb = cx.target.motherboard();
        let vars = bemu_basic::basic_vars::all(mb, ELEMENTS_SHOWN);
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("BASIC 1.{}", vars.basic_ver % 10));
            ui.separator();
            ui.label(format!("{} variables, {} arrays", vars.variables.len(), vars.arrays.len()));
            let defaults = defaults_text(&vars.defaults);
            if !defaults.is_empty() {
                ui.separator();
                ui.monospace(defaults);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Filter");
            ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(140.0));
        });
        super::widgets::rule(ui);
        let filter = self.filter.trim().to_lowercase();
        let shown = |name: &str| filter.is_empty() || name.to_lowercase().contains(&filter);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if vars.variables.is_empty() && vars.arrays.is_empty() {
                    ui.weak("No variable (they appear as the program runs)");
                }
                egui::Grid::new("basic-vars").striped(true).show(ui, |ui| {
                    for variable in vars.variables.iter().filter(|v| shown(&v.name)) {
                        ui.monospace(&variable.name);
                        ui.weak(kind_text(variable.kind));
                        match &variable.value {
                            Some(value) => ui.monospace(value_text(value)),
                            None => ui.weak(format!("defined at &{:04X}", variable.addr)),
                        };
                        ui.weak(format!("&{:04X}", variable.addr));
                        ui.end_row();
                    }
                });
                for array in vars.arrays.iter().filter(|a| shown(&a.name)) {
                    let dims: Vec<String> = array.dims.iter().map(|d| d.to_string()).collect();
                    // on garbage (no program, a machine not yet booted) the sizes can be anything
                    let count = array.dims.iter().fold(1usize, |n, &d| n.saturating_mul(d as usize + 1));
                    egui::CollapsingHeader::new(
                        egui::RichText::new(format!(
                            "{}({})  {} · {} elements · &{:04X}",
                            array.name,
                            dims.join(","),
                            kind_text(array.kind),
                            count,
                            array.addr
                        ))
                        .monospace(),
                    )
                    .id_salt(("basic-array", &array.name))
                    .show(ui, |ui| {
                        egui::Grid::new(("basic-array-grid", &array.name))
                            .striped(true)
                            .show(ui, |ui| {
                                for (n, value) in array.values.iter().enumerate() {
                                    let indices: Vec<String> = bemu_basic::basic_vars::indices(&array.dims, n)
                                        .iter()
                                        .map(|i| i.to_string())
                                        .collect();
                                    ui.monospace(format!("{}({})", array.name, indices.join(",")));
                                    ui.monospace(value_text(value));
                                    ui.end_row();
                                }
                            });
                        if count > array.values.len() {
                            ui.weak(format!("… {} more", count - array.values.len()));
                        }
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_written_as_ranges() {
        let mut defaults = ['!'; 26];
        for i in [0, 1, 2, 8] {
            defaults[i] = '%';
        }
        defaults[18] = '$';
        let text: String = defaults.iter().collect();
        assert_eq!(defaults_text(&text), "DEFINT a-c,i; DEFSTR s");
        assert_eq!(defaults_text(&"!".repeat(26)), "");
    }
}
