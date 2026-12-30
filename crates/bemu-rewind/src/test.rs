use super::*;

fn step(machine: &mut Motherboard) {
    machine.execute_next_opcode_no_video();
}

fn now(machine: &Motherboard) -> usize {
    machine.t_state_counter().value()
}

/// Run `machine` a frame's time, a checkpoint first, its end told.
fn run_frame(timeline: &mut Timeline, machine: &mut Motherboard) {
    timeline.record(machine);
    let end = now(machine) + FRAME_T_STATES;
    while now(machine) < end {
        step(machine);
    }
    timeline.ran(machine);
}

/// Run `frames` frames, the machine seen (T-state, hash) at an instruction deep in each.
fn run_seen(timeline: &mut Timeline, machine: &mut Motherboard, frames: usize) -> Vec<(usize, u64)> {
    let mut seen = Vec::new();
    for _ in 0..frames {
        timeline.record(machine);
        let end = now(machine) + FRAME_T_STATES;
        let mut count = 0;
        while now(machine) < end {
            if count == 1234 {
                seen.push((now(machine), machine.state_hash()));
            }
            step(machine);
            count += 1;
        }
        timeline.ran(machine);
    }
    seen
}

/// A timeline thinned after 20 frames, its RAM kept once in 5 frames beyond.
fn thinned() -> Timeline {
    let mut timeline = Timeline::default();
    timeline.set_thinning(20 * FRAME_T_STATES, 5 * FRAME_T_STATES);
    timeline
}

/// The older past keeps the RAM of a checkpoint in five: it takes less, and every instruction
/// of it comes back the same.
#[test]
fn the_older_past_is_thinner_and_comes_back_the_same() {
    let (mut machine, mut whole) = (Motherboard::default(), Motherboard::default());
    let mut timeline = thinned();
    let mut kept_whole = Timeline::default();
    let seen = run_seen(&mut timeline, &mut machine, 80);
    for _ in 0..80 {
        run_frame(&mut kept_whole, &mut whole);
    }
    assert_eq!(machine.state_hash(), whole.state_hash());
    let light = timeline.len() - timeline.whole_len();
    assert!(light >= 40, "{light} light of {}", timeline.len());
    assert!(timeline.checkpoints.iter().take(55).skip(1).filter(|c| !c.light).count() <= 12);
    assert!(
        timeline.bytes() < kept_whole.bytes(),
        "{} bytes thinned, {} whole",
        timeline.bytes(),
        kept_whole.bytes()
    );
    let end = (now(&machine), machine.state_hash());
    for &(t_state, hash) in seen.iter().rev() {
        timeline.seek(&mut machine, t_state, &mut step).unwrap();
        assert_eq!(machine.state_hash(), hash, "at T-state {t_state}");
    }
    timeline.seek(&mut machine, end.0, &mut step).unwrap();
    assert_eq!(machine.state_hash(), end.1);
}

/// A step back of a frame in the thinned past, and a search back over it, find what the
/// machine was.
#[test]
fn a_step_back_in_the_thinned_past() {
    let mut machine = Motherboard::default();
    let mut timeline = thinned();
    let seen = run_seen(&mut timeline, &mut machine, 60);
    let (target, hash) = seen[12];
    timeline.seek(&mut machine, target, &mut step).unwrap();
    timeline.step_back(&mut machine, Grain::Frame, &mut step).unwrap();
    timeline.seek(&mut machine, target - FRAME_T_STATES, &mut step).unwrap();
    let back = (now(&machine), machine.state_hash());
    timeline.seek(&mut machine, target, &mut step).unwrap();
    assert_eq!(machine.state_hash(), hash);
    // the last instruction start before the target where the PC was what it is a frame back
    let pc = {
        timeline.seek(&mut machine, back.0, &mut step).unwrap();
        machine.pc()
    };
    let found = timeline
        .last_before(&mut machine, target, &mut step, &mut |m: &Motherboard| m.pc() == pc)
        .unwrap()
        .unwrap();
    assert!(found >= back.0 && found < target, "{found}");
}

/// A poke while the machine stood still keeps the RAM of the checkpoint after it, however old;
/// keys pressed do not (the chips' state is kept), and both come back.
#[test]
fn what_the_host_changed_comes_back_from_the_thinned_past() {
    let mut machine = Motherboard::default();
    let mut timeline = thinned();
    let mut seen = run_seen(&mut timeline, &mut machine, 10);
    machine.write_byte(0x4000, 0x77);
    let poked = now(&machine);
    seen.extend(run_seen(&mut timeline, &mut machine, 2));
    machine
        .keyboard_mut()
        .set_pressed(bemu_input::keyboard::CpcKey::Space, true);
    let pressed = now(&machine);
    seen.extend(run_seen(&mut timeline, &mut machine, 60));
    let at = |t: usize| timeline.checkpoints.iter().find(|c| c.t_state == t).unwrap();
    assert!(!at(poked).light, "the poke's checkpoint keeps its RAM");
    assert!(!at(poked).ram_as_run);
    assert!(at(pressed).ram_as_run);
    assert!(at(pressed).light, "the key's checkpoint is light");
    for &(t_state, hash) in seen.iter().rev() {
        timeline.seek(&mut machine, t_state, &mut step).unwrap();
        assert_eq!(machine.state_hash(), hash, "at T-state {t_state}");
    }
}

/// Without the ends of the runs told, no checkpoint is made light.
#[test]
fn no_run_end_told_no_checkpoint_made_light() {
    let mut machine = Motherboard::default();
    let mut timeline = thinned();
    for _ in 0..60 {
        timeline.record(&mut machine);
        let end = now(&machine) + FRAME_T_STATES;
        while now(&machine) < end {
            step(&mut machine);
        }
    }
    assert_eq!(timeline.whole_len(), timeline.len());
}

/// Folding versions into the next: the bytes left at each checkpoint still kept are the same.
#[test]
fn a_folded_history_keeps_the_bytes_of_the_others() {
    let mut history = History::new();
    let mut bank = [0u8; BANK];
    let mut kept = Vec::new();
    for id in 0..100u64 {
        if id % 5 != 2 {
            for i in 0..16 {
                let at = (id as usize * 911 + i * 37) % BANK;
                bank[at] = bank[at].wrapping_add(id as u8 + 3);
            }
        }
        history.store(id, &bank);
        kept.push(bank);
    }
    // fold all but one in four (keys among them)
    let mut bytes = history.bytes() as isize;
    for id in 1..99u64 {
        if id % 4 != 0 {
            bytes -= history.fold_into_next(id, id + 1);
        }
    }
    assert_eq!(history.bytes() as isize, bytes);
    assert!(history.versions[0].key);
    for (id, bank) in kept.iter().enumerate() {
        if id % 4 == 0 || id == 99 {
            assert_eq!(history.at(id as u64), bank, "version {id}");
        }
    }
}

