//! The expansions: Albireo, M4, Nova, the printer, Dandanator, Willy, the boosters...: what each
//! command does ([`run`]), then when it is available ([`state`]).

#[cfg(any(feature = "ext-digiblaster", feature = "ext-link"))]
use bemu_chips::expansion_port::PrinterDevice;

use super::*;

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        id!("albireo-select-path") | id!("expansion-albireo-toggle") => {
            #[cfg(feature = "ext-albireo")]
            {
                use bemu_ext_albireo::ch376::Albireo;
                if id == id!("expansion-albireo-toggle")
                    && target.motherboard().has_expansion::<Albireo>()
                {
                    target.motherboard_mut().unplug_expansion::<Albireo>();
                    return said("the Albireo is unplugged");
                }
                #[cfg(feature = "ext-m4")]
                if target.motherboard().has_expansion::<bemu_ext_m4::m4::M4Board>() {
                    return Err(CommandError::Unavailable(
                        "the M4 decodes &FExx too: unplug it first".into(),
                    ));
                }
                if !target.has_file_system() {
                    // a page: a FAT image uploaded, kept in memory
                    let arg = arg!(
                        command,
                        "The Albireo's USB key: a FAT image",
                        ArgKind::OpenFile(&["img", "ima", "bin", "fat"])
                    );
                    let (name, data) = arg.bytes()?;
                    replug(target.motherboard_mut(), Ok(Albireo::with_image(data)))?;
                    return said(format!("{name}: the Albireo's USB key"));
                }
                let arg = arg!(
                    command,
                    "The Albireo's USB key: a folder or a FAT image",
                    ArgKind::Folder
                );
                let path = arg.path()?;
                // (the mouse stays in its port)
                let mouse = albireo_has_mouse(target.motherboard());
                let mut files = devices(target)?;
                files.albireo = Some(path.clone());
                replug(target.motherboard_mut(), cards::albireo(&files, mouse))?;
                settings(target)?.devices = files;
                choices::said_after_plugging(
                    target,
                    format!("{}: the Albireo's USB key", path.display()),
                )
            }
            #[cfg(not(feature = "ext-albireo"))]
            Err(CommandError::Unsupported)
        }
        id!("symbos-m4") | id!("symbos-xmass") | id!("symbos-xmass-mouse") | id!("symbos-albireo") | id!("symbos-albireos") | id!("symbos-disc") => {
            #[cfg(all(feature = "os-symbos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
            {
                let home = crate::symbos::home().ok_or_else(|| failed("no folder for SymbOS's disc"))?;
                let set_up = crate::symbos::SetUp::of(id.as_str()).ok_or(CommandError::Unsupported)?;
                choices::symbos_set_up(target, set_up, &home)
            }
            #[cfg(not(all(feature = "os-symbos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem")))]
            Err(CommandError::Unsupported)
        }
        id!("futureos-nova") | id!("futureos-nova-mouse") | id!("futureos-nova-sound") | id!("futureos-m4") => {
            #[cfg(all(feature = "os-futureos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-nova"))]
            {
                let home = crate::futureos::home().ok_or_else(|| failed("no folder for FutureOS"))?;
                let set_up = crate::futureos::SetUp::of(id.as_str()).ok_or(CommandError::Unsupported)?;
                choices::futureos_set_up(target, set_up, &home)
            }
            #[cfg(not(all(feature = "os-futureos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-nova")))]
            Err(CommandError::Unsupported)
        }
        id!("impdos-xmass") | id!("impdos-albireo") | id!("impdos-m4") => {
            #[cfg(all(feature = "os-impdos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
            {
                let home = crate::impdos::home().ok_or_else(|| failed("no folder for impDOS"))?;
                let set_up = crate::impdos::SetUp::of(id.as_str()).ok_or(CommandError::Unsupported)?;
                choices::impdos_set_up(target, set_up, &home)
            }
            #[cfg(not(all(feature = "os-impdos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem")))]
            Err(CommandError::Unsupported)
        }
        id!("albireo-mouse-toggle") => {
            #[cfg(feature = "ext-albireo")]
            {
                use bemu_ext_albireo::ch376::Albireo;
                #[cfg(feature = "ext-m4")]
                if target.motherboard().has_expansion::<bemu_ext_m4::m4::M4Board>() {
                    return Err(CommandError::Unavailable("the M4 decodes &FExx too: unplug it first".into()));
                }
                let plug = !albireo_has_mouse(target.motherboard());
                let mb = target.motherboard_mut();
                if !mb.has_expansion::<Albireo>() {
                    mb.plug_expansion(Box::new(Albireo::new(None)));
                }
                let board = mb.expansion_port_mut().and_then(|port| port.device_mut::<Albireo>());
                let has_volume = board.is_some_and(|board| {
                    board.plug_mouse(plug);
                    board.has_volume()
                });
                if plug {
                    return said(format!(
                        "the Albireo's USB mouse is plugged: a click on the CPC's screen captures the pointer, Ctrl+Alt \
                         gives it back{}",
                        if has_volume { "; the key is on a second Albireo, at 0xFE40" } else { "" }
                    ));
                }
                // (a board with nothing in it was there for the mouse)
                if !has_volume {
                    mb.unplug_expansion::<Albireo>();
                }
                said("the Albireo's USB mouse is unplugged")
            }
            #[cfg(not(feature = "ext-albireo"))]
            Err(CommandError::Unsupported)
        }
        id!("albireo-eject") => {
            #[cfg(feature = "ext-albireo")]
            {
                let albireo = target
                    .motherboard_mut()
                    .expansion_port_mut()
                    .and_then(|port| port.device_mut::<bemu_ext_albireo::ch376::Albireo>())
                    .ok_or_else(|| CommandError::Unavailable("no Albireo".into()))?;
                albireo.eject();
                if let Some(settings) = target.settings_mut() {
                    settings.devices.albireo = None;
                }
                done()
            }
            #[cfg(not(feature = "ext-albireo"))]
            Err(CommandError::Unsupported)
        }
        id!("m4-hack") | id!("m4-reset") => {
            #[cfg(feature = "ext-m4")]
            {
                use bemu_ext_m4::m4::M4Board;
                let board = target.motherboard_mut().expansion_port_mut().and_then(|port| port.device_mut::<M4Board>());
                let board = board.ok_or_else(|| failed("no M4: plug it (Machine > Expansions)"))?;
                if id == id!("m4-hack") {
                    board.press_hack().map_err(failed)?;
                    return said("M4: the hack menu");
                }
                // the board starts again, and resets the CPC
                board.press_reset();
                if let Some((debugger, mb)) = target.debugger_and_motherboard() {
                    debugger.cancel_typing(mb);
                }
                target.motherboard_mut().restart();
                if let Some(debugger) = target.debugger_mut() {
                    debugger.reset_done(false);
                }
                said("M4: reset")
            }
            #[cfg(not(feature = "ext-m4"))]
            Err(CommandError::Unsupported)
        }
        id!("m4-select-folder")
        | id!("expansion-m4-toggle")
        | id!("m4-select-rom")
        | id!("m4-set-slot")
        | id!("m4-wifi-toggle")
        | id!("m4-eject") => {
            #[cfg(feature = "ext-m4")]
            {
                use bemu_ext_m4::m4::M4Board;
                let plugged = target.motherboard().has_expansion::<M4Board>();
                if (id == id!("expansion-m4-toggle") && plugged) || id == id!("m4-eject") {
                    target.motherboard_mut().unplug_expansion::<M4Board>();
                    return said("the M4 is unplugged");
                }
                let mut files = devices(target)?;
                match id {
                    id!("m4-select-folder") | id!("expansion-m4-toggle") => {
                        let arg = arg!(command, "The M4's SD card folder", ArgKind::Folder);
                        files.m4_sd = Some(arg.path()?);
                    }
                    id!("m4-select-rom") => {
                        let arg = arg!(command, "The M4's ROM", ArgKind::OpenFile(ROMS));
                        if let Err(answer) = cro::rom_file(id, &arg) {
                            return answer;
                        }
                        files.m4_rom = Some(arg.text());
                    }
                    id!("m4-set-slot") => {
                        let arg = arg!(
                            command,
                            "The M4 ROM's slot",
                            ArgKind::Number {
                                min: 0,
                                max: 255,
                                default: 6
                            }
                        );
                        files.m4_slot = u8::try_from(arg.number()?)
                            .map_err(|_| CommandError::Invalid("a slot from 0 to 255".into()))?;
                    }
                    _ => files.m4_wifi = !files.m4_wifi,
                }
                #[cfg(feature = "ext-albireo")]
                if target
                    .motherboard()
                    .has_expansion::<bemu_ext_albireo::ch376::Albireo>()
                {
                    return Err(CommandError::Unavailable(
                        "the Albireo decodes &FExx too: unplug it first".into(),
                    ));
                }
                if files.m4_sd.is_some()
                    && (plugged || id == id!("m4-select-folder") || id == id!("expansion-m4-toggle"))
                {
                    let mut board = cards::m4(&files);
                    // beside UniDOS, its ROM where UniDOS starts it (see rom-set-unidos)
                    let unidos = slot_holds(target.motherboard(), 7, "inner://unidos");
                    if let Ok(m4) = &mut board {
                        if unidos && m4.slot() == bemu_ext_m4::m4::M4_ROM_SLOT {
                            m4.set_slot(bemu_ext_m4::m4::M4_ROM_SLOT_WITH_UNIDOS);
                        }
                    }
                    replug(target.motherboard_mut(), board)?;
                }
                let plugged_now = files.m4_sd.is_some()
                    && (id == id!("m4-select-folder") || id == id!("expansion-m4-toggle"));
                settings(target)?.devices = files;
                if plugged_now {
                    return choices::said_after_plugging(target, "the M4 is plugged".to_owned());
                }
                done()
            }
            #[cfg(not(feature = "ext-m4"))]
            Err(CommandError::Unsupported)
        }
        id!("dandanator-select-romset")
        | id!("dandanator-eject")
        | id!("expansion-dandanator-toggle")
        | id!("dandanator-writable-toggle") => {
            #[cfg(feature = "ext-dandanator")]
            {
                use bemu_ext_dandanator::dandanator::Dandanator;
                let plugged = target.motherboard().has_expansion::<Dandanator>();
                if id == id!("dandanator-eject") || (id == id!("expansion-dandanator-toggle") && plugged) {
                    let mb = target.motherboard_mut();
                    mb.unplug_expansion::<Dandanator>();
                    mb.restart();
                    return said("the Dandanator is unplugged");
                }
                let mut files = devices(target)?;
                if id == id!("dandanator-writable-toggle") {
                    files.dandanator_writable = !files.dandanator_writable;
                } else {
                    let arg = arg!(
                        command,
                        "The Dandanator's romset",
                        ArgKind::OpenFile(&["rom", "bin"])
                    );
                    let (name, data) = arg.bytes()?;
                    files.dandanator = Some((name, data.into()));
                }
                if files.dandanator.is_none() {
                    settings(target)?.devices = files;
                    return done();
                }
                let card = cards::dandanator(&files, target.has_file_system());
                replug(target.motherboard_mut(), card)?;
                target.motherboard_mut().restart();
                let name = files.dandanator.as_ref().map_or(String::new(), |(name, _)| name.clone());
                settings(target)?.devices = files;
                said(format!("the Dandanator: {name}"))
            }
            #[cfg(not(feature = "ext-dandanator"))]
            Err(CommandError::Unsupported)
        }
        id!("c4cpc-select-folder") | id!("expansion-c4cpc-toggle") | id!("c4cpc-remove") | id!("c4cpc-set-switches")
        | id!("c4cpc-button") | id!("c4cpc-start") => {
            #[cfg(feature = "ext-c4cpc")]
            {
                c4cpc(command, target)
            }
            #[cfg(not(feature = "ext-c4cpc"))]
            Err(CommandError::Unsupported)
        }
        id!("picogx-select-folder") | id!("expansion-picogx-toggle") | id!("picogx-remove") | id!("picogx-menu")
        | id!("picogx-start") => {
            #[cfg(feature = "ext-picogx")]
            {
                picogx(command, target)
            }
            #[cfg(not(feature = "ext-picogx"))]
            Err(CommandError::Unsupported)
        }
        id!("expansion-xmem-toggle") | id!("xmem-select-file") | id!("xmem-set-rom") | id!("xmem-boot-toggle") | id!("xmem-free-toggle")
        | id!("xmem-hidden-toggle") | id!("expansion-xmass-toggle") | id!("xmass-select-file") => {
            #[cfg(feature = "ext-xmem")]
            {
                if id.as_str().contains("xmass") {
                    xmass(command, target)
                } else {
                    xmem(command, target)
                }
            }
            #[cfg(not(feature = "ext-xmem"))]
            Err(CommandError::Unsupported)
        }
        #[cfg(feature = "ext-multiface")]
        id!("expansion-multiface-toggle") | id!("multiface-select-rom") | id!("multiface-stop") => {
            stop_card::<bemu_ext_multiface::multiface::Multiface2>(command, target, |files| &mut files.multiface)
        }
        #[cfg(feature = "ext-multiface")]
        id!("expansion-imager-toggle") | id!("imager-select-rom") | id!("imager-stop") => {
            stop_card::<bemu_ext_multiface::mirage::MirageImager>(command, target, |files| &mut files.mirage_imager)
        }
        #[cfg(feature = "ext-multiface")]
        id!("expansion-hackit-toggle") | id!("hackit-select-rom") | id!("hackit-switch-toggle") => hackit(command, target),
        #[cfg(feature = "ext-vortex")]
        id!("expansion-vortex-toggle")
        | id!("vortex-select-rom")
        | id!("vortex-rom-bos21")
        | id!("vortex-rom-bos10")
        | id!("vortex-ram-64")
        | id!("vortex-ram-128")
        | id!("vortex-ram-256")
        | id!("vortex-ram-320")
        | id!("vortex-ram-512") => vortex(command, target),
        #[cfg(feature = "ext-ulifac")]
        id!("expansion-ulifac-toggle")
        | id!("ulifac-ram-rom-toggle")
        | id!("ulifac-mode-rom32")
        | id!("ulifac-mode-dual")
        | id!("ulifac-lower-toggle")
        | id!("ulifac-set-rom")
        | id!("ulifac-select-usb")
        | id!("ulifac-eject-usb")
        | id!("ulifac-select-firmware")
        | id!("ulifac-firmware-embedded")
        | id!("ulifac-serial-none")
        | id!("ulifac-serial-wifi")
        | id!("ulifac-serial-pc")
        | id!("ulifac-serial-tcp")
        | id!("ulifac-send-file")
        | id!("ulifac-receive-toggle")
        | id!("ulifac-reset")
        | id!("ulifac-pause")
        | id!("ulifac-disc-swap") => ulifac(command, target),
        #[cfg(feature = "ext-play2cpc")]
        id!("expansion-play2cpc-toggle") | id!("play2cpc-select-cartridge") | id!("play2cpc-eject") => play2cpc(command, target),
        id!("expansion-nova-toggle") | id!("nova-select-file") => {
            #[cfg(feature = "ext-nova")]
            {
                use bemu_ext_nova::nova::Nova;
                if id == id!("expansion-nova-toggle") && target.motherboard().has_expansion::<Nova>() {
                    target.motherboard_mut().unplug_expansion::<Nova>();
                    return said("the Nova is unplugged");
                }
                let file = if target.has_file_system() {
                    let arg = arg!(
                        command,
                        "The Nova's NVRAM file",
                        ArgKind::SaveFile(&["nvram", "bin"], "nova.nvram")
                    );
                    Some(arg.path()?)
                } else {
                    None
                };
                replug(target.motherboard_mut(), Nova::new(file.clone()))?;
                if let Some(settings) = target.settings_mut() {
                    settings.devices.nova = file;
                }
                said("the Nova is plugged")
            }
            #[cfg(not(feature = "ext-nova"))]
            Err(CommandError::Unsupported)
        }
        id!("expansion-dmp2000-toggle") => {
            let mb = target.motherboard();
            if has_dmp2000(mb) {
                target.motherboard_mut().unplug_printer();
                return said("the DMP2000 is unplugged");
            }
            let files = if target.has_file_system() {
                let arg = arg!(
                    command,
                    "Printout files: PREFIX (PREFIX.txt, .prn, _001.png...)",
                    ArgKind::SaveFile(&[], "printout")
                );
                let mut files = devices(target)?;
                files.dmp2000_prefix = Some(arg.text());
                settings(target)?.devices = files.clone();
                files
            } else {
                target
                    .settings()
                    .map(|s| s.devices.clone())
                    .unwrap_or_default()
            };
            target
                .motherboard_mut()
                .plug_printer(Box::new(dmp2000(&files)));
            said("the DMP2000 is plugged")
        }
        id!("printer-realtime-toggle") => {
            let printer = dmp2000_mut(target.motherboard_mut())?;
            let realtime = !printer.realtime();
            printer.set_realtime(realtime);
            done()
        }
        id!("printer-select-rom") => {
            let arg = arg!(
                command,
                "The printer's 16K EPROM",
                ArgKind::OpenFile(ROMS)
            );
            let bytes = match cro::rom_file(id, &arg) {
                Ok((_, bytes)) => bytes,
                Err(answer) => return answer,
            };
            dmp2000_mut(target.motherboard_mut())?
                .load_font_rom(&bytes)
                .map_err(failed)?;
            if let Some(settings) = target.settings_mut() {
                settings.devices.dmp2000_rom = Some(bytes.into());
            }
            done()
        }
        id!("printer-save-printout") => host(target, HostRequest::SavePrintout),
        id!("expansion-digiblaster-toggle") => {
            #[cfg(feature = "ext-digiblaster")]
            {
                toggle_on_printer_port::<bemu_core::sound_cards::Digiblaster>(target.motherboard_mut());
                done()
            }
            #[cfg(not(feature = "ext-digiblaster"))]
            Err(CommandError::Unsupported)
        }
        #[cfg(feature = "ext-link")]
        id!("expansion-vn96-toggle") | id!("vn96-switch-toggle") => vn96(command, target),
        #[cfg(feature = "ext-link")]
        id!("expansion-link-cable-toggle") => link_cable(target),
        #[cfg(feature = "ext-link-net")]
        id!("link-host") | id!("link-host-internet") | id!("link-join") | id!("link-leave") => link_net(command, target),
        #[cfg(feature = "ext-digiblaster")]
        id!("expansion-amdrum-toggle") => toggle::<bemu_core::sound_cards::AmDrum>(target),
        #[cfg(feature = "ext-playcity")]
        id!("expansion-playcity-toggle") => toggle::<bemu_core::sound_cards::PlayCity>(target),
        #[cfg(feature = "ext-speech")]
        id!("expansion-ssa1-toggle") => toggle::<bemu_core::sound_cards::Ssa1>(target),
        #[cfg(feature = "ext-speech")]
        id!("expansion-dk-speech-toggle") => toggle::<bemu_core::sound_cards::DkSpeech>(target),
        #[cfg(feature = "ext-speech")]
        id!("expansion-techni-musique-toggle") => toggle::<bemu_core::sound_cards::TechniMusique>(target),
        id!("expansion-kempston-mouse-toggle") => toggle::<bemu_core::mice::KempstonMouse>(target),
        id!("joystick-amx-mouse-toggle") => {
            use bemu_core::mice::AmxMouse;
            let mb = target.motherboard_mut();
            if mb.has_joystick_port::<AmxMouse>() {
                mb.unplug_joystick_port();
            } else {
                mb.plug_joystick_port(Box::new(AmxMouse::default()));
            }
            done()
        }
        id!("joystick-gunstick-toggle") => {
            use bemu_core::mice::Gunstick;
            let mb = target.motherboard_mut();
            if mb.has_joystick_port::<Gunstick>() {
                mb.unplug_joystick_port();
            } else {
                mb.plug_joystick_port(Box::new(Gunstick::default()));
            }
            done()
        }
        id!("expansion-multiplay-toggle") => {
            use bemu_core::mice::MultiPlay;
            let mb = target.motherboard_mut();
            if mb.has_expansion::<MultiPlay>() {
                mb.unplug_expansion::<MultiPlay>();
                return said("the MultiPlay is unplugged");
            }
            mb.plug_expansion(Box::new(MultiPlay::default()));
            said("the MultiPlay is plugged: its ports have the third and the fourth joysticks of this computer")
        }
        id!("multiplay-mouse-a-toggle") | id!("multiplay-mouse-b-toggle") => {
            let port = usize::from(id == id!("multiplay-mouse-b-toggle"));
            let card = target.motherboard_mut().expansion_port_mut().and_then(|port| port.device_mut::<bemu_core::mice::MultiPlay>());
            let card = card.ok_or_else(|| CommandError::Unavailable("no MultiPlay".into()))?;
            let mouse = !card.mice()[port];
            card.set_mouse(port, mouse);
            said(if mouse {
                "a mouse in the MultiPlay: a click on the CPC's screen captures the pointer, Ctrl+Alt gives it back"
            } else {
                "a joystick in the MultiPlay"
            })
        }
        id!("willy-opl3-toggle")
        | id!("willy-opl3-set-address")
        | id!("willy-s2p-toggle")
        | id!("willy-s2p-select-soundfont")
        | id!("willy-s2p-set-address") => {
            #[cfg(feature = "ext-willy")]
            {
                use bemu_ext_willy::willy::{parse_base, Opl3Lpt, S2p};
                let mut files = target
                    .settings()
                    .map(|s| s.devices.clone())
                    .unwrap_or_default();
                let opl3 = target.motherboard().has_expansion::<Opl3Lpt>();
                let s2p = target.motherboard().has_expansion::<S2p>();
                match id {
                    id!("willy-opl3-toggle") if opl3 => {
                        target.motherboard_mut().unplug_expansion::<Opl3Lpt>();
                        return done();
                    }
                    id!("willy-s2p-toggle") if s2p => {
                        target.motherboard_mut().unplug_expansion::<S2p>();
                        return done();
                    }
                    id!("willy-opl3-set-address") | id!("willy-s2p-set-address") => {
                        let arg = arg!(
                            command,
                            "Willy's base address",
                            ArgKind::Choice(WILLY_BASES)
                        );
                        let base = parse_base(&arg.text()).map_err(CommandError::Invalid)?;
                        if id == id!("willy-opl3-set-address") {
                            files.opl3_base = base;
                        } else {
                            files.s2p_base = base;
                        }
                    }
                    id!("willy-s2p-toggle") | id!("willy-s2p-select-soundfont")
                        if id == id!("willy-s2p-select-soundfont") || files.s2p_soundfont.is_none() =>
                    {
                        let arg = arg!(command, "The S2P's SoundFont", ArgKind::OpenFile(&["sf2"]));
                        let (name, data) = arg.bytes()?;
                        files.s2p_soundfont = Some((name, data.into()));
                    }
                    _ => {}
                }
                let mb = target.motherboard_mut();
                if id == id!("willy-opl3-toggle") || (id == id!("willy-opl3-set-address") && opl3) {
                    replug(mb, Ok(cards::opl3(&files)))?;
                }
                if id.as_str().starts_with("willy-s2p") && (id != id!("willy-s2p-set-address") || s2p) {
                    if files.s2p_soundfont.is_some() {
                        replug(mb, cards::s2p(&files))?;
                    }
                }
                if let Some(settings) = target.settings_mut() {
                    settings.devices = files;
                }
                done()
            }
            #[cfg(not(feature = "ext-willy"))]
            Err(CommandError::Unsupported)
        }
        id!("booster-none")
        | id!("booster-plus")
        | id!("booster-mini")
        | id!("booster-set-uart")
        | id!("booster-select-eeprom")
        | id!("booster-select-flash")
        | id!("booster-select-adc") => {
            #[cfg(feature = "ext-booster")]
            {
                use bemu_ext_booster::booster::{Booster, Model};
                if id == id!("booster-none") {
                    target.motherboard_mut().unplug_expansion::<Booster>();
                    return done();
                }
                let mut files = devices(target)?;
                let current = target
                    .motherboard()
                    .expansion_port()
                    .and_then(|port| port.device::<Booster>())
                    .map(Booster::model);
                let model = match id {
                    id!("booster-plus") => Model::BoosterPlus,
                    id!("booster-mini") => Model::MiniBooster,
                    _ => {
                        let (title, kind) = match id {
                            id!("booster-set-uart") => (
                                "UART: loopback, listen:ADDRESS or connect:ADDRESS",
                                ArgKind::Text,
                            ),
                            id!("booster-select-eeprom") => (
                                "The EEPROM's file",
                                ArgKind::SaveFile(&["bin"], "eeprom.bin"),
                            ),
                            id!("booster-select-flash") => (
                                "The program memory's file",
                                ArgKind::SaveFile(&["bin"], "flash.bin"),
                            ),
                            _ => (
                                "What the ADC samples (WAV or raw bytes)",
                                ArgKind::OpenFile(&["wav", "raw", "bin"]),
                            ),
                        };
                        let arg = arg!(command, title, kind);
                        match id {
                            id!("booster-set-uart") => files.booster_uart = Some(arg.text()),
                            id!("booster-select-eeprom") => files.booster_eeprom = Some(arg.path()?),
                            id!("booster-select-flash") => files.booster_flash = Some(arg.path()?),
                            _ => files.booster_adc = Some(arg.path()?),
                        }
                        current.ok_or_else(|| {
                            CommandError::Unavailable("no Booster is plugged".into())
                        })?
                    }
                };
                replug(target.motherboard_mut(), cards::booster(&files, model))?;
                settings(target)?.devices = files;
                done()
            }
            #[cfg(not(feature = "ext-booster"))]
            Err(CommandError::Unsupported)
        }
        _ => Err(elsewhere()),
    }
}

