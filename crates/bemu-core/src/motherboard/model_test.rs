use super::*;
use super::facade::on_board;
// (the board itself: these tests look at its parts)
type Motherboard = super::Board<bemu_chips::video::Discrete40010<bemu_chips::crtc::Crtc0>>;

/// A DD or FD before another prefix is an instruction of one byte: the next one starts at
/// the second prefix, which is the one the processor goes by.
#[test]
fn a_prefix_before_a_prefix_is_disassembled_alone() {
    let read = |bytes: &[u8]| {
        let instruction = disassemble_bytes(0x4000, bytes);
        (instruction.memory.to_vec(), instruction.token.to_string().trim().to_owned())
    };
    // DD FD 21 34 12: LD IY,&1234 after a lone DD
    assert_eq!(read(&[0xdd, 0xfd, 0x21, 0x34, 0x12]), (vec![0xdd], "NOP".to_owned()));
    let (bytes, text) = read(&[0xfd, 0x21, 0x34, 0x12]);
    assert_eq!(bytes, [0xfd, 0x21, 0x34, 0x12]);
    assert!(text.starts_with("LD IY"), "{text}");
    for second in [0xdd, 0xed, 0xfd] {
        assert_eq!(read(&[0xfd, second, 0xb0]).0, [0xfd]);
    }
    // DD CB and a plain opcode after DD are not that
    assert_eq!(read(&[0xdd, 0xcb, 0x05, 0x46]).0.len(), 4);
    assert_eq!(read(&[0xdd, 0x00]).0, [0xdd, 0x00]);
}

/// Without the picture ([`Motherboard::set_video`]) the machine runs exactly as with it:
/// the same CPU state and memory after 2 s from the boot, only no pixels made.
#[test]
fn a_machine_without_picture_runs_as_with_it() {
    let run = |video: bool| {
        let mut mb: Motherboard = MotherboardBuilder::default().enable_interruptions().build().into_board();
        mb.set_video(video);
        while mb.t_state_counter().value() < 8_000_000 {
            mb.execute_next_opcode_no_video();
        }
        let memory: Vec<u8> = (0..=0xffffu16).map(|addr| mb.read_byte(addr)).collect();
        (
            mb.t_state_counter().value(),
            mb.pc(),
            mb.cpu().af(),
            mb.cpu().hl(),
            mb.cpu().sp(),
            memory,
        )
    };
    assert!(run(true) == run(false));
}

/// LD BC,&7FC4: OUT (C),C - then write 0x42 at &4000.
fn bank_and_write(model: CpcModel, extra_pages: Option<usize>) -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder
        .set_model(model)
        .disable_lower_rom()
        .disable_upper_rom();
    if let Some(pages) = extra_pages {
        builder.set_extra_ram_pages(pages);
    }
    let mut mb: Motherboard = builder.build().into_board();
    // The code runs from &8000.
    mb.write_buffer(
        0x8000,
        &[0x01, 0xc4, 0x7f, 0xed, 0x49, 0x3e, 0x42, 0x32, 0x00, 0x40],
    );
    mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
    for _ in 0..4 {
        mb.execute_next_opcode_no_video();
    }
    mb
}

/// A 4M card banks its RAM on any model, one the machine becomes too.
#[test]
fn a_4m_card_banks_whatever_the_model() {
    let mut mb = super::Motherboard::default();
    mb.set_total_ram_kb(Some(4160)).unwrap();
    mb.set_model(CpcModel::Cpc464);
    assert_eq!((mb.has_ram_banking(), mb.total_ram_kb()), (true, 4160));
}

/// A run goes on over the end of the T-state counter (a web page's has 32 bits, some 18 minutes).
#[test]
fn a_run_goes_over_the_end_of_the_counter() {
    let mut mb = super::Motherboard::default();
    let mut other = super::Motherboard::default();
    on_board!(&mut mb, board => board.t_state_counter = (usize::MAX - 0x3fff).into());
    for t_states in [5_000, 20_000, 80_000] {
        mb.run_unseen(t_states);
        other.run_unseen(t_states);
        assert_eq!(mb.t_state_counter().value().wrapping_sub(usize::MAX - 0x3fff), other.t_state_counter().value());
        assert_eq!((mb.pc(), mb.nops_counter().value()), (other.pc(), other.nops_counter().value()));
    }
}

