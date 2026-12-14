//! Going back in time.
//!
//! A [`Timeline`] keeps checkpoints of the machine: the state of its chips
//! ([`Motherboard::save_state`]), of its cards ([`Motherboard::device_states`]), and its RAM by
//! 16K banks. A bank is kept again only when it changed, as its difference with the bank before,
//! compressed: a demo writes 2 to 4 banks a frame, a BASIC program 1 or 2, so that a checkpoint
//! at every frame costs some 5 to 20 KB a second.
//!
//! Any T-state since the oldest checkpoint is reached by restoring the checkpoint before it and
//! running the machine on: the machine is deterministic. What the host changes (the keys, the
//! mouse, a poke, a breakpoint's edit) it changes while the machine stands still, and a
//! checkpoint is taken when the machine runs again ([`Timeline::record`]): no input is replayed,
//! each checkpoint holds the keyboard and the joystick port as they were.

use std::collections::VecDeque;

use bemu_core::motherboard::Motherboard;

/// A RAM bank: 16K.
pub const BANK: usize = 0x4000;
/// T-states of a raster line (64 µs).
pub const LINE_T_STATES: usize = 64 * 4;
/// T-states of a PAL frame (312 lines).
pub const FRAME_T_STATES: usize = 312 * LINE_T_STATES;
/// The memory a timeline keeps by default: some hours of a demo.
pub const DEFAULT_BUDGET: usize = 256 << 20;
/// A bank is kept whole once in this many versions (the others as differences): what a
/// restore decodes at most.
const KEY_EVERY: usize = 32;

/// The step a [`Timeline::step_back`] goes back by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grain {
    /// To the start of the instruction before.
    Instruction,
    /// A raster line (64 NOPs) back: the start of the instruction running then.
    Line,
    /// A frame (19968 NOPs) back.
    Frame,
}

impl Grain {
    /// T-states a step goes back by, the instruction aside.
    fn t_states(self) -> usize {
        match self {
            Self::Instruction => 1,
            Self::Line => LINE_T_STATES,
            Self::Frame => FRAME_T_STATES,
        }
    }
}

/// One version of a bank: whole (a key) or as its difference with the version before.
struct Version {
    /// The checkpoint that kept it.
    checkpoint: u64,
    key: bool,
    /// lz4.
    bytes: Vec<u8>,
}

/// The versions of a bank, the oldest first (a key: the first is always one).
struct BankHistory {
    versions: VecDeque<Version>,
    /// The bank as last kept.
    latest: Box<[u8; BANK]>,
}

fn xor_into(data: &mut [u8; BANK], other: &[u8]) {
    for (byte, other) in data.iter_mut().zip(other) {
        *byte ^= other;
    }
}

fn unpack(bytes: &[u8]) -> Vec<u8> {
    lz4_flex::decompress_size_prepended(bytes).expect("a bank the timeline packed")
}

impl BankHistory {
    fn new() -> Self {
        Self {
            versions: VecDeque::new(),
            latest: Box::new([0; BANK]),
        }
    }

    fn bytes(&self) -> usize {
        self.versions.iter().map(|version| version.bytes.len()).sum()
    }

    /// Keep `bank` at `checkpoint` if it changed: the bytes it took.
    fn store(&mut self, checkpoint: u64, bank: &[u8; BANK]) -> usize {
        if !self.versions.is_empty() && *bank == *self.latest {
            return 0;
        }
        let since_key = self.versions.iter().rev().take_while(|v| !v.key).count();
        let key = self.versions.is_empty() || since_key + 1 >= KEY_EVERY;
        let bytes = if key {
            lz4_flex::compress_prepend_size(bank)
        } else {
            let mut difference = *self.latest;
            xor_into(&mut difference, bank);
            lz4_flex::compress_prepend_size(&difference)
        };
        let size = bytes.len();
        self.versions.push_back(Version {
            checkpoint,
            key,
            bytes,
        });
        *self.latest = *bank;
        size
    }

    /// The bank as its version `index` holds it.
    fn decode(&self, index: usize) -> Box<[u8; BANK]> {
        let key = (0..=index)
            .rev()
            .find(|&i| self.versions[i].key)
            .expect("the oldest version is whole");
        let mut data = Box::new([0; BANK]);
        data.copy_from_slice(&unpack(&self.versions[key].bytes));
        for version in self.versions.range(key + 1..=index) {
            xor_into(&mut data, &unpack(&version.bytes));
        }
        data
    }

    /// The bank at `checkpoint`.
    fn at(&self, checkpoint: u64) -> Box<[u8; BANK]> {
        let after = self.versions.partition_point(|v| v.checkpoint <= checkpoint);
        self.decode(after.max(1) - 1)
    }

