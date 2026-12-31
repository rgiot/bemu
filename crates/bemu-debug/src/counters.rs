//! The debugger's counters and variables. A counter goes up by one at each of what it counts
//! (its [`Trigger`]), goes back to 0 at another trigger if it has one, and may then leave what it
//! had in a variable. What a counter does is the same for those a user defines and for the
//! system's ([`SYSTEM_COUNTERS`]).
//!
//! The board's tick says what happened and when ([`Motherboard::watch_events`]); the bank takes it
//! after each instruction, in its order, before any breakpoint is looked at
//! ([`CounterBank::instruction`]).

use std::collections::VecDeque;
use std::sync::Arc;

use bemu_base::symbols::SymbolTable;
use bemu_core::motherboard::{BoardEvent, BoardEvents, Motherboard};

use crate::condition::{label_address, Condition, ConditionContext, Constant, Nowhere};

const T_STATES_PER_NOP: usize = 4;

/// What makes a counter go up, or go back to 0.
#[derive(Debug, Clone, PartialEq)]
pub enum Trigger {
    /// The Z80 ran a NOP's time, a microsecond.
    Nop,
    Event(BoardEvent),
    /// The variable is written (with this value, if one is given).
    Variable(VariableId, Option<i64>),
    /// The expression, a breakpoint's condition, holds when an instruction is over and did not
    /// before it (`PC = &4000`: the routine there is called).
    Expression(Condition),
}

/// A counter: it stays the same for a name, deleted then defined again included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CounterId(u16);

/// A variable, as [`CounterId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VariableId(u16);

/// The NOPs run since the CRTC's last VSYNC.
pub const VSYNC_NOPS_ELAPSED: CounterId = CounterId(0);
/// The lines the beam started since the CRTC's last VSYNC.
pub const VSYNC_LINES_ELAPSED: CounterId = CounterId(1);
/// What they had when the last VSYNC reset them.
pub const VSYNC_NOPS_LAST: VariableId = VariableId(0);
pub const VSYNC_LINES_LAST: VariableId = VariableId(1);
/// The counters every machine has: defined as a user would, and not to be deleted.
pub const SYSTEM_COUNTERS: [(CounterId, &str); 2] = [
    (VSYNC_NOPS_ELAPSED, "VSYNC_NOPS_ELAPSED"),
    (VSYNC_LINES_ELAPSED, "VSYNC_LINES_ELAPSED"),
];
pub const SYSTEM_VARIABLES: [(VariableId, &str); 2] = [
    (VSYNC_NOPS_LAST, "VSYNC_NOPS_LAST"),
    (VSYNC_LINES_LAST, "VSYNC_LINES_LAST"),
];

/// What a counter counts, when it goes back to 0 and where it leaves what it had.
#[derive(Debug, Clone, PartialEq)]
pub struct CounterDefinition {
    pub counts: Trigger,
    pub reset: Option<Trigger>,
    pub backup: Option<VariableId>,
}

impl CounterDefinition {
    fn triggers(&self) -> impl Iterator<Item = &Trigger> {
        std::iter::once(&self.counts).chain(&self.reset)
    }
}

impl Default for CounterDefinition {
    /// The NOPs, reset by hand.
    fn default() -> Self {
        Self {
            counts: Trigger::Nop,
            reset: None,
            backup: None,
        }
    }
}

/// The times a counter ran, each from a start to the stop after it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Laps {
    pub count: u64,
    pub last: u64,
    pub least: u64,
    pub most: u64,
    pub total: u64,
}

impl Laps {
    fn add(&mut self, value: u64) {
        self.least = if self.count == 0 {
            value
        } else {
            self.least.min(value)
        };
        self.most = self.most.max(value);
        (self.last, self.count, self.total) = (value, self.count + 1, self.total + value);
    }

    /// Their mean, 0 without any.
    pub fn mean(&self) -> f64 {
        self.total as f64 / self.count.max(1) as f64
    }
}

/// What a counter had at its resets, the last ones: more than a minute of frames.
const RESETS_KEPT: usize = 4096;

#[derive(Debug, Clone)]
struct Counter {
    definition: CounterDefinition,
    /// Asked to run.
    running: bool,
    /// Needed by something else (a condition that reads it): it runs though not asked to.
    needed: bool,
    value: u64,
    /// Its trigger reset it since it runs: at the next one its count is a whole one.
    whole: bool,
    started_at: u64,
    laps: Laps,
    /// What it had each time its trigger reset it, the oldest first.
    resets: VecDeque<u64>,
    counts_if: Seen,
    reset_if: Seen,
}

/// What an expression said when it was last looked at.
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    /// `None`: not looked at since the counter runs.
    held: Option<bool>,
    /// It did not hold the time before.
    began: bool,
}

impl Seen {
    fn see(&mut self, holds: bool) {
        self.began = holds && self.held == Some(false);
        self.held = Some(holds);
    }
}

impl Counter {
    fn new(definition: CounterDefinition, running: bool) -> Self {
        Self {
            definition,
            running,
            needed: false,
            value: 0,
            whole: false,
            started_at: 0,
            laps: Laps::default(),
            resets: VecDeque::new(),
            counts_if: Seen::default(),
            reset_if: Seen::default(),
        }
    }

    fn runs(&self) -> bool {
        self.running || self.needed
    }

    fn back_to_0(&mut self) {
        (self.value, self.started_at) = (0, 0);
    }
}

/// An interrupt taken while expressions held: if they still do once its handler returns, they do
/// not begin to (an LDIR interrupted where a routine starts is not another call).
#[derive(Debug, Clone)]
struct Interrupted {
    /// The stack once the handler has returned.
    sp: u16,
    /// Of each counter: the expression it counts, the one that resets it.
    held: Vec<(bool, bool)>,
}

/// The interrupts in an interrupt that are followed.
const INTERRUPTED_KEPT: usize = 8;

