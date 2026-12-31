//! After a CSL script, the length of each frame, from a VSYNC of the CRTC to the next, as the
//! debugger's counters `VSYNC_NOPS_ELAPSED` and `VSYNC_LINES_ELAPSED` measure it: those alike in a
//! row on one line, with the number of the first. Any other counter reset at the VSYNC may be given
//! after them, as the monitor's `counter new` takes it.
//! `trace_vsyncs <script.csl> [<frames>] [ctm|gt65] ["<name> on <trigger> reset vsync"]...`
use bemu::csl_runner::CslRunner;
use bemu::debug_server::DebugServer;
use bemu::frame::run_frame;
use bemu::monitor::{AnyMonitor, GreenMonitor, Monitor};
use bemu_debug::counters::{CounterBank, CounterId, VSYNC_LINES_ELAPSED, VSYNC_NOPS_ELAPSED};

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
    let ids = debugger.change_counters(motherboard, |bank| {
        let mut ids = vec![VSYNC_NOPS_ELAPSED, VSYNC_LINES_ELAPSED];
        ids.iter().for_each(|id| bank.start(*id));
        ids.extend(args.map(|text| bank.define_as(&text).expect("a counter")));
        ids
    });
    // the frames are read as they come: the bank keeps the last ones only
    let mut run: (usize, Vec<u64>) = (0, Vec::new());
    let (mut seen, mut turns) = (0, 0);
    while seen < count && turns < 4 * count {
        run_frame(
            motherboard,
            &mut *monitor,
            Some(&mut debugger),
            None,
            4 * 40_000,
        );
        turns += 1;
        let bank = debugger.counter_bank();
        let measured = bank.resets(ids[0]).len();
        assert!(measured < 4096, "more frames than the debugger keeps");
        for frame in seen..measured {
            let had: Vec<u64> = ids
                .iter()
                .map(|id| bank.resets(*id).nth(frame).unwrap_or(0))
                .collect();
            if had != run.1 {
                print_run(bank, &ids, frame, &run);
                run = (0, had);
            }
            run.0 += 1;
        }
        seen = measured;
    }
    print_run(debugger.counter_bank(), &ids, seen, &run);
}

fn print_run(bank: &CounterBank, ids: &[CounterId], end: usize, (times, had): &(usize, Vec<u64>)) {
    if *times > 0 {
        let told: Vec<_> = ids
            .iter()
            .zip(had)
            .map(|(id, value)| format!("{} {value}", bank.name(*id)))
            .collect();
        println!("frame {:>5}: {times:>5} x {}", end - times, told.join(", "));
    }
}
