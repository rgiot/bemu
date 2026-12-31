//! Autorun: what to type for a disc, a tape or a cartridge to start by itself, as a user would
//! once the machine has booted (`RUN"NAME`, `|CPM`, `|TAPE` then `RUN"`).
//!
//! The text is meant for a [`crate::typist::Typist`] (CSL `key_output` escapes: `\(RET)`,
//! `\(WAIT n)`). The desktop's `--autorun` and the Android frontend use it.

use bemu_media::disc_image::{AmsdosEntry, DiscImage};

/// When the typing starts, in seconds after a reset, on a stock machine: BASIC is ready.
pub const AUTORUN_AT_SECONDS: f64 = 3.0;

/// The same with UniDOS or the M4: their initialisation lasts until about 4 s (keys typed
/// before are lost), a second more for margin.
pub const AUTORUN_EXPANDED_AT_SECONDS: f64 = 5.0;

/// How long after a reset the autorun waits at most for the firmware to wait for a key (beyond
/// [`boot_seconds`]): a machine that never reaches BASIC's prompt still gets the text typed.
pub(crate) const AUTORUN_MARGIN_SECONDS: f64 = 2.0;

/// The typist of an autorun's `text` on `motherboard`, just reset: it types as soon as the firmware
/// waits for a key (BASIC's prompt), [`boot_seconds`] + [`AUTORUN_MARGIN_SECONDS`] at the latest.
pub fn typist(text: &str, motherboard: &bemu_core::motherboard::Motherboard) -> crate::typist::Typist {
    crate::typist::Typist::when_waiting_for_a_key(
        text,
        boot_seconds(motherboard) + AUTORUN_MARGIN_SECONDS,
        motherboard.keyboard_layout(),
    )
    .starting_at(motherboard.t_state_counter().value())
}

/// When to start typing on `motherboard` once reset, when the firmware cannot be watched (a fixed
/// time: see [`typist`], which waits for the firmware instead): [`AUTORUN_EXPANDED_AT_SECONDS`] when it
/// has UniDOS (an upper ROM other than AMSDOS in slot 7) or the M4, else
/// [`AUTORUN_AT_SECONDS`].
pub fn boot_seconds(motherboard: &bemu_core::motherboard::Motherboard) -> f64 {
    #[allow(unused_mut)]
    let mut expanded = motherboard
        .upper_rom(7)
        .is_some_and(|rom| !bemu_base::roms::AMSDOS.starts_with(&rom[..rom.len().min(0x4000)]));
    #[cfg(feature = "ext-m4")]
    {
        expanded |= motherboard.has_expansion::<bemu_ext_m4::m4::M4Board>();
    }
    if expanded {
        AUTORUN_EXPANDED_AT_SECONDS
    } else {
        AUTORUN_AT_SECONDS
    }
}

/// The kinds of media a frontend can be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    /// A DSK / EDSK or an HFE image, or an archive (zip, 7z, tar.gz) holding one.
    Disc,
    /// A CDT / TZX tape.
    Tape,
    /// A CPC+ / GX4000 cartridge (CPR, XPR).
    Cartridge,
    /// A SNA snapshot.
    Snapshot,
}

/// What `name` (a file name) and `bytes` are: by their signature, else by the extension.
pub fn media_kind(name: &str, bytes: &[u8]) -> Option<MediaKind> {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    if starts(b"MV - CPC") || starts(b"EXTENDED") || starts(b"HXCPICFE") || starts(b"HXCHFEV3") {
        return Some(MediaKind::Disc);
    }
    if bemu_media::tape::Tape::is_tape(bytes) {
        return Some(MediaKind::Tape);
    }
    if starts(b"MV - SNA") {
        return Some(MediaKind::Snapshot);
    }
    if starts(b"RIFF") && matches!(bytes.get(8..12), Some(b"AMS!" | b"CXME" | b"CRO ")) {
        return Some(MediaKind::Cartridge);
    }
    let lower = name.to_ascii_lowercase();
    let extension = lower.rsplit('.').next().unwrap_or("");
    match extension {
        "dsk" | "hfe" => Some(MediaKind::Disc),
        "cdt" | "tzx" | "wav" | "voc" => Some(MediaKind::Tape),
        "cpr" | "xpr" | "cro" => Some(MediaKind::Cartridge),
        "sna" => Some(MediaKind::Snapshot),
        // an archive: its disc, else its cartridge
        "zip" | "7z" | "rar" | "gz" | "tgz" => {
            let discs = bemu_media::disc_image::archive_disc_entries(bytes);
            if discs.is_empty() && bemu_chips::asic::Cartridge::from_bytes(bytes, name, None).is_ok() {
                Some(MediaKind::Cartridge)
            } else {
                Some(MediaKind::Disc)
            }
        }
        _ => None,
    }
}

