use smallvec::*;

use bemu_base::chip::*;
use bemu_base::counter::*;
use bemu_base::shortcut::{OnTheTicks, Shortcuts, Stepping};
use crate::video_out::VideoOut;
use bemu_chips::asic::AsicPin;
use bemu_chips::crtc::*;
use bemu_chips::z80::DisassembledInstruction;
use bemu_chips::expansion::{LargeRamExpansion, LargeRamExpansionPin, RamBankExpansion};
use bemu_chips::expansion_port::{
    ExpansionDevice, ExpansionPin, ExpansionPort, PrinterDevice, PrinterPin, PrinterPort, Rested,
};
use bemu_chips::fdc::{Fdc, FdcDrive, FdcPin};
use bemu_chips::ga::*;
use bemu_chips::ga40010::{GaPin, BUFFER_TICKS};
use bemu_chips::video::VideoChips;
use bemu_chips::cartridge_port::{CartridgeAnswer, CartridgeDevice};
use bemu_input::joystick_port::{JoystickPortDevice, Pointer};
use bemu_input::keyboard::KeyboardMatrix;
use bemu_chips::memory::*;
use bemu_chips::pal::*;
use bemu_chips::ppi::*;
use bemu_chips::psg::{AudioConfig, Psg, PsgPin};
use bemu_chips::z80::*;

use std::fmt;

/// FITTED: the period of the Gate Array's sequencer on which the board answers a memory read
/// of the Z80 (/MREQ and /RD low). The real RAM is strobed by the Gate Array's /CAS on a fixed
/// period too, three later; this one is where the board always answered, when the Z80 of the
/// emulator began every cycle with the microsecond.
const MEMORY_READ_PERIOD: u8 = 10;

/// The period of the Gate Array on which the stepper at the precision of a NOP gives it the
/// character the CRTC counted (on period 11): between the Z80's write (period 14) and the two
/// fetches the Gate Array itself would make (periods 0 to 9), so that a byte written while it
/// is shown is the byte seen.
const CHARACTER_PERIOD: u8 = 4;

/// The tape heard on a 464's speaker: the head's level, a square wave of ± this (a channel of the
/// AY at its loudest is 1/3 of the mix): under the music, as the deck's preamplifier makes it.
const TAPE_VOLUME: f32 = 0.06;

/// The CPU lines [`Motherboard::sync_chips_pins`] copies to the other chips, or decides from
const CPU_BUS_PINS: u64 = Z80Pin::A8 as u64
    | Z80Pin::A9 as u64
    | Z80Pin::A10 as u64
    | Z80Pin::A11 as u64
    | Z80Pin::A13 as u64
    | Z80Pin::A14 as u64
    | Z80Pin::A15 as u64
    | Z80Pin::D0 as u64
    | Z80Pin::D1 as u64
    | Z80Pin::D2 as u64
    | Z80Pin::D3 as u64
    | Z80Pin::D4 as u64
    | Z80Pin::D5 as u64
    | Z80Pin::D6 as u64
    | Z80Pin::D7 as u64
    | Z80Pin::Neg_IORQ as u64
    | Z80Pin::Neg_MREQ as u64
    | Z80Pin::Neg_RD as u64
    | Z80Pin::Neg_WR as u64
    | Z80Pin::Neg_M1 as u64;

mod builder;
mod cards;
mod disasm;
mod media;
mod memory;
mod model;
mod probes;
mod facade;
mod quarter;
mod run;
mod state;
pub use builder::MotherboardBuilder;
pub use disasm::{disassemble_bytes, disassemble_from};
pub use probes::{BusAccess, BusAccessKind, IrregularSync, SyncKind};
use probes::SyncWatch;
pub use quarter::{Fallback, Precision};
pub use facade::{Fit, Motherboard};
pub use run::{InterruptSource, InterruptsNow, IoWriteNotes, RunEnd};
use bemu_chips::video::mounts::*;
mod access_maps;
pub use access_maps::{AccessMaps, AddressMap, ACCESS_MAPS_BYTES};
pub use state::STATE_VERSION;

/// Motherboard of the AMstrad CPC
/// Some component are emulated at the lowest level as possible (Z80/CRTC) while
/// some others are partially emulated (GA/PAL) or totally ignored (RAM)
/// http://www.cpcwiki.eu/index.php/Default_I/O_Port_Summary
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(bound(serialize = "V: serde::Serialize", deserialize = "V: serde::de::DeserializeOwned"))]
pub struct Board<V: VideoChips> {
    cpu: Z80,
    /// The CRTC and the Gate Array (see `bemu_chips::video`).
    video: V,
    pal: Pal,
    ppi: Ppi<V::PpiKind>,
    rom_selector: UpperRomSelector,
    #[serde(skip, default = "Memory::placeholder")]
    memory: Memory,
    /// A card plugged into the expansion port extending RAM banking beyond
    /// the base machine's own 512K limit, if any (see `src/expansion.rs`).
    /// `None` is a stock machine - the common case, and the default.
    large_ram_expansion: Option<LargeRamExpansion>,
    fdc: Fdc,
    /// The cassette deck, with a tape in it.
    #[serde(skip)]
    tape: Option<Box<bemu_media::tape::TapeDeck>>,
    /// The cassette recorder, recording what the CPC writes on its cassette port.
    #[serde(skip)]
    tape_recorder: Option<Box<bemu_media::tape::TapeRecorder>>,
    /// The tape's sound kept off the 464's speaker (a choice of the emulator: on the real 464
    /// the head's preamplifier is wired to the speaker).
    #[serde(skip)]
    tape_speaker_off: bool,
    /// The expansion port, when a card is plugged on it (a PlayCity).
    expansion_port: Option<Box<ExpansionPort>>,
    /// The printer port, when a device is plugged on it (a Digiblaster).
    printer_port: Option<Box<PrinterPort>>,
    /// A device on the joystick port in place of joystick 1 (an AMX mouse, a light gun): it
    /// answers matrix line 9.
    #[serde(skip)]
    joystick_port: Option<Box<dyn JoystickPortDevice>>,
    /// The processor of a cartridge that has one (a C4CPC): see
    /// [`Motherboard::plug_cartridge_device`].
    #[serde(skip)]
    cartridge_device: Option<Box<dyn CartridgeDevice>>,
    /// The output cycle under way was already logged: a Z80 `OUT`'s request
    /// (`cpu_request_byte_output`) stays true for several ticks, the bus log and the I/O
    /// writes watched take it once, on its first tick (the chips act on their pins' edges).
    io_write_serviced: bool,
    /// Microseconds since the start and the PC jump trace (BEMU_TRACE_PC=<from us>)
    us: u64,
    #[serde(skip)]
    trace_pc_from: Option<u64>,
    #[serde(skip)]
    trace_pc_to: u64,
    #[serde(skip)]
    trace_pc_min: i32,
    #[serde(skip)]
    last_traced_pc: u16,
    /// What a read of a port nothing decodes returns.
    floating_bus: u8,
    /// The memory write on the CPU's pins (/MREQ and /WR low) that already reached memory: a
    /// write is held for several ticks and counts once.
    memory_written: Option<(u16, u8)>,
    /// The memory read on the CPU's pins was answered (see `MEMORY_READ_PERIOD`).
    #[serde(default)]
    memory_read_served: bool,
    /// A memory write on the Z80's pins that no RAM has taken (the Gate Array's /MWE has not
    /// fallen): address, byte. It is the debugger's: one left when the cycle ends is logged (the
    /// CPC+'s register page, see `log_write_no_ram_took`).
    #[serde(default)]
    write_pending: Option<(u16, u8)>,
    /// The byte the RAM put out on the last video /CAS, which the Gate Array latches two or
    /// three periods later.
    video_read: u8,

    psg: Psg,
    keyboard: KeyboardMatrix,

    /// The CPU's bus accesses, recorded for debuggers (watchpoints) while
    /// `Some` - see [`Motherboard::watch_bus`].
    #[serde(skip)]
    bus_log: Option<Vec<BusAccess>>,
    /// The addresses the CPU used since [`Motherboard::take_access_maps`], while `Some` (see
    /// [`Motherboard::keep_access_maps`]): the T-state they start at, and the maps.
    #[serde(skip)]
    access_maps: Option<(usize, AccessMaps)>,
    /// The files the discs of drives A and B are saved to when the FDC wrote to them (see
    /// [`Motherboard::set_disc_file`]), and those saved since [`Motherboard::take_saved_disc_files`].
    #[serde(skip)]
    disc_files: [Option<String>; 2],
    #[serde(skip)]
    saved_disc_files: Vec<String>,
    /// See [`Motherboard::take_changed_discs`].
    #[serde(skip)]
    changed_discs: [bool; 2],
    /// The I/O writes `(port, value)` since they were last taken, when watched.
    #[serde(skip)]
    io_writes: Option<Vec<(u16, u8)>>,
    /// The CRTC's syncs, when watched (see [`Motherboard::watch_syncs`]).
    #[serde(skip)]
    sync_watch: Option<SyncWatch>,

    model: CpcModel,
    /// The CRTC of the CPC before it became a CPC+ ([`Self::change_model`]).
    crtc_before_plus: CrtcType,
    /// The Gate Array's family the machine was built with (the video part `V` holds the chip:
    /// this is what it is called, kept on the ASIC boards for the CPC the machine goes back to).
    ga_type: GateArrayType,
    /// The MMR banks RAM: a 6128, or a RAM expansion on a 464/664.
    ram_banking: bool,
    /// A disc interface (AMSDOS and the FDC ports): a 664/6128, or a
    /// DDI-1 on a 464.
    disc_interface: bool,
    /// The ROMs' language, so what the keys type.
    keyboard_layout: bemu_input::keyboard::KeyboardLayout,

    // Counter of t-states (to be removed later)
    t_state_counter: Counter,
    // Counter of nops
    nops_counter: Counter,
    /// An address watched (see [`Motherboard::watch_pc`]), and whether an instruction there ran.
    #[serde(skip)]
    pc_watch: Option<(u16, bool)>,
    /// What to do when the PC reaches an address (see [`Motherboard::on_pc`]).
    #[serde(skip)]
    pc_trigger: Option<(u16, PcTrigger)>,
    /// This machine, among those the host made (a script's, a snapshot's), and how many times the
    /// host changed what it is (another model, a ROM, a disc, a card...): a past kept for a step
    /// back is of one machine as it was ([`Motherboard::host_identity`]).
    #[serde(skip, default = "new_id")]
    host_id: u64,
    #[serde(skip)]
    host_changes: u64,
    /// How many times the host changed the machine while it ran (a trigger on the PC): a
    /// replay cannot do it again, a checkpoint follows ([`Motherboard::host_edits`]).
    #[serde(skip)]
    host_edits: u64,
    /// The machine runs again what it ran (a step back): what it writes to the host (the tape
    /// recorded, the sound export's frames) is written already.
    #[serde(skip)]
    replaying: bool,
    /// How finely the board is stepped (see [`Precision`]): the host's choice, not a part of
    /// the machine's state.
    #[serde(skip)]
    precision: Precision,
    /// Why a board set to [`Precision::Auto`] gives up the detail of its picture for now, as
    /// its host says (not machine state).
    #[serde(skip)]
    fallback: Fallback,
    /// The last instruction took the short cuts: the picture is in the characters given to
    /// the Gate Array, not in its own pixels (see `Board::shortcut_take_over`). Not machine
    /// state: a machine just built or loaded has its picture in the chip's pixels.
    #[serde(skip)]
    short_cuts_ran: bool,
    /// Quarters of a microsecond stepped on the Z80's clock since the machine was built (see
    /// `quarter.rs`): the T-states that were not stepped on the ticks.
    #[serde(skip)]
    quarters_run: u64,
    /// Those of them that were quiet: one step, off the ticks (`Board::shortcut_quiet_quarter`).
    #[serde(skip)]
    quiet_quarters_run: u64,
    /// What the PSG's bus was last settled on, for the stepper on the Z80's clock (see
    /// `quarter::PsgBus`).
    #[serde(skip)]
    psg_bus: quarter::PsgBus,
    /// What the stepper left to do (see `quarter::Lazy`): not a part of the machine's state.
    #[serde(skip)]
    shortcut_lazy: quarter::Lazy,
}

