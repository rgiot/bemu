//! impDOS (AsT of iMPACT, <https://impdos.wikidot.com>): a DOS in ROM for the X-MASS, with its own
//! format, folders, and a file manager, SYSco, that copies from and to floppy discs, an Albireo, an M4.
//! No licence is said: bemu does not come with it, but downloads its two ROMs from its author's site the
//! first time, and keeps them in its folder.

use crate::downloads::fetch;
use std::path::{Path, PathBuf};

/// The slots of its ROMs, "addON" and "Jarvis", where to get them, and a name in their commands.
pub const ROMS: [(u8, &str, &[u8]); 2] = [
    (3, "https://impdos.wikidot.com/local--files/blog:_start/ROM03.ROM", b"addON_Ro\xcd"),
    (4, "https://impdos.wikidot.com/local--files/utiliser-la-rom-addon/ROM04.ROM", b"J_o\xf3"),
];

/// The set-ups of Machine > ROMs > impDOS: what is beside the X-MASS, to copy files from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetUp {
    XMass,
    /// And an Albireo, its key a folder.
    Albireo,
    /// And an M4, its card a folder.
    M4,
}

impl SetUp {
    /// The one the command `id` is for.
    pub fn of(id: &str) -> Option<Self> {
        Some(match id {
            "impdos-xmass" => Self::XMass,
            "impdos-albireo" => Self::Albireo,
            "impdos-m4" => Self::M4,
            _ => return None,
        })
    }
}

/// Where its files are: `impdos` in bemu's folder.
pub fn home() -> Option<PathBuf> {
    crate::session_store::config_dir().map(|dir| dir.join("impdos"))
}

/// The files of its ROMs, and the slot of each.
pub fn roms(home: &Path) -> Result<Vec<(u8, PathBuf)>, String> {
    ROMS.iter()
        .map(|&(slot, url, name)| {
            let file = fetch(url, &home.with_file_name("downloads"))?;
            // (an AMSDOS header before it)
            let rom = &file[file.len().saturating_sub(0x4000)..];
            if rom.len() != 0x4000 || !is_rom(rom, name) {
                return Err(format!("{url}: not the ROM that was expected"));
            }
            let path = home.join(format!("rom{slot}.rom"));
            std::fs::create_dir_all(home)
                .and_then(|()| std::fs::write(&path, rom))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            Ok((slot, path))
        })
        .collect()
}

/// `rom` has the command `name`.
pub fn is_rom(rom: &[u8], name: &[u8]) -> bool {
    rom.get(..0x200).is_some_and(|start| start.windows(name.len()).any(|part| part == name))
}
