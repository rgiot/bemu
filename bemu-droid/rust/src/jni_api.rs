//! The functions of `org.bemu.droid.Native` (Kotlin `external fun`s).
//!
//! An emulator is a handle (a `Long` for Kotlin): its emulation thread's command channel and the
//! touch input it reads. Calls that answer (`load`, `configure`) wait for the thread.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, Once};
use std::sync::TryLockError;

use jni::objects::{JByteArray, JByteBuffer, JObject, JString};
use jni::sys::{jboolean, jfloat, jint, jlong, jobject, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use ndk::native_window::NativeWindow;

use crate::Config;
use crate::catalogues::Catalogues;
use crate::film;
use crate::{Hurry, Input};
use crate::runner::{self, Command};

/// The online catalogues, one client and one instance of each, created when first used.
static CATALOGUES: std::sync::LazyLock<Catalogues> = std::sync::LazyLock::new(Catalogues::default);

fn jbytes(env: &mut JNIEnv, bytes: &[u8]) -> jobject {
    env.byte_array_from_slice(bytes).map(JByteArray::into_raw).unwrap_or(std::ptr::null_mut())
}

/// `catalogueFields(catalogue): String` — the form of a catalogue (`demozoo`, `pouet`, `power`,
/// `rulez`) as JSON: `{"name", "fields": [{"key","label","kind":"text"|"choice","choices":
/// [{"value","label"}]}], "secret": null | {"name","what","help_url","set"}}`.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_catalogueFields(
    mut env: JNIEnv,
    _this: JObject,
    catalogue: JString,
) -> jni::sys::jstring {
    let catalogue = string(&mut env, &catalogue);
    jstring(&mut env, &CATALOGUES.fields(&catalogue))
}

/// `catalogueSearch(catalogue, queryJson, page): String` — page `page` (from 0) of the
/// productions found, as JSON `{"entries":[{"id","title","authors","kind","date"}], "number",
/// "more", "total"}`, or `{"error":...}`. The query: `{"text": "...", "fields": {"key": "value"}}`.
/// Blocks (the network).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_catalogueSearch(
    mut env: JNIEnv,
    _this: JObject,
    catalogue: JString,
    query: JString,
    page: jint,
) -> jni::sys::jstring {
    let catalogue = string(&mut env, &catalogue);
    let query = string(&mut env, &query);
    let json = CATALOGUES.search(&catalogue, &query, page.max(0) as usize);
    jstring(&mut env, &json)
}

/// `catalogueSheet(catalogue, id): String` — the sheet of a production as JSON `{"title",
/// "authors":[], "date", "kind", "platforms":[], "description", "screenshot": null | url,
/// "links":[{"label","url"}]}`, or `{"error":...}`. Blocks.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_catalogueSheet(
    mut env: JNIEnv,
    _this: JObject,
    catalogue: JString,
    id: JString,
) -> jni::sys::jstring {
    let catalogue = string(&mut env, &catalogue);
    let id = string(&mut env, &id);
    jstring(&mut env, &CATALOGUES.sheet(&catalogue, &id))
}

/// `catalogueResolve(catalogue, label, url): String` — what the link gives, as JSON:
/// `{"type":"file","name","token"}`, `{"type":"captcha","state","token"}` (the token is the
/// captcha's image), `{"type":"page","url"}` or `{"error":...}`. The bytes are fetched once with
/// `catalogueTake(token)`. Blocks.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_catalogueResolve(
    mut env: JNIEnv,
    _this: JObject,
    catalogue: JString,
    label: JString,
    url: JString,
) -> jni::sys::jstring {
    let catalogue = string(&mut env, &catalogue);
    let label = string(&mut env, &label);
    let url = string(&mut env, &url);
    jstring(&mut env, &CATALOGUES.resolve(&catalogue, &label, &url))
}

/// `catalogueAnswer(catalogue, state, answer): String` — the user's answer to a captcha; the
/// same result as `catalogueResolve` (another captcha when it was wrong). Blocks.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_catalogueAnswer(
    mut env: JNIEnv,
    _this: JObject,
    catalogue: JString,
    state: JString,
    answer: JString,
) -> jni::sys::jstring {
    let catalogue = string(&mut env, &catalogue);
    let state = string(&mut env, &state);
    let answer = string(&mut env, &answer);
    jstring(&mut env, &CATALOGUES.answer(&catalogue, &state, &answer))
}

