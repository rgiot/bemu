//! The PicoGX (Rodrik Studio): a cartridge for the 464+, the 6128+ and the GX4000, its ROM the
//! flash of a Raspberry Pi Pico 2, which fills it from a micro SD card, here a folder of the host's.
//!
//! - At power on it shows its menu, which browses the card. The menu is in the firmware, which bemu
//!   does not come with: it is taken from the firmware's file (`PicoGX_1.2.3.uf2`, the releases of
//!   <https://github.com/Neo2003/PicoGX>) at the top of the card, downloaded there when it has none
//!   ([`PicoGx::fetch_firmware`]). Without it, as without a card, the last cartridge started is
//!   there.
//! - A program speaks to it by reading, the cartridge port having no write line: the addresses
//!   &133C, &25C4 then the command's number, one after the other, in the cartridge's page 0. That,
//!   the 16K a cartridge can save and the cartridges of more than 512K are in its `Programming.md`.
//!   The commands &10 and &11, for the groups of a CRO, are those the integration guide of the
//!   format proposes (see `bemu_chips::cartridge::groups`).
//! - The commands of the menu (0 to 4), then the number of an entry as one more address read, are
//!   not: they were read from the menu and the firmware 1.2.3, and so was what they write in the
//!   menu's page.
//!
//! Not here: the DSK files, which the firmware runs with ROMs of its own; the reset button
//! of the machine, which only the PicoGX's second hardware notices, leaves the cartridge in place.

use bemu_chips::asic::Cartridge;
use bemu_chips::cartridge_port::{CartridgeAnswer, CartridgeDevice};
use bemu_media::card_folder::{components, has_extension, list, path_of};
use std::path::{Path, PathBuf};

pub use bemu_media::card_folder::Entry;

/// The files the cartridge loads.
pub const CARTRIDGES: &[&str] = &["cpr", "bin", "xpr", "cro"];

const PAGE: usize = 0x4000;
/// The pages the cartridge port reaches: a cartridge of more has blocks (see [`Rom::block`]).
const PORT_PAGES: usize = 32;
/// The blocks a program can choose.
const BLOCKS: usize = 3;

/// The two reads before a command.
const CONTACT: [u16; 2] = [0x133c, 0x25c4];

/// The commands, by the third address read.
mod command {
    /// The menu's: the text beside an entry, another page, an entry started, a folder entered,
    /// the folder above.
    pub const TEXT: u16 = 0;
    pub const PAGE: u16 = 1;
    pub const START: u16 = 2;
    pub const FOLDER: u16 = 3;
    pub const PARENT: u16 = 4;
    /// Any cartridge's: its save read in place of the page 0, or written, and the end of both.
    pub const READ_SAVE: u16 = 5;
    pub const WRITE_SAVE: u16 = 6;
    pub const STOP: u16 = 7;
    /// For a CRO: another of its groups, and which one is there (see [`NO_CRO`]).
    pub const GROUP_SELECT: u8 = 0x10;
    pub const GROUP_QUERY: u8 = 0x11;
}

/// What [`command::GROUP_QUERY`] answers, the last byte first, when the cartridge is not a CRO: no
/// group, then "no CRO". (The groups of a CRO answer themselves.)
const NO_CRO: [u8; 2] = [2, 0];

/// The menu's page: what the Pico writes in it.
mod menu_page {
    /// The text of an entry, line after line, and the screen's line of its first.
    pub const TEXT: usize = 0x3900;
    pub const TEXT_LINE: usize = 0x3d84;
    /// The inks: the loading screen's paper, text and bar, then the menu's paper and text.
    pub const LOADING_INKS: usize = 0x3d85;
    pub const MENU_INKS: usize = 0x3d88;
    /// Which entries are folders.
    pub const FOLDERS: usize = 0x3d8a;
    /// The first entry is the last cartridge started.
    pub const LAST_IS_FIRST: usize = 0x3d9a;
    /// The last command changed the list.
    pub const CHANGED: usize = 0x3d9b;
    /// "Page 1/2", on the right of ten characters.
    pub const PAGE_NUMBER: usize = 0x3d9c;
    pub const NAMES: usize = 0x3da8;
    /// What is left to do of a command (the length of the loading bar): 0 when done.
    pub const STATUS: usize = 0x3fff;
}

/// The entries of a page of the menu, and of a folder.
const MENU_ENTRIES: usize = 13;
const FOLDER_ENTRIES: usize = 260;
/// The characters of a name in the menu.
const NAME_LENGTH: usize = 45;
/// The menu's pictures: the arrow of the folder above, a folder, a text beside a name.
const PARENT_SIGN: u8 = 0x1e;
const FOLDER_SIGN: u8 = 0x1f;
const TEXT_SIGN: u8 = 0x81;

const SAVE_SIZE: usize = PAGE;
const SAVES_FOLDER: &str = "saves";
const SETTINGS: &str = "PicoGX.cfg";

/// The firmware downloaded: the version whose commands these are.
const FIRMWARE: &str = "PicoGX_1.2.3.uf2";
const FIRMWARE_URL: &str = "https://github.com/Neo2003/PicoGX/releases/download/1.2.3/PicoGX_1.2.3.uf2";

/// A line of the menu: what it shows, and what it is on the card.
struct Line {
    shown: Vec<u8>,
    is: What,
    /// The file whose text the menu shows.
    text: Option<PathBuf>,
}

#[derive(Clone, PartialEq)]
enum What {
    Parent,
    Folder(String),
    Cartridge(PathBuf),
}

