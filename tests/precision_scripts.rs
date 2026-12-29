//! Programs played from their disc by a CSL script on machines side by side: one on the Gate
//! Array's ticks (`Precision::Ga`, the reference), one at the precision of a NOP
//! (`Precision::Nop`, the short cuts), and for some one at `Precision::Auto`.
//!
//! At the precision of a NOP every program must run as on the ticks: the same state every
//! millisecond, but for what only the Gate Array's pixels read, the same RAM and the same sound
//! samples. Its monitor must be given the same syncs, to the tick: every line starts where the
//! ticks start it, with the same pull. Then:
//!
//! - the programs of [`shown_alike`] must also show, strictly, the picture of the ticks in
//!   every frame. Four games (`validation/games/<game>/<game>.csl`: the cracker's questions
//!   answered, the game loaded, a game started and its keys pressed) and the demos of
//!   `validation/demos` that the precision of a NOP shows whole. A frame that differs is a bug
//!   of the short cuts, never a detail given up;
//! - the demos of [`shown_alike_by_auto`] need the Gate Array's pixel clock for a pixel or
//!   two of some lines (see each): the precision of a NOP may show them otherwise, the auto
//!   precision must show them as the ticks do;
//! - the programs of a CPC+ are all compared that way: the precision of a NOP owes their
//!   program, the auto precision their picture.
//!
//! The games are run with the suite (some six minutes). A demo's script lasts from one to ten
//! minutes of a CPC, at two or three precisions: they are run on purpose,
//!
//! ```text
//! cargo test --release --test it precision_scripts:: -- --ignored
//! ```
//!
//! `cargo run --release --example shadow -- validation/games/gryzor/gryzor.csl --shots dir`
//! runs one comparison, saves the frames that differ, and with `--explain` says which
//! instructions of the first one show another colour.

use bemu::csl_runner::{CslRunner, Progress};
use bemu::monitor::BeamLine;
use bemu::motherboard::{MotherboardBuilder, Precision};
use bemu::psg::AudioConfig;

/// T-states between two comparisons of the state: a millisecond.
const CHUNK: usize = 4000;

/// A script and what it runs from: its folder (from the repository's root), its name and the
/// disc or cartridge beside it.
#[derive(Clone, Copy)]
struct Script {
    dir: &'static str,
    name: &'static str,
    media: &'static str,
}

/// The script started on a machine at `precision`; `None` without its disc (a checkout that
/// leaves the programs out).
fn started(script: Script, precision: Precision) -> Option<CslRunner> {
    let Script { dir, name, media } = script;
    let dir = format!("{}/{dir}", env!("CARGO_MANIFEST_DIR"));
    if !std::path::Path::new(&format!("{dir}/{media}")).exists() {
        eprintln!("{name}: no {media} in {dir}, nothing compared");
        return None;
    }
    let output = std::env::temp_dir().join(format!("bemu_precision_{name}_{}", precision.name()));
    let mut runner = CslRunner::new(output);
    let mut builder = MotherboardBuilder::default();
    builder.enable_interruptions();
    builder.set_precision(precision);
    runner.set_machine(builder);
    runner.start_file(format!("{dir}/{name}.csl")).expect("the script starts");
    // (it goes to the machines the script builds after this one)
    runner.motherboard_mut().set_audio_output(Some(AudioConfig::stereo(44_100)));
    Some(runner)
}

/// What the machines showed over a script.
struct Shown {
    frames: u32,
    /// When (seconds of the CPC) the frames of the precision of a NOP whose picture is not the
    /// reference's ended.
    other_pictures: Vec<f64>,
    /// How many colours the last frame shows.
    colours: usize,
    /// Something was heard.
    heard: bool,
}

/// The state's parts that differ between two machines.
fn differing(a: &[(&'static str, Vec<u8>)], b: &[(&'static str, Vec<u8>)]) -> Vec<&'static str> {
    a.iter().zip(b).filter(|(a, b)| a != b).map(|((part, _), _)| *part).collect()
}

/// The lines the monitor of a machine swept since the last call (where each starts, its sync,
/// how far the picture is pulled), and where its beam is.
fn monitor_lines(runner: &mut CslRunner) -> (Vec<BeamLine>, (usize, usize)) {
    let monitor = runner.monitor_mut();
    (monitor.take_beam_log(), monitor.beam())
}

