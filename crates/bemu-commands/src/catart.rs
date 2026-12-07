//! What CAT shows of a disc on a CPC: a 6128 of its own, never seen, boots, goes to the
//! screen mode asked, prints the catalogue of a copy of the disc as CAT does, and gives the
//! picture. Run at full speed (no sound, no picture until the last frame, a drive with no delays,
//! the CPC booted once and kept), it takes a fraction of a second: the disc editor's CatArt tab.

use bemu_basic::typist::Typist;
use bemu_chips::fdc::{DriveKind, FdcDrive};
use bemu_core::monitor::Monitor;
use bemu_core::motherboard::{CpcModel, Motherboard, MotherboardBuilder};
use bemu_media::disc_image::DiscImage;
use image::RgbImage;

use crate::frame::FRAME_T_STATES;

/// The frames given to the boot, then to the catalogue (a full one scrolls): 50 per second.
const MAX_FRAMES: usize = 50 * 10;

/// Where the code that shows the catalogue goes (central RAM, below BASIC's HIMEM), its buffer
/// for the directory (2K) after it.
const CODE: u16 = 0x4000;
const BUFFER: u16 = 0x4100;

/// AMSDOS's time to wait for the motor before it reads, in fiftieths of a second (a word).
const MOTOR_ON_DELAY: u16 = 0xbe44;
/// Its milliseconds for the head to settle on a track, and for a step from a track to the next.
const HEAD_SETTLE_MS: u16 = 0xbe49;
const STEP_MS: u16 = 0xbe4a;
/// Its errors are not told (`BIOS SET MESSAGE`, &FF): a disc it cannot read makes the catalogue
/// end at once, not wait for Retry, Ignore or Cancel.
const NO_MESSAGES: u16 = 0xbe78;

/// `SCR SET MODE` (A: the mode; it clears the screen and resets the windows, as MODE does),
/// `CAS CATALOG` (DE: a 2K buffer; AMSDOS prints the catalogue as CAT does), then a loop: where
/// it is done (the offset of the loop in the code).
fn code(mode: u8) -> ([u8; 13], u16) {
    let [buffer_low, buffer_high] = BUFFER.to_le_bytes();
    let code = [
        0x3e, mode, // LD A,mode
        0xcd, 0x0e, 0xbc, // CALL SCR SET MODE
        0x11, buffer_low, buffer_high, // LD DE,buffer
        0xcd, 0x9b, 0xbc, // CALL CAS CATALOG
        0x18, 0xfe, // JR $
    ];
    (code, CODE + 11)
}

/// A 6128 switched on, BASIC waiting for a key: kept (a snapshot) once booted, for the next
/// pictures to start from.
static BOOTED: std::sync::Mutex<Option<Vec<u8>>> = std::sync::Mutex::new(None);

fn new_6128() -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder.enable_interruptions();
    builder.set_model(CpcModel::Cpc6128);
    let mut motherboard = builder.build();
    motherboard.restart();
    motherboard
}

/// A 6128 where BASIC waits for a key: from the snapshot kept, else switched on and run to
/// there (the snapshot then kept).
fn booted_6128() -> Result<Motherboard, String> {
    let mut motherboard = new_6128();
    let kept = BOOTED.lock().ok().and_then(|booted| booted.clone());
    if let Some(snapshot) = kept {
        bemu_snapshot::snapshot::load_sna_bytes(&mut motherboard, &snapshot)?;
        return Ok(motherboard);
    }
    motherboard.set_audio_output(None);
    let mut typist = Typist::when_waiting_for_a_key("", 10.0, motherboard.keyboard_layout());
    for _ in 0..MAX_FRAMES {
        typist.update(&mut motherboard);
        if typist.is_done() {
            if let (Ok(snapshot), Ok(mut booted)) = (bemu_snapshot::snapshot::save_sna_bytes(&motherboard), BOOTED.lock()) {
                *booted = Some(snapshot);
            }
            return Ok(motherboard);
        }
        run_hidden(&mut motherboard);
    }
    Err("the CPC did not boot".into())
}

/// Boot the CPC the pictures start from, if not done yet (in a thread, before the first picture
/// is wanted: it is then made at once).
pub fn prepare() -> Result<(), String> {
    let booted = BOOTED.lock().is_ok_and(|booted| booted.is_some());
    if booted {
        return Ok(());
    }
    booted_6128().map(drop)
}

