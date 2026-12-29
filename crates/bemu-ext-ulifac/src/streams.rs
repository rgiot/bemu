//! What the ULIfAC's second chip holds beside the board's configuration and gives away byte by
//! byte: after a write of 80 to 84 to &EFxx, each read of &EFxx is the next byte.
//!
//! The card's ROM reads them so (|GALA, |PACMAN, |KGOR, |6128), with their lengths and where they
//! go; the chip's own program is not known. The games are files of bemu's ROMs
//! ([`bemu_base::roms`]), the firmware and the BASIC are the CPC 6128's own.

use bemu_base::roms;

/// A program the chip holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Stream {
    /// Pac-Man (T and T, 1986): &2730 bytes for &7F00.
    Pacman,
    /// Galachip (Chip, 1985): &27E5 bytes for &1388.
    Galachip,
    /// Killer Gorilla (Micro Power, 1984): &5B70 bytes for &4100.
    KillerGorilla,
    /// The firmware of the CPC 6128.
    Os6128,
    /// Locomotive BASIC 1.1.
    Basic6128,
}

impl Stream {
    /// The stream a write of `command` to &EFxx starts.
    pub fn of(command: u8) -> Option<Self> {
        Some(match command {
            80 => Self::Pacman,
            81 => Self::Galachip,
            82 => Self::KillerGorilla,
            83 => Self::Os6128,
            84 => Self::Basic6128,
            _ => return None,
        })
    }

    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::Pacman => roms::ULIFAC_PACMAN.get(),
            Self::Galachip => roms::ULIFAC_GALACHIP.get(),
            Self::KillerGorilla => roms::ULIFAC_KILLER_GORILLA.get(),
            Self::Os6128 => roms::OS6128.get(),
            Self::Basic6128 => roms::BASIC6128.get(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_stream_has_the_length_the_rom_reads() {
        let lengths = [80, 81, 82, 83, 84].map(|command| Stream::of(command).unwrap().bytes().len());
        assert_eq!(lengths, [0x2730, 0x27e5, 0x5b70, 0x4000, 0x4000]);
        assert_eq!((Stream::of(79), Stream::of(85)), (None, None));
    }
}
