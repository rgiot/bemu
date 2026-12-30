//! A disc of files for a card or a drive that reads one (the Albireo's USB key, a Gotek's): a folder
//! of the host's or the image of a FAT disc, its files read and written by their paths, or its raw
//! sectors.
//!
//! The files of an image go through the `fatfs` crate, on its FAT volume (its first partition when it
//! has a partition table); the raw sectors go straight to the image. Both are coherent, the file
//! system being mounted afresh for each operation. A folder's files are the host's; its sectors are
//! made up from them ([`fat_volume`]).

use crate::fat_volume::{self, Node};
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const SECTOR: usize = 512;

/// Where an image is kept.
pub trait Storage: Read + Write + Seek + Send {}
impl<T: Read + Write + Seek + Send> Storage for T {}

/// A volume: its files (paths from the root, names matched ignoring case, by their 8.3 or long
/// name) and its raw sectors.
pub trait Volume: Send {
    /// A directory, or a file and its size.
    fn lookup(&mut self, path: &[String]) -> Option<(bool, u64)>;
    /// The entries of a directory, as FAT stores them (32 bytes).
    fn entries(&mut self, path: &[String]) -> io::Result<Vec<[u8; 32]>>;
    fn read(&mut self, path: &[String], position: u64, count: usize) -> io::Result<Vec<u8>>;
    fn write(&mut self, path: &[String], position: u64, data: &[u8]) -> io::Result<()>;
    /// A new, empty file (an existing one emptied).
    fn create(&mut self, path: &[String]) -> io::Result<()>;
    fn create_dir(&mut self, path: &[String]) -> io::Result<()>;
    fn remove(&mut self, path: &[String]) -> io::Result<()>;
    fn rename(&mut self, from: &[String], to: &[String]) -> io::Result<()>;
    /// Sectors in all, free, and the FAT type (1: FAT12, 6: FAT16, &0C: FAT32).
    fn query(&mut self) -> io::Result<(u32, u32, u8)>;
    /// The size, in sectors.
    fn capacity(&mut self) -> u64;
    /// The raw sectors; those of a folder are made up from it ([`FolderWrites`]).
    fn sectors(&mut self) -> &mut dyn Storage;
    /// The volume looked at again: the host may have changed a folder, and what a program added to
    /// it by its sectors goes to it.
    fn refresh(&mut self) -> io::Result<()> {
        Ok(())
    }

    /// The whole of a file.
    fn read_all(&mut self, path: &[String]) -> io::Result<Vec<u8>> {
        match self.lookup(path) {
            Some((false, len)) => self.read(path, 0, len as usize),
            _ => Err(io::Error::new(io::ErrorKind::NotFound, "no such file")),
        }
    }

    /// `data` in place of what the file holds.
    fn replace(&mut self, path: &[String], data: &[u8]) -> io::Result<()> {
        if self.lookup(path) != Some((false, data.len() as u64)) {
            self.create(path)?;
        }
        self.write(path, 0, data)
    }

    /// Everything it holds, each folder before what is in it, as its sectors say it.
    fn items(&mut self) -> io::Result<Vec<Item>> {
        items_of(self.sectors())
    }
}

/// A file or a folder of a volume.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The names from the root, the long ones.
    pub path: Vec<String>,
    pub folder: bool,
    /// 0 for an empty file.
    pub first_cluster: u32,
    pub len: u64,
}

/// What becomes of the sectors written in a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderWrites {
    /// It is read only, as sectors.
    Refused,
    /// Those of a file go to the file, which does not grow; a file added to the root is added to the
    /// folder at the next [`Volume::refresh`], or at the end; the others are forgotten then, which is
    /// its error.
    Kept,
}

/// The volume at `path`: a folder of the host, or the image of a FAT disc.
pub fn open(path: &Path, writes: FolderWrites) -> Result<Box<dyn Volume>, String> {
    if path.is_dir() {
        return Ok(Box::new(HostFolder::new(path, writes)));
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Box::new(FatImage::new(Box::new(file))))
}

