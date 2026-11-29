//! Android's performance hint (ADPF, API 33; `APerformanceHint` in `libandroid.so`): the emulation
//! thread tells the system how long a frame must take and how long it took, so the scheduler runs
//! it on a fast core at a high clock instead of guessing from the load. Looked up at run time
//! (the app supports API 26): where the system has none, nothing is done.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::time::Duration;

type GetManager = unsafe extern "C" fn() -> *mut c_void;
type CreateSession = unsafe extern "C" fn(*mut c_void, *const i32, usize, i64) -> *mut c_void;
type Report = unsafe extern "C" fn(*mut c_void, i64) -> c_int;
type Close = unsafe extern "C" fn(*mut c_void);

/// A hint session of the thread that made it.
pub struct HintSession {
    session: *mut c_void,
    report: Report,
    close: Close,
}

// the session is only used by the emulation thread that owns it
unsafe impl Send for HintSession {}

fn symbol(library: *mut c_void, name: &CStr) -> Option<*mut c_void> {
    // SAFETY: dlsym on a handle dlopen gave
    let found = unsafe { libc::dlsym(library, name.as_ptr() as *const c_char) };
    (!found.is_null()).then_some(found)
}

impl HintSession {
    /// A session for the calling thread, every frame meant to take `target`; `None` where the
    /// system has no hint (before Android 13) or refuses it.
    pub fn new(target: Duration) -> Option<Self> {
        // SAFETY: the functions are looked up by name and called as the NDK documents them
        unsafe {
            let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
            if library.is_null() {
                return None;
            }
            let get_manager: GetManager = std::mem::transmute(symbol(library, c"APerformanceHint_getManager")?);
            let create: CreateSession = std::mem::transmute(symbol(library, c"APerformanceHint_createSession")?);
            let report: Report = std::mem::transmute(symbol(library, c"APerformanceHint_reportActualWorkDuration")?);
            let close: Close = std::mem::transmute(symbol(library, c"APerformanceHint_closeSession")?);
            let manager = get_manager();
            if manager.is_null() {
                return None;
            }
            let thread = libc::gettid();
            let session = create(manager, &thread, 1, target.as_nanos() as i64);
            if session.is_null() {
                return None;
            }
            Some(Self { session, report, close })
        }
    }

    /// The last frame took `busy` (the work, not the waits).
    pub fn report(&self, busy: Duration) {
        // SAFETY: the session is alive until drop
        unsafe { (self.report)(self.session, busy.as_nanos().max(1) as i64) };
    }
}

impl Drop for HintSession {
    fn drop(&mut self) {
        // SAFETY: closed once
        unsafe { (self.close)(self.session) };
    }
}