/// What runs at an instruction boundary chosen by its address: [`Motherboard::on_pc`].
pub type PcTrigger = Box<dyn FnOnce(&mut Motherboard) + Send>;

impl<V: VideoChips> fmt::Debug for Board<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Board")
            .field("cpu", &self.cpu)
            .field("video", &self.video)
            .field("pal", &self.pal)
            .finish()
    }
}

impl<V: VideoChips> Default for Board<V> {
    fn default() -> Self {
        let mut motherboard = Board {
            cpu: Default::default(),
            video: Default::default(),
            pal: Default::default(),
            ppi: Default::default(),
            rom_selector: Default::default(),
            memory: Default::default(),
            large_ram_expansion: None,
            fdc: {
                // the drive turns and steps like a real one, unless BEMU_FAST_DISC is set
                let mut fdc = Fdc::default();
                fdc.set_realistic_timing(std::env::var("BEMU_FAST_DISC").is_err());
                if std::env::var("BEMU_FDC_LOG").is_ok() {
                    fdc.start_command_log();
                }
                fdc
            },
            tape: None,
            tape_recorder: None,
            tape_speaker_off: false,
            expansion_port: None,
            printer_port: None,
            joystick_port: None,
            cartridge_device: None,
            io_write_serviced: false,
            us: 0,
            trace_pc_from: std::env::var("BEMU_TRACE_PC")
                .ok()
                .and_then(|v| v.parse().ok()),
            trace_pc_to: std::env::var("BEMU_TRACE_PC_TO")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(u64::MAX),
            trace_pc_min: std::env::var("BEMU_TRACE_PC_MIN")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4),
            last_traced_pc: 0,
            floating_bus: 0xff,
            memory_written: None,
            memory_read_served: false,
            write_pending: None,
            video_read: 0xff,
            psg: Default::default(),
            keyboard: Default::default(),
            bus_log: None,
            access_maps: None,
            disc_files: [None, None],
            saved_disc_files: Vec::new(),
            changed_discs: [false; 2],
            io_writes: None,
            sync_watch: None,
            model: CpcModel::default(),
            crtc_before_plus: CrtcType::Crtc0,
            ga_type: GateArrayType::default(),
            ram_banking: true,
            disc_interface: true,
            keyboard_layout: Default::default(),

            t_state_counter: Default::default(),
            nops_counter: Default::default(),
            pc_watch: None,
            pc_trigger: None,
            host_id: new_id(),
            host_changes: 0,
            host_edits: 0,
            replaying: false,
            precision: Precision::from_env(),
            fallback: Fallback::None,
            short_cuts_ran: false,
            quarters_run: 0,
            quiet_quarters_run: 0,
            psg_bus: Default::default(),
            shortcut_lazy: Default::default(),
        };
        motherboard.stabilize_run();
        motherboard
    }
}

pub use bemu_base::model::CpcModel;

fn flag(on: bool) -> Flag {
    if on {
        Flag::Enable
    } else {
        Flag::Disable
    }
}

/// A new machine's [`Motherboard::host_identity`].
fn new_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// NOPs between two VSYNC starts on a standard screen: 312 lines of 64 NOPs.
pub const NOPS_PER_FRAME: usize = 312 * NOPS_PER_LINE;
/// NOPs between two HSYNC starts on a standard screen.
pub const NOPS_PER_LINE: usize = 64;

// Fields access
impl<V: VideoChips> Board<V> {
    #[inline]
    pub fn cpu(&self) -> &Z80 {
        &self.cpu
    }

    #[inline]
    pub fn cpu_mut(&mut self) -> &mut Z80 {
        &mut self.cpu
    }

    /// The CRTC (the board's own type for it: the host asks the `crtc_*` methods).
    #[inline]
    pub fn crtc(&self) -> &Crtc<V::Crtc> {
        self.video.crtc()
    }

    pub fn crtc_mut(&mut self) -> &mut Crtc<V::Crtc> {
        self.video.crtc_mut()
    }

    /// Generate the picture (the default), or not: frames nobody sees (a fast-forward) run faster
    /// without it, with no other difference to the machine.
    pub fn set_video(&mut self, on: bool) {
        self.video.ga_set_video(on);
    }

    /// The Gate Array (the board's own type for it: the host asks the `ga_*` methods).
    pub fn ga(&self) -> &V::Ga {
        self.video.ga()
    }

    pub fn ga_mut(&mut self) -> &mut V::Ga {
        self.video.ga_mut()
    }

    /// The video part (the board's own type for it).
    pub fn video(&self) -> &V {
        &self.video
    }

    pub fn video_mut(&mut self) -> &mut V {
        &mut self.video
    }

    delegate::delegate! {
        to self.video {
            /// The CRTC's type.
            pub fn crtc_type(&self) -> CrtcType;
            pub fn crtc_chip_name(&self) -> &'static str;
            /// R0 to R17 as written.
            pub fn crtc_registers(&self) -> [u8; 18];
            pub fn crtc_selected_register(&self) -> u8;
            pub fn crtc_counters(&self) -> CrtcCounters;
            /// The video memory address (MA) the CRTC counts.
            pub fn crtc_vma(&self) -> u16;
            /// CRTC register `r` as written.
            pub fn crtc_regs_r(&self, r: usize) -> u8;
            /// CRTC register `r` as the chip keeps it.
            pub fn crtc_register_value(&self, r: u8) -> u8;
            /// What a read of CRTC register `r` returns.
            pub fn crtc_do_read_register(&self, r: u8) -> u8;
            pub fn crtc_vsync(&self) -> bool;
            pub fn crtc_hsync(&self) -> bool;
            pub fn crtc_pin(&self, pin: CrtcPin) -> bool;
            /// The CRTC's registers, selected register and counters, as a snapshot holds them.
            pub fn crtc_restore(&mut self, regs: &[u8; 18], selected: u8, counters: Option<CrtcCounters>);
            /// CRTC register `r` written with `v` by no pin (a test, a debugger).
            pub fn crtc_write_register(&mut self, r: u8, v: u8);
            /// Log the CRTC's register writes from now.
            pub fn crtc_start_write_log(&mut self);
            /// The CRTC's register writes logged since.
            pub fn crtc_take_write_log(&mut self) -> Vec<(u8, u8, u8, u8, u8)>;
            /// The pens' and the border's colours, as hardware colour numbers.
            pub fn ga_palette(&self) -> [u8; 17];
            /// The same, as inks.
            pub fn ga_inks(&self) -> [Ink; 17];
            /// The pen the next ink write sets: 0-15, or 16 for the border.
            pub fn ga_selected_pen(&self) -> u8;
            /// The RMR (`0x80` | interrupt reset | ROM disables | mode).
            pub fn ga_rmr(&self) -> u8;
            /// The count of HSYNCs since the last interrupt (R52).
            pub fn ga_r52(&self) -> u8;
            /// The mode the pixels are decoded in.
            pub fn ga_mode(&self) -> u8;
            /// The mode written, which the next line takes.
            pub fn ga_next_mode(&self) -> u8;
            /// A Gate Array register written by no pin (a snapshot, a debugger).
            pub fn ga_load_register(&mut self, d: u8);
            /// The interrupt counter as a snapshot holds it.
            pub fn ga_load_r52(&mut self, count: u8);
            /// Whether the lower and the upper ROMs are paged in.
            pub fn ga_roms_paged(&self) -> (bool, bool);
            /// The CPC+'s video.
            pub fn ga_plus(&self) -> Option<&bemu_chips::asic::AsicVideo>;
            pub fn ga_plus_mut(&mut self) -> Option<&mut bemu_chips::asic::AsicVideo>;
            /// The Gate Array's sequencer (see `GaLike::ga_period`).
            pub fn ga_period(&self) -> u8;
        }
    }

    /// The PPI, whatever its kind (see [`bemu_chips::ppi::PpiKind`]).
    pub fn ppi(&self) -> &dyn PpiState {
        &self.ppi
    }

    pub fn ppi_mut(&mut self) -> &mut dyn PpiState {
        &mut self.ppi
    }

    /// The PAL's memory mapping register (RAM banking), as last written.
    /// The upper ROM selected (the last number written to &DFxx).
    pub fn upper_rom_number(&self) -> u8 {
        self.rom_selector.upper_rom_number()
    }

    pub fn mmr(&self) -> u8 {
        self.pal.mmr()
    }

    /// Set the MMR as if written to (a snapshot's), when RAM is banked.
    pub fn force_mmr(&mut self, value: u8) {
        if self.ram_banking {
            self.pal.force_mmr(value);
        }
    }

    pub fn fdc(&self) -> &Fdc {
        &self.fdc
    }

    pub fn fdc_mut(&mut self) -> &mut Fdc {
        &mut self.fdc
    }

    /// What the cards and the drives have for the user to know, once.
    pub fn take_notices(&mut self) -> Vec<String> {
        let mut notices = self.fdc.take_notices();
        if let Some(port) = &mut self.expansion_port {
            notices.extend(port.devices_mut().filter_map(|device| device.take_notice()));
        }
        notices
    }

    /// What goes on when another machine replaces `other`: its tape deck, its tape recording
    /// and whether its I/O writes are watched.
    pub fn take_cassette_and_watches_from<W: VideoChips>(&mut self, other: &mut Board<W>) {
        self.take_tape_deck_from(other);
        self.tape_recorder = other.tape_recorder.take();
        self.watch_io_writes(other.io_writes.is_some());
    }

    /// The CPC's side of the expansion port's pins this tick, and the cards' answer.
    fn tick_expansion_port<S: Stepping>(&mut self, stepping: S) {
        let cursor = self.video.crtc().get_pin(CrtcPin::CURSOR);
        if let Some(port) = self.expansion_port.as_deref_mut() {
            port.save_pins_state();
        }
        self.wires_to_expansion_port(stepping, cursor);
        if let Some(port) = self.expansion_port.as_deref_mut() {
            port.tick();
            // /NMI: the CPU latches its falling edge
            self.cpu.set_nmi_line(port.get_pin(ExpansionPin::Neg_NMI));
        }
    }

    /// The CPC's side of the expansion port's pins, as the chips have theirs.
    pub(super) fn wires_to_expansion_port<S: Stepping>(&mut self, stepping: S, cursor: bool) {
        // the Gate Array's /ROMEN and /RAMRD: a memory read, from a ROM or from the RAM
        let (romen, ramrd) = self.video.ga_memory_pins(stepping);
        self.z80_wires_to_expansion_port();
        if let Some(port) = self.expansion_port.as_deref_mut() {
            // the Gate Array's /ROMEN and /RAMRD, the CRTC's CURSOR
            bemu_base::set_pins!(port, ExpansionPin;
                Neg_ROMEN => romen, Neg_RAMRD => ramrd, CURSOR => cursor);
        }
    }

    /// The Z80's bus lines and clock on the expansion port's pins.
    pub(super) fn z80_wires_to_expansion_port(&mut self) {
        let Some(port) = self.expansion_port.as_deref_mut() else {
            return;
        };
        let cpu = &self.cpu;
        let address = cpu.get_address_from_pins();
        port.set_byte_on_pins(ExpansionPin::A0, address as u8);
        port.set_byte_on_pins(ExpansionPin::A8, (address >> 8) as u8);
        port.set_byte_on_pins(ExpansionPin::D0, cpu.get_data_from_pins());
        sync_pins(
            cpu,
            &[
                Z80Pin::Neg_MREQ, Z80Pin::Neg_M1, Z80Pin::Neg_RFSH, Z80Pin::Neg_IORQ,
                Z80Pin::Neg_RD, Z80Pin::Neg_WR, Z80Pin::Neg_HALT, Z80Pin::Neg_BUSACK,
                Z80Pin::Neg_CLK,
            ],
            port,
            &[
                ExpansionPin::Neg_MREQ, ExpansionPin::Neg_M1, ExpansionPin::Neg_RFSH,
                ExpansionPin::Neg_IORQ, ExpansionPin::Neg_RD, ExpansionPin::Neg_WR,
                ExpansionPin::Neg_HALT, ExpansionPin::Neg_BUSAK, ExpansionPin::CLK4,
            ],
        );
    }