/// `t_state`, the microsecond it is in counted whole: an instruction may end before its own does.
fn micro(t_state: usize) -> usize {
    t_state.next_multiple_of(T_STATES_PER_NOP)
}

#[derive(Debug, Clone)]
struct Named<T> {
    name: String,
    held: Option<T>,
}

/// See the module.
#[derive(Debug, Clone)]
pub struct CounterBank {
    counters: Vec<Named<Counter>>,
    /// A variable has no value until it is written.
    variables: Vec<Named<Option<i64>>>,
    /// The events a counter that runs waits for.
    wanted: BoardEvents,
    /// A counter that runs waits for an expression.
    expressions: bool,
    interrupted: Vec<Interrupted>,
    /// The T-state the NOPs are counted up to.
    at: usize,
    /// The labels the expressions may name.
    labels: Arc<SymbolTable>,
}

impl Default for CounterBank {
    fn default() -> Self {
        let mut bank = Self {
            counters: Vec::new(),
            variables: Vec::new(),
            wanted: BoardEvents::default(),
            expressions: false,
            interrupted: Vec::new(),
            at: 0,
            labels: Default::default(),
        };
        let counted = [Trigger::Nop, Trigger::Event(BoardEvent::Line)];
        for (((_, name), (_, backup)), counts) in SYSTEM_COUNTERS
            .into_iter()
            .zip(SYSTEM_VARIABLES)
            .zip(counted)
        {
            let definition = CounterDefinition {
                counts,
                reset: Some(Trigger::Event(BoardEvent::Vsync)),
                backup: Some(bank.variable_of(backup)),
            };
            bank.define(name, definition, false)
                .expect("the system's are sound");
        }
        bank
    }
}

impl CounterBank {
    /// The counter `name` (its case aside), if it is defined.
    pub fn counter(&self, name: &str) -> Option<CounterId> {
        let at = self
            .counters
            .iter()
            .position(|c| c.held.is_some() && c.name.eq_ignore_ascii_case(name))?;
        Some(CounterId(at as u16))
    }

    pub fn variable(&self, name: &str) -> Option<VariableId> {
        let at = self
            .variables
            .iter()
            .position(|v| v.held.is_some() && v.name.eq_ignore_ascii_case(name))?;
        Some(VariableId(at as u16))
    }

    /// The variable `name`, made (with no value) if there is none.
    pub fn variable_of(&mut self, name: &str) -> VariableId {
        let at = self
            .variables
            .iter()
            .position(|v| v.name.eq_ignore_ascii_case(name));
        let at = at.unwrap_or_else(|| {
            self.variables.push(Named {
                name: name.to_owned(),
                held: None,
            });
            self.variables.len() - 1
        });
        self.variables[at].held.get_or_insert(None);
        VariableId(at as u16)
    }

    /// Define the counter `name`, running or not. An error says what is wrong: it exists, or its
    /// definition cannot be.
    pub fn define(
        &mut self,
        name: &str,
        definition: CounterDefinition,
        running: bool,
    ) -> Result<CounterId, String> {
        if self.counter(name).is_some() {
            return Err(format!("counter \"{name}\" exists (reset or delete it)"));
        }
        if definition.reset == Some(Trigger::Nop) {
            return Err("a counter reset at each NOP is always 0".to_owned());
        }
        if self.counters.len().max(self.variables.len()) >= usize::from(u16::MAX) {
            return Err("too many counters".to_owned());
        }
        if self.feeds_itself(&definition) {
            return Err("this counter would be reset by the variable it writes".to_owned());
        }
        let counter = Counter::new(definition, running);
        let at = match self
            .counters
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
        {
            Some(at) => {
                self.counters[at] = Named {
                    name: name.to_owned(),
                    held: Some(counter),
                };
                at
            }
            None => {
                self.counters.push(Named {
                    name: name.to_owned(),
                    held: Some(counter),
                });
                self.counters.len() - 1
            }
        };
        self.look_for_what_is_wanted();
        Ok(CounterId(at as u16))
    }

    /// Whether writing the variable `definition` backs up into would, from counter to counter,
    /// write it again.
    fn feeds_itself(&self, definition: &CounterDefinition) -> bool {
        let written_by =
            |definition: &CounterDefinition| match (&definition.reset, definition.backup) {
                (Some(Trigger::Variable(from, _)), Some(to)) => Some((*from, to)),
                _ => None,
            };
        let Some((goal, first)) = written_by(definition) else {
            return false;
        };
        let links: Vec<_> = self
            .counters
            .iter()
            .flat_map(|c| &c.held)
            .filter_map(|c| written_by(&c.definition))
            .collect();
        let mut reached = vec![first];
        let mut at = 0;
        while let Some(&variable) = reached.get(at) {
            if variable == goal {
                return true;
            }
            for (_, to) in links.iter().filter(|(from, _)| *from == variable) {
                if !reached.contains(to) {
                    reached.push(*to);
                }
            }
            at += 1;
        }
        false
    }

    /// Forget a counter (the system's stay). Its variable keeps its value.
    pub fn delete(&mut self, id: CounterId) -> Result<(), String> {
        if is_system(id) {
            return Err(format!(
                "{} is the system's: stop it instead",
                self.name(id)
            ));
        }
        self.counters[usize::from(id.0)].held = None;
        self.look_for_what_is_wanted();
        Ok(())
    }

    /// Forget the user's counters, and stop the system's.
    pub fn delete_all(&mut self) {
        for (at, counter) in self.counters.iter_mut().enumerate() {
            if is_system(CounterId(at as u16)) {
                counter
                    .held
                    .iter_mut()
                    .for_each(|counter| counter.running = false);
            } else {
                counter.held = None;
            }
        }
        self.look_for_what_is_wanted();
    }

    fn get(&self, id: CounterId) -> Option<&Counter> {
        self.counters.get(usize::from(id.0))?.held.as_ref()
    }

