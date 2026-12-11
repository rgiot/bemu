#![cfg(feature = "ext-devcart")]
//! The DevCart restores a snapshot: it resets the CPC, its stub copies the snapshot's 128 KB and
//! hardware state from the card, and the snapshot's program runs with its registers.

use bemu::devcart::{DevCart, Request, Response};
use bemu::ga::Ink;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use cpclib_devcart::sna::{offset, Snapshot};

fn run(motherboard: &mut Motherboard, microseconds: usize) {
    let end = motherboard.t_state_counter().value() + microseconds * 4;
    while motherboard.t_state_counter().value() < end {
        motherboard.execute_next_opcode_no_video();
    }
}

fn card(motherboard: &mut Motherboard) -> &mut DevCart {
    motherboard
        .expansion_port_mut()
        .unwrap()
        .device_mut::<DevCart>()
        .unwrap()
}

const CRTC: [u8; 18] = [
    63, 32, 42, 0x8e, 38, 0, 32, 34, 0, 7, 0, 0, 0x20, 0x00, 0, 0, 0, 0,
];

/// 128 KB: every block a pattern of its own, a `JR $` at &4000.
fn snapshot() -> (Vec<u8>, Vec<u8>) {
    let mut memory: Vec<u8> = (0..0x20000usize)
        .map(|i| ((i / 0x4000) * 16 + i % 13) as u8)
        .collect();
    memory[0x4000] = 0x18;
    memory[0x4001] = 0xfe;
    let mut fields = vec![
        (offset::AF, 0x34),
        (offset::AF + 1, 0x12),
        (0x13, 0x78), // BC
        (0x14, 0x56),
        (0x15, 0xbc), // DE
        (0x16, 0x9a),
        (0x17, 0xf0), // HL
        (0x18, 0xde),
        (offset::I, 0x3f),
        (0x1d, 0x11), // IX
        (0x1e, 0x22),
        (0x1f, 0x33), // IY
        (0x20, 0x44),
        (offset::SP, 0xf0),
        (offset::SP + 1, 0xbf),
        (offset::PC, 0x00),
        (offset::PC + 1, 0x40),
        (offset::IM, 1),
        (0x26, 0x01), // AF'
        (0x27, 0x02),
        (0x28, 0x03), // BC'
        (0x29, 0x04),
        (0x2a, 0x05), // DE'
        (0x2b, 0x06),
        (0x2c, 0x07), // HL'
        (0x2d, 0x08),
        (offset::GA_PEN, 3),
        (offset::GA_ROMCFG, 0x0d), // mode 1, both ROMs off
        (offset::GA_RAMCFG, 0xc0),
        (offset::CRTC_SEL, 12),
        (offset::ROM_UP, 7),
        (offset::PPI_CTL, 0x82),
        (offset::PSG_SEL, 7),
    ];
    for (n, &value) in CRTC.iter().enumerate() {
        fields.push((offset::CRTC_REGS + n, value));
    }
    for pen in 0..17 {
        // ink `pen` (the firmware's numbers: the hardware ones have aliases)
        fields.push((
            offset::GA_PALETTE + pen,
            Ink::from(pen as u8).hardware_number(),
        ));
    }
    for register in 0..14 {
        fields.push((offset::PSG_REGS + register, register as u8 * 3));
    }
    let bytes = Snapshot::build_v2(&fields, &memory);
    (bytes, memory)
}

#[test]
fn a_snapshot_is_restored_through_the_card() {
    let mut motherboard = MotherboardBuilder::default().build();
    motherboard.plug_expansion(Box::new(DevCart::new()));
    run(&mut motherboard, 20_000);

    let (bytes, memory) = snapshot();
    let response = card(&mut motherboard).request(Request::PutSna(bytes));
    assert!(matches!(response, Response::Ok(_)), "{response:?}");

    // 128 KB at about 6 µs a byte, and the reset
    let mut waited = 0;
    while card(&mut motherboard).card().restoring() || waited == 0 {
        run(&mut motherboard, 50_000);
        waited += 50_000;
        assert!(waited < 2_000_000, "the stub never left");
    }
    run(&mut motherboard, 1_000);

    let cpu = motherboard.cpu();
    assert_eq!(cpu.pc(), 0x4000, "the snapshot's JR $");
    assert_eq!(cpu.sp(), 0xbff0);
    assert_eq!(cpu.af(), 0x1234);
    assert_eq!(cpu.bc(), 0x5678);
    assert_eq!(cpu.de(), 0x9abc);
    assert_eq!(cpu.hl(), 0xdef0);
    assert_eq!(cpu.ix(), 0x2211);
    assert_eq!(cpu.iy(), 0x4433);
    assert_eq!(cpu.af2(), 0x0201);
    assert!(!cpu.iff1(), "DI");

    for bank in 0..8u16 {
        for offset in (0..0x4000u16).step_by(7) {
            assert_eq!(
                motherboard.read_bank_byte(bank, offset),
                Some(memory[usize::from(bank) * 0x4000 + usize::from(offset)]),
                "bank {bank} at {offset:#x}"
            );
        }
    }

    assert_eq!(motherboard.crtc().registers()[..14], CRTC[..14]);
    assert_eq!(motherboard.crtc().selected_register(), 12);
    let palette = motherboard.ga().palette();
    for pen in 0..17 {
        assert_eq!(palette[pen].number(), pen as u8, "pen {pen}");
    }
    let config = motherboard.memory_config();
    assert_eq!(
        format!("{:?}", config.0.lower_rom),
        "Disable",
        "lower ROM off"
    );
    assert_eq!(motherboard.upper_rom_number(), 7);
    assert_eq!(motherboard.psg().register(5), 15);
}

