//! The expansion cards, each built in one place from what the settings say of it
//! ([`DeviceFiles`]): the menus, the command line and a session started again all plug the card
//! these functions give.

use super::Id;
use super::DeviceFiles;
use bemu_core::motherboard::Motherboard;
use serde_json::{json, Value};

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

/// Vortex's RAM card as the settings have it: its RAM, and the ROM chosen, else the BOS of `model`
/// bemu comes with.
#[cfg(feature = "ext-vortex")]
pub fn vortex(
    files: &DeviceFiles,
    model: bemu_base::model::CpcModel,
) -> Result<bemu_ext_vortex::vortex::VortexRam, String> {
    use bemu_ext_vortex::vortex::{Bos, Size, VortexRam};
    let size = Size::of_kb(files.vortex_kb)
        .ok_or_else(|| format!("no Vortex RAM card of {}K: 64, 128, 256, 320 or 512", files.vortex_kb))?;
    match &files.vortex_rom {
        Some((_, rom)) => VortexRam::new(size, Some(rom)),
        // (BOS 1.0 was written for the 464's firmware)
        None if files.vortex_first_bos && model != bemu_base::model::CpcModel::Cpc464 => {
            Err(format!("BOS 1.0 is for the CPC 464, not the {}: BOS 2.1", model.name()))
        }
        None if files.vortex_first_bos => Ok(VortexRam::with_bundled_rom(size, Bos::V10)),
        None => Ok(VortexRam::with_bundled_rom(size, Bos::of(model))),
    }
}

/// Vortex's RAM card fitted in the machine (in place of the one there), which starts again: BOS
/// counts the card's RAM when the CPC starts. Refused by a machine it does not fit, and beside a
/// memory expansion banked as a 6128's: that one answers the bytes the card keeps of the Gate
/// Array's.
#[cfg(feature = "ext-vortex")]
pub fn fit_vortex(mb: &mut Motherboard, files: &DeviceFiles) -> Result<String, String> {
    use bemu_ext_vortex::vortex::VortexRam;
    let card = vortex(files, mb.model())?;
    bemu_chips::expansion_port::ExpansionDevice::fits(&card, mb.model(), mb.crtc_type())?;
    if mb.total_ram_kb() > 64 {
        return Err(format!(
            "the Vortex RAM card does not go with a memory expansion ({}K): Machine > Memory expansion > None first",
            mb.total_ram_kb()
        ));
    }
    let said = format!(
        "the Vortex SP {} is fitted, with {}",
        card.size().kb(),
        match &files.vortex_rom {
            Some((name, _)) => name.as_str(),
            None if files.vortex_first_bos => "BOS 1.0",
            None => "BOS 2.1",
        }
    );
    mb.unplug_expansion::<VortexRam>();
    mb.try_plug_expansion(Box::new(card))?;
    mb.restart();
    Ok(said)
}

/// The USB key of the ULIfAC: a folder of the host or a FAT image.
#[cfg(feature = "ext-ulifac")]
pub fn ulifac_key(path: &std::path::Path) -> Result<Box<dyn bemu_media::volume::Volume>, String> {
    use bemu_media::volume;
    volume::open(path, volume::FolderWrites::Refused)
}

/// What is at the other end of the ULIfAC's serial port, as the command line and the menus say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UlifacSerial {
    /// `pc=FOLDER`: its author's utility on a PC, in a folder.
    Pc(std::path::PathBuf),
    /// `wifi`: the ESP8266 module.
    Wifi,
    /// `listen:ADDRESS`, `connect:ADDRESS`: a TCP null modem.
    Listen(String),
    Connect(String),
}

impl std::str::FromStr for UlifacSerial {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        Ok(match (text, text.split_once('='), text.split_once(':')) {
            ("wifi", ..) => Self::Wifi,
            (_, Some(("pc", folder)), _) if !folder.is_empty() => Self::Pc(folder.into()),
            (.., Some(("listen", address))) if !address.is_empty() => Self::Listen(address.to_owned()),
            (.., Some(("connect", address))) if !address.is_empty() => Self::Connect(address.to_owned()),
            _ => return Err(format!("{text}: pc=FOLDER, wifi, listen:ADDRESS or connect:ADDRESS")),
        })
    }
}

