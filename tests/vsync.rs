use bemu::{
    chip::Activable,
    crtc::CrtcPin,
    debug::Monitor,
    motherboard::MotherboardBuilder,
    ppi::{PpiPin, PpiState},
};

/// A CPC whose RAM holds only NOPs, the ROMs off: the RAM powers up as #00/#FF blocks, whose
/// RST &38s would loop at &0038 (&FF) and finish over a PC the test sets.
fn nop_machine() -> bemu::motherboard::Motherboard {
    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .build();
    motherboard.write_buffer(0x0000, &[0; 0x8000]);
    motherboard.write_buffer(0x8000, &[0; 0x8000]);
    motherboard
}

/// Runs until the VSYNC inside the CRTC is `on`, then until its VS pin has followed: a chip's
/// outputs take up to two ticks (16 MHz).
fn run_until_vs_pin(motherboard: &mut bemu::motherboard::Motherboard, on: bool) {
    while motherboard.crtc_vsync() != on {
        motherboard.tick();
    }
    motherboard.tick();
    motherboard.tick();
}

/// CRTC module is supposed to generate properly the vsync
/// This file aims at testing all the wirings related to CRTC signal

#[test]
fn test_crtc_vsync_distribution() {
    // build a CPC that only execute NOP
    let mut motherboard = nop_machine();

    run_until_vs_pin(&mut motherboard, true);

    assert!(motherboard.crtc_vsync());
    assert!(motherboard.ppi().pin(PpiPin::B0));

    run_until_vs_pin(&mut motherboard, false);
    assert!(!motherboard.crtc_vsync());
    assert!(!motherboard.ppi().pin(PpiPin::B0));
}

/// The monitor's C-VSYNC is the Gate Array's (ACCC 16.2.3): it begins at the end of the 2nd HSYNC of
/// the CRTC's VSYNC and ends at the end of the 6th, while the CRTC's VSYNC (16 lines) goes on.
#[test]
fn test_ga_vsync_generation() {
    let mut motherboard = nop_machine();

    while !motherboard.crtc_vsync() {
        motherboard.tick();
    }
    let mut hsync_ends = 0;
    let mut hsync_before = motherboard.crtc_hsync();
    let mut c_vsync_seen = Vec::new();
    while motherboard.crtc_vsync() {
        let (_, sync) = motherboard.tick();
        let hsync = motherboard.crtc_hsync();
        if hsync_before && !hsync {
            hsync_ends += 1;
        }
        hsync_before = hsync;
        c_vsync_seen.push((hsync_ends, sync.vsync));
    }
    for (ends, c_vsync) in c_vsync_seen {
        match ends {
            0 | 1 => assert!(!c_vsync, "no C-VSYNC before the end of the 2nd HSYNC"),
            3..=5 => assert!(c_vsync, "C-VSYNC from the 2nd to the 6th HSYNC end"),
            7.. => assert!(!c_vsync, "no C-VSYNC after the 6th HSYNC end"),
            _ => {} // the GA hears of the HSYNC end a few ticks after the CRTC
        }
    }
}

#[test]
fn test_ppi_vsync_test() {
    // build a CPC that only execute NOP
    let mut motherboard = nop_machine();

    run_until_vs_pin(&mut motherboard, true);
    assert!(check_vsync_from_ppi(motherboard.ppi_mut()));

    run_until_vs_pin(&mut motherboard, false);
    assert!(!check_vsync_from_ppi(motherboard.ppi_mut()));
}

fn check_vsync_from_ppi(ppi: &mut dyn PpiState) -> bool {
    // an IN from port B (&F5xx): its bit 0 is the VSYNC
    ppi.cpu_read(1) & 1 != 0
}

#[test]
fn test_ppi_vsync_timing() {
    let mut motherboard = nop_machine();

    while !check_vsync_from_ppi(motherboard.ppi_mut()) {
        motherboard.tick();
    }

    let mut nb_ticks = 0;
    // consume time within the vsync signal
    while check_vsync_from_ppi(motherboard.ppi_mut()) {
        nb_ticks += 1;
        motherboard.tick();
    }

    // consume time when vysnc is not generated
    while !check_vsync_from_ppi(motherboard.ppi_mut()) {
        nb_ticks += 1;
        motherboard.tick();
    }

    // assume one frame as elapsed
    assert_eq!(nb_ticks, 19968 * 16);
}

