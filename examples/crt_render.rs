//! Filters a screenshot (a 768x272 PNG saved by `bemu --screenshot` in
//! raw mode) through a CRT model, for tuning it without running a machine.
//!
//! ```text
//! cargo run --release --example crt_render -- in.png out.png ctm [triad_px] [bench] [curve=F] [gpu] [neutral] [glow-halo=F]
//! ```

use bemu::display::{Backend, CrtParams, DisplayFilter, DisplayMode, KernelCrt, RawFilter, Warp};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, mode, rest @ ..] = &args[..] else {
        eprintln!(
            "usage: crt_render in.png out.png raw|lcd|ctm|krusty|cm14|trinitron|gt65|gt64|mm12|atari [triad_px] [bench]"
        );
        std::process::exit(2);
    };
    let frame = image::open(input).expect("cannot read the input").to_rgb8();
    let mode: DisplayMode = mode.parse().unwrap_or_else(|e| panic!("{e}"));
    let mut filter: Box<dyn DisplayFilter> =
        match (mode, rest.first().and_then(|s| s.parse::<usize>().ok())) {
            (DisplayMode::Crt(profile), Some(triad_px)) => {
                let params = CrtParams {
                    triad_px,
                    rows_per_line: triad_px * 4 / 3,
                    ..profile.params()
                };
                let backend = if rest.iter().any(|a| a == "gpu") { Backend::Gpu } else { Backend::Cpu };
                Box::new(KernelCrt::new(params, Warp::FLAT, backend).expect("no CRT rendering here"))
            }
            (DisplayMode::Crt(_), None) => mode.filter(),
            (DisplayMode::Raw(_), _) => Box::new(RawFilter),
            (DisplayMode::Lcd, _) => mode.filter(),
        };
    // curve=F: the glass bends the beam under the mask
    let curve = |key: &str| {
        rest.iter()
            .find_map(|a| a.strip_prefix(key).and_then(|v| v.parse::<f32>().ok()))
    };
    if let Some(curvature) = curve("curve=") {
        filter = mode.filter_on(rest.iter().any(|a| a == "gpu"), curvature, 0.0);
    }
    // glow-halo=F: the share kept of the glow's close part (the halo around the bright)
    if let (Some(halo), DisplayMode::Crt(profile)) = (curve("glow-halo="), mode) {
        let neutral = rest.iter().any(|a| a == "neutral");
        let params = CrtParams {
            glow_halo: halo,
            blue_shift: if neutral { 0.0 } else { profile.params().blue_shift },
            blue_width: if neutral { 1.0 } else { profile.params().blue_width },
            beam_thin: if neutral { 1.0 } else { profile.params().beam_thin },
            white: if neutral { [1.0; 3] } else { profile.params().white },
            ..profile.params()
        };
        let warp = curve("curve=").map_or(Warp::FLAT, |c| mode.warp(c));
        let backend = if rest.iter().any(|a| a == "gpu") { Backend::Gpu } else { Backend::Cpu };
        filter = Box::new(KernelCrt::new(params, warp, backend).expect("no CRT rendering here"));
    }
    // neutral: without the touches of TuxAPE's (cold white, blue gun off and wider, finer beam at low
    // light), as the CTM was drawn before them
    if let (true, DisplayMode::Crt(profile)) = (rest.iter().any(|a| a == "neutral"), mode) {
        let params = CrtParams {
            blue_shift: 0.0,
            blue_width: 1.0,
            beam_thin: 1.0,
            white: [1.0; 3],
            ..profile.params()
        };
        let warp = curve("curve=").map_or(Warp::FLAT, |c| mode.warp(c));
        let backend = if rest.iter().any(|a| a == "gpu") { Backend::Gpu } else { Backend::Cpu };
        filter = Box::new(KernelCrt::new(params, warp, backend).expect("no CRT rendering here"));
    }
    if rest.iter().any(|a| a == "bench") {
        let (w, h) = filter.output_size();
        let mut buffer = vec![0u32; w * h];
        let start = std::time::Instant::now();
        let n = 50;
        for _ in 0..n {
            filter.render(&frame, &mut buffer);
        }
        eprintln!(
            "{w}x{h}: {:.2} ms per frame",
            start.elapsed().as_secs_f64() * 1000.0 / n as f64
        );
    }
    filter
        .render_to_image(&frame)
        .save(output)
        .expect("cannot save");
}
