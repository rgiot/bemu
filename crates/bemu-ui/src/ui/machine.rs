//! The Machine settings window: what the Machine menu holds, a page a subject, each choice seen at
//! once; the ROM of each slot; the keys and the joysticks.

use bemu_commands::commands::{self, Arg, CommandSpec, Kind};

use super::widgets;
use super::window::{Cx, ViewWindow};

/// The pages: a name, and the submenus of Machine it holds.
const PAGES: [(&str, &[&str]); 5] = [
    ("Computer", &["Platform", "ROM language", "Brand", "Speed"]),
    ("Chips and memory", &["CRTC", "Gate Array", "Precision", "Memory expansion", "Disc interface"]),
    ("ROMs", &["ROMs"]),
    ("Cards", &["Expansions"]),
    ("Keyboard and joysticks", &["Keyboard", "Joystick"]),
];

/// The upper ROM slots listed: those a CPC looks at when it starts, and those that hold a ROM.
const SLOTS: u8 = 32;

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct MachineWindow {
    page: usize,
    /// The keys being chosen.
    #[serde(skip)]
    host_key: Option<bemu_core::input::HostKey>,
    #[serde(skip)]
    cpc_key: Option<bemu_input::keyboard::CpcKey>,
}

/// The name a ROM gives itself: the first of its commands' table.
fn rom_name(rom: &[u8]) -> Option<String> {
    let at = usize::from(u16::from_le_bytes([*rom.get(4)?, *rom.get(5)?])).checked_sub(0xc000)?;
    let mut name = String::new();
    for byte in rom.get(at..)?.iter().take(16) {
        let letter = byte & 0x7f;
        if !(0x20..0x7f).contains(&letter) {
            return None;
        }
        name.push(char::from(letter));
        if byte & 0x80 != 0 {
            return Some(name);
        }
    }
    None
}

/// One command of a menu, as a window shows it.
fn control(ui: &mut egui::Ui, cx: &mut Cx, spec: &CommandSpec) {
    match spec.kind {
        Kind::Radio => widgets::command_radio(ui, cx.target, cx.bus, spec.id, spec.label()),
        Kind::Toggle | Kind::StartStop => {
            widgets::command_checkbox(ui, cx.target, cx.bus, spec.id, spec.label())
        }
        _ => widgets::command_button(ui, cx.target, cx.bus, spec.id, spec.label()),
    };
}

/// The commands of Machine > `menu`, those of a submenu under its name.
fn menu(ui: &mut egui::Ui, cx: &mut Cx, menu: &str) {
    let specs = commands::all()
        .iter()
        .filter(|spec| spec.path.len() > 2 && spec.path[..2] == ["Machine", menu] && !commands::absent(spec.id));
    let mut groups: Vec<(&str, Vec<&CommandSpec>)> = Vec::new();
    for spec in specs {
        let name = if spec.path.len() > 3 { spec.path[2] } else { "" };
        match groups.iter_mut().find(|(group, _)| *group == name) {
            Some((_, group)) => group.push(spec),
            None => groups.push((name, vec![spec])),
        }
    }
    ui.strong(menu);
    for (name, specs) in groups {
        if name.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for spec in specs {
                    control(ui, cx, spec);
                }
            });
        } else {
            egui::CollapsingHeader::new(name).id_salt((menu, name)).default_open(specs.len() <= 3).show(ui, |ui| {
                for spec in specs {
                    control(ui, cx, spec);
                }
            });
        }
    }
    ui.add_space(8.0);
}

