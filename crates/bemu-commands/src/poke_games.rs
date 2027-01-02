//! WinAPE's database of pokes, `WINAPE.POK`: the cheats of some 400 games, each game known by bytes it
//! has in memory. bemu does not come with it: [`update`] takes it out of WinAPE's archive, whose address
//! cpclib knows.
//!
//! The format is Richard Wilson's (<http://www.winape.net/download/WinAPE%20Poke%20Database%20Format.zip>);
//! the types of value that his text leaves out are named in WinAPE itself.

use std::sync::{Arc, OnceLock};

use bemu_core::motherboard::Motherboard;

use crate::pokes::{self, Poke};

const MAGIC: &[u8] = b"WPOK";

/// How a value the player chooses is written in the bytes of its poke.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A number, its low byte first (`Decimal`, `Long`).
    Number,
    /// Two digits a byte (`Hex`).
    Hex,
    /// Two decimal digits a byte (`BCD`).
    Bcd,
    /// A digit a byte, from 0 (`Numeric (Zero Based)`).
    Digits,
    /// A digit a byte, as a character (`Numeric (ASCII)`).
    Ascii,
    /// Characters (`String`).
    Text,
}

impl Kind {
    fn of(byte: u8) -> Option<Self> {
        Some(match byte {
            0 | 5 => Self::Number,
            1 => Self::Hex,
            2 => Self::Bcd,
            3 => Self::Digits,
            4 => Self::Ascii,
            6 => Self::Text,
            _ => return None,
        })
    }

    /// `text` as `count` bytes, in the order it is typed (a number: the low byte first).
    fn bytes(self, text: &str, count: usize) -> Option<Vec<u8>> {
        let text = text.trim();
        // `text` on the right of `width` digits
        let digits = |radix: u32, width: usize| -> Option<Vec<u8>> {
            let digits: Vec<u8> = text
                .chars()
                .map(|c| c.to_digit(radix).map(|digit| digit as u8))
                .collect::<Option<_>>()?;
            let missing = width
                .checked_sub(digits.len())
                .filter(|_| !digits.is_empty())?;
            Some([vec![0; missing], digits].concat())
        };
        let pairs = |radix| {
            Some(
                digits(radix, 2 * count)?
                    .chunks(2)
                    .map(|pair| pair[0] << 4 | pair[1])
                    .collect(),
            )
        };
        match self {
            Self::Number => {
                let bytes = bemu_base::numbers::parse(text)?.to_le_bytes();
                let (low, high) = bytes.split_at(count.min(bytes.len()));
                let mut low = low.to_vec();
                low.resize(count, 0);
                high.iter().all(|byte| *byte == 0).then_some(low)
            }
            Self::Hex => pairs(16),
            Self::Bcd => pairs(10),
            Self::Digits => digits(10, count),
            Self::Ascii => Some(
                digits(10, count)?
                    .into_iter()
                    .map(|digit| digit + b'0')
                    .collect(),
            ),
            Self::Text => (text.len() == count).then(|| text.as_bytes().to_vec()),
        }
    }
}

/// A cheat of a [`Game`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GamePoke {
    pub name: String,
    /// What the values may be (`0 - 255`), or another note.
    pub comment: String,
    kind: Kind,
    reversed: bool,
    /// The addresses (see [`pokes::address`]) and their values; `None` for a byte of the value the player
    /// chooses.
    bytes: Vec<(u32, Option<u8>)>,
}

impl GamePoke {
    /// How many bytes the value takes that the player chooses; 0 when there is nothing to choose.
    pub fn asked(&self) -> usize {
        self.bytes
            .iter()
            .filter(|(_, value)| value.is_none())
            .count()
    }

    /// The bytes to write, with the value the player chooses.
    pub fn with(&self, value: &str) -> Result<Poke, String> {
        let asked = self.asked();
        let mut chosen = if asked == 0 {
            Vec::new()
        } else {
            self.kind.bytes(value, asked).ok_or_else(|| {
                let allowed = if self.comment.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", self.comment)
                };
                format!(
                    "{}: \"{}\" is not a value of it{allowed}",
                    self.name,
                    value.trim()
                )
            })?
        };
        if self.reversed {
            chosen.reverse();
        }
        let mut chosen = chosen.into_iter();
        let bytes = self
            .bytes
            .iter()
            .map(|(at, byte)| (*at, byte.or_else(|| chosen.next()).unwrap_or(0)))
            .collect();
        Ok(Poke::new(&self.name, bytes))
    }
}

