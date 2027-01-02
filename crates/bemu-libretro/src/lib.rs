//! bemu as a libretro core: the machine is `bemu::machine`, this only speaks the libretro C API.

use bemu::frame::FRAME_T_STATES;
use bemu::keyboard::{CpcKey, KeyboardLayout};
use bemu::machine::{groups_to_choose, Config, Input, Machine, JOY_DOWN, JOY_FIRE1, JOY_FIRE2, JOY_LEFT, JOY_RIGHT, JOY_UP};
use bemu::psg::AudioConfig;
use libretro_sys::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_uint, c_void, CStr};

const RATE: u32 = bemu::psg::OUTPUT_RATE_HZ;
const WIDTH: u32 = 768;
const HEIGHT: u32 = 272;

#[derive(Default)]
struct Core {
    env: Option<EnvironmentFn>,
    video: Option<VideoRefreshFn>,
    audio: Option<AudioSampleBatchFn>,
    poll: Option<InputPollFn>,
    input: Option<InputStateFn>,
    machine: Option<Machine>,
    /// The CRO loaded (its name and bytes) and the group in the machine, when it has several.
    cro: Option<(String, Vec<u8>, usize)>,
    keys: Input,
    /// The CPC keys each key of the frontend's keyboard holds, by its code: the character it comes
    /// up with may be another (Shift released first).
    held: std::collections::BTreeMap<c_uint, Vec<CpcKey>>,
    picture: Vec<u32>,
    size: (u32, u32),
    /// The device the frontend plugged in port 1 (`retro_set_controller_port_device`).
    device: c_uint,
}

impl Core {
    /// The key `code` of the frontend's keyboard holds `keys` (none: it is up), instead of those
    /// it held.
    fn hold(&mut self, code: c_uint, keys: Vec<CpcKey>) {
        let press = |key: &CpcKey, down| {
            let (line, bit) = key.matrix_position();
            self.keys.key(line * 8 + bit, down);
        };
        let before = self.held.insert(code, keys).unwrap_or_default();
        before.iter().for_each(|key| press(key, false));
        self.held.values().flatten().for_each(|key| press(key, true));
    }
}

/// libretro.h's RETRO_DEVICE_SUBCLASS: a kind of `base` device, numbered `id`.
const fn subclass(base: c_uint, id: c_uint) -> c_uint {
    ((id + 1) << DEVICE_TYPE_SHIFT) | base
}
const KEMPSTON: c_uint = subclass(DEVICE_MOUSE, 0);
const AMX: c_uint = subclass(DEVICE_MOUSE, 1);
const GUNSTICK: c_uint = subclass(DEVICE_LIGHTGUN, 0);
// the light gun's place on the screen, newer than libretro-sys
const DEVICE_ID_LIGHTGUN_SCREEN_X: c_uint = 13;
const DEVICE_ID_LIGHTGUN_SCREEN_Y: c_uint = 14;
const DEVICE_ID_LIGHTGUN_IS_OFFSCREEN: c_uint = 15;

/// The frontend keeps pointers to what a core declares (its controllers, its buttons' names):
/// static tables of them.
struct Declared<T>(T);
// SAFETY: read-only tables of pointers to static strings
unsafe impl<T> Sync for Declared<T> {}

/// What can be plugged in port 1, as the frontend's menu offers it: the joystick, or what
/// takes its place on the CPC (a mouse, the light gun).
static CONTROLLERS: Declared<[ControllerDescription; 4]> = Declared([
    ControllerDescription { desc: c"Joystick".as_ptr(), id: DEVICE_JOYPAD },
    ControllerDescription { desc: c"Kempston mouse".as_ptr(), id: KEMPSTON },
    ControllerDescription { desc: c"AMX mouse".as_ptr(), id: AMX },
    ControllerDescription { desc: c"Gunstick (light gun)".as_ptr(), id: GUNSTICK },
]);
/// Port 2 is the second joystick.
static PORTS: Declared<[ControllerInfo; 3]> = Declared([
    ControllerInfo { types: CONTROLLERS.0.as_ptr(), num_types: CONTROLLERS.0.len() as c_uint },
    ControllerInfo { types: CONTROLLERS.0.as_ptr(), num_types: 1 },
    ControllerInfo { types: std::ptr::null(), num_types: 0 },
]);

