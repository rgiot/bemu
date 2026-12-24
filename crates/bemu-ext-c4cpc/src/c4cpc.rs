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
//! - The menu speaks to the microcontroller by reading, the cartridge port having no write line:
//!   a byte is the low half of an address in &3F00-&3FFF read in the pages &15, &0A, &15 and
//!   &0A in turn. The microcontroller answers in the page &1F, its status last (&3FFF).
//!
//! No documentation of that dialogue was found. What is here follows what TuxAPE
//! (<https://github.com/thomas-bressel/tux-ape>, Thomas Bressel) does, whose author worked it out by
//! running CprSelect V1.2: the bytes and the addresses come from there, the code does not. It
//! has not been tried with CprSelect itself in bemu, nor against a real C4CPC.

use bemu_chips::asic::Cartridge;
use bemu_chips::cartridge_port::{CartridgeAnswer, CartridgeDevice};
use std::path::{Path, PathBuf};

/// The pages a byte is read in, one after the other.
const KNOCK_PAGES: [u8; 4] = [0x15, 0x0a, 0x15, 0x0a];
/// The page the microcontroller answers in, and where its status is.
const ANSWER_PAGE: u8 = 0x1f;
const STATUS: usize = 0x3fff;

/// The statuses.
const DONE: u8 = 0x80;
const RESTARTING: u8 = 0x81;
const WANTS_A_BYTE: u8 = 0x8c;
const FAILED: u8 = 0x8f;

/// The firmware's version, as it tells it.
const VERSION: &str = "1_00_03";

/// A folder is given in blocks of up to `BLOCK_ENTRIES`, each `BLOCK_STEP` further than the one
/// before (a few entries are in both).
const BLOCK_ENTRIES: usize = 250;
const BLOCK_STEP: usize = 247;
/// An entry of a block: its size, and in it the FAT attributes and the name.
const ENTRY_SIZE: usize = 64;
const ENTRY_ATTRIBUTES: usize = 8;
const ENTRY_NAME: usize = 9;
/// After the entries: the order to show them in, what is before, after and above the block, how
/// many entries it has, and how many the folder has (two bytes).
const BLOCK_ORDER: usize = 0x3e80;
const BLOCK_AROUND: usize = 0x3f7a;
const BLOCK_COUNT: usize = 0x3f7b;
const FOLDER_COUNT: usize = 0x3f7c;
const MORE_AFTER: u8 = 1 << 0;
const MORE_BEFORE: u8 = 1 << 1;
const HAS_PARENT: u8 = 1 << 2;

/// A cartridge or a folder of the card.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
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

/// A command whose parameter is being received.
#[derive(Debug, Clone, PartialEq)]
enum Waiting {
    /// The folder to browse: its path, ended by a zero.
    Path(Vec<u8>),
    /// What to list. (What its values mean is not known: everything is listed.)
    Filter,
    /// The entry of the block to open.
    Entry,
}

pub struct C4Cpc {
    /// The micro SD card.
    card: PathBuf,
    /// The four switches: the slot, 0 to 15.
    switches: u8,
    knock: Knock,
    waiting: Option<Waiting>,
    /// The folder being browsed, from the card's root, what it holds and the block given.
    folder: Vec<String>,
    entries: Vec<Entry>,
    block: usize,
    /// The page &1F as last given.
    answer: Box<[u8; 0x4000]>,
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
            waiting: None,
            folder: Vec::new(),
            entries: Vec::new(),
            block: 0,
            answer: Box::new([0; 0x4000]),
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
    /// folders, then its cartridges.
    pub fn folder(&self, folder: &str) -> Vec<Entry> {
        list(&self.path(&components(folder)))
    }

    /// The memory filled from any cartridge of the card, given from its root, as the menu does.
    pub fn start(&mut self, file: &str) -> Result<Cartridge, String> {
        let mut folder = components(file);
        let path = self.path(&folder);
        let cartridge = self.load(&path)?;
        self.knock = Knock::default();
        self.waiting = None;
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
        Ok(cartridge.in_ram())
    }

    fn browse(&mut self, folder: Vec<String>) {
        self.entries = list(&self.path(&folder));
        self.folder = folder;
        self.block = 0;
    }