    /// Forget the versions kept after `checkpoint`: the bytes freed.
    fn truncate_after(&mut self, checkpoint: u64) -> usize {
        let keep = self.versions.partition_point(|v| v.checkpoint <= checkpoint);
        let freed = self.versions.range(keep..).map(|v| v.bytes.len()).sum();
        self.versions.truncate(keep);
        if keep > 0 {
            self.latest = self.decode(keep - 1);
        }
        freed
    }

    /// Forget what only the checkpoints before `checkpoint` need: the version in use at
    /// `checkpoint` becomes the oldest, whole. The bytes freed (it can be fewer than none: a
    /// difference made whole grows).
    fn forget_before(&mut self, checkpoint: u64) -> isize {
        let mut freed = 0;
        while self.versions.len() >= 2 && self.versions[1].checkpoint <= checkpoint {
            let data = self.decode(1);
            let old = self.versions.pop_front().expect("two versions");
            let next = self.versions.front_mut().expect("one left");
            freed += (old.bytes.len() + next.bytes.len()) as isize;
            next.key = true;
            next.bytes = lz4_flex::compress_prepend_size(&*data);
            freed -= next.bytes.len() as isize;
        }
        freed
    }
}

/// The machine at a T-state, its RAM aside (kept by the banks).
struct Checkpoint {
    id: u64,
    t_state: usize,
    state: Vec<u8>,
    devices: Vec<([u8; 4], Vec<u8>)>,
}

impl Checkpoint {
    fn bytes(&self) -> usize {
        self.state.len() + self.devices.iter().map(|(_, d)| d.len() + 4).sum::<usize>()
    }
}

/// The machine's past, from the oldest checkpoint kept to the newest.
pub struct Timeline {
    checkpoints: VecDeque<Checkpoint>,
    banks: Vec<BankHistory>,
    next_id: u64,
    /// The memory the timeline may take (it forgets its oldest checkpoints beyond).
    budget: usize,
    /// The memory it takes.
    bytes: usize,
    /// A seek starts this many T-states before its target, when kept: the picture of a
    /// replay with video is then whole (see [`Self::set_lead_in`]).
    lead_in: usize,
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new(DEFAULT_BUDGET)
    }
}

impl Timeline {
    pub fn new(budget: usize) -> Self {
        Self {
            checkpoints: VecDeque::new(),
            banks: Vec::new(),
            next_id: 0,
            budget,
            bytes: 0,
            lead_in: 0,
        }
    }

    /// Forget the past (another machine, other media: it cannot be run again).
    pub fn clear(&mut self) {
        self.checkpoints.clear();
        self.banks.clear();
        self.bytes = 0;
    }

    /// The checkpoints kept.
    pub fn len(&self) -> usize {
        self.checkpoints.len()
    }

    pub fn is_empty(&self) -> bool {
        self.checkpoints.is_empty()
    }

