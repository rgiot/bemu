//! The board at the precision of a NOP (`Precision::Nop`, the short cuts: every function named
//! `shortcut_`) against the board stepped on the Gate Array's ticks (`Precision::Ga`, the
//! reference), side by side. After every instruction the two machines have the same state but
//! for what only the Gate Array's pixels read, and gave the monitor the same syncs on every
//! tick. The RAM is compared now and then, and at the end, and the sound samples at the end.
//!
//! This is the oracle of the short cuts: a machine has nothing to rebuild when it goes from one
//! precision to the other, and a state saved under one runs under the other.
//!
//! `Precision::Auto` must show more: the colour of the ticks on every tick (`same_picture`),
//! by the short cuts too. `side_by_side` compares the whole state, for a board something keeps on
//! the ticks.
//! `examples/shadow.rs` runs the same comparison over a CSL script (a game, a demo), in a
//! release build.

use bemu::crtc::CrtcType;
use bemu::ga::GateArrayType;
use bemu::motherboard::{CpcModel, Fallback, Motherboard, MotherboardBuilder, Precision};
use bemu::psg::AudioConfig;

/// A machine on the ticks and one at the auto precision, built alike.
fn pair(configure: impl Fn(&mut MotherboardBuilder)) -> (Motherboard, Motherboard) {
    let build = |precision| {
        let mut builder = MotherboardBuilder::default();
        builder.enable_interruptions();
        configure(&mut builder);
        builder.set_precision(precision);
        builder.build()
    };
    (build(Precision::Ga), build(Precision::Auto))
}

/// Run the two machines for `t_states`, an instruction at a time, and stop on the first
/// difference: the instruction, and what differs.
fn side_by_side(name: &str, reference: &mut Motherboard, stepped: &mut Motherboard, t_states: usize) {
    assert_eq!(reference.precision(), Precision::Ga);
    let end = reference.t_state_counter().value() + t_states;
    let mut instructions = 0u64;
    while reference.t_state_counter().value() < end {
        let pc = reference.cpu().pc();
        let at = reference.t_state_counter().value();
        let expected = reference.execute_next_opcode();
        let got = stepped.execute_next_opcode();
        let ticks = expected.len();
        if let Some(tick) = (0..ticks.max(got.len())).find(|&i| expected.get(i) != got.get(i)) {
            panic!(
                "{name}: the instruction at &{pc:04X} (T-state {at}) gives another picture on \
                 its tick {tick} of {ticks} ({} with the stepper): {:?} for {:?}",
                got.len(),
                got.get(tick),
                expected.get(tick),
            );
        }
        if reference.save_state() != stepped.save_state() {
            let differing: Vec<&str> = reference
                .state_parts()
                .iter()
                .zip(stepped.state_parts())
                .filter(|((_, a), (_, b))| a != b)
                .map(|((part, _), _)| *part)
                .collect();
            panic!(
                "{name}: after the instruction at &{pc:04X} (T-state {at}, {ticks} ticks) the \
                 state differs in {differing:?}"
            );
        }
        instructions += 1;
        if instructions % 50_000 == 0 {
            assert_eq!(reference.state_hash(), stepped.state_hash(), "{name}: the RAM, by T-state {at}");
        }
    }
    assert_eq!(reference.state_hash(), stepped.state_hash(), "{name}: the RAM at the end");
    assert_eq!(reference.quarters_run(), 0, "{name}: the reference is on the ticks");
}

/// The share of `machine`'s T-states that took the short cuts.
fn shortcut_share(machine: &Motherboard) -> f64 {
    machine.quarters_run() as f64 / machine.t_state_counter().value() as f64
}

/// A machine on the ticks and one at the precision of a NOP, built alike.
fn pair_at_nop(configure: impl Fn(&mut MotherboardBuilder)) -> (Motherboard, Motherboard) {
    let (reference, mut stepped) = pair(configure);
    stepped.set_precision(Precision::Nop);
    (reference, stepped)
}

/// Run the two machines for `t_states`, an instruction at a time then many in a row (see
/// [`runs`]): the machine at the precision of a NOP must run the same program as the reference.
/// After every instruction, or run of them, the two have the same state but for what only the picture reads, and gave the monitor the same syncs on
/// every tick; the RAM is compared now and then.
fn same_program(name: &str, reference: &mut Motherboard, stepped: &mut Motherboard, t_states: usize) {
    compared(name, reference, stepped, t_states, false);
}

/// [`same_program`], and the same colour on every tick: what the auto precision owes.
fn same_picture(name: &str, reference: &mut Motherboard, stepped: &mut Motherboard, t_states: usize) {
    compared(name, reference, stepped, t_states, true);
}

/// The T-states of the runs of a comparison, one after the other: a stretch of single
/// instructions (0), which a difference is easiest to find in, then one of runs of any length
/// up to a few lines, now and then a frame, whose instructions follow each other with no look
/// at the machine between them: how a host runs it.
fn runs() -> impl Iterator<Item = usize> {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) % below
    };
    let (mut left, mut single) = (0, false);
    std::iter::repeat_with(move || {
        if left == 0 {
            single = !single;
            left = if single { 500 + random(2_000) } else { 20 + random(60) };
        }
        left -= 1;
        match (single, random(50)) {
            (true, _) => 0,
            (false, 0) => 80_000,
            (false, 1..25) => 1 + random(60) as usize,
            (false, _) => 1 + random(1_500) as usize,
        }
    })
}

/// The two above, and the same sound samples. True when something was heard.
fn compared(name: &str, reference: &mut Motherboard, stepped: &mut Motherboard, t_states: usize, colours: bool) -> bool {
    let end = reference.t_state_counter().value() + t_states;
    let mut instructions = 0u64;
    let ram = |machine: &Motherboard| -> Vec<[u8; 0x4000]> {
        machine.ram_banks().into_iter().copied().collect()
    };
    for machine in [&mut *reference, &mut *stepped] {
        machine.set_audio_output(Some(AudioConfig::stereo(44_100)));
    }
    let mut runs = runs();
    while reference.t_state_counter().value() < end {
        let pc = reference.cpu().pc();
        let at = reference.t_state_counter().value();
        let run = runs.next().unwrap();
        let [expected, got] = [&mut *reference, &mut *stepped].map(|machine| {
            if run == 0 {
                return machine.execute_next_opcode();
            }
            let mut shown = Vec::with_capacity(4 * run + 100);
            machine.run_to(&mut |tick| shown.push(tick), at + run);
            shown
        });
        let ticks = expected.len();
        assert_eq!(got.len(), ticks, "{name}: the {run} T-states from &{pc:04X} (T-state {at})");
        if let Some(tick) = (0..ticks).find(|&i| expected[i].1 != got[i].1) {
            panic!(
                "{name}: the instruction, or the run of {run}, at &{pc:04X} (T-state {at}) gives \
                 another sync on its tick {tick} of {ticks}: {:?} for {:?}",
                got[tick].1, expected[tick].1,
            );
        }
        if let Some(tick) = (0..ticks).find(|&i| colours && expected[i].0 != got[i].0) {
            panic!(
                "{name}: the instruction, or the run of {run}, at &{pc:04X} (T-state {at}) gives \
                 another colour on its tick {tick} of {ticks}: {:?} for {:?}",
                got[tick].0, expected[tick].0,
            );
        }
        let (a, b) = (reference.state_parts_without_pixels(), stepped.state_parts_without_pixels());
        if a != b {
            let differing: Vec<&str> =
                a.iter().zip(&b).filter(|(a, b)| a != b).map(|((part, _), _)| *part).collect();
            // (the video chips field by field: the lines that differ)
            let (ours, theirs) =
                (reference.video_described_without_pixels(), stepped.video_described_without_pixels());
            let lines: Vec<String> = ours
                .lines()
                .zip(theirs.lines())
                .filter(|(a, b)| a != b)
                .map(|(a, b)| format!("{} (for {})", b.trim(), a.trim()))
                .collect();
            panic!(
                "{name}: after the instruction, or the run of {run}, at &{pc:04X} (T-state {at}, \
                 {ticks} ticks) the state differs in {differing:?} {lines:#?}"
            );
        }
        instructions += 1;
        if instructions % 50_000 == 0 {
            assert!(ram(reference) == ram(stepped), "{name}: the RAM, by T-state {at}");
        }
    }
    assert!(ram(reference) == ram(stepped), "{name}: the RAM at the end");
    // (every sample, to the bit)
    let sound = reference.take_audio_samples();
    assert!(!sound.is_empty(), "{name}: the sound is made");
    assert!(sound == stepped.take_audio_samples(), "{name}: the sound");
    sound.windows(3).any(|samples| samples[0] != samples[2])
}

/// At the precision of a NOP the firmware starts as on the ticks, on the boards whose picture
/// is then made a character at a time (a CPC with its Gate Array, a cost-down CPC).
#[test]
fn the_firmware_runs_the_same_program_at_the_precision_of_a_nop() {
    let boards: [(&str, CpcModel, Option<CrtcType>); 6] = [
        ("6128, CRTC 0", CpcModel::Cpc6128, Some(CrtcType::Crtc0)),
        ("6128, CRTC 1", CpcModel::Cpc6128, Some(CrtcType::Crtc1A)),
        ("6128, CRTC 2", CpcModel::Cpc6128, Some(CrtcType::Crtc2)),
        ("6128, CRTC 4", CpcModel::Cpc6128, Some(CrtcType::Crtc4)),
        ("464", CpcModel::Cpc464, None),
        ("6128 Plus", CpcModel::Cpc6128Plus, None),
    ];
    for (name, model, crtc) in boards {
        let (mut reference, mut stepped) = pair_at_nop(|builder| {
            builder.set_model(model);
            if let Some(crtc) = crtc {
                builder.set_crtc(crtc);
            }
        });
        same_program(name, &mut reference, &mut stepped, 2_800_000);
        // (the comparison says nothing if the short cuts were not taken)
        assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
        // (and most of them in one step, off the ticks)
        let quiet = stepped.quiet_quarters_run() as f64 / stepped.t_state_counter().value() as f64;
        assert!(quiet > 0.8, "{name}: {quiet} of the T-states in quiet quarters");
    }
}

/// At the auto precision the firmware starts with the colours of the ticks on every tick, from
/// the reset on: by the short cuts on the boards that have them proven, on the ticks on a
/// CPC+ (the whole state of the ticks, then).
#[test]
fn the_firmware_is_shown_by_auto_as_by_the_ticks() {
    let boards: [(&str, CpcModel, Option<CrtcType>, bool); 7] = [
        ("6128, CRTC 0", CpcModel::Cpc6128, Some(CrtcType::Crtc0), false),
        ("6128, CRTC 1", CpcModel::Cpc6128, Some(CrtcType::Crtc1A), false),
        ("6128, CRTC 2", CpcModel::Cpc6128, Some(CrtcType::Crtc2), false),
        ("6128, CRTC 4", CpcModel::Cpc6128, Some(CrtcType::Crtc4), false),
        ("6128, CRTC 0, 40007", CpcModel::Cpc6128, Some(CrtcType::Crtc0), true),
        ("464", CpcModel::Cpc464, None, false),
        ("6128 Plus", CpcModel::Cpc6128Plus, None, false),
    ];
    for (name, model, crtc, older) in boards {
        let (mut reference, mut stepped) = pair(|builder| {
            builder.set_model(model);
            if let Some(crtc) = crtc {
                builder.set_crtc(crtc);
            }
            if older {
                builder.set_gate_array_type(GateArrayType::Ga40007_8);
            }
        });
        assert_eq!(stepped.precision_shown(), "auto");
        same_picture(name, &mut reference, &mut stepped, 2_800_000);
        assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
    }
}

