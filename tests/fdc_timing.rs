//! The FDC microsecond by microsecond: how long it takes over each part of a command, its round
//! of the drives, what a command does to a seek under way. The figures are those of Roudoudou's
//! study of the CPC's FDC (measured on CPCs, or read in the chip's microcode).

use bemu::disc_image::{flag, DiscImage, Sector, Track};
use bemu::fdc::{DriveKind, Fdc, FdcDrive};

const RQM: u8 = 0x80;
const EXM: u8 = 0x20;
const CB: u8 = 0x10;
const TICK: u64 = 2048;
/// A turn of the disc of the user's 6128 (ROTATION).
const TURN: u64 = 204_660;

/// Track `c` of a DATA disc: nine sectors of 512 bytes from &C1, H as `h` says.
fn data_track(track: u8, h: u8) -> Track {
    let sectors = (0..9).map(|r| Sector::new(track, h, 0xc1 + r, 2, r)).collect();
    Track { track, head: 0, gap3: 0x4e, filler: 0xe5, sectors }
}

fn disc() -> DiscImage {
    let mut image = DiscImage::new(80, 1);
    for track in 0..80 {
        image.set_track(0, track, data_track(track, 0)).unwrap();
    }
    image
}

/// An FDC with a disc in both drives, their motors at speed, nothing pending.
fn ready() -> Fdc {
    let mut fdc = Fdc::default();
    fdc.set_realistic_timing(true);
    for drive in [FdcDrive::A, FdcDrive::B] {
        fdc.insert_image(drive, Some(disc()));
    }
    fdc.set_motor(true);
    fdc.advance(3_000_000);
    while sense(&mut fdc)[0] != 0x80 {}
    after_round(&mut fdc);
    fdc
}

/// Just after a round of the drives: 1.9 ms with none.
fn after_round(fdc: &mut Fdc) {
    let at = fdc.time_us();
    fdc.advance((at / TICK + 1) * TICK + 140 - at);
}

/// How long until `found` in the status.
fn until(fdc: &mut Fdc, what: &str, found: impl Fn(u8) -> bool) -> u64 {
    let start = fdc.time_us();
    while !found(fdc.read_status()) {
        assert!(fdc.time_us() - start < 3_000_000, "never {what}: status {:02X}", fdc.read_status());
        fdc.advance(1);
    }
    fdc.time_us() - start
}

fn send(fdc: &mut Fdc, bytes: &[u8]) {
    for &byte in bytes {
        until(fdc, "ready for a byte", |st| st & 0xc0 == RQM);
        fdc.write_data(byte);
    }
}

/// The result, its data read as they come first; the bytes of the execution.
fn finish(fdc: &mut Fdc) -> (Vec<u8>, Vec<u8>) {
    let (mut data, mut result) = (vec![], vec![]);
    loop {
        until(fdc, "ready", |st| st & RQM != 0);
        match fdc.read_status() & 0xf0 {
            0xf0 => data.push(fdc.read_data()),
            0xd0 => result.push(fdc.read_data()),
            0xb0 => fdc.write_data(0),
            _ => {
                until(fdc, "idle", |st| st & CB == 0);
                return (data, result);
            }
        }
    }
}

fn sense(fdc: &mut Fdc) -> Vec<u8> {
    send(fdc, &[0x08]);
    finish(fdc).1
}

fn read_sector(fdc: &mut Fdc, unit: u8, chrn: [u8; 4], eot: u8) -> (Vec<u8>, Vec<u8>) {
    let [c, h, r, n] = chrn;
    send(fdc, &[0x46, unit, c, h, r, n, eot, 0x2a, 0xff]);
    finish(fdc)
}

/// Wait for the end of the seek of `unit`: its cylinder.
fn seek_ended(fdc: &mut Fdc, unit: u8) -> (u8, u8) {
    for _ in 0..3000 {
        if let [st0, track] = sense(fdc)[..] {
            if st0 & 0x20 != 0 && st0 & 3 == unit {
                return (st0, track);
            }
        }
        fdc.advance(500);
    }
    panic!("the seek never ends");
}

