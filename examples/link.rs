//! Several CPC 6128s linked by their printer ports, played from a script: the Virtual Net 96 of
//! Wizcat (one wire for all) or the crossed cable of two CPCs (D0 of each on BUSY of the other).
//! See `validation/link` for games, and `USAGE` below.
//!
//! The CPCs run a tick each in turn, so each sees the others to the microsecond: two of them take
//! about three times the time of a real one with the tests' build, far more unoptimised:
//! `cargo run --profile test --example link -- --help`.

use bemu::fdc::FdcDrive;
use bemu::keyboard::CpcKey;
use bemu::link::{Cable, CableEnd, Vn96, Wire};
use bemu::monitor::Monitor;
use bemu::motherboard::{Motherboard, MotherboardBuilder};

const USAGE: &str =
    "usage: link --link vn96|cable [--cpcs N] [--disc FILE] [--shots FOLDER] [--seed N] STEP...

  --link vn96    the Virtual Net 96's device in each CPC, on one wire, its switch off
  --link cable   the crossed cable between two CPCs
  --cpcs N       how many CPCs (2 by default; the cable has two ends)
  --disc FILE    the disc in the drive A of each
  --shots FOLDER where `shot` saves the screens (the current folder by default)
  --seed N       another draw of the delays below (1 by default)

The steps, in order:
  type:TEXT    TEXT typed on each CPC (\\n for Return), each one alone
  alone:MS     each CPC runs alone for MS milliseconds (fast: for what is loaded from the disc)
  on / off     the switch of each Virtual Net 96's device
  wait:MS      the CPCs run together for MS milliseconds
  N:KEY        KEY pressed on the CPC N (from 0), the CPCs running together; all:KEY on each
  N:KEY:MS     the same, held MS milliseconds (150 by default)
  ram:NAME     the RAM of each CPC, in NAME_0.bin, NAME_1.bin...
  shot:NAME    the screen of each CPC, in NAME_0.png, NAME_1.png... (they run two frames for it)

