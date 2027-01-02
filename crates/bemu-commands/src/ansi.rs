//! What a program writes for a terminal: its text, and the colours and the weight it asks for
//! (`ESC [ ... m`). The rest of what a terminal understands is dropped.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    /// One of the sixteen of a terminal: black, red, green, yellow, blue, magenta, cyan, white, then
    /// the same brighter.
    Named(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub colour: Option<Colour>,
    pub bold: bool,
    pub weak: bool,
    pub italic: bool,
    pub underlined: bool,
}

impl Style {
    /// Apply the numbers of `ESC [ numbers m`.
    fn apply(&mut self, numbers: &str) {
        let mut numbers = numbers
            .split([';', ':'])
            .map(|number| number.parse::<u16>().unwrap_or(0));
        while let Some(number) = numbers.next() {
            match number {
                0 => *self = Self::default(),
                1 => self.bold = true,
                2 => self.weak = true,
                3 => self.italic = true,
                4 => self.underlined = true,
                22 => (self.bold, self.weak) = (false, false),
                23 => self.italic = false,
                24 => self.underlined = false,
                30..=37 => self.colour = Some(Colour::Named((number - 30) as u8)),
                90..=97 => self.colour = Some(Colour::Named((number - 90 + 8) as u8)),
                39 => self.colour = None,
                38 | 48 => {
                    let colour = match numbers.next() {
                        Some(5) => numbers.next().map(|number| indexed(number as u8)),
                        Some(2) => {
                            let mut part = || numbers.next().unwrap_or(0) as u8;
                            Some(Colour::Rgb(part(), part(), part()))
                        }
                        _ => None,
                    };
                    // (the backgrounds are not shown)
                    if number == 38 {
                        self.colour = colour;
                    }
                }
                _ => {}
            }
        }
    }
}

/// A colour of the 256: the sixteen, a cube of 6 levels a side, greys.
fn indexed(number: u8) -> Colour {
    let level = |step: u8| if step == 0 { 0 } else { 55 + 40 * step };
    match number {
        0..=15 => Colour::Named(number),
        16..=231 => {
            let cube = number - 16;
            Colour::Rgb(level(cube / 36), level(cube / 6 % 6), level(cube % 6))
        }
        232..=255 => {
            let grey = 8 + 10 * (number - 232);
            Colour::Rgb(grey, grey, grey)
        }
    }
}

/// A line without what it says to the terminal, and its parts that have a style, in bytes of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub styles: Vec<(Range<usize>, Style)>,
}

/// Read `line`, `style` being the one the line before ended with: kept for the next.
pub fn line(line: &str, style: &mut Style) -> Line {
    let mut read = Line::default();
    let mut from = 0;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            read.text.push(c);
            continue;
        }
        if chars.next() != Some('[') {
            continue;
        }
        let mut numbers = String::new();
        let end = chars.by_ref().find(|c| {
            let ends = ('@'..='~').contains(c);
            if !ends {
                numbers.push(*c);
            }
            ends
        });
        if end == Some('m') {
            read.styled(&mut from, *style);
            style.apply(&numbers);
        }
    }
    read.styled(&mut from, *style);
    read
}

impl Line {
    fn styled(&mut self, from: &mut usize, style: Style) {
        let part = std::mem::replace(from, self.text.len())..self.text.len();
        if !part.is_empty() && style != Style::default() {
            self.styles.push((part, style));
        }
    }

    pub fn trim_end(&mut self) {
        let end = self.text.trim_end().len();
        self.text.truncate(end);
        self.styles.retain_mut(|(part, _)| {
            part.end = part.end.min(end);
            part.start < part.end
        });
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn read(text: &str) -> Line {
        line(text, &mut Style::default())
    }

    #[test]
    fn the_colours_are_kept_apart() {
        let read = read("\x1b[1;31merror\x1b[0m: \x1b[38;5;196mx\x1b[38;2;1;2;3my\x1b[39mz\x1b[2K");
        assert_eq!(read.text, "error: xyz");
        let red = Style {
            colour: Some(Colour::Named(1)),
            bold: true,
            ..Style::default()
        };
        let plain = |colour| Style {
            colour: Some(colour),
            ..Style::default()
        };
        assert_eq!(
            read.styles,
            [
                (0..5, red),
                (7..8, plain(Colour::Rgb(255, 0, 0))),
                (8..9, plain(Colour::Rgb(1, 2, 3)))
            ]
        );
    }

    #[test]
    fn a_style_goes_on_over_the_lines() {
        let mut style = Style::default();
        assert_eq!(line("a \x1b[32mb", &mut style).styles.len(), 1);
        assert_eq!(
            line("c\x1b[m d", &mut style).styles,
            [(
                0..1,
                Style {
                    colour: Some(Colour::Named(2)),
                    ..Style::default()
                }
            )]
        );
        assert_eq!(style, Style::default());
    }

    #[test]
    fn the_spaces_of_the_end_go_with_their_style() {
        let mut read = read("a\x1b[32mb \x1b[31m  ");
        read.trim_end();
        assert_eq!((read.text.as_str(), read.styles.len()), ("ab", 1));
        assert_eq!(read.styles[0].0, 1..2);
    }
}
