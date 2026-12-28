//! Symbols (labels) for the debuggers: names for addresses, from a snapshot's chunks (the
//! ACE `SYMB` chunk, the REMU chunk's `label` and `alias` entries, as basm and rasm write them)
//! or from a symbol file an assembler wrote.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use crate::model::CpcModel;

/// The names and the addresses of the firmware's entries, taken from cpclib-asm's
/// `assets/firmware` by `tools/firmware_names.py` (the CI checks that they follow it).
mod firmware {
    include!("firmware_names.rs");
}

/// How far after a firmware entry an address is still named after it: an entry of the jumpblock
/// is three bytes.
const FIRMWARE_RANGE: u16 = 3;

/// The names of the firmware's entries of `model` (the jumpblock in RAM, the kernel's entries,
/// the indirections), as cpclib-asm names them (`TXT_OUTPUT`): none for a GX4000, which has no
/// firmware. The mathematics entries are only known for the 464 (those it alone has) and the
/// 6128.
pub fn firmware_names(model: CpcModel) -> Option<&'static SymbolTable> {
    fn table(groups: &[&[(&str, u16)]]) -> SymbolTable {
        let mut table = SymbolTable::default();
        for (name, address) in groups.iter().flat_map(|group| group.iter()) {
            table.insert(name, *address);
        }
        table
    }
    static CPC464: LazyLock<SymbolTable> = LazyLock::new(|| table(&[firmware::EVERY, firmware::ONLY_464]));
    static CPC664: LazyLock<SymbolTable> = LazyLock::new(|| table(&[firmware::EVERY, firmware::NOT_464]));
    static CPC6128: LazyLock<SymbolTable> =
        LazyLock::new(|| table(&[firmware::EVERY, firmware::NOT_464, firmware::ONLY_6128]));
    match model {
        CpcModel::Cpc464 => Some(&CPC464),
        CpcModel::Cpc664 => Some(&CPC664),
        // (a 464 Plus has the firmware of the 6128 Plus)
        CpcModel::Cpc6128 | CpcModel::Cpc464Plus | CpcModel::Cpc6128Plus => Some(&CPC6128),
        CpcModel::Gx4000 => None,
    }
}

/// How far after a label an address is still named after it (`label+offset`).
const NEAREST_RANGE: u16 = 0x100;

/// Names for addresses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymbolTable {
    by_name: BTreeMap<String, u16>,
    /// The first name given to each address.
    by_address: BTreeMap<u16, String>,
    /// The firmware's names ([`firmware_names`]), for what has no name here: they name
    /// addresses and are found by name, but are not among the symbols listed.
    firmware: Option<&'static SymbolTable>,
}

