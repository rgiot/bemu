//! The sound and the picture: audio, recordings, screenshots, the CRT: what each command does
//! ([`run`]), then when it is available ([`state`]).

use super::*;

/// The part of the mix a command of Audio > Heard is about (see `Psg::muted`).
fn mix_part(id: Id) -> usize {
    match id {
        id!("audio-channel-a-toggle") => 0,
        id!("audio-channel-b-toggle") => 1,
        id!("audio-channel-c-toggle") => 2,
        _ => 3,
    }
}

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        id!("audio-stereo") | id!("audio-mono") => {
            settings(target)?.stereo = id == id!("audio-stereo");
            done()
        }
        id!("audio-mute-toggle") => {
            let settings = settings(target)?;
            settings.muted = !settings.muted;
            done()
        }
        #[cfg(feature = "drive-sounds")]
        id!("audio-drive-toggle") => {
            let on = !settings(target)?.drive_sounds;
            if on {
                // (downloaded now, the first time)
                crate::drive_sound::Recording::kept().map_err(failed)?;
            }
            settings(target)?.drive_sounds = on;
            done()
        }
        #[cfg(feature = "keyboard-sounds")]
        id!("audio-keyboard-toggle") => {
            let settings = settings(target)?;
            settings.keyboard_sounds = !settings.keyboard_sounds;
            done()
        }
        id!("audio-channel-a-toggle") | id!("audio-channel-b-toggle") | id!("audio-channel-c-toggle") | id!("audio-extra-toggle") => {
            let psg = target.motherboard_mut().psg_mut();
            let mut muted = psg.muted();
            muted[mix_part(id)] ^= true;
            psg.set_muted(muted);
            done()
        }
        id!("audio-volume-up") | id!("audio-volume-down") => {
            let settings = settings(target)?;
            settings.volume = if id == id!("audio-volume-up") {
                settings.volume.saturating_add(10).min(100)
            } else {
                settings.volume.saturating_sub(10)
            };
            said(format!("volume {}%", settings.volume))
        }
        id!("audio-volume-set") => {
            let default = target.settings().map_or(100, |s| s.volume) as i64;
            let arg = arg!(
                command,
                "Volume (%)",
                ArgKind::Number {
                    min: 0,
                    max: 100,
                    default
                }
            );
            settings(target)?.volume = arg.number()?.clamp(0, 100) as u8;
            done()
        }
        id!("wav-start") | id!("ym-start") | id!("video-start") | id!("screenshot-series-start") => {
            let (recording, title, kind) = match id {
                id!("wav-start") => (
                    Recording::Wav,
                    "Record the sound",
                    ArgKind::SaveFile(&["wav"], "bemu.wav"),
                ),
                id!("ym-start") => (
                    Recording::Ym,
                    "Record the AY registers",
                    ArgKind::SaveFile(&["ym"], "bemu.ym"),
                ),
                id!("video-start") => (
                    Recording::Video,
                    "Record a video",
                    ArgKind::SaveFile(&["mp4", "mkv", "webm", "gif"], "bemu.mp4"),
                ),
                _ => (
                    Recording::ScreenshotSeries,
                    "Screenshots: FOLDER [every 2|50f] [from 0]",
                    ArgKind::Text,
                ),
            };
            let path = if target.has_file_system() {
                Some(arg!(command, title, kind).path()?)
            } else {
                None
            };
            host(target, HostRequest::StartRecording(recording, path))
        }
        id!("wav-stop") => host(target, HostRequest::StopRecording(Recording::Wav)),
        id!("ym-stop") => host(target, HostRequest::StopRecording(Recording::Ym)),
        id!("video-stop") => host(target, HostRequest::StopRecording(Recording::Video)),
        id!("screenshot-series-stop") => host(
            target,
            HostRequest::StopRecording(Recording::ScreenshotSeries),
        ),
        id!("screenshot-save") => {
            let path = if target.has_file_system() {
                Some(
                    arg!(
                        command,
                        "Save the screenshot",
                        ArgKind::SaveFile(&["png"], "bemu.png")
                    )
                    .path()?,
                )
            } else {
                None
            };
            host(target, HostRequest::Screenshot(path))
        }
        id!("screenshot-copy") => host(target, HostRequest::CopyScreenshot),
        id!("video-curvature-set") => {
            let default = target.settings().map_or(1.0, |s| f64::from(s.curvature));
            let arg = arg!(
                command,
                "Curvature (0: flat, to 4)",
                ArgKind::Decimal {
                    min: 0.0,
                    max: 4.0,
                    default
                }
            );
            let curvature: f32 = arg
                .text()
                .trim()
                .parse()
                .map_err(|_| CommandError::Invalid("a number from 0 to 4".into()))?;
            settings(target)?.curvature = curvature.clamp(0.0, 4.0);
            done()
        }
        id!("video-afterglow-set") => {
            let default = target.settings().map_or(1.0, |s| f64::from(s.afterglow));
            let arg = arg!(
                command,
                "Afterglow (0: none, to 4)",
                ArgKind::Decimal {
                    min: 0.0,
                    max: 4.0,
                    default
                }
            );
            let afterglow: f32 = arg
                .text()
                .trim()
                .parse()
                .map_err(|_| CommandError::Invalid("a number from 0 to 4".into()))?;
            settings(target)?.afterglow = afterglow.clamp(0.0, 4.0);
            done()
        }
        id!("video-brightness-set") => {
            let default = target.settings().map_or(0, |s| s.brightness) as i64;
            let arg = arg!(
                command,
                "Brightness (-100 to 100)",
                ArgKind::Number {
                    min: -100,
                    max: 100,
                    default
                }
            );
            settings(target)?.brightness = arg.number()?.clamp(-100, 100) as i8;
            done()
        }
        id!("video-hhold-set") => {
            let default = target.settings().map_or(0, |s| s.hhold) as i64;
            let arg = arg!(
                command,
                "H-hold (-100 to 100)",
                ArgKind::Number {
                    min: -100,
                    max: 100,
                    default
                }
            );
            settings(target)?.hhold = arg.number()?.clamp(-100, 100) as i8;
            done()
        }
        id!("video-vhold-set") => {
            let default = target.settings().map_or(0, |s| s.vhold) as i64;
            let arg = arg!(
                command,
                "V-hold (-100 to 100)",
                ArgKind::Number {
                    min: -100,
                    max: 100,
                    default
                }
            );
            settings(target)?.vhold = arg.number()?.clamp(-100, 100) as i8;
            done()
        }
        id!("video-crt-gpu-toggle") => {
            let settings = settings(target)?;
            settings.crt_gpu = !settings.crt_gpu;
            done()
        }
        id!("video-free-zoom-toggle") => {
            let settings = settings(target)?;
            settings.free_zoom = !settings.free_zoom;
            done()
        }
        id!("video-native-zoom-toggle") => {
            let settings = settings(target)?;
            settings.native_zoom = !settings.native_zoom;
            done()
        }
        id!("video-fullscreen-toggle") => {
            let settings = settings(target)?;
            settings.fullscreen = !settings.fullscreen;
            done()
        }
        id!("video-frame-skip-toggle") => {
            let settings = settings(target)?;
            settings.frame_skip = !settings.frame_skip;
            done()
        }
        id!("video-record-live-toggle") => {
            let settings = settings(target)?;
            settings.record_live = !settings.record_live;
            done()
        }
        _ => Err(elsewhere()),
    }
}