    /// Change how a counter runs.
    fn change(&mut self, id: CounterId, change: impl FnOnce(&mut Counter)) {
        if let Some(counter) = self.counters[usize::from(id.0)].held.as_mut() {
            let ran = counter.runs();
            change(counter);
            if !ran && counter.runs() {
                counter.whole = false;
                (counter.counts_if, counter.reset_if) = Default::default();
            }
        }
        self.look_for_what_is_wanted();
    }

    pub fn start(&mut self, id: CounterId) {
        self.change(id, |counter| {
            counter.running = true;
            counter.started_at = counter.value;
        });
    }

    /// What it counted since it was started is a lap.
    pub fn stop(&mut self, id: CounterId) {
        self.change(id, |counter| {
            if std::mem::take(&mut counter.running) {
                counter.laps.add(counter.value - counter.started_at);
            }
        });
    }

    /// Back to 0, by hand or by a breakpoint: what it measured before is kept.
    pub fn reset(&mut self, id: CounterId) {
        self.change(id, |counter| {
            counter.back_to_0();
            counter.whole = false;
        });
    }

    /// Back to 0, with nothing known of what it measured.
    pub fn forget(&mut self, id: CounterId) {
        self.change(id, |counter| {
            let needed = counter.needed;
            *counter = Counter::new(counter.definition.clone(), counter.running);
            counter.needed = needed;
        });
    }

    /// Conditions read the `counters` and the `variables`, and breakpoints wait for the `events`: the
    /// system's counters these depend on run (those they read, those that write what they read,
    /// those reset there, for the breakpoint to tell their count). The user's only run when asked to.
    pub fn need(
        &mut self,
        counters: &[CounterId],
        variables: &[VariableId],
        events: &[BoardEvent],
    ) {
        let (mut counted, mut read) = (counters.to_vec(), variables.to_vec());
        // what the counters that run wait for is needed too
        for definition in self
            .counters
            .iter()
            .flat_map(|c| &c.held)
            .filter(|c| c.running)
            .map(|c| &c.definition)
        {
            for trigger in definition.triggers() {
                match trigger {
                    Trigger::Variable(id, _) => read.push(*id),
                    Trigger::Expression(expression) => {
                        counted.extend(expression.counters());
                        read.extend(expression.variables());
                    }
                    Trigger::Nop | Trigger::Event(_) => {}
                }
            }
        }
        for (id, _) in SYSTEM_COUNTERS {
            let CounterDefinition { reset, backup, .. } =
                self.definition(id).expect("never deleted");
            let needed = counted.contains(&id)
                || backup.is_some_and(|backup| read.contains(&backup))
                || events
                    .iter()
                    .any(|event| *reset == Some(Trigger::Event(*event)));
            if self.get(id).is_some_and(|counter| counter.needed != needed) {
                self.change(id, |counter| counter.needed = needed);
            }
        }
    }

    fn look_for_what_is_wanted(&mut self) {
        let (mut wanted, mut expressions) = (BoardEvents::default(), false);
        for counter in self
            .counters
            .iter()
            .flat_map(|c| &c.held)
            .filter(|c| c.runs())
        {
            for trigger in counter.definition.triggers() {
                match trigger {
                    Trigger::Event(event) => wanted.add(*event),
                    Trigger::Expression(_) => expressions = true,
                    Trigger::Nop | Trigger::Variable(..) => {}
                }
            }
        }
        (self.wanted, self.expressions) = (wanted, expressions);
        // (they may be of other counters now)
        self.interrupted.clear();
    }

    // ------------------------------------------------------------ read

    pub fn name(&self, id: CounterId) -> &str {
        &self.counters[usize::from(id.0)].name
    }

    pub fn variable_name(&self, id: VariableId) -> &str {
        &self.variables[usize::from(id.0)].name
    }

    /// What it counted (`None`: it was deleted).
    #[inline]
    pub fn value(&self, id: CounterId) -> Option<u64> {
        self.get(id).map(|counter| counter.value)
    }

    /// `None`: nothing was written in it yet.
    #[inline]
    pub fn variable_value(&self, id: VariableId) -> Option<i64> {
        self.variables.get(usize::from(id.0))?.held.flatten()
    }

