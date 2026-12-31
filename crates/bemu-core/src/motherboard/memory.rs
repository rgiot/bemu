//! The memory of a board as the host reads and writes it: the paging, the banks, the ROMs.

use super::*;

impl<V: VideoChips> Board<V> {
    /// Fill the extra RAM page `page` (a 128K snapshot's second 64K, ...), and the bank of a large
    /// expansion card that answers in its place.
    pub fn load_extra_ram_page(&mut self, page: usize, data: &[u8]) {
        self.host_changed();
        self.memory.load_extra_page(page, data);
        if let Some(card) = &mut self.large_ram_expansion {
            for (bank, data) in card.ram_banks_mut().skip(4 * page).take(4).zip(data.chunks(0x4000)) {
                bank[..data.len()].copy_from_slice(data);
            }
        }
    }

    /// Provides the memory configuration for a proper access
    pub fn memory_config(&self) -> MemoryConfig {
        let mut ram_config = self.pal.get_ram_configuration();
        if let Some(expansion) = &self.large_ram_expansion {
            ram_config = ram_config.with_expansion_high_bits(expansion.ram_bank_high_bits());
        }
        MemoryConfig(self.rom_config(), ram_config)
    }

    /// The ROMs' configuration (see [`Self::memory_config`]).
    pub(super) fn rom_config(&self) -> RomConfig {
        // RMR2 (CPC+): the lower ROM's cartridge page and where it is (bits 4-3 at 3: at &0000,
        // the register page at &4000)
        let (lower_rom_page, lower_rom_quarter) = match self.video.ga_plus() {
            Some(plus) => (
                plus.rmr2 & 7,
                bemu_chips::asic::lower_rom_quarter(plus.rmr2),
            ),
            None => (0, 0),
        };
        let rom_number = self.rom_selector.upper_rom_number();
        RomConfig {
            lower_rom: flag(self.video.ga_roms_paged().0),
            upper_rom: flag(self.video.ga_roms_paged().1),
            rom_number,
            lower_rom_page,
            lower_rom_quarter,
            // (the CPC+: the page its ASIC gives that ROM number; its own copy of the number
            // is the selector's, both latched from the same write)
            upper_rom_page: self
                .video
                .plus_asic()
                .map_or(1, |_| bemu_chips::asic::Asic::cartridge_page_of_rom(rom_number)),
        }
    }

    /// Changes the rom configuration of the machine
    pub fn force_rom_config(&mut self, config: RomConfig) {
        self.video.ga_load_roms_paged(
            Some(config.lower_rom.is_enabled()),
            Some(config.upper_rom.is_enabled()),
        );
        self.rom_selector.force_upper_rom_number(config.rom_number);
        // (the CPC+'s ASIC has its own copy of the number)
        if let Some(asic) = self.video.plus_asic_mut() {
            asic.load_rom_number(config.rom_number);
        }
    }

    /// The RAM the CPU can reach in all, in KB: 64K without banking, else 64K and the extra
    /// pages.
    pub fn total_ram_kb(&self) -> usize {
        if let Some(banks) = self.large_ram_expansion_bank_count() {
            return 64 + 64 * banks;
        }
        if self.ram_banking {
            64 * (1 + self.extra_ram_pages())
        } else {
            64
        }
    }

    /// The RAM in all (64K to 576K, in 64K steps): the extra pages are added or removed, the
    /// ones kept keep what they hold. The model's own RAM (64K, 128K on a 6128) is
    /// `None`.
    pub fn set_total_ram_kb(&mut self, kb: Option<usize>) -> Result<(), String> {
        // a 4M card (64 banks of 64K): its own RAM, the machine's extra page then out of reach
        if kb == Some(4160) {
            if self.large_ram_expansion_bank_count() != Some(64) {
                self.plug_large_ram_expansion(64);
            }
            self.ram_banking = true;
            return Ok(());
        }
        self.unplug_large_ram_expansion();
        let pages = match kb {
            None if self.model.has_ram_banking() => 1,
            None => 0,
            Some(kb) if kb % 64 == 0 && (64..=576).contains(&kb) => kb / 64 - 1,
            Some(kb) => return Err(format!("{kb}K: 64K to 576K in steps of 64K, or 4160K")),
        };
        self.set_extra_ram_pages(pages);
        // the 6128's own 128K banks RAM, with or without extension
        if self.model.has_ram_banking() {
            self.ram_banking = true;
        }
        Ok(())
    }

    /// The CPC+'s register page is at &4000-&7FFF now (RMR2 bits 4-3 at 3).
    pub fn register_page_mapped(&self) -> bool {
        self.in_register_page(0x4000)
    }

