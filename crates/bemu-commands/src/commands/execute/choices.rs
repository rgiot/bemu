//! The radio families of the menus: the items of one submenu, `<prefix><choice>`, each family
//! what its choice does and when a choice is available or chosen, side by side.

use super::*;
use bemu_core::motherboard::Precision;

/// A family: its id prefix, what a choice (the id's rest) does, how a choice shows.
pub(super) struct Family {
    pub prefix: &'static str,
    run: fn(&str, &str, &mut dyn CommandTarget) -> CommandResult,
    state: fn(&str, &str, &StateCx) -> CommandState,
}

/// The choice `id` of its family, run: `None` when `id` is no family's.
pub(super) fn run(id: &str, target: &mut dyn CommandTarget) -> Option<CommandResult> {
    let family = FAMILIES.iter().find(|f| id.starts_with(f.prefix))?;
    Some((family.run)(id, &id[family.prefix.len()..], target))
}

/// How the choice `id` of its family shows: `None` when `id` is no family's.
pub(super) fn state(id: &str, cx: &StateCx) -> Option<CommandState> {
    let family = FAMILIES.iter().find(|f| id.starts_with(f.prefix))?;
    Some((family.state)(id, &id[family.prefix.len()..], cx))
}

pub(super) static FAMILIES: &[Family] = &[
    Family {
        prefix: "machine-crtc-",
        run: machine_crtc_run,
        state: machine_crtc_state,
    },
    Family {
        prefix: "machine-precision-",
        run: machine_precision_run,
        state: machine_precision_state,
    },
    Family {
        prefix: "machine-platform-",
        run: machine_platform_run,
        state: machine_platform_state,
    },
    Family {
        prefix: "machine-brand-",
        run: machine_brand_run,
        state: machine_brand_state,
    },
    Family {
        prefix: "machine-ram-",
        run: machine_ram_run,
        state: machine_ram_state,
    },
    Family {
        prefix: "speed-",
        run: speed_run,
        state: speed_state,
    },
    Family {
        prefix: "video-rendering-",
        run: video_rendering_run,
        state: video_rendering_state,
    },
    Family {
        prefix: "printer-charset-",
        run: printer_charset_run,
        state: printer_charset_state,
    },
    Family {
        prefix: "keyboard-host-layout-",
        run: keyboard_host_layout_run,
        state: keyboard_host_layout_state,
    },
    Family {
        prefix: "ui-theme-",
        run: ui_theme_run,
        state: ui_theme_state,
    },
    Family {
        prefix: "restore-",
        run: restore_run,
        state: restore_state,
    },
    Family {
        prefix: "rom-set-",
        run: rom_set_run,
        state: rom_set_state,
    },
];

// machine-crtc-*

/// The end of a CRTC's menu id: its type number, `1b` for the 1B (`machine-crtc-1` is the 1A, as
/// before the two were told apart).
pub(crate) fn crtc_choice(crtc: CrtcType) -> String {
    match crtc {
        CrtcType::Crtc1B => "1b".to_owned(),
        _ => crtc.number().to_string(),
    }
}

fn machine_crtc_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    let crtc: CrtcType = rest.parse().map_err(|_| CommandError::Unknown(id.into()))?;
    target
        .motherboard_mut()
        .change_crtc(crtc)
        .map_err(CommandError::Unavailable)?;
    said(format!("CRTC {crtc}"))
}

fn machine_crtc_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    let StateCx { mb, .. } = *cx;
    let crtc: CrtcType = rest.parse().unwrap_or_default();
    CommandState {
        // CRTC 3 is a CPC+'s, which has no other; no 664 was made on the cost-down board
        // (CRTC 4, see `bemu_chips::video::mounts`)
        enabled: mb.model().is_plus() == (crtc == CrtcType::Crtc3)
            && !(mb.model() == CpcModel::Cpc664 && crtc == CrtcType::Crtc4),
        checked: mb.crtc_type() == crtc,
    }
}

// machine-precision-*

fn machine_precision_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    let precision: Precision = rest.parse().map_err(|_| CommandError::Unknown(id.into()))?;
    let motherboard = target.motherboard_mut();
    motherboard.set_precision(precision);
    said(format!("Precision: {}", motherboard.precision_shown()))
}

fn machine_precision_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    let StateCx { mb, .. } = *cx;
    CommandState::checked(rest.parse() == Ok(mb.precision()))
}