/// The menu while it is in the cartridge's memory.
#[derive(Default)]
struct Menu {
    /// The folder shown, from the card's root. `None`: not read yet.
    lines: Option<Vec<Line>>,
    folder: Vec<String>,
    page: usize,
    /// A cartridge asked for: it takes the menu's place once the menu has seen it is ready.
    ready: Option<PathBuf>,
}

/// A cartridge's ROM.
#[derive(Default)]
struct Rom {
    bytes: Vec<u8>,
    /// The pages of a block: 32, or fewer as an XPR says.
    fold: usize,
    /// The block a program chose: the cartridge's memory starts there.
    block: usize,
    /// The groups of a CRO: a program changes the one that is there. (`bytes` is the first one.)
    cro: Option<Cartridge>,
}

impl Rom {
    fn has_blocks(&self) -> bool {
        self.bytes.len() > self.fold * PAGE
    }

    /// What the cartridge port reaches.
    fn seen(&self) -> Result<Cartridge, String> {
        if let Some(cro) = &self.cro {
            return Ok(cro.clone());
        }
        let from = (self.block * self.fold * PAGE).min(self.bytes.len());
        let to = (from + PORT_PAGES * PAGE).min(self.bytes.len());
        // (past the end, the flash is erased)
        let bytes = if from < to { &self.bytes[from..to] } else { &[0xff][..] };
        Ok(Cartridge::from_rom(bytes)?.in_ram())
    }
}

/// What the reads of the page 0 do.
#[derive(Clone, Copy, PartialEq, Default)]
enum Save {
    #[default]
    Closed,
    /// The save is there in place of the page.
    Read,
    /// Each one writes its low byte, at this place of the save.
    Write(usize),
}

/// The reads of the page 0 so far, when they may be a command.
#[derive(Clone, Copy, PartialEq, Default)]
enum Heard {
    #[default]
    Nothing,
    First,
    Contact,
    /// A command of the menu, which waits for its parameter.
    Command(u16),
    /// [`command::GROUP_SELECT`], which waits for the number of the group.
    Group,
}

pub struct PicoGx {
    /// The micro SD card.
    card: PathBuf,
    /// The menu of the firmware found on the card.
    menu_rom: Option<Vec<u8>>,
    menu: Option<Menu>,
    /// The cartridge in the Pico's flash (kept without power).
    last: Option<PathBuf>,
    rom: Rom,
    heard: Heard,
    save: Save,
    save_bytes: Vec<u8>,
    /// The page 0, while the save is there in its place.
    hidden: Vec<u8>,
    /// How many bytes of [`NO_CRO`] are still to give.
    no_cro: usize,
}

impl PicoGx {
    /// A PicoGX with the folder `card` as its micro SD card.
    pub fn open(card: &Path) -> Result<Self, String> {
        if !card.is_dir() {
            return Err(format!("{}: not a folder", card.display()));
        }
        Ok(Self {
            card: card.to_owned(),
            menu_rom: None,
            menu: None,
            last: None,
            rom: Rom::default(),
            heard: Heard::Nothing,
            save: Save::Closed,
            save_bytes: vec![0; SAVE_SIZE],
            hidden: Vec::new(),
            no_cro: 0,
        })
    }

    pub fn card(&self) -> &Path {
        &self.card
    }

    /// The firmware's files at the top of the card, the last by name (the latest version) first.
    fn firmwares(&self) -> Vec<PathBuf> {
        let is_firmware = |entry: &Entry| !entry.folder && has_extension(&entry.name, &["uf2"]);
        let entries = list(&self.card).into_iter().rev().filter(is_firmware);
        entries.map(|entry| self.card.join(entry.name)).collect()
    }

    /// A firmware is at the top of the card.
    pub fn has_firmware(&self) -> bool {
        !self.firmwares().is_empty()
    }

