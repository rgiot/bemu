//! The interface's colours: one a meaning, the same in every window, each for the dark and the
//! light visuals. Errors and warnings are egui's own (`error_fg_color`, `warn_fg_color`: see
//! [`super::widgets::error`] and [`super::widgets::warning`]). What pictures a real object (the
//! joystick, the keyboard, the disc's surface, the printer's paper) keeps its own palette.

use egui::{Color32, Visuals};

/// `dark` on the dark visuals, `light` on the light ones.
fn pick(visuals: &Visuals, dark: [u8; 3], light: [u8; 3]) -> Color32 {
    let [r, g, b] = if visuals.dark_mode { dark } else { light };
    Color32::from_rgb(r, g, b)
}

/// A breakpoint: its dot, the line it is on, where it stopped the machine.
pub(crate) fn breakpoint(visuals: &Visuals) -> Color32 {
    pick(visuals, [220, 50, 50], [200, 40, 40])
}

/// The background of the line the machine is at (the PC's row, BASIC's statement).
pub(crate) fn current_line(visuals: &Visuals) -> Color32 {
    pick(visuals, [92, 76, 20], [255, 236, 150])
}

/// The bar at the left of the line the machine is at.
pub(crate) fn current_line_bar(visuals: &Visuals) -> Color32 {
    pick(visuals, [240, 180, 0], [200, 140, 0])
}

/// What the machine just changed (a background, see [`super::heat::fill`]; a mark).
pub(crate) fn changed(visuals: &Visuals) -> Color32 {
    pick(visuals, [200, 140, 30], [225, 150, 20])
}

/// A byte that is not the same in the two states compared.
pub(crate) fn differs(visuals: &Visuals) -> Color32 {
    pick(visuals, [240, 96, 80], [190, 40, 30])
}

/// A symbol's name beside what it names.
pub(crate) fn symbol(visuals: &Visuals) -> Color32 {
    pick(visuals, [90, 160, 230], [20, 90, 180])
}

/// A bookmark of the machine's past, and the past being kept.
pub(crate) fn bookmark(visuals: &Visuals) -> Color32 {
    pick(visuals, [242, 194, 46], [176, 128, 0])
}

/// A light that is on (a drive's, a joystick's).
pub(crate) fn led_on(visuals: &Visuals) -> Color32 {
    pick(visuals, [60, 220, 90], [20, 150, 50])
}

/// The light of a recording.
pub(crate) fn led_rec(visuals: &Visuals) -> Color32 {
    pick(visuals, [230, 60, 60], [200, 30, 30])
}

/// A key held down that plays (the tape's PLAY).
pub(crate) fn active(visuals: &Visuals) -> Color32 {
    pick(visuals, [60, 200, 80], [30, 150, 55])
}

/// A key held down that records, a button that stops the machine (text on it:
/// [`on_fill`]).
pub(crate) fn record(visuals: &Visuals) -> Color32 {
    pick(visuals, [200, 40, 40], [192, 32, 32])
}

/// A block of ROM in a map of the memory (text on it: [`on_fill`]).
pub(crate) fn rom(visuals: &Visuals) -> Color32 {
    pick(visuals, [200, 70, 50], [190, 65, 45])
}

/// A block of RAM in a map of the memory.
pub(crate) fn ram(visuals: &Visuals) -> Color32 {
    pick(visuals, [60, 150, 70], [50, 135, 60])
}

/// RAM that is only written (under a ROM).
pub(crate) fn ram_written(visuals: &Visuals) -> Color32 {
    pick(visuals, [40, 90, 50], [95, 150, 100])
}

/// The ASIC's registers in a map of the memory.
pub(crate) fn asic(visuals: &Visuals) -> Color32 {
    pick(visuals, [130, 80, 190], [120, 70, 180])
}

/// What a piece of code is, wherever it is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Code {
    Instruction,
    Register,
    Number,
    Label,
}

pub(crate) fn code(visuals: &Visuals, code: Code) -> Color32 {
    match code {
        Code::Instruction => pick(visuals, [110, 170, 240], [0, 70, 170]),
        Code::Register => pick(visuals, [150, 210, 240], [0, 95, 125]),
        Code::Number => pick(visuals, [170, 210, 150], [30, 110, 40]),
        Code::Label => pick(visuals, [80, 200, 170], [0, 115, 90]),
    }
}

/// What starts something: the triangles of a project's margin.
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub(crate) fn run(visuals: &Visuals) -> Color32 {
    pick(visuals, [110, 190, 100], [35, 125, 35])
}