// machine-platform-*
fn machine_platform_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    let (_, model) = PLATFORMS
        .iter()
        .find(|(name, _)| *name == rest)
        .ok_or_else(|| CommandError::Unknown(id.into()))?;
    target.motherboard_mut().change_model(*model);
    #[cfg(feature = "ext-ulifac")]
    crate::commands::cards::ulifac_model_changed(target.motherboard_mut()).map_err(CommandError::Failed)?;
    said(model.name())
}

fn machine_platform_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    let StateCx { mb, .. } = *cx;
    CommandState::checked(
        PLATFORMS
            .iter()
            .any(|(n, m)| *n == rest && *m == mb.model()),
    )
}

// machine-brand-*
fn machine_brand_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    let rest = if rest == "lsp" { "lsp" } else { rest };
    let (_, brand) = BRANDS
        .iter()
        .find(|(name, _)| *name == rest)
        .ok_or_else(|| CommandError::Unknown(id.into()))?;
    target.motherboard_mut().ppi_mut().set_brand(*brand);
    said("brand changed: the firmware shows it at its next reset")
}

fn machine_brand_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    let StateCx { mb, .. } = *cx;
    CommandState::checked(
        BRANDS
            .iter()
            .any(|(n, b)| *n == rest && *b == mb.ppi().brand()),
    )
}

// machine-ram-*
fn machine_ram_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    let kb = match rest {
        "default" => None,
        kb => Some(
            kb.parse::<usize>()
                .map_err(|_| CommandError::Unknown(id.into()))?,
        ),
    };
    target
        .motherboard_mut()
        .set_total_ram_kb(kb)
        .map_err(CommandError::Invalid)?;
    said(format!("{}K of RAM", total_ram_kb(target.motherboard())))
}

fn machine_ram_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    let StateCx { mb, .. } = *cx;
    let total = total_ram_kb(mb);
    let own = model_ram_kb(mb.model());
    // a 6128's own 128K is banked by its Gate Array: it cannot have less
    let below_own = rest.parse::<usize>().is_ok_and(|kb| kb < own);
    CommandState {
        enabled: !below_own,
        checked: match rest {
            "default" => total == own,
            kb => kb.parse() == Ok(total) && total != own,
        },
    }
}

// restore-*
const RESTORES: &[(&str, crate::commands::RestoreMode)] = &[
    ("off", crate::commands::RestoreMode::Off),
    ("media", crate::commands::RestoreMode::Media),
    ("autorun", crate::commands::RestoreMode::Autorun),
    ("state", crate::commands::RestoreMode::State),
];

fn restore_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    let (_, mode) = RESTORES
        .iter()
        .find(|(name, _)| *name == rest)
        .ok_or_else(|| CommandError::Unknown(id.into()))?;
    settings(target)?.restore = *mode;
    done()
}

fn restore_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    // the last session is kept in files: not in a page
    match cx.settings {
        Some(s) if cx.target.has_file_system() => CommandState::checked(
            RESTORES.iter().any(|(n, mode)| *n == rest && *mode == s.restore),
        ),
        _ => CommandState::DISABLED,
    }
}

// speed-*
fn speed_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    // F10: the maximum speed, or back to real time
    if rest == "max-toggle" {
        let settings = settings(target)?;
        settings.speed = if settings.speed == Speed::Max {
            Speed::Factor(1.0)
        } else {
            Speed::Max
        };
        return done();
    }
    let (_, speed) = SPEEDS
        .iter()
        .find(|(name, _)| *name == rest)
        .ok_or_else(|| CommandError::Unknown(id.into()))?;
    settings(target)?.speed = *speed;
    done()
}

fn speed_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    let StateCx { settings, .. } = *cx;
    if rest == "max-toggle" {
        return cx.toggle(settings.is_some_and(|s| s.speed == Speed::Max));
    }
    match settings {
        Some(s) => CommandState::checked(
            SPEEDS
                .iter()
                .any(|(n, speed)| *n == rest && *speed == s.speed),
        ),
        None => CommandState::DISABLED,
    }
}

