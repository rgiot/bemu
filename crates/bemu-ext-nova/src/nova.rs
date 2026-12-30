//! The Nova (PulkoTronics): 32K of non-volatile RAM and a real-time clock, on the expansion
//! port, as its documentation describes it.
//!
//! An OUT to &FE82 maps the NVRAM: the high 4 bits give where (a multiple of &2000), the low 4
//! bits which 8K page (8-&B; anything else unmaps it). Mapped, it masks the RAM or ROM there
//! (RAMDIS or ROMDIS) for the reads, and takes the writes. The last 8 bytes of the fourth page
//! are the clock (an M48T35's): &1FF8 the control (bit 6: read, the registers frozen; bit 7:
//! write, the clock set when it is cleared), then the seconds, minutes, hours, day of the week,
//! day, month and year, in BCD.
//!
//! The NVRAM is kept in a file of the host (when given one); the clock runs on the host's
//! local time, with the offset the CPC set.

use std::any::Any;
use std::path::PathBuf;

use bemu_base::shortcut::Shortcuts;
use bemu_chips::expansion_port::{ExpansionDevice, ExpansionPin, ExpansionPort, Rested};

const PAGE: usize = 0x2000;
const SIZE: usize = 4 * PAGE;
/// The clock's registers, at the end of the fourth page.
const CLOCK: usize = SIZE - 8;

/// The clock: its registers as last set (write mode) or read (read mode), and how far from the
/// host's time it was set.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Clock {
    control: u8,
    registers: [u8; 7],
    offset_seconds: i64,
    /// The host's time when the card was plugged, and the machine's ticks since: the clock runs
    /// on the machine's time, so that a replay (the rewind) reads the same time again.
    started_seconds: i64,
    ticks: u64,
}

/// The machine's ticks in a second (16 MHz).
const TICKS_PER_SECOND: u64 = 16_000_000;

impl Clock {
    /// The time on the machine's clock, in seconds since 1970, before the time the CPC set.
    fn seconds(&self) -> i64 {
        self.started_seconds + (self.ticks / TICKS_PER_SECOND) as i64
    }
}

pub struct Nova {
    ram: Vec<u8>,
    /// The last byte written to &FE82.
    mapping: u8,
    clock: Clock,
    /// Where the NVRAM is kept.
    file: Option<PathBuf>,
    dirty: bool,
}

