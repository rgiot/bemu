//! The Messages window: what the emulator said and its errors, kept after they leave the picture.

use super::widgets;
use super::window::{Cx, ViewWindow};

#[derive(Default)]
pub(super) struct LogWindow {
    filter: String,
    errors: bool,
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
        egui::ScrollArea::vertical()
            .id_salt("messages")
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
    }
}