/// A printer that takes what it is given at once.
struct NeverBusy;

impl PrinterDevice for NeverBusy {
    fn update(&mut self, _: &PrinterPort) {}
    fn busy(&self) -> Option<bool> {
        Some(false)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// With no printer any more, BUSY reads as on a machine that never had one.
#[test]
fn an_unplugged_printer_is_not_busy() {
    use bemu_chips::ppi::PpiPin;
    let mut mb = super::Motherboard::default();
    let busy = |mb: &super::Motherboard| on_board!(mb, board => board.ppi.get_pin(PpiPin::B6));
    let alone = busy(&mb);
    mb.plug_printer(Box::new(NeverBusy));
    mb.run_unseen(100);
    assert_ne!(busy(&mb), alone);
    mb.unplug_printer();
    mb.run_unseen(100);
    assert_eq!(busy(&mb), alone);
}

/// The slot 0 without the ROM that was put there has the machine's BASIC again.
#[test]
fn the_basic_comes_back_in_slot_0() {
    for model in [CpcModel::Cpc464, CpcModel::Cpc6128, CpcModel::Cpc6128Plus] {
        let mut mb = super::Motherboard::default();
        mb.set_model(model);
        let own = mb.upper_rom(0).map(<[u8]>::to_vec);
        assert_eq!(own.is_none(), model.is_plus());
        mb.set_upper_rom(0, Some(&[0x55; 0x4000])).unwrap();
        mb.set_upper_rom(0, None).unwrap();
        assert_eq!(mb.upper_rom(0).map(<[u8]>::to_vec), own);
        mb.execute_next_opcode_no_video();
    }
}

#[test]
fn ram_banking_needs_the_6128_or_an_expansion() {
    let mb = bank_and_write(CpcModel::Cpc6128, None);
    assert_eq!(mb.read_bank_byte(4, 0), Some(0x42), "6128: &4000 is bank 4");
    let mb = bank_and_write(CpcModel::Cpc464, None);
    assert_eq!(
        mb.read_bank_byte(1, 0),
        Some(0x42),
        "stock 464: the MMR does nothing"
    );
    let mb = bank_and_write(CpcModel::Cpc464, Some(1));
    assert_eq!(
        mb.read_bank_byte(4, 0),
        Some(0x42),
        "464 with a 64K expansion"
    );
}

#[test]
fn ram_banking_ignores_a14() {
    let mut builder = MotherboardBuilder::default();
    builder
        .set_model(CpcModel::Cpc6128)
        .disable_lower_rom()
        .disable_upper_rom();
    let mut mb: Motherboard = builder.build().into_board();
    // LD BC,&01C4: OUT (C),C - A15=0 selects the RAM configuration even with A14=0.
    mb.write_buffer(
        0x8000,
        &[0x01, 0xc4, 0x01, 0xed, 0x49, 0x3e, 0x42, 0x32, 0x00, 0x40],
    );
    mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
    for _ in 0..4 {
        mb.execute_next_opcode_no_video();
    }
    assert_eq!(mb.read_bank_byte(4, 0), Some(0x42));
}

/// Reads keyboard line 5 with the routine many games use, with or without `OUT &F6,&00`
/// between the PSG's "latch address" and the switch of port A to input.
fn read_keyboard_line<V: bemu_chips::video::VideoChips + 'static>(
    model: CpcModel,
    inactive_between: bool,
) -> u8 {
    let mut mb: Board<V> = MotherboardBuilder::default().set_model(model).build().into_board();
    let mut lines = [0xff; bemu_input::keyboard::NB_LINES];
    lines[5] = 0x5a;
    mb.keyboard_mut().set_lines(lines);
    // LD BC,&F40E / OUT (C),C / LD BC,&F6C0 / OUT (C),C
    let mut program = vec![0x01, 0x0e, 0xf4, 0xed, 0x49, 0x01, 0xc0, 0xf6, 0xed, 0x49];
    if inactive_between {
        // LD C,&00 / OUT (C),C
        program.extend([0x0e, 0x00, 0xed, 0x49]);
    }
    // LD BC,&F792 / OUT (C),C / LD BC,&F645 / OUT (C),C / LD B,&F4 / IN A,(C)
    // NOP / JR $ (the IN is over once the NOP is fetched)
    program.extend([
        0x01, 0x92, 0xf7, 0xed, 0x49, 0x01, 0x45, 0xf6, 0xed, 0x49, 0x06, 0xf4, 0xed, 0x78,
        0x00, 0x18, 0xfe,
    ]);
    let end = 0x8000 + program.len() as u16 - 2;
    mb.write_buffer(0x8000, &program);
    mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
    for _ in 0..1_000_000 {
        if mb.cpu.reg16(Reg16::Pc).value() == end {
            break;
        }
        mb.tick();
    }
    assert_eq!(mb.cpu.reg16(Reg16::Pc).value(), end, "the routine ran");
    (mb.cpu.reg16(Reg16::Af).value() >> 8) as u8
}

/// An IN from the CRTC's write ports (&BCxx, &BDxx: A9 low is the 6845's R/W low) is a write
/// for the chip, which releases its data pins: the Z80 reads the floating bus, and the chip
/// takes that byte. One exception is known: with a CRTC 1, the write port (&BDxx) reads
/// &7F (not a byte the chip drives: an OUT to that port writes the Z80's byte, as the
/// last lines check).
///
/// Shaker's "CRTC 1 - BE00 CHECK" (BS_CRTC1_A) does it, as its "R31 READ": `LD BC,&BC1F:
/// OUT (C),C: INC B: IN A,(C)`. A real 6128 with a CRTC 1 shows &7F there (the suite's own
/// photograph): `Crtc1::left_on_the_bus_when_written`, FITTED to it. An older board gave
/// the byte of the IN before (&60, the status): it took the CRTC's data pins whenever the
/// chip was selected, a write included, and those pins still held the copy of the Z80's
/// last input. Reading a chip's inputs as its outputs went with `Chip::driven_pins`; two of
/// Shaker's CRTC 1 pictures changed with it (this one and BCTRL_CRTC1_A2), no other.
#[test]
fn an_in_from_the_crtc_write_ports_reads_the_floating_bus() {
    for crtc_type in [CrtcType::Crtc0, CrtcType::Crtc1A, CrtcType::Crtc2, CrtcType::Crtc4] {
        for floating in [0xff, 0x7f, 0x3f] {
            let mut builder = MotherboardBuilder::default();
            builder.set_crtc(crtc_type);
            builder.disable_lower_rom().disable_upper_rom();
            let mut mb = builder.build();
            mb.set_floating_bus(floating);
            // DI; LD BC,&BC1F; OUT (C),C; INC B; IN A,(C) [&BD1F]; LD (&8000),A; DEC B;
            // IN A,(C) [&BC1F: selects the bus's byte, 31 again]; LD (&8001),A;
            // LD BC,&BC0C; OUT (C),C; INC B; IN A,(C) [&BD0C]; LD (&8002),A;
            // LD BC,&BC0E; OUT (C),C; LD BC,&BD15; OUT (C),C [R14 = &15]; LD B,&BF;
            // IN A,(C) [R14 read]; LD (&8003),A; JR $
            let program = [
                0xf3, 0x01, 0x1f, 0xbc, 0xed, 0x49, 0x04, 0xed, 0x78, 0x32, 0x00, 0x80, 0x05,
                0xed, 0x78, 0x32, 0x01, 0x80, 0x01, 0x0c, 0xbc, 0xed, 0x49, 0x04, 0xed, 0x78,
                0x32, 0x02, 0x80, 0x01, 0x0e, 0xbc, 0xed, 0x49, 0x01, 0x15, 0xbd, 0xed, 0x49,
                0x06, 0xbf, 0xed, 0x78, 0x32, 0x03, 0x80, 0x18, 0xfe,
            ];
            for (offset, byte) in program.iter().enumerate() {
                mb.write_byte(0x4000 + offset as u16, *byte);
            }
            mb.cpu_mut().set_pc(0x4000);
            for _ in 0..16 * 200 {
                mb.tick();
            }
            let written = if crtc_type == CrtcType::Crtc1A { 0x7f } else { floating };
            assert_eq!(mb.read_byte(0x8000), written, "{crtc_type:?}: &BD1F, 31 selected");
            assert_eq!(mb.read_byte(0x8001), floating, "{crtc_type:?}: the select port");
            assert_eq!(mb.read_byte(0x8002), written, "{crtc_type:?}: &BD0C, 12 selected");
            // (R14, the cursor's high byte, reads back on the CRTC 0, 1 and 2)
            if crtc_type != CrtcType::Crtc4 {
                assert_eq!(mb.read_byte(0x8003), 0x15, "{crtc_type:?}: an OUT writes its byte");
            }
        }
    }
}

/// The CPC+'s PPI, in its ASIC, does not clear port C when port A is set to input (`PpiKind`):
/// the PSG stays in "latch address" while port A no longer drives the bus, takes &FF as the
/// register, and the read that follows gives no keyboard. Programs that skip `OUT &F6,&00`
/// before `OUT &F7,&92` freeze their keyboard on a Plus (Barbarian, Super Cycle, Tornado
/// Low Level); they work on a CPC, and with that OUT on both.
#[test]
fn a_plus_needs_the_psg_inactive_before_port_a_is_set_to_input() {
    use bemu_chips::{crtc::Crtc0, video::{Discrete40010, PlusAsic}};
    type Cpc = Discrete40010<Crtc0>;
    assert_eq!(read_keyboard_line::<Cpc>(CpcModel::Cpc6128, false), 0x5a);
    assert_eq!(read_keyboard_line::<Cpc>(CpcModel::Cpc6128, true), 0x5a);
    assert_eq!(read_keyboard_line::<PlusAsic>(CpcModel::Cpc6128Plus, true), 0x5a);
    assert_ne!(
        read_keyboard_line::<PlusAsic>(CpcModel::Cpc6128Plus, false),
        0x5a,
        "the PSG latched &FF as its register: no keyboard"
    );
}

/// A Z80 program on a 6128 Plus selects upper ROMs with OUTs to &DFxx and reads them: each
/// read gets the cartridge page the ASIC puts on its address pins, out of its own copy of
/// the ROM number (the debug build also checks, on each read, that the pins agree with
/// the registers).
#[test]
fn a_plus_reads_the_upper_rom_from_the_cartridge_page_on_the_asics_pins() {
    let mut mb: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
        .set_model(CpcModel::Cpc6128Plus)
        .build()
        .into_board();
    // DI / LD BC,&7F84 / OUT (C),C (the lower ROM out, the upper ROM in), then for each
    // ROM number: LD BC,&DFnn / OUT (C),C / LD A,(&C006) / LD (DE),A / INC DE; HALT
    let numbers = [0x83, 0x00, 0x07, 0x9f, 0x0c, 0x80];
    let mut program = vec![0xf3, 0x01, 0x84, 0x7f, 0xed, 0x49];
    for number in numbers {
        program.extend([0x01, number, 0xdf, 0xed, 0x49, 0x3a, 0x06, 0xc0, 0x12, 0x13]);
    }
    program.push(0x76);
    mb.write_buffer(0x8000, &program);
    mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::De).set(0x9000);
    mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
    let mut pages_on_pins = Vec::new();
    for _ in 0..16 * 4 * 400 {
        let read = mb.memory_read_served;
        mb.tick();
        // the page on the pins as the board answers a read of &C006
        if mb.memory_read_served && !read && mb.cpu().get_address_from_pins() == 0xc006 {
            pages_on_pins.push(mb.video.cartridge_page());
        }
    }
    assert_eq!(pages_on_pins, [3, 1, 3, 31, 1, 0], "AMSDOS is page 3, BASIC page 1");
    for (i, page) in pages_on_pins.into_iter().enumerate() {
        assert_eq!(
            mb.read_byte(0x9000 + i as u16),
            mb.read_cartridge_byte(page, 6).unwrap(),
            "ROM &{:02X}",
            numbers[i]
        );
    }
    assert_eq!(mb.video.asic.rom_number(), 0x80, "the ASIC's own copy of the number");
}