    pub fn psg(&self) -> &Psg {
        &self.psg
    }

    pub fn psg_mut(&mut self) -> &mut Psg {
        &mut self.psg
    }

    /// Start (`Some`) or stop (`None`) producing PSG audio samples - see
    /// [`AudioConfig`] for the format.
    pub fn set_audio_output(&mut self, config: Option<AudioConfig>) {
        self.psg.set_audio_output(config);
    }

    /// The PSG audio samples produced since the last call (interleaved
    /// left/right in stereo); empty when no audio output is configured.
    pub fn take_audio_samples(&mut self) -> Vec<f32> {
        self.psg.take_samples()
    }

    pub fn keyboard(&self) -> &KeyboardMatrix {
        &self.keyboard
    }

    pub fn keyboard_mut(&mut self) -> &mut KeyboardMatrix {
        &mut self.keyboard
    }

    pub fn t_state_counter(&self) -> &Counter {
        &self.t_state_counter
    }

    pub fn nops_counter(&self) -> &Counter {
        &self.nops_counter
    }

    pub fn nops_counter_mut(&mut self) -> &mut Counter {
        &mut self.nops_counter
    }
}

impl<V: VideoChips> Board<V> {
    /// Press the reset button: the chips are reset and the CPU restarts at
    /// 0, as at power on (RAM is kept). [`Self::reset`] alone leaves the
    /// CPU's /WAIT low: it never runs again.
    pub fn restart(&mut self) {
        self.host_changed();
        // what was waiting for the old run's firmware is not for this one
        self.pc_trigger = None;
        self.pc_watch = None;
        // both ROMs paged in and BASIC selected, as a reset line leaves the machine: the firmware
        // starts at &0000 from the lower ROM, whatever the program that ran had paged out
        let mut roms = self.memory_config().0;
        roms.lower_rom = Flag::Enable;
        roms.upper_rom = Flag::Enable;
        roms.rom_number = 0;
        self.force_rom_config(roms);
        // (a large cartridge: its program starts in its first slot)
        if let Some(cartridge) = self.memory.cartridge_mut() {
            cartridge.set_slot(0);
        }
        // twice: where the Gate Array's sequencer stands when the Z80 leaves reset depends on what
        // the machine was doing (a reset of a machine that had run a while left it 2 ticks away
        // from a fresh machine's, which a demo as Logon System's Red Pill notices); a reset of a
        // machine just reset is always the same
        self.stabilize_run();
        self.stabilize_run();
    }

    /// Power the machine off and on: [`Self::restart`] with every RAM
    /// bank (extra pages and expansion included) cleared.
    pub fn power_cycle(&mut self) {
        for bank in 0..self.physical_bank_count() {
            for offset in 0..0x4000 {
                self.write_bank_byte(bank, offset, 0);
            }
        }
        // (a C4CPC loads its slot again; a card it can no longer read leaves its memory as it is)
        let _ = self.power_on_cartridge_device();
        self.fdc.power_on_devices();
        self.restart();
    }

    /// A memory write of the CPU reaches memory (and the debugger's bus log).
    /// The CPU's memory write of `byte` at `addr` lands (in the CPC's memory unless a card
    /// `taken` it).
    #[inline(always)]
    fn write_memory_now<S: Stepping>(&mut self, stepping: S, addr: u16, byte: u8, taken: bool) {
        // what the write replaces, for the debugger (only when it watches the bus)
        let previous = if self.bus_log.is_some() {
            match self.physical_address_for_write(addr) {
                PhysicalAddress::Ram { bank, offset } => {
                    self.read_bank_byte(bank, offset).unwrap_or(byte)
                }
                _ => byte,
            }
        } else {
            byte
        };
        if !taken {
            self.cpu_write_byte(stepping, addr, byte);
        }
        self.log_bus_write(addr, byte, previous);
    }

    #[inline]
    fn stabilize_run(&mut self) {
        self.reset();
        while !self.cpu.is_activated() {
            self.video.ga_clock_alone();
            self.sync_chips_pins_cold(); // just to get the front stuff
        }
    }

    /// Reset all the components of the motherboard
    /// Set what reading a port that no chip decodes returns (the CPC leaves
    /// the bus floating: &FF unless something drives it).
    pub fn set_floating_bus(&mut self, value: u8) {
        self.floating_bus = value;
    }

    pub fn reset(&mut self) {
        self.video.crtc_mut().reset();
        self.video.ga_reset();
        if let Some(asic) = self.video.plus_asic_mut() {
            asic.reset();
        }
        self.pal.reset();
        // the RESET line also reaches the PPI, the PSG and the FDC (a program may have left the
        // ports, the sound or the disc motor in any state)
        self.ppi.reset_line();
        self.psg.reset();
        // (the RESET line clears the motor flip-flop too)
        self.fdc.set_pin(FdcPin::MOTOR, false);
        self.fdc.save_pins_state();
        self.fdc.reset_line();
        if let Some(expansion) = &mut self.large_ram_expansion {
            expansion.reset();
        }
        if let Some(port) = &mut self.expansion_port {
            port.reset();
        }
        self.cpu.reset();

        for _ in 0..2 {
            self.sync_chips_pins_cold();
        }
    }

    /// [`Self::sync_chips_pins`] for a reset: one copy of it out of the tick's.
    #[cold]
    #[inline(never)]
    fn sync_chips_pins_cold(&mut self) {
        self.sync_chips_pins();
    }

    /// Execute one tick on all the components of the motherboard and returns the
    /// corresponding gate array information
    /// TODO check if it must be generated before or after
    pub fn tick(&mut self) -> (RgbLevels, Sync) {
        self.tick_at::<OnTheTicks, { quarter::ANY_TICK }>(OnTheTicks)
    }

    /// One tick of the board, for the two ways of stepping it.
    ///
    /// `AT` is [`quarter::ANY_TICK`] for [`Self::tick`], the reference: everything is done, as
    /// the pins say. For the stepper on the Z80's clock (`quarter.rs`) it is the place of the
    /// tick in its quarter of a microsecond, 0 (the Z80's T-state) to 3: the same statements in
    /// the same order, less what cannot happen on that tick or does nothing on it. Each thing
    /// left out says why where it is.
    ///
    /// With the permit of the short cuts (the stepper at the precision of a NOP, which only
    /// runs the boards with a Gate Array of their own): the Gate Array is clocked without its
    /// pixels, and the picture is made of the characters the CRTC counts, each given to the
    /// Gate Array on the tick the CRTC counted it (see `Ga::shortcut_tick_without_pixels`). The
    /// rest of the tick is the same: what the Z80 sees does not come from the pixels.
    #[inline(always)]
    pub(super) fn tick_at<S: Stepping, const AT: u8>(
        &mut self,
        stepping: S,
    ) -> (RgbLevels, Sync) {
        // (a place in the quarter is the stepper's: it comes with the permit of the short
        // cuts, which the ticks do not have)
        const {
            assert!(S::SHORTCUTS == (AT != quarter::ANY_TICK));
        }
        let stepped = S::SHORTCUTS;

        // (the stepper may have given the cards this tick: see `quarter::Lazy`)
        if self.expansion_port.is_some()
            && !stepping.shortcuts().is_some_and(|permit| self.shortcut_lazy.shortcut_cards_done(permit))
        {
            self.tick_expansion_port(stepping);
        }
        // the CPC+'s ASIC does the write to its register page it took from the Z80's pins
        self.video.asic_clock();
        // A write of the Z80. (The stepper: with /WR high there is only what a write left to
        // clear, and nothing was left on most ticks.)
        if !stepped
            || !self.cpu.get_pin(Z80Pin::Neg_WR)
            || self.io_write_serviced
            || self.memory_written.is_some()
            || (V::IS_PLUS && self.write_pending.is_some())
        {
            self.serve_write(stepping);
        }

        // Keep this order to avoid side effect mixing previous state and current state
        //
        // The CRTC's video counters advance on its character clock (CCLK),
        // but its CPU-facing register interface is asynchronous to that
        // clock: the CPU holds CS/RS/RW for a whole I/O cycle whatever CCLK
        // is doing. Running the register access only on CCLK edges (as it
        // used to) lets a short I/O cycle fall between two edges and never be
        // serviced, so e.g. a register read returned whatever the CPU had
        // left on the data bus. Access is idempotent for the duration of a
        // cycle (the data bus is stable), so servicing it on every tick is
        // safe.
        // (the CRTC counts its phase inside the character from its own CCLK pin)
        // (the stepper may have done the chip's part of this tick: see `quarter::Lazy`)
        let crtc_done =
            stepping.shortcuts().is_some_and(|permit| self.shortcut_lazy.shortcut_crtc_done(permit));
        if !crtc_done {
            // (the stepper gave the Gate Array the character the CRTC stands on: a write that
            // moves its DISPEN before the chip takes its bytes is theirs; not on a CPC+, whose
            // CRTC takes a write as it counts a character, never between two: no program of
            // `validation` moved it there, Shaker's modules included)
            let shown = stepping
                .shortcuts()
                .filter(|_| !V::IS_PLUS)
                .and_then(|permit| self.video.crtc().shortcut_display_a_write_may_move(permit));
            self.video.crtc_mut().clock_ticked();
            if self.video.crtc().is_activated() {
                if let Some(permit) = stepping.shortcuts() {
                    self.shortcut_psg_bus_taken(permit);
                }
                self.microsecond();
            } else {
                let crtc = self.video.crtc_mut();
                if crtc.must_execute_tick() {
                    crtc.execute_tick();
                }
                if let (Some(permit), Some(shown)) = (stepping.shortcuts(), shown) {
                    self.shortcut_display_moved(permit, shown, self.video.ga_period());
                }
            }
        }
        // The gate array blanks the pixels the very tick the CRTC drops
        // DE: it fetches the video bytes from the CRTC's address pins of the
        // current tick, so seeing DE one tick late made the border start (and
        // the paper end) a pixel late - the first pixel of the next fetched
        // byte leaked at the right edge of every line and the first pixel of
        // the line was lost.
        // (a wire: the CRTC moves DE itself within the characters of which one byte only is
        // displayed, see `Crtc::drive_display`; the Gate Array takes it from the CRTC's pin when
        // it is clocked)
        // Unlike the CRTC (whose is_activated() gates on CCLK - a genuinely
        // free-running clock unrelated to chip-select, since its internal
        // counters must advance regardless of CPU access), the PPI's
        // is_activated() gates on the falling edge of Neg_CS itself. Since
        // Neg_CS stays selected for the PPI's *whole* multi-tick read/write
        // window (not a single-tick pulse), that edge only fires on the
        // exact tick selection begins - which, depending on what Neg_RD/
        // Neg_WR happen to be doing at that precise tick, can easily miss
        // every genuine access, permanently freezing whatever the PPI last
        // read/wrote (e.g. the CPU polling PPI port B for VSYNC would never
        // observe it change). `Chip::tick()` already gates on the correct,
        // level-based `must_execute_tick()` internally, so call it
        // unconditionally here and let that internal check decide.
        //
        // (Both the PPI and the ROM number's latch below act while the Z80's /IORQ is low only:
        // their own select and strobe pins are made from it, see `sync_chips_pins`. Outside an
        // I/O cycle, most ticks, one test of the Z80's pin stands for the two chips' own.)
        let io_cycle = !self.cpu.get_pin(Z80Pin::Neg_IORQ);
        if io_cycle {
            self.ppi.tick();
        }
        match stepping.shortcuts() {
            // (only when one of its inputs moved)
            Some(permit) => {
                let clock = self.video.ga_cclk(permit);
                self.shortcut_sync_psg_when_due(permit, io_cycle, clock);
            },
            None => {
                let clock = self.video.ga_cclk(stepping);
                self.sync_psg(clock);
            },
        }
        self.video.watch_z80_acknowledge(stepping, &self.cpu);
        self.latches_on_the_io_bus(io_cycle);

        // A read of the Z80. (The stepper: with /RD and /IORQ high there is no memory read, no
        // input and no acknowledge, only the read served to forget, if one was.)
        if !stepped || io_cycle || !self.cpu.get_pin(Z80Pin::Neg_RD) || self.memory_read_served {
            self.handle_read_access(stepping);
        }

        // (the bus log takes an input or an acknowledge once, the byte the Z80 latched)
        let input = (self.bus_log.is_some() && self.cpu_reads_io())
            .then(|| (self.cpu.get_address_from_pins(), self.cpu.get_data_from_pins()));
        // The Z80's clock is the Gate Array's. (The stepper: it falls before the third tick of
        // a quarter and rises before the first, and at no other; the pin is not looked at.)
        debug_assert!(!stepped || self.cpu.is_downfront(Z80::clock_pin()) == (AT == 2));
        debug_assert!(!stepped || self.cpu.is_activated() == (AT == 0));
        if if stepped { AT == 2 } else { self.cpu.is_downfront(Z80::clock_pin()) } {
            self.cpu.falling_edge();
        }
        if if stepped { AT == 0 } else { self.cpu.is_activated() } {
            self.z80_t_state();
        }
        if let Some((addr, byte)) = input.filter(|_| !self.cpu_reads_io()) {
            self.log_bus(BusAccessKind::IoRead, addr, byte);
        }

        let ga_output = (self.video.rgb_levels(), self.video.sync());

        // the Gate Array. (The stepper: it has the Z80's control pins already but on the two
        // ticks the Z80 moves them on.)
        if let Some(permit) = stepping.shortcuts() {
            if self.video.ga_period() == CHARACTER_PERIOD {
                self.shortcut_give_character(permit);
            }
        }
        // (the last tick of an instruction: of a quarter the Z80 leaves at a boundary)
        let last = AT == 3 && self.cpu.at_instruction_start();
        self.clock_gate_array(stepping, !stepped || AT == 0 || AT == 2, last);

        // the INT wire, loaded by the cards: the Z80 sees the Gate Array pull it later
        if let Some(port) = &mut self.expansion_port {
            port.interrupt_wire(!self.video.ga_int_n(stepping));
        }

        // make the synchro between the pins of the various chips
        // TODO replace that by a real bus abstraction
        match stepping.shortcuts() {
            // (with the wires from the Z80 the quiet quarters before this tick left as they
            // were, see `quarter::Lazy`)
            Some(permit) => self.shortcut_wires_after_tick(permit),
            None => self.sync_chips_pins(),
        }

        ga_output
    }