// video-rendering-*
fn video_rendering_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    let panel = target.has_flat_panel();
    let plus = target.motherboard().model().is_plus();
    let settings = settings(target)?;
    settings.display = match rest {
        "lcd" if !panel => return Err(CommandError::Unsupported),
        "next" => match settings.display.next() {
            DisplayMode::Lcd if !panel => DisplayMode::Lcd.next(),
            next => next,
        },
        name => RENDERINGS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, mode)| *mode)
            .ok_or_else(|| CommandError::Unknown(id.into()))?,
    };
    // chosen for this machine
    settings.display_plus = Some(plus);
    // a CRT is seen through its curved glass (a flat panel has none)
    if matches!(settings.display, DisplayMode::Crt(_)) {
        settings.curvature = 1.0;
    }
    done()
}

fn video_rendering_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    let StateCx {
        target, settings, ..
    } = *cx;
    match settings {
        Some(_) if rest == "next" => CommandState::enabled(!target.is_recording(Recording::Video)),
        Some(_) if rest == "lcd" && !target.has_flat_panel() => CommandState::DISABLED,
        Some(s) => CommandState::checked(
            RENDERINGS
                .iter()
                .any(|(n, m)| *n == rest && *m == s.display),
        ),
        None => CommandState::DISABLED,
    }
}

// printer-charset-*
fn printer_charset_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    let set = PRINTER_CHARSETS
        .iter()
        .position(|name| *name == rest)
        .ok_or_else(|| CommandError::Unknown(id.into()))?;
    dmp2000_mut(target.motherboard_mut())?.set_international_set(set as u8);
    done()
}

fn printer_charset_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    let StateCx { mb, .. } = *cx;
    let printer = mb
        .printer_port()
        .and_then(|p| p.device_as::<bemu_ext_dmp2000::dmp2000::Dmp2000>());
    match printer {
        Some(printer) => CommandState::checked(
            PRINTER_CHARSETS.get(usize::from(printer.international_set())) == Some(&rest),
        ),
        None => CommandState::DISABLED,
    }
}

// keyboard-host-layout-*
fn keyboard_host_layout_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    settings(target)?.host_layout = match rest {
        "auto" => None,
        "qwerty" => Some(HostLayout::Qwerty),
        "azerty" => Some(HostLayout::Azerty),
        "qwertz" => Some(HostLayout::Qwertz),
        _ => return Err(CommandError::Unknown(id.into())),
    };
    done()
}

fn keyboard_host_layout_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    let StateCx { settings, .. } = *cx;
    match settings {
        Some(s) => CommandState::checked(matches!(
            (rest, s.host_layout),
            ("auto", None)
                | ("qwerty", Some(HostLayout::Qwerty))
                | ("azerty", Some(HostLayout::Azerty))
                | ("qwertz", Some(HostLayout::Qwertz))
        )),
        None => CommandState::DISABLED,
    }
}

// ui-theme-*
fn theme(rest: &str) -> Option<Theme> {
    match rest {
        "dark" => Some(Theme::Dark),
        "light" => Some(Theme::Light),
        "system" => Some(Theme::System),
        _ => None,
    }
}

fn ui_theme_run(id: &str, rest: &str, target: &mut dyn CommandTarget) -> CommandResult {
    settings(target)?.theme = theme(rest).ok_or_else(|| CommandError::Unknown(id.into()))?;
    done()
}

fn ui_theme_state(_: &str, rest: &str, cx: &StateCx) -> CommandState {
    match cx.settings {
        Some(s) => CommandState::checked(theme(rest) == Some(s.theme)),
        None => CommandState::DISABLED,
    }
}