/// The precision is a setting, not a part of the machine: changing it edits nothing, and a
/// state saved at one runs at the other. What only the Gate Array's pixels read comes back
/// with the ticks, within a frame.
#[test]
fn the_precision_is_not_in_the_state() {
    let (mut reference, mut stepped) = pair_at_nop(|builder| {
        builder.set_model(CpcModel::Cpc6128);
    });
    same_program("before", &mut reference, &mut stepped, 400_000);
    let saved = stepped.save_state();
    stepped.set_precision(Precision::Ga);
    assert_eq!(stepped.save_state(), saved, "a change of precision is not an edit");
    stepped.set_precision(Precision::Nop);

    // the state of each put in the other: the two go on with the same program
    let from_shortcuts = stepped.save_state();
    reference.restore_state(&from_shortcuts).unwrap();
    let from_ticks = reference.save_state();
    stepped.restore_state(&from_ticks).unwrap();
    assert_eq!(reference.precision(), Precision::Ga);
    assert_eq!(stepped.precision(), Precision::Nop);
    same_program("exchanged", &mut reference, &mut stepped, 400_000);

    // on the ticks again, the two are one machine after a frame
    stepped.set_precision(Precision::Ga);
    same_program("a frame", &mut reference, &mut stepped, 312 * 64 * 4);
    side_by_side("after", &mut reference, &mut stepped, 400_000);
}

/// What a debugger watches on every tick keeps the board on the ticks, whatever precision is
/// asked, for as long as it does: the board says so. A card on the expansion port does not.
#[test]
fn what_is_watched_on_every_tick_keeps_the_board_on_the_ticks() {
    let mut builder = MotherboardBuilder::default();
    builder.set_precision(Precision::Nop).plug::<bemu::mice::KempstonMouse>();
    let mut machine = builder.build();
    assert_eq!(machine.ticks_forced_by(), None);
    assert_eq!((machine.precision_in_force(), machine.precision_shown()), (Precision::Nop, "nop"));
    machine.watch_syncs(true);
    assert_eq!(machine.ticks_forced_by(), Some("watch"));
    assert_eq!((machine.precision_in_force(), machine.precision_shown()), (Precision::Ga, "ga (watch)"));
    for _ in 0..1000 {
        machine.execute_next_opcode();
    }
    assert_eq!(machine.quarters_run(), 0);
    machine.watch_syncs(false);
    assert_eq!(machine.precision_in_force(), Precision::Nop);
}

/// `program` at &8000 on the two machines once their firmware has started, on a screen of bytes
/// of every kind.
fn program_on_both(machines: [&mut Motherboard; 2], program: &[u8]) {
    for machine in machines {
        let end = machine.t_state_counter().value() + 3_200_000;
        while machine.t_state_counter().value() < end {
            machine.execute_next_opcode();
        }
        for at in 0xc000..=0xffffu16 {
            let [low, high] = at.to_le_bytes();
            machine.write_byte(at, low.wrapping_add(high).rotate_left(1) ^ low.wrapping_mul(37));
        }
        for (at, byte) in program.iter().enumerate() {
            machine.write_byte(0x8000 + at as u16, *byte);
        }
        machine.set_pc(0x8000);
        // (the character on its way as the screen changed under it is over: the two precisions
        // read its bytes at other times)
        for _ in 0..8 {
            machine.execute_next_opcode();
        }
    }
}

/// A RAM card beyond 512K watches the Z80's outputs (the bank's high bits are on A8-A10 of the
/// port) and gives its RAM to its reads and writes: it does not need the ticks. A program that
/// selects any bank of the 4M, writes, reads and runs code there, beside the 512K the machine
/// has inside: the same program, the same RAM and, by an auto, the same picture as the ticks.
#[test]
fn a_large_ram_card_does_not_need_the_ticks() {
    #[rustfmt::skip]
    let mut program = vec![
        0xf3, 0x31, 0x00, 0xbf,       // di: ld sp,&bf00
        0x01, 0x8d, 0x7f, 0xed, 0x49, // mode 1, no ROM
        0x21, 0x34, 0x12,             // ld hl,&1234
    ];
    let [low, high] = (0x8000 + program.len() as u16).to_le_bytes();
    #[rustfmt::skip]
    program.extend([
        0x54, 0x5d, 0x29, 0x29, 0x19, 0x23,             // hl = 5 hl + 1: any value after any other
        0x7c, 0xe6, 0x07, 0xf6, 0x78, 0x47,             // b: &78 to &7f, the 512K
        0x7d, 0xf6, 0xc4, 0xed, 0x79,                   // out (c),l or &c4: a bank at &4000
        0x22, 0x10, 0x40, 0xed, 0x5b, 0x10, 0x40,       // ld (&4010),hl: ld de,(&4010)
        0x3e, 0xc9, 0x32, 0x00, 0x40, 0xcd, 0x00, 0x40, // a RET there, called
        0x7d, 0xe6, 0x07, 0xf6, 0x78, 0x47,             // another 512K
        0x7c, 0xe6, 0x3a, 0xf6, 0xc1, 0xed, 0x79,       // its bank at &c000 (&c1 and &c3)
        0x7d, 0x32, 0x34, 0xc0, 0x3a, 0x34, 0xc0,       // ld (&c034),a: ld a,(&c034)
        0x01, 0xc0, 0x7f, 0xed, 0x49,                   // the base 64K
        0x22, 0x00, 0xc1,                               // ld (&c100),hl: on the screen
        0xc3, low, high,
    ]);
    for (model, banks) in [(CpcModel::Cpc6128, 64), (CpcModel::Cpc6128, 9), (CpcModel::Cpc6128Plus, 64)] {
        for precision in [Precision::Nop, Precision::Auto] {
            let name = format!("{model:?}, {banks} banks, {precision:?}");
            let (mut reference, mut stepped) = pair(|builder| {
                builder.set_model(model);
                builder.plug_large_ram_expansion(banks);
            });
            stepped.set_precision(precision);
            assert_eq!((stepped.ticks_forced_by(), stepped.precision_in_force()), (None, Precision::Nop), "{name}");
            program_on_both([&mut reference, &mut stepped], &program);
            compared(&name, &mut reference, &mut stepped, 1_200_000, precision == Precision::Auto);
            assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
            let used = reference.ram_banks().iter().filter(|bank| bank[0] == 0xc9).count();
            assert!(used > banks.min(32), "{name}: {used} banks written");
        }
    }
}

/// The printer port's latch takes the bus as an output of the Z80 ends, and what is plugged there
/// has its microseconds: neither needs the ticks. A program that writes any byte there at any
/// time and looks at BUSY: the same program (which has read BUSY), the same sound (a
/// Digiblaster), the same picture by an auto and the same printer as the ticks.
#[test]
fn a_device_on_the_printer_port_does_not_need_the_ticks() {
    #[rustfmt::skip]
    let mut program = vec![
        0xf3, 0x31, 0x00, 0xbf,       // di: ld sp,&bf00
        0x01, 0x8d, 0x7f, 0xed, 0x49, // mode 1, no ROM
        0x21, 0x34, 0x12,             // ld hl,&1234
    ];
    let [low, high] = (0x8000 + program.len() as u16).to_le_bytes();
    #[rustfmt::skip]
    program.extend([
        0x54, 0x5d, 0x29, 0x29, 0x19, 0x23,             // hl = 5 hl + 1: any value after any other
        0x7c, 0x06, 0xef, 0xed, 0x79,                   // a byte
        0x7d, 0xe6, 0x1f, 0x3c, 0x47, 0x10, 0xfe,       // djnz: 1 to 32 times
        0x7c, 0xee, 0x80, 0x06, 0xef, 0xed, 0x79,       // /STROBE the other way
        0x06, 0xf5, 0xed, 0x78,                         // in a,(&f5xx): BUSY
        0x01, 0x20, 0x00, 0x09, 0x32, 0x34, 0xc0,       // ld (&c034),a
        0xd3, 0xff,                                     // out (&ff),a: A12 as in A
        0xc3, low, high,
    ]);
    type Plug = fn(&mut MotherboardBuilder);
    let devices: [(&str, Plug); 3] = [
        ("Digiblaster", |builder| { builder.plug_digiblaster(); }),
        ("DMP2000", |builder| { builder.plug_dmp2000(); }),
        ("DMP2000 in its real time", |builder| { builder.plug_dmp2000().set_dmp2000(0, true); }),
    ];
    for (device, plug) in devices {
        for (model, precision) in [
            (CpcModel::Cpc6128, Precision::Nop),
            (CpcModel::Cpc6128, Precision::Auto),
            (CpcModel::Cpc6128Plus, Precision::Auto),
        ] {
            let name = format!("{device}, {model:?}, {precision:?}");
            let (mut reference, mut stepped) = pair(|builder| {
                builder.set_model(model);
                plug(builder);
            });
            stepped.set_precision(precision);
            assert_eq!((stepped.ticks_forced_by(), stepped.precision_in_force()), (None, Precision::Nop), "{name}");
            program_on_both([&mut reference, &mut stepped], &program);
            let before = reference.device_states();
            let heard = compared(&name, &mut reference, &mut stepped, 1_200_000, precision == Precision::Auto);
            assert_eq!(heard, device == "Digiblaster", "{name}: something is heard");
            assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
            assert!(reference.device_states() != before, "{name}: the device was given something");
            assert!(reference.device_states() == stepped.device_states(), "{name}: the device");
        }
    }
}

/// What a program of [`programs_of_a_card`] does, at random, with the card.
#[cfg(all(
    feature = "ext-albireo", feature = "ext-booster", feature = "ext-dandanator", feature = "ext-m4",
    feature = "ext-multiface", feature = "ext-nova", feature = "ext-willy", feature = "ext-xmem"
))]
mod cards {
    use super::*;
    use bemu::booster::{Booster, Model};
    use bemu::ch376::Albireo;
    use bemu::dandanator::Dandanator;
    use bemu::m4::{M4Board, MemoryCard};
    use bemu::multiface::{Multiface2, StopCard as _};
    use bemu::nova::Nova;
    use bemu::sound_cards::PlayCity;
    use bemu::willy::{Opl3Lpt, OPL3_BASE};
    use bemu::xmass::XMass;
    use bemu::xmem::{Switches, XMem};