/// The image of a disc of `sectors` sectors made in the file `path`: a partition table, a FAT32
/// partition, and in it what `folder` holds.
pub fn image_of_folder(path: &Path, folder: &Path, sectors: u32) -> Result<(), String> {
    const START: u32 = 2048;
    let make = |path: &Path| -> io::Result<()> {
        let mut file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(path)?;
        file.set_len(u64::from(sectors) * SECTOR as u64)?;
        let length = sectors.saturating_sub(START);
        let mut table = [0u8; SECTOR];
        let entry = &mut table[446..462];
        entry[1..8].copy_from_slice(&[0xfe, 0xff, 0xff, 0x0c, 0xfe, 0xff, 0xff]);
        entry[8..12].copy_from_slice(&START.to_le_bytes());
        entry[12..16].copy_from_slice(&length.to_le_bytes());
        table[510..].copy_from_slice(&[0x55, 0xaa]);
        file.write_all(&table)?;
        let mut partition = Partition { storage: &mut file, offset: u64::from(START) * SECTOR as u64 };
        let options = fatfs::FormatVolumeOptions::new()
            .fat_type(fatfs::FatType::Fat32)
            .bytes_per_cluster(CLUSTER * SECTOR as u32)
            .total_sectors(length)
            .volume_label(*b"BEMU DISC  ");
        partition.seek(SeekFrom::Start(0))?;
        fatfs::format_volume(&mut partition, options)?;
        partition.seek(SeekFrom::Start(0))?;
        let fs = fatfs::FileSystem::new(&mut partition, fatfs::FsOptions::new())?;
        let copied = copy_folder(folder, &fs.root_dir());
        copied
    };
    // (whole, or not at all)
    let partial = path.with_extension("part");
    make(&partial)
        .and_then(|()| std::fs::rename(&partial, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn copy_folder<T: fatfs::ReadWriteSeek>(from: &Path, to: &fatfs::Dir<T>) -> io::Result<()> {
    for entry in crate::card_folder::list(from) {
        let path = from.join(&entry.name);
        if entry.folder {
            copy_folder(&path, &to.create_dir(&entry.name)?)?;
        } else {
            to.create_file(&entry.name)?.write_all(&std::fs::read(&path)?)?;
        }
    }
    Ok(())
}

/// The volume of a FAT image given as bytes: what is written stays in memory.
pub fn from_image(image: Vec<u8>) -> Box<dyn Volume> {
    Box::new(FatImage::new(Box::new(io::Cursor::new(image))))
}

/// A FAT image file: the file system through `fatfs`, mounted afresh for each operation (so
/// coherent with the raw sectors).
struct FatImage {
    storage: Box<dyn Storage>,
    /// Where the FAT volume starts in the image.
    offset: u64,
}

impl FatImage {
    fn new(mut storage: Box<dyn Storage>) -> Self {
        let offset = volume_offset(storage.as_mut());
        Self { storage, offset }
    }

    fn with_fs<R>(
        &mut self,
        f: impl FnOnce(&fatfs::FileSystem<&mut Partition>) -> io::Result<R>,
    ) -> io::Result<R> {
        let mut partition = Partition {
            storage: self.storage.as_mut(),
            offset: self.offset,
        };
        partition.seek(SeekFrom::Start(0))?;
        let fs = fatfs::FileSystem::new(&mut partition, fatfs::FsOptions::new())?;
        f(&fs)
    }
}

impl Volume for FatImage {
    fn lookup(&mut self, path: &[String]) -> Option<(bool, u64)> {
        let joined = path.join("/");
        self.with_fs(|fs| {
            let root = fs.root_dir();
            let (parent, name) = match joined.rsplit_once('/') {
                Some((parent, name)) => (root.open_dir(parent)?, name.to_owned()),
                None => (root, joined.clone()),
            };
            for entry in parent.iter() {
                let entry = entry?;
                if entry.short_file_name().eq_ignore_ascii_case(&name)
                    || entry.file_name().eq_ignore_ascii_case(&name)
                {
                    return Ok(Some((entry.is_dir(), entry.len())));
                }
            }
            Ok(None)
        })
        .ok()
        .flatten()
    }

    fn entries(&mut self, path: &[String]) -> io::Result<Vec<[u8; 32]>> {
        let joined = path.join("/");
        self.with_fs(|fs| {
            let directory = if joined.is_empty() {
                fs.root_dir()
            } else {
                fs.root_dir().open_dir(&joined)?
            };
            let mut entries = Vec::new();
            for entry in directory.iter() {
                entries.push(dir_entry_bytes(&entry?));
            }
            Ok(entries)
        })
    }

    fn read(&mut self, path: &[String], position: u64, count: usize) -> io::Result<Vec<u8>> {
        let joined = path.join("/");
        self.with_fs(|fs| {
            let mut file = fs.root_dir().open_file(&joined)?;
            file.seek(SeekFrom::Start(position))?;
            let mut data = vec![0u8; count];
            file.read_exact(&mut data)?;
            Ok(data)
        })
    }

    fn write(&mut self, path: &[String], position: u64, data: &[u8]) -> io::Result<()> {
        let joined = path.join("/");
        self.with_fs(|fs| {
            let mut file = fs.root_dir().open_file(&joined)?;
            file.seek(SeekFrom::Start(position))?;
            file.write_all(data)?;
            file.flush()
        })
    }

    fn create(&mut self, path: &[String]) -> io::Result<()> {
        let joined = path.join("/");
        self.with_fs(|fs| fs.root_dir().create_file(&joined)?.truncate())
    }

    fn create_dir(&mut self, path: &[String]) -> io::Result<()> {
        let joined = path.join("/");
        self.with_fs(|fs| fs.root_dir().create_dir(&joined).map(drop))
    }

    fn remove(&mut self, path: &[String]) -> io::Result<()> {
        let joined = path.join("/");
        self.with_fs(|fs| fs.root_dir().remove(&joined))
    }

    fn rename(&mut self, from: &[String], to: &[String]) -> io::Result<()> {
        let (from, to) = (from.join("/"), to.join("/"));
        self.with_fs(|fs| {
            let root = fs.root_dir();
            root.rename(&from, &root, &to)
        })
    }

    fn query(&mut self) -> io::Result<(u32, u32, u8)> {
        self.with_fs(|fs| {
            let stats = fs.stats()?;
            let per_cluster = stats.cluster_size() / 512;
            let kind = match fs.fat_type() {
                fatfs::FatType::Fat12 => 0x01,
                fatfs::FatType::Fat16 => 0x06,
                fatfs::FatType::Fat32 => 0x0c,
            };
            Ok((
                stats.total_clusters() * per_cluster,
                stats.free_clusters() * per_cluster,
                kind,
            ))
        })
    }

    fn capacity(&mut self) -> u64 {
        self.storage.seek(SeekFrom::End(0)).unwrap_or(0) / SECTOR as u64
    }

    fn sectors(&mut self) -> &mut dyn Storage {
        self.storage.as_mut()
    }
}

/// A folder of the host as a FAT volume: its files and folders under 8.3 names (upper case, the
/// name and extension cut to 8 and 3 characters), dot files left out; its sectors have the long
/// names too.
struct HostFolder {
    root: PathBuf,
    sectors: FolderSectors,
}

/// What a folder reports as its size (a 2 GB key, half free).
const FOLDER_SECTORS: u32 = 4 * 1024 * 1024;

impl HostFolder {
    fn new(root: impl Into<PathBuf>, writes: FolderWrites) -> Self {
        let root = root.into();
        let sectors = FolderSectors { root: root.clone(), disc: None, writes, written: HashMap::new(), position: 0 };
        Self { root, sectors }
    }

    /// The host entries of a folder: (host name, its 8.3 name).
    fn listing(directory: &Path) -> Vec<(std::ffi::OsString, String)> {
        let mut names: Vec<_> = std::fs::read_dir(directory)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
                    .map(|entry| {
                        let name = entry.file_name();
                        let short = short_name(&name.to_string_lossy());
                        (name, short)
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        names
    }

    /// The host path of `path`, each part matched to its 8.3 or host name, ignoring case; the
    /// last part as given when it does not exist (to create it).
    fn host_path(&self, path: &[String]) -> io::Result<PathBuf> {
        let mut host = self.root.clone();
        for (index, part) in path.iter().enumerate() {
            let found = Self::listing(&host).into_iter().find(|(name, short)| {
                short.eq_ignore_ascii_case(part)
                    || name.to_string_lossy().eq_ignore_ascii_case(part)
            });
            match found {
                Some((name, _)) => host.push(name),
                None if index + 1 == path.len() && crate::card_folder::is_name(part) => host.push(part),
                None => return Err(io::Error::new(io::ErrorKind::NotFound, part.clone())),
            }
        }
        Ok(host)
    }
}

impl Volume for HostFolder {
    fn lookup(&mut self, path: &[String]) -> Option<(bool, u64)> {
        let metadata = std::fs::metadata(self.host_path(path).ok()?).ok()?;
        Some((metadata.is_dir(), metadata.len()))
    }

    fn entries(&mut self, path: &[String]) -> io::Result<Vec<[u8; 32]>> {
        let directory = self.host_path(path)?;
        let mut entries = Vec::new();
        for (name, short) in Self::listing(&directory) {
            let Ok(metadata) = std::fs::metadata(directory.join(&name)) else {
                continue;
            };
            let mut entry = [0u8; 32];
            entry[..11].copy_from_slice(&short_bytes(&short));
            entry[11] = match (metadata.is_dir(), metadata.permissions().readonly()) {
                (true, _) => 0x10,
                (false, true) => 0x21,
                (false, false) => 0x20,
            };
            if let Ok(modified) = metadata.modified() {
                let (date, time) = fat_date_time(modified);
                entry[22..24].copy_from_slice(&time.to_le_bytes());
                entry[24..26].copy_from_slice(&date.to_le_bytes());
            }
            entry[28..32].copy_from_slice(&(metadata.len() as u32).to_le_bytes());
            entries.push(entry);
        }
        Ok(entries)
    }

    fn read(&mut self, path: &[String], position: u64, count: usize) -> io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(self.host_path(path)?)?;
        file.seek(SeekFrom::Start(position))?;
        let mut data = vec![0u8; count];
        file.read_exact(&mut data)?;
        Ok(data)
    }

    fn write(&mut self, path: &[String], position: u64, data: &[u8]) -> io::Result<()> {
        self.sectors.forget();
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(self.host_path(path)?)?;
        file.seek(SeekFrom::Start(position))?;
        file.write_all(data)
    }

    fn create(&mut self, path: &[String]) -> io::Result<()> {
        self.sectors.forget();
        std::fs::File::create(self.host_path(path)?).map(drop)
    }

    fn create_dir(&mut self, path: &[String]) -> io::Result<()> {
        self.sectors.forget();
        std::fs::create_dir(self.host_path(path)?)
    }

    fn remove(&mut self, path: &[String]) -> io::Result<()> {
        self.sectors.forget();
        let host = self.host_path(path)?;
        if host.is_dir() {
            std::fs::remove_dir(host)
        } else {
            std::fs::remove_file(host)
        }
    }

    fn rename(&mut self, from: &[String], to: &[String]) -> io::Result<()> {
        self.sectors.forget();
        crate::card_folder::rename(&self.host_path(from)?, &self.host_path(to)?)
    }

    fn replace(&mut self, path: &[String], data: &[u8]) -> io::Result<()> {
        self.sectors.forget();
        bemu_base::file::write_whole(self.host_path(path)?, data)
    }

    fn query(&mut self) -> io::Result<(u32, u32, u8)> {
        if self.root.is_dir() {
            Ok((FOLDER_SECTORS, FOLDER_SECTORS / 2, 0x0c))
        } else {
            Err(io::Error::new(io::ErrorKind::NotFound, "no folder"))
        }
    }

    fn capacity(&mut self) -> u64 {
        self.sectors.disc().sectors()
    }

    fn sectors(&mut self) -> &mut dyn Storage {
        &mut self.sectors
    }

    fn refresh(&mut self) -> io::Result<()> {
        self.sectors.refresh()
    }
}

/// The files and folders a folder has at most as sectors, and its folders one in the other: one with
/// more was not made to be a key.
const MOST_ENTRIES: usize = 20_000;
const DEEPEST: usize = 8;
/// The sectors of a cluster of a folder: 4K, as on a key a computer formats.
const CLUSTER: u32 = 8;
/// The biggest file a program adds to a folder by its sectors.
const BIGGEST_ADDED: usize = 4 << 20;

/// The sectors of a folder ([`fat_volume::Image`]), and what was written over them.
struct FolderSectors {
    root: PathBuf,
    /// Made when first read.
    disc: Option<fat_volume::Image>,
    writes: FolderWrites,
    /// What was written out of the files.
    written: HashMap<u64, [u8; SECTOR]>,
    position: u64,
}

impl FolderSectors {
    fn disc(&mut self) -> &fat_volume::Image {
        self.disc.get_or_insert_with(|| {
            fat_volume::Image::with_clusters("BEMU KEY", tree(&self.root, 0, &mut 0), CLUSTER)
        })
    }

    /// The files changed: the sectors are made again when next read. (Not those of a program that is
    /// writing them.)
    fn forget(&mut self) {
        if self.written.is_empty() {
            self.disc = None;
        }
    }

    fn sector(&self, number: u64) -> [u8; SECTOR] {
        self.written.get(&number).copied().unwrap_or_else(|| self.sector_of_files(number))
    }

    /// Sector `number` as the folder has it.
    fn sector_of_files(&self, number: u64) -> [u8; SECTOR] {
        match &self.disc {
            Some(disc) => disc.sector(number, &mut |path, offset, to| {
                // (what cannot be read is zeros, as past the end of the file)
                if let Ok(mut file) = std::fs::File::open(path) {
                    if file.seek(SeekFrom::Start(offset)).is_ok() {
                        let mut read = 0;
                        while let Ok(n @ 1..) = file.read(&mut to[read..]) {
                            read += n;
                        }
                    }
                }
            }),
            None => [0; SECTOR],
        }
    }

    fn write_sector(&mut self, number: u64, data: &[u8; SECTOR]) -> io::Result<()> {
        // (past the end of a file, in its last cluster: nothing of the file)
        let place = self.disc().place(number).and_then(|(file, offset)| {
            let left = file.len.saturating_sub(offset).min(SECTOR as u64) as usize;
            (left > 0).then(|| (file.path.clone(), offset, left))
        });
        let Some((path, offset, left)) = place else {
            self.written.insert(number, *data);
            return Ok(());
        };
        let named = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).map_err(named)?;
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(&data[..left]).map_err(named)
    }

    /// The files added go to the folder, never over one that is there, and the rest is forgotten.
    fn refresh(&mut self) -> io::Result<()> {
        let mut kept = Ok(());
        if let Some(disc) = self.disc.as_ref().filter(|_| !self.written.is_empty()) {
            let files = disc.added_files(&|number| self.sector(number), BIGGEST_ADDED);
            let kept_sector = |number: u64| {
                disc.is_hint(number)
                    || !files.is_empty() && disc.lists_files(number)
                    || files.iter().any(|file| file.sectors.contains(&number))
            };
            if self.written.iter().any(|(&n, data)| !kept_sector(n) && *data != self.sector_of_files(n)) {
                kept = Err(io::Error::other(
                    "the USB key is a folder: a change a program made by its sectors is lost (a file made longer, renamed, \
                     deleted...). With the image of a FAT disc as the key, it is kept",
                ));
            }
            for fat_volume::Added { name, bytes, .. } in &files {
                let path = self.root.join(name);
                let added = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .and_then(|mut file| file.write_all(bytes));
                kept = kept.and(added.map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display()))));
            }
        }
        self.written.clear();
        self.disc = None;
        kept
    }
}