#[test]
fn test_z80_vsync_activated() {
    let mut motherboard = nop_machine();

    // Wait new vsync
    while !check_vsync_from_ppi(motherboard.ppi_mut()) {
        motherboard.tick();
    }

    // The next 128  nops, we still have a vsync
    for _ in 0..2 * 64 * 16 {
        motherboard.tick();
        assert!(
            check_vsync_from_ppi(motherboard.ppi_mut()),
            "PPI does not provide vsync"
        );
        assert!(motherboard.crtc_pin(CrtcPin::VS));
        Monitor::monitor_crtc_counters(&motherboard);
    }

    let prog = dbg!(cpclib_macros::assemble!(
        "
		org 0x4000
		ld b, 0xf5
		in a, (c)
	done:
		rra
	"
    ));
    // on an instruction's boundary, or the one in flight finishes over the PC set
    motherboard.tick_until_next_instruction();
    motherboard.set_pc(0x4000);
    motherboard.set_sp(0x4000);
    motherboard.write_buffer(0x4000, prog);

    while motherboard.pc() != 0x4000 + (2 + 2) {
        Monitor::monitor(&motherboard);
        motherboard.execute_next_opcode();
        dbg!(motherboard.ppi().get_data_b_from_pins());
    }
    Monitor::monitor(&motherboard);
    assert!(
        motherboard.crtc_pin(CrtcPin::VS),
        "Vsync stopped too soon"
    );
    assert!(motherboard.ppi().pin(PpiPin::B0));
    assert!(motherboard.ppi().pin(PpiPin::InA0) && !motherboard.ppi().pin(PpiPin::InA1));
    assert_eq!(dbg!(motherboard.ppi().get_data_b_from_pins()) & 1, 1);
    assert_eq!(
        dbg!(motherboard.cpu().a()) & 1,
        1,
        "CPU did not get PPI sync signal"
    );

    motherboard.execute_next_opcode();
    assert!(motherboard.cpu().flag(bemu::z80::Z80Flags::C));

    // Wait end of vsync
    while check_vsync_from_ppi(motherboard.ppi_mut()) {
        motherboard.tick();
    }

    // redo the vsync test
    motherboard.tick_until_next_instruction();
    motherboard.set_pc(0x4000);
    while motherboard.pc() != 0x4000 + (2 + 2) {
        Monitor::monitor(&motherboard);
        motherboard.execute_next_opcode();
        dbg!(motherboard.ppi().get_data_b_from_pins());
    }
    Monitor::monitor(&motherboard);

    assert!(
        !motherboard.crtc_pin(CrtcPin::VS),
        "Vsync stopped too soon"
    );
    assert!(!motherboard.ppi().pin(PpiPin::B0));
    assert!(motherboard.ppi().pin(PpiPin::InA0) && !motherboard.ppi().pin(PpiPin::InA1));
    assert_eq!(dbg!(motherboard.ppi().get_data_b_from_pins()) & 1, 0);
    assert_eq!(dbg!(motherboard.cpu().a()) & 1, 0);
}

#[test]
fn test_z80_vsync_full_frame() {
    let mut motherboard = nop_machine();

    // Wait new vsync
    while !check_vsync_from_ppi(motherboard.ppi_mut()) {
        motherboard.tick();
    }

    // Wait its end
    let mut nb_ticks = 0;
    // consume time within the vsync signal
    while check_vsync_from_ppi(motherboard.ppi_mut()) {
        nb_ticks += 1;
        motherboard.tick();
    }

    // inject vsync test codec
    let prog = dbg!(cpclib_macros::assemble!(
        "
		org 0x4000
		ld b, 0xf5
	loop:
		in a, (c)
		rra
		jr nc, loop
	done:
	"
    ));
    motherboard.set_pc(0x4000);
    motherboard.set_sp(0x4000);
    motherboard.write_buffer(0x4000, prog);

    // wait the detection of vsync by the z80 code
    // even if z80 timings are wrong the test shall pass as we are sticked with the ticks
    loop {
        if motherboard.cpu().is_activated() && motherboard.is_aligned_with_new_instruction() {
            println!();
            Monitor::monitor(&motherboard);

            if motherboard.pc() == 0x4000 + (2 + 2 + 1 + 2) {
                break;
            }
        }

        nb_ticks += 1;
        motherboard.tick();

        // safe guard to not indefinitively loop
        assert!(nb_ticks < (19968 + 64 * 2) * 16);
    }

    assert_eq!(motherboard.pc(), 0x4000 + (2 + 2 + 1 + 2));

    // one frame has elapsed, as the Z80 sees it: its loop (IN, RRA, JR NC: 8 us) reads the
    // VSYNC up to a pass late, then ends its RRA and JR
    assert!(
        (19968 * 16..=(19968 + 8 + 4) * 16).contains(&nb_ticks),
        "{nb_ticks} ticks, a frame is {}",
        19968 * 16
    );
}