    enum Does {
        /// OUT a byte: one of these, or any.
        Out(u16, &'static [u8]),
        /// IN, the byte kept on the screen.
        In(u16),
        /// LD A,(address), kept on the screen; the address with any low byte.
        Read(u16),
        /// Any byte to the address, with any low byte.
        Write(u16),
        /// These instructions, as they are.
        Runs(&'static [u8]),
    }
    use Does::*;

    /// A program at &8000 that does each of `does` many times, in any order, with any time
    /// between two, the firmware's interrupts going on.
    fn program(does: &[Does]) -> Vec<u8> {
        let mut random = 0x2545_f491u32;
        let mut any = |among: usize| {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            (random >> 8) as usize % among
        };
        #[rustfmt::skip]
        let mut code = vec![
            0x31, 0x00, 0xbf, // ld sp,&bf00
            // the CURSOR of the CRTC on a line of the screen, a few characters wide of it
            0x01, 0x0e, 0xbc, 0xed, 0x49, 0x01, 0x30, 0xbd, 0xed, 0x49,
            0x01, 0x0f, 0xbc, 0xed, 0x49, 0x01, 0x80, 0xbd, 0xed, 0x49,
            0x01, 0x0a, 0xbc, 0xed, 0x49, 0x01, 0x02, 0xbd, 0xed, 0x49,
            0x01, 0x0b, 0xbc, 0xed, 0x49, 0x01, 0x05, 0xbd, 0xed, 0x49,
            0xfb, // ei
        ];
        for at in 0..700usize {
            let shown = 0xc000 + (at as u16 * 41 & 0x3fff);
            let kept = [0x32, shown as u8, (shown >> 8) as u8];
            match does[any(does.len())] {
                Out(port, among) => {
                    let byte = if among.is_empty() { any(256) as u8 } else { among[any(among.len())] };
                    code.extend([0x01, port as u8, (port >> 8) as u8, 0x3e, byte, 0xed, 0x79]);
                }
                In(port) => {
                    code.extend([0x01, port as u8, (port >> 8) as u8, 0xed, 0x78]);
                    code.extend(kept);
                }
                Read(address) => {
                    code.extend([0x3a, any(256) as u8, (address >> 8) as u8]);
                    code.extend(kept);
                }
                Write(address) => {
                    code.extend([0x3e, any(256) as u8, 0x32, any(256) as u8, (address >> 8) as u8]);
                }
                Runs(instructions) => code.extend(instructions),
            }
            match any(4) {
                0 => code.extend([0x06, 1 + any(60) as u8, 0x10, 0xfe]), // djnz
                1 => code.extend([0xb7, 0xed, 0x4a, 0xe5, 0xe1]),        // adc hl,bc: push hl: pop hl
                2 => code.extend([0x34, 0x35, 0x23]),                    // inc (hl): dec (hl): inc hl
                _ => {}
            }
        }
        code.extend([0xc3, 0x00, 0x80]);
        assert!(code.len() < 0x3000);
        code
    }

    /// The cards of the expansion port say when they need the whole ticks: the rest of the time
    /// goes by the short cuts. A program that uses the card at random runs the same, is heard
    /// the same, leaves the card the same and, by an auto, is shown the same as on the ticks.
    #[test]
    fn a_card_does_not_need_the_ticks_while_it_rests() {
        type Plug = fn(&mut Motherboard);
        let playcity: Plug = |machine| machine.plug_expansion(Box::new(PlayCity::default()));
        let m4: Plug = |machine| {
            machine.plug_expansion(Box::new(M4Board::with_bundled_rom_in_memory(MemoryCard::new()).unwrap()));
        };
        // (the least share of the T-states that is off the ticks)
        let cards: Vec<(&str, Plug, f64, Vec<Does>)> = vec![
            ("a PlayCity used for its AYs", playcity, 0.7, vec![
                Out(0xf984, &[0, 1, 2, 3, 6, 7, 8, 9, 11, 13]), Out(0xf884, &[]),
                Out(0xf988, &[0, 1, 2, 3, 6, 7, 8, 9, 11, 13]), Out(0xf888, &[]),
                // channel 0: a counter or a timer without interrupts, or stopped
                Runs(&[0x01, 0x80, 0xf8, 0x3e, 0x47, 0xed, 0x79, 0x3e, 0x03, 0xed, 0x79]),
                Runs(&[0x01, 0x80, 0xf8, 0x3e, 0x07, 0xed, 0x79, 0x3e, 0x01, 0xed, 0x79]),
                Out(0xf880, &[0x03]), In(0xf880),
            ]),
            ("a PlayCity and its interrupts", playcity, 0.0, vec![
                Out(0xf880, &[]), Out(0xf882, &[]), Out(0xf883, &[]), Out(0xf881, &[0x03]),
                Out(0xf884, &[]), In(0xf880), In(0xf882), In(0xf883), Out(0xf8ff, &[0]),
                Runs(&[0xcd, 0x00, 0xb0]), // (a RETI at &b000)
            ]),
            ("a PlayCity and its NMI", playcity, 0.0, vec![
                // channel 1: counts the CURSOR
                Runs(&[0x01, 0x81, 0xf8, 0x3e, 0x47, 0xed, 0x79, 0x3e, 0x02, 0xed, 0x79]),
                Out(0xf881, &[0x03]), In(0xf881),
            ]),
            ("an M4", m4, 0.4, vec![
                Out(0xdf00, &[0, 6, 7]), Out(0x7f00, &[0x81, 0x89, 0x8c, 0x84]), Read(0xc000), Read(0xe800),
                Write(0xc100), Out(0xfe00, &[]), Runs(&[0xcd, 0x00, 0xb0]),
            ]),
            ("an M4 and a PlayCity", |machine| {
                machine.plug_expansion(Box::new(PlayCity::default()));
                machine.plug_expansion(Box::new(M4Board::with_bundled_rom_in_memory(MemoryCard::new()).unwrap()));
            }, 0.7, vec![Out(0xf884, &[]), Out(0xf984, &[7, 8, 0, 1]), Out(0xdf00, &[0, 7]), Read(0xc000)]),
            ("an Albireo", |machine| machine.plug_expansion(Box::new(Albireo::new(None))), 0.7, vec![
                Out(0xfe81, &[0x01, 0x06, 0x0a, 0x0b, 0x15, 0x22, 0x27]), Out(0xfe80, &[]), In(0xfe80), In(0xfe81),
            ]),
            ("a Booster", |machine| machine.plug_expansion(Box::new(Booster::new(Model::BoosterPlus))), 0.7, vec![
                Out(0xff02, &[]), Out(0xff03, &[]), Out(0xff04, &[]), Out(0xff05, &[]), Out(0xff08, &[]),
                Out(0xff0f, &[]), Out(0xff21, &[]), Out(0xff22, &[]), In(0xff05), In(0xff06), In(0xff11),
                In(0xff23), In(0xff24),
            ]),
            #[cfg(feature = "ext-digiblaster")]
            ("an AmDrum", |machine| machine.plug_expansion(Box::new(bemu::sound_cards::AmDrum::default())), 0.7, vec![
                Out(0xff00, &[]), Out(0xff50, &[]), Out(0xfe50, &[]), In(0xff50),
            ]),
            ("a Kempston mouse", |machine| {
                machine.plug_expansion(Box::new(bemu::mice::KempstonMouse::default()));
            }, 0.7, vec![In(0xfbee), In(0xfbef), In(0xfaef)]),
            ("a Nova", |machine| machine.plug_expansion(Box::new(Nova::new(None).unwrap())), 0.3, vec![
                Out(0xfe82, &[0x48, 0x49, 0x4b, 0x40, 0x00]), Read(0x4000), Write(0x4100), Read(0x5000), Write(0x5000),
            ]),
            ("an X-MEM", |machine| {
                let switches = Switches { writable: true, ..Switches::default() };
                let mut card = XMem::new(None, switches).unwrap();
                for place in 0..32u8 {
                    // (from &80 on: no ROM the firmware would start)
                    card.set_rom(place, Some(&std::array::from_fn::<u8, 0x4000, _>(|at| 0x80 | place ^ at as u8)));
                }
                machine.plug_expansion(Box::new(card));
            }, 0.4, vec![
                // (ROM 7 is the machine's, 5 and &47 the card's; &87 and &C0 nobody's)
                Out(0xdf00, &[7, 5, 0x47, 0x87, 0xc0, 0]), Out(0x7f00, &[0x81, 0x89, 0x8c, 0x84]),
                Read(0xc000), Read(0xe800), Write(0xc100), Read(0x0100),
                // a byte written in the flash: &AA, &55, &A0 where the chip expects them, the byte
                Runs(&[0x01, 0x41, 0xdf, 0xed, 0x49, 0x3e, 0xaa, 0x32, 0x55, 0xd5,
                    0x01, 0x40, 0xdf, 0xed, 0x49, 0x3e, 0x55, 0x32, 0xaa, 0xea,
                    0x01, 0x41, 0xdf, 0xed, 0x49, 0x3e, 0xa0, 0x32, 0x55, 0xd5,
                    0x01, 0x05, 0xdf, 0xed, 0x49, 0x3e, 0x00, 0x32, 0x10, 0xc0,
                    0x01, 0x87, 0xdf, 0xed, 0x49]),
            ]),
            ("an X-MASS", |machine| {
                // (a disc never written has no file)
                let path = std::env::temp_dir().join("bemu_precision_no_such_disc.img");
                machine.plug_expansion(Box::new(XMass::open(&path).unwrap()));
            }, 0.7, vec![
                // what it is, or a sector, read; a check, an order it has not
                Out(0xfd0f, &[0xec, 0x20, 0x40, 0x99]), Out(0xfd0a, &[1, 2]), Out(0xfd0b, &[1, 5]),
                Out(0xfd0e, &[0xe0, 0xa0, 0xf0]), Out(0xfd06, &[0, 4]),
                In(0xfd08), In(0xfd08), In(0xfd08), In(0xfd0f), In(0xfd09), In(0xfd06), Read(0xc000),
            ]),
            ("a Multiface II", |machine| {
                machine.plug_expansion(Box::new(Multiface2::with_bundled_rom()));
            }, 0.7, vec![
                // paged in with the interrupts off, its RAM written and read, paged out
                Runs(&[0xf3, 0x01, 0xe8, 0xfe, 0xed, 0x49, 0x3e, 0x5a, 0x32, 0x00, 0x21, 0x3a, 0x00, 0x21,
                    0x32, 0x20, 0xc0, 0x3a, 0x00, 0x00, 0x32, 0x21, 0xc0, 0x01, 0xea, 0xfe, 0xed, 0x49, 0xfb]),
                Write(0x2100), Read(0x2100),
            ]),
            ("an OPL3LPT", |machine| machine.plug_expansion(Box::new(Opl3Lpt::new(OPL3_BASE))), 0.7, vec![
                // a tone, its registers in any order (&febc the register, &febd its value)
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0x20, 0xed, 0x79, 0x0c, 0x3e, 0x01, 0xed, 0x79]),
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0x40, 0xed, 0x79, 0x0c, 0x3e, 0x10, 0xed, 0x79]),
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0x60, 0xed, 0x79, 0x0c, 0x3e, 0xf0, 0xed, 0x79]),
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0x80, 0xed, 0x79, 0x0c, 0x3e, 0x77, 0xed, 0x79]),
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0xa0, 0xed, 0x79, 0x0c, 0x3e, 0x98, 0xed, 0x79]),
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0x23, 0xed, 0x79, 0x0c, 0x3e, 0x01, 0xed, 0x79]),
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0x63, 0xed, 0x79, 0x0c, 0x3e, 0xf0, 0xed, 0x79]),
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0x83, 0xed, 0x79, 0x0c, 0x3e, 0x77, 0xed, 0x79]),
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0xb0, 0xed, 0x79, 0x0c, 0x3e, 0x31, 0xed, 0x79]),
                Runs(&[0x01, 0xbc, 0xfe, 0x3e, 0xb0, 0xed, 0x79, 0x0c, 0x3e, 0x11, 0xed, 0x79]),
            ]),
            ("a Mirage Imager", |machine| {
                machine.plug_expansion(Box::new(bemu::mirage::MirageImager::with_bundled_rom()));
            }, 0.7, vec![
                // (its page follows the mode; its other ports wait for a program to be stopped)
                Out(0x7f00, &[0x8e, 0x8f]), Out(0xfe00, &[]), Out(0xfc10, &[]), In(0xfc10), Read(0x0100), Write(0x2100),
                Read(0x2100),
            ]),
            #[cfg(feature = "ext-speech")]
            ("an SSA-1", |machine| machine.plug_expansion(Box::new(bemu::sound_cards::Ssa1::default())), 0.7, vec![
                Out(0xfbee, &[0x04, 0x0a, 0x1b, 0x24, 0x37]), In(0xfbee),
            ]),
            #[cfg(feature = "ext-speech")]
            ("a dk'tronics' speech", |machine| {
                machine.plug_expansion(Box::new(bemu::sound_cards::DkSpeech::default()));
            }, 0.7, vec![Out(0xfbfe, &[0x04, 0x4a, 0x9b, 0xe4]), In(0xfbfe)]),
            #[cfg(feature = "ext-speech")]
            ("a Techni-Musique", |machine| {
                machine.plug_expansion(Box::new(bemu::sound_cards::TechniMusique::default()));
            }, 0.7, vec![
                Out(0xfbff, &[0x1a, 0x10]), Out(0xfbfe, &[]), Out(0xfbfe, &[]), Out(0xfbfe, &[]), In(0xfbff),
            ]),
            #[cfg(feature = "ext-play2cpc")]
            ("a Play2CPC", |machine| {
                machine.plug_expansion(Box::new(bemu::sound_cards::Play2Cpc::default()));
            }, 0.4, vec![
                // the AY's registers, a voice of the FM, the timers, the V-ROM
                Out(0xf988, &[0, 1, 7, 8, 0x24, 0x27, 0x28, 0x29, 0x30, 0x40, 0x5c, 0x9c, 0xa0, 0xa4, 0xb0, 0xb4]),
                Out(0xf984, &[0x30, 0x4c, 0xa0, 0xa4, 0xb4]), Out(0xf888, &[]), Out(0xf888, &[]),
                In(0xf988), In(0xf984), In(0xf888), Out(0xdf00, &[0xe0, 0xff, 0, 7]),
                Out(0x7f00, &[0x81, 0x89, 0x8c, 0x84]), Read(0xc000), Write(0xc100), Read(0xc100),
            ]),
            // (which looks at every opcode fetched: on whole ticks, always)
            ("a Dandanator", |machine| machine.plug_expansion(Box::new(Dandanator::new(&[]))), 0.0, vec![
                Runs(&[0xfd, 0xfd, 0x70, 0x00]), Runs(&[0xfd, 0xfd, 0x71, 0x00]), Read(0x4000), Write(0x4000),
            ]),
        ];
        for (card, plug, quiet, does) in cards {
            let mut code = program(&does);
            code.resize(0x3000, 0);
            code.extend([0xed, 0x4d]); // (the RETI)
            for (model, precision) in [
                (CpcModel::Cpc6128, Precision::Auto),
                (CpcModel::Cpc6128Plus, Precision::Auto),
            ] {
                let name = format!("{card}, {model:?}, {precision:?}");
                let (mut reference, mut stepped) = pair(|builder| {
                    builder.set_model(model);
                });
                stepped.set_precision(precision);
                for machine in [&mut reference, &mut stepped] {
                    plug(machine);
                }
                // (a clock starts from the host's: the same for both; not the OPL3LPT's state, whose
                // chip's crate counts below 0 on the registers it does not have, a panic here)
                let mut states = reference.device_states().0;
                states.retain(|(code, _)| code != b"OPL3");
                let states: Vec<_> = states.iter().map(|(code, bytes)| (*code, &bytes[..])).collect();
                stepped.restore_device_states(&states).unwrap();
                assert_eq!((stepped.ticks_forced_by(), stepped.precision_in_force()), (None, Precision::Nop), "{name}");
                program_on_both([&mut reference, &mut stepped], &code);
                let before = reference.device_states();
                let from = (stepped.quiet_quarters_run(), stepped.t_state_counter().value());
                compared(&name, &mut reference, &mut stepped, 800_000, precision == Precision::Auto);
                let share = (stepped.quiet_quarters_run() - from.0) as f64
                    / (stepped.t_state_counter().value() - from.1) as f64;
                eprintln!("{name}: {share:.3} of the T-states off the ticks");
                assert!(share >= quiet, "{name}: {share}");
                // (a card that only takes outputs: no more ticks than with none)
                assert!(card != "an AmDrum" || model != CpcModel::Cpc6128 || share > 0.95, "{name}: {share}");
                // (the program is still at it: it has not run away)
                let pc = reference.cpu().pc();
                assert!((0x8000..0xb002).contains(&pc) || reference.sp() < 0xbf00, "{name}: &{pc:04X}");
                assert!(share < 0.999, "{name}: the card is used");
                assert!(reference.device_states().0 == stepped.device_states().0, "{name}: the card");
                assert!(
                    reference.device_states().0 != before.0 || card == "a Kempston mouse",
                    "{name}: the card was given something"
                );
            }
        }
    }
}