impl Drop for FolderSectors {
    fn drop(&mut self) {
        if let Err(e) = self.refresh() {
            eprintln!("{e}");
        }
    }
}

impl Read for FolderSectors {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.position / SECTOR as u64 >= self.disc().sectors() {
            return Ok(0);
        }
        let sector = self.sector(self.position / SECTOR as u64);
        let from = &sector[(self.position % SECTOR as u64) as usize..];
        let count = from.len().min(buffer.len());
        buffer[..count].copy_from_slice(&from[..count]);
        self.position += count as u64;
        Ok(count)
    }
}

impl Write for FolderSectors {
    /// Whole sectors only.
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let number = self.position / SECTOR as u64;
        if self.writes == FolderWrites::Refused {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the USB key is a folder, read only by its sectors: a program that writes them needs the image of a FAT disc as the key"));
        }
        if buffer.is_empty() || number >= self.disc().sectors() {
            return Ok(0);
        }
        let sector = buffer.first_chunk().filter(|_| self.position % SECTOR as u64 == 0);
        let sector = sector.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a part of a sector"))?;
        self.write_sector(number, sector)?;
        self.position += SECTOR as u64;
        Ok(SECTOR)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for FolderSectors {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let place = match position {
            SeekFrom::Start(place) => Some(place),
            SeekFrom::Current(by) => self.position.checked_add_signed(by),
            SeekFrom::End(by) => (self.disc().sectors() * SECTOR as u64).checked_add_signed(by),
        };
        self.position = place.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "before the start"))?;
        Ok(self.position)
    }
}

