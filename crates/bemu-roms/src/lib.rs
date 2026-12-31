//! The ROMs embedded in the executable, named, so one file is enough to run everything:
//! `inner://NAME` stands for one of them wherever a ROM file is asked for.
//!
//! They are not bemu's: each belongs to its owner, on the terms that `NOTICE.md` (this crate's
//! licence file) tells of each. bemu's other crates hold none: this one alone carries them, and
//! those of the extensions only with the feature of each.
//!
//! The systems and the applications are each a CRO, which `build.rs` makes from the files of `roms/`:
//! its groups are the variants of one, and its ROMs say the slot they go in. Each is crunched in
//! one go: what the ROMs of a system share is there once. All are unpacked the
//! first time each is used, once: a machine pays for the ROMs it fits, not for all those the
//! executable carries.

use std::sync::OnceLock;

pub use cpclib_cro as cro;
use cro::{Cro, Group};

/// A 16K ROM.
pub type RomImage = [u8; 0x4000];

/// An embedded CRO, read when first asked for.
pub struct Archive {
    packed: &'static [u8],
    read: OnceLock<Cro>,
}

impl Archive {
    const fn new(packed: &'static [u8]) -> Self {
        Self { packed, read: OnceLock::new() }
    }

    pub fn cro(&'static self) -> &'static Cro {
        self.read.get_or_init(|| Cro::from_buffer(&unpacked(self.packed)).expect("an embedded CRO"))
    }

    pub fn group(&'static self, number: u32) -> &'static Group {
        self.cro().group(number).expect("a group of an embedded CRO")
    }

    /// The upper ROMs of the group `number`: the slot of each, and how `bemu_base::roms::load_rom` is given it.
    pub fn upper_roms(&'static self, number: u32) -> Vec<(u8, String)> {
        let roms = self.group(number).upper_roms();
        roms.map(|(slot, rom)| (slot as u8, format!("{SCHEME}{}", rom.name))).collect()
    }
}

/// The bytes of a file `build.rs` packed.
fn unpacked(packed: &[u8]) -> Vec<u8> {
    lz4_flex::decompress_size_prepended(packed).expect("an embedded file, packed by build.rs")
}

/// Where an embedded file is.
enum Source {
    /// Alone, packed by `build.rs`.
    Alone(&'static [u8]),
    /// The ROM of that name in a group.
    Rom(&'static Archive, u32, &'static str),
    /// A group, as the cartridge it is.
    Cartridge(&'static Archive, u32),
}

impl Source {
    fn bytes(&self) -> &'static [u8] {
        match self {
            Self::Alone(packed) => Box::leak(unpacked(packed).into_boxed_slice()),
            Self::Rom(archive, group, name) => {
                let rom = archive.group(*group).roms.iter().find(|rom| rom.name == *name);
                &rom.expect("a ROM of an embedded CRO").data
            }
            Self::Cartridge(archive, group) => {
                let mut bytes = Vec::new();
                let cartridge = archive.group(*group).to_cpr().expect("an embedded cartridge");
                cartridge.write_all(&mut bytes).expect("a write in memory");
                Box::leak(bytes.into_boxed_slice())
            }
        }
    }
}

/// An embedded file, packed: its bytes are unpacked when first asked for. It reads as the bytes
/// themselves (`ROM[at]`, `*ROM`, `ROM.len()`); [`Self::get`] gives them for as long as the
/// program runs.
pub struct Packed<T: ?Sized + 'static> {
    source: Source,
    unpacked: OnceLock<&'static T>,
    of: fn(&'static [u8]) -> &'static T,
}

/// An embedded 16K ROM.
pub type PackedRom = Packed<RomImage>;
/// An embedded file of any size (a cartridge).
pub type PackedFile = Packed<[u8]>;

impl<T: ?Sized> Packed<T> {
    /// The bytes, unpacked now if they were not yet.
    pub fn get(&self) -> &'static T {
        self.unpacked.get_or_init(|| (self.of)(self.source.bytes()))
    }
}

impl Packed<RomImage> {
    const fn rom(source: Source) -> Self {
        Self { source, unpacked: OnceLock::new(), of: |bytes| bytes.try_into().expect("a ROM is 16K") }
    }

    const fn of(archive: &'static Archive, group: u32, name: &'static str) -> Self {
        Self::rom(Source::Rom(archive, group, name))
    }
}

impl Packed<[u8]> {
    const fn file(source: Source) -> Self {
        Self { source, unpacked: OnceLock::new(), of: |bytes| bytes }
    }

    const fn cartridge(archive: &'static Archive, group: u32) -> Self {
        Self::file(Source::Cartridge(archive, group))
    }
}

impl<T: ?Sized> std::ops::Deref for Packed<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.get()
    }
}

