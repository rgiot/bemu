//! What a file given to the emulator is, and which file of an archive to open: the logic behind
//! `file-open` (File > Open file, the Run button of the catalogue windows), without the machine.

use std::sync::Arc;

use bemu_media::disc_image::{archive_files, is_archive};

/// What a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A DSK, EDSK or HFE image: drive A.
    Disc,
    /// A CPC+ cartridge (CPR, XPR): the machine becomes a CPC+.
    Cartridge,
    /// A snapshot (SNA).
    Snapshot,
    /// A tape (CDT, TZX, or its sound: WAV, VOC).
    Tape,
    /// An AMSDOS file, header included: put in memory.
    Amsdos,
    /// A CSL script: played.
    Script,
    /// A song (by the extensions the caller plays, see [`archive_entries`]): made into a program
    /// that plays it.
    Song,
}

impl Kind {
    /// How the kind is told in a menu.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Disc => "disc",
            Kind::Cartridge => "cartridge",
            Kind::Snapshot => "snapshot",
            Kind::Tape => "tape",
            Kind::Amsdos => "Amsdos file",
            Kind::Script => "CSL script",
            Kind::Song => "song",
        }
    }

    /// Which kind an archive opens first: what starts a program by itself, most complete first.
    fn priority(self) -> u8 {
        match self {
            Kind::Disc => 0,
            Kind::Cartridge => 1,
            Kind::Snapshot => 2,
            Kind::Tape => 3,
            Kind::Amsdos => 4,
            Kind::Script => 5,
            Kind::Song => 6,
        }
    }
}

/// Why a file is not opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// A web page (a download that went to its page, an error page).
    Page,
    /// Nothing the emulator knows.
    Unrecognised,
}

/// Whether `bytes` are a web page: what a download gives when the site answers with its page.
pub fn is_web_page(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    let text = text.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    text.starts_with("<!doctype html") || text.starts_with("<html")
}

/// What the file `name` holding `bytes` is: by its signature first, else by its extension; an
/// AMSDOS file by its header. (An archive is not a kind: see [`archive_entries`].)
pub fn classify(name: &str, bytes: &[u8]) -> Result<Kind, Unknown> {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    if starts(b"MV - CPC") || starts(b"EXTENDED") || starts(b"HXCPICFE") || starts(b"HXCHFEV3") {
        return Ok(Kind::Disc);
    }
    if bemu_media::tape::Tape::is_tape(bytes) {
        return Ok(Kind::Tape);
    }
    if starts(b"MV - SNA") {
        return Ok(Kind::Snapshot);
    }
    if starts(b"RIFF") && matches!(bytes.get(8..12), Some(b"AMS!" | b"CXME" | b"CRO ")) {
        return Ok(Kind::Cartridge);
    }
    if is_web_page(bytes) {
        return Err(Unknown::Page);
    }
    let lower = name.to_ascii_lowercase();
    match lower.rsplit_once('.').map_or("", |(_, ext)| ext) {
        "dsk" | "hfe" => return Ok(Kind::Disc),
        "cdt" | "tzx" | "wav" | "voc" => return Ok(Kind::Tape),
        "cpr" | "xpr" | "cro" => return Ok(Kind::Cartridge),
        "sna" => return Ok(Kind::Snapshot),
        "csl" => return Ok(Kind::Script),
        _ => {}
    }
    if crate::amsdos_file::has_header(bytes) {
        return Ok(Kind::Amsdos);
    }
    Err(Unknown::Unrecognised)
}

/// One file of an archive that can be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// Its path in the archive.
    pub path: String,
    pub kind: Kind,
}

/// The archive an `open` came from, kept so that another of its files can be opened from a menu
/// (a page has no file to read it from again).
#[derive(Clone)]
pub struct ArchiveHold {
    /// The archive's own name, its path when it is a file of the host (`on_disk`).
    pub name: String,
    pub on_disk: bool,
    pub bytes: Arc<Vec<u8>>,
    /// What it holds that can be opened, the one opened first.
    pub entries: Vec<ArchiveEntry>,
    /// The entry opened now.
    pub current: usize,
}

