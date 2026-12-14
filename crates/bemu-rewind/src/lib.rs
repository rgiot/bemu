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

use bemu_chips::expansion_port::DeviceState;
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

/// One version of a kept byte string: whole (a key) or as its difference with the version
/// before (both padded with zeros to the longer).
struct Version {
    /// The checkpoint that kept it.
    checkpoint: u64,
    key: bool,
    /// The bytes' length.
    len: usize,
    /// The bytes' hash: what tells, without decoding them, whether a machine holds them.
    hash: u64,
    /// lz4.
    bytes: Vec<u8>,
}

/// The versions of a byte string (a RAM bank, the board's state, a card's), the oldest first
/// (a key: the first is always one). A new version is kept only when the bytes changed.
struct History {
    versions: VecDeque<Version>,
    /// The bytes as last kept.
    latest: Vec<u8>,
}

fn xor_into(data: &mut [u8], other: &[u8]) {
    for (byte, other) in data.iter_mut().zip(other) {
        *byte ^= other;
    }
}

fn unpack(bytes: &[u8]) -> Vec<u8> {
    lz4_flex::decompress_size_prepended(bytes).expect("bytes the timeline packed")
}

fn hash_of(data: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

impl History {
    fn new() -> Self {
        Self {
            versions: VecDeque::new(),
            latest: Vec::new(),
        }
    }

    /// The bytes it takes: its versions, and the latest bytes whole.
    fn bytes(&self) -> usize {
        self.versions.iter().map(|version| version.bytes.len()).sum::<usize>() + self.latest.len()
    }

    /// Keep `data` at `checkpoint` if it changed: the bytes it took (the versions' and the
    /// latest's growth).
    fn store(&mut self, checkpoint: u64, data: &[u8]) -> isize {
        if !self.versions.is_empty() && data == self.latest.as_slice() {
            return 0;
        }
        let since_key = self.versions.iter().rev().take_while(|v| !v.key).count();
        let key = self.versions.is_empty() || since_key + 1 >= KEY_EVERY;
        let bytes = if key {
            lz4_flex::compress_prepend_size(data)
        } else {
            let mut difference = self.latest.clone();
            difference.resize(difference.len().max(data.len()), 0);
            xor_into(&mut difference, data);
            lz4_flex::compress_prepend_size(&difference)
        };
        let size = bytes.len() as isize + data.len() as isize - self.latest.len() as isize;
        self.versions.push_back(Version {
            checkpoint,
            key,
            len: data.len(),
            hash: hash_of(data),
            bytes,
        });
        self.latest.clear();
        self.latest.extend_from_slice(data);
        size
    }

    /// The bytes as their version `index` holds them.
    fn decode(&self, index: usize) -> Vec<u8> {
        let key = (0..=index)
            .rev()
            .find(|&i| self.versions[i].key)
            .expect("the oldest version is whole");
        let mut data = unpack(&self.versions[key].bytes);
        for version in self.versions.range(key + 1..=index) {
            let difference = unpack(&version.bytes);
            data.resize(data.len().max(difference.len()), 0);
            xor_into(&mut data, &difference);
            data.truncate(version.len);
        }
        data
    }

    /// The version in use at `checkpoint`.
    fn index_at(&self, checkpoint: u64) -> usize {
        self.versions.partition_point(|v| v.checkpoint <= checkpoint).max(1) - 1
    }

    /// The bytes at `checkpoint`.
    fn at(&self, checkpoint: u64) -> Vec<u8> {
        let index = self.index_at(checkpoint);
        if index + 1 == self.versions.len() {
            self.latest.clone()
        } else {
            self.decode(index)
        }
    }

    /// Whether `data` is what was kept at `checkpoint`.
    fn holds_at(&self, checkpoint: u64, data: &[u8]) -> bool {
        let index = self.index_at(checkpoint);
        if index + 1 == self.versions.len() {
            data == self.latest.as_slice()
        } else {
            let version = &self.versions[index];
            data.len() == version.len && hash_of(data) == version.hash
        }
    }

    /// Put in `data` what was kept at `checkpoint` (decoded only when it differs).
    fn restore_into(&self, checkpoint: u64, data: &mut [u8]) {
        if !self.holds_at(checkpoint, data) {
            data.copy_from_slice(&self.at(checkpoint));
        }
    }

    /// Forget the versions kept after `checkpoint`: the bytes freed.
    fn truncate_after(&mut self, checkpoint: u64) -> isize {
        let keep = self.versions.partition_point(|v| v.checkpoint <= checkpoint);
        if keep == self.versions.len() {
            return 0;
        }
        let before = self.bytes() as isize;
        self.latest = if keep > 0 { self.decode(keep - 1) } else { Vec::new() };
        self.versions.truncate(keep);
        before - self.bytes() as isize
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
            next.bytes = lz4_flex::compress_prepend_size(&data);
            freed -= next.bytes.len() as isize;
        }
        freed
    }
}