impl SymbolTable {
    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }

    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    /// Forget `name`; whether it was known.
    pub fn remove(&mut self, name: &str) -> bool {
        let Some(address) = self.by_name.remove(name) else {
            return false;
        };
        if self.by_address.get(&address).is_some_and(|first| first == name) {
            self.by_address.remove(&address);
            // another name of the address, if it has one, names it now
            let other = self.by_name.iter().find(|(_, at)| **at == address);
            if let Some((other, _)) = other {
                self.by_address.insert(address, other.clone());
            }
        }
        true
    }

    /// Forget every name (the firmware's are not among them).
    pub fn clear(&mut self) {
        self.by_name.clear();
        self.by_address.clear();
    }

    /// Name `address` (a name given twice keeps its last address).
    pub fn insert(&mut self, name: &str, address: u16) {
        if name.is_empty() {
            return;
        }
        if let Some(previous) = self.by_name.insert(name.to_owned(), address) {
            if self.by_address.get(&previous).is_some_and(|n| n == name) {
                self.by_address.remove(&previous);
            }
        }
        self.by_address
            .entry(address)
            .or_insert_with(|| name.to_owned());
    }

    /// The firmware's names to fall back on (see [`firmware_names`]), or none.
    pub fn set_firmware(&mut self, firmware: Option<&'static SymbolTable>) {
        self.firmware = firmware;
    }

    /// The firmware's names fallen back on.
    pub fn firmware(&self) -> Option<&'static SymbolTable> {
        self.firmware
    }

    pub fn extend(&mut self, other: &SymbolTable) {
        for (name, &address) in &other.by_name {
            self.insert(name, address);
        }
    }

    /// The symbols, by address.
    pub fn iter(&self) -> impl Iterator<Item = (&str, u16)> {
        let mut all: Vec<_> = self
            .by_name
            .iter()
            .map(|(name, &address)| (name.as_str(), address))
            .collect();
        all.sort_by_key(|&(name, address)| (address, name));
        all.into_iter()
    }

    /// The address of `name` (exact, then ignoring case).
    pub fn address_of(&self, name: &str) -> Option<u16> {
        let own = self.by_name.get(name).copied().or_else(|| {
            self.by_name
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, &address)| address)
        });
        own.or_else(|| self.firmware?.address_of(name))
    }

    /// The name of exactly `address`.
    pub fn name_at(&self, address: u16) -> Option<&str> {
        let own = self.by_address.get(&address).map(String::as_str);
        own.or_else(|| self.firmware?.name_at(address))
    }

    /// The name given to exactly `address` (the firmware's own are not given).
    pub fn own_name_at(&self, address: u16) -> Option<&str> {
        self.by_address.get(&address).map(String::as_str)
    }

    /// `address` as `label` or `label+offset` (decimal), after the nearest label before it.
    pub fn describe(&self, address: u16) -> Option<String> {
        let nearest = |table: &SymbolTable, range: u16| {
            let (&at, name) = table.by_address.range(..=address).next_back()?;
            match address - at {
                0 => Some(name.clone()),
                offset if offset < range => Some(format!("{name}+{offset}")),
                _ => None,
            }
        };
        // a firmware entry itself is the firmware's, whatever label is a little before it
        let firmware = self.firmware.filter(|_| !self.by_address.contains_key(&address));
        if let Some(name) = firmware.and_then(|firmware| firmware.name_at(address)) {
            return Some(name.to_owned());
        }
        nearest(self, NEAREST_RANGE).or_else(|| nearest(self.firmware?, FIRMWARE_RANGE))
    }

    /// An address written by a person: a number (decimal, or hex as `0x`, `#`, `&`, `$` or an
    /// `h` suffix), a symbol, or a symbol plus or minus a number.
    pub fn resolve(&self, text: &str) -> Option<u16> {
        let text = text.trim();
        if let Some(value) = parse_number(text) {
            return Some(value);
        }
        if let Some(address) = self.address_of(text) {
            return Some(address);
        }
        let split = text.rfind(['+', '-'])?;
        let base = self.address_of(text[..split].trim())?;
        let offset = parse_number(text[split + 1..].trim())?;
        Some(if text.as_bytes()[split] == b'+' {
            base.wrapping_add(offset)
        } else {
            base.wrapping_sub(offset)
        })
    }

    /// The symbols of a snapshot chunk (`SYMB`, `REMU`); other chunks have none.
    pub fn add_snapshot_chunk(&mut self, code: &str, data: &[u8]) {
        match code {
            "SYMB" => self.add_ace_symbols(data),
            "REMU" => self.add_remu_labels(data),
            _ => {}
        }
    }

    /// ACE `SYMB`: records of a name length, the name, 6 bytes (memory map, type), the address
    /// high byte first.
    fn add_ace_symbols(&mut self, data: &[u8]) {
        let mut index = 0;
        while let Some(&length) = data.get(index) {
            let length = usize::from(length);
            let Some(record) = data.get(index..index + length + 9) else {
                break;
            };
            if let Ok(name) = std::str::from_utf8(&record[1..=length]) {
                self.insert(
                    name,
                    u16::from_be_bytes([record[length + 7], record[length + 8]]),
                );
            }
            index += length + 9;
        }
    }

    /// REMU: `label NAME ADDRESS BANK;`, `romlabel NAME ADDRESS ROM;` (rasm's, in a ROM or a
    /// cartridge page: its address where that page is seen) and `alias NAME VALUE;` entries.
    fn add_remu_labels(&mut self, data: &[u8]) {
        for entry in String::from_utf8_lossy(data).split(';') {
            let mut words = entry.split_whitespace();
            if let (Some("label" | "romlabel" | "alias"), Some(name), Some(value)) =
                (words.next(), words.next(), words.next())
            {
                if let Some(address) = parse_number(value) {
                    self.insert(name, address);
                }
            }
        }
    }

    /// A symbol file, one symbol a line, as the assemblers write them: `name equ value`,
    /// `name: equ value`, `name = value`, `name value` (basm, rasm) or `value name`. `;`
    /// starts a comment. The lines not understood are returned.
    pub fn parse_file(text: &str) -> (SymbolTable, Vec<String>) {
        let mut table = SymbolTable::default();
        let mut ignored = Vec::new();
        for line in text.lines() {
            let content = line.split(';').next().unwrap_or("").trim();
            if content.is_empty() {
                continue;
            }
            match parse_symbol_line(content) {
                Some((name, address)) => table.insert(name, address),
                None => ignored.push(line.to_owned()),
            }
        }
        (table, ignored)
    }
}

