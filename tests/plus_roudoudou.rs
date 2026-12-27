//! Roudoudou's CPC+ cartridge tests (`validation/plus_roudoudou`, see its README): each cartridge
//! runs on a 6128+ and bemu's picture is compared with ACE-DL's, which agrees with the real
//! photos of these tests.
//!
//! Two ACE captures, taken a few seconds apart, are kept for each test: only the pixels where they
//! agree are compared (the rest is animated), out of the areas `IGNORED` lists; for the tests
//! that `ANIMATED` lists, all of each capture, with the closest of bemu's frames. The pictures are
//! aligned as ACE's 766x544 screen sits in bemu's 768x544 one: bemu = ACE + (0, 4) (it was
//! (1, 4) before the Plus gave its pixels a tick sooner).
//!
//! The tests are slow (seconds of emulated time each): they are ignored by default, run them with
//! `cargo test --release --test it plus_roudoudou:: -- --ignored --nocapture`. A test passes when at
//! most `MATCHING` % of the compared pixels differ; the ones bemu does not pass yet are listed in
//! `KNOWN_DIFFERENCES` with how far they are, and fail only if they get worse. One that gets
//! better is reported, to tighten its entry. Each run leaves bemu's picture and a map of the
//! differing pixels (red) in the temporary directory it prints.

use bemu::csl_runner::CslRunner;
use image::{Rgb, RgbImage};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/validation/plus_roudoudou");

/// Where ACE's picture is in bemu's.
const ACE_OFFSET: (u32, u32) = (0, 4);

/// Two pixels differ when their RGB values are this far apart, summed.
const PIXEL_TOLERANCE: i32 = 60;

/// A test passes when at most this share (%) of the compared pixels differ (they all match ACE to
/// the pixel).
const MATCHING: f64 = 0.01;

/// The tests bemu does not pass yet: the share (%) of the compared pixels that differ from ACE
/// now, and what differs.
const KNOWN_DIFFERENCES: &[(&str, f64, &str)] = &[];

/// Areas left out of the comparison, in ACE's picture (x0, y0, x1, y1, excluded): the registers
/// atboot prints from SP to the secondary HL are what the machine held before its reset (the
/// photo's, SP=BFFE IY=A67C DE=C087..., are a soft reset's, ACE's its own choice); its IR
/// (I=0, R=3 at the first LD A,R) is compared. stress never writes the border's palette entry
/// (&6420): what the ASIC's palette RAM holds at power on, ACE's green.
const IGNORED: &[(&str, [u32; 4])] = &[
    ("atboot", [40, 108, 160, 298]),
    ("stress", [0, 0, 15, 544]),
    ("stress", [0, 540, 766, 544]),
];

/// How long each cartridge runs before bemu's picture is taken (its picture no longer changes
/// then, but for the animated parts).
const SECONDS: u64 = 10;

/// The tests whose whole picture is animated, and in how many frames the animation comes back:
/// each ACE capture is compared, every pixel of it, with the bemu frame of that period closest
/// to it (sprites: its rows of sprites moved during the line are drawn again every 256 frames,
/// and bemu has frames that match each ACE capture to the pixel there).
const ANIMATED: &[(&str, u32)] = &[("sprites", 256)];

/// A frame (312 lines of 64 µs).
const FRAME_US: u64 = 312 * 64;