/// `catalogueTake(token): byte[]` — the file or the captcha image kept under `token` (once; null
/// when it is gone).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_catalogueTake(
    mut env: JNIEnv,
    _this: JObject,
    token: jlong,
) -> jobject {
    match CATALOGUES.take(token as u64) {
        Some(bytes) => jbytes(&mut env, &bytes),
        None => std::ptr::null_mut(),
    }
}

/// `catalogueImage(catalogue, url): byte[]` — a picture (a screenshot); null when it cannot be
/// fetched. Blocks.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_catalogueImage(
    mut env: JNIEnv,
    _this: JObject,
    catalogue: JString,
    url: JString,
) -> jobject {
    let catalogue = string(&mut env, &catalogue);
    let url = string(&mut env, &url);
    match CATALOGUES.image(&catalogue, &url) {
        Ok(bytes) if !bytes.is_empty() => jbytes(&mut env, &bytes),
        Ok(_) => std::ptr::null_mut(),
        Err(e) => {
            log::warn!("{url}: {e}");
            std::ptr::null_mut()
        }
    }
}

/// `catalogueSetSecret(name, value): String?` — keeps a secret (the Demozoo API key, `demozoo`):
/// null, or why it could not be.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_catalogueSetSecret(
    mut env: JNIEnv,
    _this: JObject,
    name: JString,
    value: JString,
) -> jni::sys::jstring {
    let name = string(&mut env, &name);
    let value = string(&mut env, &value);
    match CATALOGUES.set_secret(&name, &value) {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => jstring(&mut env, &e),
    }
}


struct Handle {
    commands: Mutex<Sender<Command>>,
    input: Arc<Input>,
}

impl Handle {
    fn send(&self, command: Command) {
        if let Ok(commands) = self.commands.lock() {
            let _ = commands.send(command);
        }
    }
}

/// # Safety
/// `handle` comes from [`Java_org_bemu_droid_Native_create`] and was not destroyed.
unsafe fn handle<'a>(handle: jlong) -> Option<&'a Handle> {
    (handle as *const Handle).as_ref()
}

fn string(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(String::from).unwrap_or_default()
}

fn jstring(env: &mut JNIEnv, s: &str) -> jni::sys::jstring {
    env.new_string(s).map(JString::into_raw).unwrap_or(std::ptr::null_mut())
}

/// Latest performance snapshot; reading it does not wait for the emulation thread.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_diagnostics(
    mut env: JNIEnv,
    _this: JObject,
    raw_handle: jlong,
) -> jni::sys::jstring {
    let Some(handle) = (unsafe { handle(raw_handle) }) else {
        return jstring(&mut env, "Emulator unavailable");
    };
    match handle.input.diagnostics.try_lock() {
        Ok(report) if report.is_empty() => jstring(&mut env, "Collecting measurements..."),
        Ok(report) => jstring(&mut env, &report),
        Err(TryLockError::WouldBlock) => jstring(&mut env, "Updating measurements..."),
        Err(TryLockError::Poisoned(error)) => {
            log::error!("cannot read diagnostics: {error}");
            jstring(&mut env, "Diagnostics unavailable")
        }
    }
}

static INIT: Once = Once::new();

/// The logger, the Android context (AAudio through cpal), the system's certificates (the M4's
/// HTTPS, read by rustls-native-certs).
fn init(env: &mut JNIEnv, context: &JObject) {
    INIT.call_once(|| {
        android_logger::init_once(android_logger::Config::default().with_tag("bemu").with_max_level(log::LevelFilter::Info));
        std::panic::set_hook(Box::new(|info| log::error!("{info}")));
        if std::env::var_os("SSL_CERT_DIR").is_none() {
            std::env::set_var("SSL_CERT_DIR", "/system/etc/security/cacerts");
        }
        if let (Ok(vm), Ok(context)) = (env.get_java_vm(), env.new_global_ref(context)) {
            // kept for the process's life
            let context = Box::leak(Box::new(context));
            unsafe {
                ndk_context::initialize_android_context(vm.get_java_vm_pointer().cast(), context.as_obj().as_raw().cast());
            }
        }
    });
}

