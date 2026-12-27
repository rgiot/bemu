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
//! With `--console` (and no `--screenshot`/`--record`/`--debug-server`), drops into the existing
//! interactive monitor (`bemu::debug::Monitor`) once everything is loaded: `h` at its
//! `>>` prompt lists its commands (`run`/`next`/`step`/`continue`,
//! breakpoints, `info z`/`info crtc`/`info ga`, `disassemble`...) - a real
//! debugger, for stepping through what a piece of software actually does.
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
//! `--sna` restores CPU registers, the base 64K of RAM, the CRTC's
//! registers, the gate array's ink/mode/ROM-paging state and the PSG's
//! registers (see `bemu::snapshot`); apply it after `--dsk` if the
//! software expects a particular disc already in the drive.

use bemu::debug::{Monitor, MonitorContext};
use bemu::debug_server::DebugServer;
use bemu::disc_image::load_disc_file;
use bemu::display::DisplayFilter;
use bemu::fdc::FdcDrive;
use bemu::monitor::AnyMonitor;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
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
    // started by the Build window: this process is bndbuild
    #[cfg(feature = "assembler")]
    if let Some(code) = bemu::builder::asked() {
        std::process::exit(code);
    }
    let args = parse_args();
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

    let mut builder = MotherboardBuilder::default();
    if let Some(ga_type) = args.gate_array {
        builder.set_gate_array_type(ga_type);
    }
    builder
        .set_crtc(args.crtc)
        .set_model(args.model)
        .enable_interruptions();
    if let Some(kb) = args.ram_kb {
        builder.set_extra_ram_pages(kb / 64 - 1);
    }
    if let Some(fitted) = args.disc_interface() {
        builder.set_disc_interface(fitted);
    }
    // the cards that need no file
    macro_rules! plug {
        ($(($wanted:expr, $flag:literal, $feature:literal, $card:ident),)*) => {$(
            if $wanted {
                #[cfg(feature = $feature)]
                builder.plug::<bemu::sound_cards::$card>();
                #[cfg(not(feature = $feature))]
                without_feature($flag, $feature.trim_start_matches("ext-"));
            }
        )*};
    }
    plug!(
        (args.playcity, "--playcity", "ext-playcity", PlayCity),
        (args.amdrum, "--amdrum", "ext-digiblaster", AmDrum),
        (args.ssa1, "--ssa1", "ext-speech", Ssa1),
        (args.dk_speech, "--dk-speech", "ext-speech", DkSpeech),
        (args.techni_musique, "--techni-musique", "ext-speech", TechniMusique),
    );
    if args.kempston_mouse {
        builder.plug::<bemu::mice::KempstonMouse>();
    }
    if args.amx_mouse {
        builder.plug_amx_mouse();
    }
    if args.gunstick {
        builder.plug_gunstick();
    }
    if args.digiblaster {
        #[cfg(feature = "ext-digiblaster")]
        builder.plug_digiblaster();
        #[cfg(not(feature = "ext-digiblaster"))]
        without_feature("--digiblaster", "digiblaster");
    }
    if let Some(path) = &args.dmp2000_rom {
        let eprom = bemu::roms::load_rom(path).unwrap_or_else(|e| panic!("--dmp2000-rom {e}"));
        builder.set_dmp2000_font(Box::leak(eprom.into_boxed_slice()));
    }
    if let Some(prefix) = &args.dmp2000 {
        // the builder is Copy: the prefix lives as long as the program
        builder
            .plug_dmp2000()
            .export_dmp2000_to(Box::leak(prefix.clone().into_boxed_str()))
            .set_dmp2000(args.dmp2000_charset.unwrap_or(0), args.dmp2000_realtime);
    }
    if args.french {
        builder.set_keyboard_layout(bemu::keyboard::KeyboardLayout::French);
    }
    if let Some(language) = &args.language {
        let layout = bemu::keyboard::KeyboardLayout::from_id(language)
            .unwrap_or_else(|| panic!("--language {language}: en, fr, es or dk"));
        builder.set_keyboard_layout(layout);
    }
    if let Some(precision) = args.precision {
        builder.set_precision(precision);
    }
    let mut motherboard = builder.build();
    #[cfg(not(feature = "ext-m4"))]
    if args.m4.is_some() {
        without_feature("--m4", "m4");
    }
    #[cfg(feature = "ext-m4")]
    if let Some(sd) = &args.m4 {
        let board = match &args.m4_rom {
            Some(path) => {
                let rom = bemu::roms::load_rom(path).unwrap_or_else(|e| panic!("--m4-rom {e}"));
                bemu::m4::M4Board::new(&rom, sd)
            }
            None => bemu::m4::M4Board::with_bundled_rom(sd),
        };
        let board =
            board.map(|board| board.in_slot(args.m4_slot.unwrap_or(bemu::m4::M4_ROM_SLOT)));
        #[cfg(feature = "ext-m4-wifi")]
        let board = board.map(|board| board.with_wifi(!args.m4_no_wifi));
        motherboard.plug_expansion(Box::new(board.unwrap_or_else(|e| panic!("--m4: {e}"))));
        eprintln!("{sd}: the M4 board's SD card");
    }
    #[cfg(not(feature = "ext-albireo"))]
    if args.albireo.is_some() || args.albireo_mouse {
        without_feature("--albireo", "albireo");
    }
    #[cfg(feature = "ext-albireo")]
    if args.albireo.is_some() || args.albireo_mouse {
        if args.m4.is_some() {
            panic!("--albireo and --m4: both decode &FExx, plug one");
        }
        let mut board = match &args.albireo {
            Some(image) => {
                eprintln!("{image}: the Albireo's USB key");
                bemu::ch376::Albireo::open(std::path::Path::new(image)).unwrap_or_else(|e| panic!("--albireo: {e}"))
            }
            None => bemu::ch376::Albireo::new(None),
        };
        board.plug_mouse(args.albireo_mouse);
        motherboard.plug_expansion(Box::new(board));
    }
    #[cfg(not(feature = "ext-multiface"))]
    if args.multiface2.is_some() || args.mirage_imager.is_some() || args.hackit.is_some() {
        without_feature("--multiface2, --mirage-imager and --hackit", "multiface");
    }
    #[cfg(feature = "ext-multiface")]
    {
        use bemu::multiface::StopCard;
        /// The card of `flag`: with the ROM of the file, or the one bemu comes with (no name).
        fn plug<T: StopCard>(motherboard: &mut bemu::motherboard::Motherboard, flag: &str, rom: &Option<String>) {
            let Some(file) = rom else { return };
            let card = if file.is_empty() {
                Ok(T::with_bundled_rom())
            } else {
                std::fs::read(file).map_err(|e| e.to_string()).and_then(|rom| T::new(&rom))
            };
            motherboard.plug_expansion(Box::new(card.unwrap_or_else(|e| panic!("{flag}: {file}: {e}"))));
            eprintln!("the {} is plugged (Machine > Expansions has its stop button)", T::NAME);
        }
        plug::<bemu::multiface::Multiface2>(&mut motherboard, "--multiface2", &args.multiface2);
        plug::<bemu::mirage::MirageImager>(&mut motherboard, "--mirage-imager", &args.mirage_imager);
        if let Some(file) = &args.hackit {
            let card = std::fs::read(file).map_err(|e| e.to_string()).and_then(|rom| bemu::hackit::Hackit::new(&rom));
            motherboard.plug_expansion(Box::new(card.unwrap_or_else(|e| panic!("--hackit: {file}: {e}"))));
            eprintln!("Hackit is plugged, its switch off (Machine > Expansions has it)");
        }
    }
    #[cfg(not(feature = "ext-play2cpc"))]
    if args.play2cpc.is_some() {
        without_feature("--play2cpc", "play2cpc");
    }
    #[cfg(feature = "ext-play2cpc")]
    if let Some(cartridge) = &args.play2cpc {
        use bemu::sound_cards::Play2Cpc;
        let card = match cartridge.as_str() {
            "" => Play2Cpc::default(),
            file => Play2Cpc::open(file).unwrap_or_else(|e| panic!("--play2cpc: {e}")),
        };
        motherboard.plug_expansion(Box::new(card));
        eprintln!("the Play2CPC is plugged{}", if cartridge.is_empty() { "" } else { ", its cartridge in it" });
    }
    #[cfg(not(feature = "ext-nova"))]
    if args.nova.is_some() {
        without_feature("--nova", "nova");
    }
    #[cfg(feature = "ext-nova")]
    if let Some(file) = &args.nova {
        let nova =
            bemu::nova::Nova::new(Some(file.into())).unwrap_or_else(|e| panic!("--nova: {e}"));
        motherboard.plug_expansion(Box::new(nova));
        eprintln!("{file}: the Nova's NVRAM");
    }
    #[cfg(not(feature = "ext-xmem"))]
    if args.xmem.is_some() || args.xmass.is_some() {
        without_feature("--xmem and --xmass", "xmem");
    }
    #[cfg(feature = "ext-xmem")]
    if let Some(file) = &args.xmem {
        let switch = |name: &str| args.xmem_switches.iter().any(|switch| switch == name);
        let switches =
            bemu::xmem::Switches { boot: switch("boot"), writable: switch("free"), readable: !switch("hidden") };
        let xmem = bemu::xmem::XMem::new(Some(file.into()), switches).unwrap_or_else(|e| panic!("--xmem: {e}"));
        motherboard.plug_expansion(Box::new(xmem));
        if motherboard.total_ram_kb() < 576 {
            motherboard.set_total_ram_kb(Some(576)).unwrap_or_else(|e| panic!("--xmem: {e}"));
        }
        motherboard.restart();
        eprintln!("{file}: the X-MEM's flash");
    }
    #[cfg(feature = "ext-xmem")]
    if let Some(file) = &args.xmass {
        let xmass = bemu::xmass::XMass::open(std::path::Path::new(file)).unwrap_or_else(|e| panic!("--xmass: {e}"));
        eprintln!("{file}: the X-MASS's disc, {} MB", xmass.sectors() / 2048);
        motherboard.plug_expansion(Box::new(xmass));
    }
    #[cfg(not(feature = "ext-booster"))]
    if args.booster().is_some() {
        without_feature("--booster", "booster");
    }
    #[cfg(feature = "ext-booster")]
    if let Some(board) = args.booster() {
        let model = if board == "miniboster" {
            bemu::booster::Model::MiniBooster
        } else {
            bemu::booster::Model::BoosterPlus
        };
        let mut booster = bemu::booster::Booster::new(model);
        if let Some(uart) = &args.booster_uart {
            booster = booster.with_link(match uart.split_once(':') {
                None if uart == "loopback" => Box::<bemu::booster::Loopback>::default(),
                Some(("listen", address)) => Box::new(
                    bemu::booster::TcpLink::listen(address)
                        .unwrap_or_else(|e| panic!("--booster-uart {uart}: {e}")),
                ),
                Some(("connect", address)) => Box::new(
                    bemu::booster::TcpLink::connect(address)
                        .unwrap_or_else(|e| panic!("--booster-uart {uart}: {e}")),
                ),
                _ => panic!(
                    "--booster-uart: loopback, listen:ADDRESS or connect:ADDRESS, not {uart:?}"
                ),
            });
        }
        if let Some(file) = &args.booster_eeprom {
            booster = booster
                .with_eeprom_file(file.into())
                .unwrap_or_else(|e| panic!("--booster-eeprom: {e}"));
        }
        if let Some(file) = &args.booster_flash {
            booster = booster
                .with_flash_file(file.into())
                .unwrap_or_else(|e| panic!("--booster-flash: {e}"));
        }
        if let Some(file) = &args.booster_adc {
            booster = booster.with_adc(
                bemu::booster::AdcSource::open(std::path::Path::new(file))
                    .unwrap_or_else(|e| panic!("--booster-adc: {e}")),
            );
        }
        motherboard.plug_expansion(Box::new(booster));
        eprintln!("the CPC Booster ({model:?}) is plugged");
    }
    #[cfg(not(feature = "ext-c4cpc"))]
    if args.c4cpc.is_some() {
        without_feature("--c4cpc", "c4cpc");
    }
    #[cfg(feature = "ext-c4cpc")]
    if let Some(card) = &args.c4cpc {
        let mut c4cpc = bemu::c4cpc::C4Cpc::open(std::path::Path::new(card))
            .unwrap_or_else(|e| panic!("--c4cpc {e}"));
        if let Some(slot) = args.c4cpc_switches {
            c4cpc.set_switches(slot);
        }
        eprintln!("the C4CPC: {card}, slot {:X}", c4cpc.switches());
        motherboard
            .plug_cartridge_device(Box::new(c4cpc))
            .unwrap_or_else(|e| panic!("--c4cpc: {e}"));
        motherboard.restart();
    }
    #[cfg(not(feature = "ext-picogx"))]
    if args.picogx.is_some() {
        without_feature("--picogx", "picogx");
    }
    #[cfg(feature = "ext-picogx")]
    if let Some(card) = &args.picogx {
        let picogx = bemu::picogx::PicoGx::open(std::path::Path::new(card))
            .unwrap_or_else(|e| panic!("--picogx {e}"));
        eprintln!("the PicoGX: {card}");
        match picogx.fetch_firmware() {
            Ok(Some(file)) => eprintln!("the PicoGX's firmware {file} downloaded to its card"),
            Ok(None) => {}
            Err(e) => eprintln!("the PicoGX has no menu, its firmware was not downloaded: {e}"),
        }
        motherboard
            .plug_cartridge_device(Box::new(picogx))
            .unwrap_or_else(|e| panic!("--picogx: {e}"));
        motherboard.restart();
    }
    #[cfg(not(feature = "ext-dandanator"))]
    if args.dandanator.is_some() {
        without_feature("--dandanator", "dandanator");
    }
    #[cfg(feature = "ext-dandanator")]
    if let Some(romset) = &args.dandanator {
        let card = bemu::dandanator::Dandanator::open(romset, args.dandanator_writable)
            .unwrap_or_else(|e| panic!("--dandanator {e}"));
        motherboard.plug_expansion(Box::new(card));
        eprintln!(
            "the Dandanator: {romset}{}",
            if args.dandanator_writable {
                " (writable)"
            } else {
                ""
            }
        );
    }
    #[cfg(not(feature = "ext-willy"))]
    if args.willy_opl3().is_some() || args.willy_s2p.is_some() {
        without_feature("--willy-opl3/--willy-s2p", "willy");
    }
    #[cfg(feature = "ext-willy")]
    {
        use bemu::willy::{parse_base, Opl3Lpt, S2p, S2P_BASE};
        if let Some(base) = args.willy_opl3() {
            let base = parse_base(&base).unwrap_or_else(|e| panic!("--willy-opl3-at {e}"));
            motherboard.plug_expansion(Box::new(Opl3Lpt::new(base)));
            eprintln!("Willy with an OPL3LPT at &{base:04X}");
        }
        if let Some(soundfont) = &args.willy_s2p {
            let base = args
                .willy_s2p_at
                .as_deref()
                .map_or(Ok(S2P_BASE), parse_base)
                .unwrap_or_else(|e| panic!("--willy-s2p-at {e}"));
            let card = S2p::open(base, std::path::Path::new(soundfont))
                .unwrap_or_else(|e| panic!("--willy-s2p {e}"));
            motherboard.plug_expansion(Box::new(card));
            eprintln!("Willy with an S2P at &{base:04X} ({soundfont})");
        }
    }
    // the cartridge's REMU, BRKC... chunks: its labels and breakpoints, as a snapshot's
    let mut cartridge_breakpoints = bemu::snapshot::SnapshotBreakpoints::default();
    if let Some(spec) = &args.cart {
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
        motherboard.set_disc_file(FdcDrive::A, args.dsk_a.clone());
        motherboard.set_disc_file(FdcDrive::B, args.dsk_b.clone());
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
                    prime_debugger(&mut debugger, &breakpoints, &mut motherboard);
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
            run_debug_server(&mut motherboard, &mut server, &mut typist, &mut reloader)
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
            let mut handle = |_motherboard: &mut bemu::motherboard::Motherboard| false;
            let mut ctx = MonitorContext::new(Box::new(&mut handle));
            ctx.add_symbols(&breakpoints.symbols);
            for breakpoint in &breakpoints.exec {
                eprintln!(
                    "breakpoint at {:#06x} (from the snapshot's {} chunk)",
                    breakpoint.address, breakpoint.chunk
                );
                ctx.add_breakpoint(bemu::debug::BreakPoint::Address(breakpoint.address));
            }
            if !breakpoints.advanced.is_empty() {
                eprintln!(
                    "{} advanced (memory/IO/watch) breakpoint(s) need --debug-server",
                    breakpoints.advanced.len()
                );
            }
            Monitor::cli_monitoring(&mut motherboard, &mut ctx);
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
                    eprintln!("{path}: {e}");
                    WAV_EXPORT.store(false, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
            }
        }
        if let Some(Err(e)) = export.wav.as_mut().map(|wav| wav.samples(samples)) {
            eprintln!("WAV export stopped: {e}");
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
            Ok(_) => eprintln!("sound saved: {path}"),
            Err(e) => eprintln!("{path}: {e}"),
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
        Ok(()) => eprintln!("{path}: {} frames of AY registers", frames.len()),
        Err(e) => eprintln!("{path}: {e}"),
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
    let save = |frame: &image::RgbImage, shot: usize, filter: &mut dyn DisplayFilter, at: usize| {
        let path = format!("{dir}/frame_{shot:04}.png");
        // The raw mode keeps the monitor's own frame, as the test suites do.
        let saved = if mode.is_raw() {
            frame.save(&path)
        } else {
            filter.render_to_image(frame).save(&path)
        };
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
                    draw_keys(&mut keys, motherboard, &mut frame);
                    if seen.is_multiple_of(frames) {
                        save(&frame, shot, filter, motherboard.t_state_counter().value());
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
        draw_keys(&mut show_keys.then(KeysShown::default), motherboard, &mut frame);

        save(&frame, shot, filter, motherboard.t_state_counter().value());
        shot += 1;
        next_shot_at = motherboard.t_state_counter().value() + every_t_states;
    }
    eprintln!("{shot} screenshot(s) over {seconds}s emulated, saved to {dir}/");
}

/// `--show-keys`: a frame has gone, its keys drawn on it.
fn draw_keys(keys: &mut Option<KeysShown>, motherboard: &Motherboard, frame: &mut image::RgbImage) {
    if let Some(keys) = keys {
        keys.frame(motherboard.keyboard());
        keys.draw(frame, motherboard.keyboard_layout());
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
        if let Some(mut frame) = frame {
            draw_keys(&mut keys, motherboard, &mut frame);
            filter.render(&frame, &mut buffer);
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
/// The symbols (`--sym`, a snapshot's chunks) and the snapshot's breakpoints, in a debugger.
fn prime_debugger(
    debugger: &mut DebugServer,
    breakpoints: &bemu::snapshot::SnapshotBreakpoints,
    motherboard: &mut Motherboard,
) {
    debugger.add_symbols(&breakpoints.symbols);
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
    let access = args.debug_access();
    if !access.bind.is_loopback() && access.token.is_none() {
        eprintln!("debug server: anyone who reaches {} can drive this machine (--debug-token asks for a token)", access.bind);
    }
    server.set_access(access);
    match server.listen(args.debug_port()).map(|()| server) {
        Ok(mut server) => {
            eprintln!(
                "debug server: http://{}/api/doc",
                std::net::SocketAddr::new(server.access().bind, args.debug_port())
            );
            prime_debugger(&mut server, breakpoints, motherboard);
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

/// `--debug-server` without a window: run in real time, driven by the
/// debug API (Ctrl+C to quit).
fn run_debug_server(
    motherboard: &mut Motherboard,
    server: &mut DebugServer,
    typist: &mut Option<Typist>,
    reloader: &mut Option<Reloader>,
) {
    ctrlc::set_handler(|| STOP.store(true, std::sync::atomic::Ordering::Relaxed)).ok();
    let mut monitor = exact_monitor();
    let frame_duration = std::time::Duration::from_micros(19_968);
    let mut deadline = std::time::Instant::now();
    while !stop_requested() && !server.quit_requested() {
        server.poll_with(motherboard, Some(&*monitor));
        motherboard.take_notices().iter().for_each(|notice| eprintln!("{notice}"));
        // Debug > Step back, /api/step_back: the machine run again from its checkpoint
        bemu::frame::step_back(server, motherboard, &mut *monitor);
        if server.paused() {
            std::thread::sleep(std::time::Duration::from_millis(2));
            deadline = std::time::Instant::now();
            continue;
        }
        if let Some(reloader) = reloader {
            reloader.poll(motherboard, typist);
        }
        type_due_keys(typist, motherboard);
        poll_sound_export(motherboard);
        let frame = bemu::frame::run_frame(
            motherboard,
            &mut *monitor,
            Some(server),
            None,
            2 * FRAME_T_STATES,
        );
        if let Some(pc) = server.take_stop() {
            eprintln!("debug server: breakpoint at {pc:#06x}");
        }
        if let Some(note) = server.take_stop_note() {
            eprintln!("debug server: {note}");
        }
        if frame.is_some() {
            // The CPC's own pace.
            deadline += frame_duration;
            let now = std::time::Instant::now();
            if deadline > now {
                std::thread::sleep(deadline - now);
            } else {
                deadline = now;
            }
        }
    }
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

/// Hand the frame's samples to the device, then wait while enough sound is
/// already queued: this keeps the emulation in step with the device.
#[allow(unused_variables)]
fn play_frame_audio(audio: Option<&AudioOut>, samples: &[f32], window: &dyn Frontend) {
    #[cfg(feature = "audio")]
    if let Some(audio) = audio {
        audio.push(samples);
        while bemu::audio_mix::Pacing::DESKTOP.should_wait(audio.buffered()) && window.is_open() {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A snapshot of bemu's brings the time its machine had: `--seconds`, `--from` and `--every` are
    /// counted from the start of the run.
    #[test]
    fn a_run_is_timed_from_its_start() {
        let mut motherboard = MotherboardBuilder::default().build();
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
            bemu::display::DisplayMode::Raw,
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
