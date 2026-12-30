//! Finding sectors and moving their bytes: Read ID, Read, Write, Read Track and the scans.

use super::*;

/// The data command in progress: where it is and what it searches. (The ID it searches is in the
/// chip's registers, [`Fdc::regs`] and [`Fdc::r`].)
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Transfer {
    pub(super) unit: usize,
    /// Physical side being accessed.
    pub(super) head: u8,
    /// GPL: the bytes passed over between two sectors of the command (0: 256).
    pub(super) gpl: u8,
    /// DTL (data length, used when N = 0) or STP (scan step).
    pub(super) dtl: u8,
    pub(super) mt: bool,
    pub(super) sk: bool,
    /// An ID was seen since the command began.
    pub(super) id_seen: bool,
    /// Index of the sector currently being transferred.
    pub(super) sector: usize,
    /// When its ID ends, its data begin and end on the disc.
    pub(super) id_end: u64,
    pub(super) data_start: u64,
    pub(super) data_end: u64,
    /// Its data mark is not the one wanted: the command ends after it.
    pub(super) other_mark: bool,
    /// Its data have a bad CRC.
    pub(super) bad_data: bool,
    /// A byte was not taken, or not given, before the next one.
    pub(super) overrun: bool,
    /// Scan: whether a sector satisfied the condition.
    pub(super) scan_satisfied: bool,
    /// Until when the chip looks for something on the disc (an ID, a data mark, an index hole): what
    /// it finds is planned as the search begins, and holds if the drive still answers by then.
    pub(super) looks_until: u64,
    /// The registers as the search began: C, H, N, EOT, then R, ST1 and ST2.
    pub(super) before: ([u8; 4], u8, u8, u8),
    /// The disc left the drive while bytes went to it or came from it.
    pub(super) torn: bool,
    /// Format Track: all is written, the index hole is awaited.
    pub(super) formatted: bool,
    /// The Seek or Recalibrate about to begin.
    pub(super) seek: Vec<u8>,
}

/// The data bytes of a sector whose N is `n`, as the chip counts them (2^N on 8 bits, 0 being 256).
pub(super) fn transfer_size(n: u8) -> usize {
    if n >= 8 {
        256 * 128
    } else {
        size_from_code(n)
    }
}

/// With N = 0 the chip gives 80 bytes of the 128 whatever DTL says (measured on a CPC: its count is
/// lost to the pattern of the sync bytes, &50).
const SHORT_READ_BYTES: usize = 80;
/// Sectors a command goes through without drive timing, where nothing else would stop one that
/// never ends.
const UNTIMED_SECTORS: usize = 1024;

/// The IDs of a track in the order they pass under the head from an instant on: (sector, when
/// its ID ends), and when the search is given up, at the second index hole.
struct Ids {
    ids: Vec<(usize, u64)>,
    give_up: u64,
}

impl Fdc {
    /// Where the sectors of the track under the head of `drive` are on it (None when unformatted).
    pub(super) fn layout(&self, drive: usize, head: u8) -> Option<Layout> {
        let side = self.surface(drive, head);
        let kept = &self.drives[drive];
        if let Some(track) = self.device_track(drive, head) {
            return Some(Layout::of(track));
        }
        let disc = kept.disc.as_ref()?;
        // a bitstream says where its sectors are; for a DSK they are laid out as Format Track would
        let mut layout = if let Some(timing) = disc.track_timing(side, kept.track) {
            Layout {
                id_start: timing.id_start.clone(),
                id_end: timing.id_end.clone(),
                data_start: timing.data_start.clone(),
                period: timing.period.max(1),
            }
        } else {
            disc.track(side, kept.track)
                .filter(|track| !track.sectors.is_empty())
                .map(Layout::of)?
        };
        layout.period = layout.period * kept.kind.turn_us() / (TRACK_BYTES * BYTE_US);
        Some(layout)
    }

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

