//! Which addresses the CPU used during a run, a bit an address: what lets a search of the past
//! (a run back to a breakpoint) leave out the stretches where a breakpoint could not stop.

use super::BusAccessKind;

/// Bits of an address space of 64K.
const WORDS: usize = 0x10000 / 64;

/// One bit an address, of a 64K space.
#[derive(Clone, PartialEq, Eq)]
pub struct AddressMap(Box<[u64; WORDS]>);

impl Default for AddressMap {
    fn default() -> Self {
        Self(Box::new([0; WORDS]))
    }
}

impl std::fmt::Debug for AddressMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AddressMap({} set)", self.count())
    }
}

impl AddressMap {
    #[inline]
    pub fn set(&mut self, address: u16) {
        self.0[usize::from(address >> 6)] |= 1 << (address & 63);
    }

    pub fn get(&self, address: u16) -> bool {
        self.0[usize::from(address >> 6)] & (1 << (address & 63)) != 0
    }

    /// How many addresses are set.
    pub fn count(&self) -> usize {
        self.0.iter().map(|word| word.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|&word| word == 0)
    }

    /// Set the addresses `other` has set: whether one was not set.
    pub fn union(&mut self, other: &AddressMap) -> bool {
        let mut grew = 0;
        for (word, other) in self.0.iter_mut().zip(other.0.iter()) {
            grew |= other & !*word;
            *word |= other;
        }
        grew != 0
    }

    /// Whether an address is set in both.
    pub fn meets(&self, other: &AddressMap) -> bool {
        self.0.iter().zip(other.0.iter()).any(|(a, b)| a & b != 0)
    }

    pub fn clear(&mut self) {
        self.0.fill(0);
    }

    /// Its bytes (little endian words).
    fn write(&self, out: &mut Vec<u8>) {
        for word in self.0.iter() {
            out.extend_from_slice(&word.to_le_bytes());
        }
    }

    fn read(bytes: &[u8]) -> Self {
        let mut map = Self::default();
        for (word, bytes) in map.0.iter_mut().zip(bytes.as_chunks::<8>().0) {
            *word = u64::from_le_bytes(*bytes);
        }
        map
    }
}

/// The addresses the CPU executed (an instruction's first byte), read and wrote (data, not the
/// opcode fetches: as [`super::BusAccess`]), and the I/O ports it read and wrote.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct AccessMaps {
    pub executed: AddressMap,
    pub read: AddressMap,
    pub written: AddressMap,
    pub io_read: AddressMap,
    pub io_written: AddressMap,
}

/// The bytes of [`AccessMaps::to_bytes`].
pub const ACCESS_MAPS_BYTES: usize = 5 * WORDS * 8;

impl AccessMaps {
    fn maps(&self) -> [&AddressMap; 5] {
        [&self.executed, &self.read, &self.written, &self.io_read, &self.io_written]
    }

    fn maps_mut(&mut self) -> [&mut AddressMap; 5] {
        [
            &mut self.executed,
            &mut self.read,
            &mut self.written,
            &mut self.io_read,
            &mut self.io_written,
        ]
    }

    #[inline]
    pub fn access(&mut self, kind: BusAccessKind, address: u16) {
        match kind {
            BusAccessKind::MemoryRead => self.read.set(address),
            BusAccessKind::MemoryWrite => self.written.set(address),
            BusAccessKind::IoRead => self.io_read.set(address),
            BusAccessKind::IoWrite => self.io_written.set(address),
        }
    }

    /// Set the addresses `other` has set: whether one was not set.
    pub fn union(&mut self, other: &AccessMaps) -> bool {
        let mut grew = false;
        for (mine, other) in self.maps_mut().into_iter().zip(other.maps()) {
            grew |= mine.union(other);
        }
        grew
    }

    /// Whether an address set in `wanted` is set here, map by map.
    pub fn meets(&self, wanted: &AccessMaps) -> bool {
        self.maps().into_iter().zip(wanted.maps()).any(|(mine, wanted)| mine.meets(wanted))
    }

    pub fn is_empty(&self) -> bool {
        self.maps().into_iter().all(AddressMap::is_empty)
    }

    pub fn clear(&mut self) {
        for map in self.maps_mut() {
            map.clear();
        }
    }

    /// Its bytes, [`ACCESS_MAPS_BYTES`] of them.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(ACCESS_MAPS_BYTES);
        for map in self.maps() {
            map.write(&mut out);
        }
        out
    }

    /// The maps of [`Self::to_bytes`] (`None`: not as many bytes).
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != ACCESS_MAPS_BYTES {
            return None;
        }
        let mut maps = Self::default();
        for (map, bytes) in maps.maps_mut().into_iter().zip(bytes.chunks(WORDS * 8)) {
            *map = AddressMap::read(bytes);
        }
        Some(maps)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn maps_come_back_from_their_bytes_and_meet() {
        let mut maps = AccessMaps::default();
        maps.executed.set(0x8000);
        maps.access(BusAccessKind::MemoryWrite, 0xc123);
        maps.access(BusAccessKind::IoWrite, 0x7f00);
        let back = AccessMaps::from_bytes(&maps.to_bytes()).unwrap();
        assert_eq!(back, maps);
        let mut wanted = AccessMaps::default();
        wanted.read.set(0xc123);
        assert!(!maps.meets(&wanted), "a read is not a write");
        wanted.written.set(0xc123);
        assert!(maps.meets(&wanted));
        assert_eq!(maps.executed.count(), 1);
    }
}
