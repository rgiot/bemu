//! The keys of the CPC being pressed, drawn in a corner of its picture: on the screen, the screenshots
//! and the videos (a tutorial, a game shown), in the CPC's own characters. They go over the finished
//! picture, last: the glass and the mask of a tube are not for them.

use bemu_input::keyboard::{all_keys, CpcKey, KeyboardLayout, KeyboardMatrix};
use image::{Rgb, RgbImage};

/// How many frames a key stays once it is up, for a short press to be seen.
const LINGERS: u8 = 12;
/// The characters start there in the lower ROM, 8 bytes each.
const CHARACTERS: usize = 0x3800;
/// A character is as wide as in mode 1: a dot of it is 2 pixels of the picture.
const DOT: u32 = 2;
/// The lines of the CPC's picture a key's box takes.
const LINES: u32 = 13;
/// The widest the keys are, in pixels of a picture 720 wide.
const WIDEST: u32 = 704;
const PAPER: Rgb<u8> = Rgb([0, 0, 0]);
const EDGE: Rgb<u8> = Rgb([0x80, 0x80, 0x80]);
const PEN: Rgb<u8> = Rgb([0xff, 0xff, 0xff]);
/// Once up.
const FADED: Rgb<u8> = Rgb([0x90, 0x90, 0x90]);

/// The keys shown, in the order they were pressed, and the frames each has left once up.
#[derive(Default, Clone, Debug)]
pub struct KeysShown {
    keys: Vec<(CpcKey, u8)>,
    layout: KeyboardLayout,
}