/// DCSR read while a DMA channel raises its flag: the ASIC drives the register for the
/// whole cycle, so the Z80 latches the flag raised in the microsecond of its read, also
/// when the board had put the byte on the bus a tick before (CLAUDESTRAD's PLUSDMA on a
/// real 6128+: the flag is read 40 us after the raster interrupt, not 41).
#[test]
fn a_plus_reads_the_dma_flag_raised_during_the_read() {
    use bemu_chips::video::GaLike;
    let mut mb: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
        .set_model(CpcModel::Cpc6128Plus)
        .build()
        .into_board();
    // the ASIC unlocked, its register page mapped: DMA channel 0 runs a list of INTs
    for byte in [
        0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
        0x8a, 0xcd, 0xee,
    ] {
        if mb.video.asic.crtc_select_written(byte) {
            mb.video.ga.plus_mut().unwrap().video.unlocked = true;
        }
    }
    mb.video.ga.load_register(0xb8);
    for address in (0..0x400).step_by(2) {
        mb.write_byte(address, 0x10);
        mb.write_byte(address + 1, 0x40);
    }
    mb.write_byte(0x6c00, 0x00);
    mb.write_byte(0x6c01, 0x00);
    mb.write_byte(0x6c0f, 0x01);
    // DI / loop: LD A,(&6C0F) / LD (DE),A / INC DE / LD A,&41 / LD (&6C0F),A / JR loop:
    // 17 us a turn, which meets the 64 us of a line on every microsecond in turn; each
    // turn keeps what it read and clears the flag
    mb.write_buffer(
        0x8000,
        &[0xf3, 0x3a, 0x0f, 0x6c, 0x12, 0x13, 0x3e, 0x41, 0x32, 0x0f, 0x6c, 0x18, 0xf4],
    );
    mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::De).set(0x9000);
    mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
    let (mut flag, mut served) = (false, false);
    let (mut t, mut answered) = (0u64, 0u64);
    let mut reads = 0u16;
    // the reads the board answered on the tick before the flag rose
    let mut just_before = Vec::new();
    while just_before.len() < 3 {
        assert!(t < 16 * 64 * 312 * 4, "no read met the flag");
        mb.tick();
        t += 1;
        let now_served = mb.memory_read_served;
        if now_served && !served && mb.cpu.get_address_from_pins() == 0x6c0f {
            answered = t;
            reads += 1;
        }
        served = now_served;
        let now = mb.video.asic.dma_interrupt();
        if now && !flag && answered + 1 == t {
            assert_eq!(mb.video.ga().ga_period(), (MEMORY_READ_PERIOD + 2) % 16);
            just_before.push(reads - 1);
        }
        flag = now;
    }
    // (let the last one be stored)
    for _ in 0..16 * 8 {
        mb.tick();
    }
    for read in just_before {
        assert_eq!(mb.read_byte(0x9000 + read) & 0x40, 0x40, "read {read}");
    }
}

