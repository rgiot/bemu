//! A CSL script run on two machines side by side, one stepped on the Gate Array's ticks (the
//! reference), one on the Z80's clock, and compared as they go: their state every `--chunk`
//! T-states, their RAM and their picture at every frame. Stops on the first difference, and
//! says what differs.
//!
//! ```text
//! cargo run --release --example shadow -- <script.csl> [--crtc 0-4] [--model 6128plus]
//!     [--seconds N] [--chunk T-states] [--precision auto|nop]
//! ```
//!
//! `--seconds` bounds the emulated time (the whole script without it). `--chunk` is 4000 (a
//! millisecond) by default; run again with `--chunk 1` and `--from <seconds>` printed by a
//! failure to find the very instruction (the comparison only starts then).
//!
//! `tests/precision.rs` does the same on the firmware's start, instruction by instruction.

use bemu::crtc::CrtcType;
use bemu::csl_runner::{CslRunner, Progress};
use bemu::motherboard::{CpcModel, MotherboardBuilder, Precision};
use std::time::Instant;

fn main() {
    let mut script = None;
    let mut crtc: Option<u8> = None;
    let mut model: Option<CpcModel> = None;
    let mut seconds: Option<f64> = None;
    let mut from = 0.0f64;
    let mut chunk = 4000usize;
    let mut precision = Precision::Auto;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().unwrap_or_else(|| panic!("{arg} needs {what}"));
        match arg.as_str() {
            "--crtc" => crtc = Some(value("0-4").parse().expect("a CRTC number")),
            "--model" => model = Some(value("a model").parse().expect("a model")),
            "--seconds" => seconds = Some(value("a number").parse().expect("seconds")),
            "--from" => from = value("a number").parse().expect("seconds"),
            "--chunk" => chunk = value("T-states").parse().expect("T-states"),
            "--precision" => precision = value("auto or nop").parse().expect("a precision"),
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
    let ended = loop {
        // (a script may build its machine again: the precision is the host's)
        reference.motherboard_mut().set_precision(Precision::Ga);
        stepped.motherboard_mut().set_precision(precision);
        let at = reference.elapsed_us() as f64 / 1e6;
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
            if a.save_state() != b.save_state() {
                let parts: Vec<&str> = a
                    .state_parts()
                    .iter()
                    .zip(b.state_parts())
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
                if a.state_hash() != b.state_hash() {
                    fail("the RAM".to_string());
                }
                if reference.last_frame() != stepped.last_frame() {
                    fail("the picture".to_string());
                }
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
         {:.1} % of the T-states on the Z80's clock; {:.0} s",
        100.0 * board.quarters_run() as f64 / board.t_state_counter().value().max(1) as f64,
        started.elapsed().as_secs_f64(),
    );
}
