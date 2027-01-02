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
//!
//! The older past is kept thinner: beyond [`RECENT_T_STATES`], a checkpoint keeps its RAM once
//! a second at most ([`SPARSE_T_STATES`]); the others keep the chips' and the cards' state
//! alone (light), what a replay passing them gives the machine. A checkpoint keeps its RAM
//! whatever its age when the host may have changed it: only one whose RAM is as the run before
//! left it ([`Timeline::ran`]) is made light.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use bemu_chips::expansion_port::DeviceState;
use bemu_chips::fdc::FdcDrive;
use bemu_core::motherboard::{AccessMaps, Motherboard};
use bemu_media::disc_image::DiscImage;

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
/// T-states of a second (a 4 MHz Z80).
pub const SECOND_T_STATES: usize = 4_000_000;
/// The past this recent keeps the RAM of every checkpoint: a step back there replays a frame
/// at most.
pub const RECENT_T_STATES: usize = 10 * SECOND_T_STATES;
/// Further back, the RAM is kept once in this many T-states at most: a step back there replays
/// a second at most.
pub const SPARSE_T_STATES: usize = SECOND_T_STATES;

mod images;
pub mod marks;
mod pictures;
pub use pictures::{PICTURE_HEIGHT, PICTURE_WIDTH};
mod replay;
mod search;
mod tree;

pub use search::BackSearch;
pub use tree::Branch;
pub use marks::{Bookmark, Mark};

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
    /// lz4, or as they are when not `packed`.
    bytes: Vec<u8>,
    /// Whether `bytes` are lz4 (all but the one the thinning folds into, see
    /// [`History::fold_into_next`]).
    packed: bool,
}

impl Version {
    /// Its bytes (a difference, or whole for a key) as they are.
    fn data(&self) -> Vec<u8> {
        if self.packed {
            unpack(&self.bytes)
        } else {
            self.bytes.clone()
        }
    }

    /// Its bytes as they are, taken (it is left empty).
    fn take_data(&mut self) -> Vec<u8> {
        if self.packed {
            unpack(&self.bytes)
        } else {
            std::mem::take(&mut self.bytes)
        }
    }
}

/// The versions of a byte string (a RAM bank, the board's state, a card's), the oldest first
/// (a key: the first is always one). A new version is kept only when the bytes changed.
struct History {
    versions: VecDeque<Version>,
    /// The checkpoint of the version not packed, when there is one.
    unpacked: Option<u64>,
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

/// Access maps as a checkpoint keeps them: compressed (mostly zeros, they take little).
fn pack_maps(maps: &AccessMaps) -> Vec<u8> {
    lz4_flex::compress_prepend_size(&maps.to_bytes())
}

fn unpack_maps(bytes: &[u8]) -> AccessMaps {
    AccessMaps::from_bytes(&unpack(bytes)).expect("maps the timeline packed")
}

/// A 64-bit hash of `data` (MurmurHash3's mixing, a word at a time, in four lanes the
/// processor runs side by side): what tells kept bytes apart without comparing them, some GB a
/// second. Never kept anywhere: it can change.
fn hash_of(data: &[u8]) -> u64 {
    const C1: u64 = 0x87c3_7b91_1142_53d5;
    const C2: u64 = 0x4cf5_ad43_2745_937f;
    fn mix(lane: &mut u64, word: u64) {
        *lane ^= word.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        *lane = lane.rotate_left(27).wrapping_mul(5).wrapping_add(0x52dc_e729);
    }
    let seed = data.len() as u64 ^ 0x9e37_79b9_7f4a_7c15;
    let mut lanes = [seed, seed ^ C1, seed ^ C2, seed.rotate_left(32)];
    let (blocks, rest) = data.as_chunks::<32>();
    for block in blocks {
        let (words, _) = block.as_chunks::<8>();
        for (lane, word) in lanes.iter_mut().zip(words) {
            mix(lane, u64::from_le_bytes(*word));
        }
    }
    let mut hash = seed;
    for lane in lanes {
        mix(&mut hash, lane);
    }
    let (words, rest) = rest.as_chunks::<8>();
    for word in words {
        mix(&mut hash, u64::from_le_bytes(*word));
    }
    if !rest.is_empty() {
        let mut word = [0u8; 8];
        word[..rest.len()].copy_from_slice(rest);
        mix(&mut hash, u64::from_le_bytes(word));
    }
    // the final avalanche
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xff51_afd7_ed55_8ccd);
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    hash ^ (hash >> 33)
}

