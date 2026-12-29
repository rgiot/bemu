//! The program of the ULIfAC's microcontroller (a PIC18F47Q10), read from its Intel HEX file as
//! ikonsgr distributes it, for what it holds that the Z80 reads: the card's ROM, the programs
//! that take its place ("overlays"), AMSDOS and PARADOS, and what replaces parts of them in direct
//! mode ("patches"). The PIC's own code is not run: [`crate::pic`] does what it does.
//!
//! The tables are where revision 5 (`ULIFAC_5.hex`) has them. Another file is taken when its
//! tables are at the same places, which [`Firmware::from_hex`] checks by what they begin with.

use std::sync::{Arc, OnceLock};

/// The PIC's program memory.
const FLASH: usize = 0x2_0000;
pub const ROM_SIZE: usize = 0x4000;

/// The card's own ROM: where it is in the flash, and its length (&C000 to &FA00).
const ROM: (usize, usize) = (0x1_8905, 0x3a01);
const AMSDOS: usize = 0x0_435f;
const PARADOS: usize = 0x1_22e5;

/// A program that takes the place of the card's ROM: read from &C000 once the last byte of its
/// command's `JP &C000` was read, until the byte at `end` is.
pub struct Overlay {
    /// The offset in the ROM whose read brings it.
    pub trigger: u16,
    table: (usize, usize),
    /// The last offset read from it.
    pub end: u16,
    /// The overlay that follows it, in place of the ROM (the file managers come in two parts).
    pub then: Option<usize>,
}

/// The overlays, by the order of their commands' jumps at &C158: |TER, |HELP, |GALA, |PACMAN,
/// |KGOR, |WF, |FORMAT, |DISK, |SET, |FM, |FSM, |ROM, |DIA, |R, |COM, |FMG; then the second parts
/// of |FM and |FSM. (Zeros are read after the last byte of each, and |R's program needs one. The
/// table ends where the function that reads the next one starts: `MOVFF 7,5`, &07 &C0.)
pub const OVERLAYS: [Overlay; 18] = [
    Overlay { trigger: 0x015a, table: (0x1_dddb, 0x6d3), end: 0x2b, then: None },
    Overlay { trigger: 0x015d, table: (0x1_08f3, 0xf91), end: 0x53, then: None },
    Overlay { trigger: 0x0160, table: (0x1_0349, 0x75), end: 0x3e, then: None },
    Overlay { trigger: 0x0163, table: (0x1_223d, 0x75), end: 0x3e, then: None },
    Overlay { trigger: 0x0166, table: (0x1_084b, 0x75), end: 0x3e, then: None },
    Overlay { trigger: 0x0169, table: (0x1_cc15, 0xc67), end: 0x34, then: None },
    Overlay { trigger: 0x016c, table: (0x0_fc9b, 0x23d), end: 0x18, then: None },
    Overlay { trigger: 0x016f, table: (0x1_03f1, 0x405), end: 0x0d, then: None },
    Overlay { trigger: 0x0172, table: (0x1_c74d, 0x463), end: 0x2b, then: None },
    Overlay { trigger: 0x0175, table: (0x0_cc5b, 0x21b), end: 0x2f, then: Some(16) },
    Overlay { trigger: 0x0178, table: (0x0_cc5b, 0x21b), end: 0x2f, then: Some(17) },
    Overlay { trigger: 0x017b, table: (0x1_682f, 0x2071), end: 0x36, then: None },
    Overlay { trigger: 0x017e, table: (0x0_9559, 0x3681), end: 0x36, then: None },
    Overlay { trigger: 0x0181, table: (0x1_c36b, 0x10d), end: 0x36, then: None },
    Overlay { trigger: 0x0184, table: (0x0_9243, 0x2b1), end: 0x2c, then: None },
    Overlay { trigger: 0x0187, table: (0x0_ff3d, 0x3b7), end: 0x0d, then: None },
    Overlay { trigger: 0xffff, table: (0x0_cedb, 0x14a3), end: 0x0d, then: None },
    Overlay { trigger: 0xffff, table: (0x0_e3e3, 0x1853), end: 0x0d, then: None },
];

