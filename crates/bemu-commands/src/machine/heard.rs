//! What is heard of the machine beside its own sound: its disc drive and its keyboard, as the settings ask.

use super::Machine;

/// The drive and the keyboard heard; they stay when the machine is replaced by another.
#[derive(Default)]
pub(super) struct Heard {
    #[cfg(feature = "drive-sounds")]
    drive: Drive,
    #[cfg(feature = "keyboard-sounds")]
    keyboard: Option<crate::keyboard_sound::KeyboardSound>,
}

impl Heard {
    /// For the machine that replaces this one.
    pub(super) fn passed_on(&mut self) -> Self {
        let heard = std::mem::take(self);
        #[cfg(feature = "drive-sounds")]
        if matches!(heard.drive, Drive::Missing) {
            // (there may be a network now)
            return Self { drive: Drive::Off, ..heard };
        }
        heard
    }
}

/// The sounds of the drive, downloaded the first time (see [`crate::drive_sound`]): the machine runs on meanwhile.
#[cfg(feature = "drive-sounds")]
#[derive(Default)]
enum Drive {
    /// Not wanted yet.
    #[default]
    Off,
    Coming(std::sync::mpsc::Receiver<Result<crate::drive_sound::Recording, String>>),
    Here(crate::drive_sound::DriveSound),
    /// Not to be had (no network): asked for again once turned off and on, or with the next machine.
    Missing,
}

#[cfg(feature = "drive-sounds")]
impl Drive {
    fn wanted(&mut self, folder: std::path::PathBuf) -> Option<&mut crate::drive_sound::DriveSound> {
        match self {
            Self::Off => {
                let (sender, receiver) = std::sync::mpsc::channel();
                let asked = std::thread::Builder::new().name("drive sounds".to_owned()).spawn(move || {
                    let _ = sender.send(crate::drive_sound::Recording::load(&folder));
                });
                *self = if asked.is_ok() { Self::Coming(receiver) } else { Self::Missing };
            }
            Self::Coming(receiver) => match receiver.try_recv() {
                Ok(Ok(recording)) => *self = Self::Here(crate::drive_sound::DriveSound::new(recording)),
                Ok(Err(e)) => {
                    eprintln!("the disc drive is silent: {e}");
                    *self = Self::Missing;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => *self = Self::Missing,
            },
            Self::Here(_) | Self::Missing => {}
        }
        match self {
            Self::Here(drive) => Some(drive),
            _ => None,
        }
    }
}

impl Machine {
    /// The sound of the frames run since the last call (stereo, interleaved).
    pub fn take_audio(&mut self) -> Vec<f32> {
        let mut samples = self.motherboard.take_audio_samples();
        self.hear_drive(&mut samples);
        self.hear_keyboard(&mut samples);
        samples
    }

    /// Of the frames run since the last call, faster than a CPC, what the drive did, in `frames` of the
    /// host's sound: that of the CPC is dropped.
    pub fn take_drive_audio(&mut self, frames: usize) -> Vec<f32> {
        self.motherboard.take_audio_samples();
        let mut samples = vec![0.0; frames * self.audio.map_or(0, |audio| if audio.stereo { 2 } else { 1 })];
        self.hear_drive(&mut samples);
        samples
    }

    #[cfg(feature = "drive-sounds")]
    fn hear_drive(&mut self, samples: &mut [f32]) {
        if !self.config.drive_sounds {
            self.heard.drive = Drive::Off;
            self.motherboard.fdc_mut().watch_head_moves(false);
            return;
        }
        let Some(audio) = self.audio else { return };
        let folder = self.sd.with_file_name("sounds");
        if let Some(drive) = self.heard.drive.wanted(folder) {
            drive.mix(self.motherboard.fdc_mut(), samples, if audio.stereo { 2 } else { 1 }, audio.sample_rate);
        }
    }

    #[cfg(not(feature = "drive-sounds"))]
    fn hear_drive(&mut self, _samples: &mut [f32]) {}

    #[cfg(feature = "keyboard-sounds")]
    fn hear_keyboard(&mut self, samples: &mut [f32]) {
        if !self.config.keyboard_sounds {
            self.heard.keyboard = None;
        } else if let Some(audio) = self.audio {
            let keyboard = self.heard.keyboard.get_or_insert_with(Default::default);
            keyboard.mix(self.motherboard.keyboard(), samples, if audio.stereo { 2 } else { 1 }, audio.sample_rate);
        }
    }

