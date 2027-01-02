//! The BASIC program window: the program in the machine's memory as text, the two kept the same.
//! What is typed here goes in memory, what the CPC does to its program (a line typed at its
//! prompt, `LOAD`, `NEW`...) comes here. The line run is shown.

use std::collections::BTreeSet;
use std::path::Path;

use bemu_basic::basic_program;
use bemu_commands::commands::{Arg, CommandBus, CommandTarget};
use bemu_commands::language_server::Language;

use super::basic::{basic_controls, Program};
use super::source_editor::SourceEditor;
use super::widgets::{self, fmt};
use super::window::{Cx, ViewWindow, VirtualInput};

/// T-states between two tries to stop the program run: a second.
const AGAIN: usize = 4_000_000;

pub(super) struct BasicEditorWindow {
    pub(super) source: SourceEditor,
    program: Program,
    /// The listing of the program in memory at the last look (`None`: never read).
    memory: Option<String>,
    /// The text that is the program in memory.
    synced: String,
    /// The text given to the memory, and the listing it makes: not seen there yet.
    sent: Option<(String, String)>,
    /// The text read last, and the listing of the program it makes.
    typed: (String, Result<String, String>),
    /// `RUN` is typed once the text is in memory.
    run: bool,
    /// The listing of its file, as [`basic_program::typed_listing`] makes it.
    saved: Result<String, String>,
    /// The text of a file, to be put in memory.
    opening: Option<String>,
    /// When ESC was typed to stop the program, in T-states.
    stopped: Option<usize>,
    /// The line and the number of the error that stopped the program.
    stopped_by: Option<(u16, u8)>,
}

impl Default for BasicEditorWindow {
    fn default() -> Self {
        Self {
            source: SourceEditor::new(Language::Basic, ""),
            program: Program::default(),
            memory: None,
            synced: String::new(),
            sent: None,
            typed: (String::new(), Ok(String::new())),
            run: false,
            saved: Ok(String::new()),
            opening: None,
            stopped: None,
            stopped_by: None,
        }
    }
}

impl BasicEditorWindow {
    /// The side that changed goes to the other. What keeps the text out of the memory is told.
    fn sync(&mut self, target: &dyn CommandTarget, bus: &mut CommandBus) -> Result<(), String> {
        let mb = target.motherboard();
        if !basic_program::firmware_up(mb) {
            return Err("BASIC is not there: the machine starts, or a program replaced it".into());
        }
        let memory = match self.program.refresh(mb) {
            Ok(lines) => basic_program::listing_text(lines),
            Err(e) => return Err(format!("The program in memory cannot be read: {e}")),
        };
        if let Some(text) = self.opening.take() {
            // as if it was typed here
            self.synced.clone_from(&memory);
            self.memory = Some(memory.clone());
            self.source.text = text;
        }
        if self.typed.0 != self.source.text {
            self.typed = (
                self.source.text.clone(),
                basic_program::typed_listing(&self.source.text, &memory),
            );
        }
        let same = self.typed.1.as_ref() == Ok(&memory);
        let changed = self.memory.as_ref() != Some(&memory);
        let sent = self.sent.take_if(|(_, listing)| changed && *listing == memory);
        if let Some((text, _)) = sent {
            // what was typed since is still to be sent
            self.synced = text;
        } else if changed && !same {
            // the CPC has the last word
            self.source.text.clone_from(&memory);
            self.synced.clone_from(&memory);
            self.source.changed = false;
        }
        if same {
            self.synced.clone_from(&self.source.text);
        }
        if !self.source.focused && self.source.text == self.synced && self.source.text != memory {
            // as LIST writes it
            self.source.text.clone_from(&memory);
            self.synced.clone_from(&memory);
        }
        self.memory = Some(memory);
        let edited = self.source.text != self.synced;
        if self.source.file.is_some() {
            let read = self.source.text == self.typed.0;
            self.source.changed = if read { self.typed.1 != self.saved } else { self.typed_now() != self.saved };
        }
        let listing = self.typed.1.clone();
        if edited {
            listing.as_ref().map_err(String::clone)?;
        } else if !self.run {
            self.stopped = None;
            return Ok(());
        }
        // (RUN is a line of its own: one begun, or given its number by AUTO, is left first)
        let ready = basic_program::direct_mode(mb) && (edited || !basic_program::line_begun(mb));
        if ready {
            self.stopped = None;
            if edited {
                let data = self.source.text.clone().into_bytes();
                self.sent = Some((self.source.text.clone(), listing?));
                bus.push_with(id!("basic-put"), Some(Arg::Bytes { name: "BASIC".into(), data }));
            } else if std::mem::take(&mut self.run) {
                bus.push_with(id!("autotype-text"), Some(Arg::Text("RUN\\(RET)".into())));
            }
            return Ok(());
        }
        if target.debugger().is_some_and(|debugger| debugger.paused()) {
            return Err("The machine is paused: the change waits until it runs".into());
        }
        // stopped as on a CPC, its lines can be changed
        let now = mb.t_state_counter().value();
        let asked = self.stopped.is_some_and(|at| now >= at && now - at < AGAIN);
        if !asked && (basic_program::running(mb) || basic_program::direct_mode(mb)) {
            bus.push_id(id!("basic-break"));
            self.stopped = Some(now);
        }
        Err("The change waits until BASIC is at its prompt".into())
    }

