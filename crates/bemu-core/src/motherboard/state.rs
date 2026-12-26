//! The machine's whole state, as bytes: what a snapshot's `BEMU` chunk keeps beyond the SNA's
//! own chunks, and what a rewind checkpoint keeps. The chips' fields go through serde (postcard):
//! none can be forgotten. The RAM is apart ([`Motherboard::ram_banks`]): a checkpoint keeps only
//! the banks written since the previous one, a snapshot keeps it in its MEM chunks.

use super::*;
use bemu_chips::expansion_port::DeviceState;

/// The encoding of [`Motherboard::save_state`]: a state of another version is refused (the
/// snapshot then loads from its standard chunks only).
pub const STATE_VERSION: u32 = 27;

/// The tape deck's head, as saved: index, remaining, level, PLAY down, the motor's spin-up and
/// coasting.
pub(crate) type SavedHead = Option<(u64, i64, bool, bool, u32, u32)>;

/// What a state keeps of the media: the tape's head, the slot of a large cartridge.
pub(crate) type SavedMedia = (SavedHead, Option<u32>);

impl<V: VideoChips> Board<V> {
    /// The state of the chips and of the board, without the RAM, the media (discs, tape: but
    /// where the tape's head and a large cartridge's slot are), the cards' own state and the host's
    /// side (logs, watches, hooks).
    pub fn save_state(&self) -> Vec<u8> {
        let head: SavedHead = self.tape.as_ref().map(|deck| {
            let head = deck.head();
            (head.index as u64, head.remaining, head.high, head.playing, head.spun, head.coasting)
        });
        postcard::to_extend(&STATE_VERSION, Vec::new())
            .and_then(|bytes| postcard::to_extend(self, bytes))
            .and_then(|bytes| postcard::to_extend(&head, bytes))
            .and_then(|bytes| postcard::to_extend(&self.memory.cartridge().map(|c| c.slot() as u32), bytes))
            .expect("the machine's state encodes")
    }

    /// Whether running on from a state saved now does what the machine does: `Err` names what
    /// a replay could not do again (a card with no state, or one using the host's files or
    /// network).
    pub fn replayable(&self) -> Result<(), String> {
        let (states, missing) = self.device_state_list();
        if let Some(name) = missing.first() {
            return Err(format!("{name} keeps no state"));
        }
        states.iter().try_for_each(|state| state.replayable())
    }

    /// The board and the tape's head a state of a board on the video part `W` holds, if this
    /// machine can take it: what [`Self::restore_state`] restores, and what tells before a
    /// restore on another board ([`Motherboard::restore_state`]) that it will be taken.
    pub(crate) fn decode_state<W: VideoChips>(
        &self,
        bytes: &[u8],
    ) -> Result<(Board<W>, SavedMedia), String> {
        let (version, rest) = postcard::take_from_bytes::<u32>(bytes)
            .map_err(|e| format!("not a bemu state: {e}"))?;
        if version != STATE_VERSION {
            return Err(format!(
                "a bemu state of version {version}, this bemu reads version {STATE_VERSION}"
            ));
        }
        let (saved, rest): (Board<W>, _) = postcard::take_from_bytes(rest)
            .map_err(|e| format!("a damaged bemu state: {e}"))?;
        let head: SavedMedia =
            postcard::from_bytes(rest).map_err(|e| format!("a damaged bemu state: {e}"))?;
        // what the machine cannot take is refused before anything of it changes
        if saved.model != self.model {
            return Err(format!(
                "the state is of a {:?}, the machine a {:?}",
                saved.model, self.model
            ));
        }
        // (its bank count is the RAM's, kept apart: the caller checks it)
        if self.large_ram_expansion.is_some() != saved.large_ram_expansion.is_some() {
            return Err("the state is of a machine with another RAM expansion".to_owned());
        }
        Ok((saved, head))
    }

