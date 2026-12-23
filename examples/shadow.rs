//! A CSL script run on two machines side by side, one stepped on the Gate Array's ticks (the
//! reference), one at the precision of a NOP (the short cuts), and compared as they go: their
//! state every `--chunk` T-states, their RAM and their picture at every frame. Stops on the
//! first difference in the program, and says what differs.
//!
//! ```text
//! cargo run --release --example shadow -- <script.csl> [--crtc 0-4] [--model 6128plus]
//!     [--seconds N] [--chunk T-states] [--shots dir] [--explain] [--explain-at seconds]
//! ```
//!
//! Where the picture is made a character at a time (a discrete Gate Array), the two machines
//! must run the same program (the same state but for what only the picture reads, the same
//! RAM), and the frames whose picture differs are counted, not refused. `--shots dir` saves
//! them, the reference's and the other's side by side in one PNG, one per run of such frames:
//! the screens that need more than the precision of a NOP. A board that keeps its whole picture
//! (an ASIC) must give the same state and the same picture.
//!
//! `--explain` stops at the first frame whose picture differs and runs the next one an
//! instruction at a time: the instructions whose ticks show another colour, with where the
//! CRTC stands, the mode, and the writes to the Gate Array and to the CRTC just before.
//! `--explain-at` does so from the given time on (a single frame that differs).
//!
//! `--seconds` bounds the emulated time (the whole script without it). `--chunk` is 4000 (a
//! millisecond) by default; run again with `--chunk 1` and `--from <seconds>` printed by a
//! failure to find the very instruction (the comparison only starts then).
//!
//! `tests/precision.rs` does the same on the firmware's start, instruction by instruction.

use bemu::crtc::CrtcType;
use bemu::csl_runner::{CslRunner, Progress};
use bemu::motherboard::{CpcModel, MotherboardBuilder, Precision};
use bemu::ga::{RgbLevels, Sync};
use std::time::Instant;

