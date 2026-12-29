//! FDC (NEC uPD765A/B) protocol tests, cross-checked against the datasheet
//! (doc/fdc.upd765ab.pdf): command/result byte layout, status register
//! bits, and the RQM/DIO handshake for a Read Data command end to end.

use bemu::fdc::{Fdc, FdcDrive};
use bemu::motherboard::MotherboardBuilder;
use bemu::z80::{HasValue, Reg16};
use cpclib_disc::builder::single_head_data_dsk;
use cpclib_disc::disc::Disc;
use cpclib_disc::edsk::Head;
use cpclib_disc::AnyDisc;

const RQM: u8 = 1 << 7;
const DIO: u8 = 1 << 6;

fn disk_with_known_sector() -> (AnyDisc, u8, u16) {
    let mut dsk = single_head_data_dsk();
    let sector_id = dsk
        .track_min_sector(Head::A, 0)
        .expect("track 0 must be formatted");
    let bytes = dsk
        .sector_read_bytes(Head::A, 0, sector_id)
        .expect("sector must exist");
    let mut content = vec![0u8; bytes.len()];
    for (i, b) in content.iter_mut().enumerate() {
        *b = (i % 256) as u8;
    }
    dsk.sector_write_bytes(Head::A, 0, sector_id, &content)
        .unwrap();
    (AnyDisc::Edsk(dsk), sector_id, content.len() as u16)
}

fn size_code_for_len(len: usize) -> u8 {
    let mut n = 0u8;
    let mut size = 128usize;
    while size < len {
        size <<= 1;
        n += 1;
    }
    n
}

#[test]
fn read_data_full_roundtrip() {
    let (disk, sector_id, sector_len) = disk_with_known_sector();
    let n = size_code_for_len(sector_len as usize);

    let mut fdc = Fdc::default();
    fdc.insert_disk(FdcDrive::A, Some(disk)).unwrap();
    fdc.set_motor(true);

    // Command phase: READ DATA (0x46, MFM), unit=0/head=0, C=0,H=0,R=sector_id,
    // N=size code, EOT=sector_id (stop after this one sector), GPL, DTL.
    let command = [0x46, 0x00, 0x00, 0x00, sector_id, n, sector_id, 0x2a, 0xff];
    for &byte in &command {
        assert!(
            fdc.read_status() & RQM != 0,
            "FDC should be ready to accept a command byte"
        );
        fdc.write_data(byte);
    }

    // Execution phase: FDC -> CPU (DIO=1), sector_len bytes to read.
    assert_eq!(fdc.read_status() & DIO, DIO);
    let mut received = Vec::new();
    for _ in 0..sector_len {
        assert!(fdc.read_status() & RQM != 0, "byte should be ready");
        received.push(fdc.read_data());
    }
    let expected: Vec<u8> = (0..sector_len).map(|i| (i as usize % 256) as u8).collect();
    assert_eq!(received, expected);

    // Result phase: ST0, ST1, ST2, C, H, R, N.
    let mut result = Vec::new();
    for _ in 0..7 {
        result.push(fdc.read_data());
    }
    // the terminal count is not wired on a CPC: a read ends on EOT with End of Cylinder
    assert_eq!(
        result[0], 0x40,
        "ST0 should report the abnormal termination of the end of cylinder"
    );
    assert_eq!(result[1], 0x80, "ST1 should report End of Cylinder only");
    assert_eq!(result[2], 0x00, "ST2 should report no error");
    assert_eq!(result[3], 0x00, "result C");
    assert_eq!(result[4], 0x00, "result H");
    assert_eq!(result[5], sector_id, "result R");
    assert_eq!(result[6], n, "result N");

    // Back to command phase, ready for a new command.
    assert_eq!(fdc.read_status(), RQM);
}

