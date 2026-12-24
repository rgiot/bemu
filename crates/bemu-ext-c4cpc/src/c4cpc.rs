//! The C4CPC (gerald): a cartridge for the 464+, the 6128+ and the GX4000 with 512K of RAM in place
//! of a ROM. Its microcontroller fills it from a micro SD card, here a folder of the host's.
//!
//! - Four switches choose one of sixteen slots, the card's folders `_C4CPC/0` to `_C4CPC/F`. A slot
//!   holds files and folders, as any folder of the card: the CPR, or else the BIN, at its top is
//!   loaded at power on and by the cartridge's reset button; the rest is for the menu to browse.
//!   Switch 1 is worth 1, switch 4 is worth 8.
//!   As sold, slot 0 holds the BASIC cartridge and slot F a menu, CprSelect, which browses the card
//!   and starts what is chosen: `/_C4CPC/F/Cart` and its folders, on the wiki's picture of it.
//!   (<https://www.cpcwiki.eu/index.php/C4CPC>)
//! - A program speaks to the microcontroller by reading, the cartridge port having no write line:
//!   a byte is the low half of an address in &3F00-&3FFF read in the pages &15, &0A, &15 and
//!   &0A in turn. It is a command, then its parameters, one status after each. The status is read
//!   at &3FFF of the page &1F, until the command &40 gives that byte back to the cartridge.
//!
//! The commands, their parameters and their answers are those of the firmware 1.00.07 (its
//! table of commands, read from its program) and of CprSelect 1.02, the menu that comes with it.
//! Those the menu does not use are refused, as the firmware refuses a command it does not know. The
//! pages and the first commands were found by Thomas Bressel for TuxAPE
//! (<https://github.com/thomas-bressel/tux-ape>).

use bemu_chips::asic::Cartridge;
use bemu_chips::cartridge_port::{CartridgeAnswer, CartridgeDevice};
use std::path::{Path, PathBuf};

/// The pages a byte is read in, one after the other.
const KNOCK_PAGES: [u8; 4] = [0x15, 0x0a, 0x15, 0x0a];
/// The page of the status and of the listings; the answers are there too until told otherwise.
const ANSWER_PAGE: u32 = 0x1f << 14;
const STATUS: u32 = ANSWER_PAGE + 0x3fff;

/// The statuses.
const DONE: u8 = 0x80;
const LOADED: u8 = 0x81;
const WANTS_A_BYTE: u8 = 0x8c;
const FAILED: u8 = 0x8e;
const UNKNOWN: u8 = 0x8f;

/// The firmware's version, as it tells it. (The menu shows the texts from 1_00_04 on.)
const VERSION: &str = "1_00_07";

/// A listing: up to 250 entries, each the start of the file on the card (what opens it), its
/// size, its FAT attributes and its name.
const BLOCK_MOST: u8 = 250;
const ENTRY_SIZE: usize = 64;
const ENTRY_LENGTH: usize = 4;
const ENTRY_ATTRIBUTES: usize = 8;
const ENTRY_NAME: usize = 9;
/// After the entries: the order to show them in, what is after, before and above the block, how
/// many entries it has, and how many the folder has (two bytes).
const BLOCK_ORDER: usize = 0x3e80;
const BLOCK_AROUND: usize = 0x3f7a;
const BLOCK_COUNT: usize = 0x3f7b;
const FOLDER_COUNT: usize = 0x3f7c;
const BLOCK_END: usize = 0x3f7e;
const MORE_AFTER: u8 = 1 << 0;
const MORE_BEFORE: u8 = 1 << 1;
const HAS_PARENT: u8 = 1 << 2;

/// A file or a folder of the card.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    /// Its size in bytes (0 for a folder).
    pub size: u32,
}

impl Entry {
    /// A cartridge, by its name.
    pub fn is_cartridge(&self) -> bool {
        !self.folder && has_extension(&self.name, &["cpr", "bin"])
    }
}

/// The card's folder with the slots.
pub const SLOTS_FOLDER: &str = "_C4CPC";

/// The reads of a byte so far.
#[derive(Debug, Clone, Copy, Default)]
struct Knock {
    count: usize,
    byte: u8,
}

