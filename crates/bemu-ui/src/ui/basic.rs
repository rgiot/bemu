//! The BASIC debugger: the program as the interpreter runs it (the lines hidden from `LIST`
//! too), its line and statement breakpoints, the statement run, its run controls (BASIC
//! statements, not Z80 instructions), the interpreter's buffers and `GOSUB` / `FOR` / `WHILE`
//! stack; and the BASIC variables window. What they show is cpclib-basic's reading of the
//! memory ([`bemu_basic`]), what they change goes through the commands.

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};

use bemu_api::{BasicStackKind, BasicValue, BasicVarKind, BasicVariable};
use bemu_basic::basic_flow::{self, FlowKind, FlowLink, Return, StatementRef};
use bemu_basic::basic_program::{self, Hidden, ListedLine};
use bemu_commands::commands::{self, Arg, CommandBus, CommandTarget};
use bemu_core::motherboard::Motherboard;

use super::basic_arrows::Arrows;
use super::basic_changes::{element_name, Changes};
use bemu_basic::basic_assign::Assignment;
use super::widgets::{icon_button, with_chord, Icon};
use super::window::{Cx, ViewWindow};

/// The program decoded, kept while its bytes do not change.
pub(super) struct Program {
    hash: Option<u64>,
    lines: Result<Vec<ListedLine>, String>,
    /// Its lines as LIST writes them.
    texts: Vec<String>,
    /// Its jumps and loops, as written.
    arrows: Arrows,
}

impl Default for Program {
    fn default() -> Self {
        Self {
            hash: None,
            lines: Ok(Vec::new()),
            texts: Vec::new(),
            arrows: Arrows::default(),
        }
    }
}