/// How much a catalogue entry looks like the program to `RUN`: CPCEC's ranking (a small first
/// extent, a visible file, the name `DISC` or `DISK` or a `-` first, no extension, then `BAS`
/// and `BIN`), with this emulator's names of loaders (`RUN`, `MENU`, `LOADER`, `START`, `INTRO`).
fn score(entry: &AmsdosEntry) -> i32 {
    let mut score = 33 - i32::from(entry.records) / 4;
    if !entry.hidden {
        score += 48;
    }
    let name = entry.name.to_ascii_uppercase();
    if name == "DISC" || name == "DISK" {
        score += 128;
    } else if name.starts_with('-') {
        score += 40;
    } else if name == "RUN" {
        score += 100;
    } else if ["MENU", "LOADER", "START", "INTRO"].iter().any(|word| name.contains(word)) {
        score += 20;
    }
    match entry.extension.to_ascii_uppercase().as_str() {
        "" => score += 32,
        "BAS" => score += 30,
        "BIN" => score += 28,
        _ => {}
    }
    score
}

/// The program to `RUN` when nobody names one: the entry [`score`] likes best (the first of the
/// equals). Only entries [`AmsdosEntry::is_plausible_filename`] accepts (real files, not CATART),
/// of user 0 (the one `RUN"` reads), and with something in them (CPCEC: 1 to 128 records in the
/// first extent); a lone file is the program, and with nothing better the first by name.
pub fn pick_program(catalog: &[AmsdosEntry]) -> Option<&AmsdosEntry> {
    let real: Vec<&AmsdosEntry> = catalog
        .iter()
        .filter(|e| e.is_plausible_filename() && e.user == 0)
        .collect();
    if let [only] = real.as_slice() {
        return Some(only);
    }
    let mut best: Option<&AmsdosEntry> = None;
    for entry in real.iter().copied().filter(|e| (1..=128).contains(&e.records)) {
        if best.is_none_or(|best| score(entry) > score(best)) {
            best = Some(entry);
        }
    }
    best.or_else(|| real.iter().min_by_key(|e| e.filename()).copied())
}

/// Whether the disc is in the system (CP/M) format: its sectors numbered from &41.
fn is_system_disc(disc: &DiscImage) -> bool {
    disc.track(0, 0)
        .and_then(|track| track.sectors.iter().map(|s| s.r).min())
        .is_some_and(|first| first == 0x41)
}

/// What to type to start `disc`: `RUN"NAME` for its program, or `|CPM` for a system disc
/// without one. `None` when nothing on it looks runnable.
pub fn disc_command(disc: &DiscImage) -> Option<String> {
    let catalog = disc.amsdos_catalog();
    match pick_program(&catalog) {
        Some(entry) => Some(format!("RUN\"{}\\(RET)", entry.filename())),
        None if is_system_disc(disc) => Some("|CPM\\(RET)".to_owned()),
        None => None,
    }
}

/// [`disc_command`] for `disc` in drive A of `motherboard`: `|DISC` first when the machine has an M4
/// whose ROM the firmware starts (a slot below 16): that ROM makes its SD card the drive, and
/// `RUN"` would look there (with UniDOS the M4's ROM is above 16 and UniDOS keeps the floppies).
pub fn disc_command_on(disc: &DiscImage, motherboard: &bemu_core::motherboard::Motherboard) -> Option<String> {
    let command = disc_command(disc)?;
    Some(if m4_takes_the_discs(motherboard) { format!("|DISC\\(RET){command}") } else { command })
}

/// What to type to start the file `name` of `user` on the disc of `drive` (`A` or `B`), on a
/// machine just switched on: AMSDOS is told where it is, then `RUN"` loads and starts it.
pub fn file_command(drive: char, user: u8, name: &str, motherboard: &bemu_core::motherboard::Motherboard) -> String {
    let mut command = String::new();
    if m4_takes_the_discs(motherboard) {
        command.push_str("|DISC\\(RET)");
    }
    if drive == 'B' {
        command.push_str("|B\\(RET)");
    }
    if user != 0 {
        command.push_str(&format!("|USER,{user}\\(RET)"));
    }
    command.push_str(&format!("RUN\"{name}\\(RET)"));
    command
}

