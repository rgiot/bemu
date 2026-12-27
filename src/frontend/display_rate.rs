//! The screen's refresh rate against the CPC's 50 Hz.
//!
//! A CPC frame shown on a whole number of the screen's refreshes moves evenly; on a 60 Hz screen
//! one frame in five is shown twice. [`refreshes_per_frame`] says whether a rate is a multiple of
//! 50 Hz. On Windows and X11 the fullscreen takes such a video mode (see `winit_gpu`). macOS has
//! no exclusive mode that shows a window, but lets a program change the rate of a screen without
//! capturing it: [`RateSwitcher`] does, for as long as the fullscreen lasts.

/// How many refreshes at `millihertz` show a CPC frame, if it is a multiple of 50 Hz (within
/// 0.1 Hz per frame shown, a "50 Hz" mode's 49.92 or 50.08): 1 at 50 Hz, 2 at 100 Hz... up to 4
/// (200 Hz). Further off, the sound (paced by its device) would run dry or pile up.
pub fn refreshes_per_frame(millihertz: u32) -> Option<u32> {
    (1..=4u32).find(|k| (50_000 * k).abs_diff(millihertz) <= 100 * k)
}

/// Whether frames shown every `period`, on average, were not timed by a screen at a multiple of
/// 50 Hz, whatever rate the system tells: more than 5 % under the CPC's 20 ms (a window on a
/// screen at 100 Hz, drawn by a compositor that follows another screen at 60 Hz). A longer
/// period tells nothing: a host that is behind.
pub fn outruns_50_hz(period: std::time::Duration) -> bool {
    period < std::time::Duration::from_millis(19)
}

/// What tells a video mode of a screen from another.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mode {
    /// Its size on the desktop, and in pixels (a Retina mode has twice the pixels).
    points: (u64, u64),
    pixels: (u64, u64),
    bit_depth: usize,
    millihertz: u32,
}

/// The mode of `modes` to take for a screen in the mode `current`: the same picture (size on the
/// desktop, pixels, depth) at a multiple of 50 Hz, the fewest refreshes per frame first. With
/// how many refreshes show a CPC frame. `None`: the screen is already at such a rate, or has none.
#[cfg(any(target_os = "macos", test))]
fn paced_mode(current: Mode, modes: &[Mode]) -> Option<(usize, u32)> {
    if refreshes_per_frame(current.millihertz).is_some() {
        return None;
    }
    let same_picture = |mode: &Mode| {
        (mode.points, mode.pixels, mode.bit_depth)
            == (current.points, current.pixels, current.bit_depth)
    };
    modes
        .iter()
        .enumerate()
        .filter(|(_, mode)| same_picture(mode))
        .filter_map(|(i, mode)| refreshes_per_frame(mode.millihertz).map(|k| (i, k)))
        .min_by_key(|&(_, k)| k)
}

#[cfg(target_os = "macos")]
pub use macos::RateSwitcher;

#[cfg(target_os = "macos")]
mod macos {
    use super::{paced_mode, Mode};
    use core_foundation::array::CFArray;
    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;
    use core_graphics::display::{
        kCGDisplayShowDuplicateLowResolutionModes, CGConfigureOption, CGDisplay,
        CGDisplayCopyAllDisplayModes, CGDisplayMode, CGDisplayModeRetain,
    };
    use foreign_types::ForeignType;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    /// The system refused a change of rate: it takes 10 s to say so.
    static REFUSED: AtomicBool = AtomicBool::new(false);

    /// Changes the rate of a screen from a thread of its own: the system takes most of a second
    /// to do it (10 s to refuse), which the program's main loop does not have. [`Self::busy`]
    /// meanwhile: the rate read from the system is the old one or the new one.
    pub struct RateSwitcher {
        ask: mpsc::Sender<Ask>,
        told: mpsc::Receiver<Told>,
        /// The changes asked and not yet made.
        pending: u32,
    }

    enum Ask {
        /// Put this screen (a `CGDirectDisplayID`) at a multiple of 50 Hz.
        Fifty(u32),
        /// Give the screen its own rate back.
        Back,
    }

    enum Told {
        /// The rate taken, in Hz, and how many of its refreshes show a CPC frame; `None`: the
        /// screen is already at such a rate, has none, sleeps or refused.
        Fifty(Option<(f64, u32)>),
        Back,
    }

    impl Default for RateSwitcher {
        fn default() -> Self {
            let (ask, asked) = mpsc::channel();
            let (tell, told) = mpsc::channel();
            std::thread::spawn(move || {
                let mut held = None;
                // (the main loop gone, the screen's own rate is back as `held` is dropped)
                for ask in asked {
                    let done = match ask {
                        Ask::Fifty(id) => {
                            let switched = match held {
                                Some(_) => None,
                                None => DisplayRate::fifty(id),
                            };
                            Told::Fifty(switched.map(|(rate, hertz, refreshes)| {
                                held = Some(rate);
                                (hertz, refreshes)
                            }))
                        }
                        Ask::Back => {
                            held = None;
                            Told::Back
                        }
                    };
                    if tell.send(done).is_err() {
                        break;
                    }
                }
            });
            Self {
                ask,
                told,
                pending: 0,
            }
        }
    }

