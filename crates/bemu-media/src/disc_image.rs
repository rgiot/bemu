//! The disc as the FDC sees it: tracks holding sectors, each with the ID
//! (C/H/R/N), the ST1/ST2 flags recorded on the medium and its data.
//!
//! `cpclib-disc` keeps most of that private (a sector's C/H/N and stored
//! ST1/ST2 are not reachable, and a track cannot be built from outside),
//! and only reads *extended* DSK images. The FDC needs all of it - to compare
//! full sector IDs, to report CRC errors and deleted marks the way the
//! recorded flags say, to format - so it works on this model, loaded from
//! standard or extended DSK bytes and written back as extended DSK bytes.

use crate::card_folder::has_extension;
use cpclib_disc::AnyDisc;

const DISC_INFO_LEN: usize = 0x100;
const TRACK_INFO_LEN: usize = 0x100;
const STANDARD_SIGNATURE: &[u8] = b"MV - CPC";
const EXTENDED_SIGNATURE: &[u8] = b"EXTENDED CPC DSK File\r\nDisk-Info\r\n";
const TRACK_SIGNATURE: &[u8] = b"Track-Info\r\n";
const CREATOR: &[u8; 14] = b"cpc-emulator  ";

/// Offsets inside the disc information block.
const NB_TRACKS: usize = 0x30;
const NB_HEADS: usize = 0x31;
const TRACK_SIZE: usize = 0x32;
const TRACK_SIZE_TABLE: usize = 0x34;
/// Offsets inside a track information block.
const TRACK_NUMBER: usize = 0x10;
const TRACK_HEAD: usize = 0x11;
const TRACK_SIZE_CODE: usize = 0x14;
const TRACK_NB_SECTORS: usize = 0x15;
const TRACK_GAP3: usize = 0x16;
const TRACK_FILLER: usize = 0x17;
const TRACK_SECTOR_INFOS: usize = 0x18;
const SECTOR_INFO_LEN: usize = 8;
/// A track information block holds at most this many sector descriptions.
const MAX_SECTORS_PER_TRACK: usize = (TRACK_INFO_LEN - TRACK_SECTOR_INFOS) / SECTOR_INFO_LEN;

/// ST1/ST2 flags a sector can carry from the medium.
pub mod flag {
    /// ST1: CRC error in the ID or data field.
    pub const ST1_DATA_ERROR: u8 = 1 << 5;
    /// ST2: CRC error in the data field.
    pub const ST2_DATA_ERROR_IN_DATA: u8 = 1 << 5;
    /// ST2: the sector carries a deleted data address mark.
    pub const ST2_CONTROL_MARK: u8 = 1 << 6;
    /// ST1 and ST2: no data address mark after the ID.
    pub const ST1_MISSING_ADDRESS_MARK: u8 = 1 << 0;
    pub const ST2_MISSING_DATA_MARK: u8 = 1 << 0;
}

/// Where the sectors of a track lie, in microseconds after the index hole, when the medium says
/// it (a bitstream image): the first byte of each ID field, the byte after its CRC, the first data
/// byte, and the length of a revolution.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrackTiming {
    pub id_start: Vec<u64>,
    pub id_end: Vec<u64>,
    pub data_start: Vec<u64>,
    pub period: u64,
}

/// `128 << n`: the size the N field of an ID announces.
pub const fn size_from_code(n: u8) -> usize {
    128usize << if n > 7 { 7 } else { n }
}

/// Smallest N whose announced size holds `len` bytes.
#[cfg(test)]
pub(crate) fn size_code_from_len(len: usize) -> u8 {
    let mut n = 0u8;
    while n < 7 && size_from_code(n) < len {
        n += 1;
    }
    n
}

/// One sector: its ID as recorded, the flags of the medium and the data.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sector {
    pub c: u8,
    pub h: u8,
    pub r: u8,
    pub n: u8,
    /// ST1 as recorded (data/ID CRC error, ...)
    pub st1: u8,
    /// ST2 as recorded (data CRC error, deleted mark, ...)
    pub st2: u8,
    /// Raw data. Longer than the nominal size when the image stores several
    /// copies of a sector (weak/fuzzy sectors): see [`Sector::copies`].
    pub data: Vec<u8>,
}

impl Sector {
    /// A sector of the size its N announces, filled with `filler`.
    pub fn new(c: u8, h: u8, r: u8, n: u8, filler: u8) -> Self {
        Self {
            c,
            h,
            r,
            n,
            st1: 0,
            st2: 0,
            data: vec![filler; size_from_code(n)],
        }
    }

    /// Size the ID announces.
    pub fn nominal_len(&self) -> usize {
        size_from_code(self.n)
    }

    /// Number of complete copies of the data stored (1 for a normal sector).
    pub fn copies(&self) -> usize {
        (self.data.len() / self.nominal_len().max(1)).max(1)
    }

    /// The nominal-size window of copy `copy` (modulo the copies present),
    /// padded with `filler` if the image stored less than the ID announces.
    pub fn read_copy(&self, copy: usize, filler: u8) -> Vec<u8> {
        let len = self.nominal_len();
        let start = (copy % self.copies()) * len;
        let mut bytes: Vec<u8> = self.data.iter().skip(start).take(len).copied().collect();
        bytes.resize(len, filler);
        bytes
    }

    pub fn is_deleted(&self) -> bool {
        self.st2 & flag::ST2_CONTROL_MARK != 0
    }
}

/// What an editor changes of a sector: its ID, its flags, the bytes stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectorEdit {
    pub c: u8,
    pub h: u8,
    pub r: u8,
    pub n: u8,
    /// A deleted data address mark.
    pub deleted: bool,
    /// A CRC error in the ID field (ST1 data error alone).
    pub id_error: bool,
    /// A CRC error in the data field (ST1 data error and ST2 data error in data).
    pub data_error: bool,
    /// The bytes stored (every copy).
    pub stored: usize,
}

impl SectorEdit {
    /// The sector as it is.
    pub fn of(sector: &Sector) -> Self {
        let error = sector.st1 & flag::ST1_DATA_ERROR != 0;
        let in_data = sector.st2 & flag::ST2_DATA_ERROR_IN_DATA != 0;
        Self {
            c: sector.c,
            h: sector.h,
            r: sector.r,
            n: sector.n,
            deleted: sector.is_deleted(),
            id_error: error && !in_data,
            data_error: error && in_data,
            stored: sector.data.len(),
        }
    }
}

/// A formatted track.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Track {
    pub track: u8,
    pub head: u8,
    pub gap3: u8,
    pub filler: u8,
    /// In the order they pass under the head after the index hole.
    pub sectors: Vec<Sector>,
}

impl Track {
    /// The bytes its sectors store, but the one `index`.
    fn stored_without(&self, index: usize) -> usize {
        self.sectors.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, sector)| sector.data.len()).sum()
    }
}

/// Whether the sectors of a track, which store `bytes`, fit a DSK: it gives the size of a track in
/// 256 bytes, on a byte.
fn room_for(bytes: usize) -> Result<(), String> {
    const MOST: usize = 0xff * 256 - TRACK_INFO_LEN;
    if bytes <= MOST {
        Ok(())
    } else {
        Err(format!("{bytes} bytes: a track of a DSK stores {MOST}"))
    }
}

/// A whole disc, indexed by (head, track). Its serde form is all of it, to the last cell (an image
/// file keeps less); one that comes from elsewhere is to be looked at with [`Self::is_whole`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DiscImage {
    nb_tracks: u8,
    nb_heads: u8,
    /// `tracks[track * nb_heads + head]`; `None` = unformatted
    tracks: Vec<Option<Track>>,
    /// The cells of each track, for a disc loaded from a bitstream (HFE): the medium itself, read
    /// and written by the HxC library. The tracks above are the sectors it finds on them,
    /// `timings` where they lie, `marks` the first cell of each sector's data address mark.
    bitstream: Option<crate::hfe::Bitstream>,
    timings: Vec<Option<TrackTiming>>,
    marks: Vec<Vec<Option<usize>>>,
}

impl DiscImage {
    /// A formatted AMSDOS DATA disc: 40 tracks of 9 sectors &C1-&C9 (interleaved), filled with &E5.
    pub fn formatted_data() -> Self {
        let mut disc = Self::new(40, 1);
        for track in 0..40 {
            let sectors = [0xc1, 0xc6, 0xc2, 0xc7, 0xc3, 0xc8, 0xc4, 0xc9, 0xc5]
                .iter()
                .map(|&r| Sector::new(track, 0, r, 2, 0xe5))
                .collect();
            let track = Track { track, head: 0, gap3: 0x4e, filler: 0xe5, sectors };
            disc.set_track(0, track.track, track).expect("a track of the disc");
        }
        disc
    }

