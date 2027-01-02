//! NEC uPD765A (aka "FDC") emulation - the floppy disk controller used by
//! the CPC's disk interface.
//!
//! The board drives it through its pins ([`FdcPin`], the `Chip` trait): the data bus, A0, /CS,
//! /RD and /WR of the CPU's side, its clock, and the drives' motor line. The CPC never uses
//! DMA nor the interrupt line - the Z80 always transfers data with plain `IN`/`OUT`, one byte
//! per port access, polling the main status register: the chip's behaviour (command, execution
//! and result phases, status registers) is a byte-level protocol over its two registers, which
//! [`Fdc::read_status`], [`Fdc::data_byte`] and [`Fdc::write_data`] model and its pins call.
//!
//! What it does follows, in this order when they disagree: what was measured on real CPCs (the
//! user's 6128, Roudoudou's study of the CPC's FDC), the chip's microcode
//! (<https://github.com/dbalsom/uPD765>: the addresses in the comments are its), the NEC
//! uPD765A/B datasheet (`doc/fdc.upd765ab.pdf`).
//!
//! With drive timing ([`Fdc::set_realistic_timing`]) the chip lives microsecond by microsecond:
//! it does one [`Step`] after the other, each at its time (see `sequence`), and polls the four
//! drives every 2.048 ms when it has nothing else to do, which is also when it steps their heads.
//! Without, commands and seeks are over at once and only their results count.
//!
//! Not measured on a CPC, read in the microcode: what a data command does to a seek not
//! acknowledged ([`Fdc::regs`]), the time the head stays loaded with HUT = 0, what a seek does
//! below track 0, the times from the last byte of a sector to the results, the exact limit of an
//! overrun, multi-track, Read Track's No Data.

use std::collections::BTreeMap;

use bemu_base::chip::{Activable, Chip, PinsBuffer};
use bemu_base::shortcut::Shortcuts;

use crate::drive_port::{DriveDevice, LAST_CYLINDER};
use bemu_media::disc_image::{flag, size_from_code, DiscImage, Sector, Track};
use cpclib_disc::AnyDisc;

mod drive;
mod format;
mod led;
mod seek;
mod sequence;
mod timing;
mod transfer;

pub use drive::{DriveKind, FdcDrive};
pub use led::LedMeter;
use drive::Drive;
pub use seek::HeadMove;
use seek::HeadUnit;
use sequence::Step;
use timing::*;
use transfer::{transfer_size, Transfer};

/// Main status register bits (datasheet Table 2).
mod msr {
    pub const RQM: u8 = 1 << 7; // Request for Master: data register ready
    pub const DIO: u8 = 1 << 6; // Data I/O direction: 1 = FDC -> CPU
    pub const EXM: u8 = 1 << 5; // Execution mode (non-DMA)
    pub const CB: u8 = 1 << 4; // FDC busy
}

/// ST0 (datasheet Table 3).
mod st0 {
    pub(crate) const IC_ABNORMAL: u8 = 0x40;
    pub(crate) const IC_INVALID: u8 = 0x80;
    pub(crate) const IC_READY_CHANGED: u8 = 0xc0;
    pub const SE: u8 = 1 << 5; // Seek End
    pub const EC: u8 = 1 << 4; // Equipment Check: no track 0 after 77 steps
    pub const NR: u8 = 1 << 3; // Not Ready
}

/// ST1 (datasheet Table 3).
mod st1 {
    pub const EN: u8 = 1 << 7; // End of cylinder (no TC on a CPC: every command ends on EOT)
    pub const DE: u8 = 1 << 5; // Data Error (CRC)
    pub const OR: u8 = 1 << 4; // Overrun
    pub const ND: u8 = 1 << 2; // No Data (sector not found)
    pub const NW: u8 = 1 << 1; // Not Writable
    pub const MA: u8 = 1 << 0; // Missing Address mark
}

/// ST2 (datasheet Table 3).
mod st2 {
    pub const CM: u8 = 1 << 6; // Control Mark (deleted data mark)
    pub const DD: u8 = 1 << 5; // Data error in the Data field
    pub const WC: u8 = 1 << 4; // Wrong Cylinder
    pub const SH: u8 = 1 << 3; // Scan equal Hit
    pub const SN: u8 = 1 << 2; // Scan Not satisfied
    pub const BC: u8 = 1 << 1; // Bad Cylinder (C = &FF)
    pub const MD: u8 = 1 << 0; // Missing Data address mark
}

/// ST3 (datasheet Table 3).
mod st3 {
    pub const WP: u8 = 1 << 6; // Write Protected
    pub const RY: u8 = 1 << 5; // Ready
    pub const T0: u8 = 1 << 4; // Track 0
    pub const TS: u8 = 1 << 3; // Two-sided (a copy of WP on a CPC)
}

/// Number of unit-select values the chip can address (US1-US0).
const NB_UNITS: usize = 4;
/// The drives behind them: US1 is not wired on a CPC, units 2 and 3 are the drives 0 and 1 again
/// (the chip still keeps what it knows of each apart).
const NB_DRIVES: usize = 2;

/// The drive the chip's unit `unit` selects.
const fn drive_of(unit: usize) -> usize {
    unit % NB_DRIVES
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Phase {
    Command,
    Execution,
    Result,
}

/// The commands of the uPD765A (datasheet Table 4). `Version` is a 765B
/// command: on the 765A it is just another invalid command (ST0 = &80).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Cmd {
    ReadData,
    ReadDeletedData,
    WriteData,
    WriteDeletedData,
    ReadTrack,
    ReadId,
    FormatTrack,
    ScanEqual,
    ScanLowOrEqual,
    ScanHighOrEqual,
    Recalibrate,
    SenseInterruptStatus,
    Specify,
    SenseDriveStatus,
    Seek,
    Invalid,
}

