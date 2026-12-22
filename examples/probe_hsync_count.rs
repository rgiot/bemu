//! After a CSL script: the CRTC HSYNC pulses, lines and characters counted between consecutive
//! VSYNC rises (`<frames>` frames), to compare with CPCSyntaxError's `CPCSE_VSYNC_TRACE`.
//! `probe_hsync_count <script.csl> <frames>`
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let path = a.next().expect("script");
    let frames: usize = a.next().unwrap().parse().unwrap();
    let mut runner = CslRunner::new("/tmp/probe_hsync_count_shots");
    let text = std::fs::read_to_string(&path).unwrap();
    let base = std::path::Path::new(&path).parent().unwrap().to_path_buf();
    runner.run_text(&text, &base).expect("csl");
    let mb = runner.motherboard_mut();
    let (mut vs, mut hs) = (mb.crtc_vsync(), mb.crtc_hsync());
    let (mut hsyncs, mut lines, mut last_c0) = (0u32, 0u32, mb.crtc_counters().hcc);
    let mut ticks = 0u64;
    let mut frame_start: Option<u64> = None;
    let mut seen = 0;
    while seen < frames {
        mb.tick();
        ticks += 1;
        let c = mb.crtc_counters();
        let (hsync, vsync) = (mb.crtc_hsync(), mb.crtc_vsync());
        if hsync && !hs {
            hsyncs += 1;
        }
        if c.hcc != last_c0 && c.hcc == 0 {
            lines += 1;
        }
        last_c0 = c.hcc;
        hs = hsync;
        if vsync && !vs {
            if let Some(start) = frame_start {
                println!(
                    "frame {} us, {} HSYNC pulses, {} line wraps",
                    (ticks - start) / 16,
                    hsyncs,
                    lines
                );
                seen += 1;
            }
            frame_start = Some(ticks);
            hsyncs = 0;
            lines = 0;
        }
        vs = vsync;
    }
}