impl Program {
    /// The program in `mb`, decoded again only when its bytes changed.
    pub(super) fn refresh(&mut self, mb: &Motherboard) -> &Result<Vec<ListedLine>, String> {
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
            self.texts = self
                .lines
                .iter()
                .flatten()
                .map(|line| {
                    let statements: Vec<&str> = line.statements.iter().map(|s| s.text.as_str()).collect();
                    format!("{} {}", line.number, statements.join(":"))
                })
                .collect();
            self.arrows = Arrows::new(
                self.lines
                    .as_ref()
                    .map(|lines| basic_flow::links(lines))
                    .unwrap_or_default(),
            );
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
    // the keys are the field's: typed elsewhere (another window's field), they are not read
    // (Enter takes the focus from the field: it had it)
    let focused = field.has_focus() || field.lost_focus();
    let (up, down, enter) = ui.input(|i| {
        (
            focused && i.key_pressed(egui::Key::ArrowUp),
            focused && i.key_pressed(egui::Key::ArrowDown),
            focused && i.key_pressed(egui::Key::Enter),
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
        let exact = bemu_base::numbers::parse(query).and_then(|n| u16::try_from(n).ok()).filter(|n| choices.iter().any(|(c, _)| c == n));
        taken = exact.or_else(|| choices.get(*selected).map(|(n, _)| *n));
    }
    taken
}

/// The BASIC run controls: Run, Pause, the steps (of BASIC statements), run to a line.
pub(super) fn basic_controls(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
    let run = |ui: &mut egui::Ui, bus: &mut CommandBus| {
        let enabled = |id: &str| commands::state(id, target).enabled;
        if icon_button(ui, Icon::Run, "Run", enabled(name!("debug-run")))
            .on_hover_text(with_chord(ui.ctx(), name!("debug-run"), "Resume the emulation"))
            .clicked()
        {
            bus.push_id(id!("debug-run"));
        }
        if icon_button(ui, Icon::Pause, "Pause", enabled(name!("basic-pause")))
            .on_hover_text(with_chord(ui.ctx(), name!("basic-pause"), "Stop the BASIC program at its next statement"))
            .clicked()
        {
            bus.push_id(id!("basic-pause"));
        }
        for (id, icon, label, help) in [
            (name!("basic-step"), Some(Icon::Step), "Statement", "Run to the next statement"),
            (name!("basic-step-line"), None, "Line", "Run to the next line"),
            (name!("basic-step-over"), Some(Icon::StepOver), "Over", "Run to the next statement, a GOSUB as a whole"),
            (name!("basic-step-out"), Some(Icon::StepOut), "Out", "Run until the GOSUB returns"),
        ] {
            let clicked = match icon {
                Some(icon) => icon_button(ui, icon, label, enabled(id)),
                None => ui.add_enabled(enabled(id), egui::Button::new(label)),
            }
            .on_hover_text(with_chord(ui.ctx(), id, help))
            .clicked();
            if clicked {
                bus.push_id(id);
            }
        }
        if ui
            .add_enabled(enabled(name!("basic-run-to")), egui::Button::new("Run to line…"))
            .on_hover_text(with_chord(ui.ctx(), name!("basic-run-to"), "Run to a line of the program, once"))
            .clicked()
        {
            bus.push_id(id!("basic-run-to"));
        }
    };
    // the past, as in the machine's windows, the steps back in the program's terms: beside the
    // run controls, or under them when the window is too narrow for both
    #[cfg(feature = "rewind")]
    super::views::two_groups(ui, bus, "basic-run-controls", run, |ui, bus| {
        super::views::past_controls(ui, target, bus, super::views::PastGrains::Basic)
    });
    #[cfg(not(feature = "rewind"))]
    ui.horizontal_wrapped(|ui| run(ui, bus));
    #[cfg(feature = "rewind")]
    if target.debugger().is_some_and(|d| d.rewind().is_some()) {
        super::views::past_bar(ui, target, bus);
    }
    super::widgets::rule(ui);
}

/// The BASIC debugger window.
#[derive(Default)]
pub(super) struct BasicWindow {
    program: Program,
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    pub(super) colours: super::listing::BasicColours,
    /// The statement shown as run, to scroll to it when it changes.
    shown: Option<u16>,
    /// The interpreter's areas and stack shown.
    details: bool,
    /// Go to a line.
    find: String,
    find_line: Option<u16>,
    /// The bytes of each line not shown.
    no_bytes: bool,
    /// The lines whose bytes are all shown (the others: their first row).
    bytes_open: std::collections::HashSet<u16>,
    /// The statement under the pointer (its address), its bytes lit.
    hovered: Option<u16>,
    /// The line to go to comes from a workspace: it is looked for in the program now in memory.
    find_restored: bool,
    /// No arrows for the jumps and loops.
    no_arrows: bool,
    /// The loops' returns, the current statement and the recent assignments not shown.
    no_returns: bool,
}

/// The bytes of a line shown on a row of the listing, and the width of their column.
const BYTES_PER_ROW: usize = 8;
const BYTES_WIDTH: f32 = 186.0;
/// The bytes of a line shown folded (with the count of the others, on one row).
const BYTES_FOLDED: usize = 6;
/// The bytes of a line shown at most (a length read from a damaged program can be anything).
const BYTES_SHOWN: u16 = 256;

impl ViewWindow for BasicWindow {
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    fn closed(&mut self, _input: &mut super::window::VirtualInput) {
        self.colours.closed();
    }

    fn save(&self) -> serde_json::Value {
        serde_json::json!({
            "details": self.details,
            "find": self.find,
            "no_bytes": self.no_bytes,
            "no_arrows": self.no_arrows,
            "no_returns": self.no_returns,
        })
    }
    fn load(&mut self, saved: &serde_json::Value) {
        let switch = |key: &str, now: bool| saved[key].as_bool().unwrap_or(now);
        self.details = switch("details", self.details);
        self.no_bytes = switch("no_bytes", self.no_bytes);
        self.no_arrows = switch("no_arrows", self.no_arrows);
        self.no_returns = switch("no_returns", self.no_returns);
        if let Some(find) = saved["find"].as_str() {
            self.find = find.to_owned();
            // (its line is found again in the program then in memory)
            self.find_line = None;
            self.find_restored = true;
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        if !self.no_returns {
            // the assignments followed while they are shown
            bus.follow_basic_assignments();
        }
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
                super::widgets::error(ui, format!("The program cannot be read: {error}"));
                return;
            }
        };
        let info = bemu_basic::basic_info::program_info(mb, &lines);
        if state.line.is_none() {
            // said plainly: the window is not broken, there is nothing to step through
            let what = if lines.is_empty() {
                "No BASIC program is running, and none is in memory: BASIC is in direct mode (its prompt)."
            } else {
                "No BASIC program is running: BASIC is in direct mode (its prompt). The program in memory is listed below; \
                 a breakpoint or a step set here takes effect once it runs."
            };
            super::widgets::warning(ui, what);
        }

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
                    ui.weak("direct mode");
                }
            }
            if let Some(data) = data_line(&lines, &info) {
                ui.separator();
                ui.label(format!("DATA line {data}"))
                    .on_hover_text("The line the next READ reads (where the READ pointer is)");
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
            let mut arrows = !self.no_arrows;
            if ui
                .toggle_value(&mut arrows, "Arrows")
                .on_hover_text(
                    "Arrows at the left of the lines: GOTO and GOSUB in full lines, NEXT back to its FOR \
                     and WEND back to its WHILE dashed (paired as written); those of the statement run \
                     and of the loops running thicker",
                )
                .changed()
            {
                self.no_arrows = !arrows;
            }
            let mut returns = !self.no_returns;
            if ui
                .toggle_value(&mut returns, "Returns")
                .on_hover_text(
                    "Below: where the running loops' NEXT and WEND and the GOSUBs' RETURN go back to, \
                     the variables of the statement run and the values assigned lately",
                )
                .changed()
            {
                self.no_returns = !returns;
            }
            ui.separator();
            ui.label("Go to line");
            // the line typed, or the next one of the program
            let found = |text: &str| {
                let number = u16::try_from(bemu_base::numbers::parse(text)?).ok()?;
                lines.iter().find(|l| l.number >= number).map(|l| l.number)
            };
            let valid = self.find.trim().is_empty() || found(&self.find).is_some();
            let field = super::widgets::checked_field(
                ui,
                &mut self.find,
                "",
                60.0,
                valid,
                "Not a line number, or no line of the program from it on",
            );
            if field.changed() || std::mem::take(&mut self.find_restored) {
                self.find_line = found(&self.find);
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

        // where the loops go back to, the statement run's variables
        let returns = basic_flow::returns(&lines, &info.stack);
        let current_at = info.line.and_then(|_| {
            lines.iter().enumerate().find_map(|(line, l)| {
                let statement = l.statements.iter().position(|s| s.addr == info.stmt_addr)?;
                Some(StatementRef { line, statement })
            })
        });
        if !self.no_returns {
            let assignments = debugger.basic_assignments();
            egui::Panel::bottom("basic-returns")
                .resizable(true)
                .default_size(140.0)
                .show(ui, |ui| {
                    ui.columns(3, |columns| {
                        egui::ScrollArea::vertical()
                            .id_salt("returns")
                            .auto_shrink([false, false])
                            .show(&mut columns[0], |ui| {
                                if let Some(line) = returns_ui(ui, mb, &lines, &returns) {
                                    self.find_line = Some(line);
                                }
                            });
                        egui::ScrollArea::vertical()
                            .id_salt("current-statement")
                            .auto_shrink([false, false])
                            .show(&mut columns[1], |ui| {
                                current_statement_ui(ui, mb, &lines, current_at);
                            });
                        egui::ScrollArea::vertical()
                            .id_salt("recent-assignments")
                            .auto_shrink([false, false])
                            .show(&mut columns[2], |ui| {
                                if let Some(line) = assignments_ui(ui, &lines, assignments) {
                                    self.find_line = Some(line);
                                }
                            });
                    });
                });
        }
        let arrows = (!self.no_arrows).then_some(&self.program.arrows);
        // thicker: the arrows of the statement run and of the loops and GOSUBs running
        let highlighted = |link: &FlowLink| {
            Some(link.from) == current_at
                || Some(link.to) == current_at
                || returns.iter().any(|r| {
                    r.opened_at.is_some()
                        && match (r.kind, link.kind) {
                            (BasicStackKind::For, FlowKind::ForNext)
                            | (BasicStackKind::While, FlowKind::WhileWend) => Some(link.to) == r.opened_at,
                            (BasicStackKind::Gosub, FlowKind::Gosub) => Some(link.from) == r.opened_at,
                            _ => false,
                        }
                })
        };

        // the listing
        let current = state.line.map(|_| state.stmt_addr);
        let scroll_to_current = paused && current.is_some() && current != self.shown;
        self.shown = if paused { current } else { None };
        let line_bps = debugger.basic_line_breakpoints().clone();
        let statement_bps = debugger.basic_statement_breakpoints().clone();
        let find_line = self.find_line.take();
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        self.colours.update(ui.ctx(), &self.program.texts.join("\n"));
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        let pieces = {
            let (colours, texts, visuals) = (&self.colours, &self.program.texts, ui.visuals().clone());
            move |number: usize, range| colours.pieces(&visuals, number, &texts[number], range)
        };
        #[cfg(not(all(feature = "assembler", not(target_arch = "wasm32"))))]
        let pieces = |_: usize, _: std::ops::Range<usize>| super::listing::Pieces::new();
        let bytes_open = &mut self.bytes_open;
        let hovered_before = self.hovered;
        let mut hovered_now = None;
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if lines.is_empty() {
                    ui.weak("No program in memory");
                }
                let show_bytes = !self.no_bytes;
                // each statement's place, for the arrows
                let mut statement_rects: Vec<Vec<egui::Rect>> = Vec::with_capacity(lines.len());
                let mut gutter_right = None;
                for (line_index, line) in lines.iter().enumerate() {
                    let row = ui.horizontal_top(|ui| {
                        if let Some(arrows) = arrows.filter(|a| a.width() > 0.0) {
                            let (gutter, response) = ui.allocate_exact_size(
                                egui::vec2(arrows.width(), 14.0),
                                egui::Sense::hover(),
                            );
                            gutter_right = Some(gutter.right());
                            let described = arrows.describe(line_index, &|i| lines[i].number);
                            if !described.is_empty() {
                                response.on_hover_text(described.join("\n"));
                            }
                        }
                        let marked = line_bps.contains(&line.number);
                        if super::views::breakpoint_dot(ui, marked)
                            .on_hover_text("Breakpoint on the line (its first statement)")
                            .clicked()
                        {
                            bus.push_with(id!("breakpoint-toggle-basic"), Some(Arg::Text(line.number.to_string())));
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
                        // its bytes, in a column of their own width: their first row, or all of
                        // them on as many rows as they need (a click unfolds or folds them)
                        if show_bytes {
                            let open = bytes_open.contains(&line.number);
                            let folds = line.length as usize > BYTES_PER_ROW;
                            let shown = if open || !folds {
                                line.length.min(BYTES_SHOWN) as usize
                            } else {
                                BYTES_FOLDED
                            };
                            // the bytes of the statements lit as their text: run, with a
                            // breakpoint, under the pointer
                            let lit: Vec<(std::ops::Range<usize>, StatementLight)> = line
                                .statements
                                .iter()
                                .filter_map(|statement| {
                                    let light = statement_light(
                                        current == Some(statement.addr),
                                        statement_bps.contains(&statement.addr),
                                        hovered_before == Some(statement.addr),
                                    )?;
                                    let start = statement.addr.wrapping_add(1).wrapping_sub(line.addr) as usize;
                                    let end = statement.end.wrapping_sub(line.addr) as usize;
                                    (start < end && end <= line.length as usize).then_some((start..end, light))
                                })
                                .collect();
                            let light_of = |i: usize| lit.iter().find(|(r, _)| r.contains(&i)).map(|(_, l)| *l);
                            ui.allocate_ui_with_layout(
                                egui::vec2(BYTES_WIDTH, 0.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(BYTES_WIDTH);
                                    let format = |light: Option<StatementLight>| {
                                        let mut format = egui::TextFormat {
                                            font_id: egui::TextStyle::Monospace.resolve(ui.style()),
                                            color: ui.visuals().weak_text_color(),
                                            italics: line.hidden.is_some(),
                                            ..Default::default()
                                        };
                                        if let Some(light) = light {
                                            let (background, color) = light.colors(ui.visuals());
                                            format.background = background;
                                            format.color = color;
                                        }
                                        format
                                    };
                                    let mut job = egui::text::LayoutJob::default();
                                    for i in 0..shown {
                                        if i > 0 {
                                            // a space lit between two bytes of a statement
                                            let (separator, light) = if i % BYTES_PER_ROW == 0 {
                                                ("\n", None)
                                            } else {
                                                (" ", light_of(i - 1).filter(|l| Some(*l) == light_of(i)))
                                            };
                                            job.append(separator, 0.0, format(light));
                                        }
                                        let byte = mb.read_video_ram_byte(line.addr.wrapping_add(i as u16));
                                        job.append(&format!("{byte:02X}"), 0.0, format(light_of(i)));
                                    }
                                    let hidden = line.length as usize;
                                    if folds && !open {
                                        // lit when a statement lit has bytes folded away
                                        job.append(" ", 0.0, format(None));
                                        job.append(
                                            &format!("…+{}", hidden - BYTES_FOLDED),
                                            0.0,
                                            format((BYTES_FOLDED..hidden).find_map(light_of)),
                                        );
                                    } else if line.length > BYTES_SHOWN {
                                        job.append(
                                            &format!("\n… {} more", line.length - BYTES_SHOWN),
                                            0.0,
                                            format(None),
                                        );
                                    }
                                    let mut label = egui::Label::new(job).wrap_mode(egui::TextWrapMode::Extend);
                                    if folds {
                                        label = label.sense(egui::Sense::click());
                                    }
                                    let response = ui.add(label).on_hover_text(format!(
                                        "0x{:04X}: {} bytes (length field {}){}",
                                        line.addr,
                                        line.length,
                                        u16::from_le_bytes([
                                            mb.read_video_ram_byte(line.addr),
                                            mb.read_video_ram_byte(line.addr.wrapping_add(1)),
                                        ]),
                                        match (folds, open) {
                                            (false, _) => "",
                                            (true, false) => "; click to show them all",
                                            (true, true) => "; click to fold them",
                                        }
                                    ));
                                    if response.clicked() && !bytes_open.remove(&line.number) {
                                        bytes_open.insert(line.number);
                                    }
                                },
                            );
                        }
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let mut current_rect = None;
                        let mut rects = Vec::with_capacity(line.statements.len());
                        // where the statement starts in the line's text
                        let mut column = line.number.to_string().len() + 1;
                        for (index, statement) in line.statements.iter().enumerate() {
                            if index > 0 {
                                ui.label(egui::RichText::new(":").monospace().weak());
                            }
                            let is_current = current == Some(statement.addr);
                            let has_bp = statement_bps.contains(&statement.addr);
                            let mut text = egui::RichText::new(&statement.text).monospace();
                            let place = column..column + statement.text.len();
                            column = place.end + 1;
                            let pieces = pieces(line_index, place);
                            if line.hidden.is_some() {
                                text = text.italics();
                            }
                            // run or with a breakpoint (the pointer lights the bytes only)
                            let light = statement_light(is_current, has_bp, false);
                            if let Some(light) = light {
                                let (background, color) = light.colors(ui.visuals());
                                text = text.background_color(background).color(color);
                            }
                            let shown: egui::WidgetText = if light.is_none() && line.hidden.is_none() && !pieces.is_empty() {
                                let font = egui::TextStyle::Monospace.resolve(ui.style());
                                super::listing::job(&statement.text, font, ui.visuals().text_color(), &pieces).into()
                            } else {
                                text.into()
                            };
                            let response = ui
                                .add(egui::Label::new(shown).sense(egui::Sense::click()))
                                .on_hover_text(format!(
                                    "Statement {} at 0x{:04X}{}. Double-click: a breakpoint on it; right click: more",
                                    index + 1,
                                    statement.addr,
                                    if statement.vars.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" ({})", statement.vars.join(", "))
                                    }
                                ));
                            let toggle = |bus: &mut CommandBus| {
                                bus.push_with(id!("breakpoint-toggle-basic"), Some(Arg::Text(super::widgets::fmt::address(statement.addr))))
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
                                    bus.push_with(id!("breakpoint-toggle-basic"), Some(Arg::Text(line.number.to_string())));
                                    ui.close();
                                }
                                if ui.button("Run to this line").clicked() {
                                    bus.push_with(id!("basic-run-to"), Some(Arg::Number(i64::from(line.number))));
                                    ui.close();
                                }
                            });
                            if response.hovered() {
                                hovered_now = Some(statement.addr);
                            }
                            rects.push(response.rect);
                            if is_current {
                                current_rect = Some(response.rect);
                            }
                        }
                        if line.hidden.is_some() {
                            ui.add_space(8.0);
                            ui.weak("hidden");
                        }
                        (current_rect, rects)
                    });
                    let (current_rect, rects) = row.inner;
                    statement_rects.push(rects);
                    if scroll_to_current {
                        if let Some(rect) = current_rect {
                            ui.scroll_to_rect(rect, Some(egui::Align::Center));
                        }
                    }
                    if find_line == Some(line.number) {
                        ui.scroll_to_rect(row.response.rect, Some(egui::Align::TOP));
                    }
                }
                if let (Some(arrows), Some(right)) = (arrows, gutter_right) {
                    let half_row = ui.text_style_height(&egui::TextStyle::Monospace) / 2.0;
                    let anchor = |line: usize, statement: usize| {
                        statement_rects
                            .get(line)
                            .and_then(|rects| rects.get(statement).or(rects.first()))
                            .map(|rect| rect.top() + half_row)
                    };
                    arrows.paint(ui.painter(), right, &anchor, &highlighted, ui.visuals().dark_mode);
                }
            });
        if hovered_now != self.hovered {
            // the bytes lit follow the pointer at once
            self.hovered = hovered_now;
            ui.ctx().request_repaint();
        }
    }
}