/// The files and folders of `folder`, for its sectors.
fn tree(folder: &Path, depth: usize, entries: &mut usize) -> Vec<Node> {
    let mut nodes = Vec::new();
    for entry in crate::card_folder::list(folder) {
        if *entries >= MOST_ENTRIES {
            break;
        }
        *entries += 1;
        let path = folder.join(&entry.name);
        if entry.folder {
            let children = if depth < DEEPEST { tree(&path, depth + 1, entries) } else { Vec::new() };
            nodes.push(Node::Dir { name: entry.name, children });
        } else if entry.size < u32::MAX {
            nodes.push(Node::File { name: entry.name, len: u64::from(entry.size), path });
        }
    }
    nodes
}

/// What [`items_of`] knows of a FAT volume.
struct Fat<'a> {
    storage: &'a mut dyn Storage,
    /// In bytes.
    start: u64,
    /// The sector of the cluster 2, and the sectors of each.
    data: u64,
    per_cluster: u64,
    clusters: u64,
    /// Of an entry of the FAT: 12, 16, 32.
    bits: u64,
    table: Vec<u8>,
}

impl Fat<'_> {
    fn sectors(&mut self, sector: u64, count: u64) -> io::Result<Vec<u8>> {
        let mut bytes = vec![0; count as usize * SECTOR];
        self.storage.seek(SeekFrom::Start(self.start + sector * SECTOR as u64))?;
        self.storage.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn next(&self, cluster: u32) -> u32 {
        let at = (u64::from(cluster) * self.bits / 8) as usize;
        let byte = |i: usize| u32::from(self.table.get(at + i).copied().unwrap_or(0xff));
        let word = byte(0) | byte(1) << 8;
        match self.bits {
            12 => (word >> (cluster % 2 * 4)) & 0xfff,
            16 => word,
            _ => (word | byte(2) << 16 | byte(3) << 24) & 0x0fff_ffff,
        }
    }

    fn chain(&mut self, mut cluster: u32) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        // (a folder has 65536 entries at most: a chain that turns round ends there)
        while (2..self.clusters + 2).contains(&u64::from(cluster)) && bytes.len() < 65_536 * 32 {
            bytes.extend(self.sectors(self.data + u64::from(cluster - 2) * self.per_cluster, self.per_cluster)?);
            cluster = self.next(cluster);
        }
        Ok(bytes)
    }

    fn add(&mut self, directory: &[u8], path: &[String], items: &mut Vec<Item>) -> io::Result<()> {
        for (name, folder, first_cluster, len) in listed(directory) {
            if items.len() >= MOST_ENTRIES {
                break;
            }
            let path = [path, &[name]].concat();
            items.push(Item { path: path.clone(), folder, first_cluster, len });
            if folder && path.len() <= DEEPEST {
                let inside = self.chain(first_cluster)?;
                self.add(&inside, &path, items)?;
            }
        }
        Ok(())
    }
}