    /// The CRTC of a state this machine can take (see [`Self::decode_state`]).
    ///
    /// Never inlined, as [`Self::restore_state`]: each has a board on its stack, and one function
    /// with those of every pair of boards took more than 4 MB of it.
    #[inline(never)]
    pub(crate) fn crtc_type_of_state<W: VideoChips>(&self, bytes: &[u8]) -> Result<CrtcType, String> {
        self.decode_state::<W>(bytes).map(|(saved, _)| saved.crtc_type())
    }

    /// Back to a state of [`Motherboard::save_state`]. The RAM, the media, the ROMs and the host's
    /// side are left as they are.
    #[inline(never)]
    pub fn restore_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (saved, (head, cartridge_slot)) = self.decode_state::<V>(bytes)?;
        // Every field named: one added to the board has to be told here what a restore does
        // with it.
        let Board {
            cpu,
            video,
            pal,
            ppi,
            rom_selector,
            memory: _,
            large_ram_expansion,
            fdc,
            tape: _,
            tape_recorder: _,
            expansion_port,
            printer_port,
            joystick_port: _,
            cartridge_device: _,
            io_write_serviced,
            us,
            trace_pc_from: _,
            trace_pc_to: _,
            trace_pc_min: _,
            last_traced_pc: _,
            floating_bus,
            memory_written,
            memory_read_served,
            write_pending,
            psg,
            keyboard,
            bus_log: _,
            access_maps: _,
            disc_files: _,
            saved_disc_files: _,
            changed_discs: _,
            io_writes: _,
            sync_watch: _,
            tape_speaker_off: _,
            model,
            crtc_before_plus,
            ga_type,
            ram_banking,
            disc_interface,
            keyboard_layout,
            t_state_counter,
            nops_counter,
            pc_watch: _,
            pc_trigger: _,
            host_id: _,
            host_changes: _,
            host_edits: _,
            replaying: _,
            precision: _,
            fallback: _,
            short_cuts_ran: _,
            quarters_run: _,
            quiet_quarters_run: _,
            psg_bus: _,
            shortcut_lazy: _,
            video_read,
        } = saved;
        if let (Some(deck), Some((index, remaining, high, playing, spun, coasting))) =
            (&mut self.tape, head)
        {
            deck.set_head(bemu_media::tape::TapeHead {
                index: index as usize,
                remaining,
                high,
                playing,
                spun,
                coasting,
            });
        }
        if let (Some(cartridge), Some(slot)) = (self.memory.cartridge_mut(), cartridge_slot) {
            cartridge.set_slot(slot as usize);
        }
        self.cpu = cpu;
        self.video_read = video_read;
        // whether the pixels are made is the host's choice, not the machine's
        let shown = self.video.ga_video();
        self.video = video;
        self.video.ga_set_video(shown);
        // (the picture is in the chips' own pixels: the short cuts take it over from there)
        self.short_cuts_ran = false;
        self.pal = pal;
        self.ppi = ppi;
        self.rom_selector = rom_selector;
        if let (Some(mine), Some(saved)) = (&mut self.large_ram_expansion, large_ram_expansion) {
            mine.restore(saved);
        }
        self.fdc.restore(fdc);
        if let (Some(mine), Some(saved)) = (&mut self.expansion_port, expansion_port) {
            mine.restore(*saved);
        }
        if let (Some(mine), Some(saved)) = (&mut self.printer_port, printer_port) {
            mine.restore(*saved);
        }
        self.io_write_serviced = io_write_serviced;
        self.us = us;
        self.floating_bus = floating_bus;
        self.memory_written = memory_written;
        self.memory_read_served = memory_read_served;
        self.write_pending = write_pending;
        self.psg.restore(psg);
        self.keyboard = keyboard;
        self.model = model;
        self.crtc_before_plus = crtc_before_plus;
        self.ga_type = ga_type;
        self.ram_banking = ram_banking;
        self.disc_interface = disc_interface;
        self.keyboard_layout = keyboard_layout;
        self.t_state_counter = t_state_counter;
        self.nops_counter = nops_counter;
        // the machine is elsewhere in time: the addresses used are counted from here
        self.restart_access_maps();
        Ok(())
    }

    /// The state of [`Motherboard::save_state`] part by part, each named: what tells which chip
    /// two states differ by.
    pub fn state_parts(&self) -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("cpu", postcard::to_allocvec(&self.cpu).expect("encodes")),
            ("video", postcard::to_allocvec(&self.video).expect("encodes")),
            ("pal", postcard::to_allocvec(&self.pal).expect("encodes")),
            ("ppi", postcard::to_allocvec(&self.ppi).expect("encodes")),
            ("rom_selector", postcard::to_allocvec(&self.rom_selector).expect("encodes")),
            ("large_ram_expansion", postcard::to_allocvec(&self.large_ram_expansion).expect("encodes")),
            ("expansion_port", postcard::to_allocvec(&self.expansion_port).expect("encodes")),
            ("printer_port", postcard::to_allocvec(&self.printer_port).expect("encodes")),
            ("fdc", postcard::to_allocvec(&self.fdc).expect("encodes")),
            ("io_write_serviced", postcard::to_allocvec(&self.io_write_serviced).expect("encodes")),
            ("us", postcard::to_allocvec(&self.us).expect("encodes")),
            ("floating_bus", postcard::to_allocvec(&self.floating_bus).expect("encodes")),
            ("memory_written", postcard::to_allocvec(&self.memory_written).expect("encodes")),
            (
                "memory_read_served",
                postcard::to_allocvec(&self.memory_read_served).expect("encodes"),
            ),
            ("write_pending", postcard::to_allocvec(&self.write_pending).expect("encodes")),
            ("psg", postcard::to_allocvec(&self.psg).expect("encodes")),
            ("keyboard", postcard::to_allocvec(&self.keyboard).expect("encodes")),
            ("model", postcard::to_allocvec(&self.model).expect("encodes")),
            ("crtc_before_plus", postcard::to_allocvec(&self.crtc_before_plus).expect("encodes")),
            ("ga_type", postcard::to_allocvec(&self.ga_type).expect("encodes")),
            ("ram_banking", postcard::to_allocvec(&self.ram_banking).expect("encodes")),
            ("disc_interface", postcard::to_allocvec(&self.disc_interface).expect("encodes")),
            ("keyboard_layout", postcard::to_allocvec(&self.keyboard_layout).expect("encodes")),
            ("t_state_counter", postcard::to_allocvec(&self.t_state_counter).expect("encodes")),
            ("nops_counter", postcard::to_allocvec(&self.nops_counter).expect("encodes")),
        ]
    }

    /// The devices that keep their state (the cards, the printer port's, the joystick port's),
    /// and the names of those that keep none.
    pub fn device_state_list(&self) -> (Vec<&dyn DeviceState>, Vec<&'static str>) {
        let (mut states, mut missing): (Vec<&dyn DeviceState>, _) = (Vec::new(), Vec::new());
        let mut add = |state, name| match state {
            Some(state) => states.push(state),
            None => missing.push(name),
        };
        if let Some(port) = &self.expansion_port {
            for device in port.devices() {
                add(device.device_state(), device.device_name());
            }
        }
        if let Some(device) = self.printer_port.as_ref().and_then(|port| port.device()) {
            add(device.device_state(), device.device_name());
        }
        if let Some(device) = &self.joystick_port {
            add(device.device_state(), device.name());
        }
        if let Some(device) = &self.cartridge_device {
            // (its memory is another cartridge from one moment to the next)
            add(None, device.name());
        }
        // (a Gotek: its key is the host's files)
        for name in self.fdc.device_names() {
            add(None, name);
        }
        (states, missing)
    }

    /// The devices of [`Motherboard::device_state_list`] that keep their state, to restore.
    pub fn device_states_mut(&mut self) -> Vec<&mut dyn DeviceState> {
        let mut states: Vec<&mut dyn DeviceState> = Vec::new();
        if let Some(port) = &mut self.expansion_port {
            states.extend(port.devices_mut().filter_map(|device| device.device_state_mut()));
        }
        if let Some(device) = self.printer_port.as_mut().and_then(|port| port.device_mut()) {
            states.extend(device.device_state_mut());
        }
        if let Some(device) = &mut self.joystick_port {
            states.extend(device.device_state_mut());
        }
        states
    }

    /// How many times the devices changed the host's files so far (see
    /// [`DeviceState::host_writes`]).
    pub fn host_writes(&self) -> u64 {
        self.device_state_list().0.iter().map(|state| state.host_writes()).sum()
    }

    /// The state of each device that keeps one, by its record code ([`DeviceState`]), and the
    /// names of the devices that keep none.
    pub fn device_states(&self) -> (Vec<([u8; 4], Vec<u8>)>, Vec<&'static str>) {
        let (states, missing) = self.device_state_list();
        let states = states
            .into_iter()
            .map(|state| (state.state_code(), state.save_state()))
            .collect();
        (states, missing)
    }

    /// Back to the states of [`Motherboard::device_states`]: each device takes the record of its
    /// code; one without its record is left as it is. What a device keeps in a file of the host's
    /// stays ([`DeviceState::restore_snapshot`]).
    pub fn restore_device_states(&mut self, records: &[([u8; 4], &[u8])]) -> Result<(), String> {
        let find = |code: [u8; 4]| records.iter().find(|(c, _)| *c == code).map(|(_, data)| *data);
        for state in self.device_states_mut() {
            if let Some(data) = find(state.state_code()) {
                state.restore_snapshot(data)?;
            }
        }
        Ok(())
    }

    /// All the RAM by 16K banks: the machine's (its 64K, then each extra page), then a large
    /// expansion card's.
    pub fn ram_banks(&self) -> Vec<&[u8; 0x4000]> {
        let mut banks: Vec<&[u8; 0x4000]> = self.memory.ram_banks().collect();
        if let Some(card) = &self.large_ram_expansion {
            banks.extend(card.ram_banks());
        }
        banks
    }

    /// The banks of [`Motherboard::ram_banks`], to write.
    pub fn ram_banks_mut(&mut self) -> Vec<&mut [u8; 0x4000]> {
        let mut banks: Vec<&mut [u8; 0x4000]> = self.memory.ram_banks_mut().collect();
        if let Some(card) = &mut self.large_ram_expansion {
            banks.extend(card.ram_banks_mut());
        }
        banks
    }

    /// [`Self::state_parts`] less what only the picture reads: the Gate Array's pixels and
    /// the last video byte fetched. Equal for two machines that ran the same program, one of
    /// them at the precision of a NOP (its picture made a character at a time).
    pub fn state_parts_without_pixels(&self) -> Vec<(&'static str, Vec<u8>)> {
        let mut parts = self.state_parts();
        for (name, bytes) in &mut parts {
            if *name == "video" {
                *bytes = self.video.state_without_pixels();
            }
        }
        parts
    }

    /// The video chips of [`Self::state_parts_without_pixels`], a field per line: what a test
    /// that finds two machines apart there shows.
    pub fn video_described_without_pixels(&self) -> String {
        self.video.described_without_pixels()
    }

    /// A hash of the state and of the RAM: two machines with the same are in the same state, as
    /// far as what runs next.
    pub fn state_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.save_state().hash(&mut hasher);
        self.device_states().0.hash(&mut hasher);
        for bank in self.ram_banks() {
            bank.hash(&mut hasher);
        }
        hasher.finish()
    }
}

