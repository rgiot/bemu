//! What each command does ([`execute`]) and how it shows now ([`state`]).

use std::path::PathBuf;
#[allow(unused_imports)]
use super::cards;

use super::{
    Arg, ArgKind, ArgPrompt, Command, Id, CommandError, CommandResult, CommandState, CommandTarget,
    parse_chords, spec, Arrange, HostRequest, Outcome, Recording, Shortcuts, Speed, Theme, View,
};
use bemu_chips::crtc::CrtcType;
use bemu_display::display::{crt::CrtProfile, DisplayMode, RawMonitor};
use bemu_chips::fdc::{DriveKind, FdcDrive};
use bemu_chips::ga::GateArrayType;
use bemu_core::input::{HostLayout, KeyboardMapping};
use bemu_input::joystick::JoystickSource;
use bemu_input::keyboard::KeyboardLayout;
use bemu_core::motherboard::{CpcModel, Motherboard};
use bemu_chips::ppi::Brand;

const DISC_FILES: &[&str] = &["dsk", "hfe", "zip", "7z", "rar", "gz"];
const SNAPSHOT_FILES: &[&str] = &["sna"];
/// What a recording is saved as.
const TAPE_FILES: &[&str] = &["cdt", "tzx"];
const TEXT_FILES: &[&str] = &["txt", "bas", "asc"];

const BRANDS: [(&str, Brand); 8] = [
    ("amstrad", Brand::Amstrad),
    ("schneider", Brand::Schneider),
    ("awa", Brand::Awa),
    ("orion", Brand::Orion),
    ("saisho", Brand::Saisho),
    ("solavox", Brand::Solavox),
    ("triumph", Brand::Triumph),
    ("lsp", Brand::Lsp),
];

const PLATFORMS: [(&str, CpcModel); 6] = [
    ("cpc464", CpcModel::Cpc464),
    ("cpc664", CpcModel::Cpc664),
    ("cpc6128", CpcModel::Cpc6128),
    ("cpc464plus", CpcModel::Cpc464Plus),
    ("cpc6128plus", CpcModel::Cpc6128Plus),
    ("gx4000", CpcModel::Gx4000),
];

const RENDERINGS: [(&str, DisplayMode); 15] = [
    ("raw", DisplayMode::RAW),
    ("raw-ctm", DisplayMode::Raw(RawMonitor::Ctm)),
    ("raw-cm14", DisplayMode::Raw(RawMonitor::Cm14)),
    ("raw-gt65", DisplayMode::Raw(RawMonitor::Gt65)),
    ("raw-mm12", DisplayMode::Raw(RawMonitor::Mm12)),
    ("raw-trinitron", DisplayMode::Raw(RawMonitor::Trinitron)),
    ("raw-atari", DisplayMode::Raw(RawMonitor::Atari)),
    ("lcd", DisplayMode::Lcd),
    ("ctm", DisplayMode::Crt(CrtProfile::Ctm644)),
    ("krusty", DisplayMode::Crt(CrtProfile::CtmKrusty)),
    ("cm14", DisplayMode::Crt(CrtProfile::Cm14Krusty)),
    ("gt65", DisplayMode::Crt(CrtProfile::Gt65)),
    ("mm12", DisplayMode::Crt(CrtProfile::Mm12)),
    ("trinitron", DisplayMode::Crt(CrtProfile::Trinitron)),
    ("atari", DisplayMode::Crt(CrtProfile::AtariColor)),
];

const SPEEDS: [(&str, Speed); 7] = [
    ("normal", Speed::Factor(1.0)),
    ("max", Speed::Max),
    ("25", Speed::Factor(0.25)),
    ("50", Speed::Factor(0.5)),
    ("200", Speed::Factor(2.0)),
    ("400", Speed::Factor(4.0)),
    ("800", Speed::Factor(8.0)),
];

const PRINTER_CHARSETS: [&str; 9] = [
    "usa", "france", "germany", "uk", "denmark", "sweden", "italy", "spain", "japan",
];

#[cfg_attr(not(feature = "ext-willy"), allow(dead_code))]
const WILLY_BASES: &[(&str, &str)] = &[
    ("0xFEBC", "0xFEBC"),
    ("0xFEAC", "0xFEAC"),
    ("0xFEA4", "0xFEA4"),
    ("0xFE9C", "0xFE9C"),
    ("0xFE94", "0xFE94"),
    ("0xFE8C", "0xFE8C"),
    ("0xFE84", "0xFE84"),
];

type Mb = Motherboard;

/// A disc image file of the host (none in a web page: the page gives bytes).
#[cfg(not(target_arch = "wasm32"))]
use bemu_media::disc_image::{load_disc_file, save_disc_file, save_disc_file_as};

#[cfg(target_arch = "wasm32")]
fn load_disc_file(spec: &str) -> Result<bemu_media::disc_image::DiscImage, String> {
    Err(format!("{spec}: no files here"))
}

#[cfg(target_arch = "wasm32")]
fn save_disc_file(spec: &str, _: &bemu_media::disc_image::DiscImage) -> Result<(), String> {
    Err(format!("{spec}: no files here"))
}

#[cfg(target_arch = "wasm32")]
fn save_disc_file_as(spec: &str, image: &bemu_media::disc_image::DiscImage) -> Result<(), String> {
    save_disc_file(spec, image)
}

fn drive_of(id: &str) -> Option<(FdcDrive, usize, &str)> {
    if let Some(rest) = id.strip_prefix("drive-a-") {
        Some((FdcDrive::A, 0, rest))
    } else {
        id.strip_prefix("drive-b-")
            .map(|rest| (FdcDrive::B, 1, rest))
    }
}

fn done() -> CommandResult {
    Ok(Outcome::Done(None))
}

fn said(message: impl Into<String>) -> CommandResult {
    Ok(Outcome::Done(Some(message.into())))
}

fn ask(id: impl Into<&'static str>, title: &'static str, kind: ArgKind) -> CommandResult {
    Ok(Outcome::NeedsArg(ArgPrompt { id: id.into(), title, kind }))
}

fn failed(error: impl std::fmt::Display) -> CommandError {
    CommandError::Failed(error.to_string())
}

/// The argument, or the question to ask for it.
macro_rules! arg {
    ($command:expr, $title:expr, $kind:expr) => {
        match &$command.arg {
            Some(arg) => arg.clone(),
            None => return ask($command.id, $title, $kind),
        }
    };
}

fn settings(target: &mut dyn CommandTarget) -> Result<&mut super::HostSettings, CommandError> {
    target.settings_mut().ok_or(CommandError::Unsupported)
}

fn host(target: &mut dyn CommandTarget, request: HostRequest) -> CommandResult {
    target.request(request).map(|()| Outcome::Done(None))
}

