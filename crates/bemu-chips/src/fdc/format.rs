//! Format Track.

use super::*;

impl Fdc {
    pub(super) fn start_format(&mut self) {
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

    pub(super) fn finish_format(&mut self) {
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
