//! For who plays: the pokes, the states kept, the inputs recorded, the autofire, the keys chosen:
//! what each command does ([`run`]), then when it is available ([`state`]).

use super::*;
use crate::input_log::InputLog;
use crate::pokes::{from_pok, to_pok, Poke};

pub(crate) const POKES: &[&str] = &["pok", "txt"];
pub(crate) const INPUTS: &[&str] = &["rec"];

/// The poke of the number `command` is given, from 1.
fn poke_number(arg: &Arg, target: &dyn CommandTarget) -> Result<usize, CommandError> {
    let count = target.settings().map_or(0, |settings| settings.pokes.len());
    let number = arg.number()?;
    usize::try_from(number - 1)
        .ok()
        .filter(|index| *index < count)
        .ok_or_else(|| CommandError::Invalid(format!("{number}: no such poke")))
}

/// Hold the poke `index` or put back what was there; taken off the list when `remove`.
fn change(target: &mut dyn CommandTarget, index: usize, held: bool, remove: bool) -> Result<(), CommandError> {
    let mut poke = settings(target)?.pokes[index].clone();
    poke.hold(held, target.motherboard_mut());
    let pokes = &mut settings(target)?.pokes;
    if remove {
        pokes.remove(index);
    } else {
        pokes[index] = poke;
    }
    Ok(())
}

fn states_folder() -> Result<PathBuf, CommandError> {
    crate::states::folder().ok_or(CommandError::Unsupported)
}

fn lock(settings: &super::super::HostSettings) -> std::sync::MutexGuard<'_, InputLog> {
    settings.inputs.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// `HOST=CPC`, by the keys' names; `None` for `HOST=default`.
