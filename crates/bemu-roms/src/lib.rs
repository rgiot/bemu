//! The ROMs embedded in the executable, named, so one file is enough to run everything:
//! `inner://NAME` stands for one of them wherever a ROM file is asked for.
//!
//! They are not bemu's: each belongs to its owner, on the terms that `NOTICE.md` (this crate's
//! licence file) tells of each. bemu's other crates hold none: this one alone carries them, and
//! those of the extensions only with the feature of each.
//!
//! They are embedded packed (lz4, by `build.rs`: the 16K of a ROM are 9 to 12K packed, a system
//! cartridge's 128K about 40K) and unpacked the first time each is used, once: a machine pays for
//! the ROMs it fits, not for the forty the executable carries.

use std::sync::OnceLock;

/// A 16K ROM.
pub type RomImage = [u8; 0x4000];

/// An embedded file, packed: its bytes are unpacked when first asked for. It reads as the bytes
/// themselves (`ROM[at]`, `*ROM`, `ROM.len()`); [`Self::get`] gives them for as long as the
/// program runs.
pub struct Packed<T: ?Sized + 'static> {
    packed: &'static [u8],
    unpacked: OnceLock<&'static T>,
    unpack: fn(Vec<u8>) -> &'static T,
}

/// An embedded 16K ROM.
pub type PackedRom = Packed<RomImage>;
/// An embedded file of any size (a cartridge).
pub type PackedFile = Packed<[u8]>;

impl<T: ?Sized> Packed<T> {
    /// The bytes, unpacked now if they were not yet.
    pub fn get(&self) -> &'static T {
        self.unpacked.get_or_init(|| {
            let bytes = lz4_flex::decompress_size_prepended(self.packed).expect("an embedded file, packed by build.rs");
            (self.unpack)(bytes)
        })
    }
}

impl Packed<RomImage> {
    const fn rom(packed: &'static [u8]) -> Self {
        Self {
            packed,
            unpacked: OnceLock::new(),
            unpack: |bytes| {
                let rom: Box<RomImage> = bytes.into_boxed_slice().try_into().expect("a ROM is 16K");
                Box::leak(rom)
            },
        }
    }
}

impl Packed<[u8]> {
    const fn file(packed: &'static [u8]) -> Self {
        Self {
            packed,
            unpacked: OnceLock::new(),
            unpack: |bytes| Box::leak(bytes.into_boxed_slice()),
        }
    }
}

impl<T: ?Sized> std::ops::Deref for Packed<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.get()
    }
}

/// An embedded 16K ROM of `roms/`.
macro_rules! rom {
    ($file:literal) => {
        Packed::rom(include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".lz4")))
    };
}

/// An embedded file of `roms/` of any size.
macro_rules! file {
    ($file:literal) => {
        Packed::file(include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".lz4")))
    };
}