impl Nova {
    /// The card, its NVRAM read from `file` (created when missing), or blank without one.
    pub fn new(file: Option<PathBuf>) -> Result<Self, String> {
        let mut ram = vec![0u8; SIZE];
        if let Some(path) = &file {
            match std::fs::read(path) {
                // (another file is not one: it would be written over)
                Ok(data) if !data.is_empty() && data.len() != SIZE => {
                    return Err(format!(
                        "{}: {} bytes, the Nova's NVRAM is a file of {SIZE}, or a new one",
                        path.display(),
                        data.len()
                    ));
                }
                Ok(data) if data.is_empty() => {}
                Ok(data) => ram.copy_from_slice(&data),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
        Ok(Self {
            ram,
            mapping: 0,
            clock: Clock {
                started_seconds: host_seconds() + bemu_base::calendar::local_offset_seconds(),
                ..Clock::default()
            },
            file,
            dirty: false,
        })
    }

    /// The NVRAM, the clock's registers as they read now.
    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    /// Write the NVRAM to its file.
    pub fn save(&mut self) -> std::io::Result<()> {
        if let (Some(path), true) = (&self.file, self.dirty) {
            bemu_base::file::write_whole(path, &self.ram)?;
            self.dirty = false;
        }
        Ok(())
    }

    /// The NVRAM offset of a CPU address, when mapped there.
    fn mapped(&self, address: u16) -> Option<usize> {
        let page = self.mapping & 0x0f;
        if !(8..=0xb).contains(&page) || address & 0xe000 != u16::from(self.mapping & 0xe0) << 8 {
            return None;
        }
        Some(usize::from(page - 8) * PAGE + usize::from(address & 0x1fff))
    }

    fn read(&self, offset: usize) -> u8 {
        if offset < CLOCK {
            return self.ram[offset];
        }
        if offset == CLOCK {
            return self.clock.control;
        }
        let registers = if self.clock.control & 0xc0 != 0 {
            self.clock.registers
        } else {
            self.now()
        };
        registers[offset - CLOCK - 1]
    }

    fn write(&mut self, offset: usize, value: u8) {
        if offset < CLOCK {
            self.ram[offset] = value;
            self.dirty = true;
            return;
        }
        if offset > CLOCK {
            if self.clock.control & 0x80 != 0 {
                self.clock.registers[offset - CLOCK - 1] = value;
            }
            return;
        }
        let previous = self.clock.control;
        if value & 0xc0 != 0 && previous & 0xc0 == 0 {
            // read or write mode: the registers stop following the time
            self.clock.registers = self.now();
        }
        if previous & 0x80 != 0 && value & 0x80 == 0 {
            // the time written is set
            if let Some(set) = seconds_of(&self.clock.registers) {
                self.clock.offset_seconds = set - self.clock.seconds();
            }
        }
        self.clock.control = value;
    }

    /// The registers for the time now: seconds, minutes, hours, day of the week (1-7, Monday
    /// 1), day, month, year (00-99), in BCD.
    fn now(&self) -> [u8; 7] {
        let seconds = self.clock.seconds() + self.clock.offset_seconds;
        let (days, time) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
        let (year, month, day) = bemu_base::calendar::civil_from_days(days);
        // 1970-01-01 was a Thursday
        let weekday = (days + 3).rem_euclid(7) + 1;
        [
            bcd((time % 60) as u8),
            bcd((time / 60 % 60) as u8),
            bcd((time / 3600) as u8),
            bcd(weekday as u8),
            bcd(day as u8),
            bcd(month as u8),
            bcd(year.rem_euclid(100) as u8),
        ]
    }
}

impl Drop for Nova {
    fn drop(&mut self) {
        if let Err(e) = self.save() {
            eprintln!("Nova NVRAM: {e}");
        }
    }
}

/// Its mapping and its clock (its RAM follows them, see
/// [`DeviceState::memory`](bemu_chips::expansion_port::DeviceState::memory)).
#[derive(serde::Serialize, serde::Deserialize)]
struct NovaState {
    mapping: u8,
    clock: Clock,
}

impl Nova {
    fn registers(&self) -> NovaState {
        NovaState {
            mapping: self.mapping,
            clock: self.clock.clone(),
        }
    }
}

impl bemu_chips::expansion_port::DeviceState for Nova {
    fn state_code(&self) -> [u8; 4] {
        *b"NOVA"
    }

    fn save_state(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_with_memory(&self.registers(), &self.ram)
    }

    fn restore_state(&mut self, state: &[u8]) -> Result<(), String> {
        let (NovaState { mapping, clock }, ram) =
            bemu_chips::expansion_port::decode_with_memory(state, SIZE)?;
        if ram != self.ram.as_slice() {
            self.ram.copy_from_slice(ram);
            self.dirty = true;
        }
        self.mapping = mapping;
        self.clock = clock;
        Ok(())
    }

    fn restore_snapshot(&mut self, state: &[u8]) -> Result<(), String> {
        if self.file.is_none() {
            return self.restore_state(state);
        }
        let (NovaState { mapping, clock }, _) = bemu_chips::expansion_port::decode_with_memory(state, SIZE)?;
        self.mapping = mapping;
        self.clock = clock;
        Ok(())
    }

    fn memory(&self) -> Option<&[u8]> {
        Some(&self.ram)
    }

    fn memory_mut(&mut self) -> Option<&mut [u8]> {
        // written back: its file follows
        self.dirty = true;
        Some(&mut self.ram)
    }

    fn save_registers(&self) -> Vec<u8> {
        bemu_chips::expansion_port::encode_state(&self.registers())
    }

    fn restore_registers(&mut self, state: &[u8]) -> Result<(), String> {
        let NovaState { mapping, clock } = bemu_chips::expansion_port::decode_state(state)?;
        self.mapping = mapping;
        self.clock = clock;
        Ok(())
    }
}

impl ExpansionDevice for Nova {
    fn name(&self) -> &'static str {
        "Nova"
    }

    bemu_chips::device_state_hooks!();

    /// With none of its pages in the memory, it only looks for the output that maps one.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rests(&self, _permit: Shortcuts, _upper_rom: bool) -> bool {
        !(8..=0xb).contains(&(self.mapping & 0x0f))
    }

    /// Its clock.
    ///
    /// SHORTCUT: only at the precision of a NOP, never on the ticks.
    fn shortcut_rested(&mut self, _permit: Shortcuts, time: Rested) {
        self.clock.ticks += u64::from(time.ticks);
    }

