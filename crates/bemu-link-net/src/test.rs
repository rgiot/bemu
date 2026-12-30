use super::*;
use bemu_base::model::CpcModel;
use bemu_chips::fdc::FdcDrive;
use bemu_chips::z80::{HasValue, Reg16};
use bemu_core::monitor::Monitor;
use bemu_core::motherboard::{MotherboardBuilder, Precision};
use bemu_ext_link::{Cable, CableEnd, Vn96, Wire};
use bemu_input::keyboard::CpcKey;
use bemu_media::disc_image::DiscImage;

/// A CPC with a program at &4000 and a Virtual Net 96, its switch on.
fn cpc(model: CpcModel, program: &[u8]) -> Motherboard {
    let mut machine = MotherboardBuilder::default().set_model(model).build();
    let mut device = Vn96::default();
    device.set_on(true);
    machine.plug_printer(Box::new(device));
    machine.write_buffer(0x4000, program);
    machine.cpu_mut().reg16_mut(Reg16::Pc).set(0x4000);
    machine.tick_until_next_instruction();
    machine
}

/// Writes 0 and &80 in turn on the port, `wait` apart, and keeps at &9000 on what it reads of the
/// wire, a loop of 9 to 10 microseconds: every change of the other is there, where it falls.
#[rustfmt::skip]
fn talker(wait: u8) -> Vec<u8> {
    vec![
        0xf3,                   // di
        0x21, 0x00, 0x90,       // ld hl,&9000
        0x16, 0x00,             // ld d,0
        // turn:
        0x01, 0x00, 0xef,       // ld bc,&EF00
        0xed, 0x51,             // out (c),d
        0x7a, 0xee, 0x80, 0x57, // ld a,d : xor &80 : ld d,a
        0x1e, wait,             // ld e,wait
        // read:
        0x06, 0xf5,             // ld b,&F5
        0xed, 0x78,             // in a,(c)
        0x77,                   // ld (hl),a
        0x23,                   // inc hl
        0xcb, 0xf4, 0xcb, 0xfc, // set 6,h : set 7,h (it stays in &C000 on)
        0x1d,                   // dec e
        0x20, 0xf3,             // jr nz,read
        0x18, 0xe6,             // jr turn
    ]
}

/// The CPCs run each to its next input have what they have when run a tick each in turn, by the
/// ticks as by the short cuts.
#[test]
fn run_to_their_inputs_they_do_what_they_do_tick_by_tick() {
    let start = || {
        let wire = Wire::default();
        let mut cpcs = [
            cpc(CpcModel::Cpc6128, &talker(3)),
            cpc(CpcModel::Cpc464, &talker(7)),
        ];
        for cpc in &mut cpcs {
            let device = cpc
                .printer_port_mut()
                .unwrap()
                .device_as_mut::<Vn96>()
                .unwrap();
            device.move_to(&wire);
            device.start_at(0);
        }
        cpcs
    };
    let mut ticks = start();
    for _ in 0..200_000 * 16 {
        for cpc in &mut ticks {
            cpc.tick();
        }
    }
    let read: Vec<Vec<u8>> = ticks
        .iter()
        .map(|cpc| cpc.ram_dump()[..0x10000].to_vec())
        .collect();
    assert!(read
        .iter()
        .all(|ram| ram[0xc000..].iter().any(|byte| byte & 0x40 == 0)));
    for precision in [Precision::Ga, Precision::Nop] {
        let [mut mine, other] = start();
        mine.set_precision(precision);
        let mut together = Together::new(vec![None, Some(Box::new(other))], &[0, 0], 0, 2);
        together.barrier = Some(10);
        for turn in 2..12 {
            for place in 0..2 {
                together.give_keys(place, turn, NO_KEY);
            }
        }
        let mut monitor = Monitor::debug();
        while !matches!(together.run(&mut mine, &mut monitor), Stop::Barrier) {}
        let other = together.others()[1].as_ref().unwrap();
        for (cpc, expected) in [&mine, other].into_iter().zip(&read) {
            let ram = &cpc.ram_dump()[..0x10000];
            let differ: Vec<usize> = (0..0x10000)
                .filter(|at| ram[*at] != expected[*at])
                .collect();
            // (they stop at an instruction's end, the ticks where they are)
            assert!(
                differ.len() <= 1,
                "{precision:?}: {} bytes, from {:x?}",
                differ.len(),
                differ.first()
            );
        }
    }
}