// rom-set-*
fn rom_set_run(id: &str, _: &str, target: &mut dyn CommandTarget) -> CommandResult {
    let id = super::Id::parse(id).ok_or_else(|| CommandError::Unknown(id.to_owned()))?;
    #[cfg(feature = "os-symbos")]
    if id == id!("rom-set-symbos") {
        return symbos_run(target);
    }
    #[cfg(feature = "os-futureos")]
    if id == id!("rom-set-futureos") {
        return futureos_run(target);
    }
    #[cfg(feature = "os-impdos")]
    if id == id!("rom-set-impdos") {
        return impdos_run(target);
    }
    let mb = target.motherboard_mut();
    let fitted = rom_set_fitted(id, mb);
    // the slots changed, for the session to keep them
    let mut slots: Vec<(u8, Option<String>)> = Vec::new();
    if fitted {
        // every ROM of the set that is in a slot goes, whatever the expansions are now: the set
        // was fitted for the ones that were plugged then
        for (slot, name) in rom_set_everything(id) {
            if slot_holds(mb, slot, &name) {
                mb.set_upper_rom(slot, None).map_err(failed)?;
                slots.push((slot, None));
            }
        }
    } else {
        for (slot, name) in rom_set(id, mb) {
            let rom = bemu_base::roms::load_rom(&name).map_err(failed)?;
            mb.set_upper_rom(slot, Some(&rom)).map_err(failed)?;
            slots.push((slot, Some(name)));
        }
    }
    // slot 7 was UniDOS or ParaDOS: AMSDOS again (when the machine has a disc interface)
    if (id == id!("rom-set-unidos") || id == id!("rom-set-parados")) && fitted {
        let fitted = mb.has_disc_interface();
        mb.set_disc_interface(fitted);
    }
    // ParaDOS is the DOS of 3.5" drives: both become such with it, and the CPC's 3" ones again
    // without it (a Gotek has two heads already)
    if id == id!("rom-set-parados") {
        use bemu_chips::fdc::{DriveKind, FdcDrive};
        let (from, to) = if fitted {
            (DriveKind::ThreeAndHalfInch, DriveKind::ThreeInch)
        } else {
            (DriveKind::ThreeInch, DriveKind::ThreeAndHalfInch)
        };
        for drive in [FdcDrive::A, FdcDrive::B] {
            if mb.fdc().drive_kind(drive) == from {
                mb.fdc_mut().set_drive_kind(drive, to);
            }
        }
    }
    // beside UniDOS the M4's ROM goes above 16, where UniDOS starts it after itself: in slot 6 it
    // takes the discs over and drive A is not found any more; without UniDOS, back in 6
    #[cfg(feature = "ext-m4")]
    if id == id!("rom-set-unidos") {
        use bemu_ext_m4::m4::{M4Board, M4_ROM_SLOT, M4_ROM_SLOT_WITH_UNIDOS};
        if let Some(m4) = mb.expansion_port_mut().and_then(|port| port.device_mut::<M4Board>()) {
            m4.set_slot(if fitted { M4_ROM_SLOT } else { M4_ROM_SLOT_WITH_UNIDOS });
        }
    }
    if id == id!("rom-set-orgams") && !fitted && total_ram_kb(mb) < 576 {
        mb.set_total_ram_kb(Some(576)).map_err(failed)?;
    }
    for (slot, name) in slots {
        note_rom(target, slot, name);
    }
    said(if fitted {
        "ROMs removed"
    } else {
        "ROMs fitted: reset to use them"
    })
}

/// SymbOS: its cartridge on a CPC Plus, else its ROMs; fitted, it is installed on the mass storage
/// plugged (the M4's SD card, the Albireo's USB key when it is a folder), its files downloaded
/// the first time.
#[cfg(feature = "os-symbos")]
fn symbos_run(target: &mut dyn CommandTarget) -> CommandResult {
    let mb = target.motherboard_mut();
    if mb.model().is_plus() {
        if symbos_cartridge_in(mb) {
            mb.insert_cartridge(None);
            mb.restart();
            if let Some(settings) = target.settings_mut() {
                settings.media.cartridge = None;
            }
            return said("SymbOS's cartridge removed");
        }
        return media::insert_cartridge(
            target,
            crate::symbos::CARTRIDGE,
            bemu_base::roms::SYMBOS_PLUS.get(),
            None,
            cro::Machine::Kept,
        );
    }
    let id = id!("rom-set-symbos");
    if !rom_set_fitted(id, mb) {
        symbos_roms(target)?;
        let mut notes = vec!["SymbOS fitted: reset, then |SYM".to_owned()];
        notes.extend(symbos_install(target));
        return said(notes.join("; "));
    }
    let set = rom_set(id, mb);
    {
        for (slot, name) in &set {
            if slot_holds(mb, *slot, name) {
                mb.set_upper_rom(*slot, None).map_err(failed)?;
            }
        }
        for (slot, _) in set {
            note_rom(target, slot, None);
        }
        return said("SymbOS removed");
    }
}

/// SymbOS's ROMs in their slots.
#[cfg(feature = "os-symbos")]
fn symbos_roms(target: &mut dyn CommandTarget) -> Result<(), CommandError> {
    for (slot, name) in crate::symbos::roms() {
        let rom = bemu_base::roms::load_rom(&name).map_err(failed)?;
        target.motherboard_mut().set_upper_rom(slot, Some(&rom)).map_err(failed)?;
        note_rom(target, slot, Some(name));
    }
    Ok(())
}