    /// What the chip sees from `from` on. (Without drive timing: all the track, from the sector under
    /// the head on.)
    fn ids_from(&self, from: u64) -> Ids {
        let (drive, head) = (drive_of(self.xfer.unit), self.xfer.head);
        // the discs have no FM track: no address mark is one for a command without MFM
        let readable = self.mfm();
        if !self.timing {
            let count = if readable { self.sectors(drive, head).len() } else { 0 };
            let cursor = self.drives[drive].cursor;
            return Ids { ids: (0..count).map(|i| ((cursor + i) % count, 0)).collect(), give_up: 0 };
        }
        let layout = self.layout(drive, head);
        let period = layout.as_ref().map_or(self.drives[drive].kind.turn_us(), |layout| layout.period);
        let turn = from - from % period;
        let first_index = turn + period;
        let give_up = first_index + period;
        let mut ids = Vec::new();
        for layout in layout.iter().filter(|_| readable) {
            for turn in [turn, first_index] {
                for (sector, (&start, &end)) in layout.id_start.iter().zip(&layout.id_end).enumerate() {
                    // its three &A1 and its mark must pass while the chip looks, which it does not
                    // just after the index hole
                    let mark = start.saturating_sub(4 * BYTE_US);
                    let seen = if turn < from { turn + mark >= from } else { mark >= INDEX_BLIND_BYTES * BYTE_US };
                    if seen {
                        ids.push((sector, turn + end));
                    }
                }
            }
        }
        ids.sort_by_key(|&(_, end)| end);
        Ids { ids, give_up }
    }

    // ---- The execution of a data command ----

    /// The parameters of a data command are there: the drive is looked at (0EE), then the head loaded.
    pub(super) fn start_execution(&mut self) {
        let unit = self.unit();
        let drive = drive_of(unit);
        self.st1 = 0;
        self.st2 = 0;
        self.xfer = Transfer {
            unit,
            head: self.head(),
            gpl: self.command.get(CMD_GPL).copied().unwrap_or(0),
            dtl: self.command.get(CMD_DTL).copied().unwrap_or(0),
            mt: self.command[CMD_CODE] & 0x80 != 0,
            sk: self.command[CMD_CODE] & 0x20 != 0,
            ..Transfer::default()
        };
        self.st0 = self.st0_unit_head();
        self.st = msr::CB;

        let seen = self.seen_or_now();
        let ready = self.ready_line(drive);
        // what this unit had to tell is lost
        self.units[unit].pending = false;
        self.units[unit].ready = ready;
        if !ready {
            self.head_loaded = false;
            self.head_count = 0;
            self.st0 |= st0::IC_ABNORMAL | st0::NR;
            let after = if self.current_cmd == Cmd::ReadId { NOT_READY_ID_US } else { NOT_READY_US };
            let result = self.registers();
            self.give_result(seen + after, result);
            return;
        }
        if self.current_cmd.needs_writing() && self.drives[drive].protected {
            self.st1 = st1::NW;
            self.finish(seen + WRITE_PROTECTED_US - RESULT_US);
            return;
        }
        self.executions = self.executions.wrapping_add(1);
        if !self.timing {
            self.execute();
            return;
        }
        let begins = self.load_head(seen + execution_us(self.current_cmd));
        self.at(begins, Step::Status(self.execution_status()));
        self.at(begins, Step::Execute);
    }

    /// The status register while the bytes go: &B0 or &F0, less RQM between two of them.
    fn execution_status(&self) -> u8 {
        if self.current_cmd.is_from_cpu() {
            msr::EXM | msr::CB
        } else {
            msr::EXM | msr::DIO | msr::CB
        }
    }

    /// The execution phase begins.
    pub(super) fn execute(&mut self) {
        self.phase = Phase::Execution;
        self.st = self.execution_status();
        if self.timing {
            self.tick_pending = false;
        }
        self.look(self.now_us);
    }

    /// Look for what the command wants next, from `from` on. The chip looks at READY as it searches
    /// for an ID or a data mark (1A2), not while bytes pass nor while it waits for an index hole.
    fn look(&mut self, mut from: u64) {
        let drive = drive_of(self.xfer.unit);
        let format = self.current_cmd == Cmd::FormatTrack;
        let read_track_begins = self.current_cmd == Cmd::ReadTrack && !self.xfer.id_seen;
        if !format && !read_track_begins && !self.ready_line(drive) {
            self.ready_lost(from);
            return;
        }
        if self.timing {
            match self.readable_from(drive) {
                Some(at) => from = from.max(at),
                None => {
                    self.stalled = true;
                    return;
                }
            }
        }
        self.xfer.before = (self.regs, self.r, self.st1, self.st2);
        match self.current_cmd {
            Cmd::ReadId => self.read_id(from),
            Cmd::FormatTrack if self.xfer.formatted => self.format_ends(from),
            Cmd::FormatTrack => self.start_format(from),
            Cmd::ReadTrack if read_track_begins => {
                // from the index hole on, the sectors counted from 1
                self.r = 1;
                self.drives[drive].cursor = 0;
                if self.timing {
                    let period = self.turn_under_head();
                    from = occurrence(from, 0, period) + INDEX_BLIND_BYTES * BYTE_US;
                }
                self.search_and_load(from);
            }
            _ => self.search_and_load(from),
        }
    }