/// The 6128 a CRTC is found in: a 6128 Plus for the CRTC 3 of its ASIC.
fn model_with(crtc: CrtcType) -> CpcModel {
    if crtc == CrtcType::Crtc3 { CpcModel::Cpc6128Plus } else { CpcModel::Cpc6128 }
}

/// The last frame of `machine` once it started, typed `text` and ran 7 s in all.
fn frame_after_typing(machine: &mut Motherboard, text: &str) -> image::RgbImage {
    let mut monitor = bemu::monitor::Monitor::default();
    let mut typist = bemu::autorun::typist(text, machine);
    let end = machine.t_state_counter().value() + 28_000_000;
    let mut last = None;
    while machine.t_state_counter().value() < end {
        typist.update(machine);
        if let Some(frame) = machine.step_video(&mut monitor) {
            last = Some(frame);
        }
    }
    last.expect("a frame")
}

/// At the precision of a NOP the picture is made a character at a time. On a screen nothing
/// changes inside a character of (a text of the firmware, in each of its modes) it is the
/// picture of the ticks, pixel for pixel: the characters stand where the Gate Array's own path
/// puts them (`ga40010::CHARACTER_TICKS`), and a pixel lasts what it lasts in each mode.
#[test]
fn a_steady_screen_is_the_same_picture_at_the_precision_of_a_nop() {
    let screens = [
        (CrtcType::Crtc0, 1, false),
        (CrtcType::Crtc1A, 0, false),
        (CrtcType::Crtc2, 2, false),
        (CrtcType::Crtc4, 1, false),
        (CrtcType::Crtc4, 0, false),
        (CrtcType::Crtc4, 2, false),
        (CrtcType::Crtc3, 1, false),
        (CrtcType::Crtc3, 0, false),
        (CrtcType::Crtc3, 2, false),
        // (the 40007 and 40008, whose pixels run a period late)
        (CrtcType::Crtc0, 1, true),
        (CrtcType::Crtc1A, 0, true),
        (CrtcType::Crtc2, 2, true),
    ];
    let mut failed = false;
    for (crtc, mode, older) in screens {
        let (mut reference, mut stepped) = pair_at_nop(|builder| {
            builder.set_model(model_with(crtc));
            builder.set_crtc(crtc);
            if older {
                builder.set_gate_array_type(GateArrayType::Ga40007_8);
            }
        });
        let text = format!("MODE {mode}:BORDER 13:PEN 3:?\"Fox 0123\"\\(RET)");
        let expected = frame_after_typing(&mut reference, &text);
        let got = frame_after_typing(&mut stepped, &text);
        assert_eq!(expected.dimensions(), got.dimensions(), "{crtc:?}, mode {mode}");
        if expected != got {
            // where the picture of the characters stands against the other, to say it
            let (width, height) = expected.dimensions();
            let differing = |dx: i64| {
                let mut count = 0u64;
                for y in (0..height).step_by(3) {
                    for x in 32..width.saturating_sub(32) {
                        let other = (i64::from(x) + dx) as u32;
                        count += u64::from(expected.get_pixel(x, y) != got.get_pixel(other, y));
                    }
                }
                count
            };
            let best = (-24..=24).min_by_key(|&dx| differing(dx)).unwrap();
            eprintln!(
                "{crtc:?}, mode {mode}, 40007 {older}: {} pixels differ; the least ({}) with the picture moved \
                 by {best}",
                differing(0),
                differing(best),
            );
            failed = true;
        }
        // (the screen is not an empty one: the border, the paper, the text)
        let colours: std::collections::HashSet<_> = expected.pixels().map(|pixel| pixel.0).collect();
        assert!(colours.len() >= 3, "{crtc:?}, mode {mode}: {} colours", colours.len());
    }
    assert!(!failed, "the pictures differ (see above)");
}

/// A CRTC 0 or 2 whose R6 is 0 still shows the first line of its frame, a byte of border and
/// a byte of video in each character (ACCC 18.3.2): the DISPEN of a character is the one of
/// each of its bytes. Games hide their screen this way while they draw it (Bomb Jack, Gryzor).
#[test]
fn a_dispen_that_moves_inside_a_character_is_followed_at_the_precision_of_a_nop() {
    for crtc in [CrtcType::Crtc0, CrtcType::Crtc2] {
        let (mut reference, mut stepped) = pair_at_nop(|builder| {
            builder.set_model(CpcModel::Cpc6128);
            builder.set_crtc(crtc);
        });
        // (a first line of the screen with pixels in it, then no line displayed)
        let text = "MODE 1:PAPER 3:CLS:OUT &BC00,6:OUT &BD00,0\\(RET)";
        let expected = frame_after_typing(&mut reference, text);
        let got = frame_after_typing(&mut stepped, text);
        assert_eq!(reference.crtc_registers()[6], 0, "{crtc:?}: R6");
        // (the line is there: the paper's colour on some pixels of one line only)
        let paper = *expected.get_pixel(expected.width() / 2, expected.height() / 2);
        let lines: Vec<u32> = (0..expected.height())
            .filter(|&y| (0..expected.width()).any(|x| *expected.get_pixel(x, y) != paper))
            .collect();
        assert_eq!(lines.len(), 1, "{crtc:?}: the lines with something displayed, {lines:?}");
        let differing = expected.pixels().zip(got.pixels()).filter(|(a, b)| a != b).count();
        assert_eq!(differing, 0, "{crtc:?}: pixels that differ");
    }
}