fn paused(target: &dyn CommandTarget) -> bool {
    match target.debugger() {
        Some(debugger) => debugger.paused(),
        None => target.settings().is_some_and(|s| s.paused),
    }
}

#[cfg_attr(not(feature = "debug"), allow(dead_code))]
fn set_paused(target: &mut dyn CommandTarget, paused: bool) -> CommandResult {
    if let Some(debugger) = target.debugger_mut() {
        debugger.set_paused(paused);
    } else {
        settings(target)?.paused = paused;
    }
    done()
}

/// The debugger and the machine, or why not.
fn debugger(
    target: &mut dyn CommandTarget,
) -> Result<(&mut crate::debugger::DebugServer, &mut Mb), CommandError> {
    target
        .debugger_and_motherboard()
        .ok_or(CommandError::Unsupported)
}

/// An address, or a symbol of the debugger.
#[cfg_attr(not(feature = "debug"), allow(dead_code))]
fn address(arg: &Arg, target: &dyn CommandTarget) -> Result<u16, CommandError> {
    if let Ok(n) = arg.number() {
        return u16::try_from(n).map_err(|_| CommandError::Invalid(format!("{n}: not an address")));
    }
    let text = arg.text();
    target
        .debugger()
        .and_then(|debugger| debugger.symbols().resolve(text.trim()))
        .ok_or_else(|| CommandError::Invalid(format!("{text}: no such address or symbol")))
}

/// Write `data` to the host's file `path`, or have the host save it (a page downloads it).
fn save(
    target: &mut dyn CommandTarget,
    arg: &Arg,
    default_name: &str,
    data: Vec<u8>,
) -> CommandResult {
    match arg {
        Arg::Path(_) | Arg::Text(_) if target.has_file_system() => {
            let path = arg.path()?;
            bemu_base::file::write_whole(&path, data).map_err(|e| failed(format!("{}: {e}", path.display())))?;
            said(format!("{} written", path.display()))
        }
        _ => host(
            target,
            HostRequest::SaveFile {
                name: match arg {
                    Arg::Text(name) if !name.is_empty() => name.clone(),
                    _ => default_name.to_owned(),
                },
                data,
            },
        ),
    }
}

fn load_disc(arg: &Arg) -> Result<(bemu_media::disc_image::DiscImage, String), CommandError> {
    match arg {
        Arg::Bytes { name, data } => {
            let (file, entry) = bemu_media::disc_image::split_disc_spec(name);
            bemu_media::disc_image::load_disc_bytes(data, file, entry)
                .map(|image| (image, name.clone()))
                .map_err(failed)
        }
        other => {
            let spec = other.text();
            load_disc_file(&spec)
                .map(|image| (image, bemu_base::file::full(&spec)))
                .map_err(failed)
        }
    }
}

fn insert_disc(
    target: &mut dyn CommandTarget,
    drive: FdcDrive,
    index: usize,
    arg: &Arg,
) -> CommandResult {
    insert_disc_with(target, drive, index, arg, true)
}

/// [`insert_disc`], `autorun` telling whether the disc may start by itself (a side or version
/// of the game running is not meant to restart it).
fn insert_disc_with(
    target: &mut dyn CommandTarget,
    drive: FdcDrive,
    index: usize,
    arg: &Arg,
    autorun: bool,
) -> CommandResult {
    let (image, name) = load_disc(arg)?;
    // File > Autorun: what to type once the machine has restarted with this disc in drive A
    // (not for another side or version of the disc in the drive, nor a machine without a disc
    // interface: `RUN"` there is the tape's)
    let autorun_wanted = index == 0
        && autorun
        && target.settings().is_some_and(|s| s.autorun)
        && target.motherboard().has_disc_interface();
    let typed = autorun_wanted
        .then(|| bemu_basic::autorun::disc_command_on(&image, target.motherboard()))
        .flatten();
    // a disc with two sides that starts by itself needs a drive that reads both: a 3" drive reads
    // the one that is up (a 3.5" drive has two heads); a 3.5" drive or a Gotek is left as it is
    let two_sided = image.nb_heads() > 1;
    let has_files = target.has_file_system() && !matches!(arg, Arg::Bytes { .. });
    let write_back = target.settings().is_some_and(|s| s.save_discs);
    may_lose(target, drive)?;
    let mb = target.motherboard_mut();
    if autorun_wanted && two_sided && mb.fdc().drive_kind(drive) == DriveKind::ThreeInch {
        mb.fdc_mut().set_drive_kind(drive, DriveKind::ThreeAndHalfInch);
    }
    mb.insert_disc(drive, Some(image));
    if write_back && has_files {
        mb.set_disc_file(drive, Some(name.clone()));
    }
    if let Some(settings) = target.settings_mut() {
        settings.media.disc_inserted(index, Some(name.clone()));
    }
    if let Some(typed) = &typed {
        // a cartridge would boot instead of the disc
        let mb = target.motherboard_mut();
        if mb.cartridge().is_some() {
            mb.insert_cartridge(None);
        }
        target.autorun(typed);
    }
    said(format!(
        "drive {}: {name}",
        if index == 0 { 'A' } else { 'B' }
    ))
}

/// The disc of `drive` is about to go: what is written to it is saved in its file, if it is to be
/// (File > Write modified discs back). Where a person is there to answer, a disc whose changes would be
/// lost stays until they are asked ([`CommandError::UnsavedDisc`], see [`CommandBus::take_losing`]).
///
/// [`CommandBus::take_losing`]: super::CommandBus::take_losing
fn may_lose(target: &mut dyn CommandTarget, drive: FdcDrive) -> Result<(), CommandError> {
    if !target.asks_before_losing() || !target.motherboard().fdc().is_modified(drive) {
        return Ok(());
    }
    target.motherboard_mut().save_modified_discs();
    let agreed = target.settings().is_some_and(|s| s.media.may_lose[drive as usize]);
    if agreed || !target.motherboard().fdc().is_modified(drive) {
        Ok(())
    } else {
        Err(CommandError::UnsavedDisc(drive))
    }
}

