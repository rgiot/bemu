//! macOS's own ways to quit (Cmd+Q, the application's menu, the Dock, the end of the session): the
//! system ends the process at once, with the discs and the session not saved. The application
//! answers "not yet" and bemu quits by itself, as File > Exit does.

use objc2::ffi::class_addMethod;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, msg_send, sel};
use std::sync::atomic::{AtomicBool, Ordering};

static ASKED: AtomicBool = AtomicBool::new(false);

/// `NSTerminateCancel`.
const NOT_YET: usize = 0;

/// `applicationShouldTerminate:`.
unsafe extern "C-unwind" fn should_terminate(_: *mut AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    ASKED.store(true, Ordering::Relaxed);
    NOT_YET
}

/// Have the end asked, not done: winit's delegate of the application is given the answer it has not.
/// On the main thread, once the event loop is there.
pub fn ask_first() {
    // SAFETY: the messages have the types AppKit documents; the method added has the signature its
    // encoding says, and lives as long as the program
    unsafe {
        let application: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut AnyObject = msg_send![application, delegate];
        if delegate.is_null() {
            return;
        }
        let class: *const AnyClass = (*delegate).class();
        let answer: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize = should_terminate;
        let answer: Imp = std::mem::transmute(answer);
        let _ = class_addMethod(class.cast_mut(), sel!(applicationShouldTerminate:), answer, c"Q@:@".as_ptr());
        // (AppKit notes what a delegate answers when it is given)
        let none: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![application, setDelegate: none];
        let _: () = msg_send![application, setDelegate: delegate];
    }
}

/// Whether the end was asked since the last call.
pub fn asked() -> bool {
    ASKED.swap(false, Ordering::Relaxed)
}