/// bemu's pictures of `name.cpr` on a 6128+: after `SECONDS` seconds, then `frames - 1` more,
/// one per frame.
fn bemu_pictures(name: &str, frames: u32) -> Vec<RgbImage> {
    let dir = std::env::temp_dir().join(format!("bemu_plus_roudoudou_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let mut runner = CslRunner::new(&dir);
    let mut script = format!(
        "csl_version 1.4\ncpc_model 4\nrom_config C 0 '{DIR}/{name}.cpr'\nreset\n\
         wait {}\n",
        SECONDS * 1_000_000
    );
    for frame in 0..frames {
        script += &format!("screenshot_name 'bemu{frame}'\nscreenshot\nwait {FRAME_US}\n");
    }
    runner
        .run_text(&script, std::env::current_dir().unwrap())
        .unwrap_or_else(|e| panic!("{name}: the CSL fails: {e}"));
    (0..frames)
        .map(|frame| {
            image::open(dir.join(format!("bemu{frame}.png")))
                .unwrap_or_else(|e| panic!("{name}: no screenshot {frame}: {e}"))
                .to_rgb8()
        })
        .collect()
}

fn close(a: &Rgb<u8>, b: &Rgb<u8>) -> bool {
    a.0.iter()
        .zip(b.0.iter())
        .map(|(&x, &y)| (i32::from(x) - i32::from(y)).abs())
        .sum::<i32>()
        <= PIXEL_TOLERANCE
}

/// The share (%) of the pixels, where ACE's two captures agree, that differ in bemu's picture,
/// and the map of them (bemu's picture, the differing pixels in red).
fn compare(
    bemu: &RgbImage,
    ace: &RgbImage,
    ace_later: &RgbImage,
    ignored: &[[u32; 4]],
) -> (f64, RgbImage) {
    let (dx, dy) = ACE_OFFSET;
    let mut map = bemu.clone();
    let (mut compared, mut differing) = (0u32, 0u32);
    for y in 0..ace.height().min(bemu.height().saturating_sub(dy)) {
        for x in 0..ace.width().min(bemu.width().saturating_sub(dx)) {
            let reference = ace.get_pixel(x, y);
            if ignored
                .iter()
                .any(|&[x0, y0, x1, y1]| (x0..x1).contains(&x) && (y0..y1).contains(&y))
                || !close(reference, ace_later.get_pixel(x, y))
            {
                continue;
            }
            compared += 1;
            if !close(reference, bemu.get_pixel(x + dx, y + dy)) {
                differing += 1;
                map.put_pixel(x + dx, y + dy, Rgb([255, 0, 0]));
            }
        }
    }
    (f64::from(differing) * 100.0 / f64::from(compared.max(1)), map)
}

fn check(name: &str) {
    let ace = |n: u32| {
        image::open(format!("{DIR}/ace/{name}_{n}.png"))
            .unwrap_or_else(|e| panic!("{name}: ACE capture {n}: {e}"))
            .to_rgb8()
    };
    let ignored: Vec<[u32; 4]> = IGNORED
        .iter()
        .filter(|(n, _)| *n == name)
        .map(|&(_, area)| area)
        .collect();
    let (share, map) = match ANIMATED.iter().find(|(n, _)| *n == name) {
        None => compare(&bemu_pictures(name, 1)[0], &ace(1), &ace(2), &ignored),
        Some(&(_, period)) => {
            let frames = bemu_pictures(name, period);
            // the worse of the two captures, each with its closest frame
            [ace(1), ace(2)]
                .iter()
                .map(|ace| {
                    frames
                        .iter()
                        .map(|frame| compare(frame, ace, ace, &ignored))
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .unwrap()
                })
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap()
        }
    };
    let out = std::env::temp_dir().join(format!("bemu_plus_roudoudou_{name}"));
    map.save(out.join("differing.png")).unwrap();
    println!("{name}: {share:.3} % of the pixels differ from ACE (pictures in {})", out.display());

    match KNOWN_DIFFERENCES.iter().find(|(n, _, _)| *n == name) {
        None => assert!(
            share <= MATCHING,
            "{name}: {share:.2} % of the pixels differ from ACE (at most {MATCHING} %)"
        ),
        Some((_, known, what)) => {
            assert!(
                share <= *known,
                "{name}: {share:.2} % of the pixels differ from ACE, worse than the known {known} % \
                 ({what})"
            );
            if share <= MATCHING {
                println!("{name}: now matches ACE: remove it from KNOWN_DIFFERENCES");
            } else if share < known * 0.8 {
                println!("{name}: better than the known {known} %: tighten KNOWN_DIFFERENCES");
            }
        }
    }
}

#[test]
#[ignore]
fn atboot() {
    check("atboot");
}

#[test]
#[ignore]
fn dma() {
    check("dma");
}

#[test]
#[ignore]
fn split() {
    check("split");
}

#[test]
#[ignore]
fn sprites() {
    check("sprites");
}

#[test]
#[ignore]
fn stress() {
    check("stress");
}
