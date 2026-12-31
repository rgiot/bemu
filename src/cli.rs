//! Command line of the `bemu` binary, independent of the window backend.

use bemu_base::numbers::{parse, parse_in};
use bemu::crtc::CrtcType;
use bemu::display::DisplayMode;
use bemu::input::{HostLayout, KeyboardMapping};
use bemu::motherboard::CpcModel;
use clap::parser::ValueSource;
use clap::{CommandFactory, FromArgMatches, Parser, ValueEnum};

/// The window backend, `--frontend`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum FrontendKind {
    Minifb,
    /// winit + wgpu: the CRT is drawn by the GPU, with no read-back
    /// (`--features gpu-window`).
    Winit,
}

/// The window backend without `--frontend`: the GPU window when the build has it (the default
/// build does), else minifb.
#[cfg(feature = "gpu-window")]
const DEFAULT_FRONTEND: FrontendKind = FrontendKind::Winit;
#[cfg(not(feature = "gpu-window"))]
const DEFAULT_FRONTEND: FrontendKind = FrontendKind::Minifb;

/// Ink black is a dark grey, not the 0 of the sync.
pub const DEFAULT_BLACK_LEVEL: u8 = bemu::monitor::DEFAULT_BLACK_KNOB;

const MACHINE: &str = "Machine";
const MEDIA: &str = "Discs, tapes, snapshots";
const RUN: &str = "Running";
const RECORD: &str = "Recording";
const TYPING: &str = "Typing";
const DEBUG: &str = "Debugging";
const DISPLAY: &str = "Display";
const EXPANSIONS: &str = "Expansions";

/// An Amstrad CPC emulator.
#[derive(Parser)]
#[command(name = "bemu", version, after_long_help = AFTER_HELP)]
pub struct Args {
    /// The model, its ROMs: the 464 and 664 have 64K, the 6128 128K; the 664 and 6128 a disc
    /// interface. The CPC+ (464plus, 6128plus, gx4000) has its ASIC (CRTC 3) and a cartridge.
    #[arg(long, default_value = "6128", help_heading = MACHINE)]
    pub model: CpcModel,

    /// The French ROMs (464, 6128, Plus), with their AZERTY keyboard (typed text and keys follow
    /// it): the same as `--language fr`.
    #[arg(long, help_heading = MACHINE)]
    pub french: bool,

    /// The language of the ROMs and of their keyboard: en, fr or es (464, 6128, Plus),
    /// or dk (464, 6128). Typed text and keys follow it.
    #[arg(long, value_name = "en|fr|es|dk", help_heading = MACHINE)]
    pub language: Option<String>,

    /// Total RAM in KB, the extension banked as a 6128's: 64, 128... 576, or 4160 (a 4MB card).
    #[arg(long = "ram", value_name = "KB", value_parser = parse_ram, help_heading = MACHINE)]
    pub ram_kb: Option<usize>,

    /// Adds a DDI-1 (AMSDOS) to a 464.
    #[arg(long, conflicts_with = "no_disc", help_heading = MACHINE)]
    ddi: bool,

    /// Removes the disc interface.
    #[arg(long, help_heading = MACHINE)]
    no_disc: bool,

    /// The CRTC type: 0-4, or 1A and 1B, the two variants of type 1 (1 is a 1A). 3 is inside
    /// the CPC+'s ASIC: it makes the machine a Plus, and a Plus has no other.
    #[arg(long, value_name = "0-4|1A|1B", default_value = "0", value_parser = parse_crtc, help_heading = MACHINE)]
    pub crtc: CrtcType,

    /// The Gate Array (the 40007/8 are one pixel ahead: palette writes).
    #[arg(long = "ga", value_name = "40007|40008|40010", value_parser = parse_gate_array, help_heading = MACHINE)]
    pub gate_array: Option<bemu::ga::GateArrayType>,

    /// A 16K upper ROM in a slot (0-255; repeatable). FILE is a file or inner://NAME, one
    /// embedded in the executable (--list-roms), or a ROM of a CRO, tools.cro#0:2 (its group, then its
    /// rank in it, from 0, or its name).
    ///
    /// UniDOS as its manual advises: --rom 1=inner://unidos-nova --rom 7=inner://unidos
    /// --rom 14=inner://unitools --rom 15=inner://amsdos --rom 27=inner://unidos-albireo (with
    /// --nova and --albireo). Orgams: --rom 10=inner://orgams --rom 11=inner://orgext
    /// --rom 12=inner://monogams --rom 13=inner://bricbrac --rom 14=inner://orgass (|ORGAMS;
    /// --ram 576 gives it its banks from &FF down, a 256K RAM disc fitting).
    #[arg(long = "rom", value_name = "SLOT=FILE", value_parser = parse_rom, help_heading = MACHINE)]
    pub roms: Vec<(u8, String)>,

    /// Orgams (|ORGAMS): its five ROMs (slots 10 to 14, unless --rom put one there) and 576K of
    /// RAM, for its banks and its 256K RAM disc.
    #[arg(long, help_heading = MACHINE)]
    pub orgams: bool,

    /// The HxC manager (|HXC): its ROM, in slot 9 (5 on a 464), unless --rom put one there. It
    /// chooses the discs of a Gotek's USB key.
    #[arg(long, help_heading = MACHINE)]
    pub hxc: bool,

    /// CATRUN (|CATRUN, or Ctrl+Tab, Shift+Tab on a 464): its ROM, in slot 2 unless --rom put one
    /// there. It lists the files of the disc, and runs the one chosen.
    #[arg(long, help_heading = MACHINE)]
    pub catrun: bool,

    /// Lists the ROMs embedded in the executable.
    #[arg(long, help_heading = MACHINE)]
    list_roms: bool,

    /// A disc in drive A: a DSK or HFE image, a zip archive (its first DSK/HFE) or
    /// `archive.zip#name.dsk` (that file of the archive). It goes in side A up; right Alt+F1 flips it in a
    /// 3" drive.
    #[arg(long = "dsk", value_name = "PATH", help_heading = MEDIA)]
    pub dsk_a: Option<String>,

    /// A CPC+ cartridge: a .cpr, an .xpr or a .cro, a zip archive (its first one) or `archive.zip#name.cpr`,
    /// instead of the system cartridge (firmware, BASIC, AMSDOS). The machine is a 6128+ unless
    /// --model names another CPC+. `games.cro#3` is the group 3 of a CRO, to tell when it has several;
    /// a group that is a set of ROMs is put in a CPC.
    #[arg(long, value_name = "PATH", help_heading = MEDIA)]
    pub cart: Option<String>,

    /// A disc in drive B (as --dsk; right Alt+Shift+F1 flips it).
    #[arg(long, value_name = "PATH", help_heading = MEDIA)]
    pub dsk_b: Option<String>,

    /// Writes a disc back to its file (--dsk, --dsk-b) when the CPC wrote to it: when the drive
    /// motor stops, when another disc replaces it, and at the end. An HFE stays an HFE (the bits
    /// as written), a DSK becomes an extended DSK, a disc in a zip archive replaces its entry.
    #[arg(long, help_heading = MEDIA)]
    pub save_discs: bool,

    /// Drive A: 3 (a 3" drive, one head: the side read is the side put up, right Alt+F1 turns the disc
    /// over) or 3.5 (a double-sided 3.5" drive: the FDC selects the side, 80 tracks).
    #[arg(long, value_name = "3|3.5", default_value = "3", help_heading = MEDIA)]
    pub drive_a: bemu::fdc::DriveKind,

    /// Drive B: 3 or 3.5 (see --drive-a).
    #[arg(long, value_name = "3|3.5", default_value = "3", help_heading = MEDIA)]
    pub drive_b: bemu::fdc::DriveKind,

    /// A tape (CDT/TZX, or a recording of a cassette, WAV/VOC) in the cassette deck, PLAY down: it plays when the CPC starts the motor
    /// (RUN" on a 464, |TAPE first on a 664/6128).
    #[arg(long, value_name = "PATH", help_heading = MEDIA)]
    pub cdt: Option<String>,

    /// A snapshot to start from. Breakpoints of its REMU/BRKC/BRKS/WABP chunks are set in the
    /// interactive monitor; its symbols (SYMB chunk, REMU labels) name the addresses in the
    /// monitor and the debug server.
    #[arg(long, value_name = "PATH", help_heading = MEDIA)]
    pub sna: Option<String>,

    /// The machine's state saved there when the run ends (headless, recording, window closed).
    #[arg(long, value_name = "PATH", help_heading = MEDIA)]
    pub save_sna: Option<String>,

    /// Takes the --sna/--dsk/--dsk-b/--cdt files again when they change (in the window or with
    /// --debug-server).
    ///
    /// For an edit, assemble, see loop: a disc or tape goes in again, then the snapshot is
    /// loaded again; without a snapshot the machine is switched off and on and --type typed
    /// again.
    #[arg(long, help_heading = MEDIA)]
    pub watch: bool,