impl Knock {
    /// A read of the cartridge: the byte, once its fourth read is there. Any other read in
    /// between starts again.
    fn read(&mut self, page: u8, offset: u16) -> Option<u8> {
        let [high, byte] = offset.to_be_bytes();
        let follows = high == 0x3f
            && page == KNOCK_PAGES[self.count]
            && (self.count == 0 || byte == self.byte);
        // (a read that breaks a byte off may be the first of another)
        let count = match follows {
            true => self.count + 1,
            false => usize::from(high == 0x3f && page == KNOCK_PAGES[0]),
        };
        *self = Knock {
            count: count % KNOCK_PAGES.len(),
            byte,
        };
        (count == KNOCK_PAGES.len()).then_some(byte)
    }
}

/// The commands, by the parameters they take: a number of bytes, or a text ended by a zero.
mod command {
    /// Is there a card.
    pub const CARD: u8 = 0x00;
    /// The folder's first block, the next one, the one before.
    pub const FIRST: u8 = 0x01;
    pub const NEXT: u8 = 0x02;
    pub const PREVIOUS: u8 = 0x03;
    /// How many entries a block has at most.
    pub const BLOCK: u8 = 0x07;
    pub const VERSION: u8 = 0x08;
    /// The folder above.
    pub const PARENT: u8 = 0x09;
    /// The slot's folder.
    pub const SLOT: u8 = 0x0a;
    /// The status is read no more.
    pub const END: u8 = 0x40;
    /// The program goes on in the cartridge's memory. (Nothing to do here.)
    pub const KEEP: u8 = 0x4e;
    /// An entry of the block: a folder entered, a cartridge loaded.
    pub const OPEN: u8 = 0x81;
    /// Where the answers go: an address of the cartridge's memory.
    pub const ANSWERS_AT: u8 = 0x82;
    /// A file: opened from its entry, closed, read, its place set.
    pub const FILE_OPEN: u8 = 0x88;
    pub const FILE_CLOSE: u8 = 0x89;
    pub const FILE_READ: u8 = 0x90;
    pub const FILE_SEEK: u8 = 0x92;
    /// The folder to browse, by its path.
    pub const FOLDER: u8 = 0x97;

    pub enum Parameters {
        Bytes(usize),
        Text,
    }

    /// What `command` takes; `None`: unknown.
    pub fn parameters(command: u8) -> Option<Parameters> {
        Some(Parameters::Bytes(match command {
            CARD | FIRST | NEXT | PREVIOUS | VERSION | PARENT | SLOT | KEEP => 0,
            BLOCK | OPEN => 1,
            FILE_CLOSE => 2,
            ANSWERS_AT => 3,
            FILE_SEEK => 7,
            FILE_OPEN | FILE_READ => 10,
            FOLDER => return Some(Parameters::Text),
            _ => return None,
        }))
    }
}

/// A file the program has open.
struct Open {
    bytes: Vec<u8>,
    at: usize,
}

pub struct C4Cpc {
    /// The micro SD card.
    card: PathBuf,
    /// The four switches: the slot, 0 to 15.
    switches: u8,
    knock: Knock,
    /// The command being received, and its parameters so far.
    receiving: Option<(u8, Vec<u8>)>,
    /// The folder being browsed, from the card's root, what it holds and the block given.
    folder: Vec<String>,
    entries: Vec<Entry>,
    block: usize,
    block_most: u8,
    /// Where the answers go, in the cartridge's memory.
    answers_at: u32,
    /// The files listed, a file's place on the card being its number here; those open.
    listed: Vec<PathBuf>,
    open: [Option<Open>; 4],
    /// The cartridge's own byte under the status.
    under_status: u8,
    /// The file in its memory.
    loaded: Option<PathBuf>,
    /// What each slot held when the card was last looked at (see [`Self::slots`]).
    slots: [Option<PathBuf>; 16],
}

impl C4Cpc {
    /// A C4CPC with the folder `card` as its micro SD card.
    pub fn open(card: &Path) -> Result<Self, String> {
        if !card.is_dir() {
            return Err(format!("{}: not a folder", card.display()));
        }
        let mut c4cpc = Self {
            card: card.to_owned(),
            switches: 0x0f,
            knock: Knock::default(),
            receiving: None,
            folder: Vec::new(),
            entries: Vec::new(),
            block: 0,
            block_most: BLOCK_MOST,
            answers_at: ANSWER_PAGE,
            listed: Vec::new(),
            open: Default::default(),
            under_status: 0xff,
            loaded: None,
            slots: Default::default(),
        };
        if !c4cpc.path(&[SLOTS_FOLDER.to_owned()]).is_dir() {
            return Err(format!(
                "{}: not a C4CPC's card, which has its slots in a folder {SLOTS_FOLDER}",
                card.display()
            ));
        }
        c4cpc.look_at_the_slots();
        // the menu's slot; on a card without it, the first slot that starts something
        c4cpc.switches = std::iter::once(0x0f)
            .chain(0..0x0f)
            .find(|&slot| c4cpc.slots[usize::from(slot)].is_some())
            .unwrap_or(0x0f);
        Ok(c4cpc)
    }