#[test]
fn a_card_listens_on_the_network() {
    let card = DevCart::listen("127.0.0.1:0").unwrap();
    let address = card.address().unwrap().to_string();
    let mut motherboard = MotherboardBuilder::default().build();
    motherboard.plug_expansion(Box::new(card));
    let client = std::thread::spawn(move || {
        let mut client = cpclib_devcart::net::Client::connect(&address).unwrap();
        String::from_utf8(client.call(&Request::Hello).unwrap()).unwrap()
    });
    let mut waited = 0;
    while !client.is_finished() {
        run(&mut motherboard, 2_000);
        waited += 1;
        assert!(waited < 5_000, "no answer");
    }
    assert!(client.join().unwrap().starts_with("DevCart"));
}

#[test]
fn a_disc_goes_in_drive_b() {
    use bemu::fdc::FdcDrive;

    let mut motherboard = MotherboardBuilder::default().build();
    motherboard.plug_expansion(Box::new(DevCart::new()));
    run(&mut motherboard, 2_000);
    assert!(motherboard.fdc().image(FdcDrive::B).is_none());

    let dsk = std::fs::read("validation/RHINO.DSK").unwrap();
    let response = card(&mut motherboard).request(Request::DiscInsert(dsk));
    assert!(matches!(response, Response::Ok(_)), "{response:?}");
    run(&mut motherboard, 2_000);
    assert!(motherboard.fdc().image(FdcDrive::B).is_some(), "in drive B");
    assert!(motherboard.fdc().image(FdcDrive::A).is_none(), "not A");

    card(&mut motherboard).request(Request::DiscEject);
    run(&mut motherboard, 2_000);
    assert!(motherboard.fdc().image(FdcDrive::B).is_none(), "ejected");
}

#[test]
fn the_card_has_a_booster() {
    use bemu::devcart::{Booster, Loopback, Model};

    let mut motherboard = MotherboardBuilder::default().build();
    let booster = Booster::new(Model::BoosterPlus).with_link(Box::<Loopback>::default());
    motherboard.plug_expansion(Box::new(DevCart::new().with_booster_board(booster)));
    run(&mut motherboard, 20_000);

    // LD BC,&FF00 / IN A,(C) / LD (&8000),A / INC C / IN A,(C) / LD (&8001),A / JR $
    let program = [
        0x01, 0x00, 0xff, 0xed, 0x78, 0x32, 0x00, 0x80, 0x0c, 0xed, 0x78, 0x32, 0x01, 0x80, 0x18,
        0xfe,
    ];
    let mut memory = vec![0u8; 0x20000];
    memory[0x4000..0x4000 + program.len()].copy_from_slice(&program);
    let fields = [
        (offset::PC, 0x00),
        (offset::PC + 1, 0x40),
        (offset::SP, 0xf0),
        (offset::SP + 1, 0xbf),
        (offset::GA_ROMCFG, 0x0d),
        (offset::GA_RAMCFG, 0xc0),
    ];
    let response =
        card(&mut motherboard).request(Request::PutSna(Snapshot::build_v2(&fields, &memory)));
    assert!(matches!(response, Response::Ok(_)), "{response:?}");
    let mut waited = 0;
    while card(&mut motherboard).card().restoring() || waited == 0 {
        run(&mut motherboard, 50_000);
        waited += 50_000;
        assert!(waited < 2_000_000, "the stub never left");
    }
    run(&mut motherboard, 1_000);

    assert_eq!(motherboard.cpu().pc(), 0x400e, "at the JR $");
    assert_eq!(
        (
            motherboard.read_bank_byte(2, 0),
            motherboard.read_bank_byte(2, 1)
        ),
        (Some(170), Some(85)),
        "the Booster+'s test bytes"
    );
}
