//! A CSL script run on two machines side by side, one stepped on the Gate Array's ticks (the
//! reference), one at the precision of a NOP (the short cuts), and compared as they go: their
//! state and the lines of their monitors (where each starts, its sync, how far it is pulled, to the
//! tick) every `--chunk` T-states, their RAM, their sound samples and their picture at every
//! frame. Stops on the first difference in the program, and says what differs.
//!
//! ```text
//! cargo run --release --example shadow -- <script.csl> [--crtc 0-4] [--model 6128plus]
//!     [--seconds N] [--chunk T-states] [--shots dir] [--explain] [--explain-at seconds]
//!     [--locate seconds] [--precision nop|auto] [--screens dir]
//! ```
//!
//! `--precision auto` compares the auto precision instead, which owes the picture of the
//! ticks in every frame.
//!
//! The picture of the second is made a character at a time: the two machines
//! must run the same program (the same state but for what only the picture reads, the same
//! RAM), and the frames whose picture differs are counted, not refused. `--shots dir` saves
//! them, the reference's and the other's side by side in one PNG, one per run of such frames:
//! the screens that need more than the precision of a NOP.
//!
//! `--screens dir` tells the frames apart by the screen they belong to, the last one the script or
//! its program took a picture of (Shaker's are named as its site does): `<script>.tsv` has a line
//! per screen with a difference, and the frame that differs most is saved, the reference's, the
//! other's and in white the pixels that differ, one above the other.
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
use bemu::psg::AudioConfig;
use std::time::Instant;

