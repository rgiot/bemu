//! The host's side of the commands: its settings (changed by the commands, applied by the host
//! at its next frame) and its requests (what only a window or a page can do).

use std::path::PathBuf;
use std::sync::Arc;

use super::Shortcuts;
use bemu_base::file::{full, is_placed};
use bemu_display::display::{CrtProfile, DisplayMode};
use bemu_core::input::{HostLayout, KeyboardMapping};
use bemu_input::joystick::{JoystickSource, Joysticks};

/// The debug server's port (AMSpiriT's).
pub const DEFAULT_DEBUG_PORT: u16 = crate::debugger::DEFAULT_PORT;

/// The emulation speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Speed {
    /// This share of the real speed (1.0: real time, 50 frames a second).
    Factor(f32),
    /// As fast as the host can, silent.
    Max,
}

impl Default for Speed {
    fn default() -> Self {
        Speed::Factor(1.0)
    }
}

impl Speed {
    pub fn is_max(self) -> bool {
        self == Speed::Max
    }

}

/// What the emulator brings back of the last session when it starts with no argument (File >
/// Start with the last session).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RestoreMode {
    /// Nothing: a machine as the defaults make it.
    Off,
    /// The configuration and the media put back, nothing started.
    #[default]
    Media,
    /// The configuration and the media, the disc or the tape started as File > Open file does.
    Autorun,
    /// The configuration, the media and the machine as it was (a snapshot): the program goes on.
    State,
}

/// The files the media came from: what Save, Update and the recent lists use.
#[derive(Clone, Debug, Default)]
pub struct MediaPaths {
    /// The disc file of drive A and B.
    pub discs: [Option<String>; 2],
    /// The discs used lately, the last first, per drive.
    pub recent_discs: [Vec<String>; 2],
    /// The disc images of the archive each drive's disc came from (their paths in it), when it
    /// came from one: the other versions or sides one may insert instead.
    pub archive_discs: [Vec<String>; 2],
    /// The archive `file-open` opened last, with what it holds (File > Archive entry).
    pub archive: Option<bemu_firmware::open_media::ArchiveHold>,
    /// The CRO opened last, whose groups File > CRO group lists.
    pub cro: Option<super::execute::cro::CroHold>,
    /// The snapshot last loaded or saved.
    pub snapshot: Option<PathBuf>,
    /// The tape's file.
    pub tape: Option<String>,
    /// The tapes used lately, the last first.
    pub recent_tapes: Vec<String>,
    /// The cartridge's file (a CPC+).
    pub cartridge: Option<String>,
    /// The cartridges used lately, the last first.
    pub recent_cartridges: Vec<String>,
    /// The drives whose disc the command that runs may lose with its changes: the user said so.
    pub(crate) may_lose: [bool; 2],
    /// Quick snapshots taken (`bemu_NNNN.sna`).
    pub(crate) quick_snapshots: usize,
}

/// How many recent discs (tapes, cartridges) are kept.
pub const RECENT_DISCS: usize = 10;

/// `path` at the top of the `recent` list.
fn remember(recent: &mut Vec<String>, path: &str) {
    recent.retain(|p| p != path);
    recent.insert(0, path.to_owned());
    recent.truncate(RECENT_DISCS);
}

impl MediaPaths {
    /// Note `path` as drive `drive`'s disc, at the top of its recent list if it is a file (one
    /// that was given with its bytes has only a name, that opens nothing).
    pub fn disc_inserted(&mut self, drive: usize, path: Option<String>) {
        let path = path.map(|path| full(&path));
        if let Some(path) = path.as_ref().filter(|path| is_placed(path)) {
            remember(&mut self.recent_discs[drive], path);
        }
        self.archive_discs[drive] = path
            .as_deref()
            .map(bemu_media::disc_image::archive_disc_entries_of_file)
            .unwrap_or_default();
        self.discs[drive] = path;
    }

    /// Note `path` as the tape's file; a file of the host (`recent`) at the top of the recent
    /// tapes.
    pub fn tape_inserted(&mut self, path: &str, recent: bool) {
        let path = full(path);
        if recent {
            remember(&mut self.recent_tapes, &path);
        }
        self.tape = Some(path);
    }

    /// Note `path` as the cartridge's file; a file of the host (`recent`) at the top of the
    /// recent cartridges.
    pub fn cartridge_inserted(&mut self, path: &str, recent: bool) {
        let path = full(path);
        if recent {
            remember(&mut self.recent_cartridges, &path);
        }
        self.cartridge = Some(path);
    }

    /// Drive `drive`'s disc removed.
    pub(crate) fn disc_removed(&mut self, drive: usize) {
        self.discs[drive] = None;
        self.archive_discs[drive].clear();
    }

    /// The archive entry drive `drive`'s disc is (the first disc image when none is named).
    pub fn archive_disc(&self, drive: usize) -> Option<&str> {
        let spec = self.discs[drive].as_deref()?;
        let entries = &self.archive_discs[drive];
        match bemu_media::disc_image::split_disc_spec(spec).1 {
            Some(entry) => entries
                .iter()
                .find(|e| e.as_str() == entry)
                .or_else(|| entries.iter().find(|e| e.eq_ignore_ascii_case(entry)))
                .map(String::as_str),
            None => entries.first().map(String::as_str),
        }
    }
}

