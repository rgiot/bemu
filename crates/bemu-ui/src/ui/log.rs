//! The Messages window: what the emulator said and its errors, kept after they leave the picture,
//! and a line to run a command by its name, as a script would.

use bemu_commands::commands::{self, Arg};

use super::widgets;
use super::window::{Cx, ViewWindow};

#[derive(Default)]
pub(super) struct LogWindow {
    filter: String,
    errors: bool,
    line: String,
    /// The lines run, the last one last, and the one the Up and Down keys brought back.
    past: Vec<String>,
    at: Option<usize>,
    wrong: Option<String>,
}

impl LogWindow {
    /// Run `poke-add &4000 9`: a command, and what it is given.
    fn run(&mut self, cx: &mut Cx) {
        let line = std::mem::take(&mut self.line);
        let line = line.trim();
        self.at = None;
        if line.is_empty() {
            return;
        }
        let (id, arg) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        self.wrong = commands::spec(id).is_none().then(|| format!("{id}: no such command"));
        if self.wrong.is_none() {
            let arg = arg.trim();
            cx.bus.push_with(id, (!arg.is_empty()).then(|| Arg::Text(arg.to_owned())));
        }
        self.past.push(line.to_owned());
    }

    fn command(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let width = ui.available_width().min(600.0);
        let field = ui.add(
            egui::TextEdit::singleline(&mut self.line)
                .hint_text("a command and its argument: poke-add 0x4000 9")
                .font(egui::TextStyle::Monospace)
                .desired_width(width),
        );
        if field.has_focus() {
            let step = ui.input(|i| i32::from(i.key_pressed(egui::Key::ArrowDown)) - i32::from(i.key_pressed(egui::Key::ArrowUp)));
            let last = self.past.len();
            if step != 0 && last > 0 {
                let at = self.at.unwrap_or(last).saturating_add_signed(step as isize).min(last);
                self.line = self.past.get(at).cloned().unwrap_or_default();
                self.at = Some(at);
            }
        }
        if widgets::submitted(&field) {
            self.run(cx);
            field.request_focus();
        }
        if let Some(wrong) = &self.wrong {
            widgets::error(ui, wrong);
            return;
        }
        // the commands that begin so
        let id = self.line.split_whitespace().next().unwrap_or_default();
        if !id.is_empty() {
            let names: Vec<&str> = commands::all()
                .iter()
                .map(|spec| spec.id)
                .filter(|name| name.starts_with(id) && !commands::absent(name))
                .take(6)
                .collect();
            if names != [id] {
                ui.weak(names.join("  "));
            }
        }
    }
}

impl ViewWindow for LogWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let needle = ui
            .horizontal(|ui| {
                ui.checkbox(&mut self.errors, "Errors only");
                widgets::filter_field(ui, &mut self.filter, "words")
            })
            .inner;
        let messages: Vec<_> = cx
            .messages
            .iter()
            .filter(|message| message.error || !self.errors)
            .filter(|message| widgets::matches(&needle, &message.text))
            .collect();
        let space = (ui.available_height() - 60.0).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("messages")
            .max_height(space)
            .min_scrolled_height(space)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if messages.is_empty() {
                    ui.weak("Nothing said yet");
                }
                for message in messages {
                    ui.horizontal_wrapped(|ui| {
                        let at = message.at as u64;
                        let time = format!("{:02}:{:02}:{:02}", at / 3600, at / 60 % 60, at % 60);
                        ui.weak(egui::RichText::new(time).monospace());
                        if message.error {
                            widgets::error(ui, &message.text);
                        } else {
                            ui.label(&message.text);
                        }
                    });
                }
            });
        widgets::rule(ui);
        self.command(ui, cx);
    }
}
