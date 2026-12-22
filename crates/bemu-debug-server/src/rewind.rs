//! The past kept, left out of this build (no `rewind` feature): a [`Timeline`] cannot be made,
//! so the code that uses one, given none, never runs.

use bemu_core::motherboard::Motherboard;

/// T-states of a raster line.
pub const LINE_T_STATES: usize = 64 * 4;
/// T-states of a PAL frame.
pub const FRAME_T_STATES: usize = 312 * 64 * 4;
/// T-states of a second.
pub const SECOND_T_STATES: usize = 4_000_000;

/// The step a step back goes back by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grain {
    Instruction,
    Line,
    Frame,
}

/// No past kept: there is no timeline.
pub enum Timeline {}

type Step<'a> = &'a mut dyn FnMut(&mut Motherboard);

#[allow(clippy::needless_pass_by_ref_mut)]
impl Timeline {
    pub fn record(&mut self, _: &Motherboard) {
        match *self {}
    }
    pub fn ran(&mut self, _: &Motherboard) {
        match *self {}
    }
    pub fn clear(&mut self) {
        match *self {}
    }
    pub fn is_empty(&self) -> bool {
        match *self {}
    }
    pub fn len(&self) -> usize {
        match *self {}
    }
    pub fn whole_len(&self) -> usize {
        match *self {}
    }
    pub fn bytes(&self) -> usize {
        match *self {}
    }
    pub fn budget(&self) -> usize {
        match *self {}
    }
    pub fn set_budget(&mut self, _: usize) {
        match *self {}
    }
    pub fn set_lead_in(&mut self, _: usize) {
        match *self {}
    }
    pub fn set_thinning(&mut self, _: usize, _: usize) {
        match *self {}
    }
    pub fn oldest_t_state(&self) -> Option<usize> {
        match *self {}
    }
    pub fn newest_t_state(&self) -> Option<usize> {
        match *self {}
    }
    pub fn replay_note(&self, _: &Motherboard, _: usize) -> Option<String> {
        match *self {}
    }
    pub fn seek(&self, _: &mut Motherboard, _: usize, _: Step) -> Result<(), String> {
        match *self {}
    }
    pub fn seek_or_back(&self, _: &mut Motherboard, _: usize, _: Step) -> Result<(), String> {
        match *self {}
    }
    pub fn step_back(&self, _: &mut Motherboard, _: Grain, _: Step) -> Result<(), String> {
        match *self {}
    }
    pub fn last_before(
        &self,
        _: &mut Motherboard,
        _: usize,
        _: Step,
        _: &mut dyn FnMut(&Motherboard) -> bool,
    ) -> Result<Option<usize>, String> {
        match *self {}
    }
}
