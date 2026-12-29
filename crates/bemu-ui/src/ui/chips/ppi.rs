//! The PPI window: its ports decoded and the keyboard matrix.

use super::*;

/// The PPI: its ports decoded and the keyboard matrix.
pub fn ppi(ui: &mut egui::Ui, mb: &Motherboard) {
    let ppi = mb.ppi();
    let b = ppi.get_data_b_from_pins();
    let c = ppi.get_data_c_from_pins();
    let psg_function = match c >> 6 {
        0 => "inactive",
        1 => "read",
        2 => "write",
        _ => "select register",
    };
    // (a pane has the width it has: the long lines fold)
    ui.scope(|ui| {
        if crate::ui::widgets::in_pane(ui) {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        }
        crate::ui::widgets::kv_grid(
            ui,
            "ppi-ports",
            [
                ("Control", format!(
                    "0x{:02X} (port A {})",
                    ppi.control_word(),
                    if ppi.port_a_is_output() {
                        "output"
                    } else {
                        "input"
                    }
                )),
                ("Port A", format!("0x{:02X}", ppi.port_a_latch())),
                ("Port B", format!(
                    "0x{b:02X}: VSYNC {}, brand {:?}, {} Hz, /EXP {}, printer busy {}, cassette in {}",
                    yes(b & 1 != 0),
                    ppi.brand(),
                    if b & 0x10 != 0 { 50 } else { 60 },
                    if b & 0x20 != 0 { "high" } else { "low" },
                    yes(b & 0x40 != 0),
                    u8::from(b & 0x80 != 0)
                )),
                ("Port C", format!(
                    "0x{c:02X}: keyboard row {}, motor {}, cassette out {}, PSG {psg_function}",
                    c & 0x0f,
                    crate::ui::widgets::fmt::on_off(c & 0x10 != 0),
                    u8::from(c & 0x20 != 0)
                )),
            ],
        );
    });
    crate::ui::widgets::rule(ui);
    ui.strong("Keyboard matrix (X: key down)");
    let lines = mb.keyboard().lines();
    egui::Grid::new("ppi-keyboard")
        .spacing([6.0, 0.0])
        .show(ui, |ui| {
            ui.weak("row");
            for bit in (0..8).rev() {
                ui.weak(bit.to_string());
            }
            ui.end_row();
            for (row, line) in lines.iter().enumerate() {
                ui.monospace(row.to_string());
                for bit in (0..8).rev() {
                    ui.monospace(if line & (1 << bit) == 0 { "X" } else { "·" });
                }
                ui.end_row();
            }
        });
}