    /// The counters shown where nothing chooses: the user's, and those of the system that run.
    pub fn listed(&self) -> impl Iterator<Item = CounterId> + '_ {
        self.counters()
            .into_iter()
            .filter(|id| !is_system(*id) || self.is_running(*id))
    }

    /// What the counters an `event` resets had at their last reset: `VSYNC_LINES_ELAPSED 312`.
    pub fn told_at(&self, event: BoardEvent) -> String {
        let reset = self.counters().into_iter().filter(|id| {
            self.get(*id)
                .is_some_and(|c| c.runs() && c.definition.reset == Some(Trigger::Event(event)))
        });
        let told = reset.filter_map(|id| {
            Some(format!(
                "{} {}",
                self.name(id),
                self.resets(id).next_back()?
            ))
        });
        told.collect::<Vec<_>>().join(", ")
    }

    /// The last `count` counts at its resets, those alike in a row told once: `60 x 312`.
    pub fn runs_of_resets(&self, id: CounterId, count: usize) -> Vec<(usize, u64)> {
        let resets = self.resets(id);
        let skipped = resets.len().saturating_sub(count);
        let mut runs: Vec<(usize, u64)> = Vec::new();
        for value in resets.skip(skipped) {
            match runs.last_mut() {
                Some((times, last)) if *last == value => *times += 1,
                _ => runs.push((1, value)),
            }
        }
        runs
    }

    /// Whether it counts: it was asked to, or something reads it.
    pub fn is_running(&self, id: CounterId) -> bool {
        self.get(id).is_some_and(Counter::runs)
    }

    /// Whether it was asked to count (what reads it aside).
    pub fn is_asked(&self, id: CounterId) -> bool {
        self.get(id).is_some_and(|counter| counter.running)
    }

    /// The labels the expressions may name.
    pub fn labels(&self) -> &SymbolTable {
        &self.labels
    }

    /// The expressions name these labels from now on: those of the counters follow them.
    pub fn set_labels(&mut self, labels: Arc<SymbolTable>) {
        self.labels = labels;
        for counter in self.counters.iter_mut().flat_map(|c| &mut c.held) {
            let definition = &mut counter.definition;
            for trigger in [Some(&mut definition.counts), definition.reset.as_mut()] {
                if let Some(Trigger::Expression(expression)) = trigger {
                    expression.relabel(&self.labels);
                }
            }
        }
    }

    pub fn definition(&self, id: CounterId) -> Option<&CounterDefinition> {
        self.get(id).map(|counter| &counter.definition)
    }

    pub fn laps(&self, id: CounterId) -> Laps {
        self.get(id).map(|counter| counter.laps).unwrap_or_default()
    }

    /// What it had each time its trigger reset it, the oldest first, from the first whole count on.
    pub fn resets(
        &self,
        id: CounterId,
    ) -> impl DoubleEndedIterator<Item = u64> + ExactSizeIterator + '_ {
        static NONE: VecDeque<u64> = VecDeque::new();
        self.get(id)
            .map_or(&NONE, |counter| &counter.resets)
            .iter()
            .copied()
    }

    /// The counters, by name; the system's last.
    pub fn counters(&self) -> Vec<CounterId> {
        let mut ids: Vec<_> = (0..self.counters.len() as u16)
            .map(CounterId)
            .filter(|id| self.get(*id).is_some())
            .collect();
        ids.sort_by_key(|id| (is_system(*id), self.name(*id).to_owned()));
        ids
    }

    pub fn variables(&self) -> Vec<VariableId> {
        let mut ids: Vec<_> = (0..self.variables.len() as u16).map(VariableId).collect();
        ids.sort_by_key(|id| self.variable_name(*id).to_owned());
        ids
    }

    /// `line`, `NAME=3`, `if PC = &4000`: a trigger as it is written.
    pub fn told(&self, trigger: &Trigger) -> String {
        match trigger {
            Trigger::Nop => "nop".to_owned(),
            Trigger::Event(event) => event.name().to_owned(),
            Trigger::Variable(id, None) => self.variable_name(*id).to_owned(),
            Trigger::Variable(id, Some(value)) => format!("{}={value}", self.variable_name(*id)),
            Trigger::Expression(expression) => format!("if {}", expression.source()),
        }
    }

    // ------------------------------------------------------------ what happens

    /// The events the counters that run wait for.
    pub fn wanted(&self) -> BoardEvents {
        self.wanted
    }

    /// Whether a counter runs.
    pub fn runs(&self) -> bool {
        self.counters
            .iter()
            .flat_map(|c| &c.held)
            .any(Counter::runs)
    }

    /// An instruction was run, with these `events` on its way: what happened is counted.
    pub fn instruction(&mut self, events: &[(BoardEvent, usize)], motherboard: &Motherboard) {
        for (event, at) in events {
            self.time_is(*at);
            self.event(*event);
        }
        self.time_is(motherboard.t_state_counter().value());
    }

    /// Whether a counter that runs waits for an expression: [`Self::look_at_expressions`] is to
    /// be called after each instruction.
    #[inline]
    pub fn waits_for_expressions(&self) -> bool {
        self.expressions
    }

    /// An interrupt was just taken, whose handler will leave the stack at `sp`. To call before
    /// [`Self::look_at_expressions`].
    pub fn interrupt_taken(&mut self, sp: u16) {
        let held = |seen: Seen| seen.held == Some(true);
        let held: Vec<_> = self
            .counters
            .iter()
            .map(|c| match &c.held {
                Some(c) => (held(c.counts_if), held(c.reset_if)),
                None => (false, false),
            })
            .collect();
        if held.iter().any(|(counts, reset)| *counts || *reset) {
            if self.interrupted.len() == INTERRUPTED_KEPT {
                self.interrupted.remove(0);
            }
            self.interrupted.push(Interrupted { sp, held });
        }
    }

    /// Back where an interrupt was taken: what held there still does.
    fn back_from_interrupt(&mut self, machine: &impl ConditionContext) {
        let sp = machine.constant(Constant::Sp);
        let is_it = |i: &Interrupted| sp == Some(i.sp.into());
        let Some(at) = self.interrupted.iter().rposition(is_it) else {
            return;
        };
        let interrupted = self.interrupted.swap_remove(at);
        self.interrupted.truncate(at);
        for (counter, (counts, reset)) in self.counters.iter_mut().zip(interrupted.held) {
            if let Some(counter) = &mut counter.held {
                for (seen, held) in [
                    (&mut counter.counts_if, counts),
                    (&mut counter.reset_if, reset),
                ] {
                    if held {
                        seen.held = Some(true);
                    }
                }
            }
        }
    }

    /// The machine is as `machine` says, an instruction being over and what happened in it
    /// counted: the counters whose expression begins to hold go up, then those reset so are. All the
    /// expressions are looked at first: none sees what another one just did.
    pub fn look_at_expressions(&mut self, machine: &impl ConditionContext) {
        if !self.interrupted.is_empty() {
            self.back_from_interrupt(machine);
        }
        self.see_expressions(machine, false);
        for counter in self.counters.iter_mut().flat_map(|c| &mut c.held) {
            if std::mem::take(&mut counter.counts_if.began) {
                counter.value += 1;
            }
        }
        for at in 0..self.counters.len() {
            let began = |c: &mut Counter| std::mem::take(&mut c.reset_if.began);
            if self.counters[at].held.as_mut().is_some_and(began) {
                self.reset_by_trigger(at);
            }
        }
    }

    /// Counters may have been started: what their expressions say already is not something that
    /// happens.
    pub fn look_at_new_expressions(&mut self, machine: &impl ConditionContext) {
        if self.expressions {
            self.see_expressions(machine, true);
        }
    }

    fn see_expressions(&mut self, machine: &impl ConditionContext, new_only: bool) {
        for at in 0..self.counters.len() {
            let Some(counter) = self.counters[at].held.as_ref().filter(|c| c.runs()) else {
                continue;
            };
            let context = WithBank {
                bank: self,
                machine,
            };
            let look = |trigger: Option<&Trigger>, seen: Seen| match trigger {
                Some(Trigger::Expression(expression)) if !new_only || seen.held.is_none() => {
                    Some(expression.holds(&context))
                }
                _ => None,
            };
            let counts = look(Some(&counter.definition.counts), counter.counts_if);
            let reset = look(counter.definition.reset.as_ref(), counter.reset_if);
            if let Some(counter) = &mut self.counters[at].held {
                counts
                    .into_iter()
                    .for_each(|holds| counter.counts_if.see(holds));
                reset
                    .into_iter()
                    .for_each(|holds| counter.reset_if.see(holds));
            }
        }
    }

    /// The machine is at another time, with nothing run (a step back, a run nobody followed).
    pub fn time_moved(&mut self, motherboard: &Motherboard) {
        self.at = micro(motherboard.t_state_counter().value());
        for counter in self.counters.iter_mut().flat_map(|c| &mut c.held) {
            (counter.counts_if, counter.reset_if) = Default::default();
        }
        self.interrupted.clear();
    }

    /// The machine ran up to the T-state `now`.
    fn time_is(&mut self, now: usize) {
        let now = micro(now);
        // (a machine built or reset counts them again from 0)
        let nops = (now.checked_sub(self.at).unwrap_or(now) / T_STATES_PER_NOP) as u64;
        self.at = now;
        for counter in self.counters.iter_mut().flat_map(|c| &mut c.held) {
            if counter.definition.counts == Trigger::Nop && counter.runs() {
                counter.value += nops;
            }
        }
    }

    /// Write a variable: the counters it is a trigger of see it.
    pub fn write(&mut self, id: VariableId, value: i64) {
        self.variables[usize::from(id.0)].held = Some(Some(value));
        self.fire(&|trigger| matches!(trigger, Trigger::Variable(of, only) if *of == id && only.is_none_or(|only| only == value)));
    }

    fn event(&mut self, event: BoardEvent) {
        self.fire(&|trigger| *trigger == Trigger::Event(event));
    }

    /// The counters that wait for this go up, then those it resets are. (One variable's write may
    /// cause another's, never its own: see [`Self::feeds_itself`].)
    fn fire(&mut self, is_it: &dyn Fn(&Trigger) -> bool) {
        for counter in self.counters.iter_mut().flat_map(|c| &mut c.held) {
            if counter.runs() && is_it(&counter.definition.counts) {
                counter.value += 1;
            }
        }
        for at in 0..self.counters.len() {
            let is_reset = |c: &Counter| c.runs() && c.definition.reset.as_ref().is_some_and(is_it);
            if self.counters[at].held.as_ref().is_some_and(is_reset) {
                self.reset_by_trigger(at);
            }
        }
    }

    /// What resets the counter `at` happened.
    fn reset_by_trigger(&mut self, at: usize) {
        let Some(counter) = &mut self.counters[at].held else {
            return;
        };
        let had = counter.value;
        counter.back_to_0();
        // (it was started in the middle: not a whole count)
        if !std::mem::replace(&mut counter.whole, true) {
            return;
        }
        if counter.resets.len() == RESETS_KEPT {
            counter.resets.pop_front();
        }
        counter.resets.push_back(had);
        if let Some(backup) = counter.definition.backup {
            self.write(backup, had as i64);
        }
    }

    // ------------------------------------------------------------ as it is written

    /// Define a counter as `text` says: a name, then in any order `on` a trigger (`nop` without
    /// it), `reset` a trigger, `backup` (or `keep`) a variable. A trigger is `nop`, `line`, `frame`, `vsync`,
    /// `hsync`, `sync`, `interrupt`, or a variable (`LENGTH`: each time it is written, `LENGTH=312`: with
    /// this value), or `if` an expression ([`Condition`]'s language, up to the next of these words): each
    /// time it begins to hold. `if` may be left out where nothing else can be meant
    /// (`PC = &4000`).
    pub fn define_as(&mut self, text: &str) -> Result<CounterId, String> {
        // (with an error, nothing is left of it)
        let mut bank = self.clone();
        let id = bank.read_definition(text)?;
        *self = bank;
        Ok(id)
    }

    fn read_definition(&mut self, text: &str) -> Result<CounterId, String> {
        let mut words = text.split_whitespace().peekable();
        let name = words.next().ok_or("a counter needs a name")?;
        check_name(name)?;
        if self.variable(name).is_some() {
            return Err(format!("{name} is a variable: another name"));
        }
        // (known from here on: its own expressions may read it)
        let id = self.define(name, CounterDefinition::default(), false)?;
        let (mut on, mut reset, mut backup) = (None, None, None);
        while let Some(word) = words.next() {
            let place = match word.to_ascii_lowercase().as_str() {
                "on" => &mut on,
                "reset" => &mut reset,
                "backup" | "keep" => &mut backup,
                _ => return Err(format!("{word}: on, reset or backup")),
            };
            let mut value = String::new();
            while let Some(part) = words.next_if(|word| !is_among(word, &PLACES)) {
                value.push_str(if value.is_empty() { "" } else { " " });
                value.push_str(part);
            }
            if value.is_empty() {
                return Err(format!("{word}: what?"));
            }
            if place.replace(value).is_some() {
                return Err(format!("{word} is said twice"));
            }
        }
        let mut definition = CounterDefinition::default();
        if let Some(on) = on {
            definition.counts = self.trigger(&on)?;
        }
        definition.reset = reset.map(|reset| self.trigger(&reset)).transpose()?;
        if let Some(name) = backup {
            definition.backup = Some(self.variable_called(&name)?);
        }
        self.counters[usize::from(id.0)].held = None;
        self.define(name, definition, true)
    }

    /// The variable `name`, made if there is none.
    fn variable_called(&mut self, name: &str) -> Result<VariableId, String> {
        check_name(name)?;
        if BoardEvent::named(name).is_some() || name.eq_ignore_ascii_case("nop") {
            return Err(format!(
                "{name} is what a counter counts: another name for a variable"
            ));
        }
        if self.counter(name).is_some() {
            return Err(format!("{name} is a counter, not a variable"));
        }
        Ok(self.variable_of(name))
    }

    /// Write the variable `name`, made if there is none.
    pub fn set(&mut self, name: &str, value: i64) -> Result<VariableId, String> {
        let id = self.variable_called(name)?;
        self.write(id, value);
        Ok(id)
    }

    fn trigger(&mut self, text: &str) -> Result<Trigger, String> {
        let after_if = text
            .get(..2)
            .filter(|word| word.eq_ignore_ascii_case("if"))
            .map(|_| &text[2..])
            .filter(|left| !left.starts_with(is_name_char));
        if let Some(expression) = after_if {
            return self.expression(expression);
        }
        if let Some(event) = BoardEvent::named(text) {
            return Ok(Trigger::Event(event));
        }
        if text.eq_ignore_ascii_case("nop") {
            return Ok(Trigger::Nop);
        }
        // (a variable of that name would never be written: better said than waited for)
        let written = text.split('=').next().unwrap_or(text).trim();
        if !crate::condition::is_taken(written)
            && self.variable(written).is_none()
            && self.counter(written).is_none()
            && label_address(written, &self.labels).is_some()
            && text
                .split_once('=')
                .is_none_or(|(_, value)| bemu_base::numbers::parse(value.trim()).is_some())
        {
            return Err(format!(
                "{written} is a label, not a variable: PC = {written} is when it is run"
            ));
        }
        if text.chars().all(is_name_char) {
            return Ok(Trigger::Variable(self.variable_called(text)?, None));
        }
        // a variable written with a value, unless its name is of something else
        if let Some((name, value)) = text.split_once('=') {
            let (name, value) = (name.trim(), value.trim());
            let (sign, digits) = value
                .strip_prefix('-')
                .map_or((1, value), |digits| (-1, digits));
            // (no variable is made for what is an expression: `y = a + 1`)
            if let Some(number) = bemu_base::numbers::parse(digits) {
                if let Ok(id) = self.variable_called(name) {
                    return Ok(Trigger::Variable(id, Some(sign * i64::from(number))));
                }
            }
        }
        self.expression(text)
    }

    fn expression(&self, text: &str) -> Result<Trigger, String> {
        let expression = Condition::parse_with(text.trim(), self)?;
        // (0 here, always: better said than counted wrong)
        if expression.reads_access() {
            return Err(
                "ADDRESS, VALUE and OLDVALUE are only known by a memory or I/O breakpoint"
                    .to_owned(),
            );
        }
        Ok(Trigger::Expression(expression))
    }

    /// How the runs of the instruction at `address` are counted: on `PC = label`.
    pub fn counting(&self, address: u16) -> Counting {
        let is_it = |place: &String| {
            Condition::parse_with(place, self)
                .is_ok_and(|read| read.is_constant() && read.value(&Nowhere) == i64::from(address))
        };
        let place = self
            .labels
            .describe(address)
            // (a label a register or a counter has the name of: `.a`)
            .and_then(|label| [label.clone(), format!(".{label}")].into_iter().find(is_it))
            .unwrap_or_else(|| format!("0x{address:04X}"));
        let expression = format!("PC = {place}");
        let counter = self.counters().into_iter().find(|id| {
            let counts = self.definition(*id).map(|definition| &definition.counts);
            matches!(counts, Some(Trigger::Expression(counted)) if counted.source() == expression)
        });
        let mut name = place.replace(|c: char| !is_name_char(c), "_");
        name = format!("{}_runs", name.trim_matches('_'));
        if name.starts_with(|c: char| c.is_ascii_digit()) {
            name.insert_str(0, "at_");
        }
        let taken = |name: &str| {
            check_name(name).is_err()
                || self.counter(name).is_some()
                || self.variable(name).is_some()
                || label_address(name, &self.labels).is_some()
        };
        let mut free = name.clone();
        let mut number = 2;
        while taken(&free) {
            free = format!("{name}_{number}");
            number += 1;
        }
        Counting {
            definition: format!("{free} on if {expression}"),
            place,
            counter,
        }
    }

    /// What [`Self::define_as`] would read: `lines on line reset vsync backup LENGTH`.
    pub fn defined_as(&self, id: CounterId) -> String {
        let mut text = self.name(id).to_owned();
        if let Some(definition) = self.definition(id) {
            text.push_str(&format!(" on {}", self.told(&definition.counts)));
            if let Some(reset) = &definition.reset {
                text.push_str(&format!(" reset {}", self.told(reset)));
            }
            if let Some(backup) = definition.backup {
                text.push_str(&format!(" backup {}", self.variable_name(backup)));
            }
        }
        text
    }
}

