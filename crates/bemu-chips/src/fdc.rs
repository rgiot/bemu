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

/// Timing of a real drive (the 765 runs at 4 MHz, MFM at 250 kbit/s on a 300 rpm disc).
const BYTE_US: u64 = 32;
const TRACK_BYTES: u64 = 6250;
/// Pause between two bytes of the command and result phases (RQM drops for about 12 us).
const PHASE_GAP_US: u64 = 12;
/// Head settling after the last step of a seek.
const SETTLE_US: u64 = 15_000;

/// How long a real 765 takes to execute SENSE INTERRUPT STATUS before its first result byte is
/// ready: the user's 6128 polls it in 164.9 us a turn (SEEKJIT3), where the program's own delays
/// and an instant answer make 123.9 us; a 71 us answer gives 165.2 (the value of SEEKJIT3 during a seek).
const SENSE_INTERRUPT_US: u64 = 71;
/// READ ID on a real 765 (NEC D765A, Zilog): the MSR reads &10 (CB) for a while once the
/// command is complete, &70 (CB, EXM, DIO) while it looks for an ID, &10 again for a sample or
/// two, then &D0 with the result. Open Tower Defense samples the MSR every 11 us during nine
/// READ IDs and takes a chip that skips these phases for an emulator.
const READ_ID_SETUP_US: u64 = 200;
/// From the end of the ID field to RQM of the result (MSR &10 meanwhile).
const READ_ID_END_US: u64 = 16;
/// Bytes between the index hole and the first sector's sync (gap 4a, sync, IAM, gap 1).
const TRACK_HEAD_BYTES: u64 = 146;

/// Where each sector of a track lies, in microseconds after the index hole.
struct Layout {
    /// First byte of the ID field (after its sync and address mark), and the byte after its CRC.
    id_start: Vec<u64>,
    id_end: Vec<u64>,
    /// First data byte.
    data_start: Vec<u64>,
    /// Length of a revolution.
    period: u64,
}

impl Layout {
    fn of(track: &Track) -> Self {
        let mut pos = TRACK_HEAD_BYTES;
        let (mut id_start, mut id_end, mut data_start) = (vec![], vec![], vec![]);
        for sector in &track.sectors {
            id_start.push((pos + 12 + 4) * BYTE_US);
            id_end.push((pos + 12 + 4 + 4 + 2) * BYTE_US);
            data_start.push((pos + 22 + 22 + 12 + 4) * BYTE_US);
            let len = size_from_code(sector.n).max(1) as u64;
            pos += 22 + 22 + 12 + 4 + len + 2 + u64::from(track.gap3);
        }
        Self {
            id_start,
            id_end,
            data_start,
            period: pos.max(TRACK_BYTES) * BYTE_US,
        }
    }
}

/// The first instant at or after `from` that falls `offset` microseconds after an index hole.
fn occurrence(from: u64, offset: u64, period: u64) -> u64 {
    let phase = from % period;
    from + (offset + period - phase) % period
}

/// Number of unit-select values the chip can address (US1-US0).
const NB_UNITS: usize = 4;

/// The kind of drive a unit is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum DriveKind {
    /// A CPC 3" drive (the 664/6128's, the DDI-1's FD-1): one head, about 42 tracks. The FDC's
    /// side select does not reach a head: which side of the disc is read is the side the user
    /// put up (see [`Fdc::flip_disc`]).
    #[default]
    ThreeInch,
    /// A double-sided 3.5" drive: two heads, the FDC's side select chooses one, 80 tracks and more.
    ThreeAndHalfInch,
    /// A Gotek (a USB floppy emulator in place of a drive): double sided like a 3.5" drive, 84
    /// tracks, and no mechanics: its head steps and settles at once.
    Gotek,
}

/// A 3" drive steps slower during its first seconds of running (about fifteen turns of the disc; SEEKJIT4 still sees it cold after 2 s).
const COLD_DRIVE_US: u64 = 3_000_000;

impl DriveKind {
    /// The last cylinder the head can reach.
    pub(crate) fn max_track(self) -> u8 {
        match self {
            DriveKind::ThreeInch => 42,
            DriveKind::ThreeAndHalfInch => 82,
            DriveKind::Gotek => 84,
        }
    }

    /// The drive has two heads: the FDC selects the side (and ST3 reports TS).
    pub fn is_double_sided(self) -> bool {
        self != DriveKind::ThreeInch
    }

    /// The disc can be taken out and put back the other side up (a 3" drive has one head).
    pub(crate) fn can_flip(self) -> bool {
        self == DriveKind::ThreeInch
    }

    /// The side of the image the FDC's head `head` reads: on a 3" drive the side put up (`flipped`),
    /// whatever the FDC asks; on a drive with two heads the one selected.
    pub fn surface(self, flipped: bool, head: u8) -> u8 {
        match self {
            DriveKind::ThreeInch => u8::from(flipped),
            DriveKind::ThreeAndHalfInch | DriveKind::Gotek => head,
        }
    }

    /// One turn of the disc, in microseconds. The user's real 6128 turns its 3" disc in 204.7 ms,
    /// not 200: 200 turns took 2050 frames of 19.968 ms (ROTATION). The data rate is the chip's, so
    /// the track just has a longer gap.
    pub(crate) fn turn_us(self) -> u64 {
        match self {
            DriveKind::ThreeInch => TRACK_BYTES * BYTE_US * 10_233 / 10_000,
            DriveKind::ThreeAndHalfInch | DriveKind::Gotek => TRACK_BYTES * BYTE_US,
        }
    }

    /// How long the drive takes to be READY after its motor is switched on, in microseconds, when
    /// the motor was off for `off_s` seconds (None: not since the machine started). On the user's
    /// real 6128 and its 3" drive (READYTST, SPINDOWN, SPINDWN2, frames of 19.968 ms): 12 to 13
    /// frames when the motor was off for less than 0.14 s, about 22.5 when it was off for 0.24 to 3 s
    /// (the spindle still turns), 28 from a stop (6 s or more, and from power on); in between, a
    /// straight line. The other kinds are ready at once.
    pub(crate) fn spin_up_us(self, off_s: Option<f64>) -> u64 {
        if self != DriveKind::ThreeInch {
            return 0;
        }
        const FRAME_US: f64 = 19_968.0;
        let frames = match off_s {
            None => 28.0,
            Some(s) if s >= 6.0 => 28.0,
            Some(s) if s >= 3.0 => 22.5 + (s - 3.0) / 3.0 * 5.5,
            Some(s) if s >= 0.24 => 22.5,
            Some(s) if s >= 0.14 => 12.7 + (s - 0.14) / 0.10 * 9.8,
            Some(_) => 12.7,
        };
        (frames * FRAME_US) as u64
    }

