//! The machine's whole state, as bytes: what a snapshot's `BEMU` chunk keeps beyond the SNA's
//! own chunks, and what a rewind checkpoint keeps. The chips' fields go through serde (postcard):
//! none can be forgotten. The RAM is apart ([`Motherboard::ram_banks`]): a checkpoint keeps only
//! the banks written since the previous one, a snapshot keeps it in its MEM chunks.

use super::*;

/// The encoding of [`Motherboard::save_state`]: a state of another version is refused (the
/// snapshot then loads from its standard chunks only).
pub const STATE_VERSION: u32 = 1;

impl Motherboard {
    /// The state of the chips and of the board, without the RAM, the media (discs, tape), the
    /// cards' own state and the host's side (logs, watches, hooks).
    pub fn save_state(&self) -> Vec<u8> {
        postcard::to_extend(&STATE_VERSION, Vec::new())
            .and_then(|bytes| postcard::to_extend(self, bytes))
            .expect("the machine's state encodes")
    }

    /// Back to a state of [`Motherboard::save_state`]. The RAM, the media, the ROMs and the host's
    /// side are left as they are.
    pub fn restore_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (version, rest) = postcard::take_from_bytes::<u32>(bytes)
            .map_err(|e| format!("not a bemu state: {e}"))?;
        if version != STATE_VERSION {
            return Err(format!(
                "a bemu state of version {version}, this bemu reads version {STATE_VERSION}"
            ));
        }
        let saved: Motherboard =
            postcard::from_bytes(rest).map_err(|e| format!("a damaged bemu state: {e}"))?;
        // Every field named: one added to the board has to be told here what a restore does
        // with it.
        let Motherboard {
            cpu,
            crtc,
            ga,
            pal,
            ppi,
            rom_selector,
            memory: _,
            asic,
            large_ram_expansion,
            fdc,
            tape: _,
            tape_recorder: _,
            cassette_idle,
            expansion_port: _,
            printer_port: _,
            joystick_port: _,
            io_write_serviced,
            us,
            trace_pc_from: _,
            trace_pc_to: _,
            trace_pc_min: _,
            last_traced_pc: _,
            io_read_serviced,
            floating_bus,
            delayed_writes,
            io_hold_ticks,
            io_hold_seen_busy,
            cached_input_byte,
            input_ticks,
            psg,
            keyboard,
            bus_log: _,
            disc_files: _,
            saved_disc_files: _,
            io_writes: _,
            sync_watch: _,
            model,
            crtc_before_plus,
            ram_banking,
            disc_interface,
            keyboard_layout,
            t_state_counter,
            nops_counter,
            pc_watch: _,
            pc_trigger: _,
        } = saved;
        self.cpu = cpu;
        self.crtc = crtc;
        self.ga = ga;
        self.pal = pal;
        self.ppi = ppi;
        self.rom_selector = rom_selector;
        self.asic = asic;
        match (&mut self.large_ram_expansion, large_ram_expansion) {
            (Some(mine), Some(saved)) => mine.restore(saved),
            (mine, saved) => {
                if mine.is_some() != saved.is_some() {
                    return Err("the state is of a machine with another RAM expansion".to_owned());
                }
            }
        }
        self.fdc.restore(fdc);
        self.cassette_idle = cassette_idle;
        self.io_write_serviced = io_write_serviced;
        self.us = us;
        self.io_read_serviced = io_read_serviced;
        self.floating_bus = floating_bus;
        self.delayed_writes = delayed_writes;
        self.io_hold_ticks = io_hold_ticks;
        self.io_hold_seen_busy = io_hold_seen_busy;
        self.cached_input_byte = cached_input_byte;
        self.input_ticks = input_ticks;
        self.psg.restore(psg);
        self.keyboard = keyboard;
        self.model = model;
        self.crtc_before_plus = crtc_before_plus;
        self.ram_banking = ram_banking;
        self.disc_interface = disc_interface;
        self.keyboard_layout = keyboard_layout;
        self.t_state_counter = t_state_counter;
        self.nops_counter = nops_counter;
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

    /// A hash of the state and of the RAM: two machines with the same are in the same state, as
    /// far as what runs next.
    pub fn state_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.save_state().hash(&mut hasher);
        for bank in self.ram_banks() {
            bank.hash(&mut hasher);
        }
        hasher.finish()
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn run(machine: &mut Motherboard, ticks: usize) {
        for _ in 0..ticks {
            machine.tick();
        }
    }

    fn ram_of(machine: &Motherboard) -> Vec<[u8; 0x4000]> {
        machine.ram_banks().into_iter().copied().collect()
    }

    fn put_ram(machine: &mut Motherboard, ram: &[[u8; 0x4000]]) {
        for (bank, saved) in machine.ram_banks_mut().into_iter().zip(ram) {
            *bank = *saved;
        }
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
        restored_runs_on(|| MotherboardBuilder::default().set_model(CpcModel::Cpc6128Plus).build());
    }

    fn restored_runs_on(new: impl Fn() -> Motherboard) {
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
