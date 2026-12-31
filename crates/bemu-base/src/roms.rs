//! The ROMs a machine is given by name. Those embedded in the executable (`inner://NAME`) are in the
//! `bemu-roms` crate, which alone carries them; the others are files, a CRO's ROMs among them:
//!
//! - `set.cro#1`: the group 1 of a CRO (its first one when no number is told);
//! - `set.cro#1:2`: the ROM 2 of that group, counted from 0, or `set.cro#1:AMSDOS`, by its name.
//!
//! The CRO files embedded are named the same way: `inner://orgams.cro`.

pub use bemu_roms::*;
use bemu_roms::cro::{Cro, Group, Rom, RomKind};

/// The slot the HxC manager's ROM ([`HXC_ROM`]) goes in: one the firmware of `model` looks in for
/// commands: up to 7 on a 464 (RulezCharge, for the M4, wants the same), 15 on the others.
pub fn hxc_slot(model: crate::model::CpcModel) -> u8 {
    if model == crate::model::CpcModel::Cpc464 { 5 } else { 9 }
}

/// Whether `name` (without what follows a `#`) is a CRO's, by its extension.
fn is_cro_name(name: &str) -> bool {
    name.len() > 4 && name.get(name.len() - 4..).is_some_and(|end| end.eq_ignore_ascii_case(".cro"))
}

/// The file of `spec`, and what follows its `#` when it is a CRO.
pub fn split_cro(spec: &str) -> (&str, Option<&str>) {
    match spec.rsplit_once('#') {
        Some((file, chosen)) if is_cro_name(file) => (file, Some(chosen)),
        _ => (spec, None),
    }
}

/// Whether `spec` is a CRO, or a part of one.
pub fn is_cro(spec: &str) -> bool {
    is_cro_name(split_cro(spec).0)
}

/// The group a CRO's `chosen` (what follows the `#`: `1`, `1:2`) tells; the one to start with when
/// it tells none.
pub fn chosen_group<'a>(cro: &'a Cro, chosen: Option<&str>) -> Result<&'a Group, String> {
    let number = chosen.map(|chosen| chosen.split_once(':').map_or(chosen, |(group, _)| group));
    let group = match number {
        None => cro.first_group(),
        Some(number) => crate::numbers::parse(number).and_then(|number| cro.group(number)),
    };
    group.ok_or_else(|| format!("no group {} in it; there are:\n{}", number.unwrap_or_default(), groups(cro)))
}

/// The groups of a CRO, one per line.
pub fn groups(cro: &Cro) -> String {
    cro.groups.iter().map(|group| format!("#{} {}\n", group.number, group.title())).collect()
}

/// What a ROM of a CRO is, for a list.
pub fn describe(rom: &Rom) -> String {
    let name = if rom.name.is_empty() { "a ROM" } else { &rom.name };
    match rom.kind {
        Some(RomKind::Low) => format!("{name} (lower ROM)"),
        Some(RomKind::High) => format!("{name} (upper ROM {})", rom.logical.unwrap_or(0)),
        Some(RomKind::Multiface2) => format!("{name} (Multiface II)"),
        _ => format!("{name} (page)"),
    }
}

/// Every ROM of the CRO `file`: how [`load_rom`] is given each, and what it is.
pub fn roms_of(file: &str, cro: &Cro) -> Vec<(String, String)> {
    let several = cro.groups.len() > 1;
    let of = |group: &Group| -> Vec<_> {
        let before = if several { format!("{}: ", group.title()) } else { String::new() };
        let roms = group.roms.iter().enumerate();
        roms.map(|(rank, rom)| (format!("{file}#{}:{rank}", group.number), format!("{before}{}", describe(rom)))).collect()
    };
    cro.groups.iter().flat_map(of).collect()
}

/// The ROM of a CRO that `chosen` tells, or its only one.
fn chosen_rom<'a>(file: &str, cro: &'a Cro, chosen: Option<&str>) -> Result<&'a Rom, String> {
    let group = chosen_group(cro, chosen)?;
    let rom = match chosen.and_then(|chosen| chosen.split_once(':')) {
        Some((_, rom)) => {
            let named = || group.roms.iter().find(|known| known.name.eq_ignore_ascii_case(rom));
            named().or_else(|| group.roms.get(crate::numbers::parse(rom)? as usize))
        }
        None => match &group.roms[..] {
            [only] if chosen.is_some() || cro.groups.len() == 1 => Some(only),
            _ => None,
        },
    };
    rom.ok_or_else(|| {
        let roms = roms_of(file, cro);
        let roms: String = roms.iter().map(|(spec, what)| format!("{spec} {what}\n")).collect();
        match chosen.and_then(|chosen| chosen.split_once(':')) {
            Some((_, rom)) => format!("{file}: no ROM {rom} in this group; there are:\n{roms}"),
            None => format!("{file}: which of its ROMs? There are:\n{roms}"),
        }
    })
}

