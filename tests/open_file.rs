//! `file-open`: what a person or a catalogue gives goes where it belongs: a disc in drive A (and
//! started), a cartridge (the machine becomes a CPC+), an AMSDOS file, a snapshot, an archive's
//! best file, with the others one menu away; a web page is no file.

use bemu::name;
use std::io::Write;

use bemu::amsdos_file::HEADER_SIZE;
use bemu::commands::{Arg, Command, CommandError, CommandTarget, HostRequest, HostSettings, View};
use bemu::debug_server::DebugServer;
use bemu::fdc::FdcDrive;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::typist::T_STATES_PER_SECOND;

/// LD A,&42 : LD (&9000),A : DI : JR $ — a mark in RAM, the CPU then held.
const MARKER: [u8; 8] = [0x3e, 0x42, 0x32, 0x00, 0x90, 0xf3, 0x18, 0xfe];

fn disc() -> Vec<u8> {
    use cpclib_amsdos::{AmsdosAddBehavior, AmsdosFile, AmsdosFileName, AmsdosManagerMut};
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

/// An AMSDOS binary at &4000 with its header.
fn amsdos() -> Vec<u8> {
    let mut header = vec![0u8; HEADER_SIZE];
    header[1..9].copy_from_slice(b"GAME    ");
    header[18] = 2;
    header[21..23].copy_from_slice(&0x4000u16.to_le_bytes());
    header[24..26].copy_from_slice(&(MARKER.len() as u16).to_le_bytes());
    header[26..28].copy_from_slice(&0x4000u16.to_le_bytes());
    let sum: u16 = header[..67].iter().map(|&b| u16::from(b)).sum();
    header[67..69].copy_from_slice(&sum.to_le_bytes());
    header.extend(MARKER);
    header
}

fn cartridge() -> Vec<u8> {
    bemu::roms::PLUS_SYSTEM_UK.to_vec()
}

fn zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in files {
        writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// A host that plays (autorun) with a debugger and settings.
struct Host {
    motherboard: Motherboard,
    debugger: DebugServer,
    settings: HostSettings,
    /// The folder of the script a `RunCsl` request played.
    csl_folder: Option<Option<std::path::PathBuf>>,
    /// Whether it has windows for the sources, and the one asked for last with its file.
    windows: bool,
    source: Option<(View, std::path::PathBuf)>,
}

impl Host {
    fn new(model: &str) -> Self {
        let mut builder = MotherboardBuilder::default();
        builder.set_model(model.parse().unwrap());
        let mut motherboard = builder.build();
        while motherboard.t_state_counter().value() < 4 * T_STATES_PER_SECOND {
            motherboard.execute_next_opcode_no_video();
        }
        Self {
            motherboard,
            debugger: DebugServer::offline(),
            settings: HostSettings::default(),
            csl_folder: None,
            windows: true,
            source: None,
        }
    }

    fn open(&mut self, name: &str, data: Vec<u8>) -> Result<(), CommandError> {
        Command::with_arg(name!("file-open"), Arg::Bytes { name: name.into(), data })?
            .execute(self)
            .map(drop)
    }

    fn run(&mut self, seconds: f64) {
        let end = self.motherboard.t_state_counter().value() + (seconds * T_STATES_PER_SECOND as f64) as usize;
        while self.motherboard.t_state_counter().value() < end {
            self.motherboard.execute_next_opcode_no_video();
            self.debugger.after_instruction(&mut self.motherboard);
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
    fn request(&mut self, request: HostRequest) -> Result<(), CommandError> {
        match request {
            HostRequest::RunCsl { folder, .. } => self.csl_folder = Some(folder),
            HostRequest::OpenSource { view, file, .. } => self.source = Some((view, file)),
            _ => {}
        }
        Ok(())
    }
    fn can(&self, request: &HostRequest) -> bool {
        self.windows || !matches!(request, HostRequest::OpenSource { .. })
    }
    fn autorun(&mut self, text: &str) {
        self.debugger.autorun(&mut self.motherboard, text);
    }
}

#[test]
fn a_disc_goes_in_drive_a_and_starts() {
    let mut host = Host::new("6128");
    host.open("game.dsk", disc()).unwrap();
    assert!(host.motherboard.fdc().has_disk(FdcDrive::A));
    host.run(8.0);
    assert!(host.marked());
}

/// A bemu started by a build of the bndbuild window gives what it is asked to the machine there.
#[cfg(feature = "assembler")]
#[test]
fn what_a_build_starts_is_played() {
    let folder = std::env::temp_dir().join(format!("bemu-build-start-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("game.dsk");
    std::fs::write(&file, disc()).unwrap();
    let start = |host: &mut Host, more: &[&str]| {
        let inbox = bemu::handover::Inbox::new().unwrap();
        let mut bemu = std::process::Command::new(env!("CARGO_BIN_EXE_bemu"));
        // (from its own folder: the disc's name is the one of that folder)
        bemu.current_dir(&folder)
            .args(["--window", "--dsk", "game.dsk"])
            .args(more);
        inbox.tell(&mut bemu);
        let mut bemu = bemu.stdout(std::process::Stdio::null()).spawn().unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let asked = loop {
            let asked = inbox.take();
            if !asked.is_empty() || std::time::Instant::now() > end {
                break asked;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        if asked.is_empty() {
            let _ = bemu.kill();
        }
        assert!(bemu.wait().unwrap().success() && asked.len() == 1);
        let asked = serde_json::to_string(&asked[0]).unwrap();
        Command::with_arg(name!("build-start"), Arg::Text(asked))
            .unwrap()
            .execute(host)
            .unwrap();
        host.run(8.0);
    };
    let mut host = Host::new("6128");
    host.settings.autorun = true;
    // in the drive, and nothing more: the options say what starts
    start(&mut host, &[]);
    assert!(host.motherboard.fdc().has_disk(FdcDrive::A) && !host.marked());
    assert!(host.settings.autorun, "the user's choice stays");
    start(&mut host, &["--autorun", "--ram", "256"]);
    assert!(host.marked());
    // on a machine just switched on, what is typed is for its prompt
    let mut host = Host::new("6128");
    start(&mut host, &["--type", "poke &5000,&42\\n"]);
    assert!(host.motherboard.read_bank_byte(1, 0x1000) == Some(0x42));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_csl_script_opens_in_its_window_or_is_played_from_its_own_folder() {
    let folder = std::env::temp_dir().join("bemu-open-csl-test");
    std::fs::create_dir_all(&folder).unwrap();
    let script = folder.join("demo.csl");
    std::fs::write(&script, "csl_version 1.1\n").unwrap();
    // in its window, not played
    let mut host = Host::new("6128");
    let open = || Command::with_arg(name!("file-open"), Arg::Path(script.clone())).unwrap();
    open().execute(&mut host).unwrap();
    assert!(host.source == Some((View::Script, script.clone())));
    assert_eq!(host.csl_folder, None);
    // played by a host without this window
    host.windows = false;
    open().execute(&mut host).unwrap();
    assert_eq!(host.csl_folder, Some(Some(folder)));
    // given as bytes (the web), there is no folder
    host.csl_folder = None;
    host.open("demo.csl", b"csl_version 1.1\n".to_vec()).unwrap();
    assert_eq!(host.csl_folder, Some(None));
}

#[test]
fn a_disc_starts_on_a_cpc_plus_too() {
    // its firmware takes longer to read keys: the start of the typed line was lost
    {
        let model = "6128plus";
        let mut host = Host::new(model);
        host.open("game.dsk", disc()).unwrap();
        host.run(10.0);
        assert!(host.marked(), "{model}");
    }
}

#[test]
fn a_program_starts_on_a_machine_as_at_power_on_not_over_the_last_ones_ram() {
    // Red Pill reads RAM it never wrote: what a program left must not be there for the next one
    let mut host = Host::new("6128");
    host.motherboard.write_base_ram(0x9000, 0x42);
    assert!(host.marked());
    host.open("game.dsk", disc()).unwrap();
    assert!(!host.marked(), "the RAM was cleared");
}

#[test]
fn an_amsdos_file_is_run_or_only_loaded_by_the_autorun_setting() {
    let mut host = Host::new("6128");
    host.open("GAME", amsdos()).unwrap();
    host.run(1.0);
    assert!(host.marked(), "run");
    let mut host = Host::new("6128");
    Command::new(name!("autorun-toggle")).unwrap().execute(&mut host).unwrap();
    host.open("GAME", amsdos()).unwrap();
    host.run(1.0);
    assert!(!host.marked(), "autorun off: only loaded");
    assert_eq!(host.motherboard.read_byte(0x4000), MARKER[0]);
}

#[test]
fn a_cartridge_makes_the_machine_a_cpc_plus() {
    let mut host = Host::new("464");
    assert!(!host.motherboard.model().is_plus());
    host.open("game.cpr", cartridge()).unwrap();
    assert!(host.motherboard.model().is_plus());
    assert!(host.motherboard.cartridge().is_some());
}

#[test]
fn a_snapshot_restores_the_machine() {
    let mut host = Host::new("6128");
    host.motherboard.write_byte(0x9000, 0x77);
    let sna = bemu::snapshot::save_sna_bytes(&host.motherboard).unwrap();
    host.motherboard.write_byte(0x9000, 0);
    host.open("state.sna", sna).unwrap();
    assert_eq!(host.motherboard.read_byte(0x9000), 0x77);
}

#[test]
fn an_archive_opens_its_best_file_and_keeps_the_others_one_menu_away() {
    let mut host = Host::new("6128");
    let archive = zip(&[
        ("readme.txt", b"hello".to_vec()),
        ("cart/game.cpr", cartridge()),
        ("discs/game.dsk", disc()),
    ]);
    host.open("demo.zip", archive).unwrap();
    // the disc came first, not the cartridge
    assert!(host.motherboard.fdc().has_disk(FdcDrive::A));
    assert!(!host.motherboard.model().is_plus());
    let hold = host.settings.media.archive.clone().expect("the archive is kept");
    let paths: Vec<&str> = hold.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, ["discs/game.dsk", "cart/game.cpr"]);
    assert_eq!(hold.current, 0);
    // the cartridge, from the menu
    Command::with_arg(name!("open-archive-entry"), Arg::Text("cart/game.cpr".into()))
        .unwrap()
        .execute(&mut host)
        .unwrap();
    assert!(host.motherboard.model().is_plus());
    assert_eq!(host.settings.media.archive.as_ref().unwrap().current, 1);
    // another file than an archive's forgets it
    host.open("game.dsk", disc()).unwrap();
    assert!(host.settings.media.archive.is_none());
}

/// The songs of an archive are offered with the rest, and the first one is played (here a
/// broken one: the songs' own error, not the archive's).
#[cfg(feature = "music")]
#[test]
fn an_archive_of_songs_plays_its_first_song() {
    let mut host = Host::new("6128");
    let archive = zip(&[("readme.txt", b"hello".to_vec()), ("tunes/a.ym", b"no YM".to_vec())]);
    let error = host.open("tunes.zip", archive).unwrap_err().to_string();
    assert!(error.contains("a.ym: "), "{error}");
    assert!(!error.contains("nothing to open"), "{error}");
    let hold = host.settings.media.archive.clone().expect("the archive is kept");
    let entries: Vec<(&str, &str)> =
        hold.entries.iter().map(|e| (e.path.as_str(), e.kind.name())).collect();
    assert_eq!(entries, [("tunes/a.ym", "song")]);
}

#[test]
fn a_text_is_typed_unless_it_is_an_amsdos_file() {
    let mut host = Host::new("6128");
    host.open("poke.txt", b"poke &9000,&42\n".to_vec()).unwrap();
    host.run(5.0);
    assert!(host.marked(), "typed");
    let mut host = Host::new("6128");
    host.open("GAME.TXT", amsdos()).unwrap();
    host.run(1.0);
    assert!(host.marked(), "run");
}

#[test]
fn a_web_page_and_an_unknown_file_are_refused() {
    let mut host = Host::new("6128");
    let error = host.open("index.php", b"<!DOCTYPE html><html><body>captcha".to_vec()).unwrap_err();
    assert!(error.to_string().contains("web page"), "{error}");
    let error = host.open("notes.doc", b"hello".to_vec()).unwrap_err();
    assert!(error.to_string().contains("not a disc"), "{error}");
    let error = host.open("empty.zip", zip(&[("a.txt", b"x".to_vec())])).unwrap_err();
    assert!(error.to_string().contains("nothing to open"), "{error}");
}