    /// How long after its READY line the drive reads IDs and sectors: the first READ ID that works
    /// comes 31 frames after the motor on the real 6128, 3.5 frames after READY (READYTST).
    pub(crate) fn read_ready_delay_us(self) -> u64 {
        match self {
            DriveKind::ThreeInch => 70_000,
            DriveKind::ThreeAndHalfInch | DriveKind::Gotek => 0,
        }
    }

    /// How long a seek of `steps` tracks takes, the FDC stepping every `step_us`: a real
    /// drive's head moves then settles, a Gotek's has nothing to move.
    pub fn seek_us(self, steps: u64, step_us: u64, motor_on_us: u64) -> u64 {
        match self {
            DriveKind::Gotek => 1,
            // the user's real 3" drive (SEEKJIT4): the time is the steps and nothing more, a seek of
            // 2 tracks takes twice one of 1, no 15 ms of head settling
            // (86 SEEKJIT4 loops a track on the real drive, 80 when a step takes the 12 ms
            // SPECIFY asks: 43/40 of it; a seek of 2 tracks or more costs about 12 loops more, 1.8 ms)
            // the head steps slower while the drive is cold, just after its motor started: later it
            // steps at the pace SPECIFY asks (HBL's loader gives a seek of 33 tracks 425 ms on a real
            // 6128, the 12.9 ms a step of the cold drive would take 427 ms)
            DriveKind::ThreeInch if steps > 0 => {
                let step_us = if motor_on_us < COLD_DRIVE_US {
                    step_us * 43 / 40
                } else {
                    step_us
                };
                steps * step_us + if steps >= 2 { 1_800 } else { 0 }
            }
            _ if steps > 0 => steps * step_us + SETTLE_US,
            _ => 1_000,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            DriveKind::ThreeInch => "3\"",
            DriveKind::ThreeAndHalfInch => "3.5\"",
            DriveKind::Gotek => "Gotek",
        }
    }
}

impl std::str::FromStr for DriveKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        if s.eq_ignore_ascii_case("gotek") {
            return Ok(DriveKind::Gotek);
        }
        match s.trim_end_matches(['"', 'i', 'n']) {
            "3" => Ok(DriveKind::ThreeInch),
            "3.5" => Ok(DriveKind::ThreeAndHalfInch),
            _ => Err(format!(
                "{s}: a drive is 3 (3 inch), 3.5 (3.5 inch) or gotek"
            )),
        }
    }
}

/// Which drive unit a CSL `disk_insert`/an FDC command targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum FdcDrive {
    #[default]
    A,
    B,
}

impl FdcDrive {
    fn index(self) -> usize {
        match self {
            FdcDrive::A => 0,
            FdcDrive::B => 1,
        }
    }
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

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Drive {
    kind: DriveKind,
    /// A 3" drive reads side B of the disc (the disc was flipped): its second side in the image.
    flipped: bool,
    /// The FDC wrote to the disc since it was inserted (or saved).
    modified: bool,
    /// The disc is not part of the chips' state: it is kept with the media (see
    /// `Fdc::restore_state`).
    #[serde(skip)]
    disc: Option<DiscImage>,
    /// Cylinder the head is over (PCN).
    track: u8,
    /// Index, in the track's sector list, of the sector that will pass
    /// under the head next.
    cursor: usize,
    /// How often each sector was read, to alternate the copies of a weak
    /// sector: (head, track, index in the track).
    reads: BTreeMap<(u8, u8, usize), usize>,
}

/// The data-transfer command in progress: where it is and what it searches.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Transfer {
    unit: usize,
    /// Physical side being accessed.
    head: u8,
    /// ID searched for; also what the result phase reports.
    c: u8,
    h: u8,
    r: u8,
    n: u8,
    eot: u8,
    /// DTL (data length, used when N = 0) or STP (scan step).
    dtl: u8,
    mt: bool,
    sk: bool,
    /// Index of the sector currently being transferred.
    sector: usize,
    /// The command ends after the sector being transferred (error, deleted
    /// mark met...).
    stop_after_sector: bool,
    /// Scan: whether a sector satisfied the condition.
    scan_satisfied: bool,
    /// Read Track: the sector indexes still to read (last one first).
    track_queue: Vec<usize>,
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

/// A head going from a track to another (see [`Fdc::take_head_moves`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadMove {
    /// When it starts (see [`Fdc::time_us`]).
    pub at_us: u64,
    pub steps: u8,
    /// To a higher track.
    pub inwards: bool,
    /// The time of a step.
    pub step_us: u64,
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

    /// Put a `cpclib-disc` disc in a drive (an empty drive - `None` -
    /// ejects it). Fails when the disc cannot be represented.
    pub fn insert_disk(&mut self, drive: FdcDrive, disk: Option<AnyDisc>) -> Result<(), String> {
        let image = disk.as_ref().map(DiscImage::try_from).transpose()?;
        self.insert_image(drive, image);
        Ok(())
    }

    /// Put a disc image in a drive (`None` ejects). Inserting or ejecting
    /// changes the drive's ready line, which the chip reports as an
    /// interrupt to the next Sense Interrupt Status.
    pub fn insert_image(&mut self, drive: FdcDrive, image: Option<DiscImage>) {
        let unit = drive.index();
        self.store_device_disc(drive);
        if let Some(device) = &mut self.devices[unit] {
            device.disc_replaced();
        }
        self.disc_swaps += 1;
        self.drives[unit].disc = image;
        self.drives[unit].flipped = false;
        self.drives[unit].modified = false;
        // the head stays where it was: a person changing the disc does not move it
        self.drives[unit].cursor = 0;
        self.drives[unit].reads.clear();
        self.pending_interrupt[unit] = Some(st0::IC_READY_CHANGED | unit as u8);
    }

