//! What the ULIfAC's microcontroller answers to a read of a ROM: it holds the Z80 with /WAIT and
//! works the byte out, so what is read depends on what was read before.
//!
//! - The card's own ROM is &3A01 bytes, zeros up to &FBFF, then the EEPROM (&FC00 to &FFFF).
//!   Sixteen of its commands are a `JP &C000`: the read of the jump's last byte brings an overlay,
//!   which is then read whatever the address until the byte at its end offset is; the ROM comes
//!   back after it (or a second overlay: the file managers).
//! - The DOS ROM (AMSDOS or PARADOS) is read in its place where upper ROM 7 is selected in direct
//!   mode. The read of one of twelve addresses opens a window on a patch, which stays until its
//!   last byte is read: the cassette vectors, sent there by direct mode, then talk to the USB key.
//!
//! A read is any read: a fetch, an operand, the data of an `LD A,(HL)`. All of it is from the
//! PIC's code (`0x034A2` to `0x0406C`).

use crate::firmware::{Firmware, OVERLAYS, PATCHES, RETURNS, ROM_SIZE};

/// The offset the EEPROM is read from.
const EEPROM_AT: usize = 0x3c00;

/// What of the PIC's state a read depends on.
pub struct Reading<'a> {
    /// The "464 mode" (|464): the DOS ROM whole, whatever is selected.
    pub dos_only: bool,
    /// The DOS ROM is read in place of the card's (upper ROM 7 in direct mode).
    pub dos: bool,
    pub amsdos: bool,
    pub direct: bool,
    pub eeprom: &'a [u8],
}

/// Where the reads of the Z80 have brought the two ROMs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RomServer {
    /// The overlay read in place of the card's ROM.
    overlay: Option<u8>,
    /// The patch a window is open on, and the offset before the window's first byte.
    window: Option<(u8, u16)>,
}