/// A game, and its cheats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    pub name: String,
    /// Bytes it has in the base 64K, and where.
    known_by: (u16, Vec<u8>),
    pub pokes: Vec<GamePoke>,
}

impl Game {
    /// Whether it is in the memory of `mb`.
    pub fn is_in(&self, mb: &Motherboard) -> bool {
        let (at, bytes) = &self.known_by;
        !bytes.is_empty()
            && bytes.iter().enumerate().all(|(index, byte)| {
                u16::try_from(usize::from(*at) + index)
                    .is_ok_and(|at| pokes::read(mb, at.into()) == Some(*byte))
            })
    }
}

/// The bytes of a file being read.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|byte| byte[0])
    }

    fn word(&mut self) -> Option<u16> {
        self.take(2)
            .map(|word| u16::from_le_bytes([word[0], word[1]]))
    }

    /// A count: six bits, then seven a byte as long as bit 7 is set. (Bit 6 of the first is the sign.)
    fn count(&mut self) -> Option<usize> {
        let first = self.byte()?;
        if first & 0x40 != 0 {
            return None;
        }
        let (mut count, mut shift, mut more) = (usize::from(first & 0x3f), 6, first & 0x80 != 0);
        while more {
            let byte = self.byte()?;
            if shift > 20 {
                return None;
            }
            count |= usize::from(byte & 0x7f) << shift;
            shift += 7;
            more = byte & 0x80 != 0;
        }
        Some(count)
    }

    fn text(&mut self) -> Option<String> {
        let count = self.count()?;
        Some(
            self.take(count)?
                .iter()
                .map(|byte| char::from(*byte))
                .collect::<String>()
                .trim()
                .to_owned(),
        )
    }

    /// As many as the count that comes first says.
    fn list<T>(&mut self, mut one: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        (0..self.count()?).map(|_| one(self)).collect()
    }

    fn poke(&mut self) -> Option<GamePoke> {
        let (name, comment) = (self.text()?, self.text()?);
        let (kind, reversed, config) = (Kind::of(self.byte()?)?, self.byte()? != 0, self.byte()?);
        if config & 0xc0 != 0xc0 {
            return None;
        }
        let mut banks = bemu_chips::pal::MMR::default();
        banks.set(config);
        let banks = banks.get_ram_configuration();
        let entries = self.list(|reader| {
            let (size, at) = (reader.word()?, reader.word()?);
            (0..size)
                .map(|offset| {
                    let at = at.wrapping_add(offset);
                    let bank = banks.0[usize::from(at >> 14)].physical_index();
                    Some((
                        u32::from(bank) << 14 | u32::from(at & 0x3fff),
                        u8::try_from(reader.word()?).ok(),
                    ))
                })
                .collect::<Option<Vec<_>>>()
        })?;
        Some(GamePoke {
            name,
            comment,
            kind,
            reversed,
            bytes: entries.concat(),
        })
    }

    fn game(&mut self) -> Option<Game> {
        let name = self.text()?;
        let size = self.word()?;
        let known_by = if size == 0 {
            (0, Vec::new())
        } else {
            (self.word()?, self.take(size.into())?.to_vec())
        };
        Some(Game {
            name,
            known_by,
            pokes: self.list(Self::poke)?,
        })
    }
}

/// Whether `file` is such a database (a `.pok` file is a text otherwise).
pub fn is_database(file: &[u8]) -> bool {
    file.starts_with(MAGIC)
}

/// The games of the database `file`.
pub fn parse(file: &[u8]) -> Result<Vec<Game>, String> {
    let games = file
        .strip_prefix(MAGIC)
        .ok_or("not a database of pokes of WinAPE")?;
    let mut games = Reader(games)
        .list(Reader::game)
        .ok_or("the database of pokes is cut or damaged")?;
    games.sort_by_cached_key(|game| game.name.to_lowercase());
    Ok(games)
}

/// The games whose pokes are known: those of the database kept in bemu's folder, or of one opened.
#[derive(Clone, Debug, Default)]
pub struct PokeGames(Arc<OnceLock<Vec<Game>>>);

impl PokeGames {
    pub fn new(games: Vec<Game>) -> Self {
        Self(Arc::new(games.into()))
    }

    /// By name; none without a database.
    pub fn all(&self) -> &[Game] {
        self.0.get_or_init(kept)
    }

    /// The one in the memory of `mb`: the one known by the most bytes, if there are several.
    pub fn running(&self, mb: &Motherboard) -> Option<&Game> {
        self.all()
            .iter()
            .filter(|game| game.is_in(mb))
            .max_by_key(|game| game.known_by.1.len())
    }