/// An embedded CRO, one of `build.rs`.
macro_rules! archive {
    ($file:literal) => {
        Archive::new(include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".lz4")))
    };
}

/// An embedded 16K ROM of `roms/`.
macro_rules! rom {
    ($file:literal) => {
        Packed::rom(Source::Alone(include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".lz4"))))
    };
}

/// An embedded file of `roms/` of any size.
macro_rules! file {
    ($file:literal) => {
        Packed::file(Source::Alone(include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".lz4"))))
    };
}

/// The firmware, the BASIC and the AMSDOS of each CPC: 6128 (English, French, Spanish, Danish),
/// 664, 464 (English, French, Spanish, Danish).
pub static CPC: Archive = archive!("cpc.cro");
/// The system cartridges of the CPC+: English, French, Spanish.
pub static CPC_PLUS: Archive = archive!("cpcplus.cro");
/// The M4 board.
#[cfg(feature = "ext-m4")]
pub static M4_CRO: Archive = archive!("m4.cro");
/// RulezCharge.
#[cfg(feature = "ext-m4-wifi")]
pub static RULEZCHARGE_CRO: Archive = archive!("rulezcharge.cro");
/// ParaDOS.
#[cfg(feature = "os-parados")]
pub static PARADOS_CRO: Archive = archive!("parados.cro");
/// UniDOS and UniTools; its nodes for the Nova, the Albireo and the M4.
#[cfg(feature = "os-unidos")]
pub static UNIDOS_CRO: Archive = archive!("unidos.cro");
/// SymbOS: its ROMs; its cartridge for the CPC+.
#[cfg(feature = "os-symbos")]
pub static SYMBOS_CRO: Archive = archive!("symbos.cro");
/// Orgams.
#[cfg(feature = "app-orgams")]
pub static ORGAMS_CRO: Archive = archive!("orgams.cro");
/// The HxC manager.
#[cfg(feature = "app-hxc")]
pub static HXC_CRO: Archive = archive!("hxc.cro");
/// CATRUN.
#[cfg(feature = "app-catrun")]
pub static CATRUN_CRO: Archive = archive!("catrun.cro");
/// Vortex's RAM expansions: BOS 2.1 for the 464; for the 664; BOS 1.0.
#[cfg(feature = "ext-vortex")]
pub static VORTEX_CRO: Archive = archive!("vortex.cro");

