//! Measures for reverse debugging: how fast the machine runs headless (the replay), how many
//! 16K banks a frame writes, and how small they get XOR'd against the previous frame then
//! zstd-compressed. `cargo test --release --test rewind_measure -- --ignored --nocapture`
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