/// Plug a card that needs no file, or take it out.
fn toggle<T: bemu_chips::expansion_port::ExpansionDevice + Default>(target: &mut dyn CommandTarget) -> CommandResult {
    let mb = target.motherboard_mut();
    if mb.unplug_expansion::<T>().is_none() {
        mb.plug_expansion(Box::<T>::default());
    }
    done()
}

/// The commands of a card with a stop button: its switch, another ROM (kept in `rom_of` the files), the
/// button.
#[cfg(feature = "ext-multiface")]
fn stop_card<T: bemu_ext_multiface::StopCard>(
    command: &Command,
    target: &mut dyn CommandTarget,
    rom_of: fn(&mut crate::commands::DeviceFiles) -> &mut Option<(String, std::sync::Arc<[u8]>)>,
) -> CommandResult {
    let name = T::NAME;
    if command.id.as_str().ends_with("-stop") {
        let card = target.motherboard_mut().expansion_port_mut().and_then(|port| port.device_mut::<T>());
        let card = card.ok_or_else(|| failed(format!("no {name}: plug it (Machine > Expansions)")))?;
        return said(if card.stop() {
            format!("{name}: stopped")
        } else {
            format!("{name}: already stopped (give the program back first)")
        });
    }
    if command.id.as_str().ends_with("-toggle") && target.motherboard_mut().unplug_expansion::<T>().is_some() {
        return said(format!("the {name} is unplugged"));
    }
    let mut files = devices(target)?;
    if command.id.as_str().ends_with("-select-rom") {
        let arg = arg!(command, "Its ROM (8K)", ArgKind::OpenFile(ROMS));
        let (file, data) = match cro::rom_file(command.id, &arg) {
            Ok(rom) => rom,
            Err(answer) => return answer,
        };
        *rom_of(&mut files) = Some((file, data.into()));
    }
    // the ROM chosen, else the one bemu comes with
    let card = cards::stop_card::<T>(rom_of(&mut files));
    replug(target.motherboard_mut(), card)?;
    settings(target)?.devices = files;
    said(format!("the {name} is plugged"))
}