/// The other end of the ULIfAC's serial port, connected.
#[cfg(feature = "ext-ulifac")]
fn ulifac_far_end(serial: Option<&str>) -> Result<bemu_ext_ulifac::ulifac::FarEnd, String> {
    use bemu_ext_ulifac::ulifac::FarEnd;
    let Some(serial) = serial else {
        return Ok(FarEnd::Nothing);
    };
    match serial.parse()? {
        UlifacSerial::Pc(folder) if !folder.is_dir() => Err(format!("{}: not a folder", folder.display())),
        UlifacSerial::Pc(folder) => Ok(FarEnd::Pc(bemu_ext_ulifac::pc::Pc::new(ulifac_key(&folder)?))),
        #[cfg(target_arch = "wasm32")]
        _ => Err("a page has no network for the ULIfAC".to_owned()),
        #[cfg(not(target_arch = "wasm32"))]
        UlifacSerial::Wifi => Ok(FarEnd::Wifi(Box::default())),
        #[cfg(not(target_arch = "wasm32"))]
        UlifacSerial::Listen(address) => {
            let link = bemu_base::serial_link::TcpLink::listen(&address).map_err(|e| format!("{address}: {e}"))?;
            Ok(FarEnd::Socket(Box::new(link)))
        }
        #[cfg(not(target_arch = "wasm32"))]
        UlifacSerial::Connect(address) => {
            let link = bemu_base::serial_link::TcpLink::connect(&address).map_err(|e| format!("{address}: {e}"))?;
            Ok(FarEnd::Socket(Box::new(link)))
        }
    }
}

/// `serial` ([`UlifacSerial`]) at the other end of the serial port of the ULIfAC plugged, in place
/// of what is there: nothing, when it cannot be.
#[cfg(feature = "ext-ulifac")]
pub fn connect_ulifac(mb: &mut Motherboard, serial: Option<&str>) -> Result<(), String> {
    use bemu_ext_ulifac::ulifac::{FarEnd, Ulifac};
    // (a disc image of the PC's folder goes with it)
    if mb.expansion_port().and_then(|port| port.device::<Ulifac>()).is_some_and(Ulifac::image_is_the_pcs) {
        eject_ulifac_disc(mb);
    }
    if let Some(card) = mb.expansion_port_mut().and_then(|port| port.device_mut::<Ulifac>()) {
        // (the address the one before listens to is free first)
        card.connect(FarEnd::Nothing);
        card.connect(ulifac_far_end(serial)?);
    }
    Ok(())
}

/// The ULIfAC as the settings have it: its mode, its slots filled from their files, its lower
/// ROM, its USB key, the program of its microcontroller, its EEPROM.
#[cfg(feature = "ext-ulifac")]
pub fn ulifac(files: &DeviceFiles) -> Result<bemu_ext_ulifac::ulifac::Ulifac, String> {
    use bemu_ext_ulifac::firmware::Firmware;
    use bemu_ext_ulifac::ulifac::{RomMode, Ulifac};
    let chosen = if files.ulifac_dual { RomMode::Dual } else { RomMode::Rom32 };
    let mut card = Ulifac::new(chosen, files.ulifac_board);
    if let Some(file) = &files.ulifac_firmware {
        let hex = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let firmware = Firmware::from_hex(&hex).map_err(|e| format!("{file}: {e}"))?;
        card.set_firmware(std::sync::Arc::new(firmware));
    }
    if let Some(key) = &files.ulifac_usb {
        card.plug_key(Some(ulifac_key(key)?));
    }
    for (slot, name) in &files.ulifac_roms {
        card.set_rom(*slot, Some(&bemu_base::roms::load_rom(name)?)).map_err(|e| format!("{name}: {e}"))?;
    }
    // (an empty slot 0 as the lower ROM: the CPC would not start)
    card.set_lower(files.ulifac_lower && files.ulifac_roms.contains_key(&0));
    card.set_eeprom_text(&files.ulifac_eeprom)?;
    Ok(card)
}

