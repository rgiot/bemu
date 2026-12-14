use bemu::{
    debug::Monitor,
    motherboard::MotherboardBuilder,
    z80::{HasValue, InterruptMode, Reg16, Reg8},
};
use cpclib_asm::preamble::ListingElement;
use cpclib_asm::preamble::Mnemonic;

#[test]
fn test_interruption_mode1_halt_di() {
    // build the CPC motherboard
    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .build();

    let infinite_loop = dbg!(cpclib_macros::assemble!(" di : halt"));
    let interrupt_handler = dbg!(cpclib_macros::assemble!(" ei : ret"));

    motherboard.write_buffer(0x38, interrupt_handler);
    motherboard.write_buffer(0x100, infinite_loop);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);

    // memory is full of nop
    let interrupt_count = 0;
    while motherboard.nops_counter().value() < 19968 {
        let pc = motherboard.cpu().reg16(Reg16::Pc).value();
        let token = motherboard.disassemble_next_instruction().token;

        if motherboard.nops_counter().value() < 64 {
            eprintln!("nop {:#?}", motherboard.nops_counter());
            Monitor::monitor(&motherboard);
        }

        match pc {
            0x100..=0x101 => {}
            _ => unreachable!("{:04x}={:?}", pc, token),
        }
        match token.mnemonic() {
            Some(Mnemonic::Di | Mnemonic::Halt) => {}
            _ => unreachable!("{:04x}={:?}", pc, token),
        }
        motherboard.execute_next_opcode();

        assert!(motherboard.ga().r52() <= 52);
    }

    assert_eq!(interrupt_count, 0);
}

#[test]
fn test_interruption_mode1_halt_ei() {
    // build the CPC motherboard
    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .build();
    assert!(motherboard.cpu().iff1());

    let infinite_loop = dbg!(cpclib_macros::assemble!(" halt : jr $"));
    let interrupt_handler = dbg!(cpclib_macros::assemble!(" ei : ret"));

    motherboard.write_buffer(0x38, interrupt_handler);
    motherboard.write_buffer(0x100, infinite_loop);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);

    motherboard.nops_counter_mut().reset();
    assert!(motherboard.cpu().iff1());
    while motherboard.pc() != 0x38 && motherboard.nops_counter().value() < 19968 {
        let pc = motherboard.cpu().reg16(Reg16::Pc).value();
        let token = motherboard.disassemble_next_instruction().token;

        if motherboard.nops_counter().value() < 64 {
            eprintln!("nop {:#?}", motherboard.nops_counter());
            Monitor::monitor(&motherboard);
        }

        match pc {
            0x100 | 0x38 => {}
            _ => unreachable!("{:04x}={:?}", pc, token),
        }
        match token.mnemonic() {
            Some(Mnemonic::Ei | Mnemonic::Halt) => {}
            _ => unreachable!("{:04x}={:?}", pc, token),
        }
        motherboard.execute_next_opcode();

        assert!(motherboard.ga().r52() <= 52);
    }

    assert!(dbg!(motherboard.nops_counter().value()) <= dbg!(19968 / 6 + 3));

    assert!(dbg!(motherboard.nops_counter().value()) >= dbg!(19968 / 6 - 3));

    motherboard.nops_counter_mut().reset(); // reset it for next frame (reset is done a bit too late however)

    let token = motherboard.disassemble_next_instruction().token;
    assert_eq!(token.mnemonic(), Some(&Mnemonic::Ei));
    assert_eq!(motherboard.pc(), 0x38);
    motherboard.execute_next_opcode();

    let token = motherboard.disassemble_next_instruction().token;
    assert_eq!(motherboard.pc(), 0x39);
    assert_eq!(token.mnemonic(), Some(&Mnemonic::Ret));
    motherboard.execute_next_opcode();

    let token = motherboard.disassemble_next_instruction().token;
    assert_eq!(motherboard.pc(), 0x101);
    assert_eq!(token.mnemonic(), Some(&Mnemonic::Jr));

    // Replace the JR by a halt
    motherboard.write_buffer(0x101, infinite_loop);

    // Check that next interruption appears at the right time
    assert!(motherboard.cpu().iff1());
    while motherboard.pc() != 0x38 && motherboard.nops_counter().value() < 19968 {
        let pc = motherboard.cpu().reg16(Reg16::Pc).value();
        let token = motherboard.disassemble_next_instruction().token;

        if motherboard.nops_counter().value() < 64 {
            eprintln!("nop {:#?}", motherboard.nops_counter());
            Monitor::monitor(&motherboard);
        }

        match pc {
            0x101 | 0x38 => {}
            _ => unreachable!("{:04x}={:?}", pc, token),
        }
        match token.mnemonic() {
            Some(Mnemonic::Ei | Mnemonic::Halt) => {}
            _ => unreachable!("{:04x}={:?}", pc, token),
        }
        motherboard.execute_next_opcode();
        assert!(motherboard.ga().r52() <= 52);
    }

    assert!(dbg!(motherboard.nops_counter().value()) <= dbg!(19968 / 6 + 3));
    assert!(dbg!(motherboard.nops_counter().value()) >= dbg!(19968 / 6 - 3));
}

