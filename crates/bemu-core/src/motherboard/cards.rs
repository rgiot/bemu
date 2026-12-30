//! What is plugged in a board: the expansion port's cards, the printer, the joystick port, the
//! cartridge.

use super::*;

impl<V: VideoChips> Board<V> {
    /// Plug a card on the expansion port (after the ones already there). A card that does not
    /// fit this machine stays out: [`Self::try_plug_expansion`] tells why.
    pub fn plug_expansion(&mut self, device: Box<dyn ExpansionDevice>) {
        let _ = self.try_plug_expansion(device);
    }

    /// Plug a card on the expansion port (after the ones already there), unless it cannot be
    /// fitted in this machine ([`ExpansionDevice::fits`]): every way a card comes in goes through
    /// here, so that a card is never in a machine it was not made for.
    pub fn try_plug_expansion(&mut self, device: Box<dyn ExpansionDevice>) -> Result<(), String> {
        device.fits(self.model, self.video.crtc_type())?;
        self.host_changed();
        self.expansion_port
            .get_or_insert_with(Box::default)
            .plug(device);
        self.update_sound_mix();
        Ok(())
    }

    /// The machine became another one (its model, its CRTC): the cards that do not fit it
    /// ([`ExpansionDevice::fits`]) are taken out.
    pub(super) fn unplug_misfit_expansions(&mut self) {
        let (model, crtc) = (self.model, self.video.crtc_type());
        let Some(port) = self.expansion_port.as_deref_mut() else {
            return;
        };
        let out = port.unplug_where(|device| device.fits(model, crtc).is_err());
        if port.is_empty() {
            self.expansion_port = None;
        }
        if !out.is_empty() {
            self.host_changed();
            self.update_sound_mix();
        }
    }

    /// Plug a device on the printer port (in place of the one there): it finds there what the CPC
    /// last wrote.
    pub fn plug_printer(&mut self, device: Box<dyn PrinterDevice>) {
        self.host_changed();
        let port = self.printer_port.get_or_insert_with(|| {
            let mut port = Box::<PrinterPort>::default();
            port.hold(self.printer_byte);
            port
        });
        port.plug(device);
        self.update_sound_mix();
    }

    /// A card making sound on the expansion port, or a device making sound on the printer port.
    pub(super) fn sound_cards_fitted(&self) -> bool {
        self.expansion_port.as_ref().is_some_and(|port| port.has_sound())
            || self
                .printer_port
                .as_ref()
                .is_some_and(|port| port.has_sound())
    }

    /// The AY's share of the sound: all of it alone, half with cards that make sound.
    pub(super) fn update_sound_mix(&mut self) {
        let cards = self.sound_cards_fitted();
        self.psg
            .set_extra_sound([0.0; 2], if cards { 0.5 } else { 1.0 });
    }

    pub fn expansion_port(&self) -> Option<&ExpansionPort> {
        self.expansion_port.as_deref()
    }

    pub fn expansion_port_mut(&mut self) -> Option<&mut ExpansionPort> {
        self.expansion_port.as_deref_mut()
    }

    pub fn printer_port_mut(&mut self) -> Option<&mut PrinterPort> {
        self.printer_port.as_deref_mut()
    }

    pub fn printer_port(&self) -> Option<&PrinterPort> {
        self.printer_port.as_deref()
    }