/// The USB key of the ULIfAC plugged, in place of the one there, or none.
#[cfg(feature = "ext-ulifac")]
pub fn plug_ulifac_key(mb: &mut Motherboard, key: Option<Box<dyn bemu_media::volume::Volume>>) {
    use bemu_ext_ulifac::ulifac::Ulifac;
    // (a disc image of the key goes with it, one of the PC stays)
    if !mb.expansion_port().and_then(|port| port.device::<Ulifac>()).is_some_and(Ulifac::image_is_the_pcs) {
        eject_ulifac_disc(mb);
    }
    if let Some(card) = mb.expansion_port_mut().and_then(|port| port.device_mut::<Ulifac>()) {
        card.plug_key(key);
    }
}

/// The RAM of the machine as the ULIfAC plugged in it brings it in its mode: its own without a
/// card, or with one that is a ROM board only. An X-MEM beside it brings its 512K whatever the mode.
#[cfg(feature = "ext-ulifac")]
pub fn fit_ulifac_ram(mb: &mut Motherboard) -> Result<(), String> {
    use bemu_ext_ulifac::ulifac::{ram_kb, Ulifac};
    let mode = mb.expansion_port().and_then(|port| port.device::<Ulifac>()).map(Ulifac::mode);
    let kb = mode.and_then(|mode| ram_kb(mode, mb.model()));
    #[cfg(feature = "ext-xmem")]
    let kb = kb.max(mb.has_expansion::<bemu_ext_xmem::xmem::XMem>().then_some(XMEM_RAM_KB));
    mb.set_total_ram_kb(kb)
}

/// The machine became another model: the BASIC mode and the RAM of the ULIfAC plugged are for it.
#[cfg(feature = "ext-ulifac")]
pub fn ulifac_model_changed(mb: &mut Motherboard) -> Result<(), String> {
    use bemu_ext_ulifac::ulifac::{is_464_mode, Ulifac};
    let basic_464 = is_464_mode(mb.model());
    let Some(card) = mb.expansion_port_mut().and_then(|port| port.device_mut::<Ulifac>()) else {
        return Ok(());
    };
    card.set_basic_464(basic_464);
    fit_ulifac_ram(mb)
}

/// The ULIfAC plugged in the machine (in place of the one there), which starts again with the RAM
/// of the card's mode. Refused beside Vortex's RAM card, which goes with no memory expansion.
#[cfg(feature = "ext-ulifac")]
pub fn fit_ulifac(mb: &mut Motherboard, files: &DeviceFiles) -> Result<String, String> {
    use bemu_ext_ulifac::ulifac::{is_464_mode, Ulifac};
    let mut card = ulifac(files)?;
    card.set_basic_464(is_464_mode(mb.model()));
    #[cfg(feature = "ext-vortex")]
    if mb.has_expansion::<bemu_ext_vortex::vortex::VortexRam>() {
        return Err("the ULIfAC does not go with the Vortex RAM card: take that one out first".to_owned());
    }
    let key = match &files.ulifac_usb {
        Some(key) => format!(", its USB key {}", key.display()),
        None => String::new(),
    };
    let mut said = format!("the ULIfAC is plugged: {}{key}", card.mode().name());
    eject_ulifac_disc(mb);
    mb.unplug_expansion::<Ulifac>();
    mb.try_plug_expansion(Box::new(card))?;
    fit_ulifac_ram(mb)?;
    if let Err(error) = connect_ulifac(mb, files.ulifac_serial.as_deref()) {
        said += &format!(", its serial port connected to nothing: {error}");
    }
    mb.restart();
    Ok(said)
}

/// The disc image the ULIfAC put in drive A, given back to its file of the key if it was written.
/// Whether it is in the drive.
#[cfg(feature = "ext-ulifac")]
fn store_ulifac_disc(mb: &mut Motherboard) -> bool {
    use bemu_chips::fdc::FdcDrive;
    use bemu_ext_ulifac::ulifac::Ulifac;
    let (swaps, writes) = (mb.fdc().disc_swaps(), mb.fdc().disc_writes());
    let refused = mb.expansion_port().and_then(|port| port.device::<Ulifac>()).is_some_and(|card| card.refused_to_store(writes));
    let written = (mb.fdc().is_modified(FdcDrive::A) && !refused).then(|| mb.fdc().image(FdcDrive::A).cloned()).flatten();
    let Some(card) = mb.expansion_port_mut().and_then(|port| port.device_mut::<Ulifac>()) else {
        return false;
    };
    if !card.image_mounted(swaps) {
        return false;
    }
    if let Some(disc) = written {
        // (the card tells what is refused)
        if card.store_image(&disc, writes).is_ok() {
            mb.fdc_mut().mark_saved(FdcDrive::A);
        }
    }
    true
}

