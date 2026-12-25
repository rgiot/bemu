//! A folder of the host's as the sectors of a memory card or of a USB key: a FAT32 disc made up
//! from its files, for the programs that read the sectors themselves (SymbOS's M4 driver, the HxC
//! manager through a Gotek) rather than the files. The folder is what holds them: the disc itself
//! is read only, but it says which file a sector is of ([`Image::place`]).
//!
//! The disc: a partition table (sector 0), and from sector 2048 one FAT32 partition whose
//! directories are built in memory and whose files' clusters are read from the files when they
//! are asked for.

use std::path::{Path, PathBuf};

const SECTOR: usize = 512;
/// Where the partition starts.
const PARTITION: u64 = 2048;
/// The partition's reserved sectors: the boot sector (0, its copy at 6), FSInfo (1, its copy 7).
const RESERVED: u64 = 32;
/// Below this many clusters, a FAT is not FAT32: the disc is made at least that big.
const FAT32_CLUSTERS: u32 = 65_600;
/// The clusters left free after the files.
const SPARE_CLUSTERS: u32 = 2048;
/// The date and time of the files: 2025-01-31, 12:00.
const DATE: u16 = ((2025 - 1980) << 9) | (1 << 5) | 31;
const TIME: u16 = 12 << 11;
const END_OF_CHAIN: u32 = 0x0fff_ffff;

/// A file or a directory of the disc.
pub enum Node {
    Dir {
        name: String,
        children: Vec<Node>,
    },
    File {
        name: String,
        len: u64,
        path: PathBuf,
    },
}

impl Node {
    fn name(&self) -> &str {
        match self {
            Self::Dir { name, .. } | Self::File { name, .. } => name,
        }
    }
}

/// What clusters hold: a directory's entries, a file's data.
enum Content {
    Dir(Vec<u8>),
    /// The file's index in [`Image::files`].
    File(usize),
}

/// A file of the disc, as its directory says it.
pub struct File {
    pub path: PathBuf,
    pub name: String,
    /// Its 8.3 name, padded with spaces.
    pub short: [u8; 11],
    /// 0 for an empty file.
    pub first_cluster: u32,
    pub len: u64,
}

/// A file a program added ([`Image::added_files`]), and the sectors it is in.
pub struct Added {
    pub name: String,
    pub bytes: Vec<u8>,
    pub sectors: Vec<u64>,
}

/// Clusters `first..first + count`, and what they hold.
struct Extent {
    first: u32,
    count: u32,
    content: Content,
}

/// The disc.
pub struct Image {
    sectors_per_cluster: u32,
    clusters: u32,
    fat_sectors: u64,
    /// The FAT: the next cluster of each.
    fat: Vec<u32>,
    extents: Vec<Extent>,
    files: Vec<File>,
    /// Its name, padded with spaces.
    label: [u8; 11],
}

impl Image {
    /// The disc `label` (11 characters at most) of the files `root` (the root directory's).
    pub fn new(label: &str, root: Vec<Node>) -> Self {
        Self::with_clusters(label, root, 1)
    }

    /// The same, its clusters of `sectors_per_cluster` sectors (a power of 2) or more.
    pub fn with_clusters(label: &str, root: Vec<Node>, sectors_per_cluster: u32) -> Self {
        // big clusters only for big cards: the FAT is in memory
        let bytes: u64 = size(&root);
        let mut sectors_per_cluster = sectors_per_cluster;
        while bytes / (SECTOR as u64 * u64::from(sectors_per_cluster)) > 2_000_000
            && sectors_per_cluster < 64
        {
            sectors_per_cluster *= 2;
        }
        let mut image = Self {
            sectors_per_cluster,
            clusters: 0,
            fat_sectors: 0,
            fat: vec![0x0fff_fff8, END_OF_CHAIN],
            extents: Vec::new(),
            files: Vec::new(),
            label: [b' '; 11],
        };
        for (to, from) in image.label.iter_mut().zip(label.bytes()) {
            *to = from;
        }
        image.place_dir(&root, 0, true);
        let used = image.fat.len() as u32 - 2;
        image.clusters = (used + SPARE_CLUSTERS).max(FAT32_CLUSTERS);
        image.fat.resize(image.clusters as usize + 2, 0);
        image.fat_sectors = (u64::from(image.clusters) + 2).div_ceil((SECTOR / 4) as u64);
        image
    }