    pub fn card(&self) -> &Path {
        &self.card
    }

    /// The slot the switches choose (0-15).
    pub fn switches(&self) -> u8 {
        self.switches
    }

    /// Set the switches: looked at the next time the cartridge loads a slot.
    pub fn set_switches(&mut self, slot: u8) {
        self.switches = slot & 0x0f;
        self.look_at_the_slots();
    }

    /// The cartridge each slot starts, as the card was when the switches were last set or the
    /// cartridge last switched on (a window shows them: the host's folder is not read each time).
    pub fn slots(&self) -> &[Option<PathBuf>; 16] {
        &self.slots
    }

    fn look_at_the_slots(&mut self) {
        self.slots = std::array::from_fn(|slot| self.slot_file(slot as u8));
    }

    /// The file in the cartridge's memory.
    pub fn loaded(&self) -> Option<&Path> {
        self.loaded.as_deref()
    }

    fn slot_folder(slot: u8) -> [String; 2] {
        [SLOTS_FOLDER.to_owned(), format!("{slot:X}")]
    }

    /// The cartridge a slot starts, at the top of its folder: its CPR, or else its BIN (the first by name).
    pub fn slot_file(&self, slot: u8) -> Option<PathBuf> {
        let folder = self.path(&Self::slot_folder(slot));
        let entries = list(&folder);
        ["cpr", "bin"].iter().find_map(|extension| {
            let found = entries
                .iter()
                .find(|entry| !entry.folder && has_extension(&entry.name, &[extension]))?;
            Some(folder.join(&found.name))
        })
    }

    fn path(&self, folder: &[String]) -> PathBuf {
        folder
            .iter()
            .fold(self.card.clone(), |path, name| path.join(name))
    }

    /// What a folder of the card holds, given from the card's root (`/_C4CPC/F/Games`): its
    /// folders, then its files.
    pub fn folder(&self, folder: &str) -> Vec<Entry> {
        list(&self.path(&components(folder)))
    }

    /// The memory filled from any cartridge of the card, given from its root, as the menu does.
    pub fn start(&mut self, file: &str) -> Result<Cartridge, String> {
        let mut folder = components(file);
        let path = self.path(&folder);
        let cartridge = self.load(&path)?;
        self.forget();
        folder.pop();
        self.browse(folder);
        Ok(cartridge)
    }

    /// The memory filled from `file`.
    fn load(&mut self, file: &Path) -> Result<Cartridge, String> {
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let name = file.display().to_string();
        let cartridge = if has_extension(&name, &["bin"]) {
            Cartridge::from_rom(&bytes)?
        } else {
            Cartridge::from_bytes(&bytes, &name, None)?
        };
        self.loaded = Some(file.to_owned());
        let cartridge = cartridge.in_ram();
        use bemu_chips::memory::Readable;
        self.under_status = cartridge.page(0x1f).read(0x3fff);
        Ok(cartridge)
    }

    /// The dialogue starts again.
    fn forget(&mut self) {
        self.knock = Knock::default();
        self.receiving = None;
        self.block_most = BLOCK_MOST;
        self.answers_at = ANSWER_PAGE;
        self.listed.clear();
        self.open = Default::default();
    }

    /// Whether `folder` is there.
    fn browse(&mut self, folder: Vec<String>) -> bool {
        let path = self.path(&folder);
        if !path.is_dir() {
            return false;
        }
        self.entries = list(&path);
        self.folder = folder;
        self.block = 0;
        true
    }

    /// A byte from the program: a command, or a parameter of one.
    fn receive(&mut self, byte: u8) -> CartridgeAnswer {
        use command::Parameters;
        let (command, mut given) = match self.receiving.take() {
            Some((command, mut given)) => {
                given.push(byte);
                (command, given)
            }
            None if byte == command::END => {
                return CartridgeAnswer::Write(vec![(STATUS, vec![self.under_status])]);
            }
            None => (byte, Vec::new()),
        };
        let complete = match command::parameters(command) {
            None => return status(UNKNOWN),
            Some(Parameters::Bytes(count)) => given.len() == count,
            Some(Parameters::Text) => given.last() == Some(&0),
        };
        if !complete {
            self.receiving = Some((command, given));
            return status(WANTS_A_BYTE);
        }
        if matches!(command::parameters(command), Some(Parameters::Text)) {
            given.pop();
        }
        if command == command::OPEN {
            if let Some(cartridge) = self.start_entry(given[0]) {
                return cartridge;
            }
        }
        match self.execute(command, &given) {
            Some(mut runs) => {
                runs.push((STATUS, vec![DONE]));
                CartridgeAnswer::Write(runs)
            }
            None => status(FAILED),
        }
    }