    /// Download the firmware, for its menu, to the top of a card that has none; its name when it
    /// was. To call before the cartridge is switched on.
    pub fn fetch_firmware(&self) -> Result<Option<&'static str>, String> {
        use std::io::Read;
        if self.has_firmware() {
            return Ok(None);
        }
        let error = |e: &dyn std::fmt::Display| format!("{FIRMWARE_URL}: {e}");
        let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(20)).build();
        let response = agent.get(FIRMWARE_URL).call().map_err(|e| error(&e))?;
        let mut bytes = Vec::new();
        let most = 16 << 20;
        response.into_reader().take(most).read_to_end(&mut bytes).map_err(|e| error(&e))?;
        if menu_of_firmware(&bytes).is_none() {
            return Err(error(&"not the PicoGX's firmware"));
        }
        // (whole or not at all: a part of it would pass for the firmware the next time)
        let file = self.card.join(FIRMWARE);
        bemu_base::file::write_whole(&file, &bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(Some(FIRMWARE))
    }

    /// The firmware's menu was on the card at power on.
    pub fn has_menu(&self) -> bool {
        self.menu_rom.is_some()
    }

    /// The menu is in the cartridge's memory.
    pub fn in_menu(&self) -> bool {
        self.menu.is_some()
    }

    /// The last cartridge started: the one in its memory, outside of the menu.
    pub fn last(&self) -> Option<&Path> {
        self.last.as_deref()
    }

    /// What a folder of the card holds, given from the card's root: its folders, then its files.
    pub fn folder(&self, folder: &str) -> Vec<Entry> {
        list(&path_of(&self.card, &components(folder)))
    }

    /// The memory filled from any cartridge of the card, given from its root, as the menu does.
    pub fn start(&mut self, file: &str) -> Result<Cartridge, String> {
        self.load(path_of(&self.card, &components(file)))
    }

    /// The flash filled from `file`, and the memory of its save from its file.
    fn load(&mut self, file: PathBuf) -> Result<Cartridge, String> {
        let error = |e: String| format!("{}: {e}", file.display());
        let bytes = std::fs::read(&file).map_err(|e| error(e.to_string()))?;
        let rom = read_rom(&bytes, &file.to_string_lossy()).map_err(error)?;
        let cartridge = rom.seen()?;
        self.rom = rom;
        self.menu = None;
        self.heard = Heard::Nothing;
        self.save = Save::Closed;
        self.no_cro = 0;
        self.save_bytes = std::fs::read(self.save_file(&file)).unwrap_or_default();
        self.save_bytes.resize(SAVE_SIZE, 0);
        self.last = Some(file);
        Ok(cartridge)
    }

    /// `saves/NAME.sav`, for the cartridge `NAME.cpr` of any folder.
    fn save_file(&self, cartridge: &Path) -> PathBuf {
        let name = cartridge.file_stem().unwrap_or_default().to_string_lossy();
        self.card.join(SAVES_FOLDER).join(format!("{name}.sav"))
    }

    /// The menu's page as it is at power on, with the inks the card asks for.
    fn menu_page(&self) -> Option<Vec<u8>> {
        let mut page = self.menu_rom.clone()?;
        let settings = Settings::read(&self.card);
        if let Some(inks) = settings.menu_inks {
            page[menu_page::MENU_INKS..][..2].copy_from_slice(&inks);
        }
        if let Some(inks) = settings.loading_inks {
            page[menu_page::LOADING_INKS..][..3].copy_from_slice(&inks);
        }
        Some(page)
    }

    /// A read of the page 0 while the menu is there.
    fn menu_reads(&mut self, offset: u16) -> CartridgeAnswer {
        let ready = self.menu.as_mut().and_then(|menu| menu.ready.take());
        match ready {
            Some(file) if usize::from(offset) == menu_page::STATUS => match self.load(file) {
                Ok(cartridge) => CartridgeAnswer::Load(Box::new(cartridge)),
                // (the menu starts what is there: itself, from its beginning)
                Err(_) => {
                    self.menu = Some(Menu::default());
                    CartridgeAnswer::Nothing
                }
            },
            ready => {
                if let Some(menu) = &mut self.menu {
                    menu.ready = ready;
                }
                CartridgeAnswer::Nothing
            }
        }
    }

    /// A command of the menu: what it writes in its page.
    fn menu_command(&mut self, command: u16, parameter: u16) -> CartridgeAnswer {
        let (card, last) = (self.card.clone(), self.last.clone());
        let Some(menu) = &mut self.menu else {
            return CartridgeAnswer::Nothing;
        };
        let mut runs = Vec::new();
        let index = menu.page * MENU_ENTRIES + usize::from(parameter);
        let chosen = |menu: &Menu| {
            let line = menu.lines.as_ref()?.get(index)?;
            Some((line.is.clone(), line.text.clone(), line.shown.clone()))
        };
        match command {
            command::TEXT => {
                let shown = chosen(menu)
                    .and_then(|(_, text, name)| text_box(&std::fs::read(text?).ok()?, &name));
                let (line, bytes) = shown.unwrap_or((0, vec![0]));
                runs.push((menu_page::TEXT_LINE, vec![line]));
                runs.push((menu_page::TEXT, bytes));
            }
            command::PAGE => match &menu.lines {
                // (the menu's first command: its first page, in any case)
                None => {
                    menu.enter(&card, last.as_deref());
                    runs = menu.shown(last.is_some());
                }
                Some(lines) => {
                    let pages = pages(lines.len());
                    menu.page = (menu.page + if parameter == 0 { pages - 1 } else { 1 }) % pages;
                    if pages > 1 {
                        runs = menu.shown(last.is_some());
                    }
                    runs.push((menu_page::CHANGED, vec![u8::from(pages > 1)]));
                }
            },
            command::START => {
                if let Some((What::Cartridge(file), ..)) = chosen(menu) {
                    menu.ready = Some(file);
                }
            }
            command::FOLDER | command::PARENT => {
                let changed = match chosen(menu) {
                    Some((What::Folder(name), ..)) if command == command::FOLDER => {
                        menu.folder.push(name);
                        true
                    }
                    Some((What::Parent, ..)) => menu.folder.pop().is_some(),
                    _ => command == command::PARENT && menu.folder.pop().is_some(),
                };
                if changed {
                    menu.enter(&card, last.as_deref());
                    runs = menu.shown(last.is_some());
                }
                runs.push((menu_page::CHANGED, vec![u8::from(changed)]));
            }
            _ => {}
        }
        runs.push((menu_page::STATUS, vec![0]));
        CartridgeAnswer::Write(runs.into_iter().map(|(at, bytes)| (at as u32, bytes)).collect())
    }

    /// A command of any cartridge, of which `cartridge` is there.
    fn save_command(&mut self, command: u16, cartridge: &Cartridge) -> CartridgeAnswer {
        let before = self.save;
        self.save = match command {
            command::READ_SAVE => Save::Read,
            command::WRITE_SAVE => Save::Write(0),
            _ => Save::Closed,
        };
        if let (Save::Write(written), command::STOP) = (before, command) {
            // the three reads of the command that stops it have been written too
            let from = written.saturating_sub(CONTACT.len() + 1);
            self.save_bytes[from.min(SAVE_SIZE)..written.min(SAVE_SIZE)].fill(0);
            self.write_save();
        }
        match (before, self.save) {
            (Save::Read, Save::Read) => CartridgeAnswer::Nothing,
            (_, Save::Read) => {
                // (of the block or of the group that is there)
                self.hidden = (0..PAGE as u16).map(|at| cartridge.read(0, at)).collect();
                CartridgeAnswer::Write(vec![(0, self.save_bytes.clone())])
            }
            (Save::Read, _) => CartridgeAnswer::Write(vec![(0, std::mem::take(&mut self.hidden))]),
            _ => CartridgeAnswer::Nothing,
        }
    }

    /// The save goes to the card. (The program is not told when it cannot.)
    fn write_save(&self) {
        let Some(cartridge) = &self.last else {
            return;
        };
        let file = self.save_file(cartridge);
        let written = std::fs::create_dir_all(self.card.join(SAVES_FOLDER))
            .and_then(|()| bemu_base::file::write_whole(&file, &self.save_bytes));
        if let Err(e) = written {
            eprintln!("the PicoGX's save {}: {e}", file.display());
        }
    }
}