    /// The sound chips of the cards, named (`right`, `left` for a PlayCity), for the sound
    /// export.
    pub fn expansion_sound_chips(&mut self) -> Vec<(&'static str, &mut bemu_chips::psg::Psg)> {
        self.expansion_port
            .as_deref_mut()
            .map(|port| {
                port.devices_mut()
                    .flat_map(|device| device.sound_chips())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The cards' sound for the coming microsecond.
    pub(super) fn expansion_sound(&self) -> [f32; 2] {
        let mut sound = self
            .printer_port
            .as_ref()
            .map_or([0.0; 2], |port| port.sound());
        if let Some(port) = &self.expansion_port {
            for device in port.devices() {
                let [left, right] = device.sound();
                sound[0] += left;
                sound[1] += right;
            }
        }
        sound
    }

    /// Unplug the first card of type `T` from the expansion port, the machine running on.
    pub fn unplug_expansion<T: ExpansionDevice>(&mut self) -> Option<Box<dyn ExpansionDevice>> {
        self.host_changed();
        let port = self.expansion_port.as_deref_mut()?;
        let card = port.unplug::<T>();
        if port.is_empty() {
            self.expansion_port = None;
        }
        self.update_sound_mix();
        card
    }

    /// Plug `device` on the joystick port, in place of joystick 1 (the one there is unplugged).
    pub fn plug_joystick_port(&mut self, device: Box<dyn JoystickPortDevice>) {
        self.host_changed();
        self.joystick_port = Some(device);
    }

    /// Take the device off the joystick port: joystick 1 answers again.
    pub fn unplug_joystick_port(&mut self) -> Option<Box<dyn JoystickPortDevice>> {
        self.host_changed();
        self.joystick_port.take()
    }

    /// The device on the joystick port, if any.
    pub fn joystick_port(&self) -> Option<&dyn JoystickPortDevice> {
        self.joystick_port.as_deref()
    }

    pub fn joystick_port_mut(&mut self) -> Option<&mut dyn JoystickPortDevice> {
        self.joystick_port.as_deref_mut()
    }

    /// Whether the device on the joystick port is a `T`.
    pub fn has_joystick_port<T: JoystickPortDevice>(&self) -> bool {
        self.joystick_port.as_ref().is_some_and(|device| device.as_any().is::<T>())
    }

    /// A device plugged follows the mouse's moves (a mouse, not a light gun): the host can
    /// capture its pointer.
    pub fn wants_relative_pointer(&self) -> bool {
        self.joystick_port.as_ref().is_some_and(|device| device.relative_pointer())
            || self.expansion_port.as_ref().is_some_and(|port| port.relative_pointer())
    }

    /// The host's mouse moved (once a poll): the pointing devices plugged follow it.
    pub fn pointer(&mut self, pointer: &Pointer) {
        let now = self.t_state_counter().value() as u64;
        if let Some(device) = &mut self.joystick_port {
            device.pointer(pointer, now);
        }
        if let Some(port) = &mut self.expansion_port {
            port.pointer(pointer);
        }
    }

    /// Whether a card of type `T` is on the expansion port.
    /// Take every card off the expansion port.
    pub fn unplug_expansions(&mut self) -> Vec<Box<dyn ExpansionDevice>> {
        self.host_changed();
        let cards = self.expansion_port.take().map_or_else(Vec::new, |mut port| port.unplug_all());
        self.update_sound_mix();
        cards
    }

    /// Plug `cards`, but those of a kind already plugged (another machine's cards carried onto this
    /// one, which may come with its own).
    pub fn plug_expansions_missing(&mut self, cards: Vec<Box<dyn ExpansionDevice>>) {
        for card in cards {
            if !self.expansion_port.as_deref().is_some_and(|port| port.has_one_like(card.as_ref())) {
                self.plug_expansion(card);
            }
        }
    }

    pub fn has_expansion<T: ExpansionDevice>(&self) -> bool {
        self.expansion_port
            .as_deref()
            .is_some_and(|port| port.device::<T>().is_some())
    }

    /// Unplug whatever is on the printer port.
    pub fn unplug_printer(&mut self) -> Option<Box<dyn PrinterDevice>> {
        self.host_changed();
        let device = self.printer_port.take().and_then(|mut port| port.unplug());
        // nothing drives BUSY: it is high, as with no printer
        self.ppi.set_pin(PpiPin::B6, true);
        self.update_sound_mix();
        device
    }

    /// Put `cartridge` in the slot of a CPC+ (`None`: its system cartridge). Restart it
    /// afterwards, as the cartridge is changed with the power off.
    pub fn insert_cartridge(&mut self, cartridge: Option<bemu_chips::asic::Cartridge>) {
        self.host_changed();
        self.cartridge_device = None;
        self.memory.insert_cartridge(cartridge, self.keyboard_layout);
    }

    /// Put in the slot of a CPC+ a cartridge with a processor of its own (a C4CPC), whose memory
    /// is what it holds at power on. Restart the machine afterwards.
    pub fn plug_cartridge_device(&mut self, mut device: Box<dyn CartridgeDevice>) -> Result<(), String> {
        let cartridge = device.power_on()?;
        self.insert_cartridge(Some(cartridge));
        self.cartridge_device = Some(device);
        Ok(())
    }

    /// The cartridge in the slot is a `T`.
    pub fn cartridge_device<T: CartridgeDevice>(&self) -> Option<&T> {
        self.cartridge_device.as_ref()?.as_any().downcast_ref()
    }

    pub fn cartridge_device_mut<T: CartridgeDevice>(&mut self) -> Option<&mut T> {
        self.cartridge_device.as_mut()?.as_any_mut().downcast_mut()
    }

    /// The cartridge with a processor of its own is switched off and on (its button): its memory
    /// is filled again. Restart the machine afterwards.
    pub fn power_on_cartridge_device(&mut self) -> Result<(), String> {
        let Some(device) = &mut self.cartridge_device else {
            return Ok(());
        };
        let cartridge = device.power_on()?;
        self.fill_cartridge_device(cartridge);
        Ok(())
    }

    /// The memory of the cartridge with a processor of its own holds `cartridge` now. Restart the
    /// machine afterwards.
    pub fn fill_cartridge_device(&mut self, cartridge: bemu_chips::asic::Cartridge) {
        self.host_changed();
        self.memory.insert_cartridge(Some(cartridge), self.keyboard_layout);
    }

    /// The cartridge in the slot of a CPC+ (`None`: its system cartridge, or a CPC).
    pub fn cartridge(&self) -> Option<&bemu_chips::asic::Cartridge> {
        self.memory.inserted_cartridge()
    }

    /// The cartridge of a CPC+, the system one included (`None`: a CPC).
    pub fn any_cartridge(&self) -> Option<&bemu_chips::asic::Cartridge> {
        self.memory.cartridge()
    }

    /// One byte of cartridge page `page` (a CPC+), whatever is paged.
    pub fn read_cartridge_byte(&self, page: u8, offset: u16) -> Option<u8> {
        use bemu_chips::memory::Readable;
        Some(self.memory.cartridge()?.page(page).read(offset & 0x3fff))
    }

    /// The cartridge page upper ROM `number` reads (a CPC+; `None`: a ROM of its own, a CPC).
    pub fn cartridge_page_of_upper_rom(&self, number: u8) -> Option<u8> {
        self.memory.cartridge()?;
        if self.memory.upper_rom(number).is_some() {
            return None;
        }
        self.video.plus_asic().map(|_| bemu_chips::asic::Asic::cartridge_page_of_rom(number))
    }
}
