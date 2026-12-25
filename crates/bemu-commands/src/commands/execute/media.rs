//! The discs, tapes, cartridges, snapshots, configurations and CSL scripts: what each command does
//! ([`run`]), then when it is available ([`state`]).

use super::*;

/// The sources the Assembler window reads.
pub(crate) const SOURCES: &[&str] = &["asm", "z80", "s", "a80", "txt", "i"];

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        "drives-swap" => {
            let mb = target.motherboard_mut();
            let a = mb.fdc().image(FdcDrive::A).cloned();
            let b = mb.fdc().image(FdcDrive::B).cloned();
            mb.fdc_mut().insert_image(FdcDrive::A, b);
            mb.fdc_mut().insert_image(FdcDrive::B, a);
            if let Some(settings) = target.settings_mut() {
                settings.media.discs.swap(0, 1);
                let discs = settings.media.discs.clone();
                let write_back = settings.save_discs;
                let mb = target.motherboard_mut();
                if write_back {
                    mb.set_disc_file(FdcDrive::A, discs[0].clone());
                    mb.set_disc_file(FdcDrive::B, discs[1].clone());
                }
            }
            said("discs A and B swapped")
        }
        "discs-save-automatically-toggle" => {
            let settings = settings(target)?;
            settings.save_discs = !settings.save_discs;
            let (on, discs) = (settings.save_discs, settings.media.discs.clone());
            let mb = target.motherboard_mut();
            mb.set_disc_file(FdcDrive::A, discs[0].clone().filter(|_| on));
            mb.set_disc_file(FdcDrive::B, discs[1].clone().filter(|_| on));
            done()
        }
        "tape-insert" => {
            let arg = arg!(command, "Insert a tape", ArgKind::OpenFile(TAPE_FILES));
            let (name, bytes) = arg.bytes()?;
            let tape = bemu_media::tape::Tape::from_cdt(&bytes).map_err(failed)?;
            target.motherboard_mut().insert_tape(Some(tape));
            let autorun = target.settings().is_some_and(|s| s.autorun);
            // a file of the host: a page's files are given as bytes, named only
            let host_file = target.has_file_system() && std::path::Path::new(&name).exists();
            if let Some(settings) = target.settings_mut() {
                settings.media.tape_inserted(&name, host_file);
            }
            if autorun {
                let typed = bemu_basic::autorun::tape_command(target.motherboard().has_disc_interface());
                target.autorun(&typed);
            }
            said(format!("tape: {name}"))
        }
        "tape-eject" => {
            target.motherboard_mut().insert_tape(None);
            if let Some(settings) = target.settings_mut() {
                settings.media.tape = None;
            }
            done()
        }
        "tape-record" => {
            target.motherboard_mut().start_tape_recording();
            said("recording the cassette port: SAVE on the CPC, then stop the recording")
        }
        "tape-record-stop" => {
            if target.motherboard().tape_recorder().is_none() {
                return Err(CommandError::Unavailable("not recording".into()));
            }
            let arg = arg!(
                command,
                "Save the recorded tape",
                ArgKind::SaveFile(TAPE_FILES, "bemu.cdt")
            );
            let seconds = target
                .motherboard()
                .tape_recorder()
                .map_or(0.0, |recorder| recorder.seconds());
            let cdt = target
                .motherboard_mut()
                .stop_tape_recording()
                .unwrap_or_default();
            save(target, &arg, "bemu.cdt", cdt)?;
            said(format!("{seconds:.1} s of tape recorded"))
        }
        "tape-play" | "tape-stop" | "tape-rewind" => {
            let deck = target
                .motherboard_mut()
                .tape_deck_mut()
                .ok_or_else(|| CommandError::Unavailable("no tape inserted".into()))?;
            match id {
                "tape-play" => deck.set_playing(true),
                "tape-stop" => deck.set_playing(false),
                _ => deck.rewind(),
            }
            done()
        }
        "tape-block-previous" | "tape-block-next" => {
            let deck = target
                .motherboard_mut()
                .tape_deck_mut()
                .ok_or_else(|| CommandError::Unavailable("no tape inserted".into()))?;
            let forward = id == "tape-block-next";
            match deck.seek_block(forward) {
                Some(block) => {
                    let count = deck.tape().blocks().len();
                    let label = &deck.tape().blocks()[block].label;
                    said(format!("Tape at block {}/{count}: {label}", block + 1))
                }
                None if forward => Err(CommandError::Unavailable("no block after this one".into())),
                None => Err(CommandError::Unavailable("the tape has no block".into())),
            }
        }
        "tape-seek" => {
            let Some(deck) = target.motherboard().tape_deck() else {
                return Err(CommandError::Unavailable("no tape inserted".into()));
            };
            let duration = deck.tape().duration_seconds();
            let default = (deck.position_seconds() * 10.0).round() / 10.0;
            let arg = arg!(
                command,
                "Position on the tape (seconds)",
                ArgKind::Decimal {
                    min: 0.0,
                    max: duration,
                    default
                }
            );
            let seconds: f64 = arg
                .text()
                .trim()
                .parse()
                .map_err(|_| CommandError::Invalid(format!("a number from 0 to {duration:.1}")))?;
            target
                .motherboard_mut()
                .tape_deck_mut()
                .expect("a tape inserted")
                .seek_seconds(seconds.clamp(0.0, duration));
            done()
        }
        "tape-speaker-toggle" => {
            let mb = target.motherboard_mut();
            mb.set_tape_speaker(!mb.tape_speaker());
            done()
        }
        "cartridge-insert" => {
            if !target.motherboard().model().is_plus() {
                return Err(CommandError::Unavailable(
                    "a cartridge goes in a CPC+".into(),
                ));
            }
            let arg = arg!(
                command,
                "Insert a cartridge",
                ArgKind::OpenFile(&["cpr", "zip"])
            );
            let (name, data) = arg.bytes()?;
            insert_cartridge(target, &name, &data, false)
        }
        "cartridge-remove" => {
            let mb = target.motherboard_mut();
            mb.insert_cartridge(None);
            mb.restart();
            if let Some(settings) = target.settings_mut() {
                settings.media.cartridge = None;
            }
            done()
        }
        "autorun-toggle" => {
            let settings = settings(target)?;
            settings.autorun = !settings.autorun;
            done()
        }
        "load-file" => amsdos_file(command, target, false),
        "run-file" => amsdos_file(command, target, true),
        "compare-file-a" | "compare-file-b" => {
            let arg = arg!(
                command,
                "A snapshot to compare",
                ArgKind::OpenFile(SNAPSHOT_FILES)
            );
            let (name, sna) = arg.bytes()?;
            let name = std::path::Path::new(&name)
                .file_name()
                .map_or(name.clone(), |file| file.to_string_lossy().into_owned());
            let side = u8::from(id == "compare-file-b");
            host(target, HostRequest::Compare { side, name, sna })
        }
        "assembler-open" => {
            let arg = arg!(command, "A source to assemble", ArgKind::OpenFile(SOURCES));
            open_source(target, View::Assembler, arg)
        }
        "build-project-open" => {
            let arg = arg!(command, "A bndbuild project", ArgKind::OpenFile(PROJECTS));
            open_source(target, View::Build, arg)
        }
        "build-project-save" => {
            let arg = arg!(command, "Save the project", ArgKind::SaveFile(PROJECTS, "bndbuild.yml"));
            save_from(target, View::Build, "build-project-save", &arg)
        }
        "build-target" | "build-target-open" => {
            let arg = arg!(command, "The target to build (empty: the one chosen in the Build window)", ArgKind::Text);
            let open = command.id == "build-target-open";
            host(target, HostRequest::Build { target: arg.text().trim().to_owned(), open })
        }
        "assembler-save" => {
            let arg = arg!(command, "Save the source", ArgKind::SaveFile(SOURCES, "source.asm"));
            save_from(target, View::Assembler, "assembler-save", &arg)
        }
        "csl-open" => {
            let arg = arg!(command, "A CSL script to edit", ArgKind::OpenFile(&["csl"]));
            open_source(target, View::Script, arg)
        }
        "csl-save" => {
            let arg = arg!(command, "Save the script", ArgKind::SaveFile(&["csl"], "script.csl"));
            save_from(target, View::Script, "csl-save", &arg)
        }
        "basic-open" => {
            let arg = arg!(command, "A BASIC listing", ArgKind::OpenFile(open::LISTINGS));
            open_source(target, View::BasicEditor, arg)
        }
        "basic-save" => {
            let arg = arg!(command, "Save the listing", ArgKind::SaveFile(open::LISTINGS, "listing.bas"));
            save_from(target, View::BasicEditor, "basic-save", &arg)
        }
        "assembler-language-server" => {
            let arg = arg!(command, "The cpclib-lsp program", ArgKind::OpenFile(&[]));
            host(target, HostRequest::LanguageServer(arg.path()?))
        }
        "screen-save-picture" => {
            let arg = arg!(command, "Save the picture of the Screen memory window", ArgKind::SaveFile(&["png"], "screen.png"));
            save_from(target, View::Screen, "screen-save-picture", &arg)
        }
        "screen-save-bytes" => {
            let arg = arg!(command, "Save the bytes of the Screen memory window", ArgKind::SaveFile(&["bin"], "screen.bin"));
            save_from(target, View::Screen, "screen-save-bytes", &arg)
        }
        "file-write" => match &command.arg {
            Some(Arg::Bytes { name, data }) => {
                let (name, data) = (name.clone(), data.clone());
                target.request(HostRequest::SaveFile { name, data })?;
                Ok(Outcome::Done(None))
            }
            _ => Err(CommandError::Invalid("the bytes to write are missing".into())),
        },
        "program-put" | "program-start" => {
            let arg = arg!(command, "An AMSDOS binary to put in memory", ArgKind::OpenFile(&[]));
            let (name, bytes) = arg.bytes()?;
            let program = bemu_firmware::amsdos_file::parse(&bytes).map_err(|e| failed(format!("{name}: {e}")))?;
            if id == "program-start" {
                start_program(target, program, true)?;
            } else {
                program.check(target.motherboard()).map_err(CommandError::Invalid)?;
                program.load(target.motherboard_mut()).map_err(failed)?;
            }
            said(if id == "program-start" {
                format!("{name}: started")
            } else {
                format!("{name}: in memory")
            })
        }
        "snapshot-load" => {
            let arg = arg!(
                command,
                "Load a snapshot",
                ArgKind::OpenFile(SNAPSHOT_FILES)
            );
            let (name, bytes) = arg.bytes()?;
            let breakpoints = bemu_snapshot::snapshot::load_sna_bytes(target.motherboard_mut(), &bytes)
                .map_err(failed)?;
            // its sources: beside it, or where the window that shows one finds it
            let folder = match &arg {
                Arg::Path(path) => path.parent().map(std::path::Path::to_owned),
                Arg::Text(path) => std::path::Path::new(path).parent().map(std::path::Path::to_owned),
                _ => None,
            };
            let lines = match folder {
                Some(folder) => breakpoints.lines.found_in(&folder),
                None => breakpoints.lines,
            };
            if let Some((debugger, mb)) = target.debugger_and_motherboard() {
                debugger.add_symbols(&breakpoints.symbols);
                debugger.set_source_lines(lines);
                for breakpoint in &breakpoints.exec {
                    debugger.add_exec_breakpoint(breakpoint.address, mb);
                }
                for breakpoint in breakpoints.advanced {
                    debugger.add_advanced_breakpoint(breakpoint, mb);
                }
            }
            if let (Some(settings), Arg::Path(path)) = (target.settings_mut(), &arg) {
                settings.media.snapshot = Some(path.clone());
            }
            said(format!("snapshot {name} loaded"))
        }
        "snapshot-save" | "snapshot-update" | "snapshot-quick-save" => {
            let version = target.settings().map_or(3, |s| s.snapshot_version);
            let lines = target.debugger().map(|debugger| &**debugger.source_lines());
            let bytes = bemu_snapshot::snapshot::save_sna_bytes_of(target.motherboard(), version, lines)
                .map_err(failed)?;
            let arg = match id {
                "snapshot-save" => arg!(
                    command,
                    "Save a snapshot",
                    ArgKind::SaveFile(SNAPSHOT_FILES, "bemu.sna")
                ),
                "snapshot-update" => Arg::Path(
                    target
                        .settings()
                        .and_then(|s| s.media.snapshot.clone())
                        .ok_or_else(|| {
                            CommandError::Unavailable("no snapshot loaded or saved yet".into())
                        })?,
                ),
                _ => {
                    let settings = settings(target)?;
                    let mut n = settings.media.quick_snapshots;
                    let name = loop {
                        let name = format!("bemu_{n:04}.sna");
                        n += 1;
                        if !std::path::Path::new(&name).exists() {
                            break name;
                        }
                    };
                    settings.media.quick_snapshots = n;
                    if target.has_file_system() {
                        Arg::Path(name.into())
                    } else {
                        Arg::Text(name)
                    }
                }
            };
            if let (Some(settings), Arg::Path(path)) = (target.settings_mut(), &arg) {
                if id != "snapshot-quick-save" {
                    settings.media.snapshot = Some(path.clone());
                }
            }
            save(target, &arg, "bemu.sna", bytes)
        }
        "snapshot-save-on-exit-toggle" => {
            if settings(target)?.save_snapshot_on_exit.take().is_some() {
                return done();
            }
            let arg = arg!(
                command,
                "Snapshot to save at the end",
                ArgKind::SaveFile(SNAPSHOT_FILES, "bemu.sna")
            );
            settings(target)?.save_snapshot_on_exit = Some(arg.path()?);
            done()
        }
        "config-save" => {
            let arg = arg!(
                command,
                "Save the configuration",
                ArgKind::SaveFile(&["json"], "bemu.json")
            );
            let config = crate::commands::config::save(target);
            save(target, &arg, "bemu.json", config.into_bytes())
        }
        "config-load" => {
            let arg = arg!(
                command,
                "Load a configuration",
                ArgKind::OpenFile(&["json"])
            );
            let (_, bytes) = arg.bytes()?;
            let notes = crate::commands::config::load(target, &String::from_utf8_lossy(&bytes))?;
            if notes.is_empty() {
                said("configuration loaded")
            } else {
                said(format!("configuration loaded, but: {}", notes.join("; ")))
            }
        }
        "config-reset" => {
            crate::commands::config::load(target, "{}")?;
            said("default configuration")
        }
        "csl-load" => {
            let arg = arg!(command, "Play a CSL script", ArgKind::OpenFile(&["csl"]));
            let (_, bytes) = arg.bytes()?;
            let folder = match &arg {
                Arg::Path(path) => path.parent().map(PathBuf::from),
                _ => None,
            };
            host(
                target,
                HostRequest::RunCsl {
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                    folder,
                },
            )
        }
        "csl-stop" => host(target, HostRequest::StopCsl),
        "csl-log-save" => {
            let text = target
                .csl_log()
                .map(|log| log.text())
                .filter(|text| !text.is_empty())
                .ok_or_else(|| CommandError::Unavailable("no CSL script played yet".into()))?;
            let arg = arg!(
                command,
                "Save the CSL log",
                ArgKind::SaveFile(TEXT_FILES, "csl-log.txt")
            );
            save(target, &arg, "csl-log.txt", text.into_bytes())
        }
        "files-watch-toggle" => {
            let settings = settings(target)?;
            settings.watch_files = !settings.watch_files;
            done()
        }
        "cpclib-tools-automatically-toggle" => {
            let settings = settings(target)?;
            settings.download_tools = !settings.download_tools;
            done()
        }
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        "cpclib-tools-download" => {
            use crate::cpclib_tools::Tool;
            Tool::Lsp.download();
            Tool::Bndbuild.download();
            said("cpclib-lsp and bndbuild are being downloaded")
        }
        "snapshot-version-2" | "snapshot-version-3" => {
            settings(target)?.snapshot_version = if id.ends_with('2') { 2 } else { 3 };
            done()
        }
        "tools-disc-catalog" => {
            let arg = arg!(
                command,
                "Catalogue of the disc",
                ArgKind::OpenFile(DISC_FILES)
            );
            let (image, name) = load_disc(&arg)?;
            let text = image
                .amsdos_catalog()
                .iter()
                .map(|entry| entry.filename())
                .collect::<Vec<_>>()
                .join("\n");
            host(target, HostRequest::ShowText { title: name, text })
        }
        "tools-disc-convert" => {
            let arg = arg!(
                command,
                "Convert the disc image (DSK <-> HFE)",
                ArgKind::OpenFile(&["dsk", "hfe"])
            );
            let (image, name) = load_disc(&arg)?;
            // the other format than the one read (by its content: a DSK may be named .hfe)
            let to_hfe = !image.is_hfe();
            let extension = if to_hfe { "hfe" } else { "dsk" };
            // an image in an archive: written beside the archive, after the entry
            let source = match bemu_media::disc_image::split_disc_spec(&name) {
                (file, Some(entry)) => {
                    let entry = entry.rsplit(['/', '\\']).next().unwrap_or(entry);
                    match std::path::Path::new(file).parent() {
                        Some(dir) if !dir.as_os_str().is_empty() => {
                            dir.join(entry).to_string_lossy().into_owned()
                        }
                        _ => entry.to_owned(),
                    }
                }
                (file, None) => file.to_owned(),
            };
            let stem = match source.rsplit_once('.') {
                Some((stem, suffix)) if !suffix.contains(['/', '\\']) => stem,
                _ => source.as_str(),
            };
            let mut output = format!("{stem}.{extension}");
            // never over the file read (a DSK named .hfe becomes an HFE beside it)
            if output.eq_ignore_ascii_case(&source) {
                output = format!("{stem}.converted.{extension}");
            }
            if target.has_file_system() {
                save_disc_file_as(&output, &image).map_err(failed)?;
                said(format!("{output} written"))
            } else {
                host(
                    target,
                    HostRequest::SaveFile {
                        data: image.encoded(to_hfe).map_err(failed)?,
                        name: output,
                    },
                )
            }
        }
        _ => Err(elsewhere()),
    }
}

