//! The links of the printer port between whole machines, run a tick each in turn.
//!
//! The Virtual Net 96: CPCs on one wire send each other bytes with routines written from
//! Wizcat's documentation (a start pulse, then eight bits of 23 microseconds, as theirs), and
//! meet in its synchronisation phase; Wizcat's DIALOG talks between two. The crossed cable: D0
//! of each CPC on BUSY of the other. And the games of `validation/link`, each played by two
//! CPCs (long: ignored by default).
#![cfg(feature = "ext-link")]

use crate::common;
use bemu::fdc::FdcDrive;
use bemu::keyboard::CpcKey;
use bemu::link::{run_together, screens, Cable, CableEnd, Vn96, Wire};
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder};
use bemu::z80::{HasValue, Reg16};

/// The bytes the first CPC sends; the second answers each with its complement.
const SENT: [u8; 12] = [
    0x00, 0xff, 0x55, 0xaa, 0x01, 0x80, 0x7e, 0x81, 0x3c, 0xc3, 0x96, 0x69,
];

/// At &4000 the CPC that sends [`SENT`] and keeps the answers at &9100; at &4003 the one that
/// keeps what it receives at &9000 and answers; at &4006 the synchronisation phase: the wire at
/// zero for the time of a work of (&9200) turns, then the wait for the others, noted at &9202.
///
/// `send` is a start pulse (zero, then one), then the bits from the highest, 23 microseconds
/// each, then one. `recv` waits for the wire at one, for the start pulse and its end, and takes
/// the eight bits in the middle of each.
fn program() -> &'static [u8] {
    cpclib_macros::assemble!(
        "
        org 0x4000
        jp first
        jp second
        jp meet

first
        di
        ld sp,0x8000
        ld bc,0xef80 : out (c),c
        ld hl,to_send
        ld de,0x9100
first_next
        ld b,60
first_wait
        djnz first_wait
        ld a,(hl)
        push hl : push de
        call send
        call recv
        pop de : pop hl
        ld (de),a
        inc hl : inc de
        ld a,(count_left) : dec a : ld (count_left),a
        jr nz,first_next
stay
        jr stay

second
        di
        ld sp,0x8000
        ld bc,0xef80 : out (c),c
        ld hl,0x9000
second_next
        push hl
        call recv
        pop hl
        ld (hl),a
        inc hl
        cpl
        ld b,25
second_wait
        djnz second_wait
        push hl
        call send
        pop hl
        ld a,(count_left) : dec a : ld (count_left),a
        jr nz,second_next
        jr stay

meet
        di
        ld bc,0xef80 : out (c),c
        ld b,50
meet_wait
        djnz meet_wait
        ld bc,0xef00 : out (c),c
        ld hl,(0x9200)
working
        dec hl : ld a,h : or l
        jr nz,working
        ld bc,0xef80 : out (c),c
        ld b,0xf5
await_others
        in a,(c) : and 64
        jr z,await_others
        ld a,1 : ld (0x9202),a
        jr stay

send
        ld d,a
        ld bc,0xef00 : out (c),c
        ld a,12
send_start
        dec a
        jr nz,send_start
        ld a,0x80 : out (c),a
        ld c,8
send_bit
        rl d : ld a,0 : rra : out (c),a
        nop : nop : nop : nop : nop : nop : nop : nop : nop : nop
        dec c
        jr nz,send_bit
        ld a,0x80 : out (c),a
        ret

recv
        ld b,0xf5
recv_one
        in a,(c) : and 64
        jr z,recv_one
recv_zero
        in a,(c) : and 64
        jr nz,recv_zero
recv_edge
        in a,(c) : and 64
        jr z,recv_edge
        ld c,8
recv_bit
        nop : nop : nop : nop : nop : nop : nop : nop
        in a,(c) : rla : rla : rl d
        nop : nop : nop
        dec c
        jr nz,recv_bit
        ld a,d
        ret

count_left
        db 12
to_send
        db 0x00, 0xff, 0x55, 0xaa, 0x01, 0x80, 0x7e, 0x81, 0x3c, 0xc3, 0x96, 0x69
        "
    )
}