pub static OS464: PackedRom = Packed::of(&CPC, 5, "os464");
pub static OS664: PackedRom = Packed::of(&CPC, 4, "os664");
pub static OS6128: PackedRom = Packed::of(&CPC, 0, "os6128");
pub static OS6128_AZERTY: PackedRom = Packed::of(&CPC, 1, "os6128_azerty");
/// The Spanish 6128's firmware (`s3`: QWERTY with ñ and Ñ, the peseta for the pound) and the
/// Danish one's (æ, ø, å for `{`, `|`, `}`; Æ, Ø, Å for `[`, `\`, `]`): the English ROM with
/// other key tables, a few characters redrawn and another start message.
pub static OS6128_ES: PackedRom = Packed::of(&CPC, 2, "os6128_es");
pub static OS6128_DK: PackedRom = Packed::of(&CPC, 3, "os6128_dk");
/// The French 464's firmware (AZERTY).
pub static OS464_FR: PackedRom = Packed::of(&CPC, 6, "os464_fr");
/// The Spanish 464's (its BASIC is the English one) and the Danish one's.
pub static OS464_ES: PackedRom = Packed::of(&CPC, 7, "os464_es");
pub static OS464_DK: PackedRom = Packed::of(&CPC, 8, "os464_dk");
pub static BASIC464: PackedRom = Packed::of(&CPC, 5, "basic464");
pub static BASIC664: PackedRom = Packed::of(&CPC, 4, "basic664");
pub static BASIC6128: PackedRom = Packed::of(&CPC, 0, "basic6128");
pub static BASIC6128_AZERTY: PackedRom = Packed::of(&CPC, 1, "basic6128_azerty");
/// The Spanish 6128's BASIC (two bytes from the English one; the Danish 6128 has the English
/// BASIC itself) and the French 464's.
pub static BASIC6128_ES: PackedRom = Packed::of(&CPC, 2, "basic6128_es");
pub static BASIC464_FR: PackedRom = Packed::of(&CPC, 6, "basic464_fr");
/// The Danish 464's BASIC (its version and its sum differ from the English one's).
pub static BASIC464_DK: PackedRom = Packed::of(&CPC, 8, "basic464_dk");
pub static AMSDOS: PackedRom = Packed::of(&CPC, 0, "amsdos");
/// The system cartridge of the 6128+ and 464+, that only starts BASIC (Logon System's "BASIC ONLY"
/// cartridges: the ROMs of the 6128 of the country and AMSDOS, without the original's menu and
/// Burnin' Rubber): the English one, the French one (AZERTY) and the Spanish one.
pub static PLUS_SYSTEM_UK: PackedFile = Packed::cartridge(&CPC_PLUS, 0);
pub static PLUS_SYSTEM_FR: PackedFile = Packed::cartridge(&CPC_PLUS, 1);
pub static PLUS_SYSTEM_ES: PackedFile = Packed::cartridge(&CPC_PLUS, 2);
/// The EPROM of the Amstrad DMP2000 printer (the Spanish one, from CPCWiki): its characters.
pub static DMP2000: PackedRom = rom!("dmp2000.rom");
/// The M4 board's ROM (Duke's M4ROM v2.0.8).
#[cfg(feature = "ext-m4")]
pub static M4: PackedRom = Packed::of(&M4_CRO, 0, "m4");
/// RulezCharge 0.9b3m4 for the M4 (CPCrulez): browses the SD card and downloads software from
/// cpcrulez.fr (its pages for the M4, m4.cpcrulez.fr), through the M4's WiFi. Started with |RZ.
/// Its file is 16383 bytes: one zero byte makes it the 16K of a ROM.
#[cfg(feature = "ext-m4-wifi")]
pub static RULEZCHARGE: PackedRom = Packed::of(&RULEZCHARGE_CRO, 0, "rulezcharge");
/// ParaDOS 1.2+, a DOS that takes AMSDOS's place in slot 7 and knows 400K discs.
#[cfg(feature = "os-parados")]
pub static PARADOS: PackedRom = Packed::of(&PARADOS_CRO, 0, "parados");
/// UniDOS 1.51 (Futurs') and its DOS nodes.
#[cfg(feature = "os-unidos")]
pub static UNIDOS: PackedRom = Packed::of(&UNIDOS_CRO, 0, "unidos");
#[cfg(feature = "os-unidos")]
pub static UNIDOS_NOVA: PackedRom = Packed::of(&UNIDOS_CRO, 1, "unidos-nova");
#[cfg(feature = "os-unidos")]
pub static UNIDOS_ALBIREO: PackedRom = Packed::of(&UNIDOS_CRO, 2, "unidos-albireo");
#[cfg(feature = "os-unidos")]
pub static UNIDOS_M4: PackedRom = Packed::of(&UNIDOS_CRO, 3, "unidos-m4");
#[cfg(feature = "os-unidos")]
pub static UNITOOLS: PackedRom = Packed::of(&UNIDOS_CRO, 0, "unitools");
/// SymbOS 4.0, its preview of 2025-03-04 (Prodatron / SymbiosiS): its ROM A (a background ROM, in a slot 1-15: `|SYM` boots
/// it) and its extension ROMs B, C and D, which A finds by their names wherever they are.
#[cfg(feature = "os-symbos")]
pub static SYMBOS_A: PackedRom = Packed::of(&SYMBOS_CRO, 0, "symbos-a");
#[cfg(feature = "os-symbos")]
pub static SYMBOS_B: PackedRom = Packed::of(&SYMBOS_CRO, 0, "symbos-b");
#[cfg(feature = "os-symbos")]
pub static SYMBOS_C: PackedRom = Packed::of(&SYMBOS_CRO, 0, "symbos-c");
#[cfg(feature = "os-symbos")]
pub static SYMBOS_D: PackedRom = Packed::of(&SYMBOS_CRO, 0, "symbos-d");
/// SymbOS 4.0's cartridge for the CPC Plus.
#[cfg(feature = "os-symbos")]
pub static SYMBOS_PLUS: PackedFile = Packed::cartridge(&SYMBOS_CRO, 1);
/// The 8K ROM of the Multiface Two.
pub static MULTIFACE2: PackedFile = file!("multiface2.rom");
/// The 8K ROM of the Mirage Imager.
pub static MIRAGE_IMAGER: PackedFile = file!("mirageimager.rom");
/// The 2K inside the SP0256-AL2: its allophones (the SSA-1, dk'tronics' speech synthesiser).
pub static SP0256_AL2: PackedFile = file!("sp0256-al2.rom");
/// Orgams (BDC/Madram & co), the assembler and its tools, beta L (2026-12-21).
#[cfg(feature = "app-orgams")]
pub static ORGAMS: PackedRom = Packed::of(&ORGAMS_CRO, 0, "orgams");
#[cfg(feature = "app-orgams")]
pub static ORGEXT: PackedRom = Packed::of(&ORGAMS_CRO, 0, "orgext");
#[cfg(feature = "app-orgams")]
pub static MONOGAMS: PackedRom = Packed::of(&ORGAMS_CRO, 0, "monogams");
#[cfg(feature = "app-orgams")]
pub static BRICBRAC: PackedRom = Packed::of(&ORGAMS_CRO, 0, "bricbrac");
#[cfg(feature = "app-orgams")]
pub static ORGASS: PackedRom = Packed::of(&ORGAMS_CRO, 0, "orgass");
/// The HxC manager 5.1 (NoRecess, after Jean-François Del Nero's), 2026-12-01: it chooses the discs
/// of a Gotek or of an HxC emulator from the CPC, |HXC.
#[cfg(feature = "app-hxc")]
pub static HXC: PackedRom = Packed::of(&HXC_CRO, 0, "hxc");
/// CATRUN 2.0 (NoRecess), 2026-12-01: the files of a disc in a list, the one chosen run (|CATRUN,
/// Ctrl+Tab, Shift+Tab on a 464).
#[cfg(feature = "app-catrun")]
pub static CATRUN: PackedRom = Packed::of(&CATRUN_CRO, 0, "catrun");