    /// The latches of the Z80's I/O bus, which act on the levels of their pins: the printer
    /// port's, the PAL, the large RAM card's, and in an I/O cycle (`io_cycle`) the ROM
    /// number's.
    #[inline(always)]
    pub(super) fn latches_on_the_io_bus(&mut self, io_cycle: bool) {
        self.printer_latch();
        if self.ram_banking {
            self.pal.tick();
        }
        if let Some(expansion) = &mut self.large_ram_expansion {
            expansion.tick();
        }
        // Never ticked before at all - only its pins were kept in sync via
        // sync_pins, so `execute_tick()` (which latches the selected upper
        // ROM number from the data bus) never ran and `rom_number` stayed
        // at whatever `reset()`/`force_upper_rom_number()` last set it to,
        // regardless of what the CPU tried to select via `OUT`. No internal
        // counters here (no `pre_tick()` override), so - like the PPI -
        // ticking it unconditionally and letting `must_execute_tick()`
        // gate `execute_tick()` is correct.
        // (in an I/O cycle only, as the PPI)
        if io_cycle {
            self.rom_selector.tick();
        }
    }

    /// The printer port's latch, if a device is plugged there: the 74LS273 on the Z80's data
    /// bus, clocked by /IORQ, /WR and A12 ORed.
    #[inline(always)]
    pub(super) fn printer_latch(&mut self) {
        if let Some(printer) = &mut self.printer_port {
            let cpu = &self.cpu;
            printer.set_byte_on_pins(PrinterPin::BUS_D0, cpu.get_data_from_pins());
            let clk = cpu.get_pin(Z80Pin::Neg_IORQ) || cpu.get_pin(Z80Pin::Neg_WR) || cpu.get_pin(Z80Pin::A12);
            printer.set_pin(PrinterPin::CLK, clk);
            printer.tick();
        }
    }

    /// A T-state of the Z80, counted.
    #[inline(always)]
    pub(super) fn z80_t_state(&mut self) {
        self.cpu.tick(); // Virtually uses 4 cycles
        self.z80_t_state_done();
    }

    /// What the board does of a T-state the Z80 just had: the ASIC's look at its pins, the
    /// counts.
    #[inline(always)]
    pub(super) fn z80_t_state_done(&mut self) {
        // the CPC+'s ASIC watches the Z80's pins on each of its clocks, as the Z80 leaves
        // them: its bus cycles, its I/O cycles to the PPI it holds (/WAIT, wired with the
        // Gate Array's READY, see `sync_chips_pins`) while a DMA LOAD has the PSG
        self.video.watch_z80_clock(&self.cpu);
        self.t_state_counted();
    }

    /// The board's counts of a T-state the Z80 just had.
    #[inline(always)]
    pub(super) fn t_state_counted(&mut self) {
        self.t_state_counter.inc();

        // a microsecond counts from its first T-state: an instruction that ends inside one
        // has used it (the next one waits for the Gate Array there), so at an instruction
        // boundary the count is the microseconds the instructions took on a CPC
        if self.t_state_counter.value() % 4 == 1 {
            self.nops_counter.inc();
        }
    }

    /// [`Self::t_state_counted`], `t_states` times.
    #[inline(always)]
    pub(super) fn t_states_counted(&mut self, t_states: u8) {
        // (the microseconds started, before and after)
        let before = self.t_state_counter.value();
        let after = before.wrapping_add(usize::from(t_states));
        self.t_state_counter = after.into();
        let started = after.div_ceil(4) - before.div_ceil(4);
        self.nops_counter = (self.nops_counter.value() + started).into();
    }

