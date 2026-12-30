//! The commands of the menus and the palette on a running machine: the machine changes and
//! keeps its state (CRTC counters, RAM, CPU), the menu states follow.

use bemu::name;
use crate::common;

use bemu::commands::{
    self, state, Arg, Command, CommandBus, CommandError, CommandTarget, HostRequest, HostSettings,
    Outcome, Speed,
};
use bemu::crtc::CrtcType;
use bemu::debug_server::DebugServer;
use bemu::motherboard::{CpcModel, Motherboard};

/// A host with settings and a debugger, that records what it is asked.
struct Host {
    motherboard: Motherboard,
    debugger: DebugServer,
    settings: HostSettings,
    requests: Vec<HostRequest>,
    /// What the last command had typed on the machine switched off and on.
    typed: Option<String>,
}

impl Host {
    fn new() -> Self {
        let mut motherboard = Motherboard::default();
        // to BASIC's prompt
        while motherboard.t_state_counter().value() < 4_000_000 {
            motherboard.execute_next_opcode_no_video();
        }
        Self {
            motherboard,
            debugger: DebugServer::offline(),
            settings: HostSettings::default(),
            requests: Vec::new(),
            typed: None,
        }
    }

    fn run(&mut self, id: &str) -> Result<Outcome, CommandError> {
        Command::new(id)?.execute(self)
    }

    fn run_with(&mut self, id: &str, arg: Arg) -> Result<Outcome, CommandError> {
        Command::with_arg(id, arg)?.execute(self)
    }

    fn frames(&mut self, n: usize) {
        for _ in 0..n * 19_968 / 4 {
            self.motherboard.execute_next_opcode_no_video();
        }
    }
}

impl CommandTarget for Host {
    fn autorun(&mut self, text: &str) {
        self.typed = Some(text.to_owned());
    }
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
        self.requests.push(request);
        Ok(())
    }
    fn can(&self, _: &HostRequest) -> bool {
        true
    }
}

#[test]
fn a_new_crtc_takes_over_the_registers_and_counters() {
    let mut host = Host::new();
    host.frames(1);
    let before = host.motherboard.crtc_counters();
    let registers = host.motherboard.crtc_registers();
    host.run(name!("machine-crtc-1")).unwrap();
    let crtc = &host.motherboard;
    assert_eq!(crtc.crtc_type(), CrtcType::Crtc1A);
    assert_eq!(crtc.crtc_counters(), before);
    // as the new chip stores them (a CRTC 1 has no VSYNC width in R3)
    for r in [0, 1, 2, 4, 5, 6, 7, 9, 12, 13] {
        assert_eq!(crtc.crtc_registers()[r], registers[r], "R{r}");
    }
    assert_eq!(crtc.crtc_registers()[3], registers[3] & 0x0f);
    assert!(state(name!("machine-crtc-1"), &host).checked);
    assert!(!state(name!("machine-crtc-0"), &host).checked);
    // and the frame goes on
    host.frames(2);
    assert_eq!(host.motherboard.crtc_type(), CrtcType::Crtc1A);
}

#[test]
fn the_ram_keeps_its_content_when_it_grows_and_shrinks() {
    let mut host = Host::new();
    host.motherboard.write_bank_byte(4, 0x10, 0xa5); // the first extra bank
    host.run(name!("machine-ram-576")).unwrap();
    assert!(state(name!("machine-ram-576"), &host).checked);
    assert_eq!(host.motherboard.extra_ram_pages(), 8);
    host.motherboard.write_bank_byte(30, 0x20, 0x5a);
    assert_eq!(host.motherboard.read_bank_byte(4, 0x10), Some(0xa5));
    host.run(name!("machine-ram-default")).unwrap();
    assert!(state(name!("machine-ram-default"), &host).checked);
    assert_eq!(host.motherboard.read_bank_byte(4, 0x10), Some(0xa5));
}

#[test]
fn cards_are_plugged_and_unplugged_while_it_runs() {
    let mut host = Host::new();
    host.motherboard.write_byte(0x9000, 0x42);
    let pc = host.motherboard.pc();
    host.run(name!("expansion-playcity-toggle")).unwrap();
    assert!(state(name!("expansion-playcity-toggle"), &host).checked);
    assert_eq!(host.motherboard.pc(), pc);
    host.frames(1);
    host.run(name!("expansion-playcity-toggle")).unwrap();
    assert!(!state(name!("expansion-playcity-toggle"), &host).checked);
    assert_eq!(host.motherboard.read_byte(0x9000), 0x42);
    host.run(name!("expansion-kempston-mouse-toggle")).unwrap();
    assert!(state(name!("expansion-kempston-mouse-toggle"), &host).checked);
    host.run(name!("expansion-kempston-mouse-toggle")).unwrap();
    assert!(!state(name!("expansion-kempston-mouse-toggle"), &host).checked);
    host.run(name!("joystick-amx-mouse-toggle")).unwrap();
    assert!(state(name!("joystick-amx-mouse-toggle"), &host).checked);
    host.run(name!("joystick-amx-mouse-toggle")).unwrap();
    assert!(!state(name!("joystick-amx-mouse-toggle"), &host).checked);
    host.run(name!("joystick-amx-mouse-toggle")).unwrap();
    host.run(name!("joystick-gunstick-toggle")).unwrap();
    assert!(state(name!("joystick-gunstick-toggle"), &host).checked);
    assert!(!state(name!("joystick-amx-mouse-toggle"), &host).checked, "one device on the port");
    host.run(name!("joystick-gunstick-toggle")).unwrap();
    assert!(!state(name!("joystick-gunstick-toggle"), &host).checked);
}

/// The C4CPC: put in a CPC, which becomes a CPC+, its switches, its button, taken out.
#[cfg(feature = "ext-c4cpc")]
#[test]
fn the_c4cpc_goes_in_the_cartridge_slot() {
    use bemu::c4cpc::C4Cpc;
    let card = std::env::temp_dir().join(format!("bemu_commands_c4cpc_{}", std::process::id()));
    for (slot, byte) in [("0", 1u8), ("F", 2)] {
        let folder = card.join("_C4CPC").join(slot);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("cartridge.bin"), [byte]).unwrap();
    }
    let first_byte = |host: &Host| host.motherboard.read_cartridge_byte(0, 0);
    let mut host = Host::new();
    assert!(!state(name!("c4cpc-button"), &host).enabled);
    host.run_with(name!("c4cpc-select-folder"), Arg::Path(card.clone())).unwrap();
    assert!(host.motherboard.model().is_plus());
    assert!(state(name!("expansion-c4cpc-toggle"), &host).checked);
    assert_eq!(first_byte(&host), Some(2), "slot F first");
    host.run_with(name!("c4cpc-set-switches"), Arg::Text("0".into())).unwrap();
    assert_eq!(first_byte(&host), Some(2), "the switches wait for the button");
    host.run(name!("c4cpc-button")).unwrap();
    assert_eq!(first_byte(&host), Some(1));
    host.run(name!("c4cpc-remove")).unwrap();
    assert!(host.motherboard.cartridge_device::<C4Cpc>().is_none());
    assert!(host.motherboard.cartridge().is_none(), "the system cartridge is back");
    host.run(name!("expansion-c4cpc-toggle")).unwrap();
    assert_eq!(first_byte(&host), Some(1), "back in with its card and its switches");
    std::fs::remove_dir_all(&card).unwrap();
}

/// The PicoGX: put in a CPC, which becomes a CPC+, a cartridge of its card started, taken out.
#[cfg(feature = "ext-picogx")]
#[test]
fn the_picogx_goes_in_the_cartridge_slot() {
    use bemu::picogx::PicoGx;
    let card = std::env::temp_dir().join(format!("bemu_commands_picogx_{}", std::process::id()));
    std::fs::create_dir_all(card.join("Games")).unwrap();
    std::fs::write(card.join("Games/one.bin"), [1]).unwrap();
    // (a firmware is there, so none is downloaded, but it has no menu)
    std::fs::write(card.join("none.uf2"), []).unwrap();
    let first_byte = |host: &Host| host.motherboard.read_cartridge_byte(0, 0);
    let mut host = Host::new();
    assert!(!state(name!("picogx-start"), &host).enabled);
    host.run_with(name!("picogx-select-folder"), Arg::Path(card.clone())).unwrap();
    assert!(host.motherboard.model().is_plus());
    assert!(state(name!("expansion-picogx-toggle"), &host).checked);
    assert_eq!(first_byte(&host), Some(0xff), "no menu");
    host.run_with(name!("picogx-start"), Arg::Text("Games/one.bin".into())).unwrap();
    assert_eq!(first_byte(&host), Some(1));
    host.run(name!("picogx-menu")).unwrap();
    assert_eq!(first_byte(&host), Some(1), "without a menu, the last cartridge");
    host.run(name!("picogx-remove")).unwrap();
    assert!(host.motherboard.cartridge_device::<PicoGx>().is_none());
    host.run(name!("expansion-picogx-toggle")).unwrap();
    assert!(host.motherboard.cartridge_device::<PicoGx>().is_some(), "back in with its card");
    std::fs::remove_dir_all(&card).unwrap();
}