#[test]
fn read_data_sector_not_found_reports_no_data() {
    let (disk, sector_id, _len) = disk_with_known_sector();
    let missing_sector = sector_id.wrapping_add(200); // not present on the disk

    let mut fdc = Fdc::default();
    fdc.insert_disk(FdcDrive::A, Some(disk)).unwrap();
    fdc.set_motor(true);

    let command = [
        0x46,
        0x00,
        0x00,
        0x00,
        missing_sector,
        0x02,
        missing_sector,
        0x2a,
        0xff,
    ];
    for &byte in &command {
        fdc.write_data(byte);
    }

    let mut result = Vec::new();
    for _ in 0..7 {
        result.push(fdc.read_data());
    }
    assert_eq!(
        result[0] & 0xc0,
        0x40,
        "ST0 should report abnormal termination"
    );
    assert_eq!(result[1] & 0x04, 0x04, "ST1 ND (no data) bit should be set");
}

#[test]
fn read_data_without_disk_reports_not_ready() {
    let mut fdc = Fdc::default();
    fdc.set_motor(true);
    // No disk inserted at all.

    let command = [0x46, 0x00, 0x00, 0x00, 0x01, 0x02, 0x01, 0x2a, 0xff];
    for &byte in &command {
        fdc.write_data(byte);
    }

    let mut result = Vec::new();
    for _ in 0..7 {
        result.push(fdc.read_data());
    }
    assert_eq!(
        result[0] & 0x08,
        0x08,
        "ST0 NR (not ready) bit should be set"
    );
}

#[test]
fn seek_and_sense_interrupt_status() {
    let (disk, _, _) = disk_with_known_sector();
    let mut fdc = Fdc::default();
    fdc.insert_disk(FdcDrive::A, Some(disk)).unwrap();
    fdc.set_motor(true);
    drain_interrupts(&mut fdc); // the ready change caused by inserting the disc

    // SEEK to track 5, unit 0.
    for &byte in &[0x0f, 0x00, 0x05] {
        fdc.write_data(byte);
    }
    // Seek has no result phase: straight back to the command phase. The
    // completion is an *interrupt*, not a bit of the main status register
    // (its D0B-D3B only mean "seek in progress").
    assert_eq!(fdc.read_status(), RQM);

    // SENSE INTERRUPT STATUS clears the pending seek-end and reports it.
    fdc.write_data(0x08);
    let st0 = fdc.read_data();
    let pcn = fdc.read_data();
    assert_eq!(
        st0 & 0xe0,
        0x20,
        "ST0: normal termination with SE (seek end)"
    );
    assert_eq!(pcn, 5, "PCN should report the new track");

    // A second SIS with nothing pending reports invalid command, one byte.
    fdc.write_data(0x08);
    assert_eq!(fdc.read_data(), 0x80, "ST0 should report invalid command");
    assert_eq!(fdc.read_status(), RQM, "and that was the whole result");
}

#[test]
fn recalibrate_resets_track_to_zero() {
    let (disk, _, _) = disk_with_known_sector();
    let mut fdc = Fdc::default();
    fdc.insert_disk(FdcDrive::A, Some(disk)).unwrap();
    fdc.set_motor(true);
    drain_interrupts(&mut fdc);

    for &byte in &[0x0f, 0x00, 0x1f] {
        fdc.write_data(byte);
    }
    drain_interrupts(&mut fdc); // the seek end

    for &byte in &[0x07, 0x00] {
        fdc.write_data(byte);
    }
    assert_eq!(fdc.read_status(), RQM);

    fdc.write_data(0x08);
    let st0 = fdc.read_data();
    let pcn = fdc.read_data();
    assert_eq!(st0 & 0x20, 0x20, "ST0 SE bit should be set");
    assert_eq!(pcn, 0, "recalibrate should bring the head back to track 0");
}

#[test]
fn seek_on_an_empty_drive_ends_at_once_not_ready() {
    let mut fdc = Fdc::default();
    fdc.set_motor(true);
    for &byte in &[0x0f, 0x00, 0x05] {
        fdc.write_data(byte);
    }
    fdc.write_data(0x08);
    let st0 = fdc.read_data();
    // the READY line of a 3" drive follows its disc (READYTST on the user's 6128); a 3.5" one's is
    // wired up for ever, see `fdc_timing::a_35_inch_drive_forces_ready`
    assert_eq!(st0, 0x68, "seek end, not ready");
    assert_eq!(fdc.track(0), 0, "no step");
}