/// What a device keeps: its registers, and its memory by 16K (see
/// [`DeviceState::memory`](bemu_chips::expansion_port::DeviceState::memory)).
struct DeviceHistory {
    code: [u8; 4],
    registers: History,
    memory: Vec<History>,
}

/// A checkpoint: the machine at a T-state, its bytes kept by the histories.
struct Checkpoint {
    id: u64,
    t_state: usize,
    /// The FDC's disc writes then (see [`Timeline::replay_note`]).
    disc_writes: u64,
    /// The changes the cards had made to the host's files then
    /// ([`Motherboard::host_writes`]): a replay over one is refused.
    host_writes: u64,
}

/// What a checkpoint costs besides its histories' versions.
const CHECKPOINT_BYTES: usize = std::mem::size_of::<Checkpoint>();

/// The machine's past, from the oldest checkpoint kept to the newest.
pub struct Timeline {
    checkpoints: VecDeque<Checkpoint>,
    /// The RAM, by 16K banks ([`Motherboard::ram_banks`]).
    banks: Vec<History>,
    /// The board's state ([`Motherboard::save_state`]).
    board: History,
    /// Each card's state ([`Motherboard::device_state_list`]).
    devices: Vec<DeviceHistory>,
    /// The machine the past is of ([`Motherboard::host_identity`]).
    identity: Option<(u64, u64)>,
    next_id: u64,
    /// The memory the timeline may take (it forgets its oldest checkpoints beyond).
    budget: usize,
    /// The memory its checkpoints and histories take.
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

/// The refusal of a step back past the oldest checkpoint.
const NOT_KEPT: &str = "the machine's past is not kept that far back";
/// The refusal of a replay over a change a card made to the host's files.
const HOST_WRITTEN: &str =
    "a card (M4, Albireo) wrote on the host's files since: a replay would do it again";

impl Timeline {
    pub fn new(budget: usize) -> Self {
        Self {
            checkpoints: VecDeque::new(),
            banks: Vec::new(),
            board: History::new(),
            devices: Vec::new(),
            identity: None,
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
        self.board = History::new();
        self.devices.clear();
        self.identity = None;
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

    /// Add `change` to the bytes counted.
    fn count(&mut self, change: isize) {
        self.bytes = (self.bytes as isize + change) as usize;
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

    fn histories_mut(&mut self) -> impl Iterator<Item = &mut History> {
        self.banks
            .iter_mut()
            .chain(std::iter::once(&mut self.board))
            .chain(self.devices.iter_mut().flat_map(|device| {
                std::iter::once(&mut device.registers).chain(device.memory.iter_mut())
            }))
    }

    /// A checkpoint of `machine` as it is, about to run: what comes after it in the timeline (a
    /// future left by going back) is forgotten, the machine runs another one now. Another
    /// machine, or one the host changed (a model, a ROM, a disc, a card, a reset), starts the
    /// past again.
    pub fn record(&mut self, machine: &Motherboard) {
        let t_state = machine.t_state_counter().value();
        let ram = machine.ram_banks();
        let (devices, _) = machine.device_state_list();
        let memory_banks = |device: &dyn DeviceState| device.memory().map_or(0, |m| m.len().div_ceil(BANK));
        let same_devices = devices.len() == self.devices.len()
            && devices.iter().zip(&self.devices).all(|(device, kept)| {
                device.state_code() == kept.code && memory_banks(*device) == kept.memory.len()
            });
        if self.identity != Some(machine.host_identity())
            || ram.len() != self.banks.len()
            || !same_devices
        {
            self.clear();
        }
        let mut truncated = false;
        while self.checkpoints.back().is_some_and(|c| c.t_state >= t_state) {
            self.checkpoints.pop_back();
            self.bytes -= CHECKPOINT_BYTES;
            truncated = true;
        }
        match self.checkpoints.back().map(|c| c.id) {
            None => self.clear(),
            Some(last) if truncated => {
                let freed: isize = self.histories_mut().map(|h| h.truncate_after(last)).sum();
                self.count(-freed);
            }
            Some(_) => {}
        }
        if self.identity.is_none() {
            self.identity = Some(machine.host_identity());
            self.banks = (0..ram.len()).map(|_| History::new()).collect();
            self.devices = devices
                .iter()
                .map(|device| DeviceHistory {
                    code: device.state_code(),
                    registers: History::new(),
                    memory: (0..memory_banks(*device)).map(|_| History::new()).collect(),
                })
                .collect();
        }
        let id = self.next_id;
        self.next_id += 1;
        let mut added = 0;
        for (history, bank) in self.banks.iter_mut().zip(ram) {
            added += history.store(id, bank);
        }
        added += self.board.store(id, &machine.save_state());
        for (kept, device) in self.devices.iter_mut().zip(&devices) {
            added += kept.registers.store(id, &device.save_registers());
            if let Some(memory) = device.memory() {
                for (history, bank) in kept.memory.iter_mut().zip(memory.chunks(BANK)) {
                    added += history.store(id, bank);
                }
            }
        }
        self.count(added);
        self.bytes += CHECKPOINT_BYTES;
        self.checkpoints.push_back(Checkpoint {
            id,
            t_state,
            disc_writes: machine.fdc().disc_writes(),
            host_writes: machine.host_writes(),
        });
        self.keep_to_budget();
    }

    /// Forget the oldest checkpoints beyond the budget (the newest is always kept).
    fn keep_to_budget(&mut self) {
        while self.bytes > self.budget && self.checkpoints.len() > 1 {
            self.checkpoints.pop_front();
            self.bytes -= CHECKPOINT_BYTES;
            let now_oldest = self.checkpoints[0].id;
            let freed: isize = self.histories_mut().map(|h| h.forget_before(now_oldest)).sum();
            self.count(-freed);
        }
    }

    /// The machine as checkpoint `index` kept it: refused (the machine left as it was) when the
    /// machine is not the one the past is of. What the machine holds as it was kept (most RAM
    /// banks, on a replay) is not decoded again.
    fn restore(&self, index: usize, machine: &mut Motherboard) -> Result<(), String> {
        if self.identity != Some(machine.host_identity())
            || machine.ram_banks().len() != self.banks.len()
        {
            return Err("the machine's past is of another machine".to_owned());
        }
        let id = self.checkpoints[index].id;
        machine.restore_state(&self.board.at(id))?;
        for (kept, device) in self.devices.iter().zip(machine.device_states_mut()) {
            device.restore_registers(&kept.registers.at(id))?;
            let changed = device.memory().is_some_and(|memory| {
                kept.memory
                    .iter()
                    .zip(memory.chunks(BANK))
                    .any(|(history, bank)| !history.holds_at(id, bank))
            });
            // (asked only when written: a device's file follows what it is given)
            if changed {
                if let Some(memory) = device.memory_mut() {
                    for (history, bank) in kept.memory.iter().zip(memory.chunks_mut(BANK)) {
                        history.restore_into(id, bank);
                    }
                }
            }
        }
        for (history, bank) in self.banks.iter().zip(machine.ram_banks_mut()) {
            history.restore_into(id, bank);
        }
        Ok(())
    }

    /// The newest checkpoint at or before `t_state`.
    fn checkpoint_before(&self, t_state: usize) -> Option<usize> {
        self.checkpoints
            .partition_point(|c| c.t_state <= t_state)
            .checked_sub(1)
    }

    /// The checkpoint a [`Self::seek`] to `t_state` starts from.
    fn seek_start(&self, t_state: usize) -> Option<usize> {
        self.checkpoint_before(t_state.saturating_sub(self.lead_in))
            .or_else(|| self.checkpoint_before(t_state))
    }

    /// What a seek to `t_state` cannot do as the machine did: the disc it reads was written
    /// since (the discs are not kept with the past).
    pub fn replay_note(&self, machine: &Motherboard, t_state: usize) -> Option<String> {
        let start = &self.checkpoints[self.seek_start(t_state)?];
        (start.disc_writes != machine.fdc().disc_writes()).then(|| {
            "the disc was written since: a replay reads what is on it now".to_owned()
        })
    }

    /// Refused when a card changed the host's files while the machine ran from checkpoint
    /// `start` to `t_state`: a replay would do it again (an M4's file erased twice).
    fn no_host_writes(&self, machine: &Motherboard, start: usize, t_state: usize) -> Result<(), String> {
        let after = self.checkpoints.range(start + 1..).find(|c| c.t_state > t_state);
        let writes = after.map_or_else(|| machine.host_writes(), |c| c.host_writes);
        if writes == self.checkpoints[start].host_writes {
            Ok(())
        } else {
            Err(HOST_WRITTEN.to_owned())
        }
    }

    /// Run `replay` with the machine marked as replaying (its writes to the host left out),
    /// what it left behind dropped (the sound, the bus accesses, the I/O writes: heard and seen
    /// already).
    fn replaying<T>(
        machine: &mut Motherboard,
        replay: impl FnOnce(&mut Motherboard) -> T,
    ) -> T {
        machine.set_replaying(true);
        let result = replay(machine);
        machine.set_replaying(false);
        drop(machine.take_audio_samples());
        drop(machine.take_bus_accesses());
        machine.take_io_writes().for_each(drop);
        result
    }

    /// `machine` at the first instruction that starts at or after `t_state`, run (by `step`, an
    /// instruction a call) from the checkpoint before. The checkpoints the replay reaches on
    /// its way give it what the host changed there.
    pub fn seek(
        &self,
        machine: &mut Motherboard,
        t_state: usize,
        step: &mut dyn FnMut(&mut Motherboard),
    ) -> Result<(), String> {
        let mut index = self.seek_start(t_state).ok_or_else(|| NOT_KEPT.to_owned())?;
        self.no_host_writes(machine, index, t_state)?;
        self.restore(index, machine)?;
        Self::replaying(machine, |machine| loop {
            let now = machine.t_state_counter().value();
            let next = self.checkpoints.get(index + 1).filter(|next| next.t_state <= t_state);
            if let Some(next) = next.filter(|next| next.t_state <= now) {
                if next.t_state != now {
                    return Err(format!(
                        "the replay passed a checkpoint (T-state {}) at {now}",
                        next.t_state
                    ));
                }
                index += 1;
                self.restore(index, machine)?;
                continue;
            }
            if now >= t_state {
                return Ok(());
            }
            step(machine);
        })
    }

    /// [`Self::seek`], and on an error the machine back where it was (when it can be).
    pub fn seek_or_back(
        &self,
        machine: &mut Motherboard,
        t_state: usize,
        step: &mut dyn FnMut(&mut Motherboard),
    ) -> Result<(), String> {
        let now = machine.t_state_counter().value();
        self.seek(machine, t_state, step).inspect_err(|_| {
            let _ = self.seek(machine, now, step);
        })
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
            self.no_host_writes(machine, index, end.saturating_sub(1))?;
            self.restore(index, machine)?;
            let found = Self::replaying(machine, |machine| {
                let mut found = None;
                loop {
                    let t_state = machine.t_state_counter().value();
                    if t_state >= end {
                        break found;
                    }
                    if test(machine) {
                        found = Some(t_state);
                    }
                    step(machine);
                }
            });
            if found.is_some() || index == 0 {
                return Ok(found);
            }
            index -= 1;
        }
    }

    /// `machine` back by `grain`: `Err` when the past is not kept that far (the machine is
    /// then where it was, nothing run).
    pub fn step_back(
        &self,
        machine: &mut Motherboard,
        grain: Grain,
        step: &mut dyn FnMut(&mut Motherboard),
    ) -> Result<(), String> {
        let now = machine.t_state_counter().value();
        let target = now
            .checked_sub(grain.t_states())
            .filter(|&t| self.oldest_t_state().is_some_and(|oldest| oldest <= t))
            .ok_or_else(|| NOT_KEPT.to_owned())?;
        let found = self.last_before(machine, target + 1, step, &mut |_| true);
        match found {
            Ok(Some(t_state)) => self.seek_or_back(machine, t_state, step),
            // the machine was run: back where it was
            Ok(None) => {
                self.seek(machine, now, step)?;
                Err(NOT_KEPT.to_owned())
            }
            Err(error) => {
                self.seek(machine, now, step)?;
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod test;
