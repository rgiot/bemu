//! The Keyboard shortcuts window: the commands, their chords, and theirs to change.

use bemu_commands::commands::{self, Arg, Chord, CommandSpec, Shortcuts};

use super::widgets::{self, filter_field, matches, nothing_matches};
use super::window::{Cx, ViewWindow};

#[derive(Default)]
pub struct ShortcutsWindow {
    filter: String,
    /// Every command, not only those with a shortcut.
    all: bool,
}

/// Its menus and its name.
fn place(spec: &CommandSpec) -> String {
    let menus = spec.menus().join(" › ");
    if menus.is_empty() {
        spec.aim.to_owned()
    } else {
        format!("{menus} › {}", spec.label())
    }
}

/// `shortcut-set`'s argument.
fn given(id: &str, chords: &[Chord]) -> Arg {
    let chords: Vec<String> = chords.iter().map(Chord::to_string).collect();
    Arg::Text(format!("{id}={}", chords.join(", ")))
}

impl ViewWindow for ShortcutsWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let shortcuts = cx.target.settings().map(|s| s.shortcuts.clone()).unwrap_or_default();
        ui.label(
            "The keys F1 to F10 are the CPC's f1 to f0, left Alt its COPY. The shortcuts have right \
             Alt with them; in a window without the CPC's picture, the function keys and Enter do \
             without. Right Alt alone goes to the menus.",
        );
        if let Some(id) = cx.input.asked_chord {
            self.ask(ui, cx, id, &shortcuts);
            return;
        }
        let mut looked_for = String::new();
        ui.horizontal(|ui| {
            looked_for = filter_field(ui, &mut self.filter, "Filter");
            ui.checkbox(&mut self.all, "Commands without a shortcut");
            let id = name!("shortcuts-reset");
            widgets::command_button(ui, cx.target, cx.bus, id, "Default for all");
        });
        widgets::rule(ui);
        let rows: Vec<(&CommandSpec, String, String)> = commands::all()
            .iter()
            .filter(|spec| !commands::absent(spec.id))
            .map(|spec| {
                let shown: Vec<String> = shortcuts.of(spec.id).iter().map(|c| c.shown(false)).collect();
                (spec, place(spec), shown.join(", "))
            })
            .filter(|(spec, _, chords)| self.all || !chords.is_empty() || shortcuts.is_changed(spec.id))
            .filter(|(spec, place, chords)| {
                [place.as_str(), chords.as_str(), spec.id].iter().any(|text| matches(&looked_for, text))
            })
            .collect();
        if rows.is_empty() {
            nothing_matches(ui);
        }
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(
            ui,
            height,
            rows.len(),
            |ui, range| {
                // (once: a row too wide would widen the next ones)
                let width = ui.available_width();
                for (spec, place, chords) in &rows[range] {
                    ui.horizontal(|ui| {
                        let cell = |ui: &mut egui::Ui, width: f32, text: egui::RichText| {
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, height),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_min_width(width);
                                    ui.add(egui::Label::new(text).truncate())
                                },
                            )
                            .inner
                        };
                        cell(ui, (width - 450.0).max(160.0), place.as_str().into()).on_hover_text(spec.aim);
                        cell(ui, 210.0, egui::RichText::new(chords).monospace());
                        if ui.small_button("Change…").on_hover_text("Press its keys").clicked() {
                            cx.input.asked_chord = Some(spec.id);
                            cx.input.chord = None;
                        }
                        let none = egui::Button::new("None").small();
                        if ui.add_enabled(!chords.is_empty(), none).clicked() {
                            cx.bus.push_with(id!("shortcut-set"), Some(given(spec.id, &[])));
                        }
                        let default = egui::Button::new("Default").small();
                        if ui.add_enabled(shortcuts.is_changed(spec.id), default).clicked() {
                            let arg = Arg::Text(format!("{}=default", spec.id));
                            cx.bus.push_with(id!("shortcut-set"), Some(arg));
                        }
                    });
                }
            },
        );
    }

    fn closed(&mut self, input: &mut super::window::VirtualInput) {
        input.asked_chord = None;
        input.chord = None;
    }
}

impl ShortcutsWindow {
    /// The keys of command `id` are asked: the host gives the chord pressed.
    fn ask(&mut self, ui: &mut egui::Ui, cx: &mut Cx, id: &'static str, shortcuts: &Shortcuts) {
        widgets::rule(ui);
        ui.strong(commands::spec(id).map(place).unwrap_or_default());
        let Some(chord) = cx.input.chord.map(Chord::bindable) else {
            ui.label("Press the keys: right Alt with a function key, a letter or a digit; F11 and F12 without.");
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                cx.input.asked_chord = None;
            }
            return;
        };
        ui.monospace(chord.shown(false));
        let holder = shortcuts.holder(chord).filter(|holder| *holder != id);
        if let Some(spec) = holder.and_then(commands::spec) {
            widgets::warning(ui, format!("It is taken from: {}", place(spec)));
        }
        let own = shortcuts.of(id);
        let mut chords = None;
        ui.horizontal(|ui| {
            if ui.button("Use it").clicked() {
                chords = Some(vec![chord]);
            }
            if !own.is_empty() && ui.button("Add it to the others").clicked() {
                chords = Some(own.iter().copied().chain([chord]).collect());
            }
            if ui.button("Other keys").clicked() {
                cx.input.chord = None;
            }
            if ui.button("Cancel").clicked() {
                cx.input.asked_chord = None;
            }
        });
        if let Some(chords) = chords {
            cx.bus.push_with(id!("shortcut-set"), Some(given(id, &chords)));
            cx.input.asked_chord = None;
        }
    }
}
