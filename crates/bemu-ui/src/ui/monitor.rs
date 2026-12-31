//! The Monitor window: the commands of VICE's monitor typed at a prompt, as `bemu --console`
//! and `POST /api/monitor` take them (see `bemu_debug_server::debug_server`'s `monitor`), with
//! what they answered above. The debugger keeps the console; the window types into it through
//! the command `monitor-run`, so a line run from the palette or a script is told here too.
//!
//! At the prompt: Enter runs the line (an empty one, the line before again), Tab completes the
//! word at the cursor, the arrows bring back the lines typed.

use std::collections::HashMap;

use bemu_commands::commands::{Arg, CommandBus, CommandTarget};
use bemu_core::motherboard::{Motherboard, MotherboardBuilder};
use bemu_debug_server::debug_server::{
    expression_in, DebugServer, MonitorLine, MonitorLineKind, MonitorShown,
};

use super::code_views::Link;
use super::expressions;
use super::widgets;
use super::window::{Cx, ViewWindow};

/// The most candidates listed under the prompt.
const CHOICES: usize = 60;

#[derive(Default)]
pub(super) struct MonitorWindow {
    line: String,
    /// The lines run, the last one last, and the one the Up and Down keys brought back.
    past: Vec<String>,
    /// The lines of `past` that are an earlier session's: the arrows bring them back, an empty
    /// Enter does not run one again.
    before: usize,
    at: Option<usize>,
    /// The console's lines before this one are not shown (Clear).
    cleared: u64,
    /// The number of the last command shown: a later one brings the console to its end.
    ran: Option<u64>,
    /// What Tab found when the word could be several things.
    choices: Vec<String>,
    /// Where the cursor goes, in characters: the line was changed by a key that is not typing.
    cursor: Option<usize>,
    /// The machines the chips of `io` are drawn from, by line of the console, as they were
    /// then; `None` for a state that could not be taken.
    machines: HashMap<u64, Option<Box<Motherboard>>>,
    /// The height each line was last drawn at: those out of sight keep their room.
    heights: HashMap<u64, f32>,
}

/// A machine of `model` as `state` has it, to draw its chips from.
fn frozen(model: bemu_core::motherboard::CpcModel, ram_banks: Option<usize>, state: &[u8]) -> Option<Box<Motherboard>> {
    let mut builder = MotherboardBuilder::default();
    builder.set_model(model);
    let mut machine = Box::new(builder.build());
    if let Some(banks) = ram_banks {
        machine.plug_large_ram_expansion(banks);
    }
    machine.restore_state(state).ok()?;
    Some(machine)
}

/// As far as all of `candidates` agree, from their start.
fn shared(candidates: &[String]) -> &str {
    let Some(first) = candidates.first() else {
        return "";
    };
    let mut end = first.len();
    for candidate in &candidates[1..] {
        let same = first.char_indices().zip(candidate.chars()).find(|((_, a), b)| a != b);
        end = end.min(same.map_or(first.len().min(candidate.len()), |((at, _), _)| at));
    }
    &first[..end]
}

impl MonitorWindow {
    /// Tab at `cursor` (a place of the line, in characters): the word there becomes what it can
    /// only be, or goes as far as its candidates agree, which are then listed.
    fn complete(&mut self, debugger: &DebugServer, cursor: usize) {
        let at = self.line.char_indices().nth(cursor).map_or(self.line.len(), |(at, _)| at);
        let completion = debugger.monitor_completer().complete(&self.line[..at]);
        let agreed = shared(&completion.candidates).to_owned();
        // (a word already as long as what they share is left as typed: its case too)
        if agreed.len() > at - completion.start {
            self.line.replace_range(completion.start..at, &agreed);
            self.cursor = Some(self.line[..completion.start + agreed.len()].chars().count());
        }
        self.choices = match completion.candidates.len() {
            0 | 1 => Vec::new(),
            _ => completion.candidates,
        };
    }

