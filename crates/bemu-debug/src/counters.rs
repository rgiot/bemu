//! The debugger's counters and variables. A counter goes up by one at each of what it counts
//! (its [`Trigger`]), goes back to 0 at another trigger if it has one, and may then leave what it
//! had in a variable. What a counter does is the same for those a user defines and for the
//! system's ([`SYSTEM_COUNTERS`]).
//!
//! The board's tick says what happened and when ([`Motherboard::watch_events`]); the bank takes it
//! after each instruction, in its order, before any breakpoint is looked at
//! ([`CounterBank::instruction`]).

use std::collections::VecDeque;

use bemu_core::motherboard::{BoardEvent, BoardEvents, Motherboard};

const T_STATES_PER_NOP: usize = 4;

/// What makes a counter go up, or go back to 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The Z80 ran a NOP's time, a microsecond.
    Nop,
    Event(BoardEvent),
    /// The variable is written (with this value, if one is given).
    Variable(VariableId, Option<i64>),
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CounterDefinition {
    pub counts: Trigger,
    pub reset: Option<Trigger>,
    pub backup: Option<VariableId>,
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
        }
    }

    fn runs(&self) -> bool {
        self.running || self.needed
    }

    fn back_to_0(&mut self) {
        (self.value, self.started_at) = (0, 0);
    }
}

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
    /// The T-state the NOPs are counted up to.
    at: usize,
}

