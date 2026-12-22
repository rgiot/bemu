//! Machines taken whole by the seeks, a frame apart: where the next seeks and searches start.
//!
//! A step back replays the machine from the checkpoint before its target, a second before it
//! in the thinned past. Stepping back again and again (an instruction, a frame at a time) would
//! replay that second each time: the machines a seek met on its way are kept instead, so that
//! the next step starts from the one just before its target. They are kept uncompressed (taken
//! and restored in a few microseconds), a RAM bank shared with the image before when it is the
//! same (most are), within [`IMAGES_BUDGET`]: the least recently used forgotten beyond.

use std::sync::Arc;

use bemu_core::motherboard::Motherboard;

use crate::{BANK, FRAME_T_STATES};

/// A seek keeps the machine at the first instruction start of each frame it replays.
pub(crate) const IMAGE_EVERY: usize = FRAME_T_STATES;
/// The memory the images may take.
const IMAGES_BUDGET: usize = 64 << 20;

/// The machine at an instruction start.
pub(crate) struct Image {
    pub(crate) t_state: usize,
    /// The newest checkpoint at or before it (its id): a replay from the image passes the
    /// checkpoints after it.
    pub(crate) checkpoint: u64,
    board: Vec<u8>,
    /// Each card's registers and memory.
    devices: Vec<(Vec<u8>, Option<Vec<u8>>)>,
    banks: Vec<Arc<[u8]>>,
    /// When it was last used (see [`Images::clock`]): the least recently used is forgotten first.
    used: u64,
}

impl Image {
    /// `machine` as it is, its banks shared with `like`'s when the same.
    fn of(machine: &Motherboard, checkpoint: u64, like: Option<&Image>) -> Self {
        let (devices, _) = machine.device_state_list();
        let devices: Vec<_> = devices
            .iter()
            .map(|device| (device.save_registers(), device.memory().map(<[u8]>::to_vec)))
            .collect();
        let board = machine.save_state();
        let banks = machine
            .ram_banks()
            .iter()
            .enumerate()
            .map(|(index, bank)| {
                match like.and_then(|like| like.banks.get(index)).filter(|kept| kept[..] == bank[..]) {
                    Some(kept) => kept.clone(),
                    None => Arc::from(&bank[..]),
                }
            })
            .collect();
        Self {
            t_state: machine.t_state_counter().value(),
            checkpoint,
            board,
            devices,
            banks,
            used: 0,
        }
    }

    /// The bytes it holds besides its banks.
    fn own_bytes(&self) -> usize {
        self.board.len()
            + self
                .devices
                .iter()
                .map(|(registers, memory)| registers.len() + memory.as_ref().map_or(0, Vec::len))
                .sum::<usize>()
    }

    /// Put `machine` as the image holds it (the discs aside: the timeline's).
    pub(crate) fn restore(&self, machine: &mut Motherboard) -> Result<(), String> {
        if machine.ram_banks().len() != self.banks.len() {
            return Err("the machine's past is of another machine".to_owned());
        }
        machine.restore_state(&self.board)?;
        for ((registers, memory), device) in self.devices.iter().zip(machine.device_states_mut()) {
            device.restore_registers(registers)?;
            if let (Some(memory), Some(mine)) = (memory, device.memory()) {
                if memory[..] != mine[..] {
                    if let Some(mine) = device.memory_mut() {
                        mine.copy_from_slice(memory);
                    }
                }
            }
        }
        for (bank, kept) in machine.ram_banks_mut().into_iter().zip(&self.banks) {
            if bank[..] != kept[..] {
                bank.copy_from_slice(kept);
            }
        }
        Ok(())
    }
}

/// The images kept, by T-state.
#[derive(Default)]
pub(crate) struct Images {
    list: Vec<Image>,
    /// Counts the uses.
    clock: u64,
}

impl Images {
    pub(crate) fn clear(&mut self) {
        self.list.clear();
    }

    /// The memory they take: each bank once, however many share it.
    pub(crate) fn bytes(&self) -> usize {
        let mut banks = std::collections::HashSet::new();
        let mut bytes = 0;
        for image in &self.list {
            bytes += image.own_bytes();
            for bank in &image.banks {
                if banks.insert(Arc::as_ptr(bank).cast::<u8>()) {
                    bytes += BANK;
                }
            }
        }
        bytes
    }

    /// Forget the images at or after `t_state` (a future forgotten).
    pub(crate) fn forget_from(&mut self, t_state: usize) {
        let keep = self.list.partition_point(|image| image.t_state < t_state);
        self.list.truncate(keep);
    }

    /// Forget the images before `t_state` (a past forgotten).
    pub(crate) fn forget_before(&mut self, t_state: usize) {
        let drop = self.list.partition_point(|image| image.t_state < t_state);
        self.list.drain(..drop);
    }

    /// The newest image at or before `t_state`.
    pub(crate) fn at_or_before(&self, t_state: usize) -> Option<&Image> {
        let index = self.list.partition_point(|image| image.t_state <= t_state).checked_sub(1)?;
        Some(&self.list[index])
    }

    /// Whether one is kept from `from` to before `to`.
    pub(crate) fn has_between(&self, from: usize, to: usize) -> bool {
        let index = self.list.partition_point(|image| image.t_state < from);
        self.list.get(index).is_some_and(|image| image.t_state < to)
    }

    /// The image at `t_state` was used (a replay started from it).
    pub(crate) fn used(&mut self, t_state: usize) {
        self.clock += 1;
        if let Ok(index) = self.list.binary_search_by_key(&t_state, |image| image.t_state) {
            self.list[index].used = self.clock;
        }
    }

    /// Keep `machine` as it is, after checkpoint `checkpoint`.
    pub(crate) fn take(&mut self, machine: &Motherboard, checkpoint: u64) {
        self.clock += 1;
        let now = self.clock;
        let t_state = machine.t_state_counter().value();
        let index = self.list.partition_point(|image| image.t_state < t_state);
        if self.list.get(index).is_some_and(|image| image.t_state == t_state) {
            self.list[index].used = now;
            return;
        }
        let like = index.checked_sub(1).map(|before| &self.list[before]);
        let mut image = Image::of(machine, checkpoint, like);
        image.used = now;
        self.list.insert(index, image);
        while self.list.len() > 1 && self.bytes() > IMAGES_BUDGET {
            let oldest = (0..self.list.len()).min_by_key(|&i| self.list[i].used).expect("two");
            self.list.remove(oldest);
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }
}