    /// Whether its parts agree with one another: a disc read by serde may be anything.
    pub fn is_whole(&self) -> bool {
        let slots = usize::from(self.nb_tracks) * usize::from(self.nb_heads);
        (1..=2).contains(&self.nb_heads)
            && [self.tracks.len(), self.timings.len(), self.marks.len()] == [slots; 3]
            && self.tracks.iter().zip(self.timings.iter().zip(&self.marks)).all(|(track, (timing, marks))| {
                let sectors = track.as_ref().map_or(0, |track| track.sectors.len());
                let timed = timing.as_ref().is_none_or(|timing| {
                    [timing.id_start.len(), timing.id_end.len(), timing.data_start.len()] == [sectors; 3]
                });
                timed && (marks.is_empty() || marks.len() == sectors)
            })
            && self.bitstream.as_ref().is_none_or(|bitstream| {
                bitstream.is_whole() && bitstream.tracks.len() >= usize::from(self.nb_tracks)
            })
    }

    /// An unformatted disc.
    pub fn new(nb_tracks: u8, nb_heads: u8) -> Self {
        let nb_heads = nb_heads.clamp(1, 2);
        let slots = usize::from(nb_tracks) * usize::from(nb_heads);
        Self {
            nb_tracks,
            nb_heads,
            tracks: vec![None; slots],
            bitstream: None,
            timings: vec![None; slots],
            marks: vec![Vec::new(); slots],
        }
    }

    /// A disc whose medium is the bitstream of an HFE image: the FDC reads the sectors the
    /// library found on it (`found[track][side]`), where they lie.
    pub(crate) fn from_bitstream(
        bitstream: crate::hfe::Bitstream,
        found: &[[Vec<crate::hfe::FoundSector>; 2]],
    ) -> Self {
        let nb_tracks = bitstream.tracks.len().min(255) as u8;
        let mut image = Self::new(nb_tracks, bitstream.sides);
        for track in 0..nb_tracks {
            for head in 0..image.nb_heads {
                image.set_found(
                    &bitstream,
                    head,
                    track,
                    &found[usize::from(track)][usize::from(head)],
                );
            }
        }
        image.bitstream = Some(bitstream);
        image
    }

    /// The sectors found on a track of `bitstream` become the image's (track, timing, marks).
    fn set_found(
        &mut self,
        bitstream: &crate::hfe::Bitstream,
        head: u8,
        track: u8,
        found: &[crate::hfe::FoundSector],
    ) {
        let Some(slot) = self.slot(head, track) else {
            return;
        };
        let cells = &bitstream.tracks[usize::from(track)][usize::from(head)];
        if found.is_empty() {
            self.tracks[slot] = None;
            self.timings[slot] = None;
            self.marks[slot] = Vec::new();
            return;
        }
        let us = |cell: usize| (cell as f64 * bitstream.cell_us()).round() as u64;
        let mut timing = TrackTiming {
            id_start: Vec::new(),
            id_end: Vec::new(),
            data_start: Vec::new(),
            period: us(cells.len),
        };
        let mut sectors = Vec::new();
        let mut marks = Vec::new();
        for f in found {
            let mut sector = Sector::new(f.id[0], f.id[1], f.id[2], f.id[3], 0);
            sector.data = f.copies.concat();
            if !f.id_crc_ok {
                sector.st1 |= flag::ST1_DATA_ERROR;
            }
            match f.data_at {
                None => {
                    sector.st1 |= flag::ST1_MISSING_ADDRESS_MARK;
                    sector.st2 |= flag::ST2_MISSING_DATA_MARK;
                }
                Some(_) => {
                    if !f.data_crc_ok {
                        sector.st1 |= flag::ST1_DATA_ERROR;
                        sector.st2 |= flag::ST2_DATA_ERROR_IN_DATA;
                    }
                    if f.deleted {
                        sector.st2 |= flag::ST2_CONTROL_MARK;
                    }
                }
            }
            timing.id_start.push(us(f.id_at));
            timing.id_end.push(us(f.id_at + 6 * 16));
            timing
                .data_start
                .push(us(f.data_at.unwrap_or(f.id_at + 60 * 16)));
            marks.push(f.data_at.map(|d| (d + cells.len - 16) % cells.len.max(1)));
            sectors.push(sector);
        }
        self.tracks[slot] = Some(Track {
            track,
            head,
            gap3: 0x4e,
            filler: 0xe5,
            sectors,
        });
        self.timings[slot] = Some(timing);
        self.marks[slot] = marks;
    }

    /// Write `bytes` at `offset` in copy `copy` of sector `index` of a track (an editor's change).
    /// On a bitstream, copy 0 only: the medium holds one.
    pub fn write_sector_bytes(
        &mut self,
        head: u8,
        track: u8,
        index: usize,
        copy: usize,
        offset: usize,
        bytes: &[u8],
    ) -> Result<(), String> {
        if self.is_bitstream() && copy != 0 {
            return Err("a bitstream (HFE) disc holds one copy of a sector".to_owned());
        }
        let t = self
            .track_mut(head, track)
            .ok_or_else(|| format!("track {track} side {head}: not formatted"))?;
        let sector = t
            .sectors
            .get_mut(index)
            .ok_or_else(|| format!("track {track}: no sector {index}"))?;
        let start = (copy % sector.copies()) * sector.nominal_len() + offset;
        let end = start + bytes.len();
        if end > sector.data.len() {
            return Err(format!(
                "0x{:02X}: {} bytes stored, {end} written",
                sector.r,
                sector.data.len()
            ));
        }
        sector.data[start..end].copy_from_slice(bytes);
        self.sector_written(head, track, index);
        Ok(())
    }

    /// Change the ID, the flags or the bytes stored of sector `index` of a track (an editor's
    /// change, a DSK only: the IDs of a bitstream are cells of its medium).
    pub fn edit_sector(&mut self, head: u8, track: u8, index: usize, edit: &SectorEdit) -> Result<(), String> {
        if self.is_bitstream() {
            return Err("the IDs of a bitstream (HFE) disc are edited on a DSK".to_owned());
        }
        let t = self
            .track_mut(head, track)
            .ok_or_else(|| format!("track {track} side {head}: not formatted"))?;
        let filler = t.filler;
        let others = t.stored_without(index);
        let sector = t
            .sectors
            .get_mut(index)
            .ok_or_else(|| format!("track {track}: no sector {index}"))?;
        // (a DSK reads 0 as the size of the N)
        if edit.stored == 0 || edit.stored > 0x8000 {
            return Err(format!("{} bytes: a sector stores 1 to 32768", edit.stored));
        }
        room_for(others + edit.stored)?;
        sector.c = edit.c;
        sector.h = edit.h;
        sector.r = edit.r;
        sector.n = edit.n;
        sector.data.resize(edit.stored, filler);
        let error = flag::ST1_DATA_ERROR;
        let in_data = flag::ST2_DATA_ERROR_IN_DATA;
        sector.st1 &= !error;
        sector.st2 &= !(in_data | flag::ST2_CONTROL_MARK);
        if edit.data_error {
            sector.st1 |= error;
            sector.st2 |= in_data;
        } else if edit.id_error {
            sector.st1 |= error;
        }
        if edit.deleted {
            sector.st2 |= flag::ST2_CONTROL_MARK;
        }
        Ok(())
    }

    /// Add a copy of sector `index` (a weak sector: the FDC reads them in turn), the same as its
    /// last one; or remove its last copy (`add` false). A DSK only.
    pub fn sector_copies(&mut self, head: u8, track: u8, index: usize, add: bool) -> Result<usize, String> {
        if self.is_bitstream() {
            return Err("the copies of a sector are kept in a DSK, not in a bitstream (HFE)".to_owned());
        }
        let t = self
            .track_mut(head, track)
            .ok_or_else(|| format!("track {track} side {head}: not formatted"))?;
        let filler = t.filler;
        let others = t.stored_without(index);
        let sector = t
            .sectors
            .get_mut(index)
            .ok_or_else(|| format!("track {track}: no sector {index}"))?;
        let (len, copies) = (sector.nominal_len(), sector.copies());
        if add {
            let stored = (copies + 1) * len;
            if stored > usize::from(u16::MAX) {
                return Err(format!("{stored} bytes: too many for a sector"));
            }
            room_for(others + stored)?;
            let last = sector.read_copy(copies - 1, filler);
            sector.data.truncate(copies * len);
            sector.data.extend(last);
        } else if copies > 1 {
            sector.data.truncate((copies - 1) * len);
        } else {
            return Err("a sector keeps one copy".to_owned());
        }
        Ok(sector.copies())
    }