    /// The character the CRTC counted, given to the Gate Array for the picture: its two bytes
    /// as they are where the Gate Array would have fetched them (after the Z80's write of the
    /// microsecond), each with the DISPEN of its half of the character.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_give_character(&mut self, permit: Shortcuts) {
        let bytes = self.shortcut_character_bytes(permit);
        self.video.shortcut_ga_character(permit, bytes);
        self.shortcut_give_under_border(permit, bytes);
    }

    /// After a character was given: the bytes under it where it is all border and an ASIC's
    /// soft scroll may show them. (The next character is the first to read them.)
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_give_under_border(&mut self, permit: Shortcuts, given: (Option<u8>, Option<u8>)) {
        if given == (None, None) && self.video.shortcut_shows_under_border(permit) {
            let address = self.video.crtc().get_address_from_pins() & !1;
            let bytes = (self.read_video_ram_byte(address), self.read_video_ram_byte(address | 1));
            self.video.shortcut_ga_under_border(permit, bytes);
        }
    }

    /// The two bytes of the character the CRTC counted (see [`Self::shortcut_give_character`]),
    /// each `None` where its half of the character is border.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_character_bytes(&self, permit: Shortcuts) -> (Option<u8>, Option<u8>) {
        let crtc = self.video.crtc();
        let (first, second) = crtc.shortcut_display_of_bytes(permit);
        let address = crtc.get_address_from_pins() & !1;
        (
            first.then(|| self.read_video_ram_byte(address)),
            second.then(|| self.read_video_ram_byte(address | 1)),
        )
    }

    /// The CRTC went through a tick a write of the Z80 could move its DISPEN on, otherwise
    /// than by counting a character (`shown`: the DISPEN of the two bytes of its character
    /// before the tick). The halves it moved for, of the character given last, that the Gate
    /// Array has not taken (`ga40010::BUFFER_TICKS`; on the tick the character is given, it
    /// is given after this), are given again. `period`: the Gate Array's, on that tick.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline(always)]
    pub(super) fn shortcut_display_moved(&mut self, permit: Shortcuts, shown: (bool, bool), period: u8) {
        let now = self.video.crtc().shortcut_display_of_bytes(permit);
        if now == shown {
            return;
        }
        let since = usize::from(period.wrapping_sub(CHARACTER_PERIOD) & 15);
        let halves = (
            now.0 != shown.0 && (1..=BUFFER_TICKS.0).contains(&since),
            now.1 != shown.1 && (1..=BUFFER_TICKS.1).contains(&since),
        );
        if halves.0 || halves.1 {
            let bytes = self.shortcut_character_bytes(permit);
            self.video.shortcut_ga_bytes_again(permit, bytes, halves);
        }
    }

    /// One period of the Gate Array: the video byte the RAM puts out, the Z80's pins and the
    /// bus on its own, its clock. `z80_moved`: the Z80's control pins may have moved since the
    /// period before (they do on a T-state and on the fall of its clock only).
    ///
    /// With the permit of the short cuts, the picture is made a character at a time (see
    /// [`Self::tick_at`]): no video byte is fetched, the bus on the Gate Array's side only
    /// carries the Z80's bytes (what a register is written with), and the Gate Array is
    /// clocked without its pixels.
    #[inline(always)]
    pub(super) fn clock_gate_array<S: Stepping>(
        &mut self,
        stepping: S,
        z80_moved: bool,
        last: bool,
    ) {
        // the RAM puts a video byte out when the video /CAS falls (the address bit 0 is
        // CCLK: low for the first byte of a character, high for the second); a write of the
        // Z80 comes on its own /CAS (the Gate Array's /MWE, see `serve_write`), never
        // between the two
        if !S::SHORTCUTS {
            if let Some(second) = self.video.video_fetch() {
                let address = self.video.crtc().get_address_from_pins() & !1 | u16::from(second);
                self.video_read = self.read_video_ram_byte(address);
            }
        }
        let video = self.video_read;
        let cpu = &self.cpu;
        // the 74LS244 puts the Z80's byte on the RAM's side of the bus while the Gate Array
        // enables it (as it did with its last period); the RAM's (video) byte is there otherwise
        let z80_byte = !self.video.ga_e244_n(stepping);
        let ga = self.video.ga_mut();
        // (the ticks copy them on every tick, whatever they are told: leaving a copy out is
        // a short cut)
        if z80_moved || !S::SHORTCUTS {
            sync_pins(
                cpu,
                &[Z80Pin::Neg_M1, Z80Pin::Neg_IORQ, Z80Pin::Neg_RD, Z80Pin::Neg_MREQ, Z80Pin::A15, Z80Pin::A14],
                ga,
                &[GaPin::Neg_M1, GaPin::Neg_IORQ, GaPin::Neg_RD, GaPin::Neg_MREQ, GaPin::A15, GaPin::A14],
            );
        }
        if z80_byte || !S::SHORTCUTS {
            let bus = if z80_byte { cpu.get_data_from_pins() } else { video };
            ga.set_byte_on_pins(GaPin::D0, bus);
        }
        // (the CRTC's lines: from its pins, see `VideoChips::clock_ga`)
        match stepping.shortcuts() {
            // (its output pins: written where the instruction ends, see
            // `Ga::shortcut_tick_without_pixels`)
            Some(permit) => self.video.shortcut_clock_ga_without_pixels(permit, last),
            None => self.video.clock_ga(),
        }
    }

    /// What the board does once a microsecond, on the CRTC's character clock: the printer, the
    /// tape and its recorder advance, the CRTC does its character, the CPC+'s ASIC its
    /// microsecond.
    ///
    /// True when the CPC+'s ASIC raised its raster interrupt on its Gate Array.
    #[inline(always)]
    pub(super) fn microsecond(&mut self) -> bool {
        self.microsecond_around_the_crtc();
        // a register access present on the character clock edge is taken before the character
        // is processed (an OUTI's I/O, from the start of its microsecond, counts for it) on the
        // chips that take the wrap back (CRTC 1); the others take it with the character
        // (see `CrtcChip::takes_edge_write_before_character`)
        {
            let crtc = self.video.crtc_mut();
            if crtc.takes_edge_write_before_character() && crtc.must_execute_tick() {
                crtc.execute_tick();
            }
        }
        self.video.wire_asic_crtc();
        self.video.crtc_mut().tick(); // Virtually uses 16 cycles
        // the CPC+: raster interrupt, DMA, split (the DMA reads the base 64K)
        if let Some((asic, crtc)) = self.video.plus_asic_and_crtc() {
            let (psg, memory) = (&mut self.psg, &self.memory);
            let raster = asic.microsecond(crtc, psg, |address| {
                memory.read(address, &MemoryConfig::default(), None)
            });
            if raster {
                self.video.raise_raster_interrupt();
            }
            return raster;
        }
        false
    }

    /// The board's microsecond, less the CRTC's character and the ASIC's: what is counted by the
    /// microsecond on it, the printer port's device, the tape and its recorder, the sound cards.
    #[inline(always)]
    pub(super) fn microsecond_around_the_crtc(&mut self) {
        let cards = self.sound_cards_fitted();
        let mut extra = if cards {
            self.expansion_sound()
        } else {
            [0.0; 2]
        };
        if let Some(printer) = &mut self.printer_port {
            printer.advance_us();
            self.ppi.set_pin(PpiPin::B6, printer.get_pin(PrinterPin::BUSY));
        }
        if let Some(tape) = &mut self.tape {
            // the cassette motor relay is port C's bit 4, the head's level port B's bit 7
            let motor = self.ppi.get_pin(PpiPin::C4);
            tape.advance_us(motor);
            self.ppi.set_pin(PpiPin::B7, tape.level());
            // the deck of a 464 (or 464 Plus): what the head reads is heard on the speaker while it runs
            if self.model.has_tape_on_speaker() && !self.tape_speaker_off {
                if tape.running() {
                    let level = if tape.level() { TAPE_VOLUME } else { -TAPE_VOLUME };
                    extra[0] += level;
                    extra[1] += level;
                }
                self.psg.set_extra_sound(extra, if cards { 0.5 } else { 1.0 });
            } else if cards {
                self.psg.set_extra_sound(extra, 0.5);
            }
        } else if cards {
            self.psg.set_extra_sound(extra, 0.5);
        }
        if let Some(recorder) = self.tape_recorder.as_mut().filter(|_| !self.replaying) {
            // the cassette write line is port C's bit 5
            recorder.advance_us(self.ppi.get_pin(PpiPin::C4), self.ppi.get_pin(PpiPin::C5));
        }
        self.us += 1;
        if let Some(from) = self.trace_pc_from {
            if self.us >= from && self.us < self.trace_pc_to {
                let pc = self.cpu.pc();
                if (i32::from(pc) - i32::from(self.last_traced_pc)).abs() > self.trace_pc_min {
                    eprintln!(
                        "PC {} {:04X} sp={:04X}",
                        self.us,
                        pc,
                        self.cpu.reg16(Reg16::Sp).value()
                    );
                }
                self.last_traced_pc = pc;
            }
        }
    }

    /// Manage the operations where CPU requests a write: its memory write or its output on
    /// the bus, if any. `from_pins`: see [`Self::cpu_memory_config`].
    #[inline(always)]
    pub(super) fn serve_write<S: Stepping>(&mut self, stepping: S) {
        let strobe = !self.video.ga_mwe_n(stepping);
        self.serve_write_with(stepping, strobe);
    }

    /// [`Self::serve_write`], the Gate Array's write strobe of the RAM (its /MWE low) being
    /// `strobe`.
    #[inline(always)]
    pub(super) fn serve_write_with<S: Stepping>(&mut self, stepping: S, strobe: bool) {
        if self.cpu_request_byte_write() {
            let addr = self.cpu.get_address_from_pins();
            let byte = self.cpu.get_data_from_pins();
            // RAMDIS: a card takes the write (a Multiface's RAM), the CPC's RAM keeps its byte
            let taken = self
                .expansion_port
                .as_ref()
                .is_some_and(|port| port.get_pin(ExpansionPin::RAMDIS));
            // the Z80 holds /WR from its T2 until /WAIT lets the cycle end, and the write counts
            // once: the Gate Array of the schematic strobes the RAM (/MWE) in the T-state READY
            // is high on
            if self.memory_written != Some((addr, byte)) {
                if strobe {
                    self.write_memory_now(stepping, addr, byte, taken);
                    self.memory_written = Some((addr, byte));
                    self.write_pending = None;
                } else if V::IS_PLUS {
                    // the CPC+'s ASIC keeps /MWE high through a write to its register page,
                    // which it takes from the Z80's pins itself (see `Asic::watch_bus`): no RAM
                    // is written, and the write is logged as it ends (below)
                    self.write_pending = Some((addr, byte));
                }
            }
            self.io_write_serviced = false;
        } else if self.cpu_request_byte_output() {

            // the chips take the write from their pins (see `sync_chips_pins`): the bus log and
            // the I/O writes watched take it once, on its first tick
            if !self.io_write_serviced {
                let addr = self.cpu.get_address_from_pins();
                let byte = self.cpu.get_data_from_pins();
                self.log_bus(BusAccessKind::IoWrite, addr, byte);
                if let Some(writes) = &mut self.io_writes {
                    writes.push((addr, byte));
                }
            }
            self.io_write_serviced = true;
            self.memory_written = None;
            self.log_write_no_ram_took();
        } else {
            self.io_write_serviced = false;
            self.memory_written = None;
            self.log_write_no_ram_took();
        }
    }

    /// A memory write of the Z80 ended with /MWE high all along (the CPC+'s register page): it
    /// goes to the debugger's bus log now.
    #[inline(always)]
    fn log_write_no_ram_took(&mut self) {
        if V::IS_PLUS {
            if let Some((addr, byte)) = self.write_pending.take() {
                self.log_bus_write(addr, byte, byte);
            }
        }
    }

    /// Address decode for the disk interface (motor control latch, FDC
    /// status/data registers). Cross-checked against the NEC uPD765A/B
    /// datasheet's register addressing (`doc/fdc.upd765ab.pdf`) and the
    /// well-known CPC port conventions &FA7E/&FB7E/&FB7F: only A15-A8, A7
    /// and (for the FDC's own two registers) A0 are actually decoded by the
    /// hardware - firmware just always uses those conventional addresses.
    #[inline]
    fn is_fdc_motor_addr(addr: u16) -> bool {
        (addr & 0xff80) == 0xfa00
    }

    /// The FDC's registers (&FB7E the status, &FB7F the data: A0 picks).
    #[inline]
    fn is_fdc_addr(addr: u16) -> bool {
        (addr & 0xff80) == 0xfb00
    }

    /// A card holds ROMDIS or RAMDIS for the memory read on the bus: the CPC's ROM or RAM is
    /// off, the card's byte is read instead.
    fn card_takes_memory_read(&self) -> bool {
        self.expansion_port.as_ref().is_some_and(|port| {
            let rom = !port.get_pin(ExpansionPin::Neg_ROMEN);
            (rom && port.get_pin(ExpansionPin::ROMDIS))
                || (!rom && port.get_pin(ExpansionPin::RAMDIS))
        })
    }

    /// Manage the operations where CPU requests a read. `from_pins`: see
    /// [`Self::cpu_memory_config`].
    #[inline(always)]
    pub(crate) fn handle_read_access<S: Stepping>(&mut self, stepping: S) {
        if self.cpu_request_byte_read() {
            // the Z80 holds /MREQ and /RD from its T1 until /WAIT lets its T2 end: the memory
            // answers once, on its period
            if self.memory_read_served {
                // The CPC+'s ASIC drives the register it answers with for as long as the cycle
                // lasts, and the bus is a wire: the Z80 latches what is there in its T3. DCSR
                // is the register that changes meanwhile (a DMA channel raises its flag, see
                // `Asic::microsecond`): a real 6128+ reads the flag of the very microsecond
                // (CLAUDESTRAD's PLUSDMA, photographed: 40 us after the raster interrupt).
                // Answered once, a tick before the ASIC's microsecond, the read missed it.
                if let Some(byte) =
                    self.video.plus_asic().and_then(|asic| asic.driven_byte(AsicPin::D0))
                {
                    if !self.card_takes_memory_read() {
                        self.cpu.set_data_on_pins(byte);
                    }
                }
                return;
            }
            if self.video.ga_period() != MEMORY_READ_PERIOD {
                return;
            }
            self.answer_memory_read(stepping);
        } else if self.cpu_acknowledges() {
            self.memory_read_served = false;
            // An interrupt acknowledge (/M1 and /IORQ, /RD high: no chip of the board is read):
            // the bus carries the vector of the interrupt's source, the CPC+'s ASIC (it saw the
            // acknowledge begin on the Z80's pins, see `Asic::watch_bus`) or a card, or floats.
            // The Z80 reads it in its T2.
            let byte = self
                .video
                .plus_asic()
                .and_then(|asic| asic.driven_byte(AsicPin::D0))
                .or_else(|| {
                    self.expansion_port
                        .as_ref()
                        .and_then(|port| port.driven_byte(ExpansionPin::D0))
                })
                .unwrap_or(0xff);
            self.cpu.set_data_on_pins(byte);
        } else if self.cpu_request_byte_input() {
            self.memory_read_served = false;
            // An input: the chips that answer drive the data bus as long as the cycle lasts,
            // from their pins; the Z80 latches it itself, on its clock's falling edge in T3 (its
            // /WAIT, the Gate Array's READY, says which T3), and ends the cycle (see
            // `Z80::falling_edge`).
            let byte = self.input_byte();
            self.cpu.set_data_on_pins(byte);
        } else {
            self.memory_read_served = false;
        }
    }

    /// The memory answers the read on the Z80's pins: a ROM or the RAM, as the Gate Array's
    /// /ROMEN and /RAMRD say. `from_pins`: see [`Self::cpu_memory_config`].
    #[inline(always)]
    pub(super) fn answer_memory_read<S: Stepping>(&mut self, stepping: S) {
        // a ROM or the RAM: the Gate Array's /ROMEN and /RAMRD say which
        let (romen, ramrd) = self.video.ga_memory_pins(stepping);
        debug_assert!(romen != ramrd, "a read selects a ROM or the RAM");
        self.answer_memory_read_with(stepping, !romen);
    }

    /// [`Self::answer_memory_read`], from a ROM (the Gate Array's /ROMEN low) or not.
    #[inline(always)]
    pub(super) fn answer_memory_read_with<S: Stepping>(&mut self, stepping: S, rom: bool) {
        self.memory_read_served = true;
        let addr = self.cpu.get_address_from_pins();
        let byte = self.byte_for_the_z80(stepping, addr, rom);
        if self.cpu.get_pin(Z80Pin::Neg_M1) {
            // (a data read: the CPC+'s ASIC sees it on the Z80's pins, for its sprites)
            self.log_bus(BusAccessKind::MemoryRead, addr, byte);
        }
        self.cpu.set_data_on_pins(byte);
    }

    /// The byte a memory read of the Z80 gets at `addr`, from a ROM or not: the CPC's own, a
    /// card's, a cartridge's.
    #[inline(always)]
    pub(super) fn byte_for_the_z80<S: Stepping>(&mut self, stepping: S, addr: u16, rom: bool) -> u8 {
        let mut byte = self.cpu_read_byte(stepping, addr, rom);
        if self.card_takes_memory_read() {
            // ROMDIS and RAMDIS take the CPC's ROM and RAM off the bus: a card's byte instead
            byte = self
                .expansion_port
                .as_ref()
                .and_then(|port| port.driven_byte(ExpansionPin::D0))
                .unwrap_or(self.floating_bus);
        }
        if rom && self.cartridge_device.is_some() {
            self.cartridge_was_read(stepping, addr);
        }
        if rom && self.memory.reads_choose_slot(addr) {
            self.cartridge_slot_was_read(stepping, addr);
        }
        byte
    }

    /// The page on the cartridge's address pins for a ROM read at `addr`.
    fn cartridge_page_read<S: Stepping>(&self, stepping: S, addr: u16) -> u8 {
        let config = self.cpu_memory_config(stepping, addr, true);
        if addr >= 0xc000 {
            config.0.upper_rom_page
        } else {
            config.0.lower_rom_page & 7
        }
    }

    /// The last bytes of a page of a cartridge in slots were read: another slot, maybe.
    #[cold]
    fn cartridge_slot_was_read<S: Stepping>(&mut self, stepping: S, addr: u16) {
        let page = self.cartridge_page_read(stepping, addr);
        if let Some(cartridge) = self.memory.cartridge_mut() {
            cartridge.was_read(page, addr & 0x3fff);
        }
    }

    /// The cartridge's own processor sees the ROM read at `addr` on the cartridge's address pins.
    #[cold]
    fn cartridge_was_read<S: Stepping>(&mut self, stepping: S, addr: u16) {
        let page = self.cartridge_page_read(stepping, addr);
        let Some(device) = &mut self.cartridge_device else {
            return;
        };
        match device.read(page, addr & 0x3fff) {
            CartridgeAnswer::Nothing => {}
            CartridgeAnswer::Write(runs) => {
                if let Some(cartridge) = self.memory.cartridge_mut() {
                    for (address, bytes) in runs {
                        cartridge.write(address, &bytes);
                    }
                }
            }
            CartridgeAnswer::Load(cartridge) => {
                self.memory.insert_cartridge(Some(*cartridge), self.keyboard_layout);
            }
        }
    }

    #[inline]
    fn cpu_request_byte_read(&self) -> bool {
        !self.cpu.get_pin(Z80Pin::Neg_RD) && !self.cpu.get_pin(Z80Pin::Neg_MREQ)
    }

    #[inline]
    fn cpu_request_byte_write(&self) -> bool {
        !self.cpu.get_pin(Z80Pin::Neg_WR) && !self.cpu.get_pin(Z80Pin::Neg_MREQ)
    }

    #[inline]
    fn cpu_request_byte_input(&self) -> bool {
        !self.cpu.get_pin(Z80Pin::Neg_RD) && !self.cpu.get_pin(Z80Pin::Neg_IORQ)
    }

    /// An input or an interrupt acknowledge under way: the Z80 is about to take the data bus.
    #[inline]
    pub(super) fn cpu_reads_io(&self) -> bool {
        self.cpu_request_byte_input() || self.cpu_acknowledges()
    }

    /// An interrupt acknowledge: /M1 and /IORQ low.
    #[inline]
    fn cpu_acknowledges(&self) -> bool {
        !self.cpu.get_pin(Z80Pin::Neg_M1) && !self.cpu.get_pin(Z80Pin::Neg_IORQ)
    }

    #[inline]
    fn cpu_request_byte_output(&self) -> bool {
        !self.cpu.get_pin(Z80Pin::Neg_WR) && !self.cpu.get_pin(Z80Pin::Neg_IORQ)
    }

    /// Completely execute an opcode, handing every tick's video output (the
    /// gate array's RGB and sync) to `on_tick`, without allocating.
    #[inline]
    pub fn execute_next_opcode_with_video<F>(&mut self, on_tick: F)
    where
        F: FnMut((RgbLevels, Sync)),
    {
        let mut on_tick = on_tick;
        self.execute_next_opcode_internal(&mut on_tick);
    }

    /// Completely execute an opcode, its picture going to `out` (a monitor: at the precision
    /// of a NOP it is then given the ticks in rows, see [`VideoOut`]).
    #[inline]
    pub fn execute_next_opcode_into<O: VideoOut>(&mut self, out: &mut O) {
        self.execute_next_opcode_internal(out);
    }

    /// One instruction on the ticks, the reference: a tick at a time until the Z80 is at the
    /// start of the next one. (A function of its own, so that what the other way of stepping
    /// becomes does not move the code made of this loop.)
    #[inline(never)]
    fn instruction_on_the_ticks<O: VideoOut>(&mut self, out: &mut O) {
        let mut has_executed_first_state_counter = false;
        let mut has_finished_z80_execution = false;

        // execute the whole stuff as soon as it is necessary
        loop {
            out.tick(self.tick());

            has_executed_first_state_counter |= !self.cpu.at_instruction_start();

            if has_executed_first_state_counter && self.cpu.is_downfront(Z80::clock_pin()) {
                has_finished_z80_execution = true;
            }

            if self.cpu.is_activated()
                && self.cpu.at_instruction_start()
                && has_executed_first_state_counter
                && has_finished_z80_execution
            {
                break;
            }
        }
    }

    #[inline]
    fn execute_next_opcode_internal<O: VideoOut>(&mut self, out: &mut O) {
        self.instructions_until(out, |_, _| true);
    }

    /// Instructions one after the other, until `ended`, asked after each, says that it was the
    /// last. With the short cuts the machine is only as the ticks leave it once it has:
    /// meanwhile the Z80 and the memory are, not the other chips (see
    /// `shortcut_instructions_in_quarters`), and `ended` may look at them alone; a frame may
    /// come to `out` a few instructions later than on the ticks.
    #[inline]
    pub(super) fn instructions_until<O: VideoOut>(
        &mut self,
        out: &mut O,
        mut ended: impl FnMut(&mut Self, &mut O) -> bool,
    ) {
        assert!(
            self.cpu.at_instruction_start(),
            "We have to start by a new opcode"
        );
        self.instruction_starts();
        if let Some(permit) = self.shortcut_permit() {
            // on the Z80's clock (see `quarter.rs`)
            if !self.short_cuts_ran {
                self.shortcut_take_over(permit);
            }
            self.shortcut_instructions_in_quarters(permit, out, |board, out| {
                board.instruction_ended();
                let last = ended(board, out);
                if !last {
                    board.instruction_starts();
                }
                last
            });
        } else {
            self.short_cuts_ran = false;
            loop {
                self.instruction_on_the_ticks(out);
                self.instruction_ended();
                if ended(self, out) {
                    break;
                }
                self.instruction_starts();
            }
        }
    }

    /// What the debugger notes of an instruction about to run.
    #[inline(always)]
    fn instruction_starts(&mut self) {
        if let Some((_, maps)) = &mut self.access_maps {
            maps.executed.set(self.cpu.pc());
        }
    }

    /// The watch on the PC ([`Self::watch_pc`]) sees where the instruction left it.
    #[inline(always)]
    fn instruction_ended(&mut self) {
        // A replay runs again what the triggers did: the edits are in the checkpoints.
        if self.replaying {
            return;
        }
        if let Some((address, hit)) = &mut self.pc_watch {
            *hit |= self.cpu.pc() == *address;
        }
        // (a trigger on the PC is fired by the `Motherboard`: it takes the whole machine, see
        // `Board::due_pc_trigger`)
    }

    /// Completly execute an opcode and returns the set of video information associated
    pub fn execute_next_opcode(&mut self) -> Vec<(RgbLevels, Sync)> {
        let mut video = Vec::with_capacity(32);
        self.execute_next_opcode_internal(&mut |ga_output: (RgbLevels, Sync)| video.push(ga_output));
        video
    }

    /// Completely execute an opcode without collecting video samples.
    /// Useful for CPU-only test harnesses where frame data is not consumed.
    #[inline]
    pub fn execute_next_opcode_no_video(&mut self) {
        self.execute_next_opcode_internal(&mut |_: (RgbLevels, Sync)| {});
    }

    /// Drive the PSG's bus protocol from PPI port A/C, exactly the way real
    /// hardware wires it: port A *is* the PSG's data bus (DA0-7), and port
    /// C bits 7/6 are BDIR/BC1 (bits 0-3 select the keyboard row read back
    /// through register 14 - see `psg.rs` and `keyboard.rs`). `clock`: the level of the 1 MHz
    /// clock on its pin.
    pub(super) fn sync_psg(&mut self, clock: bool) {
        // Deliberately unconditional (no dedup on port C's resulting byte
        // vs. last time): two genuinely separate writes/latches can use
        // the identical control byte while Port A's data differs between
        // them (e.g. the firmware's own keyboard-scan routine latching
        // PSG register 14 via the same BDIR/BC1 pulse pattern another
        // routine, like a music player, just used for a different
        // register) - a dedup keyed only on port C's value silently
        // dropped the second, *intended* latch, since nothing about port
        // C's own byte looked different. `Psg::bus_cycle` is idempotent
        // for repeated identical (control, data_bus) pairs - the same
        // write/latch/read landing again every tick for the ~8 ticks of
        // one CPU instruction's bus-active window is harmless - so there
        // is no correctness or performance reason to skip this.
        let port_c = self.ppi.get_data_c_from_pins();
        let row_select = port_c & 0x0f;
        let bc1 = port_c & (1 << 6) != 0;
        let bdir = port_c & (1 << 7) != 0;

        // Keep register 14 (I/O port A) in sync with whatever row is
        // currently selected before it's potentially read below - on real
        // hardware this register *is* the keyboard matrix line, live.
        //
        // Per the AY-3-8910/8912 datasheet (`doc/psg.ay-3-8910.datamanual.pdf`,
        // §3.6, octal register R16 = our decimal 14): "when in the input
        // mode, the contents of registers R16 and/or R17 will follow the
        // signals applied to the I/O port(s)" - this tracking happens live,
        // regardless of which register currently sits in the address latch;
        // only *transferring* that value to the CPU bus needs an explicit
        // read cycle with 14 addressed. Gating the update itself behind
        // `selected_register() == Some(REG_IO_PORT_A)` (removed below) was
        // wrong: any other code (e.g. a music player selecting a different
        // register to silence channels) would freeze register 14's mirror
        // stale, which the firmware's own keyboard-checksum self-test then
        // read back as a hardware fault and cold-reset on - reproduced via
        // HBL.DSK rebooting during its "amsdos leaving" sequence.
        // The keyboard's line (and the joystick port's device on line 9) on I/O port A: the PSG
        // takes it into register 14 while the port is an input.
        let mut line = self.keyboard.line(row_select);
        if let (9, Some(device)) = (row_select, &self.joystick_port) {
            line = device.line(line, self.t_state_counter().value() as u64);
        }
        self.psg.set_byte_on_pins(PsgPin::IOA0, line);

        // The bus is shared: the PPI's port A pins drive it while they are outputs (what the CPU
        // wrote), the PSG drives it while it is read. Both together fight (we take the AND); the
        // PPI keeps driving its byte through it, so the next PSG latch/write cycle still sees what
        // the CPU wrote. Driven by neither, the PSG sees the level the wire had on the tick before
        // (port A's pins took it; it floats high, below, a tick after nobody drives it).
        let driven = self.ppi.port_a_driven();
        let data_bus = driven.unwrap_or_else(|| self.ppi.get_data_a_from_pins());
        // The PSG's CLOCK pin is wired to the gate array's 1MHz output, the
        // same signal as the CRTC's CCLK: the chip advances on its rising
        // edges (once every 16 ticks).
        bemu_base::set_pins!(&mut self.psg, PsgPin; BDIR => bdir, BC1 => bc1, CLOCK => clock);
        self.psg.set_byte_on_pins(PsgPin::DA0, data_bus);
        // (on a CPC+ the PPI driving them is inside the ASIC)
        self.video.watch_psg_pins(&self.psg);
        self.psg.tick();

        if let Some(read_value) = self.psg.driven_byte(PsgPin::DA0) {
            self.ppi.set_port_a_input(driven.map_or(read_value, |byte| byte & read_value));
        } else if let Some(byte) = driven {
            self.ppi.set_port_a_input(byte);
        } else {
            // port A an input, the PSG not read: nothing drives the bus, it floats high (Kevin
            // Thacker's acid test "psg inactive; PPI port A input, write PPI port A and read back")
            self.ppi.set_port_a_input(0xff);
        }
    }

    /// The wires between the chips: each chip's output pins copied to the input pins they are
    /// wired to (not yet the expansion port's /BUSRQ to the Z80: no card bemu has asks for the
    /// bus). The
    /// copies are grouped by the chip that drives them, and a group is skipped when its chip's
    /// pins did not change (see below).
    ///
    /// Inlined in the tick, its one hot caller (the frame loop measured 0.7 % slower with a call
    /// here, cachegrind on `perf_smoke`); a reset goes through [`Self::sync_chips_pins_cold`].
    #[inline(always)]
    pub(super) fn sync_chips_pins(&mut self) {
        self.sync_chips_pins_with(OnTheTicks, false);
    }

    /// [`Self::sync_chips_pins`]. `cpu_wires_stale`: the wires from the Z80 are to be copied
    /// whether its pins moved on this tick or not. Only the precision of a NOP can say so (it
    /// is not listened to on the ticks): its quiet quarters leave these wires, see
    /// `quarter::Lazy`. With the short cuts the Gate Array's outputs are also worked out of its
    /// state (see `GaLike`).
    #[inline(always)]
    pub(super) fn sync_chips_pins_with<S: Stepping>(&mut self, stepping: S, cpu_wires_stale: bool) {
        let cpu_wires_stale = S::SHORTCUTS && cpu_wires_stale;
        // This function only ever *reads* from `cpu`, `ga` and `crtc` (as
        // sources) - everything else it touches (`pal`, `rom_selector`,
        // `ppi`, `large_ram_expansion`) is a pure destination, driven
        // entirely by those three. Profiling (`project_cpu_tick_performance`)
        // found this function was the second-largest cost in the emulator,
        // and an all-or-nothing "skip if nothing changed" guard turned out
        // to help essentially never in practice (empirically, ~0% of
        // ticks: measured via temporary instrumentation) - GA's own
        // clock/interrupt pins change on the large majority of ticks by
        // themselves, which alone defeats an all-three-at-once check almost
        // every time. But CPU's pins specifically are unchanged on ~44% of
        // ticks (same measurement), and the CPU-sourced section below is
        // the overwhelming majority of this function's own cost (~120 of
        // ~125 pin operations) - so each source gets its *own* independent
        // gate instead of one shared one. Each section's own
        // `save_pins_state()` call is skipped along with it, which is
        // exactly correct, not just "probably fine": if that source didn't
        // change, its own `.0`/`.1` already agree, so re-saving would have
        // been a no-op anyway (see `Chip::any_pin_changed`'s doc comment).
        //
        // None of `pal`/`rom_selector`/`ppi`/`large_ram_expansion`'s own
        // `must_execute_tick()` gates use edge detection (grepped for
        // `is_upfront`/`is_downfront`/`Activable` across the whole crate to
        // confirm) - only `ga` does, on the VSYNC/HSYNC pins this function
        // itself drives from `crtc`, which is why that write is gated on
        // `crtc_changed` below, not folded into the GA section. If that
        // ever changes, these gates would need revisiting.
        // Only the CPU's bus lines count (not CLK, which the GA toggles every 2 ticks, nor the
        // INT/WAIT/HALT lines): they are all the CPU-sourced block below copies or derives from
        // (and the CPC+ ASIC's hold of an I/O cycle, which selects its PPI or not, see
        // `Asic::watch_io`)
        let cpu_changed = {
            let &PinsBuffer(previous, current) = self.cpu.pins_buffer();
            (previous ^ current) & CPU_BUS_PINS != 0
        } || self.video.plus_asic().is_some_and(|asic| asic.io_hold_changed())
            || cpu_wires_stale;
        // (the Gate Array's outputs move on most ticks: see above)
        let ga_changed = true;
        let crtc_changed = self.video.crtc().any_pin_changed();

        // Unlike `pal`/`rom_selector`/`ppi`/`large_ram_expansion` (pure
        // destinations, written only from `cpu`, so their saves stay
        // correctly gated below), `cpu`/`ga`/`crtc` are each BOTH a source
        // *and* a destination for one of the other two within this same
        // function (the GA-sourced block below writes into CPU's CLK/INT
        // pins; the CRTC-sourced block writes into GA's VSYNC/HSYNC/DISPEN
        // pins) - so their own `save_pins_state()` must run unconditionally,
        // every call, exactly like before this change. Gating any of these
        // three on its *own* dirty flag alone would miss a write landing on
        // it from one of the other two sections later in this same call,
        // silently delaying edge detection by a tick - confirmed the hard
        // way: an earlier version of this gated each save on its own flag
        // and broke `test_z80_vsync_activated` exactly this way (CPU's CLK
        // edge, driven by GA, got detected a tick late whenever CPU's own
        // pins happened not to change that same tick). Only the *writes*
        // below (the actual expensive ~125 pin operations) are safe to
        // skip per-source - the saves themselves are cheap (one `u64`
        // compare each) regardless.
        self.video.crtc_mut().save_pins_state();
        self.cpu.save_pins_state();

        // /INT is wired-or: a card on the expansion port pulls it too, and the CPC+'s DMA
        // channels
        let int_n = if self.expansion_port.is_some() || V::IS_PLUS {
            let card = self
                .expansion_port
                .as_ref()
                .is_none_or(|port| port.get_pin(ExpansionPin::Neg_INT));
            // (the CPC+ ASIC's own /INT pin: its DMA channels)
            let asic_int_n = self
                .video
                .plus_asic()
                .is_none_or(|asic| asic.get_pin(AsicPin::Neg_INT));
            // (a card that loads the wire makes the Gate Array's pull late for the Z80)
            let late = self
                .expansion_port
                .as_ref()
                .is_some_and(|port| port.interrupt_is_late());
            let ga = self.video.ga_int_n(stepping) || late;
            Some(ga && card && asic_int_n)
        } else {
            None
        };
        // GA-sourced: its own clock/interrupt lines, to CPU and CRTC.
        if ga_changed {
            // (/WAIT is wired: the CPC+ ASIC pulls it too, see `Asic::watch_io`)
            let asic_wait_n = self
                .video
                .plus_asic()
                .is_none_or(|asic| asic.get_pin(AsicPin::Neg_WAIT));
            let (phi, ready) = (self.video.ga_phi(stepping), self.video.ga_ready(stepping));
            let int_n = int_n.unwrap_or_else(|| self.video.ga_int_n(stepping));
            bemu_base::set_pins!(&mut self.cpu, Z80Pin;
                Neg_CLK => phi,
                Neg_INT => int_n,
                Neg_WAIT => asic_wait_n && ready,
            );
            let cclk = self.video.ga_cclk(stepping);
            self.video.crtc_mut().set_pin(CrtcPin::CCLK, cclk);
            // (the FDC counts its microseconds on the same clock)
            self.fdc.set_pin(FdcPin::CLK, cclk);
        } else if let Some(int_n) = int_n {
            self.cpu.set_pin(Z80Pin::Neg_INT, int_n);
        }

        // CRTC-sourced: video timing signals, to PPI (VSYNC -> port B bit
        // 0) and the gate array (VSYNC/HSYNC/DISPEN).
        if crtc_changed {
            let vsync = self.video.crtc().get_pin(CrtcPin::VS);
            if let Some(watch) = &mut self.sync_watch {
                watch.update(
                    vsync,
                    self.video.crtc().get_pin(CrtcPin::HS),
                    self.t_state_counter.value(),
                );
            }
            if vsync && !self.ppi.get_pin(PpiPin::B0) && self.psg.logs_frames() && !self.replaying {
                // a frame begins: the sound export's tick
                self.psg.log_frame();
                for (_, chip) in self.expansion_sound_chips() {
                    chip.log_frame();
                }
            }
            self.ppi.set_pin(PpiPin::B0, vsync);
        }

        // CPU-sourced: the bulk of real bus traffic - address/data/control
        // lines, to every peripheral actually wired to the CPU bus.
        if cpu_changed {
            self.wires_from_cpu();
        }
        self.fdc_acts();
    }

    /// The wires from the Z80's bus (see [`Self::sync_chips_pins`]): its address, data and
    /// control lines on the pins of every chip wired to them.
    #[inline(always)]
    pub(super) fn wires_from_cpu(&mut self) {
        {
            // (the PAL keeps what it read of its pins itself: see `Pal::execute_tick`)
            let neg_iowr = self.cpu.get_pin(Z80Pin::Neg_WR) || self.cpu.get_pin(Z80Pin::Neg_IORQ);
            let neg_iord = self.cpu.get_pin(Z80Pin::Neg_RD) || self.cpu.get_pin(Z80Pin::Neg_IORQ);

            if !neg_iord {
                assert!(!self.cpu.get_pin(Z80Pin::Neg_IORQ));
            }

            // CPU to CRTC
            // EN is active (low) during a real I/O cycle only: an interrupt
            // acknowledge also drives IORQ (together with M1) and must not
            // be seen as an access to whatever port the PC happens to spell.
            let en = (neg_iord & neg_iowr) | !self.cpu.get_pin(Z80Pin::Neg_M1);
            let cpu = &self.cpu;
            let crtc = self.video.crtc_mut();
            bemu_base::set_pins!(crtc, CrtcPin;
                EN => en,
                RS => cpu.get_pin(Z80Pin::A8),
                RW => cpu.get_pin(Z80Pin::A9),
                CS => cpu.get_pin(Z80Pin::A14),
            );
            // (the Z80's byte on D0-D7 where the CRTC leaves them; its own outputs otherwise)
            if !crtc.drives(CrtcPin::D0) {
                sync_pins(&self.cpu, Z80::pins_data(), crtc, <Crtc>::pins_data());
            }
            if let Some(value) =
                self.video.plus_asic().and_then(|asic| asic.driven_byte(AsicPin::D0))
            {
                // the CPC+: an IN from the CRTC's select or write port writes the value the
                // ASIC drives then (inside the chip: the CRTC is a part of it)
                if !neg_iord && !self.cpu.get_pin(Z80Pin::A14) && !self.cpu.get_pin(Z80Pin::A9) {
                    self.video.crtc_mut().set_data_on_pins(value);
                }
            }
            self.video.crtc_mut().settle_data_pins();

            // CPU to PAL
            sync_pins(
                &self.cpu,
                &[
                    Z80Pin::A14,
                    Z80Pin::A15,
                    Z80Pin::D0,
                    Z80Pin::D1,
                    Z80Pin::D2,
                    Z80Pin::D3,
                    Z80Pin::D4,
                    Z80Pin::D5,
                ],
                &mut self.pal,
                &[
                    PalPin::A14,
                    PalPin::A15,
                    PalPin::D0,
                    PalPin::D1,
                    PalPin::D2,
                    PalPin::D3,
                    PalPin::D4,
                    PalPin::D5,
                ],
            );
            let d6_and_d7 = self.cpu.get_pin(Z80Pin::D6) && self.cpu.get_pin(Z80Pin::D7);
            bemu_base::set_pins!(&mut self.pal, PalPin; D6_and_D7 => d6_and_d7, IOWR => !neg_iowr);
            // An OUT to a port with A14=0 and A9=1 is also a read of the CRTC, which drives the
            // data bus against the Z80 (its pins say so, see `Crtc::settle_data_pins`): on the
            // CRTC whose outputs win, a line is low if either pulls it (PALA14B on a real 6128:
            // OUT (C),&C4 to &3FC4 selects bank &C4 only if the selected register reads back &C4).
            // D6 and D7, which decide a Gate Array command, are not pulled (PALA14B's last line).
            let crtc = self.video.crtc();
            if !neg_iowr && !V::IS_PLUS && crtc.pulls_the_bus_against_the_z80() {
                if let Some(driven) = crtc.driven_byte(CrtcPin::D0) {
                    let pal_pins = [
                        PalPin::D0,
                        PalPin::D1,
                        PalPin::D2,
                        PalPin::D3,
                        PalPin::D4,
                        PalPin::D5,
                    ];
                    for (bit, pal_pin) in pal_pins.into_iter().enumerate() {
                        if driven >> bit & 1 == 0 {
                            self.pal.set_pin(pal_pin, false);
                        }
                    }
                }
            }

            // CPU to the expansion port's large RAM card, if any is plugged
            // in - it needs the full data byte (not `Pal`'s
            // D6-D7-collapsed-to-one shortcut) plus address lines A8-A10,
            // which the base machine's own decode never looks at (see
            // `LargeRamExpansion`'s doc comment).
            if let Some(expansion) = &mut self.large_ram_expansion {
                sync_pins(
                    &self.cpu,
                    &[
                        Z80Pin::A8,
                        Z80Pin::A9,
                        Z80Pin::A10,
                        Z80Pin::A14,
                        Z80Pin::A15,
                        Z80Pin::D0,
                        Z80Pin::D1,
                        Z80Pin::D2,
                        Z80Pin::D3,
                        Z80Pin::D4,
                        Z80Pin::D5,
                        Z80Pin::D6,
                        Z80Pin::D7,
                    ],
                    expansion,
                    &[
                        LargeRamExpansionPin::A8,
                        LargeRamExpansionPin::A9,
                        LargeRamExpansionPin::A10,
                        LargeRamExpansionPin::A14,
                        LargeRamExpansionPin::A15,
                        LargeRamExpansionPin::D0,
                        LargeRamExpansionPin::D1,
                        LargeRamExpansionPin::D2,
                        LargeRamExpansionPin::D3,
                        LargeRamExpansionPin::D4,
                        LargeRamExpansionPin::D5,
                        LargeRamExpansionPin::D6,
                        LargeRamExpansionPin::D7,
                    ],
                );
                expansion.set_pin(LargeRamExpansionPin::IOWR, !neg_iowr);
                // (the card looks at levels only: what its pins had before is nothing to it)
                expansion.save_pins_state();
            }

            // CPU to rom selection
            sync_pins(
                &self.cpu,
                Z80::pins_data(),
                &mut self.rom_selector,
                UpperRomSelector::pins_data(),
            );
            let cpu = &self.cpu;
            bemu_base::set_pins!(&mut self.rom_selector, UpperRomSelectorPin;
                A13 => cpu.get_pin(Z80Pin::A13),
                IORQ => cpu.get_pin(Z80Pin::Neg_IORQ),
                WR => cpu.get_pin(Z80Pin::Neg_WR),
            );

            // CPU to ppi
            if !neg_iowr {
                sync_pins(&self.cpu, Z80::pins_data(), &mut self.ppi, <Ppi>::pins_data());
            }
            // Neg_CS must only be asserted during a real I/O bus cycle - A11
            // alone is also whatever it happens to be during ordinary memory
            // fetches, so without gating on Neg_IORQ here the PPI's
            // is_activated() (an edge on Neg_CS) essentially never fires
            // again once code executes from a page where A11 stays constant,
            // freezing every PPI port read/write (e.g. VSYNC polling on
            // port B) at whatever stale value it last captured.
            //
            // On a CPC+ the PPI is a part of the ASIC, which does not select it while it holds the
            // cycle (see `Asic::watch_io`): it takes the access when the hold ends.
            let asic_holds = self.video.plus_asic().is_some_and(|asic| asic.holds_io());
            let cpu = &self.cpu;
            bemu_base::set_pins!(&mut self.ppi, PpiPin;
                Neg_CS => cpu.get_pin(Z80Pin::A11) || cpu.get_pin(Z80Pin::Neg_IORQ) || asic_holds,
                InA1 => cpu.get_pin(Z80Pin::A9),
                InA0 => cpu.get_pin(Z80Pin::A8),
                Neg_RD => neg_iord,
                Neg_WR => neg_iowr,
            );

            // CPU to the disc interface: the FDC selected by its two ports, the motor flip-flop
            // (its output is the drives' motor line) written by an OUT to the third. Decoded
            // from A15-A7, as the interface does (see `is_fdc_motor_addr`).
            let io = !neg_iord || !neg_iowr;
            let addr = if io && self.disc_interface {
                self.cpu.get_address_from_pins()
            } else {
                0
            };
            let cs_n = !(io && self.disc_interface && Self::is_fdc_addr(addr));
            let cpu = &self.cpu;
            bemu_base::set_pins!(&mut self.fdc, FdcPin;
                A0 => cpu.get_pin(Z80Pin::A0),
                Neg_CS => cs_n,
                Neg_RD => neg_iord,
                Neg_WR => neg_iowr,
            );
            // (the bus reaches its data pins through the interface's buffer, open while it is
            // selected)
            if !cs_n && !self.fdc.drives(FdcPin::D0) {
                self.fdc.set_byte_on_pins(FdcPin::D0, cpu.get_data_from_pins());
            }
            if !neg_iowr && self.disc_interface && Self::is_fdc_motor_addr(addr) {
                self.fdc.set_pin(FdcPin::MOTOR, cpu.get_pin(Z80Pin::D0));
            }
        }
    }

    /// The FDC acts on its pins: a written disc is saved when the motor stops (AMSDOS stops it
    /// about 2 s after its last access).
    #[inline(always)]
    pub(super) fn fdc_acts(&mut self) {
        let was_on = self.fdc.motor();
        self.fdc.tick();
        if was_on && !self.fdc.motor() {
            self.save_modified_discs();
        }
    }
}

