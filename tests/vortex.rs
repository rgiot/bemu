//! Vortex's RAM card on a whole machine: a program of our own that moves its RAM in and out, and
//! its BOS ROMs, which count the card's RAM and run BASIC programs across its banks.
#![cfg(feature = "ext-vortex")]

use crate::common;
use bemu::crtc::CrtcType;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};
use bemu::vortex::{Bos, Size, VortexRam, BLOCK};
use bemu::z80::{HasValue, Reg16};

fn machine(model: CpcModel) -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder.set_model(model);
    builder.build()
}

/// A `model` with the card, started: BOS has counted its RAM.
fn started(model: CpcModel, size: Size, bos: Bos, precision: Precision) -> Motherboard {
    let mut mb = machine(model);
    mb.set_precision(precision);
    mb.try_plug_expansion(Box::new(VortexRam::with_bundled_rom(size, bos)))
        .unwrap();
    mb.restart();
    common::run_us(&mut mb, 4_000_000);
    mb
}

fn card(mb: &Motherboard) -> &VortexRam {
    mb.expansion_port()
        .and_then(|port| port.device::<VortexRam>())
        .unwrap()
}

fn typed(mb: &mut Motherboard, text: &str, then_us: u64) {
    let mut typist = bemu::typist::Typist::new(text, 0.0, Default::default());
    while !typist.is_done() {
        typist.update(mb);
        common::run_us(mb, 5_000);
    }
    common::run_us(mb, then_us);
}

fn screen(mb: &Motherboard) -> String {
    common::screen_lines(mb).join("\n")
}

/// The lower half, from a program above it: the block 1 then the block 2 take a byte each at &1000,
/// the CPC's RAM keeps its own, and the firmware's ROM hides the card's RAM from a read but not
/// from a write. What is read is noted at &A100.
fn lower() -> &'static [u8] {
    cpclib_macros::assemble!(
        "
        org 0xa000
        di
        ld bc,0x7fac : out (c),c
        ld bc,0xfbbd : ld a,0x21 : out (c),a
        ld a,0x11 : ld (0x1000),a
        ld a,0x22 : out (c),a
        ld a,0x22 : ld (0x1000),a
        ld a,0x21 : out (c),a
        ld a,(0x1000) : ld (0xa100),a
        ld a,0x22 : out (c),a
        ld a,(0x1000) : ld (0xa101),a
        ld a,(0x9000) : ld (0xa102),a
        ld a,0x02 : out (c),a
        ld a,(0x1000) : ld (0xa103),a
        ld a,0x21 : out (c),a
        ld bc,0x7f8c : out (c),c
        ld a,(0x1000) : ld (0xa104),a
        ld bc,0x7fa8 : out (c),c
        ld a,(0x0000) : ld (0xa105),a
        ld a,0x77 : ld (0x0000),a
        ld bc,0x7fac : out (c),c
        ld a,(0x0000) : ld (0xa106),a
        ld bc,0x7f54 : out (c),c
        ld a,(0x1000) : ld (0xa107),a
        ld bc,0x7f8c : out (c),c
        xor a : ld bc,0xfbbd : out (c),a
stay
        jr stay
        "
    )
}

/// The upper half, from a program under it: the byte the Gate Array ignores moves the card's RAM
/// to &8000-&FFFF, at its own addresses of the block. What is read is noted at &4100.
fn upper() -> &'static [u8] {
    cpclib_macros::assemble!(
        "
        org 0x4000
        di
        ld bc,0xfbbd : ld a,0x27 : out (c),a
        ld bc,0x7f8c : out (c),c
        ld bc,0x7fec : out (c),c
        ld a,0x33 : ld (0x9000),a
        ld a,0x44 : ld (0xffff),a
        ld a,(0x9000) : ld (0x4100),a
        ld a,(0xffff) : ld (0x4101),a
        ld a,(0x1000) : ld (0x4102),a
        ld bc,0x7f8c : out (c),c
        ld a,(0x9000) : ld (0x4103),a
        xor a : ld bc,0xfbbd : out (c),a
stay
        jr stay
        "
    )
}