    fn typed_now(&self) -> Result<String, String> {
        basic_program::typed_listing(
            &self.source.text,
            self.memory.as_deref().unwrap_or_default(),
        )
    }

    /// The line of the text the program is at.
    fn follow(&mut self, target: &dyn CommandTarget) {
        self.source.at.clear();
        self.source.told.clear();
        let mb = target.motherboard();
        let number_of = |line: &str| {
            let line = line.trim_start();
            line[..line
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(line.len())]
                .parse::<u16>()
                .ok()
        };
        let place = |number: u16| {
            let at = self
                .source
                .text
                .lines()
                .position(|line| number_of(line) == Some(number));
            at.map(|at| at + 1)
        };
        // the line at fault: `line n: why`
        if let Err(why) = &self.typed.1 {
            let wrong = why
                .strip_prefix("line ")
                .filter(|_| self.source.text == self.typed.0);
            if let Some((line, why)) = wrong.and_then(|wrong| wrong.split_once(": ")) {
                self.source
                    .told
                    .extend(line.parse().ok().map(|line: usize| (line, why.to_owned())));
            }
        }
        // the one that stopped the program, as long as it is the one in memory
        self.stopped_by = basic_program::stopped_by(mb).filter(|_| self.source.text == self.synced);
        if let Some((number, error)) = self.stopped_by {
            let why = basic_program::error_name(error).to_owned();
            self.source
                .told
                .extend(place(number).map(|line| (line, why)));
            return;
        }
        if !basic_program::running(mb) {
            return;
        }
        let Some(number) = basic_program::state(mb).line else { return };
        self.source.at.extend(place(number));
        self.source.follow = target.debugger().is_some_and(|debugger| debugger.paused());
    }

    fn bar(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        ui.horizontal_wrapped(|ui| {
            widgets::command_button(ui, target, bus, name!("basic-open"), "Open…");
            if ui
                .add_enabled(self.source.file.is_some() && self.source.changed, egui::Button::new("Save"))
                .on_hover_text("Write the program to its file")
                .clicked()
                && self.source.write()
            {
                self.saved = self.typed_now();
            }
            widgets::command_button(ui, target, bus, name!("basic-save"), "Save as…");
            ui.separator();
            let ready = !self.run && !self.source.text.trim().is_empty();
            let run = ui
                .add_enabled(ready, egui::Button::new("RUN"))
                .on_hover_text("Type RUN on the CPC, once what is typed here is in its memory");
            if run.clicked() {
                self.run = true;
            }
            widgets::command_button(ui, target, bus, name!("basic-break"), "Break");
            widgets::command_button(ui, target, bus, name!("view-basic"), "Debugger");
        });
    }
}

