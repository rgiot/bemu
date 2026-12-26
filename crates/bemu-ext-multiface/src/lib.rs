//! The cards whose red button stops the program for their own to run, on the expansion port: Romantic
//! Robot's [Multiface II](multiface) and Mirage Microcomputers' [Mirage Imager](mirage).

pub mod mirage;
pub mod multiface;

use bemu_chips::expansion_port::ExpansionDevice;

/// The size of their ROM and of their RAM.
pub const SIZE: usize = 0x2000;

/// A card with a program of 8K, and a button that stops the CPC's to run it.
pub trait StopCard: ExpansionDevice + Sized {
    const NAME: &'static str;

    /// The program bemu comes with, embedded packed and unpacked when first used.
    fn bundled_rom() -> &'static [u8];

    /// A card with `rom`, its program: 8K, or 8K after an AMSDOS header (a file saved on a CPC's
    /// disc).
    fn new(rom: &[u8]) -> Result<Self, String>;

    fn with_bundled_rom() -> Self {
        Self::new(Self::bundled_rom()).expect("the bundled ROM is 8K")
    }

    /// The red button. False, and nothing is done: a program it stopped is still to be given back.
    fn stop(&mut self) -> bool;

    /// A program it stopped is not given back yet.
    fn is_stopped(&self) -> bool;

    /// Its memory is in place of the CPC's, at &0000-&3FFF.
    fn is_paged(&self) -> bool;
}

/// A card's ROM: the machine's configuration, not in its state.
#[derive(Clone)]
pub(crate) struct Program(Box<[u8; SIZE]>);

impl Default for Program {
    fn default() -> Self {
        Self(Box::new([0; SIZE]))
    }
}

impl Program {
    /// The bytes of a file (see [`StopCard::new`]), for the card `name`.
    fn read(name: &str, file: &[u8]) -> Result<Self, String> {
        let program = match file.len() {
            SIZE => file,
            n if n == SIZE + 128 => &file[128..],
            n => return Err(format!("a {name}'s ROM is 8K, not {n} bytes")),
        };
        let mut rom = Self::default();
        rom.0.copy_from_slice(program);
        Ok(rom)
    }
}

impl std::ops::Index<usize> for Program {
    type Output = u8;

    fn index(&self, at: usize) -> &u8 {
        &self.0[at]
    }
}
