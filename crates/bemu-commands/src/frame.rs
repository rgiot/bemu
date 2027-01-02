//! One frame of the machine, as every frontend runs it (the window, the web page, the debug
//! server without a window): the beam to the monitor, the I/O writes to the overlay, each
//! instruction through the debugger when it has something to do (a breakpoint, a step, a
//! counter...), and a CSL script played to its next frame.

use image::RgbImage;

use crate::csl_runner::{CslReport, CslRunner, Progress};
#[cfg(feature = "debug")]
use crate::debugger::{rewind::Timeline, Back, BackRun};
#[cfg(all(feature = "rewind", not(feature = "debug")))]
use bemu_rewind::Timeline;
#[cfg(feature = "debug")]
use bemu_core::motherboard::AccessMaps;
use crate::debugger::{Beam, DebugServer};
#[cfg(feature = "debug")]
use bemu_basic::basic_program;
use bemu_core::monitor::AnyMonitor;
#[cfg(test)]
use bemu_core::monitor::Monitor;
use bemu_core::motherboard::{BoardEvent, IoWriteNotes, Motherboard, RunEnd};
use bemu_display::overlay::Overlay;

/// The T-states of a PAL frame (312 lines of 64 µs).
pub const FRAME_T_STATES: usize = 312 * 64 * 4;

/// A CSL script is played this many T-states at a time, between two looks at its picture.
const CSL_SLICE_T_STATES: usize = 20_000;

/// The I/O writes of the last instruction on `overlay`, where the beam is.
pub fn note_io_writes(overlay: &mut Overlay, motherboard: &mut Motherboard, monitor: &dyn AnyMonitor) {
    let (beam, origin) = (monitor.beam(), monitor.crop_origin());
    for (port, value) in motherboard.take_io_writes() {
        overlay.note(port, value, beam, origin);
    }
    overlay.note_interrupts(motherboard.interrupts_now(), beam, origin);
}

/// Execute `motherboard`'s next instruction, its video to `monitor`: the frame it completed,
/// if any (the first one: an instruction of several ticks never completes two).
pub fn step_video(motherboard: &mut Motherboard, monitor: &mut dyn AnyMonitor) -> Option<RgbImage> {
    // the instruction runs in the monitor's own code, compiled for its model
    monitor.step(motherboard)
}

/// Execute `motherboard`'s next instruction as a frame runs it: its video to `monitor`, which a
/// light sensor on the joystick port then sees (the frame it completed, if any). A replay (a step
/// back) runs the same.
pub fn step_instruction(motherboard: &mut Motherboard, monitor: &mut dyn AnyMonitor) -> Option<RgbImage> {
    // (as above: the board's loop, compiled for this monitor)
    monitor.step_instruction(motherboard)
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
        // (a debugger that waits for the beam needs the monitor)
        && ![BoardEvent::Line, BoardEvent::Frame].iter().any(|event| motherboard.watched_events().has(*event))
}