impl Menu {
    /// Read the folder from the card.
    fn enter(&mut self, card: &Path, last: Option<&Path>) {
        self.page = 0;
        self.lines = Some(folder_lines(card, &self.folder, last));
    }

    /// The page of the list, as the menu reads it.
    fn shown(&self, has_last: bool) -> Vec<(usize, Vec<u8>)> {
        let lines = self.lines.as_deref().unwrap_or_default();
        let from = (self.page * MENU_ENTRIES).min(lines.len());
        let mut folders = vec![0; MENU_ENTRIES];
        let mut names = Vec::new();
        for (line, folder) in lines[from..].iter().zip(&mut folders) {
            *folder = u8::from(!matches!(line.is, What::Cartridge(_)));
            let most = NAME_LENGTH - usize::from(line.text.is_some());
            names.extend(line.shown.iter().take(most));
            names.extend(line.text.is_some().then_some(TEXT_SIGN));
            names.push(0);
        }
        names.push(0);
        let number = format!("Page {}/{}", self.page + 1, pages(lines.len()));
        let last_is_first = has_last && self.folder.is_empty() && self.page == 0;
        vec![
            (menu_page::NAMES, names),
            (menu_page::FOLDERS, folders),
            (menu_page::LAST_IS_FIRST, vec![u8::from(last_is_first)]),
            (menu_page::PAGE_NUMBER, format!("{number:>10}\0").into_bytes()),
        ]
    }
}

fn pages(lines: usize) -> usize {
    lines.div_ceil(MENU_ENTRIES).max(1)
}

/// The menu's lines for a folder: the last cartridge started at the root, or else the arrow up, then
/// the folders with a cartridge somewhere in them and the cartridges, but the last one.
fn folder_lines(card: &Path, folder: &[String], last: Option<&Path>) -> Vec<Line> {
    let path = path_of(card, folder);
    let cartridge = |file: PathBuf| {
        let text = file.with_extension("txt");
        Line {
            shown: cpc_text(&file.file_stem().unwrap_or_default().to_string_lossy()),
            text: text.is_file().then_some(text),
            is: What::Cartridge(file),
        }
    };
    let mut lines: Vec<Line> = list(&path)
        .into_iter()
        .filter_map(|entry| {
            let place = path.join(&entry.name);
            if entry.folder {
                let sign = [FOLDER_SIGN, b' '].into_iter();
                return has_cartridge(&place, 0).then(|| Line {
                    shown: sign.chain(cpc_text(&entry.name)).collect(),
                    is: What::Folder(entry.name),
                    text: None,
                });
            }
            (has_extension(&entry.name, CARTRIDGES) && last != Some(&place)).then(|| cartridge(place))
        })
        .collect();
    lines.sort_by_key(|line| line.shown.to_ascii_lowercase());
    let first = match last {
        _ if !folder.is_empty() => Some(Line {
            shown: vec![PARENT_SIGN],
            is: What::Parent,
            text: None,
        }),
        last => last.map(|file| cartridge(file.to_owned())),
    };
    first.into_iter().chain(lines).take(FOLDER_ENTRIES).collect()
}

/// A cartridge in this folder or below. (Not without end: a link may lead back up.)
fn has_cartridge(folder: &Path, depth: usize) -> bool {
    depth < 16
        && list(folder).iter().any(|entry| match entry.folder {
            true => has_cartridge(&folder.join(&entry.name), depth + 1),
            false => has_extension(&entry.name, CARTRIDGES),
        })
}

/// The menu's character set has the ASCII at its place.
fn cpc_text(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'?' })
        .collect()
}

