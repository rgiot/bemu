//! Several CPCs linked by their printer ports: the devices ([`Vn96`] on a [`Wire`],
//! [`CableEnd`]s of a [`Cable`], see `bemu_ext_link`), and the machines that share a link run
//! together.
//!
//! ```no_run
//! use bemu::link::{run_together, screens, Vn96, Wire};
//! use bemu::motherboard::MotherboardBuilder;
//!
//! let wire = Wire::default();
//! let mut cpcs = [(), ()].map(|_| {
//!     let mut cpc = MotherboardBuilder::default().build();
//!     cpc.plug_printer(Box::new(Vn96::on(&wire)));
//!     cpc
//! });
//! wire.align();
//! run_together(&mut cpcs, 1_000_000);
//! let pictures = screens(&mut cpcs);
//! ```

use std::borrow::BorrowMut;

use crate::monitor::Monitor;
use crate::motherboard::Motherboard;

pub use bemu_ext_link::*;

/// The CPCs of several bemus, linked over the network.
#[cfg(feature = "ext-link-net")]
pub use bemu_link_net as net;

/// The ticks of a microsecond.
const TICKS: u64 = 16;

/// The CPCs run together for `us` microseconds, a tick each in turn, so that each sees what the
/// others do to the link to the microsecond.
///
/// From the same time: CPCs that ran alone before (one booted after the other) are first put at
/// it by [`Wire::align`] or [`Cable::align`]. They may stop inside an instruction:
/// `Motherboard::tick_until_next_instruction` before one runs alone again.
pub fn run_together<C: BorrowMut<Motherboard>>(cpcs: &mut [C], us: u64) {
    for _ in 0..us * TICKS {
        for cpc in cpcs.iter_mut() {
            cpc.borrow_mut().tick();
        }
    }
}

/// The screen of each CPC, unfiltered: the two frames that come (the second one is whole), the
/// CPCs running together through them. Alone, a CPC would miss what the others send meanwhile.
pub fn screens<C: BorrowMut<Motherboard>>(cpcs: &mut [C]) -> Vec<image::RgbImage> {
    const TWO_FRAMES_US: u64 = 2 * 20_000;
    let mut monitors: Vec<_> = cpcs.iter().map(|_| Monitor::debug()).collect();
    for (cpc, monitor) in cpcs.iter_mut().zip(&mut monitors) {
        monitor.plugged_into(cpc.borrow_mut().model().is_plus());
    }
    for _ in 0..TWO_FRAMES_US * TICKS {
        for (cpc, monitor) in cpcs.iter_mut().zip(&mut monitors) {
            let (rgb, sync) = cpc.borrow_mut().tick();
            monitor.receive(rgb, sync);
        }
    }
    monitors
        .iter()
        .map(|monitor| monitor.image().clone())
        .collect()
}