/// BOS 2.1 (1987), the ROM of Vortex's RAM expansions, for the CPC 464.
#[cfg(feature = "ext-vortex")]
pub static BOS21: PackedRom = Packed::of(&VORTEX_CRO, 0, "bos21");
/// BOS 2.1 for the CPC 664.
#[cfg(feature = "ext-vortex")]
pub static BOS21_664: PackedRom = Packed::of(&VORTEX_CRO, 1, "bos21_664");
/// BOS 1.0 (1985), for the CPC 464.
#[cfg(feature = "ext-vortex")]
pub static BOS10: PackedRom = Packed::of(&VORTEX_CRO, 2, "bos10");

/// The program of the ULIfAC's microcontroller, revision 5 (ikonsgr): the Intel HEX file as it is
/// distributed, with the card's Z80 ROM, its AMSDOS and PARADOS and their patches inside.
#[cfg(feature = "ext-ulifac")]
pub static ULIFAC_FIRMWARE: PackedFile = file!("ulifac5.hex");
/// The three games the ULIfAC's second chip holds, as its ROM loads them: Galachip (Chip, 1985;
/// |GALA, at &1388), Pac-Man (T and T, 1986; |PACMAN, at &7F00) and Killer Gorilla (Micro Power,
/// 1984; |KGOR, at &4100).
#[cfg(feature = "ext-ulifac")]
pub static ULIFAC_GALACHIP: PackedFile = file!("ulifac-galachip.bin");
#[cfg(feature = "ext-ulifac")]
pub static ULIFAC_PACMAN: PackedFile = file!("ulifac-pacman.bin");
#[cfg(feature = "ext-ulifac")]
pub static ULIFAC_KILLER_GORILLA: PackedFile = file!("ulifac-kgor.bin");

/// The name of the HxC manager's ROM.
pub const HXC_ROM: &str = "inner://hxc";
/// The name of CATRUN's ROM, and the slot it goes in: one the firmware of every model looks in (up
/// to 7 on a 464), under the other ROMs' as its author advises. SymbOS wants the same.
pub const CATRUN_ROM: &str = "inner://catrun";
pub const CATRUN_SLOT: u8 = 2;

