//! After each instruction: what is followed, what stops the machine.

use super::*;

impl DebugServer {
    /// Whether some breakpoint needs the bus accesses.
    pub(super) fn watches_bus(&self) -> bool {
        self.assignments.is_some()
            || self.follows_activity
            || self.tracing_bus
            || self
                .advanced
                .iter()
                .any(|b| matches!(b.kind, BreakpointKind::Memory | BreakpointKind::Io))
    }

    /// The motherboard logs its bus and follows its syncs only while something here asks for it.
    pub(super) fn watch_what_is_needed(&mut self, motherboard: &mut Motherboard) {
        motherboard.watch_bus(self.watches_bus());
        self.watch_needed_syncs(motherboard);
        self.watch_needed_events(motherboard);
    }

    /// (a watch begun again forgets the syncs it saw: only when it changes)
    fn watch_needed_syncs(&self, motherboard: &mut Motherboard) {
        let watch = self.break_on_bad_vsync || self.break_on_bad_hsync;
        if watch != motherboard.watches_syncs() {
            motherboard.watch_syncs(watch);
        }
    }

    /// The counters that are read run, and the board looks for what the running ones and the
    /// breakpoints wait for. To call when either changed.
    fn watch_needed_events(&mut self, motherboard: &mut Motherboard) {
        let conditions = || {
            self.advanced
                .iter()
                .filter_map(|brk| brk.condition.as_ref())
        };
        let read: Vec<_> = conditions().flat_map(Condition::counters).collect();
        let variables: Vec<_> = conditions().flat_map(Condition::variables).collect();
        let events: Vec<_> = self
            .advanced
            .iter()
            .filter_map(|brk| brk.kind.event())
            .collect();
        // (from now on: what nobody counted is not theirs)
        self.counters.instruction(&[], motherboard);
        self.counters.need(&read, &variables, &events);
        self.counters.look_at_new_expressions(&MachineContext {
            motherboard,
            access: None,
            beam: self.beam,
            counters: None,
        });
        self.wanted_events = self.counters.wanted();
        events
            .into_iter()
            .for_each(|event| self.wanted_events.add(event));
        motherboard.watch_events(self.wanted_events);
    }

    /// Change the counters (or the variables): what `change` does applies from the instruction
    /// about to run.
    pub fn change_counters<T>(
        &mut self,
        motherboard: &mut Motherboard,
        change: impl FnOnce(&mut CounterBank) -> T,
    ) -> T {
        self.counters.instruction(&[], motherboard);
        let changed = change(&mut self.counters);
        self.watch_needed_events(motherboard);
        changed
    }

    /// The counters and the variables.
    pub fn counter_bank(&self) -> &CounterBank {
        &self.counters
    }

    /// The value of `expression` now, with what only the debugger knows (the beam, the counters).
    pub fn expression_value(&self, motherboard: &Motherboard, expression: &Condition) -> i64 {
        expression.value(&MachineContext {
            motherboard,
            access: None,
            beam: self.beam,
            counters: Some(&self.counters),
        })
    }

    /// The breakpoints on an event of the board, `(index, as the monitor lists them)`.
    pub fn event_breakpoints(&self) -> Vec<(usize, String)> {
        (0..self.advanced.len())
            .filter(|index| self.advanced[*index].kind.event().is_some())
            .map(|index| (index, self.monitor_checkpoint_line(index)))
            .collect()
    }

    /// Follow what the program does for a while: the next [`ASSIGNMENTS_LEASE`] T-states, as
    /// [`Self::watch_basic_assignments`].
    pub fn watch_activity(&mut self, motherboard: &mut Motherboard) {
        let until = motherboard.t_state_counter().value().saturating_add(ASSIGNMENTS_LEASE);
        let activity = self.activity.get_or_insert_default();
        activity.follow_until(until);
        if !std::mem::replace(&mut self.follows_activity, true) {
            activity.interrupted();
            motherboard.watch_bus(true);
        }
    }