/// The first parameter is asked for later when the chip compares the command with more codes.
#[test]
fn each_command_asks_for_its_first_parameter_in_its_time() {
    let times = [
        (0x03, 16), (0x0f, 28), (0x07, 32), (0x04, 38), (0x46, 52), (0x4c, 56), (0x45, 60), (0x49, 64),
        (0x42, 68), (0x51, 72), (0x59, 78), (0x5d, 84), (0x4a, 86), (0x4d, 90), (0x10, 98), (0x08, 60),
    ];
    for (command, expected) in times {
        let mut fdc = ready();
        fdc.write_data(command);
        assert_eq!(fdc.read_status() & 0xf0, 0, "RQM falls at once");
        let cb = until(&mut fdc, "busy", |st| st & CB != 0);
        assert!((6..=10).contains(&cb), "{command:02X}: CB after {cb}");
        let after = cb + until(&mut fdc, "RQM", |st| st & RQM != 0);
        assert!((expected..expected + 4).contains(&after), "{command:02X}: {after} us, not {expected}");
    }
}

/// Dragon Ninja and Chase H.Q. look at the status 9 and 16 us after the last result: CB must be seen
/// once, and be gone the second time.
#[test]
fn the_end_of_a_command_shows_ready_and_busy_for_4_us() {
    let mut fdc = ready();
    send(&mut fdc, &[0x46, 0, 0, 0, 0xc1, 2, 0xc1, 0x2a, 0xff]);
    for _ in 0..512 {
        until(&mut fdc, "a byte", |st| st & 0xf0 == 0xf0);
        fdc.read_data();
    }
    for byte in 0..7 {
        until(&mut fdc, "a result", |st| st & 0xf0 == 0xd0);
        let read_at = fdc.time_us();
        fdc.read_data();
        if byte < 6 {
            let gap = until(&mut fdc, "a result", |st| st & RQM != 0);
            let expected = [18, 16, 14, 14, 14, 14][byte];
            assert!((expected..expected + 4).contains(&gap), "result {byte}: {gap}");
        } else {
            assert_eq!(fdc.read_status() & 0xf0, CB);
            until(&mut fdc, "RQM", |st| st & 0xf0 == RQM | CB);
            let window = fdc.time_us() - read_at;
            assert!((8..12).contains(&window), "{window}");
            assert_eq!(until(&mut fdc, "idle", |st| st & CB == 0), 4);
        }
    }
}

/// A byte written before the chip took the last one replaces it (Big Cheese 2's level meter).
#[test]
fn a_command_written_twice_in_4_us_is_the_second_one() {
    let mut fdc = ready();
    fdc.start_command_log();
    fdc.write_data(0x7f);
    fdc.advance(4);
    fdc.write_data(0x10);
    assert_eq!(finish(&mut fdc).1, [0x80]);
    assert_eq!(fdc.command_log()[0].command, [0x10]);
}

/// It never reads the results either: the chip only sees that its register is used, a write takes
/// the byte it gives.
#[test]
fn a_write_takes_the_result_that_waits() {
    let mut fdc = ready();
    fdc.start_command_log();
    // Big Cheese 2's loop: &7F, the level 4 us later, again after 24 us
    for _ in 0..16 {
        fdc.write_data(0x7f);
        fdc.advance(4);
        fdc.write_data(0x01);
        fdc.advance(20);
    }
    fdc.advance(200);
    let commands: Vec<_> = fdc.command_log().iter().map(|record| record.command.clone()).collect();
    assert!(commands.len() >= 3 && commands.iter().all(|command| *command == [0x01]), "{commands:02x?}");
}

/// The level meter itself: a level of 2 (a loud note) is Read Track, on the drive 2 (A again): its
/// motor off it fails at once, and as the last results are not read the chip stays there, drive A's LED
/// lit until the next frame. The levels 0 and 1 are invalid commands: it is dark.
#[test]
fn big_cheese_2_lights_the_led_on_the_loud_notes() {
    let mut fdc = ready();
    fdc.set_motor(false);
    let frame = |fdc: &mut Fdc, level: u8| {
        let (from, lit) = (fdc.time_us(), fdc.led_us(0));
        for _ in 0..16 {
            fdc.write_data(0x7f);
            fdc.advance(4);
            fdc.write_data(level);
            fdc.advance(20);
        }
        fdc.advance(19_968 - 16 * 24);
        (fdc.led_us(0) - lit) as f64 / (fdc.time_us() - from) as f64
    };
    for (level, lit) in [(1, false), (2, true), (1, false), (0, false), (2, true)] {
        // (the first frame of a level ends the commands of the last one)
        frame(&mut fdc, level);
        for _ in 0..5 {
            let share = frame(&mut fdc, level);
            assert!(if lit { share > 0.9 } else { share < 0.05 }, "level {level}: {share}");
        }
    }
}