impl Cmd {
    /// `byte` is the very first command-phase byte (the command code, still
    /// carrying its MT/MF/SK flag bits in D7-D5).
    /// (The chip compares the five commands without flags with the whole byte: with one of these
    /// bits set they are invalid. 0B5-0D7.)
    fn from_byte(byte: u8) -> Self {
        match byte {
            0x03 => return Cmd::Specify,
            0x04 => return Cmd::SenseDriveStatus,
            0x07 => return Cmd::Recalibrate,
            0x08 => return Cmd::SenseInterruptStatus,
            0x0f => return Cmd::Seek,
            _ => {}
        }
        match byte & 0x1f {
            0x02 => Cmd::ReadTrack,
            0x05 => Cmd::WriteData,
            0x06 => Cmd::ReadData,
            0x09 => Cmd::WriteDeletedData,
            0x0a => Cmd::ReadId,
            0x0c => Cmd::ReadDeletedData,
            0x0d => Cmd::FormatTrack,
            0x11 => Cmd::ScanEqual,
            0x19 => Cmd::ScanLowOrEqual,
            0x1d => Cmd::ScanHighOrEqual,
            _ => Cmd::Invalid,
        }
    }

    /// Total command-phase length (command code byte included).
    fn command_len(self) -> usize {
        match self {
            Cmd::ReadData
            | Cmd::ReadDeletedData
            | Cmd::WriteData
            | Cmd::WriteDeletedData
            | Cmd::ReadTrack
            | Cmd::ScanEqual
            | Cmd::ScanLowOrEqual
            | Cmd::ScanHighOrEqual => 9,
            Cmd::FormatTrack => 6,
            Cmd::ReadId | Cmd::Recalibrate | Cmd::SenseDriveStatus => 2,
            Cmd::Specify | Cmd::Seek => 3,
            Cmd::SenseInterruptStatus | Cmd::Invalid => 1,
        }
    }

    /// Direction of the execution-phase transfer: true = the CPU sends the
    /// bytes (Write, Scan and Format take data from the CPU).
    fn is_from_cpu(self) -> bool {
        matches!(
            self,
            Cmd::WriteData
                | Cmd::WriteDeletedData
                | Cmd::FormatTrack
                | Cmd::ScanEqual
                | Cmd::ScanLowOrEqual
                | Cmd::ScanHighOrEqual
        )
    }

    fn is_scan(self) -> bool {
        matches!(
            self,
            Cmd::ScanEqual | Cmd::ScanLowOrEqual | Cmd::ScanHighOrEqual
        )
    }

    fn is_write(self) -> bool {
        matches!(self, Cmd::WriteData | Cmd::WriteDeletedData)
    }

    /// The command writes on the disc: refused when it is protected.
    fn needs_writing(self) -> bool {
        self.is_write() || self == Cmd::FormatTrack
    }

    /// Whether the data mark the command is looking for is the deleted one.
    fn wants_deleted_mark(self) -> bool {
        matches!(self, Cmd::ReadDeletedData | Cmd::WriteDeletedData)
    }
}

// Command-phase byte indices (datasheet Table 4).
const CMD_CODE: usize = 0;
const CMD_UNIT: usize = 1;
const CMD_C: usize = 2;
const CMD_H: usize = 3;
const CMD_R: usize = 4;
const CMD_N: usize = 5;
const CMD_EOT: usize = 6;
const CMD_GPL: usize = 7;
const CMD_DTL: usize = 8; // also STP for the scan commands
                          // Format Track (Write ID) command bytes
const FMT_N: usize = 2;
const FMT_SC: usize = 3;
const FMT_GPL: usize = 4;
const FMT_D: usize = 5;

impl CommandRecord {
    /// The command's name ("ReadData", "Seek"...).
    pub fn name(&self) -> String {
        format!(
            "{:?}",
            Cmd::from_byte(self.command.first().copied().unwrap_or(0))
        )
    }
}

/// How many of the last commands [`Fdc::recent_commands`] keeps.
const RECENT_COMMANDS: usize = 16;

/// One command as seen on the data register: the bytes the CPU wrote and
/// the result bytes the FDC answered (empty for commands with no result).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CommandRecord {
    /// How many more times it ran right after, the same (a driver polling Sense Interrupt
    /// Status): counted in [`Fdc::recent_commands`] only.
    pub repeats: u32,
    pub command: Vec<u8>,
    pub result: Vec<u8>,
    /// Microseconds (with drive timing) when the command was complete and when its result began
    pub start_us: u64,
    pub end_us: u64,
}

/// The pins of the disc unit (the uPD765A and its drives) the board drives. CLK and MOTOR are
/// not the uPD765A's own: CLK is the board's 1 MHz (the Gate Array's CCLK), on whose rising
/// edges the model counts its microseconds (the chip's own 4 MHz clock is not modelled below
/// that); MOTOR is the drives' motor line, the output of the board's motor flip-flop (written
/// by an OUT to &FA7E, see the board).
#[allow(non_camel_case_types)]
#[derive(Copy, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[repr(u64)]
pub enum FdcPin {
    D0 = 1 << 0,
    D1 = 1 << 1,
    D2 = 1 << 2,
    D3 = 1 << 3,
    D4 = 1 << 4,
    D5 = 1 << 5,
    D6 = 1 << 6,
    D7 = 1 << 7,
    /// The register: 0 the main status register, 1 the data register.
    A0 = 1 << 8,
    Neg_CS = 1 << 9,
    Neg_RD = 1 << 10,
    Neg_WR = 1 << 11,
    CLK = 1 << 12,
    MOTOR = 1 << 13,
}