/// `create(context, settingsJson, sdFolder, stateFolder): Long` — 0 when the machine cannot be
/// built (see the log). The machine saved in `stateFolder` comes back if its settings are these.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_create(
    mut env: JNIEnv,
    _this: JObject,
    context: JObject,
    settings: JString,
    sd: JString,
    state: JString,
) -> jlong {
    init(&mut env, &context);
    let settings = string(&mut env, &settings);
    let sd = string(&mut env, &sd);
    let state = string(&mut env, &state);
    // the secrets (the Demozoo API key) live in the app's files folder, next to the state folder
    // (which is deleted on every fresh launch)
    if let Some(files) = PathBuf::from(&state).parent() {
        std::env::set_var("BEMU_CONFIG_DIR", files);
    }
    let config = match Config::from_json(&settings) {
        Ok(config) => config,
        Err(e) => {
            log::warn!("{e}: the defaults instead");
            Config::default()
        }
    };
    let input = Arc::new(Input::default());
    match runner::spawn(config, sd.into(), state.into(), Arc::clone(&input)) {
        Ok(commands) => Box::into_raw(Box::new(Handle {
            commands: Mutex::new(commands),
            input,
        })) as jlong,
        Err(e) => {
            log::error!("{e}");
            0
        }
    }
}

/// `destroy(handle)`: the emulation thread stops.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_destroy(_env: JNIEnv, _this: JObject, handle: jlong) {
    if handle != 0 {
        let handle = unsafe { Box::from_raw(handle as *mut Handle) };
        handle.send(Command::Quit);
    }
}

/// `setSurface(handle, surface?)`: drawn in `surface` (null: it is being destroyed; returns once
/// nothing draws in it any more).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_setSurface(mut env: JNIEnv, _this: JObject, handle: jlong, surface: JObject) {
    let Some(handle) = (unsafe { self::handle(handle) }) else { return };
    let window = if surface.is_null() {
        None
    } else {
        unsafe { NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) }
    };
    let (done, wait) = channel();
    handle.send(Command::Surface(window, done));
    let _ = wait.recv();
    let _ = &mut env;
}

/// `resize(handle, width, height)`: the surface's new size, in pixels.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_resize(_env: JNIEnv, _this: JObject, handle: jlong, width: jint, height: jint) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.send(Command::Resize(width.max(1) as u32, height.max(1) as u32));
    }
}

/// `pointer(handle, x, y, dx, dy, click)`: a finger on the surface at (`x`, `y`) its pixels, moved by
/// (`dx`, `dy`); `click`: a tap there. For the CPC's mouse or the Gunstick, if one is plugged.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_pointer(
    _env: JNIEnv,
    _this: JObject,
    handle: jlong,
    x: jni::sys::jfloat,
    y: jni::sys::jfloat,
    dx: jni::sys::jfloat,
    dy: jni::sys::jfloat,
    click: jboolean,
) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.input.touch((x, y), (dx, dy), click != JNI_FALSE);
    }
}

/// `pause(handle, paused)`: the app goes to the background (or comes back).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_pause(_env: JNIEnv, _this: JObject, handle: jlong, paused: jboolean) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.input.release_keys();
        handle.send(Command::Pause(paused != JNI_FALSE));
    }
}

/// `load(handle, name, bytes): String` — `"ok:"` and what autorun types, or `"error:"` and why; or
/// `"groups:"`, nothing loaded, and the groups of a CRO, a line each, what tells it, a
/// tab and what it is: `name#told` loads one.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_load(
    mut env: JNIEnv,
    _this: JObject,
    handle: jlong,
    name: JString,
    bytes: JByteArray,
) -> jni::sys::jstring {
    let Some(handle) = (unsafe { self::handle(handle) }) else {
        return jstring(&mut env, "error:no emulator");
    };
    let name = string(&mut env, &name);
    let bytes = env.convert_byte_array(&bytes).unwrap_or_default();
    let groups = bemu::machine::groups_to_choose(&name, &bytes);
    if !groups.is_empty() {
        let groups: Vec<_> = groups.iter().map(|(told, what)| format!("{told}\t{what}")).collect();
        return jstring(&mut env, &format!("groups:{}", groups.join("\n")));
    }
    let (reply, answer) = channel();
    handle.send(Command::Load(name, bytes, reply));
    let answer = match answer.recv() {
        Ok(Ok(typed)) => format!("ok:{}", typed.unwrap_or_default()),
        Ok(Err(e)) => format!("error:{e}"),
        Err(_) => "error:the emulator stopped".to_owned(),
    };
    jstring(&mut env, &answer)
}

