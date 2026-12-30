//! The CLAUDESTRAD test discs (`tests/fixtures/claudestrad`, see its `LISEZMOI.md`): one small disc
//! per timing/hardware experiment (interrupt position, HALT, INK timing, FDC, PSG...), each with
//! the screens another emulator (CLAUDESTRAD) shows for a 6128 with CRTC 0, 1 and 2 (the 6128+
//! for the Plus tests).
//!
//! The reference PNGs are what CLAUDESTRAD draws, not what a CPC draws: the real machines'
//! pictures are the photos in `tests/fixtures/claudestrad/photos/<case>/` (AVIF, named after the
//! machine when it is known: `crtc1_sans_m4_...`, `crtc2_m4_...`), to be read by a person. So a
//! case does this:
//!
//! * it checks that the disc boots and that the program ran (the screen is not the firmware's
//!   blank BASIC screen any more);
//! * a screen of text is compared as text, read back from both pictures by `cpclib-ocr` (so the
//!   framing and zoom of each emulator's picture do not matter), and must be identical;
//! * any other screen is compared as pixels, over the best of a few small shifts. A match below
//!   [`MIN_MATCH`] fails;
//! * [`KNOWN_DIFFERENCES`] lists what bemu is known to draw otherwise, with the share of pixels it
//!   reaches (a floor under which the case fails): a difference in the text or the colours is then
//!   reported, not failed;
//! * a machine with a truth file (`truth/<case>_<machine>.txt`, what the photos of the real machine
//!   show, see `check_truth`) is held to it instead: its lines must be on bemu's screen, and the
//!   difference with CLAUDESTRAD's own emulation is only reported;
//! * bemu's picture is written to `target/claudestrad/<case>_<machine>.png`, to put next to the
//!   reference and the photos.
//!
//! `python3 tools/claudestrad_report.py` builds a page from bemu's pictures (`target/claudestrad/`), the
//! photos, the transcribed lines and the verdicts in `report/verdicts.json`.
//!
//! Slow (minutes of emulated time over ~140 runs): they are ignored by default, run them with
//! `cargo test --release --test it claudestrad:: -- --ignored --nocapture`. Run one case with its name
//! as a filter, e.g. `... --ignored intpos`.

use crate::common::shots;
use shots::one_row_per_line;
use bemu::crtc::CrtcType;
use bemu::csl_runner::{CslRunner, Progress};
use bemu::keyboard::CpcKey;
use bemu::motherboard::{CpcModel, MotherboardBuilder};
use image::RgbImage;
use std::path::PathBuf;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/claudestrad");

/// Share of the non-background pixels that must agree with CLAUDESTRAD's screen, unless the case is listed
/// in [`KNOWN_DIFFERENCES`].
const MIN_MATCH: f64 = 0.97;

#[derive(Clone, Copy)]
enum Machine {
    Crtc(u8),
    Plus,
}

impl Machine {
    fn label(self) -> String {
        match self {
            Machine::Crtc(n) => format!("crtc{n}"),
            Machine::Plus => "6128plus".to_owned(),
        }
    }
}

struct Case {
    /// Name of the experiment (and of the reference pictures).
    name: &'static str,
    /// Disc in `disks/`.
    disk: &'static str,
    /// The program to `RUN"`.
    program: &'static str,
    /// Keys to press (a space) after the program is up, with the emulated seconds to wait after
    /// each one. The first wait is for the program to start.
    waits: &'static [u32],
    /// Needs the PlayCity card.
    playcity: bool,
    /// The outcome varies from run to run on a real machine (random timing): the picture is not
    /// compared as strictly.
    random: bool,
    /// The most emulated seconds to play when the reference is a screen of text (the run stops as
    /// soon as the screen reaches the reference's, or stays as it is).
    cap: u32,
    /// Compare the text at all: not for screens whose rows are drawn in several modes, where the
    /// font does not read back.
    text: bool,
}

const fn case(name: &'static str, disk: &'static str, waits: &'static [u32]) -> Case {
    Case {
        name,
        disk,
        program: name,
        waits,
        playcity: false,
        random: false,
        cap: 90,
        text: true,
    }
}