/// How a statement is lit, in the listing and in its bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StatementLight {
    Current,
    Breakpoint,
    Hovered,
}

/// The light of a statement run, with a breakpoint, under the pointer (in that order).
fn statement_light(current: bool, breakpoint: bool, hovered: bool) -> Option<StatementLight> {
    if current {
        Some(StatementLight::Current)
    } else if breakpoint {
        Some(StatementLight::Breakpoint)
    } else if hovered {
        Some(StatementLight::Hovered)
    } else {
        None
    }
}

impl StatementLight {
    /// Its background and text colours.
    fn colors(self, visuals: &egui::Visuals) -> (egui::Color32, egui::Color32) {
        use super::theme;
        match self {
            Self::Current => (theme::current_line(visuals), visuals.strong_text_color()),
            Self::Breakpoint => (theme::breakpoint(visuals), theme::on_fill()),
            Self::Hovered => (visuals.widgets.hovered.weak_bg_fill, visuals.strong_text_color()),
        }
    }
}

/// The line the next `READ` reads: where the READ pointer is, if in the program.
fn data_line(lines: &[ListedLine], info: &bemu_api::BasicProgramInfo) -> Option<u16> {
    let pointer = info.areas.iter().find(|a| a.name == "READ pointer")?.addr;
    let at = basic_flow::locate(lines, pointer)?;
    Some(lines[at.line].number)
}