/// What a call that changes the disc of drive A answers: `"ok:"` and what it names, or
/// `"error:"` and why.
fn disc_answer<T: std::fmt::Display>(answer: Result<Result<T, String>, std::sync::mpsc::RecvError>) -> String {
    match answer {
        Ok(Ok(name)) => format!("ok:{name}"),
        Ok(Err(e)) => format!("error:{e}"),
        Err(_) => "error:the emulator stopped".to_owned(),
    }
}

/// `insert(handle, name, bytes): String` — a disc put in drive A while the machine runs on:
/// `"ok:"` and the name of the disc now in the drive, or `"error:"` and why.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_insert(
    mut env: JNIEnv,
    _this: JObject,
    handle: jlong,
    name: JString,
    bytes: JByteArray,
) -> jni::sys::jstring {
    let Some(handle) = (unsafe { self::handle(handle) }) else {
        return jstring(&mut env, "error:no emulator");
    };
    let name = string(&mut env, &name);
    let bytes = env.convert_byte_array(&bytes).unwrap_or_default();
    let (reply, answer) = channel();
    handle.send(Command::Insert(name, bytes, reply));
    jstring(&mut env, &disc_answer(answer.recv()))
}

/// `changeDisc(handle, index): String` — the `index`th disc at hand put in drive A: as `insert`.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_changeDisc(mut env: JNIEnv, _this: JObject, handle: jlong, index: jint) -> jni::sys::jstring {
    let Some(handle) = (unsafe { self::handle(handle) }) else {
        return jstring(&mut env, "error:no emulator");
    };
    let (reply, answer) = channel();
    // (a negative index is no disc, not the first one)
    handle.send(Command::ChangeDisc(usize::try_from(index).unwrap_or(usize::MAX), reply));
    jstring(&mut env, &disc_answer(answer.recv()))
}

/// `turnDisc(handle): String` — the disc of drive A turned over: `"ok:"` and the side now up
/// (`A` or `B`), or `"error:"` and why.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_turnDisc(mut env: JNIEnv, _this: JObject, handle: jlong) -> jni::sys::jstring {
    let Some(handle) = (unsafe { self::handle(handle) }) else {
        return jstring(&mut env, "error:no emulator");
    };
    let (reply, answer) = channel();
    handle.send(Command::TurnDisc(reply));
    jstring(&mut env, &disc_answer(answer.recv()))
}

/// `machine(handle)`: the machine that runs, `{"model": "6128plus", "console": true}`.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_machine(mut env: JNIEnv, _this: JObject, handle: jlong) -> jni::sys::jstring {
    let answer = unsafe { self::handle(handle) }.and_then(|handle| {
        let (reply, answer) = channel();
        handle.send(Command::Machine(reply));
        answer.recv().ok()
    });
    jstring(&mut env, answer.as_deref().unwrap_or("{}"))
}

/// `discs(handle): String` — the discs at hand for drive A: `{"discs": [{"name", "in_drive"}],
/// "side": null | "A" | "B"}` (the side up of a disc that can be turned over).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_discs(mut env: JNIEnv, _this: JObject, handle: jlong) -> jni::sys::jstring {
    let answer = unsafe { self::handle(handle) }.and_then(|handle| {
        let (reply, answer) = channel();
        handle.send(Command::Discs(reply));
        answer.recv().ok()
    });
    jstring(&mut env, answer.as_deref().unwrap_or("{}"))
}

/// `reset(handle)`: switched off and on, its medium started again.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_reset(_env: JNIEnv, _this: JObject, handle: jlong) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.send(Command::Reset);
    }
}

/// `fast(handle, on)`: as fast as the phone can (at most 8 times a CPC), without sound.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_fast(_env: JNIEnv, _this: JObject, handle: jlong, on: jboolean) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.send(Command::Fast(on != JNI_FALSE));
    }
}

/// `hurry(handle, waits)`: what of the waits is skipped, run as [`Java_org_bemu_droid_Native_fast`]
/// does: 0 none, 1 the boot and the tapes, 2 the discs too.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_hurry(_env: JNIEnv, _this: JObject, handle: jlong, waits: jint) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.send(Command::Hurry(match waits {
            0 => Hurry::No,
            1 => Hurry::Start,
            _ => Hurry::Loads,
        }));
    }
}