/// The printer port's device, when it is a `T`.
#[cfg(any(feature = "ext-digiblaster", feature = "ext-link"))]
fn on_printer_port<T: PrinterDevice>(mb: &Motherboard) -> Option<&T> {
    mb.printer_port().and_then(|port| port.device_as())
}

/// A `T` plugged on the printer port, in place of what is there, or taken out: whether it is
/// there now.
#[cfg(any(feature = "ext-digiblaster", feature = "ext-link"))]
fn toggle_on_printer_port<T: PrinterDevice + Default>(mb: &mut Motherboard) -> bool {
    let plug = on_printer_port::<T>(mb).is_none();
    if plug {
        mb.plug_printer(Box::<T>::default());
    } else {
        mb.unplug_printer();
    }
    plug
}

/// The Virtual Net 96: its device on the printer port (in place of what is there), its switch.
#[cfg(feature = "ext-link")]
fn vn96(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    use bemu_ext_link::Vn96;
    let mb = target.motherboard_mut();
    if command.id == id!("vn96-switch-toggle") {
        let device = mb.printer_port_mut().and_then(|port| port.device_as_mut::<Vn96>());
        let device = device.ok_or_else(|| failed("no Virtual Net 96: plug it (Machine > Expansions)".to_owned()))?;
        device.set_on(!device.is_on());
        return said(if device.is_on() {
            "the Virtual Net 96's switch is on: the CPC is on the wire"
        } else {
            "the Virtual Net 96's switch is off"
        });
    }
    said(match toggle_on_printer_port::<Vn96>(mb) {
        true => "the Virtual Net 96 is plugged on the printer port, its switch off",
        false => "the Virtual Net 96 is unplugged",
    })
}

/// The crossed cable: an end of one on the printer port (in place of what is there).
#[cfg(feature = "ext-link")]
fn link_cable(target: &mut dyn CommandTarget) -> CommandResult {
    said(match toggle_on_printer_port::<bemu_ext_link::CableEnd>(target.motherboard_mut()) {
        true => "an end of the link cable is plugged on the printer port",
        false => "the link cable is unplugged",
    })
}

/// The CPCs of other bemus, linked over the network: waited for, joined, left. The host does it.
#[cfg(feature = "ext-link-net")]
fn link_net(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    /// (the port bemu-link-net waits on by default)
    const PORT: i64 = 6128;
    if command.id == id!("link-leave") {
        return host(target, HostRequest::LinkLeave);
    }
    if !is_linkable(target.motherboard()) {
        return Err(CommandError::Unavailable("plug the Virtual Net 96 or the link cable first".to_owned()));
    }
    if command.id == id!("link-join") {
        let title = "The address the other bemu shows (nothing: the one that waits on this network)";
        let address = arg!(command, title, ArgKind::Text).text();
        return host(target, HostRequest::LinkJoin(address));
    }
    // (another port is for a script or the command line: nothing to ask)
    let port = command.arg.as_ref().map_or(Ok(PORT), |arg| arg.number())?;
    let port = u16::try_from(port).ok().filter(|port| *port > 0);
    let port = port.ok_or_else(|| CommandError::Invalid("a port from 1 to 65535".to_owned()))?;
    host(target, HostRequest::LinkHost { port, internet: command.id == id!("link-host-internet") })
}

/// Whether the printer port has what links a CPC to others.
#[cfg(feature = "ext-link-net")]
fn is_linkable(mb: &Motherboard) -> bool {
    on_printer_port::<bemu_ext_link::Vn96>(mb).is_some() || on_printer_port::<bemu_ext_link::CableEnd>(mb).is_some()
}

/// The commands of Hackit: plugged with its ROM (bemu comes with none, the first time asks for it), its
/// switch.
#[cfg(feature = "ext-multiface")]
fn hackit(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    use bemu_ext_multiface::hackit::Hackit;
    if command.id == id!("hackit-switch-toggle") {
        let card = target.motherboard_mut().expansion_port_mut().and_then(|port| port.device_mut::<Hackit>());
        let card = card.ok_or_else(|| failed("no Hackit: plug it (Machine > Expansions)".to_owned()))?;
        card.switch(!card.is_on());
        return said(if card.is_on() {
            "Hackit's switch is on: a reset starts it"
        } else {
            "Hackit's switch is off: a reset starts BASIC"
        });
    }
    if command.id == id!("expansion-hackit-toggle") && target.motherboard_mut().unplug_expansion::<Hackit>().is_some() {
        return said("Hackit is unplugged");
    }
    let mut files = devices(target)?;
    if command.id == id!("hackit-select-rom") || files.hackit.is_none() {
        let arg = arg!(command, "Hackit's ROM (16K)", ArgKind::OpenFile(ROMS));
        let (file, data) = match cro::rom_file(command.id, &arg) {
            Ok(rom) => rom,
            Err(answer) => return answer,
        };
        files.hackit = Some((file, data.into()));
    }
    // (the switch of a card already there stays where it is)
    let on = target.motherboard().expansion_port().and_then(|port| port.device::<Hackit>()).is_some_and(Hackit::is_on);
    let card = cards::hackit(&files).map(|mut card| {
        card.switch(on);
        card
    });
    replug(target.motherboard_mut(), card)?;
    settings(target)?.devices = files;
    said("Hackit is plugged")
}

/// The RAM in K that a `vortex-ram-N` command names.
#[cfg(feature = "ext-vortex")]
fn vortex_kb(id: Id) -> Option<usize> {
    id.as_str().strip_prefix("vortex-ram-")?.parse().ok()
}