/// A counter of the runs of the instruction at an address ([`CounterBank::counting`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counting {
    /// The address as an expression writes it: a label, a label and an offset, a number.
    pub place: String,
    /// The one there is already.
    pub counter: Option<CounterId>,
    /// What defines another one ([`CounterBank::define_as`]), under a name nothing has.
    pub definition: String,
}

/// What an expression of a counter reads: the machine, and the bank it is in.
struct WithBank<'a, M> {
    bank: &'a CounterBank,
    machine: &'a M,
}

impl<M: ConditionContext> ConditionContext for WithBank<'_, M> {
    fn constant(&self, constant: Constant) -> Option<i64> {
        self.machine.constant(constant)
    }
    fn counter(&self, id: CounterId) -> Option<i64> {
        self.bank.value(id).map(|value| value as i64)
    }
    fn variable(&self, id: VariableId) -> Option<i64> {
        self.bank.variable_value(id)
    }
    fn peek(&self, address: u16) -> u8 {
        self.machine.peek(address)
    }
}

/// The words that begin a part of a definition ([`CounterBank::define_as`]).
const PLACES: [&str; 4] = ["on", "reset", "backup", "keep"];

fn is_among(word: &str, words: &[&str]) -> bool {
    words.iter().any(|other| word.eq_ignore_ascii_case(other))
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// A name a condition can read: letters, digits and `_`, and none of the machine's own values.
pub fn check_name(name: &str) -> Result<(), String> {
    let word = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(is_name_char);
    if !word {
        return Err(format!("{name}: a name is made of letters, digits and _"));
    }
    if is_among(name, &PLACES) || name.eq_ignore_ascii_case("if") {
        return Err(format!("{name} is a word of the definitions: another name"));
    }
    if crate::condition::is_taken(name) {
        return Err(format!("{name} is the machine's own: another name"));
    }
    Ok(())
}

/// Whether a counter is the system's.
pub fn is_system(id: CounterId) -> bool {
    SYSTEM_COUNTERS.iter().any(|(system, _)| *system == id)
}

#[cfg(test)]
mod test {
    use super::*;

    fn lines(bank: &mut CounterBank, lines: u64) {
        (0..lines).for_each(|_| bank.event(BoardEvent::Line));
    }

    /// A user's counter and the system's, of the same definition, have the same values.
    #[test]
    fn a_users_counter_is_as_the_systems() {
        let mut bank = CounterBank::default();
        let id = bank
            .define_as("lines on line reset vsync backup mine")
            .unwrap();
        let mine = bank.variable("MINE").unwrap();
        assert_eq!(bank.defined_as(id), "lines on line reset vsync backup mine");
        assert_eq!(
            bank.defined_as(VSYNC_LINES_ELAPSED),
            "VSYNC_LINES_ELAPSED on line reset vsync backup VSYNC_LINES_LAST"
        );
        assert!(!bank.is_running(VSYNC_LINES_ELAPSED));
        bank.start(VSYNC_LINES_ELAPSED);
        assert_eq!(bank.variable_value(mine), None);
        for (frame, length) in [5, 7, 3].into_iter().enumerate() {
            lines(&mut bank, length);
            assert_eq!(
                (bank.value(id), bank.value(VSYNC_LINES_ELAPSED)),
                (Some(length), Some(length))
            );
            bank.event(BoardEvent::Vsync);
            assert_eq!(bank.value(id), Some(0));
            // (the first count was begun in the middle)
            let last = (frame > 0).then_some(length as i64);
            assert_eq!(
                (
                    bank.variable_value(mine),
                    bank.variable_value(VSYNC_LINES_LAST)
                ),
                (last, last)
            );
        }
        assert_eq!(bank.resets(id).collect::<Vec<_>>(), [7, 3]);
        assert!(bank.delete(VSYNC_LINES_ELAPSED).is_err());
        bank.delete(id).unwrap();
        assert_eq!((bank.value(id), bank.variable_value(mine)), (None, Some(3)));
        // the same place under the same name
        assert_eq!(bank.define_as("Lines").unwrap(), id);
    }

    #[test]
    fn the_nops_are_those_of_the_t_states() {
        let mut bank = CounterBank::default();
        bank.time_is(100);
        let id = bank.define_as("nops reset line").unwrap();
        bank.time_is(140);
        assert_eq!(bank.value(id), Some(10));
        // (a microsecond begun is used)
        bank.time_is(141);
        assert_eq!(bank.value(id), Some(11));
        bank.time_is(200);
        bank.event(BoardEvent::Line);
        bank.time_is(240);
        bank.stop(id);
        bank.time_is(1000);
        assert_eq!(bank.value(id), Some(10));
        assert_eq!(
            bank.laps(id),
            Laps {
                count: 1,
                last: 10,
                least: 10,
                most: 10,
                total: 10
            }
        );
        bank.start(id);
        // the machine was reset: its T-states start again
        bank.time_is(8);
        assert_eq!(bank.value(id), Some(12));
    }

    #[test]
    fn a_variable_is_a_trigger() {
        let mut bank = CounterBank::default();
        bank.define_as("lines on line reset vsync backup length")
            .unwrap();
        // the frames of 4 lines since the last one of 9
        let id = bank
            .define_as("fours on length=4 reset length=9 backup long")
            .unwrap();
        let all = bank.define_as("all on LENGTH").unwrap();
        let mut frame = |length| {
            lines(&mut bank, length);
            bank.event(BoardEvent::Vsync);
            bank.value(id).unwrap()
        };
        assert_eq!(
            [4, 4, 5, 4, 9, 4, 4, 9].map(&mut frame),
            [0, 1, 1, 2, 0, 1, 2, 0]
        );
        let long = bank.variable("long").unwrap();
        assert_eq!(
            (bank.variable_value(long), bank.value(all)),
            (Some(2), Some(7))
        );
        // a loop from variable to variable is refused
        for wrong in [
            "loop on line reset long backup length",
            "self reset x backup x",
            "never on line reset nop",
        ] {
            assert!(bank.define_as(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn only_what_runs_is_waited_for() {
        let mut bank = CounterBank::default();
        assert!(bank.wanted().is_empty() && !bank.runs());
        let id = bank.define_as("nops").unwrap();
        assert!(
            bank.wanted().is_empty() && bank.runs(),
            "the T-states say them"
        );
        bank.stop(id);
        bank.need(&[VSYNC_NOPS_ELAPSED], &[], &[]);
        assert!(bank.wanted().has(BoardEvent::Vsync) && !bank.wanted().has(BoardEvent::Line));
        bank.need(&[], &[VSYNC_LINES_LAST], &[]);
        assert!(bank.wanted().has(BoardEvent::Line) && !bank.is_running(VSYNC_NOPS_ELAPSED));
        bank.need(&[], &[], &[BoardEvent::Vsync]);
        assert!(bank.is_running(VSYNC_LINES_ELAPSED) && bank.is_running(VSYNC_NOPS_ELAPSED));
        bank.need(&[id], &[], &[BoardEvent::Hsync]);
        assert!(
            bank.wanted().is_empty() && !bank.runs(),
            "the user's own stays stopped"
        );
        // a counter that waits for a variable of the system's
        let long = bank.define_as("long on VSYNC_LINES_LAST=314").unwrap();
        bank.need(&[], &[], &[]);
        assert!(bank.is_running(VSYNC_LINES_ELAPSED));
        bank.stop(long);
        bank.need(&[], &[], &[]);
        assert!(!bank.runs());
    }

    #[test]
    fn what_is_wrong_in_a_definition_is_told() {
        let mut bank = CounterBank::default();
        for wrong in [
            "",
            "a",
            "HL",
            "1st",
            "x backup x",
            "x backup VSYNC",
            "x on x",
            "x on",
            "x on line on frame",
            "x at line",
            "x on vsync=2",
            "x on y=z",
            "x on y=a+1",
            "x backup PC",
            "x reset not",
            "VSYNC_NOPS_ELAPSED",
            "x on my-line",
            "x on if",
            "x on if y",
            "x on if PC =",
            "x on if VALUE = 3",
            "x on (PC = 1",
            "reset on line",
            "x backup if",
        ] {
            assert!(bank.define_as(wrong).is_err(), "{wrong}");
        }
        assert!(bank.define_as("x on y=-3 keep z").is_ok());
        assert!(bank.define_as("X").is_err(), "defined already");
        assert!(bank.define_as("bad on made reset").is_err() && bank.variable("made").is_none());
        assert!(bank.set("X", 1).is_err() && bank.set("y", 1).is_ok());
        // a counter may have the name of an event
        assert!(bank.define_as("frame").is_ok());
    }

    /// A machine with only a PC and an A.
    struct Machine(i64, i64);

    impl ConditionContext for Machine {
        fn constant(&self, constant: Constant) -> Option<i64> {
            match constant {
                Constant::Pc => Some(self.0),
                Constant::A => Some(self.1),
                _ => None,
            }
        }
        fn peek(&self, _: u16) -> u8 {
            0
        }
    }

    #[test]
    fn an_expression_is_a_trigger_when_it_begins_to_hold() {
        let mut bank = CounterBank::default();
        let calls = bank
            .define_as("calls on PC = &4000 reset if A = 1 AND PC < &100 backup had")
            .unwrap();
        assert_eq!(
            bank.defined_as(calls),
            "calls on if PC = &4000 reset if A = 1 AND PC < &100 backup had"
        );
        let had = bank.variable("had").unwrap();
        assert!(bank.waits_for_expressions() && bank.wanted().is_empty() && bank.runs());
        // (there already when it starts: not a call)
        bank.look_at_new_expressions(&Machine(0x4000, 0));
        let mut at = |pc, a| {
            bank.look_at_expressions(&Machine(pc, a));
            (bank.value(calls).unwrap(), bank.variable_value(had))
        };
        assert_eq!(at(0x4000, 0), (0, None));
        assert_eq!(at(0x4001, 0), (0, None));
        assert_eq!(at(0x4000, 0), (1, None));
        // (an LDIR that starts the routine is there for long)
        assert_eq!(at(0x4000, 0), (1, None));
        // a count begun in the middle is not kept
        assert_eq!(at(0x0010, 1), (0, None));
        assert_eq!(at(0x4000, 1), (1, None));
        assert_eq!(at(0x0010, 0), (1, None));
        assert_eq!(at(0x4000, 0), (2, None));
        assert_eq!(at(0x0010, 1), (0, Some(2)));
        bank.stop(calls);
        assert!(!bank.waits_for_expressions());
    }

    #[test]
    fn the_runs_at_a_label_are_counted() {
        let mut labels = SymbolTable::default();
        for (name, address) in [("routine", 0x4000), ("a", 0x5000), ("main.loop", 0x6000)] {
            labels.insert(name, address);
        }
        let mut bank = CounterBank::default();
        bank.set_labels(Arc::new(labels));
        for (address, definition) in [
            (0x4000, "routine_runs on if PC = routine"),
            (0x4003, "routine_3_runs on if PC = routine+3"),
            (0x5000, "a_runs on if PC = .a"),
            (0x6000, "main_loop_runs on if PC = main.loop"),
            (0x9000, "at_0x9000_runs on if PC = 0x9000"),
        ] {
            let counting = bank.counting(address);
            assert_eq!(
                (&*counting.definition, counting.counter),
                (definition, None)
            );
            let id = bank.define_as(&counting.definition).unwrap();
            assert_eq!(bank.defined_as(id), definition);
            assert_eq!(bank.counting(address).counter, Some(id));
        }
        // the name is taken: another
        assert!(bank
            .counting(0x4000)
            .definition
            .starts_with("routine_runs_2 on"));
    }

    #[test]
    fn an_expression_reads_the_counters() {
        let mut bank = CounterBank::default();
        // one in three lines, by a counter that resets itself
        let three = bank.define_as("three on line reset three = 3").unwrap();
        let thirds = bank.define_as("thirds on if three = 2").unwrap();
        let limited = bank.define_as("limited on line reset if limited > limit");
        assert!(limited.is_err(), "limit is not known");
        bank.set("limit", 4).unwrap();
        bank.define_as("limited on line reset if limited > limit")
            .unwrap();
        bank.look_at_new_expressions(&Machine(0, 0));
        for _ in 0..9 {
            lines(&mut bank, 1);
            bank.look_at_expressions(&Machine(0, 0));
        }
        assert_eq!((bank.value(three), bank.value(thirds)), (Some(0), Some(3)));
        assert_eq!(bank.value(bank.counter("limited").unwrap()), Some(4));
        // the system's counter an expression reads runs
        bank.define_as("long on if VSYNC_NOPS_ELAPSED > 19968")
            .unwrap();
        bank.need(&[], &[], &[]);
        assert!(bank.is_running(VSYNC_NOPS_ELAPSED) && !bank.is_running(VSYNC_LINES_ELAPSED));
    }
}