/// How long a typed key is held, the pause after it and the pause after a whole text (after a
/// RETURN), in emulated microseconds (CSL's `key_delay`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypingDelays {
    pub press_us: u64,
    pub after_key_us: u64,
    pub(crate) after_text_us: u64,
}

impl Default for TypingDelays {
    /// The CSL standard's.
    fn default() -> Self {
        Self {
            press_us: 70_000,
            after_key_us: 70_000,
            after_text_us: 400_000,
        }
    }
}

impl std::fmt::Display for TypingDelays {
    /// As [`std::str::FromStr`] reads them.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {}", self.press_us, self.after_key_us, self.after_text_us)
    }
}

impl std::str::FromStr for TypingDelays {
    type Err = String;

    /// "PRESS [AFTER_KEY [AFTER_TEXT]]" in µs, as `key_delay`: the missing ones are the press.
    fn from_str(text: &str) -> Result<Self, String> {
        let numbers = text
            .split([' ', ','])
            .filter(|word| !word.is_empty())
            .map(|word| {
                bemu_base::numbers::parse(word)
                    .map(u64::from)
                    .ok_or_else(|| format!("{word}: a number of microseconds"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let press = *numbers
            .first()
            .ok_or("PRESS [AFTER_KEY [AFTER_TEXT]], in microseconds")?;
        Ok(Self {
            press_us: press,
            after_key_us: numbers.get(1).copied().unwrap_or(press),
            after_text_us: numbers.get(2).copied().unwrap_or(press),
        })
    }
}

/// What the host shows and plays, changed by the commands and applied by the host.
/// A block of memory, its bounds in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub start: u16,
    pub end: u16,
}

impl Block {
    /// Its bytes (a block has one at least).
    #[allow(clippy::len_without_is_empty)]
    pub fn len(self) -> usize {
        usize::from(self.end - self.start) + 1
    }
}

impl Default for Block {
    /// The screen.
    fn default() -> Self {
        Self { start: 0xc000, end: 0xffff }
    }
}

impl std::fmt::Display for Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "0x{:04X}-0x{:04X}", self.start, self.end)
    }
}

/// One frame as the host made it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameTime {
    /// The time its emulation took.
    pub emulation_ms: f32,
    /// The time since the frame before: 20 ms at 50 Hz.
    pub turn_ms: f32,
    /// Its picture was made.
    pub seen: bool,
}

/// The last [`Self::KEPT`] frames the host made, the oldest first.
#[derive(Clone, Debug, Default)]
pub struct FrameTimes(std::collections::VecDeque<FrameTime>);

impl FrameTimes {
    /// 5 seconds of a CPC.
    pub const KEPT: usize = 250;

