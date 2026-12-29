//! Finding sectors and moving their bytes: Read ID, Read, Write, Read Track and the scans.

use super::*;

/// The data-transfer command in progress: where it is and what it searches.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Transfer {
    pub(super) unit: usize,
    /// Physical side being accessed.
    pub(super) head: u8,
    /// ID searched for; also what the result phase reports.
    pub(super) c: u8,
    pub(super) h: u8,
    pub(super) r: u8,
    pub(super) n: u8,
    pub(super) eot: u8,
    /// DTL (data length, used when N = 0) or STP (scan step).
    pub(super) dtl: u8,
    pub(super) mt: bool,
    pub(super) sk: bool,
    /// Index of the sector currently being transferred.
    pub(super) sector: usize,
    /// The command ends after the sector being transferred (error, deleted
    /// mark met...).
    pub(super) stop_after_sector: bool,
    /// Scan: whether a sector satisfied the condition.
    pub(super) scan_satisfied: bool,
    /// Read Track: the sector indexes still to read (last one first).
    pub(super) track_queue: Vec<usize>,
}

impl Fdc {
    /// Where the sectors of the track under `unit`'s head are on it (None when unformatted).
    pub(super) fn layout(&self, unit: usize, head: u8) -> Option<Layout> {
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
    pub(super) fn sync_cursor(&mut self, unit: usize, head: u8) {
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
    pub(super) fn turn_us(&self, unit: usize) -> u64 {
        self.drives[unit].kind.turn_us()
    }

    pub(super) fn lose_two_turns(&mut self) {
        if self.timing {
            self.t_cursor += 2 * self.turn_us(self.xfer.unit);
        }
    }

    // ---- Locating sectors ----

    /// The sectors of the track under `unit`'s head.
    pub(super) fn sectors(&self, unit: usize, head: u8) -> &[Sector] {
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
    pub(super) fn find_sector(&mut self) -> Option<usize> {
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

    pub(super) fn do_read_id(&mut self) {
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

    pub(super) fn start_transfer(&mut self) {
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
    pub(super) fn search_and_load(&mut self) {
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
    pub(super) fn load_sector(&mut self, index: usize, mark_mismatch: bool) {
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

    pub(super) fn track_filler(&self, unit: usize, head: u8) -> u8 {
        let side = self.surface(unit, head);
        let drive = &self.drives[unit];
        drive
            .disc
            .as_ref()
            .and_then(|disc| disc.track(side, drive.track))
            .map_or(0xe5, |track| track.filler)
    }

    /// Read Track: start the next queued sector. False when none is left.
    pub(super) fn next_read_track_sector(&mut self) -> bool {
        let Some(index) = self.xfer.track_queue.pop() else {
            return false;
        };
        self.load_sector(index, false);
        true
    }

    /// After a sector: move on to the next one the command covers.
    /// False when the command is done.
    pub(super) fn advance_to_next_sector(&mut self) -> bool {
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
    pub(super) fn advance_execution(&mut self) {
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
    pub(super) fn finish_sector(&mut self) {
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
    pub(super) fn store_written_sector(&mut self, unit: usize, head: u8, index: usize) {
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
    pub(super) fn compare_scanned_sector(&mut self, unit: usize, head: u8, index: usize) {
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
    pub(super) fn finish_transfer(&mut self) {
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
}