/// Sense Interrupt Status until it answers "invalid" (nothing pending),
/// exactly what AMSDOS does before trusting the chip's state.
fn drain_interrupts(fdc: &mut Fdc) {
    for _ in 0..8 {
        fdc.write_data(0x08);
        if fdc.read_data() == 0x80 {
            return;
        }
        fdc.read_data(); // PCN
    }
    panic!("interrupts keep coming");
}

#[test]
fn invalid_command_reports_st0_80() {
    let mut fdc = Fdc::default();
    fdc.set_motor(true);

    fdc.write_data(0x00);
    assert_eq!(fdc.read_data(), 0x80);
    // Back to command phase, ready for the next command.
    assert_eq!(fdc.read_status(), RQM);
}

#[test]
fn version_is_invalid_on_a_765a() {
    // 0x10 is a 765B command; the 765A answers ST0 = &80 (datasheet, Version)
    let mut fdc = Fdc::default();
    fdc.write_data(0x10);
    assert_eq!(fdc.read_data(), 0x80);
    assert_eq!(fdc.read_status(), RQM);
}

/// Same Read Data command as `read_data_full_roundtrip`, but driven
/// entirely through real `OUT`/`IN` Z80 instructions against the Motherboard,
/// to check the &FA7E/&FB7E/&FB7F address decode wired up in motherboard.rs
/// (not just the `Fdc` struct in isolation).
#[test]
fn motherboard_reads_disk_through_real_io_ports() {
    let (disk, sector_id, sector_len) = disk_with_known_sector();
    let n = size_code_for_len(sector_len as usize);

    let mut motherboard = MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .build();
    motherboard
        .fdc_mut()
        .insert_disk(FdcDrive::A, Some(disk))
        .unwrap();
    // the program below reads the bytes blindly, without waiting for RQM
    motherboard.fdc_mut().set_realistic_timing(false);

    let mut prog = Vec::new();
    let mut nb_instructions = 0usize;

    let mut emit_out = |prog: &mut Vec<u8>, port: u16, value: u8| {
        prog.extend_from_slice(&[0x01, (port & 0xff) as u8, (port >> 8) as u8]); // LD BC,port
        prog.extend_from_slice(&[0x3e, value]); // LD A,value
        prog.extend_from_slice(&[0xed, 0x79]); // OUT (C),A
        nb_instructions += 3;
    };
    emit_out(&mut prog, 0xfa7e, 1); // motor on
    for &b in &[0x46, 0x00, 0x00, 0x00, sector_id, n, sector_id, 0x2a, 0xff] {
        emit_out(&mut prog, 0xfb7f, b);
    }

    let result_buffer: u16 = 0x8000;
    let total = sector_len + 7;
    for i in 0..total {
        let dest = result_buffer + i;
        prog.extend_from_slice(&[0x01, 0x7f, 0xfb]); // LD BC,0xfb7f
        prog.extend_from_slice(&[0xed, 0x78]); // IN A,(C)
        prog.extend_from_slice(&[0x32, (dest & 0xff) as u8, (dest >> 8) as u8]); // LD (dest),A
        nb_instructions += 3;
    }
    prog.extend_from_slice(&[0x18, 0xfe]); // jr $ (never reached)

    motherboard.write_buffer(0x4000, &prog);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x4000);
    motherboard.cpu_mut().reg16_mut(Reg16::Sp).set(0x9000);

    for _ in 0..nb_instructions {
        motherboard.execute_next_opcode_no_video();
    }

    for i in 0..sector_len {
        assert_eq!(
            motherboard.read_byte(result_buffer + i),
            (i % 256) as u8,
            "data byte {i}"
        );
    }
    assert_eq!(
        motherboard.read_byte(result_buffer + sector_len),
        0x40,
        "ST0 (end of cylinder)"
    );
    assert_eq!(
        motherboard.read_byte(result_buffer + sector_len + 5),
        sector_id,
        "result R"
    );
}

const CB: u8 = 1 << 4;

