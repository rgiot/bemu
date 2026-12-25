//! FutureOS (Dr. Stefan W. Stumpferl, "TFM" of FutureSoft, <https://futureos.cpcwiki.de>), system .8: an
//! operating system in ROM for the CPC 6128 and the CPC Plus. "All rights by Dr. Stefan W. Stumpferl.
//! But free for non commercial use": bemu does not come with it, but downloads its ROMs, its
//! applications and its files for an M4 from its author's site the first time each is asked for, and
//! keeps them in its folder.

use crate::downloads::{entry_named, fetch};
use bemu_base::model::CpcModel;
use bemu_input::keyboard::KeyboardLayout;
use std::path::{Path, PathBuf};

const SITE: &str = "https://futureos.cpcwiki.de/files/";

/// The slots of its ROMs A, B, C and D: "the ROM numbers are hard coded inside the ROM contents".
pub const SLOTS: [u8; 4] = [10, 11, 12, 13];
/// The slot of its shell for the M4's card.
pub const M4_SLOT: u8 = 14;

/// The set-ups of Machine > ROMs > FutureOS: the hardware it is started with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetUp {
    /// A Nova, for its clock; its applications on a disc.
    Nova,
    /// The same with an Albireo's USB mouse.
    NovaMouse,
    /// The same with a PlayCity and a Digiblaster.
    NovaSound,
    /// An M4, its files on the SD card.
    M4,
}

impl SetUp {
    /// The one the command `id` is for.
    pub fn of(id: &str) -> Option<Self> {
        Some(match id {
            "futureos-nova" => Self::Nova,
            "futureos-nova-mouse" => Self::NovaMouse,
            "futureos-nova-sound" => Self::NovaSound,
            "futureos-m4" => Self::M4,
            _ => return None,
        })
    }
}

/// Where its files are: `futureos` in bemu's folder.
pub fn home() -> Option<PathBuf> {
    crate::session_store::config_dir().map(|dir| dir.join("futureos"))
}

fn downloads(home: &Path) -> PathBuf {
    home.with_file_name("downloads")
}

/// The files of its ROMs for `model`, in the language of `layout`, with the slot of each; for an M4
/// whose own ROM is in the slot `m4`, that of its shell too, and the ROM C set up for it.
pub fn roms(home: &Path, model: CpcModel, layout: KeyboardLayout, m4: Option<u8>) -> Result<Vec<(u8, PathBuf)>, String> {
    let (folder, kind) = match model {
        CpcModel::Cpc6128 => ("FutureOS_ROMs_CPC6128", "FOSC"),
        model if model.is_plus() => ("FutureOS_ROMs_6128plus", "FOSP"),
        _ => return Err("FutureOS needs a CPC 6128 or a CPC Plus".to_owned()),
    };
    // (the ones without a letter are in German)
    let language = match layout.id() {
        "fr" => "F",
        "es" => "S",
        _ => "E",
    };
    let mut files: Vec<_> = SLOTS.into_iter().zip("ABCD".chars()).map(|(slot, rom)| (slot, format!("{kind}-{language}-{rom}.ROM"))).collect();
    if m4.is_some() {
        files.push((M4_SLOT, "FOSX-M4.ROM".to_owned()));
    }
    let mut archive = None;
    let mut files = files
        .into_iter()
        .map(|(slot, name)| {
            let path = home.join("roms").join(folder).join(&name);
            if !path.is_file() {
                if archive.is_none() {
                    archive = Some(fetch(&format!("{SITE}FutureOS_System_.8_ROMs.zip"), &downloads(home))?);
                }
                let wanted = format!("{folder}/{name}");
                let rom = entry_named(archive.as_deref().unwrap_or_default(), &wanted, |entry| entry.ends_with(&wanted))?;
                if rom.len() != 0x4000 {
                    return Err(format!("{name}: not the 16K of a ROM"));
                }
                write(&path, &rom)?;
            }
            Ok((slot, path))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if let Some(m4) = m4 {
        let c = &mut files[2].1;
        let mut rom = std::fs::read(&c).map_err(|e| format!("{}: {e}", c.display()))?;
        set_up_for_m4(&mut rom, m4)?;
        *c = c.with_file_name(format!("{}_M4-{m4}.ROM", c.file_stem().unwrap_or_default().to_string_lossy()));
        write(c, &rom)?;
    }
    Ok(files)
}

/// What FutureOS's installer writes in its ROM C for an M4 whose ROM is in the slot `slot`. Its set-up
/// bytes are 12 of configuration (`KF_MED`, `KF_FDHD`...), 8 of the time, then `UHR_ROM`: the slot of the
/// M4's ROM, and &DF; the bit 7 of `KF_MED` says there is one, the bit 6 of `KF_FDHD` that it has the time.
/// (`#OS-VAR.ENG` of its documentation.)
fn set_up_for_m4(rom: &mut [u8], slot: u8) -> Result<(), String> {
    // (what follows them: LD BC,&DF0A : OUT (C),C : JP (HL))
    let after = [0xdf, 0x01, 0x0a, 0xdf, 0xed, 0x49, 0xe9];
    let at = rom.windows(after.len()).position(|bytes| bytes == after).and_then(|at| at.checked_sub(1));
    match at {
        Some(at) if at >= 20 => {
            rom[at - 20] |= 0x80;
            rom[at - 19] |= 0x40;
            rom[at] = slot;
            Ok(())
        }
        _ => Err("FutureOS's ROM C has no set-up bytes where they are known to be".to_owned()),
    }
}

/// The disc of its applications.
pub fn disc(home: &Path) -> Result<PathBuf, String> {
    let path = home.join("applications.dsk");
    if !path.is_file() {
        let archive = fetch(&format!("{SITE}FutureOS_Utilities.zip"), &downloads(home))?;
        // (its name ends with its date)
        let disc = entry_named(&archive, "OS_Apps_ENG", |entry| entry.contains("OS_Apps_ENG") && entry.ends_with(".dsk"))?;
        write(&path, &disc)?;
    }
    Ok(path)
}

/// The folder of an M4's SD card with its files.
pub fn card(home: &Path) -> Result<PathBuf, String> {
    let card = home.join("card");
    if !card.is_dir() {
        let archive = fetch(&format!("{SITE}M4-FutureOS.zip"), &downloads(home))?;
        // (whole, or not at all)
        let partial = home.join("card.part");
        crate::downloads::extract(&archive, &partial)?;
        std::fs::rename(&partial, &card).map_err(|e| format!("{}: {e}", card.display()))?;
    }
    Ok(card)
}

/// `rom` is FutureOS's ROM A: the name of its command |FDESK is in it.
pub fn is_rom_a(rom: &[u8]) -> bool {
    rom.get(..0x40).is_some_and(|start| start.windows(5).any(|name| name == b"FDES\xcb"))
}

/// `rom` is its shell for the M4's card.
pub fn is_m4_shell(rom: &[u8]) -> bool {
    rom.get(..0x40).is_some_and(|start| start.windows(12).any(|name| name == b"Mass Storag\xe5"))
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, bytes))
        .map_err(|e| format!("{}: {e}", path.display()))
}