    /// What the program did while it was followed.
    pub fn activity(&self) -> Option<&crate::activity::Activity> {
        self.activity.as_deref()
    }

    /// Forget what the program did.
    pub fn reset_activity(&mut self) {
        self.activity = None;
        // asked again by the window that shows it
        self.follows_activity = false;
    }

    /// The instruction just run at `pc`.
    fn follow_activity(
        &mut self,
        motherboard: &mut Motherboard,
        accesses: &[BusAccess],
        (pc, bytes): (u16, [u8; 4]),
    ) {
        let Some(activity) = &mut self.activity else { return };
        let now = motherboard.t_state_counter().value();
        if !activity.followed(now, ASSIGNMENTS_LEASE) {
            self.follows_activity = false;
            self.watch_what_is_needed(motherboard);
            return;
        }
        let sp = motherboard.sp();
        let ran = crate::activity::Ran {
            pc,
            bytes,
            start: self.fetched_at,
            end: now,
            next: motherboard.pc(),
            sp,
            top: motherboard.read_word(sp),
        };
        let beam = self.beam.map(|beam| (beam.line as u16, beam.nop() as u8));
        activity.instruction(ran, accesses, beam);
    }

    /// Follow the BASIC program's assignments for a while: the next [`ASSIGNMENTS_LEASE`]
    /// T-states (a window showing them asks again each time it is drawn, and they stop being
    /// followed, the bus no longer watched, once it is closed).
    pub fn watch_basic_assignments(&mut self, motherboard: &mut Motherboard) {
        let until = motherboard.t_state_counter().value().saturating_add(ASSIGNMENTS_LEASE);
        match &mut self.assignments {
            Some(watch) => watch.until = until,
            None => {
                let mut layout = bemu_basic::basic_assign::Layout::default();
                // what is there already is not assigned
                bemu_basic::basic_assign::assigned(motherboard, &[], &mut layout);
                let state = basic_program::state(motherboard);
                self.assignments = Some(AssignmentWatch {
                    until,
                    written: Vec::new(),
                    statement: (state.line, state.stmt_addr),
                    // on from those told before
                    statements: self.basic_assignments.front().map_or(0, |a| a.statement + 1),
                    layout,
                });
                motherboard.watch_bus(true);
            }
        }
    }

    /// The BASIC assignments seen while followed, the latest first.
    pub fn basic_assignments(&self) -> &std::collections::VecDeque<bemu_basic::basic_assign::Assignment> {
        &self.basic_assignments
    }

    /// The writes of the instruction just run; at the start of a statement, what the one before
    /// assigned.
    fn follow_assignments(&mut self, motherboard: &mut Motherboard, accesses: &[BusAccess], at_statement: bool) {
        let Some(watch) = &mut self.assignments else {
            return;
        };
        let now = motherboard.t_state_counter().value();
        // past its lease, or a reset (the clock restarted)
        if now > watch.until || watch.until - now > ASSIGNMENTS_LEASE {
            self.assignments = None;
            self.watch_what_is_needed(motherboard);
            return;
        }
        for access in accesses {
            if access.kind == BusAccessKind::MemoryWrite && watch.written.len() < ASSIGNMENT_WRITES {
                watch.written.push(access.address);
            }
        }
        if !at_statement {
            return;
        }
        let (line, stmt_addr) = watch.statement;
        if !watch.written.is_empty() {
            for (name, value) in bemu_basic::basic_assign::assigned(motherboard, &watch.written, &mut watch.layout) {
                self.basic_assignments.push_front(bemu_basic::basic_assign::Assignment {
                    line,
                    stmt_addr,
                    statement: watch.statements,
                    name,
                    value,
                });
            }
            self.basic_assignments.truncate(ASSIGNMENTS_KEPT);
            watch.written.clear();
        }
        let state = basic_program::state(motherboard);
        watch.statement = (state.line, state.stmt_addr);
        watch.statements += 1;
    }