    fn tick(&mut self, port: &mut ExpansionPort) {
        self.clock.ticks += 1;
        if let Some((address, value)) = port.io_write_started() {
            if address == 0xfe82 {
                self.mapping = value;
            }
        }
        // the CPC's RAM keeps what it had under the page: SymbOS knows the card by that
        if port.memory_write().and_then(|address| self.mapped(address)).is_some() {
            port.assert(ExpansionPin::RAMDIS);
        }
        if let Some((address, value)) = port.memory_write_started() {
            if let Some(offset) = self.mapped(address) {
                self.write(offset, value);
            }
        }
        if let Some(offset) = port.memory_read().and_then(|address| self.mapped(address)) {
            port.replace_memory(self.read(offset));
        }
    }

    fn reset(&mut self) {
        self.mapping = 0;
        let _ = self.save();
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

fn host_seconds() -> i64 {
    // a page's clock: std's panics in a browser
    #[cfg(not(target_arch = "wasm32"))]
    use std::time::{SystemTime, UNIX_EPOCH};
    #[cfg(target_arch = "wasm32")]
    use web_time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn bcd(value: u8) -> u8 {
    ((value / 10) << 4) | (value % 10)
}

fn from_bcd(value: u8) -> i64 {
    i64::from(value >> 4) * 10 + i64::from(value & 0x0f)
}

/// The time the registers hold, in seconds since 1970 (the years 2000-2099).
fn seconds_of(registers: &[u8; 7]) -> Option<i64> {
    let second = from_bcd(registers[0] & 0x7f);
    let minute = from_bcd(registers[1] & 0x7f);
    let hour = from_bcd(registers[2] & 0x3f);
    let day = from_bcd(registers[4] & 0x3f);
    let month = from_bcd(registers[5] & 0x1f);
    let year = 2000 + from_bcd(registers[6]);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // days from the civil date (Howard Hinnant's algorithm)
    let (y, m) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod test {
    use super::*;

    /// Another file given as the NVRAM is refused, and left as it was.
    #[test]
    fn a_file_that_is_not_an_nvram_is_not_written_over() {
        let path = std::env::temp_dir().join(format!("bemu_nova_{}.bin", std::process::id()));
        std::fs::write(&path, b"a ROM, a disc...").unwrap();
        assert!(Nova::new(Some(path.clone())).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"a ROM, a disc...");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn pages_map_where_asked() {
        let mut nova = Nova::new(None).unwrap();
        assert_eq!(nova.mapped(0x6000), None);
        nova.mapping = 0x69;
        assert_eq!(nova.mapped(0x6000), Some(PAGE));
        assert_eq!(nova.mapped(0x7fff), Some(2 * PAGE - 1));
        assert_eq!(nova.mapped(0x8000), None);
        nova.mapping = 0x60;
        assert_eq!(nova.mapped(0x6000), None, "unmapped");
    }

    #[test]
    fn the_clock_reads_and_is_set() {
        let mut nova = Nova::new(None).unwrap();
        // read mode: frozen registers, a plausible date
        nova.write(CLOCK, 0x40);
        let month = from_bcd(nova.read(CLOCK + 6));
        assert!((1..=12).contains(&month));
        nova.write(CLOCK, 0x00);
        // set 2021-02-03 04:05:06
        nova.write(CLOCK, 0x80);
        for (register, value) in [
            (1, 0x06),
            (2, 0x05),
            (3, 0x04),
            (5, 0x03),
            (6, 0x02),
            (7, 0x21),
        ] {
            nova.write(CLOCK + register, value);
        }
        nova.write(CLOCK, 0x00);
        nova.write(CLOCK, 0x40);
        assert_eq!(nova.read(CLOCK + 7), 0x21);
        assert_eq!(nova.read(CLOCK + 6), 0x02);
        assert_eq!(nova.read(CLOCK + 5), 0x03);
        assert_eq!(nova.read(CLOCK + 3), 0x04);
        // 2021-02-03 was a Wednesday
        assert_eq!(nova.read(CLOCK + 4), 3);
    }

    #[test]
    fn the_nvram_is_kept() {
        let path = std::env::temp_dir().join(format!("bemu-nova-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let mut nova = Nova::new(Some(path.clone())).unwrap();
            nova.write(10, 0x42);
        }
        let nova = Nova::new(Some(path.clone())).unwrap();
        assert_eq!(nova.read(10), 0x42);
        let _ = std::fs::remove_file(&path);
    }
}