    /// READY fell during the command: Not Ready, abnormal termination.
    fn ready_lost(&mut self, at_us: u64) {
        self.units[self.xfer.unit].ready = false;
        self.finish_with(at_us, st0::IC_ABNORMAL | st0::NR);
    }

    /// The disc of `drive` changed, or left (`disc`), or its motor stopped: what the command
    /// under way there becomes.
    pub(super) fn drive_lost(&mut self, drive: usize, disc: bool) {
        if self.phase != Phase::Execution || drive_of(self.xfer.unit) != drive || self.stalled {
            return;
        }
        if self.timing && self.now_us < self.xfer.looks_until {
            // what it was going to find is not there any more
            self.plan.clear();
            self.next_byte_at = u64::MAX;
            self.st = self.execution_status();
            (self.regs, self.r, self.st1, self.st2) = self.xfer.before;
            self.look(self.now_us);
            self.set_wake();
        } else if disc {
            self.tear();
        }
    }

    /// The disc leaves while the bytes of a sector pass: those that follow are noise for the
    /// chip, and what it writes goes nowhere.
    fn tear(&mut self) {
        self.xfer.torn = true;
        if !self.current_cmd.is_from_cpu() {
            let next = if self.timing { self.asked } else { self.exec_pos + 1 };
            self.exec_data.iter_mut().skip(next).for_each(|byte| *byte = 0xff);
        }
    }

    /// One turn of the disc for the track under the head.
    pub(super) fn turn_under_head(&self) -> u64 {
        let drive = drive_of(self.xfer.unit);
        self.layout(drive, self.xfer.head).map_or(self.drives[drive].kind.turn_us(), |layout| layout.period)
    }

    fn sector_under(&self, index: usize) -> &Sector {
        &self.sectors(drive_of(self.xfer.unit), self.xfer.head)[index]
    }

    fn passed(&mut self, index: usize) {
        let drive = drive_of(self.xfer.unit);
        let count = self.sectors(drive, self.xfer.head).len().max(1);
        self.drives[drive].cursor = (index + 1) % count;
    }

    // ---- Read ID ----

    /// The first ID with a good CRC. (One with a bad CRC only leaves its bytes in the registers:
    /// 3BA-3BB.)
    fn read_id(&mut self, from: u64) {
        let Ids { ids, give_up } = self.ids_from(from);
        for (index, id_end) in ids {
            let sector = self.sector_under(index);
            let bad = has_bad_id(sector);
            let id = (sector.c, sector.h, sector.r, sector.n);
            (self.regs[0], self.regs[1], self.r, self.regs[2]) = id;
            self.xfer.id_seen = true;
            self.passed(index);
            if !bad {
                self.xfer.looks_until = id_end;
                self.finish(id_end + ID_FOUND_US);
                return;
            }
        }
        self.nothing_found(give_up);
    }

    /// Two index holes passed: No Data if there were IDs, else no address mark.
    fn nothing_found(&mut self, give_up: u64) {
        self.st1 |= if self.xfer.id_seen { st1::ND } else { st1::MA };
        self.xfer.looks_until = give_up;
        self.finish(give_up + GIVE_UP_US);
    }

    // ---- Locating sectors ----

    /// The next sector the command is about, and when its ID ends. An ID of another cylinder is
    /// noted, until the right one comes.
    fn find_sector(&mut self, from: u64) -> Result<(usize, u64), u64> {
        let Ids { ids, give_up } = self.ids_from(from);
        let [c, h, n, _] = self.regs;
        for (index, id_end) in ids {
            let sector = self.sector_under(index);
            let id = (sector.c, sector.h, sector.r, sector.n);
            self.xfer.id_seen = true;
            if self.current_cmd == Cmd::ReadTrack {
                // any will do, but the chip says when it is not the one asked for
                if id != (c, h, self.r, n) {
                    self.st1 |= st1::ND;
                }
            } else if id.0 != c {
                self.st2 |= if id.0 == 0xff { st2::BC } else { st2::WC };
                continue;
            } else if id != (c, h, self.r, n) {
                continue;
            }
            self.st2 &= !(st2::WC | st2::BC);
            self.passed(index);
            return Ok((index, id_end));
        }
        Err(give_up)
    }