fn disc_command(command: &Command, target: &mut dyn CommandTarget) -> Option<CommandResult> {
    let (drive, index, action) = drive_of(command.id.as_str())?;
    let letter = if index == 0 { 'A' } else { 'B' };
    Some((|| match action {
        // (the disc the host put in goes)
        "gotek" | "gotek-key" if may_lose(target, drive).is_err() => Err(CommandError::UnsavedDisc(drive)),
        // the disc goes in, whatever File > Autorun says (the second disc of a game, a check)
        "insert-no-autorun" => {
            let arg = arg!(command, "Insert a disc image (nothing starts)", ArgKind::OpenFile(DISC_FILES));
            insert_disc_with(target, drive, index, &arg, false)
        }
        "select-disc" | "insert-recent" => {
            let arg = arg!(
                command,
                "Insert a disc image",
                ArgKind::OpenFile(DISC_FILES)
            );
            insert_disc(target, drive, index, &arg)
        }
        "disc-editor" => host(
            target,
            HostRequest::OpenAt(View::Disc, letter.to_ascii_lowercase().to_string()),
        ),
        "import-file" => {
            let arg = arg!(command, "Put a file on the disc", ArgKind::OpenFile(&[]));
            disc_editor::import(target, drive, letter, &arg)
        }
        "insert-from-archive" => {
            let entry = arg!(command, "Disc of the archive", ArgKind::Text).text();
            // (without them, the window that has them answers)
            let media = &settings(target)?.media;
            let archive = Some(media)
                .filter(|media| !media.archive_discs[index].is_empty())
                .and_then(|media| media.discs[index].clone())
                .ok_or_else(|| {
                    CommandError::Unavailable(format!(
                        "drive {letter}: the disc does not come from an archive"
                    ))
                })?;
            let (path, _) = bemu_media::disc_image::split_disc_spec(&archive);
            let spec = format!("{path}#{entry}");
            // another side or version of the game: not a restart of the machine
            insert_disc_with(target, drive, index, &Arg::Text(spec), false)
        }
        "new-disc" => {
            let arg = arg!(
                command,
                "New blank disc",
                ArgKind::SaveFile(&["dsk"], "blank.dsk")
            );
            may_lose(target, drive)?;
            let image = bemu_media::disc_image::DiscImage::blank_data();
            let file =
                (target.has_file_system() && !matches!(arg, Arg::Bytes { .. })).then(|| arg.text());
            if let Some(file) = &file {
                save_disc_file(file, &image).map_err(failed)?;
            }
            let mb = target.motherboard_mut();
            mb.insert_disc(drive, Some(image));
            mb.set_disc_file(drive, file.clone());
            if let Some(settings) = target.settings_mut() {
                settings.media.disc_inserted(index, file);
            }
            said(format!("drive {letter}: a blank data disc"))
        }
        "flip-disc" => match target.motherboard_mut().fdc_mut().flip_disc(drive) {
            Some(side) => said(format!(
                "drive {letter}: disc turned over, side {} up",
                if side == 0 { 'A' } else { 'B' }
            )),
            None if target.motherboard().fdc().has_disk(drive) => Err(CommandError::Unavailable(
                format!("drive {letter}: a 3.5\" drive reads both sides, nothing to turn over"),
            )),
            None => Err(CommandError::Unavailable(format!(
                "drive {letter}: no disc"
            ))),
        },
        "write-protect-toggle" => {
            let fdc = target.motherboard_mut().fdc_mut();
            if !fdc.has_disk(drive) {
                return Err(CommandError::Unavailable(format!("drive {letter}: no disc")));
            }
            let protected = !fdc.is_write_protected(drive);
            fdc.set_write_protected(drive, protected);
            said(format!("drive {letter}: the disc {} be written to", if protected { "cannot" } else { "can" }))
        }
        "remove-disc" => {
            may_lose(target, drive)?;
            target.motherboard_mut().insert_disc(drive, None);
            target.motherboard_mut().set_disc_file(drive, None);
            if let Some(settings) = target.settings_mut() {
                settings.media.disc_removed(index);
            }
            said(format!("drive {letter}: no disc"))
        }
        "save-disc" => {
            // (a Gotek's disc has its file, on its key)
            if target.motherboard_mut().fdc_mut().store_device_disc(drive) {
                return match target.motherboard().fdc().is_modified(drive) {
                    true => Err(failed("the disc could not be written on its key")),
                    false => said(format!("drive {letter}: the disc is written on its key")),
                };
            }
            let file = settings(target)?
                .media
                .discs[index]
                .clone()
                .ok_or_else(|| CommandError::Unavailable("the disc has no file: Save as".into()))?;
            let image = target
                .motherboard()
                .fdc()
                .image(drive)
                .cloned()
                .ok_or_else(|| CommandError::Unavailable(format!("drive {letter}: no disc")))?;
            if target.has_file_system() {
                save_disc_file(&file, &image).map_err(failed)?;
            } else {
                target.request(HostRequest::SaveFile {
                    name: file.clone(),
                    data: image.to_bytes(),
                })?;
            }
            target.motherboard_mut().fdc_mut().mark_saved(drive);
            said(format!("{file} written"))
        }
        "save-disc-as" => {
            let arg = arg!(
                command,
                "Save the disc as",
                ArgKind::SaveFile(&["dsk", "hfe"], "disc.dsk")
            );
            let image = target
                .motherboard()
                .fdc()
                .image(drive)
                .cloned()
                .ok_or_else(|| CommandError::Unavailable(format!("drive {letter}: no disc")))?;
            if target.has_file_system() && !matches!(arg, Arg::Bytes { .. }) {
                let file = arg.text();
                save_disc_file_as(&file, &image).map_err(failed)?;
                // (of a Gotek's disc it is a copy: the disc stays the one of its key)
                if !target.motherboard_mut().fdc_mut().store_device_disc(drive) {
                    let mut write_back = false;
                    if let Some(settings) = target.settings_mut() {
                        settings.media.disc_inserted(index, Some(file.clone()));
                        write_back = settings.save_discs;
                    }
                    let mb = target.motherboard_mut();
                    if write_back {
                        mb.set_disc_file(drive, Some(file.clone()));
                    }
                    mb.fdc_mut().mark_saved(drive);
                }
                said(format!("{file} written"))
            } else {
                host(
                    target,
                    HostRequest::SaveFile {
                        name: "disc.dsk".into(),
                        data: image.to_bytes(),
                    },
                )
            }
        }
        "original" | "pc" => {
            let kind = if action == "pc" { DriveKind::ThreeAndHalfInch } else { DriveKind::ThreeInch };
            // (a Gotek is taken out with its key)
            target.motherboard_mut().save_modified_discs();
            target.motherboard_mut().fdc_mut().set_drive_kind(drive, kind);
            devices::leave_drive(target, drive)
        }
        action if action.starts_with("gotek") => devices::gotek(command, action, drive, target),
        _ => Err(CommandError::Unknown(command.id.to_string())),
    })())
}

