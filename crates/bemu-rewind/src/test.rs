use super::*;

fn step(machine: &mut Motherboard) {
    machine.execute_next_opcode_no_video();
}

fn now(machine: &Motherboard) -> usize {
    machine.t_state_counter().value()
}

/// Run `machine` a frame's time, a checkpoint first.
fn run_frame(timeline: &mut Timeline, machine: &mut Motherboard) {
    timeline.record(machine);
    let end = now(machine) + FRAME_T_STATES;
    while now(machine) < end {
        step(machine);
    }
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
    history.truncate_after(80);
    assert_eq!(history.latest, kept[80]);
}

/// Any instruction start since the oldest checkpoint is reached again: the same machine, its
/// RAM too.
#[test]
fn a_seek_finds_the_machine_as_it_was() {
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::default();
    let mut seen = Vec::new();
    for frame in 0..120 {
        timeline.record(&machine);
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
    timeline.record(&machine);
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
    timeline.record(&machine);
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
    let mut machine = Motherboard::default();
    let mut timeline = Timeline::new(300_000);
    // a small deterministic generator
    let mut seed = 0x2545_f491_u64;
    let mut random = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for round in 0..60 {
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
            + timeline
                .devices
                .iter()
                .flat_map(|d| std::iter::once(&d.registers).chain(&d.memory))
                .map(History::bytes)
                .sum::<usize>()
            + timeline.len() * CHECKPOINT_BYTES;
        assert_eq!(timeline.bytes(), kept, "round {round}");
        let histories = timeline
            .banks
            .iter()
            .chain([&timeline.board])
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
