//! Roudoudou's CPC+ cartridge tests (`validation/plus_roudoudou`, see its README): each cartridge
//! runs on a 6128+ and bemu's picture is compared with ACE-DL's, which agrees with the real
//! photos of these tests.
//!
//! Two ACE captures, taken a few seconds apart, are kept for each test: only the pixels where they
//! agree are compared (the rest is animated), out of the areas `IGNORED` lists. The pictures are aligned as ACE's 766x544 screen
//! sits in bemu's 768x544 one: bemu = ACE + (1, 4).
//!
//! The tests are slow (seconds of emulated time each): they are ignored by default, run them with
//! `cargo test --release --test plus_roudoudou -- --ignored --nocapture`. A test passes when at
//! most `MATCHING` % of the compared pixels differ; the ones bemu does not pass yet are listed in
//! `KNOWN_DIFFERENCES` with how far they are, and fail only if they get worse. One that gets
//! better is reported, to tighten its entry. Each run leaves bemu's picture and a map of the
//! differing pixels (red) in the temporary directory it prints.

use bemu::csl_runner::CslRunner;
use image::{Rgb, RgbImage};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/validation/plus_roudoudou");

/// Where ACE's picture is in bemu's.
const ACE_OFFSET: (u32, u32) = (1, 4);

/// Two pixels differ when their RGB values are this far apart, summed.
const PIXEL_TOLERANCE: i32 = 60;

/// A test passes when at most this share (%) of the compared pixels differ (atboot and dma: about
/// 0.1 %, bemu's palette changes landing 2 pixels left of ACE's).
const MATCHING: f64 = 0.2;

/// The tests bemu does not pass yet: the share (%) of the compared pixels that differ from ACE
/// now, and what differs.
const KNOWN_DIFFERENCES: &[(&str, f64, &str)] = &[
    ("split", 0.4, "4 segments where the blue split line changes colour"),
    (
        "sprites",
        0.75,
        "the red sprite moved during the line: bemu's X writes land a T-state later than ACE's",
    ),
    ("stress", 3.3, "the green left edge, the top sprites, lines in the yellow blocks"),
];

/// Areas left out of the comparison, in ACE's picture (x0, y0, x1, y1, excluded): the registers
/// atboot prints from SP to the secondary HL are what the machine held before its reset (the
/// photo's, SP=BFFE IY=A67C DE=C087..., are a soft reset's, ACE's its own choice); its IR
/// (I=0, R=3 at the first LD A,R) is compared.
const IGNORED: &[(&str, [u32; 4])] = &[("atboot", [40, 108, 160, 298])];

/// How long each cartridge runs before bemu's picture is taken (its picture no longer changes
/// then, but for the animated parts).
const SECONDS: u64 = 10;

/// bemu's picture of `name.cpr` after `SECONDS` seconds on a 6128+.
fn bemu_picture(name: &str) -> RgbImage {
    let dir = std::env::temp_dir().join(format!("bemu_plus_roudoudou_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let mut runner = CslRunner::new(&dir);
    let script = format!(
        "csl_version 1.4\ncpc_model 4\nrom_config C 0 '{DIR}/{name}.cpr'\nreset\n\
         wait {}\nscreenshot_name 'bemu'\nscreenshot\n",
        SECONDS * 1_000_000
    );
    runner
        .run_text(&script, std::env::current_dir().unwrap())
        .unwrap_or_else(|e| panic!("{name}: the CSL fails: {e}"));
    image::open(dir.join("bemu.png"))
        .unwrap_or_else(|e| panic!("{name}: no screenshot: {e}"))
        .to_rgb8()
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
    let bemu = bemu_picture(name);
    let ignored: Vec<[u32; 4]> = IGNORED
        .iter()
        .filter(|(n, _)| *n == name)
        .map(|&(_, area)| area)
        .collect();
    let (share, map) = compare(&bemu, &ace(1), &ace(2), &ignored);
    let out = std::env::temp_dir().join(format!("bemu_plus_roudoudou_{name}"));
    map.save(out.join("differing.png")).unwrap();
    println!("{name}: {share:.2} % of the pixels differ from ACE (pictures in {})", out.display());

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