#[cfg(test)]
mod test {
    use super::*;
    // (the board itself: these tests look at its parts)
    type Motherboard = super::Board<bemu_chips::video::Discrete40010<bemu_chips::crtc::Crtc0>>;

    fn run<V: VideoChips>(machine: &mut Board<V>, ticks: usize) {
        for _ in 0..ticks {
            machine.tick();
        }
    }

    fn ram_of<V: VideoChips>(machine: &Board<V>) -> Vec<[u8; 0x4000]> {
        machine.ram_banks().into_iter().copied().collect()
    }

    fn put_ram<V: VideoChips>(machine: &mut Board<V>, ram: &[[u8; 0x4000]]) {
        for (bank, saved) in machine.ram_banks_mut().into_iter().zip(ram) {
            *bank = *saved;
        }
    }

    /// The machine runs the same with or without its pixels made: a replay without video ends
    /// where the run with video did. Only the Gate Array's pixel pipeline differs, which the
    /// CPU never sees.
    #[test]
    fn the_video_changes_nothing_the_cpu_sees() {
        let (mut with, mut without) = (Motherboard::default(), Motherboard::default());
        without.set_video(false);
        for _ in 0..200_000 {
            with.execute_next_opcode_no_video();
            without.execute_next_opcode_no_video();
        }
        without.set_video(true);
        // (the video part holds the Gate Array: its CRTC is compared on its own)
        for ((name, a), (_, b)) in with.state_parts().iter().zip(without.state_parts()) {
            if *name != "video" {
                assert_eq!(*a, b, "{name} differs");
            }
        }
        assert_eq!(with.crtc_registers(), without.crtc_registers());
        assert_eq!(with.crtc_selected_register(), without.crtc_selected_register());
        assert_eq!(format!("{:?}", with.crtc_counters()), format!("{:?}", without.crtc_counters()));
        assert_eq!(with.ga_palette(), without.ga_palette());
        assert_eq!((with.ga_rmr(), with.ga_period()), (without.ga_rmr(), without.ga_period()));
        assert_eq!(with.ram_banks(), without.ram_banks());
    }

