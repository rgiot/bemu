//! The cartridge of a CPC+: its pages of 16K, and the files that hold them.
//!
//! The cartridge port reaches 32 pages (512K). A file with more is not one Amstrad's machines
//! know: it is in slots of 32 pages, as ACE-DL has them, one of them there at a time. A read of one
//! of the last bytes of the slot's page 0 puts another there: &3FFF the first, &3FFE the second,
//! and so on; the read gets the byte of the slot it leaves. What ACE-DL does was asked with
//! `validation/hardware_tests/bigcart`: the page 0 read as an upper ROM (&FFFE with ROM &80) counts
//! too, no other page does, and a slot the file does not have changes nothing.
//!
//! A CRO is a cartridge whose groups take each other's place (see [`groups`]).

use crate::memory::{Bank, Readable, Writeable};
use bemu_base::roms::cro::Cro;
use std::borrow::Cow;

pub mod groups;

/// The pages the cartridge port's address lines reach.
pub const SLOT_PAGES: usize = 32;
/// The files that are cartridges, by their extensions.
pub const CARTRIDGES: &[&str] = &["cpr", "xpr", "cro"];
/// The most pages read of a file (16M): each slot has its byte in the page 0's last 32.
const MAX_PAGES: usize = 32 * SLOT_PAGES;

fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// The cartridge's image `bytes` are, or the first one (or `entry`) of a zip archive; with its
/// name, `name` or `name#entry`.
pub fn unpacked<'a>(bytes: &'a [u8], name: &str, entry: Option<&str>) -> Result<(String, Cow<'a, [u8]>), String> {
    if !is_zip(bytes) {
        return Ok((name.to_owned(), bytes.into()));
    }
    let (entry, image) = bemu_media::disc_image::zip_entry_with(bytes, entry, CARTRIDGES, "cartridge (.cpr, .xpr, .cro)")
        .map_err(|e| format!("{name}: {e}"))?;
    Ok((format!("{name}#{entry}"), image.into()))
}

/// A ROM cartridge: up to 32 pages of 16K (a 512K EPROM), or slots of 32 (see the module). A
/// smaller EPROM leaves its upper address lines unconnected: its pages repeat.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Cartridge {
    pages: Vec<Box<Bank>>,
    /// The pages of a slot after which they repeat: a power of two, at most [`SLOT_PAGES`].
    fold: usize,
    /// The page of the memory the port's page 0 is, and what is kept of the number of a page.
    first: usize,
    mask: usize,
    /// The groups, when it is a CRO's.
    groups: groups::Groups,
    /// The file's chunks other than its pages, `(code, data)`: the debug information an assembler
    /// wrote (REMU, BRKC...), as in a snapshot.
    chunks: Vec<(String, Vec<u8>)>,
    /// Its file is an XPR (not in a saved state: only who reads the file asks).
    #[serde(skip)]
    expanded: bool,
}

impl std::fmt::Debug for Cartridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cartridge({} pages)", self.pages.len())
    }
}

/// A chunk of a cartridge's RIFF file.
pub struct Chunk<'a> {
    pub code: [u8; 4],
    /// What the file has of it.
    pub data: &'a [u8],
    /// The file ends before the chunk does.
    pub cut: bool,
}

impl Chunk<'_> {
    /// The page the chunk is: `cbNN`, its number in decimal, or `CX` then its number in binary, the
    /// high byte first (an XPR's).
    pub fn page(&self) -> Option<usize> {
        match self.code {
            [b'c', b'b', tens @ b'0'..=b'9', units @ b'0'..=b'9'] => {
                Some(usize::from(tens - b'0') * 10 + usize::from(units - b'0'))
            }
            [b'C', b'X', high, low] => Some(usize::from(u16::from_be_bytes([high, low]))),
            _ => None,
        }
    }

    /// The pages of a slot, when the chunk says it (an XPR's `NBBK`).
    pub fn slot_pages(&self) -> Option<usize> {
        let pages = usize::from(u16::from_be_bytes([*self.data.first()?, *self.data.get(1)?]));
        (&self.code == b"NBBK" && (1..=SLOT_PAGES).contains(&pages)).then_some(pages)
    }
}

/// The chunks of a cartridge's file: a RIFF "AMS!" (`.cpr`) or "CXME" (`.xpr`). `None`: it is
/// neither.
pub fn chunks(bytes: &[u8]) -> Option<impl Iterator<Item = Chunk<'_>>> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || !matches!(&bytes[8..12], b"AMS!" | b"CXME") {
        return None;
    }
    let mut at = 12usize;
    Some(std::iter::from_fn(move || {
        let head = bytes.get(at..at + 8)?;
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let end = (at + 8).saturating_add(size);
        let chunk = Chunk {
            code: [head[0], head[1], head[2], head[3]],
            data: &bytes[at + 8..end.min(bytes.len())],
            cut: end > bytes.len(),
        };
        // a chunk of an odd size has a byte more, but some assemblers leave it out: a code
        // starts with a letter
        // (not past the file's end: a size may be anything)
        at = end.min(bytes.len());
        if size % 2 == 1 && bytes.get(at) == Some(&0) {
            at += 1;
        }
        Some(chunk)
    }))
}