/// What the buttons do, for the frontend's controls menu.
static DESCRIPTORS: Declared<[InputDescriptor; 14]> = {
    const fn joypad(port: c_uint, id: c_uint, description: &'static CStr) -> InputDescriptor {
        InputDescriptor { port, device: DEVICE_JOYPAD, index: 0, id, description: description.as_ptr() }
    }
    Declared([
        joypad(0, DEVICE_ID_JOYPAD_UP, c"Up"),
        joypad(0, DEVICE_ID_JOYPAD_DOWN, c"Down"),
        joypad(0, DEVICE_ID_JOYPAD_LEFT, c"Left"),
        joypad(0, DEVICE_ID_JOYPAD_RIGHT, c"Right"),
        joypad(0, DEVICE_ID_JOYPAD_B, c"Fire 2 (the main button)"),
        joypad(0, DEVICE_ID_JOYPAD_A, c"Fire 1"),
        joypad(1, DEVICE_ID_JOYPAD_UP, c"Up"),
        joypad(1, DEVICE_ID_JOYPAD_DOWN, c"Down"),
        joypad(1, DEVICE_ID_JOYPAD_LEFT, c"Left"),
        joypad(1, DEVICE_ID_JOYPAD_RIGHT, c"Right"),
        joypad(1, DEVICE_ID_JOYPAD_B, c"Fire 2 (the main button)"),
        joypad(1, DEVICE_ID_JOYPAD_A, c"Fire 1"),
        InputDescriptor { port: 0, device: DEVICE_LIGHTGUN, index: 0, id: DEVICE_ID_LIGHTGUN_TRIGGER, description: c"Gunstick trigger".as_ptr() },
        InputDescriptor { port: 0, device: 0, index: 0, id: 0, description: std::ptr::null() },
    ])
};

/// The core options: (key, description and values) of ENVIRONMENT_SET_VARIABLES.
const OPTIONS: [(&CStr, &CStr); 7] = [
    (c"bemu_model", c"Model; 6128|464|664|6128plus|464plus|gx4000"),
    (c"bemu_crtc", c"CRTC (1 is a 1A); auto|0|1|1B|2|3|4"),
    (c"bemu_language", c"Language (ROMs and keyboard); en|fr"),
    (c"bemu_autorun", c"Autorun the disc or tape; enabled|disabled"),
    (c"bemu_mouse", c"Mouse (Kempston: expansion port; AMX, Gunstick: joystick port); none|kempston|amx|gunstick"),
    (c"bemu_precision", c"Precision (auto: what ga gives, faster; ga: every tick of the Gate Array; nop: the picture a character at a time); auto|ga|nop"),
    (c"bemu_cro_group", c"Group of a CRO (one of its cartridges or sets of ROMs, in its order); 1|2|3|4|5|6|7|8|9|10|11|12|13|14|15|16|17|18|19|20|21|22|23|24"),
];

/// The value of the option `key`, as the frontend holds it.
fn option(env: Option<EnvironmentFn>, key: &CStr) -> Option<String> {
    let mut var = Variable { key: key.as_ptr(), value: std::ptr::null() };
    let found = env.is_some_and(|env| unsafe { env(ENVIRONMENT_GET_VARIABLE, &mut var as *mut _ as *mut c_void) });
    (found && !var.value.is_null()).then(|| unsafe { CStr::from_ptr(var.value) }.to_string_lossy().into_owned())
}