fn disc_state(id: Id, target: &dyn CommandTarget) -> Option<CommandState> {
    let (drive, index, action) = drive_of(id.as_str())?;
    let fdc = target.motherboard().fdc();
    let has_disc = fdc.has_disk(drive);
    let files = target.has_file_system();
    Some(match action {
        "select-disc" | "insert-no-autorun" => CommandState::enabled(true),
        "new-disc" => CommandState::enabled(true),
        // the files of a host (a page keeps no file it was given)
        "insert-recent" => CommandState::enabled(
            files
                && target
                    .settings()
                    .is_some_and(|s| !s.media.recent_discs[index].is_empty()),
        ),
        // another disc image of the archive the disc came from
        "insert-from-archive" => CommandState::enabled(
            files
                && target
                    .settings()
                    .is_some_and(|s| s.media.archive_discs[index].len() > 1),
        ),
        "flip-disc" => CommandState::enabled(has_disc && !fdc.drive_kind(drive).is_double_sided()),
        "write-protect-toggle" => CommandState { enabled: has_disc, checked: fdc.is_write_protected(drive) },
        "remove-disc" | "save-disc-as" | "import-file" => CommandState::enabled(has_disc),
        "disc-editor" => CommandState::enabled(
            has_disc && target.can(&HostRequest::OpenAt(View::Disc, String::new())),
        ),
        "save-disc" => CommandState::enabled(
            has_disc
                && fdc.is_modified(drive)
                && (fdc.keeps_device_disc(drive)
                    || target
                        .settings()
                        .is_some_and(|s| s.media.discs[index].is_some()))
                && (files
                    || target.can(&HostRequest::SaveFile {
                        name: String::new(),
                        data: vec![],
                    })),
        ),
        "original" => CommandState::checked(fdc.drive_kind(drive) == DriveKind::ThreeInch),
        "pc" => CommandState::checked(fdc.drive_kind(drive) == DriveKind::ThreeAndHalfInch),
        "gotek" => CommandState::checked(fdc.drive_kind(drive) == DriveKind::Gotek),
        #[cfg(feature = "ext-gotek")]
        "gotek-key" | "gotek-image" => CommandState::enabled(files && target.settings().is_some()),
        #[cfg(feature = "ext-gotek")]
        "gotek-window" => host_can(target, HostRequest::Open(View::opened_by(id.as_str())?)),
        #[cfg(feature = "ext-gotek")]
        action if action.starts_with("gotek-") => {
            CommandState::enabled(fdc.device::<bemu_ext_gotek::gotek::Gotek>(drive).is_some())
        }
        _ => CommandState::DISABLED,
    })
}

/// Plug again the card of type `T` with what `plug` makes (the card is unplugged first).
#[allow(dead_code)] // used by the cards built in
fn replug<T: bemu_chips::expansion_port::ExpansionDevice>(
    mb: &mut Mb,
    card: Result<T, String>,
) -> Result<(), CommandError> {
    let card = card.map_err(failed)?;
    mb.unplug_expansion::<T>();
    mb.plug_expansion(Box::new(card));
    Ok(())
}

/// `SLOT=FILE` as it is typed: the number before the `=`, and what follows it. Without one, the
/// file chosen for the slot `asked` before (`5=`).
#[cfg(any(feature = "ext-xmem", feature = "ext-ulifac"))]
fn slot_and_file(text: &str, asked: Option<u8>) -> Option<(u8, &str)> {
    let named = text
        .split_once('=')
        .and_then(|(slot, file)| Some((u8::try_from(bemu_base::numbers::parse(slot)?).ok()?, file)));
    named.or(asked.map(|slot| (slot, text)))
}

fn devices(target: &mut dyn CommandTarget) -> Result<super::DeviceFiles, CommandError> {
    Ok(settings(target)?.devices.clone())
}

fn dmp2000(files: &super::DeviceFiles) -> bemu_ext_dmp2000::dmp2000::Dmp2000 {
    let mut printer = bemu_ext_dmp2000::dmp2000::Dmp2000::with_os_rom(bemu_base::roms::OS6128.get());
    if let Some(prefix) = &files.dmp2000_prefix {
        printer.export_to(prefix);
    }
    let rom = files.dmp2000_rom.as_deref().unwrap_or(bemu_base::roms::DMP2000.get());
    if let Err(e) = printer.load_font_rom(rom) {
        eprintln!("DMP2000's EPROM: {e}");
    }
    printer
}

fn dmp2000_mut(mb: &mut Mb) -> Result<&mut bemu_ext_dmp2000::dmp2000::Dmp2000, CommandError> {
    mb.printer_port_mut()
        .and_then(|port| port.device_as_mut::<bemu_ext_dmp2000::dmp2000::Dmp2000>())
        .ok_or_else(|| CommandError::Unavailable("no DMP2000 is plugged".into()))
}

fn has_dmp2000(mb: &Mb) -> bool {
    mb.printer_port()
        .is_some_and(|port| port.device_as::<bemu_ext_dmp2000::dmp2000::Dmp2000>().is_some())
}

/// The ROMs of a set, in their slots.
fn rom_set(id: Id, mb: &Mb) -> Vec<(u8, String)> {
    use bemu_base::roms;
    match id {
        #[cfg(feature = "app-orgams")]
        id!("rom-set-orgams") => roms::ORGAMS_CRO.upper_roms(0),
        #[cfg(feature = "os-parados")]
        id!("rom-set-parados") => roms::PARADOS_CRO.upper_roms(0),
        #[cfg(feature = "os-unidos")]
        id!("rom-set-unidos") => {
            let mut set = roms::UNIDOS_CRO.upper_roms(0);
            set.push((15, "inner://amsdos".to_owned()));
            #[allow(unused_mut)]
            let mut nodes: Vec<u32> = Vec::new();
            #[cfg(feature = "ext-nova")]
            nodes.extend(mb.has_expansion::<bemu_ext_nova::nova::Nova>().then_some(1));
            #[cfg(feature = "ext-albireo")]
            nodes.extend(mb.has_expansion::<bemu_ext_albireo::ch376::Albireo>().then_some(2));
            #[cfg(feature = "ext-m4")]
            nodes.extend(mb.has_expansion::<bemu_ext_m4::m4::M4Board>().then_some(3));
            set.extend(nodes.into_iter().flat_map(|node| roms::UNIDOS_CRO.upper_roms(node)));
            let _ = mb;
            set
        }
        #[cfg(feature = "ext-m4-wifi")]
        id!("rom-set-rulezcharge") => roms::RULEZCHARGE_CRO.upper_roms(0),
        // (its slot depends on the machine)
        id!("rom-set-hxc") => vec![(roms::hxc_slot(mb.model()), roms::HXC_ROM.to_owned())],
        #[cfg(feature = "app-catrun")]
        id!("rom-set-catrun") => roms::CATRUN_CRO.upper_roms(0),
        #[cfg(feature = "os-symbos")]
        id!("rom-set-symbos") => crate::symbos::roms(),
        _ => Vec::new(),
    }
}

