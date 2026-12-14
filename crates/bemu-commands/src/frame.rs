//! One frame of the machine, as every frontend runs it (the window, the web page, the debug
//! server without a window): the beam to the monitor, the I/O writes to the overlay, each
//! instruction through the debugger when it has something to do (a breakpoint, a step, a
//! counter...), and a CSL script played to its next frame.

use image::RgbImage;

use crate::csl_runner::{CslReport, CslRunner, Progress};
use bemu_debug_server::debug_server::{Beam, DebugServer};
use bemu_core::monitor::Monitor;
use bemu_core::motherboard::Motherboard;
use bemu_display::overlay::Overlay;

/// The T-states of a PAL frame (312 lines of 64 µs).
pub const FRAME_T_STATES: usize = 312 * 64 * 4;

/// A CSL script is played this many T-states at a time, between two looks at its picture.
const CSL_SLICE_T_STATES: usize = 20_000;

/// The I/O writes of the last instruction on `overlay`, where the beam is.
pub fn note_io_writes(overlay: &mut Overlay, motherboard: &mut Motherboard, monitor: &Monitor) {
    let (beam, origin) = (monitor.beam(), monitor.crop_origin());
    for (port, value) in motherboard.take_io_writes() {
        overlay.note(port, value, beam, origin);
    }
}

/// Execute `motherboard`'s next instruction, its video to `monitor`: the frame it completed,
/// if any (the first one: an instruction of several ticks never completes two).
pub fn step_video(motherboard: &mut Motherboard, monitor: &mut Monitor) -> Option<RgbImage> {
    let mut frame = None;
    motherboard.execute_next_opcode_with_video(|(rgb, sync)| {
        monitor.receive(rgb, sync);
        if frame.is_none() {
            frame = monitor.take_frame();
        }
    });
    frame
}

/// Whether `motherboard` can run a frame without its picture: not with a light sensor on its
/// joystick port, which sees the screen (Target Plus reads the gun on one frame in two:
/// skipping those would blind it).
pub fn can_run_unseen(motherboard: &Motherboard) -> bool {
    !motherboard
        .joystick_port()
        .is_some_and(|device| device.sees_the_screen())
}

/// Run `motherboard` for `t_states` without any picture (the sync, the sound and the
/// interrupts go on): frames nobody sees. Their I/O writes are dropped, as there is no beam
/// to note them at.
pub fn run_unseen(motherboard: &mut Motherboard, t_states: usize) {
    motherboard.set_video(false);
    let end = motherboard.t_state_counter().value() + t_states;
    while motherboard.t_state_counter().value() < end {
        motherboard.execute_next_opcode_no_video();
    }
    motherboard.take_io_writes().for_each(drop);
    motherboard.set_video(true);
}

/// Run `motherboard` to its next whole frame (`Some`), until the debugger stops it (a
/// breakpoint, a step: `None`, the monitor keeping the part of the frame drawn), or for
/// `max_t_states` (a machine whose CRTC makes no frame: `None`). The overlay notes the I/O
/// writes (drawn on the frame by its owner); the debugger, when active, sees each instruction
/// and the frames (its `/api/screenshot` picture).
pub fn run_frame(
    motherboard: &mut Motherboard,
    monitor: &mut Monitor,
    mut debugger: Option<&mut DebugServer>,
    mut overlay: Option<&mut Overlay>,
    max_t_states: usize,
) -> Option<RgbImage> {
    let start = motherboard.t_state_counter().value();
    if let Some(debugger) = debugger.as_deref_mut() {
        debugger.before_running(motherboard);
    }
    let mut frame = None;
    while frame.is_none() {
        frame = step_video(motherboard, monitor);
        // a light sensor on the joystick port sees what the beam drew
        if let Some(device) = motherboard.joystick_port_mut() {
            device.beam(monitor);
        }
        if let Some(overlay) = overlay.as_deref_mut() {
            note_io_writes(overlay, motherboard, monitor);
        }
        if let Some(debugger) = debugger.as_deref_mut().filter(|d| d.is_active()) {
            debugger.set_beam(Beam::of(monitor));
            debugger.after_instruction(motherboard);
            if debugger.paused() {
                return None;
            }
        }
        if frame.is_none()
            && motherboard.t_state_counter().value().wrapping_sub(start) > max_t_states
        {
            return None;
        }
    }
    if let (Some(frame), Some(debugger)) = (&frame, debugger) {
        debugger.frame_completed(motherboard);
        if debugger.is_active() {
            debugger.set_frame(frame);
        }
    }
    frame
}

