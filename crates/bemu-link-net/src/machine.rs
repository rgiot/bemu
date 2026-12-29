//! A whole machine as bytes, for another bemu to build one that runs alike.

use bemu_base::model::CpcModel;
use bemu_chips::cartridge::Cartridge;
use bemu_chips::crtc::CrtcType;
use bemu_chips::fdc::FdcDrive;
use bemu_chips::ga::GateArrayType;
use bemu_core::motherboard::{Motherboard, MotherboardBuilder, Precision};
use bemu_ext_link::{Cable, CableEnd, Vn96, Wire};
use bemu_input::keyboard::KeyboardLayout;
use bemu_media::disc_image::DiscImage;
use bemu_media::tape::Tape;
use serde::{Deserialize, Serialize};

const BANK: usize = 0x4000;
/// The extra pages of 64K a CPC's own banking reaches, and the banks of the largest card.
const MOST_PAGES: usize = 8;
const MOST_BANKS: usize = 64;

/// What links the CPCs: they all have the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Link {
    /// The Virtual Net 96, for any number of CPCs.
    VirtualNet,
    /// The crossed cable, between two.
    Cable,
}

impl Link {
    /// The link's device on the printer port of `machine`.
    pub fn of(machine: &Motherboard) -> Option<Self> {
        let port = machine.printer_port()?;
        if port.device_as::<Vn96>().is_some() {
            Some(Self::VirtualNet)
        } else {
            port.device_as::<CableEnd>().map(|_| Self::Cable)
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::VirtualNet => Vn96::NAME,
            Self::Cable => CableEnd::NAME,
        }
    }

    /// The CPCs it takes at most.
    pub fn most(self) -> usize {
        match self {
            Self::VirtualNet => 8,
            Self::Cable => 2,
        }
    }
}

/// The line the CPCs of a session share.
#[derive(Default)]
pub struct SharedLine {
    wire: Wire,
    cable: Cable,
}

impl SharedLine {
    /// The device of `machine` goes on this line, its CPC at the microsecond `clock`.
    pub fn take(&self, machine: &mut Motherboard, clock: u64) -> Result<(), String> {
        let port = machine
            .printer_port_mut()
            .ok_or("nothing on the printer port")?;
        if let Some(device) = port.device_as_mut::<Vn96>() {
            device.move_to(&self.wire);
            device.start_at(clock);
            return Ok(());
        }
        let end = port
            .device_as_mut::<CableEnd>()
            .ok_or("no link on the printer port")?;
        if !end.move_to(&self.cable) {
            return Err("the link cable has two ends".to_owned());
        }
        end.start_at(clock);
        Ok(())
    }
}

/// A machine: what it is made of, what is in its drives, and the state of all of it.
#[derive(Serialize, Deserialize)]
pub struct MachineImage {
    model: CpcModel,
    crtc: CrtcType,
    gate_array: GateArrayType,
    layout: KeyboardLayout,
    disc_interface: bool,
    extra_pages: usize,
    card_banks: Option<usize>,
    /// The upper ROMs, by slot.
    roms: Vec<(u8, Vec<u8>)>,
    /// (a CPC+'s, when it is not the system one)
    cartridge: Option<Cartridge>,
    discs: [Option<DiscImage>; 2],
    tape: Option<Tape>,
    link: Link,
    state: Vec<u8>,
    devices: Vec<([u8; 4], Vec<u8>)>,
    ram: Vec<u8>,
}

impl MachineImage {
    /// `machine` as it is. An error names what no other bemu could have as this one does: a card (its
    /// files, its clock are this computer's), a Gotek.
    pub fn of(machine: &Motherboard) -> Result<Self, String> {
        let link = Link::of(machine).ok_or(
            "no link on the printer port: plug the Virtual Net 96 or the link cable first",
        )?;
        let cards: Vec<&str> = machine
            .expansion_port()
            .into_iter()
            .flat_map(|port| port.devices().map(|card| card.device_name()))
            .chain(machine.joystick_port().map(|device| device.name()))
            .chain(machine.device_state_list().1)
            .collect();
        if let Some(card) = cards.first() {
            return Err(format!(
                "{card} cannot be given to the other bemus: unplug it first"
            ));
        }
        let image = Self {
            model: machine.model(),
            crtc: machine.crtc_type(),
            gate_array: machine.gate_array_type(),
            layout: machine.keyboard_layout(),
            disc_interface: machine.has_disc_interface(),
            extra_pages: machine.extra_ram_pages(),
            card_banks: machine.large_ram_expansion_bank_count(),
            roms: (0..=255)
                .filter_map(|slot| machine.upper_rom(slot).map(|rom| (slot, rom.to_vec())))
                .collect(),
            cartridge: machine.cartridge().cloned(),
            discs: [FdcDrive::A, FdcDrive::B].map(|drive| machine.fdc().image(drive).cloned()),
            tape: machine.tape_deck().map(|deck| deck.tape().clone()),
            link,
            state: machine.save_state(),
            devices: machine.device_states().0,
            ram: machine.ram_banks().into_iter().flatten().copied().collect(),
        };
        // (what the others will have is this machine, or it is said now, not when the game goes wrong)
        let built = image.build()?;
        let rom = |machine: &Motherboard| -> Vec<u8> {
            (0..BANK as u16)
                .map(|address| machine.read_lower_rom_byte(address))
                .collect()
        };
        if fingerprint(&built) != fingerprint(machine) || rom(&built) != rom(machine) {
            return Err("this CPC cannot be given to the other bemus as it is".to_owned());
        }
        Ok(image)
    }

