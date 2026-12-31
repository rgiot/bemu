//! Going back in time: the past kept, the steps and the runs back.

use super::*;

impl DebugServer {
    /// Keep the machine's past (`true`: from now on), to step back in it; or forget it.
    pub fn set_rewind(&mut self, on: bool) {
        #[cfg(not(feature = "rewind"))]
        let _ = on;
        #[cfg(feature = "rewind")]
        if on != self.rewind.is_some() {
            self.future.clear();
            self.rewind = on.then(|| {
                let mut timeline = crate::rewind::Timeline::default();
                // two frames before the time gone to: the monitor takes the first VSYNC it meets
                // as a frame's start (`AnyMonitor::resync`), so one whole frame is drawn before
                // the one the machine stops in, which is what shows under the beam
                timeline.set_lead_in(2 * crate::rewind::FRAME_T_STATES);
                timeline
            });
        }
    }

    /// The machine's past, when kept.
    pub fn rewind(&self) -> Option<&crate::rewind::Timeline> {
        self.rewind.as_ref()
    }

    pub fn rewind_mut(&mut self) -> Option<&mut crate::rewind::Timeline> {
        self.rewind.as_mut()
    }

    /// The machine is about to run (a frame, a step): its checkpoint, when the past is kept.
    /// In the past, the run replays the future kept (see [`crate::rewind::Timeline::begin_run`]).
    pub fn before_running(&mut self, motherboard: &mut Motherboard) {
        match &mut self.rewind {
            Some(timeline) => {
                timeline.begin_run(motherboard);
                // not a replay: another future than the one the history kept
                if !timeline.is_replaying() {
                    self.future.clear();
                }
            }
            // the addresses used are kept for the past's searches only
            None => motherboard.keep_access_maps(false),
        }
        // not active, the debugger does not see the instructions of this run
        if !self.is_active() {
            self.fetched = None;
        }
    }

    /// Go back by `grain` (the machine pauses there): `Err` without the past kept.
    pub fn step_back(&mut self, grain: crate::rewind::Grain) -> Result<(), String> {
        self.go_back(Back::By(grain))
    }

    /// Go back as `back` says (the machine pauses there): `Err` without the past kept.
    pub fn go_back(&mut self, back: Back) -> Result<(), String> {
        if self.rewind.as_ref().is_none_or(|timeline| timeline.is_empty()) {
            return Err("the machine's past is not kept (Debug > History > Keep the past)".to_owned());
        }
        self.cancel_run_targets();
        self.paused = true;
        self.step_back = Some(back);
        self.basic_back = back.is_basic().then_some(back);
        self.command();
        Ok(())
    }

    /// Whether a BASIC program run backwards stops at `motherboard` as it is (at a statement):
    /// a breakpoint on its line (at the line's first statement) or on the statement.
    pub fn basic_stops_backward(&self, motherboard: &Motherboard) -> bool {
        if !basic_program::at_statement(motherboard) {
            return false;
        }
        let state = basic_program::state(motherboard);
        state.line.is_some_and(|line| {
            (state.first_statement && self.basic_breakpoints.contains(&line))
                || self.basic_statement_breakpoints.contains(&state.stmt_addr)
        })
    }

    /// Whether a BASIC program run backwards has anything to stop at.
    pub fn has_basic_breakpoints(&self) -> bool {
        !self.basic_breakpoints.is_empty() || !self.basic_statement_breakpoints.is_empty()
    }

    /// The monitor showed `frame`: the past kept keeps it, small (see
    /// [`crate::rewind::Timeline::keep_picture`]).
    pub fn keep_picture(&mut self, frame: &image::RgbImage, motherboard: &Motherboard) {
        if let Some(timeline) = &mut self.rewind {
            let t_state = motherboard.t_state_counter().value();
            timeline.keep_picture(t_state, frame.as_raw(), frame.width() as usize, frame.height() as usize);
        }
    }