impl<V: VideoChips> Board<V> {
    /// Execute the right amount of ticks to be sure next CPU tick will be in the start of an instruction
    pub fn tick_until_next_instruction(&mut self) {
        while !self.is_aligned_with_new_instruction() {
            self.tick();
        }
    }
}

// Block for the memory related functions
impl<V: VideoChips> Board<V> {

    /// The CPC+'s ASIC.
    pub fn asic(&self) -> Option<&bemu_chips::asic::Asic> {
        self.video.plus_asic()
    }

    /// The CPC+'s analogue input `channel` (0-7) reads `value` (0-&3F).
    pub fn set_analogue_input(&mut self, channel: usize, value: u8) {
        if let Some(asic) = self.video.plus_asic_mut() {
            asic.set_analogue_input(channel, value);
        }
    }

    /// The CPC+'s ASIC as a snapshot's "CPC+" chunk; `None` on a CPC.
    pub fn asic_snapshot_chunk(&self) -> Option<Vec<u8>> {
        let (asic, video) = self.video.plus_parts()?;
        Some(asic.snapshot_chunk(video))
    }

    /// Restore the CPC+'s ASIC from a snapshot's "CPC+" chunk.
    pub fn restore_asic_snapshot_chunk(&mut self, chunk: &[u8]) -> Result<(), String> {
        match self.video.plus_parts_mut() {
            Some((asic, video)) => asic.restore_snapshot_chunk(video, chunk),
            None => Err("a CPC+ chunk in the snapshot of a CPC".to_owned()),
        }
    }