    pub fn link(&self) -> Link {
        self.link
    }

    /// The machine, its link's device on a line of its own; its discs have no file (nothing it
    /// writes goes to this computer's). What comes from the network is checked first.
    pub fn build(&self) -> Result<Motherboard, String> {
        let whole = self.extra_pages <= MOST_PAGES
            && self
                .card_banks
                .is_none_or(|banks| (1..=MOST_BANKS).contains(&banks))
            && self.discs.iter().flatten().all(DiscImage::is_whole)
            && self.cartridge.as_ref().is_none_or(Cartridge::is_whole)
            && self.roms.iter().all(|(_, rom)| rom.len() == BANK);
        if !whole {
            return Err("a damaged machine".to_owned());
        }
        let mut builder = MotherboardBuilder::default();
        builder
            .set_model(self.model)
            .set_crtc(self.crtc)
            .set_gate_array_type(self.gate_array)
            .set_disc_interface(self.disc_interface)
            .set_keyboard_layout(self.layout)
            .set_extra_ram_pages(self.extra_pages)
            // (nobody sees its picture: its program runs the same)
            .set_precision(Precision::Nop);
        builder.check()?;
        if let Some(banks) = self.card_banks {
            builder.plug_large_ram_expansion(banks);
        }
        let mut machine = builder.build();
        for slot in 0..=255 {
            let rom = self
                .roms
                .iter()
                .find(|(at, _)| *at == slot)
                .map(|(_, rom)| &rom[..]);
            if machine.upper_rom(slot) != rom {
                machine.set_upper_rom(slot, rom)?;
            }
        }
        if let Some(cartridge) = &self.cartridge {
            machine.insert_cartridge(Some(cartridge.clone()));
        }
        for (drive, disc) in [FdcDrive::A, FdcDrive::B].into_iter().zip(&self.discs) {
            machine.insert_disc(drive, disc.clone());
        }
        if let Some(tape) = &self.tape {
            machine.insert_tape(Some(tape.clone()));
        }
        machine.plug_printer(match self.link {
            Link::VirtualNet => Box::<Vn96>::default(),
            Link::Cable => Box::<CableEnd>::default(),
        });
        machine.restore_state(&self.state)?;
        let devices: Vec<([u8; 4], &[u8])> = self
            .devices
            .iter()
            .map(|(code, state)| (*code, &state[..]))
            .collect();
        machine.restore_device_states(&devices)?;
        let banks = machine.ram_banks_mut();
        if banks.len() * BANK != self.ram.len() {
            return Err("a damaged machine: its RAM is of another size".to_owned());
        }
        for (bank, bytes) in banks.into_iter().zip(self.ram.chunks_exact(BANK)) {
            bank.copy_from_slice(bytes);
        }
        Ok(machine)
    }
}

/// What tells two machines that ran the same program from two that did not: the RAM, the Z80, the
/// chips a program reads (the same number on every computer). Neither the keyboard, which each
/// run is given, nor what the host has a hand in: the sound asked for, the picture, whether a disc
/// was saved.
pub fn fingerprint(machine: &Motherboard) -> u64 {
    const PARTS: [&str; 6] = ["cpu", "video", "pal", "ppi", "rom_selector", "model"];
    let mut hash = 0u64;
    let mut add = |bytes: &[u8]| {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            hash = (hash.rotate_left(5) ^ u64::from_le_bytes(word))
                .wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    };
    for (name, bytes) in machine.state_parts_without_pixels() {
        if PARTS.contains(&name) {
            add(&bytes);
        }
    }
    let psg: Vec<u8> = (0..14)
        .map(|register| machine.psg().register(register))
        .collect();
    add(&psg);
    for (_, state) in machine.device_states().0 {
        add(&state);
    }
    for bank in machine.ram_banks() {
        add(bank);
    }
    hash
}