#[test]
fn test_interruption_mode1_one_frame() {
    // build the CPC motherboard
    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .build();
    assert!(motherboard.cpu().iff1());

    let infinite_loop = dbg!(cpclib_macros::assemble!(
        " halt : halt : halt : halt : halt : halt "
    ));
    let interrupt_handler = dbg!(cpclib_macros::assemble!(" ei : ret"));

    // RAM does not power up zeroed (it holds #00/#FF blocks): make the memory
    // walked beyond the test's own code a field of nops
    motherboard.write_buffer(0x0, &[0u8; 0x2100]);
    motherboard.write_buffer(0x38, interrupt_handler);
    motherboard.write_buffer(0x100, infinite_loop);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);

    // memory is full of nop
    let mut interrupt_count = 0;
    let mut prev_interr_time = None;
    let mut gaps = Vec::new();
    motherboard.nops_counter_mut().reset();
    assert!(motherboard.cpu().iff1());

    while motherboard.nops_counter().value() < 19968 {
        let pc = motherboard.cpu().reg16(Reg16::Pc).value();
        let token = motherboard.disassemble_next_instruction().token;

        match pc {
            0x38..0x40 => {}
            0x100..0x106 => {
                assert!(motherboard.cpu().iff1());
            }
            // A maskable interrupt accepted during HALT advances PC past
            // it before pushing the return address (real Z80 behaviour),
            // so RET from the 6th (and last) interrupt lands here, one
            // past the last of the six HALTs - from here on it's just the
            // zero-filled ("full of nop") memory beyond the test's own
            // code, walked straight through NOP by NOP until the loop's
            // own 19968-nop budget runs out.
            0x106..=0x2000 => {
                assert!(motherboard.cpu().iff1());
            }
            _ => unreachable!("{:04x}={:?}", pc, token),
        }
        match token.mnemonic() {
            Some(Mnemonic::Ei | Mnemonic::Ret | Mnemonic::Halt | Mnemonic::Nop) => {}
            _ => unreachable!("{:04x}={:?}", pc, token),
        }
        motherboard.execute_next_opcode();

        if motherboard.cpu().reg16(Reg16::Pc).value() == 0x38 {
            interrupt_count += 1;
            let nops = motherboard.nops_counter().value();
            if let Some(time) = prev_interr_time {
                gaps.push(nops - time);
            }
            prev_interr_time = Some(nops);
        }

        assert!(motherboard.ga().r52() <= 52);
    }

    // 312 lines / 52 lines-per-interrupt = 6 interrupts per 50Hz frame -
    // the well-known real-hardware count (the earlier "XXX check if it is
    // not supposed to be 6" doubt was warranted: the previously-inverted
    // R52-bit5 condition silently dropped one of the six by suppressing
    // the interrupt right at the VSYNC boundary).
    assert_eq!(interrupt_count, 6);
    // Gaps between interrupts are normally exactly 52 lines (19968/6 = 3328
    // nops) apart, but ACCC §27.3.2's R52-bit5 mechanism legitimately
    // shortens the one gap that straddles a VSYNC boundary - confirmed for
    // real (not just by Pierre Guerrier's GAINTS.HTM, which already
    // documented spacing as low as ~20 lines as legitimate here) against
    // AMSpiriT's own Shaker self-test, which produces real, matching-its-
    // own-expectation interrupts right at this transition - see
    // `validation/Shaker_CSL/MODULE_B/reference_screenshots/
    // BR_B_r52reset.png` and the `GateArray::manage_hsync_end` comment
    // this corresponds to. 2176 nops = 34 lines, the shortened gap here.
    assert_eq!(gaps, vec![3328, 3328, 3328, 2176, 3328]);
}