    /// Runs headless for --seconds, saving screenshots in DIR.
    #[arg(long = "screenshot", value_name = "DIR", help_heading = RUN)]
    pub screenshot_dir: Option<String>,

    /// Replaces bemu by a newer one of its releases on GitHub, then exits: `release` (the
    /// default) is the last release, the build of master while there is none; `latest` is the
    /// build of master's last commit. Nothing is downloaded when this is that release already.
    #[cfg(feature = "update")]
    #[arg(long, value_name = "release|latest", num_args = 0..=1, default_missing_value = "release", value_parser = ["release", "latest"], help_heading = RUN)]
    pub update: Option<String>,

    /// Plays a CSL script headless (the machine, discs, keys and waits it says), saving the
    /// screenshots it asks for (`screenshot`, SSM codes) in --screenshot's DIR (default: here),
    /// rendered as --display, --curvature and --black-level say.
    #[arg(long, value_name = "FILE.csl", help_heading = RUN)]
    pub csl: Option<String>,

    /// An archive (zip, 7z, tar.gz), a disc image, or a folder of them, the CSL's `disk_insert` finds
    /// its disc in when it is not beside the script (repeatable).
    #[arg(long = "csl-archive", value_name = "FILE", requires = "csl", help_heading = RUN)]
    pub csl_archives: Vec<String>,

    /// The format of the CSL's screenshots: png (a file per screenshot, named by the script), or
    /// webp (lossless, about half the size: one SCRIPT.webp file, a still when the script takes one
    /// screenshot, else an animation of them, see --frame-ms). The screenshots a script zooms down
    /// (`screenshot 440px`, `screenshot 0.5`: thumbnails, resized without moiré) make a
    /// SCRIPT-WIDTH.webp of their own per width, lossy.
    #[arg(long, value_name = "png|webp", default_value = "png", requires = "csl", help_heading = RUN)]
    pub screenshot_format: String,

    /// How long each frame of an animated webp is shown, in milliseconds.
    #[arg(long, value_name = "MS", default_value_t = 1000, requires = "csl", help_heading = RUN)]
    pub frame_ms: u32,

    /// How long a headless run (--screenshot, --record) lasts.
    #[arg(long, default_value_t = 30, help_heading = RUN)]
    pub seconds: u64,

    /// How often a screenshot is taken: seconds, or frames as Nf (1f: each frame, for following
    /// an effect frame by frame).
    #[arg(long, value_name = "N|Nf", default_value = "2", value_parser = parse_every, help_heading = RUN)]
    pub every: Every,

    /// The first screenshot at these seconds.
    #[arg(long, value_name = "S", default_value_t = 0.0, value_parser = parse_seconds, help_heading = RUN)]
    pub from: f64,

    /// No window: the interactive monitor in the terminal, or with --record / --debug-server a
    /// run without a picture on screen. (The live, playable window is the default.)
    #[arg(long, help_heading = RUN)]
    pub console: bool,

    /// The window is the default: accepted, for the scripts that still pass it.
    #[arg(long = "window", hide = true, conflicts_with = "console")]
    pub window_flag: bool,

    /// The window silent (a build with --features audio plays the sound).
    #[arg(long, help_heading = RUN)]
    pub mute: bool,

    /// The disc drive heard too, in the window and in the videos (not in
    /// --record-wav, the CPC's own sound): its motor and its head, recorded on a
    /// CPC 6128 by Thomas Bressel for TuxAPE (CC BY-NC 4.0), downloaded the first time.
    #[cfg(feature = "drive-sounds")]
    #[arg(long, help_heading = RUN)]
    pub drive_sounds: bool,

    /// The CPC's keyboard heard too, in the window and in the videos (not in --record-wav): each key as
    /// it goes down and comes up.
    #[cfg(feature = "keyboard-sounds")]
    #[arg(long, help_heading = RUN)]
    pub keyboard_sounds: bool,

    /// The window starts at full speed (right Alt+F4 toggles it).
    #[arg(long, help_heading = RUN)]
    pub turbo: bool,

    /// How finely the machine is stepped. ga: every tick of the Gate Array (16 MHz), the
    /// reference. nop: by short cuts, the picture made a character of the CRTC at a time (the
    /// same program, faster; a CPC+ and a cost-down CPC keep their whole picture). auto: the
    /// picture of ga, by the short cuts of nop on a CPC (every tick on a CPC+); the window
    /// runs it as nop above 100 % and while the host does not keep up. The window starts at
    /// auto, everything else at ga.
    #[arg(long, value_name = "auto|ga|nop", value_parser = parse_precision, help_heading = RUN)]
    pub precision: Option<bemu::motherboard::Precision>,

    /// How the host's keys press the CPC's, as VICE's mappings (right Alt+K switches them in the
    /// window): symbolic, a key types the character it types on the host (whatever the host's
    /// and the CPC's languages), for typing; positional, a key presses the CPC key at its place
    /// (the CPC's own rows: = is ^, [ is @, ' is ;), for games.
    #[arg(long, value_name = KeyboardMapping::NAMES, default_value = "symbolic", help_heading = RUN)]
    pub keyboard: KeyboardMapping,

    /// The host keyboard's layout, for the positional keyboard in the minifb window on Linux,
    /// which names the keys after it: their places are found back from it (an AZERTY's A is the
    /// CPC's Q, its é the CPC's 2). Elsewhere (Windows, macOS, --frontend winit) the window
    /// knows the places.
    #[arg(long, value_name = HostLayout::NAMES, help_heading = RUN)]
    pub host_keyboard_layout: Option<HostLayout>,

    /// The window's backend: winit is a window the GPU draws, the CRT included, with nothing read
    /// back (the default build; --no-default-features drops it); right Alt+Enter (or Ctrl+Cmd+F) toggles its
    /// fullscreen, which minifb has none of.
    #[arg(long, value_enum, default_value_t = DEFAULT_FRONTEND, help_heading = RUN)]
    pub frontend: FrontendKind,

    /// A video with sound through ffmpeg: what the window shows until it is closed, or with
    /// --console, --seconds run without one.
    #[arg(long, value_name = "FILE", help_heading = RECORD)]
    pub record: Option<String>,

    /// The --record video encoded while the machine runs (x264's veryfast preset): ready a few
    /// seconds after the end, but a machine too slow for it slows the emulation down. Without
    /// it, the video is encoded once the recording ends (Video > Encode while recording).
    #[arg(long, help_heading = RECORD)]
    pub record_live: bool,

    /// The AY's registers once a frame (on the VSYNC), as a YM6 file, until the run ends.
    #[arg(long, value_name = "FILE", help_heading = RECORD)]
    pub record_ym: Option<String>,

    /// The sound as a WAV file, until the run ends (the sound of full speed is not kept).
    #[arg(long, value_name = "FILE", help_heading = RECORD)]
    pub record_wav: Option<String>,

    /// Typed on the CPC keyboard at --type-at, the keys written as in CSL's key_output: \n,
    /// \(RET), \(ESC), \(COP), \(DEL)... and \(WAIT n), n seconds (a program's prompt) before
    /// the keys after it. Keys pressed together are in braces: {\(CTR)h} is Ctrl+H.
    #[arg(long = "type", value_name = "TEXT", value_parser = parse_typed, help_heading = TYPING)]
    pub text: Option<String>,

    /// A BASIC listing (text) put in memory at --type-at, then RUN typed (and --type).
    #[arg(long, value_name = "FILE.bas", help_heading = TYPING)]
    pub basic: Option<String>,

    /// Starts the media by itself once the machine has booted, as a user would: RUN" of the
    /// disc's program (--dsk: its menu or loader, else its biggest file), |CPM for a CP/M
    /// system disc, |TAPE and RUN" for --cdt. Typed as soon as BASIC waits for a key, before --type.
    #[arg(long, help_heading = TYPING)]
    pub autorun: bool,

    /// When --type and --basic start, in seconds.
    #[arg(long, value_name = "S", default_value_t = 3.0, help_heading = TYPING)]
    pub type_at: f64,

    /// Serves the AMSpiriT-Lite compatible debug API on 127.0.0.1 (GET /api/doc lists the
    /// endpoints), with the window or with --console.
    #[arg(long, help_heading = DEBUG)]
    debug_server: bool,

    /// A Model Context Protocol server, for an assistant (Claude Code...) to drive the debugger:
    /// no window, the machine in real time, the protocol on the standard input and output (the
    /// assistant starts bemu: claude mcp add bemu -- bemu --mcp game.dsk). --debug-paused
    /// applies.
    #[arg(long, help_heading = DEBUG, conflicts_with_all = ["debug_port", "window_flag"])]
    mcp: bool,

