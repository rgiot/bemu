//! The DevCart, the development cartridge of cpclib-devcart, on the expansion port.
//!
//! The card's behaviour is cpclib-devcart's [`Card`] (the same code as the card's reference):
//! this crate wires it to the port's pins, and serves the card's protocol on the host's network
//! so that `devcart` and bndbuild drive the emulated card as they drive the real one.
//!
//! The card's other functions are bemu's own devices: the disc of its drive goes in bemu's drive
//! B, and its CPC Booster+ is [`bemu_ext_booster`]'s, its serial port on TCP
//! ([`DevCart::with_booster`]).

use std::any::Any;

use bemu_base::chip::Chip;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPin, ExpansionPort};
pub use bemu_ext_booster::booster::{Booster, Loopback, Model, TcpLink};
pub use cpclib_devcart::card::{Card, Disable};
use cpclib_devcart::net::Server;
pub use cpclib_devcart::protocol::{Request, Response};

/// The ticks (16 MHz) the card holds /RESET low.
const RESET_TICKS: u32 = 64;
/// The ticks between two looks at the network (1 ms).
const POLL_TICKS: u32 = 16_000;

pub struct DevCart {
    card: Card,
    server: Option<Server>,
    /// /RESET held low for so many more ticks.
    resetting: u32,
    /// The last tick saw a memory read (/MREQ and /RD low).
    reading: bool,
    poll: u32,
    /// The card's CPC Booster+.
    booster: Option<Booster>,
}

impl Default for DevCart {
    fn default() -> Self {
        Self::new()
    }
}

impl DevCart {
    /// A card no PC reaches (tests, scripts: see [`DevCart::request`]).
    pub fn new() -> Self {
        Self {
            card: Card::new(),
            server: None,
            resetting: 0,
            reading: false,
            poll: 0,
            booster: None,
        }
    }

    /// The card's CPC Booster+ answers at &FF00, its serial port wired to a TCP socket that
    /// listens on `address` (`127.0.0.1:6129`...): a PC tool talks to the CPC through it.
    pub fn with_booster(mut self, address: &str) -> std::io::Result<Self> {
        let link = TcpLink::listen(address)?;
        self.booster = Some(Booster::new(Model::BoosterPlus).with_link(Box::new(link)));
        Ok(self)
    }

    /// The card's Booster, with what its serial port is wired to (tests).
    pub fn with_booster_board(mut self, booster: Booster) -> Self {
        self.booster = Some(booster);
        self
    }

    pub fn booster(&self) -> Option<&Booster> {
        self.booster.as_ref()
    }

    /// A card that serves its protocol on `address` (`127.0.0.1:6128`, `0.0.0.0:6128`...).
    pub fn listen(address: &str) -> std::io::Result<Self> {
        let mut card = Self::new();
        card.server = Some(Server::listen(address)?);
        Ok(card)
    }

    /// The address the card listens to.
    pub fn address(&self) -> Option<std::net::SocketAddr> {
        self.server.as_ref().map(Server::address)
    }

    /// A request as the PC sends it.
    pub fn request(&mut self, request: Request) -> Response {
        self.card.handle(request)
    }

    pub fn card(&self) -> &Card {
        &self.card
    }

    fn serve(&mut self) {
        if let Some(server) = &self.server {
            while let Some(pending) = server.try_next() {
                let response = self.card.handle(pending.request.clone());
                pending.reply(response);
            }
        }
    }
}

impl ExpansionDevice for DevCart {
    fn tick(&mut self, port: &mut ExpansionPort) {
        if let Some(booster) = &mut self.booster {
            booster.tick(port);
        }

        self.poll += 1;
        if self.poll >= POLL_TICKS {
            self.poll = 0;
            self.serve();
        }

        if self.card.take_reset_request() {
            self.resetting = RESET_TICKS;
        }
        if self.resetting > 0 {
            self.resetting -= 1;
            port.assert(ExpansionPin::Neg_RESET);
            return;
        }

        if let Some(address) = port.memory_read() {
            if !self.reading && !port.get_pin(ExpansionPin::Neg_M1) {
                self.card.opcode_fetch(address);
            }
            self.reading = true;
            let rom = !port.get_pin(ExpansionPin::Neg_ROMEN);
            if let Some((byte, disable)) = self.card.read(address, rom) {
                port.assert(match disable {
                    Disable::Rom => ExpansionPin::ROMDIS,
                    Disable::Ram => ExpansionPin::RAMDIS,
                });
                port.drive_data(byte);
            }
        } else {
            self.reading = false;
        }

        if let Some((address, value)) = port.io_write_started() {
            self.card.io_write(address, value);
        }
        if let Some(address) = port.io_read() {
            if let Some(value) = self.card.io_read(address) {
                port.drive_data(value);
            }
        }
    }

    fn reset(&mut self) {
        self.card.cpc_reset();
        self.reading = false;
        if let Some(booster) = &mut self.booster {
            booster.reset();
        }
    }

    fn sound(&self) -> [f32; 2] {
        self.booster.as_ref().map_or([0.0; 2], Booster::sound)
    }

    fn take_disc_change(&mut self) -> Option<Option<Vec<u8>>> {
        self.card.take_disc_change()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
