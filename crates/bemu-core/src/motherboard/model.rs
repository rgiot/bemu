//! The model of a board and its chips: changing the machine, its CRTC, its Gate Array.

use super::*;

impl<V: VideoChips> Board<V> {
    /// The Gate Array's family, as the machine's settings name it (kept on the ASIC boards,
    /// whose Gate Array is in the ASIC, for the CPC the machine goes back to).
    pub fn gate_array_type(&self) -> GateArrayType {
        self.ga_type
    }

    /// The Gate Array's family as the settings name it; the board the machine is on changes
    /// with it ([`Motherboard::set_gate_array_type`]).
    pub(crate) fn set_gate_array_type(&mut self, ga_type: GateArrayType) {
        self.ga_type = ga_type;
    }

    /// Become a `model`: its ROMs, and RAM banking only on a 6128 (the
    /// MMR is then back to the base 64K). A CPC+ brings its CRTC 3; leaving one gives back the
    /// CRTC the CPC had before (CRTC 0 when there was none). Restart it afterwards.
    pub fn set_model(&mut self, model: CpcModel) {
        self.host_changed();
        self.model = model;
        if !self.keyboard_layout.fits(model) {
            // no ROMs of this language for the model: the English ones
            self.keyboard_layout = Default::default();
        }
        let crtc_type = self.crtc_for_model(model);
        self.replace_crtc(crtc_type);
        self.memory.set_firmware(model, self.keyboard_layout);
        self.ram_banking = model.has_ram_banking();
        self.set_disc_interface(model.has_disc_interface());
        self.pal.reset();
        if !model.is_plus() {
            self.cartridge_device = None;
        }
    }

    /// The CRTC the machine has as a `model`: CRTC 3 on a CPC+, the one it had before on a CPC
    /// (the one fitted when it stays a CPC). Becoming a CPC+ remembers the CRTC it leaves.
    pub(crate) fn crtc_for_model(&mut self, model: CpcModel) -> CrtcType {
        let fitted = self.video.crtc_type();
        if model.is_plus() == (fitted == CrtcType::Crtc3) {
            fitted
        } else if model.is_plus() {
            self.crtc_before_plus = fitted;
            CrtcType::Crtc3
        } else {
            self.crtc_before_plus
        }
    }

    /// What port B's bit 7 (the cassette input) reads with no tape playing: 0 on the CPCs with a
    /// cassette port, 1 on the CPC+, which has none (Shaker A4 prints port B as #DE/#DF on a real
    /// 6128+).
    pub(super) const CASSETTE_IDLE: bool = V::IS_PLUS;

    /// What goes with the CRTC fitted: the CPC+ has no cassette input. (Its PPI, inside the
    /// ASIC, is the board's kind, see `VideoChips::PpiKind`.)
    pub(super) fn fit_crtc_chips(&mut self) {
        self.ppi.set_pin(PpiPin::B7, Self::CASSETTE_IDLE);
        // (a CRTC 3 or 4 is one chip with its Gate Array: the board's video part is built for
        // its chips)
    }

    /// Fit a CRTC of another type while the machine runs: the registers (masked as the new
    /// chip stores them), the selected register and the counters go over to the new chip, as a
    /// version 3 snapshot carries them, so the picture goes on where it was. CRTC 3 is inside the
    /// CPC+'s ASIC: a CPC+ takes no other, a CPC cannot take it (see [`Self::change_model`]).
    pub fn change_crtc(&mut self, crtc_type: CrtcType) -> Result<(), String> {
        self.check_crtc(crtc_type)?;
        self.host_changed();
        self.replace_crtc(crtc_type);
        Ok(())
    }

    /// Whether the machine can take a CRTC of `crtc_type` ([`Self::change_crtc`]).
    pub(crate) fn check_crtc(&self, crtc_type: CrtcType) -> Result<(), String> {
        if self.model.is_plus() && crtc_type != CrtcType::Crtc3 {
            return Err(format!(
                "the {} has its CRTC in its ASIC (CRTC 3)",
                self.model.name()
            ));
        }
        if !self.model.is_plus() && crtc_type == CrtcType::Crtc3 {
            return Err(format!(
                "CRTC 3 is inside the CPC+'s ASIC: the {} cannot have it",
                self.model.name()
            ));
        }
        Ok(())
    }

    /// The chip swapped, whatever the model: [`Self::change_crtc`] and [`Self::set_model`]. A
    /// variant of the chip fitted (CRTC 1A and 1B) keeps all of its state.
    ///
    /// Another chip is another board: [`Motherboard`] moves the machine to it first
    /// ([`Self::with_video`]), so the chip is already there.
    pub(super) fn replace_crtc(&mut self, crtc_type: CrtcType) {
        if self.video.crtc_type() == crtc_type {
            return;
        }
        if self.video.crtc_mut().become_variant(crtc_type) {
            self.fit_crtc_chips();
            return;
        }
        unreachable!("a {crtc_type:?} needs another board: the Motherboard moves to it first")
    }

