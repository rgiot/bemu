//! Running in the past, and the host changing it.
//!
//! A machine run from the past (after a step back) replays the future kept: each checkpoint it
//! reaches is restored, which gives it the keys, the joystick and the pokes as they were then.
//! The future stays kept, and the run stops where a breakpoint would have stopped it then. It
//! goes on live once it reaches where the machine had gone (the present), or as soon as the
//! future kept no longer holds: a card that wrote to the host's files in it.
//!
//! The host changing the machine in the past (a key, a poke, a register, a chip) starts another
//! future from there: the future kept is forgotten at once (a checkpoint keeps the change, so
//! that a step back and a step forward come back to it). The change is seen by comparing the
//! machine with where the timeline last left it ([`Timeline::edited`]).

use bemu_core::motherboard::Motherboard;

use crate::{hash_of, ram_hash, Timeline};

/// A replay under way: the index of the next checkpoint it restores.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Replay {
    next: usize,
}

/// Mix two hashes.
fn mix(hash: u64, other: u64) -> u64 {
    (hash.rotate_left(5) ^ other).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

impl Timeline {
    /// A hash of all of `machine`: its chips, its cards and its RAM.
    pub fn machine_hash(machine: &Motherboard) -> u64 {
        Self::machine_hash_with(machine, hash_of(&machine.save_state()), ram_hash(&machine.ram_banks()))
    }

    /// [`Self::machine_hash`], the hashes of the board's state and of the RAM given (made
    /// already).
    pub(crate) fn machine_hash_with(machine: &Motherboard, board: u64, ram: u64) -> u64 {
        let (devices, _) = machine.device_state_list();
        let mut hash = board;
        for device in &devices {
            hash = mix(hash, hash_of(&device.save_registers()));
            if let Some(memory) = device.memory() {
                hash = mix(hash, hash_of(memory));
            }
        }
        mix(hash, ram)
    }

    /// The timeline leaves the machine as it is (a run's end, a seek).
    pub(crate) fn note_left(&self, machine: &Motherboard) {
        self.left.set(Some((machine.t_state_counter().value(), Self::machine_hash(machine))));
    }

    /// Whether the host changed the machine since the timeline last left it.
    pub fn edited(&self, machine: &Motherboard) -> bool {
        self.left.get().is_some_and(|(t_state, hash)| {
            t_state != machine.t_state_counter().value() || hash != Self::machine_hash(machine)
        })
    }

    /// When the host changed the machine since the timeline last left it, a checkpoint keeps the
    /// change (the future kept after it is forgotten): `true` then.
    pub fn keep_edit(&mut self, machine: &mut Motherboard) -> bool {
        if self.is_empty() || self.identity != Some(machine.host_identity()) || !self.edited(machine) {
            return false;
        }
        self.record_marked(machine, crate::marks::EDIT);
        self.note_left(machine);
        true
    }

    /// Whether the machine is where it ran before (a step back left it there): a run replays.
    pub fn in_the_past(&self, machine: &Motherboard) -> bool {
        !self.is_empty() && machine.t_state_counter().value() < self.present
    }

    /// Whether the next run replays, or the one under way does: the debugger then sees each
    /// instruction (the checkpoints reached are restored between two).
    pub fn replays(&self) -> bool {
        self.replay.get().is_some()
            || (!self.is_empty() && self.left.get().is_some_and(|(t_state, _)| t_state < self.present))
    }

    /// Whether a replay is under way.
    pub fn is_replaying(&self) -> bool {
        self.replay.get().is_some()
    }

    /// The machine is about to run: in the past, as it was left there, it replays the future
    /// kept; else a checkpoint is made ([`Self::record`]: another future when in the past).
    pub fn begin_run(&mut self, machine: &mut Motherboard) {
        // a change in the past: the last run's end tells nothing (a step back left it there)
        let edited = self.in_the_past(machine) && self.edited(machine);
        if !self.start_replay(machine) {
            self.record_marked(machine, if edited { crate::marks::EDIT } else { 0 });
        }
    }

    /// Start a replay from where the machine is: `false` when it cannot.
    fn start_replay(&mut self, machine: &mut Motherboard) -> bool {
        let now = machine.t_state_counter().value();
        if self.identity != Some(machine.host_identity()) || !self.in_the_past(machine) || self.edited(machine) {
            return false;
        }
        let Some(index) = self.checkpoint_at_or_before(now) else {
            return false;
        };
        // a checkpoint here: what the host gave the machine then (a run started there)
        if self.checkpoints[index].t_state == now && self.restore(index, machine).is_err() {
            return false;
        }
        if !self.replayable_after(index, machine) {
            return false;
        }
        self.replay.set(Some(Replay { next: index + 1 }));
        machine.set_replaying(true);
        true
    }

    /// Whether the stretch after checkpoint `index` runs again as it ran: no card wrote to the
    /// host's files in it.
    fn replayable_after(&self, index: usize, machine: &Motherboard) -> bool {
        let after = self
            .checkpoints
            .get(index + 1)
            .map_or_else(|| machine.host_writes(), |next| next.host_writes);
        after == self.checkpoints[index].host_writes
    }

    /// An instruction of a replay ran: a checkpoint reached is restored. The replay ends at the
    /// present (the run goes on live), or where the future kept no longer holds (another future
    /// starts there).
    pub fn replayed(&mut self, machine: &mut Motherboard) {
        let Some(mut replay) = self.replay.get() else { return };
        let now = machine.t_state_counter().value();
        loop {
            match self.checkpoints.get(replay.next).map(|next| next.t_state) {
                Some(at) if at == now => {
                    if self.restore(replay.next, machine).is_err() || !self.replayable_after(replay.next, machine) {
                        self.fork(machine);
                        return;
                    }
                    replay.next += 1;
                }
                // passed without being reached: not the run kept
                Some(at) if at < now => {
                    self.fork(machine);
                    return;
                }
                Some(_) => break,
                None => {
                    if now >= self.present {
                        self.stop_replay(machine);
                        return;
                    }
                    break;
                }
            }
        }
        self.replay.set(Some(replay));
    }

    /// The replay ends where the machine is: another future starts there.
    fn fork(&mut self, machine: &mut Motherboard) {
        self.stop_replay(machine);
        self.record(machine);
    }

    /// The replay ends (the machine goes on live).
    pub(crate) fn stop_replay(&self, machine: &mut Motherboard) {
        if self.replay.take().is_some() {
            machine.set_replaying(false);
        }
    }
}