/// `past(handle): float` — how many seconds the machine can go back, two minutes at most; 0: not yet.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_past(_env: JNIEnv, _this: JObject, handle: jlong) -> jfloat {
    let past = unsafe { self::handle(handle) }.and_then(|handle| {
        let (reply, answer) = channel();
        handle.send(Command::Past(reply));
        answer.recv().ok()
    });
    past.unwrap_or(0.0)
}

/// `goBack(handle, seconds): Boolean` — the machine as it was `seconds` before it was paused, its
/// picture shown; `false` when it cannot be.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_goBack(_env: JNIEnv, _this: JObject, handle: jlong, seconds: jfloat) -> jboolean {
    let done = unsafe { self::handle(handle) }.and_then(|handle| {
        let (reply, answer) = channel();
        handle.send(Command::GoBack(seconds, reply));
        answer.recv().ok()
    });
    jboolean::from(done.is_some_and(|result| result.is_ok()))
}

/// A film being made, the side of the app: its shots, and the one being encoded.
struct Filmed {
    shots: std::sync::mpsc::Receiver<film::Shot>,
    shot: Option<film::Shot>,
}

/// # Safety
/// `film` comes from `filmStart`, was not freed, and is used by one thread.
unsafe fn filmed<'a>(film: jlong) -> Option<&'a mut Filmed> {
    (film as *mut Filmed).as_mut()
}

/// `filmStart(handle): Long` — the machine is filmed from now on, until `filmStop` or the next film:
/// the film, to be freed by `filmFree`; 0 without an emulator.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_filmStart(_env: JNIEnv, _this: JObject, handle: jlong) -> jlong {
    let Some(handle) = (unsafe { self::handle(handle) }) else { return 0 };
    let (film, shots) = film::film();
    handle.send(Command::Film(Some(film)));
    Box::into_raw(Box::new(Filmed { shots, shot: None })) as jlong
}

/// `filmStop(handle)`: what was filmed is still to be taken.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_filmStop(_env: JNIEnv, _this: JObject, handle: jlong) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.send(Command::Film(None));
    }
}

/// `filmNext(film, millis): Long` — waits so long for the next shot: when it is in the film, in
/// microseconds; -1: the film is over; -2: nothing yet.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_filmNext(_env: JNIEnv, _this: JObject, film: jlong, millis: jint) -> jlong {
    let Some(film) = (unsafe { filmed(film) }) else { return -1 };
    match film::next(&film.shots, std::time::Duration::from_millis(millis.max(0) as u64)) {
        Ok(Some(shot)) => {
            let time = shot.time as jlong;
            film.shot = Some(shot);
            time
        }
        Ok(None) => -2,
        Err(()) => -1,
    }
}

/// `filmSound(film): byte[]` — the sound of the shot: 16 bits, stereo, 48 kHz.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_filmSound(mut env: JNIEnv, _this: JObject, film: jlong) -> jobject {
    let sound = unsafe { filmed(film) }.and_then(|film| film.shot.as_mut()).map(|shot| std::mem::take(&mut shot.sound));
    let bytes: Vec<u8> = sound.unwrap_or_default().iter().flat_map(|sample| sample.to_le_bytes()).collect();
    jbytes(&mut env, &bytes)
}

/// `filmHasPicture(film): Boolean` — whether the shot has a picture.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_filmHasPicture(_env: JNIEnv, _this: JObject, film: jlong) -> jboolean {
    jboolean::from(unsafe { filmed(film) }.and_then(|film| film.shot.as_ref()).is_some_and(|shot| shot.picture.is_some()))
}