/// Whether `word` can name an address: letters, digits, `_`, `.`, `@`, `$`, and no digit first.
pub fn is_name(word: &str) -> bool {
    is_identifier(word)
}

fn is_identifier(word: &str) -> bool {
    let mut chars = word.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '.' || c == '@')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '@' | '$'))
}

/// A word naming a symbol (`name` or `name:`).
fn name_of(word: &str) -> Option<&str> {
    let word = word.strip_suffix(':').unwrap_or(word);
    is_identifier(word).then_some(word)
}

fn parse_symbol_line(line: &str) -> Option<(&str, u16)> {
    let words: Vec<&str> = line.split_whitespace().collect();
    match words.as_slice() {
        [name, keyword, value, ..] if keyword.eq_ignore_ascii_case("equ") || *keyword == "=" => {
            Some((name_of(name)?, parse_number(value)?))
        }
        [name, value, ..] if name_of(name).is_some() && parse_number(value).is_some() => {
            Some((name_of(name)?, parse_number(value)?))
        }
        // `hhhh name`: the address first, hexadecimal even without a prefix
        [value, name, ..] => {
            let address = u16::from_str_radix(value, 16)
                .ok()
                .or_else(|| parse_number(value))?;
            Some((name_of(name)?, address))
        }
        _ => None,
    }
}

/// A number as assemblers write them: decimal, or hexadecimal with `0x`, `#`, `&`, `$` or an `h`
/// suffix.
pub fn parse_number(text: &str) -> Option<u16> {
    let text = text.trim();
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .or_else(|| text.strip_prefix('#'))
        .or_else(|| text.strip_prefix('&'))
        .or_else(|| text.strip_prefix('$'))
        .or_else(|| {
            text.strip_suffix(['h', 'H'])
                .filter(|t| t.starts_with(|c: char| c.is_ascii_digit()))
        });
    let value = match hex {
        Some(digits) => u32::from_str_radix(digits, 16).ok()?,
        None => text.parse::<u32>().ok()?,
    };
    u16::try_from(value).ok()
}

#[cfg(test)]
mod test {
    use super::*;