/// Invalid commands hold the round of the drives as many ticks as their number: a burst after a
/// command on drive A keeps it selected, its LED lit.
#[test]
fn the_led_follows_the_drive_the_chip_selects() {
    let share = |fdc: &mut Fdc, command: Option<u8>| {
        send(fdc, &[0x04, 0]);
        finish(fdc);
        let (from, a, b) = (fdc.time_us(), fdc.led_us(0), fdc.led_us(1));
        for _ in 0..50 {
            if let Some(command) = command {
                send(fdc, &[command]);
                finish(fdc);
            }
            fdc.advance(20_000);
        }
        let time = (fdc.time_us() - from) as f64;
        ((fdc.led_us(0) - a) as f64 / time, (fdc.led_us(1) - b) as f64 / time)
    };
    let mut fdc = ready();
    let (a, b) = share(&mut fdc, None);
    assert!((0.02..0.04).contains(&a) && b > 0.95, "at rest {a} {b}");
    let (a, _) = share(&mut fdc, Some(0x10));
    assert!(a > 0.99, "&10 {a}");
    let (a, _) = share(&mut fdc, Some(0x00));
    assert!(a < 0.05, "&00 {a}");
    let (a, _) = share(&mut fdc, Some(0x1f));
    assert!(a > 0.99, "&1F {a}");
    // the motor is not in it: Big Cheese 2 makes a level meter of the LED with the motor off
    fdc.set_motor(false);
    let (a, _) = share(&mut fdc, Some(0x1f));
    assert!(a > 0.99, "motor off {a}");
}

/// RQM falls at once, but a round of the drives under way delays the command.
#[test]
fn a_command_waits_for_the_round_of_the_drives() {
    let mut fdc = ready();
    fdc.advance(TICK - 140);
    fdc.advance(4);
    fdc.write_data(0x04);
    assert_eq!(fdc.read_status(), 0);
    let cb = until(&mut fdc, "busy", |st| st & CB != 0);
    assert!((130..=140).contains(&cb), "{cb}");
}

/// The execution ends 148 us after the last byte is there; its loop may leave that byte.
#[test]
fn a_read_ends_after_the_crc_whatever_the_last_byte() {
    for taken in [512, 511] {
        let mut fdc = ready();
        send(&mut fdc, &[0x46, 0, 0, 0, 0xc1, 2, 0xc1, 0x2a, 0xff]);
        let mut last = 0;
        for byte in 0..512 {
            until(&mut fdc, "a byte", |st| st & 0xf0 == 0xf0);
            last = fdc.time_us();
            if byte < taken {
                fdc.read_data();
            }
        }
        until(&mut fdc, "the end of the execution", |st| st & EXM == 0);
        assert_eq!(fdc.time_us() - last, 148);
        assert_eq!(until(&mut fdc, "the result", |st| st & RQM != 0), 18);
        assert_eq!(finish(&mut fdc).1[..3], [0x40, 0x80, 0], "{taken} bytes taken");
    }
}

/// A byte left behind is an overrun, told at the end of the sector.
#[test]
fn a_byte_not_taken_in_time_is_an_overrun() {
    let mut fdc = ready();
    send(&mut fdc, &[0x46, 0, 0, 0, 0xc1, 2, 0xc1, 0x2a, 0xff]);
    until(&mut fdc, "a byte", |st| st & 0xf0 == 0xf0);
    let first = fdc.time_us();
    fdc.advance(100);
    fdc.read_data();
    let (data, result) = finish(&mut fdc);
    assert_eq!(result[..3], [0x40, 0x10, 0]);
    assert!(data.len() > 500 && fdc.time_us() - first > 511 * 32);
}

