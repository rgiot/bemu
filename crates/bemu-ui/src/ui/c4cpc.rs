//! File > C4CPC > Window: the cartridge's DIP switches and reset button, as on its board, and one
//! browser of its card, which opens on the switches' slot.

use bemu_commands::commands::CommandBus;
use bemu_core::motherboard::Motherboard;
#[cfg(feature = "ext-c4cpc")]
use super::card_browser::Browser;
#[cfg(feature = "ext-c4cpc")]
use bemu_ext_c4cpc::c4cpc::{C4Cpc, CARTRIDGES, SLOTS_FOLDER};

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
            bus.push_id(id!("expansion-c4cpc-toggle"));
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
    let slot_folder = |slot: u8| format!("/{SLOTS_FOLDER}/{slot:X}");
    let mut reset = false;
    ui.horizontal(|ui| {
        if let Some(slot) = dip_switches(ui, switches) {
            run(name!("c4cpc-set-switches"), format!("{slot:X}"));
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
    let browser = Browser {
        card: c4cpc.card(),
        list: &|folder| bemu_media::card_folder::list(&bemu_media::card_folder::path_of(c4cpc.card(), folder)),
        home: slot_folder(switches),
        started: c4cpc.loaded(),
        cartridges: CARTRIDGES,
        does: "Start this cartridge",
    };
    if let Some(cartridge) = browser.show(ui) {
        run(name!("c4cpc-start"), cartridge);
    }
    if reset {
        bus.push_id(id!("c4cpc-button"));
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
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, format!("Switch {}", bit + 1))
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
