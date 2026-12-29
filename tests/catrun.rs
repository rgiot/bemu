//! CATRUN, from its ROM embedded in the executable: the files of the disc in a list, and the one
//! chosen run.
#![cfg(feature = "app-catrun")]

use crate::common::{press_and_release, press_chord, render_screen, run_us, screen_lines};
use bemu::disc_image::DiscImage;
use bemu::fdc::FdcDrive;
use bemu::keyboard::CpcKey;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder, Precision};
use bemu::roms::{load_rom, CATRUN_ROM, CATRUN_SLOT};
use bemu::typist::Typist;

/// Where the programs of the disc leave their number.
const RAN: u16 = 0x9000;

fn type_text(mb: &mut Motherboard, text: &str) {
    let mut typist = Typist::new(text, 0.0, mb.keyboard_layout());
    while !typist.is_done() {
        typist.update(mb);
        run_us(mb, 5_000);
    }
}

/// `model` with CATRUN and `roms` in their slots, at the prompt of BASIC, with a disc of three
/// programs: each tells its number.
fn machine(model: CpcModel, roms: &[(u8, &str)]) -> Motherboard {
    let mut mb = MotherboardBuilder::default().set_model(model).build();
    if model == CpcModel::Cpc464 {
        mb.set_disc_interface(true);
    }
    for (slot, rom) in [(CATRUN_SLOT, CATRUN_ROM)].iter().chain(roms) {
        mb.set_upper_rom(*slot, Some(&load_rom(rom).unwrap()))
            .unwrap();
    }
    mb.set_precision(Precision::Nop);
    mb.insert_disc(FdcDrive::A, Some(DiscImage::formatted_data()));
    mb.restart();
    run_us(&mut mb, 4_000_000);
    for (number, name) in ["ONE", "TWO", "THREE"].iter().enumerate() {
        type_text(
            &mut mb,
            &format!("NEW\n1 POKE &{RAN:X},{}\nSAVE\"{name}\n", number + 1),
        );
        run_us(&mut mb, 4_000_000);
    }
    type_text(&mut mb, "CLS\n");
    mb
}

/// The shortcut lists the disc, the arrows and Return run a file, `|CATRUN` does as the shortcut.
/// (`BEMU_CATRUN_SHOTS=folder` keeps the picture of the list, as `name`.)
fn runs_the_file_chosen(model: CpcModel, roms: &[(u8, &str)], name: &str) {
    let mut mb = machine(model, roms);
    mb.write_byte(RAN, 0);
    let modifier = if model == CpcModel::Cpc464 {
        CpcKey::Shift
    } else {
        CpcKey::Control
    };
    press_chord(&mut mb, &[modifier, CpcKey::Tab]);
    run_us(&mut mb, 4_000_000);
    if let Ok(folder) = std::env::var("BEMU_CATRUN_SHOTS") {
        render_screen(&mut mb, &format!("{folder}/{name}.png"));
    }
    let screen = screen_text(&mb);
    // (the first is under the cursor's bar, whose letters are not read)
    for file in ["THREE", "TWO"] {
        assert!(
            screen.contains(file),
            "{model:?}: {file} is in the list:\n{screen}"
        );
    }
    assert_eq!(
        mb.read_byte(RAN),
        0,
        "{model:?}: nothing runs before it is chosen"
    );
    press_and_release(&mut mb, CpcKey::Return);
    run_us(&mut mb, 4_000_000);
    assert_eq!(
        mb.read_byte(RAN),
        1,
        "{model:?}: the first ran:\n{}",
        screen_text(&mb)
    );
    type_text(&mut mb, "|CATRUN\n");
    run_us(&mut mb, 4_000_000);
    press_and_release(&mut mb, CpcKey::CursorDown);
    press_and_release(&mut mb, CpcKey::Return);
    run_us(&mut mb, 4_000_000);
    assert_eq!(
        mb.read_byte(RAN),
        2,
        "{model:?}: the one under it ran:\n{}",
        screen_text(&mb)
    );
}

/// What the CPC shows, for a failure to say.
fn screen_text(mb: &Motherboard) -> String {
    screen_lines(mb).join("\n")
}

#[test]
fn catrun_on_a_6128() {
    runs_the_file_chosen(CpcModel::Cpc6128, &[], "6128");
}

#[test]
fn catrun_on_a_464() {
    runs_the_file_chosen(CpcModel::Cpc464, &[], "464");
}

#[test]
fn catrun_on_a_664() {
    runs_the_file_chosen(CpcModel::Cpc664, &[], "664");
}

#[test]
fn catrun_on_a_6128_plus() {
    runs_the_file_chosen(CpcModel::Cpc6128Plus, &[], "6128plus");
}

/// Beside UniDOS, in the slots of its set.
#[cfg(feature = "os-unidos")]
#[test]
fn catrun_with_unidos() {
    let unidos = [
        (7, "inner://unidos"),
        (14, "inner://unitools"),
        (15, "inner://amsdos"),
    ];
    runs_the_file_chosen(CpcModel::Cpc6128, &unidos, "unidos");
}
