//! The Assembler window: a Z80 source typed here or read from a file, assembled by any of the
//! assemblers cpclib-bndbuild knows ([`bemu_commands::assembler`]) and put in the machine's
//! memory, started or not, its symbols given to the debugger. A click on a line the assembler
//! printed goes to the line of the source it is about. With cpclib-lsp on the `PATH`, the source
//! is in colours, and basm's errors are underlined while it is typed.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use bemu_base::source_lines::{is_file, SourceLines};
use bemu_chips::memory::PhysicalAddress;

use bemu_commands::assembler::{flavours, Job, Outcome, Program, Said, Source};
use bemu_commands::language_server::Language;
use bemu_commands::commands::{Arg, CommandBus, CommandTarget};

use super::source_breaks::{self, Assembled, SourceBreaks};
use super::source_editor::{self, SourceEditor};
use super::tabs::Document;
use super::widgets::{self, fmt};
use super::window::{Cx, ViewWindow, VirtualInput};

/// The height of what the assembler printed, in lines.
const SAID_LINES: f32 = 7.0;

const EXAMPLE: &str = "\torg &4000\n\n\tld a,65\n\tcall &bb5a\t; the firmware prints an A\n\tret\n";

/// What is done with the program once it is assembled.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    Load,
    Run,
}

pub(super) struct AssemblerWindow {
    pub(super) source: SourceEditor,
    flavour: String,
    /// Where the program goes (empty: where its source says).
    address: String,
    reset: bool,
    symbols: bool,
    start: Option<(Option<u16>, Then)>,
    job: Option<(Job, Then)>,
    said: Vec<Said>,
    /// It was said just now.
    new: bool,
    /// How the last run ended.
    result: Option<Result<String, String>>,
    /// The source given to the assembler, until its lines are the debugger's.
    assembled: Option<String>,
    /// The lines of the program in memory, and the source here when they were given.
    lines: Option<(Arc<SourceLines>, String)>,
    /// Where the machine is: a file and its line.
    at: Option<(String, usize)>,
    breaks: SourceBreaks,
    /// The program made, started or not once the breakpoints of its sources are where it has them.
    made: Option<(Then, Vec<u8>)>,
    /// Its lines are not the debugger's yet.
    unknown: bool,
    /// Its assembler does not say them: the debugger is to forget those of the program before.
    lineless: bool,
    /// The `BREAKPOINT`s of its source, to be given to the debugger with them.
    asked: Option<Vec<(u16, u8)>>,
    /// Those of the program before: where the debugger has them.
    written: HashSet<PhysicalAddress>,
}

impl Default for AssemblerWindow {
    fn default() -> Self {
        Self {
            source: SourceEditor::new(Language::Basm, EXAMPLE),
            flavour: "basm".into(),
            address: String::new(),
            reset: false,
            symbols: true,
            start: None,
            job: None,
            said: Vec::new(),
            new: false,
            result: None,
            assembled: None,
            lines: None,
            at: None,
            breaks: SourceBreaks::default(),
            made: None,
            unknown: false,
            lineless: false,
            asked: None,
            written: HashSet::new(),
        }
    }
}

impl AssemblerWindow {
    #[cfg(test)]
    pub(super) fn assemble_now(&mut self, ctx: &egui::Context) {
        self.assemble(ctx, None, Then::Load);
    }

    fn assemble(&mut self, ctx: &egui::Context, address: Option<u16>, then: Then) {
        let source = Source {
            text: self.source.text.clone(),
            file: self.source.file.clone(),
            name: self.source.path().to_string_lossy().into_owned(),
            flavour: self.flavour.clone(),
            address,
        };
        self.said.clear();
        self.result = None;
        self.assembled = Some(source.text.clone());
        let ctx = ctx.clone();
        match Job::start(source, move || ctx.request_repaint()) {
            Ok(job) => self.job = Some((job, then)),
            Err(e) => self.result = Some(Err(e)),
        }
    }

    /// Assemble once the other sources, which this one may include, are written.
    fn start(&mut self, address: Option<u16>, then: Then) {
        self.start = Some((address, then));
        self.source.save_others = true;
    }

    fn poll(&mut self, bus: &mut CommandBus) {
        if let Some(outcome) = self.job.as_ref().and_then(|(job, _)| job.poll()) {
            let (_, then) = self.job.take().expect("a job");
            self.finished(outcome, then, bus);
        }
    }