/// SymbOS started with the hardware of `set_up`: the cards it reads a disc or a mouse from are taken
/// out, those of the set-up plugged with SymbOS's own disc, kept in `home` (the user's cards keep
/// their files), then `|SYM` is typed.
#[cfg(all(feature = "os-symbos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
pub fn symbos_set_up(
    target: &mut dyn CommandTarget,
    set_up: crate::symbos::SetUp,
    home: &std::path::Path,
) -> CommandResult {
    use crate::background::prepared;
    use crate::symbos::SetUp;
    use bemu_ext_xmem::xmass::MODULE_SECTORS;
    if !target.has_file_system() || target.settings().is_none() {
        return Err(CommandError::Unsupported);
    }
    // the discs first: what fails leaves the machine as it is
    let its = home.to_owned();
    let disc = match set_up {
        SetUp::Disc => prepared("SymbOS's floppy disc", move || crate::symbos::floppy(&its)),
        SetUp::M4 => prepared("SymbOS's files", move || crate::symbos::card(&its)),
        // (an image, not the folder: SymbOS writes its sectors)
        SetUp::XMass { .. } | SetUp::Albireo { .. } => prepared("SymbOS's disc", move || crate::symbos::disc(&its, MODULE_SECTORS)),
    };
    let disc = disc.map_err(failed)?;
    unplug_storage(target, set_up == SetUp::M4)?;
    if target.motherboard().total_ram_kb() < 576 {
        target.motherboard_mut().set_total_ram_kb(Some(576)).map_err(failed)?;
    }
    // (its ROMs on a CPC Plus too: its cartridge there is the older release)
    if target.motherboard().model().is_plus() && symbos_cartridge_in(target.motherboard()) {
        symbos_run(target)?;
    }
    symbos_roms(target)?;
    let cards: &[(super::Id, bool)] = match set_up {
        SetUp::Disc => &[(id!("drive-a-pc"), false), (id!("drive-a-insert-no-autorun"), true)],
        SetUp::M4 => &[(id!("m4-select-folder"), true)],
        SetUp::XMass { mouse: false } => &[(id!("xmass-select-file"), true)],
        SetUp::XMass { mouse: true } => &[(id!("xmass-select-file"), true), (id!("albireo-mouse-toggle"), false)],
        SetUp::Albireo { mouse: false } => &[(id!("albireo-select-path"), true)],
        SetUp::Albireo { mouse: true } => &[(id!("albireo-select-path"), true), (id!("albireo-mouse-toggle"), false)],
    };
    for (id, takes_disc) in cards {
        run_command(target, *id, takes_disc.then(|| disc.clone()))?;
    }
    // the time: an M4 has it
    #[cfg(feature = "ext-nova")]
    if set_up != SetUp::M4 {
        plug_nova(target, home)?;
    }
    target.autorun("|SYM\n");
    said(format!("SymbOS, its disc {}", disc.display()))
}

/// The cards an operating system could take its disc or its mouse from taken out, before those of a
/// set-up are plugged; the Nova too `for_m4`, which decodes its port and has the time.
#[cfg(any(feature = "os-symbos", feature = "os-futureos", feature = "os-impdos"))]
fn unplug_storage(target: &mut dyn CommandTarget, for_m4: bool) -> Result<(), CommandError> {
    let storage = [id!("albireo-mouse-toggle"), id!("expansion-albireo-toggle"), id!("expansion-m4-toggle"), id!("expansion-xmass-toggle")];
    for card in storage.into_iter().chain(for_m4.then_some(id!("expansion-nova-toggle"))) {
        if super::state_of(card, target).checked {
            run_command(target, card, None)?;
        }
    }
    Ok(())
}

/// A Nova, for its clock: the one plugged, or one whose memory is kept in `home`.
#[cfg(all(any(feature = "os-symbos", feature = "os-futureos"), feature = "ext-nova"))]
fn plug_nova(target: &mut dyn CommandTarget, home: &std::path::Path) -> Result<(), CommandError> {
    if super::state_of(id!("expansion-nova-toggle"), target).checked {
        return Ok(());
    }
    std::fs::create_dir_all(home).map_err(failed)?;
    run_command(target, id!("nova-select-file"), Some(home.join("nova.nvram")))
}

