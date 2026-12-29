//! The FDC window: its status, its drives and the discs as the head sees them.

use super::*;

/// The disc in a drive as the head sees it (the same as /api/fdc gives): its format, the disc
/// turning with its head (see [`super::disc_view`]), the sectors of the track under the head
/// (the next one marked), its catalogue.
fn disc_details(ui: &mut egui::Ui, mb: &Motherboard, unit: usize, view: &mut DiscView) {
    let Some(disc) = bemu_core::state::disc(mb, unit) else {
        return;
    };
    ui.strong(format!(
        "Drive {}: {} {}, {} tracks, {}, side {} read",
        crate::ui::widgets::drive_letter(unit),
        disc.image,
        disc.format,
        disc.tracks,
        if disc.double_sided {
            "double sided"
        } else {
            "single sided"
        },
        disc.side
    ));
    // the disc turning, or sector by sector
    ui.horizontal(|ui| {
        use super::disc_view::Tab;
        crate::ui::widgets::tabs(
            ui,
            &mut view.tab,
            &[
                (Tab::Disc, "Disc", "The disc as the drive turns it: rings of tracks, arcs of sectors"),
                (Tab::Sectors, "Sectors", "A row a sector, its bytes from left to right: the read errors show"),
            ],
        );
    });
    match view.tab {
        super::disc_view::Tab::Disc => {
            // its head on its track; the sectors under the head beside it
            ui.horizontal_top(|ui| {
                super::disc_view::show(ui, mb, unit, view);
                ui.vertical(|ui| {
                    sectors_under_head(ui, &disc, unit);
                });
            });
        }
        super::disc_view::Tab::Sectors => {
            let signature = super::disc_view::signature_of(view, mb, unit);
            super::sector_rows::show(ui, mb, unit, &mut view.rows, signature);
        }
    }
    super::disc_view::legend(ui);
    catalogue(ui, &disc, unit);
}

/// The track under the head, its sectors in the order they pass (the next one marked).
fn sectors_under_head(ui: &mut egui::Ui, disc: &bemu_core::state::Disc, unit: usize) {
    let head_track = disc.head_track;
    // the sectors under the head, in their order on the track
    if disc.sectors.is_empty() {
        ui.weak(format!("track {head_track}: unformatted"));
    } else {
        crate::ui::widgets::table(("fdc-sectors", unit))
            .show(ui, |ui| {
                crate::ui::widgets::table_header(ui, &["", "C", "H", "R", "N", "Size", "Data", "Notes"]);
                for (index, sector) in disc.sectors.iter().enumerate() {
                    let next = disc.next_sector == Some(index);
                    ui.monospace(if next { "▶" } else { " " })
                        .on_hover_text(if next {
                            "The next sector under the head"
                        } else {
                            ""
                        });
                    ui.monospace(format!("0x{:02X}", sector.c));
                    ui.monospace(format!("0x{:02X}", sector.h));
                    ui.monospace(format!("0x{:02X}", sector.r));
                    ui.monospace(format!("{}", sector.n));
                    ui.monospace(format!("{}", sector.size));
                    ui.monospace(format!("{}", sector.data_len));
                    ui.weak(sector.notes.join(", "));
                    ui.end_row();
                }
            });
    }
}

/// The disc's AMSDOS catalogue, folded.
fn catalogue(ui: &mut egui::Ui, disc: &bemu_core::state::Disc, unit: usize) {
    if !disc.catalogue.is_empty() {
        ui.collapsing(
            format!("Catalogue ({} entries)", disc.catalogue.len()),
            |ui| {
                crate::ui::widgets::table(("fdc-catalogue", unit))
                    .show(ui, |ui| {
                        for entry in disc.catalogue.iter().take(64) {
                            ui.monospace(&entry.name);
                            ui.weak(format!(
                                "user {}{}, {}K",
                                entry.user,
                                if entry.hidden { ", hidden" } else { "" },
                                entry.kilobytes
                            ));
                            ui.end_row();
                        }
                    });
                if disc.catalogue.len() > 64 {
                    ui.weak(format!("{} more", disc.catalogue.len() - 64));
                }
            },
        );
    }
}