    /// The disc was loaded from a bitstream (HFE).
    pub fn is_bitstream(&self) -> bool {
        self.bitstream.is_some()
    }

    /// Where the sectors of a track lie when the medium says it (a bitstream).
    pub fn track_timing(&self, head: u8, track: u8) -> Option<&TrackTiming> {
        self.slot(head, track)
            .and_then(|slot| self.timings[slot].as_ref())
    }

    /// The FDC wrote sector `index` of a track: on a bitstream, the library writes it when the
    /// disc is saved (a deleted data mark is encoded at once).
    pub fn sector_written(&mut self, head: u8, track: u8, index: usize) {
        let Some(slot) = self.slot(head, track) else {
            return;
        };
        let (Some(bitstream), Some(t)) = (self.bitstream.as_mut(), self.tracks[slot].as_ref())
        else {
            return;
        };
        let (Some(sector), Some(Some(mark_at))) =
            (t.sectors.get(index), self.marks[slot].get(index))
        else {
            return;
        };
        let data = sector.read_copy(0, t.filler);
        bitstream.sector_written(
            usize::from(track),
            usize::from(head),
            sector.r,
            t.sectors.iter().filter(|other| other.r == sector.r).count() == 1,
            *mark_at,
            sector.is_deleted(),
            &data,
        );
    }

    /// The FDC formatted a track: on a bitstream, write its cells again (gaps, IDs, data fields of
    /// the filler) and take the sectors the library finds on them.
    pub fn track_formatted(&mut self, head: u8, track: u8) {
        let Some(slot) = self.slot(head, track) else {
            return;
        };
        let Some(t) = self.tracks[slot].clone() else {
            return;
        };
        let Some(mut bitstream) = self.bitstream.take() else {
            self.timings[slot] = None;
            return;
        };
        let ids: Vec<[u8; 4]> = t.sectors.iter().map(|s| [s.c, s.h, s.r, s.n]).collect();
        let n = t.sectors.first().map_or(2, |s| s.n);
        let (tr, side) = (usize::from(track), usize::from(head));
        let len = bitstream.tracks[tr][side].len;
        bitstream.tracks[tr][side] =
            crate::hfe::BitTrack::formatted(len, &ids, n, t.gap3, t.filler);
        bitstream.rebuild(tr, side);
        match bitstream.sectors(tr, side) {
            Ok(found) => self.set_found(&bitstream, head, track, &found),
            Err(e) => eprintln!("formatting track {track}: {e}"),
        }
        self.bitstream = Some(bitstream);
    }

    /// The disc as an HFE image (version 3, written by the HxC library), when it was loaded from
    /// one, with what the FDC wrote.
    pub(crate) fn save_hfe(&mut self) -> Option<Result<Vec<u8>, String>> {
        self.bitstream.as_mut().map(crate::hfe::Bitstream::save)
    }

    /// The disc as an image file: an HFE image (version 3) when `hfe` (its bitstream with what
    /// the FDC wrote, or its sectors encoded by the library when it came from a DSK), else an
    /// extended DSK (its sectors, whatever it was loaded from).
    pub fn encoded(&self, hfe: bool) -> Result<Vec<u8>, String> {
        if !hfe {
            for t in self.tracks.iter().flatten() {
                room_for(t.stored_without(usize::MAX)).map_err(|e| format!("track {} side {}: {e}", t.track, t.head))?;
            }
            return Ok(self.to_bytes());
        }
        match self.clone().save_hfe() {
            Some(bytes) => bytes,
            None => crate::hfe::Bitstream::from_dsk(&self.to_bytes()),
        }
    }

    /// Whether it was loaded from an HFE image (it is saved as one).
    pub fn is_hfe(&self) -> bool {
        self.bitstream.is_some()
    }

    pub fn nb_tracks(&self) -> u8 {
        self.nb_tracks
    }

    pub fn nb_heads(&self) -> u8 {
        self.nb_heads
    }

    pub fn is_double_sided(&self) -> bool {
        self.nb_heads > 1
    }

    fn slot(&self, head: u8, track: u8) -> Option<usize> {
        (track < self.nb_tracks && head < self.nb_heads)
            .then(|| usize::from(track) * usize::from(self.nb_heads) + usize::from(head))
    }

    pub fn track(&self, head: u8, track: u8) -> Option<&Track> {
        self.slot(head, track)
            .and_then(|slot| self.tracks[slot].as_ref())
    }

    pub fn track_mut(&mut self, head: u8, track: u8) -> Option<&mut Track> {
        let slot = self.slot(head, track)?;
        self.tracks[slot].as_mut()
    }

    /// Replace (format) a track. Fails when the position is outside the disc.
    pub fn set_track(&mut self, head: u8, track: u8, value: Track) -> Result<(), String> {
        let slot = self
            .slot(head, track)
            .ok_or_else(|| format!("track {track} head {head} is outside the disc"))?;
        self.tracks[slot] = Some(value);
        Ok(())
    }

    /// Load a standard or extended DSK image.
    pub fn from_bytes(buffer: &[u8]) -> Result<Self, String> {
        if buffer.len() < DISC_INFO_LEN {
            return Err(format!(
                "DSK file is only {} bytes, too short for its header",
                buffer.len()
            ));
        }
        let extended = starts_with_ignore_case(buffer, b"EXTENDED");
        if !extended && !starts_with_ignore_case(buffer, STANDARD_SIGNATURE) {
            return Err("Not a DSK file (unknown signature)".to_owned());
        }

        let nb_tracks = buffer[NB_TRACKS];
        let nb_heads = buffer[NB_HEADS];
        if nb_heads != 1 && nb_heads != 2 {
            return Err(format!("Unsupported number of heads: {nb_heads}"));
        }
        let nb_slots = usize::from(nb_tracks) * usize::from(nb_heads);
        let mut image = Self::new(nb_tracks, nb_heads);

        let standard_track_size = usize::from(u16::from_le_bytes([
            buffer[TRACK_SIZE],
            buffer[TRACK_SIZE + 1],
        ]));
        if !extended && (standard_track_size < TRACK_INFO_LEN || standard_track_size % 256 != 0) {
            return Err(format!(
                "Invalid standard DSK track size {standard_track_size}"
            ));
        }
        // (a standard image too: it is written back as an extended one, with the table)
        if TRACK_SIZE_TABLE + nb_slots > DISC_INFO_LEN {
            return Err(format!(
                "{nb_tracks} tracks x {nb_heads} heads do not fit the disc information block"
            ));
        }

        let mut offset = DISC_INFO_LEN;
        for slot in 0..nb_slots {
            let size = if extended {
                usize::from(buffer[TRACK_SIZE_TABLE + slot]) * 256
            } else {
                standard_track_size
            };
            if size == 0 {
                continue; // unformatted
            }
            let block = buffer
                .get(offset..offset + size)
                .ok_or_else(|| format!("DSK file ends inside track slot {slot}"))?;
            image.tracks[slot] = Some(parse_track(block, extended)?);
            offset += size;
        }
        Ok(image)
    }

    /// Serialise as an extended DSK image.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; DISC_INFO_LEN];
        out[..EXTENDED_SIGNATURE.len()].copy_from_slice(EXTENDED_SIGNATURE);
        out[0x22..0x30].copy_from_slice(CREATOR);
        out[NB_TRACKS] = self.nb_tracks;
        out[NB_HEADS] = self.nb_heads;

