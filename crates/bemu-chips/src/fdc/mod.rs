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
//! Semantics follow the NEC uPD765A/B datasheet (`doc/fdc.upd765ab.pdf`):
//! all 15 commands, the full sector ID comparison (C/H/R/N, with the
//! wrong/bad cylinder flags), the ST0-ST3 bit meanings, MT/SK, the
//! ready-change interrupt, and the recorded error/deleted-mark flags of a
//! sector being honoured.
//!
//! Unlike a real drive, seeks and rotational latency are instantaneous:
//! drivers only depend on the eventual status/result bytes being right, and
//! modelling gap/index timing would only matter for copy-protection schemes
//! that measure it. What *is* modelled of the rotation is which sector is
//! under the head (a cursor that advances as sectors pass), so Read ID walks
//! the track like the real chip does.

use std::collections::BTreeMap;

use bemu_base::chip::{Activable, Chip, PinsBuffer};
use bemu_base::shortcut::Shortcuts;

use crate::drive_port::{DriveDevice, LAST_CYLINDER};
use bemu_media::disc_image::{flag, size_from_code, DiscImage, Sector, Track};
use cpclib_disc::AnyDisc;

mod drive;
mod format;
mod seek;
mod timing;
mod transfer;

pub use drive::{DriveKind, FdcDrive};
use drive::Drive;
pub use seek::HeadMove;
use timing::*;
use transfer::Transfer;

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
    pub const NR: u8 = 1 << 3; // Not Ready
    pub const HD: u8 = 1 << 2; // Head address
}

/// ST1 (datasheet Table 3).
mod st1 {
    pub const EN: u8 = 1 << 7; // End of cylinder (no TC on a CPC: every command ends on EOT)
    pub const DE: u8 = 1 << 5; // Data Error (CRC)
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
    pub const RY: u8 = 1 << 5; // Ready
    pub const T0: u8 = 1 << 4; // Track 0
    pub const TS: u8 = 1 << 3; // Two-sided
}

