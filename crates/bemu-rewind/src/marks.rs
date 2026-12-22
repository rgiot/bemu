//! What happened in the past, to see on its bar: the marks (a breakpoint's stop, a change the
//! host made, the discs written) and the bookmarks the user pins.
//!
//! A change or a disc written is kept with the checkpoint it happened at, a stop by its T-state
//! (none may be made there): either goes with the past it is in to a branch and back, and
//! survives the thinning. A bookmark names a T-state and the checkpoint before it: that checkpoint's id
//! tells which branch it is on, whatever the tree became since; it is gone with it.

use crate::Timeline;

/// A breakpoint stopped the machine there.
pub const STOP: u8 = 1;
/// The host changed the machine before it ran from there: a key, a poke, a register, a chip.
pub const EDIT: u8 = 2;
/// The FDC wrote on a disc in the stretch before.
pub const DISC: u8 = 4;

/// What happened at a T-state of the machine's path ([`Timeline::marks`]): [`STOP`], [`EDIT`],
/// [`DISC`] together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub t_state: usize,
    pub kinds: u8,
}

/// A point of the past the user pinned.
#[derive(Clone, Debug)]
pub(crate) struct Pin {
    name: String,
    t_state: usize,
    /// The checkpoint at or before it.
    checkpoint: u64,
    /// The machine there, as a snapshot (`.SNA`), when the pinner kept one: to compare it.
    state: Option<std::sync::Arc<Vec<u8>>>,
}

/// A bookmark, where it is now ([`Timeline::bookmarks`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    /// Its index, for [`Timeline::bookmark_target`] and [`Timeline::forget_bookmark`].
    pub index: usize,
    pub name: String,
    pub t_state: usize,
    /// The branch it is on, when not on the machine's path.
    pub branch: Option<u32>,
    /// The machine there, as a snapshot (`.SNA`), when kept ([`Timeline::keep_bookmark_state`]).
    pub state: Option<std::sync::Arc<Vec<u8>>>,
}

impl Timeline {
    /// A breakpoint stopped the machine at `t_state`.
    pub fn mark_stop(&mut self, t_state: usize) {
        if !self.is_empty() {
            self.stops.insert(t_state);
        }
    }

    /// The marks of the machine's path, oldest first (one a T-state).
    pub fn marks(&self) -> Vec<Mark> {
        let mut marks: Vec<Mark> = self
            .checkpoints
            .iter()
            .filter(|c| c.marks != 0)
            .map(|c| Mark {
                t_state: c.t_state,
                kinds: c.marks,
            })
            .collect();
        for &t_state in &self.stops {
            match marks.binary_search_by_key(&t_state, |m| m.t_state) {
                Ok(index) => marks[index].kinds |= STOP,
                Err(index) => marks.insert(index, Mark { t_state, kinds: STOP }),
            }
        }
        marks
    }

    /// Where the checkpoint `id` is: `Some(None)` on the path, `Some(Some(branch))` on a branch,
    /// `None` forgotten.
    fn locate(&self, id: u64) -> Option<Option<u32>> {
        let holds = |timeline: &Timeline| {
            let index = timeline.checkpoints.partition_point(|c| c.id < id);
            timeline.checkpoints.get(index).is_some_and(|c| c.id == id)
        };
        if holds(self) {
            return Some(None);
        }
        self.segments
            .iter()
            .find(|segment| segment.data.as_deref().is_some_and(holds))
            .map(|segment| Some(segment.id))
    }

