//! What macOS asks of the application itself, which winit's delegate of it does not answer:
//!
//! - to quit (Cmd+Q, the application's menu, the Dock, the end of the session): the system ends
//!   the process at once, with the discs and the session not saved. The application answers "not
//!   yet" and bemu quits by itself, as File > Exit does.
//! - to open files (from the Finder with bemu, dropped on its icon, `open -a bemu game.dsk`):
//!   opened as those dropped on the window.

use std::ffi::{c_char, CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};

static QUIT_ASKED: AtomicBool = AtomicBool::new(false);
static OPENED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// `NSTerminateCancel`.
const NOT_YET: usize = 0;

type Object = *mut AnyObject;

/// `applicationShouldTerminate:`.
unsafe extern "C-unwind" fn should_terminate(_: Object, _: Sel, _: Object) -> usize {
    QUIT_ASKED.store(true, Ordering::Relaxed);
    NOT_YET
}

/// `application:openURLs:`.
unsafe extern "C-unwind" fn open_urls(_: Object, _: Sel, _: Object, urls: Object) {
    let count: usize = msg_send![urls, count];
    let mut opened = OPENED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for index in 0..count {
        let url: Object = msg_send![urls, objectAtIndex: index];
        let path: *const c_char = msg_send![url, fileSystemRepresentation];
        if !path.is_null() {
            opened.push(OsStr::from_bytes(CStr::from_ptr(path).to_bytes()).into());
        }
    }
}

/// Have the application answer. On the main thread, once the event loop is made and before it
/// runs: the files bemu is started with are given early.
pub fn answer() {
    // SAFETY: the messages have the types AppKit documents; the methods added have the signature
    // their encodings say, and live as long as the program
    unsafe {
        let application: Object = msg_send![class!(NSApplication), sharedApplication];
        let delegate: Object = msg_send![application, delegate];
        if delegate.is_null() {
            return;
        }
        let class: *const AnyClass = (*delegate).class();
        let add = |name: Sel, method: Imp, types: &CStr| class_addMethod(class.cast_mut(), name, method, types.as_ptr());
        let quit: unsafe extern "C-unwind" fn(Object, Sel, Object) -> usize = should_terminate;
        let open: unsafe extern "C-unwind" fn(Object, Sel, Object, Object) = open_urls;
        let _ = add(sel!(applicationShouldTerminate:), std::mem::transmute::<_, Imp>(quit), c"Q@:@");
        let _ = add(sel!(application:openURLs:), std::mem::transmute::<_, Imp>(open), c"v@:@@");
        // (AppKit notes what a delegate answers when it is given)
        let none: Object = std::ptr::null_mut();
        let _: () = msg_send![application, setDelegate: none];
        let _: () = msg_send![application, setDelegate: delegate];
    }
}

/// Whether the end was asked since the last call.
pub fn quit_asked() -> bool {
    QUIT_ASKED.swap(false, Ordering::Relaxed)
}

/// The files to open since the last call.
pub fn take_opened() -> Vec<PathBuf> {
    std::mem::take(&mut *OPENED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}