    /// A breakpoint stopped the machine: the past kept marks it there.
    pub(super) fn mark_stop(&mut self, motherboard: &Motherboard) {
        if let Some(timeline) = &mut self.rewind {
            timeline.mark_stop(motherboard.t_state_counter().value());
        }
    }

    /// The machine ended a run (a frame, a step, a run unseen): the past kept notes it, to
    /// tell what the host changes before the next run (see [`crate::rewind::Timeline::ran`]).
    pub fn after_running(&mut self, motherboard: &Motherboard) {
        if let Some(timeline) = &mut self.rewind {
            timeline.ran(motherboard);
        }
    }

    /// Whether a run backwards stops at `motherboard` as it is, about to run its next
    /// instruction, `accesses` the bus accesses of the instruction just run: an execution
    /// breakpoint there, or an advanced one stopping (not a watch) hit and its condition
    /// holding. Their pass counts and counters are left out: the past ran them already.
    pub fn stops_backward(
        &self,
        motherboard: &Motherboard,
        accesses: &[BusAccess],
        beam: Option<Beam>,
    ) -> bool {
        let pc = motherboard.pc();
        if self.exec_breakpoints.contains(&motherboard.physical_address(pc)) {
            return true;
        }
        let holds = |brk: &AdvancedBreakpoint, access: Option<BusAccess>| {
            brk.condition.as_ref().is_none_or(|condition| {
                condition.holds(&MachineContext {
                    motherboard,
                    access,
                    beam,
                    // (they are of the present: a run back does not know them)
                    counters: None,
                })
            })
        };
        self.advanced
            .iter()
            .filter(|brk| brk.run == RunMode::Stop)
            .any(|brk| {
                (brk.hit_by_execution(pc) && holds(brk, None))
                    || accesses
                        .iter()
                        .any(|access| brk.hit_by_access(access) && holds(brk, Some(*access)))
            })
    }

    /// The addresses a run back to the last write to `address` looks for: the RAM bank may be
    /// paged in any 16K of the Z80's space.
    pub fn write_maps(address: bemu_chips::memory::PhysicalAddress) -> AccessMaps {
        let mut wanted = AccessMaps::default();
        if let bemu_chips::memory::PhysicalAddress::Ram { offset, .. } = address {
            for slot in 0..4u16 {
                wanted.written.set(slot << 14 | offset);
            }
        }
        wanted
    }

    /// Whether the instruction just run (its bus `accesses`) wrote to `address`.
    pub fn wrote(motherboard: &Motherboard, accesses: &[BusAccess], address: bemu_chips::memory::PhysicalAddress) -> bool {
        accesses.iter().any(|access| {
            access.kind == BusAccessKind::MemoryWrite && motherboard.physical_address_for_write(access.address) == address
        })
    }

    /// Whether a run backwards has anything to stop at (a breakpoint stopping the machine).
    pub fn has_backward_stops(&self) -> bool {
        !self.exec_breakpoints.is_empty() || self.advanced.iter().any(|brk| brk.run == RunMode::Stop)
    }

    /// Whether the bus is watched for the breakpoints (the accesses of [`Self::stops_backward`]).
    pub fn watches_the_bus(&self) -> bool {
        self.watches_bus()
    }

    /// Where the last instruction of the history started, when it ended at `now` (the start a
    /// step back of an instruction goes to).
    pub fn previous_instruction_at(&self, now: usize) -> Option<usize> {
        self.history_at
            .back()
            .filter(|&&(_, end)| end == now)
            .map(|&(start, _)| start)
    }

    /// Whether a step back waits for the frontend (see [`Self::take_step_back`]), or a run back
    /// is under way.
    pub fn has_step_back(&self) -> bool {
        self.step_back.is_some() || self.back_run.is_some()
    }

    /// The run back under way, for the frontend to search on ([`Self::set_back_run`] gives it
    /// back while not over).
    pub fn take_back_run(&mut self) -> Option<BackRun> {
        self.back_run.take()
    }