fn main() {
    let mut script = None;
    let mut crtc: Option<u8> = None;
    let mut model: Option<CpcModel> = None;
    let mut seconds: Option<f64> = None;
    let mut from = 0.0f64;
    let mut chunk = 4000usize;
    let precision = Precision::Nop;
    let mut shots: Option<std::path::PathBuf> = None;
    let mut explain = false;
    let mut explain_at: Option<f64> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().unwrap_or_else(|| panic!("{arg} needs {what}"));
        match arg.as_str() {
            "--crtc" => crtc = Some(value("0-4").parse().expect("a CRTC number")),
            "--model" => model = Some(value("a model").parse().expect("a model")),
            "--seconds" => seconds = Some(value("a number").parse().expect("seconds")),
            "--from" => from = value("a number").parse().expect("seconds"),
            "--chunk" => chunk = value("T-states").parse().expect("T-states"),
            "--shots" => shots = Some(value("a directory").into()),
            "--explain" => explain = true,
            "--explain-at" => explain_at = Some(value("a number").parse().expect("seconds")),
            _ => script = Some(arg),
        }
    }
    let script = script.expect("a CSL script");
    let name = std::path::Path::new(&script)
        .file_stem()
        .map_or_else(|| script.clone(), |stem| stem.to_string_lossy().into_owned());

    let runner = |precision: Precision, side: &str| {
        let dir = std::env::temp_dir().join(format!("bemu_shadow_{name}_{side}"));
        let mut runner = CslRunner::new(dir);
        let mut builder = MotherboardBuilder::default();
        builder.enable_interruptions();
        if let Some(model) = model {
            builder.set_model(model);
        }
        if let Some(crtc) = crtc {
            builder.set_crtc(CrtcType::try_from(crtc).expect("a CRTC from 0 to 4"));
        }
        builder.set_precision(precision);
        runner.set_machine(builder);
        runner.start_file(&script).expect("the script starts");
        runner
    };
    let mut reference = runner(Precision::Ga, "ga");
    let mut stepped = runner(precision, precision.name());

    let started = Instant::now();
    let (mut chunks, mut frames) = (0u64, 0u64);
    // (at the precision of a NOP: the frames whose picture differs, and the runs of them)
    let (mut other_pictures, mut runs, mut in_a_run) = (0u64, 0u64, false);
    let mut same_picture_asked = false;
    if let Some(dir) = &shots {
        std::fs::create_dir_all(dir).expect("the directory of the shots");
    }
    let ended = loop {
        // (a script may build its machine again: the precision is the host's)
        reference.motherboard_mut().set_precision(Precision::Ga);
        stepped.motherboard_mut().set_precision(precision);
        let at = reference.elapsed_us() as f64 / 1e6;
        if explain_at.is_some_and(|from| at >= from) {
            println!("{name}: from {at:.3} s:");
            explained(reference.motherboard_mut(), stepped.motherboard_mut());
            return;
        }
        let expected = reference.advance(chunk).expect("the reference runs");
        let got = stepped.advance(chunk).expect("the stepped machine runs");
        chunks += 1;
        let frame = matches!(expected, Progress::Frame);
        frames += u64::from(frame);
        let fail = |what: String| -> ! {
            eprintln!(
                "{name}: DIFFERENT between {at:.6} s and {:.6} s ({chunks} chunks of {chunk} \
                 T-states, {frames} frames): {what}",
                reference.elapsed_us() as f64 / 1e6,
            );
            std::process::exit(1);
        };
        if std::mem::discriminant(&expected) != std::mem::discriminant(&got) {
            fail(format!("the reference stopped on {expected:?}, the stepped machine on {got:?}"));
        }
        if at >= from {
            let (a, b) = (reference.motherboard(), stepped.motherboard());
            same_picture_asked = !b.picture_by_characters();
            let same_state = if same_picture_asked {
                a.save_state() == b.save_state()
            } else {
                a.state_parts_without_pixels() == b.state_parts_without_pixels()
            };
            if !same_state {
                let (of_a, of_b) = if same_picture_asked {
                    (a.state_parts(), b.state_parts())
                } else {
                    (a.state_parts_without_pixels(), b.state_parts_without_pixels())
                };
                let parts: Vec<&str> = of_a
                    .iter()
                    .zip(of_b)
                    .filter(|((_, a), (_, b))| a != b)
                    .map(|((part, _), _)| *part)
                    .collect();
                fail(format!(
                    "the state, in {parts:?} (PC &{:04X} for &{:04X}, T-state {} for {})",
                    b.cpu().pc(),
                    a.cpu().pc(),
                    b.t_state_counter().value(),
                    a.t_state_counter().value(),
                ));
            }
            if frame {
                if a.ram_banks() != b.ram_banks() {
                    fail("the RAM".to_string());
                }
                let same = reference.last_frame() == stepped.last_frame();
                if !same && same_picture_asked {
                    fail("the picture".to_string());
                }
                if !same && explain {
                    println!("{name}: another picture at {at:.2} s (frame {frames}); the next frame:");
                    explained(reference.motherboard_mut(), stepped.motherboard_mut());
                    return;
                }
                if !same {
                    other_pictures += 1;
                    if !in_a_run {
                        runs += 1;
                        if let (Some(dir), Some(a), Some(b)) =
                            (&shots, reference.last_frame(), stepped.last_frame())
                        {
                            // the reference on the left, the other on the right
                            let mut both = image::RgbImage::new(a.width() + b.width(), a.height().max(b.height()));
                            image::imageops::replace(&mut both, a, 0, 0);
                            image::imageops::replace(&mut both, b, a.width(), 0);
                            both.save(dir.join(format!("{name}_{frames:05}_{at:.2}s.png"))).expect("a shot");
                        }
                    }
                }
                in_a_run = !same;
            }
        }
        if matches!(expected, Progress::Done(_)) {
            break "the script is over";
        }
        if seconds.is_some_and(|seconds| at >= seconds) {
            break "the time given is spent";
        }
    };
    let emulated = reference.elapsed_us() as f64 / 1e6;
    let board = stepped.motherboard();
    println!(
        "{name}: alike for {emulated:.1} s ({frames} frames, {chunks} comparisons; {ended}); \
         {:.1} % of the T-states by the short cuts, {:.1} % in quiet quarters; {:.0} s",
        100.0 * board.quarters_run() as f64 / board.t_state_counter().value().max(1) as f64,
        100.0 * board.quiet_quarters_run() as f64 / board.t_state_counter().value().max(1) as f64,
        started.elapsed().as_secs_f64(),
    );
    if !same_picture_asked {
        println!(
            "{name}: the same program; {other_pictures} frames of {frames} with another picture \
             ({:.1} %), in {runs} runs",
            100.0 * other_pictures as f64 / frames.max(1) as f64,
        );
    }
}

