//! The DevCart, the development cartridge of cpclib-devcart, on the expansion port.
//!
//! The card's behaviour is cpclib-devcart's [`Card`] (the same code as the card's reference):
//! this crate wires it to the port's pins, and serves the card's protocol on the host's network
//! so that `devcart` and bndbuild drive the emulated card as they drive the real one.

use std::any::Any;

use bemu_base::chip::Chip;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPin, ExpansionPort};
pub use cpclib_devcart::card::{Card, Disable};
pub use cpclib_devcart::protocol::{Request, Response};
use cpclib_devcart::net::Server;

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
        }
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
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