/// The disc image the ULIfAC put in drive A taken out, what was written on it kept: before the card
/// or its key goes.
#[cfg(feature = "ext-ulifac")]
pub fn eject_ulifac_disc(mb: &mut Motherboard) {
    if store_ulifac_disc(mb) {
        mb.insert_disc(bemu_chips::fdc::FdcDrive::A, None);
    }
}

/// What the ULIfAC asks of the machine it is plugged in, done: a frame's worth of it. The reset of
/// its |SW (and of control &C8), with the RAM of the mode it went to; the disc image of its FDC
/// emulation put in drive A, taken out when the emulation is off, and what the FDC wrote on it
/// given back to the card for its file, once the motor has stopped or before the disc leaves.
#[cfg(feature = "ext-ulifac")]
pub fn serve_ulifac(mb: &mut Motherboard) {
    use bemu_chips::fdc::FdcDrive;
    use bemu_ext_ulifac::ulifac::{Request, Ulifac};
    fn card(mb: &mut Motherboard) -> Option<&mut Ulifac> {
        mb.expansion_port_mut()?.device_mut::<Ulifac>()
    }
    let swaps = mb.fdc().disc_swaps();
    let Some(ulifac) = card(mb) else {
        return;
    };
    let (mounted, keeps) = (ulifac.image_mounted(swaps), ulifac.keeps_image());
    if mounted && !(keeps && mb.fdc().motor()) {
        store_ulifac_disc(mb);
    }
    for request in card(mb).map(Ulifac::take_requests).unwrap_or_default() {
        match request {
            Request::Ram | Request::Reset => {
                if let (Err(error), Some(ulifac)) = (fit_ulifac_ram(mb), card(mb)) {
                    ulifac.notice(format!("the ULIfAC: {error}"));
                }
                if matches!(request, Request::Reset) {
                    mb.restart();
                }
            }
            // (a disc put in the drive since is not the card's to take out)
            Request::Disc(None) if !mounted => {}
            Request::Disc(disc) => {
                mb.insert_disc(FdcDrive::A, disc.map(|disc| *disc));
                let swaps = mb.fdc().disc_swaps();
                if let Some(ulifac) = card(mb) {
                    ulifac.image_given(swaps);
                }
            }
        }
    }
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

/// The C4CPC with its micro SD card, a folder: at the slot of its switches when the card has a
/// cartridge there.
#[cfg(feature = "ext-c4cpc")]
pub fn c4cpc(files: &DeviceFiles) -> Result<bemu_ext_c4cpc::c4cpc::C4Cpc, String> {
    let card = files.c4cpc.as_ref().ok_or_else(|| "no folder chosen".to_owned())?;
    let mut c4cpc = bemu_ext_c4cpc::c4cpc::C4Cpc::open(card)?;
    // (another card may have nothing there: then the slot found on it)
    if let Some(slot) = files.c4cpc_switches.filter(|slot| c4cpc.slots()[usize::from(slot & 0x0f)].is_some()) {
        c4cpc.set_switches(slot);
    }
    Ok(c4cpc)
}

/// The PicoGX with its micro SD card, a folder.
#[cfg(feature = "ext-picogx")]
pub fn picogx(files: &DeviceFiles) -> Result<bemu_ext_picogx::picogx::PicoGx, String> {
    let card = files.picogx.as_ref().ok_or_else(|| "no folder chosen".to_owned())?;
    bemu_ext_picogx::picogx::PicoGx::open(card)
}

/// Plugs a card in the machine with what `files` say of it, and tells what was plugged.
pub type Plug = fn(&mut Motherboard, &DeviceFiles) -> Result<String, String>;

/// A card of the registry: all that is said of it once, for the command line, the menus and a
/// configuration.
pub struct Card {
    /// Its name in the messages.
    pub name: &'static str,
    /// Its option of the command line.
    pub flag: &'static str,
    /// The feature of the build it comes with (without its `ext-`).
    pub feature: &'static str,
    /// The command that is checked while the card is plugged.
    pub toggle: Id,
    /// The command that takes the card out.
    pub unplug: Id,
    /// Plugs it from the files of the host; none in a build without its feature.
    pub plug: Option<Plug>,
    /// What a configuration keeps of it, when the card comes with a file: the others are
    /// switches of the configuration's groups.
    pub kept: Option<Kept>,
}

/// What a configuration keeps of a card, and how the card comes back from it.
pub struct Kept {
    /// The card's key in the configuration's devices.
    pub key: &'static str,
    /// The key of the file when the card is kept as an object; without, the file is the value.
    pub inner: Option<&'static str>,
    /// The card's file.
    pub file: fn(&DeviceFiles) -> Option<String>,
    /// What an object keeps beside the file (`checked` tells a switch's command).
    pub more: fn(&DeviceFiles, &dyn Fn(&str) -> bool) -> Vec<(&'static str, Value)>,
    /// The command that plugs the card with its file.
    pub select: Id,
    /// The file is one the card reads: without it, the card stays out. (The others are made.)
    pub must_exist: bool,
}

impl Kept {
    /// The card as a configuration keeps it, when it has its file.
    pub fn saved(&self, files: &DeviceFiles, checked: &dyn Fn(&str) -> bool) -> Option<Value> {
        let file = (self.file)(files)?;
        Some(match self.inner {
            None => json!(file),
            Some(inner) => {
                let mut card = serde_json::Map::new();
                card.insert(inner.to_owned(), json!(file));
                card.extend((self.more)(files, checked).into_iter().map(|(key, value)| (key.to_owned(), value)));
                Value::Object(card)
            }
        })
    }

    /// The card's file in the `devices` of a configuration.
    pub fn named<'a>(&self, devices: &'a Value) -> Option<&'a str> {
        match self.inner {
            None => devices[self.key].as_str().filter(|file| !file.is_empty()),
            Some(inner) => devices[self.key][inner].as_str(),
        }
    }
}

