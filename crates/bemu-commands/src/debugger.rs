//! The debugger the commands drive: `bemu-debug-server`'s, with the `debug` feature. Without it
//! (the Android build), a debugger that cannot be made: the commands and the frames are given
//! none ([`crate::commands::CommandTarget::debugger`] is `None`), their code is the same.

#[cfg(feature = "debug")]
pub use bemu_debug_server::debug_server::{
    location_name, Back, BackRun, Beam, CommandArg, CommandFailure, CommandInfo, CommandRunner,
    DebugServer, FormRefusal, RanInstruction, DEFAULT_PORT,
};
#[cfg(feature = "debug")]
pub use bemu_debug_server::rewind;

#[cfg(not(feature = "debug"))]
pub use stand_in::*;

#[cfg(not(feature = "debug"))]
mod stand_in {
    use bemu_core::monitor::Monitor;
    use bemu_core::motherboard::Motherboard;

    /// The debug server's port, were there one.
    pub const DEFAULT_PORT: u16 = 6128;

    /// No debugger in this build: none can be made.
    pub enum DebugServer {}

    /// The beam's position, for a debugger there is not.
    #[derive(Clone, Copy, Debug)]
    pub struct Beam;

    impl Beam {
        pub fn of(_: &dyn bemu_core::monitor::AnyMonitor) -> Self {
            Beam
        }
    }

    /// What the debugger counted of the memory's use, were there one.
    pub enum Activity {}

    impl Activity {
        pub fn executed(&self, _: u16) -> u32 {
            match *self {}
        }
        pub fn read(&self, _: u16) -> u32 {
            match *self {}
        }
        pub fn written(&self, _: u16) -> u32 {
            match *self {}
        }
        pub fn routines(&self) -> &std::collections::BTreeMap<u16, ()> {
            match *self {}
        }
    }

    #[allow(clippy::needless_pass_by_ref_mut)]
    impl DebugServer {
        pub fn paused(&self) -> bool {
            match *self {}
        }
        pub fn set_paused(&mut self, _: bool) {
            match *self {}
        }
        pub fn is_active(&self) -> bool {
            match *self {}
        }
        pub fn before_running(&mut self, _: &mut Motherboard) {
            match *self {}
        }
        pub fn cancel_typing(&mut self, _: &mut Motherboard) {
            match *self {}
        }
        pub fn reset_done(&mut self, _: bool) {
            match *self {}
        }
        pub fn after_running(&mut self, _: &Motherboard) {
            match *self {}
        }
        pub fn after_instruction(&mut self, _: &mut Motherboard) {
            match *self {}
        }
        pub fn set_beam(&mut self, _: Beam) {
            match *self {}
        }
        pub fn frame_completed(&mut self, _: &Motherboard) {
            match *self {}
        }
        pub fn keep_picture(&mut self, _: &image::RgbImage, _: &Motherboard) {
            match *self {}
        }
        pub fn symbols(&self) -> &bemu_base::symbols::SymbolTable {
            match *self {}
        }
        pub fn notes(&self) -> &bemu_base::notes::Notes {
            match *self {}
        }
        pub fn project_file(&self) -> Option<&str> {
            match *self {}
        }
        pub fn set_label(&mut self, _: u16, _: &str) -> Result<(), String> {
            match *self {}
        }
        pub fn set_comment(&mut self, _: u16, _: &str) -> Result<(), String> {
            match *self {}
        }
        pub fn set_operand_number(&mut self, _: u16, _: bool) -> Result<(), String> {
            match *self {}
        }
        pub fn open_project(&mut self, _: &str) -> Result<String, String> {
            match *self {}
        }
        pub fn save_project_as(&mut self, _: &str) -> Result<(), String> {
            match *self {}
        }
        pub fn close_project(&mut self) {
            match *self {}
        }
        pub fn source_lines(&self) -> &std::sync::Arc<bemu_base::source_lines::SourceLines> {
            match *self {}
        }
        pub fn set_source_lines(&mut self, _: bemu_base::source_lines::SourceLines) {
            match *self {}
        }
        pub fn add_symbols(&mut self, _: &bemu_base::symbols::SymbolTable) {
            match *self {}
        }
        pub fn add_exec_breakpoint(&mut self, _: u16, _: &Motherboard) {
            match *self {}
        }
        pub fn add_advanced_breakpoint(&mut self, _: bemu_debug::breakpoints::AdvancedBreakpoint, _: &mut Motherboard) {
            match *self {}
        }
        pub fn set_frame(&mut self, _: &image::RgbImage) {
            match *self {}
        }
        pub fn request_quit(&mut self) {
            match *self {}
        }
        pub fn set_key_delays(&mut self, _: u64, _: u64) {
            match *self {}
        }
        pub fn type_keys(&mut self, _: Vec<Vec<bemu_input::keyboard::CpcKey>>) {
            match *self {}
        }
        pub fn watch_activity(&mut self, _: &mut Motherboard) {
            match *self {}
        }
        pub fn reset_activity(&mut self) {
            match *self {}
        }
        pub fn activity(&self) -> Option<&Activity> {
            match *self {}
        }
        pub fn watch_basic_assignments(&mut self, _: &mut Motherboard) {
            match *self {}
        }
        /// The past kept: never.
        pub fn rewind(&self) -> Option<&std::convert::Infallible> {
            match *self {}
        }
    }
}