/// A part of the DOS ROM replaced in direct mode: from the read of `trigger` (an offset in the
/// ROM) until its last byte is read.
pub struct Patch {
    pub trigger: u16,
    /// None: the two bytes the PIC's code gives itself ([`SET_CARRY_AND_RETURN`]).
    table: Option<(usize, usize)>,
    /// In direct mode only (the others: whenever the DOS ROM is the card's).
    pub direct: bool,
}

/// `CCF : RET` at &C2AC in direct mode.
const SET_CARRY_AND_RETURN: [u8; 2] = [0x3f, 0xc9];

/// The patches: the entry of the cassette vectors (&CD30), CAS IN OPEN, IN CLOSE, IN CHAR, IN
/// DIRECT, TEST EOF, OUT OPEN, OUT CLOSE, OUT CHAR, OUT DIRECT, CATALOG, and two bytes at &C2AC.
pub const PATCHES: [Patch; 12] = [
    Patch { trigger: 0x0d30, table: Some((0x1_d8cf, 0x1c)), direct: false },
    Patch { trigger: 0x0d4c, table: Some((0x0_886b, 0x2f9)), direct: false },
    Patch { trigger: 0x0d4f, table: Some((0x0_880b, 0x2c)), direct: false },
    Patch { trigger: 0x0d55, table: Some((0x0_873b, 0xac)), direct: false },
    Patch { trigger: 0x0d58, table: Some((0x0_8571, 0x112)), direct: false },
    Patch { trigger: 0x0d5e, table: Some((0x0_86d9, 0x3e)), direct: false },
    Patch { trigger: 0x0d61, table: Some((0x0_9137, 0xbc)), direct: false },
    Patch { trigger: 0x0d64, table: Some((0x0_8d87, 0x47)), direct: false },
    Patch { trigger: 0x0d6a, table: Some((0x0_8bc9, 0x169)), direct: false },
    Patch { trigger: 0x0d6d, table: Some((0x0_8e01, 0x2e1)), direct: false },
    Patch { trigger: 0x0d70, table: Some((0x0_8511, 0x2c)), direct: false },
    Patch { trigger: 0x02ac, table: None, direct: true },
];

/// The offsets of the DOS ROM that read `RET` in direct mode: |TAPE.IN and |TAPE.OUT do nothing.
pub const RETURNS: [u16; 2] = [0x0018, 0x001b];

/// The PIC's program.
#[derive(Debug)]
pub struct Firmware {
    flash: Vec<u8>,
}

impl Firmware {
    /// The one bemu comes with: revision 5.
    pub fn embedded() -> Arc<Firmware> {
        static EMBEDDED: OnceLock<Arc<Firmware>> = OnceLock::new();
        EMBEDDED
            .get_or_init(|| {
                let hex = String::from_utf8_lossy(bemu_base::roms::ULIFAC_FIRMWARE.get());
                Arc::new(Firmware::from_hex(&hex).expect("the embedded firmware of the ULIfAC"))
            })
            .clone()
    }