/// The rank, in a CRO, of the group the option asks.
fn group_asked(env: Option<EnvironmentFn>) -> usize {
    option(env, OPTIONS[6].0).and_then(|rank| rank.parse::<usize>().ok()).unwrap_or(1).saturating_sub(1)
}

/// The group `rank` of the CRO `name` (`bytes`) in `machine`, told on the frontend's screen with the
/// number of the others (the last one when there are not as many). False: it does not start.
fn load_group(env: Option<EnvironmentFn>, machine: &mut Machine, name: &str, bytes: &[u8], rank: usize) -> bool {
    let groups = groups_to_choose(name, bytes);
    let Some((told, what)) = groups.get(rank).or(groups.last()) else { return false };
    let text = format!("Group {} of {}: {what} (core option)", (rank + 1).min(groups.len()), groups.len());
    if let (Some(env), Ok(text)) = (env, std::ffi::CString::new(text)) {
        let mut message = Message { msg: text.as_ptr(), frames: 250 };
        unsafe { env(ENVIRONMENT_SET_MESSAGE, &mut message as *mut _ as *mut c_void) };
    }
    machine.load(&format!("{name}#{told}"), bytes.to_vec()).is_ok()
}

/// The settings the frontend holds, over the defaults; a mouse or the light gun plugged in port 1
/// (`device`) over the mouse option.
fn settings(env: Option<EnvironmentFn>, device: c_uint) -> Config {
    let get = |key: &CStr| option(env, key);
    let mut config = Config::default();
    config.display = "raw".into(); // the frontend's shaders draw the monitor
    config.model = get(OPTIONS[0].0).unwrap_or(config.model);
    config.crtc = get(OPTIONS[1].0).and_then(|crtc| crtc.parse().ok());
    config.language = get(OPTIONS[2].0).unwrap_or(config.language);
    config.autorun = get(OPTIONS[3].0).is_none_or(|v| v == "enabled");
    config.precision = get(OPTIONS[5].0).unwrap_or(config.precision);
    config.mouse = match device {
        KEMPSTON | DEVICE_MOUSE => "kempston".into(),
        AMX => "amx".into(),
        GUNSTICK | DEVICE_LIGHTGUN => "gunstick".into(),
        _ => get(OPTIONS[4].0).unwrap_or(config.mouse),
    };
    config
}

/// The frontend's light gun to `keys`: where it points on the screen (-0x7fff to 0x7fff across
/// it), its trigger.
fn light_gun(keys: &Input, state: impl Fn(c_uint) -> i16) {
    let on = |v: i16| (f32::from(v) + 32767.0) / 65534.0;
    let at = (state(DEVICE_ID_LIGHTGUN_IS_OFFSCREEN) == 0)
        .then(|| (on(state(DEVICE_ID_LIGHTGUN_SCREEN_X)), on(state(DEVICE_ID_LIGHTGUN_SCREEN_Y))));
    keys.mouse_at(at, [state(DEVICE_ID_LIGHTGUN_TRIGGER) != 0, false, false]);
}

/// The frontend's mouse to `keys`, the picture being `size`: its moves (RETRO_DEVICE_MOUSE, in
/// the picture's pixels) and buttons for a mouse, where it points (RETRO_DEVICE_POINTER, -0x7fff
/// to 0x7fff across the picture) for the gun. `state(device, id)` reads the frontend's input.
fn mouse(keys: &Input, state: impl Fn(c_uint, c_uint) -> i16, size: (u32, u32)) {
    // no picture yet: the core's
    let (width, height) = if size.0 == 0 || size.1 == 0 { (WIDTH, HEIGHT) } else { size };
    let (width, height) = (width as f32, height as f32);
    keys.mouse_moved(
        f32::from(state(DEVICE_MOUSE, DEVICE_ID_MOUSE_X)) / width,
        f32::from(state(DEVICE_MOUSE, DEVICE_ID_MOUSE_Y)) / height,
    );
    let held = |id| state(DEVICE_MOUSE, id) != 0;
    let buttons = [held(DEVICE_ID_MOUSE_LEFT), held(DEVICE_ID_MOUSE_RIGHT), held(DEVICE_ID_MOUSE_MIDDLE)];
    // off the picture, the frontends report -0x8000
    let on = |v: i16| (f32::from(v) + 32767.0) / 65534.0;
    let (x, y) = (state(DEVICE_POINTER, DEVICE_ID_POINTER_X), state(DEVICE_POINTER, DEVICE_ID_POINTER_Y));
    let at = (x > -32767 && x < 32767 && y > -32767 && y < 32767).then(|| (on(x), on(y)));
    keys.mouse_at(at, buttons);
}