/// A text in a frame, over the bottom of the screen: the screen's line it starts at, and its
/// lines.
fn text_box(text: &[u8], name: &[u8]) -> Option<(u8, Vec<u8>)> {
    const INSIDE: usize = 40;
    const WORD: usize = 37;
    const LAST_LINE: usize = 30;
    // (the page has room for that many, the frame being five)
    const LINES: usize = (menu_page::TEXT_LINE - menu_page::TEXT) / (INSIDE + 3) - 5;
    const SIDE: u8 = 0x8d;
    let text = String::from_utf8_lossy(text);
    let mut lines: Vec<Vec<u8>> = Vec::new();
    for line in text.lines() {
        let mut filled = Vec::new();
        for word in cpc_text(&line.replace('\t', " ")).split(|c| *c == b' ') {
            for part in word.chunks(WORD).chain(word.is_empty().then_some(&[][..])) {
                if filled.len() + part.len() + 1 > INSIDE {
                    lines.push(std::mem::take(&mut filled));
                }
                filled.extend(part);
                filled.push(b' ');
            }
        }
        lines.push(filled);
    }
    lines.truncate(LINES);
    let mut shown = Vec::new();
    let mut row = |left: u8, inside: &[u8], fill: u8, right: u8| {
        shown.push(left);
        shown.extend((0..INSIDE).map(|at| inside.get(at).copied().unwrap_or(fill)));
        shown.extend([right, 0]);
    };
    let name = &name[..name.len().min(INSIDE - 4)];
    let mut title = vec![0x90];
    title.resize(INSIDE / 2 + 1 - name.len() / 2, b' ');
    title.extend(name);
    row(0x8a, &[], 0x8c, 0x8b);
    row(SIDE, &title, b' ', SIDE);
    row(0x8e, &[], 0x8c, 0x8f);
    for line in &lines {
        row(SIDE, line, b' ', SIDE);
    }
    row(0x88, &[], 0x8c, 0x89);
    shown.push(0);
    Some(((LAST_LINE - lines.len() - 3) as u8, shown))
}

/// What `PicoGX.cfg` asks for.
#[derive(Default, Debug, PartialEq)]
struct Settings {
    /// The cartridge started at power on in place of the menu.
    autoflash: Option<String>,
    menu_inks: Option<[u8; 2]>,
    loading_inks: Option<[u8; 3]>,
}

impl Settings {
    fn read(card: &Path) -> Self {
        let text = std::fs::read(card.join(SETTINGS)).unwrap_or_default();
        Self::parse(&String::from_utf8_lossy(&text))
    }

    fn parse(text: &str) -> Self {
        let mut section = String::new();
        let mut settings = Self::default();
        let mut inks = [None; 5];
        const INKS: [&str; 5] =
            ["menubackground", "menutext", "loadbackground", "loadtext", "loadprogress"];
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[').and_then(|line| line.strip_suffix(']')) {
                section = name.to_lowercase();
            } else if let Some((key, value)) = line.split_once('=') {
                let (key, value) = (key.trim().to_lowercase(), value.trim());
                if section == "special" && key == "autoflash" && !value.is_empty() {
                    settings.autoflash = Some(value.to_owned());
                } else if let Some(at) = INKS.iter().position(|ink| *ink == key) {
                    if section == "color" {
                        inks[at] = ink(value);
                    }
                }
            }
        }
        if let [Some(paper), Some(text), ..] = inks {
            settings.menu_inks = (paper != text).then_some([paper, text]);
        }
        if let [.., Some(paper), Some(text), Some(bar)] = inks {
            settings.loading_inks = Some([paper, text, bar]);
        }
        settings
    }
}

/// A colour: the Gate Array's (`#54`), or BASIC's (`26`).
fn ink(value: &str) -> Option<u8> {
    const OF_BASIC: [u8; 27] = [
        0x54, 0x44, 0x55, 0x5c, 0x58, 0x5d, 0x4c, 0x45, 0x4d, 0x56, 0x46, 0x57, 0x5e, 0x40, 0x5f,
        0x4e, 0x47, 0x4f, 0x52, 0x42, 0x53, 0x5a, 0x59, 0x5b, 0x4a, 0x43, 0x4b,
    ];
    let number = bemu_base::numbers::parse(value)?;
    if value.bytes().all(|c| c.is_ascii_digit()) {
        OF_BASIC.get(number as usize).copied()
    } else {
        u8::try_from(number).ok().filter(|ink| OF_BASIC.contains(ink))
    }
}

/// The menu in a firmware (`.uf2`: the flash of the Pico in blocks of 512 bytes, each with its
/// address). It is one page, known by its first instructions and by those that speak to the Pico.
fn menu_of_firmware(uf2: &[u8]) -> Option<Vec<u8>> {
    const MAGIC: [u8; 8] = [0x55, 0x46, 0x32, 0x0a, 0x57, 0x51, 0x5d, 0x9e];
    // LD BC,&7F8A: OUT (C),C: JP nn; and LD A,(&133C): LD A,(&25C4)
    const START: [u8; 6] = [0x01, 0x8a, 0x7f, 0xed, 0x49, 0xc3];
    const SPEAKS: [u8; 6] = [0x3a, 0x3c, 0x13, 0x3a, 0xc4, 0x25];
    let mut blocks: Vec<(u32, &[u8])> = Vec::new();
    for block in uf2.chunks_exact(512).filter(|block| block.starts_with(&MAGIC)) {
        let word = |at: usize| u32::from_le_bytes(block[at..at + 4].try_into().unwrap());
        blocks.push((word(12), block.get(32..32 + word(16) as usize)?));
    }
    // the flash, each run of blocks that follow each other
    blocks.sort_by_key(|(address, _)| *address);
    let mut runs: Vec<(u32, Vec<u8>)> = Vec::new();
    for (address, bytes) in blocks {
        match runs.last_mut() {
            Some((from, run)) if *from as usize + run.len() == address as usize => run.extend(bytes),
            _ => runs.push((address, bytes.to_vec())),
        }
    }
    runs.iter().find_map(|(_, flash)| {
        let start = (0..flash.len().saturating_sub(PAGE)).find(|&at| {
            flash[at..].starts_with(&START)
                && flash[at..at + PAGE].windows(SPEAKS.len()).any(|bytes| bytes == SPEAKS)
        })?;
        Some(flash[start..start + PAGE].to_vec())
    })
}