impl Default for CounterBank {
    fn default() -> Self {
        let mut bank = Self {
            counters: Vec::new(),
            variables: Vec::new(),
            wanted: BoardEvents::default(),
            at: 0,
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
        if self.feeds_itself(definition) {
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
    fn feeds_itself(&self, definition: CounterDefinition) -> bool {
        let written_by =
            |definition: &CounterDefinition| match (definition.reset, definition.backup) {
                (Some(Trigger::Variable(from, _)), Some(to)) => Some((from, to)),
                _ => None,
            };
        let Some((goal, first)) = written_by(&definition) else {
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
            *counter = Counter::new(counter.definition, counter.running);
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
        let mut read = variables.to_vec();
        // what the counters that run wait for is needed too
        for definition in self
            .counters
            .iter()
            .flat_map(|c| &c.held)
            .filter(|c| c.running)
            .map(|c| c.definition)
        {
            for trigger in [Some(definition.counts), definition.reset]
                .into_iter()
                .flatten()
            {
                if let Trigger::Variable(id, _) = trigger {
                    read.push(id);
                }
            }
        }
        for (id, _) in SYSTEM_COUNTERS {
            let CounterDefinition { reset, backup, .. } =
                self.definition(id).expect("never deleted");
            let needed = counters.contains(&id)
                || backup.is_some_and(|backup| read.contains(&backup))
                || events
                    .iter()
                    .any(|event| reset == Some(Trigger::Event(*event)));
            if self.get(id).is_some_and(|counter| counter.needed != needed) {
                self.change(id, |counter| counter.needed = needed);
            }
        }
    }

    fn look_for_what_is_wanted(&mut self) {
        let mut wanted = BoardEvents::default();
        for counter in self
            .counters
            .iter()
            .flat_map(|c| &c.held)
            .filter(|c| c.runs())
        {
            for trigger in [Some(counter.definition.counts), counter.definition.reset]
                .into_iter()
                .flatten()
            {
                if let Trigger::Event(event) = trigger {
                    wanted.add(event);
                }
            }
        }
        self.wanted = wanted;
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

    pub fn definition(&self, id: CounterId) -> Option<CounterDefinition> {
        self.get(id).map(|counter| counter.definition)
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

    /// `line`, `NAME = 3`: a trigger as it is written.
    pub fn told(&self, trigger: Trigger) -> String {
        match trigger {
            Trigger::Nop => "nop".to_owned(),
            Trigger::Event(event) => event.name().to_owned(),
            Trigger::Variable(id, None) => self.variable_name(id).to_owned(),
            Trigger::Variable(id, Some(value)) => format!("{}={value}", self.variable_name(id)),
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

    /// The machine is at another time, with nothing run (a step back, a run nobody followed).
    pub fn time_moved(&mut self, motherboard: &Motherboard) {
        self.at = micro(motherboard.t_state_counter().value());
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
        self.fire(&|trigger| matches!(trigger, Trigger::Variable(of, only) if of == id && only.is_none_or(|only| only == value)));
    }

    fn event(&mut self, event: BoardEvent) {
        self.fire(&|trigger| trigger == Trigger::Event(event));
    }

    /// The counters that wait for this go up, then those it resets are. (One variable's write may
    /// cause another's, never its own: see [`Self::feeds_itself`].)
    fn fire(&mut self, is_it: &dyn Fn(Trigger) -> bool) {
        for counter in self.counters.iter_mut().flat_map(|c| &mut c.held) {
            if counter.runs() && is_it(counter.definition.counts) {
                counter.value += 1;
            }
        }
        for at in 0..self.counters.len() {
            let Some(counter) = &mut self.counters[at].held else {
                continue;
            };
            if !counter.runs() || !counter.definition.reset.is_some_and(is_it) {
                continue;
            }
            let had = counter.value;
            counter.back_to_0();
            // (it was started in the middle: not a whole count)
            if !std::mem::replace(&mut counter.whole, true) {
                continue;
            }
            if counter.resets.len() == RESETS_KEPT {
                counter.resets.pop_front();
            }
            counter.resets.push_back(had);
            if let Some(backup) = counter.definition.backup {
                self.write(backup, had as i64);
            }
        }
    }

    // ------------------------------------------------------------ as it is written

    /// Define a counter as `text` says: a name, then in any order `on` a trigger (`nop` without
    /// it), `reset` a trigger, `backup` (or `keep`) a variable. A trigger is `nop`, `line`, `frame`, `vsync`,
    /// `hsync`, `sync`, `interrupt`, or a variable (`LENGTH`: each time it is written, `LENGTH=312`: with
    /// this value).
    pub fn define_as(&mut self, text: &str) -> Result<CounterId, String> {
        // (with an error, nothing is left of it)
        let mut bank = self.clone();
        let id = bank.read_definition(text)?;
        *self = bank;
        Ok(id)
    }

    fn read_definition(&mut self, text: &str) -> Result<CounterId, String> {
        let mut words = text.split_whitespace();
        let name = words.next().ok_or("a counter needs a name")?;
        check_name(name)?;
        if self.variable(name).is_some() {
            return Err(format!("{name} is a variable: another name"));
        }
        let mut definition = CounterDefinition::default();
        let (mut on, mut reset, mut backup) = (None, None, None);
        while let Some(word) = words.next() {
            let place = match word.to_ascii_lowercase().as_str() {
                "on" => &mut on,
                "reset" => &mut reset,
                "backup" | "keep" => &mut backup,
                _ => return Err(format!("{word}: on, reset or backup")),
            };
            let value = words.next().ok_or_else(|| format!("{word}: what?"))?;
            if place.replace(value).is_some() {
                return Err(format!("{word} is said twice"));
            }
        }
        if let Some(on) = on {
            definition.counts = self.trigger(on)?;
        }
        definition.reset = reset.map(|reset| self.trigger(reset)).transpose()?;
        if let Some(name) = backup {
            definition.backup = Some(self.variable_called(name)?);
        }
        if self.variable(name).is_some() {
            return Err(format!("{name}: a counter and a variable need a name each"));
        }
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
        let (name, value) = match text.split_once('=') {
            Some((name, value)) => {
                let (minus, digits) = value
                    .strip_prefix('-')
                    .map_or((false, value), |digits| (true, digits));
                let number = bemu_base::numbers::parse(digits)
                    .ok_or_else(|| format!("{value}: not a number"))?;
                (
                    name,
                    Some(if minus {
                        -i64::from(number)
                    } else {
                        i64::from(number)
                    }),
                )
            }
            None => (text, None),
        };
        match (BoardEvent::named(name), value) {
            (Some(event), None) => Ok(Trigger::Event(event)),
            (None, None) if name.eq_ignore_ascii_case("nop") => Ok(Trigger::Nop),
            (None, _) => Ok(Trigger::Variable(self.variable_called(name)?, value)),
            (Some(_), Some(_)) => Err(format!("{name} has no value")),
        }
    }

    /// What [`Self::define_as`] would read: `lines on line reset vsync backup LENGTH`.
    pub fn defined_as(&self, id: CounterId) -> String {
        let mut text = self.name(id).to_owned();
        if let Some(definition) = self.definition(id) {
            text.push_str(&format!(" on {}", self.told(definition.counts)));
            if let Some(reset) = definition.reset {
                text.push_str(&format!(" reset {}", self.told(reset)));
            }
            if let Some(backup) = definition.backup {
                text.push_str(&format!(" backup {}", self.variable_name(backup)));
            }
        }
        text
    }
}

/// A name a condition can read: letters, digits and `_`, and none of the machine's own values.
pub fn check_name(name: &str) -> Result<(), String> {
    let word = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !word {
        return Err(format!("{name}: a name is made of letters, digits and _"));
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
            "x backup PC",
            "x reset not",
            "VSYNC_NOPS_ELAPSED",
            "x on my-line",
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
}
