//! A bndbuild project (`bndbuild.yml`, `*.bnd`, `*.build`): its targets, and one of them built. It
//! runs in a process of its own: bndbuild changes the current folder, which is the emulator's too,
//! and a build that never ends can be stopped. The program is the user's own `bndbuild`, or their
//! `cpclib-lsp`, which is one too; else bemu's own, started with [`ASKED`].

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpclib_bndbuild::cpclib_common::clap::Parser;
use cpclib_bndbuild::BndBuildArgs;

use crate::cpclib_tools::Tool;
use crate::language_server::in_path;
use crate::ansi::{self, Style};
use crate::handover::{Inbox, Start};
use crate::tool_output::plain;

/// What makes the `bemu` program bndbuild, as its first argument (the others are bndbuild's).
pub const ASKED: &str = "--bndbuild";

/// The stack of bndbuild's thread: basm parses by recursion.
const STACK: usize = 64 << 20;

/// The most lines of a build kept: the last ones.
const LINES: usize = 20_000;

/// This process as bndbuild, if its first argument is [`ASKED`]: its exit code.
pub fn asked() -> Option<i32> {
    let mut args = std::env::args_os();
    let name = args.next()?;
    args.next().filter(|first| first == ASKED)?;
    let args: Vec<_> = std::iter::once(name).chain(args).collect();
    let run = move || {
        let args = match BndBuildArgs::try_parse_from(args) {
            Ok(args) => args,
            Err(e) => {
                let _ = e.print();
                return e.exit_code();
            }
        };
        let observer = cpclib_bndbuild::event::BndBuilderObserverRc::new_default();
        match cpclib_bndbuild::process_with_observer(&args, observer) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("Failure\n{e}");
                1
            }
        }
    };
    let thread = std::thread::Builder::new().stack_size(STACK).spawn(run).ok()?;
    Some(thread.join().unwrap_or(101))
}

/// The bndbuild used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bndbuild {
    program: PathBuf,
    first: Option<&'static str>,
}

impl Bndbuild {
    /// The `bndbuild` of the `PATH`, else the one downloaded, else `server` or the `cpclib-lsp` of the `PATH`, else bemu.
    pub fn find(server: Option<&Path>) -> Result<Self, String> {
        if let Some(program) = in_path("bndbuild").or_else(|| Tool::Bndbuild.downloaded()) {
            return Ok(Self { program, first: None });
        }
        if let Some(program) = server.map(Path::to_owned).or_else(crate::language_server::find) {
            return Ok(Self { program, first: Some("bndbuild") });
        }
        std::env::current_exe()
            .map(|program| Self { program, first: Some(ASKED) })
            .map_err(|e| e.to_string())
    }

    /// Whether there is one of its own on this machine: not downloaded, nor a program that has it.
    pub fn on_path() -> bool {
        in_path("bndbuild").is_some()
    }

    /// Where it comes from, for the user.
    pub fn told(&self) -> String {
        match self.first {
            Some(ASKED) => "bemu's own bndbuild".into(),
            Some(first) => format!("{} {first}", self.program.display()),
            None => self.program.display().to_string(),
        }
    }

    /// It at work on `file`, in its folder.
    fn command(&self, file: &Path) -> Result<Command, String> {
        let file = std::path::absolute(file).map_err(|e| e.to_string())?;
        let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
            return Err(format!("{}: not a file", file.display()));
        };
        let mut command = Command::new(&self.program);
        command
            .args(self.first)
            .arg("-f")
            .arg(name)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // no console
            command.creation_flags(0x0800_0000);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // stopped with what it started
            command.process_group(0);
        }
        Ok(command)
    }
}

/// A target of a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// What it is made of.
    pub from: String,
    /// What its rule says of it.
    pub help: String,
}

/// The targets of a project being asked.
pub struct List(Receiver<Result<Vec<Target>, String>>);