    fn cluster_bytes(&self) -> u64 {
        u64::from(self.sectors_per_cluster) * SECTOR as u64
    }

    /// `count` clusters, chained: the first (0 for none).
    fn allocate(&mut self, count: u32, content: Content) -> u32 {
        if count == 0 {
            return 0;
        }
        let first = self.fat.len() as u32;
        for cluster in first..first + count {
            self.fat.push(if cluster + 1 == first + count {
                END_OF_CHAIN
            } else {
                cluster + 1
            });
        }
        self.extents.push(Extent {
            first,
            count,
            content,
        });
        first
    }

    /// A directory, its files and directories: its first cluster.
    fn place_dir(&mut self, children: &[Node], parent: u32, root: bool) -> u32 {
        let names = short_names(children);
        let entries = usize::from(!root) * 2
            // (its label, and a place free: a program adding a file does not extend it)
            + usize::from(root) * 2
            + names
                .iter()
                .map(|(_, long)| long.as_deref().map_or(0, lfn_entries) + 1)
                .sum::<usize>();
        let count = ((entries * 32) as u64)
            .div_ceil(self.cluster_bytes())
            .max(1) as u32;
        let first = self.allocate(count, Content::Dir(Vec::new()));
        let index = self.extents.len() - 1;
        let mut dir = Vec::with_capacity(entries * 32);
        if root {
            dir.extend(entry(self.label, 0x08, 0, 0, 0));
        } else {
            dir.extend(entry(*b".          ", 0x10, 0, first, 0));
            dir.extend(entry(*b"..         ", 0x10, 0, parent, 0));
        }
        for (node, (short, long)) in children.iter().zip(&names) {
            let (attributes, cluster, len) = match node {
                Node::Dir { children, .. } => (
                    0x10,
                    self.place_dir(children, if root { 0 } else { first }, false),
                    0,
                ),
                Node::File { name, len, path } => {
                    let count = len.div_ceil(self.cluster_bytes()) as u32;
                    let first_cluster = self.allocate(count, Content::File(self.files.len()));
                    self.files.push(File {
                        path: path.clone(),
                        name: name.clone(),
                        short: short.0,
                        first_cluster,
                        len: *len,
                    });
                    (0x20, first_cluster, *len as u32)
                }
            };
            if let Some(long) = long {
                dir.extend(lfn(long, &short.0));
            }
            dir.extend(entry(short.0, attributes, short.1, cluster, len));
        }
        self.extents[index].content = Content::Dir(dir);
        first
    }

    /// Sector `lba`, the files' data read by `read` (a file, an offset, where it goes).
    pub fn sector(
        &self,
        lba: u64,
        read: &mut dyn FnMut(&Path, u64, &mut [u8]),
    ) -> [u8; SECTOR] {
        let mut sector = [0u8; SECTOR];
        let total = self.partition_sectors();
        if lba == 0 {
            // the partition table: one FAT32 (LBA) partition
            let p = &mut sector[0x1be..0x1ce];
            p[1..4].copy_from_slice(&[0xfe, 0xff, 0xff]);
            p[4] = 0x0c;
            p[5..8].copy_from_slice(&[0xfe, 0xff, 0xff]);
            p[8..12].copy_from_slice(&(PARTITION as u32).to_le_bytes());
            p[12..16].copy_from_slice(&(total as u32).to_le_bytes());
            sector[510..].copy_from_slice(&[0x55, 0xaa]);
            return sector;
        }
        if lba < PARTITION || lba >= PARTITION + total {
            return sector;
        }
        let s = lba - PARTITION;
        let data = RESERVED + 2 * self.fat_sectors;
        match s {
            0 | 6 => self.boot_sector(&mut sector),
            1 | 7 => self.fs_info(&mut sector),
            2 | 8 => sector[510..].copy_from_slice(&[0x55, 0xaa]),
            _ if s < RESERVED => {}
            _ if s < data => {
                let first = ((s - RESERVED) % self.fat_sectors) as usize * (SECTOR / 4);
                for (i, chunk) in sector.chunks_mut(4).enumerate() {
                    let next = self.fat.get(first + i).copied().unwrap_or(0);
                    chunk.copy_from_slice(&next.to_le_bytes());
                }
            }
            _ => {
                let Some((extent, offset)) = self.extent(s - data) else {
                    return sector;
                };
                match &extent.content {
                    Content::Dir(bytes) => {
                        let start = (offset as usize).min(bytes.len());
                        let end = (start + SECTOR).min(bytes.len());
                        sector[..end - start].copy_from_slice(&bytes[start..end]);
                    }
                    Content::File(file) => read(&self.files[*file].path, offset, &mut sector),
                }
            }
        }
        sector
    }

