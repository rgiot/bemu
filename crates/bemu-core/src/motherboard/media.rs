//! The discs and the tapes of a board: what is in the drives and the deck, and their files.

use super::*;

/// The files of the discs in the drives A and B, for the host: no part of the machine's state.
#[derive(Default)]
pub(super) struct DiscFiles {
    /// The files the discs of drives A and B are saved to when the FDC wrote to them (see
    /// [`Motherboard::set_disc_file`]), and those saved since [`Motherboard::take_saved_disc_files`].
    pub(super) files: [Option<String>; 2],
    pub(super) saved: Vec<String>,
    /// Those that could not be, and why, since [`Motherboard::take_disc_errors`].
    pub(super) errors: Vec<String>,
    /// See [`Motherboard::take_changed_discs`].
    pub(super) changed: [bool; 2],
}

impl<V: VideoChips> Board<V> {
    /// Save the disc of `drive` to `file` (a DSK, an HFE, or `archive.zip[#entry]`) whenever the
    /// FDC wrote to it: when the motor stops, when another disc replaces it
    /// ([`Motherboard::insert_disc`]), and on [`Motherboard::save_modified_discs`]. None: never.
    pub fn set_disc_file(&mut self, drive: FdcDrive, file: Option<String>) {
        self.discs.files[drive as usize] = file;
    }

    /// Save the discs the FDC wrote to, to their files (see [`Motherboard::set_disc_file`]).
    pub fn save_modified_discs(&mut self) {
        for drive in [FdcDrive::A, FdcDrive::B] {
            self.save_disc(drive);
        }
    }

    pub(super) fn save_disc(&mut self, drive: FdcDrive) {
        // (a Gotek's disc is a file of its key)
        if self.fdc.store_device_disc(drive) {
            return;
        }
        let Some(file) = self.discs.files[drive as usize].clone() else {
            return;
        };
        if !self.fdc.is_modified(drive) {
            return;
        }
        let Some(image) = self.fdc.image(drive) else {
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        match bemu_media::disc_image::save_disc_file(&file, image) {
            Ok(()) => {
                self.fdc.mark_saved(drive);
                eprintln!("{file}: saved");
                self.discs.saved.push(file);
            }
            Err(e) => {
                let error = format!("cannot save the disc: {e}");
                eprintln!("{error}");
                self.discs.errors.push(error);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (file, image);
    }

    /// The files saved since the last call (a watcher should not take them for outside changes).
    pub fn take_saved_disc_files(&mut self) -> Vec<String> {
        std::mem::take(&mut self.discs.saved)
    }

    /// Why the discs written to could not be saved, since the last call.
    pub fn take_disc_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.discs.errors)
    }

    /// Put `image` in `drive` (None ejects), the disc there saved first if it was written to. It
    /// has no file until [`Motherboard::set_disc_file`] gives it one: the file there was the other
    /// disc's.
    pub fn insert_disc(&mut self, drive: FdcDrive, image: Option<bemu_media::disc_image::DiscImage>) {
        self.host_changed();
        self.save_disc(drive);
        self.discs.files[drive as usize] = None;
        self.discs.changed[drive as usize] = true;
        self.fdc.insert_image(drive, image);
    }

    /// The drives whose disc was changed since the last call: the names a host has for the discs
    /// are those of others, unless it changed them itself (the debug server does too).
    pub fn take_changed_discs(&mut self) -> [bool; 2] {
        std::mem::take(&mut self.discs.changed)
    }

    /// The discs of the two drives change places, and the files they are saved in with them.
    pub fn swap_discs(&mut self) {
        self.host_changed();
        self.fdc.swap_discs();
        self.discs.files.swap(0, 1);
        self.discs.changed = [true; 2];
    }

    /// Put `tape` in the cassette deck (rewound, PLAY down: it plays when the CPC starts the
    /// motor); `None` ejects it.
    pub fn insert_tape(&mut self, tape: Option<bemu_media::tape::Tape>) {
        self.host_changed();
        self.tape = tape.map(|tape| Box::new(bemu_media::tape::TapeDeck::new(tape)));
        self.update_sound_mix();
        if self.tape.is_none() {
            self.ppi.set_pin(PpiPin::B7, Self::CASSETTE_IDLE);
        }
    }

    /// The cassette deck of `other` comes here, as it is (a reset machine keeps its deck).
    pub(crate) fn take_tape_deck_from<W: VideoChips>(&mut self, other: &mut Board<W>) {
        self.tape = other.tape.take();
        self.tape_speaker_off = other.tape_speaker_off;
    }

    /// Whether the tape is heard on the speaker (a 464 or a 464 Plus only: their deck's
    /// preamplifier is wired to it, the external deck of a 664 or a 6128 is not).
    pub fn tape_speaker(&self) -> bool {
        !self.tape_speaker_off
    }

    /// The tape heard on a 464's speaker (`true`, as on the real machine) or not.
    pub fn set_tape_speaker(&mut self, on: bool) {
        self.tape_speaker_off = !on;
        if !on {
            self.update_sound_mix();
        }
    }

    /// Record what the CPC writes on its cassette port (File > Tape > Record), from now.
    pub fn start_tape_recording(&mut self) {
        self.tape_recorder = Some(Box::default());
    }

    /// The recording, as a CDT (`None`: not recording).
    pub fn stop_tape_recording(&mut self) -> Option<Vec<u8>> {
        self.tape_recorder.take().map(|recorder| recorder.to_cdt())
    }

    pub fn tape_recorder(&self) -> Option<&bemu_media::tape::TapeRecorder> {
        self.tape_recorder.as_deref()
    }

    pub fn tape_deck(&self) -> Option<&bemu_media::tape::TapeDeck> {
        self.tape.as_deref()
    }

    pub fn tape_deck_mut(&mut self) -> Option<&mut bemu_media::tape::TapeDeck> {
        self.tape.as_deref_mut()
    }
}
