//! File > C4CPC > Window: the cartridge as one holds it, its card, its four switches and its
//! reset button, and the folders and files of its
//! sixteen slots.

use bemu_commands::commands::CommandBus;
use bemu_core::motherboard::Motherboard;
#[cfg(feature = "ext-c4cpc")]
use bemu_ext_c4cpc::c4cpc::{C4Cpc, Entry, SLOTS_FOLDER};

/// The window: the cartridge when it is in the slot, a button to put it in otherwise.
pub fn show(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    #[cfg(feature = "ext-c4cpc")]
    if let Some(c4cpc) = mb.cartridge_device::<C4Cpc>() {
        cartridge_ui(ui, c4cpc, bus);
        return;
    }
    #[cfg(not(feature = "ext-c4cpc"))]
    let _ = mb;
    if cfg!(feature = "ext-c4cpc") {
        ui.weak("No C4CPC in the cartridge slot.");
        if ui
            .button("Put it in")
            .on_hover_text(
                "With the micro SD card it had, or else a folder to choose; the machine becomes a CPC+ and restarts",
            )
            .clicked()
        {
            bus.push_id("expansion-c4cpc-toggle");
        }
    } else {
        ui.weak("This build has no C4CPC.");
    }
}

#[cfg(feature = "ext-c4cpc")]
fn cartridge_ui(ui: &mut egui::Ui, c4cpc: &C4Cpc, bus: &mut CommandBus) {
    use bemu_commands::commands::{Arg, Command};
    let name = |file: &std::path::Path| {
        file.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    // the slot asked for, the cartridge to start
    let (mut wanted, mut start) = (None, None);
    let switches = c4cpc.switches();
    ui.horizontal(|ui| {
        ui.label("Switches");
        for bit in 0..4u8 {
            let mut on = switches & (1 << bit) != 0;
            let switch = ui
                .checkbox(&mut on, format!("{}", bit + 1))
                .on_hover_text(format!("Switch {}: {} to the slot's number", bit + 1, 1 << bit));
            if switch.changed() {
                wanted = Some(switches ^ (1 << bit));
            }
        }
        ui.strong(format!("slot {switches:X}"));
    });
    ui.weak("Read at power on and by the reset button, as on the cartridge.");
    ui.horizontal(|ui| {
        ui.label("In its memory");
        match c4cpc.loaded() {
            Some(file) => ui.monospace(name(file)),
            None => ui.weak("nothing"),
        };
    });
    ui.horizontal(|ui| {
        let filled = c4cpc.slots()[usize::from(switches)].is_some();
        let button = ui
            .add_enabled(filled, egui::Button::new("RESET").min_size(egui::vec2(72.0, 32.0)))
            .on_hover_text("Its reset button: load the slot of the switches, the machine starts again")
            .on_disabled_hover_text("Nothing to start at the top of the slot of the switches");
        if button.clicked() {
            bus.push_id("c4cpc-button");
        }
        if ui.button("Another card…").clicked() {
            bus.push_id("c4cpc-select-folder");
        }
        if ui.button("Take it out").clicked() {
            bus.push_id("c4cpc-remove");
        }
    });
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("Card");
        ui.monospace(name(c4cpc.card())).on_hover_text(c4cpc.card().display().to_string());
    });
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        // the slots: their folders and files, and what the switches would start
        for (slot, file) in c4cpc.slots().iter().enumerate() {
            let slot = slot as u8;
            let folder = format!("/{SLOTS_FOLDER}/{slot:X}");
            let entries = entries(ui, c4cpc, &folder);
            if entries.is_empty() {
                continue;
            }
            let title = match file {
                Some(file) => format!("Slot {slot:X}: {}", name(file)),
                None => format!("Slot {slot:X}"),
            };
            let title = match slot == switches {
                true => egui::RichText::new(title).strong(),
                false => egui::RichText::new(title),
            };
            egui::CollapsingHeader::new(title)
                .id_salt(&folder)
                .default_open(slot == switches)
                .show(ui, |ui| {
                    if slot != switches && ui.small_button("Set the switches on it").clicked() {
                        wanted = Some(slot);
                    }
                    folder_ui(ui, c4cpc, &folder, &entries, &mut start);
                });
        }
        let rest = entries(ui, c4cpc, "/");
        let rest: Vec<Entry> = rest.iter().filter(|entry| entry.name != SLOTS_FOLDER).cloned().collect();
        if !rest.is_empty() {
            ui.separator();
            folder_ui(ui, c4cpc, "", &rest, &mut start);
        }
    });
    let slot = wanted.map(|slot: u8| ("c4cpc-set-switches", format!("{slot:X}")));
    for (id, text) in slot.into_iter().chain(start.map(|file| ("c4cpc-start", file))) {
        if let Ok(command) = Command::with_arg(id, Arg::Text(text)) {
            bus.push(command);
        }
    }
}

/// The folders of `folder` (from the card's root), each opening on its own, then its cartridges:
/// a click on one is told in `start`.
#[cfg(feature = "ext-c4cpc")]
fn folder_ui(ui: &mut egui::Ui, c4cpc: &C4Cpc, folder: &str, held: &[Entry], start: &mut Option<String>) {
    for entry in held {
        let path = format!("{folder}/{}", entry.name);
        if entry.folder {
            egui::CollapsingHeader::new(format!("{}/", entry.name)).id_salt(&path).show(ui, |ui| {
                let inside = entries(ui, c4cpc, &path);
                if inside.is_empty() {
                    ui.weak("no cartridge");
                }
                folder_ui(ui, c4cpc, &path, &inside, start);
            });
        } else {
            let loaded = c4cpc.loaded().is_some_and(|file| {
                file.strip_prefix(c4cpc.card()).is_ok_and(|file| file == std::path::Path::new(&path[1..]))
            });
            let file = ui
                .selectable_label(loaded, &entry.name)
                .on_hover_text("Start this cartridge: the machine restarts on it");
            if file.clicked() {
                *start = Some(path);
            }
        }
    }
}

/// What a folder of the card holds, read again from the host every two seconds only.
#[cfg(feature = "ext-c4cpc")]
fn entries(ui: &egui::Ui, c4cpc: &C4Cpc, folder: &str) -> std::sync::Arc<Vec<Entry>> {
    type Read = (f64, std::sync::Arc<Vec<Entry>>);
    let id = egui::Id::new(("c4cpc", c4cpc.card(), folder));
    let now = ui.input(|input| input.time);
    if let Some((at, entries)) = ui.data(|data| data.get_temp::<Read>(id)) {
        if now - at < 2.0 {
            return entries;
        }
    }
    let entries = std::sync::Arc::new(c4cpc.folder(folder));
    ui.data_mut(|data| data.insert_temp(id, (now, entries.clone())));
    entries
}
