//! The machine: resets, Gate Array, language, ROMs, keyboard and joysticks: what each command does
//! ([`run`]), then when it is available ([`state`]).

use super::*;

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        "machine-ga-40007" | "machine-ga-40010" => {
            target
                .motherboard_mut()
                .set_gate_array_type(if id == "machine-ga-40007" {
                    GateArrayType::Ga40007_8
                } else {
                    GateArrayType::Ga40010
                })
                .map_err(CommandError::Unavailable)?;
            done()
        }
        "machine-language-en" | "machine-language-fr" | "machine-language-es" | "machine-language-dk" => {
            let layout = KeyboardLayout::from_id(&id["machine-language-".len()..]).unwrap_or_default();
            let mb = target.motherboard_mut();
            mb.set_keyboard_layout(layout)
                .map_err(CommandError::Unavailable)?;
            mb.restart();
            done()
        }
        "machine-disc-interface-default"
        | "machine-disc-interface-ddi1"
        | "machine-disc-interface-none" => {
            let mb = target.motherboard_mut();
            let fitted = match id {
                "machine-disc-interface-default" => mb.model().has_disc_interface(),
                "machine-disc-interface-ddi1" => true,
                _ => false,
            };
            mb.set_disc_interface(fitted);
            said("disc interface changed: reset for AMSDOS to start")
        }
        "rom-load" => {
            let arg = arg!(
                command,
                "Upper ROM: SLOT=FILE (7=amsdos.rom, 5=inner://rulezcharge)",
                ArgKind::Text
            );
            // the file chosen for the slot asked (`5=`, below)
            let asked = target.settings_mut().and_then(|settings| settings.rom_slot.take());
            let text = arg.text();
            let names_its_slot = text.split_once('=').is_some_and(|(slot, _)| slot.trim().parse::<u8>().is_ok());
            let text = match asked.filter(|_| !names_its_slot) {
                Some(slot) => format!("{slot}={text}"),
                None => text,
            };
            let (slot, file) = text
                .split_once('=')
                .ok_or_else(|| CommandError::Invalid("SLOT=FILE".into()))?;
            let slot: u8 = slot
                .trim()
                .parse()
                .map_err(|_| CommandError::Invalid(format!("{slot}: a slot from 0 to 255")))?;
            if file.trim().is_empty() {
                settings(target)?.rom_slot = Some(slot);
                return ask(command.id, "ROM file", ArgKind::OpenFile(&["rom", "bin"]));
            }
            // a ROM given as bytes (a page, a CSL script's `rom_config` there), else a file or an
            // embedded ROM
            let rom = match &arg {
                Arg::Bytes { data, .. } => data.clone(),
                _ => bemu_base::roms::load_rom(file.trim()).map_err(failed)?,
            };
            target
                .motherboard_mut()
                .set_upper_rom(slot, Some(&rom))
                .map_err(failed)?;
            // a ROM given by name is kept with the session
            let name = match &arg {
                Arg::Bytes { .. } => None,
                _ => Some(rom_name(target, file.trim())),
            };
            note_rom(target, slot, name);
            said(format!("{}: upper ROM {slot}", file.trim()))
        }
        "rom-remove" => {
            let arg = arg!(
                command,
                "Empty the upper ROM slot",
                ArgKind::Number {
                    min: 0,
                    max: 255,
                    default: 0
                }
            );
            let slot = u8::try_from(arg.number()?)
                .map_err(|_| CommandError::Invalid("a slot from 0 to 255".into()))?;
            target
                .motherboard_mut()
                .set_upper_rom(slot, None)
                .map_err(failed)?;
            note_rom(target, slot, None);
            done()
        }
        "rom-list" => host(
            target,
            HostRequest::ShowText {
                title: "Embedded ROMs".into(),
                text: bemu_base::roms::listing(),
            },
        ),
        "keyboard-mapping-symbolic" | "keyboard-mapping-positional" | "keyboard-mapping-toggle" => {
            let settings = settings(target)?;
            settings.keyboard = match id {
                "keyboard-mapping-symbolic" => KeyboardMapping::Symbolic,
                "keyboard-mapping-positional" => KeyboardMapping::Positional,
                _ => settings.keyboard.other(),
            };
            said(format!("keyboard: {}", settings.keyboard.name()))
        }
        "joystick-1-none"
        | "joystick-1-host"
        | "joystick-1-simulated"
        | "joystick-2-none"
        | "joystick-2-host"
        | "joystick-2-simulated" => {
            let settings = settings(target)?;
            let (slot, value) = match id {
                "joystick-1-none" => (&mut settings.joystick_1, JoystickSource::None),
                "joystick-1-host" => (&mut settings.joystick_1, JoystickSource::Host),
                "joystick-1-simulated" => (&mut settings.joystick_1, JoystickSource::Simulated),
                "joystick-2-none" => (&mut settings.joystick_2, JoystickSource::None),
                "joystick-2-host" => (&mut settings.joystick_2, JoystickSource::Host),
                _ => (&mut settings.joystick_2, JoystickSource::Simulated),
            };
            *slot = value;
            if value == JoystickSource::Simulated {
                target.request(HostRequest::Open(View::Joystick)).ok();
            }
            said(format!(
                "joystick {}: {}",
                id.trim_start_matches("joystick-"),
                value.name()
            ))
        }
        "joystick-simulated-window" => host(target, HostRequest::Open(View::Joystick)),
        "keyboard-write" => {
            let arg = arg!(
                command,
                "Keyboard matrix: 10 rows, hexadecimal (FF: no key down)",
                ArgKind::Text
            );
            let text = arg.text();
            let rows = text
                .split([' ', ','])
                .filter(|word| !word.is_empty())
                .map(|word| {
                    u8::from_str_radix(word.trim_start_matches(['&', '#', '$']), 16)
                        .map_err(|_| CommandError::Invalid(format!("{word}: a hexadecimal byte")))
                })
                .collect::<Result<Vec<u8>, _>>()?;
            let lines: [u8; 10] = rows
                .try_into()
                .map_err(|_| CommandError::Invalid("10 rows".into()))?;
            target.motherboard_mut().keyboard_mut().set_lines(lines);
            done()
        }
        "joystick-write" => {
            let arg = arg!(
                command,
                "Joystick: 0 or 1, then any of up down left right fire1 fire2 fire3",
                ArgKind::Text
            );
            let text = arg.text();
            let mut words = text.split([' ', ',']).filter(|word| !word.is_empty());
            let line = match words.next() {
                Some("0") => 9,
                Some("1") => 6,
                _ => return Err(CommandError::Invalid("the joystick: 0 or 1".into())),
            };
            let mut state = bemu_input::joystick::JoystickState::default();
            for word in words {
                match word.to_ascii_lowercase().as_str() {
                    "up" => state.y = -1,
                    "down" => state.y = 1,
                    "left" => state.x = -1,
                    "right" => state.x = 1,
                    "fire1" => state.fire[0] = true,
                    "fire2" => state.fire[1] = true,
                    "fire3" => state.fire[2] = true,
                    _ => {
                        return Err(CommandError::Invalid(format!(
                            "{word}: up, down, left, right, fire1, fire2 or fire3"
                        )));
                    }
                }
            }
            state.apply_to_matrix(target.motherboard_mut().keyboard_mut(), line);
            done()
        }
        _ => Err(elsewhere()),
    }
}