    /// The run is over: its program goes in the machine.
    fn finished(&mut self, outcome: Outcome, then: Then, bus: &mut CommandBus) {
        self.said = outcome.said;
        self.new = true;
        if !outcome
            .program
            .as_ref()
            .is_ok_and(|program| !program.lines.is_empty())
        {
            self.assembled = None;
        }
        self.result = Some(outcome.program.map(|program| self.put(program, then, bus)));
        if let Some(Err(_)) = &self.result {
            self.source.go = self.said.iter().find_map(|said| said.line);
        }
    }

    fn put(&mut self, program: Program, then: Then, bus: &mut CommandBus) -> String {
        let data = program.amsdos();
        let Program {
            bytes,
            address,
            start,
            symbols,
            symbol_count,
            lines,
            breakpoints,
            other_breakpoints,
        } = program;
        let end = usize::from(address) + bytes.len().saturating_sub(1);
        let mut told = format!(
            "{} at {}-{}",
            fmt::plural(bytes.len(), "byte"),
            fmt::address(address),
            fmt::address(end as u16)
        );
        if self.symbols && symbol_count > 0 {
            told.push_str(&format!(", {}", fmt::plural(symbol_count, "symbol")));
            let arg = Arg::Bytes { name: "assembler".into(), data: symbols };
            bus.push_with(id!("symbols-load"), Some(arg));
        }
        if !breakpoints.is_empty() {
            told.push_str(&format!(
                ", {}",
                fmt::plural(breakpoints.len(), "breakpoint")
            ));
        }
        if other_breakpoints > 0 {
            let others = fmt::plural(other_breakpoints, "breakpoint");
            told.push_str(&format!(
                " ({others} with a condition or on an access left out: a snapshot has them)"
            ));
        }
        let lines = lines.to_data();
        self.unknown = true;
        self.lineless = lines.is_none();
        self.asked = Some(breakpoints);
        let lines = Arg::Bytes { name: "assembler".into(), data: lines.unwrap_or_default() };
        bus.push_with(id!("source-map-load"), Some(lines));
        if then == Then::Run {
            told.push_str(&format!(", started at {}", fmt::address(start)));
        }
        self.made = Some((then, data));
        told
    }

    /// The program made goes in the machine: its lines are known, [`Self::follow`] was here and in
    /// the other tabs.
    fn launch(&mut self, bus: &mut CommandBus) {
        let Some((then, data)) = self.made.take_if(|_| !self.unknown) else {
            return;
        };
        let id = match then {
            Then::Load => name!("program-put"),
            Then::Run => name!("program-start"),
        };
        if then == Then::Run && self.reset {
            bus.push_id(id!("machine-reset-soft"));
        }
        bus.push_with(id, Some(Arg::Bytes { name: "assembler".into(), data }));
    }

    /// The `BREAKPOINT`s of the program made are the debugger's, in place of the program's before.
    fn write_breaks(
        &mut self,
        asked: &[(u16, u8)],
        target: &dyn CommandTarget,
        bus: &mut CommandBus,
    ) {
        let place = |(address, page): &(u16, u8)| {
            source_breaks::in_ram(*address, *page, target.motherboard())
        };
        let was = std::mem::replace(&mut self.written, asked.iter().map(place).collect());
        let own = self.breaks.own_places();
        let gone = was
            .difference(&self.written)
            .filter(|place| !own.contains(place));
        source_breaks::remove(bus, gone.copied());
        // (all: one taken out by hand is still in the source)
        source_breaks::add(bus, self.written.iter().copied());
    }