    /// Find the sector the command is about and start (or skip) it; ends
    /// the command when it cannot be found.
    fn search_and_load(&mut self, mut from: u64) {
        for _ in 0..UNTIMED_SECTORS {
            let (index, id_end) = match self.find_sector(from) {
                Ok(found) => found,
                Err(give_up) => {
                    self.nothing_found(give_up);
                    return;
                }
            };
            self.xfer.sector = index;
            if !self.has_data(index, id_end) {
                return;
            }
            self.place_data(index, id_end);

            // Data mark not the wanted kind (Read Data met a deleted
            // sector, Read Deleted Data a normal one)?
            let deleted = self.sector_under(index).is_deleted();
            let other_mark = !self.current_cmd.is_write() && deleted != self.current_cmd.wants_deleted_mark();
            if other_mark {
                // (said even of a sector SK skips: 294)
                self.st2 |= st2::CM;
                if self.xfer.sk {
                    if !self.next_sector() {
                        self.end_of_cylinder();
                        return;
                    }
                    from = self.after_gap();
                    continue;
                }
            }
            self.xfer.other_mark = other_mark && self.current_cmd != Cmd::ReadTrack;
            self.load_sector(index);
            return;
        }
        // (a scan with a step of 0 through skipped sectors: only without drive timing)
        self.end_of_cylinder();
    }

    /// Whether data follow the ID of sector `index`, else the command ends: a CRC error in the ID field
    /// (DE without DD), no such sector (ND), or no data address mark (MA/MD), as the medium
    /// recorded it.
    fn has_data(&mut self, index: usize, id_end: u64) -> bool {
        self.xfer.looks_until = id_end;
        let sector = self.sector_under(index);
        let (st1, st2) = (sector.st1, sector.st2);
        if has_bad_id(sector) {
            self.st1 |= st1::DE;
            // (Read Track goes on)
            if self.current_cmd != Cmd::ReadTrack {
                self.finish(id_end + ID_CRC_US);
                return false;
            }
        }
        if st1 & (st1::ND | st1::MA) != 0 || st2 & st2::MD != 0 {
            self.st1 |= st1;
            self.st2 |= st2 & !st2::CM;
            self.finish(id_end + NO_DATA_MARK_US);
            return false;
        }
        true
    }

    /// When the data of sector `index` begin and end.
    fn place_data(&mut self, index: usize, id_end: u64) {
        self.xfer.id_end = id_end;
        if self.timing {
            let layout = self.layout(drive_of(self.xfer.unit), self.xfer.head);
            if let Some((&start, period)) = layout.as_ref().and_then(|l| Some((l.data_start.get(index)?, l.period))) {
                self.xfer.data_start = occurrence(id_end, start, period);
            }
            self.xfer.data_end = self.xfer.data_start + transfer_size(self.regs[2]) as u64 * BYTE_US;
            self.xfer.looks_until = self.xfer.data_start;
        }
    }

    /// Fetch sector `index` and move its bytes.
    fn load_sector(&mut self, index: usize) {
        let (drive, head) = (drive_of(self.xfer.unit), self.xfer.head);
        let track = self.drives[drive].track;
        let key = (self.surface(drive, head), track, index);
        let copy = self.drives[drive].reads.get(&key).copied().unwrap_or(0);
        let filler = self.track_filler(drive, head);
        if self.device_track(drive, head).is_some() {
            if let Some(device) = &mut self.devices[drive] {
                device.reading(index);
            }
        }
        let sector = self.sector_under(index);
        let (recorded_st1, recorded_st2, nominal) = (sector.st1, sector.st2, sector.nominal_len());
        let mut data = sector.read_copy(copy, filler);

        // The chip reads the size it was asked for (Read Track takes any sector): another one's
        // CRC is not where it looks
        let n = self.regs[2];
        let size = transfer_size(n);
        data.resize(size, GAP_BYTE);
        let writes = self.current_cmd.is_write();
        self.xfer.bad_data = !writes
            && (size.min(16 * 1024) != nominal || recorded_st2 & flag::ST2_DATA_ERROR_IN_DATA != 0);
        // What the medium recorded about this sector shows up in the flags
        if !writes {
            self.st1 |= recorded_st1 & !flag::ST1_DATA_ERROR;
            self.st2 |= recorded_st2 & !(st2::CM | st2::DD);
            *self.drives[drive].reads.entry(key).or_insert(0) += 1;
        }

        let count = if writes && n == 0 {
            size.min(usize::from(self.xfer.dtl))
        } else if self.current_cmd.is_scan() {
            // one more than the sector has, compared with nothing
            size + 1
        } else if !writes && n == 0 {
            SHORT_READ_BYTES
        } else {
            size
        };
        if writes || self.current_cmd.is_scan() {
            data.clear();
        }
        data.resize(count, 0);
        self.move_bytes(data);
        if self.timing {
            self.at(self.xfer.data_end + SECTOR_KNOWN_US, Step::SectorEnds);
        }
    }

