//! `probe_ovf <dsk> <extra wait us> <from> <ticks>`: CRTC/GA writes and HSYNC of Overflow's preview 3 over <ticks> ticks
use bemu::csl_runner::CslRunner;
use bemu::motherboard::BusAccessKind;

fn main() {
    let mut a = std::env::args().skip(1);
    let dsk = a.next().unwrap();
    let wait: usize = a.next().unwrap().parse().unwrap();
    let from: usize = a.next().unwrap().parse().unwrap();
    let ticks: usize = a.next().unwrap().parse().unwrap();
    let prev = std::env::var("PREV").unwrap_or_else(|_| "3".to_string());
    let mut runner = CslRunner::new("/tmp/probe_ovf_shots");
    runner
        .run_text(
            &format!("csl_version 1.0\ncrtc_select 0\nkey_delay 70000 70000 400000\nreset\nwait 6000000\ndisk_insert '{dsk}'\nkey_output 'RUN\"-PREVIEW\"\\(RET)'\nwait 12000000\nkey_output '{prev}'\nwait 4000000\nkey_output ' '\nwait {wait}\n"),
            ".",
        )
        .unwrap();
    let mb = runner.motherboard_mut();
    mb.watch_bus(true);
    mb.crtc_start_write_log();
    println!("IFF1 {} IM {:?}", mb.iff1(), 0);
    println!("REGS {:?}", mb.crtc_registers());
    {
        let b: Vec<String> = (0x52f0u16..0x5310)
            .map(|a| format!("{:02X}", mb.read_byte(a)))
            .collect();
        println!("MEM52F0 {}", b.join(" "));
        let b: Vec<String> = (0x3990u16..0x39e8)
            .map(|a| format!("{:02X}", mb.read_byte(a)))
            .collect();
        println!("MEM3990 {}", b.join(" "));
        let b: Vec<String> = (0x1b80u16..0x1bd0)
            .map(|a| format!("{:02X}", mb.read_byte(a)))
            .collect();
        println!("MEM1B80 {}", b.join(" "));
        let b: Vec<String> = (0x1e60u16..0x1ec0)
            .map(|a| format!("{:02X}", mb.read_byte(a)))
            .collect();
        println!("MEM1E60 {}", b.join(" "));
        let b: Vec<String> = (0x38u16..0x48)
            .map(|a| format!("{:02X}", mb.read_byte(a)))
            .collect();
        println!("MEM0038 {}", b.join(" "));
        let b: Vec<String> = (0x1dd0u16..0x1e20)
            .map(|a| format!("{:02X}", mb.read_byte(a)))
            .collect();
        println!("MEM1DD0 {}", b.join(" "));
    }
    let mut sel = 0u8;
    let mut hs = false;
    let mut vis = false;
    let mut vs = false;
    let mut lastpc = 0u16;
    let mut vis_start = 0usize;
    let mut mode = mb.ga_mode();
    for t in 0..from + ticks {
        let (rgb, _) = mb.tick();
        for (c0, _c4, _c9, r, v) in mb.crtc_take_write_log() {
            if t >= from {
                println!("{} CW R{r}={v} c0={c0} pc={:04X}", t - from, mb.pc());
            }
        }
        let h = mb.crtc_pin(bemu::crtc::CrtcPin::HS);
        let m = mb.ga_mode();
        for x in mb.take_bus_accesses() {
            if t < from || x.kind != BusAccessKind::IoWrite {
                continue;
            }
            if x.address & 0x4000 == 0 {
                match (x.address >> 8) & 3 {
                    0 => sel = x.value,
                    1 => println!(
                        "{} CRTC R{sel}={} pc={:04X} c0={}",
                        t - from,
                        x.value,
                        mb.pc(),
                        mb.crtc_counters().hcc
                    ),
                    _ => {}
                }
            } else if x.address & 0xc000 == 0x4000 {
                println!(
                    "{} GA {:02X} pc={:04X} c0={}",
                    t - from,
                    x.value,
                    mb.pc(),
                    mb.crtc_counters().hcc
                );
            }
        }
        if t >= from && h != hs {
            let pins = [
                bemu::crtc::CrtcPin::MA13,
                bemu::crtc::CrtcPin::MA12,
                bemu::crtc::CrtcPin::MA11,
                bemu::crtc::CrtcPin::MA10,
                bemu::crtc::CrtcPin::MA9,
                bemu::crtc::CrtcPin::MA8,
                bemu::crtc::CrtcPin::MA7,
                bemu::crtc::CrtcPin::MA6,
                bemu::crtc::CrtcPin::MA5,
                bemu::crtc::CrtcPin::MA4,
                bemu::crtc::CrtcPin::MA3,
                bemu::crtc::CrtcPin::MA2,
                bemu::crtc::CrtcPin::MA1,
                bemu::crtc::CrtcPin::MA0,
            ];
            let ma = pins
                .iter()
                .fold(0u16, |a, &p| a << 1 | u16::from(mb.crtc_pin(p)));
            let c = mb.crtc_counters();
            println!(
                "{} HS {} c0={} ma={ma:04X} vcc={} vlc={} regs={:?}",
                t - from,
                u8::from(h),
                c.hcc,
                c.vcc,
                c.vlc,
                mb.crtc_registers()
            );
        }
        if t >= from && m != mode {
            println!("{} MODE -> {m:?} c0={}", t - from, mb.crtc_counters().hcc);
        }
        let v_s = mb.crtc_pin(bemu::crtc::CrtcPin::VS);
        if t >= from && v_s != vs {
            println!("{} VS {}", t - from, u8::from(v_s));
        }
        vs = v_s;
        if t >= from && mb.pc() == 0x38 && lastpc != 0x38 {
            println!(
                "{} ISR from_pc={:04X} op={:02X} {:02X}",
                t - from,
                lastpc,
                mb.read_byte(lastpc),
                mb.read_byte(lastpc.wrapping_add(1))
            );
        }
        lastpc = mb.pc();
        let v = rgb.r() + rgb.g() + rgb.b() > 0.05;
        if t >= from && v != vis {
            if v {
                vis_start = t - from;
            } else {
                println!(
                    "{} VIS {}..{} c0end={}",
                    t - from,
                    vis_start,
                    t - from,
                    mb.crtc_counters().hcc
                );
            }
        }
        vis = v;
        hs = h;
        mode = m;
    }
}
