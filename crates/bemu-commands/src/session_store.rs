//! What is kept from a run to the next, in `session.json` of the configuration folder: the
//! preferences of the host (the display, the sound, the keyboard, the interface: brought back
//! at every start), and the last session, for the next start with no argument (File > Start
//! with the last session): the machine, the files of the media, and, for "Whole machine",
//! `session.sna` next to it.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::commands::config::{self, Part};
use crate::commands::{Arg, Command, CommandTarget, RestoreMode};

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
pub fn write(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let path = dir.join(name);
    bemu_base::file::write_whole(&path, bytes)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The session kept in `dir`, if it reads as one.
fn read(dir: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(dir.join(SESSION_FILE)).ok()?;
    serde_json::from_str::<Value>(&text).ok().filter(Value::is_object)
}

/// Keeps the session of a run in a folder, as it changes: the preferences of the host always,
/// the machine and the media when the run is one the next start brings back.
pub struct Keeper {
    dir: PathBuf,
    /// The machine and the media of the file, which this run leaves as they are.
    kept: Option<Value>,
    /// The preferences the command line set for this run.
    given: config::Given,
    /// The text last written.
    written: Option<String>,
}

impl Keeper {
    /// The keeper of the run of `target`, once started. `session`: whether its machine and its
    /// media are kept (a start with arguments is not the session the next start with none brings
    /// back: the file's are left as they are). `given`: the keys of the preferences the command
    /// line set.
    pub fn new(target: &mut dyn CommandTarget, dir: &Path, session: bool, given: &[&str]) -> Self {
        let file = read(dir).unwrap_or(Value::Null);
        let kept = (!session).then(|| json!({ "config": file["config"], "media": file["media"] }));
        let given = config::Given::new(target, given, preferences_of(&file));
        Self { dir: dir.to_owned(), kept, given, written: None }
    }

    /// The session of `target`, as the file holds it.
    fn text(&self, target: &mut dyn CommandTarget) -> Result<Option<String>, String> {
        let Some(media) = target.settings().map(|s| s.media.clone()) else {
            return Ok(None);
        };
        let preferences = self.given.preferences(target);
        let (machine, discs) = match &self.kept {
            Some(kept) => (kept["config"].clone(), kept["media"].clone()),
            None => (
                config::save_part(target, Part::Machine),
                json!({
                    "driveA": media.discs[0], "driveB": media.discs[1], "tape": media.tape,
                    "cartridge": media.cartridge,
                }),
            ),
        };
        let session = json!({
            "preferences": preferences,
            "config": machine,
            "media": discs,
            // the lists of the status bar's menus and of File > Drive > Insert recent disc
            "recent": {
                "driveA": media.recent_discs[0], "driveB": media.recent_discs[1],
                "tape": media.recent_tapes, "cartridge": media.recent_cartridges,
            },
        });
        serde_json::to_string_pretty(&session).map(Some).map_err(|e| e.to_string())
    }

    /// Write the session of `target` if it is not as last written (a crash then loses nothing
    /// older than the last call): whether it was.
    pub fn save(&mut self, target: &mut dyn CommandTarget) -> Result<bool, String> {
        let Some(text) = self.text(target)? else { return Ok(false) };
        if self.written.as_ref() == Some(&text) {
            return Ok(false);
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        write(&self.dir, SESSION_FILE, text.as_bytes())?;
        self.written = Some(text);
        Ok(true)
    }

    /// At the end of the run: the session, and the machine's state for "Whole machine".
    pub fn finish(&mut self, target: &mut dyn CommandTarget) -> Result<(), String> {
        self.save(target)?;
        let state = target.settings().is_some_and(|s| s.restore == RestoreMode::State);
        if state && self.kept.is_none() {
            let snapshot = bemu_snapshot::snapshot::save_sna_bytes(target.motherboard())?;
            write(&self.dir, STATE_FILE, &snapshot)?;
        }
        Ok(())
    }
}

/// Keep the session of `target` in `dir`.
pub fn save(target: &mut dyn CommandTarget, dir: &Path) -> Result<(), String> {
    Keeper::new(target, dir, true, &[]).finish(target)
}

/// The preferences of the session `file` (a session of before they had their own object held
/// them with the machine).
fn preferences_of(file: &Value) -> &Value {
    match &file["preferences"] {
        Value::Object(_) => &file["preferences"],
        _ => &file["config"],
    }
}

/// The file of a medium, if it is still there (`archive.zip#disc.dsk`: the archive).
fn present(path: &str) -> bool {
    Path::new(path.split('#').next().unwrap_or(path)).exists()
}

/// Bring back the recent files of the session kept in `dir` (whatever File > Start with the
/// last session says, and when the start has arguments): after the files used since the start,
/// which stay on top.
pub fn restore_recent(target: &mut dyn CommandTarget, dir: &Path) {
    let Some(session) = read(dir) else { return };
    let Some(settings) = target.settings_mut() else { return };
    let media = &mut settings.media;
    let merge = |list: &mut Vec<String>, key: &str| {
        let saved = session["recent"][key].as_array().into_iter().flatten().filter_map(Value::as_str);
        for file in saved {
            // (an older bemu kept names alone, of files it was given or of the folder it ran in)
            let file = bemu_base::file::full(file);
            if bemu_base::file::is_placed(&file) && !list.contains(&file) {
                list.push(file);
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

/// Bring back the preferences of the host kept in `dir` (the display, the sound, the keyboard,
/// the interface, File > Start with the last session...), whatever the start. `given`: the keys
/// the command line set, which stay as it set them.
pub fn restore_preferences(target: &mut dyn CommandTarget, dir: &Path, given: &[&str]) -> Vec<String> {
    let Some(session) = read(dir) else { return Vec::new() };
    config::load_preferences(target, preferences_of(&session), given)
}

/// Bring back the machine and the media of the session kept in `dir`, as File > Start with the
/// last session says (a preference: [`restore_preferences`] first). What could not be restored
/// (a file gone, a refusal) comes back as notes; nothing stops the start.
pub fn restore(target: &mut dyn CommandTarget, dir: &Path) -> Vec<String> {
    let mode = target.settings().map_or(RestoreMode::Off, |s| s.restore);
    if mode == RestoreMode::Off || !dir.join(SESSION_FILE).exists() {
        return Vec::new();
    }
    let Some(session) = read(dir) else {
        return vec![format!("{SESSION_FILE}: not a session")];
    };
    let mut notes = Vec::new();
    if session["config"].is_object() {
        match config::load_part(target, &session["config"], Part::Machine) {
            Ok(more) => notes.extend(more),
            Err(e) => notes.push(e.to_string()),
        }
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
        #[cfg(feature = "os-symbos")]
        if id == "cartridge-insert" && file == crate::symbos::CARTRIDGE {
            // embedded: no file to read
            if let Err(e) = Command::new("rom-set-symbos").and_then(|c| c.execute(target)) {
                notes.push(format!("{file}: {e}"));
            }
            continue;
        }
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
        // (bemu's own file, not one of the user's to update)
        if let Some(settings) = target.settings_mut() {
            settings.media.snapshot = None;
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

    /// A start with no argument: the preferences, then the session.
    fn start(target: &mut Target, dir: &Path) -> Vec<String> {
        let mut notes = restore_preferences(target, dir, &[]);
        notes.extend(restore(target, dir));
        notes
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
        let notes = start(&mut after, &dir);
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
        assert!(start(&mut after, &dir).is_empty());
        assert_ne!(after.0.model(), bemu_core::motherboard::CpcModel::Cpc464);
        // and "Nothing" stays chosen: the end of that run keeps it, the next start reads it
        assert_eq!(after.1.restore, RestoreMode::Off);
        save(&mut after, &dir).unwrap();
        let mut later = target();
        assert!(start(&mut later, &dir).is_empty());
        assert_eq!(later.1.restore, RestoreMode::Off);
    }

    /// The preferences are the host's: a start with arguments has them too, but for what the
    /// command line says itself; it has not the machine of the last session.
    #[test]
    fn the_preferences_come_back_at_a_start_with_arguments() {
        let dir = folder("preferences");
        let mut before = target();
        run(&mut before, "machine-platform-cpc464");
        run(&mut before, "video-rendering-raw");
        run(&mut before, "keyboard-mapping-positional");
        save(&mut before, &dir).unwrap();
        // `bemu --display lcd game.dsk`
        let mut after = target();
        after.1.display = bemu_display::display::DisplayMode::Lcd;
        let notes = restore_preferences(&mut after, &dir, &["rendering"]);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(after.1.display, bemu_display::display::DisplayMode::Lcd);
        assert_eq!(after.1.keyboard, bemu_core::input::KeyboardMapping::Positional);
        assert_ne!(after.0.model(), bemu_core::motherboard::CpcModel::Cpc464);
    }

    /// A run that ends on a CPC+ with its CM14: the next one, on a CPC, has the CTM; on a CPC+, what it
    /// had; and the display of the command line is left alone, and not kept.
    #[test]
    fn the_display_kept_is_that_of_its_machine() {
        use bemu_display::display::{CrtProfile, DisplayMode};
        let ctm = DisplayMode::Crt(CrtProfile::Ctm644);
        let cm14 = DisplayMode::Crt(CrtProfile::Cm14Krusty);
        let dir = folder("display-of-machine");
        let turn = |target: &mut Target| {
            target.1.follow_machine(target.0.model().is_plus());
            target.1.display
        };
        let mut plus = target();
        run(&mut plus, "machine-platform-cpc6128plus");
        assert_eq!(turn(&mut plus), cm14);
        save(&mut plus, &dir).unwrap();
        // `bemu game.dsk`
        let mut cpc = target();
        restore_preferences(&mut cpc, &dir, &[]);
        assert_eq!(turn(&mut cpc), ctm);
        // `bemu --display cm14 game.dsk`
        let mut asked = target();
        (asked.1.display, asked.1.display_plus) = (cm14, None);
        restore_preferences(&mut asked, &dir, &["rendering"]);
        let mut keeper = Keeper::new(&mut asked, &dir, false, &["rendering"]);
        assert_eq!(turn(&mut asked), cm14);
        keeper.finish(&mut asked).unwrap();
        let kept = &read(&dir).unwrap()["preferences"];
        assert_eq!((&kept["rendering"], &kept["renderingPlus"]), (&"video-rendering-cm14".into(), &true.into()));
        // no argument: the CPC+ again, with the CTM chosen for it
        run(&mut plus, "video-rendering-ctm");
        save(&mut plus, &dir).unwrap();
        let mut again = target();
        start(&mut again, &dir);
        assert!(again.0.model().is_plus());
        assert_eq!(turn(&mut again), ctm);
    }

    /// A run with arguments keeps its preferences and leaves the last session's machine and
    /// media as they are.
    #[test]
    fn a_run_with_arguments_does_not_replace_the_session() {
        let dir = folder("arguments");
        let mut before = target();
        run(&mut before, "machine-platform-cpc464");
        before.1.media.disc_inserted(0, Some("session.dsk".into()));
        save(&mut before, &dir).unwrap();
        let mut with_arguments = target();
        let argument = dir.join("argument.dsk").display().to_string();
        with_arguments
            .1
            .media
            .disc_inserted(0, Some(argument.clone()));
        run(&mut with_arguments, "video-rendering-raw");
        Keeper::new(&mut with_arguments, &dir, false, &[]).finish(&mut with_arguments).unwrap();
        let kept = read(&dir).unwrap();
        assert_eq!(kept["config"]["platform"], "machine-platform-cpc464");
        assert_eq!(kept["media"]["driveA"], "session.dsk");
        assert_eq!(kept["preferences"]["rendering"], "video-rendering-raw");
        assert_eq!(kept["recent"]["driveA"][0], argument);
    }

    /// `bemu --mute game.dsk` is silent for that run: the next start is not, unless the run
    /// chose it in the menus too.
    #[test]
    fn an_option_of_the_command_line_is_for_its_run() {
        let dir = folder("option");
        let mut before = target();
        run(&mut before, "audio-mono");
        save(&mut before, &dir).unwrap();
        // --mute --display raw: as the command line set them, after the preferences
        let mut with_options = target();
        let given = ["mute", "rendering"];
        with_options.1.muted = true;
        with_options.1.display = bemu_display::display::DisplayMode::RAW;
        restore_preferences(&mut with_options, &dir, &given);
        assert!(with_options.1.muted && !with_options.1.stereo);
        let mut keeper = Keeper::new(&mut with_options, &dir, false, &given);
        keeper.finish(&mut with_options).unwrap();
        let kept = read(&dir).unwrap();
        assert_eq!(kept["preferences"]["mute"], false);
        assert_eq!(kept["preferences"]["rendering"], "video-rendering-ctm");
        // chosen in the menus during the run: kept
        run(&mut with_options, "video-rendering-lcd");
        keeper.finish(&mut with_options).unwrap();
        let kept = read(&dir).unwrap();
        assert_eq!(kept["preferences"]["rendering"], "video-rendering-lcd");
        assert_eq!(kept["preferences"]["mute"], false);
    }

    #[test]
    fn the_session_is_written_when_it_changed_only() {
        let dir = folder("changes");
        let mut target = target();
        let mut keeper = Keeper::new(&mut target, &dir, true, &[]);
        assert!(keeper.save(&mut target).unwrap());
        assert!(!keeper.save(&mut target).unwrap());
        run(&mut target, "audio-mono");
        assert!(keeper.save(&mut target).unwrap());
        assert_eq!(read(&dir).unwrap()["preferences"]["audio"], "audio-mono");
        assert!(!dir.join(format!("{SESSION_FILE}.partial")).exists());
    }

    /// A session of before the preferences were apart: one object held everything.
    #[test]
    fn a_session_of_an_older_version_is_read() {
        let dir = folder("older");
        let old = json!({"config": {
            "platform": "machine-platform-cpc464", "rendering": "video-rendering-raw",
            "restore": "restore-media",
        }});
        std::fs::write(dir.join(SESSION_FILE), old.to_string()).unwrap();
        let mut after = target();
        assert!(start(&mut after, &dir).is_empty());
        assert_eq!(after.0.model(), bemu_core::motherboard::CpcModel::Cpc464);
        assert!(after.1.display.is_raw());
    }

    #[test]
    fn the_recent_files_come_back_under_those_of_the_new_session() {
        let dir = folder("recent");
        let mut before = target();
        let at = |name: &str| dir.join(name).display().to_string();
        before.1.media.disc_inserted(0, Some(at("old.dsk")));
        before.1.media.disc_inserted(0, Some(at("last.dsk")));
        // (given with its bytes: no file to open again)
        before.1.media.disc_inserted(0, Some("online.dsk".into()));
        assert_eq!(before.1.media.discs[0].as_deref(), Some("online.dsk"));
        // as an older bemu kept it
        before.1.media.recent_discs[0].insert(0, "nowhere.dsk".into());
        before.1.media.tape_inserted(&at("game.cdt"), true);
        before.1.media.cartridge_inserted(&at("game.cpr"), true);
        save(&mut before, &dir).unwrap();
        let mut after = target();
        after.1.media.disc_inserted(0, Some(at("new.dsk")));
        after.1.media.disc_inserted(0, Some(at("old.dsk")));
        restore_recent(&mut after, &dir);
        assert_eq!(
            after.1.media.recent_discs[0],
            ["old.dsk", "new.dsk", "last.dsk"].map(at)
        );
        assert_eq!(after.1.media.recent_tapes, [at("game.cdt")]);
        assert_eq!(after.1.media.recent_cartridges, [at("game.cpr")]);
    }

    /// SymbOS's cartridge is embedded: it comes back with no file of its name.
    #[cfg(feature = "os-symbos")]
    #[test]
    fn the_embedded_cartridge_comes_back() {
        let dir = folder("symbos");
        let mut before = target();
        Command::new("machine-platform-cpc6128plus").unwrap().execute(&mut before).unwrap();
        before.1.restore = RestoreMode::Media;
        Command::new("rom-set-symbos").unwrap().execute(&mut before).unwrap();
        save(&mut before, &dir).unwrap();
        let mut after = target();
        assert_eq!(start(&mut after, &dir), Vec::<String>::new());
        assert!(after.0.cartridge().is_some());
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
        let notes = start(&mut after, &dir);
        assert!(notes.is_empty(), "{notes:?}");
        // the other modes keep no snapshot
        let other = folder("media");
        run(&mut before, "restore-media");
        save(&mut before, &other).unwrap();
        assert!(!other.join(STATE_FILE).exists());
    }
}