    /// A state the machine cannot take (another model, another RAM expansion) is refused, the
    /// machine left as it was.
    #[test]
    fn a_refused_state_changes_nothing() {
        let mut plus = MotherboardBuilder::default()
            .set_model(CpcModel::Cpc6128Plus)
            .build()
            .into_board::<bemu_chips::video::PlusAsic>();
        run(&mut plus, 1_000_000);
        let mut machine = Motherboard::default();
        run(&mut machine, 1_234_567);
        let before = machine.state_hash();
        assert!(machine.restore_state(&plus.save_state()).is_err());
        assert_eq!(machine.state_hash(), before);

        let mut expanded = Motherboard::default();
        expanded.plug_large_ram_expansion(4);
        run(&mut expanded, 1_000_000);
        assert!(machine.restore_state(&expanded.save_state()).is_err());
        assert_eq!(machine.state_hash(), before);
    }

    /// A CRTC changed, a disc flipped: the host changed the machine (a past kept starts again).
    #[test]
    fn a_host_change_is_another_machine() {
        // (a CRTC 1A, which becomes a 1B on its board)
        let mut builder = MotherboardBuilder::default();
        builder.set_crtc(CrtcType::Crtc1A);
        let mut machine = builder.build().into_board::<bemu_chips::video::Discrete40010<bemu_chips::crtc::Crtc1>>();
        machine.insert_disc(FdcDrive::A, Some(bemu_media::disc_image::DiscImage::formatted_data()));
        let identity = machine.host_identity();
        machine.fdc_mut().flip_disc(FdcDrive::A).unwrap();
        assert_ne!(machine.host_identity(), identity, "flipped");
        let identity = machine.host_identity();
        machine.change_crtc(CrtcType::Crtc1B).unwrap();
        assert_ne!(machine.host_identity(), identity, "another CRTC");
    }

