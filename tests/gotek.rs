//! A Gotek in place of drive A of a whole 6128, its USB key a folder.
#![cfg(feature = "ext-gotek")]

use bemu::disc_image::DiscImage;
use bemu::fdc::FdcDrive;
use bemu::gotek::Gotek;
use bemu::keyboard::CpcKey;
use bemu::motherboard::{Motherboard, MotherboardBuilder, Precision};
use std::path::{Path, PathBuf};

fn run(mb: &mut Motherboard, ms: usize) {
    let end = mb.t_state_counter().value() + ms * 4_000;
    while mb.t_state_counter().value() < end {
        mb.execute_next_opcode_no_video();
    }
}

fn press(mb: &mut Motherboard, keys: &[CpcKey]) {
    keys.iter().for_each(|&key| mb.keyboard_mut().set_pressed(key, true));
    run(mb, 80);
    keys.iter().for_each(|&key| mb.keyboard_mut().set_pressed(key, false));
    run(mb, 80);
}

/// A 6128 at the prompt of BASIC, with the Gotek and its key.
fn machine(key: &Path) -> Motherboard {
    let mut mb = MotherboardBuilder::default().build();
    mb.set_precision(Precision::Nop);
    mb.fdc_mut().set_realistic_timing(true);
    mb.fdc_mut().plug_device(FdcDrive::A, Box::new(Gotek::open(key, FdcDrive::A).unwrap()));
    mb.restart();
    run(&mut mb, 1_500);
    mb
}

fn gotek(mb: &Motherboard) -> &Gotek {
    mb.fdc().device(FdcDrive::A).unwrap()
}

/// A folder for a key, empty.
fn folder(name: &str) -> PathBuf {
    let key = std::env::temp_dir().join(format!("bemu_gotek_test_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&key);
    std::fs::create_dir_all(key.join("Games")).unwrap();
    key
}

/// The firmware reads the discs of the key as any disc, and writes on them.
#[test]
fn a_program_is_saved_on_the_key() {
    use CpcKey::*;
    let key = folder("saved");
    for name in ["a.dsk", "b.dsk"] {
        std::fs::write(key.join(name), DiscImage::formatted_data().to_bytes()).unwrap();
    }
    let mut mb = machine(&key);
    mb.fdc_mut().with_device(FdcDrive::A, |gotek: &mut Gotek| gotek.step(true));
    // 1 (a line of BASIC), SAVE"X
    for keys in [&[Digit1][..], &[Space], &[C], &[L], &[S], &[Return], &[S], &[A], &[V], &[E], &[Shift, Digit2], &[X], &[Return]] {
        press(&mut mb, keys);
    }
    run(&mut mb, 5_000);
    mb.save_modified_discs();
    let files = |name: &str| {
        let disc = DiscImage::from_bytes(&std::fs::read(key.join(name)).unwrap()).unwrap();
        disc.amsdos_catalog().iter().map(|entry| entry.filename()).collect::<Vec<_>>()
    };
    assert_eq!((files("a.dsk").len(), files("b.dsk")), (0, vec!["X.BAS".to_owned()]));
    std::fs::remove_dir_all(&key).unwrap();
}

/// The HxC manager for the CPC, HxC's own program, browses the key, puts a disc in a slot and
/// writes the configuration, which the Gotek then follows. It is not here: `HXC_MANAGER` is the
/// folder `Amstrad_CPC` of `SDCard_HxC_Floppy_Emulator_Manager.zip`, a release of
/// <https://github.com/jfdelnero/HXCFE_file_selector> (the manager 3.5).
#[test]
#[ignore = "needs HXC_MANAGER, the folder of the manager"]
fn the_hxc_manager_fills_the_slots() {
    use CpcKey::*;
    let manager = PathBuf::from(std::env::var("HXC_MANAGER").expect("HXC_MANAGER"));
    let key = folder("manager");
    for file in ["AUTOBOOT.HFE", "HXCSDFE.CFG"] {
        std::fs::copy(manager.join(file), key.join(file)).unwrap();
    }
    let mut disc = DiscImage::formatted_data();
    disc.track_mut(0, 0).unwrap().sectors[0].data.fill(0x5a);
    std::fs::write(key.join("Games/A game with a long name.dsk"), disc.to_bytes()).unwrap();
    std::fs::write(key.join("Games/another.dsk"), DiscImage::formatted_data().to_bytes()).unwrap();

    let mut mb = machine(&key);
    // RUN"HXC
    for keys in [&[R][..], &[U], &[N], &[Shift, Digit2], &[H], &[X], &[C], &[Return]] {
        press(&mut mb, keys);
    }
    run(&mut mb, 12_000);
    assert_eq!(gotek(&mb).display(), "d-A");
    // into Games, down to its first disc (after ".."), in the slot 1; out, and yes to "Save?"
    for keys in [&[Return][..], &[CursorDown], &[Return], &[Esc], &[Y]] {
        press(&mut mb, keys);
        run(&mut mb, 4_000);
    }
    // back in BASIC, a CAT moves the head
    for keys in [&[C][..], &[A], &[T], &[Return]] {
        press(&mut mb, keys);
    }
    run(&mut mb, 4_000);
    assert_eq!(gotek(&mb).error(), None);
    assert_eq!(gotek(&mb).display(), "000");
    assert_eq!(gotek(&mb).slots()[1..], [Some(key.join("Games").join("A game with a long name.dsk"))]);
    // the button of the next slot
    mb.fdc_mut().with_device(FdcDrive::A, |gotek: &mut Gotek| gotek.step(true));
    assert_eq!(gotek(&mb).display(), "001");
    let disc = mb.fdc().image(FdcDrive::A).unwrap();
    assert_eq!(disc.track(0, 0).unwrap().sectors[0].data[0], 0x5a);
    std::fs::remove_dir_all(&key).unwrap();
}