fn main() {
    let mut script = None;
    let mut crtc: Option<u8> = None;
    let mut model: Option<CpcModel> = None;
    let mut seconds: Option<f64> = None;
    let mut from = 0.0f64;
    let mut chunk = 4000usize;
    let mut precision = Precision::Nop;
    let mut shots: Option<std::path::PathBuf> = None;
    let mut screens: Option<Screens> = None;
    let mut explain = false;
    let mut explain_at: Option<f64> = None;
    let mut locate: Option<f64> = None;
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
            "--screens" => screens = Some(Screens::new(value("a directory").into())),
            "--explain" => explain = true,
            "--explain-at" => explain_at = Some(value("a number").parse().expect("seconds")),
            "--precision" => precision = value("nop or auto").parse().expect("a precision"),
            "--locate" => locate = Some(value("a number").parse().expect("seconds")),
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
        if let Some(module) = shaker_module(&script) {
            runner.set_module(module);
        }
        runner.start_file(&script).expect("the script starts");
        // (it goes to the machines the script builds after this one)
        runner.motherboard_mut().set_audio_output(Some(AudioConfig::stereo(44_100)));
        runner
    };
    let mut reference = runner(Precision::Ga, "ga");
    let mut stepped = runner(precision, precision.name());

    let started = Instant::now();
    let (mut chunks, mut frames) = (0u64, 0u64);
    // (at the precision of a NOP: the frames whose picture differs, and the runs of them)
    let (mut other_pictures, mut runs, mut in_a_run) = (0u64, 0u64, false);
    let (mut samples, mut loud) = (0usize, 0usize);
    if let Some(dir) = &shots {
        std::fs::create_dir_all(dir).expect("the directory of the shots");
    }
    reference.monitor_mut().log_beam();
    stepped.monitor_mut().log_beam();
    let mut lines = 0usize;
    let ended = loop {
        // (a script may build its machine again: the runner keeps its precision)
        let at = reference.elapsed_us() as f64 / 1e6;
        if locate.is_some_and(|from| at >= from) {
            // the script goes on, an instruction at a time, until the two monitors have
            // another picture in progress: the instruction that painted it
            for _ in 0..2_000_000 {
                let (before, pc) = (reference.motherboard().crtc_counters(), reference.motherboard().cpu().pc());
                let opcode: String = (0..4)
                    .map(|at| format!("{:02X}", reference.motherboard().read_byte(pc.wrapping_add(at))))
                    .collect();
                reference.advance(1).expect("the reference runs");
                stepped.advance(1).expect("the stepped machine runs");
                let (a, b) = (reference.monitor_mut().image_in_progress().clone(), stepped.monitor_mut().image_in_progress().clone());
                if a != b {
                    let first = a.enumerate_pixels().find(|(x, y, pixel)| b.get_pixel(*x, *y) != *pixel);
                    println!(
                        "{name}: at {:.6} s, after pc &{pc:04X} ({opcode}) at C4 {} C9 {} C0 {}: the monitors differ, first at {:?}; \
                         R {:?}; then pc &{:04X} / &{:04X}, T-state {} / {}, precision {} / {}",
                        reference.elapsed_us() as f64 / 1e6,
                        before.vcc,
                        before.vlc,
                        before.hcc,
                        first.map(|(x, y, _)| (x, y)),
                        &reference.motherboard().crtc_registers()[..10],
                        reference.motherboard().cpu().pc(),
                        stepped.motherboard().cpu().pc(),
                        reference.motherboard().t_state_counter().value(),
                        stepped.motherboard().t_state_counter().value(),
                        reference.motherboard().precision_shown(),
                        stepped.motherboard().precision_shown(),
                    );
                    return;
                }
            }
            println!("{name}: the monitors stay alike");
            return;
        }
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
        let [sound, other_sound] = if frame {
            [&mut reference, &mut stepped].map(|runner| runner.motherboard_mut().take_audio_samples())
        } else {
            Default::default()
        };
        // (the lines of the two monitors: where each starts, its sync, how far it is pulled; and
        // where the beam is)
        let [beam, other_beam] =
            [&mut reference, &mut stepped].map(|runner| {
                let monitor = runner.monitor_mut();
                (monitor.take_beam_log(), monitor.beam())
            });
        lines += beam.0.len();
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
        if beam != other_beam {
            let first = beam.0.iter().zip(&other_beam.0).find(|(a, b)| a != b);
            fail(format!("the monitor's lines, first {first:?}"));
        }
        if at >= from {
            let (a, b) = (reference.motherboard(), stepped.motherboard());
            if a.state_parts_without_pixels() != b.state_parts_without_pixels() {
                let (of_a, of_b) = (a.state_parts_without_pixels(), b.state_parts_without_pixels());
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
                // (every sample, to the bit)
                if sound != other_sound {
                    fail("the sound".to_string());
                }
                samples += sound.len();
                loud += sound.windows(3).filter(|window| window[0] != window[2]).count();
                let same = reference.last_frame() == stepped.last_frame();
                if let (Some(screens), Some(a), Some(b)) =
                    (&mut screens, reference.last_frame(), stepped.last_frame())
                {
                    let log = reference.log();
                    let entries = log.entries();
                    let picture = entries.iter().rev().find_map(|entry| entry.picture.as_ref());
                    let screen = picture.and_then(|(file, _)| file.file_stem());
                    let screen = screen.map_or("start".into(), |stem| stem.to_string_lossy());
                    screens.frame(&screen, at, a, b);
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
    println!("{name}: {lines} lines of the monitor alike, to the tick");
    if let Some(screens) = &screens {
        screens.save(&name);
    }
    let emulated = reference.elapsed_us() as f64 / 1e6;
    let board = stepped.motherboard();
    println!(
        "{name}: alike for {emulated:.1} s ({frames} frames, {chunks} comparisons; {ended}); \
         {:.1} % of the T-states by the short cuts, {:.1} % in quiet quarters; {:.0} s",
        100.0 * board.quarters_run() as f64 / board.t_state_counter().value().max(1) as f64,
        100.0 * board.quiet_quarters_run() as f64 / board.t_state_counter().value().max(1) as f64,
        started.elapsed().as_secs_f64(),
    );
    println!(
        "{name}: the same program, the same sound ({samples} samples, {:.0} % of them \
         moving); {other_pictures} frames of {frames} with another picture ({:.1} %), in {runs} runs",
        100.0 * loud as f64 / samples.max(1) as f64,
        100.0 * other_pictures as f64 / frames.max(1) as f64,
    );
}

/// The module of Shaker the script `path` plays (`SHAKER-A-0.CSL`): its screens then have the
/// names of its site.
fn shaker_module(path: &str) -> Option<char> {
    let stem = std::path::Path::new(path).file_stem()?.to_str()?.strip_prefix("SHAKER-")?;
    stem.chars().next()
}

/// The frames of a script by screen, and for each how the two pictures differ (`--screens`).
struct Screens {
    dir: std::path::PathBuf,
    /// In the order they are first shown.
    seen: Vec<Screen>,
}

/// See [`Screens`].
struct Screen {
    name: String,
    /// When it is first shown (s).
    from: f64,
    frames: u32,
    differing: u32,
    /// The frame that differs most: when, how many pixels, the two pictures.
    worst: Option<(f64, usize, image::RgbImage, image::RgbImage)>,
}

impl Screens {
    fn new(dir: std::path::PathBuf) -> Self {
        std::fs::create_dir_all(&dir).expect("the directory of the screens");
        Self { dir, seen: Vec::new() }
    }

    /// The frame `a` of the reference and `b` of the other machine, shown at `at` on `name`.
    fn frame(&mut self, name: &str, at: f64, a: &image::RgbImage, b: &image::RgbImage) {
        let known = self.seen.iter().rposition(|screen| screen.name == name);
        let known = known.unwrap_or_else(|| {
            let name = name.to_owned();
            self.seen.push(Screen { name, from: at, frames: 0, differing: 0, worst: None });
            self.seen.len() - 1
        });
        let screen = &mut self.seen[known];
        screen.frames += 1;
        if a == b {
            return;
        }
        screen.differing += 1;
        let pixels = a.pixels().zip(b.pixels()).filter(|(a, b)| a != b).count();
        if screen.worst.as_ref().is_none_or(|(_, most, ..)| pixels > *most) {
            screen.worst = Some((at, pixels, a.clone(), b.clone()));
        }
    }

    fn save(&self, script: &str) {
        let mut table = "screen\tfrom_s\tframes\tdiffering\tpixels\tlines\tat_s\n".to_owned();
        for screen in &self.seen {
            let Some((at, pixels, a, b)) = &screen.worst else { continue };
            let (width, height) = a.dimensions();
            let mut all = image::RgbImage::new(width, height * 3);
            image::imageops::replace(&mut all, a, 0, 0);
            image::imageops::replace(&mut all, b, 0, height.into());
            let mut lines = 0;
            for y in 0..height {
                let differ = |x: &u32| a.get_pixel(*x, y) != b.get_pixel(*x, y);
                let mut any = false;
                for x in (0..width).filter(differ) {
                    all.put_pixel(x, 2 * height + y, image::Rgb([255; 3]));
                    any = true;
                }
                lines += u32::from(any);
            }
            let Screen { name, from, frames, differing, .. } = screen;
            all.save(self.dir.join(format!("{script}-{name}.png"))).expect("a screen");
            table += &format!("{name}\t{from:.2}\t{frames}\t{differing}\t{pixels}\t{lines}\t{at:.2}\n");
        }
        std::fs::write(self.dir.join(format!("{script}.tsv")), table).expect("the table of the screens");
    }
}

/// A frame of the two boards an instruction at a time: the instructions whose ticks show
/// another colour (`<<<`), after the writes to the Gate Array and to the CRTC that came just
/// before them.
fn explained(reference: &mut bemu::motherboard::Motherboard, other: &mut bemu::motherboard::Motherboard) {
    reference.watch_io_writes(true);
    let mut recent: std::collections::VecDeque<(bool, String)> = Default::default();
    let (mut shown, mut differing_instructions) = (0, 0u32);
    let frames = std::env::var("FRAMES").ok().and_then(|frames| frames.parse().ok()).unwrap_or(1);
    let end = reference.t_state_counter().value() + frames * 312 * 64 * 4;
    while reference.t_state_counter().value() < end {
        let (before, pc) = (reference.crtc_counters(), reference.cpu().pc());
        let (mode, asked) = (reference.ga_mode(), reference.ga_next_mode());
        let palette = reference.ga_palette();
        // (the instruction's bytes, as its memory is before it runs)
        let opcode: String = (0..4).map(|at| format!("{:02X}", reference.read_byte(pc.wrapping_add(at)))).collect();
        let expected = reference.execute_next_opcode();
        let got = other.execute_next_opcode();
        if expected.len() != got.len() {
            println!("  pc &{pc:04X}: {} ticks on the ticks, {} with the short cuts", expected.len(), got.len());
        }
        let differing: Vec<usize> =
            (0..expected.len().min(got.len())).filter(|&tick| expected[tick] != got[tick]).collect();
        let writes: Vec<String> = reference
            .take_io_writes()
            .filter(|(port, _)| port & 0x8000 == 0 || port & 0x4000 == 0)
            .map(|(port, value)| format!("&{port:04X}<-&{value:02X}"))
            .collect();
        let registers = reference.crtc_registers();
        let line = format!(
            "  C4 {:2} C9 {:2} C0 {:2} pc &{pc:04X} ({}) {:2} ticks, mode {mode} (asked {asked}), R0 {} R1 {} R2 {} \
             R3 {} R6 {} R8 {}: {}",
            before.vcc,
            before.vlc,
            before.hcc,
            opcode,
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
            // (the last instructions, and the last that wrote to a port before them)
            let wrote = !writes.is_empty();
            recent.push_back((wrote, line));
            while recent.len() > 9 {
                let oldest = recent.iter().position(|(wrote, _)| !wrote).unwrap_or(0);
                recent.remove(oldest.min(recent.len() - 4));
            }
            continue;
        }
        differing_instructions += 1;
        if shown < 24 {
            shown += 1;
            for (_, line) in recent.drain(..) {
                println!("{line}");
            }
            let inks: Vec<String> = palette
                .iter()
                .zip(reference.ga_palette())
                .enumerate()
                .filter(|(_, (before, after))| **before != *after)
                .map(|(pen, (before, after))| format!("pen {pen}: &{before:02X}->&{after:02X}"))
                .collect();
            // the ticks around those that differ, a letter per colour, and under
            // them the syncs the reference sent (`h`, `v`, `b` for both)
            let from = differing[0].saturating_sub(12);
            let to = (differing[differing.len() - 1] + 13).min(expected.len().min(got.len()));
            let mut letters: Vec<RgbLevels> = Vec::new();
            let mut colours = |ticks: &[(RgbLevels, Sync)]| -> String {
                (from..to)
                    .map(|tick| {
                        let levels = ticks[tick].0;
                        let at = letters.iter().position(|known| *known == levels).unwrap_or_else(|| {
                            letters.push(levels);
                            letters.len() - 1
                        });
                        (b'A' + at as u8 % 26) as char
                    })
                    .collect()
            };
            let (ga, nop) = (colours(&expected), colours(&got));
            let syncs = |ticks: &[(RgbLevels, Sync)]| -> String {
                (from..to)
                    .map(|tick| match ticks[tick].1 {
                        Sync { hsync: true, vsync: true } => 'b',
                        Sync { hsync: true, .. } => 'h',
                        Sync { vsync: true, .. } => 'v',
                        _ => ' ',
                    })
                    .collect()
            };
            let (ga_syncs, nop_syncs) = (syncs(&expected), syncs(&got));
            println!("{line}  <<< ticks {differing:?} {inks:?}");
            println!("      from tick {from}:");
            println!("      ga   {ga}");
            println!("      nop  {nop}");
            println!("      sync {ga_syncs}");
            if nop_syncs != ga_syncs {
                println!("      nop  {nop_syncs}");
            }
            let legend: Vec<String> = letters
                .iter()
                .enumerate()
                .map(|(at, levels)| format!("{} {levels:?}", (b'A' + at as u8 % 26) as char))
                .collect();
            println!("      {}; inks {:02X?}", legend.join(", "), reference.ga_palette());
        }
    }
    println!("  {differing_instructions} instructions of the frame with another colour");
}