/// `$plug` in a build with `$feature`.
macro_rules! built {
    ($feature:literal, $plug:expr) => {{
        #[cfg(feature = $feature)]
        const PLUG: Option<Plug> = Some($plug);
        #[cfg(not(feature = $feature))]
        const PLUG: Option<Plug> = None;
        PLUG
    }};
}

fn path(file: &Option<std::path::PathBuf>) -> Option<String> {
    file.as_ref().map(|file| file.display().to_string())
}

fn no_more(_: &DeviceFiles, _: &dyn Fn(&str) -> bool) -> Vec<(&'static str, Value)> {
    Vec::new()
}

/// The card `T` in the machine, in the place of the one that was there.
#[allow(dead_code)]
fn fit<T: bemu_chips::expansion_port::ExpansionDevice>(mb: &mut Motherboard, card: T) {
    mb.unplug_expansion::<T>();
    mb.plug_expansion(Box::new(card));
}

/// The cards with files or jumpers, in the order a configuration plugs them (the C4CPC makes
/// the machine a CPC+ before the X-MEM fits its RAM).
pub const CARDS: &[Card] = &[
    Card {
        name: "M4 board",
        flag: "--m4",
        feature: "m4",
        toggle: id!("expansion-m4-toggle"),
        unplug: id!("m4-eject"),
        plug: built!("ext-m4", |mb, files| {
            fit(mb, m4(files)?);
            Ok(format!("{}: the M4 board's SD card", path(&files.m4_sd).unwrap_or_default()))
        }),
        kept: Some(Kept {
            key: "m4",
            inner: Some("folder"),
            file: |files| path(&files.m4_sd),
            more: |files, _| {
                vec![("rom", json!(files.m4_rom)), ("slot", json!(files.m4_slot)), ("wifi", json!(files.m4_wifi))]
            },
            select: id!("m4-select-folder"),
            must_exist: true,
        }),
    },
    Card {
        name: "Albireo",
        flag: "--albireo",
        feature: "albireo",
        toggle: id!("expansion-albireo-toggle"),
        unplug: id!("expansion-albireo-toggle"),
        plug: built!("ext-albireo", |mb, files| {
            #[cfg(feature = "ext-m4")]
            if mb.has_expansion::<bemu_ext_m4::m4::M4Board>() {
                return Err("the M4 decodes &FExx too: plug one of them".to_owned());
            }
            fit(mb, albireo(files, false)?);
            Ok(match path(&files.albireo) {
                Some(key) => format!("{key}: the Albireo's USB key"),
                None => "the Albireo is plugged, no USB key in it".to_owned(),
            })
        }),
        kept: Some(Kept {
            key: "albireo",
            inner: None,
            file: |files| path(&files.albireo),
            more: no_more,
            select: id!("albireo-select-path"),
            must_exist: true,
        }),
    },
    Card {
        name: "Nova",
        flag: "--nova",
        feature: "nova",
        toggle: id!("expansion-nova-toggle"),
        unplug: id!("expansion-nova-toggle"),
        plug: built!("ext-nova", |mb, files| {
            fit(mb, nova(files)?);
            Ok(format!("{}: the Nova's NVRAM", path(&files.nova).unwrap_or_default()))
        }),
        kept: Some(Kept {
            key: "nova",
            inner: None,
            file: |files| path(&files.nova),
            more: no_more,
            select: id!("nova-select-file"),
            must_exist: false,
        }),
    },
    Card {
        name: "Dandanator",
        flag: "--dandanator",
        feature: "dandanator",
        toggle: id!("expansion-dandanator-toggle"),
        unplug: id!("dandanator-eject"),
        plug: built!("ext-dandanator", |mb, files| {
            fit(mb, dandanator(files, true)?);
            let romset = files.dandanator.as_ref().map_or("", |(name, _)| name);
            Ok(format!("the Dandanator: {romset}{}", if files.dandanator_writable { " (writable)" } else { "" }))
        }),
        kept: Some(Kept {
            key: "dandanator",
            inner: Some("romset"),
            file: |files| files.dandanator.as_ref().map(|(name, _)| name.clone()),
            more: |files, _| vec![("writable", json!(files.dandanator_writable))],
            select: id!("dandanator-select-romset"),
            must_exist: true,
        }),
    },
    Card {
        name: "Hackit",
        flag: "--hackit",
        feature: "multiface",
        toggle: id!("expansion-hackit-toggle"),
        unplug: id!("expansion-hackit-toggle"),
        plug: built!("ext-multiface", |mb, files| {
            fit(mb, hackit(files)?);
            Ok("Hackit is plugged, its switch off (Machine > Expansions has it)".to_owned())
        }),
        kept: Some(Kept {
            key: "hackit",
            inner: Some("rom"),
            file: |files| files.hackit.as_ref().map(|(name, _)| name.clone()),
            more: |_, checked| vec![("on", json!(checked(name!("hackit-switch-toggle"))))],
            select: id!("hackit-select-rom"),
            must_exist: true,
        }),
    },
    Card {
        name: "C4CPC",
        flag: "--c4cpc",
        feature: "c4cpc",
        toggle: id!("expansion-c4cpc-toggle"),
        unplug: id!("c4cpc-remove"),
        plug: built!("ext-c4cpc", |mb, files| {
            let card = c4cpc(files)?;
            let said = format!("the C4CPC: {}, slot {:X}", path(&files.c4cpc).unwrap_or_default(), card.switches());
            mb.plug_cartridge_device(Box::new(card))?;
            mb.restart();
            Ok(said)
        }),
        kept: Some(Kept {
            key: "c4cpc",
            inner: Some("folder"),
            file: |files| path(&files.c4cpc),
            more: |files, _| vec![("switches", json!(files.c4cpc_switches))],
            select: id!("c4cpc-select-folder"),
            must_exist: true,
        }),
    },
    Card {
        name: "PicoGX",
        flag: "--picogx",
        feature: "picogx",
        toggle: id!("expansion-picogx-toggle"),
        unplug: id!("picogx-remove"),
        plug: built!("ext-picogx", |mb, files| {
            let card = picogx(files)?;
            let mut said = format!("the PicoGX: {}", path(&files.picogx).unwrap_or_default());
            match card.fetch_firmware() {
                Ok(Some(file)) => said += &format!("\nthe PicoGX's firmware {file} downloaded to its card"),
                Ok(None) => {}
                Err(e) => said += &format!("\nthe PicoGX has no menu, its firmware was not downloaded: {e}"),
            }
            mb.plug_cartridge_device(Box::new(card))?;
            mb.restart();
            Ok(said)
        }),
        kept: Some(Kept {
            key: "picogx",
            inner: None,
            file: |files| path(&files.picogx),
            more: no_more,
            select: id!("picogx-select-folder"),
            must_exist: true,
        }),
    },
    Card {
        name: "X-MEM",
        flag: "--xmem",
        feature: "xmem",
        toggle: id!("expansion-xmem-toggle"),
        unplug: id!("expansion-xmem-toggle"),
        plug: built!("ext-xmem", |mb, files| {
            fit(mb, xmem(files)?);
            if mb.total_ram_kb() < XMEM_RAM_KB {
                mb.set_total_ram_kb(Some(XMEM_RAM_KB))?;
            }
            mb.restart();
            Ok(format!("{}: the X-MEM's flash", path(&files.xmem).unwrap_or_default()))
        }),
        kept: Some(Kept {
            key: "xmem",
            inner: Some("flash"),
            file: |files| path(&files.xmem),
            more: |_, checked| {
                vec![
                    ("boot", json!(checked(name!("xmem-boot-toggle")))),
                    ("free", json!(checked(name!("xmem-free-toggle")))),
                    ("hidden", json!(checked(name!("xmem-hidden-toggle")))),
                ]
            },
            select: id!("xmem-select-file"),
            must_exist: false,
        }),
    },
    Card {
        name: "X-MASS",
        flag: "--xmass",
        feature: "xmem",
        toggle: id!("expansion-xmass-toggle"),
        unplug: id!("expansion-xmass-toggle"),
        plug: built!("ext-xmem", |mb, files| {
            let card = xmass(files)?;
            let said =
                format!("{}: the X-MASS's disc, {} MB", path(&files.xmass).unwrap_or_default(), card.sectors() / 2048);
            fit(mb, card);
            Ok(said)
        }),
        kept: Some(Kept {
            key: "xmass",
            inner: None,
            file: |files| path(&files.xmass),
            more: no_more,
            select: id!("xmass-select-file"),
            must_exist: false,
        }),
    },
    Card {
        name: "Multiface II",
        flag: "--multiface2",
        feature: "multiface",
        toggle: id!("expansion-multiface-toggle"),
        unplug: id!("expansion-multiface-toggle"),
        plug: built!("ext-multiface", |mb, files| {
            fit(mb, stop_card::<bemu_ext_multiface::multiface::Multiface2>(&files.multiface)?);
            Ok("the Multiface II is plugged (Machine > Expansions has its stop button)".to_owned())
        }),
        kept: None,
    },
    Card {
        name: "Mirage Imager",
        flag: "--mirage-imager",
        feature: "multiface",
        toggle: id!("expansion-imager-toggle"),
        unplug: id!("expansion-imager-toggle"),
        plug: built!("ext-multiface", |mb, files| {
            fit(mb, stop_card::<bemu_ext_multiface::mirage::MirageImager>(&files.mirage_imager)?);
            Ok("the Mirage Imager is plugged (Machine > Expansions has its stop button)".to_owned())
        }),
        kept: None,
    },
    Card {
        name: "Vortex RAM",
        flag: "--vortex",
        feature: "vortex",
        toggle: id!("expansion-vortex-toggle"),
        unplug: id!("expansion-vortex-toggle"),
        plug: built!("ext-vortex", fit_vortex),
        kept: None,
    },
    Card {
        name: "ULIfAC",
        flag: "--ulifac",
        feature: "ulifac",
        toggle: id!("expansion-ulifac-toggle"),
        unplug: id!("expansion-ulifac-toggle"),
        plug: built!("ext-ulifac", fit_ulifac),
        kept: None,
    },
    Card {
        name: "Play2CPC",
        flag: "--play2cpc",
        feature: "play2cpc",
        toggle: id!("expansion-play2cpc-toggle"),
        unplug: id!("expansion-play2cpc-toggle"),
        plug: built!("ext-play2cpc", |mb, files| {
            fit(mb, play2cpc(files)?);
            let cartridge = if files.play2cpc.is_some() { ", its cartridge in it" } else { "" };
            Ok(format!("the Play2CPC is plugged{cartridge}"))
        }),
        kept: None,
    },
    Card {
        name: "CPC Booster+",
        flag: "--booster",
        feature: "booster",
        toggle: id!("booster-plus"),
        unplug: id!("booster-none"),
        plug: built!("ext-booster", |mb, files| {
            fit(mb, booster(files, bemu_ext_booster::booster::Model::BoosterPlus)?);
            Ok("the CPC Booster+ is plugged".to_owned())
        }),
        kept: None,
    },
    Card {
        name: "MiniBooster",
        flag: "--miniboster",
        feature: "booster",
        toggle: id!("booster-mini"),
        unplug: id!("booster-none"),
        plug: built!("ext-booster", |mb, files| {
            fit(mb, booster(files, bemu_ext_booster::booster::Model::MiniBooster)?);
            Ok("the MiniBooster is plugged".to_owned())
        }),
        kept: None,
    },
    Card {
        name: "Willy's OPL3LPT",
        flag: "--willy-opl3",
        feature: "willy",
        toggle: id!("willy-opl3-toggle"),
        unplug: id!("willy-opl3-toggle"),
        plug: built!("ext-willy", |mb, files| {
            fit(mb, opl3(files));
            Ok(format!("Willy with an OPL3LPT at 0x{:04X}", files.opl3_base))
        }),
        kept: None,
    },
    Card {
        name: "Willy's S2P",
        flag: "--willy-s2p",
        feature: "willy",
        toggle: id!("willy-s2p-toggle"),
        unplug: id!("willy-s2p-toggle"),
        plug: built!("ext-willy", |mb, files| {
            fit(mb, s2p(files)?);
            let soundfont = files.s2p_soundfont.as_ref().map_or("", |(name, _)| name);
            Ok(format!("Willy with an S2P at 0x{:04X} ({soundfont})", files.s2p_base))
        }),
        kept: None,
    },
];

