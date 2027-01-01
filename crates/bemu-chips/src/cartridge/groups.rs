//! The cartridge a CRO makes: several of them, its groups, in one memory, of which the port reaches
//! one at a time.
//!
//! A program changes the group as the integration guide of the format proposes, after the PicoGX's
//! commands: a read of &133C then of &25C4, in the page 0 and with no other read of the cartridge
//! between them, then of the command's number: &10 puts there the group whose number is the low byte
//! of the next read; &11 makes the two next reads give the number of the group, then what became of
//! the last command. A fetch of an instruction, or what an interrupt reads, is a read as any other.
//! A CRO of one group answers too.

use super::{Cartridge, SLOT_PAGES};
use crate::memory::{Bank, Readable};
use bemu_base::roms::cro::{Cro, Group, Layout, Machines, PAGE};

const FIRST_KEY: u16 = 0x133c;
const SECOND_KEY: u16 = 0x25c4;
const SELECT: u8 = 0x10;
const QUERY: u8 = 0x11;

/// A group of the CRO the cartridge is.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CartridgeGroup {
    /// Its number, by which a program asks for it.
    pub number: u32,
    pub title: String,
    /// The page of the memory its page 0 is.
    first: usize,
    /// What is kept of the number of a page (the file's mask).
    mask: usize,
}

/// What the board waits for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Step {
    #[default]
    FirstKey,
    SecondKey,
    Command,
    Number,
}

const STEPS: [Step; 4] = [Step::FirstKey, Step::SecondKey, Step::Command, Step::Number];

/// The groups of a cartridge, the one that is there and the dialogue with the program.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Groups {
    all: Vec<CartridgeGroup>,
    /// The one that is there.
    current: usize,
    /// The one there at power on: chosen by the user.
    start: usize,
    step: Step,
    /// The reads still answered by the board.
    answers: u8,
    /// The last group asked for does not exist.
    unknown: bool,
}

impl Groups {
    fn find(&self, number: u32) -> Option<usize> {
        self.all.iter().position(|group| group.number == number)
    }

    /// `offset` of a page is read: what the board answers in place of the memory.
    #[cold]
    fn was_read(&mut self, page_0: bool, offset: u16) -> Option<u8> {
        // (a command and a number are the low byte of the address, whatever the page)
        let low = offset as u8;
        match (std::mem::take(&mut self.step), low) {
            (Step::Command, SELECT) => self.step = Step::Number,
            (Step::Command, QUERY) => self.answers = 2,
            (Step::Command, _) => {}
            (Step::Number, number) => {
                let asked = self.find(u32::from(number));
                self.unknown = asked.is_none();
                self.current = asked.unwrap_or(self.current);
            }
            (Step::SecondKey, _) if page_0 && offset == SECOND_KEY => self.step = Step::Command,
            (Step::FirstKey | Step::SecondKey, _) => {
                if page_0 && offset == FIRST_KEY {
                    self.step = Step::SecondKey;
                }
                let answer = match self.answers {
                    2 => Some(self.all[self.current].number as u8),
                    1 => Some(u8::from(self.unknown)),
                    _ => None,
                };
                self.answers = self.answers.saturating_sub(1);
                return answer;
            }
        }
        None
    }
}

/// The machines a CRO's group is meant for, from the one that does the most.
pub fn models_of(machines: Machines) -> Vec<bemu_base::model::CpcModel> {
    use bemu_base::model::CpcModel::*;
    let known = [
        (Machines::CPC6128_PLUS, Cpc6128Plus),
        (Machines::CPC6128, Cpc6128),
        (Machines::CPC464_PLUS, Cpc464Plus),
        (Machines::CPC664, Cpc664),
        (Machines::CPC464, Cpc464),
        (Machines::GX4000, Gx4000),
    ];
    known.into_iter().filter(|(machine, _)| machines.has(*machine)).map(|(_, model)| model).collect()
}