/// A write to the CRTC that moves its DISPEN after a character was counted is seen by the Gate
/// Array on the bytes it has not taken yet: the chip's video buffer takes each byte of a
/// character with the DISPEN of that moment, later than the CRTC's count. A program in step
/// with an interrupt writes R0 inside the display of a line, with a character of that line (a
/// CRTC 0 or 2 lowers DISPEN for the second byte of the character R0 names), and writes 63
/// back a few microseconds later, by an `OUT (C),A` or by an OUTI, whose writes do not fall on
/// the same tick of a character. The value goes down by one at each interrupt, through 16
/// characters around the ones the two writes fall in: the write that names the character the
/// CRTC stands on, the write back that falls in the very character R0 names (Shaker's module
/// B does it on a CRTC 2), and the lines R0 ends early. The same with R1, and with R6 written
/// with 0 and back (a CRTC 1 hides its screen at once; the first line of a frame of a CRTC 0
/// or 2 then shows one byte of two).
///
/// The colour of the ticks on every tick, at the auto precision and at the precision of a NOP
/// (nothing here needs the chip's own pixels: the mode does not change).
#[test]
fn a_dispen_moved_by_a_write_is_seen_on_the_bytes_the_gate_array_has_not_taken() {
    let boards = [
        (CrtcType::Crtc0, false),
        (CrtcType::Crtc1A, false),
        (CrtcType::Crtc2, false),
        (CrtcType::Crtc4, false),
        (CrtcType::Crtc3, false),
        // (the 40007 and 40008)
        (CrtcType::Crtc1A, true),
        (CrtcType::Crtc2, true),
    ];
    // (the register, the value written back, whether the value written first is a character
    // of the line)
    let writes = [(0u8, 63u8, true), (1, 40, true), (6, 25, false)];
    let mut failed = Vec::new();
    for (crtc, older) in boards {
        for precision in [Precision::Auto, Precision::Nop] {
            let (mut reference, mut stepped) = pair(|builder| {
                builder.set_model(model_with(crtc));
                builder.set_crtc(crtc);
                if older {
                    builder.set_gate_array_type(GateArrayType::Ga40007_8);
                }
            });
            stepped.set_precision(precision);
            for machine in [&mut reference, &mut stepped] {
                let end = machine.t_state_counter().value() + 3_200_000;
                while machine.t_state_counter().value() < end {
                    machine.execute_next_opcode();
                }
            }
            for (register, back, follows) in writes {
                // out (c),e, or out (c),0
                let first = if follows { 0x59 } else { 0x71 };
                #[rustfmt::skip]
                let program = [
                    0xf3,                                                       // di
                    0x01, 0x8d, 0x7f, 0xed, 0x49,                               // mode 1, no ROM
                    0x01, 0x00, 0xbc, 0xed, 0x49, 0x01, 0x3f, 0xbd, 0xed, 0x49, // R0 63
                    0x01, 0x01, 0xbc, 0xed, 0x49, 0x01, 0x28, 0xbd, 0xed, 0x49, // R1 40
                    0x01, 0x06, 0xbc, 0xed, 0x49, 0x01, 0x19, 0xbd, 0xed, 0x49, // R6 25
                    0x01, register, 0xbc, 0xed, 0x49,                           // the register
                    0x21, 0x00, 0x90,                                           // ld hl,&9000
                    0x16, 0x00,                                                 // ld d,0
                    // the loop, at &802E
                    0xfb, 0x76,                               // ei: halt: character 7 of a line
                    0x06, 0x01, 0x10, 0xfe,                   // ld b,1: djnz
                    0x7a, 0x2f, 0xe6, 0x0f, 0xc6, 20, 0x5f,   // ld a,d: cpl: and 15: add a,20: ld e,a
                    0x14,                                     // inc d
                    0x06, 0xbd,                               // ld b,&bd
                    0xcb, 0x62, 0x20, 0x09,                   // bit 4,d: jr nz to the OUTI
                    0xed, first,                              // the write, at character 23
                    0x00, 0x3e, back, 0xed, 0x79,             // nop: ld a,back: out (c),a
                    0x18, 0xe3,                               // jr to the loop
                    0xed, first,                              // the write
                    0x04, 0xed, 0xa3, 0x2b,                   // inc b: outi: dec hl
                    0x18, 0xdb,                               // jr to the loop
                ];
                assert_eq!((program[0x2e], program[0x4b], program.len()), (0xfb, 0xed, 0x53));
                for machine in [&mut reference, &mut stepped] {
                    for (at, byte) in program.iter().enumerate() {
                        machine.write_byte(0x8000 + at as u16, *byte);
                    }
                    machine.write_byte(0x9000, back);
                    // (the interrupt's routine)
                    machine.write_byte(0x0038, 0xc9);
                    // (the screen: bytes of every kind)
                    for at in 0xc000..=0xffffu16 {
                        let [low, high] = at.to_le_bytes();
                        machine.write_byte(at, low.wrapping_add(high).rotate_left(1) ^ low.wrapping_mul(37));
                    }
                    machine.set_pc(0x8000);
                }
                let name = format!("{crtc:?}, 40007 {older}, {precision:?}, R{register}");
                // (three times the 32 interrupts of the two kinds of write back: each value
                // on a line of the display)
                let compared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    same_picture(&name, &mut reference, &mut stepped, 1_300_000);
                }));
                if compared.is_err() {
                    // (the two machines are no longer at the same place: the next board)
                    failed.push(name);
                    break;
                }
                assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
            }
        }
    }
    assert!(failed.is_empty(), "another picture than the ticks' (see above): {failed:#?}");
}

/// The CRTC's registers written with no care for the screen: R0, R1 or R6 written with a
/// value that follows no line (R0 under the character the CRTC stands on makes it count to
/// 255, a line of 256 characters), and written back a few microseconds later, by an
/// `OUT (C),A` and by an OUTI, in a loop of 44 µs that is in step with nothing. Lines of every
/// length, HSYNCs and VSYNCs cut short or started anywhere: the syncs of the ticks on every
/// tick, their state after every instruction and their colour on every tick, at the auto
/// precision and at the precision of a NOP. (An ASIC gates the VSYNC it sends the monitor by
/// its CRTC's: with HSYNCs missing, the Gate Array's is still on when the CRTC's ends, on the
/// tick of a character.)
#[test]
fn registers_written_with_no_care_for_the_screen_give_the_syncs_and_the_picture_of_the_ticks() {
    let boards = [
        (CrtcType::Crtc0, false),
        (CrtcType::Crtc1A, false),
        (CrtcType::Crtc2, false),
        (CrtcType::Crtc4, false),
        (CrtcType::Crtc0, true),
        (CrtcType::Crtc3, false),
    ];
    // (the register, the value written back, whether the value written first changes)
    let writes = [(0u8, 63u8, true), (1, 40, true), (6, 25, false)];
    let mut failed = Vec::new();
    for (crtc, older) in boards {
        for precision in [Precision::Auto, Precision::Nop] {
            let (mut reference, mut stepped) = pair(|builder| {
                builder.set_model(model_with(crtc));
                builder.set_crtc(crtc);
                if older {
                    builder.set_gate_array_type(GateArrayType::Ga40007_8);
                }
            });
            stepped.set_precision(precision);
            for machine in [&mut reference, &mut stepped] {
                let end = machine.t_state_counter().value() + 3_200_000;
                while machine.t_state_counter().value() < end {
                    machine.execute_next_opcode();
                }
            }
            for (register, back, changes) in writes {
                // out (c),e and out (c),a, or out (c),0
                let (first, second) = if changes { (0x59, 0x79) } else { (0x71, 0x71) };
                #[rustfmt::skip]
                let program = [
                    0xf3,                                                       // di
                    0x01, 0x8d, 0x7f, 0xed, 0x49,                               // mode 1, no ROM
                    0x01, 0x00, 0xbc, 0xed, 0x49, 0x01, 0x3f, 0xbd, 0xed, 0x49, // R0 63
                    0x01, 0x01, 0xbc, 0xed, 0x49, 0x01, 0x28, 0xbd, 0xed, 0x49, // R1 40
                    0x01, 0x06, 0xbc, 0xed, 0x49, 0x01, 0x19, 0xbd, 0xed, 0x49, // R6 25
                    0x01, register, 0xbc, 0xed, 0x49,                           // the register
                    0x06, 0xbd,                                                 // ld b,&bd
                    0x21, 0x00, 0x90,                                           // ld hl,&9000
                    0x11, 0x00, 0x00,                                           // ld de,0
                    // the loop, at &8031: 44 µs
                    0x7b, 0xc6, 44, 0xe6, 0x3f, 0x5f,       // ld a,e: add a,44: and 63: ld e,a
                    0x7a, 0xc6, 0x08, 0x57,                 // ld a,d: add a,8: ld d,a
                    0x30, 0x01, 0x1d,                       // jr nc,+1: dec e (3 µs either way)
                    0xed, first,                            // the write
                    0x00,                                   // nop
                    0x3e, back, 0xed, 0x79,                 // ld a,back: out (c),a
                    0x7b, 0xc6, 16, 0xe6, 0x3f,             // ld a,e: add a,16: and 63
                    0xed, second,                           // the write, 16 µs after the first
                    0x04, 0xed, 0xa3, 0x2b,                 // inc b: outi: dec hl
                    0xc3, 0x31, 0x80,                       // jp to the loop
                ];
                assert_eq!(program[0x31], 0x7b);
                for machine in [&mut reference, &mut stepped] {
                    for (at, byte) in program.iter().enumerate() {
                        machine.write_byte(0x8000 + at as u16, *byte);
                    }
                    machine.write_byte(0x9000, back);
                    // (the screen: bytes of every kind)
                    for at in 0xc000..=0xffffu16 {
                        let [low, high] = at.to_le_bytes();
                        machine.write_byte(at, low.wrapping_add(high).rotate_left(1) ^ low.wrapping_mul(37));
                    }
                    machine.set_pc(0x8000);
                }
                let name = format!("{crtc:?}, 40007 {older}, {precision:?}, R{register}");
                let compared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    same_picture(&name, &mut reference, &mut stepped, 1_200_000);
                }));
                if compared.is_err() {
                    // (the two machines are no longer at the same place: the next board)
                    failed.push(name);
                    break;
                }
                assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
            }
        }
    }
    assert!(failed.is_empty(), "not the machine of the ticks (see above): {failed:#?}");
}

/// The last of `frames` frames of `machine` from now on.
fn frame_after(machine: &mut Motherboard, frames: usize) -> image::RgbImage {
    frames_after(machine, frames).pop().expect("a frame")
}

/// The `frames` frames of `machine` from now on.
fn frames_after(machine: &mut Motherboard, frames: usize) -> Vec<image::RgbImage> {
    let mut monitor = bemu::monitor::Monitor::default();
    let mut seen = Vec::new();
    while seen.len() < frames {
        seen.extend(machine.step_video(&mut monitor));
    }
    seen
}