/// The CRO `file` (without what follows a `#`): one of the host's, or an embedded one.
pub fn load_cro(file: &str) -> Result<Cro, String> {
    match file.strip_prefix(SCHEME) {
        Some(name) => archives()
            .into_iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
            .map(|(_, archive)| archive.cro().clone())
            .ok_or_else(|| format!("{file}: no such embedded CRO")),
        None => std::fs::read(file)
            .map_err(|e| e.to_string())
            .and_then(|bytes| Cro::from_buffer(&bytes))
            .map_err(|e| format!("{file}: {e}")),
    }
}

/// A ROM: `inner://NAME`, an embedded one; `set.cro#GROUP:ROM`, one of a CRO; or a file.
pub fn load_rom(spec: &str) -> Result<Vec<u8>, String> {
    let (file, chosen) = split_cro(spec);
    if is_cro_name(file) {
        let cro = load_cro(file)?;
        return Ok(chosen_rom(file, &cro, chosen)?.data.clone());
    }
    match spec.strip_prefix(SCHEME) {
        Some(name) => embedded(name)
            .map(|rom| rom.to_vec())
            .ok_or_else(|| format!("{spec}: no such embedded ROM; there are:\n{}", listing())),
        None => std::fs::read(spec).map_err(|e| format!("{spec}: {e}")),
    }
}

/// `bytes`, a ROM's file named `name`: itself, or the ROM of the CRO it is (see [`load_rom`]).
pub fn rom_of(name: &str, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let (file, chosen) = split_cro(name);
    if !is_cro_name(file) && !Cro::is_cro(&bytes) {
        return Ok(bytes);
    }
    let cro = Cro::from_buffer(&bytes).map_err(|e| format!("{file}: {e}"))?;
    Ok(chosen_rom(file, &cro, chosen)?.data.clone())
}

#[cfg(test)]
mod test {
    use super::*;

    #[cfg(feature = "os-unidos")]
    #[test]
    fn embedded_roms_by_name_or_files() {
        let unidos = load_rom("inner://unidos").unwrap();
        assert_eq!((unidos.len(), unidos[0]), (0x4000, 1), "a background ROM");
        assert_eq!(load_rom("inner://UNIDOS-NOVA.ROM").unwrap()[0], 2, "a node: an extension ROM");
        let error = load_rom("inner://nothing").unwrap_err();
        assert!(error.contains("inner://unitools"), "{error}");
        let path = std::env::temp_dir().join(format!("bemu-rom-{}.rom", std::process::id()));
        std::fs::write(&path, [1, 2, 3]).unwrap();
        assert_eq!(load_rom(path.to_str().unwrap()).unwrap(), vec![1, 2, 3]);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_rom_of_a_cro_is_named_by_its_group_and_its_place() {
        let mut second = Group::new(4, "Second");
        second.roms = vec![
            Rom::new(RomKind::Low, 0, 0, "OS", vec![1; 0x4000]),
            Rom::new(RomKind::High, 7, 1, "AMSDOS", vec![2; 0x4000]),
        ];
        let mut first = Group::new(0, "First");
        first.roms = vec![Rom::new(RomKind::High, 3, 0, "TOOL", vec![3; 0x4000])];
        let bytes = Cro::from(vec![second, first]).to_bytes();
        let path = std::env::temp_dir().join(format!("bemu-roms-{}.CRO", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let file = path.to_str().unwrap();

        for (chosen, byte) in [("#4:0", 1), ("#4:1", 2), ("#4:amsdos", 2), ("#0", 3), ("#&0:0", 3)] {
            assert_eq!(load_rom(&format!("{file}{chosen}")).unwrap(), vec![byte; 0x4000], "{chosen}");
            assert_eq!(rom_of(&format!("a.cro{chosen}"), bytes.clone()).unwrap()[0], byte, "{chosen}");
        }
        for chosen in ["", "#4", "#5", "#4:9", "#x"] {
            let error = load_rom(&format!("{file}{chosen}")).unwrap_err();
            assert!(error.contains("#4"), "it says what there is: {error}");
        }
        let _ = std::fs::remove_file(&path);
        assert_eq!(split_cro("a#b.rom"), ("a#b.rom", None));
        assert_eq!(rom_of("plain.rom", vec![7]).unwrap(), [7]);
        assert_eq!(load_rom("inner://cpc.cro#4:basic664").unwrap(), BASIC664.to_vec());
    }
}