/// A CPC with a device on `wire`, its switch on, about to run the program from `entry`.
fn cpc(model: CpcModel, wire: &Wire, entry: u16) -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder.set_model(model);
    let mut mb = builder.build();
    let mut device = Vn96::on(wire);
    device.set_on(true);
    mb.plug_printer(Box::new(device));
    mb.write_buffer(0x4000, program());
    mb.cpu_mut().reg16_mut(Reg16::Pc).set(entry);
    mb
}

/// Two CPCs talk both ways on the one wire, whatever the place of one's clock in the other's
/// microsecond.
#[test]
fn two_cpcs_send_each_other_bytes() {
    for late in [0, 5, 11, 16 * 3 + 7] {
        let wire = Wire::default();
        let mut first = cpc(CpcModel::Cpc6128, &wire, 0x4000);
        let mut second = cpc(CpcModel::Cpc464, &wire, 0x4003);
        for _ in 0..late {
            second.tick();
        }
        run_together(&mut [&mut first, &mut second], 12_000);
        let received: [u8; 12] = std::array::from_fn(|at| second.read_byte(0x9000 + at as u16));
        let answered: [u8; 12] = std::array::from_fn(|at| first.read_byte(0x9100 + at as u16));
        assert_eq!(received, SENT, "{late} ticks late");
        assert_eq!(answered, SENT.map(|byte| !byte), "{late} ticks late");
        assert!(wire.level(), "both let the wire go");
    }
}

/// The synchronisation phase: each CPC holds the wire at zero while it works, and all go on
/// together when the last one lets it go.
#[test]
fn the_cpcs_meet_when_the_last_one_lets_the_wire_go() {
    let wire = Wire::default();
    // (7 microseconds a turn of the work)
    let turns = [40u16, 400, 150];
    let mut cpcs = turns.map(|turns| {
        let mut mb = cpc(CpcModel::Cpc6128, &wire, 0x4006);
        mb.write_buffer(0x9200, &turns.to_le_bytes());
        mb
    });
    let mut met = [None; 3];
    for us in 0..6_000 {
        let [a, b, c] = &mut cpcs;
        run_together(&mut [a, b, c], 1);
        for (cpc, met) in cpcs.iter().zip(&mut met) {
            if met.is_none() && cpc.read_byte(0x9202) == 1 {
                *met = Some(us);
            }
        }
    }
    let met = met.map(|us: Option<usize>| us.expect("every CPC goes on"));
    let (first, last) = (*met.iter().min().unwrap(), *met.iter().max().unwrap());
    assert!(
        first > 400 * 7,
        "nobody before the slowest has done: {met:?}"
    );
    // (a turn of the wait is 9 microseconds: the CPCs see the wire rise within one)
    assert!(last - first <= 9, "together: {met:?}");
}

/// Its switch off, a CPC does not hold the others' wire, as at BASIC's prompt before a program
/// of the network is run.
#[test]
fn a_cpc_switched_off_leaves_the_wire_to_the_others() {
    let wire = Wire::default();
    let mut waits = cpc(CpcModel::Cpc6128, &wire, 0x4006);
    waits.write_buffer(0x9200, &10u16.to_le_bytes());
    // (the other one runs nothing of the network: its latch holds 0)
    let mut other = cpc(CpcModel::Cpc6128, &wire, 0x4000);
    other.write_buffer(0x4000, &[0xf3, 0x18, 0xfe]);
    run_together(&mut [&mut waits, &mut other], 2_000);
    assert_eq!(waits.read_byte(0x9202), 0, "held by the other CPC");
    let device = other
        .printer_port_mut()
        .and_then(|port| port.device_as_mut::<Vn96>())
        .unwrap();
    device.set_on(false);
    run_together(&mut [&mut waits, &mut other], 100);
    assert_eq!(waits.read_byte(0x9202), 1);
}