/// A pen takes its colour from the inks of its own tick, at the precision of a NOP too: a
/// program that writes the border's ink and pen 0's every few microseconds, 39 for its loop so
/// that the writes fall on every place of a line, gives the picture of the ticks, pixel for
/// pixel, in the three modes (a pixel keeps the colour it started with, as the Gate Array's
/// flip-flops have it).
#[test]
fn an_ink_written_anywhere_in_a_line_is_seen_where_the_ticks_show_it() {
    let screens = [
        (CrtcType::Crtc0, 1, false),
        (CrtcType::Crtc1A, 0, false),
        (CrtcType::Crtc2, 2, false),
        (CrtcType::Crtc4, 1, false),
        (CrtcType::Crtc4, 0, false),
        (CrtcType::Crtc4, 2, false),
        (CrtcType::Crtc3, 1, false),
        (CrtcType::Crtc3, 0, false),
        (CrtcType::Crtc3, 2, false),
        // (the 40007 and 40008, whose pixels run a period late)
        (CrtcType::Crtc0, 1, true),
        (CrtcType::Crtc1A, 0, true),
        (CrtcType::Crtc2, 2, true),
    ];
    let mut failed = false;
    let screens = screens
        .into_iter()
        .flat_map(|(crtc, mode, older)| [(crtc, mode, older, false), (crtc, mode, older, true)]);
    for (crtc, mode, older, outi) in screens {
        let (mut reference, mut stepped) = pair_at_nop(|builder| {
            builder.set_model(model_with(crtc));
            builder.set_crtc(crtc);
            if older {
                builder.set_gate_array_type(GateArrayType::Ga40007_8);
            }
        });
        #[rustfmt::skip]
        let with_out: &[u8] = &[
            0xf3,                   // di
            0x01, 0x8c | mode, 0x7f, // ld bc,&7f8c+mode
            0xed, 0x49,             // out (c),c: the mode, no ROM
            // loop: (39 µs)
            0x0e, 0x10, 0xed, 0x49, // the border
            0x3e, 0x4b, 0xed, 0x79, // white
            0x3e, 0x54, 0xed, 0x79, // black
            0x0e, 0x00, 0xed, 0x49, // pen 0
            0x3e, 0x4c, 0xed, 0x79, // red
            0x3e, 0x44, 0xed, 0x79, // blue
            0x18, 0xe6,             // jr loop
        ];
        // (an OUTI writes on another T-state of the microsecond than an OUT (C),r)
        #[rustfmt::skip]
        let with_outi: &[u8] = &[
            0xf3,                   // di
            0x01, 0x8c | mode, 0x7f, // ld bc,&7f8c+mode
            0xed, 0x49,             // out (c),c: the mode, no ROM
            // loop: (49 µs)
            0x01, 0x10, 0x7f, 0xed, 0x49, // the border
            0x21, 0x40, 0x80,       // ld hl,colours
            0x06, 0x80, 0xed, 0xa3, // ld b,&80: outi: white
            0x06, 0x80, 0xed, 0xa3, // black
            0x01, 0x00, 0x7f, 0xed, 0x49, // pen 0
            0x06, 0x80, 0xed, 0xa3, // red
            0x06, 0x80, 0xed, 0xa3, // blue
            0x00,                   // nop
            0x18, 0xe0,             // jr loop
        ];
        let program = if outi { with_outi } else { with_out };
        let mut pictures = Vec::new();
        for machine in [&mut reference, &mut stepped] {
            // (the firmware's screen first: its text is what the pens are read from)
            let end = machine.t_state_counter().value() + 3_200_000;
            while machine.t_state_counter().value() < end {
                machine.execute_next_opcode();
            }
            for (at, byte) in program.iter().enumerate() {
                machine.write_byte(0x8000 + at as u16, *byte);
            }
            for (at, colour) in [0x4b, 0x54, 0x4c, 0x44].into_iter().enumerate() {
                machine.write_byte(0x8040 + at as u16, colour);
            }
            machine.set_pc(0x8000);
            pictures.push(frame_after(machine, 6));
        }
        let (expected, got) = (&pictures[0], &pictures[1]);
        assert_eq!(expected.dimensions(), got.dimensions(), "{crtc:?}, mode {mode}");
        let differing: Vec<(u32, u32)> = expected
            .enumerate_pixels()
            .filter(|(x, y, pixel)| got.get_pixel(*x, *y) != *pixel)
            .map(|(x, y, _)| (x, y))
            .collect();
        if !differing.is_empty() {
            eprintln!(
                "{crtc:?}, mode {mode}, 40007 {older}, OUTI {outi}: {} pixels differ, the first at {:?}",
                differing.len(),
                &differing[..differing.len().min(8)],
            );
            if let Ok(folder) = std::env::var("BEMU_PRECISION_SHOTS") {
                let _ = expected.save(format!("{folder}/inks_{mode}_{outi}_ga.png"));
                let _ = got.save(format!("{folder}/inks_{mode}_{outi}_nop.png"));
            }
            failed = true;
        }
        let colours: std::collections::HashSet<_> = expected.pixels().map(|pixel| pixel.0).collect();
        assert!(colours.len() >= 4, "{crtc:?}, mode {mode}: {} colours", colours.len());
    }
    assert!(!failed, "the pictures differ (see above)");
}

/// Outputs and inputs one after the other, on every place of a microsecond and of a line, at
/// ports that are for several chips at once: The Amazing Megademo writes its bars of colour at
/// &77xx, where the PPI is selected with the Gate Array, and each ink sets or resets a bit of
/// port C, which is the PSG's bus and the keyboard's line. Any byte but a bank of RAM at any of
/// these ports, the disc controller's and its motor's too: the same program, sound and picture as
/// the ticks, on the short cuts but for a few.
#[test]
fn io_at_the_ports_of_several_chips_does_not_need_the_ticks() {
    const PORTS: [u16; 14] = [
        0x7f00, 0x7f00, 0x7700, 0x7700, 0x7400, 0x7500, 0x7600, // the Gate Array, and the PPI
        0xf400, 0xf500, 0xf600, 0xf700, // the PPI
        0xfa7e, 0xfb7e, 0xfb7f, // the drives' motor, the disc controller
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) % below
    };
    for crtc in [CrtcType::Crtc0, CrtcType::Crtc1A, CrtcType::Crtc2, CrtcType::Crtc4, CrtcType::Crtc3] {
        let mut program = vec![0xf3, 0x11, 0x54, 0x4c, 0x21, 0x00, 0xa0]; // di: ld de,&4c54: ld hl,&a000
        for _ in 0..750 {
            let port = PORTS[random(PORTS.len() as u64) as usize];
            // (an ink for most: the screen has to show something of the rest)
            let byte = if random(3) == 0 { random(0xc0) as u8 } else { 0x40 | random(0x20) as u8 };
            let [low, high] = port.to_le_bytes();
            program.extend([0x01, low, high]); // ld bc,port
            match random(6) {
                0 => program.extend([0xed, 0x78]), // in a,(c)
                // ld a,ink: out (low),a (its port: &40xx to &5fxx, all of them at once)
                1 => program.extend([0x3e, 0x40 | byte & 0x1f, 0xd3, low]),
                2 => program.extend([0x36, byte, 0x04, 0xed, 0xa3, 0x2b]), // outi of that byte
                // several in a row, as the demo's
                3 => program.extend([0x3e, byte, 0xed, 0x79, 0xed, 0x49, 0xed, 0x79, 0xed, 0x51]),
                _ => program.extend([0x3e, byte, 0xed, 0x79]), // ld a,byte: out (c),a
            }
            program.extend(std::iter::repeat_n(0x00, random(4) as usize));
        }
        program.extend([0xc3, 0x04, 0x80]); // jp back to the ld hl
        assert!(program.len() < 0x2000);
        let (mut reference, mut stepped) = pair(|builder| {
            builder.set_model(model_with(crtc));
            builder.set_crtc(crtc);
        });
        program_on_both([&mut reference, &mut stepped], &program);
        let (quiet, ran) = (stepped.quiet_quarters_run(), stepped.quarters_run());
        same_picture(&format!("{crtc:?}, I/O anywhere"), &mut reference, &mut stepped, 2_000_000);
        // (the ASIC of a CPC+ looks at an I/O cycle tick by tick)
        if crtc != CrtcType::Crtc3 && crtc != CrtcType::Crtc4 {
            let share = (stepped.quiet_quarters_run() - quiet) as f64 / (stepped.quarters_run() - ran) as f64;
            assert!(share > 0.95, "{crtc:?}: {:.1} % off the ticks", 100.0 * share);
        }
    }
}