    impl RateSwitcher {
        /// Ask for the screen `id` (a `CGDirectDisplayID`) at a multiple of 50 Hz, the picture as
        /// it is: [`Self::answer`] tells, some time later.
        pub fn fifty(&mut self, id: u32) {
            if self.ask.send(Ask::Fifty(id)).is_ok() {
                self.pending += 1;
            }
        }

        /// Give the screen the rate it had.
        pub fn back(&mut self) {
            if self.ask.send(Ask::Back).is_ok() {
                self.pending += 1;
            }
        }

        /// Whether a change asked is still being made.
        pub fn busy(&self) -> bool {
            self.pending > 0
        }

        /// The answer to a [`Self::fifty`], once there is one: the rate taken, in Hz, and how
        /// many of its refreshes show a CPC frame; `None`: the screen is already at such a
        /// rate, has none, sleeps or refused. To be asked at each turn of the main loop.
        pub fn answer(&mut self) -> Option<Option<(f64, u32)>> {
            let mut answer = None;
            while let Ok(told) = self.told.try_recv() {
                self.pending = self.pending.saturating_sub(1);
                if let Told::Fifty(taken) = told {
                    answer = Some(taken);
                }
            }
            answer
        }
    }

    /// A screen put at a multiple of 50 Hz; its own mode comes back when this is dropped (and,
    /// whatever happens to the program, when it ends: the change is made for the program only).
    struct DisplayRate {
        display: CGDisplay,
        before: CGDisplayMode,
    }

    fn shape(mode: &CGDisplayMode) -> Mode {
        Mode {
            points: (mode.width(), mode.height()),
            pixels: (mode.pixel_width(), mode.pixel_height()),
            bit_depth: mode.bit_depth(),
            millihertz: (mode.refresh_rate() * 1000.0).round() as u32,
        }
    }

    fn set(display: CGDisplay, mode: &CGDisplayMode) -> Result<(), String> {
        let failed = |code| format!("CoreGraphics error {code}");
        let config = display.begin_configuration().map_err(failed)?;
        if let Err(code) = display.configure_display_with_display_mode(&config, mode) {
            let _ = display.cancel_configuration(&config);
            return Err(failed(code));
        }
        display
            .complete_configuration(&config, CGConfigureOption::ConfigureForAppOnly)
            .map_err(failed)
    }

    impl DisplayRate {
        /// Put the screen `id` (a `CGDirectDisplayID`) at a multiple of 50 Hz, the picture as it
        /// is. With the rate taken, in Hz, and how many of its refreshes show a CPC frame.
        /// `None`: it is already at such a rate, has none, or refused.
        fn fifty(id: u32) -> Option<(Self, f64, u32)> {
            let display = CGDisplay::new(id);
            // a screen that sleeps answers no change, after 10 s; one that refused is not asked
            // again
            if display.is_asleep() || REFUSED.load(Ordering::Relaxed) {
                return None;
            }
            let before = display.display_mode()?;
            // the Retina modes at other rates are "duplicates" the plain list leaves out
            // SAFETY: a constant string of the CoreGraphics framework, which lives as long as
            // the program; the get rule retains it for the wrapper.
            let key =
                unsafe { CFString::wrap_under_get_rule(kCGDisplayShowDuplicateLowResolutionModes) };
            let options = CFDictionary::from_CFType_pairs(&[(
                key.as_CFType(),
                CFBoolean::true_value().as_CFType(),
            )]);
            // (not `CGDisplayMode::all_display_modes`: core-graphics 0.25 has each mode released
            // twice, by its array and by its wrapper, and the program dies of it)
            // SAFETY: the array is ours to release (a "copy" function), which the create rule
            // does; null when the screen is not valid.
            let array = unsafe {
                let array = CGDisplayCopyAllDisplayModes(id, options.as_concrete_TypeRef());
                if array.is_null() {
                    return None;
                }
                CFArray::<*const c_void>::wrap_under_create_rule(array)
            };
            let modes: Vec<CGDisplayMode> = array
                .iter()
                .map(|mode| {
                    let mode = *mode as core_graphics::sys::CGDisplayModeRef;
                    // SAFETY: a mode of the array, alive as long as the array: retained, it is
                    // the wrapper's to release.
                    unsafe {
                        CGDisplayModeRetain(mode);
                        CGDisplayMode::from_ptr(mode)
                    }
                })
                .collect();
            let shapes: Vec<Mode> = modes.iter().map(shape).collect();
            let (chosen, refreshes) = paced_mode(shape(&before), &shapes)?;
            match set(display, &modes[chosen]) {
                Ok(()) => Some((
                    Self { display, before },
                    modes[chosen].refresh_rate(),
                    refreshes,
                )),
                Err(e) => {
                    eprintln!("fullscreen: the screen stays at its rate ({e})");
                    REFUSED.store(true, Ordering::Relaxed);
                    None
                }
            }
        }
    }

