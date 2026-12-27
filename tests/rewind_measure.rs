//! Measures for reverse debugging: how fast the machine runs headless (the replay), how many
//! 16K banks a frame writes, and how small they get XOR'd against the previous frame then
//! zstd-compressed. `cargo test --release --test it rewind_measure:: -- --ignored --nocapture`
use bemu::csl_runner::CslRunner;

const FRAME_T: usize = 312 * 64 * 4;

fn measure(name: &str, dir: &str, csl: &str, frames: usize) {
    let mut r = CslRunner::new(std::env::temp_dir().join("bemu_rewind_measure"));
    r.run_text(csl, concat!(env!("CARGO_MANIFEST_DIR"), "/validation/demos/").to_owned() + dir)
        .unwrap();
    let mb = r.motherboard_mut();
    mb.set_video(false);
    let mut previous = mb.ram_dump();
    let (mut dirty, mut raw, mut packed, mut busy_frames) = (0usize, 0usize, 0usize, 0usize);
    let mut run = std::time::Duration::ZERO;
    for _ in 0..frames {
        let start = std::time::Instant::now();
        let end = mb.t_state_counter().value() + FRAME_T;
        while mb.t_state_counter().value() < end {
            mb.execute_next_opcode_no_video();
        }
        run += start.elapsed();
        let ram = mb.ram_dump();
        let mut n = 0;
        for (bank, (now, before)) in ram.chunks(0x4000).zip(previous.chunks(0x4000)).enumerate() {
            let _ = bank;
            if now != before {
                n += 1;
                let xor: Vec<u8> = now.iter().zip(before).map(|(a, b)| a ^ b).collect();
                raw += 0x4000;
                packed += zstd::bulk::compress(&xor, 1).unwrap().len();
            }
        }
        dirty += n;
        busy_frames += usize::from(n > 0);
        previous = ram;
    }
    println!(
        "{name}: {:.0} frames/s headless ({:.1}x real time); {:.2} dirty banks/frame ({busy_frames}/{frames} frames write), {:.0} KB/s raw, {:.1} KB/s XOR+zstd1, RAM {}K",
        frames as f64 / run.as_secs_f64(),
        frames as f64 / run.as_secs_f64() / 50.08,
        dirty as f64 / frames as f64,
        raw as f64 / frames as f64 * 50.0 / 1024.0,
        packed as f64 / frames as f64 * 50.0 / 1024.0,
        previous.len() / 1024
    );
}

#[test]
#[ignore = "a measure, slow"]
fn rewind_measures() {
    measure("dtc", "dtc", "csl_version 1.4\ncrtc_select 0\nreset\nwait 6000000\ndisk_insert 'dtc.dsk'\nkey_delay 70000 70000 400000\nkey_output 'RUN\"-DTC\"\\(RET)'\nwait 10000000\n", 500);
    measure("stillrising", "stillrising", "csl_version 1.4\ncrtc_select 1\nreset\nwait 3000000\ndisk_insert 'stillrising.dsk'\nkey_delay 70000 70000 400000\nkey_output 'RUN\"-RISING\"\\(RET)'\nwait 24000000\n", 500);
    measure("basic", ".", "csl_version 1.4\ncrtc_select 0\nreset\nwait 3000000\nkey_delay 70000 70000 400000\nkey_output '10 MODE 1:FOR I=1 TO 1000:PRINT I;:A$=A$+\"X\":NEXT:GOTO 10\\(RET)RUN\\(RET)'\nwait 4000000\n", 500);
}

/// What keeping the past costs a frame on a demo, the machine run as the frontend runs it
/// (the video drawn on the monitor): the checkpoint before each frame, the end of the run told,
/// the picture kept, against the frame's own emulation. After `load` T-states of loading.
fn timeline_cost(name: &str, dir: &str, csl: &str, three_and_half: bool, load: usize, frames: usize) {
    // the machines are big values: more than a test thread's 2 MB stack (optimised, it overflows)
    let (name, dir, csl) = (name.to_owned(), dir.to_owned(), csl.to_owned());
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || timeline_cost_on(&name, &dir, &csl, three_and_half, load, frames))
        .unwrap()
        .join()
        .unwrap();
}