/// The RESET line clears the printer port's latch, a network program running or not: the CPC pulls
/// the wire again, as one just switched on, and the byte it held on the cable is gone.
#[test]
fn a_reset_puts_the_printer_port_back_to_zero() {
    let wire = Wire::default();
    let mut mb = MotherboardBuilder::default().build();
    mb.plug_printer(Box::new(Vn96::on(&wire)));
    mb.printer_port_mut()
        .unwrap()
        .device_as_mut::<Vn96>()
        .unwrap()
        .set_on(true);
    mb.printer_port_mut().unwrap().out(0x80);
    assert!(wire.level(), "the program lets the wire go");
    mb.reset();
    assert_eq!(mb.printer_port().unwrap().data(), 0);
    assert!(!wire.level(), "after a reset the CPC pulls it");
}

/// The latch of the printer port is the CPC's: a device plugged while a program runs has what the
/// program wrote before, as one unplugged and plugged again, and zero after a reset.
#[test]
fn a_device_plugged_late_has_what_the_cpc_wrote() {
    use bemu::motherboard::Precision;
    let conducts = |mb: &mut Motherboard| {
        mb.plug_printer(Box::<Vn96>::default());
        let port = mb.printer_port().unwrap();
        port.device_as::<Vn96>().unwrap().conducts()
    };
    for precision in [Precision::Ga, Precision::Nop, Precision::Auto] {
        let mut mb = MotherboardBuilder::default().build();
        mb.set_precision(precision);
        // di : ld bc,&EF80 : out (c),c : ld b,&FF : out (c),b : jr $
        let program = [
            0xf3, 0x01, 0x80, 0xef, 0xed, 0x49, 0x06, 0xff, 0xed, 0x41, 0x18, 0xfe,
        ];
        mb.write_buffer(0x4000, &program);
        mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x4000);
        common::run_us(&mut mb, 100);
        assert!(
            !conducts(&mut mb),
            "{precision:?}: the program let the wire go"
        );
        mb.unplug_printer();
        assert!(!conducts(&mut mb), "{precision:?}: plugged again");
        mb.unplug_printer();
        mb.reset();
        assert!(conducts(&mut mb), "{precision:?}: zero after a reset");
    }
}

/// The crossed cable between two whole CPCs: what one writes on its D0 is on BUSY of the other,
/// a microsecond later at most, and not on its own.
#[test]
fn the_cable_crosses_d0_and_busy_of_two_cpcs() {
    use bemu::chip::Chip;
    use bemu::expansion_port::PrinterPin;
    let cable = Cable::default();
    let mut both = [(), ()].map(|_| {
        let mut mb = MotherboardBuilder::default().build();
        mb.plug_printer(Box::new(CableEnd::on(&cable).unwrap()));
        mb
    });
    assert!(CableEnd::on(&cable).is_none(), "two ends");
    let [a, b] = &mut both;
    let cpcs = &mut [a, b];
    let busy = |cpc: &Motherboard| cpc.printer_port().unwrap().get_pin(PrinterPin::BUSY);
    run_together(cpcs, 2);
    assert_eq!(
        cpcs.each_ref().map(|cpc| busy(cpc)),
        [false, false],
        "each D0 is low after a reset"
    );
    cpcs[0].printer_port_mut().unwrap().out(0x01);
    run_together(cpcs, 2);
    assert_eq!(cpcs.each_ref().map(|cpc| busy(cpc)), [false, true]);
    cpcs[1].printer_port_mut().unwrap().out(0xff);
    cpcs[0].printer_port_mut().unwrap().out(0xfe);
    run_together(cpcs, 2);
    assert_eq!(cpcs.each_ref().map(|cpc| busy(cpc)), [true, false]);
}