impl From<FdcPin> for u64 {
    fn from(val: FdcPin) -> Self {
        val as u64
    }
}

/// /CS, /RD and /WR high: the chip not selected; the motor off.
fn idle_pins() -> PinsBuffer {
    const IDLE: u64 = FdcPin::Neg_CS as u64 | FdcPin::Neg_RD as u64 | FdcPin::Neg_WR as u64;
    PinsBuffer(IDLE, IDLE)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Fdc {
    /// Its pins (see [`FdcPin`]).
    #[serde(default = "idle_pins")]
    pins: PinsBuffer,
    /// The data bus driven: a read of a register (/CS and /RD low).
    #[serde(default)]
    driving: bool,
    /// The read under way gave a byte of the data register: the chip goes on to the next one
    /// when it ends.
    #[serde(default)]
    giving: bool,
    motor: bool,
    /// When the motor was last switched off (None: not since the machine started), and from when
    /// the drive is ready after it was switched on: a real 3" drive needs its spindle to reach its
    /// speed (see `spin_up_us`).
    motor_off_at: Option<u64>,
    /// When the motor was last switched on.
    motor_on_at: u64,
    ready_at: u64,
    /// From when the heads read IDs and sectors: a little after the READY line (see `set_motor`).
    read_ready_at: u64,
    /// Commands that reached their execution phase (sector transfers), wrapping: a drive light's flashes.
    executions: u32,
    drives: [Drive; NB_DRIVES],
    /// A drive with a processor of its own in place of A or B (a Gotek): the host's, not the
    /// chips' state.
    #[serde(skip)]
    devices: [Option<Box<dyn DriveDevice>>; 2],

    /// Main status register.
    st: u8,
    st0: u8,
    st1: u8,
    st2: u8,

    /// What the chip knows of each unit (R08-R0F).
    units: [HeadUnit; NB_UNITS],
    /// R00-R03, which have two uses: C, H, N and EOT of a data command (what its result says of the
    /// sector), and the cylinder each unit seeks (its steps left when it recalibrates). So a data
    /// command given while a head moves, or before Sense Interrupt Status told the end of the
    /// move, sends it elsewhere afterwards.
    regs: [u8; 4],
    /// R13: R.
    r: u8,
    /// The two parameters of the last Specify: SRT and HUT, HLT and ND. (The chip comes out of
    /// its reset without: AMSDOS's are there.)
    specify: [u8; 2],

    phase: Phase,
    current_cmd: Cmd,
    command: Vec<u8>,
    command_len: usize,

    result: Vec<u8>,
    result_pos: usize,

    xfer: Transfer,
    /// Bytes of the sector currently being transferred in the execution
    /// phase (the *whole* sector is fetched up front; `read_data`/
    /// `write_data` just walk through it one byte at a time, matching what
    /// the real chip does one bit-cell at a time).
    exec_data: Vec<u8>,
    exec_pos: usize,

    /// Every command executed so far, when logging was asked for (see
    /// [`Fdc::start_command_log`]): a debugging aid for whoever needs to see
    /// what a driver such as AMSDOS really says to the chip.
    #[serde(skip)]
    command_log: Option<Vec<CommandRecord>>,
    /// The last commands (always kept, a few): the debugger's FDC window.
    #[serde(skip)]
    recent: std::collections::VecDeque<CommandRecord>,
    /// The last moves of the heads, for who hears the drives (`None`: nobody does).
    #[serde(skip)]
    head_moves: Option<Vec<HeadMove>>,
    /// The changes to the discs so far (a sector written, a track formatted, a disc editor's
    /// change): the discs are not in the state, the past kept follows them by it (see
    /// [`Fdc::put_back_disc`]).
    #[serde(skip)]
    disc_writes: u64,
    /// The discs put in the drives so far (another one, or one of the past put back): with
    /// `disc_writes`, what a picture of a disc is kept by.
    #[serde(skip)]
    disc_swaps: u64,
    /// The host changed the drives (a kind, a disc flipped, the timing): a past kept is of
    /// other drives (see `Motherboard::host_identity`).
    #[serde(skip)]
    config_changes: u64,

    /// Real drive timing (rotation, seek, 32 us a byte) instead of instant transfers.
    timing: bool,
    /// Microseconds since the machine started.
    now_us: u64,
    /// MSR bits D0B-D3B: units that seek, or whose end of seek was not told yet.
    seeking: u8,

    /// The data register (R18): what the CPU wrote last or the chip gave last.
    reg: u8,
    /// The CPU's side of it was used (a byte written, or the register read when the chip wanted
    /// one) and the chip has not taken it yet.
    reg_full: bool,
    /// When the CPU last wrote it.
    written_at: u64,
    /// What the chip does next, each at its time.
    plan: std::collections::VecDeque<(u64, Step)>,
    /// When the next byte of the sector is wanted or passes, and how many were.
    next_byte_at: u64,
    asked: usize,
    /// Nothing happens before this instant.
    wake_at: u64,
    /// The chip looks at its data register every 4 us from this instant on (every 2 for a
    /// parameter).
    looks_from: u64,
    /// The round of the drives under way ends then: a command waits for it.
    busy_until: u64,
    /// The next tick of the 2.048 ms clock; one that fell while the chip was at something else.
    tick_at: u64,
    tick_pending: bool,
    /// Ticks before the head is unloaded, then the drives polled again (R16).
    head_count: u8,
    head_loaded: bool,
    /// US1-US0, and since when: a drive's LED is lit while it is selected.
    selected: u8,
    selected_at: u64,
    /// How long each drive was selected (see [`Fdc::led_us`]).
    led_us: [u64; NB_DRIVES],
    /// A search on a drive that does not turn, READY forced: no index hole ends it.
    stalled: bool,
    /// The unit the last command with a drive number named.
    addressed: u8,
}

impl Default for Fdc {
    fn default() -> Self {
        let mut fdc = Self {
            pins: idle_pins(),
            driving: false,
            giving: false,
            motor: false,
            motor_off_at: None,
            motor_on_at: 0,
            ready_at: 0,
            read_ready_at: 0,
            executions: 0,
            drives: Default::default(),
            devices: [None, None],
            st: 0,
            st0: 0,
            st1: 0,
            st2: 0,
            units: Default::default(),
            regs: [0; 4],
            r: 0,
            specify: [0xa1, 0x03],
            phase: Phase::Command,
            current_cmd: Cmd::Invalid,
            command: Vec::new(),
            command_len: 1,
            result: Vec::new(),
            result_pos: 0,
            xfer: Transfer::default(),
            exec_data: Vec::new(),
            exec_pos: 0,
            command_log: None,
            recent: std::collections::VecDeque::new(),
            head_moves: None,
            disc_writes: 0,
            disc_swaps: 0,
            config_changes: 0,
            timing: false,
            now_us: 0,
            seeking: 0,
            reg: 0,
            reg_full: false,
            written_at: 0,
            plan: std::collections::VecDeque::new(),
            next_byte_at: u64::MAX,
            asked: 0,
            wake_at: 0,
            looks_from: 0,
            busy_until: 0,
            tick_at: 0,
            tick_pending: false,
            head_count: 0,
            head_loaded: false,
            selected: 0,
            selected_at: 0,
            led_us: [0; NB_DRIVES],
            stalled: false,
            addressed: 0,
        };
        fdc.reset();
        fdc
    }
}

impl Fdc {
    /// The writes to the discs so far (see `disc_writes`).
    pub fn disc_writes(&self) -> u64 {
        self.disc_writes
    }

    /// The discs put in the drives so far (see `disc_swaps`): the same count and the same
    /// [`Self::disc_writes`], the same discs.
    pub fn disc_swaps(&self) -> u64 {
        self.disc_swaps
    }

    /// How many times the host changed the drives (see `config_changes`).
    pub fn config_changes(&self) -> u64 {
        self.config_changes
    }

    /// Takes the state of `saved` (a snapshot's, a checkpoint's), keeping the discs in the drives
    /// (they are media, not the chip's state), whether they were written since loaded (to be
    /// saved), and the command logs.
    pub fn restore(&mut self, mut saved: Fdc) {
        for (drive, mine) in saved.drives.iter_mut().zip(&mut self.drives) {
            drive.disc = mine.disc.take();
            drive.modified = mine.modified;
            drive.protected = mine.protected;
        }
        saved.devices = std::mem::take(&mut self.devices);
        saved.config_changes = self.config_changes;
        saved.command_log = self.command_log.take();
        saved.recent = std::mem::take(&mut self.recent);
        saved.head_moves = self.head_moves.take();
        saved.disc_writes = self.disc_writes;
        saved.disc_swaps = self.disc_swaps;
        *self = saved;
        // (a state from before the chip had pins: its motor line as its motor)
        let motor = if self.motor { FdcPin::MOTOR as u64 } else { 0 };
        for word in [&mut self.pins.0, &mut self.pins.1] {
            *word = (*word & !(FdcPin::MOTOR as u64)) | motor;
        }
        // (the state is of another drive, maybe: what is in its place now is still there)
        for (drive, device) in self.drives.iter_mut().zip(&self.devices) {
            if device.is_some() {
                drive.kind = DriveKind::Gotek;
                drive.flipped = false;
            }
        }
        self.tell_devices_their_cylinder();
    }

    pub fn reset(&mut self) {
        self.motor = false;
        self.st0 = 0;
        self.st1 = 0;
        self.st2 = 0;
        self.units = Default::default();
        self.result.clear();
        self.result_pos = 0;
        self.exec_data.clear();
        self.exec_pos = 0;
        self.seeking = 0;
        self.reg_full = false;
        self.plan.clear();
        self.next_byte_at = u64::MAX;
        self.tick_at = self.now_us + TICK_US;
        self.tick_pending = false;
        self.head_count = 0;
        self.head_loaded = false;
        self.busy_until = self.now_us;
        self.stalled = false;
        self.addressed = 0;
        self.select(0);
        for drive in &mut self.drives {
            drive.track = 0;
            drive.cursor = 0;
        }
        self.tell_devices_their_cylinder();
        self.current_cmd = Cmd::Invalid;
        self.idle();
    }

    /// The CPC's RESET line: the controller starts again (no command, motor off, no interrupt
    /// pending), but the heads stay where they are: only a recalibrate moves them.
    pub fn reset_line(&mut self) {
        let heads: Vec<(u8, usize)> = self.drives.iter().map(|d| (d.track, d.cursor)).collect();
        self.reset();
        for (drive, (track, cursor)) in self.drives.iter_mut().zip(heads) {
            drive.track = track;
            drive.cursor = cursor;
        }
        self.tell_devices_their_cylinder();
    }

    /// The drives as a snapshot of another emulator's says them: no command under way, the motor on (at
    /// its speed) or off, the head of drive A over `track`.
    pub fn resume(&mut self, motor: bool, track: u8) {
        self.reset_line();
        self.drives[0].track = track.min(self.last_cylinder(0));
        self.drives[0].cursor = 0;
        self.tell_devices_their_cylinder();
        self.drives.iter_mut().for_each(|drive| drive.seen_from = 0);
        self.set_motor(motor);
        self.ready_at = self.now_us;
        self.read_ready_at = self.now_us;
        // (the chip knew it all already)
        for unit in 0..NB_UNITS {
            let drive = drive_of(unit);
            self.units[unit].cylinder = self.drives[drive].track;
            self.units[unit].ready = self.ready_line(drive);
        }
    }

    /// Start recording every command (and its result) from now on.
    pub fn start_command_log(&mut self) {
        self.command_log = Some(Vec::new());
    }

    /// The last commands run (the last at the end), whether or not a log is recorded.
    pub fn recent_commands(&self) -> impl DoubleEndedIterator<Item = &CommandRecord> {
        self.recent.iter()
    }

    /// The commands recorded since [`Fdc::start_command_log`].
    pub fn command_log(&self) -> &[CommandRecord] {
        self.command_log.as_deref().unwrap_or_default()
    }

    /// Real drive timing: rotation (200 ms a turn, 32 us a byte), head steps, 12 us between the bytes
    /// of the command and result phases, overrun when the CPU is too slow. Off, transfers are instant.
    pub fn set_realistic_timing(&mut self, on: bool) {
        self.config_changes += 1;
        self.count_led();
        self.timing = on;
        self.set_wake();
    }

    /// Microseconds since the machine started (0 without drive timing).
    pub fn time_us(&self) -> u64 {
        self.now_us
    }

    /// A microsecond of the chip's clock, its pins as they were: what a tick does on the rise
    /// of CLK when no other pin moved ([`Chip::execute_tick`]), without the pin.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    #[inline]
    pub fn shortcut_microsecond(&mut self, _permit: Shortcuts) {
        self.advance(1);
    }

    pub fn set_motor(&mut self, on: bool) {
        self.count_led();
        if on && !self.motor {
            let off_s = self.motor_off_at.map(|t| self.now_us.saturating_sub(t) as f64 / 1e6);
            let mechanics = DriveKind::ThreeInch;
            self.motor_on_at = self.now_us;
            self.ready_at = self.now_us;
            self.read_ready_at = self.now_us;
            if self.timing {
                self.ready_at += mechanics.spin_up_us(off_s);
                self.read_ready_at = self.ready_at + mechanics.read_ready_delay_us();
            }
        } else if !on && self.motor {
            self.motor_off_at = Some(self.now_us);
        }
        let stops = self.motor && !on;
        self.motor = on;
        if stops {
            (0..NB_DRIVES).for_each(|drive| self.drive_lost(drive, false));
        }
        self.drive_answers();
    }

    /// ST0, ST1 and ST2 of the last command (for debuggers).
    pub fn status_registers(&self) -> [u8; 3] {
        [self.st0, self.st1, self.st2]
    }

    /// The phase the chip is in: "command", "execution" or "result".
    pub fn phase_name(&self) -> &'static str {
        match self.phase {
            Phase::Command => "command",
            Phase::Execution => "execution",
            Phase::Result => "result",
        }
    }

    /// The command being executed or last executed, as named in the
    /// datasheet (`ReadData`, `Seek`...).
    pub fn command_name(&self) -> String {
        format!("{:?}", self.current_cmd)
    }

    /// The drive the last command addressed (0 = A, 1 = B).
    pub fn selected_drive(&self) -> usize {
        drive_of(usize::from(self.addressed))
    }

    /// How long the drive `drive` (0 = A, 1 = B) was selected since the machine started, in
    /// microseconds: its LED is lit then, the motor on or off (Big Cheese 2 plays with it, the
    /// motor off). Between two looks at it, the share of the time is the LED's brightness: 3% for
    /// drive A at rest, the chip's round of the drives ending on drive B. Without drive timing there is no round:
    /// the drive last addressed, while the motor turns.
    pub fn led_us(&self, drive: usize) -> u64 {
        self.led_us[drive] + if self.lit() == Some(drive) { self.now_us.saturating_sub(self.selected_at) } else { 0 }
    }

    /// The drive whose LED is lit.
    fn lit(&self) -> Option<usize> {
        (self.timing || self.motor).then_some(drive_of(usize::from(self.selected)))
    }

    /// The time the LEDs were lit so far is counted: the selected drive or the motor changes.
    fn count_led(&mut self) {
        if let Some(drive) = self.lit() {
            self.led_us[drive] += self.now_us.saturating_sub(self.selected_at);
        }
        self.selected_at = self.now_us;
    }

    fn select(&mut self, unit: u8) {
        self.count_led();
        self.selected = unit & 3;
    }

    /// The cylinder the head of the drive of `unit` (0-3) is over.
    pub fn track(&self, unit: usize) -> u8 {
        self.drives[drive_of(unit)].track
    }

    /// Whether a command is under way (CB of the main status register).
    pub fn busy(&self) -> bool {
        self.read_status() & msr::CB != 0
    }

    pub fn motor(&self) -> bool {
        self.motor
    }

    /// The index, in the list of sectors of the track under its head, of the sector that will pass
    /// under the head of `unit` next.
    pub fn sector_under_head(&self, unit: usize) -> usize {
        self.drives[drive_of(unit)].cursor
    }

    /// How many commands reached their execution phase so far (wrapping): a change means a transfer.
    pub fn executions(&self) -> u32 {
        self.executions
    }

    // ---- Register access (called directly from Motherboard's I/O dispatch) ----

    pub fn read_status(&self) -> u8 {
        if self.timing {
            self.st | self.seeking
        } else {
            self.st
        }
    }

    /// A byte written in the data register. The chip only knows that its register was used, not
    /// which way: a write where it gives a byte counts as the read of it, as a read where it wants
    /// one counts as the write of what the register holds. (Big Cheese 2 sends its invalid commands
    /// and never reads their results: the next command written takes them.)
    pub fn write_data(&mut self, val: u8) {
        if self.st & msr::RQM == 0 {
            // the chip has not taken the last byte: this one replaces it (Big Cheese 2 writes &7F
            // then, 4 us later, the command that lights the drive's LED as long as it wants)
            if self.reg_full {
                self.reg = val;
            }
            return;
        }
        self.reg = val;
        self.data_used();
    }

    /// A read of the data register: [`Self::data_byte`], then [`Self::data_taken`].
    pub fn read_data(&mut self) -> u8 {
        let byte = self.data_byte();
        self.data_taken();
        byte
    }

    /// The byte a read of the data register gets: what the chip puts on the data bus while /RD
    /// is low (the read takes effect when it rises, see [`Self::data_taken`]).
    pub fn data_byte(&self) -> u8 {
        self.reg
    }

    /// A read of the data register ends: the chip goes on to its next byte (see
    /// [`Self::data_byte`]). (Arnold 5's DTEST finds the FDC by a read where a parameter is wanted:
    /// &04, Sense Drive Status, two reads, the first one as the drive number, the second one ST3,
    /// then MSR must be &80.)
    pub fn data_taken(&mut self) {
        // (one while no command is under way does not begin one; in the 4 us between RQM and CB at the end of
        // a command it does)
        if self.st & (msr::RQM | msr::CB) == msr::RQM | msr::CB {
            self.data_used();
        }
    }

    /// The CPU read or wrote the data register while the chip waited for it.
    fn data_used(&mut self) {
        match self.phase {
            Phase::Execution => {
                if self.st & msr::DIO == 0 {
                    if let Some(wanted) = self.exec_data.get_mut(self.exec_pos) {
                        *wanted = self.reg;
                    }
                }
                self.byte_moved();
            }
            Phase::Result => self.result_taken(),
            Phase::Command => self.register_used(),
        }
        self.set_wake();
    }

    /// The CPU used the data register while the chip wanted a byte: a command, a parameter.
    fn register_used(&mut self) {
        if !self.timing {
            self.take_byte();
            return;
        }
        self.reg_full = true;
        self.written_at = self.now_us;
        let between_commands = self.command.is_empty();
        let busy = self.st & msr::CB != 0;
        self.st &= !msr::RQM;
        if !between_commands {
            let seen = self.seen_at(self.now_us, 2);
            let taken = taken_us(self.current_cmd, self.command.len());
            self.at(seen + taken, Step::TakeByte);
        } else if !busy {
            self.command_seen();
        }
        // (else the last command is not quite over: `idle` finds the byte)
    }

    /// The chip takes the byte of its data register.
    fn take_byte(&mut self) {
        self.reg_full = false;
        let byte = self.reg;
        if self.command.is_empty() {
            self.current_cmd = Cmd::from_byte(byte);
            self.command_len = self.current_cmd.command_len();
            self.st |= msr::CB;
        }
        let index = self.command.len();
        self.command.push(byte);
        self.keep_parameter(index, byte);
        if self.command.len() == self.command_len {
            self.dispatch_command();
        } else if self.timing {
            let wanted = match index {
                CMD_CODE => self.seen() + parameter_wanted_us(self.current_cmd),
                CMD_UNIT if self.current_cmd != Cmd::Specify => self.seen() + after_unit_us(self.current_cmd),
                _ => self.now_us,
            };
            self.at(wanted, Step::Status(msr::RQM | msr::CB));
        }
    }

    /// The registers a parameter goes to as it is taken.
    fn keep_parameter(&mut self, index: usize, byte: u8) {
        match (self.current_cmd, index) {
            (_, CMD_CODE) => {}
            (Cmd::Specify, _) => self.specify[index - 1] = byte,
            (_, CMD_UNIT) => {
                if (self.selected ^ byte) & 3 != 0 {
                    self.head_loaded = false;
                }
                self.select(byte);
                self.addressed = byte & 3;
                if self.current_cmd == Cmd::FormatTrack {
                    self.r = byte;
                }
            }
            (Cmd::Seek, _) => {}
            (Cmd::FormatTrack, FMT_N) => self.regs[2] = byte,
            (Cmd::FormatTrack, FMT_SC) => self.regs[3] = byte,
            (Cmd::FormatTrack, _) => {}
            (_, CMD_C) => self.regs[0] = byte,
            (_, CMD_H) => self.regs[1] = byte,
            (_, CMD_R) => self.r = byte,
            (_, CMD_N) => self.regs[2] = byte,
            (_, CMD_EOT) => self.regs[3] = byte,
            _ => {}
        }
    }

    /// The instant the last byte of the command was seen by the chip.
    fn seen(&self) -> u64 {
        self.now_us - taken_us(self.current_cmd, self.command.len() - 1)
    }

    // ---- Phase transitions ----

    /// No command any more: the chip waits for one.
    fn idle(&mut self) {
        self.phase = Phase::Command;
        self.command.clear();
        self.command_len = 1;
        self.st = msr::RQM;
        if self.timing {
            self.looks_from = self.now_us;
            if self.reg_full {
                self.st = 0;
                self.command_seen();
            } else if std::mem::take(&mut self.tick_pending) {
                self.serve_tick();
            }
        }
        self.set_wake();
    }

    /// Note in the logs what the command answers.
    fn log_result(&mut self) {
        let end_us = self.now_us;
        for record in self
            .command_log
            .as_mut()
            .and_then(|log| log.last_mut())
            .into_iter()
            .chain(self.recent.back_mut())
        {
            record.result = self.result.clone();
            record.end_us = end_us;
        }
    }

    /// The result `result` is given from `at_us` on. CB stays set until its last byte is read
    /// (MSR = &D0): software such as AMSDOS reads result bytes "while CB is set".
    fn give_result(&mut self, at_us: u64, result: Vec<u8>) {
        self.result = result;
        self.result_pos = 0;
        if self.timing {
            self.st = msr::CB;
            self.at(at_us, Step::Result);
        } else {
            self.result_byte();
        }
    }

    /// The next byte of the result is there.
    fn result_byte(&mut self) {
        if self.result_pos == 0 {
            self.log_result();
            self.phase = Phase::Result;
            if self.result_is_long() && std::mem::take(&mut self.tick_pending) {
                self.count_head_down();
            }
        }
        self.reg = self.result[self.result_pos];
        self.st = msr::RQM | msr::DIO | msr::CB;
        self.looks_from = self.now_us;
    }

    /// The seven bytes of a data command: the chip minds its clock while it gives them.
    fn result_is_long(&self) -> bool {
        self.result.len() == 7
    }

    fn result_taken(&mut self) {
        self.result_pos += 1;
        let over = self.result_pos >= self.result.len();
        if !self.timing {
            if over {
                self.idle();
            } else {
                self.result_byte();
            }
            return;
        }
        self.st = msr::CB;
        let long = self.result_is_long();
        let seen = self.seen_at(self.now_us, if long { 4 } else { 2 });
        if !over {
            if !long {
                // the ST0 of Sense Interrupt Status
                self.at(seen + SEEK_BIT_FALLS_US, Step::SeekTold(self.result[0] & 3));
            }
            let gap = match self.result_pos {
                1 if long => RESULT_ST0_GAP_US,
                2 => RESULT_ST1_GAP_US,
                _ => RESULT_GAP_US,
            };
            self.at(seen + gap, Step::Result);
            return;
        }
        self.phase = Phase::Command;
        self.command.clear();
        let read = seen + if long { LONG_RESULT_READ_US } else { SHORT_RESULT_READ_US };
        self.at(read, Step::Status(msr::RQM | msr::CB));
        self.at(read + CB_FALLS_US, Step::Idle);
    }

    // ---- Commands ----

    fn dispatch_command(&mut self) {
        match self.recent.back_mut() {
            // the same again: counted, so that a polling loop does not push the rest out
            Some(last) if last.command == self.command => {
                last.repeats += 1;
                last.start_us = self.now_us;
            }
            _ => {
                if self.recent.len() == RECENT_COMMANDS {
                    self.recent.pop_front();
                }
                self.recent.push_back(CommandRecord {
                    repeats: 0,
                    command: self.command.clone(),
                    result: Vec::new(),
                    start_us: self.now_us,
                    end_us: 0,
                });
            }
        }
        if let Some(log) = &mut self.command_log {
            log.push(CommandRecord {
                repeats: 0,
                command: self.command.clone(),
                result: Vec::new(),
                start_us: self.now_us,
                end_us: 0,
            });
        }

        match self.current_cmd {
            Cmd::Recalibrate | Cmd::Seek => self.do_seek_like(),
            Cmd::SenseInterruptStatus => self.do_sense_interrupt_status(),
            Cmd::Specify => {
                if self.timing {
                    self.command.clear();
                    self.st = msr::RQM | msr::CB;
                    self.at(self.now_us + CB_FALLS_US, Step::Idle);
                } else {
                    self.idle();
                }
            }
            Cmd::SenseDriveStatus => self.do_sense_drive_status(),
            Cmd::Invalid => self.do_invalid(),
            _ => self.start_execution(),
        }
    }

    /// (Also what a 765A answers to the 765B's Version command.) The chip counts the command's
    /// number down before it polls the drives again: a burst of &10 keeps the last one selected, its LED
    /// lit.
    fn do_invalid(&mut self) {
        self.head_count = self.command[CMD_CODE] & 0x1f;
        self.head_loaded = false;
        self.give_result(self.seen_or_now() + INVALID_US, vec![st0::IC_INVALID]);
    }

    /// [`Self::seen`], or now without drive timing.
    fn seen_or_now(&self) -> u64 {
        if self.timing {
            self.seen()
        } else {
            self.now_us
        }
    }

    // ---- Decoding the command's HD/US byte and flags ----

    fn unit(&self) -> usize {
        usize::from(self.command[CMD_UNIT] & 0x03)
    }

    fn head(&self) -> u8 {
        (self.command[CMD_UNIT] >> 2) & 1
    }

    fn mfm(&self) -> bool {
        self.command[CMD_CODE] & 0x40 != 0
    }

    // ---- The drives' lines ----

    /// READY of the drive `drive` (ST3's RY, and the NR of ST0). A 3" drive's rises as its spindle
    /// reaches its speed; a 3.5" one's is wired up for ever, and the line is common to both
    /// drives.
    fn ready_line(&self, drive: usize) -> bool {
        let turns = self.motor && self.has_medium(drive);
        if !self.timing {
            return turns;
        }
        if self.drives.iter().any(|d| d.kind == DriveKind::ThreeAndHalfInch) {
            return true;
        }
        turns
            && (self.drives[drive].kind == DriveKind::Gotek
                || self.now_us >= self.ready_at.max(self.drives[drive].seen_from))
    }

    /// From when the disc under the head of `drive` can be read: it turns at its speed a little
    /// after the READY line. A command given in between looks for an ID until then (the FDC, which
    /// only knows the line, does not refuse it: FutureOS asks for one as soon as the drive says it
    /// is ready). None while the disc does not turn.
    fn readable_from(&self, drive: usize) -> Option<u64> {
        let turns = self.motor && self.has_medium(drive);
        turns.then(|| match self.drives[drive].kind {
            DriveKind::ThreeInch => self.read_ready_at.max(self.drives[drive].seen_from),
            DriveKind::ThreeAndHalfInch => self.motor_on_at.max(self.drives[drive].seen_from),
            DriveKind::Gotek => self.motor_on_at,
        })
    }

    /// The motor or a disc changed: a search that nothing could end goes on.
    fn drive_answers(&mut self) {
        if self.stalled && self.readable_from(drive_of(self.xfer.unit)).is_some() {
            self.stalled = false;
            self.at(self.now_us, Step::Execute);
        }
        self.set_wake();
    }
}