    /// The byte a Z80 read cycle gets at `addr`: from a ROM when `rom` (the Gate Array's
    /// /ROMEN low: the upper ROM in the last quarter, the lower one elsewhere), else from the
    /// RAM; the CPC+'s register page first. ([`Self::read_byte`] is the host's view, which
    /// works the same decode out of the chips' registers.)
    #[inline(always)]
    fn cpu_read_byte<S: Stepping>(&self, stepping: S, addr: u16, rom: bool) -> u8 {
        // (the CPC+'s ASIC saw the read on the Z80's pins and drives a register of its page,
        // where one answers: see `Asic::drive_data`)
        if let Some(byte) = self.video.plus_asic().and_then(|asic| asic.driven_byte(AsicPin::D0)) {
            return byte;
        }
        let config = self.cpu_memory_config(stepping, addr, rom);
        self.memory.read(addr, &config, self.expansion_ram_source())
    }

    /// The memory a Z80 cycle at `addr` reaches, from the pins: a ROM when `rom` (the Gate
    /// Array's /ROMEN low: the upper ROM in the last quarter, the lower one elsewhere), else
    /// the RAM bank the PAL's pins select (no PAL on a 464: A15 and A14 go to the base 64K).
    /// Only `addr`'s quarter of the configuration is meant: the others are the registers'.
    ///
    /// On the ticks the RAM bank is read on the PAL's output pins, which have followed the
    /// address the wires put on its inputs. With the short cuts the PAL is asked for the bank
    /// of the address (`Pal::shortcut_bank_of_quarter`): the stepper at the precision of a NOP
    /// does not carry the Z80's address to the PAL's pins in a memory cycle.
    #[inline(always)]
    fn cpu_memory_config<S: Stepping>(&self, stepping: S, addr: u16, rom: bool) -> MemoryConfig {
        let upper = addr >= 0xc000;
        let quarter = usize::from(addr >> 14);
        let mut bank = if !self.ram_banking {
            BankConfig(PageNumber::Base, (quarter as u8).into())
        } else {
            match stepping.shortcuts() {
                None => self.pal.selected_bank(),
                Some(permit) => self.pal.shortcut_bank_of_quarter(permit, quarter),
            }
        };
        if let Some(expansion) = &self.large_ram_expansion {
            // FITTED, NOT FROM PINS: a large RAM card's own bank bits (it watches the address
            // bus for them), read from its state
            bank = RamConfig([bank; 4])
                .with_expansion_high_bits(expansion.ram_bank_high_bits())
                .0[0];
        }
        debug_assert_eq!(
            bank,
            self.memory_config().1 .0[quarter],
            "the PAL's pins and its MMR disagree at {addr:04X}"
        );
        // (the other quarters are not read)
        let ram = RamConfig([bank; 4]);
        #[cfg(debug_assertions)]
        {
            // the pins say what the registers say (the host's view, see `rom_config`)
            let roms = self.rom_config();
            debug_assert_eq!(
                self.rom_selector.byte_on_pins(UpperRomSelectorPin::Q0),
                roms.rom_number,
                "the ROM selector's Q pins"
            );
            if rom && self.video.plus_asic().is_some() {
                debug_assert_eq!(
                    self.video.cartridge_page(),
                    if upper {
                        roms.upper_rom_page
                    } else {
                        roms.lower_rom_page
                    },
                    "the cartridge's page on the ASIC's pins"
                );
            }
            debug_assert!(
                !rom || upper || quarter as u8 == roms.lower_rom_quarter,
                "/ROMEN low at {addr:04X}, where RMR2 has no ROM"
            );
        }
        MemoryConfig(
            // the ROMs from the pins: /ROMEN low out of the last quarter is the lower ROM,
            // wherever the CPC+ has it; in the last quarter, the upper ROM the selector's
            // latch shows on its Q pins. On a CPC+ both are a page of the cartridge, the one
            // on the ASIC's address pins for the quarter the Z80 addresses (the selector is
            // then a ROM board's latch, for a ROM fitted over the cartridge's)
            RomConfig {
                lower_rom: flag(rom && !upper),
                upper_rom: flag(rom && upper),
                rom_number: self.rom_selector.byte_on_pins(UpperRomSelectorPin::Q0),
                lower_rom_page: self.video.cartridge_page(),
                lower_rom_quarter: if upper { 0 } else { quarter as u8 },
                upper_rom_page: self.video.cartridge_page(),
            },
            ram,
        )
    }