/// A cartridge's file: its pages one after the other (`.bin`), or a RIFF of `cbNN` chunks, their
/// number in decimal, or `CX` and their number in binary (an `.xpr`, which may have an `NBBK`: the
/// pages of a block).
fn read_rom(bytes: &[u8], name: &str) -> Result<Rom, String> {
    let most = |fold: usize| BLOCKS * fold;
    if has_extension(name, &["bin"]) {
        let bytes = bytes[..bytes.len().min(most(PORT_PAGES) * PAGE)].to_vec();
        return match bytes.is_empty() {
            true => Err("an empty cartridge".to_owned()),
            false => Ok(Rom { bytes, fold: PORT_PAGES, ..Default::default() }),
        };
    }
    if bemu_base::roms::cro::Cro::is_cro(bytes) {
        use bemu_chips::memory::Readable;
        let cro = Cartridge::from_bytes(bytes, name, None)?;
        let group = cro.clone().in_ram();
        let bytes = (0..PORT_PAGES as u8).flat_map(|page| (0..PAGE as u16).map(move |at| (page, at)));
        let bytes = bytes.map(|(page, at)| group.page(page).read(at)).collect();
        return Ok(Rom { bytes, fold: PORT_PAGES, block: 0, cro: Some(cro) });
    }
    let chunks = bemu_chips::cartridge::chunks(bytes).ok_or("not a cartridge")?;
    let mut rom = Rom { fold: PORT_PAGES, ..Default::default() };
    for chunk in chunks {
        if let Some(fold) = chunk.slot_pages() {
            rom.fold = fold;
        }
        let Some(page) = chunk.page().filter(|page| *page < most(rom.fold)) else {
            continue;
        };
        let data = &chunk.data[..chunk.data.len().min(PAGE)];
        if rom.bytes.len() < (page + 1) * PAGE {
            rom.bytes.resize((page + 1) * PAGE, 0xff);
        }
        let to = &mut rom.bytes[page * PAGE..][..PAGE];
        to.fill(0);
        to[..data.len()].copy_from_slice(data);
    }
    match rom.bytes.is_empty() {
        true => Err("a cartridge without any page".to_owned()),
        false => Ok(rom),
    }
}

impl CartridgeDevice for PicoGx {
    fn read(&mut self, page: u8, offset: u16, cartridge: &Cartridge) -> CartridgeAnswer {
        if self.menu.is_none() && self.rom.cro.is_none() && self.save == Save::Closed {
            // (the number of these commands, and of a group, is the low byte of any address)
            match (self.heard, offset as u8) {
                (Heard::Contact, command::GROUP_SELECT) => {
                    self.heard = Heard::Group;
                    return CartridgeAnswer::Nothing;
                }
                (Heard::Contact, command::GROUP_QUERY) => {
                    (self.heard, self.no_cro) = (Heard::Nothing, NO_CRO.len());
                    return CartridgeAnswer::Nothing;
                }
                // (no group to put there)
                (Heard::Group, _) => {
                    self.heard = Heard::Nothing;
                    return CartridgeAnswer::Nothing;
                }
                _ if self.no_cro > 0 => {
                    let first = page == 0 && offset == CONTACT[0];
                    self.heard = if first { Heard::First } else { Heard::Nothing };
                    self.no_cro -= 1;
                    return CartridgeAnswer::Byte(NO_CRO[self.no_cro]);
                }
                _ => {}
            }
        }
        if page != 0 {
            self.heard = Heard::Nothing;
            return CartridgeAnswer::Nothing;
        }
        if let Save::Write(at) = &mut self.save {
            if let Some(byte) = self.save_bytes.get_mut(*at) {
                *byte = offset as u8;
            }
            // (three more at most: the command that ends it)
            *at = (*at + 1).min(SAVE_SIZE + CONTACT.len() + 1);
        }
        match std::mem::take(&mut self.heard) {
            Heard::First if offset == CONTACT[1] => self.heard = Heard::Contact,
            Heard::Contact => match offset {
                command::TEXT..=command::PARENT if self.menu.is_some() => {
                    self.heard = Heard::Command(offset);
                }
                command::READ_SAVE..=command::STOP if self.menu.is_none() => {
                    return self.save_command(offset, cartridge);
                }
                _ => {}
            },
            Heard::Command(command) => return self.menu_command(command, offset),
            _ if offset == CONTACT[0] => self.heard = Heard::First,
            _ => {}
        }
        if self.menu.is_some() {
            return self.menu_reads(offset);
        }
        // the last four bytes choose a block, from the last one, the first block, down
        let block = usize::from(0x3fff - offset);
        if block < BLOCKS && self.save == Save::Closed && self.rom.has_blocks() && block != self.rom.block
        {
            self.rom.block = block;
            if let Ok(seen) = self.rom.seen() {
                return CartridgeAnswer::Load(Box::new(seen));
            }
        }
        CartridgeAnswer::Nothing
    }

    /// A save read or written takes every read.
    fn keeps_the_reads(&self) -> bool {
        self.save != Save::Closed
    }

    fn power_on(&mut self) -> Result<Cartridge, String> {
        self.heard = Heard::Nothing;
        self.save = Save::Closed;
        self.no_cro = 0;
        if let Some(file) = Settings::read(&self.card).autoflash {
            if let Ok(cartridge) = self.start(&file) {
                return Ok(cartridge);
            }
        }
        self.menu_rom = (self.firmwares().iter())
            .find_map(|file| menu_of_firmware(&std::fs::read(file).ok()?));
        if let Some(page) = self.menu_page() {
            self.menu = Some(Menu::default());
            return Ok(Cartridge::from_rom(&page)?.in_ram());
        }
        self.menu = None;
        match self.last.clone().map(|file| self.load(file)) {
            Some(Ok(cartridge)) => Ok(cartridge),
            _ => {
                self.last = None;
                self.rom = Rom::default();
                Ok(Cartridge::from_rom(&[0xff])?.in_ram())
            }
        }
    }