/// The board drives the chip through its pins. Each tick, in the order the board used to call
/// it in (which the chip's timing depends on):
/// - a read of the data register ends (/RD or /CS rises): the chip goes on to its next byte;
/// - CLK rises: a microsecond passes;
/// - the motor line moves: the motor starts or stops;
/// - a write begins (/WR falls with /CS low): the data register takes the byte, if A0 is high
///   (the status register is read-only);
/// - a read begins (/CS and /RD low): the chip puts the register's byte on D0-D7 and holds it
///   until the read ends (a byte that would change during the read is not seen: the chip's
///   output latch).
impl Chip for Fdc {
    type PinType = FdcPin;

    #[inline(always)]
    fn driven_pins(&self) -> u64 {
        if self.driving {
            0xff
        } else {
            0
        }
    }

    #[inline(always)]
    fn must_execute_tick(&self) -> bool {
        self.any_pin_changed()
    }

    fn execute_tick(&mut self) {
        const READ: u64 = FdcPin::Neg_CS as u64 | FdcPin::Neg_RD as u64;
        const WRITE: u64 = FdcPin::Neg_CS as u64 | FdcPin::Neg_WR as u64;
        const A0: u64 = FdcPin::A0 as u64;
        let PinsBuffer(before, now) = self.pins;
        let reading = now & READ == 0;
        if self.driving && !reading && std::mem::take(&mut self.giving) {
            self.data_taken();
        }
        if self.is_activated() {
            self.advance(1);
        }
        let motor = now & FdcPin::MOTOR as u64 != 0;
        if motor != (before & FdcPin::MOTOR as u64 != 0) {
            self.set_motor(motor);
        }
        if before & WRITE != 0 && now & WRITE == 0 && now & A0 != 0 {
            self.write_data(now as u8);
        }
        if reading && !self.driving {
            let byte = if now & A0 != 0 {
                self.giving = self.st & msr::RQM != 0;
                self.data_byte()
            } else {
                self.read_status()
            };
            self.set_byte_on_pins(FdcPin::D0, byte);
        }
        self.driving = reading;
        self.save_pins_state();
    }