impl Cartridge {
    /// The cartridge the groups of a CRO make, `chosen` there at power on (`#` and its number; none:
    /// the group 0, else the first). Its sets of ROMs for a CPC are not of it.
    pub fn from_cro(cro: &Cro, chosen: Option<&str>) -> Result<Self, String> {
        let chosen = bemu_base::roms::chosen_group(cro, chosen)?;
        if !chosen.is_cartridge() {
            return Err(format!("{}: a set of ROMs, not a cartridge", chosen.title()));
        }
        let groups: Vec<Group> = cro.groups.iter().filter(|group| group.is_cartridge()).cloned().collect();
        let titles: Vec<String> = groups.iter().map(Group::title).collect();
        let layout = Layout::new(&groups.into(), super::MAX_PAGES * PAGE)?;
        let mut pages: Vec<_> = layout.memory.chunks(PAGE).map(|page| Box::new(Bank::from_bytes(page))).collect();
        let mut all = Vec::new();
        for (group, title) in layout.groups.iter().zip(titles) {
            let first = group.base as usize / PAGE;
            let mask = (group.mask as usize / PAGE) & (SLOT_PAGES - 1);
            // (past the last page there is nothing: 0)
            if pages.len() <= first + mask {
                pages.resize_with(first + mask + 1, || Box::new(Bank::from_bytes(&[0; PAGE])));
            }
            // a mask of less than a page: the part of each page it keeps, over and over
            let inside = group.mask as usize % PAGE;
            let first = if inside == PAGE - 1 {
                first
            } else {
                let folded = (first..=first + mask).map(|page| {
                    let bytes: Vec<u8> = (0..PAGE)
                        .map(|at| pages[page].read((at & inside) as u16))
                        .collect();
                    Box::new(Bank::from_bytes(&bytes))
                });
                let folded: Vec<_> = folded.collect();
                pages.extend(folded);
                pages.len() - mask - 1
            };
            all.push(CartridgeGroup { number: group.number, title, first, mask });
        }
        let mut cartridge = Self::of(pages, None, Vec::new());
        cartridge.groups.all = all;
        cartridge.start_group(chosen.number);
        Ok(cartridge)
    }

    /// The groups of the CRO it is; none when it comes from another file.
    pub fn groups(&self) -> &[CartridgeGroup] {
        &self.groups.all
    }

    /// The group that is there.
    pub fn group(&self) -> Option<&CartridgeGroup> {
        self.groups.all.get(self.groups.current)
    }

    /// The group `number` there, now and at each power on. Whether there is one.
    pub fn start_group(&mut self, number: u32) -> bool {
        let found = self.groups.find(number);
        if let Some(found) = found {
            self.groups = Groups { all: std::mem::take(&mut self.groups.all), current: found, start: found, ..Default::default() };
            self.show_group();
        }
        found.is_some()
    }

    /// What the port reaches from the group that is there.
    fn show_group(&mut self) {
        if let Some(CartridgeGroup { first, mask, .. }) = self.group() {
            (self.first, self.mask) = (*first, *mask);
        }
    }

    /// As at power on: the first slot, or the group chosen.
    pub fn restart(&mut self) {
        match self.group() {
            Some(_) => self.start_group(self.groups.all[self.groups.start].number),
            None => {
                self.set_slot(0);
                true
            }
        };
    }

    /// Whether the board looks at the read of the cartridge at `offset`.
    #[inline]
    pub(super) fn groups_look_at(&self, offset: u16) -> bool {
        let groups = &self.groups;
        !groups.all.is_empty()
            && (offset == FIRST_KEY || groups.step != Step::FirstKey || groups.answers > 0)
    }

    pub(super) fn group_was_read(&mut self, page: u8, offset: u16) -> Option<u8> {
        let answer = self.groups.was_read(page == 0, offset & 0x3fff);
        self.show_group();
        answer
    }

    /// Where the port is, for a saved state: the slot, or the group and the dialogue with the
    /// program.
    pub fn position(&self) -> u32 {
        let Groups { all, current, step, answers, unknown, .. } = &self.groups;
        if all.is_empty() {
            return self.slot() as u32;
        }
        *current as u32 | (*step as u32) << 16 | u32::from(*answers) << 18 | u32::from(*unknown) << 20
    }