    #[cfg(not(feature = "keyboard-sounds"))]
    fn hear_keyboard(&mut self, _samples: &mut [f32]) {}
}

#[cfg(all(test, feature = "drive-sounds", feature = "keyboard-sounds"))]
mod tests {
    use super::super::{Config, Input, Machine};
    use bemu_chips::psg::AudioConfig;

    /// A machine at BASIC's prompt, whose drive's sounds are kept already: each at a level of its own.
    fn machine(name: &str, config: Config) -> Machine {
        let dir = std::env::temp_dir().join(format!("bemu-heard-{name}-{}", std::process::id()));
        let mut file = Vec::new();
        for (kind, level) in [(0u8, 400i16), (1, 400), (2, 400), (3, 3_000), (4, 3_000), (5, 3_000)] {
            file.extend([kind, 0, 0, 0]);
            file.extend(4_410u32.to_le_bytes());
            (0..4_410).for_each(|_| file.extend(level.to_le_bytes()));
        }
        std::fs::create_dir_all(dir.join("sounds")).unwrap();
        std::fs::write(dir.join("sounds/drive.raw"), file).unwrap();
        let mut machine = Machine::new(config, dir.join("sd")).unwrap();
        machine.set_audio(Some(AudioConfig { sample_rate: 48_000, stereo: true, dc_filter: true }));
        let input = Input::default();
        for _ in 0..100 {
            machine.run_frame_hidden(&input);
            machine.take_audio();
        }
        // (read by another thread)
        while matches!(machine.heard.drive, super::Drive::Coming(_)) {
            std::thread::sleep(std::time::Duration::from_millis(1));
            machine.take_audio();
        }
        machine
    }

    /// The loudest sample of `frames`, `fast` or not, `key` held.
    fn loudest(machine: &mut Machine, frames: usize, key: Option<u8>, fast: bool) -> f32 {
        let input = Input::default();
        if let Some(key) = key {
            input.key(key, true);
        }
        let mut most = 0.0f32;
        for _ in 0..frames {
            machine.run_frame_hidden(&input);
            let samples = if fast { machine.take_drive_audio(120) } else { machine.take_audio() };
            most = samples.iter().fold(most, |most, sample| most.max(sample.abs()));
        }
        most
    }

    #[test]
    fn a_key_is_heard_when_it_is_wanted() {
        let on = Config { keyboard_sounds: true, ..Config::default() };
        let mut heard = machine("key", on.clone());
        assert_eq!(loudest(&mut heard, 10, None, false), 0.0);
        assert!(loudest(&mut heard, 10, Some(46), false) > 0.05);
        // turned off without a restart
        heard.configure(Config { keyboard_sounds: false, ..on }).unwrap();
        assert!(heard.motherboard.t_state_counter().value() > 8_000_000);
        assert_eq!(loudest(&mut heard, 20, Some(45), false), 0.0);
    }

    #[test]
    fn the_drive_is_heard_at_any_speed_and_stays_with_another_machine() {
        let on = Config { drive_sounds: true, ..Config::default() };
        let disc = super::super::tests::game_disc();
        for fast in [false, true] {
            let mut heard = machine(if fast { "fast" } else { "drive" }, on.clone());
            heard.start_afresh(on.clone()).unwrap();
            assert!(matches!(heard.heard.drive, super::Drive::Here(_)));
            // not had the first time: asked for again
            heard.heard.drive = super::Drive::Missing;
            heard.start_afresh(on.clone()).unwrap();
            assert!(matches!(heard.heard.drive, super::Drive::Off));
            heard.take_audio();
            while matches!(heard.heard.drive, super::Drive::Coming(_)) {
                std::thread::sleep(std::time::Duration::from_millis(1));
                heard.take_audio();
            }
            heard.load("game.dsk", disc.clone()).unwrap();
            assert!(loudest(&mut heard, 250, None, fast) > 0.04, "fast: {fast}");
            heard.configure(Config { drive_sounds: false, ..on.clone() }).unwrap();
            heard.load("game.dsk", disc.clone()).unwrap();
            assert_eq!(loudest(&mut heard, 250, None, true), 0.0);
        }
    }
}