/// Sectors of 128 bytes: 80 are given, whatever DTL.
#[test]
fn a_sector_of_size_0_gives_80_bytes() {
    let mut image = DiscImage::new(1, 1);
    let sectors = vec![Sector::new(0, 0, 1, 0, 7)];
    image.set_track(0, 0, Track { track: 0, head: 0, gap3: 0x4e, filler: 0xe5, sectors }).unwrap();
    let mut fdc = ready();
    fdc.insert_image(FdcDrive::A, Some(image));
    fdc.advance(1_000_000);
    let (data, result) = read_sector(&mut fdc, 0, [0, 0, 1, 0], 1);
    assert_eq!((data.len(), &result[..3]), (80, &[0x40, 0x80, 0][..]));
}

#[test]
fn a_protected_or_missing_disc_is_refused_in_its_time() {
    let mut fdc = ready();
    fdc.set_write_protected(FdcDrive::A, true);
    send(&mut fdc, &[0x45, 0, 0, 0, 0xc1, 2, 0xc1, 0x2a, 0xff]);
    let after = until(&mut fdc, "a result", |st| st & RQM != 0);
    assert!((86..88).contains(&after), "{after}");
    assert_eq!(finish(&mut fdc).1[..3], [0x40, 0x02, 0]);

    fdc.insert_image(FdcDrive::A, None);
    send(&mut fdc, &[0x04, 0]);
    assert_eq!(finish(&mut fdc).1, [0x58], "no disc: protected, two-sided, track 0");
    for (command, expected) in [(&[0x46, 0, 0, 0, 0xc1, 2, 0xc1, 0x2a, 0xff][..], 60), (&[0x4a, 0], 80)] {
        send(&mut fdc, command);
        let after = until(&mut fdc, "a result", |st| st & RQM != 0);
        assert!((expected..expected + 2).contains(&after), "{after}");
        assert_eq!(finish(&mut fdc).1[0], 0x48);
    }
}

/// A 3.5" drive forces READY on both drives: nothing ends a search on a disc that does not turn.
#[test]
fn a_35_inch_drive_forces_ready() {
    let mut fdc = ready();
    fdc.set_drive_kind(FdcDrive::B, DriveKind::ThreeAndHalfInch);
    fdc.set_motor(false);
    send(&mut fdc, &[0x4a, 0]);
    until(&mut fdc, "the execution", |st| st & EXM != 0);
    fdc.advance(2_000_000);
    assert_eq!(fdc.read_status() & 0xf0, 0x70, "it never ends");
    fdc.set_motor(true);
    assert_eq!(finish(&mut fdc).1[..4], [0, 0, 0, 0], "the disc turns: an ID passes");
}

/// The search is given up at the second index hole: from one to two turns.
#[test]
fn a_search_is_given_up_at_the_second_index_hole() {
    for wait in [0, 70_000, 140_000] {
        let mut fdc = ready();
        fdc.advance(wait);
        let start = fdc.time_us();
        let (_, result) = read_sector(&mut fdc, 0, [0, 0, 1, 2], 1);
        assert_eq!(result[..3], [0x40, 0x04, 0]);
        let took = fdc.time_us() - start;
        assert!((TURN..2 * TURN + 6_000).contains(&took), "{took}");
    }
}

#[test]
fn a_seek_steps_every_12_ms_and_ends_a_step_later() {
    let mut fdc = ready();
    let start = fdc.time_us();
    send(&mut fdc, &[0x0f, 0, 10]);
    let mut steps = vec![];
    let mut track = 0;
    while track < 10 {
        fdc.advance(1);
        if fdc.track(0) != track {
            track = fdc.track(0);
            steps.push(fdc.time_us() - start);
        }
    }
    for pair in steps.windows(2) {
        assert_eq!(pair[1] - pair[0], 6 * TICK);
    }
    assert_eq!(fdc.read_status() & 1, 1);
    assert_eq!(seek_ended(&mut fdc, 0), (0x20, 10));
    let after = fdc.time_us() - start - steps[9];
    assert!((6 * TICK..6 * TICK + 700).contains(&after), "{after}");
    assert_eq!(fdc.read_status() & 1, 0);
}

