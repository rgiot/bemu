//! `probe_beam_jumps <file.sna|script.csl> <frames> <outdir> [threshold]`: plays the snapshot (or
//! script), then for the next frames logs where each monitor line starts and reports the lines
//! whose start moves by more than `threshold` ticks (default 8) from the line before, or whose
//! picture offset jumps: a beam cannot teleport. The frames with jumps are saved in `outdir`.
use bemu::chip::Chip;
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let input = a.next().expect("file");
    let frames: usize = a.next().and_then(|s| s.parse().ok()).unwrap_or(50);
    let out = a.next().unwrap_or_else(|| "/tmp/beam_jumps".into());
    let threshold: i64 = a.next().and_then(|s| s.parse().ok()).unwrap_or(8);
    let crtc = std::env::var("CRTC").unwrap_or_else(|_| "0".into());
    std::fs::create_dir_all(&out).unwrap();
    let mut runner = CslRunner::new(&out);
    if input.ends_with(".sna") {
        runner
            .run_text(&format!("csl_version 1.0\ncrtc_select {crtc}\nreset\nwait 1000000\n"), ".")
            .unwrap();
        bemu::snapshot::load_sna(runner.motherboard_mut(), &input).expect("load sna");
    } else {
        runner.run_text(&std::fs::read_to_string(&input).unwrap(), ".").unwrap();
    }
    let skip: u64 = std::env::var("SKIP").ok().and_then(|s| s.parse().ok()).unwrap_or(1_000_000);
    runner.run_text(&format!("csl_version 1.0\nwait {skip}\n"), ".").unwrap();
    runner.monitor_mut().log_beam();
    runner.monitor_mut().take_beam_log();
    // ALL=a-b prints every line a to b of frame ALL_FRAME (default 1)
    let all_frame: usize = std::env::var("ALL_FRAME").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut prev: Option<bemu_core::monitor::BeamLine> = None;
    let mut total = 0;
    for f in 0..frames {
        runner.run_text("csl_version 1.0\nwait 19968\n", ".").unwrap();
        let log = runner.monitor_mut().take_beam_log();
        let mut jumps = vec![];
        for l in log {
            if let Some(p) = prev {
                let period = l.start as i64 - p.start as i64;
                // the picture's left edge moves by the start's move minus the offset's
                let moved = (period - 1024) - i64::from(l.shift - p.shift);
                let range = std::env::var("ALL").ok().and_then(|r| {
                    let (a, b) = r.split_once('-')?;
                    Some(a.parse::<usize>().ok()?..=b.parse::<usize>().ok()?)
                });
                let shown = match &range {
                    Some(r) => f == all_frame && r.contains(&l.line),
                    None => l.line > p.line && l.line < 300 && moved.abs() > threshold,
                };
                if shown {
                    jumps.push(format!(
                        "  line {:3}: moved {:+4} (period {:5}, shift {:+3}->{:+3}, sync {} pulse {:3} at x {:4} locked {} err {:+5})",
                        l.line, moved, period, p.shift, l.shift, l.on_sync, l.pulse, l.x_before, l.locked, l.error
                    ));
                }
            }
            prev = Some(l);
        }
        if !jumps.is_empty() {
            total += 1;
            println!("frame {f}: {} jumps", jumps.len());
            let cap = if std::env::var("ALL").is_ok() { usize::MAX } else { 12 };
            for j in jumps.iter().take(cap) {
                println!("{j}");
            }
            if let Some(img) = runner.last_frame() {
                img.save(format!("{out}/frame{f:03}.png")).unwrap();
            }
        }
    }
    let _ = runner.motherboard_mut().crtc().vsync();
    println!("{total} of {frames} frames with jumps");
}