impl Cartridge {
    /// A cartridge image: a `.cpr` or an `.xpr` (see [`chunks`]).
    pub(crate) fn from_cpr(bytes: &[u8]) -> Result<Self, String> {
        let read = chunks(bytes).ok_or("not a cartridge (no RIFF header of a CPR or an XPR)")?;
        let (mut banks, mut fold, mut others) = (Vec::new(), None, Vec::new());
        for chunk in read {
            let code = String::from_utf8_lossy(&chunk.code).into_owned();
            if let Some(number) = chunk.page() {
                if chunk.cut {
                    return Err(format!("the file ends inside page {number}"));
                }
                if chunk.data.len() > 0x4000 {
                    return Err(format!("page {number} is of {} bytes, more than 16K", chunk.data.len()));
                }
                if number >= MAX_PAGES {
                    return Err(format!("page {number}: a cartridge of more than 16M"));
                }
                banks.push((number, chunk.data));
            } else if chunk.slot_pages().is_some() {
                fold = chunk.slot_pages();
            } else if &chunk.code != b"fmt " && !chunk.cut {
                others.push((code, chunk.data.to_vec()));
            }
        }
        let count = banks.iter().map(|(number, _)| number + 1).max().ok_or("a cartridge without any page")?;
        // the pages the image has not read as erased
        let mut pages = vec![Box::new(Bank::from_bytes(&[])); filled_out(count)];
        for (number, data) in banks {
            *pages[number] = Bank::from_bytes(data);
        }
        Ok(Self { expanded: &bytes[8..12] == b"CXME", ..Self::of(pages, fold, others) })
    }

    /// A cartridge as the bytes of its ROM, page after page (`.bin`).
    pub fn from_rom(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() {
            return Err("an empty cartridge".to_owned());
        }
        if bytes.len() > MAX_PAGES * 0x4000 {
            return Err("a cartridge of more than 16M".to_owned());
        }
        let mut pages: Vec<_> = bytes.chunks(0x4000).map(|page| Box::new(Bank::from_bytes(page))).collect();
        pages.resize_with(filled_out(pages.len()), || Box::new(Bank::from_bytes(&[])));
        Ok(Self::of(pages, None, Vec::new()))
    }

    fn of(pages: Vec<Box<Bank>>, fold: Option<usize>, chunks: Vec<(String, Vec<u8>)>) -> Self {
        let most = pages.len().min(SLOT_PAGES);
        let fold = fold.map_or(most, |fold| fold.next_power_of_two().min(most));
        Self { pages, fold, first: 0, mask: fold - 1, groups: Default::default(), chunks, expanded: false }
    }

    /// The cartridge copied to a cartridge of 512K of RAM: what it leaves of it is erased, where
    /// a smaller EPROM would show its pages again; what it has beyond is left out, as the groups
    /// of a CRO but the one that is there.
    pub fn in_ram(mut self) -> Self {
        if self.group().is_some() {
            self.pages = self.pages.drain(self.first..=self.first + self.mask).collect();
        }
        self.pages.resize_with(SLOT_PAGES, || Box::new(Bank::from_bytes(&[])));
        Self::of(self.pages, None, self.chunks)
    }

    /// `bytes` written from `address` (page * &4000 + offset) of a cartridge whose memory is RAM (of
    /// the group of a CRO that is there); what goes past its end is lost.
    pub fn write(&mut self, address: u32, bytes: &[u8]) {
        let address = address as usize + self.first * 0x4000;
        for (address, &byte) in (address..).zip(bytes) {
            if let Some(page) = self.pages.get_mut(address >> 14) {
                page.write((address & 0x3fff) as u16, byte);
            }
        }
    }

    /// A cartridge image, or the first one (or `entry`) of a zip archive. Of a CRO, what is after a
    /// last `#` in `entry` is the number of the group: `3`, `game.cro#3`.
    pub fn from_bytes(bytes: &[u8], name: &str, entry: Option<&str>) -> Result<Self, String> {
        let (entry, group) = match entry.map(bemu_base::roms::split_cro) {
            Some((entry, None)) if !is_zip(bytes) => (None, Some(entry)),
            Some((entry, group)) => (Some(entry), group),
            None => (None, None),
        };
        let (name, image) = unpacked(bytes, name, entry)?;
        Self::from_image(&image, group).map_err(|e| format!("{name}: {e}"))
    }