/// Every ROM a set may have put in a slot, whatever the expansions are now (the variants of
/// UniDOS follow the expansion that was plugged when the set was fitted): what removing the set
/// takes out.
fn rom_set_everything(id: Id) -> Vec<(u8, String)> {
    use bemu_base::roms;
    match id {
        #[cfg(feature = "os-unidos")]
        id!("rom-set-unidos") => {
            let mut all = rom_set(id, &Mb::default());
            all.extend((1..=3).flat_map(|node| roms::UNIDOS_CRO.upper_roms(node)));
            all
        }
        id!("rom-set-hxc") => [CpcModel::Cpc464, CpcModel::Cpc6128].map(|model| (roms::hxc_slot(model), roms::HXC_ROM.to_owned())).to_vec(),
        // the others have no variants
        _ => rom_set(id, &Mb::default()),
    }
}

/// SymbOS's cartridge for the CPC Plus, and whether it is the one in the slot (its first page).
#[cfg(feature = "os-symbos")]
pub(super) fn symbos_cartridge() -> bemu_chips::asic::Cartridge {
    bemu_chips::asic::Cartridge::from_bytes(bemu_base::roms::SYMBOS_PLUS.get(), crate::symbos::CARTRIDGE, None)
        .expect("the embedded SymbOS cartridge")
}

#[cfg(feature = "os-symbos")]
pub(super) fn symbos_cartridge_in(mb: &Mb) -> bool {
    use bemu_chips::memory::Readable;
    let symbos = symbos_cartridge();
    mb.cartridge()
        .is_some_and(|cartridge| (0..0x4000).all(|a| cartridge.page(0).read(a) == symbos.page(0).read(a)))
}

/// Whether the slot `slot` holds the ROM `name`.
pub(super) fn slot_holds(mb: &Mb, slot: u8, name: &str) -> bool {
    match (mb.upper_rom(slot), bemu_base::roms::load_rom(name)) {
        (Some(fitted), Ok(rom)) => fitted == &rom[..rom.len().min(0x4000)],
        _ => false,
    }
}

/// Whether the lower ROM is the ROM `name`.
pub(super) fn lower_rom_is(mb: &Mb, name: &str) -> bool {
    match (mb.lower_rom(), bemu_base::roms::load_rom(name)) {
        (Some(fitted), Ok(rom)) => fitted.starts_with(&rom[..rom.len().min(0x4000)]),
        _ => false,
    }
}

/// Note the ROM fitted by name in `slot` (`None`: the slot emptied, or its ROM given as bytes),
/// for the session to keep it.
fn note_rom(target: &mut dyn CommandTarget, slot: u8, name: Option<String>) {
    if let Some(settings) = target.settings_mut() {
        match name {
            Some(name) => settings.devices.roms.insert(slot, name),
            None => settings.devices.roms.remove(&slot),
        };
    }
}

/// Note the lower ROM fitted by name (`None`: the model's own, or one given as bytes), as [`note_rom`].
fn note_lower_rom(target: &mut dyn CommandTarget, name: Option<String>) {
    if let Some(settings) = target.settings_mut() {
        settings.devices.lower_rom = name;
    }
}

/// The name a ROM is kept under: a file's whole path, the next session not starting in the
/// same folder.
fn rom_name(target: &dyn CommandTarget, file: &str) -> String {
    if file.starts_with("inner://") || !target.has_file_system() {
        return file.to_owned();
    }
    std::path::absolute(file).map_or_else(|_| file.to_owned(), |path| path.display().to_string())
}

/// Whether the set is in: its first ROM is in its slot (UniDOS in 7, Orgams in 10, RulezCharge in
/// 5), whichever variants of the others are there.
fn rom_set_fitted(id: Id, mb: &Mb) -> bool {
    let set = rom_set(id, mb);
    set.first().is_some_and(|(slot, name)| slot_holds(mb, *slot, name))
}

fn total_ram_kb(mb: &Mb) -> usize {
    mb.total_ram_kb()
}

fn model_ram_kb(model: CpcModel) -> usize {
    if model.has_ram_banking() {
        128
    } else {
        64
    }
}

/// The commands kept by the registry but with nothing behind them yet.
/// What the commands' states read, once for all.
#[derive(Clone, Copy)]
pub(super) struct StateCx<'a> {
    target: &'a dyn CommandTarget,
    mb: &'a Mb,
    settings: Option<&'a super::HostSettings>,
    has_settings: bool,
    debugger: Option<&'a crate::debugger::DebugServer>,
    #[cfg_attr(not(feature = "debug"), allow(dead_code))]
    paused: bool,
    /// The host has files (not a page).
    files: bool,
}

impl<'a> StateCx<'a> {
    fn of(target: &'a dyn CommandTarget) -> Self {
        let settings = target.settings();
        Self {
            target,
            mb: target.motherboard(),
            settings,
            has_settings: settings.is_some(),
            debugger: target.debugger(),
            paused: paused(target),
            files: target.has_file_system(),
        }
    }

    /// A setting on or off (unavailable without the host's settings).
    fn toggle(&self, on: bool) -> CommandState {
        if self.has_settings {
            CommandState::checked(on)
        } else {
            CommandState::DISABLED
        }
    }
}

/// An area's answer for a command not its own: another area's (see [`execute`]).
fn elsewhere() -> CommandError {
    CommandError::Unknown(String::new())
}

fn is_elsewhere(error: &CommandError) -> bool {
    matches!(error, CommandError::Unknown(id) if id.is_empty())
}

/// The areas of the commands, each its commands' actions and their states side by side.
mod choices;
#[cfg(all(feature = "os-symbos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
pub use choices::symbos_set_up;
#[cfg(all(feature = "os-futureos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-nova"))]
pub use choices::futureos_set_up;
#[cfg(all(feature = "os-impdos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
pub use choices::impdos_set_up;
pub(crate) use choices::crtc_choice;
#[cfg(feature = "debug")]
mod debug;
mod devices;
/// The files that hold ROMs, and those that hold cartridges.
pub(crate) const ROMS: &[&str] = &["rom", "bin", "cro"];
pub(crate) const CARTRIDGES: &[&str] = &["cpr", "xpr", "cro", "zip"];
pub(crate) mod cro;
pub mod disc_editor;
mod machine;
mod media;
pub(crate) use media::{PROJECTS, SOURCES};
pub(crate) use play::{INPUTS, POKES};
/// A project file of the debugger (the names, the comments, the operands kept as numbers): a
/// symbol file to other tools.
pub(crate) const PROJECT_FILES: &[&str] = &["sym", "txt"];
mod memory;
mod sound_video;
mod tools;
mod demozoo;
pub(crate) mod open;
mod play;

type AreaRun = fn(&Command, &mut dyn CommandTarget) -> CommandResult;
type AreaState = fn(Id, &StateCx) -> Option<CommandState>;

const AREA_RUNS: &[AreaRun] = &[
    media::run,
    memory::run,
    disc_editor::run,
    #[cfg(feature = "debug")]
    debug::run,
    machine::run,
    devices::run,
    sound_video::run,
    tools::run,
    demozoo::run,
    open::run,
    cro::run,
    play::run,
];

