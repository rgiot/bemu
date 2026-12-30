//! A Gotek with the HxC firmware (or FlashFloppy in its HxC mode): a floppy drive emulator in place
//! of one of the CPC's drives. A USB key, here a folder of the host's or the image of one, has the disc
//! images (DSK, HFE); the drive shows one of them, its three digits say which, two buttons choose
//! another.
//!
//! - With `HXCSDFE.CFG` on the key, the images are those of its slots, the slot 0 `AUTOBOOT.HFE`:
//!   the HxC manager, a program of the CPC that fills the slots. Two versions of the file are
//!   read, HxC's 1 (which the CPC's manager writes) and 2. The slot chosen is kept in it.
//! - Without it, or when it says so, the images are `DSKA0000*` to `DSKA0999*` (the "indexed
//!   mode"); without those, the images at the top of the key, by name.
//! - With the head on the cylinder 255, the drive shows a track of its own: the "direct access",
//!   by which a program of the CPC reads and writes the sectors of the key. The sector 0 takes
//!   commands and gives the drive's state, the others are sectors of the key from the one a command
//!   gave. The manager reads the key's FAT32 and writes `HXCSDFE.CFG` that way.
//!
//! The key is a [`Volume`], as the Albireo's. The sectors written in an image are the image's. In a
//! folder, what is written in a file goes to the host's file, which does not grow; a file added at the
//! top of the key (the manager makes `HXCSDFE.CFG`) is added to the folder when the head leaves; what
//! else is written (the FAT, a directory) is kept until then.
//!
//! The protocol and the file's format are FlashFloppy's (`da.c`, `hxc.h`, `main.c`: public
//! domain), checked with the CPC's HxC manager 3.5; TuxAPE's notes gave the lead.

use bemu_chips::drive_port::DriveDevice;
use bemu_chips::fdc::{Fdc, FdcDrive};
use bemu_media::card_folder::{has_extension, list, path_of, Entry};
use bemu_media::disc_image::{load_disc_bytes, DiscImage, Sector, Track};
use bemu_media::volume::{self, FolderWrites, Item, Volume};
use std::any::Any;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};

/// The images the drive shows.
pub const IMAGES: &[&str] = &["dsk", "hfe"];

const SECTOR: usize = 512;
/// The cylinder of the direct access.
const DIRECT_CYLINDER: u8 = 255;
/// The first bytes of its sector 0, read or written.
const SIGNATURE: &[u8; 8] = b"HxCFEDA\0";
/// The version the drive says it has: the manager looks at it to list the DSK files.
const FIRMWARE: &[u8] = b"v3.1.0.4a";
/// The sectors of the key the direct access shows, unless a command says another number.
const DIRECT_SECTORS: u8 = 8;

/// The commands of the direct access.
mod command {
    pub const NOTHING: u8 = 0;
    pub const SET_SECTOR: u8 = 1;
    pub const SET_CYLINDER: u8 = 2;
    pub const SET_SPEED: u8 = 3;
    pub const SELECT_IMAGE: u8 = 4;
}

/// `HXCSDFE.CFG`: where what is read of it is.
mod config {
    /// Its place in the key.
    pub fn file() -> [String; 1] {
        ["HXCSDFE.CFG".to_owned()]
    }
    pub const SIGNATURE: &[u8] = b"HXCFECFGV";
    pub const VERSION: usize = 9;
    pub const SLOTS: usize = 0x16;
    pub const SLOT: usize = 0x17;
    pub const UPDATES: usize = 0x18;
    pub const LOAD_LAST: usize = 0x1a;
    pub const STARTUP: usize = 0x1d;
    pub const INDEXED: usize = 0x1f;
    /// Version 2: 32 bits each.
    pub const MAP_SECTOR: usize = 0x40;
    pub const MOST_SLOTS: usize = 0x44;
    pub const SLOTS_SECTOR: usize = 0x48;
    pub const DRIVES: usize = 0x4c;
    pub const CURRENT: usize = 0x50;
    pub const HEAD: usize = 0x58;
    /// Startup bits: the slot 0, no disc.
    pub const START_AT_0: u8 = 0x04;
    pub const START_EJECTED: u8 = 0x10;
}

/// How the images are numbered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    /// The slots of `HXCSDFE.CFG`.
    Slots,
    /// `DSKA0000*`...
    Indexed,
    /// The images at the top of the key.
    #[default]
    Names,
}

/// Where the disc in the drive comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum From {
    /// The slot (none, when it has no image).
    #[default]
    Slot,
    /// A file of the key chosen by the host.
    File,
    /// The host put it in the drive: it is no file of the key.
    Host,
}

/// The direct access: its track while the head is there, and what it was told.
#[derive(Default)]
struct Direct {
    track: Option<Track>,
    /// The key's sector the sector 1 is.
    base: u32,
    writable: bool,
    commands: u8,
    reads: u8,
    writes: u8,
    failed: bool,
}

pub struct Gotek {
    /// The drive it is in place of.
    drive: FdcDrive,
    /// The folder or the image that is the key.
    key: PathBuf,
    volume: Box<dyn Volume>,
    /// What the key holds.
    items: Vec<Item>,
    /// What the configuration's file has, when there is one.
    config: Option<Vec<u8>>,
    mode: Mode,
    /// The image of each slot: its path in the key, after the key's own.
    slots: Vec<Option<PathBuf>>,
    slot: usize,
    /// The file of the disc in the drive.
    shown: Option<PathBuf>,
    from: From,
    /// The disc the FDC is to take.
    change: Option<Option<DiscImage>>,
    cylinder: Option<u8>,
    direct: Direct,
    /// What went wrong last.
    error: Option<String>,
    /// The disc shown could not be written on the key: said still once another is shown.
    unkept: Option<String>,
    /// What was not written, for the user to know at once.
    notice: Option<String>,
}

/// Put a Gotek in place of `drive`, with `key`, a folder or the image of a FAT disc, in its port. A key is in one Gotek at a
/// time: each would write over what the other does.
pub fn plug(fdc: &mut Fdc, drive: FdcDrive, key: &Path) -> Result<(), String> {
    let other = if drive == FdcDrive::A { FdcDrive::B } else { FdcDrive::A };
    let whole = |path: &Path| std::fs::canonicalize(path).ok();
    if fdc.device::<Gotek>(other).is_some_and(|gotek| whole(gotek.key()) == whole(key)) {
        return Err(format!("{}: this key is in the Gotek of drive {other:?}", key.display()));
    }
    fdc.plug_device(drive, Box::new(Gotek::open(key, drive)?));
    Ok(())
}