/// Put the cartridge `data` (a CPR, or a zip holding one) in the machine, which restarts. A
/// machine that is not a CPC+ is one first (`switch_model`), else it is refused.
pub(super) fn insert_cartridge(
    target: &mut dyn CommandTarget,
    name: &str,
    data: &[u8],
    switch_model: bool,
) -> CommandResult {
    let cartridge = bemu_chips::asic::Cartridge::from_bytes(data, name, None).map_err(failed)?;
    // its labels and breakpoints (REMU, BRKC... chunks), for the debugger
    let breakpoints = bemu_snapshot::snapshot::breakpoints_of_cartridge(&cartridge);
    let mb = target.motherboard_mut();
    if !mb.model().is_plus() {
        if !switch_model {
            return Err(CommandError::Unavailable("a cartridge goes in a CPC+".into()));
        }
        mb.change_model(CpcModel::Cpc6128Plus);
    }
    mb.insert_cartridge(Some(cartridge));
    mb.restart();
    if let Some((debugger, mb)) = target.debugger_and_motherboard() {
        debugger.add_symbols(&breakpoints.symbols);
        debugger.set_source_lines(breakpoints.lines);
        for breakpoint in &breakpoints.exec {
            debugger.add_exec_breakpoint(breakpoint.address, mb);
        }
        for breakpoint in breakpoints.advanced {
            debugger.add_advanced_breakpoint(breakpoint, mb);
        }
    }
    // a file of the host: a page's files are given as bytes, named only
    let host_file = target.has_file_system() && std::path::Path::new(name).exists();
    if let Some(settings) = target.settings_mut() {
        settings.media.cartridge_inserted(name, host_file);
    }
    said(format!("cartridge: {name}"))
}