impl RomServer {
    /// The card's ROM as it is after a reset.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn close_window(&mut self) {
        self.window = None;
    }

    /// Whether what a state says of it is there.
    pub fn is_sound(&self) -> bool {
        self.overlay().is_none_or(|number| number < OVERLAYS.len()) && self.window().is_none_or(|number| number < PATCHES.len())
    }

    pub fn overlay(&self) -> Option<usize> {
        self.overlay.map(usize::from)
    }

    pub fn window(&self) -> Option<usize> {
        self.window.map(|(patch, _)| usize::from(patch))
    }

    /// The byte a read of `offset` (0 to &3FFF) gets, and what the read brings.
    pub fn read(&mut self, firmware: &Firmware, reading: &Reading, offset: u16) -> u8 {
        let dos = firmware.dos(reading.amsdos)[usize::from(offset) % ROM_SIZE];
        if reading.dos_only {
            return dos;
        }
        // an open window is read first, whichever ROM is selected
        if let Some((number, before)) = self.window {
            let patch = firmware.patch(usize::from(number));
            let index = usize::from(offset.wrapping_sub(before));
            if !(1..=patch.len()).contains(&index) {
                return dos;
            }
            let fixed = PATCHES[usize::from(number)].direct;
            if index == patch.len() || fixed {
                self.window = None;
            }
            // (the two bytes of the PIC's own: any read after the first gives the second)
            return if fixed { patch[1] } else { patch[index - 1] };
        }
        if reading.dos {
            self.read_dos(firmware, reading, offset, dos)
        } else {
            self.read_own(firmware, reading, offset)
        }
    }

    fn read_own(&mut self, firmware: &Firmware, reading: &Reading, offset: u16) -> u8 {
        let at = usize::from(offset);
        let Some(number) = self.overlay else {
            // (the byte that brings an overlay is still the ROM's)
            self.overlay = OVERLAYS.iter().position(|overlay| overlay.trigger == offset).map(|number| number as u8);
            return match at {
                EEPROM_AT.. => reading.eeprom[at - EEPROM_AT],
                _ => firmware.rom().get(at).copied().unwrap_or(0),
            };
        };
        let overlay = &OVERLAYS[usize::from(number)];
        if offset == overlay.end {
            self.overlay = overlay.then.map(|next| next as u8);
        }
        firmware.overlay(usize::from(number)).get(at).copied().unwrap_or(0)
    }

    fn read_dos(&mut self, firmware: &Firmware, reading: &Reading, offset: u16, dos: u8) -> u8 {
        let opened = PATCHES.iter().position(|patch| patch.trigger == offset && (reading.direct || !patch.direct));
        if let Some(number) = opened {
            self.window = Some((number as u8, offset.wrapping_sub(1)));
            return firmware.patch(number)[0];
        }
        if reading.direct && RETURNS.contains(&offset) {
            return 0xc9;
        }
        dos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(eeprom: &[u8], dos: bool, direct: bool) -> Reading<'_> {
        Reading { dos_only: false, dos, amsdos: true, direct, eeprom }
    }

    #[test]
    fn the_rom_ends_with_zeros_and_the_eeprom() {
        let (firmware, mut eeprom) = (Firmware::embedded(), vec![0xff; 0x400]);
        (eeprom[0], eeprom[0x3ff]) = (0x12, 0x34);
        let mut server = RomServer::default();
        let mut read = |offset| server.read(&firmware, &reading(&eeprom, false, false), offset);
        assert_eq!([read(0), read(2), read(0x3a00), read(0x3a01), read(0x3bff)], [1, 5, 0xe9, 0, 0]);
        assert_eq!([read(0x3c00), read(0x3fff)], [0x12, 0x34]);
    }

    #[test]
    fn the_last_byte_of_a_jump_brings_an_overlay_until_its_end_is_read() {
        let (firmware, eeprom) = (Firmware::embedded(), vec![0xff; 0x400]);
        let mut server = RomServer::default();
        let mut read = |offset| server.read(&firmware, &reading(&eeprom, false, false), offset);
        // |HELP: JP &C000 at &C15B
        assert_eq!([read(0x15b), read(0x15c), read(0x15d)], [0xc3, 0x00, 0xc0]);
        let help = firmware.overlay(1);
        assert_eq!([read(0), read(1), read(0x15d), read(0x3c00)], [help[0], help[1], help[0x15d], 0]);
        assert_eq!(read(0x53), help[0x53], "its end");
        assert_eq!(read(0), 1, "the ROM again");
        // |FM comes in two parts
        read(0x175);
        assert_eq!(read(0x2f), firmware.overlay(9)[0x2f]);
        assert_eq!(read(0), firmware.overlay(16)[0]);
        assert_eq!(read(0x0d), firmware.overlay(16)[0x0d]);
        assert_eq!(read(4), 0xa5, "the ROM's table of names");
    }

    #[test]
    fn a_window_opens_on_a_patch_of_the_dos_rom_until_its_last_byte() {
        let (firmware, eeprom) = (Firmware::embedded(), vec![0xff; 0x400]);
        let dos = firmware.dos(true);
        let mut server = RomServer::default();
        let mut read = |offset, direct| server.read(&firmware, &reading(&eeprom, true, direct), offset);
        assert_eq!([read(0, true), read(0xd2f, true)], [dos[0], dos[0xd2f]]);
        // the entry of the cassette vectors: 28 bytes
        let entry = firmware.patch(0);
        assert_eq!([read(0xd30, true), read(0xd31, true)], [entry[0], entry[1]]);
        assert_eq!(read(0xd4c, true), dos[0xd4c], "outside the window: no other opens");
        assert_eq!(read(0xd4b, true), entry[27], "its last byte");
        assert_eq!(read(0xd31, true), dos[0xd31], "closed");
        // CAS IN OPEN's
        assert_eq!([read(0xd4c, true), read(0xd4f, true)], [0xf3, firmware.patch(1)[3]]);
        // the commands of the tape, and the two bytes at &C2AC, in direct mode only
        let mut server = RomServer::default();
        let mut read = |offset, direct| server.read(&firmware, &reading(&eeprom, true, direct), offset);
        assert_eq!([read(0x18, false), read(0x1b, false), read(0x2ac, false)], [dos[0x18], dos[0x1b], dos[0x2ac]]);
        assert_eq!([read(0x18, true), read(0x1b, true)], [0xc9, 0xc9]);
        assert_eq!([read(0x2ac, true), read(0x2ad, true), read(0x2ad, true)], [0x3f, 0xc9, dos[0x2ad]]);
    }

    #[test]
    fn the_464_mode_reads_the_dos_rom_whole() {
        let (firmware, eeprom) = (Firmware::embedded(), vec![0xff; 0x400]);
        let mut server = RomServer::default();
        let only = Reading { dos_only: true, dos: false, amsdos: false, direct: true, eeprom: &eeprom };
        assert_eq!(server.read(&firmware, &only, 0xd30), firmware.dos(false)[0xd30]);
        assert_eq!(server.window(), None);
    }
}
