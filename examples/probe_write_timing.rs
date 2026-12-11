//! Where each instruction's memory writes land in bemu, against the Z80's cycles through the Gate
//! Array's /WAIT (`memory_write_t_states`): prints the opcodes whose writes fall in another
//! microsecond than the model's.
//!
//! cargo run --release --example probe_write_timing [all]

use bemu::{
    motherboard::{BusAccessKind, MotherboardBuilder},
    z80::{memory_write_t_states, HasValue, Reg16},
};

fn main() {
    let all = std::env::args().nth(1).as_deref() == Some("all");
    for prefix in [0x00u8, 0xcb, 0xed, 0xdd, 0xfd, 0xdc, 0xfc] {
        for op in 0..=255u8 {
            if matches!(prefix, 0x00 | 0xdd | 0xfd) && matches!(op, 0xcb | 0xed | 0xdd | 0xfd) {
                continue;
            }
            let mut mb = MotherboardBuilder::default()
                .disable_lower_rom()
                .disable_upper_rom()
                .build();
            let bytes: Vec<u8> = match prefix {
                0xdc => vec![0x00, 0xdd, 0xcb, 0x00, op, 0, 0],
                0xfc => vec![0x00, 0xfd, 0xcb, 0x00, op, 0, 0],
                0x00 => vec![0x00, op, 0x00, 0x40, 0, 0, 0],
                p => vec![0x00, p, op, 0x00, 0x40, 0, 0],
            };
            mb.write_buffer(0x100, &bytes);
            mb.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
            mb.cpu_mut().reg16_mut(Reg16::Bc).set(2);
            mb.cpu_mut().reg16_mut(Reg16::Hl).set(0x4000);
            mb.cpu_mut().reg16_mut(Reg16::De).set(0x4100);
            mb.cpu_mut().reg16_mut(Reg16::Ix).set(0x4000);
            mb.cpu_mut().reg16_mut(Reg16::Iy).set(0x4000);
            mb.cpu_mut().reg16_mut(Reg16::Sp).set(0x8000);
            // the NOP: the instruction then starts aligned
            mb.execute_next_opcode();
            mb.watch_bus(true);
            let t0 = mb.t_state_counter().value();
            let n0 = mb.nops_counter().value();
            mb.execute_next_opcode();
            let length = mb.nops_counter().value() - n0;
            mb.watch_bus(false);
            // replay with ticks to get when each write lands
            let _ = length;
            let mut mb2 = MotherboardBuilder::default()
                .disable_lower_rom()
                .disable_upper_rom()
                .build();
            mb2.write_buffer(0x100, &bytes);
            mb2.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
            mb2.cpu_mut().reg16_mut(Reg16::Bc).set(2);
            mb2.cpu_mut().reg16_mut(Reg16::Hl).set(0x4000);
            mb2.cpu_mut().reg16_mut(Reg16::De).set(0x4100);
            mb2.cpu_mut().reg16_mut(Reg16::Ix).set(0x4000);
            mb2.cpu_mut().reg16_mut(Reg16::Iy).set(0x4000);
            mb2.cpu_mut().reg16_mut(Reg16::Sp).set(0x8000);
            mb2.execute_next_opcode();
            mb2.watch_bus(true);
            let s0 = mb2.t_state_counter().value();
            let mut writes = vec![];
            while mb2.t_state_counter().value() - s0 < length * 4 {
                mb2.tick();
                for access in mb2.take_bus_accesses() {
                    if access.kind == BusAccessKind::MemoryWrite {
                        writes.push(mb2.t_state_counter().value() - s0);
                    }
                }
            }
            let _ = t0;
            if writes.is_empty() {
                continue;
            }
            let model = memory_write_t_states(prefix, op, false, writes.len());
            let bemu_us: Vec<u64> = writes.iter().map(|&t| (t as u64 - 1) / 4).collect();
            let model_us: Vec<u64> = model.iter().map(|&t| u64::from(t) / 4).collect();
            if all || bemu_us != model_us {
                println!(
                    "{prefix:02X} {op:02X}: {length} us, bemu writes at ticks {writes:?} (us {bemu_us:?}), model T2 {model:?} (us {model_us:?})"
                );
            }
        }
    }
}
