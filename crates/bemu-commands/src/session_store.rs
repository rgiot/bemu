//! The last session, kept for the next start with no argument (File > Start with the last
//! session): `session.json` in the configuration folder holds the machine and display
//! configuration (what File > Machine > Save configuration writes), the files of the media, and,
//! for "Whole machine", `session.sna` next to it.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::commands::{config, Arg, Command, CommandTarget, RestoreMode};

const SESSION_FILE: &str = "session.json";
const STATE_FILE: &str = "session.sna";

/// The folder of bemu's settings: `$BEMU_CONFIG_DIR`, else the system's (`$XDG_CONFIG_HOME/bemu`
/// or `~/.config/bemu`, `~/Library/Application Support/bemu`, `%APPDATA%\bemu`).
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("BEMU_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("bemu"))
    } else if cfg!(target_os = "macos") {
        home().map(|home| home.join("Library/Application Support/bemu"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|home| home.join(".config")))
            .map(|dir| dir.join("bemu"))
    }
}

/// Write `bytes` aside and rename it, so that a crash never leaves a file half written.
fn write(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let (path, partial) = (dir.join(name), dir.join(format!("{name}.partial")));
    std::fs::write(&partial, bytes)
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Keep the session of `target` in `dir`.
pub fn save(target: &mut dyn CommandTarget, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let Some((media, mode)) = target.settings().map(|s| (s.media.clone(), s.restore)) else {
        return Ok(());
    };
    let config: Value = serde_json::from_str(&config::save(target)).map_err(|e| e.to_string())?;
    let session = json!({
        "config": config,
        "media": {
            "driveA": media.discs[0], "driveB": media.discs[1], "tape": media.tape,
            "cartridge": media.cartridge,
        },
        // the lists of the status bar's menus and of File > Drive > Insert recent disc
        "recent": {
            "driveA": media.recent_discs[0], "driveB": media.recent_discs[1],
            "tape": media.recent_tapes, "cartridge": media.recent_cartridges,
        },
    });
    if mode == RestoreMode::State {
        write(dir, STATE_FILE, &bemu_snapshot::snapshot::save_sna_bytes(target.motherboard())?)?;
    }
    write(dir, SESSION_FILE, serde_json::to_string_pretty(&session).map_err(|e| e.to_string())?.as_bytes())
}

/// The file of a medium, if it is still there (`archive.zip#disc.dsk`: the archive).
fn present(path: &str) -> bool {
    Path::new(path.split('#').next().unwrap_or(path)).exists()
}

/// Bring back the recent files of the session kept in `dir` (whatever File > Start with the
/// last session says, and when the start has arguments): after the files used since the start,
/// which stay on top.
pub fn restore_recent(target: &mut dyn CommandTarget, dir: &Path) {
    let Ok(text) = std::fs::read_to_string(dir.join(SESSION_FILE)) else { return };
    let Ok(session) = serde_json::from_str::<Value>(&text) else { return };
    let Some(settings) = target.settings_mut() else { return };
    let media = &mut settings.media;
    let merge = |list: &mut Vec<String>, key: &str| {
        let saved = session["recent"][key].as_array().into_iter().flatten().filter_map(Value::as_str);
        for file in saved {
            if !list.iter().any(|f| f == file) {
                list.push(file.to_owned());
            }
        }
        list.truncate(crate::commands::RECENT_DISCS);
    };
    let [a, b] = &mut media.recent_discs;
    merge(a, "driveA");
    merge(b, "driveB");
    merge(&mut media.recent_tapes, "tape");
    merge(&mut media.recent_cartridges, "cartridge");
}

/// Bring back the session kept in `dir`, as its mode says. What could not be restored (a file
/// gone, a refusal) comes back as notes; nothing stops the start.
pub fn restore(target: &mut dyn CommandTarget, dir: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(dir.join(SESSION_FILE)) else { return Vec::new() };
    let Ok(session) = serde_json::from_str::<Value>(&text) else {
        return vec![format!("{SESSION_FILE}: not a session")];
    };
    // the mode is the saved one: a session saved with "Nothing" brings nothing back
    if session["config"]["restore"] == "restore-off" {
        return Vec::new();
    }
    let mut notes = Vec::new();
    match config::load(target, &session["config"].to_string()) {
        Ok(more) => notes.extend(more),
        Err(e) => notes.push(e.to_string()),
    }
    let mode = target.settings().map_or(RestoreMode::Off, |s| s.restore);
    if mode == RestoreMode::Off {
        return notes;
    }
    // (command, file), the one that may start by itself last
    let file = |key: &str| session["media"][key].as_str().filter(|f| !f.is_empty()).map(str::to_owned);
    let mut steps: Vec<(&str, String)> = Vec::new();
    steps.extend(file("driveB").map(|f| ("drive-b-select-disc", f)));
    steps.extend(file("cartridge").map(|f| ("cartridge-insert", f)));
    let (disc, tape) = (file("driveA"), file("tape"));
    let started = if mode == RestoreMode::Autorun { disc.clone().or(tape.clone()) } else { None };
    steps.extend(tape.filter(|t| started.as_ref() != Some(t)).map(|f| ("tape-insert", f)));
    steps.extend(disc.filter(|d| started.as_ref() != Some(d)).map(|f| ("drive-a-insert-no-autorun", f)));
    if let Some(file) = started {
        // File > Open file: the disc or the tape starts by itself
        steps.push(("file-open", file));
    }
    let autorun = target.settings().is_some_and(|s| s.autorun);
    let last = steps.len().saturating_sub(1);
    for (i, (id, file)) in steps.into_iter().enumerate() {
        if !present(&file) {
            notes.push(format!("{file}: not found"));
            continue;
        }
        // nothing starts but the one asked, which starts whatever File > Autorun says
        let starts = mode == RestoreMode::Autorun && i == last;
        if let Some(settings) = target.settings_mut() {
            settings.autorun = starts;
        }
        let result = Command::with_arg(id, Arg::Path(PathBuf::from(&file))).and_then(|c| c.execute(target));
        if let Err(e) = result {
            notes.push(format!("{file}: {e}"));
        }
    }
    if let Some(settings) = target.settings_mut() {
        settings.autorun = autorun;
    }
    if mode == RestoreMode::State {
        let state = dir.join(STATE_FILE);
        let result = Command::with_arg("snapshot-load", Arg::Path(state)).and_then(|c| c.execute(target));
        if let Err(e) = result {
            notes.push(format!("{STATE_FILE}: {e}"));
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::HostSettings;
    use bemu_core::motherboard::Motherboard;

    struct Target(Motherboard, HostSettings);

    impl CommandTarget for Target {
        fn motherboard(&self) -> &Motherboard {
            &self.0
        }
        fn motherboard_mut(&mut self) -> &mut Motherboard {
            &mut self.0
        }
        fn settings(&self) -> Option<&HostSettings> {
            Some(&self.1)
        }
        fn settings_mut(&mut self) -> Option<&mut HostSettings> {
            Some(&mut self.1)
        }
        fn has_file_system(&self) -> bool {
            true
        }
    }

    fn target() -> Target {
        Target(Motherboard::default(), HostSettings::default())
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bemu-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run(target: &mut Target, id: &str) {
        Command::new(id).unwrap().execute(target).unwrap();
    }

    #[test]
    fn the_configuration_comes_back_and_a_missing_file_is_only_a_note() {
        let dir = folder("config");
        let mut before = target();
        run(&mut before, "machine-platform-cpc464");
        run(&mut before, "restore-media");
        before.1.media.disc_inserted(0, Some(dir.join("gone.dsk").display().to_string()));
        save(&mut before, &dir).unwrap();
        let mut after = target();
        let notes = restore(&mut after, &dir);
        assert_eq!(after.0.model(), bemu_core::motherboard::CpcModel::Cpc464);
        assert_eq!(after.1.restore, RestoreMode::Media);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("gone.dsk"), "{notes:?}");
        assert!(after.1.autorun, "the setting is as it was");
    }

    #[test]
    fn a_session_saved_with_nothing_brings_nothing_back() {
        let dir = folder("off");
        let mut before = target();
        run(&mut before, "machine-platform-cpc464");
        run(&mut before, "restore-off");
        save(&mut before, &dir).unwrap();
        let mut after = target();
        assert!(restore(&mut after, &dir).is_empty());
        assert_ne!(after.0.model(), bemu_core::motherboard::CpcModel::Cpc464);
    }

    #[test]
    fn the_recent_files_come_back_under_those_of_the_new_session() {
        let dir = folder("recent");
        let mut before = target();
        before.1.media.disc_inserted(0, Some("old.dsk".into()));
        before.1.media.disc_inserted(0, Some("last.dsk".into()));
        before.1.media.tape_inserted("game.cdt", true);
        before.1.media.cartridge_inserted("game.cpr", true);
        save(&mut before, &dir).unwrap();
        let mut after = target();
        after.1.media.disc_inserted(0, Some("new.dsk".into()));
        after.1.media.disc_inserted(0, Some("old.dsk".into()));
        restore_recent(&mut after, &dir);
        assert_eq!(after.1.media.recent_discs[0], ["old.dsk", "new.dsk", "last.dsk"]);
        assert_eq!(after.1.media.recent_tapes, ["game.cdt"]);
        assert_eq!(after.1.media.recent_cartridges, ["game.cpr"]);
    }

    #[test]
    fn no_session_is_not_an_error() {
        assert!(restore(&mut target(), &folder("none")).is_empty());
    }

    #[test]
    fn the_whole_machine_is_a_snapshot_kept_next_to_the_session() {
        let dir = folder("state");
        let mut before = target();
        run(&mut before, "restore-state");
        save(&mut before, &dir).unwrap();
        assert!(dir.join(STATE_FILE).exists());
        let mut after = target();
        let notes = restore(&mut after, &dir);
        assert!(notes.is_empty(), "{notes:?}");
        // the other modes keep no snapshot
        let other = folder("media");
        run(&mut before, "restore-media");
        save(&mut before, &other).unwrap();
        assert!(!other.join(STATE_FILE).exists());
    }
}