#[test]
fn busy_bit_stays_set_for_the_whole_result_phase() {
    // AMSDOS reads a result "while CB is set": it stops after the first
    // byte if CB drops early, leaving the FDC stuck in its result phase
    // and ignoring every later command byte.
    let (disk, _, _) = disk_with_known_sector();
    let mut fdc = Fdc::default();
    fdc.insert_disk(FdcDrive::A, Some(disk)).unwrap();
    fdc.set_motor(true);

    // READ ID (MFM), unit 0 head 0: a 7 byte result
    fdc.write_data(0x4a);
    fdc.write_data(0x00);

    for remaining in (1..=7).rev() {
        assert_eq!(
            fdc.read_status() & (RQM | DIO | CB),
            RQM | DIO | CB,
            "{remaining} result byte(s) left: MSR must read RQM|DIO|CB (&D0)"
        );
        fdc.read_data();
    }

    // last byte read: back to the command phase, idle
    assert_eq!(fdc.read_status(), RQM);
}

#[test]
fn sense_interrupt_with_nothing_pending_answers_a_single_invalid_byte() {
    let mut fdc = Fdc::default();

    fdc.write_data(0x08);
    assert_eq!(fdc.read_status() & (RQM | DIO | CB), RQM | DIO | CB);
    assert_eq!(fdc.read_data(), 0x80, "ST0 = invalid command");

    // one byte only: the FDC is ready for a new command straight away
    assert_eq!(fdc.read_status(), RQM);
}

#[test]
fn commands_are_accepted_again_after_an_invalid_sense_interrupt() {
    // the desynchronised FDC used to swallow command bytes after this
    let mut fdc = Fdc::default();
    fdc.write_data(0x08);
    fdc.read_data();

    fdc.write_data(0x03); // SPECIFY
    assert_eq!(
        fdc.read_status() & (RQM | CB),
        RQM | CB,
        "command byte was not accepted"
    );
}

/// Open Tower Defense's loader (`trackload.asm`) tells a real FDC from an emulator: nine READ
/// IDs in a row, the MSR logged every 11 us while RQM is low, then the log is searched for
/// four-byte patterns. A NEC 765 shows `&10.. [&30] &70...&70 [&10] [&50] &D0` for each.
mod open_tower_defense {
    use super::*;