fn timeline_cost_on(name: &str, dir: &str, csl: &str, three_and_half: bool, load: usize, frames: usize) {
    use bemu_commands::debugger::rewind::Timeline;
    use std::time::{Duration, Instant};
    let mut r = CslRunner::new(std::env::temp_dir().join("bemu_rewind_measure"));
    if three_and_half {
        r.set_drive_kind(0, bemu::fdc::DriveKind::ThreeAndHalfInch);
    }
    r.start_text(&format!("{csl}wait 1000000000\n"), concat!(env!("CARGO_MANIFEST_DIR"), "/validation/demos/").to_owned() + dir)
        .unwrap();
    while r.motherboard().t_state_counter().value() < load {
        r.advance(load).unwrap();
    }
    let mut timeline = Timeline::default();
    let (mut emulation, mut checkpoint, mut ran, mut picture) = (Duration::ZERO, Duration::ZERO, Duration::ZERO, Duration::ZERO);
    let mut slowest = (Duration::ZERO, 0);
    let mut over = 0;
    let mut minute = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    for frame in 0..frames {
        if frame > 0 && frame % 3000 == 0 {
            let (emulated, past, worst) = std::mem::take(&mut minute);
            println!(
                "{name} minute {}: the past {:.2}% of the emulation, slowest checkpoint {:.2} ms; past {:.1} MB",
                frame / 3000,
                100.0 * past.as_secs_f64() / emulated.as_secs_f64(),
                worst.as_secs_f64() * 1000.0,
                timeline.bytes() as f64 / (1 << 20) as f64,
            );
        }
        let before = (checkpoint, ran, picture, emulation);
        let t = Instant::now();
        timeline.begin_run(r.motherboard_mut());
        let spent = t.elapsed();
        checkpoint += spent;
        if spent > slowest.0 {
            slowest = (spent, frame);
        }
        over += usize::from(spent > Duration::from_millis(2));
        let t = Instant::now();
        while !matches!(r.advance(usize::MAX).unwrap(), bemu::csl_runner::Progress::Frame) {}
        emulation += t.elapsed();
        let t = Instant::now();
        timeline.ran(r.motherboard());
        ran += t.elapsed();
        let t = Instant::now();
        let at = r.motherboard().t_state_counter().value();
        let frame_shown = r.last_frame().unwrap();
        timeline.keep_picture(at, frame_shown.as_raw(), frame_shown.width() as usize, frame_shown.height() as usize);
        picture += t.elapsed();
        minute.0 += emulation - before.3;
        minute.1 += (checkpoint + ran + picture) - (before.0 + before.1 + before.2);
        minute.2 = minute.2.max(spent);
    }
    if let Ok(dir) = std::env::var("SHOTS") {
        r.last_frame().unwrap().save(format!("{dir}/{}.png", name.replace(' ', "_"))).unwrap();
    }
    let ms = |d: Duration| d.as_secs_f64() * 1000.0 / frames as f64;
    let (count, bytes) = timeline.pictures();
    println!(
        "{name}: a frame {:.2} ms emulated; the past {:.3} ms (checkpoint {:.3}, run end {:.3}, picture {:.3}) = {:.1}%; slowest checkpoint {:.2} ms (frame {}), {over} over 2 ms; past {:.1} MB, {count} pictures {:.0} KB",
        ms(emulation),
        ms(checkpoint + ran + picture),
        ms(checkpoint),
        ms(ran),
        ms(picture),
        100.0 * (checkpoint + ran + picture).as_secs_f64() / emulation.as_secs_f64(),
        slowest.0.as_secs_f64() * 1000.0,
        slowest.1,
        timeline.bytes() as f64 / (1 << 20) as f64,
        bytes as f64 / 1024.0,
    );
}

/// How many frames the cost is measured on: `FRAMES`, 5 minutes by default.
fn cost_frames() -> usize {
    std::env::var("FRAMES").ok().and_then(|f| f.parse().ok()).unwrap_or(15_000)
}

#[test]
#[ignore = "a measure, slow"]
fn timeline_cost_stillrising() {
    let frames = cost_frames();
    timeline_cost("stillrising", "stillrising", "csl_version 1.4\ncrtc_select 1\nreset\nwait 3000000\ndisk_insert 'stillrising.dsk'\nkey_delay 70000 70000 400000\nkey_output 'RUN\"-RISING\"\\(RET)'\n", false, 24_000_000 * 4, frames);
}

#[test]
#[ignore = "a measure, slow"]
fn timeline_cost_can_robots_take_control() {
    let frames = cost_frames();
    timeline_cost("can robots take control", "can_robots_take_control", "csl_version 1.4\ncrtc_select 0\nreset\nwait 3000000\ndisk_insert 'crtc_final.zip#post_revision/3_5_inches/crtc_3_5_i.dsk'\nkey_delay 70000 70000 400000\nkey_output 'RUN\"CRTC\"\\(RET)'\n", true, 30_000_000 * 4, frames);
}

#[test]
#[ignore = "a measure, slow"]
fn timeline_cost_batman_forever() {
    let frames = cost_frames();
    timeline_cost("batman forever", "batman", "csl_version 1.4\ncrtc_select 0\nkey_delay 70000 70000 400000\nreset\nwait 3000000\ndisk_insert 'batman_forever.zip#Batman Forever (One disk version).dsk'\nkey_output 'RUN\"DISC\"\\(RET)'\nwait 8000000\nkey_output ' '\n", true, 20_000_000 * 4, frames);
}