// libretro calls a core from one thread
thread_local!(static CORE: RefCell<Core> = RefCell::new(Core::default()));
fn core<T>(f: impl FnOnce(&mut Core) -> T) -> T {
    CORE.with(|core| f(&mut core.borrow_mut()))
}

#[no_mangle] pub extern "C" fn retro_api_version() -> c_uint { API_VERSION }
#[no_mangle] pub extern "C" fn retro_init() {}
#[no_mangle] pub extern "C" fn retro_deinit() { core(|c| c.machine = None) }
#[no_mangle] pub extern "C" fn retro_set_audio_sample(_: AudioSampleFn) {}
/// Port 1's device chosen in the frontend's menu: a mouse or the light gun is plugged at once.
#[no_mangle]
pub extern "C" fn retro_set_controller_port_device(port: c_uint, device: c_uint) {
    if port != 0 {
        return;
    }
    core(|c| {
        c.device = device;
        let config = settings(c.env, device);
        if let Some(machine) = c.machine.as_mut() {
            let _ = machine.configure(config);
        }
    })
}
#[no_mangle] pub extern "C" fn retro_set_video_refresh(f: VideoRefreshFn) { core(|c| c.video = Some(f)) }
#[no_mangle] pub extern "C" fn retro_set_audio_sample_batch(f: AudioSampleBatchFn) { core(|c| c.audio = Some(f)) }
#[no_mangle] pub extern "C" fn retro_set_input_poll(f: InputPollFn) { core(|c| c.poll = Some(f)) }
#[no_mangle] pub extern "C" fn retro_set_input_state(f: InputStateFn) { core(|c| c.input = Some(f)) }
#[no_mangle] pub extern "C" fn retro_set_environment(f: EnvironmentFn) {
    let mut variables: Vec<Variable> = OPTIONS.iter().map(|(key, text)| Variable { key: key.as_ptr(), value: text.as_ptr() }).collect();
    variables.push(Variable { key: std::ptr::null(), value: std::ptr::null() });
    unsafe {
        f(ENVIRONMENT_SET_VARIABLES, variables.as_mut_ptr() as *mut c_void);
        f(ENVIRONMENT_SET_CONTROLLER_INFO, PORTS.0.as_ptr() as *mut c_void);
    }
    core(|c| c.env = Some(f))
}

#[no_mangle]
pub unsafe extern "C" fn retro_get_system_info(info: *mut SystemInfo) {
    *info = SystemInfo {
        library_name: c"bemu".as_ptr(),
        library_version: bemu::version::NAME_C.as_ptr(),
        valid_extensions: c"dsk|hfe|cdt|tzx|wav|voc|cpr|xpr|cro|sna|zip|7z|bin|bas".as_ptr(),
        need_fullpath: false,
        block_extract: false,
    };
}

#[no_mangle]
pub unsafe extern "C" fn retro_get_system_av_info(info: *mut SystemAvInfo) {
    *info = SystemAvInfo {
        geometry: GameGeometry { base_width: WIDTH, base_height: HEIGHT, max_width: WIDTH, max_height: HEIGHT, aspect_ratio: 4.0 / 3.0 },
        timing: SystemTiming { fps: 4_000_000.0 / FRAME_T_STATES as f64, sample_rate: RATE as f64 },
    };
}

