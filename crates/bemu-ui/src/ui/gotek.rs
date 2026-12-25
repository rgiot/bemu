//! File > Drive A (or B) > Gotek > Window: the drive's three digits and its two buttons, its slots,
//! and a browser of its USB key.

use bemu_chips::fdc::{DriveKind, FdcDrive};
use bemu_commands::commands::{Command, CommandBus};
use bemu_core::motherboard::Motherboard;

/// The window of `drive`: its Gotek when it has a key, what makes it one otherwise.
pub fn show(ui: &mut egui::Ui, mb: &Motherboard, drive: FdcDrive, bus: &mut CommandBus) {
    #[cfg(feature = "ext-gotek")]
    if let Some(gotek) = mb.fdc().device(drive) {
        drive_ui(ui, gotek, drive, bus);
        return;
    }
    if !cfg!(feature = "ext-gotek") {
        ui.weak("This build has no USB key for a Gotek.");
        return;
    }
    let (what, button, hint, action) = if mb.fdc().drive_kind(drive) == DriveKind::Gotek {
        ("is a Gotek without a USB key.", "Put a key in\u{2026}", "A folder of disc images", "key")
    } else {
        ("is not a Gotek.", "Make it one", "With the USB key it had, if it was one", "")
    };
    ui.weak(format!("Drive {drive:?} {what}"));
    if ui.button(button).on_hover_text(hint).clicked() {
        if let Ok(command) = Command::new(&command_of(drive, action)) {
            bus.push(command);
        }
    }
}

/// The command `action` of the Gotek of `drive` (the one that makes it one, without a name).
fn command_of(drive: FdcDrive, action: &str) -> String {
    let drive = if drive == FdcDrive::A { "a" } else { "b" };
    format!("drive-{drive}-gotek-{action}").trim_end_matches('-').to_owned()
}

#[cfg(feature = "ext-gotek")]
fn drive_ui(ui: &mut egui::Ui, gotek: &bemu_ext_gotek::gotek::Gotek, drive: FdcDrive, bus: &mut CommandBus) {
    use super::card_browser::Browser;
    use bemu_commands::commands::Arg;
    use bemu_ext_gotek::gotek::{Mode, IMAGES};
    let several = gotek.slots().iter().flatten().count() > 1;
    let mut pressed = None;
    ui.horizontal(|ui| {
        digits(ui, &gotek.display());
        for (action, sign, hint) in [
            ("previous", "<", "The previous slot with an image"),
            ("next", ">", "The next slot with an image"),
        ] {
            let button = egui::Button::new(egui::RichText::new(sign).strong()).min_size(egui::vec2(32.0, 32.0));
            if ui.add_enabled(several, button).on_hover_text(hint).clicked() {
                pressed = Some(action);
            }
        }
        let first = egui::Button::new("Slot 0").min_size(egui::vec2(0.0, 32.0));
        if ui.add(first).on_hover_text("The two buttons together").clicked() {
            pressed = Some("first");
        }
    });
    if let Some(action) = pressed {
        if let Ok(command) = Command::new(&command_of(drive, action)) {
            bus.push(command);
        }
    }
    match gotek.shown().and_then(|file| file.file_name()) {
        Some(file) => ui.strong(format!("Drive {drive:?}: {}", file.to_string_lossy())),
        None if other_disc(gotek) => ui.weak(format!("Drive {drive:?}: a disc that is not of the key")),
        None => ui.weak(format!("Drive {drive:?}: no disc")),
    };
    if let Some(error) = gotek.error() {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    ui.weak(match gotek.mode() {
        Mode::Slots => "Its slots are those of HXCSDFE.CFG, which the HxC manager fills (|HXC)",
        Mode::Indexed => "Its slots are the files DSKA0000 to DSKA0999",
        Mode::Names => "Its slots are the images at the top of the key",
    });
    ui.separator();
    let browser = Browser {
        card: gotek.key(),
        list: &|folder| gotek.list(folder),
        home: "/".to_owned(),
        started: gotek.shown(),
        cartridges: IMAGES,
        does: "Show this disc",
    };
    if let Some(file) = browser.show(ui) {
        if let Ok(command) = Command::with_arg(&command_of(drive, "show-file"), Arg::Text(file)) {
            bus.push(command);
        }
    }
}

/// The disc in the drive is one the host put there.
#[cfg(feature = "ext-gotek")]
fn other_disc(gotek: &bemu_ext_gotek::gotek::Gotek) -> bool {
    use bemu_chips::drive_port::DriveDevice;
    !gotek.keeps_disc()
}

/// The three red digits.
#[cfg(feature = "ext-gotek")]
fn digits(ui: &mut egui::Ui, text: &str) {
    use egui::{vec2, Color32, Rect, Sense};
    const LIT: Color32 = Color32::from_rgb(0xff, 0x30, 0x20);
    const OFF: Color32 = Color32::from_rgb(0x38, 0x10, 0x10);
    let (area, response) = ui.allocate_exact_size(vec2(72.0, 32.0), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    let painter = ui.painter();
    painter.rect_filled(area, 3.0, Color32::from_rgb(0x18, 0x08, 0x08));
    for (place, digit) in (0u8..3).zip(text.chars()) {
        let digit_area =
            Rect::from_min_size(area.min + vec2(9.0 + 20.0 * f32::from(place), 5.0), vec2(12.0, 22.0));
        let (l, r, t, b) = (digit_area.left(), digit_area.right(), digit_area.top(), digit_area.bottom());
        let m = digit_area.center().y;
        // top, top right, bottom right, bottom, bottom left, top left, middle
        let lines = [
            [(l, t), (r, t)],
            [(r, t), (r, m)],
            [(r, m), (r, b)],
            [(l, b), (r, b)],
            [(l, m), (l, b)],
            [(l, t), (l, m)],
            [(l, m), (r, m)],
        ];
        let lit = segments(digit);
        for (bit, line) in (0u8..).zip(lines) {
            let ends = line.map(|(x, y)| egui::pos2(x, y));
            let color = if lit & (1 << bit) != 0 { LIT } else { OFF };
            painter.line_segment(ends, egui::Stroke::new(2.5, color));
        }
    }
}

/// The segments of a digit that are lit, a bit each (see [`digits`]).
#[cfg(feature = "ext-gotek")]
fn segments(digit: char) -> u8 {
    match digit {
        '0' => 0b011_1111,
        '1' => 0b000_0110,
        '2' => 0b101_1011,
        '3' => 0b100_1111,
        '4' => 0b110_0110,
        '5' => 0b110_1101,
        '6' => 0b111_1101,
        '7' => 0b000_0111,
        '8' => 0b111_1111,
        '9' => 0b110_1111,
        'A' => 0b111_0111,
        'd' => 0b101_1110,
        '-' => 0b100_0000,
        _ => 0,
    }
}
