//! The machine: resets, Gate Array, language, ROMs, keyboard and joysticks: what each command does
//! ([`run`]), then when it is available ([`state`]).

use super::*;

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        id!("machine-ga-40007") | id!("machine-ga-40010") => {
            target
                .motherboard_mut()
                .set_gate_array_type(if id == id!("machine-ga-40007") {
                    GateArrayType::Ga40007_8
                } else {
                    GateArrayType::Ga40010
                })
                .map_err(CommandError::Unavailable)?;
            done()
        }
        id!("machine-language-en") | id!("machine-language-fr") | id!("machine-language-es") | id!("machine-language-dk") => {
            let layout = KeyboardLayout::from_id(&id.as_str()["machine-language-".len()..]).unwrap_or_default();
            let mb = target.motherboard_mut();
            mb.set_keyboard_layout(layout)
                .map_err(CommandError::Unavailable)?;
            mb.restart();
            done()
        }
        id!("machine-disc-interface-default")
        | id!("machine-disc-interface-ddi1")
        | id!("machine-disc-interface-none") => {
            let mb = target.motherboard_mut();
            let fitted = match id {
                id!("machine-disc-interface-default") => mb.model().has_disc_interface(),
                id!("machine-disc-interface-ddi1") => true,
                _ => false,
            };
            mb.set_disc_interface(fitted);
            said("disc interface changed: reset for AMSDOS to start")
        }
        id!("rom-load") => {
            let arg = arg!(
                command,
                "Upper ROM: SLOT=FILE (7=amsdos.rom, 5=inner://rulezcharge)",
                ArgKind::Text
            );
            // the file chosen for the slot asked (`5=`, below)
            let asked = target.settings_mut().and_then(|settings| settings.rom_slot.take());
            let text = arg.text();
            // a CRO without a slot: one of its sets, each ROM where it says
            if asked.is_none() && !text.contains('=') && bemu_base::roms::is_cro(&text) {
                return execute(Command::with_arg(id!("file-open"), arg)?, target);
            }
            let names_its_slot = text.split_once('=').is_some_and(|(slot, _)| bemu_base::numbers::parse(slot).is_some());
            let text = match asked.filter(|_| !names_its_slot) {
                Some(slot) => format!("{slot}={text}"),
                None => text,
            };
            let (slot, file) = text
                .split_once('=')
                .ok_or_else(|| CommandError::Invalid("SLOT=FILE".into()))?;
            let slot = bemu_base::numbers::parse(slot)
                .and_then(|number| u8::try_from(number).ok())
                .ok_or_else(|| CommandError::Invalid(format!("{slot}: a slot from 0 to 255")))?;
            if file.trim().is_empty() {
                settings(target)?.rom_slot = Some(slot);
                return ask(command.id, "ROM file", ArgKind::OpenFile(ROMS));
            }
            // a ROM given as bytes (a page, a CSL script's `rom_config` there), else a file or an
            // embedded ROM
            let rom = match &arg {
                Arg::Bytes { data, .. } => bemu_base::roms::rom_of(file.trim(), data.clone()).map_err(failed)?,
                _ => match cro::rom_or_question(id, &format!("{slot}="), file.trim()) {
                    Ok(rom) => rom,
                    Err(answer) => return answer,
                },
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
        id!("rom-remove") => {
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
        id!("rom-lower-load") => {
            let arg = arg!(command, "The lower ROM (16K, or 32K with the BASIC)", ArgKind::OpenFile(ROMS));
            let (file, rom) = match cro::rom_file(id, &arg) {
                Ok(rom) => rom,
                Err(answer) => return answer,
            };
            // (the firmware and its BASIC are often one file)
            let (lower, basic) = rom.split_at(if rom.len() == 0x8000 { 0x4000 } else { rom.len() });
            let mb = target.motherboard_mut();
            mb.set_lower_rom(Some(lower)).map_err(failed)?;
            if !basic.is_empty() {
                mb.set_upper_rom(0, Some(basic)).map_err(failed)?;
                note_rom(target, 0, None);
            }
            target.motherboard_mut().restart();
            let name = (!matches!(arg, Arg::Bytes { .. })).then(|| rom_name(target, &file));
            note_lower_rom(target, name);
            said(format!("{file}: the lower ROM"))
        }
        id!("rom-lower-remove") => {
            let mb = target.motherboard_mut();
            mb.set_lower_rom(None).map_err(failed)?;
            mb.restart();
            note_lower_rom(target, None);
            done()
        }
        id!("rom-list") => host(
            target,
            HostRequest::ShowText {
                title: "Embedded ROMs".into(),
                text: bemu_base::roms::listing(),
            },
        ),
        id!("keyboard-mapping-symbolic") | id!("keyboard-mapping-positional") | id!("keyboard-mapping-toggle") => {
            let settings = settings(target)?;
            settings.keyboard = match id {
                id!("keyboard-mapping-symbolic") => KeyboardMapping::Symbolic,
                id!("keyboard-mapping-positional") => KeyboardMapping::Positional,
                _ => settings.keyboard.other(),
            };
            said(format!("keyboard: {}", settings.keyboard.name()))
        }
        id!("joystick-1-none")
        | id!("joystick-1-host")
        | id!("joystick-1-simulated")
        | id!("joystick-2-none")
        | id!("joystick-2-host")
        | id!("joystick-2-simulated") => {
            let settings = settings(target)?;
            let (slot, value) = match id {
                id!("joystick-1-none") => (&mut settings.joystick_1, JoystickSource::None),
                id!("joystick-1-host") => (&mut settings.joystick_1, JoystickSource::Host),
                id!("joystick-1-simulated") => (&mut settings.joystick_1, JoystickSource::Simulated),
                id!("joystick-2-none") => (&mut settings.joystick_2, JoystickSource::None),
                id!("joystick-2-host") => (&mut settings.joystick_2, JoystickSource::Host),
                _ => (&mut settings.joystick_2, JoystickSource::Simulated),
            };
            *slot = value;
            if value == JoystickSource::Simulated {
                target.request(HostRequest::Open(View::Joystick)).ok();
            }
            said(format!(
                "joystick {}: {}",
                id.as_str().trim_start_matches("joystick-"),
                value.name()
            ))
        }
        id!("joystick-simulated-window") => host(target, HostRequest::Open(View::Joystick)),
        id!("keyboard-write") => {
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
                    bemu_base::numbers::parse_in(word, 16)
                        .and_then(|byte| u8::try_from(byte).ok())
                        .ok_or_else(|| CommandError::Invalid(format!("{word}: a hexadecimal byte")))
                })
                .collect::<Result<Vec<u8>, _>>()?;
            let lines: [u8; 10] = rows
                .try_into()
                .map_err(|_| CommandError::Invalid("10 rows".into()))?;
            target.motherboard_mut().keyboard_mut().set_lines(lines);
            done()
        }
        id!("joystick-write") => {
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
pub(super) fn state(id: Id, cx: &StateCx) -> Option<CommandState> {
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
        id!("machine-ga-40007") => CommandState {
            enabled: mb.model() != CpcModel::Cpc664,
            checked: mb.gate_array_type() == GateArrayType::Ga40007_8,
        },
        id!("machine-ga-40010") => {
            CommandState::checked(mb.gate_array_type() == GateArrayType::Ga40010)
        }
        id!("machine-language-en") | id!("machine-language-fr") | id!("machine-language-es") | id!("machine-language-dk") => {
            let layout = KeyboardLayout::from_id(&id.as_str()["machine-language-".len()..]).unwrap_or_default();
            CommandState {
                enabled: layout.fits(mb.model()),
                checked: mb.keyboard_layout() == layout,
            }
        }
        id!("machine-disc-interface-default") => {
            CommandState::checked(mb.has_disc_interface() == mb.model().has_disc_interface())
        }
        id!("machine-disc-interface-ddi1") => CommandState {
            enabled: mb.model() == CpcModel::Cpc464,
            checked: mb.model() == CpcModel::Cpc464 && mb.has_disc_interface(),
        },
        id!("machine-disc-interface-none") => {
            CommandState::checked(!mb.has_disc_interface() && mb.model().has_disc_interface())
        }
        id!("rom-load") | id!("rom-remove") => CommandState::enabled(true),
        id!("rom-lower-load") | id!("rom-lower-remove") => CommandState::enabled(!mb.model().is_plus()),
        id!("rom-list") => host_can(
            target,
            HostRequest::ShowText {
                title: String::new(),
                text: String::new(),
            },
        ),
        id!("keyboard-mapping-symbolic") => {
            toggle(settings.is_some_and(|s| s.keyboard == KeyboardMapping::Symbolic))
        }
        id!("keyboard-mapping-positional") => {
            toggle(settings.is_some_and(|s| s.keyboard == KeyboardMapping::Positional))
        }
        id!("keyboard-mapping-toggle") => needs_settings,
        id!("joystick-1-none") | id!("joystick-1-host") | id!("joystick-1-simulated") => {
            let source = id.as_str().strip_prefix("joystick-1-").unwrap();
            CommandState::checked(
                settings.is_some_and(|s| s.joystick_1 == source.parse().unwrap_or_default()),
            )
        }
        id!("joystick-2-none") | id!("joystick-2-host") | id!("joystick-2-simulated") => {
            let source = id.as_str().strip_prefix("joystick-2-").unwrap();
            CommandState::checked(
                settings.is_some_and(|s| s.joystick_2 == source.parse().unwrap_or_default()),
            )
        }
        id!("joystick-simulated-window") => CommandState::enabled(true),
        id!("keyboard-write") => CommandState::enabled(true),
        id!("joystick-write") => CommandState::enabled(true),
        id!("keyboard-view") => CommandState::enabled(true),
        _ => return None,
    })
}