fn choice(text: &str) -> Result<(bemu_core::input::HostKey, Option<bemu_input::keyboard::CpcKey>), CommandError> {
    let wrong = |what: &str| CommandError::Invalid(format!("{what}: no such key (Q=Joy0Up)"));
    let (host, cpc) = text.split_once('=').ok_or_else(|| wrong(text))?;
    let same = |name: String, wanted: &str| name.eq_ignore_ascii_case(wanted.trim());
    let host_key = bemu_core::input::mapped_host_keys()
        .into_iter()
        .find(|key| same(format!("{key:?}"), host))
        .ok_or_else(|| wrong(host))?;
    if cpc.trim() == "default" {
        return Ok((host_key, None));
    }
    let cpc_key = bemu_input::keyboard::all_keys()
        .iter()
        .find(|key| same(format!("{key:?}"), cpc))
        .ok_or_else(|| wrong(cpc))?;
    Ok((host_key, Some(*cpc_key)))
}

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        id!("poke-add") => {
            let arg = arg!(command, "Poke: ADDRESS VALUE [NAME] (0x4000 9 Lives)", ArgKind::Text);
            let mut poke = Poke::parse(&arg.text()).map_err(CommandError::Invalid)?;
            if crate::pokes::read(target.motherboard(), poke.bytes[0].0).is_none() {
                return Err(CommandError::Invalid("no RAM there on this machine".into()));
            }
            poke.hold(true, target.motherboard_mut());
            let name = poke.name.clone();
            settings(target)?.pokes.push(poke);
            said(format!("{name}: held"))
        }
        id!("poke-toggle") | id!("poke-remove") => {
            let arg = arg!(command, "Number of the poke", ArgKind::Number { min: 1, max: 999, default: 1 });
            let index = poke_number(&arg, target)?;
            let held = target.settings().is_some_and(|settings| settings.pokes[index].held);
            let remove = id == id!("poke-remove");
            change(target, index, !held && !remove, remove)?;
            done()
        }
        id!("poke-game-hold") | id!("poke-game-once") => {
            let arg = arg!(
                command,
                "Poke of a game: [GAME >] POKE [= VALUE]",
                ArgKind::Text
            );
            let games = settings(target)?.poke_games.clone();
            let mut poke = games
                .poke(&arg.text(), target.motherboard())
                .map_err(CommandError::Invalid)?;
            let name = poke.name.clone();
            if id == id!("poke-game-once") {
                poke.write(target.motherboard_mut());
                return said(format!("{name}: written"));
            }
            // (held again, with another value perhaps: in the place of the first)
            if let Some(index) = settings(target)?
                .pokes
                .iter()
                .position(|held| held.name == name)
            {
                change(target, index, false, true)?;
            }
            poke.hold(true, target.motherboard_mut());
            settings(target)?.pokes.push(poke);
            said(format!("{name}: held"))
        }
        #[cfg(feature = "poke-games")]
        id!("poke-games-download") => {
            #[cfg(target_arch = "wasm32")]
            return Err(CommandError::Unsupported);
            #[cfg(not(target_arch = "wasm32"))]
            {
                let games = crate::poke_games::update().map_err(failed)?;
                let count = games.len();
                settings(target)?.poke_games = crate::poke_games::PokeGames::new(games);
                said(format!(
                    "WinAPE's pokes: {count} games, in the Pokes window"
                ))
            }
        }
        id!("pokes-clear") => {
            while let Some(last) = settings(target)?.pokes.len().checked_sub(1) {
                change(target, last, false, true)?;
            }
            done()
        }
        id!("pokes-load") => {
            let arg = arg!(command, "Load a .pok file", ArgKind::OpenFile(POKES));
            let (name, bytes) = arg.bytes()?;
            if crate::poke_games::is_database(&bytes) {
                let games = crate::poke_games::parse(&bytes)
                    .map_err(|e| CommandError::Invalid(format!("{name}: {e}")))?;
                let count = games.len();
                settings(target)?.poke_games = crate::poke_games::PokeGames::new(games);
                return said(format!("{name}: {count} games, in the Pokes window"));
            }
            let text = String::from_utf8_lossy(&bytes);
            let pokes = from_pok(&text).map_err(|e| CommandError::Invalid(format!("{name}: {e}")))?;
            let count = pokes.len();
            settings(target)?.pokes.extend(pokes);
            said(format!("{name}: {count} poke(s), to be checked in the Pokes window"))
        }
        id!("pokes-save") => {
            let arg = arg!(command, "Save the pokes", ArgKind::SaveFile(POKES, "bemu.pok"));
            let text = to_pok(&settings(target)?.pokes);
            save(target, &arg, "bemu.pok", text.into_bytes())
        }
        id!("state-keep") => {
            let arg = arg!(command, "Name of the state", ArgKind::Text);
            let folder = states_folder()?;
            let sna = bemu_snapshot::snapshot::save_sna_bytes_version(target.motherboard(), 3).map_err(failed)?;
            let file = crate::states::keep(&folder, &arg.text(), &sna).map_err(failed)?;
            // a host without a window has no picture
            let _ = target.request(HostRequest::Screenshot(Some(file.with_extension("png"))));
            said(format!("{} kept", file.file_stem().unwrap_or_default().to_string_lossy()))
        }
        id!("state-delete") => {
            let arg = arg!(command, "Name of the state to delete", ArgKind::Text);
            crate::states::delete(&states_folder()?, &arg.text()).map_err(failed)?;
            said(format!("{} deleted", arg.text().trim()))
        }
        id!("input-record-start") => {
            let arg = if target.has_file_system() {
                arg!(command, "Record the inputs", ArgKind::SaveFile(INPUTS, "bemu.rec"))
            } else {
                Arg::Text("bemu.rec".into())
            };
            settings(target)?;
            let log = InputLog::record(target.motherboard_mut(), arg).map_err(failed)?;
            *lock(settings(target)?) = log;
            said("Recording the keyboard and the joysticks")
        }
        id!("input-record-stop") => {
            let inputs = settings(target)?.inputs.clone();
            let stopped = inputs.lock().unwrap_or_else(|broken| broken.into_inner()).stop(target.motherboard());
            let (arg, file) = stopped.ok_or_else(|| CommandError::Unavailable("nothing is recorded".into()))?;
            save(target, &arg, "bemu.rec", file)
        }
        id!("input-replay") => {
            let arg = arg!(command, "Replay inputs", ArgKind::OpenFile(INPUTS));
            let (name, bytes) = arg.bytes()?;
            settings(target)?;
            let log = InputLog::replay(target.motherboard_mut(), &bytes).map_err(|e| failed(format!("{name}: {e}")))?;
            *lock(settings(target)?) = log;
            said(format!("{name}: replayed"))
        }
        id!("input-replay-stop") => {
            *lock(settings(target)?) = InputLog::Idle;
            target.motherboard_mut().keyboard_mut().release_all();
            done()
        }
        id!("joystick-1-autofire-toggle") | id!("joystick-2-autofire-toggle") => {
            let on = &mut settings(target)?.autofire[usize::from(id == id!("joystick-2-autofire-toggle"))];
            *on = !*on;
            done()
        }
        id!("joystick-autofire-set-rate") => {
            let default = target.settings().map_or(3, |settings| settings.autofire_frames).into();
            let arg = arg!(command, "Frames down, then up", ArgKind::Number { min: 1, max: 25, default });
            settings(target)?.autofire_frames = arg.number()?.clamp(1, 25) as u8;
            done()
        }
        id!("keyboard-key-choose") => {
            let arg = arg!(command, "HOST KEY=CPC KEY (Q=Joy0Up, Q=default)", ArgKind::Text);
            let (host, cpc) = choice(&arg.text())?;
            let chosen = &mut settings(target)?.chosen_keys;
            chosen.retain(|(key, _)| *key != host);
            if let Some(cpc) = cpc {
                chosen.push((host, cpc));
            }
            done()
        }
        id!("keyboard-keys-reset") => {
            settings(target)?.chosen_keys.clear();
            done()
        }
        _ => Err(elsewhere()),
    }
}