/// Whether FutureOS's ROMs are in the machine.
#[cfg(feature = "os-futureos")]
fn futureos_fitted(mb: &Mb) -> bool {
    mb.upper_rom(crate::futureos::SLOTS[0]).is_some_and(|rom| crate::futureos::is_rom_a(rom))
}

/// FutureOS's ROMs put in, or taken out.
#[cfg(feature = "os-futureos")]
fn futureos_run(target: &mut dyn CommandTarget) -> CommandResult {
    if futureos_fitted(target.motherboard()) {
        let shell = target.motherboard().upper_rom(crate::futureos::M4_SLOT).is_some_and(crate::futureos::is_m4_shell);
        for slot in crate::futureos::SLOTS.into_iter().chain(shell.then_some(crate::futureos::M4_SLOT)) {
            target.motherboard_mut().set_upper_rom(slot, None).map_err(failed)?;
            note_rom(target, slot, None);
        }
        return said("FutureOS removed");
    }
    let home = crate::futureos::home().ok_or_else(|| failed("no folder for FutureOS"))?;
    let roms = futureos_files(target, &home, false)?;
    futureos_roms(target, roms)?;
    said("FutureOS fitted: reset, then |OS")
}

/// The files of FutureOS's ROMs, for the machine and its language, and the slot of each.
#[cfg(feature = "os-futureos")]
fn futureos_files(target: &dyn CommandTarget, home: &std::path::Path, m4: bool) -> Result<Vec<(u8, std::path::PathBuf)>, CommandError> {
    if !target.has_file_system() || target.settings().is_none() {
        return Err(CommandError::Unsupported);
    }
    let slot = target.settings().map(|settings| settings.devices.m4_slot).filter(|_| m4);
    let mb = target.motherboard();
    let (its, model, layout) = (home.to_owned(), mb.model(), mb.keyboard_layout());
    crate::background::prepared("FutureOS's ROMs", move || crate::futureos::roms(&its, model, layout, slot))
        .map_err(CommandError::Unavailable)
}

/// FutureOS's ROMs in their slots.
#[cfg(feature = "os-futureos")]
fn futureos_roms(target: &mut dyn CommandTarget, roms: Vec<(u8, std::path::PathBuf)>) -> Result<(), CommandError> {
    for (slot, path) in roms {
        let rom = std::fs::read(&path).map_err(failed)?;
        target.motherboard_mut().set_upper_rom(slot, Some(&rom)).map_err(failed)?;
        note_rom(target, slot, Some(path.display().to_string()));
    }
    Ok(())
}

/// FutureOS started with the hardware of `set_up`, its files kept in `home`: it needs no mass storage,
/// its applications are on a disc in drive A, or on the M4's card.
#[cfg(all(feature = "os-futureos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-nova"))]
pub fn futureos_set_up(
    target: &mut dyn CommandTarget,
    set_up: crate::futureos::SetUp,
    home: &std::path::Path,
) -> CommandResult {
    use crate::futureos::SetUp;
    let m4 = set_up == SetUp::M4;
    // (what is not there yet first: what fails leaves the machine as it is)
    let roms = futureos_files(target, home, m4)?;
    let its = home.to_owned();
    let disc = if m4 {
        crate::background::prepared("FutureOS's files", move || crate::futureos::card(&its))
    } else {
        crate::background::prepared("FutureOS's disc", move || crate::futureos::disc(&its))
    };
    let disc = disc.map_err(failed)?;
    futureos_roms(target, roms)?;
    unplug_storage(target, set_up == SetUp::M4)?;
    if target.motherboard().total_ram_kb() < 576 {
        target.motherboard_mut().set_total_ram_kb(Some(576)).map_err(failed)?;
    }
    // (its shell for the M4's card, from another set-up)
    let slot = crate::futureos::M4_SLOT;
    if !m4 && target.motherboard().upper_rom(slot).is_some_and(crate::futureos::is_m4_shell) {
        target.motherboard_mut().set_upper_rom(slot, None).map_err(failed)?;
        note_rom(target, slot, None);
    }
    if m4 {
        run_command(target, id!("m4-select-folder"), Some(disc))?;
    } else {
        plug_nova(target, home)?;
        run_command(target, id!("drive-a-insert-no-autorun"), Some(disc))?;
    }
    let others: &[super::Id] = match set_up {
        SetUp::Nova | SetUp::M4 => &[],
        SetUp::NovaMouse => &[id!("albireo-mouse-toggle")],
        SetUp::NovaSound => &[id!("expansion-playcity-toggle"), id!("expansion-digiblaster-toggle")],
    };
    for card in others {
        if !super::state_of(*card, target).checked {
            run_command(target, *card, None)?;
        }
    }
    target.autorun("|OS\n");
    said(if m4 {
        "FutureOS, its files on the M4's card"
    } else {
        "FutureOS, its applications on the disc in drive A (SPACE, A, then D reads it)"
    })
}