/// `load-file` and `run-file`: an AMSDOS file in memory as `LOAD` and `RUN"` put it there.
fn amsdos_file(command: &Command, target: &mut dyn CommandTarget, run: bool) -> CommandResult {
    let title = if run { "Run an Amsdos file" } else { "Load an Amsdos file" };
    let arg = arg!(command, title, ArgKind::OpenFile(&[]));
    let (name, bytes) = arg.bytes()?;
    let program = bemu_firmware::amsdos_file::parse(&bytes).map_err(|e| failed(format!("{name}: {e}")))?;
    start_program(target, program, run)?;
    said(format!("{name}: {}", if run { "run" } else { "loaded" }))
}

/// Put `program` in memory, and start it when `run`: both once the firmware waits for a key (the
/// BASIC area and the firmware's state are set up by then).
pub(super) fn start_program(
    target: &mut dyn CommandTarget,
    program: bemu_firmware::amsdos_file::Program,
    run: bool,
) -> Result<(), CommandError> {
    program.check(target.motherboard()).map_err(CommandError::Invalid)?;
    let text = if run { program.typed_to_start().unwrap_or_default() } else { "" };
    target.when_ready(
        text,
        Some(Box::new(move |mb| {
            if let Err(error) = program.load(mb) {
                eprintln!("load-file: {error}");
            } else if run {
                program.start(mb);
            }
        })),
    )
}