    /// To call after each instruction the emulation executes.
    pub fn after_instruction(&mut self, motherboard: &mut Motherboard) {
        // a replay of the future kept: the checkpoint reached gives the machine what the host
        // gave it then
        if let Some(timeline) = self.rewind.as_mut().filter(|timeline| timeline.is_replaying()) {
            timeline.replayed(motherboard);
        }
        self.mark_applied();
        let stepped = std::mem::take(&mut self.stepping);
        // what happened meanwhile, first of all counted (a machine replaced, a snapshot or another
        // model, comes without the watch)
        motherboard.watch_events(self.wanted_events);
        let events = motherboard.take_events();
        self.counters.instruction(&events, motherboard);
        if self.counters.waits_for_expressions() {
            if motherboard.cpu().answered_interrupt() {
                self.counters
                    .interrupt_taken(motherboard.sp().wrapping_add(2));
            }
            // (the bank reads its own)
            self.counters.look_at_expressions(&MachineContext {
                motherboard,
                access: None,
                beam: self.beam,
                counters: None,
            });
        }
        // The instruction just executed: what made the accesses below.
        let executed_pc = self.fetched.as_ref().map(|(pc, _)| *pc);
        let executed = self.fetched;
        if let Some(executed) = self.fetched.take() {
            // the future kept, run again: it is history again; something else: it is gone
            let ran = (executed.0, self.fetched_at);
            if self.future.front().is_some_and(|next| (next.pc, next.start) == ran) {
                self.future.pop_front();
            } else {
                self.future.clear();
            }
            if self.history.len() >= self.history_size {
                self.history.pop_front();
                self.history_at.pop_front();
                self.history_bus.pop_front();
            }
            self.history.push_back(executed);
            self.history_at
                .push_back((self.fetched_at, motherboard.t_state_counter().value()));
        }
        // Data accesses of the instruction just executed.
        let accesses = motherboard.take_bus_accesses();
        if executed.is_some() {
            let kept: &[BusAccess] = if self.tracing_bus { &accesses } else { &[] };
            self.history_bus.push_back(kept.into());
        }
        if self.assignments.is_some() {
            let at_statement = basic_program::at_statement(motherboard);
            self.follow_assignments(motherboard, &accesses, at_statement);
        }
        if let Some(executed) = executed.filter(|_| self.follows_activity) {
            self.follow_activity(motherboard, &accesses, executed);
        }
        for access in accesses {
            for index in 0..self.advanced.len() {
                if self.advanced[index].hit_by_access(&access) {
                    self.hit(index, Some((access, executed_pc)), motherboard);
                }
            }
        }
        // The instruction about to be executed.
        let pc = motherboard.pc();
        if !self.exec_breakpoints.is_empty()
            && self
                .exec_breakpoints
                .contains(&motherboard.physical_address(pc))
        {
            self.stop(motherboard, StopInfo::of("exec"));
        }
        for index in 0..self.advanced.len() {
            if self.advanced[index].hit_by_execution(pc) {
                self.hit(index, None, motherboard);
            }
        }
        for (event, _) in events {
            for index in 0..self.advanced.len() {
                if self.advanced[index].kind == BreakpointKind::Event(event)
                    && !self.advanced[index].disabled
                {
                    self.hit(index, None, motherboard);
                }
            }
        }
        if (!self.basic_breakpoints.is_empty()
            || !self.basic_statement_breakpoints.is_empty()
            || self.basic_target.is_some())
            && basic_program::at_statement(motherboard)
        {
            self.basic_statement(motherboard);
        }
        if self
            .pending_basic
            .as_ref()
            .is_some_and(|p| motherboard.t_state_counter().value() >= p.at_t_states)
        {
            let pending = self.pending_basic.take().unwrap();
            // asked before the machine was ready: its error has no request left to answer
            if let Err(error) = self.load_basic(&pending.source, pending.run, motherboard) {
                self.events
                    .publish("basic_error", &BasicErrorEvent { error });
            }
        }
        if self.break_on_bad_vsync || self.break_on_bad_hsync {
            self.check_syncs(motherboard);
        }
        if self.break_on_interrupt && motherboard.cpu().answered_interrupt() {
            self.stop_on_interrupt(motherboard);
        }
        let previous_beam = self.previous_beam.take();
        if let (Some(before), Some(after)) = (previous_beam, self.beam) {
            if let Some(index) = self
                .raster_breakpoints
                .iter()
                .position(|brk| brk.passed(before, after))
            {
                let info = StopInfo {
                    index: Some(index as u64),
                    name: self.raster_breakpoints[index].name.clone(),
                    ..StopInfo::of("raster")
                };
                self.stop(motherboard, info);
            }
        }
        // the end of a single step, told unless something else stopped it first
        if stepped && !self.paused {
            self.stop(motherboard, StopInfo::of("step"));
        }
        if stepped {
            self.paused = true;
        }
        if self.run_to == Some(pc) {
            self.stop(motherboard, StopInfo::of("run_to"));
        }
        // the routine returned: the stack above where it was (SP may wrap past &FFFF)
        if self
            .step_out_sp
            .is_some_and(|sp| (motherboard.sp().wrapping_sub(sp) as i16) > 0 && !stepped)
        {
            self.stop(motherboard, StopInfo::of("step_out"));
        }
        if let (Some(target), Some(before), Some(after)) =
            (self.run_to_beam.as_ref(), previous_beam, self.beam)
        {
            if target.passed(before, after) {
                self.stop(motherboard, StopInfo::of("run_to_beam"));
            }
        }
        // (a `step` or a `next` of the monitor with a count: the next one)
        if self.paused {
            self.monitor_repeat(motherboard);
        }
        // (still stopped: it is for good, and the Monitor window's console tells it)
        if self.paused {
            self.monitor_console_stop(motherboard);
        }
        // the lines its checkpoints were given, and those of a command file that waited
        self.monitor_run_waiting(motherboard);
        self.fetched = Some((pc, instruction_bytes(motherboard, pc)));
        self.fetched_at = motherboard.t_state_counter().value();
        self.report_pause();
        let keys = self.rewind.is_some().then(|| motherboard.keyboard().lines());
        self.type_due_keys(motherboard);
        if let Some(typist) = &mut self.autostart {
            typist.update(motherboard);
            if typist.is_done() {
                self.autostart = None;
            }
        }
        // the host changed the machine in the middle of a run (a key typed, a trigger on the
        // PC): a replay cannot do it again, a checkpoint follows it
        if let Some(keys) = keys {
            if keys != motherboard.keyboard().lines()
                || motherboard.host_edits() != self.host_edits_seen
            {
                self.host_edits_seen = motherboard.host_edits();
                self.before_running(motherboard);
            }
        }
    }

