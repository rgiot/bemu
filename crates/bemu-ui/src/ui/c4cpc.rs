//! File > C4CPC > Window: the cartridge's DIP switches and reset button, as on its board, and one
//! browser of its card, which opens on the switches' slot.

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
    let mut run = |id: &str, text: String| {
        if let Ok(command) = Command::with_arg(id, Arg::Text(text)) {
            bus.push(command);
        }
    };
    let switches = c4cpc.switches();
    // the folder shown: the slot's, until one goes elsewhere or moves the switches
    let shown = egui::Id::new(("c4cpc shown", c4cpc.card()));
    let slot_folder = |slot: u8| format!("/{SLOTS_FOLDER}/{slot:X}");
    let mut folder = match ui.data(|data| data.get_temp::<(u8, String)>(shown)) {
        Some((of, folder)) if of == switches => folder,
        _ => slot_folder(switches),
    };
    let mut reset = false;
    ui.horizontal(|ui| {
        if let Some(slot) = dip_switches(ui, switches) {
            run("c4cpc-set-switches", format!("{slot:X}"));
        }
        ui.vertical(|ui| {
            ui.strong(slot_folder(switches));
            let start = c4cpc.slots()[usize::from(switches)].as_deref();
            let button = ui
                .add_enabled(start.is_some(), egui::Button::new("RESET"))
                .on_hover_text(format!("Load {} and restart", start.map(file_name).unwrap_or_default()))
                .on_disabled_hover_text("No cartridge at the top of this slot");
            reset = button.clicked();
        });
    });
    ui.separator();
    ui.horizontal(|ui| {
        let up = ui.add_enabled(folder != "/", egui::Button::new("Up"));
        if up.on_hover_text("The folder above").clicked() {
            let above = folder.rfind('/').unwrap_or(0);
            folder.truncate(above.max(1));
        }
        ui.monospace(&folder);
    });
    let entries = entries(ui, c4cpc, &folder);
    let mut enter = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if entries.is_empty() {
            ui.weak("Empty folder");
        }
        let base = if folder == "/" { "" } else { folder.as_str() };
        for entry in entries.iter() {
            let path = format!("{base}/{}", entry.name);
            if entry.folder {
                let line = egui::RichText::new(format!("{}/", entry.name)).strong();
                if ui.selectable_label(false, line).clicked() {
                    enter = Some(path);
                }
            } else if entry.is_cartridge() {
                let loaded = c4cpc.loaded().is_some_and(|file| {
                    file.strip_prefix(c4cpc.card())
                        .is_ok_and(|file| file == std::path::Path::new(&path[1..]))
                });
                let line = ui
                    .selectable_label(loaded, &entry.name)
                    .on_hover_text("Start this cartridge");
                if line.clicked() {
                    run("c4cpc-start", path);
                }
            } else {
                ui.weak(&entry.name);
            }
        }
    });
    if let Some(entered) = enter {
        folder = entered;
    }
    ui.data_mut(|data| data.insert_temp(shown, (switches, folder)));
    if reset {
        bus.push_id("c4cpc-button");
    }
}

/// The red block of four switches, up being ON: the slot asked for when one is clicked.
#[cfg(feature = "ext-c4cpc")]
fn dip_switches(ui: &mut egui::Ui, switches: u8) -> Option<u8> {
    use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense};
    const RED: Color32 = Color32::from_rgb(0xd8, 0x20, 0x30);
    const GROOVE: Color32 = Color32::from_rgb(0x6a, 0x10, 0x18);
    const PITCH: f32 = 26.0;
    let (block, _) = ui.allocate_exact_size(vec2(4.0 * PITCH + 12.0, 72.0), Sense::hover());
    let painter = ui.painter().clone();
    let font = FontId::proportional(12.0);
    painter.rect_filled(block, 4.0, RED);
    painter.text(block.left_top() + vec2(8.0, 3.0), Align2::LEFT_TOP, "ON", font.clone(), Color32::WHITE);
    painter.text(block.right_top() + vec2(-8.0, 3.0), Align2::RIGHT_TOP, "DIP", font.clone(), Color32::WHITE);
    let mut asked = None;
    for bit in 0..4u8 {
        let on = switches & (1 << bit) != 0;
        let x = block.left() + 6.0 + PITCH * (f32::from(bit) + 0.5);
        let groove = Rect::from_center_size(pos2(x, block.top() + 37.0), vec2(14.0, 32.0));
        let half = if on { groove.top() } else { groove.center().y };
        painter.rect_filled(groove, 2.0, GROOVE);
        painter.rect_filled(
            Rect::from_min_size(pos2(groove.left(), half), vec2(14.0, 16.0)).shrink(1.0),
            2.0,
            Color32::WHITE,
        );
        painter.text(pos2(x, block.bottom() - 2.0), Align2::CENTER_BOTTOM, bit + 1, font.clone(), Color32::WHITE);
        let area = Rect::from_center_size(pos2(x, block.center().y), vec2(PITCH, block.height()));
        let switch = ui
            .interact(area, ui.scope_id().with(("switch", bit)), Sense::click())
            .on_hover_text(format!(
                "Switch {} is {}: {} to the slot's number. Read at power on and by RESET.",
                bit + 1,
                if on { "ON" } else { "off" },
                1 << bit
            ));
        switch.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::CheckBox, true, on, format!("Switch {}", bit + 1))
        });
        if switch.clicked() {
            asked = Some(switches ^ (1 << bit));
        }
    }
    asked
}

#[cfg(feature = "ext-c4cpc")]
fn file_name(file: &std::path::Path) -> String {
    file.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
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