    impl Drop for DisplayRate {
        fn drop(&mut self) {
            if let Err(e) = set(self.display, &self.before) {
                eprintln!(
                    "fullscreen: the screen's rate is not put back ({e}); it is when bemu ends"
                );
            }
        }
    }
}

#[cfg(test)]
mod test {
    use super::{outruns_50_hz, paced_mode, refreshes_per_frame, Mode};
    use std::time::Duration;

    #[test]
    fn frames_faster_than_50_a_second_are_not_timed_by_such_a_screen() {
        assert!(outruns_50_hz(Duration::from_micros(16_667)), "60 Hz");
        assert!(!outruns_50_hz(Duration::from_micros(19_968)), "50.08 Hz");
        assert!(!outruns_50_hz(Duration::from_micros(20_032)), "49.92 Hz");
        assert!(!outruns_50_hz(Duration::from_millis(33)), "a slow host");
    }

    #[test]
    fn multiples_of_50_hz_show_each_frame_on_their_refreshes() {
        assert_eq!(refreshes_per_frame(50_000), Some(1));
        assert_eq!(refreshes_per_frame(49_920), Some(1), "a monitor's 49.92 Hz");
        assert_eq!(refreshes_per_frame(100_000), Some(2));
        assert_eq!(
            refreshes_per_frame(99_850),
            Some(2),
            "0.1 Hz per frame shown"
        );
        assert_eq!(
            refreshes_per_frame(99_300),
            None,
            "too far: the clock paces it"
        );
        assert_eq!(refreshes_per_frame(49_500), None);
        assert_eq!(refreshes_per_frame(150_000), Some(3));
        assert_eq!(refreshes_per_frame(200_000), Some(4));
        assert_eq!(refreshes_per_frame(60_000), None);
        assert_eq!(refreshes_per_frame(59_940), None);
        assert_eq!(refreshes_per_frame(120_000), None);
        assert_eq!(refreshes_per_frame(144_000), None);
        assert_eq!(
            refreshes_per_frame(250_000),
            None,
            "more than 4 refreshes a frame"
        );
    }

    /// Changes the rate of the main screen for two seconds: run by hand
    /// (`cargo test --bin bemu the_screen_goes -- --ignored --nocapture`).
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "changes the rate of the screen"]
    fn the_screen_goes_to_a_multiple_of_50_hz_and_back() {
        use core_graphics::display::CGDisplay;
        use std::time::Duration;
        let display = CGDisplay::main();
        let rate = || {
            display
                .display_mode()
                .map(|mode| mode.refresh_rate())
                .unwrap()
        };
        let before = rate();
        let mut switcher = super::RateSwitcher::default();
        switcher.fifty(display.id);
        let answer = (0..150).find_map(|_| {
            std::thread::sleep(Duration::from_millis(100));
            switcher.answer()
        });
        let Some((hertz, k)) = answer.expect("no answer in 15 s") else {
            eprintln!(
                "the screen stays at {before} Hz: already a multiple of 50 Hz, or it has none"
            );
            return;
        };
        eprintln!("from {before} Hz to {hertz} Hz, {k} refresh(es) a frame");
        assert_eq!(
            refreshes_per_frame((rate() * 1000.0).round() as u32),
            Some(k)
        );
        std::thread::sleep(Duration::from_secs(2));
        switcher.back();
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(rate(), before, "the screen's own rate is back");
    }

    fn retina(millihertz: u32) -> Mode {
        Mode {
            points: (1512, 982),
            pixels: (3024, 1964),
            bit_depth: 30,
            millihertz,
        }
    }

    #[test]
    fn the_same_picture_at_50_hz_is_taken() {
        let low = Mode {
            pixels: (1512, 982),
            ..retina(50_000)
        };
        let shallow = Mode {
            bit_depth: 24,
            ..retina(50_000)
        };
        // (as a MacBook Pro's screen lists them)
        let modes = [
            retina(120_000),
            low,
            retina(60_000),
            shallow,
            retina(59_940),
            retina(50_000),
            retina(48_000),
            retina(47_950),
        ];
        assert_eq!(paced_mode(retina(120_000), &modes), Some((5, 1)));
        assert_eq!(paced_mode(retina(60_000), &modes), Some((5, 1)));
    }

    #[test]
    fn the_fewest_refreshes_a_frame_first() {
        let modes = [
            retina(60_000),
            retina(100_000),
            retina(50_000),
            retina(200_000),
        ];
        assert_eq!(paced_mode(retina(60_000), &modes), Some((2, 1)));
        assert_eq!(paced_mode(retina(60_000), &modes[..2]), Some((1, 2)));
    }

    #[test]
    fn a_screen_at_a_multiple_of_50_hz_or_without_one_is_left() {
        let modes = [retina(60_000), retina(50_000), retina(100_000)];
        assert_eq!(paced_mode(retina(100_000), &modes), None, "already paced");
        assert_eq!(paced_mode(retina(60_000), &modes[..1]), None);
        let other = Mode {
            points: (1728, 1117),
            pixels: (3456, 2234),
            ..retina(60_000)
        };
        assert_eq!(
            paced_mode(other, &modes),
            None,
            "50 Hz at another size only"
        );
    }
}