    #[inline(always)]
    fn pins_buffer_mut(&mut self) -> &mut PinsBuffer {
        &mut self.pins
    }

    #[inline(always)]
    fn pins_buffer(&self) -> &PinsBuffer {
        &self.pins
    }

    fn reset(&mut self) {
        self.reset_line();
    }
}

impl Activable for Fdc {
    fn clock_pin() -> FdcPin {
        FdcPin::CLK
    }
}

#[cfg(test)]
mod pin_test {
    use super::*;

    /// A read (`write` None) or a write of a register (A0: the data register) through the
    /// chip's pins, the chip selected then deselected: the byte on its data pins meanwhile.
    fn access(fdc: &mut Fdc, a0: bool, write: Option<u8>) -> u8 {
        let read = write.is_none();
        bemu_base::set_pins!(fdc, FdcPin; A0 => a0, Neg_CS => false, Neg_RD => !read, Neg_WR => read);
        if let Some(byte) = write {
            fdc.set_byte_on_pins(FdcPin::D0, byte);
        }
        fdc.tick();
        let byte = fdc.byte_on_pins(FdcPin::D0);
        assert_eq!(fdc.drives(FdcPin::D0), read);
        bemu_base::set_pins!(fdc, FdcPin; Neg_CS => true, Neg_RD => true, Neg_WR => true);
        fdc.tick();
        assert!(!fdc.drives(FdcPin::D0), "the bus let go");
        byte
    }

    #[test]
    fn the_cpu_talks_to_the_fdc_through_its_pins() {
        let mut fdc = Fdc::default();
        assert_eq!(access(&mut fdc, false, None), 0x80, "MSR: ready for a command");
        // Sense Drive Status of drive 0: &04 and its drive, then ST3 to read
        access(&mut fdc, true, Some(0x04));
        access(&mut fdc, true, Some(0x00));
        assert_eq!(access(&mut fdc, false, None) & 0xd0, 0xd0, "a result to read");
        // a read of the status register takes nothing: ST3 is still there
        assert_eq!(access(&mut fdc, false, None) & 0xd0, 0xd0);
        assert_eq!(access(&mut fdc, true, None) & 3, 0, "ST3 of drive 0");
        assert_eq!(access(&mut fdc, false, None), 0x80, "the result read: a command again");
    }

    #[test]
    fn the_motor_line_starts_and_stops_the_motor() {
        let mut fdc = Fdc::default();
        fdc.set_pin(FdcPin::MOTOR, true);
        fdc.tick();
        assert!(fdc.motor());
        fdc.set_pin(FdcPin::MOTOR, false);
        fdc.tick();
        assert!(!fdc.motor());
    }
}