    /// The machine moved to the video part `W` with a CRTC of `crtc_type` (another CRTC, or a
    /// CPC that becomes a CPC+): what [`Motherboard`] does before [`Self::replace_crtc`], when
    /// the board fitted cannot hold that chip. Everything but the video part moves as it is.
    ///
    /// The new chips start as the old ones stood, as far as their registers say: the CRTC's
    /// registers (masked as the new chip stores them), selected register and counters, as a
    /// version 3 snapshot carries them, and the Gate Array's inks, selected pen, RMR (mode and
    /// ROMs), interrupt counter and sequencer period. What no register holds (a mode written
    /// that the next line takes, the Gate Array's sync counters) starts afresh: the chips are
    /// swapped on a running machine, the next frame is whole.
    pub(crate) fn with_video<W: VideoChips>(self, crtc_type: CrtcType) -> Board<W> {
        let Board {
            video: old,
            cpu,
            pal,
            ppi,
            rom_selector,
            memory,
            large_ram_expansion,
            fdc,
            tape,
            tape_recorder,
            tape_speaker_off,
            expansion_port,
            printer_port,
            joystick_port,
            cartridge_device,
            io_write_serviced,
            us,
            trace_pc_from,
            trace_pc_to,
            trace_pc_min,
            last_traced_pc,
            floating_bus,
            memory_written,
            memory_read_served,
            write_pending,
            video_read,
            psg,
            keyboard,
            bus_log,
            access_maps,
            disc_files,
            saved_disc_files,
            changed_discs,
            io_writes,
            sync_watch,
            model,
            crtc_before_plus,
            ga_type,
            ram_banking,
            disc_interface,
            keyboard_layout,
            t_state_counter,
            nops_counter,
            pc_watch,
            pc_trigger,
            host_id,
            host_changes,
            host_edits,
            replaying,
            precision,
            fallback,
            short_cuts_ran: _,
            quarters_run,
            quiet_quarters_run,
            psg_bus: _,
            shortcut_lazy: _,
        } = self;
        let mut video = W::for_crtc(crtc_type);
        video.crtc_restore(&old.crtc_registers(), old.crtc_selected_register(), Some(old.crtc_counters()));
        for (pen, colour) in old.ga_palette().into_iter().enumerate() {
            let select = if pen == 16 { 0x10 } else { pen as u8 };
            video.ga_load_register(select);
            video.ga_load_register(0x40 | colour);
        }
        let pen = old.ga_selected_pen();
        video.ga_load_register(if pen == 16 { 0x10 } else { pen });
        // (the RMR without its interrupt reset: the counter is loaded next)
        video.ga_load_register(old.ga_rmr() & !0x10);
        video.ga_load_r52(old.ga_r52());
        video.ga_align(old.ga_period());
        video.ga_set_video(old.ga_video());
        let mut board = Board {
            video,
            cpu,
            pal,
            ppi: ppi.into_kind(),
            rom_selector,
            memory,
            large_ram_expansion,
            fdc,
            tape,
            tape_recorder,
            tape_speaker_off,
            expansion_port,
            printer_port,
            joystick_port,
            cartridge_device,
            io_write_serviced,
            us,
            trace_pc_from,
            trace_pc_to,
            trace_pc_min,
            last_traced_pc,
            floating_bus,
            memory_written,
            memory_read_served,
            write_pending,
            video_read,
            psg,
            keyboard,
            bus_log,
            access_maps,
            disc_files,
            saved_disc_files,
            changed_discs,
            io_writes,
            sync_watch,
            model,
            crtc_before_plus,
            ga_type,
            ram_banking,
            disc_interface,
            keyboard_layout,
            t_state_counter,
            nops_counter,
            pc_watch,
            pc_trigger,
            host_id,
            host_changes,
            host_edits,
            replaying,
            precision,
            fallback,
            short_cuts_ran: false,
            quarters_run,
            quiet_quarters_run,
            psg_bus: Default::default(),
            shortcut_lazy: Default::default(),
        };
        board.fit_crtc_chips();
        board
    }

    /// Become another model while running, as [`Self::set_model`] then the reset button: the
    /// RAM, the discs, the tape, the cards on the ports and the extra RAM stay.
    pub fn change_model(&mut self, model: CpcModel) {
        if model == self.model {
            return;
        }
        let old = self.model;
        let own_kb = |model: CpcModel| if model.has_ram_banking() { 128 } else { 64 };
        let total_kb = self.total_ram_kb();
        let disc_interface = self.disc_interface;
        self.set_model(model);
        // what was chosen beyond the old model's own stays: a RAM expansion (the new model's
        // own RAM otherwise), a DDI-1 added or a disc interface removed
        if total_kb != own_kb(old) {
            let _ = self.set_total_ram_kb(Some(total_kb));
        }
        if disc_interface != old.has_disc_interface() {
            self.set_disc_interface(disc_interface);
        }
        self.restart();
    }

    /// Fit or remove a disc interface (a DDI-1 on a 464): AMSDOS as upper
    /// ROM 7 and the FDC on its ports (the FDC alone on a CPC+: AMSDOS is a page of its cartridge,
    /// which the ASIC shows as ROM 7 with a drive or not).
    pub fn set_disc_interface(&mut self, fitted: bool) {
        self.host_changed();
        self.disc_interface = fitted;
        self.memory.set_amsdos(fitted);
    }

    pub fn has_disc_interface(&self) -> bool {
        self.disc_interface
    }

    /// Whether the MMR banks RAM (6128, or RAM expansion).
    pub fn has_ram_banking(&self) -> bool {
        self.ram_banking
    }

    /// Fit the ROMs of a language (and the keys they type): refused when there are none of it
    /// for the model (see `KeyboardLayout::fits`).
    pub fn set_keyboard_layout(
        &mut self,
        layout: bemu_input::keyboard::KeyboardLayout,
    ) -> Result<(), String> {
        if !layout.fits(self.model) {
            return Err(format!(
                "there are no {} ROMs for the {}",
                layout.language(),
                self.model.name()
            ));
        }
        self.host_changed();
        self.keyboard_layout = layout;
        self.memory.set_firmware(self.model, layout);
        Ok(())
    }

    /// What the keys type, as the ROMs fitted say.
    pub fn keyboard_layout(&self) -> bemu_input::keyboard::KeyboardLayout {
        self.keyboard_layout
    }

    pub fn model(&self) -> CpcModel {
        self.model
    }
}