/// A key of the frontend's keyboard: its character (symbolic) or, for the others, its RETROK code.
unsafe extern "C" fn key_event(down: bool, code: c_uint, character: u32, _: u16) {
    let keys = match (char::from_u32(character).filter(|c| !c.is_control()), code) {
        (Some(c), _) => core(|core| core.machine.as_ref().map(|m| m.motherboard.keyboard_layout()))
            .unwrap_or(KeyboardLayout::Uk)
            .keys_of_char(c)
            .unwrap_or_default(),
        (_, 8 | 127) => vec![CpcKey::Del],
        (_, 9) => vec![CpcKey::Tab],
        (_, 13) => vec![CpcKey::Return],
        (_, 27) => vec![CpcKey::Esc],
        (_, 32) => vec![CpcKey::Space],
        (_, 273) => vec![CpcKey::CursorUp],
        (_, 274) => vec![CpcKey::CursorDown],
        (_, 275) => vec![CpcKey::CursorRight],
        (_, 276) => vec![CpcKey::CursorLeft],
        (_, 303 | 304) => vec![CpcKey::Shift],
        (_, 305 | 306) => vec![CpcKey::Control],
        _ => vec![],
    };
    core(|c| c.hold(code, if down { keys } else { vec![] }));
}

#[no_mangle]
pub unsafe extern "C" fn retro_load_game(game: *const GameInfo) -> bool {
    let game = &*game;
    let name = std::ffi::CStr::from_ptr(game.path).to_string_lossy().rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
    let bytes = std::slice::from_raw_parts(game.data as *const u8, game.size).to_vec();
    core(|c| {
        let mut format = PixelFormat::ARGB8888;
        let mut keyboard = KeyboardCallback { callback: key_event };
        if let Some(env) = c.env {
            env(ENVIRONMENT_SET_PIXEL_FORMAT, &mut format as *mut _ as *mut c_void);
            env(ENVIRONMENT_SET_KEYBOARD_CALLBACK, &mut keyboard as *mut _ as *mut c_void);
            env(ENVIRONMENT_SET_INPUT_DESCRIPTORS, DESCRIPTORS.0.as_ptr() as *mut c_void);
        }
        let Ok(mut machine) = Machine::new(settings(c.env, c.device), std::env::temp_dir()) else { return false };
        machine.set_audio(Some(AudioConfig { sample_rate: RATE, stereo: true, dc_filter: true }));
        let loaded = if groups_to_choose(&name, &bytes).is_empty() {
            c.cro = None;
            machine.load(&name, bytes).is_ok()
        } else {
            let rank = group_asked(c.env);
            let loaded = load_group(c.env, &mut machine, &name, &bytes, rank);
            c.cro = Some((name, bytes, rank));
            loaded
        };
        c.machine = Some(machine);
        loaded
    })
}

#[no_mangle] pub extern "C" fn retro_unload_game() { core(|c| c.machine = None) }
#[no_mangle] pub extern "C" fn retro_reset() { core(|c| { c.machine.as_mut().map(|m| m.reset()); }) }
#[no_mangle] pub extern "C" fn retro_get_region() -> c_uint { 1 }
#[no_mangle] pub extern "C" fn retro_cheat_reset() {}
#[no_mangle] pub extern "C" fn retro_cheat_set(_: c_uint, _: bool, _: *const c_char) {}
#[no_mangle] pub extern "C" fn retro_get_memory_data(_: c_uint) -> *mut c_void { std::ptr::null_mut() }
#[no_mangle] pub extern "C" fn retro_get_memory_size(_: c_uint) -> usize { 0 }
#[no_mangle] pub extern "C" fn retro_load_game_special(_: c_uint, _: *const GameInfo, _: usize) -> bool { false }