    /// Stop on the first sync (of the kinds watched) that started an unusual time after the
    /// previous one during the instruction just executed.
    fn check_syncs(&mut self, motherboard: &mut Motherboard) {
        // a machine replaced (a snapshot, another model) comes without the watch
        if !motherboard.watches_syncs() {
            motherboard.watch_syncs(true);
        }
        // taken even when skipped: none is left to stop a later run
        let irregular = motherboard.take_irregular_syncs();
        if self.skip_sync_stops {
            return;
        }
        let Some(sync) = irregular.into_iter().find(|sync| match sync.kind {
            SyncKind::Vsync => self.break_on_bad_vsync,
            SyncKind::Hsync => self.break_on_bad_hsync,
        }) else {
            return;
        };
        let (kind, name, note) = match sync.kind {
            SyncKind::Vsync => (
                "bad_vsync",
                "VSYNC",
                format!(
                    "VSYNC {} NOPs after the previous one ({} lines {} NOPs; a frame is 312 lines, {NOPS_PER_FRAME} NOPs)",
                    sync.nops,
                    sync.nops / NOPS_PER_LINE,
                    sync.nops % NOPS_PER_LINE,
                ),
            ),
            SyncKind::Hsync => (
                "bad_hsync",
                "HSYNC",
                format!(
                    "HSYNC {} NOPs after the previous one (a line is {NOPS_PER_LINE} NOPs)",
                    sync.nops
                ),
            ),
        };
        self.stop(
            motherboard,
            StopInfo {
                name: Some(format!("{name} after {} NOPs", sync.nops)),
                ..StopInfo::of(kind)
            },
        );
        self.stop_note = Some(note);
    }