impl List {
    pub fn start(bndbuild: &Bndbuild, file: &Path, done: impl FnOnce() + Send + 'static) -> Result<Self, String> {
        let mut command = bndbuild.command(file)?;
        command.arg("--list");
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let listed = command.output().map_err(|e| e.to_string()).and_then(|output| {
                if output.status.success() {
                    return Ok(targets(&String::from_utf8_lossy(&output.stdout)));
                }
                let said = plain(&String::from_utf8_lossy(&output.stderr));
                let said = said.trim();
                let said = said.strip_prefix("Failure").unwrap_or(said).trim();
                Err(if said.is_empty() { output.status.to_string() } else { said.to_owned() })
            });
            let _ = sender.send(listed);
            done();
        });
        Ok(Self(receiver))
    }

    /// The targets, once (`None`: not yet).
    pub fn poll(&self) -> Option<Result<Vec<Target>, String>> {
        match self.0.try_recv() {
            Ok(listed) => Some(listed),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("bndbuild stopped".into())),
        }
    }
}

/// What `--list` prints: `target: dependencies`, then what the rule says after a tab.
fn targets(listed: &str) -> Vec<Target> {
    let mut targets: Vec<Target> = Vec::new();
    for line in plain(listed).lines() {
        if let Some(help) = line.strip_prefix('\t') {
            if let Some(target) = targets.last_mut() {
                if !target.help.is_empty() {
                    target.help.push('\n');
                }
                target.help.push_str(help.trim_end());
            }
        } else if let Some((name, from)) = line.split_once(": ").or_else(|| line.strip_suffix(':').map(|name| (name, "")))
        {
            targets.push(Target {
                name: name.trim().to_owned(),
                from: from.trim().to_owned(),
                help: String::new(),
            });
        }
    }
    targets
}

/// What of a project is built.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Wanted {
    /// Its own choice: its first target.
    #[default]
    Default,
    Target(String),
    /// One command, from 0, of the rule of a target, and nothing else.
    Command(String, usize),
}

impl Wanted {
    /// A target by its name (none: the default one), or only a command of its rule.
    pub fn of(target: &str, command: Option<usize>) -> Self {
        match command {
            _ if target.is_empty() => Self::Default,
            Some(command) => Self::Command(target.to_owned(), command),
            None => Self::Target(target.to_owned()),
        }
    }

    fn args(&self) -> Vec<String> {
        match self {
            Self::Default => Vec::new(),
            // after --, a target is not an option
            Self::Target(target) => vec!["--".into(), target.clone()],
            Self::Command(target, number) => vec![format!("--only-task={target}:{number}")],
        }
    }

    /// For the user.
    pub fn told(&self) -> String {
        match self {
            Self::Default => "The default target".into(),
            Self::Target(target) => target.clone(),
            Self::Command(target, number) => format!("Command {} of {target}", number + 1),
        }
    }
}

/// A line a build said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    pub line: ansi::Line,
    /// It says what went wrong.
    pub error: bool,
}

impl Said {
    pub fn error(text: &str) -> Self {
        Self {
            line: ansi::line(text, &mut Style::default()),
            error: true,
        }
    }

    pub fn text(&self) -> &str {
        &self.line.text
    }
}

/// Whether `text` is the head of an error, as bndbuild, basm and most compilers say it.
fn is_error(text: &str) -> bool {
    let text = text.trim_start();
    let starts = |start: &str| {
        text.get(..start.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(start))
    };
    starts("[FAIL]")
        || starts("Failure")
        || ["error", "fatal error"].iter().any(|word| {
            starts(word) && text[word.len()..].starts_with([':', '['])
                || text.contains(&format!(" {word}: "))
        })
}

enum Event {
    Line(Said),
    End(Result<(), String>),
}

/// A target being built.
pub struct Job {
    child: Arc<Mutex<Child>>,
    events: Receiver<Event>,
    pub lines: Vec<Said>,
    ended: bool,
    /// Where a bemu it starts leaves what it is asked (`None`: it opens its own window).
    inbox: Option<Inbox>,
}