    /// A cartridge image: `group` is the one of a CRO.
    fn from_image(bytes: &[u8], group: Option<&str>) -> Result<Self, String> {
        match Cro::is_cro(bytes) {
            true => Self::from_cro(&Cro::from_buffer(bytes)?, group),
            false => Self::from_cpr(bytes),
        }
    }

    /// A cartridge file: `game.cpr`, `games.zip` (its first cartridge), `games.zip#game.cpr`, or
    /// `games.cro#3`, its group 3 (its first one when none is told).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_file(spec: &str) -> Result<Self, String> {
        let (file, group) = bemu_base::roms::split_cro(spec);
        let (path, entry) = bemu_media::disc_image::split_disc_spec(file);
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        let (name, image) = unpacked(&bytes, path, entry)?;
        Self::from_image(&image, group).map_err(|e| format!("{name}: {e}"))
    }

    /// The system cartridge of the 6128+ and 464+ (firmware, BASIC, AMSDOS, Burnin' Rubber),
    /// in the language of `layout`: English, French (AZERTY firmware) or Spanish (English for a
    /// language Amstrad made no cartridge in).
    pub fn system(layout: bemu_input::keyboard::KeyboardLayout) -> Self {
        use bemu_input::keyboard::KeyboardLayout;
        let image: &[u8] = match layout {
            KeyboardLayout::French => bemu_base::roms::PLUS_SYSTEM_FR.get(),
            KeyboardLayout::Spanish => bemu_base::roms::PLUS_SYSTEM_ES.get(),
            KeyboardLayout::Uk | KeyboardLayout::Danish => bemu_base::roms::PLUS_SYSTEM_UK.get(),
        };
        Self::from_cpr(image).expect("the embedded system cartridge")
    }

    /// The file's chunks other than its pages, `(code, data)`: REMU, BRKC... (see
    /// `bemu_snapshot::snapshot::breakpoints_of_cartridge`).
    pub fn chunks(&self) -> &[(String, Vec<u8>)] {
        &self.chunks
    }

    /// Read from an XPR: a cartridge a program can rewrite.
    pub fn is_expanded(&self) -> bool {
        self.expanded
    }

    /// Page `number` as the cartridge's address lines see it: of the slot, or of the group, that is there.
    #[inline]
    pub fn page(&self, number: u8) -> &Bank {
        &self.pages[self.first + (usize::from(number) & self.mask)]
    }

    /// Whether its parts agree with one another: a cartridge read by serde may be anything.
    pub fn is_whole(&self) -> bool {
        let slots = self.pages.len().div_ceil(SLOT_PAGES);
        self.fold.is_power_of_two()
            && self.fold <= SLOT_PAGES
            && (!self.groups().is_empty() || self.pages.len() >= (slots - 1) * SLOT_PAGES + self.fold)
            && self.mask < SLOT_PAGES
            && self.first.checked_add(self.mask).is_some_and(|last| last < self.pages.len())
            && self.groups_are_whole()
    }

    /// The pages of the whole cartridge.
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The slots of a cartridge of more than 512K; 1 for any other, a CRO's too: it has groups.
    #[inline]
    pub fn slot_count(&self) -> usize {
        if self.groups().is_empty() { self.pages.len().div_ceil(SLOT_PAGES) } else { 1 }
    }

    /// The slot the port reaches.
    pub fn slot(&self) -> usize {
        if self.groups().is_empty() { self.first / SLOT_PAGES } else { 0 }
    }

    /// Slot `slot` put there; one the cartridge does not have changes nothing.
    pub fn set_slot(&mut self, slot: usize) {
        if self.groups().is_empty() && slot < self.slot_count() {
            self.first = slot * SLOT_PAGES;
        }
    }

    /// Whether a read of the cartridge at `offset` (0-&3FFF) of a page is for [`Self::was_read`].
    #[inline]
    pub fn looks_at(&self, offset: u16) -> bool {
        (offset & 0x3fe0 == 0x3fe0 && self.slot_count() > 1) || self.groups_look_at(offset & 0x3fff)
    }

    /// The Z80 has read `offset` (0-&3FFF) of page `page`: another slot, or another group, may be
    /// there from the next read on. What the cartridge answers when it is not its memory's byte.
    pub fn was_read(&mut self, page: u8, offset: u16) -> Option<u8> {
        if !self.groups().is_empty() {
            return self.group_was_read(page, offset);
        }
        if usize::from(page) % self.fold == 0 {
            self.set_slot(usize::from(0x3fff - (offset & 0x3fff)));
        }
        None
    }

    /// The byte at `offset` of page `page`.
    pub fn read(&self, page: u8, offset: u16) -> u8 {
        self.page(page).read(offset & 0x3fff)
    }
}

