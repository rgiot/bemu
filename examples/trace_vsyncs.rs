//! After a CSL script, the length of each frame, from a VSYNC of the CRTC to the next, as the
//! debugger's counters `VSYNC_NOPS_LAST` and `VSYNC_LINES_LAST` measure it: those alike in a row
//! on one line, with the number of the first.
//! `trace_vsyncs <script.csl> [<frames>] [ctm|gt65]`
use bemu::csl_runner::CslRunner;
use bemu::debug_server::DebugServer;
use bemu::frame::run_frame;
use bemu::monitor::{AnyMonitor, GreenMonitor, Monitor};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a script");
    let count: usize = args
        .next()
        .and_then(|count| count.parse().ok())
        .unwrap_or(256);
    let mut monitor: Box<dyn AnyMonitor> = match args.next().as_deref() {
        Some("gt65") => Box::new(GreenMonitor::default()),
        _ => Box::new(Monitor::default()),
    };
    let shots = std::env::temp_dir().join(format!("bemu_trace_vsyncs_{}", std::process::id()));
    let mut runner = CslRunner::new(shots.to_str().expect("a path in UTF-8"));
    let text = std::fs::read_to_string(&path).expect("the script");
    let base = std::path::Path::new(&path)
        .parent()
        .expect("its folder")
        .to_path_buf();
    runner.run_text(&text, &base).expect("the script runs");

    let motherboard = runner.motherboard_mut();
    println!(
        "CRTC {:?}, {:?}",
        motherboard.crtc_type(),
        motherboard.model()
    );
    let mut debugger = DebugServer::with_requests(std::sync::mpsc::channel().1);
    debugger.set_counting_vsyncs(true, motherboard);
    // each frame is told with its place, whatever the number the debugger keeps
    let mut run = (0, None);
    let mut seen = 0;
    let mut turns = 0;
    while seen < count && turns < 4 * count {
        run_frame(
            motherboard,
            &mut *monitor,
            Some(&mut debugger),
            None,
            4 * 40_000,
        );
        turns += 1;
        let frames = debugger.vsync_frames();
        assert!(frames.len() < 4096, "more frames than the debugger keeps");
        for frame in frames.iter().skip(seen) {
            if run.1.is_some_and(|before| before != *frame) {
                print_run(seen, run);
                run.0 = 0;
            }
            run = (run.0 + 1, Some(*frame));
            seen += 1;
        }
    }
    print_run(seen, run);
}

fn print_run(end: usize, (times, frame): (usize, Option<bemu::debug_server::VsyncFrame>)) {
    if let Some(frame) = frame {
        println!("frame {:>5}: {times:>5} x {}", end - times, frame.told());
    }
}