/// Wizcat's own chat program between two CPCs at BASIC's prompt: what is typed on one is shown
/// on both. Its file is not bemu's to give: `BEMU_VN96_DIALOG` is the path of DIALOG.MC (of
/// dialog.lzh, in Wizcat's VN96 archive).
#[test]
#[ignore = "needs Wizcat's DIALOG.MC: BEMU_VN96_DIALOG=path"]
fn wizcat_s_dialog_between_two_cpcs() {
    let file = std::fs::read(std::env::var("BEMU_VN96_DIALOG").expect("BEMU_VN96_DIALOG")).unwrap();
    // (after its AMSDOS header: loaded at &A000, where its start makes |DIALOG)
    let code = &file[0x80..];
    let wire = Wire::default();
    let mut cpcs = [CpcModel::Cpc6128, CpcModel::Cpc464].map(|model| {
        let mut builder = MotherboardBuilder::default();
        builder.set_model(model);
        let mut mb = builder.build();
        mb.plug_printer(Box::new(Vn96::on(&wire)));
        common::run_us(&mut mb, 4_000_000);
        mb.write_buffer(0xa000, code);
        let mut typist =
            bemu::typist::Typist::new("CALL &A000\n|DIALOG\n", 0.0, Default::default());
        while !typist.is_done() {
            typist.update(&mut mb);
            common::run_us(&mut mb, 5_000);
        }
        common::run_us(&mut mb, 500_000);
        // the program runs: the switch
        mb.printer_port_mut()
            .and_then(|port| port.device_as_mut::<Vn96>())
            .unwrap()
            .set_on(true);
        mb
    });
    assert!(wire.level(), "the program puts the wire at one");
    // (each was started alone)
    wire.align();
    for (from, text) in [(0, "HELLO"), (1, "HI THERE")] {
        let mut typist = bemu::typist::Typist::new(text, 0.0, Default::default());
        while !typist.is_done() {
            typist.update(&mut cpcs[from]);
            let [a, b] = &mut cpcs;
            run_together(&mut [a, b], 5_000);
        }
        let [a, b] = &mut cpcs;
        run_together(&mut [a, b], 200_000);
    }
    let screens = cpcs
        .each_ref()
        .map(|cpc| common::screen_lines(cpc)[..14].join("\n"));
    for screen in &screens {
        assert!(
            screen.contains("HELLOHI THERE"),
            "{}\n--\n{}",
            screens[0],
            screens[1]
        );
    }
}

// ---- the games of validation/link, each on two CPCs ----

/// A 6128 with the disc `name` of validation/link and `device` on its printer port, at BASIC's
/// prompt `late_us` after the others, then `typed` and run alone for `then_us` (the time of its
/// loading).
///
/// Its own delay, as people give their CPCs: started at the same microsecond the CPCs are twins,
/// a program draws the same random numbers on each (from the Z80's R: the time), and one that
/// orders the CPCs by them, as on the Virtual Net, cannot.
fn cpc_with_disc(
    name: &str,
    device: Box<dyn bemu::expansion_port::PrinterDevice>,
    late_us: u64,
    typed: &str,
    then_us: u64,
) -> Motherboard {
    let disc = std::fs::read(format!("validation/link/{name}")).unwrap();
    let mut mb = MotherboardBuilder::default().build();
    mb.plug_printer(device);
    mb.fdc_mut().insert_image(
        FdcDrive::A,
        Some(bemu::disc_image::load_dsk(&disc).unwrap()),
    );
    common::run_us(&mut mb, 4_000_000 + late_us);
    type_text(&mut mb, typed);
    common::run_us(&mut mb, then_us);
    mb
}

/// `text` typed on a CPC that runs alone.
fn type_text(mb: &mut Motherboard, text: &str) {
    let mut typist = bemu::typist::Typist::new(text, 0.0, Default::default());
    while !typist.is_done() {
        typist.update(mb);
        common::run_us(mb, 5_000);
    }
}

/// The delay of the CPC `nth` before its game is started.
const fn late(nth: u64) -> u64 {
    nth * 310_007
}

/// `key` held on one CPC for `ms`, all running together, then released for as long.
fn press(cpcs: &mut [&mut Motherboard], on: usize, key: CpcKey, ms: u64) {
    for pressed in [true, false] {
        cpcs[on].keyboard_mut().set_pressed(key, pressed);
        run_together(cpcs, ms * 1000);
    }
}

