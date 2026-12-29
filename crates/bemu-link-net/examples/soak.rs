//! Whether two bemus stay the same: a CPC linked to another one's over the network, random keys
//! pressed, the frames played and the differences found told at the end.
//!
//! One waits, the other joins it, on this computer or on another (of another kind: that is what
//! it is for):
//!
//!     cargo run --release -p bemu-link-net --example soak -- host 6128 60 game.dsk 'RUN"GAME'
//!     cargo run --release -p bemu-link-net --example soak -- join 192.168.1.20 60 game.dsk 'RUN"GAME'

use std::time::{Duration, Instant};

use bemu_basic::typist::Typist;
use bemu_chips::fdc::FdcDrive;
use bemu_core::monitor::Monitor;
use bemu_core::motherboard::{MotherboardBuilder, Precision};
use bemu_ext_link::Vn96;
use bemu_input::keyboard::CpcKey;
use bemu_link_net::{Ran, Session};

const FRAME: Duration = Duration::from_micros(19_968);
const KEYS: [CpcKey; 8] = [
    CpcKey::CursorUp,
    CpcKey::CursorDown,
    CpcKey::CursorLeft,
    CpcKey::CursorRight,
    CpcKey::Space,
    CpcKey::Return,
    CpcKey::A,
    CpcKey::Digit1,
];

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [role, at, seconds, rest @ ..] = &args[..] else {
        return Err(
            "host PORT SECONDS [DISC [TEXT]], or join ADDRESS SECONDS [DISC [TEXT]]".to_owned(),
        );
    };
    let seconds: u64 = seconds.parse().map_err(|_| "SECONDS: a number")?;
    let hosts = role == "host";
    let mut machine = MotherboardBuilder::default().build();
    // (each CPC its own way of running, as two windows may have)
    machine.set_precision(if hosts {
        Precision::Ga
    } else {
        Precision::Auto
    });
    machine.plug_printer(Box::<Vn96>::default());
    if let Some(disc) = rest.first() {
        let disc = std::fs::read(disc).map_err(|e| format!("{disc}: {e}"))?;
        machine.insert_disc(FdcDrive::A, Some(bemu_media::disc_image::load_dsk(&disc)?));
    }
    // (not twins: they draw their random numbers from the time)
    machine.run_unseen(if hosts { 16_000_000 } else { 17_240_028 });
    if let Some(text) = rest.get(1) {
        let mut typist = Typist::new(&format!("{text}\n"), 0.0, machine.keyboard_layout());
        while !typist.is_done() {
            typist.update(&mut machine);
            machine.run_unseen(20_000);
        }
        // (the time of its loading)
        machine.run_unseen(4 * 8_000_000);
    }
    if let Some(device) = machine
        .printer_port_mut()
        .and_then(|port| port.device_as_mut::<Vn96>())
    {
        device.set_on(true);
    }
    let mut session = match hosts {
        true => Session::host(&machine, at.parse().map_err(|_| "PORT: a number")?)?,
        false => Session::join(&machine, at)?,
    };
    let mut monitor = Monitor::debug();
    let (mut frames, mut waits, mut differences) = (0u32, 0u32, 0u32);
    let mut random = if hosts { 0x2545_f491u32 } else { 0x9e37_79b9 };
    let mut start = Instant::now();
    while !session.is_over() && start.elapsed() < Duration::from_secs(seconds) {
        match session.run_frame(&mut machine, &mut monitor) {
            Ran::Alone => {
                std::thread::sleep(FRAME);
                if frames == 0 {
                    start = Instant::now();
                }
            }
            Ran::Waiting => waits += 1,
            Ran::Frame(_) => {
                if frames % 6 == 0 {
                    // (xorshift: any keys do)
                    random ^= random << 13;
                    random ^= random >> 17;
                    random ^= random << 5;
                    for (bit, key) in KEYS.into_iter().enumerate() {
                        machine
                            .keyboard_mut()
                            .set_pressed(key, random >> (bit * 3) & 7 == 0);
                    }
                }
                frames += 1;
                std::thread::sleep((FRAME * frames).saturating_sub(start.elapsed()));
            }
        }
        for note in session.take_notes() {
            differences += u32::from(note.contains("not the same"));
            eprintln!("{role}: {note}");
        }
    }
    println!(
        "{role} ({}): {frames} frames in {:.1} s, {waits} waits, compared once a second, {differences} differences",
        std::env::consts::ARCH,
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
