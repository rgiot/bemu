//! The source lines a program was assembled from: which one each address comes from. basm says it
//! (its source map), and puts it in the snapshots it makes (the `SRCL` chunk, whose format is
//! `RawSourceMap::snapshot_chunk`'s, in cpclib-asm).

use std::collections::BTreeMap;
use std::path::Path;

/// The code of the snapshot chunk.
pub const CHUNK: &str = "SRCL";

/// The name of a source that is in no file.
pub const UNSAVED: &str = "source.asm";

const VERSION: u8 = 1;
const PLAIN: u8 = 0;
const LZ4: u8 = 1;
/// The longest content unpacked: more than the lines of a program that fills a CPC's memory.
const LONGEST: u32 = 64 << 20;

/// The bytes a line was assembled to: one of its instructions, or its data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// Its file, in [`SourceLines::files`].
    pub file: u16,
    /// From 1.
    pub line: u32,
    pub address: u16,
    pub len: u16,
    /// The RAM page (0: the base 64K).
    pub page: u8,
    /// The first of the bytes: another one there now, and the program is not in memory.
    pub first: u8,
}

/// The lines of a program.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceLines {
    pub files: Vec<String>,
    /// By address.
    rows: Vec<Row>,
}

impl SourceLines {
    pub fn new(files: Vec<String>, mut rows: Vec<Row>) -> Self {
        rows.retain(|row| row.len > 0 && usize::from(row.file) < files.len());
        rows.sort_by_key(|row| row.address);
        Self { files, rows }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The file and the line (from 1) of the instruction at `address`, `read` giving the bytes the
    /// Z80 sees.
    pub fn at(&self, address: u16, read: impl Fn(u16) -> u8) -> Option<(&str, usize)> {
        let end = self.rows.partition_point(|row| row.address <= address);
        self.rows[..end]
            .iter()
            .rev()
            .filter(|row| address - row.address < row.len)
            .find(|row| read(row.address) == row.first)
            .map(|row| (self.files[usize::from(row.file)].as_str(), row.line as usize))
    }

    /// The lines with code of the files `is` says, each with the first of its instructions wherever
    /// it is assembled: once, or at each use of its macro (one after the other, they are one place).
    pub fn starts(&self, is: impl Fn(&str) -> bool) -> BTreeMap<usize, Vec<Row>> {
        let of: Vec<bool> = self.files.iter().map(|file| is(file)).collect();
        let mut starts: BTreeMap<usize, Vec<Row>> = BTreeMap::new();
        let mut ends = BTreeMap::new();
        for row in self.rows.iter().filter(|row| of[usize::from(row.file)]) {
            let line = row.line as usize;
            let end = u32::from(row.address) + u32::from(row.len);
            if ends.insert((row.file, line), end) != Some(row.address.into()) {
                starts.entry(line).or_default().push(*row);
            }
        }
        starts
    }

    /// The files found in `folder` are the ones there.
    pub fn found_in(mut self, folder: &Path) -> Self {
        for file in &mut self.files {
            let there = folder.join(&*file);
            if there.is_file() {
                *file = there.to_string_lossy().into_owned();
            }
        }
        self
    }

    /// The data of the snapshot chunk, or `None` when there is nothing to say. The files are named
    /// from the folder they are all in: the snapshot may be given to others.
    pub fn to_chunk(&self) -> Option<Vec<u8>> {
        self.packed(&from_their_folder(&self.files))
    }

    /// [`Self::to_chunk`] with the files as they are named here: for bemu itself.
    pub fn to_data(&self) -> Option<Vec<u8>> {
        self.packed(&self.files)
    }

    fn packed(&self, files: &[String]) -> Option<Vec<u8>> {
        if self.is_empty() {
            return None;
        }
        let mut content = Vec::new();
        content.extend((files.len() as u16).to_le_bytes());
        for file in files {
            content.extend((file.len() as u16).to_le_bytes());
            content.extend(file.as_bytes());
        }
        let rows = &self.rows;
        content.extend((rows.len() as u32).to_le_bytes());
        content.extend(rows.iter().flat_map(|row| row.file.to_le_bytes()));
        // a line and an address: the difference with the row before, which packs better
        let mut before = 0;
        content.extend(rows.iter().flat_map(|row| {
            row.line.wrapping_sub(std::mem::replace(&mut before, row.line)).to_le_bytes()
        }));
        let mut before = 0;
        content.extend(rows.iter().flat_map(|row| {
            row.address.wrapping_sub(std::mem::replace(&mut before, row.address)).to_le_bytes()
        }));
        content.extend(rows.iter().flat_map(|row| row.len.to_le_bytes()));
        content.extend(rows.iter().map(|row| row.page));
        content.extend(rows.iter().map(|row| row.first));
        let packed = lz4_flex::block::compress_prepend_size(&content);
        let (packing, content) = if packed.len() < content.len() { (LZ4, packed) } else { (PLAIN, content) };
        Some([vec![VERSION, packing], content].concat())
    }

    /// The lines of a chunk's `data` (`None`: damaged, or of a later version).
    pub fn from_chunk(data: &[u8]) -> Option<Self> {
        let (&[version, packing], content) = data.split_first_chunk()?;
        if version != VERSION {
            return None;
        }
        let unpacked;
        let content = match packing {
            PLAIN => content,
            LZ4 => {
                let length = Reader(content).u32().filter(|length| *length <= LONGEST)?;
                unpacked = lz4_flex::block::decompress(&content[4..], length as usize).ok()?;
                &unpacked
            }
            _ => return None,
        };
        let mut data = Reader(content);
        let files = (0..data.u16()?)
            .map(|_| {
                let len = data.u16()?;
                Some(String::from_utf8_lossy(data.take(len.into())?).into_owned())
            })
            .collect::<Option<Vec<_>>>()?;
        let count = data.u32()? as usize;
        let mut column = |size: usize| data.take(count.checked_mul(size)?).map(Reader);
        let (mut of_files, mut lines, mut addresses) = (column(2)?, column(4)?, column(2)?);
        let (mut lens, pages, firsts) = (column(2)?, column(1)?, column(1)?);
        let (mut line, mut address) = (0u32, 0u16);
        let rows = pages.0.iter().zip(firsts.0).map(|(&page, &first)| {
            line = line.wrapping_add(lines.u32()?);
            address = address.wrapping_add(addresses.u16()?);
            Some(Row { file: of_files.u16()?, line, address, len: lens.u16()?, page, first })
        });
        let rows = rows.collect::<Option<Vec<_>>>()?;
        Some(Self::new(files, rows))
    }
}

/// Whether `named`, a file of [`SourceLines`], is `file` (`None`: a source in no file).
pub fn is_file(named: &str, file: Option<&Path>) -> bool {
    match file {
        Some(file) => file.ends_with(named) || is_same(Path::new(named), file),
        None => named == UNSAVED,
    }
}

/// Whether the two files are one, by way of a link (a Mac's `/var` is `/private/var`).
fn is_same(one: &Path, other: &Path) -> bool {
    one.is_absolute()
        && one.file_name() == other.file_name()
        && one
            .canonicalize()
            .is_ok_and(|one| other.canonicalize().is_ok_and(|other| one == other))
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, left) = self.0.split_at_checked(len)?;
        self.0 = left;
        Some(taken)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

/// `files` from the folder that has them all; their names only when they share none.
fn from_their_folder(files: &[String]) -> Vec<String> {
    let folder = |file: &str| Path::new(file).parent().map(Path::to_owned).unwrap_or_default();
    let mut shared = files.first().map(|file| folder(file)).unwrap_or_default();
    while !files.iter().all(|file| Path::new(file).starts_with(&shared)) {
        if !shared.pop() {
            break;
        }
    }
    files
        .iter()
        .map(|file| {
            let file = Path::new(file);
            let from = file.strip_prefix(&shared).unwrap_or(file);
            let from = if from.is_absolute() { Path::new(file.file_name().unwrap_or_default()) } else { from };
            from.to_string_lossy().replace('\\', "/")
        })
        .collect()
}

#[cfg(test)]
mod test {
    use super::*;