/// The commands of Vortex's RAM card: fitted or taken out, its RAM, its ROM. The machine starts
/// again each time the card changes (BOS counts the RAM when the CPC starts); a choice made with the
/// card out is kept for when it is fitted.
#[cfg(feature = "ext-vortex")]
fn vortex(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    use bemu_ext_vortex::vortex::VortexRam;
    let id = command.id;
    let fitted = target.motherboard().has_expansion::<VortexRam>();
    if id == id!("expansion-vortex-toggle") && fitted {
        let mb = target.motherboard_mut();
        mb.unplug_expansion::<VortexRam>();
        mb.restart();
        return said("the Vortex RAM card is taken out");
    }
    let mut files = devices(target)?;
    let kept = match id {
        id!("expansion-vortex-toggle") => None,
        id!("vortex-select-rom") => {
            let arg = arg!(command, "The ROM of the Vortex RAM card (16K)", ArgKind::OpenFile(ROMS));
            let (file, data) = match cro::rom_file(command.id, &arg) {
                Ok(rom) => rom,
                Err(answer) => return answer,
            };
            files.vortex_rom = Some((file, data.into()));
            None
        }
        id!("vortex-rom-bos21") | id!("vortex-rom-bos10") => {
            files.vortex_rom = None;
            files.vortex_first_bos = id == id!("vortex-rom-bos10");
            Some(format!("the Vortex RAM card's ROM: BOS {}", if files.vortex_first_bos { "1.0" } else { "2.1" }))
        }
        _ => {
            files.vortex_kb = vortex_kb(id).ok_or(CommandError::Unsupported)?;
            Some(format!("the Vortex RAM card: {}K", files.vortex_kb))
        }
    };
    let message = match kept {
        Some(kept) if !fitted => kept,
        _ => cards::fit_vortex(target.motherboard_mut(), &files).map_err(failed)?,
    };
    settings(target)?.devices = files;
    said(message)
}

/// The commands of the ULIfAC: plugged or not, its RAM/ROM button and the ROM mode it goes to, its
/// slots and its lower ROM, its other buttons. The machine starts again when the card's mode
/// changes, with the RAM of the mode; what is chosen with the card out is kept for when it is
/// plugged. The card plugged is the one asked (a program of the CPC may have configured it since).
#[cfg(feature = "ext-ulifac")]
fn ulifac(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    use bemu_ext_ulifac::ulifac::{Mode, RomMode, Ulifac, SLOTS};
    fn card(target: &mut dyn CommandTarget) -> Option<&mut Ulifac> {
        target.motherboard_mut().expansion_port_mut()?.device_mut::<Ulifac>()
    }
    // the machine starts again in the card's mode
    fn restart(target: &mut dyn CommandTarget) -> CommandResult {
        let mb = target.motherboard_mut();
        cards::fit_ulifac_ram(mb).map_err(failed)?;
        mb.restart();
        let mode = card(target).map_or(Mode::Ram, |card| card.mode());
        said(format!("the ULIfAC: {}", mode.name()))
    }
    let id = command.id;
    // what its programs wrote in the EEPROM is the next card's too
    let eeprom = card(target).map(|card| card.eeprom_text());
    let plugged = eeprom.is_some();
    if let (Some(eeprom), Some(settings)) = (eeprom, target.settings_mut()) {
        settings.devices.ulifac_eeprom = eeprom;
    }
    let buttons = [id!("ulifac-reset"), id!("ulifac-pause"), id!("ulifac-disc-swap")];
    if buttons.contains(&id) && !plugged {
        return Err(CommandError::Unavailable("no ULIfAC: plug it (Machine > Expansions)".into()));
    }
    match id {
        id!("expansion-ulifac-toggle") if plugged => {
            let mb = target.motherboard_mut();
            cards::eject_ulifac_disc(mb);
            mb.unplug_expansion::<Ulifac>();
            // its RAM goes with it
            cards::fit_ulifac_ram(mb).map_err(failed)?;
            mb.restart();
            said("the ULIfAC is unplugged")
        }
        id!("expansion-ulifac-toggle") => {
            let files = devices(target)?;
            said(cards::fit_ulifac(target.motherboard_mut(), &files).map_err(failed)?)
        }
        id!("ulifac-select-usb") => {
            let path = arg!(command, "The ULIfAC's USB key: a folder or a FAT image", ArgKind::Folder).path()?;
            let mut files = devices(target)?;
            files.ulifac_usb = Some(path.clone());
            if plugged {
                let key = cards::ulifac_key(&path).map_err(failed)?;
                cards::plug_ulifac_key(target.motherboard_mut(), Some(key));
            } else {
                cards::fit_ulifac(target.motherboard_mut(), &files).map_err(failed)?;
            }
            settings(target)?.devices = files;
            said(format!("{}: the ULIfAC's USB key (found when the CPC starts, or by |USB)", path.display()))
        }
        id!("ulifac-eject-usb") => {
            cards::plug_ulifac_key(target.motherboard_mut(), None);
            settings(target)?.devices.ulifac_usb = None;
            said("the ULIfAC has no USB key")
        }
        id!("ulifac-select-firmware") | id!("ulifac-firmware-embedded") => {
            let mut files = devices(target)?;
            files.ulifac_firmware = if id == id!("ulifac-select-firmware") {
                let title = "The ULIfAC's firmware: its HEX file";
                Some(arg!(command, title, ArgKind::OpenFile(&["hex"])).path()?.display().to_string())
            } else {
                None
            };
            let with = files.ulifac_firmware.clone().unwrap_or_else(|| "of revision 5".to_owned());
            if !plugged && files.ulifac_firmware.is_none() {
                settings(target)?.devices = files;
                return said(format!("the ULIfAC will be plugged with the firmware {with}"));
            }
            // (the CPC starts again with it, as after the card is programmed)
            let said_of = cards::fit_ulifac(target.motherboard_mut(), &files).map_err(failed)?;
            settings(target)?.devices = files;
            said(format!("{said_of}, with the firmware {with}"))
        }
        id!("ulifac-serial-none") | id!("ulifac-serial-wifi") | id!("ulifac-serial-pc") | id!("ulifac-serial-tcp") => {
            let serial = match id {
                id!("ulifac-serial-none") => None,
                id!("ulifac-serial-wifi") => Some("wifi".to_owned()),
                id!("ulifac-serial-pc") => {
                    let folder = arg!(command, "The folder of the PC at the ULIfAC's serial port", ArgKind::Folder).path()?;
                    Some(format!("pc={}", folder.display()))
                }
                _ => {
                    let title = "TCP null modem of the ULIfAC: listen:ADDRESS or connect:ADDRESS";
                    let text = arg!(command, title, ArgKind::Text).text();
                    match text.parse().map_err(CommandError::Invalid)? {
                        cards::UlifacSerial::Listen(_) | cards::UlifacSerial::Connect(_) => Some(text),
                        _ => return Err(CommandError::Invalid("listen:ADDRESS or connect:ADDRESS".into())),
                    }
                }
            };
            let mut files = devices(target)?;
            let before = std::mem::replace(&mut files.ulifac_serial, serial);
            if plugged {
                if let Err(error) = cards::connect_ulifac(target.motherboard_mut(), files.ulifac_serial.as_deref()) {
                    // (what was there comes back, if it can)
                    let _ = cards::connect_ulifac(target.motherboard_mut(), before.as_deref());
                    return Err(failed(error));
                }
            } else if files.ulifac_serial.is_some() {
                cards::fit_ulifac(target.motherboard_mut(), &files).map_err(failed)?;
            }
            let usb = card(target).is_some_and(|card| card.usb());
            let what = files.ulifac_serial.clone().unwrap_or_else(|| "nothing".to_owned());
            settings(target)?.devices = files;
            let when = if usb { ", once its USB key is not the one in use (|USB)" } else { "" };
            said(format!("the ULIfAC's serial port is connected to {what}{when}"))
        }
        id!("ulifac-send-file") | id!("ulifac-receive-toggle") => {
            let no_pc = || CommandError::Unavailable("no PC at the ULIfAC's serial port: choose its folder".into());
            if card(target).and_then(|card| card.pc_mut()).is_none() {
                return Err(no_pc());
            }
            if id == id!("ulifac-receive-toggle") {
                let pc = card(target).and_then(|card| card.pc_mut()).ok_or_else(no_pc)?;
                pc.receive_files(!pc.receives_files());
                return said(if pc.receives_files() {
                    "the PC writes the files |2PC sends in its folder"
                } else {
                    "the PC serves its folder again"
                });
            }
            let title = "A file for |2CPC, or a disc image for |DSK";
            let (file, bytes) = arg!(command, title, ArgKind::OpenFile(&[])).bytes()?;
            let file = std::path::Path::new(&file);
            let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let is_disc = file.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("dsk"));
            let disc = is_disc.then(|| bemu_media::disc_image::load_disc_bytes(&bytes, &name, None)).transpose().map_err(failed)?;
            let pc = card(target).and_then(|card| card.pc_mut()).ok_or_else(no_pc)?;
            let for_whom = pc.give(&name, &bytes, disc.as_ref()).map_err(failed)?;
            said(format!("{name}: {for_whom} on the CPC takes it"))
        }
        id!("ulifac-reset") => execute_one(Command::new(id!("machine-reset-soft"))?, target),
        id!("ulifac-pause") => execute_one(Command::new(id!("debug-pause-toggle"))?, target),
        id!("ulifac-disc-swap") => said(match card(target).and_then(Ulifac::press_disc_swap) {
            Some((number, name)) => format!("the ULIfAC's disc image {number}: {name}"),
            None => "the ULIfAC has no other disc image named (|MG2, |MG3, |MG4)".to_owned(),
        }),
        id!("ulifac-ram-rom-toggle") => {
            let board = match card(target) {
                Some(card) => card.press_ram_rom() != Mode::Ram,
                None => !devices(target)?.ulifac_board,
            };
            settings(target)?.devices.ulifac_board = board;
            if plugged {
                return restart(target);
            }
            said(format!("the ULIfAC will be plugged {}", if board { "as a ROM board" } else { "in RAM mode" }))
        }
        id!("ulifac-mode-rom32") | id!("ulifac-mode-dual") => {
            let dual = id == id!("ulifac-mode-dual");
            settings(target)?.devices.ulifac_dual = dual;
            let chosen = if dual { RomMode::Dual } else { RomMode::Rom32 };
            let Some(card) = card(target) else {
                return done();
            };
            let before = card.mode();
            card.set_rom_mode(chosen);
            // (in RAM mode it is for the next press of the button)
            if card.mode() == before {
                return done();
            }
            restart(target)
        }
        id!("ulifac-lower-toggle") => {
            let files = devices(target)?;
            let (is, there) = card(target)
                .map_or((files.ulifac_lower, files.ulifac_roms.contains_key(&0)), |card| (card.lower(), card.has_lower_rom()));
            let lower = !is;
            // (the CPC would not start)
            if lower && !there {
                return Err(CommandError::Unavailable("the ULIfAC's slot 0 is empty: load a ROM in it first (0=os.rom)".into()));
            }
            if let Some(card) = card(target) {
                card.set_lower(lower);
            }
            settings(target)?.devices.ulifac_lower = lower;
            said(if lower {
                "the ULIfAC's slot 0 is the lower ROM, upper ROM 0 the slot mapped for it (slot 1 unless a program moved it)"
            } else {
                "the ULIfAC's slot 0 is upper ROM 0"
            })
        }
        _ => {
            let title = "A ROM of the ULIfAC: SLOT=FILE (5=game.rom, 0=os.rom; 5=none empties it)";
            let text = arg!(command, title, ArgKind::Text).text();
            // the file chosen for the slot asked (`5=`, below)
            let asked = target.settings_mut().and_then(|settings| settings.devices.ulifac_slot.take());
            let (slot, file) = slot_and_file(&text, asked)
                .filter(|(slot, _)| *slot < SLOTS)
                .ok_or_else(|| CommandError::Invalid("SLOT=FILE, a slot from 0 to 31".into()))?;
            let name = match file.trim() {
                "" => {
                    settings(target)?.devices.ulifac_slot = Some(slot);
                    return ask(id, "ROM file", ArgKind::OpenFile(ROMS));
                }
                "none" => None,
                file => Some(rom_name(target, file)),
            };
            let rom = match name.as_deref().map(|name| cro::rom_or_question(id, &format!("{slot}="), name)).transpose() {
                Ok(rom) => rom,
                Err(answer) => return answer,
            };
            // (a file that is no ROM is kept out of the settings too)
            match card(target) {
                Some(card) => card.set_rom(slot, rom.as_deref()),
                None => rom.as_deref().map(bemu_chips::memory::rom_image).transpose().map(drop),
            }
            .map_err(failed)?;
            // (nothing left to be the lower ROM)
            if slot == 0 && name.is_none() {
                if let Some(card) = card(target) {
                    card.set_lower(false);
                }
                settings(target)?.devices.ulifac_lower = false;
            }
            let roms = &mut settings(target)?.devices.ulifac_roms;
            said(match name {
                Some(name) => {
                    let said = format!("the ULIfAC's slot {slot}: {name}. Reset the CPC to have it found");
                    roms.insert(slot, name);
                    said
                }
                None => {
                    roms.remove(&slot);
                    format!("the ULIfAC's slot {slot} is empty")
                }
            })
        }
    }
}