/// Whether impDOS's ROMs are in the machine.
#[cfg(feature = "os-impdos")]
fn impdos_fitted(mb: &Mb) -> bool {
    crate::impdos::ROMS.iter().all(|(slot, _, name)| mb.upper_rom(*slot).is_some_and(|rom| crate::impdos::is_rom(rom, name)))
}

/// impDOS's ROMs put in, or taken out.
#[cfg(feature = "os-impdos")]
fn impdos_run(target: &mut dyn CommandTarget) -> CommandResult {
    if impdos_fitted(target.motherboard()) {
        for (slot, _, _) in crate::impdos::ROMS {
            target.motherboard_mut().set_upper_rom(slot, None).map_err(failed)?;
            note_rom(target, slot, None);
        }
        return said("impDOS removed");
    }
    let home = crate::impdos::home().ok_or_else(|| failed("no folder for impDOS"))?;
    impdos_roms(target, &home)?;
    said("impDOS fitted: reset to use it")
}

/// impDOS's ROMs in their slots, in place of the sets that do not go with them: SymbOS has the same
/// slots, UniDOS is another DOS.
#[cfg(feature = "os-impdos")]
fn impdos_roms(target: &mut dyn CommandTarget, home: &std::path::Path) -> Result<(), CommandError> {
    if !target.has_file_system() || target.settings().is_none() {
        return Err(CommandError::Unsupported);
    }
    let its = home.to_owned();
    let roms = crate::background::prepared("impDOS's ROMs", move || crate::impdos::roms(&its)).map_err(failed)?;
    for set in [id!("rom-set-symbos"), id!("rom-set-unidos")] {
        if super::state_of(set, target).checked {
            run_command(target, set, None)?;
        }
    }
    for (slot, path) in roms {
        let rom = std::fs::read(&path).map_err(failed)?;
        target.motherboard_mut().set_upper_rom(slot, Some(&rom)).map_err(failed)?;
        note_rom(target, slot, Some(path.display().to_string()));
    }
    Ok(())
}

/// impDOS started on an X-MASS, with the hardware of `set_up` beside it, its disc and their files kept
/// in `home`. A new disc is formatted first.
#[cfg(all(feature = "os-impdos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
pub fn impdos_set_up(
    target: &mut dyn CommandTarget,
    set_up: crate::impdos::SetUp,
    home: &std::path::Path,
) -> CommandResult {
    use crate::impdos::SetUp;
    impdos_roms(target, home)?;
    unplug_storage(target, set_up == SetUp::M4)?;
    let disc = home.join("xmass.img");
    let new = !disc.is_file();
    run_command(target, id!("xmass-select-file"), Some(disc.clone()))?;
    let beside = match set_up {
        SetUp::XMass => None,
        SetUp::Albireo => Some((id!("albireo-select-path"), home.join("key"))),
        SetUp::M4 => Some((id!("m4-select-folder"), home.join("card"))),
    };
    if let Some((id, folder)) = &beside {
        std::fs::create_dir_all(folder).map_err(failed)?;
        run_command(target, *id, Some(folder.clone()))?;
    }
    // (its first drive; it asks before it formats)
    target.autorun(if new { "|P1\n|FORMAT\n\\(WAIT 1)Y" } else { "|P1\nCAT\n" });
    let folder = beside.map(|(_, folder)| format!("; SYSco (|SYS) copies from {}", folder.display())).unwrap_or_default();
    said(format!("impDOS, its disc {}{folder}", disc.display()))
}

/// The command `id`, its argument a path.
#[cfg(any(feature = "os-symbos", feature = "os-futureos", feature = "os-impdos"))]
fn run_command(target: &mut dyn CommandTarget, id: super::Id, path: Option<std::path::PathBuf>) -> Result<(), CommandError> {
    let command = match path {
        Some(path) => Command::with_arg(id, Arg::Path(path))?,
        None => Command::new(id)?,
    };
    command.execute(target).map(drop)
}