    /// An interrupt was just taken: stop on the first instruction of its handler, and tell where
    /// the program was.
    fn stop_on_interrupt(&mut self, motherboard: &mut Motherboard) {
        const NMI: u16 = 0x0066;
        let (handler, sp) = (motherboard.pc(), motherboard.sp());
        let from = u16::from_le_bytes([
            motherboard.read_byte(sp),
            motherboard.read_byte(sp.wrapping_add(1)),
        ]);
        // (the answer to an NMI calls &0066 whatever the mode; in mode 2 a vector may too)
        let source = if handler == NMI && motherboard.cpu().im() != InterruptMode::Mode2 {
            "the NMI"
        } else {
            match motherboard.interrupts_now().taken {
                InterruptSource::GateArray => "the Gate Array's",
                InterruptSource::Raster => "the raster's of the CPC+",
                InterruptSource::Dma => "a sound channel's of the CPC+",
            }
        };
        self.stop(
            motherboard,
            StopInfo {
                name: Some(format!("interrupt at 0x{from:04X}")),
                ..StopInfo::of("interrupt")
            },
        );
        self.stop_note = Some(format!(
            "interrupt ({source}) taken before 0x{from:04X}, its handler at 0x{handler:04X}"
        ));
    }

    /// Stop (`true`) or not on the first instruction of the handler of each interrupt taken
    /// (maskable or not), whatever the mode and wherever the handler is.
    pub fn set_break_on_interrupt(&mut self, on: bool) {
        self.break_on_interrupt = on;
        self.command();
    }

    pub fn breaks_on_interrupt(&self) -> bool {
        self.break_on_interrupt
    }

    /// Stop (`true`) or not when a VSYNC does not start 312 lines (19968 NOPs) after the previous
    /// one.
    pub fn set_break_on_bad_vsync(&mut self, on: bool, motherboard: &mut Motherboard) {
        self.break_on_bad_vsync = on;
        self.update_sync_watch(motherboard);
    }

    /// Stop (`true`) or not when an HSYNC does not start 64 NOPs after the previous one.
    pub fn set_break_on_bad_hsync(&mut self, on: bool, motherboard: &mut Motherboard) {
        self.break_on_bad_hsync = on;
        self.update_sync_watch(motherboard);
    }

    pub fn breaks_on_bad_vsync(&self) -> bool {
        self.break_on_bad_vsync
    }

    pub fn breaks_on_bad_hsync(&self) -> bool {
        self.break_on_bad_hsync
    }

    /// The motherboard follows the syncs only while one of those breakpoints is set.
    fn update_sync_watch(&mut self, motherboard: &mut Motherboard) {
        self.watch_needed_syncs(motherboard);
        self.command();
    }

    /// Why the last stop happened, when there is more to say than where (a sync breakpoint: how
    /// far the sync was from the previous one); taken once.
    pub fn take_stop_note(&mut self) -> Option<String> {
        self.stop_note.take()
    }

