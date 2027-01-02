//! `bemu`: boots a machine with the given CRTC/disc(s)/snapshot, for
//! manually testing the emulator against real-world software.
//!
//! ```text
//! bemu [--crtc 0-4] [--dsk path] [--dsk-b path] [--sna path]
//!         [--screenshot dir [--seconds N] [--every N|Nf] [--from S]] [--console] [--mute]
//!         [--record file [--seconds N]] [--type text [--type-at N]] [--display raw]
//!         [--debug-server [--debug-port N] [--debug-paused]]
//! ```
//!
//! With `--console` (and no `--screenshot`/`--record`/`--debug-server`), drops into the
//! interactive monitor once everything is loaded: the commands of VICE's monitor (`help` at
//! its prompt lists them: `m`, `d`, `r`, `z`, `n`, `break`, `watch`, `hunt`...), on the
//! debugger the window and the debug server use.
//!
//! With `--screenshot <dir>`, runs headless instead: plays for `--seconds`
//! (default 30) real-time seconds of emulated time, saving a screenshot to
//! `<dir>` every `--every` seconds (default 2) - useful to eyeball what a
//! disc/snapshot does without a terminal to type commands into.
//!
//! Without `--console`, opens a live window, redrawn once per emulated
//! video frame (the CPC's own ~50Hz) with the keyboard driving the CPC's
//! keyboard matrix directly - for actually playing a game/demo rather than
//! debugging it. No menus, no mouse/joystick support yet: close the window
//! to quit.
//!
//! Sound: built with `--features audio`, the window plays the PSG on the
//! default audio output device (see `host_audio.rs`), and the device's
//! clock then sets the emulation speed; `--mute` turns it off. Without the
//! feature the window is silent.
//!
//! With `--record <file>` (e.g. `capture.mp4`), records a video, picture
//! and sound, through `ffmpeg` (which must be installed; the extension picks
//! the format, see `recorder.rs`). In the window, records what is played
//! until it is closed; with `--console` runs headless for `--seconds`
//! (default 30) of emulated time. Ctrl+C (or SIGTERM) ends a recording
//! early, the file being finished properly.
//!
//! `--type <text>` types `text` on the CPC keyboard once `--type-at`
//! seconds (default 3) of emulated time have passed ("\n" is RETURN), e.g.
//! `--dsk demo.dsk --type 'run"demo\n' --record demo.mp4`. Not in the
//! interactive monitor.
//!
//! Breakpoints stored in the snapshot by an assembler or another emulator
//! (REMU, ACE "BRKC", WinAPE "WABP" and "BRKS" chunks, see `bemu::snapshot`) are
//! set in the interactive monitor.
//!
//! `--debug-server` starts the HTTP debug server compatible with the
//! AMSpiriT-Lite web API on `127.0.0.1:6128` (`--debug-port` to change it),
//! see `bemu::debug_server`: in the window it is driven by it, with
//! `--console` the machine runs headless in real time (Ctrl+C to quit).
//!
//! `--mcp` is that debugger for an assistant, as a Model Context Protocol server: headless, the
//! protocol on the standard input and output (`--port`: over HTTP), see `bemu::debug_server`.
//!
//! `--sna` restores CPU registers, the base 64K of RAM, the CRTC's
//! registers, the gate array's ink/mode/ROM-paging state and the PSG's
//! registers (see `bemu::snapshot`); apply it after `--dsk` if the
//! software expects a particular disc already in the drive.

use bemu::debug_server::{DebugServer, RecordKind};
use bemu::disc_image::load_disc_file;
use bemu::display::DisplayFilter;
use bemu::fdc::FdcDrive;
use bemu::monitor::AnyMonitor;
use bemu::motherboard::Motherboard;
use bemu::keys_shown::KeysShown;
use bemu::overlay::Overlay;
use bemu::psg::AudioConfig;
use frontend::Frontend;
use bemu::typist::Typist;

mod cli;
mod frontend;
mod host_audio;
mod recorder;
mod session;
mod watch;

use cli::{parse_args, Args};

/// The monitor for a picture to look at, as `mode` shows it (a GT65's sync and black, see
/// `MonitorModel`): its black ink above the blanking, its hold knobs set.
fn viewing_monitor(mode: bemu::display::DisplayMode, black_level: u8, holds: (i8, i8)) -> Box<dyn AnyMonitor> {
    let mut monitor = mode.monitor();
    monitor.set_black_knob(black_level);
    monitor.set_holds(holds.0, holds.1);
    monitor
}

/// The monitor of the debug server's pictures: exact (no lifted black), its frames whole.
fn exact_monitor() -> Box<dyn AnyMonitor> {
    Box::new(bemu::monitor::ExactMonitor::default())
}

/// The CRO `--cart` names and its group; none for another cartridge. Which group is an error when
/// there are several and none is told.
fn cro_of(spec: &str) -> Result<Option<(bemu::roms::cro::Cro, Option<String>)>, String> {
    let (file, group) = bemu::roms::split_cro(spec);
    let (path, entry) = bemu::disc_image::split_disc_spec(file);
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let (name, image) = bemu::cartridge::unpacked(&bytes, path, entry)?;
    if !bemu::roms::cro::Cro::is_cro(&image) {
        return Ok(None);
    }
    let groups = bemu::cro::to_choose(spec, &image);
    if !groups.is_empty() {
        let groups: String = groups.iter().map(|(number, what)| format!("  {name}#{number}  {what}\n")).collect();
        return Err(format!("{name}: which of its groups? There are:\n{groups}"));
    }
    let cro = bemu::roms::cro::Cro::from_buffer(&image).map_err(|e| format!("{name}: {e}"))?;
    Ok(Some((cro, group.map(str::to_owned))))
}

fn insert_disc(path: &str, drive: FdcDrive, motherboard: &mut bemu::motherboard::Motherboard) {
    let image = load_disc_file(path).unwrap_or_else(|e| panic!("{e}"));
    motherboard.fdc_mut().insert_image(drive, Some(image));
}

/// Set by Ctrl+C / SIGTERM: the window and headless recording loops stop at
/// the next frame, so a recording is still finished properly.
static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn stop_requested() -> bool {
    STOP.load(std::sync::atomic::Ordering::Relaxed)
}

/// A flag of an extension this build leaves out.
#[allow(dead_code)]
fn without_feature(flag: &str, feature: &str) {
    eprintln!("{flag}: this bemu is built without the \"{feature}\" feature");
    std::process::exit(2);
}