    /// Enter: the line is run (an empty one: the line before again, `help` at first).
    fn run(&mut self, cx: &mut Cx) {
        let typed = std::mem::take(&mut self.line);
        let typed = typed.trim();
        // (after `a` the lines are instructions, and an empty one ends them)
        let assembling = cx.target.debugger().is_some_and(|debugger| debugger.monitor_assembling().is_some());
        let line = match typed {
            "" if !assembling => self.past[self.before.min(self.past.len())..].last().cloned().unwrap_or_else(|| "help".to_owned()),
            typed => typed.to_owned(),
        };
        if !typed.is_empty() && (self.past.len() <= self.before || self.past.last() != Some(&line)) {
            self.past.push(line.clone());
        }
        (self.at, self.cursor) = (None, None);
        self.choices.clear();
        cx.bus.push_with("monitor-run", Some(Arg::Text(line)));
    }

    /// The Up and Down keys: the lines run, one at a time, then the empty line again.
    fn recall(&mut self, step: isize) {
        let last = self.past.len();
        if step == 0 || last == 0 {
            return;
        }
        let at = self.at.unwrap_or(last).saturating_add_signed(step).min(last);
        self.line = self.past.get(at).cloned().unwrap_or_default();
        self.at = Some(at);
        self.cursor = Some(self.line.chars().count());
        self.choices.clear();
    }

    /// The console. The numbers of the lines in sight are returned.
    fn console(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus, debugger: &DebugServer, links: &mut Vec<Link>) -> Vec<u64> {
        let lines: Vec<&MonitorLine> = debugger
            .monitor_console()
            .filter(|line| line.number >= self.cleared)
            .collect();
        // (the lines the console has forgotten)
        let first = lines.first().map_or(u64::MAX, |line| line.number);
        self.machines.retain(|number, _| *number >= first);
        self.heights.retain(|number, _| *number >= first);
        let space = (ui.available_height() - 70.0).max(80.0);
        // a command just run is seen with what it answered, wherever the console was scrolled
        // to (which `stick_to_bottom` alone would leave there)
        let ran = lines.iter().rev().find(|line| line.kind == MonitorLineKind::Typed).map(|line| line.number);
        let to_end = ran > self.ran;
        self.ran = ran;
        let mut area = egui::ScrollArea::both()
            .id_salt("monitor-console")
            .max_height(space)
            .min_scrolled_height(space)
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        if to_end {
            // (past any content: brought back to its end once the lines are laid out, which
            // the next frame shows)
            area = area.vertical_scroll_offset(1.0e7);
            ui.ctx().request_repaint();
        }
        area.show(ui, |ui| {
                let mut seen = Vec::new();
                if lines.is_empty() {
                    ui.weak("The monitor: VICE's commands, typed below. help lists them, Tab completes them.");
                    return seen;
                }
                for line in &lines {
                    let top = ui.cursor().min;
                    // out of sight (and not to be brought in sight now): only its room
                    if let Some(&height) = self.heights.get(&line.number).filter(|_| !to_end) {
                        if !ui.is_rect_visible(egui::Rect::from_min_size(top, egui::vec2(ui.available_width().max(1.0), height))) {
                            ui.add_space(height + ui.spacing().item_spacing.y);
                            continue;
                        }
                    }
                    seen.push(line.number);
                    let drawn = ui.push_id(line.number, |ui| self.line(ui, target, bus, debugger, line, links)).response;
                    self.heights.insert(line.number, drawn.rect.height());
                }
                seen
            })
            .inner
    }