/// `line 10:5` (its statement counted from 1).
fn place(lines: &[ListedLine], at: StatementRef) -> String {
    format!("{}:{}", lines[at.line].number, at.statement + 1)
}

/// A statement's text, cut to `max` characters.
fn statement_text(lines: &[ListedLine], at: StatementRef, max: usize) -> String {
    let text = &lines[at.line].statements[at.statement].text;
    if text.chars().count() > max {
        text.chars().take(max - 1).collect::<String>() + "…"
    } else {
        text.clone()
    }
}

/// Where the running loops' `NEXT` and `WEND` and the `GOSUB`s' `RETURN` go back to, innermost
/// first, as ACE's BASIC debugger shows them: the line clicked, if one is.
fn returns_ui(ui: &mut egui::Ui, mb: &Motherboard, lines: &[ListedLine], returns: &[Return]) -> Option<u16> {
    ui.strong("Returns (innermost first)");
    if returns.is_empty() {
        ui.weak("no FOR, WHILE nor GOSUB running");
        return None;
    }
    let variables = bemu_basic::basic_vars::variables(mb);
    let dark = ui.visuals().dark_mode;
    let mut clicked = None;
    for r in returns {
        let (word, kind) = match r.kind {
            BasicStackKind::For => ("NEXT", FlowKind::ForNext),
            BasicStackKind::While => ("WEND", FlowKind::WhileWend),
            BasicStackKind::Gosub => ("RETURN", FlowKind::Gosub),
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(egui::RichText::new(word).monospace().strong().color(super::basic_arrows::color(kind, dark)));
            let target = match r.kind {
                // a WEND goes back to its WHILE (the stack keeps where the loop ends)
                BasicStackKind::While => r.opened_at,
                _ => r.resumes_at,
            };
            match target {
                Some(at) => {
                    let link = ui.link(egui::RichText::new(format!("→ {}", place(lines, at))).monospace());
                    if link.clicked() {
                        clicked = Some(lines[at.line].number);
                    }
                    ui.monospace(statement_text(lines, at, 28));
                }
                None => {
                    ui.weak(format!("→ 0x{:04X}", r.entry.resume));
                }
            }
        });
        // what opened it
        let opened = r.opened_at.map(|at| statement_text(lines, at, 40)).unwrap_or_else(|| match r.entry.line {
            Some(line) => format!("line {line}"),
            None => "direct mode".to_owned(),
        });
        let detail = match r.kind {
            // as ACE shows it: FOR n=55 TO 63 STEP 1, the variable's value now
            BasicStackKind::For => {
                let variable = r
                    .entry
                    .detail
                    .and_then(|addr| variables.iter().find(|v| v.addr == addr))
                    .and_then(|v| Some(format!("{}={}", v.name, value_text(v.value.as_ref()?))));
                let bounds = bemu_basic::basic_info::for_bounds(mb, &r.entry)
                    .map(|(limit, step)| format!(" TO {} STEP {}", value_text(&limit), value_text(&step)));
                match (variable, bounds) {
                    (Some(variable), Some(bounds)) => format!("  (FOR {variable}{bounds})"),
                    (Some(variable), None) => format!("  ({variable})"),
                    _ => String::new(),
                }
            }
            BasicStackKind::Gosub => match r.entry.detail {
                Some(1) => "  (an event: EVERY / AFTER)".to_owned(),
                Some(2) => "  (ON BREAK)".to_owned(),
                _ => String::new(),
            },
            BasicStackKind::While => r
                .resumes_at
                .map(|at| format!("  (ends at {})", place(lines, at)))
                .unwrap_or_default(),
        };
        ui.weak(format!("    {opened}{detail}"));
    }
    clicked
}