const CASES: &[Case] = &[
    case("INTPOS", "INTPOS.DSK", &[12]),
    case("INTPOS2", "INTPOS2.DSK", &[12]),
    case("INTPOS3", "INTPOS3.DSK", &[12]),
    case("INTREP", "INTREP.DSK", &[12]),
    case("HALTPOS", "HALTPOS.DSK", &[12]),
    case("HALTTST2", "HALTTST2.DSK", &[12, 6]),
    case("HALTTEST", "HALTTEST.DSK", &[12, 6]),
    case("HALTPEND", "HALTPEND.DSK", &[12]),
    case("INTLAT", "INTLAT.DSK", &[12]),
    case("INTLAT1", "INTLAT1.DSK", &[12]),
    case("VSINT", "VSINT.DSK", &[12]),
    case("VSINT1", "VSINT1.DSK", &[12]),
    Case {
        random: true,
        ..case("PPIRACE", "PPIRACE.DSK", &[30])
    },
    case("PALA14", "PALA14.DSK", &[12]),
    case("PALA14B", "PALA14B.DSK", &[12]),
    case("HSYNCPOS", "HSYNCPOS.DSK", &[25, 20]),
    Case {
        text: false,
        ..case("INKBORD", "INKBORD.DSK", &[12, 6])
    },
    Case {
        text: false,
        ..case("INKMODE", "INKMODE.DSK", &[12])
    },
    case("INKPOINT", "INKPOINT.DSK", &[12]),
    case("INKTEST", "INKTEST.DSK", &[12, 6]),
    case("CRTCTEST", "CRTCTEST.DSK", &[30]),
    case("R0ZTEST", "R0ZTEST.DSK", &[12]),
    case("VSYNCTST", "VSYNCTST.DSK", &[12]),
    case("KUKU", "KUKU.DSK", &[12]),
    case("Z80TYPE", "Z80TYPE.DSK", &[12]),
    case("CADRAGE", "CADRAGE.DSK", &[12, 6]),
    Case {
        cap: 250,
        ..case("FDCTEST", "FDCTEST.DSK", &[30])
    },
    Case {
        cap: 300,
        ..case("FDCTEST2", "FDCTEST2.DSK", &[30, 10, 10, 10, 10])
    },
    Case {
        cap: 600,
        ..case("FDCTEST3", "FDCTEST3.DSK", &[30, 10, 10, 10, 10])
    },
    Case {
        program: "SEEKJIT",
        ..Case {
            cap: 150,
            ..case("SEEKJIT", "SEEKJIT.DSK", &[30])
        }
    },
    Case {
        cap: 150,
        ..case("SEEKJIT2", "SEEKJIT.DSK", &[30])
    },
    Case {
        cap: 150,
        ..case("SEEKJIT3", "SEEKJIT.DSK", &[30])
    },
    Case {
        cap: 150,
        ..case("SEEKJIT4", "SEEKJIT.DSK", &[30])
    },
    case("HSYNCW", "MESURES.DSK", &[25, 20]),
    Case {
        cap: 120,
        ..case("FDCRES", "MESURES.DSK", &[30, 10])
    },
    Case {
        cap: 120,
        ..case("READYTST", "MESURES.DSK", &[30, 10])
    },
    Case {
        cap: 200,
        ..case("SPINDOWN", "MESURES.DSK", &[40, 10])
    },
    Case {
        cap: 200,
        ..case("SPINDWN2", "MESURES.DSK", &[40, 10])
    },
    Case {
        cap: 150,
        ..case("ROTATION", "MESURES.DSK", &[30, 10])
    },
    case("AYLECT", "MESURES.DSK", &[12]),
    case("AYSEQ", "MESURES.DSK", &[12]),
    case("AYTRAME", "MESURES.DSK", &[12]),
    case("VHOLDTST", "MESURES.DSK", &[12]),
    Case {
        playcity: true,
        ..case("NMICUR", "PLAYCITY_MESURE.DSK", &[20])
    },
    Case {
        playcity: true,
        ..case("PCSON", "PCSON.DSK", &[20])
    },
    case("PLUSDMA", "PLUSDMA.DSK", &[12, 6]),
    case("PLUSDMA2", "PLUSDMA2.DSK", &[12, 6]),
    case("PLUSIM2", "PLUSIM2.DSK", &[12, 6]),
];

