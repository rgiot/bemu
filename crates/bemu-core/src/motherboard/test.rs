use super::*;
// (the board itself: these tests look at its parts)
type Motherboard = super::Board<bemu_chips::video::Discrete40010<bemu_chips::crtc::Crtc0>>;

/// The machine boots on the Gate Array: the firmware programs its palette (pen 0 blue, 1
/// bright yellow, the border blue) and mode 1, and its interrupts are served.
#[test]
fn the_firmware_boots_on_the_gate_array() {
    let mut motherboard: Motherboard = MotherboardBuilder::default().build().into_board();
    let (mut interrupts, mut int_n) = (0, true);
    for _ in 0..16 * 64 * 312 * 60 {
        motherboard.tick();
        let now = motherboard.video.ga.get_pin(GaPin::Neg_INT);
        interrupts += usize::from(int_n && !now);
        int_n = now;
    }
    let palette = motherboard.video.ga.palette();
    assert_eq!((palette[0], palette[1], palette[16]), (0x04, 0x0a, 0x04));
    assert_eq!(motherboard.video.ga.shown_mode(), 1);
    // six interrupts per frame, all acknowledged
    assert!((350..=360).contains(&interrupts), "{interrupts} interrupts");
}

/// Exploration: on which period of the schematic's sequencer each line of the
/// Z80 moves, and each output of the CRTC, as the Gate Array sees them.
#[test]
#[ignore]
fn periods_of_the_bus_edges() {
    use std::collections::BTreeMap;
    let mut motherboard: Motherboard = MotherboardBuilder::default().build().into_board();
    let mut seen: BTreeMap<(&str, bool, u8), usize> = BTreeMap::new();
    let mut before = [true; 7];
    for tick in 0..16 * 64 * 312 * 40 {
        motherboard.tick();
        // the period that the clock edge at the end of this tick closes
        let period = (motherboard.video.ga.period() + 15) % 16;
        let cpu = &motherboard.cpu;
        let now = [
            cpu.get_pin(Z80Pin::Neg_M1),
            cpu.get_pin(Z80Pin::Neg_IORQ),
            cpu.get_pin(Z80Pin::Neg_MREQ),
            cpu.get_pin(Z80Pin::Neg_RD),
            cpu.get_pin(Z80Pin::Neg_WR),
            motherboard.video.crtc.get_pin(CrtcPin::HS),
            motherboard.video.crtc.get_pin(CrtcPin::DE),
        ];
        let names = ["/M1", "/IORQ", "/MREQ", "/RD", "/WR", "HS", "DE"];
        if tick > 16 * 64 * 312 * 30 {
            for i in 0..7 {
                if now[i] != before[i] {
                    *seen.entry((names[i], now[i], period)).or_default() += 1;
                }
            }
        }
        before = now;
    }
    for ((name, rises, period), count) in seen {
        println!("{name:14} {} seen by the edge that ends period {period:2}: {count}", if rises { "rise" } else { "fall" });
    }
}

