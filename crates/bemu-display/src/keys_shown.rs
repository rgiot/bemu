//! The keys of the CPC being pressed, drawn in a corner of its picture: on the screen, the screenshots
//! and the videos (a tutorial, a game shown), in the CPC's own characters.

use bemu_input::keyboard::{all_keys, CpcKey, KeyboardLayout, KeyboardMatrix};
use image::{Rgb, RgbImage};

/// How many frames a key stays once it is up, for a short press to be seen.
const LINGERS: u8 = 12;
/// The characters start there in the lower ROM, 8 bytes each.
const CHARACTERS: usize = 0x3800;
/// A character is as wide as in mode 1: a dot of it is 2 pixels of the picture.
const DOT: u32 = 2;
const PAPER: Rgb<u8> = Rgb([0, 0, 0]);
const EDGE: Rgb<u8> = Rgb([0x80, 0x80, 0x80]);
const PEN: Rgb<u8> = Rgb([0xff, 0xff, 0xff]);
/// Once up.
const FADED: Rgb<u8> = Rgb([0x90, 0x90, 0x90]);

/// The keys shown, in the order they were pressed, and the frames each has left once up.
#[derive(Default, Clone, Debug)]
pub struct KeysShown {
    keys: Vec<(CpcKey, u8)>,
}

impl KeysShown {
    /// A frame has gone, `matrix` the keyboard at its end.
    pub fn frame(&mut self, matrix: &KeyboardMatrix) {
        for (key, left) in &mut self.keys {
            *left = if matrix.is_pressed(*key) { LINGERS } else { left.saturating_sub(1) };
        }
        self.keys.retain(|(_, left)| *left > 0);
        for &key in all_keys() {
            // (joystick 2's switches are keys of the keyboard: one place in the matrix, shown once)
            let place = key.matrix_position();
            if matrix.is_pressed(key) && !self.keys.iter().any(|(shown, _)| shown.matrix_position() == place) {
                self.keys.push((key, LINGERS));
            }
        }
    }

    /// Draw them on `frame`, the monitor's picture, from its bottom left corner.
    pub fn draw(&self, frame: &mut RgbImage, layout: KeyboardLayout) {
        let font = bemu_base::roms::OS6128.get();
        let mut x = 8;
        for (key, left) in &self.keys {
            let label = label(*key, layout);
            let width = label.len() as u32 * 8 * DOT + 8;
            let (top, height) = (frame.height().saturating_sub(18), 13);
            if x + width > frame.width() || top == 0 {
                break;
            }
            for (dx, dy) in (0..height).flat_map(|dy| (0..width).map(move |dx| (dx, dy))) {
                let edge = dy == 0 || dy == height - 1 || dx < 2 || dx >= width - 2;
                frame.put_pixel(x + dx, top + dy, if edge { EDGE } else { PAPER });
            }
            let pen = if *left == LINGERS { PEN } else { FADED };
            for (character, at) in label.iter().zip((x + 4..).step_by(8 * DOT as usize)) {
                let rows = &font[CHARACTERS + usize::from(*character) * 8..][..8];
                for (row, bits) in (0u32..).zip(rows) {
                    for dot in (0..8 * DOT).filter(|dot| bits & (0x80 >> (dot / DOT)) != 0) {
                        frame.put_pixel(at + dot, top + 3 + row, pen);
                    }
                }
            }
            x += width + 4;
        }
    }
}