    pub fn set_back_run(&mut self, run: BackRun) {
        self.back_run = Some(run);
    }

    /// How far the run back under way searched, from 0 to 1 (the past kept searched whole).
    pub fn back_progress(&self) -> Option<f32> {
        let run = self.back_run.as_ref()?;
        let oldest = self.rewind.as_ref()?.oldest_t_state()?;
        let (before, reached) = (run.search.before(), run.search.reached());
        let span = before.saturating_sub(oldest).max(1);
        Some((before.saturating_sub(reached) as f32 / span as f32).clamp(0.0, 1.0))
    }

    /// Give up the run back under way: the machine goes back where it was.
    pub fn cancel_back_run(&mut self) {
        if self.back_run.is_some() {
            self.back_cancelled = true;
            self.command();
        }
    }

    /// Whether the run back under way was given up (told once).
    pub fn take_back_cancelled(&mut self) -> bool {
        std::mem::take(&mut self.back_cancelled)
    }

    /// The addresses where a run backwards may stop (see [`Self::stops_backward`]): a stretch of
    /// the past whose access maps meet none is left out of the search. The conditions and the
    /// values are left out: they are tested where an address is met.
    pub fn backward_stop_maps(&self) -> AccessMaps {
        use bemu_chips::memory::PhysicalAddress;
        let mut wanted = AccessMaps::default();
        for address in &self.exec_breakpoints {
            match *address {
                // a RAM bank may be paged in any 16K of the Z80's space
                PhysicalAddress::Ram { offset, .. } => {
                    for slot in 0..4u16 {
                        wanted.executed.set(slot << 14 | offset);
                    }
                }
                PhysicalAddress::LowerRom { offset } => wanted.executed.set(offset),
                PhysicalAddress::UpperRom { offset, .. } => wanted.executed.set(0xc000 | offset),
            }
        }
        for brk in self.advanced.iter().filter(|brk| brk.run == RunMode::Stop) {
            for address in (0..=u16::MAX).filter(|&address| brk.covers(address)) {
                match brk.kind {
                    BreakpointKind::Event(_) => {}
                    BreakpointKind::Exec => wanted.executed.set(address),
                    BreakpointKind::Memory => {
                        if brk.access != BreakpointAccess::Write {
                            wanted.read.set(address);
                        }
                        if brk.access != BreakpointAccess::Read {
                            wanted.written.set(address);
                        }
                    }
                    BreakpointKind::Io => {
                        if brk.access != BreakpointAccess::Write {
                            wanted.io_read.set(address);
                        }
                        if brk.access != BreakpointAccess::Read {
                            wanted.io_written.set(address);
                        }
                    }
                }
            }
        }
        wanted
    }

    /// The addresses a BASIC run backwards may stop at: the interpreter's, where each statement
    /// starts (a stretch where BASIC did not run is left out).
    pub fn basic_stop_maps(motherboard: &Motherboard) -> AccessMaps {
        let mut wanted = AccessMaps::default();
        wanted.executed.set(basic_program::statement_hook(motherboard));
        wanted
    }

    /// The last whole frame a step back's replay drew, for the window: what was on the screen
    /// under the beam at the time gone to (`None`: the replay ended no frame).
    pub fn set_back_picture(&mut self, picture: Option<image::RgbImage>) {
        self.back_picture = picture;
    }

    /// See [`Self::set_back_picture`]: taken, once.
    pub fn take_back_picture(&mut self) -> Option<image::RgbImage> {
        self.back_picture.take()
    }

    /// The step back asked, for the frontend: it replays the machine with
    /// [`crate::rewind::Timeline::step_back`], then tells [`Self::stepped_back`].
    pub fn take_step_back(&mut self) -> Option<Back> {
        self.step_back.take()
    }