    /// One byte of the CPC+'s register page (`address` in &4000-&7FFF), as the CPU reads it
    /// there: `None` where no register answers (the RAM then), or on a CPC.
    pub fn read_register_page(&self, address: u16) -> Option<u8> {
        let (asic, video) = self.video.plus_parts()?;
        asic.read(video, 0x4000 | (address & 0x3fff))
    }

    /// The ROM fitted in upper ROM `slot`, if any.
    pub fn upper_rom(&self, slot: u8) -> Option<&[u8]> {
        self.memory.upper_rom(slot)
    }

    /// Fit `data` as upper ROM `slot` (`None` empties the slot: selecting it gives BASIC, as on a
    /// CPC; the machine's own BASIC is back in slot 0).
    pub fn set_upper_rom(&mut self, slot: u8, data: Option<&[u8]>) -> Result<(), String> {
        self.host_changed();
        if slot == 0 && data.is_none() {
            self.memory.fit_basic(self.model, self.keyboard_layout);
            return Ok(());
        }
        self.memory.set_upper_rom(slot, data)
    }

    /// The lower ROM of a CPC (a CPC+'s is a page of its cartridge).
    pub fn lower_rom(&self) -> Option<&[u8]> {
        self.memory.lower_rom()
    }

    /// Fit `data` as the lower ROM of a CPC, or the model's own back with `None`. Another model or
    /// another language comes with its own.
    pub fn set_lower_rom(&mut self, data: Option<&[u8]>) -> Result<(), String> {
        self.host_changed();
        self.memory.set_lower_rom(data, self.model, self.keyboard_layout)?;
        // the firmware of a country comes with its keyboard
        let fitted = data.and(self.memory.lower_rom());
        let layout = fitted.and_then(bemu_input::keyboard::KeyboardLayout::of_firmware);
        self.keyboard_layout = layout.filter(|layout| layout.fits(self.model)).unwrap_or(self.keyboard_layout);
        Ok(())
    }

    pub fn disable_lower_rom(&mut self) {
        self.video.ga_load_roms_paged(Some(false), None);
    }

    pub fn disable_upper_rom(&mut self) {
        self.video.ga_load_roms_paged(None, Some(false));
    }

    /// Change how many extra 64kb RAM pages are fitted, beyond the base
    /// 64kb every CPC has (1 = a stock 128K CPC 6128, the default; up to 7
    /// = a fully populated 512K expansion, the standard CPC6128-style RAM
    /// select's own limit). See [`Memory::set_extra_pages`]. For a real
    /// >512K expansion card (up to 4MB), use [`Self::plug_large_ram_expansion`]
    /// > instead - it calls this with the card's own bank count.
    pub fn set_extra_ram_pages(&mut self, pages: usize) {
        // A RAM expansion decodes the MMR, on any model.
        self.ram_banking = pages > 0;
        self.memory.set_extra_pages(pages);
    }

    /// All the RAM, as a snapshot stores it: the main 64K then, when RAM is banked, each extra
    /// page of the machine (not the banks of a large expansion card).
    pub fn ram_dump(&self) -> Vec<u8> {
        let mut ram = self.memory.page_dump(None);
        if self.ram_banking {
            for page in 0..self.memory.extra_pages() {
                ram.extend(self.memory.page_dump(Some(page)));
            }
        }
        ram
    }

    /// How many extra 64kb RAM pages are currently fitted.
    pub fn extra_ram_pages(&self) -> usize {
        self.memory.extra_pages()
    }

    /// Plugs a [`LargeRamExpansion`] (the standard Yarek/RAM7/CPC4MB-style
    /// >512K protocol, see `src/expansion.rs`) into the expansion port,
    /// > with `bank_count` 64kb banks fitted (up to 64 = 4MB) - the card's own
    /// > [`Page`]s, not `Memory`'s (see [`Expansion`]'s doc comment
    /// > for why). `Memory::additional_memory` (the CPC's own on-board extra
    /// > page) is left exactly as it was: real hardware wires a plugged-in
    /// > card to the same bus lines, so once one *is* plugged in,
    /// > `RamConfig::with_expansion_high_bits` always redirects every access
    /// > that would have reached it to the card instead - it becomes
    /// > unreachable, not explicitly resized away, matching the spec's own
    /// > note that a real card "replaces", not adds to, that internal page.
    pub fn plug_large_ram_expansion(&mut self, bank_count: usize) {
        self.host_changed();
        self.ram_banking = true;
        self.large_ram_expansion = Some(LargeRamExpansion::new(bank_count));
    }