/// The statement run and the values of the variables it names.
fn current_statement_ui(ui: &mut egui::Ui, mb: &Motherboard, lines: &[ListedLine], current: Option<StatementRef>) {
    ui.strong("Current statement");
    let Some(at) = current else {
        ui.weak("none (direct mode)");
        return;
    };
    let statement = &lines[at.line].statements[at.statement];
    ui.monospace(format!("{} {}", place(lines, at), statement_text(lines, at, 48)));
    if statement.vars.is_empty() {
        return;
    }
    let variables = bemu_basic::basic_vars::variables(mb);
    let arrays = bemu_basic::basic_vars::arrays(mb, 0);
    let defaults: Vec<char> = bemu_basic::basic_vars::defaults(mb).chars().collect();
    super::widgets::table("statement-vars").show(ui, |ui| {
        let mut seen = std::collections::HashSet::new();
        for name in &statement.vars {
            if !seen.insert(name.to_lowercase()) {
                continue;
            }
            match find_variable(name, &variables, &defaults) {
                Some(variable) => {
                    ui.monospace(&variable.name);
                    ui.monospace(variable.value.as_ref().map(value_text).unwrap_or_default());
                }
                None => match arrays.iter().find(|a| same_name(&a.name, name, &defaults)) {
                    Some(array) => {
                        let dims: Vec<String> = array.dims.iter().map(|d| d.to_string()).collect();
                        ui.monospace(format!("{}()", array.name));
                        ui.weak(format!("DIM ({}), see BASIC variables", dims.join(",")));
                    }
                    None => {
                        ui.monospace(name);
                        ui.weak("not yet set");
                    }
                },
            }
            ui.end_row();
        }
    });
}

