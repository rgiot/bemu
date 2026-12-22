//! After a CSL script: the length (characters) of each CRTC line over `<us>` microseconds, with
//! the time its first character starts, C4 and C9, runs of identical lengths merged.
//! `probe_line_lengths <script.csl> <us>`
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let path = a.next().expect("script");
    let us: u64 = a.next().unwrap().parse().unwrap();
    let mut runner = CslRunner::new("/tmp/probe_line_lengths_shots");
    let text = std::fs::read_to_string(&path).unwrap();
    let base = std::path::Path::new(&path).parent().unwrap().to_path_buf();
    runner.run_text(&text, &base).expect("csl");
    let mb = runner.motherboard_mut();
    let mut ticks = 0u64;
    let mut last_c0 = mb.crtc_counters().hcc;
    let mut line_start = 0u64;
    let mut lengths: Vec<(u64, u64, u8, u8)> = Vec::new(); // start us, chars, c4, c9
    let mut c4c9 = (mb.crtc_counters().vcc, mb.crtc_counters().vlc);
    let show = std::env::var("REGS").is_ok();
    let mut vs_prev = mb.crtc_vsync();
    let mut regs = [
        mb.crtc_regs_r(0),
        mb.crtc_regs_r(1),
        mb.crtc_regs_r(2),
        mb.crtc_regs_r(3),
    ];
    while ticks / 16 < us {
        mb.tick();
        ticks += 1;
        let c = mb.crtc_counters();
        let vsync = mb.crtc_vsync();
        if vsync != vs_prev {
            println!(
                "  VSYNC {} at t={}.{:02} C0={} C4={} C9={}",
                if vsync { "rise" } else { "fall" },
                ticks / 16,
                ticks % 16,
                c.hcc,
                c.vcc,
                c.vlc
            );
            vs_prev = vsync;
        }
        if show {
            let now = [mb.crtc_regs_r(0), mb.crtc_regs_r(1), mb.crtc_regs_r(2), mb.crtc_regs_r(3)];
            for k in 0..4 {
                if now[k] != regs[k] {
                    println!(
                        "  t={}.{:02} R{k}:{}->{} at C0={}",
                        ticks / 16,
                        ticks % 16,
                        regs[k],
                        now[k],
                        c.hcc,
                    );
                }
            }
            regs = now;
        }
        if c.hcc != last_c0 {
            if c.hcc == 0 {
                lengths.push((
                    line_start / 16,
                    (ticks - line_start + 8) / 16,
                    c4c9.0,
                    c4c9.1,
                ));
                line_start = ticks;
                c4c9 = (c.vcc, c.vlc);
            }
            last_c0 = c.hcc;
        }
    }
    let mut i = 0;
    while i < lengths.len() {
        let mut j = i;
        while j + 1 < lengths.len() && lengths[j + 1].1 == lengths[i].1 {
            j += 1;
        }
        println!(
            "t={} x{} len={} C4={} C9={}",
            lengths[i].0,
            j - i + 1,
            lengths[i].1,
            lengths[i].2,
            lengths[i].3
        );
        i = j + 1;
    }
}