/// The hash of all the RAM.
fn ram_hash(ram: &[&[u8; BANK]]) -> u64 {
    ram.iter()
        .fold(0, |hash: u64, bank| (hash.rotate_left(5) ^ hash_of(&bank[..])).wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

impl History {
    fn new() -> Self {
        Self {
            versions: VecDeque::new(),
            unpacked: None,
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
            packed: true,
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
        let mut data = self.versions[key].data();
        for version in self.versions.range(key + 1..=index) {
            let difference = version.data();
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

    /// Take out the versions of the checkpoints after `keep` (all of them when `None`): the
    /// history of the checkpoints from `first` on (the first taken out), its oldest version whole
    /// (it needs none of the versions kept here). What is kept ends with `keep`'s bytes.
    fn split_off(&mut self, keep: Option<u64>, first: u64) -> History {
        self.pack();
        if self.versions.is_empty() {
            return History::new();
        }
        let start = self.at(first);
        let kept = keep.map_or(0, |keep| self.versions.partition_point(|v| v.checkpoint <= keep));
        let kept_latest = if kept > 0 { self.decode(kept - 1) } else { Vec::new() };
        let mut versions = self.versions.split_off(kept);
        let latest = if versions.is_empty() {
            start.clone()
        } else {
            std::mem::take(&mut self.latest)
        };
        // its oldest version whole: the bytes at `first`
        let whole = Version {
            checkpoint: first,
            key: true,
            len: start.len(),
            hash: hash_of(&start),
            bytes: lz4_flex::compress_prepend_size(&start),
            packed: true,
        };
        match versions.front_mut() {
            Some(front) if front.checkpoint == first => *front = whole,
            _ => versions.push_front(whole),
        }
        self.latest = kept_latest;
        History { versions, unpacked: None, latest }
    }

    /// Put `other`'s versions after these (its checkpoints come after: its oldest version is
    /// whole, see [`Self::split_off`]).
    fn append(&mut self, mut other: History) {
        self.pack();
        other.pack();
        if other.versions.is_empty() {
            return;
        }
        debug_assert!(other.versions.front().is_some_and(|v| v.key));
        self.versions.extend(other.versions);
        self.latest = other.latest;
    }

    /// Forget what only the checkpoints before `checkpoint` need: the version in use at
    /// `checkpoint` becomes the oldest, whole. The bytes freed (it can be fewer than none: a
    /// difference made whole grows).
    fn forget_before(&mut self, checkpoint: u64) -> isize {
        let mut freed = self.pack();
        while self.versions.len() >= 2 && self.versions[1].checkpoint <= checkpoint {
            let data = self.decode(1);
            let old = self.versions.pop_front().expect("two versions");
            let next = self.versions.front_mut().expect("one left");
            freed += (old.bytes.len() + next.bytes.len()) as isize;
            next.key = true;
            next.packed = true;
            next.bytes = lz4_flex::compress_prepend_size(&data);
            freed -= next.bytes.len() as isize;
        }
        freed
    }

    /// Each version's bytes, the oldest first, with the checkpoint that kept it: decoded in one
    /// pass (a difference applied to the bytes before).
    fn walk(&self, mut each: impl FnMut(u64, &[u8])) {
        let mut data = Vec::new();
        for (index, version) in self.versions.iter().enumerate() {
            if version.key {
                data = version.data();
            } else {
                self.apply(index, &mut data);
            }
            each(version.checkpoint, &data);
        }
    }

    /// Apply version `index`, a difference, to `data` (the bytes of the version before).
    fn apply(&self, index: usize, data: &mut Vec<u8>) {
        let version = &self.versions[index];
        let difference = version.data();
        data.resize(data.len().max(difference.len()), 0);
        xor_into(data, &difference);
        data.truncate(version.len);
    }

    /// The bytes at checkpoint `checkpoint` are no longer needed (it was made light): its
    /// version, if it has one, folds into checkpoint `next`'s (the one after it), so that the
    /// bytes at `next` and after are the same. The bytes freed.
    fn fold_into_next(&mut self, checkpoint: u64, next: u64) -> isize {
        // the version folded into last time is done with when this is another
        let mut freed = if self.unpacked != Some(checkpoint) { self.pack() } else { 0 };
        let Ok(index) = self.versions.binary_search_by_key(&checkpoint, |v| v.checkpoint) else {
            return freed;
        };
        if self.versions.get(index + 1).is_none_or(|v| v.checkpoint != next) {
            // no change at `next`: these bytes are its own
            self.versions[index].checkpoint = next;
            if self.unpacked == Some(checkpoint) {
                self.unpacked = Some(next);
            }
            return freed;
        }
        freed += self.versions[index].bytes.len() as isize;
        if self.unpacked == Some(checkpoint) {
            self.unpacked = None;
        }
        if !self.versions[index + 1].key {
            // a difference with the version folded: made one with the version before it (the
            // two differences together: the bytes before XOR the bytes after, each zero-padded),
            // or whole when the folded one is (its bytes with the difference applied). One
            // version decoded, whatever the way back to a whole one: the bytes folded into are
            // kept unpacked, for the next fold (the checkpoints of a second folded one after the
            // other into the next), and packed once that is done.
            let whole = self.versions[index].key;
            let mut data = self.versions[index].take_data();
            let difference = self.versions[index + 1].data();
            data.resize(data.len().max(difference.len()), 0);
            xor_into(&mut data, &difference);
            if whole {
                data.truncate(self.versions[index + 1].len);
            }
            let next = &mut self.versions[index + 1];
            next.key = whole;
            freed += next.bytes.len() as isize - data.len() as isize;
            next.bytes = data;
            next.packed = false;
            self.unpacked = Some(next.checkpoint);
        }
        self.versions.remove(index);
        freed
    }

    /// Pack the version not packed, if there is one: the bytes freed (fewer than none).
    fn pack(&mut self) -> isize {
        let Some(checkpoint) = self.unpacked.take() else { return 0 };
        let Ok(index) = self.versions.binary_search_by_key(&checkpoint, |v| v.checkpoint) else {
            return 0;
        };
        let version = &mut self.versions[index];
        if version.packed {
            return 0;
        }
        let before = version.bytes.len() as isize;
        version.bytes = lz4_flex::compress_prepend_size(&version.bytes);
        version.packed = true;
        before - version.bytes.len() as isize
    }
}

/// What a device keeps: its registers, and its memory by 16K (see
/// [`DeviceState::memory`](bemu_chips::expansion_port::DeviceState::memory)).
struct DeviceHistory {
    code: [u8; 4],
    registers: History,
    memory: Vec<History>,
}

impl DeviceHistory {
    fn split_off(&mut self, keep: Option<u64>, first: u64) -> DeviceHistory {
        DeviceHistory {
            code: self.code,
            registers: self.registers.split_off(keep, first),
            memory: self.memory.iter_mut().map(|history| history.split_off(keep, first)).collect(),
        }
    }

    fn append(&mut self, other: DeviceHistory) {
        self.registers.append(other.registers);
        for (mine, other) in self.memory.iter_mut().zip(other.memory) {
            mine.append(other);
        }
    }
}

/// A checkpoint: the machine at a T-state, its bytes kept by the histories.
struct Checkpoint {
    id: u64,
    t_state: usize,
    /// The FDC's changes to the discs then ([`bemu_chips::fdc::Fdc::disc_writes`]): the discs
    /// kept with it are put back when the machine's differ.
    disc_writes: u64,
    /// The changes the cards had made to the host's files then
    /// ([`Motherboard::host_writes`]): a replay over one is refused.
    host_writes: u64,
    /// The RAM was as the run before left it (the host changed none of it): the checkpoint
    /// may be made light.
    ram_as_run: bool,
    /// Its RAM not kept (the chips' and cards' state only): a replay passes it, never starts
    /// from it.
    light: bool,
    /// The addresses the CPU used from it to the next checkpoint keeping its RAM (the light ones
    /// between folded in), packed: a search of the past leaves out the stretches where no
    /// breakpoint could stop. `None`: not known (the newest, or maps not kept then).
    maps: Option<Vec<u8>>,
    /// What happened there ([`marks`]).
    marks: u8,
}

impl Checkpoint {
    /// What it takes besides its histories' versions.
    fn bytes(&self) -> usize {
        CHECKPOINT_BYTES + self.maps.as_ref().map_or(0, Vec::len)
    }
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
    /// Each drive's disc, as an extended DSK image (none: no disc, or an HFE one, whose cells
    /// such an image leaves out), kept when the FDC changed the discs.
    discs: [History; 2],
    /// The FDC's changes to the discs when they were last kept.
    discs_kept_at: Option<u64>,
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
    /// Where the last run ended, the hash of the RAM then and of the board ([`Self::ran`]).
    run_end: Option<(usize, u64, u64)>,
    /// Where breakpoints stopped the machine ([`marks`]).
    stops: std::collections::BTreeSet<usize>,
    /// The bookmarks ([`marks`]).
    pins: Vec<marks::Pin>,
    /// What the monitor showed (see [`pictures`]).
    pictures: pictures::Pictures,
    /// The furthest the machine went (the present, or the future a step back left): a seek
    /// goes up to there.
    present: usize,
    /// The checkpoints up to this T-state were thinned ([`Self::thin`]).
    thinned_until: usize,
    /// The maps the thinning merges into, unpacked: the checkpoint's id, the hash of its maps
    /// as packed (what tells they are still these) and the maps. A demo uses the same addresses
    /// frame after frame: the merge then adds nothing, and nothing is packed again.
    merging: Option<(u64, u64, AccessMaps)>,
    /// [`RECENT_T_STATES`] and [`SPARSE_T_STATES`] (see [`Self::set_thinning`]).
    recent: usize,
    sparse: usize,
    /// Machines met by the seeks, taken whole: where the next ones start, near what is looked at
    /// (see [`images`]).
    images: RefCell<images::Images>,
    /// Where the timeline last left the machine (a run's end, a seek): its T-state and hash. A
    /// machine found otherwise was changed by the host since (see [`Self::edited`]).
    left: Cell<Option<(usize, u64)>>,
    /// Running in the past replays the future kept (see [`replay`]).
    replay: Cell<Option<replay::Replay>>,
    /// The tree of the past: every segment, those of the path the checkpoints above are of
    /// (from a root to [`Self::leaf`]) and the others, kept apart (see [`tree`]).
    segments: Vec<tree::Segment>,
    /// The segment the newest checkpoint is of: the end of the path.
    leaf: u32,
    next_segment: u32,
    /// Counts the visits of branches (see [`tree`]).
    visits: u64,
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
            discs: [History::new(), History::new()],
            discs_kept_at: None,
            identity: None,
            next_id: 0,
            budget,
            bytes: 0,
            lead_in: 0,
            run_end: None,
            stops: std::collections::BTreeSet::new(),
            pins: Vec::new(),
            pictures: pictures::Pictures::default(),
            present: 0,
            thinned_until: 0,
            merging: None,
            recent: RECENT_T_STATES,
            sparse: SPARSE_T_STATES,
            images: RefCell::new(images::Images::default()),
            left: Cell::new(None),
            replay: Cell::new(None),
            segments: Vec::new(),
            leaf: 0,
            next_segment: 0,
            visits: 0,
        }
    }

    /// [`Self::new`], for a host that shows the picture of the time gone to: a seek replays from
    /// two frames before it. The monitor takes the first VSYNC it meets as a frame's start
    /// (`AnyMonitor::resync`), so one whole frame is drawn before the one the machine stops in,
    /// which is what shows under the beam.
    pub fn drawn(budget: usize) -> Self {
        let mut timeline = Self::new(budget);
        timeline.set_lead_in(2 * FRAME_T_STATES);
        timeline
    }

    /// Keep the RAM of every checkpoint of the last `recent` T-states, and beyond once in
    /// `sparse` T-states at most (`sparse` 0: every checkpoint keeps it).
    pub fn set_thinning(&mut self, recent: usize, sparse: usize) {
        (self.recent, self.sparse) = (recent, sparse);
    }

    /// Forget the past (another machine, other media: it cannot be run again).
    pub fn clear(&mut self) {
        self.checkpoints.clear();
        self.banks.clear();
        self.board = History::new();
        self.devices.clear();
        self.discs = [History::new(), History::new()];
        self.discs_kept_at = None;
        self.identity = None;
        self.bytes = 0;
        self.run_end = None;
        self.stops.clear();
        self.pins.clear();
        self.pictures.clear();
        self.present = 0;
        self.thinned_until = 0;
        self.merging = None;
        self.images.borrow_mut().clear();
        self.left.set(None);
        self.replay.set(None);
        self.segments.clear();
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

    /// Count again the memory taken (after a branch was taken out or put in).
    fn recount(&mut self) {
        let histories: usize = self
            .banks
            .iter()
            .chain(std::iter::once(&self.board))
            .chain(self.discs.iter())
            .chain(self.devices.iter().flat_map(|device| std::iter::once(&device.registers).chain(&device.memory)))
            .map(History::bytes)
            .sum();
        self.bytes = histories + self.checkpoints.iter().map(Checkpoint::bytes).sum::<usize>() + self.pictures.bytes();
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

    /// How far forward a seek goes: the furthest the machine ran (a step back leaves that
    /// future reachable until the machine runs again).
    pub fn newest_t_state(&self) -> Option<usize> {
        self.checkpoints.back().map(|c| c.t_state.max(self.present))
    }

    /// The checkpoints that keep their RAM (the others are light).
    pub fn whole_len(&self) -> usize {
        self.checkpoints.iter().filter(|c| !c.light).count()
    }

    /// The machine ended a run (a frame, a step): what the host changes before the next one is
    /// seen by [`Self::record`]. Without it, no checkpoint is ever made light.
    pub fn ran(&mut self, machine: &Motherboard) {
        if self.identity != Some(machine.host_identity()) {
            return;
        }
        let t_state = machine.t_state_counter().value();
        let (ram, board) = (ram_hash(&machine.ram_banks()), hash_of(&machine.save_state()));
        self.run_end = Some((t_state, ram, board));
        self.present = self.present.max(t_state);
        // (as `note_left`, the hashes made once)
        self.left.set(Some((t_state, Self::machine_hash_with(machine, board, ram))));
    }

    fn histories_mut(&mut self) -> impl Iterator<Item = &mut History> {
        self.banks
            .iter_mut()
            .chain(std::iter::once(&mut self.board))
            .chain(self.discs.iter_mut())
            .chain(self.devices.iter_mut().flat_map(|device| {
                std::iter::once(&mut device.registers).chain(device.memory.iter_mut())
            }))
    }

    /// A checkpoint of `machine` as it is, about to run: what comes after it in the timeline (a
    /// future left by going back) is forgotten, the machine runs another one now. Another
    /// machine, or one the host changed (a model, a ROM, a disc, a card, a reset), starts the
    /// past again.
    pub fn record(&mut self, machine: &mut Motherboard) {
        self.record_marked(machine, 0);
    }

    /// [`Self::record`], the checkpoint marked `marks` besides what it sees itself.
    pub(crate) fn record_marked(&mut self, machine: &mut Motherboard, mut marks: u8) {
        // the addresses used since the last checkpoint: its stretch's maps (kept from now on)
        let taken = if machine.keeps_access_maps() {
            machine.take_access_maps()
        } else {
            machine.keep_access_maps(true);
            None
        };
        if self.replay.take().is_some() {
            machine.set_replaying(false);
        }
        let machine: &Motherboard = machine;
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
        let board = machine.save_state();
        let run_end = self.run_end.take();
        let ram_as_run = run_end.is_some_and(|(at, hash, _)| at == t_state && hash == ram_hash(&ram));
        if run_end.is_some_and(|(_, _, board_hash)| !ram_as_run || board_hash != hash_of(&board)) {
            marks |= marks::EDIT;
        }
        // a run from the past: the future kept goes to a branch of its own, another starts here
        if self.checkpoints.back().is_some_and(|c| c.t_state >= t_state) {
            self.fork_at(t_state);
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
            self.start_tree(t_state);
        }
        self.end_stretch(taken);
        let id = self.next_id;
        self.next_id += 1;
        let mut added = 0;
        for (history, bank) in self.banks.iter_mut().zip(ram) {
            added += history.store(id, bank);
        }
        added += self.board.store(id, &board);
        for (kept, device) in self.devices.iter_mut().zip(&devices) {
            added += kept.registers.store(id, &device.save_registers());
            if let Some(memory) = device.memory() {
                for (history, bank) in kept.memory.iter_mut().zip(memory.chunks(BANK)) {
                    added += history.store(id, bank);
                }
            }
        }
        let writes = machine.fdc().disc_writes();
        if self.checkpoints.back().is_some_and(|c| c.disc_writes != writes) {
            marks |= marks::DISC;
        }
        if self.discs_kept_at != Some(writes) {
            for (history, drive) in self.discs.iter_mut().zip([FdcDrive::A, FdcDrive::B]) {
                let image = machine.fdc().image(drive).filter(|image| !image.is_bitstream());
                added += history.store(id, &image.map(|image| image.to_bytes()).unwrap_or_default());
            }
            self.discs_kept_at = Some(writes);
        }
        self.count(added);
        self.bytes += CHECKPOINT_BYTES;
        self.checkpoints.push_back(Checkpoint {
            id,
            t_state,
            disc_writes: machine.fdc().disc_writes(),
            host_writes: machine.host_writes(),
            ram_as_run,
            light: false,
            maps: None,
            marks,
        });
        self.present = t_state;
        self.thin();
        self.keep_to_budget();
    }

    /// The newest checkpoint's stretch ends: its maps are those `taken` (the addresses used
    /// since the T-state they come with), when they cover it. After a step back, the stretch is
    /// one the machine ran already: what was used then is kept too (a superset never leaves out
    /// a stretch where a breakpoint stops).
    fn end_stretch(&mut self, taken: Option<(usize, AccessMaps)>) {
        let Some(back) = self.checkpoints.back_mut() else { return };
        let before = back.bytes();
        back.maps = match (taken, back.maps.take()) {
            (Some((since, maps)), _) if since <= back.t_state => Some(pack_maps(&maps)),
            (Some((_, mut maps)), Some(kept)) => {
                maps.union(&unpack_maps(&kept));
                Some(pack_maps(&maps))
            }
            _ => None,
        };
        let after = back.bytes();
        self.count(after as isize - before as isize);
    }

    /// Make light the checkpoints older than [`RECENT_T_STATES`] (since the last time) that
    /// come less than [`SPARSE_T_STATES`] after the last one keeping its RAM, when the host did
    /// not change their RAM: a replay from the one before gives it again.
    fn thin(&mut self) {
        let Some(newest) = self.checkpoints.back().map(|c| c.t_state) else { return };
        let cutoff = newest.saturating_sub(self.recent);
        if cutoff <= self.thinned_until {
            return;
        }
        // never the oldest (a replay starts there) nor the newest
        let start = self.checkpoints.partition_point(|c| c.t_state <= self.thinned_until).max(1);
        let mut whole = (0..start).rev().find(|&i| !self.checkpoints[i].light).unwrap_or(0);
        let mut whole_at = self.checkpoints[whole].t_state;
        let mut freed = 0;
        for index in start..self.checkpoints.len() - 1 {
            let checkpoint = &self.checkpoints[index];
            if checkpoint.t_state > cutoff {
                break;
            }
            if checkpoint.light {
                continue;
            }
            if checkpoint.ram_as_run && checkpoint.t_state - whole_at < self.sparse {
                let (id, next) = (checkpoint.id, self.checkpoints[index + 1].id);
                for bank in &mut self.banks {
                    freed += bank.fold_into_next(id, next);
                }
                // its stretch's maps go to the checkpoint a replay of it starts from
                let maps = self.checkpoints[index].maps.take();
                let before = self.checkpoints[whole].bytes() + maps.as_ref().map_or(0, Vec::len);
                let whole_id = self.checkpoints[whole].id;
                let merged = match (self.checkpoints[whole].maps.take(), maps) {
                    (Some(kept), Some(maps)) => {
                        let mut merging = match self.merging.take() {
                            Some((id, hash, merging)) if id == whole_id && hash == hash_of(&kept) => merging,
                            _ => unpack_maps(&kept),
                        };
                        let packed = if merging.union(&unpack_maps(&maps)) { pack_maps(&merging) } else { kept };
                        self.merging = Some((whole_id, hash_of(&packed), merging));
                        Some(packed)
                    }
                    _ => None,
                };
                self.checkpoints[whole].maps = merged;
                freed += before as isize - self.checkpoints[whole].bytes() as isize;
                self.checkpoints[index].light = true;
            } else {
                whole = index;
                whole_at = checkpoint.t_state;
            }
        }
        self.thinned_until = cutoff;
        self.count(-freed);
    }

    /// Forget the oldest checkpoints beyond the budget (the newest is always kept), and the
    /// light ones left first: the oldest keeps its RAM.
    fn keep_to_budget(&mut self) {
        let len = (self.checkpoints.len(), self.segments.len());
        self.keep_branches_to_budget();
        while self.checkpoints.len() > 1 && (self.bytes > self.budget || self.checkpoints[0].light) {
            let checkpoint = self.checkpoints.pop_front().expect("two");
            self.bytes -= checkpoint.bytes();
            let now_oldest = self.checkpoints[0].id;
            let freed: isize = self.histories_mut().map(|h| h.forget_before(now_oldest)).sum();
            self.count(-freed);
            self.images.borrow_mut().forget_before(self.checkpoints[0].t_state);
        }
        if len != (self.checkpoints.len(), self.segments.len()) {
            self.forget_lost_pins();
            let oldest = self.checkpoints[0].t_state;
            self.stops = self.stops.split_off(&oldest);
            let freed = self.pictures.forget_before(oldest);
            self.count(-(freed as isize));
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
        self.restore_discs(index, machine)?;
        // a light checkpoint is passed by a replay: the RAM is the replay's
        if !self.checkpoints[index].light {
            for (history, bank) in self.banks.iter().zip(machine.ram_banks_mut()) {
                history.restore_into(id, bank);
            }
        }
        Ok(())
    }

    /// The discs as checkpoint `index` kept them, when the machine's differ (a replay passing a
    /// checkpoint wrote them as then: kept).
    fn restore_discs(&self, index: usize, machine: &mut Motherboard) -> Result<(), String> {
        let (id, writes) = (self.checkpoints[index].id, self.checkpoints[index].disc_writes);
        if machine.fdc().disc_writes() != writes {
            for (history, drive) in self.discs.iter().zip([FdcDrive::A, FdcDrive::B]) {
                let bytes = history.at(id);
                if bytes.is_empty() {
                    continue;
                }
                let image = DiscImage::from_bytes(&bytes)?;
                machine.fdc_mut().put_back_disc(drive, image, writes);
            }
            machine.fdc_mut().set_disc_writes(writes);
        }
        Ok(())
    }

    /// The index of the checkpoint `id`, when kept.
    fn index_of(&self, id: u64) -> Option<usize> {
        self.checkpoints.binary_search_by_key(&id, |c| c.id).ok()
    }

    /// The index of the newest checkpoint at or before `t_state`.
    fn checkpoint_at_or_before(&self, t_state: usize) -> Option<usize> {
        self.checkpoints.partition_point(|c| c.t_state <= t_state).checked_sub(1)
    }

    /// The newest checkpoint keeping its RAM at or before `t_state`: where a replay to
    /// `t_state` starts.
    fn whole_before(&self, t_state: usize) -> Option<usize> {
        let index = self
            .checkpoints
            .partition_point(|c| c.t_state <= t_state)
            .checked_sub(1)?;
        (0..=index).rev().find(|&i| !self.checkpoints[i].light)
    }

    /// Where a [`Self::seek`] to `t_state` starts: a lead-in before it when kept (the picture
    /// drawn whole again), from a checkpoint or an image.
    fn seek_start(&self, t_state: usize) -> Option<(usize, search::Start)> {
        self.start_at_or_before(t_state.saturating_sub(self.lead_in))
            .or_else(|| self.start_at_or_before(t_state))
    }

    /// A seek replaying `machine` at `now` keeps it (see [`images`]) at the first instruction
    /// start of each frame, unless kept already, a checkpoint keeping its RAM is there, or the
    /// discs were written since the checkpoint before (the image would need them).
    fn keep_image(&self, machine: &Motherboard, now: usize) {
        let Some(index) = self.checkpoint_at_or_before(now) else { return };
        let checkpoint = &self.checkpoints[index];
        if (checkpoint.t_state == now && !checkpoint.light)
            || machine.fdc().disc_writes() != checkpoint.disc_writes
        {
            return;
        }
        let grid = now / images::IMAGE_EVERY * images::IMAGE_EVERY;
        let mut images = self.images.borrow_mut();
        if !images.has_between(grid, grid + images::IMAGE_EVERY) {
            images.take(machine, checkpoint.id);
        }
    }

    /// The machine, restored as checkpoint `index` kept it, run to `end`: the checkpoints it
    /// passes are restored on its way (what the host changed there, the light ones' chips);
    /// `visit` sees it at each instruction start before `end`.
    fn run_through(
        &self,
        machine: &mut Motherboard,
        mut index: usize,
        end: usize,
        step: &mut dyn FnMut(&mut Motherboard),
        visit: &mut dyn FnMut(&Motherboard, usize),
    ) -> Result<(), String> {
        loop {
            let now = machine.t_state_counter().value();
            let next = self.checkpoints.get(index + 1).filter(|next| next.t_state <= end);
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
            if now >= end {
                return Ok(());
            }
            visit(machine, now);
            step(machine);
        }
    }

    /// What a seek to `t_state` cannot do as the machine did: an HFE disc it reads was written
    /// since (its cells are not kept with the past).
    pub fn replay_note(&self, machine: &Motherboard, t_state: usize) -> Option<String> {
        let start = &self.checkpoints[self.seek_start(t_state)?.1.index()];
        let hfe = [FdcDrive::A, FdcDrive::B]
            .into_iter()
            .any(|drive| machine.fdc().image(drive).is_some_and(|image| image.is_bitstream()));
        (hfe && start.disc_writes != machine.fdc().disc_writes()).then(|| {
            "the HFE disc was written since: a replay reads what is on it now".to_owned()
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
        let (start_t, start) = self.seek_start(t_state).ok_or_else(|| NOT_KEPT.to_owned())?;
        let index = start.index();
        self.no_host_writes(machine, index, t_state)?;
        self.stop_replay(machine);
        self.restore_start(start, machine)?;
        // the machine kept a frame apart on the way: the next seeks near it start there
        let mut next_image = (start_t / images::IMAGE_EVERY + 1) * images::IMAGE_EVERY;
        Self::replaying(machine, |machine| {
            self.run_through(machine, index, t_state, step, &mut |machine, now| {
                if now >= next_image {
                    self.keep_image(machine, now);
                    next_image = (now / images::IMAGE_EVERY + 1) * images::IMAGE_EVERY;
                }
            })
        })?;
        self.note_left(machine);
        Ok(())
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
    /// machine about to run that instruction, the one before it just run), searched back from
    /// checkpoint to checkpoint.
    /// The machine is left anywhere: [`Self::seek`] then.
    pub fn last_before(
        &self,
        machine: &mut Motherboard,
        before: usize,
        step: &mut dyn FnMut(&mut Motherboard),
        test: &mut dyn FnMut(&Motherboard) -> bool,
    ) -> Result<Option<usize>, String> {
        let mut search = self.search_back(before);
        loop {
            if let Some(found) = self.search_more(&mut search, machine, step, test, None, usize::MAX)? {
                return Ok(found);
            }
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