/// Folded versions of changing lengths (a card's registers): those kept come back the same,
/// folded one after the other into the next, keys and differences alike.
#[test]
fn a_folded_history_of_changing_lengths() {
    let mut history = History::new();
    let mut kept = Vec::new();
    for id in 0..80u64 {
        let len = 20 + (id as usize * 7) % 13;
        let data: Vec<u8> = (0..len).map(|i| (i as u64 * 31 + id * 17) as u8 | 1).collect();
        history.store(id, &data);
        kept.push(data);
    }
    // a run of versions folded one into the next (the folded one each time the one before)
    for id in 3..40u64 {
        history.fold_into_next(id, id + 1);
    }
    for id in (45..79u64).step_by(2) {
        history.fold_into_next(id, id + 1);
    }
    for (id, data) in kept.iter().enumerate() {
        if id < 3 || id == 40 || (id >= 41 && (id < 45 || id % 2 == 0 || id == 79)) {
            assert_eq!(&history.at(id as u64), data, "version {id}");
        }
    }
}

/// The hash tells apart banks a byte apart, wherever it is.
#[test]
fn the_hash_sees_one_byte() {
    let bank = [0u8; BANK];
    let base = hash_of(&bank);
    let mut seen = std::collections::HashSet::new();
    for at in 0..BANK {
        let mut other = bank;
        other[at] = 1;
        let hash = hash_of(&other);
        assert_ne!(hash, base);
        assert!(seen.insert(hash), "at {at}");
    }
    assert_ne!(hash_of(&[1, 2, 3]), hash_of(&[1, 2, 3, 0]));
    // two words swapped (each in its own lane), and the bytes past the last whole block
    let mut swapped = bank;
    swapped[0] = 1;
    let mut other = bank;
    other[8] = 1;
    assert_ne!(hash_of(&swapped), hash_of(&other));
    assert_ne!(hash_of(&swapped[..40]), hash_of(&other[..40]));
    assert_ne!(hash_of(&bank[..37]), hash_of(&swapped[..37]));
    let mut tail = [0u8; 37];
    tail[36] = 1;
    assert_ne!(hash_of(&[0u8; 37]), hash_of(&tail));
}

#[test]
fn a_bank_comes_back_as_each_version_kept() {
    let mut history = History::new();
    let mut bank = [0u8; BANK];
    let mut kept = Vec::new();
    for id in 0..100u64 {
        // a few bytes changed each time, some times none
        if id % 7 != 3 {
            for i in 0..16 {
                let at = (id as usize * 997 + i * 131) % BANK;
                bank[at] = bank[at].wrapping_add(id as u8 + 1);
            }
        }
        history.store(id, &bank);
        kept.push(bank);
    }
    for (id, bank) in kept.iter().enumerate() {
        assert_eq!(history.at(id as u64), bank, "version {id}");
    }
    history.forget_before(60);
    assert!(history.versions[0].key);
    for (id, bank) in kept.iter().enumerate().skip(60) {
        assert_eq!(history.at(id as u64), bank, "version {id} after forgetting");
    }
    // split after 80: each side gives its banks, the tail on its own; put back, all again
    let tail = history.split_off(Some(80), 81);
    assert_eq!(history.latest, kept[80]);
    assert!(tail.versions[0].key && tail.versions[0].checkpoint == 81);
    for (id, bank) in kept.iter().enumerate().skip(81) {
        assert_eq!(tail.at(id as u64), bank, "version {id} of the tail");
    }
    history.append(tail);
    for (id, bank) in kept.iter().enumerate().skip(60) {
        assert_eq!(history.at(id as u64), bank, "version {id} put back");
    }
    // a split where no version starts (id 3 kept none): the tail starts whole there
    let mut history = History::new();
    for (id, bank) in kept.iter().enumerate().take(10) {
        history.store(id as u64, bank);
    }
    let tail = history.split_off(Some(2), 3);
    assert_eq!(tail.at(3), kept[3]);
    assert_eq!(tail.at(9), kept[9]);
    assert_eq!(history.latest, kept[2]);
}

/// Any instruction start since the oldest checkpoint is reached again: the same machine, its
/// RAM too.
#[test]
fn a_seek_finds_the_machine_as_it_was() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut seen = Vec::new();
    for frame in 0..120 {
        timeline.record(&mut machine);
        let end = now(&machine) + FRAME_T_STATES;
        let mut count = 0;
        while now(&machine) < end {
            // some instructions of the frames: on the checkpoint, the first, deep in the frame
            if frame % 10 == 9 && (count == 0 || count == 1 || count == 4321) {
                seen.push((now(&machine), machine.state_hash()));
            }
            step(&mut machine);
            count += 1;
        }
    }
    let end = (now(&machine), machine.state_hash());
    for &(t_state, hash) in seen.iter().rev() {
        timeline.seek(&mut machine, t_state, &mut step).unwrap();
        assert_eq!(now(&machine), t_state);
        assert_eq!(machine.state_hash(), hash, "at T-state {t_state}");
    }
    timeline.seek(&mut machine, end.0, &mut step).unwrap();
    assert_eq!(machine.state_hash(), end.1);
}

/// Back an instruction, a line, a frame: the start of the instruction that ran then.
#[test]
fn a_step_back_finds_the_instruction_before() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    for _ in 0..60 {
        run_frame(&mut timeline, &mut machine);
    }
    // the instruction starts of the last two frames, and the machine at each
    timeline.record(&mut machine);
    let mut starts = Vec::new();
    let end = now(&machine) + 2 * FRAME_T_STATES;
    while now(&machine) < end {
        starts.push((now(&machine), machine.state_hash()));
        step(&mut machine);
    }
    let last_before = |t: usize| *starts.iter().rev().find(|(s, _)| *s <= t).unwrap();

    let here = now(&machine);
    timeline.step_back(&mut machine, Grain::Instruction, &mut step).unwrap();
    assert_eq!((now(&machine), machine.state_hash()), *starts.last().unwrap());
    timeline.step_back(&mut machine, Grain::Instruction, &mut step).unwrap();
    assert_eq!((now(&machine), machine.state_hash()), starts[starts.len() - 2]);

    let here_now = now(&machine);
    timeline.step_back(&mut machine, Grain::Line, &mut step).unwrap();
    assert_eq!((now(&machine), machine.state_hash()), last_before(here_now - LINE_T_STATES));

    let here_now = now(&machine);
    timeline.step_back(&mut machine, Grain::Frame, &mut step).unwrap();
    assert_eq!((now(&machine), machine.state_hash()), last_before(here_now - FRAME_T_STATES));
    assert!(now(&machine) < here);
}

