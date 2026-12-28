//! `load-file` and `run-file`: an AMSDOS file put in memory as `LOAD` and `RUN"` do from a disc,
//! on the three firmwares, and the start of a binary checked against a real `RUN"` of a disc.

use bemu::name;
use bemu::amsdos_file::HEADER_SIZE;
use bemu::commands::{
    Arg, Command, CommandError, CommandTarget, HostRequest, HostSettings, Outcome,
};
use bemu::debug_server::DebugServer;
use bemu::disc_image::load_dsk;
use bemu::fdc::FdcDrive;
use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::typist::T_STATES_PER_SECOND;

/// LD A,&42 : LD (&9000),A : DI : JR $ — a mark in RAM, the CPU then held.
const MARKER: [u8; 8] = [0x3e, 0x42, 0x32, 0x00, 0x90, 0xf3, 0x18, 0xfe];

/// An AMSDOS file: a header (type byte, addresses) and `data`.
fn file(kind: u8, load: u16, exec: u16, data: &[u8]) -> Vec<u8> {
    let mut header = vec![0u8; HEADER_SIZE];
    header[1..9].copy_from_slice(b"TEST    ");
    header[9..12].copy_from_slice(b"BIN");
    header[18] = kind;
    header[21..23].copy_from_slice(&load.to_le_bytes());
    header[24..26].copy_from_slice(&(data.len() as u16).to_le_bytes());
    header[26..28].copy_from_slice(&exec.to_le_bytes());
    header[64..66].copy_from_slice(&(data.len() as u16).to_le_bytes());
    let sum: u16 = header[..67].iter().map(|&b| u16::from(b)).sum();
    header[67..69].copy_from_slice(&sum.to_le_bytes());
    header.extend_from_slice(data);
    header
}

/// A host with a debugger (it types), settings and a machine at BASIC's prompt.
struct Host {
    motherboard: Motherboard,
    debugger: DebugServer,
    settings: HostSettings,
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
        }
    }

    fn run_file(&mut self, id: &str, bytes: Vec<u8>) -> Result<Outcome, CommandError> {
        Command::with_arg(id, Arg::Bytes { name: "TEST.BIN".into(), data: bytes })?.execute(self)
    }

    /// Runs the machine (and what it types) for `seconds` of emulated time.
    fn run(&mut self, seconds: f64) {
        let end = self.motherboard.t_state_counter().value()
            + (seconds * T_STATES_PER_SECOND as f64) as usize;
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
    fn request(&mut self, _: HostRequest) -> Result<(), CommandError> {
        Ok(())
    }
    fn can(&self, _: &HostRequest) -> bool {
        true
    }
}

const MODELS: [&str; 3] = ["464", "664", "6128"];

#[test]
fn a_binary_is_loaded_at_its_address_and_not_started() {
    for model in MODELS {
        let mut host = Host::new(model);
        host.run_file(name!("load-file"), file(2, 0x4000, 0x4000, &MARKER)).unwrap();
        host.run(0.2);
        let loaded: Vec<u8> = (0..8).map(|i| host.motherboard.read_byte(0x4000 + i)).collect();
        assert_eq!(loaded, MARKER, "{model}");
        assert!(!host.marked(), "{model}: load-file does not start it");
    }
}

#[test]
fn a_binary_runs_at_its_execution_address() {
    for model in MODELS {
        let mut host = Host::new(model);
        // loaded at &4000, started at &4000 + 0 (the marker's first byte)
        host.run_file(name!("run-file"), file(2, 0x4000, 0x4000, &MARKER)).unwrap();
        host.run(0.5);
        assert!(host.marked(), "{model}: the binary ran");
    }
    // the execution address is not the load address
    let mut host = Host::new("6128");
    let mut code = vec![0u8; 16];
    code.extend(MARKER);
    host.run_file(name!("run-file"), file(2, 0x8000, 0x8010, &code)).unwrap();
    host.run(0.5);
    assert!(host.marked(), "started at &8010, after the padding");
}