    /// Entry `index` of the block given.
    fn entry(&self, index: u8) -> Option<&Entry> {
        self.entries
            .get(self.block * usize::from(self.block_most) + usize::from(index))
    }

    /// Load entry `index` when it is a file; the program then starts it.
    fn start_entry(&mut self, index: u8) -> Option<CartridgeAnswer> {
        let entry = self.entry(index).filter(|entry| !entry.folder)?;
        let path = self.path(&self.folder).join(&entry.name);
        Some(match self.load(&path) {
            Ok(mut cartridge) => {
                cartridge.write(STATUS, &[LOADED]);
                CartridgeAnswer::Load(Box::new(cartridge))
            }
            Err(_) => status(FAILED),
        })
    }

    /// What a command writes in the cartridge's memory; `None`: it failed.
    fn execute(&mut self, command: u8, given: &[u8]) -> Option<Vec<(u32, Vec<u8>)>> {
        let word = |at: usize| u16::from_le_bytes([given[at], given[at + 1]]);
        let long = |at: usize| u32::from_le_bytes(given[at..at + 4].try_into().unwrap());
        let answer = |bytes: &[u8]| Some(vec![(self.answers_at, bytes.to_vec())]);
        match command {
            command::CARD | command::KEEP => Some(Vec::new()),
            command::FIRST => {
                self.browse(self.folder.clone()).then_some(())?;
                Some(vec![self.listing()])
            }
            command::NEXT => {
                let next = (self.block + 1) * usize::from(self.block_most);
                (next < self.entries.len()).then_some(())?;
                self.block += 1;
                Some(vec![self.listing()])
            }
            command::PREVIOUS => {
                self.block = self.block.checked_sub(1)?;
                Some(vec![self.listing()])
            }
            command::BLOCK => {
                let asked = (1..=BLOCK_MOST).contains(&given[0]);
                self.block_most = if asked { given[0] } else { BLOCK_MOST };
                asked.then(Vec::new)
            }
            command::VERSION => answer(format!("{VERSION}\0").as_bytes()),
            command::PARENT => {
                let mut folder = self.folder.clone();
                folder.pop()?;
                self.browse(folder).then(Vec::new)
            }
            command::SLOT => {
                answer(format!("/{}\0", Self::slot_folder(self.switches).join("/")).as_bytes())
            }
            command::OPEN => {
                let mut folder = self.folder.clone();
                folder.push(self.entry(given[0])?.name.clone());
                self.browse(folder).then(Vec::new)
            }
            command::ANSWERS_AT => {
                self.answers_at = u32::from_le_bytes([given[0], given[1], given[2], 0]) & 0x7ffff;
                Some(Vec::new())
            }
            command::FILE_OPEN => {
                // (its answer is the file's number, 0 when it cannot be opened)
                let number = self.open.iter().position(Option::is_none).and_then(|free| {
                    let path = self.listed.get((long(0) as usize).checked_sub(1)?)?;
                    let bytes = std::fs::read(path).ok()?;
                    self.open[free] = Some(Open { bytes, at: 0 });
                    Some(free as u16 + 1)
                });
                let number = number.unwrap_or(0).to_le_bytes();
                Some(vec![(self.answers_at, number.to_vec())])
            }
            command::FILE_CLOSE => {
                if let Some(open) = usize::from(word(0)).checked_sub(1).and_then(|n| self.open.get_mut(n)) {
                    *open = None;
                }
                Some(Vec::new())
            }
            command::FILE_READ => {
                let answers_at = self.answers_at;
                let to = long(2) & 0x7ffff;
                let file = self.file(word(0))?;
                let from = file.at.min(file.bytes.len());
                let count = (long(6) as usize).min(file.bytes.len() - from).min(0x80000);
                let bytes = file.bytes[from..from + count].to_vec();
                file.at = from + count;
                Some(vec![(to, bytes), (answers_at, (count as u32).to_le_bytes().to_vec())])
            }
            command::FILE_SEEK => {
                let (offset, origin) = (long(2) as i32, given[6]);
                let file = self.file(word(0))?;
                let from = match origin {
                    0 => 0,
                    1 => file.at,
                    2 => file.bytes.len(),
                    _ => return None,
                };
                let at = from.checked_add_signed(offset as isize)?;
                (at <= file.bytes.len()).then_some(())?;
                file.at = at;
                Some(Vec::new())
            }
            command::FOLDER => self
                .browse(components(&String::from_utf8_lossy(given)))
                .then(Vec::new),
            _ => None,
        }
    }