/// The CPCs run together until `done` says so, asked every 50 ms, or for `ms` at most: whether
/// it did.
fn until(
    cpcs: &mut [&mut Motherboard],
    ms: u64,
    done: impl Fn(&[&mut Motherboard]) -> bool,
) -> bool {
    for _ in 0..ms / 50 {
        if done(cpcs) {
            return true;
        }
        run_together(cpcs, 50_000);
    }
    done(cpcs)
}

/// The screens of the CPCs as PNG files `name`_0, _1... in the folder `BEMU_LINK_SHOTS`, when it
/// is given, for a human to look at: the two frames that come, the CPCs running together
/// through them (alone, a CPC would miss what the others send meanwhile).
fn shots(cpcs: &mut [&mut Motherboard], name: &str) {
    let Ok(folder) = std::env::var("BEMU_LINK_SHOTS") else {
        return;
    };
    for (nth, screen) in screens(cpcs).iter().enumerate() {
        screen.save(format!("{folder}/{name}_{nth}.png")).unwrap();
    }
}

/// `len` bytes of a CPC's memory.
fn bytes(cpc: &Motherboard, from: u16, len: u16) -> Vec<u8> {
    (from..from + len).map(|addr| cpc.read_byte(addr)).collect()
}

/// Rubik's Race on the crossed cable: the CPC asked first for two players waits for its opponent,
/// then makes the board and the pattern and sends them, 50 bytes of 250 loops a bit; the other
/// one plays the same.
#[test]
#[ignore = "long: two CPCs load the game and run a tick each in turn"]
fn rubik_s_race_sends_its_board_to_the_other_cpc() {
    // where the program has its board and its pattern (5 by 5 each) and its number of players
    const BOARD: u16 = 0x2adc;
    const PATTERN: u16 = 0x2af5;
    const PLAYERS: u16 = 0x2b0e;
    let cable = Cable::default();
    let mut both = [0, 1].map(|nth| {
        let end = CableEnd::on(&cable).unwrap();
        cpc_with_disc(
            "rubiks_race.dsk",
            Box::new(end),
            late(nth),
            "RUN\"RUBIK\n",
            12_000_000,
        )
    });
    let [a, b] = &mut both;
    let cpcs = &mut [a, b];
    shots(cpcs, "rubik_1_menu");
    cable.align();

    press(cpcs, 0, CpcKey::Digit2, 300);
    shots(cpcs, "rubik_2_one_waits");
    cable.align();
    assert_eq!(cpcs[0].read_byte(PLAYERS), 2);
    let untouched = bytes(cpcs[1], BOARD, 25);
    assert_eq!(
        bytes(cpcs[0], BOARD, 25),
        untouched,
        "no board before the opponent comes"
    );

    press(cpcs, 1, CpcKey::Digit2, 300);
    let pattern_before = bytes(cpcs[1], PATTERN, 25);
    // (the board, drawn by both, then the pattern: under two seconds)
    let came = until(cpcs, 5_000, |cpcs| {
        bytes(cpcs[1], PATTERN, 25) != pattern_before
    });
    assert!(came, "no pattern came");
    run_together(cpcs, 500_000);
    shots(cpcs, "rubik_3_both_play");
    let board = bytes(cpcs[0], BOARD, 25);
    let pattern = bytes(cpcs[0], PATTERN, 25);
    assert_ne!(board, untouched, "the first CPC shuffled its board");
    // (24 pieces, four of each of the six colours, and the hole)
    let mut pieces = board.clone();
    pieces.sort_unstable();
    assert_eq!(
        pieces,
        [
            vec![0],
            [1, 2, 3, 4, 5, 6].iter().flat_map(|c| [*c; 4]).collect()
        ]
        .concat()
    );
    assert_eq!(
        bytes(cpcs[1], BOARD, 25),
        board,
        "the board came through the cable"
    );
    assert_eq!(bytes(cpcs[1], PATTERN, 25), pattern, "the pattern too");
}

