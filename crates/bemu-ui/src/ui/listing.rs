//! The colours of a listing the emulator makes: an instruction disassembled, a BASIC program read
//! from the memory (by cpclib-lsp, when there is one).

use std::ops::Range;

use super::theme;

/// A piece of a line, in bytes of it, and its colour.
pub(super) type Pieces = Vec<(Range<usize>, egui::Color32)>;

const REGISTERS: [&str; 37] = [
    "a", "b", "c", "d", "e", "h", "l", "f", "i", "r", "af", "bc", "de", "hl", "sp", "pc", "ix", "iy", "ixh", "ixl",
    "iyh", "iyl", "af'", "nz", "z", "nc", "po", "pe", "p", "m", "bc'", "de'", "hl'", "hx", "lx", "hy", "ly",
];

/// The pieces of `text`, an instruction as the disassembler writes it: its name, the registers and
/// the conditions, the numbers, the labels.
pub(super) fn instruction(visuals: &egui::Visuals, text: &str) -> Pieces {
    let mut pieces = Vec::new();
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '\'' | '&' | '#' | '+' | '$');
    let mut at = 0;
    while let Some(found) = text[at..].find(word) {
        let start = at + found;
        let end = text[start..].find(|c| !word(c)).map_or(text.len(), |length| start + length);
        let piece = &text[start..end];
        at = end;
        let code = if pieces.is_empty() {
            theme::Code::Instruction
        } else if REGISTERS.iter().any(|name| {
            // `IX+0x5`: the register, then the number in its colour too
            piece.split('+').next().is_some_and(|first| first.eq_ignore_ascii_case(name))
        }) {
            theme::Code::Register
        } else if piece.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '&' | '#' | '$')) {
            theme::Code::Number
        } else {
            theme::Code::Label
        };
        pieces.push((start..end, theme::code(visuals, code)));
    }
    pieces
}

/// `text` in `color`, its `pieces` in theirs.
pub(super) fn job(text: &str, font: egui::FontId, color: egui::Color32, pieces: &Pieces) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let mut at = 0;
    for (piece, colour) in pieces {
        if piece.start < at || !text.is_char_boundary(piece.start) || !text.is_char_boundary(piece.end) {
            continue;
        }
        job.append(&text[at..piece.start], 0.0, egui::TextFormat::simple(font.clone(), color));
        job.append(&text[piece.clone()], 0.0, egui::TextFormat::simple(font.clone(), *colour));
        at = piece.end;
    }
    job.append(&text[at..], 0.0, egui::TextFormat::simple(font, color));
    job
}

#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
pub(super) use server::BasicColours;

#[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
mod server {
    use bemu_commands::language_server::{self, Language, Server};

    use super::{theme, Pieces, Range};

    /// cpclib-lsp reading a BASIC program.
    #[derive(Default)]
    pub(in crate::ui) struct BasicColours {
        server: Option<Server>,
        /// It was looked for since the window is open.
        asked: bool,
        /// Which one it is was looked for so (see [`language_server::is_own`]).
        own: bool,
        /// The one chosen (`None`: the one of the `PATH`).
        program: Option<std::path::PathBuf>,
    }

    impl BasicColours {
        pub fn set_server(&mut self, program: &std::path::Path) {
            self.program = Some(program.to_owned());
            self.closed();
        }

        pub fn closed(&mut self) {
            self.server = None;
            self.asked = false;
        }

        /// The program is `text`.
        pub fn update(&mut self, ctx: &egui::Context, text: &str) {
            let own = language_server::is_own();
            if std::mem::replace(&mut self.own, own) != own && self.program.is_none() {
                self.closed();
            }
            if !self.asked {
                self.asked = true;
                let ctx = ctx.clone();
                self.server = self
                    .program
                    .clone()
                    .or_else(language_server::find)
                    .and_then(|program| Server::start(&program, Language::Basic, move || ctx.request_repaint()).ok());
            }
            // (gone, it is looked for again with the window opened again)
            if self.server.as_mut().is_some_and(|server| !server.update(None, text)) {
                self.server = None;
            }
        }

        /// The pieces of `range` of line `number`, from 0, that reads `line`.
        pub fn pieces(&self, visuals: &egui::Visuals, number: usize, line: &str, range: Range<usize>) -> Pieces {
            let Some(server) = &self.server else { return Pieces::new() };
            server
                .tokens(number, line)
                .into_iter()
                .filter(|token| token.start < range.end && token.end > range.start)
                .filter_map(|token| {
                    let piece = token.start.max(range.start) - range.start..token.end.min(range.end) - range.start;
                    Some((piece, theme::source(visuals, token.kind)?))
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn an_instruction_has_its_colours() {
        let visuals = egui::Visuals::dark();
        let code = |code| theme::code(&visuals, code);
        let text = "LD HL, (0xbe00)";
        assert_eq!(
            instruction(&visuals, text),
            [
                (0..2, code(theme::Code::Instruction)),
                (3..5, code(theme::Code::Register)),
                (8..14, code(theme::Code::Number)),
            ]
        );
        let kinds: Vec<_> = instruction(&visuals, "CALL NZ, TXT_OUTPUT").into_iter().map(|(_, colour)| colour).collect();
        assert_eq!(kinds, [theme::Code::Instruction, theme::Code::Register, theme::Code::Label].map(code));
        let job = job(text, egui::FontId::monospace(12.0), egui::Color32::WHITE, &instruction(&visuals, text));
        assert_eq!(job.text, text);
    }
}