/// With the Gate Array of the schematic the RAM is written on period 14 of its sequencer,
/// where it lowers /MWE, whichever T-state the write cycle began on: `LD (HL),A` (no wait
/// state), `LD (nn),HL` and `LD (HL),n` (one), `PUSH` (three for its first byte). Shaker A1
/// on a real CPC shows the first byte of a PUSH that late.
#[test]
fn the_ram_is_written_where_the_gate_array_strobes_it() {
    let mut motherboard = MotherboardBuilder::default();
    let mut motherboard: Motherboard = motherboard.disable_lower_rom().disable_upper_rom().build().into_board();
    // DI; LD HL,&8000; LD SP,&9000; loop: LD (HL),A; NOP; LD (&8010),HL; NOP; PUSH DE;
    // POP DE; LD (HL),&FF; NOP; JR loop
    let program = [
        0xf3, 0x21, 0x00, 0x80, 0x31, 0x00, 0x90, 0x77, 0x00, 0x22, 0x10, 0x80, 0x00, 0xd5,
        0xd1, 0x36, 0xff, 0x00, 0x18, 0xf3,
    ];
    for (offset, byte) in program.iter().enumerate() {
        motherboard.write_byte(0x4000 + offset as u16, *byte);
    }
    motherboard.cpu_mut().set_pc(0x4000);
    let mut written_before = None;
    let mut writes = 0;
    for _ in 0..16 * 200 {
        motherboard.tick();
        // the period that the clock edge at the end of this tick closed
        let period = (motherboard.video.ga.period() + 15) % 16;
        if motherboard.memory_written != written_before {
            if let Some((addr, _)) = motherboard.memory_written {
                assert_eq!(period, 14, "write at {addr:04x}");
                writes += 1;
            }
        }
        written_before = motherboard.memory_written;
    }
    assert!(writes > 40, "{writes} writes");
}

/// The period of the 40010's sequencer in which CCLK is low again: the CRTC counts there,
/// and an HSYNC raised with the character clock reaches the Gate Array's pin in that period
/// plus the output delay of the chip.
const CCLK_FALL_PERIOD: u8 = 11;

/// The period of the 40010 that the clock edge at the end of the last tick closed.
fn closed_period<V: VideoChips>(motherboard: &Board<V>) -> u8 {
    use bemu_chips::video::GaLike;
    (motherboard.video.ga().ga_period() + 15) % 16
}

/// The Gate Array reads how late an HSYNC is on its own clock (R2.JIT): an HSYNC raised
/// with the character clock reaches its pin in `CCLK_FALL_PERIOD`.
#[test]
fn a_normal_hsync_reaches_the_gate_array_on_its_known_clock_step() {
    // (periods after `CCLK_FALL_PERIOD`: each chip's output delay)
    for (crtc_type, delay) in [(CrtcType::Crtc0, 1), (CrtcType::Crtc1A, 2), (CrtcType::Crtc2, 0)] {
        let mut builder = MotherboardBuilder::default();
        builder.set_crtc(crtc_type);
        // (the Gate Array's HSYNC pin is the CRTC's: a wire)
        facade::on_board!(builder.build(), motherboard => {
        let mut motherboard = motherboard;
        let mut rises = 0;
        let mut before = false;
        for _ in 0..16 * 64 * 20 {
            motherboard.tick();
            let hsync = motherboard.video.crtc.get_pin(CrtcPin::HS);
            if hsync && !before {
                rises += 1;
                assert_eq!(
                    closed_period(&motherboard),
                    CCLK_FALL_PERIOD + delay,
                    "{crtc_type:?}"
                );
            }
            before = hsync;
        }
        assert!(rises >= 15, "{crtc_type:?}: {rises} HSYNCs");
        })
    }
}

