//! How long the drive and the chip take, and where the sectors of a track lie.

use bemu_media::disc_image::{size_from_code, Track};

/// Timing of a real drive (the 765 runs at 4 MHz, MFM at 250 kbit/s on a 300 rpm disc).
pub(super) const BYTE_US: u64 = 32;
pub(super) const TRACK_BYTES: u64 = 6250;
/// Pause between two bytes of the command and result phases (RQM drops for about 12 us).
pub(super) const PHASE_GAP_US: u64 = 12;
/// Head settling after the last step of a seek.
pub(super) const SETTLE_US: u64 = 15_000;

/// How long a real 765 takes to execute SENSE INTERRUPT STATUS before its first result byte is
/// ready: the user's 6128 polls it in 164.9 us a turn (SEEKJIT3), where the program's own delays
/// and an instant answer make 123.9 us; a 71 us answer gives 165.2 (the value of SEEKJIT3 during a seek).
pub(super) const SENSE_INTERRUPT_US: u64 = 71;
/// READ ID on a real 765 (NEC D765A, Zilog): the MSR reads &10 (CB) for a while once the
/// command is complete, &70 (CB, EXM, DIO) while it looks for an ID, &10 again for a sample or
/// two, then &D0 with the result. Open Tower Defense samples the MSR every 11 us during nine
/// READ IDs and takes a chip that skips these phases for an emulator.
pub(super) const READ_ID_SETUP_US: u64 = 200;
/// From the end of the ID field to RQM of the result (MSR &10 meanwhile).
pub(super) const READ_ID_END_US: u64 = 16;
/// Bytes between the index hole and the first sector's sync (gap 4a, sync, IAM, gap 1).
pub(super) const TRACK_HEAD_BYTES: u64 = 146;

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
pub(super) fn occurrence(from: u64, offset: u64, period: u64) -> u64 {
    let phase = from % period;
    from + (offset + period - phase) % period
}
