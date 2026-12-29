//! The PC at the other end of the ULIfAC's serial port, and the author's utility that runs on it,
//! with a folder of the host as the one it works in.
//!
//! The utility's program was not at hand: what it does is read in the card's ROM, which talks to it
//! when no USB key is connected. A command is a byte, then what goes with it:
//!
//! | Byte | With | What it is, what comes back |
//! |---|---|---|
//! | &5A | length, name | CAS IN OPEN: 1, not found; else 0, the 128 bytes of the header, 0, the length (2) |
//! | &5B | | CAS IN CHAR: 0 at the end of the file, else 1 and the byte |
//! | &5D | | CAS TEST EOF: 0 at the end |
//! | &62 | | the part of the ROM that direct mode 2 runs in RAM (&16C bytes), which a program overwrote |
//! | &64 | mode, 0 or 1, letter | |CAT: a text, 0 after it; 1: what follows, once what came is read; letter 1: the disc images |
//! | &65 | | |CD: the folder above |
//! | &66 | length, name | |CD: 1, no such folder |
//! | &67 | length, name | |MG: the disc image of the FDC emulation; 1, not found |
//! | &68 | length, name | |DEL (`*` in it for anything): 1, not found |
//! | &96 | length, name | CAS OUT OPEN |
//! | &97 | type, length, load, entry, the data | CAS OUT DIRECT |
//! | &98 | byte, 0 to 2 | CAS OUT CHAR; 2: CAS OUT CLOSE |
//! | &09 | | |2CPC waits for a file: a byte when there is one |
//! | &04 | | |2CPC has written it |
//! | &02 | | the next 2900 bytes (the microcontroller asks them, in burst mode) |
//!
//! The 2900 bytes are those of the file opened by &5A, of the file |2CPC writes (its name on 12
//! characters, its length, its bytes), or of the disc image |DSK copies: the way to format, the
//! first sector of its format, then each track (its number, its sectors and their gaps and sizes,
//! their numbers, their bytes), and &FF.
//!
//! |2PC says nothing of itself: it waits for a byte, then sends the name, the header, the length and
//! the bytes of a file. The utility has to be told it is what comes ([`Pc::receive_files`]).
//!
//! Assumed: |MG without a name takes the first disc image of the folder; the texts of |CAT, whose
//! columns follow the screen mode; a name without extension is looked for with .BAS and .BIN too, as
//! the ROM does on a key; a file |2PC sends byte by byte ends when none came for two seconds.

use std::collections::VecDeque;

use bemu_media::disc_image::DiscImage;
use bemu_media::volume::Volume;
use cpclib_disc::amsdos::AmsdosHeader;

use crate::pic::RING;

/// What the microcontroller asks for at once.
const BLOCK: usize = RING as usize;

const HEADER: usize = 128;
/// The type of a file without a header, as CAS IN OPEN gives it: ASCII.
const ASCII: u8 = 0x16;
/// The frames without a byte after which a file sent byte by byte has ended.
const SILENCE: u32 = 100;
/// The text of |CAT sent at once, which the microcontroller has the room for.
const CATALOGUE_PART: usize = 2_000;

mod command {
    pub const NEXT_BLOCK: u8 = 0x02;
    pub const FILE_WRITTEN: u8 = 0x04;
    pub const FILE_WANTED: u8 = 0x09;
    pub const OPEN: u8 = 0x5a;
    pub const READ: u8 = 0x5b;
    pub const AT_END: u8 = 0x5d;
    pub const DIRECT_MODE_2: u8 = 0x62;
    pub const CATALOGUE: u8 = 0x64;
    pub const FOLDER_ABOVE: u8 = 0x65;
    pub const FOLDER: u8 = 0x66;
    pub const IMAGE: u8 = 0x67;
    pub const DELETE: u8 = 0x68;
    pub const CREATE: u8 = 0x96;
    pub const SAVE: u8 = 0x97;
    pub const WRITE: u8 = 0x98;
}