/// Microseconds from the CRTC's VSYNC rising to the Gate Array's C-VSYNC rising, with R0=63 and an
/// HSYNC from C0=`r2` 14 characters wide (R3=&8E), in the second frame.
fn c_vsync_delay_us(
    model: bemu::motherboard::CpcModel,
    crtc: Option<bemu::crtc::CrtcType>,
    r2: u8,
) -> u64 {
    use bemu::z80::{HasValue, Reg16, Reg8};
    let mut builder = MotherboardBuilder::default();
    builder
        .set_model(model)
        .disable_lower_rom()
        .disable_upper_rom();
    if let Some(crtc) = crtc {
        builder.set_crtc(crtc);
    }
    let mut motherboard = builder.build();
    motherboard.write_buffer(0x0000, &[0; 0x8000]);
    let program = cpclib_macros::assemble!(
        " ld bc, 0xbc02 : out (c), c : ld b, 0xbd : out (c), e
          ld bc, 0xbc03 : out (c), c : ld bc, 0xbd8e : out (c), c
          loop: jr loop"
    );
    motherboard.write_buffer(0x100, program);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    motherboard.cpu_mut().reg8_mut(Reg8::E).set(r2);
    let mut delays = Vec::new();
    let mut since_vsync = None;
    let mut vsync_before = motherboard.crtc_vsync();
    let mut c_vsync_before = false;
    let mut ticks = 0u32;
    while delays.len() < 2 {
        ticks += 1;
        assert!(ticks < 4 * 19968 * 16, "no C-VSYNC in 4 frames");
        let (_, sync) = motherboard.tick();
        let vsync = motherboard.crtc_vsync();
        if vsync && !vsync_before {
            since_vsync = Some(0u64);
        }
        if let Some(ticks) = since_vsync.as_mut() {
            *ticks += 1;
        }
        if sync.vsync && !c_vsync_before {
            if let Some(ticks) = since_vsync.take() {
                delays.push(ticks);
            }
        }
        (vsync_before, c_vsync_before) = (vsync, sync.vsync);
    }
    (delays[1] + 8) / 16
}

/// An HSYNC that ends in the very microsecond the VSYNC rises (R2+R3l=64 with R0=63, the CPC+ demo
/// Sappy from its second part): the CPC's 40010 hears that end after the VSYNC and leaves it out of its
/// count (AMSpiriT), the C-VSYNC rises 2 HSYNC ends later, 4 us after an HSYNC from C0=46's. The
/// CPC+'s ASIC counts it: the C-VSYNC rises a line earlier, the picture is a line lower (ACE-DL and
/// AMSpiriT Lite, Sappy's pictures to the pixel).
#[test]
fn a_plus_counts_an_hsync_ending_as_the_vsync_rises() {
    use bemu::motherboard::CpcModel;
    for (model, change) in [(CpcModel::Cpc6128, 4i64), (CpcModel::Cpc6128Plus, -60)] {
        let early = c_vsync_delay_us(model, None, 46) as i64;
        let late = c_vsync_delay_us(model, None, 50) as i64;
        assert_eq!(late - early, change, "{model:?}: {early} us then {late} us");
    }
}

/// The same HSYNC end with a CRTC 0 and a CRTC 1: the 40010 leaves it out whatever the chip.
/// CLAUDESTRAD's VSINT on a real 6128 with a CRTC 1 (photographed) sees the VSYNC a microsecond
/// sooner after its interrupt than with an HSYNC ending a character before (3165 against 3166),
/// and not a line later, which is what counting that end gives. (No CRTC 2 here: an HSYNC that
/// runs over the start of its VSYNC leaves it without one.)
#[test]
fn a_40010_leaves_out_an_hsync_ending_as_the_vsync_rises_whatever_the_crtc() {
    use bemu::crtc::CrtcType;
    use bemu::motherboard::CpcModel;
    for crtc in [CrtcType::Crtc0, CrtcType::Crtc1A, CrtcType::Crtc1B] {
        let early = c_vsync_delay_us(CpcModel::Cpc6128, Some(crtc), 46) as i64;
        let late = c_vsync_delay_us(CpcModel::Cpc6128, Some(crtc), 50) as i64;
        assert_eq!(late - early, 4, "{crtc:?}: {early} us then {late} us");
    }
}