    /// A disc written stays to be saved when a state from before is restored.
    #[test]
    fn a_restored_state_keeps_the_disc_to_save() {
        let mut machine = Motherboard::default();
        machine.insert_disc(FdcDrive::A, Some(bemu_media::disc_image::DiscImage::formatted_data()));
        let state = machine.save_state();
        machine.fdc_mut().edit_image(FdcDrive::A, |_| Ok(())).unwrap().unwrap();
        assert!(machine.fdc().is_modified(FdcDrive::A));
        machine.restore_state(&state).unwrap();
        assert!(machine.fdc().is_modified(FdcDrive::A));
    }

    /// The tape's head goes back where it was (the tape itself stays in the deck).
    #[test]
    fn a_restored_state_puts_the_tape_head_back() {
        // a pure tone: 2000 pulses of 1000 T-states
        let cdt = [b"ZXTape!\x1a\x01\x14".as_slice(), &[0x12, 0xe8, 0x03, 0xd0, 0x07]].concat();
        let mut machine = Motherboard::default();
        machine.insert_tape(Some(bemu_media::tape::Tape::from_cdt(&cdt).unwrap()));
        let deck = machine.tape.as_mut().unwrap();
        for _ in 0..12_345 {
            deck.advance_us(true);
        }
        let head = deck.head();
        let state = machine.save_state();
        let deck = machine.tape.as_mut().unwrap();
        for _ in 0..50_000 {
            deck.advance_us(true);
        }
        assert_ne!(deck.head(), head);
        machine.restore_state(&state).unwrap();
        assert_eq!(machine.tape.as_ref().unwrap().head(), head);
    }

