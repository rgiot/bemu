//! Programs played from their disc by a CSL script on machines side by side: one on the Gate
//! Array's ticks (`Precision::Ga`, the reference), one at the precision of a NOP
//! (`Precision::Nop`, the short cuts), and for some one at `Precision::Auto`.
//!
//! At the precision of a NOP every program must run as on the ticks: the same state every
//! millisecond, but for what only the Gate Array's pixels read, and the same RAM. Then:
//!
//! - the programs of [`shown_alike`] must also show, strictly, the picture of the ticks in
//!   every frame. Four games (`validation/games/<game>/<game>.csl`: the cracker's questions
//!   answered, the game loaded, a game started and its keys pressed) and the demos of
//!   `validation/demos` that the precision of a NOP shows whole. A frame that differs is a bug
//!   of the short cuts, never a detail given up;
//! - the demos of [`shown_alike_by_auto`] need the Gate Array's pixel clock for a pixel or
//!   two of some lines (see each): the precision of a NOP may show them otherwise, the auto
//!   precision must show them as the ticks do.
//!
//! The games are run with the suite (some six minutes). A demo's script lasts from one to ten
//! minutes of a CPC, at two or three precisions: they are run on purpose,
//!
//! ```text
//! cargo test --release --test precision_scripts -- --ignored
//! ```
//!
//! `cargo run --release --example shadow -- validation/games/gryzor/gryzor.csl --shots dir`
//! runs one comparison, saves the frames that differ, and with `--explain` says which
//! instructions of the first one show another colour.

use bemu::csl_runner::{CslRunner, Progress};
use bemu::motherboard::{MotherboardBuilder, Precision};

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
}

/// The state's parts that differ between two machines.
fn differing(a: &[(&'static str, Vec<u8>)], b: &[(&'static str, Vec<u8>)]) -> Vec<&'static str> {
    a.iter().zip(b).filter(|(a, b)| a != b).map(|((part, _), _)| *part).collect()
}

