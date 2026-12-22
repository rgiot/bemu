//! One frame of the machine, as every frontend runs it (the window, the web page, the debug
//! server without a window): the beam to the monitor, the I/O writes to the overlay, each
//! instruction through the debugger when it has something to do (a breakpoint, a step, a
//! counter...), and a CSL script played to its next frame.

use image::RgbImage;

use crate::csl_runner::{CslReport, CslRunner, Progress};
use bemu_debug_server::debug_server::{Beam, DebugServer};
use bemu_core::monitor::Monitor;
use bemu_core::motherboard::{IoWriteNotes, Motherboard, RunEnd};
use bemu_display::overlay::Overlay;

/// The T-states of a PAL frame (312 lines of 64 µs).
pub const FRAME_T_STATES: usize = 312 * 64 * 4;

/// A CSL script is played this many T-states at a time, between two looks at its picture.
const CSL_SLICE_T_STATES: usize = 20_000;

/// The I/O writes of the last instruction on `overlay`, where the beam is.
pub fn note_io_writes(overlay: &mut Overlay, motherboard: &mut Motherboard, monitor: &Monitor) {
    for (port, value) in motherboard.take_io_writes() {
        overlay.note_io_write(port, value, monitor);
    }
}

/// Execute `motherboard`'s next instruction, its video to `monitor`: the frame it completed,
/// if any (the first one: an instruction of several ticks never completes two).
pub fn step_video(motherboard: &mut Motherboard, monitor: &mut Monitor) -> Option<RgbImage> {
    motherboard.step_video(monitor)
}

/// Execute `motherboard`'s next instruction as a frame runs it: its video to `monitor`, which a
/// light sensor on the joystick port then sees (the frame it completed, if any). A replay (a step
/// back) runs the same.
pub fn step_instruction(motherboard: &mut Motherboard, monitor: &mut Monitor) -> Option<RgbImage> {
    motherboard.step_instruction(monitor)
}

/// Whether `motherboard` can run a frame without its picture: not with a light sensor on its
/// joystick port, which sees the screen (Target Plus reads the gun on one frame in two:
/// skipping those would blind it).
pub fn can_run_unseen(motherboard: &Motherboard) -> bool {
    // a trigger on the PC is followed by a checkpoint, when the past is kept (see `run_frame`)
    !motherboard
        .joystick_port()
        .is_some_and(|device| device.sees_the_screen())
        && !motherboard.has_pc_trigger()
}

/// The beam position (line since the frame started, NOP in the line: a raster breakpoint's) of
/// the point `at` of the picture shown (fractions of its width and height, as a mouse's
/// [`Pointer::at`](bemu_input::joystick_port::Pointer::at)), seen through the glass of `display`
/// curved `curvature` times (the curve undone). `None` off the picture or the glass.
pub fn beam_of_pointer(
    at: (f32, f32),
    display: bemu_display::display::DisplayMode,
    curvature: f32,
    monitor: &Monitor,
) -> Option<(usize, usize)> {
    let (x, y, seen) = display.warp(curvature).source(at.0, at.1, (1e-3, 1e-3));
    if seen < 0.5 {
        return None;
    }
    let (tick, line) = monitor.beam_at(x, y)?;
    Some((line, tick / 16))
}

/// Run `motherboard` for `t_states` without any picture (the sync, the sound and the
/// interrupts go on): frames nobody sees. Their I/O writes are dropped, as there is no beam
/// to note them at.
pub fn run_unseen(motherboard: &mut Motherboard, t_states: usize) {
    motherboard.run_unseen(t_states);
}