/// The values assigned lately, the latest first, those of the last statement that assigned
/// in bold, each after its statement (a link to it); the line clicked.
fn assignments_ui(ui: &mut egui::Ui, lines: &[ListedLine], assignments: &VecDeque<Assignment>) -> Option<u16> {
    ui.strong("Recent assignments").on_hover_text(
        "Every value the program assigned (LET, FOR and NEXT, READ, INPUT…), the latest first, \
         after the statement that assigned it; those of the last one in bold. Followed while \
         shown: the CPU's writes to the variables are watched, which slows the emulation a little",
    );
    let Some(latest) = assignments.front().map(|a| a.statement) else {
        ui.weak("none yet");
        return None;
    };
    let mut clicked = None;
    egui::Grid::new("recent-assignments").show(ui, |ui| {
        for assignment in assignments {
            match assignment.line {
                Some(number) => {
                    let statement = lines
                        .iter()
                        .find(|l| l.number == number)
                        .and_then(|l| l.statements.iter().position(|s| s.addr == assignment.stmt_addr))
                        .map(|i| format!(":{}", i + 1))
                        .unwrap_or_default();
                    if ui.link(egui::RichText::new(format!("{number}{statement}")).monospace()).clicked() {
                        clicked = Some(number);
                    }
                }
                None => {
                    ui.weak("direct");
                }
            }
            let text =
                egui::RichText::new(format!("{}={}", assignment.name, value_text(&assignment.value))).monospace();
            ui.label(if assignment.statement == latest { text.strong() } else { text });
            ui.end_row();
        }
    });
    clicked
}

