//! The execution breakpoints of a source: on its lines, they follow its edits, and go where each
//! line is assembled to. The debugger has the real ones: one added or removed in another window is
//! on its line here too.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use bemu_base::source_lines::{is_file, Row, SourceLines};
use bemu_chips::memory::{BankConfig, PhysicalAddress};
use bemu_commands::commands::{Arg, CommandBus};
use bemu_commands::debugger::location_name;
use bemu_core::motherboard::Motherboard;

use super::source_editor::{kept, moved};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Break {
    /// From 1.
    line: usize,
    /// Where it was asked to the debugger: each use of a macro's line (empty: it is not assembled).
    places: Vec<PhysicalAddress>,
    /// The debugger has it.
    set: bool,
    /// It was clicked here: it is the line's. Another is the address's, where it was put.
    own: bool,
}

/// The breakpoints of one source.
#[derive(Default)]
pub(super) struct SourceBreaks {
    breaks: Vec<Break>,
    /// The source their lines are of.
    text: String,
}

/// A program and one of its sources.
#[derive(Clone, Copy)]
pub(super) struct Assembled<'a> {
    pub lines: &'a SourceLines,
    /// The file of the source, or the name that stands for it.
    pub file: &'a Path,
    /// The source as it was assembled.
    pub was: &'a str,
}

/// Where a program has `address`, of its RAM `page`: in the RAM, a ROM over it or not.
pub(super) fn in_ram(address: u16, page: u8, mb: &Motherboard) -> PhysicalAddress {
    match page {
        0 => PhysicalAddress::Ram {
            bank: address >> 14,
            offset: address & 0x3FFF,
        },
        // (in which of its banks is not said)
        _ => mb.physical_address_for_write(address),
    }
}

/// Where `row` is, its program being in memory: in the RAM, or in the ROM read there.
fn in_memory(row: &Row, mb: &Motherboard) -> PhysicalAddress {
    let (ram, seen) = (
        in_ram(row.address, row.page, mb),
        mb.physical_address(row.address),
    );
    let in_rom = !matches!(seen, PhysicalAddress::Ram { .. })
        && mb.read_byte(row.address) == row.first
        && ram_byte(ram, mb) != Some(row.first);
    if in_rom {
        seen
    } else {
        ram
    }
}

/// The byte of the base 64K at `place` (`None`: it is elsewhere).
fn ram_byte(place: PhysicalAddress, mb: &Motherboard) -> Option<u8> {
    let PhysicalAddress::Ram {
        bank: bank @ 0..4,
        offset,
    } = place
    else {
        return None;
    };
    let BankConfig(page, bank) = BankConfig::of_physical_index(bank, false);
    Some(mb.read_physical_ram(page, bank, offset))
}

/// The line of the program at `place`, in the source.
fn line_at(known: Assembled, place: PhysicalAddress, mb: &Motherboard) -> Option<usize> {
    let line = |address: u16, read: &dyn Fn(u16) -> u8| {
        let (named, line) = known.lines.at(address, read)?;
        is_file(named, known.file).then_some(line)
    };
    if let PhysicalAddress::Ram {
        bank: bank @ 0..4,
        offset,
    } = place
    {
        let read = |address: u16| {
            let place = PhysicalAddress::Ram {
                bank: address >> 14,
                offset: address & 0x3FFF,
            };
            ram_byte(place, mb).expect("the base 64K")
        };
        return line(bank * 0x4000 + offset, &read);
    }
    let (PhysicalAddress::Ram { offset, .. }
    | PhysicalAddress::LowerRom { offset }
    | PhysicalAddress::UpperRom { offset, .. }) = place;
    (0..4u16)
        .map(|region| region * 0x4000 + offset)
        .filter(|address| mb.physical_address(*address) == place)
        .find_map(|address| line(address, &|address| mb.read_byte(address)))
}

/// The line of `text` with code from `line` on, and the first of its instructions wherever it is
/// assembled: a line with none (a comment, a label) gives the next one that has some. `None`: it was
/// typed since, or is after them.
fn code<'a>(
    starts: &'a BTreeMap<usize, Vec<Row>>,
    was: &str,
    text: &str,
    line: usize,
) -> Option<(usize, &'a [Row])> {
    let (found, rows) = starts.range(moved(text, was, line)?..).next()?;
    Some((moved(was, text, *found)?, rows))
}

