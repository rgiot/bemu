//! The songs (Arkos Tracker, CHIPNSFX, YM) bemu plays as cpclib-vscode does: cpclib-bndbuild
//! converts the song and assembles it with its player into a program (Arkos Tracker 3, the
//! CHIPNSFX and YM tools are downloaded the first time they are needed), which is put in memory and
//! started. The program kills the firmware: it runs whatever the machine was doing.

use std::sync::{Arc, Mutex};

use camino::Utf8PathBuf;
use cpclib_bndbuild::event::{BndBuilderEvent, BndBuilderObserver};
use cpclib_bndbuild::pipeline::music_run::{build_music, MusicOptions};

/// The songs' extensions, lower case (cpclib-bndbuild's): Arkos Tracker's (`aks`, and the formats it
/// imports: `sks`, `128`, `vt2`, `wyz`), CHIPNSFX's `chp`, YM's `ym`.
pub const EXTENSIONS: &[&str] = cpclib_bndbuild::pipeline::music_run::DEFAULT_SONG_EXTENSIONS;

/// Whether the file `name` is a song, by its extension.
pub fn is_song(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// A song made into a program.
pub struct Player {
    /// The program, headerless: what goes at `address`, where it starts.
    pub program: Vec<u8>,
    pub address: u16,
    /// The player it plays with (`akg`, `sid`, `fap`...).
    pub player: &'static str,
}

/// The song `name` (its `bytes`) made into a program, with the player it needs.
pub fn build(name: &str, bytes: &[u8]) -> Result<Player, String> {
    let dir = camino_tempfile_dir()?;
    // the song in a folder of its own, under its name: the converters go by the extension
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let path = dir.join(file);
    std::fs::write(&path, bytes).map_err(|e| format!("{path}: {e}"))?;
    let stem = path.file_stem().unwrap_or("SONG").to_owned();
    let observer = Arc::new(Output::default());
    let built = build_music(&path, &stem, &MusicOptions::default(), None, &observer);
    let _ = std::fs::remove_dir_all(&dir);
    let built = built.map_err(|e| {
        // what the tools said, last: the reason is there
        let said = observer.lines();
        let tail = said.len().saturating_sub(8);
        match said[tail..].join("\n") {
            text if text.is_empty() => format!("{name}: {e}"),
            text => format!("{name}: {e}\n{text}"),
        }
    })?;
    Ok(Player {
        program: built.program,
        address: built.load_address,
        player: built.player,
    })
}

/// A folder of its own for the song.
fn camino_tempfile_dir() -> Result<Utf8PathBuf, String> {
    let base = std::env::temp_dir().join(format!(
        "bemu-music-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&base).map_err(|e| format!("{}: {e}", base.display()))?;
    Utf8PathBuf::from_path_buf(base).map_err(|base| format!("{}: not a UTF-8 path", base.display()))
}

/// What the tools print, kept to say why a song could not be made.
#[derive(Debug, Default)]
struct Output(Mutex<Vec<String>>);

impl Output {
    fn lines(&self) -> Vec<String> {
        self.0.lock().map(|lines| lines.clone()).unwrap_or_default()
    }

    fn push(&self, text: &str) {
        if let Ok(mut lines) = self.0.lock() {
            lines.extend(
                text.lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_owned),
            );
        }
    }
}

impl cpclib_bndbuild::cpclib_common::event::EventObserver for Output {
    fn emit_stdout(&self, s: &str) {
        self.push(s);
    }

    fn emit_stderr(&self, s: &str) {
        self.push(s);
    }
}

impl BndBuilderObserver for Output {
    fn update(&self, _event: BndBuilderEvent) {}
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn songs_are_known_by_their_extension() {
        for name in [
            "tune.aks",
            "TUNE.AKS",
            "dir/x.128",
            "a.ym",
            "b.chp",
            "c.vt2",
        ] {
            assert!(is_song(name), "{name}");
        }
        for name in ["game.dsk", "aks", "x.sna", "y.bin"] {
            assert!(!is_song(name), "{name}");
        }
    }

    /// A file that is no song: the tools' reason is given.
    #[test]
    fn a_broken_song_says_why() {
        let Err(error) = build("broken.ym", b"not a YM") else {
            panic!("built");
        };
        assert!(error.starts_with("broken.ym: "), "{error}");
    }
}