    /// The machine went back (or could not: `result`): the history forgets the instructions of
    /// the future left, and the clients are told of the stop.
    pub fn stepped_back(&mut self, motherboard: &Motherboard, result: Result<(), String>) {
        let now = motherboard.t_state_counter().value();
        // the history reaches the present only if an instruction of it ended where the machine
        // is (see `previous_instruction_at`)
        // (they are the future now, as long as the run kept goes on from here)
        while let Some(&(start, end)) = self.history_at.back().filter(|&&(start, _)| start >= now) {
            self.history_at.pop_back();
            self.history_bus.pop_back();
            let (pc, bytes) = self.history.pop_back().expect("as long as history_at");
            if self.future.len() >= self.history_size {
                self.future.pop_back();
            }
            self.future.push_front(RanInstruction { pc, bytes, start, end });
        }
        // a future that does not go on from here (a branch gone to, a run back far away)
        if self.future.front().is_some_and(|next| next.start != now) {
            self.future.clear();
        }
        let pc = motherboard.pc();
        self.fetched = Some((pc, instruction_bytes(motherboard, pc)));
        self.fetched_at = now;
        self.counters.time_moved(motherboard);
        self.counters.look_at_new_expressions(&MachineContext {
            motherboard,
            access: None,
            beam: self.beam,
            counters: None,
        });
        self.previous_beam = None;
        self.mark_applied();
        // why the machine may not be where it was: told with the stop
        let note = match &result {
            Err(error) => Some(error.clone()),
            Ok(()) => motherboard.replayable().err().or_else(|| {
                self.rewind
                    .as_ref()
                    .and_then(|timeline| timeline.replay_note(motherboard, now))
            }),
        };
        self.stop(motherboard, StopInfo::of("step_back"));
        self.stop_note = note;
        // a BASIC step back stops as the BASIC steps do: the BASIC debugger shows the statement
        let basic_back = self.basic_back.take();
        if let (Some(back), Ok(())) = (basic_back, &result) {
            let state = basic_program::state(motherboard);
            if let Some(line) = state.line.filter(|_| basic_program::at_statement(motherboard)) {
                self.basic_stop_pc = Some(pc);
                self.events.publish(
                    "basic_bp",
                    &BasicStopEvent {
                        line,
                        addr: hex16(state.stmt_addr),
                        reason: if back == Back::BasicBreakpoint {
                            BasicStopReason::Breakpoint
                        } else {
                            BasicStopReason::Step
                        },
                        counters: self.counters_map(),
                    },
                );
            }
        }
    }
}

/// A run back under way (see [`DebugServer::take_back_run`]): what it looks for, its search,
/// where the machine was when it started (where it goes back to when it finds nothing).
#[derive(Clone, Debug)]
pub struct BackRun {
    pub back: Back,
    pub search: crate::rewind::BackSearch,
    pub from: usize,
}

/// Where a step back goes ([`DebugServer::go_back`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    /// An instruction, a raster line, a frame back.
    By(crate::rewind::Grain),
    /// The last stop of a breakpoint before (execution, memory, I/O): a run backwards.
    Breakpoint,
    /// That T-state, back or forward in the past kept (the timeline's bar).
    To(usize),
    /// A branch of the tree of the past (see [`crate::rewind::Timeline::switch_to`]): the
    /// machine there, at that T-state (its start when `None`).
    Branch(u32, Option<usize>),
    /// The BASIC statement run before.
    BasicStatement,
    /// The start of the BASIC line run before (of this one, when in its middle).
    BasicLine,
    /// The last stop of a BASIC breakpoint before: the program run backwards.
    BasicBreakpoint,
    /// The last write to that RAM byte (a run backwards): the machine stops after the
    /// instruction that wrote it.
    Wrote(bemu_chips::memory::PhysicalAddress),
}

impl Back {
    /// A step back in the BASIC program's terms: it stops as a BASIC stop.
    pub fn is_basic(self) -> bool {
        matches!(self, Back::BasicStatement | Back::BasicLine | Back::BasicBreakpoint)
    }
}
