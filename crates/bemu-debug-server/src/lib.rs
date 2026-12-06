//! The debugger and its API: breakpoints, stepping, counters, history, the events, the requests
//! of the debug API (served over HTTP on the desktop). The commands of the menus some requests run
//! are given to it (`DebugServer::with_command_runner`): they are above it.

pub mod debug_server;