/// 77 steps at most: a head on track 79 needs a second Recalibrate.
#[test]
fn a_recalibrate_gives_up_after_77_steps() {
    let mut fdc = ready();
    fdc.set_drive_kind(FdcDrive::B, DriveKind::ThreeAndHalfInch);
    fdc.insert_image(FdcDrive::B, Some(disc()));
    send(&mut fdc, &[0x0f, 1, 79]);
    assert_eq!(seek_ended(&mut fdc, 1), (0x21, 79));
    send(&mut fdc, &[0x07, 1]);
    assert_eq!(seek_ended(&mut fdc, 1), (0x71, 0));
    assert_eq!(fdc.track(1), 2);
    send(&mut fdc, &[0x07, 1]);
    assert_eq!(seek_ended(&mut fdc, 1), (0x21, 0));
}

// ---- A data command before the end of a seek is told ----

/// The registers of C, H, N and EOT are those of the four units' targets.
#[test]
fn a_read_before_sense_interrupt_sends_the_head_elsewhere() {
    // the same track: it goes unnoticed
    let mut fdc = ready();
    send(&mut fdc, &[0x0f, 0, 5]);
    fdc.advance(200_000);
    read_sector(&mut fdc, 0, [5, 0, 0xc1, 2], 0xc1);
    assert_eq!(sense(&mut fdc), [0x80], "the end of the seek is lost");
    assert_eq!(seek_ended(&mut fdc, 0), (0x20, 5));

    // drive B: H is its target
    let mut fdc = ready();
    send(&mut fdc, &[0x0f, 1, 5]);
    fdc.advance(200_000);
    let (_, result) = read_sector(&mut fdc, 1, [5, 0, 0xc1, 2], 0xc1);
    assert_eq!(result[..3], [0x41, 0x80, 0], "the read is good");
    let end = fdc.time_us();
    while fdc.track(1) == 5 {
        fdc.advance(10);
    }
    let first_step = fdc.time_us() - end;
    assert!((61_000..68_000).contains(&first_step), "65 ms, not {first_step}");
    assert_eq!(seek_ended(&mut fdc, 1), (0x21, 0));
}

#[test]
fn a_read_changes_the_target_of_another_drives_seek() {
    let mut fdc = ready();
    send(&mut fdc, &[0x0f, 0, 60]);
    fdc.advance(100_000);
    read_sector(&mut fdc, 1, [3, 0, 0xc1, 2], 0xc1);
    assert_eq!(seek_ended(&mut fdc, 0), (0x20, 3));
}

#[test]
fn a_read_during_a_recalibrate_changes_the_steps_left() {
    let mut fdc = ready();
    send(&mut fdc, &[0x0f, 0, 39]);
    seek_ended(&mut fdc, 0);
    // C = 0: no step left, it fails at once
    send(&mut fdc, &[0x07, 0]);
    fdc.advance(60_000);
    read_sector(&mut fdc, 0, [0, 0, 0xc1, 2], 0xc1);
    assert_eq!(seek_ended(&mut fdc, 0).0, 0x70);
    assert!(fdc.track(0) > 30);
    // over, not told, C = 5: the read fails, the head goes to track 5 and the next one is good
    send(&mut fdc, &[0x07, 0]);
    fdc.advance(1_000_000);
    assert_eq!(fdc.track(0), 0);
    assert_eq!(read_sector(&mut fdc, 0, [5, 0, 0xc1, 2], 0xc1).1[0], 0x40);
    fdc.advance(300_000);
    assert_eq!(fdc.track(0), 5);
    assert_eq!(read_sector(&mut fdc, 0, [5, 0, 0xc1, 2], 0xc1).1[1], 0x80);
}

/// The format goes on until the index hole that follows the last ID, and a track too long loses
/// its first sectors.
#[test]
fn a_format_lasts_until_the_index_hole() {
    for (count, gap, kept) in [(9u8, 0x52u8, 9usize), (11, 0x52, 9)] {
        let mut fdc = ready();
        send(&mut fdc, &[0x4d, 0, 2, count, gap, 0xe5]);
        until(&mut fdc, "the execution", |st| st & EXM != 0);
        let mut first = 0;
        for r in 1..=count {
            for byte in [0, 0, r, 2] {
                until(&mut fdc, "a byte wanted", |st| st & 0xf0 == 0xb0);
                if first == 0 {
                    first = fdc.time_us();
                }
                fdc.write_data(byte);
            }
        }
        until(&mut fdc, "the end", |st| st & EXM == 0);
        let took = fdc.time_us() - first;
        let turns = if count == 9 { 1 } else { 2 };
        // (C is wanted 14 bytes after the first sector begins)
        let expected = turns * TURN - (146 + 14) * 32;
        assert!(took.abs_diff(expected) < 400, "{count} sectors: {took}, not {expected}");
        assert_eq!(finish(&mut fdc).1, [0, 0, 0, 0, 4, count, 2]);
        let sectors = &fdc.image(FdcDrive::A).unwrap().track(0, 0).unwrap().sectors;
        assert!(sectors.len() <= kept, "{} sectors of {count}", sectors.len());
        if count == 9 {
            assert_eq!(sectors.len(), 9);
        }
    }
}

