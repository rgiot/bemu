//! The Pokes window: the cheats, held or not, and the finder of the byte to change: each pass keeps
//! the bytes that did what the lives, the energy or the score did.

use bemu_commands::commands::{Arg, View};
use bemu_commands::pokes::{self, Finder, Pass};

use super::code_views::Link;
use super::widgets::{self, fmt};
use super::window::{Cx, ViewWindow};

/// The candidates listed.
const MOST: usize = 500;

#[derive(Default)]
pub(super) struct PokesWindow {
    add: String,
    finder: Option<Finder>,
    /// The value looked for, the change looked for, and the value a candidate is held at.
    value: String,
    by: String,
    hold: String,
}

impl PokesWindow {
    fn list(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.add).hint_text("0x4000 9 Lives").desired_width(180.0),
            );
            let enter = widgets::submitted(&field);
            field.on_hover_text(widgets::command_hover(ui.ctx(), name!("poke-add")));
            if ui.button("Add").clicked() || enter {
                bus.push_with(id!("poke-add"), Some(Arg::Text(std::mem::take(&mut self.add))));
            }
            widgets::command_button(ui, target, bus, name!("pokes-load"), "Load…");
            widgets::command_button(ui, target, bus, name!("pokes-save"), "Save…");
            widgets::command_button(ui, target, bus, name!("pokes-clear"), "Remove all");
        });
        let list = target.settings().map(|settings| &settings.pokes[..]).unwrap_or_default();
        if list.is_empty() {
            ui.weak("No poke: add one, load a .pok file, or find the byte below");
            return;
        }
        let height = (ui.available_height() * 0.45).max(100.0);
        egui::ScrollArea::vertical().id_salt("pokes").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            widgets::table("pokes").show(ui, |ui| {
                widgets::table_header(ui, &["Held", "Name", "Bytes", ""]);
                for (index, poke) in list.iter().enumerate() {
                    let number = Arg::Number(index as i64 + 1);
                    let mut held = poke.held;
                    if ui
                        .checkbox(&mut held, "")
                        .on_hover_text("Written again whenever the program changes it; what was there comes back when it is not")
                        .changed()
                    {
                        bus.push_with(id!("poke-toggle"), Some(number.clone()));
                    }
                    ui.label(&poke.name);
                    let bytes: Vec<String> =
                        poke.bytes.iter().map(|(at, value)| format!("{}=0x{value:02X}", pokes::show(*at))).collect();
                    let shown = match &bytes[..] {
                        [first, _, ..] => format!("{first} and {} more", bytes.len() - 1),
                        _ => bytes.concat(),
                    };
                    ui.monospace(shown).on_hover_text(bytes.join("\n"));
                    if ui.small_button("Remove").clicked() {
                        bus.push_with(id!("poke-remove"), Some(number));
                    }
                    ui.end_row();
                }
            });
        });
    }

    fn find(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let mb = cx.target.motherboard();
        ui.horizontal(|ui| {
            ui.strong("Find the byte");
            let label = if self.finder.is_some() { "Start again" } else { "Start" };
            if ui.button(label).on_hover_text("Every byte of the RAM is a candidate").clicked() {
                self.finder = Some(Finder::new(mb));
            }
        });
        let Some(finder) = &mut self.finder else {
            ui.weak("Start, play until the number of lives changes, then keep the bytes that changed as it did");
            return;
        };
        let mut pass = None;
        ui.horizontal(|ui| {
            for (label, kind, help) in [
                ("Changed", Pass::Changed, "since the pass before"),
                ("The same", Pass::Same, "as at the pass before"),
                ("Less", Pass::Less, "than at the pass before"),
                ("More", Pass::Greater, "than at the pass before"),
            ] {
                if ui.button(label).on_hover_text(help).clicked() {
                    pass = Some(kind);
                }
            }
        });
        ui.horizontal(|ui| {
            let (field, value) = widgets::number_field(ui, &mut self.value, "3", 50.0, 10, "Not a byte");
            let value = value.and_then(|value| u8::try_from(value).ok());
            let enter = widgets::submitted(&field);
            if ui.add_enabled(value.is_some(), egui::Button::new("Is this value")).clicked() || enter {
                pass = value.map(Pass::Equal).or(pass);
            }
            ui.separator();
            let field = ui.add(egui::TextEdit::singleline(&mut self.by).hint_text("-1").desired_width(50.0));
            let typed = self.by.trim();
            let (less, number) = typed.strip_prefix('-').map_or((false, typed), |number| (true, number));
            let number = bemu_base::numbers::parse(number.trim_start_matches('+'));
            let by = number.and_then(|by| i16::try_from(if less { -i64::from(by) } else { by.into() }).ok());
            let enter = widgets::submitted(&field);
            if ui.add_enabled(by.is_some(), egui::Button::new("Changed by")).clicked() || enter {
                pass = by.map(Pass::By).or(pass);
            }
        });
        if let Some(pass) = pass {
            finder.pass(pass, mb);
        }
        let candidates = finder.candidates();
        ui.horizontal(|ui| {
            ui.weak(fmt::plural(candidates.len(), "candidate"));
            ui.label("Hold at");
            widgets::number_field(ui, &mut self.hold, "as it is", 60.0, 10, "Not a byte");
        });
        let hold = widgets::parse_number(&self.hold, 10).and_then(|value| u8::try_from(value).ok());
        let shown = &candidates[..candidates.len().min(MOST)];
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().id_salt("candidates").auto_shrink([false, false]).show_rows(
            ui,
            height,
            shown.len(),
            |ui, rows| {
                for at in &shown[rows] {
                    ui.horizontal(|ui| {
                        let now = pokes::read(mb, *at).unwrap_or(0);
                        ui.monospace(format!("{:<8}", pokes::show(*at)));
                        ui.monospace(format!("{:<10}", fmt::value(now)));
                        ui.weak(format!("was {}", finder.seen(*at)));
                        if ui.small_button("Hold").on_hover_text("Add it to the pokes, held").clicked() {
                            let text = format!("{} {}", pokes::show(*at), hold.unwrap_or(now));
                            cx.bus.push_with(id!("poke-add"), Some(Arg::Text(text)));
                        }
                        if let Ok(address) = u16::try_from(*at) {
                            if ui.small_button("Memory").clicked() {
                                cx.links.push(Link { view: View::Memory, address, new: false });
                            }
                        }
                    });
                }
            },
        );
        if candidates.len() > MOST {
            ui.weak(format!("{} more", candidates.len() - MOST));
        }
    }
}

impl ViewWindow for PokesWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        self.list(ui, cx);
        widgets::rule(ui);
        self.find(ui, cx);
    }
}
