//! The discs of `validation/parados`: written by ParaDOS itself, in the emulator, from programs
//! and data of our own. They are what the Disc Editor's tests read (`bemu-ui`, `ui/disc.rs`); to make them again:
//! `cargo test --test it make_the_parados_discs -- --ignored`

#![cfg(feature = "os-parados")]

use std::path::Path;

use bemu::fdc::FdcDrive;
use bemu::keyboard::CpcKey;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu_media::disc_image::{DiscImage, Sector, Track};

use crate::common;

/// A disc of 80 tracks of 10 sectors numbered from `first`, as ParaDOS finds its format: empty.
fn blank(first: u8) -> DiscImage {
    let mut disc = DiscImage::new(80, 1);
    for number in 0..80 {
        let sectors = (first..first + 10).map(|r| Sector::new(number, 0, r, 2, 0xe5)).collect();
        let track = Track { track: number, head: 0, gap3: 0x26, filler: 0xe5, sectors };
        disc.set_track(0, number, track).unwrap();
    }
    disc
}

/// Types `line` and Return, then waits for BASIC (and the drive) to be done with it.
fn enter(motherboard: &mut Motherboard, line: &str) {
    for c in line.chars() {
        let keys = motherboard.keyboard_layout().keys_of_char(c).unwrap();
        common::press_chord(motherboard, &keys);
    }
    common::press_and_release(motherboard, CpcKey::Return);
    common::run_us(motherboard, 8_000_000);
}

#[test]
#[ignore = "writes validation/parados"]
fn make_the_parados_discs() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("validation/parados");
    for (name, first) in [("parados_400k.dsk", 0x91), ("parados_10_sectors.dsk", 0x81)] {
        let mut motherboard = MotherboardBuilder::default().build();
        motherboard.set_upper_rom(7, Some(&bemu::roms::load_rom("inner://parados").unwrap())).unwrap();
        motherboard.fdc_mut().set_drive_kind(FdcDrive::A, bemu::fdc::DriveKind::ThreeAndHalfInch);
        motherboard.insert_disc(FdcDrive::A, Some(blank(first)));
        common::run_us(&mut motherboard, 3_000_000);
        for line in [
            "10 REM written by ParaDOS",
            "20 PRINT \"HELLO FROM PARADOS\"",
            "SAVE\"hello\"",
            "SAVE\"listing.txt\",a",
            "FOR i=0 TO 255:POKE &8000+i,i:NEXT",
            "POKE &8000,&C9",
            "SAVE\"code\",b,&8000,&100,&8000",
            "MODE 1:PRINT \"A SCREEN\"",
            "SAVE\"screen.scr\",b,&C000,&4000",
        ] {
            enter(&mut motherboard, line);
        }
        // the screen is long to save: until BASIC is back
        common::run_us(&mut motherboard, 30_000_000);
        let screen = common::screen_lines(&motherboard);
        let last = screen.iter().rposition(|row| row.starts_with("SAVE\"screen")).unwrap();
        assert!(screen[last + 1..].iter().any(|row| row.starts_with("Ready")), "{screen:#?}");
        let disc = motherboard.fdc().image(FdcDrive::A).unwrap();
        std::fs::write(folder.join(name), disc.to_bytes()).unwrap();
    }
}