/// `--csl`: the script's run, its screenshots rendered as `--display` says.
fn run_csl(args: &Args, script: &str) {
    use bemu::csl_runner::{CslRunner, FsFiles};
    use bemu::webp::{Animation, PictureFiles, Pictures};

    let mut files = FsFiles::default();
    for archive in &args.csl_archives {
        // a folder stands for the files it holds
        let paths: Vec<std::path::PathBuf> = match std::fs::read_dir(archive) {
            Ok(entries) => {
                let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
                paths.sort();
                paths
            }
            Err(_) => vec![archive.into()],
        };
        for path in paths.iter().filter(|p| p.is_file()) {
            let bytes = std::fs::read(path).unwrap_or_else(|e| {
                eprintln!("--csl-archive {}: {e}", path.display());
                std::process::exit(1)
            });
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            files = files.with_archive(&name, bytes);
        }
    }
    let animation = Animation::default();
    let pictures = match args.screenshot_format.as_str() {
        "png" => Pictures::Png,
        "webp" => Pictures::Webp(animation.clone()),
        other => {
            eprintln!("--screenshot-format {other:?}: png or webp");
            std::process::exit(2)
        }
    };
    let dir = args.screenshot_dir.as_deref().unwrap_or(".");
    let mut runner = CslRunner::with_io(Box::new(files), Box::new(PictureFiles(pictures)), dir);
    runner.set_display_filter(
        // a CSL's screenshots are single frames: no persistence to carry from one to the next
        (!args.display().is_raw()).then(|| args.display().filter_on(args.gpu, args.curvature(), 0.0)),
    );
    runner.set_monitor(args.display().monitor());
    runner.set_black_level(args.black_level);
    runner.set_holds(args.hhold, args.vhold);
    runner.set_drive_kind(0, args.drive_a);
    runner.set_drive_kind(1, args.drive_b);
    // (ga without it, as every run without the window)
    if let Some(precision) = args.precision {
        runner.set_precision(precision);
    }
    runner.set_verbose(true);
    match runner.run_file(script) {
        Ok(report) => {
            for ignored in report.ignored {
                eprintln!("ignored: {ignored}");
            }
            if !animation.is_empty() {
                let stem = std::path::Path::new(script).file_stem().unwrap_or_default();
                let path = std::path::Path::new(dir).join(stem).with_extension("webp");
                match animation.write(&path, args.frame_ms) {
                    Ok(written) => {
                        for (path, frames) in written {
                            eprintln!("{}: {frames} frame(s)", path.display());
                        }
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1)
                    }
                }
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}

fn main() {
    // started by the bndbuild window: this process is bndbuild
    #[cfg(feature = "assembler")]
    if let Some(code) = bemu::builder::asked() {
        std::process::exit(code);
    }
    // (started by the system, from the Finder: in the disc's root, where nothing is the user's)
    #[cfg(target_os = "macos")]
    if std::os::unix::process::parent_id() == 1
        && std::env::current_dir().is_ok_and(|folder| folder == std::path::Path::new("/"))
    {
        if let Some(home) = std::env::var_os("HOME") {
            let _ = std::env::set_current_dir(home);
        }
    }
    let args = parse_args();
    // started by a build: what it asks is for the window that runs the build
    #[cfg(feature = "assembler")]
    if bemu::handover::give(std::env::args().skip(1)) {
        println!("Opened in the bemu that runs the build");
        return;
    }
    #[cfg(feature = "update")]
    if let Some(channel) = &args.update {
        use bemu::update::Channel;
        let channel = if channel == "latest" { Channel::Latest } else { Channel::Release };
        match bemu::update::run(channel, &mut |step| eprintln!("{step}")) {
            Ok(done) => println!("{done}"),
            Err(error) => {
                eprintln!("bemu is not updated: {error}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Some(script) = &args.csl {
        return run_csl(&args, script);
    }
    let mut filter = args.display().filter_on(args.gpu, args.curvature(), args.afterglow());
    if args.record.is_some() {
        // Only when recording: elsewhere (the interactive monitor) Ctrl+C
        // keeps its usual meaning.
        ctrlc::set_handler(|| STOP.store(true, std::sync::atomic::Ordering::Relaxed))
            .expect("cannot install the Ctrl+C handler");
    }

    let builder = args.machine_spec().and_then(|spec| spec.builder()).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    let mut motherboard = builder.build();
    // the cards with files and jumpers: each built as the menus build it, from what the settings keep
    let devices = args.device_files().unwrap_or_else(|e| panic!("{e}"));
    for card in bemu::commands::cards::CARDS.iter().filter(|card| args.wants(card)) {
        let Some(plug) = card.plug else {
            without_feature(card.flag, card.feature);
            continue;
        };
        match plug(&mut motherboard, &devices) {
            Ok(said) => eprintln!("{said}"),
            Err(e) => panic!("{}: {e}", card.flag),
        }
    }
    if args.vn96 {
        #[cfg(feature = "ext-link")]
        motherboard.plug_printer(Box::<bemu::link::Vn96>::default());
        #[cfg(not(feature = "ext-link"))]
        without_feature("--vn96", "link");
    }
    if args.link_cable {
        #[cfg(feature = "ext-link")]
        motherboard.plug_printer(Box::<bemu::link::CableEnd>::default());
        #[cfg(not(feature = "ext-link"))]
        without_feature("--link-cable", "link");
    }
    if (args.link_host.is_some() || args.link_join.is_some()) && !args.window() {
        eprintln!("--link-host and --link-join need the window");
    }
    #[cfg(feature = "ext-albireo")]
    if args.albireo_mouse {
        let port = motherboard.expansion_port_mut();
        if let Some(board) = port.and_then(|port| port.device_mut::<bemu::ch376::Albireo>()) {
            board.plug_mouse(true);
        }
    }
    // the cartridge's REMU, BRKC... chunks: its labels and breakpoints, as a snapshot's
    let mut cartridge_breakpoints = bemu::snapshot::SnapshotBreakpoints::default();
    let cro = args.cart.as_ref().and_then(|spec| cro_of(spec).unwrap_or_else(|e| panic!("--cart {e}")));
    if let Some((cro, group)) = &cro {
        let put = bemu::cro::put(&mut motherboard, cro, group.as_deref(), bemu::cro::Machine::Best);
        let (what, set) = put.unwrap_or_else(|e| panic!("--cart {e}"));
        eprintln!("{what}");
        if set.is_some_and(|set| set.multiface.is_some()) {
            eprintln!("--cart: the ROM of its Multiface II is left out (Machine > Expansions)");
        }
    }
    if let Some(spec) = args.cart.as_ref().filter(|_| cro.is_none()) {
        let cartridge =
            bemu::asic::Cartridge::load_file(spec).unwrap_or_else(|e| panic!("--cart {e}"));
        eprintln!("{spec}: a cartridge of {}K", cartridge.page_count() * 16);
        cartridge_breakpoints = bemu::snapshot::breakpoints_of_cartridge(&cartridge);
        for what in &cartridge_breakpoints.ignored {
            eprintln!("{spec}: breakpoint not supported: {what}");
        }
        if !cartridge_breakpoints.symbols.is_empty() || !cartridge_breakpoints.is_empty() {
            eprintln!(
                "{spec}: {} symbol(s), {} breakpoint(s)",
                cartridge_breakpoints.symbols.len(),
                cartridge_breakpoints.len()
            );
        }
        motherboard.insert_cartridge(Some(cartridge));
        motherboard.restart();
    }
    for (slot, path) in &args.roms {
        let data = bemu::roms::load_rom(path).unwrap_or_else(|e| panic!("--rom {e}"));
        motherboard
            .set_upper_rom(*slot, Some(&data))
            .unwrap_or_else(|e| panic!("{path}: {e}"));
        eprintln!("{path}: upper ROM {slot}");
    }
    if (args.dsk_a.is_some() || args.dsk_b.is_some()) && !motherboard.has_disc_interface() {
        eprintln!(
            "--dsk: this {} has no disc interface (--ddi adds one)",
            args.model.name()
        );
    }

    motherboard
        .fdc_mut()
        .set_drive_kind(FdcDrive::A, args.drive_a);
    motherboard
        .fdc_mut()
        .set_drive_kind(FdcDrive::B, args.drive_b);
    if let Some(mice) = args.multiplay {
        motherboard.plug_expansion(Box::new(bemu::mice::MultiPlay::new(mice)));
    }
    if let Some(path) = &args.dsk_a {
        insert_disc(path, FdcDrive::A, &mut motherboard);
    }
    if let Some(path) = &args.dsk_b {
        insert_disc(path, FdcDrive::B, &mut motherboard);
    }
    if args.save_discs {
        // (the paths the session keeps and watches)
        let full = |disc: &Option<String>| disc.as_deref().map(bemu_base::file::full);
        motherboard.set_disc_file(FdcDrive::A, full(&args.dsk_a));
        motherboard.set_disc_file(FdcDrive::B, full(&args.dsk_b));
    }
    for (drive, key) in [(FdcDrive::A, &args.gotek), (FdcDrive::B, &args.gotek_b)] {
        let Some(key) = key else { continue };
        #[cfg(not(feature = "ext-gotek"))]
        {
            let _ = (drive, key);
            without_feature("--gotek", "gotek");
        }
        #[cfg(feature = "ext-gotek")]
        {
            bemu::gotek::plug(motherboard.fdc_mut(), drive, std::path::Path::new(key))
                .unwrap_or_else(|e| panic!("--gotek {e}"));
            eprintln!("drive {drive:?} is a Gotek: {key}");
        }
    }
    if let Some(path) = &args.cdt {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let tape = bemu::tape::Tape::from_bytes(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        for note in &tape.notes {
            eprintln!("{path}: {note}");
        }
        eprintln!("{path}: {:.0} s of tape", tape.duration_seconds());
        motherboard.insert_tape(Some(tape));
    }
    let mut breakpoints = cartridge_breakpoints;
    if let Some(path) = &args.sna {
        bemu::snapshot::load_sna(&mut motherboard, path).unwrap_or_else(|e| panic!("{e}"));
        if motherboard.model() != args.model {
            eprintln!(
                "{path}: a CPC {} snapshot, run as such",
                motherboard.model().name()
            );
        }
        let of_snapshot = bemu::snapshot::load_breakpoints(path).unwrap_or_else(|e| panic!("{e}"));
        for what in &of_snapshot.ignored {
            eprintln!("snapshot breakpoint not supported: {what}");
        }
        breakpoints.extend(of_snapshot);
    }
    for path in &args.symbols {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let (symbols, ignored) = bemu::symbols::SymbolTable::parse_file(&text);
        for line in ignored.iter().take(5) {
            eprintln!("{path}: not a symbol: {line}");
        }
        eprintln!("{path}: {} symbol(s)", symbols.len());
        breakpoints.symbols.extend(&symbols);
    }
    let monitor_mode = args.screenshot_dir.is_none()
        && !args.window()
        && args.record.is_none()
        && !args.debug_server();
    if !breakpoints.is_empty() && !monitor_mode && !args.debug_server() {
        eprintln!(
            "{} snapshot breakpoint(s), used by the interactive monitor and the debug server only",
            breakpoints.len()
        );
    }
    // What a run writes at its end (a recording, the sound, the printer's sheets) survives
    // Ctrl+C: the loops stop at the next frame. Not in the interactive monitor, where Ctrl+C
    // keeps its usual meaning.
    if !monitor_mode
        && (args.dmp2000.is_some() || args.record_wav.is_some() || args.record_ym.is_some())
    {
        ctrlc::set_handler(|| STOP.store(true, std::sync::atomic::Ordering::Relaxed)).ok();
    }
    start_sound_export(&args, &mut motherboard);
    let autorun = args.autorun.then(|| autorun_text(&args, &motherboard)).flatten();
    let autorunning = autorun.is_some();
    // (from the start of the run: a snapshot of bemu's brings the time its machine had)
    let type_at = motherboard.t_state_counter().value() as f64 / T_STATES_PER_SECOND as f64 + args.type_at;
    let typed = match (autorun, &args.text) {
        (Some(autorun), Some(text)) => Some(format!("{autorun}{text}")),
        (autorun, text) => autorun.or_else(|| text.clone()),
    };
    let mut typist = match &args.basic {
        Some(file) => {
            let source =
                std::fs::read_to_string(file).unwrap_or_else(|e| panic!("--basic {file}: {e}"));
            Some(Typist::with_basic(
                typed.as_deref().unwrap_or(""),
                source,
                type_at,
                motherboard.keyboard_layout(),
            ))
        }
        // --autorun: typed as soon as the firmware waits for a key (UniDOS and the M4 boot for
        // longer: what is typed before is lost)
        None if autorunning => typed
            .as_deref()
            .map(|text| bemu::autorun::typist(text, &motherboard)),
        None => typed
            .as_deref()
            .map(|text| Typist::new(text, type_at, motherboard.keyboard_layout())),
    };
    if typist.is_some() && monitor_mode {
        eprintln!("--type is ignored in the interactive monitor");
    }
    let mut reloader = args.watch.then(|| Reloader::new(&args));
    if reloader.is_some() && !(args.window() || args.debug_server()) {
        eprintln!("--watch needs the window or --debug-server");
    }

    match args.screenshot_dir.clone() {
        Some(dir) => run_headless(
            &mut motherboard,
            &dir,
            args.seconds,
            args.every,
            args.from,
            &mut typist,
            args.display(),
            filter.as_mut(),
            args.black_level,
            (args.hhold, args.vhold),
            (args.overlay, args.overlay_interrupts),
            args.show_keys,
        ),
        None if args.window() => {
            let server = start_debug_server(&args, &breakpoints, &mut motherboard);
            // without the server, the window's own debugger: the same symbols and breakpoints
            let debugger = match server {
                Some(server) => Ok(server),
                None => {
                    let mut debugger = bemu::commands::debugger();
                    debugger.set_access(args.debug_access());
                    debugger.set_remote_files(args.debug_files());
                    prime_debugger(&mut debugger, &breakpoints, args.project.as_deref(), &mut motherboard);
                    Err(debugger)
                }
            };
            session::run_window(
                &mut motherboard,
                builder,
                &args,
                &mut typist,
                &mut reloader,
                debugger,
            )
        }
        None if args.debug_server() => {
            let mut server = start_debug_server(&args, &breakpoints, &mut motherboard).unwrap();
            run_debug_server(&mut motherboard, &mut server, &mut typist, &mut reloader, filter.as_mut(), args.record_live)
        }
        None if args.record.is_some() => run_recording(
            &mut motherboard,
            args.record.as_deref().unwrap(),
            args.seconds,
            &mut typist,
            filter.as_mut(),
            args.display(),
            args.black_level,
            (args.hhold, args.vhold),
            args.record_live,
            args.show_keys,
            #[cfg(feature = "drive-sounds")]
            args.drive_sounds,
            #[cfg(feature = "keyboard-sounds")]
            args.keyboard_sounds,
        ),
        None => {
            // the debugger of the window and of the API, driven from the terminal
            let mut debugger = bemu::commands::debugger();
            prime_debugger(&mut debugger, &breakpoints, args.project.as_deref(), &mut motherboard);
            run_monitor(&mut motherboard, &mut debugger);
        }
    }
    finish_sound_export(&mut motherboard);
    motherboard.save_modified_discs();
    if let Some(prefix) = &args.dmp2000 {
        finish_printer_export(&motherboard, prefix);
    }
    if let Some(path) = &args.save_sna {
        match bemu::snapshot::save_sna(&motherboard, path) {
            Ok(()) => {
                let full =
                    std::fs::canonicalize(path).map_or(path.clone(), |p| p.display().to_string());
                eprintln!("snapshot saved: {full}")
            }
            Err(e) => eprintln!("cannot save the snapshot: {e}"),
        }
    }
}

/// `--record-ym` / `--record-wav`: the sound exported, see `bemu::sound_export`.
struct SoundExport {
    ym: Option<String>,
    wav_path: Option<String>,
    /// Opened with the first samples, at the rate they come at.
    wav: Option<bemu::sound_export::WavWriter<std::io::BufWriter<std::fs::File>>>,
}

thread_local! {
    static SOUND_EXPORT: std::cell::RefCell<Option<SoundExport>> = const { std::cell::RefCell::new(None) };
    /// What was said of the recordings since [`take_record_notes`], for `GET /api/record`.
    static RECORD_NOTES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Something said of a recording (a file written, a failure), kept for `GET /api/record` to tell.
fn record_note(text: String) {
    RECORD_NOTES.with(|notes| {
        let mut notes = notes.borrow_mut();
        // (no debugger takes them in the runs without one)
        if notes.len() < 64 {
            notes.push(text);
        }
    });
}

/// The same, on the terminal too.
fn record_said(text: String) {
    eprintln!("{text}");
    record_note(text);
}

fn take_record_notes() -> Vec<String> {
    RECORD_NOTES.with(|notes| std::mem::take(&mut *notes.borrow_mut()))
}
/// Whether the WAV export runs: checked first, as the loops call [`poll_sound_export`] often.
static WAV_EXPORT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn start_sound_export(args: &Args, motherboard: &mut Motherboard) {
    if let Some(path) = &args.record_ym {
        start_ym(path, motherboard);
    }
    if let Some(path) = &args.record_wav {
        start_wav(path, motherboard);
    }
}

fn with_sound_export<R>(f: impl FnOnce(&mut SoundExport) -> R) -> R {
    SOUND_EXPORT.with(|export| {
        f(export.borrow_mut().get_or_insert_with(|| SoundExport {
            ym: None,
            wav_path: None,
            wav: None,
        }))
    })
}

/// Record the AY registers (and the cards' AYs) from now on, in a YM6 file when it ends.
fn start_ym(path: &str, motherboard: &mut Motherboard) {
    motherboard.psg_mut().log_frames(true);
    for (_, chip) in motherboard.expansion_sound_chips() {
        chip.log_frames(true);
    }
    with_sound_export(|export| export.ym = Some(path.to_owned()));
}

/// Record the sound from now on, in a WAV file.
fn start_wav(path: &str, motherboard: &mut Motherboard) {
    if motherboard.psg().audio_config().is_none() {
        motherboard.set_audio_output(Some(RECORD_AUDIO()));
    }
    with_sound_export(|export| {
        export.wav_path = Some(path.to_owned());
        export.wav = None;
    });
    WAV_EXPORT.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn recording_ym() -> bool {
    SOUND_EXPORT.with(|export| export.borrow().as_ref().is_some_and(|e| e.ym.is_some()))
}

fn recording_wav() -> bool {
    WAV_EXPORT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Samples the main loop took: into the WAV file.
fn export_samples(motherboard: &Motherboard, samples: &[f32]) {
    if !WAV_EXPORT.load(std::sync::atomic::Ordering::Relaxed) || samples.is_empty() {
        return;
    }
    SOUND_EXPORT.with(|export| {
        let mut export = export.borrow_mut();
        let Some(export) = export.as_mut() else {
            return;
        };
        if export.wav.is_none() {
            let (Some(path), Some(config)) = (&export.wav_path, motherboard.psg().audio_config())
            else {
                return;
            };
            let opened = std::fs::File::create(path).and_then(|file| {
                bemu::sound_export::WavWriter::new(
                    std::io::BufWriter::new(file),
                    config.sample_rate,
                    config.nb_channels() as u16,
                )
            });
            match opened {
                Ok(wav) => export.wav = Some(wav),
                Err(e) => {
                    record_said(format!("{path}: {e}"));
                    WAV_EXPORT.store(false, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
            }
        }
        if let Some(Err(e)) = export.wav.as_mut().map(|wav| wav.samples(samples)) {
            record_said(format!("WAV export stopped: {e}"));
            WAV_EXPORT.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    });
}

/// For the loops that take no samples themselves (headless, debug server): a frame's samples
/// at a time.
fn poll_sound_export(motherboard: &mut Motherboard) {
    if WAV_EXPORT.load(std::sync::atomic::Ordering::Relaxed)
        && motherboard.psg().pending_samples() >= 2048
    {
        let samples = motherboard.take_audio_samples();
        export_samples(motherboard, &samples);
    }
}

/// What the DMP2000 printed: its text, its bytes, its sheets.
fn finish_printer_export(motherboard: &Motherboard, prefix: &str) {
    let printer = motherboard
        .printer_port()
        .and_then(|port| port.device())
        .and_then(|device| device.as_any().downcast_ref::<bemu::dmp2000::Dmp2000>());
    let Some(printer) = printer else { return };
    if printer.raw().is_empty() {
        eprintln!("the DMP2000 received nothing");
        return;
    }
    match printer.write_files(prefix) {
        Ok(files) => {
            for file in files {
                eprintln!("printed: {}", file.display());
            }
        }
        Err(e) => eprintln!("{prefix}: {e}"),
    }
}

fn finish_sound_export(motherboard: &mut Motherboard) {
    finish_wav(motherboard);
    finish_ym(motherboard);
}

/// The WAV file finished.
fn finish_wav(motherboard: &mut Motherboard) {
    let samples = motherboard.take_audio_samples();
    export_samples(motherboard, &samples);
    WAV_EXPORT.store(false, std::sync::atomic::Ordering::Relaxed);
    let (wav, path) = with_sound_export(|export| (export.wav.take(), export.wav_path.take()));
    if let (Some(wav), Some(path)) = (wav, path) {
        match wav.finish() {
            Ok(_) => record_said(format!("sound saved: {path}")),
            Err(e) => record_said(format!("{path}: {e}")),
        }
    }
}

/// The YM files written, the AY registers no longer recorded.
fn finish_ym(motherboard: &mut Motherboard) {
    let Some(path) = with_sound_export(|export| export.ym.take()) else {
        return;
    };
    let frames = motherboard.psg_mut().take_logged_frames();
    motherboard.psg_mut().log_frames(false);
    let song = std::path::Path::new(&path)
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    match std::fs::write(&path, bemu::sound_export::ym6(&frames, 50, &song)) {
        Ok(()) => record_said(format!("{path}: {} frames of AY registers", frames.len())),
        Err(e) => record_said(format!("{path}: {e}")),
    }
    // the cards' AYs (a PlayCity's: file.right.ym and file.left.ym)
    for (side, chip) in motherboard.expansion_sound_chips() {
        let side_path = std::path::Path::new(&path).with_extension(format!("{side}.ym"));
        let frames = chip.take_logged_frames();
        chip.log_frames(false);
        match std::fs::write(
            &side_path,
            bemu::sound_export::ym6(&frames, 50, &format!("{song} {side}")),
        ) {
            Ok(()) => eprintln!("{}: the {side} AY of a card", side_path.display()),
            Err(e) => eprintln!("{}: {e}", side_path.display()),
        }
    }
}

/// T-states per second at the CPC's 4MHz clock.
const T_STATES_PER_SECOND: usize = 4_000_000;

/// `--autorun`: what to type for the disc in drive A, else the tape (see `bemu::autorun`).
fn autorun_text(args: &Args, motherboard: &Motherboard) -> Option<String> {
    let disc = args
        .dsk_a
        .as_ref()
        .and_then(|_| motherboard.fdc().image(FdcDrive::A));
    if let Some(disc) = disc {
        let text = bemu::autorun::disc_command(disc);
        if text.is_none() {
            eprintln!("--autorun: nothing to run on the disc in drive A");
        }
        return text;
    }
    if args.cdt.is_some() {
        return Some(bemu::autorun::tape_command(
            motherboard.has_disc_interface(),
        ));
    }
    if args.cart.is_none() {
        eprintln!("--autorun: no --dsk or --cdt to start");
    }
    None
}

/// `--watch`: the machine takes the files again when they change.
struct Reloader {
    watcher: watch::Watcher,
    /// The snapshot, which the machine restarts from when a disc changes too.
    sna: Option<String>,
    text: Option<String>,
    type_at: f64,
}

impl Reloader {
    fn new(args: &Args) -> Self {
        Self::watching(
            [
                args.sna.clone(),
                args.dsk_a.clone(),
                args.dsk_b.clone(),
                args.cdt.clone(),
            ],
            args.text.clone(),
            args.type_at,
        )
    }

    /// Watch the snapshot, the discs of drive A and B and the tape `files` (the menus' media).
    fn watching(files: [Option<String>; 4], text: Option<String>, type_at: f64) -> Self {
        let [sna, dsk_a, dsk_b, cdt] = files;
        let files = [
            (sna.clone(), watch::Kind::Sna),
            (dsk_a, watch::Kind::Dsk(FdcDrive::A)),
            (dsk_b, watch::Kind::Dsk(FdcDrive::B)),
            (cdt, watch::Kind::Cdt),
        ];
        let watcher = watch::Watcher::new(
            files
                .into_iter()
                .filter_map(|(path, kind)| path.map(|path| (path, kind))),
        );
        if watcher.is_empty() {
            eprintln!("--watch: nothing to watch (--sna, --dsk, --dsk-b, --cdt)");
        } else {
            eprintln!(
                "watching {}",
                watcher.paths().collect::<Vec<_>>().join(", ")
            );
        }
        Self {
            watcher,
            sna,
            text,
            type_at,
        }
    }

    /// Take the files that changed:
    /// - a disc goes in the drive again, a tape in the deck (rewound);
    /// - then the snapshot, if there is one, is loaded again (when it changed, or the disc did:
    ///   the machine starts again from it);
    /// - without a snapshot, a new disc or tape switches the machine off and on, and `--type` is
    ///   typed again.
    fn poll(&mut self, motherboard: &mut Motherboard, typist: &mut Option<Typist>) {
        // the discs the emulator itself saved did not change from outside
        for path in motherboard.take_saved_disc_files() {
            self.watcher.retake(&path);
        }
        let changed = self.watcher.changed();
        if changed.is_empty() {
            return;
        }
        let mut restart = false;
        for (path, kind) in &changed {
            match kind {
                watch::Kind::Dsk(drive) => match load_disc_file(path) {
                    Ok(image) => {
                        motherboard.fdc_mut().insert_image(*drive, Some(image));
                        eprintln!("{path}: changed, inserted again");
                        restart = true;
                    }
                    Err(e) => eprintln!("{path}: changed, but {e}"),
                },
                watch::Kind::Cdt => {
                    let tape = std::fs::read(path)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| bemu::tape::Tape::from_bytes(&bytes));
                    match tape {
                        Ok(tape) => {
                            motherboard.insert_tape(Some(tape));
                            eprintln!("{path}: changed, inserted again");
                            restart = true;
                        }
                        Err(e) => eprintln!("{path}: changed, but {e}"),
                    }
                }
                watch::Kind::Sna => restart = true,
            }
        }
        if !restart {
            return;
        }
        match &self.sna {
            Some(path) => match bemu::snapshot::load_sna(motherboard, path) {
                Ok(()) => eprintln!("{path}: loaded again"),
                Err(e) => eprintln!("{e}"),
            },
            None => {
                motherboard.power_cycle();
                let now = motherboard.t_state_counter().value() as f64 / T_STATES_PER_SECOND as f64;
                let layout = motherboard.keyboard_layout();
                *typist = self
                    .text
                    .as_deref()
                    .map(|text| Typist::new(text, now + self.type_at, layout));
                eprintln!("machine switched off and on");
            }
        }
    }
}

fn type_due_keys(typist: &mut Option<Typist>, motherboard: &mut Motherboard) {
    if let Some(typist) = typist {
        typist.update(motherboard);
    }
}

#[allow(clippy::too_many_arguments)] // the command line's options for a headless run
fn run_headless(
    motherboard: &mut bemu::motherboard::Motherboard,
    dir: &str,
    seconds: u64,
    every: cli::Every,
    from: f64,
    typist: &mut Option<Typist>,
    mode: bemu::display::DisplayMode,
    filter: &mut dyn DisplayFilter,
    black_level: u8,
    holds: (i8, i8),
    show_overlay: (bool, bool),
    show_keys: bool,
) {
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{dir}: {e}"));
    let mut overlay = Overlay::showing(show_overlay.0, show_overlay.1);

    // (a snapshot of bemu's brings the time its machine had: the run's is counted from here)
    let begin = motherboard.t_state_counter().value();
    let target_t_states = begin + seconds as usize * T_STATES_PER_SECOND;
    // The first screenshot is taken as soon as a frame is available from
    // `from`, the rest paced `every` apart from there.
    let mut next_shot_at = begin + (from * T_STATES_PER_SECOND as f64) as usize;
    let mut shot = 0usize;
    let save = |frame: &image::RgbImage,
                keys: &Option<KeysShown>,
                shot: usize,
                filter: &mut dyn DisplayFilter,
                at: usize| {
        let path = format!("{dir}/frame_{shot:04}.png");
        // The raw mode keeps the monitor's own frame, as the test suites do.
        let mut picture = if mode.is_raw() {
            frame.clone()
        } else {
            filter.render_to_image(frame)
        };
        if let Some(keys) = keys {
            keys.draw(&mut picture);
        }
        let saved = picture.save(&path);
        saved.unwrap_or_else(|e| panic!("{path}: {e}"));
        eprintln!("[{:>9.3}s] {path}", (at - begin) as f64 / T_STATES_PER_SECOND as f64);
    };

    let every_t_states = match every {
        cli::Every::Seconds(seconds) => ((seconds * T_STATES_PER_SECOND as f64) as usize).max(1),
        cli::Every::Frames(frames) => {
            // One monitor follows the beam all along: every frame is whole and in order.
            while motherboard.t_state_counter().value() < next_shot_at.min(target_t_states)
                && !stop_requested()
            {
                motherboard.execute_next_opcode_no_video();
                type_due_keys(typist, motherboard);
                poll_sound_export(motherboard);
            }
            let mut monitor = viewing_monitor(mode, black_level, holds);
            motherboard.watch_io_writes(overlay.is_some());
            let mut seen = 0u64;
            let mut keys = show_keys.then(KeysShown::default);
            while motherboard.t_state_counter().value() < target_t_states && !stop_requested() {
                type_due_keys(typist, motherboard);
                poll_sound_export(motherboard);
                let frame = bemu::frame::step_video(motherboard, &mut *monitor);
                if let Some(overlay) = &mut overlay {
                    bemu::frame::note_io_writes(overlay, motherboard, &*monitor);
                }
                if let Some(mut frame) = frame {
                    if let Some(overlay) = &mut overlay {
                        overlay.draw_and_clear(&mut frame);
                    }
                    follow_keys(&mut keys, motherboard);
                    if seen.is_multiple_of(frames) {
                        save(
                            &frame,
                            &keys,
                            shot,
                            filter,
                            motherboard.t_state_counter().value(),
                        );
                        shot += 1;
                    }
                    seen += 1;
                    monitor.recycle(frame);
                }
            }
            eprintln!("{shot} screenshot(s) over {seconds}s emulated, saved to {dir}/");
            return;
        }
    };

    while motherboard.t_state_counter().value() < target_t_states && !stop_requested() {
        while motherboard.t_state_counter().value() < next_shot_at.min(target_t_states)
            && !stop_requested()
        {
            // between screenshots, run without collecting video (cheaper)
            motherboard.execute_next_opcode_no_video();
            type_due_keys(typist, motherboard);
            poll_sound_export(motherboard);
        }
        if motherboard.t_state_counter().value() >= target_t_states {
            break;
        }

        let mut monitor = viewing_monitor(mode, black_level, holds);
        let mut frame = None;
        // the writes of the frame captured only
        motherboard.watch_io_writes(overlay.is_some());
        // Capture the next whole frame once due, rather than every tick:
        // matches how the CSL runner and play_demo grab a screenshot.
        while frame.is_none()
            && motherboard.t_state_counter().value() < target_t_states
            && !stop_requested()
        {
            type_due_keys(typist, motherboard);
            poll_sound_export(motherboard);
            frame = bemu::frame::step_video(motherboard, &mut *monitor);
            if let Some(overlay) = &mut overlay {
                bemu::frame::note_io_writes(overlay, motherboard, &*monitor);
            }
        }
        motherboard.watch_io_writes(false);
        let Some(mut frame) = frame else {
            break; // ran out of time mid-frame
        };
        if let Some(overlay) = &mut overlay {
            overlay.draw_and_clear(&mut frame);
        }
        // (those down now: the frames between two screenshots are not seen)
        let mut keys = show_keys.then(KeysShown::default);
        follow_keys(&mut keys, motherboard);

        save(
            &frame,
            &keys,
            shot,
            filter,
            motherboard.t_state_counter().value(),
        );
        shot += 1;
        next_shot_at = motherboard.t_state_counter().value() + every_t_states;
    }
    eprintln!("{shot} screenshot(s) over {seconds}s emulated, saved to {dir}/");
}

/// `--show-keys`: a frame has gone, the keys down in it.
fn follow_keys(keys: &mut Option<KeysShown>, motherboard: &Motherboard) {
    if let Some(keys) = keys {
        keys.frame(motherboard.keyboard(), motherboard.keyboard_layout());
    }
}

/// The format the PSG is recorded in when no audio device dictates it.
const RECORD_AUDIO: fn() -> AudioConfig = || AudioConfig::stereo(bemu::psg::OUTPUT_RATE_HZ);

fn start_recorder(
    path: &str,
    audio: Option<AudioConfig>,
    size: (usize, usize),
    plus: bool,
    live: bool,
) -> recorder::Recorder {
    recorder::Recorder::start(std::path::Path::new(path), size.0, size.1, audio, plus, live)
        .unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(1)
        })
}

fn finish_recorder(recorder: recorder::Recorder, path: &str) {
    match recorder::wait_on_terminal(recorder.finish(), std::path::Path::new(path)) {
        Ok(frames) => eprintln!(
            "{path}: {frames} frames ({:.1}s)",
            frames as f64 * 312.0 / 15625.0
        ),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}

/// `--record` with `--console`: run `seconds` of emulated time headless,
/// recording every frame and the sound.
fn run_recording(
    motherboard: &mut Motherboard,
    path: &str,
    seconds: u64,
    typist: &mut Option<Typist>,
    filter: &mut dyn DisplayFilter,
    mode: bemu::display::DisplayMode,
    black_level: u8,
    holds: (i8, i8),
    live: bool,
    show_keys: bool,
    #[cfg(feature = "drive-sounds")] drive_sounds: bool,
    #[cfg(feature = "keyboard-sounds")] keyboard_sounds: bool,
) {
    #[cfg(feature = "keyboard-sounds")]
    let mut keyboard = keyboard_sounds.then(bemu::keyboard_sound::KeyboardSound::default);
    #[cfg(feature = "drive-sounds")]
    let mut drive = drive_sounds.then(|| match bemu::drive_sound::Recording::kept() {
        Ok(recording) => {
            eprintln!("{}", bemu::drive_sound::CREDIT);
            bemu::drive_sound::DriveSound::new(recording)
        }
        Err(e) => {
            eprintln!("--drive-sounds: {e}");
            std::process::exit(1)
        }
    });
    let mut keys = show_keys.then(KeysShown::default);
    motherboard.set_audio_output(Some(RECORD_AUDIO()));
    let mut recorder = start_recorder(
        path,
        Some(RECORD_AUDIO()),
        filter.output_size(),
        motherboard.asic().is_some(),
        live,
    );
    let (width, height) = filter.output_size();
    let mut buffer = vec![0u32; width * height];
    let target_t_states = motherboard.t_state_counter().value() + seconds as usize * T_STATES_PER_SECOND;
    let mut monitor = viewing_monitor(mode, black_level, holds);
    while motherboard.t_state_counter().value() < target_t_states && !stop_requested() {
        type_due_keys(typist, motherboard);
        let frame = bemu::frame::step_video(motherboard, &mut *monitor);
        if let Some(frame) = frame {
            follow_keys(&mut keys, motherboard);
            filter.render(&frame, &mut buffer);
            if let Some(keys) = &keys {
                keys.draw_packed(&mut buffer, (width, height));
            }
            #[allow(unused_mut)] // (without the features of the drive's and the keyboard's sounds)
            let mut samples = motherboard.take_audio_samples();
            export_samples(motherboard, &samples);
            #[cfg(feature = "drive-sounds")]
            if let (Some(drive), Some(config)) = (&mut drive, motherboard.psg().audio_config()) {
                drive.mix(motherboard.fdc_mut(), &mut samples, if config.stereo { 2 } else { 1 }, config.sample_rate);
            }
            #[cfg(feature = "keyboard-sounds")]
            if let (Some(keyboard), Some(config)) = (&mut keyboard, motherboard.psg().audio_config()) {
                keyboard.mix(motherboard.keyboard(), &mut samples, if config.stereo { 2 } else { 1 }, config.sample_rate);
            }
            let recorded = recorder
                .samples(&samples)
                .and_then(|()| recorder.frame(&buffer));
            if let Err(e) = recorded {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }
    // The sound of the last, incomplete frame is not recorded: the video
    // ends with the last whole frame.
    finish_recorder(recorder, path);
}

/// Start the debug server if asked, with the snapshot's breakpoints set.
/// The symbols (`--sym`, a snapshot's chunks), the project (`--project`) and the snapshot's
/// breakpoints, in a debugger.
fn prime_debugger(
    debugger: &mut DebugServer,
    breakpoints: &bemu::snapshot::SnapshotBreakpoints,
    project: Option<&str>,
    motherboard: &mut Motherboard,
) {
    debugger.add_symbols(&breakpoints.symbols);
    // (--project: its names and notes, and the file they are written in from now on)
    if let Some(project) = project {
        match debugger.open_project(project) {
            Ok(read) => eprintln!("{read}"),
            Err(error) => eprintln!("{error}"),
        }
    }
    debugger.set_source_lines(breakpoints.lines.clone());
    for breakpoint in &breakpoints.exec {
        debugger.add_exec_breakpoint(breakpoint.address, motherboard);
    }
    for breakpoint in &breakpoints.advanced {
        debugger.add_advanced_breakpoint(breakpoint.clone(), motherboard);
    }
}

fn start_debug_server(
    args: &Args,
    breakpoints: &bemu::snapshot::SnapshotBreakpoints,
    motherboard: &mut Motherboard,
) -> Option<DebugServer> {
    if !args.debug_server() {
        return None;
    }
    if args.sna.is_none() {
        // A powered-on machine: boot the firmware to BASIC's prompt before
        // serving, so a debugger that connects at once (and loads a BASIC
        // program, reads BASIC's state) finds BASIC up rather than a boot in
        // progress. Run flat out, about half a second.
        while motherboard.t_state_counter().value() < bemu::debug_server::BASIC_BOOT_T_STATES {
            motherboard.execute_next_opcode_no_video();
        }
    }
    let mut server = bemu::commands::debugger();
    server.set_remote_files(args.debug_files());
    if args.mcp_on_standard_streams() {
        // the assistant that started bemu speaks on its standard input and listens to its
        // standard output; when it is gone (the input ends), so is bemu
        let ended = || STOP.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Err(e) = server.serve_mcp(std::io::BufReader::new(std::io::stdin()), mcp_output(), ended) {
            eprintln!("{e}");
            std::process::exit(1)
        }
        eprintln!("MCP server on the standard input and output");
        prime_debugger(&mut server, breakpoints, args.project.as_deref(), motherboard);
        if args.debug_paused {
            server.pause();
        }
        return Some(server);
    }
    let access = args.debug_access();
    for warning in access.warnings() {
        eprintln!("debug server: {warning}");
    }
    server.set_access(access);
    match server.listen(args.debug_port()).map(|()| server) {
        Ok(mut server) => {
            let address = std::net::SocketAddr::new(server.access().bind, args.debug_port());
            match args.mcp() {
                true => eprintln!("MCP server: http://{address}/mcp (the debug API: http://{address}/api/doc)"),
                false => eprintln!("debug server: http://{address}/api/doc"),
            }
            prime_debugger(&mut server, breakpoints, args.project.as_deref(), motherboard);
            if args.debug_paused {
                // Nothing has run yet: the debugger arms its breakpoints,
                // then resumes (POST /api/config {"paused":false}).
                server.pause();
            }
            Some(server)
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
}

/// Where the messages of `--mcp` are written: the standard output, which is then nobody else's.
/// Whatever the program or a library it uses prints there would be read as a message of the
/// protocol: on Unix the standard output becomes the standard error's for everything else.
fn mcp_output() -> Box<dyn std::io::Write + Send> {
    #[cfg(unix)]
    {
        use std::os::fd::{AsFd, AsRawFd};
        unsafe extern "C" {
            fn dup2(from: i32, to: i32) -> i32;
        }
        if let Ok(own) = std::io::stdout().as_fd().try_clone_to_owned() {
            // SAFETY: both descriptors are open, and the standard output's number stays one
            // (it now names what the standard error does).
            unsafe { dup2(std::io::stderr().as_raw_fd(), std::io::stdout().as_raw_fd()) };
            return Box::new(std::fs::File::from(own));
        }
    }
    Box::new(std::io::stdout())
}

/// The monitor in the terminal (`--console`): the commands of VICE's monitor (see
/// `bemu::debug_server`'s `monitor`), typed at a prompt while the machine is stopped. A command
/// that makes it run gives the prompt back when it stops: a checkpoint, the end of a step, or
/// Ctrl+C. It runs as fast as the host can, with no picture shown.
fn run_monitor(motherboard: &mut Motherboard, debugger: &mut DebugServer) {
    /// The machine runs: a signal stops it. At the prompt a signal is a request to leave (a
    /// terminal gives Ctrl+C there as a key, which ends the lines: this is a `kill`).
    static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let stop = std::sync::atomic::Ordering::Relaxed;
    ctrlc::set_handler(move || {
        if !RUNNING.load(stop) {
            std::process::exit(130);
        }
        STOP.store(true, stop);
    })
    .ok();
    let mut monitor = exact_monitor();
    let mut prompt = bemu::debug::Prompt::default();
    debugger.set_paused(true);
    print!("{}", debugger.monitor_stop(motherboard));
    while !debugger.quit_requested() {
        // (the completer owns the labels as they are now: the prompt holds it while it waits)
        let completer = debugger.monitor_completer();
        let completions = move |line: &str| {
            let completion = completer.complete(line);
            (completion.start, completion.candidates)
        };
        // (after `a` the lines are instructions, and an empty one ends them)
        let assembling = debugger.monitor_assembling().is_some();
        let Some(line) = prompt.line(&debugger.monitor_prompt(motherboard), Box::new(completions), assembling) else {
            break;
        };
        // (from here to the next prompt: a command that takes its time is not to be killed
        // half way through a file it writes)
        RUNNING.store(true, stop);
        let answer = debugger.monitor_entered(&line, motherboard);
        print!("{}", answer.output);
        if let Some(error) = &answer.error {
            eprintln!("{error}");
        }
        if !answer.running {
            RUNNING.store(false, stop);
            continue;
        }
        while !debugger.paused() && !debugger.quit_requested() {
            if stop_requested() {
                debugger.set_paused(true);
                break;
            }
            let turn = bemu::frame::turn(debugger, motherboard, &mut *monitor);
            turn.notices.iter().for_each(|notice| eprintln!("{notice}"));
            poll_sound_export(motherboard);
            bemu::frame::run_frame(motherboard, &mut *monitor, Some(debugger), None, 2 * FRAME_T_STATES);
            // (the traces, and what the commands of the checkpoints print: as they come)
            if !debugger.paused() {
                print!("{}", debugger.monitor_news());
            }
        }
        RUNNING.store(false, stop);
        STOP.store(false, stop);
        print!("{}", debugger.monitor_stop(motherboard));
    }
}

/// What the debug server without a window records at the API's word (`/api/record`), as the
/// window does for its menus: the sound by the export of `--record-wav` and `--record-ym`, the
/// video and the screenshots here, through the `--display` filter.
struct ServerRecordings<'f> {
    filter: &'f mut dyn DisplayFilter,
    /// `--record-live`: a video encoded while the machine runs.
    live: bool,
    buffer: Vec<u32>,
    video: Option<(recorder::Recorder, std::path::PathBuf)>,
    /// Videos stopped whose final file is being encoded (in the background).
    encodings: Vec<(recorder::Encoding, std::path::PathBuf)>,
    series: Option<session::Series>,
    /// Of a host's settings, the speed is followed here (see [`server_takes`]).
    settings: bemu::commands::HostSettings,
}

/// The commands the debug server without a window runs as a host: its speed, its recordings,
/// and the cards and ROM sets that keep their files in a host's settings. The others the
/// debugger cannot run itself need the window (the sound, the display, the keyboard).
fn server_takes(id: &str) -> bool {
    if id.starts_with("speed-") || RecordKind::of_command(id).is_some() {
        return true;
    }
    let of_a_card = bemu::commands::spec(id).is_some_and(|spec| {
        matches!(
            spec.path,
            ["Machine", "Expansions" | "ROMs", ..] | ["File", "Albireo" | "M4" | "Cartridge" | "C4CPC" | "PicoGX" | "Dandanator", ..]
        )
    });
    of_a_card && !id.starts_with("view-") && !id.ends_with("-window")
}

/// The commands' receiver of the debug server without a window: the machine, the debugger, and
/// of a host its settings and its recordings.
struct ServerHost<'a> {
    motherboard: &'a mut Motherboard,
    server: &'a mut DebugServer,
    settings: &'a mut bemu::commands::HostSettings,
    requests: &'a mut Vec<bemu::commands::HostRequest>,
    recording: &'a [RecordKind],
}

/// The recording of the menus as the API names it.
fn record_kind(recording: bemu::commands::Recording) -> RecordKind {
    use bemu::commands::Recording;
    match recording {
        Recording::Wav => RecordKind::Wav,
        Recording::Ym => RecordKind::Ym,
        Recording::Video => RecordKind::Video,
        Recording::ScreenshotSeries => RecordKind::Screenshots,
    }
}

impl bemu::commands::CommandTarget for ServerHost<'_> {
    fn motherboard(&self) -> &Motherboard {
        self.motherboard
    }
    fn motherboard_mut(&mut self) -> &mut Motherboard {
        self.motherboard
    }
    fn debugger(&self) -> Option<&DebugServer> {
        Some(self.server)
    }
    fn debugger_mut(&mut self) -> Option<&mut DebugServer> {
        Some(self.server)
    }
    fn debugger_and_motherboard(&mut self) -> Option<(&mut DebugServer, &mut Motherboard)> {
        Some((self.server, self.motherboard))
    }
    fn settings(&self) -> Option<&bemu::commands::HostSettings> {
        Some(self.settings)
    }
    fn settings_mut(&mut self) -> Option<&mut bemu::commands::HostSettings> {
        Some(self.settings)
    }
    fn request(&mut self, request: bemu::commands::HostRequest) -> Result<(), bemu::commands::CommandError> {
        if !self.can(&request) {
            return Err(bemu::commands::CommandError::Unsupported);
        }
        self.requests.push(request);
        Ok(())
    }
    fn can(&self, request: &bemu::commands::HostRequest) -> bool {
        use bemu::commands::HostRequest;
        matches!(request, HostRequest::StartRecording(..) | HostRequest::StopRecording(_))
    }
    fn is_recording(&self, recording: bemu::commands::Recording) -> bool {
        self.recording.contains(&record_kind(recording))
    }
}

impl ServerRecordings<'_> {
    fn running(&self) -> Vec<RecordKind> {
        RecordKind::ALL
            .into_iter()
            .filter(|kind| match kind {
                RecordKind::Wav => recording_wav(),
                RecordKind::Ym => recording_ym(),
                RecordKind::Video => self.video.is_some(),
                RecordKind::Screenshots => self.series.is_some(),
            })
            .collect()
    }

    /// A turn of the server has gone: the commands it handed over are run as the menus' are,
    /// and it is told what is recorded.
    fn serve(&mut self, server: &mut DebugServer, motherboard: &mut Motherboard) {
        use bemu::commands::{Arg, Command, HostRequest, Outcome};
        use bemu::debug_server::CommandArg;
        let mut requests = Vec::new();
        for (id, arg) in server.take_host_commands() {
            let command = match arg {
                Some(CommandArg::Number(number)) => Command::with_arg(&id, Arg::Number(number)),
                Some(CommandArg::Text(text)) => Command::with_arg(&id, Arg::Text(text)),
                None => Command::new(&id),
            };
            let recording = self.running();
            let mut host = ServerHost { motherboard, server, settings: &mut self.settings, requests: &mut requests, recording: &recording };
            match command.and_then(|command| command.execute(&mut host)) {
                Ok(Outcome::Done(Some(message))) => record_said(message),
                Ok(Outcome::Done(None)) => {}
                Ok(Outcome::NeedsArg(prompt)) => record_said(format!("{id}: {}: missing", prompt.title)),
                Err(e) => record_said(format!("{id}: {e}")),
            }
        }
        for request in requests {
            match request {
                HostRequest::StartRecording(recording, path) => {
                    let text = path.map_or_else(String::new, |path| path.to_string_lossy().into_owned());
                    self.start(record_kind(recording), &text, motherboard);
                }
                HostRequest::StopRecording(recording) => self.stop(record_kind(recording), motherboard),
                _ => {}
            }
        }
        self.encodings.retain_mut(|(encoding, path)| match encoding.poll() {
            Some(Ok(frames)) => {
                record_said(format!("{}: {frames} frames ({:.1}s) written", path.display(), frames as f64 * 312.0 / 15625.0));
                false
            }
            Some(Err(e)) => {
                record_said(e);
                false
            }
            None => true,
        });
        server.set_recording(&self.running());
        // (a WAV file that could not be made: its sound is no longer taken)
        if motherboard.psg().audio_config().is_some() {
            self.quieten(motherboard);
        }
        for note in take_record_notes() {
            server.record_note(note);
        }
    }

    fn start(&mut self, kind: RecordKind, text: &str, motherboard: &mut Motherboard) {
        match kind {
            RecordKind::Wav => start_wav(text, motherboard),
            RecordKind::Ym => start_ym(text, motherboard),
            RecordKind::Video => {
                let config = motherboard.psg().audio_config().unwrap_or_else(|| {
                    motherboard.set_audio_output(Some(RECORD_AUDIO()));
                    RECORD_AUDIO()
                });
                let (width, height) = self.filter.output_size();
                self.buffer = vec![0; width * height];
                let path = std::path::PathBuf::from(text);
                match recorder::Recorder::start(&path, width, height, Some(config), motherboard.asic().is_some(), self.live) {
                    Ok(recorder) => self.video = Some((recorder, path)),
                    Err(e) => {
                        self.quieten(motherboard);
                        return record_said(e);
                    }
                }
            }
            RecordKind::Screenshots => {
                let series = session::Series::parse(text);
                if let Err(e) = std::fs::create_dir_all(&series.folder) {
                    return record_said(format!("{}: {e}", series.folder.display()));
                }
                self.series = Some(series);
            }
        }
        record_said(format!("recording {text}"));
    }

    fn stop(&mut self, kind: RecordKind, motherboard: &mut Motherboard) {
        match kind {
            RecordKind::Wav => finish_wav(motherboard),
            RecordKind::Ym => finish_ym(motherboard),
            RecordKind::Video => {
                if let Some((recorder, path)) = self.video.take() {
                    record_said(format!("{}: encoding the video", path.display()));
                    self.encodings.push((recorder.finish(), path));
                }
            }
            RecordKind::Screenshots => {
                if let Some(series) = self.series.take() {
                    record_said(format!("{} screenshot(s) in {}", series.shot, series.folder.display()));
                }
            }
        }
        self.quieten(motherboard);
    }

    /// No device plays the sound here: it is made for a recording only, and with none left its
    /// samples would pile up.
    fn quieten(&mut self, motherboard: &mut Motherboard) {
        if self.video.is_none() && !recording_wav() {
            motherboard.set_audio_output(None);
        }
    }

    /// A whole frame has been drawn: into the video with its sound, and among the screenshots.
    fn frame(&mut self, frame: &image::RgbImage, motherboard: &mut Motherboard) {
        if let Some((recorder, _)) = &mut self.video {
            self.filter.render(frame, &mut self.buffer);
            let samples = motherboard.take_audio_samples();
            export_samples(motherboard, &samples);
            if let Err(e) = recorder.samples(&samples).and_then(|()| recorder.frame(&self.buffer)) {
                record_said(format!("recording stopped: {e}"));
                self.stop(RecordKind::Video, motherboard);
            }
        }
        if let Some(path) = self.series.as_mut().and_then(session::Series::due) {
            if let Err(e) = self.filter.render_to_image(frame).save(&path) {
                record_said(format!("{}: {e}", path.display()));
            }
        }
    }

    /// bemu ends: the video is written first (the sound's files are the export's, see `main`).
    fn finish(&mut self, motherboard: &mut Motherboard) {
        self.stop(RecordKind::Video, motherboard);
        self.stop(RecordKind::Screenshots, motherboard);
        for (encoding, path) in std::mem::take(&mut self.encodings) {
            match recorder::wait_on_terminal(encoding, &path) {
                Ok(frames) => eprintln!("{}: {frames} frames written", path.display()),
                Err(e) => eprintln!("{e}"),
            }
        }
    }
}

/// A frame has been made at `now`, the one before it due at `deadline`: when this one is due at
/// `speed`, and how long to wait for it. A machine that is late does not catch up.
fn paced(
    deadline: std::time::Instant,
    now: std::time::Instant,
    frame: std::time::Duration,
    speed: bemu::commands::Speed,
) -> (std::time::Instant, std::time::Duration) {
    match speed {
        bemu::commands::Speed::Max => (now, std::time::Duration::ZERO),
        bemu::commands::Speed::Factor(factor) => {
            let due = deadline + frame.div_f32(factor.max(0.01));
            if due > now { (due, due - now) } else { (now, std::time::Duration::ZERO) }
        }
    }
}

/// `--debug-server` without a window: run in real time, driven by the
/// debug API (Ctrl+C to quit).
fn run_debug_server(
    motherboard: &mut Motherboard,
    server: &mut DebugServer,
    typist: &mut Option<Typist>,
    reloader: &mut Option<Reloader>,
    filter: &mut dyn DisplayFilter,
    record_live: bool,
) {
    ctrlc::set_handler(|| STOP.store(true, std::sync::atomic::Ordering::Relaxed)).ok();
    let mut monitor = exact_monitor();
    let mut recordings = ServerRecordings {
        filter,
        live: record_live,
        buffer: Vec::new(),
        video: None,
        encodings: Vec::new(),
        series: None,
        settings: bemu::commands::HostSettings::default(),
    };
    server.host_records(&RecordKind::ALL);
    server.host_takes_commands(server_takes);
    let frame_duration = std::time::Duration::from_micros(19_968);
    let mut deadline = std::time::Instant::now();
    while !stop_requested() && !server.quit_requested() {
        let turn = bemu::frame::turn(server, motherboard, &mut *monitor);
        turn.notices.iter().for_each(|notice| eprintln!("{notice}"));
        recordings.serve(server, motherboard);
        if server.paused() {
            std::thread::sleep(std::time::Duration::from_millis(2));
            deadline = std::time::Instant::now();
            continue;
        }
        if let Some(reloader) = reloader {
            reloader.poll(motherboard, typist);
        }
        type_due_keys(typist, motherboard);
        // (a video takes the sound of each of its frames itself)
        if recordings.video.is_none() {
            poll_sound_export(motherboard);
        }
        let frame = bemu::frame::run_frame(
            motherboard,
            &mut *monitor,
            Some(server),
            None,
            2 * FRAME_T_STATES,
        );
        if let Some(frame) = &frame {
            recordings.frame(frame, motherboard);
        }
        if let Some(pc) = server.take_stop() {
            eprintln!("debug server: breakpoint at {pc:#06x}");
        }
        if let Some(note) = server.take_stop_note() {
            eprintln!("debug server: {note}");
        }
        if frame.is_some() {
            // The CPC's own pace, or the speed asked (Machine > Speed, by /api/command).
            let (next, wait) = paced(deadline, std::time::Instant::now(), frame_duration, recordings.settings.speed);
            deadline = next;
            std::thread::sleep(wait);
        }
    }
    recordings.finish(motherboard);
}

/// T-states of a CPC frame (312 lines of 64 µs at 4 MHz).
use bemu::frame::FRAME_T_STATES;
/// At full speed, a frame is shown this often (50 a second).
const FRAME_SHOWN_EVERY: std::time::Duration = std::time::Duration::from_millis(20);

#[cfg(feature = "audio")]
type AudioOut = host_audio::AudioOut;
/// Stands for the audio device when built without the `audio` feature.
#[cfg(not(feature = "audio"))]
type AudioOut = ();

/// Open the default audio output and make the PSG produce samples for it.
/// `None` (silent window) when `sound` is off, the `audio` feature is not
/// built in or no device can be opened.
fn open_audio(sound: bool, motherboard: &mut Motherboard) -> Option<AudioOut> {
    if !sound {
        return None;
    }
    #[cfg(feature = "audio")]
    {
        match host_audio::AudioOut::open() {
            Ok(audio) => {
                let config = audio.config();
                eprintln!(
                    "sound: {}Hz {}",
                    config.sample_rate,
                    if config.stereo { "stereo" } else { "mono" }
                );
                motherboard.set_audio_output(Some(config));
                Some(audio)
            }
            Err(error) => {
                eprintln!("sound disabled: {error}");
                None
            }
        }
    }
    #[cfg(not(feature = "audio"))]
    {
        let _ = motherboard;
        None
    }
}

/// Hand the frame's samples to the device, then wait until the frame is to be shown: this keeps
/// the emulation in step with the device. Where the screen's vertical sync times the frames, the
/// sound follows the screen (see [`bemu::audio_mix::ScreenSound`]) and nothing is waited for;
/// else until the frame's place on `clock`'s grid.
#[allow(unused_variables)]
fn play_frame_audio(
    audio: Option<&AudioOut>,
    samples: &[f32],
    window: &dyn Frontend,
    clock: &mut FrameClock,
) {
    #[cfg(feature = "audio")]
    if let Some(audio) = audio {
        let by_screen = window.paced_by_refresh();
        let channels = if audio.config().stereo { 2 } else { 1 };
        let missing = audio.missing_frames();
        let ran_dry = std::mem::replace(&mut clock.missing, missing) != missing;
        let queued = by_screen.then(|| audio.buffered());
        audio.push(clock.sound.follow(samples, channels, queued, ran_dry));
        if by_screen {
            // (a present that did not wait for the refresh: the sound is not left to pile up)
            let most = bemu::audio_mix::Pacing::DESKTOP.target + bemu::audio_mix::FrameGrid::FRAME;
            while audio.buffered() > most && window.is_open() {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        } else {
            clock.wait(audio.buffered());
        }
    }
}

/// The clock of the frames shown at the real speed, when the sound device paces them (see
/// [`bemu::audio_mix::FrameGrid`]), and their sound when the screen does.
#[cfg_attr(not(feature = "audio"), allow(dead_code))]
struct FrameClock {
    grid: bemu::audio_mix::FrameGrid,
    sound: bemu::audio_mix::ScreenSound,
    /// The sample frames the device had to make up for, at the last frame played.
    missing: u64,
    origin: std::time::Instant,
    /// The end of each wait that is spun, not slept: what the system's sleep may wake late by.
    spun: std::time::Duration,
}

impl Default for FrameClock {
    fn default() -> Self {
        Self {
            grid: bemu::audio_mix::FrameGrid::new(bemu::audio_mix::Pacing::DESKTOP),
            sound: bemu::audio_mix::ScreenSound::new(bemu::audio_mix::Pacing::DESKTOP),
            missing: 0,
            origin: std::time::Instant::now(),
            spun: Self::SPUN.start,
        }
    }
}

#[cfg_attr(not(feature = "audio"), allow(dead_code))]
impl FrameClock {
    /// What is spun at the end of a wait, at least and at most.
    const SPUN: std::ops::Range<std::time::Duration> =
        std::time::Duration::from_micros(200)..std::time::Duration::from_millis(4);

    /// Wait until the frame whose sound was just queued (`buffered` with it) is to be shown, to
    /// a few microseconds. The system's sleep wakes late, by a millisecond or two at times:
    /// it is asked to wake that much early, and the rest is spun.
    fn wait(&mut self, buffered: std::time::Duration) {
        let release = self.grid.release(self.origin.elapsed(), buffered);
        let deadline = self.origin + release;
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left > self.spun {
            let wake = deadline - self.spun;
            std::thread::sleep(left - self.spun);
            let late = std::time::Instant::now().saturating_duration_since(wake);
            self.spun = Self::spun_after(self.spun, late);
        }
        while std::time::Instant::now() < deadline {
            std::hint::spin_loop();
        }
    }

    /// What to spin at the end of the next wait, after a sleep that woke `late`: half as much
    /// again as the worst lateness seen lately (up at once, down by a hundredth a frame).
    fn spun_after(spun: std::time::Duration, late: std::time::Duration) -> std::time::Duration {
        (late * 3 / 2)
            .max(spun * 99 / 100)
            .clamp(Self::SPUN.start, Self::SPUN.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The end of a wait that is spun covers the sleeps that woke late, and comes back down.
    #[test]
    fn the_spun_end_of_a_wait_follows_the_late_sleeps() {
        use std::time::Duration;
        let least = FrameClock::SPUN.start;
        assert_eq!(FrameClock::spun_after(least, Duration::from_micros(50)), least);
        let spun = FrameClock::spun_after(least, Duration::from_millis(2));
        assert_eq!(spun, Duration::from_millis(3));
        assert_eq!(FrameClock::spun_after(spun, Duration::from_secs(1)), FrameClock::SPUN.end);
        let mut later = spun;
        for _ in 0..50 {
            later = FrameClock::spun_after(later, Duration::ZERO);
        }
        assert!(later < spun * 2 / 3 && later > spun / 2, "{later:?} a second later");
    }

    /// Without a window, the debug server's recordings (`/api/record`) are made here: the sound
    /// by the export, the screenshots through the display's filter, each told to the server.
    #[test]
    fn the_server_without_a_window_records_at_the_api_s_word() {
        use bemu::debug_server::ApiRequest;
        let dir = std::env::temp_dir().join(format!("bemu_api_record_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (wav, ym, shots) = (dir.join("a.wav"), dir.join("a.ym"), dir.join("shots"));
        let mut motherboard = bemu::motherboard::MotherboardBuilder::default().build();
        let mut server = bemu::commands::debugger();
        let mut monitor = exact_monitor();
        let mut filter = bemu::display::RawFilter;
        let mut recordings = ServerRecordings {
            filter: &mut filter,
            live: false,
            buffer: Vec::new(),
            video: None,
            encodings: Vec::new(),
            series: None,
            settings: bemu::commands::HostSettings::default(),
        };
        server.host_records(&RecordKind::ALL);
        let ask = |server: &mut DebugServer, motherboard: &mut Motherboard, body: String| {
            let request = ApiRequest { method: "POST".into(), path: "/api/record".into(), query: Vec::new(), body: body.into_bytes() };
            let response = server.handle(&request, motherboard);
            assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
        };
        let told = |server: &mut DebugServer, motherboard: &mut Motherboard| {
            let request = ApiRequest { method: "GET".into(), path: "/api/record".into(), query: Vec::new(), body: Vec::new() };
            String::from_utf8(server.handle(&request, motherboard).body).unwrap()
        };
        let path = |path: &std::path::Path| serde_json::to_string(path.to_str().unwrap()).unwrap();
        ask(&mut server, &mut motherboard, format!(r#"{{"kind":"wav","on":true,"path":{}}}"#, path(&wav)));
        ask(&mut server, &mut motherboard, format!(r#"{{"kind":"ym","on":true,"path":{}}}"#, path(&ym)));
        ask(&mut server, &mut motherboard, format!(r#"{{"kind":"screenshots","on":true,"path":{},"every":"2f"}}"#, path(&shots)));
        recordings.serve(&mut server, &mut motherboard);
        let state = told(&mut server, &mut motherboard);
        assert!(!state.contains(r#""pending":true"#) && state.matches(r#""pending":false"#).count() == 3, "{state}");
        assert!(motherboard.psg().audio_config().is_some());
        for _ in 0..4 {
            poll_sound_export(&mut motherboard);
            let frame = bemu::frame::run_frame(&mut motherboard, &mut *monitor, Some(&mut server), None, 2 * FRAME_T_STATES);
            recordings.frame(&frame.expect("a frame"), &mut motherboard);
        }
        for kind in ["wav", "ym", "screenshots"] {
            ask(&mut server, &mut motherboard, format!(r#"{{"kind":"{kind}","on":false}}"#));
        }
        recordings.serve(&mut server, &mut motherboard);
        let state = told(&mut server, &mut motherboard);
        assert!(state.contains(r#""recording":[]"#) && state.contains("sound saved") && state.contains("2 screenshot(s)"), "{state}");
        // the sound was made for the recording only
        assert!(motherboard.psg().audio_config().is_none());
        assert_eq!(&std::fs::read(&wav).unwrap()[..4], b"RIFF");
        assert_eq!(&std::fs::read(&ym).unwrap()[..4], b"YM6!");
        // (the raw display: each line twice)
        assert_eq!(image::open(shots.join("bemu_0001.png")).unwrap().to_rgb8().dimensions(), (768, 544));
        assert!(!shots.join("bemu_0002.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without a window, the server's loop follows the speed the commands set, and runs them as
    /// a host: `speed-200` halves the wait for a frame, `speed-max` waits for none.
    #[test]
    fn the_server_without_a_window_follows_the_speed() {
        use bemu::commands::Speed;
        use std::time::{Duration, Instant};
        let (start, frame) = (Instant::now(), Duration::from_micros(19_968));
        // made in 5 ms: the rest of the frame is waited for
        let now = start + Duration::from_millis(5);
        assert_eq!(paced(start, now, frame, Speed::Factor(1.0)), (start + frame, frame - Duration::from_millis(5)));
        let (due, wait) = paced(start, now, frame, Speed::Factor(2.0));
        assert_eq!((due, wait), (start + frame / 2, frame / 2 - Duration::from_millis(5)));
        assert_eq!(paced(start, now, frame, Speed::Max), (now, Duration::ZERO));
        // late: no wait, and no catching up
        let late = start + Duration::from_millis(50);
        assert_eq!(paced(start, late, frame, Speed::Factor(1.0)), (late, Duration::ZERO));

        let mut motherboard = bemu::motherboard::MotherboardBuilder::default().build();
        let mut server = bemu::commands::debugger();
        let mut filter = bemu::display::RawFilter;
        let mut recordings = ServerRecordings {
            filter: &mut filter,
            live: false,
            buffer: Vec::new(),
            video: None,
            encodings: Vec::new(),
            series: None,
            settings: bemu::commands::HostSettings::default(),
        };
        server.host_takes_commands(server_takes);
        assert!(server_takes("speed-max") && server_takes("video-stop") && !server_takes("audio-mute-toggle"));
        assert!(server_takes("expansion-multiface-toggle") && server_takes("m4-select-folder") && !server_takes("view-expansions"));
        let mut run = |server: &mut DebugServer, motherboard: &mut Motherboard, id: &str| {
            let body = format!(r#"{{"id":"{id}"}}"#).into_bytes();
            let request = bemu::debug_server::ApiRequest { method: "POST".into(), path: "/api/command".into(), query: Vec::new(), body };
            assert_eq!(server.handle(&request, motherboard).status, 200, "{id}");
            recordings.serve(server, motherboard);
            recordings.settings.speed
        };
        assert_eq!(run(&mut server, &mut motherboard, "speed-max"), Speed::Max);
        assert_eq!(run(&mut server, &mut motherboard, "speed-200"), Speed::Factor(2.0));
        assert_eq!(run(&mut server, &mut motherboard, "speed-max-toggle"), Speed::Max);
        assert_eq!(run(&mut server, &mut motherboard, "speed-normal"), Speed::Factor(1.0));
    }

    /// A snapshot of bemu's brings the time its machine had: `--seconds`, `--from` and `--every` are
    /// counted from the start of the run.
    #[test]
    fn a_run_is_timed_from_its_start() {
        let mut motherboard = bemu::motherboard::MotherboardBuilder::default().build();
        while motherboard.t_state_counter().value() < 3 * T_STATES_PER_SECOND {
            motherboard.execute_next_opcode_no_video();
        }
        let dir = std::env::temp_dir().join(format!("bemu_timed_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        run_headless(
            &mut motherboard,
            dir.to_str().unwrap(),
            2,
            cli::Every::Seconds(0.5),
            1.0,
            &mut None,
            bemu::display::DisplayMode::RAW,
            &mut bemu::display::RawFilter,
            0,
            (0, 0),
            (false, false),
            false,
        );
        let shots = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(shots, 2, "at 1 s and 1.5 s of 2 s");
        assert!(motherboard.t_state_counter().value() >= 5 * T_STATES_PER_SECOND);
    }
}