/// A mode is taken where the monitor's HSYNC ends: inside the display when the program makes
/// an HSYNC there, the byte in the shift register then decoded in another mode than the one it
/// started in, and shifted at another rate (Horny Bytes Lovers, the Onescreen Colonies,
/// Shaker). A program in step with the lines, which has an HSYNC of its own at character 20
/// of each (R2 written twice a line, R3 too: the line's own HSYNC keeps its width) and asks
/// for another mode on every line, the twelve changes from a mode to another in turn, over a
/// screen of bytes of every kind: the picture of the ticks, pixel for pixel, whatever the
/// width of that HSYNC (the monitor's is cut short under 6 characters, and there is none
/// under 3).
///
/// At the auto precision: the Gate Array's own pixels are run for the bytes on their way
/// (`Ga::keep_detail`). The precision of a NOP takes the mode with its next character.
#[test]
fn a_mode_taken_inside_the_display_is_seen_by_auto_where_the_ticks_show_it() {
    let boards = [
        (CrtcType::Crtc0, false),
        (CrtcType::Crtc1A, false),
        (CrtcType::Crtc4, false),
        (CrtcType::Crtc3, false),
        // (the 40007 and 40008: pens decoded a period late, ones shifted in)
        (CrtcType::Crtc0, true),
        (CrtcType::Crtc1A, true),
    ];
    #[rustfmt::skip]
    let mut program: Vec<u8> = vec![
        0xf3,                         // di
        0x01, 0x8d, 0x7f, 0xed, 0x49, // no ROM: the interrupt's routine is the RET at &0038
        0x01, 0x03, 0xbc, 0xed, 0x49, // R3
        0xfb, 0x76,                   // ei: halt: in step with the line from here on
        0x1e, 0x09, 0x1d, 0x20, 0xfd, // ld e,9: dec e: jr nz
        0x00, 0x00,                   // nop: nop
    ];
    let start = program.len();
    // (R3's places in the program)
    let mut widths = Vec::new();
    // (every change from a mode to another, once)
    let modes = [0u8, 1, 2, 3, 0, 2, 1, 3, 2, 0, 3, 1];
    for (at, mode) in modes.into_iter().enumerate() {
        widths.push(program.len() + 6);
        // a line: 64 µs
        #[rustfmt::skip]
        program.extend([
            0x01, 0x8c | mode, 0x7f, 0xed, 0x49, // the mode, once the line's own HSYNC is over
            0x01, 0x02, 0xbd, 0xed, 0x49,        // R3: the width of the HSYNC to come
            0x01, 0x02, 0xbc, 0xed, 0x49,        // R2
            0x01, 0x14, 0xbd, 0xed, 0x49,        // 20: an HSYNC inside the display
            0x1e, 0x02, 0x1d, 0x20, 0xfd,        // ld e,2: dec e: jr nz
            0x00, 0x00, 0x00,                    // nop: nop: nop
            0x01, 0x2e, 0xbd, 0xed, 0x49,        // R2 46: the line's own HSYNC
            0x01, 0x03, 0xbc, 0xed, 0x49,        // R3
            0x01, 0x0e, 0xbd, 0xed, 0x49,        // 14: its width
        ]);
        if at + 1 < modes.len() {
            program.extend([0x18, 0x00]); // jr to the next line
        } else {
            let [low, high] = (0x8000 + start as u16).to_le_bytes();
            program.extend([0xc3, low, high]); // jp to the first line
        }
    }
    let mut failed = false;
    for (crtc, older) in boards {
        let (mut reference, mut stepped) = pair(|builder| {
            builder.set_model(model_with(crtc));
            builder.set_crtc(crtc);
            if older {
                builder.set_gate_array_type(GateArrayType::Ga40007_8);
            }
        });
        for machine in [&mut reference, &mut stepped] {
            let end = machine.t_state_counter().value() + 3_200_000;
            while machine.t_state_counter().value() < end {
                machine.execute_next_opcode();
            }
        }
        for width in [6u8, 4, 3, 2] {
            for at in &widths {
                assert_eq!(program[*at] & 0xf0, 0);
                program[*at] = width;
            }
            let mut pictures = Vec::new();
            for machine in [&mut reference, &mut stepped] {
                for (at, byte) in program.iter().enumerate() {
                    machine.write_byte(0x8000 + at as u16, *byte);
                }
                // (the screen: bytes of every kind)
                for at in 0xc000..=0xffffu16 {
                    let [low, high] = at.to_le_bytes();
                    machine.write_byte(at, low.wrapping_add(high).rotate_left(1) ^ low.wrapping_mul(37));
                }
                machine.write_byte(0x0038, 0xc9);
                machine.set_pc(0x8000);
                pictures.push(frames_after(machine, 5).split_off(3));
            }
            let colours: std::collections::HashSet<_> =
                pictures[0].iter().flat_map(|frame| frame.pixels()).map(|pixel| pixel.0).collect();
            assert!(colours.len() >= 4, "{crtc:?}, 40007 {older}, R3 {width}: {} colours", colours.len());
            for (frame, (expected, got)) in pictures[0].iter().zip(&pictures[1]).enumerate() {
                assert_eq!(expected.dimensions(), got.dimensions(), "{crtc:?}, R3 {width}");
                let differing: Vec<(u32, u32)> = expected
                    .enumerate_pixels()
                    .filter(|(x, y, pixel)| got.get_pixel(*x, *y) != *pixel)
                    .map(|(x, y, _)| (x, y))
                    .collect();
                if differing.is_empty() {
                    continue;
                }
                eprintln!(
                    "{crtc:?}, 40007 {older}, R3 {width}, frame {frame}: {} pixels differ, the first at {:?}",
                    differing.len(),
                    &differing[..differing.len().min(8)],
                );
                if let Ok(folder) = std::env::var("BEMU_PRECISION_SHOTS") {
                    let name = format!("{folder}/modes_{crtc:?}_{older}_{width}_{frame}");
                    let _ = expected.save(format!("{name}_ga.png"));
                    let _ = got.save(format!("{name}_nop.png"));
                }
                failed = true;
            }
        }
    }
    assert!(!failed, "the pictures differ (see above)");
}

/// An auto whose host says it is too slow runs as at the precision of a NOP, and says so. Told
/// that it may have its detail back, it shows the colours of the ticks again within a frame,
/// on every tick.
#[test]
fn an_auto_gives_up_its_detail_and_takes_it_back_whole() {
    for (model, crtc) in [
        (CpcModel::Cpc6128, CrtcType::Crtc0),
        (CpcModel::Cpc6128, CrtcType::Crtc1A),
        (CpcModel::Cpc6128Plus, CrtcType::Crtc3),
    ] {
        let name = format!("{crtc:?}");
        let (mut reference, mut stepped) = pair(|builder| {
            builder.set_model(model);
            builder.set_crtc(crtc);
        });
        same_picture(&name, &mut reference, &mut stepped, 1_200_000);
        assert_eq!(stepped.precision_shown(), "auto");
        assert_eq!(stepped.precision_in_force(), Precision::Nop);

        stepped.set_fallback(Fallback::TooSlow);
        assert_eq!(stepped.precision_shown(), "auto, too slow");
        assert_eq!(stepped.precision_in_force(), Precision::Nop);
        same_program(&name, &mut reference, &mut stepped, 500_000);

        stepped.set_fallback(Fallback::None);
        assert_eq!(stepped.precision_shown(), "auto");
        assert_eq!(stepped.precision_in_force(), Precision::Nop);
        // (a frame for the Gate Array's pixels to be those of the ticks again)
        same_program(&name, &mut reference, &mut stepped, 312 * 64 * 4);
        same_picture(&name, &mut reference, &mut stepped, 1_000_000);
    }
}

/// A board that leaves the ticks for the short cuts anywhere (its host's doing: a watch
/// lifted, a card unplugged, a precision chosen, a state of the ticks loaded) goes on with the
/// picture the Gate Array's own pixels were making: the bytes in its shift register and in
/// its buffer, the colours in its flip-flops. On a screen of text over bytes of every kind, an
/// auto given the state of the machine of the ticks again and again, at every place of a
/// character an instruction ends on: the colours of the ticks on every tick from there.
#[test]
fn an_auto_takes_the_picture_over_from_the_ticks_anywhere() {
    for (crtc, older, mode) in [
        (CrtcType::Crtc0, false, 1u8),
        (CrtcType::Crtc1A, false, 2),
        (CrtcType::Crtc2, false, 0),
        (CrtcType::Crtc4, false, 1),
        (CrtcType::Crtc1A, true, 1),
        (CrtcType::Crtc0, true, 2),
        (CrtcType::Crtc3, false, 0),
        (CrtcType::Crtc3, false, 1),
        (CrtcType::Crtc3, false, 2),
    ] {
        let name = format!("{crtc:?}, 40007 {older}, mode {mode}");
        let (mut reference, mut stepped) = pair(|builder| {
            builder.set_model(model_with(crtc));
            builder.set_crtc(crtc);
            if older {
                builder.set_gate_array_type(GateArrayType::Ga40007_8);
            }
        });
        frame_after_typing(&mut reference, &format!("MODE {mode}:BORDER 13:PEN 3\\(RET)"));
        assert_eq!(reference.ga_mode(), mode, "{name}: the mode typed");
        // (bytes of every kind under the text)
        for at in 0xc000..=0xffffu16 {
            let [low, high] = at.to_le_bytes();
            reference.write_byte(at, low.wrapping_add(high).rotate_left(1) ^ low.wrapping_mul(37));
        }
        let mut handed_over = [0u32; 16];
        for round in 0..400 {
            for _ in 0..1 + round % 5 {
                reference.execute_next_opcode();
            }
            stepped.restore_state(&reference.save_state()).expect("the state of the same machine");
            for (mine, theirs) in stepped.ram_banks_mut().into_iter().zip(reference.ram_banks()) {
                *mine = *theirs;
            }
            handed_over[usize::from(stepped.ga_period() & 15)] += 1;
            // (two characters and more of the ticks' own pixels to go out, then the rest)
            same_picture(&name, &mut reference, &mut stepped, 4 * (40 + 7 * (round % 23)));
            assert!(stepped.quarters_run() > 0, "{name}: on the short cuts");
        }
        let places = handed_over.iter().filter(|&&times| times > 0).count();
        assert!(places >= 3, "{name}: handed over on {places} places of a character only");
    }
}

/// The CPC+'s own pixels at the precision of a NOP: its 16 sprites (one of them across the
/// left edge, some across each other, in the three magnifications), the soft scroll and the
/// border extended over it. The PSG is left on a read of its register 14 that the PPI fights,
/// as Sonic leaves it. Then the same with the Z80 writing a sprite's pixels and reading
/// another's as they are displayed.
///
/// The colour of the ticks on every tick, their state after every instruction.
#[test]
fn the_sprites_and_the_soft_scroll_of_a_plus_are_the_ticks() {
    // `ld a,value: ld (address),a`
    let write = |address: u16, value: u8| {
        let [low, high] = address.to_le_bytes();
        [0x3e, value, 0x32, low, high]
    };
    // `ld bc,(port, value): out (c),c`
    let out = |port: u8, value: u8| [0x01, value, port, 0xed, 0x49];
    for sscr in [0x00, 0x05, 0x80, 0x8f] {
        for busy in [false, true] {
            let mut program = vec![0xf3]; // di
            for byte in [0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15, 0x8a, 0xcd, 0xee] {
                program.extend(out(0xbc, byte)); // the ASIC's lock
            }
            program.extend(out(0x7f, 0x8c)); // mode 0, no ROM
            program.extend(out(0x7f, 0xb8)); // the register page at &4000
            #[rustfmt::skip]
            program.extend([
                0x21, 0x00, 0x40, // ld hl,&4000: the sprites' pixels, some of them pen 0
                0x7d, 0xac, 0x77, // ld a,l: xor h: ld (hl),a
                0x23, 0x7c,       // inc hl: ld a,h
                0xfe, 0x50,       // cp &50
                0x20, 0xf7,       // jr nz
            ]);
            for sprite in 0..16u16 {
                let at = 0x6000 + 8 * sprite;
                let x = if sprite == 0 { 0x3f9 } else { 37 * sprite };
                let [x_low, x_high] = x.to_le_bytes();
                for (offset, value) in [x_low, x_high, (sprite * 11) as u8, 0].into_iter().enumerate() {
                    program.extend(write(at + offset as u16, value));
                }
                let zoom = 1 + (sprite % 3) as u8;
                program.extend(write(at + 4, zoom << 2 | (3 - (sprite % 3) as u8)));
            }
            for colour in 0..15u16 {
                program.extend(write(0x6422 + 2 * colour, 0x11 * colour as u8));
                program.extend(write(0x6423 + 2 * colour, 15 - colour as u8));
            }
            program.extend(write(0x6804, sscr));
            // the PPI's port A an output, register 14 selected, then read
            for (port, value) in [(0xf7, 0x82), (0xf4, 0x0e), (0xf6, 0xc0), (0xf6, 0x00), (0xf6, 0x4a)] {
                program.extend(out(port, value));
            }
            if busy {
                #[rustfmt::skip]
                program.extend([
                    0x21, 0x00, 0x43, // ld hl,&4300
                    0x34, 0x2c,       // inc (hl): inc l, 21 microseconds that follow no line
                    0x3a, 0x40, 0x45, // ld a,(&4540)
                    0xdd, 0x7e, 0x00, // ld a,(ix+0)
                    0x18, 0xf6,       // jr to the inc
                ]);
            } else {
                program.extend([0x18, 0xfe]); // jr $
            }
            let (mut reference, mut stepped) = pair_at_nop(|builder| {
                builder.set_model(CpcModel::Cpc6128Plus);
            });
            for machine in [&mut reference, &mut stepped] {
                let end = machine.t_state_counter().value() + 3_200_000;
                while machine.t_state_counter().value() < end {
                    machine.execute_next_opcode();
                }
                for at in 0xc000..=0xffffu16 {
                    let [low, high] = at.to_le_bytes();
                    machine.write_byte(at, low.wrapping_add(high).rotate_left(1) ^ low.wrapping_mul(37));
                }
                for (at, byte) in program.iter().enumerate() {
                    machine.write_byte(0x8000 + at as u16, *byte);
                }
                machine.set_pc(0x8000);
            }
            let name = format!("SSCR &{sscr:02X}, busy {busy}");
            // (four frames to set all up: the scroll written inside a line is seen a character late)
            same_program(&name, &mut reference, &mut stepped, 320_000);
            let quiet = stepped.quiet_quarters_run();
            same_picture(&name, &mut reference, &mut stepped, 160_000);
            assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
            if !busy {
                let share = (stepped.quiet_quarters_run() - quiet) as f64 / 160_000.0;
                assert!(share > 0.98, "{name}: {share} of the T-states in quiet quarters");
            }
        }
    }
}