/// How `id` shows, if it is one of this area's.
#[allow(unused_variables)]
pub(super) fn state(id: Id, cx: &StateCx) -> Option<CommandState> {
    let StateCx {
        target,
        settings,
        has_settings,
        debugger,
        files,
        ..
    } = *cx;
    let toggle = |on: bool| cx.toggle(on);
    let needs_settings = CommandState::enabled(has_settings);
    Some(match id {
        id!("audio-stereo") => toggle(settings.is_some_and(|s| s.stereo)),
        id!("audio-mono") => toggle(settings.is_some_and(|s| !s.stereo)),
        id!("audio-mute-toggle") => toggle(settings.is_some_and(|s| s.muted)),
        #[cfg(feature = "drive-sounds")]
        id!("audio-drive-toggle") => toggle(settings.is_some_and(|s| s.drive_sounds)),
        #[cfg(feature = "keyboard-sounds")]
        id!("audio-keyboard-toggle") => toggle(settings.is_some_and(|s| s.keyboard_sounds)),
        id!("audio-channel-a-toggle") | id!("audio-channel-b-toggle") | id!("audio-channel-c-toggle") | id!("audio-extra-toggle") => {
            toggle(!target.motherboard().psg().muted()[mix_part(id)])
        }
        id!("audio-volume-up") | id!("audio-volume-down") | id!("audio-volume-set") => needs_settings,
        id!("wav-start") | id!("ym-start") | id!("video-start") | id!("screenshot-series-start") => {
            let recording = match id {
                id!("wav-start") => Recording::Wav,
                id!("ym-start") => Recording::Ym,
                id!("video-start") => Recording::Video,
                _ => Recording::ScreenshotSeries,
            };
            // running, it stops
            let running = target.is_recording(recording);
            CommandState {
                enabled: running || target.can(&HostRequest::StartRecording(recording, None)),
                checked: running,
            }
        }
        id!("wav-stop") => CommandState::enabled(target.is_recording(Recording::Wav)),
        id!("ym-stop") => CommandState::enabled(target.is_recording(Recording::Ym)),
        id!("video-stop") => CommandState::enabled(target.is_recording(Recording::Video)),
        id!("screenshot-series-stop") => {
            CommandState::enabled(target.is_recording(Recording::ScreenshotSeries))
        }
        id!("screenshot-save") => host_can(target, HostRequest::Screenshot(None)),
        id!("screenshot-copy") => host_can(target, HostRequest::CopyScreenshot),
        id!("video-curvature-set")
        | id!("video-afterglow-set")
        | id!("video-brightness-set")
        | id!("video-hhold-set")
        | id!("video-vhold-set") => {
            needs_settings
        }
        // a page has no CPU renderer (wasm): unchecked, it shows the raw picture
        id!("video-crt-gpu-toggle") => CommandState {
            enabled: has_settings && cfg!(feature = "crt-gpu"),
            checked: settings.is_some_and(|s| s.crt_gpu),
        },
        id!("video-free-zoom-toggle") => toggle(settings.is_some_and(|s| s.free_zoom)),
        id!("video-native-zoom-toggle") => toggle(settings.is_some_and(|s| s.native_zoom)),
        id!("video-fullscreen-toggle") => toggle(settings.is_some_and(|s| s.fullscreen)),
        // the window skips frames (src/session.rs), and a page's engine (bemu-web/js/engine.js)
        id!("video-frame-skip-toggle") => CommandState {
            enabled: has_settings,
            checked: settings.is_some_and(|s| s.frame_skip),
        },
        // read when a video recording starts (src/session.rs)
        id!("video-record-live-toggle") => CommandState {
            enabled: has_settings,
            checked: settings.is_some_and(|s| s.record_live),
        },
        _ => return None,
    })
}
