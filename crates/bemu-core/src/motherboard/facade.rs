//! The machine as the host sees it: one [`Board`] built for its video chips (see
//! `bemu_chips::video`). Its variants are the boards there are; what they share is forwarded to
//! the one fitted, by `delegate!`: one choice per call, none in the board's own loop.
//!
//! What the facade does itself: what takes the whole machine (a trigger on the PC, which may
//! replace the board), and what moves a board's parts to another.

use super::*;
use bemu_chips::expansion_port::DeviceState;

/// The machine: its board, built for its video chips.
pub enum Motherboard {
    /// TRANSITION: the older Gate Array and a boxed CRTC (see `bemu_chips::video::Legacy`).
    Legacy(Board<Legacy>),
}

/// `$body` with `$board`, the board fitted.
macro_rules! on_board {
    ($machine:expr, $board:ident => $body:expr) => {
        match $machine {
            Motherboard::Legacy($board) => $body,
        }
    };
}

impl Default for Motherboard {
    fn default() -> Self {
        Motherboard::Legacy(Board::default())
    }
}

impl fmt::Debug for Motherboard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        on_board!(self, board => board.fmt(f))
    }
}

impl Motherboard {
    /// The board, for the tests that look at its parts.
    #[cfg(test)]
    pub(crate) fn into_board(self) -> Board<Legacy> {
        match self {
            Motherboard::Legacy(board) => board,
        }
    }

    /// Completely execute an opcode, handing every tick's video output (the gate array's RGB
    /// and sync) to `on_tick`, without allocating.
    #[inline]
    pub fn execute_next_opcode_with_video<F>(&mut self, on_tick: F)
    where
        F: FnMut((RgbLevels, Sync)),
    {
        on_board!(self, board => board.execute_next_opcode_with_video(on_tick));
        self.fire_due_pc_trigger();
    }

    /// Completly execute an opcode and returns the set of video information associated
    pub fn execute_next_opcode(&mut self) -> Vec<(RgbLevels, Sync)> {
        let video = on_board!(self, board => board.execute_next_opcode());
        self.fire_due_pc_trigger();
        video
    }

    /// Completely execute an opcode without collecting video samples.
    /// Useful for CPU-only test harnesses where frame data is not consumed.
    #[inline]
    pub fn execute_next_opcode_no_video(&mut self) {
        on_board!(self, board => board.execute_next_opcode_no_video());
        self.fire_due_pc_trigger();
    }

    /// The trigger of [`Self::on_pc`], run when the instruction just executed ended on its
    /// address (see `Board::due_pc_trigger`).
    #[inline]
    fn fire_due_pc_trigger(&mut self) {
        if let Some(action) = on_board!(self, board => board.due_pc_trigger()) {
            action(self);
        }
    }

    /// Run the trigger of [`Self::on_pc`] now (it did not fire: its address was never reached).
    pub fn fire_pc_trigger(&mut self) {
        if let Some(action) = on_board!(self, board => board.take_pc_trigger()) {
            action(self);
        }
    }


    /// What goes on when another machine replaces `other`: its tape deck, its tape recording
    /// and whether its I/O writes are watched.
    pub fn take_cassette_and_watches_from(&mut self, other: &mut Motherboard) {
        on_board!(other, other => on_board!(&mut *self, board => board.take_cassette_and_watches_from(other)))
    }

