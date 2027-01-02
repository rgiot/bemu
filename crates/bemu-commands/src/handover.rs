//! A rule of a project may start bemu on what it made. Started by a build of the bndbuild window, that
//! bemu opens no window of its own: it gives what its command line asks for to the one that runs the
//! build, through a file in a folder only known from the environment the build was given.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::commands::{Arg, Command, CommandError, CommandResult, CommandTarget, Id, Outcome};

/// The environment variable that names the folder.
const FOLDER: &str = "BEMU_BUILD_WINDOW";

/// How long the window is waited for.
const PATIENCE: Duration = Duration::from_secs(5);

/// What a command line asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    pub crtc: Option<String>,
    pub ram: Option<String>,
    pub discs: [Option<String>; 2],
    pub cartridge: Option<String>,
    pub tape: Option<String>,
    pub snapshot: Option<String>,
    pub symbols: Vec<String>,
    /// As `--type` has it, the RETURNs made.
    pub typed: Option<String>,
    pub autorun: bool,
}

impl Start {
    /// The machine switched off, given what is asked, and on again: as a bemu just started.
    pub(crate) fn run(&self, target: &mut dyn CommandTarget) -> CommandResult {
        let autorun = target.settings().is_some_and(|settings| settings.autorun);
        let set_autorun = |target: &mut dyn CommandTarget, on| {
            if let Some(settings) = target.settings_mut() {
                settings.autorun = on;
            }
        };
        // File > Autorun is the user's: here the build says what starts
        set_autorun(target, false);
        let done = self.steps(target, set_autorun);
        set_autorun(target, autorun);
        done?;
        let files = self
            .discs
            .iter()
            .chain([&self.cartridge, &self.tape, &self.snapshot])
            .flatten();
        let names: Vec<_> = files
            .filter_map(|file| Path::new(file).file_name()?.to_str())
            .collect();
        Ok(Outcome::Done(Some(format!(
            "Started by the build: {}",
            names.join(", ")
        ))))
    }

    fn steps(
        &self,
        target: &mut dyn CommandTarget,
        set_autorun: impl Fn(&mut dyn CommandTarget, bool),
    ) -> Result<(), CommandError> {
        let run = |name: &str, file: Option<&String>, target: &mut dyn CommandTarget| {
            let id = Id::parse(name).ok_or_else(|| CommandError::Unknown(name.to_owned()))?;
            Command {
                id,
                arg: file.map(|file| Arg::Text(file.clone())),
            }
            .execute(target)
            .map(|_| ())
        };
        let choices = [("machine-crtc-", &self.crtc), ("machine-ram-", &self.ram)];
        for (family, choice) in choices {
            if let Some(choice) = choice {
                run(
                    &format!("{family}{}", choice.to_ascii_lowercase()),
                    None,
                    target,
                )?;
            }
        }
        // the discs first: one with changes that no file has is asked about before anything is lost
        let files = [
            ("drive-a-select-disc", &self.discs[0]),
            ("drive-b-select-disc", &self.discs[1]),
            ("cartridge-insert", &self.cartridge),
            ("tape-insert", &self.tape),
        ];
        for (id, file) in files {
            if file.is_some() {
                run(id, file.as_ref(), target)?;
            }
        }
        for symbols in &self.symbols {
            run("symbols-load", Some(symbols), target)?;
        }
        if self.snapshot.is_some() {
            run("snapshot-load", self.snapshot.as_ref(), target)?;
            return self
                .typed
                .as_ref()
                .map_or(Ok(()), |text| target.type_text(text));
        }
        run("machine-reset-hard", None, target)?;
        if let Some(text) = &self.typed {
            target.autorun(text);
        } else if self.autorun {
            set_autorun(target, true);
            let (id, file) = files
                .into_iter()
                .find(|(_, file)| file.is_some())
                .unwrap_or(files[0]);
            if file.is_some() {
                run(id, file.as_ref(), target)?;
            }
        }
        Ok(())
    }

    /// The options `args`, if there are only such as a window that runs can follow.
    pub fn read(args: impl IntoIterator<Item = String>) -> Option<Self> {
        let mut start = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let (name, mut value) = match arg.split_once('=') {
                Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
                None => (arg, None),
            };
            match name.as_str() {
                "--window" => continue,
                "--autorun" => {
                    start.autorun = true;
                    continue;
                }
                _ => {}
            }
            let mut value = || value.take().or_else(|| args.next());
            // the window has a folder of its own
            let full = |file: String| {
                std::path::absolute(&file).map_or(file, |full| full.display().to_string())
            };
            match name.as_str() {
                "--crtc" => start.crtc = Some(value()?),
                "--ram" => start.ram = Some(value()?),
                "--dsk" => start.discs[0] = Some(full(value()?)),
                "--dsk-b" => start.discs[1] = Some(full(value()?)),
                "--cart" => start.cartridge = Some(full(value()?)),
                "--cdt" => start.tape = Some(full(value()?)),
                "--sna" => start.snapshot = Some(full(value()?)),
                "--sym" => start.symbols.push(full(value()?)),
                "--type" => start.typed = Some(value()?.replace("\\n", "\n")),
                _ => return None,
            }
        }
        Some(start)
    }
}