    /// The program of an Intel HEX file (the records 00, 01, 02 and 04; what is above the
    /// program memory, the configuration words, is left out).
    pub fn from_hex(hex: &str) -> Result<Self, String> {
        let mut flash = vec![0xff; FLASH];
        let mut base = 0;
        for (number, line) in hex.lines().enumerate().map(|(at, line)| (at + 1, line.trim())) {
            if line.is_empty() {
                continue;
            }
            let record = line
                .strip_prefix(':')
                .filter(|digits| digits.len() % 2 == 0 && digits.bytes().all(|digit| digit.is_ascii_hexdigit()))
                .and_then(|digits| {
                    (0..digits.len()).step_by(2).map(|at| u8::from_str_radix(&digits[at..at + 2], 16).ok()).collect()
                })
                .filter(|bytes: &Vec<u8>| bytes.len() >= 5 && bytes.len() == usize::from(bytes[0]) + 5)
                .filter(|bytes| bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) == 0)
                .ok_or_else(|| format!("line {number}: not a record of an Intel HEX file"))?;
            let (address, data) = (usize::from(record[1]) << 8 | usize::from(record[2]), &record[4..record.len() - 1]);
            match (record[3], data) {
                (0, data) => {
                    if let Some(place) = flash.get_mut(base + address..base + address + data.len()) {
                        place.copy_from_slice(data);
                    }
                }
                (1, _) => break,
                (2, &[high, low]) => base = (usize::from(high) << 8 | usize::from(low)) << 4,
                (4, &[high, low]) => base = (usize::from(high) << 8 | usize::from(low)) << 16,
                // (3 and 5: where a program starts, which a PIC has no use for)
                (3 | 5, _) => {}
                (kind, _) => return Err(format!("line {number}: a record {kind:02X} is not of an Intel HEX file")),
            }
        }
        let firmware = Self { flash };
        firmware.check()?;
        Ok(firmware)
    }

    /// The tables are where revision 5 has them: three ROMs, the card's with its name, and the
    /// patches with the first byte the PIC's code gives for each.
    fn check(&self) -> Result<(), String> {
        const FIRST: [u8; 12] = [0xfd, 0xf3, 0x3e, 0xc5, 0xe5, 0xc5, 0xaf, 0x3e, 0xd5, 0xf3, 0x21, 0x3f];
        let roms = [self.rom(), self.dos(true), self.dos(false)].iter().all(|rom| rom[0] == 1);
        let named = self.rom()[0xa5..].starts_with(b"USIF ");
        let patched = (0..PATCHES.len()).zip(FIRST).all(|(patch, first)| self.patch(patch)[0] == first);
        if roms && named && patched {
            Ok(())
        } else {
            Err("not the ULIfAC's firmware as its revision 5 lays it out (ULIFAC_5.hex)".to_owned())
        }
    }

    fn table(&self, (at, length): (usize, usize)) -> &[u8] {
        &self.flash[at..at + length]
    }

    /// The card's ROM: &3A01 bytes, zeros after them.
    pub fn rom(&self) -> &[u8] {
        self.table(ROM)
    }

    /// AMSDOS, or PARADOS.
    pub fn dos(&self, amsdos: bool) -> &[u8] {
        self.table((if amsdos { AMSDOS } else { PARADOS }, ROM_SIZE))
    }

    pub fn overlay(&self, number: usize) -> &[u8] {
        self.table(OVERLAYS[number].table)
    }

    pub fn patch(&self, number: usize) -> &[u8] {
        PATCHES[number].table.map_or(&SET_CARRY_AND_RETURN, |table| self.table(table))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_file_has_the_roms_and_their_parts() {
        let firmware = Firmware::embedded();
        assert_eq!(&firmware.rom()[..4], [1, 0, 5, 0]);
        // the power-up entry, and the commands that bring an overlay
        assert_eq!(&firmware.rom()[0x155..0x15b], [0xc3, 0x2b, 0xf4, 0xc3, 0x00, 0xc0]);
        assert!(firmware.dos(true).windows(6).any(|name| name == b"CPM RO"));
        assert!(firmware.dos(false).windows(7).any(|name| name == b"PARADOS" || name == b"ParaDOS"));
        // |GALA asks the second chip for the game
        assert_eq!(&firmware.overlay(2)[..5], [0x01, 0x51, 0xef, 0xed, 0x49]);
        assert_eq!(firmware.patch(11), [0x3f, 0xc9]);
        // |R's BASIC program ends with the spaces of its last line
        assert_eq!(firmware.overlay(13).last(), Some(&b' '));
        for overlay in &OVERLAYS {
            assert!(usize::from(overlay.end) < overlay.table.1);
        }
    }

    #[test]
    fn a_file_that_is_not_the_firmware_is_refused() {
        assert!(Firmware::from_hex(":00000001FF\r\n").unwrap_err().contains("revision 5"));
        assert!(Firmware::from_hex("hello").unwrap_err().contains("line 1"));
        assert!(Firmware::from_hex(":0100000001FF\n").unwrap_err().contains("line 1"), "its sum");
        assert!(Firmware::from_hex(":020000040001F9\n:00000001FF\n").is_err());
    }
}
