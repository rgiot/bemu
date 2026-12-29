//! The AMSDOS files of a disc in a drive, by cpclib-disc's AMSDOS manager: [`DiscImage`] is a
//! [`Disc`] for it, so the files are read and written on the sectors the FDC reads, a disc loaded
//! from a bitstream (HFE) included (a sector written here is written to its medium as the FDC
//! writes one).

use cpclib_common::camino::Utf8Path;
use cpclib_amsdos::{
    AmsdosAddBehavior, AmsdosFile, AmsdosFileName, AmsdosLayout, AmsdosManagerMut,
    AmsdosManagerNonMut,
};
use cpclib_disc::disc::Disc;
use cpclib_disc::edsk::Head;

use crate::disc_image::DiscImage;

impl Disc for DiscImage {
    fn open<P>(path: P) -> Result<Self, String>
    where
        P: AsRef<Utf8Path>,
    {
        #[cfg(not(target_arch = "wasm32"))]
        return crate::disc_image::load_disc_file(path.as_ref().as_str());
        #[cfg(target_arch = "wasm32")]
        return Err(format!("{}: no files here", path.as_ref()));
    }

    fn save<P>(&self, path: P) -> Result<(), String>
    where
        P: AsRef<Utf8Path>,
    {
        #[cfg(not(target_arch = "wasm32"))]
        return crate::disc_image::save_disc_file_as(path.as_ref().as_str(), self);
        #[cfg(target_arch = "wasm32")]
        return Err(format!("{}: no files here", path.as_ref()));
    }

    fn global_min_sector<S: Into<Head>>(&self, side: S) -> Option<u8> {
        let head = u8::from(side.into());
        (0..self.nb_tracks())
            .filter_map(|track| self.track_min_sector(head, track))
            .min()
    }

    fn track_min_sector<S: Into<Head>>(&self, side: S, track: u8) -> Option<u8> {
        self.track(u8::from(side.into()), track)?
            .sectors
            .iter()
            .map(|s| s.r)
            .min()
    }

    fn nb_tracks_per_head(&self) -> u8 {
        self.nb_tracks()
    }

    /// The sector numbered after `sector` on its track, else the first of the next track.
    fn next_position(&self, head: u8, track: u8, sector: u8) -> Option<(u8, u8, u8)> {
        let current = self.track(head, track)?;
        if let Some(next) = current
            .sectors
            .iter()
            .map(|s| s.r)
            .filter(|&r| r > sector)
            .min()
        {
            return Some((head, track, next));
        }
        let next = track.checked_add(1)?;
        Some((head, next, self.track_min_sector(head, next)?))
    }

    fn sector_read_bytes<S: Into<Head>>(&self, head: S, track: u8, sector_id: u8) -> Option<Vec<u8>> {
        let t = self.track(u8::from(head.into()), track)?;
        let sector = t.sectors.iter().find(|s| s.r == sector_id)?;
        Some(sector.read_copy(0, t.filler))
    }

    fn sector_write_bytes<S: Into<Head>>(
        &mut self,
        head: S,
        track: u8,
        sector_id: u8,
        bytes: &[u8],
    ) -> Result<(), String> {
        let head = u8::from(head.into());
        let t = self
            .track_mut(head, track)
            .ok_or_else(|| format!("track {track}: not formatted"))?;
        let index = t
            .sectors
            .iter()
            .position(|s| s.r == sector_id)
            .ok_or_else(|| format!("track {track}: no sector 0x{sector_id:02X}"))?;
        let sector = &mut t.sectors[index];
        let len = bytes.len().min(sector.nominal_len());
        if sector.data.len() < len {
            sector.data.resize(len, 0);
        }
        sector.data[..len].copy_from_slice(&bytes[..len]);
        self.sector_written(head, track, index);
        Ok(())
    }
}

/// The header of a file, as its catalogue shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderInfo {
    /// The type byte (bit 0: protected; bits 1-3: BASIC, binary, screen image, ASCII).
    pub file_type: u8,
    pub type_name: String,
    pub load: u16,
    pub exec: u16,
    /// The length of the data after the header.
    pub length: u16,
}