/// Give what `args` ask for to the window whose build started this process: `false` if there is none,
/// or if it cannot do it.
pub fn give(args: impl IntoIterator<Item = String>) -> bool {
    let Some(folder) = std::env::var_os(FOLDER)
        .map(PathBuf::from)
        .filter(|folder| folder.is_dir())
    else {
        return false;
    };
    let Some(start) = Start::read(args) else {
        eprintln!("bemu: these options need a window of their own");
        return false;
    };
    give_to(&folder, &start, PATIENCE)
}

fn give_to(folder: &Path, start: &Start, patience: Duration) -> bool {
    let file = folder.join(format!("{}.json", std::process::id()));
    let written = file.with_extension("part");
    // (renamed once whole: it is not read before)
    let sent = serde_json::to_vec(start)
        .map_err(std::io::Error::from)
        .and_then(|bytes| std::fs::write(&written, bytes))
        .and_then(|()| std::fs::rename(&written, &file));
    if sent.is_err() {
        return false;
    }
    let end = Instant::now() + patience;
    while file.exists() {
        if Instant::now() > end {
            // (taken just now, if it is not there to remove)
            return std::fs::remove_file(&file).is_err();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| entry.path())
        .filter(|file| file.extension().is_some_and(|e| e == "json"))
        .collect()
}

/// Whether something given in `folder` is not taken yet.
pub fn waits(folder: &Path) -> bool {
    !files(folder).is_empty()
}

/// The folder of a build, removed with it.
pub struct Inbox(PathBuf);

impl Inbox {
    pub fn new() -> std::io::Result<Self> {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let folder = std::env::temp_dir().join(format!(
            "bemu-build-{}-{number}-{now:x}",
            std::process::id()
        ));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        // (one that exists is someone else's: an error)
        builder.create(&folder)?;
        Ok(Self(folder))
    }

    /// The build started by `command` knows it.
    pub fn tell(&self, command: &mut std::process::Command) {
        command.env(FOLDER, &self.0);
    }

    pub fn folder(&self) -> &Path {
        &self.0
    }

    /// What was given since the last time.
    pub fn take(&self) -> Vec<Start> {
        let mut given = Vec::new();
        for file in files(&self.0) {
            let start = std::fs::read(&file)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok());
            if std::fs::remove_file(&file).is_ok() {
                given.extend(start);
            }
        }
        given
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn read(line: &str) -> Option<Start> {
        Start::read(line.split(' ').map(str::to_owned))
    }

    #[test]
    fn what_bndbuild_starts_is_read() {
        let start = read(
            "--window --dsk /a/demo.dsk --sym=/a/demo.sym --ram 128 --crtc 1 --type run\"demo\\n",
        )
        .unwrap();
        assert!(
            start.discs[0].as_deref().unwrap().ends_with("demo.dsk") && start.discs[1].is_none()
        );
        assert_eq!(
            (start.ram.as_deref(), start.crtc.as_deref()),
            (Some("128"), Some("1"))
        );
        assert_eq!(
            (start.symbols.len(), start.typed.as_deref()),
            (1, Some("run\"demo\n"))
        );
        // from the folder of the one that asks
        let sna = read("--sna demo.sna").unwrap().snapshot.unwrap();
        assert!(Path::new(&sna).is_absolute());
        // another window: a robot's, other ROMs
        assert_eq!(read("--window --dsk a.dsk --debug-server"), None);
        assert_eq!(read("--dsk"), None);
    }

    #[test]
    fn what_is_given_is_taken_once() {
        let inbox = Inbox::new().unwrap();
        let folder = inbox.0.clone();
        let start = read("--dsk /a.dsk").unwrap();
        let giver = {
            let (folder, start) = (folder.clone(), start.clone());
            std::thread::spawn(move || give_to(&folder, &start, Duration::from_secs(20)))
        };
        let taken = loop {
            let taken = inbox.take();
            if !taken.is_empty() {
                break taken;
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(taken, [start.clone()]);
        assert!(giver.join().unwrap() && inbox.take().is_empty());
        // nobody takes it: the window is its own
        assert!(!give_to(&folder, &start, Duration::ZERO) && inbox.take().is_empty());
        drop(inbox);
        assert!(!folder.exists());
    }
}
