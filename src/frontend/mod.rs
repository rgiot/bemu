//! The window backends of the `bemu` binary.
//!
//! A [`Frontend`] shows pictures and reports host input; it knows nothing of
//! the CPC. Its input is translated to the backend-independent
//! [`bemu::input::HostInput`], so changing the windowing library only
//! means writing another implementation of this trait.

#[cfg(feature = "gpu-window")]
mod display_rate;
#[cfg(feature = "gpu-window")]
mod icon;
#[cfg(all(feature = "gpu-window", target_os = "macos"))]
mod macos_app;
#[cfg(all(feature = "gpu-window", feature = "gui", target_os = "macos"))]
mod macos_menu;
mod minifb_frontend;
#[cfg(feature = "gpu-window")]
mod winit_gpu;

use bemu::commands::{Press, Shortcuts};
pub use minifb_frontend::MinifbFrontend;
#[cfg(feature = "gpu-window")]
pub use winit_gpu::WinitGpuFrontend;

use bemu::display::DisplayMode;
use bemu::input::HostInput;
use image::RgbImage;

pub trait Frontend {
    /// Whether the user has not closed the window.
    fn is_open(&self) -> bool;

    /// The user closed the window, and is asked something before it goes: it stays. `false` when it
    /// cannot.
    fn keep_open(&mut self) -> bool {
        false
    }

    /// Whether the window can still be drawn, and its interface used, once the user closed it
    /// (closing only asked bemu to end): it then shows what bemu finishes before ending.
    fn shows_after_close(&self) -> bool {
        false
    }

    /// Cap `present` (and so input polling) to `fps` calls per second;
    /// 0 for no cap.
    fn set_target_fps(&mut self, fps: usize);

    /// The host keyboard state since the previous poll.
    fn poll_input(&mut self) -> HostInput;

    /// The shortcuts of the commands, and whether the next chord is asked whatever it runs (the
    /// Keyboard shortcuts window): what the keys pressed from now on are compared with.
    fn set_shortcuts(&mut self, shortcuts: &Shortcuts, asked: bool) {
        let _ = (shortcuts, asked);
    }

    /// The shortcuts pressed since the last call; their keys are not in [`HostInput`].
    fn take_presses(&mut self) -> Vec<Press> {
        Vec::new()
    }

    /// The files dropped on the window since the last call (opened as File > Open file does).
    fn take_dropped(&mut self) -> Vec<std::path::PathBuf> {
        Vec::new()
    }

    /// Whether [`HostInput::placed`] gives the physical keys (else the positional mapping
    /// takes the keys the host's layout names: positions only on a QWERTY host).
    fn knows_key_places(&self) -> bool {
        false
    }

    /// The host keyboard's layout (Machine > Keyboard > Host layout; `None`: not said), for a
    /// frontend that names the keys after it and finds their places back from it.
    fn set_host_layout(&mut self, layout: Option<bemu::input::HostLayout>) {
        let _ = layout;
    }

    /// Show `pixels`: 0RGB, `width * height` of them. The size may change
    /// from one call to the other (the window then scales the picture).
    fn present(&mut self, pixels: &[u32], size: (usize, usize)) -> Result<(), String>;

    /// Whether this frontend filters and shows the monitor's frames itself
    /// ([`Self::present_frame`], on the GPU, with no read-back) rather than
    /// showing the pixels it is given ([`Self::present`]).
    fn direct(&self) -> bool {
        false
    }

    /// Filter (as `mode` says) and show the monitor's `frame`.
    fn present_frame(&mut self, _frame: &RgbImage, _mode: DisplayMode) -> Result<(), String> {
        Err("this frontend does not draw the monitor's frames itself".to_owned())
    }

    /// The keys being pressed, for [`Self::present_frame`] to draw over the finished picture.
    fn set_keys_shown(&mut self, strip: Option<RgbImage>) {
        let _ = strip;
    }

    /// The input of the user interface since the last call (`None`: this frontend has none).
    #[cfg(feature = "gui")]
    fn ui_input(&mut self) -> Option<egui::RawInput> {
        None
    }

    /// What the user interface draws over the next picture: `picture` is where
    /// the CPC's picture goes, in points (`None`: hidden), `surround` the colour around it.
    #[cfg(feature = "gui")]
    fn set_ui_output(&mut self, output: egui::FullOutput, picture: Option<egui::Rect>, surround: [u8; 3]) {
        let _ = (output, picture, surround);
    }

    /// Whether the system has a menu bar of its own (macOS), for the menus of the interface.
    #[cfg(feature = "gui")]
    fn has_system_menu(&self) -> bool {
        false
    }

    /// The items chosen in the system's menus since the last call.
    #[cfg(feature = "gui")]
    fn take_menu_actions(&mut self) -> Vec<bemu::ui::MenuAction> {
        Vec::new()
    }