/// An HSYNC of two characters (R3l=2), as the Gate Array has it on its HSYNC pin: two
/// characters high, after the output delay of the chip, and nothing else. The CRTC 0's is
/// no different from the others' (doc/R3-2-CRTC0.md).
#[test]
fn an_hsync_of_two_characters_as_the_gate_array_sees_it() {
    let expected = "################################";
    for (crtc_type, rise) in [
        (CrtcType::Crtc0, CCLK_FALL_PERIOD + 1),
        (CrtcType::Crtc1A, CCLK_FALL_PERIOD + 2),
        (CrtcType::Crtc2, CCLK_FALL_PERIOD),
    ] {
        let mut builder = MotherboardBuilder::default();
        builder.set_crtc(crtc_type);
        facade::on_board!(builder.build(), motherboard => {
        let mut motherboard = motherboard;
        // (the firmware sets the CRTC up as it starts, R3 included: the HSYNCs are looked at
        // once R3 has been ours for three lines, and from the start again if it is taken
        // back)
        let mut settled = 0;
        let mut waves = Vec::new();
        let mut wave = String::new();
        let mut lows = 0;
        for _ in 0..16 * 64 * 400 {
            if waves.len() == 20 {
                break;
            }
            if motherboard.video.crtc.regs_r(3) & 0x0f != 2 {
                motherboard.video.crtc.do_write_register(3, 0x82);
                settled = 0;
                waves.clear();
                wave.clear();
            }
            motherboard.tick();
            settled += 1;
            let hsync = motherboard.video.crtc.get_pin(CrtcPin::HS);
            if settled < 16 * 64 * 3 || (wave.is_empty() && settled == 16 * 64 * 3 && hsync) {
                settled = settled.min(16 * 64 * 3 - 1);
                continue;
            }
            if hsync && wave.is_empty() {
                assert_eq!(closed_period(&motherboard), rise, "{crtc_type:?}");
            }
            if hsync {
                wave.extend(std::iter::repeat_n('.', lows));
                wave.push('#');
                lows = 0;
            } else if !wave.is_empty() {
                lows += 1;
                // (two ticks low: the HSYNC is over)
                if lows == 2 {
                    waves.push(std::mem::take(&mut wave));
                    lows = 0;
                }
            }
        }
        assert!(waves.len() >= 15, "{crtc_type:?}: {} HSYNCs", waves.len());
        for wave in waves {
            assert_eq!(wave, expected, "{crtc_type:?}");
        }
        })
    }
}

/// A card that loads the INT wire, as an M4 board does.
struct Load;

impl ExpansionDevice for Load {
    fn tick(&mut self, _port: &mut ExpansionPort) {}