/// The script played to its end on the ticks and at the precision of a NOP: the same program
/// all along (panics otherwise), and what the pictures were. With `auto`, a third machine at
/// the auto precision, which must show what the ticks show: their program every millisecond
/// (their whole state where it is on the ticks), their picture in every frame. `None` without
/// the disc.
fn side_by_side(script: Script, auto: bool) -> Option<Shown> {
    let name = script.name;
    let mut reference = started(script, Precision::Ga)?;
    let mut shortcuts = started(script, Precision::Nop)?;
    let mut automatic = if auto { Some(started(script, Precision::Auto)?) } else { None };
    let mut shown = Shown { frames: 0, other_pictures: Vec::new(), colours: 0 };
    loop {
        // (the script builds its machine: the precision is the host's)
        reference.motherboard_mut().set_precision(Precision::Ga);
        shortcuts.motherboard_mut().set_precision(Precision::Nop);
        let expected = reference.advance(CHUNK).expect("the reference runs");
        let got = shortcuts.advance(CHUNK).expect("the machine of the short cuts runs");
        let at = reference.elapsed_us() as f64 / 1e6;
        assert_eq!(
            std::mem::discriminant(&expected),
            std::mem::discriminant(&got),
            "{name}, {at:.3} s: the two scripts stop on the same thing"
        );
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
        if let Some(automatic) = &mut automatic {
            automatic.motherboard_mut().set_precision(Precision::Auto);
            let got = automatic.advance(CHUNK).expect("the machine at the auto precision runs");
            assert_eq!(std::mem::discriminant(&expected), std::mem::discriminant(&got), "{name}, {at:.3} s");
            // (on the ticks, a CPC+: their whole machine; with the short cuts, their program)
            let c = automatic.motherboard();
            let parts = if c.quarters_run() == 0 {
                differing(&a.state_parts(), &c.state_parts())
            } else {
                differing(&a.state_parts_without_pixels(), &c.state_parts_without_pixels())
            };
            assert!(parts.is_empty(), "{name}, {at:.3} s: auto is not the ticks' machine in {parts:?}");
            if frame {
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
    let board = shortcuts.motherboard();
    let share = board.quarters_run() as f64 / board.t_state_counter().value() as f64;
    assert!(share > 0.99, "{name}: {share} of the T-states took the short cuts");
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

/// The script at the precision of a NOP (the same program) and at the auto precision: the
/// machine of the ticks and their picture. The precision of a NOP is known not to show it
/// whole (how many frames is printed): the day it does, the script belongs to
/// [`shown_alike`].
fn shown_alike_by_auto(script: Script) {
    let Some(shown) = side_by_side(script, true) else {
        return;
    };
    eprintln!(
        "{}: at the precision of a NOP, {} frames of {} are not the picture of the ticks",
        script.name,
        shown.other_pictures.len(),
        shown.frames,
    );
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
    /// Lines of 24 characters whose HSYNC ends in the display, and a mode written on every
    /// line: the mode is taken in the middle of a displayed byte (`Ga::shortcut_mode_taken`).
    camembert_meeting_4_is_shown_alike: "camenbert4" in "camenbert4" from "camenbert4.dsk";
    checkmate_is_shown_alike: "checkmate" in "checkmate" from "checkmate.dsk";
    /// A CPC+: its ASIC is given the pens a character at a time (soft scroll, sprites, split).
    the_crtc_3_demo_is_shown_alike: "crtc3" in "crtc3" from "crtc3.cpr";
    dream_end_is_shown_alike: "dreamend" in "dreamend" from "dreamend.dsk";
    /// Two modes on a line: an HSYNC in the middle of the display takes the second one.
    dsc_4_is_shown_alike: "dsc4" in "dsc4" from "dsc4.dsk";
    dtc_is_shown_alike: "dtc" in "dtc" from "dtc.dsk";
    foursome_is_shown_alike: "foursome" in "foursome" from "foursome.dsk";
    from_scratch_is_shown_alike: "fromscratch" in "fromscratch" from "fromscratch.dsk";
    ghost_nop_is_shown_alike: "ghostnop" in "ghostnop" from "ghostnop.dsk";
    madness_is_shown_alike: "madness" in "madness" from "madness.dsk";
    midline_process_is_shown_alike: "midline" in "midline" from "midline.dsk";
    onescreen_colonies_2_is_shown_alike_on_a_crtc_0: "oc2" in "oc2" from "oc2.dsk";
    onescreen_colonies_4_is_shown_alike: "oc4" in "oc4" from "oc4.dsk";
    /// Four parts, the machine reset before each: a chip just powered shows its border after
    /// the same ticks at both precisions.
    overflow_preview_is_shown_alike: "ovfprev" in "ovfprev" from "ovfprev.dsk";
    rhino_is_shown_alike: "rhino" in "rhino" from "rhino.dsk";
    skoh_is_shown_alike: "skoh" in "skoh" from "skoh.dsk";
    sp97_is_shown_alike: "sp97" in "sp97" from "sp97.dsk";
    still_one_is_shown_alike: "stillone" in "stillone" from "stillone.dsk";
    still_rising_is_shown_alike: "stillrising" in "stillrising" from "stillrising.dsk";
    still_scrolling_is_shown_alike: "stillscrolling" in "stillscrolling" from "stillscrolling.dsk";
    wake_up_is_shown_alike: "wcw" in "wcw" from "wcw.dsk";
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
    /// A column of one pixel on a few lines of two of its parts (992 frames of 6642).
    hbl_is_shown_alike_by_auto: "hbl" in "hbl" from "hbl.dsk";
    /// An ink written by an OUTI right after its pen is selected, seen a pixel of mode 1
    /// late on one line (2790 frames of 3401).
    onescreen_colonies_0_is_shown_alike_by_auto: "oc0" in "oc0" from "oc0.dsk";
    /// Two pixels on one line, then four on eight (1258 frames of 3415).
    onescreen_colonies_1_is_shown_alike_by_auto: "oc1" in "oc1" from "oc1.dsk";
    /// Columns of one pixel on 69 lines, on a CRTC 1 (2531 frames of 3401).
    onescreen_colonies_2_is_shown_alike_by_auto_on_a_crtc_1: "oc2_crtc1" in "oc2" from "oc2.dsk";
    /// Two pixels on a few lines (1455 frames of 3396).
    onescreen_colonies_3_is_shown_alike_by_auto: "oc3" in "oc3" from "oc3.dsk";
    /// A column of one pixel on a few lines of its last part (988 frames of 7922).
    scroll_factory_is_shown_alike_by_auto: "scrollfactory" in "scrollfactory" from "scrollfactory.dsk";
}