    /// The CPU's side, as the Z80 code spends it (1 us = 1 NOP on the CPC).
    struct Cpu<'a> {
        fdc: &'a mut Fdc,
        log: Vec<u8>,
    }

    impl Cpu<'_> {
        fn wait(&mut self, us: u64) {
            self.fdc.advance(us);
        }

        /// `in a,(c) : jp p,loop` until RQM.
        fn wait_ready(&mut self) {
            loop {
                self.wait(4);
                let ready = self.fdc.read_status() & RQM != 0;
                self.wait(3);
                if ready {
                    return;
                }
            }
        }

        /// `push_fdc`: the macro of the loader, called.
        fn push(&mut self, byte: u8) {
            self.wait(5); // call
            self.wait_ready();
            self.wait(4); // ld a,n : inc c
            self.wait(3);
            self.fdc.write_data(byte);
            self.wait(1 + 3); // dec c : ret
        }

        /// `.wait_ready1 inc hl : in a,(c) : ld (hl),a : jp p,.wait_ready1`
        fn log_until_ready(&mut self) {
            loop {
                self.wait(2 + 3);
                let msr = self.fdc.read_status();
                self.wait(1);
                self.log.push(msr);
                self.wait(2 + 3);
                if msr & RQM != 0 {
                    return;
                }
            }
        }

        fn get_result(&mut self) {
            self.wait(5 + 4 + 3); // call, push de,hl, ld d,7 : ld hl,n
            loop {
                self.wait_ready();
                let msr = self.fdc.read_status();
                self.wait(2 + 2);
                if msr & DIO == 0 {
                    break;
                }
                self.wait(1 + 3);
                self.fdc.read_data();
                self.wait(1 + 1 + 2 + 1 + 3);
            }
            self.wait(2 + 1 + 4 + 6 + 3); // count, pop, ret
        }
    }

    /// The loader's `Analyse_History`: how many times each pattern occurs in the log.
    fn count(log: &[u8], pattern: [u8; 4]) -> usize {
        log.windows(4).filter(|w| *w == pattern).count()
    }

    /// The loader's verdict: `Ok` for a real FDC, else what gave the emulator away.
    fn verdict(log: &[u8]) -> Result<(), String> {
        let c = |p| count(log, p);
        let check = |ok: bool, what: &str| if ok { Ok(()) } else { Err(what.to_owned()) };
        check(c([0x10; 4]) >= 32, "&10 x4 >= 32")?;
        check(c([0x70; 4]) >= 0x700, "&70 x4 >= &700")?;
        let length = log.len() - 1;
        check((0x3300..0x4300).contains(&length), &format!("log length {length:#x} in [&3300, &4300)"))?;
        let starts = [[0x10, 0x10, 0x70, 0x70], [0x10, 0x30, 0x70, 0x70]].map(c);
        check(starts.iter().all(|&n| n < 10) && starts.iter().sum::<usize>() == 9, "nine starts")?;
        let ends = [
            [0x70, 0x10, 0x10, 0xd0],
            [0x70, 0x10, 0x50, 0xd0],
            [0x70, 0x70, 0x10, 0xd0],
        ]
        .map(c);
        check(ends.iter().all(|&n| n < 10) && ends.iter().sum::<usize>() == 9, "nine ends")?;
        check(c([0x50; 4]) == 0, "no &50 x4")?;
        check(c([0x30; 4]) == 0, "no &30 x4")
    }

    /// The boot sector (`cpm_bootstrap.asm`) reads four sectors of track 0 (the second to the
    /// fifth) and jumps to the loader, which starts its READ IDs at once: where the disc is then
    /// is set by that read.
    fn run_loader(start_us: u64) -> Vec<u8> {
        let (disk, first, _) = disk_with_known_sector();
        let mut fdc = Fdc::default();
        fdc.set_realistic_timing(true);
        fdc.insert_disk(FdcDrive::A, Some(disk)).unwrap();
        fdc.set_motor(true);
        fdc.advance(2_000_000 + start_us);
        let mut cpu = Cpu { fdc: &mut fdc, log: Vec::new() };
        let (r, eot) = (first + 1, first + 4);
        for byte in [0x46, 0, 0, 0, r, 2, eot, 0x4f, 0xff] {
            cpu.push(byte);
        }
        loop {
            cpu.wait_ready();
            if cpu.fdc.read_status() & 0x20 == 0 {
                break;
            }
            cpu.fdc.read_data();
            cpu.wait(5);
        }
        assert_eq!(cpu.fdc.read_data() & 0xc0, 0x40, "the boot sector read ends on EOT");
        cpu.get_result();
        cpu.wait(40); // the result checks, jp #B800 and the loader's first instructions
        cpu.log.clear();
        for _ in 0..9 {
            cpu.push(0x4a); // READ ID
            cpu.wait_ready();
            cpu.push(0x00); // drive 0
            cpu.log_until_ready();
            cpu.get_result();
            cpu.wait(1 + 3); // dec e : jr nz
        }
        cpu.log
    }

    #[test]
    fn the_loader_takes_the_fdc_for_a_real_one() {
        // wherever the disc was when the boot sector began its read
        for start_us in (0..200_000).step_by(3_331) {
            let log = run_loader(start_us);
            if let Err(what) = verdict(&log) {
                panic!("detected as an emulator, booted at {start_us} us: {what}");
            }
        }
    }

    #[test]
    fn each_read_id_shows_the_phases_of_a_real_chip() {
        let log = run_loader(0);
        let first = &log[..=log.iter().position(|&msr| msr & RQM != 0).unwrap()];
        let phases: Vec<u8> = first.iter().fold(Vec::new(), |mut phases, &msr| {
            if phases.last() != Some(&msr) {
                phases.push(msr);
            }
            phases
        });
        assert_eq!(phases, [0x10, 0x70, 0x10, 0xd0], "{first:02x?}");
    }
}

