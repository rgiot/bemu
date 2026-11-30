//! A reset leaves the machine as a fresh one, whatever it was doing before: the Gate Array's
//! sequencer starts at the same tick (Red Pill, a demo, drew no palette after a reset).

use amsrust::motherboard::{Motherboard, MotherboardBuilder};

fn clock(mb: &Motherboard) -> String {
    format!("{:#?}", mb.ga())
        .lines()
        .find(|l| l.trim_start().starts_with("clock:"))
        .unwrap()
        .trim()
        .to_owned()
}

#[test]
fn a_reset_gives_the_phase_of_a_fresh_machine() {
    let fresh = clock(&MotherboardBuilder::default().build());
    for thousands in [1usize, 3, 100, 500] {
        let mut mb = MotherboardBuilder::default().build();
        for _ in 0..thousands * 1000 {
            mb.execute_next_opcode_no_video();
        }
        mb.restart();
        assert_eq!(clock(&mb), fresh, "after {thousands}k instructions");
    }
}
