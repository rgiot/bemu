//! File > Autorun: a disc inserted by the `drive-a-select-disc` command starts by itself on a
//! host that plays (a window, a page), is the user's choice (`autorun-toggle`), and never on a
//! host that has its own timing (a CSL script, the debug server, a test).

use bemu::name;
use bemu::commands::{Arg, Command, CommandError, CommandTarget, HostRequest, HostSettings};
use bemu::debug_server::DebugServer;
use bemu::motherboard::Motherboard;
use bemu::typist::T_STATES_PER_SECOND;

/// LD A,&42 : LD (&9000),A : DI : JR $ — a mark in RAM, the CPU then held.
const MARKER: [u8; 8] = [0x3e, 0x42, 0x32, 0x00, 0x90, 0xf3, 0x18, 0xfe];

fn disc() -> Vec<u8> {
    use cpclib_disc::amsdos::{AmsdosAddBehavior, AmsdosFile, AmsdosFileName, AmsdosManagerMut};
    let mut disc = cpclib_disc::builder::single_head_data_dsk();
    let name = AmsdosFileName::try_from("GAME.BIN").unwrap();
    let game = AmsdosFile::binary_file_from_buffer(&name, 0x4000, 0x4000, &MARKER).unwrap();
    AmsdosManagerMut::new_from_disc(&mut disc, cpclib_disc::edsk::Head::A)
        .add_file(&game, None, false, false, AmsdosAddBehavior::FailIfPresent)
        .unwrap();
    let mut bytes = Vec::new();
    disc.to_buffer(&mut bytes);
    bytes
}

/// A host with a debugger and settings; `playing`: it autoruns, as the window does.
struct Host {
    motherboard: Motherboard,
    debugger: DebugServer,
    settings: HostSettings,
    playing: bool,
}

impl Host {
    fn new(playing: bool) -> Self {
        let mut motherboard = Motherboard::default();
        while motherboard.t_state_counter().value() < 4 * T_STATES_PER_SECOND {
            motherboard.execute_next_opcode_no_video();
        }
        Self { motherboard, debugger: DebugServer::offline(), settings: HostSettings::default(), playing }
    }

    fn insert(&mut self) {
        Command::with_arg(name!("drive-a-select-disc"), Arg::Bytes { name: "game.dsk".into(), data: disc() })
            .unwrap()
            .execute(self)
            .unwrap();
    }

    fn run(&mut self, seconds: f64) {
        let end = self.motherboard.t_state_counter().value() + (seconds * T_STATES_PER_SECOND as f64) as usize;
        while self.motherboard.t_state_counter().value() < end {
            self.motherboard.execute_next_opcode_no_video();
            self.debugger.after_instruction(&mut self.motherboard);
        }
    }

    /// Runs as the window does: the debugger sees an instruction only when it says it is active
    /// (`frame.rs`).
    fn run_like_the_window(&mut self, seconds: f64) {
        let end = self.motherboard.t_state_counter().value() + (seconds * T_STATES_PER_SECOND as f64) as usize;
        while self.motherboard.t_state_counter().value() < end {
            self.motherboard.execute_next_opcode_no_video();
            if self.debugger.is_active() {
                self.debugger.after_instruction(&mut self.motherboard);
            }
        }
    }

    fn marked(&self) -> bool {
        self.motherboard.read_bank_byte(2, 0x1000) == Some(0x42)
    }
}

impl CommandTarget for Host {
    fn motherboard(&self) -> &Motherboard {
        &self.motherboard
    }
    fn motherboard_mut(&mut self) -> &mut Motherboard {
        &mut self.motherboard
    }
    fn debugger(&self) -> Option<&DebugServer> {
        Some(&self.debugger)
    }
    fn debugger_mut(&mut self) -> Option<&mut DebugServer> {
        Some(&mut self.debugger)
    }
    fn debugger_and_motherboard(&mut self) -> Option<(&mut DebugServer, &mut Motherboard)> {
        Some((&mut self.debugger, &mut self.motherboard))
    }
    fn settings(&self) -> Option<&HostSettings> {
        Some(&self.settings)
    }
    fn settings_mut(&mut self) -> Option<&mut HostSettings> {
        Some(&mut self.settings)
    }
    fn request(&mut self, _: HostRequest) -> Result<(), CommandError> {
        Ok(())
    }
    fn can(&self, _: &HostRequest) -> bool {
        true
    }
    fn autorun(&mut self, text: &str) {
        if self.playing {
            self.debugger.autorun(&mut self.motherboard, text);
        }
    }
}