    /// The firmware's names are fallen back on: a program's own symbols come first, and the
    /// symbols listed are the program's alone.
    #[test]
    fn the_firmware_names_are_fallen_back_on() {
        let names = firmware_names(CpcModel::Cpc6128).unwrap();
        assert_eq!(names.name_at(0xbb5a), Some("TXT_OUTPUT"));
        assert_eq!(names.address_of("KM_WAIT_CHAR"), Some(0xbb06));
        assert!(names.len() > 250, "{}", names.len());
        // an entry the 464 has not, and the mathematics of each
        assert_eq!(names.address_of("KM_FLUSH"), Some(0xbd3d));
        assert_eq!(firmware_names(CpcModel::Cpc464).unwrap().address_of("KM_FLUSH"), None);
        assert_eq!(firmware_names(CpcModel::Cpc464).unwrap().name_at(0xbdac), Some("INTEGER_ADDITION"));
        assert_ne!(names.name_at(0xbdac), Some("INTEGER_ADDITION"));
        assert_eq!(firmware_names(CpcModel::Cpc664).unwrap().name_at(0xbdac), None);
        assert!(firmware_names(CpcModel::Gx4000).is_none());

        let mut table = SymbolTable::default();
        table.insert("start", 0xbb00);
        table.insert("print", 0xbb5d);
        assert_eq!(table.name_at(0xbb5a), None);
        table.set_firmware(Some(names));
        assert_eq!(table.name_at(0xbb5a), Some("TXT_OUTPUT"));
        assert_eq!(table.describe(0xbb5a).as_deref(), Some("TXT_OUTPUT"), "not start+90");
        assert_eq!(table.describe(0xbb5b).as_deref(), Some("start+91"), "the program's label first");
        assert_eq!(table.resolve("txt_output+1"), Some(0xbb5b));
        // the program's own name of an entry
        assert_eq!(table.describe(0xbb5d).as_deref(), Some("print"));
        assert_eq!((table.len(), table.iter().count()), (2, 2), "the program's symbols");
        // with no label of the program near: the entry's three bytes
        let mut bare = SymbolTable::default();
        bare.set_firmware(Some(names));
        assert_eq!(bare.describe(0xbb5c).as_deref(), Some("TXT_OUTPUT+2"));
        assert_eq!(bare.describe(0xbe80), None);
    }

    #[test]
    fn names_and_offsets() {
        let mut table = SymbolTable::default();
        table.insert("start", 0x4000);
        table.insert("loop", 0x4010);
        assert_eq!(table.describe(0x4000).as_deref(), Some("start"));
        assert_eq!(table.describe(0x4003).as_deref(), Some("start+3"));
        assert_eq!(table.describe(0x4012).as_deref(), Some("loop+2"));
        assert_eq!(table.describe(0x3fff), None);
        assert_eq!(table.describe(0x5000), None, "too far");
        assert_eq!(table.resolve("LOOP"), Some(0x4010));
        assert_eq!(table.resolve("loop+2"), Some(0x4012));
        assert_eq!(table.resolve("start - 1"), Some(0x3fff));
        assert_eq!(table.resolve("#38"), Some(0x38));
        assert_eq!(table.resolve("100"), Some(100));
        assert_eq!(table.resolve("nowhere"), None);
        table.insert("loop", 0x4020);
        assert_eq!(table.name_at(0x4010), None, "the name moved");
        assert_eq!(table.name_at(0x4020), Some("loop"));
    }

    #[test]
    fn symbol_files_of_the_assemblers() {
        let (table, ignored) = SymbolTable::parse_file(
            "; a comment\n\
             start equ #4000\n\
             loop: EQU 0x4010\n\
             count = 12\n\
             screen #C000\n\
             data $8000 B0\n\
             9000 buffer\n\
             what is this\n",
        );
        assert_eq!(table.address_of("start"), Some(0x4000));
        assert_eq!(table.address_of("loop"), Some(0x4010));
        assert_eq!(table.address_of("count"), Some(12));
        assert_eq!(table.address_of("screen"), Some(0xc000));
        assert_eq!(table.address_of("data"), Some(0x8000));
        assert_eq!(table.address_of("buffer"), Some(0x9000));
        assert_eq!(ignored, vec!["what is this".to_owned()]);
    }

    #[test]
    fn snapshot_chunks() {
        let mut table = SymbolTable::default();
        table.add_snapshot_chunk(
            "REMU",
            b"brk 4000 0;label main 16384 0;alias SCREEN 0xc000;romlabel MAINLOOP 87 0;",
        );
        // an ACE record: length, name, map type/bank/page, 2 bytes, symbol type, address (big endian)
        let mut symb = vec![4];
        symb.extend_from_slice(b"loop");
        symb.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x40, 0x10]);
        table.add_snapshot_chunk("SYMB", &symb);
        assert_eq!(table.address_of("main"), Some(0x4000));
        assert_eq!(table.address_of("SCREEN"), Some(0xc000));
        assert_eq!(table.address_of("loop"), Some(0x4010));
        assert_eq!(table.address_of("MAINLOOP"), Some(87));
        assert_eq!(table.len(), 4);
    }
}