/// What the FAT volume in `storage` holds ([`Volume::items`]): `fatfs` does not say where a file
/// starts.
fn items_of(storage: &mut dyn Storage) -> io::Result<Vec<Item>> {
    let not_fat = || io::Error::new(io::ErrorKind::InvalidData, "not a FAT volume");
    let start = volume_offset(storage);
    let mut fat = Fat { storage, start, data: 0, per_cluster: 0, clusters: 0, bits: 0, table: Vec::new() };
    let boot = fat.sectors(0, 1)?;
    let word = |at: usize| u64::from(u16::from_le_bytes([boot[at], boot[at + 1]]));
    let either = |short: usize, long: usize| match word(short) {
        0 => word(long) | word(long + 2) << 16,
        some => some,
    };
    fat.per_cluster = u64::from(boot[13]);
    if word(11) != SECTOR as u64 || fat.per_cluster == 0 || word(14) == 0 {
        return Err(not_fat());
    }
    let (total, table_sectors) = (either(19, 32), either(22, 36));
    let root = word(14) + u64::from(boot[16]) * table_sectors;
    let root_sectors = (word(17) * 32).div_ceil(SECTOR as u64);
    fat.data = root + root_sectors;
    fat.clusters = total.checked_sub(fat.data).ok_or_else(not_fat)? / fat.per_cluster;
    fat.bits = match fat.clusters {
        _ if word(22) == 0 => 32,
        0..4085 => 12,
        _ => 16,
    };
    let used = ((fat.clusters + 2) * fat.bits).div_ceil(8 * SECTOR as u64);
    fat.table = fat.sectors(word(14), table_sectors.min(used))?;
    let top = match fat.bits {
        32 => fat.chain((word(44) | word(46) << 16) as u32)?,
        _ => fat.sectors(root, root_sectors)?,
    };
    let mut items = Vec::new();
    fat.add(&top, &[], &mut items)?;
    Ok(items)
}

