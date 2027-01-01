//! CRO files: a cartridge or a set of ROMs, each a group; the one to put in the machine is asked
//! when there are several.

use bemu::commands::{Arg, ArgKind, Command, CommandError, CommandTarget, HostRequest, HostSettings, Outcome};
use bemu::debug_server::DebugServer;
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder};
use bemu::name;
use bemu::roms::cro::{Cro, Group, Machines, Rom, RomKind};
use bemu::typist::T_STATES_PER_SECOND;

struct Host {
    motherboard: Motherboard,
    debugger: DebugServer,
    settings: HostSettings,
    files: bool,
}

impl Host {
    fn new(model: &str) -> Self {
        let mut builder = MotherboardBuilder::default();
        builder.set_model(model.parse().unwrap());
        Self {
            motherboard: builder.build(),
            debugger: DebugServer::offline(),
            settings: HostSettings::default(),
            files: false,
        }
    }

    fn give(&mut self, id: &str, name: &str, data: &[u8]) -> Result<Outcome, CommandError> {
        let arg = Arg::Bytes { name: name.into(), data: data.to_vec() };
        Command::with_arg(bemu::commands::Id::parse(id).unwrap(), arg)?.execute(self)
    }

    fn group(&mut self, number: &str) -> Result<Outcome, CommandError> {
        Command::with_arg(name!("cro-group"), Arg::Text(number.into()))?.execute(self)
    }