    /// With --mcp: the protocol over HTTP on this port (http://127.0.0.1:PORT/mcp) instead of
    /// the standard input and output, for an assistant that does not start bemu itself. The
    /// --debug-bind, --debug-allow and --debug-token options apply.
    #[arg(long, value_name = "PORT", help_heading = DEBUG, requires = "mcp")]
    port: Option<u16>,

    /// The debug server's port (--debug-server implied).
    #[arg(long, value_name = "PORT", help_heading = DEBUG)]
    debug_port: Option<u16>,

    /// The address the debug server listens on, for a debugger on another computer: 0.0.0.0 for
    /// every network of this one (--debug-server implied). Give a --debug-token with it.
    #[arg(long, value_name = "ADDRESS", help_heading = DEBUG)]
    debug_bind: Option<std::net::IpAddr>,

    /// A name the debug server is also asked under (cpc.local), or a site whose pages it also
    /// answers (https://ide.example); * for any. Several can be given.
    #[arg(long, value_name = "NAME", help_heading = DEBUG)]
    debug_allow: Vec<String>,

    /// What every request to the debug server must carry, as "Authorization: Bearer TOKEN" or
    /// "?token=TOKEN".
    #[arg(long, value_name = "TOKEN", help_heading = DEBUG, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    debug_token: Option<String>,

    /// The folder where the debug server's callers (the API, an assistant) may read and write
    /// files through the monitor's commands (load, save, record...): the one bemu is started in
    /// unless said; "any" for no limit. What is typed at the keyboard has none.
    #[arg(long, value_name = "FOLDER", help_heading = DEBUG)]
    debug_files: Option<std::path::PathBuf>,

    /// The debug server starts paused, for a debugger to set its breakpoints before anything
    /// runs (--debug-server implied).
    #[arg(long, help_heading = DEBUG)]
    pub debug_paused: bool,

    /// A symbol file for the monitor and the debug server (repeatable): name equ #4000,
    /// name: equ 0x4000, name = $4000, name #4000, 4000 name.
    #[arg(long = "sym", value_name = "FILE", help_heading = DEBUG)]
    pub symbols: Vec<String>,

    /// The debugger's project file: the names of addresses, the comments written on them and the
    /// operands kept as numbers are read from it, and written in it each time one changes (a
    /// file that does not exist yet starts a project). A symbol file to other tools.
    #[arg(long, value_name = "FILE", help_heading = DEBUG)]
    pub project: Option<String>,

    /// How the picture is rendered, in the window, the recording and the screenshots (raw: the
    /// monitor's ideal picture; the others CRT approximations). right Alt+F2 cycles them in the window.
    /// The window shows a ctm by default, the headless runs the raw picture.
    #[arg(long, value_name = DisplayMode::NAMES, help_heading = DISPLAY)]
    display: Option<DisplayMode>,

    /// Renders the CRTs on the GPU (the default; --crt-gpu=false renders them on the CPU, which is
    /// also what happens when there is no GPU; on Windows the GPU draws them in any case).
    #[arg(long = "crt-gpu", value_name = "BOOL", default_value_t = true, num_args = 0..=1, default_missing_value = "true", action = clap::ArgAction::Set, help_heading = DISPLAY)]
    pub gpu: bool,

    /// How curved a CRT's glass is, times its tube's own bulge: 0 (flat) to 4. 1 by default in
    /// the window, flat in the headless runs.
    #[arg(long, value_parser = parse_curvature, help_heading = DISPLAY)]
    curvature: Option<f32>,

    /// How long a CRT's phosphors glow once the beam has gone (a moving sprite leaves a fading
    /// trail), times its tube's own persistence: 0 (none) to 4. 1 by default in the window, none
    /// in the headless runs.
    #[arg(long, value_parser = parse_afterglow, help_heading = DISPLAY)]
    afterglow: Option<f32>,

    /// What a black ink is drawn at: on a real tube a dark grey, the sync being blacker (0). Not
    /// with the debug server, whose pictures stay exact.
    #[arg(long, alias = "brightness", value_name = "0-255", default_value_t = DEFAULT_BLACK_LEVEL, help_heading = DISPLAY)]
    pub black_level: u8,

    /// The monitor's H-hold knob, -100 to 100: 0 is where the monitor is set and every picture is
    /// steady; away from it the picture slides sideways, and tears near the ends of the scale. Not
    /// with the debug server.
    #[arg(long, value_name = "-100-100", default_value_t = 0, allow_negative_numbers = true, value_parser = clap::value_parser!(i8).range(-100..=100), help_heading = DISPLAY)]
    pub hhold: i8,

    /// The monitor's V-hold knob, -100 to 100: 0 is where the monitor is set and every picture is
    /// steady; below about -60 and above about 60 the picture rolls. Not with the debug server.
    #[arg(long, value_name = "-100-100", default_value_t = 0, allow_negative_numbers = true, value_parser = clap::value_parser!(i8).range(-100..=100), help_heading = DISPLAY)]
    pub vhold: i8,

    /// Draws where the CPU wrote to the CRTC and the Gate Array, on the screenshots and in the
    /// window (right Alt+F6 shows or hides it there).
    ///
    /// A short bar where the beam was: CRTC R0-R9 cyan, R12/R13 orange, other registers white,
    /// register selects grey, inks yellow (pen selects dark yellow), mode/ROMs magenta, RAM green.
    #[arg(long, help_heading = DISPLAY)]
    pub overlay: bool,

    /// Draws where the interrupts fall, on the screenshots and in the window: a dashed line where one is
    /// taken, a dotted one where one is asked for and has to wait.
    ///
    /// The Gate Array's are red, the CPC+'s raster interrupts blue, its sound channels' green.
    #[arg(long, help_heading = DISPLAY)]
    pub overlay_interrupts: bool,

    /// Shows the keys of the CPC being pressed in a corner of its picture, on the screenshots and the
    /// videos too (not on the screenshots of a --csl script).
    #[arg(long, help_heading = DISPLAY)]
    pub show_keys: bool,

    /// Experimental: the window's frames are paced as the web page's are (the pacer both then
    /// share), in the place of the window's own timing. To compare the two; not the default.
    #[arg(long, help_heading = DISPLAY)]
    pub pacer: bool,

    /// The window without its menu bar (Tools > Show menu bar, or the command palette,
    /// right Alt+P, shows it again).
    #[arg(long, help_heading = DISPLAY)]
    pub no_menu: bool,

    /// A PlayCity on the expansion port: two more AYs, right and left, and a CTC whose channel 1
    /// counts the CRTC's CURSOR to an NMI.
    #[arg(long, help_heading = EXPANSIONS)]
    pub playcity: bool,

    /// A Kempston mouse on the expansion port (&FBEE X, &FBEF Y, &FAEF buttons), moved by the
    /// host's mouse over the CPC's screen.
    #[arg(long, help_heading = EXPANSIONS)]
    pub kempston_mouse: bool,

    /// A MultiPlay (&F990 to &F995): two more ports, for the third and the fourth joysticks of the
    /// host, or for its mouse: --multiplay joystick,mouse (SymbOS takes one in the port B).
    #[arg(long, value_name = "A,B", num_args = 0..=1, default_missing_value = "joystick,joystick", value_parser = parse_multiplay, help_heading = EXPANSIONS)]
    pub multiplay: Option<[bool; 2]>,

    /// An AMX mouse on the joystick port, in place of joystick 1 (matrix line 9), moved by the
    /// host's mouse over the CPC's screen.
    #[arg(long, help_heading = EXPANSIONS)]
    pub amx_mouse: bool,

    /// A Gunstick (MHT's light gun) on the joystick port, in place of joystick 1: it aims where
    /// the host's mouse points on the CPC's screen, the left button its trigger.
    #[arg(long, help_heading = EXPANSIONS)]
    pub gunstick: bool,

    /// A DAC on the printer port (a signed byte written to &EFxx).
    #[arg(long, help_heading = EXPANSIONS)]
    pub digiblaster: bool,

    /// The device of Wizcat's Virtual Net 96 on the printer port (a transistor between /STROBE and
    /// BUSY, and the wire to the other CPCs), its switch off: Machine > Expansions > Printer and
    /// serial > Virtual Net 96 > Switch on, once the program of the network runs.
    #[arg(long, conflicts_with_all = ["digiblaster", "dmp2000"], help_heading = EXPANSIONS)]
    pub vn96: bool,

    /// An end of the crossed cable of two CPCs on the printer port: D0 of each on BUSY of the other
    /// (Power Tetris, Rubik's Race).
    #[arg(long, conflicts_with_all = ["digiblaster", "dmp2000", "vn96"], help_heading = EXPANSIONS)]
    pub link_cable: bool,

    /// Wait on this TCP port (6128 by default) for other bemus, whose CPCs are then on the same
    /// wire or cable as this one: with --vn96 or --link-cable, in the window.
    #[arg(long, value_name = "PORT", num_args = 0..=1, default_missing_value = "6128", value_parser = clap::value_parser!(u16).range(1..), help_heading = EXPANSIONS)]
    pub link_host: Option<u16>,

