//! The board stepped on the Z80's clock (`Precision::Auto`) against the board stepped on the
//! Gate Array's ticks (`Precision::Ga`, the reference), side by side: after every instruction
//! the two machines have the same state, and gave the same picture and syncs on every tick of
//! it. The RAM is compared now and then, and at the end.
//!
//! This is the oracle of the faster stepper: it has nothing to rebuild when the board goes
//! from one to the other, a state saved under one runs under the other, and what it shows is
//! what the ticks show. `examples/shadow.rs` runs the same comparison over a CSL script (a
//! demo, a Shaker module), in a release build.

use bemu::crtc::CrtcType;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};

/// A machine at each precision, built alike.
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
    assert_eq!(stepped.precision(), Precision::Auto);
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
    // (the comparison says nothing if the stepper did not run)
    assert_eq!(reference.quarters_run(), 0, "{name}: the reference is on the ticks");
    let share = stepped.quarters_run() as f64 / stepped.t_state_counter().value() as f64;
    assert!(share > 0.99, "{name}: {:.1} % of the T-states on the Z80's clock", share * 100.0);
}

/// A machine on the ticks and one at the precision of a NOP, built alike.
fn pair_at_nop(configure: impl Fn(&mut MotherboardBuilder)) -> (Motherboard, Motherboard) {
    let (reference, mut stepped) = pair(configure);
    stepped.set_precision(Precision::Nop);
    (reference, stepped)
}

/// Run the two machines for `t_states`, an instruction at a time: the machine at the precision
/// of a NOP must run the same program as the reference. After every instruction the two have
/// the same state but for what only the picture reads, and gave the monitor the same syncs on
/// every tick; the RAM is compared now and then.
fn same_program(name: &str, reference: &mut Motherboard, stepped: &mut Motherboard, t_states: usize) {
    assert_eq!(stepped.precision(), Precision::Nop);
    let end = reference.t_state_counter().value() + t_states;
    let mut instructions = 0u64;
    let ram = |machine: &Motherboard| -> Vec<[u8; 0x4000]> {
        machine.ram_banks().into_iter().copied().collect()
    };
    while reference.t_state_counter().value() < end {
        let pc = reference.cpu().pc();
        let at = reference.t_state_counter().value();
        let expected = reference.execute_next_opcode();
        let got = stepped.execute_next_opcode();
        let ticks = expected.len();
        assert_eq!(got.len(), ticks, "{name}: the instruction at &{pc:04X} (T-state {at})");
        if let Some(tick) = (0..ticks).find(|&i| expected[i].1 != got[i].1) {
            panic!(
                "{name}: the instruction at &{pc:04X} (T-state {at}) gives another sync on its \
                 tick {tick} of {ticks}: {:?} for {:?}",
                got[tick].1, expected[tick].1,
            );
        }
        let (a, b) = (reference.state_parts_without_pixels(), stepped.state_parts_without_pixels());
        if a != b {
            let differing: Vec<&str> =
                a.iter().zip(&b).filter(|(a, b)| a != b).map(|((part, _), _)| *part).collect();
            panic!(
                "{name}: after the instruction at &{pc:04X} (T-state {at}, {ticks} ticks) the \
                 state differs in {differing:?}"
            );
        }
        instructions += 1;
        if instructions % 50_000 == 0 {
            assert!(ram(reference) == ram(stepped), "{name}: the RAM, by T-state {at}");
        }
    }
    assert!(ram(reference) == ram(stepped), "{name}: the RAM at the end");
}

/// At the precision of a NOP the firmware starts as on the ticks, on the boards whose picture
/// is then made a character at a time (a CPC with its Gate Array) and on the others.
#[test]
fn the_firmware_runs_the_same_program_at_the_precision_of_a_nop() {
    let boards: [(&str, CpcModel, Option<CrtcType>); 5] = [
        ("6128, CRTC 0", CpcModel::Cpc6128, Some(CrtcType::Crtc0)),
        ("6128, CRTC 1", CpcModel::Cpc6128, Some(CrtcType::Crtc1A)),
        ("6128, CRTC 2", CpcModel::Cpc6128, Some(CrtcType::Crtc2)),
        ("6128, CRTC 4", CpcModel::Cpc6128, Some(CrtcType::Crtc4)),
        ("464", CpcModel::Cpc464, None),
    ];
    for (name, model, crtc) in boards {
        let (mut reference, mut stepped) = pair_at_nop(|builder| {
            builder.set_model(model);
            if let Some(crtc) = crtc {
                builder.set_crtc(crtc);
            }
        });
        same_program(name, &mut reference, &mut stepped, 2_800_000);
    }
}

