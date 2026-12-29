//! How long the drive and the chip take, and where the sectors of a track lie.
//!
//! The chip's own times come from its microcode (<https://github.com/dbalsom/uPD765>, an
//! instruction takes 2 us) as Roudoudou's study of the CPC's FDC gives them. What he or the
//! user's 6128 measured agrees with them where it says so; the rest is read in the microcode and
//! was not measured on a CPC.

use super::Cmd;
use bemu_media::disc_image::{size_from_code, Track};

/// Timing of a real drive (the 765 runs at 4 MHz, MFM at 250 kbit/s on a 300 rpm disc).
pub(super) const BYTE_US: u64 = 32;
pub(super) const TRACK_BYTES: u64 = 6250;

/// The chip's one clock: it paces its polling of the drives, the steps of the heads, the head's
/// load and unload times.
pub(super) const TICK_US: u64 = 2_048;
/// A round of the four drives (30, 30, 32 and 30 us, then the head), measured on a CPC.
pub(super) const POLL_US: [u64; 4] = [30, 30, 32, 30];
pub(super) const POLL_END_US: u64 = 12;
/// What a step adds to the round.
pub(super) const STEP_IN_US: u64 = 36;
pub(super) const STEP_OUT_US: u64 = 38;

/// From the command byte seen to CB, then to the byte taken: until then another write replaces it.
pub(super) const COMMAND_CB_US: u64 = 6;
pub(super) const COMMAND_TAKEN_US: u64 = 8;
/// From a parameter written to the parameter taken.
const PARAMETER_TAKEN_US: u64 = 4;
/// The drive's number is taken 4 to 6 us after its write: another one 4 us later still replaces it.
/// (Big Cheese 2 lights drive A's LED so: Read Track, then &7F and 4 us later &02 as the drive.)
const UNIT_TAKEN_US: u64 = 5;

/// From the byte `index` of a command seen by the chip to the byte taken.
pub(super) fn taken_us(cmd: Cmd, index: usize) -> u64 {
    match (cmd, index) {
        (_, 0) => COMMAND_TAKEN_US,
        (Cmd::Specify, _) => PARAMETER_TAKEN_US,
        (_, 1) => UNIT_TAKEN_US,
        _ => PARAMETER_TAKEN_US,
    }
}

/// Between two bytes of a result; after the last one, RQM then CB (a window of 4 us where the
/// status is the one of a parameter awaited: Dragon Ninja and Chase H.Q. look on both sides of it).
pub(super) const RESULT_GAP_US: u64 = 14;
pub(super) const RESULT_ST0_GAP_US: u64 = 18;
pub(super) const RESULT_ST1_GAP_US: u64 = 16;
pub(super) const LONG_RESULT_READ_US: u64 = 8;
pub(super) const SHORT_RESULT_READ_US: u64 = 10;
pub(super) const CB_FALLS_US: u64 = 4;
/// Sense Interrupt Status: D0B-D3B falls after its ST0 is read.
pub(super) const SEEK_BIT_FALLS_US: u64 = 8;

/// The first result, from the command seen (Sense Interrupt Status, invalid commands) or from the
/// last parameter.
pub(super) const SENSE_INTERRUPT_US: u64 = 46;
pub(super) const SENSE_INTERRUPT_UNIT_US: u64 = 8;
pub(super) const SENSE_INTERRUPT_NOTHING_US: u64 = 60;
pub(super) const INVALID_US: u64 = 98;
pub(super) const SENSE_DRIVE_US: u64 = 54;
pub(super) const NOT_READY_US: u64 = 60;
pub(super) const NOT_READY_ID_US: u64 = 80;
pub(super) const WRITE_PROTECTED_US: u64 = 86;