    /// What holds sector `relative` of the clusters' area, and where in it.
    fn extent(&self, relative: u64) -> Option<(&Extent, u64)> {
        let spc = u64::from(self.sectors_per_cluster);
        let cluster = u32::try_from(relative / spc).ok()?.checked_add(2)?;
        let index = self.extents.partition_point(|e| e.first + e.count <= cluster);
        let extent = self.extents.get(index).filter(|e| e.first <= cluster)?;
        Some((extent, (u64::from(cluster - extent.first) * spc + relative % spc) * SECTOR as u64))
    }

    /// The file sector `lba` holds a part of, and where in it (past its end, maybe, in its last
    /// cluster). `None`: a directory, the FAT, nothing.
    pub fn place(&self, lba: u64) -> Option<(&File, u64)> {
        let relative = lba.checked_sub(PARTITION + RESERVED + 2 * self.fat_sectors)?;
        match self.extent(relative)? {
            (Extent { content: Content::File(file), .. }, offset) => Some((&self.files[*file], offset)),
            _ => None,
        }
    }

    /// The files a program added to the root directory, as the disc now reads by `sector` (what it
    /// wrote, over [`Self::sector`]): their names and what they hold. One without all its
    /// clusters, or on those of another, is not one; nor is one bigger than `most` bytes.
    pub fn added_files(&self, sector: &dyn Fn(u64) -> [u8; SECTOR], most: usize) -> Vec<Added> {
        let Some(Extent { first, count, content: Content::Dir(before) }) = self.extents.first() else {
            return Vec::new();
        };
        let data = PARTITION + RESERVED + 2 * self.fat_sectors;
        let spc = u64::from(self.sectors_per_cluster);
        let cluster_sectors = |cluster: u32| (0..spc).map(move |s| data + u64::from(cluster - 2) * spc + s);
        let next = |cluster: u32| {
            let entry = cluster as usize * 4;
            let fat = sector(PARTITION + RESERVED + (entry / SECTOR) as u64);
            u32::from_le_bytes(std::array::from_fn(|i| fat[entry % SECTOR + i])) & 0x0fff_ffff
        };
        let directory: Vec<u8> = (*first..first + count).flat_map(cluster_sectors).flat_map(sector).collect();
        let mut added = Vec::new();
        for entry in directory.chunks(32).skip(before.len() / 32).take_while(|entry| entry[0] != 0) {
            // (erased, a part of a long name, a directory, the label)
            if entry[0] == 0xe5 || entry[11] & 0x18 != 0 {
                continue;
            }
            let Some(name) = name_of(entry) else {
                continue;
            };
            let len = u32::from_le_bytes([entry[28], entry[29], entry[30], entry[31]]) as usize;
            let mut cluster = u32::from(u16::from_le_bytes([entry[20], entry[21]])) << 16
                | u32::from(u16::from_le_bytes([entry[26], entry[27]]));
            if len > most {
                continue;
            }
            let (mut bytes, mut sectors) = (Vec::new(), Vec::new());
            while bytes.len() < len && self.fat.get(cluster as usize) == Some(&0) {
                sectors.extend(cluster_sectors(cluster));
                bytes.extend(cluster_sectors(cluster).flat_map(sector));
                cluster = next(cluster);
            }
            if bytes.len() >= len && (len == 0 || cluster >= 0x0fff_fff8) {
                bytes.truncate(len);
                added.push(Added { name, bytes, sectors });
            }
        }
        added
    }

    /// Sector `lba` is of the FAT or of the root directory: what changes when a file is added there.
    pub fn lists_files(&self, lba: u64) -> bool {
        let table = PARTITION + RESERVED;
        let data = table + 2 * self.fat_sectors;
        let root = self.extents.first().map_or(0, |root| u64::from(root.count) * u64::from(self.sectors_per_cluster));
        (table..data + root).contains(&lba)
    }

