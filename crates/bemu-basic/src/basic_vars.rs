//! The BASIC variables, `DEF FN`s and arrays of a machine, for the debug API: cpclib-basic's
//! decoding ([`cpclib::basic::memory`]), by the machine's BASIC version.

use bemu_api::{BasicArray, BasicValue, BasicVarKind, BasicVariable, BasicVariables};
use bemu_core::motherboard::Motherboard;
use cpclib::basic::memory::{self, Value, VarKind};

use crate::basic_program::{BasicRom, Ram};

fn kind(kind: VarKind) -> BasicVarKind {
    match kind {
        VarKind::Integer => BasicVarKind::Integer,
        VarKind::Real => BasicVarKind::Real,
        VarKind::String => BasicVarKind::String,
        VarKind::DefFn => BasicVarKind::DefFn,
    }
}

pub(crate) fn value(value: Value) -> BasicValue {
    match value {
        Value::Integer(v) => BasicValue::Integer(v),
        Value::Real(v) => BasicValue::Real(v),
        Value::String(v) => BasicValue::String(v),
    }
}

/// The variables (`A` to `Z`, then the `DEF FN`s).
pub fn variables(motherboard: &Motherboard) -> Vec<BasicVariable> {
    memory::variables(&Ram(motherboard), BasicRom::of_machine(motherboard).basic)
        .into_iter()
        .map(|v| BasicVariable {
            name: v.name,
            kind: kind(v.kind),
            addr: v.addr,
            value: v.value.map(value),
        })
        .collect()
}

/// The arrays, `limit` elements of each at most.
pub fn arrays(motherboard: &Motherboard, limit: usize) -> Vec<BasicArray> {
    memory::arrays(&Ram(motherboard), BasicRom::of_machine(motherboard).basic, limit)
        .into_iter()
        .map(|a| BasicArray {
            name: a.name,
            kind: kind(a.kind),
            addr: a.addr,
            dims: a.dims,
            values: a.values.into_iter().map(value).collect(),
        })
        .collect()
}

/// `DEFINT` / `DEFSTR` / `DEFREAL` of `a` to `z`: `%`, `$` or `!` each.
pub fn defaults(motherboard: &Motherboard) -> String {
    memory::default_types(&Ram(motherboard), BasicRom::of_machine(motherboard).basic)
        .iter()
        .map(|k| k.mark())
        .collect()
}

/// Everything, `limit` elements of an array at most.
pub fn all(motherboard: &Motherboard, limit: usize) -> BasicVariables {
    BasicVariables {
        basic_ver: BasicRom::of_machine(motherboard).version,
        variables: variables(motherboard),
        arrays: arrays(motherboard, limit),
        defaults: defaults(motherboard),
    }
}

/// An element's indices, the first changing fastest, `dims` being the `DIM` bounds.
pub use cpclib::basic::memory::indices;
