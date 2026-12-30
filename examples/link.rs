//! Several CPC 6128s linked by their printer ports, played from a script: the Virtual Net 96 of
//! Wizcat (one wire for all) or the crossed cable of two CPCs (D0 of each on BUSY of the other).
//! See `validation/link` for games, and `USAGE` below.
//!
//! The CPCs run a tick each in turn, so each sees the others to the microsecond: two of them take
//! about three times the time of a real one with the tests' build, far more unoptimised:
//! `cargo run --profile test --example link -- --help`.

use bemu::display::DisplayMode;
use bemu::fdc::FdcDrive;
use bemu::keyboard::CpcKey;
use bemu::link::{run_together, screens, Cable, CableEnd, Vn96, Wire};
use bemu::motherboard::{Motherboard, MotherboardBuilder};

const USAGE: &str =
    "usage: link --link vn96|cable [--cpcs N] [--disc FILE] [--shots FOLDER] [--display MONITOR]
            [--seed N] STEP...

  --link vn96    the Virtual Net 96's device in each CPC, on one wire, its switch off
  --link cable   the crossed cable between two CPCs
  --cpcs N       how many CPCs, 2 or more (2 by default; the cable has two ends)
  --disc FILE    the disc in the drive A of each
  --shots FOLDER where `shot` and `ram` save (the current folder by default), made if need be
  --display M    the monitor of the pictures: raw (by default), lcd, ctm... as bemu's --display
  --seed N       another draw of the delays below (1 by default)

The steps, in order:
  type:TEXT    TEXT typed on each CPC (\\n for Return), each one alone
  alone:MS     each CPC runs alone for MS milliseconds (fast: for what is loaded from the disc)
  on / off     the switch of each Virtual Net 96's device
  wait:MS      the CPCs run together for MS milliseconds
  N:KEY        KEY pressed on the CPC N (from 0), the CPCs running together; all:KEY on each
  N:KEY:MS     the same, held MS milliseconds (150 by default), then released for as long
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

/// A step of the script; the times in microseconds.
enum Step {
    Type(String),
    Alone(u64),
    Switch(bool),
    Wait(u64),
    /// On one CPC, or on each (`None`).
    Press(Option<usize>, CpcKey, u64),
    Ram(String),
    Shot(String),
}

impl Step {
    /// `text` as one of the steps of [`USAGE`], for `count` CPCs.
    fn parse(text: &str, count: usize, link: &Link) -> Result<Self, String> {
        let ms = |text: &str| {
            let ms = text
                .parse::<u64>()
                .map_err(|_| format!("{text:?} is not a time in milliseconds"))?;
            Ok::<_, String>(ms * 1000)
        };
        let (what, rest) = text.split_once(':').unwrap_or((text, ""));
        Ok(match what {
            "type" => Self::Type(rest.replace("\\n", "\n")),
            "alone" => Self::Alone(ms(rest)?),
            "wait" => Self::Wait(ms(rest)?),
            "on" | "off" if matches!(link, Link::Cable(_)) => {
                return Err("the cable has no switch".to_owned())
            }
            "on" | "off" => Self::Switch(what == "on"),
            "ram" | "shot" if rest.is_empty() => return Err("a name is missing".to_owned()),
            "ram" => Self::Ram(rest.to_owned()),
            "shot" => Self::Shot(rest.to_owned()),
            _ => {
                let on = match what {
                    "all" => None,
                    _ => match what.parse() {
                        Ok(nth) if nth < count => Some(nth),
                        Ok(_) => return Err(format!("the CPCs are 0 to {}", count - 1)),
                        Err(_) => return Err("no such step".to_owned()),
                    },
                };
                let (key, held) = rest.split_once(':').unwrap_or((rest, "150"));
                let key = CpcKey::named(key).ok_or_else(|| format!("no key {key:?}"))?;
                Self::Press(on, key, ms(held)?)
            }
        })
    }
}

struct Cpcs {
    cpcs: Vec<Motherboard>,
    link: Link,
    /// The CPCs ran alone since they last ran together: their clocks on the link differ.
    apart: bool,
}

impl Cpcs {
    /// Each CPC by itself, from the start of an instruction.
    fn each_alone(&mut self, run: impl Fn(&mut Motherboard)) {
        for cpc in &mut self.cpcs {
            cpc.tick_until_next_instruction();
            run(cpc);
        }
        self.apart = true;
    }

    /// Those that ran alone are at the same time again.
    fn meet(&mut self) {
        if std::mem::take(&mut self.apart) {
            match &self.link {
                Link::Net(wire) => wire.align(),
                Link::Cable(cable) => cable.align(),
            }
        }
    }

    fn together(&mut self, us: u64) {
        self.meet();
        run_together(&mut self.cpcs, us);
    }