/// The commands of the Play2CPC: with a cartridge put in it or taken out, the machine restarts.
#[cfg(feature = "ext-play2cpc")]
fn play2cpc(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    use bemu_core::sound_cards::Play2Cpc;
    let (card, cartridge, message) = match command.id {
        id!("play2cpc-select-cartridge") => {
            if target.motherboard().model().is_plus() {
                return Err(CommandError::Unavailable("a CPC+ has its own cartridge port: File > Cartridge".into()));
            }
            let arg = arg!(command, "The cartridge in the Play2CPC", ArgKind::OpenFile(CARTRIDGES));
            let (name, data, group) = media::cartridge_file(&arg)?;
            // (a page, whose file is given as bytes, has the first group)
            let groups = match arg.path().is_ok() && group.is_none() {
                true => cro::cartridges(&name, &data),
                false => Vec::new(),
            };
            if groups.len() > 1 {
                return ask(command.id, "The group of the CRO to put in the Play2CPC", ArgKind::Pick(groups));
            }
            let card = Play2Cpc::from_bytes(&data, &name, group.as_deref()).map_err(failed)?;
            let name = group.map_or(name.clone(), |group| format!("{name}#{group}"));
            (Some(card), Some(name.clone()), format!("the Play2CPC: {name}"))
        }
        id!("play2cpc-eject") => (Some(Play2Cpc::default()), None, "the Play2CPC has no cartridge".to_owned()),
        _ if target.motherboard().has_expansion::<Play2Cpc>() => (None, None, "the Play2CPC is unplugged".to_owned()),
        _ => (Some(Play2Cpc::default()), None, "the Play2CPC is plugged".to_owned()),
    };
    let mb = target.motherboard_mut();
    let had = mb.unplug_expansion::<Play2Cpc>();
    let had = had.and_then(|card| Some(card.as_any().downcast_ref::<Play2Cpc>()?.cartridge().is_some())) == Some(true);
    if let Some(card) = card {
        mb.plug_expansion(Box::new(card));
    }
    if had || cartridge.is_some() {
        mb.restart();
    }
    if let Some(settings) = target.settings_mut() {
        settings.devices.play2cpc = cartridge;
    }
    said(message)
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
        files,
        ..
    } = *cx;
    let toggle = |on: bool| cx.toggle(on);
    let needs_settings = CommandState::enabled(has_settings);
    let expansion = |plugged: bool| CommandState::checked(plugged);
    Some(match id {
        #[cfg(feature = "ext-albireo")]
        id!("albireo-select-path") => CommandState::enabled(has_settings),
        #[cfg(feature = "ext-albireo")]
        id!("expansion-albireo-toggle") => CommandState {
            enabled: has_settings,
            checked: mb.has_expansion::<bemu_ext_albireo::ch376::Albireo>(),
        },
        #[cfg(all(feature = "os-symbos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
        id!("symbos-m4") | id!("symbos-xmass") | id!("symbos-xmass-mouse") | id!("symbos-albireo") | id!("symbos-albireos") | id!("symbos-disc") => {
            CommandState::enabled(files && has_settings)
        }
        #[cfg(all(feature = "os-futureos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-nova"))]
        id!("futureos-nova") | id!("futureos-nova-mouse") | id!("futureos-nova-sound") | id!("futureos-m4") => {
            let model = mb.model();
            CommandState::enabled(files && has_settings && (model == CpcModel::Cpc6128 || model.is_plus()))
        }
        #[cfg(all(feature = "os-impdos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
        id!("impdos-xmass") | id!("impdos-albireo") | id!("impdos-m4") => CommandState::enabled(files && has_settings),
        #[cfg(feature = "ext-albireo")]
        id!("albireo-mouse-toggle") => CommandState::checked(albireo_has_mouse(mb)),
        #[cfg(feature = "ext-albireo")]
        id!("albireo-eject") => CommandState::enabled(mb.has_expansion::<bemu_ext_albireo::ch376::Albireo>()),
        #[cfg(feature = "ext-m4")]
        id!("m4-select-folder") => CommandState::enabled(files && has_settings),
        #[cfg(feature = "ext-m4")]
        id!("m4-eject") | id!("m4-reset") => CommandState::enabled(mb.has_expansion::<bemu_ext_m4::m4::M4Board>()),
        #[cfg(feature = "ext-m4")]
        id!("m4-hack") => {
            let board = mb.expansion_port().and_then(|port| port.device::<bemu_ext_m4::m4::M4Board>());
            CommandState::enabled(board.is_some_and(|board| board.hack() == bemu_ext_m4::m4::Hack::Off))
        }
        #[cfg(feature = "ext-m4")]
        id!("expansion-m4-toggle") => CommandState {
            enabled: files && has_settings,
            checked: mb.has_expansion::<bemu_ext_m4::m4::M4Board>(),
        },
        #[cfg(feature = "ext-m4")]
        id!("m4-select-rom") | id!("m4-set-slot") => CommandState::enabled(files && has_settings),
        #[cfg(feature = "ext-m4")]
        id!("m4-wifi-toggle") => CommandState {
            enabled: files && has_settings && cfg!(feature = "ext-m4-wifi"),
            checked: settings.is_some_and(|s| s.devices.m4_wifi),
        },
        #[cfg(feature = "ext-dandanator")]
        id!("dandanator-select-romset") => needs_settings,
        #[cfg(feature = "ext-dandanator")]
        id!("dandanator-eject") => {
            CommandState::enabled(mb.has_expansion::<bemu_ext_dandanator::dandanator::Dandanator>())
        }
        #[cfg(feature = "ext-dandanator")]
        id!("expansion-dandanator-toggle") => CommandState {
            enabled: has_settings,
            checked: mb.has_expansion::<bemu_ext_dandanator::dandanator::Dandanator>(),
        },
        #[cfg(feature = "ext-dandanator")]
        id!("dandanator-writable-toggle") => CommandState {
            enabled: has_settings
                && files
                && settings.is_some_and(|s| s.devices.dandanator.is_some()),
            checked: settings.is_some_and(|s| s.devices.dandanator_writable),
        },
        #[cfg(feature = "ext-c4cpc")]
        id!("c4cpc-select-folder") => CommandState::enabled(files && has_settings),
        #[cfg(feature = "ext-c4cpc")]
        id!("expansion-c4cpc-toggle") => CommandState {
            enabled: files && has_settings,
            checked: mb.cartridge_device::<bemu_ext_c4cpc::c4cpc::C4Cpc>().is_some(),
        },
        #[cfg(feature = "ext-c4cpc")]
        id!("c4cpc-remove") | id!("c4cpc-set-switches") | id!("c4cpc-button") | id!("c4cpc-start") => CommandState::enabled(
            mb.cartridge_device::<bemu_ext_c4cpc::c4cpc::C4Cpc>().is_some(),
        ),
        #[cfg(feature = "ext-picogx")]
        id!("picogx-select-folder") => CommandState::enabled(files && has_settings),
        #[cfg(feature = "ext-picogx")]
        id!("expansion-picogx-toggle") => CommandState {
            enabled: files && has_settings,
            checked: mb.cartridge_device::<bemu_ext_picogx::picogx::PicoGx>().is_some(),
        },
        #[cfg(feature = "ext-picogx")]
        id!("picogx-remove") | id!("picogx-menu") | id!("picogx-start") => CommandState::enabled(
            mb.cartridge_device::<bemu_ext_picogx::picogx::PicoGx>().is_some(),
        ),
        #[cfg(feature = "ext-xmem")]
        id!("expansion-xmem-toggle") => CommandState {
            enabled: files && has_settings,
            checked: mb.has_expansion::<bemu_ext_xmem::xmem::XMem>(),
        },
        #[cfg(feature = "ext-xmem")]
        id!("xmem-select-file") | id!("xmass-select-file") => CommandState::enabled(files && has_settings),
        #[cfg(feature = "ext-xmem")]
        id!("xmem-set-rom") => CommandState::enabled(mb.has_expansion::<bemu_ext_xmem::xmem::XMem>()),
        #[cfg(feature = "ext-xmem")]
        id!("xmem-boot-toggle") | id!("xmem-free-toggle") | id!("xmem-hidden-toggle") => CommandState {
            enabled: files && has_settings,
            checked: settings.is_some_and(|s| {
                let switches = xmem_switches(mb, &s.devices);
                match id {
                    id!("xmem-boot-toggle") => switches.boot,
                    id!("xmem-free-toggle") => switches.writable,
                    _ => !switches.readable,
                }
            }),
        },
        #[cfg(feature = "ext-xmem")]
        id!("expansion-xmass-toggle") => CommandState {
            enabled: files && has_settings,
            checked: mb.has_expansion::<bemu_ext_xmem::xmass::XMass>(),
        },
        // (only the machines it can be fitted in)
        #[cfg(feature = "ext-vortex")]
        id!("expansion-vortex-toggle") | id!("vortex-select-rom") => {
            let fitted = mb.has_expansion::<bemu_ext_vortex::vortex::VortexRam>();
            CommandState {
                enabled: fitted || (has_settings && bemu_ext_vortex::vortex::fits(mb.model(), mb.crtc_type()).is_ok()),
                checked: fitted && id == id!("expansion-vortex-toggle"),
            }
        }
        #[cfg(feature = "ext-vortex")]
        id!("vortex-rom-bos21") | id!("vortex-rom-bos10") => CommandState {
            enabled: has_settings,
            checked: settings.is_some_and(|s| {
                s.devices.vortex_rom.is_none() && s.devices.vortex_first_bos == (id == id!("vortex-rom-bos10"))
            }),
        },
        #[cfg(feature = "ext-vortex")]
        id!("vortex-ram-64") | id!("vortex-ram-128") | id!("vortex-ram-256") | id!("vortex-ram-320") | id!("vortex-ram-512") => {
            CommandState {
                enabled: has_settings,
                checked: settings.is_some_and(|s| Some(s.devices.vortex_kb) == vortex_kb(id)),
            }
        }
        #[cfg(feature = "ext-ulifac")]
        id!("expansion-ulifac-toggle") => CommandState {
            enabled: has_settings,
            checked: mb.has_expansion::<bemu_ext_ulifac::ulifac::Ulifac>(),
        },
        #[cfg(feature = "ext-ulifac")]
        id!("ulifac-set-rom")
        | id!("ulifac-select-usb")
        | id!("ulifac-select-firmware") => needs_settings,
        #[cfg(feature = "ext-ulifac")]
        id!("ulifac-serial-none") | id!("ulifac-serial-wifi") | id!("ulifac-serial-pc") | id!("ulifac-serial-tcp") => {
            use cards::UlifacSerial::{Connect, Listen, Pc, Wifi};
            let serial = settings.and_then(|s| s.devices.ulifac_serial.as_deref()).and_then(|serial| serial.parse().ok());
            let is = match serial {
                None => id!("ulifac-serial-none"),
                Some(Wifi) => id!("ulifac-serial-wifi"),
                Some(Pc(_)) => id!("ulifac-serial-pc"),
                Some(Listen(_) | Connect(_)) => id!("ulifac-serial-tcp"),
            };
            // (a page has no network, nor a folder)
            CommandState { enabled: has_settings && (files || is == id || id == id!("ulifac-serial-none")), checked: id == is }
        }
        #[cfg(feature = "ext-ulifac")]
        id!("ulifac-firmware-embedded") => {
            CommandState::enabled(settings.is_some_and(|s| s.devices.ulifac_firmware.is_some()))
        }
        #[cfg(feature = "ext-ulifac")]
        id!("ulifac-send-file") | id!("ulifac-receive-toggle") => {
            use bemu_ext_ulifac::ulifac::{FarEnd, Ulifac};
            let far = mb.expansion_port().and_then(|port| port.device::<Ulifac>()).map(Ulifac::far_end);
            CommandState {
                enabled: matches!(far, Some(FarEnd::Pc(_))),
                checked: matches!(far, Some(FarEnd::Pc(pc)) if pc.receives_files()) && id == id!("ulifac-receive-toggle"),
            }
        }
        #[cfg(feature = "ext-ulifac")]
        id!("ulifac-eject-usb") => CommandState::enabled(
            mb.expansion_port()
                .and_then(|port| port.device::<bemu_ext_ulifac::ulifac::Ulifac>())
                .is_some_and(|card| card.has_key()),
        ),
        // (the card's own, which a program of the CPC may have changed; the settings' with the card out)
        #[cfg(feature = "ext-ulifac")]
        id!("ulifac-ram-rom-toggle") | id!("ulifac-mode-rom32") | id!("ulifac-mode-dual") | id!("ulifac-lower-toggle") => {
            use bemu_ext_ulifac::ulifac::{Mode, RomMode, Ulifac};
            let card = mb.expansion_port().and_then(|port| port.device::<Ulifac>());
            let kept = settings.map(|s| &s.devices);
            let board = card.map_or(kept.is_some_and(|files| files.ulifac_board), |card| card.mode() != Mode::Ram);
            let dual = card.map_or(kept.is_some_and(|files| files.ulifac_dual), |card| card.rom_mode() == RomMode::Dual);
            let lower = card.map_or(kept.is_some_and(|files| files.ulifac_lower), Ulifac::lower);
            CommandState {
                enabled: has_settings,
                checked: match id {
                    id!("ulifac-ram-rom-toggle") => board,
                    id!("ulifac-lower-toggle") => lower,
                    _ => dual == (id == id!("ulifac-mode-dual")),
                },
            }
        }
        #[cfg(feature = "ext-ulifac")]
        id!("ulifac-reset") | id!("ulifac-pause") | id!("ulifac-disc-swap") => {
            CommandState::enabled(mb.has_expansion::<bemu_ext_ulifac::ulifac::Ulifac>())
        }
        #[cfg(feature = "ext-multiface")]
        id!("expansion-multiface-toggle") => expansion(mb.has_expansion::<bemu_ext_multiface::multiface::Multiface2>()),
        #[cfg(feature = "ext-multiface")]
        id!("expansion-imager-toggle") => expansion(mb.has_expansion::<bemu_ext_multiface::mirage::MirageImager>()),
        #[cfg(feature = "ext-multiface")]
        id!("multiface-select-rom") | id!("imager-select-rom") | id!("hackit-select-rom") => needs_settings,
        #[cfg(feature = "ext-multiface")]
        id!("expansion-hackit-toggle") => CommandState {
            enabled: has_settings,
            checked: mb.has_expansion::<bemu_ext_multiface::hackit::Hackit>(),
        },
        #[cfg(feature = "ext-multiface")]
        id!("hackit-switch-toggle") => {
            let card = mb.expansion_port().and_then(|port| port.device::<bemu_ext_multiface::hackit::Hackit>());
            CommandState { enabled: card.is_some(), checked: card.is_some_and(|card| card.is_on()) }
        }
        #[cfg(feature = "ext-multiface")]
        id!("multiface-stop") => {
            CommandState::enabled(mb.has_expansion::<bemu_ext_multiface::multiface::Multiface2>())
        }
        #[cfg(feature = "ext-multiface")]
        id!("imager-stop") => CommandState::enabled(mb.has_expansion::<bemu_ext_multiface::mirage::MirageImager>()),
        #[cfg(feature = "ext-play2cpc")]
        id!("expansion-play2cpc-toggle") => expansion(mb.has_expansion::<bemu_core::sound_cards::Play2Cpc>()),
        #[cfg(feature = "ext-play2cpc")]
        id!("play2cpc-select-cartridge") => CommandState::enabled(!mb.model().is_plus()),
        #[cfg(feature = "ext-play2cpc")]
        id!("play2cpc-eject") => {
            let card = mb.expansion_port().and_then(|port| port.device::<bemu_core::sound_cards::Play2Cpc>());
            CommandState::enabled(card.is_some_and(|card| card.cartridge().is_some()))
        }
        #[cfg(feature = "ext-speech")]
        id!("expansion-ssa1-toggle") => expansion(mb.has_expansion::<bemu_core::sound_cards::Ssa1>()),
        #[cfg(feature = "ext-speech")]
        id!("expansion-dk-speech-toggle") => expansion(mb.has_expansion::<bemu_core::sound_cards::DkSpeech>()),
        #[cfg(feature = "ext-speech")]
        id!("expansion-techni-musique-toggle") => expansion(mb.has_expansion::<bemu_core::sound_cards::TechniMusique>()),
        #[cfg(feature = "ext-nova")]
        id!("expansion-nova-toggle") => CommandState {
            enabled: true,
            checked: mb.has_expansion::<bemu_ext_nova::nova::Nova>(),
        },
        #[cfg(feature = "ext-nova")]
        id!("nova-select-file") => CommandState::enabled(files),
        id!("expansion-dmp2000-toggle") => CommandState::checked(has_dmp2000(mb)),
        id!("printer-realtime-toggle") => match mb
            .printer_port()
            .and_then(|p| p.device_as::<bemu_ext_dmp2000::dmp2000::Dmp2000>())
        {
            Some(printer) => CommandState::checked(printer.realtime()),
            None => CommandState::DISABLED,
        },
        id!("printer-select-rom") => CommandState::enabled(has_dmp2000(mb)),
        id!("printer-save-printout") => {
            CommandState::enabled(has_dmp2000(mb) && target.can(&HostRequest::SavePrintout))
        }
        #[cfg(feature = "ext-digiblaster")]
        id!("expansion-digiblaster-toggle") => {
            CommandState::checked(on_printer_port::<bemu_core::sound_cards::Digiblaster>(mb).is_some())
        }
        #[cfg(feature = "ext-link")]
        id!("expansion-vn96-toggle") => CommandState::checked(on_printer_port::<bemu_ext_link::Vn96>(mb).is_some()),
        #[cfg(feature = "ext-link")]
        id!("expansion-link-cable-toggle") => CommandState::checked(on_printer_port::<bemu_ext_link::CableEnd>(mb).is_some()),
        #[cfg(feature = "ext-link")]
        id!("vn96-switch-toggle") => {
            let device = on_printer_port::<bemu_ext_link::Vn96>(mb);
            CommandState { enabled: device.is_some(), checked: device.is_some_and(|device| device.is_on()) }
        }
        #[cfg(feature = "ext-link-net")]
        id!("link-host") | id!("link-host-internet") => {
            CommandState::enabled(is_linkable(mb) && target.can(&HostRequest::LinkHost { port: 0, internet: false }))
        }
        #[cfg(feature = "ext-link-net")]
        id!("link-join") => CommandState::enabled(is_linkable(mb) && target.can(&HostRequest::LinkJoin(String::new()))),
        #[cfg(feature = "ext-link-net")]
        id!("link-leave") => CommandState::enabled(target.can(&HostRequest::LinkLeave)),
        #[cfg(feature = "ext-digiblaster")]
        id!("expansion-amdrum-toggle") => CommandState::checked(mb.has_expansion::<bemu_core::sound_cards::AmDrum>()),
        #[cfg(feature = "ext-playcity")]
        id!("expansion-playcity-toggle") => {
            CommandState::checked(mb.has_expansion::<bemu_core::sound_cards::PlayCity>())
        }
        id!("joystick-amx-mouse-toggle") => {
            CommandState::checked(mb.has_joystick_port::<bemu_core::mice::AmxMouse>())
        }
        id!("joystick-gunstick-toggle") => {
            CommandState::checked(mb.has_joystick_port::<bemu_core::mice::Gunstick>())
        }
        id!("expansion-multiplay-toggle") => CommandState::checked(mb.has_expansion::<bemu_core::mice::MultiPlay>()),
        id!("multiplay-mouse-a-toggle") | id!("multiplay-mouse-b-toggle") => {
            let port = usize::from(id == id!("multiplay-mouse-b-toggle"));
            let card = mb.expansion_port().and_then(|port| port.device::<bemu_core::mice::MultiPlay>());
            CommandState { enabled: card.is_some(), checked: card.is_some_and(|card| card.mice()[port]) }
        }
        id!("expansion-kempston-mouse-toggle") => {
            CommandState::checked(mb.has_expansion::<bemu_core::mice::KempstonMouse>())
        }
        #[cfg(feature = "ext-willy")]
        id!("willy-opl3-toggle") => expansion(mb.has_expansion::<bemu_ext_willy::willy::Opl3Lpt>()),
        #[cfg(feature = "ext-willy")]
        id!("willy-s2p-toggle") => expansion(mb.has_expansion::<bemu_ext_willy::willy::S2p>()),
        #[cfg(feature = "ext-willy")]
        id!("willy-opl3-set-address") | id!("willy-s2p-select-soundfont") | id!("willy-s2p-set-address") => {
            needs_settings
        }
        #[cfg(feature = "ext-booster")]
        id!("booster-none") | id!("booster-plus") | id!("booster-mini") => {
            use bemu_ext_booster::booster::{Booster, Model};
            let model = mb
                .expansion_port()
                .and_then(|p| p.device::<Booster>())
                .map(Booster::model);
            CommandState {
                enabled: id == id!("booster-none") || has_settings,
                checked: match id {
                    id!("booster-none") => model.is_none(),
                    id!("booster-plus") => model == Some(Model::BoosterPlus),
                    _ => model == Some(Model::MiniBooster),
                },
            }
        }
        #[cfg(feature = "ext-booster")]
        id!("booster-set-uart")
        | id!("booster-select-eeprom")
        | id!("booster-select-flash")
        | id!("booster-select-adc") => CommandState::enabled(
            has_settings && files && mb.has_expansion::<bemu_ext_booster::booster::Booster>(),
        ),
        _ => return None,
    })
}