/// An ID with a bad CRC is not one for Read ID; for a read it is a data error in the ID.
#[test]
fn an_id_with_a_bad_crc_passes_unseen() {
    let mut image = DiscImage::new(1, 1);
    let mut track = data_track(0, 0);
    for sector in &mut track.sectors[1..] {
        sector.st1 = flag::ST1_DATA_ERROR;
    }
    image.set_track(0, 0, track).unwrap();
    let mut fdc = ready();
    fdc.insert_image(FdcDrive::A, Some(image));
    fdc.advance(1_000_000);
    for _ in 0..4 {
        send(&mut fdc, &[0x4a, 0]);
        assert_eq!(finish(&mut fdc).1, [0, 0, 0, 0, 0, 0xc1, 2]);
        fdc.advance(33_000);
    }
    assert_eq!(read_sector(&mut fdc, 0, [0, 0, 0xc2, 2], 0xc2).1[..3], [0x40, 0x20, 0]);
}

// ---- The disc leaves, or the motor stops, during a command ----

/// Sectors &C1-&C9 of 512 bytes of `byte`.
fn disc_of(byte: u8) -> DiscImage {
    let mut image = disc();
    let mut track = data_track(0, 0);
    track.sectors.iter_mut().for_each(|sector| sector.data = vec![byte; 512]);
    image.set_track(0, 0, track).unwrap();
    image
}

/// The first byte of each sector of track 0.
fn written(disc: &DiscImage) -> Vec<u8> {
    disc.track(0, 0).unwrap().sectors.iter().map(|sector| sector.data[0]).collect()
}

/// `command` on a disc of &11, `happens` once `bytes` bytes went through (&77 those written); the
/// bytes read, and the result, None if the command does not end.
fn interrupted(kind: DriveKind, command: &[u8], bytes: usize, happens: impl Fn(&mut Fdc)) -> (Fdc, Vec<u8>, Option<Vec<u8>>) {
    let mut fdc = ready();
    fdc.set_drive_kind(FdcDrive::A, kind);
    fdc.insert_image(FdcDrive::A, Some(disc_of(0x11)));
    fdc.advance(1_000_000);
    while sense(&mut fdc)[0] != 0x80 {}
    send(&mut fdc, command);
    let (mut data, mut result, mut count) = (vec![], vec![], 0);
    let mut happens = Some(happens);
    if bytes == 0 {
        until(&mut fdc, "the execution", |st| st & EXM != 0);
    }
    for _ in 0..2_000_000 {
        if count >= bytes {
            if let Some(happens) = happens.take() {
                happens(&mut fdc);
            }
        }
        match fdc.read_status() & 0xf0 {
            0xf0 => data.push(fdc.read_data()),
            0xb0 => fdc.write_data(0x77),
            0xd0 => {
                result.push(fdc.read_data());
                if result.len() == 7 {
                    return (fdc, data, Some(result));
                }
            }
            _ => {
                fdc.advance(1);
                continue;
            }
        }
        count += 1;
    }
    (fdc, data, None)
}

const READ: [u8; 9] = [0x46, 0, 0, 0, 0xc1, 2, 0xc9, 0x2a, 0xff];
const WRITE: [u8; 9] = [0x45, 0, 0, 0, 0xc1, 2, 0xc3, 0x2a, 0xff];
const FORMAT: [u8; 6] = [0x4d, 0, 2, 9, 0x4e, 0xe5];
const THREE: DriveKind = DriveKind::ThreeInch;
const THREE_AND_HALF: DriveKind = DriveKind::ThreeAndHalfInch;

fn eject(fdc: &mut Fdc) {
    fdc.insert_image(FdcDrive::A, None);
}

