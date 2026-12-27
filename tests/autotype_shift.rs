//! A shifted key typed by the emulator (a paste, auto-type, the debug server's `type`) is typed
//! with its SHIFT, whenever in the frame it is pressed: the firmware reads the keyboard a line
//! at a time and takes the modifiers of the scan that first sees a key, so SHIFT pressed at the
//! same instant as its key, in the middle of a scan, gave `-` for `=` and `4` for `$`.

use crate::common;

use bemu::debug_server::DebugServer;
use bemu::motherboard::Motherboard;
use bemu::typist::T_STATES_PER_SECOND;

#[test]
fn a_shifted_key_is_never_typed_without_its_shift() {
    const LINES: [&str; 2] = ["260 insize=insize*sq2/2", "10 a$=\"=\"+\"=\":b=1=2"];
    // the paste started at several moments of a frame: at the third, `a$` was typed `a4`
    for start in [0, 7_000, 23_456, 41_111] {
        let mut motherboard = Motherboard::default();
        while motherboard.t_state_counter().value() < 4 * T_STATES_PER_SECOND + start {
            motherboard.execute_next_opcode_no_video();
        }
        let mut debugger = DebugServer::offline();
        let text = format!("{}\n{}\n", LINES[0], LINES[1]);
        debugger.type_keys(bemu::typist::keys_of_text(&text, motherboard.keyboard_layout()).unwrap());
        while debugger.is_typing() {
            motherboard.execute_next_opcode_no_video();
            debugger.after_instruction(&mut motherboard);
        }
        for _ in 0..300_000 {
            motherboard.execute_next_opcode_no_video();
        }
        let lines = common::screen_lines(&motherboard);
        let ready = lines.iter().rposition(|line| line.starts_with("Ready")).expect("BASIC's prompt");
        let typed: Vec<&str> = lines[ready + 1..ready + 3].iter().map(|line| line.trim_end()).collect();
        assert_eq!(typed, LINES, "pasted {start} T-states into a frame");
    }
}
