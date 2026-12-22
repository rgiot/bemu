//! The past kept, left out of this build (no `rewind` feature): a [`Timeline`] cannot be made,
//! so the code that uses one, given none, never runs.

use bemu_core::motherboard::{AccessMaps, Motherboard};

/// T-states of a raster line.
pub const LINE_T_STATES: usize = 64 * 4;
/// T-states of a PAL frame.
pub const FRAME_T_STATES: usize = 312 * 64 * 4;
/// A picture's size (see the timeline's pictures).
pub const PICTURE_WIDTH: usize = 192;
pub const PICTURE_HEIGHT: usize = 136;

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

/// A branch of the tree of the past.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub id: u32,
    pub parent: Option<u32>,
    pub start: usize,
    pub end: usize,
    pub on_path: bool,
    pub bytes: usize,
}

/// What happened at a T-state of the past.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub t_state: usize,
    pub kinds: u8,
}

/// The kinds of marks.
pub mod marks {
    pub const STOP: u8 = 1;
    pub const EDIT: u8 = 2;
    pub const DISC: u8 = 4;
}

/// A point of the past pinned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub index: usize,
    pub name: String,
    pub t_state: usize,
    pub branch: Option<u32>,
    pub state: Option<std::sync::Arc<Vec<u8>>>,
}

/// No past kept: a search of it finds nothing (none is ever made: there is no timeline).
#[derive(Clone, Debug)]
pub struct BackSearch;

impl BackSearch {
    pub fn before(&self) -> usize {
        0
    }
    pub fn reached(&self) -> usize {
        0
    }
}

type Step<'a> = &'a mut dyn FnMut(&mut Motherboard);

#[allow(clippy::needless_pass_by_ref_mut)]
impl Timeline {
    pub fn record(&mut self, _: &mut Motherboard) {
        match *self {}
    }
    pub fn begin_run(&mut self, _: &mut Motherboard) {
        match *self {}
    }
    pub fn branches(&self) -> Vec<Branch> {
        match *self {}
    }
    pub fn branch_bytes(&self) -> usize {
        match *self {}
    }
    pub fn leaf(&self) -> u32 {
        match *self {}
    }
    pub fn switch_to(&mut self, _: u32, _: &mut Motherboard, _: Option<usize>, _: Step) -> Result<(), String> {
        match *self {}
    }
    pub fn forget_branch(&mut self, _: u32) -> Result<(), String> {
        match *self {}
    }
    pub fn mark_stop(&mut self, _: usize) {
        match *self {}
    }
    pub fn marks(&self) -> Vec<Mark> {
        match *self {}
    }
    pub fn add_bookmark(&mut self, _: Option<String>, _: usize) -> Result<usize, String> {
        match *self {}
    }
    pub fn bookmarks(&self) -> Vec<Bookmark> {
        match *self {}
    }
    pub fn bookmark_target(&self, _: usize) -> Result<(Option<u32>, usize), String> {
        match *self {}
    }
    pub fn forget_bookmark(&mut self, _: usize) -> Result<(), String> {
        match *self {}
    }
    pub fn rename_bookmark(&mut self, _: usize, _: String) -> Result<(), String> {
        match *self {}
    }
    pub fn keep_bookmark_state(&mut self, _: usize, _: Vec<u8>) {
        match *self {}
    }
    pub fn keep_picture(&mut self, _: usize, _: &[u8], _: usize, _: usize) {
        match *self {}
    }
    pub fn picture_at(&self, _: usize) -> Option<(usize, Vec<u8>)> {
        match *self {}
    }
    pub fn pictures(&self) -> (usize, usize) {
        match *self {}
    }
    pub fn writes_between(&self, _: usize, _: usize) -> Option<Vec<u32>> {
        match *self {}
    }
    pub fn values_over_time(&self, _: usize, _: usize, _: bool) -> Vec<(usize, u16)> {
        match *self {}
    }
    pub fn replayed(&mut self, _: &mut Motherboard) {
        match *self {}
    }
    pub fn replays(&self) -> bool {
        match *self {}
    }
    pub fn is_replaying(&self) -> bool {
        match *self {}
    }
    pub fn in_the_past(&self, _: &Motherboard) -> bool {
        match *self {}
    }
    pub fn edited(&self, _: &Motherboard) -> bool {
        match *self {}
    }
    pub fn keep_edit(&mut self, _: &mut Motherboard) -> bool {
        match *self {}
    }
    pub fn search_back(&self, _: usize) -> BackSearch {
        match *self {}
    }
    pub fn search_more(
        &self,
        _: &mut BackSearch,
        _: &mut Motherboard,
        _: Step,
        _: &mut dyn FnMut(&Motherboard) -> bool,
        _: Option<&AccessMaps>,
        _: usize,
    ) -> Result<Option<Option<usize>>, String> {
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