    /// The discs of the two drives change places, each modified as it was.
    pub fn swap_discs(&mut self) {
        let [a, b] = [FdcDrive::A, FdcDrive::B].map(|drive| {
            let drive = &mut self.drives[drive.index()];
            (drive.disc.take(), drive.modified)
        });
        for (drive, (disc, modified)) in [(FdcDrive::A, b), (FdcDrive::B, a)] {
            self.insert_image(drive, disc);
            self.drives[drive.index()].modified = modified;
        }
    }

    /// Make a drive a 3" or a 3.5" one.
    /// (A Gotek with a key there is taken out for another kind.)
    pub fn set_drive_kind(&mut self, drive: FdcDrive, kind: DriveKind) {
        if kind != DriveKind::Gotek {
            self.unplug_device(drive);
        }
        self.config_changes += 1;
        let unit = &mut self.drives[drive.index()];
        unit.kind = kind;
        unit.track = unit.track.min(kind.max_track());
    }

    /// Put `device` in place of `drive`, a Gotek from now on; what it shows takes the disc's place.
    pub fn plug_device(&mut self, drive: FdcDrive, device: Box<dyn DriveDevice>) {
        self.unplug_device(drive);
        self.set_drive_kind(drive, DriveKind::Gotek);
        // (the disc there, written maybe, is not the device's to keep)
        self.insert_image(drive, None);
        let unit = drive.index();
        self.devices[unit] = Some(device);
        let track = self.drives[unit].track;
        self.tell_device(unit, |device| device.head_moved(track));
    }

    /// Take out the device in place of `drive`, its disc stored; an empty Gotek is left, or the
    /// disc the host had put there.
    pub fn unplug_device(&mut self, drive: FdcDrive) -> Option<Box<dyn DriveDevice>> {
        if self.devices[drive.index()].as_ref()?.keeps_disc() {
            self.insert_image(drive, None);
        }
        self.config_changes += 1;
        let device = self.devices[drive.index()].take();
        let track = &mut self.drives[drive.index()].track;
        *track = (*track).min(DriveKind::Gotek.max_track());
        device
    }

    /// The device in place of `drive`, if it is a `T`.
    pub fn device<T: DriveDevice>(&self, drive: FdcDrive) -> Option<&T> {
        self.devices[drive.index()].as_ref()?.as_any().downcast_ref()
    }

    /// Something of the host's done to the device in place of `drive`, if it is a `T` (a button
    /// pressed). The disc it shows is stored first, and changed after if it chose another.
    pub fn with_device<T: DriveDevice, R>(&mut self, drive: FdcDrive, act: impl FnOnce(&mut T) -> R) -> Option<R> {
        self.device::<T>(drive)?;
        self.config_changes += 1;
        self.tell_device(drive.index(), |device| device.as_any_mut().downcast_mut().map(act))?
    }