    fn play(&mut self, step: &Step, folder: &str, display: DisplayMode) -> Result<(), String> {
        let path = |name: &str, nth: usize, kind: &str| format!("{folder}/{name}_{nth}.{kind}");
        match step {
            Step::Type(text) => self.each_alone(|cpc| {
                let mut typist = bemu::typist::Typist::new(text, 0.0, Default::default());
                while !typist.is_done() {
                    typist.update(cpc);
                    run_us(cpc, 5_000);
                }
            }),
            Step::Alone(us) => self.each_alone(|cpc| run_us(cpc, *us)),
            Step::Wait(us) => self.together(*us),
            Step::Switch(on) => {
                for cpc in &mut self.cpcs {
                    let device = cpc
                        .printer_port_mut()
                        .and_then(|port| port.device_as_mut::<Vn96>());
                    device.expect("each has its device").set_on(*on);
                }
            }
            Step::Press(on, key, us) => {
                for pressed in [true, false] {
                    for (nth, cpc) in self.cpcs.iter_mut().enumerate() {
                        if on.is_none_or(|on| on == nth) {
                            cpc.keyboard_mut().set_pressed(*key, pressed);
                        }
                    }
                    self.together(*us);
                }
            }
            Step::Ram(name) => {
                for (nth, cpc) in self.cpcs.iter().enumerate() {
                    let path = path(name, nth, "bin");
                    std::fs::write(&path, cpc.ram_dump()).map_err(|e| format!("{path}: {e}"))?;
                    println!("{path}");
                }
            }
            Step::Shot(name) => {
                self.meet();
                for (nth, screen) in screens(&mut self.cpcs).iter().enumerate() {
                    let path = path(name, nth, "png");
                    let saved = match display {
                        DisplayMode::Raw(_) => screen.save(&path),
                        _ => display.filter().render_to_image(screen).save(&path),
                    };
                    saved.map_err(|e| format!("{path}: {e}"))?;
                    println!("{path}");
                }
            }
        }
        Ok(())
    }
}

fn run_us(cpc: &mut Motherboard, us: u64) {
    let start = cpc.t_state_counter().value() as u64;
    while (cpc.t_state_counter().value() as u64).wrapping_sub(start) < us * 4 {
        cpc.execute_next_opcode_no_video();
    }
}

/// The command line played: everything it says is checked before the CPCs are switched on.
fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut link, mut disc) = (None, None);
    let (mut count, mut seed, mut folder, mut display) =
        (2, 1u64, ".".to_owned(), DisplayMode::RAW);
    let mut steps = Vec::new();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("{arg}: its value is missing"))
        };
        let number = |text: String| {
            text.parse::<u64>()
                .map_err(|_| format!("{text:?} is not a number"))
        };
        match arg.as_str() {
            "--link" => link = Some(value()?),
            "--cpcs" => count = number(value()?)? as usize,
            "--disc" => disc = Some(value()?),
            "--shots" => folder = value()?,
            "--display" => display = value()?.parse().map_err(|e| format!("--display: {e}"))?,
            "--seed" => seed = number(value()?)?,
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            option if option.starts_with('-') => {
                return Err(format!("{option}: no such option (--help)"))
            }
            _ => steps.push(arg),
        }
    }
    let link = match link.as_deref() {
        _ if count < 2 => return Err("a link takes two CPCs or more".to_owned()),
        Some("vn96") => Link::Net(Wire::default()),
        Some("cable") if count == 2 => Link::Cable(Cable::default()),
        Some("cable") => return Err("the cable links two CPCs".to_owned()),
        _ => return Err("--link vn96 or --link cable (--help)".to_owned()),
    };
    let steps = steps
        .iter()
        .map(|step| Step::parse(step, count, &link).map_err(|e| format!("{step}: {e} (--help)")))
        .collect::<Result<Vec<_>, _>>()?;
    let disc = disc
        .map(|file| bemu::disc_image::load_disc_file(&file).map_err(|e| e.to_string()))
        .transpose()?;
    std::fs::create_dir_all(&folder).map_err(|e| format!("{folder}: {e}"))?;

    let cpcs = (0..count as u64)
        .map(|nth| {
            let mut cpc = MotherboardBuilder::default().build();
            cpc.plug_printer(match &link {
                Link::Net(wire) => Box::new(Vn96::on(wire)),
                Link::Cable(cable) => Box::new(CableEnd::on(cable).expect("two CPCs, two ends")),
            });
            cpc.fdc_mut().insert_image(FdcDrive::A, disc.clone());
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
    steps
        .iter()
        .try_for_each(|step| cpcs.play(step, &folder, display))
}

fn main() {
    if let Err(message) = run() {
        eprintln!("{message}");
        std::process::exit(1);
    }
}