/// Two machines gave their monitors the same syncs (panics otherwise).
fn swept_alike(what: &str, a: &(Vec<BeamLine>, (usize, usize)), b: &(Vec<BeamLine>, (usize, usize))) {
    let first = a.0.iter().zip(&b.0).find(|(a, b)| a != b);
    assert!(a == b, "{what}: the monitor sweeps other lines, first {first:?}, beam {:?} for {:?}", b.1, a.1);
}

/// The script played to its end on the ticks and at the precision of a NOP: the same program
/// all along (panics otherwise), and what the pictures were. With `auto`, a third machine at
/// the auto precision, by the short cuts too, which must show what the ticks show: their
/// program every millisecond, their picture in every frame. `None` without the disc.
fn side_by_side(script: Script, auto: bool) -> Option<Shown> {
    let name = script.name;
    let mut reference = started(script, Precision::Ga)?;
    let mut shortcuts = started(script, Precision::Nop)?;
    let mut automatic = if auto { Some(started(script, Precision::Auto)?) } else { None };
    for runner in [&mut reference, &mut shortcuts].into_iter().chain(&mut automatic) {
        runner.monitor_mut().log_beam();
    }
    let mut lines = 0;
    let mut shown = Shown { frames: 0, other_pictures: Vec::new(), colours: 0, heard: false };
    loop {
        // (the script builds its machine again: the runner keeps its precision)
        let expected = reference.advance(CHUNK).expect("the reference runs");
        let got = shortcuts.advance(CHUNK).expect("the machine of the short cuts runs");
        let at = reference.elapsed_us() as f64 / 1e6;
        assert_eq!(
            std::mem::discriminant(&expected),
            std::mem::discriminant(&got),
            "{name}, {at:.3} s: the two scripts stop on the same thing"
        );
        let swept = monitor_lines(&mut reference);
        lines += swept.0.len();
        swept_alike(&format!("{name}, {at:.3} s"), &swept, &monitor_lines(&mut shortcuts));
        let (a, b) = (reference.motherboard(), shortcuts.motherboard());
        let parts = differing(&a.state_parts_without_pixels(), &b.state_parts_without_pixels());
        assert!(parts.is_empty(), "{name}, {at:.3} s: another program, the state differs in {parts:?}");
        let frame = matches!(expected, Progress::Frame);
        if frame {
            shown.frames += 1;
            assert!(a.ram_banks() == b.ram_banks(), "{name}, {at:.3} s: the RAM");
            if reference.last_frame() != shortcuts.last_frame() {
                shown.other_pictures.push(at);
            }
        }
        // (what was heard during the frame, to the bit)
        let sound = if frame { reference.motherboard_mut().take_audio_samples() } else { Vec::new() };
        if frame {
            assert!(sound == shortcuts.motherboard_mut().take_audio_samples(), "{name}, {at:.3} s: the sound");
            shown.heard |= sound.windows(3).any(|samples| samples[0] != samples[2]);
        }
        if let Some(automatic) = &mut automatic {
            let got = automatic.advance(CHUNK).expect("the machine at the auto precision runs");
            assert_eq!(std::mem::discriminant(&expected), std::mem::discriminant(&got), "{name}, {at:.3} s");
            swept_alike(&format!("{name}, {at:.3} s: auto"), &swept, &monitor_lines(automatic));
            let (a, c) = (reference.motherboard(), automatic.motherboard());
            let parts = differing(&a.state_parts_without_pixels(), &c.state_parts_without_pixels());
            assert!(parts.is_empty(), "{name}, {at:.3} s: auto is not the ticks' machine in {parts:?}");
            if frame {
                assert!(sound == automatic.motherboard_mut().take_audio_samples(), "{name}, {at:.3} s: auto's sound");
                assert!(
                    reference.last_frame() == automatic.last_frame(),
                    "{name}, {at:.3} s (frame {}): auto does not show the picture of the ticks",
                    shown.frames,
                );
            }
        }
        if matches!(expected, Progress::Done(_)) {
            break;
        }
    }
    assert!(lines > 0, "{name}: no line of the monitor was compared");
    let board = shortcuts.motherboard();
    let share = board.quarters_run() as f64 / board.t_state_counter().value() as f64;
    assert!(share > 0.99, "{name}: {share} of the T-states took the short cuts");
    if let Some(automatic) = &automatic {
        assert!(automatic.motherboard().quarters_run() > 0, "{name}: auto is on the ticks");
    }
    assert_eq!(reference.motherboard().quarters_run(), 0, "{name}: the reference is on the ticks");
    let last = shortcuts.last_frame().expect("a picture");
    shown.colours = last.pixels().collect::<std::collections::HashSet<_>>().len();
    Some(shown)
}