    /// Saved on a tick inside an instruction (not on its boundary), during the firmware's boot:
    /// the machine restored, into itself or into a new one, runs on to the same state.
    #[test]
    fn a_restored_state_runs_on_as_the_original() {
        restored_runs_on(Motherboard::default);
    }

    /// The same on a 6128+: its ASIC (the cartridge's boot, the palette, the interrupts).
    #[test]
    fn a_restored_plus_runs_on_as_the_original() {
        restored_runs_on(|| {
            MotherboardBuilder::default()
                .set_model(CpcModel::Cpc6128Plus)
                .build()
                .into_board::<bemu_chips::video::PlusAsic>()
        });
    }

    fn restored_runs_on<V: VideoChips>(new: impl Fn() -> Board<V>) {
        let mut machine = new();
        run(&mut machine, 2_345_679);
        let (state, ram) = (machine.save_state(), ram_of(&machine));
        let at_save = machine.state_hash();
        run(&mut machine, 400_000);
        let expected = machine.state_hash();
        assert_ne!(at_save, expected, "the hash follows the machine");

        machine.restore_state(&state).unwrap();
        put_ram(&mut machine, &ram);
        run(&mut machine, 400_000);
        assert_eq!(machine.state_hash(), expected, "restored into itself");

        let mut other = new();
        other.restore_state(&state).unwrap();
        put_ram(&mut other, &ram);
        run(&mut other, 400_000);
        assert_eq!(other.state_hash(), expected, "restored into a new machine");
    }

    /// A state restored then saved again gives the same bytes: nothing in it is ordered at
    /// random (a `HashMap`'s order changes from a map to another).
    #[test]
    fn a_restored_state_saves_the_same_bytes() {
        let mut machine = Motherboard::default();
        run(&mut machine, 1_000_003);
        let state = machine.save_state();
        let mut other = Motherboard::default();
        other.restore_state(&state).unwrap();
        assert_eq!(other.save_state(), state);
    }

    #[test]
    fn a_state_of_another_version_is_refused() {
        let mut state = Motherboard::default().save_state();
        state[0] = state[0].wrapping_add(1);
        let error = Motherboard::default().restore_state(&state).unwrap_err();
        assert!(error.contains("version"), "{error}");
    }

    #[test]
    fn the_state_is_small() {
        let state = Motherboard::default().save_state();
        eprintln!("the state of a 6128: {} bytes", state.len());
        assert!(state.len() < 64 * 1024, "{} bytes", state.len());
    }
}
