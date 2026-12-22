//! `probe_ovfmem <dsk> <wait us> <preview> <screen base hex>`: the screen memory of an Overflow preview, as a mode 1 picture (/tmp/ovfmem.pgm)
use bemu::csl_runner::CslRunner;

fn main() {
    let mut a = std::env::args().skip(1);
    let dsk = a.next().unwrap();
    let wait: usize = a.next().unwrap().parse().unwrap();
    let prev = a.next().unwrap();
    let base0 = u16::from_str_radix(&a.next().unwrap(), 16).unwrap();
    let mut runner = CslRunner::new("/tmp/probe_ovf_shots");
    runner
        .run_text(
            &format!("csl_version 1.0\ncrtc_select 0\nkey_delay 70000 70000 400000\nreset\nwait 6000000\ndisk_insert '{dsk}'\nkey_output 'RUN\"-PREVIEW\"\\(RET)'\nwait 12000000\nkey_output '{prev}'\nwait 4000000\nkey_output ' '\nwait {wait}\n"),
            ".",
        )
        .unwrap();
    let mb = runner.motherboard_mut();
    // 0xC000.. : a PGM of the first 24 char rows (192 lines), 80 bytes x 4 px (mode 1) = 320 px
    let mut out = String::from("P2\n320 192\n3\n");
    for line in 0..192u16 {
        let row = line / 8;
        let ra = line % 8;
        let base = base0.wrapping_add(ra * 0x800 + row * 80);
        for b in 0..80u16 {
            let v = mb.read_video_ram_byte(base.wrapping_add(b));
            for px in 0..4 {
                let bit = 7 - px; // mode 1: pixel = bit(7-px) | bit(3-px)<<1
                let p = ((v >> bit) & 1) | (((v >> (bit - 4)) & 1) << 1);
                out.push_str(&format!("{p} "));
            }
        }
        out.push('\n');
    }
    std::fs::write("/tmp/ovfmem.pgm", out).unwrap();
}
