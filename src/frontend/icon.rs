//! bemu's icon, in what the systems show of its windows: their decoration, the taskbar, the Dock.
//! (The Windows program has it too, see build.rs; every format is made by tools/icons.py.)

use winit::window::{Icon, WindowAttributes};

fn icon(png: &[u8]) -> Option<Icon> {
    let picture = image::load_from_memory(png).ok()?.to_rgba8();
    let (width, height) = picture.dimensions();
    Icon::from_rgba(picture.into_raw(), width, height).ok()
}

/// `attributes` with bemu's icon, and its name for the systems that find the icon by it.
pub fn with_icon(attributes: WindowAttributes) -> WindowAttributes {
    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        attributes
            .with_window_icon(icon(include_bytes!("../../assets/icon-32.png")))
            .with_taskbar_icon(icon(include_bytes!("../../assets/icon-256.png")))
    }
    // (macOS's windows have none: the Dock's is the application's)
    #[cfg(target_os = "macos")]
    {
        attributes
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        // Wayland has no icon of a window: the desktop takes that of bemu.desktop, of this name
        use winit::platform::wayland::WindowAttributesExtWayland;
        attributes
            .with_window_icon(icon(include_bytes!("../../assets/icon-128.png")))
            .with_name("bemu", "bemu")
    }
}

/// The Dock's icon, and the one of Cmd+Tab: a program out of a bundle has the system's "exec"
/// one. On the main thread, once the event loop is there.
#[cfg(target_os = "macos")]
pub fn in_the_dock() {
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    static ICON: &[u8] = include_bytes!("../../assets/bemu.icns");
    // SAFETY: the messages have the types AppKit documents
    unsafe {
        let data: Option<Retained<AnyObject>> =
            msg_send![class!(NSData), dataWithBytes: ICON.as_ptr().cast::<std::ffi::c_void>(), length: ICON.len()];
        let Some(data) = data else { return };
        let image: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
        let image: Option<Retained<AnyObject>> = msg_send![image, initWithData: &*data];
        let Some(image) = image else { return };
        let application: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![application, setApplicationIconImage: &*image];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icons_are_read() {
        for png in [
            &include_bytes!("../../assets/icon-256.png")[..],
            include_bytes!("../../assets/icon-32.png"),
            include_bytes!("../../assets/icon-128.png"),
        ] {
            assert!(icon(png).is_some());
        }
    }
}