    /// One line of the console: its text, or what is drawn in its place.
    fn line(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus, debugger: &DebugServer, line: &MonitorLine, links: &mut Vec<Link>) {
        match line.shown.as_deref() {
            Some(MonitorShown::Listing { rows, pc, f }) => {
                super::code_views::frozen_listing(ui, target, bus, debugger, rows, *pc, *f);
            }
            Some(MonitorShown::Chip { chip, model, ram_banks, state, beam }) => {
                let machine = self.machines.entry(line.number).or_insert_with(|| frozen(*model, *ram_banks, state));
                let Some(mb) = machine else {
                    ui.add(egui::Label::new(egui::RichText::new(&line.text).monospace()).extend());
                    return;
                };
                let tagged = egui::UiBuilder::new().ui_stack_info(egui::UiStackInfo::default().with_tag(widgets::FROZEN));
                ui.scope_builder(tagged, |ui| {
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        // (what its buttons ask goes nowhere: that machine is past)
                        let mut nowhere = CommandBus::default();
                        match *chip {
"crtc" => super::views::crtc_body(ui, mb, *beam, links),
                            "ga" if !mb.model().is_plus() => super::chips::gate_array(ui, mb, &mut nowhere),
                            "ga" | "asic" => super::chips::asic(ui, mb, &mut nowhere),
                            "psg" => super::psg::show_chip(
                                ui,
                                mb,
                                mb.psg(),
                                bemu_core::state::PSG_HZ,
                                &format!("monitor-psg-{}", line.number),
                                Some("the keyboard"),
                            ),
                            // (the discs are not part of a state: what the chip itself holds)
                            _ => {
                                super::chips::fdc_status(ui, mb);
                                widgets::rule(ui);
                                super::chips::fdc_commands(ui, mb);
                            }
                        }
                    });
                });
            }
            None => {
                let text = egui::RichText::new(&line.text).monospace();
                let text = match line.kind {
                    MonitorLineKind::Typed => text.strong(),
                    MonitorLineKind::Said => text,
                    MonitorLineKind::Wrong => text.color(ui.visuals().error_fg_color),
                };
                let shown = ui.add(egui::Label::new(text).extend());
                super::counters::countable(shown, target, bus, || super::counters::labels_in(target, &line.text));
            }
        }
    }

    fn prompt(&mut self, ui: &mut egui::Ui, cx: &mut Cx, debugger: &DebugServer) {
        let id = ui.make_persistent_id("monitor-line");
        let field = ui
            .horizontal(|ui| {
                let prompt = debugger.monitor_prompt(cx.target.motherboard());
                ui.label(egui::RichText::new(prompt.trim_end()).monospace());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Clear").on_hover_text("Empty the console").clicked() {
                        self.cleared = debugger.monitor_console().last().map_or(self.cleared, |line| line.number + 1);
                    }
                    // (the focus is kept when Tab is pressed: it completes)
                    let output = egui::TextEdit::singleline(&mut self.line)
                        .id(id)
                        .lock_focus(true)
                        .hint_text("step 3, mem c000, break bb5a if A = 0…")
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .show(ui);
                    let field = output.response.response;
                    let at = expressions::byte_under_pointer(
                        &field,
                        &output.galley,
                        output.galley_pos,
                        &self.line,
                    );
                    let name = at.and_then(|at| name_at(&self.line, at));
                    match name.and_then(|name| expressions::told(cx.target, name)) {
                        Some(told) => field.on_hover_text_at_pointer(told),
                        None => field,
                    }
                })
                .inner
            })
            .inner;
        if field.changed() {
            self.choices.clear();
            self.at = None;
        }
        if field.has_focus() {
            let (step, tab) = ui.input(|i| {
                let step = isize::from(i.key_pressed(egui::Key::ArrowDown)) - isize::from(i.key_pressed(egui::Key::ArrowUp));
                (step, i.key_pressed(egui::Key::Tab))
            });
            self.recall(step);
            if tab {
                let typed = self.line.chars().count();
                let cursor = egui::TextEdit::load_state(ui.ctx(), id)
                    .and_then(|state| state.cursor.char_range())
                    .map_or(typed, |range| range.primary.index.0.min(typed));
                self.complete(debugger, cursor);
            }
        }
        if widgets::submitted(&field) {
            self.run(cx);
            field.request_focus();
        }
        if let Some(cursor) = self.cursor.take() {
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                let cursor = egui::text::CCursor::new(cursor);
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                state.store(ui.ctx(), id);
            }
        }
        if !self.choices.is_empty() {
            let more = self.choices.len().saturating_sub(CHOICES);
            let mut listed = self.choices.iter().take(CHOICES).map(|choice| choice.trim_end()).collect::<Vec<_>>().join("   ");
            if more > 0 {
                listed.push_str(&format!("   … {more} more"));
            }
            ui.add(egui::Label::new(egui::RichText::new(listed).monospace().weak()).wrap());
        }
    }
}