    fn name(&self) -> &'static str {
        "the PicoGX"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_chips::memory::Readable;

    /// A card in a folder of its own, removed at the end.
    struct Card(PathBuf);

    impl Card {
        fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
            let root = std::env::temp_dir().join(format!("bemu_picogx_{name}_{}", std::process::id()));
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

    /// A firmware with a menu: only what it is known by.
    fn firmware() -> Vec<u8> {
        let mut flash = vec![0u8; 0x5000];
        flash[0x320..0x326].copy_from_slice(&[0x01, 0x8a, 0x7f, 0xed, 0x49, 0xc3]);
        flash[0x700..0x706].copy_from_slice(&[0x3a, 0x3c, 0x13, 0x3a, 0xc4, 0x25]);
        let blocks = flash.chunks(256).enumerate().map(|(at, bytes)| {
            let mut block = vec![0u8; 512];
            block[..8].copy_from_slice(&[0x55, 0x46, 0x32, 0x0a, 0x57, 0x51, 0x5d, 0x9e]);
            block[12..16].copy_from_slice(&(0x1000_0000 + at as u32 * 256).to_le_bytes());
            block[16..20].copy_from_slice(&256u32.to_le_bytes());
            block[32..32 + 256].copy_from_slice(bytes);
            block
        });
        blocks.flatten().collect()
    }

    /// The machine's side: the cartridge as the Z80 sees it.
    struct Port {
        picogx: PicoGx,
        memory: Cartridge,
    }

    impl Port {
        fn new(card: &Card) -> Self {
            let mut picogx = PicoGx::open(&card.0).unwrap();
            let memory = picogx.power_on().unwrap();
            Self { picogx, memory }
        }

        fn read(&mut self, offset: u16) -> u8 {
            let byte = self.memory.page(0).read(offset);
            match self.picogx.read(0, offset, &self.memory) {
                CartridgeAnswer::Nothing => {}
                CartridgeAnswer::Byte(byte) => return byte,
                CartridgeAnswer::Write(runs) => {
                    runs.iter().for_each(|(at, bytes)| self.memory.write(*at, bytes));
                }
                CartridgeAnswer::Load(cartridge) => self.memory = *cartridge,
            }
            byte
        }

        fn command(&mut self, reads: &[u16]) {
            for offset in CONTACT.iter().chain(reads) {
                self.read(*offset);
            }
        }

        fn text(&self, at: usize) -> String {
            let bytes = (at as u16..).map(|at| self.memory.page(0).read(at));
            bytes.take_while(|byte| *byte != 0).map(char::from).collect()
        }

        /// The names of the menu's page.
        fn names(&self) -> Vec<String> {
            let mut at = menu_page::NAMES;
            std::iter::from_fn(|| {
                let name = self.text(at);
                at += name.chars().count() + 1;
                (!name.is_empty()).then_some(name)
            })
            .collect()
        }
    }

    #[test]
    fn the_menu_browses_the_card_and_starts_a_cartridge() {
        let firmware = firmware();
        let card = Card::new(
            "menu",
            &[
                ("PicoGX_1.2.3.uf2", &firmware),
                ("PicoGX.cfg", b"[Color]\r\nMenuBackground=#54\r\nMenuText=26"),
                ("Empty/notes.txt", b"x"),
                ("Games/Klax.bin", &[7]),
                ("Games/Klax.txt", b"Fire: throw"),
                ("Games/broken.cpr", b"RIFF"),
                ("zap.bin", &[8]),
            ],
        );
        let mut port = Port::new(&card);
        assert!(port.picogx.has_menu() && port.picogx.in_menu());
        assert_eq!(port.memory.page(0).read(0), 0x01, "the firmware's menu");
        let inks = menu_page::MENU_INKS as u16;
        assert_eq!([0, 1].map(|at| port.memory.page(0).read(inks + at)), [0x54, 0x4b]);
        port.command(&[command::PAGE, 0]);
        assert_eq!(port.names(), ["\u{1f} Games", "zap"], "not the folder without a cartridge");
        assert_eq!(port.text(menu_page::PAGE_NUMBER), "  Page 1/1");
        port.command(&[command::FOLDER, 0]);
        assert_eq!(port.names(), ["\u{1e}", "broken", "Klax\u{81}"]);
        port.command(&[command::TEXT, 2]);
        assert_eq!(port.memory.page(0).read(menu_page::TEXT_LINE as u16), 26);
        assert!(port.text(menu_page::TEXT + 43).contains(" Klax "));
        assert!(port.text(menu_page::TEXT + 3 * 43).starts_with("\u{8d}Fire: throw "));
        port.command(&[command::START, 1]);
        port.read(0x3fff);
        assert!(port.picogx.in_menu(), "a file that is not a cartridge: the menu again");
        port.command(&[command::PAGE, 0]);
        port.command(&[command::FOLDER, 0]);
        port.command(&[command::START, 2]);
        assert_eq!(port.memory.page(0).read(0), 0x01, "not before the menu knows it is ready");
        assert_eq!(port.read(0x3fff), 0);
        assert_eq!(port.memory.page(0).read(0), 7);
        assert!(!port.picogx.in_menu());
        // switched off and on: the menu, the last cartridge first
        port.memory = port.picogx.power_on().unwrap();
        port.command(&[command::PAGE, 0]);
        assert_eq!(port.names(), ["Klax\u{81}", "\u{1f} Games", "zap"]);
        assert_eq!(port.memory.page(0).read(menu_page::LAST_IS_FIRST as u16), 1);
        port.command(&[command::PARENT, 0]);
        assert_eq!(port.memory.page(0).read(menu_page::CHANGED as u16), 0, "nothing above");
    }