#[no_mangle]
pub extern "C" fn retro_run() {
    // the frontend's key events (key_event) come while it polls: not inside the borrow of the core
    if let Some(poll) = core(|c| c.poll) {
        unsafe { poll() };
    }
    core(|c| {
        let (Some(input), Some(video), Some(audio)) = (c.input, c.video, c.audio) else { return };
        let Some(machine) = c.machine.as_mut() else { return };
        let mut changed = false;
        if c.env.is_some_and(|env| unsafe { env(ENVIRONMENT_GET_VARIABLE_UPDATE, &mut changed as *mut _ as *mut c_void) }) && changed {
            let _ = machine.configure(settings(c.env, c.device)); // a new machine when the hardware changes
            let asked = group_asked(c.env);
            if let Some((name, bytes, rank)) = c.cro.as_mut().filter(|(_, _, rank)| *rank != asked) {
                *rank = asked;
                load_group(c.env, machine, name, bytes, asked);
            }
        }
        // B, the main button, is Fire 2 (bit 4): the one of a one-button joystick (pin 6)
        for player in 0..2 {
            let held = |id| unsafe { input(player, DEVICE_JOYPAD, 0, id) != 0 };
            c.keys.joystick(
                player as usize,
                [(DEVICE_ID_JOYPAD_UP, JOY_UP), (DEVICE_ID_JOYPAD_DOWN, JOY_DOWN), (DEVICE_ID_JOYPAD_LEFT, JOY_LEFT),
                 (DEVICE_ID_JOYPAD_RIGHT, JOY_RIGHT), (DEVICE_ID_JOYPAD_B, JOY_FIRE2), (DEVICE_ID_JOYPAD_A, JOY_FIRE1)]
                    .iter().filter(|(id, _)| held(*id)).fold(0, |bits, (_, bit)| bits | bit),
            );
        }
        if c.device == GUNSTICK || c.device == DEVICE_LIGHTGUN {
            light_gun(&c.keys, |id| unsafe { input(0, DEVICE_LIGHTGUN, 0, id) });
        } else {
            mouse(&c.keys, |device, id| unsafe { input(0, device, 0, id) }, c.size);
        }
        if let Some(picture) = machine.run_frame(&c.keys) {
            c.size = picture.dimensions();
            c.picture = picture.pixels().map(|p| u32::from_be_bytes([0, p[0], p[1], p[2]])).collect();
        }
        let sound: Vec<i16> = machine.take_audio().iter().map(|s| (s * 32767.0) as i16).collect();
        unsafe {
            video(c.picture.as_ptr() as *const c_void, c.size.0, c.size.1, c.size.0 as usize * 4);
            audio(sound.as_ptr(), sound.len() / 2);
        }
    })
}

fn state(c: &Core) -> Vec<u8> {
    c.machine.as_ref().and_then(|m| bemu::snapshot::save_sna_bytes(&m.motherboard).ok()).unwrap_or_default()
}
#[no_mangle] pub extern "C" fn retro_serialize_size() -> usize { core(|c| state(c).len()) }

#[no_mangle]
pub unsafe extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    let sna = core(|c| state(c));
    (sna.len() <= size).then(|| std::ptr::copy_nonoverlapping(sna.as_ptr(), data as *mut u8, sna.len())).is_some()
}