/// Whether an M4 is plugged with its ROM in a slot the firmware starts (0 to 15).
fn m4_takes_the_discs(motherboard: &bemu_core::motherboard::Motherboard) -> bool {
    #[cfg(feature = "ext-m4")]
    {
        motherboard
            .expansion_port()
            .and_then(|port| port.device::<bemu_ext_m4::m4::M4Board>())
            .is_some_and(|m4| m4.slot() < 16)
    }
    #[cfg(not(feature = "ext-m4"))]
    {
        let _ = motherboard;
        false
    }
}

/// What to type to load a tape's first program: `|TAPE` first on a machine with a disc ROM,
/// then `RUN"`, and a key for "Press PLAY then any key".
pub fn tape_command(has_disc_rom: bool) -> String {
    let tape = if has_disc_rom { "|TAPE\\(RET)" } else { "" };
    format!("{tape}RUN\"\\(RET)\\(WAIT 1)\\(RET)")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, extension: &str, records: u8) -> AmsdosEntry {
        AmsdosEntry {
            user: 0,
            name: name.to_owned(),
            extension: extension.to_owned(),
            hidden: false,
            records,
        }
    }

    #[test]
    fn a_lone_program_is_run() {
        let catalog = [entry("GAME", "BIN", 10)];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "GAME.BIN");
    }

    #[test]
    fn a_loader_is_preferred_to_the_data() {
        let catalog = [
            entry("LEVEL1", "DAT", 120),
            entry("GAME", "BIN", 100),
            entry("LOADER", "BAS", 2),
        ];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "LOADER.BAS");
        let catalog = [entry("GAME", "BIN", 100), entry("GAME", "BAS", 2)];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "GAME.BAS");
    }

    fn full(name: &str, extension: &str, records: u8, hidden: bool) -> AmsdosEntry {
        AmsdosEntry { hidden, ..entry(name, extension, records) }
    }

    #[test]
    fn cpcecs_ranking() {
        // the name DISC (or DISK) first, whatever the rest
        let catalog = [full("MENU", "BAS", 1, false), full("DISK", "", 120, false)];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "DISK");
        // a dash first: the scene's shortcut, ahead of a big binary
        let catalog = [full("DEMO", "BIN", 100, false), full("-GO", "", 100, false)];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "-GO");
        // a visible file beats a hidden one
        let catalog = [full("HIDDEN", "BAS", 1, true), full("SHOWN", "BAS", 1, false)];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "SHOWN.BAS");
        // no extension, then BAS, then BIN, then the rest
        let catalog = [
            full("AAA", "DAT", 20, false),
            full("BBB", "BIN", 20, false),
            full("CCC", "BAS", 20, false),
            full("DDD", "", 20, false),
        ];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "DDD");
        // the equals: the first
        let catalog = [full("ONE", "BAS", 8, false), full("TWO", "BAS", 8, false)];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "ONE.BAS");
        // an empty file (no record) is not a program while another is
        let catalog = [full("EMPTY", "BAS", 0, false), full("FULL", "DAT", 5, false)];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "FULL.DAT");
    }

    #[test]
    fn catart_entries_are_not_programs() {
        let catalog = [entry("\x1f\x01\x02", "\x0f", 0), entry("DEMO", "", 80)];
        assert_eq!(pick_program(&catalog).unwrap().filename(), "DEMO");
        assert!(pick_program(&[entry("\x1c\x01", "", 0)]).is_none());
    }

    #[test]
    fn media_are_told_apart() {
        assert_eq!(media_kind("x.dsk", b""), Some(MediaKind::Disc));
        assert_eq!(media_kind("X.HFE", b""), Some(MediaKind::Disc));
        assert_eq!(media_kind("x", b"ZXTape!\x1a"), Some(MediaKind::Tape));
        assert_eq!(media_kind("x", b"RIFF\0\0\0\0WAVE"), Some(MediaKind::Tape));
        assert_eq!(media_kind("game.CPR", b""), Some(MediaKind::Cartridge));
        assert_eq!(media_kind("x.sna", b""), Some(MediaKind::Snapshot));
        assert_eq!(media_kind("x.txt", b"hello"), None);
    }

    #[test]
    fn a_tape_is_redirected_on_a_disc_machine() {
        assert!(tape_command(true).starts_with("|TAPE"));
        assert!(tape_command(false).starts_with("RUN\""));
    }
}
