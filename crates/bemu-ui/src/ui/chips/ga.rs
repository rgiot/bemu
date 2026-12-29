//! The Gate Array window: its mode, its inks, its state.

use super::*;

/// The Gate Array: its mode (changed with a command), its pens (each opens the 27 inks), its
/// registers. A CPC+ has the ASIC's instead: [`asic`].
pub fn gate_array(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    ga_mode(ui, mb, bus);
    ga_inks(ui, mb, bus);
    ga_state(ui, mb);
}

/// The chip and the screen mode, a button per mode (`ga-set-mode`, from the next line).
pub(super) fn ga_mode(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    ui.horizontal(|ui| {
        ui.label(format!(
            "{}: mode",
            match (mb.ga_plus(), mb.gate_array_type()) {
                (Some(_), _) => "ASIC",
                (None, bemu_chips::ga::GateArrayType::Ga40010) => "40010",
                _ => "40007/40008",
            }
        ));
        let active = mb.ga_mode();
        for wanted in 0..4u8 {
            if ui
                .selectable_label(active == wanted, wanted.to_string())
                .on_hover_text(format!("Mode {wanted} from the next line"))
                .clicked()
                && active != wanted
            {
                bus.push_with(id!("ga-set-mode"), Some(Arg::Text(wanted.to_string())));
            }
        }
        if mb.ga_next_mode() != active {
            ui.weak(format!("(next line: mode {})", mb.ga_next_mode()));
        }
    });
}

/// The 16 pens and the border, each a swatch that opens the 27 inks (`ga-set-ink`).
fn ga_inks(ui: &mut egui::Ui, mb: &Motherboard, bus: &mut CommandBus) {
    use crate::ui::widgets::{ink_picker, Picked};
    let palette = mb.ga_inks();
    let pen = mb.ga_selected_pen();
    let values: Vec<u32> = palette.iter().map(|ink| u32::from(ink.number())).collect();
    let heat = crate::ui::heat::watch(ui, "ga-inks", 0, mb, &values);
    ui.weak("A click on a pen gives it another ink, until the program writes it again")
        .on_hover_text("The firmware sends its own inks again at each flash period: a change lasts under BASIC only while the firmware is stopped");
    egui::Grid::new("ga-inks")
        .spacing([4.0, 6.0])
        .show(ui, |ui| {
            for (index, ink) in palette.iter().enumerate() {
                ui.vertical_centered(|ui| {
                    let label = if index == 16 {
                        "B".to_owned()
                    } else {
                        index.to_string()
                    };
                    // the pen number lit when its ink changed lately
                    ui.label(crate::ui::heat::text(
                        ui.visuals(),
                        egui::RichText::new(label).small(),
                        heat.heat(index),
                    ));
                    let tooltip = format!(
                        "{}: ink {} (hardware 0x{:02X})",
                        if index == 16 { "border".to_owned() } else { format!("pen {index}") },
                        ink.number(),
                        ink.hardware_number()
                    );
                    let id = ui.make_persistent_id(("ga-pen", index));
                    if let Some(Picked::Ink(new)) = ink_picker(
                        ui,
                        id,
                        ink.number(),
                        usize::from(pen) == index,
                        false,
                        &tooltip,
                    ) {
                        let pen = if index == 16 {
                            "B".to_owned()
                        } else {
                            index.to_string()
                        };
                        bus.push_with(id!("ga-set-ink"), Some(Arg::Text(format!("{pen} {new}"))));
                    }
                });
                if index == 8 {
                    ui.end_row();
                }
            }
        });
}

/// The selected pen, RMR decoded, the upper ROM, the interrupt counter.
pub(super) fn ga_state(ui: &mut egui::Ui, mb: &Motherboard) {
    let pen = mb.ga_selected_pen();
    let rmr = mb.ga_rmr();
    crate::ui::widgets::kv_grid(
        ui,
        "ga-state",
        [
            ("Selected pen", if pen == 16 { "border".to_owned() } else { pen.to_string() }),
            ("RMR", format!(
                "0x{rmr:02X}: mode {}, lower ROM {}, upper ROM {}",
                rmr & 3,
                crate::ui::widgets::fmt::on_off(rmr & 4 == 0),
                crate::ui::widgets::fmt::on_off(rmr & 8 == 0),
            )),
            ("Upper ROM", format!("{}", mb.upper_rom_number())),
            ("Interrupt counter (R52)", format!("{} / 52", mb.ga_r52())),
        ],
    );
}
