//! Pokes: bytes of the RAM changed to cheat in a game, held there or put back, read from and
//! written to `.pok` files; and the finder of the bytes to change ([`Finder`]).
//!
//! An address is one of the machine's RAM: 0-65535 the base 64K, whatever the ROMs over it, then
//! the 16K banks of the extension one after the other.

use bemu_core::motherboard::Motherboard;

const BANK: usize = 0x4000;

/// The bank a `.pok` line names when it is about no bank.
const NO_BANK: u32 = 8;

/// One cheat: some bytes, under a name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Poke {
    pub name: String,
    /// The addresses and their values.
    pub bytes: Vec<(u32, u8)>,
    /// Written whenever the program changes them.
    pub held: bool,
    /// What was there before.
    before: Vec<u8>,
}

/// The byte of the RAM at `at`.
pub fn read(mb: &Motherboard, at: u32) -> Option<u8> {
    let at = at as usize;
    mb.ram_banks().get(at / BANK).map(|bank| bank[at % BANK])
}

fn write(mb: &mut Motherboard, at: u32, value: u8) {
    // (not touched when it is so: a held poke is no change of the machine)
    if read(mb, at).is_some_and(|now| now != value) {
        let at = at as usize;
        mb.ram_banks_mut()[at / BANK][at % BANK] = value;
    }
}

/// The address `text` names: `&4000`, `16384`, or `bank:offset` (`4:&1234`).
pub fn address(text: &str) -> Result<u32, String> {
    let number = |text: &str| crate::commands::Arg::Text(text.trim().to_owned()).number().ok();
    let wrong = || format!("{text}: not an address of the RAM");
    match text.split_once(':') {
        Some((bank, offset)) => {
            let bank = number(bank).and_then(|bank| u32::try_from(bank).ok()).ok_or_else(wrong)?;
            let offset = number(offset).filter(|offset| (0..BANK as i64).contains(offset)).ok_or_else(wrong)?;
            Ok(bank * BANK as u32 + offset as u32)
        }
        None => number(text).and_then(|at| u16::try_from(at).ok()).map(u32::from).ok_or_else(wrong),
    }
}

/// `at` as [`address`] reads it.
pub fn show(at: u32) -> String {
    match u16::try_from(at) {
        Ok(at) => format!("0x{at:04X}"),
        Err(_) => format!("{}:0x{:04X}", at as usize / BANK, at as usize % BANK),
    }
}

impl Poke {
    pub fn new(name: &str, bytes: Vec<(u32, u8)>) -> Self {
        Self { name: name.to_owned(), bytes, held: false, before: Vec::new() }
    }

    /// `ADDRESS VALUE [NAME]`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut words = text.trim().splitn(3, char::is_whitespace);
        let at = address(words.next().unwrap_or_default())?;
        let value = words.next().unwrap_or_default();
        let value = crate::commands::Arg::Text(value.to_owned())
            .number()
            .ok()
            .and_then(|value| u8::try_from(value).ok())
            .ok_or_else(|| format!("{value}: not a byte"))?;
        let name = words.next().map_or_else(|| show(at), |name| name.trim().to_owned());
        Ok(Self::new(&name, vec![(at, value)]))
    }

    /// Write its bytes now, and leave them to the program.
    pub fn write(&self, mb: &mut Motherboard) {
        for (at, value) in &self.bytes {
            write(mb, *at, *value);
        }
    }

    /// Hold its bytes from now on, or put back what was there.
    pub fn hold(&mut self, held: bool, mb: &mut Motherboard) {
        if held && !self.held {
            self.before = self.bytes.iter().map(|(at, _)| read(mb, *at).unwrap_or(0)).collect();
        }
        if !held && self.held {
            for ((at, _), before) in self.bytes.iter().zip(&self.before) {
                write(mb, *at, *before);
            }
        }
        self.held = held;
        self.apply(mb);
    }

    /// Its bytes there again, when it is held.
    pub fn apply(&self, mb: &mut Motherboard) {
        if self.held {
            self.write(mb);
        }
    }
}

/// The pokes of a `.pok` file: `N` and a name, then a line a byte (`M`, the last one `Z`: bank,
/// address, value, the byte before), `Y` at the end.
pub fn from_pok(text: &str) -> Result<Vec<Poke>, String> {
    let mut pokes: Vec<Poke> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let wrong = |why: &str| format!("line {}: {why}", index + 1);
        let Some(first) = line.chars().next() else { continue };
        let rest = line[first.len_utf8()..].trim();
        match first {
            'N' | 'n' => pokes.push(Poke::new(rest, Vec::new())),
            'M' | 'm' | 'Z' | 'z' => {
                let numbers: Vec<u32> = rest
                    .split_whitespace()
                    .map(str::parse)
                    .collect::<Result<_, _>>()
                    .map_err(|_| wrong("not four numbers"))?;
                let [bank, at, value, ..] = numbers[..] else {
                    return Err(wrong("not four numbers"));
                };
                let value = u8::try_from(value)
                    .map_err(|_| wrong("a value the player chooses: write it in the file"))?;
                if at > 0xffff {
                    return Err(wrong("not an address"));
                }
                let at = if bank == NO_BANK { at } else { bank * BANK as u32 + at % BANK as u32 };
                let poke = pokes.last_mut().ok_or_else(|| wrong("a byte before any name"))?;
                poke.bytes.push((at, value));
            }
            'Y' | 'y' => break,
            _ => return Err(wrong("not a poke")),
        }
    }
    pokes.retain(|poke| !poke.bytes.is_empty());
    if pokes.is_empty() {
        return Err("no poke in it".into());
    }
    Ok(pokes)
}