impl Job {
    /// Build `wanted` of `file`; `wake` is called when it said something.
    pub fn start(
        bndbuild: &Bndbuild,
        file: &Path,
        wanted: &Wanted,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let mut command = bndbuild.command(file)?;
        command.args(wanted.args());
        let inbox = Inbox::new().ok();
        if let Some(inbox) = &inbox {
            inbox.tell(&mut command);
        }
        let mut child = command.spawn().map_err(|e| format!("{}: {e}", bndbuild.told()))?;
        let (sender, events) = channel();
        let wake = Arc::new(wake);
        let readers = [
            read(child.stdout.take().expect("piped"), sender.clone(), wake.clone()),
            read(child.stderr.take().expect("piped"), sender.clone(), wake.clone()),
        ];
        let child = Arc::new(Mutex::new(child));
        let waited = child.clone();
        let folder = inbox.as_ref().map(|inbox| inbox.folder().to_owned());
        std::thread::spawn(move || {
            let mut given = false;
            let status = loop {
                // (once: the window takes it when it is drawn)
                let waits = folder.as_deref().is_some_and(crate::handover::waits);
                if waits && !given {
                    wake();
                }
                given = waits;
                let status = waited.lock().map(|mut child| child.try_wait());
                match status {
                    Ok(Ok(None)) => std::thread::sleep(Duration::from_millis(30)),
                    Ok(Ok(Some(status))) => break Ok(status),
                    Ok(Err(e)) => break Err(e.to_string()),
                    Err(e) => break Err(e.to_string()),
                }
            };
            // its last lines; what it left running may hold the pipes for ever
            for _ in 0..50 {
                if readers.iter().all(std::thread::JoinHandle::is_finished) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let end = status.and_then(|status| if status.success() { Ok(()) } else { Err(status.to_string()) });
            let _ = sender.send(Event::End(end));
            wake();
        });
        Ok(Self {
            child,
            events,
            lines: Vec::new(),
            ended: false,
            inbox,
        })
    }

    /// Take what it said; how it ended, once.
    pub fn poll(&mut self) -> Option<Result<(), String>> {
        loop {
            match self.events.try_recv() {
                Ok(Event::Line(line)) => {
                    if self.lines.len() >= LINES {
                        self.lines.drain(..LINES / 4);
                    }
                    self.lines.push(line);
                }
                Ok(Event::End(end)) => {
                    self.ended = true;
                    return Some(end);
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    return (!std::mem::replace(&mut self.ended, true)).then(|| Err("bndbuild was lost".into()));
                }
            }
        }
    }

    /// What the bemus it started are asked.
    pub fn starts(&self) -> Vec<Start> {
        self.inbox.as_ref().map(Inbox::take).unwrap_or_default()
    }

    /// Stop it, and what it started.
    pub fn stop(&self) {
        let Ok(mut child) = self.child.lock() else { return };
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        #[cfg(unix)]
        {
            let _ = Command::new("kill")
                .args(["-TERM", "--", &format!("-{}", child.id())])
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(windows)]
        {
            let _ = Command::new("taskkill")
                .args(["/F", "/T", "/PID", &child.id().to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = child.kill();
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if !self.ended {
            self.stop();
        }
    }
}

fn read(
    pipe: impl Read + Send + 'static,
    to: Sender<Event>,
    wake: Arc<impl Fn() + Send + Sync + 'static>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut pipe = BufReader::new(pipe);
        let mut line = Vec::new();
        let mut style = Style::default();
        while matches!(pipe.read_until(b'\n', &mut line), Ok(n) if n > 0) {
            let mut said = ansi::line(&String::from_utf8_lossy(&line), &mut style);
            line.clear();
            said.trim_end();
            let error = is_error(&said.text);
            if !said.text.is_empty() && to.send(Event::Line(Said { line: said, error })).is_err() {
                return;
            }
            wake();
        }
    })
}

/// The place `text` names: `src/main.asm:12`, `[main.asm:12:5]`, `C:\src\main.asm:12`.
pub fn place(text: &str) -> Option<(PathBuf, usize)> {
    text.match_indices(':').find_map(|(at, _)| {
        let digits: String = text[at + 1..].chars().take_while(char::is_ascii_digit).collect();
        let line: usize = digits.parse().ok().filter(|line| *line > 0)?;
        let before = &text[..at];
        let start = before
            .rfind(|c: char| c.is_whitespace() || "[](){}<>\"'`,;|".contains(c))
            .map_or(0, |at| at + before[at..].chars().next().map_or(1, char::len_utf8));
        let name = &before[start..];
        let (stem, extension) = name.rsplit_once('.')?;
        let named = !stem.is_empty()
            && !stem.contains("://")
            && (1..=8).contains(&extension.len())
            && extension.starts_with(|c: char| c.is_ascii_alphabetic())
            && extension.chars().all(|c| c.is_ascii_alphanumeric());
        named.then(|| (PathBuf::from(name), line))
    })
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn the_targets_are_read() {
        let listed = targets("all: hello.dsk\n\tEverything\n\tat once\nbroken.o: \nC:\\a.o: b c\nlast:\n");
        let names: Vec<&str> = listed.iter().map(|target| target.name.as_str()).collect();
        assert_eq!(names, ["all", "broken.o", "C:\\a.o", "last"]);
        assert_eq!((listed[0].from.as_str(), listed[0].help.as_str()), ("hello.dsk", "Everything\nat once"));
        assert_eq!(listed[2].from, "b c");
    }

    #[test]
    fn errors_are_told_apart() {
        for text in [
            "[FAIL] a.bin",
            "Failure",
            "error: Unknown symbol",
            "main.c:3:1: error: no",
            "Error[E1]: x",
        ] {
            assert!(is_error(text), "{text}");
        }
        for text in [
            "[1/2] Handle error.bin",
            "\t$ basm errors.asm",
            "errors: 0",
            "> Done.",
            "é",
        ] {
            assert!(!is_error(text), "{text}");
        }
    }

    #[test]
    fn a_target_is_not_an_option() {
        assert_eq!(Wanted::Target("--clear".into()).args(), ["--", "--clear"]);
        assert_eq!(
            Wanted::Command("a.bin".into(), 1).args(),
            ["--only-task=a.bin:1"]
        );
    }

    #[test]
    fn places_are_found() {
        let at = |text: &str| place(text).map(|(file, line)| (file.display().to_string(), line));
        assert_eq!(at("[broken.o]\t   ┌─ src/bad.asm:7:5"), Some(("src/bad.asm".into(), 7)));
        assert_eq!(at("Error: [main.asm:12] what"), Some(("main.asm".into(), 12)));
        assert_eq!(at("C:\\src\\main.asm:12"), Some(("C:\\src\\main.asm".into(), 12)));
        assert_eq!(at("at 12:30, 1.5:3, http://a.b:80/"), None);
        assert_eq!(at("é:1 x.asm:0"), None);
    }

    /// bndbuild itself: `bndbuild` or `cpclib-lsp` on the `PATH`.
    #[test]
    #[ignore = "needs bndbuild or cpclib-lsp on the PATH"]
    fn a_project_is_built() {
        let folder = std::env::temp_dir().join(format!("bemu-build-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("bndbuild.yml");
        std::fs::write(
            &file,
            "- tgt: a.bin\n  dep: a.asm\n  help: The program\n  cmd: basm a.asm -o a.bin\n- tgt: b.bin\n  dep: b.asm\n  cmd: basm b.asm -o b.bin\n",
        )
        .unwrap();
        std::fs::write(folder.join("a.asm"), " org &4000\n ld a,1\n ret\n").unwrap();
        std::fs::write(folder.join("b.asm"), " org &4000\n ld a,\n").unwrap();
        let bndbuild = Bndbuild::find(None).unwrap();
        assert_ne!(bndbuild.first, Some(ASKED), "a test program is not bemu");
        let wait = |mut poll: Box<dyn FnMut() -> bool>| {
            let end = std::time::Instant::now() + Duration::from_secs(30);
            while !poll() {
                assert!(std::time::Instant::now() < end);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let list = List::start(&bndbuild, &file, || {}).unwrap();
        wait(Box::new(move || {
            let Some(listed) = list.poll() else { return false };
            let listed = listed.unwrap();
            assert!(listed.iter().any(|t| t.name == "a.bin" && t.help == "The program"), "{listed:?}");
            true
        }));
        let here = std::env::current_dir().unwrap();
        for (target, good) in [("a.bin", true), ("b.bin", false)] {
            let mut job =
                Job::start(&bndbuild, &file, &Wanted::Target(target.into()), || {}).unwrap();
            wait(Box::new(move || {
                let Some(end) = job.poll() else { return false };
                assert_eq!(end.is_ok(), good, "{:?}", job.lines);
                let placed = job.lines.iter().any(|line| {
                    place(line.text())
                        .is_some_and(|(file, line)| file.ends_with("b.asm") && line == 2)
                });
                assert_eq!(placed, !good, "{:?}", job.lines);
                true
            }));
        }
        assert_eq!(std::fs::read(folder.join("a.bin")).unwrap(), [0x3e, 1, 0xc9]);
        assert_eq!(std::env::current_dir().unwrap(), here);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A bemu a build starts leaves what it is asked to the window, and its colours and errors are read.
    #[cfg(unix)]
    #[test]
    fn what_a_build_starts_is_given() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("bemu-start-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("starts");
        let script = "#!/bin/sh\nf=$BEMU_BUILD_WINDOW/1\necho '{\"discs\":[\"/a.dsk\",null],\"symbols\":[],\"autorun\":true}' > $f.part\nmv $f.part $f.json\nwhile [ -e $f.json ]; do sleep 0.01; done\nprintf '\\033[32mgiven\\033[0m\\n'\necho 'error: no' >&2\n";
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bndbuild = Bndbuild {
            program,
            first: None,
        };
        let mut job = Job::start(
            &bndbuild,
            &folder.join("bndbuild.yml"),
            &Wanted::Default,
            || {},
        )
        .unwrap();
        let (mut starts, limit) = (
            Vec::new(),
            std::time::Instant::now() + Duration::from_secs(20),
        );
        let end = loop {
            starts.extend(job.starts());
            if let Some(end) = job.poll() {
                break end;
            }
            assert!(std::time::Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(end.is_ok() && starts.len() == 1 && starts[0].autorun);
        assert_eq!(starts[0].discs[0].as_deref(), Some("/a.dsk"));
        let mut lines: Vec<_> = job
            .lines
            .iter()
            .map(|said| (said.text(), said.error, said.line.styles.len()))
            .collect();
        lines.sort();
        assert_eq!(lines, [("error: no", true, 0), ("given", false, 1)]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// What a build started is stopped with it.
    #[cfg(unix)]
    #[test]
    fn a_build_is_stopped() {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::env::temp_dir().join(format!("bemu-stop-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("slow");
        std::fs::write(&program, "#!/bin/sh\necho started\nsleep 60\necho never\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bndbuild = Bndbuild { program, first: None };
        let started = std::time::Instant::now();
        let mut job = Job::start(
            &bndbuild,
            &folder.join("bndbuild.yml"),
            &Wanted::Default,
            || {},
        )
        .unwrap();
        let end = loop {
            if job
                .lines
                .first()
                .is_some_and(|line| line.text() == "started")
            {
                job.stop();
            }
            if let Some(end) = job.poll() {
                break end;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(end.is_err() && started.elapsed() < Duration::from_secs(20));
        assert_eq!(
            job.lines.iter().map(Said::text).collect::<Vec<_>>(),
            ["started"]
        );
        let _ = std::fs::remove_dir_all(&folder);
    }
}