/// An interrupt must never be accepted between the compute step of a
/// read-modify-write instruction and its write cycle: that used to leave
/// `DEC (HL)`'s flags computed but its result never written back, corrupting
/// memory (in AMSDOS/the firmware key queue: a phantom key).
#[test]
fn test_interruption_never_splits_a_read_modify_write_instruction() {
    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .build();

    // &0100: LD HL,&8000
    // &0103: DEC (HL) ; INC (HL) ; JR &0103    (byte at &8000 starts at 0)
    motherboard.write_buffer(0x100, &[0x21, 0x00, 0x80, 0x35, 0x34, 0x18, 0xfc]);
    motherboard.write_buffer(0x38, cpclib_macros::assemble!(" ei : ret"));
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    motherboard.nops_counter_mut().reset();

    let mut interrupt_count = 0;
    while motherboard.nops_counter().value() < 19968 * 3 {
        motherboard.execute_next_opcode();

        // DEC (HL) then INC (HL): the byte is only ever 0 or 0xff. A lost
        // write leaves it at 1 or 0xfe after the INC / DEC pair.
        let value = motherboard.read_byte(0x8000);
        assert!(
            value == 0x00 || value == 0xff,
            "byte at &8000 is {value:#04x} - a write was lost around an interrupt"
        );

        if motherboard.cpu().reg16(Reg16::Pc).value() == 0x38 {
            interrupt_count += 1;
        }
    }

    // interrupts kept being accepted (they used to stop for good after the
    // first one that landed on a multi-cycle instruction)
    assert!(
        interrupt_count >= 12,
        "only {interrupt_count} interrupts were taken"
    );
}

/// ACCC 27.x: the call to #38 of an interrupt lasts 5 us whatever the CPC.
#[test]
fn test_interrupt_response_lasts_five_us() {
    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .build();
    motherboard.write_buffer(0x0, &[0u8; 0x2100]);
    motherboard.write_buffer(0x38, &[0x00, 0x00, 0x00, 0x00]);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    let mut before = motherboard.nops_counter().value();
    let mut duration = None;
    for _ in 0..20000 {
        let pc = motherboard.cpu().reg16(Reg16::Pc).value();
        motherboard.execute_next_opcode();
        let now = motherboard.nops_counter().value();
        if motherboard.cpu().reg16(Reg16::Pc).value() == 0x38 && pc != 0x38 && duration.is_none() {
            // that "instruction" was the interrupt response (the NOP it
            // interrupted was a previous one)
            duration = Some(now - before);
        }
        before = now;
    }
    // the interrupted NOP (1 us) then the response (5 us)
    assert_eq!(duration, Some(1 + 5), "NOP + interrupt response in us");
}

/// An interrupt that follows an instruction ending with idle T-states
/// (DEC HL: 6 T-states in a 2 us slot) is acknowledged inside that
/// instruction's last microsecond, so its response is one microsecond
/// shorter (SHAKER BR/A, ACCC 27.4).
#[test]
fn test_interrupt_after_dec_hl_has_a_shorter_response() {
    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .build();
    motherboard.write_buffer(0x0, &[0x2b; 0x2100]); // DEC HL
    motherboard.write_buffer(0x38, &[0x00, 0x00, 0x00, 0x00]);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    let mut before = motherboard.nops_counter().value();
    let mut found = None;
    for _ in 0..20000 {
        let pc = motherboard.cpu().reg16(Reg16::Pc).value();
        motherboard.execute_next_opcode();
        let now = motherboard.nops_counter().value();
        if motherboard.cpu().reg16(Reg16::Pc).value() == 0x38 && pc != 0x38 && found.is_none() {
            found = Some((now - before, motherboard.cpu().last_idle_t()));
        }
        before = now;
    }
    assert_eq!(
        found,
        Some((2 + 4, 2)),
        "DEC HL + its interrupt response in us, idle T-states of DEC HL"
    );
}