    pub fn push(&mut self, time: FrameTime) {
        if self.0.len() == Self::KEPT {
            self.0.pop_front();
        }
        self.0.push_back(time);
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &FrameTime> {
        self.0.iter()
    }
}

#[derive(Clone, Debug)]
pub struct HostSettings {
    /// Paused, when there is no debugger to say it.
    pub paused: bool,
    pub speed: Speed,
    pub display: DisplayMode,
    /// Whether `display` is that of a CPC+ (`None`: of the machine as it is, whichever), see
    /// [`Self::follow_machine`].
    pub display_plus: Option<bool>,
    /// The CTM a CM14 took the place of, back with a CPC.
    pub display_ctm: DisplayMode,
    /// The CRT glass' curvature, 0 (flat) to 4.
    pub curvature: f32,
    /// The CRT phosphors' persistence, times the tube's: 0 (none) to 4.
    pub afterglow: f32,
    /// The grey of a black ink, 0-255 (the monitor's brightness knob).
    pub black_level: u8,
    /// The picture brighter (up to 100) or darker (down to -100), 0 as it is: a gamma curve
    /// of a moderate range, see `Monitor::with_brightness`.
    pub brightness: i8,
    /// The monitor's H-hold and V-hold knobs, -100 to 100 (0: steady, see `Monitor::with_holds`).
    pub hhold: i8,
    pub vhold: i8,
    /// The CRT drawn by the GPU (Video > GPU acceleration).
    pub crt_gpu: bool,
    /// What made the picture last shown, as the frontend says it ("GPU · name", "CPU (software
    /// rendering)"; empty: not known): not a choice, shown in the status bar.
    pub crt_renderer: String,
    /// The CPCs of other bemus linked to this one, in a line (`None`: no session): not a choice,
    /// said by the frontend.
    pub link_session: Option<String>,
    /// How many frames ran with no picture made since the start, the machine too slow for real
    /// time (Video > Skip frames when too slow): not a choice, counted by the frontend for the
    /// status bar.
    pub pictures_skipped: u64,
    /// How long the last frames took: not a choice, written by the frontend for the Performance
    /// window.
    pub frame_times: FrameTimes,
    /// The picture as large as the window allows (Video > Maximal size): by default it is
    /// zoomed by a whole factor, every CPC pixel the same size.
    pub free_zoom: bool,
    /// A whole zoom, the CRT drawn directly at that resolution (Video > Interface zoom > Maximal
    /// integer size); `free_zoom` comes first.
    pub native_zoom: bool,
    pub fullscreen: bool,
    /// A page too slow for real time makes the picture of some frames only (Video > Skip frames
    /// when too slow): off, every picture is made (a video recording wants that).
    pub frame_skip: bool,
    /// A video recording encoded while the machine runs (Video > Encode while recording), not
    /// once it ends: ready sooner, but the encoder must keep up.
    pub record_live: bool,
    /// A disc or a tape inserted starts by itself: the machine restarts and `RUN"` is typed once
    /// BASIC waits for a key (File > Autorun).
    pub autorun: bool,
    /// What the next start with no argument brings back of this session.
    pub restore: RestoreMode,
    /// The CRTC / Gate Array writes drawn on the picture.
    pub overlay: bool,
    /// The interrupts drawn on the picture.
    pub overlay_interrupts: bool,
    /// The keys of the CPC being pressed, on its picture.
    pub keys_shown: bool,
    pub keyboard: KeyboardMapping,
    /// The host keyboard's layout, for the positional mapping (`None`: automatic).
    pub host_layout: Option<HostLayout>,
    /// Where joystick 1's state comes from (none / host / simulated window): the host's by
    /// default.
    pub joystick_1: JoystickSource,
    /// Where joystick 2's state comes from (none / host / simulated window).
    pub joystick_2: JoystickSource,
    pub stereo: bool,
    pub muted: bool,
    /// 0-100 %.
    pub volume: u8,
    /// The disc drive heard too.
    pub drive_sounds: bool,
    /// The CPC's keyboard heard too.
    pub keyboard_sounds: bool,
    /// The menu bar shown.
    pub menu_visible: bool,
    /// The menus in the menu bar of the system, where it has one (macOS), not in the window.
    pub system_menu: bool,
    /// The interface's zoom (menus, windows), 0.5-3: the emulator's picture keeps its size.
    pub ui_zoom: f32,
    /// The colours of the interface.
    pub theme: Theme,
    /// The keyboard shortcuts of the commands.
    pub shortcuts: Shortcuts,
    /// The block of memory the Debug > Memory block commands work on.
    pub block: Block,
    /// The cheats (Tools > Pokes).
    pub pokes: Vec<crate::pokes::Poke>,
    /// The games whose pokes are known (WinAPE's database).
    pub poke_games: crate::poke_games::PokeGames,
    /// The keys and the joysticks recorded, or played again (shared by the settings' copies).
    pub inputs: Arc<std::sync::Mutex<crate::input_log::InputLog>>,
    /// The CPC keys chosen for some keys of the host.
    pub chosen_keys: Vec<(bemu_core::input::HostKey, bemu_input::keyboard::CpcKey)>,
    /// The slot a ROM file is being chosen for (Machine settings).
    pub rom_slot: Option<u8>,
    /// The fire buttons 1 and 2 of each joystick, held, pressed again and again, and the frames
    /// they are down then up.
    pub autofire: [bool; 2],
    pub autofire_frames: u8,
    /// The modified discs written back to their files.
    pub save_discs: bool,
    /// The files reloaded when they change.
    pub watch_files: bool,
    /// cpclib-lsp and bndbuild downloaded when they are needed and not there.
    pub download_tools: bool,
    /// The cpclib-lsp downloaded is used, whatever this machine has.
    pub own_language_server: bool,
    /// The snapshot saved when the emulator exits.
    pub save_snapshot_on_exit: Option<PathBuf>,
    /// The debug server's port.
    pub debug_port: u16,
    pub media: MediaPaths,
    /// How fast the keys are typed (Tools > Auto-type > Typing speed, CSL's `key_delay`):
    /// `None`, the host's own pace.
    pub typing: Option<TypingDelays>,
    /// The snapshot version written (2 or 3: File > Snapshot > Version, CSL's
    /// `snapshot_version`).
    pub snapshot_version: u8,
    /// What the cards are plugged with, to plug them again with a change.
    pub devices: DeviceFiles,
}

/// The files and jumpers of the cards: a card is plugged again with one of them changed.
#[derive(Clone, Debug)]
pub struct DeviceFiles {
    /// The Albireo's USB key: a folder or a FAT image.
    pub albireo: Option<PathBuf>,
    /// The M4's SD card folder, its ROM (`None`: the bundled one), slot and WiFi.
    pub m4_sd: Option<PathBuf>,
    pub m4_rom: Option<String>,
    pub m4_slot: u8,
    pub m4_wifi: bool,
    /// The Nova's NVRAM file.
    pub nova: Option<PathBuf>,
    /// Where the DMP2000's printout goes (a prefix), and its EPROM.
    pub dmp2000_prefix: Option<String>,
    pub dmp2000_rom: Option<Arc<[u8]>>,
    /// Willy's jumpers and the S2P's SoundFont.
    #[cfg(feature = "ext-willy")]
    pub(crate) opl3_base: u16,
    #[cfg(feature = "ext-willy")]
    pub(crate) s2p_base: u16,
    #[cfg(feature = "ext-willy")]
    pub(crate) s2p_soundfont: Option<(String, Arc<[u8]>)>,
    /// The Booster's UART link and files.
    pub booster_uart: Option<String>,
    pub booster_eeprom: Option<PathBuf>,
    pub booster_flash: Option<PathBuf>,
    pub booster_adc: Option<PathBuf>,
    /// The Dandanator's romset, and whether the CPC writes it back.
    pub dandanator: Option<(String, Arc<[u8]>)>,
    pub dandanator_writable: bool,
    /// The C4CPC's micro SD card, a folder, and the slot of its switches: kept while it is out
    /// of the cartridge slot.
    pub c4cpc: Option<PathBuf>,
    pub c4cpc_switches: Option<u8>,
    /// The PicoGX's micro SD card, a folder, kept in the same way.
    pub picogx: Option<PathBuf>,
    /// The USB key, a folder or an image, of the Gotek each drive is or was.
    pub gotek: [Option<PathBuf>; 2],
    /// The X-MEM's flash, a file, and its switches (its own firmware boots, its flash can be written,
    /// its ROMs are not seen); the place a ROM file is being chosen for.
    pub xmem: Option<PathBuf>,
    pub xmem_boot: bool,
    pub xmem_free: bool,
    pub xmem_hidden: bool,
    pub xmem_place: Option<u8>,
    /// The X-MASS's disc, a file.
    pub xmass: Option<PathBuf>,
    /// The Multiface II's ROM (Romantic Robot's program).
    pub multiface: Option<(String, Arc<[u8]>)>,
    /// The Mirage Imager's.
    pub mirage_imager: Option<(String, Arc<[u8]>)>,
    /// Hackit's: bemu comes with none.
    pub hackit: Option<(String, Arc<[u8]>)>,
    /// Vortex's RAM card: another ROM than the BOS bemu comes with, the first BOS (1.0) of those
    /// in place of the last, and its RAM in K.
    pub vortex_rom: Option<(String, Arc<[u8]>)>,
    pub vortex_first_bos: bool,
    pub vortex_kb: usize,
    /// The ULIfAC: the ROM mode its RAM/ROM button goes to (dual, else the 32 ROMs), whether it is
    /// in it, whether its slot 0 is the lower ROM, the ROMs of its slots by name (a file, or
    /// `inner://NAME`); the slot a ROM file is being chosen for; its USB key (a folder or a FAT
    /// image); another program for its microcontroller than the one bemu comes with (a HEX file).
    pub ulifac_usb: Option<PathBuf>,
    pub ulifac_firmware: Option<String>,
    pub ulifac_dual: bool,
    pub ulifac_board: bool,
    pub ulifac_lower: bool,
    pub ulifac_roms: std::collections::BTreeMap<u8, String>,
    pub ulifac_slot: Option<u8>,
    /// What is at the other end of the ULIfAC's serial port (see `cards::UlifacSerial`), and what
    /// was written in its EEPROM when the card was last looked at.
    pub ulifac_serial: Option<String>,
    pub ulifac_eeprom: String,
    /// The cartridge of the Play2CPC, a file.
    pub play2cpc: Option<String>,
    /// The upper ROMs fitted by name (Machine > ROMs: a file, or `inner://NAME`), by slot: what
    /// a session keeps of the slots, as long as each still holds its ROM.
    pub roms: std::collections::BTreeMap<u8, String>,
    /// The lower ROM fitted by name, kept the same way.
    pub lower_rom: Option<String>,
}

impl DeviceFiles {
    /// Willy's jumpers: the OPL3LPT's base and the S2P's (`None`: a build without Willy).
    /// Willy as the command line plugged it: the OPL3LPT's base, the S2P's base and SoundFont (its
    /// file's name and bytes).
    #[cfg(feature = "ext-willy")]
    pub fn set_willy(&mut self, opl3_base: Option<u16>, s2p: Option<(u16, String, Arc<[u8]>)>) {
        if let Some(base) = opl3_base {
            self.opl3_base = base;
        }
        if let Some((base, name, soundfont)) = s2p {
            self.s2p_base = base;
            self.s2p_soundfont = Some((name, soundfont));
        }
    }