/// An IN from the PPI that the CPC+'s ASIC holds (a DMA LOAD has the PSG) reads the PPI once
/// the hold ends, not the floating bus: a program reading port C in a loop, while LOADs run
/// on every line, reads the byte it wrote each time.
#[test]
fn a_plus_in_held_by_a_dma_load_reads_the_ppi() {
    let mut mb: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
        .set_model(CpcModel::Cpc6128Plus)
        .build()
        .into_board();
    // the ASIC unlocked, its register page mapped: DMA channel 0 runs the list at &0000 of
    // the RAM (zeros: a LOAD of the PSG's register 0 on each line)
    for byte in [
        0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
        0x8a, 0xcd, 0xee,
    ] {
        if mb.video.asic.crtc_select_written(byte) {
            mb.video.ga.plus_mut().unwrap().video.unlocked = true;
        }
    }
    mb.video.ga.load_register(0xb8);
    mb.write_byte(0x6c00, 0x00);
    mb.write_byte(0x6c01, 0x00);
    mb.write_byte(0x6c0f, 0x01);
    mb.video.ga.load_register(0xa0);
    // LD BC,&F602 / OUT (C),C / IN A,(C) / LD (HL),A / INC HL / JR &8000
    mb.write_buffer(0x8000, &[0x01, 0x02, 0xf6, 0xed, 0x49, 0xed, 0x78, 0x77, 0x23, 0x18, 0xf5]);
    mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Hl).set(0x9000);
    mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
    let mut holds = 0;
    while mb.cpu.reg16(Reg16::Hl).value() < 0xa000 {
        mb.tick();
        holds += usize::from(mb.video.asic.holds_io());
    }
    assert!(holds > 0, "the ASIC held some of the INs");
    let read: Vec<u8> = (0x9000..0xa000).map(|address| mb.read_byte(address)).collect();
    assert!(
        read.iter().all(|&byte| byte == 0x02),
        "port C read back: {:?}",
        read.iter().enumerate().find(|(_, &byte)| byte != 0x02)
    );
}