/// A machine given whole runs on as the one it is of: its discs (a write with them), its RAM.
#[test]
fn a_machine_given_runs_on_alike() {
    for model in [CpcModel::Cpc464, CpcModel::Cpc6128, CpcModel::Cpc6128Plus] {
        let mut machine = MotherboardBuilder::default().set_model(model).build();
        machine.set_audio_output(Some(bemu_chips::psg::AudioConfig {
            sample_rate: 44_100,
            stereo: true,
            dc_filter: true,
        }));
        machine.plug_printer(Box::<Vn96>::default());
        machine.insert_disc(FdcDrive::A, Some(DiscImage::formatted_data()));
        machine.run_unseen(4_000_000);
        let bytes = pack(&MachineImage::of(&machine).unwrap()).unwrap();
        let mut copy = unpack::<MachineImage>(&bytes).unwrap().build().unwrap();
        assert_eq!(
            machine.fdc().image(FdcDrive::A),
            copy.fdc().image(FdcDrive::A)
        );
        for cpc in [&mut machine, &mut copy] {
            cpc.keyboard_mut().set_pressed(CpcKey::A, true);
            cpc.run_unseen(2_000_000);
        }
        assert_eq!(fingerprint(&machine), fingerprint(&copy), "{model:?}");
        assert_eq!(machine.ram_dump(), copy.ram_dump());
    }
}

/// What a machine from the network says of itself is not believed.
#[test]
fn a_damaged_machine_is_refused() {
    let mut machine = MotherboardBuilder::default().build();
    machine.plug_printer(Box::<Vn96>::default());
    machine.insert_disc(FdcDrive::A, Some(DiscImage::formatted_data()));
    let whole = postcard::to_stdvec(&MachineImage::of(&machine).unwrap()).unwrap();
    // (never a panic, whatever byte is another)
    for at in (0..whole.len()).step_by(whole.len() / 300) {
        let mut damaged = whole.clone();
        damaged[at] ^= 0x5a;
        if let Ok(image) = postcard::from_bytes::<MachineImage>(&damaged) {
            let _ = image.build();
        }
    }
    assert!(unpack::<MachineImage>(&[0xff; 64]).is_err());
    assert!(unpack::<MachineImage>(&[]).is_err());
}

/// Only the same bemu, with the same link, is played with.
#[test]
fn another_version_is_refused() {
    let hello = |link| Message::hello(link, "");
    assert_eq!(hello(Link::Cable).refusal(Link::Cable, ""), None);
    assert!(hello(Link::VirtualNet)
        .refusal(Link::Cable, "")
        .unwrap()
        .contains("Virtual Net 96"));
    let mut other = hello(Link::Cable);
    if let Message::Hello { bemu, .. } = &mut other {
        *bemu = "0.9.0".to_owned();
    }
    let refusal = other.refusal(Link::Cable, "").unwrap();
    let mine = env!("CARGO_PKG_VERSION");
    assert!(refusal.contains(&format!("waits is {mine},")), "{refusal}");
    assert!(refusal.contains("joins is 0.9.0,"), "{refusal}");
}

/// Two builds of the same version whose machines differ: both players are told the two formats, and
/// which bemu is the older.
#[test]
fn both_are_told_the_versions() {
    use bemu_core::motherboard::STATE_VERSION;
    let machine = cpc(CpcModel::Cpc6128, &talker(3));
    for theirs in [STATE_VERSION - 1, STATE_VERSION + 1] {
        let host = Session::host(&machine, 0).unwrap();
        let stream = TcpStream::connect(("127.0.0.1", host.port().unwrap())).unwrap();
        let mut bemus = [Bemu::new(host, cpc(CpcModel::Cpc6128, &talker(3)))];
        let (says, said) = channel();
        let guest = wire::Peer::new(stream, 0, says, Duration::ZERO).unwrap();
        let mut hello = Message::hello(Link::VirtualNet, "");
        if let Message::Hello { state, .. } = &mut hello {
            *state = theirs;
        }
        guest.say(hello);
        let mut told = None;
        run_until(&mut bemus, "the refusal", |_| {
            if let Ok((_, Event::Said(Message::Refused(why)))) = said.try_recv() {
                told = Some(why);
            }
            told.is_some()
        });
        let told = told.unwrap();
        for format in [STATE_VERSION, theirs] {
            assert!(
                told.contains(&format!("machine format {format},")),
                "{told}"
            );
        }
        let (waits, joins) = told.split_once("; the one that joins").unwrap();
        assert_eq!(
            waits.contains("the older"),
            theirs > STATE_VERSION,
            "{told}"
        );
        assert_eq!(
            joins.contains("the older"),
            theirs < STATE_VERSION,
            "{told}"
        );
        let noted = bemus[0].notes.iter().any(|note| note.contains(&told));
        assert!(noted, "{:?}", bemus[0].notes);
    }
}

