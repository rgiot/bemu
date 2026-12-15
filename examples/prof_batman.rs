//! Batman Forever (3.5") in the demo, for profiling. `make OUT.sna`: plays the script to 60 s
//! (timing each second) and saves the machine. `run IN.sna [seconds]`: the disc in again, the
//! snapshot loaded, `seconds` emulated in `measure` (for callgrind's --toggle-collect).
use bemu::csl_runner::{CslRunner, Progress};
use bemu::fdc::DriveKind;
use std::time::Instant;

const DIR: &str = "validation/demos/batman";

#[inline(never)]
fn measure(runner: &mut CslRunner, until_us: u64) -> usize {
    let mut frames = 0;
    let rate = std::env::var("AUDIO").ok().map(|r| r.parse::<u32>().expect("a rate"));
    let mut audio_on = false;
    while runner.elapsed_us() < until_us {
        if let (Some(rate), false) = (rate, audio_on) {
            if runner.elapsed_us() > 1000 {
                runner.motherboard_mut().set_audio_output(Some(bemu::psg::AudioConfig::stereo(rate)));
                audio_on = true;
            }
        }
        if audio_on && runner.motherboard().psg().pending_samples() > 4096 {
            runner.motherboard_mut().take_audio_samples();
        }
        match runner.advance(80_000).expect("plays") {
            Progress::Frame => frames += 1,
            Progress::Running => {},
            Progress::Done(_) => break
        }
    }
    frames
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut runner = CslRunner::new(std::env::temp_dir().join("prof_batman"));
    runner.set_drive_kind(0, DriveKind::ThreeAndHalfInch);
    match args[0].as_str() {
        "make" => {
            runner.start_file(format!("{DIR}/batman_35.csl")).expect("script");
            for second in 1..=60u64 {
                let start = Instant::now();
                measure(&mut runner, second * 1_000_000);
                println!("{second:3} s: {:.2}x real time", 1.0 / start.elapsed().as_secs_f64());
            }
            bemu::snapshot::save_sna(runner.motherboard(), &args[1]).expect("save");
        },
        _ => {
            let script = format!(
                "csl_version 1.4\ndisk_insert 'batman_forever.zip#Batman Forever (One disk version).dsk'\nsnapshot_load '{}'\nwait 600000000\n",
                std::fs::canonicalize(&args[1]).unwrap().display()
            );
            runner.start_text(&script, DIR).expect("script");
            let seconds: u64 = args.get(2).map_or(3, |s| s.parse().unwrap());
            // the snapshot brings its own clock back: count from it
            while runner.elapsed_us() < 1_000_000 {
                runner.advance(1_000).expect("plays");
            }
            let from = runner.elapsed_us();
            let start = Instant::now();
            let frames = measure(&mut runner, from + seconds * 1_000_000);
            let wall = start.elapsed().as_secs_f64();
            println!("{frames} frames in {seconds} s emulated, {wall:.2} s wall: {:.2}x real time", seconds as f64 / wall);
        }
    }
}