/// How the command `id` shows now, if it is one of this area's.
pub(super) fn state(id: Id, cx: &StateCx) -> Option<CommandState> {
    let StateCx { target, settings, has_settings, .. } = *cx;
    let needs_settings = CommandState::enabled(has_settings);
    let has_pokes = settings.is_some_and(|settings| !settings.pokes.is_empty());
    let files = target.has_file_system();
    let log = |is: fn(&InputLog) -> bool| settings.is_some_and(|settings| is(&lock(settings)));
    Some(match id {
        id!("poke-add") | id!("pokes-load") | id!("poke-game-hold") | id!("poke-game-once") => {
            needs_settings
        }
        #[cfg(feature = "poke-games")]
        id!("poke-games-download") => {
            CommandState::enabled(has_settings && !cfg!(target_arch = "wasm32"))
        }
        id!("poke-toggle") | id!("poke-remove") | id!("pokes-clear") | id!("pokes-save") => {
            CommandState::enabled(has_pokes)
        }
        id!("state-keep") | id!("state-delete") => CommandState::enabled(files),
        id!("input-record-start") => CommandState {
            enabled: settings.is_some() && !log(InputLog::is_replaying),
            checked: log(InputLog::is_recording),
        },
        id!("input-record-stop") => CommandState::enabled(log(InputLog::is_recording)),
        id!("input-replay") => CommandState::enabled(settings.is_some() && !log(InputLog::is_recording)),
        id!("input-replay-stop") => CommandState::enabled(log(InputLog::is_replaying)),
        id!("joystick-1-autofire-toggle") => cx.toggle(settings.is_some_and(|settings| settings.autofire[0])),
        id!("joystick-2-autofire-toggle") => cx.toggle(settings.is_some_and(|settings| settings.autofire[1])),
        id!("joystick-autofire-set-rate") | id!("keyboard-key-choose") => needs_settings,
        id!("keyboard-keys-reset") => {
            CommandState::enabled(settings.is_some_and(|settings| !settings.chosen_keys.is_empty()))
        }
        _ => return None,
    })
}
