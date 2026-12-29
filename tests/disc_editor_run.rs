//! The disc editor's Run: the CPC restarts and its firmware `RUN"`s the file.

use bemu::fdc::FdcDrive;
use bemu::commands::{Arg, Command, CommandError, CommandTarget};
use bemu::disc_image::DiscImage;
use bemu_media::amsdos;
use bemu::motherboard::{Motherboard, MotherboardBuilder};

use crate::common;

/// A host that switches the machine off and on for `when_ready`, as the windows do.
struct Host {
    motherboard: Motherboard,
    typist: Option<bemu::typist::Typist>,
}

impl CommandTarget for Host {
    fn motherboard(&self) -> &Motherboard {
        &self.motherboard
    }
    fn motherboard_mut(&mut self) -> &mut Motherboard {
        &mut self.motherboard
    }
    fn when_ready(&mut self, text: &str, _inject: Option<bemu::motherboard::PcTrigger>) -> Result<(), CommandError> {
        self.motherboard.power_cycle();
        self.typist = Some(bemu::autorun::typist(text, &self.motherboard));
        Ok(())
    }
}

fn run(disc: DiscImage, drive: FdcDrive, file: &str) -> Motherboard {
    let mut motherboard = MotherboardBuilder::default().build();
    motherboard.insert_disc(drive, Some(disc));
    let mut host = Host { motherboard, typist: None };
    let letter = if drive == FdcDrive::A { "a" } else { "b" };
    let change = format!(r#"{{"op":"run","drive":"{letter}","file":"{file}"}}"#);
    Command::with_arg(bemu::id!("disc-edit"), Arg::Text(change))
        .unwrap()
        .execute(&mut host)
        .unwrap();
    let mut typist = host.typist.take().expect("the machine restarted, the command to type");
    // twelve seconds
    for _ in 0..2_400 {
        typist.update(&mut host.motherboard);
        common::run_us(&mut host.motherboard, 5_000);
    }
    host.motherboard
}

/// A binary on drive B under user 3: `|B`, `|USER,3`, then `RUN"`, which the firmware loads and
/// starts at its execution address.
#[test]
fn a_binary_is_loaded_and_started() {
    // LD A,0x5A: LD (0x9000),A: JR $
    let code = [0x3e, 0x5a, 0x32, 0x00, 0x90, 0x18, 0xfe];
    let mut disc = DiscImage::formatted_data();
    amsdos::add_file(&mut disc, "3:GO.BIN", &code, true).unwrap();
    amsdos::set_header(&mut disc, "3:GO.BIN", 2, 0x4000, 0x4000).unwrap();
    let motherboard = run(disc, FdcDrive::B, "3:GO.BIN");
    assert_eq!(motherboard.read_byte(0x9000), 0x5a);
}

/// A BASIC program (as `SAVE"x",A` writes it) on drive A.
#[test]
fn a_basic_program_is_loaded_and_run() {
    let mut disc = DiscImage::formatted_data();
    amsdos::add_file(&mut disc, "0:GO.BAS", b"10 POKE &9000,90\r\n20 GOTO 20\r\n\x1a", false).unwrap();
    let motherboard = run(disc, FdcDrive::A, "0:GO.BAS");
    assert_eq!(motherboard.read_byte(0x9000), 90);
}
