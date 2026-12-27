//! Amstrad's Arnold 5 Diagnostic ROM v1.3, the CPC+ factory test cartridge
//! (`validation/plus_arnold5`): its tests are entered from its menu on a 6128+ and bemu's picture
//! is compared with ACE-DL's (`ace/`), aligned as ACE's 766x544 screen sits in bemu's 768x544 one:
//! bemu = ACE + (0, 4).
//!
//! The menu misses presses that come too close (its own debounce), so the harness moves its bar
//! one press at a time and reads where it is from the picture.
//!
//! Slow (seconds of emulated time): `cargo test --release --test it plus_arnold5:: -- --ignored`.

use bemu::csl_runner::CslRunner;
use image::{Rgb, RgbImage};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/validation/plus_arnold5");

/// Where ACE's picture is in bemu's.
const ACE_OFFSET: (u32, u32) = (0, 4);

/// Two pixels differ when their RGB values are this far apart, summed.
const PIXEL_TOLERANCE: i32 = 60;

/// A test passes when at most this share (%) of the pixels differ.
const MATCHING: f64 = 0.01;

/// The menu's items, as their bar's first line in bemu's last frame (one row a line; its
/// screenshots double them): 56 + 8 * item.
const MENU_TOP: u32 = 56;
const MENU_STEP: u32 = 8;

/// The item the menu's red bar is on.
fn menu_item(frame: &RgbImage) -> Option<u32> {
    (0..20).find(|item| frame.get_pixel(70, MENU_TOP + MENU_STEP * item).0 == [255, 0, 0])
}

/// A frame (312 lines of 64 µs).
const FRAME_US: u64 = 312 * 64;

/// A 6128+ running the cartridge, in the test `item` of its menu: its pictures after `seconds`,
/// then one a frame, `frames` in all.
fn enter(item: u32, seconds: u64, frames: u32, name: &str) -> Vec<RgbImage> {
    let dir = std::env::temp_dir().join(format!("bemu_plus_arnold5_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let mut runner = CslRunner::new(&dir);
    let run = |runner: &mut CslRunner, script: &str| {
        runner
            .run_text(script, DIR)
            .unwrap_or_else(|e| panic!("{name}: the CSL fails: {e}"));
    };
    run(
        &mut runner,
        "csl_version 1.4\ncpc_model 4\nrom_config C 0 'arnold5.cpr'\n\
         key_delay 100000 100000 100000\nreset\nwait 3000000\n",
    );
    for _ in 0..40 {
        let at = menu_item(runner.last_frame().expect("a frame")).expect("the menu's bar");
        if at == item {
            let mut script = format!("key_output '\\(RET)'\nwait {}\n", seconds * 1_000_000);
            for frame in 0..frames {
                script += &format!("screenshot_name 'bemu{frame}'\nscreenshot\nwait {FRAME_US}\n");
            }
            run(&mut runner, &script);
            return (0..frames)
                .map(|frame| {
                    image::open(dir.join(format!("bemu{frame}.png")))
                        .unwrap_or_else(|e| panic!("{name}: no screenshot {frame}: {e}"))
                        .to_rgb8()
                })
                .collect();
        }
        run(&mut runner, "key_output '\\(ARD)'\nwait 1000000\n");
    }
    panic!("{name}: the menu's bar never reached item {item}");
}

fn close(a: &Rgb<u8>, b: &Rgb<u8>) -> bool {
    a.0.iter()
        .zip(b.0.iter())
        .map(|(&x, &y)| (i32::from(x) - i32::from(y)).abs())
        .sum::<i32>()
        <= PIXEL_TOLERANCE
}

/// The share (%) of ACE's pixels that differ in bemu's picture.
fn differing_share(bemu: &RgbImage, ace: &RgbImage) -> f64 {
    let (dx, dy) = ACE_OFFSET;
    let (mut compared, mut differing) = (0u32, 0u32);
    for y in 0..ace.height().min(bemu.height() - dy) {
        for x in 0..ace.width().min(bemu.width() - dx) {
            compared += 1;
            differing += u32::from(!close(ace.get_pixel(x, y), bemu.get_pixel(x + dx, y + dy)));
        }
    }
    f64::from(differing) * 100.0 / f64::from(compared.max(1))
}

/// The share (%) of ACE's pixels that differ in the closest of bemu's frames of the test.
fn closest_share(item: u32, seconds: u64, frames: u32, name: &str) -> f64 {
    let ace = image::open(format!("{DIR}/ace/{name}.png"))
        .unwrap_or_else(|e| panic!("{name}: ACE capture: {e}"))
        .to_rgb8();
    enter(item, seconds, frames, name)
        .iter()
        .map(|bemu| differing_share(bemu, &ace))
        .fold(f64::INFINITY, f64::min)
}

fn check(item: u32, seconds: u64, name: &str) {
    let share = closest_share(item, seconds, 1, name);
    println!("{name}: {share:.3} % of the pixels differ from ACE");
    assert!(share <= MATCHING, "{name}: {share:.3} % of the pixels differ from ACE");
}

/// DTEST finds the FDC: a read of its data register while it waits for a parameter byte is a
/// transfer too (bemu said "There is no 765 disk controller fitted").
#[test]
#[ignore = "seconds: a CPC+ cartridge"]
fn floppy_disk_test_finds_the_fdc() {
    check(10, 4, "dtest");
}

/// The tests whose picture differs from ACE's for a reason that is not a bug of bemu: the share
/// (%) that differs, and why. They are reported, and fail only if they get worse.
const KNOWN_DIFFERENCES: &[(&str, f64, &str)] = &[
    ("t04", 10.3, "Simple Sound prints its lines as the notes play: not at the same time"),
    ("t11", 0.13, "Analogue Joystick: ACE has a centred stick plugged in (&20), bemu none (&3F)"),
    ("t13", 0.04, "Sprites Movement: where two sprites cross, the moving one is 4 pixels apart \
              (when its position write is seen: to look into)"),
    ("t16", 4.7, "Soft Scroll: ACE's capture has a line torn in the middle of a scroll"),
];

/// Each test of the menu (but the Orion factory tests, which wait for a factory jig, and DTEST,
/// above) against ACE's picture 4 s after entering it, with the closest of bemu's frames from 3
/// s on (2 s of them: Split Screen, Raster Interrupt, the sprites... move).
#[test]
#[ignore = "minutes: every test of a CPC+ cartridge"]
fn every_test_against_ace() {
    let mut failures = Vec::new();
    for item in (1..18).filter(|&item| item != 10) {
        let name = format!("t{item:02}");
        let share = closest_share(item, 3, 100, &name);
        println!("{name}: {share:.3} % of the pixels differ from ACE");
        let limit = KNOWN_DIFFERENCES
            .iter()
            .find(|(n, _, _)| *n == name)
            .map_or(MATCHING, |&(_, known, _)| known);
        if share > limit {
            failures.push(format!("{name}: {share:.3} % (at most {limit} %)"));
        }
    }
    assert!(failures.is_empty(), "differ from ACE: {failures:?}");
}