/// What the entries of a directory say, in their order: name, folder, first cluster, size.
fn listed(directory: &[u8]) -> Vec<(String, bool, u32, u64)> {
    let mut listed = Vec::new();
    let mut long: Vec<u16> = Vec::new();
    for entry in directory.chunks_exact(32).take_while(|entry| entry[0] != 0) {
        let word = |at: usize| u16::from_le_bytes([entry[at], entry[at + 1]]);
        if entry[0] == 0xe5 {
            long.clear();
        } else if entry[11] & 0x3f == 0x0f {
            // (13 characters of a long name, its end first)
            let places = (1..11).step_by(2).chain((14..26).step_by(2)).chain([28, 30]);
            let part: Vec<u16> = places.map(word).take_while(|&unit| unit != 0).collect();
            if entry[0] & 0x40 != 0 {
                long.clear();
            }
            long.splice(..0, part);
        } else {
            let long = std::mem::take(&mut long);
            if entry[11] & 0x08 != 0 || entry[0] == b'.' {
                continue;
            }
            // (byte 12: which parts of a short name are in lower case)
            let part = |bytes: &[u8], lower: u8| {
                let text = String::from_utf8_lossy(bytes).trim_end().to_owned();
                if entry[12] & lower != 0 { text.to_lowercase() } else { text }
            };
            let name = match (part(&entry[..8], 0x08), part(&entry[8..11], 0x10)) {
                _ if !long.is_empty() => String::from_utf16_lossy(&long),
                (base, extension) if extension.is_empty() => base,
                (base, extension) => format!("{base}.{extension}"),
            };
            let cluster = u32::from(word(20)) << 16 | u32::from(word(26));
            let len = u64::from(word(28)) | u64::from(word(30)) << 16;
            listed.push((name, entry[11] & 0x10 != 0, cluster, len));
        }
    }
    listed
}

/// A host name as an 8.3 name: upper case, the name and extension cut to 8 and 3 characters,
/// spaces and dots left out.
fn short_name(name: &str) -> String {
    let (base, extension) = match name.rsplit_once('.') {
        Some((base, extension)) if !base.is_empty() => (base, extension),
        _ => (name, ""),
    };
    let clean = |text: &str, length: usize| -> String {
        text.chars()
            .filter(|c| c.is_ascii_graphic() && *c != '.')
            .take(length)
            .collect::<String>()
            .to_ascii_uppercase()
    };
    let (base, extension) = (clean(base, 8), clean(extension, 3));
    if extension.is_empty() {
        base
    } else {
        format!("{base}.{extension}")
    }
}