/// A frame of the two boards an instruction at a time: the instructions whose ticks show
/// another colour (`<<<`), after the writes to the Gate Array and to the CRTC that came just
/// before them.
fn explained(reference: &mut bemu::motherboard::Motherboard, other: &mut bemu::motherboard::Motherboard) {
    reference.watch_io_writes(true);
    let mut recent: std::collections::VecDeque<String> = Default::default();
    let (mut shown, mut differing_instructions) = (0, 0u32);
    let end = reference.t_state_counter().value() + 312 * 64 * 4;
    while reference.t_state_counter().value() < end {
        let (before, pc) = (reference.crtc_counters(), reference.cpu().pc());
        let (mode, asked) = (reference.ga_mode(), reference.ga_next_mode());
        let palette = reference.ga_palette();
        let expected = reference.execute_next_opcode();
        let got = other.execute_next_opcode();
        let differing: Vec<usize> =
            (0..expected.len().min(got.len())).filter(|&tick| expected[tick].0 != got[tick].0).collect();
        let writes: Vec<String> = reference
            .take_io_writes()
            .filter(|(port, _)| port & 0x8000 == 0 || port & 0x4000 == 0)
            .map(|(port, value)| format!("&{port:04X}<-&{value:02X}"))
            .collect();
        let registers = reference.crtc_registers();
        let line = format!(
            "  C4 {:2} C9 {:2} C0 {:2} pc &{pc:04X} {:2} ticks, mode {mode} (asked {asked}), R0 {} R1 {} R2 {} R3 {} \
             R6 {} R8 {}: {}",
            before.vcc,
            before.vlc,
            before.hcc,
            expected.len(),
            registers[0],
            registers[1],
            registers[2],
            registers[3] & 15,
            registers[6],
            registers[8],
            writes.join(" "),
        );
        if differing.is_empty() {
            if !writes.is_empty() {
                recent.push_back(line);
                if recent.len() > 5 {
                    recent.pop_front();
                }
            }
            continue;
        }
        differing_instructions += 1;
        if shown < 24 {
            shown += 1;
            for line in recent.drain(..) {
                println!("{line}");
            }
            let inks: Vec<String> = palette
                .iter()
                .zip(reference.ga_palette())
                .enumerate()
                .filter(|(_, (before, after))| **before != *after)
                .map(|(pen, (before, after))| format!("pen {pen}: &{before:02X}->&{after:02X}"))
                .collect();
            let colours = |ticks: &[(RgbLevels, Sync)]| -> String {
                (0..ticks.len().min(24)).map(|tick| format!("{:?}", ticks[tick].0)).collect::<Vec<_>>().join(" ")
            };
            println!("{line}  <<< ticks {differing:?} {inks:?}");
            println!("      ga  {}", colours(&expected));
            println!("      nop {}", colours(&got));
        }
    }
    println!("  {differing_instructions} instructions of the frame with another colour");
}