impl KeysShown {
    /// A frame has gone, `matrix` the keyboard at its end, its keys named as on `layout`.
    pub fn frame(&mut self, matrix: &KeyboardMatrix, layout: KeyboardLayout) {
        self.layout = layout;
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

    /// The keys in a row, each in its box, as [`place`] puts it on a picture: a row of it is a
    /// line of the CPC's picture. `None`: no key to show.
    pub fn strip(&self) -> Option<RgbImage> {
        let font = bemu_base::roms::OS6128.get();
        // (the boxes share their edges)
        let mut boxes = Vec::new();
        let mut width = 2;
        for (key, left) in &self.keys {
            let label = label(*key, self.layout);
            let wide = label.len() as u32 * 8 * DOT + 8;
            if width + wide - 2 > WIDEST {
                break;
            }
            boxes.push((width - 2, wide, label, *left));
            width += wide - 2;
        }
        if boxes.is_empty() {
            return None;
        }
        let mut strip = RgbImage::from_pixel(width, LINES, PAPER);
        for (x, wide, label, left) in boxes {
            for (dx, dy) in (0..LINES).flat_map(|dy| (0..wide).map(move |dx| (dx, dy))) {
                if dy == 0 || dy == LINES - 1 || dx < 2 || dx >= wide - 2 {
                    strip.put_pixel(x + dx, dy, EDGE);
                }
            }
            let pen = if left == LINGERS { PEN } else { FADED };
            for (character, at) in label.iter().zip((x + 4..).step_by(8 * DOT as usize)) {
                let rows = &font[CHARACTERS + usize::from(*character) * 8..][..8];
                for (row, bits) in (0u32..).zip(rows) {
                    for dot in (0..8 * DOT).filter(|dot| bits & (0x80 >> (dot / DOT)) != 0) {
                        strip.put_pixel(at + dot, 3 + row, pen);
                    }
                }
            }
        }
        Some(strip)
    }

    /// Draw them on `picture`, in its bottom left corner: the finished picture, once the monitor
    /// has made it (a tube would bend them, and hide some behind its edge).
    pub fn draw(&self, picture: &mut RgbImage) {
        let size = picture.dimensions();
        self.each_pixel(size, |x, y, colour| picture.put_pixel(x, y, colour));
    }

    /// [`Self::draw`] on a picture in 0RGB, `size` its width and height.
    pub fn draw_packed(&self, picture: &mut [u32], size: (usize, usize)) {
        self.each_pixel((size.0 as u32, size.1 as u32), |x, y, Rgb([r, g, b])| {
            picture[y as usize * size.0 + x as usize] = u32::from_be_bytes([0, r, g, b]);
        });
    }

    fn each_pixel(&self, (width, height): (u32, u32), mut put: impl FnMut(u32, u32, Rgb<u8>)) {
        let Some(strip) = self.strip() else { return };
        let [left, top, w, h] =
            place(strip.dimensions(), (width as f32, height as f32)).map(|at| at as u32);
        if w == 0 || h == 0 {
            return;
        }
        for (dx, dy) in (0..h).flat_map(|dy| (0..w).map(move |dx| (dx, dy))) {
            let (x, y) = (left + dx, top + dy);
            if x < width && y < height {
                put(
                    x,
                    y,
                    *strip.get_pixel(dx * strip.width() / w, dy * strip.height() / h),
                );
            }
        }
    }
}

/// Where a strip of the keys goes on a picture of `picture` pixels: its left, top, width and
/// height, in whole pixels. It is enlarged with the picture, by whole factors as far as it can.
pub fn place(strip: (u32, u32), picture: (f32, f32)) -> [f32; 4] {
    // (the monitor's own frame has a row a line, a picture shown has two)
    let rows = if picture.1 * 2.0 < picture.0 {
        1.0
    } else {
        2.0
    };
    let scale = (picture.0 / 720.0).min(picture.1 / (272.0 * rows));
    let scale = if scale >= 1.0 { scale.floor() } else { scale };
    let (w, h) = (
        (strip.0 as f32 * scale).floor(),
        (strip.1 as f32 * scale * rows).floor(),
    );
    let (left, below) = ((8.0 * scale).floor(), (5.0 * scale * rows).floor());
    [left, (picture.1 - h - below).max(0.0), w, h]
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
            keys.draw(&mut frame);
            frame.pixels().filter(|pixel| **pixel != Rgb([1, 2, 3])).count()
        };
        keys.frame(&matrix, KeyboardLayout::Uk);
        assert_eq!(drawn(&keys), 0);
        matrix.set_pressed(CpcKey::Shift, true);
        keys.frame(&matrix, KeyboardLayout::Uk);
        matrix.set_pressed(CpcKey::A, true);
        keys.frame(&matrix, KeyboardLayout::Uk);
        assert_eq!(keys.keys.iter().map(|(key, _)| *key).collect::<Vec<_>>(), [CpcKey::Shift, CpcKey::A]);
        assert_eq!(drawn(&keys), 13 * (5 * 16 + 8 + 16 + 8 - 2));
        matrix.set_pressed(CpcKey::A, false);
        (1..LINGERS).for_each(|_| keys.frame(&matrix, KeyboardLayout::Uk));
        assert_eq!(keys.keys.len(), 2);
        keys.frame(&matrix, KeyboardLayout::Uk);
        assert_eq!(keys.keys.len(), 1);
        // a full line, a picture too small for it
        for &key in all_keys() {
            matrix.set_pressed(key, true);
        }
        keys.frame(&matrix, KeyboardLayout::Uk);
        assert!(drawn(&keys) > 1000);
        keys.draw(&mut RgbImage::new(20, 10));
    }

    /// All of them are in the picture, as large in it whatever its size: the monitor's frame, a
    /// screenshot, a CRT's picture, a small window.
    #[test]
    fn they_are_whole_on_every_picture() {
        let mut matrix = KeyboardMatrix::default();
        for &key in all_keys() {
            matrix.set_pressed(key, true);
        }
        let mut keys = KeysShown::default();
        keys.frame(&matrix, KeyboardLayout::Uk);
        let strip = keys.strip().unwrap();
        assert!(strip.width() <= WIDEST);
        for (width, height) in [
            (768, 272),
            (768, 544),
            (720, 544),
            (1440, 1088),
            (1100, 800),
            (2880, 2176),
            (360, 272),
        ] {
            let [left, top, w, h] = place(strip.dimensions(), (width as f32, height as f32));
            assert!(
                left > 0.0 && left + w < width as f32,
                "{width}x{height}: {left} {w}"
            );
            assert!(
                top > 0.0 && top + h < height as f32,
                "{width}x{height}: {top} {h}"
            );
            assert!(h > height as f32 * 0.03, "{width}x{height}: {h}");
            // the same pixels in both kinds of pictures
            let mut picture = RgbImage::new(width, height);
            keys.draw(&mut picture);
            let mut packed = vec![0; (width * height) as usize];
            keys.draw_packed(&mut packed, (width as usize, height as usize));
            assert!(picture
                .pixels()
                .zip(&packed)
                .all(|(Rgb([r, g, b]), word)| u32::from_be_bytes([0, *r, *g, *b]) == *word));
            assert!(packed.iter().any(|word| *word == 0xff_ffff));
        }
    }

    /// Joystick 2's switches are keys too: each place of the matrix is shown once.
    #[test]
    fn a_key_is_shown_once() {
        for &key in all_keys() {
            let mut matrix = KeyboardMatrix::default();
            matrix.set_pressed(key, true);
            let mut keys = KeysShown::default();
            keys.frame(&matrix, KeyboardLayout::Uk);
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