const AREA_STATES: &[AreaState] = &[
    media::state,
    memory::state,
    disc_editor::state,
    #[cfg(feature = "debug")]
    debug::state,
    machine::state,
    devices::state,
    sound_video::state,
    tools::state,
    demozoo::state,
    open::state,
    cro::state,
    play::state,
];

/// Whether `id` has a behaviour (every command of the registry must).
#[cfg(test)]
pub(super) fn is_known(id: &str) -> bool {
    let mut probe = Probe::default();
    let Ok(command) = Command::new(id) else {
        return false;
    };
    !matches!(execute(command, &mut probe), Err(CommandError::Unknown(_)))
}

/// Every input command that always asks a file to read is in [`file_picker`].
#[cfg(test)]
#[test]
fn file_pickers_are_listed() {
    for spec in super::all().iter().filter(|spec| spec.kind == super::Kind::Input) {
        let mut probe = Probe::default();
        let Ok(command) = Command::new(spec.id) else { continue };
        if let Ok(Outcome::NeedsArg(ArgPrompt { kind: ArgKind::OpenFile(extensions), .. })) =
            execute(command, &mut probe)
        {
            assert_eq!(
                super::file_picker(spec.id),
                Some(extensions),
                "{} asks a file: list it in file_picker",
                spec.id
            );
        }
    }
    // and what is listed is an input command of the registry (a stale id would lay a file input
    // over an item that does not open one)
    for spec in super::all() {
        if super::file_picker(spec.id).is_some() {
            assert_eq!(spec.kind, super::Kind::Input, "{} is in file_picker", spec.id);
        }
    }
}

/// A target for [`is_known`]: a machine, no host.
#[cfg(test)]
#[derive(Default)]
struct Probe(Mb);

#[cfg(test)]
impl CommandTarget for Probe {
    fn motherboard(&self) -> &Mb {
        &self.0
    }
    fn motherboard_mut(&mut self) -> &mut Mb {
        &mut self.0
    }
    fn has_file_system(&self) -> bool {
        false
    }
}

/// Run `command` on `target`.
pub(super) fn execute(command: Command, target: &mut dyn CommandTarget) -> CommandResult {
    forget_changed_discs(target);
    let result = execute_one(command, target);
    // (the command noted the names of the discs it put in)
    if target.settings().is_some() {
        target.motherboard_mut().take_changed_discs();
    }
    result
}

/// The discs of the drives that were changed without the menus (by the debug server) have no file
/// here: "Save disc" would write them in the file of those they replaced.
pub fn forget_changed_discs(target: &mut dyn CommandTarget) {
    if target.settings().is_none() {
        return;
    }
    let changed = target.motherboard_mut().take_changed_discs();
    if let Some(settings) = target.settings_mut() {
        (0..changed.len()).filter(|&drive| changed[drive]).for_each(|drive| settings.media.disc_removed(drive));
    }
}

fn execute_one(command: Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    if let Some(result) = disc_command(&command, target) {
        return result;
    }
    if let Some(view) = View::opened_by(id.as_str()) {
        return host(target, HostRequest::Open(view));
    }
    if let Some(result) = choices::run(id.as_str(), target) {
        return result;
    }
    for run in AREA_RUNS {
        match run(&command, target) {
            Err(e) if is_elsewhere(&e) => continue,
            result => return result,
        }
    }
    Err(CommandError::Unknown(id.to_string()))
}

fn host_can(target: &dyn CommandTarget, request: HostRequest) -> CommandState {
    CommandState::enabled(target.can(&request))
}

/// How the command `id` shows now in the menus.
pub fn state(id: impl AsRef<str>, target: &dyn CommandTarget) -> CommandState {
    // (a name no command has: an item of nothing)
    Id::parse(id.as_ref()).map_or(CommandState::DISABLED, |id| state_of(id, target))
}

/// How the command `id` shows now in the menus.
pub(crate) fn state_of(id: Id, target: &dyn CommandTarget) -> CommandState {
    if let Some(state) = disc_state(id, target) {
        return state;
    }
    let cx = StateCx::of(target);
    if let Some(view) = View::opened_by(id.as_str()) {
        let state = host_can(target, HostRequest::Open(view));
        return CommandState::enabled(state.enabled && view.fits(cx.mb.model()));
    }
    if let Some(state) = choices::state(id.as_str(), &cx) {
        return state;
    }
    AREA_STATES
        .iter()
        .find_map(|state| state(id, &cx))
        // a card left out of this build
        .unwrap_or(CommandState::DISABLED)
}

/// The interface's zoom: 50 % to 300 %.
const UI_ZOOM_MIN: f32 = 0.5;
const UI_ZOOM_MAX: f32 = 3.0;

/// The next zoom up (`direction` 1) or down (-1): the steps of 10 % (25 % above 200 %).
fn ui_zoom_step(zoom: f32, direction: i32) -> f32 {
    let percent = (zoom * 100.0).round() as i32;
    let step = if percent > 200 || (percent == 200 && direction > 0) {
        25
    } else {
        10
    };
    // to the next multiple of the step, so 115 % goes to 120 % or 110 %
    let next = if direction > 0 {
        (percent / step + 1) * step
    } else {
        (percent + step - 1) / step * step - step
    };
    (next as f32 / 100.0).clamp(UI_ZOOM_MIN, UI_ZOOM_MAX)
}

#[cfg(test)]
mod ui_zoom_test {
    use super::ui_zoom_step;

    #[test]
    fn the_interface_zooms_by_steps() {
        assert_eq!(ui_zoom_step(1.0, 1), 1.1);
        assert_eq!(ui_zoom_step(1.0, -1), 0.9);
        assert_eq!(ui_zoom_step(1.15, 1), 1.2);
        assert_eq!(ui_zoom_step(1.15, -1), 1.1);
        assert_eq!(ui_zoom_step(2.0, 1), 2.25);
        assert_eq!(ui_zoom_step(2.25, -1), 2.0);
        assert_eq!(ui_zoom_step(0.5, -1), 0.5);
        assert_eq!(ui_zoom_step(3.0, 1), 3.0);
    }
}

#[cfg(test)]
mod archive_test {
    use super::*;
    use crate::commands::{CommandBus, HostSettings};
    use std::io::Write;

    /// A machine and a host with files.
    struct Host(Mb, HostSettings);

    impl CommandTarget for Host {
        fn motherboard(&self) -> &Mb {
            &self.0
        }
        fn motherboard_mut(&mut self) -> &mut Mb {
            &mut self.0
        }
        fn settings(&self) -> Option<&HostSettings> {
            Some(&self.1)
        }
        fn settings_mut(&mut self) -> Option<&mut HostSettings> {
            Some(&mut self.1)
        }
    }