    /// The poke that `text` names, its value chosen: `[GAME >] POKE [= VALUE]`, for the game in the memory
    /// of `mb` when it is not said.
    pub fn poke(&self, text: &str, mb: &Motherboard) -> Result<Poke, String> {
        if self.all().is_empty() {
            return Err(
                "no game known: download WinAPE's pokes, or load its WINAPE.POK".to_owned(),
            );
        }
        let same = |name: &str, wanted: &str| name.to_lowercase() == wanted.trim().to_lowercase();
        let (game, wanted) = match text.split_once('>') {
            Some((name, wanted)) => {
                let named = self.all().iter().find(|game| same(&game.name, name));
                (
                    named
                        .ok_or_else(|| format!("{}: no such game in the database", name.trim()))?,
                    wanted,
                )
            }
            None => (
                self.running(mb)
                    .ok_or("no game of the database is in memory: say GAME > POKE")?,
                text,
            ),
        };
        let (name, value) = wanted.split_once('=').unwrap_or((wanted, ""));
        let poke = game
            .pokes
            .iter()
            .find(|poke| same(&poke.name, name))
            .ok_or_else(|| {
                let names: Vec<&str> = game.pokes.iter().map(|poke| &*poke.name).collect();
                format!(
                    "{}: no such poke for {} ({})",
                    name.trim(),
                    game.name,
                    names.join(", ")
                )
            })?;
        let mut poke = poke.with(value)?;
        poke.name = format!("{}: {}", game.name, poke.name);
        if let Some((at, _)) = poke
            .bytes
            .iter()
            .find(|(at, _)| pokes::read(mb, *at).is_none())
        {
            return Err(format!(
                "{}: no RAM at {} on this machine",
                poke.name,
                pokes::show(*at)
            ));
        }
        Ok(poke)
    }
}

/// The database in bemu's folder.
#[cfg(not(target_arch = "wasm32"))]
fn file() -> Option<std::path::PathBuf> {
    crate::session_store::config_dir().map(|dir| dir.join("pokes").join("WINAPE.POK"))
}

#[cfg(not(target_arch = "wasm32"))]
fn kept() -> Vec<Game> {
    let file = file().and_then(|file| std::fs::read(file).ok());
    file.and_then(|file| parse(&file).ok()).unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
fn kept() -> Vec<Game> {
    Vec::new()
}

/// The database out of WinAPE's archive, downloaded again and kept in bemu's folder.
#[cfg(all(feature = "poke-games", not(target_arch = "wasm32")))]
pub fn update() -> Result<Vec<Game>, String> {
    crate::background::prepared("WinAPE's pokes", || {
        let file = file().ok_or("no folder for WinAPE's pokes")?;
        // (what the background has just downloaded, when the command runs again)
        let just_now = || {
            std::fs::metadata(&file)
                .ok()?
                .modified()
                .ok()?
                .elapsed()
                .ok()
                .filter(|age| age.as_secs() < 60)
        };
        if just_now().is_none() {
            crate::background::may_download()?;
            let archive = crate::downloads::download(address()?)?;
            let wanted = |name: &str| name.to_lowercase().ends_with("winape.pok");
            let database = crate::downloads::entry_named(&archive, "WINAPE.POK", wanted)?;
            // (the one there is kept when this one is not good)
            parse(&database)?;
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder)
                    .map_err(|e| format!("{}: {e}", folder.display()))?;
            }
            bemu_base::file::write_whole(&file, &database)
                .map_err(|e| format!("{}: {e}", file.display()))?;
        }
        parse(&std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?)
    })
}

/// Where WinAPE is, as cpclib knows it.
#[cfg(all(feature = "poke-games", not(target_arch = "wasm32")))]
fn address() -> Result<&'static str, String> {
    use cpclib_runner::delegated::StaticInformation;
    let winape = cpclib_runner::runner::emulator::WinapeVersion::default();
    winape
        .target_os_url()
        .ok_or_else(|| "cpclib has no address for WinAPE".to_owned())
}

#[cfg(test)]
pub(crate) mod test {
    use super::*;

    fn text(text: &str) -> Vec<u8> {
        [&[text.len() as u8], text.as_bytes()].concat()
    }