/// A file of the catalogue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileInfo {
    pub user: u8,
    /// `NAME.EXT` (`NAME` without an extension).
    pub name: String,
    /// The name as CAT prints it: the bytes of the directory, bit 7 cleared (attributes), the
    /// codes below 32 included (a CatArt), trailing spaces taken off: one character a byte.
    pub printed: String,
    pub kilobytes: usize,
    pub read_only: bool,
    pub system: bool,
    /// `None`: no valid AMSDOS header (an ASCII file).
    pub header: Option<HeaderInfo>,
    /// Where it starts: track and sector number.
    pub first: Option<(u8, u8)>,
    /// The bytes of the file on the disc (its header included), to the record.
    pub bytes: usize,
}

impl FileInfo {
    /// `user:NAME.EXT`: how the editing functions name it.
    pub fn key(&self) -> String {
        format!("{}:{}", self.user, self.name)
    }

    /// Whether `RUN"` starts it. `None`: it is not a program (data, a screen, a text). `Err`: it
    /// is one that cannot be started, and why.
    pub fn runnable(&self) -> Option<Result<(), &'static str>> {
        // an ASCII file is BASIC when its name says so
        let listing = self.name.ends_with(".BAS");
        let exec = match &self.header {
            None if listing => None,
            None => return None,
            Some(h) => match (h.file_type >> 1) & 7 {
                0 => None,
                1 => Some(h.exec),
                3 if listing => None,
                _ => return None,
            },
        };
        Some(if exec == Some(0) {
            Err("No execution address (Properties sets it)")
        } else if !self.name.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\\') {
            Err("Its name cannot be typed")
        } else {
            Ok(())
        })
    }
}

/// The catalogue of a disc: its format and files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalogue {
    /// `DATA`, `SYSTEM`, `IBM`, `PARADOS`.
    pub format: &'static str,
    pub files: Vec<FileInfo>,
    pub free_kilobytes: usize,
}

fn name_of(key: &str) -> Result<AmsdosFileName, String> {
    AmsdosFileName::try_from(key.trim().to_ascii_uppercase().as_str()).map_err(|e| format!("{key}: {e}"))
}

fn error(e: impl std::fmt::Debug) -> String {
    format!("{e:?}")
}

fn format_name(layout: &AmsdosLayout) -> &'static str {
    match layout.first_sector {
        0x41 => "SYSTEM",
        0x01 => "IBM",
        0xc1 => "DATA",
        _ => "PARADOS",
    }
}

/// How side 0 is laid out, by the lowest sector number of its first track. Any other than these
/// cpclib takes for DATA's, which would be read wrong, and written over.
fn layout_of(disc: &DiscImage) -> Result<AmsdosLayout, String> {
    match disc.track_min_sector(Head::A, 0) {
        None => Err("Unformatted disc: no sector on its first track".into()),
        Some(first @ (0x01 | 0x41 | 0xc1)) => Ok(AmsdosLayout::from_first_sector(first)),
        Some(first) => cpclib_parados::layout_from_first_sector(first).ok_or_else(|| {
            format!("Not an AMSDOS or ParaDOS disc: its sectors are numbered from &{first:02X}")
        }),
    }
}

fn reader(disc: &DiscImage) -> Result<AmsdosManagerNonMut<'_, DiscImage>, String> {
    Ok(AmsdosManagerNonMut::with_layout(disc, Head::A, layout_of(disc)?))
}

fn writer(disc: &mut DiscImage) -> Result<AmsdosManagerMut<'_, DiscImage>, String> {
    let layout = layout_of(disc)?;
    Ok(AmsdosManagerMut::with_layout(disc, Head::A, layout))
}

