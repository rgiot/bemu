//! A CRO: a file of several cartridges and sets of ROMs, its groups. One is put in the machine: a
//! cartridge in its port, the ROMs of a set in their slots. The one to put is asked when nothing
//! tells it (`file.cro#3` does), and the others stay in File > CRO group.

use std::sync::Arc;

use super::*;
use bemu_base::roms::{self, cro::Cro};
use bemu_chips::cartridge::Cartridge;
pub(super) use bemu_core::cro::Machine;
use bemu_core::cro::{self, Set};

/// The CRO opened last.
#[derive(Clone)]
pub struct CroHold {
    /// Its name; `on_disk`, its path (`archive.zip#game.cro` in an archive).
    pub name: String,
    pub on_disk: bool,
    pub cro: Arc<Cro>,
    /// The number of the group put in the machine.
    pub current: Option<u32>,
}

impl std::fmt::Debug for CroHold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // not its ROMs
        let Self { name, on_disk, cro, current } = self;
        write!(f, "CroHold({name}, on_disk: {on_disk}, {} groups, {current:?})", cro.groups.len())
    }
}

impl CroHold {
    /// Its groups: the number, what it is, whether it is the one in the machine.
    pub fn groups(&self, mb: &Mb) -> Vec<(String, String, bool)> {
        // (a program changes the group of its cartridge by itself)
        let playing = mb.cartridge().and_then(Cartridge::group).map(|group| group.number);
        let current = self.current.map(|current| match self.cro.group(current) {
            Some(group) if group.is_cartridge() => playing.unwrap_or(current),
            _ => current,
        });
        let groups = cro::groups(&self.cro).into_iter();
        groups.map(|(number, what)| (number.to_string(), what, current == Some(number))).collect()
    }
}

pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    match command.id {
        id!("cro-group") => {
            let hold = target.settings().and_then(|settings| settings.media.cro.clone());
            let hold = hold.ok_or_else(|| failed("no CRO opened"))?;
            let Some(arg) = &command.arg else { return ask_group(target, &hold) };
            let number = roms::chosen_group(&hold.cro, Some(&arg.text())).map_err(failed)?.number;
            put(target, &hold, number, Machine::Best)
        }
        _ => Err(elsewhere()),
    }
}

pub(super) fn state(id: Id, cx: &StateCx) -> Option<CommandState> {
    Some(match id {
        id!("cro-group") => {
            let hold = cx.settings.and_then(|settings| settings.media.cro.as_ref());
            CommandState::enabled(hold.is_some_and(|hold| hold.cro.groups.len() > 1))
        }
        _ => return None,
    })
}

/// The groups of the CRO `data` that are cartridges: each as `name#3`, and what it is.
#[cfg(feature = "ext-play2cpc")]
pub(super) fn cartridges(name: &str, data: &[u8]) -> Vec<(String, String)> {
    let mut cro = Cro::from_buffer(data).unwrap_or_default();
    cro.groups.retain(|group| group.is_cartridge());
    cro::groups(&cro).into_iter().map(|(number, what)| (format!("{name}#{number}"), what)).collect()
}

fn ask_group(target: &dyn CommandTarget, hold: &CroHold) -> CommandResult {
    let groups = hold.groups(target.motherboard()).into_iter().map(|(number, what, _)| (number, what)).collect();
    ask(id!("cro-group"), "The group of the CRO to put in the machine", ArgKind::Pick(groups))
}

/// Open the CRO `name` (its `bytes`): put its group there, `chosen`, its only one, or the one that
/// is answered. `on_disk`: `name` is where the file is.
pub(super) fn open(
    target: &mut dyn CommandTarget,
    name: &str,
    bytes: &[u8],
    chosen: Option<&str>,
    on_disk: bool,
    machine: Machine,
) -> CommandResult {
    let wrong = |error: String| failed(format!("{name}: {error}"));
    let cro = Cro::from_buffer(bytes).map_err(wrong)?;
    let number = match (chosen, &cro.groups[..]) {
        (None, []) => return Err(wrong("no group in it".to_owned())),
        (None, [only]) => Some(only.number),
        (None, _) => None,
        _ => Some(roms::chosen_group(&cro, chosen).map_err(wrong)?.number),
    };
    let hold = CroHold { name: name.to_owned(), on_disk, cro: Arc::new(cro), current: None };
    match (number, target.settings_mut()) {
        (Some(number), _) => put(target, &hold, number, machine),
        (None, None) => Err(wrong(format!("which of its groups? There are:\n{}", roms::groups(&hold.cro)))),
        (None, Some(settings)) => {
            // (the ROMs of the one before stay: they are the machine's now)
            settings.media.cro = Some(hold.clone());
            ask_group(target, &hold)
        }
    }
}