pub static OS464: PackedRom = rom!("os464.rom");
pub static OS664: PackedRom = rom!("os664.rom");
pub static OS6128: PackedRom = rom!("os6128.rom");
pub static OS6128_AZERTY: PackedRom = rom!("os6128_azerty.rom");
/// The Spanish 6128's firmware (`s3`: QWERTY with ñ and Ñ, the peseta for the pound) and the
/// Danish one's (æ, ø, å for `{`, `|`, `}`; Æ, Ø, Å for `[`, `\`, `]`): the English ROM with
/// other key tables, a few characters redrawn and another start message.
pub static OS6128_ES: PackedRom = rom!("os6128_es.rom");
pub static OS6128_DK: PackedRom = rom!("os6128_dk.rom");
/// The French 464's firmware (AZERTY).
pub static OS464_FR: PackedRom = rom!("os464_fr.rom");
pub static BASIC464: PackedRom = rom!("basic464.rom");
pub static BASIC664: PackedRom = rom!("basic664.rom");
pub static BASIC6128: PackedRom = rom!("basic6128.rom");
pub static BASIC6128_AZERTY: PackedRom = rom!("basic6128_azerty.rom");
/// The Spanish 6128's BASIC (two bytes from the English one; the Danish 6128 has the English
/// BASIC itself) and the French 464's.
pub static BASIC6128_ES: PackedRom = rom!("basic6128_es.rom");
pub static BASIC464_FR: PackedRom = rom!("basic464_fr.rom");
pub static AMSDOS: PackedRom = rom!("amsdos.rom");
/// The system cartridge of the 6128+ and 464+ (firmware, BASIC, AMSDOS), with the English firmware,
/// and with the French one (AZERTY). Its f1/f2 menu (Amstrad BASIC / Burnin' Rubber) is skipped:
/// the routine at &CDD7 of its page 3 starts BASIC directly (`ld hl,0 : jp &BD16`, what f1 does).
/// `plus_system_*.cpr` are the original cartridges, with the menu.
pub static PLUS_SYSTEM_UK: PackedFile = file!("plus_basic_uk.cpr");
pub static PLUS_SYSTEM_FR: PackedFile = file!("plus_basic_fr.cpr");
/// The Spanish one (`Amstrad_s4`), its menu skipped by the same five bytes.
pub static PLUS_SYSTEM_ES: PackedFile = file!("plus_basic_es.cpr");
/// The EPROM of the Amstrad DMP2000 printer (the Spanish one, from CPCWiki): its characters.
pub static DMP2000: PackedRom = rom!("dmp2000.rom");
/// The M4 board's ROM (Duke's M4ROM v2.0.8).
#[cfg(feature = "ext-m4")]
pub static M4: PackedRom = rom!("m4rom.rom");
/// RulezCharge 0.9b3m4 for the M4 (CPCrulez): browses the SD card and downloads software from
/// cpcrulez.fr (its pages for the M4, m4.cpcrulez.fr), through the M4's WiFi. Started with |RZ.
/// The file is 16383 bytes: one zero byte makes it the 16K of a ROM.
#[cfg(feature = "ext-m4-wifi")]
pub static RULEZCHARGE: PackedRom = rom!("rulezcharge.rom");
/// UniDOS 1.51 (Futurs') and its DOS nodes.
/// ParaDOS 1.2+, a DOS that takes AMSDOS's place in slot 7 and knows 400K discs.
#[cfg(feature = "os-parados")]
pub static PARADOS: PackedRom = rom!("parados.rom");
#[cfg(feature = "os-unidos")]
pub static UNIDOS: PackedRom = rom!("unidos.rom");
#[cfg(feature = "os-unidos")]
pub static UNIDOS_NOVA: PackedRom = rom!("unidos-nova.rom");
#[cfg(feature = "os-unidos")]
pub static UNIDOS_ALBIREO: PackedRom = rom!("unidos-albireo.rom");
#[cfg(feature = "os-unidos")]
pub static UNIDOS_M4: PackedRom = rom!("unidos-m4.rom");
#[cfg(feature = "os-unidos")]
pub static UNITOOLS: PackedRom = rom!("unitools.rom");
/// SymbOS 4.0, its preview of 2025-03-04 (Prodatron / SymbiosiS): its ROM A (a background ROM, in a slot 1-15: `|SYM` boots
/// it) and its extension ROMs B, C and D, which A finds by their names wherever they are.
#[cfg(feature = "os-symbos")]
pub static SYMBOS_A: PackedRom = rom!("symbos-a.rom");
#[cfg(feature = "os-symbos")]
pub static SYMBOS_B: PackedRom = rom!("symbos-b.rom");
#[cfg(feature = "os-symbos")]
pub static SYMBOS_C: PackedRom = rom!("symbos-c.rom");
#[cfg(feature = "os-symbos")]
pub static SYMBOS_D: PackedRom = rom!("symbos-d.rom");
/// SymbOS 4.0's cartridge for the CPC Plus.
#[cfg(feature = "os-symbos")]
pub static SYMBOS_PLUS: PackedFile = file!("symbos-plus.cpr");
/// The 8K ROM of the Multiface Two.
pub static MULTIFACE2: PackedFile = file!("multiface2.rom");
/// The 8K ROM of the Mirage Imager.
pub static MIRAGE_IMAGER: PackedFile = file!("mirageimager.rom");
/// The 2K inside the SP0256-AL2: its allophones (the SSA-1, dk'tronics' speech synthesiser).
pub static SP0256_AL2: PackedFile = file!("sp0256-al2.rom");
/// Orgams (BDC/Madram & co), the assembler and its tools, beta L (2026-12-21).
#[cfg(feature = "app-orgams")]
pub static ORGAMS: PackedRom = rom!("orgams.rom");
#[cfg(feature = "app-orgams")]
pub static ORGEXT: PackedRom = rom!("orgext.rom");
#[cfg(feature = "app-orgams")]
pub static MONOGAMS: PackedRom = rom!("monogams.rom");
#[cfg(feature = "app-orgams")]
pub static BRICBRAC: PackedRom = rom!("bricbrac.rom");
#[cfg(feature = "app-orgams")]
pub static ORGASS: PackedRom = rom!("orgass.rom");
/// The HxC manager 5.1 (NoRecess, after Jean-François Del Nero's), 2026-12-01: it chooses the discs
/// of a Gotek or of an HxC emulator from the CPC, |HXC.
#[cfg(feature = "app-hxc")]
pub static HXC: PackedRom = rom!("hxc.rom");
/// CATRUN 2.0 (NoRecess), 2026-12-01: the files of a disc in a list, the one chosen run (|CATRUN,
/// Ctrl+Tab, Shift+Tab on a 464).
#[cfg(feature = "app-catrun")]
pub static CATRUN: PackedRom = rom!("catrun.rom");