/// Everything of a CPC+'s picture written at once, with no care for the screen: SSCR (the
/// soft scroll, the extended border, the vertical scroll), a palette entry, a sprite's place and
/// its magnification, and the HSYNC's place and width, with the mode taken as it ends. Two loops
/// of lengths that are in step with nothing, in each mode asked.
///
/// The colour of the ticks on every tick at the auto precision, and at the precision of a NOP
/// where the mode does not change.
#[test]
fn the_registers_of_a_plus_written_anywhere_are_seen_where_the_ticks_show_them() {
    registers_of_a_plus_written_anywhere(3_204_000);
}

/// The same, the program started elsewhere on the screen: from these starts a register of the ASIC
/// is written on the very quarter of a microsecond an HSYNC starts in, with pixels of the display
/// still on their way (the write came two ticks early there).
#[test]
fn the_registers_of_a_plus_written_anywhere_from_other_starts() {
    for start in [3_200_000, 3_202_000, 3_212_000, 3_274_000] {
        registers_of_a_plus_written_anywhere(start);
    }
}

/// `start_at`: the T-states of BASIC before the program.
fn registers_of_a_plus_written_anywhere(start_at: usize) {
    let out = |port: u8, value: u8| [0x01, value, port, 0xed, 0x49];
    let mut failed = Vec::new();
    for (modes, precision) in [(false, Precision::Nop), (false, Precision::Auto), (true, Precision::Auto)] {
        for wait in [0u8, 1, 2, 3, 5] {
            let mut program = vec![0xf3];
            for byte in [0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15, 0x8a, 0xcd, 0xee] {
                program.extend(out(0xbc, byte)); // the ASIC's lock
            }
            program.extend(out(0x7f, 0x8c + wait % 3)); // the mode, no ROM
            program.extend(out(0x7f, 0xb8)); // the register page at &4000
            #[rustfmt::skip]
            program.extend([
                0x21, 0x00, 0x40, 0x7d, 0xac, 0x77, 0x23, 0x7c, 0xfe, 0x50, 0x20, 0xf7, // the sprites' pixels
                0x21, 0x34, 0x12, // ld hl,&1234
            ]);
            let start = 0x8000 + program.len() as u16;
            #[rustfmt::skip]
            program.extend([
                // hl = 5 hl + 1: any value after any other
                0x54, 0x5d, 0x29, 0x29, 0x19, 0x23,
                0x7c, 0x32, 0x04, 0x68,       // ld a,h: ld (&6804),a
                0x06, wait + 1, 0x10, 0xfe,   // ld b,n: djnz
                0x7c, 0x07, 0x32, 0x04, 0x68, // ld a,h: rlca: ld (&6804),a
                0x7d, 0x32, 0x02, 0x64,       // ld a,l: ld (&6402),a: pen 1
                0x7c, 0x32, 0x08, 0x60,       // ld a,h: ld (&6008),a: sprite 1, X
                0x32, 0x0c, 0x60,             // ld (&600c),a: its magnification
                0xe6, 0x7f, 0x32, 0x0a, 0x60, // and &7f: ld (&600a),a: Y
            ]);
            if modes {
                #[rustfmt::skip]
                program.extend([
                    0x7c, 0xe6, 0x03, 0xf6, 0x8c, 0x06, 0x7f, 0xed, 0x79, // the mode asked
                    0x01, 0x02, 0xbc, 0xed, 0x49,                         // R2
                    0x7d, 0xe6, 0x3f, 0x06, 0xbd, 0xed, 0x79,             // ld a,l: and 63: out
                    0x01, 0x03, 0xbc, 0xed, 0x49,                         // R3
                    0x7c, 0xe6, 0x07, 0xc6, 0x02, 0x06, 0xbd, 0xed, 0x79, // 2 to 9
                ]);
            }
            let [low, high] = start.to_le_bytes();
            program.extend([0xc3, low, high]);
            let (mut reference, mut stepped) = pair(|builder| {
                builder.set_model(CpcModel::Cpc6128Plus);
            });
            stepped.set_precision(precision);
            for machine in [&mut reference, &mut stepped] {
                let end = machine.t_state_counter().value() + start_at;
                while machine.t_state_counter().value() < end {
                    machine.execute_next_opcode();
                }
                for at in 0xc000..=0xffffu16 {
                    let [low, high] = at.to_le_bytes();
                    machine.write_byte(at, low.wrapping_add(high).rotate_left(1) ^ low.wrapping_mul(37));
                }
                for (at, byte) in program.iter().enumerate() {
                    machine.write_byte(0x8000 + at as u16, *byte);
                }
                machine.set_pc(0x8000);
            }
            let name = format!("wait {wait}, modes {modes}, {precision:?}");
            let compared = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                same_picture(&name, &mut reference, &mut stepped, 1_200_000);
            }));
            if compared.is_err() {
                failed.push(name);
            } else {
                assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
            }
        }
    }
    assert!(failed.is_empty(), "another picture than the ticks' (see above): {failed:#?}");
}

/// The DMA of a CPC+ on its three channels, with lists of anything (LOAD, PAUSE, REPEAT, LOOP,
/// INT, STOP and their combinations), while the program takes their interrupts, reads DCSR and
/// writes and reads the PSG through the PPI, in step with nothing.
///
/// A LOAD drives the PSG's pins and an INT the Z80's /INT: the same program, the same sound and
/// the same picture as the ticks at both precisions, most of the DMA's line being quiet.
#[test]
fn the_dma_of_a_plus_is_the_ticks() {
    let out = |port: u8, value: u8| [0x01, value, port, 0xed, 0x49];
    for precision in [Precision::Nop, Precision::Auto] {
        for wait in [1u8, 2, 3, 5, 9] {
            let mut program = vec![0xf3, 0x31, 0x00, 0xbf, 0xed, 0x56]; // di: ld sp,&bf00: im 1
            for byte in [0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15, 0x8a, 0xcd, 0xee] {
                program.extend(out(0xbc, byte)); // the ASIC's lock
            }
            program.extend(out(0x7f, 0x8d)); // mode 1, no ROM
            program.extend(out(0x7f, 0xb8)); // the register page at &4000
            program.extend([0x1e, 0x00, 0xfb]); // ld e,0: ei
            let start = 0x8000 + program.len() as u16;
            #[rustfmt::skip]
            program.extend([
                0x21, 0x00, 0x90, 0x22, 0x00, 0x6c, // the three lists from their start
                0x21, 0x00, 0x92, 0x22, 0x04, 0x6c,
                0x21, 0x00, 0x94, 0x22, 0x08, 0x6c,
                0x7b, 0xe6, 0x03, 0x32, 0x02, 0x6c, // a prescaler that changes
                0x3e, 0x07, 0x32, 0x0f, 0x6c,       // the three at work
                0x16, 0x40,                         // ld d,64
            ]);
            let again = 0x8000 + program.len() as u16;
            #[rustfmt::skip]
            program.extend([
                0x1c, 0x7b, 0xe6, 0x0f, 0x4f, 0x06, 0xf4, 0xed, 0x49, // inc e: a register's number
            ]);
            program.extend(out(0xf6, 0xc0)); // selected
            program.extend(out(0xf6, 0x00));
            program.extend(out(0xf7, 0x92)); // port A read
            program.extend(out(0xf6, 0x40)); // and the register with it
            program.extend([0x06, 0xf4, 0xed, 0x78, 0x32, 0x00, 0x98]); // in a,(c): ld (&9800),a
            program.extend(out(0xf7, 0x82));
            program.extend(out(0xf6, 0x00));
            #[rustfmt::skip]
            program.extend([
                0x3a, 0x0f, 0x6c, 0x32, 0x01, 0x98, // ld a,(&6c0f): ld (&9801),a
                0x06, wait, 0x10, 0xfe,             // ld b,n: djnz
                0x15,                               // dec d
            ]);
            let [low, high] = again.to_le_bytes();
            program.extend([0xc2, low, high]); // jp nz
            let [low, high] = start.to_le_bytes();
            program.extend([0xc3, low, high]);
            #[rustfmt::skip]
            let handler = [
                0xf5, 0x3a, 0x02, 0x98, 0x3c, 0x32, 0x02, 0x98, // push af: (&9802) counts them
                0x3e, 0x77, 0x32, 0x0f, 0x6c,                   // acknowledged, the channels at work
                0xf1, 0xfb, 0xc9,                               // pop af: ei: ret
            ];
            let mut random = 0x1234_5678u32 + u32::from(wait);
            let lists: Vec<u8> = (0..3 * 256)
                .flat_map(|_| {
                    random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let (kind, value) = (random >> 28, random >> 12);
                    let instruction = match kind {
                        0..=7 => value & 0x0fff,            // LOAD
                        8..=9 => 0x1000 | value & 0x0003,   // PAUSE
                        10 => 0x2000 | value & 0x0003,      // REPEAT
                        11 => 0x4001,                       // LOOP
                        12..=13 => 0x4010,                  // INT
                        14 => 0x4000 | value & 0x0011,
                        _ => value & 0x7013,
                    };
                    (instruction as u16).to_le_bytes()
                })
                .collect();
            let (mut reference, mut stepped) = pair(|builder| {
                builder.set_model(CpcModel::Cpc6128Plus);
            });
            stepped.set_precision(precision);
            for machine in [&mut reference, &mut stepped] {
                let end = machine.t_state_counter().value() + 3_200_000;
                while machine.t_state_counter().value() < end {
                    machine.execute_next_opcode();
                }
                for (from, bytes) in [(0x0038, &handler[..]), (0x8000, &program), (0x9000, &lists)] {
                    for (at, byte) in bytes.iter().enumerate() {
                        machine.write_byte(from + at as u16, *byte);
                    }
                }
                machine.set_pc(0x8000);
            }
            let name = format!("wait {wait}, {precision:?}");
            let heard = compared(&name, &mut reference, &mut stepped, 1_600_000, true);
            assert!(heard, "{name}: the LOADs are heard");
            assert_ne!(stepped.read_byte(0x9802), 0, "{name}: interrupts taken (modulo 256)");
            assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
        }
    }
}