Each CPC waits a random time, up to a second, before the first step: as people do. Started at
the same microsecond the CPCs are twins, a program draws the same random numbers on each (from
the Z80's R, the time), and one that orders the CPCs by them, as on the Virtual Net, cannot.

  link --link cable --disc validation/link/rubiks_race.dsk 'type:RUN\"RUBIK\\n' alone:12000 \\
       0:2 wait:500 shot:waits 1:2 wait:2500 shot:plays";

enum Link {
    Net(Wire),
    Cable(Cable),
}

struct Cpcs {
    cpcs: Vec<Motherboard>,
    link: Link,
    /// The CPCs ran alone since they last ran together: their clocks on the link differ.
    apart: bool,
}

impl Cpcs {
    /// Each CPC alone for `us`, from the start of an instruction.
    fn alone(&mut self, us: u64) {
        for cpc in &mut self.cpcs {
            settle(cpc);
            run_us(cpc, us);
        }
        self.apart = true;
    }

    /// All together for `us`, a tick each in turn.
    fn together(&mut self, us: u64) {
        if std::mem::take(&mut self.apart) {
            match &self.link {
                Link::Net(wire) => wire.align(),
                Link::Cable(cable) => cable.align(),
            }
        }
        for _ in 0..us * 16 {
            for cpc in &mut self.cpcs {
                cpc.tick();
            }
        }
    }

    fn press(&mut self, on: Option<usize>, key: CpcKey, us: u64) {
        for pressed in [true, false] {
            for (nth, cpc) in self.cpcs.iter_mut().enumerate() {
                if on.is_none_or(|on| on == nth) {
                    cpc.keyboard_mut().set_pressed(key, pressed);
                }
            }
            self.together(us);
        }
    }

    /// The screen of each CPC: the two frames that come, the second one whole, all the CPCs
    /// running together through them (alone, a CPC would miss what the others send meanwhile).
    fn shot(&mut self, folder: &str, name: &str) {
        self.together(0);
        let mut monitors: Vec<Monitor> = self.cpcs.iter().map(|_| Monitor::debug()).collect();
        for _ in 0..2 * 20_000 * 16 {
            for (cpc, monitor) in self.cpcs.iter_mut().zip(&mut monitors) {
                let (rgb, sync) = cpc.tick();
                monitor.receive(rgb, sync);
            }
        }
        for (nth, monitor) in monitors.iter().enumerate() {
            let path = format!("{folder}/{name}_{nth}.png");
            monitor
                .image()
                .save(&path)
                .unwrap_or_else(|e| fail(&format!("{path}: {e}")));
            println!("{path}");
        }
    }
}

/// The ticks may leave a CPC inside an instruction: on to the start of the next one.
fn settle(cpc: &mut Motherboard) {
    cpc.tick_until_next_instruction();
}

fn run_us(cpc: &mut Motherboard, us: u64) {
    let start = cpc.t_state_counter().value() as u64;
    while (cpc.t_state_counter().value() as u64).wrapping_sub(start) < us * 4 {
        cpc.execute_next_opcode_no_video();
    }
}

fn fail(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(1);
}

fn number(text: &str) -> u64 {
    text.parse()
        .unwrap_or_else(|_| fail(&format!("{text}: not a number\n\n{USAGE}")))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut link, mut count, mut disc, mut shots, mut seed) = (None, 2, None, ".".to_owned(), 1);
    let mut steps = Vec::new();
    while let Some(arg) = args.next() {
        let mut value = || args.next().unwrap_or_else(|| fail(USAGE));
        match arg.as_str() {
            "--link" => link = Some(value()),
            "--cpcs" => count = number(&value()) as usize,
            "--disc" => disc = Some(value()),
            "--shots" => shots = value(),
            "--seed" => seed = number(&value()),
            "--help" | "-h" => {
                println!("{USAGE}");
                return;
            }
            _ => steps.push(arg),
        }
    }
    let link = match link.as_deref() {
        Some("vn96") => Link::Net(Wire::default()),
        Some("cable") if count == 2 => Link::Cable(Cable::default()),
        Some("cable") => fail("the cable links two CPCs"),
        _ => fail(USAGE),
    };
    let disc = disc.map(|file| {
        bemu::disc_image::load_disc_file(&file).unwrap_or_else(|e| fail(&e.to_string()))
    });
    let cpcs = (0..count as u64)
        .map(|nth| {
            let mut cpc = MotherboardBuilder::default().build();
            match &link {
                Link::Net(wire) => cpc.plug_printer(Box::new(Vn96::on(wire))),
                Link::Cable(cable) => {
                    cpc.plug_printer(Box::new(CableEnd::on(cable).expect("two ends")))
                }
            }
            if let Some(disc) = &disc {
                cpc.fdc_mut().insert_image(FdcDrive::A, Some(disc.clone()));
            }
            // to BASIC's prompt, then its own delay (a draw of a linear congruential generator)
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407 + nth);
            run_us(&mut cpc, 4_000_000 + (seed >> 33) % 1_000_000);
            cpc
        })
        .collect();
    let mut cpcs = Cpcs {
        cpcs,
        link,
        apart: true,
    };

    for step in &steps {
        let (what, rest) = step.split_once(':').unwrap_or((step, ""));
        match what {
            "type" => {
                let text = rest.replace("\\n", "\n");
                for cpc in &mut cpcs.cpcs {
                    settle(cpc);
                    let mut typist = bemu::typist::Typist::new(&text, 0.0, Default::default());
                    while !typist.is_done() {
                        typist.update(cpc);
                        run_us(cpc, 5_000);
                    }
                }
                cpcs.apart = true;
            }
            "alone" => cpcs.alone(number(rest) * 1000),
            "wait" => cpcs.together(number(rest) * 1000),
            "on" | "off" => {
                for cpc in &mut cpcs.cpcs {
                    let device = cpc
                        .printer_port_mut()
                        .and_then(|port| port.device_as_mut::<Vn96>());
                    device
                        .unwrap_or_else(|| fail("the cable has no switch"))
                        .set_on(what == "on");
                }
            }
            "shot" => cpcs.shot(&shots, rest),
            "ram" => {
                for (nth, cpc) in cpcs.cpcs.iter().enumerate() {
                    let path = format!("{shots}/{rest}_{nth}.bin");
                    std::fs::write(&path, cpc.ram_dump())
                        .unwrap_or_else(|e| fail(&format!("{path}: {e}")));
                    println!("{path}");
                }
            }
            _ => {
                let on = match what {
                    "all" => None,
                    nth => Some(number(nth) as usize).filter(|nth| *nth < count),
                };
                if what != "all" && on.is_none() {
                    fail(&format!("{step}: no such CPC\n\n{USAGE}"));
                }
                let (key, ms) = rest.split_once(':').unwrap_or((rest, "150"));
                let key =
                    CpcKey::named(key).unwrap_or_else(|| fail(&format!("{step}: no such key")));
                cpcs.press(on, key, number(ms) * 1000);
            }
        }
    }
}