/// The slots the C4CPC's four switches choose.
#[cfg(feature = "ext-c4cpc")]
const C4CPC_SLOTS: &[(&str, &str)] = &[
    ("0", "0: all off"),
    ("1", "1: switch 1"),
    ("2", "2: switch 2"),
    ("3", "3: switches 1, 2"),
    ("4", "4: switch 3"),
    ("5", "5: switches 1, 3"),
    ("6", "6: switches 2, 3"),
    ("7", "7: switches 1, 2, 3"),
    ("8", "8: switch 4"),
    ("9", "9: switches 1, 4"),
    ("A", "A: switches 2, 4"),
    ("B", "B: switches 1, 2, 4"),
    ("C", "C: switches 3, 4"),
    ("D", "D: switches 1, 3, 4"),
    ("E", "E: switches 2, 3, 4"),
    ("F", "F: all on, the menu on the card it is sold with"),
];

/// The C4CPC, in the cartridge slot: put in with its card, taken out, its switches, its button.
#[cfg(feature = "ext-c4cpc")]
fn c4cpc(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    use bemu_ext_c4cpc::c4cpc::C4Cpc;
    let id = command.id;
    let absent = || CommandError::Unavailable("no C4CPC in the cartridge slot".into());
    let plugged = target.motherboard().cartridge_device::<C4Cpc>().is_some();
    match id {
        id!("c4cpc-set-switches") => {
            let arg = arg!(command, "The C4CPC's switches", ArgKind::Choice(C4CPC_SLOTS));
            let text = arg.text();
            let slot = bemu_base::numbers::parse_in(&text, 16)
                .filter(|slot| *slot < 16)
                .map(|slot| slot as u8)
                .ok_or_else(|| CommandError::Invalid("a slot from 0 to F".into()))?;
            let mb = target.motherboard_mut();
            mb.cartridge_device_mut::<C4Cpc>().ok_or_else(absent)?.set_switches(slot);
            settings(target)?.devices.c4cpc_switches = Some(slot);
            said(format!("the C4CPC's switches on slot {slot:X}: its reset button loads it"))
        }
        id!("c4cpc-button") => {
            if !plugged {
                return Err(absent());
            }
            let mb = target.motherboard_mut();
            mb.power_on_cartridge_device().map_err(failed)?;
            mb.restart();
            said(c4cpc_holds(mb))
        }
        id!("c4cpc-start") => {
            if !plugged {
                return Err(absent());
            }
            let title = "A cartridge of the C4CPC's card, from its root (/_C4CPC/F/Games/game.cpr)";
            let file = arg!(command, title, ArgKind::Text).text();
            let mb = target.motherboard_mut();
            let c4cpc = mb.cartridge_device_mut::<C4Cpc>().ok_or_else(absent)?;
            let cartridge = c4cpc.start(&file).map_err(failed)?;
            mb.fill_cartridge_device(cartridge);
            mb.restart();
            said(c4cpc_holds(mb))
        }
        id!("c4cpc-remove") | id!("expansion-c4cpc-toggle") if plugged => {
            let mb = target.motherboard_mut();
            mb.insert_cartridge(None);
            mb.restart();
            said("the C4CPC is taken out")
        }
        id!("c4cpc-remove") => Err(absent()),
        _ => {
            // (plugged back in: the card and the switches it had)
            let mut known = devices(target)?;
            let card = match known.c4cpc.take() {
                Some(card) if id == id!("expansion-c4cpc-toggle") && command.arg.is_none() => card,
                _ => {
                    let title = "The C4CPC's micro SD card, a folder";
                    arg!(command, title, ArgKind::Folder).path()?
                }
            };
            known.c4cpc = Some(card.clone());
            let c4cpc = cards::c4cpc(&known).map_err(failed)?;
            let mb = target.motherboard_mut();
            if !mb.model().is_plus() {
                mb.change_model(CpcModel::Cpc6128Plus);
            }
            mb.plug_cartridge_device(Box::new(c4cpc)).map_err(failed)?;
            mb.restart();
            let holds = c4cpc_holds(mb);
            let settings = settings(target)?;
            settings.devices.c4cpc = Some(card);
            // (it takes the place of the cartridge that was there)
            settings.media.cartridge = None;
            said(holds)
        }
    }
}

