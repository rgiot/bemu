//! Format Track.

use super::*;

impl Fdc {
    /// Everything happens from an index hole on: the CPU sends one C/H/R/N per sector to create.
    pub(super) fn start_format(&mut self, from: u64) {
        if self.timing {
            self.xfer.data_start = occurrence(from, 0, self.track_turn());
            self.xfer.looks_until = self.xfer.data_start;
        }
        let count = match usize::from(self.command[FMT_SC]) {
            0 => 256,
            count => count,
        };
        self.move_bytes(vec![0; count * 4]);
        if self.timing {
            // (known once the last sector is written)
            let written = self.xfer.data_start + self.formatted_sector(count as u64 - 1).1;
            self.at(written, Step::SectorEnds);
        }
    }

    fn track_turn(&self) -> u64 {
        self.drives[drive_of(self.xfer.unit)].kind.turn_us()
    }

    /// When sector `index` begins, and ends, after the index hole the format began at.
    fn formatted_sector(&self, index: u64) -> (u64, u64) {
        let size = transfer_size(self.command[FMT_N]) as u64;
        let slot = SECTOR_FRAME_BYTES + size + u64::from(self.command[FMT_GPL]);
        let start = TRACK_HEAD_BYTES + index * slot;
        (start * BYTE_US, (start + SECTOR_FRAME_BYTES + size) * BYTE_US)
    }

    /// Each byte of an ID is wanted one byte ahead: C during the last &A1, H during the mark...
    pub(super) fn format_byte_at(&self, pos: u64) -> u64 {
        self.xfer.data_start + self.formatted_sector(pos / 4).0 + (12 + 2 + pos % 4) * BYTE_US
    }

    /// The last sector is written: gap bytes follow until the index hole, the first one after
    /// the last ID. What was there on the track is gone, the first sectors too when the track
    /// was too long.
    pub(super) fn finish_format(&mut self, now: u64) {
        let (drive_index, head) = (drive_of(self.xfer.unit), self.xfer.head);
        let n = self.command[FMT_N];
        let filler = self.command[FMT_D];
        if self.timing && self.st & msr::RQM != 0 {
            self.xfer.overrun = true;
        }
        self.st &= !msr::RQM;
        let turn = self.track_turn();
        let count = (self.exec_data.len() / 4) as u64;
        let (last, written) = self.formatted_sector(count - 1);
        let end = ((last / turn + 1) * turn).max(written);
        let mut sectors: Vec<(u64, Sector)> = self
            .exec_data
            .chunks_exact(4)
            .enumerate()
            .filter_map(|(index, id)| {
                let (start, _) = self.formatted_sector(index as u64);
                if start + turn < end {
                    return None;
                }
                let mut sector = Sector::new(id[0], id[1], id[2], id[3], filler);
                // the data area follows the N of the command, not each ID's
                sector.data = vec![filler; size_from_code(n)];
                Some((start % turn, sector))
            })
            .collect();
        sectors.sort_by_key(|&(start, _)| start);
        // (in FM nothing a CPC reads again)
        let mfm = self.mfm();
        let sectors: Vec<Sector> = sectors.into_iter().filter(|_| mfm).map(|(_, sector)| sector).collect();

        let gap3 = self.command[FMT_GPL];
        let side = self.surface(drive_index, head);
        // (a track a device makes is not formatted)
        let own_track = self.device_track(drive_index, head).is_some();
        let drive = &mut self.drives[drive_index];
        let track_number = drive.track;
        let torn = std::mem::take(&mut self.xfer.torn);
        let formatted = !own_track && !torn && drive.disc.as_mut().is_some_and(|disc| {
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

        // What the chip leaves in the result registers after FORMAT, as a real 6128 (the user's
        // photos of FDCRES) shows it: the sector size in units of 128 bytes where the head would be, the
        // number of sectors where R would be, N, and C as it was (the track, after a seek of
        // drive A).
        self.regs[1] = 1u8.checked_shl(u32::from(n)).unwrap_or(0);
        self.r = count as u8;
        if !formatted && !torn {
            // off the end of the disc
            self.st1 |= st1::NW;
        }
        if self.xfer.overrun {
            self.st1 |= st1::OR;
        }
        if !self.timing {
            self.finish(now);
            return;
        }
        self.xfer.formatted = true;
        self.xfer.before = (self.regs, self.r, self.st1, self.st2);
        match self.readable_from(drive_index) {
            // no index hole passes: the chip writes its gap bytes for ever
            None => self.stalled = true,
            Some(at) if torn => self.format_ends(at.max(now)),
            Some(_) => self.index_ends_format(self.xfer.data_start + end),
        }
    }

    /// All was written: the index hole that ends the command is still to come, after `from`.
    pub(super) fn format_ends(&mut self, from: u64) {
        self.index_ends_format(occurrence(from, 0, self.track_turn()));
    }

    fn index_ends_format(&mut self, index_at: u64) {
        self.xfer.looks_until = index_at;
        self.finish(index_at + BYTE_US);
    }
}