/// The variable named `name` as written (`n`, `A%`), its type mark from the `DEF`s when it has none.
fn find_variable<'a>(name: &str, variables: &'a [BasicVariable], defaults: &[char]) -> Option<&'a BasicVariable> {
    variables.iter().find(|v| same_name(&v.name, name, defaults))
}

/// Whether `stored` (`n!`, as the interpreter keeps names) is `written` (`N`, `n!`).
fn same_name(stored: &str, written: &str, defaults: &[char]) -> bool {
    let written = written.trim_end_matches(['(', '[']).to_lowercase();
    let with_mark = if written.ends_with(['$', '%', '!']) {
        written
    } else {
        let first = written.bytes().next().unwrap_or(b'a');
        let mark = defaults.get(first.wrapping_sub(b'a') as usize).copied().unwrap_or('!');
        format!("{written}{mark}")
    };
    stored.to_lowercase() == with_mark
}

/// The interpreter's areas and pointers, and its stack.
fn interpreter(ui: &mut egui::Ui, info: &bemu_api::BasicProgramInfo) {
    super::widgets::table("basic-areas").show(ui, |ui| {
        ui.strong("Area / pointer");
        ui.strong("Address");
        ui.strong("Size");
        ui.strong("Kept at");
        ui.end_row();
        for area in &info.areas {
            ui.label(&area.name);
            ui.monospace(super::widgets::fmt::address(area.addr));
            ui.monospace(area.size.map(|s| s.to_string()).unwrap_or_default());
            ui.monospace(area.pointer.map(super::widgets::fmt::address).unwrap_or_default());
            ui.end_row();
        }
    });
    ui.add_space(4.0);
    if info.stack.is_empty() {
        ui.weak("GOSUB / FOR / WHILE stack: empty");
        return;
    }
    ui.strong("GOSUB / FOR / WHILE stack (innermost first)");
    super::widgets::table("basic-stack").show(ui, |ui| {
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
                BasicStackKind::Gosub => format!("returns to 0x{:04X}", entry.resume),
                BasicStackKind::For => format!(
                    "loops at 0x{:04X}, variable at 0x{:04X}",
                    entry.resume,
                    entry.detail.unwrap_or_default()
                ),
                BasicStackKind::While => format!("leaves to 0x{:04X}", entry.resume),
            });
            ui.end_row();
        }
    });
}

