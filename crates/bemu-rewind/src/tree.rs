//! The past as a tree: a run from the past that differs from the future kept (the host changed
//! the machine) does not forget that future, it makes a branch of it.
//!
//! The tree is made of segments. A fork at a T-state splits the segment it is in there: the
//! segment ends there, its continuation (and the segments that went on from it) becomes a
//! segment of its own, and the new run another: every child of a segment starts where the
//! segment ends. The checkpoints of the timeline are those of a path of the tree, from a root to
//! a leaf (each checkpoint tells its segment); the segments off the path keep theirs apart, each
//! in a timeline of its own whose histories start whole: it needs nothing of another. Going to
//! another branch takes the segments of the path below where the two paths part out, and puts
//! the other's in: their versions are moved, not encoded again.

use bemu_core::motherboard::Motherboard;

use crate::{Timeline, NOT_KEPT};

/// A segment of the tree.
pub(crate) struct Segment {
    pub(crate) id: u32,
    pub(crate) parent: Option<u32>,
    /// Where it starts: where its parent ends.
    pub(crate) start: usize,
    /// Where it ends, when off the path (on it: where the next segment of the path starts, or
    /// the furthest the machine went).
    end: usize,
    /// Its checkpoints, when off the path.
    pub(crate) data: Option<Box<Timeline>>,
    /// When it was last on the path (a count): the branches least recently visited are forgotten
    /// first beyond the budget.
    visited: u64,
}

/// A segment of the tree of the past, as the UI shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub id: u32,
    pub parent: Option<u32>,
    /// The T-states it runs from and to.
    pub start: usize,
    pub end: usize,
    /// Of the path the machine is on.
    pub on_path: bool,
    /// The memory it takes, off the path.
    pub bytes: usize,
}

impl Timeline {
    /// The tree starts: one segment, from `t_state`.
    pub(crate) fn start_tree(&mut self, t_state: usize) {
        self.segments.clear();
        self.next_segment = 1;
        self.leaf = 0;
        self.segments.push(Segment {
            id: 0,
            parent: None,
            start: t_state,
            end: t_state,
            data: None,
            visited: 0,
        });
    }

    fn segment(&self, id: u32) -> Option<&Segment> {
        self.segments.iter().find(|segment| segment.id == id)
    }

    fn segment_mut(&mut self, id: u32) -> &mut Segment {
        self.segments.iter_mut().find(|segment| segment.id == id).expect("a segment of the tree")
    }

    /// The segments from the root to `id`.
    fn path_to(&self, id: u32) -> Vec<u32> {
        let mut path = vec![id];
        while let Some(parent) = self.segment(*path.last().expect("one")).and_then(|s| s.parent) {
            path.push(parent);
        }
        path.reverse();
        path
    }

    /// The segments of the path the checkpoints are of, root first.
    fn path(&self) -> Vec<u32> {
        self.path_to(self.leaf)
    }

    /// A new segment.
    fn add_segment(&mut self, parent: Option<u32>, start: usize, end: usize, data: Option<Box<Timeline>>) -> u32 {
        let id = self.next_segment;
        self.next_segment += 1;
        self.segments.push(Segment {
            id,
            parent,
            start,
            end,
            data,
            visited: 0,
        });
        id
    }