/// A name the CPC gives, as a file of the folder has it: no space, and nothing that leads out of
/// the folder.
fn name_of(bytes: &[u8]) -> Option<String> {
    let kept = |&&byte: &&u8| byte.is_ascii_graphic() && !matches!(byte, b'/' | b'\\' | b':');
    let name: String = bytes.iter().map(|byte| byte & 0x7f).collect::<Vec<_>>().iter().filter(kept).map(|&byte| char::from(byte.to_ascii_uppercase())).collect();
    let name = name.trim_end_matches('.');
    (!name.is_empty() && !name.starts_with('.')).then(|| name.to_owned())
}

/// Whether `name` is `asked`, whose `*` stand for anything.
fn matches(name: &str, asked: &str) -> bool {
    match asked.split_once('*') {
        None => name == asked,
        Some((start, rest)) => name.strip_prefix(start).is_some_and(|name| {
            (0..=name.len()).any(|at| name.get(at..).is_some_and(|end| matches(end, rest)))
        }),
    }
}

/// The header of an AMSDOS file, when `bytes` begin with one.
fn header_of(bytes: &[u8]) -> Option<AmsdosHeader> {
    let header = AmsdosHeader::from_buffer(bytes.get(..HEADER)?);
    (header.checksum() != 0 && header.is_checksum_valid()).then_some(header)
}

/// The header of an AMSDOS file (one that has none is ASCII for the CPC).
fn header(name: &str, kind: u8, length: u16, load: u16, entry: u16) -> [u8; HEADER] {
    let (stem, extension) = name.split_once('.').unwrap_or((name, ""));
    let padded = |text: &str, at: usize| text.as_bytes().get(at).copied().unwrap_or(b' ');
    let mut header = AmsdosHeader::from_buffer(&[0; HEADER]);
    header
        .set_filename(&std::array::from_fn(|at| padded(stem, at)))
        .set_extension(&std::array::from_fn(|at| padded(extension, at)))
        .set_file_type_value(kind)
        .set_loading_address(load)
        .set_file_length(length)
        .set_execution_address(entry)
        .update_checksum();
    *header.as_bytes()
}

/// A file or a disc image the user gives, to be asked by |2CPC or |DSK.
fn as_sent(name: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let length = u16::try_from(bytes.len()).ok().filter(|&length| length > 0);
    let length = length.ok_or_else(|| format!("{name}: |2CPC takes files of 1 to 65535 bytes"))?;
    let name = name_of(name.as_bytes()).unwrap_or_else(|| "FILE".to_owned());
    let (stem, extension) = name.rsplit_once('.').unwrap_or((&name, ""));
    let short = |text: &str, length: usize| text.chars().filter(|&c| c != '.').take(length).collect::<String>();
    let mut sent = format!("{:8}.{:3}", short(stem, 8), short(extension, 3)).into_bytes();
    sent.extend(length.to_le_bytes());
    sent.extend(bytes);
    Ok(sent)
}

/// A disc image as |DSK takes it: the first side.
fn disc_as_sent(name: &str, disc: &DiscImage) -> Result<Vec<u8>, String> {
    let tracks: Vec<_> = (0..disc.nb_tracks()).filter_map(|track| disc.track(0, track)).collect();
    let tracks: Vec<_> = tracks.into_iter().filter(|track| !track.sectors.is_empty()).collect();
    let first = tracks.first().and_then(|track| track.sectors.iter().map(|sector| sector.r).min());
    let first = first.ok_or_else(|| format!("{name}: a disc image with nothing on its first side"))?;
    // (0: each track is formatted before it is written)
    let mut sent = vec![0, first];
    for track in tracks {
        let largest = track.sectors.iter().map(|sector| sector.n).max().unwrap_or(2);
        if largest > 3 || track.sectors.len() > 18 {
            return Err(format!("{name}: track {}: |DSK takes sectors of 1K at most, 18 a track", track.track));
        }
        // the gaps of the 3" discs' 9 sectors of 512 bytes, less where more is on the track
        let (format, access) = if track.sectors.len() > 9 { (0x18, 0x0c) } else { (0x52, 0x2a) };
        sent.extend([track.track, track.sectors.len() as u8, format, access, largest]);
        track.sectors.iter().for_each(|sector| sent.extend([sector.r, sector.n]));
        for sector in &track.sectors {
            let mut data = sector.read_copy(0, track.filler);
            data.resize(sector.nominal_len(), track.filler);
            // (its length by 256, and the CPC's loop counts no less than that)
            data.resize(data.len().max(0x100), track.filler);
            sent.extend([(data.len() >> 8) as u8, sector.r]);
            sent.extend(data);
        }
    }
    sent.push(0xff);
    Ok(sent)
}

