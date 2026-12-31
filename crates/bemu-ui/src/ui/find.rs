//! The Find and blocks window: bytes or a text searched in the memory, looked at through a paging
//! (see [`super::paging`]), each place a click from the Memory and Disassembly windows; and the block
//! the Debug > Memory block commands work on.

use bemu_commands::commands::{Arg, View};
use bemu_commands::memory_search::{Options, Pattern};

use super::code_views::Link;
use super::widgets::{self, fmt};
use super::window::{Cx, ViewWindow};

/// The places shown at most.
const MOST: usize = 1000;

/// The bytes shown from each place.
const SHOWN: u16 = 16;

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct FindWindow {
    pattern: String,
    options: Options,
    paging: super::paging::Paging,
    start: String,
    end: String,
    fill: String,
    to: String,
    /// The pattern was given with the window: searched at its next frame.
    #[serde(skip)]
    asked: bool,
    /// What was found, for the pattern as it was.
    #[serde(skip)]
    found: Option<Result<Vec<u16>, String>>,
}

impl FindWindow {
    fn find(&mut self, mb: &bemu_core::motherboard::Motherboard) {
        self.found = Some(Pattern::parse(&self.pattern).map(|pattern| {
            let memory: Vec<u8> = (0..=0xffff).map(|at| self.paging.read(mb, at)).collect();
            pattern.find(&memory, self.options, MOST).into_iter().map(|at| at as u16).collect()
        }));
    }

    fn search(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let mb = cx.target.motherboard();
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.pattern)
                    .hint_text("3E ?? CD 0xBB5A \"text\"")
                    .desired_width(280.0),
            );
            let go = widgets::submitted(&field);
            field.on_hover_text(
                "Bytes in hexadecimal, ?? for any byte, a word after & (its low byte first), a text \
                 between quotes",
            );
            if ui.button("Find").clicked() || go || std::mem::take(&mut self.asked) {
                self.find(mb);
            }
            ui.checkbox(&mut self.options.any_case, "Any case");
            ui.checkbox(&mut self.options.any_bit7, "Ignore bit 7")
                .on_hover_text("In a text: bit 7 marks the last character of a name in many tables");
        });
        egui::CollapsingHeader::new("Paging")
            .id_salt("find-paging")
            .show(ui, |ui| super::paging::show(ui, "find", mb, &mut self.paging));
        let found = match &self.found {
            None => return,
            Some(Err(why)) => {
                widgets::error(ui, why);
                return;
            }
            Some(Ok(found)) => found,
        };
        let more = if found.len() == MOST { " (the first ones)" } else { "" };
        ui.weak(format!("{}{more}", fmt::plural(found.len(), "place")));
        let symbols = cx.target.debugger().map(|debugger| debugger.symbols());
        let height = ui.text_style_height(&egui::TextStyle::Body).max(ui.spacing().interact_size.y);
        let space = (ui.available_height() - 110.0).max(120.0);
        egui::ScrollArea::vertical()
            .id_salt("find-places")
            .max_height(space)
            .auto_shrink([false, true])
            .show_rows(ui, height, found.len(), |ui, rows| {
                for at in &found[rows] {
                    ui.horizontal(|ui| {
                        let bytes: Vec<u8> =
                            (0..SHOWN).map(|i| self.paging.read(mb, at.wrapping_add(i))).collect();
                        let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
                        let text: String = bytes
                            .iter()
                            .map(|b| b & 0x7f)
                            .map(|b| if (0x20..0x7f).contains(&b) { char::from(b) } else { '.' })
                            .collect();
                        let place = ui.link(egui::RichText::new(fmt::address(*at)).monospace());
                        if place.on_hover_text("Show it in the Memory window").clicked() {
                            cx.links.push(Link { view: View::Memory, address: *at, new: false });
                        }
                        ui.monospace(format!("{}  {text}", hex.join(" ")));
                        if ui.small_button("Disassemble").clicked() {
                            cx.links.push(Link { view: View::Disassembly, address: *at, new: false });
                        }
                        if ui
                            .small_button("Block")
                            .on_hover_text("The block starts here")
                            .clicked()
                        {
                            self.start = fmt::address(*at);
                        }
                        if let Some(name) = symbols.and_then(|symbols| symbols.describe(*at)) {
                            super::counters::countable(ui.weak(name), cx.target, cx.bus, || {
                                vec![*at]
                            });
                        }
                    });
                }
            });
    }

    fn block(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        let Some(block) = target.settings().map(|settings| settings.block) else {
            return;
        };
        let symbols = target.debugger().map(|debugger| debugger.symbols());
        let why = "Not an address: 0x4000, 16384 or a symbol";
        ui.horizontal(|ui| {
            ui.strong(format!("Block {block}"));
            ui.weak(fmt::plural(block.len(), "byte"));
            let (_, start) =
                widgets::address_field(ui, &mut self.start, "start", 70.0, symbols, why);
            let (field, end) = widgets::address_field(ui, &mut self.end, "end", 70.0, symbols, why);
            let set = widgets::submitted(&field);
            let bounds = start.zip(end).filter(|(start, end)| start <= end);
            if ui.add_enabled(bounds.is_some(), egui::Button::new("Set")).clicked() || set {
                if let Some((start, end)) = bounds {
                    bus.push_with(id!("memory-block-set"), Some(Arg::Text(format!("{start} {end}"))));
                }
            }
            widgets::command_button(ui, target, bus, name!("memory-block-load"), "Load…");
            widgets::command_button(ui, target, bus, name!("memory-block-save"), "Save…");
            widgets::command_button(ui, target, bus, name!("memory-block-disassemble"), "Save as source…");
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.fill).hint_text("00").desired_width(90.0));
            let fill = Pattern::parse(&self.fill).is_ok_and(|pattern| pattern.bytes().is_some());
            if ui
                .add_enabled(fill, egui::Button::new("Fill"))
                .on_hover_text(widgets::command_hover(ui.ctx(), name!("memory-block-fill")))
                .clicked()
            {
                bus.push_with(id!("memory-block-fill"), Some(Arg::Text(self.fill.clone())));
            }
            ui.separator();
            let (_, to) = widgets::address_field(ui, &mut self.to, "address", 70.0, symbols, why);
            for (id, label) in [(name!("memory-block-copy"), "Copy there"), (name!("memory-block-compare"), "Compare with")] {
                if ui
                    .add_enabled(to.is_some(), egui::Button::new(label))
                    .on_hover_text(widgets::command_hover(ui.ctx(), id))
                    .clicked()
                {
                    bus.push_with(id, to.map(|to| Arg::Number(to.into())));
                }
            }
        });
    }
}

impl ViewWindow for FindWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        self.block(ui, cx);
        widgets::rule(ui);
        self.search(ui, cx);
    }

    fn go_to(&mut self, text: String) {
        self.pattern = text;
        self.asked = true;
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

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn the_places_are_those_of_the_paging_chosen() {
        let mut mb = bemu_core::motherboard::Motherboard::default();
        for (at, byte) in (0x4000..).zip([0x3e, 0x12, 0xcd]) {
            mb.write_byte(at, byte);
        }
        let mut window = FindWindow { pattern: "3E 12 CD".into(), ..Default::default() };
        window.find(&mb);
        assert_eq!(window.found, Some(Ok(vec![0x4000])));
        window.pattern = "zz".into();
        window.find(&mb);
        assert!(matches!(window.found, Some(Err(_))));
    }
}