fn named(places: impl Iterator<Item = PhysicalAddress>) -> Option<Arg> {
    let places = places.map(location_name).collect::<Vec<_>>().join(", ");
    (!places.is_empty()).then_some(Arg::Text(places))
}

pub(super) fn add(bus: &mut CommandBus, places: impl Iterator<Item = PhysicalAddress>) {
    if let Some(places) = named(places) {
        bus.push_with(id!("breakpoint-add"), Some(places));
    }
}

/// (Before any is added: a source may leave a place for another source, whose turn came before.)
pub(super) fn remove(bus: &mut CommandBus, places: impl Iterator<Item = PhysicalAddress>) {
    if let Some(places) = named(places) {
        bus.push_first_with(id!("breakpoint-remove"), Some(places));
    }
}

impl SourceBreaks {
    /// The lines with one, and whether the debugger has it.
    pub fn lines(&self) -> impl Iterator<Item = (usize, bool)> + '_ {
        self.breaks.iter().map(|at| (at.line, at.set))
    }

    /// The lines of those clicked here.
    pub fn own_lines(&self) -> impl Iterator<Item = usize> + '_ {
        self.own().map(|at| at.line)
    }

    /// Where those clicked here are.
    pub fn own_places(&self) -> HashSet<PhysicalAddress> {
        self.own()
            .flat_map(|at| at.places.iter().copied())
            .collect()
    }

    fn own(&self) -> impl Iterator<Item = &Break> + '_ {
        self.breaks.iter().filter(|at| at.own)
    }

    /// Those at `lines` of the source `text`, for its next program.
    pub fn restore(&mut self, text: &str, lines: impl Iterator<Item = usize>) {
        self.text = text.to_owned();
        let waiting = |line| Break {
            line,
            places: Vec::new(),
            set: false,
            own: true,
        };
        self.breaks = lines.map(waiting).collect();
    }

    /// Another source is there.
    pub fn clear(&mut self) {
        self.breaks.clear();
    }

    /// The source is `text` now: a line taken out takes its breakpoint with it.
    pub fn edited(&mut self, text: &str, bus: &mut CommandBus) {
        if self.text == text {
            return;
        }
        let was = std::mem::replace(&mut self.text, text.to_owned());
        let mut gone = Vec::new();
        self.breaks
            .retain_mut(|at| match kept(&was, text, at.line) {
                Some(line) => {
                    at.line = line;
                    true
                }
                None => {
                    gone.append(&mut at.places);
                    false
                }
            });
        remove(bus, gone.into_iter());
    }

    /// Another program was made: each clicked here goes where its line is now. Nothing is done for a
    /// program this source is not in.
    pub fn program(&mut self, made: Assembled, mb: &Motherboard, bus: &mut CommandBus) {
        let starts = made.lines.starts(|named| is_file(named, made.file));
        if starts.is_empty() {
            return;
        }
        let before = self.own_places();
        // (the others are on the lines that are at their addresses now: `follow` finds them)
        self.breaks.retain(|at| at.own);
        for at in &mut self.breaks {
            let (line, places) = match code(&starts, made.was, &self.text, at.line) {
                // (the program may not be in memory yet)
                Some((line, rows)) => (
                    line,
                    rows.iter()
                        .map(|row| in_ram(row.address, row.page, mb))
                        .collect(),
                ),
                None => (at.line, Vec::new()),
            };
            if places != at.places {
                *at = Break {
                    line,
                    places,
                    set: false,
                    own: true,
                };
            }
        }
        let mut lines = HashSet::new();
        self.breaks.retain(|at| lines.insert(at.line));
        let after = self.own_places();
        remove(bus, before.difference(&after).copied());
        // (all: another source may have left one of them)
        add(bus, after.into_iter());
    }

    /// The program in memory does not say its lines: each clicked here waits for the next that does.
    pub fn unplaced(&mut self, bus: &mut CommandBus) {
        remove(bus, self.own_places().into_iter());
        self.breaks.retain(|at| at.own);
        for at in &mut self.breaks {
            (at.places, at.set) = (Vec::new(), false);
        }
    }

    /// What was done elsewhere to the `breakpoints` of the debugger is done here.
    pub fn follow(
        &mut self,
        known: Assembled,
        breakpoints: &HashSet<PhysicalAddress>,
        mb: &Motherboard,
    ) {
        self.breaks.retain_mut(|at| {
            if at.set {
                at.places.retain(|place| breakpoints.contains(place));
                return !at.places.is_empty();
            }
            at.set = at.places.iter().any(|place| breakpoints.contains(place));
            true
        });
        let here: HashSet<_> = self
            .breaks
            .iter()
            .flat_map(|at| at.places.iter().copied())
            .collect();
        for &place in breakpoints.difference(&here) {
            let Some(line) =
                line_at(known, place, mb).and_then(|line| moved(known.was, &self.text, line))
            else {
                continue;
            };
            self.breaks.push(Break {
                line,
                places: vec![place],
                set: true,
                own: false,
            });
        }
    }

    /// The margin of `line` was clicked. `known`: the program in memory, if its lines are known.
    pub fn toggle(
        &mut self,
        line: usize,
        known: Option<Assembled>,
        mb: &Motherboard,
        bus: &mut CommandBus,
    ) {
        let (here, others): (Vec<_>, Vec<_>) = std::mem::take(&mut self.breaks)
            .into_iter()
            .partition(|at| at.line == line);
        self.breaks = others;
        if !here.is_empty() {
            remove(bus, here.into_iter().flat_map(|at| at.places));
            return;
        }
        let starts = known.map(|known| known.lines.starts(|named| is_file(named, known.file)));
        let found = known
            .zip(starts.as_ref())
            .and_then(|(known, starts)| code(starts, known.was, &self.text, line));
        let (line, places) = found.map_or((line, Vec::new()), |(line, rows)| {
            (line, rows.iter().map(|row| in_memory(row, mb)).collect())
        });
        // (the line it goes to may have one already)
        if self.breaks.iter().any(|at| at.line == line) {
            return;
        }
        add(bus, places.iter().copied());
        self.breaks.push(Break {
            line,
            places,
            set: false,
            own: true,
        });
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::ui::tests::Target;
    use bemu_commands::commands::{CommandTarget, HostSettings};

    const SOURCE: &str = " org &4000\nstart\n ld a,1\n; why\n ld b,2\n ret";

    struct Desk {
        target: Target,
        bus: CommandBus,
        breaks: SourceBreaks,
        lines: SourceLines,
        was: String,
        text: String,
    }

    impl Desk {
        fn new() -> Self {
            Self {
                target: Target(
                    Motherboard::default(),
                    bemu_commands::commands::debugger(),
                    HostSettings::default(),
                ),
                bus: CommandBus::default(),
                breaks: SourceBreaks::default(),
                lines: SourceLines::default(),
                was: String::new(),
                text: SOURCE.into(),
            }
        }

        /// The source assembled: the lines that have code, at `origin`.
        fn assembled(&mut self, origin: u16) {
            let mut address = origin;
            let mut rows = Vec::new();
            for (at, line) in self.text.lines().enumerate() {
                let bytes: &[u8] = match line.trim() {
                    "ld a,1" => &[0x3E, 1],
                    "ld b,2" => &[0x06, 2],
                    "ret" => &[0xC9],
                    _ => continue,
                };
                for (n, byte) in bytes.iter().enumerate() {
                    self.target.0.write_base_ram(address + n as u16, *byte);
                }
                let len = bytes.len() as u16;
                rows.push(Row {
                    file: 0,
                    line: at as u32 + 1,
                    address,
                    len,
                    page: 0,
                    first: bytes[0],
                });
                address += len;
            }
            self.lines = SourceLines::new(vec!["source.asm".into()], rows);
            self.was = self.text.clone();
            self.breaks.edited(&self.text, &mut self.bus);
            let made = Assembled {
                lines: &self.lines,
                file: Path::new("source.asm"),
                was: &self.was,
            };
            self.breaks.program(made, &self.target.0, &mut self.bus);
            self.frame();
        }

        fn frame(&mut self) {
            self.breaks.edited(&self.text, &mut self.bus);
            self.bus.run(&mut self.target);
            let found = self.target.debugger().unwrap().exec_breakpoints().collect();
            let known = Assembled {
                lines: &self.lines,
                file: Path::new("source.asm"),
                was: &self.was,
            };
            self.breaks.follow(known, &found, &self.target.0);
        }

        fn click(&mut self, line: usize) {
            self.breaks.edited(&self.text, &mut self.bus);
            let known = Assembled {
                lines: &self.lines,
                file: Path::new("source.asm"),
                was: &self.was,
            };
            let known = Some(known).filter(|known| !known.lines.is_empty());
            self.breaks
                .toggle(line, known, &self.target.0, &mut self.bus);
            self.frame();
        }

        fn found(&self) -> Vec<u16> {
            let place = |place| match place {
                PhysicalAddress::Ram { bank, offset } => bank * 0x4000 + offset,
                _ => panic!("{place:?}"),
            };
            let mut found: Vec<_> = self
                .target
                .debugger()
                .unwrap()
                .exec_breakpoints()
                .map(place)
                .collect();
            found.sort_unstable();
            found
        }

        fn shown(&self) -> Vec<(usize, bool)> {
            let mut shown: Vec<_> = self.breaks.lines().collect();
            shown.sort_unstable();
            shown
        }
    }

    /// Asked before the program is assembled, they are there once it is; assembled elsewhere, they
    /// go there, and leave nothing behind.
    #[test]
    fn they_go_where_their_lines_are_assembled() {
        let mut desk = Desk::new();
        desk.click(5);
        desk.click(4);
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(4, false), (5, false)], vec![])
        );
        desk.click(4);
        assert_eq!(desk.shown(), [(5, false)]);
        desk.assembled(0x4000);
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(5, true)], vec![0x4002])
        );
        desk.assembled(0x8000);
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(5, true)], vec![0x8002])
        );
        desk.click(5);
        assert_eq!((desk.shown(), desk.found()), (vec![], vec![]));
    }

    /// A line with no code gives its breakpoint to the next one that has some; after the last one, it waits.
    #[test]
    fn a_line_without_code_gives_it_to_the_next() {
        let mut desk = Desk::new();
        desk.assembled(0x4000);
        desk.click(1);
        desk.click(4);
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(3, true), (5, true)], vec![0x4000, 0x4002])
        );
        // (the same one again)
        desk.click(4);
        assert_eq!(desk.found(), [0x4000, 0x4002]);
        desk.click(7);
        assert_eq!(
            (desk.shown(), desk.found().len()),
            (vec![(3, true), (5, true), (7, false)], 2)
        );
    }

    /// A line assembled several times, a macro's, has one at each; they go together.
    #[test]
    fn a_macros_line_stops_at_each_use() {
        let mut desk = Desk::new();
        desk.assembled(0x4000);
        let row = |line, address, first| Row {
            file: 0,
            line,
            address,
            len: 2,
            page: 0,
            first,
        };
        desk.target.0.write_base_ram(0x4010, 0x3E);
        let rows = vec![
            row(3, 0x4000, 0x3E),
            row(5, 0x4002, 6),
            row(3, 0x4010, 0x3E),
        ];
        desk.lines = SourceLines::new(vec!["source.asm".into()], rows);
        desk.click(3);
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(3, true)], vec![0x4000, 0x4010])
        );
        // one taken out elsewhere leaves the other
        let first = PhysicalAddress::Ram { bank: 1, offset: 0 };
        remove(&mut desk.bus, [first].into_iter());
        desk.frame();
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(3, true)], vec![0x4010])
        );
        desk.click(3);
        assert_eq!((desk.shown(), desk.found()), (vec![], vec![]));
    }

    #[test]
    fn they_follow_the_edits() {
        let mut desk = Desk::new();
        desk.assembled(0x4000);
        desk.click(3);
        desk.click(6);
        desk.text.insert_str(0, "; new\n");
        desk.frame();
        assert_eq!(desk.shown(), [(4, true), (7, true)]);
        // a line typed in keeps its own, one taken out loses it
        desk.text = desk.text.replace(" ld a,1", " ld a,12");
        desk.frame();
        assert_eq!(desk.shown(), [(4, true), (7, true)]);
        desk.text = desk.text.replace(" ld a,12", " ld a,1");
        desk.frame();
        // a line typed since the program was made has no address yet
        desk.text.insert_str(0, " ret\n");
        desk.click(1);
        assert_eq!(desk.shown(), [(1, false), (5, true), (8, true)]);
        desk.assembled(0x4000);
        assert_eq!(
            (desk.shown(), desk.found()),
            (
                vec![(1, true), (5, true), (8, true)],
                vec![0x4000, 0x4001, 0x4005]
            )
        );
        desk.text = desk.text.replacen(" ld a,1\n", "", 1);
        desk.frame();
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(1, true), (7, true)], vec![0x4000, 0x4005])
        );
    }

    /// Under a ROM the program is in the RAM, and so are its breakpoints; a program in a ROM has them there.
    #[test]
    fn they_are_under_the_rom() {
        let mut desk = Desk::new();
        desk.assembled(0x0100);
        assert!(matches!(
            desk.target.0.physical_address(0x0100),
            PhysicalAddress::LowerRom { .. }
        ));
        desk.click(5);
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(5, true)], vec![0x0102])
        );
        desk.assembled(0x0200);
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(5, true)], vec![0x0202])
        );
        desk.click(5);
        let first = desk.target.0.read_byte(0x0300);
        let row = Row {
            file: 0,
            line: 3,
            address: 0x0300,
            len: 1,
            page: 0,
            first,
        };
        desk.target.0.write_base_ram(0x0300, !first);
        desk.lines = SourceLines::new(vec!["source.asm".into()], vec![row]);
        desk.click(3);
        let found: Vec<_> = desk.target.debugger().unwrap().exec_breakpoints().collect();
        assert_eq!(
            (desk.shown(), found),
            (
                vec![(3, true)],
                vec![PhysicalAddress::LowerRom { offset: 0x0300 }]
            )
        );
        desk.click(3);
        assert!(desk.shown().is_empty() && desk.found().is_empty());
    }

    /// The other windows' breakpoints are on their lines; removed there, they are gone here.
    #[test]
    fn they_are_the_debuggers() {
        let mut desk = Desk::new();
        desk.assembled(0x4000);
        let ram = |address: u16| PhysicalAddress::Ram {
            bank: address >> 14,
            offset: address & 0x3FFF,
        };
        add(&mut desk.bus, [0x4002, 0x1234].map(ram).into_iter());
        desk.frame();
        assert_eq!(desk.shown(), [(5, true)]);
        remove(&mut desk.bus, [ram(0x4002)].into_iter());
        desk.frame();
        assert_eq!((desk.shown(), desk.found()), (vec![], vec![0x1234]));
        // a program this source is not in leaves them
        desk.click(3);
        let other = Row {
            file: 0,
            line: 1,
            address: 0x9000,
            len: 1,
            page: 0,
            first: 0,
        };
        let other = SourceLines::new(vec!["other.asm".into()], vec![other]);
        let other = Assembled {
            lines: &other,
            file: Path::new("source.asm"),
            was: &desk.was,
        };
        desk.breaks.program(other, &desk.target.0, &mut desk.bus);
        desk.frame();
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(3, true)], vec![0x1234, 0x4000])
        );
    }

    #[test]
    fn they_come_back_with_the_source() {
        let mut desk = Desk::new();
        desk.breaks.restore(SOURCE, [3, 6].into_iter());
        desk.assembled(0x4000);
        assert_eq!(
            (desk.shown(), desk.found()),
            (vec![(3, true), (6, true)], vec![0x4000, 0x4004])
        );
        desk.breaks.clear();
        assert!(desk.shown().is_empty());
    }
}