/// Where the utility is in what it receives.
enum Awaits {
    Command,
    /// What goes with a command.
    Arguments(u8, Vec<u8>),
    /// The data of &97: the file, and how much of it is left to come.
    Data(Vec<u8>, usize),
}

/// The utility's program, and its folder.
pub struct Pc {
    volume: Box<dyn Volume>,
    folder: Vec<String>,
    awaits: Awaits,
    /// What the CPC has not taken yet.
    answers: VecDeque<u8>,
    /// The file open: what is after its header, and how far it was read.
    open: (Vec<u8>, usize),
    /// What &02 gives, and how far it was given.
    blocks: (Vec<u8>, usize),
    /// The rest of a catalogue.
    catalogue: Option<Vec<u8>>,
    /// The file being saved (its path, its bytes so far), once a byte of it came.
    saved: Option<(Vec<String>, Vec<u8>)>,
    image: Option<Vec<String>>,
    /// It was chosen since [`Self::take_image_chosen`].
    image_chosen: bool,
    /// The files |2CPC is to take, as it does.
    to_send: VecDeque<Vec<u8>>,
    disc: Option<Vec<u8>>,
    /// |2PC is what comes: what came of a file, and the frames since the last byte.
    receiving: Option<(Vec<u8>, u32)>,
    /// The code direct mode 2 runs in RAM.
    direct_mode_2: Vec<u8>,
    notices: Vec<String>,
}

impl Pc {
    pub fn new(volume: Box<dyn Volume>) -> Self {
        Self {
            volume,
            folder: Vec::new(),
            awaits: Awaits::Command,
            answers: VecDeque::new(),
            open: Default::default(),
            blocks: Default::default(),
            catalogue: None,
            saved: None,
            image: None,
            image_chosen: false,
            to_send: VecDeque::new(),
            disc: None,
            receiving: None,
            direct_mode_2: Vec::new(),
            notices: Vec::new(),
        }
    }

    /// The code direct mode 2 runs in RAM, out of the card's ROM.
    pub fn set_direct_mode_2(&mut self, code: &[u8]) {
        self.direct_mode_2 = code.to_vec();
    }

    /// The folder the CPC is in.
    pub fn folder(&self) -> String {
        format!("/{}", self.folder.join("/"))
    }