    /// The line the machine is at is shown, if it is of this source; its breakpoints are the
    /// debugger's.
    fn follow(&mut self, target: &dyn CommandTarget, bus: &mut CommandBus) {
        self.source.at.clear();
        self.at = None;
        self.breaks.edited(&self.source.text, bus);
        let Some(debugger) = target.debugger() else {
            self.unknown = false;
            return;
        };
        let lines = debugger.source_lines();
        if lines.is_empty() {
            self.lines = None;
            if std::mem::take(&mut self.lineless) {
                self.unknown = false;
                self.breaks.unplaced(bus);
                let asked = self.asked.take().unwrap_or_default();
                self.write_breaks(&asked, target, bus);
            }
            return;
        }
        if !self.lines.as_ref().is_some_and(|(known, _)| Arc::ptr_eq(known, lines)) {
            let text = self.assembled.take().unwrap_or_else(|| self.source.text.clone());
            self.lines = Some((lines.clone(), text));
            (self.unknown, self.lineless) = (false, false);
            if let Some(made) = assembled(&self.lines, &self.source) {
                self.breaks.program(made, target.motherboard(), bus);
            }
            if let Some(asked) = self.asked.take() {
                self.write_breaks(&asked, target, bus);
            }
        } else if let Some(known) = assembled(&self.lines, &self.source) {
            self.breaks.follow(
                known,
                &debugger.exec_breakpoints().collect(),
                target.motherboard(),
            );
        }
        let mb = target.motherboard();
        let Some((file, line)) = lines.at(mb.pc(), |address| mb.read_byte(address)) else { return };
        if is_file(file, self.source.path()) {
            let was = self.lines.as_ref().map_or(&self.source.text, |(_, text)| text);
            self.source.at.extend(source_editor::moved(was, &self.source.text, line));
        }
        self.source.follow = debugger.paused();
        self.at = Some((file.to_owned(), line));
    }

    /// Where the machine is stopped, with a way to it when it is another file.
    fn at_row(&self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        let Some((file, line)) = self.at.as_ref().filter(|_| target.debugger().is_some_and(|d| d.paused())) else {
            return;
        };
        let here = is_file(file, self.source.path());
        ui.horizontal(|ui| {
            let name = Path::new(file).file_name().unwrap_or_default().to_string_lossy();
            ui.label(if here { format!("Stopped at line {line}") } else { format!("Stopped at {name}, line {line}") })
                .on_hover_text(file);
            let near = self.source.file.as_deref().and_then(Path::parent).map(|folder| folder.join(file));
            let there = [Some(Path::new(file).to_owned()), near].into_iter().flatten().find(|file| file.is_file());
            if let Some(there) = there.filter(|_| !here) {
                if ui.button("Go to it").on_hover_text("Open that file here").clicked() {
                    bus.push_with(id!("assembler-open"), Some(Arg::Text(format!("{}:{line}", there.display()))));
                }
            }
        });
    }

    fn bar(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        ui.horizontal_wrapped(|ui| {
            self.source.new_button(ui);
            widgets::command_button(ui, target, bus, name!("assembler-open"), "Open…");
            if ui
                .add_enabled(self.source.file.is_some() && self.source.changed, egui::Button::new("Save"))
                .on_hover_text("Write the source to its file")
                .clicked()
            {
                self.source.write();
            }
            self.source.saving |= widgets::command_button(ui, target, bus, name!("assembler-save"), "Save as…").clicked();
            ui.separator();
            egui::ComboBox::from_id_salt("assembler-flavour")
                .selected_text(&self.flavour)
                .show_ui(ui, |ui| {
                    for flavour in flavours() {
                        ui.selectable_value(&mut self.flavour, flavour.clone(), flavour);
                    }
                })
                .response
                .on_hover_text(
                    "The assembler. basm is in bemu, the others are downloaded the first time they are used",
                );
            ui.label("At");
            let symbols = target.debugger().map(|d| d.symbols());
            let why = "Not an address: 0x4000, 16384 or a symbol";
            let (field, address) =
                widgets::address_field(ui, &mut self.address, "ORG", 60.0, symbols, why);
            field.on_hover_text("Where the program goes: empty, where its source says (ORG)");
            let valid = self.address.trim().is_empty() || address.is_some();
            let ready = self.job.is_none() && valid && !self.source.text.trim().is_empty();
            let load = ui
                .add_enabled(ready, egui::Button::new("Assemble"))
                .on_hover_text("Assemble the source and put its program in memory; the other sources changed are written first");
            if load.clicked() {
                self.start(address, Then::Load);
            }
            let run = ui.add_enabled(ready, egui::Button::new("Run")).on_hover_text(
                "Assemble the source, put its program in memory and start it, once the firmware waits for a key",
            );
            if run.clicked() {
                self.start(address, Then::Run);
            }
            ui.checkbox(&mut self.reset, "Reset first")
                .on_hover_text("Reset the machine before Run: a program that never came back is over");
            ui.checkbox(&mut self.symbols, "Symbols")
                .on_hover_text("Give the program's symbols to the debugger's windows");
        });
    }