    /// An advanced breakpoint hit, if its condition holds: counted, and
    /// past its pass count, acting on its counters then stopping, reporting
    /// (watch) or nothing more (count).
    /// `access`: the access, and the instruction that made it when known.
    fn hit(
        &mut self,
        index: usize,
        access: Option<(BusAccess, Option<u16>)>,
        motherboard: &mut Motherboard,
    ) {
        let (access, by) = match access {
            Some((access, by)) => (Some(access), by),
            None => (None, None),
        };
        let brk = &mut self.advanced[index];
        if let Some(condition) = &brk.condition {
            if !condition.holds(&MachineContext {
                motherboard,
                access,
                beam: self.beam,
                counters: Some(&self.counters),
            }) {
                return;
            }
        }
        brk.hits += 1;
        if brk.hits <= brk.after {
            return;
        }
        let brk = brk.clone();
        for (action, name) in &brk.counters {
            self.act_on_counter(*action, name);
        }
        if !brk.counters.is_empty() {
            // (a counter started may wait for something nobody did)
            self.watch_needed_events(motherboard);
        }
        let access = access.map(|access| EventAccess {
            access_type: match access.kind {
                BusAccessKind::MemoryRead | BusAccessKind::IoRead => "read",
                BusAccessKind::MemoryWrite | BusAccessKind::IoWrite => "write",
            }
            .to_owned(),
            addr: hex16(access.address),
            value: access.value,
            by: by.map(hex16),
        });
        match brk.run {
            RunMode::Stop => self.stop(
                motherboard,
                StopInfo {
                    index: Some(index as u64),
                    name: brk.name.clone(),
                    hits: Some(brk.hits),
                    access,
                    ..StopInfo::of(kind_name(brk.kind))
                },
            ),
            RunMode::Watch => {
                let event = WatchEvent {
                    registers: registers_event(motherboard),
                    kind: kind_name(brk.kind).to_owned(),
                    index: index as u64,
                    hits: brk.hits,
                    name: brk.name.clone(),
                    access,
                    counters: self.counters_map(),
                };
                self.monitor_note_trace(motherboard, index, &event.kind, event.access.as_ref());
                self.events.publish("watch", &event);
            }
            RunMode::Count => {}
        }
        if let (RunMode::Stop, Some(event)) = (brk.run, brk.kind.event()) {
            self.stop_note = Some(self.event_told(event));
        }
        // (the line the monitor gave it: run once this instruction is over)
        if let (Some(command), RunMode::Stop | RunMode::Watch) = (&brk.command, brk.run) {
            self.monitor_note_command(command);
        }
    }

    /// A breakpoint's counter action (the instruction just executed is
    /// already counted).
    fn act_on_counter(&mut self, action: CounterAction, name: &str) {
        let id = match (action, self.counters.counter(name)) {
            (_, Some(id)) => id,
            (CounterAction::Stop, None) => return,
            (_, None) => match self.counters.define(name, Default::default(), false) {
                Ok(id) => id,
                Err(_) => return,
            },
        };
        match action {
            CounterAction::Start => self.counters.start(id),
            CounterAction::Stop => self.counters.stop(id),
            // (what it measured before is kept: a breakpoint resets it at each lap)
            CounterAction::Reset => self.counters.reset(id),
        }
    }

    /// `vsync: VSYNC_NOPS_ELAPSED 19968, VSYNC_LINES_ELAPSED 312`: an event, with what the
    /// counters it resets had.
    pub(super) fn event_told(&self, event: BoardEvent) -> String {
        match self.counters.told_at(event).as_str() {
            "" => event.name().to_owned(),
            told => format!("{}: {told}", event.name()),
        }
    }

    pub(super) fn stop(&mut self, motherboard: &Motherboard, info: StopInfo) {
        self.paused = true;
        self.monitor_note_stop(motherboard, &info);
        if matches!(stop_reason(info.kind), StopReason::Breakpoint | StopReason::Raster) {
            self.mark_stop(motherboard);
        }
        self.cancel_run_targets();
        self.last_stop = Some(motherboard.pc());
        let event = StopEvent {
            registers: registers_event(motherboard),
            reason: stop_reason(info.kind),
            kind: info.kind.to_owned(),
            cmd_seq: self.cmd_seq,
            ticks: (motherboard.t_state_counter().value() / T_STATES_PER_NOP) as u64,
            beam: self.beam.map(|beam| beam.event_beam()),
            index: info.index,
            name: info.name,
            hits: info.hits,
            access: info.access,
            counters: self.counters_map(),
        };
        self.events.publish("z80_bp", &event);
    }

