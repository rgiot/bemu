//! Two states of a machine compared: what differs in its chips and in its RAM.
//!
//! A state is a whole machine (the one running, or one a snapshot was loaded into: see
//! [`machine_of_sna`]). The chips are compared as they serialize (the fields a snapshot keeps),
//! so every field is seen, under its own name, without a list to keep up to date; a long table
//! (a sprite's pixels, a FIFO) is told as a count of the entries that differ and the first of
//! them. The RAM is compared a byte at a time, bank by bank, as a map of the bytes that differ.

use serde_json::Value;

use bemu_core::motherboard::{Motherboard, MotherboardBuilder};

/// A 16K RAM bank.
pub const BANK: usize = 0x4000;

/// A table at least this long is told as a count, not entry by entry.
const LONG_TABLE: usize = 32;
/// Of a long table, the entries that differ named at most.
const NAMED_ENTRIES: usize = 8;

/// A field that differs: where (`cpu.regs.pc`), and its value in each state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    pub path: String,
    pub a: String,
    pub b: String,
}

/// The RAM bank `bank` (as [`Motherboard::ram_banks`] numbers them) compared.
#[derive(Clone, Debug)]
pub struct BankDifference {
    pub bank: usize,
    /// How many bytes differ.
    pub changed: usize,
    /// A bit a byte, set where it differs (byte `i`: bit `i % 8` of `map[i / 8]`).
    pub map: Vec<u8>,
}

impl BankDifference {
    /// Whether byte `offset` of the bank differs.
    pub fn differs(&self, offset: usize) -> bool {
        self.map.get(offset / 8).is_some_and(|byte| byte & (1 << (offset % 8)) != 0)
    }

    /// The runs of bytes that differ: (offset, length).
    pub fn runs(&self) -> Vec<(usize, usize)> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for offset in (0..BANK).filter(|&offset| self.differs(offset)) {
            match runs.last_mut() {
                Some((start, len)) if *start + *len == offset => *len += 1,
                _ => runs.push((offset, 1)),
            }
        }
        runs
    }
}

/// Two states compared.
#[derive(Clone, Debug, Default)]
pub struct Comparison {
    /// The chips' fields that differ, by chip (the board's own fields under "board").
    pub chips: Vec<(String, Vec<Difference>)>,
    /// The banks that differ (the others are the same).
    pub banks: Vec<BankDifference>,
    /// The banks each state has (a machine with more RAM has more).
    pub bank_counts: (usize, usize),
}

impl Comparison {
    /// The chips' fields that differ, all chips together.
    pub fn chip_differences(&self) -> usize {
        self.chips.iter().map(|(_, differences)| differences.len()).sum()
    }

    /// The bytes of RAM that differ.
    pub fn ram_differences(&self) -> usize {
        self.banks.iter().map(|bank| bank.changed).sum()
    }

    /// Whether the two states are the same.
    pub fn is_same(&self) -> bool {
        self.chips.is_empty() && self.banks.is_empty() && self.bank_counts.0 == self.bank_counts.1
    }
}

/// Compare state `a` with state `b`.
pub fn compare(a: &Motherboard, b: &Motherboard) -> Comparison {
    let mut chips = Vec::new();
    let (json_a, json_b) = (chips_of(a), chips_of(b));
    if let (Value::Object(fields_a), Value::Object(fields_b)) = (json_a, json_b) {
        let mut board = Vec::new();
        for (name, value_a) in &fields_a {
            let value_b = fields_b.get(name).unwrap_or(&Value::Null);
            let mut differences = Vec::new();
            differ(name, value_a, value_b, &mut differences);
            if differences.is_empty() {
                continue;
            }
            // a chip (an object) on its own, the board's plain fields together
            if value_a.is_object() || value_b.is_object() {
                chips.push((name.clone(), differences));
            } else {
                board.extend(differences);
            }
        }
        if !board.is_empty() {
            chips.push(("board".to_owned(), board));
        }
    }
    let (banks_a, banks_b) = (a.ram_banks(), b.ram_banks());
    let banks = banks_a
        .iter()
        .zip(&banks_b)
        .enumerate()
        .filter(|(_, (bank_a, bank_b))| bank_a[..] != bank_b[..])
        .map(|(bank, (bank_a, bank_b))| {
            let mut map = vec![0; BANK / 8];
            let mut changed = 0;
            for (offset, (x, y)) in bank_a.iter().zip(bank_b.iter()).enumerate() {
                if x != y {
                    map[offset / 8] |= 1 << (offset % 8);
                    changed += 1;
                }
            }
            BankDifference { bank, changed, map }
        })
        .collect();
    Comparison {
        chips,
        banks,
        bank_counts: (banks_a.len(), banks_b.len()),
    }
}

/// The machine's board as JSON, its registers as numbers, the chips of its video part (the
/// CRTC, the Gate Array, an ASIC's) each a field of their own.
fn chips_of(machine: &Motherboard) -> Value {
    let Value::Object(mut fields) = simplify(machine.state_json()) else {
        return Value::Null;
    };
    if let Some(Value::Object(video)) = fields.remove("video") {
        for (name, chip) in video {
            let name = if fields.contains_key(&name) { format!("video.{name}") } else { name };
            fields.insert(name, chip);
        }
    }
    Value::Object(fields)
}

