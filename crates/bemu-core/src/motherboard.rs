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

mod facade;
mod quarter;
mod run;
mod state;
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

/// A CRTC sync signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncKind {
    Vsync,
    Hsync,
}

/// A sync that did not start the standard time after the previous one ([`NOPS_PER_FRAME`] for a
/// VSYNC, [`NOPS_PER_LINE`] for an HSYNC), as [`Motherboard::take_irregular_syncs`] reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IrregularSync {
    pub kind: SyncKind,
    /// NOPs since the previous one started.
    pub nops: usize,
}

/// When the CRTC's syncs last started, and the irregular ones not yet taken.
#[derive(Debug, Default, Clone)]
struct SyncWatch {
    /// The VS and HS levels last seen.
    vsync: bool,
    hsync: bool,
    /// T-state counter when each last started.
    vsync_start: Option<usize>,
    hsync_start: Option<usize>,
    irregular: Vec<IrregularSync>,
}

impl SyncWatch {
    /// The CRTC's VS and HS pins now, at the T-state `now`.
    fn update(&mut self, vsync: bool, hsync: bool, now: usize) {
        if vsync && !self.vsync {
            Self::started(&mut self.vsync_start, &mut self.irregular, SyncKind::Vsync, now);
        }
        if hsync && !self.hsync {
            Self::started(&mut self.hsync_start, &mut self.irregular, SyncKind::Hsync, now);
        }
        self.vsync = vsync;
        self.hsync = hsync;
    }

    fn started(
        start: &mut Option<usize>,
        irregular: &mut Vec<IrregularSync>,
        kind: SyncKind,
        now: usize,
    ) {
        let expected = match kind {
            SyncKind::Vsync => NOPS_PER_FRAME,
            SyncKind::Hsync => NOPS_PER_LINE,
        };
        // none before (or the counter restarted, at a reset): nothing to compare with
        if let Some(elapsed) = start.and_then(|start| now.checked_sub(start)) {
            let nops = (elapsed + 2) / 4;
            if nops != expected {
                irregular.push(IrregularSync { kind, nops });
            }
        }
        *start = Some(now);
    }
}

/// One access of the CPU to the memory or an IO port, as recorded by
/// [`Motherboard::watch_bus`]. Opcode fetches (M1 cycles) are not memory
/// reads here: a debugger watches data, and breaks on code with execution
/// breakpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusAccess {
    pub kind: BusAccessKind,
    pub address: u16,
    pub value: u8,
    /// For a memory write: the byte of RAM it replaced (a ROM may be paged over it); for the
    /// other accesses, the value.
    pub previous: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusAccessKind {
    MemoryRead,
    MemoryWrite,
    IoRead,
    IoWrite,
}

/// The cards [`MotherboardBuilder::plug`] takes.
const MOST_CARDS: usize = 16;

/// TODO add the other kinds of varitions
#[derive(Default, Clone, Copy)]
pub struct MotherboardBuilder {
    /// How finely the board is stepped (`None`: as `BEMU_PRECISION` says, the ticks without it)
    precision: Option<Precision>,
    /// The type of CRTC in the motherboard
    crtc_type: Option<CrtcType>,
    /// Which of the two classic Gate Array chip families is fitted - see
    /// [`bemu_chips::ga::GateArrayType`]'s own doc comment.
    ga_type: Option<bemu_chips::ga::GateArrayType>,
    /// The manufacturer identity the firmware reads back via PPI port B
    /// (bits 1-3) to pick which name ("Amstrad", "Schneider", ...) to print
    /// in the boot banner.
    brand: Option<Brand>,
    keyboard_layout: Option<bemu_input::keyboard::KeyboardLayout>,
    /// The cards of the expansion port that need no file (see [`Self::plug`]).
    cards: [Option<fn() -> Box<dyn ExpansionDevice>>; MOST_CARDS],
    #[cfg(feature = "ext-digiblaster")]
    digiblaster: bool,
    /// An AMX mouse on the joystick port.
    amx_mouse: bool,
    /// A Gunstick on the joystick port.
    gunstick: bool,
    /// A DMP2000 printer on the printer port.
    dmp2000: bool,
    /// The files it writes by itself, once idle.
    dmp2000_export: Option<&'static str>,
    dmp2000_charset: u8,
    /// Another EPROM than the one embedded, for the printer's characters.
    dmp2000_font: Option<&'static [u8]>,
    dmp2000_realtime: bool,
    /// Willy with an OPL3LPT, at this base.
    #[cfg(feature = "ext-willy")]
    willy_opl3: Option<u16>,
    /// If interruption are allowed
    enable_interruptions: bool, // false by default
    disable_lower_rom: bool, // false by default
    disable_upper_rom: bool, // false by defualt
    extra_ram_pages: Option<usize>,
    large_ram_expansion_banks: Option<usize>,
    model: Option<CpcModel>,
    disc_interface: Option<bool>,
}

impl MotherboardBuilder {
    /// How finely the board is stepped (see [`Precision`]).
    pub fn set_precision(&mut self, precision: Precision) -> &mut Self {
        self.precision = Some(precision);
        self
    }

    /// CRTC 3 makes the machine a CPC+ (its ASIC holds that CRTC), and a CPC+ has no other.
    pub fn set_crtc(&mut self, crtc_type: CrtcType) -> &mut Self {
        self.crtc_type = Some(crtc_type);
        self
    }

    /// Which of the two classic Gate Array chip families is fitted - see
    /// [`bemu_chips::ga::GateArrayType`]'s own doc comment. Defaults to the
    /// 40010 (unset), matching what this emulator always modelled before
    /// this option existed.
    pub fn set_gate_array_type(&mut self, ga_type: bemu_chips::ga::GateArrayType) -> &mut Self {
        self.ga_type = Some(ga_type);
        self
    }

    /// The machine: its ROMs and RAM banking (6128 if unset).
    pub fn set_model(&mut self, model: CpcModel) -> &mut Self {
        self.model = Some(model);
        self
    }

    /// Fit (a DDI-1 on a 464) or remove the disc interface: the model's
    /// own if unset.
    pub fn set_disc_interface(&mut self, fitted: bool) -> &mut Self {
        self.disc_interface = Some(fitted);
        self
    }

    /// The ROMs of a language and its keyboard (French: AZERTY), where there are some for the
    /// model (see `KeyboardLayout::fits`), or the English ones.
    pub fn set_keyboard_layout(&mut self, layout: bemu_input::keyboard::KeyboardLayout) -> &mut Self {
        self.keyboard_layout = Some(layout);
        self
    }

    /// Plug a card that needs no file, as it is when switched on.
    pub fn plug<T: ExpansionDevice + Default>(&mut self) -> &mut Self {
        let place = self.cards.iter_mut().find(|card| card.is_none()).expect("a place for the card");
        *place = Some(|| Box::<T>::default());
        self
    }

    /// Plug an AMX mouse on the joystick port (in place of joystick 1).
    pub fn plug_amx_mouse(&mut self) -> &mut Self {
        self.amx_mouse = true;
        self
    }

    /// Plug a Gunstick (a light gun) on the joystick port (in place of joystick 1).
    pub fn plug_gunstick(&mut self) -> &mut Self {
        self.gunstick = true;
        self
    }

    /// Plug Willy with an OPL3LPT (an OPL3) at `base` (&FEBC usually).
    #[cfg(feature = "ext-willy")]
    pub fn plug_willy_opl3(&mut self, base: u16) -> &mut Self {
        self.willy_opl3 = Some(base);
        self
    }

    /// Plug an Amstrad DMP2000 printer on the printer port.
    pub fn plug_dmp2000(&mut self) -> &mut Self {
        self.dmp2000 = true;
        self
    }

    /// The DMP2000's EPROM (its characters).
    pub fn set_dmp2000_font(&mut self, eprom: &'static [u8]) -> &mut Self {
        self.dmp2000_font = Some(eprom);
        self
    }

    /// The DMP2000's character set (ESC R n's numbers), and whether it takes its real time.
    pub fn set_dmp2000(&mut self, charset: u8, realtime: bool) -> &mut Self {
        self.dmp2000_charset = charset;
        self.dmp2000_realtime = realtime;
        self
    }

    /// The DMP2000 writes its files (`prefix.txt`...) by itself, a while after its last byte.
    pub fn export_dmp2000_to(&mut self, prefix: &'static str) -> &mut Self {
        self.dmp2000_export = Some(prefix);
        self
    }

    /// Plug a Digiblaster (an 8-bit DAC on the printer port).
    #[cfg(feature = "ext-digiblaster")]
    pub fn plug_digiblaster(&mut self) -> &mut Self {
        self.digiblaster = true;
        self
    }

    pub fn set_brand(&mut self, brand: Brand) -> &mut Self {
        self.brand = Some(brand);
        self
    }

    pub fn enable_interruptions(&mut self) -> &mut Self {
        self.enable_interruptions = true;
        self
    }

    pub fn disable_lower_rom(&mut self) -> &mut Self {
        self.disable_lower_rom = true;
        self
    }

    pub fn disable_upper_rom(&mut self) -> &mut Self {
        self.disable_upper_rom = true;
        self
    }

    /// Fit `pages` extra 64kb RAM pages beyond the base 64kb every CPC has
    /// (1 = a stock 128K CPC 6128, the default if unset; up to 7 = a fully
    /// populated 512K expansion). See [`Motherboard::set_extra_ram_pages`].
    pub fn set_extra_ram_pages(&mut self, pages: usize) -> &mut Self {
        self.extra_ram_pages = Some(pages);
        self
    }

    /// Plugs a [`bemu_chips::expansion::LargeRamExpansion`] (the standard
    /// Yarek/RAM7/CPC4MB-style >512K protocol) into the expansion port,
    /// with `bank_count` 64kb banks fitted (up to 64 = 4MB). See
    /// [`Motherboard::plug_large_ram_expansion`].
    pub fn plug_large_ram_expansion(&mut self, bank_count: usize) -> &mut Self {
        self.large_ram_expansion_banks = Some(bank_count);
        self
    }

    /// The CRTC chosen (the default one if unset).
    /// The RAM it is built with, in KB (`None`: the model's own).
    pub fn ram_kb(&self) -> Option<usize> {
        match (self.large_ram_expansion_banks, self.extra_ram_pages) {
            (Some(banks), _) => Some(64 + 64 * banks),
            (None, Some(pages)) => Some(64 * (1 + pages)),
            (None, None) => None,
        }
    }

    /// The model chosen (the default one if unset).
    pub fn model(&self) -> CpcModel {
        let model = self.model.unwrap_or_default();
        match self.crtc_type {
            Some(CrtcType::Crtc3) => model.for_crtc(3),
            _ => model,
        }
    }

    /// The CRTC of the machine: the one chosen, CRTC 3 on a CPC+.
    pub fn crtc(&self) -> CrtcType {
        if self.model().is_plus() {
            CrtcType::Crtc3
        } else {
            self.crtc_type.unwrap_or_default()
        }
    }

    /// The Gate Array chosen (the default one if unset).
    pub fn gate_array_type(&self) -> bemu_chips::ga::GateArrayType {
        self.ga_type.unwrap_or_default()
    }

    /// Whether such a CPC was made: its model, its CRTC and its Gate Array (the table of
    /// `bemu_chips::video::mounts`). [`Self::build`] builds the nearest one that was.
    pub fn check(&self) -> Result<(), String> {
        Fit::of(self.model(), self.crtc(), self.gate_array_type()).map(drop)
    }

    pub fn build(mut self) -> Motherboard {
        let model = self.model();
        if let Err(e) = self.check() {
            let (crtc_type, ga_type) = Fit::nearest(model, self.crtc(), self.gate_array_type());
            eprintln!("{e}: a {crtc_type:?} and a {ga_type:?} are fitted");
            self.crtc_type = Some(crtc_type);
            self.ga_type = Some(ga_type);
        }
        let fit = Fit::of(model, self.crtc(), self.gate_array_type())
            .expect("the nearest chips are of a CPC that was made");
        facade::on_mount!(model, fit, M, V => facade::mount::<M, V>(self.build_board::<V>()))
            .expect("Fit::of gives the boards a model is made with")
    }

