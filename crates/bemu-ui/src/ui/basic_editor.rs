//! The BASIC program window: the program in the machine's memory as text, the two kept the same.
//! What is typed here goes in memory, what the CPC does to its program (a line typed at its
//! prompt, `LOAD`, `NEW`...) comes here. The line run is shown.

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
            self.typed = (self.source.text.clone(), basic_program::typed_listing(&self.source.text));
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
        if basic_program::direct_mode(mb) {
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
        if !asked && basic_program::running(mb) {
            bus.push_id(id!("basic-break"));
            self.stopped = Some(now);
        }
        Err("The change waits until BASIC is at its prompt".into())
    }

    fn typed_now(&self) -> Result<String, String> {
        basic_program::typed_listing(&self.source.text)
    }

    /// The line of the text the program is at.
    fn follow(&mut self, target: &dyn CommandTarget) {
        self.source.at.clear();
        let mb = target.motherboard();
        if !basic_program::running(mb) {
            return;
        }
        let Some(number) = basic_program::state(mb).line else { return };
        let number_of = |line: &str| {
            let line = line.trim_start();
            line[..line.find(|c: char| !c.is_ascii_digit()).unwrap_or(line.len())].parse::<u16>().ok()
        };
        let at = self.source.text.lines().position(|line| number_of(line) == Some(number));
        self.source.at.extend(at.map(|at| at + 1));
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
        // the line at fault: `line n: why`
        let wrong = match &self.typed.1 {
            Err(why) if self.source.text == self.typed.0 => {
                why.strip_prefix("line ").and_then(|why| why.split(':').next()?.parse().ok())
            }
            _ => None,
        };
        let told = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y * 2.0;
        let height = (ui.available_height() - told).max(80.0);
        let lit = wrong.into_iter().collect();
        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| self.source.show(ui, &lit));
        match synced {
            Ok(()) => {
                let lines = self.memory.as_ref().map_or(0, |memory| memory.lines().count());
                ui.weak(format!("In memory, {}", fmt::plural(lines, "line")));
            }
            Err(why) if wrong.is_some() => {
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
        self.saved = basic_program::typed_listing(&text);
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
    use bemu_core::motherboard::Motherboard;

    struct Desk {
        target: Target,
        bus: CommandBus,
        window: BasicEditorWindow,
    }

    impl Desk {
        fn new() -> Self {
            let mut desk = Self {
                target: Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default()),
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
