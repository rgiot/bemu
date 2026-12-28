//! Machine > Expansions > Memory and ROMs > X-MEM > Window: the card's switches, and the ROMs in its flash.

use super::window::Cx;

/// The window: the card when it is plugged, a button to plug it otherwise.
pub fn show(ui: &mut egui::Ui, cx: &mut Cx) {
    let (target, bus, _) = cx.parts();
    #[cfg(feature = "ext-xmem")]
    if let Some(card) = target
        .motherboard()
        .expansion_port()
        .and_then(|port| port.device::<bemu_ext_xmem::xmem::XMem>())
    {
        for (id, text) in [
            (name!("xmem-boot-toggle"), "Boot from the X-MEM"),
            (name!("xmem-free-toggle"), "Flash can be written"),
            (name!("xmem-hidden-toggle"), "Hide its ROMs"),
        ] {
            let mut on = bemu_commands::commands::state(id, target).checked;
            if ui.checkbox(&mut on, text).clicked() {
                bus.push_id(id);
            }
        }
        ui.separator();
        roms(ui, card, bus);
        return;
    }
    let _ = target;
    if cfg!(feature = "ext-xmem") {
        if super::widgets::missing(ui, "No X-MEM", Some("Plug it")) {
            bus.push_id(id!("expansion-xmem-toggle"));
        }
    } else {
        super::widgets::missing(ui, "This build has no X-MEM", None);
    }
}

/// The 32 places of the flash, each with a button to choose its ROM and one to erase it.
#[cfg(feature = "ext-xmem")]
fn roms(ui: &mut egui::Ui, card: &bemu_ext_xmem::xmem::XMem, bus: &mut bemu_commands::commands::CommandBus) {
    use bemu_commands::commands::Arg;
    use bemu_ext_xmem::xmem::{BASIC, FIRMWARE, PLACES};
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        super::widgets::table("xmem-roms").num_columns(4).show(ui, |ui| {
            for place in 0..PLACES {
                let rom = card.rom(place);
                let empty = rom.iter().all(|&byte| byte == 0xff);
                ui.monospace(format!("{place:2}"));
                let name = match super::chips::rom_name(rom) {
                    _ if empty => "-".to_owned(),
                    Some(name) => name,
                    None if place == FIRMWARE => "a firmware".to_owned(),
                    None => "a ROM without a name".to_owned(),
                };
                let name = ui.label(name);
                match place {
                    FIRMWARE => {
                        name.on_hover_text("The firmware it boots with; ROM 7 is the machine's own");
                    }
                    BASIC => {
                        name.on_hover_text("The BASIC it boots with");
                    }
                    _ => {}
                }
                if ui.small_button("Load…").on_hover_text("Choose a ROM file for this place").clicked() {
                    bus.push_with(id!("xmem-set-rom"), Some(Arg::Text(format!("{place}="))));
                }
                let erase = ui.add_enabled(!empty, egui::Button::new("Erase").small());
                if erase.clicked() {
                    bus.push_with(id!("xmem-set-rom"), Some(Arg::Text(format!("{place}=none"))));
                }
                ui.end_row();
            }
        });
    });
}