/// The files of bndbuild's projects.
pub(crate) const PROJECTS: &[&str] = &["yml", "yaml", "bnd", "build"];

/// A source or a project shown in `view`: a file, `file:12` at its line 12.
pub(super) fn open_source(target: &mut dyn CommandTarget, view: View, arg: Arg) -> CommandResult {
    let (mut arg, mut line) = (arg, None);
    if let Arg::Text(text) = &arg {
        let at = text.rsplit_once(':').and_then(|(file, line)| Some((file, line.parse().ok().filter(|line| *line > 0)?)));
        if let Some((file, number)) = at.filter(|_| !std::path::Path::new(text).exists()) {
            line = Some(number);
            arg = Arg::Text(file.to_owned());
        }
    }
    let (name, bytes) = arg.bytes()?;
    let file = match &arg {
        Arg::Path(path) => path.clone(),
        Arg::Text(path) => path.into(),
        _ => name.into(),
    };
    let bytes = if view == View::BasicEditor { open::listing(&bytes) } else { &bytes };
    let text = String::from_utf8_lossy(bytes).into_owned();
    host(target, HostRequest::OpenSource { view, file, text, line })
}

/// What the command `id` saves of a window, written to the file asked.
fn save_from(target: &mut dyn CommandTarget, view: View, id: &'static str, arg: &Arg) -> CommandResult {
    host(target, HostRequest::SaveFrom { view, id, file: arg.text().into() })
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
        files,
        ..
    } = *cx;
    let toggle = |on: bool| cx.toggle(on);
    let needs_settings = CommandState::enabled(has_settings);
    Some(match id {
        "drives-swap" => {
            CommandState::enabled(mb.fdc().has_disk(FdcDrive::A) || mb.fdc().has_disk(FdcDrive::B))
        }
        "discs-save-automatically-toggle" => CommandState {
            enabled: has_settings && files,
            checked: settings.is_some_and(|s| s.save_discs),
        },
        "tape-insert" => CommandState::enabled(true),
        "tape-eject" | "tape-rewind" => CommandState::enabled(mb.tape_deck().is_some()),
        "tape-block-previous" | "tape-block-next" => {
            CommandState::enabled(mb.tape_deck().is_some_and(|deck| !deck.tape().blocks().is_empty()))
        }
        "tape-record" => CommandState {
            enabled: true,
            checked: mb.tape_recorder().is_some(),
        },
        "tape-record-stop" => CommandState::enabled(mb.tape_recorder().is_some()),
        "tape-seek" => CommandState {
            enabled: mb.tape_deck().is_some(),
            checked: false,
        },
        "tape-speaker-toggle" => CommandState {
            enabled: mb.model().has_tape_on_speaker(),
            checked: mb.tape_speaker(),
        },
        "tape-play" => CommandState {
            enabled: mb.tape_deck().is_some(),
            checked: mb.tape_deck().is_some_and(|deck| deck.playing()),
        },
        "tape-stop" => CommandState::enabled(mb.tape_deck().is_some_and(|deck| deck.playing())),
        "cartridge-insert" | "cartridge-remove" => CommandState::enabled(mb.model().is_plus()),
        "autorun-toggle" => CommandState {
            enabled: has_settings,
            checked: settings.is_some_and(|s| s.autorun),
        },
        "load-file" | "run-file" => CommandState::enabled(true),
        "snapshot-load" => CommandState::enabled(true),
        "snapshot-save" => CommandState::enabled(true),
        "snapshot-update" => {
            CommandState::enabled(files && settings.is_some_and(|s| s.media.snapshot.is_some()))
        }
        "snapshot-quick-save" => needs_settings,
        "snapshot-save-on-exit-toggle" => CommandState {
            enabled: has_settings && files,
            checked: settings.is_some_and(|s| s.save_snapshot_on_exit.is_some()),
        },
        "config-load" | "config-save" | "config-reset" => CommandState::enabled(true),
        "csl-load" => host_can(
            target,
            HostRequest::RunCsl {
                text: String::new(),
                folder: None,
            },
        ),
        "csl-stop" => CommandState::enabled(target.csl_running()),
        "csl-log-save" => CommandState::enabled(
            target
                .csl_log()
                .is_some_and(|log| !log.entries().is_empty()),
        ),
        "cpclib-tools-automatically-toggle" => toggle(settings.is_some_and(|s| s.download_tools)),
        "cpclib-tools-download" => CommandState::enabled(cfg!(all(feature = "assembler", not(target_arch = "wasm32")))),
        "files-watch-toggle" => CommandState {
            enabled: has_settings && files,
            checked: settings.is_some_and(|s| s.watch_files),
        },
        "snapshot-version-2" | "snapshot-version-3" => toggle(
            settings.is_some_and(|s| s.snapshot_version == if id.ends_with('2') { 2 } else { 3 }),
        ),
        "tools-disc-catalog" => CommandState::enabled(true),
        "tools-disc-convert" => CommandState::enabled(true),
        "assembler-open" | "build-project-open" | "csl-open" | "basic-open" => CommandState::enabled(target.can(&HostRequest::OpenSource {
            view: View::Assembler,
            file: PathBuf::new(),
            text: String::new(),
            line: None,
        })),
        "build-target" | "build-target-open" => CommandState::enabled(target.can(&HostRequest::Build {
            target: String::new(),
            open: false,
        })),
        "assembler-language-server" => {
            CommandState::enabled(target.can(&HostRequest::LanguageServer(PathBuf::new())))
        }
        "assembler-save" | "build-project-save" | "csl-save" | "basic-save" | "screen-save-picture" | "screen-save-bytes" => {
            CommandState::enabled(target.can(&HostRequest::SaveFrom {
                view: View::Screen,
                id: "",
                file: PathBuf::new(),
            }))
        }
        "file-write" => CommandState::enabled(target.can(&HostRequest::SaveFile {
            name: String::new(),
            data: Vec::new(),
        })),
        "program-put" | "program-start" => CommandState::enabled(true),
        "compare-file-a" | "compare-file-b" => CommandState::enabled(target.can(&HostRequest::Compare {
            side: 0,
            name: String::new(),
            sna: Vec::new(),
        })),
        _ => return None,
    })
}