fn swap(fdc: &mut Fdc) {
    fdc.insert_image(FdcDrive::A, Some(disc_of(0x22)));
}

/// The chip does not look at READY while the bytes of a sector pass: its CRC is bad.
#[test]
fn a_disc_that_leaves_during_a_sector_read_gives_a_bad_crc() {
    for happens in [eject, swap] {
        let (_, data, result) = interrupted(THREE, &READ, 700, happens);
        assert_eq!(data.len(), 1024);
        assert!(data[..700].iter().all(|&byte| byte == 0x11));
        assert!(!data.contains(&0x22), "nothing of the other disc");
        assert_eq!(result.unwrap(), [0x40, 0x20, 0x20, 0, 0, 0xc2, 2]);
    }
}

/// It looks at it as it searches for an ID (1A2).
#[test]
fn a_disc_that_leaves_during_a_search_is_not_ready() {
    for command in [&READ[..], &[0x4a, 0]] {
        let (_, data, result) = interrupted(THREE, command, 0, eject);
        assert!(data.is_empty());
        assert_eq!(result.unwrap()[..3], [0x48, 0, 0]);
    }
}

#[test]
fn a_disc_put_in_during_a_write_is_left_as_it_is() {
    let (fdc, _, result) = interrupted(THREE, &WRITE, 700, swap);
    assert_eq!(result.unwrap()[..6], [0x48, 0, 0, 0, 0, 0xc3]);
    assert_eq!(written(fdc.image(FdcDrive::A).unwrap()), [0x22; 9]);
    assert!(!fdc.is_modified(FdcDrive::A));

    let (fdc, _, result) = interrupted(THREE, &FORMAT, 10, swap);
    assert_eq!(result.unwrap()[..3], [0, 0, 0], "the index hole of the new disc ends it");
    assert_eq!(written(fdc.image(FdcDrive::A).unwrap()), [0x22; 9]);
}

/// No index hole, and nothing else is looked at.
#[test]
fn a_format_does_not_end_without_its_disc() {
    for bytes in [0, 10, 36] {
        let (mut fdc, _, result) = interrupted(THREE, &FORMAT, bytes, eject);
        assert_eq!(result, None);
        assert_eq!(fdc.read_status() & 0x70, 0x30);
        swap(&mut fdc);
        let (_, result) = finish(&mut fdc);
        assert_eq!(result[0], 0, "until a disc turns there");
    }
}

/// The sector under way is whole, the next one is not looked for.
#[test]
fn a_motor_that_stops_ends_the_command_after_the_sector() {
    let (_, data, result) = interrupted(THREE, &READ, 700, |fdc| fdc.set_motor(false));
    assert_eq!(data, [0x11; 1024]);
    assert_eq!(result.unwrap()[..6], [0x48, 0, 0, 0, 0, 0xc3]);
}

/// READY forced: the search waits for a disc, then goes on with it.
#[test]
fn a_35_inch_drive_searches_until_a_disc_is_there() {
    let (_, _, result) = interrupted(THREE_AND_HALF, &WRITE, 700, eject);
    assert_eq!(result, None);
    let (fdc, _, result) = interrupted(THREE_AND_HALF, &WRITE, 700, swap);
    assert_eq!(result.unwrap()[..3], [0x40, 0x80, 0]);
    assert_eq!(
        written(fdc.image(FdcDrive::A).unwrap()).iter().filter(|&&byte| byte == 0x77).count(),
        1,
        "&C3 alone, &C2 was lost between the two"
    );
}

/// Without drive timing the discs are safe too.
#[test]
fn a_swap_during_an_instant_write_leaves_the_new_disc_alone() {
    let mut fdc = Fdc::default();
    fdc.insert_image(FdcDrive::A, Some(disc_of(0x11)));
    fdc.set_motor(true);
    for byte in WRITE {
        fdc.write_data(byte);
    }
    (0..700).for_each(|_| fdc.write_data(0x77));
    swap(&mut fdc);
    let mut left = 0;
    while fdc.read_status() & EXM != 0 {
        fdc.write_data(0x77);
        left += 1;
    }
    assert_eq!(left, 1024 - 700);
    assert_eq!(fdc.read_data(), 0x48);
    assert_eq!(written(fdc.image(FdcDrive::A).unwrap()), [0x22; 9]);
}