    fn lines() -> SourceLines {
        let row = |file, line, address, len, first| Row { file, line, address, len, page: 0, first };
        SourceLines::new(
            vec!["/home/me/demo/main.asm".into(), "/home/me/demo/lib/end.asm".into()],
            vec![row(1, 2, 0x4003, 1, 0xC9), row(0, 3, 0x4000, 3, 0xCD), row(0, 9, 0x5000, 0, 0)],
        )
    }

    #[test]
    fn an_address_has_its_line() {
        let lines = lines();
        let memory = |address: u16| [0xCD, 0x06, 0xBB, 0xC9][usize::from(address & 3)];
        assert_eq!(lines.at(0x4000, memory), Some(("/home/me/demo/main.asm", 3)));
        assert_eq!(lines.at(0x4002, memory), Some(("/home/me/demo/main.asm", 3)));
        assert_eq!(lines.at(0x4003, memory), Some(("/home/me/demo/lib/end.asm", 2)));
        assert_eq!(lines.at(0x4004, memory), None);
        assert_eq!(lines.at(0x3FFF, memory), None);
        // another program there
        assert_eq!(lines.at(0x4000, |_| 0), None);
    }

    /// A line of several instructions starts at its first one; a macro's, at each use.
    #[test]
    fn a_line_has_its_addresses() {
        let row = |file, line, address| Row {
            file,
            line,
            address,
            len: 1,
            page: 0,
            first: 0,
        };
        let lines = SourceLines::new(
            vec!["main.asm".into(), "end.asm".into()],
            vec![
                row(0, 4, 0x4002),
                row(0, 4, 0x4001),
                row(1, 4, 0x4000),
                row(0, 9, 0x4003),
                row(0, 4, 0x4004),
            ],
        );
        let starts = lines.starts(|file| file == "main.asm");
        let starts: Vec<_> = starts
            .iter()
            .map(|(line, rows)| {
                (
                    *line,
                    rows.iter().map(|row| row.address).collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(starts, [(4, vec![0x4001, 0x4004]), (9, vec![0x4003])]);
        assert!(lines.starts(|_| false).is_empty());
    }

    /// The chunk basm makes of `inc a : dec a`, then `ret` of a file included.
    #[test]
    fn a_chunk_of_basm_is_read() {
        let mut data = vec![1, 0, 2, 0, 8, 0];
        data.extend(b"main.asm");
        data.extend([11, 0]);
        data.extend(b"lib/end.asm");
        data.extend([3, 0, 0, 0]);
        data.extend([0, 0, 0, 0, 1, 0]);
        data.extend([3, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
        data.extend([0x00, 0x40, 1, 0, 1, 0]);
        data.extend([1, 0, 1, 0, 1, 0]);
        data.extend([0, 0, 0, 0x3C, 0x3D, 0xC9]);
        let lines = SourceLines::from_chunk(&data).unwrap();
        let memory = |address: u16| [0x3C, 0x3D, 0xC9][usize::from(address - 0x4000)];
        assert_eq!(lines.at(0x4001, memory), Some(("main.asm", 3)));
        assert_eq!(lines.at(0x4002, memory), Some(("lib/end.asm", 2)));
    }

    #[test]
    fn a_long_program_is_packed() {
        let row = |n: u16| Row { file: 0, line: 10 + u32::from(n), address: 0x4000 + n, len: 1, page: 0, first: 0 };
        let lines = SourceLines::new(vec!["main.asm".into()], (0..2000).map(row).collect());
        let chunk = lines.to_chunk().unwrap();
        assert!(chunk.len() < 1000, "{}", chunk.len());
        assert_eq!(SourceLines::from_chunk(&chunk), Some(lines));
    }

    /// The snapshot does not say the author's folders.
    #[test]
    fn a_chunk_is_read_back() {
        let chunk = lines().to_chunk().unwrap();
        let read = SourceLines::from_chunk(&chunk).unwrap();
        assert_eq!(read.files, ["main.asm", "lib/end.asm"]);
        assert_eq!(read.rows, lines().rows);
        assert_eq!(SourceLines::from_chunk(&chunk[..chunk.len() - 1]), None);
        assert_eq!(SourceLines::from_chunk(&[2, 0]), None);
        // a length that lies
        assert_eq!(SourceLines::from_chunk(&[1, 1, 255, 255, 255, 255, 0]), None);
        assert_eq!(SourceLines::default().to_chunk(), None);
        assert!(is_file("lib/end.asm", Some(Path::new("/elsewhere/lib/end.asm"))));
        assert!(!is_file("end.asm", Some(Path::new("/elsewhere/lib/bend.asm"))));
        assert!(is_file(UNSAVED, None) && !is_file("main.asm", None));
    }
}