#[test]
fn a_disc_inserted_starts_by_itself() {
    let mut host = Host::new(true);
    assert!(host.settings.autorun, "on by default");
    host.insert();
    host.run(8.0);
    assert!(host.marked(), "GAME.BIN ran");
}

#[test]
fn autorun_is_the_users_choice() {
    let mut host = Host::new(true);
    Command::new(name!("autorun-toggle")).unwrap().execute(&mut host).unwrap();
    assert!(!host.settings.autorun);
    host.insert();
    host.run(6.0);
    assert!(!host.marked(), "nothing typed with autorun off");
}

#[test]
fn a_host_with_its_own_timing_does_not_autorun() {
    let mut host = Host::new(false);
    host.insert();
    host.run(6.0);
    assert!(!host.marked());
}

#[test]
fn the_window_loop_calls_the_debugger_while_an_autorun_waits() {
    // no server, no breakpoint, no typing: only the autorun makes the debugger active
    let mut host = Host::new(true);
    assert!(!host.debugger.is_active());
    host.insert();
    assert!(host.debugger.is_active(), "an autorun waiting for BASIC needs the debugger's ticks");
    host.run_like_the_window(8.0);
    assert!(host.marked(), "GAME.BIN ran");
    assert!(!host.debugger.is_active(), "and the debugger is idle again");
}

#[test]
fn a_disc_inserted_without_autorun_does_not_start() {
    let mut host = Host::new(true);
    assert!(host.settings.autorun);
    Command::with_arg(name!("drive-a-insert-no-autorun"), Arg::Bytes { name: "game.dsk".into(), data: disc() })
        .unwrap()
        .execute(&mut host)
        .unwrap();
    assert!(host.motherboard.fdc().has_disk(bemu::fdc::FdcDrive::A), "the disc is in");
    host.run_like_the_window(6.0);
    assert!(!host.marked(), "nothing started");
}

#[test]
fn a_two_sided_disc_started_by_autorun_gets_a_3_5_inch_drive() {
    use bemu::disc_image::DiscImage;
    use bemu::fdc::{DriveKind, FdcDrive};
    let insert = |host: &mut Host, heads: u8| {
        Command::with_arg(
            name!("drive-a-select-disc"),
            Arg::Bytes { name: "x.dsk".into(), data: DiscImage::new(40, heads).to_bytes() },
        )
        .unwrap()
        .execute(host)
        .unwrap();
    };
    // one side: the 3" drive stays
    let mut host = Host::new(true);
    assert_eq!(host.motherboard.fdc().drive_kind(FdcDrive::A), DriveKind::ThreeInch);
    insert(&mut host, 1);
    assert_eq!(host.motherboard.fdc().drive_kind(FdcDrive::A), DriveKind::ThreeInch);
    // two sides, autorun on: 3.5"
    insert(&mut host, 2);
    assert_eq!(host.motherboard.fdc().drive_kind(FdcDrive::A), DriveKind::ThreeAndHalfInch);
    // autorun off: the user's drive is not touched
    let mut host = Host::new(true);
    Command::new(name!("autorun-toggle")).unwrap().execute(&mut host).unwrap();
    insert(&mut host, 2);
    assert_eq!(host.motherboard.fdc().drive_kind(FdcDrive::A), DriveKind::ThreeInch);
    // a Gotek stays a Gotek
    let mut host = Host::new(true);
    host.motherboard.fdc_mut().set_drive_kind(FdcDrive::A, DriveKind::Gotek);
    insert(&mut host, 2);
    assert_eq!(host.motherboard.fdc().drive_kind(FdcDrive::A), DriveKind::Gotek);
}

#[test]
fn a_reset_cancels_an_autorun_that_waits_and_keys_that_are_typed() {
    // the autorun waits for BASIC: the reset button comes first
    let mut host = Host::new(true);
    host.insert();
    assert!(host.debugger.is_active());
    Command::new(name!("machine-reset-soft")).unwrap().execute(&mut host).unwrap();
    assert!(!host.debugger.is_active(), "nothing waits for the new run");
    host.run_like_the_window(8.0);
    assert!(!host.marked(), "RUN\" was not typed into the machine that was reset");
    // typing in progress: the queue and the held key are dropped
    let mut host = Host::new(true);
    Command::with_arg(name!("autotype-text"), Arg::Text("PRINT 1234567890".into())).unwrap().execute(&mut host).unwrap();
    host.run_like_the_window(0.3);
    assert!(host.debugger.is_typing());
    Command::new(name!("machine-reset-hard")).unwrap().execute(&mut host).unwrap();
    assert!(!host.debugger.is_typing());
}