    /// The memory taken, about.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    pub fn set_budget(&mut self, budget: usize) {
        self.budget = budget;
        self.keep_to_budget();
    }

    /// A seek replays from at least `t_states` before its target (a frame: the monitor's
    /// picture drawn whole again), when the past is kept that far.
    pub fn set_lead_in(&mut self, t_states: usize) {
        self.lead_in = t_states;
    }

    /// The T-state of the oldest checkpoint: how far back the machine can go.
    pub fn oldest_t_state(&self) -> Option<usize> {
        self.checkpoints.front().map(|c| c.t_state)
    }

    /// A checkpoint of `machine` as it is, about to run: what comes after it in the timeline (a
    /// future left by going back) is forgotten, the machine runs another one now.
    pub fn record(&mut self, machine: &Motherboard) {
        let t_state = machine.t_state_counter().value();
        let mut truncated = false;
        while self.checkpoints.back().is_some_and(|c| c.t_state >= t_state) {
            let checkpoint = self.checkpoints.pop_back().expect("a checkpoint");
            self.bytes -= checkpoint.bytes();
            truncated = true;
        }
        let ram = machine.ram_banks();
        match self.checkpoints.back().map(|c| c.id) {
            _ if ram.len() != self.banks.len() => self.clear(),
            None => self.clear(),
            Some(last) if truncated => {
                for bank in &mut self.banks {
                    self.bytes -= bank.truncate_after(last);
                }
            }
            Some(_) => {}
        }
        if self.banks.is_empty() {
            self.banks = (0..ram.len()).map(|_| BankHistory::new()).collect();
        }
        let id = self.next_id;
        self.next_id += 1;
        for (history, bank) in self.banks.iter_mut().zip(ram) {
            self.bytes += history.store(id, bank);
        }
        let checkpoint = Checkpoint {
            id,
            t_state,
            state: machine.save_state(),
            devices: machine.device_states().0,
        };
        self.bytes += checkpoint.bytes();
        self.checkpoints.push_back(checkpoint);
        self.keep_to_budget();
    }

    /// Forget the oldest checkpoints beyond the budget (the newest is always kept).
    fn keep_to_budget(&mut self) {
        while self.bytes > self.budget && self.checkpoints.len() > 1 {
            let oldest = self.checkpoints.pop_front().expect("two checkpoints");
            self.bytes -= oldest.bytes();
            let now_oldest = self.checkpoints[0].id;
            for bank in &mut self.banks {
                let freed = bank.forget_before(now_oldest);
                self.bytes = (self.bytes as isize - freed) as usize;
            }
        }
    }

    /// The machine as checkpoint `index` kept it.
    fn restore(&self, index: usize, machine: &mut Motherboard) -> Result<(), String> {
        let checkpoint = &self.checkpoints[index];
        machine.restore_state(&checkpoint.state)?;
        let devices: Vec<_> = checkpoint
            .devices
            .iter()
            .map(|(code, data)| (*code, data.as_slice()))
            .collect();
        machine.restore_device_states(&devices)?;
        for (history, bank) in self.banks.iter().zip(machine.ram_banks_mut()) {
            *bank = *history.at(checkpoint.id);
        }
        Ok(())
    }

    /// The newest checkpoint at or before `t_state`.
    fn checkpoint_before(&self, t_state: usize) -> Option<usize> {
        self.checkpoints
            .partition_point(|c| c.t_state <= t_state)
            .checked_sub(1)
    }

    /// `machine` at the first instruction that starts at or after `t_state`, run (by `step`, an
    /// instruction a call) from the checkpoint before. What the replay left behind it (the
    /// sound, the bus accesses, the I/O writes) is dropped: it was heard and seen already.
    pub fn seek(
        &self,
        machine: &mut Motherboard,
        t_state: usize,
        step: &mut dyn FnMut(&mut Motherboard),
    ) -> Result<(), String> {
        let index = self
            .checkpoint_before(t_state.saturating_sub(self.lead_in))
            .or_else(|| self.checkpoint_before(t_state))
            .ok_or_else(|| "the machine's past is not kept that far back".to_owned())?;
        self.restore(index, machine)?;
        while machine.t_state_counter().value() < t_state {
            step(machine);
        }
        drop(machine.take_audio_samples());
        drop(machine.take_bus_accesses());
        machine.take_io_writes().for_each(drop);
        Ok(())
    }

    /// The T-state of the last instruction start before `before` at which `test` holds (the
    /// machine about to run that instruction), searched back from checkpoint to checkpoint.
    /// The machine is left anywhere: [`Self::seek`] then.
    pub fn last_before(
        &self,
        machine: &mut Motherboard,
        before: usize,
        step: &mut dyn FnMut(&mut Motherboard),
        test: &mut dyn FnMut(&Motherboard) -> bool,
    ) -> Result<Option<usize>, String> {
        let Some(mut index) = self.checkpoint_before(before.saturating_sub(1)) else {
            return Ok(None);
        };
        loop {
            let end = self
                .checkpoints
                .get(index + 1)
                .map_or(before, |next| next.t_state.min(before));
            self.restore(index, machine)?;
            let mut found = None;
            loop {
                let t_state = machine.t_state_counter().value();
                if t_state >= end {
                    break;
                }
                if test(machine) {
                    found = Some(t_state);
                }
                step(machine);
            }
            if found.is_some() || index == 0 {
                return Ok(found);
            }
            index -= 1;
        }
    }

    /// `machine` back by `grain`: `Err` when the past is not kept that far (the machine is
    /// then where it was).
    pub fn step_back(
        &self,
        machine: &mut Motherboard,
        grain: Grain,
        step: &mut dyn FnMut(&mut Motherboard),
    ) -> Result<(), String> {
        let now = machine.t_state_counter().value();
        let target = now
            .checked_sub(grain.t_states())
            .filter(|&t| self.oldest_t_state().is_some_and(|oldest| oldest <= t));
        let found = match target {
            Some(target) => self.last_before(machine, target + 1, step, &mut |_| true)?,
            None => None,
        };
        match found {
            Some(t_state) => self.seek(machine, t_state, step),
            None => {
                self.seek(machine, now, step)?;
                Err("the machine's past is not kept that far back".to_owned())
            }
        }
    }
}

#[cfg(test)]
mod test;