impl std::fmt::Debug for ArchiveHold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // not the bytes of the archive
        f.debug_struct("ArchiveHold")
            .field("name", &self.name)
            .field("size", &self.bytes.len())
            .field("entries", &self.entries.len())
            .field("current", &self.current)
            .finish()
    }
}

/// A path of an archive's own making (macOS resource forks), not a file of the program.
fn is_junk(path: &str) -> bool {
    path.split('/')
        .any(|part| part == "__MACOSX" || part.starts_with("._"))
}

/// The files of the archive `bytes` (zip, 7z or tar.gz) that can be opened, the best first: the
/// discs (the shallowest folder first, then by name: side A before side B, wherever the archive has
/// them), then the cartridges, snapshots,
/// tapes and AMSDOS files, then the songs: the files whose extension is one of `songs` (none
/// where songs are not played). Empty when it is not an archive or holds nothing to open.
pub fn archive_entries(bytes: &[u8], songs: &[&str]) -> Vec<ArchiveEntry> {
    if !is_archive(bytes) {
        return Vec::new();
    }
    let Ok(files) = archive_files(bytes) else {
        return Vec::new();
    };
    let mut entries: Vec<ArchiveEntry> = files
        .into_iter()
        .filter(|(path, _)| !is_junk(path))
        .filter_map(|(path, data)| {
            let name = path.rsplit(['/', '\\']).next().unwrap_or(&path);
            let song = name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| songs.iter().any(|s| s.eq_ignore_ascii_case(ext)));
            if song {
                return Some(ArchiveEntry { path, kind: Kind::Song });
            }
            let kind = classify(name, &data).ok()?;
            // a script of an archive has not its files beside it
            if kind == Kind::Script {
                return None;
            }
            // an AMSDOS file the emulator cannot put in memory (a screen, a text, a protected
            // program) is not one to open
            if kind == Kind::Amsdos
                && crate::amsdos_file::parse(&data).map_or(true, |p| p.kind == crate::amsdos_file::Kind::Basic && p.protected)
            {
                return None;
            }
            Some(ArchiveEntry { path, kind })
        })
        .collect();
    // stable: the archive's order among the equals
    entries.sort_by_cached_key(|entry| {
        let name = if entry.kind == Kind::Disc { in_order(&entry.path) } else { String::new() };
        (entry.kind.priority(), entry.path.trim_matches('/').matches('/').count(), name)
    });
    entries
}

/// `name` as it sorts: whatever its case, its numbers by their value (disc 10 after disc 2).
fn in_order(name: &str) -> String {
    let mut sorts = String::new();
    let mut number = String::new();
    for c in name.to_lowercase().chars().chain(['\0']) {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        if !number.is_empty() {
            sorts.push_str(&format!("{number:0>12}"));
            number.clear();
        }
        sorts.push(c);
    }
    sorts
}