#[no_mangle]
pub unsafe extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    let sna = std::slice::from_raw_parts(data as *const u8, size);
    core(|c| c.machine.as_mut().is_some_and(|m| bemu::snapshot::load_sna_bytes(&mut m.motherboard, sna).is_ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local!(static SEEN: Cell<(u32, u32, usize, usize)> = Cell::new((0, 0, 0, 0)));

    unsafe extern "C" fn env(_: c_uint, _: *mut c_void) -> bool { false }
    unsafe extern "C" fn video(_: *const c_void, w: c_uint, h: c_uint, _: usize) { SEEN.with(|s| s.set((w, h, s.get().2, s.get().3))) }
    unsafe extern "C" fn audio(_: *const i16, frames: usize) -> usize { SEEN.with(|s| s.set((s.get().0, s.get().1, frames, s.get().3 + 1))); frames }
    unsafe extern "C" fn poll() {}
    unsafe extern "C" fn input(_: c_uint, _: c_uint, _: c_uint, _: c_uint) -> i16 { 0 }

    /// `body` on a thread with a larger stack: unoptimised, a machine is built through big values
    /// on the stack, more than a test thread's 2 MB (an optimised build does not need it).
    pub(super) fn with_stack(body: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new().stack_size(64 << 20).spawn(body).unwrap().join().unwrap();
    }

    #[test]
    fn a_snapshot_runs_and_comes_back_through_the_save_state() {
        with_stack(a_snapshot_runs_and_comes_back);
    }

    fn a_snapshot_runs_and_comes_back() {
        let sna = bemu::snapshot::save_sna_bytes(&Machine::new(Config::default(), std::env::temp_dir()).unwrap().motherboard).unwrap();
        retro_set_environment(env);
        retro_set_video_refresh(video);
        retro_set_audio_sample_batch(audio);
        retro_set_input_poll(poll);
        retro_set_input_state(input);
        let path = c"/games/start.sna";
        let game = GameInfo { path: path.as_ptr(), data: sna.as_ptr() as *const c_void, size: sna.len(), meta: std::ptr::null() };
        assert!(unsafe { retro_load_game(&game) });
        for _ in 0..100 {
            retro_run();
        }
        let (w, h, frames, calls) = SEEN.with(Cell::get);
        assert_eq!((w, h, calls), (WIDTH, HEIGHT, 100));
        let expected = f64::from(RATE) * FRAME_T_STATES as f64 / 4_000_000.0;
        assert!((frames as f64 - expected).abs() <= 2.0, "{frames} sound frames of 1/50 s");
        let mut saved = vec![0u8; retro_serialize_size()];
        assert!(unsafe { retro_serialize(saved.as_mut_ptr() as *mut c_void, saved.len()) });
        assert!(unsafe { retro_unserialize(saved.as_ptr() as *const c_void, saved.len()) });
        unsafe { key_event(true, 0, 'a' as u32, 0) };
        retro_run();
    }
}

#[cfg(test)]
mod cro_tests {
    use super::*;
    use bemu::roms::cro::{Cro, Group, Rom, RomKind};

    #[test]
    fn the_group_asked_is_in_the_machine() {
        super::tests::with_stack(|| {
            let group = |number: u32| {
                let mut group = Group::new(number, "Game");
                group.roms = vec![Rom::new(RomKind::Bankable, 0, 0, "page 0", vec![0; 0x4000])];
                group
            };
            let cro = Cro::from(vec![group(2), group(5)]).to_bytes();
            let mut machine = Machine::new(Config::default(), std::env::temp_dir()).unwrap();
            for (rank, number) in [(0, 2), (1, 5), (23, 5)] {
                assert!(load_group(None, &mut machine, "games.cro", &cro, rank));
                let there = machine.motherboard.cartridge().and_then(|cartridge| cartridge.group());
                assert_eq!(there.map(|group| group.number), Some(number));
            }
        });
    }
}

#[cfg(test)]
mod mouse_tests {
    use super::*;

    #[test]
    fn the_frontends_mouse_is_measured_on_the_picture() {
        super::tests::with_stack(the_frontends_mouse_is_measured);
    }

    fn the_frontends_mouse_is_measured() {
        let keys = Input::default();
        // 20 pixels right on a 768 pixels wide picture, the left button, the pointer at its centre
        let state = |device, id| match (device, id) {
            (DEVICE_MOUSE, DEVICE_ID_MOUSE_X) => 20,
            (DEVICE_MOUSE, DEVICE_ID_MOUSE_LEFT) => 1,
            _ => 0,
        };
        mouse(&keys, state, (WIDTH, HEIGHT));
        let mut machine = Machine::new(Config { mouse: "kempston".into(), ..Config::default() }, std::env::temp_dir()).unwrap();
        machine.run_frame(&keys);
        let port = machine.motherboard.expansion_port().unwrap();
        let kempston = port.device::<bemu::mice::KempstonMouse>().unwrap();
        assert_eq!((kempston.x(), kempston.buttons()), (10, 0xfe), "10 mode 1 pixels, the left button");

        // off the picture
        mouse(&keys, |device, _| if device == DEVICE_POINTER { -0x8000 } else { 0 }, (WIDTH, HEIGHT));
        let mut machine = Machine::new(Config { mouse: "gunstick".into(), ..Config::default() }, std::env::temp_dir()).unwrap();
        machine.run_frame(&keys);
        let gun = machine.motherboard.joystick_port().unwrap().as_any().downcast_ref::<bemu::mice::Gunstick>().unwrap();
        assert_eq!(gun.aim((768, 272)), None);
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    fn the_device_plugged_in_port_1_is_the_mouse() {
        assert_eq!(settings(None, DEVICE_JOYPAD).mouse, "none", "the joystick: the option's");
        assert_eq!(settings(None, KEMPSTON).mouse, "kempston");
        assert_eq!(settings(None, AMX).mouse, "amx");
        assert_eq!(settings(None, GUNSTICK).mouse, "gunstick");
        let ids: Vec<c_uint> = CONTROLLERS.0.iter().map(|c| c.id).collect();
        assert_eq!(ids, [DEVICE_JOYPAD, 0x102, 0x202, 0x104], "RETRO_DEVICE_SUBCLASS's numbers");
        assert_eq!(PORTS.0[1].num_types, 1, "port 2: the joystick alone");
        assert!(PORTS.0[2].types.is_null(), "the list of ports ends");
        assert!(DESCRIPTORS.0.last().unwrap().description.is_null(), "the list of buttons ends");
    }

    /// A key comes up whatever character the frontend gives it then, another of the same CPC key
    /// staying down.
    #[test]
    fn a_key_released_is_up_whatever_its_character() {
        let mut core = Core::default();
        let held = |core: &Core| core.keys.keys_held();
        core.hold(303, vec![CpcKey::Shift]);
        core.hold(97, vec![CpcKey::Shift, CpcKey::A]);
        core.hold(303, vec![]);
        assert_eq!(held(&core), 2);
        core.hold(97, vec![]);
        assert_eq!(held(&core), 0);
    }

    #[test]
    fn the_frontends_light_gun_aims_the_gunstick() {
        super::tests::with_stack(the_light_gun_aims);
    }

    fn the_light_gun_aims() {
        let keys = Input::default();
        // the screen's centre, the trigger pulled
        light_gun(&keys, |id| if id == DEVICE_ID_LIGHTGUN_TRIGGER { 1 } else { 0 });
        let mut machine = Machine::new(Config { mouse: "gunstick".into(), ..Config::default() }, std::env::temp_dir()).unwrap();
        machine.run_frame(&keys);
        let gun = machine.motherboard.joystick_port().unwrap();
        assert_eq!(gun.line(0xff, 0) & 0x10, 0, "the trigger");
        let gunstick = gun.as_any().downcast_ref::<bemu::mice::Gunstick>().unwrap();
        assert_eq!(gunstick.aim((768, 272)), Some((384, 136)));
        // off the screen
        light_gun(&keys, |id| if id == DEVICE_ID_LIGHTGUN_IS_OFFSCREEN { 1 } else { 0 });
        machine.run_frame(&keys);
        let gun = machine.motherboard.joystick_port().unwrap().as_any().downcast_ref::<bemu::mice::Gunstick>().unwrap();
        assert_eq!(gun.aim((768, 272)), None);
    }
}