#[cfg(feature = "ext-c4cpc")]
fn c4cpc_holds(mb: &Motherboard) -> String {
    let c4cpc = mb.cartridge_device::<bemu_ext_c4cpc::c4cpc::C4Cpc>();
    let file = c4cpc.and_then(|c4cpc| c4cpc.loaded()).and_then(|file| file.file_name());
    match file {
        Some(file) => format!("the C4CPC: {}", file.to_string_lossy()),
        None => "the C4CPC: nothing to start at the top of its slot, choose a cartridge in File > C4CPC > Window"
            .to_owned(),
    }
}

/// The firmware downloaded to a PicoGX's card that has none; an error when that is left to the
/// background.
#[cfg(feature = "ext-picogx")]
fn picogx_firmware(card: std::path::PathBuf) -> Result<Result<Option<&'static str>, String>, CommandError> {
    use bemu_ext_picogx::picogx::PicoGx;
    let fetched = crate::background::prepared("the PicoGX's firmware", move || {
        let picogx = PicoGx::open(&card)?;
        if !picogx.has_firmware() {
            crate::background::may_download()?;
        }
        picogx.fetch_firmware()
    });
    match fetched {
        Err(e) if crate::background::awaited() => Err(CommandError::Unavailable(e)),
        fetched => Ok(fetched),
    }
}

/// The PicoGX, in the cartridge slot: put in with its card, taken out, its menu, a cartridge.
#[cfg(feature = "ext-picogx")]
fn picogx(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    use bemu_ext_picogx::picogx::PicoGx;
    let id = command.id;
    let absent = || CommandError::Unavailable("no PicoGX in the cartridge slot".into());
    let plugged = target.motherboard().cartridge_device::<PicoGx>().is_some();
    match id {
        id!("picogx-remove") | id!("picogx-menu") | id!("picogx-start") if !plugged => Err(absent()),
        id!("picogx-menu") => {
            let mb = target.motherboard_mut();
            let card = mb.cartridge_device::<PicoGx>().ok_or_else(absent)?.card().to_owned();
            let fetched = picogx_firmware(card)?;
            mb.power_on_cartridge_device().map_err(failed)?;
            mb.restart();
            said(picogx_holds(mb, fetched))
        }
        id!("picogx-start") => {
            let title = "A cartridge of the PicoGX's card, from its root (Games/game.cpr)";
            let file = arg!(command, title, ArgKind::Text).text();
            let mb = target.motherboard_mut();
            let picogx = mb.cartridge_device_mut::<PicoGx>().ok_or_else(absent)?;
            let cartridge = picogx.start(&file).map_err(failed)?;
            mb.fill_cartridge_device(cartridge);
            mb.restart();
            said(picogx_holds(mb, Ok(None)))
        }
        id!("picogx-remove") | id!("expansion-picogx-toggle") if plugged => {
            let mb = target.motherboard_mut();
            mb.insert_cartridge(None);
            mb.restart();
            said("the PicoGX is taken out")
        }
        _ => {
            // (plugged back in: the card it had)
            let card = match devices(target)?.picogx {
                Some(card) if id == id!("expansion-picogx-toggle") && command.arg.is_none() => card,
                _ => arg!(command, "The PicoGX's micro SD card, a folder", ArgKind::Folder).path()?,
            };
            let picogx = PicoGx::open(&card).map_err(failed)?;
            let fetched = picogx_firmware(card.clone())?;
            let mb = target.motherboard_mut();
            if !mb.model().is_plus() {
                mb.change_model(CpcModel::Cpc6128Plus);
            }
            mb.plug_cartridge_device(Box::new(picogx)).map_err(failed)?;
            mb.restart();
            let holds = picogx_holds(mb, fetched);
            let settings = settings(target)?;
            settings.devices.picogx = Some(card);
            // (it takes the place of the cartridge that was there)
            settings.media.cartridge = None;
            said(holds)
        }
    }
}

/// The X-MEM's switches: the card's (a snapshot may have moved them), those it will have while it
/// is out.
#[cfg(feature = "ext-xmem")]
fn xmem_switches(mb: &Motherboard, files: &crate::commands::DeviceFiles) -> bemu_ext_xmem::xmem::Switches {
    use bemu_ext_xmem::xmem::{Switches, XMem};
    let card = mb.expansion_port().and_then(|port| port.device::<XMem>());
    card.map_or(
        Switches { boot: files.xmem_boot, writable: files.xmem_free, readable: !files.xmem_hidden },
        XMem::switches,
    )
}

