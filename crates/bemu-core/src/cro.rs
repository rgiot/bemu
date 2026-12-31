//! A group of a CRO in the machine: a cartridge in its port, the ROMs of a set in their slots.

use bemu_base::model::CpcModel;
use bemu_base::roms::{
    self,
    cro::{Cro, Group, Rom, RomKind},
};
use bemu_chips::cartridge::{groups::models_of, Cartridge};
use std::collections::BTreeMap;

use crate::motherboard::Motherboard;

/// The groups of the CRO `cro`: the number of each, and what it is.
pub fn groups(cro: &Cro) -> Vec<(u32, String)> {
    cro.groups.iter().map(|group| (group.number, describe(group))).collect()
}

/// The groups to choose from in the file `name` (its `bytes`), each as what a `#` after the name tells
/// it by (`3`; `games.cro#3` in a zip) and what it is: none when it is not a CRO of several of them,
/// or when the name tells which already.
pub fn to_choose(name: &str, bytes: &[u8]) -> Vec<(String, String)> {
    let Ok((unpacked, image)) = bemu_chips::cartridge::unpacked(bytes, name, None) else { return Vec::new() };
    if !Cro::is_cro(&image) || roms::split_cro(name).1.is_some() {
        return Vec::new();
    }
    let groups = Cro::from_buffer(&image).map(|cro| groups(&cro)).unwrap_or_default();
    if groups.len() < 2 {
        return Vec::new();
    }
    let entry = unpacked.strip_prefix(name).and_then(|rest| rest.strip_prefix('#'));
    let before = entry.map_or(String::new(), |entry| format!("{entry}#"));
    groups.into_iter().map(|(number, what)| (format!("{before}{number}"), what)).collect()
}

/// What a group is, in a list.
fn describe(group: &Group) -> String {
    let what = match group.is_cartridge() {
        true => format!("cartridge, {}K", group.span() * 16),
        false => format!("ROMs: {}", group.roms.iter().map(roms::describe).collect::<Vec<_>>().join(", ")),
    };
    format!("{} ({what})", group.title())
}

/// The machine for a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    /// The one that is there, when it takes the group; else as [`Self::Best`].
    Kept,
    /// One the file says it is for: the one that is there, else the one that does the most.
    Best,
}

/// The ROMs of a set, by their rank in the group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Set {
    pub lower: Option<usize>,
    /// By slot: the first one of each.
    pub uppers: BTreeMap<u8, usize>,
    /// The ROM of its Multiface II, which this module leaves to the caller.
    pub multiface: Option<usize>,
}

impl Set {
    /// None for a cartridge.
    pub fn of(group: &Group) -> Option<Self> {
        if group.is_cartridge() {
            return None;
        }
        let rank = |is: &dyn Fn(&Rom) -> bool| group.roms.iter().position(is);
        // the lower ROM is the one the file says, else the firmware of a CPC among its upper ROMs
        // (`LD BC,&7F89`, where such a ROM has its type)
        let lower = rank(&|rom| rom.kind == Some(RomKind::Low))
            .or_else(|| rank(&|rom| rom.data.starts_with(&[0x01, 0x89, 0x7f])));
        let mut uppers = BTreeMap::new();
        for (rank, rom) in group.roms.iter().enumerate().filter(|(rank, _)| Some(*rank) != lower) {
            if let (Some(RomKind::High), Ok(slot)) = (rom.kind, u8::try_from(rom.logical.unwrap_or(0))) {
                uppers.entry(slot).or_insert(rank);
            }
        }
        Some(Self { lower, uppers, multiface: rank(&|rom| rom.kind == Some(RomKind::Multiface2)) })
    }

    /// Fit it. AMSDOS comes with its controller, for which it waits for ever.
    fn fit(&self, group: &Group, mb: &mut Motherboard) -> Result<(), String> {
        if let Some(rank) = self.lower {
            mb.set_lower_rom(Some(&group.roms[rank].data))?;
        }
        for (&slot, &rank) in &self.uppers {
            let data = &group.roms[rank].data;
            if slot == 7 && !mb.has_disc_interface() && same(roms::AMSDOS.get(), data) {
                mb.set_disc_interface(true);
            }
            mb.set_upper_rom(slot, Some(data))?;
        }
        Ok(())
    }
}

/// Whether the ROM `data` is the one `there`.
pub fn same(there: &[u8], data: &[u8]) -> bool {
    bemu_chips::memory::rom_image(data).is_ok_and(|rom| rom[..] == *there)
}

/// The model to change to for `group`: none when the one there is right.
fn model_for(group: &Group, set: Option<&Set>, there: CpcModel, machine: Machine) -> Option<CpcModel> {
    let firmware = set.is_some_and(|set| set.lower.is_some());
    // (a CPC+ has its firmware in its cartridge)
    let takes = |model: &CpcModel| if set.is_none() { model.is_plus() } else { !(firmware && model.is_plus()) };
    let mut meant = models_of(group.machines);
    meant.retain(takes);
    if takes(&there) && (machine == Machine::Kept || meant.is_empty() || meant.contains(&there)) {
        return None;
    }
    let usual = if set.is_none() { CpcModel::Cpc6128Plus } else { CpcModel::Cpc6128 };
    Some(meant.first().copied().unwrap_or(usual))
}

/// The group `chosen` (`3`; none: the first) of `cro` in the machine, which restarts, of another
/// model if it does not take it. What is there now, and what it is made of when it is a set.
pub fn put(
    mb: &mut Motherboard,
    cro: &Cro,
    chosen: Option<&str>,
    machine: Machine,
) -> Result<(String, Option<Set>), String> {
    let group = roms::chosen_group(cro, chosen)?;
    let set = Set::of(group);
    let model = model_for(group, set.as_ref(), mb.model(), machine);
    let cartridge = match &set {
        None => Some(Cartridge::from_cro(cro, chosen)?),
        Some(Set { lower: None, uppers, multiface: None }) if uppers.is_empty() => {
            return Err(format!("{}: no ROM a CPC takes", group.title()));
        }
        Some(_) => None,
    };
    // (a ROM that is none is refused before anything changes)
    for rom in group.roms.iter().filter(|_| set.is_some()) {
        bemu_chips::memory::rom_image(&rom.data).map_err(|error| format!("{}: {error}", rom.name))?;
    }
    if let Some(model) = model {
        mb.change_model(model);
    }
    let what = match &set {
        None => {
            mb.insert_cartridge(cartridge);
            "cartridge".to_owned()
        }
        Some(set) => {
            set.fit(group, mb)?;
            let lower = set.lower.map(|_| "the lower ROM".to_owned());
            let uppers = set.uppers.keys().map(|slot| format!("upper ROM {slot}"));
            lower.into_iter().chain(uppers).collect::<Vec<_>>().join(", ")
        }
    };
    mb.restart();
    let model = model.map(|model| format!(". The machine is a {} now", model.name()));
    Ok((format!("{}: {what}{}", group.title(), model.unwrap_or_default()), set))
}
