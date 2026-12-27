//! The Keys and joysticks window: what each key of the host presses on the CPC, chosen in its row,
//! lit while it is held (press a key to find it); the joysticks and their autofire.

use bemu_commands::commands::{self, Arg};
use bemu_core::input::{default_key, mapped_host_keys, HostKey};
use bemu_input::keyboard::{all_keys, CpcKey};

use super::window::{Cx, ViewWindow};
use super::{theme, widgets};

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct KeysWindow {
    filter: String,
    /// The chosen ones alone.
    chosen: bool,
    /// The CPC keys held when last drawn: a row is scrolled to when its key goes down.
    #[serde(skip)]
    held: Vec<CpcKey>,
}

impl KeysWindow {
    fn row(&self, ui: &mut egui::Ui, cx: &mut Cx, host: HostKey, default: Option<CpcKey>, chosen: Option<CpcKey>) {
        let presses = chosen.or(default);
        let held = presses.filter(|key| cx.target.motherboard().keyboard().is_pressed(*key));
        let name = egui::RichText::new(format!("{host:?}")).monospace();
        let label = match held {
            Some(_) => ui.colored_label(theme::active(ui.visuals()), name.strong()),
            None => ui.label(name),
        };
        if held.is_some_and(|key| !self.held.contains(&key)) {
            label.scroll_to_me(Some(egui::Align::Center));
        }
        match default {
            Some(key) => ui.monospace(format!("{key:?}")),
            None => ui.weak("nothing"),
        };
        let text = presses.map_or("nothing".to_owned(), |key| format!("{key:?}"));
        let text = if chosen.is_some() { egui::RichText::new(text).strong() } else { egui::RichText::new(text) };
        egui::ComboBox::from_id_salt(("cpc-key", format!("{host:?}"))).selected_text(text).show_ui(ui, |ui| {
            for key in all_keys() {
                if ui.selectable_label(presses == Some(*key), format!("{key:?}")).clicked() {
                    cx.bus.push_with(id!("keyboard-key-choose"), Some(Arg::Text(commands::key_choice(&(host, *key)))));
                }
            }
        });
        if chosen.is_some() && ui.small_button("Default").on_hover_text("As the mapping has it").clicked() {
            cx.bus.push_with(id!("keyboard-key-choose"), Some(Arg::Text(format!("{host:?}=default"))));
        }
        ui.end_row();
    }
}

/// A joystick a line: what gives its state, its autofire; then what both have.
fn joysticks(ui: &mut egui::Ui, cx: &mut Cx) {
    for (name, sources, autofire) in [
        ("Joystick 1", [name!("joystick-1-none"), name!("joystick-1-host"), name!("joystick-1-simulated")], name!("joystick-1-autofire-toggle")),
        ("Joystick 2", [name!("joystick-2-none"), name!("joystick-2-host"), name!("joystick-2-simulated")], name!("joystick-2-autofire-toggle")),
    ] {
        ui.horizontal_wrapped(|ui| {
            ui.strong(name);
            for (id, label) in sources.into_iter().zip(["None", "Host", "Simulated"]) {
                widgets::command_radio(ui, cx.target, cx.bus, id, label);
            }
            ui.separator();
            widgets::command_checkbox(ui, cx.target, cx.bus, autofire, "Autofire");
        });
    }
    ui.horizontal_wrapped(|ui| {
        widgets::command_checkbox(ui, cx.target, cx.bus, name!("joystick-amx-mouse-toggle"), "AMX mouse");
        widgets::command_checkbox(ui, cx.target, cx.bus, name!("joystick-gunstick-toggle"), "Gunstick");
        ui.separator();
        widgets::command_button(ui, cx.target, cx.bus, name!("joystick-autofire-set-rate"), "Autofire rate…");
        widgets::command_button(ui, cx.target, cx.bus, name!("joystick-simulated-window"), "Simulated joystick");
        widgets::command_button(ui, cx.target, cx.bus, name!("keyboard-view"), "Keyboard");
    });
}

impl ViewWindow for KeysWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        joysticks(ui, cx);
        widgets::rule(ui);
        ui.horizontal_wrapped(|ui| {
            for (id, label) in [(name!("keyboard-mapping-symbolic"), "Symbolic"), (name!("keyboard-mapping-positional"), "Positional")] {
                widgets::command_radio(ui, cx.target, cx.bus, id, label);
            }
            ui.separator();
            ui.checkbox(&mut self.chosen, "Chosen only");
            widgets::command_button(ui, cx.target, cx.bus, name!("keyboard-keys-reset"), "Forget the keys chosen");
        });
        let needle = widgets::filter_field(ui, &mut self.filter, "a key");
        let Some(settings) = cx.target.settings() else {
            return;
        };
        let rows: Vec<_> = mapped_host_keys()
            .into_iter()
            .map(|host| {
                let chosen = settings.chosen_keys.iter().find(|(key, _)| *key == host).map(|(_, cpc)| *cpc);
                (host, default_key(settings.keyboard, host), chosen)
            })
            .filter(|(host, default, chosen)| {
                (chosen.is_some() || !self.chosen)
                    && widgets::matches(&needle, &format!("{host:?} {default:?} {chosen:?}"))
            })
            .collect();
        if rows.is_empty() {
            if self.chosen && needle.is_empty() {
                ui.weak("No key chosen: each presses what the mapping says");
            } else {
                widgets::nothing_matches(ui);
            }
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            widgets::table("host-keys").num_columns(4).show(ui, |ui| {
                widgets::table_header(ui, &["Host key", "Mapping", "Presses", ""]);
                for (host, default, chosen) in rows {
                    self.row(ui, cx, host, default, chosen);
                }
            });
        });
        let keyboard = cx.target.motherboard().keyboard();
        self.held = all_keys().iter().copied().filter(|key| keyboard.is_pressed(*key)).collect();
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    fn load(&mut self, saved: &serde_json::Value) {
        if let Ok(saved) = serde::Deserialize::deserialize(saved) {
            *self = saved;
        }
    }
}
