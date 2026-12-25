//! The state a device of the CPC keeps (a card, a device on the printer or the joystick port).

/// What a device (a card on the expansion port, a device on the printer or the joystick port)
/// keeps of its own state in a snapshot's BEMU chunk and in the rewind checkpoints: its
/// registers, its RAM, its clock; not its media (an SD card's folder, a ROM file), which the
/// machine's configuration gives again.
pub trait DeviceState {
    /// Its record in the BEMU chunk: 4 bytes, the device's own (not `MOBO` nor `XRAM`).
    fn state_code(&self) -> [u8; 4];

    fn save_state(&self) -> Vec<u8>;

    /// Back to a state of [`DeviceState::save_state`].
    fn restore_state(&mut self, state: &[u8]) -> Result<(), String>;

    /// Back to a state a snapshot kept: [`DeviceState::restore_state`], but a memory kept in a file of
    /// the host's stays as it is, as the discs do. The file has what was written since the snapshot
    /// was taken, which would be lost.
    fn restore_snapshot(&mut self, state: &[u8]) -> Result<(), String> {
        self.restore_state(state)
    }

    /// Whether running again from a state saved now does what the machine did: `Err` says why
    /// not (files open on the host, a network connection), and the rewind stops there.
    fn replayable(&self) -> Result<(), String> {
        Ok(())
    }

    /// How many times the device changed the host's files (written, erased, renamed) so far:
    /// a replay over one would do it again, so the rewind refuses it. Not in the state: a
    /// restore keeps it.
    fn host_writes(&self) -> u64 {
        0
    }

    /// A large memory of the device (a flash, a RAM), which the rewind keeps apart, 16K by 16K
    /// and only where written, as the CPC's RAM: [`DeviceState::save_registers`] leaves it out.
    fn memory(&self) -> Option<&[u8]> {
        None
    }

    fn memory_mut(&mut self) -> Option<&mut [u8]> {
        None
    }

    /// The state without [`DeviceState::memory`] (all of it for a device without one).
    fn save_registers(&self) -> Vec<u8> {
        self.save_state()
    }

    /// Back to a state of [`DeviceState::save_registers`]: the memory is left as it is.
    fn restore_registers(&mut self, state: &[u8]) -> Result<(), String> {
        self.restore_state(state)
    }
}