/// Going back further than kept is refused, the machine left where it was.
#[test]
fn a_step_back_past_the_history_is_refused() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    run_frame(&mut timeline, &mut machine);
    // one frame back: the checkpoint; two: before it
    timeline.step_back(&mut machine, Grain::Frame, &mut step).unwrap();
    let before = (now(&machine), machine.state_hash());
    assert!(timeline.step_back(&mut machine, Grain::Frame, &mut step).is_err());
    assert_eq!((now(&machine), machine.state_hash()), before);
}

/// Running on from the past forgets the future it left.
#[test]
fn running_from_the_past_forgets_the_future() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    for _ in 0..10 {
        run_frame(&mut timeline, &mut machine);
    }
    assert_eq!(timeline.len(), 10);
    let target = timeline.checkpoints[4].t_state + 1000;
    timeline.seek(&mut machine, target, &mut step).unwrap();
    // a poke: another future
    machine.write_byte(0x4000, 0x55);
    let target = now(&machine);
    timeline.record(&mut machine);
    assert_eq!(timeline.len(), 6);
    for _ in 0..3 {
        run_frame(&mut timeline, &mut machine);
    }
    let end = (now(&machine), machine.state_hash());
    timeline.seek(&mut machine, target, &mut step).unwrap();
    assert_eq!(machine.read_byte(0x4000), 0x55);
    timeline.seek(&mut machine, end.0, &mut step).unwrap();
    assert_eq!(machine.state_hash(), end.1);
}

/// Beyond its budget, a timeline forgets its oldest checkpoints; the ones kept still give the
/// machine back.
#[test]
fn a_timeline_keeps_to_its_budget() {
    let mut machine = Motherboard::default();
    // the latest bytes (the RAM's 128K whole) and some frames
    let budget = 200_000;
    let mut timeline = Timeline::new(budget);
    for _ in 0..150 {
        run_frame(&mut timeline, &mut machine);
    }
    assert!(timeline.bytes() <= budget, "{} bytes", timeline.bytes());
    assert!(timeline.len() < 150);
    let oldest = timeline.oldest_t_state().unwrap();
    assert!(timeline.seek(&mut machine, oldest - 1, &mut step).is_err());
    let end = (now(&machine), machine.state_hash());
    timeline.seek(&mut machine, oldest + 5000, &mut step).unwrap();
    timeline.seek(&mut machine, end.0, &mut step).unwrap();
    assert_eq!(machine.state_hash(), end.1);
    eprintln!(
        "{} checkpoints in {} bytes",
        timeline.len(),
        timeline.bytes()
    );
}

/// Random records, going back and budgets: the bytes counted are the bytes kept, and the oldest
/// version of each history stays whole.
#[test]
fn the_bytes_counted_are_the_bytes_kept() {
    bytes_counted_are_kept(Timeline::new(300_000));
}

/// The same, the past thinned after 10 frames (the seeks into it, the budget forgetting it).
#[test]
fn the_bytes_counted_are_the_bytes_kept_thinned() {
    let mut timeline = Timeline::new(300_000);
    timeline.set_thinning(10 * FRAME_T_STATES, 3 * FRAME_T_STATES);
    bytes_counted_are_kept(timeline);
}

fn bytes_counted_are_kept(mut timeline: Timeline) {
    let mut machine = Motherboard::default();
    // a small deterministic generator
    let mut seed = 0x2545_f491_u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for round in 0..90 {
        match random(4) {
            0 if timeline.len() > 2 => {
                let oldest = timeline.oldest_t_state().unwrap();
                let target = oldest + random(now(&machine) - oldest);
                timeline.seek(&mut machine, target, &mut step).unwrap();
                // a poke: another future
                machine.write_byte(0x4000 + round, round as u8);
            }
            1 => timeline.set_budget(180_000 + random(200_000)),
            _ => {}
        }
        run_frame(&mut timeline, &mut machine);
        let kept: usize = timeline.banks.iter().map(History::bytes).sum::<usize>()
            + timeline.board.bytes()
            + timeline.discs.iter().map(History::bytes).sum::<usize>()
            + timeline
                .devices
                .iter()
                .flat_map(|d| std::iter::once(&d.registers).chain(&d.memory))
                .map(History::bytes)
                .sum::<usize>()
            + timeline.checkpoints.iter().map(Checkpoint::bytes).sum::<usize>();
        assert_eq!(timeline.bytes(), kept, "round {round}");
        let histories = timeline
            .banks
            .iter()
            .chain([&timeline.board])
            .chain(&timeline.discs)
            .chain(
                timeline
                    .devices
                    .iter()
                    .flat_map(|d| std::iter::once(&d.registers).chain(&d.memory)),
            );
        for history in histories {
            assert!(history.versions[0].key, "round {round}");
        }
    }
}

/// A step back past the oldest checkpoint runs nothing: the machine is as it was.
#[test]
fn a_refused_step_back_runs_nothing() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    run_frame(&mut timeline, &mut machine);
    // a frame back: the first checkpoint; another: before it
    timeline.step_back(&mut machine, Grain::Frame, &mut step).unwrap();
    let before = (now(&machine), machine.state_hash());
    let mut steps = 0;
    let refused = timeline.step_back(&mut machine, Grain::Frame, &mut |m: &mut Motherboard| {
        steps += 1;
        step(m)
    });
    assert!(refused.is_err());
    assert_eq!(steps, 0);
    assert_eq!((now(&machine), machine.state_hash()), before);
}