        for (slot, track) in self.tracks.iter().enumerate() {
            let Some(track) = track else {
                continue;
            };
            let start = out.len();
            write_track(track, &mut out);
            out[TRACK_SIZE_TABLE + slot] = ((out.len() - start) / 256) as u8;
        }
        out
    }

    /// The AMSDOS directory of side 0/track 0 (the layout every CPC disc
    /// uses, `|CPM` or not): 2048 bytes, the first 4 512-byte sectors in
    /// logical (R) order regardless of the physical interleave, decoded as
    /// 64 32-byte entries. Deleted entries (user number &E5) are left out;
    /// entries whose extent number isn't 0 (a file bigger than 16 blocks
    /// continues onto more entries) are merged into their first one, since
    /// that's what "the file exists" means to a catalog listing.
    pub fn amsdos_catalog(&self) -> Vec<AmsdosEntry> {
        // where the directory is, by the sector numbers of the first track (CPCEC's probes): a
        // data disc has it on track 0 (sectors &C1), a system disc after its two reserved
        // tracks (&41), an IBM disc after one (&01)
        let first = self
            .track(0, 0)
            .and_then(|track| track.sectors.iter().map(|s| s.r).min());
        let directory_track = match first {
            Some(0x41) => 2,
            Some(0x01) => 1,
            _ => 0,
        };
        let Some(track) = self.track(0, directory_track).or_else(|| self.track(0, 0)) else {
            return Vec::new();
        };
        let mut sectors: Vec<&Sector> = track.sectors.iter().collect();
        sectors.sort_by_key(|s| s.r);

        let mut directory = Vec::with_capacity(2048);
        for sector in sectors {
            directory.extend_from_slice(&sector.data);
            if directory.len() >= 2048 {
                break;
            }
        }
        directory.resize(2048, 0xe5);

        let mut entries: Vec<AmsdosEntry> = Vec::new();
        for raw in directory.chunks_exact(32) {
            let user = raw[0];
            if user == 0xe5 || user > 15 {
                continue; // empty slot
            }
            let extent = raw[12];
            let name: String = raw[1..9].iter().map(|&b| (b & 0x7f) as char).collect();
            let extension: String = raw[9..12].iter().map(|&b| (b & 0x7f) as char).collect();
            let hidden = raw[10] & 0x80 != 0;
            let entry = AmsdosEntry {
                user,
                name: name.trim_end().to_owned(),
                extension: extension.trim_end().to_owned(),
                hidden,
                records: raw[15],
            };
            if extent == 0 {
                entries.push(entry);
            }
            // extent != 0: a continuation of the entry already pushed for
            // this name - nothing more to record for a catalog listing.
        }
        entries
    }
}

/// One AMSDOS directory entry, as `CAT` would list it (`user:name.extension`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmsdosEntry {
    pub user: u8,
    pub name: String,
    pub extension: String,
    /// The "system" attribute (extension bit 7 of its 2nd character):
    /// `CAT` itself does not list these.
    pub hidden: bool,
    /// Records used in the entry's first extent (at most 128, one per 128
    /// bytes): not the file's real length for anything bigger than 16KB,
    /// but enough to rank entries by roughly how big they are.
    pub records: u8,
}

impl AmsdosEntry {
    /// `NAME.EXT` the way `RUN"..."` expects it.
    pub fn filename(&self) -> String {
        if self.extension.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.name, self.extension)
        }
    }

    /// Whether this looks like an actual file rather than a "CATART"
    /// directory entry - many demos replace their catalog with entries
    /// whose name/extension bytes are cursor-control codes and colour
    /// changes rather than text, so that `CAT` itself draws a picture (the
    /// firmware's `PRINT` prints those bytes as VDU commands, not
    /// characters). A real AMSDOS filename never contains one of those
    /// (0x00-0x1F): only space-padding and printable characters.
    pub fn is_plausible_filename(&self) -> bool {
        let printable = |s: &str| s.bytes().all(|b| (0x20..0x7f).contains(&b));
        !self.name.is_empty() && printable(&self.name) && printable(&self.extension)
    }
}

impl TryFrom<&AnyDisc> for DiscImage {
    type Error = String;

    /// Convert a `cpclib-disc` disc by way of its own DSK serialisation.
    fn try_from(disc: &AnyDisc) -> Result<Self, String> {
        match disc {
            AnyDisc::Edsk(dsk) => {
                let mut bytes = Vec::new();
                dsk.to_buffer(&mut bytes);
                Self::from_bytes(&bytes)
            }
            // cpclib-disc knows HFE images on the desktop only (its `hfe` feature wraps a C library)
            #[cfg(not(target_arch = "wasm32"))]
            AnyDisc::Hfe(_) => Err("HFE images are not supported by the FDC yet".to_owned()),
        }
    }
}

impl DiscImage {
    /// A blank disc in the data format (one side, 40 tracks of 9 sectors, 178K).
    pub fn blank_data() -> Self {
        let mut bytes = Vec::new();
        cpclib_disc::builder::single_head_data_dsk().to_buffer(&mut bytes);
        Self::from_bytes(&bytes).expect("the blank disc of the builder is a DSK")
    }
}

/// Load a standard or extended DSK image.
pub fn load_dsk(buffer: &[u8]) -> Result<DiscImage, String> {
    DiscImage::from_bytes(buffer)
}

/// The extensions of the disc images an archive is searched for.
const DISC_EXTENSIONS: [&str; 2] = ["dsk", "hfe"];

/// A disc image from the bytes of a file named `name`: a DSK or extended DSK, an HFE image (kept as
/// its bitstream), or a zip, 7z or tar.gz archive holding one of them. In an archive, `entry`
/// names the image (its path in the archive, the case ignored); without it the first DSK or HFE
/// file is taken.
pub fn load_disc_bytes(bytes: &[u8], name: &str, entry: Option<&str>) -> Result<DiscImage, String> {
    load_disc_inside(bytes, name, entry, 0)
}

/// [`load_disc_bytes`], of a file inside `depth` archives.
fn load_disc_inside(bytes: &[u8], name: &str, entry: Option<&str>, depth: usize) -> Result<DiscImage, String> {
    if is_archive(bytes) {
        if depth > 2 {
            return Err(format!("{name}: an archive in an archive, and so on"));
        }
        let (entry_name, data) = zip_entry(bytes, entry).map_err(|e| format!("{name}: {e}"))?;
        return load_disc_inside(&data, &entry_name, None, depth + 1)
            .map_err(|e| format!("{name}#{entry_name}: {e}"));
    }
    if let Some(entry) = entry {
        return Err(format!("{name} is not an archive, it has no {entry}"));
    }
    // by the content: a DSK named .hfe (as some assemblers write them) is a DSK
    let dsk = bytes.len() >= 8
        && (bytes[..8].eq_ignore_ascii_case(b"MV - CPC") || bytes[..8].eq_ignore_ascii_case(b"EXTENDED"));
    if crate::hfe::Bitstream::is_hfe(bytes) || (!dsk && has_extension(name, &["hfe"])) {
        let (bitstream, found) = crate::hfe::Bitstream::load(bytes)?;
        return Ok(DiscImage::from_bitstream(bitstream, &found));
    }
    load_dsk(bytes)
}

/// The name and content of the archive entry `wanted`, or of its first disc image.
fn zip_entry(bytes: &[u8], wanted: Option<&str>) -> Result<(String, Vec<u8>), String> {
    zip_entry_with(bytes, wanted, &DISC_EXTENSIONS, "disc image (.dsk, .hfe)")
}

/// Whether `bytes` is a zip, a 7z, a RAR or a gzip (tar.gz) archive.
pub fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(SEVENZ_MAGIC)
        || bytes.starts_with(RAR_MAGIC)
        || bytes.starts_with(&[0x1f, 0x8b])
}

/// "Rar!", then the end of the signature of a RAR 4 (`1A 07 00`) or a RAR 5 (`1A 07 01 00`).
const RAR_MAGIC: &[u8] = b"Rar!\x1a\x07";

const SEVENZ_MAGIC: &[u8] = &[b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C];

/// Every file of a 7z or tar.gz archive, with its path. (A zip is read entry by entry instead.)
fn unpack_all(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut files = Vec::new();
    let mut left = MAX_UNPACKED;
    if bytes.starts_with(SEVENZ_MAGIC) {
        let mut reader = sevenz_rust2::ArchiveReader::new(
            std::io::Cursor::new(bytes),
            sevenz_rust2::Password::empty(),
        )
        .map_err(|e| format!("7z: {e}"))?;
        reader
            .for_each_entries(|entry, data| {
                let content = read_capped(data, &mut left)?;
                if !entry.is_directory() {
                    files.push((entry.name().to_owned(), content));
                }
                Ok(true)
            })
            .map_err(|e| format!("7z: {e}"))?;
    } else if bytes.starts_with(RAR_MAGIC) {
        let mut archive = rar_reader::Archive::new(std::io::Cursor::new(bytes))
            .map_err(|e| format!("rar: {e}"))?;
        for index in 0..archive.entries().len() {
            let entry = &archive.entries()[index];
            if !entry.is_file() {
                continue;
            }
            // a path that would climb out of its folder is not a file of the program
            let Ok(path) = entry.sanitized_path() else { continue };
            // an entry that cannot be read (encrypted, a solid continuation) is left out, not the archive
            let mut content = Capped { bytes: Vec::new(), left };
            if archive.extract(index, &mut content).is_ok() {
                left = content.left;
                files.push((path, content.bytes));
            }
        }
    } else {
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
        for entry in archive.entries().map_err(|e| format!("tar.gz: {e}"))? {
            let mut entry = entry.map_err(|e| format!("tar.gz: {e}"))?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let name = entry
                .path()
                .map_err(|e| format!("tar.gz: {e}"))?
                .to_string_lossy()
                .into_owned();
            let content = read_capped(&mut entry, &mut left).map_err(|e| format!("tar.gz: {e}"))?;
            files.push((name, content));
        }
    }
    Ok(files)
}