/// Cases (and machines) where bemu is known to differ from CLAUDESTRAD, with the share of agreeing
/// pixels it reaches today, which is the floor of the case (a difference in the text or the colours
/// is only reported). Keep it honest: a missing entry (and no truth file) means "identical text, same
/// colours, and at least [`MIN_MATCH`] of the pixels".
const KNOWN_DIFFERENCES: &[(&str, &str, f64)] = &[
    // "VSYNC avec R3=&28: 13 x 10 us" (a count the program calls ~13): bemu counts 12 without an M4
    // board, 13 with one. The photo is of someone else's CRTC 0, whose cards and Gate Array are not
    // known (ACCC 27.7.2: Gate Arrays differ by 1/16 us on the interrupt).
    ("CRTCTEST", "truth:crtc0", 0.0),
    // the R6=0 line of a frame: bemu draws it dashed on CRTC 0 and 2, the BORDER byte first, as the
    // real CPC does in Shaker B7 I and AP. CLAUDESTRAD draws the video byte first on CRTC 2, and a
    // solid line on CRTC 0, as the one real CRTC 0 of KUKU's photo does
    ("KUKU", "crtc0", 0.49),
    ("KUKU", "crtc2", 0.32),
    // the real 6128+ runs the DMA 3 us later than CLAUDESTRAD's emulation (the green rectangle is
    // 3 us to the right, the yellow one off the screen): bemu follows the photo
    ("PLUSDMA2", "6128plus", 0.90),
    // the six bands of HSYNCW (R3 = 6, 5, 4, 6, 5, 4) shift the picture as the real CTM 644's photo
    // does (about 0.5 us a band step on bemu, 0.3 to 0.7 on the photo, whose camera adds a tilt); the
    // stripes of CLAUDESTRAD's own picture sit elsewhere
    ("HSYNCW", "crtc0", 0.86),
    ("HSYNCW", "crtc1", 0.86),
    ("HSYNCW", "crtc2", 0.86),
    // Where bemu differs from CLAUDESTRAD's own emulation in the full run of 2026-11-29: the machines
    // the real photos were taken on follow the real machine (see `truth/`), the others carry the same
    // timings with no real photo to say otherwise. The floor is 1% under today's share, so that a
    // change shows.
    ("CADRAGE", "crtc0", 0.99),
    ("CADRAGE", "crtc1", 0.99),
    ("CADRAGE", "crtc2", 0.72),
    ("CRTCTEST", "crtc1", 0.98),
    ("CRTCTEST", "crtc2", 0.98),
    ("FDCTEST", "crtc0", 0.60),
    ("FDCTEST", "crtc1", 0.60),
    ("FDCTEST", "crtc2", 0.60),
    ("FDCTEST3", "crtc0", 0.94),
    ("FDCTEST3", "crtc1", 0.94),
    ("FDCTEST3", "crtc2", 0.94),
    ("HALTPOS", "crtc0", 0.96),
    ("HSYNCPOS", "crtc0", 0.43),
    ("HSYNCPOS", "crtc1", 0.43),
    ("HSYNCPOS", "crtc2", 0.43),
    ("INTLAT", "crtc0", 0.97),
    ("INTLAT1", "crtc2", 0.98),
    ("INTPOS", "crtc0", 0.98),
    ("INTPOS2", "crtc0", 0.98),
    ("INTPOS3", "crtc0", 0.98),
    ("INTREP", "crtc0", 0.98),
    ("READYTST", "crtc0", 0.97),
    ("READYTST", "crtc2", 0.97),
    ("ROTATION", "crtc0", 0.98),
    ("ROTATION", "crtc2", 0.98),
    ("SEEKJIT", "crtc0", 0.83),
    ("SEEKJIT", "crtc2", 0.83),
    ("SEEKJIT2", "crtc0", 0.98),
    ("SEEKJIT2", "crtc2", 0.98),
    ("SEEKJIT3", "crtc0", 0.95),
    // bemu counts 1213 and 1212 turns, the real CPC (CRTC 1) 1213 and 1211, CLAUDESTRAD 1223: BASIC
    // prints 165 us for 165.0, two characters less than 163.5, and the end of the line is shifted
    ("SEEKJIT3", "crtc2", 0.90),
    ("SEEKJIT4", "crtc0", 0.87),
    ("SEEKJIT4", "crtc2", 0.87),
    ("SPINDOWN", "crtc0", 0.98),
    ("SPINDOWN", "crtc1", 0.98),
    ("SPINDOWN", "crtc2", 0.98),
    ("SPINDWN2", "crtc0", 0.98),
    ("SPINDWN2", "crtc1", 0.98),
    ("SPINDWN2", "crtc2", 0.98),
    ("VSINT", "crtc2", 0.00),
    ("VSINT1", "crtc2", 0.00),
    ("VSYNCTST", "crtc0", 0.75),
    ("VSYNCTST", "crtc1", 0.75),
    ("VSYNCTST", "crtc2", 0.75),
];

fn machine(machine: Machine, playcity: bool) -> MotherboardBuilder {
    let mut builder = MotherboardBuilder::default();
    match machine {
        Machine::Crtc(n) => {
            builder.set_crtc(match n {
                0 => CrtcType::Crtc0,
                1 => CrtcType::Crtc1A,
                _ => CrtcType::Crtc2,
            });
        }
        Machine::Plus => {
            builder.set_model("6128plus".parse::<CpcModel>().unwrap());
            builder.set_crtc(CrtcType::Crtc3);
        }
    }
    if playcity {
        #[cfg(all(feature = "ext-playcity", feature = "ext-digiblaster"))]
        builder.plug::<bemu::sound_cards::PlayCity>();
    }
    builder
}