    /// The checkpoints from `t_state` on, taken out: a timeline of their own, its histories
    /// starting whole. What is kept ends before `t_state`.
    fn split_off(&mut self, t_state: usize) -> Timeline {
        let mut tail = Timeline::new(self.budget);
        let keep = self.checkpoints.partition_point(|c| c.t_state < t_state);
        tail.identity = self.identity;
        tail.lead_in = self.lead_in;
        (tail.recent, tail.sparse) = (self.recent, self.sparse);
        tail.next_id = self.next_id;
        tail.present = self.present.max(t_state);
        tail.thinned_until = self.thinned_until;
        tail.stops = self.stops.split_off(&t_state);
        tail.pictures = self.pictures.split_off(t_state);
        let Some(first) = self.checkpoints.get(keep).map(|c| c.id) else {
            tail.banks = self.banks.iter().map(|_| crate::History::new()).collect();
            return tail;
        };
        let last = keep.checked_sub(1).map(|index| self.checkpoints[index].id);
        tail.checkpoints = self.checkpoints.split_off(keep);
        tail.banks = self.banks.iter_mut().map(|history| history.split_off(last, first)).collect();
        tail.board = self.board.split_off(last, first);
        tail.devices = self.devices.iter_mut().map(|device| device.split_off(last, first)).collect();
        for (mine, kept) in tail.discs.iter_mut().zip(self.discs.iter_mut()) {
            *mine = kept.split_off(last, first);
        }
        tail.recount();
        self.recount();
        self.present = t_state;
        self.thinned_until = self.thinned_until.min(t_state);
        self.discs_kept_at = None;
        self.images.borrow_mut().forget_from(t_state);
        tail
    }

    /// Put `tail`'s checkpoints after these (they come after them in time and in ids).
    fn append(&mut self, tail: Timeline) {
        let Timeline {
            checkpoints,
            banks,
            board,
            devices,
            discs,
            present,
            thinned_until,
            mut stops,
            pictures,
            ..
        } = tail;
        self.stops.append(&mut stops);
        self.pictures.append(pictures);
        if checkpoints.is_empty() {
            self.present = self.present.max(present);
            return;
        }
        if self.banks.is_empty() {
            // nothing on the path yet: the tail's histories are whole
            self.banks = banks;
            self.board = board;
            self.devices = devices;
            self.discs = discs;
        } else {
            for (mine, other) in self.banks.iter_mut().zip(banks) {
                mine.append(other);
            }
            self.board.append(board);
            for (mine, other) in self.devices.iter_mut().zip(devices) {
                mine.append(other);
            }
            for (mine, other) in self.discs.iter_mut().zip(discs) {
                mine.append(other);
            }
        }
        self.checkpoints.extend(checkpoints);
        self.present = present;
        self.thinned_until = self.thinned_until.max(thinned_until);
        self.discs_kept_at = None;
        self.recount();
    }

    /// A run starts at `t_state`, before the newest checkpoint: the future kept goes to branches
    /// (the segment it is in split there), and a new segment starts, the end of the path.
    pub(crate) fn fork_at(&mut self, t_state: usize) {
        let path = self.path();
        // where the path ends at the last present: the end of a segment that splits
        let leaf_end = self.present;
        let mut tail = self.split_off(t_state);
        // the segments of the path from `t_state` on go apart, the last first
        let at = path.iter().rposition(|&id| self.segment(id).is_some_and(|s| s.start < t_state));
        let after = at.map_or(0, |at| at + 1);
        let mut end = leaf_end;
        for &id in path[after..].iter().rev() {
            let start = self.segment(id).expect("of the path").start;
            let piece = tail.split_off(start);
            let segment = self.segment_mut(id);
            segment.data = Some(Box::new(piece));
            segment.end = end;
            end = start;
        }
        let parent = at.map(|at| path[at]);
        if let Some(split) = parent {
            // the continuation of the segment split: a segment of its own, the parent of what
            // went on from it
            let continuation = self.add_segment(Some(split), t_state, end, Some(Box::new(tail)));
            for segment in &mut self.segments {
                if segment.parent == Some(split) && segment.id != continuation {
                    segment.parent = Some(continuation);
                }
            }
        }
        self.leaf = self.add_segment(parent, t_state, t_state, None);
    }