    /// The flat panel is one of the renderings, between the raw picture and the tubes for F9;
    /// it has no glass to curve.
    #[test]
    fn a_channel_is_heard_or_not() {
        let mut host = Host(Mb::default(), HostSettings::default());
        let ids = [id!("audio-channel-a-toggle"), id!("audio-channel-b-toggle"), id!("audio-channel-c-toggle"), id!("audio-extra-toggle")];
        for (part, id) in ids.into_iter().enumerate() {
            assert!(state(id, &host).checked, "{id}");
            Command::new(id).unwrap().execute(&mut host).unwrap();
            assert!(!state(id, &host).checked && host.0.psg().muted()[part], "{id}");
        }
        Command::new(ids[2]).unwrap().execute(&mut host).unwrap();
        assert_eq!(host.0.psg().muted(), [true, true, false, true]);
    }

    #[test]
    fn the_flat_panel_is_a_rendering() {
        let mut host = Host(Mb::default(), HostSettings::default());
        host.1.curvature = 0.0;
        let run = |id: Id, host: &mut Host| Command::new(id).unwrap().execute(host).unwrap();
        run(id!("video-rendering-raw"), &mut host);
        assert!(!state(id!("video-rendering-lcd"), &host).checked);
        run(id!("video-rendering-next"), &mut host);
        assert_eq!(host.1.display, DisplayMode::Lcd);
        assert!(state(id!("video-rendering-lcd"), &host).checked);
        assert_eq!(host.1.curvature, 0.0);
        run(id!("video-rendering-next"), &mut host);
        assert_eq!(host.1.display, DisplayMode::Crt(CrtProfile::Ctm644));
        run(id!("video-rendering-lcd"), &mut host);
        assert_eq!(host.1.display, DisplayMode::Lcd);
        assert_eq!(host.1.display.monitor().model_name(), "LCD");
        // every rendering of the menu has its command, and F9 goes through them all
        // (the raw pictures of each monitor as one)
        for (name, mode) in RENDERINGS {
            assert!(crate::commands::spec(&format!("video-rendering-{name}")).is_some(), "{name}");
            assert_eq!(name.parse(), Ok(mode));
        }
        let mut mode = DisplayMode::RAW;
        for _ in RENDERINGS
            .iter()
            .filter(|(_, mode)| !mode.is_raw() || *mode == DisplayMode::RAW)
        {
            assert!(RENDERINGS.iter().any(|(_, m)| *m == mode), "{mode:?}");
            mode = mode.next();
        }
        assert_eq!(mode, DisplayMode::RAW);
    }

    /// A CPC with a CTM that becomes a CPC+ has a CM14, and the CTM again when it is a CPC.
    #[test]
    fn the_monitor_is_the_machine_s() {
        const CM14: DisplayMode = DisplayMode::Crt(CrtProfile::Cm14Krusty);
        let mut host = Host(Mb::default(), HostSettings::default());
        // (the frontend's turn: the commands, then the display)
        let run = |id: Id, host: &mut Host| {
            Command::new(id).unwrap().execute(host).unwrap();
            host.1.follow_machine(host.0.model().is_plus());
            host.1.display
        };
        for ctm in [CrtProfile::Ctm644, CrtProfile::CtmKrusty].map(DisplayMode::Crt) {
            host.1.display = ctm;
            assert_eq!(run(id!("machine-platform-cpc664"), &mut host), ctm);
            assert_eq!(run(id!("machine-platform-cpc6128plus"), &mut host), CM14);
            assert_eq!(run(id!("machine-platform-cpc464plus"), &mut host), CM14);
            assert_eq!(run(id!("machine-platform-cpc6128"), &mut host), ctm);
        }
        // chosen for the machine as it is: it stays until the machine is of the other kind
        assert_eq!(run(id!("video-rendering-cm14"), &mut host), CM14);
        assert_eq!(run(id!("machine-platform-cpc464"), &mut host), CM14);
        assert_eq!(run(id!("machine-platform-cpc6128plus"), &mut host), CM14);
        let ctm = DisplayMode::Crt(CrtProfile::Ctm644);
        assert_eq!(run(id!("video-rendering-ctm"), &mut host), ctm);
        assert_eq!(run(id!("machine-platform-cpc464plus"), &mut host), ctm);
        // the other displays are nobody's
        for id in [id!("video-rendering-raw"), id!("video-rendering-gt65"), id!("video-rendering-lcd")] {
            let chosen = run(id, &mut host);
            assert_eq!(run(id!("machine-platform-cpc6128"), &mut host), chosen);
            assert_eq!(run(id!("machine-platform-cpc6128plus"), &mut host), chosen);
        }
    }