    /// What the system's menu bar shows, asked when it is to be looked at again.
    #[cfg(feature = "gui")]
    fn set_system_menu(&mut self, menus: &mut dyn FnMut() -> Vec<bemu::ui::SystemItem>) {
        let _ = menus;
    }

    /// Whether this frontend opens the interface's windows as windows of the system.
    #[cfg(feature = "gui")]
    fn has_view_windows(&self) -> bool {
        false
    }

    /// Open a window of the system for each of `views` (closing the others); returns the
    /// views whose window the user closed.
    #[cfg(feature = "gui")]
    fn sync_view_windows(&mut self, views: &[bemu::ui::NativeView]) -> Vec<bemu::ui::WindowKey> {
        let _ = views;
        Vec::new()
    }

    /// Where the window of view `key` is (for the workspace).
    #[cfg(feature = "gui")]
    fn view_geometry(&self, key: bemu::ui::WindowKey) -> Option<bemu::ui::workspace::Geometry> {
        let _ = key;
        None
    }

    /// Where the emulator's window is (for the workspace); in fullscreen or maximised, where it
    /// was before.
    #[cfg(feature = "gui")]
    fn main_geometry(&mut self) -> Option<bemu::ui::workspace::Geometry> {
        None
    }

    /// Whether `pos` (points, in the window of view `key`, maybe out of it) is on the
    /// emulator's window: what is dragged out of another window and let go there is
    /// loaded. `false` where the system does not say where windows are (Wayland).
    #[cfg(feature = "gui")]
    fn view_point_on_main(&self, key: bemu::ui::WindowKey, pos: egui::Pos2) -> bool {
        let _ = (key, pos);
        false
    }

    /// Bring the window of view `key` to the front (shown again if minimised).
    #[cfg(feature = "gui")]
    fn focus_view_window(&mut self, key: bemu::ui::WindowKey) {
        let _ = key;
    }

    /// The input of the window of view `key` since the last call (`None`: not open yet).
    #[cfg(feature = "gui")]
    fn view_input(&mut self, key: bemu::ui::WindowKey) -> Option<egui::RawInput> {
        let _ = key;
        None
    }

    /// Draw the window of view `key`, sized to fit `wanted` points.
    #[cfg(feature = "gui")]
    fn set_view_output(&mut self, key: bemu::ui::WindowKey, output: egui::FullOutput, wanted: egui::Vec2) {
        let _ = (key, output, wanted);
    }

    /// The text of the host's clipboard.
    fn clipboard_text(&mut self) -> Option<String> {
        None
    }

    /// Whether the emulation runs at another speed than the real one (the clock paces it then,
    /// not a 50 Hz display's vertical sync).
    fn set_speed_factor(&mut self, on: bool) {
        let _ = on;
    }

    /// Whether the screen's vertical sync times the frames shown: the window waits for it at each
    /// frame, so that the sound device's clock is not waited for as well, and the sound follows
    /// the screen's.
    fn paced_by_refresh(&self) -> bool {
        false
    }

    /// Hardware acceleration of the CRT (Video > GPU acceleration): off, a frontend that draws
    /// the CRT itself makes it on the CPU.
    fn set_hardware(&mut self, on: bool) {
        let _ = on;
    }

    /// What made the picture last shown ("GPU · name", "CPU (software rendering)", the raw
    /// picture), for the interface; `None` where the frontend does not know.
    fn renderer(&self) -> Option<String> {
        None
    }

    /// How curved the CRTs' glass is (see `DisplayMode::warp`), for a frontend that draws them.
    fn set_curvature(&mut self, curvature: f32) {
        let _ = curvature;
    }

    /// The CRT phosphors' persistence, times the tube's (0: none), for a frontend that draws them.
    fn set_afterglow(&mut self, afterglow: f32) {
        let _ = afterglow;
    }

    /// How large the picture is shown in the window (see [`bemu::display::PictureSize`]).
    fn set_picture_size(&mut self, size: bemu::display::PictureSize) {
        let _ = size;
    }

    /// Go fullscreen, or back to the window.
    fn set_fullscreen(&mut self, on: bool) {
        let _ = on;
    }

    /// Whether the window is fullscreen (the window's own control switches it too).
    fn fullscreen(&self) -> bool {
        false
    }

    /// A device plugged follows the mouse's moves (a Kempston or AMX mouse): a click on the
    /// picture captures the host's pointer for it, Ctrl+Alt (or leaving the window) releases it.
    fn set_pointer_capture(&mut self, wanted: bool) {
        let _ = wanted;
    }

    /// Whether the host's pointer is captured.
    fn pointer_captured(&self) -> bool {
        false
    }
}