/// Another machine, or the same changed by the host (another model, a reset), starts the past
/// again; a past is never restored into another machine.
#[test]
fn another_machine_starts_the_past_again() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    for _ in 0..5 {
        run_frame(&mut timeline, &mut machine);
    }
    let mut other = Motherboard::default();
    assert!(timeline.seek(&mut other, timeline.oldest_t_state().unwrap(), &mut step).is_err());
    machine.set_model(bemu_core::motherboard::CpcModel::Cpc6128Plus);
    for _ in 0..2 {
        run_frame(&mut timeline, &mut machine);
    }
    assert_eq!(timeline.len(), 2);
    machine.restart();
    run_frame(&mut timeline, &mut machine);
    assert_eq!(timeline.len(), 1);
}

/// A card's state that does not change costs nothing more a checkpoint: a Dandanator's 512K
/// of flash is kept once.
#[test]
fn an_unchanged_card_state_is_kept_once() {
    let mut machine = Motherboard::default();
    machine.plug_expansion(Box::new(bemu_ext_dandanator::dandanator::Dandanator::new(&[])));
    let mut timeline = Timeline::default();
    run_frame(&mut timeline, &mut machine);
    let first = timeline.bytes();
    for _ in 0..10 {
        run_frame(&mut timeline, &mut machine);
    }
    let per_frame = (timeline.bytes() - first) / 10;
    assert!(per_frame < 1024 + 4 * BANK, "{per_frame} bytes a frame");
    // its registers change, its flash does not: kept once
    let device = &timeline.devices[0];
    for version in device.registers.versions.iter() {
        assert!(version.bytes.len() < 256, "{} bytes", version.bytes.len());
    }
    assert!(device.memory.iter().all(|history| history.versions.len() == 1));
}

/// Bytes whose length changes (a printer's paper) come back as each version kept, and the
/// versions after the first stay differences.
#[test]
fn a_history_of_changing_lengths() {
    let mut history = History::new();
    let mut data = vec![1u8; 100];
    let mut kept = Vec::new();
    for id in 0..40u64 {
        match id % 4 {
            0 => data.extend(std::iter::repeat_n(id as u8, 50)),
            1 => data.truncate(data.len() - 30),
            _ => data[id as usize] ^= 0x5a,
        }
        history.store(id, &data);
        kept.push(data.clone());
    }
    for (id, data) in kept.iter().enumerate() {
        assert_eq!(&history.at(id as u64), data, "version {id}");
    }
    assert!(history.versions.iter().filter(|v| v.key).count() <= 2);
}

/// A poke that puts back the bytes of the checkpoint before (a bank kept once for both) is
/// what a replay through that checkpoint finds, not what the program had written.
#[test]
fn a_poke_back_survives_a_replay() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    timeline.set_lead_in(FRAME_T_STATES);
    for _ in 0..5 {
        run_frame(&mut timeline, &mut machine);
    }
    // DI; LD A,&55; LD (&4000),A; JR $
    for (at, byte) in [0xf3, 0x3e, 0x55, 0x32, 0x00, 0x40, 0x18, 0xfe].into_iter().enumerate() {
        machine.write_byte(0x8000 + at as u16, byte);
    }
    machine.write_byte(0x4000, 0);
    machine.set_pc(0x8000);
    run_frame(&mut timeline, &mut machine);
    assert_eq!(machine.read_byte(0x4000), 0x55);
    // put back as it was: the bank as the checkpoint before kept it
    machine.write_byte(0x4000, 0);
    let target = now(&machine) + 100;
    run_frame(&mut timeline, &mut machine);
    timeline.seek(&mut machine, target, &mut step).unwrap();
    assert_eq!(machine.read_byte(0x4000), 0);
}

/// A card for the tests: its state a byte the test sets (refused back when 1), and the writes
/// it made on the host's files.
struct Card {
    state: std::sync::Arc<std::sync::atomic::AtomicU8>,
    writes: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl Card {
    /// The card, its state and its writes (to change them while it is plugged).
    #[allow(clippy::type_complexity)]
    fn new() -> (
        Box<Self>,
        std::sync::Arc<std::sync::atomic::AtomicU8>,
        std::sync::Arc<std::sync::atomic::AtomicU64>,
    ) {
        let card = Card { state: Default::default(), writes: Default::default() };
        let (state, writes) = (card.state.clone(), card.writes.clone());
        (Box::new(card), state, writes)
    }
}

impl bemu_chips::expansion_port::DeviceState for Card {
    fn state_code(&self) -> [u8; 4] {
        *b"CARD"
    }

    fn save_state(&self) -> Vec<u8> {
        vec![self.state.load(std::sync::atomic::Ordering::Relaxed)]
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        self.state.store(state[0], std::sync::atomic::Ordering::Relaxed);
        if state[0] == 1 {
            return Err("refused".to_owned());
        }
        Ok(())
    }