/// From EXM falling to the first result.
pub(super) const RESULT_US: u64 = 18;
/// From the end of the last data byte on the disc to EXM falling: its CRC and two bytes more pass
/// first.
pub(super) const READ_END_US: u64 = 158;
pub(super) const READ_ERROR_US: u64 = 148;
pub(super) const READ_MARK_US: u64 = 142;
pub(super) const WRITE_END_US: u64 = 152;
pub(super) const SCAN_END_US: u64 = 154;
pub(super) const SCAN_HIT_US: u64 = 142;
/// When the outcome of a sector is known: before EXM falls, however it ends.
pub(super) const SECTOR_KNOWN_US: u64 = 140;
/// From the end of an ID to EXM falling: Read ID that has it, a bad CRC, no data mark after it.
pub(super) const ID_FOUND_US: u64 = 78;
pub(super) const ID_CRC_US: u64 = 84;
pub(super) const NO_DATA_MARK_US: u64 = 2_000;
/// From the index hole that ends a search to EXM falling (22 to 54).
pub(super) const GIVE_UP_US: u64 = 38;
/// The bytes after the index hole the chip does not look at.
pub(super) const INDEX_BLIND_BYTES: u64 = 28;

/// Bytes between the index hole and the first sector's sync (gap 4a, sync, IAM, gap 1).
pub(super) const TRACK_HEAD_BYTES: u64 = 146;

/// From the command byte seen to RQM for its first parameter: the chip compares it with the
/// codes it knows, one after the other.
pub(super) fn parameter_wanted_us(cmd: Cmd) -> u64 {
    match cmd {
        Cmd::Specify => 16,
        Cmd::Seek => 28,
        Cmd::Recalibrate => 32,
        Cmd::SenseDriveStatus => 38,
        Cmd::ReadData => 52,
        Cmd::ReadDeletedData => 56,
        Cmd::WriteData => 60,
        Cmd::WriteDeletedData => 64,
        Cmd::ReadTrack => 68,
        Cmd::ScanEqual => 72,
        Cmd::ScanLowOrEqual => 78,
        Cmd::ScanHighOrEqual => 84,
        Cmd::ReadId => 86,
        Cmd::FormatTrack => 90,
        Cmd::SenseInterruptStatus | Cmd::Invalid => 0,
    }
}

/// From the drive's number written to RQM for the next parameter (after the others RQM is up as
/// they are taken).
pub(super) fn after_unit_us(cmd: Cmd) -> u64 {
    match cmd {
        Cmd::Seek => 26,
        Cmd::FormatTrack => 30,
        _ => 28,
    }
}

/// From the last parameter to EXM, the head already loaded.
pub(super) fn execution_us(cmd: Cmd) -> u64 {
    match cmd {
        Cmd::ReadId => 96,
        Cmd::WriteData | Cmd::WriteDeletedData | Cmd::FormatTrack => 84,
        cmd if cmd.is_scan() => 80,
        _ => 76,
    }
}

/// Where each sector of a track lies, in microseconds after the index hole.
pub(super) struct Layout {
    /// First byte of the ID field (after its sync and address mark), and the byte after its CRC.
    pub(super) id_start: Vec<u64>,
    pub(super) id_end: Vec<u64>,
    /// First data byte.
    pub(super) data_start: Vec<u64>,
    /// Length of a revolution.
    pub(super) period: u64,
}

impl Layout {
    pub(super) fn of(track: &Track) -> Self {
        let mut pos = TRACK_HEAD_BYTES;
        let (mut id_start, mut id_end, mut data_start) = (vec![], vec![], vec![]);
        for sector in &track.sectors {
            id_start.push((pos + 12 + 4) * BYTE_US);
            id_end.push((pos + 12 + 4 + 4 + 2) * BYTE_US);
            data_start.push((pos + 22 + 22 + 12 + 4) * BYTE_US);
            let len = size_from_code(sector.n).max(1) as u64;
            pos += SECTOR_FRAME_BYTES + len + u64::from(track.gap3);
        }
        Self {
            id_start,
            id_end,
            data_start,
            period: pos.max(TRACK_BYTES) * BYTE_US,
        }
    }
}

/// A sector's bytes on the track but its data and the gap after it.
pub(super) const SECTOR_FRAME_BYTES: u64 = 22 + 22 + 12 + 4 + 2;

/// The first instant at or after `from` that falls `offset` microseconds after an index hole.
pub(super) fn occurrence(from: u64, offset: u64, period: u64) -> u64 {
    let phase = from % period;
    from + (offset + period - phase) % period
}