/// Whether SymbOS is in the machine: its ROMs, or its cartridge on a CPC Plus.
#[cfg(feature = "os-symbos")]
pub(super) fn symbos_fitted(mb: &Mb) -> bool {
    if mb.model().is_plus() {
        symbos_cartridge_in(mb)
    } else {
        rom_set_fitted(id!("rom-set-symbos"), mb)
    }
}

/// SymbOS installed on the mass storages plugged that do not hold it yet (its archives
/// downloaded the first time): what happened, a note per mass storage. Run when SymbOS is fitted
/// and when a mass storage is plugged with SymbOS in the machine.
#[cfg(feature = "os-symbos")]
pub(super) fn symbos_install(target: &dyn CommandTarget) -> Vec<String> {
    let mut notes = Vec::new();
    for root in symbos_mass_storages(target) {
        if crate::symbos::installed(&root) {
            continue;
        }
        let on = format!("SymbOS on {}", root.display());
        let going_on = format!("SymbOS is being installed on {}", root.display());
        let end = crate::background::job(&on, move || {
            let cache = crate::symbos::cache_dir().ok_or_else(|| "no folder for bemu's downloads".to_owned());
            match cache.and_then(|cache| crate::symbos::install(&root, &cache)) {
                Ok(files) => Ok(format!("SymbOS installed on {} ({files} files)", root.display())),
                Err(e) => Err(format!("SymbOS not installed on {}: {e}", root.display())),
            }
        });
        notes.push(end.map_or(going_on, |end| end.unwrap_or_else(|e| e)));
    }
    notes
}

/// A message, and what [`symbos_install`] did after a mass storage was plugged.
#[cfg(any(feature = "ext-m4", feature = "ext-albireo"))]
pub(super) fn said_after_plugging(target: &dyn CommandTarget, message: String) -> CommandResult {
    #[cfg(feature = "os-symbos")]
    if symbos_fitted(target.motherboard()) {
        let mut notes = vec![message];
        notes.extend(symbos_install(target));
        return said(notes.join("; "));
    }
    let _ = target;
    said(message)
}

/// The folders of the mass storages plugged that SymbOS can be installed on.
#[cfg(feature = "os-symbos")]
fn symbos_mass_storages(target: &dyn CommandTarget) -> Vec<std::path::PathBuf> {
    #[allow(unused_mut)]
    let mut roots = Vec::new();
    let (Some(settings), mb) = (target.settings(), target.motherboard()) else {
        return roots;
    };
    let _ = (mb, settings);
    #[cfg(feature = "ext-m4")]
    if mb.has_expansion::<bemu_ext_m4::m4::M4Board>() {
        roots.extend(settings.devices.m4_sd.clone());
    }
    #[cfg(feature = "ext-albireo")]
    if mb.has_expansion::<bemu_ext_albireo::ch376::Albireo>() {
        roots.extend(settings.devices.albireo.clone().filter(|path| path.is_dir()));
    }
    roots
}

fn rom_set_state(id: &str, _: &str, cx: &StateCx) -> CommandState {
    let Some(id) = super::Id::parse(id) else {
        return CommandState::DISABLED;
    };
    let StateCx { mb, .. } = *cx;
    #[cfg(feature = "os-symbos")]
    if id == id!("rom-set-symbos") {
        return CommandState {
            enabled: true,
            checked: symbos_fitted(mb),
        };
    }
    #[cfg(feature = "os-futureos")]
    if id == id!("rom-set-futureos") {
        return CommandState { enabled: cx.files && cx.has_settings, checked: futureos_fitted(mb) };
    }
    #[cfg(feature = "os-impdos")]
    if id == id!("rom-set-impdos") {
        return CommandState { enabled: cx.files && cx.has_settings, checked: impdos_fitted(mb) };
    }
    #[allow(unused_mut)]
    let mut available = id != id!("rom-set-rulezcharge");
    #[cfg(feature = "ext-m4")]
    {
        available |= mb.has_expansion::<bemu_ext_m4::m4::M4Board>();
    }
    let embedded = rom_set(id, mb)
        .iter()
        .all(|(_, name)| bemu_base::roms::load_rom(name).is_ok());
    CommandState {
        enabled: available && embedded,
        checked: rom_set_fitted(id, mb),
    }
}