impl Gotek {
    /// The Gotek to put in place of `drive`, with `key`, a folder or the image of a FAT disc, in its port, just switched on.
    pub fn open(key: &Path, drive: FdcDrive) -> Result<Self, String> {
        let mut volume = volume::open(key, FolderWrites::Kept)?;
        volume.query().map_err(|_| format!("{}: neither a folder nor the image of a FAT disc", key.display()))?;
        let mut gotek = Self {
            drive,
            key: key.to_owned(),
            volume,
            items: Vec::new(),
            config: None,
            mode: Mode::default(),
            slots: Vec::new(),
            slot: 0,
            shown: None,
            from: From::default(),
            change: None,
            cylinder: None,
            direct: Direct::default(),
            error: None,
            unkept: None,
            notice: None,
        };
        gotek.power_on();
        Ok(gotek)
    }

    pub fn key(&self) -> &Path {
        &self.key
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The image of each slot; the number is what the digits show.
    pub fn slots(&self) -> &[Option<PathBuf>] {
        &self.slots
    }

    pub fn slot(&self) -> usize {
        self.slot
    }

    /// The image shown: the slot's, or one chosen in the key ([`Self::show_file`]).
    pub fn shown(&self) -> Option<&Path> {
        self.shown.as_deref()
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// What the three digits show.
    pub fn display(&self) -> String {
        match self.direct.track {
            Some(_) => "d-A".to_owned(),
            None => format!("{:03}", self.slot % 1000),
        }
    }

    /// The button of the next slot (`forward`) or of the previous one: the next with an image,
    /// round the ends.
    pub fn step(&mut self, forward: bool) {
        let count = self.slots.len();
        let slot = (1..=count)
            .map(|n| (self.slot + if forward { n } else { count - n }) % count)
            .find(|&slot| self.slots[slot].is_some());
        if let Some(slot) = slot {
            self.select(slot);
        }
    }

    /// Slot `slot` chosen (the two buttons together: 0), and kept for the next start.
    pub fn select(&mut self, slot: usize) {
        if slot < self.slots.len() {
            self.slot = slot;
            self.show(self.slots[slot].clone());
            self.keep_slot();
        }
    }

    /// Any image of the key, given from its top, shown until a slot is chosen.
    pub fn show_file(&mut self, file: &str) -> Result<(), String> {
        let path = path_of(&self.key, &bemu_media::card_folder::components(file));
        let disc = self.load(&path)?;
        self.error = self.unkept.take();
        self.shown = Some(path);
        self.from = From::File;
        self.change = Some(Some(disc));
        Ok(())
    }

    fn show(&mut self, path: Option<PathBuf>) {
        self.error = self.unkept.take();
        let disc = path.as_deref().map(|path| self.load(path)).and_then(|disc| self.noted(disc));
        self.shown = path.filter(|_| disc.is_some());
        self.from = From::Slot;
        self.change = Some(disc);
    }

    /// The path in the key of one that starts with the key's.
    fn inside(&self, path: &Path) -> Vec<String> {
        let inside = path.strip_prefix(&self.key).unwrap_or(path);
        inside.iter().map(|part| part.to_string_lossy().into_owned()).collect()
    }

    fn load(&mut self, path: &Path) -> Result<DiscImage, String> {
        let bytes = self.volume.read_all(&self.inside(path)).map_err(|e| format!("{}: {e}", path.display()))?;
        load_disc_bytes(&bytes, &path.file_name().unwrap_or_default().to_string_lossy(), None)
    }

    /// What a folder of the key holds, for a browser.
    pub fn list(&self, folder: &[String]) -> Vec<Entry> {
        if self.key.is_dir() {
            return list(&path_of(&self.key, folder));
        }
        let mut entries: Vec<_> = self
            .items
            .iter()
            .filter_map(|item| {
                let (name, parent) = item.path.split_last()?;
                let entry = Entry { name: name.clone(), folder: item.folder, size: item.len as u32 };
                (parent == folder && !name.starts_with('.')).then_some(entry)
            })
            .collect();
        entries.sort_by_key(|entry| (!entry.folder, entry.name.to_lowercase()));
        entries
    }

    /// The error of `result` kept for the window.
    fn noted<T>(&mut self, result: Result<T, String>) -> Option<T> {
        result.map_err(|e| self.error = Some(e)).ok()
    }

    /// The key looked at again: its files, its configuration, its slots.
    fn read_key(&mut self) {
        let refreshed = self.volume.refresh().map_err(|e| e.to_string());
        if let Err(e) = refreshed {
            self.unkept = Some(e.clone());
            self.notice = Some(e);
        }
        let items = self.volume.items().map_err(|e| format!("{}: {e}", self.key.display()));
        self.items = self.noted(items).unwrap_or_default();
        self.config = self.read_config();
        let mut top: Vec<String> =
            self.items.iter().filter(|item| !item.folder && item.path.len() == 1).map(|item| item.path[0].clone()).collect();
        top.sort_by_key(|name| name.to_lowercase());
        let slots = self.config.as_ref().filter(|bytes| bytes[config::INDEXED] == 0).map(|bytes| {
            let mut slots = self.config_slots(bytes);
            let boot = top.iter().find(|name| name.eq_ignore_ascii_case("AUTOBOOT.HFE"));
            slots[0] = boot.map(|name| self.key.join(name));
            slots
        });
        let images = || top.iter().filter(|name| !name.starts_with('.') && has_extension(name, IMAGES));
        (self.mode, self.slots) = if let Some(slots) = slots {
            (Mode::Slots, slots)
        } else {
            let mut indexed = Vec::new();
            for name in images() {
                if let Some(number) = index_of(name) {
                    indexed.resize(indexed.len().max(number + 1), None);
                    // (of two with one number, the first)
                    indexed[number].get_or_insert(self.key.join(name));
                }
            }
            match indexed.is_empty() {
                false => (Mode::Indexed, indexed),
                true => (Mode::Names, images().map(|name| Some(self.key.join(name))).collect()),
            }
        };
    }

    /// The images of the slots of a configuration; at least one slot.
    fn config_slots(&self, bytes: &[u8]) -> Vec<Option<PathBuf>> {
        let long = |at: usize| le32(bytes, at) as usize;
        let two = bytes[config::VERSION] == b'2';
        let count = if two { long(config::MOST_SLOTS).min(1000) } else { usize::from(bytes[config::SLOTS]) };
        let mut slots: Vec<Option<PathBuf>> = (0..count.max(1))
            .map(|slot| {
                let (entry, name) = if two {
                    // a bit a slot says which are used
                    let map = bytes.get(long(config::MAP_SECTOR).checked_mul(SECTOR)? + slot / 8)?;
                    if map & (0x80 >> (slot % 8)) == 0 {
                        return None;
                    }
                    let size = 64 * long(config::DRIVES).clamp(1, 2);
                    let at = long(config::SLOTS_SECTOR).checked_mul(SECTOR)? + slot * size;
                    let entry = bytes.get(at..at + 64)?;
                    (&entry[4..12], &entry[12..64])
                } else {
                    let at = 0x400 + slot * 128;
                    let entry = bytes.get(at..at + 38)?;
                    (&entry[13..21], &entry[21..38])
                };
                let name = String::from_utf8_lossy(name.split(|&byte| byte == 0).next()?).into_owned();
                let (cluster, size) = (le32(entry, 0), u64::from(le32(entry, 4)));
                self.find(cluster, size, &name).map(|item| path_of(&self.key, &item.path))
            })
            .collect();
        // (the last ones empty: the buttons do not stop there)
        while slots.len() > 1 && slots.last().is_some_and(Option::is_none) {
            slots.pop();
        }
        slots
    }

    /// The image a slot is of: it starts at `cluster`, unless the folder has changed since; then it
    /// has the slot's size and name (which the file cuts short: two may have the same, and a disc
    /// written may have another size).
    fn find(&self, cluster: u32, size: u64, name: &str) -> Option<&Item> {
        let own = |file: &Item| file.path.last().cloned().unwrap_or_default();
        let named = |file: &&Item| {
            let own = own(file);
            let start = own.get(..name.len().min(own.len()));
            !name.is_empty() && start.is_some_and(|start| name.to_lowercase().starts_with(&start.to_lowercase()))
        };
        let images = || self.items.iter().filter(|file| !file.folder && has_extension(&own(file), IMAGES));
        let there = |file: &&Item| cluster != 0 && file.first_cluster == cluster;
        images()
            .find(|file| there(file) && if name.is_empty() { file.len == size } else { named(file) })
            .or_else(|| images().find(|file| file.len == size && named(file)))
            .or_else(|| images().find(named))
    }

    /// The slot chosen written in the configuration, for the next start: in the file as it is now,
    /// a program or the host may have written it since it was read.
    fn keep_slot(&mut self) {
        let slot = self.slot as u32;
        if self.config.is_none() {
            return;
        }
        let Some(mut bytes) = self.read_config() else {
            return;
        };
        if bytes[config::VERSION] == b'2' {
            bytes[config::CURRENT..config::CURRENT + 4].copy_from_slice(&slot.to_le_bytes());
        } else {
            bytes[config::SLOT] = slot.min(255) as u8;
        }
        let updates = u16::from_le_bytes([bytes[config::UPDATES], bytes[config::UPDATES + 1]]).wrapping_add(1);
        bytes[config::UPDATES..config::UPDATES + 2].copy_from_slice(&updates.to_le_bytes());
        let written = self.volume.write(&config::file(), 0, &bytes[..config::HEAD]).map_err(|e| format!("HXCSDFE.CFG: {e}"));
        self.config = Some(bytes);
        self.noted(written);
    }

    /// The configuration of the key, if it is one of a version known.
    fn read_config(&mut self) -> Option<Vec<u8>> {
        let bytes = self.volume.read_all(&config::file()).ok()?;
        let known = bytes.len() >= config::HEAD
            && bytes.starts_with(config::SIGNATURE)
            && matches!(bytes[config::VERSION], b'1' | b'2');
        known.then_some(bytes)
    }

    /// Sector `sector` of the key (zeros for one that cannot be read).
    fn read_key_sector(&mut self, sector: u32) -> [u8; SECTOR] {
        let mut data = [0; SECTOR];
        let storage = self.volume.sectors();
        if storage.seek(SeekFrom::Start(u64::from(sector) * SECTOR as u64)).is_err() || storage.read_exact(&mut data).is_err() {
            data = [0; SECTOR];
        }
        data
    }

    fn write_key_sector(&mut self, sector: u32, data: &[u8; SECTOR]) -> Result<(), String> {
        if u64::from(sector) >= self.volume.capacity() {
            return Err(format!("a write out of the key, at its sector {sector}"));
        }
        let storage = self.volume.sectors();
        storage
            .seek(SeekFrom::Start(u64::from(sector) * SECTOR as u64))
            .and_then(|_| storage.write_all(data))
            .map_err(|e| format!("the key's sector {sector}: {e}"))
    }

    /// The sector 0 of the direct access: the drive's state.
    fn status(&mut self) -> [u8; SECTOR] {
        let mut state = [0; SECTOR];
        state[..8].copy_from_slice(SIGNATURE);
        state[8..8 + FIRMWARE.len()].copy_from_slice(FIRMWARE);
        state[20..24].copy_from_slice(&self.direct.base.to_le_bytes());
        self.direct.reads = self.direct.reads.wrapping_add(1);
        state[24] = self.direct.commands;
        state[25] = self.direct.reads;
        state[26] = self.direct.writes;
        state[27] = u8::from(self.direct.failed);
        state[28] = u8::from(!self.direct.writable);
        // 29: the buttons; 30, 31: the key works, is not write protected
        state[32] = 1;
        state[33] = self.direct.track.as_ref().map_or(0, |track| track.sectors.len() as u8 - 1);
        state[34..36].copy_from_slice(&(self.slot as u16).to_le_bytes());
        state
    }

    fn run(&mut self, sector: &[u8; SECTOR]) -> Result<(), String> {
        if &sector[..8] != SIGNATURE {
            return Err("a command of the direct access without its signature".to_owned());
        }
        let parameters = &sector[9..17];
        match sector[8] {
            command::NOTHING | command::SET_SPEED => {}
            command::SET_SECTOR => {
                self.direct.base = le32(parameters, 0);
                self.direct.writable = matches!(parameters[4], 0xa5 | 0x5a);
                let count = match parameters[5] {
                    0 => DIRECT_SECTORS,
                    // (ten sectors of 512 bytes fill a track)
                    count => count.min(9),
                };
                self.direct.track = Some(direct_track(count));
            }
            // (the drive A's, then the drive B's)
            command::SET_CYLINDER => self.cylinder = Some(parameters[usize::from(self.drive == FdcDrive::B)]),
            command::SELECT_IMAGE => {
                let slot = usize::from(u16::from_le_bytes([parameters[0], parameters[1]]));
                if slot >= self.slots.len() {
                    return Err(format!("no slot {slot}"));
                }
                self.select(slot);
            }
            other => return Err(format!("an unknown command of the direct access, {other}")),
        }
        Ok(())
    }
}

impl DriveDevice for Gotek {
    fn name(&self) -> &'static str {
        "the Gotek"
    }

    fn ready(&self) -> bool {
        true
    }

    fn take_change(&mut self) -> Option<Option<DiscImage>> {
        self.change.take()
    }

    fn keeps_disc(&self) -> bool {
        self.from != From::Host
    }

    fn store(&mut self, disc: &DiscImage) -> Result<(), String> {
        let Some(path) = self.shown.clone() else {
            return Ok(());
        };
        let inside = self.inside(&path);
        let stored = disc.encoded(disc.is_hfe()).and_then(|bytes| {
            self.volume.replace(&inside, &bytes).map_err(|e| format!("{}: {e}", path.display()))
        });
        let unkept = stored.as_ref().err().map(|e| format!("not written: {e}"));
        // (it is tried again at each move of the head: said once)
        if let Some(e) = unkept.as_ref().filter(|_| unkept != self.unkept) {
            self.error = Some(e.clone());
            self.notice = Some(format!("the Gotek's disc is {e}"));
        }
        self.unkept = unkept;
        stored
    }

    fn disc_replaced(&mut self) {
        self.shown = None;
        self.from = From::Host;
        self.change = None;
    }

    fn power_on(&mut self) {
        self.direct = Direct::default();
        self.read_key();
        self.slot = 0;
        let mut ejected = false;
        if let Some(bytes) = &self.config {
            let startup = bytes[config::STARTUP];
            ejected = startup & config::START_EJECTED != 0;
            if startup & config::START_AT_0 == 0 && bytes[config::LOAD_LAST] != 0xff {
                self.slot = match bytes[config::VERSION] {
                    b'2' => le32(bytes, config::CURRENT) as usize,
                    _ => usize::from(bytes[config::SLOT]),
                };
            }
        }
        if !matches!(self.slots.get(self.slot), Some(Some(_))) {
            self.slot = self.slots.iter().position(Option::is_some).unwrap_or(0);
        }
        // (a disc the host put in is not the key's to change)
        if self.from != From::Host {
            let image = self.slots.get(self.slot).cloned().flatten();
            self.show(image.filter(|_| !ejected));
        }
    }

    fn head_moved(&mut self, cylinder: u8) {
        if cylinder == DIRECT_CYLINDER {
            if self.direct.track.is_none() {
                // the key as it is now
                self.read_key();
                self.direct = Direct { track: Some(direct_track(DIRECT_SECTORS)), ..Direct::default() };
            }
        } else if self.direct.track.is_some() {
            self.direct = Direct::default();
            // the slots may be others, and the image's file written
            self.read_key();
            self.slot = self.slot.min(self.slots.len().saturating_sub(1));
            match (self.from, self.shown.clone()) {
                (From::Slot, _) => self.show(self.slots.get(self.slot).cloned().flatten()),
                (From::File, Some(file)) => {
                    self.show(Some(file));
                    self.from = From::File;
                }
                _ => {}
            }
        }
    }

    fn own_track(&self, head: u8) -> Option<&Track> {
        self.direct.track.as_ref().filter(|_| head == 0)
    }

    fn reading(&mut self, index: usize) {
        let data = match index {
            0 => self.status(),
            _ => self.read_key_sector(self.direct.base.wrapping_add(index as u32 - 1)),
        };
        if let Some(sector) = self.direct.track.as_mut().and_then(|track| track.sectors.get_mut(index)) {
            sector.data.clear();
            sector.data.extend_from_slice(&data);
        }
    }

    fn written(&mut self, index: usize, data: &[u8]) {
        let Ok(data) = <&[u8; SECTOR]>::try_from(data) else {
            return;
        };
        if index == 0 {
            self.direct.commands = self.direct.commands.wrapping_add(1);
            let ran = self.run(data);
            self.direct.failed = self.noted(ran).is_none();
        } else if self.direct.writable {
            let written = self.write_key_sector(self.direct.base.wrapping_add(index as u32 - 1), data);
            self.notice = written.as_ref().err().cloned().or(self.notice.take());
            if self.noted(written).is_some() {
                self.direct.writes = self.direct.writes.wrapping_add(1);
            }
        }
    }

    fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    fn take_cylinder(&mut self) -> Option<u8> {
        self.cylinder.take()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// The track of the direct access: the sector 0, then `sectors` of the key.
fn direct_track(sectors: u8) -> Track {
    Track {
        track: DIRECT_CYLINDER,
        head: 0,
        gap3: if sectors <= DIRECT_SECTORS { 84 } else { 32 },
        filler: 0,
        sectors: (0..=sectors).map(|r| Sector::new(DIRECT_CYLINDER, 0, r, 2, 0)).collect(),
    }
}

/// The number in a name of the indexed mode, `DSKA0012.HFE`, `DSKA0012_game.dsk`.
fn index_of(name: &str) -> Option<usize> {
    let digits = name.get(4..8).filter(|_| name[..4].eq_ignore_ascii_case("DSKA"))?;
    let number = digits.bytes().all(|byte| byte.is_ascii_digit()).then(|| digits.parse().ok())?;
    number.filter(|number| *number < 1000)
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for a test, gone with it.
    struct Key(PathBuf);

    impl Key {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("bemu_gotek_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        /// An image whose first sector is full of `mark`.
        fn image(&self, name: &str, mark: u8) {
            let mut disc = DiscImage::formatted_data();
            disc.track_mut(0, 0).unwrap().sectors[0].data.fill(mark);
            std::fs::create_dir_all(self.0.join(name).parent().unwrap()).unwrap();
            std::fs::write(self.0.join(name), disc.to_bytes()).unwrap();
        }

        fn write(&self, name: &str, bytes: &[u8]) {
            std::fs::write(self.0.join(name), bytes).unwrap();
        }
    }

    impl Drop for Key {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn plugged(key: &Key) -> Fdc {
        let mut fdc = Fdc::default();
        fdc.set_motor(true);
        fdc.plug_device(FdcDrive::A, Box::new(Gotek::open(&key.0, FdcDrive::A).unwrap()));
        fdc
    }

    fn gotek(fdc: &Fdc) -> &Gotek {
        fdc.device(FdcDrive::A).unwrap()
    }

    fn act<R>(fdc: &mut Fdc, act: impl FnOnce(&mut Gotek) -> R) -> R {
        fdc.with_device(FdcDrive::A, act).unwrap()
    }

    /// The mark of the image in the drive.
    fn mark(fdc: &Fdc) -> Option<u8> {
        Some(fdc.image(FdcDrive::A)?.track(0, 0)?.sectors[0].data[0])
    }

    fn command(fdc: &mut Fdc, bytes: &[u8]) {
        bytes.iter().for_each(|&byte| fdc.write_data(byte));
    }

    fn result(fdc: &mut Fdc) -> Vec<u8> {
        let mut bytes = Vec::new();
        while fdc.read_status() & 0x10 != 0 {
            bytes.push(fdc.read_data());
        }
        bytes
    }

    fn seek(fdc: &mut Fdc, cylinder: u8) {
        command(fdc, &[0x0f, 0, cylinder]);
        command(fdc, &[0x08]);
        assert_eq!(result(fdc), [0x20, cylinder]);
    }

    fn read(fdc: &mut Fdc, c: u8, r: u8) -> Vec<u8> {
        command(fdc, &[0x46, 0, c, 0, r, 2, r, 42, 255]);
        let data = (0..512).map(|_| fdc.read_data()).collect();
        assert_eq!(result(fdc)[..3], [0x40, 0x80, 0], "sector {r}");
        data
    }

    fn write(fdc: &mut Fdc, c: u8, r: u8, data: &[u8]) {
        command(fdc, &[0x45, 0, c, 0, r, 2, r, 42, 255]);
        command(fdc, data);
        assert_eq!(result(fdc)[..3], [0x40, 0x80, 0], "sector {r}");
    }

    /// A command of the direct access; whether it was done.
    fn direct(fdc: &mut Fdc, code: u8, parameters: &[u8]) -> bool {
        let mut sector = SIGNATURE.to_vec();
        sector.push(code);
        sector.extend_from_slice(parameters);
        sector.resize(512, 0);
        write(fdc, 255, 0, &sector);
        read(fdc, 255, 0)[27] == 0
    }

    fn key_sector(fdc: &mut Fdc, sector: u32) -> Vec<u8> {
        assert!(direct(fdc, command::SET_SECTOR, &[&sector.to_le_bytes()[..], &[0xa5, 0]].concat()));
        read(fdc, 255, 1)
    }

    /// A configuration of version 1 with these slots: the first cluster, the size, the name.
    fn config_1(slots: &[(u32, u32, &str)]) -> Vec<u8> {
        let mut bytes = vec![0; 8192];
        bytes[..12].copy_from_slice(b"HXCFECFGV1.0");
        bytes[config::SLOTS] = slots.len() as u8 + 1;
        for (slot, (cluster, size, name)) in (1..).zip(slots) {
            let entry = &mut bytes[0x400 + slot * 128..];
            entry[13..17].copy_from_slice(&cluster.to_le_bytes());
            entry[17..21].copy_from_slice(&size.to_le_bytes());
            entry[21..21 + name.len().min(16)].copy_from_slice(&name.as_bytes()[..name.len().min(16)]);
        }
        bytes
    }

    #[test]
    fn without_a_configuration_the_images_are_by_number_or_by_name() {
        let key = Key::new("names");
        key.image("b.dsk", 2);
        key.image("A.DSK", 1);
        key.image("folder/c.dsk", 3);
        key.write("notes.txt", b"no image");
        let mut fdc = plugged(&key);
        assert_eq!((gotek(&fdc).mode(), gotek(&fdc).slots().len(), mark(&fdc)), (Mode::Names, 2, Some(1)));
        act(&mut fdc, |g| g.step(true));
        assert_eq!((gotek(&fdc).display().as_str(), mark(&fdc)), ("001", Some(2)));
        act(&mut fdc, |g| g.step(true));
        assert_eq!(mark(&fdc), Some(1), "round");
        act(&mut fdc, |g| g.step(false));
        assert_eq!(mark(&fdc), Some(2));
        act(&mut fdc, |g| g.show_file("folder/c.dsk")).unwrap();
        assert_eq!(mark(&fdc), Some(3));
        assert!(act(&mut fdc, |g| g.show_file("notes.txt")).is_err());
        assert_eq!(mark(&fdc), Some(3));

        key.image("DSKA0003_game.dsk", 9);
        key.image("dska0001.dsk", 8);
        fdc.power_on_devices();
        assert_eq!((gotek(&fdc).mode(), gotek(&fdc).slots().len()), (Mode::Indexed, 4));
        assert_eq!((gotek(&fdc).slot(), mark(&fdc)), (1, Some(8)));
        act(&mut fdc, |g| g.step(true));
        assert_eq!((gotek(&fdc).slot(), mark(&fdc)), (3, Some(9)));
    }

    #[test]
    fn an_empty_key_is_a_drive_with_no_disc() {
        let key = Key::new("empty");
        let mut fdc = plugged(&key);
        assert_eq!(mark(&fdc), None);
        act(&mut fdc, |g| g.step(true));
        act(&mut fdc, |g| g.step(false));
        act(&mut fdc, |g| g.select(0));
        // READ ID: nothing on the track, no address mark
        command(&mut fdc, &[0x4a, 0]);
        assert_eq!(result(&mut fdc)[..2], [0x40, 0x01]);
        assert!(Gotek::open(&key.0.join("none"), FdcDrive::A).is_err());
    }

    #[test]
    fn what_is_written_goes_to_the_image_on_the_key() {
        let key = Key::new("written");
        key.image("a.dsk", 1);
        key.image("b.dsk", 2);
        let mut fdc = plugged(&key);
        write(&mut fdc, 0, 0xc1, &[0x77; 512]);
        act(&mut fdc, |g| g.step(true));
        assert_eq!(mark(&fdc), Some(2));
        act(&mut fdc, |g| g.step(true));
        assert_eq!(mark(&fdc), Some(0x77), "read again from the key");
        // a disc of the host's in the drive is not written over the key's
        fdc.insert_image(FdcDrive::A, Some(DiscImage::formatted_data()));
        write(&mut fdc, 0, 0xc1, &[0x11; 512]);
        act(&mut fdc, |g| g.step(true));
        act(&mut fdc, |g| g.step(true));
        assert_eq!(mark(&fdc), Some(0x77));
        // taken out: an empty Gotek
        write(&mut fdc, 0, 0xc1, &[0x78; 512]);
        assert!(fdc.unplug_device(FdcDrive::A).is_some());
        assert_eq!(mark(&fdc), None);
        assert_eq!(mark(&plugged(&key)), Some(0x78));
    }

    #[test]
    fn the_slots_are_the_configurations() {
        let key = Key::new("slots");
        key.image("AUTOBOOT.HFE", 1);
        key.image("games/A long name of a game.dsk", 2);
        key.image("other.dsk", 3);
        let size = std::fs::metadata(key.0.join("other.dsk")).unwrap().len() as u32;
        // the slot 2 is known by its name only: the folder has changed
        let slots = [(3, size, "other.dsk"), (999, 7, "A long name of a game.dsk"), (0, 0, "")];
        key.write("HXCSDFE.CFG", &config_1(&slots));
        let mut fdc = plugged(&key);
        let files: Vec<_> = gotek(&fdc).slots().iter().flatten().map(|p| p.file_name().unwrap().to_owned()).collect();
        assert_eq!(gotek(&fdc).mode(), Mode::Slots);
        assert_eq!(files, ["AUTOBOOT.HFE", "other.dsk", "A long name of a game.dsk"]);
        act(&mut fdc, |g| g.select(2));
        assert_eq!(mark(&fdc), Some(2));
        // kept for the next start
        assert_eq!(gotek(&plugged(&key)).slot(), 2);
        // unless it is to start on the slot 0
        let mut bytes = std::fs::read(key.0.join("HXCSDFE.CFG")).unwrap();
        assert_eq!((bytes.len(), bytes[config::SLOT]), (8192, 2));
        bytes[config::STARTUP] = config::START_AT_0;
        key.write("HXCSDFE.CFG", &bytes);
        assert_eq!(gotek(&plugged(&key)).slot(), 0);
    }

    #[test]
    fn a_configuration_of_version_2() {
        let key = Key::new("version2");
        key.image("one.dsk", 1);
        key.image("two.dsk", 2);
        let size = std::fs::metadata(key.0.join("one.dsk")).unwrap().len() as u32;
        let mut bytes = vec![0; 65536];
        bytes[..12].copy_from_slice(b"HXCFECFGV2.0");
        for (at, value) in [(config::MAP_SECTOR, 2u32), (config::MOST_SLOTS, 1000), (config::SLOTS_SECTOR, 3), (config::DRIVES, 1), (config::CURRENT, 12)] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        for (slot, name) in [(5usize, "one"), (12, "two")] {
            bytes[1024 + slot / 8] |= 0x80 >> (slot % 8);
            let entry = &mut bytes[1536 + slot * 64..];
            entry[..3].copy_from_slice(b"dsk");
            entry[8..12].copy_from_slice(&size.to_le_bytes());
            entry[12..12 + name.len()].copy_from_slice(name.as_bytes());
        }
        key.write("HXCSDFE.CFG", &bytes);
        let mut fdc = plugged(&key);
        assert_eq!((gotek(&fdc).slot(), mark(&fdc)), (12, Some(2)));
        act(&mut fdc, |g| g.step(true));
        assert_eq!((gotek(&fdc).slot(), mark(&fdc)), (5, Some(1)));
        assert_eq!(gotek(&plugged(&key)).slot(), 5);
        // damaged ones are read as far as they go
        for length in [0, 16, config::HEAD - 1, config::HEAD, 1025, 1600] {
            key.write("HXCSDFE.CFG", &bytes[..length]);
            plugged(&key);
        }
        for at in config::MAP_SECTOR..config::HEAD {
            let mut damaged = bytes.clone();
            damaged[at] = 0xff;
            key.write("HXCSDFE.CFG", &damaged);
            plugged(&key);
        }
    }

    /// What the HxC manager does: it finds the key's FAT32 and writes the configuration.
    #[test]
    fn a_program_reads_and_writes_the_key_by_the_direct_access() {
        let key = Key::new("direct");
        key.image("AUTOBOOT.HFE", 1);
        key.image("game.dsk", 2);
        key.write("HXCSDFE.CFG", &config_1(&[]));
        let mut fdc = plugged(&key);
        write(&mut fdc, 0, 0xc1, &[0x55; 512]);
        seek(&mut fdc, 255);
        assert_eq!(gotek(&fdc).display(), "d-A");
        let state = read(&mut fdc, 255, 0);
        assert_eq!(&state[..8], SIGNATURE);
        assert_eq!((state[28], state[33], state[34]), (1, 8, 0));
        let table = key_sector(&mut fdc, 0);
        assert_eq!((table[0x1c2], &table[510..]), (0x0c, &[0x55, 0xaa][..]));
        let start = le32(&table, 0x1c6);
        let boot = key_sector(&mut fdc, start);
        assert_eq!(&boot[82..87], b"FAT32");
        let data = start + u32::from(boot[14]) + 2 * le32(&boot, 36);
        let top = key_sector(&mut fdc, data);
        let entry = |name: &[u8; 11]| top.chunks(32).find(|entry| &entry[..11] == name).unwrap();
        let cluster = |entry: &[u8]| u32::from(entry[26]) | u32::from(entry[27]) << 8;
        let sector = |entry: &[u8]| data + (cluster(entry) - 2) * u32::from(boot[13]);
        let game = entry(b"GAME    DSK");
        let file = std::fs::read(key.0.join("game.dsk")).unwrap();
        assert_eq!(key_sector(&mut fdc, sector(game)), file[..512]);
        // eight sectors in a row
        assert_eq!(read(&mut fdc, 255, 8), file[7 * 512..8 * 512]);
        // the slot 1, written in the configuration as the manager does
        let slots = config_1(&[(cluster(game), le32(game, 28), "game.dsk")]);
        let at = sector(entry(b"HXCSDFE CFG"));
        assert!(direct(&mut fdc, command::SET_SECTOR, &[&at.to_le_bytes()[..], &[0xa5, 0]].concat()));
        write(&mut fdc, 255, 1, &slots[..512]);
        write(&mut fdc, 255, 3, &slots[1024..1536]);
        assert_eq!(read(&mut fdc, 255, 0)[26], 2, "two writes");
        // not allowed without the byte that says so
        assert!(direct(&mut fdc, command::SET_SECTOR, &[&at.to_le_bytes()[..], &[0, 0]].concat()));
        write(&mut fdc, 255, 1, &[0; 512]);
        assert!(!direct(&mut fdc, 200, &[]) && !direct(&mut fdc, command::SELECT_IMAGE, &[9, 0]));
        // the head leaves: the slots are read again, the disc is back
        seek(&mut fdc, 0);
        assert_eq!((gotek(&fdc).slots().len(), mark(&fdc)), (2, Some(0x55)));
        assert_eq!(std::fs::metadata(key.0.join("HXCSDFE.CFG")).unwrap().len(), 8192);
        act(&mut fdc, |g| g.step(true));
        assert_eq!(mark(&fdc), Some(2));
        // the drive's own command for that
        seek(&mut fdc, 255);
        assert!(direct(&mut fdc, command::SELECT_IMAGE, &[0, 0]));
        let mut sector = [SIGNATURE, &[command::SET_CYLINDER, 0, 0][..]].concat();
        sector.resize(512, 0);
        write(&mut fdc, 255, 0, &sector);
        assert_eq!((fdc.track(0), mark(&fdc), gotek(&fdc).slot()), (0, Some(0x55), 0));
    }

    /// What was written on the drive's own disc is not the key's.
    #[test]
    fn the_disc_it_takes_the_place_of_is_not_written_on_the_key() {
        let key = Key::new("before");
        key.image("a.dsk", 1);
        let mut fdc = Fdc::default();
        fdc.set_motor(true);
        fdc.insert_image(FdcDrive::A, Some(DiscImage::formatted_data()));
        write(&mut fdc, 0, 0xc1, &[0x66; 512]);
        fdc.plug_device(FdcDrive::A, Box::new(Gotek::open(&key.0, FdcDrive::A).unwrap()));
        assert_eq!(mark(&fdc), Some(1));
        assert_eq!(mark(&plugged(&key)), Some(1));
    }

    /// A disc of the host's stays in the drive when the machine is switched on again (File >
    /// Autorun does it), and when the Gotek is taken out.
    #[test]
    fn a_disc_of_the_hosts_stays_until_a_button_is_pressed() {
        let key = Key::new("host");
        key.image("a.dsk", 1);
        let mut fdc = plugged(&key);
        let host = || {
            let mut disc = DiscImage::formatted_data();
            disc.track_mut(0, 0).unwrap().sectors[0].data.fill(0x44);
            Some(disc)
        };
        fdc.insert_image(FdcDrive::A, host());
        fdc.power_on_devices();
        assert_eq!((mark(&fdc), gotek(&fdc).shown()), (Some(0x44), None));
        write(&mut fdc, 0, 0xc1, &[0x45; 512]);
        fdc.power_on_devices();
        assert_eq!((mark(&fdc), fdc.is_modified(FdcDrive::A)), (Some(0x45), true));
        act(&mut fdc, |g| g.select(0));
        assert_eq!(mark(&fdc), Some(1));
        fdc.insert_image(FdcDrive::A, host());
        fdc.set_drive_kind(FdcDrive::A, Default::default());
        assert_eq!(mark(&fdc), Some(0x44));
        assert_eq!(mark(&plugged(&key)), Some(1));
    }

    /// A program adds a file at the top of the key, as the manager does `HXCSDFE.CFG`: its data, its
    /// clusters in the FAT, its entry.
    #[test]
    fn a_file_added_to_the_key_is_added_to_the_folder() {
        let key = Key::new("added");
        key.image("game.dsk", 1);
        let mut fdc = plugged(&key);
        seek(&mut fdc, 255);
        let boot = key_sector(&mut fdc, 2048);
        let (fat, per_cluster) = (2048 + 32, u32::from(boot[13]));
        let data = fat + 2 * le32(&boot, 36);
        let free = le32(&key_sector(&mut fdc, 2049), 492);
        let name = *b"NEW     BIN";
        let mut put = |lba: u32, change: &dyn Fn(&mut [u8])| {
            let mut sector = key_sector(&mut fdc, lba);
            change(&mut sector);
            write(&mut fdc, 255, 1, &sector);
        };
        let content: Vec<u8> = (0..4796u32).map(|i| i as u8).collect();
        for (at, part) in content.chunks(512).enumerate() {
            put(data + (free - 2) * per_cluster + at as u32, &|sector| sector[..part.len()].copy_from_slice(part));
        }
        let entry_of = |cluster: u32| (fat + cluster / 128, cluster as usize % 128 * 4);
        for (cluster, next) in [(free, free + 1), (free + 1, 0x0fff_ffff)] {
            let (lba, at) = entry_of(cluster);
            put(lba, &|sector| sector[at..at + 4].copy_from_slice(&next.to_le_bytes()));
        }
        put(data, &|sector| {
            let entry = sector.chunks_mut(32).find(|entry| entry[0] == 0).unwrap();
            entry[..11].copy_from_slice(&name);
            entry[11] = 0x20;
            entry[20..22].copy_from_slice(&((free >> 16) as u16).to_le_bytes());
            entry[26..28].copy_from_slice(&(free as u16).to_le_bytes());
            entry[28..32].copy_from_slice(&4796u32.to_le_bytes());
        });
        assert!(!key.0.join("NEW.BIN").exists());
        seek(&mut fdc, 0);
        assert_eq!(gotek(&fdc).error(), None);
        assert_eq!(std::fs::read(key.0.join("NEW.BIN")).unwrap(), content);
        assert_eq!(fdc.take_notices(), Vec::<String>::new());
        // it is a file of the key now, which the next reading of it does not add again; what no file
        // of the folder can have is said
        seek(&mut fdc, 255);
        assert!(direct(&mut fdc, command::SET_SECTOR, &[&(data + 60_000).to_le_bytes()[..], &[0xa5, 0]].concat()));
        write(&mut fdc, 255, 1, &[1; 512]);
        seek(&mut fdc, 0);
        assert!(fdc.take_notices().iter().any(|notice| notice.contains("image")));
        assert!(gotek(&fdc).error().is_some_and(|error| error.contains("image")));
        seek(&mut fdc, 255);
        drop(fdc);
        assert_eq!(std::fs::read_dir(&key.0).unwrap().count(), 2);
    }

    /// The image of a FAT disc as the key: its images shown, written, and its sectors as they are.
    #[test]
    fn a_key_that_is_an_image() {
        use std::io::Cursor;
        let folder = Key::new("image");
        let mut disc = Cursor::new(vec![0; 40 << 20]);
        let options = fatfs::FormatVolumeOptions::new().fat_type(fatfs::FatType::Fat32).bytes_per_cluster(512);
        fatfs::format_volume(&mut disc, options).unwrap();
        let key = Key(folder.0.join("key.img"));
        folder.write("key.img", disc.get_ref());
        folder.image("one.dsk", 1);
        folder.image("two.dsk", 2);
        {
            let mut volume = volume::open(&key.0, FolderWrites::Refused).unwrap();
            volume.create_dir(&["Games".to_owned()]).unwrap();
            for name in ["one.dsk", "two.dsk"] {
                let bytes = std::fs::read(folder.0.join(name)).unwrap();
                volume.replace(&["Games".to_owned(), name.to_owned()], &bytes).unwrap();
                volume.replace(&[name.to_owned()], &bytes).unwrap();
            }
        }
        let mut fdc = plugged(&key);
        assert_eq!((mark(&fdc), gotek(&fdc).slots().len()), (Some(1), 2));
        act(&mut fdc, |g| g.step(true));
        assert_eq!(mark(&fdc), Some(2));
        write(&mut fdc, 0, 0xc1, &[0x77; 512]);
        act(&mut fdc, |g| g.show_file("Games/one.dsk")).unwrap();
        assert_eq!(mark(&fdc), Some(1));
        act(&mut fdc, |g| g.select(1));
        assert_eq!(mark(&fdc), Some(0x77));
        let names = |folder: &[&str]| {
            let folder: Vec<_> = folder.iter().map(|&part| part.to_owned()).collect();
            gotek(&fdc).list(&folder).into_iter().map(|entry| entry.name).collect::<Vec<_>>()
        };
        assert_eq!((names(&[]), names(&["Games"])), (vec!["Games".into(), "one.dsk".into(), "two.dsk".into()], vec!["one.dsk".to_owned(), "two.dsk".to_owned()]));
        // any of its sectors is written: the last one here, of no file
        seek(&mut fdc, 255);
        let last = (40 << 11) - 1;
        assert!(direct(&mut fdc, command::SET_SECTOR, &[&u32::to_le_bytes(last)[..], &[0xa5, 0]].concat()));
        write(&mut fdc, 255, 1, &[0x5a; 512]);
        drop(fdc);
        assert!(std::fs::read(&key.0).unwrap().ends_with(&[0x5a; 512]));
        // what is neither
        assert!(Gotek::open(&folder.0.join("one.dsk"), FdcDrive::A).is_err());
        assert!(Gotek::open(&folder.0.join("nothing"), FdcDrive::A).is_err());
    }

    /// The key of a Gotek is not in the other drive's too.
    #[test]
    fn a_key_is_in_one_gotek() {
        let (key, other) = (Key::new("one"), Key::new("other"));
        let mut fdc = plugged(&key);
        assert!(plug(&mut fdc, FdcDrive::B, &key.0).is_err());
        plug(&mut fdc, FdcDrive::B, &other.0).unwrap();
        plug(&mut fdc, FdcDrive::A, &key.0).unwrap();
        assert_eq!(fdc.device::<Gotek>(FdcDrive::B).unwrap().key(), other.0);
    }

    /// The program writes the configuration, then chooses a slot before the head leaves.
    #[test]
    fn a_slot_chosen_after_the_configuration_was_written_keeps_it() {
        let key = Key::new("rewritten");
        key.image("AUTOBOOT.HFE", 1);
        key.image("game.dsk", 2);
        key.write("HXCSDFE.CFG", &config_1(&[(0, 0, "game.dsk")]));
        let mut fdc = plugged(&key);
        let place = gotek(&fdc).items.iter().find(|item| item.path == config::file()).unwrap().first_cluster;
        seek(&mut fdc, 255);
        let boot = key_sector(&mut fdc, 2048);
        let at = 2048 + 32 + 2 * le32(&boot, 36) + (place - 2) * u32::from(boot[13]);
        let mut head = key_sector(&mut fdc, at);
        assert!(head.starts_with(config::SIGNATURE));
        head[config::SLOTS] = 9;
        head[0x20] = 0x77;
        write(&mut fdc, 255, 1, &head);
        assert!(direct(&mut fdc, command::SELECT_IMAGE, &[1, 0]));
        seek(&mut fdc, 0);
        assert_eq!((gotek(&fdc).slot(), mark(&fdc)), (1, Some(2)));
        let kept = std::fs::read(key.0.join("HXCSDFE.CFG")).unwrap();
        assert_eq!((kept[config::SLOTS], kept[0x20], kept[config::SLOT]), (9, 0x77, 1));
    }

    /// Two images whose names start alike: a slot's is known by where it starts when its size is
    /// not the slot's any more (a disc formatted another way).
    #[test]
    fn a_slot_follows_its_image_when_its_size_changes() {
        let key = Key::new("alike");
        key.image("AUTOBOOT.HFE", 1);
        key.image("A game with a long name, side A.dsk", 2);
        key.image("A game with a long name, side B.dsk", 3);
        let slots: Vec<_> = {
            let volume = gotek(&plugged(&key)).items.iter().map(|f| (f.first_cluster, f.len as u32)).collect::<Vec<_>>();
            volume[..2].iter().map(|&(cluster, size)| (cluster, size, "A game with a long name")).collect()
        };
        key.write("HXCSDFE.CFG", &config_1(&slots));
        let shown = || {
            let mut fdc = plugged(&key);
            [1, 2].map(|slot| {
                act(&mut fdc, |g| g.select(slot));
                mark(&fdc)
            })
        };
        assert_eq!(shown(), [Some(2), Some(3)]);
        let mut disc = DiscImage::from_bytes(&std::fs::read(key.0.join("A game with a long name, side A.dsk")).unwrap()).unwrap();
        disc.track_mut(0, 39).unwrap().sectors.truncate(3);
        std::fs::write(key.0.join("A game with a long name, side A.dsk"), disc.to_bytes()).unwrap();
        assert_eq!(shown(), [Some(2), Some(3)]);
    }

    #[test]
    fn what_could_not_be_written_is_said() {
        let key = Key::new("locked");
        key.image("a.dsk", 1);
        key.image("b.dsk", 2);
        let file = key.0.join("a.dsk");
        let locked = |on| {
            let mut permissions = std::fs::metadata(&file).unwrap().permissions();
            permissions.set_readonly(on);
            std::fs::set_permissions(&file, permissions).unwrap();
        };
        locked(true);
        let mut fdc = plugged(&key);
        write(&mut fdc, 0, 0xc1, &[0x77; 512]);
        act(&mut fdc, |g| g.step(true));
        let error = gotek(&fdc).error().map(str::to_owned);
        locked(false);
        assert_eq!(mark(&fdc), Some(2));
        assert!(error.is_some_and(|error| error.contains("a.dsk")));
        act(&mut fdc, |g| g.step(true));
        assert_eq!(gotek(&fdc).error(), None);
    }

    /// A state (a snapshot's) of a machine with 3" drives: the Gotek is still one.
    #[test]
    fn a_state_of_another_drive_leaves_it_a_gotek() {
        let key = Key::new("state");
        key.image("a.dsk", 1);
        let mut fdc = plugged(&key);
        fdc.restore(Fdc::default());
        assert_eq!(fdc.drive_kind(FdcDrive::A), bemu_chips::fdc::DriveKind::Gotek);
        assert_eq!(mark(&fdc), Some(1));
    }
}