/// A modification time as FAT's date and time (UTC).
fn fat_date_time(time: std::time::SystemTime) -> (u16, u16) {
    let seconds = time
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, of_day) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = bemu_base::calendar::civil_from_days(days as i64);
    let date = ((year.clamp(1980, 2107) - 1980) as u16) << 9 | (month as u16) << 5 | day as u16;
    let time = ((of_day / 3600) as u16) << 11
        | ((of_day / 60 % 60) as u16) << 5
        | (of_day % 60 / 2) as u16;
    (date, time)
}

/// The FAT volume in an image: the whole of it, or its first FAT partition.
struct Partition<'a> {
    storage: &'a mut dyn Storage,
    offset: u64,
}

impl Read for Partition<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.storage.read(buf)
    }
}

impl Write for Partition<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.storage.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.storage.flush()
    }
}

impl Seek for Partition<'_> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let absolute = match position {
            SeekFrom::Start(offset) => self.storage.seek(SeekFrom::Start(self.offset + offset))?,
            other => self.storage.seek(other)?,
        };
        Ok(absolute.saturating_sub(self.offset))
    }
}

/// Where the FAT volume starts: 0 when sector 0 is a FAT boot sector, else the first FAT
/// partition of the MBR.
fn volume_offset(storage: &mut dyn Storage) -> u64 {
    let mut sector = [0u8; 512];
    if storage.seek(SeekFrom::Start(0)).is_err() || storage.read_exact(&mut sector).is_err() {
        return 0;
    }
    let fat_boot_sector = matches!(sector[0], 0xeb | 0xe9)
        && u16::from_le_bytes([sector[11], sector[12]]) == 512
        && (sector[54..57] == *b"FAT" || sector[82..85] == *b"FAT");
    if fat_boot_sector || sector[510..512] != [0x55, 0xaa] {
        return 0;
    }
    (0..4)
        .map(|index| &sector[446 + index * 16..462 + index * 16])
        .find(|entry| matches!(entry[4], 0x01 | 0x04 | 0x06 | 0x0b | 0x0c | 0x0e))
        .map_or(0, |entry| {
            u64::from(u32::from_le_bytes([
                entry[8], entry[9], entry[10], entry[11],
            ])) * SECTOR as u64
        })
}

/// A directory entry as FAT stores it (32 bytes), from fatfs's.
fn dir_entry_bytes<T: fatfs::ReadWriteSeek>(entry: &fatfs::DirEntry<T>) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    bytes[..11].copy_from_slice(&short_bytes(&entry.short_file_name()));
    bytes[11] = entry.attributes().bits();
    let modified = entry.modified();
    let time = (modified.time.hour << 11) | (modified.time.min << 5) | (modified.time.sec / 2);
    let date = ((modified.date.year.saturating_sub(1980)) << 9)
        | (modified.date.month << 5)
        | modified.date.day;
    bytes[22..24].copy_from_slice(&time.to_le_bytes());
    bytes[24..26].copy_from_slice(&date.to_le_bytes());
    bytes[28..32].copy_from_slice(&(entry.len() as u32).to_le_bytes());
    bytes
}

/// "NAME.EXT" as the 11 bytes of a directory entry.
pub fn short_bytes(name: &str) -> [u8; 11] {
    let mut bytes = [b' '; 11];
    let (base, extension) = match name {
        "." | ".." => (name, ""),
        _ => name.rsplit_once('.').unwrap_or((name, "")),
    };
    for (index, byte) in base.bytes().take(8).enumerate() {
        bytes[index] = byte.to_ascii_uppercase();
    }
    for (index, byte) in extension.bytes().take(3).enumerate() {
        bytes[8 + index] = byte.to_ascii_uppercase();
    }
    bytes
}

#[cfg(test)]
mod test {
    use super::*;

    fn path(text: &str) -> Vec<String> {
        crate::card_folder::components(text)
    }

    fn put(volume: &mut dyn Volume, file: &str, data: &[u8]) {
        volume.replace(&path(file), data).unwrap();
        assert_eq!(volume.read_all(&path(file)).unwrap(), data);
    }

    fn image(megabytes: usize, kind: fatfs::FatType) -> Box<dyn Volume> {
        let mut disc = io::Cursor::new(vec![0; megabytes << 20]);
        let options = fatfs::FormatVolumeOptions::new().fat_type(kind).bytes_per_cluster(512);
        fatfs::format_volume(&mut disc, options).unwrap();
        from_image(disc.into_inner())
    }