    fn delays_interrupt(&self) -> bool {
        true
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// The step of the Gate Array's clock on which it pulls INT, and the step on which the Z80
/// sees it (it looks every 4 ticks), on a machine that runs its firmware, with or without
/// a card that loads the INT wire.
fn interrupt_steps(crtc_type: CrtcType, loaded: bool) -> (u8, u8) {
    let mut builder = MotherboardBuilder::default();
    builder.set_crtc(crtc_type);
    facade::on_board!(builder.build(), motherboard => {
    let mut motherboard = motherboard;
    if loaded {
        motherboard.plug_expansion(Box::new(Load));
    }
    let mut pulled_on = None;
    let mut pulled_before = false;
    for _ in 0..16 * 64 * 312 * 4 {
        // (the Gate Array does this tick on step `step`: its periods counted from where the
        // steps of the board's timings start, as `video::RESET_PERIOD` counts them)
        let step = (motherboard.video.ga.period() + 15 - bemu_chips::ga::SCHEMATIC_PERIOD_AHEAD) % 16;
        motherboard.tick();
        let pulled = !motherboard.video.ga.get_pin(GaPin::Neg_INT);
        if pulled && !pulled_before {
            pulled_on = Some(step);
        }
        pulled_before = pulled;
        if let Some(pulled_on) = pulled_on {
            if !motherboard.cpu.get_pin(Z80Pin::Neg_INT) {
                // the Z80's pin is low from the end of this tick: the Z80 reads it on the
                // first of the steps 2, 6, 10 and 14 after this one
                return (pulled_on, ((step + 2) / 4 * 4 + 2) % 16);
            }
        }
    }
    });
    panic!("{crtc_type:?}: no interrupt");
}

/// The Gate Array times its interrupt from its HSYNC pin, which each CRTC moves after its
/// own delay: nothing else tells it which chip is fitted. The CRTC 2 and the CRTC 0 give
/// the Z80 the same T-state, the CRTC 1 the next one. A card that loads the INT wire makes
/// the CRTC 0's interrupt miss its T-state, not the CRTC 2's.
///
/// (The Z80's steps are the ones measured on the older Gate Array, now gone. The first
/// step is the chip's /INT pin's, which falls once the counter has rippled: see
/// `GaKind::INTERRUPT_RIPPLE_PERIODS`.)
#[test]
fn the_interrupt_step_comes_from_the_crtc_hs_pin() {
    assert_eq!(interrupt_steps(CrtcType::Crtc2, false), (4, 6));
    assert_eq!(interrupt_steps(CrtcType::Crtc0, false), (5, 6));
    assert_eq!(interrupt_steps(CrtcType::Crtc1A, false), (6, 10));
    assert_eq!(interrupt_steps(CrtcType::Crtc3, false), (5, 6));
    assert_eq!(interrupt_steps(CrtcType::Crtc2, true), (4, 6));
    assert_eq!(interrupt_steps(CrtcType::Crtc0, true), (5, 10));
    assert_eq!(interrupt_steps(CrtcType::Crtc1A, true), (6, 10));
}

/// The CRTC counts its ticks from the falling edge of CCLK, the Gate Array's pin. On a
/// 40010 CCLK is high for five periods, and rises eleven ticks into the character.
#[test]
fn the_crtc_character_starts_where_cclk_falls() {
    for crtc_type in [
        CrtcType::Crtc0,
        CrtcType::Crtc1A,
        CrtcType::Crtc2,
        CrtcType::Crtc3,
        CrtcType::Crtc4,
    ] {
        let mut builder = MotherboardBuilder::default();
        builder.set_crtc(crtc_type);
        facade::on_board!(builder.build(), motherboard => {
        let mut motherboard = motherboard;
        let high_from = 11;
        // (at power on the CRTC has not had its first clock edge yet)
        for _ in 0..32 {
            motherboard.tick();
        }
        for _ in 0..16 * 64 * 4 {
            motherboard.tick();
            // (after a tick, the Gate Array's pins are those of the next one)
            let next_phase = (motherboard.video.crtc.phase_ticks() + 1) % 16;
            assert_eq!(motherboard.video.ga.get_pin(GaPin::CCLK), next_phase >= high_from, "{crtc_type:?}");
        }
        })
    }
}

/// The Z80 takes its place in the microsecond from the Gate Array's READY pin alone: put one
/// to three T-states off, it waits on the T2 of its next opcode fetch, and its instructions
/// are whole microseconds apart again.
#[test]
fn the_z80_aligns_on_the_ready_pin() {
    {
        for off in 1..4 {
            let mut motherboard = Motherboard::default();
            // the Z80 misses `off` of its clocks
            let mut missed = 0;
            while missed < off {
                if motherboard.cpu.is_activated() {
                    missed += 1;
                }
                motherboard.video.ga.clock_alone();
                motherboard.sync_chips_pins();
            }
            // the ticks on which an opcode fetch gets through its T2
            let mut fetched = Vec::new();
            for tick in 0..2000u32 {
                let cpu = &motherboard.cpu;
                if cpu.is_activated()
                    && cpu.get_pin(Z80Pin::Neg_WAIT)
                    && matches!(
                        cpu.next_state(),
                        bemu_chips::z80::MCycle::FetchOpcode(
                            bemu_chips::z80::TState::T2,
                            0,
                            _
                        )
                    )
                {
                    fetched.push(tick);
                }
                motherboard.tick();
            }
            assert!(fetched.len() > 20);
            for pair in fetched.windows(2) {
                assert_eq!(
                    (pair[1] - pair[0]) % 16,
                    0,
                    "{off} off: {fetched:?}"
                );
            }
        }
    }
}

/// Every instruction on the whole board: the tick on which each of its memory and port
/// accesses is served, and the registers after it, against a recorded list
/// (`bus_services.txt`). What Shaker would see of a change to the Z80's cycles or to how the
/// board answers them, in seconds. `BEMU_BUS_SERVICES=write` records the list again.
#[test]
fn bus_services_are_where_they_were_recorded() {
    use std::fmt::Write;
    let mut now = String::new();
    {
        for op in 0..=255u8 {
            let mut programs = vec![vec![0xcb, op], vec![0xed, op, 0x10, 0x80]];
            if !matches!(op, 0xcb | 0xdd | 0xed | 0xfd | 0x76) {
                programs.push(vec![op, 0x10, 0x80]);
                programs.push(vec![0xdd, op, 0x05, 0x80]);
            }
            programs.push(vec![0xfd, 0xcb, 0x05, op]);
            for program in programs {
                for variant in 0..2 {
                    let mut board = Motherboard::default();
                    let config = board.memory_config();
                    for (i, byte) in program.iter().enumerate() {
                        board.memory.write(0x4004 + i as u16, *byte, &config, None);
                    }
                    // four NOPs first: the instruction starts on a whole microsecond
                    board.cpu.pc.set(0x4000);
                    let mut guard = 0;
                    while !(board.cpu.next_state.is_new_opcode()
                        && board.cpu.pc.get() == 0x4004)
                    {
                        board.tick();
                        guard += 1;
                        assert!(guard < 400);
                    }
                    let (f, bc) = if variant == 0 { (0x00, 0xfe02) } else { (0xff, 0x0001) };
                    board.cpu.set_af(0x1200 | f);
                    board.cpu.bc.set(bc);
                    board.cpu.sp.set(0x9000);
                    board.cpu.hl.set(0x8000);
                    board.cpu.de.set(0x8040);
                    board.cpu.ix.set(0x8100);
                    board.cpu.iy.set(0x8200);
                    board.watch_bus(true);
                    let name: String = program.iter().map(|b| format!("{b:02x}")).collect();
                    let _ = write!(now, "{name} {variant}:");
                    for tick in 0..16 * 14 {
                        board.tick();
                        for access in board.take_bus_accesses() {
                            let kind = match access.kind {
                                BusAccessKind::MemoryRead => 'R',
                                BusAccessKind::MemoryWrite => 'W',
                                BusAccessKind::IoRead => 'I',
                                BusAccessKind::IoWrite => 'O',
                            };
                            let _ = write!(
                                now,
                                " {kind}{tick}:{:04x}={:02x}",
                                access.address, access.value
                            );
                        }
                    }
                    let c = &board.cpu;
                    let _ = writeln!(
                        now,
                        " | {:04x} {:04x} {:04x} {:04x} {:04x} {:04x}",
                        c.sp.get(),
                        c.af.get(),
                        c.bc.get(),
                        c.de.get(),
                        c.hl.get(),
                        c.ix.get()
                    );
                }
            }
        }
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/motherboard/bus_services.txt");
    if std::env::var_os("BEMU_BUS_SERVICES").is_some_and(|v| v == "write") {
        std::fs::write(path, &now).unwrap();
        return;
    }
    if let Some(to) = std::env::var_os("BEMU_BUS_SERVICES_DUMP") {
        std::fs::write(to, &now).unwrap();
    }
    let recorded = std::fs::read_to_string(path).unwrap();
    let mut differing = 0;
    for (a, b) in now.lines().zip(recorded.lines()) {
        if a != b {
            if differing < 20 {
                eprintln!("now      {a}\nrecorded {b}");
            }
            differing += 1;
        }
    }
    assert_eq!(differing, 0, "instructions whose bus accesses moved");
    assert_eq!(now.lines().count(), recorded.lines().count());
}

#[test]
fn test_nop_execution() {
    let mut motherboard = Motherboard::default();
    let memory_config = motherboard.memory_config();

    // setup pins
    motherboard.cpu.set_pin(Z80Pin::Neg_WAIT, true); // delegate that to GA !!
                                                     // install the program
    motherboard.cpu.pc.set(0x4000);
    motherboard.memory.write(0x4000, 0x00, &memory_config, None);

    assert!(
        motherboard.cpu.next_state.is_new_opcode(),
        "We have to start by a new opcode"
    );
    assert!(motherboard.cpu.is_activated());

    // execute it
    let video = motherboard.execute_next_opcode();

    assert_eq!(
        video.len(),
        16 // 4 t-states for 4 mcycles
    );

    assert_eq!(
        motherboard.cpu.pc.value(),
        0x4001,
        "{:x} != {:x} ",
        motherboard.cpu.pc.value(),
        0x4001
    );
}

#[test]
fn test_xor_a_execution() {
    let mut motherboard = Motherboard::default();
    let memory_config = motherboard.memory_config();

    // setup pins
    motherboard.cpu.set_pin(Z80Pin::Neg_WAIT, true); // delegate that to GA !!
                                                     // install the program
    motherboard.cpu.pc.set(0x4000);
    motherboard.cpu.af.set(0xffff);
    motherboard.memory.write(0x4000, 0xaf, &memory_config, None);

    assert!(
        motherboard.cpu.next_state.is_new_opcode(),
        "We have to start by a new opcode"
    );
    assert!(motherboard.cpu.is_activated());

    // execute it
    let video = motherboard.execute_next_opcode();

    assert_eq!(
        video.len(),
        16 // 4 t-states for 4 mcycles
    );

    assert_eq!(
        motherboard.cpu.pc.value(),
        0x4001,
        "{:x} != {:x} ",
        motherboard.cpu.pc.value(),
        0x4001
    );

    assert_eq!(motherboard.cpu.af.high().value(), 0);
}

#[test]
fn test_rom_config() {
    let mut motherboard = Motherboard::default();

    let memory_config = motherboard.memory_config();
    assert_eq!(memory_config.0.lower_rom, Flag::Enable);
    assert_eq!(memory_config.0.upper_rom, Flag::Enable);

    motherboard.disable_lower_rom();
    let memory_config = motherboard.memory_config();
    assert_eq!(memory_config.0.lower_rom, Flag::Disable);
    assert_eq!(memory_config.0.upper_rom, Flag::Enable);

    motherboard.disable_upper_rom();
    let memory_config = motherboard.memory_config();
    assert_eq!(memory_config.0.lower_rom, Flag::Disable);
    assert_eq!(memory_config.0.upper_rom, Flag::Disable);
}

#[test]
fn test_motherboard_builder() {
    let motherboard: Motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .build().into_board();
    let memory_config = motherboard.memory_config();
    assert_eq!(memory_config.0.lower_rom, Flag::Disable);
    assert_eq!(memory_config.0.upper_rom, Flag::Disable);
}

/// A DD/FD prefix followed by another prefix only costs its M1: the last one applies (RE-WIRED's
/// loader starts with `FD DD 21`).
#[test]
fn a_prefix_after_a_prefix_gives_way_to_it() {
    let mut motherboard = MotherboardBuilder::default();
    let mut motherboard: Motherboard = motherboard.disable_lower_rom().disable_upper_rom().build().into_board();
    // FD DD 21 34 12: LD IX,&1234; FD DD E5: PUSH IX; DD ED 44: NEG; DD FD 21 78 56: LD IY,&5678
    let program = [
        0xfd, 0xdd, 0x21, 0x34, 0x12, 0x3e, 0x05, 0xdd, 0xed, 0x44, 0xdd, 0xfd, 0x21, 0x78,
        0x56,
    ];
    for (offset, byte) in program.iter().enumerate() {
        motherboard.write_byte(0x4000 + offset as u16, *byte);
    }
    motherboard.cpu_mut().set_pc(0x4000);
    for _ in 0..4 {
        motherboard.execute_next_opcode_no_video();
    }
    assert_eq!(motherboard.ix(), 0x1234);
    assert_eq!(motherboard.a(), 0xfb, "NEG of 5");
    assert_eq!(motherboard.iy(), 0x5678);
    assert_eq!(motherboard.pc(), 0x400f);
}

#[test]
fn test_hl_dead_execution() {
    let mut motherboard = Motherboard::default();
    let memory_config = motherboard.memory_config();

    // setup pins
    // install the program
    motherboard.cpu.pc.set(0x4000);
    motherboard.cpu.hl.set(0xff);
    motherboard.memory.write(0x4000, 0x21, &memory_config, None);
    motherboard.memory.write(0x4001, 0xad, &memory_config, None);
    motherboard.memory.write(0x4002, 0xde, &memory_config, None);

    assert!(
        motherboard.cpu.next_state.is_new_opcode(),
        "We have to start by a new opcode"
    );
    assert!(motherboard.cpu.is_activated());

    // execute it
    let video = motherboard.execute_next_opcode();

    assert_eq!(motherboard.cpu.hl.value(), 0xdead);

    assert_eq!(
        motherboard.cpu.pc.value(),
        0x4003,
        "{:x} != {:x} ",
        motherboard.cpu.pc.value(),
        0x4003
    );

    // 11 T-states: the opcode fetch, two reads of 3, and the wait state the Gate Array
    // gives the second one (the instruction after starts in what is left of the third
    // microsecond, and waits there)
    assert_eq!(video.len(), 4 * 11);
}

#[test]
fn test_chips_activation() {
    let mut motherboard = Motherboard::default();

    // setup pins
    motherboard.cpu.set_pin(Z80Pin::Neg_WAIT, true); // delegate that to GA

    let mut count_cpu = 0;
    let mut count_crtc = 0;
    for _i in 0..32 {
        println!(
            "true,{},{}",
            motherboard.cpu.is_activated(),
            motherboard.video.crtc.is_activated()
        );

        if motherboard.cpu.is_activated() {
            count_cpu += 1;
        }

        if motherboard.video.crtc.is_activated() {
            count_crtc += 1;
        }

        motherboard.video.ga.clock_alone();
        motherboard.sync_chips_pins();
    }

    assert_eq!(count_cpu, 32 / 4);

    assert_eq!(count_crtc, 32 / 16);
}

#[test]
fn motherboard_execute_step_nop() {
    let mut motherboard: Motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .build().into_board();

    // full of nop, no need to inject
    motherboard.set_pc(0x1000);
    motherboard.execute_next_opcode(); // ensure state is correct (it seems emu ini is wrong)

    motherboard.nops_counter_mut().reset();
    motherboard.set_pc(0x1000);
    let res = motherboard.execute_next_opcode();
    assert_eq!(motherboard.pc(), 0x1001);
    assert_eq!(res.len(), 16);
    assert_eq!(motherboard.nops_counter().value(), 1);
}

#[test]
fn motherboard_execute_step_halt_no_inter() {
    let mut motherboard: Motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .build().into_board();

    motherboard.nops_counter_mut().reset();
    motherboard.set_pc(0x1000);
    motherboard.cpu_mut().force_interruption_received(true);

    motherboard.write_byte(0x1000, 0x76);
    let res = motherboard.execute_next_opcode();
    assert_eq!(motherboard.pc(), 0x1000);
    assert_eq!(res.len(), 16);
    assert_eq!(motherboard.nops_counter().value(), 1);
}

#[test]
fn motherboard_execute_step_halt() {
    let mut motherboard: Motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .build().into_board();

    motherboard.nops_counter_mut().reset();
    motherboard.set_pc(0x1000);
    motherboard.cpu_mut().force_interruption_received(true);
    motherboard.cpu_mut().iff1 = true;
    motherboard.cpu_mut().iff2 = true;

    motherboard.write_byte(0x1000, 0x76);
    let _res = motherboard.execute_next_opcode();
    dbg!(&motherboard.cpu.next_state);
    assert_eq!(motherboard.pc(), 0x38);
    assert_eq!(motherboard.nops_counter().value(), 1 + 5);
}