    /// With --link-host: the router lets bemus of the Internet in too (by UPnP, until the session
    /// ends), and the address to give the other players is shown.
    #[arg(long, requires = "link_host", help_heading = EXPANSIONS)]
    pub link_internet: bool,

    /// Join the bemu that waits at this address, the one it shows (none: the one that waits on this
    /// network): with the same of --vn96 or --link-cable as it has, in the window.
    #[arg(long, value_name = "ADDRESS", num_args = 0..=1, default_missing_value = "", conflicts_with = "link_host", help_heading = EXPANSIONS)]
    pub link_join: Option<String>,

    /// Cheetah's AmDrum: a DAC on the expansion port (an unsigned byte written to &FFxx).
    #[arg(long, help_heading = EXPANSIONS)]
    pub amdrum: bool,

    /// Amstrad's SSA-1 speech synthesiser (an SP0256-AL2 at &FBEE).
    #[arg(long, help_heading = EXPANSIONS)]
    pub ssa1: bool,

    /// dk'tronics' speech synthesiser (an SP0256-AL2 at &FBFE).
    #[arg(long, help_heading = EXPANSIONS)]
    pub dk_speech: bool,

    /// Techni-Musique's speech synthesiser (an MEA 8000 at &FBFE and &FBFF).
    #[arg(long, help_heading = EXPANSIONS)]
    pub techni_musique: bool,

    /// The DMP2000's character set: usa, france, germany, uk, denmark, sweden, italy, spain, japan
    /// (the printer's DIP switches; ESC R n changes it). The CPC's own £ is not the printer's:
    /// uk makes code &23 a £.
    #[arg(long, value_name = "COUNTRY", value_parser = parse_charset, requires = "dmp2000", help_heading = EXPANSIONS)]
    pub dmp2000_charset: Option<u8>,

    /// Another EPROM than the DMP2000's own (embedded, from a Spanish one; FILE or inner://NAME),
    /// 16K: its near letter quality characters are the printer's (the draft ones, in the
    /// processor, are not in a dump: the two passes of the letter quality ones are struck
    /// together).
    #[arg(long, value_name = "FILE", requires = "dmp2000", help_heading = EXPANSIONS)]
    pub dmp2000_rom: Option<String>,

    /// The DMP2000 takes the time a real one takes: 105 characters a second, 200 ms a line feed
    /// (BUSY stays up meanwhile), instead of printing at once.
    #[arg(long, requires = "dmp2000", help_heading = EXPANSIONS)]
    pub dmp2000_realtime: bool,

    /// An Amstrad DMP2000 printer on the printer port (PRINT #8, LIST #8, CTRL-SHIFT-ESC...).
    ///
    /// When the run ends, what it printed is written as PREFIX.txt (the text), PREFIX.prn (the
    /// bytes it received) and PREFIX_001.png... (the sheets of fan-fold paper, with their
    /// tractor holes, as its 9 needles struck them).
    #[arg(long, value_name = "PREFIX", help_heading = EXPANSIONS)]
    pub dmp2000: Option<String>,

    /// An M4 board, the folder its SD card: RUN"file, CAT, |DIR, |CD... on the folder.
    ///
    /// Its WiFi is the host's network (sockets, |HTTPGET, |HTTPMEM, |NETSTAT, |TIME with
    /// m4/config.txt's tz; nothing is joined, |NETSET only writes m4/config.txt). RulezCharge
    /// downloads from cpcrulez.fr: --m4 DIR --rom 5=inner://rulezcharge, then |RZ
    /// (examples/rulezcharge.sh).
    ///
    /// Its hack button (Machine > Expansions > M4 > Hack button) starts the hack menu: the file
    /// NMIROM.BIN at the root of DIR (bemu comes without it: https://github.com/M4Duke/m4hackmenu,
    /// assembled with rasm).
    #[arg(long, value_name = "DIR", help_heading = EXPANSIONS)]
    pub m4: Option<String>,

    /// Another ROM for the M4 than its bundled v2.0.8.
    #[arg(long, value_name = "FILE", help_heading = EXPANSIONS)]
    pub m4_rom: Option<String>,

    /// The slot of the M4's ROM (6 by default).
    #[arg(long, value_name = "SLOT", help_heading = EXPANSIONS)]
    pub m4_slot: Option<u8>,

    /// The M4's WiFi off (|WIFI,0 too).
    #[arg(long, help_heading = EXPANSIONS)]
    pub m4_no_wifi: bool,

    /// An Albireo (a CH376 at &FE80), its USB key a folder or a FAT image (whole, or
    /// partitioned).
    #[arg(long, value_name = "DIR|IMAGE", help_heading = EXPANSIONS)]
    pub albireo: Option<String>,

    /// A mouse in the USB port of an Albireo at &FE80, moved by the host's (SymbOS uses it); the key
    /// of --albireo is then on a second one, at &FE40.
    #[arg(long, help_heading = EXPANSIONS)]
    pub albireo_mouse: bool,

    /// Romantic Robot's Multiface II: with the ROM bemu comes with, or FILE.rom (a dump of its 8K
    /// program). Its buttons: Machine > Expansions > Stop buttons > Multiface II > Window (Stop: right Alt+Shift+F8).
    #[arg(long, value_name = "FILE.rom", num_args = 0..=1, default_missing_value = "", help_heading = EXPANSIONS)]
    pub multiface2: Option<String>,

    /// The Mirage Imager: with the ROM bemu comes with, or FILE.rom (a dump of its 8K program). Its
    /// buttons: Machine > Expansions > Stop buttons > Mirage Imager > Window.
    #[arg(long, value_name = "FILE.rom", num_args = 0..=1, default_missing_value = "", help_heading = EXPANSIONS)]
    pub mirage_imager: Option<String>,

    /// Hackit (Le Hacker), with FILE.rom: a dump of its 16K program (bemu comes with none). Its switch
    /// is off: Machine > Expansions > Stop buttons > Hackit > Switch on, then a reset, starts it.
    #[arg(long, value_name = "FILE.rom", help_heading = EXPANSIONS)]
    pub hackit: Option<String>,

    /// Vortex's RAM card fitted inside a CPC 464 or 664 (--model 464): an SP 512, or the one with KB
    /// of RAM (64, 128, 256, 320, 512), and its BOS ROM (upper ROM 6): |ID, |BOS, |BANK, |XM...
    #[arg(long, value_name = "KB", num_args = 0..=1, default_missing_value = "512", value_parser = parse_vortex_ram, help_heading = EXPANSIONS)]
    pub vortex: Option<usize>,

    /// The ROM of --vortex: 2.1 (BOS 2.1, the default: the 464's or the 664's), 1.0 (BOS 1.0, for
    /// the 464) or FILE.rom, a 16K dump.
    #[arg(long, value_name = "ROM", requires = "vortex", help_heading = EXPANSIONS)]
    pub vortex_rom: Option<String>,

    /// A ULIfAC (ikonsgr's card, with its own ROM: |HELP): ram (512K of RAM, the default), rom (a
    /// board of 32 ROMs) or dual (16 ROMs beside 256K of RAM, 192K on a 464).
    #[arg(long, value_name = "MODE", num_args = 0..=1, default_missing_value = "ram", value_parser = ["ram", "rom", "dual"], help_heading = EXPANSIONS)]
    pub ulifac: Option<String>,

    /// A ROM in a slot of --ulifac (0 to 31, the first 16 in dual mode): a file, or a ROM
    /// embedded in the executable (--list-roms). The option can be given several times.
    #[arg(long = "ulifac-rom", value_name = "SLOT=FILE", value_parser = parse_rom, requires = "ulifac", help_heading = EXPANSIONS)]
    pub ulifac_roms: Vec<(u8, String)>,

    /// Slot 0 of --ulifac (--ulifac-rom 0=FILE) is the lower ROM, in the firmware's place; upper
    /// ROM 0 is then slot 1.
    #[arg(long, requires = "ulifac", help_heading = EXPANSIONS)]
    pub ulifac_lower: bool,

    /// The USB key of --ulifac, a folder or a FAT image: |USB finds it (the card looks for it when
    /// the CPC starts), then CAT, LOAD, RUN and SAVE are its files, |MG and |FDC its disc images.
    #[arg(long, value_name = "DIR|IMAGE", requires = "ulifac", help_heading = EXPANSIONS)]
    pub ulifac_usb: Option<String>,

    /// Another program for the microcontroller of --ulifac than the revision 5 bemu comes with:
    /// the Intel HEX file as the card's author distributes it (the same layout).
    #[arg(long, value_name = "FILE.hex", requires = "ulifac", help_heading = EXPANSIONS)]
    pub ulifac_firmware: Option<String>,