    /// The same files in a folder and in images: what each holds, and where its sectors say it is.
    #[test]
    fn the_items_of_a_folder_and_of_images() {
        let folder = std::env::temp_dir().join(format!("bemu_volume_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let content: Vec<u8> = (0..3000u32).map(|i| (i / 7) as u8).collect();
        for mut volume in [
            open(&folder, FolderWrites::Refused).unwrap(),
            image(1, fatfs::FatType::Fat12),
            image(8, fatfs::FatType::Fat16),
            image(40, fatfs::FatType::Fat32),
        ] {
            volume.create_dir(&path("Games")).unwrap();
            put(&mut *volume, "Games/A game with a long name.dsk", &content);
            put(&mut *volume, "boot.hfe", b"boot");
            volume.refresh().unwrap();
            let mut items = volume.items().unwrap();
            items.sort_by_key(|item| item.path.clone());
            let names: Vec<_> = items.iter().map(|item| (item.path.join("/"), item.folder, item.len)).collect();
            let expected = [("Games", true, 0), ("Games/A game with a long name.dsk", false, 3000), ("boot.hfe", false, 4)];
            assert_eq!(names, expected.map(|(name, folder, len)| (name.to_owned(), folder, len)));
            // the file is where its first cluster is
            let sectors = volume.capacity();
            let found = (0..sectors).find(|&number| {
                let mut sector = [0; SECTOR];
                let storage = volume.sectors();
                storage.seek(SeekFrom::Start(number * SECTOR as u64)).unwrap();
                storage.read_exact(&mut sector).unwrap();
                sector[..] == content[..SECTOR]
            });
            assert!(found.is_some() && items[1].first_cluster > 2);
        }
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(from_image(vec![0; 1 << 20]).items().is_err());
    }

    #[test]
    fn an_image_made_from_a_folder() {
        let folder = std::env::temp_dir().join(format!("bemu_volume_image_{}", std::process::id()));
        std::fs::create_dir_all(folder.join("card/Some folder")).unwrap();
        std::fs::write(folder.join("card/Some folder/a long name.txt"), vec![7; 10_000]).unwrap();
        let image = folder.join("disc.img");
        image_of_folder(&image, &folder.join("card"), 600_000).unwrap();
        let mut volume = open(&image, FolderWrites::Refused).unwrap();
        assert_eq!(volume.capacity(), 600_000);
        assert_eq!(volume.read_all(&path("Some folder/a long name.txt")).unwrap(), vec![7; 10_000]);
        assert_eq!(volume.query().unwrap().2, 0x0c);
        drop(volume);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    /// What a program gives as a name leads nowhere else than in the folder, and takes no other
    /// file's place.
    #[test]
    fn a_folder_is_not_left_by_a_name() {
        let folder = std::env::temp_dir().join(format!("bemu_volume_out_{}", std::process::id()));
        let card = folder.join("card");
        std::fs::create_dir_all(&card).unwrap();
        std::fs::write(folder.join("EVIL.TXT"), b"the user's").unwrap();
        for name in ["A.TXT", "B.TXT"] {
            std::fs::write(card.join(name), name).unwrap();
        }
        let mut volume = open(&card, FolderWrites::Kept).unwrap();
        let named = |name: &str| vec![name.to_owned()];
        let absolute = folder.join("EVIL.TXT").display().to_string();
        for out in ["../EVIL.TXT", "..", "..\\EVIL.TXT", "", &absolute] {
            assert!(volume.rename(&named("A.TXT"), &named(out)).is_err(), "{out}");
            assert!(volume.create(&named(out)).is_err(), "{out}");
            assert!(volume.lookup(&named(out)).is_none(), "{out}");
        }
        assert!(volume.rename(&named("A.TXT"), &named("B.TXT")).is_err());
        volume.rename(&named("A.TXT"), &named("C.TXT")).unwrap();
        drop(volume);
        assert_eq!(std::fs::read(folder.join("EVIL.TXT")).unwrap(), b"the user's");
        assert_eq!(std::fs::read(card.join("B.TXT")).unwrap(), b"B.TXT");
        assert_eq!(std::fs::read(card.join("C.TXT")).unwrap(), b"A.TXT");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_folder_that_refuses_writes() {
        let folder = std::env::temp_dir().join(format!("bemu_volume_ro_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut volume = open(&folder, FolderWrites::Refused).unwrap();
        assert!(volume.sectors().write_all(&[0; SECTOR]).is_err());
        drop(volume);
        // one that takes them says what it cannot keep: here a file made longer in its cluster
        std::fs::write(folder.join("file.txt"), b"text").unwrap();
        let mut volume = open(&folder, FolderWrites::Kept).unwrap();
        let mut write = |file_sector: u64| {
            let item = volume.items().unwrap().remove(0);
            let first = (0..volume.capacity()).find(|&number| {
                let mut sector = [0; SECTOR];
                volume.sectors().seek(SeekFrom::Start(number * SECTOR as u64)).unwrap();
                volume.sectors().read_exact(&mut sector).unwrap();
                sector.starts_with(b"te") && item.len == 4
            });
            let place = (first.unwrap() + file_sector) * SECTOR as u64;
            volume.sectors().seek(SeekFrom::Start(place)).unwrap();
            volume.sectors().write_all(&[b't'; SECTOR]).unwrap();
            volume.refresh()
        };
        assert!(write(1).unwrap_err().to_string().contains("image"));
        assert!(write(0).is_ok(), "in the file");
        assert_eq!(std::fs::read(folder.join("file.txt")).unwrap(), b"tttt");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