/// The files of side 0 of a disc, in the order of the directory.
pub fn catalogue(disc: &DiscImage) -> Result<Catalogue, String> {
    let manager = reader(disc)?;
    let layout = manager.layout().map_err(error)?;
    let free_kilobytes = manager.free_space().map_err(error)?;
    let catalog = manager.catalog().map_err(error)?.to_amsdos_catalog();
    // the names' bytes, which the names of cpclib-disc do not all keep
    let directory = manager.catalog_slice().map_err(error)?;
    let printed = |index: usize| -> Option<String> {
        let entry = directory.get(index * 32..index * 32 + 32)?;
        let part = |bytes: &[u8]| -> String {
            let text: String = bytes.iter().map(|&b| char::from(b & 0x7f)).collect();
            text.trim_end_matches(' ').to_owned()
        };
        let (name, extension) = (part(&entry[1..9]), part(&entry[9..12]));
        Some(if extension.is_empty() { name } else { format!("{name}.{extension}") })
    };
    let files = catalog
        .iter()
        .map(|entry| {
            let name = entry.file_name();
            // a damaged file is listed, without its content
            let file = manager.get_file(*name).ok().flatten();
            let header = file.as_ref().and_then(AmsdosFile::header).map(|h| HeaderInfo {
                file_type: h.file_type_value(),
                type_name: h.file_type_name(),
                load: h.loading_address(),
                exec: h.execution_address(),
                length: h.file_length(),
            });
            let first = entry
                .blocs()
                .first()
                .map(|b| layout.place(usize::from(b.value()) * usize::from(layout.block_sectors)));
            FileInfo {
                user: name.user(),
                name: name.ibm_filename(),
                printed: entry
                    .entries_idx()
                    .first()
                    .and_then(|&index| printed(usize::from(index)))
                    .unwrap_or_else(|| name.ibm_filename()),
                kilobytes: entry.size(),
                read_only: entry.read_only(),
                system: entry.system(),
                header,
                first,
                bytes: file.map_or(0, |f| f.header_and_content().len()),
            }
        })
        .collect();
    Ok(Catalogue {
        format: format_name(&layout),
        files,
        free_kilobytes,
    })
}

/// The bytes of the file `key` (`user:NAME.EXT`): with its header (as on the disc), or without
/// it (its data, to the length the header says).
pub fn read_file(disc: &DiscImage, key: &str, with_header: bool) -> Result<Vec<u8>, String> {
    let name = name_of(key)?;
    let manager = reader(disc)?;
    let file = manager
        .get_file(name)
        .map_err(error)?
        .ok_or_else(|| format!("{key}: no such file"))?;
    Ok(if with_header {
        file.header_and_content().to_vec()
    } else {
        file.content().to_vec()
    })
}

/// Write `data` as the file `key` (`user:NAME.EXT`), replacing a file of that name. With
/// `add_header`, data that has no AMSDOS header gets a binary one (loaded and run at `&0000`).
/// A disc without the room is left as it is.
pub fn add_file(disc: &mut DiscImage, key: &str, data: &[u8], add_header: bool) -> Result<(), String> {
    let name = name_of(key)?;
    // 128 zeros pass the checksum (0 = 0): data that starts so has no header
    let has_header = data.iter().take(128).any(|&b| b != 0)
        && AmsdosFile::from_buffer(data).header().is_some();
    let file = if add_header && !has_header {
        AmsdosFile::binary_file_from_buffer(&name, 0, 0, data).map_err(error)?
    } else {
        AmsdosFile::from_buffer_with_name(data, name)
    };
    let manager = reader(disc)?;
    // whole blocs are taken
    let block = layout_of(disc)?.block_size() / 1024;
    let needed = file.header_and_content().len().div_ceil(1024 * block).max(1) * block;
    let replaced = manager
        .catalog()
        .map_err(error)?
        .to_amsdos_catalog()
        .iter()
        .find(|entry| *entry.file_name() == name)
        .map_or(0, |entry| entry.size());
    let free = manager.free_space().map_err(error)? + replaced;
    if needed > free {
        return Err(format!("{key}: {needed}K needed, {free}K free"));
    }
    writer(disc)?
        .add_file(&file, Some(&name), false, false, AmsdosAddBehavior::ReplaceIfPresent)
        .map_err(error)
}