/// Power Tetris on the crossed cable, four players on two CPCs: the first CPC started draws its
/// two wells and waits; its pieces fall once the other one, started, answers through the cable.
#[test]
#[ignore = "long: two CPCs load the game and run a tick each in turn"]
fn power_tetris_waits_for_the_other_cpc_to_start() {
    let cable = Cable::default();
    let mut both = [0, 1].map(|nth| {
        let end = CableEnd::on(&cable).unwrap();
        let mut mb = cpc_with_disc(
            "power_tetris.dsk",
            Box::new(end),
            late(nth),
            "RUN\"PT\n",
            6_000_000,
        );
        // (a colour monitor; then its tables are made and its menu drawn)
        type_text(&mut mb, "F");
        common::run_us(&mut mb, 16_000_000);
        mb
    });
    let [a, b] = &mut both;
    let cpcs = &mut [a, b];
    cable.align();
    let screen = |cpc: &Motherboard| bytes(cpc, 0xc000, 0x3fff);
    // the menus, by the joystick: 4 Players, then CPC #1 for one and CPC #2 for the other, then
    // Teamwork
    for nth in 0..2 {
        for _ in 0..3 {
            press(cpcs, nth, CpcKey::Joy0Down, 150);
        }
        press(cpcs, nth, CpcKey::Joy0Fire2, 150);
    }
    run_together(cpcs, 1_500_000);
    shots(cpcs, "tetris_1_which_cpc");
    press(cpcs, 1, CpcKey::Joy0Down, 150);
    for _ in 0..2 {
        for nth in 0..2 {
            press(cpcs, nth, CpcKey::Joy0Fire2, 150);
        }
        run_together(cpcs, 1_500_000);
    }
    shots(cpcs, "tetris_2_main_menu");

    // Start Game on the first: its wells, and nothing moves
    press(cpcs, 0, CpcKey::Joy0Fire2, 150);
    run_together(cpcs, 1_500_000);
    shots(cpcs, "tetris_3_one_waits");
    let waiting = screen(cpcs[0]);
    assert_ne!(waiting, screen(cpcs[1]), "the first one left its menu");
    run_together(cpcs, 1_000_000);
    assert_eq!(
        screen(cpcs[0]),
        waiting,
        "the first one waits for the other"
    );

    // Start Game on the other: the pieces of both fall
    press(cpcs, 1, CpcKey::Joy0Fire2, 150);
    run_together(cpcs, 2_500_000);
    shots(cpcs, "tetris_4_both_play");
    let falling = cpcs.each_ref().map(|cpc| screen(cpc));
    assert_ne!(falling[0], waiting, "the first one plays");
    run_together(cpcs, 1_000_000);
    shots(cpcs, "tetris_5_later");
    for (cpc, before) in cpcs.iter().zip(&falling) {
        assert_ne!(&screen(cpc), before, "its pieces fall");
    }
}