#[test]
fn a_basic_program_replaces_the_one_in_memory_and_runs() {
    use cpclib::basic::BasicProgram;
    for model in MODELS {
        let mut host = Host::new(model);
        let tokens = BasicProgram::parse("10 POKE &9000,&42\n").unwrap().as_bytes();
        host.run_file(name!("load-file"), file(0, 0x170, 0, &tokens)).unwrap();
        host.run(0.2);
        assert!(!host.marked(), "{model}: loaded, not run");
        host.run_file(name!("run-file"), file(0, 0x170, 0, &tokens)).unwrap();
        host.run(2.0);
        assert!(host.marked(), "{model}: run");
    }
}

#[test]
fn a_file_without_a_header_or_too_big_is_refused() {
    let mut host = Host::new("6128");
    let error = host.run_file(name!("run-file"), b"10 PRINT 1".to_vec()).unwrap_err();
    assert!(error.to_string().contains("no AMSDOS header"), "{error}");
    let huge = vec![0u8; 0xA600];
    let mut bytes = file(0, 0x170, 0, &[0; 1]);
    bytes[24..26].copy_from_slice(&(huge.len() as u16).to_le_bytes());
    bytes[64..66].copy_from_slice(&(huge.len() as u16).to_le_bytes());
    let sum: u16 = bytes[..67].iter().map(|&b| u16::from(b)).sum();
    bytes[67..69].copy_from_slice(&sum.to_le_bytes());
    bytes.extend(&huge[1..]);
    assert!(host.run_file(name!("load-file"), bytes).is_err(), "a BASIC program that does not fit");
}

/// The machine's state where the held marker program stops: what the firmware left at its start.
fn start_state(motherboard: &Motherboard) -> (String, u8, u8, u16) {
    (
        format!("{:?}", motherboard.memory_config()),
        motherboard.upper_rom_number(),
        motherboard.mmr(),
        motherboard.sp(),
    )
}

#[test]
fn run_file_starts_a_binary_as_a_typed_run_does() {
    use cpclib_disc::amsdos::{AmsdosAddBehavior, AmsdosFile, AmsdosFileName, AmsdosManagerMut};
    // the real path: a disc, RUN"GAME.BIN typed
    let mut disc = cpclib_disc::builder::single_head_data_dsk();
    let name = AmsdosFileName::try_from("GAME.BIN").unwrap();
    let game = AmsdosFile::binary_file_from_buffer(&name, 0x4000, 0x4000, &MARKER).unwrap();
    AmsdosManagerMut::new_from_disc(&mut disc, cpclib_disc::edsk::Head::A)
        .add_file(&game, None, false, false, AmsdosAddBehavior::FailIfPresent)
        .unwrap();
    let mut bytes = Vec::new();
    disc.to_buffer(&mut bytes);
    let mut real = MotherboardBuilder::default().build();
    real.fdc_mut().insert_image(FdcDrive::A, Some(load_dsk(&bytes).unwrap()));
    let mut typist = bemu::autorun::typist("RUN\"GAME.BIN\\(RET)", &real);
    let mut seconds = 0.0;
    while real.read_bank_byte(2, 0x1000) != Some(0x42) {
        assert!(seconds < 8.0, "the disc's program never ran");
        typist.update(&mut real);
        for _ in 0..1000 {
            real.execute_next_opcode_no_video();
        }
        seconds = real.t_state_counter().value() as f64 / T_STATES_PER_SECOND as f64;
    }
    for _ in 0..2000 {
        real.execute_next_opcode_no_video();
    }
    // ours
    let mut host = Host::new("6128");
    host.run_file(name!("run-file"), file(2, 0x4000, 0x4000, &MARKER)).unwrap();
    host.run(0.5);
    assert!(host.marked());
    assert_eq!(
        start_state(&host.motherboard),
        start_state(&real),
        "the ROMs and the memory as RUN\" leaves them"
    );
}