/// BOS 2.1 (1987), the ROM of Vortex's RAM expansions, for the CPC 464.
#[cfg(feature = "ext-vortex")]
pub static BOS21: PackedRom = rom!("bos21.rom");
/// BOS 2.1 for the CPC 664.
#[cfg(feature = "ext-vortex")]
pub static BOS21_664: PackedRom = rom!("bos21_664.rom");
/// BOS 1.0 (1985), for the CPC 464.
#[cfg(feature = "ext-vortex")]
pub static BOS10: PackedRom = rom!("bos10.rom");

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

const SCHEME: &str = "inner://";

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

/// The embedded ROMs that go in an upper slot: how [`load_rom`] is given each, and what it is.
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

/// A ROM: `inner://NAME`, an embedded one, or a file.
pub fn load_rom(spec: &str) -> Result<Vec<u8>, String> {
    match spec.strip_prefix(SCHEME) {
        Some(name) => embedded(name)
            .map(|rom| rom.to_vec())
            .ok_or_else(|| format!("{spec}: no such embedded ROM; there are:\n{}", listing())),
        None => std::fs::read(spec).map_err(|e| format!("{spec}: {e}")),
    }
}

#[cfg(all(test, feature = "os-unidos"))]
mod test {
    use super::*;

    #[test]
    fn embedded_roms_by_name_or_files() {
        let unidos = load_rom("inner://unidos").unwrap();
        assert_eq!((unidos.len(), unidos[0]), (0x4000, 1), "a background ROM");
        assert_eq!(
            load_rom("inner://UNIDOS-NOVA.ROM").unwrap()[0],
            2,
            "a node: an extension ROM"
        );
        let error = load_rom("inner://nothing").unwrap_err();
        assert!(error.contains("inner://unitools"), "{error}");
        let path = std::env::temp_dir().join(format!("bemu-rom-{}.rom", std::process::id()));
        std::fs::write(&path, [1, 2, 3]).unwrap();
        assert_eq!(load_rom(path.to_str().unwrap()).unwrap(), vec![1, 2, 3]);
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod packed_test {
    /// What the executable unpacks is what `roms/` holds.
    #[test]
    fn the_embedded_roms_unpack_to_their_files() {
        let roms = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("roms");
        let files: [(&super::PackedRom, &str); 8] = [
            (&super::OS464, "os464.rom"),
            (&super::OS6128, "os6128.rom"),
            (&super::OS6128_AZERTY, "os6128_azerty.rom"),
            (&super::OS6128_ES, "os6128_es.rom"),
            (&super::OS6128_DK, "os6128_dk.rom"),
            (&super::OS464_FR, "os464_fr.rom"),
            (&super::BASIC6128_ES, "basic6128_es.rom"),
            (&super::BASIC464_FR, "basic464_fr.rom"),
        ];
        for (rom, file) in files {
            let bytes = std::fs::read(roms.join(file)).unwrap();
            assert_eq!(&rom.get()[..], &bytes[..], "{file}");
        }
        for (rom, file) in [
            (super::MULTIFACE2.get(), "multiface2.rom"),
            (super::MIRAGE_IMAGER.get(), "mirageimager.rom"),
            (super::SP0256_AL2.get(), "sp0256-al2.rom"),
        ] {
            assert_eq!(rom, &std::fs::read(roms.join(file)).unwrap()[..], "{file}");
        }
        let cartridge = std::fs::read(roms.join("plus_basic_es.cpr")).unwrap();
        assert_eq!(super::PLUS_SYSTEM_ES.get(), &cartridge[..]);
    }
}