    fn upper(&self, slot: u8) -> Option<u8> {
        self.motherboard.upper_rom(slot).map(|rom| rom[0x100])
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
    fn has_file_system(&self) -> bool {
        self.files
    }
}

/// A page of `byte`, whose start is `code`.
fn page(code: &[u8], byte: u8) -> Vec<u8> {
    let mut page = vec![byte; 0x4000];
    page[..code.len()].copy_from_slice(code);
    page
}

/// A group of cartridge pages, the first one starting with `code`.
fn cartridge(number: u32, label: &str, code: &[u8]) -> Group {
    let mut group = Group::new(number, label);
    group.roms = vec![Rom::new(RomKind::Bankable, 0, 0, "page 0", page(code, number as u8))];
    group
}

/// A set of ROMs: a lower one if `lower`, and the upper ones of `slots`, each full of its slot.
fn set(number: u32, label: &str, lower: bool, slots: &[u8]) -> Group {
    let mut group = Group::new(number, label);
    if lower {
        group.roms.push(Rom::new(RomKind::Low, 0, 0, "OS", page(&[], 0xee)));
    }
    for &slot in slots {
        let page_number = group.roms.len() as u32;
        group.roms.push(Rom::new(RomKind::High, u32::from(slot), page_number, "ROM", page(&[1], slot)));
    }
    group
}

fn cro(groups: Vec<Group>) -> Vec<u8> {
    Cro::from(groups).to_bytes()
}

/// `DI : HALT`.
const HELD: [u8; 2] = [0xf3, 0x76];

#[test]
fn the_group_is_asked_when_there_are_several() {
    let file = cro(vec![cartridge(1, "One", &HELD), cartridge(4, "Four", &HELD), set(9, "Tools", false, &[3])]);
    for id in ["file-open", "cartridge-insert"] {
        let mut host = Host::new("6128plus");
        let Ok(Outcome::NeedsArg(request)) = host.give(id, "games.cro", &file) else { panic!("{id}: not asked") };
        assert_eq!(request.id, name!("cro-group"));
        let ArgKind::Pick(groups) = &request.kind else { panic!("{id}: no list") };
        assert_eq!(groups.iter().map(|(number, _)| number.as_str()).collect::<Vec<_>>(), ["1", "4", "9"]);
        assert!(groups[1].1.contains("Four"), "{groups:?}");

        host.group("4").unwrap();
        assert_eq!(host.motherboard.cartridge().and_then(|cartridge| cartridge.group()).map(|g| g.number), Some(4));
        assert!(host.group("5").is_err());
        // a set stays with the cartridge there
        host.group("9").unwrap();
        assert_eq!(host.upper(3), Some(3));
        // and leaves its slots to the next one
        host.group("1").unwrap();
        assert_eq!(host.upper(3), None);
    }
}

/// A CPC has no cartridge port: a cartridge inserted makes it a CPC+, as File > Open file does.
#[test]
fn a_cartridge_makes_a_cpc_a_plus() {
    let mut cpr = b"RIFF\x0c\x40\0\0AMS!cb00\0\x40\0\0".to_vec();
    cpr.extend(page(&HELD, 0x5a));
    for (name, file) in [
        ("game.cpr", cpr),
        ("one.cro", cro(vec![cartridge(7, "Seven", &HELD)])),
    ] {
        for (model, then) in [
            ("6128", CpcModel::Cpc6128Plus),
            ("464plus", CpcModel::Cpc464Plus),
        ] {
            let mut host = Host::new(model);
            let id = bemu::commands::Id::parse("cartridge-insert").unwrap();
            assert!(bemu::commands::state(id, &host).enabled, "{model}");
            host.give("cartridge-insert", name, &file).unwrap();
            assert_eq!(host.motherboard.model(), then, "{name}");
            assert!(host.motherboard.cartridge().is_some(), "{name}");
            assert_eq!(host.settings.media.cartridge.as_deref(), Some(name));
        }
    }
}

#[test]
fn the_only_group_and_the_one_named_are_not_asked() {
    let mut host = Host::new("6128plus");
    let done = host.give("file-open", "one.cro", &cro(vec![cartridge(7, "Seven", &HELD)])).unwrap();
    assert!(matches!(done, Outcome::Done(_)));
    let two = cro(vec![cartridge(1, "One", &HELD), cartridge(2, "Two", &HELD)]);
    host.give("file-open", "two.cro#2", &two).unwrap();
    assert_eq!(host.motherboard.cartridge().and_then(|cartridge| cartridge.group()).map(|g| g.number), Some(2));
    assert!(host.give("file-open", "two.cro#3", &two).is_err());
}

/// The machine is the one the group is for, told, as the one there does not take it.
#[test]
fn the_machine_follows_the_group() {
    let mut for_464 = set(0, "464", true, &[0]);
    for_464.machines = "464".parse::<Machines>().unwrap();
    let mut for_gx = cartridge(1, "GX", &HELD);
    for_gx.machines = "GX4000".parse::<Machines>().unwrap();
    let file = cro(vec![for_464, for_gx, set(2, "Any", false, &[5])]);
    let mut host = Host::new("6128plus");
    let _ = host.give("file-open", "all.cro", &file).unwrap();
    let Ok(Outcome::Done(Some(told))) = host.group("0") else { panic!() };
    assert_eq!(host.motherboard.model(), CpcModel::Cpc464);
    assert!(told.contains("464"), "{told}");
    assert_eq!(host.motherboard.lower_rom().map(|rom| rom[0]), Some(0xee));
    host.group("2").unwrap();
    assert_eq!(host.motherboard.model(), CpcModel::Cpc464);
    assert_ne!(host.motherboard.lower_rom().map(|rom| rom[0]), Some(0xee), "the model's own again");
    host.group("1").unwrap();
    assert_eq!(host.motherboard.model(), CpcModel::Gx4000);
}

/// A program of a CRO asks what is in it and starts another group: two reads of page 0, then its
/// command, the low byte of the address of the third.
#[test]
fn a_program_starts_another_group() {
    // LD A,(&133C) : LD A,(&25C4) : LD A,(&0010+2) ... the mark of group 2 is written by its own page
    let mark = [0xf3, 0x3e, 0x42, 0x32, 0x00, 0x90, 0x18, 0xfe];
    let menu = Group { roms: vec![Rom::new(RomKind::Bankable, 0, 0, "menu", menu_page())], ..Group::new(0, "Menu") };
    let mut host = Host::new("6128plus");
    host.give("cartridge-insert", "menu.cro#0", &cro(vec![menu, cartridge(2, "Two", &mark)])).unwrap();
    let end = host.motherboard.t_state_counter().value() + T_STATES_PER_SECOND / 10;
    while host.motherboard.t_state_counter().value() < end {
        host.motherboard.execute_next_opcode_no_video();
    }
    let number = host.motherboard.cartridge().and_then(|cartridge| cartridge.group()).map(|group| group.number);
    assert_eq!(number, Some(2));
    assert_eq!(host.motherboard.read_bank_byte(2, 0x1000), Some(0x42));
}

/// The menu of [`a_program_starts_another_group`], run from RAM as a program does (its page 0 goes).
fn menu_page() -> Vec<u8> {
    // DI : LD HL,&0040 : LD DE,&8000 : LD BC,&40 : LDIR : JP &8000
    let boot = [0xf3, 0x21, 0x40, 0x00, 0x11, 0x00, 0x80, 0x01, 0x40, 0x00, 0xed, 0xb0, 0xc3, 0x00, 0x80];
    // LD C,2 : LD HL,&133C : LD DE,&25C4 : LD A,(HL) : LD A,(DE) : LD A,(&0010) : LD A,(&0002) : JP 0
    let choose = [0x21, 0x3c, 0x13, 0x11, 0xc4, 0x25, 0x7e, 0x1a, 0x3a, 0x10, 0x00, 0x3a, 0x02, 0x00, 0xc3, 0x00, 0x00];
    let mut page = page(&boot, 0);
    page[0x40..0x40 + choose.len()].copy_from_slice(&choose);
    page
}

/// A ROM of a CRO, wherever a ROM goes: asked among those of the file, or named.
#[test]
fn a_rom_of_a_cro_goes_in_a_slot() {
    let folder = std::env::temp_dir().join(format!("bemu-cro-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("set.cro");
    std::fs::write(&path, cro(vec![set(0, "Tools", true, &[3, 4])])).unwrap();
    let mut host = Host::new("6128");
    host.files = true;
    let load = |host: &mut Host, arg: String| Command::with_arg(name!("rom-load"), Arg::Text(arg)).unwrap().execute(host);
    let Ok(Outcome::NeedsArg(request)) = load(&mut host, format!("12={}", path.display())) else { panic!("not asked") };
    let ArgKind::Pick(roms) = &request.kind else { panic!("no list") };
    assert_eq!(roms.len(), 3);
    load(&mut host, roms[2].0.clone()).unwrap();
    assert_eq!(host.upper(12), Some(4));
    load(&mut host, format!("13={}#0:1", path.display())).unwrap();
    assert_eq!(host.upper(13), Some(3));
    let error = load(&mut host, format!("13={}#0:9", path.display())).unwrap_err();
    assert!(error.to_string().contains("no ROM 9 in this group"), "{error}");
}

/// The command line's and the hosts' way in: the choices to give, none when told or alone.
#[test]
fn the_groups_to_choose_from() {
    let two = cro(vec![cartridge(1, "One", &HELD), cartridge(2, "Two", &HELD)]);
    assert_eq!(bemu::cro::to_choose("two.cro", &two).len(), 2);
    assert!(bemu::cro::to_choose("two.cro#2", &two).is_empty());
    assert!(bemu::cro::to_choose("one.cro", &cro(vec![cartridge(1, "One", &HELD)])).is_empty());
    assert!(bemu::cro::to_choose("game.cpr", bemu::roms::PLUS_SYSTEM_UK.as_ref()).is_empty());
}