    delegate::delegate! {
        to match self {
            Motherboard::Legacy(board) => board,
        } {
            /// Fits (or removes) the Gate Array of the schematic, and tells the chips whose timing was
            /// fitted to the older one's clocks. Nothing changes if it is already so.
            pub fn fit_schematic_gate_array(&mut self, on: bool);
            pub fn cpu(&self) -> &Z80;
            pub fn cpu_mut(&mut self) -> &mut Z80;
            pub fn crtc(&self) -> &Crtc;
            pub fn crtc_mut(&mut self) -> &mut Crtc;
            /// Generate the picture (the default), or not: frames nobody sees (a fast-forward) run faster
            /// without it, with no other difference to the machine. See [`GateArray::set_video`].
            pub fn set_video(&mut self, on: bool);
            pub fn ga(&self) -> &GateArray;
            pub fn ga_mut(&mut self) -> &mut GateArray;
            pub fn ppi(&self) -> &Ppi;
            pub fn ppi_mut(&mut self) -> &mut Ppi;
            /// The PAL's memory mapping register (RAM banking), as last written.
            /// The upper ROM selected (the last number written to &DFxx).
            pub fn upper_rom_number(&self) -> u8;
            pub fn mmr(&self) -> u8;
            /// Set the MMR as if written to (a snapshot's), when RAM is banked.
            pub fn force_mmr(&mut self, value: u8);
            pub fn fdc(&self) -> &Fdc;
            pub fn fdc_mut(&mut self) -> &mut Fdc;
            /// Save the disc of `drive` to `file` (a DSK, an HFE, or `archive.zip[#entry]`) whenever the
            /// FDC wrote to it: when the motor stops, when another disc replaces it
            /// ([`Motherboard::insert_disc`]), and on [`Motherboard::save_modified_discs`]. None: never.
            pub fn set_disc_file(&mut self, drive: FdcDrive, file: Option<String>);
            /// Save the discs the FDC wrote to, to their files (see [`Motherboard::set_disc_file`]).
            pub fn save_modified_discs(&mut self);
            /// The files saved since the last call (a watcher should not take them for outside changes).
            pub fn take_saved_disc_files(&mut self) -> Vec<String>;
            /// Put `image` in `drive` (None ejects), the disc there saved first if it was written to.
            pub fn insert_disc(&mut self, drive: FdcDrive, image: Option<bemu_media::disc_image::DiscImage>);
            /// Put `tape` in the cassette deck (rewound, PLAY down: it plays when the CPC starts the
            /// motor); `None` ejects it.
            pub fn insert_tape(&mut self, tape: Option<bemu_media::tape::Tape>);
            /// Plug a card on the expansion port (after the ones already there).
            pub fn plug_expansion(&mut self, device: Box<dyn ExpansionDevice>);
            /// Plug a device on the printer port (in place of the one there).
            pub fn plug_printer(&mut self, device: Box<dyn PrinterDevice>);
            pub fn expansion_port(&self) -> Option<&ExpansionPort>;
            pub fn expansion_port_mut(&mut self) -> Option<&mut ExpansionPort>;
            pub fn printer_port_mut(&mut self) -> Option<&mut PrinterPort>;
            pub fn printer_port(&self) -> Option<&PrinterPort>;
            /// The sound chips of the cards, named (`right`, `left` for a PlayCity), for the sound
            /// export.
            pub fn expansion_sound_chips(&mut self) -> Vec<(&'static str, &mut bemu_chips::psg::Psg)>;
            /// Record what the CPC writes on its cassette port (File > Tape > Record), from now.
            pub fn start_tape_recording(&mut self);
            /// The recording, as a CDT (`None`: not recording).
            pub fn stop_tape_recording(&mut self) -> Option<Vec<u8>>;
            pub fn tape_recorder(&self) -> Option<&bemu_media::tape::TapeRecorder>;
            pub fn tape_deck(&self) -> Option<&bemu_media::tape::TapeDeck>;
            pub fn tape_deck_mut(&mut self) -> Option<&mut bemu_media::tape::TapeDeck>;
            pub fn psg(&self) -> &Psg;
            pub fn psg_mut(&mut self) -> &mut Psg;
            /// Start (`Some`) or stop (`None`) producing PSG audio samples - see
            /// [`AudioConfig`] for the format.
            pub fn set_audio_output(&mut self, config: Option<AudioConfig>);
            /// The PSG audio samples produced since the last call (interleaved
            /// left/right in stereo); empty when no audio output is configured.
            pub fn take_audio_samples(&mut self) -> Vec<f32>;
            pub fn keyboard(&self) -> &KeyboardMatrix;
            pub fn keyboard_mut(&mut self) -> &mut KeyboardMatrix;
            pub fn t_state_counter(&self) -> &Counter;
            pub fn nops_counter(&self) -> &Counter;
            pub fn nops_counter_mut(&mut self) -> &mut Counter;
            /// Press the reset button: the chips are reset and the CPU restarts at
            /// 0, as at power on (RAM is kept). [`Self::reset`] alone leaves the
            /// CPU's /WAIT low: it never runs again.
            pub fn restart(&mut self);
            /// Power the machine off and on: [`Self::restart`] with every RAM
            /// bank (extra pages and expansion included) cleared.
            pub fn power_cycle(&mut self);
            /// Reset all the components of the motherboard
            /// Set what reading a port that no chip decodes returns (the CPC leaves
            /// the bus floating: &FF unless something drives it).
            pub fn set_floating_bus(&mut self, value: u8);
            pub fn reset(&mut self);
            /// Execute one tick on all the components of the motherboard and returns the
            /// corresponding gate array information
            /// TODO check if it must be generated before or after
            pub fn tick(&mut self) -> (RgbLevels, Sync);
            /// Watch `address`: [`Self::pc_watch_hit`] tells whether an instruction there was reached since
            /// (`None`: no watch). One comparison per instruction while a watch is set: the typist waits so
            /// for the firmware to read the keyboard (see `Typist::when_waiting_for_a_key` in bemu-basic).
            pub fn watch_pc(&mut self, address: Option<u16>);
            /// Run `action` at the instruction boundary where the PC reaches `address`, once: the code
            /// of the firmware that waits for a key is in the mainline there, not in an interrupt, so
            /// a program can be started or a program put in memory. Replaces the previous trigger.
            pub fn on_pc(&mut self, address: u16, action: PcTrigger);
            /// The host changed what the machine is (a model, a ROM, a disc, a card, a reset).
            pub fn host_changed(&mut self);
            /// Which machine this is, and how many times the host changed it: a past kept of another
            /// identity is of another machine (see `bemu-rewind`).
            pub fn host_identity(&self) -> (u64, u64);
            /// The host changed the machine's memory while it ran (a BASIC program put in): a
            /// checkpoint follows (see `bemu-rewind`).
            pub fn host_edited(&mut self);
            /// How many times the host changed the machine while it ran (a trigger on the PC).
            pub fn host_edits(&self) -> u64;
            /// Whether a trigger waits for the PC (see [`Self::on_pc`]).
            pub fn has_pc_trigger(&self) -> bool;
            /// The machine runs again what it ran (`true`): its writes to the host are left out.
            pub fn set_replaying(&mut self, replaying: bool);
            /// Whether the watched address was reached (see [`Self::watch_pc`]).
            pub fn pc_watch_hit(&self) -> bool;
            /// Return the opcode that will be executed
            pub fn disassemble_next_instruction(&self) -> DisassembledInstruction;
            /// Disassemble a bunch of instruction given an address
            pub fn disassemble_instructions_from(&self, pc: u16, count: usize,) -> Vec<DisassembledInstruction>;
            /// Disassemble the instruction at the given address
            pub fn disassemble_instruction_at(&self, pc: u16) -> DisassembledInstruction;
            /// Execute the right amount of ticks to be sure next CPU tick will be in the start of an instruction
            pub fn tick_until_next_instruction(&mut self);
            /// Provides the memory configuration for a proper access
            /// Fill the extra RAM page `page` (a 128K snapshot's second 64K, ...).
            pub fn load_extra_ram_page(&mut self, page: usize, data: &[u8]);
            pub fn memory_config(&self) -> MemoryConfig;
            /// Changes the rom configuration of the machine
            pub fn force_rom_config(&mut self, config: RomConfig);
            /// Become a `model`: its ROMs, and RAM banking only on a 6128 (the
            /// MMR is then back to the base 64K). A CPC+ brings its CRTC 3; leaving one gives back the
            /// CRTC the CPC had before (CRTC 0 when there was none). Restart it afterwards.
            pub fn set_model(&mut self, model: CpcModel);
            /// Fit a CRTC of another type while the machine runs: the registers (masked as the new
            /// chip stores them), the selected register and the counters go over to the new chip, as a
            /// version 3 snapshot carries them, so the picture goes on where it was. CRTC 3 is inside the
            /// CPC+'s ASIC: a CPC+ takes no other, a CPC cannot take it (see [`Self::change_model`]).
            pub fn change_crtc(&mut self, crtc_type: CrtcType) -> Result<(), String>;
            /// Become another model while running, as [`Self::set_model`] then the reset button: the
            /// RAM, the discs, the tape, the cards on the ports and the extra RAM stay.
            pub fn change_model(&mut self, model: CpcModel);
            /// The RAM the CPU can reach in all, in KB: 64K without banking, else 64K and the extra
            /// pages.
            pub fn total_ram_kb(&self) -> usize;
            /// The RAM in all (64K to 576K, in 64K steps): the extra pages are added or removed, the
            /// ones kept keep what they hold. The model's own RAM (64K, 128K on a 6128) is
            /// `None`.
            pub fn set_total_ram_kb(&mut self, kb: Option<usize>) -> Result<(), String>;
            /// Unplug the first card of type `T` from the expansion port, the machine running on.
            pub fn unplug_expansion<T: ExpansionDevice>(&mut self) -> Option<Box<dyn ExpansionDevice>>;
            /// Plug `device` on the joystick port, in place of joystick 1 (the one there is unplugged).
            pub fn plug_joystick_port(&mut self, device: Box<dyn JoystickPortDevice>);
            /// Take the device off the joystick port: joystick 1 answers again.
            pub fn unplug_joystick_port(&mut self) -> Option<Box<dyn JoystickPortDevice>>;
            /// The device on the joystick port, if any.
            pub fn joystick_port(&self) -> Option<&dyn JoystickPortDevice>;
            pub fn joystick_port_mut(&mut self) -> Option<&mut dyn JoystickPortDevice>;
            /// Whether the device on the joystick port is a `T`.
            pub fn has_joystick_port<T: JoystickPortDevice>(&self) -> bool;
            /// A device plugged follows the mouse's moves (a mouse, not a light gun): the host can
            /// capture its pointer.
            pub fn wants_relative_pointer(&self) -> bool;
            /// The host's mouse moved (once a poll): the pointing devices plugged follow it.
            pub fn pointer(&mut self, pointer: &Pointer);
            /// Whether a card of type `T` is on the expansion port.
            pub fn has_expansion<T: ExpansionDevice>(&self) -> bool;
            /// Unplug whatever is on the printer port.
            pub fn unplug_printer(&mut self) -> Option<Box<dyn PrinterDevice>>;
            /// Put `cartridge` in the slot of a CPC+ (`None`: its system cartridge). Restart it
            /// afterwards, as the cartridge is changed with the power off.
            pub fn insert_cartridge(&mut self, cartridge: Option<bemu_chips::asic::Cartridge>);
            /// The cartridge in the slot of a CPC+ (`None`: its system cartridge, or a CPC).
            pub fn cartridge(&self) -> Option<&bemu_chips::asic::Cartridge>;
            /// The cartridge of a CPC+, the system one included (`None`: a CPC).
            pub fn any_cartridge(&self) -> Option<&bemu_chips::asic::Cartridge>;
            /// One byte of cartridge page `page` (a CPC+), whatever is paged.
            pub fn read_cartridge_byte(&self, page: u8, offset: u16) -> Option<u8>;
            /// The cartridge page upper ROM `number` reads (a CPC+; `None`: a ROM of its own, a CPC).
            pub fn cartridge_page_of_upper_rom(&self, number: u8) -> Option<u8>;
            /// The CPC+'s register page is at &4000-&7FFF now (RMR2 bits 4-3 at 3).
            pub fn register_page_mapped(&self) -> bool;
            /// One byte of the CPC+'s register page (`address` in &4000-&7FFF), as the CPU reads it
            /// there: `None` where no register answers (the RAM then), or on a CPC.
            pub fn read_register_page(&self, address: u16) -> Option<u8>;
            /// The CPC+'s ASIC.
            pub fn asic(&self) -> Option<&bemu_chips::asic::Asic>;
            /// The CPC+'s analogue input `channel` (0-7) reads `value` (0-&3F).
            pub fn set_analogue_input(&mut self, channel: usize, value: u8);
            /// The CPC+'s ASIC as a snapshot's "CPC+" chunk; `None` on a CPC.
            pub fn asic_snapshot_chunk(&self) -> Option<Vec<u8>>;
            /// Restore the CPC+'s ASIC from a snapshot's "CPC+" chunk.
            pub fn restore_asic_snapshot_chunk(&mut self, chunk: &[u8]) -> Result<(), String>;
            /// Fit `data` as upper ROM `slot` (`None` empties the slot: selecting it gives BASIC, as
            /// on a CPC).
            /// The ROM fitted in upper ROM `slot`, if any.
            pub fn upper_rom(&self, slot: u8) -> Option<&[u8]>;
            pub fn set_upper_rom(&mut self, slot: u8, data: Option<&[u8]>) -> Result<(), String>;
            /// Fit or remove a disc interface (a DDI-1 on a 464): AMSDOS as upper
            /// ROM 7 and the FDC on its ports.
            pub fn set_disc_interface(&mut self, fitted: bool);
            pub fn has_disc_interface(&self) -> bool;
            /// Whether the MMR banks RAM (6128, or RAM expansion).
            pub fn has_ram_banking(&self) -> bool;
            /// Fit the French ROMs (AZERTY) or the English ones: the French ones exist for the 6128 only.
            pub fn set_keyboard_layout(&mut self, layout: bemu_chips::keyboard::KeyboardLayout,) -> Result<(), String>;
            /// What the keys type, as the ROMs fitted say.
            pub fn keyboard_layout(&self) -> bemu_chips::keyboard::KeyboardLayout;
            pub fn model(&self) -> CpcModel;
            pub fn disable_lower_rom(&mut self);
            pub fn disable_upper_rom(&mut self);
            /// Change how many extra 64kb RAM pages are fitted, beyond the base
            /// 64kb every CPC has (1 = a stock 128K CPC 6128, the default; up to 7
            /// = a fully populated 512K expansion, the standard CPC6128-style RAM
            /// select's own limit). See [`Memory::set_extra_pages`]. For a real
            /// >512K expansion card (up to 4MB), use [`Self::plug_large_ram_expansion`]
            /// > instead - it calls this with the card's own bank count.
            pub fn set_extra_ram_pages(&mut self, pages: usize);
            /// All the RAM, as a snapshot stores it: the main 64K then, when RAM is banked, each extra
            /// page of the machine (not the banks of a large expansion card).
            pub fn ram_dump(&self) -> Vec<u8>;
            /// How many extra 64kb RAM pages are currently fitted.
            pub fn extra_ram_pages(&self) -> usize;
            /// Plugs a [`LargeRamExpansion`] (the standard Yarek/RAM7/CPC4MB-style
            /// >512K protocol, see `src/expansion.rs`) into the expansion port,
            /// > with `bank_count` 64kb banks fitted (up to 64 = 4MB) - the card's own
            /// > [`Page`]s, not `Memory`'s (see [`Expansion`]'s doc comment
            /// > for why). `Memory::additional_memory` (the CPC's own on-board extra
            /// > page) is left exactly as it was: real hardware wires a plugged-in
            /// > card to the same bus lines, so once one *is* plugged in,
            /// > `RamConfig::with_expansion_high_bits` always redirects every access
            /// > that would have reached it to the card instead - it becomes
            /// > unreachable, not explicitly resized away, matching the spec's own
            /// > note that a real card "replaces", not adds to, that internal page.
            pub fn plug_large_ram_expansion(&mut self, bank_count: usize);
            /// Removes whatever [`LargeRamExpansion`] was plugged in (a no-op if
            /// none was), reverting to the stock machine's own single extra page -
            /// automatically reachable again, since `memory_config()` stops calling
            /// `with_expansion_high_bits` at all once `large_ram_expansion` is
            /// `None`.
            pub fn unplug_large_ram_expansion(&mut self);
            /// How many 64kb banks the currently plugged-in `LargeRamExpansion`
            /// provides, if any - `None` on a stock machine.
            pub fn large_ram_expansion_bank_count(&self) -> Option<usize>;
            /// Write `buffer` at `addr` on, as the CPU would (the CPC+'s register page included).
            pub fn write_buffer(&mut self, addr: u16, buffer: &[u8]);
            /// Write one memory byte according to the memory configuration
            pub fn write_byte(&mut self, addr: u16, byte: u8);
            /// Write `word` at `addr` (low byte first), as the CPU would.
            pub fn write_word(&mut self, addr: u16, word: u16);
            /// Read one memory byte according to the memory configuration
            pub fn read_byte(&self, addr: u16) -> u8;
            /// Debug/diagnostic: one byte of a physical RAM bank, whatever the
            /// current CPU mapping, ROMs ignored.
            pub fn read_physical_ram(&self, page: bemu_chips::memory::PageNumber, bank: bemu_chips::memory::BankNumber, offset: u16,) -> u8;
            /// Record (`true`) or not (`false`, the default) the CPU's bus accesses
            /// for [`Self::take_bus_accesses`]. Watching does not change timing.
            pub fn watch_bus(&mut self, watch: bool);
            /// Record (`true`) or not (the default) the I/O writes alone, for [`Self::take_io_writes`]
            /// (a timing overlay): cheaper than [`Self::watch_bus`].
            pub fn watch_io_writes(&mut self, watch: bool);
            /// The I/O writes `(port, value)` since the last call (none when not watching).
            pub fn take_io_writes(&mut self) -> std::vec::IntoIter<(u16, u8)>;
            /// Follow (`true`) or not (`false`, the default) when the CRTC's VSYNC and HSYNC start, for
            /// [`Self::take_irregular_syncs`]. Watching does not change timing; starting again forgets
            /// the syncs seen before.
            pub fn watch_syncs(&mut self, watch: bool);
            /// Whether the syncs are followed ([`Self::watch_syncs`]).
            pub fn watches_syncs(&self) -> bool;
            /// The syncs that started an unusual time after the previous one of their kind, since the
            /// last call: a VSYNC not 312 lines (19968 NOPs) after the previous VSYNC, an HSYNC not 64
            /// NOPs after the previous HSYNC. Empty when not watching.
            pub fn take_irregular_syncs(&mut self) -> Vec<IrregularSync>;
            /// The accesses recorded since the last call (empty when not watching).
            pub fn take_bus_accesses(&mut self) -> Vec<BusAccess>;
            /// Where the CPU address `addr` lands under the current mapping.
            pub fn physical_address(&self, addr: u16) -> PhysicalAddress;
            /// How many 16K RAM banks exist: the base 64K plus the extra pages, on
            /// board or on an expansion card.
            /// Where a write to `addr` goes: always RAM, whatever ROM is read there.
            pub fn physical_address_for_write(&self, addr: u16) -> PhysicalAddress;
            pub fn physical_bank_count(&self) -> u16;
            /// One byte of a 16K RAM bank (see [`Self::physical_bank_count`]),
            /// whatever the CPU mapping. `None` for a bank that does not exist.
            pub fn read_bank_byte(&self, bank: u16, offset: u16) -> Option<u8>;
            /// Write one byte of a 16K RAM bank; `false` for a bank that does not
            /// exist.
            pub fn write_bank_byte(&mut self, bank: u16, offset: u16, byte: u8) -> bool;
            /// Write one byte of the base 64K RAM, whatever is mapped for the CPU
            /// (ROM overlays, extra RAM pages) - the counterpart of
            /// [`Self::read_video_ram_byte`].
            pub fn write_base_ram(&mut self, addr: u16, byte: u8);
            /// Read a byte the way the video hardware sees it: always from RAM, even
            /// where a ROM is currently overlaid for the CPU (the gate array fetches
            /// screen bytes from RAM regardless of the CPU's ROM mapping), and
            /// always from the CPC's fixed base 64K (banks 0-3), regardless of
            /// whatever extra RAM page the CPU's own MMR paging currently has
            /// banked in. On real hardware the gate array's video-fetch address
            /// lines are wired only to the base RAM ICs, entirely independently of
            /// the CPU's own memory mapping - a demo using the MMR to page in an
            /// extra 64K page (e.g. to hold an off-screen layer) never makes that
            /// page visible to the CRTC/GA, only to the CPU. So this deliberately
            /// never consults `self.memory_config()` at all: the standard identity
            /// config (`MemoryConfig::default()`, ROMs off, base Bank0-3) is the
            /// video hardware's *only* view, full stop.
            pub fn read_video_ram_byte(&self, addr: u16) -> u8;
            /// Read a byte as if the lower ROM was mapped in (and no upper ROM),
            /// whatever the CPU's current mapping is - e.g. to reach the firmware
            /// character matrix at &3800 while a ROM-disabled routine is running.
            pub fn read_lower_rom_byte(&self, addr: u16) -> u8;
            pub fn read_word(&self, addr: u16) -> u16;
            pub fn pc(&self) -> u16;
            pub fn sp(&self) -> u16;
            pub fn af(&self) -> u16;
            pub fn af2(&self) -> u16;
            pub fn iff1(&self) -> bool;
            pub fn bc(&self) -> u16;
            pub fn de(&self) -> u16;
            pub fn hl(&self) -> u16;
            pub fn ix(&self) -> u16;
            pub fn iy(&self) -> u16;
            pub fn a(&self) -> u8;
            pub fn b(&self) -> u8;
            pub fn d(&self) -> u8;
            pub fn h(&self) -> u8;
            pub fn ixh(&self) -> u8;
            pub fn iyh(&self) -> u8;
            pub fn c(&self) -> u8;
            pub fn e(&self) -> u8;
            pub fn l(&self) -> u8;
            pub fn x(&self) -> u8;
            pub fn y(&self) -> u8;
            pub fn set_pc(&mut self, value: u16);
            pub fn set_sp(&mut self, value: u16);
            pub fn set_af(&mut self, value: u16);
            pub fn set_bc(&mut self, value: u16);
            pub fn set_de(&mut self, value: u16);
            pub fn set_hl(&mut self, value: u16);
            pub fn set_ix(&mut self, value: u16);
            pub fn set_iy(&mut self, value: u16);
            pub fn is_aligned_with_new_instruction(&self) -> bool;
            /// The state of the chips and of the board, without the RAM, the media (discs, tape: but
            /// where the tape's head is), the cards' own state and the host's side (logs, watches, hooks).
            pub fn save_state(&self) -> Vec<u8>;
            /// Whether running on from a state saved now does what the machine does: `Err` names what
            /// a replay could not do again (a card with no state, or one using the host's files or
            /// network).
            pub fn replayable(&self) -> Result<(), String>;
            /// Back to a state of [`Motherboard::save_state`]. The RAM, the media, the ROMs and the host's
            /// side are left as they are.
            pub fn restore_state(&mut self, bytes: &[u8]) -> Result<(), String>;
            /// The state of [`Motherboard::save_state`] part by part, each named: what tells which chip
            /// two states differ by.
            pub fn state_parts(&self) -> Vec<(&'static str, Vec<u8>)>;
            /// The devices that keep their state (the cards, the printer port's, the joystick port's),
            /// and the names of those that keep none.
            pub fn device_state_list(&self) -> (Vec<&dyn DeviceState>, Vec<&'static str>);
            /// The devices of [`Motherboard::device_state_list`] that keep their state, to restore.
            pub fn device_states_mut(&mut self) -> Vec<&mut dyn DeviceState>;
            /// How many times the devices changed the host's files so far (see
            /// [`DeviceState::host_writes`]).
            pub fn host_writes(&self) -> u64;
            /// The state of each device that keeps one, by its record code ([`DeviceState`]), and the
            /// names of the devices that keep none.
            pub fn device_states(&self) -> (Vec<([u8; 4], Vec<u8>)>, Vec<&'static str>);
            /// Back to the states of [`Motherboard::device_states`]: each device takes the record of its
            /// code; one without its record is left as it is.
            pub fn restore_device_states(&mut self, records: &[([u8; 4], &[u8])]) -> Result<(), String>;
            /// All the RAM by 16K banks: the machine's (its 64K, then each extra page), then a large
            /// expansion card's.
            pub fn ram_banks(&self) -> Vec<&[u8; 0x4000]>;
            /// The banks of [`Motherboard::ram_banks`], to write.
            pub fn ram_banks_mut(&mut self) -> Vec<&mut [u8; 0x4000]>;
            /// A hash of the state and of the RAM: two machines with the same are in the same state, as
            /// far as what runs next.
            pub fn state_hash(&self) -> u64;
        }
    }
}