    // ---- The bytes ----

    /// The bytes `data` go through the data register, from here or to here.
    pub(super) fn move_bytes(&mut self, data: Vec<u8>) {
        self.exec_data = data;
        self.exec_pos = 0;
        self.asked = 0;
        if self.timing {
            self.next_byte_at = if self.exec_data.is_empty() { u64::MAX } else { self.byte_at(0) };
        } else if self.exec_data.is_empty() {
            self.sector_moved();
        } else {
            self.show_byte();
        }
    }

    /// The byte `exec_pos` is there, or wanted.
    fn show_byte(&mut self) {
        if !self.current_cmd.is_from_cpu() {
            self.reg = self.exec_data[self.exec_pos];
        }
        self.st = self.execution_status() | msr::RQM;
    }

    /// The instant RQM rises for the byte `pos` of the sector: once it has passed when it is read,
    /// two bytes before its place when it is written, once the one before is compared for a scan.
    fn byte_at(&self, pos: usize) -> u64 {
        let pos = pos as u64;
        match self.current_cmd {
            Cmd::FormatTrack => self.format_byte_at(pos),
            cmd if cmd.is_write() => self.xfer.data_start - 60 + pos * BYTE_US,
            cmd if cmd.is_scan() && pos == 0 => self.xfer.id_end + 68,
            cmd if cmd.is_scan() => self.xfer.data_start + pos * BYTE_US + 6,
            _ => self.xfer.data_start + (pos + 1) * BYTE_US + if self.regs[2] == 0 { 16 } else { 10 },
        }
    }

    /// The next byte passes under the head, whether or not the CPU had done with the last one.
    pub(super) fn next_byte(&mut self) {
        if self.st & msr::RQM != 0 {
            self.xfer.overrun = true;
        }
        self.exec_pos = self.asked;
        self.asked += 1;
        self.show_byte();
        self.next_byte_at = if self.asked < self.exec_data.len() { self.byte_at(self.asked) } else { u64::MAX };
    }

    /// The CPU took the byte, or gave it.
    pub(super) fn byte_moved(&mut self) {
        self.st &= !msr::RQM;
        if self.timing {
            return;
        }
        self.exec_pos += 1;
        if self.exec_pos < self.exec_data.len() {
            self.show_byte();
        } else {
            self.sector_moved();
        }
    }