/// The group `number` of `hold` in the machine, which restarts.
fn put(target: &mut dyn CommandTarget, hold: &CroHold, number: u32, machine: Machine) -> CommandResult {
    let before = target.settings().and_then(|settings| settings.media.cro.clone());
    let chosen = number.to_string();
    let (mut told, set) = cro::put(target.motherboard_mut(), &hold.cro, Some(&chosen), machine).map_err(failed)?;
    if let Some(before) = &before {
        take_out(target, before, set.as_ref());
    }
    let named = |rank: usize| format!("{}#{number}:{rank}", hold.name);
    let kept = hold.on_disk && target.has_file_system();
    match &set {
        None => {
            let name = match hold.cro.groups.len() {
                1 => hold.name.clone(),
                _ => format!("{}#{number}", hold.name),
            };
            if let Some(settings) = target.settings_mut() {
                settings.media.cartridge_inserted(&name, kept);
            }
        }
        Some(set) => {
            // the ROMs are kept with the session by their names
            let name = |target: &dyn CommandTarget, rank| kept.then(|| rom_name(target, &named(rank)));
            if let Some(rank) = set.lower {
                let name = name(target, rank);
                note_lower_rom(target, name);
            }
            for (&slot, &rank) in &set.uppers {
                let name = name(target, rank);
                note_rom(target, slot, name);
            }
        }
    }
    if let (Some(rank), Some(group)) = (set.and_then(|set| set.multiface), hold.cro.group(number)) {
        // (what follows the `#` tells nothing of the bytes given)
        let arg = match kept {
            true => Arg::Path(rom_name(target, &named(rank)).into()),
            false => Arg::Bytes { name: group.roms[rank].name.clone(), data: group.roms[rank].data.clone() },
        };
        told += &match execute(Command::with_arg(id!("multiface-select-rom"), arg)?, target) {
            Ok(_) => ", the Multiface II".to_owned(),
            Err(error) => format!(", no Multiface II ({error})"),
        };
    }
    if let Some(settings) = target.settings_mut() {
        settings.media.cro = Some(CroHold { current: Some(number), ..hold.clone() });
    }
    said(told)
}

/// The ROMs of the set of `before` that is there, out: `now` is in its place, in the slots it has.
fn take_out(target: &mut dyn CommandTarget, before: &CroHold, now: Option<&Set>) {
    let Some(group) = before.current.and_then(|current| before.cro.group(current)) else { return };
    let Some(set) = Set::of(group) else { return };
    let nothing = Set::default();
    let now = now.unwrap_or(&nothing);
    for (slot, rank) in set.uppers.into_iter().filter(|(slot, _)| !now.uppers.contains_key(slot)) {
        let there = target.motherboard().upper_rom(slot);
        if there.is_some_and(|there| cro::same(there, &group.roms[rank].data)) {
            // (emptying a slot is never refused)
            let _ = target.motherboard_mut().set_upper_rom(slot, None);
            note_rom(target, slot, None);
        }
    }
    let there = target.motherboard().lower_rom();
    let lower = set.lower.filter(|_| now.lower.is_none());
    if lower.is_some_and(|rank| there.is_some_and(|there| cro::same(there, &group.roms[rank].data))) {
        // (there is one: not a CPC+)
        let _ = target.motherboard_mut().set_lower_rom(None);
        note_lower_rom(target, None);
    }
}

/// The ROM `file` names. `Err` is the answer of the command `id`: the question, when it is a CRO of
/// several ROMs (`before` is what its answer has before the ROM's name), else an error.
pub(super) fn rom_or_question(id: Id, before: &str, file: &str) -> Result<Vec<u8>, CommandResult> {
    let (path, chosen) = roms::split_cro(file);
    if chosen.is_none() && roms::is_cro(path) {
        let known = roms::load_cro(path).map(|cro| roms::roms_of(path, &cro)).unwrap_or_default();
        if known.len() > 1 {
            let known = known.into_iter().map(|(spec, what)| (format!("{before}{spec}"), what)).collect();
            return Err(ask(id, "The ROM of the CRO", ArgKind::Pick(known)));
        }
    }
    roms::load_rom(file).map_err(|error| Err(failed(error)))
}

/// The ROM of `arg`, a file with its name, as [`rom_or_question`] gives it.
pub(super) fn rom_file(id: Id, arg: &Arg) -> Result<(String, Vec<u8>), CommandResult> {
    match arg {
        Arg::Bytes { name, data } => {
            let rom = roms::rom_of(name, data.clone()).map_err(|error| Err(failed(error)))?;
            Ok((name.clone(), rom))
        }
        _ => {
            let file = arg.path().map_err(Err)?.display().to_string();
            rom_or_question(id, "", &file).map(|rom| (file, rom))
        }
    }
}