impl MachineWindow {
    fn roms(ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        let mb = target.motherboard();
        let named = target.settings().map(|settings| &settings.devices.roms);
        let embedded: Vec<_> = bemu_base::roms::upper_roms().collect();
        ui.strong("Slots");
        widgets::table("rom-slots").show(ui, |ui| {
            widgets::table_header(ui, &["Slot", "Name", "ROM", "", ""]);
            for slot in (0..=u8::MAX).filter(|slot| *slot < SLOTS || mb.upper_rom(*slot).is_some()) {
                let rom = mb.upper_rom(slot);
                ui.monospace(slot.to_string());
                ui.monospace(rom.and_then(rom_name).unwrap_or_default());
                match (rom, named.and_then(|named| named.get(&slot))) {
                    (Some(_), Some(file)) => ui.label(file),
                    (Some(_), None) => ui.weak("the machine's own"),
                    (None, _) => ui.weak("empty"),
                };
                ui.menu_button("Load", |ui| {
                    if ui.button("A file…").clicked() {
                        bus.push_with("rom-load", Some(Arg::Text(format!("{slot}="))));
                    }
                    ui.separator();
                    ui.weak("Embedded");
                    for (name, what) in &embedded {
                        if ui.button(*what).on_hover_text(name).clicked() {
                            bus.push_with("rom-load", Some(Arg::Text(format!("{slot}={name}"))));
                        }
                    }
                });
                if rom.is_some() && ui.small_button("Remove").clicked() {
                    bus.push_with("rom-remove", Some(Arg::Number(slot.into())));
                }
                ui.end_row();
            }
        });
    }

    fn keys(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let (target, bus, _) = cx.parts();
        ui.strong("Keys chosen").on_hover_text(widgets::command_hover(ui.ctx(), "keyboard-key-choose"));
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("host-key")
                .selected_text(self.host_key.map_or("Host key".to_owned(), |key| format!("{key:?}")))
                .show_ui(ui, |ui| {
                    for key in bemu_core::input::mapped_host_keys() {
                        ui.selectable_value(&mut self.host_key, Some(key), format!("{key:?}"));
                    }
                });
            ui.label("presses");
            egui::ComboBox::from_id_salt("cpc-key")
                .selected_text(self.cpc_key.map_or("CPC key".to_owned(), |key| format!("{key:?}")))
                .show_ui(ui, |ui| {
                    for key in bemu_input::keyboard::all_keys() {
                        ui.selectable_value(&mut self.cpc_key, Some(*key), format!("{key:?}"));
                    }
                });
            let both = self.host_key.zip(self.cpc_key);
            if ui.add_enabled(both.is_some(), egui::Button::new("Choose")).clicked() {
                if let Some(both) = both {
                    bus.push_with("keyboard-key-choose", Some(Arg::Text(commands::key_choice(&both))));
                }
            }
        });
        let chosen = target.settings().map(|settings| &settings.chosen_keys[..]).unwrap_or_default();
        for (host, cpc) in chosen {
            ui.horizontal(|ui| {
                ui.monospace(format!("{host:?} → {cpc:?}"));
                if ui.small_button("Remove").clicked() {
                    bus.push_with("keyboard-key-choose", Some(Arg::Text(format!("{host:?}=default"))));
                }
            });
        }
        ui.add_space(8.0);
    }
}

impl ViewWindow for MachineWindow {
    fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        self.page = self.page.min(PAGES.len() - 1);
        ui.horizontal_wrapped(|ui| {
            for (index, (name, _)) in PAGES.iter().enumerate() {
                ui.selectable_value(&mut self.page, index, *name);
            }
        });
        widgets::rule(ui);
        let (name, menus) = PAGES[self.page];
        egui::ScrollArea::vertical().id_salt(name).auto_shrink([false, false]).show(ui, |ui| {
            for name in menus {
                menu(ui, cx, name);
            }
            match name {
                "ROMs" => Self::roms(ui, cx),
                "Keyboard and joysticks" => self.keys(ui, cx),
                _ => {}
            }
        });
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
    fn a_rom_says_its_name() {
        let amsdos = bemu_base::roms::load_rom("inner://amsdos").unwrap();
        assert_eq!(rom_name(&amsdos).as_deref(), Some("CPM ROM"));
        assert_eq!(rom_name(&[0xff; 0x4000]), None);
        assert_eq!(rom_name(&[]), None);
    }

    /// Every submenu of Machine is on a page, and every page has its commands.
    #[test]
    fn the_pages_hold_the_machine_menu() {
        let paged: Vec<&str> = PAGES.iter().flat_map(|(_, menus)| menus.iter().copied()).collect();
        for spec in commands::all().iter().filter(|spec| spec.path.len() > 2 && spec.path[0] == "Machine") {
            assert!(paged.contains(&spec.path[1]), "{}: on no page", spec.id);
        }
        for name in paged {
            assert!(commands::all().iter().any(|spec| spec.path.len() > 2 && spec.path[1] == name), "{name}");
        }
    }
}
