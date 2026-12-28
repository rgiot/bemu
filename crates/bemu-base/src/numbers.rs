//! Numbers as they are typed, in a field, a command or a file of symbols: read by the parser
//! of cpclib (its assembler's), so that a number is written the same way everywhere.
//!
//! `&C000`, `#C000`, `$C000`, `0xC000` and `0C000h` are hexadecimal, `%1010`, `0b1010` and
//! `1010b` binary, `@17` and `0o17` octal, bare digits decimal; `_` may separate the digits.

use cpclib_common::parse::parse_value;
use cpclib_common::winnow::error::ContextError;
use cpclib_common::winnow::{BStr, Parser};

/// `text` as a number; `None` when it is not one, or does not fit 32 bits.
pub fn parse(text: &str) -> Option<u32> {
    let text = text.trim();
    // (a name is not a number, whatever its letters: `beefh` is a symbol)
    if !text.starts_with(|c: char| c.is_ascii_digit() || "#$&%@".contains(c)) || !fits(text) {
        return None;
    }
    parse_value::<_, ContextError>.parse(BStr::new(text.as_bytes())).ok()
}

/// `text` as a number where bare digits are in the base `radix` (2, 8, 10 or 16): a field that
/// is all hexadecimal takes `C000`. What is marked (`&`, `%`, `0x`...) is read as marked.
pub fn parse_in(text: &str, radix: u32) -> Option<u32> {
    let text = text.trim();
    let mark = match radix {
        16 => "0x",
        8 => "0o",
        2 => "%",
        _ => return parse(text),
    };
    // (`_` between digits, as the parser takes it)
    if text.starts_with(|c: char| c.is_digit(radix)) && text.chars().all(|c| c.is_digit(radix) || c == '_') {
        return parse(&format!("{mark}{text}"));
    }
    parse(text)
}

/// Whether the digits of `text` fit 32 bits whatever their base (the parser does not check).
fn fits(text: &str) -> bool {
    let unmarked = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).unwrap_or(text);
    let unmarked = unmarked.strip_suffix(['h', 'H']).unwrap_or(unmarked);
    let digits = |text: &str| text.bytes().filter(u8::is_ascii_alphanumeric).count();
    if digits(unmarked) <= 8 {
        return true;
    }
    // more digits than eight: those of a binary number, marked as one
    let binary = text
        .strip_prefix('%')
        .or_else(|| text.strip_prefix("0b"))
        .or_else(|| text.strip_prefix("0B"))
        .or_else(|| text.strip_suffix(['b', 'B']));
    binary.is_some_and(|body| body.trim().bytes().all(|c| matches!(c, b'0' | b'1' | b'_')) && digits(body) <= 32)
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_number_is_read_as_the_assembler_reads_it() {
        for text in ["&C000", "#C000", "$C000", "0xC000", "0XC000", "0C000h", "49152", " 49152 ", "49_152"] {
            assert_eq!(parse(text), Some(0xc000), "{text}");
        }
        assert_eq!(parse("%1010"), Some(10));
        assert_eq!(parse("0b1010"), Some(10));
        assert_eq!(parse("1010b"), Some(10));
        assert_eq!(parse("@17"), Some(15));
        assert_eq!(parse("0xFFFFFFFF"), Some(u32::MAX));
        assert_eq!(parse("%11111111111111111111111111111111"), Some(u32::MAX));
        for text in ["", "C000", "beefh", "12 34", "&", "0x", "12z", "-1", "&1FFFFFFFF", "99999999999"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn bare_digits_are_in_the_base_of_the_field() {
        assert_eq!(parse_in("C000", 16), Some(0xc000));
        assert_eq!(parse_in("10", 16), Some(16));
        assert_eq!(parse_in("10", 10), Some(10));
        assert_eq!(parse_in("17", 8), Some(15));
        assert_eq!(parse_in("101", 2), Some(5));
        // what is marked is read as marked, whatever the base
        assert_eq!(parse_in("&10", 10), Some(16));
        assert_eq!(parse_in("%101", 16), Some(5));
        assert_eq!(parse_in("0x10", 2), Some(16));
        assert_eq!(parse_in("C0_00", 16), Some(0xc000));
        assert_eq!(parse_in("xyz", 16), None);
        assert_eq!(parse_in("", 16), None);
    }
}