/// An embedded ROM: its name, its bytes, what it is.
pub type Embedded = (&'static str, &'static PackedRom, &'static str);

/// The embedded ROMs (those of the extensions built in).
pub fn embedded_roms() -> Vec<Embedded> {
    #[allow(unused_mut)]
    let mut roms: Vec<Embedded> = vec![
        ("os464", &OS464, "CPC 464 firmware (lower ROM)"),
        ("os664", &OS664, "CPC 664 firmware (lower ROM)"),
        ("os6128", &OS6128, "CPC 6128 firmware (lower ROM)"),
        (
            "os6128_azerty",
            &OS6128_AZERTY,
            "CPC 6128 French firmware (lower ROM)",
        ),
        ("basic464", &BASIC464, "BASIC 1.0"),
        ("basic664", &BASIC664, "BASIC 1.1 (664)"),
        ("basic6128", &BASIC6128, "BASIC 1.1"),
        ("basic6128_azerty", &BASIC6128_AZERTY, "BASIC 1.1, French"),
        ("os6128_es", &OS6128_ES, "CPC 6128 Spanish firmware (lower ROM)"),
        ("basic6128_es", &BASIC6128_ES, "BASIC 1.1, Spanish"),
        ("os6128_dk", &OS6128_DK, "CPC 6128 Danish firmware (lower ROM; its BASIC is basic6128)"),
        ("os464_fr", &OS464_FR, "CPC 464 French firmware (lower ROM)"),
        ("basic464_fr", &BASIC464_FR, "BASIC 1.0, French"),
        ("os464_es", &OS464_ES, "CPC 464 Spanish firmware (lower ROM; its BASIC is basic464)"),
        ("os464_dk", &OS464_DK, "CPC 464 Danish firmware (lower ROM)"),
        ("basic464_dk", &BASIC464_DK, "BASIC 1.0, Danish"),
        ("amsdos", &AMSDOS, "AMSDOS"),
        (
            "dmp2000",
            &DMP2000,
            "the DMP2000 printer's EPROM (its characters)",
        ),
    ];
    #[cfg(feature = "ext-m4")]
    roms.push(("m4", &M4, "the M4 board's ROM v2.0.8"));
    #[cfg(feature = "ext-m4-wifi")]
    roms.push((
        "rulezcharge",
        &RULEZCHARGE,
        "RulezCharge 0.9b3m4, downloads from cpcrulez.fr (|RZ)",
    ));
    #[cfg(feature = "os-parados")]
    roms.push(("parados", &PARADOS, "ParaDOS 1.2+"));
    #[cfg(feature = "os-unidos")]
    roms.extend([
        ("unidos", &UNIDOS, "UniDOS 1.51"),
        ("unidos-nova", &UNIDOS_NOVA, "UniDOS node for the Nova"),
        (
            "unidos-albireo",
            &UNIDOS_ALBIREO,
            "UniDOS node for the Albireo",
        ),
        ("unidos-m4", &UNIDOS_M4, "UniDOS node for the M4"),
        ("unitools", &UNITOOLS, "UniDOS node UniTools"),
    ]);
    #[cfg(feature = "os-symbos")]
    roms.extend([
        ("symbos-a", &SYMBOS_A, "SymbOS 4.0, its ROM A (a background ROM: slot 1-15, |SYM)"),
        ("symbos-b", &SYMBOS_B, "SymbOS 4.0, its ROM B"),
        ("symbos-c", &SYMBOS_C, "SymbOS 4.0, its ROM C"),
        ("symbos-d", &SYMBOS_D, "SymbOS 4.0, its ROM D"),
    ]);
    #[cfg(feature = "app-orgams")]
    roms.extend([
        (
            "orgams",
            &ORGAMS,
            "Orgams, its base (a background ROM: slot 1-15)",
        ),
        ("orgext", &ORGEXT, "Orgams, its extension"),
        ("monogams", &MONOGAMS, "Orgams, its monitor"),
        (
            "bricbrac",
            &BRICBRAC,
            "Orgams, BricBrac (|BURN when in slot 1-15)",
        ),
        ("orgass", &ORGASS, "Orgams, Orgass"),
    ]);
    #[cfg(feature = "app-hxc")]
    roms.push(("hxc", &HXC, "HxC manager 5.1, the discs of a Gotek's USB key (|HXC)"));
    #[cfg(feature = "app-catrun")]
    roms.push(("catrun", &CATRUN, "CATRUN 2.0, runs a file chosen in the disc's list (|CATRUN)"));
    #[cfg(feature = "ext-vortex")]
    roms.extend([
        ("bos21", &BOS21, "BOS 2.1, the ROM of Vortex's RAM card for the CPC 464 (--vortex)"),
        ("bos21_664", &BOS21_664, "BOS 2.1, the ROM of Vortex's RAM card for the CPC 664 (--vortex)"),
        ("bos10", &BOS10, "BOS 1.0, the first ROM of Vortex's RAM card, for the CPC 464 (--vortex)"),
    ]);
    roms
}

/// What the name of an embedded file starts with.
pub const SCHEME: &str = "inner://";

/// An embedded ROM by name (`.rom` optional, case ignored).
pub fn embedded(name: &str) -> Option<&'static RomImage> {
    let name = name
        .strip_suffix(".rom")
        .or_else(|| name.strip_suffix(".ROM"))
        .unwrap_or(name);
    embedded_roms()
        .into_iter()
        .find(|(known, _, _)| known.eq_ignore_ascii_case(name))
        .map(|(_, rom, _)| rom.get())
}