/// The CSL script of a case: boot, `RUN"program`, one space per extra wait, a screenshot.
fn script(case: &Case) -> String {
    let mut s = String::from("csl_version 1.4\nreset\nwait 6000000\n");
    s += &format!("disk_insert '{FIXTURES}/disks/{}'\n", case.disk);
    s += "key_delay 70000 70000 400000\n";
    s += &format!("key_output 'RUN\"{}\"\\(RET)'\n", case.program);
    for (i, seconds) in case.waits.iter().enumerate() {
        if i > 0 {
            s += "key_output ' '\n";
        }
        s += &format!("wait {}\n", *seconds as u64 * 4_000_000);
    }
    s += "screenshot_name 'shot'\nscreenshot\n";
    s
}

/// What an M4 board does to the machine's timing, without its ROM: its ROM answers `RUN"` from the
/// SD card, so the disc in drive A would never be read (`|A` did not bring it back).
struct M4Load;

impl bemu::expansion_port::ExpansionDevice for M4Load {
    fn tick(&mut self, _port: &mut bemu::expansion_port::ExpansionPort) {}

    fn delays_interrupt(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// Plays the case. With a `target` (the text of the reference screen) the run is adaptive: it
/// looks at the screen twice per emulated second, presses a key when the program asks for one,
/// and stops when the screen shows the target (or is as far along as the target and no longer
/// changes), or after the case's cap. Without one (a graphics screen), it plays the fixed waits.
fn run(case: &Case, which: Machine, target: Option<&str>, m4: bool) -> RgbImage {
    let dir = std::env::temp_dir().join(format!(
        "bemu_claudestrad_{}_{}",
        case.name,
        which.label()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut runner = CslRunner::new(&dir);
    runner.set_machine(machine(which, case.playcity));
    let Some(target) = target else {
        assert!(!m4, "an M4 run needs the adaptive path");
        runner
            .run_text(&script(case), std::env::current_dir().unwrap())
            .unwrap_or_else(|e| panic!("{}: the CSL fails: {e}", case.name));
        let shot = image::open(dir.join("shot_01.png"))
            .or_else(|_| image::open(dir.join("shot.png")))
            .unwrap_or_else(|e| panic!("{}: no screenshot: {e}", case.name))
            .to_rgb8();
        return one_row_per_line(&shot);
    };

    // boot, load the disc, type the command, then wait for good: the loop below decides what
    // happens next (the keys, the end)
    if m4 {
        runner.motherboard_mut().plug_expansion(Box::new(M4Load));
    }
    // (an M4 stays plugged only if the machine is not rebuilt: no `reset` then)
    let reset = if m4 { "" } else { "reset\n" };
    let start = format!(
        "csl_version 1.4\n{reset}wait 6000000\ndisk_insert '{FIXTURES}/disks/{}'\n\
         key_delay 70000 70000 400000\nkey_output 'RUN\"{}\"\\(RET)'\nwait 4000000000\n",
        case.disk, case.program
    );
    runner
        .start_text(&start, std::env::current_dir().unwrap())
        .unwrap_or_else(|e| panic!("{}: the CSL fails: {e}", case.name));

    let last_line = |text: &str| text.lines().last().unwrap_or("").trim().to_lowercase();
    let wanted_end: String = last_line(target).chars().take(8).collect();
    let (mut seen, mut changed_at, mut next_look, mut presses) = (String::new(), 0u64, 0u64, 0);
    let cap = case.cap as u64 * 1_000_000;
    loop {
        if let Progress::Done(_) = runner.advance(400_000).expect("the script plays") {
            break;
        }
        let now = runner.elapsed_us();
        if now < next_look || now < 8_000_000 {
            continue;
        }
        next_look = now + 500_000;
        let Some(frame) = runner.last_frame() else {
            continue;
        };
        let text = read_text(frame).text();
        if text != seen {
            seen = text;
            changed_at = now;
        }
        let stable = now - changed_at;
        let as_far = last_line(&seen).starts_with(&wanted_end);
        if (seen == target && stable >= 2_000_000) || (as_far && stable >= 3_000_000) || now >= cap
        {
            break;
        }
        // (PPIRACE says not to touch the keyboard: a key pressed there is a false reading of its own)
        let asks = last_line(&seen).contains("touche") && !last_line(&seen).contains("ne touchez pas");
        if asks && seen != target && !as_far && stable >= 1_500_000 && presses < 40 {
            presses += 1;
            runner
                .motherboard_mut()
                .keyboard_mut()
                .set_pressed(CpcKey::Space, true);
            runner.advance(250_000).expect("the script plays");
            runner
                .motherboard_mut()
                .keyboard_mut()
                .set_pressed(CpcKey::Space, false);
            runner.advance(150_000).expect("the script plays");
            changed_at = runner.elapsed_us();
        }
    }
    runner.last_frame().expect("a frame").clone()
}

/// Brings `image` (any size) to `width` x `height` by nearest neighbour.
fn scaled(image: &RgbImage, width: u32, height: u32) -> RgbImage {
    image::imageops::resize(image, width, height, image::imageops::FilterType::Nearest)
}

/// Share of the pixels of `reference` that `ours` reproduces (within a small colour distance),
/// after bringing `ours` to the reference's size, counted only over the area where either picture
/// has something but the background (most of a screen is empty paper, which would hide
/// everything). The two emulators frame the picture a pixel or two apart, so the best of a few
/// small shifts counts.
fn match_share(reference: &RgbImage, ours: &RgbImage) -> f64 {
    let ours = scaled(ours, reference.width(), reference.height());
    let background = |image: &RgbImage| *image.get_pixel(2, image.height() - 2);
    let (bg_ref, bg_ours) = (background(reference), background(&ours));
    let (width, height) = (reference.width() as i64, reference.height() as i64);
    let mut best = 0.0f64;
    for dy in -4i64..=4 {
        for dx in -8i64..=8 {
            let (mut total, mut same) = (0usize, 0usize);
            for y in 0..height {
                let sy = y - dy;
                if !(0..height).contains(&sy) {
                    continue;
                }
                for x in 0..width {
                    let sx = x - dx;
                    if !(0..width).contains(&sx) {
                        continue;
                    }
                    let a = reference.get_pixel(x as u32, y as u32);
                    let b = ours.get_pixel(sx as u32, sy as u32);
                    if *a == bg_ref && *b == bg_ours {
                        continue;
                    }
                    total += 1;
                    if (0..3)
                        .map(|c| (a[c] as i32 - b[c] as i32).abs())
                        .sum::<i32>()
                        <= 60
                    {
                        same += 1;
                    }
                }
            }
            best = best.max(if total == 0 {
                1.0
            } else {
                same as f64 / total as f64
            });
        }
    }
    best
}

fn floor(case: &str, machine: &str) -> f64 {
    KNOWN_DIFFERENCES
        .iter()
        .find(|(c, m, _)| *c == case && *m == machine)
        .map_or(MIN_MATCH, |(_, _, share)| *share)
}

/// The colour of the picture's corner: the border.
fn corner(image: &RgbImage) -> [u8; 3] {
    image.get_pixel(2, 2).0
}

/// The most frequent colour: the paper.
fn dominant(image: &RgbImage) -> [u8; 3] {
    let mut counts = std::collections::HashMap::new();
    for pixel in image.pixels() {
        *counts.entry(pixel.0).or_insert(0usize) += 1;
    }
    counts.into_iter().max_by_key(|(c, n)| (*n, *c)).unwrap().0
}

fn blank_basic(image: &RgbImage) -> bool {
    // a screen with at most a few text lines: almost all pixels are the paper
    let background = *image.get_pixel(2, image.height() - 2);
    let other = image.pixels().filter(|p| **p != background).count();
    other * 200 < (image.width() * image.height()) as usize
}

fn check(case: &Case, which: Machine, failures: &mut Vec<String>) {
    let label = which.label();
    let reference = PathBuf::from(format!("{FIXTURES}/refs/{}_{label}.png", case.name));
    if !reference.exists() {
        return;
    }
    let reference = image::open(&reference).unwrap().to_rgb8();
    let expected = read_text(&reference);
    let target = (case.text && expected.is_text(20)).then(|| expected.text());
    let ours = run(case, which, target.as_deref(), false);
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/claudestrad");
    let _ = std::fs::create_dir_all(&out);
    let _ = ours.save(out.join(format!("{}_{label}.png", case.name)));

    if blank_basic(&ours) && !blank_basic(&reference) {
        failures.push(format!(
            "{} on {label}: nothing ran (blank screen)",
            case.name
        ));
        return;
    }
    // a machine the real photos were transcribed for (`truth/`, checked by `check_truth`, which
    // fails when bemu differs from them) is not held to CLAUDESTRAD's own emulation
    let truth_file = |suffix: &str| {
        std::path::Path::new(&format!("{FIXTURES}/truth/{}_{label}{suffix}.txt", case.name)).exists()
    };
    let backed = truth_file("") || truth_file("_m4");
    let listed = backed
        || KNOWN_DIFFERENCES
            .iter()
            .any(|(c, m, _)| *c == case.name && *m == label);

    // What the screen says (text, read back from both pictures with the CPC font: it does not
    // depend on how each emulator frames or scales its picture) is compared apart from how it is
    // drawn (the border and paper colours, then every pixel: raster effects, colours, shapes).
    if let Some(expected) = target {
        let got = read_text(&ours).text();
        let rows = |t: &str| t.lines().count();
        let agree = if case.random {
            rows(&expected) == rows(&got)
        } else {
            expected == got
        };
        println!(
            "{:9} {:9} text {}",
            case.name,
            label,
            if agree {
                "identical"
            } else if listed {
                "differs (known)"
            } else {
                "DIFFERS"
            }
        );
        if !agree && !listed {
            failures.push(format!(
                "{} on {label}: the text differs from CLAUDESTRAD's\n--- CLAUDESTRAD\n{expected}\n--- bemu\n{got}",
                case.name
            ));
        }
    }
    for (what, a, b) in [
        ("border", corner(&reference), corner(&ours)),
        ("paper", dominant(&reference), dominant(&ours)),
    ] {
        let distance: i32 = (0..3).map(|c| (a[c] as i32 - b[c] as i32).abs()).sum();
        if distance > 60 && !listed {
            println!("{:9} {:9} {what} colour {a:?} vs {b:?}", case.name, label);
            failures.push(format!(
                "{} on {label}: the {what} colour is {b:?}, CLAUDESTRAD's is {a:?}",
                case.name
            ));
        }
    }
    let share = match_share(&reference, &ours);
    println!(
        "{:9} {:9} {:6.2}% of CLAUDESTRAD's pixels",
        case.name,
        label,
        share * 100.0
    );
    let wanted = if backed {
        0.0
    } else {
        floor(case.name, &label) - if case.random { 0.10 } else { 0.0 }
    };
    if share + 1e-9 < wanted {
        failures.push(format!(
            "{} on {label}: {:.2}% of the pixels agree with CLAUDESTRAD, {:.2}% wanted",
            case.name,
            share * 100.0,
            wanted * 100.0
        ));
    }
}

/// The text of a screen, read with the 6128's font.
fn read_text(image: &RgbImage) -> cpclib_ocr::Screen {
    let ocr = cpclib_ocr::Ocr::new(cpclib_ocr::Font::from_lower_rom(&bemu::roms::OS6128[..]).unwrap());
    let picture = cpclib_ocr::Picture::new(
        image.width() as usize,
        image.height() as usize,
        image.as_raw().clone(),
    )
    .unwrap();
    ocr.read(&picture)
}

/// What the real machines showed (`truth/<case>_<machine>.txt`, see its README): each of its lines
/// must be a line of what bemu prints for the same machine.
fn check_truth(case: &Case, failures: &mut Vec<String>) {
    let dir = format!("{FIXTURES}/truth");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().into_string().unwrap())
        .filter(|f| {
            (f.starts_with(&format!("{}_crtc", case.name))
                || f.starts_with(&format!("{}_6128plus", case.name)))
                && f.ends_with(".txt")
        })
        .collect();
    files.sort();
    for file in files {
        let label = file
            .trim_start_matches(&format!("{}_", case.name))
            .trim_end_matches(".txt")
            .to_owned();
        // (a `_profile` file is read by tests/hsyncpos_probe.rs, not a screen of text)
        if label.contains("profile") {
            continue;
        }
        let plus = label == "6128plus";
        // A photo with the M4 board is compared with bemu with the board's delay of the interrupt
        // (one T state, says LISEZMOI: see `M4Load`), without its ROM, which would answer `RUN"`
        // from its SD card.
        let which = if plus {
            Machine::Plus
        } else {
            Machine::Crtc(label[4..5].parse().unwrap())
        };
        // the screen CLAUDESTRAD shows is where the run stops
        let reference = image::open(format!("{FIXTURES}/refs/{}_{}.png", case.name, which.label()))
            .unwrap()
            .to_rgb8();
        let target = read_text(&reference).text();
        // (a photo with the M4 board: its delay of the interrupt, see `M4Load`)
        let ours = run(case, which, Some(&target), label.ends_with("_m4"));
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/claudestrad");
        let _ = std::fs::create_dir_all(&out);
        let _ = ours.save(out.join(format!("{}_{label}.png", case.name)));
        let squash = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
        let got: Vec<String> = read_text(&ours).text().lines().map(squash).collect();
        let truth = std::fs::read_to_string(format!("{dir}/{file}")).unwrap();
        // A line that starts with `~` is a measurement that varies a little on a real machine (a
        // count of loops, a number of frames): its numbers (decimal, or hex after `&`) may differ by
        // 1.5% and 1 count, the rest must be identical (7% for PPIRACE's false reads, see below). A
        // line that ends with `...` is a prefix: what
        // follows on the screen (CLAUDESTRAD's own columns beside the measure, say) is not the real
        // machine's. The two go together.
        let number = |t: &str| -> Option<f64> {
            match t.strip_prefix('&') {
                Some(hex) => i64::from_str_radix(hex, 16).ok().map(|v| v as f64),
                None => t.trim_end_matches(',').parse::<f64>().ok(),
            }
        };
        // PPIRACE counts how often its interrupt falls inside its own keyboard read, which where the
        // first interrupt falls decides: with the same code, `RUN` typed a few milliseconds later
        // gives 290, 299 or 310 (CRTC 2), and the real machines showed 303, 304 and 311.5.
        let margin = |line: &str| match case.name {
            "PPIRACE" if line.contains("fausses") => 0.07,
            _ => 0.015,
        };
        let matches = |truth_line: &str, screen_line: &str| -> bool {
            let tolerant = truth_line.starts_with('~');
            let want = squash(truth_line.trim_start_matches('~'));
            let mut a: Vec<&str> = want.split(' ').collect();
            let mut b: Vec<&str> = screen_line.split(' ').collect();
            if a.last() == Some(&"...") {
                a.pop();
                b.truncate(a.len());
            }
            a.len() == b.len()
                && a.iter().zip(&b).all(|(x, y)| match (tolerant, number(x), number(y)) {
                    (true, Some(x), Some(y)) => (x - y).abs() <= (x.abs() * margin(truth_line)).max(1.0),
                    _ => x == y,
                })
        };
        let missing: Vec<String> = truth
            .lines()
            .filter(|l| !l.trim().is_empty())
            .filter(|l| !got.iter().any(|g| matches(l, g)))
            .map(|l| squash(l.trim_start_matches('~')))
            .collect();
        println!(
            "{:9} {:9} real machine: {}",
            case.name,
            label,
            if missing.is_empty() {
                "identical".to_owned()
            } else {
                format!("{} line(s) DIFFER", missing.len())
            }
        );
        let listed = KNOWN_DIFFERENCES
            .iter()
            .any(|(c, m, _)| *c == case.name && *m == format!("truth:{label}"));
        if !missing.is_empty() && !listed {
            failures.push(format!(
                "{} as {label}: the real machine shows lines bemu does not:\n{}\n--- bemu\n{}",
                case.name,
                missing.join("\n"),
                got.join("\n")
            ));
        }
    }
}

fn run_case(name: &str) {
    let case = CASES.iter().find(|c| c.name == name).expect("a known case");
    let machines = [
        Machine::Crtc(0),
        Machine::Crtc(1),
        Machine::Crtc(2),
        Machine::Plus,
    ];
    let mut failures = Vec::new();
    // CLAUDESTRAD_TRUTH_ONLY=1: only what the real machines showed (faster)
    if std::env::var_os("CLAUDESTRAD_TRUTH_ONLY").is_none() {
        for which in machines {
            check(case, which, &mut failures);
        }
    }
    check_truth(case, &mut failures);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Every disc listed in the cases exists, and every reference belongs to a case: a fixture that
/// is not wired up is a test that does not run. Fast, runs by default.
#[test]
fn fixtures_are_all_wired() {
    for case in CASES {
        assert!(
            std::path::Path::new(&format!("{FIXTURES}/disks/{}", case.disk)).exists(),
            "{}: disc {} missing",
            case.name,
            case.disk
        );
    }
    let mut orphans = Vec::new();
    for entry in std::fs::read_dir(format!("{FIXTURES}/refs")).unwrap() {
        let file = entry.unwrap().file_name().into_string().unwrap();
        let case = file
            .trim_end_matches(".png")
            .trim_end_matches("_crtc0")
            .trim_end_matches("_crtc1")
            .trim_end_matches("_crtc2")
            .trim_end_matches("_6128plus");
        if !CASES.iter().any(|c| c.name == case) {
            orphans.push(file);
        }
    }
    assert!(orphans.is_empty(), "references without a case: {orphans:?}");
    // every truth file is for a case and a machine, or `check_truth` would never read it
    let mut stray = Vec::new();
    for entry in std::fs::read_dir(format!("{FIXTURES}/truth")).unwrap() {
        let file = entry.unwrap().file_name().into_string().unwrap();
        let Some(stem) = file.strip_suffix(".txt") else {
            continue;
        };
        let known = CASES.iter().any(|c| {
            stem.strip_prefix(c.name)
                .and_then(|rest| rest.strip_prefix('_'))
                .is_some_and(|label| {
                    ["crtc0", "crtc1", "crtc2", "6128plus"]
                        .iter()
                        .any(|machine| label == *machine || label.starts_with(&format!("{machine}_")))
                })
        });
        if !known {
            stray.push(file);
        }
    }
    assert!(stray.is_empty(), "truth files without a case and a machine: {stray:?}");
    // the script of every case is valid CSL
    for case in CASES {
        cpclib_csl::parse_csl_with_rich_errors(&script(case), None)
            .unwrap_or_else(|e| panic!("{}: invalid CSL: {e:?}", case.name));
    }
}

/// The boxes of an ISO base media file between `from` and `to`: (type, start of the content, end).
fn boxes(data: &[u8], from: usize, to: usize) -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    let mut at = from;
    while at + 8 <= to {
        let size = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let kind = String::from_utf8_lossy(&data[at + 4..at + 8]).into_owned();
        let (header, size) = match size {
            0 => (8, to - at),
            1 => (16, u64::from_be_bytes(data[at + 8..at + 16].try_into().unwrap()) as usize),
            n => (8, n),
        };
        assert!(size >= header && at + size <= to, "a broken box {kind} at {at}");
        out.push((kind, at + header, at + size));
        at += size;
    }
    out
}

/// Every AVIF photo holds one still picture: the `avif` brand (not an `avis` sequence, no `moov`), one
/// `av01` item and no grid or other item. The pictures read from a photo (the report's, the person's
/// eye) are then the whole of what the file holds. A video is a `.MOV` or a montage of its frames in
/// one picture (`*_video*_images.avif`).
#[test]
fn every_photo_is_one_picture() {
    let mut checked = 0;
    for dir in std::fs::read_dir(format!("{FIXTURES}/photos")).unwrap() {
        for file in std::fs::read_dir(dir.unwrap().path()).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|e| e != "avif") {
                continue;
            }
            let data = std::fs::read(&path).unwrap();
            let top = boxes(&data, 0, data.len());
            let name = path.display();
            let ftyp = top.iter().find(|b| b.0 == "ftyp").expect("a ftyp box");
            assert_eq!(&data[ftyp.1..ftyp.1 + 4], b"avif", "{name}: not a still picture");
            assert!(!top.iter().any(|b| b.0 == "moov"), "{name}: an image sequence");
            let meta = top.iter().find(|b| b.0 == "meta").expect("a meta box");
            // meta is a full box: 4 bytes of version and flags
            let items: Vec<String> = boxes(&data, meta.1 + 4, meta.2)
                .iter()
                .filter(|b| b.0 == "iinf")
                .flat_map(|iinf| {
                    // iinf: version, flags, then the entry count (2 bytes, 4 from version 1)
                    let count = if data[iinf.1] == 0 { 2 } else { 4 };
                    boxes(&data, iinf.1 + 4 + count, iinf.2)
                })
                .filter(|b| b.0 == "infe")
                .map(|infe| String::from_utf8_lossy(&data[infe.1 + 8..infe.1 + 12]).into_owned())
                .collect();
            assert_eq!(items, ["av01"], "{name}: more than one picture in the file");
            checked += 1;
        }
    }
    assert!(checked > 200, "only {checked} photos found");
}

/// The text of the references is readable (the OCR's check on real screens, fast).
#[test]
fn references_read_as_text() {
    let image = image::open(format!("{FIXTURES}/refs/INTPOS_crtc1.png"))
        .unwrap()
        .to_rgb8();
    let screen = read_text(&image);
    assert!(screen.is_text(100), "{screen:?}");
    let text = screen.text();
    assert!(
        text.starts_with("INTPOS (IM 1) - us depuis le HALT"),
        "{text}"
    );
    assert!(text.contains("NOP            3282  3282"), "{text}");
    // a graphics screen is not text
    let image = image::open(format!("{FIXTURES}/refs/INKTEST_crtc1.png"))
        .unwrap()
        .to_rgb8();
    assert!(!read_text(&image).is_text(20));
}

macro_rules! cases {
    ($($test:ident => $name:literal),* $(,)?) => {
        $(
            #[test]
            #[ignore = "slow: runs the disc on four machines"]
            fn $test() {
                run_case($name);
            }
        )*
    };
}

cases! {
    intpos => "INTPOS", intpos2 => "INTPOS2", intpos3 => "INTPOS3", intrep => "INTREP",
    halt_pos => "HALTPOS", halt_tst2 => "HALTTST2", halt_test => "HALTTEST",
    halt_pend => "HALTPEND", intlat => "INTLAT", intlat1 => "INTLAT1", vsint => "VSINT",
    vsint1 => "VSINT1", ppirace => "PPIRACE", pala14 => "PALA14", pala14b => "PALA14B",
    hsyncpos => "HSYNCPOS", inkbord => "INKBORD", inkmode => "INKMODE", inkpoint => "INKPOINT",
    inktest => "INKTEST", crtctest => "CRTCTEST", r0ztest => "R0ZTEST", vsynctst => "VSYNCTST",
    kuku => "KUKU", z80type => "Z80TYPE", cadrage => "CADRAGE", fdctest => "FDCTEST",
    fdctest2 => "FDCTEST2", fdctest3 => "FDCTEST3", seekjit => "SEEKJIT", seekjit2 => "SEEKJIT2",
    seekjit3 => "SEEKJIT3", seekjit4 => "SEEKJIT4", hsyncw => "HSYNCW", fdcres => "FDCRES",
    readytst => "READYTST", spindown => "SPINDOWN", spindwn2 => "SPINDWN2", rotation => "ROTATION",
    aylect => "AYLECT", ayseq => "AYSEQ", aytrame => "AYTRAME", vholdtst => "VHOLDTST",
    nmicur => "NMICUR", pcson => "PCSON", plusdma => "PLUSDMA", plusdma2 => "PLUSDMA2",
    plusim2 => "PLUSIM2",
}