    /// Removes whatever [`LargeRamExpansion`] was plugged in (a no-op if
    /// none was), reverting to the stock machine's own single extra page -
    /// automatically reachable again, since `memory_config()` stops calling
    /// `with_expansion_high_bits` at all once `large_ram_expansion` is
    /// `None`.
    pub fn unplug_large_ram_expansion(&mut self) {
        self.host_changed();
        self.large_ram_expansion = None;
    }

    /// How many 64kb banks the currently plugged-in `LargeRamExpansion`
    /// provides, if any - `None` on a stock machine.
    pub fn large_ram_expansion_bank_count(&self) -> Option<usize> {
        self.large_ram_expansion
            .as_ref()
            .map(Expansion::ram_bank_count)
    }

    /// Whatever's plugged into the expansion port, as the trait `Memory`
    /// itself needs to reach its (real, on-card) RAM/ROM - see
    /// `src/memory.rs`'s `Expansion` doc comment for why `Memory` never
    /// owns this storage. Read-only: a `&mut` version would conflict with
    /// also borrowing `self.memory` mutably in the same call, so
    /// [`Self::ram_write`] destructures `self` into its two fields instead,
    /// which the borrow checker can see are disjoint.
    pub(super) fn expansion_ram_source(&self) -> Option<&dyn Expansion> {
        self.large_ram_expansion
            .as_ref()
            .map(|e| e as &dyn Expansion)
    }

    /// Write `byte` at `addr` of the memory mapped as `config` says (the RAM of the large RAM
    /// expansion included): the one place the write paths below reach the RAM.
    pub(super) fn ram_write(&mut self, addr: u16, byte: u8, config: &MemoryConfig) {
        let Board {
            memory,
            large_ram_expansion,
            ..
        } = self;
        memory.write(
            addr,
            byte,
            config,
            large_ram_expansion
                .as_mut()
                .map(|e| e as &mut dyn Expansion),
        );
    }

    /// Write `buffer` at `addr` on, as the CPU would (the CPC+'s register page included).
    pub fn write_buffer(&mut self, mut addr: u16, buffer: &[u8]) {
        for &byte in buffer {
            self.write_byte(addr, byte);
            addr = addr.wrapping_add(1);
        }
    }

    /// The CPC+'s register page is mapped at `addr` (RMR2 bits 4-3 at 3): it hides the RAM and
    /// ROMs there, for reads and writes.
    #[inline]
    pub(super) fn in_register_page(&self, addr: u16) -> bool {
        (0x4000..0x8000).contains(&addr)
            && self.video.ga_plus().is_some_and(|plus| plus.rmr2 & 0x18 == 0x18)
    }

    /// Write one memory byte according to the memory configuration
    #[inline]
    pub fn write_byte(&mut self, addr: u16, byte: u8) {
        if self.in_register_page(addr) {
            self.video.write_register_page(addr, byte);
            return;
        }
        let config = self.memory_config();
        self.ram_write(addr, byte, &config);
    }

    /// Write `word` at `addr` (low byte first), as the CPU would.
    pub fn write_word(&mut self, addr: u16, word: u16) {
        let [low, high] = word.to_le_bytes();
        self.write_byte(addr, low);
        self.write_byte(addr.wrapping_add(1), high);
    }

    /// Read one memory byte according to the memory configuration
    #[inline]
    pub fn read_byte(&self, addr: u16) -> u8 {
        if self.in_register_page(addr) {
            if let Some((asic, video)) = self.video.plus_parts() {
                if let Some(byte) = asic.read(video, addr) {
                    return byte;
                }
            }
        }
        let memory_cfg = self.memory_config();
        self.memory
            .read(addr, &memory_cfg, self.expansion_ram_source())
    }

    /// Debug/diagnostic: one byte of a physical RAM bank, whatever the
    /// current CPU mapping, ROMs ignored.
    pub fn read_physical_ram(
        &self,
        page: bemu_chips::memory::PageNumber,
        bank: bemu_chips::memory::BankNumber,
        offset: u16,
    ) -> u8 {
        use bemu_chips::memory::{BankConfig, MemoryConfig, RamConfig};
        let config = MemoryConfig(
            MemoryConfig::default().0,
            RamConfig([BankConfig(page, bank); 4]),
        );
        self.memory
            .read(offset % 0x4000, &config, self.expansion_ram_source())
    }