/// The FDC's status registers decoded, and its motor.
pub fn fdc_status(ui: &mut egui::Ui, mb: &Motherboard) {
    let fdc = mb.fdc();
    let msr = fdc.read_status();
    let [st0, st1, st2] = fdc.status_registers();
    let interrupt = match st0 >> 6 {
        0 => "normal end",
        1 => "abnormal end",
        2 => "invalid command",
        _ => "drive not ready",
    };
    crate::ui::widgets::kv_grid(
        ui,
        "fdc-status",
        [
            ("Phase", format!("{} ({})", fdc.phase_name(), fdc.command_name())),
            ("MSR", format!(
                "0x{msr:02X}: {}",
                bits(msr, ["RQM", "DIO", "EXM", "CB", "D3B", "D2B", "D1B", "D0B"])
            )),
            ("ST0", format!(
                "0x{st0:02X}: {interrupt}, {}, head {}, unit {}",
                bits(st0 & 0x38, ["", "", "SE", "EC", "NR", "", "", ""]),
                (st0 >> 2) & 1,
                st0 & 3
            )),
            ("ST1", format!(
                "0x{st1:02X}: {}",
                bits(st1, ["EN", "", "DE", "OR", "", "ND", "NW", "MA"])
            )),
            ("ST2", format!(
                "0x{st2:02X}: {}",
                bits(st2, ["", "CM", "DD", "WC", "SH", "SN", "BC", "MD"])
            )),
            ("Motor", String::from(crate::ui::widgets::fmt::on_off(fdc.motor()))),
        ],
    );
}

/// The last commands the FDC was given.
pub fn fdc_commands(ui: &mut egui::Ui, mb: &Motherboard) {
    let fdc = mb.fdc();
    ui.strong("Last commands (the last first)");
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    crate::ui::widgets::table("fdc-commands")
        .show(ui, |ui| {
            let mut any = false;
            for record in fdc.recent_commands().rev() {
                any = true;
                ui.monospace(if record.repeats > 0 {
                    format!("{} ×{}", record.name(), record.repeats + 1)
                } else {
                    record.name()
                });
                ui.monospace(hex(&record.command));
                ui.weak(if record.result.is_empty() {
                    String::new()
                } else {
                    format!("= {}", hex(&record.result))
                });
                ui.end_row();
            }
            if !any {
                ui.weak("none yet");
            }
        });
}

/// The FDC: its status registers decoded, the drives, the last commands.
pub fn fdc(ui: &mut egui::Ui, mb: &Motherboard, discs: &mut [DiscView; 2]) {
    use bemu_chips::fdc::FdcDrive;
    let fdc = mb.fdc();
    fdc_status(ui, mb);
    crate::ui::widgets::rule(ui);
    crate::ui::widgets::table("fdc-drives").show(ui, |ui| {
        crate::ui::widgets::table_header(ui, &["Drive", "Kind", "Disc", "Track", "Side up", "Modified"]);
        for (unit, drive) in [FdcDrive::A, FdcDrive::B].into_iter().enumerate() {
            ui.monospace(crate::ui::widgets::drive_letter(unit));
            ui.monospace(fdc.drive_kind(drive).name());
            ui.monospace(yes(fdc.has_disk(drive)));
            ui.monospace(fdc.track(unit).to_string());
            ui.monospace(if fdc.disc_side(drive) == 0 { "A" } else { "B" });
            ui.monospace(yes(fdc.is_modified(drive)));
            ui.end_row();
        }
    });
    // each disc as the head sees it
    for unit in 0..2 {
        if fdc.has_disk(if unit == 0 { FdcDrive::A } else { FdcDrive::B }) {
            crate::ui::widgets::rule(ui);
            disc_details(ui, mb, unit, &mut discs[unit]);
        }
    }
    crate::ui::widgets::rule(ui);
    fdc_commands(ui, mb);
}