/// The beam position (line since the frame started, NOP in the line: a raster breakpoint's) of
/// the point `at` of the picture shown (fractions of its width and height, as a mouse's
/// [`Pointer::at`](bemu_input::joystick_port::Pointer::at)), seen through the glass of `display`
/// curved `curvature` times (the curve undone). `None` off the picture or the glass.
pub fn beam_of_pointer(
    at: (f32, f32),
    display: bemu_display::display::DisplayMode,
    curvature: f32,
    monitor: &dyn AnyMonitor,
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

/// The machine's next frame, hidden: run without its picture ([`run_unseen`]), `monitor` left as
/// it is meanwhile. It lasts as long as the program's frames do, to the tick: the monitor finds
/// the syncs of the next one where it left them, and a still picture stays where it is.
pub fn run_hidden(motherboard: &mut Motherboard, monitor: &mut dyn AnyMonitor) {
    let hidden = HiddenFrame::starts(motherboard, monitor);
    run_unseen(motherboard, hidden.without_picture(motherboard));
    while !hidden.is_over(motherboard) {
        hidden.last_steps(motherboard, monitor);
    }
}

/// A frame the monitor is not shown (see [`run_hidden`]): where the machine started it, and its
/// length.
#[derive(Clone, Copy)]
pub(crate) struct HiddenFrame {
    start: usize,
    ticks: usize,
}

impl HiddenFrame {
    /// The ticks of the Gate Array in a T-state.
    const TICKS: usize = 4;
    /// The end of the frame is run an instruction at a time: more T-states than the longest one
    /// takes.
    const LAST_T_STATES: usize = 128;

    pub(crate) fn starts(motherboard: &Motherboard, monitor: &mut dyn AnyMonitor) -> Self {
        let ticks = monitor.hide_frame().map_or(FRAME_T_STATES * Self::TICKS, |ticks| ticks as usize);
        HiddenFrame { start: motherboard.t_state_counter().value(), ticks }
    }

    /// The ticks left. (A script may put another machine there, whose time starts again: over.)
    fn left(&self, motherboard: &Motherboard) -> usize {
        let now = motherboard.t_state_counter().value();
        now.checked_sub(self.start).map_or(0, |run| self.ticks.saturating_sub(run * Self::TICKS))
    }

    /// The T-states left to run without the picture, before the last instructions.
    pub(crate) fn without_picture(&self, motherboard: &Motherboard) -> usize {
        (self.left(motherboard) / Self::TICKS).saturating_sub(Self::LAST_T_STATES)
    }

    pub(crate) fn is_over(&self, motherboard: &Motherboard) -> bool {
        self.left(motherboard) == 0
    }

    /// One of the last instructions: the one the frame ends in gives the monitor its ticks after
    /// that end.
    pub(crate) fn last_steps(&self, motherboard: &mut Motherboard, monitor: &mut dyn AnyMonitor) {
        let mut hidden = self.left(motherboard);
        motherboard.execute_next_opcode_with_video(|(levels, sync)| {
            if hidden > 0 {
                hidden -= 1;
            } else {
                monitor.receive(levels, sync);
            }
        });
    }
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
    monitor: &mut dyn AnyMonitor,
    mut debugger: Option<&mut DebugServer>,
    overlay: Option<&mut Overlay>,
    max_t_states: usize,
) -> Option<RgbImage> {
    let frame = run_frame_once(motherboard, monitor, debugger.as_deref_mut(), overlay, max_t_states);
    // the past kept sees where the run ended: what the host changes until the next one
    if let Some(debugger) = debugger {
        debugger.after_running(motherboard);
    }
    frame
}

/// [`run_frame`], the end of the run not told.
fn run_frame_once(
    motherboard: &mut Motherboard,
    monitor: &mut dyn AnyMonitor,
    mut debugger: Option<&mut DebugServer>,
    mut overlay: Option<&mut Overlay>,
    max_t_states: usize,
) -> Option<RgbImage> {
    let start = motherboard.t_state_counter().value();
    let end = start.saturating_add(max_t_states);
    #[cfg(feature = "ext-ulifac")]
    crate::commands::cards::serve_ulifac(motherboard);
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
            match monitor.run_to_frame(motherboard, notes, end) {
                RunEnd::Frame(picture) => frame = Some(picture),
                RunEnd::Trigger | RunEnd::Ssm => {}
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
        completed(debugger, motherboard, frame);
    }
    frame
}

/// The debugger has the frame that ended, and its picture.
fn completed(debugger: &mut DebugServer, motherboard: &Motherboard, frame: &RgbImage) {
    debugger.frame_completed(motherboard);
    debugger.keep_picture(frame, motherboard);
    if debugger.is_active() {
        debugger.set_frame(frame);
    }
}

/// [`run_frame`] where another has the machine run (`run`: to its next frame, or `None`), as a
/// session with other bemus does. The debugger sees where it starts and ends, not each
/// instruction: neither a breakpoint nor a step stops it.
#[cfg(feature = "debug")]
pub fn run_frame_by(
    debugger: &mut DebugServer,
    motherboard: &mut Motherboard,
    monitor: &mut dyn AnyMonitor,
    run: impl FnOnce(&mut Motherboard, &mut dyn AnyMonitor) -> Option<RgbImage>,
) -> Option<RgbImage> {
    debugger.before_running(motherboard);
    let frame = run(motherboard, monitor);
    if let Some(frame) = &frame {
        completed(debugger, motherboard, frame);
    }
    debugger.after_running(motherboard);
    frame
}

/// [`run_hidden`] with the debugger told: the past kept for a step back has a checkpoint before
/// each run, seen or not, and sees where it ended.
#[cfg(feature = "debug")]
pub fn run_hidden_with(debugger: &mut DebugServer, motherboard: &mut Motherboard, monitor: &mut dyn AnyMonitor) {
    debugger.before_running(motherboard);
    run_hidden(motherboard, monitor);
    debugger.after_running(motherboard);
}

/// What a turn of the host's loop found (see [`turn`]).
#[cfg(feature = "debug")]
pub struct Turn {
    /// What the cards and the drives have for the user to know.
    pub notices: Vec<String>,
    /// The screen at the time a step back went to: what the host shows while paused.
    pub back_picture: Option<RgbImage>,
}

/// The turn every host's loop makes before it runs a frame, in one place: the debugger's
/// requests applied, what the machine has to tell taken, the step back asked made.
#[cfg(feature = "debug")]
pub fn turn(debugger: &mut DebugServer, motherboard: &mut Motherboard, monitor: &mut dyn AnyMonitor) -> Turn {
    debugger.poll_with(motherboard, Some(&*monitor));
    let notices = motherboard.take_notices();
    // Debug > Step back, /api/step_back: the machine run again from its checkpoint
    step_back(debugger, motherboard, monitor);
    Turn { notices, back_picture: debugger.take_back_picture() }
}

#[cfg(feature = "debug")]
/// Make the step back the debugger was asked for (Debug > Step back): the machine run again
/// from the checkpoint before, its picture drawn again on `monitor`. `false`: none asked.
pub fn step_back(
    debugger: &mut DebugServer,
    motherboard: &mut Motherboard,
    monitor: &mut dyn AnyMonitor,
) -> bool {
    // a run back under way: searched on, a slice a call
    if let Some(run) = debugger.take_back_run() {
        run_back_on(debugger, motherboard, monitor, run);
        return true;
    }
    let Some(back) = debugger.take_step_back() else {
        return false;
    };
    // what the host changed since the timeline left the machine is kept first: another future
    // from there (a step forward comes back to it)
    if let Some(timeline) = debugger.rewind_mut() {
        timeline.keep_edit(motherboard);
    }
    let now = motherboard.t_state_counter().value();
    // the last whole frame the replay draws: what the window shows under the beam
    let last = std::cell::Cell::new(None);
    // the picture is drawn from the time gone to: the monitor forgets the one it was at
    monitor.resync();
    if let Back::Branch(id, at) = back {
        let result = match debugger.rewind_mut() {
            Some(timeline) => timeline.switch_to(id, motherboard, at, &mut |machine| {
                keep(&last, step_instruction(machine, monitor));
            }),
            None => Err("the machine's past is not kept".to_owned()),
        };
        debugger.set_beam(Beam::of(monitor));
        debugger.set_back_picture(last.take());
        debugger.stepped_back(motherboard, result);
        return true;
    }
    if matches!(back, Back::Breakpoint | Back::BasicBreakpoint | Back::Wrote(_)) {
        let refused = match debugger.rewind() {
            None => Some("the machine's past is not kept (Debug > History > Keep the past)"),
            Some(_) if back == Back::Breakpoint && !debugger.has_backward_stops() => {
                Some("no breakpoint to run back to")
            }
            Some(_) if back == Back::BasicBreakpoint && !debugger.has_basic_breakpoints() => {
                Some("no BASIC breakpoint to run back to")
            }
            Some(_) => None,
        };
        match (refused, debugger.rewind()) {
            (None, Some(timeline)) => {
                let run = BackRun {
                    back,
                    search: timeline.search_back(now),
                    from: now,
                };
                run_back_on(debugger, motherboard, monitor, run);
            }
            (refused, _) => {
                let refused = refused.unwrap_or("the machine's past is not kept");
                debugger.stepped_back(motherboard, Err(refused.to_owned()));
            }
        }
        return true;
    }
    // an instruction back: where it started is in the history, one replay goes there
    let previous = (back == Back::By(crate::debugger::rewind::Grain::Instruction))
        .then(|| debugger.previous_instruction_at(now))
        .flatten();
    let result = match (debugger.rewind(), back) {
        (None, _) => Err("the machine's past is not kept (Debug > History > Keep the past)".to_owned()),
        (Some(timeline), Back::By(grain)) => {
            let mut step = |machine: &mut Motherboard| {
                keep(&last, step_instruction(machine, monitor));
            };
            match previous {
                Some(at) if timeline.oldest_t_state().is_some_and(|o| o <= at) => {
                    timeline.seek_or_back(motherboard, at, &mut step)
                }
                _ => {
                    use crate::debugger::rewind::{Grain, FRAME_T_STATES, LINE_T_STATES};
                    let back = match grain {
                        Grain::Instruction => 1,
                        Grain::Line => LINE_T_STATES,
                        Grain::Frame => FRAME_T_STATES,
                    };
                    match now
                        .checked_sub(back)
                        .filter(|&t| timeline.oldest_t_state().is_some_and(|oldest| oldest <= t))
                    {
                        // the start of the instruction running then
                        Some(target) => back_where(
                            timeline,
                            motherboard,
                            monitor,
                            now,
                            target + 1,
                            &mut |_| true,
                            None,
                            NOT_KEPT,
                            &last,
                        ),
                        None => Err(NOT_KEPT.to_owned()),
                    }
                }
            }
        }
        (Some(timeline), Back::To(t_state)) => {
            let (result, picture) = go_to(timeline, motherboard, monitor, t_state);
            last.set(picture);
            result
        }
        (Some(_), Back::Breakpoint | Back::BasicBreakpoint | Back::Branch(..) | Back::Wrote(_)) => {
            unreachable!("made above")
        }
        (Some(timeline), Back::BasicStatement) => back_where(
            timeline,
            motherboard,
            monitor,
            now,
            now,
            &mut |machine| {
                basic_program::at_statement(machine) && basic_program::state(machine).line.is_some()
            },
            Some(&DebugServer::basic_stop_maps(motherboard)),
            "no BASIC statement ran in the past kept",
            &last,
        ),
        (Some(timeline), Back::BasicLine) => {
            // a line's start: its first statement, or a statement of another line than the one
            // run before it (a RETURN, a NEXT back in the middle of a line); the statement before
            // is known within a stretch of the replay (one starting again goes back in time)
            let mut previous: Option<(usize, Option<u16>)> = None;
            back_where(
                timeline,
                motherboard,
                monitor,
                now,
                now,
                &mut |machine| {
                    if !basic_program::at_statement(machine) {
                        return false;
                    }
                    let state = basic_program::state(machine);
                    let Some(line) = state.line else { return false };
                    let t_state = machine.t_state_counter().value();
                    let before = previous.filter(|&(at, _)| at < t_state).and_then(|(_, line)| line);
                    previous = Some((t_state, Some(line)));
                    state.first_statement || before.is_some_and(|before| before != line)
                },
                Some(&DebugServer::basic_stop_maps(motherboard)),
                "no BASIC line ran in the past kept",
                &last,
            )
        }
    };
    debugger.set_beam(Beam::of(monitor));
    debugger.set_back_picture(last.take());
    debugger.stepped_back(motherboard, result);
    true
}

/// `motherboard` at `t_state` of the past kept (or as near as it is kept), run again from the
/// checkpoint before, and the last whole frame that drew on `monitor`. The debugger's way back
/// and the player's (`Machine::go_back`). On an error, the machine is back where it was.
#[cfg(any(feature = "debug", feature = "rewind"))]
pub fn go_to(
    timeline: &Timeline,
    motherboard: &mut Motherboard,
    monitor: &mut dyn AnyMonitor,
    t_state: usize,
) -> (Result<(), String>, Option<RgbImage>) {
    let last = std::cell::Cell::new(None);
    // the picture is drawn from the time gone to: the monitor forgets the one it was at
    monitor.resync();
    let result = match timeline.oldest_t_state().zip(timeline.newest_t_state()) {
        Some((oldest, newest)) => timeline.seek_or_back(motherboard, t_state.clamp(oldest, newest), &mut |machine| {
            keep(&last, step_instruction(machine, monitor));
        }),
        None => Err("the machine's past is empty".to_owned()),
    };
    (result, last.take())
}

/// The frame a replay's step ended, if it ended one, kept as the last.
#[cfg(any(feature = "debug", feature = "rewind"))]
fn keep(last: &std::cell::Cell<Option<RgbImage>>, frame: Option<RgbImage>) {
    if frame.is_some() {
        last.set(frame);
    }
}

/// The refusal of a step back past the oldest checkpoint.
#[cfg(feature = "debug")]
const NOT_KEPT: &str = "the machine's past is not kept that far back";

/// The machine at the last instruction start before `before` where `test` holds, searched back
/// from checkpoint to checkpoint by a replay without the picture (when nothing on the joystick
/// port sees the screen: faster), then reached by one drawing it. Refused (`none`), the machine
/// left at `now`, when it held nowhere in the past kept.
#[cfg(feature = "debug")]
// (without the past kept, the timeline it is given cannot be: its body ends at the first call)
#[cfg_attr(not(feature = "rewind"), allow(unused_variables))]
#[allow(clippy::too_many_arguments)]
fn back_where(
    timeline: &Timeline,
    motherboard: &mut Motherboard,
    monitor: &mut dyn AnyMonitor,
    now: usize,
    before: usize,
    test: &mut dyn FnMut(&Motherboard) -> bool,
    wanted: Option<&AccessMaps>,
    none: &str,
    last: &std::cell::Cell<Option<RgbImage>>,
) -> Result<(), String> {
    let unseen = can_run_unseen(motherboard);
    let found = {
        let mut search = |machine: &mut Motherboard| {
            if unseen {
                machine.set_video(false);
                machine.execute_next_opcode_no_video();
            } else {
                step_instruction(machine, monitor);
            }
        };
        let mut back = timeline.search_back(before);
        let found = loop {
            match timeline.search_more(&mut back, motherboard, &mut search, test, wanted, usize::MAX) {
                Ok(None) => continue,
                Ok(Some(found)) => break Ok(found),
                Err(error) => break Err(error),
            }
        };
        motherboard.set_video(true);
        found
    };
    // the picture is drawn from the time gone to: the monitor forgets the one it was at
    monitor.resync();
    let mut step = |machine: &mut Motherboard| {
        keep(last, step_instruction(machine, monitor));
    };
    match found {
        Ok(Some(t_state)) => timeline.seek_or_back(motherboard, t_state, &mut step),
        Ok(None) => {
            timeline.seek(motherboard, now, &mut step)?;
            Err(none.to_owned())
        }
        Err(error) => {
            timeline.seek(motherboard, now, &mut step)?;
            Err(error)
        }
    }
}

/// The T-states a run back replays a call at most: a slice, the window alive between two.
#[cfg(feature = "debug")]
const BACK_SLICE_T_STATES: usize = 8 * FRAME_T_STATES;

#[cfg(feature = "debug")]
/// Run backwards, a slice more: the machine at the last instruction start before where it
/// started where a breakpoint stops it (where a run forwards would have stopped), a BASIC one
/// for a BASIC run back. The stretches of the past where no breakpoint's address was used are
/// left out. Over (found, found nowhere: the machine back where it was, given up), the stop is
/// told; else the run is given back to the debugger, for the next call.
fn run_back_on(debugger: &mut DebugServer, motherboard: &mut Motherboard, monitor: &mut dyn AnyMonitor, mut run: BackRun) {
    // given up (Escape, the button), or the machine run again: back where it started
    let resume = !debugger.paused();
    let given_up = debugger.take_back_cancelled() || resume;
    let last = std::cell::Cell::new(None);
    let result = {
        let Some(timeline) = debugger.rewind() else {
            debugger.stepped_back(motherboard, Err("the machine's past is no longer kept".to_owned()));
            return;
        };
        monitor.resync();
        let mut drawn = |machine: &mut Motherboard| {
            keep(&last, step_instruction(machine, monitor));
        };
        if given_up {
            timeline
                .seek(motherboard, run.from, &mut drawn)
                .and(Err("the run back was given up".to_owned()))
        } else {
            let found = match run.back {
                Back::BasicBreakpoint => {
                    search_basic_breakpoints(debugger, timeline, motherboard, monitor, &mut run.search)
                }
                Back::Wrote(address) => {
                    let watched = debugger.watches_the_bus();
                    let found = search_writes(timeline, motherboard, monitor, &mut run.search, address);
                    motherboard.watch_bus(watched);
                    found
                }
                _ => search_breakpoints(debugger, timeline, motherboard, monitor, &mut run.search),
            };
            let mut drawn = |machine: &mut Motherboard| {
                keep(&last, step_instruction(machine, monitor));
            };
            match found {
                // more to search: the next call
                Ok(None) => {
                    debugger.set_back_run(run);
                    return;
                }
                Ok(Some(Some(t_state))) => timeline.seek_or_back(motherboard, t_state, &mut drawn),
                Ok(Some(None)) => timeline.seek(motherboard, run.from, &mut drawn).and(Err(match run.back {
                    Back::BasicBreakpoint => "no BASIC breakpoint stops the program in the past kept".to_owned(),
                    Back::Wrote(_) => "nothing wrote this byte in the past kept".to_owned(),
                    _ => "no breakpoint stops the machine in the past kept".to_owned(),
                })),
                Err(error) => timeline.seek(motherboard, run.from, &mut drawn).and(Err(error)),
            }
        }
    };
    debugger.set_beam(Beam::of(monitor));
    debugger.set_back_picture(last.take());
    // (a BASIC run back stops as a BASIC stop: marked when asked, see `DebugServer::go_back`)
    debugger.stepped_back(motherboard, result);
    if resume {
        debugger.set_paused(false);
    }
}

/// A slice of a run back to a breakpoint (execution, memory, I/O; see
/// [`DebugServer::stops_backward`]), drawn (a condition may test the beam).
#[cfg(feature = "debug")]
fn search_breakpoints(
    debugger: &DebugServer,
    timeline: &Timeline,
    motherboard: &mut Motherboard,
    monitor: &mut dyn AnyMonitor,
    search: &mut crate::debugger::rewind::BackSearch,
) -> Result<Option<Option<usize>>, String> {
    // the bus accesses of the instruction just replayed, for the memory and I/O breakpoints
    let watched = debugger.watches_the_bus();
    if watched {
        motherboard.take_bus_accesses();
    }
    // (the T-state they ended at: those of another stretch of the replay are not this one's)
    let accesses = std::cell::RefCell::new((usize::MAX, Vec::new()));
    let beam = std::cell::Cell::new(None);
    let mut step = |machine: &mut Motherboard| {
        step_instruction(machine, monitor);
        beam.set(Some(Beam::of(monitor)));
        if watched {
            *accesses.borrow_mut() = (machine.t_state_counter().value(), machine.take_bus_accesses());
        }
    };
    let wanted = debugger.backward_stop_maps();
    timeline.search_more(
        search,
        motherboard,
        &mut step,
        &mut |machine| {
            let accesses = accesses.borrow();
            let just_run = if accesses.0 == machine.t_state_counter().value() { &accesses.1[..] } else { &[] };
            debugger.stops_backward(machine, just_run, beam.get())
        },
        Some(&wanted),
        BACK_SLICE_T_STATES,
    )
}

/// A slice of a run back to the last write to `address` (a RAM byte), without the picture when
/// nothing sees it; the bus watched meanwhile (the caller puts it back as it was).
#[cfg(feature = "debug")]
fn search_writes(
    timeline: &Timeline,
    motherboard: &mut Motherboard,
    monitor: &mut dyn AnyMonitor,
    search: &mut crate::debugger::rewind::BackSearch,
    address: bemu_chips::memory::PhysicalAddress,
) -> Result<Option<Option<usize>>, String> {
    let wanted = DebugServer::write_maps(address);
    let unseen = can_run_unseen(motherboard);
    motherboard.set_video(!unseen);
    motherboard.watch_bus(true);
    // the accesses of the instruction just replayed, and the T-state it ended at
    let accesses = std::cell::RefCell::new((usize::MAX, Vec::new()));
    let found = timeline.search_more(
        search,
        motherboard,
        &mut |machine| {
            if unseen {
                machine.execute_next_opcode_no_video();
            } else {
                step_instruction(machine, monitor);
            }
            *accesses.borrow_mut() = (machine.t_state_counter().value(), machine.take_bus_accesses());
        },
        &mut |machine| {
            let accesses = accesses.borrow();
            accesses.0 == machine.t_state_counter().value() && DebugServer::wrote(machine, &accesses.1, address)
        },
        Some(&wanted),
        BACK_SLICE_T_STATES,
    );
    motherboard.set_video(true);
    found
}

/// A slice of a run back to a BASIC breakpoint, without the picture when nothing sees it.
#[cfg(feature = "debug")]
fn search_basic_breakpoints(
    debugger: &DebugServer,
    timeline: &Timeline,
    motherboard: &mut Motherboard,
    monitor: &mut dyn AnyMonitor,
    search: &mut crate::debugger::rewind::BackSearch,
) -> Result<Option<Option<usize>>, String> {
    let wanted = DebugServer::basic_stop_maps(motherboard);
    let unseen = can_run_unseen(motherboard);
    motherboard.set_video(!unseen);
    let found = timeline.search_more(
        search,
        motherboard,
        &mut |machine| {
            if unseen {
                machine.execute_next_opcode_no_video();
            } else {
                step_instruction(machine, monitor);
            }
        },
        &mut |machine| debugger.basic_stops_backward(machine),
        Some(&wanted),
        BACK_SLICE_T_STATES,
    );
    motherboard.set_video(true);
    found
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

/// A script about to play on `runner` takes over from `machine`: the same drives, the same
/// precision (the one chosen on the running machine, which the script's `reset` keeps), and
/// the sound goes on through the runner's machine (given back with [`end_script`]).
pub fn start_script(runner: &mut CslRunner, machine: &mut Motherboard) {
    runner.set_precision(machine.precision());
    runner.motherboard_mut().set_fallback(machine.fallback());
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

/// Play `runner`'s script for a frame without any picture, as [`run_hidden`] does for a
/// machine without a script; with it where the picture is needed ([`CslRunner::can_run_unseen`]).
pub fn play_unseen(runner: &mut CslRunner) -> ScriptStep {
    if !runner.can_run_unseen() {
        return play_frame(runner);
    }
    let hidden = runner.hide_frame();
    let step = loop {
        let left = hidden.without_picture(runner.motherboard());
        runner.set_unseen(left > 0);
        // (the last instructions one at a time: `CslRunner::step`)
        match runner.advance(left.max(1)) {
            Ok(Progress::Done(report)) => break ScriptStep::Done(Ok(report)),
            Err(e) => break ScriptStep::Done(Err(e)),
            Ok(_) if hidden.is_over(runner.motherboard()) => break ScriptStep::Running,
            Ok(_) => {}
        }
    };
    runner.frame_hidden();
    step
}

/// The machine of a script that ended (or was stopped): it goes on as the frontend's, the
/// sound with it.
pub fn end_script(runner: &mut CslRunner) -> Motherboard {
    std::mem::take(runner.motherboard_mut())
}

#[cfg(all(test, feature = "debug", feature = "rewind"))]
mod test {
    use super::*;

    /// A still picture stays where it is on the monitor when a host that is late hides some of
    /// its frames, whatever the length of the program's frames and where its instructions fall.
    #[test]
    fn a_still_picture_does_not_move_when_frames_are_hidden() {
        // (R4, R5: 312 lines, 311, 313, 304, 320)
        for (r4, r5) in [(38, 0), (37, 7), (38, 1), (37, 0), (39, 0)] {
            let mut machine = Motherboard::default();
            let mut monitor = Monitor::default();
            for _ in 0..100 {
                run_frame(&mut machine, &mut monitor, None, None, FRAME_T_STATES * 2);
            }
            #[rustfmt::skip]
            let program = [
                0xf3, // DI
                0x01, 0x04, 0xbc, 0xed, 0x49, 0x01, r4, 0xbd, 0xed, 0x49,
                0x01, 0x05, 0xbc, 0xed, 0x49, 0x01, r5, 0xbd, 0xed, 0x49,
                0xe3, 0xe3, 0x18, 0xfc, // EX (SP),HL twice, JR to them: 15 us a turn
            ];
            machine.ram_banks_mut()[1][..program.len()].copy_from_slice(&program);
            machine.set_pc(0x4000);
            let mut still = None;
            for _ in 0..100 {
                still = run_frame(&mut machine, &mut monitor, None, None, FRAME_T_STATES * 2);
            }
            let still = still.expect("a picture");
            let mut moved = 0;
            for frame in 0..60 {
                if frame % 3 != 0 {
                    run_hidden(&mut machine, &mut monitor);
                } else {
                    let picture = run_frame(&mut machine, &mut monitor, None, None, FRAME_T_STATES * 2);
                    moved += u32::from(picture.expect("a picture") != still);
                }
            }
            assert_eq!(moved, 0, "R4 {r4}, R5 {r5}: pictures of 20 that moved");
        }
    }

    /// The same while a script plays (the validation page of the web site).
    #[test]
    fn a_still_picture_does_not_move_when_a_script_hides_frames() {
        let mut runner = CslRunner::new(std::env::temp_dir().join("bemu_hidden_script"));
        runner.take_no_screenshots();
        runner.start_text("csl_version 1.4\nreset\nwait 9000000\n", ".").unwrap();
        for _ in 0..200 {
            play_frame(&mut runner);
        }
        let still = runner.last_frame().expect("a picture").clone();
        let mut moved = 0;
        for frame in 0..90 {
            if frame % 3 != 0 {
                assert!(matches!(play_unseen(&mut runner), ScriptStep::Running));
            } else {
                assert!(matches!(play_frame(&mut runner), ScriptStep::Frame));
                moved += u32::from(*runner.last_frame().expect("a picture") != still);
            }
        }
        assert_eq!(moved, 0, "pictures of 30 that moved");
    }

    /// A script played with the picture of one frame in three, as a host that is late does: the
    /// same machine at its end. Only a script without its screenshots leaves pictures out.
    #[test]
    fn a_script_without_screenshots_runs_the_same_without_its_pictures() {
        let text = "csl_version 1.4\nreset\nwait 1500000\nkey_output 'MODE 0\\(RET)'\nscreenshot\nwait 300000\n";
        // (the machine at the end, the frames shown, the screenshots reported)
        let play = |screenshots: bool, late: bool| {
            let mut runner = CslRunner::new(std::env::temp_dir().join("bemu_unseen_script"));
            if !screenshots {
                runner.take_no_screenshots();
            }
            runner.start_text(text, ".").unwrap();
            let mut shown = 0;
            for frame in 0.. {
                let step = if late && frame % 3 != 0 { play_unseen(&mut runner) } else { play_frame(&mut runner) };
                match step {
                    ScriptStep::Frame => shown += 1,
                    ScriptStep::Running => {}
                    ScriptStep::Done(report) => {
                        let taken = report.unwrap().screenshots.len();
                        let machine = runner.motherboard();
                        return ((machine.t_state_counter().value(), machine.state_hash()), shown, taken);
                    }
                }
            }
            unreachable!()
        };
        let (seen, every, taken) = play(false, false);
        assert_eq!(taken, 0);
        let (late, some, _) = play(false, true);
        assert_eq!(late, seen, "the same machine");
        assert!(some < every / 2, "{some} pictures of {every}");
        // (its screenshot needs the pictures: none left out)
        let (with_shots, all, taken) = play(true, true);
        assert_eq!((with_shots, taken), (seen, 1));
        assert!(all + 1 >= every, "{all} pictures of {every}");
    }

    /// A host's turn makes the step back asked, as the hosts did each by its own lines, and has
    /// nothing to tell of a machine that has nothing.
    #[test]
    fn a_turn_makes_the_step_back_asked() {
        let mut machine = Motherboard::default();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        for _ in 0..30 {
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        let quiet = turn(&mut debugger, &mut machine, &mut monitor);
        assert!(quiet.notices.is_empty() && quiet.back_picture.is_none());
        debugger.step();
        run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        let now = machine.t_state_counter().value();
        debugger.step_back(crate::debugger::rewind::Grain::Frame).unwrap();
        turn(&mut debugger, &mut machine, &mut monitor);
        assert!(machine.t_state_counter().value() < now, "gone back");
        assert!(!debugger.has_step_back(), "made once");
    }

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

        debugger.step_back(crate::debugger::rewind::Grain::Instruction).unwrap();
        assert!(step_back(&mut debugger, &mut machine, &mut monitor));
        assert!(debugger.paused());
        assert_eq!(
            (machine.t_state_counter().value(), machine.state_hash()),
            before[1]
        );
        assert_eq!(debugger.history().count(), history - 1);
        assert!(!step_back(&mut debugger, &mut machine, &mut monitor), "done once");

        // a frame back, then running on: the machine goes on as it did
        debugger.step_back(crate::debugger::rewind::Grain::Frame).unwrap();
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

    /// Make the step back asked, a run back to its end (a slice a call, as the frontends do).
    fn step_back_whole(debugger: &mut DebugServer, machine: &mut Motherboard, monitor: &mut dyn AnyMonitor) -> bool {
        let mut made = false;
        while step_back(debugger, machine, monitor) {
            made = true;
            if !debugger.has_step_back() {
                break;
            }
        }
        made
    }

    /// A program writing &4000 every frame and a half or so: DI; LD HL,&4000; then LD DE,&1000,
    /// a loop down to 0, INC (HL) (at &8009), JR back to LD DE.
    fn slow_writer() -> Motherboard {
        let mut machine = Motherboard::default();
        let program = [
            0xf3, 0x21, 0x00, 0x40, // DI; LD HL,&4000
            0x11, 0x00, 0x10, // &8004: LD DE,&1000
            0x1b, // &8007: DEC DE
            0x7a, // LD A,D
            0xb3, // OR E
            0x20, 0xfb, // JR NZ,&8007
            0x34, // &800C: INC (HL)
            0x18, 0xf5, // JR &8004
        ];
        for (at, byte) in program.into_iter().enumerate() {
            machine.write_byte(0x8000 + at as u16, byte);
        }
        machine.set_pc(0x8000);
        machine
    }

    /// Run on from each stop, `count` stops: where each was (T-state, machine).
    fn stops(
        machine: &mut Motherboard,
        monitor: &mut dyn AnyMonitor,
        debugger: &mut DebugServer,
        count: usize,
    ) -> Vec<(usize, u64)> {
        let mut stops = Vec::new();
        while stops.len() < count {
            debugger.set_paused(false);
            if run_frame(machine, monitor, Some(debugger), None, FRAME_T_STATES * 2).is_none()
                && debugger.paused()
            {
                stops.push((machine.t_state_counter().value(), machine.state_hash()));
            }
        }
        stops
    }

    /// Run back to a breakpoint: an execution one, a memory one; each time where the run
    /// forwards had stopped before, over the checkpoints between.
    #[test]
    fn running_back_stops_where_a_breakpoint_did() {
        use bemu_debug::breakpoints::{AdvancedBreakpoint, BreakpointAccess, BreakpointKind};
        for memory in [false, true] {
            let mut machine = slow_writer();
            let mut monitor = Monitor::default();
            let mut debugger = DebugServer::offline();
            debugger.set_rewind(true);
            frames(&mut machine, &mut monitor, &mut debugger, 3);
            if memory {
                let brk = AdvancedBreakpoint {
                    kind: BreakpointKind::Memory,
                    access: BreakpointAccess::Write,
                    ..AdvancedBreakpoint::exec(0x4000)
                };
                debugger.add_advanced_breakpoint(brk, &mut machine);
            } else {
                debugger.add_exec_breakpoint(0x800c, &machine);
            }
            let stops = stops(&mut machine, &mut monitor, &mut debugger, 5);
            for pair in stops.windows(2) {
                assert!(pair[1].0 - pair[0].0 > FRAME_T_STATES, "a checkpoint between: {stops:?}");
            }
            for expected in stops.iter().rev().skip(1) {
                debugger.go_back(Back::Breakpoint).unwrap();
                assert!(step_back_whole(&mut debugger, &mut machine, &mut monitor));
                assert!(debugger.paused());
                assert_eq!(
                    (machine.t_state_counter().value(), machine.state_hash()),
                    *expected,
                    "memory: {memory}"
                );
                if memory {
                    // just after the write, as a run forwards stops
                    assert_eq!(machine.pc(), 0x800d);
                }
            }
            // before the first stop: the frames run before the breakpoint was set hit it too
            debugger.go_back(Back::Breakpoint).unwrap();
            step_back_whole(&mut debugger, &mut machine, &mut monitor);
            assert!(machine.t_state_counter().value() < stops[0].0);
            assert_eq!(machine.pc(), if memory { 0x800d } else { 0x800c });

            // the timeline's bar: forward into the future left, then back
            debugger.go_back(Back::To(stops[4].0)).unwrap();
            step_back(&mut debugger, &mut machine, &mut monitor);
            assert_eq!(machine.state_hash(), stops[4].1);
            debugger.go_back(Back::To(stops[2].0)).unwrap();
            step_back(&mut debugger, &mut machine, &mut monitor);
            assert_eq!(machine.state_hash(), stops[2].1);
        }
    }

    /// Run from the past, the machine replays the future kept: it stops at the breakpoints it
    /// stopped at then, the future still kept, the debugger seeing each instruction.
    #[test]
    fn a_run_from_the_past_stops_where_it_stopped_then() {
        let mut machine = slow_writer();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        debugger.add_exec_breakpoint(0x800c, &machine);
        let kept = stops(&mut machine, &mut monitor, &mut debugger, 5);
        let newest = debugger.rewind().unwrap().newest_t_state();
        debugger.go_back(Back::To(kept[1].0)).unwrap();
        step_back_whole(&mut debugger, &mut machine, &mut monitor);
        assert!(debugger.is_active(), "a replay is followed");
        let again = stops(&mut machine, &mut monitor, &mut debugger, 3);
        assert_eq!(again, kept[2..]);
        assert_eq!(debugger.rewind().unwrap().newest_t_state(), newest, "the future kept");
    }

    /// A step back keeps the instructions of the future it left: a run replaying them takes
    /// them back into the history; a run doing something else forgets them.
    #[test]
    fn the_history_keeps_the_future_a_step_back_left() {
        let mut machine = slow_writer();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        debugger.set_recording_history(true);
        debugger.set_history_size(1000);
        for _ in 0..3 {
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        let before: Vec<_> = debugger.history_entries().collect();
        let now = machine.t_state_counter().value();
        debugger.go_back(Back::To(before[900].start)).unwrap();
        step_back_whole(&mut debugger, &mut machine, &mut monitor);
        let future: Vec<_> = debugger.future().copied().collect();
        assert_eq!(future, before[900..], "the instructions after the machine");
        assert_eq!(debugger.history_entries().collect::<Vec<_>>(), before[..900]);

        // replayed a few: back in the history, the rest still ahead
        for _ in 0..5 {
            debugger.step();
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        assert_eq!(debugger.future().copied().collect::<Vec<_>>(), before[905..]);
        assert_eq!(debugger.history_entries().last(), Some(before[904]));
        assert!(machine.t_state_counter().value() < now);

        // another future: forgotten
        machine.write_byte(0x4000, 0x77);
        machine.set_pc(0x8004);
        debugger.step();
        run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        assert_eq!(debugger.future().count(), 0);
    }

    /// Who wrote a byte: a run back stops after the last instruction that wrote it; a byte
    /// nothing wrote leaves the machine where it was.
    #[test]
    fn a_run_back_finds_who_wrote_a_byte() {
        use bemu_chips::memory::PhysicalAddress;
        let mut machine = slow_writer();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        // after INC (HL): where the run back is to stop
        debugger.add_exec_breakpoint(0x800d, &machine);
        let kept = stops(&mut machine, &mut monitor, &mut debugger, 2);
        debugger.remove_exec_breakpoint(0x800d, &machine);
        debugger.set_paused(false);
        run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        let from = (machine.t_state_counter().value(), machine.state_hash());
        debugger.go_back(Back::Wrote(PhysicalAddress::Ram { bank: 1, offset: 0 })).unwrap();
        step_back_whole(&mut debugger, &mut machine, &mut monitor);
        assert_eq!((machine.t_state_counter().value(), machine.state_hash()), kept[1]);
        assert_eq!(machine.pc(), 0x800d);

        // nothing wrote &4001: back where it was
        debugger.go_back(Back::To(from.0)).unwrap();
        step_back_whole(&mut debugger, &mut machine, &mut monitor);
        debugger.go_back(Back::Wrote(PhysicalAddress::Ram { bank: 1, offset: 1 })).unwrap();
        step_back_whole(&mut debugger, &mut machine, &mut monitor);
        assert_eq!((machine.t_state_counter().value(), machine.state_hash()), from);
    }

    /// The stops are marked on the past; a bookmark brings the machine back where it was pinned.
    #[test]
    fn the_stops_are_marked_and_a_bookmark_comes_back() {
        use crate::debugger::rewind::{marks, Mark};
        let mut machine = slow_writer();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        debugger.add_exec_breakpoint(0x800c, &machine);
        let kept = stops(&mut machine, &mut monitor, &mut debugger, 3);
        let pinned = kept[1];
        // pinned at the second stop, while there
        debugger.go_back(Back::To(pinned.0)).unwrap();
        step_back_whole(&mut debugger, &mut machine, &mut monitor);
        debugger.rewind_mut().unwrap().add_bookmark(None, pinned.0).unwrap();
        debugger.remove_exec_breakpoint(0x800c, &machine);
        for _ in 0..3 {
            debugger.set_paused(false);
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        let timeline = debugger.rewind().unwrap();
        let stopped: Vec<usize> = timeline
            .marks()
            .into_iter()
            .filter(|mark: &Mark| mark.kinds & marks::STOP != 0)
            .map(|mark| mark.t_state)
            .collect();
        assert_eq!(stopped, kept.iter().map(|k| k.0).collect::<Vec<_>>());
        let (branch, at) = timeline.bookmark_target(0).unwrap();
        assert_eq!((branch, at), (None, pinned.0));
        debugger.go_back(Back::To(at)).unwrap();
        step_back_whole(&mut debugger, &mut machine, &mut monitor);
        assert_eq!((machine.t_state_counter().value(), machine.state_hash()), pinned);
    }

    /// A change in the past keeps the future it left as a branch: the debugger goes back to it,
    /// the machine as it was there.
    #[test]
    fn the_future_left_by_a_change_is_a_branch_to_go_back_to() {
        let mut machine = slow_writer();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        for _ in 0..30 {
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        let first = (machine.t_state_counter().value(), machine.state_hash());
        let back_to = first.0 - 10 * FRAME_T_STATES;
        debugger.go_back(Back::To(back_to)).unwrap();
        step_back_whole(&mut debugger, &mut machine, &mut monitor);
        machine.write_byte(0x4000, 0x99);
        debugger.set_paused(false);
        for _ in 0..5 {
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        let timeline = debugger.rewind().unwrap();
        let kept = timeline.branches().into_iter().find(|b| !b.on_path).expect("the future left");
        assert_eq!(kept.end, first.0);
        debugger.go_back(Back::Branch(kept.id, Some(first.0))).unwrap();
        step_back_whole(&mut debugger, &mut machine, &mut monitor);
        assert!(debugger.paused());
        assert_eq!((machine.t_state_counter().value(), machine.state_hash()), first);
    }

    /// A run back over a long past goes a slice a call, its progress growing; given up, the
    /// machine is back where it was. One whose breakpoint's address the past never used is
    /// answered at once.
    #[test]
    fn a_run_back_goes_a_slice_at_a_time_and_can_be_given_up() {
        use bemu_debug::breakpoints::{AdvancedBreakpoint, Condition};
        let mut machine = slow_writer();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        for _ in 0..200 {
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        let here = (machine.t_state_counter().value(), machine.state_hash());
        debugger.set_paused(true);
        // run at every loop, never true: every stretch is searched
        let never = AdvancedBreakpoint {
            condition: Some(Condition::parse("A == 0x99 && A == 0x98").unwrap()),
            ..AdvancedBreakpoint::exec(0x8007)
        };
        debugger.add_advanced_breakpoint(never, &mut machine);
        debugger.go_back(Back::Breakpoint).unwrap();
        let mut progress = Vec::new();
        for _ in 0..3 {
            assert!(step_back(&mut debugger, &mut machine, &mut monitor));
            progress.push(debugger.back_progress().expect("under way"));
        }
        assert!(progress.windows(2).all(|p| p[0] < p[1]) && progress[2] < 1.0, "{progress:?}");
        debugger.cancel_back_run();
        assert!(step_back(&mut debugger, &mut machine, &mut monitor));
        assert!(!debugger.has_step_back() && debugger.paused());
        assert_eq!((machine.t_state_counter().value(), machine.state_hash()), here);
        assert!(debugger.take_stop_note().is_some_and(|note| note.contains("given up")));

        // an address never run: one call
        debugger.clear_breakpoints(&mut machine);
        debugger.add_exec_breakpoint(0x9000, &machine);
        debugger.go_back(Back::Breakpoint).unwrap();
        assert!(step_back(&mut debugger, &mut machine, &mut monitor));
        assert!(!debugger.has_step_back(), "answered at once");
        assert_eq!((machine.t_state_counter().value(), machine.state_hash()), here);
    }

    /// An API request to `debugger`: its status.
    fn api(debugger: &mut DebugServer, machine: &mut Motherboard, method: &str, path: &str, body: &str) -> u16 {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let request = bemu_debug_server::debug_server::ApiRequest {
            method: method.to_owned(),
            path: path.to_owned(),
            query: query
                .split('&')
                .filter(|p| !p.is_empty())
                .map(|p| {
                    let (k, v) = p.split_once('=').unwrap();
                    (k.to_owned(), v.to_owned())
                })
                .collect(),
            body: body.as_bytes().to_vec(),
        };
        debugger.handle(&request, machine).status
    }

    /// Run frames until `debugger` pauses the machine.
    fn until_paused(machine: &mut Motherboard, monitor: &mut dyn AnyMonitor, debugger: &mut DebugServer) {
        for _ in 0..2000 {
            run_frame(machine, monitor, Some(debugger), None, FRAME_T_STATES * 2);
            if debugger.paused() {
                return;
            }
        }
        panic!("never paused");
    }

    /// Where a BASIC stop is: (T-state, machine, line, statement, first of its line).
    fn basic_stop(machine: &Motherboard) -> (usize, u64, u16, u16, bool) {
        let state = basic_program::state(machine);
        (
            machine.t_state_counter().value(),
            machine.state_hash(),
            state.line.unwrap(),
            state.stmt_addr,
            state.first_statement,
        )
    }

    /// The BASIC steps back land where the BASIC steps forwards stopped: a statement, the start
    /// of a line (a RETURN back in the middle of one is one), a BASIC breakpoint; the BASIC
    /// debugger then shows the program stopped.
    #[test]
    fn basic_steps_back_land_where_the_basic_steps_stopped() {
        let mut machine = Motherboard::default();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        while machine.t_state_counter().value() < bemu_debug_server::debug_server::BASIC_BOOT_T_STATES {
            run_frame(&mut machine, &mut monitor, Some(&mut debugger), None, FRAME_T_STATES * 2);
        }
        let program = "10 A=1:B=2\n20 GOSUB 100:C=3\n30 GOTO 10\n100 D=4:RETURN\n";
        assert_eq!(api(&mut debugger, &mut machine, "POST", "/api/basic?run=1", program), 200);
        api(&mut debugger, &mut machine, "POST", "/api/basic_bp", "10");
        until_paused(&mut machine, &mut monitor, &mut debugger);
        api(&mut debugger, &mut machine, "POST", "/api/basic_bp", "");
        let mut stops = vec![basic_stop(&machine)];
        for _ in 0..9 {
            api(&mut debugger, &mut machine, "POST", "/api/basic_step", "");
            until_paused(&mut machine, &mut monitor, &mut debugger);
            stops.push(basic_stop(&machine));
        }
        let lines: Vec<u16> = stops.iter().map(|stop| stop.2).collect();
        assert_eq!(lines, [10, 10, 20, 100, 100, 20, 30, 10, 10, 20], "{stops:?}");
        let back = |debugger: &mut DebugServer, machine: &mut Motherboard, monitor: &mut dyn AnyMonitor, to: Back| {
            debugger.go_back(to).unwrap();
            assert!(step_back_whole(debugger, machine, monitor));
            assert!(debugger.basic_stopped(machine), "a BASIC stop");
            basic_stop(machine)
        };
        // a statement at a time
        for expected in stops.iter().rev().skip(1) {
            assert_eq!(back(&mut debugger, &mut machine, &mut monitor, Back::BasicStatement), *expected);
        }
        // a line at a time, from the last stop: the starts of the lines run (C=3, after the
        // RETURN, is the start of line 20 run again)
        debugger.go_back(Back::To(stops[9].0)).unwrap();
        step_back(&mut debugger, &mut machine, &mut monitor);
        let starts: Vec<_> = stops
            .iter()
            .enumerate()
            .filter(|&(i, stop)| stop.4 || (i > 0 && stops[i - 1].2 != stop.2))
            .map(|(_, stop)| *stop)
            .filter(|stop| stop.0 < stops[9].0)
            .collect();
        assert_eq!(starts.iter().map(|s| s.2).collect::<Vec<_>>(), [10, 20, 100, 20, 30, 10]);
        for expected in starts.iter().rev() {
            assert_eq!(back(&mut debugger, &mut machine, &mut monitor, Back::BasicLine), *expected);
        }
        // a BASIC breakpoint: the last time line 100 started
        debugger.go_back(Back::To(stops[9].0)).unwrap();
        step_back(&mut debugger, &mut machine, &mut monitor);
        api(&mut debugger, &mut machine, "POST", "/api/basic_bp", "100");
        assert_eq!(back(&mut debugger, &mut machine, &mut monitor, Back::BasicBreakpoint), stops[3]);
    }

    /// The frames the window runs tell their end: the older past is thinned, and a seek into it
    /// finds the machine as it was.
    #[test]
    fn the_frames_run_thin_the_older_past() {
        let mut machine = slow_writer();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        debugger.set_rewind(true);
        debugger
            .rewind_mut()
            .unwrap()
            .set_thinning(8 * FRAME_T_STATES, 3 * FRAME_T_STATES);
        let seen = frames(&mut machine, &mut monitor, &mut debugger, 40);
        let timeline = debugger.rewind().unwrap();
        assert!(timeline.whole_len() * 2 < timeline.len(), "{} of {}", timeline.whole_len(), timeline.len());
        for &(t_state, hash) in seen.iter().take(30).rev().step_by(7) {
            debugger.go_back(Back::To(t_state)).unwrap();
            assert!(step_back(&mut debugger, &mut machine, &mut monitor));
            assert_eq!(machine.state_hash(), hash, "at {t_state}");
        }
    }

    /// Run `frames` frames through `debugger` (the past kept), each frame's end and the machine
    /// then noted.
    fn frames(
        machine: &mut Motherboard,
        monitor: &mut dyn AnyMonitor,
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
        let flat = |at| beam_of_pointer(at, DisplayMode::RAW, 0.0, &monitor);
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
        monitor: &mut dyn AnyMonitor,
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

    /// The bus traced, each instruction is followed even with nothing else asking for it (no
    /// breakpoint, the history not recorded): the board's accesses are taken as they are made,
    /// in the history, and do not pile up unread. Not traced any more, the machine runs free.
    #[test]
    fn the_bus_traced_is_read_after_each_instruction() {
        let mut machine = Motherboard::default();
        let mut monitor = Monitor::default();
        let mut debugger = DebugServer::offline();
        assert!(!debugger.is_active());
        debugger.set_history_size(5_000);
        debugger.set_tracing_bus(true, &mut machine);
        assert!(debugger.is_active() && !debugger.records_history());
        frames(&mut machine, &mut monitor, &mut debugger, 3);
        assert!(machine.take_bus_accesses().is_empty(), "read by the debugger");
        assert_eq!(debugger.history_bus().count(), debugger.history().count());
        let traced = debugger.history_bus().filter(|accesses| !accesses.is_empty()).count();
        assert!(traced > 100, "{traced} instructions with their accesses");

        debugger.set_tracing_bus(false, &mut machine);
        assert!(!debugger.is_active());
        frames(&mut machine, &mut monitor, &mut debugger, 3);
        assert!(machine.take_bus_accesses().is_empty(), "not logged any more");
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

        debugger.step_back(crate::debugger::rewind::Grain::Instruction).unwrap();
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
            debugger.step_back(crate::debugger::rewind::Grain::Instruction).unwrap();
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
        debugger.step_back(crate::debugger::rewind::Grain::Line).unwrap();
        assert!(step_back(&mut debugger, &mut machine, &mut monitor));
        let told = events.drain();
        assert!(
            told.iter().any(|event| event.contains("z80_bp")),
            "{told:?}"
        );
    }
}