#[test]
fn a_program_moves_a_half_of_a_block_in_and_out() {
    for precision in [Precision::Ga, Precision::Nop] {
        let mut mb = machine(CpcModel::Cpc464);
        mb.set_precision(precision);
        mb.try_plug_expansion(Box::new(VortexRam::with_bundled_rom(Size::Sp512, Bos::V21)))
            .unwrap();
        mb.write_buffer(0xa000, lower());
        mb.write_buffer(0x4000, upper());
        mb.write_byte(0x1000, 0xee);
        mb.write_byte(0x9000, 0xdd);
        mb.write_byte(0x0000, 0x99);
        mb.cpu_mut().reg16_mut(Reg16::Pc).set(0xa000);
        common::run_us(&mut mb, 2_000);
        let noted: [u8; 8] = std::array::from_fn(|at| mb.read_byte(0xa100 + at as u16));
        // the block 1's, the block 2's, the upper half (the CPC's), &FBBD without its bit 5 (the
        // CPC's), the Gate Array's byte without its bit 5 (the CPC's), the firmware's first byte
        // (LD BC,&7F89) over the card's RAM, the byte written under it, and the block 1's again
        // after a colour
        assert_eq!(
            noted,
            [0x11, 0x22, 0xdd, 0xee, 0xee, 0x01, 0x77, 0x11],
            "{precision:?}"
        );
        assert_eq!(
            mb.read_byte(0x1000),
            0xee,
            "{precision:?}: the CPC's RAM kept its byte"
        );
        assert_eq!(
            mb.read_byte(0x0000),
            0x99,
            "{precision:?}: under the ROM too"
        );
        let ram = card(&mb).ram();
        assert_eq!(
            (ram[BLOCK + 0x1000], ram[2 * BLOCK + 0x1000], ram[BLOCK]),
            (0x11, 0x22, 0x77),
            "{precision:?}"
        );

        mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x4000);
        common::run_us(&mut mb, 2_000);
        let noted: [u8; 4] = std::array::from_fn(|at| mb.read_byte(0x4100 + at as u16));
        // the card's two bytes, the lower half (the CPC's), and the CPC's again
        assert_eq!(noted, [0x33, 0x44, 0xee, 0xdd], "{precision:?}");
        let ram = card(&mb).ram();
        assert_eq!(
            (ram[7 * BLOCK + 0x9000], ram[7 * BLOCK + 0xffff]),
            (0x33, 0x44),
            "{precision:?}"
        );
        assert_eq!(
            mb.read_byte(0x9000),
            0xdd,
            "{precision:?}: the CPC's RAM kept its byte"
        );
    }
}

/// BOS counts the blocks when the CPC starts, and names the card it finds: the same at both
/// precisions, the card's RAM left the same.
#[test]
fn bos_names_the_card_it_finds() {
    let on_ticks = started(CpcModel::Cpc464, Size::Sp512, Bos::V21, Precision::Ga);
    let by_nops = started(CpcModel::Cpc464, Size::Sp512, Bos::V21, Precision::Nop);
    assert!(
        screen(&on_ticks).contains("BOS 2.1 SP512 (C)1987 vortex GmbH"),
        "{}",
        screen(&on_ticks)
    );
    assert_eq!(screen(&on_ticks), screen(&by_nops));
    assert!(card(&on_ticks).ram() == card(&by_nops).ram());

    let cpc664 = started(
        CpcModel::Cpc664,
        Size::Sp320,
        Bos::V21For664,
        Precision::Auto,
    );
    assert!(
        screen(&cpc664).contains("BOS 2.1 SP320 664"),
        "{}",
        screen(&cpc664)
    );

    // BOS 1.0: banks of 32K (the CPC's own is one), the program's RAM, the data's
    let first = started(CpcModel::Cpc464, Size::Sp64, Bos::V10, Precision::Auto);
    let words: Vec<String> = common::screen_lines(&first)
        .iter()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert!(
        words.iter().any(|line| line.contains("2 64K 32K")),
        "{}",
        screen(&first)
    );
}

/// BOS 1.0's banked BASIC: bytes poked and peeked in the banks, in either half, and a GOSUB to
/// a line of another bank.
#[test]
fn a_basic_program_runs_across_the_banks() {
    let mut mb = started(CpcModel::Cpc464, Size::Sp512, Bos::V10, Precision::Auto);
    typed(&mut mb, "|BOS\n", 4_000_000);
    typed(
        &mut mb,
        "CLS:DEFINT a-z:|POKE,1,16384,254:|POKE,3,50000,77:|POKE,0,16385,12\n",
        1_000_000,
    );
    typed(
        &mut mb,
        "a=0:|PEEK,1,16384,@a:b=0:|PEEK,3,50000,@b:c=0:|PEEK,0,16385,@c:PRINT a;b;c\n",
        2_000_000,
    );
    assert!(screen(&mb).contains(" 254  77  12"), "{}", screen(&mb));
    assert_eq!(
        card(&mb).ram()[16384],
        254,
        "the bank 1 is the first block's lower half"
    );
    typed(&mut mb, "CLS:|BANK,1\n10 PRINT \"in bank 1\":|RETURN\n|BANK,0\n10 |GOSUB,1,10\n20 PRINT \"back\"\nRUN\n", 3_000_000);
    let lines = common::screen_lines(&mb);
    let at = lines
        .iter()
        .position(|line| line.starts_with("in bank 1"))
        .unwrap_or_else(|| panic!("{}", lines.join("\n")));
    assert!(lines[at + 1].starts_with("back"), "{}", lines.join("\n"));
}