    /// A byte from the program: a command, or the parameter of one.
    fn receive(&mut self, byte: u8) -> CartridgeAnswer {
        let status = match self.waiting.take() {
            None => self.command(byte),
            Some(Waiting::Path(mut path)) if byte != 0 => {
                path.push(byte);
                self.waiting = Some(Waiting::Path(path));
                WANTS_A_BYTE
            }
            Some(Waiting::Path(path)) => {
                self.browse(components(&String::from_utf8_lossy(&path)));
                DONE
            }
            Some(Waiting::Filter) => DONE,
            Some(Waiting::Entry) => match self.entry(byte) {
                Some(entry) if entry.folder => {
                    let mut folder = self.folder.clone();
                    folder.push(entry.name);
                    self.browse(folder);
                    DONE
                }
                Some(entry) => match self.load(&self.path(&self.folder).join(entry.name)) {
                    Ok(cartridge) => {
                        self.answer[STATUS] = RESTARTING;
                        return CartridgeAnswer::Load(Box::new(cartridge));
                    }
                    Err(_) => FAILED,
                },
                None => FAILED,
            },
        };
        self.answer[STATUS] = status;
        self.answer[STATUS - 1] = 0;
        CartridgeAnswer::Page(ANSWER_PAGE, self.answer.clone())
    }

    /// Entry `index` of the block given.
    fn entry(&self, index: u8) -> Option<Entry> {
        self.entries
            .get(self.block * BLOCK_STEP + usize::from(index))
            .cloned()
    }

    fn command(&mut self, command: u8) -> u8 {
        let wait = |waiting| (Some(waiting), WANTS_A_BYTE);
        let (waiting, status) = match command {
            // is there a card
            0x00 => (None, DONE),
            // the folder's first block, the next one, the one before
            0x01 => {
                self.browse(self.folder.clone());
                self.give_block();
                (None, DONE)
            }
            0x02 if (self.block + 1) * BLOCK_STEP < self.entries.len() => {
                self.block += 1;
                self.give_block();
                (None, DONE)
            }
            0x03 if self.block > 0 => {
                self.block -= 1;
                self.give_block();
                (None, DONE)
            }
            0x02 | 0x03 => (None, FAILED),
            0x07 => wait(Waiting::Filter),
            0x08 => {
                self.give_text(VERSION);
                (None, DONE)
            }
            // the folder above
            0x09 => {
                let mut folder = self.folder.clone();
                folder.pop();
                self.browse(folder);
                (None, DONE)
            }
            0x0a => {
                self.give_text(&format!("/{}", self.folder.join("/")));
                (None, DONE)
            }
            0x81 => wait(Waiting::Entry),
            0x97 => wait(Waiting::Path(Vec::new())),
            // (&40 ends a command; the others are not known)
            _ => (None, DONE),
        };
        self.waiting = waiting;
        status
    }

    fn give_text(&mut self, text: &str) {
        let text = &text.as_bytes()[..text.len().min(0xff)];
        self.answer[..0x100].fill(0);
        self.answer[..text.len()].copy_from_slice(text);
    }

    fn give_block(&mut self) {
        let first = self.block * BLOCK_STEP;
        let block = &self.entries[first.min(self.entries.len())..];
        let shown = &block[..block.len().min(BLOCK_ENTRIES)];
        let page = &mut self.answer;
        page.fill(0);
        for (index, (entry, slot)) in shown.iter().zip(page.chunks_mut(ENTRY_SIZE)).enumerate() {
            debug_assert!(index < BLOCK_ENTRIES);
            slot[ENTRY_ATTRIBUTES] = if entry.folder { 0x10 } else { 0x20 };
            // (a zero ends the name)
            for (to, byte) in slot[ENTRY_NAME..ENTRY_SIZE - 1].iter_mut().zip(shown_name(&entry.name)) {
                *to = byte;
            }
        }
        for index in 0..shown.len() {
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
        page[FOLDER_COUNT..FOLDER_COUNT + 2].copy_from_slice(&total.to_le_bytes());
    }
}

impl CartridgeDevice for C4Cpc {
    fn read(&mut self, page: u8, offset: u16) -> CartridgeAnswer {
        match self.knock.read(page, offset) {
            Some(byte) => self.receive(byte),
            None => CartridgeAnswer::Nothing,
        }
    }

