//! Helpers shared by the integration tests that drive the whole machine
//! (real firmware, real keyboard scan, real disc I/O) and need to look at
//! what ended up on screen.
#![allow(dead_code)]

pub mod shots;

use bemu::ga::*;
use bemu::keyboard::CpcKey;
use bemu::monitor::*;
use bemu::motherboard::Motherboard;

/// A keypress must outlast a few keyboard scans (once per 50Hz frame) and the
/// firmware's debounce, whatever the phase it lands on, but stay below its
/// auto-repeat delay (30 frames, 0.6 s): a time, not a count of instructions
/// (an instruction of a HALT loop lasts 1 µs, of BASIC several).
pub const KEY_HOLD_US: u64 = 100_000;
pub const KEY_GAP_US: u64 = 80_000;

pub fn run_opcodes(motherboard: &mut Motherboard, count: u64) {
    for _ in 0..count {
        motherboard.execute_next_opcode_no_video();
    }
}

/// Run the machine for `us` microseconds of its time.
pub fn run_us(motherboard: &mut Motherboard, us: u64) {
    let start = motherboard.t_state_counter().value() as u64;
    while (motherboard.t_state_counter().value() as u64).wrapping_sub(start) < us * 4 {
        motherboard.execute_next_opcode_no_video();
    }
}

pub fn press_and_release(motherboard: &mut Motherboard, key: CpcKey) {
    press_chord(motherboard, &[key]);
}

/// Press several keys together (e.g. Shift + 2 for `"`), hold them, release.
pub fn press_chord(motherboard: &mut Motherboard, keys: &[CpcKey]) {
    for &key in keys {
        motherboard.keyboard_mut().set_pressed(key, true);
    }
    run_us(motherboard, KEY_HOLD_US);
    for &key in keys {
        motherboard.keyboard_mut().set_pressed(key, false);
    }
    run_us(motherboard, KEY_GAP_US);
}

pub fn type_keys(motherboard: &mut Motherboard, keys: &[CpcKey]) {
    for &key in keys {
        press_and_release(motherboard, key);
    }
}

/// Number of text rows of the default screens.
const TEXT_ROWS: u16 = 25;

/// Address the gate array puts on the RAM bus for a given CRTC memory
/// address (MA), scan line (RA) and byte within the character: MA13/MA12
/// select the 16K bank, RA the 2K line stripe, MA9-MA0 the offset inside it -
/// which is why hardware scrolling wraps inside a 2K window.
fn video_address(ma: u16, ra: u16, byte: u16) -> u16 {
    ((ma & 0x3000) << 2) | ((ra & 7) << 11) | (((ma & 0x3ff) << 1) + byte)
}

/// Start address currently programmed in the CRTC (R12/R13).
fn crtc_start(motherboard: &Motherboard) -> u16 {
    ((u16::from(motherboard.crtc_regs_r(12)) << 8) | u16::from(motherboard.crtc_regs_r(13))) & 0x3fff
}

/// Decode a mode 1 or mode 2 text screen back into text by matching every
/// 8x8 cell against the firmware's own character matrix (lower ROM at
/// &3800, 8 bytes per code), so a test can assert on what BASIC (or a
/// program using the firmware font) actually printed rather than on pixels.
/// Cells matching no glyph (e.g. the cursor block) are '?'.
pub fn screen_lines(motherboard: &Motherboard) -> Vec<String> {
    let mode = VideoMode::from(motherboard.ga_mode());
    // (characters per line, bytes per character, pixels per byte)
    let (columns, bytes_per_char) = match mode {
        VideoMode::Mode1 => (40u16, 2u16),
        VideoMode::Mode2 => (80u16, 1u16),
        other => panic!("text decoding only implemented for modes 1 and 2, not {other:?}"),
    };

    let font: Vec<[u8; 8]> = (0..=255u16)
        .map(|code| {
            let mut glyph = [0u8; 8];
            for (row, byte) in glyph.iter_mut().enumerate() {
                *byte = motherboard.read_lower_rom_byte(0x3800 + code * 8 + row as u16);
            }
            glyph
        })
        .collect();

    let start = crtc_start(motherboard);
    (0..TEXT_ROWS)
        .map(|row| {
            (0..columns)
                .map(|col| {
                    // one MA covers two bytes (a "character" of the CRTC)
                    let first_byte = col * bytes_per_char;
                    let ma = start.wrapping_add(row * 40 + first_byte / 2);
                    let mut glyph = [0u8; 8];
                    for (scan, line) in glyph.iter_mut().enumerate() {
                        for byte in 0..bytes_per_char {
                            let value = motherboard.read_video_ram_byte(video_address(
                                ma,
                                scan as u16,
                                (first_byte + byte) % 2,
                            ));
                            match mode {
                                VideoMode::Mode2 => *line = value,
                                _ => {
                                    for pixel in 0..4 {
                                        // mode 1: pixel p is bit (7-p) (pen bit 0) and bit (3-p) (pen bit 1)
                                        let pen = ((value >> (7 - pixel)) & 1)
                                            | (((value >> (3 - pixel)) & 1) << 1);
                                        if pen != 0 {
                                            *line |= 0x80 >> (byte * 4 + pixel);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if glyph == [0; 8] {
                        ' '
                    } else {
                        font.iter()
                            .position(|candidate| *candidate == glyph)
                            .filter(|code| (0x20..0x7f).contains(code))
                            .map_or('?', |code| code as u8 as char)
                    }
                })
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

/// Save the machine's next two frames, as its monitor shows them (the second one whole), for
/// a human to look at. The machine runs on for them.
pub fn render_screen(motherboard: &mut Motherboard, out_path: &str) {
    let mut monitor = Monitor::debug();
    let start = motherboard.t_state_counter().value() as u64;
    // (two frames of 20 ms: 80000 T-states)
    while (motherboard.t_state_counter().value() as u64).wrapping_sub(start) < 2 * 80_000 {
        motherboard.execute_next_opcode_with_video(|(rgb, sync)| monitor.receive(rgb, sync));
    }
    monitor.image().save(out_path).unwrap();
}