/// The firmware's start (the RAM test, the banner, the keyboard scanned under interrupts) on
/// each board bemu has.
#[test]
fn the_firmware_starts_alike_on_every_board() {
    let boards: [(&str, CpcModel, Option<CrtcType>); 6] = [
        ("6128, CRTC 0", CpcModel::Cpc6128, Some(CrtcType::Crtc0)),
        ("6128, CRTC 1", CpcModel::Cpc6128, Some(CrtcType::Crtc1A)),
        ("6128, CRTC 2", CpcModel::Cpc6128, Some(CrtcType::Crtc2)),
        ("6128, CRTC 4", CpcModel::Cpc6128, Some(CrtcType::Crtc4)),
        ("464", CpcModel::Cpc464, None),
        ("6128 Plus", CpcModel::Cpc6128Plus, None),
    ];
    for (name, model, crtc) in boards {
        let (mut reference, mut stepped) = pair(|builder| {
            builder.set_model(model);
            if let Some(crtc) = crtc {
                builder.set_crtc(crtc);
            }
        });
        // (0.7 s: the banner is up, the cursor waits)
        side_by_side(name, &mut reference, &mut stepped, 2_800_000);
    }
}

/// The precision is the host's choice, not a part of the machine: a state saved under one runs
/// under the other, and changing it changes no byte of the state.
#[test]
fn the_precision_is_not_in_the_state() {
    let (mut reference, mut stepped) = pair(|builder| {
        builder.set_model(CpcModel::Cpc6128);
    });
    side_by_side("before", &mut reference, &mut stepped, 400_000);
    let saved = stepped.save_state();
    stepped.set_precision(Precision::Ga);
    assert_eq!(stepped.save_state(), saved, "a change of precision is not an edit");
    stepped.set_precision(Precision::Auto);

    // the state of the stepper put in the reference, and back: the two go on alike
    let from_stepper = stepped.save_state();
    reference.restore_state(&from_stepper).unwrap();
    let from_ticks = reference.save_state();
    stepped.restore_state(&from_ticks).unwrap();
    assert_eq!(reference.precision(), Precision::Ga);
    assert_eq!(stepped.precision(), Precision::Auto);
    side_by_side("after", &mut reference, &mut stepped, 400_000);
}

/// A card on the expansion port is clocked on every tick: the board says so, and stays on the
/// ticks whatever precision is asked.
#[test]
fn a_card_keeps_the_board_on_the_ticks() {
    let mut builder = MotherboardBuilder::default();
    builder.set_precision(Precision::Auto);
    assert_eq!(builder.build().ticks_forced_by(), None);
    builder.plug_kempston_mouse();
    assert_eq!(builder.build().ticks_forced_by(), Some("card"));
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
        (CrtcType::Crtc0, 1),
        (CrtcType::Crtc1A, 0),
        (CrtcType::Crtc2, 2),
    ];
    let mut failed = false;
    for (crtc, mode) in screens {
        let (mut reference, mut stepped) = pair_at_nop(|builder| {
            builder.set_model(CpcModel::Cpc6128);
            builder.set_crtc(crtc);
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
                "{crtc:?}, mode {mode}: {} pixels differ; the least ({}) with the picture moved \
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

/// The last of `frames` frames of `machine` from now on.
fn frame_after(machine: &mut Motherboard, frames: usize) -> image::RgbImage {
    let mut monitor = bemu::monitor::Monitor::default();
    let mut last = None;
    let mut seen = 0;
    while seen < frames {
        if let Some(frame) = machine.step_video(&mut monitor) {
            last = Some(frame);
            seen += 1;
        }
    }
    last.expect("a frame")
}

/// A pen takes its colour from the inks of its own tick, at the precision of a NOP too: a
/// program that writes the border's ink and pen 0's every few microseconds, 39 for its loop so
/// that the writes fall on every place of a line, gives the picture of the ticks, pixel for
/// pixel, in the three modes (a pixel keeps the colour it started with, as the Gate Array's
/// flip-flops have it).
#[test]
fn an_ink_written_anywhere_in_a_line_is_seen_where_the_ticks_show_it() {
    let screens = [
        (CrtcType::Crtc0, 1),
        (CrtcType::Crtc1A, 0),
        (CrtcType::Crtc2, 2),
    ];
    let mut failed = false;
    for (crtc, mode) in screens {
        let (mut reference, mut stepped) = pair_at_nop(|builder| {
            builder.set_model(CpcModel::Cpc6128);
            builder.set_crtc(crtc);
        });
        #[rustfmt::skip]
        let program = [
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
                "{crtc:?}, mode {mode}: {} pixels differ, the first at {:?}",
                differing.len(),
                &differing[..differing.len().min(8)],
            );
            if let Ok(folder) = std::env::var("BEMU_PRECISION_SHOTS") {
                let _ = expected.save(format!("{folder}/inks_{mode}_ga.png"));
                let _ = got.save(format!("{folder}/inks_{mode}_nop.png"));
            }
            failed = true;
        }
        let colours: std::collections::HashSet<_> = expected.pixels().map(|pixel| pixel.0).collect();
        assert!(colours.len() >= 4, "{crtc:?}, mode {mode}: {} colours", colours.len());
    }
    assert!(!failed, "the pictures differ (see above)");
}
