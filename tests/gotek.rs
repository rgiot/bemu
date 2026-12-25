//! A Gotek as a drive of a whole CPC, its USB key a folder.
#![cfg(feature = "ext-gotek")]

use bemu::disc_image::DiscImage;
use bemu::fdc::FdcDrive;
use bemu::gotek::{plug, Gotek};
use bemu::keyboard::CpcKey;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};
#[cfg(feature = "app-hxc")]
use bemu::roms::{hxc_slot, load_rom, HXC_ROM};
#[cfg(feature = "app-hxc")]
use bemu::volume::{self, FolderWrites};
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

/// A 6128 at the prompt of BASIC, its drive A a Gotek with this key.
fn machine(key: &Path) -> Motherboard {
    machine_of(CpcModel::Cpc6128, FdcDrive::A, key)
}

/// `model` at the prompt of BASIC, its drive `drive` a Gotek with this key, and the ROM of the HxC
/// manager.
fn machine_of(model: CpcModel, drive: FdcDrive, key: &Path) -> Motherboard {
    let mut mb = MotherboardBuilder::default().set_model(model).build();
    if model == CpcModel::Cpc464 {
        mb.set_disc_interface(true);
    }
    #[cfg(feature = "app-hxc")]
    mb.set_upper_rom(hxc_slot(model), Some(&load_rom(HXC_ROM).unwrap())).unwrap();
    mb.set_precision(Precision::Nop);
    mb.fdc_mut().set_realistic_timing(true);
    plug(mb.fdc_mut(), drive, key).unwrap();
    mb.restart();
    run(&mut mb, 1_500);
    mb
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

/// The HxC manager's ROM on `model`, started by the keys `start`: on a key without its
/// configuration (a folder, or an `image`), it makes one, puts a disc in a slot and saves; the Gotek of `drive` follows.
#[cfg(feature = "app-hxc")]
fn the_hxc_manager_fills_the_slots(model: CpcModel, drive: FdcDrive, image: bool, start: &[&[CpcKey]]) {
    use CpcKey::*;
    let key = folder(&format!("manager_{model:?}_{drive:?}_{image}"));
    let mut disc = DiscImage::formatted_data();
    disc.track_mut(0, 0).unwrap().sectors[0].data.fill(0x5a);
    std::fs::write(key.join("Games/A game with a long name.dsk"), disc.to_bytes()).unwrap();
    std::fs::write(key.join("Games/another.dsk"), DiscImage::formatted_data().to_bytes()).unwrap();
    let folder = key;
    let key = if image { image_of(&folder) } else { folder.clone() };
    let gotek = |mb: &Motherboard| {
        let gotek: &Gotek = mb.fdc().device(drive).unwrap();
        (gotek.display(), gotek.slots().to_vec(), gotek.error().map(str::to_owned))
    };

    let mut mb = machine_of(model, drive, &key);
    start.iter().for_each(|keys| press(&mut mb, keys));
    run(&mut mb, 6_000);
    assert_eq!(gotek(&mb).0, "d-A", "the manager has found the drive");
    // yes to "Create a default one now?"; into Games, its first disc (after "..") in the slot 1; out, and yes
    // to "Save?"
    for (keys, ms) in [(Y, 20_000), (Return, 6_000), (CursorDown, 500), (Return, 2_000), (Esc, 1_000), (Y, 6_000)] {
        press(&mut mb, &[keys]);
        run(&mut mb, ms);
    }
    // back in BASIC, a CAT moves the head
    for keys in [&[C][..], &[A], &[T], &[Return]] {
        press(&mut mb, keys);
    }
    run(&mut mb, 4_000);
    let game = key.join("Games").join("A game with a long name.dsk");
    let (_, slots, error) = gotek(&mb);
    assert_eq!((slots.last(), error), (Some(&Some(game)), None));
    mb.fdc_mut().with_device(drive, |gotek: &mut Gotek| gotek.select(1));
    let disc = mb.fdc().image(drive).unwrap();
    assert_eq!(disc.track(0, 0).unwrap().sectors[0].data[0], 0x5a);
    drop(mb);
    let mut volume = volume::open(&key, FolderWrites::Refused).unwrap();
    assert_eq!(volume.lookup(&["HXCSDFE.CFG".to_owned()]), Some((false, 8192)));
    drop(volume);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// |HXC on a 6128.
#[cfg(feature = "app-hxc")]
#[test]
fn the_hxc_manager_on_a_6128() {
    use CpcKey::*;
    the_hxc_manager_fills_the_slots(CpcModel::Cpc6128, FdcDrive::A, false, &[&[Shift, At], &[H], &[X], &[C], &[Return]]);
}

/// |HXC,1 on a 464 with a DDI-1: the drive B.
#[cfg(feature = "app-hxc")]
#[test]
fn the_hxc_manager_on_a_464_for_drive_b() {
    use CpcKey::*;
    let start: &[&[CpcKey]] = &[&[Shift, At], &[H], &[X], &[C], &[Comma], &[Digit1], &[Return]];
    the_hxc_manager_fills_the_slots(CpcModel::Cpc464, FdcDrive::B, false, start);
}

/// |HXC on a key that is the image of a disc.
#[cfg(feature = "app-hxc")]
#[test]
fn the_hxc_manager_on_an_image() {
    use CpcKey::*;
    the_hxc_manager_fills_the_slots(CpcModel::Cpc6128, FdcDrive::A, true, &[&[Shift, At], &[H], &[X], &[C], &[Return]]);
}

/// The image `key.img`, in `folder`, of a FAT32 disc with the same `Games`.
#[cfg(feature = "app-hxc")]
fn image_of(folder: &Path) -> PathBuf {
    let path = folder.join("key.img");
    let mut disc = std::io::Cursor::new(vec![0; 270 << 20]);
    let options = fatfs::FormatVolumeOptions::new().fat_type(fatfs::FatType::Fat32).bytes_per_cluster(4096);
    fatfs::format_volume(&mut disc, options).unwrap();
    std::fs::write(&path, disc.into_inner()).unwrap();
    let mut volume = volume::open(&path, FolderWrites::Refused).unwrap();
    volume.create_dir(&["Games".to_owned()]).unwrap();
    for name in ["A game with a long name.dsk", "another.dsk"] {
        let bytes = std::fs::read(folder.join("Games").join(name)).unwrap();
        volume.replace(&["Games".to_owned(), name.to_owned()], &bytes).unwrap();
    }
    path
}