/// The most the files read of an archive unpack to together: no medium of a CPC is larger, and a
/// small archive can claim any size.
const MAX_UNPACKED: u64 = 256 << 20;

/// The whole of an archive's entry, refused beyond what is `left` of [`MAX_UNPACKED`].
fn read_capped(entry: &mut dyn std::io::Read, left: &mut u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut content = Vec::new();
    entry.take(*left + 1).read_to_end(&mut content)?;
    *left = left.checked_sub(content.len() as u64).ok_or_else(too_much)?;
    Ok(content)
}

fn too_much() -> std::io::Error {
    std::io::Error::other("the archive unpacks to more than 256 MB")
}

/// What is written to it, refused beyond `left`.
struct Capped {
    bytes: Vec<u8>,
    left: u64,
}

impl std::io::Write for Capped {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.left = self.left.checked_sub(bytes.len() as u64).ok_or_else(too_much)?;
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Every file of an archive (zip, 7z or tar.gz) with its path, in the archive's order.
pub fn archive_files(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if !bytes.starts_with(b"PK\x03\x04") {
        return unpack_all(bytes);
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    let mut left = MAX_UNPACKED;
    for index in 0..archive.len() {
        // an entry that cannot be read (encrypted, an unknown method) is left out, not the archive
        let Ok(mut file) = archive.by_index(index) else { continue };
        if file.is_dir() {
            continue;
        }
        let name = file.name().to_owned();
        let Ok(data) = read_capped(&mut file, &mut left) else { continue };
        files.push((name, data));
    }
    Ok(files)
}

/// The name and content of the archive entry `wanted`, or of its first file with one of
/// `extensions` (`what` they are, for the error). The archive is a zip, a 7z or a tar.gz.
pub fn zip_entry_with(
    bytes: &[u8],
    wanted: Option<&str>,
    extensions: &[&str],
    what: &str,
) -> Result<(String, Vec<u8>), String> {
    let mut unpacked = Vec::new();
    let mut zip = None;
    let names: Vec<String> = if bytes.starts_with(b"PK\x03\x04") {
        let archive =
            zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let names = archive.file_names().map(str::to_owned).collect();
        zip = Some(archive);
        names
    } else {
        unpacked = unpack_all(bytes)?;
        unpacked.iter().map(|(name, _)| name.clone()).collect()
    };
    let files = || names.iter().filter(|n| !n.ends_with('/'));
    let chosen = match wanted {
        Some(wanted) => files()
            .find(|n| n.as_str() == wanted)
            .or_else(|| files().find(|n| n.eq_ignore_ascii_case(wanted)))
            .ok_or_else(|| {
                format!(
                    "no {wanted} in the archive (it holds: {})",
                    files().cloned().collect::<Vec<_>>().join(", ")
                )
            })?,
        None => files()
            .find(|n| has_extension(n, extensions))
            .ok_or_else(|| {
                format!(
                    "no {what} in the archive (it holds: {})",
                    files().cloned().collect::<Vec<_>>().join(", ")
                )
            })?,
    }
    .clone();
    if let Some(mut archive) = zip {
        let mut file = archive.by_name(&chosen).map_err(|e| e.to_string())?;
        let data = read_capped(&mut file, &mut MAX_UNPACKED.clone()).map_err(|e| e.to_string())?;
        return Ok((chosen, data));
    }
    let data = unpacked
        .into_iter()
        .find(|(name, _)| *name == chosen)
        .map(|(_, data)| data)
        .unwrap_or_default();
    Ok((chosen, data))
}

/// The content of the entry of the archive `bytes` (zip, 7z or tar.gz) whose file name is `name`'s
/// (the directories and the case ignored), if there is one.
pub fn zip_entry_by_file_name(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    if !is_archive(bytes) {
        return None;
    }
    let file_name = |path: &str| {
        path.replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_lowercase()
    };
    let wanted = file_name(name);
    if !bytes.starts_with(b"PK\x03\x04") {
        return unpack_all(bytes)
            .ok()?
            .into_iter()
            .find(|(path, _)| file_name(path) == wanted)
            .map(|(_, data)| data);
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let entry = archive
        .file_names()
        .find(|n| !n.ends_with('/') && file_name(n) == wanted)?
        .to_owned();
    let mut file = archive.by_name(&entry).ok()?;
    read_capped(&mut file, &mut MAX_UNPACKED.clone()).ok()
}

/// The paths of the disc images (DSK, HFE) the archive `bytes` (zip, 7z or tar.gz) holds, in the
/// archive's order; none when it is not an archive.
pub fn archive_disc_entries(bytes: &[u8]) -> Vec<String> {
    if !is_archive(bytes) {
        return Vec::new();
    }
    let names: Vec<String> = if bytes.starts_with(b"PK\x03\x04") {
        let Ok(mut archive) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else {
            return Vec::new();
        };
        // in the order they are stored in
        (0..archive.len())
            .filter_map(|i| archive.by_index_raw(i).ok().map(|f| f.name().to_owned()))
            .collect()
    } else {
        unpack_all(bytes)
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    names
        .into_iter()
        .filter(|n| !n.ends_with('/') && has_extension(n, &DISC_EXTENSIONS))
        .collect()
}

/// The disc images of the archive the disc argument `spec` names (`games.zip` or
/// `games.zip#side b.dsk`): see [`archive_disc_entries`]. None when `spec` is not an archive's.
#[cfg(not(target_arch = "wasm32"))]
pub fn archive_disc_entries_of_file(spec: &str) -> Vec<String> {
    let (path, _) = split_disc_spec(spec);
    if !has_extension(path, &ARCHIVE_EXTENSIONS) {
        return Vec::new();
    }
    std::fs::read(path)
        .map(|bytes| archive_disc_entries(&bytes))
        .unwrap_or_default()
}

/// A page has no file to read.
#[cfg(target_arch = "wasm32")]
pub fn archive_disc_entries_of_file(_spec: &str) -> Vec<String> {
    Vec::new()
}

/// The extensions of the archives a disc may come from.
const ARCHIVE_EXTENSIONS: [&str; 5] = ["zip", "7z", "rar", "gz", "tgz"];

/// Split a disc argument into the file and, for a zip archive, the entry after a `#`
/// (`games.zip#side b.dsk`). A `#` in a name that is not an archive's stays in the path.
pub fn split_disc_spec(spec: &str) -> (&str, Option<&str>) {
    match spec.rsplit_once('#') {
        Some((path, entry)) if has_extension(path, &ARCHIVE_EXTENSIONS) && !entry.is_empty() => {
            (path, Some(entry))
        }
        _ => (spec, None),
    }
}

/// Write `image` back to the file it was read from (`spec` as for [`load_disc_file`]): an HFE
/// image as HFE version 3 (by the HxC library, with what the FDC wrote), anything else as an
/// extended DSK. In a
/// zip archive the entry is replaced (the first disc image when none is named), the other files
/// kept.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_disc_file(spec: &str, image: &DiscImage) -> Result<(), String> {
    write_disc_file(spec, image, image.is_hfe())
}

/// [`save_disc_file`] in the format the file's name says (`.hfe`: an HFE image, `.dsk`: an
/// extended DSK), else the one the disc was loaded in: Save as, and converting. (Writing a disc
/// back to its own file keeps its format, whatever its name: a DSK named .hfe stays a DSK.)
#[cfg(not(target_arch = "wasm32"))]
pub fn save_disc_file_as(spec: &str, image: &DiscImage) -> Result<(), String> {
    let (path, entry) = split_disc_spec(spec);
    let named = entry.unwrap_or(path);
    let hfe = if has_extension(named, &["hfe"]) {
        true
    } else if has_extension(named, &["dsk"]) {
        false
    } else {
        image.is_hfe()
    };
    write_disc_file(spec, image, hfe)
}

#[cfg(not(target_arch = "wasm32"))]
fn write_disc_file(spec: &str, image: &DiscImage, hfe: bool) -> Result<(), String> {
    let (path, entry) = split_disc_spec(spec);
    let content = image.encoded(hfe)?;
    if has_extension(path, &["7z", "rar", "gz", "tgz"]) {
        return Err(format!(
            "{path}: a 7z, RAR or tar.gz archive cannot be written back"
        ));
    }
    if !has_extension(path, &["zip"]) {
        return bemu_base::file::write_whole(path, content).map_err(|e| format!("{path}: {e}"));
    }
    use std::io::{Read, Write};
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let (name, _) = zip_entry(&bytes, entry).map_err(|e| format!("{path}: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(&bytes)).map_err(|e| format!("{path}: {e}"))?;
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        let file_name = file.name().to_owned();
        if file_name == name {
            out.start_file(&file_name, options)
                .map_err(|e| e.to_string())?;
            out.write_all(&content).map_err(|e| e.to_string())?;
        } else if file.is_dir() {
            out.add_directory(&file_name, options)
                .map_err(|e| e.to_string())?;
        } else {
            let mut data = Vec::new();
            file.read_to_end(&mut data).map_err(|e| e.to_string())?;
            out.start_file(&file_name, options)
                .map_err(|e| e.to_string())?;
            out.write_all(&data).map_err(|e| e.to_string())?;
        }
    }
    let zipped = out.finish().map_err(|e| e.to_string())?.into_inner();
    bemu_base::file::write_whole(path, zipped).map_err(|e| format!("{path}: {e}"))
}

/// A disc image file: a DSK, an HFE, `archive.zip` (its first disc image) or `archive.zip#entry`.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_disc_file(spec: &str) -> Result<DiscImage, String> {
    let (path, entry) = split_disc_spec(spec);
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let name = std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path);
    load_disc_bytes(&bytes, name, entry).map_err(|e| {
        if e.starts_with(name) {
            e
        } else {
            format!("{name}: {e}")
        }
    })
}

fn starts_with_ignore_case(buffer: &[u8], prefix: &[u8]) -> bool {
    buffer
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

fn parse_track(block: &[u8], extended: bool) -> Result<Track, String> {
    if block.len() < TRACK_INFO_LEN || !starts_with_ignore_case(block, b"Track-Info") {
        return Err("Track information block expected".to_owned());
    }
    let nb_sectors = usize::from(block[TRACK_NB_SECTORS]);
    if nb_sectors > MAX_SECTORS_PER_TRACK {
        return Err(format!(
            "Track declares {nb_sectors} sectors, at most {MAX_SECTORS_PER_TRACK} fit its information block"
        ));
    }

    let mut sectors = Vec::with_capacity(nb_sectors);
    let mut data_at = TRACK_INFO_LEN;
    for index in 0..nb_sectors {
        let info = &block[TRACK_SECTOR_INFOS + index * SECTOR_INFO_LEN..][..SECTOR_INFO_LEN];
        let n = info[3];
        // A standard image gives every sector its nominal size; an extended
        // one records the real length (0 = nominal by convention).
        let recorded = usize::from(u16::from_le_bytes([info[6], info[7]]));
        let len = if !extended || recorded == 0 {
            size_from_code(n)
        } else {
            recorded
        };
        let data = block
            .get(data_at..data_at + len)
            .ok_or_else(|| format!("Track data ends inside sector {index}"))?
            .to_vec();
        data_at += len;
        sectors.push(Sector {
            c: info[0],
            h: info[1],
            r: info[2],
            n,
            st1: info[4],
            st2: info[5],
            data,
        });
    }

    Ok(Track {
        track: block[TRACK_NUMBER],
        head: block[TRACK_HEAD],
        gap3: block[TRACK_GAP3],
        filler: block[TRACK_FILLER],
        sectors,
    })
}

fn write_track(track: &Track, out: &mut Vec<u8>) {
    let start = out.len();
    out.resize(start + TRACK_INFO_LEN, 0);
    out[start..start + TRACK_SIGNATURE.len()].copy_from_slice(TRACK_SIGNATURE);
    out[start + TRACK_NUMBER] = track.track;
    out[start + TRACK_HEAD] = track.head;
    out[start + TRACK_SIZE_CODE] = track.sectors.first().map_or(2, |sector| sector.n);
    out[start + TRACK_NB_SECTORS] = track.sectors.len().min(MAX_SECTORS_PER_TRACK) as u8;
    out[start + TRACK_GAP3] = track.gap3;
    out[start + TRACK_FILLER] = track.filler;

    for (index, sector) in track.sectors.iter().take(MAX_SECTORS_PER_TRACK).enumerate() {
        let info = start + TRACK_SECTOR_INFOS + index * SECTOR_INFO_LEN;
        out[info..info + 6].copy_from_slice(&[
            sector.c, sector.h, sector.r, sector.n, sector.st1, sector.st2,
        ]);
        out[info + 6..info + 8].copy_from_slice(&(sector.data.len() as u16).to_le_bytes());
    }
    for sector in track.sectors.iter().take(MAX_SECTORS_PER_TRACK) {
        out.extend_from_slice(&sector.data);
    }
    while !(out.len() - start).is_multiple_of(256) {
        out.push(0);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// A file of the repository (the tests run in the crate's folder).
    fn repo_path(path: &str) -> String {
        format!("{}/../../{path}", env!("CARGO_MANIFEST_DIR"))
    }

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn same_sectors(a: &DiscImage, b: &DiscImage) {
        assert_eq!((a.nb_tracks(), a.nb_heads()), (b.nb_tracks(), b.nb_heads()));
        for track in 0..a.nb_tracks() {
            let (ta, tb) = (a.track(0, track).unwrap(), b.track(0, track).unwrap());
            let ids = |t: &Track| {
                t.sectors
                    .iter()
                    .map(|s| (s.c, s.h, s.r, s.n, s.data.clone()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(ids(ta), ids(tb), "track {track}");
        }
    }

    #[test]
    fn an_archive_lists_its_disc_images() {
        let zip = zip_of(&[
            ("readme.txt", b"x"),
            ("dir/", b""),
            ("b.DSK", b"x"),
            ("a.hfe", b"x"),
        ]);
        assert_eq!(archive_disc_entries(&zip), ["b.DSK", "a.hfe"]);
        assert!(archive_disc_entries(b"MV - CPC").is_empty());
        assert!(archive_disc_entries_of_file(&repo_path("validation/RHINO.DSK")).is_empty());
    }

    #[test]
    fn a_zip_gives_its_first_disc_image_or_the_one_named() {
        let rhino = std::fs::read(repo_path("validation/RHINO.DSK")).unwrap();
        let other = std::fs::read(repo_path("validation/demos/skoh/skoh.dsk")).unwrap();
        let zip = zip_of(&[
            ("readme.txt", b"hello"),
            ("dir/Rhino.dsk", &rhino),
            ("S&KOH.DSK", &other),
        ]);

        let first = load_disc_bytes(&zip, "pack.zip", None).unwrap();
        same_sectors(&first, &load_dsk(&rhino).unwrap());
        let named = load_disc_bytes(&zip, "pack.zip", Some("s&koh.dsk")).unwrap();
        same_sectors(&named, &load_dsk(&other).unwrap());

        let missing = load_disc_bytes(&zip, "pack.zip", Some("nope.dsk")).unwrap_err();
        assert!(
            missing.contains("nope.dsk") && missing.contains("readme.txt"),
            "{missing}"
        );
        assert!(load_disc_bytes(&zip_of(&[("a.txt", b"x")]), "p.zip", None).is_err());
        assert!(
            load_disc_bytes(&rhino, "RHINO.DSK", Some("x.dsk")).is_err(),
            "only an archive has entries"
        );
    }

    /// A scratch directory for one test.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bemu_test_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The last sector of track 0 of `image` changed to `fill`, as the FDC would write it.
    fn write_first_sector(image: &mut DiscImage, fill: u8) {
        let track = image.track_mut(0, 0).unwrap();
        let index = track.sectors.len() - 1;
        let sector = &mut track.sectors[index];
        let len = sector.nominal_len();
        sector.data[..len].fill(fill);
        image.sector_written(0, 0, index);
    }

    #[test]
    fn a_saved_disc_reads_back_with_what_was_written() {
        let dir = scratch("save");
        let rhino = std::fs::read(repo_path("validation/RHINO.DSK")).unwrap();
        // a DSK
        let dsk = dir.join("rhino.dsk").display().to_string();
        std::fs::write(&dsk, &rhino).unwrap();
        let mut image = load_disc_file(&dsk).unwrap();
        write_first_sector(&mut image, 0x42);
        save_disc_file(&dsk, &image).unwrap();
        let back = load_disc_file(&dsk).unwrap();
        assert_eq!(
            back.track(0, 0)
                .unwrap()
                .sectors
                .last()
                .unwrap()
                .read_copy(0, 0),
            vec![0x42; 512]
        );
        same_sectors(&back, &image);

        // an HFE stays an HFE, the field encoded in its bits
        let hfe = dir.join("rhino.hfe").display().to_string();
        let made = {
            let _library = crate::hfe::library_lock();
            let img = hxcfe::Hxcfe::get()
                .load_from_buffer(&rhino, "bemu_test_save.dsk")
                .unwrap();
            img.save_to_buffer(hxcfe::ImageFormat::HxcHfe).unwrap()
        };
        std::fs::write(&hfe, made).unwrap();
        let mut image = load_disc_file(&hfe).unwrap();
        assert!(image.is_bitstream());
        write_first_sector(&mut image, 0x43);
        save_disc_file(&hfe, &image).unwrap();
        let bytes = std::fs::read(&hfe).unwrap();
        assert!(bytes.starts_with(b"HXCHFEV3"), "an HFE version 3");
        let back = load_disc_file(&hfe).unwrap();
        let sector = &back.track(0, 0).unwrap().sectors.last().unwrap();
        assert_eq!(sector.read_copy(0, 0), vec![0x43; 512]);
        assert_eq!(sector.st1 | sector.st2, 0, "a good CRC");

        // a deleted mark written after another sector of the track: both are kept, and what is
        // written next
        let mut image = back;
        let fill = |image: &mut DiscImage, index: usize, value: u8, deleted: bool| {
            let sector = &mut image.track_mut(0, 0).unwrap().sectors[index];
            sector.data.fill(value);
            sector.st2 = if deleted { flag::ST2_CONTROL_MARK } else { 0 };
            image.sector_written(0, 0, index);
        };
        fill(&mut image, 0, 0x45, false);
        fill(&mut image, 1, 0x46, true);
        fill(&mut image, 2, 0x47, false);
        save_disc_file(&hfe, &image).unwrap();
        let back = load_disc_file(&hfe).unwrap();
        let read: Vec<_> = back.track(0, 0).unwrap().sectors[..3]
            .iter()
            .map(|sector| (sector.read_copy(0, 0), sector.is_deleted(), sector.st1))
            .collect();
        assert_eq!(read, [(vec![0x45; 512], false, 0), (vec![0x46; 512], true, 0), (vec![0x47; 512], false, 0)]);

        // in a zip: the entry replaced, the other files kept
        let zip = dir.join("pack.zip").display().to_string();
        std::fs::write(
            &zip,
            zip_of(&[("readme.txt", b"hello"), ("rhino.dsk", &rhino)]),
        )
        .unwrap();
        let mut image = load_disc_file(&zip).unwrap();
        write_first_sector(&mut image, 0x44);
        save_disc_file(&zip, &image).unwrap();
        let back = load_disc_file(&format!("{zip}#rhino.dsk")).unwrap();
        assert_eq!(
            back.track(0, 0)
                .unwrap()
                .sectors
                .last()
                .unwrap()
                .read_copy(0, 0),
            vec![0x44; 512]
        );
        let archive = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).unwrap();
        assert_eq!(archive.file_names().count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Archives one in the other are not followed for ever, what they unpack to is limited.
    #[test]
    fn an_archive_is_not_trusted() {
        let mut inside = DiscImage::blank_data().to_bytes();
        for depth in 1..=4 {
            inside = zip_of(&[("a.dsk", &inside)]);
            assert_eq!(load_disc_bytes(&inside, "a.zip", None).is_ok(), depth <= 3);
        }
        let mut left = 10;
        assert_eq!(read_capped(&mut &[1u8; 6][..], &mut left).unwrap().len(), 6);
        assert_eq!(left, 4);
        assert!(read_capped(&mut &[1u8; 5][..], &mut left).is_err());
    }

    /// What a DSK cannot say is refused, not cut.
    #[test]
    fn a_track_too_big_for_a_dsk_is_refused() {
        let mut image = DiscImage::formatted_data();
        let sector = &image.track(0, 0).unwrap().sectors[0];
        let edit = |stored| SectorEdit { c: sector.c, h: sector.h, r: sector.r, n: sector.n, deleted: false, id_error: false, data_error: false, stored };
        let (none, big, whole) = (edit(0), edit(0x8000), edit(512));
        assert!(image.edit_sector(0, 0, 0, &none).is_err());
        image.edit_sector(0, 0, 0, &big).unwrap();
        assert!(image.edit_sector(0, 0, 1, &big).is_err());
        image.edit_sector(0, 0, 0, &whole).unwrap();
        while image.sector_copies(0, 0, 0, true).is_ok() {}
        assert_eq!(image.track(0, 0).unwrap().sectors[0].copies(), (65280 - 256) / 512 - 8);
        same_sectors(&load_dsk(&image.encoded(false).unwrap()).unwrap(), &image);

        image.track_mut(0, 0).unwrap().sectors[1].data.resize(0x4000, 0);
        assert!(image.encoded(false).is_err());
    }

    /// The directory of a system disc is after its two reserved tracks, on the first side.
    #[test]
    fn a_system_disc_has_its_catalogue_on_track_2() {
        let mut image = DiscImage::formatted_data();
        for track in 0..3 {
            for (index, sector) in image.track_mut(0, track).unwrap().sectors.iter_mut().enumerate() {
                sector.r = 0x41 + index as u8;
            }
        }
        let entry = &mut image.track_mut(0, 2).unwrap().sectors[0].data[..32];
        entry.fill(0);
        entry[1..12].copy_from_slice(b"GAME    BAS");
        entry[15] = 8;
        let catalogue = image.amsdos_catalog();
        assert_eq!(catalogue.len(), 1, "{catalogue:?}");
    }

    #[test]
    fn a_tar_gz_gives_its_disc_image() {
        let rhino = std::fs::read(repo_path("validation/RHINO.DSK")).unwrap();
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in [("readme.txt", &b"hello"[..]), ("dir/Rhino.dsk", &rhino[..])] {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_cksum();
            builder.append_data(&mut header, name, data).unwrap();
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut gz, &builder.into_inner().unwrap()).unwrap();
        let archive = gz.finish().unwrap();
        assert!(load_disc_bytes(&archive, "pack.tar.gz", None).is_ok());
        assert!(zip_entry_by_file_name(&archive, "RHINO.DSK").is_some());
        assert_eq!(
            split_disc_spec("p.tar.gz#a.dsk"),
            ("p.tar.gz", Some("a.dsk"))
        );
    }

    #[test]
    fn a_hash_names_an_entry_of_a_zip_only() {
        assert_eq!(
            split_disc_spec("games.zip#side b.dsk"),
            ("games.zip", Some("side b.dsk"))
        );
        assert_eq!(
            split_disc_spec("GAMES.ZIP#a.dsk"),
            ("GAMES.ZIP", Some("a.dsk"))
        );
        assert_eq!(split_disc_spec("games.zip"), ("games.zip", None));
        assert_eq!(split_disc_spec("disc #2.dsk"), ("disc #2.dsk", None));
        assert_eq!(split_disc_spec("games.zip#"), ("games.zip#", None));
    }

    #[test]
    fn an_hfe_image_gives_the_sectors_of_the_disc_it_was_made_from() {
        let rhino = std::fs::read(repo_path("validation/RHINO.DSK")).unwrap();
        let hfe = {
            let _library = crate::hfe::library_lock();
            let img = hxcfe::Hxcfe::get()
                .load_from_buffer(&rhino, "bemu_test_rhino.dsk")
                .unwrap();
            img.save_to_buffer(hxcfe::ImageFormat::HxcHfe).unwrap()
        };
        assert!(hfe.starts_with(b"HXCPICFE"));

        let back = load_disc_bytes(&hfe, "rhino.hfe", None).unwrap();
        same_sectors(&back, &load_dsk(&rhino).unwrap());
        // and from a zip
        let zipped = load_disc_bytes(&zip_of(&[("rhino.hfe", &hfe)]), "rhino.zip", None).unwrap();
        same_sectors(&zipped, &load_dsk(&rhino).unwrap());
    }

    /// A DSK named .hfe (rasm and some tools write them) is read as the DSK it is; converting
    /// writes the other format for real, both ways, the sectors kept.
    #[test]
    fn a_disc_is_read_by_its_content_and_converted_for_real() {
        let rhino = std::fs::read(repo_path("validation/RHINO.DSK")).unwrap();
        let dsk = load_disc_bytes(&rhino, "rhino.hfe", None).unwrap();
        assert!(!dsk.is_hfe());
        same_sectors(&dsk, &load_dsk(&rhino).unwrap());

        let hfe = dsk.encoded(true).unwrap();
        assert!(hfe.starts_with(b"HXCHFEV3"), "an HFE image, not a DSK named .hfe");
        let from_hfe = load_disc_bytes(&hfe, "rhino.hfe", None).unwrap();
        assert!(from_hfe.is_hfe());
        same_sectors(&from_hfe, &dsk);

        let back = from_hfe.encoded(false).unwrap();
        assert!(back.starts_with(b"EXTENDED"));
        same_sectors(&load_disc_bytes(&back, "rhino.dsk", None).unwrap(), &dsk);

        // a file written by its extension
        let dir = std::env::temp_dir().join(format!("bemu_convert_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rhino.hfe");
        save_disc_file_as(path.to_str().unwrap(), &dsk).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(b"HXCHFEV3"));
        let path = dir.join("rhino.dsk");
        save_disc_file_as(path.to_str().unwrap(), &from_hfe).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(b"EXTENDED"));
        // written back to its own file, a disc keeps its format, whatever the file's name
        let path = dir.join("dsk named.hfe");
        save_disc_file(path.to_str().unwrap(), &dsk).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(b"EXTENDED"));
        let path = dir.join("hfe named.dsk");
        save_disc_file(path.to_str().unwrap(), &from_hfe).unwrap();
        assert!(std::fs::read(&path).unwrap().starts_with(b"HXCHFEV3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn amsdos_catalog_reads_rhino_dsk() {
        let bytes = std::fs::read(repo_path("validation/RHINO.DSK")).unwrap();
        let image = load_dsk(&bytes).unwrap();
        let catalog = image.amsdos_catalog();
        assert!(!catalog.is_empty(), "RHINO.DSK must have at least one file");
        assert!(
            catalog.iter().any(|e| e.name == "RHINO"),
            "expected a RHINO entry, got {catalog:?}"
        );
    }

    #[test]
    fn filename_joins_name_and_extension_only_when_there_is_one() {
        let with_ext = amsdos_entry("RHINO", "BIN");
        assert_eq!(with_ext.filename(), "RHINO.BIN");
        let without_ext = amsdos_entry("DISC", "");
        assert_eq!(without_ext.filename(), "DISC");
    }

    fn amsdos_entry(name: &str, extension: &str) -> AmsdosEntry {
        AmsdosEntry {
            user: 0,
            name: name.into(),
            extension: extension.into(),
            hidden: false,
            records: 0,
        }
    }

    #[test]
    fn catart_entries_are_told_apart_from_real_filenames() {
        assert!(amsdos_entry("HBL", "BAS").is_plausible_filename());
        assert!(amsdos_entry("DISC", "").is_plausible_filename());
        // control bytes (cursor moves, colour changes) used to draw a
        // picture when `CAT` prints the directory, not a real filename
        assert!(!amsdos_entry("K\n B.", "").is_plausible_filename());
        assert!(!amsdos_entry("N2026.", "\n\n\n").is_plausible_filename());
        assert!(!amsdos_entry("", "").is_plausible_filename());
    }

    /// One track, three 512 byte sectors, in the standard layout (sector
    /// length field left at 0, as most writers do).
    fn standard_image() -> Vec<u8> {
        let track_size = TRACK_INFO_LEN + 3 * 512;
        let mut image = vec![0u8; DISC_INFO_LEN + track_size];
        image[..34].copy_from_slice(b"MV - CPCEMU Disk-File\r\nDisk-Info\r\n");
        image[NB_TRACKS] = 1;
        image[NB_HEADS] = 1;
        image[TRACK_SIZE..TRACK_SIZE + 2].copy_from_slice(&(track_size as u16).to_le_bytes());

        let track = DISC_INFO_LEN;
        image[track..track + 12].copy_from_slice(b"Track-Info\r\n");
        image[track + TRACK_SIZE_CODE] = 2;
        image[track + TRACK_NB_SECTORS] = 3;
        for (i, id) in [0xc1u8, 0xc2, 0xc3].into_iter().enumerate() {
            let info = track + TRACK_SECTOR_INFOS + i * SECTOR_INFO_LEN;
            image[info..info + 4].copy_from_slice(&[0, 0, id, 2]);
            image[track + TRACK_INFO_LEN + i * 512..][..512].fill(id);
        }
        image
    }

    #[test]
    fn standard_dsk_gets_nominal_sector_sizes() {
        let image = DiscImage::from_bytes(&standard_image()).unwrap();
        let track = image.track(0, 0).unwrap();
        let ids: Vec<u8> = track.sectors.iter().map(|sector| sector.r).collect();
        assert_eq!(ids, [0xc1, 0xc2, 0xc3]);
        for sector in &track.sectors {
            assert_eq!(sector.data, vec![sector.r; 512]);
        }
    }

    #[test]
    fn signature_is_matched_case_insensitively() {
        let mut image = standard_image();
        image[..8].copy_from_slice(b"mv - cpc");
        assert!(DiscImage::from_bytes(&image).is_ok());
    }

    #[test]
    fn truncated_dsk_is_rejected() {
        let mut image = standard_image();
        image.truncate(image.len() - 1);
        assert!(DiscImage::from_bytes(&image).is_err());
        assert!(DiscImage::from_bytes(b"not a dsk at all, and far too short").is_err());
    }

    #[test]
    fn extended_roundtrip_keeps_ids_flags_and_data() {
        let mut image = DiscImage::new(2, 1);
        let mut sector = Sector::new(1, 0, 0x41, 2, 0xe5);
        sector.st1 = flag::ST1_DATA_ERROR;
        sector.st2 = flag::ST2_CONTROL_MARK | flag::ST2_DATA_ERROR_IN_DATA;
        sector.data[7] = 0x99;
        let mut second = Sector::new(1, 0, 0x42, 1, 0x00);
        second.data.extend_from_slice(&[0xaa; 256]); // two copies: a weak sector
        image
            .set_track(
                0,
                1,
                Track {
                    track: 1,
                    head: 0,
                    gap3: 0x4e,
                    filler: 0xe5,
                    sectors: vec![sector, second],
                },
            )
            .unwrap();

        let reloaded = DiscImage::from_bytes(&image.to_bytes()).unwrap();
        assert_eq!(reloaded, image);
        assert!(
            reloaded.track(0, 0).is_none(),
            "unformatted track stays unformatted"
        );
        assert_eq!(reloaded.track(0, 1).unwrap().sectors[1].copies(), 2);
    }

    #[test]
    fn setting_a_track_outside_the_disc_fails() {
        let mut image = DiscImage::new(2, 1);
        let track = Track {
            track: 5,
            head: 0,
            gap3: 0,
            filler: 0,
            sectors: Vec::new(),
        };
        assert!(image.set_track(0, 5, track.clone()).is_err());
        assert!(image.set_track(1, 0, track).is_err());
    }

    #[test]
    fn weak_sector_copies_cycle() {
        let mut sector = Sector::new(0, 0, 1, 0, 0);
        sector.data = [vec![1u8; 128], vec![2u8; 128]].concat();
        assert_eq!(sector.read_copy(0, 0)[0], 1);
        assert_eq!(sector.read_copy(1, 0)[0], 2);
        assert_eq!(sector.read_copy(2, 0)[0], 1);
    }

    #[test]
    fn size_codes() {
        assert_eq!(size_from_code(2), 512);
        assert_eq!(size_code_from_len(512), 2);
        assert_eq!(size_code_from_len(513), 3);
        assert_eq!(size_code_from_len(1), 0);
    }
}