/// A snapshot without bemu's own data (WinAPE's, ACE's, an older bemu's) taken while a program uses
/// the disc: it goes on reading where the head was, with no seek, the motor on.
#[test]
fn a_foreign_snapshot_goes_on_reading_the_disc() {
    use bemu::fdc::FdcDrive;
    use bemu::motherboard::MotherboardBuilder;
    let machine = || {
        let mut mb = MotherboardBuilder::default().build();
        mb.fdc_mut().set_realistic_timing(true);
        let mut disc = bemu::disc_image::DiscImage::formatted_data();
        disc.track_mut(0, 20).unwrap().sectors[0].data.fill(0x5a);
        mb.insert_disc(FdcDrive::A, Some(disc));
        mb
    };
    let run = |mb: &mut bemu::motherboard::Motherboard, us: usize| {
        let end = mb.t_state_counter().value() + us * 4;
        while mb.t_state_counter().value() < end {
            mb.tick();
        }
    };
    let mut before = machine();
    before.fdc_mut().set_motor(true);
    run(&mut before, 700_000);
    for byte in [0x0f, 0, 20] {
        before.fdc_mut().write_data(byte);
        run(&mut before, 100);
    }
    run(&mut before, 400_000);
    assert_eq!((before.fdc().track(0), before.fdc().motor()), (20, true));
    // (without the chunk that holds bemu's whole state)
    let mut snapshot = bemu::snapshot::save_sna_bytes(&before).unwrap();
    let at = snapshot.windows(4).position(|name| name == b"BEMU").unwrap();
    snapshot[at..at + 4].copy_from_slice(b"XXXX");
    let mut after = machine();
    // (which was in the middle of something else)
    after.fdc_mut().write_data(0x46);
    bemu::snapshot::load_sna_bytes(&mut after, &snapshot).unwrap();
    assert_eq!((after.fdc().track(0), after.fdc().motor()), (20, true));
    let id = [20, 0, 0xc1, 2];
    for byte in [&[0x46, 0][..], &id, &[0xc1, 0x2a, 0xff]].concat() {
        after.fdc_mut().write_data(byte);
        run(&mut after, 100);
    }
    let end = after.t_state_counter().value() + 4 * 500_000;
    while after.fdc_mut().read_status() & 0x80 == 0 && after.t_state_counter().value() < end {
        run(&mut after, 1);
    }
    assert_eq!((after.fdc_mut().read_status() & 0xf0, after.fdc_mut().read_data()), (0xf0, 0x5a), "the sector's data");
}

/// The heads' moves, told to who hears the drives.
#[test]
fn the_moves_of_the_head_are_told() {
    use bemu::fdc::{DriveKind, HeadMove};
    let mut fdc = Fdc::default();
    fdc.set_realistic_timing(true);
    fdc.insert_disk(FdcDrive::A, Some(disk_with_known_sector().0)).unwrap();
    fdc.set_motor(true);
    fdc.advance(1_000_000); // (a drive that is not ready does not step)
    // (blindly: longer than a round of the drives, which delays a command)
    const BYTE_US: u64 = 250;
    let say = |fdc: &mut Fdc, bytes: &[u8]| {
        for &byte in bytes {
            fdc.write_data(byte);
            fdc.advance(BYTE_US);
        }
    };
    let seek = |fdc: &mut Fdc, track: u8| {
        say(fdc, &[0x0f, 0, track]);
        fdc.advance(500_000);
        // (SENSE INTERRUPT until there is none: the seek is over)
        for _ in 0..8 {
            say(fdc, &[0x08]);
            let last = fdc.read_data() == 0x80;
            fdc.advance(BYTE_US);
            if last {
                break;
            }
            fdc.read_data();
            fdc.advance(BYTE_US);
        }
        assert_eq!(fdc.track(0), track);
        fdc.take_head_moves()
    };
    assert_eq!(seek(&mut fdc, 5), [], "nobody listens");
    fdc.watch_head_moves(true);
    let at_us = fdc.time_us() + 2 * BYTE_US;
    assert_eq!(seek(&mut fdc, 25), [HeadMove { at_us, steps: 20, inwards: true, step_us: 12_288 }]);
    assert_eq!(seek(&mut fdc, 25), [], "it is there");
    let moves = seek(&mut fdc, 0);
    assert_eq!((moves.len(), moves[0].steps, moves[0].inwards), (1, 25, false));
    assert!(fdc.motor_heard());
    // a Gotek is silent; so is a drive B with no disc
    fdc.set_drive_kind(FdcDrive::A, DriveKind::Gotek);
    assert_eq!(seek(&mut fdc, 10), []);
    assert!(fdc.motor() && !fdc.motor_heard());
}