/// A frame of `motherboard` nobody sees (or to the address watched).
fn run_hidden(motherboard: &mut Motherboard) {
    motherboard.set_video(false);
    let end = motherboard.t_state_counter().value() + FRAME_T_STATES;
    while motherboard.t_state_counter().value() < end && !motherboard.pc_watch_hit() {
        motherboard.execute_next_opcode_no_video();
    }
    motherboard.take_io_writes().for_each(drop);
    motherboard.set_video(true);
}

/// The picture of `MODE mode:CAT` on `disc` (mode 0, 1 or 2): the firmware's own routines, as
/// BASIC calls them, without typing them (no keys to wait for).
pub fn catart(disc: DiscImage, mode: u8) -> Result<RgbImage, String> {
    if mode > 2 {
        return Err(format!("mode must be 0, 1 or 2, not {mode}"));
    }
    let mut motherboard = booted_6128()?;
    motherboard.set_audio_output(None);
    motherboard.insert_disc(FdcDrive::A, Some(disc));
    // a drive ready at once, its head where it is asked at once, no rotation: a sector is
    // there when asked
    motherboard.fdc_mut().set_drive_kind(FdcDrive::A, DriveKind::Gotek);
    motherboard.fdc_mut().set_realistic_timing(false);
    // AMSDOS waits a second for the motor (its parameters, &BE44: 50 fiftieths), and 12 ms a
    // track as it steps the head (&BE4A), 15 more once there (&BE49): a Gotek has nothing to
    // wait for
    motherboard.write_byte(MOTOR_ON_DELAY, 1);
    motherboard.write_byte(MOTOR_ON_DELAY + 1, 0);
    motherboard.write_byte(HEAD_SETTLE_MS, 1);
    motherboard.write_byte(STEP_MS, 1);
    motherboard.write_byte(NO_MESSAGES, 0xff);
    // the code, run from where BASIC waits for a key (the mainline)
    let (code, done) = code(mode);
    for (i, &byte) in code.iter().enumerate() {
        motherboard.write_byte(CODE + i as u16, byte);
    }
    motherboard.set_pc(CODE);
    motherboard.watch_pc(Some(done));
    for _ in 0..MAX_FRAMES {
        if motherboard.pc_watch_hit() {
            break;
        }
        run_hidden(&mut motherboard);
    }
    if !motherboard.pc_watch_hit() {
        return Err("the catalogue was not shown".into());
    }
    motherboard.watch_pc(None);
    let mut monitor = Monitor::default();
    // the first frame starts mid-screen: the second is whole
    let mut picture = None;
    for _ in 0..2 {
        picture = crate::frame::run_frame(&mut motherboard, &mut monitor, None, None, 2 * FRAME_T_STATES).or(picture);
    }
    picture.ok_or_else(|| "the CRTC made no picture".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disc_with(names: &[&str]) -> DiscImage {
        let mut disc = DiscImage::formatted_data();
        for name in names {
            bemu_media::amsdos::add_file(&mut disc, name, b"10 PRINT 1\r\n", true).unwrap();
        }
        disc
    }

    #[test]
    fn cat_shows_the_files() {
        let disc = disc_with(&["0:HELLO.BAS", "0:WORLD.BIN"]);
        let picture = catart(disc.clone(), 2).expect("a picture");
        let again = catart(disc, 2).expect("a picture");
        assert_eq!(picture, again, "the same from the snapshot");
        // to look at it
        if let Ok(path) = std::env::var("BEMU_CATART_PNG") {
            picture.save(path).unwrap();
        }
        assert!(picture.width() > 300 && picture.height() > 200);
        // something is written: not every pixel is the background
        let first = picture.get_pixel(0, 0);
        assert!(picture.pixels().any(|p| p != first));
    }

    /// A disc AMSDOS cannot read: the catalogue ends at once (no question waiting for a key).
    #[test]
    fn an_unformatted_disc_ends_at_once() {
        let started = std::time::Instant::now();
        assert!(catart(DiscImage::new(40, 1), 1).is_ok());
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn the_mode_is_checked() {
        assert!(catart(DiscImage::formatted_data(), 3).is_err());
    }
}