    pub fn willy_bases(&self) -> Option<(u16, u16)> {
        #[cfg(feature = "ext-willy")]
        return Some((self.opl3_base, self.s2p_base));
        #[cfg(not(feature = "ext-willy"))]
        None
    }

    /// The file of the S2P's SoundFont.
    pub(crate) fn willy_soundfont(&self) -> Option<&str> {
        #[cfg(feature = "ext-willy")]
        return self.s2p_soundfont.as_ref().map(|(name, _)| name.as_str());
        #[cfg(not(feature = "ext-willy"))]
        None
    }
}

impl Default for DeviceFiles {
    fn default() -> Self {
        Self {
            albireo: None,
            m4_sd: None,
            m4_rom: None,
            m4_slot: 6,
            m4_wifi: true,
            nova: None,
            dmp2000_prefix: None,
            dmp2000_rom: None,
            #[cfg(feature = "ext-willy")]
            opl3_base: 0xfebc,
            #[cfg(feature = "ext-willy")]
            s2p_base: 0xfeac,
            #[cfg(feature = "ext-willy")]
            s2p_soundfont: None,
            booster_uart: None,
            booster_eeprom: None,
            booster_flash: None,
            booster_adc: None,
            dandanator: None,
            dandanator_writable: false,
            c4cpc: None,
            c4cpc_switches: None,
            picogx: None,
            gotek: [None, None],
            xmem: None,
            xmem_boot: false,
            xmem_free: false,
            xmem_hidden: false,
            xmem_place: None,
            xmass: None,
            multiface: None,
            mirage_imager: None,
            hackit: None,
            vortex_rom: None,
            vortex_first_bos: false,
            vortex_kb: 512,
            ulifac_usb: None,
            ulifac_firmware: None,
            ulifac_dual: false,
            ulifac_board: false,
            ulifac_lower: false,
            ulifac_roms: Default::default(),
            ulifac_slot: None,
            ulifac_serial: None,
            ulifac_eeprom: String::new(),
            play2cpc: None,
            roms: Default::default(),
            lower_rom: None,
        }
    }
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            paused: false,
            speed: Speed::default(),
            display: DisplayMode::Crt(CrtProfile::Ctm644),
            display_plus: Some(false),
            display_ctm: DisplayMode::Crt(CrtProfile::Ctm644),
            curvature: 1.0,
            afterglow: 1.0,
            black_level: bemu_core::monitor::DEFAULT_BLACK_KNOB,
            brightness: 0,
            hhold: 0,
            vhold: 0,
            ui_zoom: 1.0,
            theme: Theme::default(),
            block: Block::default(),
            shortcuts: Shortcuts::default(),
            crt_gpu: true,
            crt_renderer: String::new(),
            link_session: None,
            pictures_skipped: 0,
            frame_times: FrameTimes::default(),
            free_zoom: false,
            native_zoom: false,
            fullscreen: false,
            frame_skip: false,
            record_live: false,
            autorun: true,
            restore: RestoreMode::default(),
            overlay: false,
            overlay_interrupts: false,
            keys_shown: false,
            keyboard: KeyboardMapping::default(),
            host_layout: None,
            joystick_1: JoystickSource::Host,
            joystick_2: JoystickSource::Host,
            stereo: true,
            muted: false,
            volume: 100,
            drive_sounds: false,
            keyboard_sounds: false,
            menu_visible: true,
            system_menu: true,
            pokes: Vec::new(),
            poke_games: Default::default(),
            inputs: Arc::default(),
            chosen_keys: Vec::new(),
            rom_slot: None,
            autofire: [false; 2],
            autofire_frames: 3,
            save_discs: false,
            watch_files: false,
            download_tools: true,
            own_language_server: false,
            save_snapshot_on_exit: None,
            debug_port: DEFAULT_DEBUG_PORT,
            media: MediaPaths::default(),
            typing: None,
            snapshot_version: 3,
            devices: DeviceFiles::default(),
        }
    }
}