    /// At the start of a BASIC statement: stop on a line breakpoint, at the
    /// end of a step, at a run-to target.
    fn basic_statement(&mut self, motherboard: &Motherboard) {
        let state = basic_program::state(motherboard);
        let Some(line) = state.line else {
            return; // direct mode
        };
        let reason = match self.basic_target {
            Some(BasicTarget::Statement) => Some(BasicStopReason::Step),
            Some(BasicTarget::LineAfter(from)) if from != Some(line) || state.first_statement => {
                Some(BasicStopReason::Step)
            }
            Some(BasicTarget::Line(target)) if target == line && state.first_statement => {
                Some(BasicStopReason::RunTo)
            }
            Some(BasicTarget::Address(target)) if target == state.stmt_addr => {
                Some(BasicStopReason::RunTo)
            }
            Some(BasicTarget::Pause) => Some(BasicStopReason::Pause),
            Some(BasicTarget::Over(depth))
                if bemu_basic::basic_info::gosub_depth(motherboard) <= depth =>
            {
                Some(BasicStopReason::Step)
            }
            Some(BasicTarget::Out(depth))
                if bemu_basic::basic_info::gosub_depth(motherboard) < depth =>
            {
                Some(BasicStopReason::Step)
            }
            _ if (state.first_statement && self.basic_breakpoints.contains(&line))
                || self.basic_statement_breakpoints.contains(&state.stmt_addr) =>
            {
                Some(BasicStopReason::Breakpoint)
            }
            _ => None,
        };
        if let Some(reason) = reason {
            if matches!(reason, BasicStopReason::Breakpoint) {
                self.mark_stop(motherboard);
            }
            self.basic_target = None;
            self.paused = true;
            self.cancel_run_targets();
            self.last_stop = Some(motherboard.pc());
            self.basic_stop_pc = Some(motherboard.pc());
            let event = BasicStopEvent {
                line,
                addr: hex16(state.stmt_addr),
                reason,
                counters: self.counters_map(),
            };
            self.events.publish("basic_bp", &event);
        }
    }
}

/// What a stop event says beyond the machine's state.
pub(super) struct StopInfo {
    /// See [`StopEvent::kind`].
    pub(super) kind: &'static str,
    pub(super) index: Option<u64>,
    name: Option<String>,
    hits: Option<u64>,
    pub(super) access: Option<EventAccess>,
}

impl StopInfo {
    pub(super) fn of(kind: &'static str) -> Self {
        StopInfo {
            kind,
            index: None,
            name: None,
            hits: None,
            access: None,
        }
    }
}

/// What a `z80_bp` event's `kind` means, in one word: `breakpoint` (an
/// execution, memory or I/O breakpoint), `raster`, `step`, `step_over`
/// (its run to the instruction after), `step_out`, `run_to`, `run_to_beam`; `bad_vsync` and
/// `bad_hsync` (a sync not 312 lines / 64 NOPs after the previous one) and `interrupt` (one
/// taken: the handler's first instruction) are breakpoints.
pub(super) fn stop_reason(kind: &str) -> StopReason {
    match kind {
        "raster" => StopReason::Raster,
        // the API's reasons are cpclib's: a step back is a step
        "step" | "step_back" => StopReason::Step,
        "step_out" => StopReason::StepOut,
        "run_to" => StopReason::RunTo,
        "run_to_beam" => StopReason::RunToBeam,
        _ => StopReason::Breakpoint,
    }
}

/// The registers part of the `frame`/`z80_bp`/`watch` events.
pub(super) fn registers_event(motherboard: &Motherboard) -> EventRegisters {
    let cpu = motherboard.cpu();
    let r8 = |reg: Reg8| cpu.reg8(reg).get();
    let r16 = |reg: Reg16| hex16(cpu.reg16(reg).get());
    EventRegisters {
        pc: r16(Reg16::Pc),
        sp: r16(Reg16::Sp),
        a: r8(Reg8::A),
        f: r8(Reg8::F),
        b: r8(Reg8::B),
        c: r8(Reg8::C),
        d: r8(Reg8::D),
        e: r8(Reg8::E),
        h: r8(Reg8::H),
        l: r8(Reg8::L),
        ix: r16(Reg16::Ix),
        iy: r16(Reg16::Iy),
    }
}
