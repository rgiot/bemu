//! File > PicoGX > Window: the cartridge's menu, and a browser of its card.

use bemu_commands::commands::CommandBus;
use bemu_core::motherboard::Motherboard;

/// The window: the cartridge when it is in the slot, a button to put it in otherwise.
pub fn show(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    #[cfg(feature = "ext-picogx")]
    if let Some(picogx) = mb.cartridge_device::<bemu_ext_picogx::picogx::PicoGx>() {
        cartridge_ui(ui, picogx, bus);
        return;
    }
    #[cfg(not(feature = "ext-picogx"))]
    let _ = mb;
    if cfg!(feature = "ext-picogx") {
        ui.weak("No PicoGX in the cartridge slot.");
        if ui
            .button("Put it in")
            .on_hover_text(
                "With the micro SD card it had, or else a folder to choose; the machine becomes a CPC+ and restarts",
            )
            .clicked()
        {
            bus.push_id(id!("expansion-picogx-toggle"));
        }
    } else {
        ui.weak("This build has no PicoGX.");
    }
}

#[cfg(feature = "ext-picogx")]
fn cartridge_ui(ui: &mut egui::Ui, picogx: &bemu_ext_picogx::picogx::PicoGx, bus: &mut CommandBus) {
    use super::card_browser::Browser;
    use bemu_commands::commands::{Arg, Command};
    let started = picogx.last().filter(|_| !picogx.in_menu());
    ui.horizontal(|ui| {
        let menu = ui
            .button("Menu")
            .on_hover_text("Restart in the menu of its firmware, a .uf2 file at the top of the card");
        if menu.clicked() {
            bus.push_id(id!("picogx-menu"));
        }
        match started.and_then(|file| file.file_name()) {
            _ if picogx.in_menu() => ui.weak("In its menu"),
            Some(name) => ui.strong(name.to_string_lossy()),
            None if !picogx.has_menu() => ui.weak("No menu: its firmware (.uf2) is not on the card"),
            None => ui.weak("Choose a cartridge"),
        };
    });
    ui.separator();
    let browser = Browser {
        card: picogx.card(),
        list: &|folder| bemu_media::card_folder::list(&bemu_media::card_folder::path_of(picogx.card(), folder)),
        home: "/".to_owned(),
        started,
        cartridges: bemu_ext_picogx::picogx::CARTRIDGES,
        does: "Start this cartridge",
    };
    if let Some(cartridge) = browser.show(ui) {
        if let Ok(command) = Command::with_arg(id!("picogx-start"), Arg::Text(cartridge)) {
            bus.push(command);
        }
    }
}