impl ViewWindow for BasicEditorWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        if target.debugger().is_none() {
            ui.weak("The BASIC program window needs the debugger (Debug > Debugger)");
            return;
        }
        if let Some((file, text, line)) = self.source.opened() {
            self.set_file(&file, text, line);
        }
        let synced = self.sync(target, bus);
        self.follow(target);
        self.bar(ui, target, bus);
        basic_controls(ui, target, bus);
        self.source.file_row(ui, target, bus);
        let told = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y * 2.0;
        let height = (ui.available_height() - told).max(80.0);
        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
            self.source.show(ui, &BTreeSet::new())
        });
        match synced {
            Ok(()) if self.stopped_by.is_some() => {
                let (line, error) = self.stopped_by.expect("an error");
                widgets::error(
                    ui,
                    format!("{} in {line}", basic_program::error_name(error)),
                );
            }
            Ok(()) => {
                let lines = self.memory.as_ref().map_or(0, |memory| memory.lines().count());
                ui.weak(format!("In memory, {}", fmt::plural(lines, "line")));
            }
            Err(why) if why.starts_with("line ") => {
                widgets::error(ui, format!("Not in memory, {why}"));
            }
            Err(why) => {
                widgets::warning(ui, why);
            }
        }
    }

    fn source(&mut self) -> Option<&mut SourceEditor> {
        Some(&mut self.source)
    }

    fn set_file(&mut self, file: &Path, text: String, line: Option<usize>) {
        self.saved = basic_program::typed_listing(&text, "");
        self.source.set_file(file, text.clone());
        self.source.go = line;
        self.opening = Some(text);
    }

    fn file(&mut self, _id: &str, file: &Path) -> Option<Vec<u8>> {
        self.saved = self.typed_now();
        Some(self.source.save_as(file))
    }

    fn closed(&mut self, _input: &mut VirtualInput) {
        self.source.closed();
        self.run = false;
    }

    fn save(&self) -> serde_json::Value {
        // the text is the machine's
        serde_json::json!({ "languageServer": self.source.server_program() })
    }

    fn load(&mut self, saved: &serde_json::Value) {
        if let Some(program) = saved["languageServer"].as_str() {
            self.source.set_server(std::path::Path::new(program));
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::ui::tests::Target;
    use bemu_commands::commands::HostSettings;
    use bemu_core::motherboard::{CpcModel, MotherboardBuilder};

    struct Desk {
        target: Target,
        bus: CommandBus,
        window: BasicEditorWindow,
    }

    impl Desk {
        fn new() -> Self {
            Self::of(CpcModel::Cpc6128)
        }

        fn of(model: CpcModel) -> Self {
            let mb = MotherboardBuilder::default().set_model(model).build();
            let mut desk = Self {
                target: Target(
                    mb,
                    bemu_commands::commands::debugger(),
                    HostSettings::default(),
                ),
                bus: CommandBus::default(),
                window: BasicEditorWindow::default(),
            };
            desk.go(200);
            desk
        }

        /// The machine and the window for `frames`; what the window says at the last one.
        fn go(&mut self, frames: usize) -> Result<(), String> {
            let mut said = Ok(());
            for _ in 0..frames {
                let (mb, server) = (&mut self.target.0, &mut self.target.1);
                let end = mb.t_state_counter().value() + 79_872;
                while mb.t_state_counter().value() < end && !server.paused() {
                    mb.execute_next_opcode_no_video();
                    server.after_instruction(mb);
                }
                said = self.window.sync(&self.target, &mut self.bus);
                self.window.follow(&self.target);
                self.bus.run(&mut self.target);
            }
            said
        }

        fn typed(&mut self, text: &str) {
            self.bus.push_with(id!("autotype-text"), Some(Arg::Text(text.into())));
            self.bus.run(&mut self.target);
        }

        fn memory(&self) -> String {
            basic_program::listing_text(&basic_program::listing(&self.target.0).unwrap())
        }
    }

    #[test]
    fn the_text_and_the_memory_are_the_same() {
        let mut desk = Desk::new();
        assert_eq!(desk.window.source.text, "");
        // typed on the CPC
        desk.typed("10 PRINT 1\\(RET)20 GOTO 10\\(RET)");
        assert_eq!(desk.go(200), Ok(()));
        assert_eq!(desk.window.source.text, "10 PRINT 1\n20 GOTO 10\n");
        // typed here, in any order
        desk.window.source.focused = true;
        desk.window.source.text = "20 GOTO 10\n10 PRINT 2\n5 REM a\n".into();
        assert_eq!(desk.go(3), Ok(()));
        assert_eq!(desk.memory(), "5 REM a\n10 PRINT 2\n20 GOTO 10\n");
        // left as it was typed until the window is left
        assert!(desk.window.source.text.starts_with("20"));
        desk.window.source.focused = false;
        desk.go(1).unwrap();
        assert_eq!(desk.window.source.text, desk.memory());
        // a line half typed stays here
        desk.window.source.text.push_str("nothing\n");
        assert!(desk.go(3).unwrap_err().starts_with("line 4: "));
        assert_eq!(desk.memory().lines().count(), 3);
        // the CPC changes its program: it has the last word
        desk.typed("20\\(RET)");
        desk.go(100).unwrap();
        assert_eq!(desk.window.source.text, "5 REM a\n10 PRINT 2\n");
        desk.typed("NEW\\(RET)");
        desk.go(100).unwrap();
        assert_eq!(desk.window.source.text, "");
    }

    /// A listing opened goes in memory; the window knows when the program is not its file's.
    #[test]
    fn a_listing_opened_goes_in_memory() {
        let mut desk = Desk::new();
        let folder = std::env::temp_dir().join(format!("bemu-listing-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.bas");
        desk.window.set_file(&file, "10 print 1\r\n".into(), None);
        assert_eq!(desk.go(3), Ok(()));
        assert_eq!((desk.memory().as_str(), desk.window.source.changed), ("10 PRINT 1\n", false));
        desk.typed("20 CLS\\(RET)");
        desk.go(150).unwrap();
        assert!(desk.window.source.changed);
        assert_eq!(desk.window.file(name!("basic-save"), &file).unwrap(), b"10 PRINT 1\n20 CLS\n");
        desk.go(1).unwrap();
        assert!(!desk.window.source.changed);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Typed faster than it goes in memory, nothing is lost.
    #[test]
    fn letters_typed_one_after_the_other_stay() {
        let mut desk = Desk::new();
        desk.window.source.focused = true;
        let text = "10 MODE 1:INK 3,24\n20 FOR i=1 TO 500:NEXT\n";
        for (at, letter) in text.char_indices() {
            desk.window.source.text.push(letter);
            let _ = desk.go(1);
            assert_eq!(desk.window.source.text, text[..=at]);
        }
        desk.go(2).unwrap();
        assert_eq!(desk.memory(), text);
    }

    /// RUN in AUTO mode, or with a line begun at the prompt, runs the program: it is not typed in
    /// the line.
    #[test]
    fn run_is_a_line_of_its_own() {
        let desks = [
            (CpcModel::Cpc464, "AUTO 100\\(RET)REM\\(RET)"),
            (CpcModel::Cpc6128, "AUTO 100\\(RET)"),
            (CpcModel::Cpc6128, "PRI"),
        ];
        let run = |(model, typed): (CpcModel, &str)| {
            let mut desk = Desk::of(model);
            desk.window.source.text = "10 a=7\n20 GOTO 20\n".into();
            desk.go(3).unwrap();
            desk.typed(typed);
            desk.go(20 + typed.len() * 6);
            desk.window.run = true;
            desk.go(150);
            let state = basic_program::state(&desk.target.0);
            assert_eq!(state.line, Some(20), "{model:?}, {typed}");
            let lines = if typed.contains("REM") { 3 } else { 2 };
            assert_eq!(desk.memory().lines().count(), lines, "{model:?}, {typed}");
        };
        std::thread::scope(|scope| {
            desks
                .map(|desk| scope.spawn(move || run(desk)))
                .map(|run| run.join().unwrap())
        });
    }

    /// The line that stopped the program is told with the reason, until it is changed or run again;
    /// an error the program deals with is not one.
    #[test]
    fn the_line_of_an_error_is_told() {
        let run = |(model, text, expected): (CpcModel, &str, Option<(usize, &str)>)| {
            let mut desk = Desk::of(model);
            if text.contains("foo") {
                // (refused here: it comes from the CPC)
                desk.typed(&text.replace('\n', "\\(RET)"));
                desk.go(100);
            } else {
                desk.window.source.text = text.into();
            }
            desk.window.run = true;
            desk.go(150);
            let told = desk
                .window
                .source
                .told
                .iter()
                .next()
                .map(|(line, why)| (*line, why.as_str()));
            assert_eq!(told, expected, "{model:?}, {text}");
            assert!(desk.window.source.at.is_empty() || expected.is_none());
            if expected.is_some() {
                desk.window.source.text = "10 GOTO 10\n".into();
                desk.window.run = true;
                desk.go(200);
                assert!(desk.window.source.told.is_empty(), "{model:?}, {text}");
                assert!(basic_program::running(&desk.target.0), "{model:?}, {text}");
            }
        };
        let (old, new) = (CpcModel::Cpc464, CpcModel::Cpc6128);
        let trapped = "10 ON ERROR GOTO 30\n20 ERROR 5\n30 ";
        let cases = [
            (
                new,
                "10 CLS\n20 LOCATE 0,0\n",
                Some((2, "Improper argument")),
            ),
            (old, "10 CLS\n20 foo\n", Some((2, "Syntax error"))),
            (new, "10 CLS\n30 foo\n", Some((2, "Syntax error"))),
            (old, &format!("{trapped}ERROR 6\n"), Some((3, "Overflow"))),
            (old, &format!("{trapped}END\n"), None),
            (new, &format!("{trapped}STOP\n"), None),
        ];
        std::thread::scope(|scope| {
            cases
                .map(|case| scope.spawn(move || run(case)))
                .map(|run| run.join().unwrap())
        });
    }

    /// A line BASIC would not take is refused; one of the program in memory stays, as it is listed.
    #[test]
    fn a_line_is_255_characters_at_most() {
        let line = |long: usize| format!("10 '{}\n", "x".repeat(long - 4));
        let mut desk = Desk::new();
        desk.window.source.text = line(255);
        desk.go(3).unwrap();
        assert_eq!(desk.memory(), line(255));
        for lost in ["10 foo\n", "10 CLS:foo\n"] {
            desk.window.source.text = lost.into();
            assert_eq!(desk.go(3).unwrap_err(), "line 1: not understood");
        }
        desk.window.source.text = line(256);
        assert_eq!(
            desk.go(3).unwrap_err(),
            "line 1: 256 characters, BASIC takes 255 at most"
        );
        assert_eq!(desk.memory(), line(255));
        let long = format!("10 {}\n", "PRINT:".repeat(50).trim_end_matches(':'));
        let bytes = cpclib::basic::BasicProgram::parse(&long)
            .unwrap()
            .as_bytes();
        basic_program::load_tokenised(&mut desk.target.0, &bytes).unwrap();
        desk.go(1).unwrap();
        assert_eq!(desk.window.source.text, long);
        desk.window.source.text.push_str("20 CLS\n");
        desk.go(3).unwrap();
        assert_eq!(desk.memory(), format!("{long}20 CLS\n"));
    }

    /// The hosts look at the machine at the end of a frame, when its interrupt enters the firmware.
    #[test]
    fn the_interrupt_is_not_a_program() {
        let mut desk = Desk::new();
        while desk.target.0.pc() != 0xB941 {
            desk.target.0.execute_next_opcode_no_video();
        }
        assert!(basic_program::direct_mode(&desk.target.0));
    }

    /// A program run has its line shown, and is stopped by a change, as a CPC's must be.
    #[test]
    fn a_change_stops_the_program() {
        let mut desk = Desk::new();
        desk.window.source.text = "10 REM\n20 FOR i=1 TO 9:NEXT\n30 GOTO 20\n".into();
        desk.window.run = true;
        desk.go(120).unwrap();
        assert!(basic_program::running(&desk.target.0));
        assert!(desk.window.source.at.iter().all(|line| [2, 3].contains(line)) && desk.window.source.at.len() == 1);
        // GOTO has its line's address by now: the text is still the same
        assert!(desk.window.source.text.ends_with("30 GOTO 20\n"));
        let changed = desk.window.source.text.replace("9", "8");
        desk.window.source.text.clone_from(&changed);
        assert!(desk.go(1).is_err());
        assert_eq!(desk.go(150), Ok(()));
        assert!(!basic_program::running(&desk.target.0));
        assert!(desk.window.source.at.is_empty());
        assert_eq!((desk.memory(), desk.window.source.text.clone()), (changed.clone(), changed));
    }
}