/// `pokes` as [`from_pok`] reads them.
pub fn to_pok(pokes: &[Poke]) -> String {
    let mut text = String::new();
    for poke in pokes {
        text += &format!("N{}\n", poke.name.replace(['\r', '\n'], " "));
        for (index, (at, value)) in poke.bytes.iter().enumerate() {
            let kind = if index + 1 == poke.bytes.len() { 'Z' } else { 'M' };
            let bank = if *at <= 0xffff { NO_BANK } else { at / BANK as u32 };
            let offset = if *at <= 0xffff { *at } else { at % BANK as u32 };
            let before = poke.before.get(index).copied().unwrap_or(0);
            text += &format!("{kind}  {bank} {offset:5} {value:3} {before:3}\n");
        }
    }
    text + "Y\n"
}

/// What a pass keeps: the bytes that, since the pass before, did this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Equal(u8),
    Same,
    Changed,
    Less,
    Greater,
    /// Changed by that much, up or down.
    By(i16),
}

/// The search of the byte that counts the lives: all the RAM at first, then what each pass keeps.
#[derive(Clone, Debug, Default)]
pub struct Finder {
    /// The RAM at the last pass.
    seen: Vec<u8>,
    candidates: Vec<u32>,
}

fn whole(mb: &Motherboard) -> Vec<u8> {
    mb.ram_banks().into_iter().flatten().copied().collect()
}

impl Finder {
    pub fn new(mb: &Motherboard) -> Self {
        let seen = whole(mb);
        let candidates = (0..seen.len() as u32).collect();
        Self { seen, candidates }
    }

    pub fn pass(&mut self, pass: Pass, mb: &Motherboard) {
        let now = whole(mb);
        let seen = std::mem::take(&mut self.seen);
        self.candidates.retain(|at| {
            let at = *at as usize;
            let (Some(&before), Some(&after)) = (seen.get(at), now.get(at)) else {
                return false;
            };
            match pass {
                Pass::Equal(value) => after == value,
                Pass::Same => after == before,
                Pass::Changed => after != before,
                Pass::Less => after < before,
                Pass::Greater => after > before,
                Pass::By(by) => i16::from(after) - i16::from(before) == by,
            }
        });
        self.seen = now;
    }

    pub fn candidates(&self) -> &[u32] {
        &self.candidates
    }

    /// The byte at `at` at the last pass.
    pub fn seen(&self, at: u32) -> u8 {
        self.seen.get(at as usize).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_pok_file_comes_back() {
        let text = "NInfinite lives\nM  8 16384 201   0\nZ  4   100   0  61\nNNo enemy\nZ 8 5 1 2\nY\n";
        let pokes = from_pok(text).unwrap();
        assert_eq!(pokes[0].name, "Infinite lives");
        assert_eq!(pokes[0].bytes, [(0x4000, 201), (4 * 0x4000 + 100, 0)]);
        assert_eq!(pokes[1].bytes, [(5, 1)]);
        assert_eq!(from_pok(&to_pok(&pokes)).unwrap(), pokes);
        assert!(from_pok("Z 8 5 1 2").is_err() && from_pok("NA\nZ 8 5 256 0").is_err() && from_pok("").is_err());
    }

    #[test]
    fn a_held_poke_stays_and_goes() {
        let mut mb = Motherboard::default();
        write(&mut mb, 0x4000, 3);
        let mut poke = Poke::parse("&4000 9 Lives").unwrap();
        assert_eq!(poke.name, "Lives");
        poke.hold(true, &mut mb);
        assert_eq!(read(&mb, 0x4000), Some(9));
        write(&mut mb, 0x4000, 8);
        poke.apply(&mut mb);
        assert_eq!(read(&mb, 0x4000), Some(9));
        poke.hold(false, &mut mb);
        assert_eq!(read(&mb, 0x4000), Some(3));
    }

    #[test]
    fn the_finder_narrows_down() {
        let mut mb = Motherboard::default();
        write(&mut mb, 0x5000, 3);
        write(&mut mb, 0x5001, 3);
        let mut finder = Finder::new(&mb);
        finder.pass(Pass::Equal(3), &mb);
        assert!(finder.candidates().contains(&0x5000));
        write(&mut mb, 0x5000, 2);
        finder.pass(Pass::By(-1), &mb);
        assert_eq!(finder.candidates(), [0x5000]);
        finder.pass(Pass::Same, &mb);
        assert_eq!(finder.candidates(), [0x5000]);
        finder.pass(Pass::Greater, &mb);
        assert!(finder.candidates().is_empty());
    }

    #[test]
    fn an_address_is_read_as_it_is_shown() {
        for at in [0, 0x4000, 0xffff, 0x1_0000, 0x1_3fff] {
            assert_eq!(address(&show(at)), Ok(at));
        }
        assert!(address("1:&4000").is_err() && address("70000").is_err());
    }
}