/// The script at the precision of a NOP: the same program, the picture of the ticks in every
/// frame, and something on the screen at the end (at least `colours` colours, where the
/// firmware's screen has two and a cracker's menu three).
fn shown_alike(script: Script, colours: usize) {
    let Some(shown) = side_by_side(script, false) else {
        return;
    };
    let name = script.name;
    assert!(
        shown.other_pictures.is_empty(),
        "{name}: {} frames of {} are not the picture of the ticks, the first at {:.2} s",
        shown.other_pictures.len(),
        shown.frames,
        shown.other_pictures[0],
    );
    assert!(shown.colours >= colours, "{name}: {} colours on the screen at the end", shown.colours);
}

/// A program of a CPC+, which must be heard: [`shown_alike_by_auto`].
fn plus_shown_alike_by_auto(script: Script) {
    if let Some(shown) = shown_alike_by_auto(script) {
        assert!(shown.heard, "{}: nothing was heard", script.name);
    }
}

/// The script at the precision of a NOP (the same program) and at the auto precision: the
/// machine of the ticks and their picture. The precision of a NOP is known not to show it
/// whole (how many frames is printed): the day it does, the script belongs to
/// [`shown_alike`].
fn shown_alike_by_auto(script: Script) -> Option<Shown> {
    let shown = side_by_side(script, true)?;
    eprintln!(
        "{}: at the precision of a NOP, {} frames of {} are not the picture of the ticks",
        script.name,
        shown.other_pictures.len(),
        shown.frames,
    );
    Some(shown)
}

const fn game(name: &'static str, dir: &'static str, media: &'static str) -> Script {
    Script { dir, name, media }
}

const fn demo(name: &'static str, dir: &'static str, media: &'static str) -> Script {
    Script { dir, name, media }
}

// ---- the games: with the suite ----

#[test]
fn arkanoid_is_played_alike() {
    shown_alike(game("arkanoid", "validation/games/arkanoid", "arkanoid.dsk"), 8);
}

/// Its loader hides the screen with an R6 of 0 while it draws: a CRTC 0 still shows half of
/// the frame's first line (see `a_dispen_that_moves_inside_a_character_...` in `precision.rs`).
#[test]
fn bomb_jack_is_played_alike() {
    shown_alike(game("bombjack", "validation/games/bombjack", "bombjack.dsk"), 8);
}

#[test]
fn bubble_bobble_is_played_alike() {
    shown_alike(game("bubbbobb", "validation/games/bubbbobb", "bubbbobb.dsk"), 4);
}

/// Its loader hides the screen as Bomb Jack's does.
#[test]
fn gryzor_is_played_alike() {
    shown_alike(game("gryzor", "validation/games/gryzor", "gryzor.dsk"), 8);
}

// ---- the demos the precision of a NOP shows whole ----