/// The content of the file `path` of the archive `bytes`.
pub fn archive_file(bytes: &[u8], path: &str) -> Result<Vec<u8>, String> {
    bemu_media::disc_image::zip_entry_with(bytes, Some(path), &[], "file").map(|(_, data)| data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in files {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    /// A DSK, as far as the signature goes.
    fn dsk() -> Vec<u8> {
        let mut bytes = b"MV - CPCEMU Disk-File\r\nDisk-Info\r\n".to_vec();
        bytes.resize(256, 0);
        bytes
    }

    fn cpr() -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0AMS!".to_vec();
        bytes.resize(64, 0);
        bytes
    }

    #[test]
    fn files_are_told_by_their_signature_then_their_name() {
        assert_eq!(classify("x.bin", &dsk()), Ok(Kind::Disc));
        assert_eq!(classify("whatever", &cpr()), Ok(Kind::Cartridge));
        assert_eq!(classify("x.sna", b""), Ok(Kind::Snapshot));
        assert_eq!(classify("x", b"MV - SNA..."), Ok(Kind::Snapshot));
        assert_eq!(classify("x.CDT", b"..."), Ok(Kind::Tape));
        assert_eq!(classify("x", b"ZXTape!\x1a"), Ok(Kind::Tape));
        assert_eq!(classify("side a", b"RIFF\0\0\0\0WAVEfmt "), Ok(Kind::Tape));
        assert_eq!(classify("side a", b"Creative Voice File\x1a"), Ok(Kind::Tape));
        assert_eq!(classify("demo.CSL", b"csl_version 1.1"), Ok(Kind::Script));
        assert_eq!(classify("x.txt", b"hello"), Err(Unknown::Unrecognised));
    }

    #[test]
    fn a_web_page_is_not_a_file() {
        assert_eq!(classify("download.zip", b"<!DOCTYPE html><html>..."), Err(Unknown::Page));
        assert_eq!(classify("index.php", b"\xef\xbb\xbf  <html lang=fr>"), Err(Unknown::Page));
    }

    #[test]
    fn an_amsdos_file_is_told_by_its_header() {
        let mut header = vec![0u8; 128];
        header[18] = 2;
        header[24] = 1;
        let sum: u16 = header[..67].iter().map(|&b| u16::from(b)).sum();
        header[67..69].copy_from_slice(&sum.to_le_bytes());
        header.push(0xc9);
        assert_eq!(classify("GAME", &header), Ok(Kind::Amsdos));
        assert_eq!(classify("GAME", &header[..100]), Err(Unknown::Unrecognised));
    }

    #[test]
    fn an_archive_opens_its_disc_before_its_cartridge_and_the_shallowest_first() {
        let bytes = zip(&[
            ("readme.txt", b"hello"),
            ("game.cpr", &cpr()),
            ("tapes/deep/side b.dsk", &dsk()),
            ("side a.dsk", &dsk()),
            ("__MACOSX/._side a.dsk", &dsk()),
            ("also.dsk", &dsk()),
        ]);
        let entries = archive_entries(&bytes, &[]);
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["also.dsk", "side a.dsk", "tapes/deep/side b.dsk", "game.cpr"]);
        assert_eq!(entries[3].kind, Kind::Cartridge);
        assert_eq!(archive_file(&bytes, "game.cpr").unwrap(), cpr());
    }

    /// Archives are not always made in the order of the discs: the first disc is the one started.
    #[test]
    fn the_first_disc_of_a_game_is_the_first() {
        for (names, first) in [
            (["gameb.dsk", "gamea.dsk"], "gamea.dsk"),
            (["Game (Disc 10).dsk", "game (disc 2).dsk"], "game (disc 2).dsk"),
        ] {
            let entries = archive_entries(&zip(&names.map(|name| (name, dsk())).each_ref().map(|(n, d)| (*n, d.as_slice()))), &[]);
            assert_eq!(entries[0].path, first);
        }
    }

    /// The songs, when they are played: after what starts a program, by their extensions.
    #[test]
    fn an_archive_of_songs_gives_the_songs_that_are_played() {
        let bytes = zip(&[("tunes/one.AKS", b"PK"), ("two.ym", b"x"), ("game.cpr", &cpr())]);
        let entries = archive_entries(&bytes, &["aks", "ym"]);
        let found: Vec<(&str, Kind)> = entries.iter().map(|e| (e.path.as_str(), e.kind)).collect();
        assert_eq!(
            found,
            [("game.cpr", Kind::Cartridge), ("two.ym", Kind::Song), ("tunes/one.AKS", Kind::Song)]
        );
        // where songs are not played, they are not offered
        assert_eq!(archive_entries(&bytes, &[]).len(), 1);
    }

    #[test]
    fn an_archive_of_a_cartridge_only_gives_the_cartridge() {
        let entries = archive_entries(&zip(&[("a/b/game.cpr", &cpr()), ("notes.nfo", b"x")]), &[]);
        assert_eq!(
            entries,
            [ArchiveEntry { path: "a/b/game.cpr".into(), kind: Kind::Cartridge }]
        );
        assert!(archive_entries(b"not an archive", &[]).is_empty());
    }
}