/// What `key` is called, in the CPC's characters.
fn label(key: CpcKey, layout: KeyboardLayout) -> Vec<u8> {
    use CpcKey::*;
    const ARROWS: [u8; 4] = [0xf0, 0xf1, 0xf2, 0xf3];
    let joystick = |number: u8, what: &[u8]| [&[b'J', number, b' '], what].concat();
    let name: &[u8] = match key {
        CursorUp => &ARROWS[..1],
        CursorDown => &ARROWS[1..2],
        CursorLeft => &ARROWS[2..3],
        CursorRight => &ARROWS[3..],
        Joy0Up => return joystick(b'1', &ARROWS[..1]),
        Joy0Down => return joystick(b'1', &ARROWS[1..2]),
        Joy0Left => return joystick(b'1', &ARROWS[2..3]),
        Joy0Right => return joystick(b'1', &ARROWS[3..]),
        Joy0Fire1 => return joystick(b'1', b"FIRE 1"),
        Joy0Fire2 => return joystick(b'1', b"FIRE 2"),
        Joy0Fire3 => return joystick(b'1', b"FIRE 3"),
        Return => b"RETURN",
        KeypadEnter => b"ENTER",
        Space => b"SPACE",
        Shift => b"SHIFT",
        Control => b"CTRL",
        CapsLock => b"CAPS",
        Tab => b"TAB",
        Esc => b"ESC",
        Del => b"DEL",
        Clr => b"CLR",
        Copy => b"COPY",
        KeypadDot => b"F.",
        Keypad0 => b"F0",
        Keypad1 => b"F1",
        Keypad2 => b"F2",
        Keypad3 => b"F3",
        Keypad4 => b"F4",
        Keypad5 => b"F5",
        Keypad6 => b"F6",
        Keypad7 => b"F7",
        Keypad8 => b"F8",
        Keypad9 => b"F9",
        // what it types, in the language of the ROMs (joystick 2's are keys too)
        _ => return typed(key, layout),
    };
    name.to_vec()
}

/// The character `key` types alone.
fn typed(key: CpcKey, layout: KeyboardLayout) -> Vec<u8> {
    let position = key.matrix_position();
    let types = |character: &char| {
        matches!(layout.keys_of_char(*character).as_deref(), Some([alone]) if alone.matrix_position() == position)
    };
    let character = ('!'..='~').filter(|character| !character.is_ascii_uppercase()).find(types);
    match character {
        Some(character) => vec![character.to_ascii_uppercase() as u8],
        // (an accented letter: the CPC's characters have it elsewhere, the English name does)
        None if layout != KeyboardLayout::Uk => typed(key, KeyboardLayout::Uk),
        None => b"?".to_vec(),
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_key_is_shown_while_it_is_down_and_a_little_after() {
        let mut matrix = KeyboardMatrix::default();
        let mut keys = KeysShown::default();
        let drawn = |keys: &KeysShown| {
            let mut frame = RgbImage::from_pixel(768, 272, Rgb([1, 2, 3]));
            keys.draw(&mut frame, KeyboardLayout::Uk);
            frame.pixels().filter(|pixel| **pixel != Rgb([1, 2, 3])).count()
        };
        keys.frame(&matrix);
        assert_eq!(drawn(&keys), 0);
        matrix.set_pressed(CpcKey::Shift, true);
        keys.frame(&matrix);
        matrix.set_pressed(CpcKey::A, true);
        keys.frame(&matrix);
        assert_eq!(keys.keys.iter().map(|(key, _)| *key).collect::<Vec<_>>(), [CpcKey::Shift, CpcKey::A]);
        assert_eq!(drawn(&keys), 13 * (5 * 16 + 8 + 16 + 8));
        matrix.set_pressed(CpcKey::A, false);
        (1..LINGERS).for_each(|_| keys.frame(&matrix));
        assert_eq!(keys.keys.len(), 2);
        keys.frame(&matrix);
        assert_eq!(keys.keys.len(), 1);
        // a small picture is left alone, a full line too
        for &key in all_keys() {
            matrix.set_pressed(key, true);
        }
        keys.frame(&matrix);
        assert!(drawn(&keys) > 1000);
        keys.draw(&mut RgbImage::new(20, 10), KeyboardLayout::Uk);
    }

    /// Joystick 2's switches are keys too: each place of the matrix is shown once.
    #[test]
    fn a_key_is_shown_once() {
        for &key in all_keys() {
            let mut matrix = KeyboardMatrix::default();
            matrix.set_pressed(key, true);
            let mut keys = KeysShown::default();
            keys.frame(&matrix);
            assert_eq!(keys.keys.len(), 1, "{key:?}: {:?}", keys.keys);
        }
    }

    /// Every key has a name, in the language of the ROMs.
    #[test]
    fn the_names_of_the_keys() {
        for &key in all_keys() {
            assert_ne!(label(key, KeyboardLayout::Uk), b"?", "{key:?}");
        }
        assert_eq!((label(CpcKey::Q, KeyboardLayout::Uk), label(CpcKey::Q, KeyboardLayout::French)), (b"Q".to_vec(), b"A".to_vec()));
    }
}