    /// What is at the other end of the serial port of --ulifac while no USB key is in use: a PC with
    /// the card's utility in a folder (|EN2, |2CPC), its WiFi module on this computer's network
    /// (|WF), or a TCP null modem (listen:127.0.0.1:2323, connect:HOST:PORT).
    #[arg(long, value_name = "pc=DIR|wifi|listen:ADDR|connect:ADDR", value_parser = parse_ulifac_serial, requires = "ulifac", help_heading = EXPANSIONS)]
    pub ulifac_serial: Option<String>,

    /// A Play2CPC (FM sound, 512K of V-ROM, an NMI at any line). With a cartridge in it (.cpr, or .xpr:
    /// one a program can write, in memory), the CPC boots on it.
    #[arg(long, value_name = "CARTRIDGE", num_args = 0..=1, default_missing_value = "", help_heading = EXPANSIONS)]
    pub play2cpc: Option<String>,

    /// A Nova (32K NVRAM, a clock), the NVRAM kept in the file.
    #[arg(long, value_name = "FILE", help_heading = EXPANSIONS)]
    pub nova: Option<String>,

    /// An X-MEM (512K of RAM, 32 ROMs in 512K of flash memory), the flash kept in the file, which is
    /// made when it is first written.
    #[arg(long, value_name = "FILE", help_heading = EXPANSIONS)]
    pub xmem: Option<String>,

    /// The X-MEM's switches (comma separated): boot (its firmware and BASIC in place of the
    /// machine's), free (its flash can be written), hidden (its ROMs are not seen).
    #[arg(long, value_name = "SWITCHES", requires = "xmem", value_delimiter = ',', value_parser = ["boot", "free", "hidden"], help_heading = EXPANSIONS)]
    pub xmem_switches: Vec<String>,

    /// An X-MASS (an IDE disc of 512 MB at &FD06-&FD0F), its disc in the file, which grows as it is
    /// written.
    #[arg(long, value_name = "FILE", help_heading = EXPANSIONS)]
    pub xmass: Option<String>,

    /// A CPC Booster+ at &FF00-&FF27: a UART, two PWM channels (stereo sound), a 2 channels ADC,
    /// 512 bytes of EEPROM, 16K of program memory, a 5 bits TTL port, a multiplier, a keyboard
    /// decoder.
    #[arg(long, conflicts_with = "miniboster", help_heading = EXPANSIONS)]
    booster: bool,

    /// The MiniBooster, the Booster+'s variant (&FF01 reads 238, not 85).
    #[arg(long, help_heading = EXPANSIONS)]
    miniboster: bool,

    /// What the Booster's UART is wired to: loopback, or a TCP socket as a null modem
    /// (listen:127.0.0.1:2323, connect:host:port).
    #[arg(long, value_name = "loopback|listen:ADDR|connect:ADDR", help_heading = EXPANSIONS)]
    pub booster_uart: Option<String>,

    /// The Booster's 512 bytes of EEPROM, kept in the file.
    #[arg(long, value_name = "FILE", help_heading = EXPANSIONS)]
    pub booster_eeprom: Option<String>,

    /// The Booster's 16K of program memory (a dump of the BIOS), kept in the file.
    #[arg(long, value_name = "FILE", help_heading = EXPANSIONS)]
    pub booster_flash: Option<String>,

    /// What the Booster's ADC samples (a WAV or raw unsigned bytes), looped.
    #[arg(long, value_name = "FILE", help_heading = EXPANSIONS)]
    pub booster_adc: Option<String>,

    /// Willy with an OPL3LPT (an OPL3: &FEBC/&FEBE select a register of bank 0/1, &FEBD/&FEBF
    /// write it).
    #[arg(long, help_heading = EXPANSIONS)]
    willy_opl3: bool,

    /// The OPL3LPT at another base, Willy's jumper: &FEBC, &FEAC, &FEA4, &FE9C, &FE94, &FE8C,
    /// &FE84 (--willy-opl3 implied).
    #[arg(long, value_name = "ADDR", help_heading = EXPANSIONS)]
    willy_opl3_at: Option<String>,

    /// Willy with an S2P (a General MIDI synth: &FEAC the MIDI data, &FEAD the control/status),
    /// its instruments the SoundFont's.
    #[arg(long, value_name = "FILE.sf2", help_heading = EXPANSIONS)]
    pub willy_s2p: Option<String>,

    /// The S2P at another base, as --willy-opl3-at.
    #[arg(long, value_name = "ADDR", requires = "willy_s2p", help_heading = EXPANSIONS)]
    pub willy_s2p_at: Option<String>,

    /// A C4CPC in the cartridge slot (the machine is a 6128+ unless --model names another CPC+):
    /// the folder is its micro SD card, its cartridges in _C4CPC/0 to _C4CPC/F.
    #[arg(long, value_name = "FOLDER", conflicts_with = "cart", help_heading = EXPANSIONS)]
    pub c4cpc: Option<String>,

    /// The slot the C4CPC's four switches choose, 0 to F (F, where its menu is, or else the first
    /// slot filled).
    #[arg(long, value_name = "SLOT", requires = "c4cpc", value_parser = parse_slot, help_heading = EXPANSIONS)]
    pub c4cpc_switches: Option<u8>,

    /// A PicoGX in the cartridge slot (the machine is a 6128+ unless --model names another CPC+):
    /// the folder is its micro SD card. Its firmware, which has the menu, is
    /// downloaded there when no .uf2 file is.
    #[arg(long, value_name = "FOLDER", conflicts_with_all = ["cart", "c4cpc"], help_heading = EXPANSIONS)]
    pub picogx: Option<String>,

    /// Drive A is a Gotek with the HxC firmware: KEY is its USB key, a folder with the disc images or
    /// the image of a FAT disc (see --hxc to choose them from the CPC). A --dsk is left out.
    #[arg(long, value_name = "KEY", help_heading = EXPANSIONS)]
    pub gotek: Option<String>,

    /// The same for drive B; --dsk-b is left out.
    #[arg(long, value_name = "KEY", help_heading = EXPANSIONS)]
    pub gotek_b: Option<String>,

    /// A CPC Dandanator Mini (512K of flash: its romset boots in place of the firmware). Its USB
    /// serial port is not emulated.
    #[arg(long, value_name = "ROMSET", help_heading = EXPANSIONS)]
    pub dandanator: Option<String>,

    /// What the CPC programs into the Dandanator's flash goes back to the file.
    #[arg(long, requires = "dandanator", help_heading = EXPANSIONS)]
    pub dandanator_writable: bool,

    /// The options the command line gave (the others have their default value).
    #[arg(skip)]
    given: Vec<String>,
}

/// The options that set a preference kept from one run to the next, and its key (the `Config`
/// column of `crates/bemu-commands/menu-ui.csv`).
const PREFERENCES: &[(&str, &str)] = &[
    ("display", "rendering"),
    ("curvature", "curvature"),
    ("afterglow", "afterglow"),
    ("hhold", "hHold"),
    ("vhold", "vHold"),
    ("gpu", "gpu"),
    ("overlay", "overlay"),
    ("overlay_interrupts", "overlayInterrupts"),
    ("show_keys", "showKeys"),
    ("no_menu", "menuBar"),
    ("keyboard", "keyboard"),
    ("host_keyboard_layout", "hostLayout"),
    ("mute", "mute"),
    #[cfg(feature = "drive-sounds")]
    ("drive_sounds", "driveSounds"),
    #[cfg(feature = "keyboard-sounds")]
    ("keyboard_sounds", "keyboardSounds"),
    ("save_discs", "writeDiscs"),
    ("watch", "watchFiles"),
    ("record_live", "recordLive"),
    ("debug_server", "debugServer"),
    ("debug_paused", "debugServer"),
    ("debug_port", "debugServer"),
    ("debug_bind", "debugServer"),
    ("debug_port", "debugPort"),
    ("mcp", "debugServer"),
    ("port", "debugPort"),
];

const AFTER_HELP: &str = "\
With --console (and no --screenshot, --record or --debug-server), drops into the interactive
monitor once everything is loaded: the commands of VICE's monitor ('help' at its prompt lists
them). Without it, a live window opens.

In the window, F1 to F10 are the CPC's f1 to f9 and f0, left Alt its COPY. The shortcuts have right
Alt with them: F5 or F8 pauses and resumes (through the debug server when it runs, its clients
told), F4 toggles full speed (the emulation as fast as it can, silent, the picture shown 50 times
a second), F7 saves the machine's state in bemu_0000.sna (then 0001...) in the current directory,
F2 cycles the displays (not while recording), F6 shows or hides the overlay, F1 turns the disc of
drive A over (Shift+F1: drive B; 3\" drives), K switches the keyboard mapping, Enter the
fullscreen, Q closes it. Right Alt alone goes to the menus; Help > Keyboard shortcuts lists the
others and changes them.

The window (--frontend winit) has a menu bar with every command (--no-menu hides it) and a
command palette, right Alt+P: type a few letters of a command, Enter runs it. The machine is
changed while it runs (Machine > CRTC, Memory expansion, Expansions...): it keeps its state.";

/// `--every`: seconds apart, or frames apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Every {
    Seconds(f64),
    Frames(u64),
}

