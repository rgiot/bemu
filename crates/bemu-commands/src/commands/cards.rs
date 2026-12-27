//! The expansion cards, each built in one place from what the settings say of it
//! ([`DeviceFiles`]): the menus, the command line and a session started again all plug the card
//! these functions give.

#[allow(unused_imports)]
use super::DeviceFiles;

/// The M4 board: its SD card's folder, its ROM (the bundled one without), its slot, its WiFi.
#[cfg(feature = "ext-m4")]
pub fn m4(files: &DeviceFiles) -> Result<bemu_ext_m4::m4::M4Board, String> {
    let sd = files
        .m4_sd
        .clone()
        .ok_or_else(|| "no SD card folder chosen".to_owned())?;
    let board = match &files.m4_rom {
        Some(rom) => bemu_ext_m4::m4::M4Board::new(&bemu_base::roms::load_rom(rom)?, sd),
        None => bemu_ext_m4::m4::M4Board::with_bundled_rom(sd),
    }?
    .in_slot(files.m4_slot);
    #[cfg(all(feature = "ext-m4-wifi", not(target_arch = "wasm32")))]
    let board = board.with_wifi(files.m4_wifi);
    Ok(board)
}

/// The Albireo: with its USB key (a folder or a FAT image) or none, its mouse plugged or not.
#[cfg(feature = "ext-albireo")]
pub fn albireo(files: &DeviceFiles, mouse: bool) -> Result<bemu_ext_albireo::ch376::Albireo, String> {
    use bemu_ext_albireo::ch376::Albireo;
    let mut board = match &files.albireo {
        Some(key) => Albireo::open(key)?,
        None => Albireo::new(None),
    };
    board.plug_mouse(mouse);
    Ok(board)
}

/// A card with a stop button (the Multiface II, the Mirage Imager): with the ROM chosen, else the
/// one bemu comes with.
#[cfg(feature = "ext-multiface")]
pub fn stop_card<T: bemu_ext_multiface::StopCard>(
    rom: &Option<(String, std::sync::Arc<[u8]>)>,
) -> Result<T, String> {
    match rom {
        Some((_, rom)) => T::new(rom),
        None => Ok(T::with_bundled_rom()),
    }
}

/// Hackit, its switch off: bemu comes with no ROM of it.
#[cfg(feature = "ext-multiface")]
pub fn hackit(files: &DeviceFiles) -> Result<bemu_ext_multiface::hackit::Hackit, String> {
    let (_, rom) = files.hackit.as_ref().ok_or_else(|| "no ROM chosen".to_owned())?;
    bemu_ext_multiface::hackit::Hackit::new(rom)
}

/// The Play2CPC: with the cartridge of its file, or none.
#[cfg(feature = "ext-play2cpc")]
pub fn play2cpc(files: &DeviceFiles) -> Result<bemu_core::sound_cards::Play2Cpc, String> {
    use bemu_core::sound_cards::Play2Cpc;
    match &files.play2cpc {
        Some(cartridge) => Play2Cpc::open(cartridge),
        None => Ok(Play2Cpc::default()),
    }
}

/// The Nova: its NVRAM kept in its file, or lost without one.
#[cfg(feature = "ext-nova")]
pub fn nova(files: &DeviceFiles) -> Result<bemu_ext_nova::nova::Nova, String> {
    bemu_ext_nova::nova::Nova::new(files.nova.clone())
}

/// The X-MEM's switches, as the settings have them.
#[cfg(feature = "ext-xmem")]
pub fn xmem_switches(files: &DeviceFiles) -> bemu_ext_xmem::xmem::Switches {
    bemu_ext_xmem::xmem::Switches { boot: files.xmem_boot, writable: files.xmem_free, readable: !files.xmem_hidden }
}

/// The X-MEM: its flash in its file, its switches. (The 512K of RAM it brings are the machine's
/// to fit.)
#[cfg(feature = "ext-xmem")]
pub fn xmem(files: &DeviceFiles) -> Result<bemu_ext_xmem::xmem::XMem, String> {
    let file = files.xmem.clone().ok_or_else(|| "no file chosen for its flash".to_owned())?;
    bemu_ext_xmem::xmem::XMem::new(Some(file), xmem_switches(files))
}

/// The X-MASS: its disc, a file.
#[cfg(feature = "ext-xmem")]
pub fn xmass(files: &DeviceFiles) -> Result<bemu_ext_xmem::xmass::XMass, String> {
    let file = files.xmass.as_ref().ok_or_else(|| "no file chosen for its disc".to_owned())?;
    bemu_ext_xmem::xmass::XMass::open(file)
}

/// The Dandanator with its romset: on its file when the CPC writes it back (where there are
/// files, `on_file`), else a copy in memory.
#[cfg(feature = "ext-dandanator")]
pub fn dandanator(files: &DeviceFiles, on_file: bool) -> Result<bemu_ext_dandanator::dandanator::Dandanator, String> {
    use bemu_ext_dandanator::dandanator::Dandanator;
    let (name, romset) = files.dandanator.as_ref().ok_or_else(|| "no romset chosen".to_owned())?;
    if files.dandanator_writable && on_file {
        Dandanator::open(std::path::PathBuf::from(name), true)
    } else {
        Ok(Dandanator::new(romset))
    }
}

/// Willy's OPL3LPT, at the base of its jumpers.
#[cfg(feature = "ext-willy")]
pub fn opl3(files: &DeviceFiles) -> bemu_ext_willy::willy::Opl3Lpt {
    bemu_ext_willy::willy::Opl3Lpt::new(files.opl3_base)
}

/// Willy's S2P, at the base of its jumpers, with its SoundFont.
#[cfg(feature = "ext-willy")]
pub fn s2p(files: &DeviceFiles) -> Result<bemu_ext_willy::willy::S2p, String> {
    let (_, soundfont) = files.s2p_soundfont.as_ref().ok_or_else(|| "no SoundFont chosen".to_owned())?;
    bemu_ext_willy::willy::S2p::new(files.s2p_base, soundfont)
}

#[cfg(feature = "ext-booster")]
/// The CPC Booster of `model`: its serial link, its EEPROM and program memory files, what its ADC
/// samples.
pub fn booster(
    files: &DeviceFiles,
    model: bemu_ext_booster::booster::Model,
) -> Result<bemu_ext_booster::booster::Booster, String> {
    let mut booster = bemu_ext_booster::booster::Booster::new(model);
    if let Some(uart) = &files.booster_uart {
        booster = booster.with_link(match uart.split_once(':') {
            None if uart == "loopback" => Box::<bemu_ext_booster::booster::Loopback>::default(),
            #[cfg(not(target_arch = "wasm32"))]
            Some(("listen", address)) => {
                Box::new(bemu_ext_booster::booster::TcpLink::listen(address).map_err(|e| e.to_string())?)
            }
            #[cfg(not(target_arch = "wasm32"))]
            Some(("connect", address)) => {
                Box::new(bemu_ext_booster::booster::TcpLink::connect(address).map_err(|e| e.to_string())?)
            }
            _ => {
                return Err(format!(
                    "{uart}: loopback, listen:ADDRESS or connect:ADDRESS"
                ))
            }
        });
    }
    if let Some(file) = &files.booster_eeprom {
        booster = booster.with_eeprom_file(file.clone())?;
    }
    if let Some(file) = &files.booster_flash {
        booster = booster.with_flash_file(file.clone())?;
    }
    if let Some(file) = &files.booster_adc {
        booster = booster.with_adc(bemu_ext_booster::booster::AdcSource::open(file)?);
    }
    Ok(booster)
}
