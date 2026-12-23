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