    /// A demo released as a zip of its 3.5" and 3" discs: the first one goes in, the menu lists
    /// both, and the other one replaces it.
    #[test]
    fn another_disc_of_the_archive_goes_in() {
        let dir = std::env::temp_dir().join(format!("bemu_archive_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rhino = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../validation/RHINO.DSK")).unwrap();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for name in [
            "readme.txt",
            "demo 3.5.dsk",
            "3/demo face A.dsk",
            "3/demo face B.dsk",
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(if name.ends_with(".txt") {
                b"hi"
            } else {
                &rhino
            })
            .unwrap();
        }
        let path = dir.join("demo.zip");
        std::fs::write(&path, zip.finish().unwrap().into_inner()).unwrap();
        let path = path.display().to_string();

        let mut host = Host(Mb::default(), HostSettings::default());
        let id = id!("drive-a-insert-from-archive");
        assert!(!state(id, &host).enabled, "no disc, no archive");
        Command::with_arg(id!("drive-a-select-disc"), Arg::Text(path.clone()))
            .unwrap()
            .execute(&mut host)
            .unwrap();
        let media = &host.1.media;
        assert_eq!(
            media.archive_discs[0],
            ["demo 3.5.dsk", "3/demo face A.dsk", "3/demo face B.dsk"]
        );
        assert_eq!(media.archive_disc(0), Some("demo 3.5.dsk"));
        assert!(state(id, &host).enabled);

        Command::with_arg(id, Arg::Text("3/demo face A.dsk".into()))
            .unwrap()
            .execute(&mut host)
            .unwrap();
        let media = &host.1.media;
        assert_eq!(media.discs[0], Some(format!("{path}#3/demo face A.dsk")));
        assert_eq!(media.archive_disc(0), Some("3/demo face A.dsk"));
        assert_eq!(media.archive_discs[0].len(), 3, "the archive still listed");
        assert!(host.0.fdc().has_disk(FdcDrive::A));

        Command::new(id!("drive-a-remove-disc"))
            .unwrap()
            .execute(&mut host)
            .unwrap();
        assert!(host.1.media.archive_discs[0].is_empty());
        assert!(!state(id, &host).enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A host with someone to answer questions.
    struct Asked(Host);

    impl CommandTarget for Asked {
        fn motherboard(&self) -> &Mb {
            &self.0 .0
        }
        fn motherboard_mut(&mut self) -> &mut Mb {
            &mut self.0 .0
        }
        fn settings(&self) -> Option<&HostSettings> {
            Some(&self.0 .1)
        }
        fn settings_mut(&mut self) -> Option<&mut HostSettings> {
            Some(&mut self.0 .1)
        }
        fn asks_before_losing(&self) -> bool {
            true
        }
    }

    /// The disc of drive A changed, as the FDC does it.
    fn change(mb: &mut Mb, value: u8) {
        mb.fdc_mut()
            .edit_image(FdcDrive::A, |disc| disc.write_sector_bytes(0, 0, 0, 0, 0, &[value]))
            .unwrap()
            .unwrap();
    }

    fn first_byte(spec: &str) -> u8 {
        load_disc_file(spec).unwrap().track(0, 0).unwrap().sectors[0].data[0]
    }

    /// A disc is saved where it is from, however it was opened, and where it was saved as since.
    #[test]
    fn a_disc_is_written_back_to_its_own_file() {
        let dir = std::env::temp_dir().join(format!("bemu_write_back_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let blank = bemu_media::disc_image::DiscImage::blank_data();
        let path = |name: &str| dir.join(name).display().to_string();
        for name in ["a.dsk", "b.dsk"] {
            save_disc_file(&path(name), &blank).unwrap();
        }
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("sides/c.dsk", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&blank.to_bytes()).unwrap();
        std::fs::write(path("c.zip"), zip.finish().unwrap().into_inner()).unwrap();

        let mut host = Host(Mb::default(), HostSettings::default());
        host.1.save_discs = true;
        host.1.autorun = false;
        let run = |host: &mut Host, id: &str, arg: String| Command::with_arg(id, Arg::Path(arg.into())).unwrap().execute(host);
        run(&mut host, "file-open", path("a.dsk")).unwrap();
        change(&mut host.0, 1);
        run(&mut host, "drive-a-save-disc-as", path("b.dsk")).unwrap();
        change(&mut host.0, 2);
        host.0.save_modified_discs();
        assert_eq!((first_byte(&path("a.dsk")), first_byte(&path("b.dsk"))), (0xe5, 2));

        // of an archive: by the archive, then named as the session keeps it
        let inside = format!("{}#sides/c.dsk", path("c.zip"));
        for (value, spec) in [(3, path("c.zip")), (4, inside.clone())] {
            run(&mut host, "file-open", spec).unwrap();
            assert_eq!(host.1.media.discs[0].as_deref(), Some(&*inside));
            change(&mut host.0, value);
            host.0.save_modified_discs();
            assert_eq!(first_byte(&inside), value);
        }
        assert!(host.0.take_disc_errors().is_empty());

        // one that cannot be saved is told
        host.0.set_disc_file(FdcDrive::A, Some(path("none/d.dsk")));
        change(&mut host.0, 5);
        host.0.save_modified_discs();
        assert_eq!(host.0.take_disc_errors().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The sounds of the disc drive come in the background, then its command goes on.
    #[cfg(feature = "drive-sounds")]
    #[test]
    #[ignore = "downloads the disc drive's sounds"]
    fn a_window_goes_on_while_a_command_downloads() {
        let dir = std::env::temp_dir().join(format!("bemu_background_{}", std::process::id()));
        std::env::set_var("BEMU_CONFIG_DIR", &dir);
        let mut host = Host(Mb::default(), HostSettings::default());
        let mut bus = CommandBus::default();
        bus.in_background();
        bus.push_id("audio-drive-toggle");
        let started = std::time::Instant::now();
        bus.run(&mut host);
        assert!(started.elapsed().as_millis() < 100 && !host.1.drive_sounds);
        assert!(bus.take_reports().next().is_some_and(|report| report.result.unwrap().unwrap().contains("being downloaded")));
        while !host.1.drive_sounds {
            assert!(started.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(10));
            bus.run(&mut host);
            assert!(bus.take_reports().all(|report| report.result.is_ok()));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The changes of a disc are lost only when the user says so.
    #[test]
    fn a_disc_with_changes_does_not_go_before_the_question() {
        let mut host = Asked(Host(Mb::default(), HostSettings::default()));
        let mut bus = CommandBus::default();
        host.0 .0.insert_disc(FdcDrive::A, Some(bemu_media::disc_image::DiscImage::blank_data()));
        change(&mut host.0 .0, 1);
        for id in ["drive-a-remove-disc", "exit"] {
            bus.push_id(id);
            bus.run(&mut host);
            let losing = bus.take_losing().expect("asked");
            assert_eq!((losing.command.id.as_str(), losing.drive), (id, FdcDrive::A));
            assert!(host.0 .0.fdc().has_disk(FdcDrive::A));
            assert_eq!(bus.take_reports().count(), 0);
        }
        bus.push_id("drive-a-remove-disc");
        bus.run(&mut host);
        let mut losing = bus.take_losing().unwrap();
        losing.agreed[0] = true;
        bus.push_losing(losing);
        bus.run(&mut host);
        assert!(!host.0 .0.fdc().has_disk(FdcDrive::A));

        // agreed once: the next disc has its question
        host.0 .0.insert_disc(FdcDrive::A, Some(bemu_media::disc_image::DiscImage::blank_data()));
        change(&mut host.0 .0, 1);
        bus.push_id("drive-a-remove-disc");
        bus.run(&mut host);
        assert!(bus.take_losing().is_some());
    }

    /// Update writes the snapshot loaded, never the one loaded before it.
    #[test]
    fn the_snapshot_to_update_is_the_last_one_loaded() {
        let dir = std::env::temp_dir().join(format!("bemu_update_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut host = Host(Mb::default(), HostSettings::default());
        let sna = bemu_snapshot::snapshot::save_sna_bytes(&host.0).unwrap();
        let files = ["a.sna", "b.sna"].map(|name| dir.join(name));
        files.iter().for_each(|file| std::fs::write(file, &sna).unwrap());
        let mut load = |id: &str, arg: Arg| {
            Command::with_arg(id, arg).unwrap().execute(&mut host).unwrap();
            host.1.media.snapshot.clone()
        };
        assert_eq!(load("snapshot-load", Arg::Path(files[0].clone())).as_ref(), Some(&files[0]));
        assert_eq!(load("file-open", Arg::Path(files[1].clone())).as_ref(), Some(&files[1]));
        assert_eq!(load("snapshot-load", Arg::Text(files[0].display().to_string())).as_ref(), Some(&files[0]));
        assert_eq!(load("file-open", Arg::Bytes { name: "c.sna".into(), data: sna }), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