    /// The names of the devices in place of drives.
    pub fn device_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.devices.iter().flatten().map(|device| device.name())
    }

    /// What the devices in place of drives have for the user to know.
    pub fn take_notices(&mut self) -> Vec<String> {
        self.devices.iter_mut().flatten().filter_map(|device| device.take_notice()).collect()
    }

    /// The machine is switched on: the devices in place of drives too.
    pub fn power_on_devices(&mut self) {
        for unit in 0..self.devices.len() {
            self.tell_device(unit, |device| device.power_on());
        }
    }

    /// Whether the disc of `drive` is the one a device in its place gave.
    pub fn keeps_device_disc(&self, drive: FdcDrive) -> bool {
        self.devices[drive.index()].as_ref().is_some_and(|device| device.keeps_disc())
    }

    /// The disc of the device in place of `drive`, written by the FDC, kept where the device keeps
    /// it. Whether the disc is such a device's.
    pub fn store_device_disc(&mut self, drive: FdcDrive) -> bool {
        let unit = drive.index();
        let Some(device) = self.devices[unit].as_mut().filter(|device| device.keeps_disc()) else {
            return false;
        };
        if let (true, Some(disc)) = (self.drives[unit].modified, &self.drives[unit].disc) {
            // (one that cannot be is still modified: it is tried again)
            self.drives[unit].modified = device.store(disc).is_err();
        }
        true
    }

    /// `tell` told to the device of `unit`, then what it changed taken: its disc, its cylinder.
    fn tell_device<R>(&mut self, unit: usize, tell: impl FnOnce(&mut dyn DriveDevice) -> R) -> Option<R> {
        self.devices.get(unit)?.as_ref()?;
        self.store_device_disc(if unit == 0 { FdcDrive::A } else { FdcDrive::B });
        let device = self.devices[unit].as_mut()?;
        let told = tell(&mut **device);
        if let Some(cylinder) = device.take_cylinder() {
            self.drives[unit].track = cylinder;
            device.head_moved(cylinder);
        }
        if let Some(disc) = device.take_change() {
            let drive = &mut self.drives[unit];
            drive.disc = disc;
            drive.flipped = false;
            drive.modified = false;
            drive.cursor = 0;
            drive.reads.clear();
            self.disc_swaps += 1;
        }
        Some(told)
    }

    fn tell_devices_their_cylinder(&mut self) {
        for unit in 0..self.devices.len() {
            let track = self.drives[unit].track;
            self.tell_device(unit, |device| device.head_moved(track));
        }
    }

    /// The track a device makes itself under the head `head` of `unit`.
    fn device_track(&self, unit: usize, head: u8) -> Option<&Track> {
        self.devices.get(unit)?.as_ref()?.own_track(head)
    }

    /// The last cylinder the head of `unit` reaches.
    fn last_cylinder(&self, unit: usize) -> u8 {
        match self.devices.get(unit) {
            Some(Some(_)) => LAST_CYLINDER,
            _ => self.drives[unit].kind.max_track(),
        }
    }

    /// Something is there for the head of `unit` to read.
    fn has_medium(&self, unit: usize) -> bool {
        self.drives[unit].disc.is_some() || matches!(self.devices.get(unit), Some(Some(device)) if device.ready())
    }

    pub fn drive_kind(&self, drive: FdcDrive) -> DriveKind {
        self.drives[drive.index()].kind
    }

    /// Take the disc out of a 3" drive and put it back the other side up: the head now reads the
    /// image's other side (an image with a single side has nothing on the other: unformatted).
    /// Like any disc change, the drive's ready line toggles. Returns the side now read (0 = A),
    /// None when the drive is empty or a 3.5" one (its FDC selects the side).
    pub fn flip_disc(&mut self, drive: FdcDrive) -> Option<u8> {
        let unit = drive.index();
        let d = &mut self.drives[unit];
        if d.disc.is_none() || !d.kind.can_flip() {
            return None;
        }
        d.flipped = !d.flipped;
        d.cursor = 0;
        self.config_changes += 1;
        d.reads.clear();
        self.pending_interrupt[unit] = Some(st0::IC_READY_CHANGED | unit as u8);
        Some(u8::from(self.drives[unit].flipped))
    }

    /// The side of the disc under the head of a 3" drive (0 = A, 1 = B).
    pub fn disc_side(&self, drive: FdcDrive) -> u8 {
        u8::from(self.drives[drive.index()].flipped)
    }

    /// The side of the disc the head of `unit` reads now: on a 3" drive the side put up; on a
    /// 3.5" one the head selected by the command running on it (a multi-track read goes on to
    /// head 1), else by the last command that addressed it.
    pub fn side_read(&self, unit: usize) -> u8 {
        let unit = unit % NB_UNITS;
        let head = if self.phase == Phase::Execution && self.xfer.unit == unit {
            self.xfer.head
        } else {
            self.recent
                .iter()
                .rev()
                .filter(|record| {
                    // Specify and Sense Interrupt Status name no drive
                    let code = record.command.first().map_or(0, |c| c & 0x1f);
                    !matches!(code, 0x03 | 0x08) && record.command.len() > 1
                })
                .find(|record| usize::from(record.command[1] & 3) == unit)
                .map_or(0, |record| (record.command[1] >> 2) & 1)
        };
        self.surface(unit, head)
    }

    /// The side of the image the FDC's head `head` reads on `unit`: on a 3" drive the side put
    /// up, whatever the FDC asks; on a 3.5" drive the head selected.
    fn surface(&self, unit: usize, head: u8) -> u8 {
        let drive = &self.drives[unit];
        drive.kind.surface(drive.flipped, head)
    }

    /// The FDC wrote to the disc of a drive since it went in or since [`Fdc::mark_saved`].
    pub fn is_modified(&self, drive: FdcDrive) -> bool {
        self.drives[drive.index()].modified
    }

    /// The disc of a drive was saved: not modified any more.
    pub fn mark_saved(&mut self, drive: FdcDrive) {
        self.drives[drive.index()].modified = false;
    }

    pub fn has_disk(&self, drive: FdcDrive) -> bool {
        self.drives[drive.index()].disc.is_some()
    }

    /// The disc in a drive, with whatever the FDC wrote to it.
    pub fn image(&self, drive: FdcDrive) -> Option<&DiscImage> {
        self.drives[drive.index()].disc.as_ref()
    }

    /// Change the disc of a drive with `edit` (a disc editor's change): it is modified when the
    /// change is made. `None` when the drive is empty.
    pub fn edit_image<T>(
        &mut self,
        drive: FdcDrive,
        edit: impl FnOnce(&mut DiscImage) -> Result<T, String>,
    ) -> Option<Result<T, String>> {
        let slot = &mut self.drives[drive.index()];
        let result = edit(slot.disc.as_mut()?);
        if result.is_ok() {
            slot.modified = true;
            self.disc_writes += 1;
        }
        Some(result)
    }

    /// Put back the disc of `drive` as it was when the changes to the discs numbered `writes`
    /// (see [`Fdc::disc_writes`]): the past kept going back over a write. The drive, its head and
    /// its ready line are left as they are; the disc is modified (it differs from the one now).
    /// Nothing when the drive is empty.
    pub fn put_back_disc(&mut self, drive: FdcDrive, image: DiscImage, writes: u64) {
        let slot = &mut self.drives[drive.index()];
        if slot.disc.is_some() {
            slot.disc = Some(image);
            slot.modified = true;
        }
        self.disc_swaps += 1;
        self.disc_writes = writes;
    }

    /// The changes to the discs are numbered `writes` from now on: the past kept went back to a
    /// time the discs were the same.
    pub fn set_disc_writes(&mut self, writes: u64) {
        self.disc_writes = writes;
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

    // ---- Recalibrate / Seek ----

    /// Tell the moves of the heads from now on (`true`), or not.
    pub fn watch_head_moves(&mut self, watch: bool) {
        if watch != self.head_moves.is_some() {
            self.head_moves = watch.then(Vec::new);
        }
    }

    /// The moves of the heads since the last time, those of a Gotek left out: it has none.
    pub fn take_head_moves(&mut self) -> Vec<HeadMove> {
        self.head_moves.as_mut().map(std::mem::take).unwrap_or_default()
    }

    fn note_head_move(&mut self, unit: usize, to: u8) {
        /// (nobody takes them while the machine runs without its sound)
        const KEPT: usize = 32;
        let from = self.drives[unit].track;
        let turns = self.turns(unit);
        let (at_us, step_us) = (self.now_us, self.step_us);
        if let Some(moves) = self.head_moves.as_mut().filter(|moves| turns && from != to && moves.len() < KEPT) {
            moves.push(HeadMove { at_us, steps: from.abs_diff(to), inwards: to > from, step_us });
        }
    }

    /// `unit` is a drive with a motor and a head, not a Gotek.
    fn turns(&self, unit: usize) -> bool {
        self.drives[unit].kind != DriveKind::Gotek && !matches!(self.devices.get(unit), Some(Some(_)))
    }

    /// The motors turn, and one is heard: the drive A's, or the drive B's when it has a disc.
    pub fn motor_heard(&self) -> bool {
        self.motor && (self.turns(0) || (self.turns(1) && self.drives[1].disc.is_some()))
    }

    /// Real hardware steps the head one track at a time and takes a
    /// variable number of milliseconds; we jump straight to the target and
    /// raise the "seek end" interrupt Sense Interrupt Status reports.
    fn do_seek_like(&mut self, target_track: u8) {
        let unit = self.unit();
        self.note_head_move(unit, target_track.min(self.last_cylinder(unit)));
        if self.timing {
            let from = self.drives[unit].track;
            let to = target_track.min(self.last_cylinder(unit));
            let steps = u64::from(from.abs_diff(to));
            // The READY line is tied high on a CPC: even without a disc the seek ends normally
            let st0 = st0::SE | unit as u8;
            let done = self.now_us
                + self.drives[unit].kind.seek_us(
                    steps,
                    self.step_us,
                    self.now_us.saturating_sub(self.motor_on_at),
                );
            self.seeks.retain(|seek| seek.1 != unit);
            self.seeks.push((done, unit, to, st0));
            self.seeking |= 1 << unit;
            self.go_to_command_phase();
            return;
        }
        let track = target_track.min(self.last_cylinder(unit));
        self.drives[unit].track = track;
        self.drives[unit].cursor = 0;
        self.tell_device(unit, |device| device.head_moved(track));

        // The READY line is tied high on a CPC: even without a disc the seek ends normally
        let st0 = st0::SE | unit as u8;
        self.pending_interrupt[unit] = Some(st0);
        self.go_to_command_phase();
    }

    fn do_sense_interrupt_status(&mut self) {
        match self.pending_interrupt.iter().position(Option::is_some) {
            Some(unit) => {
                let st0 = self.pending_interrupt[unit].take().unwrap_or(0);
                self.seeking &= !(1 << unit);
                self.result = vec![st0, self.drives[unit].track];
            }
            // No interrupt pending: the chip treats this as an invalid
            // command and answers with the single byte ST0 = &80.
            None => self.result = vec![st0::IC_INVALID],
        }
        self.go_to_result_phase();
    }

    fn do_sense_drive_status(&mut self) {
        let unit = self.unit();
        let drive = &self.drives[unit];

        // HD, US1, US0 are echoed back from the command's HD/US byte
        let mut st3 = self.command[CMD_UNIT] & 0x07;
        if drive.track == 0 {
            st3 |= st3::T0;
        }
        // the drive's two-side signal
        if drive.kind.is_double_sided() {
            st3 |= st3::TS;
        }
        if self.ready_line(unit) {
            st3 |= st3::RY;
        }

        self.result = vec![st3];
        self.go_to_result_phase();
    }

    // ---- Drive timing ----

    /// Where the sectors of the track under `unit`'s head are on it (None when unformatted).
    fn layout(&self, unit: usize, head: u8) -> Option<Layout> {
        let side = self.surface(unit, head);
        let drive = &self.drives[unit];
        if let Some(track) = self.device_track(unit, head) {
            return Some(Layout::of(track));
        }
        let disc = drive.disc.as_ref()?;
        // a bitstream says where its sectors are; for a DSK they are laid out as Format Track would
        let mut layout = if let Some(timing) = disc.track_timing(side, drive.track) {
            Layout {
                id_start: timing.id_start.clone(),
                id_end: timing.id_end.clone(),
                data_start: timing.data_start.clone(),
                period: timing.period.max(1),
            }
        } else {
            disc.track(side, drive.track)
                .filter(|track| !track.sectors.is_empty())
                .map(Layout::of)?
        };
        layout.period = layout.period * drive.kind.turn_us() / (TRACK_BYTES * BYTE_US);
        Some(layout)
    }

    /// The sector that passes next under the head at `t_cursor` becomes the cursor.
    fn sync_cursor(&mut self, unit: usize, head: u8) {
        if !self.timing {
            return;
        }
        if let Some(layout) = self.layout(unit, head) {
            let phase = self.t_cursor % layout.period;
            self.drives[unit].cursor = layout
                .id_start
                .iter()
                .position(|&start| start >= phase)
                .unwrap_or(0);
        }
    }

    /// A search that finds nothing goes on for two turns of the disc.
    /// One turn of the disc under `unit`'s head, in microseconds.
    fn turn_us(&self, unit: usize) -> u64 {
        self.drives[unit].kind.turn_us()
    }

    fn lose_two_turns(&mut self) {
        if self.timing {
            self.t_cursor += 2 * self.turn_us(self.xfer.unit);
        }
    }

    // ---- Locating sectors ----

    /// The sectors of the track under `unit`'s head.
    fn sectors(&self, unit: usize, head: u8) -> &[Sector] {
        if let Some(track) = self.device_track(unit, head) {
            return &track.sectors;
        }
        let side = self.surface(unit, head);
        let drive = &self.drives[unit];
        drive
            .disc
            .as_ref()
            .and_then(|disc| disc.track(side, drive.track))
            .map_or(&[], |track| track.sectors.as_slice())
    }

    /// Search the track for the sector whose ID is exactly C/H/R/N, starting
    /// with the one now under the head. Fills ST1/ST2 the way a failed
    /// search does (No Data, Wrong/Bad Cylinder, Missing Address Mark).
    fn find_sector(&mut self) -> Option<usize> {
        let (unit, head) = (self.xfer.unit, self.xfer.head);
        let (c, h, r, n) = (self.xfer.c, self.xfer.h, self.xfer.r, self.xfer.n);
        let cursor = self.drives[unit].cursor;
        let sectors = self.sectors(unit, head);

        if sectors.is_empty() {
            // no ID address mark to be found on this track
            self.st1 |= st1::MA | st1::ND;
            return None;
        }

        let mut wrong_cylinder = false;
        let mut bad_cylinder = false;
        let mut found = None;
        for offset in 0..sectors.len() {
            let index = (cursor + offset) % sectors.len();
            let sector = &sectors[index];
            if sector.r == r && sector.c == c && sector.h == h && sector.n == n {
                found = Some(index);
                break;
            }
            if sector.r == r && sector.c != c {
                if sector.c == 0xff {
                    bad_cylinder = true;
                } else {
                    wrong_cylinder = true;
                }
            }
        }

        match found {
            Some(index) => {
                let len = sectors.len();
                self.drives[unit].cursor = (index + 1) % len;
                Some(index)
            }
            None => {
                self.st1 |= st1::ND;
                if wrong_cylinder {
                    self.st2 |= st2::WC;
                }
                if bad_cylinder {
                    self.st2 |= st2::BC;
                }
                None
            }
        }
    }

    // ---- Read ID ----

    fn do_read_id(&mut self) {
        let unit = self.unit();
        let head = self.head();
        self.id_search = (0, 0);
        self.st0 = self.st0_unit_head();
        self.st1 = 0;
        self.st2 = 0;

        let mut id = (self.drives[unit].track, head, 0u8, 0u8);
        self.wait_for_speed(unit);
        if !self.ready_line(unit) {
            self.st0 |= st0::IC_ABNORMAL | st0::NR;
        } else if !self.mfm() {
            // The discs held as DSK images are MFM: no FM address mark
            self.st0 |= st0::IC_ABNORMAL;
            self.st1 |= st1::MA | st1::ND;
        } else {
            if self.timing {
                // the search only begins after the setup: the first ID it can see starts then
                self.t_cursor += READ_ID_SETUP_US;
            }
            self.sync_cursor(unit, head);
            let cursor = self.drives[unit].cursor;
            if self.timing {
                let from = self.t_cursor;
                match self.layout(unit, head) {
                    Some(layout) => {
                        let index = cursor % layout.id_end.len();
                        self.t_cursor = occurrence(from, layout.id_end[index], layout.period);
                    }
                    None => self.t_cursor = from + 2 * self.turn_us(unit),
                }
                self.id_search = (from, self.t_cursor);
                self.t_cursor += READ_ID_END_US;
            }
            let sectors = self.sectors(unit, head);
            if sectors.is_empty() {
                self.st0 |= st0::IC_ABNORMAL;
                self.st1 |= st1::MA | st1::ND;
            } else {
                let index = cursor % sectors.len();
                let sector = &sectors[index];
                id = (sector.c, sector.h, sector.r, sector.n);
                let bad_id_crc = sector.st1 & flag::ST1_DATA_ERROR != 0
                    && sector.st2 & flag::ST2_DATA_ERROR_IN_DATA == 0;
                let len = sectors.len();
                self.drives[unit].cursor = (index + 1) % len;
                // an ID whose CRC is bad is still reported, with MA|DE|ND
                // (what MAME and DISCTEST's notes give)
                if bad_id_crc {
                    self.st0 |= st0::IC_ABNORMAL;
                    self.st1 |= st1::MA | st1::DE | st1::ND;
                }
            }
        }

        self.result = vec![self.st0, self.st1, self.st2, id.0, id.1, id.2, id.3];
        self.go_to_result_phase();
    }

    // ---- Data transfer commands (Read/Write/Scan, deleted or not, Read Track) ----

    fn start_transfer(&mut self) {
        let unit = self.unit();
        self.st0 = self.st0_unit_head();
        self.st1 = 0;
        self.st2 = 0;

        self.xfer = Transfer {
            unit,
            head: self.head(),
            c: self.command[CMD_C],
            h: self.command[CMD_H],
            r: self.command[CMD_R],
            n: self.command[CMD_N],
            eot: self.command[CMD_EOT],
            dtl: self.command[CMD_DTL],
            mt: self.mt(),
            sk: self.sk(),
            ..Transfer::default()
        };

        self.wait_for_speed(unit);
        if !self.ready_line(unit) {
            self.st0 |= st0::IC_ABNORMAL | st0::NR;
            self.finish_transfer();
            return;
        }
        if !self.mfm() {
            // The discs held as DSK images are MFM: no FM address mark
            self.st0 |= st0::IC_ABNORMAL;
            self.st1 |= st1::MA | st1::ND;
            self.finish_transfer();
            return;
        }

        if self.current_cmd == Cmd::ReadTrack {
            // Every data field from the index hole on, EOT sectors in all
            let count = usize::from(self.xfer.eot).min(self.sectors(unit, self.xfer.head).len());
            self.xfer.track_queue = (0..count).rev().collect();
            self.drives[unit].cursor = 0;
            if self.timing {
                // Read Track starts at the index hole
                let period = self
                    .layout(unit, self.xfer.head)
                    .map_or(self.turn_us(unit), |l| l.period);
                self.t_cursor = occurrence(self.now_us, 0, period);
            }
            if !self.next_read_track_sector() {
                self.lose_two_turns();
                self.st0 |= st0::IC_ABNORMAL;
                self.st1 |= st1::MA | st1::ND;
                self.finish_transfer();
            }
            return;
        }

        self.search_and_load();
    }

    /// Find the sector the command is about and start (or skip) it; ends
    /// the command when it cannot be found.
    fn search_and_load(&mut self) {
        loop {
            self.sync_cursor(self.xfer.unit, self.xfer.head);
            let Some(index) = self.find_sector() else {
                self.lose_two_turns();
                self.st0 |= st0::IC_ABNORMAL;
                self.finish_transfer();
                return;
            };

            let (unit, head) = (self.xfer.unit, self.xfer.head);
            let deleted = self.sectors(unit, head)[index].is_deleted();

            // Data mark not the wanted kind (Read Data met a deleted
            // sector, Read Deleted Data a normal one)?
            let mark_mismatch =
                !self.current_cmd.is_write() && deleted != self.current_cmd.wants_deleted_mark();
            if mark_mismatch && self.xfer.sk {
                // SK: skip that sector without transferring it
                if !self.advance_to_next_sector() {
                    self.finish_transfer();
                    return;
                }
                continue;
            }

            self.load_sector(index, mark_mismatch);
            return;
        }
    }

    /// Fetch sector `index` and enter the execution phase.
    fn load_sector(&mut self, index: usize, mark_mismatch: bool) {
        let (unit, head) = (self.xfer.unit, self.xfer.head);
        let track = self.drives[unit].track;
        let key = (self.surface(unit, head), track, index);
        let copy = self.drives[unit].reads.get(&key).copied().unwrap_or(0);
        let filler = self.track_filler(unit, head);
        if self.device_track(unit, head).is_some() {
            if let Some(device) = &mut self.devices[unit] {
                device.reading(index);
            }
        }
        let (recorded_st1, recorded_st2, data, id) = {
            let sector = &self.sectors(unit, head)[index];
            (
                sector.st1,
                sector.st2,
                sector.read_copy(copy, filler),
                (sector.c, sector.h, sector.r, sector.n),
            )
        };

        self.xfer.sector = index;
        (self.xfer.c, self.xfer.h, self.xfer.r, self.xfer.n) = id;
        if self.timing {
            if let Some(layout) = self.layout(unit, head) {
                if let (Some(&id_end), Some(&data_start)) =
                    (layout.id_end.get(index), layout.data_start.get(index))
                {
                    let t_id = occurrence(self.t_cursor, id_end, layout.period);
                    self.data_t0 = occurrence(t_id, data_start, layout.period);
                    self.t_cursor = t_id;
                }
            }
        }

        // A sector the medium recorded as unreadable *before its data*: a CRC
        // error in the ID field (DE without DD), no such sector (ND), or no
        // data address mark (MA/MD). The command ends before any data is
        // transferred (DISCTEST's notes on the uPD765; a data CRC error, on the
        // other hand, arrives after all the data).
        let id_crc_error = recorded_st1 & flag::ST1_DATA_ERROR != 0
            && recorded_st2 & flag::ST2_DATA_ERROR_IN_DATA == 0;
        let not_found = recorded_st1 & st1::ND != 0;
        let no_data_mark = recorded_st1 & st1::MA != 0 || recorded_st2 & st2::MD != 0;
        if id_crc_error || not_found || no_data_mark {
            self.st1 |= recorded_st1 | if id_crc_error { st1::ND } else { 0 };
            self.st2 |= recorded_st2 & !st2::CM;
            self.finish_transfer();
            return;
        }

        // What the medium recorded about this sector shows up in the flags
        self.st1 |= recorded_st1;
        self.st2 |= recorded_st2 & !st2::CM;
        if recorded_st1 & flag::ST1_DATA_ERROR != 0
            || recorded_st2 & flag::ST2_DATA_ERROR_IN_DATA != 0
        {
            self.st1 |= st1::DE;
            self.st2 |= st2::DD;
            self.xfer.stop_after_sector = true;
        }
        if mark_mismatch {
            // read anyway (SK=0), flag the other kind of mark, and stop
            self.st2 |= st2::CM;
            self.xfer.stop_after_sector = true;
        }

        if !self.current_cmd.is_write() {
            *self.drives[unit].reads.entry(key).or_insert(0) += 1;
        }

        // N = 0: only DTL bytes of the (128 byte) sector are transferred
        let mut len = data.len();
        if id.3 == 0 {
            len = len.min(usize::from(self.xfer.dtl));
        }
        self.exec_data = if self.current_cmd.is_write() || self.current_cmd.is_scan() {
            vec![0; len]
        } else {
            let mut data = data;
            data.truncate(len);
            data
        };
        self.go_to_execution_phase();
    }

    fn track_filler(&self, unit: usize, head: u8) -> u8 {
        let side = self.surface(unit, head);
        let drive = &self.drives[unit];
        drive
            .disc
            .as_ref()
            .and_then(|disc| disc.track(side, drive.track))
            .map_or(0xe5, |track| track.filler)
    }

    /// Read Track: start the next queued sector. False when none is left.
    fn next_read_track_sector(&mut self) -> bool {
        let Some(index) = self.xfer.track_queue.pop() else {
            return false;
        };
        self.load_sector(index, false);
        true
    }

    /// After a sector: move on to the next one the command covers.
    /// False when the command is done.
    fn advance_to_next_sector(&mut self) -> bool {
        if self.xfer.r >= self.xfer.eot {
            // last sector of the cylinder: a multi-track command carries on
            // with the other side
            // only a drive with two heads can switch to the other side
            let two_sided = self.drives[self.xfer.unit].kind.is_double_sided()
                && self.drives[self.xfer.unit]
                    .disc
                    .as_ref()
                    .is_some_and(DiscImage::is_double_sided);
            if self.xfer.mt && self.xfer.head == 0 && two_sided {
                self.xfer.head = 1;
                self.xfer.h = self.xfer.h.wrapping_add(1);
                self.xfer.r = 1;
                self.drives[self.xfer.unit].cursor = 0;
                return true;
            }
            return false;
        }
        let step = if self.current_cmd.is_scan() {
            self.xfer.dtl.max(1)
        } else {
            1
        };
        self.xfer.r = self.xfer.r.wrapping_add(step);
        true
    }

    /// The execution phase moved one byte: when the sector is complete, go
    /// on to whatever comes next.
    fn advance_execution(&mut self) {
        if self.exec_pos < self.exec_data.len() {
            // still transferring the current sector
            self.st |= msr::RQM;
            if self.timing {
                self.rqm_at = self.next_byte_at();
            }
            return;
        }

        match self.current_cmd {
            Cmd::FormatTrack => self.finish_format(),
            _ => self.finish_sector(),
        }
    }

    /// One sector's data has been fully transferred.
    fn finish_sector(&mut self) {
        let (unit, head, index) = (self.xfer.unit, self.xfer.head, self.xfer.sector);
        if self.timing {
            // the last byte has passed: the chip reports at once, the CRC is checked as it goes by
            // (CPCSyntaxError's command timings of Amazing's loader are matched to a few microseconds this way)
            self.t_cursor =
                self.data_t0 + (self.exec_data.len() as u64).saturating_sub(1) * BYTE_US;
        }

        if self.current_cmd.is_write() {
            self.store_written_sector(unit, head, index);
        } else if self.current_cmd.is_scan() {
            self.compare_scanned_sector(unit, head, index);
        }

        if self.xfer.stop_after_sector {
            self.finish_transfer();
            return;
        }
        if self.current_cmd == Cmd::ReadTrack {
            if !self.next_read_track_sector() {
                self.finish_transfer();
            }
            return;
        }
        if self.current_cmd.is_scan() && self.xfer.scan_satisfied {
            self.finish_transfer();
            return;
        }
        if self.advance_to_next_sector() {
            self.search_and_load();
        } else {
            if self.current_cmd.is_scan() && !self.xfer.scan_satisfied {
                self.st2 |= st2::SN;
            }
            // the terminal count is not wired on a CPC: a command that reads
            // up to EOT ends with the End of Cylinder flag (ST0=#40, ST1=#80)
            self.st1 |= st1::EN;
            self.finish_transfer();
        }
    }

    /// Write Data / Write Deleted Data: put the received bytes in the
    /// sector (and its data mark).
    fn store_written_sector(&mut self, unit: usize, head: u8, index: usize) {
        if self.device_track(unit, head).is_some() {
            let data = std::mem::take(&mut self.exec_data);
            self.tell_device(unit, |device| device.written(index, &data));
            self.exec_data = data;
            return;
        }
        let deleted = self.current_cmd.wants_deleted_mark();
        let side = self.surface(unit, head);
        let drive = &mut self.drives[unit];
        let track = drive.track;
        let Some(sector) = drive
            .disc
            .as_mut()
            .and_then(|disc| disc.track_mut(side, track))
            .and_then(|track| track.sectors.get_mut(index))
        else {
            return;
        };

        let len = self.exec_data.len();
        if sector.data.len() < len {
            sector.data.resize(len, 0);
        }
        sector.data[..len].copy_from_slice(&self.exec_data);
        // rewriting a sector repairs it and (re)sets its data mark
        sector.st1 &= !flag::ST1_DATA_ERROR;
        sector.st2 &= !(flag::ST2_DATA_ERROR_IN_DATA | flag::ST2_CONTROL_MARK);
        if deleted {
            sector.st2 |= flag::ST2_CONTROL_MARK;
        }
        // a bitstream medium gets the field encoded again where it lies
        if let Some(disc) = drive.disc.as_mut() {
            disc.sector_written(side, track, index);
            drive.modified = true;
            self.disc_writes += 1;
        }
    }

    /// Scan commands: compare the bytes the CPU sent with the sector. A byte
    /// of &FF from the CPU matches anything (datasheet).
    fn compare_scanned_sector(&mut self, unit: usize, head: u8, index: usize) {
        let Some(sector) = self.sectors(unit, head).get(index) else {
            return;
        };

        let stored = sector.read_copy(0, 0xe5);
        let mut equal = true;
        let mut lower_or_equal = true;
        let mut higher_or_equal = true;
        for (disc, cpu) in stored.iter().zip(&self.exec_data) {
            if *cpu == 0xff {
                continue;
            }
            equal &= disc == cpu;
            lower_or_equal &= disc <= cpu;
            higher_or_equal &= disc >= cpu;
        }

        let satisfied = match self.current_cmd {
            Cmd::ScanEqual => equal,
            Cmd::ScanLowOrEqual => lower_or_equal,
            _ => higher_or_equal,
        };
        if satisfied {
            self.xfer.scan_satisfied = true;
            if equal {
                self.st2 |= st2::SH;
            }
        }
    }

    /// End of a data-transfer command: build the result phase. The IDs
    /// reported are those of the last sector handled.
    fn finish_transfer(&mut self) {
        // Anything recorded as wrong in ST1/ST2 makes the termination
        // abnormal (a bare control mark or scan hit does not).
        if self.st1 != 0 || self.st2 & !(st2::CM | st2::SH) != 0 {
            self.st0 |= st0::IC_ABNORMAL;
        }
        self.result = vec![
            self.st0,
            self.st1,
            self.st2,
            self.xfer.c,
            self.xfer.h,
            self.xfer.r,
            self.xfer.n,
        ];
        self.go_to_result_phase();
    }

    // ---- Format Track (Write ID) ----

    fn start_format(&mut self) {
        let unit = self.unit();
        self.st0 = self.st0_unit_head();
        self.st1 = 0;
        self.st2 = 0;
        self.xfer = Transfer {
            unit,
            head: self.head(),
            ..Transfer::default()
        };

        self.wait_for_speed(unit);
        if !self.ready_line(unit) {
            self.st0 |= st0::IC_ABNORMAL | st0::NR;
            self.finish_transfer();
            return;
        }
        if !self.mfm() {
            self.st0 |= st0::IC_ABNORMAL;
            self.st1 |= st1::MA | st1::ND;
            self.finish_transfer();
            return;
        }

        if self.timing {
            // everything happens in one turn of the disc, from the index hole
            let turn = self.turn_us(unit);
            let t_index = occurrence(self.now_us, 0, turn);
            self.data_t0 = t_index + TRACK_HEAD_BYTES * BYTE_US;
            self.t_cursor = t_index + turn;
        }
        // the CPU now sends one C/H/R/N per sector to create
        self.exec_data = vec![0; usize::from(self.command[FMT_SC]) * 4];
        if self.exec_data.is_empty() {
            self.finish_format();
        } else {
            self.go_to_execution_phase();
        }
    }

    fn finish_format(&mut self) {
        let (unit, head) = (self.xfer.unit, self.xfer.head);
        let n = self.command[FMT_N];
        let filler = self.command[FMT_D];
        let sectors: Vec<Sector> = self
            .exec_data
            .chunks_exact(4)
            .map(|id| {
                let mut sector = Sector::new(id[0], id[1], id[2], id[3], filler);
                // the data area follows the N of the command, not each ID's
                sector.data = vec![filler; size_from_code(n)];
                sector
            })
            .collect();

        let gap3 = self.command[FMT_GPL];
        let side = self.surface(unit, head);
        // (a track a device makes is not formatted)
        let own_track = self.device_track(unit, head).is_some();
        let drive = &mut self.drives[unit];
        let track_number = drive.track;
        let formatted = !own_track && drive.disc.as_mut().is_some_and(|disc| {
            disc.set_track(
                side,
                track_number,
                Track {
                    track: track_number,
                    head: side,
                    gap3,
                    filler,
                    sectors,
                },
            )
            .is_ok()
        });
        drive.cursor = 0;
        if formatted {
            if let Some(disc) = drive.disc.as_mut() {
                disc.track_formatted(side, track_number);
            }
            drive.modified = true;
            self.disc_writes += 1;
        }

        if formatted {
            // What the chip leaves in the result registers after FORMAT, as a real 6128 (the user's
            // photos of FDCRES) shows it: the track, the sector size in units of 128 bytes where the
            // head would be, the number of sectors where R would be, and N.
            self.xfer.c = track_number;
            self.xfer.h = 1u8.checked_shl(u32::from(n)).unwrap_or(0);
            self.xfer.r = self.command[FMT_SC];
            self.xfer.n = n;
        } else {
            // off the end of the disc
            self.st0 |= st0::IC_ABNORMAL;
            self.st1 |= st1::NW;
        }
        self.finish_transfer();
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
