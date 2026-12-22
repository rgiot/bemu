//! Searching the past backwards: the last instruction start where a test holds (a breakpoint
//! stopping the machine, a BASIC statement), a stretch of the past at a time from the newest.
//!
//! A stretch runs from a start (a checkpoint keeping its RAM, or an image a seek kept) to the
//! next one. Each is replayed once; a stretch whose access maps show that no breakpoint could
//! stop in it is not replayed at all. A search can be made a slice at a time
//! ([`Timeline::search_more`] and its budget), so that a long one leaves the window alive and
//! can be given up.

use bemu_core::motherboard::{AccessMaps, Motherboard};

use crate::{unpack_maps, Timeline};

/// What leaving a stretch out costs, counted against a search's budget: the maps decoded.
const SKIP_COST: usize = crate::FRAME_T_STATES / 64;

/// A search of the past backwards, under way (see [`Timeline::search_back`]).
#[derive(Clone, Debug)]
pub struct BackSearch {
    /// The last instruction start before this T-state is searched for.
    before: usize,
    /// The stretches ending here or before are left to search.
    upto: usize,
    /// The search is over.
    done: bool,
}

impl BackSearch {
    /// The T-state the search started from.
    pub fn before(&self) -> usize {
        self.before
    }

    /// How far back it searched: the oldest T-state of the stretches searched.
    pub fn reached(&self) -> usize {
        self.upto
    }
}

/// Where a replay starts.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Start {
    /// A checkpoint keeping its RAM (its index).
    Checkpoint(usize),
    /// An image (its T-state), after the checkpoint of that index.
    Image(usize, usize),
}

impl Start {
    /// The index of the checkpoint at or before the start: a replay from it passes the ones after.
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Checkpoint(index) | Self::Image(_, index) => index,
        }
    }
}

impl Timeline {
    /// The newest start at or before `t_state`: a checkpoint keeping its RAM, or an image.
    pub(crate) fn start_at_or_before(&self, t_state: usize) -> Option<(usize, Start)> {
        let checkpoint = self
            .whole_before(t_state)
            .map(|index| (self.checkpoints[index].t_state, Start::Checkpoint(index)));
        let images = self.images.borrow();
        let image = images.at_or_before(t_state).and_then(|image| {
            let index = self.index_of(image.checkpoint)?;
            Some((image.t_state, Start::Image(image.t_state, index)))
        });
        match (checkpoint, image) {
            (Some(checkpoint), Some(image)) if image.0 > checkpoint.0 => Some(image),
            (None, image) => image,
            (checkpoint, _) => checkpoint,
        }
    }

    /// Put the machine as `start` kept it.
    pub(crate) fn restore_start(&self, start: Start, machine: &mut Motherboard) -> Result<(), String> {
        match start {
            Start::Checkpoint(index) => self.restore(index, machine),
            Start::Image(t_state, index) => {
                if self.identity != Some(machine.host_identity()) {
                    return Err("the machine's past is of another machine".to_owned());
                }
                // an image is taken only with the discs as the checkpoint before kept them
                self.restore_discs(index, machine)?;
                let mut images = self.images.borrow_mut();
                let image = images
                    .at_or_before(t_state)
                    .filter(|image| image.t_state == t_state)
                    .ok_or_else(|| "the image to start from was forgotten".to_owned())?;
                image.restore(machine)?;
                images.used(t_state);
                Ok(())
            }
        }
    }

    /// A search for the last instruction start before `before` (see [`Self::search_more`]).
    pub fn search_back(&self, before: usize) -> BackSearch {
        BackSearch {
            before,
            upto: before,
            done: false,
        }
    }

    /// Search on, newest stretch first, replaying `budget` T-states at most (one stretch at
    /// least): `Ok(None)` while there is more to search, `Ok(Some(found))` when over (the T-state
    /// of the last instruction start where `test` held, `None` where it held nowhere). A stretch
    /// is left out when its access maps meet none of `wanted` (`None`: none is left out). The
    /// machine is left anywhere: a seek puts it where it is to be.
    #[allow(clippy::too_many_arguments)]
    pub fn search_more(
        &self,
        search: &mut BackSearch,
        machine: &mut Motherboard,
        step: &mut dyn FnMut(&mut Motherboard),
        test: &mut dyn FnMut(&Motherboard) -> bool,
        wanted: Option<&AccessMaps>,
        budget: usize,
    ) -> Result<Option<Option<usize>>, String> {
        let mut spent = 0;
        loop {
            if search.done {
                return Ok(Some(None));
            }
            let Some((start_t, start)) = search
                .upto
                .checked_sub(1)
                .and_then(|t_state| self.start_at_or_before(t_state))
            else {
                search.done = true;
                return Ok(Some(None));
            };
            let end = search.upto;
            let index = start.index();
            let skip = wanted.is_some_and(|wanted| {
                // the maps of the checkpoint the stretch is part of
                self.whole_before(start_t)
                    .and_then(|whole| self.checkpoints[whole].maps.as_ref())
                    .is_some_and(|maps| !unpack_maps(maps).meets(wanted))
            });
            if skip {
                spent += SKIP_COST;
            } else {
                self.no_host_writes(machine, index, end.saturating_sub(1))?;
                self.restore_start(start, machine)?;
                let mut found = None;
                let before = search.before;
                Self::replaying(machine, |machine| {
                    self.run_through(machine, index, end, step, &mut |machine, t_state| {
                        if test(machine) {
                            found = Some(t_state);
                        }
                    })?;
                    // at the start ending the stretch: the instruction just run (its accesses) is
                    // of this stretch, the next one (searched first) starts with none run
                    if end < before && test(machine) {
                        found = Some(end);
                    }
                    Ok::<(), String>(())
                })?;
                spent += end - start_t;
                if found.is_some() {
                    search.done = true;
                    return Ok(Some(found));
                }
            }
            search.upto = start_t;
            if self.checkpoints.front().is_none_or(|oldest| start_t <= oldest.t_state) {
                search.done = true;
                return Ok(Some(None));
            }
            if spent >= budget {
                return Ok(None);
            }
        }
    }
}