#[test]
fn a_plus_maps_its_cartridge_and_its_register_page() {
    let mut mb: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
        .set_model(CpcModel::Cpc6128Plus)
        .build().into_board();
    assert_eq!(mb.crtc().crtc_type(), CrtcType::Crtc3, "the ASIC's CRTC");
    assert!(mb.has_disc_interface() && mb.has_ram_banking());
    let lower_rom: Vec<u8> = (0..0x4000).map(|address| mb.read_byte(address)).collect();
    assert!(mb.lower_rom().is_none(), "a CPC+ has no ROM of its own");
    assert!(
        bemu_base::roms::PLUS_SYSTEM_UK[12 + 8..].starts_with(&lower_rom),
        "the lower ROM is the cartridge's firmware"
    );

    // RMR2 does not exist while the lock is closed
    mb.video.ga.load_register(0xb8);
    mb.write_byte(0x6402, 0x5a);
    assert_eq!(
        mb.read_bank_byte(1, 0x2402),
        Some(0x5a),
        "a plain RAM write, the page is not mapped"
    );
    for byte in [
        0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
        0x8a, 0xcd, 0xee,
    ] {
        if mb.video.asic.crtc_select_written(byte) {
            mb.video.ga.plus_mut().unwrap().video.unlocked = true;
        }
    }
    mb.video.ga.load_register(0xb8);
    mb.write_byte(0x6402, 0x21);
    mb.write_byte(0x6403, 0xf7);
    assert_eq!(
        (mb.read_byte(0x6402), mb.read_byte(0x6403)),
        (0x21, 0x07),
        "the palette, in the register page"
    );
    assert_eq!(
        mb.read_bank_byte(1, 0x2402),
        Some(0x5a),
        "the RAM below is not written"
    );
    assert_eq!(
        mb.read_byte(0x7820),
        mb.read_bank_byte(1, 0x3820).unwrap(),
        "where no register is, the host sees the RAM (the Z80 reads its bus's last byte)"
    );
    mb.video.ga.load_register(0xa0);
    assert_eq!(mb.read_byte(0x6402), 0x5a, "the page unmapped");

    // the lower ROM at &4000 (RMR2 &A9: page 1, BASIC), the upper ROM from the cartridge
    mb.video.ga.load_register(0xa9);
    let basic = mb.read_byte(0x4000);
    mb.force_rom_config(RomConfig {
        upper_rom: Flag::Enable,
        rom_number: 0x81,
        ..mb.memory_config().0
    });
    assert_eq!(
        mb.read_byte(0xc000),
        basic,
        "&DF81 selects the cartridge's page 1 too"
    );
    mb.force_rom_config(RomConfig {
        rom_number: 7,
        ..mb.memory_config().0
    });
    assert_ne!(
        mb.read_byte(0xc006),
        mb.read_byte(0x4006),
        "ROM 7 is AMSDOS (page 3), not BASIC"
    );
    // so it is on a CPC+ with no disc drive: the start of the system cartridge calls it
    for model in [CpcModel::Cpc464Plus, CpcModel::Gx4000] {
        let mut other: Board<bemu_chips::video::PlusAsic> =
            MotherboardBuilder::default().set_model(model).build().into_board();
        assert!(!other.has_disc_interface());
        let mut page = |rom_number| {
            other.force_rom_config(RomConfig {
                upper_rom: Flag::Enable,
                rom_number,
                ..other.memory_config().0
            });
            (0xc000..0xc100).map(|at| other.read_byte(at)).collect::<Vec<_>>()
        };
        assert_eq!(page(7), page(0x83), "{model:?}: ROM 7 is page 3");
        assert_ne!(page(7), page(0), "{model:?}: not BASIC");
    }

    let gx: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
        .set_model(CpcModel::Gx4000)
        .build().into_board();
    assert!(!gx.has_disc_interface() && !gx.has_ram_banking());
    assert_eq!("6128+".parse::<CpcModel>(), Ok(CpcModel::Cpc6128Plus));
    assert_eq!("GX4000".parse::<CpcModel>(), Ok(CpcModel::Gx4000));
}

