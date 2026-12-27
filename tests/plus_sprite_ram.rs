//! CPU accesses to the CPC+ sprite RAM during the display (`validation/plus_sprite_ram`, see its
//! README), against ACE-DL: the loops are not synchronised with the display, so what is compared
//! does not depend on their phase: for each sprite, how many lines have holes, and the place and
//! width of the holes in the sprite.
//!
//! `cargo test --release --test it plus_sprite_ram:: -- --ignored --nocapture`

use bemu::csl_runner::CslRunner;
use image::RgbImage;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/validation/plus_sprite_ram");

/// Where ACE's picture is in bemu's.
const ACE_OFFSET: (u32, u32) = (0, 4);

/// The sprites' insides in ACE's picture (x0, y0, x1, y1): 64x64 pixels at 128 and 384, line 64,
/// less their edges.
const SPRITES: [(&str, [u32; 4]); 2] = [
    ("left", [192, 205, 254, 331]),
    ("right", [448, 205, 510, 331]),
];

fn bemu_picture(name: &str) -> RgbImage {
    let dir = std::env::temp_dir().join(format!("bemu_plus_sprite_ram_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let mut runner = CslRunner::new(&dir);
    let script = format!(
        "csl_version 1.4\ncpc_model 4\nrom_config C 0 '{DIR}/{name}.cpr'\nreset\nwait 2000000\n\
         screenshot_name 'bemu'\nscreenshot\n"
    );
    runner
        .run_text(&script, std::env::current_dir().unwrap())
        .unwrap_or_else(|e| panic!("{name}: the CSL fails: {e}"));
    image::open(dir.join("bemu.png")).unwrap().to_rgb8()
}

/// The holes (where the sprite's green level is low) in the area of `picture` at `area` moved by
/// `offset`: the number of rows with holes, and the (x in the area, width) of the holes.
fn holes(
    picture: &RgbImage,
    [x0, y0, x1, y1]: [u32; 4],
    (dx, dy): (u32, u32),
) -> (usize, Vec<(u32, u32)>) {
    let mut rows = 0;
    let mut found = Vec::new();
    for y in y0..y1 {
        let mut row = Vec::new();
        let mut x = x0;
        while x < x1 {
            if picture.get_pixel(x + dx, y + dy).0[1] < 128 {
                let start = x;
                while x < x1 && picture.get_pixel(x + dx, y + dy).0[1] < 128 {
                    x += 1;
                }
                row.push((start - x0, x - start));
            }
            x += 1;
        }
        if !row.is_empty() {
            rows += 1;
            found.extend(row);
        }
    }
    found.sort_unstable();
    found.dedup();
    (rows, found)
}

fn check(name: &str) {
    let ace = image::open(format!("{DIR}/ace/{name}.png"))
        .unwrap()
        .to_rgb8();
    let bemu = bemu_picture(name);
    for (sprite, area) in SPRITES {
        let expected = holes(&ace, area, (0, 0));
        let got = holes(&bemu, area, ACE_OFFSET);
        println!("{name}, {sprite}: ACE {expected:?}, bemu {got:?}");
        assert_eq!(
            got, expected,
            "{name}, {sprite} sprite: the holes (rows, (x, width)) differ from ACE's"
        );
    }
}

#[test]
#[ignore]
fn reads_writes() {
    check("reads_writes");
}

#[test]
#[ignore]
fn reads_runs() {
    check("reads_runs");
}