/// A CPC with a card, or without a link, is not given.
#[test]
fn what_cannot_be_given_is_said() {
    let mut machine = MotherboardBuilder::default().build();
    assert!(MachineImage::of(&machine)
        .err()
        .unwrap()
        .contains("plug the Virtual Net 96"));
    machine.plug_printer(Box::<Vn96>::default());
    machine.plug_joystick_port(Box::<bemu_core::mice::AmxMouse>::default());
    let error = MachineImage::of(&machine).err().unwrap();
    assert!(error.contains("unplug it first"), "{error}");
}

/// Runs the bemus' sessions, each its frames as its own computer would, until `until` says so.
struct Bemu {
    session: Session,
    machine: Motherboard,
    monitor: Monitor,
    notes: Vec<String>,
    frames: usize,
}

impl Bemu {
    fn new(session: Session, machine: Motherboard) -> Self {
        Self {
            session,
            machine,
            monitor: Monitor::debug(),
            notes: Vec::new(),
            frames: 0,
        }
    }

    fn turn(&mut self) {
        match self.session.run_frame(&mut self.machine, &mut self.monitor) {
            Ran::Alone => self.machine.run_unseen(80_000),
            Ran::Frame(_) => self.frames += 1,
            Ran::Waiting => {}
        }
        self.notes.extend(self.session.take_notes());
    }
}

fn run_until(bemus: &mut [Bemu], what: &str, mut until: impl FnMut(&[Bemu]) -> bool) {
    // (long: only for a session that hangs, not for a slow computer)
    let give_up = Instant::now() + Duration::from_secs(300);
    while !until(bemus) {
        for bemu in bemus.iter_mut() {
            bemu.turn();
        }
        let notes: Vec<_> = bemus
            .iter()
            .map(|bemu| (&bemu.notes, bemu.session.status()))
            .collect();
        assert!(Instant::now() < give_up, "{what}: {notes:?}");
    }
}

/// Bemus whose CPCs run `programs`, linked over the network of this computer.
fn linked(machines: Vec<Motherboard>, lag: Duration) -> Vec<Bemu> {
    let mut machines = machines.into_iter();
    let first = machines.next().unwrap();
    let host = Session::host(&first, 0).unwrap().with_lag(lag);
    let address = format!("127.0.0.1:{}", host.port().unwrap());
    let mut bemus = vec![Bemu::new(host, first)];
    for machine in machines {
        let guest = Session::join(&machine, &address).unwrap().with_lag(lag);
        bemus.push(Bemu::new(guest, machine));
        let players = bemus.len();
        run_until(&mut bemus, "they are linked", |bemus| {
            bemus.iter().all(|bemu| bemu.session.players() == players)
        });
    }
    bemus
}

/// The machines each bemu has, by place: this bemu's own among the others.
fn sums(bemu: &Bemu) -> Vec<(u64, Vec<u64>)> {
    bemu.session.play.as_ref().map_or_else(Vec::new, |play| {
        play.sums
            .iter()
            .filter_map(|(turn, sums)| {
                Some((*turn, sums.iter().copied().collect::<Option<Vec<u64>>>()?))
            })
            .collect()
    })
}

/// The number of the start the bemus are at, and that no difference was found.
fn assert_alike(bemus: &[Bemu]) {
    for bemu in bemus {
        assert!(
            !bemu.notes.iter().any(|note| note.contains("not the same")),
            "{:?}",
            bemu.notes
        );
        assert!(!bemu.session.is_over(), "{:?}", bemu.notes);
    }
}