    /// The tree, for the UI: each segment, those of the path (where the machine is) marked.
    pub fn branches(&self) -> Vec<Branch> {
        let path = self.path();
        let mut branches: Vec<Branch> = self
            .segments
            .iter()
            .map(|segment| {
                let on_path = path.contains(&segment.id);
                let end = if on_path {
                    path.iter()
                        .position(|&id| id == segment.id)
                        .and_then(|i| path.get(i + 1))
                        .and_then(|&next| self.segment(next))
                        .map_or(self.present, |next| next.start)
                } else {
                    segment.end
                };
                Branch {
                    id: segment.id,
                    parent: segment.parent,
                    start: segment.start,
                    end,
                    on_path,
                    bytes: segment.data.as_ref().map_or(0, |data| data.bytes()),
                }
            })
            .collect();
        branches.sort_by_key(|branch| (branch.start, branch.id));
        branches
    }

    /// The segment the newest checkpoint is of.
    pub fn leaf(&self) -> u32 {
        self.leaf
    }

    /// The memory the branches off the path take.
    pub fn branch_bytes(&self) -> usize {
        self.segments.iter().filter_map(|s| s.data.as_ref()).map(|data| data.bytes()).sum()
    }

    /// Go to the branch `id`: its path becomes the timeline's, the machine put at `t_state` on
    /// it (its start when before, its end when after; its start when `None`).
    pub fn switch_to(
        &mut self,
        id: u32,
        machine: &mut Motherboard,
        t_state: Option<usize>,
        step: &mut dyn FnMut(&mut Motherboard),
    ) -> Result<(), String> {
        let Some(target) = self.segment(id) else {
            return Err("no such branch".to_owned());
        };
        let start = target.start;
        let wanted = self.path_to(id);
        let path = self.path();
        if wanted != path {
            self.stop_replay(machine);
            let common = path.iter().zip(&wanted).take_while(|(a, b)| a == b).count();
            // the leaf goes on to where the present was: kept as its end
            let mut end = self.present;
            for &segment in path[common..].iter().rev() {
                let start = self.segment(segment).expect("of the path").start;
                let piece = self.split_off(start);
                let segment = self.segment_mut(segment);
                segment.data = Some(Box::new(piece));
                segment.end = end;
                end = start;
            }
            self.visits_tick();
            for &segment in &wanted[common..] {
                let data = self.segment_mut(segment).data.take();
                if let Some(data) = data {
                    self.append(*data);
                }
            }
            self.leaf = id;
            let visit = self.visits;
            for segment in &wanted {
                self.segment_mut(*segment).visited = visit;
            }
            self.images.borrow_mut().clear();
        }
        let newest = self.newest_t_state().ok_or_else(|| NOT_KEPT.to_owned())?;
        let oldest = self.oldest_t_state().ok_or_else(|| NOT_KEPT.to_owned())?;
        let at = t_state.unwrap_or(start).clamp(start.max(oldest), newest);
        self.seek(machine, at, step)
    }

    fn visits_tick(&mut self) {
        self.visits += 1;
    }

    /// Forget the branch `id` and what went on from it: not one of the path.
    pub fn forget_branch(&mut self, id: u32) -> Result<(), String> {
        if self.path().contains(&id) {
            return Err("the machine is on this branch".to_owned());
        }
        let mut gone = vec![id];
        let mut index = 0;
        while index < gone.len() {
            let parent = gone[index];
            gone.extend(self.segments.iter().filter(|s| s.parent == Some(parent)).map(|s| s.id));
            index += 1;
        }
        self.segments.retain(|segment| !gone.contains(&segment.id));
        self.forget_lost_pins();
        Ok(())
    }

    /// Forget the branches visited least recently while the past takes more than its budget:
    /// a leaf off the path at a time.
    pub(crate) fn keep_branches_to_budget(&mut self) {
        while self.bytes + self.branch_bytes() > self.budget {
            let path = self.path();
            let leaf = self
                .segments
                .iter()
                .filter(|s| s.data.is_some() && !path.contains(&s.id))
                .filter(|s| !self.segments.iter().any(|child| child.parent == Some(s.id)))
                .min_by_key(|s| (s.visited, s.id))
                .map(|s| s.id);
            match leaf {
                Some(leaf) => self.segments.retain(|segment| segment.id != leaf),
                None => return,
            }
        }
    }
}