/// The embedded ROMs that go in an upper slot: how `bemu_base::roms::load_rom` is given each, and what it is.
pub fn upper_roms() -> impl Iterator<Item = (String, &'static str)> {
    embedded_roms()
        .into_iter()
        // (BOS is the ROM of a card, which drives it: not one for a slot)
        .filter(|(name, _, _)| !name.starts_with("os") && !name.starts_with("bos") && *name != "dmp2000")
        .map(|(name, _, what)| (format!("{SCHEME}{name}"), what))
}

/// The names, one per line, with what each is.
pub fn listing() -> String {
    embedded_roms()
        .iter()
        .map(|(name, _, what)| format!("{SCHEME}{name:<16} {what}\n"))
        .collect()
}

/// The embedded CRO files, by name.
pub fn archives() -> Vec<(&'static str, &'static Archive)> {
    #[allow(unused_mut)]
    let mut archives: Vec<(&'static str, &'static Archive)> = vec![("cpc.cro", &CPC), ("cpcplus.cro", &CPC_PLUS)];
    #[cfg(feature = "ext-m4")]
    archives.push(("m4.cro", &M4_CRO));
    #[cfg(feature = "ext-m4-wifi")]
    archives.push(("rulezcharge.cro", &RULEZCHARGE_CRO));
    #[cfg(feature = "os-parados")]
    archives.push(("parados.cro", &PARADOS_CRO));
    #[cfg(feature = "os-unidos")]
    archives.push(("unidos.cro", &UNIDOS_CRO));
    #[cfg(feature = "os-symbos")]
    archives.push(("symbos.cro", &SYMBOS_CRO));
    #[cfg(feature = "app-orgams")]
    archives.push(("orgams.cro", &ORGAMS_CRO));
    #[cfg(feature = "app-hxc")]
    archives.push(("hxc.cro", &HXC_CRO));
    #[cfg(feature = "app-catrun")]
    archives.push(("catrun.cro", &CATRUN_CRO));
    #[cfg(feature = "ext-vortex")]
    archives.push(("vortex.cro", &VORTEX_CRO));
    archives
}

#[cfg(test)]
mod test {
    use super::*;

    /// Every static finds its ROM, every ROM of a system is a static, and nothing is wrong in the
    /// archives.
    #[test]
    fn the_archives_hold_the_embedded_roms() {
        for (name, rom, _) in embedded_roms() {
            assert_eq!(rom.get().len(), 0x4000, "{name}");
        }
        for (name, archive) in archives() {
            assert_eq!(archive.cro().problems(), [], "{name}");
            for group in archive.cro().groups.iter().filter(|group| !group.is_cartridge()) {
                for rom in &group.roms {
                    assert_eq!(embedded(&rom.name).map(|rom| &rom[..]), Some(&rom.data[..]), "{name}: {}", rom.name);
                }
            }
        }
        for (cartridge, os, basic) in [
            (&PLUS_SYSTEM_UK, &OS6128, &BASIC6128),
            (&PLUS_SYSTEM_FR, &OS6128_AZERTY, &BASIC6128_AZERTY),
            (&PLUS_SYSTEM_ES, &OS6128_ES, &BASIC6128_ES),
        ] {
            assert_eq!(cartridge.len(), 12 + 4 * (8 + 0x4000));
            assert!(cartridge[12 + 8..].starts_with(&os[..]));
            assert!(cartridge[12 + 0x4008 + 8..].starts_with(&basic[..]));
        }
        assert_eq!((MULTIFACE2.len(), MIRAGE_IMAGER.len(), SP0256_AL2.len()), (0x2000, 0x2000, 0x800));
    }
}