impl HostSettings {
    /// The colour monitor sold with the machine, when it becomes a CPC+ (`plus`) or a CPC again: a CTM
    /// gives its place to a CM14, and a CM14 to the CTM. The other displays stay, and so does the one
    /// chosen for the machine as it is. For the frontend to call as it runs, however the machine
    /// changed (a command, a cartridge, a snapshot, a script...). Whether it is of the other kind than
    /// before: the preferences are to keep then.
    pub fn follow_machine(&mut self, plus: bool) -> bool {
        if self.display_plus.replace(plus).is_none_or(|before| before == plus) {
            return false;
        }
        match self.display {
            DisplayMode::Crt(CrtProfile::Ctm644 | CrtProfile::CtmKrusty) if plus => {
                self.display_ctm = self.display;
                self.display = DisplayMode::Crt(CrtProfile::Cm14Krusty);
            }
            DisplayMode::Crt(CrtProfile::Cm14Krusty) if !plus => self.display = self.display_ctm,
            _ => {}
        }
        true
    }

    /// What the CPC's joysticks read, each from its source (Machine > Joystick): `host`, the
    /// host's joysticks; `simulated`, the simulated joystick window's.
    pub fn joysticks(&self, host: Joysticks, simulated: Joysticks) -> Joysticks {
        let from = |source, host, simulated| match source {
            JoystickSource::None => Default::default(),
            JoystickSource::Host => host,
            JoystickSource::Simulated => simulated,
        };
        let mut joysticks = Joysticks {
            joy0: from(self.joystick_1, host.joy0, simulated.joy0),
            joy1: from(self.joystick_2, host.joy1, simulated.joy1),
            // a MultiPlay's: the host's third and fourth, and the first two when the CPC has not them
            more: [(self.joystick_1, host.joy0, host.more[0]), (self.joystick_2, host.joy1, host.more[1])]
                .map(|(source, own, more)| if source == JoystickSource::Host { more } else { more.or(own) }),
        };
        // with no joystick set to Simulated, the window still drives joystick 1 (the host's)
        // while it is used
        if (self.joystick_1, self.joystick_2 == JoystickSource::Simulated) == (JoystickSource::Host, false)
            && simulated.joy0 != Default::default()
        {
            joysticks.joy0 = simulated.joy0;
        }
        joysticks
    }

    /// Before each frame, the host's keys being down: they are recorded, or replaced by a
    /// recording's (File > Record inputs, Replay inputs).
    pub fn log_inputs(&self, motherboard: &mut bemu_core::motherboard::Motherboard) {
        self.inputs.lock().unwrap_or_else(|broken| broken.into_inner()).frame(motherboard);
    }

