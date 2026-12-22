//! Runs a CPC+ cartridge and prints the instructions executed before the program counter comes
//! back to `TARGET` (hex, default 0000) after the start: `cargo run --release --example
//! probe_plus_restart -- game.cpr [seconds]`.

use bemu::asic::Cartridge;
use bemu::motherboard::{CpcModel, MotherboardBuilder};
use bemu::z80::{HasValue, Reg16};

const HISTORY: usize = 3000;

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("a cartridge");
    let seconds: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(10);
    let target = std::env::var("TARGET")
        .ok()
        .and_then(|t| u16::from_str_radix(&t, 16).ok())
        .unwrap_or(0);

    let mut builder = MotherboardBuilder::default();
    builder.enable_interruptions();
    builder.set_model(CpcModel::Cpc6128Plus);
    let mut motherboard = builder.build();
    let bytes = std::fs::read(&file).expect("the cartridge");
    let cartridge = Cartridge::from_bytes(&bytes, &file, None).expect("a cartridge");
    motherboard.insert_cartridge(Some(cartridge));
    motherboard.restart();

    let mut history: std::collections::VecDeque<(u64, u16, u16, [u8; 4])> = Default::default();
    let end = seconds as u64 * 4_000_000;
    let mut steps = 0u64;
    loop {
        let t = motherboard.t_state_counter().value() as u64;
        if t > end {
            println!("no return to {target:04X} in {seconds} s");
            break;
        }
        let pc = motherboard.cpu().reg16(Reg16::Pc).value();
        if pc == target && steps > 10 {
            println!("back at {target:04X} at t={t} (after {steps} instructions); before:");
            for (t, pc, sp, b) in &history {
                println!("  t={t:>10} {pc:04X} sp={sp:04X} [sp]={:04X}: {:02X} {:02X} {:02X} {:02X}", motherboard.read_word(*sp), b[0], b[1], b[2], b[3]);
            }
            break;
        }
        let code = [0, 1, 2, 3].map(|i| motherboard.read_byte(pc.wrapping_add(i)));
        let sp = motherboard.cpu().reg16(Reg16::Sp).value();
        history.push_back((t, pc, sp, code));
        if history.len() > HISTORY {
            history.pop_front();
        }
        motherboard.execute_next_opcode_no_video();
        steps += 1;
    }
}