/// Erase the file `key`.
pub fn delete_file(disc: &mut DiscImage, key: &str) -> Result<(), String> {
    writer(disc)?
        .erase_file(name_of(key)?, false)
        .map_err(error)
}

/// Rename the file `key` to `to` (`user:NAME.EXT`, or `NAME.EXT` for the user it has).
pub fn rename_file(disc: &mut DiscImage, key: &str, to: &str) -> Result<(), String> {
    let from = name_of(key)?;
    let to = if to.contains(':') {
        name_of(to)?
    } else {
        name_of(&format!("{}:{to}", from.user()))?
    };
    if from == to {
        return Ok(());
    }
    let mut manager = writer(disc)?;
    if manager.get_file(to).map_err(error)?.is_some() {
        return Err(format!("{}: already on the disc", to.filename_with_user()));
    }
    manager.rename(from, to).map_err(error)
}

/// Set the read-only and system attributes of the file `key`.
pub fn set_attributes(disc: &mut DiscImage, key: &str, read_only: bool, system: bool) -> Result<(), String> {
    writer(disc)?
        .set_attributes(name_of(key)?, read_only, system)
        .map_err(error)
}

/// Change the type, load and execution address in the header of the file `key`.
pub fn set_header(disc: &mut DiscImage, key: &str, file_type: u8, load: u16, exec: u16) -> Result<(), String> {
    let name = name_of(key)?;
    let mut manager = writer(disc)?;
    let mut header = manager
        .get_file(name)
        .map_err(error)?
        .and_then(|file| file.header())
        .ok_or_else(|| format!("{key}: no AMSDOS header"))?;
    header
        .set_file_type_value(file_type)
        .set_loading_address(load)
        .set_execution_address(exec);
    manager.update_header(name, &header).map_err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    

    /// A formatted DATA disc: 40 tracks of 9 sectors &C1-&C9 (interleaved), filled with &E5.
    pub(crate) fn data_disc() -> DiscImage {
        DiscImage::formatted_data()
    }

    #[test]
    fn files_are_added_listed_changed_and_removed_on_the_disc_of_a_drive() {
        let mut disc = data_disc();
        let empty = catalogue(&disc).unwrap();
        assert_eq!((empty.format, empty.free_kilobytes), ("DATA", 178));

        let data: Vec<u8> = (0..20_500u32).map(|i| (i * 7) as u8).collect();
        add_file(&mut disc, "big.bin", &data, true).unwrap();
        add_file(&mut disc, "3:notes.txt", b"hello", false).unwrap();
        let list = catalogue(&disc).unwrap();
        assert_eq!(list.files.len(), 2);
        let big = &list.files[0];
        assert_eq!((big.key().as_str(), big.kilobytes), ("0:BIG.BIN", 21));
        let header = big.header.as_ref().expect("a header added");
        assert_eq!((header.type_name.as_str(), header.length), ("Binary", 20_500));
        assert_eq!(big.first, Some((0, 0xc5)), "block 2: the 5th sector");
        assert_eq!(list.files[1].key(), "3:NOTES.TXT");
        assert!(list.files[1].header.is_none());
        assert_eq!(list.free_kilobytes, 178 - 22);

        assert_eq!(read_file(&disc, "0:BIG.BIN", false).unwrap(), data);
        assert_eq!(read_file(&disc, "0:BIG.BIN", true).unwrap().len(), 20_500 + 128);
        assert_eq!(&read_file(&disc, "3:NOTES.TXT", false).unwrap()[..5], b"hello");

        set_attributes(&mut disc, "0:BIG.BIN", true, true).unwrap();
        rename_file(&mut disc, "0:BIG.BIN", "OTHER.B").unwrap();
        assert!(rename_file(&mut disc, "0:OTHER.B", "3:NOTES.TXT").is_err());
        set_header(&mut disc, "0:OTHER.B", 2, 0x4000, 0x4010).unwrap();
        let other = catalogue(&disc).unwrap().files.remove(0);
        assert_eq!(other.name, "OTHER.B");
        assert!(other.read_only && other.system);
        let header = other.header.unwrap();
        assert_eq!((header.load, header.exec, header.length), (0x4000, 0x4010, 20_500));

        // data of zeros: a header added all the same
        add_file(&mut disc, "ZEROS.SCR", &[0; 16384], true).unwrap();
        let zeros = catalogue(&disc).unwrap().files.remove(2);
        assert_eq!((zeros.kilobytes, zeros.header.unwrap().length), (17, 16384));
        delete_file(&mut disc, "ZEROS.SCR").unwrap();

        delete_file(&mut disc, "0:OTHER.B").unwrap();
        assert_eq!(catalogue(&disc).unwrap().free_kilobytes, 177);
        let error = add_file(&mut disc, "huge", &vec![0; 178 * 1024], false).unwrap_err();
        assert!(error.contains("free"), "{error}");
        assert_eq!(catalogue(&disc).unwrap().files.len(), 1, "nothing written");
    }

    /// A disc numbered otherwise (here from &31) is neither read nor
    /// written; a file whose entry lacks blocks is listed, and refused.
    #[test]
    fn a_disc_it_cannot_read_is_refused() {
        let mut disc = data_disc();
        add_file(&mut disc, "GAME.BIN", &[0xc9; 3000], true).unwrap();
        let mut other = disc.clone();
        for track in 0..other.nb_tracks() {
            for sector in &mut other.track_mut(0, track).unwrap().sectors {
                sector.r -= 0x90;
            }
        }
        assert!(catalogue(&other).unwrap_err().contains("&31"));
        other.track_mut(0, 0).unwrap().sectors.clear();
        assert!(catalogue(&other).unwrap_err().starts_with("Unformatted"));
        assert!(add_file(&mut other, "MORE.BIN", &[1], true).is_err());
        assert!(delete_file(&mut other, "GAME.BIN").is_err());

        // the first entry of the directory (sector &C1) loses its blocks
        let mut sector = disc.sector_read_bytes(Head::A, 0, 0xc1).unwrap();
        sector[16..32].fill(0);
        disc.sector_write_bytes(Head::A, 0, 0xc1, &sector).unwrap();
        let files = catalogue(&disc).unwrap().files;
        assert_eq!((files[0].name.as_str(), files[0].bytes), ("GAME.BIN", 0));
        assert!(read_file(&disc, "GAME.BIN", false).unwrap_err().contains("Corrupted"));
    }

    /// ParaDOS's 400K format: blocs of 2K, the files read back and counted by it.
    #[test]
    fn a_parados_disc_is_read_and_written() {
        let mut disc = DiscImage::new(80, 1);
        for track in 0..80 {
            let sectors = (0x91..=0x9a).map(|r| crate::disc_image::Sector::new(track, 0, r, 2, 0xe5)).collect();
            let track = crate::disc_image::Track { track, head: 0, gap3: 0x26, filler: 0xe5, sectors };
            disc.set_track(0, track.track, track).unwrap();
        }
        let data: Vec<u8> = (0..60_000u32).map(|i| (i * 7) as u8).collect();
        add_file(&mut disc, "BIG.BIN", &data, true).unwrap();
        let list = catalogue(&disc).unwrap();
        assert_eq!((list.format, list.free_kilobytes), ("PARADOS", 396 - 60));
        assert_eq!((list.files[0].kilobytes, list.files[0].first), (60, Some((0, 0x99))));
        assert_eq!(read_file(&disc, "BIG.BIN", false).unwrap(), data);
        delete_file(&mut disc, "BIG.BIN").unwrap();
        assert_eq!(catalogue(&disc).unwrap().free_kilobytes, 396);
    }

    /// BASIC and binary files start, a binary if it says where; data does not.
    #[test]
    fn the_programs_of_a_disc() {
        let mut disc = data_disc();
        add_file(&mut disc, "GAME.BIN", &[0xc9], true).unwrap();
        set_header(&mut disc, "GAME.BIN", 2, 0x4000, 0x4000).unwrap();
        add_file(&mut disc, "DATA.BIN", &[0xc9], true).unwrap();
        add_file(&mut disc, "LIST.BAS", b"10 CLS\r\n\x1a", false).unwrap();
        add_file(&mut disc, "README", b"hello", false).unwrap();
        add_file(&mut disc, "SCREEN.SCR", &[1], true).unwrap();
        set_header(&mut disc, "SCREEN.SCR", 4, 0xc000, 0).unwrap();
        let files = catalogue(&disc).unwrap().files;
        let of = |name: &str| files.iter().find(|f| f.name == name).unwrap().runnable();
        assert_eq!(of("GAME.BIN"), Some(Ok(())));
        assert!(matches!(of("DATA.BIN"), Some(Err(_))), "no execution address");
        assert_eq!(of("LIST.BAS"), Some(Ok(())));
        assert_eq!(of("README"), None);
        assert_eq!(of("SCREEN.SCR"), None);
    }

    /// A DSK made by cpclib's own manager reads the same here.
    #[test]
    fn a_disc_written_by_cpclib_reads_the_same() {
        let mut dsk = cpclib_disc::builder::single_head_data_dsk();
        let name = AmsdosFileName::try_from("0:PROG.BIN").unwrap();
        let file = AmsdosFile::binary_file_from_buffer(&name, 0x8000, 0x8000, &[0x55; 3000]).unwrap();
        AmsdosManagerMut::new_from_disc(&mut dsk, Head::A)
            .add_file(&file, None, false, true, AmsdosAddBehavior::FailIfPresent)
            .unwrap();
        let mut bytes = Vec::new();
        dsk.to_buffer(&mut bytes);
        let disc = DiscImage::from_bytes(&bytes).unwrap();
        let list = catalogue(&disc).unwrap();
        assert_eq!(list.files.len(), 1);
        assert!(list.files[0].read_only);
        assert_eq!(list.files[0].header.as_ref().unwrap().load, 0x8000);
        assert_eq!(read_file(&disc, "PROG.BIN", false).unwrap(), vec![0x55; 3000]);
    }

    /// On a disc loaded from an HFE, the files written are in its bitstream once saved.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_file_written_on_an_hfe_disc_is_in_its_bitstream() {
        let hfe = data_disc().encoded(true).unwrap();
        let mut disc = crate::disc_image::load_disc_bytes(&hfe, "disc.hfe", None).unwrap();
        assert!(disc.is_bitstream());
        add_file(&mut disc, "SAVED.BIN", &[0xaa; 2000], true).unwrap();
        rename_file(&mut disc, "SAVED.BIN", "KEPT.BIN").unwrap();
        let saved = disc.encoded(true).unwrap();
        let again = crate::disc_image::load_disc_bytes(&saved, "disc.hfe", None).unwrap();
        assert_eq!(catalogue(&again).unwrap().files[0].name, "KEPT.BIN");
        assert_eq!(read_file(&again, "KEPT.BIN", false).unwrap(), vec![0xaa; 2000]);
    }
}


#[cfg(test)]
mod catart_tests {
    use super::*;

    /// A CatArt entry: its bytes as CAT prints them (bit 7 off), each a character.
    #[test]
    fn names_are_printed_as_cat_prints_them() {
        let mut disc = DiscImage::formatted_data();
        add_file(&mut disc, "0:HELLO.BAS", b"x", true).unwrap();
        let mut entry = [0u8; 32];
        entry[1..12].copy_from_slice(&[0x1f, 30, 12, 0x0f, 3, 0xe7, b'C', b'A', b'T', b' ', b' ']);
        disc.write_sector_bytes(0, 0, 0, 0, 32, &entry).unwrap();
        let catalogue = catalogue(&disc).unwrap();
        let printed: Vec<&str> = catalogue.files.iter().map(|f| f.printed.as_str()).collect();
        assert_eq!(printed, ["HELLO.BAS", "\u{1f}\u{1e}\u{c}\u{f}\u{3}gCA.T"]);
    }
}