    /// Pin the T-state `t_state` of the path (the machine there, or behind), named `name`
    /// (default: the next free "Bn"): `Err` before the oldest checkpoint.
    pub fn add_bookmark(&mut self, name: Option<String>, t_state: usize) -> Result<usize, String> {
        let index = self
            .checkpoint_at_or_before(t_state)
            .ok_or_else(|| "the machine's past is not kept that far back".to_owned())?;
        let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
            (1..)
                .map(|n| format!("B{n}"))
                .find(|n| self.pins.iter().all(|pin| &pin.name != n))
                .expect("a free name")
        });
        self.pins.push(Pin {
            name,
            t_state,
            checkpoint: self.checkpoints[index].id,
            state: None,
        });
        Ok(self.pins.len() - 1)
    }

    /// The bookmarks still kept (their checkpoint not forgotten), in the order pinned.
    pub fn bookmarks(&self) -> Vec<Bookmark> {
        self.pins
            .iter()
            .enumerate()
            .filter_map(|(index, pin)| {
                self.locate(pin.checkpoint).map(|branch| Bookmark {
                    index,
                    name: pin.name.clone(),
                    t_state: pin.t_state,
                    branch,
                    state: pin.state.clone(),
                })
            })
            .collect()
    }

    /// Where bookmark `index` is: its branch (none: the path) and T-state; `Err` when gone.
    pub fn bookmark_target(&self, index: usize) -> Result<(Option<u32>, usize), String> {
        let pin = self.pins.get(index).ok_or_else(|| format!("no bookmark {index}"))?;
        let branch = self
            .locate(pin.checkpoint)
            .ok_or_else(|| format!("bookmark {}: its past is no longer kept", pin.name))?;
        Ok((branch, pin.t_state))
    }

    /// Forget bookmark `index` (those after it move down one).
    pub fn forget_bookmark(&mut self, index: usize) -> Result<(), String> {
        if index >= self.pins.len() {
            return Err(format!("no bookmark {index}"));
        }
        self.pins.remove(index);
        Ok(())
    }

    /// Keep with bookmark `index` the machine there, as a snapshot (`.SNA`): what the Compare
    /// states window compares.
    pub fn keep_bookmark_state(&mut self, index: usize, sna: Vec<u8>) {
        if let Some(pin) = self.pins.get_mut(index) {
            pin.state = Some(std::sync::Arc::new(sna));
        }
    }

    /// Rename bookmark `index`.
    pub fn rename_bookmark(&mut self, index: usize, name: String) -> Result<(), String> {
        let pin = self.pins.get_mut(index).ok_or_else(|| format!("no bookmark {index}"))?;
        pin.name = name;
        Ok(())
    }

    /// A RAM byte's value (a word's, little-endian, with `word`) over the machine's path, as the
    /// checkpoints keeping its bank saw it: (T-state, value) each time it changed, the oldest
    /// first. Nothing is replayed: the bank's versions are decoded one after the other, and a
    /// version is kept only when the bank changed. A value may change and change back between
    /// two checkpoints (a frame apart, a second in the thinned past) unseen.
    pub fn values_over_time(&self, bank: usize, offset: usize, word: bool) -> Vec<(usize, u16)> {
        let mut values: Vec<(usize, u16)> = Vec::new();
        let Some(history) = self.banks.get(bank) else { return values };
        history.walk(|checkpoint, data| {
            let Some(index) = self.index_of(checkpoint) else { return };
            let low = data.get(offset).copied().unwrap_or(0);
            let value = match data.get(offset + 1) {
                Some(&high) if word => u16::from_le_bytes([low, high]),
                _ => u16::from(low),
            };
            if values.last().is_none_or(|&(_, last)| last != value) {
                values.push((self.checkpoints[index].t_state, value));
            }
        });
        values
    }

    /// How many stretches of the machine's path between `from` and `to` (T-states) wrote each
    /// offset of a 16K bank (the four 16K of the Z80's space together: a bank may be paged in
    /// any): a frame each in the recent past, a second in the past thinned. `None` when the
    /// stretches there are not all known (their maps not kept).
    pub fn writes_between(&self, from: usize, to: usize) -> Option<Vec<u32>> {
        let (from, to) = (from.min(to), from.max(to));
        let start = self.checkpoint_at_or_before(from).unwrap_or(0);
        let end = self.checkpoints.partition_point(|c| c.t_state < to);
        let mut counts = vec![0u32; 0x4000];
        let newest = self.checkpoints.len().saturating_sub(1);
        for (index, checkpoint) in self.checkpoints.range(start..end).enumerate().filter(|(_, c)| !c.light) {
            // (the newest's stretch is not over: its maps are not made yet)
            let maps = match &checkpoint.maps {
                Some(maps) => crate::unpack_maps(maps),
                None if start + index == newest => continue,
                None => return None,
            };
            for address in 0..=u16::MAX {
                if maps.written.get(address) {
                    counts[usize::from(address & 0x3fff)] += 1;
                }
            }
        }
        Some(counts)
    }

    /// The bookmarks whose checkpoint is gone are forgotten (the oldest past, a branch).
    pub(crate) fn forget_lost_pins(&mut self) {
        let kept: Vec<bool> = self.pins.iter().map(|pin| self.locate(pin.checkpoint).is_some()).collect();
        let mut kept = kept.into_iter();
        self.pins.retain(|_| kept.next().unwrap_or(true));
    }
}