    /// The port where [`Self::position`] said; one of another cartridge changes nothing.
    pub fn set_position(&mut self, position: u32) {
        if self.groups.all.is_empty() {
            return self.set_slot(position as usize);
        }
        let current = (position & 0xffff) as usize;
        if current < self.groups.all.len() {
            self.groups.current = current;
            self.groups.step = STEPS[(position >> 16 & 3) as usize];
            self.groups.answers = (position >> 18 & 3).min(2) as u8;
            self.groups.unknown = position >> 20 & 1 != 0;
            self.show_group();
        }
    }

    /// Whether the groups agree with the memory (see [`Self::is_whole`]).
    pub(super) fn groups_are_whole(&self) -> bool {
        let Groups { all, current, start, answers, .. } = &self.groups;
        let inside = |group: &CartridgeGroup| {
            group.mask < SLOT_PAGES && group.first.checked_add(group.mask).is_some_and(|last| last < self.pages.len())
        };
        all.is_empty() || (*current < all.len() && *start < all.len() && *answers <= 2 && all.iter().all(inside))
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use bemu_base::roms::cro::{Rom, RomKind};

    /// Three groups, each ROM full of its number: 0 with a hole, 3 whose mask keeps two pages, and a
    /// set of ROMs.
    fn cro() -> Cro {
        let page = |page: u32, fill: u8| Rom::new(RomKind::Bankable, 1, page, "", vec![fill; PAGE]);
        let mut first = Group::new(0, "First");
        first.roms = vec![page(0, 1), page(2, 2)];
        let mut second = Group::new(3, "");
        second.mask = 0x7fff;
        second.roms = vec![page(0, 3), page(1, 4)];
        let mut set = Group::new(9, "A set");
        set.roms = vec![Rom::new(RomKind::Low, 0, 0, "OS", vec![5; PAGE])];
        Cro::from(vec![first, set, second])
    }

    fn seen(cartridge: &Cartridge, pages: std::ops::Range<u8>) -> Vec<u8> {
        pages.map(|page| cartridge.read(page, 0x123)).collect()
    }

    /// Reads of the page 0, each the byte it gives.
    fn reads(cartridge: &mut Cartridge, offsets: &[u16]) -> Vec<u8> {
        let read = |&offset: &u16| {
            let byte = cartridge.read(0, offset);
            let answer = cartridge.looks_at(offset).then(|| cartridge.was_read(0, offset)).flatten();
            answer.unwrap_or(byte)
        };
        offsets.iter().map(read).collect()
    }

    #[test]
    fn a_group_is_there_at_a_time() {
        let mut cartridge = Cartridge::from_cro(&cro(), None).unwrap();
        let titles: Vec<_> = cartridge.groups().iter().map(|group| (group.number, &group.title[..])).collect();
        assert_eq!(titles, [(0, "First"), (3, "Group 3")]);
        assert_eq!(seen(&cartridge, 0..6), [1, 0, 2, 3, 4, 0], "a hole, then the next group, then nothing");
        assert!(cartridge.start_group(3));
        assert_eq!(seen(&cartridge, 0..4), [3, 4, 3, 4]);
        assert!(!cartridge.start_group(9) && !cartridge.start_group(1));
        assert_eq!(cartridge.group().unwrap().number, 3);
        assert_eq!(seen(&Cartridge::from_cro(&cro(), Some("3")).unwrap(), 0..2), [3, 4]);
        assert!(Cartridge::from_cro(&cro(), Some("9")).unwrap_err().contains("A set"));
        assert!(Cartridge::from_cro(&cro(), Some("7")).unwrap_err().contains("#3"));
        assert!(cartridge.is_whole());
    }

    #[test]
    fn a_program_changes_the_group() {
        let mut cartridge = Cartridge::from_cro(&cro(), None).unwrap();
        reads(&mut cartridge, &[0x133c, 0x25c4, 0x10, 3]);
        assert_eq!(seen(&cartridge, 0..2), [3, 4]);
        // the number of the group, then "done", then the memory again
        assert_eq!(reads(&mut cartridge, &[0x133c, 0x25c4, 0x11, 0, 0, 0]), [3, 3, 3, 3, 0, 3]);
        // a group there is not: nothing changes, and it is said
        reads(&mut cartridge, &[0x133c, 0x25c4, 0x10, 0x55]);
        assert_eq!(reads(&mut cartridge, &[0x133c, 0x25c4, 0x11, 0, 0]), [3, 3, 3, 3, 1]);
        // another read between, another order, another command: nothing
        for wrong in [&[0x133c, 0, 0x25c4, 0x10, 0][..], &[0x25c4, 0x133c, 0x10, 0], &[0x133c, 0x25c4, 0x12, 0]] {
            reads(&mut cartridge, wrong);
            assert_eq!(cartridge.group().unwrap().number, 3, "{wrong:x?}");
        }
        // the first key twice
        reads(&mut cartridge, &[0x133c, 0x133c, 0x25c4, 0x10, 0]);
        assert_eq!(cartridge.group().unwrap().number, 0);
        // a read of another page is one too
        reads(&mut cartridge, &[0x133c]);
        cartridge.was_read(2, 0x25c4);
        reads(&mut cartridge, &[0x25c4, 0x10, 3]);
        assert_eq!(cartridge.group().unwrap().number, 0);
        // the last bytes of the page 0 choose no slot
        assert!(!cartridge.looks_at(0x3ffe));
    }

    #[test]
    fn a_cro_of_one_group_answers_too() {
        let mut one = cro();
        one.groups.retain(|group| group.number == 3);
        let mut cartridge = Cartridge::from_cro(&one, None).unwrap();
        assert_eq!(
            reads(&mut cartridge, &[0x133c, 0x25c4, 0x11, 0, 0, 0]),
            [3, 3, 3, 3, 0, 3]
        );
        reads(&mut cartridge, &[0x133c, 0x25c4, 0x10, 0]);
        assert_eq!(
            reads(&mut cartridge, &[0x133c, 0x25c4, 0x11, 0, 0]),
            [3, 3, 3, 3, 1]
        );
        // the page 2 is the page 0 again by the mask, but not on the address pins
        for offset in [0x133c, 0x25c4, 0x11, 0] {
            assert_eq!(cartridge.was_read(2, offset), None);
        }
    }

    #[test]
    fn a_mask_keeps_a_part_of_a_page() {
        let mut file = cro();
        file.groups[2].mask = 0x5fff;
        file.groups[2].roms[1].data = (0..PAGE).map(|at| (at >> 12) as u8).collect();
        let cartridge = Cartridge::from_cro(&file, Some("3")).unwrap();
        let read =
            |page, at: u16| [0, 0x1000, 0x2000, 0x3000].map(|from| cartridge.read(page, from + at));
        assert_eq!(
            (read(0, 5), read(1, 5), read(3, 5)),
            ([3; 4], [0, 1, 0, 1], [0, 1, 0, 1])
        );
        assert!(cartridge.is_whole());
    }

    #[test]
    fn a_state_and_a_restart_put_the_port_back() {
        let mut cartridge = Cartridge::from_cro(&cro(), None).unwrap();
        reads(&mut cartridge, &[0x133c, 0x25c4, 0x10, 3, 0x133c, 0x25c4, 0x11, 0]);
        let position = cartridge.position();
        let mut other = Cartridge::from_cro(&cro(), None).unwrap();
        other.set_position(position);
        assert_eq!(reads(&mut other, &[0, 0]), [0, 3], "the second answer was still to come");
        reads(&mut other, &[0x133c, 0x25c4]);
        other.restart();
        assert_eq!((other.group().unwrap().number, seen(&other, 0..1)), (0, vec![1]));
        assert_eq!(reads(&mut other, &[0x10, 3]), [1, 1]);
        other.set_position(u32::MAX);
        assert_eq!(other.position(), 0, "of another cartridge");
    }
}