/// The card goes inside a 464 or a 664 with their socketed chips: the machine keeps it out of the
/// others, and takes it out when it becomes one of them.
#[test]
fn the_card_goes_only_in_the_machines_it_was_made_for() {
    let new = || Box::new(VortexRam::with_bundled_rom(Size::Sp64, Bos::V21));
    for model in CpcModel::ALL {
        let mut mb = machine(model);
        let fits = matches!(model, CpcModel::Cpc464 | CpcModel::Cpc664);
        assert_eq!(mb.try_plug_expansion(new()).is_ok(), fits, "{model:?}");
        assert_eq!(mb.has_expansion::<VortexRam>(), fits, "{model:?}");
        // the way that tells nothing keeps it out as well
        let mut mb = machine(model);
        mb.plug_expansion(new());
        assert_eq!(mb.has_expansion::<VortexRam>(), fits, "{model:?}");
    }
    // a 464 becomes a 664 with its card, a 6128 or a CPC+ without
    for (model, stays) in [
        (CpcModel::Cpc664, true),
        (CpcModel::Cpc6128, false),
        (CpcModel::Cpc464Plus, false),
    ] {
        let mut mb = machine(CpcModel::Cpc464);
        mb.try_plug_expansion(new()).unwrap();
        mb.change_model(model);
        assert_eq!(mb.has_expansion::<VortexRam>(), stays, "{model:?}");
    }
    // the cost-down 464 (CRTC 4): its Gate Array is soldered
    let mut mb = machine(CpcModel::Cpc464);
    mb.try_plug_expansion(new()).unwrap();
    mb.change_crtc(CrtcType::Crtc1A).unwrap();
    assert!(mb.has_expansion::<VortexRam>());
    mb.change_crtc(CrtcType::Crtc4).unwrap();
    assert!(!mb.has_expansion::<VortexRam>());
    assert!(mb.try_plug_expansion(new()).is_err());
}

/// A saved state of the machine comes with the card's: its RAM and its registers.
#[test]
fn the_state_of_the_machine_keeps_the_card() {
    let mut mb = machine(CpcModel::Cpc464);
    mb.try_plug_expansion(Box::new(VortexRam::with_bundled_rom(Size::Sp128, Bos::V21)))
        .unwrap();
    mb.write_buffer(0xa000, lower());
    mb.cpu_mut().reg16_mut(Reg16::Pc).set(0xa000);
    // (stopped with the block 1 in the lower half: before the program's OUT of &22)
    while mb.cpu().reg16(Reg16::Pc).value() != 0xa014 {
        mb.execute_next_opcode_no_video();
    }
    assert_eq!(
        (card(&mb).block(), card(&mb).mapped_half()),
        (1, Some(false))
    );
    assert_eq!(mb.replayable(), Ok(()), "a session can be recorded with it");
    let state = mb.save_state();
    let (cards, without) = mb.device_states();
    assert!(without.is_empty() && cards.iter().any(|(code, _)| code == b"VRTX"));

    let mut other = machine(CpcModel::Cpc464);
    other
        .try_plug_expansion(Box::new(VortexRam::with_bundled_rom(Size::Sp128, Bos::V21)))
        .unwrap();
    other.restore_state(&state).unwrap();
    let cards: Vec<([u8; 4], &[u8])> = cards
        .iter()
        .map(|(code, bytes)| (*code, bytes.as_slice()))
        .collect();
    other.restore_device_states(&cards).unwrap();
    assert_eq!(
        (card(&other).block(), card(&other).mapped_half()),
        (1, Some(false))
    );
    assert_eq!(card(&other).ram()[BLOCK + 0x1000], 0x11);
    assert!(card(&other).ram() == card(&mb).ram());
}