/// A test per demo of `validation/demos` shown at the precision of a NOP as on the ticks.
macro_rules! demos_shown_alike {
    ($($(#[$note:meta])* $test:ident: $name:literal in $dir:literal from $media:literal;)*) => {$(
        $(#[$note])*
        #[test]
        #[ignore = "slow: a whole demo at two precisions"]
        fn $test() {
            shown_alike(demo($name, concat!("validation/demos/", $dir), $media), 2);
        }
    )*};
}

demos_shown_alike! {
    amazing_is_shown_alike: "amazing" in "amazing" from "amazing.dsk";
    amazing_s_log_is_shown_alike: "log" in "amazing" from "amazing.dsk";
    batman_forever_is_shown_alike_from_its_side_a: "batman_3" in "batman" from "batman_forever.zip";
    batman_forever_is_shown_alike_from_its_side_b: "batman_35" in "batman" from "batman_forever.zip";
    borderline_is_shown_alike: "borderline" in "borderline" from "borderline.dsk";
    breaking_baud_is_shown_alike: "breakingbaud" in "breakingbaud" from "Breaking_Baud.cdt";
    /// Lines of 24 characters whose HSYNC ends in the display, and a mode written on every
    /// line: the mode is taken in the middle of a displayed byte (`Ga::shortcut_mode_taken`).
    camembert_meeting_4_is_shown_alike: "camenbert4" in "camenbert4" from "camenbert4.dsk";
    checkmate_is_shown_alike: "checkmate" in "checkmate" from "checkmate.dsk";
    /// A demo of a CPC+, with no sound: a split its author calls broken.
    delirium_tremens_is_shown_alike: "delirium_tremens" in "delirium_tremens" from "delirium_tremens.dsk";
    dream_end_is_shown_alike: "dreamend" in "dreamend" from "dreamend.dsk";
    /// Two modes on a line: an HSYNC in the middle of the display takes the second one.
    dsc_4_is_shown_alike: "dsc4" in "dsc4" from "dsc4.dsk";
    dtc_is_shown_alike: "dtc" in "dtc" from "dtc.dsk";
    foursome_is_shown_alike: "foursome" in "foursome" from "foursome.dsk";
    from_scratch_is_shown_alike: "fromscratch" in "fromscratch" from "fromscratch.dsk";
    ghost_nop_is_shown_alike: "ghostnop" in "ghostnop" from "ghostnop.dsk";
    madness_is_shown_alike: "madness" in "madness" from "madness.dsk";
    midline_process_is_shown_alike: "midline" in "midline" from "midline_process.zip";
    /// An ink written by an OUTI right after its pen is selected (the colour's two flip-flops,
    /// see `ga40010::COLOUR_FLIP_FLOP_TICKS`).
    onescreen_colonies_0_is_shown_alike: "oc0" in "oc0" from "oc0.dsk";
    /// A 40007's ones shifted in behind a byte whose mode changes (`Characters::decoded_again`).
    onescreen_colonies_1_is_shown_alike: "oc1" in "oc1" from "oc1.dsk";
    onescreen_colonies_2_is_shown_alike_on_a_crtc_0: "oc2" in "oc2" from "oc2.dsk";
    onescreen_colonies_2_is_shown_alike_on_a_crtc_1: "oc2_crtc1" in "oc2" from "oc2.dsk";
    onescreen_colonies_3_is_shown_alike: "oc3" in "oc3" from "oc3.dsk";
    onescreen_colonies_4_is_shown_alike: "oc4" in "oc4" from "oc4.dsk";
    /// Four parts, the machine reset before each: a chip just powered shows its border after
    /// the same ticks at both precisions.
    overflow_preview_is_shown_alike: "ovfprev" in "ovfprev" from "ovfprev.dsk";
    rhino_is_shown_alike: "rhino" in "rhino" from "../../rhino_mdr.dsk";
    skoh_is_shown_alike: "skoh" in "skoh" from "skoh.dsk";
    sp97_is_shown_alike: "sp97" in "sp97" from "sp97.dsk";
    still_one_is_shown_alike: "stillone" in "stillone" from "stillone.dsk";
    still_rising_is_shown_alike: "stillrising" in "stillrising" from "stillrising.dsk";
    still_scrolling_is_shown_alike: "stillscrolling" in "stillscrolling" from "stillscrolling.dsk";
    sugarlumps_is_shown_alike: "sugarlumps" in "sugarlumps" from "Sugarlumps.dsk";
    wake_up_is_shown_alike: "wcw" in "wcw" from "wcw.dsk";
}

// ---- the screens of Shaker that need the ticks: the auto precision ----

/// A test per script of `validation/precision`: the two tests of Shaker with a screen the
/// precision of a NOP does not show whole, on each CRTC where one is.
macro_rules! shaker_shown_alike_by_auto {
    ($($(#[$note:meta])* $test:ident: $name:literal;)*) => {$(
        $(#[$note])*
        #[test]
        fn $test() {
            let script = demo($name, "validation/precision", "../Shaker_CSL/shaker27.dsk");
            if let Some(shown) = shown_alike_by_auto(script) {
                assert!(!shown.other_pictures.is_empty(), "nop shows it whole: say so in the README");
            }
        }
    )*};
}

shaker_shown_alike_by_auto! {
    shaker_ar_is_shown_alike_by_auto_on_a_crtc_0: "ar_crtc0";
    #[ignore = "slow"]
    shaker_ar_is_shown_alike_by_auto_on_a_crtc_1: "ar_crtc1";
    #[ignore = "slow"]
    shaker_ar_is_shown_alike_by_auto_on_a_crtc_2: "ar_crtc2";
    #[ignore = "slow"]
    shaker_ar_is_shown_alike_by_auto_on_a_crtc_3: "ar_crtc3";
    #[ignore = "slow"]
    shaker_ar_is_shown_alike_by_auto_on_a_crtc_4: "ar_crtc4";
    #[ignore = "slow"]
    shaker_bi_is_shown_alike_by_auto_on_a_crtc_0: "bi_crtc0";
    #[ignore = "slow"]
    shaker_bi_is_shown_alike_by_auto_on_a_crtc_1: "bi_crtc1";
    #[ignore = "slow"]
    shaker_bi_is_shown_alike_by_auto_on_a_crtc_2: "bi_crtc2";
    #[ignore = "slow"]
    shaker_bi_is_shown_alike_by_auto_on_a_crtc_3: "bi_crtc3";
    #[ignore = "slow"]
    shaker_bi_is_shown_alike_by_auto_on_a_crtc_4: "bi_crtc4";
}

// ---- the demos that need the ticks: the auto precision ----

/// A test per demo the precision of a NOP does not show whole: the auto precision must.
macro_rules! demos_shown_alike_by_auto {
    ($($(#[$note:meta])* $test:ident: $name:literal in $dir:literal from $media:literal;)*) => {$(
        $(#[$note])*
        #[test]
        #[ignore = "slow: a whole demo at three precisions"]
        fn $test() {
            shown_alike_by_auto(demo($name, concat!("validation/demos/", $dir), $media));
        }
    )*};
}

demos_shown_alike_by_auto! {
    /// A pixel on a few lines of two of its parts, where the chip is between two shift rates
    /// after a mode taken inside the display (992 frames of 6642).
    hbl_is_shown_alike_by_auto: "hbl" in "hbl" from "hbl.dsk";
    /// A column of one pixel on a few lines of its last part (988 frames of 7922).
    scroll_factory_is_shown_alike_by_auto: "scrollfactory" in "scrollfactory" from "scrollf.dsk";
}

// ---- the programs of a CPC+: the auto precision ----

/// A test per program of a CPC+ (its cartridge, or a disc that uses its ASIC): its sprites, its
/// soft scroll, its split, its palette and its DMA, by the short cuts.
macro_rules! plus_programs {
    ($($(#[$note:meta])* $test:ident: $name:literal in $dir:literal from $media:literal;)*) => {$(
        $(#[$note])*
        #[test]
        #[ignore = "slow: a whole program at three precisions"]
        fn $test() {
            plus_shown_alike_by_auto(demo($name, concat!("validation/", $dir), $media));
        }
    )*};
}

plus_programs! {
    barbar_is_shown_alike_by_auto: "barbar" in "demos/barbar" from "barbar.dsk";
    the_crtc_3_demo_is_shown_alike_by_auto: "crtc3" in "demos/crtc3" from "crtc3.cpr";
    eerie_forest_is_shown_alike_by_auto:
        "eerie" in "demos/eerie" from "../eerie_forest_logon_system_2017_.zip";
    prehistorik_2_is_shown_alike_by_auto: "prehistorik2_plus" in "games"
        from "Prehistorik II (UK,F,G) (1993) [CPC CPC+] [Original].dsk";
    /// The soft scroll written inside the lines.
    rewired_is_shown_alike_by_auto: "rewired" in "demos/rewired" from "RE-WIRED.zip";
    sappy_is_shown_alike_by_auto: "sappy" in "demos/sappy" from "sappy.zip";
    /// Twelve minutes of sprites, splits, soft scrolls and samples through the DMA.
    desert_dream_is_shown_alike_by_auto: "desert_dream" in "demos/desert_dream" from "desert-dream.xpr";
    /// A split on every line, among others.
    hardwired_is_shown_alike_by_auto: "hardwired" in "demos/hardwired" from "hardwired.xpr";
    /// Its music streamed by the three DMA channels, a value a line.
    tactical_transmissions_is_shown_alike_by_auto:
        "tactical_transmissions" in "demos/tactical_transmissions" from "tactical_tracker.xpr";
    sonic_is_shown_alike_by_auto: "sonic" in "games/sonic"
        from "Sonic the Hedgehog (UK) (64K) (2025) [Original].cpr";
    /// The rings lost on the spikes: sprites used several times in a frame.
    sonic_s_rings_are_shown_alike_by_auto: "rings" in "games/sonic"
        from "Sonic the Hedgehog (UK) (64K) (2025) [Original].cpr";
}