    /// A Z80 write the RAM takes (/MWE fell): to the RAM bank the PAL's pins select.
    #[inline(always)]
    fn cpu_write_byte<S: Stepping>(&mut self, stepping: S, addr: u16, byte: u8) {
        let config = self.cpu_memory_config(stepping, addr, false);
        self.ram_write(addr, byte, &config);
    }
}

impl<V: VideoChips> Board<V> {
    /// Return the byte read from a chip
    /// TODO handle the case where there is a read conflict over several chips
    fn input_byte(&self) -> u8 {
        // the CPC+'s ASIC answers an IN from the Gate Array's port and the CRTC's select and
        // write ports (and takes it as an OUT, see `Asic::drive_data`): it drives its data
        // pins then (see `Asic::drive_data`)
        if let Some(byte) = self.video.plus_asic().and_then(|asic| asic.driven_byte(AsicPin::D0)) {
            return byte;
        }
        // The Gate Array is write-only: it has no data output driver, so an IN from its port
        // reads the floating bus (&FF), as Madram's CRTC detection (Amstrad Live, 05/2000)
        // expects of every CPC but the CPC+.
        // the chip that drives the data bus (see `Chip::driven_pins`)
        if let Some(byte) = self.ppi.driven_byte(PpiPin::D0) {
            byte
        } else if let Some(byte) = self.crtc().driven_byte(CrtcPin::D0) {
            byte
        } else if let Some(byte) = self.fdc.driven_byte(FdcPin::D0) {
            byte
        } else if let Some(value) = self
            .expansion_port
            .as_ref()
            .and_then(|port| port.driven_byte(ExpansionPin::D0))
        {
            value
        } else if let Some(byte) = self.crtc().bus_when_written() {
            // no chip drives: an IN from the CRTC's write port, where the bus of a CRTC 1 does
            // not read as the floating one (see `Crtc::bus_when_written`)
            byte
        } else {
            self.floating_bus
        }
    }
}

impl<V: VideoChips> Board<V> {
    delegate::delegate! {
        to self.cpu {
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
        }
    }
}

#[cfg(test)]
mod test;
#[cfg(test)]
mod model_test;
