//! The values a BASIC statement assigned: the bytes the CPU wrote while it ran, matched with
//! the variables' and the arrays' elements' values. Every assignment is caught (`LET`, `FOR`
//! and `NEXT`, `READ`, `INPUT`, …), the same value assigned again too.
//!
//! What moves values without assigning them is left out: the arrays moved up when a variable
//! is created, a new array's elements cleared by `DIM`, and the strings moved by the garbage
//! collector (several string descriptors rewritten with the same texts).

use std::collections::{BTreeMap, HashMap};

use bemu_api::{BasicValue, BasicVarKind};
use bemu_core::motherboard::Motherboard;
use cpclib::basic::memory::{self, VarKind};

use crate::basic_program::{BasicRom, Ram};
use crate::basic_vars::value;

/// A value assigned.
#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    /// The statement that assigned it: its line (`None`: direct mode) and its address.
    pub line: Option<u16>,
    pub stmt_addr: u16,
    /// The statements run before it (those of one statement have the same).
    pub statement: u64,
    /// `n!`, `v!(4,14)`.
    pub name: String,
    pub value: BasicValue,
}

/// What the last statement left, to tell an assignment from a move.
#[derive(Debug, Default, Clone)]
pub struct Layout {
    /// Each array's first element.
    arrays: HashMap<String, u16>,
    /// Each string variable's text.
    strings: HashMap<String, String>,
}

/// The bytes of a value of `kind`.
fn size(kind: VarKind) -> u16 {
    match kind {
        VarKind::Integer => 2,
        VarKind::String => 3,
        VarKind::Real | VarKind::DefFn => 5,
    }
}

fn var_kind(kind: BasicVarKind) -> VarKind {
    match kind {
        BasicVarKind::Integer => VarKind::Integer,
        BasicVarKind::Real => VarKind::Real,
        BasicVarKind::String => VarKind::String,
        BasicVarKind::DefFn => VarKind::DefFn,
    }
}

/// Where the variables and the arrays are: the bytes an assignment writes.
pub fn variables_area(motherboard: &Motherboard) -> std::ops::Range<u16> {
    let ws = BasicRom::of_machine(motherboard).basic.workspace();
    let ram = Ram(motherboard);
    use cpclib::basic::memory::BasicMemory;
    ram.deek(ws.variables_start)..ram.deek(ws.arrays_end)
}

/// A name and its value, by the first write to it.
type Found = BTreeMap<usize, (String, BasicValue)>;

/// The values that the writes `written` (addresses, in the order written) assigned, in that
/// order; `layout`, what the last statement left, is brought up to date.
pub fn assigned(motherboard: &Motherboard, written: &[u16], layout: &mut Layout) -> Vec<(String, BasicValue)> {
    let area = variables_area(motherboard);
    // each address written in the area, and when first
    let mut first: BTreeMap<u16, usize> = BTreeMap::new();
    for (i, &addr) in written.iter().enumerate() {
        if area.contains(&addr) {
            first.entry(addr).or_insert(i);
        }
    }
    let ram = Ram(motherboard);
    let version = BasicRom::of_machine(motherboard).basic;
    let mut found = Found::new();
    // strings whose descriptor was written with the same text: moved, or assigned again
    let mut same_strings = Vec::new();
    let mut strings = 0;
    let variables = crate::basic_vars::variables(motherboard);
    for variable in &variables {
        let Some(new) = &variable.value else {
            continue; // a DEF FN
        };
        let range = variable.addr..variable.addr.saturating_add(size(var_kind(variable.kind)));
        let Some(at) = first.range(range).map(|(_, &i)| i).min() else {
            continue;
        };
        if let BasicValue::String(text) = new {
            strings += 1;
            if layout.strings.get(&variable.name) == Some(text) {
                same_strings.push(at);
            }
        }
        found.insert(at, (variable.name.clone(), new.clone()));
    }
    let arrays = memory::arrays(&ram, version, 0);
    let mut string_elements = Vec::new();
    for array in &arrays {
        // a new array (cleared by DIM), one moved (a variable created): no assignment
        if layout.arrays.get(&array.name) != Some(&array.addr) {
            continue;
        }
        let element = size(array.kind);
        let count = array.dims.iter().fold(1u32, |n, &d| n.saturating_mul(d as u32 + 1));
        let end = (array.addr as u32 + count * element as u32).min(0x1_0000);
        let mut elements: BTreeMap<u32, usize> = BTreeMap::new();
        for (&addr, &i) in first.range(array.addr..) {
            if addr as u32 >= end {
                break;
            }
            let n = (addr - array.addr) as u32 / element as u32;
            let at = elements.entry(n).or_insert(i);
            *at = (*at).min(i);
        }
        for (n, at) in elements {
            let addr = array.addr.wrapping_add((n * element as u32) as u16);
            let name = format!(
                "{}({})",
                array.name,
                memory::indices(&array.dims, n as usize)
                    .iter()
                    .map(|i| i.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            );
            if array.kind == VarKind::String {
                string_elements.push(at);
            }
            found.insert(at, (name, value(memory::value_at(&ram, array.kind, addr))));
        }
    }
    // the garbage collector rewrites many descriptors: only the texts that changed are told
    let collected = same_strings.len() > 1 || strings + string_elements.len() > 4;
    if collected {
        for at in same_strings.into_iter().chain(string_elements) {
            found.remove(&at);
        }
    }
    layout.arrays = arrays.into_iter().map(|a| (a.name, a.addr)).collect();
    layout.strings = variables
        .into_iter()
        .filter_map(|v| match v.value {
            Some(BasicValue::String(text)) => Some((v.name, text)),
            _ => None,
        })
        .collect();
    found.into_values().collect()
}