/// The BASIC variables window.
#[derive(Default)]
pub(super) struct BasicVariablesWindow {
    filter: String,
    /// The changes not lit.
    no_heat: bool,
    changes: Changes,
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
    fn save(&self) -> serde_json::Value {
        serde_json::json!({ "filter": self.filter, "no_heat": self.no_heat })
    }
    fn load(&mut self, saved: &serde_json::Value) {
        if let Some(filter) = saved["filter"].as_str() {
            self.filter = filter.to_owned();
        }
        self.no_heat = saved["no_heat"].as_bool().unwrap_or(self.no_heat);
    }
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
        let mut filter = String::new();
        ui.horizontal(|ui| {
            ui.label("Filter");
            filter = super::widgets::filter_field(ui, &mut self.filter, "a part of a name");
            ui.separator();
            let mut heat = !self.no_heat;
            if ui
                .toggle_value(&mut heat, "Heat")
                .on_hover_text(
                    "Light the values that changed lately, fading over the next steps or a second; \
                     an array by its element changed last",
                )
                .changed()
            {
                self.no_heat = !heat;
            }
        });
        self.changes.watch(ui, mb, &vars);
        let changes = &self.changes;
        let no_heat = self.no_heat;
        let heat = |name: &str| if no_heat { 0.0 } else { changes.heat(name) };
        // lit: in the strong colour, to be read on the fill
        let visuals = ui.visuals().clone();
        let lit = |text: String, heat: f32| {
            let text = egui::RichText::new(text).monospace();
            super::heat::text(&visuals, if heat > 0.0 { text.strong() } else { text }, heat)
        };
        super::widgets::rule(ui);
        let shown = |name: &str| super::widgets::matches(&filter, name);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if vars.variables.is_empty() && vars.arrays.is_empty() {
                    ui.weak("No variable (they appear as the program runs)");
                } else if !vars.variables.iter().any(|v| shown(&v.name)) && !vars.arrays.iter().any(|a| shown(&a.name)) {
                    super::widgets::nothing_matches(ui);
                }
                super::widgets::table("basic-vars").show(ui, |ui| {
                    for variable in vars.variables.iter().filter(|v| shown(&v.name)) {
                        let heat = heat(&variable.name);
                        ui.label(lit(variable.name.clone(), heat));
                        ui.weak(kind_text(variable.kind));
                        match &variable.value {
                            Some(value) => ui.label(lit(value_text(value), heat)),
                            None => ui.weak(format!("defined at 0x{:04X}", variable.addr)),
                        };
                        ui.weak(super::widgets::fmt::address(variable.addr));
                        ui.end_row();
                    }
                });
                for array in vars.arrays.iter().filter(|a| shown(&a.name)) {
                    let dims: Vec<String> = array.dims.iter().map(|d| d.to_string()).collect();
                    // on garbage (no program, a machine not yet booted) the sizes can be anything
                    let count = array.dims.iter().fold(1usize, |n, &d| n.saturating_mul(d as usize + 1));
                    let array_heat = if no_heat { 0.0 } else { changes.array_heat(&array.name) };
                    egui::CollapsingHeader::new(lit(format!(
                            "{}({})  {} · {} elements · 0x{:04X}",
                            array.name,
                            dims.join(","),
                            kind_text(array.kind),
                            count,
                            array.addr
                        ),
                        array_heat,
                    ))
                    .id_salt(("basic-array", &array.name))
                    .show(ui, |ui| {
                        super::widgets::table(("basic-array-grid", &array.name))
                            .show(ui, |ui| {
                                for (n, value) in array.values.iter().enumerate() {
                                    let name = element_name(&array.name, &array.dims, n);
                                    let heat = heat(&name);
                                    ui.label(lit(name, heat));
                                    ui.label(lit(value_text(value), heat));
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

    /// The options of the BASIC windows come back from a workspace; what it does not hold
    /// stays as it is.
    #[test]
    fn the_options_come_back_from_a_workspace() {
        let window = BasicWindow {
            details: true,
            find: "100".to_owned(),
            no_bytes: true,
            no_returns: true,
            ..Default::default()
        };
        let mut restored = BasicWindow::default();
        restored.load(&window.save());
        assert!(restored.details && restored.no_bytes && restored.no_returns && !restored.no_arrows);
        assert_eq!(restored.find, "100");
        restored.load(&serde_json::Value::Null);
        assert!(restored.details && restored.no_bytes);

        let variables = BasicVariablesWindow { filter: "a$".to_owned(), no_heat: true, ..Default::default() };
        let mut restored = BasicVariablesWindow::default();
        restored.load(&variables.save());
        assert_eq!((restored.filter.as_str(), restored.no_heat), ("a$", true));
    }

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