impl Args {
    /// The disc interface (a DDI-1 on a 464), if not the model's.
    pub fn disc_interface(&self) -> Option<bool> {
        (self.ddi || self.no_disc).then_some(self.ddi)
    }

    /// The OPL3LPT's base, if Willy has one.
    pub fn willy_opl3(&self) -> Option<String> {
        match &self.willy_opl3_at {
            Some(base) => Some(base.clone()),
            None => self.willy_opl3.then(|| "&FEBC".to_owned()),
        }
    }

    /// How the picture is rendered: `--display`, else a ctm in the window and the raw picture
    /// where there is none (a screenshot, a console run).
    pub fn display(&self) -> DisplayMode {
        self.display
            .unwrap_or(if self.window() && self.screenshot_dir.is_none() {
                DisplayMode::Crt(bemu::display::CrtProfile::Ctm644)
            } else {
                DisplayMode::RAW
            })
    }

    /// The glass's curvature: `--curvature`, else 1 for a CRT in the window, flat otherwise.
    pub fn curvature(&self) -> f32 {
        self.curvature.unwrap_or(
            if self.window() && self.screenshot_dir.is_none() { 1.0 } else { 0.0 },
        )
    }

    /// The phosphors' persistence: `--afterglow`, else 1 in the window, none otherwise.
    pub fn afterglow(&self) -> f32 {
        self.afterglow.unwrap_or(
            if self.window() && self.screenshot_dir.is_none() { 1.0 } else { 0.0 },
        )
    }

    /// Whether the live window runs: the default, unless --console or --mcp.
    pub fn window(&self) -> bool {
        !self.console && !self.mcp
    }

    pub fn debug_server(&self) -> bool {
        self.debug_server || self.debug_paused || self.debug_port.is_some() || self.debug_bind.is_some() || self.mcp
    }

    /// Whether the debug server is there for the Model Context Protocol (--mcp).
    pub fn mcp(&self) -> bool {
        self.mcp
    }

    /// Whether the protocol is spoken on the standard input and output (--mcp without --port).
    pub fn mcp_on_standard_streams(&self) -> bool {
        self.mcp && self.port.is_none()
    }

    /// The machine the command line describes (its cards without files; the others are plugged
    /// in the machine made).
    pub fn machine_spec(&self) -> Result<bemu::machine_spec::MachineSpec, String> {
        use bemu::machine_spec::{MachineSpec, Mouse, Printer, Speech};
        let language = match &self.language {
            Some(language) => Some(
                bemu::keyboard::KeyboardLayout::from_id(language)
                    .ok_or_else(|| format!("--language {language}: en, fr, es or dk"))?,
            ),
            None => self.french.then_some(bemu::keyboard::KeyboardLayout::French),
        };
        let font = match &self.dmp2000_rom {
            // (the machine keeps it as long as the program lives)
            Some(path) => {
                let eprom = bemu::roms::load_rom(path).map_err(|e| format!("--dmp2000-rom {e}"))?;
                Some(&*Box::leak(eprom.into_boxed_slice()))
            }
            None => None,
        };
        let printer = self.dmp2000.as_ref().map(|prefix| Printer {
            charset: self.dmp2000_charset.unwrap_or(0),
            realtime: self.dmp2000_realtime,
            export_to: Some(Box::leak(prefix.clone().into_boxed_str())),
            font,
        });
        let wanted = |wanted: bool, speech| wanted.then_some(speech);
        let mouse = |wanted: bool, mouse| wanted.then_some(mouse);
        Ok(MachineSpec {
            model: Some(self.model),
            crtc: Some(self.crtc),
            gate_array: self.gate_array,
            precision: self.precision,
            ram_kb: self.ram_kb,
            disc_interface: self.disc_interface(),
            brand: None,
            language,
            playcity: self.playcity,
            amdrum: self.amdrum,
            digiblaster: self.digiblaster,
            speech: [
                wanted(self.ssa1, Speech::Ssa1),
                wanted(self.dk_speech, Speech::DkTronics),
                wanted(self.techni_musique, Speech::TechniMusique),
            ]
            .into_iter()
            .flatten()
            .collect(),
            mice: [
                mouse(self.kempston_mouse, Mouse::Kempston),
                mouse(self.amx_mouse, Mouse::Amx),
                mouse(self.gunstick, Mouse::Gunstick),
            ]
            .into_iter()
            .flatten()
            .collect(),
            printer,
            willy_opl3: None,
        })
    }

    /// Whether the command line asks for `card` of the registry.
    pub fn wants(&self, card: &bemu::commands::cards::Card) -> bool {
        match card.flag {
            "--m4" => self.m4.is_some(),
            "--albireo" => self.albireo.is_some() || self.albireo_mouse,
            "--nova" => self.nova.is_some(),
            "--dandanator" => self.dandanator.is_some(),
            "--hackit" => self.hackit.is_some(),
            "--c4cpc" => self.c4cpc.is_some(),
            "--picogx" => self.picogx.is_some(),
            "--xmem" => self.xmem.is_some(),
            "--xmass" => self.xmass.is_some(),
            "--multiface2" => self.multiface2.is_some(),
            "--mirage-imager" => self.mirage_imager.is_some(),
            "--play2cpc" => self.play2cpc.is_some(),
            "--vortex" => self.vortex.is_some(),
            "--ulifac" => self.ulifac.is_some(),
            "--booster" => self.booster,
            "--miniboster" => self.miniboster,
            "--willy-opl3" => self.willy_opl3().is_some(),
            "--willy-s2p" => self.willy_s2p.is_some(),
            other => unreachable!("{other}: a card without its option"),
        }
    }

    /// What the cards are plugged with, as the settings keep it: the files and jumpers the command
    /// line names, the files read. A file that cannot be read is told with its option.
    pub fn device_files(&self) -> Result<bemu::commands::DeviceFiles, String> {
        use std::path::PathBuf;
        let args = self;
        let mut devices = bemu::commands::DeviceFiles::default();
        let named = |option: &str, file: &String| {
            let bytes = std::fs::read(file).map_err(|e| format!("{option}: {file}: {e}"))?;
            Ok::<_, String>((file.clone(), bytes.into()))
        };
        // (an empty name: the ROM bemu comes with)
        let own_rom = |option: &str, rom: &Option<String>| {
            rom.as_ref().filter(|rom| !rom.is_empty()).map(|rom| named(option, rom)).transpose()
        };
        devices.m4_sd = args.m4.as_ref().map(PathBuf::from);
        devices.m4_rom = args.m4_rom.clone();
        devices.m4_slot = args.m4_slot.unwrap_or(devices.m4_slot);
        devices.m4_wifi = !args.m4_no_wifi;
        devices.albireo = args.albireo.as_ref().map(PathBuf::from);
        devices.c4cpc = args.c4cpc.as_ref().map(PathBuf::from);
        devices.c4cpc_switches = args.c4cpc_switches;
        devices.picogx = args.picogx.as_ref().map(PathBuf::from);
        devices.gotek = [&args.gotek, &args.gotek_b].map(|key| key.as_ref().map(PathBuf::from));
        devices.xmem = args.xmem.as_ref().map(PathBuf::from);
        let switch = |name: &str| args.xmem_switches.iter().any(|switch| switch == name);
        (devices.xmem_boot, devices.xmem_free, devices.xmem_hidden) = (switch("boot"), switch("free"), switch("hidden"));
        devices.xmass = args.xmass.as_ref().map(PathBuf::from);
        devices.nova = args.nova.as_ref().map(PathBuf::from);
        devices.dmp2000_prefix = args.dmp2000.clone();
        devices.booster_uart = args.booster_uart.clone();
        devices.booster_eeprom = args.booster_eeprom.as_ref().map(PathBuf::from);
        devices.booster_flash = args.booster_flash.as_ref().map(PathBuf::from);
        devices.booster_adc = args.booster_adc.as_ref().map(PathBuf::from);
        devices.dandanator = args.dandanator.as_ref().map(|romset| named("--dandanator", romset)).transpose()?;
        devices.dandanator_writable = args.dandanator_writable;
        devices.multiface = own_rom("--multiface2", &args.multiface2)?;
        devices.mirage_imager = own_rom("--mirage-imager", &args.mirage_imager)?;
        devices.hackit = own_rom("--hackit", &args.hackit)?;
        devices.vortex_kb = args.vortex.unwrap_or(devices.vortex_kb);
        match args.vortex_rom.as_deref() {
            None | Some("2.1") => {}
            Some("1.0") => devices.vortex_first_bos = true,
            Some(_) => devices.vortex_rom = own_rom("--vortex-rom", &args.vortex_rom)?,
        }
        (devices.ulifac_board, devices.ulifac_dual) = match args.ulifac.as_deref() {
            Some("rom") => (true, false),
            Some("dual") => (true, true),
            _ => (false, false),
        };
        devices.ulifac_roms = args.ulifac_roms.iter().cloned().collect();
        devices.ulifac_lower = args.ulifac_lower;
        if args.ulifac_lower && !devices.ulifac_roms.contains_key(&0) {
            return Err("--ulifac-lower: slot 0 has no ROM (--ulifac-rom 0=FILE)".to_owned());
        }
        devices.ulifac_usb = args.ulifac_usb.as_ref().map(PathBuf::from);
        devices.ulifac_firmware = args.ulifac_firmware.clone();
        devices.ulifac_serial = args.ulifac_serial.clone();
        #[cfg(feature = "ext-willy")]
        {
            use bemu::willy::{parse_base, S2P_BASE};
            let opl3 = args.willy_opl3().map(|base| parse_base(&base).map_err(|e| format!("--willy-opl3-at {e}"))).transpose()?;
            let s2p = match &args.willy_s2p {
                Some(soundfont) => {
                    let base = args.willy_s2p_at.as_deref().map_or(Ok(S2P_BASE), parse_base);
                    let (name, soundfont) = named("--willy-s2p", soundfont)?;
                    Some((base.map_err(|e| format!("--willy-s2p-at {e}"))?, name, soundfont))
                }
                None => None,
            };
            devices.set_willy(opl3, s2p);
        }
        devices.play2cpc = args.play2cpc.clone().filter(|file| !file.is_empty());
        devices.roms = args.roms.iter().cloned().collect();
        Ok(devices)
    }

