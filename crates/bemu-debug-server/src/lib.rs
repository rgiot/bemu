//! The debugger and its API: breakpoints, stepping, counters, history, the events, the requests
//! of the debug API (served over HTTP on the desktop). The commands of the menus some requests run
//! are given to it (`DebugServer::with_command_runner`): they are above it.

pub mod activity;
pub mod debug_server;

/// Going back in time (Debug > Step back): `bemu-rewind`, with the `rewind` feature. Without it,
/// a timeline that cannot be made: the debugger never keeps the past ([`debug_server::DebugServer::rewind`]
/// is `None`), the code using it is the same.
#[cfg(feature = "rewind")]
pub mod rewind {
    pub use bemu_rewind::*;
}

/// Going back in time: not in this build (no `rewind` feature).
#[cfg(not(feature = "rewind"))]
pub mod rewind;