    #[test]
    #[ignore = "downloads the firmware"]
    fn a_card_without_a_firmware_is_given_one() {
        let card = Card::new("fetch", &[("a.bin", &[1])]);
        let mut picogx = PicoGx::open(&card.0).unwrap();
        assert_eq!(picogx.fetch_firmware(), Ok(Some(FIRMWARE)));
        assert_eq!(picogx.fetch_firmware(), Ok(None), "it has one now");
        picogx.power_on().unwrap();
        assert!(picogx.has_menu());
        assert!(!card.0.join(format!("{FIRMWARE}.part")).exists());
    }

    #[test]
    fn the_menu_turns_its_pages() {
        let firmware = firmware();
        let names: Vec<String> = (0..30).map(|n| format!("G{n:02}.bin")).collect();
        let mut files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &[1u8][..])).collect();
        files.push(("firmware.uf2", &firmware));
        let card = Card::new("pages", &files);
        let mut port = Port::new(&card);
        port.command(&[command::PAGE, 0]);
        assert_eq!((port.names().len(), port.names()[0].as_str()), (13, "G00"));
        port.command(&[command::PAGE, 0]);
        assert_eq!(port.names(), ["G26", "G27", "G28", "G29"], "before the first, the last");
        assert_eq!(port.text(menu_page::PAGE_NUMBER), "  Page 3/3");
        port.command(&[command::PAGE, 1]);
        assert_eq!(port.names()[0], "G00");
    }

    #[test]
    fn a_cartridge_saves_and_reads_it_back() {
        let card = Card::new("save", &[("Games/Klax.bin", &[7; 0x5000])]);
        let mut port = Port::new(&card);
        assert!(!port.picogx.has_menu());
        port.memory = port.picogx.start("Games/Klax.bin").unwrap();
        port.command(&[command::WRITE_SAVE]);
        for byte in [0x25, 0x1230, 0xaa] {
            port.read(byte);
        }
        port.command(&[command::STOP]);
        let saved = std::fs::read(card.0.join("saves/Klax.sav")).unwrap();
        assert_eq!((saved.len(), &saved[..6]), (0x4000, &[0x25, 0x30, 0xaa, 0, 0, 0][..]));
        // another day
        let mut port = Port::new(&card);
        port.memory = port.picogx.start("Games/Klax.bin").unwrap();
        port.command(&[command::READ_SAVE]);
        assert_eq!([0, 1, 2].map(|at| port.read(at)), [0x25, 0x30, 0xaa]);
        assert_eq!(port.memory.page(1).read(0), 7, "the other pages stay");
        port.command(&[command::STOP]);
        assert_eq!(port.read(0), 7);
        // all of it: no room is left for the end of the command
        port.command(&[command::WRITE_SAVE]);
        (0..0x4000).for_each(|_| assert_ne!(port.read(0x55), 0x55));
        port.command(&[command::STOP]);
        assert_eq!(std::fs::read(card.0.join("saves/Klax.sav")).unwrap(), [0x55; 0x4000]);
    }

    #[test]
    fn a_large_cartridge_has_blocks() {
        let image: Vec<u8> = (0..96u8).flat_map(|page| [page; PAGE]).collect();
        let card = Card::new("blocks", &[("big.bin", &image), ("small.bin", &image[..32 * PAGE])]);
        let mut port = Port::new(&card);
        port.memory = port.picogx.start("big.bin").unwrap();
        for (offset, page) in [(0x3ffe, 32), (0x3ffd, 64), (0x3ffc, 64), (0x3fff, 0)] {
            port.read(offset);
            assert_eq!(port.memory.page(0).read(0), page, "&{offset:04X}");
            assert_eq!(port.memory.page(31).read(0), page + 31);
        }
        port.memory = port.picogx.start("small.bin").unwrap();
        port.read(0x3ffe);
        assert_eq!(port.memory.page(0).read(0), 0);
    }

    #[test]
    fn an_xpr_gives_the_size_of_its_blocks() {
        let mut xpr = b"RIFF\0\0\0\0CXMENBBK\x02\0\0\0\0\x02".to_vec();
        for page in 0..6u8 {
            xpr.extend([b'C', b'X', 0, page, 1, 0, 0, 0, page + 10, 0]);
        }
        let mut rom = read_rom(&xpr, "a.xpr").unwrap();
        assert_eq!((rom.fold, rom.bytes.len()), (2, 6 * PAGE));
        rom.block = 2;
        assert_eq!(rom.seen().unwrap().page(1).read(0), 15);
        assert!(read_rom(b"RIFF\0\0\0\0WAVE", "a.cpr").is_err());
    }

    #[test]
    fn the_card_can_name_the_cartridge_to_start() {
        let firmware = firmware();
        let settings = b"# a comment\n[Special]\nAutoFlash=Dev/Mine.bin\n";
        let card = Card::new(
            "autoflash",
            &[("a.uf2", &firmware), ("PicoGX.cfg", settings), ("Dev/Mine.bin", &[9])],
        );
        let port = Port::new(&card);
        assert_eq!(port.memory.page(0).read(0), 9);
        assert_eq!(Settings::parse("[Color]\nMenuText=#41\nMenuBackground=1"), Settings::default());
    }
}