    /// All the bytes went through, without drive timing.
    fn sector_moved(&mut self) {
        match self.current_cmd {
            Cmd::FormatTrack => self.finish_format(self.now_us),
            _ => self.finish_sector(),
        }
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

    // ---- From a sector to the next ----

    /// The bytes of the gap the command passes over before it looks for its next sector.
    fn after_gap(&self) -> u64 {
        let gap = if self.xfer.gpl == 0 { 256 } else { u64::from(self.xfer.gpl) };
        self.xfer.data_end + (2 + 2 + gap) * BYTE_US
    }

    /// The sector after this one, if the command covers it. Only EOT itself ends it: with R beyond, it
    /// goes on until a sector is missing. A multi-track command goes on once with the other side,
    /// when the H it was given is even, from sector 1.
    fn next_sector(&mut self) -> bool {
        let step = if self.current_cmd.is_scan() { self.xfer.dtl } else { 1 };
        if self.r != self.regs[3] {
            self.r = self.r.wrapping_add(step);
            return true;
        }
        if !self.xfer.mt || self.regs[1] & 1 != 0 {
            return false;
        }
        self.xfer.head ^= 1;
        self.drives[drive_of(self.xfer.unit)].cursor = 0;
        self.regs[1] ^= 1;
        self.r = if self.r & 1 == 0 { step } else { 1 };
        true
    }

    /// The last sector is done. The terminal count is not wired on a CPC: a command that reads
    /// up to EOT ends with the End of Cylinder flag (ST0=&40, ST1=&80), a scan with nothing found
    /// normally.
    fn end_of_cylinder(&mut self) {
        let after = if self.current_cmd.is_scan() {
            self.st2 |= st2::SN;
            SCAN_END_US
        } else {
            self.st1 |= st1::EN;
            if self.current_cmd.is_write() {
                WRITE_END_US
            } else {
                READ_END_US
            }
        };
        self.finish(self.xfer.data_end + after);
    }

    /// One sector's bytes have passed.
    pub(super) fn finish_sector(&mut self) {
        let (drive, head, index) = (drive_of(self.xfer.unit), self.xfer.head, self.xfer.sector);
        let data_end = self.xfer.data_end;
        let (writes, scans) = (self.current_cmd.is_write(), self.current_cmd.is_scan());
        // the last byte of a read may be left: nothing comes over it. A write misses it.
        if self.timing && writes && self.st & msr::RQM != 0 {
            self.xfer.overrun = true;
        }
        self.st &= !msr::RQM;
        self.next_byte_at = u64::MAX;

        let torn = std::mem::take(&mut self.xfer.torn);
        if torn {
            self.xfer.bad_data |= !writes;
        } else if writes {
            self.exec_data.resize(transfer_size(self.regs[2]), 0);
            self.store_written_sector(drive, head, index);
        } else if scans {
            self.compare_scanned_sector(drive, head, index);
        }
        if self.xfer.bad_data {
            self.st1 |= st1::DE;
            self.st2 |= st2::DD;
            if self.current_cmd != Cmd::ReadTrack {
                self.finish(data_end + READ_ERROR_US);
                return;
            }
        }
        if self.xfer.overrun {
            self.st1 |= st1::OR;
            self.finish(data_end + READ_ERROR_US);
            return;
        }
        if torn && !self.timing {
            self.ready_lost(self.now_us);
            return;
        }
        if scans && (self.xfer.scan_satisfied || self.xfer.other_mark) {
            if !self.xfer.scan_satisfied {
                self.st2 |= st2::SN;
            }
            self.finish(data_end + SCAN_HIT_US);
            return;
        }
        if self.xfer.other_mark {
            self.finish(data_end + READ_MARK_US);
            return;
        }
        if self.next_sector() {
            self.look(self.after_gap());
        } else {
            self.end_of_cylinder();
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

        let len = self.exec_data.len().min(sector.nominal_len());
        if sector.data.len() < len {
            sector.data.resize(len, 0);
        }
        sector.data[..len].copy_from_slice(&self.exec_data[..len]);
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

    /// End of a data command at `at_us`, when EXM falls: its result, the registers as they are.
    pub(super) fn finish(&mut self, at_us: u64) {
        self.finish_with(at_us, 0);
    }

    /// (`st0`: what else its ST0 says.)
    fn finish_with(&mut self, at_us: u64, st0: u8) {
        self.st0 = self.st0_unit_head() | st0;
        // Anything wrong in ST1/ST2 makes the termination abnormal: a control mark or what a scan
        // found is not.
        if self.st1 != 0 || self.st2 & !(st2::CM | st2::SH | st2::SN) != 0 {
            self.st0 |= st0::IC_ABNORMAL;
        }
        let result = self.registers();
        if self.timing {
            let st = self.st;
            self.at(at_us, Step::ExecutionEnds);
            self.give_result(at_us + RESULT_US, result);
            self.st = st;
        } else {
            self.give_result(at_us, result);
        }
    }

    /// The seven bytes of the result.
    fn registers(&self) -> Vec<u8> {
        let [c, h, n, _] = self.regs;
        vec![self.st0, self.st1, self.st2, c, h, self.r, n]
    }

    /// The unit and head bits every ST0 carries (the head of the side the command is on now).
    fn st0_unit_head(&self) -> u8 {
        self.xfer.unit as u8 | (self.xfer.head << 2)
    }
}

/// The byte of the gaps of a track.
const GAP_BYTE: u8 = 0x4e;

/// The medium recorded a CRC error in the ID of the sector, not in its data.
fn has_bad_id(sector: &Sector) -> bool {
    sector.st1 & flag::ST1_DATA_ERROR != 0 && sector.st2 & flag::ST2_DATA_ERROR_IN_DATA == 0
}