    /// A file for |2CPC, or a disc image for |DSK (the last one given). What it is for.
    pub fn give(&mut self, name: &str, bytes: &[u8], disc: Option<&DiscImage>) -> Result<&'static str, String> {
        if let Some(disc) = disc {
            self.disc = Some(disc_as_sent(name, disc)?);
            self.blocks = Default::default();
            return Ok("|DSK");
        }
        self.to_send.push_back(as_sent(name, bytes)?);
        Ok("|2CPC")
    }

    /// The files |2CPC has not taken yet.
    pub fn files_to_send(&self) -> usize {
        self.to_send.len()
    }

    /// What comes is |2PC's files (or commands again).
    pub fn receive_files(&mut self, on: bool) {
        (self.awaits, self.receiving) = (Awaits::Command, on.then(Default::default));
    }

    pub fn receives_files(&self) -> bool {
        self.receiving.is_some()
    }

    pub fn take_notice(&mut self) -> Option<String> {
        self.notices.pop()
    }

    /// The disc image the CPC chose, for the FDC emulation.
    pub fn image(&self) -> Option<&Vec<String>> {
        self.image.as_ref()
    }

    /// Whether |MG chose one since the last call.
    pub fn take_image_chosen(&mut self) -> bool {
        std::mem::take(&mut self.image_chosen)
    }

    pub fn volume_mut(&mut self) -> &mut (dyn Volume + 'static) {
        &mut *self.volume
    }

    /// Whether nothing is under way, and nothing the CPC does now changes what is here.
    pub fn rests(&self) -> bool {
        matches!(self.awaits, Awaits::Command)
            && self.saved.is_none()
            && self.answers.is_empty()
            && self.receiving.is_none()
            && self.to_send.is_empty()
    }

    /// What the CPC is to receive, `room` bytes at most.
    pub fn take(&mut self, room: usize) -> Vec<u8> {
        self.answers.drain(..room.min(self.answers.len())).collect()
    }

    fn path(&self, name: &str) -> Vec<String> {
        self.folder.iter().cloned().chain([name.to_owned()]).collect()
    }

    /// The files of the folder, by their 8.3 names.
    fn files(&mut self) -> Vec<String> {
        let entries = self.volume.entries(&self.folder).unwrap_or_default();
        let files = entries.iter().filter(|entry| entry[11] & 0x10 == 0);
        files.filter_map(|entry| name_of(&[&entry[..8], b".", &entry[8..11]].concat())).collect()
    }

    fn path_of(&self, bytes: &[u8]) -> Option<Vec<String>> {
        name_of(bytes).map(|name| self.path(&name))
    }

    /// A byte the CPC sends.
    pub fn send(&mut self, byte: u8) {
        if let Some((came, silence)) = &mut self.receiving {
            came.push(byte);
            *silence = 0;
            self.file_came(false);
            return;
        }
        match std::mem::replace(&mut self.awaits, Awaits::Command) {
            Awaits::Command => self.awaits = self.command(byte),
            Awaits::Arguments(command, mut arguments) => {
                arguments.push(byte);
                let wanted = match command {
                    command::CATALOGUE => 3,
                    command::SAVE => 7,
                    command::WRITE => 2,
                    _ => usize::from(arguments[0]) + 1,
                };
                if arguments.len() < wanted {
                    self.awaits = Awaits::Arguments(command, arguments);
                } else {
                    self.awaits = self.obey(command, &arguments);
                }
            }
            Awaits::Data(mut data, left) => {
                data.push(byte);
                if left > 1 {
                    self.awaits = Awaits::Data(data, left - 1);
                } else if let Some((path, _)) = self.saved.take() {
                    self.write(&path, &data);
                }
            }
        }
    }

    /// A command that is alone, or the wait for what goes with it.
    fn command(&mut self, command: u8) -> Awaits {
        use command::*;
        match command {
            OPEN | CATALOGUE | FOLDER | IMAGE | DELETE | CREATE | SAVE | WRITE => return Awaits::Arguments(command, Vec::new()),
            READ => {
                let (data, at) = &mut self.open;
                match data.get(*at) {
                    Some(&byte) => {
                        *at += 1;
                        self.answers.extend([1, byte]);
                    }
                    None => self.answers.push_back(0),
                }
            }
            AT_END => self.answers.push_back(u8::from(self.open.1 < self.open.0.len())),
            DIRECT_MODE_2 => self.answers.extend(&self.direct_mode_2),
            FOLDER_ABOVE => {
                self.folder.pop();
            }
            FILE_WANTED => {
                if let Some(file) = self.to_send.front() {
                    self.blocks = (file.clone(), 0);
                    self.answers.push_back(1);
                }
            }
            FILE_WRITTEN => {
                self.to_send.pop_front();
                self.blocks = Default::default();
            }
            NEXT_BLOCK => {
                if self.blocks.1 >= self.blocks.0.len() {
                    // (nothing under way: the disc image, from its start)
                    self.blocks = (self.disc.clone().unwrap_or_default(), 0);
                }
                let (data, at) = &mut self.blocks;
                let end = (*at + BLOCK).min(data.len());
                let mut block = data[*at..end].to_vec();
                *at = end;
                // the microcontroller waits for them all
                block.resize(BLOCK, 0);
                self.answers.extend(block);
            }
            _ => {}
        }
        Awaits::Command
    }

    /// A command with all that goes with it.
    fn obey(&mut self, command: u8, arguments: &[u8]) -> Awaits {
        use command::*;
        let word = |at: usize| u16::from_le_bytes([arguments[at], arguments[at + 1]]);
        match command {
            OPEN => self.open_file(&arguments[1..]),
            CATALOGUE => self.list(arguments),
            FOLDER => {
                let path = self.path_of(&arguments[1..]).filter(|path| matches!(self.volume.lookup(path), Some((true, _))));
                self.answers.push_back(if path.is_some() { 0 } else { 1 });
                self.folder = path.unwrap_or_else(|| std::mem::take(&mut self.folder));
            }
            // (without a name the utility chooses, and nothing is waited for)
            IMAGE if arguments[0] == 0 => {
                let first = self.files().into_iter().find(|name| matches(name, "*.DSK"));
                (self.image, self.image_chosen) = (first.map(|name| self.path(&name)), true);
            }
            IMAGE => {
                self.image_chosen = true;
                let path = self.path_of(&arguments[1..]);
                self.image = path.filter(|path| matches!(self.volume.lookup(path), Some((false, _))));
                self.answers.push_back(if self.image.is_some() { 0 } else { 1 });
            }
            DELETE => {
                let named = name_of(&arguments[1..]).unwrap_or_default();
                let mut deleted = false;
                for name in self.files().into_iter().filter(|name| matches(name, &named)) {
                    deleted |= self.volume.remove(&self.path(&name)).is_ok();
                }
                self.answers.push_back(if deleted { 0 } else { 1 });
            }
            CREATE => self.saved = self.path_of(&arguments[1..]).map(|path| (path, Vec::new())),
            SAVE => {
                let (kind, length) = (arguments[0], word(1));
                let name = self.saved.as_ref().and_then(|(path, _)| path.last()).cloned().unwrap_or_default();
                let data = if kind < 0x0f { header(&name, kind, length, word(3), word(5)).to_vec() } else { Vec::new() };
                if length > 0 {
                    return Awaits::Data(data, length.into());
                }
                if let Some((path, _)) = self.saved.take() {
                    self.write(&path, &data);
                }
            }
            WRITE if arguments[1] < 2 => {
                if let Some((_, data)) = &mut self.saved {
                    data.push(arguments[0]);
                }
            }
            WRITE => {
                if let Some((path, data)) = self.saved.take() {
                    self.write(&path, &data);
                }
            }
            _ => {}
        }
        Awaits::Command
    }

    fn write(&mut self, path: &[String], data: &[u8]) {
        if let Err(error) = self.volume.replace(path, data) {
            self.notices.push(format!("the ULIfAC's PC: {}: {error}", path.join("/")));
        }
    }

    fn open_file(&mut self, name: &[u8]) {
        let found = name_of(name).and_then(|name| {
            ["", ".BAS", ".BIN"].iter().find_map(|extension| {
                let path = self.path(&format!("{name}{extension}"));
                self.volume.read_all(&path).ok().map(|bytes| (name.clone(), bytes))
            })
        });
        let Some((name, mut bytes)) = found else {
            self.answers.push_back(1);
            return;
        };
        let header = match header_of(&bytes) {
            Some(header) => {
                bytes.drain(..HEADER);
                *header.as_bytes()
            }
            None => header(&name, ASCII, bytes.len().min(usize::from(u16::MAX)) as u16, 0, 0),
        };
        // (what a file has after the length its header says is not the program's)
        let length = bytes.len().min(usize::from(u16::MAX)) as u16;
        let said = u16::from_le_bytes([header[24], header[25]]);
        let length = if header[18] == ASCII || said == 0 { length } else { said.min(length) };
        self.answers.push_back(0);
        self.answers.extend(header);
        self.answers.push_back(0);
        self.answers.extend(length.to_le_bytes());
        if header[18] != ASCII {
            bytes.truncate(length.into());
        }
        self.blocks = (bytes[..usize::from(length)].to_vec(), 0);
        self.open = (bytes, 0);
    }

    /// |CAT: the names, as many in a line as the mode has room for.
    fn list(&mut self, arguments: &[u8]) {
        if arguments[1] == 0 {
            let (discs, letter) = (arguments[2] == 1, Some(arguments[2].to_ascii_uppercase()).filter(u8::is_ascii_graphic));
            let entries = self.volume.entries(&self.folder).unwrap_or_default();
            let shown = entries.iter().filter(|entry| letter.is_none_or(|letter| entry[0] == letter) && (!discs || &entry[8..11] == b"DSK"));
            let columns = 2 * usize::from(arguments[0]).clamp(1, 2);
            let mut text = String::new();
            let mut count = 0;
            for entry in shown {
                let part = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
                let dot = if entry[8] == b' ' { ' ' } else { '.' };
                let folder = if entry[11] & 0x10 != 0 { " <DIR>" } else { "" };
                text += &format!("{:19}", format!("{}{dot}{}{folder}", part(&entry[..8]), part(&entry[8..11])));
                count += 1;
                text += if count % columns == 0 { "\r\n" } else { " " };
            }
            text += match count {
                0 => "No File(s)/Dir(s) Found!\r\n",
                _ if count % columns != 0 => "\r\n",
                _ => "",
            };
            self.catalogue = Some(text.into_bytes());
        }
        let Some(mut text) = self.catalogue.take() else {
            self.answers.push_back(0);
            return;
        };
        let rest = text.split_off(CATALOGUE_PART.min(text.len()));
        self.answers.extend(text);
        if rest.is_empty() {
            self.answers.push_back(0);
        } else {
            self.catalogue = Some(rest);
        }
    }

    /// What |2PC sent makes a file: its name (12), the header CAS IN OPEN read, its length, its
    /// bytes; `ended`: no more comes.
    fn file_came(&mut self, ended: bool) {
        const DATA: usize = 12 + HEADER + 2;
        let Some((came, _)) = &self.receiving else {
            return;
        };
        if came.len() < DATA {
            if ended {
                // (not a file: what the card sent before |2PC did)
                self.receiving = Some(Default::default());
            }
            return;
        }
        // (a type from 10 is sent byte by byte, with no end, and without the header)
        let header = header_of(&came[12..12 + HEADER]).filter(|header| header.file_type_value() < 0x0a);
        let length = usize::from(u16::from_le_bytes([came[DATA - 2], came[DATA - 1]]));
        if !(ended || header.is_some() && came.len() >= DATA + length) {
            return;
        }
        let mut file = header.map(|header| header.as_bytes().to_vec()).unwrap_or_default();
        file.extend(&came[DATA..]);
        let path = self.path_of(&came[..12]);
        self.receiving = Some(Default::default());
        if let Some(path) = path {
            self.write(&path, &file);
            self.notices.push(format!("|2PC: {}", path.join("/")));
        }
    }

    /// A frame passes: `idle`, the CPC has read all it received. |2PC is told that the PC is there,
    /// and a file sent byte by byte ends.
    pub fn poll(&mut self, idle: bool) {
        let Some((came, silence)) = &mut self.receiving else {
            return;
        };
        *silence += 1;
        if came.is_empty() {
            if idle && self.answers.is_empty() {
                self.answers.push_back(1);
            }
        } else if *silence > SILENCE {
            self.file_came(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_media::volume;

    fn pc(name: &str, files: &[(&str, &[u8])]) -> (std::path::PathBuf, Pc) {
        let folder = std::env::temp_dir().join(format!("bemu-ulifac-pc-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("GAMES")).unwrap();
        files.iter().for_each(|(file, content)| std::fs::write(folder.join(file), content).unwrap());
        let volume = volume::open(&folder, volume::FolderWrites::Refused).unwrap();
        (folder, Pc::new(volume))
    }

    fn asked(pc: &mut Pc, command: u8, with: &[u8]) -> Vec<u8> {
        pc.send(command);
        with.iter().for_each(|&byte| pc.send(byte));
        pc.take(usize::MAX)
    }

    fn named(pc: &mut Pc, command: u8, name: &str) -> Vec<u8> {
        asked(pc, command, &[&[name.len() as u8], name.as_bytes()].concat())
    }

    #[test]
    fn a_file_is_opened_and_read_both_ways() {
        let mut program = header("GAME.BIN", 2, 3000, 0x4000, 0x4010).to_vec();
        program.extend((0..3000u32).map(|at| at as u8));
        let (folder, mut pc) = pc("read", &[("GAME.BIN", &program), ("TEXT", b"ab")]);
        assert_eq!(named(&mut pc, 0x5a, "none"), [1]);
        // (the extension is found)
        let opened = named(&mut pc, 0x5a, "game");
        assert_eq!((opened[0], &opened[1..129], &opened[129..]), (0, &program[..128], &[0, 0xb8, 0x0b][..]));
        let (first, second) = (asked(&mut pc, 2, &[]), asked(&mut pc, 2, &[]));
        assert_eq!((first.len(), second.len()), (BLOCK, BLOCK), "always whole");
        assert!([first, second].concat()[..3000] == program[128..]);
        // (what fills the last sector of a file is not the program's)
        std::fs::write(folder.join("PAD.BIN"), [&header("PAD.BIN", 2, 1, 0, 0)[..], &[7, 0x1a]].concat()).unwrap();
        named(&mut pc, 0x5a, "pad");
        assert_eq!([asked(&mut pc, 0x5b, &[]), asked(&mut pc, 0x5b, &[])].concat(), [1, 7, 0]);
        let opened = named(&mut pc, 0x5a, "TEXT");
        assert_eq!((opened[1 + 18], &opened[129..]), (ASCII, &[0, 2, 0][..]));
        assert_eq!([asked(&mut pc, 0x5b, &[]), asked(&mut pc, 0x5d, &[]), asked(&mut pc, 0x5b, &[])].concat(), [1, b'a', 1, 1, b'b']);
        assert_eq!([asked(&mut pc, 0x5d, &[]), asked(&mut pc, 0x5b, &[])].concat(), [0, 0]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn files_are_saved_listed_deleted_in_the_folder() {
        let (folder, mut pc) = pc("write", &[("A.BAS", b"1"), ("B.DSK", b"2")]);
        assert_eq!(asked(&mut pc, 0x64, &[1, 0, 0]), b"A       .BAS        B       .DSK       \r\nGAMES        <DIR>  \r\n\0");
        assert_eq!(asked(&mut pc, 0x64, &[2, 0, b'b']), b"B       .DSK        \r\n\0");
        assert_eq!(asked(&mut pc, 0x64, &[2, 0, 1]), b"B       .DSK        \r\n\0");
        assert_eq!((named(&mut pc, 0x66, "NONE"), named(&mut pc, 0x66, "../x"), named(&mut pc, 0x66, "games")), (vec![1], vec![1], vec![0]));
        assert_eq!(pc.folder(), "/GAMES");
        assert!(named(&mut pc, 0x96, "KEPT    .BIN").is_empty());
        assert!(asked(&mut pc, 0x97, &[2, 3, 0, 0, 0x40, 0x10, 0x40, 7, 8, 9]).is_empty());
        let kept = std::fs::read(folder.join("GAMES/KEPT.BIN")).unwrap();
        assert_eq!(kept.len(), 131);
        assert_eq!((header_of(&kept).unwrap().file_type_value(), &kept[128..]), (2, &[7, 8, 9][..]));
        named(&mut pc, 0x96, "TEXT");
        [[b'o', 0], [b'k', 1], [2, 2]].iter().for_each(|with| drop(asked(&mut pc, 0x98, with)));
        assert_eq!(std::fs::read(folder.join("GAMES/TEXT")).unwrap(), b"ok");
        assert_eq!((named(&mut pc, 0x68, "TEXT"), named(&mut pc, 0x68, "TEXT")), (vec![0], vec![1]));
        assert_eq!((named(&mut pc, 0x68, "x*.BIN"), named(&mut pc, 0x68, "*EP*.B*N")), (vec![1], vec![0]));
        assert!(!folder.join("GAMES/KEPT.BIN").exists());
        asked(&mut pc, 0x65, &[]);
        assert_eq!((pc.folder().as_str(), named(&mut pc, 0x67, "b.dsk"), pc.image()), ("/", vec![0], Some(&vec!["B.DSK".to_owned()])));
        assert!(pc.rests());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_long_catalogue_comes_by_parts() {
        let files: Vec<String> = (0..150).map(|number| format!("F{number}.BIN")).collect();
        let (folder, mut pc) = pc("long", &files.iter().map(|name| (name.as_str(), &b""[..])).collect::<Vec<_>>());
        let mut text = asked(&mut pc, 0x64, &[2, 0, 0]);
        while text.last() != Some(&0) {
            let more = asked(&mut pc, 0x64, &[2, 1, 0]);
            assert!(!more.is_empty() && more.len() <= CATALOGUE_PART + 1);
            text.extend(more);
        }
        assert_eq!(String::from_utf8(text).unwrap().matches(".BIN").count(), 150);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn files_go_to_the_cpc_and_come_from_it() {
        let (folder, mut pc) = pc("copy", &[]);
        assert!(asked(&mut pc, 9, &[]).is_empty(), "no file: nothing comes");
        assert_eq!(pc.give("a long name.txt", b"hello", None), Ok("|2CPC"));
        assert!(pc.give("empty", b"", None).is_err());
        assert_eq!(asked(&mut pc, 9, &[]), [1]);
        assert_eq!(&asked(&mut pc, 2, &[])[..19], b"ALONGNAM.TXT\x05\0hello");
        asked(&mut pc, 4, &[]);
        assert_eq!(pc.files_to_send(), 0);
        // |2PC
        pc.receive_files(true);
        pc.poll(false);
        assert!(pc.take(9).is_empty());
        pc.poll(true);
        assert_eq!(pc.take(9), [1], "it is there");
        let program = header("X", 2, 2, 0, 0);
        [&b"X       .BIN"[..], &program, &[2, 0, 5]].concat().iter().for_each(|&byte| pc.send(byte));
        assert!(!folder.join("X.BIN").exists());
        pc.send(6);
        assert_eq!(std::fs::read(folder.join("X.BIN")).unwrap(), [&program[..], &[5, 6]].concat());
        // (bytes that are no file are forgotten)
        pc.send(0x15);
        (0..=SILENCE).for_each(|_| pc.poll(true));
        [&b"T       .   "[..], &[0; 130], b"text"].concat().iter().for_each(|&byte| pc.send(byte));
        (0..=SILENCE).for_each(|_| pc.poll(true));
        assert_eq!(std::fs::read(folder.join("T")).unwrap(), b"text");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_disc_is_sent_track_by_track() {
        let (folder, mut pc) = pc("disc", &[]);
        let disc = DiscImage::formatted_data();
        assert_eq!(pc.give("d.dsk", &[], Some(&disc)), Ok("|DSK"));
        let track = 5 + 9 * 2 + 9 * (2 + 512);
        let length = 2 + usize::from(disc.nb_tracks()) * track + 1;
        let sent: Vec<u8> = (0..length.div_ceil(BLOCK)).flat_map(|_| asked(&mut pc, 2, &[])).collect();
        assert_eq!((&sent[..5], sent[2 + track], sent[length - 1]), (&[0, 0xc1, 0, 9, 0x52][..], 1, 0xff));
        assert_eq!(asked(&mut pc, 2, &[])[..2], [0, 0xc1], "again for another disc");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
