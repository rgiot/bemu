//! The CPC+ as real ones were photographed or measured, where another emulator says otherwise.

use bemu::csl_runner::CslRunner;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder};

/// PLUSHOLES (`validation/hardware_tests/plusholes`): with the register page mapped, a read where
/// no register is gives the last byte of the bus, and a write never reaches the RAM below.
/// `bemu.png` and `bemu2.png` have the text of the photographs of the real machine (`real.jpg`,
/// `real2.jpg`), byte for byte.
#[test]
fn the_holes_of_the_register_page_read_as_on_the_real_machine() {
    const DIR: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/validation/hardware_tests/plusholes"
    );
    let out = std::env::temp_dir().join(format!("bemu_plusholes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let mut runner = CslRunner::new(&out);
    let read = |path: std::path::PathBuf| image::open(path).expect("a picture").to_rgb8();
    for (test, picture) in [("plusholes2", "bemu2.png"), ("plusholes", "bemu.png")] {
        let script = std::fs::read_to_string(format!("{DIR}/{test}.csl")).expect("the script");
        runner.run_text(&script, DIR).expect("the script runs");
        let shown = read(out.join(format!("{test}.png")));
        let photographed = read(format!("{DIR}/{picture}").into());
        assert!(shown == photographed, "{test}: see {}", out.display());
    }
    let _ = std::fs::remove_dir_all(&out);
}

/// A split on the frame's last line gives the next frame its address: with SPLT = 55, line 311
/// is split too (the line number has 8 bits), and the whole picture comes from SSA. Measured on
/// a GX4000 (HW-105 of asic79's Desert Dream, <https://github.com/asic79/desertdream-cpc>).
/// With SPLT = 54 the frame begins at R12/R13 as ever.
#[test]
fn a_split_on_the_last_line_begins_the_next_frame() {
    let first_line_address = |splt: u8| {
        let code = cpclib_asm::assemble(&format!(
            "
        org &8000
        di
        ld hl, knock
        ld bc, &bc00
        ld e, 17
unlock  ld a, (hl)
        out (c), a
        inc hl
        dec e
        jr nz, unlock
        ld bc, &7fb8 : out (c), c   ; the registers at &4000
        ld hl, &0020 : ld (&6802), hl ; SSA = &2000
        ld a, {splt} : ld (&6801), a
        jr $
knock   db &ff,&00,&ff,&77,&b3,&51,&a8,&d4,&62,&39,&9c,&46,&2b,&15,&8a,&cd,&ee
"
        ))
        .unwrap_or_else(|e| panic!("{e}"));
        let mut builder = MotherboardBuilder::default();
        builder.set_model(CpcModel::Cpc6128Plus);
        let mut mb = builder.build();
        let run = |mb: &mut Motherboard, us: usize| {
            let end = mb.t_state_counter().value() + us * 4;
            while mb.t_state_counter().value() < end {
                mb.execute_next_opcode();
            }
        };
        run(&mut mb, 1_000_000);
        mb.write_buffer(0x8000, &code);
        mb.set_pc(0x8000);
        run(&mut mb, 60_000);
        // where line 0 of the frame begins in the RAM: two bytes a character
        for _ in 0..40_000 {
            let c = mb.crtc_counters();
            if (c.vcc, c.vlc) == (0, 0) && c.hcc < 40 {
                return mb.crtc_vma() - 2 * u16::from(c.hcc);
            }
            mb.execute_next_opcode();
        }
        panic!("no first line");
    };
    assert_eq!(first_line_address(55), 0x8000, "line 311 is split");
    assert_eq!(
        first_line_address(54),
        0xc000,
        "line 310 is: R12/R13 begin the next frame"
    );
}