    /// Where the debug server's callers may read and write files.
    pub fn debug_files(&self) -> bemu::debug_server::Files {
        match &self.debug_files {
            None => bemu::debug_server::Files::default(),
            Some(any) if any.as_os_str() == "any" => bemu::debug_server::Files::Anywhere,
            Some(folder) => bemu::debug_server::Files::Under(folder.clone()),
        }
    }

    /// Who the debug server answers.
    pub fn debug_access(&self) -> bemu::debug_server::Access {
        let local = bemu::debug_server::Access::default();
        bemu::debug_server::Access {
            bind: self.debug_bind.unwrap_or(local.bind),
            allowed: self.debug_allow.clone(),
            token: self.debug_token.clone(),
        }
    }

    /// The discs named for the drives that are a Gotek, left out: it shows those of its key.
    fn take_discs_of_goteks(&mut self) -> Vec<String> {
        let drives = [(&self.gotek, &mut self.dsk_a), (&self.gotek_b, &mut self.dsk_b)];
        drives.into_iter().filter(|(key, _)| key.is_some()).filter_map(|(_, disc)| disc.take()).collect()
    }

    /// An embedded ROM in its slot, unless --rom put one there.
    fn fit_rom(&mut self, slot: u8, rom: &str) {
        if !self.roms.iter().any(|(fitted, _)| *fitted == slot) {
            self.roms.push((slot, rom.to_owned()));
        }
    }

    /// What --hxc plugs.
    fn fit_hxc(&mut self) {
        self.fit_rom(bemu::roms::hxc_slot(self.model), bemu::roms::HXC_ROM);
    }

    /// What --catrun plugs.
    fn fit_catrun(&mut self) {
        self.fit_rom(bemu::roms::CATRUN_SLOT, bemu::roms::CATRUN_ROM);
    }

    /// What --orgams plugs: its ROMs where it expects them, the RAM it uses.
    fn fit_orgams(&mut self) {
        const ORGAMS_ROMS: [(u8, &str); 5] = [
            (10, "inner://orgams"),
            (11, "inner://orgext"),
            (12, "inner://monogams"),
            (13, "inner://bricbrac"),
            (14, "inner://orgass"),
        ];
        for (slot, rom) in ORGAMS_ROMS {
            self.fit_rom(slot, rom);
        }
        self.ram_kb.get_or_insert(576);
    }

    pub fn debug_port(&self) -> u16 {
        // (--mcp --port: the port of its HTTP)
        self.port
            .or(self.debug_port)
            .unwrap_or(bemu::debug_server::DEFAULT_PORT)
    }
}

impl Args {
    /// The command line `line`, and which of its options were given.
    fn parsed<I, T>(line: I) -> Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        let matches = Self::command().try_get_matches_from(line)?;
        let mut args = Self::from_arg_matches(&matches)?;
        args.given = matches
            .ids()
            .map(|id| id.as_str())
            .filter(|id| matches.value_source(id) == Some(ValueSource::CommandLine))
            .map(str::to_owned)
            .collect();
        Ok(args)
    }

    /// The keys of the preferences the command line set: the ones kept from the last run do
    /// not replace them.
    pub fn given_preferences(&self) -> Vec<&'static str> {
        PREFERENCES
            .iter()
            .filter(|(option, _)| self.given.iter().any(|given| given == option))
            .map(|(_, key)| *key)
            .collect()
    }
}

pub fn parse_args() -> Args {
    let mut args = Args::parsed(std::env::args_os()).unwrap_or_else(|e| e.exit());
    if args.list_roms {
        print!("{}", bemu::roms::listing());
        std::process::exit(0);
    }
    if args.orgams {
        args.fit_orgams();
    }
    if args.crtc == CrtcType::Crtc3 {
        args.model = args.model.for_crtc(3);
    }
    // (a CRO says its own machine: it may be a set of ROMs)
    let cart = args.cart.as_ref().is_some_and(|spec| !bemu::roms::is_cro(spec));
    if (cart || args.c4cpc.is_some() || args.picogx.is_some()) && !args.model.is_plus() {
        // a cartridge needs a CPC+
        args.model = CpcModel::Cpc6128Plus;
    }
    if args.hxc {
        args.fit_hxc();
    }
    if args.catrun {
        args.fit_catrun();
    }
    for disc in args.take_discs_of_goteks() {
        eprintln!("{disc}: left out, its drive is a Gotek");
    }
    args
}

/// The ports of a MultiPlay that have a mouse.
fn parse_multiplay(value: &str) -> Result<[bool; 2], String> {
    let port = |name: &str| match name {
        "joystick" => Some(false),
        "mouse" => Some(true),
        _ => None,
    };
    value
        .split_once(',')
        .and_then(|(a, b)| Some([port(a)?, port(b)?]))
        .ok_or_else(|| "joystick or mouse for each port: joystick,mouse".to_owned())
}

fn parse_slot(value: &str) -> Result<u8, String> {
    parse_in(value, 16)
        .filter(|slot| *slot < 16)
        .map(|slot| slot as u8)
        .ok_or_else(|| "a slot from 0 to F".to_owned())
}

fn parse_ram(value: &str) -> Result<usize, String> {
    let kb = parse(value).ok_or("a size in KB")? as usize;
    if (kb >= 64 && kb.is_multiple_of(64) && kb <= 576) || kb == 4160 {
        Ok(kb)
    } else {
        Err("64, 128, ... 576, or 4160 for a 4MB card (KB)".to_owned())
    }
}

/// The RAM of one of Vortex's cards.
fn parse_vortex_ram(value: &str) -> Result<usize, String> {
    let sizes = [64, 128, 256, 320, 512];
    parse(value).map(|kb| kb as usize).filter(|kb| sizes.contains(kb)).ok_or_else(|| "64, 128, 256, 320 or 512 (KB)".to_owned())
}

fn parse_charset(value: &str) -> Result<u8, String> {
    bemu::machine_spec::charset(value)
}

/// `0`-`4`, `1A` or `1B` (`1` is a 1A).
fn parse_precision(value: &str) -> Result<bemu::motherboard::Precision, String> {
    value.parse()
}

fn parse_crtc(value: &str) -> Result<CrtcType, String> {
    value.parse()
}

fn parse_gate_array(value: &str) -> Result<bemu::ga::GateArrayType, String> {
    bemu::machine_spec::gate_array(value)
}

fn parse_rom(value: &str) -> Result<(u8, String), String> {
    value
        .split_once('=')
        .and_then(|(slot, path)| Some((parse(slot)?.try_into().ok()?, path.to_owned())))
        .ok_or_else(|| "SLOT=FILE (slot 0-255)".to_owned())
}

fn parse_ulifac_serial(value: &str) -> Result<String, String> {
    value.parse::<bemu_commands::commands::cards::UlifacSerial>().map(|_| value.to_owned())
}

fn parse_every(value: &str) -> Result<Every, String> {
    match value.strip_suffix('f') {
        Some(frames) => parse(frames)
            .filter(|n| *n > 0)
            .map(Into::into)
            .map(Every::Frames)
            .ok_or_else(|| "Nf: N a whole number of frames, from 1".to_owned()),
        None => parse_seconds(value)
            .ok()
            .filter(|s| *s > 0.0)
            .map(Every::Seconds)
            .ok_or_else(|| "seconds, or frames as Nf".to_owned()),
    }
}