    fn host_writes(&self) -> u64 {
        self.writes.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl bemu_chips::expansion_port::ExpansionDevice for Card {
    fn tick(&mut self, _: &mut bemu_chips::expansion_port::ExpansionPort) {}

    bemu_chips::device_state_hooks!();

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// A card wrote on the host's files: a replay over that write is refused, the machine left as
/// it was; one after it, or before it, goes.
#[test]
fn a_replay_over_a_host_write_is_refused() {
    let mut machine = Motherboard::default();
    let (card, _, writes) = Card::new();
    machine.plug_expansion(card);
    let mut timeline = Timeline::default();
    for frame in 0..6 {
        if frame == 4 {
            // during frame 3: between its checkpoint and the next
            writes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        run_frame(&mut timeline, &mut machine);
    }
    let before = (now(&machine), machine.state_hash());
    let in_frame = |frame: usize| timeline.checkpoints[frame].t_state + 1000;
    let refused = timeline.seek(&mut machine, in_frame(3), &mut step);
    assert_eq!(refused.unwrap_err(), HOST_WRITTEN);
    assert_eq!((now(&machine), machine.state_hash()), before);
    assert!(timeline.step_back(&mut machine, Grain::Frame, &mut step).is_ok());
    assert!(timeline.seek(&mut machine, in_frame(4), &mut step).is_ok());
    // before the write, from a checkpoint before it too
    assert!(timeline.seek(&mut machine, in_frame(1), &mut step).is_ok());
}

/// A seek whose restore fails half done (a card refusing its state) puts the machine back
/// where it was.
#[test]
fn a_failed_seek_leaves_the_machine_as_it_was() {
    let mut machine = Motherboard::default();
    let (card, state, _) = Card::new();
    machine.plug_expansion(card);
    let mut timeline = Timeline::default();
    for frame in 0..6 {
        state.store(
            match frame {
                3 => 1,
                4.. => 2,
                _ => 0,
            },
            std::sync::atomic::Ordering::Relaxed,
        );
        run_frame(&mut timeline, &mut machine);
    }
    let before = (now(&machine), machine.state_hash());
    let target = timeline.checkpoints[3].t_state + 1000;
    assert!(timeline.seek_or_back(&mut machine, target, &mut step).is_err());
    assert_eq!((now(&machine), machine.state_hash()), before);
}

/// A budget set on a timeline still empty changes nothing.
#[test]
fn a_budget_on_an_empty_timeline() {
    let mut timeline = Timeline::default();
    timeline.set_budget(1);
    assert!(timeline.is_empty());
}

/// A DSK image comes back from its bytes the same: what the past keeps of a disc.
#[test]
fn a_disc_comes_back_from_its_bytes() {
    let disc = DiscImage::formatted_data();
    assert_eq!(DiscImage::from_bytes(&disc.to_bytes()).unwrap(), disc);
}

/// The disc as it was: a step back over a change to it puts it back, a seek forward again puts
/// the change back; the checkpoints between take a few bytes, not a disc each.
#[test]
fn the_discs_are_kept_with_the_past() {
    let mut machine = Motherboard::default();
    machine.insert_disc(FdcDrive::A, Some(DiscImage::formatted_data()));
    let mut timeline = Timeline::default();
    let sector = |machine: &Motherboard| {
        let track = machine.fdc().image(FdcDrive::A).unwrap().track(0, 3).unwrap();
        track.sectors[0].read_copy(0, track.filler)
    };
    let original = sector(&machine);
    for _ in 0..3 {
        run_frame(&mut timeline, &mut machine);
    }
    let before = now(&machine);
    let bytes_before = timeline.bytes();
    machine
        .fdc_mut()
        .edit_image(FdcDrive::A, |disc| {
            let track = disc.track_mut(0, 3).unwrap();
            track.sectors[0].data.fill(0x42);
            Ok::<(), String>(())
        })
        .unwrap()
        .unwrap();
    let written = sector(&machine);
    assert_ne!(written, original);
    for _ in 0..3 {
        run_frame(&mut timeline, &mut machine);
    }
    let after = now(&machine);
    assert!(
        timeline.bytes() - bytes_before < 64 * 1024,
        "{} bytes for a sector written",
        timeline.bytes() - bytes_before
    );
    assert_eq!(timeline.replay_note(&machine, before - 100), None, "a DSK disc is kept");

    timeline.seek(&mut machine, before - 100, &mut step).unwrap();
    assert_eq!(sector(&machine), original, "the disc as it was before the change");
    assert!(machine.fdc().is_modified(FdcDrive::A), "it differs from the one there was");
    timeline.seek(&mut machine, after, &mut step).unwrap();
    assert_eq!(sector(&machine), written, "and the change again");

    // running on from before the change forgets it, the new future's discs kept again
    timeline.seek(&mut machine, before - 100, &mut step).unwrap();
    for _ in 0..2 {
        run_frame(&mut timeline, &mut machine);
    }
    assert_eq!(sector(&machine), original);
    timeline.seek(&mut machine, before - 100, &mut step).unwrap();
    assert_eq!(sector(&machine), original);
}

/// Run `machine` a frame's time as a frontend does with the past kept: a run begun (a
/// checkpoint, or a replay in the past), each instruction told to a replay, its end told.
/// Instructions run counted in `count`.
fn run_frame_as_frontend(timeline: &mut Timeline, machine: &mut Motherboard, count: &mut usize) {
    timeline.begin_run(machine);
    let end = now(machine) + FRAME_T_STATES;
    while now(machine) < end {
        step(machine);
        *count += 1;
        timeline.replayed(machine);
    }
    timeline.ran(machine);
}

/// A program that waits some frames, writes &5000 once, then loops without writing.
fn writes_once() -> Motherboard {
    let mut machine = Motherboard::default();
    let program = [
        0xf3, 0x21, 0x00, 0x50, // DI; LD HL,&5000
        0x01, 0x00, 0x30, // LD BC,&3000
        0x0b, // &8007: DEC BC
        0x78, // LD A,B
        0xb1, // OR C
        0x20, 0xfb, // JR NZ,&8007
        0x34, // &800C: INC (HL)
        0x18, 0xfe, // &800D: JR &800D
    ];
    for (at, byte) in program.into_iter().enumerate() {
        machine.write_byte(0x8000 + at as u16, byte);
    }
    machine.set_pc(0x8000);
    machine
}

/// The maps say where the program wrote: a search for the write leaves out the stretches
/// where it could not be, and finds what a whole search finds, replaying far less.
#[test]
fn the_maps_leave_out_the_stretches_where_nothing_stops() {
    let mut machine = writes_once();
    let mut timeline = Timeline::default();
    for _ in 0..30 {
        run_frame(&mut timeline, &mut machine);
    }
    timeline.record(&mut machine); // the last stretch's maps
    let with_write: Vec<bool> = timeline
        .checkpoints
        .iter()
        .filter_map(|c| c.maps.as_ref())
        .map(|maps| unpack_maps(maps).written.get(0x5000))
        .collect();
    assert_eq!(with_write.iter().filter(|&&w| w).count(), 1, "one stretch wrote: {with_write:?}");
    let maps = timeline.checkpoints.iter().find_map(|c| c.maps.as_ref()).map(|m| unpack_maps(m)).unwrap();
    assert!(maps.executed.get(0x8007) && !maps.executed.get(0x800b), "instruction starts only");

    let end = now(&machine);
    let mut wanted = AccessMaps::default();
    wanted.executed.set(0x800c);
    let search = |wanted: Option<&AccessMaps>, machine: &mut Motherboard| {
        let mut count = 0;
        let mut search = timeline.search_back(end);
        let found = loop {
            let mut counting = |machine: &mut Motherboard| {
                count += 1;
                step(machine);
            };
            if let Some(found) = timeline
                .search_more(&mut search, machine, &mut counting, &mut |m| m.pc() == 0x800c, wanted, 4 * FRAME_T_STATES)
                .unwrap()
            {
                break found;
            }
        };
        (found, count)
    };
    let (whole, whole_count) = search(None, &mut machine);
    let (skipping, skipping_count) = search(Some(&wanted), &mut machine);
    assert!(whole.is_some());
    assert_eq!(skipping, whole);
    assert!(
        skipping_count * 5 < whole_count,
        "{skipping_count} instructions replayed skipping, {whole_count} not"
    );
    // nothing to find: answered without a replay
    let mut nowhere = AccessMaps::default();
    nowhere.executed.set(0x1234);
    let mut count = 0;
    let mut search = timeline.search_back(end);
    let mut counting = |machine: &mut Motherboard| {
        count += 1;
        step(machine);
    };
    let found = timeline
        .search_more(&mut search, &mut machine, &mut counting, &mut |m| m.pc() == 0x1234, Some(&nowhere), usize::MAX)
        .unwrap();
    assert_eq!(found, Some(None));
    assert!(count < FRAME_T_STATES / 4, "{count} instructions replayed (the newest stretch)");
}

/// A seek keeps the machines it meets: a seek near the last one starts from one of them,
/// replaying a frame or two, not the second of the thinned past; the machine is as it was.
#[test]
fn a_seek_near_the_last_one_starts_from_what_it_met() {
    let mut machine = Motherboard::default();
    let mut timeline = thinned();
    let seen = run_seen(&mut timeline, &mut machine, 80);
    let counted = |timeline: &Timeline, machine: &mut Motherboard, t_state: usize| {
        let mut count = 0;
        timeline
            .seek(machine, t_state, &mut |machine| {
                count += 1;
                step(machine);
            })
            .unwrap();
        count
    };
    // frame 30 is in the thinned past (a whole checkpoint once in 5 frames)
    let (t, hash) = seen[33];
    let first = counted(&timeline, &mut machine, t);
    assert_eq!(machine.state_hash(), hash);
    assert!(timeline.images.borrow().len() >= 2, "{} images", timeline.images.borrow().len());
    for back in [32, 31] {
        let (t, hash) = seen[back];
        let next = counted(&timeline, &mut machine, t);
        assert_eq!(machine.state_hash(), hash, "frame {back}");
        assert!(next * 3 < first * 2 && next < 9000 * 2, "{next} instructions, {first} the first time");
    }
}

/// Run in the past, the machine replays the future kept: the keys pressed then are pressed
/// again, the future stays kept, and once at the present the runs make checkpoints again.
#[test]
fn a_run_in_the_past_replays_the_keys_pressed_then() {
    use bemu_input::keyboard::CpcKey;
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut count = 0;
    // the firmware up, then a key held a few frames
    for _ in 0..60 {
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    // each frame's start, the host's changes made
    let mut starts = Vec::new();
    for frame in 0..30 {
        if frame == 10 {
            machine.keyboard_mut().set_pressed(CpcKey::A, true);
        }
        if frame == 14 {
            machine.keyboard_mut().set_pressed(CpcKey::A, false);
        }
        starts.push((now(&machine), machine.state_hash()));
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    let present = (now(&machine), machine.state_hash());
    let (kept, newest) = (timeline.len(), timeline.newest_t_state());
    timeline.seek(&mut machine, starts[5].0, &mut step).unwrap();
    assert!(timeline.replays(), "a run here replays");
    for (frame, &start) in starts.iter().enumerate().skip(5) {
        assert_eq!((now(&machine), machine.state_hash()), start, "frame {frame} of the run kept");
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
        if frame < 29 {
            assert!(timeline.is_replaying(), "frame {frame}");
        }
    }
    assert_eq!((now(&machine), machine.state_hash()), present);
    assert_eq!((timeline.len(), timeline.newest_t_state()), (kept, newest), "the future kept");
    // at the present: live again
    run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    assert!(!timeline.is_replaying());
    assert!(timeline.len() > kept);
}

/// The host changing the machine in the past starts another future: the one kept is forgotten,
/// a checkpoint keeps the change, and a step back then a step forward come back to it.
#[test]
fn a_change_in_the_past_starts_another_future() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut count = 0;
    for _ in 0..20 {
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    let middle = timeline.checkpoints[10].t_state + 1000;
    timeline.seek(&mut machine, middle, &mut step).unwrap();
    let at = now(&machine);
    assert!(!timeline.edited(&machine));
    machine.write_byte(0x4000, 0x42);
    assert!(timeline.edited(&machine));
    assert!(timeline.keep_edit(&mut machine));
    assert_eq!(timeline.newest_t_state(), Some(at), "the future kept is forgotten");
    assert!(!timeline.replays(), "a run goes on live");
    timeline.seek(&mut machine, timeline.checkpoints[5].t_state, &mut step).unwrap();
    assert_ne!(machine.read_byte(0x4000), 0x42);
    timeline.seek(&mut machine, at, &mut step).unwrap();
    assert_eq!(machine.read_byte(0x4000), 0x42, "the change came back");
    // and a run from the past changed without being told forks too
    timeline.seek(&mut machine, timeline.checkpoints[5].t_state + 500, &mut step).unwrap();
    let from = now(&machine);
    machine.write_byte(0x4001, 0x43);
    run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    assert!(!timeline.is_replaying());
    assert_eq!(timeline.checkpoints.back().unwrap().t_state, from);
}


/// Fork the run at `t_state`: the machine sought there (the instruction start at or after it),
/// a byte poked, frames run. Where it forked, and the machine at the end.
fn fork(timeline: &mut Timeline, machine: &mut Motherboard, t_state: usize, poke: u8) -> (usize, (usize, u64)) {
    let mut count = 0;
    timeline.seek(machine, t_state, &mut step).unwrap();
    let at = now(machine);
    machine.write_byte(0x4000, poke);
    for _ in 0..5 {
        run_frame_as_frontend(timeline, machine, &mut count);
    }
    (at, (now(machine), machine.state_hash()))
}

/// A change in the past makes a branch of the future kept: either can be gone to again, the
/// machine as it was there; a fork in a branch makes a tree.
#[test]
fn a_change_in_the_past_keeps_the_future_as_a_branch() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut count = 0;
    for _ in 0..20 {
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    let first = (now(&machine), machine.state_hash());
    let wanted = timeline.checkpoints[10].t_state + 1000;
    let (at, second) = fork(&mut timeline, &mut machine, wanted, 0x42);
    let branches = timeline.branches();
    assert_eq!(branches.len(), 3, "{branches:?}");
    let root = branches.iter().find(|b| b.parent.is_none()).unwrap().clone();
    let kept = branches.iter().find(|b| !b.on_path).unwrap().clone();
    assert_eq!((kept.parent, kept.start, kept.end), (Some(root.id), at, first.0));
    assert_eq!(root.end, at);
    assert!(kept.bytes > 0);

    // to the future kept, at its end: the machine as it was
    timeline.switch_to(kept.id, &mut machine, Some(first.0), &mut step).unwrap();
    assert_eq!((now(&machine), machine.state_hash()), first);
    assert_ne!(machine.read_byte(0x4000), 0x42);
    // and back to the new one
    let new = timeline.branches().into_iter().find(|b| !b.on_path && b.parent == Some(root.id)).unwrap();
    timeline.switch_to(new.id, &mut machine, Some(second.0), &mut step).unwrap();
    assert_eq!((now(&machine), machine.state_hash()), second);

    // a fork in the kept branch, after going there
    timeline.switch_to(kept.id, &mut machine, None, &mut step).unwrap();
    let (later, third) = fork(&mut timeline, &mut machine, at + 3 * FRAME_T_STATES, 0x43);
    let branches = timeline.branches();
    assert_eq!(branches.len(), 5, "{branches:?}");
    // every branch is still reached as it was
    for (id, (t, hash)) in [(new.id, second), (kept.id, (later, 0))] {
        timeline.switch_to(id, &mut machine, Some(t), &mut step).unwrap();
        if hash != 0 {
            assert_eq!((now(&machine), machine.state_hash()), (t, hash));
        }
    }
    let first_again = timeline
        .branches()
        .into_iter()
        .find(|b| b.start == later && b.end == first.0)
        .expect("the continuation of the kept branch");
    timeline.switch_to(first_again.id, &mut machine, Some(first.0), &mut step).unwrap();
    assert_eq!((now(&machine), machine.state_hash()), first);
    let leaf = timeline.branches().into_iter().find(|b| b.end == third.0 && !b.on_path).unwrap();
    timeline.switch_to(leaf.id, &mut machine, Some(third.0), &mut step).unwrap();
    assert_eq!((now(&machine), machine.state_hash()), third);

    // forgetting a branch off the path, and what went on from it
    let before = timeline.branches().len();
    assert!(timeline.forget_branch(timeline.leaf()).is_err(), "not the one the machine is on");
    timeline.forget_branch(new.id).unwrap();
    assert_eq!(timeline.branches().len(), before - 1);
}

/// Beyond the budget, the branches visited least recently are forgotten before the oldest past.
#[test]
fn the_branches_go_first_beyond_the_budget() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut count = 0;
    for _ in 0..30 {
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    let oldest = timeline.oldest_t_state();
    let at = timeline.checkpoints[20].t_state + 10;
    fork(&mut timeline, &mut machine, at, 1);
    assert_eq!(timeline.branches().iter().filter(|b| !b.on_path).count(), 1);
    let budget = timeline.bytes() + timeline.branch_bytes() - 1;
    timeline.set_budget(budget);
    assert_eq!(timeline.branches().iter().filter(|b| b.bytes > 0).count(), 0, "the branch forgotten");
    assert_eq!(timeline.oldest_t_state(), oldest, "the past kept");
}

/// The marks: a poke at the present, a breakpoint's stop, a change in the past; each kept with
/// its checkpoint, on whichever branch.
#[test]
fn what_happened_is_marked_where_it_happened() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut count = 0;
    for _ in 0..10 {
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    assert!(timeline.marks().is_empty(), "{:?}", timeline.marks());
    // a poke at the present, before the next frame
    let poked = now(&machine);
    machine.write_byte(0x4000, 1);
    run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    // a stop mid-frame: the checkpoint when it runs on
    timeline.begin_run(&mut machine);
    for _ in 0..100 {
        step(&mut machine);
    }
    let stopped = now(&machine);
    timeline.mark_stop(stopped);
    timeline.ran(&machine);
    run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    let marks = timeline.marks();
    assert_eq!(
        marks,
        [Mark { t_state: poked, kinds: marks::EDIT }, Mark { t_state: stopped, kinds: marks::STOP }]
    );

    // a change in the past: marked on the new path; the old marks go with the branch kept
    let back_to = timeline.checkpoints[3].t_state;
    let (at, _) = fork(&mut timeline, &mut machine, back_to, 0x42);
    assert_eq!(timeline.marks(), [Mark { t_state: at, kinds: marks::EDIT }]);
    let kept = timeline.branches().into_iter().find(|b| !b.on_path).unwrap();
    timeline.switch_to(kept.id, &mut machine, None, &mut step).unwrap();
    assert_eq!(timeline.marks(), marks);
}

/// A bookmark is found on its branch, wherever the machine went since; gone with its past.
#[test]
fn a_bookmark_follows_its_branch() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut count = 0;
    for _ in 0..20 {
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    let late = timeline.checkpoints[15].t_state + 500;
    let early = timeline.checkpoints[2].t_state + 7;
    assert_eq!(timeline.add_bookmark(None, late), Ok(0));
    assert_eq!(timeline.add_bookmark(Some("intro".into()), early), Ok(1));
    assert_eq!(timeline.add_bookmark(None, late), Ok(2));
    let names: Vec<_> = timeline.bookmarks().into_iter().map(|b| (b.name, b.branch)).collect();
    assert_eq!(names, [("B1".into(), None), ("intro".into(), None), ("B2".into(), None)]);

    // a fork before the late one: it is on the branch kept now
    let back_to = timeline.checkpoints[10].t_state;
    fork(&mut timeline, &mut machine, back_to, 0x42);
    let kept = timeline.branches().into_iter().find(|b| !b.on_path).unwrap();
    assert_eq!(timeline.bookmark_target(0), Ok((Some(kept.id), late)));
    assert_eq!(timeline.bookmark_target(1), Ok((None, early)));
    let (branch, at) = timeline.bookmark_target(0).unwrap();
    timeline.switch_to(branch.unwrap(), &mut machine, Some(at), &mut step).unwrap();
    assert_eq!(timeline.bookmark_target(0), Ok((None, late)));
    assert!(now(&machine) >= late && now(&machine) < late + 30);

    // forgetting the branch it is on forgets it
    let other = timeline.branches().into_iter().find(|b| !b.on_path).unwrap();
    timeline.switch_to(other.id, &mut machine, None, &mut step).unwrap();
    let gone = timeline.branches().into_iter().find(|b| !b.on_path).unwrap();
    timeline.forget_branch(gone.id).unwrap();
    let names: Vec<_> = timeline.bookmarks().into_iter().map(|b| b.name).collect();
    assert_eq!(names, ["intro"]);
    timeline.forget_bookmark(0).unwrap();
    assert!(timeline.bookmarks().is_empty());
}

/// A byte's value over the past: each change, where the checkpoint that kept it is.
#[test]
fn a_byte_is_followed_over_the_past() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut count = 0;
    let mut written = Vec::new();
    for frame in 0..30u8 {
        // a poke every third frame, at a frame's start (before its checkpoint)
        if frame % 3 == 0 {
            machine.write_byte(0x4010, frame);
            machine.write_byte(0x4011, 0x80 | frame);
            written.push((now(&machine), frame));
        }
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    let bytes = timeline.values_over_time(1, 0x10, false);
    let wanted: Vec<(usize, u16)> = written.iter().map(|&(t, v)| (t, u16::from(v))).collect();
    // (the first: the RAM as it was before, when not 0)
    assert_eq!(bytes[bytes.len() - wanted.len()..], wanted[..]);
    let words = timeline.values_over_time(1, 0x10, true);
    assert_eq!(words.last(), Some(&(written[9].0, u16::from_le_bytes([27, 0x80 | 27]))));
}

/// The pictures: one every 5 frames, scaled down and packed; what one takes, on a plain screen
/// and on noise (the worst a demo shows).
#[test]
fn the_pictures_of_the_past_are_kept_small() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut count = 0;
    let (width, height) = (768, 272);
    let plain = vec![0x20u8; width * height * 3];
    let mut seed = 0x1234_5678u32;
    // the CPC's 27 colours at random, a pixel each
    let noise: Vec<u8> = (0..width * height)
        .flat_map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let colour = seed % 27;
            [(colour % 3 * 0x7f) as u8, (colour / 3 % 3 * 0x7f) as u8, (colour / 9 * 0x7f) as u8]
        })
        .collect();
    let mut sizes = Vec::new();
    for frame in 0..20 {
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
        let before = timeline.pictures().1;
        timeline.keep_picture(now(&machine), if frame < 10 { &plain } else { &noise }, width, height);
        sizes.push(timeline.pictures().1 - before);
    }
    assert_eq!(timeline.pictures().0, 4, "one every 5 frames");
    let kept: Vec<_> = sizes.iter().filter(|&&s| s > 0).collect();
    println!("a picture: plain {} bytes, noise {} bytes", kept[0], kept[3]);
    assert!(*kept[0] < 1_000 && *kept[3] < 30_000, "{kept:?}");
    let (at, pixels) = timeline.picture_at(now(&machine)).unwrap();
    assert!(at <= now(&machine));
    assert_eq!(pixels.len(), PICTURE_WIDTH * PICTURE_HEIGHT * 3);
    // a pixel is the mean of the block of the frame it covers (4 x 2), its colours brought down
    // to 8 levels of red and green and 4 of blue on such a noise
    let (x, y) = (5, 7);
    let to = (y * PICTURE_WIDTH + x) * 3;
    for (channel, tolerance) in [(0, 19), (1, 19), (2, 43)] {
        let sum: usize = (0..2)
            .flat_map(|row| (0..4).map(move |column| (row, column)))
            .map(|(row, column)| usize::from(noise[((y * 2 + row) * width + x * 4 + column) * 3 + channel]))
            .sum();
        let mean = (sum + 4) / 8;
        let shown = usize::from(pixels[to + channel]);
        assert!(shown.abs_diff(mean) <= tolerance, "channel {channel}: {shown} for a mean of {mean}");
    }
    // a text's thin strokes are in the picture: a column in four lit is a quarter of the light
    let stripes: Vec<u8> = (0..width * height).flat_map(|i| if i % width % 4 == 1 { [255; 3] } else { [0; 3] }).collect();
    for _ in 0..5 {
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    timeline.keep_picture(now(&machine), &stripes, width, height);
    let (_, pixels) = timeline.picture_at(now(&machine)).unwrap();
    assert!(pixels.iter().all(|&value| value == 64), "{:?}", &pixels[..6]);
}

/// The writes between two times: the offsets a program wrote, as many times as stretches did.
#[test]
fn the_writes_between_two_times_are_counted() {
    let mut machine = writes_once();
    let mut timeline = Timeline::default();
    let mut count = 0;
    let start = now(&machine);
    for _ in 0..30 {
        run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
    }
    let counts = timeline.writes_between(start, now(&machine)).expect("the maps kept");
    // &5000: written once, in one stretch
    assert_eq!(counts[0x1000], 1);
    assert_eq!(counts.iter().filter(|&&n| n > 0).count(), 1, "nothing else written");
}

/// The maps of a thinned past: merged into the checkpoints kept whole, they still say every
/// address written (a program writing another one each frame, the past thinned or not).
#[test]
fn the_thinned_past_keeps_where_it_wrote() {
    let program = [
        0xf3, 0x21, 0x00, 0x50, // DI; LD HL,&5000
        0x32, 0x00, 0x60, // &8004: LD (&6000),A (every frame)
        0x77, // LD (HL),A (another address each frame)
        0x2c, // INC L
        0x01, 0xc4, 0x09, // LD BC,2500
        0x0b, // &800C: DEC BC
        0x78, // LD A,B
        0xb1, // OR C
        0x20, 0xfb, // JR NZ,&800C
        0x18, 0xf1, // JR &8004
    ];
    let written = |thin: bool| {
        let mut machine = Motherboard::default();
        for (at, byte) in program.into_iter().enumerate() {
            machine.write_byte(0x8000 + at as u16, byte);
        }
        machine.set_pc(0x8000);
        let mut timeline = Timeline::default();
        if thin {
            timeline.set_thinning(10 * FRAME_T_STATES, 5 * FRAME_T_STATES);
        }
        let mut count = 0;
        let start = now(&machine);
        for _ in 0..60 {
            run_frame_as_frontend(&mut timeline, &mut machine, &mut count);
        }
        let counts = timeline.writes_between(start, now(&machine)).expect("the maps kept");
        (counts.iter().map(|&n| n > 0).collect::<Vec<_>>(), counts[0x2000])
    };
    let (whole, whole_writes) = written(false);
    let (thinned, thinned_writes) = written(true);
    assert!(whole.iter().filter(|&&w| w).count() > 40, "a new address most frames");
    assert_eq!(whole, thinned, "the same addresses written");
    assert!(thinned_writes < whole_writes, "&6000: in fewer stretches once thinned ({thinned_writes} < {whole_writes})");
}