/// Three CPCs of three bemus: each has the wire of all three, the keys of each reach the CPC it
/// is of in every bemu, and no bemu ever finds another machine than the others have.
#[test]
fn three_bemus_have_the_same_cpcs() {
    let machines = [
        (CpcModel::Cpc6128, 3),
        (CpcModel::Cpc464, 5),
        (CpcModel::Cpc6128, 7),
    ];
    let machines = machines.map(|(model, wait)| cpc(model, &talker(wait)));
    let mut bemus = linked(machines.into(), Duration::ZERO);
    bemus[1]
        .machine
        .keyboard_mut()
        .set_pressed(CpcKey::Space, true);
    let from = bemus[0].frames;
    run_until(&mut bemus, "three seconds", |bemus| {
        bemus[0].frames >= from + 150
    });
    assert!(!sums(&bemus[0]).is_empty(), "they were compared");
    assert_alike(&bemus);
    // (the wire is of three: each reads zeros that are not its own)
    let read = |bemu: &Bemu| bemu.machine.ram_dump()[0xc000..0x10000].to_vec();
    assert!(bemus
        .iter()
        .all(|bemu| read(bemu).iter().any(|byte| byte & 0x40 == 0)));
}

/// Over a network that takes 60 ms each way, the CPCs run at their speed, their keys later: the
/// frames do not wait for the network, which has the keys of the turns to come on its way.
#[test]
fn a_slow_network_makes_the_keys_late_not_the_cpcs() {
    const LAG: Duration = Duration::from_millis(60);
    /// The time of a frame, in what a CPC alone takes to run it: each bemu has two CPCs, linked.
    const PACE: u32 = 6;
    // each on its thread, a frame every 20 ms as a window has it
    let both = std::sync::Arc::new(std::sync::Barrier::new(2));
    let play = |mut machine: Motherboard, session: Session, both: &std::sync::Barrier| {
        // (on the ticks, four CPCs in this build ask more than two cores have: see `speed`)
        machine.set_precision(Precision::Nop);
        // a frame every 20 ms, or less often on a computer too slow for that (the tests of a pull
        // request run on one, several at a time): from what a CPC alone takes there
        let mut sample = cpc(CpcModel::Cpc6128, &talker(3));
        sample.set_precision(Precision::Nop);
        both.wait();
        let alone = Instant::now();
        sample.run_unseen(10 * 80_000);
        let pace = Duration::from_micros(19_968).max(alone.elapsed() / 10 * PACE);
        let mut bemu = Bemu::new(session.with_lag(LAG), machine);
        while bemu.session.players() < 2 {
            bemu.turn();
        }
        let delay = bemu.session.play.as_ref().unwrap().delay();
        let (start, from) = (Instant::now(), bemu.frames);
        while start.elapsed() < Duration::from_secs(4) {
            let due = start + pace * (bemu.frames - from) as u32;
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            bemu.turn();
        }
        // (the first to end does not leave the other alone)
        both.wait();
        assert_alike(std::slice::from_ref(&bemu));
        let asked = (4.0 / pace.as_secs_f64()) as usize;
        (bemu.frames - from, asked, delay)
    };
    let (tell, port) = channel();
    let ends = both.clone();
    let host = std::thread::spawn(move || {
        let machine = cpc(CpcModel::Cpc6128, &talker(3));
        let session = Session::host(&machine, 0).unwrap();
        tell.send(session.port().unwrap()).unwrap();
        play(machine, session, &ends)
    });
    let port = port.recv().unwrap();
    let guest = std::thread::spawn(move || {
        let machine = cpc(CpcModel::Cpc6128, &talker(5));
        let session = Session::join(&machine, &format!("127.0.0.1:{port}")).unwrap();
        play(machine, session, &both)
    });
    for thread in [host, guest] {
        let (frames, asked, delay) = thread.join().unwrap();
        eprintln!("{frames} frames of {asked}, keys {delay} turns later");
        // (more on a busy computer, whose answers are late)
        assert!(delay >= 5, "{delay} turns for 60 ms");
        // (a frame that waited for the keys to go and come would take 120 ms: 33 of 200)
        assert!(
            frames * 2 >= asked,
            "{frames} frames of {asked} in four seconds"
        );
    }
}