/// `filmPaint(film, width, height, y, yLine, u, uLine, uPixel, v, vLine, vPixel)` — the picture of the
/// shot in the planes of an encoder (direct buffers, and their strides).
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_org_bemu_droid_Native_filmPaint(
    env: JNIEnv,
    _this: JObject,
    film: jlong,
    width: jint,
    height: jint,
    y: JByteBuffer,
    y_line: jint,
    u: JByteBuffer,
    u_line: jint,
    u_pixel: jint,
    v: JByteBuffer,
    v_line: jint,
    v_pixel: jint,
) {
    let Some(picture) = unsafe { filmed(film) }.and_then(|film| film.shot.as_ref()).and_then(|shot| shot.picture.as_ref()) else {
        return;
    };
    let plane = |buffer: &JByteBuffer, line: jint, pixel: jint| -> Option<film::Plane> {
        Some(film::Plane {
            bytes: env.get_direct_buffer_address(buffer).ok()?,
            len: env.get_direct_buffer_capacity(buffer).ok()?,
            line: line.max(0) as usize,
            pixel: pixel.max(1) as usize,
        })
    };
    if let (Some(y), Some(u), Some(v)) = (plane(&y, y_line, 1), plane(&u, u_line, u_pixel), plane(&v, v_line, v_pixel)) {
        // SAFETY: the buffers are the app's, held by it during this call
        unsafe { film::paint(picture, width.max(0) as usize, height.max(0) as usize, &mut [y, u, v]) };
    }
}

/// `filmFree(film)`: nothing of it is to be used any more.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_filmFree(_env: JNIEnv, _this: JObject, film: jlong) {
    if film != 0 {
        drop(unsafe { Box::from_raw(film as *mut Filmed) });
    }
}

/// `picture(handle): byte[]` — the picture shown, without the monitor, as a PNG; null when there
/// is none.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_picture(mut env: JNIEnv, _this: JObject, handle: jlong) -> jobject {
    let picture = unsafe { self::handle(handle) }.and_then(|handle| {
        let (reply, answer) = channel();
        handle.send(Command::Picture(reply));
        answer.recv().ok().flatten()
    });
    picture.map_or(std::ptr::null_mut(), |png| jbytes(&mut env, &png))
}

/// `configure(handle, settingsJson): String?` — null, or why the settings were refused.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_configure(
    mut env: JNIEnv,
    _this: JObject,
    handle: jlong,
    settings: JString,
) -> jni::sys::jstring {
    let Some(handle) = (unsafe { self::handle(handle) }) else {
        return jstring(&mut env, "no emulator");
    };
    let settings = string(&mut env, &settings);
    let error = match Config::from_json(&settings) {
        Ok(config) => {
            let (reply, answer) = channel();
            handle.send(Command::Configure(config, reply));
            answer.recv().unwrap_or(Ok(())).err()
        }
        Err(e) => Some(e),
    };
    match error {
        Some(e) => jstring(&mut env, &e),
        None => std::ptr::null_mut(),
    }
}

/// `defaultSettings(): String`: the settings' JSON, defaults.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_defaultSettings(mut env: JNIEnv, _this: JObject) -> jni::sys::jstring {
    let json = serde_json::to_string(&Config::default()).unwrap_or_default();
    jstring(&mut env, &json)
}

/// `typeText(handle, text)`: typed on the CPC's keyboard (CSL escapes: `\(RET)`...).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_typeText(mut env: JNIEnv, _this: JObject, handle: jlong, text: JString) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        let text = string(&mut env, &text);
        handle.send(Command::TypeText(text));
    }
}

/// `key(handle, number, down)`: the key of the firmware's number (matrix line * 8 + bit).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_key(_env: JNIEnv, _this: JObject, handle: jlong, number: jint, down: jboolean) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.input.key(number.clamp(0, 79) as u8, down != JNI_FALSE);
    }
}

/// `releaseKeys(handle)`: every key up.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_releaseKeys(_env: JNIEnv, _this: JObject, handle: jlong) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.input.release_keys();
    }
}

/// `joystick(handle, player, bits)`, `player` 0 or 1: 1 up, 2 down, 4 left, 8 right, 16 fire 1, 32 fire 2.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_joystick(_env: JNIEnv, _this: JObject, handle: jlong, player: jint, bits: jint) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.input.joystick(player as usize, bits as u8);
    }
}

/// `hasCrt(handle): Boolean`: whether the GPU draws the CRT (else the picture is raw).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_hasCrt(_env: JNIEnv, _this: JObject, handle: jlong) -> jboolean {
    match unsafe { self::handle(handle) } {
        Some(handle) if handle.input.crt.load(std::sync::atomic::Ordering::Relaxed) => JNI_TRUE,
        _ => JNI_FALSE,
    }
}