#[test]
fn an_interrupt_acknowledge_reads_no_chip() {
    // IM 1 / EI / JR $: the Gate Array's interrupt comes within 52 lines (the machine is
    // not booted: where the firmware's handler goes then does not matter here)
    let mut mb: Motherboard = MotherboardBuilder::default()
        .set_model(CpcModel::Cpc6128)
        .build().into_board();
    mb.write_buffer(0x8000, &[0xed, 0x56, 0xfb, 0x18, 0xfe]);
    mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x8000);
    let mut acknowledged = 0;
    for _ in 0..200_000 {
        mb.tick();
        let cpu = mb.cpu();
        if !cpu.get_pin(Z80Pin::Neg_M1) && !cpu.get_pin(Z80Pin::Neg_IORQ) {
            acknowledged += 1;
            assert!(cpu.get_pin(Z80Pin::Neg_RD), "/RD stays high: no chip is selected");
        }
    }
    assert!(acknowledged > 0, "an interrupt was acknowledged");
}

#[test]
fn the_fdc_answers_with_a_disc_interface_only() {
    // the CPU reads the FDC's status: LD BC,&FB7E / IN A,(C) / NOP / JR $ (the IN is over
    // once the NOP is fetched); A is &00 before
    let msr = |mb: &mut Motherboard| {
        mb.write_buffer(0x8000, &[0x01, 0x7e, 0xfb, 0xed, 0x78, 0x00, 0x18, 0xfe]);
        mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x8000);
        mb.cpu_mut().reg16_mut(Reg16::Af).set(0);
        for _ in 0..1000 {
            if mb.cpu().reg16(Reg16::Pc).value() == 0x8006 {
                break;
            }
            mb.tick();
        }
        assert_eq!(mb.cpu().reg16(Reg16::Pc).value(), 0x8006, "the IN ran");
        (mb.cpu().reg16(Reg16::Af).value() >> 8) as u8
    };
    let mut mb: Motherboard = MotherboardBuilder::default()
        .set_model(CpcModel::Cpc464)
        .build().into_board();
    assert_eq!(msr(&mut mb), 0xff, "464: nothing on &FB7E");
    assert!(!mb.has_disc_interface());
    let mut mb: Motherboard = MotherboardBuilder::default()
        .set_model(CpcModel::Cpc464)
        .set_disc_interface(true)
        .build().into_board();
    assert_eq!(msr(&mut mb), 0x80, "464 with a DDI-1");
    let mut mb: Motherboard = MotherboardBuilder::default()
        .set_model(CpcModel::Cpc664)
        .build().into_board();
    assert_eq!(msr(&mut mb), 0x80);
    assert_eq!("cpc464".parse::<CpcModel>(), Ok(CpcModel::Cpc464));
    assert!("6129".parse::<CpcModel>().is_err());
}