/// How `id` shows, if it is one of this area's.
#[allow(unused_variables)]
pub(super) fn state(id: &str, cx: &StateCx) -> Option<CommandState> {
    let StateCx {
        target,
        mb,
        settings,
        has_settings,
        debugger,
        ..
    } = *cx;
    let toggle = |on: bool| cx.toggle(on);
    let needs_settings = CommandState::enabled(has_settings);
    Some(match id {
        // no 664 board takes a 40007/40008 (see `bemu_chips::video::mounts`)
        "machine-ga-40007" => CommandState {
            enabled: mb.model() != CpcModel::Cpc664,
            checked: mb.gate_array_type() == GateArrayType::Ga40007_8,
        },
        "machine-ga-40010" => {
            CommandState::checked(mb.gate_array_type() == GateArrayType::Ga40010)
        }
        "machine-language-en" | "machine-language-fr" | "machine-language-es" | "machine-language-dk" => {
            let layout = KeyboardLayout::from_id(&id["machine-language-".len()..]).unwrap_or_default();
            CommandState {
                enabled: layout.fits(mb.model()),
                checked: mb.keyboard_layout() == layout,
            }
        }
        "machine-disc-interface-default" => {
            CommandState::checked(mb.has_disc_interface() == mb.model().has_disc_interface())
        }
        "machine-disc-interface-ddi1" => CommandState {
            enabled: mb.model() == CpcModel::Cpc464,
            checked: mb.model() == CpcModel::Cpc464 && mb.has_disc_interface(),
        },
        "machine-disc-interface-none" => {
            CommandState::checked(!mb.has_disc_interface() && mb.model().has_disc_interface())
        }
        "rom-load" | "rom-remove" => CommandState::enabled(true),
        "rom-list" => host_can(
            target,
            HostRequest::ShowText {
                title: String::new(),
                text: String::new(),
            },
        ),
        "keyboard-mapping-symbolic" => {
            toggle(settings.is_some_and(|s| s.keyboard == KeyboardMapping::Symbolic))
        }
        "keyboard-mapping-positional" => {
            toggle(settings.is_some_and(|s| s.keyboard == KeyboardMapping::Positional))
        }
        "keyboard-mapping-toggle" => needs_settings,
        "joystick-1-none" | "joystick-1-host" | "joystick-1-simulated" => {
            let source = id.strip_prefix("joystick-1-").unwrap();
            CommandState::checked(
                settings.is_some_and(|s| s.joystick_1 == source.parse().unwrap_or_default()),
            )
        }
        "joystick-2-none" | "joystick-2-host" | "joystick-2-simulated" => {
            let source = id.strip_prefix("joystick-2-").unwrap();
            CommandState::checked(
                settings.is_some_and(|s| s.joystick_2 == source.parse().unwrap_or_default()),
            )
        }
        "joystick-simulated-window" => CommandState::enabled(true),
        "keyboard-write" => CommandState::enabled(true),
        "joystick-write" => CommandState::enabled(true),
        "keyboard-view" => CommandState::enabled(true),
        _ => return None,
    })
}