    /// The board, built for the video part `V` (see [`Fit`]).
    fn build_board<V: VideoChips>(self) -> Board<V> {
        let (model, crtc_type) = (self.model(), self.crtc());

        let mut motherboard = Board::<V> {
            video: V::for_crtc(crtc_type),
            ..Default::default()
        };
        if let Some(precision) = self.precision {
            motherboard.set_precision(precision);
        }
        if self.model.is_some() || model.is_plus() {
            motherboard.set_model(model);
        }
        if let Some(fitted) = self.disc_interface {
            motherboard.set_disc_interface(fitted);
        }
        if let Some(layout) = self.keyboard_layout {
            if let Err(e) = motherboard.set_keyboard_layout(layout) {
                eprintln!("{e}");
            }
        }
        for card in self.cards.into_iter().flatten() {
            motherboard.plug_expansion(card());
        }
        if self.amx_mouse {
            motherboard.plug_joystick_port(Box::new(crate::mice::AmxMouse::default()));
        }
        if self.gunstick {
            motherboard.plug_joystick_port(Box::new(crate::mice::Gunstick::default()));
        }
        #[cfg(feature = "ext-willy")]
        if let Some(base) = self.willy_opl3 {
            motherboard.plug_expansion(Box::new(bemu_ext_willy::willy::Opl3Lpt::new(base)));
        }
        #[cfg(feature = "ext-digiblaster")]
        if self.digiblaster {
            motherboard.plug_printer(Box::new(crate::sound_cards::Digiblaster::default()));
        }
        if self.dmp2000 {
            let mut printer = bemu_ext_dmp2000::dmp2000::Dmp2000::with_os_rom(bemu_base::roms::OS6128.get());
            if let Some(prefix) = self.dmp2000_export {
                printer.export_to(prefix);
            }
            // its own characters: the EPROM it has, or the one it is given
            if let Err(e) = printer.load_font_rom(self.dmp2000_font.unwrap_or(bemu_base::roms::DMP2000.get()))
            {
                eprintln!("DMP2000's EPROM: {e}");
            }
            printer.set_international_set(self.dmp2000_charset);
            printer.set_realtime(self.dmp2000_realtime);
            motherboard.plug_printer(Box::new(printer));
        }
        if let Some(brand) = self.brand {
            motherboard.ppi.set_brand(brand);
        }
        if let Some(ga_type) = self.ga_type {
            motherboard.ga_type = ga_type;
        }
        motherboard.fit_crtc_chips();

        if self.disable_lower_rom {
            motherboard.disable_lower_rom();
        }
        if self.disable_upper_rom {
            motherboard.disable_upper_rom();
        }
        if let Some(pages) = self.extra_ram_pages {
            motherboard.set_extra_ram_pages(pages);
        }
        if let Some(bank_count) = self.large_ram_expansion_banks {
            motherboard.plug_large_ram_expansion(bank_count);
        }
        motherboard.stabilize_run();

        if self.enable_interruptions {
            motherboard.cpu.iff1 = true;
            motherboard.cpu.iff2 = true;
            motherboard.cpu.im = InterruptMode::Mode1;
        }

        motherboard
    }
}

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

    /// The Gate Array's family, as the machine's settings name it (kept on the ASIC boards,
    /// whose Gate Array is in the ASIC, for the CPC the machine goes back to).
    pub fn gate_array_type(&self) -> GateArrayType {
        self.ga_type
    }

    /// The Gate Array's family as the settings name it; the board the machine is on changes
    /// with it ([`Motherboard::set_gate_array_type`]).
    pub(crate) fn set_gate_array_type(&mut self, ga_type: GateArrayType) {
        self.ga_type = ga_type;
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

    /// Save the disc of `drive` to `file` (a DSK, an HFE, or `archive.zip[#entry]`) whenever the
    /// FDC wrote to it: when the motor stops, when another disc replaces it
    /// ([`Motherboard::insert_disc`]), and on [`Motherboard::save_modified_discs`]. None: never.
    pub fn set_disc_file(&mut self, drive: FdcDrive, file: Option<String>) {
        self.disc_files[drive as usize] = file;
    }

    /// Save the discs the FDC wrote to, to their files (see [`Motherboard::set_disc_file`]).
    pub fn save_modified_discs(&mut self) {
        for drive in [FdcDrive::A, FdcDrive::B] {
            self.save_disc(drive);
        }
    }

    fn save_disc(&mut self, drive: FdcDrive) {
        // (a Gotek's disc is a file of its key)
        if self.fdc.store_device_disc(drive) {
            return;
        }
        let Some(file) = self.disc_files[drive as usize].clone() else {
            return;
        };
        if !self.fdc.is_modified(drive) {
            return;
        }
        let Some(image) = self.fdc.image(drive) else {
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        match bemu_media::disc_image::save_disc_file(&file, image) {
            Ok(()) => {
                self.fdc.mark_saved(drive);
                eprintln!("{file}: saved");
                self.saved_disc_files.push(file);
            }
            Err(e) => eprintln!("cannot save the disc: {e}"),
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (file, image);
    }

    /// What the cards and the drives have for the user to know, once.
    pub fn take_notices(&mut self) -> Vec<String> {
        let mut notices = self.fdc.take_notices();
        if let Some(port) = &mut self.expansion_port {
            notices.extend(port.devices_mut().filter_map(|device| device.take_notice()));
        }
        notices
    }

    /// The files saved since the last call (a watcher should not take them for outside changes).
    pub fn take_saved_disc_files(&mut self) -> Vec<String> {
        std::mem::take(&mut self.saved_disc_files)
    }

    /// Put `image` in `drive` (None ejects), the disc there saved first if it was written to. It
    /// has no file until [`Motherboard::set_disc_file`] gives it one: the file there was the other
    /// disc's.
    pub fn insert_disc(&mut self, drive: FdcDrive, image: Option<bemu_media::disc_image::DiscImage>) {
        self.host_changed();
        self.save_disc(drive);
        self.disc_files[drive as usize] = None;
        self.changed_discs[drive as usize] = true;
        self.fdc.insert_image(drive, image);
    }

    /// The drives whose disc was changed since the last call: the names a host has for the discs
    /// are those of others, unless it changed them itself (the debug server does too).
    pub fn take_changed_discs(&mut self) -> [bool; 2] {
        std::mem::take(&mut self.changed_discs)
    }

    /// The discs of the two drives change places, and the files they are saved in with them.
    pub fn swap_discs(&mut self) {
        self.host_changed();
        self.fdc.swap_discs();
        self.disc_files.swap(0, 1);
        self.changed_discs = [true; 2];
    }

    /// Put `tape` in the cassette deck (rewound, PLAY down: it plays when the CPC starts the
    /// motor); `None` ejects it.
    pub fn insert_tape(&mut self, tape: Option<bemu_media::tape::Tape>) {
        self.host_changed();
        self.tape = tape.map(|tape| Box::new(bemu_media::tape::TapeDeck::new(tape)));
        self.update_sound_mix();
        if self.tape.is_none() {
            self.ppi.set_pin(PpiPin::B7, Self::CASSETTE_IDLE);
        }
    }

    /// The cassette deck of `other` comes here, as it is (a reset machine keeps its deck).
    pub(crate) fn take_tape_deck_from<W: VideoChips>(&mut self, other: &mut Board<W>) {
        self.tape = other.tape.take();
        self.tape_speaker_off = other.tape_speaker_off;
    }

    /// What goes on when another machine replaces `other`: its tape deck, its tape recording
    /// and whether its I/O writes are watched.
    pub fn take_cassette_and_watches_from<W: VideoChips>(&mut self, other: &mut Board<W>) {
        self.take_tape_deck_from(other);
        self.tape_recorder = other.tape_recorder.take();
        self.watch_io_writes(other.io_writes.is_some());
    }

    /// Plug a card on the expansion port (after the ones already there).
    pub fn plug_expansion(&mut self, device: Box<dyn ExpansionDevice>) {
        self.host_changed();
        self.expansion_port
            .get_or_insert_with(Box::default)
            .plug(device);
        self.update_sound_mix();
    }

    /// Plug a device on the printer port (in place of the one there).
    pub fn plug_printer(&mut self, device: Box<dyn PrinterDevice>) {
        self.host_changed();
        self.printer_port
            .get_or_insert_with(Box::default)
            .plug(device);
        self.update_sound_mix();
    }

    /// A card making sound on the expansion port, or a device making sound on the printer port.
    fn sound_cards_fitted(&self) -> bool {
        self.expansion_port.as_ref().is_some_and(|port| port.has_sound())
            || self
                .printer_port
                .as_ref()
                .is_some_and(|port| port.has_sound())
    }

    /// Whether the tape is heard on the speaker (a 464 or a 464 Plus only: their deck's
    /// preamplifier is wired to it, the external deck of a 664 or a 6128 is not).
    pub fn tape_speaker(&self) -> bool {
        !self.tape_speaker_off
    }

    /// The tape heard on a 464's speaker (`true`, as on the real machine) or not.
    pub fn set_tape_speaker(&mut self, on: bool) {
        self.tape_speaker_off = !on;
        if !on {
            self.update_sound_mix();
        }
    }

    /// The AY's share of the sound: all of it alone, half with cards that make sound.
    fn update_sound_mix(&mut self) {
        let cards = self.sound_cards_fitted();
        self.psg
            .set_extra_sound([0.0; 2], if cards { 0.5 } else { 1.0 });
    }

    pub fn expansion_port(&self) -> Option<&ExpansionPort> {
        self.expansion_port.as_deref()
    }

    pub fn expansion_port_mut(&mut self) -> Option<&mut ExpansionPort> {
        self.expansion_port.as_deref_mut()
    }

    pub fn printer_port_mut(&mut self) -> Option<&mut PrinterPort> {
        self.printer_port.as_deref_mut()
    }

    pub fn printer_port(&self) -> Option<&PrinterPort> {
        self.printer_port.as_deref()
    }

    /// The sound chips of the cards, named (`right`, `left` for a PlayCity), for the sound
    /// export.
    pub fn expansion_sound_chips(&mut self) -> Vec<(&'static str, &mut bemu_chips::psg::Psg)> {
        self.expansion_port
            .as_deref_mut()
            .map(|port| {
                port.devices_mut()
                    .flat_map(|device| device.sound_chips())
                    .collect()
            })
            .unwrap_or_default()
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

    /// The cards' sound for the coming microsecond.
    fn expansion_sound(&self) -> [f32; 2] {
        let mut sound = self
            .printer_port
            .as_ref()
            .map_or([0.0; 2], |port| port.sound());
        if let Some(port) = &self.expansion_port {
            for device in port.devices() {
                let [left, right] = device.sound();
                sound[0] += left;
                sound[1] += right;
            }
        }
        sound
    }

    /// Record what the CPC writes on its cassette port (File > Tape > Record), from now.
    pub fn start_tape_recording(&mut self) {
        self.tape_recorder = Some(Box::default());
    }

    /// The recording, as a CDT (`None`: not recording).
    pub fn stop_tape_recording(&mut self) -> Option<Vec<u8>> {
        self.tape_recorder.take().map(|recorder| recorder.to_cdt())
    }

    pub fn tape_recorder(&self) -> Option<&bemu_media::tape::TapeRecorder> {
        self.tape_recorder.as_deref()
    }

    pub fn tape_deck(&self) -> Option<&bemu_media::tape::TapeDeck> {
        self.tape.as_deref()
    }

    pub fn tape_deck_mut(&mut self) -> Option<&mut bemu_media::tape::TapeDeck> {
        self.tape.as_deref_mut()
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

    /// The trigger of [`Motherboard::on_pc`], when the instruction just executed ended on its
    /// address (the machine not replaying): taken, and counted as an edit of the host.
    pub(crate) fn due_pc_trigger(&mut self) -> Option<PcTrigger> {
        if self.replaying
            || !self.pc_trigger.as_ref().is_some_and(|(address, _)| *address == self.cpu.pc())
        {
            return None;
        }
        self.host_edits += 1;
        self.pc_trigger.take().map(|(_, action)| action)
    }

    /// Watch `address`: [`Self::pc_watch_hit`] tells whether an instruction there was reached since
    /// (`None`: no watch). One comparison per instruction while a watch is set: the typist waits so
    /// for the firmware to read the keyboard (see `Typist::when_waiting_for_a_key` in bemu-basic).
    pub fn watch_pc(&mut self, address: Option<u16>) {
        self.pc_watch = address.map(|address| (address, false));
    }

    /// Run `action` at the instruction boundary where the PC reaches `address`, once: the code
    /// of the firmware that waits for a key is in the mainline there, not in an interrupt, so
    /// a program can be started or a program put in memory. Replaces the previous trigger.
    pub fn on_pc(&mut self, address: u16, action: PcTrigger) {
        self.pc_trigger = Some((address, action));
    }


    /// The host changed what the machine is (a model, a ROM, a disc, a card, a reset).
    pub fn host_changed(&mut self) {
        self.host_changes += 1;
    }

    /// Which machine this is, and how many times the host changed it: a past kept of another
    /// identity is of another machine (see `bemu-rewind`).
    pub fn host_identity(&self) -> (u64, u64) {
        (self.host_id, self.host_changes + self.fdc.config_changes())
    }

    /// The host changed the machine's memory while it ran (a BASIC program put in): a
    /// checkpoint follows (see `bemu-rewind`).
    pub fn host_edited(&mut self) {
        self.host_edits += 1;
    }

    /// How many times the host changed the machine while it ran (a trigger on the PC).
    pub fn host_edits(&self) -> u64 {
        self.host_edits
    }

    /// Whether a trigger waits for the PC (see [`Self::on_pc`]).
    pub fn has_pc_trigger(&self) -> bool {
        self.pc_trigger.is_some()
    }

    /// The machine runs again what it ran (`true`): its writes to the host are left out.
    pub fn set_replaying(&mut self, replaying: bool) {
        self.replaying = replaying;
        if let Some(port) = &mut self.expansion_port {
            for device in port.devices_mut() {
                device.set_replaying(replaying);
            }
        }
        if let Some(device) = self.printer_port.as_mut().and_then(|port| port.device_mut()) {
            device.set_replaying(replaying);
        }
    }

    /// Run the trigger of [`Self::on_pc`] now (it did not fire: its address was never reached).
    pub(crate) fn take_pc_trigger(&mut self) -> Option<PcTrigger> {
        let (_, action) = self.pc_trigger.take()?;
        self.host_edits += 1;
        Some(action)
    }

    /// Whether the watched address was reached (see [`Self::watch_pc`]).
    pub fn pc_watch_hit(&self) -> bool {
        self.pc_watch.is_some_and(|(_, hit)| hit)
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

// Block for disassembling related functions
impl<V: VideoChips> Board<V> {
    /// Return the opcode that will be executed
    pub fn disassemble_next_instruction(&self) -> DisassembledInstruction {
        self.disassemble_instruction_at(self.cpu.pc.value())
    }

    /// Disassemble a bunch of instruction given an address
    pub fn disassemble_instructions_from(
        &self,
        mut pc: u16,
        count: usize,
    ) -> Vec<DisassembledInstruction> {
        let mut res = Vec::new();
        for _ in 0..count {
            let inst = self.disassemble_instruction_at(pc);
            pc = pc.wrapping_add(inst.len() as u16);
            res.push(inst);
        }
        res
    }

    /// Disassemble the instruction at the given address
    pub fn disassemble_instruction_at(&self, mut pc: u16) -> DisassembledInstruction {
        let address = pc;
        disassemble_from(address, || {
            let byte = self.read_byte(pc);
            pc = pc.wrapping_add(1);
            byte
        })
    }
}

/// The instruction made of `bytes`, as if at `address` (the bytes an instruction was fetched
/// from, kept by a history: the memory may hold others now). Bytes missing are zeros.
pub fn disassemble_bytes(address: u16, bytes: &[u8]) -> DisassembledInstruction {
    let mut bytes = bytes.iter().copied();
    disassemble_from(address, || bytes.next().unwrap_or(0))
}

/// A DD or FD before another prefix (`bytes`: both): the processor forgets it and goes on
/// from the second, which is the start of the next instruction. Four T-states of nothing.
fn lone_prefix(address: u16, mut bytes: SmallVec<[u8; 4]>) -> DisassembledInstruction {
    bytes.truncate(1);
    DisassembledInstruction {
        token: bemu_chips::z80::decoder::with_operands(OpcodePrefix::None, 0x00, [0, 0]),
        memory: bytes,
        address,
    }
}

/// The instruction at `address`, whose bytes `read` gives one after the other.
pub fn disassemble_from(address: u16, mut read: impl FnMut() -> u8) -> DisassembledInstruction {
    {
        let mut current_prefix = OpcodePrefix::None;
        let mut instruction_bytes: SmallVec<[u8; 4]> = Default::default();
        let mut ir;
        loop {
            ir = read();
            instruction_bytes.push(ir);
            match current_prefix {
                OpcodePrefix::None => {
                    current_prefix = match ir {
                        0xdd => OpcodePrefix::Dd,
                        0xfd => OpcodePrefix::Fd,
                        0xcb => OpcodePrefix::Cb,
                        0xed => OpcodePrefix::Ed,
                        _ => OpcodePrefix::None,
                    };

                    if current_prefix == OpcodePrefix::None {
                        break;
                    }
                }

                OpcodePrefix::Cb | OpcodePrefix::Ed => {
                    break;
                }

                OpcodePrefix::Dd => {
                    if ir == 0xcb {
                        current_prefix = OpcodePrefix::DdCb
                    } else if matches!(ir, 0xdd | 0xed | 0xfd) {
                        return lone_prefix(address, instruction_bytes);
                    } else {
                        break;
                    }
                }

                OpcodePrefix::Fd => {
                    if ir == 0xcb {
                        current_prefix = OpcodePrefix::FdCb
                    } else if matches!(ir, 0xdd | 0xed | 0xfd) {
                        return lone_prefix(address, instruction_bytes);
                    } else {
                        break;
                    }
                }

                OpcodePrefix::DdCb | OpcodePrefix::FdCb => {
                    break;
                }
            }
        }

        // Decoded from the bits (see `z80::decoder`), like the CPU does.
        let token = if matches!(current_prefix, OpcodePrefix::DdCb | OpcodePrefix::FdCb) {
            // DD CB d op: `ir` is the displacement, the opcode follows.
            let opcode = read();
            instruction_bytes.push(opcode);
            bemu_chips::z80::decoder::with_operands(current_prefix, opcode, [ir, 0])
        } else {
            let mut operands = [0u8; 2];
            for operand in operands
                .iter_mut()
                .take(bemu_chips::z80::decoder::nb_operand_bytes(current_prefix, ir) as usize)
            {
                *operand = read();
                instruction_bytes.push(*operand);
            }
            bemu_chips::z80::decoder::with_operands(current_prefix, ir, operands)
        };

        DisassembledInstruction {
            token,
            memory: instruction_bytes,
            address,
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
    /// Provides the memory configuration for a proper access
    /// Fill the extra RAM page `page` (a 128K snapshot's second 64K, ...).
    pub fn load_extra_ram_page(&mut self, page: usize, data: &[u8]) {
        self.host_changed();
        self.memory.load_extra_page(page, data);
    }

    pub fn memory_config(&self) -> MemoryConfig {
        let mut ram_config = self.pal.get_ram_configuration();
        if let Some(expansion) = &self.large_ram_expansion {
            ram_config = ram_config.with_expansion_high_bits(expansion.ram_bank_high_bits());
        }
        MemoryConfig(self.rom_config(), ram_config)
    }

    /// The ROMs' configuration (see [`Self::memory_config`]).
    fn rom_config(&self) -> RomConfig {
        // RMR2 (CPC+): the lower ROM's cartridge page and where it is (bits 4-3 at 3: at &0000,
        // the register page at &4000)
        let (lower_rom_page, lower_rom_quarter) = match self.video.ga_plus() {
            Some(plus) => (
                plus.rmr2 & 7,
                bemu_chips::asic::lower_rom_quarter(plus.rmr2),
            ),
            None => (0, 0),
        };
        let rom_number = self.rom_selector.upper_rom_number();
        RomConfig {
            lower_rom: flag(self.video.ga_roms_paged().0),
            upper_rom: flag(self.video.ga_roms_paged().1),
            rom_number,
            lower_rom_page,
            lower_rom_quarter,
            // (the CPC+: the page its ASIC gives that ROM number; its own copy of the number
            // is the selector's, both latched from the same write)
            upper_rom_page: self
                .video
                .plus_asic()
                .map_or(1, |_| bemu_chips::asic::Asic::cartridge_page_of_rom(rom_number)),
        }
    }

    /// Changes the rom configuration of the machine
    pub fn force_rom_config(&mut self, config: RomConfig) {
        self.video.ga_load_roms_paged(
            Some(config.lower_rom.is_enabled()),
            Some(config.upper_rom.is_enabled()),
        );
        self.rom_selector.force_upper_rom_number(config.rom_number);
        // (the CPC+'s ASIC has its own copy of the number)
        if let Some(asic) = self.video.plus_asic_mut() {
            asic.load_rom_number(config.rom_number);
        }
    }

    /// Become a `model`: its ROMs, and RAM banking only on a 6128 (the
    /// MMR is then back to the base 64K). A CPC+ brings its CRTC 3; leaving one gives back the
    /// CRTC the CPC had before (CRTC 0 when there was none). Restart it afterwards.
    pub fn set_model(&mut self, model: CpcModel) {
        self.host_changed();
        self.model = model;
        if !self.keyboard_layout.fits(model) {
            // no ROMs of this language for the model: the English ones
            self.keyboard_layout = Default::default();
        }
        let crtc_type = self.crtc_for_model(model);
        self.replace_crtc(crtc_type);
        self.memory.set_firmware(model, self.keyboard_layout);
        self.ram_banking = model.has_ram_banking();
        self.set_disc_interface(model.has_disc_interface());
        self.pal.reset();
        if !model.is_plus() {
            self.cartridge_device = None;
        }
    }

    /// The CRTC the machine has as a `model`: CRTC 3 on a CPC+, the one it had before on a CPC
    /// (the one fitted when it stays a CPC). Becoming a CPC+ remembers the CRTC it leaves.
    pub(crate) fn crtc_for_model(&mut self, model: CpcModel) -> CrtcType {
        let fitted = self.video.crtc_type();
        if model.is_plus() == (fitted == CrtcType::Crtc3) {
            fitted
        } else if model.is_plus() {
            self.crtc_before_plus = fitted;
            CrtcType::Crtc3
        } else {
            self.crtc_before_plus
        }
    }

    /// What port B's bit 7 (the cassette input) reads with no tape playing: 0 on the CPCs with a
    /// cassette port, 1 on the CPC+, which has none (Shaker A4 prints port B as #DE/#DF on a real
    /// 6128+).
    const CASSETTE_IDLE: bool = V::IS_PLUS;

    /// What goes with the CRTC fitted: the CPC+ has no cassette input. (Its PPI, inside the
    /// ASIC, is the board's kind, see `VideoChips::PpiKind`.)
    fn fit_crtc_chips(&mut self) {
        self.ppi.set_pin(PpiPin::B7, Self::CASSETTE_IDLE);
        // (a CRTC 3 or 4 is one chip with its Gate Array: the board's video part is built for
        // its chips)
    }

    /// Fit a CRTC of another type while the machine runs: the registers (masked as the new
    /// chip stores them), the selected register and the counters go over to the new chip, as a
    /// version 3 snapshot carries them, so the picture goes on where it was. CRTC 3 is inside the
    /// CPC+'s ASIC: a CPC+ takes no other, a CPC cannot take it (see [`Self::change_model`]).
    pub fn change_crtc(&mut self, crtc_type: CrtcType) -> Result<(), String> {
        self.check_crtc(crtc_type)?;
        self.host_changed();
        self.replace_crtc(crtc_type);
        Ok(())
    }

    /// Whether the machine can take a CRTC of `crtc_type` ([`Self::change_crtc`]).
    pub(crate) fn check_crtc(&self, crtc_type: CrtcType) -> Result<(), String> {
        if self.model.is_plus() && crtc_type != CrtcType::Crtc3 {
            return Err(format!(
                "the {} has its CRTC in its ASIC (CRTC 3)",
                self.model.name()
            ));
        }
        if !self.model.is_plus() && crtc_type == CrtcType::Crtc3 {
            return Err(format!(
                "CRTC 3 is inside the CPC+'s ASIC: the {} cannot have it",
                self.model.name()
            ));
        }
        Ok(())
    }

    /// The chip swapped, whatever the model: [`Self::change_crtc`] and [`Self::set_model`]. A
    /// variant of the chip fitted (CRTC 1A and 1B) keeps all of its state.
    ///
    /// Another chip is another board: [`Motherboard`] moves the machine to it first
    /// ([`Self::with_video`]), so the chip is already there.
    fn replace_crtc(&mut self, crtc_type: CrtcType) {
        if self.video.crtc_type() == crtc_type {
            return;
        }
        if self.video.crtc_mut().become_variant(crtc_type) {
            self.fit_crtc_chips();
            return;
        }
        unreachable!("a {crtc_type:?} needs another board: the Motherboard moves to it first")
    }

    /// The machine moved to the video part `W` with a CRTC of `crtc_type` (another CRTC, or a
    /// CPC that becomes a CPC+): what [`Motherboard`] does before [`Self::replace_crtc`], when
    /// the board fitted cannot hold that chip. Everything but the video part moves as it is.
    ///
    /// The new chips start as the old ones stood, as far as their registers say: the CRTC's
    /// registers (masked as the new chip stores them), selected register and counters, as a
    /// version 3 snapshot carries them, and the Gate Array's inks, selected pen, RMR (mode and
    /// ROMs), interrupt counter and sequencer period. What no register holds (a mode written
    /// that the next line takes, the Gate Array's sync counters) starts afresh: the chips are
    /// swapped on a running machine, the next frame is whole.
    pub(crate) fn with_video<W: VideoChips>(self, crtc_type: CrtcType) -> Board<W> {
        let Board {
            video: old,
            cpu,
            pal,
            ppi,
            rom_selector,
            memory,
            large_ram_expansion,
            fdc,
            tape,
            tape_recorder,
            tape_speaker_off,
            expansion_port,
            printer_port,
            joystick_port,
            cartridge_device,
            io_write_serviced,
            us,
            trace_pc_from,
            trace_pc_to,
            trace_pc_min,
            last_traced_pc,
            floating_bus,
            memory_written,
            memory_read_served,
            write_pending,
            video_read,
            psg,
            keyboard,
            bus_log,
            access_maps,
            disc_files,
            saved_disc_files,
            changed_discs,
            io_writes,
            sync_watch,
            model,
            crtc_before_plus,
            ga_type,
            ram_banking,
            disc_interface,
            keyboard_layout,
            t_state_counter,
            nops_counter,
            pc_watch,
            pc_trigger,
            host_id,
            host_changes,
            host_edits,
            replaying,
            precision,
            fallback,
            short_cuts_ran: _,
            quarters_run,
            quiet_quarters_run,
            psg_bus: _,
            shortcut_lazy: _,
        } = self;
        let mut video = W::for_crtc(crtc_type);
        video.crtc_restore(&old.crtc_registers(), old.crtc_selected_register(), Some(old.crtc_counters()));
        for (pen, colour) in old.ga_palette().into_iter().enumerate() {
            let select = if pen == 16 { 0x10 } else { pen as u8 };
            video.ga_load_register(select);
            video.ga_load_register(0x40 | colour);
        }
        let pen = old.ga_selected_pen();
        video.ga_load_register(if pen == 16 { 0x10 } else { pen });
        // (the RMR without its interrupt reset: the counter is loaded next)
        video.ga_load_register(old.ga_rmr() & !0x10);
        video.ga_load_r52(old.ga_r52());
        video.ga_align(old.ga_period());
        video.ga_set_video(old.ga_video());
        let mut board = Board {
            video,
            cpu,
            pal,
            ppi: ppi.into_kind(),
            rom_selector,
            memory,
            large_ram_expansion,
            fdc,
            tape,
            tape_recorder,
            tape_speaker_off,
            expansion_port,
            printer_port,
            joystick_port,
            cartridge_device,
            io_write_serviced,
            us,
            trace_pc_from,
            trace_pc_to,
            trace_pc_min,
            last_traced_pc,
            floating_bus,
            memory_written,
            memory_read_served,
            write_pending,
            video_read,
            psg,
            keyboard,
            bus_log,
            access_maps,
            disc_files,
            saved_disc_files,
            changed_discs,
            io_writes,
            sync_watch,
            model,
            crtc_before_plus,
            ga_type,
            ram_banking,
            disc_interface,
            keyboard_layout,
            t_state_counter,
            nops_counter,
            pc_watch,
            pc_trigger,
            host_id,
            host_changes,
            host_edits,
            replaying,
            precision,
            fallback,
            short_cuts_ran: false,
            quarters_run,
            quiet_quarters_run,
            psg_bus: Default::default(),
            shortcut_lazy: Default::default(),
        };
        board.fit_crtc_chips();
        board
    }

    /// Become another model while running, as [`Self::set_model`] then the reset button: the
    /// RAM, the discs, the tape, the cards on the ports and the extra RAM stay.
    pub fn change_model(&mut self, model: CpcModel) {
        if model == self.model {
            return;
        }
        let old = self.model;
        let own_kb = |model: CpcModel| if model.has_ram_banking() { 128 } else { 64 };
        let total_kb = self.total_ram_kb();
        let disc_interface = self.disc_interface;
        self.set_model(model);
        // what was chosen beyond the old model's own stays: a RAM expansion (the new model's
        // own RAM otherwise), a DDI-1 added or a disc interface removed
        if total_kb != own_kb(old) {
            let _ = self.set_total_ram_kb(Some(total_kb));
        }
        if disc_interface != old.has_disc_interface() {
            self.set_disc_interface(disc_interface);
        }
        self.restart();
    }

    /// The RAM the CPU can reach in all, in KB: 64K without banking, else 64K and the extra
    /// pages.
    pub fn total_ram_kb(&self) -> usize {
        if let Some(banks) = self.large_ram_expansion_bank_count() {
            return 64 + 64 * banks;
        }
        if self.ram_banking {
            64 * (1 + self.extra_ram_pages())
        } else {
            64
        }
    }

    /// The RAM in all (64K to 576K, in 64K steps): the extra pages are added or removed, the
    /// ones kept keep what they hold. The model's own RAM (64K, 128K on a 6128) is
    /// `None`.
    pub fn set_total_ram_kb(&mut self, kb: Option<usize>) -> Result<(), String> {
        // a 4M card (64 banks of 64K): its own RAM, the machine's extra page then out of reach
        if kb == Some(4160) {
            if self.large_ram_expansion_bank_count() != Some(64) {
                self.plug_large_ram_expansion(64);
            }
            return Ok(());
        }
        self.unplug_large_ram_expansion();
        let pages = match kb {
            None if self.model.has_ram_banking() => 1,
            None => 0,
            Some(kb) if kb % 64 == 0 && (64..=576).contains(&kb) => kb / 64 - 1,
            Some(kb) => return Err(format!("{kb}K: 64K to 576K in steps of 64K, or 4160K")),
        };
        self.set_extra_ram_pages(pages);
        // the 6128's own 128K banks RAM, with or without extension
        if self.model.has_ram_banking() {
            self.ram_banking = true;
        }
        Ok(())
    }

    /// Unplug the first card of type `T` from the expansion port, the machine running on.
    pub fn unplug_expansion<T: ExpansionDevice>(&mut self) -> Option<Box<dyn ExpansionDevice>> {
        self.host_changed();
        let port = self.expansion_port.as_deref_mut()?;
        let card = port.unplug::<T>();
        if port.is_empty() {
            self.expansion_port = None;
        }
        self.update_sound_mix();
        card
    }

    /// Plug `device` on the joystick port, in place of joystick 1 (the one there is unplugged).
    pub fn plug_joystick_port(&mut self, device: Box<dyn JoystickPortDevice>) {
        self.host_changed();
        self.joystick_port = Some(device);
    }

    /// Take the device off the joystick port: joystick 1 answers again.
    pub fn unplug_joystick_port(&mut self) -> Option<Box<dyn JoystickPortDevice>> {
        self.host_changed();
        self.joystick_port.take()
    }

    /// The device on the joystick port, if any.
    pub fn joystick_port(&self) -> Option<&dyn JoystickPortDevice> {
        self.joystick_port.as_deref()
    }

    pub fn joystick_port_mut(&mut self) -> Option<&mut dyn JoystickPortDevice> {
        self.joystick_port.as_deref_mut()
    }

    /// Whether the device on the joystick port is a `T`.
    pub fn has_joystick_port<T: JoystickPortDevice>(&self) -> bool {
        self.joystick_port.as_ref().is_some_and(|device| device.as_any().is::<T>())
    }

    /// A device plugged follows the mouse's moves (a mouse, not a light gun): the host can
    /// capture its pointer.
    pub fn wants_relative_pointer(&self) -> bool {
        self.joystick_port.as_ref().is_some_and(|device| device.relative_pointer())
            || self.expansion_port.as_ref().is_some_and(|port| port.relative_pointer())
    }

    /// The host's mouse moved (once a poll): the pointing devices plugged follow it.
    pub fn pointer(&mut self, pointer: &Pointer) {
        let now = self.t_state_counter().value() as u64;
        if let Some(device) = &mut self.joystick_port {
            device.pointer(pointer, now);
        }
        if let Some(port) = &mut self.expansion_port {
            port.pointer(pointer);
        }
    }

    /// Whether a card of type `T` is on the expansion port.
    /// Take every card off the expansion port.
    pub fn unplug_expansions(&mut self) -> Vec<Box<dyn ExpansionDevice>> {
        self.host_changed();
        let cards = self.expansion_port.take().map_or_else(Vec::new, |mut port| port.unplug_all());
        self.update_sound_mix();
        cards
    }

    /// Plug `cards`, but those of a kind already plugged (another machine's cards carried onto this
    /// one, which may come with its own).
    pub fn plug_expansions_missing(&mut self, cards: Vec<Box<dyn ExpansionDevice>>) {
        for card in cards {
            if !self.expansion_port.as_deref().is_some_and(|port| port.has_one_like(card.as_ref())) {
                self.plug_expansion(card);
            }
        }
    }

    pub fn has_expansion<T: ExpansionDevice>(&self) -> bool {
        self.expansion_port
            .as_deref()
            .is_some_and(|port| port.device::<T>().is_some())
    }

    /// Unplug whatever is on the printer port.
    pub fn unplug_printer(&mut self) -> Option<Box<dyn PrinterDevice>> {
        self.host_changed();
        let device = self.printer_port.take().and_then(|mut port| port.unplug());
        self.update_sound_mix();
        device
    }

    /// Put `cartridge` in the slot of a CPC+ (`None`: its system cartridge). Restart it
    /// afterwards, as the cartridge is changed with the power off.
    pub fn insert_cartridge(&mut self, cartridge: Option<bemu_chips::asic::Cartridge>) {
        self.host_changed();
        self.cartridge_device = None;
        self.memory.insert_cartridge(cartridge, self.keyboard_layout);
    }

    /// Put in the slot of a CPC+ a cartridge with a processor of its own (a C4CPC), whose memory
    /// is what it holds at power on. Restart the machine afterwards.
    pub fn plug_cartridge_device(&mut self, mut device: Box<dyn CartridgeDevice>) -> Result<(), String> {
        let cartridge = device.power_on()?;
        self.insert_cartridge(Some(cartridge));
        self.cartridge_device = Some(device);
        Ok(())
    }

    /// The cartridge in the slot is a `T`.
    pub fn cartridge_device<T: CartridgeDevice>(&self) -> Option<&T> {
        self.cartridge_device.as_ref()?.as_any().downcast_ref()
    }

    pub fn cartridge_device_mut<T: CartridgeDevice>(&mut self) -> Option<&mut T> {
        self.cartridge_device.as_mut()?.as_any_mut().downcast_mut()
    }

    /// The cartridge with a processor of its own is switched off and on (its button): its memory
    /// is filled again. Restart the machine afterwards.
    pub fn power_on_cartridge_device(&mut self) -> Result<(), String> {
        let Some(device) = &mut self.cartridge_device else {
            return Ok(());
        };
        let cartridge = device.power_on()?;
        self.fill_cartridge_device(cartridge);
        Ok(())
    }

    /// The memory of the cartridge with a processor of its own holds `cartridge` now. Restart the
    /// machine afterwards.
    pub fn fill_cartridge_device(&mut self, cartridge: bemu_chips::asic::Cartridge) {
        self.host_changed();
        self.memory.insert_cartridge(Some(cartridge), self.keyboard_layout);
    }

    /// The cartridge in the slot of a CPC+ (`None`: its system cartridge, or a CPC).
    pub fn cartridge(&self) -> Option<&bemu_chips::asic::Cartridge> {
        self.memory.inserted_cartridge()
    }

    /// The cartridge of a CPC+, the system one included (`None`: a CPC).
    pub fn any_cartridge(&self) -> Option<&bemu_chips::asic::Cartridge> {
        self.memory.cartridge()
    }

    /// One byte of cartridge page `page` (a CPC+), whatever is paged.
    pub fn read_cartridge_byte(&self, page: u8, offset: u16) -> Option<u8> {
        use bemu_chips::memory::Readable;
        Some(self.memory.cartridge()?.page(page).read(offset & 0x3fff))
    }

    /// The cartridge page upper ROM `number` reads (a CPC+; `None`: a ROM of its own, a CPC).
    pub fn cartridge_page_of_upper_rom(&self, number: u8) -> Option<u8> {
        self.memory.cartridge()?;
        if self.memory.upper_rom(number).is_some() {
            return None;
        }
        self.video.plus_asic().map(|_| bemu_chips::asic::Asic::cartridge_page_of_rom(number))
    }

    /// The CPC+'s register page is at &4000-&7FFF now (RMR2 bits 4-3 at 3).
    pub fn register_page_mapped(&self) -> bool {
        self.in_register_page(0x4000)
    }

    /// One byte of the CPC+'s register page (`address` in &4000-&7FFF), as the CPU reads it
    /// there: `None` where no register answers (the RAM then), or on a CPC.
    pub fn read_register_page(&self, address: u16) -> Option<u8> {
        let (asic, video) = self.video.plus_parts()?;
        asic.read(video, 0x4000 | (address & 0x3fff))
    }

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

    /// Fit `data` as upper ROM `slot` (`None` empties the slot: selecting it gives BASIC, as
    /// on a CPC).
    /// The ROM fitted in upper ROM `slot`, if any.
    pub fn upper_rom(&self, slot: u8) -> Option<&[u8]> {
        self.memory.upper_rom(slot)
    }

    pub fn set_upper_rom(&mut self, slot: u8, data: Option<&[u8]>) -> Result<(), String> {
        self.host_changed();
        self.memory.set_upper_rom(slot, data)
    }

    /// Fit or remove a disc interface (a DDI-1 on a 464): AMSDOS as upper
    /// ROM 7 and the FDC on its ports (the FDC alone on a CPC+: AMSDOS is a page of its cartridge,
    /// which the ASIC shows as ROM 7 with a drive or not).
    pub fn set_disc_interface(&mut self, fitted: bool) {
        self.host_changed();
        self.disc_interface = fitted;
        self.memory.set_amsdos(fitted);
    }

    pub fn has_disc_interface(&self) -> bool {
        self.disc_interface
    }

    /// Whether the MMR banks RAM (6128, or RAM expansion).
    pub fn has_ram_banking(&self) -> bool {
        self.ram_banking
    }

    /// Fit the ROMs of a language (and the keys they type): refused when there are none of it
    /// for the model (see `KeyboardLayout::fits`).
    pub fn set_keyboard_layout(
        &mut self,
        layout: bemu_input::keyboard::KeyboardLayout,
    ) -> Result<(), String> {
        if !layout.fits(self.model) {
            return Err(format!(
                "there are no {} ROMs for the {}",
                layout.language(),
                self.model.name()
            ));
        }
        self.host_changed();
        self.keyboard_layout = layout;
        self.memory.set_firmware(self.model, layout);
        Ok(())
    }

    /// What the keys type, as the ROMs fitted say.
    pub fn keyboard_layout(&self) -> bemu_input::keyboard::KeyboardLayout {
        self.keyboard_layout
    }

    pub fn model(&self) -> CpcModel {
        self.model
    }

    pub fn disable_lower_rom(&mut self) {
        self.video.ga_load_roms_paged(Some(false), None);
    }

    pub fn disable_upper_rom(&mut self) {
        self.video.ga_load_roms_paged(None, Some(false));
    }

    /// Change how many extra 64kb RAM pages are fitted, beyond the base
    /// 64kb every CPC has (1 = a stock 128K CPC 6128, the default; up to 7
    /// = a fully populated 512K expansion, the standard CPC6128-style RAM
    /// select's own limit). See [`Memory::set_extra_pages`]. For a real
    /// >512K expansion card (up to 4MB), use [`Self::plug_large_ram_expansion`]
    /// > instead - it calls this with the card's own bank count.
    pub fn set_extra_ram_pages(&mut self, pages: usize) {
        // A RAM expansion decodes the MMR, on any model.
        self.ram_banking = pages > 0;
        self.memory.set_extra_pages(pages);
    }

    /// All the RAM, as a snapshot stores it: the main 64K then, when RAM is banked, each extra
    /// page of the machine (not the banks of a large expansion card).
    pub fn ram_dump(&self) -> Vec<u8> {
        let mut ram = self.memory.page_dump(None);
        if self.ram_banking {
            for page in 0..self.memory.extra_pages() {
                ram.extend(self.memory.page_dump(Some(page)));
            }
        }
        ram
    }

    /// How many extra 64kb RAM pages are currently fitted.
    pub fn extra_ram_pages(&self) -> usize {
        self.memory.extra_pages()
    }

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
    pub fn plug_large_ram_expansion(&mut self, bank_count: usize) {
        self.host_changed();
        self.ram_banking = true;
        self.large_ram_expansion = Some(LargeRamExpansion::new(bank_count));
    }

    /// Removes whatever [`LargeRamExpansion`] was plugged in (a no-op if
    /// none was), reverting to the stock machine's own single extra page -
    /// automatically reachable again, since `memory_config()` stops calling
    /// `with_expansion_high_bits` at all once `large_ram_expansion` is
    /// `None`.
    pub fn unplug_large_ram_expansion(&mut self) {
        self.host_changed();
        self.large_ram_expansion = None;
    }

    /// How many 64kb banks the currently plugged-in `LargeRamExpansion`
    /// provides, if any - `None` on a stock machine.
    pub fn large_ram_expansion_bank_count(&self) -> Option<usize> {
        self.large_ram_expansion
            .as_ref()
            .map(Expansion::ram_bank_count)
    }

    /// Whatever's plugged into the expansion port, as the trait `Memory`
    /// itself needs to reach its (real, on-card) RAM/ROM - see
    /// `src/memory.rs`'s `Expansion` doc comment for why `Memory` never
    /// owns this storage. Read-only: a `&mut` version would conflict with
    /// also borrowing `self.memory` mutably in the same call, so
    /// [`Self::ram_write`] destructures `self` into its two fields instead,
    /// which the borrow checker can see are disjoint.
    fn expansion_ram_source(&self) -> Option<&dyn Expansion> {
        self.large_ram_expansion
            .as_ref()
            .map(|e| e as &dyn Expansion)
    }

    /// Write `byte` at `addr` of the memory mapped as `config` says (the RAM of the large RAM
    /// expansion included): the one place the write paths below reach the RAM.
    fn ram_write(&mut self, addr: u16, byte: u8, config: &MemoryConfig) {
        let Board {
            memory,
            large_ram_expansion,
            ..
        } = self;
        memory.write(
            addr,
            byte,
            config,
            large_ram_expansion
                .as_mut()
                .map(|e| e as &mut dyn Expansion),
        );
    }

    /// Write `buffer` at `addr` on, as the CPU would (the CPC+'s register page included).
    pub fn write_buffer(&mut self, mut addr: u16, buffer: &[u8]) {
        for &byte in buffer {
            self.write_byte(addr, byte);
            addr = addr.wrapping_add(1);
        }
    }

    /// The CPC+'s register page is mapped at `addr` (RMR2 bits 4-3 at 3): it hides the RAM and
    /// ROMs there, for reads and writes.
    #[inline]
    fn in_register_page(&self, addr: u16) -> bool {
        (0x4000..0x8000).contains(&addr)
            && self.video.ga_plus().is_some_and(|plus| plus.rmr2 & 0x18 == 0x18)
    }

    /// Write one memory byte according to the memory configuration
    #[inline]
    pub fn write_byte(&mut self, addr: u16, byte: u8) {
        if self.in_register_page(addr) {
            self.video.write_register_page(addr, byte);
            return;
        }
        let config = self.memory_config();
        self.ram_write(addr, byte, &config);
    }

    /// Write `word` at `addr` (low byte first), as the CPU would.
    pub fn write_word(&mut self, addr: u16, word: u16) {
        let [low, high] = word.to_le_bytes();
        self.write_byte(addr, low);
        self.write_byte(addr.wrapping_add(1), high);
    }

    /// Read one memory byte according to the memory configuration
    #[inline]
    pub fn read_byte(&self, addr: u16) -> u8 {
        if self.in_register_page(addr) {
            if let Some((asic, video)) = self.video.plus_parts() {
                if let Some(byte) = asic.read(video, addr) {
                    return byte;
                }
            }
        }
        let memory_cfg = self.memory_config();
        self.memory
            .read(addr, &memory_cfg, self.expansion_ram_source())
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

    /// Debug/diagnostic: one byte of a physical RAM bank, whatever the
    /// current CPU mapping, ROMs ignored.
    pub fn read_physical_ram(
        &self,
        page: bemu_chips::memory::PageNumber,
        bank: bemu_chips::memory::BankNumber,
        offset: u16,
    ) -> u8 {
        use bemu_chips::memory::{BankConfig, MemoryConfig, RamConfig};
        let config = MemoryConfig(
            MemoryConfig::default().0,
            RamConfig([BankConfig(page, bank); 4]),
        );
        self.memory
            .read(offset % 0x4000, &config, self.expansion_ram_source())
    }

    /// Record (`true`) or not (`false`, the default) the CPU's bus accesses
    /// for [`Self::take_bus_accesses`]. Watching does not change timing.
    pub fn watch_bus(&mut self, watch: bool) {
        self.bus_log = watch.then(Vec::new);
    }

    /// Record (`true`) or not (the default) the I/O writes alone, for [`Self::take_io_writes`]
    /// (a timing overlay): cheaper than [`Self::watch_bus`].
    pub fn watch_io_writes(&mut self, watch: bool) {
        self.io_writes = watch.then(Vec::new);
    }

    /// The I/O writes `(port, value)` since the last call (none when not watching).
    pub fn take_io_writes(&mut self) -> std::vec::IntoIter<(u16, u8)> {
        self.io_writes
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
            .into_iter()
    }

    /// Follow (`true`) or not (`false`, the default) when the CRTC's VSYNC and HSYNC start, for
    /// [`Self::take_irregular_syncs`]. Watching does not change timing; starting again forgets
    /// the syncs seen before.
    pub fn watch_syncs(&mut self, watch: bool) {
        self.sync_watch = watch.then(|| SyncWatch {
            vsync: self.video.crtc().get_pin(CrtcPin::VS),
            hsync: self.video.crtc().hsync(),
            ..SyncWatch::default()
        });
    }

    /// Whether the syncs are followed ([`Self::watch_syncs`]).
    pub fn watches_syncs(&self) -> bool {
        self.sync_watch.is_some()
    }

    /// The syncs that started an unusual time after the previous one of their kind, since the
    /// last call: a VSYNC not 312 lines (19968 NOPs) after the previous VSYNC, an HSYNC not 64
    /// NOPs after the previous HSYNC. Empty when not watching.
    pub fn take_irregular_syncs(&mut self) -> Vec<IrregularSync> {
        self.sync_watch
            .as_mut()
            .map(|watch| std::mem::take(&mut watch.irregular))
            .unwrap_or_default()
    }

    /// The accesses recorded since the last call (empty when not watching).
    pub fn take_bus_accesses(&mut self) -> Vec<BusAccess> {
        self.bus_log
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Keep (`true`) or not (the default) the maps of the addresses the CPU uses, for
    /// [`Self::take_access_maps`]; they start empty, from now. Keeping them does not change timing.
    pub fn keep_access_maps(&mut self, keep: bool) {
        if keep != self.access_maps.is_some() {
            let now = self.t_state_counter().value();
            self.access_maps = keep.then(|| (now, AccessMaps::default()));
        }
    }

    pub fn keeps_access_maps(&self) -> bool {
        self.access_maps.is_some()
    }

    /// The maps of the addresses used since the T-state returned with them (none when not
    /// kept): they start again empty, from now.
    pub fn take_access_maps(&mut self) -> Option<(usize, AccessMaps)> {
        let now = self.t_state_counter().value();
        let (since, maps) = self.access_maps.as_mut()?;
        let taken = (*since, maps.clone());
        maps.clear();
        *since = now;
        Some(taken)
    }

    /// The maps start again empty, from now (the machine was put elsewhere in time).
    pub fn restart_access_maps(&mut self) {
        let now = self.t_state_counter().value();
        if let Some((since, maps)) = &mut self.access_maps {
            maps.clear();
            *since = now;
        }
    }

    #[inline]
    fn log_bus(&mut self, kind: BusAccessKind, address: u16, value: u8) {
        if let Some((_, maps)) = &mut self.access_maps {
            maps.access(kind, address);
        }
        if let Some(log) = &mut self.bus_log {
            log.push(BusAccess {
                kind,
                address,
                value,
                previous: value,
            });
        }
    }

    /// A memory write, with the byte it replaced.
    fn log_bus_write(&mut self, address: u16, value: u8, previous: u8) {
        if let Some((_, maps)) = &mut self.access_maps {
            maps.written.set(address);
        }
        if let Some(log) = &mut self.bus_log {
            log.push(BusAccess {
                kind: BusAccessKind::MemoryWrite,
                address,
                value,
                previous,
            });
        }
    }

    /// Where the CPU address `addr` lands under the current mapping.
    pub fn physical_address(&self, addr: u16) -> PhysicalAddress {
        let config = self.memory_config();
        let offset = addr & 0x3fff;
        if config.is_in_enabled_lower_rom(addr) {
            PhysicalAddress::LowerRom { offset }
        } else if config.is_in_enabled_upper_rom(addr) {
            PhysicalAddress::UpperRom {
                rom: config.0.rom_number,
                offset,
            }
        } else {
            PhysicalAddress::Ram {
                bank: config.bank_at(addr).physical_index(),
                offset,
            }
        }
    }

    /// How many 16K RAM banks exist: the base 64K plus the extra pages, on
    /// board or on an expansion card.
    /// Where a write to `addr` goes: always RAM, whatever ROM is read there.
    pub fn physical_address_for_write(&self, addr: u16) -> PhysicalAddress {
        PhysicalAddress::Ram {
            bank: self.memory_config().bank_at(addr).physical_index(),
            offset: addr & 0x3fff,
        }
    }

    pub fn physical_bank_count(&self) -> u16 {
        let extra_pages = match self.large_ram_expansion_bank_count() {
            Some(count) => count,
            None => self.extra_ram_pages(),
        };
        4 + 4 * extra_pages as u16
    }

    fn physical_bank_config(&self, bank: u16) -> MemoryConfig {
        let bank_config = BankConfig::of_physical_index(bank, self.large_ram_expansion.is_some());
        MemoryConfig(MemoryConfig::default().0, RamConfig([bank_config; 4]))
    }

    /// One byte of a 16K RAM bank (see [`Self::physical_bank_count`]),
    /// whatever the CPU mapping. `None` for a bank that does not exist.
    pub fn read_bank_byte(&self, bank: u16, offset: u16) -> Option<u8> {
        (bank < self.physical_bank_count()).then(|| {
            self.memory.read(
                offset & 0x3fff,
                &self.physical_bank_config(bank),
                self.expansion_ram_source(),
            )
        })
    }

    /// Write one byte of a 16K RAM bank; `false` for a bank that does not
    /// exist.
    pub fn write_bank_byte(&mut self, bank: u16, offset: u16, byte: u8) -> bool {
        if bank >= self.physical_bank_count() {
            return false;
        }
        let config = self.physical_bank_config(bank);
        self.ram_write(offset & 0x3fff, byte, &config);
        true
    }

    /// Write one byte of the base 64K RAM, whatever is mapped for the CPU
    /// (ROM overlays, extra RAM pages) - the counterpart of
    /// [`Self::read_video_ram_byte`].
    pub fn write_base_ram(&mut self, addr: u16, byte: u8) {
        self.ram_write(addr, byte, &MemoryConfig::default());
    }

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
    #[inline]
    pub fn read_video_ram_byte(&self, addr: u16) -> u8 {
        self.memory
            .read(addr, &MemoryConfig::default(), self.expansion_ram_source())
    }

    /// Read a byte as if the lower ROM was mapped in (and no upper ROM),
    /// whatever the CPU's current mapping is - e.g. to reach the firmware
    /// character matrix at &3800 while a ROM-disabled routine is running.
    #[inline]
    pub fn read_lower_rom_byte(&self, addr: u16) -> u8 {
        self.read_byte_with_roms(addr, Flag::Enable, Flag::Disable)
    }

    fn read_byte_with_roms(&self, addr: u16, lower_rom: Flag, upper_rom: Flag) -> u8 {
        let MemoryConfig(rom, ram) = self.memory_config();
        let config = MemoryConfig(
            RomConfig {
                lower_rom,
                upper_rom,
                ..rom
            },
            ram,
        );
        self.memory.read(addr, &config, self.expansion_ram_source())
    }

    #[inline]
    pub fn read_word(&self, addr: u16) -> u16 {
        u16::from(self.read_byte(addr)) | (u16::from(self.read_byte(addr.wrapping_add(1))) << 8)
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
mod test {
    use super::*;
    // (the board itself: these tests look at its parts)
    type Motherboard = super::Board<bemu_chips::video::Discrete40010<bemu_chips::crtc::Crtc0>>;

    /// The machine boots on the Gate Array: the firmware programs its palette (pen 0 blue, 1
    /// bright yellow, the border blue) and mode 1, and its interrupts are served.
    #[test]
    fn the_firmware_boots_on_the_gate_array() {
        let mut motherboard: Motherboard = MotherboardBuilder::default().build().into_board();
        let (mut interrupts, mut int_n) = (0, true);
        for _ in 0..16 * 64 * 312 * 60 {
            motherboard.tick();
            let now = motherboard.video.ga.get_pin(GaPin::Neg_INT);
            interrupts += usize::from(int_n && !now);
            int_n = now;
        }
        let palette = motherboard.video.ga.palette();
        assert_eq!((palette[0], palette[1], palette[16]), (0x04, 0x0a, 0x04));
        assert_eq!(motherboard.video.ga.shown_mode(), 1);
        // six interrupts per frame, all acknowledged
        assert!((350..=360).contains(&interrupts), "{interrupts} interrupts");
    }

    /// Exploration: on which period of the schematic's sequencer each line of the
    /// Z80 moves, and each output of the CRTC, as the Gate Array sees them.
    #[test]
    #[ignore]
    fn periods_of_the_bus_edges() {
        use std::collections::BTreeMap;
        let mut motherboard: Motherboard = MotherboardBuilder::default().build().into_board();
        let mut seen: BTreeMap<(&str, bool, u8), usize> = BTreeMap::new();
        let mut before = [true; 7];
        for tick in 0..16 * 64 * 312 * 40 {
            motherboard.tick();
            // the period that the clock edge at the end of this tick closes
            let period = (motherboard.video.ga.period() + 15) % 16;
            let cpu = &motherboard.cpu;
            let now = [
                cpu.get_pin(Z80Pin::Neg_M1),
                cpu.get_pin(Z80Pin::Neg_IORQ),
                cpu.get_pin(Z80Pin::Neg_MREQ),
                cpu.get_pin(Z80Pin::Neg_RD),
                cpu.get_pin(Z80Pin::Neg_WR),
                motherboard.video.crtc.get_pin(CrtcPin::HS),
                motherboard.video.crtc.get_pin(CrtcPin::DE),
            ];
            let names = ["/M1", "/IORQ", "/MREQ", "/RD", "/WR", "HS", "DE"];
            if tick > 16 * 64 * 312 * 30 {
                for i in 0..7 {
                    if now[i] != before[i] {
                        *seen.entry((names[i], now[i], period)).or_default() += 1;
                    }
                }
            }
            before = now;
        }
        for ((name, rises, period), count) in seen {
            println!("{name:14} {} seen by the edge that ends period {period:2}: {count}", if rises { "rise" } else { "fall" });
        }
    }

    /// With the Gate Array of the schematic the RAM is written on period 14 of its sequencer,
    /// where it lowers /MWE, whichever T-state the write cycle began on: `LD (HL),A` (no wait
    /// state), `LD (nn),HL` and `LD (HL),n` (one), `PUSH` (three for its first byte). Shaker A1
    /// on a real CPC shows the first byte of a PUSH that late.
    #[test]
    fn the_ram_is_written_where_the_gate_array_strobes_it() {
        let mut motherboard = MotherboardBuilder::default();
        let mut motherboard: Motherboard = motherboard.disable_lower_rom().disable_upper_rom().build().into_board();
        // DI; LD HL,&8000; LD SP,&9000; loop: LD (HL),A; NOP; LD (&8010),HL; NOP; PUSH DE;
        // POP DE; LD (HL),&FF; NOP; JR loop
        let program = [
            0xf3, 0x21, 0x00, 0x80, 0x31, 0x00, 0x90, 0x77, 0x00, 0x22, 0x10, 0x80, 0x00, 0xd5,
            0xd1, 0x36, 0xff, 0x00, 0x18, 0xf3,
        ];
        for (offset, byte) in program.iter().enumerate() {
            motherboard.write_byte(0x4000 + offset as u16, *byte);
        }
        motherboard.cpu_mut().set_pc(0x4000);
        let mut written_before = None;
        let mut writes = 0;
        for _ in 0..16 * 200 {
            motherboard.tick();
            // the period that the clock edge at the end of this tick closed
            let period = (motherboard.video.ga.period() + 15) % 16;
            if motherboard.memory_written != written_before {
                if let Some((addr, _)) = motherboard.memory_written {
                    assert_eq!(period, 14, "write at {addr:04x}");
                    writes += 1;
                }
            }
            written_before = motherboard.memory_written;
        }
        assert!(writes > 40, "{writes} writes");
    }

    /// The period of the 40010's sequencer in which CCLK is low again: the CRTC counts there,
    /// and an HSYNC raised with the character clock reaches the Gate Array's pin in that period
    /// plus the output delay of the chip.
    const CCLK_FALL_PERIOD: u8 = 11;

    /// The period of the 40010 that the clock edge at the end of the last tick closed.
    fn closed_period<V: VideoChips>(motherboard: &Board<V>) -> u8 {
        use bemu_chips::video::GaLike;
        (motherboard.video.ga().ga_period() + 15) % 16
    }

    /// The Gate Array reads how late an HSYNC is on its own clock (R2.JIT): an HSYNC raised
    /// with the character clock reaches its pin in `CCLK_FALL_PERIOD`.
    #[test]
    fn a_normal_hsync_reaches_the_gate_array_on_its_known_clock_step() {
        // (periods after `CCLK_FALL_PERIOD`: each chip's output delay)
        for (crtc_type, delay) in [(CrtcType::Crtc0, 1), (CrtcType::Crtc1A, 2), (CrtcType::Crtc2, 0)] {
            let mut builder = MotherboardBuilder::default();
            builder.set_crtc(crtc_type);
            // (the Gate Array's HSYNC pin is the CRTC's: a wire)
            facade::on_board!(builder.build(), motherboard => {
            let mut motherboard = motherboard;
            let mut rises = 0;
            let mut before = false;
            for _ in 0..16 * 64 * 20 {
                motherboard.tick();
                let hsync = motherboard.video.crtc.get_pin(CrtcPin::HS);
                if hsync && !before {
                    rises += 1;
                    assert_eq!(
                        closed_period(&motherboard),
                        CCLK_FALL_PERIOD + delay,
                        "{crtc_type:?}"
                    );
                }
                before = hsync;
            }
            assert!(rises >= 15, "{crtc_type:?}: {rises} HSYNCs");
            })
        }
    }

    /// An HSYNC of two characters (R3l=2), as the Gate Array has it on its HSYNC pin: two
    /// characters high, after the output delay of the chip, and nothing else. The CRTC 0's is
    /// no different from the others' (doc/R3-2-CRTC0.md).
    #[test]
    fn an_hsync_of_two_characters_as_the_gate_array_sees_it() {
        let expected = "################################";
        for (crtc_type, rise) in [
            (CrtcType::Crtc0, CCLK_FALL_PERIOD + 1),
            (CrtcType::Crtc1A, CCLK_FALL_PERIOD + 2),
            (CrtcType::Crtc2, CCLK_FALL_PERIOD),
        ] {
            let mut builder = MotherboardBuilder::default();
            builder.set_crtc(crtc_type);
            facade::on_board!(builder.build(), motherboard => {
            let mut motherboard = motherboard;
            // (the firmware sets the CRTC up as it starts, R3 included: the HSYNCs are looked at
            // once R3 has been ours for three lines, and from the start again if it is taken
            // back)
            let mut settled = 0;
            let mut waves = Vec::new();
            let mut wave = String::new();
            let mut lows = 0;
            for _ in 0..16 * 64 * 400 {
                if waves.len() == 20 {
                    break;
                }
                if motherboard.video.crtc.regs_r(3) & 0x0f != 2 {
                    motherboard.video.crtc.do_write_register(3, 0x82);
                    settled = 0;
                    waves.clear();
                    wave.clear();
                }
                motherboard.tick();
                settled += 1;
                let hsync = motherboard.video.crtc.get_pin(CrtcPin::HS);
                if settled < 16 * 64 * 3 || (wave.is_empty() && settled == 16 * 64 * 3 && hsync) {
                    settled = settled.min(16 * 64 * 3 - 1);
                    continue;
                }
                if hsync && wave.is_empty() {
                    assert_eq!(closed_period(&motherboard), rise, "{crtc_type:?}");
                }
                if hsync {
                    wave.extend(std::iter::repeat_n('.', lows));
                    wave.push('#');
                    lows = 0;
                } else if !wave.is_empty() {
                    lows += 1;
                    // (two ticks low: the HSYNC is over)
                    if lows == 2 {
                        waves.push(std::mem::take(&mut wave));
                        lows = 0;
                    }
                }
            }
            assert!(waves.len() >= 15, "{crtc_type:?}: {} HSYNCs", waves.len());
            for wave in waves {
                assert_eq!(wave, expected, "{crtc_type:?}");
            }
            })
        }
    }

    /// A card that loads the INT wire, as an M4 board does.
    struct Load;

    impl ExpansionDevice for Load {
        fn tick(&mut self, _port: &mut ExpansionPort) {}

        fn delays_interrupt(&self) -> bool {
            true
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    /// The step of the Gate Array's clock on which it pulls INT, and the step on which the Z80
    /// sees it (it looks every 4 ticks), on a machine that runs its firmware, with or without
    /// a card that loads the INT wire.
    fn interrupt_steps(crtc_type: CrtcType, loaded: bool) -> (u8, u8) {
        let mut builder = MotherboardBuilder::default();
        builder.set_crtc(crtc_type);
        facade::on_board!(builder.build(), motherboard => {
        let mut motherboard = motherboard;
        if loaded {
            motherboard.plug_expansion(Box::new(Load));
        }
        let mut pulled_on = None;
        let mut pulled_before = false;
        for _ in 0..16 * 64 * 312 * 4 {
            // (the Gate Array does this tick on step `step`: its periods counted from where the
            // steps of the board's timings start, as `video::RESET_PERIOD` counts them)
            let step = (motherboard.video.ga.period() + 15 - bemu_chips::ga::SCHEMATIC_PERIOD_AHEAD) % 16;
            motherboard.tick();
            let pulled = !motherboard.video.ga.get_pin(GaPin::Neg_INT);
            if pulled && !pulled_before {
                pulled_on = Some(step);
            }
            pulled_before = pulled;
            if let Some(pulled_on) = pulled_on {
                if !motherboard.cpu.get_pin(Z80Pin::Neg_INT) {
                    // the Z80's pin is low from the end of this tick: the Z80 reads it on the
                    // first of the steps 2, 6, 10 and 14 after this one
                    return (pulled_on, ((step + 2) / 4 * 4 + 2) % 16);
                }
            }
        }
        });
        panic!("{crtc_type:?}: no interrupt");
    }

    /// The Gate Array times its interrupt from its HSYNC pin, which each CRTC moves after its
    /// own delay: nothing else tells it which chip is fitted. The CRTC 2 and the CRTC 0 give
    /// the Z80 the same T-state, the CRTC 1 the next one. A card that loads the INT wire makes
    /// the CRTC 0's interrupt miss its T-state, not the CRTC 2's.
    ///
    /// (The Z80's steps are the ones measured on the older Gate Array, now gone. The first
    /// step is the chip's /INT pin's, which falls once the counter has rippled: see
    /// `GaKind::INTERRUPT_RIPPLE_PERIODS`.)
    #[test]
    fn the_interrupt_step_comes_from_the_crtc_hs_pin() {
        assert_eq!(interrupt_steps(CrtcType::Crtc2, false), (4, 6));
        assert_eq!(interrupt_steps(CrtcType::Crtc0, false), (5, 6));
        assert_eq!(interrupt_steps(CrtcType::Crtc1A, false), (6, 10));
        assert_eq!(interrupt_steps(CrtcType::Crtc3, false), (5, 6));
        assert_eq!(interrupt_steps(CrtcType::Crtc2, true), (4, 6));
        assert_eq!(interrupt_steps(CrtcType::Crtc0, true), (5, 10));
        assert_eq!(interrupt_steps(CrtcType::Crtc1A, true), (6, 10));
    }

    /// The CRTC counts its ticks from the falling edge of CCLK, the Gate Array's pin. On a
    /// 40010 CCLK is high for five periods, and rises eleven ticks into the character.
    #[test]
    fn the_crtc_character_starts_where_cclk_falls() {
        for crtc_type in [
            CrtcType::Crtc0,
            CrtcType::Crtc1A,
            CrtcType::Crtc2,
            CrtcType::Crtc3,
            CrtcType::Crtc4,
        ] {
            let mut builder = MotherboardBuilder::default();
            builder.set_crtc(crtc_type);
            facade::on_board!(builder.build(), motherboard => {
            let mut motherboard = motherboard;
            let high_from = 11;
            // (at power on the CRTC has not had its first clock edge yet)
            for _ in 0..32 {
                motherboard.tick();
            }
            for _ in 0..16 * 64 * 4 {
                motherboard.tick();
                // (after a tick, the Gate Array's pins are those of the next one)
                let next_phase = (motherboard.video.crtc.phase_ticks() + 1) % 16;
                assert_eq!(motherboard.video.ga.get_pin(GaPin::CCLK), next_phase >= high_from, "{crtc_type:?}");
            }
            })
        }
    }

    /// The Z80 takes its place in the microsecond from the Gate Array's READY pin alone: put one
    /// to three T-states off, it waits on the T2 of its next opcode fetch, and its instructions
    /// are whole microseconds apart again.
    #[test]
    fn the_z80_aligns_on_the_ready_pin() {
        {
            for off in 1..4 {
                let mut motherboard = Motherboard::default();
                // the Z80 misses `off` of its clocks
                let mut missed = 0;
                while missed < off {
                    if motherboard.cpu.is_activated() {
                        missed += 1;
                    }
                    motherboard.video.ga.clock_alone();
                    motherboard.sync_chips_pins();
                }
                // the ticks on which an opcode fetch gets through its T2
                let mut fetched = Vec::new();
                for tick in 0..2000u32 {
                    let cpu = &motherboard.cpu;
                    if cpu.is_activated()
                        && cpu.get_pin(Z80Pin::Neg_WAIT)
                        && matches!(
                            cpu.next_state(),
                            bemu_chips::z80::MCycle::FetchOpcode(
                                bemu_chips::z80::TState::T2,
                                0,
                                _
                            )
                        )
                    {
                        fetched.push(tick);
                    }
                    motherboard.tick();
                }
                assert!(fetched.len() > 20);
                for pair in fetched.windows(2) {
                    assert_eq!(
                        (pair[1] - pair[0]) % 16,
                        0,
                        "{off} off: {fetched:?}"
                    );
                }
            }
        }
    }

    /// Every instruction on the whole board: the tick on which each of its memory and port
    /// accesses is served, and the registers after it, against a recorded list
    /// (`bus_services.txt`). What Shaker would see of a change to the Z80's cycles or to how the
    /// board answers them, in seconds. `BEMU_BUS_SERVICES=write` records the list again.
    #[test]
    fn bus_services_are_where_they_were_recorded() {
        use std::fmt::Write;
        let mut now = String::new();
        {
            for op in 0..=255u8 {
                let mut programs = vec![vec![0xcb, op], vec![0xed, op, 0x10, 0x80]];
                if !matches!(op, 0xcb | 0xdd | 0xed | 0xfd | 0x76) {
                    programs.push(vec![op, 0x10, 0x80]);
                    programs.push(vec![0xdd, op, 0x05, 0x80]);
                }
                programs.push(vec![0xfd, 0xcb, 0x05, op]);
                for program in programs {
                    for variant in 0..2 {
                        let mut board = Motherboard::default();
                        let config = board.memory_config();
                        for (i, byte) in program.iter().enumerate() {
                            board.memory.write(0x4004 + i as u16, *byte, &config, None);
                        }
                        // four NOPs first: the instruction starts on a whole microsecond
                        board.cpu.pc.set(0x4000);
                        let mut guard = 0;
                        while !(board.cpu.next_state.is_new_opcode()
                            && board.cpu.pc.get() == 0x4004)
                        {
                            board.tick();
                            guard += 1;
                            assert!(guard < 400);
                        }
                        let (f, bc) = if variant == 0 { (0x00, 0xfe02) } else { (0xff, 0x0001) };
                        board.cpu.set_af(0x1200 | f);
                        board.cpu.bc.set(bc);
                        board.cpu.sp.set(0x9000);
                        board.cpu.hl.set(0x8000);
                        board.cpu.de.set(0x8040);
                        board.cpu.ix.set(0x8100);
                        board.cpu.iy.set(0x8200);
                        board.watch_bus(true);
                        let name: String = program.iter().map(|b| format!("{b:02x}")).collect();
                        let _ = write!(now, "{name} {variant}:");
                        for tick in 0..16 * 14 {
                            board.tick();
                            for access in board.take_bus_accesses() {
                                let kind = match access.kind {
                                    BusAccessKind::MemoryRead => 'R',
                                    BusAccessKind::MemoryWrite => 'W',
                                    BusAccessKind::IoRead => 'I',
                                    BusAccessKind::IoWrite => 'O',
                                };
                                let _ = write!(
                                    now,
                                    " {kind}{tick}:{:04x}={:02x}",
                                    access.address, access.value
                                );
                            }
                        }
                        let c = &board.cpu;
                        let _ = writeln!(
                            now,
                            " | {:04x} {:04x} {:04x} {:04x} {:04x} {:04x}",
                            c.sp.get(),
                            c.af.get(),
                            c.bc.get(),
                            c.de.get(),
                            c.hl.get(),
                            c.ix.get()
                        );
                    }
                }
            }
        }
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/motherboard/bus_services.txt");
        if std::env::var_os("BEMU_BUS_SERVICES").is_some_and(|v| v == "write") {
            std::fs::write(path, &now).unwrap();
            return;
        }
        if let Some(to) = std::env::var_os("BEMU_BUS_SERVICES_DUMP") {
            std::fs::write(to, &now).unwrap();
        }
        let recorded = std::fs::read_to_string(path).unwrap();
        let mut differing = 0;
        for (a, b) in now.lines().zip(recorded.lines()) {
            if a != b {
                if differing < 20 {
                    eprintln!("now      {a}\nrecorded {b}");
                }
                differing += 1;
            }
        }
        assert_eq!(differing, 0, "instructions whose bus accesses moved");
        assert_eq!(now.lines().count(), recorded.lines().count());
    }

    #[test]
    fn test_nop_execution() {
        let mut motherboard = Motherboard::default();
        let memory_config = motherboard.memory_config();

        // setup pins
        motherboard.cpu.set_pin(Z80Pin::Neg_WAIT, true); // delegate that to GA !!
                                                         // install the program
        motherboard.cpu.pc.set(0x4000);
        motherboard.memory.write(0x4000, 0x00, &memory_config, None);

        assert!(
            motherboard.cpu.next_state.is_new_opcode(),
            "We have to start by a new opcode"
        );
        assert!(motherboard.cpu.is_activated());

        // execute it
        let video = motherboard.execute_next_opcode();

        assert_eq!(
            video.len(),
            16 // 4 t-states for 4 mcycles
        );

        assert_eq!(
            motherboard.cpu.pc.value(),
            0x4001,
            "{:x} != {:x} ",
            motherboard.cpu.pc.value(),
            0x4001
        );
    }

    #[test]
    fn test_xor_a_execution() {
        let mut motherboard = Motherboard::default();
        let memory_config = motherboard.memory_config();

        // setup pins
        motherboard.cpu.set_pin(Z80Pin::Neg_WAIT, true); // delegate that to GA !!
                                                         // install the program
        motherboard.cpu.pc.set(0x4000);
        motherboard.cpu.af.set(0xffff);
        motherboard.memory.write(0x4000, 0xaf, &memory_config, None);

        assert!(
            motherboard.cpu.next_state.is_new_opcode(),
            "We have to start by a new opcode"
        );
        assert!(motherboard.cpu.is_activated());

        // execute it
        let video = motherboard.execute_next_opcode();

        assert_eq!(
            video.len(),
            16 // 4 t-states for 4 mcycles
        );

        assert_eq!(
            motherboard.cpu.pc.value(),
            0x4001,
            "{:x} != {:x} ",
            motherboard.cpu.pc.value(),
            0x4001
        );

        assert_eq!(motherboard.cpu.af.high().value(), 0);
    }

    #[test]
    fn test_rom_config() {
        let mut motherboard = Motherboard::default();

        let memory_config = motherboard.memory_config();
        assert_eq!(memory_config.0.lower_rom, Flag::Enable);
        assert_eq!(memory_config.0.upper_rom, Flag::Enable);

        motherboard.disable_lower_rom();
        let memory_config = motherboard.memory_config();
        assert_eq!(memory_config.0.lower_rom, Flag::Disable);
        assert_eq!(memory_config.0.upper_rom, Flag::Enable);

        motherboard.disable_upper_rom();
        let memory_config = motherboard.memory_config();
        assert_eq!(memory_config.0.lower_rom, Flag::Disable);
        assert_eq!(memory_config.0.upper_rom, Flag::Disable);
    }

    #[test]
    fn test_motherboard_builder() {
        let motherboard: Motherboard = MotherboardBuilder::default()
            .disable_lower_rom()
            .disable_upper_rom()
            .build().into_board();
        let memory_config = motherboard.memory_config();
        assert_eq!(memory_config.0.lower_rom, Flag::Disable);
        assert_eq!(memory_config.0.upper_rom, Flag::Disable);
    }

    /// A DD/FD prefix followed by another prefix only costs its M1: the last one applies (RE-WIRED's
    /// loader starts with `FD DD 21`).
    #[test]
    fn a_prefix_after_a_prefix_gives_way_to_it() {
        let mut motherboard = MotherboardBuilder::default();
        let mut motherboard: Motherboard = motherboard.disable_lower_rom().disable_upper_rom().build().into_board();
        // FD DD 21 34 12: LD IX,&1234; FD DD E5: PUSH IX; DD ED 44: NEG; DD FD 21 78 56: LD IY,&5678
        let program = [
            0xfd, 0xdd, 0x21, 0x34, 0x12, 0x3e, 0x05, 0xdd, 0xed, 0x44, 0xdd, 0xfd, 0x21, 0x78,
            0x56,
        ];
        for (offset, byte) in program.iter().enumerate() {
            motherboard.write_byte(0x4000 + offset as u16, *byte);
        }
        motherboard.cpu_mut().set_pc(0x4000);
        for _ in 0..4 {
            motherboard.execute_next_opcode_no_video();
        }
        assert_eq!(motherboard.ix(), 0x1234);
        assert_eq!(motherboard.a(), 0xfb, "NEG of 5");
        assert_eq!(motherboard.iy(), 0x5678);
        assert_eq!(motherboard.pc(), 0x400f);
    }

    #[test]
    fn test_hl_dead_execution() {
        let mut motherboard = Motherboard::default();
        let memory_config = motherboard.memory_config();

        // setup pins
        // install the program
        motherboard.cpu.pc.set(0x4000);
        motherboard.cpu.hl.set(0xff);
        motherboard.memory.write(0x4000, 0x21, &memory_config, None);
        motherboard.memory.write(0x4001, 0xad, &memory_config, None);
        motherboard.memory.write(0x4002, 0xde, &memory_config, None);

        assert!(
            motherboard.cpu.next_state.is_new_opcode(),
            "We have to start by a new opcode"
        );
        assert!(motherboard.cpu.is_activated());

        // execute it
        let video = motherboard.execute_next_opcode();

        assert_eq!(motherboard.cpu.hl.value(), 0xdead);

        assert_eq!(
            motherboard.cpu.pc.value(),
            0x4003,
            "{:x} != {:x} ",
            motherboard.cpu.pc.value(),
            0x4003
        );

        // 11 T-states: the opcode fetch, two reads of 3, and the wait state the Gate Array
        // gives the second one (the instruction after starts in what is left of the third
        // microsecond, and waits there)
        assert_eq!(video.len(), 4 * 11);
    }

    #[test]
    fn test_chips_activation() {
        let mut motherboard = Motherboard::default();

        // setup pins
        motherboard.cpu.set_pin(Z80Pin::Neg_WAIT, true); // delegate that to GA

        let mut count_cpu = 0;
        let mut count_crtc = 0;
        for _i in 0..32 {
            println!(
                "true,{},{}",
                motherboard.cpu.is_activated(),
                motherboard.video.crtc.is_activated()
            );

            if motherboard.cpu.is_activated() {
                count_cpu += 1;
            }

            if motherboard.video.crtc.is_activated() {
                count_crtc += 1;
            }

            motherboard.video.ga.clock_alone();
            motherboard.sync_chips_pins();
        }

        assert_eq!(count_cpu, 32 / 4);

        assert_eq!(count_crtc, 32 / 16);
    }

    #[test]
    fn motherboard_execute_step_nop() {
        let mut motherboard: Motherboard = MotherboardBuilder::default()
            .disable_lower_rom()
            .disable_upper_rom()
            .build().into_board();

        // full of nop, no need to inject
        motherboard.set_pc(0x1000);
        motherboard.execute_next_opcode(); // ensure state is correct (it seems emu ini is wrong)

        motherboard.nops_counter_mut().reset();
        motherboard.set_pc(0x1000);
        let res = motherboard.execute_next_opcode();
        assert_eq!(motherboard.pc(), 0x1001);
        assert_eq!(res.len(), 16);
        assert_eq!(motherboard.nops_counter().value(), 1);
    }

    #[test]
    fn motherboard_execute_step_halt_no_inter() {
        let mut motherboard: Motherboard = MotherboardBuilder::default()
            .disable_lower_rom()
            .disable_upper_rom()
            .build().into_board();

        motherboard.nops_counter_mut().reset();
        motherboard.set_pc(0x1000);
        motherboard.cpu_mut().force_interruption_received(true);

        motherboard.write_byte(0x1000, 0x76);
        let res = motherboard.execute_next_opcode();
        assert_eq!(motherboard.pc(), 0x1000);
        assert_eq!(res.len(), 16);
        assert_eq!(motherboard.nops_counter().value(), 1);
    }

    #[test]
    fn motherboard_execute_step_halt() {
        let mut motherboard: Motherboard = MotherboardBuilder::default()
            .disable_lower_rom()
            .disable_upper_rom()
            .enable_interruptions()
            .build().into_board();

        motherboard.nops_counter_mut().reset();
        motherboard.set_pc(0x1000);
        motherboard.cpu_mut().force_interruption_received(true);
        motherboard.cpu_mut().iff1 = true;
        motherboard.cpu_mut().iff2 = true;

        motherboard.write_byte(0x1000, 0x76);
        let _res = motherboard.execute_next_opcode();
        dbg!(&motherboard.cpu.next_state);
        assert_eq!(motherboard.pc(), 0x38);
        assert_eq!(motherboard.nops_counter().value(), 1 + 5);
    }
}

#[cfg(test)]
mod model_test {
    use super::*;
    // (the board itself: these tests look at its parts)
    type Motherboard = super::Board<bemu_chips::video::Discrete40010<bemu_chips::crtc::Crtc0>>;

    /// A DD or FD before another prefix is an instruction of one byte: the next one starts at
    /// the second prefix, which is the one the processor goes by.
    #[test]
    fn a_prefix_before_a_prefix_is_disassembled_alone() {
        let read = |bytes: &[u8]| {
            let instruction = disassemble_bytes(0x4000, bytes);
            (instruction.memory.to_vec(), instruction.token.to_string().trim().to_owned())
        };
        // DD FD 21 34 12: LD IY,&1234 after a lone DD
        assert_eq!(read(&[0xdd, 0xfd, 0x21, 0x34, 0x12]), (vec![0xdd], "NOP".to_owned()));
        let (bytes, text) = read(&[0xfd, 0x21, 0x34, 0x12]);
        assert_eq!(bytes, [0xfd, 0x21, 0x34, 0x12]);
        assert!(text.starts_with("LD IY"), "{text}");
        for second in [0xdd, 0xed, 0xfd] {
            assert_eq!(read(&[0xfd, second, 0xb0]).0, [0xfd]);
        }
        // DD CB and a plain opcode after DD are not that
        assert_eq!(read(&[0xdd, 0xcb, 0x05, 0x46]).0.len(), 4);
        assert_eq!(read(&[0xdd, 0x00]).0, [0xdd, 0x00]);
    }

    /// Without the picture ([`Motherboard::set_video`]) the machine runs exactly as with it:
    /// the same CPU state and memory after 2 s from the boot, only no pixels made.
    #[test]
    fn a_machine_without_picture_runs_as_with_it() {
        let run = |video: bool| {
            let mut mb: Motherboard = MotherboardBuilder::default().enable_interruptions().build().into_board();
            mb.set_video(video);
            while mb.t_state_counter().value() < 8_000_000 {
                mb.execute_next_opcode_no_video();
            }
            let memory: Vec<u8> = (0..=0xffffu16).map(|addr| mb.read_byte(addr)).collect();
            (
                mb.t_state_counter().value(),
                mb.pc(),
                mb.cpu().af(),
                mb.cpu().hl(),
                mb.cpu().sp(),
                memory,
            )
        };
        assert!(run(true) == run(false));
    }

    /// LD BC,&7FC4: OUT (C),C - then write 0x42 at &4000.
    fn bank_and_write(model: CpcModel, extra_pages: Option<usize>) -> Motherboard {
        let mut builder = MotherboardBuilder::default();
        builder
            .set_model(model)
            .disable_lower_rom()
            .disable_upper_rom();
        if let Some(pages) = extra_pages {
            builder.set_extra_ram_pages(pages);
        }
        let mut mb: Motherboard = builder.build().into_board();
        // The code runs from &8000.
        mb.write_buffer(
            0x8000,
            &[0x01, 0xc4, 0x7f, 0xed, 0x49, 0x3e, 0x42, 0x32, 0x00, 0x40],
        );
        mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
        for _ in 0..4 {
            mb.execute_next_opcode_no_video();
        }
        mb
    }

    #[test]
    fn ram_banking_needs_the_6128_or_an_expansion() {
        let mb = bank_and_write(CpcModel::Cpc6128, None);
        assert_eq!(mb.read_bank_byte(4, 0), Some(0x42), "6128: &4000 is bank 4");
        let mb = bank_and_write(CpcModel::Cpc464, None);
        assert_eq!(
            mb.read_bank_byte(1, 0),
            Some(0x42),
            "stock 464: the MMR does nothing"
        );
        let mb = bank_and_write(CpcModel::Cpc464, Some(1));
        assert_eq!(
            mb.read_bank_byte(4, 0),
            Some(0x42),
            "464 with a 64K expansion"
        );
    }

    #[test]
    fn ram_banking_ignores_a14() {
        let mut builder = MotherboardBuilder::default();
        builder
            .set_model(CpcModel::Cpc6128)
            .disable_lower_rom()
            .disable_upper_rom();
        let mut mb: Motherboard = builder.build().into_board();
        // LD BC,&01C4: OUT (C),C - A15=0 selects the RAM configuration even with A14=0.
        mb.write_buffer(
            0x8000,
            &[0x01, 0xc4, 0x01, 0xed, 0x49, 0x3e, 0x42, 0x32, 0x00, 0x40],
        );
        mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
        for _ in 0..4 {
            mb.execute_next_opcode_no_video();
        }
        assert_eq!(mb.read_bank_byte(4, 0), Some(0x42));
    }

    /// Reads keyboard line 5 with the routine many games use, with or without `OUT &F6,&00`
    /// between the PSG's "latch address" and the switch of port A to input.
    fn read_keyboard_line<V: bemu_chips::video::VideoChips + 'static>(
        model: CpcModel,
        inactive_between: bool,
    ) -> u8 {
        let mut mb: Board<V> = MotherboardBuilder::default().set_model(model).build().into_board();
        let mut lines = [0xff; bemu_input::keyboard::NB_LINES];
        lines[5] = 0x5a;
        mb.keyboard_mut().set_lines(lines);
        // LD BC,&F40E / OUT (C),C / LD BC,&F6C0 / OUT (C),C
        let mut program = vec![0x01, 0x0e, 0xf4, 0xed, 0x49, 0x01, 0xc0, 0xf6, 0xed, 0x49];
        if inactive_between {
            // LD C,&00 / OUT (C),C
            program.extend([0x0e, 0x00, 0xed, 0x49]);
        }
        // LD BC,&F792 / OUT (C),C / LD BC,&F645 / OUT (C),C / LD B,&F4 / IN A,(C)
        // NOP / JR $ (the IN is over once the NOP is fetched)
        program.extend([
            0x01, 0x92, 0xf7, 0xed, 0x49, 0x01, 0x45, 0xf6, 0xed, 0x49, 0x06, 0xf4, 0xed, 0x78,
            0x00, 0x18, 0xfe,
        ]);
        let end = 0x8000 + program.len() as u16 - 2;
        mb.write_buffer(0x8000, &program);
        mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
        for _ in 0..1_000_000 {
            if mb.cpu.reg16(Reg16::Pc).value() == end {
                break;
            }
            mb.tick();
        }
        assert_eq!(mb.cpu.reg16(Reg16::Pc).value(), end, "the routine ran");
        (mb.cpu.reg16(Reg16::Af).value() >> 8) as u8
    }

    /// An IN from the CRTC's write ports (&BCxx, &BDxx: A9 low is the 6845's R/W low) is a write
    /// for the chip, which releases its data pins: the Z80 reads the floating bus, and the chip
    /// takes that byte. One exception is known: with a CRTC 1, the write port (&BDxx) reads
    /// &7F (not a byte the chip drives: an OUT to that port writes the Z80's byte, as the
    /// last lines check).
    ///
    /// Shaker's "CRTC 1 - BE00 CHECK" (BS_CRTC1_A) does it, as its "R31 READ": `LD BC,&BC1F:
    /// OUT (C),C: INC B: IN A,(C)`. A real 6128 with a CRTC 1 shows &7F there (the suite's own
    /// photograph): `Crtc1::left_on_the_bus_when_written`, FITTED to it. An older board gave
    /// the byte of the IN before (&60, the status): it took the CRTC's data pins whenever the
    /// chip was selected, a write included, and those pins still held the copy of the Z80's
    /// last input. Reading a chip's inputs as its outputs went with `Chip::driven_pins`; two of
    /// Shaker's CRTC 1 pictures changed with it (this one and BCTRL_CRTC1_A2), no other.
    #[test]
    fn an_in_from_the_crtc_write_ports_reads_the_floating_bus() {
        for crtc_type in [CrtcType::Crtc0, CrtcType::Crtc1A, CrtcType::Crtc2, CrtcType::Crtc4] {
            for floating in [0xff, 0x7f, 0x3f] {
                let mut builder = MotherboardBuilder::default();
                builder.set_crtc(crtc_type);
                builder.disable_lower_rom().disable_upper_rom();
                let mut mb = builder.build();
                mb.set_floating_bus(floating);
                // DI; LD BC,&BC1F; OUT (C),C; INC B; IN A,(C) [&BD1F]; LD (&8000),A; DEC B;
                // IN A,(C) [&BC1F: selects the bus's byte, 31 again]; LD (&8001),A;
                // LD BC,&BC0C; OUT (C),C; INC B; IN A,(C) [&BD0C]; LD (&8002),A;
                // LD BC,&BC0E; OUT (C),C; LD BC,&BD15; OUT (C),C [R14 = &15]; LD B,&BF;
                // IN A,(C) [R14 read]; LD (&8003),A; JR $
                let program = [
                    0xf3, 0x01, 0x1f, 0xbc, 0xed, 0x49, 0x04, 0xed, 0x78, 0x32, 0x00, 0x80, 0x05,
                    0xed, 0x78, 0x32, 0x01, 0x80, 0x01, 0x0c, 0xbc, 0xed, 0x49, 0x04, 0xed, 0x78,
                    0x32, 0x02, 0x80, 0x01, 0x0e, 0xbc, 0xed, 0x49, 0x01, 0x15, 0xbd, 0xed, 0x49,
                    0x06, 0xbf, 0xed, 0x78, 0x32, 0x03, 0x80, 0x18, 0xfe,
                ];
                for (offset, byte) in program.iter().enumerate() {
                    mb.write_byte(0x4000 + offset as u16, *byte);
                }
                mb.cpu_mut().set_pc(0x4000);
                for _ in 0..16 * 200 {
                    mb.tick();
                }
                let written = if crtc_type == CrtcType::Crtc1A { 0x7f } else { floating };
                assert_eq!(mb.read_byte(0x8000), written, "{crtc_type:?}: &BD1F, 31 selected");
                assert_eq!(mb.read_byte(0x8001), floating, "{crtc_type:?}: the select port");
                assert_eq!(mb.read_byte(0x8002), written, "{crtc_type:?}: &BD0C, 12 selected");
                // (R14, the cursor's high byte, reads back on the CRTC 0, 1 and 2)
                if crtc_type != CrtcType::Crtc4 {
                    assert_eq!(mb.read_byte(0x8003), 0x15, "{crtc_type:?}: an OUT writes its byte");
                }
            }
        }
    }

    /// The CPC+'s PPI, in its ASIC, does not clear port C when port A is set to input (`PpiKind`):
    /// the PSG stays in "latch address" while port A no longer drives the bus, takes &FF as the
    /// register, and the read that follows gives no keyboard. Programs that skip `OUT &F6,&00`
    /// before `OUT &F7,&92` freeze their keyboard on a Plus (Barbarian, Super Cycle, Tornado
    /// Low Level); they work on a CPC, and with that OUT on both.
    #[test]
    fn a_plus_needs_the_psg_inactive_before_port_a_is_set_to_input() {
        use bemu_chips::{crtc::Crtc0, video::{Discrete40010, PlusAsic}};
        type Cpc = Discrete40010<Crtc0>;
        assert_eq!(read_keyboard_line::<Cpc>(CpcModel::Cpc6128, false), 0x5a);
        assert_eq!(read_keyboard_line::<Cpc>(CpcModel::Cpc6128, true), 0x5a);
        assert_eq!(read_keyboard_line::<PlusAsic>(CpcModel::Cpc6128Plus, true), 0x5a);
        assert_ne!(
            read_keyboard_line::<PlusAsic>(CpcModel::Cpc6128Plus, false),
            0x5a,
            "the PSG latched &FF as its register: no keyboard"
        );
    }

    /// A Z80 program on a 6128 Plus selects upper ROMs with OUTs to &DFxx and reads them: each
    /// read gets the cartridge page the ASIC puts on its address pins, out of its own copy of
    /// the ROM number (the debug build also checks, on each read, that the pins agree with
    /// the registers).
    #[test]
    fn a_plus_reads_the_upper_rom_from_the_cartridge_page_on_the_asics_pins() {
        let mut mb: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
            .set_model(CpcModel::Cpc6128Plus)
            .build()
            .into_board();
        // DI / LD BC,&7F84 / OUT (C),C (the lower ROM out, the upper ROM in), then for each
        // ROM number: LD BC,&DFnn / OUT (C),C / LD A,(&C006) / LD (DE),A / INC DE; HALT
        let numbers = [0x83, 0x00, 0x07, 0x9f, 0x0c, 0x80];
        let mut program = vec![0xf3, 0x01, 0x84, 0x7f, 0xed, 0x49];
        for number in numbers {
            program.extend([0x01, number, 0xdf, 0xed, 0x49, 0x3a, 0x06, 0xc0, 0x12, 0x13]);
        }
        program.push(0x76);
        mb.write_buffer(0x8000, &program);
        mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::De).set(0x9000);
        mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
        let mut pages_on_pins = Vec::new();
        for _ in 0..16 * 4 * 400 {
            let read = mb.memory_read_served;
            mb.tick();
            // the page on the pins as the board answers a read of &C006
            if mb.memory_read_served && !read && mb.cpu().get_address_from_pins() == 0xc006 {
                pages_on_pins.push(mb.video.cartridge_page());
            }
        }
        assert_eq!(pages_on_pins, [3, 1, 3, 31, 1, 0], "AMSDOS is page 3, BASIC page 1");
        for (i, page) in pages_on_pins.into_iter().enumerate() {
            assert_eq!(
                mb.read_byte(0x9000 + i as u16),
                mb.read_cartridge_byte(page, 6).unwrap(),
                "ROM &{:02X}",
                numbers[i]
            );
        }
        assert_eq!(mb.video.asic.rom_number(), 0x80, "the ASIC's own copy of the number");
    }

    /// DCSR read while a DMA channel raises its flag: the ASIC drives the register for the
    /// whole cycle, so the Z80 latches the flag raised in the microsecond of its read, also
    /// when the board had put the byte on the bus a tick before (CLAUDESTRAD's PLUSDMA on a
    /// real 6128+: the flag is read 40 us after the raster interrupt, not 41).
    #[test]
    fn a_plus_reads_the_dma_flag_raised_during_the_read() {
        use bemu_chips::video::GaLike;
        let mut mb: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
            .set_model(CpcModel::Cpc6128Plus)
            .build()
            .into_board();
        // the ASIC unlocked, its register page mapped: DMA channel 0 runs a list of INTs
        for byte in [
            0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
            0x8a, 0xcd, 0xee,
        ] {
            if mb.video.asic.crtc_select_written(byte) {
                mb.video.ga.plus_mut().unwrap().video.unlocked = true;
            }
        }
        mb.video.ga.load_register(0xb8);
        for address in (0..0x400).step_by(2) {
            mb.write_byte(address, 0x10);
            mb.write_byte(address + 1, 0x40);
        }
        mb.write_byte(0x6c00, 0x00);
        mb.write_byte(0x6c01, 0x00);
        mb.write_byte(0x6c0f, 0x01);
        // DI / loop: LD A,(&6C0F) / LD (DE),A / INC DE / LD A,&41 / LD (&6C0F),A / JR loop:
        // 17 us a turn, which meets the 64 us of a line on every microsecond in turn; each
        // turn keeps what it read and clears the flag
        mb.write_buffer(
            0x8000,
            &[0xf3, 0x3a, 0x0f, 0x6c, 0x12, 0x13, 0x3e, 0x41, 0x32, 0x0f, 0x6c, 0x18, 0xf4],
        );
        mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::De).set(0x9000);
        mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
        let (mut flag, mut served) = (false, false);
        let (mut t, mut answered) = (0u64, 0u64);
        let mut reads = 0u16;
        // the reads the board answered on the tick before the flag rose
        let mut just_before = Vec::new();
        while just_before.len() < 3 {
            assert!(t < 16 * 64 * 312 * 4, "no read met the flag");
            mb.tick();
            t += 1;
            let now_served = mb.memory_read_served;
            if now_served && !served && mb.cpu.get_address_from_pins() == 0x6c0f {
                answered = t;
                reads += 1;
            }
            served = now_served;
            let now = mb.video.asic.dma_interrupt();
            if now && !flag && answered + 1 == t {
                assert_eq!(mb.video.ga().ga_period(), (MEMORY_READ_PERIOD + 2) % 16);
                just_before.push(reads - 1);
            }
            flag = now;
        }
        // (let the last one be stored)
        for _ in 0..16 * 8 {
            mb.tick();
        }
        for read in just_before {
            assert_eq!(mb.read_byte(0x9000 + read) & 0x40, 0x40, "read {read}");
        }
    }

    /// An IN from the PPI that the CPC+'s ASIC holds (a DMA LOAD has the PSG) reads the PPI once
    /// the hold ends, not the floating bus: a program reading port C in a loop, while LOADs run
    /// on every line, reads the byte it wrote each time.
    #[test]
    fn a_plus_in_held_by_a_dma_load_reads_the_ppi() {
        let mut mb: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
            .set_model(CpcModel::Cpc6128Plus)
            .build()
            .into_board();
        // the ASIC unlocked, its register page mapped: DMA channel 0 runs the list at &0000 of
        // the RAM (zeros: a LOAD of the PSG's register 0 on each line)
        for byte in [
            0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
            0x8a, 0xcd, 0xee,
        ] {
            if mb.video.asic.crtc_select_written(byte) {
                mb.video.ga.plus_mut().unwrap().video.unlocked = true;
            }
        }
        mb.video.ga.load_register(0xb8);
        mb.write_byte(0x6c00, 0x00);
        mb.write_byte(0x6c01, 0x00);
        mb.write_byte(0x6c0f, 0x01);
        mb.video.ga.load_register(0xa0);
        // LD BC,&F602 / OUT (C),C / IN A,(C) / LD (HL),A / INC HL / JR &8000
        mb.write_buffer(0x8000, &[0x01, 0x02, 0xf6, 0xed, 0x49, 0xed, 0x78, 0x77, 0x23, 0x18, 0xf5]);
        mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Hl).set(0x9000);
        mb.cpu_mut().reg16_mut(bemu_chips::z80::Reg16::Pc).set(0x8000);
        let mut holds = 0;
        while mb.cpu.reg16(Reg16::Hl).value() < 0xa000 {
            mb.tick();
            holds += usize::from(mb.video.asic.holds_io());
        }
        assert!(holds > 0, "the ASIC held some of the INs");
        let read: Vec<u8> = (0x9000..0xa000).map(|address| mb.read_byte(address)).collect();
        assert!(
            read.iter().all(|&byte| byte == 0x02),
            "port C read back: {:?}",
            read.iter().enumerate().find(|(_, &byte)| byte != 0x02)
        );
    }

    #[test]
    fn a_plus_maps_its_cartridge_and_its_register_page() {
        let mut mb: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
            .set_model(CpcModel::Cpc6128Plus)
            .build().into_board();
        assert_eq!(mb.crtc().crtc_type(), CrtcType::Crtc3, "the ASIC's CRTC");
        assert!(mb.has_disc_interface() && mb.has_ram_banking());
        let lower_rom: Vec<u8> = (0..0x4000).map(|address| mb.read_byte(address)).collect();
        assert_ne!(
            &lower_rom[..],
            &bemu_base::roms::OS6128[..],
            "the lower ROM is the cartridge's (Plus) firmware"
        );

        // RMR2 does not exist while the lock is closed
        mb.video.ga.load_register(0xb8);
        mb.write_byte(0x6402, 0x5a);
        assert_eq!(
            mb.read_bank_byte(1, 0x2402),
            Some(0x5a),
            "a plain RAM write, the page is not mapped"
        );
        for byte in [
            0xff, 0x00, 0xff, 0x77, 0xb3, 0x51, 0xa8, 0xd4, 0x62, 0x39, 0x9c, 0x46, 0x2b, 0x15,
            0x8a, 0xcd, 0xee,
        ] {
            if mb.video.asic.crtc_select_written(byte) {
                mb.video.ga.plus_mut().unwrap().video.unlocked = true;
            }
        }
        mb.video.ga.load_register(0xb8);
        mb.write_byte(0x6402, 0x21);
        mb.write_byte(0x6403, 0xf7);
        assert_eq!(
            (mb.read_byte(0x6402), mb.read_byte(0x6403)),
            (0x21, 0x07),
            "the palette, in the register page"
        );
        assert_eq!(
            mb.read_bank_byte(1, 0x2402),
            Some(0x5a),
            "the RAM below is not written"
        );
        assert_eq!(
            mb.read_byte(0x7820),
            mb.read_bank_byte(1, 0x3820).unwrap(),
            "where no register is: the RAM"
        );
        mb.video.ga.load_register(0xa0);
        assert_eq!(mb.read_byte(0x6402), 0x5a, "the page unmapped");

        // the lower ROM at &4000 (RMR2 &A9: page 1, BASIC), the upper ROM from the cartridge
        mb.video.ga.load_register(0xa9);
        let basic = mb.read_byte(0x4000);
        mb.force_rom_config(RomConfig {
            upper_rom: Flag::Enable,
            rom_number: 0x81,
            ..mb.memory_config().0
        });
        assert_eq!(
            mb.read_byte(0xc000),
            basic,
            "&DF81 selects the cartridge's page 1 too"
        );
        mb.force_rom_config(RomConfig {
            rom_number: 7,
            ..mb.memory_config().0
        });
        assert_ne!(
            mb.read_byte(0xc006),
            mb.read_byte(0x4006),
            "ROM 7 is AMSDOS (page 3), not BASIC"
        );
        // so it is on a CPC+ with no disc drive: the start of the system cartridge calls it
        for model in [CpcModel::Cpc464Plus, CpcModel::Gx4000] {
            let mut other: Board<bemu_chips::video::PlusAsic> =
                MotherboardBuilder::default().set_model(model).build().into_board();
            assert!(!other.has_disc_interface());
            let mut page = |rom_number| {
                other.force_rom_config(RomConfig {
                    upper_rom: Flag::Enable,
                    rom_number,
                    ..other.memory_config().0
                });
                (0xc000..0xc100).map(|at| other.read_byte(at)).collect::<Vec<_>>()
            };
            assert_eq!(page(7), page(0x83), "{model:?}: ROM 7 is page 3");
            assert_ne!(page(7), page(0), "{model:?}: not BASIC");
        }

        let gx: Board<bemu_chips::video::PlusAsic> = MotherboardBuilder::default()
            .set_model(CpcModel::Gx4000)
            .build().into_board();
        assert!(!gx.has_disc_interface() && !gx.has_ram_banking());
        assert_eq!("6128+".parse::<CpcModel>(), Ok(CpcModel::Cpc6128Plus));
        assert_eq!("GX4000".parse::<CpcModel>(), Ok(CpcModel::Gx4000));
    }

    #[test]
    fn an_interrupt_acknowledge_reads_no_chip() {
        // IM 1 / EI / JR $: the Gate Array's interrupt comes within 52 lines (the machine is
        // not booted: where the firmware's handler goes then does not matter here)
        let mut mb: Motherboard = MotherboardBuilder::default()
            .set_model(CpcModel::Cpc6128)
            .build().into_board();
        mb.write_buffer(0x8000, &[0xed, 0x56, 0xfb, 0x18, 0xfe]);
        mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x8000);
        let mut acknowledged = 0;
        for _ in 0..200_000 {
            mb.tick();
            let cpu = mb.cpu();
            if !cpu.get_pin(Z80Pin::Neg_M1) && !cpu.get_pin(Z80Pin::Neg_IORQ) {
                acknowledged += 1;
                assert!(cpu.get_pin(Z80Pin::Neg_RD), "/RD stays high: no chip is selected");
            }
        }
        assert!(acknowledged > 0, "an interrupt was acknowledged");
    }

    #[test]
    fn the_fdc_answers_with_a_disc_interface_only() {
        // the CPU reads the FDC's status: LD BC,&FB7E / IN A,(C) / NOP / JR $ (the IN is over
        // once the NOP is fetched); A is &00 before
        let msr = |mb: &mut Motherboard| {
            mb.write_buffer(0x8000, &[0x01, 0x7e, 0xfb, 0xed, 0x78, 0x00, 0x18, 0xfe]);
            mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x8000);
            mb.cpu_mut().reg16_mut(Reg16::Af).set(0);
            for _ in 0..1000 {
                if mb.cpu().reg16(Reg16::Pc).value() == 0x8006 {
                    break;
                }
                mb.tick();
            }
            assert_eq!(mb.cpu().reg16(Reg16::Pc).value(), 0x8006, "the IN ran");
            (mb.cpu().reg16(Reg16::Af).value() >> 8) as u8
        };
        let mut mb: Motherboard = MotherboardBuilder::default()
            .set_model(CpcModel::Cpc464)
            .build().into_board();
        assert_eq!(msr(&mut mb), 0xff, "464: nothing on &FB7E");
        assert!(!mb.has_disc_interface());
        let mut mb: Motherboard = MotherboardBuilder::default()
            .set_model(CpcModel::Cpc464)
            .set_disc_interface(true)
            .build().into_board();
        assert_eq!(msr(&mut mb), 0x80, "464 with a DDI-1");
        let mut mb: Motherboard = MotherboardBuilder::default()
            .set_model(CpcModel::Cpc664)
            .build().into_board();
        assert_eq!(msr(&mut mb), 0x80);
        assert_eq!("cpc464".parse::<CpcModel>(), Ok(CpcModel::Cpc464));
        assert!("6129".parse::<CpcModel>().is_err());
    }
}