/// Make the step back the debugger was asked for (Debug > Step back): the machine run again
/// from the checkpoint before, its picture drawn again on `monitor`. `false`: none asked.
pub fn step_back(
    debugger: &mut DebugServer,
    motherboard: &mut Motherboard,
    monitor: &mut Monitor,
) -> bool {
    let Some(grain) = debugger.take_step_back() else {
        return false;
    };
    let result = match debugger.rewind() {
        Some(timeline) => timeline.step_back(motherboard, grain, &mut |machine| {
            step_video(machine, monitor);
        }),
        None => Err("the machine's past is not kept (Debug > Rewind)".to_owned()),
    };
    debugger.set_beam(Beam::of(monitor));
    debugger.stepped_back(motherboard, result);
    true
}

/// What a CSL script did in [`play_frame`].
pub enum ScriptStep {
    /// A frame completed: its picture is the runner's `last_frame`.
    Frame,
    /// A frame's time passed without a whole frame.
    Running,
    /// The script ended (its report), or stopped on an error.
    Done(Result<CslReport, String>),
}

/// Play `runner`'s script to its next frame, a frame's time at most (the frontends show a
/// frame a refresh).
pub fn play_frame(runner: &mut CslRunner) -> ScriptStep {
    let mut played = 0;
    while played < FRAME_T_STATES {
        match runner.advance(CSL_SLICE_T_STATES) {
            Ok(Progress::Frame) => return ScriptStep::Frame,
            Ok(Progress::Running) => played += CSL_SLICE_T_STATES,
            Ok(Progress::Done(report)) => return ScriptStep::Done(Ok(report)),
            Err(e) => return ScriptStep::Done(Err(e)),
        }
    }
    ScriptStep::Running
}

/// A script about to play on `runner` takes over from `machine`: the same drives, and the
/// sound goes on through the runner's machine (given back with [`end_script`]).
pub fn start_script(runner: &mut CslRunner, machine: &mut Motherboard) {
    for unit in 0..2 {
        let drive = if unit == 0 {
            bemu_chips::fdc::FdcDrive::A
        } else {
            bemu_chips::fdc::FdcDrive::B
        };
        runner.set_drive_kind(unit, machine.fdc().drive_kind(drive));
    }
    runner
        .motherboard_mut()
        .psg_mut()
        .take_audio_output_from(machine.psg_mut());
}

/// The machine of a script that ended (or was stopped): it goes on as the frontend's, the
/// sound with it.
pub fn end_script(runner: &mut CslRunner) -> Motherboard {
    std::mem::take(runner.motherboard_mut())
}

#[cfg(test)]
mod test {
    use super::*;

    /// The window's way: frames run through the debugger keep the past; a step back made on
    /// the monitor lands on the start of the instruction before, paused, its history trimmed.
    #[test]
    fn a_step_back_goes_back_an_instruction() {
        let mut machine = Motherboard::default();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        debugger.set_recording_history(true);
        for _ in 0..30 {
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        // two steps, the machine's state before each
        let mut before = Vec::new();
        for _ in 0..2 {
            before.push((machine.t_state_counter().value(), machine.state_hash()));
            debugger.step();
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
            assert!(debugger.paused());
        }
        let history = debugger.history().count();

        debugger.step_back(bemu_rewind::Grain::Instruction).unwrap();
        assert!(step_back(&mut debugger, &mut machine, &mut monitor));
        assert!(debugger.paused());
        assert_eq!(
            (machine.t_state_counter().value(), machine.state_hash()),
            before[1]
        );
        assert_eq!(debugger.history().count(), history - 1);
        assert!(!step_back(&mut debugger, &mut machine, &mut monitor), "done once");

        // a frame back, then running on: the machine goes on as it did
        debugger.step_back(bemu_rewind::Grain::Frame).unwrap();
        step_back(&mut debugger, &mut machine, &mut monitor);
        assert!(machine.t_state_counter().value() < before[0].0);
        debugger.set_paused(false);
        while machine.t_state_counter().value() < before[0].0 {
            debugger.step();
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        assert_eq!(
            (machine.t_state_counter().value(), machine.state_hash()),
            before[0]
        );
    }
}