/// Shoulder Dash on the Virtual Net 96: the start key of one CPC starts the game of both, each
/// gives its dasher's name in its turn (the turn of a random number) and has the same table of
/// the two, and a move made on one CPC is seen by the other.
#[test]
#[ignore = "long: two CPCs load the game and run a tick each in turn"]
fn shoulder_dash_is_played_by_two_cpcs() {
    // where the program has its number of dashers, the number of its own, and their table (32
    // bytes each: the name on 10, where it is on 2, its points)
    const DASHERS: u16 = 0x967d;
    const OWN: u16 = 0x967e;
    const TABLE: u16 = 0x9680;
    let wire = Wire::default();
    let mut both = [0, 1].map(|nth| {
        let device = Box::new(Vn96::on(&wire));
        let mut mb = cpc_with_disc(
            "shoulder_dash.dsk",
            device,
            late(nth),
            "RUN\"SD\n",
            6_000_000,
        );
        // (the original levels; then the game is loaded)
        type_text(&mut mb, "1");
        common::run_us(&mut mb, 20_000_000);
        // the program of the network runs: the switch
        mb.printer_port_mut()
            .and_then(|port| port.device_as_mut::<Vn96>())
            .unwrap()
            .set_on(true);
        mb
    });
    let [a, b] = &mut both;
    let cpcs = &mut [a, b];
    wire.align();
    assert!(wire.level(), "the game lets the wire go");
    press(cpcs, 0, CpcKey::A, 150);
    press(cpcs, 1, CpcKey::B, 150);
    for nth in 0..2 {
        press(cpcs, nth, CpcKey::Return, 150);
    }
    run_together(cpcs, 2_000_000);
    shots(cpcs, "shoulder_1_menu");
    assert_eq!(cpcs.each_ref().map(|cpc| cpc.read_byte(DASHERS)), [0, 0]);

    // the start key, on one CPC only
    press(cpcs, 0, CpcKey::Space, 150);
    let met = until(cpcs, 3_000, |cpcs| {
        cpcs.iter().all(|cpc| cpc.read_byte(DASHERS) == 2)
    });
    assert!(
        met,
        "each CPC knows of {:?} dashers",
        cpcs.each_ref().map(|cpc| cpc.read_byte(DASHERS))
    );
    let table = |cpc: &Motherboard| [0, 1].map(|nth| bytes(cpc, TABLE + nth * 32, 16));
    assert_eq!(table(cpcs[0]), table(cpcs[1]), "the same table on both");
    let mut names = table(cpcs[0]).map(|dasher| dasher[0]);
    names.sort_unstable();
    assert_eq!(names, [b'A', b'B']);
    let own = cpcs.each_ref().map(|cpc| cpc.read_byte(OWN));
    assert_ne!(own[0], own[1], "each its own number");
    assert_eq!(bytes(cpcs[0], TABLE + u16::from(own[0]) * 32, 1), [b'A']);

    // the game: the dasher of the first CPC moves, on the other CPC too
    run_together(cpcs, 4_000_000);
    shots(cpcs, "shoulder_2_game");
    let place = |cpc: &Motherboard| bytes(cpc, TABLE + u16::from(own[0]) * 32 + 10, 2);
    let from = place(cpcs[0]);
    assert_eq!(place(cpcs[1]), from);
    for key in [
        CpcKey::CursorRight,
        CpcKey::CursorLeft,
        CpcKey::CursorDown,
        CpcKey::CursorUp,
    ] {
        press(cpcs, 0, key, 400);
        if place(cpcs[0]) != from {
            break;
        }
    }
    run_together(cpcs, 300_000);
    shots(cpcs, "shoulder_3_moved");
    assert_ne!(place(cpcs[0]), from, "the dasher moved");
    assert_eq!(place(cpcs[1]), place(cpcs[0]), "and the other CPC saw it");
}

/// Shoulder Dash, the devices plugged and switched on once the game shows its menu: the wire is at
/// one, as the game left its CPC, and the start key of one starts the game of both. (With the wire
/// held at zero one says GAME RUNS ALREADY! and the other DATA ERROR!, for ever.)
#[test]
#[ignore = "long: two CPCs load the game and run a tick each in turn"]
fn shoulder_dash_is_played_with_devices_plugged_late() {
    // (see `shoulder_dash_is_played_by_two_cpcs`)
    const DASHERS: u16 = 0x967d;
    let wire = Wire::default();
    let mut both = [0, 1].map(|nth| {
        let nothing = Box::<Vn96>::default();
        let mut mb = cpc_with_disc("shoulder_dash.dsk", nothing, late(nth), "", 0);
        mb.unplug_printer();
        type_text(&mut mb, "RUN\"SD\n");
        common::run_us(&mut mb, 6_000_000);
        type_text(&mut mb, "1");
        common::run_us(&mut mb, 20_000_000);
        let mut device = Vn96::on(&wire);
        device.set_on(true);
        mb.plug_printer(Box::new(device));
        mb
    });
    let [a, b] = &mut both;
    let cpcs = &mut [a, b];
    wire.align();
    for (nth, name) in [CpcKey::A, CpcKey::B].into_iter().enumerate() {
        press(cpcs, nth, name, 150);
        press(cpcs, nth, CpcKey::Return, 150);
    }
    run_together(cpcs, 2_000_000);
    press(cpcs, 0, CpcKey::Space, 150);
    let met = until(cpcs, 3_000, |cpcs| {
        cpcs.iter().all(|cpc| cpc.read_byte(DASHERS) == 2)
    });
    shots(cpcs, "shoulder_late");
    assert!(
        met,
        "each CPC knows of {:?} dashers",
        cpcs.each_ref().map(|cpc| cpc.read_byte(DASHERS))
    );
}