    /// Whether the inputs are recorded or replayed: each frame is then run whole, as it was.
    pub fn logs_inputs(&self) -> bool {
        !matches!(*self.inputs.lock().unwrap_or_else(|broken| broken.into_inner()), crate::input_log::InputLog::Idle)
    }

    /// `joysticks` with the autofire, at the machine's `t_states`.
    pub fn autofire(&self, mut joysticks: Joysticks, t_states: usize) -> Joysticks {
        const FRAME: usize = 19_968 * 4;
        let up = (t_states / FRAME / usize::from(self.autofire_frames.max(1))) % 2 == 1;
        for (joystick, on) in [&mut joysticks.joy0, &mut joysticks.joy1].into_iter().zip(self.autofire) {
            for button in &mut joystick.fire[..2] {
                *button &= !(on && up);
            }
        }
        joysticks
    }
}

/// The views, once: the enum and [`View::ALL`] are made of the same list, in the order of the
/// Window menu.
macro_rules! views {
    ($($(#[$doc:meta])* $view:ident,)*) => {
        /// A window of the user interface.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum View {
            $($(#[$doc])* $view,)*
        }

        impl View {
            /// Every view, in the order of the Window menu.
            pub const ALL: [View; [$(View::$view),*].len()] = [$(View::$view),*];
        }
    };
}

views! {
    Z80,
    Stack,
    Crtc,
    GateArray,
    Psg,
    PlayCity,
    Fdc,
    MemoryMap,
    Memory,
    Disassembly,
    Basic,
    BasicVariables,
    Disc,
    History,
    Symbols,
    Beam,
    Breakpoints,
    Counters,
    Ppi,
    Tape,
    Printer,
    CslLog,
    Watch,
    Asic,
    Screen,
    Palette,
    Preferences,
    Shortcuts,
    About,
    Licences,
    Joystick,
    Keyboard,
    /// The Multiface II's buttons.
    Multiface,
    /// The Mirage Imager's.
    MirageImager,
    /// The C4CPC: its card, its switches, its button.
    C4Cpc,
    /// The PicoGX: its card, its menu.
    PicoGx,
    /// The Gotek a drive is: its digits, its buttons, its key.
    GotekA,
    GotekB,
    /// The X-MEM: its switches, its ROMs.
    XMem,
    Demozoo,
    Pouet,
    CpcPower,
    CpcRulez,
    Nvg,
    /// Two states of the machine compared (now, a bookmark of its past, a snapshot file).
    Compare,
    /// A source assembled into the machine's memory.
    Assembler,
    /// Bytes searched in the memory, and the block the commands work on.
    Find,
    /// A bndbuild project, its targets built.
    Build,
    Profile,
    Events,
    Pokes,
    Machine,
    States,
    Log,
    /// VICE's monitor: commands typed at a prompt, and their answers.
    Monitor,
    Media,
    /// The keys of the host, what each presses on the CPC, and the joysticks.
    Keys,
    /// The waveform of each channel, heard or not.
    Sound,
    /// The cards plugged, their state and their settings.
    Expansions,
    /// How fast the machine runs on this computer.
    Performance,
    /// A CSL script edited and played.
    Script,
    /// The BASIC program in memory, edited.
    BasicEditor,
}

/// What a [`View`] is: everything the menus, the interface and the hosts need to know of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewInfo {
    /// The command that opens it (`crates/bemu-commands/menu-ui.csv`).
    pub command: &'static str,
    /// Its title ("" for the palette, which is no window).
    pub title: &'static str,
    /// Several can be open, each with its own settings (Memory, Disassembly).
    pub copies: bool,
    /// Sized by the user, from this size (in points), instead of to its content.
    pub resizable: Option<[f32; 2]>,
}

impl ViewInfo {
    const fn window(command: &'static str, title: &'static str) -> Self {
        Self {
            command,
            title,
            copies: false,
            resizable: None,
        }
    }
    const fn copies(self) -> Self {
        Self {
            copies: true,
            ..self
        }
    }
    const fn resizable(self, width: f32, height: f32) -> Self {
        Self {
            resizable: Some([width, height]),
            ..self
        }
    }
}

impl View {
    pub const fn info(self) -> ViewInfo {
        use ViewInfo as I;
        match self {
            View::Z80 => I::window("view-z80", "Z80"),
            View::Stack => I::window("view-stack", "Stack"),
            View::Crtc => I::window("view-crtc", "CRTC"),
            View::GateArray => I::window("view-ga", "Gate Array"),
            View::Psg => I::window("view-psg", "PSG"),
            View::PlayCity => I::window("view-playcity", "PlayCity"),
            View::Fdc => I::window("view-fdc", "FDC"),
            View::MemoryMap => I::window("view-memmap", "Memory map"),
            View::Memory => I::window("view-memory", "Memory").copies(),
            View::Disassembly => I::window("view-disassembly", "Disassembly").copies(),
            View::Basic => I::window("view-basic", "BASIC").resizable(620.0, 560.0),
            View::BasicVariables => {
                I::window("view-basic-variables", "BASIC variables").resizable(440.0, 480.0)
            }
            View::Disc => I::window("view-disc", "Disc editor").resizable(600.0, 460.0),
            View::History => I::window("view-history", "Instruction history"),
            View::Symbols => I::window("view-symbols", "Symbols"),
            View::Beam => I::window("view-beam", "Beam"),
            View::Breakpoints => I::window("view-breakpoints", "Breakpoints"),
            View::Counters => I::window("view-counters", "Counters"),
            View::Ppi => I::window("view-ppi", "PPI"),
            View::Tape => I::window("view-tape", "Tape"),
            View::Printer => I::window("view-printer", "Printer").resizable(560.0, 520.0),
            View::CslLog => I::window("view-csl-log", "CSL log"),
            View::Watch => I::window("view-watch", "Watch"),
            View::Asic => I::window("view-asic", "ASIC (CPC+)"),
            View::Screen => I::window("view-screen", "Screen memory").resizable(700.0, 640.0),
            View::Compare => I::window("view-compare", "Compare states").resizable(760.0, 600.0),
            View::Build => I::window("view-build", "bndbuild").copies().resizable(760.0, 620.0),
            View::Profile => I::window("view-profile", "Access map and profile").resizable(760.0, 660.0),
            View::Events => I::window("view-events", "Events").resizable(960.0, 460.0),
            View::Pokes => I::window("view-pokes", "Pokes").resizable(520.0, 520.0),
            View::Machine => I::window("view-machine", "Machine settings").resizable(720.0, 520.0),
            View::States => I::window("view-states", "Saved states").resizable(660.0, 480.0),
            View::Log => I::window("view-log", "Messages").resizable(640.0, 360.0),
            View::Monitor => I::window("view-monitor", "Monitor").resizable(760.0, 440.0),
            View::Media => I::window("view-media", "Media browser").resizable(760.0, 480.0),
            View::Keys => I::window("view-keys", "Keys and joysticks").resizable(620.0, 560.0),
            View::Sound => I::window("view-sound", "Sound").resizable(560.0, 460.0),
            View::Expansions => I::window("view-expansions", "Expansions").resizable(620.0, 520.0),
            View::Performance => I::window("view-performance", "Performance").resizable(520.0, 420.0),
            View::Find => I::window("view-find", "Find and blocks").resizable(760.0, 520.0),
            View::BasicEditor => I::window("view-basic-editor", "BASIC program").resizable(640.0, 560.0),
            View::Script => I::window("view-csl-script", "CSL script").copies().resizable(640.0, 560.0),
            View::Assembler => I::window("view-assembler", "Assembler").copies().resizable(760.0, 620.0),
            View::Palette => I::window("palette-open", ""),
            View::Preferences => I::window("preferences-open", "Preferences"),
            View::Shortcuts => I::window("help-shortcuts", "Keyboard shortcuts")
                .resizable(760.0, 480.0),
            View::About => I::window("help-about", "About bemu"),
            View::Licences => I::window("help-licences", "Third-party licences")
                .resizable(640.0, 560.0),
            View::Joystick => I::window("joystick-simulated-window", "Joystick"),
            View::Keyboard => I::window("keyboard-view", "Keyboard").resizable(820.0, 400.0),
            View::Multiface => I::window("multiface-window", "Multiface II"),
            View::MirageImager => I::window("imager-window", "Mirage Imager"),
            View::C4Cpc => I::window("c4cpc-window", "C4CPC").resizable(400.0, 460.0),
            View::XMem => I::window("xmem-window", "X-MEM").resizable(400.0, 460.0),
            View::GotekA => I::window("drive-a-gotek-window", "Gotek, drive A").resizable(400.0, 480.0),
            View::GotekB => I::window("drive-b-gotek-window", "Gotek, drive B").resizable(400.0, 480.0),
            View::PicoGx => I::window("picogx-window", "PicoGX").resizable(400.0, 460.0),
            View::Demozoo => I::window("demozoo-open", "Demozoo")
                .copies()
                .resizable(1000.0, 700.0),
            View::Pouet => I::window("pouet-open", "Pouet")
                .copies()
                .resizable(1000.0, 700.0),
            View::CpcPower => I::window("cpc-power-open", "CPC-Power")
                .copies()
                .resizable(1000.0, 700.0),
            View::CpcRulez => I::window("cpc-rulez-open", "CPC-Rulez")
                .copies()
                .resizable(1000.0, 700.0),
            View::Nvg => I::window("nvg-open", "NVG")
                .copies()
                .resizable(1000.0, 700.0),
        }
    }

    /// The view the command `id` opens.
    pub fn opened_by(id: &str) -> Option<View> {
        View::ALL.into_iter().find(|view| view.info().command == id)
    }

    /// The view fits the machine: a CPC+ has the ASIC, a CPC the Gate Array.
    pub fn fits(self, model: bemu_core::motherboard::CpcModel) -> bool {
        match self {
            View::GateArray => !model.is_plus(),
            View::Asic => model.is_plus(),
            _ => true,
        }
    }
}

/// What the host records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Recording {
    Wav,
    Ym,
    Video,
    ScreenshotSeries,
}

/// The colours of the interface (Tools > Theme).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    /// As the system is (dark when it does not say).
    System,
}