/// A user changes their CPC (a byte, a disc): the others have it as it is now, and play on.
#[test]
fn a_change_reaches_the_others() {
    let machines = [
        cpc(CpcModel::Cpc6128, &talker(3)),
        cpc(CpcModel::Cpc6128, &talker(5)),
    ];
    let mut bemus = linked(machines.into(), Duration::ZERO);
    for changer in [0, 1] {
        bemus[changer]
            .machine
            .write_byte(0x8123, 0x42 + changer as u8);
        bemus[changer]
            .machine
            .insert_disc(FdcDrive::B, Some(DiscImage::formatted_data()));
        let reader = 1 - changer;
        run_until(&mut bemus, "the change", |bemus| {
            let copy = bemus[reader]
                .session
                .play
                .as_ref()
                .and_then(|play| play.others()[changer].as_ref());
            copy.is_some_and(|copy| {
                copy.read_byte(0x8123) == 0x42 + changer as u8
                    && copy.fdc().image(FdcDrive::B).is_some()
            })
        });
    }
    let from = bemus[1].frames;
    run_until(&mut bemus, "two seconds more", |bemus| {
        bemus[1].frames >= from + 100
    });
    assert_alike(&bemus);
}

/// A machine that is not the same any more is found, and put right from its owner's.
#[test]
fn a_difference_is_found_and_mended() {
    let machines = [
        cpc(CpcModel::Cpc6128, &talker(3)),
        cpc(CpcModel::Cpc6128, &talker(5)),
    ];
    let mut bemus = linked(machines.into(), Duration::ZERO);
    let play = bemus[0].session.play.as_mut().unwrap();
    play.others_mut()[1]
        .as_mut()
        .unwrap()
        .write_byte(0x8123, 0x99);
    run_until(&mut bemus, "the difference", |bemus| {
        bemus[0]
            .notes
            .iter()
            .any(|note| note.contains("not the same"))
    });
    run_until(&mut bemus, "the CPC again", |bemus| {
        let play = bemus[0].session.play.as_ref();
        play.is_some_and(|play| {
            play.others()[1]
                .as_ref()
                .is_some_and(|copy| copy.read_byte(0x8123) == 0)
        })
    });
}

/// A bemu leaves: the others go on, the last one alone, its wire its own again.
#[test]
fn a_bemu_leaves() {
    let machines = [3, 5, 7].map(|wait| cpc(CpcModel::Cpc6128, &talker(wait)));
    let mut bemus = linked(machines.into(), Duration::ZERO);
    let mut gone = bemus.remove(1);
    gone.session.leave(&mut gone.machine);
    run_until(&mut bemus, "two are left", |bemus| {
        bemus.iter().all(|bemu| bemu.session.players() == 2)
    });
    // the host goes: the one that is left is told
    let host = bemus.remove(0);
    drop(host.session);
    run_until(&mut bemus, "the end", |bemus| bemus[0].session.is_over());
    assert_eq!(bemus[0].session.players(), 1);
    let device = bemus[0]
        .machine
        .printer_port()
        .unwrap()
        .device_as::<Vn96>()
        .unwrap();
    assert_eq!(device.others(), 0);
}

/// The place of a bemu is the one it started at: the keys on their way when another leaves are not
/// given to it.
#[test]
fn a_bemu_keeps_its_place_until_the_next_start() {
    let machines = [3, 5, 7].iter().map(|&wait| cpc(CpcModel::Cpc6128, &talker(wait))).collect();
    let mut bemus = linked(machines, Duration::ZERO);
    let places = |bemu: &Bemu| match &bemu.session.role {
        Role::Host { guests, .. } => guests.iter().map(|guest| (guest.number, guest.place)).collect::<Vec<_>>(),
        Role::Guest { .. } => unreachable!(),
    };
    let before = places(&bemus[0]);
    assert_eq!(before.iter().map(|(_, place)| *place).collect::<Vec<_>>(), [1, 2]);
    bemus[0].session.dismiss(before[0].0, None);
    assert_eq!(places(&bemus[0]), before[1..]);
    bemus.remove(1);
    run_until(&mut bemus, "two are left", |bemus| bemus.iter().all(|bemu| bemu.session.players() == 2));
    assert_eq!(places(&bemus[0]), [(before[1].0, 1)]);
}