fn parse_seconds(value: &str) -> Result<f64, String> {
    value
        .parse()
        .ok()
        .filter(|s: &f64| *s >= 0.0)
        .ok_or_else(|| "seconds".to_owned())
}

fn parse_curvature(value: &str) -> Result<f32, String> {
    value
        .parse()
        .ok()
        .filter(|c: &f32| (0.0..=4.0).contains(c))
        .ok_or_else(|| "a number from 0 (flat) to 4".to_owned())
}

fn parse_afterglow(value: &str) -> Result<f32, String> {
    value
        .parse()
        .ok()
        .filter(|c: &f32| (0.0..=4.0).contains(c))
        .ok_or_else(|| "a number from 0 (none) to 4".to_owned())
}

/// `--type`'s text, `\n` a newline.
fn parse_typed(value: &str) -> Result<String, String> {
    Ok(value.replace("\\n", "\n"))
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::{Args, Every};

    #[test]
    fn the_command_line_is_consistent() {
        Args::command().debug_assert();
    }

    #[test]
    fn options_parse_as_before() {
        let args = Args::try_parse_from([
            "bemu",
            "--every",
            "3f",
            "--rom",
            "7=inner://unidos",
            "--no-disc",
            "--debug-port",
            "7000",
            "--type",
            "run\"a\\n",
            "--willy-opl3",
        ])
        .unwrap();
        assert_eq!(args.every, Every::Frames(3));
        assert_eq!(args.roms, [(7, "inner://unidos".to_owned())]);
        assert_eq!(args.disc_interface(), Some(false));
        assert!(args.debug_server());
        assert_eq!(args.debug_port(), 7000);
        assert_eq!(args.text.as_deref(), Some("run\"a\n"));
        assert_eq!(args.willy_opl3().as_deref(), Some("&FEBC"));
        // --mcp: no window, the debugger on the standard streams, or over HTTP on a port given
        let args = Args::try_parse_from(["bemu", "--mcp"]).unwrap();
        assert!(args.mcp() && args.mcp_on_standard_streams() && args.debug_server() && !args.window());
        let args = Args::try_parse_from(["bemu", "--mcp", "--port", "7001"]).unwrap();
        assert!(args.mcp() && !args.mcp_on_standard_streams() && !args.window());
        assert_eq!(args.debug_port(), 7001);
        assert!(Args::try_parse_from(["bemu", "--port", "7001"]).is_err());
        assert!(Args::try_parse_from(["bemu", "--mcp", "--debug-port", "7001"]).is_err());
        assert!(Args::try_parse_from(["bemu", "--ddi", "--no-disc"]).is_err());
        assert!(Args::try_parse_from(["bemu", "--ram", "100"]).is_err());
    }

    /// The cards of the command line are plugged from the settings it fills, as the menus plug them.
    #[test]
    fn the_cards_named_are_what_the_settings_keep() {
        let rom = std::env::temp_dir().join(format!("bemu_cli_hackit_{}.rom", std::process::id()));
        std::fs::write(&rom, vec![0u8; 0x4000]).unwrap();
        let rom_name = rom.to_str().unwrap();
        let line = ["bemu", "--nova", "n.nvram", "--xmem", "x.rom", "--xmem-switches", "boot,hidden", "--hackit", rom_name, "--multiface2", ""];
        let devices = Args::try_parse_from(line).unwrap().device_files().unwrap();
        assert_eq!(devices.nova.as_deref(), Some(std::path::Path::new("n.nvram")));
        assert_eq!((devices.xmem_boot, devices.xmem_free, devices.xmem_hidden), (true, false, true));
        assert_eq!(devices.hackit.as_ref().map(|(name, rom)| (name.as_str(), rom.len())), Some((rom_name, 0x4000)));
        assert!(devices.multiface.is_none(), "the ROM bemu comes with");
        #[cfg(feature = "ext-multiface")]
        {
            assert!(bemu::commands::cards::hackit(&devices).is_ok());
            assert!(bemu::commands::cards::stop_card::<bemu::multiface::Multiface2>(&devices.multiface).is_ok());
        }
        std::fs::remove_file(&rom).unwrap();
        // a file that is not there is told with its option
        let missing = Args::try_parse_from(["bemu", "--hackit", "/nowhere/hackit.rom"]).unwrap().device_files();
        assert!(missing.is_err_and(|e| e.starts_with("--hackit: /nowhere/hackit.rom")));
    }

    /// The command line's machine is the one its description makes.
    #[test]
    fn the_command_line_describes_its_machine() {
        let line = ["bemu", "--model", "464", "--ram", "128", "--ga", "40007", "--kempston-mouse", "--amx-mouse", "--french"];
        let spec = Args::try_parse_from(line).unwrap().machine_spec().unwrap();
        use bemu::motherboard::CpcModel;
        assert_eq!(spec.model, Some(CpcModel::Cpc464));
        assert_eq!(spec.ram_kb, Some(128));
        assert_eq!(spec.mice.len(), 2);
        assert_eq!(spec.language, Some(bemu::keyboard::KeyboardLayout::French));
        let mb = spec.builder().unwrap().build();
        assert_eq!((mb.model(), mb.total_ram_kb()), (CpcModel::Cpc464, 128));
        assert!(Args::try_parse_from(["bemu", "--language", "xx"]).unwrap().machine_spec().is_err());
    }

    /// Each card of the registry has its option, asked or not.
    #[test]
    fn every_card_of_the_registry_has_its_option() {
        let none = Args::try_parse_from(["bemu"]).unwrap();
        let options = Args::command();
        for card in bemu::commands::cards::CARDS {
            let long = card.flag.trim_start_matches("--");
            assert!(options.get_arguments().any(|option| option.get_long() == Some(long)), "{}", card.flag);
            assert!(!none.wants(card), "{}", card.flag);
        }
        let asked = Args::try_parse_from(["bemu", "--nova", "n.nvram", "--miniboster"]).unwrap();
        let wanted: Vec<_> = bemu::commands::cards::CARDS.iter().filter(|card| asked.wants(card)).map(|card| card.name).collect();
        assert_eq!(wanted, ["Nova", "MiniBooster"]);
    }

    /// The Gotek shows its own discs: the one named for its drive would lend its file to them.
    #[test]
    fn a_disc_does_not_go_in_a_drive_that_is_a_gotek() {
        let line = ["bemu", "--dsk", "a.dsk", "--dsk-b", "b.dsk", "--gotek-b", "key", "--gotek", "other"];
        for (words, left_out) in [(9, &["a.dsk", "b.dsk"][..]), (7, &["b.dsk"]), (5, &[])] {
            let mut args = Args::try_parse_from(&line[..words]).unwrap();
            assert_eq!(args.take_discs_of_goteks(), left_out);
            assert_eq!(args.dsk_a.is_none(), left_out.contains(&"a.dsk"));
        }
    }

    /// The manager's ROM is where the firmware of the model looks for one.
    #[test]
    fn the_hxc_manager_has_its_slot() {
        for (model, slot) in [("464", 5), ("6128", 9)] {
            let mut args = Args::try_parse_from(["bemu", "--model", model, "--hxc"]).unwrap();
            args.fit_hxc();
            assert_eq!(args.roms, [(slot, "inner://hxc".to_owned())]);
        }
    }

    /// CATRUN's ROM leaves its slot to one that is named for it.
    #[test]
    fn catrun_has_its_slot() {
        for (line, rom) in [(&["bemu", "--catrun"][..], "inner://catrun"), (&["bemu", "--catrun", "--rom", "2=inner://hxc"], "inner://hxc")] {
            let mut args = Args::try_parse_from(line).unwrap();
            args.fit_catrun();
            assert_eq!(args.roms, [(2, rom.to_owned())]);
        }
    }

    /// Only the options given replace the preferences kept: one left to its default does not.
    #[test]
    fn the_preferences_given_are_known() {
        let args = Args::parsed(["bemu", "--dsk", "game.dsk"]).unwrap();
        assert!(args.given_preferences().is_empty());
        let args = Args::parsed(["bemu", "--display", "raw", "--hhold", "0", "--mute"]).unwrap();
        assert_eq!(args.given_preferences(), ["rendering", "hHold", "mute"]);
        let args = Args::parsed(["bemu", "--debug-port", "7000", "--crt-gpu=false"]).unwrap();
        assert_eq!(args.given_preferences(), ["gpu", "debugServer", "debugPort"]);
    }

    /// Every option named as a preference is one of the command line.
    #[test]
    fn the_preferences_name_options() {
        let command = Args::command();
        for (option, _) in super::PREFERENCES {
            assert!(command.get_arguments().any(|arg| arg.get_id() == option), "{option}");
        }
    }
}
