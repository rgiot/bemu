//! The CH376 behind its serial link (TXD and RXD), as a card with a UART talks to it: the ULIfAC.
//!
//! What its datasheet says of that interface: a command comes after the two bytes &57 and &AB,
//! then its parameters; the chip sends back what the command gives, and the status of an
//! interrupt by itself when it raises one, where the parallel interface waits for GET_STATUS.
//! The speed of the link is not kept: the bytes come and go whatever it is.

use bemu_media::volume::Volume;

use crate::ch376::Ch376;

const SYNC: [u8; 2] = [0x57, 0xab];

/// Where the link is in what it receives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Awaits {
    /// &57.
    #[default]
    Sync,
    /// &AB.
    SecondSync,
    Command,
}

/// A CH376 and its serial link.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct SerialCh376 {
    pub chip: Ch376,
    awaits: Awaits,
}

impl SerialCh376 {
    /// The chip with `volume` as its USB key (none: no key plugged).
    pub fn new(volume: Option<Box<dyn Volume>>) -> Self {
        Self { chip: Ch376::new(volume), awaits: Awaits::Sync }
    }

    /// A byte sent to the chip, and what the chip sends back at once. A byte that is neither of
    /// a command under way nor the start of one is lost.
    pub fn send(&mut self, byte: u8) -> Vec<u8> {
        // (no name has the two bytes of the sync: the ULIfAC's |DEL leaves one half sent, and its next
        // command starts with them; the data of a file may have them)
        if byte == SYNC[1] && self.chip.name_ends_with(SYNC[0]) {
            self.chip.abandon_command();
            self.awaits = Awaits::Command;
            return Vec::new();
        }
        if self.chip.expects_data() {
            self.chip.write_data(byte);
            return self.chip.take_answer();
        }
        self.awaits = match (self.awaits, byte) {
            (Awaits::Command, command) => {
                self.chip.write_command(command);
                Awaits::Sync
            }
            (Awaits::SecondSync, second) if second == SYNC[1] => Awaits::Command,
            (_, first) if first == SYNC[0] => Awaits::SecondSync,
            _ => Awaits::Sync,
        };
        self.chip.take_answer()
    }

    /// The state of `saved` in place of this one's; the key stays.
    pub fn restore_from(&mut self, saved: SerialCh376) {
        self.chip.restore_from(saved.chip);
        self.awaits = saved.awaits;
    }

    /// The link forgets a command half received (the card's reset).
    pub fn resync(&mut self) {
        self.awaits = Awaits::Sync;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_media::volume;

    fn sent(link: &mut SerialCh376, bytes: &[u8]) -> Vec<u8> {
        bytes.iter().flat_map(|&byte| link.send(byte)).collect()
    }

    /// A folder with one file, as a key.
    fn key(name: &str, content: &[u8]) -> (std::path::PathBuf, SerialCh376) {
        let folder = std::env::temp_dir().join(format!("bemu-ch376-serial-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(name), content).unwrap();
        let mut link = SerialCh376::new(Some(volume::open(&folder, volume::FolderWrites::Refused).unwrap()));
        link.chip.whole_chunks(true);
        (folder, link)
    }

    #[test]
    fn a_command_comes_after_its_two_bytes_and_the_status_comes_by_itself() {
        let (folder, mut link) = key("HELLO.TXT", &[7; 200]);
        assert_eq!(sent(&mut link, &[0x01]), [0u8; 0], "no sync: lost");
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x01]), [0x43], "its version");
        // the mode of a USB host: the answer, then the key found
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x15, 0x06]), [0x51, 0x15]);
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x31]), [0x14]);
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x02, 0x03, 0xfa]), [0x51], "its speed");
        assert_eq!(sent(&mut link, b"\x57\xab\x2f/HELLO.TXT\0"), [0u8; 0]);
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x32]), [0x14]);
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x0c, 0x68]), [200, 0, 0, 0]);
        // 128 bytes asked: given whole
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x3a, 0x80, 0x00]), [0x1d]);
        let data = sent(&mut link, &[0x57, 0xab, 0x27]);
        assert_eq!((data.len(), data[0], data[128]), (129, 128, 7));
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x3b]), [0x14], "the request is served");
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x3a, 0x80, 0x00]), [0x1d]);
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x27]).len(), 73, "the 72 left");
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x3a, 0x80, 0x00]), [0x14], "the end");
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x27]), [0]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_name_half_sent_is_forgotten_by_the_next_command() {
        let (folder, mut link) = key("A.TXT", b"a");
        sent(&mut link, &[0x57, 0xab, 0x15, 0x06, 0x57, 0xab, 0x31]);
        sent(&mut link, b"\x57\xab\x2f/NO");
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x36, 0x00]), [0x14], "the next command is heard");
        sent(&mut link, b"\x57\xab\x2f/A.TXT\0");
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x32]), [0x14]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_bytes_of_a_file_written_may_be_those_of_the_sync() {
        let (folder, mut link) = key("OLD.BIN", b"");
        sent(&mut link, &[0x57, 0xab, 0x15, 0x06, 0x57, 0xab, 0x31]);
        sent(&mut link, b"\x57\xab\x2f/NEW.BIN\0");
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x34]), [0x14]);
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x3c, 0x04, 0x00]), [0x1e]);
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x2d]), [4]);
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x2f, 0x00]), [0u8; 0], "data, not a name");
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x3d]), [0x14]);
        assert_eq!(sent(&mut link, &[0x57, 0xab, 0x36, 0x01]), [0x14]);
        assert_eq!(std::fs::read(folder.join("NEW.BIN")).unwrap(), [0x57, 0xab, 0x2f, 0x00]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
