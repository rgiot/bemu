//! The pixels of a byte: which bits of it make each one's pen, in the Gate Array's modes, with the bits
//! of a pixel together (as some programs keep their graphics), or in a CPC+'s sprite.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) enum Pixels {
    /// As the Gate Array takes them.
    #[default]
    GateArray,
    /// The bits of a pixel side by side.
    Together,
    /// A CPC+'s sprite: a byte a pixel, its pen in the bits 0 to 3.
    Sprite,
}

impl Pixels {
    pub(super) const ALL: [Self; 3] = [Self::GateArray, Self::Together, Self::Sprite];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::GateArray => "Screen's",
            Self::Together => "Bits together",
            Self::Sprite => "CPC+ sprites",
        }
    }

    pub(super) fn says(self) -> &'static str {
        match self {
            Self::GateArray => "The bits of a pixel where the Gate Array takes them",
            Self::Together => "The bits of a pixel side by side in the byte (graphics a program converts as it draws them)",
            Self::Sprite => "A byte a pixel, 16 by 16: what the ASIC takes (its registers, or a program's data)",
        }
    }

    pub(super) fn per_byte(self, mode: u8) -> u16 {
        match (self, mode) {
            (Self::Sprite, _) => 1,
            (_, 1) => 4,
            (_, 2) => 8,
            _ => 2,
        }
    }

    pub(super) fn pens(self, mode: u8) -> u8 {
        1 << self.bits(mode, 0).len()
    }

    /// The bits of the byte that make the pen of its pixel `x` (from the left), the pen's bit 0 first.
    fn bits(self, mode: u8, x: u16) -> Vec<u8> {
        let x = x as u8;
        match (self, mode) {
            (Self::Sprite, _) => vec![0, 1, 2, 3],
            (_, 2) => vec![7 - x],
            (Self::GateArray, 0) => vec![7 - x, 3 - x, 5 - x, 1 - x],
            (Self::GateArray, _) => vec![7 - x, 3 - x], // (1, 3)
            (Self::Together, 0) => (4 - 4 * x..8 - 4 * x).collect(),
            (Self::Together, 1) => vec![6 - 2 * x, 7 - 2 * x],
            (Self::Together, _) => vec![4 - 4 * x, 5 - 4 * x],
        }
    }

    pub(super) fn pen(self, mode: u8, byte: u8, x: u16) -> u8 {
        self.bits(mode, x).iter().rev().fold(0, |pen, bit| pen << 1 | byte >> bit & 1)
    }

    /// `byte` with its pixel `x` in `pen`; the bits of no pixel (mode 3, a sprite) stay.
    pub(super) fn with_pen(self, mode: u8, byte: u8, x: u16, pen: u8) -> u8 {
        self.bits(mode, x).iter().enumerate().fold(byte, |byte, (at, bit)| byte & !(1 << bit) | (pen >> at & 1) << bit)
    }

    /// The byte the Gate Array would show the same.
    pub(super) fn as_the_gate_array_s(self, mode: u8, byte: u8) -> u8 {
        match self {
            Self::Together => (0..self.per_byte(mode))
                .fold(0, |shown, x| Self::GateArray.with_pen(mode, shown, x, self.pen(mode, byte, x))),
            _ => byte,
        }
    }
}

/// What is done to a tile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Turn {
    /// Left and right swapped.
    Across,
    /// Top and bottom swapped.
    Down,
    /// A quarter of a turn; the tile is as many pixels wide as it is lines high.
    Left,
    Right,
}

impl Turn {
    /// `tile` (line by line, `width` bytes each) so turned.
    pub(super) fn of(self, tile: &[u8], width: usize, pixels: Pixels, mode: u8) -> Vec<u8> {
        let across = usize::from(pixels.per_byte(mode));
        let (w, h) = (width * across, tile.len() / width);
        let mut turned = tile.to_vec();
        for y in 0..h {
            for x in 0..w {
                let (from_x, from_y) = match self {
                    Self::Across => (w - 1 - x, y),
                    Self::Down => (x, h - 1 - y),
                    Self::Left => (h - 1 - y, x),
                    Self::Right => (y, w - 1 - x),
                };
                let pen = pixels.pen(mode, tile[from_y * width + from_x / across], (from_x % across) as u16);
                let byte = &mut turned[y * width + x / across];
                *byte = pixels.with_pen(mode, *byte, (x % across) as u16, pen);
            }
        }
        turned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same pens as cpclib's in the Gate Array's modes; what is written is read, any other pixel left.
    #[test]
    fn the_pens_of_a_byte() {
        use cpclib::image::pixels::{mode0, mode1, mode2};
        for byte in 0..=255u8 {
            let pens = |mode| (0..Pixels::GateArray.per_byte(mode)).map(|x| Pixels::GateArray.pen(mode, byte, x)).collect::<Vec<_>>();
            assert_eq!(pens(0), mode0::byte_to_pens(byte).iter().map(|pen| pen.number()).collect::<Vec<_>>());
            assert_eq!(pens(1), mode1::byte_to_pens(byte).iter().map(|pen| pen.number()).collect::<Vec<_>>());
            assert_eq!(pens(2), mode2::byte_to_pens(byte).iter().map(|pen| pen.number()).collect::<Vec<_>>());
            for pixels in Pixels::ALL {
                for mode in 0..4 {
                    for x in 0..pixels.per_byte(mode) {
                        let pen = byte % pixels.pens(mode);
                        let written = pixels.with_pen(mode, 0x5a, x, pen);
                        for other in 0..pixels.per_byte(mode) {
                            let expected = if other == x { pen } else { pixels.pen(mode, 0x5a, other) };
                            assert_eq!(pixels.pen(mode, written, other), expected, "{pixels:?} mode {mode}");
                        }
                    }
                }
            }
        }
        // the first pixel in the high bits
        assert_eq!((Pixels::Together.pen(0, 0xa3, 0), Pixels::Together.pen(0, 0xa3, 1)), (0xa, 3));
        assert_eq!((0..4).map(|x| Pixels::Together.pen(1, 0b00_01_10_11, x)).collect::<Vec<_>>(), [0, 1, 2, 3]);
        let shown = Pixels::Together.as_the_gate_array_s(1, 0b00_01_10_11);
        assert_eq!((0..4).map(|x| Pixels::GateArray.pen(1, shown, x)).collect::<Vec<_>>(), [0, 1, 2, 3]);
    }

    #[test]
    fn a_tile_is_turned() {
        // mode 2, 8 by 8: a dot at the top left, the next one on its right
        let tile = [0xc0, 0, 0, 0, 0, 0, 0, 0];
        let turned = |turn: Turn| turn.of(&tile, 1, Pixels::GateArray, 2);
        assert_eq!(turned(Turn::Across), [0x03, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(turned(Turn::Down), [0, 0, 0, 0, 0, 0, 0, 0xc0]);
        assert_eq!(turned(Turn::Right), [1, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(turned(Turn::Left), [0, 0, 0, 0, 0, 0, 0x80, 0x80]);
        for turn in [Turn::Across, Turn::Down, Turn::Left, Turn::Right] {
            let any: Vec<u8> = (0..32u8).map(|at| at.wrapping_mul(37)).collect();
            let four = (0..4).fold(any.clone(), |tile, _| turn.of(&tile, 4, Pixels::GateArray, 0));
            // (8 pixels by 8 lines)
            assert_eq!(four, any, "{turn:?}");
        }
    }
}