/// Hackit comes without its ROM: plugging asks for it, once; its switch is a command.
#[cfg(feature = "ext-multiface")]
#[test]
fn hackit_is_plugged_with_a_rom_and_has_a_switch() {
    use bemu::hackit::Hackit;
    let dir = std::env::temp_dir().join(format!("bemu-hackit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let rom = dir.join("hackit.rom");
    std::fs::write(&rom, [0u8; 0x4000]).unwrap();
    let mut host = Host::new();
    assert!(host.run(name!("hackit-switch-toggle")).is_err(), "no card");
    assert!(!matches!(host.run(name!("expansion-hackit-toggle")), Ok(Outcome::Done(_))), "its ROM is asked");
    assert!(!state(name!("expansion-hackit-toggle"), &host).checked);
    std::fs::write(dir.join("small.rom"), [0u8; 0x2000]).unwrap();
    assert!(host.run_with(name!("hackit-select-rom"), Arg::Path(dir.join("small.rom"))).is_err(), "8K is not its ROM");
    host.run_with(name!("hackit-select-rom"), Arg::Path(rom)).unwrap();
    assert!(state(name!("expansion-hackit-toggle"), &host).checked);
    assert!(!state(name!("hackit-switch-toggle"), &host).checked, "off when plugged");
    host.run(name!("hackit-switch-toggle")).unwrap();
    assert!(state(name!("hackit-switch-toggle"), &host).checked);
    host.run(name!("expansion-hackit-toggle")).unwrap();
    assert!(!host.motherboard.has_expansion::<Hackit>());
    host.run(name!("expansion-hackit-toggle")).unwrap();
    assert!(host.motherboard.has_expansion::<Hackit>(), "back in with the ROM chosen");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Vortex's RAM card is offered on a 464 and a 664 only; its size and its BOS are kept, and a
/// change of either fits the card anew; the machine made a 6128 loses it.
#[cfg(feature = "ext-vortex")]
#[test]
fn the_vortex_card_is_fitted_in_a_464_with_its_size_and_its_bos() {
    use bemu::vortex::{Size, VortexRam};
    let mut host = Host::new();
    assert_eq!(host.motherboard.model(), CpcModel::Cpc6128);
    assert!(!state(name!("expansion-vortex-toggle"), &host).enabled, "not in a 6128");
    assert!(host.run(name!("expansion-vortex-toggle")).is_err());
    assert!(!host.motherboard.has_expansion::<VortexRam>());

    host.motherboard.change_model(CpcModel::Cpc464);
    assert!(state(name!("expansion-vortex-toggle"), &host).enabled);
    assert!(state(name!("vortex-ram-512"), &host).checked && state(name!("vortex-rom-bos21"), &host).checked);
    host.run(name!("vortex-ram-256")).unwrap();
    assert!(!host.motherboard.has_expansion::<VortexRam>(), "a size chosen fits nothing");
    host.run(name!("expansion-vortex-toggle")).unwrap();
    let size = |host: &Host| host.motherboard.expansion_port().and_then(|port| port.device::<VortexRam>()).map(VortexRam::size);
    assert_eq!(size(&host), Some(Size::Sp256));
    assert!(state(name!("expansion-vortex-toggle"), &host).checked && state(name!("vortex-ram-256"), &host).checked);
    host.run(name!("vortex-ram-64")).unwrap();
    assert_eq!(size(&host), Some(Size::Sp64), "the card fitted is changed");
    host.run(name!("vortex-rom-bos10")).unwrap();
    assert!(state(name!("vortex-rom-bos10"), &host).checked);
    common::run_us(&mut host.motherboard, 4_000_000);
    assert!(common::screen_lines(&host.motherboard).join("\n").contains("vortex"), "BOS 1.0 shows its card");

    // the settings keep the card, its size and its BOS: another machine is made the same
    let kept = commands::config::save(&mut host);
    let mut other = Host::new();
    let notes = commands::config::load(&mut other, &kept).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!((other.motherboard.model(), size(&other)), (CpcModel::Cpc464, Some(Size::Sp64)));
    assert!(state(name!("vortex-rom-bos10"), &other).checked);

    host.motherboard.change_model(CpcModel::Cpc6128);
    assert!(!host.motherboard.has_expansion::<VortexRam>());
    assert!(!state(name!("expansion-vortex-toggle"), &host).checked);
    host.motherboard.change_model(CpcModel::Cpc664);
    assert!(host.run(name!("expansion-vortex-toggle")).is_err(), "BOS 1.0 is the 464's");
    host.run(name!("vortex-rom-bos21")).unwrap();
    host.run(name!("expansion-vortex-toggle")).unwrap();
    assert_eq!(size(&host), Some(Size::Sp64));
    host.run(name!("expansion-vortex-toggle")).unwrap();
    assert!(!host.motherboard.has_expansion::<VortexRam>(), "taken out");
}

/// The ULIfAC is plugged in RAM mode with its 512K; its button goes to the ROM mode chosen, where a
/// ROM file put in a slot is an upper ROM; all of it is kept, and the card goes with its RAM.
#[cfg(feature = "ext-ulifac")]
#[test]
fn the_ulifac_is_plugged_with_its_mode_and_its_roms() {
    use bemu::ulifac::{FarEnd, Mode, Ulifac};
    use bemu::z80::HasValue;
    let dir = std::env::temp_dir().join(format!("bemu-ulifac-commands-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let rom = dir.join("five.rom");
    // (not a ROM the firmware starts)
    std::fs::write(&rom, [0x42; 0x4000]).unwrap();
    let card = |host: &Host| host.motherboard.expansion_port().and_then(|port| port.device::<Ulifac>()).map(Ulifac::mode);
    let mut host = Host::new();
    for button in [name!("ulifac-reset"), name!("ulifac-pause"), name!("ulifac-disc-swap")] {
        assert!(!state(button, &host).enabled && host.run(button).is_err(), "{button}: no card");
    }
    // chosen with the card out, kept for when it is plugged
    host.run_with(name!("ulifac-set-rom"), Arg::Text(format!("&06={}", rom.display()))).unwrap();
    assert!(host.run_with(name!("ulifac-set-rom"), Arg::Text(format!("32={}", rom.display()))).is_err());
    assert!(host.run_with(name!("ulifac-set-rom"), Arg::Text("7=no-such.rom".into())).is_err());
    host.run(name!("expansion-ulifac-toggle")).unwrap();
    assert_eq!((card(&host), host.motherboard.total_ram_kb()), (Some(Mode::Ram), 576));
    assert!(state(name!("expansion-ulifac-toggle"), &host).checked && state(name!("ulifac-mode-rom32"), &host).checked);
    assert!(!state(name!("ulifac-ram-rom-toggle"), &host).checked);

    host.run(name!("ulifac-mode-dual")).unwrap();
    assert_eq!(card(&host), Some(Mode::Ram), "for the next press of the button");
    host.run(name!("ulifac-ram-rom-toggle")).unwrap();
    assert_eq!((card(&host), host.motherboard.total_ram_kb()), (Some(Mode::Dual), 320));
    host.run(name!("ulifac-mode-rom32")).unwrap();
    assert_eq!((card(&host), host.motherboard.total_ram_kb()), (Some(Mode::Rom32), 128), "the mode it is in changes");
    assert!(state(name!("ulifac-ram-rom-toggle"), &host).checked);
    // the ROM of slot 6 is the upper ROM 6 of the machine (5 is the card's own)
    let read = |host: &mut Host| {
        // DI: LD BC,&DF06: OUT (C),C: LD BC,&7F84: OUT (C),C: LD A,(&C000): LD (&9000),A: JR $
        let program = [0xf3, 0x01, 0x06, 0xdf, 0xed, 0x49, 0x01, 0x84, 0x7f, 0xed, 0x49, 0x3a, 0x00, 0xc0, 0x32, 0x00, 0x90, 0x18, 0xfe];
        host.motherboard.write_buffer(0x8000, &program);
        host.motherboard.cpu_mut().reg16_mut(bemu::z80::Reg16::Pc).set(0x8000);
        common::run_us(&mut host.motherboard, 1_000);
        host.motherboard.read_byte(0x9000)
    };
    assert_eq!(read(&mut host), 0x42);
    // slot 0 is the lower ROM once it has something; emptied, it is not any more
    assert!(host.run(name!("ulifac-lower-toggle")).is_err(), "slot 0 is empty");
    host.run_with(name!("ulifac-set-rom"), Arg::Text("0=inner://os6128".into())).unwrap();
    host.run(name!("ulifac-lower-toggle")).unwrap();
    assert!(state(name!("ulifac-lower-toggle"), &host).checked);
    let lower = |host: &mut Host| serde_json::from_str::<serde_json::Value>(&commands::config::save(host)).unwrap()["ulifacLower"].clone();
    assert_eq!(lower(&mut host), serde_json::json!(true));
    let mut next = Host::new();
    let notes = commands::config::load(&mut next, &commands::config::save(&mut host)).unwrap();
    assert!(notes.is_empty() && state(name!("ulifac-lower-toggle"), &next).checked, "{notes:?}");
    host.run_with(name!("ulifac-set-rom"), Arg::Text("0=none".into())).unwrap();
    assert!(!state(name!("ulifac-lower-toggle"), &host).checked);
    // a program that fills the slot itself and turns it on: not for the next run
    {
        let card = host.motherboard.expansion_port_mut().unwrap().device_mut::<Ulifac>().unwrap();
        card.set_rom(0, Some(&[1])).unwrap();
        card.set_lower(true);
    }
    assert!(state(name!("ulifac-lower-toggle"), &host).checked);
    assert_eq!(lower(&mut host), serde_json::json!(false));
    host.run(name!("ulifac-lower-toggle")).unwrap();
    host.run_with(name!("ulifac-set-rom"), Arg::Text("0=none".into())).unwrap();
    // its buttons: the disc swap goes round the images named, the pause holds the machine, the reset frees it
    assert!(matches!(host.run(name!("ulifac-disc-swap")), Ok(Outcome::Done(Some(said))) if said.contains("no other disc image")));
    host.run(name!("ulifac-pause")).unwrap();
    assert!(state(name!("debug-pause-toggle"), &host).checked);
    host.run(name!("ulifac-reset")).unwrap();
    assert!(!state(name!("debug-pause-toggle"), &host).checked);

    // a key, found by the card: ejected, then plugged again
    let has_key = |host: &Host| host.motherboard.expansion_port().and_then(|port| port.device::<Ulifac>()).is_some_and(Ulifac::has_key);
    assert!(!state(name!("ulifac-eject-usb"), &host).enabled && !has_key(&host));
    host.run_with(name!("ulifac-select-usb"), Arg::Text(dir.display().to_string())).unwrap();
    assert!(has_key(&host));
    host.run(name!("ulifac-eject-usb")).unwrap();
    assert!(!has_key(&host));
    host.run_with(name!("ulifac-select-usb"), Arg::Text(dir.display().to_string())).unwrap();
    assert!(host.run_with(name!("ulifac-select-firmware"), Arg::Text(rom.display().to_string())).is_err(), "not a HEX file");
    // the author's file, then the firmware bemu comes with again
    let hex = dir.join("ulifac.hex");
    std::fs::write(&hex, bemu::roms::ULIFAC_FIRMWARE.get()).unwrap();
    assert!(!state(name!("ulifac-firmware-embedded"), &host).enabled);
    host.run_with(name!("ulifac-select-firmware"), Arg::Text(hex.display().to_string())).unwrap();
    assert!(state(name!("ulifac-firmware-embedded"), &host).enabled);
    host.run(name!("ulifac-firmware-embedded")).unwrap();
    assert!(!state(name!("ulifac-firmware-embedded"), &host).enabled && has_key(&host));

    // its serial port: nothing, the WiFi module, a PC in a folder
    fn port(host: &mut Host) -> &mut Ulifac {
        host.motherboard.expansion_port_mut().unwrap().device_mut::<Ulifac>().unwrap()
    }
    assert!(state(name!("ulifac-serial-none"), &host).checked && !state(name!("ulifac-send-file"), &host).enabled);
    assert!(host.run_with(name!("ulifac-send-file"), Arg::Text(rom.display().to_string())).is_err(), "no PC");
    host.run(name!("ulifac-serial-wifi")).unwrap();
    assert!(state(name!("ulifac-serial-wifi"), &host).checked && matches!(port(&mut host).far_end(), FarEnd::Wifi(_)));
    for wrong in ["pc=/tmp", "nowhere", "connect:127.0.0.1:0"] {
        assert!(host.run_with(name!("ulifac-serial-tcp"), Arg::Text(wrong.into())).is_err(), "{wrong}");
        assert!(matches!(port(&mut host).far_end(), FarEnd::Wifi(_)), "{wrong}: what was there stays");
    }
    host.run_with(name!("ulifac-serial-pc"), Arg::Text(dir.display().to_string())).unwrap();
    assert!(state(name!("ulifac-serial-pc"), &host).checked && !state(name!("ulifac-serial-wifi"), &host).checked);
    host.run_with(name!("ulifac-send-file"), Arg::Text(rom.display().to_string())).unwrap();
    host.run(name!("ulifac-receive-toggle")).unwrap();
    assert!(state(name!("ulifac-receive-toggle"), &host).checked);
    assert_eq!(port(&mut host).pc_mut().unwrap().files_to_send(), 1);
    // and a program wrote in its EEPROM, which a card taken out keeps
    port(&mut host).set_eeprom_text("000:C905").unwrap();
    host.run(name!("expansion-ulifac-toggle")).unwrap();
    host.run(name!("expansion-ulifac-toggle")).unwrap();
    assert_eq!(port(&mut host).eeprom_text(), "000:C905");

    // the settings keep the card, its mode, its key and its ROMs: another machine is made the same
    let kept = commands::config::save(&mut host);
    let mut other = Host::new();
    let notes = commands::config::load(&mut other, &kept).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!((card(&other), other.motherboard.total_ram_kb()), (Some(Mode::Rom32), 128));
    assert!(has_key(&other));
    assert!(matches!(port(&mut other).far_end(), FarEnd::Pc(_)));
    assert_eq!(port(&mut other).eeprom_text(), "000:C905");
    assert_eq!(read(&mut other), 0x42);
    // the same file loaded again changes nothing; without the slot, it is emptied
    assert!(commands::config::load(&mut other, &kept).unwrap().is_empty());
    assert_eq!(read(&mut other), 0x42);
    let mut without: serde_json::Value = serde_json::from_str(&kept).unwrap();
    without["devices"].as_object_mut().unwrap().remove("ulifacRoms");
    assert!(commands::config::load(&mut other, &without.to_string()).unwrap().is_empty());
    assert_ne!(read(&mut other), 0x42);

    host.run_with(name!("ulifac-set-rom"), Arg::Text("6=none".into())).unwrap();
    assert_ne!(read(&mut host), 0x42);
    host.run(name!("ulifac-ram-rom-toggle")).unwrap();
    assert_eq!((card(&host), host.motherboard.total_ram_kb()), (Some(Mode::Ram), 576));
    // another model has the RAM the card's mode brings it
    host.run(name!("ulifac-mode-dual")).unwrap();
    host.run(name!("ulifac-ram-rom-toggle")).unwrap();
    host.run(name!("machine-platform-cpc464")).unwrap();
    assert_eq!(host.motherboard.total_ram_kb(), 256);
    host.run(name!("machine-platform-cpc6128")).unwrap();
    assert_eq!(host.motherboard.total_ram_kb(), 320);
    host.run(name!("expansion-ulifac-toggle")).unwrap();
    assert_eq!((card(&host), host.motherboard.total_ram_kb()), (None, 128), "its RAM goes with it");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The Virtual Net 96's device takes the printer port, its switch off; the settings keep it.
#[cfg(feature = "ext-link")]
#[test]
fn the_virtual_net_s_device_is_plugged_and_has_a_switch() {
    use bemu::link::Vn96;
    let device = |host: &Host| host.motherboard.printer_port().and_then(|port| port.device_as::<Vn96>()).map(Vn96::is_on);
    use bemu::chip::Chip;
    use bemu::expansion_port::{PrinterPin, PrinterPort};
    let busy_pin = |port: &PrinterPort| port.get_pin(PrinterPin::BUSY);
    let busy = |host: &Host| host.motherboard.printer_port().is_some_and(busy_pin);
    let mut host = Host::new();
    assert!(!state(name!("vn96-switch-toggle"), &host).enabled);
    assert!(host.run(name!("vn96-switch-toggle")).is_err(), "no device");
    host.run(name!("expansion-vn96-toggle")).unwrap();
    assert_eq!(device(&host), Some(false), "plugged, its switch off");
    assert!(state(name!("expansion-vn96-toggle"), &host).checked);
    // BASIC wrote nothing to the printer: the latch holds 0, BUSY is low, the wire is left alone
    common::run_us(&mut host.motherboard, 1_000);
    assert!(!busy(&host));
    host.run(name!("vn96-switch-toggle")).unwrap();
    assert_eq!(device(&host), Some(true));
    assert!(state(name!("vn96-switch-toggle"), &host).checked);

    let kept = commands::config::save(&mut host);
    let mut other = Host::new();
    commands::config::load(&mut other, &kept).unwrap();
    assert_eq!(device(&other), Some(false), "plugged again, its switch off as a device just plugged");

    host.run(name!("expansion-vn96-toggle")).unwrap();
    assert_eq!(device(&host), None);
    common::run_us(&mut host.motherboard, 1_000);
    assert!(host.motherboard.printer_port().is_none_or(busy_pin), "BUSY's pull-up");
}

/// The crossed cable: an end of it takes the printer port, the Virtual Net's device leaves; kept with the
/// settings.
#[cfg(feature = "ext-link")]
#[test]
fn an_end_of_the_link_cable_is_plugged() {
    use bemu::link::{CableEnd, Vn96};
    let cable = |host: &Host| host.motherboard.printer_port().and_then(|port| port.device_as::<CableEnd>()).is_some();
    let mut host = Host::new();
    host.run(name!("expansion-vn96-toggle")).unwrap();
    host.run(name!("expansion-link-cable-toggle")).unwrap();
    assert!(cable(&host));
    assert!(state(name!("expansion-link-cable-toggle"), &host).checked);
    assert!(!state(name!("expansion-vn96-toggle"), &host).checked, "one device on the port");
    assert!(host.motherboard.printer_port().and_then(|port| port.device_as::<Vn96>()).is_none());

    let kept = commands::config::save(&mut host);
    let mut other = Host::new();
    commands::config::load(&mut other, &kept).unwrap();
    assert!(cable(&other));

    host.run(name!("expansion-link-cable-toggle")).unwrap();
    assert!(!cable(&host));
}

/// The commands of a session with other bemus: a link first, then the host is asked.
#[cfg(feature = "ext-link-net")]
#[test]
fn other_bemus_are_met_with_a_link_plugged() {
    let mut host = Host::new();
    for id in [name!("link-host"), name!("link-host-internet"), name!("link-join")] {
        assert!(!state(id, &host).enabled, "{id}: nothing on the printer port");
        assert!(host.run(id).is_err());
    }
    for device in [name!("expansion-vn96-toggle"), name!("expansion-link-cable-toggle")] {
        host.run(device).unwrap();
        for id in [name!("link-host"), name!("link-join")] {
            assert!(state(id, &host).enabled, "{id} with {device}");
        }
    }
}

/// The cards with a stop button come with their ROM: plugged without asking a file, the button works.
#[cfg(feature = "ext-multiface")]
#[test]
fn a_card_with_a_stop_button_is_plugged_with_the_rom_bemu_comes_with() {
    use bemu::multiface::StopCard;
    fn check<T: StopCard>(toggle: &str, stop: &str) {
        let mut host = Host::new();
        assert!(host.run(stop).is_err(), "{stop}: no card");
        host.run(toggle).unwrap();
        assert!(state(toggle, &host).checked);
        // (the machine has started: its reset is done)
        for _ in 0..1000 {
            host.motherboard.execute_next_opcode_no_video();
        }
        host.run(stop).unwrap();
        // (the Imager's program is stopped once the Z80 takes the NMI)
        let stopped = |host: &Host| host.motherboard.expansion_port().unwrap().device::<T>().unwrap().is_stopped();
        assert!((0..1000).any(|_| {
            host.motherboard.execute_next_opcode_no_video();
            stopped(&host)
        }), "{stop}");
        host.run(toggle).unwrap();
        assert!(!state(toggle, &host).checked);
    }
    check::<bemu::multiface::Multiface2>(name!("expansion-multiface-toggle"), name!("multiface-stop"));
    check::<bemu::mirage::MirageImager>(name!("expansion-imager-toggle"), name!("imager-stop"));
}

/// The Play2CPC takes a cartridge, on which the CPC starts, and gives it back.
#[cfg(feature = "ext-play2cpc")]
#[test]
fn the_play2cpc_takes_a_cartridge() {
    use bemu::sound_cards::Play2Cpc;
    let mut host = Host::new();
    host.run(name!("expansion-play2cpc-toggle")).unwrap();
    assert!(!state(name!("play2cpc-eject"), &host).enabled);
    let file = std::env::temp_dir().join(format!("bemu-play2cpc-{}.cpr", std::process::id()));
    std::fs::write(&file, bemu::roms::PLUS_SYSTEM_ES.get()).unwrap();
    host.run_with(name!("play2cpc-select-cartridge"), Arg::Path(file.clone())).unwrap();
    std::fs::remove_file(&file).unwrap();
    let has_cartridge =
        |host: &Host| host.motherboard.expansion_port().unwrap().device::<Play2Cpc>().unwrap().cartridge().is_some();
    assert!(has_cartridge(&host) && host.settings.devices.play2cpc.is_some());
    host.run(name!("play2cpc-eject")).unwrap();
    assert!(!has_cartridge(&host) && host.settings.devices.play2cpc.is_none());
    host.run(name!("expansion-play2cpc-toggle")).unwrap();
    assert!(!state(name!("expansion-play2cpc-toggle"), &host).checked);
    host.run(name!("machine-platform-cpc6128plus")).unwrap();
    assert!(!state(name!("play2cpc-select-cartridge"), &host).enabled, "a CPC+ has its own port");
}

#[test]
fn a_cpc_plus_keeps_the_ram_and_gives_back_its_crtc() {
    let mut host = Host::new();
    // CRTC 3 is the ASIC's: a CPC cannot be given it
    assert!(!state(name!("machine-crtc-3"), &host).enabled);
    assert!(host.run(name!("machine-crtc-3")).is_err());
    host.run(name!("machine-crtc-2")).unwrap();
    host.motherboard.write_byte(0x9000, 0x42);
    host.run(name!("machine-platform-cpc6128plus")).unwrap();
    assert_eq!(host.motherboard.model(), CpcModel::Cpc6128Plus);
    assert_eq!(host.motherboard.crtc_type(), CrtcType::Crtc3);
    assert!(!state(name!("machine-crtc-1"), &host).enabled);
    assert_eq!(host.motherboard.read_byte(0x9000), 0x42);
    host.run(name!("machine-platform-cpc6128")).unwrap();
    assert_eq!(host.motherboard.crtc_type(), CrtcType::Crtc2);
    assert_eq!(host.motherboard.read_byte(0x9000), 0x42);
}

#[test]
fn shortcuts_toggle_what_they_name() {
    let mut host = Host::new();
    let shortcuts = commands::Shortcuts::default();
    let f4 = commands::Chord::parse("Emu+F4").unwrap();
    assert_eq!(shortcuts.command(f4, true), Some(name!("speed-max-toggle")));
    host.run(name!("speed-max-toggle")).unwrap();
    assert_eq!(host.settings.speed, Speed::Max);
    assert!(state(name!("speed-max-toggle"), &host).checked);
    host.run(name!("speed-max-toggle")).unwrap();
    assert_eq!(host.settings.speed, Speed::Factor(1.0));
    let f8 = commands::Chord::parse("Emu+F8").unwrap();
    assert_eq!(shortcuts.command(f8, true), Some(name!("debug-pause-toggle")));
    host.run(name!("debug-pause-toggle")).unwrap();
    assert!(host.debugger.paused());
    assert!(state(name!("debug-pause-toggle"), &host).checked);
    host.run(name!("debug-pause-toggle")).unwrap();
    assert!(!host.debugger.paused());
}

#[test]
fn input_commands_ask_their_argument() {
    let mut host = Host::new();
    let mut bus = CommandBus::default();
    bus.push_id(name!("debug-set-pc"));
    bus.run(&mut host);
    assert_eq!(bus.prompt().unwrap().id, name!("debug-set-pc"));
    bus.answer(Arg::Text("&4000".into()));
    bus.run(&mut host);
    assert_eq!(host.motherboard.pc(), 0x4000);
    assert_eq!(bus.recent().next(), Some(name!("debug-set-pc")));
}

#[test]
fn breakpoints_and_steps_go_through_the_debugger() {
    let mut host = Host::new();
    host.run_with(name!("memory-poke"), Arg::Text("&8000 00 00 CD 00 90 00".into()))
        .unwrap();
    host.run_with(name!("memory-poke"), Arg::Text("&9000 C9".into()))
        .unwrap();
    host.run_with(name!("debug-set-pc"), Arg::Text("&8000".into()))
        .unwrap();
    host.run_with(name!("breakpoint-add"), Arg::Text("&8005".into()))
        .unwrap();
    assert!(state(name!("breakpoints-clear"), &host).enabled);
    let mut steps = 0;
    while !host.debugger.paused() && steps < 1000 {
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
        steps += 1;
    }
    assert_eq!(host.motherboard.pc(), 0x8005);
    host.run(name!("breakpoints-clear")).unwrap();
    assert!(!state(name!("breakpoints-clear"), &host).enabled);
}

#[test]
fn adding_a_basic_line_breakpoint_keeps_the_statement_breakpoints() {
    let mut host = Host::new();
    bemu::basic_program::load(&mut host.motherboard, "10 PRINT 1:PRINT 2\n20 GOTO 10\n").unwrap();
    host.run_with(name!("breakpoint-toggle-basic"), Arg::Text("&0170".into()))
        .unwrap();
    host.run_with(name!("breakpoint-add-basic"), Arg::Number(20)).unwrap();
    assert_eq!(
        host.debugger.basic_line_breakpoints().iter().copied().collect::<Vec<_>>(),
        [20]
    );
    assert_eq!(
        host.debugger.basic_statement_breakpoints().iter().copied().collect::<Vec<_>>(),
        [0x0170]
    );
}

#[test]
fn a_configuration_round_trips() {
    let mut host = Host::new();
    host.run(name!("machine-crtc-1")).unwrap();
    host.run(name!("video-rendering-ctm")).unwrap();
    let file = std::env::temp_dir().join(format!("bemu-config-{}.json", std::process::id()));
    host.run_with(name!("config-save"), Arg::Path(file.clone()))
        .unwrap();
    let saved = std::fs::read_to_string(&file).unwrap();
    let _ = std::fs::remove_file(&file);
    assert!(saved.contains(name!("machine-crtc-1")), "{saved}");
    host.run(name!("config-reset")).unwrap();
    assert_eq!(host.motherboard.crtc_type(), CrtcType::Crtc0);
    host.run_with(
        name!("config-load"),
        Arg::Bytes {
            name: "c.json".into(),
            data: saved.into_bytes(),
        },
    )
    .unwrap();
    assert_eq!(host.motherboard.crtc_type(), CrtcType::Crtc1A);
}

/// Run until the debugger pauses (at most `limit` instructions).
fn run_until_paused(host: &mut Host, limit: usize) {
    for _ in 0..limit {
        if host.debugger.paused() {
            return;
        }
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
    }
}

#[test]
fn step_over_a_firmware_rst_returns_after_its_address() {
    let mut host = Host::new();
    // RST &18 (FAR CALL) &9010 ; NOP   with at &9010 a far address block to &9020: RET
    host.run_with(name!("memory-poke"), Arg::Text("&8000 DF 10 90 00".into()))
        .unwrap();
    host.run_with(name!("memory-poke"), Arg::Text("&9010 20 90 00".into()))
        .unwrap();
    host.run_with(name!("memory-poke"), Arg::Text("&9020 C9".into()))
        .unwrap();
    host.run_with(name!("debug-set-pc"), Arg::Text("&8000".into()))
        .unwrap();
    host.debugger.set_paused(true);
    host.run(name!("debug-step-over")).unwrap();
    run_until_paused(&mut host, 100_000);
    assert_eq!(host.motherboard.pc(), 0x8003);
}

#[test]
fn step_out_stops_when_the_routine_returns_even_at_the_top_of_the_stack() {
    let mut host = Host::new();
    // SP at &0000: the return address at &FFFE, RET makes SP wrap to &0000
    host.run_with(name!("memory-poke"), Arg::Text("&8000 CD 00 90 00".into()))
        .unwrap();
    host.run_with(name!("memory-poke"), Arg::Text("&9000 00 00 C9".into()))
        .unwrap();
    host.run_with(name!("z80-set-register"), Arg::Text("SP=0".into()))
        .unwrap();
    host.run_with(name!("debug-set-pc"), Arg::Text("&8000".into()))
        .unwrap();
    host.motherboard.execute_next_opcode_no_video(); // the CALL
    assert_eq!(host.motherboard.pc(), 0x9000);
    host.debugger.set_paused(true);
    host.run(name!("debug-step-out")).unwrap();
    run_until_paused(&mut host, 1000);
    assert_eq!(host.motherboard.pc(), 0x8003);
}

#[test]
fn a_stop_cancels_the_step_in_progress() {
    let mut host = Host::new();
    host.run_with(name!("memory-poke"), Arg::Text("&8000 00 00 00 00 18 FA".into()))
        .unwrap();
    host.run_with(name!("debug-set-pc"), Arg::Text("&8000".into()))
        .unwrap();
    host.run_with(name!("debug-run-to-address"), Arg::Text("&7000".into()))
        .unwrap();
    host.run(name!("debug-pause")).unwrap();
    assert!(!host.debugger.is_active(), "the run to &7000 is forgotten");
}

#[test]
fn a_model_change_keeps_what_was_chosen_beyond_the_model() {
    let mut host = Host::new();
    host.run(name!("machine-ram-576")).unwrap();
    host.run(name!("machine-disc-interface-none")).unwrap();
    host.run(name!("machine-platform-cpc464")).unwrap();
    assert_eq!(host.motherboard.total_ram_kb(), 576);
    assert!(!host.motherboard.has_disc_interface());
    host.run(name!("machine-platform-cpc6128")).unwrap();
    assert_eq!(host.motherboard.total_ram_kb(), 576);
    // the model's own: a 6128 gives a 464 its 64K, and no DDI-1 is invented
    let mut host = Host::new();
    host.run(name!("machine-platform-cpc464")).unwrap();
    assert_eq!(host.motherboard.total_ram_kb(), 64);
    assert!(!host.motherboard.has_disc_interface());
    assert!(!state(name!("machine-ram-64"), &host).checked);
    host.run(name!("machine-platform-cpc6128")).unwrap();
    assert!(
        !state(name!("machine-ram-64"), &host).enabled,
        "a 6128 has its own 128K"
    );
}

#[test]
fn a_configuration_runs_only_its_own_commands() {
    let mut host = Host::new();
    let config = r#"{ "crtc": "exit", "rendering": "video-rendering-ctm" }"#;
    let notes = match host.run_with(
        name!("config-load"),
        Arg::Bytes {
            name: "c.json".into(),
            data: config.as_bytes().to_vec(),
        },
    ) {
        Ok(Outcome::Done(Some(message))) => message,
        other => panic!("{other:?}"),
    };
    assert!(
        notes.contains("crtc: exit is not one of its values"),
        "{notes}"
    );
    assert!(host.requests.is_empty(), "exit was not run");
    assert!(state(name!("video-rendering-ctm"), &host).checked);
}

#[test]
fn a_drive_becomes_a_gotek() {
    use bemu::fdc::{DriveKind, FdcDrive};
    let mut host = Host::new();
    host.run(name!("drive-a-gotek")).unwrap();
    assert!(state(name!("drive-a-gotek"), &host).checked);
    assert!(!state(name!("drive-a-original"), &host).checked);
    let kind = host.motherboard.fdc().drive_kind(FdcDrive::A);
    assert_eq!(kind, DriveKind::Gotek);
    // both heads
    assert!(kind.is_double_sided());
    assert_eq!("gotek".parse::<DriveKind>(), Ok(DriveKind::Gotek));
}

#[test]
fn a_breakpoint_is_toggled_and_removed() {
    let mut host = Host::new();
    host.run_with(name!("breakpoint-toggle"), Arg::Number(0x4000))
        .unwrap();
    assert!(host.debugger.has_exec_breakpoint(0x4000, &host.motherboard));
    assert_eq!(
        host.debugger.exec_breakpoints_mapped(&host.motherboard),
        vec![0x4000]
    );
    host.run_with(name!("breakpoint-toggle"), Arg::Number(0x4000))
        .unwrap();
    assert!(!host.debugger.has_exec_breakpoint(0x4000, &host.motherboard));
    host.run_with(name!("breakpoint-add"), Arg::Text("&4100".into()))
        .unwrap();
    host.run_with(name!("breakpoint-remove"), Arg::Text("&4100".into()))
        .unwrap();
    assert_eq!(host.debugger.exec_breakpoint_count(), 0);
    assert!(host
        .run_with(name!("breakpoint-remove"), Arg::Text("&4100".into()))
        .is_err());
    // a memory breakpoint, removed by its number
    host.run_with(
        name!("breakpoint-add-advanced"),
        Arg::Text(r#"{"kind":"mem","access":"w","addr":49152}"#.into()),
    )
    .unwrap();
    host.run_with(name!("breakpoint-remove"), Arg::Text("#0".into()))
        .unwrap();
    assert!(!host.debugger.has_breakpoints());
}

#[test]
fn a_register_and_a_flag_are_set_from_the_window() {
    let mut host = Host::new();
    host.run_with(name!("z80-set-register"), Arg::Text("HL=49152".into()))
        .unwrap();
    assert_eq!(host.motherboard.hl(), 0xc000);
    let af = host.motherboard.af();
    host.run_with(name!("z80-set-register"), Arg::Text(format!("AF={}", af | 1)))
        .unwrap();
    assert_eq!(host.motherboard.af() & 1, 1);
    host.run_with(name!("z80-set-register"), Arg::Text("I=63".into()))
        .unwrap();
}

#[test]
fn a_breakpoint_of_the_manager_is_accepted() {
    // what the Breakpoints window's manager posts (cpclib-dap's ManagerBreakpoint::body)
    let mut host = Host::new();
    let body = r#"{"id":0,"label":"ink","kind":"io","access":"w","run":"stop","addr":16384,
        "mask":49152,"size":1,"value":64,"valmask":192,"condition":"A=1","after":2,"name":"ink"}"#;
    host.run_with(name!("breakpoint-add-advanced"), Arg::Text(body.into()))
        .unwrap();
    assert!(host.debugger.has_breakpoints());
    host.run_with(name!("breakpoint-add-raster"), Arg::Text("156,0".into()))
        .unwrap();
}

#[test]
fn a_typed_backslash_n_is_return() {
    // as typed in the palette: `\n` written with a backslash
    let mut host = Host::new();
    host.run_with(name!("autotype-text"), Arg::Text(r"POKE &9000,42\n".into()))
        .unwrap();
    for _ in 0..40_000_000 {
        if !host.debugger.is_typing() {
            break;
        }
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
    }
    host.frames(10);
    assert_eq!(host.motherboard.read_byte(0x9000), 42);
}

/// BASIC > Pause: only while a BASIC program runs, not at the prompt, nor once machine code
/// took the machine over (its own interrupt handler at &38).
#[test]
fn basic_pause_only_while_a_basic_program_runs() {
    let pause = |host: &Host| state(name!("basic-pause"), host).enabled;
    // (the CPC+ starts on its cartridge's menu, not BASIC)
    for platform in ["cpc464", "cpc664", "cpc6128"] {
        let mut host = Host::new();
        host.run(&format!("machine-platform-{platform}")).unwrap();
        run_t_states(&mut host, 4_000_000);
        assert!(!pause(&host), "{platform}: at the prompt");
        host.run_with(name!("autotype-text"), Arg::Text(r"10 GOTO 10\nRUN\n".into()))
            .unwrap();
        for _ in 0..40_000_000 {
            if !host.debugger.is_typing() {
                break;
            }
            host.motherboard.execute_next_opcode_no_video();
            host.debugger.after_instruction(&mut host.motherboard);
        }
        host.frames(10);
        assert!(pause(&host), "{platform}: the program runs");
        // a game's handler in place of the firmware's (EI / RET)
        host.motherboard.write_buffer(0x38, &[0xfb, 0xc9, 0x00]);
        assert!(!pause(&host), "{platform}: machine code took over");
    }
}

#[test]
fn a_pen_gets_an_ink_and_the_screen_a_mode() {
    let mut host = Host::new();
    host.run_with(name!("ga-set-ink"), Arg::Text("3 6".into()))
        .unwrap();
    host.run_with(name!("ga-set-ink"), Arg::Text("B 26".into()))
        .unwrap();
    assert_eq!(host.motherboard.ga_inks()[3].number(), 6);
    assert_eq!(host.motherboard.ga_inks()[16].number(), 26);
    assert!(host
        .run_with(name!("ga-set-ink"), Arg::Text("17 0".into()))
        .is_err());
    assert!(host
        .run_with(name!("ga-set-ink"), Arg::Text("1 27".into()))
        .is_err());
    host.run_with(name!("ga-set-mode"), Arg::Text("2".into())).unwrap();
    // from the next line (the firmware puts its own back at its next interrupt)
    assert_eq!(host.motherboard.ga_next_mode(), 2);
}

#[test]
fn the_history_is_recorded_on_demand() {
    let mut host = Host::new();
    assert!(!host.debugger.is_active());
    host.run(name!("history-record-toggle")).unwrap();
    assert!(host.debugger.is_active());
    for _ in 0..100 {
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
    }
    assert!(host.debugger.history().count() > 0);
    host.run(name!("history-record-toggle")).unwrap();
    assert!(!host.debugger.is_active());
}

/// Run with the debugger's checks, as the window does when it is active.
fn run_t_states(host: &mut Host, t_states: usize) {
    let end = host.motherboard.t_state_counter().value() + t_states;
    while host.motherboard.t_state_counter().value() < end {
        if host.debugger.paused() {
            return;
        }
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
    }
}

#[test]
fn a_reset_starts_basic_again_even_paused_after_a_program() {
    let mut host = Host::new();
    // the program: copy itself to P0B2, page &C2 (the main 64K gone) and loop, interrupts off
    let code = [
        0xf3, 0x01, 0xc6, 0x7f, 0xed, 0x49, 0x21, 0x00, 0x80, 0x11, 0x00, 0x40, 0x01, 0x20, 0x00,
        0xed, 0xb0, 0x01, 0xc2, 0x7f, 0xed, 0x49, 0xc3, 0x16, 0x80,
    ];
    host.motherboard.write_buffer(0x8000, &code);
    host.motherboard.tick_until_next_instruction();
    host.motherboard.set_pc(0x8000);
    run_t_states(&mut host, 100_000);
    assert_eq!(host.motherboard.mmr() & 0x3f, 2);
    // stopped in the debugger, then reset
    host.run(name!("debug-pause")).unwrap();
    for id in [name!("machine-reset-soft"), name!("machine-reset-hard")] {
        host.run(name!("debug-pause")).unwrap();
        host.run(id).unwrap();
        assert!(!host.debugger.paused(), "{id}: still paused");
        assert_eq!(host.motherboard.mmr() & 0x3f, 0, "{id}: the RAM paged back");
        // BASIC up again: it takes a typed POKE
        run_t_states(&mut host, 4_000_000);
        host.run_with(name!("autotype-text"), Arg::Text(r"POKE &9000,42\n".into()))
            .unwrap();
        run_t_states(&mut host, 8_000_000);
        assert_eq!(
            host.motherboard.read_byte(0x9000),
            42,
            "{id}: BASIC does not run"
        );
        host.motherboard.write_buffer(0x9000, &[0]);
    }
}

#[test]
fn a_shadow_register_is_set() {
    use bemu::z80::{HasValue, Reg16};
    let mut host = Host::new();
    host.run_with(name!("z80-set-register"), Arg::Text("BC'=&1234".into()))
        .unwrap();
    host.run_with(name!("z80-set-register"), Arg::Text("AF'=43981".into()))
        .unwrap();
    assert_eq!(host.motherboard.cpu().reg16(Reg16::Bc2).value(), 0x1234);
    assert_eq!(host.motherboard.cpu().reg16(Reg16::Af2).value(), 43981);
}

/// Two places given: the program is timed from one to the other, and goes on.
#[test]
fn the_way_between_two_places_is_timed() {
    let mut host = Host::new();
    host.run_with(name!("memory-poke"), Arg::Text("&8000 00 00 00 00 18 FA".into())).unwrap();
    host.run_with(name!("debug-set-pc"), Arg::Text("&8000".into())).unwrap();
    assert!(host.run_with(name!("counter-between"), Arg::Text("&8000".into())).is_err(), "two places");
    host.run_with(name!("counter-between"), Arg::Text("&8000 &8004 four nops".into())).unwrap();
    for _ in 0..200 {
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
    }
    let laps = host.debugger.laps("four nops");
    assert!(!host.debugger.paused() && laps.count > 30);
    assert_eq!((laps.least, laps.last), (4, 4));
}

/// A watch's "stop on change" is a write breakpoint on a value that differs: writing the value
/// already there does not stop the machine, writing another does.
#[test]
fn a_watch_stops_the_machine_when_its_value_changes() {
    let mut host = Host::new();
    // the byte at &9000 is 5; the program writes 5, 5, then 6 there
    host.run_with(name!("memory-poke"), Arg::Text("&9000 05".into()))
        .unwrap();
    host.run_with(
        name!("memory-poke"),
        Arg::Text("&8000 3E 05 32 00 90 3E 05 32 00 90 3E 06 32 00 90 18 FE".into()),
    )
    .unwrap();
    host.run_with(name!("debug-set-pc"), Arg::Text("&8000".into()))
        .unwrap();
    // the text the Watch window gives (ui/watch.rs)
    host.run_with(
        name!("breakpoint-add-advanced"),
        Arg::Text(
            "MEM,W,STOP,addr=36864,mask=65535,size=1,name=\"watch &9000 #0\",\
             condition=VALUE != OLDVALUE"
                .into(),
        ),
    )
    .unwrap();
    let mut steps = 0;
    while !host.debugger.paused() && steps < 1000 {
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
        steps += 1;
    }
    assert!(host.debugger.paused(), "the machine stopped");
    assert_eq!(
        host.motherboard.pc(),
        0x800f,
        "after the write of 6, not the writes of 5"
    );
    assert_eq!(host.motherboard.read_byte(0x9000), 6);
    // the breakpoint is found by its name (the window's checkbox)
    assert_eq!(host.debugger.advanced_named("watch &9000 #0"), Some(0));
}

/// CATRUN's ROM goes in its slot and out of it, and leaves there one that took its place.
#[cfg(feature = "app-catrun")]
#[test]
fn catrun_is_plugged_and_unplugged() {
    use bemu::roms::{load_rom, CATRUN_ROM, CATRUN_SLOT};
    let mut host = Host::new();
    let set = name!("rom-set-catrun");
    let in_slot = |host: &Host| host.motherboard.upper_rom(CATRUN_SLOT).map(|rom| rom[..0x4000].to_vec());
    host.run(set).unwrap();
    assert!(state(set, &host).checked);
    assert_eq!(in_slot(&host), Some(load_rom(CATRUN_ROM).unwrap()[..0x4000].to_vec()));
    host.run(set).unwrap();
    assert!(!state(set, &host).checked && in_slot(&host).is_none());
    host.motherboard.set_upper_rom(CATRUN_SLOT, Some(&load_rom("inner://amsdos").unwrap())).unwrap();
    assert!(!state(set, &host).checked, "another ROM is not CATRUN");
}

/// ParaDOS takes AMSDOS's slot, on either machine, and gives it back; the drives are 3.5" ones
/// meanwhile.
#[cfg(feature = "os-parados")]
#[test]
fn parados_takes_the_place_of_amsdos_and_gives_it_back() {
    let set = name!("rom-set-parados");
    for model in [CpcModel::Cpc6128, CpcModel::Cpc6128Plus] {
        let mut host = Host::new();
        let mut builder = bemu::motherboard::MotherboardBuilder::default();
        builder.set_model(model);
        host.motherboard = builder.build();
        let banner = |host: &mut Host| {
            host.motherboard.power_cycle();
            common::run_us(&mut host.motherboard, 3_000_000);
            common::screen_lines(&host.motherboard).iter().any(|line| line.contains("ParaDOS"))
        };
        let drives = |host: &Host, a: &str, b: &str| state(a, host).checked && state(b, host).checked;
        host.run(set).unwrap();
        assert!(state(set, &host).checked && banner(&mut host), "{model:?}");
        assert!(drives(&host, name!("drive-a-pc"), name!("drive-b-pc")), "3.5\" drives");
        host.run(set).unwrap();
        assert!(!state(set, &host).checked && !banner(&mut host), "{model:?}");
        assert!(drives(&host, name!("drive-a-original"), name!("drive-b-original")), "3\" drives");
    }
}

/// UniDOS comes out whole, whatever expansion is plugged now: its variant for an expansion (slot
/// 1) was fitted with the set, or put there since.
#[test]
fn the_unidos_set_is_removed_whole_even_with_a_variant_in_slot_1() {
    let mut host = Host::new();
    let unidos = bemu::roms::load_rom("inner://unidos").unwrap();
    let variant = bemu::roms::load_rom("inner://unidos-nova").unwrap();
    host.run(name!("rom-set-unidos")).unwrap();
    assert_eq!(host.motherboard.upper_rom(7).map(|r| r[..0x4000].to_vec()), Some(unidos[..0x4000].to_vec()));
    assert!(state(name!("rom-set-unidos"), &host).checked);
    // the variant of an expansion that was plugged when the set was fitted
    host.motherboard.set_upper_rom(1, Some(&variant)).unwrap();
    assert!(state(name!("rom-set-unidos"), &host).checked, "still fitted");
    host.run(name!("rom-set-unidos")).unwrap();
    for slot in [1u8, 7, 14, 15] {
        assert!(
            host.motherboard.upper_rom(slot).is_none()
                || host.motherboard.upper_rom(slot).is_some_and(|r| !r.starts_with(&unidos[..16]) && slot != 1),
            "slot {slot} still holds a ROM of the set"
        );
    }
    assert!(host.motherboard.upper_rom(1).is_none(), "the variant is gone");
    assert!(!state(name!("rom-set-unidos"), &host).checked, "no longer fitted");
    // and it can be fitted again
    host.run(name!("rom-set-unidos")).unwrap();
    assert!(state(name!("rom-set-unidos"), &host).checked);
}

/// UniDOS fitted beside an M4 moves the M4's ROM above 16 (in slot 6 it takes the discs over and
/// drive A is not found any more); removed, the ROM is back in 6.
#[cfg(all(feature = "ext-m4", feature = "os-unidos"))]
#[test]
fn unidos_moves_the_m4_rom_out_of_the_discs_way() {
    use bemu::m4::{M4Board, M4_ROM_SLOT, M4_ROM_SLOT_WITH_UNIDOS};
    let mut host = Host::new();
    let m4 = M4Board::with_bundled_rom_in_memory(bemu::m4::MemoryCard::new()).unwrap();
    host.motherboard.plug_expansion(Box::new(m4));
    let slot = |host: &Host| host.motherboard.expansion_port().and_then(|p| p.device::<M4Board>()).map(M4Board::slot);
    assert_eq!(slot(&host), Some(M4_ROM_SLOT));
    host.run(name!("rom-set-unidos")).unwrap();
    assert_eq!(slot(&host), Some(M4_ROM_SLOT_WITH_UNIDOS));
    host.run(name!("rom-set-unidos")).unwrap();
    assert_eq!(slot(&host), Some(M4_ROM_SLOT));
}

/// The M4's hack button: the Z80 takes an NMI into the NMI ROM of the card (here a few
/// instructions, not Duke's menu), which has &0000-&3FFF until it leaves the way Duke's does
/// (`C_NMIOFF`, then a write of the Gate Array's mode and ROM register from RAM); the program
/// stopped goes on. The board's reset button brings the card's root back and resets the CPC.
#[cfg(feature = "ext-m4")]
#[test]
fn the_m4_has_its_hack_and_reset_buttons() {
    use bemu::m4::{Hack, M4Board, MemoryCard};
    let mut rom = vec![0u8; 0x100];
    let code: [(usize, &[u8]); 3] = [
        // &0066: PUSH AF,BC,DE,HL; LD A,&5A; LD (&BF00),A; LD BC,&7F89; OUT (C),C (the lower ROM on)
        (0x66, &[0xf5, 0xc5, 0xd5, 0xe5, 0x3e, 0x5a, 0x32, 0x00, 0xbf, 0x01, 0x89, 0x7f, 0xed, 0x49]),
        // the way out copied to &BF10; C_NMIOFF sent; BC = &7F00 + the register the board watched
        (0x74, &[
            0x21, 0xa0, 0x00, 0x11, 0x10, 0xbf, 0x01, 0x06, 0x00, 0xed, 0xb0, // LDIR
            0x01, 0x00, 0xfe, 0xed, 0x49, 0x3e, 0x19, 0xed, 0x79, 0x3e, 0x43, 0xed, 0x79, // &FE00: 0, &19, &43
            0x06, 0xfc, 0xed, 0x49, // &FC00: run it
            0x3a, 0x40, 0x01, 0xf6, 0x80, 0x4f, 0x06, 0x7f, // LD A,(&0140); OR &80; LD C,A; LD B,&7F
            0xe1, 0xd1, 0xc3, 0x10, 0xbf, // POP HL; POP DE; JP &BF10
        ]),
        // the way out: OUT (C),C; POP BC; POP AF; RETN
        (0xa0, &[0xed, 0x49, 0xc1, 0xf1, 0xed, 0x45]),
    ];
    for (at, bytes) in code {
        rom[at..at + bytes.len()].copy_from_slice(bytes);
    }
    let card = MemoryCard::new();
    card.make_dir("games").unwrap();
    let board = |host: &Host| host.motherboard.expansion_port().unwrap().device::<M4Board>().unwrap().hack();

    let mut host = Host::new();
    assert!(host.run(name!("m4-hack")).is_err(), "no M4");
    assert!(!state(name!("m4-hack"), &host).enabled && !state(name!("m4-reset"), &host).enabled);
    host.motherboard.plug_expansion(Box::new(M4Board::with_bundled_rom_in_memory(card.clone()).unwrap()));
    host.run(name!("machine-reset-soft")).unwrap();
    host.frames(150);
    assert!(state(name!("m4-hack"), &host).enabled);
    // no NMI ROM on the card: the button says which file is missing
    let error = format!("{:?}", host.run(name!("m4-hack")).unwrap_err());
    assert!(error.contains("NMIROM.BIN"), "{error}");

    card.write_file("NMIROM.BIN", rom).unwrap();
    host.run(name!("m4-hack")).unwrap();
    assert_eq!(board(&host), Hack::Forced);
    assert!(!state(name!("m4-hack"), &host).enabled, "the menu runs");
    let mut seen = vec![Hack::Forced];
    for _ in 0..20_000 {
        host.motherboard.execute_next_opcode_no_video();
        if seen.last() != Some(&board(&host)) {
            seen.push(board(&host));
        }
    }
    assert_eq!(seen, [Hack::Forced, Hack::Lower, Hack::Leaving, Hack::Off]);
    assert_eq!(host.motherboard.read_byte(0xbf00), 0x5a, "the NMI ROM ran");
    // BASIC goes on: it takes what is typed
    host.run_with(name!("autotype-text"), Arg::Text(r"POKE &BF01,&A5\n".into())).unwrap();
    for _ in 0..40_000_000 {
        if !host.debugger.is_typing() {
            break;
        }
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
    }
    host.frames(10);
    assert_eq!(host.motherboard.read_byte(0xbf01), 0xa5, "the program stopped goes on");

    // the reset button: the card's root again, the CPC reset
    fn m4(host: &mut Host) -> &mut M4Board {
        host.motherboard.expansion_port_mut().unwrap().device_mut::<M4Board>().unwrap()
    }
    m4(&mut host).execute(&[0, 0x08, 0x43, b'g', b'a', b'm', b'e', b's', 0]);
    assert_eq!(m4(&mut host).path(), "/games");
    host.run(name!("m4-hack")).unwrap();
    host.run(name!("m4-reset")).unwrap();
    assert_eq!(m4(&mut host).path(), "/");
    assert_eq!(board(&host), Hack::Off);
    assert!(host.motherboard.pc() < 0x100, "the CPC is reset");
}

/// Debug > Memory block > Save as source, once the Access map has followed the program: the
/// firmware's routines in RAM at &B900 (where each interrupt goes through) are code where the
/// machine ran at BASIC's prompt and data where it did not; without the Access map every byte is
/// read as code.
#[test]
fn a_block_saved_as_a_source_has_code_where_the_program_ran() {
    let file = std::env::temp_dir().join(format!("bemu-source-{}.asm", std::process::id()));
    let mut host = Host::new();
    host.run_with(name!("memory-block-set"), Arg::Text("&B900 &BAFF".into())).unwrap();
    let save = |host: &mut Host| {
        host.run_with(name!("memory-block-disassemble"), Arg::Path(file.clone())).unwrap();
        std::fs::read_to_string(&file).unwrap()
    };
    let blind = save(&mut host);
    assert!(blind.contains("every byte read as code"), "{blind}");
    // (one db at most: an instruction cut by the end of the block)
    assert!(blind.matches("\tdb ").count() <= 1, "{blind}");

    for _ in 0..200_000 {
        host.debugger.watch_activity(&mut host.motherboard);
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
    }
    let text = save(&mut host);
    let _ = std::fs::remove_file(&file);
    assert!(text.contains("code where the program ran"), "{text}");
    // the interrupts ran there, not everywhere
    let ran = text.lines().filter(|line| line.contains("; B") && !line.contains("\tdb ")).count();
    let data = text.lines().filter(|line| line.contains("\tdb ")).count();
    assert!(ran >= 8 && data >= 3, "{ran} instructions, {data} lines of data:\n{text}");
    assert!(text.contains("not used"), "{text}");
}

/// The names, the comments and the operands kept as numbers are written in the project file each
/// time one changes, read back from it, and the comments are lines of a block saved as source.
#[test]
fn the_notes_of_a_program_are_kept_in_a_project_file() {
    let folder = std::env::temp_dir().join(format!("bemu-project-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let (project, source) = (folder.join("game.sym"), folder.join("block.asm"));
    let mut host = Host::new();
    // nothing to close yet; a file that does not exist starts a project
    assert!(!state(name!("project-close"), &host).enabled);
    let said = host.run_with(name!("project-open"), Arg::Path(project.clone())).unwrap();
    assert!(matches!(&said, Outcome::Done(Some(said)) if said.ends_with("a new project")), "{said:?}");
    assert!(state(name!("project-close"), &host).enabled && !project.exists());

    host.run_with(name!("label-set"), Arg::Text("&B900 entry".into())).unwrap();
    host.run_with(name!("comment-set"), Arg::Text("entry the firmware's  way in".into())).unwrap();
    host.run_with(name!("operand-number-toggle"), Arg::Number(0xb903)).unwrap();
    let kept = "entry equ #B900\n; comment #B900 the firmware's way in\n; number #B903\n";
    let text = std::fs::read_to_string(&project).unwrap();
    assert!(text.starts_with("; bemu project") && text.ends_with(kept), "{text}");
    // a name in place of the one the address had; what cannot be a name is refused
    host.run_with(name!("label-set"), Arg::Text("&B900 way_in".into())).unwrap();
    assert_eq!((host.debugger.symbols().own_name_at(0xb900), host.debugger.symbols().address_of("entry")), (Some("way_in"), None));
    assert!(host.run_with(name!("label-set"), Arg::Text("&B900 9lives".into())).is_err());
    assert!(host.run_with(name!("comment-set"), Arg::Text("nowhere a comment".into())).is_err());
    assert_eq!(host.debugger.symbols().own_name_at(0xb900), Some("way_in"));

    // the comment is a line of the block saved as source, above what it is about
    host.run_with(name!("memory-block-set"), Arg::Text("&B900 &B90F".into())).unwrap();
    host.run_with(name!("memory-block-disassemble"), Arg::Path(source.clone())).unwrap();
    let text = std::fs::read_to_string(&source).unwrap();
    assert!(text.contains("way_in\n\t; the firmware's way in\n\t"), "{text}");

    // another start: the project read back
    let mut other = Host::new();
    let said = other.run_with(name!("project-open"), Arg::Path(project.clone())).unwrap();
    assert!(matches!(&said, Outcome::Done(Some(said)) if said.ends_with("1 name(s), 2 note(s)")), "{said:?}");
    assert_eq!(other.debugger.notes(), host.debugger.notes());
    assert_eq!(other.debugger.symbols().own_name_at(0xb900), Some("way_in"));
    // the number named again, the comment and the name forgotten: the file follows
    other.run_with(name!("operand-number-toggle"), Arg::Number(0xb903)).unwrap();
    other.run_with(name!("comment-set"), Arg::Text("&B900".into())).unwrap();
    other.run_with(name!("label-set"), Arg::Text("&B900".into())).unwrap();
    let text = std::fs::read_to_string(&project).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");

    // saved elsewhere: that file is the project from then on; closed, nothing is written
    let elsewhere = folder.join("other.sym");
    other.run_with(name!("label-set"), Arg::Text("&4000 start".into())).unwrap();
    other.run_with(name!("project-save-as"), Arg::Path(elsewhere.clone())).unwrap();
    other.run_with(name!("comment-set"), Arg::Text("start here".into())).unwrap();
    assert!(std::fs::read_to_string(&elsewhere).unwrap().ends_with("start equ #4000\n; comment #4000 here\n"));
    assert!(!std::fs::read_to_string(&project).unwrap().contains("here"));
    other.run(name!("project-close")).unwrap();
    other.run_with(name!("comment-set"), Arg::Text("start there".into())).unwrap();
    assert!(std::fs::read_to_string(&elsewhere).unwrap().contains("; comment #4000 here\n"));
    assert_eq!(other.debugger.notes().comment_at(0x4000), Some("there"));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A block saved as a source assembles back (basm) into the bytes of the block: the ROMs and the
/// system RAM of a 6128, read as code from end to end, then with code told from data.
#[cfg(feature = "assembler")]
#[test]
fn a_block_saved_as_a_source_assembles_back() {
    use bemu_commands::assembler::{assemble, Source};
    let file = std::env::temp_dir().join(format!("bemu-back-{}.asm", std::process::id()));
    let mut host = Host::new();
    let check = |host: &mut Host, start: u16, end: u16, wanted: &str| {
        host.run_with(name!("memory-block-set"), Arg::Text(format!("&{start:04X} &{end:04X}"))).unwrap();
        host.run_with(name!("memory-block-disassemble"), Arg::Path(file.clone())).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        assert!(text.contains(wanted), "{start:04X}: {}", &text[..200]);
        let made = assemble(&Source { text, flavour: "basm".into(), ..Default::default() });
        let program = made.program.unwrap_or_else(|error| panic!("{start:04X}: {error}\n{:#?}", made.said));
        let memory: Vec<u8> = (start..=end).map(|at| host.motherboard.read_byte(at)).collect();
        assert_eq!(program.address, start);
        let first = program.bytes.iter().zip(&memory).position(|(a, b)| a != b);
        assert!(program.bytes == memory, "{start:04X}: {} bytes for {}, the first other at {first:?}", program.bytes.len(), memory.len());
    };
    for (start, end) in [(0x0000, 0x3fff), (0xa600, 0xbfff), (0xc000, 0xffff)] {
        check(&mut host, start, end, "every byte read as code");
    }
    for _ in 0..200_000 {
        host.debugger.watch_activity(&mut host.motherboard);
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
    }
    check(&mut host, 0xb900, 0xbaff, "code where the program ran");
}

/// Debug > History > Trace the bus: each instruction of the history then has the memory it read
/// and wrote and its I/O (a CALL: its return address pushed), which Save the history… writes.
#[test]
fn the_history_keeps_what_each_instruction_did_on_the_bus() {
    use bemu::motherboard::BusAccessKind;
    let file = std::env::temp_dir().join(format!("bemu-bus-{}.jsonl", std::process::id()));
    let mut host = Host::new();
    host.debugger.frame_completed(&host.motherboard);
    if !state(name!("history-record-toggle"), &host).checked {
        host.run(name!("history-record-toggle")).unwrap();
    }
    host.run_with(name!("history-set-size"), Arg::Text("20000".into())).unwrap();
    let run = |host: &mut Host, instructions: usize| {
        for _ in 0..instructions {
            host.motherboard.execute_next_opcode_no_video();
            host.debugger.after_instruction(&mut host.motherboard);
        }
    };
    // not asked: the instructions alone
    assert!(!state(name!("history-bus-toggle"), &host).checked);
    run(&mut host, 2_000);
    assert_eq!(host.debugger.history_bus().count(), host.debugger.history_entries().count());
    assert!(host.debugger.history_bus().all(<[_]>::is_empty));
    let before = host.debugger.history_entries().count();
    assert!(before > 1_000);

    host.run(name!("history-bus-toggle")).unwrap();
    assert!(state(name!("history-bus-toggle"), &host).checked);
    run(&mut host, 10_000);
    let entries: Vec<_> = host.debugger.history_entries().collect();
    let bus: Vec<Vec<_>> = host.debugger.history_bus().map(<[_]>::to_vec).collect();
    assert_eq!(entries.len(), bus.len());
    assert!(bus[..before].iter().all(Vec::is_empty), "those run before stay without");
    // every CALL nn pushed the address after it, high byte first (an interrupt taken once it
    // ended is in its record too: the board tells its acknowledge as an input)
    let mut calls = 0;
    for (entry, accesses) in entries.iter().zip(&bus).skip(before) {
        let own = accesses.iter().take_while(|access| access.kind != BusAccessKind::IoRead);
        let writes: Vec<_> = own.filter(|access| access.kind == BusAccessKind::MemoryWrite).collect();
        if entry.bytes[0] == 0xcd {
            let back = entry.pc.wrapping_add(3);
            assert_eq!(writes.len(), 2, "{entry:?} {accesses:?}");
            assert_eq!([writes[0].value, writes[1].value], back.to_be_bytes(), "{entry:?}");
            assert_eq!(writes[1].address, writes[0].address.wrapping_sub(1));
            calls += 1;
        }
    }
    assert!(calls > 10, "{calls} calls");
    let kinds = |kind| bus.iter().flatten().filter(|access| access.kind == kind).count();
    assert!(kinds(BusAccessKind::MemoryRead) > 100 && kinds(BusAccessKind::IoWrite) > 0, "the firmware reads and sets its chips");

    // in the file
    host.run_with(name!("history-save"), Arg::Path(file.clone())).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    let _ = std::fs::remove_file(&file);
    let lines: Vec<serde_json::Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(lines.len(), entries.len());
    let told = |kind: &str| {
        lines.iter().flat_map(|line| line["bus"].as_array().unwrap()).filter(|access| access["kind"] == kind).count()
    };
    assert_eq!(told("write"), kinds(BusAccessKind::MemoryWrite));
    assert_eq!(told("out"), kinds(BusAccessKind::IoWrite));
    // an input is the instruction's or an interrupt taken after it
    assert_eq!(told("in") + told("interrupt"), kinds(BusAccessKind::IoRead));
    assert!(told("interrupt") > 0, "an interrupt was taken");
    for line in &lines {
        let instruction = line["instruction"].as_str().unwrap().to_ascii_uppercase();
        let reads_port = instruction.starts_with("IN ") || ["INI", "IND", "INIR", "INDR"].contains(&instruction.as_str());
        let inputs = line["bus"].as_array().unwrap().iter().filter(|access| access["kind"] == "in").count();
        // (none for those run before the bus was traced)
        assert!(inputs <= usize::from(reads_port), "{line}");
    }
    // (the bytes after an opcode, read as data, are not told)
    assert!(told("read") < kinds(BusAccessKind::MemoryRead) && told("read") > 0);

    // off again: the next ones without
    host.run(name!("history-bus-toggle")).unwrap();
    run(&mut host, 100);
    let last: Vec<_> = host.debugger.history_bus().collect();
    assert!(last[last.len() - 100..].iter().all(|accesses| accesses.is_empty()));

    // asked again, it outlives a reset and a power cycle: the new run is traced from its start
    host.run(name!("history-bus-toggle")).unwrap();
    for reset in [name!("machine-reset-soft"), name!("machine-reset-hard")] {
        host.run(reset).unwrap();
        assert!(state(name!("history-bus-toggle"), &host).checked, "{reset}");
        run(&mut host, 3_000);
        assert_eq!(host.debugger.history_bus().count(), host.debugger.history_entries().count(), "{reset}");
        let traced = host.debugger.history_bus().filter(|accesses| !accesses.is_empty()).count();
        assert!(traced > 1_000, "{reset}: {traced} instructions with their accesses");
    }
}

/// Debug > History > Save the history…: nothing to save until instructions are kept, then a
/// file whose kind follows its extension, an instruction a line, the oldest first.
#[test]
fn the_history_is_saved_to_a_file() {
    let base = std::env::temp_dir().join(format!("bemu-history-{}", std::process::id()));
    let mut host = Host::new();
    host.debugger.frame_completed(&host.motherboard);
    if state(name!("history-record-toggle"), &host).checked {
        host.run(name!("history-record-toggle")).unwrap();
    }
    assert!(!state(name!("history-save"), &host).enabled);
    assert!(host.run_with(name!("history-save"), Arg::Path(base.with_extension("txt"))).is_err());

    host.run(name!("history-record-toggle")).unwrap();
    host.run_with(name!("history-set-size"), Arg::Text("500".into())).unwrap();
    for _ in 0..2_000 {
        host.motherboard.execute_next_opcode_no_video();
        host.debugger.after_instruction(&mut host.motherboard);
    }
    assert!(state(name!("history-save"), &host).enabled);
    let save = |host: &mut Host, extension: &str| {
        let file = base.with_extension(extension);
        host.run_with(name!("history-save"), Arg::Path(file.clone())).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        text
    };

    let kept = host.debugger.history_entries().count();
    assert!(kept > 100 && kept <= 500, "{kept}");
    let text = save(&mut host, "txt");
    let lines: Vec<&str> = text.lines().filter(|line| line.starts_with(' ')).collect();
    assert_eq!(lines.len(), kept, "{text}");
    // the first at 0 NOP, the last where the processor was
    assert!(lines[0].trim_start().starts_with("0  "), "{text}");
    let last = host.debugger.history_entries().last().unwrap().pc;
    assert!(lines[kept - 1].contains(&format!("  {last:04X}  ")), "{text}");

    let csv = save(&mut host, "csv");
    assert_eq!(csv.lines().count(), kept + 1, "{csv}");
    assert!(csv.starts_with("t_states,nop,address,"), "{csv}");

    let json = save(&mut host, "jsonl");
    let mut at = 0;
    for line in json.lines() {
        let entry: serde_json::Value = serde_json::from_str(line).unwrap();
        let nop = entry["nop"].as_u64().unwrap();
        assert!(nop >= at && entry["nops"].as_u64().unwrap() >= 1, "{line}");
        assert!(!entry["instruction"].as_str().unwrap().is_empty(), "{line}");
        at = nop;
    }
    assert_eq!(json.lines().count(), kept);
}

/// Debug > Code and memory > Name the firmware's entries: on at first, the entries of the
/// firmware have their names (cpclib's) wherever an address is named or asked, while the
/// jumpblock is in the RAM; the program's own symbols come first.
#[test]
fn the_firmware_entries_are_named() {
    let mut host = Host::new();
    let name = |host: &Host, at: u16| host.debugger.symbols().name_at(at).map(str::to_owned);
    assert!(state(name!("symbols-firmware-toggle"), &host).checked);
    host.debugger.frame_completed(&host.motherboard);
    assert_eq!(name(&host, 0xbb5a).as_deref(), Some("TXT_OUTPUT"));
    assert_eq!(host.debugger.symbols().len(), 0, "not among the program's symbols");
    // a name where an address is asked
    host.run_with(name!("breakpoint-add"), Arg::Text("km_wait_char".into())).unwrap();
    assert!(host.debugger.has_exec_breakpoint(0xbb06, &host.motherboard));

    host.run(name!("symbols-firmware-toggle")).unwrap();
    assert!(!state(name!("symbols-firmware-toggle"), &host).checked);
    assert_eq!(name(&host, 0xbb5a), None);
    host.run(name!("symbols-firmware-toggle")).unwrap();
    assert_eq!(name(&host, 0xbb5a).as_deref(), Some("TXT_OUTPUT"));

    // a program that took the jumpblock's place: its code is not the firmware's
    host.run_with(name!("memory-poke"), Arg::Text("&BB00 0".into())).unwrap();
    host.debugger.frame_completed(&host.motherboard);
    assert_eq!(name(&host, 0xbb5a), None);
}

/// File > Open music file: the song made into a program by cpclib-bndbuild (its tools downloaded
/// the first time: hence ignored, `cargo test -- --ignored` runs it), put in memory and started:
/// the AY plays, its registers change frame after frame.
#[cfg(feature = "music")]
#[test]
#[ignore = "downloads Arkos Tracker 3, CHIPNSFX and the YM players"]
fn songs_are_played() {
    let songs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rust.cpcdemotools/cpclib-bndbuild/tests");
    let mut failures = Vec::new();
    for song in ["ay_players/ym/Targhan - Hocus Pocus.ym", "at3/Targhan - Crtc - End part.aks", "chipnsfx/COLISEUM.CHP"] {
        let mut host = Host::new();
        let outcome = match host.run_with(name!("music-open"), Arg::Path(songs.join(song))) {
            Ok(outcome) => outcome,
            Err(e) => {
                failures.push(format!("{song}: {e:?}"));
                continue;
            }
        };
        eprintln!("{song}: {outcome:?}");
        let mut seen = std::collections::HashSet::new();
        for _ in 0..100 {
            host.frames(1);
            seen.insert((0..14).map(|r| host.motherboard.psg().register(r)).collect::<Vec<_>>());
        }
        if seen.len() <= 20 {
            failures.push(format!("{song}: the AY's registers took {} values", seen.len()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A folder for a test's files, and a data disc written there whose first byte is `mark`.
fn folder(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("bemu_commands_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn disc(file: &std::path::Path, mark: u8) -> String {
    let mut disc = bemu::disc_image::DiscImage::formatted_data();
    disc.track_mut(0, 0).unwrap().sectors[0].data[0] = mark;
    std::fs::write(file, disc.to_bytes()).unwrap();
    file.display().to_string()
}

fn mark_of(file: &str) -> u8 {
    bemu::disc_image::load_disc_file(file).unwrap().track(0, 0).unwrap().sectors[0].data[0]
}

/// The disc of `drive` written to, then saved where it has to be.
fn write_disc(host: &mut Host, drive: bemu::fdc::FdcDrive, mark: u8) {
    let edit = |disc: &mut bemu::disc_image::DiscImage| {
        disc.track_mut(0, 0).unwrap().sectors[0].data[0] = mark;
        Ok::<(), String>(())
    };
    host.motherboard.fdc_mut().edit_image(drive, edit).unwrap().unwrap();
    host.motherboard.save_modified_discs();
}

/// A blank disc is saved in its file whatever "Save discs automatically" says: the disc put in
/// after it is not, nor one the debug server puts in.
#[test]
fn a_disc_is_never_saved_in_the_file_of_the_one_before() {
    use bemu::fdc::FdcDrive;
    let dir = folder("discs");
    let blank = dir.join("blank.dsk").display().to_string();
    let game = disc(&dir.join("game.dsk"), 7);
    let mut host = Host::new();
    host.run_with(name!("drive-a-new-disc"), Arg::Text(blank.clone())).unwrap();
    write_disc(&mut host, FdcDrive::A, 1);
    host.run_with(name!("drive-a-insert-no-autorun"), Arg::Text(game.clone())).unwrap();
    write_disc(&mut host, FdcDrive::A, 2);
    assert_eq!((mark_of(&blank), mark_of(&game)), (1, 7));
    // the discs change drives, their files with them
    host.run_with(name!("drive-a-new-disc"), Arg::Text(blank.clone())).unwrap();
    host.run_with(name!("drive-b-select-disc"), Arg::Text(game.clone())).unwrap();
    let edit = |disc: &mut bemu::disc_image::DiscImage| {
        disc.track_mut(0, 0).unwrap().sectors[0].data[0] = 3;
        Ok::<(), String>(())
    };
    host.motherboard.fdc_mut().edit_image(FdcDrive::A, edit).unwrap().unwrap();
    host.run(name!("drives-swap")).unwrap();
    assert!(host.motherboard.fdc().is_modified(FdcDrive::B), "what was written before too");
    write_disc(&mut host, FdcDrive::A, 4);
    assert_eq!((mark_of(&blank), mark_of(&game)), (3, 7));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A disc the debug server put in a drive has no file here: "Save disc" does not write it in the
/// file of the one it replaced.
#[test]
fn a_disc_of_the_debug_server_has_no_file() {
    use bemu::fdc::FdcDrive;
    let dir = folder("sent");
    std::fs::create_dir_all(&dir).unwrap();
    let (game, other) = (disc(&dir.join("game.dsk"), 7), disc(&dir.join("other.dsk"), 8));
    let mut host = Host::new();
    host.run_with(name!("drive-a-insert-no-autorun"), Arg::Text(game.clone())).unwrap();
    assert_eq!(host.settings.media.discs[0].as_ref(), Some(&game));
    let sent = bemu::disc_image::load_disc_file(&other).unwrap();
    host.motherboard.insert_disc(FdcDrive::A, Some(sent));
    assert!(host.run(name!("drive-a-save-disc")).is_err());
    assert_eq!((mark_of(&game), host.settings.media.discs[0].clone()), (7, None));
    host.run_with(name!("drive-a-save-disc-as"), Arg::Text(game.clone())).unwrap();
    assert_eq!((mark_of(&game), host.settings.media.discs[0].as_ref()), (8, Some(&game)));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A drive is a Gotek by its kind; its key is remembered while it is another.
#[cfg(feature = "ext-gotek")]
#[test]
fn each_drive_may_be_a_gotek() {
    use bemu::fdc::FdcDrive;
    let dir = folder("goteks");
    let keys = ["a", "b"].map(|name| dir.join(name));
    for (key, mark) in keys.iter().zip(1..) {
        std::fs::create_dir_all(key).unwrap();
        disc(&key.join("game.dsk"), mark);
    }
    let mark = |host: &Host, drive| host.motherboard.fdc().image(drive).map(|disc| disc.track(0, 0).unwrap().sectors[0].data[0]);
    let mut host = Host::new();
    host.run(name!("drive-b-gotek")).unwrap();
    assert!(state(name!("drive-b-gotek"), &host).checked && !state(name!("drive-b-gotek-next"), &host).enabled);
    assert!(host.run(name!("drive-b-gotek-next")).is_err());
    host.run_with(name!("drive-b-gotek-key"), Arg::Path(keys[1].clone())).unwrap();
    assert!(host.run_with(name!("drive-a-gotek-key"), Arg::Path(keys[1].clone())).is_err(), "in the other drive");
    host.run_with(name!("drive-a-gotek-key"), Arg::Path(keys[0].clone())).unwrap();
    assert!(state(name!("drive-a-gotek"), &host).checked);
    assert_eq!((mark(&host, FdcDrive::A), mark(&host, FdcDrive::B)), (Some(1), Some(2)));
    host.run(name!("drive-b-pc")).unwrap();
    assert_eq!((mark(&host, FdcDrive::A), mark(&host, FdcDrive::B)), (Some(1), None));
    host.run(name!("drive-b-gotek")).unwrap();
    assert_eq!(mark(&host, FdcDrive::B), Some(2));
    host.run(name!("drive-b-gotek-key-remove")).unwrap();
    host.run(name!("drive-b-original")).unwrap();
    host.run(name!("drive-b-gotek")).unwrap();
    assert_eq!(mark(&host, FdcDrive::B), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The menus of a drive that is a Gotek.
#[cfg(feature = "ext-gotek")]
#[test]
fn the_discs_of_the_gotek_stay_on_its_key() {
    use bemu::fdc::FdcDrive;
    let dir = folder("gotek");
    let key = dir.join("key");
    std::fs::create_dir_all(&key).unwrap();
    let (one, two) = (disc(&key.join("one.dsk"), 1), disc(&key.join("two.dsk"), 2));
    let (game, copy) = (disc(&dir.join("game.dsk"), 7), dir.join("copy.dsk").display().to_string());
    let mark = |host: &Host, drive| host.motherboard.fdc().image(drive).map(|disc| disc.track(0, 0).unwrap().sectors[0].data[0]);
    let mut host = Host::new();
    host.run_with(name!("drive-a-gotek-key"), Arg::Path(key.clone())).unwrap();
    // "Save disc" with a file noted for the drive (a program can take the host's disc out)
    host.settings.media.discs[0] = Some(game.clone());
    let edit = |disc: &mut bemu::disc_image::DiscImage| {
        disc.track_mut(0, 0).unwrap().sectors[0].data[0] = 9;
        Ok::<(), String>(())
    };
    host.motherboard.fdc_mut().edit_image(FdcDrive::A, edit).unwrap().unwrap();
    host.run(name!("drive-a-save-disc")).unwrap();
    assert_eq!((mark_of(&game), mark_of(&one)), (7, 9));
    // "Save as" is a copy: the disc is still the key's
    host.settings.media.discs[0] = None;
    host.run_with(name!("drive-a-save-disc-as"), Arg::Text(copy.clone())).unwrap();
    assert_eq!((mark_of(&copy), host.settings.media.discs[0].clone()), (9, None));
    // the key's discs do not go to another drive
    assert!(!state(name!("drives-swap"), &host).enabled && host.run(name!("drives-swap")).is_err());
    assert_eq!((mark(&host, FdcDrive::A), mark(&host, FdcDrive::B)), (Some(9), None));
    // a disc of the host's in its drive stays there, and keeps its name, once the Gotek is out
    host.run_with(name!("drive-a-insert-no-autorun"), Arg::Text(game.clone())).unwrap();
    host.run(name!("drive-a-original")).unwrap();
    assert_eq!((mark(&host, FdcDrive::A), host.settings.media.discs[0].clone()), (Some(7), Some(game)));
    assert_eq!((mark_of(&one), mark_of(&two)), (9, 2));
    // nor does it lose its file to the buttons of a Gotek whose key has no image
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    host.run_with(name!("drive-a-gotek-key"), Arg::Path(empty)).unwrap();
    assert_eq!((mark(&host, FdcDrive::A), host.settings.media.discs[0].clone()), (None, None));
    host.run_with(name!("drive-a-insert-no-autorun"), Arg::Text(two.clone())).unwrap();
    host.run(name!("drive-a-gotek-next")).unwrap();
    assert_eq!((mark(&host, FdcDrive::A), host.settings.media.discs[0].clone()), (Some(2), Some(two)));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The X-MEM: a file that cannot be its flash leaves the card there, its firmware's file is the
/// firmware and the BASIC, its switches are those of the card.
#[cfg(feature = "ext-xmem")]
#[test]
fn the_xmem_takes_its_files() {
    use bemu::xmem::XMem;
    let dir = folder("xmem");
    let mut host = Host::new();
    let card = |host: &Host, place: u8| host.motherboard.expansion_port().unwrap().device::<XMem>().unwrap().rom(place)[0];
    host.run_with(name!("xmem-select-file"), Arg::Path(dir.join("flash.rom"))).unwrap();
    let mut firmware = vec![0x11; 0x8000];
    firmware[0x4000..].fill(0x22);
    for (name, bytes) in [("fw.rom", &firmware[..]), ("header.rom", &[&[0; 0x80][..], &[0x33; 0x4000]].concat()), ("large.bin", &[0; 600 * 1024])] {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let load = |host: &mut Host, place: u8, name: &str| {
        host.run_with(name!("xmem-set-rom"), Arg::Text(format!("{place}={}", dir.join(name).display())))
    };
    load(&mut host, 7, "fw.rom").unwrap();
    assert_eq!((card(&host, 7), card(&host, 0)), (0x11, 0x22));
    load(&mut host, 5, "header.rom").unwrap();
    assert_eq!(card(&host, 5), 0x33);
    assert!(load(&mut host, 5, "fw.rom").is_err() && card(&host, 5) == 0x33);
    assert!(host.run_with(name!("xmem-select-file"), Arg::Path(dir.join("large.bin"))).is_err());
    assert_eq!(card(&host, 7), 0x11, "still there");
    // a snapshot has the switches of its time
    let before = host.motherboard.device_states().0;
    host.run(name!("xmem-free-toggle")).unwrap();
    assert!(state(name!("xmem-free-toggle"), &host).checked);
    let records: Vec<_> = before.iter().map(|(code, data)| (*code, &data[..])).collect();
    host.motherboard.restore_device_states(&records).unwrap();
    assert!(!state(name!("xmem-free-toggle"), &host).checked);
    host.run(name!("xmem-free-toggle")).unwrap();
    assert!(host.motherboard.expansion_port().unwrap().device::<XMem>().unwrap().switches().writable);
    drop(host);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The set-ups of SymbOS: each plugs its cards, and only them, with the disc kept for them.
/// `BEMU_SYMBOS` is a folder with SymbOS installed in `card`, `BEMU_PICTURES` where to draw them, their
/// desktop, then with Notepad started from its disc by a double click; `BEMU_SET_UP` says one only.
#[cfg(all(feature = "os-symbos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
#[test]
fn the_set_ups_of_symbos() {
    use bemu_commands::commands::symbos_set_up;
    use bemu_commands::symbos::SetUp;
    let dir = folder("symbos");
    let real = std::env::var_os("BEMU_SYMBOS").map(std::path::PathBuf::from);
    let home = real.clone().unwrap_or_else(|| dir.join("home"));
    if real.is_none() {
        std::fs::create_dir_all(home.join("card/symbos/APPS")).unwrap();
        std::fs::write(home.join("card/SYMBOS.BIN"), b"system").unwrap();
        disc(&home.join("symbos.dsk"), 5);
    }
    for (set_up, expected) in [
        (SetUp::M4, [true, false, false, false]),
        (SetUp::XMass { mouse: false }, [false, true, false, false]),
        (SetUp::XMass { mouse: true }, [false, true, true, true]),
        (SetUp::Albireo { mouse: false }, [false, false, true, false]),
        (SetUp::Albireo { mouse: true }, [false, false, true, true]),
        (SetUp::Disc, [false; 4]),
    ] {
        if std::env::var("BEMU_SET_UP").is_ok_and(|only| only != format!("{set_up:?}")) {
            continue;
        }
        let mut host = Host::new();
        host.settings.autorun = false;
        // what was plugged before does not stay
        for previous in [SetUp::Albireo { mouse: true }, SetUp::M4, set_up] {
            symbos_set_up(&mut host, previous, &home).unwrap_or_else(|e| panic!("{previous:?}: {e}"));
        }
        let cards = [name!("expansion-m4-toggle"), name!("expansion-xmass-toggle"), name!("expansion-albireo-toggle"), name!("albireo-mouse-toggle")];
        assert_eq!(cards.map(|card| state(card, &host).checked), expected, "{set_up:?}");
        assert!(state(name!("rom-set-symbos"), &host).checked && host.motherboard.total_ram_kb() >= 576);
        // its clock: a Nova, unless the M4 has one
        assert_eq!(state(name!("expansion-nova-toggle"), &host).checked, set_up != SetUp::M4, "{set_up:?}");
        let typed = host.typed.take().unwrap();
        assert_eq!(typed, "|SYM\n");
        if let Ok(pictures) = std::env::var("BEMU_PICTURES") {
            use bemu_input::joystick_port::{Pointer, PICTURE_LINES, PICTURE_MODE1_PIXELS};
            let mb = &mut host.motherboard;
            mb.set_precision(bemu::motherboard::Precision::Nop);
            mb.power_cycle();
            let mut typist = bemu_basic::autorun::typist(&typed, mb);
            let mut frames = |mb: &mut Motherboard, count: usize, pointer: Pointer| {
                for _ in 0..count {
                    mb.pointer(&pointer);
                    let next = mb.t_state_counter().value() + 80_000;
                    while mb.t_state_counter().value() < next {
                        mb.execute_next_opcode_no_video();
                    }
                    typist.update(mb);
                }
            };
            let to = |dx: f32, dy: f32, left| Pointer {
                dx: dx / PICTURE_MODE1_PIXELS,
                dy: dy / PICTURE_LINES,
                buttons: [left, false, false],
                ..Default::default()
            };
            frames(mb, 45 * 50, Pointer::default());
            common::render_screen(mb, &format!("{pictures}/{set_up:?}.png"));
            let screen = |mb: &Motherboard| (0xc000..=0xffffu16).map(|at| mb.read_byte(at)).collect::<Vec<_>>();
            let desktop = screen(mb);
            // the top left corner, then Notepad's icon, with the mouse, or with the joystick
            let mut held = |mb: &mut Motherboard, keys: &[bemu::keyboard::CpcKey], count| {
                keys.iter().for_each(|&key| mb.keyboard_mut().set_pressed(key, true));
                frames(mb, count, Pointer::default());
                keys.iter().for_each(|&key| mb.keyboard_mut().set_pressed(key, false));
                frames(mb, 5, Pointer::default());
            };
            if expected[3] {
                frames(mb, 150, to(-4.0, -4.0, false));
                frames(mb, 70, to(1.0, 0.0, false));
                frames(mb, 10, to(0.0, 1.0, false));
                frames(mb, 25, Pointer::default());
                for left in [true, false, true, false] {
                    frames(mb, 5, to(0.0, 0.0, left));
                }
            } else {
                use bemu::keyboard::CpcKey::*;
                held(mb, &[Joy0Left, Joy0Up], 200);
                held(mb, &[Joy0Right], 28);
                held(mb, &[Joy0Down], 4);
                held(mb, &[Joy0Fire2], 5);
                held(mb, &[Joy0Fire2], 5);
            }
            frames(mb, 15 * 50, Pointer::default());
            let window = desktop.iter().zip(screen(mb)).filter(|(before, after)| *before != after).count();
            common::render_screen(mb, &format!("{pictures}/{set_up:?} started.png"));
            assert!(window > 2_000, "{set_up:?}: Notepad is open: {window} bytes changed");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The set-ups of FutureOS: each plugs its cards, with the ROMs for the machine and its language.
/// `BEMU_FUTUREOS` is a folder whose `downloads`, beside `futureos`, has its archives (else made up
/// here); `BEMU_PICTURES` where to draw them, the files of their disc listed.
#[cfg(all(feature = "os-futureos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-nova"))]
#[test]
fn the_set_ups_of_futureos() {
    use bemu_commands::commands::futureos_set_up;
    use bemu_commands::futureos::SetUp;
    use std::io::Write;
    let dir = folder("futureos");
    let real = std::env::var_os("BEMU_FUTUREOS").map(std::path::PathBuf::from);
    let home = real.clone().unwrap_or_else(|| dir.clone()).join("futureos");
    if real.is_none() {
        let downloads = dir.join("downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        let archive = |name: &str, files: &[(String, Vec<u8>)]| {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(downloads.join(name)).unwrap());
            for (name, data) in files {
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        };
        let mut roms = Vec::new();
        for (folder, kind) in [("FutureOS_ROMs_CPC6128", "FOSC"), ("FutureOS_ROMs_6128plus", "FOSP")] {
            for (language, mark) in [("E", 1), ("F", 2)] {
                for rom in ["A", "B", "C", "D"] {
                    let mut data = vec![0; 0x4000];
                    data[..3].copy_from_slice(&[1, 10, mark]);
                    data[0x18..0x1d].copy_from_slice(b"FDES\xcb");
                    // (its set-up bytes, in the ROM C)
                    data[0x100..0x108].copy_from_slice(&[0x72, 0xdf, 0x01, 0x0a, 0xdf, 0xed, 0x49, 0xe9]);
                    roms.push((format!("{folder}/{kind}-{language}-{rom}.ROM"), data));
                }
            }
            let mut shell = vec![2; 0x4000];
            shell[0x10..0x1c].copy_from_slice(b"Mass Storag\xe5");
            roms.push((format!("{folder}/FOSX-M4.ROM"), shell));
        }
        archive("FutureOS_System_.8_ROMs.zip", &roms);
        let disc = bemu::disc_image::DiscImage::formatted_data().to_bytes();
        archive("FutureOS_Utilities.zip", &[("OS_Apps_ENG_2026-11-24.dsk".to_owned(), disc)]);
        archive("M4-FutureOS.zip", &[("Apps/A.BIN".to_owned(), vec![0])]);
    }
    let cards = [name!("expansion-nova-toggle"), name!("expansion-m4-toggle"), name!("albireo-mouse-toggle"), name!("expansion-playcity-toggle")];
    for (set_up, expected) in [
        (SetUp::Nova, [true, false, false, false]),
        (SetUp::NovaMouse, [true, false, true, false]),
        (SetUp::NovaSound, [true, false, false, true]),
        (SetUp::M4, [false, true, false, false]),
    ] {
        let mut host = Host::new();
        host.settings.autorun = false;
        for previous in [SetUp::M4, set_up] {
            futureos_set_up(&mut host, previous, &home).unwrap_or_else(|e| panic!("{previous:?}: {e}"));
        }
        assert_eq!(cards.map(|card| state(card, &host).checked), expected, "{set_up:?}");
        assert!(state(name!("rom-set-futureos"), &host).checked);
        assert_eq!(host.motherboard.upper_rom(14).is_some(), set_up == SetUp::M4, "the shell of its card");
        assert_eq!(host.motherboard.fdc().has_disk(bemu::fdc::FdcDrive::A), set_up != SetUp::M4);
        if real.is_none() {
            // the M4's ROM number, and that there is one
            let c = host.motherboard.upper_rom(12).unwrap();
            let set = [c[0x100], c[0x100 - 19], c[0x100 - 20]];
            assert_eq!(set, if set_up == SetUp::M4 { [6, 0x40, 0x80] } else { [0x72, 0, 0] });
        }
        let typed = host.typed.take().unwrap();
        assert_eq!(typed, "|OS\n");
        if let Ok(pictures) = std::env::var("BEMU_PICTURES") {
            use bemu::keyboard::CpcKey;
            let mb = &mut host.motherboard;
            mb.set_precision(bemu::motherboard::Precision::Nop);
            mb.fdc_mut().set_realistic_timing(true);
            mb.power_cycle();
            let mut typist = bemu_basic::autorun::typist(&typed, mb);
            let mut held = |mb: &mut Motherboard, keys: &[CpcKey], frames: usize, then: usize| {
                for n in 0..frames + then {
                    if n == 0 || n == frames {
                        keys.iter().for_each(|&key| mb.keyboard_mut().set_pressed(key, n == 0));
                    }
                    let next = mb.t_state_counter().value() + 80_000;
                    while mb.t_state_counter().value() < next {
                        mb.execute_next_opcode_no_video();
                    }
                    if keys.is_empty() {
                        typist.update(mb);
                    }
                }
            };
            held(mb, &[], 0, 10 * 50);
            if set_up == SetUp::NovaMouse {
                for _ in 0..60 {
                    mb.pointer(&bemu_input::joystick_port::Pointer { dx: 0.005, dy: 0.005, ..Default::default() });
                    held(mb, &[], 0, 1);
                }
            }
            let keys = match set_up {
                SetUp::M4 => &[CpcKey::H, CpcKey::D][..],
                _ => &[CpcKey::Space, CpcKey::A, CpcKey::D],
            };
            for &key in keys {
                held(mb, &[key], 6, 150);
            }
            held(mb, &[], 0, 6 * 50);
            common::render_screen(mb, &format!("{pictures}/FutureOS {set_up:?}.png"));
        }
    }
    // its own language, its own machine; not a 464
    let mut host = Host::new();
    host.run(name!("machine-language-fr")).unwrap();
    futureos_set_up(&mut host, SetUp::Nova, &home).unwrap();
    if real.is_none() {
        assert_eq!(host.motherboard.upper_rom(10).unwrap()[2], 2);
    }
    host.run(name!("machine-platform-cpc464")).unwrap();
    assert!(futureos_set_up(&mut host, SetUp::Nova, &home).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The set-ups of impDOS, on an X-MASS: a new disc is formatted, one there is listed.
/// `BEMU_IMPDOS` is a folder whose `downloads` has its two ROMs (else made up here), which then format
/// the disc and save a program on it.
#[cfg(all(feature = "os-impdos", feature = "ext-m4", feature = "ext-albireo", feature = "ext-xmem"))]
#[test]
fn the_set_ups_of_impdos() {
    use bemu_commands::commands::impdos_set_up;
    use bemu_commands::impdos::{SetUp, ROMS};
    let dir = folder("impdos");
    let home = dir.join("impdos");
    std::fs::create_dir_all(dir.join("downloads")).unwrap();
    let real = std::env::var_os("BEMU_IMPDOS").map(std::path::PathBuf::from);
    for (_, url, name) in ROMS {
        let file = url.rsplit('/').next().unwrap();
        let rom = match &real {
            Some(real) => std::fs::read(real.join("downloads").join(file)).unwrap(),
            None => {
                // (after an AMSDOS header)
                let mut rom = vec![0; 0x80 + 0x4000];
                rom[0x80] = 2;
                rom[0xc0..0xc0 + name.len()].copy_from_slice(name);
                rom
            }
        };
        std::fs::write(dir.join("downloads").join(file), rom).unwrap();
    }
    let cards = [name!("expansion-xmass-toggle"), name!("expansion-albireo-toggle"), name!("expansion-m4-toggle")];
    for (set_up, expected) in [
        (SetUp::XMass, [true, false, false]),
        (SetUp::Albireo, [true, true, false]),
        (SetUp::M4, [true, false, true]),
    ] {
        let _ = std::fs::remove_file(home.join("xmass.img"));
        let mut host = Host::new();
        host.run(name!("rom-set-symbos")).unwrap();
        impdos_set_up(&mut host, set_up, &home).unwrap_or_else(|e| panic!("{set_up:?}: {e}"));
        assert_eq!(cards.map(|card| state(card, &host).checked), expected, "{set_up:?}");
        assert!(state(name!("rom-set-impdos"), &host).checked && !state(name!("rom-set-symbos"), &host).checked);
        let format = host.typed.take().unwrap();
        assert!(format.contains("|FORMAT"), "a new disc");
        if real.is_some() {
            let mb = &mut host.motherboard;
            mb.set_precision(bemu::motherboard::Precision::Nop);
            let play = |mb: &mut Motherboard, text: &str, seconds: usize| {
                let mut typist = bemu_basic::autorun::typist(text, mb);
                for _ in 0..seconds * 50 {
                    let next = mb.t_state_counter().value() + 80_000;
                    while mb.t_state_counter().value() < next {
                        mb.execute_next_opcode_no_video();
                    }
                    typist.update(mb);
                }
            };
            mb.power_cycle();
            play(mb, &format, 25);
            play(mb, "10 PRINT\nSAVE\"KEPT.BAS\n", 10);
            play(mb, "CLS\nCAT\n", 6);
            let lines = common::screen_lines(mb).join("\n");
            assert!(lines.contains("KEPT"), "{set_up:?}: {lines}");
        } else {
            std::fs::write(home.join("xmass.img"), [0]).unwrap();
        }
        // there is a disc now
        impdos_set_up(&mut host, set_up, &home).unwrap();
        assert_eq!(host.typed.take().as_deref(), Some("|P1\nCAT\n"));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