    /// A database of a game, "Ulm", known by the bytes 1, 2, 3 at 0x8000.
    pub(crate) fn database() -> Vec<u8> {
        const ASKED: u16 = 0xffff;
        let poke = |name: &str, comment: &str, kind: [u8; 3], entries: &[(u16, &[u16])]| {
            let mut bytes = [
                text(name),
                text(comment),
                kind.to_vec(),
                vec![entries.len() as u8],
            ]
            .concat();
            for (at, values) in entries {
                for word in [values.len() as u16, *at].iter().chain(*values) {
                    bytes.extend(word.to_le_bytes());
                }
            }
            bytes
        };
        let pokes = [
            poke(
                "Unlimited Lives",
                "",
                [0, 0, 0xc0],
                &[(0x4000, &[0xa7]), (0x5000, &[1, 2])],
            ),
            poke("1P: Lives", "0 - 255", [0, 0, 0xc0], &[(0x6000, &[ASKED])]),
            poke(
                "Money",
                "0 - 999",
                [0, 0, 0xc0],
                &[(0x6001, &[ASKED, ASKED])],
            ),
            poke(
                "Score",
                "",
                [2, 0, 0xc0],
                &[(0x6010, &[ASKED, ASKED, ASKED])],
            ),
            poke(
                "Score (low byte first)",
                "",
                [2, 1, 0xc0],
                &[(0x6010, &[ASKED, ASKED, ASKED])],
            ),
            poke("Time", "", [4, 0, 0xc0], &[(0x6020, &[ASKED, ASKED])]),
            poke("Level", "", [3, 0, 0xc6], &[(0x4001, &[ASKED])]),
            poke("Map", "", [1, 0, 0xc2], &[(0xc002, &[ASKED])]),
        ];
        let known = [3, 0, 0x00, 0x80, 1, 2, 3];
        [
            MAGIC,
            &[1],
            &text("Ulm"),
            &known,
            &[pokes.len() as u8],
            &pokes.concat(),
        ]
        .concat()
    }

    fn machine() -> Motherboard {
        let mut mb = Motherboard::default();
        mb.ram_banks_mut()[2][..3].copy_from_slice(&[1, 2, 3]);
        mb
    }

    #[test]
    fn a_game_is_known_by_its_bytes() {
        let games = PokeGames::new(parse(&database()).unwrap());
        assert!(games.running(&Motherboard::default()).is_none());
        let mb = machine();
        assert_eq!(games.running(&mb).unwrap().name, "Ulm");
        let poke = games.poke("unlimited lives", &mb).unwrap();
        assert_eq!(
            (&*poke.name, &poke.bytes[..]),
            (
                "Ulm: Unlimited Lives",
                &[(0x4000, 0xa7), (0x5000, 1), (0x5001, 2)][..]
            )
        );
        // (said, it need not be in memory)
        assert!(games
            .poke("ULM > Unlimited Lives", &Motherboard::default())
            .is_ok());
        for wrong in [
            "Nothing",
            "Other > Unlimited Lives",
            "1P: Lives",
            "1P: Lives = 256",
            "Score = 12x",
            "Time = 123",
        ] {
            assert!(games.poke(wrong, &mb).is_err(), "{wrong}");
        }
        assert!(games
            .poke("Unlimited Lives", &Motherboard::default())
            .is_err());
    }

    #[test]
    fn a_value_is_written_as_the_game_keeps_it() {
        let games = PokeGames::new(parse(&database()).unwrap());
        let mb = machine();
        for (text, expected) in [
            ("1P: Lives = 9", &[(0x6000, 9)][..]),
            ("Money = 999", &[(0x6001, 0xe7), (0x6002, 3)]),
            (
                "Score = 12345",
                &[(0x6010, 0x01), (0x6011, 0x23), (0x6012, 0x45)],
            ),
            (
                "Score (low byte first) = 12345",
                &[(0x6010, 0x45), (0x6011, 0x23), (0x6012, 0x01)],
            ),
            ("Time = 7", &[(0x6020, b'0'), (0x6021, b'7')]),
            // (the banks of the extension)
            ("Level = 3", &[(6 * 0x4000 + 1, 3)]),
            ("Map = fe", &[(7 * 0x4000 + 2, 0xfe)]),
        ] {
            assert_eq!(games.poke(text, &mb).unwrap().bytes, expected, "{text}");
        }
    }

    #[test]
    fn a_damaged_database_is_refused() {
        let whole = database();
        for cut in 0..whole.len() {
            assert!(parse(&whole[..cut]).is_err(), "cut at {cut}");
        }
        // (a count of four billions is not believed)
        assert!(parse(b"WPOK\x80\xff\xff\xff\x7f").is_err() && parse(b"N a text").is_err());
    }
}