    fn file(&mut self, number: u16) -> Option<&mut Open> {
        self.open.get_mut(usize::from(number).checked_sub(1)?)?.as_mut()
    }

    /// The block of the folder, in the page of the listings.
    fn listing(&mut self) -> (u32, Vec<u8>) {
        let most = usize::from(self.block_most);
        let folder = self.path(&self.folder);
        let block = &self.entries[(self.block * most).min(self.entries.len())..];
        let shown = &block[..block.len().min(most)];
        let mut page = vec![0; BLOCK_END];
        for (index, entry) in shown.iter().enumerate() {
            let path = folder.join(&entry.name);
            let place = self.listed.iter().position(|listed| *listed == path).unwrap_or_else(|| {
                self.listed.push(path);
                self.listed.len() - 1
            }) as u32
                + 1;
            let slot = &mut page[index * ENTRY_SIZE..][..ENTRY_SIZE];
            slot[..ENTRY_LENGTH].copy_from_slice(&place.to_le_bytes());
            slot[ENTRY_LENGTH..ENTRY_ATTRIBUTES].copy_from_slice(&entry.size.to_le_bytes());
            slot[ENTRY_ATTRIBUTES] = if entry.folder { 0x10 } else { 0x20 };
            for (to, byte) in slot[ENTRY_NAME..].iter_mut().zip(shown_name(&entry.name)) {
                *to = byte;
            }
            page[BLOCK_ORDER + index] = index as u8;
        }
        let around = [
            (block.len() > shown.len(), MORE_AFTER),
            (self.block > 0, MORE_BEFORE),
            (!self.folder.is_empty(), HAS_PARENT),
        ];
        page[BLOCK_AROUND] = around.iter().filter(|(is, _)| *is).map(|(_, bit)| bit).sum();
        page[BLOCK_COUNT] = shown.len() as u8;
        let total = u16::try_from(self.entries.len()).unwrap_or(u16::MAX);
        page[FOLDER_COUNT..].copy_from_slice(&total.to_le_bytes());
        (ANSWER_PAGE, page)
    }
}

/// An answer with nothing but its status.
fn status(status: u8) -> CartridgeAnswer {
    CartridgeAnswer::Write(vec![(STATUS, vec![status])])
}

impl CartridgeDevice for C4Cpc {
    fn read(&mut self, page: u8, offset: u16) -> CartridgeAnswer {
        match self.knock.read(page, offset) {
            Some(byte) => self.receive(byte),
            None => CartridgeAnswer::Nothing,
        }
    }

    fn power_on(&mut self) -> Result<Cartridge, String> {
        self.forget();
        self.look_at_the_slots();
        // the menu starts in the folder it comes from
        let folder = Self::slot_folder(self.switches);
        if !self.browse(folder.to_vec()) {
            self.browse(Vec::new());
        }
        match self.slot_file(self.switches) {
            Some(file) => self.load(&file),
            // nothing at the top of the slot: the memory stays erased
            None => {
                self.loaded = None;
                Ok(Cartridge::from_rom(&[0xff])?.in_ram())
            }
        }
    }

    fn name(&self) -> &'static str {
        "the C4CPC"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn has_extension(name: &str, extensions: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extensions.iter().any(|e| extension.eq_ignore_ascii_case(e)))
}

/// The parts of a path of the card. (`..` goes up, not above the card.)
fn components(path: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part.to_owned()),
        }
    }
    parts
}

/// The folders, then the files of a folder, each by name. What the host hides, and names that are
/// not Unicode, are left out.
fn list(folder: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            // (what a link leads to)
            let about = std::fs::metadata(entry.path()).ok()?;
            let folder = about.is_dir();
            let size = if folder { 0 } else { u32::try_from(about.len()).unwrap_or(u32::MAX) };
            (!name.starts_with('.')).then_some(Entry { name, folder, size })
        })
        .collect();
    entries.sort_by_key(|entry| (!entry.folder, entry.name.to_lowercase(), entry.name.clone()));
    entries
}