    fn power_on(&mut self) -> Result<Cartridge, String> {
        self.knock = Knock::default();
        self.waiting = None;
        self.answer.fill(0);
        self.look_at_the_slots();
        // the menu starts in the folder it comes from
        let folder = Self::slot_folder(self.switches);
        self.browse(folder.to_vec());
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

/// The folders, then the cartridges of a folder, each by name. What the host hides, and names
/// that are not Unicode, are left out.
fn list(folder: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let folder = entry.path().is_dir();
            (!name.starts_with('.') && (folder || has_extension(&name, &["cpr", "bin"])))
                .then_some(Entry { name, folder })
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

    fn send(c4cpc: &mut C4Cpc, byte: u8) -> CartridgeAnswer {
        let offset = 0x3f00 | u16::from(byte);
        for page in &KNOCK_PAGES[..3] {
            assert!(matches!(c4cpc.read(*page, offset), CartridgeAnswer::Nothing));
        }
        c4cpc.read(KNOCK_PAGES[3], offset)
    }

    /// The page the bytes of a command get at the end.
    fn page(c4cpc: &mut C4Cpc, bytes: &[u8]) -> Box<[u8; 0x4000]> {
        let mut last = None;
        for &byte in bytes {
            match send(c4cpc, byte) {
                CartridgeAnswer::Page(ANSWER_PAGE, page) => last = Some(page),
                _ => panic!("no answer to {byte:02x}"),
            }
        }
        last.unwrap()
    }

    fn text(page: &[u8]) -> String {
        page.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect()
    }

    fn names(page: &[u8; 0x4000]) -> Vec<String> {
        (0..usize::from(page[BLOCK_COUNT]))
            .map(|i| usize::from(page[BLOCK_ORDER + i]) * ENTRY_SIZE)
            .map(|at| text(&page[at + ENTRY_NAME..at + ENTRY_SIZE]))
            .collect()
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
        let mut c4cpc = C4Cpc::open(&card.0).unwrap();
        c4cpc.power_on().unwrap();
        assert_eq!(c4cpc.switches(), 15);
        assert_eq!(page(&mut c4cpc, &[0x00])[STATUS], DONE);
        assert_eq!(text(&page(&mut c4cpc, &[0x08])[..]), VERSION);
        assert_eq!(text(&page(&mut c4cpc, &[0x0a])[..]), "/_C4CPC/F");
        // to the root
        assert_eq!(page(&mut c4cpc, &[0x97])[STATUS], WANTS_A_BYTE);
        assert_eq!(page(&mut c4cpc, b"/")[STATUS], WANTS_A_BYTE);
        assert_eq!(page(&mut c4cpc, &[0])[STATUS], DONE);
        let root = page(&mut c4cpc, &[0x01]);
        assert_eq!(names(&root), ["_C4CPC", "Games", "demo.bin"]);
        assert_eq!(root[BLOCK_AROUND], 0);
        // into Games, and up
        let games = names(&root).iter().position(|name| name == "Games").unwrap() as u8;
        assert_eq!(page(&mut c4cpc, &[0x81, games])[STATUS], DONE);
        let games = page(&mut c4cpc, &[0x01]);
        assert_eq!(names(&games), ["More", "Klax.bin"]);
        assert_eq!((games[ENTRY_ATTRIBUTES], games[ENTRY_SIZE + ENTRY_ATTRIBUTES]), (0x10, 0x20));
        assert_eq!(games[BLOCK_AROUND], HAS_PARENT);
        page(&mut c4cpc, &[0x09]);
        assert_eq!(text(&page(&mut c4cpc, &[0x0a])[..]), "/");
        // an entry that is not there, then Klax
        assert_eq!(page(&mut c4cpc, &[0x81, 200])[STATUS], FAILED);
        page(&mut c4cpc, b"\x97Games\0");
        page(&mut c4cpc, &[0x81]);
        let CartridgeAnswer::Load(cartridge) = send(&mut c4cpc, 1) else {
            panic!("Klax does not start");
        };
        use bemu_chips::memory::Readable;
        assert_eq!(cartridge.page(0).read(0), 2);
        assert!(c4cpc.loaded().unwrap().ends_with("Games/Klax.bin"));
    }

    #[test]
    fn a_large_folder_comes_in_blocks() {
        let names_of: Vec<String> = (0..300).map(|i| format!("_C4CPC/F/{i:03}.bin")).collect();
        let files: Vec<(&str, &[u8])> = names_of.iter().map(|n| (n.as_str(), [0u8].as_slice())).collect();
        let card = Card::new("blocks", &files);
        let mut c4cpc = C4Cpc::open(&card.0).unwrap();
        c4cpc.power_on().unwrap();
        let first = page(&mut c4cpc, &[0x01]);
        assert_eq!(names(&first).len(), BLOCK_ENTRIES);
        assert_eq!(first[BLOCK_AROUND], HAS_PARENT | MORE_AFTER);
        assert_eq!(first[FOLDER_COUNT..FOLDER_COUNT + 2], 300u16.to_le_bytes());
        assert_eq!(page(&mut c4cpc, &[0x03])[STATUS], FAILED);
        let second = page(&mut c4cpc, &[0x02]);
        assert_eq!(names(&second)[0], "247.bin");
        assert_eq!(second[BLOCK_AROUND], HAS_PARENT | MORE_BEFORE);
        assert_eq!(page(&mut c4cpc, &[0x02])[STATUS], FAILED);
    }

    #[test]
    fn a_path_does_not_leave_the_card() {
        assert_eq!(components("/a//./b/../c/"), ["a", "c"]);
        assert!(components("../../etc/..").is_empty());
    }
}