/// Number of unit-select values the chip can address (US1-US0).
const NB_UNITS: usize = 4;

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
    fn from_byte(byte: u8) -> Self {
        match byte & 0x1f {
            0x02 => Cmd::ReadTrack,
            0x03 => Cmd::Specify,
            0x04 => Cmd::SenseDriveStatus,
            0x05 => Cmd::WriteData,
            0x06 => Cmd::ReadData,
            0x07 => Cmd::Recalibrate,
            0x08 => Cmd::SenseInterruptStatus,
            0x09 => Cmd::WriteDeletedData,
            0x0a => Cmd::ReadId,
            0x0c => Cmd::ReadDeletedData,
            0x0d => Cmd::FormatTrack,
            0x0f => Cmd::Seek,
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
    drives: [Drive; NB_UNITS],
    /// A drive with a processor of its own in place of A or B (a Gotek): the host's, not the
    /// chips' state.
    #[serde(skip)]
    devices: [Option<Box<dyn DriveDevice>>; 2],

    /// Main status register.
    st: u8,
    st0: u8,
    st1: u8,
    st2: u8,

    /// Pending interrupt (its ST0) per unit: a finished seek/recalibrate or
    /// a ready-line change. Sense Interrupt Status reports and clears one.
    /// (The CPC does not wire /INT, but the chip still keeps them.)
    pending_interrupt: [Option<u8>; NB_UNITS],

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
    /// RQM only rises from this instant on.
    rqm_at: u64,
    /// READ ID looks for an ID (MSR &70) from the first instant until the second.
    id_search: (u64, u64),
    /// Where the head is on the track, as an instant: the next sector to search starts here.
    t_cursor: u64,
    /// The instant the first data byte of the sector being transferred passes under the head.
    data_t0: u64,
    /// Step time of the head (set by Specify).
    step_us: u64,
    /// Seeks in progress: (done at, unit, track reached, ST0 at the end).
    seeks: Vec<(u64, usize, u8, u8)>,
    /// MSR bits D0B-D3B: drives that are stepping.
    seeking: u8,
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
            pending_interrupt: [None; NB_UNITS],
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
            rqm_at: 0,
            id_search: (0, 0),
            t_cursor: 0,
            data_t0: 0,
            step_us: 12_000,
            seeks: Vec::new(),
            seeking: 0,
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
        self.pending_interrupt = [None; NB_UNITS];
        self.command.clear();
        self.command_len = 1;
        self.current_cmd = Cmd::Invalid;
        self.result.clear();
        self.result_pos = 0;
        self.exec_data.clear();
        self.exec_pos = 0;
        self.seeks.clear();
        self.seeking = 0;
        self.rqm_at = 0;
        for drive in &mut self.drives {
            drive.track = 0;
            drive.cursor = 0;
        }
        self.tell_devices_their_cylinder();
        self.go_to_command_phase();
    }

    /// The CPC's RESET line: the controller starts again (no command, motor off, no interrupt
    /// pending), but the heads stay where they are: only a recalibrate moves them.
    pub fn reset_line(&mut self) {
        let heads: Vec<(u8, usize)> = self.drives.iter().map(|d| (d.track, d.cursor)).collect();
        self.reset();
        // ready for a command at once, as at power on (no gap after a previous phase)
        self.rqm_at = 0;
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
        self.set_motor(motor);
        self.ready_at = self.now_us;
        self.read_ready_at = self.now_us;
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
        self.timing = on;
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

    /// Let `us` microseconds pass.
    pub fn advance(&mut self, us: u64) {
        if !self.timing {
            return;
        }
        self.now_us += us;
        // seeks that are over
        let now = self.now_us;
        let mut i = 0;
        while i < self.seeks.len() {
            if self.seeks[i].0 <= now {
                let (_, unit, track, st0) = self.seeks.remove(i);
                self.drives[unit].track = track;
                self.drives[unit].cursor = 0;
                self.pending_interrupt[unit] = Some(st0);
                self.tell_device(unit, |device| device.head_moved(track));
                // (D0B-D3B stay set after the seek: only SENSE INTERRUPT STATUS clears them, as on the user's real 6128, SEEKJIT2: no change of D0B in 0.7 s)
            } else {
                i += 1;
            }
        }
        // a byte of a read that nobody took before the next one came is lost
        if self.phase == Phase::Execution
            && self.st & msr::RQM != 0
            && !matches!(self.current_cmd, Cmd::FormatTrack)
            && now >= self.rqm_at + BYTE_US
        {
            self.st1 |= 0x10; // OR: overrun
            self.st0 |= st0::IC_ABNORMAL;
            self.finish_transfer();
        }
    }

    pub fn set_motor(&mut self, on: bool) {
        if on && !self.motor {
            self.motor_on_at = self.now_us;
            self.ready_at = self.now_us + self.spin_up_us();
            self.read_ready_at = self.ready_at
                + if self.timing {
                    self.drives[self.selected_drive()].kind.read_ready_delay_us()
                } else {
                    0
                };
        } else if !on && self.motor {
            self.motor_off_at = Some(self.now_us);
        }
        self.motor = on;
    }

    /// How long the selected drive takes to be READY after its motor is switched on.
    fn spin_up_us(&self) -> u64 {
        if !self.timing {
            return 0;
        }
        let off_s = self.motor_off_at.map(|t| self.now_us.saturating_sub(t) as f64 / 1e6);
        self.drives[self.selected_drive()].kind.spin_up_us(off_s)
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

    /// The drive the last command addressed (0 = A, 1 = B): the one whose LED the motor lights.
    pub fn selected_drive(&self) -> usize {
        // no command yet: drive A
        self.command
            .get(CMD_UNIT)
            .map_or(0, |unit| usize::from(unit & 1))
    }

    /// The cylinder the head of `unit` (0-3) is over.
    pub fn track(&self, unit: usize) -> u8 {
        self.drives[unit % NB_UNITS].track
    }

    pub fn motor(&self) -> bool {
        self.motor
    }

    /// The index, in the list of sectors of the track under its head, of the sector that will pass
    /// under the head of `unit` next.
    pub fn sector_under_head(&self, unit: usize) -> usize {
        self.drives[unit % NB_UNITS].cursor
    }

    /// How many commands reached their execution phase so far (wrapping): a change means a transfer.
    pub fn executions(&self) -> u32 {
        self.executions
    }

    // ---- Register access (called directly from Motherboard's I/O dispatch) ----

    pub fn read_status(&self) -> u8 {
        if self.timing {
            let mut st = self.st | self.seeking;
            if self.now_us < self.rqm_at {
                st &= !msr::RQM;
                if self.phase == Phase::Result && self.current_cmd == Cmd::ReadId {
                    let (from, until) = self.id_search;
                    st &= !msr::DIO;
                    if (from..until).contains(&self.now_us) {
                        st |= msr::EXM | msr::DIO;
                    }
                }
            }
            st
        } else {
            self.st
        }
    }

    /// RQM is up (always, without drive timing).
    fn rqm_now(&self) -> bool {
        !self.timing || self.now_us >= self.rqm_at
    }

    pub fn write_data(&mut self, val: u8) {
        if self.st & msr::RQM == 0 || self.st & msr::DIO != 0 || !self.rqm_now() {
            // Not our turn to accept a byte from the CPU.
            return;
        }

        match self.phase {
            Phase::Command => self.write_command_byte(val),
            Phase::Execution => {
                if self.current_cmd.is_from_cpu() {
                    if let Some(slot) = self.exec_data.get_mut(self.exec_pos) {
                        *slot = val;
                    }
                    self.exec_pos += 1;
                    self.st &= !msr::RQM;
                    self.advance_execution();
                }
            }
            Phase::Result => {
                // The CPU has nothing to write during the result phase.
            }
        }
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
        if !self.rqm_now() {
            return 0xff;
        }
        match self.phase {
            Phase::Execution if self.st & msr::RQM != 0 && !self.current_cmd.is_from_cpu() => {
                self.exec_data.get(self.exec_pos).copied().unwrap_or(0xe5)
            }
            Phase::Execution => 0xff,
            Phase::Result => self.result.get(self.result_pos).copied().unwrap_or(0xff),
            Phase::Command if !self.command.is_empty() && self.st & msr::RQM != 0 => {
                *self.command.last().unwrap()
            }
            Phase::Command => 0xff,
        }
    }

    /// A read of the data register ends: the chip goes on to its next byte (see
    /// [`Self::data_byte`]).
    pub fn data_taken(&mut self) {
        if !self.rqm_now() {
            return;
        }
        match self.phase {
            Phase::Execution => {
                if self.st & msr::RQM != 0 && !self.current_cmd.is_from_cpu() {
                    self.exec_pos += 1;
                    self.st &= !msr::RQM;
                    self.advance_execution();
                }
            }
            Phase::Result => {
                self.result_pos += 1;
                self.rqm_at = self.now_us + PHASE_GAP_US;
                if self.result_pos >= self.result.len() {
                    self.go_to_command_phase();
                }
            }
            // A read while the FDC waits for a parameter byte is a transfer too: it takes the
            // byte its data register holds (the last one written) and the command goes on.
            // Arnold 5's DTEST finds the FDC that way: &04 (Sense Drive Status), two reads,
            // the first one as the drive number, the second one ST3, then MSR must be &80.
            Phase::Command if !self.command.is_empty() && self.st & msr::RQM != 0 => {
                let byte = *self.command.last().unwrap();
                self.write_command_byte(byte);
            }
            Phase::Command => {}
        }
    }

    // ---- Phase transitions ----

    fn go_to_command_phase(&mut self) {
        self.phase = Phase::Command;
        self.command.clear();
        self.command_len = 1;
        self.st = msr::RQM;
        if self.timing {
            self.rqm_at = self.now_us + PHASE_GAP_US;
        }
    }

    fn go_to_execution_phase(&mut self) {
        self.executions = self.executions.wrapping_add(1);
        self.phase = Phase::Execution;
        self.exec_pos = 0;
        self.st = msr::RQM | msr::EXM | msr::CB;
        if !self.current_cmd.is_from_cpu() {
            self.st |= msr::DIO;
        }
        if self.timing {
            self.rqm_at = self.next_byte_at();
        }
    }

    /// The instant the byte `exec_pos` of the transfer passes (read) or is wanted (write).
    fn next_byte_at(&self) -> u64 {
        let pos = self.exec_pos as u64;
        match self.current_cmd {
            Cmd::FormatTrack => {
                let size = size_from_code(self.command[FMT_N]) as u64;
                let slot =
                    (22 + 22 + 12 + 4 + size + 2 + u64::from(self.command[FMT_GPL])) * BYTE_US;
                self.data_t0 + (pos / 4) * slot + (pos % 4) * BYTE_US
            }
            cmd if cmd.is_from_cpu() => self.data_t0 + pos * BYTE_US,
            _ => self.data_t0 + pos * BYTE_US,
        }
    }

    /// CB stays set for the whole result phase (MSR = &D0): software such as
    /// AMSDOS reads result bytes "while CB is set", so clearing it early made
    /// it stop after the first byte and desynchronise the FDC.
    /// `go_to_command_phase` clears it once the last byte has been read.
    fn go_to_result_phase(&mut self) {
        let end_us = self.t_cursor.max(self.now_us);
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
        self.phase = Phase::Result;
        self.result_pos = 0;
        self.st = msr::RQM | msr::DIO | msr::CB;
        if self.timing {
            self.rqm_at = self.t_cursor.max(self.now_us);
            if self.current_cmd == Cmd::SenseInterruptStatus {
                self.rqm_at = self.rqm_at.max(self.now_us + SENSE_INTERRUPT_US);
            }
        }
    }

    // ---- Command phase ----

    fn write_command_byte(&mut self, val: u8) {
        if self.command.is_empty() {
            self.current_cmd = Cmd::from_byte(val);
            self.command_len = self.current_cmd.command_len();
            self.st |= msr::CB;
        }
        self.command.push(val);
        self.rqm_at = self.now_us + PHASE_GAP_US;

        if self.command.len() == self.command_len {
            self.dispatch_command();
        }
    }

    fn dispatch_command(&mut self) {
        self.t_cursor = self.now_us;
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
            Cmd::ReadData
            | Cmd::ReadDeletedData
            | Cmd::WriteData
            | Cmd::WriteDeletedData
            | Cmd::ReadTrack
            | Cmd::ScanEqual
            | Cmd::ScanLowOrEqual
            | Cmd::ScanHighOrEqual => self.start_transfer(),
            Cmd::FormatTrack => self.start_format(),
            Cmd::ReadId => self.do_read_id(),
            Cmd::Recalibrate => self.do_seek_like(0),
            Cmd::Seek => self.do_seek_like(self.command[CMD_C]),
            Cmd::SenseInterruptStatus => self.do_sense_interrupt_status(),
            Cmd::Specify => {
                self.step_us = (16 - u64::from(self.command[1] >> 4)) * 2_000;
                self.go_to_command_phase()
            }
            Cmd::SenseDriveStatus => self.do_sense_drive_status(),
            Cmd::Invalid => self.do_invalid(),
        }
    }

    fn do_invalid(&mut self) {
        // Also what a 765A answers to the (765B) Version command.
        self.result = vec![st0::IC_INVALID];
        self.go_to_result_phase();
    }

    // ---- Decoding the command's HD/US byte and flags ----

    fn unit(&self) -> usize {
        usize::from(self.command[CMD_UNIT] & 0x03)
    }

    fn head(&self) -> u8 {
        (self.command[CMD_UNIT] >> 2) & 1
    }

    fn mt(&self) -> bool {
        self.command[CMD_CODE] & 0x80 != 0
    }

    fn mfm(&self) -> bool {
        self.command[CMD_CODE] & 0x40 != 0
    }

    fn sk(&self) -> bool {
        self.command[CMD_CODE] & 0x20 != 0
    }

    /// The unit and head bits every ST0 carries.
    fn st0_unit_head(&self) -> u8 {
        self.unit() as u8 | if self.head() != 0 { st0::HD } else { 0 }
    }

    /// The disc turns at its speed from `read_ready_at`, a little after the READY line: a command
    /// given in between looks for an ID until then (the FDC, which only knows the line, does not
    /// refuse it: FutureOS asks for one as soon as the drive says it is ready).
    fn wait_for_speed(&mut self, unit: usize) {
        if self.timing && self.ready_line(unit) {
            self.t_cursor = self.t_cursor.max(self.read_ready_at);
        }
    }

    /// The drive's READY line (ST3's RY, and the NR of ST0): up as the spindle reaches its speed.
    fn ready_line(&self, unit: usize) -> bool {
        self.motor
            && self.has_medium(unit)
            && (!self.timing || self.now_us >= self.ready_at)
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
                self.giving = self.rqm_now();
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