/// IM 2: the handler address is read at I<<8 | #FF (nothing drives the data
/// bus on a CPC) and the response lasts 7 us after an instruction with fewer than 2 idle T-states
/// (6 after one with 2 or more): a microsecond more than ACCC's figure, as the user's real 6128
/// counts it (INTLAT: tests/intlat_probe.rs, 11 of its 12 loop counts equal to the unit).
#[test]
fn test_interrupt_mode_2_vectors_through_the_i_register() {
    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .build();
    motherboard.write_buffer(0x0, &[0u8; 0x2100]);
    // vector table entry at 0x80FF -> handler at 0x1234
    motherboard.write_buffer(0x80ff, &[0x34, 0x12]);
    motherboard.write_buffer(0x1234, &[0x00, 0x00, 0x00, 0x00]);
    motherboard.cpu_mut().reg8_mut(Reg8::I).set(0x80);
    motherboard.cpu_mut().set_im(InterruptMode::Mode2);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    let mut before = motherboard.nops_counter().value();
    let mut found = None;
    for _ in 0..20000 {
        let pc = motherboard.cpu().reg16(Reg16::Pc).value();
        motherboard.execute_next_opcode();
        let now = motherboard.nops_counter().value();
        if motherboard.cpu().reg16(Reg16::Pc).value() == 0x1234 && pc != 0x1234 && found.is_none() {
            found = Some(now - before);
        }
        before = now;
    }
    // the interrupted NOP (1 us) then the response (7 us)
    assert_eq!(found, Some(1 + 7), "NOP + IM 2 response in us");
}

/// NMOS Z80: an interrupt accepted right after `LD A,I` (or `LD A,R`) leaves P/V at 0, not IFF2
/// (Kevin Thacker's acid test "ld a,r/ld a,i p/v int test" on a CPC). Without an interrupt
/// there, P/V is IFF2.
#[test]
fn ld_a_i_p_v_reads_0_when_an_interrupt_follows() {
    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .build();
    // F at the interrupt in &81, then stops
    motherboard.write_buffer(
        0x38,
        cpclib_macros::assemble!(" push af : pop bc : ld a,c : ld (&81),a : jr $"),
    );
    // P/V of a LD A,I with no interrupt in &80, then nothing but LD A,I
    let start = cpclib_macros::assemble!(" ei : ld a,i : push af : pop bc : ld a,c : ld (&80),a");
    motherboard.write_buffer(0x100, start);
    let sled: Vec<u8> = [0xed, 0x57].repeat(0x2000);
    motherboard.write_buffer(0x100 + start.len() as u16, &sled);
    motherboard.write_buffer(0x80, &[0xff, 0xff]);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    while motherboard.nops_counter().value() < 2 * 19968 && motherboard.read_byte(0x81) == 0xff {
        motherboard.execute_next_opcode();
    }
    assert_eq!(
        motherboard.read_byte(0x80) & 0x04,
        0x04,
        "P/V = IFF2 = 1 after EI"
    );
    assert_ne!(motherboard.read_byte(0x81), 0xff, "no interrupt");
    assert_eq!(
        motherboard.read_byte(0x81) & 0x04,
        0,
        "P/V after the LD A,I the interrupt followed"
    );
}