/// Two CPCs on the crossed cable; a third is not taken, nor one with the other link.
#[test]
fn the_cable_takes_two() {
    let with_cable = || {
        let mut machine = MotherboardBuilder::default().build();
        machine.plug_printer(Box::new(CableEnd::on(&Cable::default()).unwrap()));
        machine
    };
    let mut bemus = linked(vec![with_cable(), with_cable()], Duration::ZERO);
    let address = format!("127.0.0.1:{}", bemus[0].session.port().unwrap());
    for (machine, why) in [
        (with_cable(), "2 CPCs are linked already"),
        (cpc(CpcModel::Cpc6128, &talker(3)), "Link cable"),
    ] {
        let third = Session::join(&machine, &address).unwrap();
        bemus.push(Bemu::new(third, machine));
        run_until(&mut bemus, "the refusal", |bemus| {
            bemus[2].session.is_over()
        });
        let third = bemus.pop().unwrap();
        assert!(
            third.notes.iter().any(|note| note.contains(why)),
            "{:?}",
            third.notes
        );
    }
    assert!(bemus.iter().all(|bemu| bemu.session.players() == 2));
}

/// The CPC of an address with a code is only joined by those that have the whole of it.
#[test]
fn an_address_is_needed_whole() {
    let machines = [3, 5, 7].map(|wait| cpc(CpcModel::Cpc6128, &talker(wait)));
    let [first, second, third] = machines;
    let host = Session::wait_for(&first, 0, "k7m2qx".to_owned()).unwrap();
    let at = format!("127.0.0.1:{}", host.port().unwrap());
    let guest = Session::join(&second, &at).unwrap();
    let mut bemus = vec![Bemu::new(host, first), Bemu::new(guest, second)];
    run_until(&mut bemus, "the refusal", |bemus| {
        bemus[1].session.is_over()
    });
    assert!(
        bemus[1]
            .notes
            .iter()
            .any(|note| note.contains("not complete")),
        "{:?}",
        bemus[1].notes
    );
    let guest = Session::join(&third, &format!("{at}/k7m2qx")).unwrap();
    bemus[1] = Bemu::new(guest, third);
    run_until(&mut bemus, "they are linked", |bemus| {
        bemus.iter().all(|bemu| bemu.session.players() == 2)
    });
}

/// How long the CPCs of a session take, beside what they take each on its own (a measure, not a
/// test).
#[test]
#[ignore = "a measure"]
fn speed() {
    const TURNS: u64 = 50;
    let basic = || {
        let mut machine = MotherboardBuilder::default().build();
        machine.plug_printer(Box::<Vn96>::default());
        machine.run_unseen(4_000_000);
        machine
    };
    let polls = || cpc(CpcModel::Cpc6128, &talker(3));
    let makes: [(&str, &dyn Fn() -> Motherboard); 2] =
        [("BASIC", &basic), ("polling the wire", &polls)];
    for (what, make) in makes {
        for precision in [Precision::Ga, Precision::Auto] {
            let (mut mine, mut other) = (make(), make());
            mine.set_precision(precision);
            other.set_precision(Precision::Nop);
            let mut monitor = Monitor::debug();
            let start = Instant::now();
            let ends =
                [&mine, &other].map(|cpc| cpc.t_state_counter().value() + (TURNS * TURN) as usize);
            while mine.t_state_counter().value() < ends[0] {
                let _ = monitor.run_to_frame(&mut mine, None, ends[0]);
            }
            other.run_to(
                &mut |_: (bemu_chips::ga::RgbLevels, bemu_chips::ga::Sync)| {},
                ends[1],
            );
            let alone = start.elapsed();
            let mut together = Together::new(vec![None, Some(Box::new(other))], &[0, 0], 0, 2);
            together.barrier = Some(TURNS);
            for turn in 2..TURNS + 2 {
                for place in 0..2 {
                    together.give_keys(place, turn, NO_KEY);
                }
            }
            let start = Instant::now();
            while !matches!(together.run(&mut mine, &mut monitor), Stop::Barrier) {}
            eprintln!(
                "{what}, {precision:?}: a second of two CPCs in {:?}, {alone:?} apart",
                start.elapsed()
            );
        }
    }
}
