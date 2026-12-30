//! A pattern of bytes searched in the memory: `3E ?? CD 5A BB`, `"text"`, `&BB5A` (a word, low byte
//! first), one after the other.

/// Bytes, some of them any (`?`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern(Vec<Unit>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Any,
    Byte(u8),
    /// A character of a text.
    Char(u8),
}

/// How the characters of a text are compared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    /// `a` is `A`.
    pub any_case: bool,
    /// Bit 7 is ignored: it marks the last character of a name in the firmware's tables.
    pub any_bit7: bool,
}

impl Pattern {
    /// Hexadecimal bytes (`3E`, `3e01`), `?` or `??` for any byte, a word after `&`, `#` or `$`
    /// (`&BB5A`: 5A BB), a text between quotes.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut units = Vec::new();
        let mut rest = text.trim_start();
        while let Some(first) = rest.chars().next() {
            if first == '"' {
                let end = rest[1..].find('"').ok_or("a text without its closing \"")?;
                for c in rest[1..=end].chars() {
                    units.push(Unit::Char(
                        u8::try_from(c).ok().filter(u8::is_ascii).ok_or(format!("{c}: not of the CPC"))?,
                    ));
                }
                rest = rest[end + 2..].trim_start();
                continue;
            }
            let end = rest.find(|c: char| c.is_whitespace() || c == ',' || c == '"').unwrap_or(rest.len());
            let word = &rest[..end];
            rest = rest[end..].trim_start_matches([' ', '\t', ',']);
            if word.is_empty() {
                continue;
            }
            if word.chars().all(|c| c == '?') {
                units.extend(std::iter::repeat_n(Unit::Any, word.len().div_ceil(2)));
                continue;
            }
            let bad = || format!("{word}: not bytes in hexadecimal");
            if let Some(digits) = word.strip_prefix(['&', '#', '$']).filter(|digits| digits.len() > 2) {
                let value = bemu_base::numbers::parse_in(digits, 16)
                    .and_then(|value| u16::try_from(value).ok())
                    .ok_or_else(bad)?;
                units.extend(value.to_le_bytes().map(Unit::Byte));
                continue;
            }
            let digits = word.trim_start_matches(['&', '#', '$']);
            let padded = if digits.len() == 1 { format!("0{digits}") } else { digits.to_owned() };
            if !padded.is_ascii() || padded.len() % 2 != 0 || padded.is_empty() {
                return Err(bad());
            }
            for at in (0..padded.len()).step_by(2) {
                units.push(Unit::Byte(u8::from_str_radix(&padded[at..at + 2], 16).map_err(|_| bad())?));
            }
        }
        if units.is_empty() {
            return Err("nothing to look for".into());
        }
        Ok(Self(units))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The bytes themselves (`None`: some are any).
    pub fn bytes(&self) -> Option<Vec<u8>> {
        self.0
            .iter()
            .map(|unit| match unit {
                Unit::Any => None,
                Unit::Byte(byte) | Unit::Char(byte) => Some(*byte),
            })
            .collect()
    }

    fn at(&self, bytes: &[u8], options: Options) -> bool {
        let plain = |byte: u8| {
            let byte = if options.any_bit7 { byte & 0x7f } else { byte };
            if options.any_case { byte.to_ascii_uppercase() } else { byte }
        };
        self.0.iter().zip(bytes).all(|(unit, byte)| match unit {
            Unit::Any => true,
            Unit::Byte(wanted) => wanted == byte,
            Unit::Char(wanted) => plain(*wanted) == plain(*byte),
        })
    }

    /// Where the pattern is in `memory`, the first `most` places (they may overlap).
    pub fn find(&self, memory: &[u8], options: Options, most: usize) -> Vec<usize> {
        memory
            .windows(self.0.len())
            .enumerate()
            .filter(|(_, bytes)| self.at(bytes, options))
            .map(|(at, _)| at)
            .take(most)
            .collect()
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn patterns_are_read() {
        let bytes = |text: &str| Pattern::parse(text).unwrap().bytes().unwrap();
        assert_eq!(bytes("3E 01,c9"), [0x3e, 1, 0xc9]);
        assert_eq!(bytes("3e01C9 5"), [0x3e, 1, 0xc9, 5]);
        assert_eq!(bytes("CD &BB5A \"Hi\"0D"), [0xcd, 0x5a, 0xbb, b'H', b'i', 0x0d]);
        assert_eq!(Pattern::parse("3E ?? ?").unwrap().len(), 3);
        for bad in ["", "3E0", "xy", "\"open", "&12345", "\"é\""] {
            assert!(Pattern::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn patterns_are_found() {
        let memory = *b"\x3e\x01\xcd\x3e\x02\xcdReadY\xd9";
        let find = |text: &str, options| Pattern::parse(text).unwrap().find(&memory, options, 10);
        let exact = Options::default();
        assert_eq!(find("3E ? CD", exact), [0, 3]);
        assert!(find("\"ready\"", exact).is_empty());
        assert_eq!(find("\"ready\"", Options { any_case: true, ..exact }), [6]);
        assert_eq!(find("\"YY\"", Options { any_bit7: true, ..exact }), [10]);
        // the bytes given as bytes are exact
        assert!(find("59 59", Options { any_bit7: true, any_case: true }).is_empty());
        assert_eq!(Pattern::parse("?").unwrap().find(&memory, exact, 4).len(), 4);
    }
}