/// The X-MEM: plugged with its flash and 512K of RAM, its switches, its ROMs.
#[cfg(feature = "ext-xmem")]
fn xmem(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    use bemu_ext_xmem::xmem::{Switches, XMem, BASIC, FIRMWARE, PLACES};
    const RAM_KB: usize = cards::XMEM_RAM_KB;
    let id = command.id;
    let plugged = target.motherboard().has_expansion::<XMem>();
    match id {
        id!("xmem-set-rom") => {
            if !plugged {
                return Err(CommandError::Unavailable("no X-MEM: plug it (Machine > Expansions)".into()));
            }
            let title = "A ROM of the X-MEM: PLACE=FILE (5=game.rom, 7=firmware.rom; 5=none erases it)";
            let text = arg!(command, title, ArgKind::Text).text();
            // the file chosen for the place asked (`5=`, below)
            let asked = target.settings_mut().and_then(|settings| settings.devices.xmem_place.take());
            let (place, file) = slot_and_file(&text, asked)
                .ok_or_else(|| CommandError::Invalid("PLACE=FILE, a place from 0 to 31".into()))?;
            if place >= PLACES {
                return Err(CommandError::Invalid(format!("{place}: a place from 0 to 31")));
            }
            let rom = match file.trim() {
                "" => {
                    settings(target)?.devices.xmem_place = Some(place);
                    return ask(id, "ROM file", ArgKind::OpenFile(ROMS));
                }
                "none" => None,
                file => match cro::rom_or_question(id, &format!("{place}="), file) {
                    Ok(rom) => Some(rom),
                    Err(answer) => return answer,
                },
            };
            let mut rom = rom.as_deref();
            // the card's firmware is one file with its BASIC
            let mut basic = None;
            if let (FIRMWARE, Some(both)) = (place, rom.filter(|rom| rom.len() == 0x8000)) {
                (rom, basic) = (Some(&both[..0x4000]), Some(&both[0x4000..]));
            }
            rom = match rom {
                // an AMSDOS header, as before any ROM
                Some(rom) if rom.len() == 0x4080 => Some(&rom[0x80..]),
                Some(rom) if rom.len() > 0x4000 => {
                    return Err(CommandError::Invalid(format!("a ROM is 16K at most, not {} bytes", rom.len())))
                }
                rom => rom,
            };
            let mb = target.motherboard_mut();
            let card = mb.expansion_port_mut().and_then(|port| port.device_mut::<XMem>());
            let card = card.ok_or_else(|| failed("no X-MEM"))?;
            card.set_rom(place, rom);
            if basic.is_some() {
                card.set_rom(BASIC, basic);
            }
            card.save().map_err(failed)?;
            said(match rom {
                Some(_) if basic.is_some() => format!("the X-MEM's firmware and its BASIC: {}", file.trim()),
                Some(_) => format!("the X-MEM's place {place}: {}. Reset the CPC to have it found", file.trim()),
                None => format!("the X-MEM's place {place} is erased"),
            })
        }
        id!("xmem-boot-toggle") | id!("xmem-free-toggle") | id!("xmem-hidden-toggle") => {
            let files = devices(target)?;
            let now = xmem_switches(target.motherboard(), &files);
            let files = &mut settings(target)?.devices;
            (files.xmem_boot, files.xmem_free, files.xmem_hidden) = (now.boot, now.writable, !now.readable);
            let (switch, on, off) = match id {
                id!("xmem-boot-toggle") => (&mut files.xmem_boot, "its own firmware starts", "the machine's firmware starts"),
                id!("xmem-free-toggle") => (&mut files.xmem_free, "its flash can be written", "its flash is locked"),
                _ => (&mut files.xmem_hidden, "its ROMs are hidden", "its ROMs are seen"),
            };
            *switch = !*switch;
            let what = if *switch { on } else { off };
            let switches =
                Switches { boot: files.xmem_boot, writable: files.xmem_free, readable: !files.xmem_hidden };
            let mb = target.motherboard_mut();
            if let Some(card) = mb.expansion_port_mut().and_then(|port| port.device_mut::<XMem>()) {
                card.set_switches(switches);
                // (the firmware changes under the program)
                if id != id!("xmem-free-toggle") {
                    mb.restart();
                }
            }
            said(format!("the X-MEM: {what}"))
        }
        id!("expansion-xmem-toggle") if plugged => {
            let mb = target.motherboard_mut();
            mb.unplug_expansion::<XMem>();
            // its RAM goes with it
            if mb.total_ram_kb() == RAM_KB {
                // (but not the ULIfAC's)
                #[cfg(feature = "ext-ulifac")]
                cards::fit_ulifac_ram(mb).map_err(failed)?;
                #[cfg(not(feature = "ext-ulifac"))]
                mb.set_total_ram_kb(None).map_err(failed)?;
            }
            mb.restart();
            said("the X-MEM is unplugged")
        }
        _ => {
            // (plugged again: the flash it had)
            let file = match devices(target)?.xmem {
                Some(file) if id == id!("expansion-xmem-toggle") && command.arg.is_none() => file,
                _ => {
                    let title = "The file that keeps the X-MEM's flash (512K)";
                    arg!(command, title, ArgKind::SaveFile(&["rom", "bin"], "xmem.rom")).path()?
                }
            };
            let mut files = devices(target)?;
            files.xmem = Some(file.clone());
            let mb = target.motherboard_mut();
            // (the one there keeps its flash before the new one reads it)
            if let Some(card) = mb.expansion_port_mut().and_then(|port| port.device_mut::<XMem>()) {
                card.save().map_err(failed)?;
            }
            replug(mb, cards::xmem(&files))?;
            if mb.total_ram_kb() < RAM_KB {
                mb.set_total_ram_kb(Some(RAM_KB)).map_err(failed)?;
            }
            mb.restart();
            settings(target)?.devices.xmem = Some(file);
            said("the X-MEM is plugged, with 512K of RAM")
        }
    }
}

/// The X-MASS: plugged with its disc.
#[cfg(feature = "ext-xmem")]
fn xmass(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    use bemu_ext_xmem::xmass::XMass;
    let id = command.id;
    if id == id!("expansion-xmass-toggle") && target.motherboard().has_expansion::<XMass>() {
        target.motherboard_mut().unplug_expansion::<XMass>();
        return said("the X-MASS is unplugged");
    }
    let file = match devices(target)?.xmass {
        Some(file) if id == id!("expansion-xmass-toggle") && command.arg.is_none() => file,
        _ => {
            let title = "The file that is the X-MASS's disc";
            arg!(command, title, ArgKind::SaveFile(&["img", "ima", "bin"], "xmass.img")).path()?
        }
    };
    let mut files = devices(target)?;
    files.xmass = Some(file);
    replug(target.motherboard_mut(), cards::xmass(&files))?;
    settings(target)?.devices = files;
    said("the X-MASS is plugged")
}

#[cfg(feature = "ext-albireo")]
fn albireo_has_mouse(mb: &Motherboard) -> bool {
    let board = mb.expansion_port().and_then(|port| port.device::<bemu_ext_albireo::ch376::Albireo>());
    board.is_some_and(|board| board.has_mouse())
}

/// A drive made a Gotek, its USB key put in and taken out, its buttons: what comes after
/// `drive-a-` in the command's name is `action`.
#[cfg(feature = "ext-gotek")]
pub(super) fn gotek(
    command: &Command,
    action: &str,
    drive: FdcDrive,
    target: &mut dyn CommandTarget,
) -> CommandResult {
    use bemu_ext_gotek::gotek::{plug, Gotek};
    if action == "gotek-window" {
        let view = View::opened_by(command.id.as_str()).ok_or(CommandError::Unsupported)?;
        return host(target, HostRequest::Open(view));
    }
    let has_key = target.motherboard().fdc().device::<Gotek>(drive).is_some();
    let noted = |target: &dyn CommandTarget| target.settings()?.devices.gotek[drive as usize].clone();
    // (a disc the host put in place of the Gotek's)
    target.motherboard_mut().save_modified_discs();
    match action {
        "gotek" if has_key => done(),
        "gotek" => {
            target.motherboard_mut().fdc_mut().set_drive_kind(drive, DriveKind::Gotek);
            // (the key it had)
            if let Some(key) = noted(target).filter(|_| target.has_file_system()) {
                if let Err(e) = plug(target.motherboard_mut().fdc_mut(), drive, &key) {
                    return said(format!("drive {drive:?}: a Gotek without its USB key: {e}"));
                }
                leave_drive(target, drive)?;
            }
            said(gotek_shows(target.motherboard(), drive))
        }
        "gotek-key" | "gotek-image" => {
            // (either takes both, given by name)
            let kind = match action {
                "gotek-image" => ArgKind::OpenFile(&["img", "ima", "bin", "fat"]),
                _ => ArgKind::Folder,
            };
            let key = arg!(command, "The Gotek's USB key: a folder, or the image of a FAT disc", kind).path()?;
            plug(target.motherboard_mut().fdc_mut(), drive, &key).map_err(failed)?;
            leave_drive(target, drive)?;
            settings(target)?.devices.gotek[drive as usize] = Some(key);
            said(gotek_shows(target.motherboard(), drive))
        }
        _ if !has_key => Err(CommandError::Unavailable(gotek_shows(target.motherboard(), drive))),
        "gotek-key-remove" => {
            target.motherboard_mut().fdc_mut().unplug_device(drive);
            leave_drive(target, drive)?;
            if let Some(settings) = target.settings_mut() {
                settings.devices.gotek[drive as usize] = None;
            }
            said(gotek_shows(target.motherboard(), drive))
        }
        "gotek-next" | "gotek-previous" | "gotek-first" | "gotek-show-file" => {
            let file = match action {
                "gotek-show-file" => {
                    let title = "A disc image of the Gotek's key, from its root (Games/game.dsk)";
                    Some(arg!(command, title, ArgKind::Text).text())
                }
                _ => None,
            };
            let press = |gotek: &mut Gotek| match (action, &file) {
                (_, Some(file)) => gotek.show_file(file),
                ("gotek-first", _) => {
                    gotek.select(0);
                    Ok(())
                }
                _ => {
                    gotek.step(action == "gotek-next");
                    Ok(())
                }
            };
            let pressed = target.motherboard_mut().fdc_mut().with_device(drive, press);
            pressed.unwrap_or(Ok(())).map_err(failed)?;
            leave_drive(target, drive)?;
            said(gotek_shows(target.motherboard(), drive))
        }
        _ => Err(CommandError::Unknown(command.id.to_string())),
    }
}

/// A build without the Gotek's key: the drive is as fast as one, its discs are the host's.
#[cfg(not(feature = "ext-gotek"))]
pub(super) fn gotek(_: &Command, action: &str, drive: FdcDrive, target: &mut dyn CommandTarget) -> CommandResult {
    if action != "gotek" {
        return Err(CommandError::Unsupported);
    }
    target.motherboard_mut().fdc_mut().set_drive_kind(drive, DriveKind::Gotek);
    done()
}

/// The disc the host had put in `drive` is not there any more, unless it stayed.
pub(super) fn leave_drive(target: &mut dyn CommandTarget, drive: FdcDrive) -> CommandResult {
    let fdc = target.motherboard().fdc();
    if !fdc.has_disk(drive) || fdc.keeps_device_disc(drive) {
        target.motherboard_mut().set_disc_file(drive, None);
        if let Some(settings) = target.settings_mut() {
            settings.media.disc_removed(drive as usize);
        }
    }
    done()
}

/// What the Gotek shows.
#[cfg(feature = "ext-gotek")]
fn gotek_shows(mb: &Motherboard, drive: FdcDrive) -> String {
    let Some(gotek) = mb.fdc().device::<bemu_ext_gotek::gotek::Gotek>(drive) else {
        return format!("drive {drive:?}: a Gotek without a USB key (File > Drive {drive:?} > Gotek)");
    };
    let digits = gotek.display();
    match (gotek.shown().and_then(|file| file.file_name()), gotek.error()) {
        (_, Some(error)) => format!("the Gotek in drive {drive:?}: {digits}, {error}"),
        (Some(file), _) => format!("the Gotek in drive {drive:?}: {digits}, {}", file.to_string_lossy()),
        (None, _) => format!("the Gotek in drive {drive:?}: {digits}, no disc"),
    }
}

/// What is in the PicoGX, and what became of the download of its firmware.
#[cfg(feature = "ext-picogx")]
fn picogx_holds(mb: &Motherboard, fetched: Result<Option<&str>, String>) -> String {
    let picogx = mb.cartridge_device::<bemu_ext_picogx::picogx::PicoGx>();
    let file = picogx.and_then(|picogx| picogx.last()).and_then(|file| file.file_name());
    let holds = match file {
        _ if picogx.is_some_and(|picogx| picogx.in_menu()) => "the PicoGX: its menu".to_owned(),
        Some(file) => format!("the PicoGX: {}", file.to_string_lossy()),
        None => "the PicoGX: no menu without its firmware on the card, choose a cartridge in File > PicoGX > Window"
            .to_owned(),
    };
    match fetched {
        Ok(None) => holds,
        Ok(Some(file)) => format!("{holds} ({file} downloaded to its card)"),
        Err(e) => format!("{holds} (its firmware was not downloaded: {e})"),
    }
}