/// The differences between `a` and `b`, found at `path`.
fn differ(path: &str, a: &Value, b: &Value, out: &mut Vec<Difference>) {
    if a == b {
        return;
    }
    match (a, b) {
        (Value::Object(fields_a), Value::Object(fields_b)) => {
            for (name, value_a) in fields_a {
                differ(&format!("{path}.{name}"), value_a, fields_b.get(name).unwrap_or(&Value::Null), out);
            }
            for (name, value_b) in fields_b.iter().filter(|(name, _)| !fields_a.contains_key(*name)) {
                differ(&format!("{path}.{name}"), &Value::Null, value_b, out);
            }
        }
        (Value::Array(items_a), Value::Array(items_b))
            if items_a.len() == items_b.len() && items_a.len() >= LONG_TABLE && items_a.iter().all(is_plain) =>
        {
            let differing: Vec<usize> = (0..items_a.len()).filter(|&i| items_a[i] != items_b[i]).collect();
            let named: Vec<String> = differing
                .iter()
                .take(NAMED_ENTRIES)
                .map(|&i| format!("[{i}] {}→{}", text(&items_a[i]), text(&items_b[i])))
                .collect();
            let more = if differing.len() > NAMED_ENTRIES { ", …" } else { "" };
            out.push(Difference {
                path: path.to_owned(),
                a: format!("{} of {} entries differ", differing.len(), items_a.len()),
                b: format!("{}{more}", named.join(", ")),
            });
        }
        (Value::Array(items_a), Value::Array(items_b)) if items_a.len() == items_b.len() => {
            for (index, (value_a, value_b)) in items_a.iter().zip(items_b).enumerate() {
                differ(&format!("{path}[{index}]"), value_a, value_b, out);
            }
        }
        _ => out.push(Difference {
            path: path.to_owned(),
            a: text(a),
            b: text(b),
        }),
    }
}

/// The registers as numbers: a byte register (`{"val": n}`) its value, a pair (`{"high": h,
/// "low": l}`) its 16-bit value.
fn simplify(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let fields: serde_json::Map<String, Value> =
                fields.into_iter().map(|(name, value)| (name, simplify(value))).collect();
            if fields.len() == 1 {
                if let Some(Value::Number(n)) = fields.get("val") {
                    return Value::Number(n.clone());
                }
            }
            if fields.len() == 2 {
                if let (Some(high), Some(low)) = (
                    fields.get("high").and_then(Value::as_u64),
                    fields.get("low").and_then(Value::as_u64),
                ) {
                    return Value::from(high << 8 | low);
                }
            }
            Value::Object(fields)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(simplify).collect()),
        other => other,
    }
}

/// Whether a value is a number, a flag or a string (not a table or an object).
fn is_plain(value: &Value) -> bool {
    !value.is_array() && !value.is_object()
}

/// A value as shown: a number also in hexadecimal, a short table whole, a long one by its size.
fn text(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::Number(number) => match number.as_u64() {
            Some(n) if n > 9 => format!("0x{n:X} ({n})"),
            _ => number.to_string(),
        },
        Value::Array(items) if items.len() > LONG_TABLE => format!("{} entries", items.len()),
        Value::Object(fields) => format!("{{{} fields}}", fields.len()),
        other => other.to_string(),
    }
}

/// A machine as the snapshot `bytes` (a `.SNA` file) left it: the model it names, its RAM, its
/// chips.
pub fn machine_of_sna(bytes: &[u8]) -> Result<Motherboard, String> {
    let mut builder = MotherboardBuilder::default();
    builder.enable_interruptions();
    let mut machine = builder.build();
    machine.restart();
    crate::snapshot::load_sna_bytes(&mut machine, bytes)?;
    Ok(machine)
}

#[cfg(test)]
mod test {
    use super::*;

    /// A poke and a register changed are found where they are, nothing else.
    #[test]
    fn a_poke_and_a_register_are_what_differ() {
        let mut a = machine_of_sna(&crate::snapshot::save_sna_bytes(&Motherboard::default()).unwrap()).unwrap();
        for _ in 0..20_000 {
            a.tick();
        }
        let sna = crate::snapshot::save_sna_bytes(&a).unwrap();
        let mut b = machine_of_sna(&sna).unwrap();
        let same = compare(&a, &b);
        assert!(same.is_same(), "{:?}", same.chips);

        b.write_byte(0x4123, a.read_byte(0x4123) ^ 0xff);
        b.write_byte(0x4124, a.read_byte(0x4124) ^ 0x01);
        let pc = b.pc();
        b.set_pc(pc.wrapping_add(3));
        let comparison = compare(&a, &b);
        assert_eq!(comparison.ram_differences(), 2);
        let bank = &comparison.banks[0];
        assert_eq!(bank.runs(), [(0x0123, 2)]);
        let cpu = comparison.chips.iter().find(|(chip, _)| chip == "cpu").expect("the CPU differs");
        let pc_difference = cpu.1.iter().find(|d| d.path == "cpu.pc").expect("PC, as a number");
        assert_eq!(pc_difference.b, format!("0x{:X} ({})", pc + 3, pc + 3));
        assert_eq!(comparison.chip_differences(), cpu.1.len(), "{:?}", comparison.chips);
    }
}
