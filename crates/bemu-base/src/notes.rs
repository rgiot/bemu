//! What is written about a program while it is read in the debugger, besides the names of its
//! addresses ([`crate::symbols::SymbolTable`]): a comment on an address, and the instructions
//! whose operand is a number and not an address (a counter that happens to be the address of a
//! label). With the names they make a project, kept in one file.
//!
//! The file is a symbol file with more in its comments, so that every tool that reads a symbol
//! file reads the names of a project:
//!
//! ```text
//! ; bemu project
//! start equ #4000
//! ; comment #4002 wait for the frame flyback
//! ; number #4005
//! ```

use std::collections::{BTreeMap, BTreeSet};

use crate::symbols::{parse_number, SymbolTable};

/// The first line of a project file.
const HEADING: &str = "; bemu project: the names, the comments (; comment ADDRESS text) and the operands kept as numbers (; number ADDRESS)";

/// The comments on addresses, and the instructions whose operand is kept as a number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    comments: BTreeMap<u16, String>,
    numbers: BTreeSet<u16>,
}

impl Notes {
    pub fn is_empty(&self) -> bool {
        self.comments.is_empty() && self.numbers.is_empty()
    }

    /// The comment on `address`.
    pub fn comment_at(&self, address: u16) -> Option<&str> {
        self.comments.get(&address).map(String::as_str)
    }

    /// Comment `address` (one line; an empty text forgets the comment). Whether it changed.
    pub fn set_comment(&mut self, address: u16, text: &str) -> bool {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        match text.is_empty() {
            true => self.comments.remove(&address).is_some(),
            false => self.comments.insert(address, text.clone()).as_ref() != Some(&text),
        }
    }

    /// The comments, by address.
    pub fn comments(&self) -> impl Iterator<Item = (u16, &str)> {
        self.comments.iter().map(|(address, text)| (*address, text.as_str()))
    }

    /// Whether the operand of the instruction at `address` is kept as a number.
    pub fn keeps_number(&self, address: u16) -> bool {
        self.numbers.contains(&address)
    }

    /// Keep the operand of the instruction at `address` as a number, or name it again. Whether
    /// it changed.
    pub fn set_number(&mut self, address: u16, number: bool) -> bool {
        match number {
            true => self.numbers.insert(address),
            false => self.numbers.remove(&address),
        }
    }

    /// The instructions whose operand is kept as a number.
    pub fn numbers(&self) -> impl Iterator<Item = u16> + '_ {
        self.numbers.iter().copied()
    }

    pub fn clear(&mut self) {
        self.comments.clear();
        self.numbers.clear();
    }

    /// Add the notes of `other` (its comment on an address replaces the one here).
    pub fn extend(&mut self, other: &Notes) {
        for (address, text) in &other.comments {
            self.comments.insert(*address, text.clone());
        }
        self.numbers.extend(&other.numbers);
    }

    /// The notes of a project file: its lines `; comment ADDRESS text` and `; number ADDRESS`.
    /// (Its names are a symbol file's: [`SymbolTable::parse_file`] reads them.)
    pub fn parse_file(text: &str) -> Notes {
        let mut notes = Notes::default();
        for line in text.lines() {
            let Some(note) = line.trim_start().strip_prefix(';') else {
                continue;
            };
            let mut words = note.trim_start().splitn(2, char::is_whitespace);
            let (Some(what), Some(rest)) = (words.next(), words.next()) else {
                continue;
            };
            let rest = rest.trim();
            let (address, text) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let Some(address) = parse_number(address) else {
                continue;
            };
            match what {
                "comment" => drop(notes.set_comment(address, text)),
                "number" => drop(notes.set_number(address, true)),
                _ => {}
            }
        }
        notes
    }

    /// The project file of these names and notes.
    pub fn file_text(&self, symbols: &SymbolTable) -> String {
        let mut text = format!("{HEADING}\n");
        for (name, address) in symbols.iter() {
            text.push_str(&format!("{name} equ #{address:04X}\n"));
        }
        for (address, comment) in &self.comments {
            text.push_str(&format!("; comment #{address:04X} {comment}\n"));
        }
        for address in &self.numbers {
            text.push_str(&format!("; number #{address:04X}\n"));
        }
        text
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_project_file_is_read_back_as_it_was_written() {
        let mut symbols = SymbolTable::default();
        symbols.insert("start", 0x4000);
        symbols.insert("wait", 0x4002);
        let mut notes = Notes::default();
        assert!(notes.set_comment(0x4002, "  wait for the\nframe  flyback "));
        assert!(!notes.set_comment(0x4002, "wait for the frame flyback"), "the same, on one line");
        assert!(notes.set_comment(0xbb5a, "a ; in it, and #1234"));
        assert!(notes.set_number(0x4005, true) && !notes.set_number(0x4005, true));
        let text = notes.file_text(&symbols);
        assert_eq!(Notes::parse_file(&text), notes, "{text}");
        // the names are those of a symbol file, the rest is comments to it
        let (read, ignored) = SymbolTable::parse_file(&text);
        assert_eq!((read, ignored), (symbols, Vec::new()), "{text}");

        assert!(notes.set_comment(0x4002, " ") && notes.comment_at(0x4002).is_none());
        assert!(!notes.set_comment(0x4002, ""));
        assert!(notes.set_number(0x4005, false) && !notes.keeps_number(0x4005));
    }

    #[test]
    fn other_comments_of_a_symbol_file_are_no_notes() {
        let notes = Notes::parse_file("; made by basm\nstart equ #4000 ; comment #4000 not at the start of the line\n;comment 16386 as decimal\n; number nothing\n; comment\n; numbers #4000\n");
        assert_eq!(notes.comments().collect::<Vec<_>>(), [(0x4002, "as decimal")]);
        assert_eq!(notes.numbers().count(), 0);
    }
}