    /// What the assembler said, under the source.
    fn output(&mut self, ui: &mut egui::Ui) {
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("{} assembles…", self.flavour));
            });
        }
        match &self.result {
            Some(Ok(told)) => {
                ui.label(told);
            }
            Some(Err(why)) => {
                widgets::error(ui, why);
            }
            None => {}
        }
        let lines = self
            .said
            .iter()
            .map(|said| (source_editor::Line::from(said.text.as_str()), said.line.map(|line| (line, format!("line {line}")))));
        if let Some(line) = source_editor::said(ui, lines, std::mem::take(&mut self.new)) {
            self.source.go = Some(line);
        }
    }
}

/// The program `lines` are of, for the breakpoints of `source`.
fn assembled<'a>(
    lines: &'a Option<(Arc<SourceLines>, String)>,
    source: &'a SourceEditor,
) -> Option<Assembled<'a>> {
    let (lines, was) = lines.as_ref()?;
    Some(Assembled {
        lines,
        file: source.path(),
        was,
    })
}

impl Document for AssemblerWindow {
    fn hidden(&mut self, target: &dyn CommandTarget, bus: &mut CommandBus) {
        self.follow(target, bus);
        self.launch(bus);
        self.poll(bus);
    }
}

impl ViewWindow for AssemblerWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        if let Some((file, text, line)) = self.source.opened() {
            self.set_file(&file, text, line);
        }
        if let Some((address, then)) = self.start.take() {
            self.assemble(ui.ctx(), address, then);
        }
        self.follow(target, bus);
        self.launch(bus);
        self.poll(bus);
        if self.made.is_some() {
            ui.ctx().request_repaint();
        }
        self.bar(ui, target, bus);
        self.source.file_row(ui, target, bus);
        self.at_row(ui, target, bus);
        let said = ui.text_style_height(&egui::TextStyle::Monospace) * (SAID_LINES + 2.0);
        let source = (ui.available_height() - said).max(80.0);
        // the lines the assembler complained about
        let failed = matches!(self.result, Some(Err(_)));
        let lit = self.said.iter().filter(|_| failed).filter_map(|said| said.line).collect();
        self.source.checked = self.flavour == "basm";
        self.source.breakpoints = target.debugger().map(|_| self.breaks.lines().collect());
        ui.allocate_ui(egui::vec2(ui.available_width(), source), |ui| self.source.show(ui, &lit));
        if let Some(line) = self.source.break_clicked.take() {
            self.breaks.edited(&self.source.text, bus);
            self.breaks.toggle(
                line,
                assembled(&self.lines, &self.source),
                target.motherboard(),
                bus,
            );
            ui.ctx().request_repaint();
        }
        self.source.count_menu(target, bus);
        if let Some((file, line)) = self.source.followed_to() {
            // (the server follows an INCBIN too)
            if std::fs::read(&file).is_ok_and(|bytes| bytes.contains(&0)) {
                self.source
                    .warn(format!("{}: not a source", file.display()));
            } else {
                let there = format!("{}:{line}", file.display());
                bus.push_with(id!("assembler-open"), Some(Arg::Text(there)));
            }
        }
        self.output(ui);
    }

    fn source(&mut self) -> Option<&mut SourceEditor> {
        Some(&mut self.source)
    }

    fn seek(&mut self, is: &dyn Fn(&SourceEditor) -> bool, symbol: &str, line: Option<usize>) {
        if is(&self.source) {
            // (the line of the program, where it is in the source typed since)
            let was = self
                .lines
                .as_ref()
                .map_or(&self.source.text, |(_, was)| was);
            self.source.go =
                line.map(|line| source_editor::moved(was, &self.source.text, line).unwrap_or(line));
            self.source.seek(symbol, line.is_some());
        }
    }

    fn set_file(&mut self, file: &Path, text: String, line: Option<usize>) {
        // (the same one read again keeps its breakpoints)
        if !self.source.is_of(file) {
            self.breaks.clear();
        }
        self.source.set_file(file, text);
        self.source.go = line;
        self.said.clear();
        self.result = None;
        self.lines = None;
    }

    fn file(&mut self, _id: &str, file: &Path) -> Option<Vec<u8>> {
        Some(self.source.save_as(file))
    }

    fn closed(&mut self, _input: &mut VirtualInput) {
        self.source.closed();
    }

    fn save(&self) -> serde_json::Value {
        let mut saved = serde_json::json!({
            "flavour": self.flavour,
            "address": self.address,
            "reset": self.reset,
            "symbols": self.symbols,
        });
        let mut breakpoints: Vec<usize> = self.breaks.own_lines().collect();
        breakpoints.sort_unstable();
        saved["breakpoints"] = serde_json::json!(breakpoints);
        self.source.save(&mut saved);
        saved
    }

    fn load(&mut self, saved: &serde_json::Value) {
        self.source.load(saved);
        let lines = saved["breakpoints"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_u64);
        self.breaks.restore(
            &self.source.text,
            lines.map(|line| line as usize).filter(|line| *line > 0),
        );
        if let Some(flavour) = saved["flavour"]
            .as_str()
            .filter(|f| flavours().iter().any(|known| known == f))
        {
            self.flavour = flavour.to_owned();
        }
        self.address = saved["address"].as_str().unwrap_or_default().to_owned();
        self.reset = saved["reset"].as_bool().unwrap_or(self.reset);
        self.symbols = saved["symbols"].as_bool().unwrap_or(self.symbols);
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::ui::tests::Target;
    use bemu_commands::commands::HostSettings;
    use bemu_core::motherboard::Motherboard;

    /// From the source to the memory, then from the PC to the source, edited meanwhile.
    #[test]
    fn the_line_of_the_pc_is_shown() {
        let mut target =
            Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default());
        let (mut bus, mut window) = (CommandBus::default(), AssemblerWindow::default());
        let ctx = egui::Context::default();
        window.assemble(&ctx, None, Then::Load);
        let outcome = loop {
            match window.job.as_ref().unwrap().0.poll() {
                Some(outcome) => break outcome,
                None => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
        };
        // asked before there is a program, and in place before it is started
        window.breaks.edited(&window.source.text, &mut bus);
        window.breaks.toggle(4, None, &target.0, &mut bus);
        window.finished(outcome, Then::Load, &mut bus);
        bus.run(&mut target);
        assert_eq!(target.0.read_byte(0x4000), 0);
        window.follow(&target, &mut bus);
        window.launch(&mut bus);
        bus.run(&mut target);
        assert_eq!(
            target
                .debugger()
                .unwrap()
                .exec_breakpoints_mapped(&target.0),
            [0x4002]
        );
        // kept with the source
        let mut again = AssemblerWindow::default();
        again.load(&window.save());
        assert_eq!(again.breaks.lines().collect::<Vec<_>>(), [(4, false)]);
        let at = |window: &mut AssemblerWindow, target: &mut Target, pc: u16| {
            target.0.set_pc(pc);
            window.follow(target, &mut CommandBus::default());
            window.source.at.iter().copied().collect::<Vec<_>>()
        };
        assert_eq!(at(&mut window, &mut target, 0x4000), [3]);
        assert_eq!(at(&mut window, &mut target, 0x4002), [4]);
        assert_eq!(at(&mut window, &mut target, 0x4005), [5]);
        assert!(at(&mut window, &mut target, 0x4006).is_empty());
        window.source.text.insert_str(0, "; new\n");
        assert_eq!(at(&mut window, &mut target, 0x4002), [5]);
        // another program there
        target.0.write_base_ram(0x4002, 0);
        assert!(at(&mut window, &mut target, 0x4002).is_empty());
    }
    /// Two sources, a machine and its debugger.
    struct Desk {
        target: Target,
        bus: CommandBus,
        windows: [AssemblerWindow; 2],
    }

    impl Desk {
        fn new() -> Self {
            let target =
                Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default());
            Self { target, bus: CommandBus::default(), windows: Default::default() }
        }

        /// Two frames of the windows, the last one's first.
        fn frames(&mut self) {
            for _ in 0..2 {
                for window in self.windows.iter_mut().rev() {
                    window.follow(&self.target, &mut self.bus);
                    window.launch(&mut self.bus);
                }
                self.bus.run(&mut self.target);
            }
        }

        /// The margin of `line` of the source `at` clicked.
        fn click(&mut self, at: usize, line: usize) {
            let window = &mut self.windows[at];
            window.breaks.edited(&window.source.text, &mut self.bus);
            let known = assembled(&window.lines, &window.source);
            window.breaks.toggle(line, known, &self.target.0, &mut self.bus);
            self.frames();
        }

        /// The source `at` assembled by basm.
        fn assemble(&mut self, at: usize) -> Program {
            let window = &mut self.windows[at];
            window.assemble(&egui::Context::default(), None, Then::Load);
            let outcome = loop {
                match window.job.as_ref().unwrap().0.poll() {
                    Some(outcome) => break outcome,
                    None => std::thread::sleep(std::time::Duration::from_millis(5)),
                }
            };
            let program = outcome.program.as_ref().unwrap().clone();
            window.finished(outcome, Then::Load, &mut self.bus);
            self.bus.run(&mut self.target);
            self.frames();
            program
        }

        fn found(&self) -> Vec<u16> {
            self.target.debugger().unwrap().exec_breakpoints_mapped(&self.target.0)
        }

        fn shown(&self, at: usize) -> Vec<(usize, bool)> {
            self.windows[at].breaks.lines().collect()
        }
    }

    /// A source's breakpoint goes where another's was.
    #[test]
    fn two_sources_change_places() {
        use bemu_base::source_lines::Row;
        let mut desk = Desk::new();
        for (window, file) in desk.windows.iter_mut().zip(["a.asm", "b.asm"]) {
            (window.source.file, window.source.text) = (Some(file.into()), " ret".into());
        }
        let mut program = |desk: &mut Desk, addresses: [u16; 2]| {
            let row = |(file, address)| {
                desk.target.0.write_base_ram(address, 0xC9);
                Row { file, line: 1, address, len: 1, page: 0, first: 0xC9 }
            };
            let rows = (0..).zip(addresses).map(row).collect();
            let lines = SourceLines::new(vec!["a.asm".into(), "b.asm".into()], rows);
            desk.target.1.set_source_lines(lines);
            desk.frames();
        };
        program(&mut desk, [0x4000, 0x4010]);
        desk.click(0, 1);
        desk.click(1, 1);
        assert_eq!(desk.found(), [0x4000, 0x4010]);
        for addresses in [[0x4020, 0x4000], [0x4000, 0x4020], [0x4020, 0x4000]] {
            program(&mut desk, addresses);
            let mut expected = addresses;
            expected.sort();
            assert_eq!(desk.found(), expected);
            assert_eq!((desk.shown(0), desk.shown(1)), (vec![(1, true)], vec![(1, true)]));
        }
    }

    /// Two sources in no file are not one.
    #[test]
    fn a_source_in_no_file_has_its_own_lines() {
        let mut desk = Desk::new();
        desk.click(0, 4);
        desk.click(1, 5);
        desk.assemble(0);
        assert_eq!((desk.found(), desk.shown(0)), (vec![0x4002], vec![(4, true)]));
        assert_eq!(desk.shown(1), [(5, false)]);
        desk.target.0.set_pc(0x4000);
        desk.frames();
        assert_eq!(desk.windows.each_ref().map(|window| window.source.at.len()), [1, 0]);
    }

    /// An assembler that does not say the lines: the breakpoints of the program before go with it.
    #[test]
    fn a_program_without_lines_has_no_breakpoint() {
        let mut desk = Desk::new();
        desk.windows[0].source.text = " org &4000\n ld a,1\n breakpoint\n ld b,2\n ret".into();
        desk.click(0, 2);
        let program = desk.assemble(0);
        assert_eq!(desk.found(), [0x4000, 0x4002]);
        let program = Program { lines: SourceLines::default(), breakpoints: Vec::new(), ..program };
        desk.windows[0].put(program, Then::Load, &mut desk.bus);
        desk.bus.run(&mut desk.target);
        desk.frames();
        assert_eq!((desk.found(), desk.shown(0)), (vec![], vec![(2, false)]));
        assert!(desk.target.debugger().unwrap().source_lines().is_empty());
        // it is loaded all the same, and the line has its breakpoint again with the next that says its lines
        assert!(desk.windows[0].made.is_none());
        desk.assemble(0);
        assert_eq!(desk.found(), [0x4000, 0x4002]);
    }
}
