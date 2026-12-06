//! An AMSDOS file (its 128-byte header, then the data) put in the CPC's memory as `LOAD` and `RUN"`
//! do from a disc: `load-file` and `run-file` (File > Amsdos).
//!
//! The header says everything: the type (BASIC or binary, protected or not), the address of the
//! data, its length and where a binary starts. A file without a valid header is not an AMSDOS
//! file (a text listing is for `basic-load`).

use bemu_core::motherboard::Motherboard;

/// The header's size: the data starts after it.
pub const HEADER_SIZE: usize = 128;

/// What the header says a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A tokenised BASIC program: `LOAD` puts it at the start of the BASIC area.
    Basic,
    /// A binary: `LOAD` puts it at the load address, `RUN"` starts it at the execution address.
    Binary,
}

/// A parsed AMSDOS file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub kind: Kind,
    /// The file is protected (a BASIC program that cannot be listed, a binary read without
    /// being listed): the bit 0 of the type.
    pub protected: bool,
    /// Where the data goes (the header's; BASIC goes to the BASIC area whatever it says).
    pub(crate) load_address: u16,
    /// Where a binary starts.
    pub(crate) execution_address: u16,
    /// The data, as long as the header says.
    pub data: Vec<u8>,
}

/// Why a file is not an AMSDOS file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Shorter than a header.
    TooShort,
    /// The checksum of the header's first 67 bytes is not the one it holds.
    Checksum,
    /// A type that is neither BASIC nor binary (the bits 1-3: 0 BASIC, 1 binary, 2 a screen, 3 ASCII).
    Type(u8),
    /// The header says more data than the file holds.
    Truncated { wanted: usize, available: usize },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::TooShort => write!(f, "no AMSDOS header (the file is shorter than 128 bytes)"),
            Error::Checksum => write!(f, "no valid AMSDOS header (wrong checksum)"),
            Error::Type(t) => write!(f, "an AMSDOS file of type &{t:02X}: neither BASIC nor binary"),
            Error::Truncated { wanted, available } => {
                write!(f, "the header says {wanted} bytes, the file holds {available}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// The header's checksum: the sum of its first 67 bytes.
fn checksum(header: &[u8]) -> u16 {
    header[..67].iter().map(|&b| u16::from(b)).sum()
}

/// Whether `bytes` start with a valid AMSDOS header (see [`parse`]).
pub fn has_header(bytes: &[u8]) -> bool {
    bytes.len() >= HEADER_SIZE && {
        let sum = checksum(bytes);
        sum != 0 && sum == u16::from_le_bytes([bytes[67], bytes[68]])
    }
}

/// The program of an AMSDOS file's `bytes`.
pub fn parse(bytes: &[u8]) -> Result<Program, Error> {
    if bytes.len() < HEADER_SIZE {
        return Err(Error::TooShort);
    }
    if !has_header(bytes) {
        return Err(Error::Checksum);
    }
    let kind_byte = bytes[18];
    let kind = match (kind_byte >> 1) & 0x07 {
        0 => Kind::Basic,
        1 => Kind::Binary,
        _ => return Err(Error::Type(kind_byte)),
    };
    let word = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    // the length is on 16 bits at 24, and on 24 bits at 64: the longer one for a file of 64 KB
    // or more (whose 16 bits are only the low ones)
    let long = word(64) | usize::from(bytes[66]) << 16;
    let length = if long != 0 { long } else { word(24) };
    let available = bytes.len() - HEADER_SIZE;
    if length > available {
        return Err(Error::Truncated { wanted: length, available });
    }
    Ok(Program {
        kind,
        protected: kind_byte & 1 != 0,
        load_address: word(21) as u16,
        execution_address: word(26) as u16,
        data: bytes[HEADER_SIZE..HEADER_SIZE + length].to_vec(),
    })
}

impl Program {
    /// A binary without its file: `data` goes at `load_address`, starts at `execution_address`.
    pub fn binary(load_address: u16, execution_address: u16, data: Vec<u8>) -> Self {
        Self {
            kind: Kind::Binary,
            protected: false,
            load_address,
            execution_address,
            data,
        }
    }

    /// Put the program in memory as `LOAD"x"` does, without starting it. A BASIC program replaces
    /// the one in memory; a binary goes at its load address (wrapping at &FFFF), under the ROMs.
    pub fn load(&self, motherboard: &mut Motherboard) -> Result<(), String> {
        match self.kind {
            Kind::Basic => bemu_basic::basic_program::load_tokenised(motherboard, &self.data).map(|_| ()),
            Kind::Binary => {
                for (offset, &byte) in self.data.iter().enumerate() {
                    motherboard.write_base_ram(self.load_address.wrapping_add(offset as u16), byte);
                }
                Ok(())
            }
        }
    }

    /// Whether the program can be loaded on `motherboard` (a BASIC program must fit its area).
    pub fn check(&self, motherboard: &Motherboard) -> Result<(), String> {
        // LOAD decrypts a protected BASIC program (and keeps it unlistable): not done here
        if self.kind == Kind::Basic && self.protected {
            return Err("a protected BASIC program is not supported".to_owned());
        }
        match self.kind {
            Kind::Basic => bemu_basic::basic_program::room_for(motherboard, self.data.len()),
            Kind::Binary => Ok(()),
        }
    }

    /// The text that starts the program once it is loaded, or `None` for a binary, which
    /// [`Self::start`] starts.
    pub fn typed_to_start(&self) -> Option<&'static str> {
        (self.kind == Kind::Basic).then_some("RUN\\(RET)")
    }

    /// Start a loaded binary the way `RUN"x"` does: `MC START PROGRAM` (&BD16) with the execution
    /// address in HL and the ROM selection in C. Nothing to start for BASIC (see
    /// [`Self::typed_to_start`]) or for a binary without execution address.
    pub fn start(&self, motherboard: &mut Motherboard) {
        if self.kind == Kind::Binary && self.execution_address != 0 {
            motherboard.set_hl(self.execution_address);
            motherboard.set_bc((motherboard.bc() & 0xff00) | u16::from(START_ROM_SELECT));
            motherboard.set_pc(MC_START_PROGRAM);
        }
    }
}

/// The firmware's `MC START PROGRAM` jumpblock entry.
pub(crate) const MC_START_PROGRAM: u16 = 0xbd16;

/// What C holds for `MC START PROGRAM` when BASIC runs a binary: &FF, both ROMs off.
pub(crate) const START_ROM_SELECT: u8 = 0xff;

#[cfg(test)]
mod tests {
    use super::*;

    /// A file: a header of type `kind_byte` for `data`, valid or not.
    pub fn file(kind_byte: u8, load: u16, exec: u16, data: &[u8]) -> Vec<u8> {
        let mut header = vec![0u8; HEADER_SIZE];
        header[1..9].copy_from_slice(b"TEST    ");
        header[9..12].copy_from_slice(b"BIN");
        header[18] = kind_byte;
        header[21..23].copy_from_slice(&load.to_le_bytes());
        header[24..26].copy_from_slice(&(data.len() as u16).to_le_bytes());
        header[26..28].copy_from_slice(&exec.to_le_bytes());
        header[64..66].copy_from_slice(&(data.len() as u16).to_le_bytes());
        let sum = checksum(&header);
        header[67..69].copy_from_slice(&sum.to_le_bytes());
        header.extend_from_slice(data);
        header
    }

    #[test]
    fn a_binary_says_where_it_goes_and_starts() {
        let program = parse(&file(2, 0x4000, 0x4010, &[1, 2, 3])).unwrap();
        assert_eq!(program.kind, Kind::Binary);
        assert!(!program.protected);
        assert_eq!((program.load_address, program.execution_address), (0x4000, 0x4010));
        assert_eq!(program.data, [1, 2, 3]);
    }

    #[test]
    fn the_type_decides_not_the_addresses() {
        // a BASIC program whose execution address differs from its load address
        let basic = parse(&file(0, 0x170, 0x1234, &[9])).unwrap();
        assert_eq!(basic.kind, Kind::Basic);
        // a binary whose execution address is its load address
        let binary = parse(&file(2, 0x8000, 0x8000, &[9])).unwrap();
        assert_eq!(binary.kind, Kind::Binary);
    }

    #[test]
    fn a_protected_file_is_marked() {
        assert!(parse(&file(1, 0x170, 0, &[9])).unwrap().protected);
        let binary = parse(&file(3, 0x8000, 0x8000, &[9])).unwrap();
        assert!(binary.protected && binary.kind == Kind::Binary);
    }

    #[test]
    fn the_data_stops_where_the_header_says() {
        // a disc pads a file to its sectors
        let mut bytes = file(2, 0x4000, 0x4000, &[1, 2, 3]);
        bytes.extend([0xe5; 100]);
        assert_eq!(parse(&bytes).unwrap().data, [1, 2, 3]);
        // and a file cut short is not loaded
        let mut bytes = file(2, 0x4000, 0x4000, &[1, 2, 3]);
        bytes.truncate(HEADER_SIZE + 2);
        assert_eq!(parse(&bytes), Err(Error::Truncated { wanted: 3, available: 2 }));
    }

    #[test]
    fn a_file_without_a_header_is_refused() {
        assert_eq!(parse(b"10 PRINT 1"), Err(Error::TooShort));
        assert_eq!(parse(&[0x20; 300]), Err(Error::Checksum));
        let mut bytes = file(2, 0, 0, &[1]);
        bytes[67] ^= 1;
        assert_eq!(parse(&bytes), Err(Error::Checksum));
        assert!(!has_header(&[0; 300]), "a zero checksum is no header");
    }

    #[test]
    fn the_other_types_are_refused() {
        // 4: a screen image, 6: ASCII
        assert_eq!(parse(&file(4, 0, 0, &[1])), Err(Error::Type(4)));
        assert_eq!(parse(&file(6, 0, 0, &[1])), Err(Error::Type(6)));
    }
}