/// The C0 at which the CPU reaches &38 for the interrupts of a frame, with HSYNC from C0=50
/// `width` characters wide (EI+HALT, R0=63).
fn interrupt_columns(model: bemu::motherboard::CpcModel, width: u8) -> Vec<u8> {
    let mut builder = MotherboardBuilder::default();
    builder
        .set_model(model)
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions();
    let mut motherboard = builder.build();
    let program = cpclib_macros::assemble!(
        " ld bc, 0xbc02 : out (c), c : ld bc, 0xbd32 : out (c), c
          ld bc, 0xbc03 : out (c), c : ld b, 0xbd : out (c), e
          ei
          loop: halt : jr loop"
    );
    motherboard.write_buffer(0x38, cpclib_macros::assemble!(" ei : ret"));
    motherboard.write_buffer(0x100, program);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    motherboard.cpu_mut().reg8_mut(Reg8::E).set(width);
    let mut columns = Vec::new();
    let mut previous = motherboard.pc();
    // two frames: the first ones settle
    for _ in 0..2 * 19968 * 16 {
        motherboard.tick();
        let pc = motherboard.pc();
        if pc == 0x38 && previous != 0x38 {
            columns.push(motherboard.crtc().counters().hcc);
        }
        previous = pc;
    }
    columns.split_off(columns.len() / 2)
}

/// On a CPC+ an HSYNC that ends on the line's last character (C0=R0) gives its interrupt a
/// microsecond later, with the line's end: from C0=50, a width of 13 has its interrupts two
/// microseconds after a width of 12's (one for the longer HSYNC). On a CPC, one. I-Loop (R2=50,
/// a width of 13) times its colour changes along the line from it: they then fall where ACE-DL
/// shows them.
#[test]
fn a_plus_hsync_ending_on_the_line_end_delays_the_interrupt() {
    use bemu::motherboard::CpcModel;
    for (model, later) in [(CpcModel::Cpc6128Plus, 2), (CpcModel::Cpc6128, 1)] {
        let (short, long) = (interrupt_columns(model, 12), interrupt_columns(model, 13));
        assert!(
            !short.is_empty() && short.len() == long.len(),
            "{model:?}: {short:?} {long:?}"
        );
        for (s, l) in short.iter().zip(&long) {
            assert_eq!(
                (*l + 64 - *s) % 64,
                later,
                "{model:?}: width 12 at C0={s}, width 13 at C0={l}"
            );
        }
    }
}

/// The last column of the line during which an `OUTI` started at C0=`start` writes R0=63, the
/// lines being 20 characters long (R0=19) before it.
fn line_end_after_an_r0_outi(model: bemu::motherboard::CpcModel, start: u8) -> u8 {
    let mut builder = MotherboardBuilder::default();
    builder
        .set_model(model)
        .disable_lower_rom()
        .disable_upper_rom();
    let mut motherboard = builder.build();
    motherboard.write_buffer(0x0000, &[0; 0x8000]);
    motherboard.write_buffer(
        0x100,
        cpclib_macros::assemble!(
            " ld bc, 0xbc00 : out (c), c : ld bc, 0xbd13 : out (c), c : ld b, 0xbe : ld hl, 0x7000"
        ),
    );
    motherboard.write_buffer(0x7000, &[63]);
    motherboard.write_buffer(0x7100, cpclib_macros::assemble!(" outi"));
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    // through the NOPs (a microsecond each) for a few lines, then the OUTI from the column asked
    while motherboard.pc() < 0x400 || motherboard.crtc().counters().hcc != start {
        motherboard.execute_next_opcode_no_video();
    }
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x7100);
    let mut last = motherboard.crtc().counters().hcc;
    loop {
        motherboard.tick();
        let hcc = motherboard.crtc().counters().hcc;
        if hcc < last {
            return last;
        }
        last = hcc;
    }
}

/// Shaker B6 A ("OUTI story", on a real 6128+): an `OUTI` writing R0 lands on the 5th microsecond;
/// started one microsecond too late (from C0=14 with R0=19), it reaches the ASIC's CRTC on the
/// very edge the line ends on, and the line ends: only from C0=13 does the new R0 make it longer.
#[test]
fn a_plus_r0_written_on_the_line_end_comes_too_late() {
    use bemu::motherboard::CpcModel;
    for (start, end) in [(13, 63), (14, 19), (15, 19)] {
        assert_eq!(
            line_end_after_an_r0_outi(CpcModel::Cpc6128Plus, start),
            end,
            "OUTI from C0={start}"
        );
    }
}