/// How the windows are placed (the Window menu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrange {
    DockAll,
    UndockAll,
}

/// What only the host can do.
#[derive(Clone, Debug, PartialEq)]
pub enum HostRequest {
    /// Close the emulator.
    Quit,
    /// Open a window of the user interface.
    Open(View),
    /// Open another window of a view that can have several (Memory, Disassembly).
    OpenAnother(View),
    /// Dock the windows open in the main one, or give each its own again.
    Arrange(Arrange),
    /// Open a window (or bring it to the front) on something to show: an address, a drive.
    OpenAt(View, String),
    /// Show a text (the embedded ROMs, a disc's catalogue).
    ShowText {
        title: String,
        text: String,
    },
    /// Open a page in the browser.
    OpenUrl(String),
    /// Save the last frame as a PNG (`None`: in the host's own way, a download).
    Screenshot(Option<PathBuf>),
    /// Copy the last frame to the clipboard.
    CopyScreenshot,
    /// Type the clipboard on the CPC keyboard.
    PasteClipboard,
    /// Start recording to a file (or the host's own place).
    StartRecording(Recording, Option<PathBuf>),
    StopRecording(Recording),
    /// Play a CSL script (its text, the folder its files are in).
    RunCsl {
        text: String,
        folder: Option<PathBuf>,
    },
    StopCsl,
    /// Serve the debug API (on the settings' port), or stop serving it.
    DebugServer(bool),
    /// Write a file (a disc, a snapshot, a BASIC listing): on a disk, or downloaded.
    SaveFile {
        name: String,
        data: Vec<u8>,
    },
    /// Write the printer's output now.
    SavePrintout,
    /// Compare a snapshot (a `.SNA` file's bytes, named `name`) as side `side` (0: A, 1: B) of
    /// the Compare states window.
    Compare {
        side: u8,
        name: String,
        sna: Vec<u8>,
    },
    /// Open a disc image in the disc editor, in no drive: `file` it was read from (`archive.zip#entry`).
    EditDisc { file: String, image: Box<bemu_media::disc_image::DiscImage> },
    /// Put a file on the disc the disc editor opened itself.
    ImportToDisc(super::Arg),
    /// Open a source (the text of a file) in `view`: the Assembler, Build, CSL script or BASIC
    /// program window (this one puts it in memory).
    OpenSource { view: View, file: PathBuf, text: String, line: Option<usize> },
    /// Show the line that defines `symbol` in the Assembler window, as cpclib-lsp says it from `files`,
    /// the sources of the program. `at`: the file and the line of its instruction, shown meanwhile.
    ShowDefinition { symbol: String, files: Vec<String>, at: Option<(String, usize)> },
    /// Build that target in the bndbuild window (empty: the one chosen there), and open what it makes.
    /// `command`: only that one of its rule, from 0.
    Build { target: String, command: Option<usize>, open: bool },
    /// The language server of the windows that show a source is that program.
    LanguageServer(PathBuf),
    /// Wait on that TCP port for other bemus, whose CPCs are linked to this one: those of the local
    /// network, or of the Internet too, the router asked to let them in.
    LinkHost { port: u16, internet: bool },
    /// Join the bemu that waits at that address, or, with none, on the local network.
    LinkJoin(String),
    /// Leave the other bemus.
    LinkLeave,
    /// Write to `file` what the command `id` saves of a window: the window gives it.
    SaveFrom {
        view: View,
        id: &'static str,
        file: PathBuf,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_input::joystick::JoystickState;

    /// Machine > Joystick > None is no joystick: not the host's, as it was.
    #[test]
    fn autofire_presses_again_what_is_held() {
        let held = JoystickState { fire: [true, true, true], ..JoystickState::default() };
        let both = Joysticks { joy0: held, joy1: held, ..Default::default() };
        let settings = HostSettings { autofire: [true, false], autofire_frames: 2, ..Default::default() };
        let fires: Vec<bool> = (0..6).map(|frame| settings.autofire(both, frame * 79_872).joy0.fire[0]).collect();
        assert_eq!(fires, [true, true, false, false, true, true]);
        let up = settings.autofire(both, 2 * 79_872);
        assert_eq!((up.joy0.fire, up.joy1), ([false, false, true], held));
    }

    #[test]
    fn each_joystick_reads_its_source() {
        let pressed = |fire| JoystickState { fire: [fire, false, false], ..JoystickState::default() };
        let host = Joysticks { joy0: pressed(true), joy1: pressed(true), ..Default::default() };
        let idle = Joysticks::default();
        let mut settings = HostSettings::default();
        assert_eq!(settings.joysticks(host, idle), host, "the host's by default");
        settings.joystick_1 = JoystickSource::None;
        let more = [pressed(true), pressed(false)];
        assert_eq!(settings.joysticks(host, idle), Joysticks { joy0: pressed(false), more, ..host }, "it goes to a MultiPlay");
        // not the simulated window's either
        assert_eq!(settings.joysticks(idle, host), idle);
        settings.joystick_2 = JoystickSource::Simulated;
        assert_eq!(settings.joysticks(idle, host), Joysticks { joy1: pressed(true), ..idle });
        // the host's joystick 1: the window drives it while it is used, none set to Simulated
        let settings = HostSettings::default();
        assert_eq!(settings.joysticks(idle, host).joy0, pressed(true));
        assert_eq!(settings.joysticks(idle, host).joy1, pressed(false));
    }
}