/// `keyLegends(language): String`: the keycaps of the CPC's keyboard in `language` ("en", "fr", "es" or "dk"):
/// 80 lines (the firmware's key numbers), each "normal\tshifted", or empty for a key that types no
/// printable character. Taken from the firmware's own key tables.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_keyLegends(mut env: JNIEnv, _this: JObject, language: JString) -> jni::sys::jstring {
    let language = string(&mut env, &language);
    let layout = bemu::keyboard::KeyboardLayout::from_id(&language).unwrap_or_default();
    let lines: Vec<String> = (0..80)
        .map(|index| layout.legend(index).map_or(String::new(), |(normal, shifted)| format!("{normal}\t{shifted}")))
        .collect();
    jstring(&mut env, &lines.join("\n"))
}

/// `save(handle): String?` — the machine saved (the app going to the background, which Android
/// may end): null, or why it could not be.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_save(mut env: JNIEnv, _this: JObject, handle: jlong) -> jni::sys::jstring {
    let Some(handle) = (unsafe { self::handle(handle) }) else {
        return std::ptr::null_mut();
    };
    let (reply, answer) = channel();
    handle.send(Command::Save(reply));
    match answer.recv() {
        Ok(Err(e)) => jstring(&mut env, &e),
        _ => std::ptr::null_mut(),
    }
}

/// `saveTo(handle, folder): String?` — the machine saved in `folder` with its picture
/// (`picture.png`): null, or why it could not be.
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_saveTo(mut env: JNIEnv, _this: JObject, handle: jlong, folder: JString) -> jni::sys::jstring {
    let Some(handle) = (unsafe { self::handle(handle) }) else {
        return jstring(&mut env, "no emulator");
    };
    let folder = string(&mut env, &folder);
    let (reply, answer) = channel();
    handle.send(Command::SaveTo(folder.into(), reply));
    match answer.recv() {
        Ok(Ok(())) => std::ptr::null_mut(),
        Ok(Err(e)) => jstring(&mut env, &e),
        Err(_) => jstring(&mut env, "the emulator stopped"),
    }
}

/// `loadFrom(handle, folder, restart): String` — the machine saved in `folder` back, or with
/// `restart` its medium started again: `"ok:"` and the settings of the machine (JSON), or
/// `"error:"` and why (the machine is left as it was).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_loadFrom(
    mut env: JNIEnv,
    _this: JObject,
    handle: jlong,
    folder: JString,
    restart: jboolean,
) -> jni::sys::jstring {
    let Some(handle) = (unsafe { self::handle(handle) }) else {
        return jstring(&mut env, "error:no emulator");
    };
    let folder = string(&mut env, &folder);
    let (reply, answer) = channel();
    handle.input.release_keys();
    handle.send(Command::LoadFrom(folder.into(), restart != JNI_FALSE, reply));
    jstring(&mut env, &disc_answer(answer.recv()))
}

/// `afresh(handle, settingsJson): String?` — a CPC as the settings say, with nothing in it: null,
/// or why it could not be (the machine is left as it was).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_afresh(mut env: JNIEnv, _this: JObject, handle: jlong, settings: JString) -> jni::sys::jstring {
    let Some(handle) = (unsafe { self::handle(handle) }) else {
        return jstring(&mut env, "no emulator");
    };
    let settings = string(&mut env, &settings);
    let error = match Config::from_json(&settings) {
        Ok(config) => {
            let (reply, answer) = channel();
            handle.input.release_keys();
            handle.send(Command::Afresh(config, reply));
            answer.recv().unwrap_or(Ok(())).err()
        }
        Err(e) => Some(e),
    };
    match error {
        Some(e) => jstring(&mut env, &e),
        None => std::ptr::null_mut(),
    }
}

/// `takeCrtDropped(handle): Boolean`: whether the phone was found too slow for the CRT since the
/// last call (the picture is raw now: the app says so).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_takeCrtDropped(_env: JNIEnv, _this: JObject, handle: jlong) -> jboolean {
    match unsafe { self::handle(handle) } {
        Some(handle) if handle.input.crt_dropped.swap(false, std::sync::atomic::Ordering::Relaxed) => JNI_TRUE,
        _ => JNI_FALSE,
    }
}

/// `keepCrt(handle)`: the CRT back, too slow as it is (the user asked).
#[no_mangle]
pub extern "system" fn Java_org_bemu_droid_Native_keepCrt(_env: JNIEnv, _this: JObject, handle: jlong) {
    if let Some(handle) = unsafe { self::handle(handle) } {
        handle.send(Command::KeepCrt);
    }
}