/// The name at the byte `at` of `line`, if it is in an expression.
fn name_at(line: &str, at: usize) -> Option<&str> {
    // (the line up to there: what follows a counter's trigger is not of it)
    let start = expression_in(&line[..at])?.at;
    bemu_debug::vocabulary::name_at(&line[start..], at - start)
}

impl ViewWindow for MonitorWindow {
    fn save(&self) -> serde_json::Value {
        // the last lines typed, for the arrows of the next session
        let from = self.past.len().saturating_sub(100);
        serde_json::json!({ "past": self.past[from..] })
    }

    fn load(&mut self, saved: &serde_json::Value) {
        let past = saved["past"].as_array().into_iter().flatten();
        self.past = past.filter_map(|line| line.as_str().map(str::to_owned)).collect();
        self.before = self.past.len();
    }

    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, links) = cx.parts();
        let Some(debugger) = target.debugger() else {
            ui.label("No debugger");
            return;
        };
        self.console(ui, target, bus, debugger, links);
        widgets::rule(ui);
        self.prompt(ui, cx, debugger);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn candidates_agree_as_far_as_their_common_start() {
        let texts = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
        assert_eq!(shared(&texts(&["registers ", "reset ", "return "])), "re");
        assert_eq!(shared(&texts(&["start", "stop"])), "st");
        assert_eq!(shared(&texts(&["disass "])), "disass ");
        assert_eq!(shared(&texts(&["hl = ", "hl' = "])), "hl");
        assert_eq!(shared(&texts(&["a", "b"])), "");
        assert_eq!(shared(&[]), "");
    }

    #[test]
    fn a_name_is_one_in_an_expression() {
        assert_eq!(name_at("break 4000 if HL = &C0", 15), Some("HL"));
        assert_eq!(name_at("break vsync if &C0 = C0", 17), None);
        assert_eq!(name_at("break vsync if &C0 = C0", 22), Some("C0"));
        assert_eq!(name_at("mem c000", 5), None);
        let counter = "counter new x on if PC = 1 reset line";
        assert_eq!(
            (name_at(counter, 21), name_at(counter, 35)),
            (Some("PC"), None)
        );
    }

    #[test]
    fn tab_completes_the_word_at_the_cursor() {
        let mut debugger = bemu_commands::commands::debugger();
        let mut symbols = bemu_base::symbols::SymbolTable::default();
        symbols.insert("start", 0x4000);
        symbols.insert("stop", 0x4010);
        debugger.add_symbols(&symbols);
        let mut window = MonitorWindow::default();
        let tab = |window: &mut MonitorWindow, line: &str, cursor: usize| {
            window.line = line.to_owned();
            window.cursor = None;
            window.complete(&debugger, cursor);
            (window.line.clone(), window.cursor, window.choices.clone())
        };
        // the only thing it can be: typed whole, the cursor after it
        assert_eq!(tab(&mut window, "mov", 3), ("move ".to_owned(), Some(5), Vec::new()));
        assert_eq!(tab(&mut window, "z", 1), ("step ".to_owned(), Some(5), Vec::new()));
        // several: as far as they agree, and their list
        let (line, cursor, choices) = tab(&mut window, "goto s", 6);
        assert_eq!((line.as_str(), cursor, choices.len()), ("goto st", Some(7), 2));
        let (line, cursor, choices) = tab(&mut window, "re", 2);
        assert_eq!((line.as_str(), cursor, choices.len()), ("re", None, 4));
        // in the middle of a line: what follows the cursor stays
        assert_eq!(tab(&mut window, "mem .p 4010", 6), ("mem .pc 4010".to_owned(), Some(7), Vec::new()));
        // nothing it can be: left as it is
        assert_eq!(tab(&mut window, "nosuch", 6), ("nosuch".to_owned(), None, Vec::new()));
    }

    #[test]
    fn a_command_brings_the_console_to_its_end() {
        let mut target = super::super::tests::Target(Default::default(), bemu_commands::commands::debugger(), Default::default());
        let mut window = MonitorWindow::default();
        let ctx = egui::Context::default();
        let show = |window: &mut MonitorWindow, target: &super::super::tests::Target, events| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 300.0))),
                events,
                ..Default::default()
            };
            let mut seen = 0;
            let mut output = ctx.run_ui(input, |ui| seen = window.console(ui, target, &mut CommandBus::default(), &target.1, &mut Vec::new()).last().map_or(0, |number| *number as usize + 1));
            output.textures_delta.clear();
            seen
        };
        for _ in 0..3 {
            target.1.monitor_typed("help", &mut target.0);
        }
        show(&mut window, &target, Vec::new());
        let end = show(&mut window, &target, Vec::new());
        assert_eq!(end, target.1.monitor_console().len(), "its end");
        // scrolled back up with the wheel: it stays there
        let at = egui::pos2(100.0, 100.0);
        let wheel = vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 400.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::default(),
            },
        ];
        show(&mut window, &target, wheel);
        for _ in 0..30 {
            show(&mut window, &target, Vec::new());
        }
        let up = show(&mut window, &target, Vec::new());
        assert!(up < end, "{up} {end}");
        // until a command is run
        target.1.monitor_typed("registers", &mut target.0);
        let after = show(&mut window, &target, Vec::new());
        assert_eq!(after, target.1.monitor_console().len(), "its end again");
        assert!(after > end);
    }

    #[test]
    fn disass_and_io_keep_the_machine_as_it_was() {
        let mut debugger = bemu_commands::commands::debugger();
        let mut mb = Motherboard::default();
        let registers = mb.crtc_registers();
        let inks = mb.ga_inks();
        mb.write_byte(0x4000, 0xc9);
        debugger.monitor_typed("io crtc", &mut mb);
        debugger.monitor_typed("disass 4000 4000", &mut mb);
        mb.write_byte(0x4000, 0x00);
        let shown: Vec<_> = debugger.monitor_console().filter_map(|line| line.shown.clone()).collect();
        let [chip, listing] = shown.as_slice() else {
            panic!("a chip and a listing: {shown:?}");
        };
        let MonitorShown::Listing { rows, .. } = &**listing else {
            panic!("{listing:?}");
        };
        assert_eq!(rows, &[(0x4000, vec![0xc9])]);
        let MonitorShown::Chip { chip: "crtc", model, ram_banks, state, .. } = &**chip else {
            panic!("{chip:?}");
        };
        let then = frozen(*model, *ram_banks, state).expect("the state is taken");
        assert_eq!((then.crtc_registers(), then.ga_inks()), (registers, inks));
    }

    #[test]
    fn the_lines_run_come_back_with_the_arrows() {
        let mut window = MonitorWindow::default();
        window.past = vec!["registers".to_owned(), "step 3".to_owned()];
        window.recall(-1);
        assert_eq!((window.line.as_str(), window.cursor), ("step 3", Some(6)));
        window.recall(-1);
        window.recall(-1);
        assert_eq!(window.line, "registers");
        window.recall(1);
        window.recall(1);
        assert_eq!(window.line, "");
        // kept for the next session, and read back
        let mut again = MonitorWindow::default();
        again.load(&window.save());
        assert_eq!(again.past, window.past);
    }
}
