//! The CSL script window: a script typed here or read from a file, played by the machine
//! ([`bemu_commands::csl_runner`]), what it played said under it. With cpclib-lsp, the script is in
//! colours, its errors underlined, its instructions and their values proposed while it is typed.

use std::collections::BTreeSet;
use std::path::Path;

use bemu_commands::commands::{Arg, CommandBus, CommandTarget, View};
use bemu_commands::csl_runner;
use bemu_commands::language_server::Language;

use super::code_views::Link;
use super::source_editor::{self, SourceEditor};
use super::widgets;
use super::window::{Cx, ViewWindow, VirtualInput};

/// The height of what the script played, in lines.
const PLAYED_LINES: f32 = 7.0;

/// The instructions shown under the script: the last ones, the CSL log window has them all.
const PLAYED: usize = 200;

const EXAMPLE: &str = "csl_version 1.0\nreset\nwait 3000000\nkey_output 'PRINT \"HELLO\"\\(RET)'\nwait 1000000\n";

pub(super) struct ScriptWindow {
    pub(super) source: SourceEditor,
    /// Why the script was not started: its line, from 1, and what is wrong there.
    wrong: Option<(usize, String)>,
    /// The script playing, when it is this one, as it was started.
    played: Option<std::sync::Arc<str>>,
}

impl Default for ScriptWindow {
    fn default() -> Self {
        Self { source: SourceEditor::new(Language::Csl, EXAMPLE), wrong: None, played: None }
    }
}

impl ScriptWindow {
    /// The script to play: its file, written first, whose folder has the discs it names, or its text.
    /// `None`: it has an error, or could not be written.
    pub(super) fn ready(&mut self) -> Option<Arg> {
        self.wrong = csl_runner::check(&self.source.text).err();
        if let Some((line, _)) = self.wrong {
            self.source.go = Some(line);
            return None;
        }
        if !self.source.save_now() {
            return None;
        }
        Some(match self.source.file.clone() {
            Some(file) => Arg::Path(file),
            None => Arg::Bytes { name: "script.csl".into(), data: self.source.text.clone().into_bytes() },
        })
    }

    fn bar(&mut self, ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus) {
        ui.horizontal_wrapped(|ui| {
            self.source.new_button(ui);
            widgets::command_button(ui, target, bus, "csl-open", "Open…");
            if ui
                .add_enabled(self.source.file.is_some() && self.source.changed, egui::Button::new("Save"))
                .on_hover_text("Write the script to its file")
                .clicked()
            {
                self.source.write();
            }
            widgets::command_button(ui, target, bus, "csl-save", "Save as…");
            ui.separator();
            let running = target.csl_running();
            let ready = !running && !self.source.text.trim().is_empty();
            let run = ui.add_enabled(ready, egui::Button::new("Run")).on_hover_text(
                "Play the script in the machine, saved first if it has a file: the discs it names are looked for in its folder",
            );
            if run.clicked() {
                if let Some(script) = self.ready() {
                    bus.push_with("csl-load", Some(script));
                }
            }
            widgets::command_button(ui, target, bus, "csl-stop", "Stop");
            widgets::command_button(ui, target, bus, "view-csl-log", "Log");
            if running {
                ui.spinner();
                ui.label("The script is playing");
            }
        });
    }

    /// The line playing is shown, if it is of this script.
    fn follow(&mut self, target: &dyn CommandTarget) {
        self.source.at.clear();
        let playing = target.csl_log().filter(|_| target.csl_running()).and_then(|log| log.playing());
        let Some(playing) = playing else {
            self.played = None;
            return;
        };
        if *playing.text == *self.source.text {
            self.played = Some(playing.text.clone());
        }
        if self.played.as_ref() == Some(&playing.text) {
            self.source.at.extend(source_editor::moved(&playing.text, &self.source.text, playing.line));
        }
        self.source.follow = !self.source.focused;
    }

    /// What was played, under the script.
    fn played(&self, ui: &mut egui::Ui, target: &dyn CommandTarget) {
        if let Some((line, why)) = &self.wrong {
            widgets::error(ui, format!("Line {line}: {why}"));
        }
        let Some(log) = target.csl_log() else {
            ui.weak("What the script plays is told here");
            return;
        };
        let lines: Vec<String> = {
            let entries = log.entries();
            entries
                .iter()
                .skip(entries.len().saturating_sub(PLAYED))
                .map(|entry| format!("{:>10.3} s  {}", entry.at_us as f64 / 1e6, entry.text))
                .collect()
        };
        source_editor::said::<()>(ui, lines.iter().map(|line| (line.as_str(), None)));
    }
}

impl ViewWindow for ScriptWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, links) = cx.parts();
        if std::mem::take(&mut self.source.another) {
            links.push(Link { view: View::Script, address: 0, new: true });
        }
        if let Some((file, text, line)) = self.source.opened() {
            self.set_file(&file, text, line);
        }
        self.follow(target);
        self.bar(ui, target, bus);
        self.source.file_row(ui, target, bus);
        let played = ui.text_style_height(&egui::TextStyle::Monospace) * (PLAYED_LINES + 2.0);
        let source = (ui.available_height() - played).max(80.0);
        let lit: BTreeSet<usize> = self.wrong.iter().map(|(line, _)| *line).collect();
        let was = self.source.text.len();
        ui.allocate_ui(egui::vec2(ui.available_width(), source), |ui| self.source.show(ui, &lit));
        if self.source.text.len() != was {
            // the line may be another one now
            self.wrong = None;
        }
        widgets::rule(ui);
        self.played(ui, target);
    }

    fn source(&mut self) -> Option<&mut SourceEditor> {
        Some(&mut self.source)
    }

    fn set_file(&mut self, file: &Path, text: String, line: Option<usize>) {
        self.source.set_file(file, text);
        self.source.go = line;
        self.wrong = None;
    }

    fn file(&mut self, _id: &str, file: &Path) -> Option<Vec<u8>> {
        Some(self.source.save_as(file))
    }

    fn closed(&mut self, _input: &mut VirtualInput) {
        self.source.closed();
    }

    fn save(&self) -> serde_json::Value {
        let mut saved = serde_json::json!({});
        self.source.save(&mut saved);
        saved
    }

    fn load(&mut self, saved: &serde_json::Value) {
        self.source.load(saved);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_script_with_an_error_is_not_played() {
        let mut window = ScriptWindow::default();
        assert!(matches!(window.ready(), Some(Arg::Bytes { data, .. }) if data == EXAMPLE.as_bytes()));
        window.set_file(Path::new("/no/such/a.csl"), "reset\nwait 1000\nnothing\n".into(), None);
        assert_eq!(window.ready(), None);
        assert_eq!((window.wrong.as_ref().map(|(line, _)| *line), window.source.go), (Some(3), Some(3)));
        // changed, it is written before it is played
        let file = std::env::temp_dir().join(format!("bemu-script-test-{}.csl", std::process::id()));
        std::fs::write(&file, "reset\n").unwrap();
        window.set_file(&file, "reset\nwait 1000\n".into(), None);
        window.source.changed = true;
        assert_eq!(window.ready(), Some(Arg::Path(file.clone())));
        assert_eq!(std::fs::read(&file).unwrap(), b"reset\nwait 1000\n");
        let _ = std::fs::remove_file(&file);
    }
}