/// A piece of a source, by what it is (`None`: the text's own colour).
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub(crate) fn source(visuals: &Visuals, kind: bemu_commands::language_server::Kind) -> Option<Color32> {
    use bemu_commands::language_server::Kind;
    Some(match kind {
        Kind::Instruction => code(visuals, Code::Instruction),
        Kind::Directive => pick(visuals, [205, 140, 220], [135, 30, 150]),
        Kind::Macro => pick(visuals, [220, 210, 140], [115, 85, 0]),
        Kind::Register => code(visuals, Code::Register),
        Kind::Number => code(visuals, Code::Number),
        Kind::Text => pick(visuals, [225, 155, 120], [160, 60, 20]),
        Kind::Comment => pick(visuals, [120, 150, 110], [90, 115, 85]),
        Kind::Constant => pick(visuals, [90, 200, 220], [0, 105, 130]),
        Kind::Label => code(visuals, Code::Label),
        Kind::Operator => visuals.weak_text_color(),
        Kind::Other => return None,
    })
}

/// A colour a program asks the terminal for, readable on the window's background.
#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub(crate) fn terminal(visuals: &Visuals, colour: bemu_commands::ansi::Colour) -> Color32 {
    use bemu_commands::ansi::Colour;
    let named = match colour {
        Colour::Rgb(r, g, b) => return legible(visuals, Color32::from_rgb(r, g, b)),
        Colour::Named(named) => named,
    };
    match named % 8 {
        // (black and white are the text's own, one of them would not be seen)
        0 => visuals.weak_text_color(),
        1 => visuals.error_fg_color,
        2 => pick(visuals, [120, 200, 110], [30, 120, 30]),
        3 => pick(visuals, [225, 190, 90], [135, 95, 0]),
        4 => pick(visuals, [120, 165, 245], [30, 75, 190]),
        5 => pick(visuals, [205, 140, 220], [135, 30, 150]),
        6 => pick(visuals, [90, 200, 220], [0, 105, 130]),
        _ => visuals.text_color(),
    }
}

/// The text on a block filled with one of the colours above.
pub(crate) fn on_fill() -> Color32 {
    Color32::WHITE
}

/// `colour` as text on the window's background: darker on the light visuals, where the pale
/// ones (a yellow) would not be read.
pub(crate) fn legible(visuals: &Visuals, colour: Color32) -> Color32 {
    if visuals.dark_mode {
        colour
    } else {
        let darker = |c: u8| (u16::from(c) * 3 / 5) as u8;
        Color32::from_rgb(darker(colour.r()), darker(colour.g()), darker(colour.b()))
    }
}

/// What a sector of a disc is, in the disc editor and the FDC's view of the disc. The colours
/// are Okabe and Ito's, told apart by the colour-blind: no red against green.
pub(crate) mod sector {
    use egui::Color32;

    pub(crate) const DATA: Color32 = Color32::from_rgb(0, 158, 115);
    pub(crate) const DELETED: Color32 = Color32::from_rgb(204, 121, 167);
    pub(crate) const ID_ERROR: Color32 = Color32::from_rgb(240, 228, 66);
    pub(crate) const DATA_ERROR: Color32 = Color32::from_rgb(230, 159, 0);
    pub(crate) const WEAK: Color32 = Color32::from_rgb(213, 94, 0);
    /// A missing part is pale, as the holes in Steil's block view are white.
    pub(crate) const NO_DATA: Color32 = Color32::from_rgb(205, 205, 205);
    pub(crate) const OTHER_TRACK: Color32 = Color32::from_rgb(0, 114, 178);
    /// A sector's ID field.
    pub(crate) const ID: Color32 = Color32::from_rgb(86, 180, 233);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text in a colour is read on its background: on both visuals, each colour meant for text
    /// or a mark stands out from the window's fill.
    #[test]
    fn the_colours_stand_out_on_both_visuals() {
        let luminance = |c: Color32| {
            0.299 * f32::from(c.r()) + 0.587 * f32::from(c.g()) + 0.114 * f32::from(c.b())
        };
        for visuals in [Visuals::dark(), Visuals::light()] {
            let background = luminance(visuals.window_fill());
            let mut colours = vec![
                breakpoint(&visuals),
                current_line_bar(&visuals),
                differs(&visuals),
                symbol(&visuals),
                bookmark(&visuals),
                led_on(&visuals),
                led_rec(&visuals),
            ];
            for kind in [sector::DATA, sector::DELETED, sector::ID_ERROR, sector::DATA_ERROR] {
                colours.push(legible(&visuals, kind));
            }
            for colour in colours {
                assert!(
                    (luminance(colour) - background).abs() > 40.0,
                    "{colour:?} on {:?}",
                    visuals.window_fill()
                );
            }
            // the current line's background keeps the text on it readable
            let text = luminance(visuals.strong_text_color());
            assert!((text - luminance(current_line(&visuals))).abs() > 100.0);
        }
    }
}