/// The RAM a machine has with the X-MEM: its 512K beside the 64K.
pub const XMEM_RAM_KB: usize = 576;

/// The card of the command line's `flag`.
pub fn of_flag(flag: &str) -> Option<&'static Card> {
    CARDS.iter().find(|card| card.flag == flag)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key is one card's, an option too. (A card's commands are commands by their type.)
    #[test]
    fn the_registry_names_what_exists() {
        for (at, card) in CARDS.iter().enumerate() {
            assert!(CARDS[..at].iter().all(|other| other.flag != card.flag), "{}", card.flag);
            if let Some(kept) = &card.kept {
                assert!(CARDS[..at].iter().all(|other| other.kept.as_ref().is_none_or(|k| k.key != kept.key)));
            }
        }
    }

    /// A card kept as an object has its file under its key, the others are their file.
    #[test]
    fn a_card_is_kept_with_its_file() {
        let mut files = DeviceFiles::default();
        let kept = |flag: &str| of_flag(flag).unwrap().kept.as_ref().unwrap();
        assert_eq!(kept("--nova").saved(&files, &|_| false), None);
        files.nova = Some("n.nvram".into());
        files.xmem = Some("x.rom".into());
        assert_eq!(kept("--nova").saved(&files, &|_| false), Some(json!("n.nvram")));
        let xmem = kept("--xmem").saved(&files, &|id| id == name!("xmem-boot-toggle")).unwrap();
        assert_eq!(xmem, json!({ "flash": "x.rom", "boot": true, "free": false, "hidden": false }));
        let devices = json!({ "nova": "n.nvram", "xmem": xmem });
        assert_eq!(kept("--nova").named(&devices), Some("n.nvram"));
        assert_eq!(kept("--xmem").named(&devices), Some("x.rom"));
        assert_eq!(kept("--xmass").named(&devices), None);
    }
}