/// The pages of an EPROM (2^n), or of whole slots, that holds `count`.
fn filled_out(count: usize) -> usize {
    if count > SLOT_PAGES {
        count.next_multiple_of(SLOT_PAGES)
    } else {
        count.next_power_of_two()
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// A cartridge's file, each page with its number at &0010.
    fn file(kind: &[u8; 4], head: &[u8], pages: std::ops::Range<u16>) -> Vec<u8> {
        let mut body = kind.to_vec();
        body.extend_from_slice(head);
        for number in pages {
            if kind == b"CXME" {
                body.extend_from_slice(b"CX");
                body.extend_from_slice(&number.to_be_bytes());
            } else {
                body.extend_from_slice(format!("cb{number:02}").as_bytes());
            }
            body.extend_from_slice(&0x4000u32.to_le_bytes());
            let mut page = vec![0; 0x4000];
            page[0x10..0x12].copy_from_slice(&number.to_le_bytes());
            body.extend(page);
        }
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
        bytes.extend(body);
        bytes
    }

    fn number(cartridge: &Cartridge, page: u8) -> u16 {
        u16::from_le_bytes([cartridge.read(page, 0x10), cartridge.read(page, 0x11)])
    }

    /// What ACE-DL has for the same cartridges (validation/hardware_tests/bigcart).
    #[test]
    fn a_large_cartridge_is_in_slots() {
        let cpr = file(b"AMS!", b"", 0..96);
        let xpr = file(b"CXME", b"NBBK\x02\0\0\0\0\x20", 0..96);
        for bytes in [cpr, xpr] {
            let mut cartridge = Cartridge::from_bytes(&bytes, "big", None).unwrap();
            assert_eq!((cartridge.page_count(), cartridge.slot_count()), (96, 3));
            let mut seen = Vec::new();
            for slot in 0..5 {
                cartridge.was_read(0, 0x3fff - slot);
                seen.push((number(&cartridge, 0), number(&cartridge, 31)));
            }
            assert_eq!(seen, [(0, 31), (32, 63), (64, 95), (64, 95), (64, 95)]);
            // another page changes nothing, the page 0 does whatever it is read by
            cartridge.was_read(1, 0x3fff);
            assert_eq!(cartridge.slot(), 2);
            cartridge.was_read(0, 0xffff);
            assert_eq!(cartridge.slot(), 0);
        }
    }

    #[test]
    fn an_xpr_says_how_the_pages_of_a_slot_repeat() {
        let xpr = file(b"CXME", b"NBBK\x02\0\0\0\0\x08", 0..48);
        let mut cartridge = Cartridge::from_bytes(&xpr, "a.xpr", None).unwrap();
        assert_eq!(number(&cartridge, 9), 1);
        cartridge.was_read(0, 0x3ffe);
        assert_eq!((number(&cartridge, 0), number(&cartridge, 9)), (32, 33));
    }

    #[test]
    fn a_cartridge_of_512k_or_less_has_one_slot() {
        let mut cartridge = Cartridge::from_bytes(&file(b"AMS!", b"", 0..9), "a.cpr", None).unwrap();
        assert_eq!((cartridge.page_count(), cartridge.slot_count()), (16, 1));
        cartridge.was_read(0, 0x3ffe);
        assert_eq!((number(&cartridge, 8), number(&cartridge, 16)), (8, 0));
        assert_eq!(number(&cartridge, 9), 0xffff, "a page the file has not is erased");
        // in a cartridge of RAM, a large one is its first 512K
        let large = Cartridge::from_bytes(&file(b"AMS!", b"", 0..40), "a.cpr", None).unwrap().in_ram();
        assert_eq!((large.page_count(), large.slot_count()), (32, 1));
        // a large `.bin`
        let mut bin = Cartridge::from_rom(&vec![7; 33 * 0x4000]).unwrap();
        assert_eq!(bin.slot_count(), 2);
        bin.was_read(0, 0x3ffe);
        assert_eq!((bin.read(0, 0), bin.read(1, 0)), (7, 0xff));
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let whole = file(b"AMS!", b"", 0..2);
        for length in [0, 4, 11, 12, 19, 20, 0x4000, whole.len() - 1] {
            assert!(Cartridge::from_bytes(&whole[..length], "a.cpr", None).is_err(), "{length}");
        }
        assert!(Cartridge::from_bytes(&file(b"CXME", b"", 1024..1025), "a.xpr", None).is_err());
        // an odd chunk, with the byte RIFF adds or without it
        for (chunk, name) in [(&b"REMU\x03\0\0\0abc\0"[..], "padded"), (b"REMU\x03\0\0\0abc", "not padded")] {
            let cartridge = Cartridge::from_bytes(&file(b"AMS!", chunk, 0..2), "a.cpr", None).unwrap();
            assert_eq!(cartridge.chunks(), [("REMU".to_owned(), b"abc".to_vec())], "{name}");
            assert_eq!(cartridge.page_count(), 2, "{name}");
        }
    }
}