/// A name in the CPC's characters.
fn shown_name(name: &str) -> impl Iterator<Item = u8> + '_ {
    name.chars()
        .map(|c| if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'?' })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card in a folder of its own, removed at the end.
    struct Card(PathBuf);

    impl Card {
        fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
            let root = std::env::temp_dir().join(format!("bemu_c4cpc_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for (file, bytes) in files {
                let path = root.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, bytes).unwrap();
            }
            Self(root)
        }
    }

    impl Drop for Card {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The cartridge's memory, as the program sees it.
    fn send(c4cpc: &mut C4Cpc, memory: &mut Cartridge, byte: u8) -> u8 {
        let offset = 0x3f00 | u16::from(byte);
        for page in KNOCK_PAGES {
            match c4cpc.read(page, offset) {
                CartridgeAnswer::Nothing => {}
                CartridgeAnswer::Write(runs) => {
                    for (address, bytes) in runs {
                        memory.write(address, &bytes);
                    }
                }
                CartridgeAnswer::Load(cartridge) => *memory = *cartridge,
            }
        }
        read(memory, STATUS)
    }

    fn read(memory: &Cartridge, address: u32) -> u8 {
        use bemu_chips::memory::Readable;
        memory.page((address >> 14) as u8).read((address & 0x3fff) as u16)
    }

    /// A command and its parameters: the last status, then the end of the command.
    fn run(c4cpc: &mut C4Cpc, memory: &mut Cartridge, bytes: &[u8]) -> u8 {
        let mut status = 0;
        for (index, &byte) in bytes.iter().enumerate() {
            status = send(c4cpc, memory, byte);
            assert!(index + 1 == bytes.len() || status == WANTS_A_BYTE, "{bytes:02x?} at {index}");
        }
        send(c4cpc, memory, command::END);
        status
    }

    fn text(memory: &Cartridge, address: u32) -> String {
        (address..).map(|a| read(memory, a)).take_while(|&b| b != 0).map(char::from).collect()
    }

    fn names(memory: &Cartridge) -> Vec<String> {
        (0..u32::from(read(memory, ANSWER_PAGE + BLOCK_COUNT as u32)))
            .map(|i| u32::from(read(memory, ANSWER_PAGE + BLOCK_ORDER as u32 + i)))
            .map(|entry| text(memory, ANSWER_PAGE + entry * ENTRY_SIZE as u32 + ENTRY_NAME as u32))
            .collect()
    }

    fn around(memory: &Cartridge) -> u8 {
        read(memory, ANSWER_PAGE + BLOCK_AROUND as u32)
    }

    #[test]
    fn the_switches_choose_the_slot_and_a_cpr_goes_before_a_bin() {
        let cpr = [b"RIFF\x0e\0\0\0AMS!cb00\x02\0\0\0".as_slice(), &[0x42, 0]].concat();
        let card = Card::new(
            "slots",
            &[("_C4CPC/2/a.bin", &[1, 2]), ("_C4CPC/2/b.CPR", &cpr), ("_C4CPC/A/game.bin", &[7; 0x4001])],
        );
        let mut c4cpc = C4Cpc::open(&card.0).unwrap();
        assert_eq!(c4cpc.switches(), 2, "no menu in F: the first slot filled");
        assert_eq!(c4cpc.slot_file(2).unwrap().file_name().unwrap(), "b.CPR");
        use bemu_chips::memory::Readable;
        assert_eq!(c4cpc.power_on().unwrap().page(0).read(0), 0x42);
        c4cpc.set_switches(10);
        let cartridge = c4cpc.power_on().unwrap();
        assert_eq!(cartridge.page_count(), 32, "512K of RAM, whatever the file");
        assert_eq!((cartridge.page(1).read(0), cartridge.page(1).read(1)), (7, 0xff));
        c4cpc.set_switches(3);
        assert_eq!(c4cpc.power_on().unwrap().page(0).read(0), 0xff, "an empty slot");
        assert_eq!(c4cpc.loaded(), None);
        assert!(C4Cpc::open(&card.0.join("_C4CPC")).is_err(), "no slot there");
    }

    /// A slot is a folder like another: with folders and files, at any depth.
    #[test]
    fn a_slot_holds_folders_and_files() {
        let card = Card::new(
            "folders",
            &[
                ("_C4CPC/4/Games/Arcade/Klax.bin", &[1]),
                ("_C4CPC/4/Games/Sonic.bin", &[2]),
                ("_C4CPC/4/Demos/Crtc3.bin", &[3]),
                ("_C4CPC/4/Demos/notes.txt", &[4]),
            ],
        );
        let mut c4cpc = C4Cpc::open(&card.0).expect("a card whose slots only hold folders");
        assert_eq!(c4cpc.switches(), 15);
        c4cpc.set_switches(4);
        assert_eq!(c4cpc.slots()[4], None, "nothing to start at its top");
        let names = |c4cpc: &C4Cpc, folder: &str| -> Vec<(String, bool)> {
            c4cpc.folder(folder).into_iter().map(|e| (e.name, e.folder)).collect()
        };
        assert_eq!(names(&c4cpc, "/_C4CPC/4"), [("Demos".into(), true), ("Games".into(), true)]);
        assert_eq!(names(&c4cpc, "/_C4CPC/4/Games"), [("Arcade".into(), true), ("Sonic.bin".into(), false)]);
        use bemu_chips::memory::Readable;
        let cartridge = c4cpc.start("/_C4CPC/4/Games/Arcade/Klax.bin").unwrap();
        assert_eq!(cartridge.page(0).read(0), 1);
        assert!(c4cpc.start("/_C4CPC/4/Games/None.bin").is_err());
        assert!(c4cpc.loaded().unwrap().ends_with("Klax.bin"));
    }

    #[test]
    fn a_byte_is_four_reads_in_a_row() {
        let mut knock = Knock::default();
        let mut read = |reads: &[(u8, u16)]| {
            reads.iter().map(|&(page, offset)| knock.read(page, offset)).last().unwrap()
        };
        assert_eq!(read(&[(0x15, 0x3f08), (0x0a, 0x3f08), (0x15, 0x3f08), (0x0a, 0x3f08)]), Some(8));
        // a read elsewhere, another byte
        assert_eq!(read(&[(0x15, 0x3f08), (0x0a, 0x3f08), (0, 0), (0x15, 0x3f08), (0x0a, 0x3f08)]), None);
        assert_eq!(read(&[(0x15, 0x3f08), (0x0a, 0x3f08)]), Some(8), "the byte the last two began");
        assert_eq!(read(&[(0x15, 0x3f08), (0x0a, 0x3f09), (0x15, 0x3f08), (0x0a, 0x3f08)]), None);
    }

    #[test]
    fn the_menu_browses_the_card_and_starts_a_cartridge() {
        let card = Card::new(
            "menu",
            &[
                ("_C4CPC/F/menu.bin", &[1]),
                ("Games/Klax.bin", &[2]),
                ("Games/More/x.bin", &[3]),
                ("demo.bin", &[4]),
                ("readme.txt", &[5]),
            ],
        );
        let mut c = C4Cpc::open(&card.0).unwrap();
        let mut m = c.power_on().unwrap();
        assert_eq!(c.switches(), 15);
        assert_eq!(run(&mut c, &mut m, &[command::CARD]), DONE);
        assert_eq!(read(&m, STATUS), 0xff, "the cartridge's own byte once the command ends");
        assert_eq!(run(&mut c, &mut m, &[command::VERSION]), DONE);
        assert_eq!(text(&m, ANSWER_PAGE), VERSION);
        run(&mut c, &mut m, &[command::SLOT]);
        assert_eq!(text(&m, ANSWER_PAGE), "/_C4CPC/F");
        // the root: every file is there, a text too
        assert_eq!(run(&mut c, &mut m, b"\x97/\0"), DONE);
        assert_eq!(run(&mut c, &mut m, &[command::FIRST]), DONE);
        assert_eq!(names(&m), ["_C4CPC", "Games", "demo.bin", "readme.txt"]);
        assert_eq!(around(&m), 0);
        assert_eq!(run(&mut c, &mut m, &[command::PARENT]), FAILED, "nothing above");
        // into Games, and up
        assert_eq!(run(&mut c, &mut m, &[command::OPEN, 1]), DONE);
        run(&mut c, &mut m, &[command::FIRST]);
        assert_eq!(names(&m), ["More", "Klax.bin"]);
        assert_eq!(around(&m), HAS_PARENT);
        assert_eq!(read(&m, ANSWER_PAGE + ENTRY_ATTRIBUTES as u32), 0x10);
        assert_eq!(run(&mut c, &mut m, &[command::PARENT]), DONE);
        // what is not there
        assert_eq!(run(&mut c, &mut m, &[command::OPEN, 200]), FAILED);
        assert_eq!(run(&mut c, &mut m, b"\x97/None\0"), FAILED);
        assert_eq!(run(&mut c, &mut m, &[0x55]), UNKNOWN);
        assert_eq!(run(&mut c, &mut m, b"\x97Games\0"), DONE);
        assert_eq!(run(&mut c, &mut m, &[command::OPEN, 1]), LOADED);
        assert_eq!(read(&m, 0), 2);
        assert_eq!(read(&m, STATUS), 0xff);
        assert!(c.loaded().unwrap().ends_with("Games/Klax.bin"));
    }

    #[test]
    fn a_large_folder_comes_in_blocks_that_follow_one_another() {
        let files: Vec<String> = (0..300).map(|i| format!("_C4CPC/F/{i:03}.bin")).collect();
        let files: Vec<(&str, &[u8])> = files.iter().map(|n| (n.as_str(), [0u8].as_slice())).collect();
        let card = Card::new("blocks", &files);
        let mut c = C4Cpc::open(&card.0).unwrap();
        let mut m = c.power_on().unwrap();
        assert_eq!(run(&mut c, &mut m, &[command::BLOCK, 247]), DONE);
        assert_eq!(run(&mut c, &mut m, &[command::FIRST]), DONE);
        assert_eq!(names(&m).len(), 247);
        assert_eq!(around(&m), HAS_PARENT | MORE_AFTER);
        assert_eq!(run(&mut c, &mut m, &[command::PREVIOUS]), FAILED);
        assert_eq!(run(&mut c, &mut m, &[command::NEXT]), DONE);
        assert_eq!((names(&m)[0].as_str(), names(&m).len()), ("247.bin", 53));
        assert_eq!(around(&m), HAS_PARENT | MORE_BEFORE);
        assert_eq!(run(&mut c, &mut m, &[command::NEXT]), FAILED);
        assert_eq!(run(&mut c, &mut m, &[command::BLOCK, 0]), FAILED, "250 then");
        assert_eq!(c.block_most, 250);
    }

    /// As the menu's text viewer does: the entry of the listing opens the file, which is read
    /// by pieces into pages of the cartridge's memory.
    #[test]
    fn a_program_reads_a_file() {
        let text: Vec<u8> = (0..0x5000u32).map(|i| (i % 251) as u8).collect();
        let card = Card::new("read", &[("_C4CPC/F/notes.txt", &text)]);
        let mut c = C4Cpc::open(&card.0).unwrap();
        let mut m = c.power_on().unwrap();
        run(&mut c, &mut m, &[command::FIRST]);
        let entry: Vec<u8> = (0..9).map(|i| read(&m, ANSWER_PAGE + i)).collect();
        assert_eq!(entry[4..8], 0x5000u32.to_le_bytes(), "its size");
        // the answers at the start of the page &0F
        assert_eq!(run(&mut c, &mut m, &[command::ANSWERS_AT, 0, 0xc0, 0x03]), DONE);
        let answers = 0x0f << 14;
        assert_eq!(run(&mut c, &mut m, &[&[command::FILE_OPEN], &entry[..], &[0]].concat()), DONE);
        let file = [read(&m, answers), read(&m, answers + 1)];
        assert_ne!(file, [0, 0]);
        // from &4000, 16K asked for in the page &10 (&90 as the menu says it)
        let seek = [&[command::FILE_SEEK], &file[..], &0x4000u32.to_le_bytes(), &[0]].concat();
        assert_eq!(run(&mut c, &mut m, &seek), DONE);
        let to = 0x90u32 << 14;
        let ask = [&[command::FILE_READ], &file[..], &to.to_le_bytes(), &0x4000u32.to_le_bytes()].concat();
        assert_eq!(run(&mut c, &mut m, &ask), DONE);
        assert_eq!((read(&m, answers), read(&m, answers + 1)), (0x00, 0x10), "the &1000 left");
        assert_eq!(read(&m, 0x10 << 14), text[0x4000]);
        assert_eq!(read(&m, (0x10 << 14) + 0xfff), text[0x4fff]);
        assert_eq!(run(&mut c, &mut m, &[command::FILE_CLOSE, file[0], file[1]]), DONE);
        assert_eq!(run(&mut c, &mut m, &ask), FAILED, "closed");
    }

    #[test]
    fn a_path_does_not_leave_the_card() {
        assert_eq!(components("/a//./b/../c/"), ["a", "c"]);
        assert!(components("../../etc/..").is_empty());
    }
}