    /// Sector `lba` says how many clusters are free: a hint.
    pub fn is_hint(&self, lba: u64) -> bool {
        lba == PARTITION + 1 || lba == PARTITION + 7
    }

    /// The files, in the order of the directories.
    pub fn files(&self) -> &[File] {
        &self.files
    }

    /// The sectors of the whole disc.
    pub fn sectors(&self) -> u64 {
        PARTITION + self.partition_sectors()
    }

    fn partition_sectors(&self) -> u64 {
        RESERVED
            + 2 * self.fat_sectors
            + u64::from(self.clusters) * u64::from(self.sectors_per_cluster)
    }

    fn boot_sector(&self, s: &mut [u8; SECTOR]) {
        s[..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
        s[3..11].copy_from_slice(b"MSWIN4.1");
        s[11..13].copy_from_slice(&(SECTOR as u16).to_le_bytes());
        s[13] = self.sectors_per_cluster as u8;
        s[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
        s[16] = 2;
        s[21] = 0xf8;
        s[24..26].copy_from_slice(&63u16.to_le_bytes());
        s[26..28].copy_from_slice(&255u16.to_le_bytes());
        s[28..32].copy_from_slice(&(PARTITION as u32).to_le_bytes());
        s[32..36].copy_from_slice(&(self.partition_sectors() as u32).to_le_bytes());
        s[36..40].copy_from_slice(&(self.fat_sectors as u32).to_le_bytes());
        s[44..48].copy_from_slice(&2u32.to_le_bytes());
        s[48..50].copy_from_slice(&1u16.to_le_bytes());
        s[50..52].copy_from_slice(&6u16.to_le_bytes());
        s[64] = 0x80;
        s[66] = 0x29;
        s[67..71].copy_from_slice(&0xbe4d_0004u32.to_le_bytes());
        s[71..82].copy_from_slice(&self.label);
        s[82..90].copy_from_slice(b"FAT32   ");
        s[510..].copy_from_slice(&[0x55, 0xaa]);
    }

    fn fs_info(&self, s: &mut [u8; SECTOR]) {
        let used = self.fat.iter().skip(2).filter(|&&next| next != 0).count() as u32;
        s[..4].copy_from_slice(&0x4161_5252u32.to_le_bytes());
        s[484..488].copy_from_slice(&0x6141_7272u32.to_le_bytes());
        s[488..492].copy_from_slice(&(self.clusters - used).to_le_bytes());
        s[492..496].copy_from_slice(&(used + 2).to_le_bytes());
        s[508..].copy_from_slice(&0xaa55_0000u32.to_le_bytes());
    }
}

/// The bytes of the files, roughly: the size of the clusters to come.
fn size(nodes: &[Node]) -> u64 {
    nodes
        .iter()
        .map(|node| match node {
            Node::Dir { children, .. } => 4096 + size(children),
            Node::File { len, .. } => len + SECTOR as u64,
        })
        .sum()
}

/// A directory entry.
fn entry(name: [u8; 11], attributes: u8, case: u8, cluster: u32, len: u32) -> [u8; 32] {
    let mut e = [0u8; 32];
    e[..11].copy_from_slice(&name);
    e[11] = attributes;
    e[12] = case;
    e[14..16].copy_from_slice(&TIME.to_le_bytes());
    e[16..18].copy_from_slice(&DATE.to_le_bytes());
    e[18..20].copy_from_slice(&DATE.to_le_bytes());
    e[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    e[22..24].copy_from_slice(&TIME.to_le_bytes());
    e[24..26].copy_from_slice(&DATE.to_le_bytes());
    e[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
    e[28..32].copy_from_slice(&len.to_le_bytes());
    e
}

fn short_char(c: char) -> Option<u8> {
    match c {
        'A'..='Z' | '0'..='9' => Some(c as u8),
        '!' | '#' | '$' | '%' | '&' | '\'' | '(' | ')' | '-' | '@' | '^' | '_' | '`' | '{'
        | '}' | '~' => Some(c as u8),
        _ => None,
    }
}

/// The name of a directory entry, `None` when it has characters no 8.3 name has.
fn name_of(entry: &[u8]) -> Option<String> {
    let part = |bytes: &[u8]| {
        let text = std::str::from_utf8(bytes).ok()?.trim_end_matches(' ').to_owned();
        text.chars().all(|c| short_char(c).is_some()).then_some(text)
    };
    match (part(&entry[..8])?, part(&entry[8..11])?) {
        (base, _) if base.is_empty() => None,
        (base, ext) if ext.is_empty() => Some(base),
        (base, ext) => Some(format!("{base}.{ext}")),
    }
}

/// `name` as an 8.3 name if it is one (whatever its case: the case flags say which parts are in
/// lower case).
fn as_short(name: &str) -> Option<ShortName> {
    let (base, ext) = match name.rsplit_once('.') {
        Some((base, ext)) => (base, Some(ext)),
        None => (name, None),
    };
    let ext = ext.unwrap_or("");
    if base.is_empty() || base.len() > 8 || ext.len() > 3 || (name.ends_with('.')) {
        return None;
    }
    let mut short = [b' '; 11];
    let mut case = 0;
    for (part, start, flag) in [(base, 0, 0x08), (ext, 8, 0x10)] {
        let lower = part.chars().any(|c| c.is_ascii_lowercase());
        let upper = part.chars().any(|c| c.is_ascii_uppercase());
        if lower && upper {
            return None;
        }
        if lower {
            case |= flag;
        }
        for (i, c) in part.chars().enumerate() {
            short[start + i] = short_char(c.to_ascii_uppercase())?;
        }
    }
    Some((short, case))
}

/// An 8.3 name (as a directory entry has it) and its case flags.
type ShortName = ([u8; 11], u8);

/// The 8.3 names of the files of a directory, and their long names when they are not 8.3 ones.
fn short_names(nodes: &[Node]) -> Vec<(ShortName, Option<String>)> {
    let mut taken = std::collections::HashSet::new();
    // the next number to try after a start of a name: those before it are taken
    let mut next = std::collections::HashMap::new();
    nodes
        .iter()
        .map(|node| {
            let name = node.name();
            if let Some(short) = as_short(name).filter(|(short, _)| !taken.contains(short)) {
                taken.insert(short.0);
                return (short, None);
            }
            let (base, ext) = match name.rsplit_once('.') {
                Some((base, ext)) if !base.is_empty() => (base, ext),
                _ => (name, ""),
            };
            let clean = |part: &str, max: usize| -> Vec<u8> {
                part.chars()
                    .filter_map(|c| short_char(c.to_ascii_uppercase()))
                    .take(max)
                    .collect()
            };
            let ext = clean(ext, 3);
            let base = clean(base, 8);
            // (six characters are left before a `~1`, fewer before a longer number)
            let start = (base[..base.len().min(6)].to_vec(), ext.clone());
            for n in next.get(&start).copied().unwrap_or(1u32).. {
                let tail = format!("~{n}");
                let keep = base.len().min(8 - tail.len());
                let mut short = [b' '; 11];
                short[..keep].copy_from_slice(&base[..keep]);
                short[keep..keep + tail.len()].copy_from_slice(tail.as_bytes());
                short[8..8 + ext.len()].copy_from_slice(&ext);
                if taken.insert(short) {
                    next.insert(start, n + 1);
                    return ((short, 0), Some(name.to_owned()));
                }
            }
            unreachable!()
        })
        .collect()
}

fn lfn_entries(name: &str) -> usize {
    name.encode_utf16().count().div_ceil(13)
}

/// The long name entries of `name` (before its 8.3 entry `short`).
fn lfn(name: &str, short: &[u8; 11]) -> Vec<u8> {
    let checksum = short
        .iter()
        .fold(0u8, |sum, &c| sum.rotate_right(1).wrapping_add(c));
    let mut units: Vec<u16> = name.encode_utf16().collect();
    let count = units.len().div_ceil(13);
    if !units.len().is_multiple_of(13) {
        units.push(0);
    }
    units.resize(count * 13, 0xffff);
    let mut bytes = Vec::with_capacity(count * 32);
    for part in (0..count).rev() {
        let mut e = [0u8; 32];
        e[0] = (part + 1) as u8 | if part + 1 == count { 0x40 } else { 0 };
        e[11] = 0x0f;
        e[13] = checksum;
        let chars = &units[part * 13..part * 13 + 13];
        let slots = (1..11)
            .step_by(2)
            .chain((14..26).step_by(2))
            .chain((28..32).step_by(2));
        for (slot, unit) in slots.zip(chars) {
            e[slot..slot + 2].copy_from_slice(&unit.to_le_bytes());
        }
        bytes.extend(e);
    }
    bytes
}

#[cfg(test)]
mod test {
    use super::*;

    fn file(name: &str, len: u64) -> Node {
        Node::File {
            name: name.into(),
            len,
            path: PathBuf::from(name),
        }
    }

    fn le32(s: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(s[at..at + 4].try_into().unwrap())
    }

    /// The partition table, the boot sector, a directory and a file's data where they say.
    #[test]
    fn the_folder_is_a_fat32_disc() {
        let image = Image::new("BEMU M4", vec![
            file("SYMBOS.BIN", 1000),
            Node::Dir {
                name: "symbos".into(),
                children: vec![file("A long name.txt", 3)],
            },
        ]);
        let mut read = |path: &std::path::Path, offset: u64, out: &mut [u8]| {
            out.fill(0);
            out[0] = path.to_string_lossy().len() as u8;
            out[1] = offset as u8 + 1;
        };
        let mbr = image.sector(0, &mut read);
        assert_eq!(mbr[0x1c2], 0x0c);
        let start = u64::from(le32(&mbr, 0x1c6));
        let boot = image.sector(start, &mut read);
        assert_eq!(&boot[82..87], b"FAT32");
        let spc = u64::from(boot[13]);
        let reserved = u64::from(u16::from_le_bytes([boot[14], boot[15]]));
        let fat_size = u64::from(le32(&boot, 36));
        let data = start + reserved + 2 * fat_size;
        assert!(u64::from(le32(&boot, 32)) / spc >= 65_525);
        let root = image.sector(data, &mut read);
        assert_eq!(&root[..11], b"BEMU M4    ");
        assert_eq!(&root[32..43], b"SYMBOS  BIN");
        let first = u64::from(u16::from_le_bytes([root[32 + 26], root[32 + 27]]));
        assert_eq!(le32(&root, 32 + 28), 1000);
        // the file's second sector: its offset 512
        let second = image.sector(data + (first - 2) * spc + 1, &mut read);
        assert_eq!((second[0], second[1]), (10, 1));
        let (place, offset) = image.place(data + (first - 2) * spc + 1).unwrap();
        assert_eq!((place.name.as_str(), &place.short, offset), ("SYMBOS.BIN", b"SYMBOS  BIN", 512));
        assert_eq!((u64::from(place.first_cluster), place.len), (first, 1000));
        assert!(image.place(data).is_none() && image.place(0).is_none() && image.place(u64::MAX).is_none());
        assert_eq!(image.files()[1].path, PathBuf::from("A long name.txt"));
        // its chain in the FAT
        let fat = image.sector(start + reserved, &mut read);
        assert_eq!(le32(&fat, first as usize * 4), first as u32 + 1);
        assert_eq!(le32(&fat, first as usize * 4 + 4), END_OF_CHAIN);
        // the directory, its name in lower case
        assert_eq!(&root[64..75], b"SYMBOS     ");
        assert_eq!((root[64 + 11], root[64 + 12]), (0x10, 0x08));
        let sub = u64::from(u16::from_le_bytes([root[64 + 26], root[64 + 27]]));
        let dir = image.sector(data + (sub - 2) * spc, &mut read);
        assert_eq!(&dir[..11], b".          ");
        // a long name (15 characters: 2 entries, the last first), then its 8.3 name
        assert_eq!((dir[64], dir[96]), (0x42, 0x01));
        assert_eq!(dir[64 + 11], 0x0f);
        assert_eq!(&dir[64 + 1..64 + 5], &[b'x', 0, b't', 0]);
        assert_eq!(&dir[128..139], b"ALONGN~1TXT");
    }

    /// A folder whose names all start alike (the scans of a magazine) is made at once, not in the
    /// square of their number.
    #[test]
    fn many_names_that_start_alike() {
        let nodes: Vec<_> = (0..20_000).map(|n| file(&format!("a long name {n}.dsk"), 1)).collect();
        let start = std::time::Instant::now();
        let names = short_names(&nodes);
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        assert_eq!((&names[8].0 .0, &names[9].0 .0), (b"ALONGN~9DSK", b"ALONG~10DSK"));
        let different: std::collections::HashSet<_> = names.iter().map(|(short, _)| short.0).collect();
        assert_eq!(different.len(), nodes.len());
    }
}
