//! The board at the precision of a NOP (`Precision::Nop`, the short cuts: every function named
//! `shortcut_`) against the board stepped on the Gate Array's ticks (`Precision::Ga`, the
//! reference), side by side. After every instruction the two machines have the same state but
//! for what only the Gate Array's pixels read, and gave the monitor the same syncs on every
//! tick; where the board keeps its whole picture (an ASIC), the same state and the same
//! picture. The RAM is compared now and then, and at the end.
//!
//! This is the oracle of the short cuts: a machine has nothing to rebuild when it goes from one
//! precision to the other, and a state saved under one runs under the other.
//! `examples/shadow.rs` runs the same comparison over a CSL script (a game, a demo), in a
//! release build.

use bemu::crtc::CrtcType;
use bemu::motherboard::{CpcModel, Fallback, Motherboard, MotherboardBuilder, Precision};

/// A machine on the ticks and one at the auto precision (the ticks too, until its host says
/// otherwise), built alike.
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

/// Run the two machines for `t_states`, an instruction at a time: the machine at the precision
/// of a NOP must run the same program as the reference. After every instruction the two have
/// the same state but for what only the picture reads, and gave the monitor the same syncs on
/// every tick; the RAM is compared now and then.
fn same_program(name: &str, reference: &mut Motherboard, stepped: &mut Motherboard, t_states: usize) {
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
                "{name}: after the instruction at &{pc:04X} (T-state {at}, {ticks} ticks) the \
                 state differs in {differing:?} {lines:#?}"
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
/// is then made a character at a time (a CPC with its Gate Array, a cost-down CPC).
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
        // (the comparison says nothing if the short cuts were not taken)
        assert!(shortcut_share(&stepped) > 0.99, "{name}: {}", shortcut_share(&stepped));
        // (and most of them in one step, off the ticks)
        let quiet = stepped.quiet_quarters_run() as f64 / stepped.t_state_counter().value() as f64;
        assert!(quiet > 0.8, "{name}: {quiet} of the T-states in quiet quarters");
    }
}

/// A CPC+, which makes its picture in its ASIC, stays on the ticks at the precision of a NOP,
/// and says so: it is the machine of the ticks, state and picture, after every instruction.
#[test]
fn a_board_with_an_asic_is_the_machine_of_the_ticks_at_the_precision_of_a_nop() {
    let boards: [(&str, CpcModel, Option<CrtcType>); 1] = [
        ("6128 Plus", CpcModel::Cpc6128Plus, None),
    ];
    for (name, model, crtc) in boards {
        let (mut reference, mut stepped) = pair_at_nop(|builder| {
            builder.set_model(model);
            if let Some(crtc) = crtc {
                builder.set_crtc(crtc);
            }
        });
        // (0.7 s: the banner is up, the cursor waits)
        side_by_side(name, &mut reference, &mut stepped, 2_800_000);
        assert_eq!(stepped.ticks_forced_by(), Some("ASIC"), "{name}");
        assert_eq!(
            (stepped.precision_in_force(), stepped.precision_shown()),
            (Precision::Ga, "ga (ASIC)"),
            "{name}"
        );
        assert_eq!(stepped.quarters_run(), 0, "{name}: on the ticks");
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

/// A card on the expansion port is clocked on every tick: the board says so, and stays on the
/// ticks whatever precision is asked.
#[test]
fn a_card_keeps_the_board_on_the_ticks() {
    let mut builder = MotherboardBuilder::default();
    builder.set_precision(Precision::Nop);
    let machine = builder.build();
    assert_eq!(machine.ticks_forced_by(), None);
    assert_eq!((machine.precision_in_force(), machine.precision_shown()), (Precision::Nop, "nop"));
    // (so is what a debugger watches on every tick, for as long as it does)
    let mut machine = machine;
    machine.watch_syncs(true);
    assert_eq!(machine.ticks_forced_by(), Some("watch"));
    assert_eq!((machine.precision_in_force(), machine.precision_shown()), (Precision::Ga, "ga (watch)"));
    machine.watch_syncs(false);
    assert_eq!(machine.precision_in_force(), Precision::Nop);
    builder.plug_kempston_mouse();
    let mut machine = builder.build();
    assert_eq!(machine.ticks_forced_by(), Some("card"));
    assert_eq!((machine.precision_in_force(), machine.precision_shown()), (Precision::Ga, "ga (card)"));
    for _ in 0..1000 {
        machine.execute_next_opcode();
    }
    assert_eq!(machine.quarters_run(), 0);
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
        (CrtcType::Crtc4, 1),
        (CrtcType::Crtc4, 0),
        (CrtcType::Crtc4, 2),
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
        (CrtcType::Crtc4, 1),
        (CrtcType::Crtc4, 0),
        (CrtcType::Crtc4, 2),
    ];
    let mut failed = false;
    for (crtc, mode, outi) in screens.into_iter().flat_map(|(crtc, mode)| [(crtc, mode, false), (crtc, mode, true)]) {
        let (mut reference, mut stepped) = pair_at_nop(|builder| {
            builder.set_model(CpcModel::Cpc6128);
            builder.set_crtc(crtc);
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
                "{crtc:?}, mode {mode}, OUTI {outi}: {} pixels differ, the first at {:?}",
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

/// An auto whose host says it is too slow runs as at the precision of a NOP, and says so. Told
/// that it may have its detail back, it is the machine of the ticks again within a frame, with
/// everything the picture reads: nothing is left as the coarser path found it.
#[test]
fn an_auto_gives_up_its_detail_and_takes_it_back_whole() {
    for crtc in [CrtcType::Crtc0, CrtcType::Crtc1A] {
        let name = format!("{crtc:?}");
        let (mut reference, mut stepped) = pair(|builder| {
            builder.set_model(CpcModel::Cpc6128);
            builder.set_crtc(crtc);
        });
        side_by_side(&name, &mut reference, &mut stepped, 1_200_000);
        assert_eq!(stepped.precision_shown(), "auto");
        assert_eq!(stepped.precision_in_force(), Precision::Ga);
        assert_eq!(stepped.quarters_run(), 0, "an auto with nothing to give up is on the ticks");

        stepped.set_fallback(Fallback::TooSlow);
        assert_eq!(stepped.precision_shown(), "auto, too slow");
        assert_eq!(stepped.precision_in_force(), Precision::Nop);
        same_program(&name, &mut reference, &mut stepped, 500_000);

        stepped.set_fallback(Fallback::None);
        assert_eq!(stepped.precision_shown(), "auto");
        assert_eq!(stepped.precision_in_force(), Precision::Ga);
        // (a frame for the Gate Array's pixels to be those of the ticks again)
        same_program(&name, &mut reference, &mut stepped, 312 * 64 * 4);
        side_by_side(&name, &mut reference, &mut stepped, 1_000_000);
    }
}