/// Whether `debugger` sees the next instruction of `motherboard`: when it is active, or when
/// the past is kept and a trigger on the PC may change the machine mid-frame (the past then
/// needs a checkpoint just after it).
pub(crate) fn follows(debugger: &DebugServer, motherboard: &Motherboard) -> bool {
    debugger.is_active() || (debugger.rewind().is_some() && motherboard.has_pc_trigger())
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
    let end = start.saturating_add(max_t_states);
    if let Some(debugger) = debugger.as_deref_mut() {
        debugger.before_running(motherboard);
    }
    let mut frame = None;
    while frame.is_none() {
        // decided before the instruction: a trigger it fires is gone after it
        let followed = debugger.as_deref().is_some_and(|d| follows(d, motherboard));
        if !followed {
            // nobody looks at each instruction: the board runs them to the frame, stopping only
            // for a trigger on the PC (fired then: the debugger may follow the next ones). (The
            // debugger, not called meanwhile, cannot become active in between.)
            let notes = overlay.as_deref_mut().map(|overlay| overlay as &mut dyn IoWriteNotes);
            match motherboard.run_to_frame(monitor, notes, end) {
                RunEnd::Frame(picture) => frame = Some(picture),
                RunEnd::Trigger => {}
                RunEnd::OutOfTime => return None,
            }
            continue;
        }
        frame = step_instruction(motherboard, monitor);
        if let Some(overlay) = overlay.as_deref_mut() {
            note_io_writes(overlay, motherboard, monitor);
        }
        if let Some(debugger) = debugger.as_deref_mut().filter(|_| followed) {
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
    let now = motherboard.t_state_counter().value();
    // an instruction back: where it started is in the history, one replay goes there
    let previous = (grain == bemu_rewind::Grain::Instruction)
        .then(|| debugger.previous_instruction_at(now))
        .flatten();
    let mut step = |machine: &mut Motherboard| {
        step_instruction(machine, monitor);
    };
    let result = match (debugger.rewind(), previous) {
        (Some(timeline), Some(at)) if timeline.oldest_t_state().is_some_and(|o| o <= at) => {
            timeline.seek_or_back(motherboard, at, &mut step)
        }
        (Some(timeline), _) => timeline.step_back(motherboard, grain, &mut step),
        (None, _) => Err("the machine's past is not kept (Debug > History > Keep the past)".to_owned()),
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

    /// Run `frames` frames through `debugger` (the past kept), each frame's end and the machine
    /// then noted.
    fn frames(
        machine: &mut Motherboard,
        monitor: &mut Monitor,
        debugger: &mut DebugServer,
        frames: usize,
    ) -> Vec<(usize, u64)> {
        (0..frames)
            .map(|_| {
                run_frame(machine, monitor, Some(debugger), None, FRAME_T_STATES * 2);
                (machine.t_state_counter().value(), machine.state_hash())
            })
            .collect()
    }

    /// A point of the picture is where the beam draws it: its top left corner the picture's
    /// first pixel, its middle the same through a CRT's curved glass, its corners off a
    /// curved glass.
    #[test]
    fn a_point_of_the_picture_is_a_beam_position() {
        use bemu_display::display::{CrtProfile, DisplayMode};
        let mut monitor = Monitor::default();
        let mut machine = Motherboard::default();
        while run_frame(&mut machine, &mut monitor, None, None, FRAME_T_STATES * 2).is_none() {}
        let (crop_x, crop_y) = monitor.crop_origin();
        let flat = |at| beam_of_pointer(at, DisplayMode::Raw, 0.0, &monitor);
        assert_eq!(flat((0.0, 0.0)), Some((crop_y, crop_x as usize / 16)));
        // a mode 1 pixel is 2 ticks, a NOP 16: the middle of the 768 pixels' 384th
        assert_eq!(flat((0.5, 0.5)), Some((crop_y + 136, (crop_x as usize + 384) / 16)));
        assert_eq!(flat((1.0, 0.5)), None);
        let ctm = |at| beam_of_pointer(at, DisplayMode::Crt(CrtProfile::Ctm644), 1.0, &monitor);
        assert_eq!(ctm((0.5, 0.5)), flat((0.5, 0.5)));
        assert_eq!(ctm((0.001, 0.001)), None, "off the glass");
        // the glass shows the picture's edge nearer its middle (away from the middle column):
        // the flat picture's point is further out than the one clicked
        let (line, _) = ctm((0.9, 0.05)).unwrap();
        assert!(line < flat((0.9, 0.05)).unwrap().0);
    }

    /// `frames` frames run as [`run_frame`] runs them, the machine noted at each frame's end and
    /// every `every` instructions; with the instructions after which the joystick port's light
    /// sensor saw light.
    fn frames_noting(
        machine: &mut Motherboard,
        monitor: &mut Monitor,
        debugger: &mut DebugServer,
        frames: usize,
        every: usize,
    ) -> (Vec<(usize, u64)>, usize) {
        let mut seen = Vec::new();
        let mut count = 0;
        let mut lit = 0;
        for _ in 0..frames {
            debugger.before_running(machine);
            loop {
                let followed = follows(debugger, machine);
                let frame = step_instruction(machine, monitor);
                if followed {
                    debugger.set_beam(Beam::of(monitor));
                    debugger.after_instruction(machine);
                }
                if machine.joystick_port().is_some_and(|gun| gun.line(0xff, 0) & 0x02 == 0) {
                    lit += 1;
                }
                if frame.is_some() {
                    break;
                }
                count += 1;
                if count % every == 0 {
                    seen.push((machine.t_state_counter().value(), machine.state_hash()));
                }
            }
            debugger.frame_completed(machine);
            seen.push((machine.t_state_counter().value(), machine.state_hash()));
        }
        (seen, lit)
    }

    /// Replayed, the machine goes where it went, at the frames' ends and between: keys
    /// auto-typed in the middle of the frames (each followed by a checkpoint), a light gun
    /// seeing the beam (the replay draws on the run's monitor, as the frontends').
    #[test]
    fn a_replay_does_what_the_run_did() {
        use bemu_input::keyboard::CpcKey;
        let mut machine = bemu_core::motherboard::MotherboardBuilder::default()
            .plug_gunstick()
            .build();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        frames(&mut machine, &mut monitor, &mut debugger, 20);
        // the screen lit (pen 1, yellow, in mode 1) for the gun to see
        for address in 0xc000..=0xffff_u16 {
            machine.write_byte(address, 0xf0);
        }
        // the gun aimed at the middle of the picture, its trigger held
        machine.pointer(&bemu_input::joystick_port::Pointer {
            buttons: [true, false, false],
            at: Some((0.5, 0.5)),
            ..Default::default()
        });
        // a key every 3000 µs: several a frame, in its middle
        debugger.set_key_delays(1500, 1500);
        debugger.type_keys([CpcKey::A, CpcKey::B, CpcKey::C].repeat(8).into_iter().map(|key| vec![key]).collect());
        let (seen, lit) = frames_noting(&mut machine, &mut monitor, &mut debugger, 12, 1777);
        assert!(lit > 0, "the gun saw light");
        let end = seen.last().copied().unwrap();
        let mut step = |m: &mut Motherboard| {
            step_instruction(m, &mut monitor);
        };
        for &(t_state, hash) in seen.iter().rev().skip(1) {
            let timeline = debugger.rewind().unwrap();
            timeline.seek(&mut machine, t_state, &mut step).unwrap();
            assert_eq!(machine.state_hash(), hash, "at T-state {t_state}");
        }
        let timeline = debugger.rewind().unwrap();
        timeline.seek(&mut machine, end.0, &mut step).unwrap();
        assert_eq!(machine.state_hash(), end.1);
    }

    /// A trigger on the PC (the host's poke when the firmware gets there) is in the past kept:
    /// a replay through it finds the machine as the trigger left it, the trigger run once.
    #[test]
    fn a_replay_goes_through_a_trigger_on_the_pc() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static FIRED: AtomicUsize = AtomicUsize::new(0);
        static FIRED_AT: AtomicUsize = AtomicUsize::new(0);
        let mut machine = Motherboard::default();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        assert!(!debugger.is_active());
        frames(&mut machine, &mut monitor, &mut debugger, 60);
        assert_ne!(machine.read_byte(0x4000), 0x99);
        // the interrupt's handler: in a frame's middle
        machine.on_pc(
            0x0038,
            Box::new(|machine| {
                FIRED.fetch_add(1, Ordering::Relaxed);
                FIRED_AT.store(machine.t_state_counter().value(), Ordering::Relaxed);
                machine.write_byte(0x4000, 0x99);
            }),
        );
        let start = machine.t_state_counter().value();
        let seen = frames(&mut machine, &mut monitor, &mut debugger, 4);
        assert_eq!(FIRED.load(Ordering::Relaxed), 1);
        let fired_at = FIRED_AT.load(Ordering::Relaxed);
        assert!(fired_at > start && fired_at < seen[0].0, "fired mid-frame");
        let mut step = |m: &mut Motherboard| {
            step_instruction(m, &mut Monitor::default());
        };
        for &(t_state, hash) in seen.iter().rev() {
            let timeline = debugger.rewind().unwrap();
            timeline.seek(&mut machine, t_state, &mut step).unwrap();
            assert_eq!(machine.state_hash(), hash, "at T-state {t_state}");
            assert_eq!(machine.read_byte(0x4000), 0x99);
        }
        // just after the trigger, in its frame: the edit is there (a checkpoint after it)
        let timeline = debugger.rewind().unwrap();
        timeline.seek(&mut machine, fired_at + 20, &mut step).unwrap();
        assert_eq!(machine.read_byte(0x4000), 0x99);
        // just before, it is not
        let timeline = debugger.rewind().unwrap();
        timeline.seek(&mut machine, fired_at - 20, &mut step).unwrap();
        assert_ne!(machine.read_byte(0x4000), 0x99);
        assert_eq!(FIRED.load(Ordering::Relaxed), 1);
    }

    /// After frames the debugger did not see (inactive), a step back of an instruction goes to
    /// the instruction before the machine's, not to the last one the history has.
    #[test]
    fn a_step_back_after_a_free_run() {
        let mut machine = Motherboard::default();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        debugger.set_recording_history(true);
        frames(&mut machine, &mut monitor, &mut debugger, 30);
        debugger.step();
        run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        debugger.set_paused(false);
        // free: the debugger not active, the history (kept) not followed
        debugger.set_recording_history(false);
        assert!(debugger.history().count() > 0);
        assert!(!debugger.is_active());
        frames(&mut machine, &mut monitor, &mut debugger, 3);
        let here = (machine.t_state_counter().value(), machine.state_hash());

        debugger.step_back(bemu_rewind::Grain::Instruction).unwrap();
        assert!(step_back(&mut debugger, &mut machine, &mut monitor));
        let back = machine.t_state_counter().value();
        assert!(back < here.0 && here.0 - back < 100, "{back} for {}", here.0);
        step_instruction(&mut machine, &mut monitor);
        assert_eq!((machine.t_state_counter().value(), machine.state_hash()), here);
    }

    /// Two steps back of an instruction, the history having a gap (frames run unseen between
    /// its instructions): each goes one instruction back, not to the instruction before the gap.
    #[test]
    fn steps_back_over_a_gap_in_the_history() {
        let mut machine = Motherboard::default();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        debugger.set_recording_history(true);
        frames(&mut machine, &mut monitor, &mut debugger, 30);
        debugger.step();
        run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        debugger.set_paused(false);
        // the gap: frames the history does not see
        debugger.set_recording_history(false);
        frames(&mut machine, &mut monitor, &mut debugger, 3);
        // an instruction seen again
        debugger.set_recording_history(true);
        debugger.step();
        run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        assert!(debugger.paused());
        let here = (machine.t_state_counter().value(), machine.state_hash());

        let mut back = |debugger: &mut DebugServer, machine: &mut Motherboard| {
            debugger.step_back(bemu_rewind::Grain::Instruction).unwrap();
            assert!(step_back(debugger, machine, &mut monitor));
            (machine.t_state_counter().value(), machine.state_hash())
        };
        let once = back(&mut debugger, &mut machine);
        assert!(once.0 < here.0 && here.0 - once.0 < 100, "{once:?} for {here:?}");
        let twice = back(&mut debugger, &mut machine);
        assert!(twice.0 < once.0 && once.0 - twice.0 < 100, "{twice:?} for {once:?}");
        let forward = |machine: &mut Motherboard| {
            step_instruction(machine, &mut Monitor::default());
            (machine.t_state_counter().value(), machine.state_hash())
        };
        assert_eq!(forward(&mut machine), once);
        assert_eq!(forward(&mut machine), here);
    }

    /// The loop of the debug server without a window does the step back the API asks, and
    /// tells it (a stop event).
    #[test]
    fn a_step_back_asked_is_told() {
        let mut machine = Motherboard::default();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        let events = debugger.subscribe_events(None);
        debugger.set_rewind(true);
        frames(&mut machine, &mut monitor, &mut debugger, 5);
        drop(events.drain());
        debugger.step_back(bemu_rewind::Grain::Line).unwrap();
        assert!(step_back(&mut debugger, &mut machine, &mut monitor));
        let told = events.drain();
        assert!(
            told.iter().any(|event| event.contains("z80_bp")),
            "{told:?}"
        );
    }
}