    /// Where the CPU address `addr` lands under the current mapping.
    pub fn physical_address(&self, addr: u16) -> PhysicalAddress {
        let config = self.memory_config();
        let offset = addr & 0x3fff;
        if config.is_in_enabled_lower_rom(addr) {
            PhysicalAddress::LowerRom { offset }
        } else if config.is_in_enabled_upper_rom(addr) {
            PhysicalAddress::UpperRom {
                rom: config.0.rom_number,
                offset,
            }
        } else {
            PhysicalAddress::Ram {
                bank: config.bank_at(addr).physical_index(),
                offset,
            }
        }
    }

    /// How many 16K RAM banks exist: the base 64K plus the extra pages, on
    /// board or on an expansion card.
    /// Where a write to `addr` goes: always RAM, whatever ROM is read there.
    pub fn physical_address_for_write(&self, addr: u16) -> PhysicalAddress {
        PhysicalAddress::Ram {
            bank: self.memory_config().bank_at(addr).physical_index(),
            offset: addr & 0x3fff,
        }
    }

    pub fn physical_bank_count(&self) -> u16 {
        let extra_pages = match self.large_ram_expansion_bank_count() {
            Some(count) => count,
            None => self.extra_ram_pages(),
        };
        4 + 4 * extra_pages as u16
    }

    pub(super) fn physical_bank_config(&self, bank: u16) -> MemoryConfig {
        let bank_config = BankConfig::of_physical_index(bank, self.large_ram_expansion.is_some());
        MemoryConfig(MemoryConfig::default().0, RamConfig([bank_config; 4]))
    }

    /// One byte of a 16K RAM bank (see [`Self::physical_bank_count`]),
    /// whatever the CPU mapping. `None` for a bank that does not exist.
    pub fn read_bank_byte(&self, bank: u16, offset: u16) -> Option<u8> {
        (bank < self.physical_bank_count()).then(|| {
            self.memory.read(
                offset & 0x3fff,
                &self.physical_bank_config(bank),
                self.expansion_ram_source(),
            )
        })
    }

    /// Write one byte of a 16K RAM bank; `false` for a bank that does not
    /// exist.
    pub fn write_bank_byte(&mut self, bank: u16, offset: u16, byte: u8) -> bool {
        if bank >= self.physical_bank_count() {
            return false;
        }
        let config = self.physical_bank_config(bank);
        self.ram_write(offset & 0x3fff, byte, &config);
        true
    }

    /// Write one byte of the base 64K RAM, whatever is mapped for the CPU
    /// (ROM overlays, extra RAM pages) - the counterpart of
    /// [`Self::read_video_ram_byte`].
    pub fn write_base_ram(&mut self, addr: u16, byte: u8) {
        self.ram_write(addr, byte, &MemoryConfig::default());
    }

    /// Read a byte the way the video hardware sees it: always from RAM, even
    /// where a ROM is currently overlaid for the CPU (the gate array fetches
    /// screen bytes from RAM regardless of the CPU's ROM mapping), and
    /// always from the CPC's fixed base 64K (banks 0-3), regardless of
    /// whatever extra RAM page the CPU's own MMR paging currently has
    /// banked in. On real hardware the gate array's video-fetch address
    /// lines are wired only to the base RAM ICs, entirely independently of
    /// the CPU's own memory mapping - a demo using the MMR to page in an
    /// extra 64K page (e.g. to hold an off-screen layer) never makes that
    /// page visible to the CRTC/GA, only to the CPU. So this deliberately
    /// never consults `self.memory_config()` at all: the standard identity
    /// config (`MemoryConfig::default()`, ROMs off, base Bank0-3) is the
    /// video hardware's *only* view, full stop.
    #[inline]
    pub fn read_video_ram_byte(&self, addr: u16) -> u8 {
        self.memory
            .read(addr, &MemoryConfig::default(), self.expansion_ram_source())
    }

    /// Read a byte as if the lower ROM was mapped in (and no upper ROM),
    /// whatever the CPU's current mapping is - e.g. to reach the firmware
    /// character matrix at &3800 while a ROM-disabled routine is running.
    #[inline]
    pub fn read_lower_rom_byte(&self, addr: u16) -> u8 {
        self.read_byte_with_roms(addr, Flag::Enable, Flag::Disable)
    }

    pub(super) fn read_byte_with_roms(&self, addr: u16, lower_rom: Flag, upper_rom: Flag) -> u8 {
        let MemoryConfig(rom, ram) = self.memory_config();
        let config = MemoryConfig(
            RomConfig {
                lower_rom,
                upper_rom,
                ..rom
            },
            ram,
        );
        self.memory.read(addr, &config, self.expansion_ram_source())
    }

    #[inline]
    pub fn read_word(&self, addr: u16) -> u16 {
        u16::from(self.read_byte(addr)) | (u16::from(self.read_byte(addr.wrapping_add(1))) << 8)
    }
}