/// Shoulder Dash again, its two CPCs in two bemus that only have the network between them: the
/// game of both starts by the key of one, and each bemu has the same table of the dashers.
#[cfg(feature = "ext-link-net")]
#[test]
#[ignore = "long: two CPCs load the game"]
fn shoulder_dash_is_played_over_the_network() {
    use bemu::link::net::{Ran, Session};
    use bemu::monitor::Monitor;
    use bemu::motherboard::Precision;
    // (see `shoulder_dash_is_played_by_two_cpcs`)
    const DASHERS: u16 = 0x967d;
    const TABLE: u16 = 0x9680;
    let mut cpcs = [0, 1].map(|nth| {
        let device = Box::<Vn96>::default();
        let mut mb = cpc_with_disc(
            "shoulder_dash.dsk",
            device,
            late(nth),
            "RUN\"SD\n",
            6_000_000,
        );
        mb.set_precision(Precision::Nop);
        type_text(&mut mb, "1");
        common::run_us(&mut mb, 20_000_000);
        let device = mb
            .printer_port_mut()
            .and_then(|port| port.device_as_mut::<Vn96>());
        device.unwrap().set_on(true);
        mb
    });
    let host = Session::host(&cpcs[0], 0).unwrap();
    let address = format!("127.0.0.1:{}", host.port().unwrap());
    let mut sessions = [host, Session::join(&cpcs[1], &address).unwrap()];
    let mut monitors = [(); 2].map(|()| Monitor::debug());
    let mut notes = Vec::new();
    // both to their next `frames` frames, each its turn as its own window would
    let mut play = |cpcs: &mut [Motherboard; 2], frames: usize| {
        let give_up = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut ran = [0; 2];
        while ran.iter().any(|ran| *ran < frames) {
            for nth in 0..2 {
                match sessions[nth].run_frame(&mut cpcs[nth], &mut monitors[nth]) {
                    Ran::Frame(_) => ran[nth] += 1,
                    Ran::Alone => common::run_us(&mut cpcs[nth], 20_000),
                    Ran::Waiting => {}
                }
                notes.extend(sessions[nth].take_notes());
            }
            assert!(
                std::time::Instant::now() < give_up,
                "{ran:?} of {frames} frames: {notes:?}"
            );
        }
        assert!(
            !notes.iter().any(|note| note.contains("not the same")),
            "{notes:?}"
        );
        assert!(
            sessions.iter().all(|session| session.players() == 2),
            "{notes:?}"
        );
    };
    play(&mut cpcs, 10);
    for (nth, key) in [
        (0, CpcKey::A),
        (1, CpcKey::B),
        (0, CpcKey::Return),
        (1, CpcKey::Return),
        (0, CpcKey::Space),
    ] {
        for pressed in [true, false] {
            cpcs[nth].keyboard_mut().set_pressed(key, pressed);
            play(&mut cpcs, 10);
        }
        play(&mut cpcs, 50);
    }
    play(&mut cpcs, 150);
    assert_eq!(
        cpcs.each_ref().map(|cpc| cpc.read_byte(DASHERS)),
        [2, 2],
        "each knows of both"
    );
    let table = |cpc: &Motherboard| [0, 1].map(|nth| bytes(cpc, TABLE + nth * 32, 16));
    assert_eq!(
        table(&cpcs[0]),
        table(&cpcs[1]),
        "the same table in both bemus"
    );
    let mut names = table(&cpcs[0]).map(|dasher| dasher[0]);
    names.sort_unstable();
    assert_eq!(names, [b'A', b'B']);
}
