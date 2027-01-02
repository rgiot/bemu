//! Do these games start, and do they react to the joystick or the keyboard? Each is started as the
//! Android app starts it ([`Machine`], its autorun), led through its title and its menu as its line says, and asked.
//!
//! ```sh
//! cargo run --release -p bemu-commands --example playable -- LIST FOLDER OUT [WORDS OF A TITLE]
//! ```
//!
//! `LIST` has a game per line: its title, its file (looked for by its name in `FOLDER`) and what to
//! press (`1 fire wait space!`, `!`: held for long, `wait50`: for 50 frames, `disc2`: the
//! second disc in the drive, `?` at the end: say
//! every key it hears), between tabs. `OUT` gets a
//! picture of each screen, what was done as a CSL script, and `report.tsv`. The games are not part of bemu, and are not to be.
//!
//! `OUT/kept` has the machine after each step, for the next run: delete it when the emulator changes.
//!
//! The emulation is deterministic: from a machine saved, a run with a control held and a run
//! without it show the same pictures unless the game reacts. So "plays" says that the left and the
//! right (or the keys) each change what is seen, not that the game can be finished.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use bemu_commands::machine::{Config, Input, JOY_DOWN, JOY_FIRE2, JOY_LEFT, JOY_RIGHT, JOY_UP, Machine};
use image::RgbImage;

/// How long a control is held, and how long the screen is watched from then: first, then when
/// nothing answered (a title that reads the keys between two of its effects).
const BRIEFLY: (usize, usize) = (25, 50);
const LONG: (usize, usize) = (125, 200);
/// The drive is silent that long: the game is loaded.
const SILENT: usize = 200;
const LOADING: usize = 50 * 90;
/// A frame of the CPC, in microseconds.
const FRAME_US: usize = 19_968;

#[derive(Clone, Copy, PartialEq)]
enum Press {
    Joystick(u8),
    Key(u8),
}

/// The firmware's number of each key, by its name here.
const KEYS: [(&str, u8); 32] = [
    ("space", 47), ("return", 18), ("1", 64), ("2", 65), ("0", 32), ("3", 57), ("4", 56), ("5", 49), ("s", 60),
    ("j", 45), ("f1", 13), ("f0", 15), ("enter", 6), ("n", 46), ("y", 43), ("k", 37), ("q", 67), ("a", 69), ("o", 34),
    ("p", 27), ("z", 71), ("x", 63), ("left", 8), ("right", 1), ("up", 0), ("down", 2), ("copy", 9), ("esc", 66),
    ("m", 38), ("e", 58), ("c", 62), ("g", 52),
];
/// No game is played with these three: where two of them do something, any key does, or a name is typed.
const ANY_KEY: [&str; 3] = ["4", "e", "f0"];
/// Left, right, up, down, by who reads them.
const CONTROLS: [(&str, [&str; 4]); 4] = [
    ("joystick", ["joy-left", "joy-right", "joy-up", "joy-down"]),
    ("cursors", ["left", "right", "up", "down"]),
    ("qaop", ["o", "p", "q", "a"]),
    ("zx", ["z", "x", "k", "m"]),
];

fn press(name: &str) -> Press {
    if let Some(number) = name.strip_prefix('#') {
        return Press::Key(number.parse().expect("a key's number"));
    }
    match name {
        // (the button of a one-button joystick)
        "fire" => Press::Joystick(JOY_FIRE2),
        "joy-left" => Press::Joystick(JOY_LEFT),
        "joy-right" => Press::Joystick(JOY_RIGHT),
        "joy-up" => Press::Joystick(JOY_UP),
        "joy-down" => Press::Joystick(JOY_DOWN),
        _ => Press::Key(KEYS.iter().find(|(key, _)| *key == name).unwrap_or_else(|| panic!("{name}: not a control")).1),
    }
}

fn hold(input: &Input, control: Option<Press>) {
    input.release_keys();
    input.joystick(0, 0);
    match control {
        Some(Press::Joystick(bits)) => input.joystick(0, bits),
        Some(Press::Key(index)) => input.key(index, true),
        None => {}
    }
}

struct Game<'a> {
    machine: Machine,
    input: Input,
    saved: PathBuf,
    sd: PathBuf,
    out: &'a Path,
    name: String,
    pictures: usize,
    /// What was done, as a CSL script, and the frames run since its last line.
    script: String,
    waited: usize,
}

impl Game<'_> {
    fn run(&mut self, frames: usize) {
        self.waited += frames;
        for _ in 0..frames {
            self.machine.run_frame_hidden(&self.input);
        }
    }

    /// `line` in the script, after the wait there was.
    fn say(&mut self, line: &str) {
        if self.waited > 0 {
            self.script.push_str(&format!("wait {}\n", self.waited * FRAME_US));
            self.waited = 0;
        }
        self.script.push_str(line);
        self.script.push('\n');
    }

    /// `control` held for `frames`, in the script too.
    fn press(&mut self, control: &str, frames: usize) {
        let held = press(control);
        hold(&self.input, Some(held));
        match held {
            Press::Joystick(_) => {
                let what = control.trim_start_matches("joy-").replace("fire", "fire2");
                self.say(&format!("joystick 0 {what}"));
                self.run(frames);
                self.say("joystick 0");
            }
            Press::Key(_) => {
                let text = match control {
                    "space" => " ".to_owned(),
                    "return" => r"\(RET)".to_owned(),
                    "enter" => r"\(ENT)".to_owned(),
                    "copy" => r"\(COP)".to_owned(),
                    "esc" => r"\(ESC)".to_owned(),
                    "left" | "right" | "up" | "down" => format!(r"\(AR{})", control[..1].to_uppercase()),
                    key if key.len() == 2 => format!(r"\(FN{})", &key[1..]),
                    key => key.to_owned(),
                };
                self.say(&format!("key_delay {} {FRAME_US} {FRAME_US}\nkey_output '{text}'", frames * FRAME_US));
                self.run(frames);
                // (the script waits for the key, and for a frame more, which the next wait has not)
                self.waited = 0;
                self.run(1);
                self.waited = 0;
            }
        }
        hold(&self.input, None);
    }

    /// Until the drive has been silent for a while; false: it never was.
    fn loaded(&mut self) -> bool {
        let mut silent = 0;
        for _ in 0..LOADING {
            self.run(1);
            let busy = self.machine.motherboard.fdc().motor() || self.machine.typing();
            silent = if busy { 0 } else { silent + 1 };
            if silent >= SILENT {
                return true;
            }
        }
        false
    }

    fn picture(&mut self) -> Option<RgbImage> {
        // (the monitor settles on the picture)
        self.waited += 30;
        (0..30).filter_map(|_| self.machine.run_frame(&self.input)).last()
    }

    fn keep_picture(&mut self, what: &str) {
        if let Some(picture) = self.picture() {
            let file = self.out.join(format!("{}-{:02}-{what}.png", self.name, self.pictures));
            self.pictures += 1;
            let _ = image::imageops::thumbnail(&picture, 384, 272).save(file);
        }
    }

    /// What the machine saved shows while `control` is held, then released; no longer than it takes
    /// to differ from `alone` (what it shows untouched).
    fn seen(&self, control: Option<&str>, (held, watched): (usize, usize), alone: &[u64]) -> Option<Vec<u64>> {
        let mut machine = Machine::restore(self.machine.config.clone(), self.sd.clone(), &self.saved)?;
        let input = Input::default();
        hold(&input, control.map(press));
        let mut seen = Vec::new();
        for frame in 0..watched {
            if frame == held {
                hold(&input, None);
            }
            if frame % 8 == 7 {
                let mut hash = DefaultHasher::new();
                machine.run_frame(&input).map(|picture| picture.as_raw().hash(&mut hash));
                seen.push(hash.finish());
                if alone.get(seen.len() - 1).is_some_and(|before| Some(before) != seen.last()) {
                    break;
                }
            } else {
                machine.run_frame_hidden(&input);
            }
        }
        Some(seen)
    }

    /// Whether the game does something else while `control` is held than `alone`.
    fn reacts(&self, control: &str, how_long: (usize, usize), alone: &[u64]) -> bool {
        self.seen(Some(control), how_long, alone).is_some_and(|seen| seen != alone)
    }

    /// Any key does something: a title that waits for one, or a name or an answer typed.
    fn any_key(&self, alone: &[u64]) -> bool {
        ANY_KEY.iter().filter(|key| self.reacts(key, BRIEFLY, alone)).count() >= 2
    }

    /// Every key of the matrix that does something, by the firmware's number.
    fn keys(&self, alone: &[u64]) -> String {
        let heard = (0..80).filter(|key| self.reacts(&format!("#{key}"), BRIEFLY, alone));
        heard.map(|key| key.to_string()).collect::<Vec<_>>().join(",")
    }

    /// Who the game listens to, as far as it can be told: the sets of controls whose left and right
    /// do something, each its own; with how many of their directions do.
    fn listens(&self, alone: &[u64]) -> Vec<(&'static str, usize)> {
        let mut heard = Vec::new();
        for (who, controls) in CONTROLS {
            let [left, right] = [controls[0], controls[1]].map(|control| self.seen(Some(control), BRIEFLY, &[]).unwrap_or_default());
            if left != alone && right != alone && left != right {
                heard.push((who, 2 + controls[2..].iter().filter(|control| self.reacts(control, BRIEFLY, alone)).count()));
            }
        }
        heard
    }

    fn tap(&mut self, control: &str, held: usize) {
        self.press(control, held);
        self.run(100);
        self.loaded();
    }
}

struct Report {
    verdict: &'static str,
    listens: String,
    /// The keys heard where it ended.
    keys: String,
}

fn play(title: &str, file: &Path, led: &str, out: &Path, work: &Path) -> Result<Report, String> {
    let name: String = title.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let sd = work.join(format!("{name}-sd"));
    std::fs::create_dir_all(&sd).map_err(|e| e.to_string())?;
    let config = Config { audio: false, ..Config::default() };
    let mut machine = Machine::new(config, sd.clone())?;
    let typed = machine.load(&file.file_name().unwrap_or_default().to_string_lossy(), bytes)?;
    let disc = machine.discs().discs.iter().find(|disc| disc.in_drive).map(|disc| disc.name.clone()).unwrap_or_default();
    let mut game = Game { machine, input: Input::default(), saved: work.join(&name), sd, out, name, pictures: 0, script: String::new(), waited: 0 };
    let typed = typed.unwrap_or_default();
    game.script = format!(
        "; {title}\n; {}\ncsl_version 1.6\nreset\nwait 3000000\nkey_delay 70000 70000 400000\ndisk_insert '{disc}'\nkey_output '{}'\n",
        file.file_name().unwrap_or_default().to_string_lossy(), typed.trim(),
    );

    // what was done the last time is not done again: the machine was kept after each step
    let steps: Vec<&str> = led.split_whitespace().filter(|step| *step != "?").collect();
    let kept = |done: usize| work.join(format!("{}-{done}-{:016x}", game.name, {
        let mut hash = DefaultHasher::new();
        (file, &steps[..done]).hash(&mut hash);
        hash.finish()
    }));
    let places: Vec<PathBuf> = (0..=steps.len()).map(kept).collect();
    let done = (0..=steps.len()).rev().find(|done| places[*done].with_extension("script").is_file());
    let keep = |game: &mut Game, done: usize| -> Result<(), String> {
        game.machine.save_state(&places[done])?;
        std::fs::write(places[done].with_extension("script"), format!("{}\n{}", game.waited, game.script)).map_err(|e| e.to_string())
    };
    if let Some(done) = done {
        let said = std::fs::read_to_string(places[done].with_extension("script")).map_err(|e| e.to_string())?;
        let (waited, script) = said.split_once('\n').ok_or("a machine kept is not whole")?;
        game.machine = Machine::restore(game.machine.config.clone(), game.sd.clone(), &places[done]).ok_or("a machine kept cannot be read")?;
        game.waited = waited.parse().unwrap_or_default();
        game.script = script.to_owned();
        game.pictures = done + 1;
    } else {
        // (a game may leave the motor on for good: what it shows then tells)
        game.loaded();
        game.keep_picture("loaded");
        keep(&mut game, 0)?;
    }
    for (at, control) in steps.iter().enumerate().skip(done.unwrap_or(0)) {
        if let Some(frames) = control.strip_prefix("wait") {
            game.run(frames.parse().unwrap_or(250));
        } else if let Some(disc) = control.strip_prefix("disc") {
            let name = game.machine.change_disc(disc.parse::<usize>().map_err(|e| e.to_string())? - 1)?;
            game.say(&format!("disk_insert '{name}'"));
            game.run(50);
        } else {
            let (control, held) = control.strip_suffix('!').map_or((*control, 10), |control| (control, LONG.0));
            game.tap(control, held);
        }
        game.keep_picture(control.trim_end_matches('!'));
        keep(&mut game, at + 1)?;
    }
    game.say("screenshot");
    std::fs::write(out.join(format!("{}.csl", game.name)), &game.script).map_err(|e| e.to_string())?;

    game.machine.save_state(&game.saved)?;
    let alone = game.seen(None, BRIEFLY, &[]).ok_or("the machine saved cannot be read")?;
    let listens = game.listens(&alone).iter().map(|(who, moved)| format!("{who}:{moved}")).collect::<Vec<_>>().join(" ");
    let verdict = if game.any_key(&alone) { "any key" } else if listens.is_empty() { "nothing" } else { "plays" };
    Ok(Report { verdict, listens, keys: if led.ends_with('?') { game.keys(&alone) } else { String::new() } })
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [list, folder, out, words @ ..] = arguments.as_slice() else {
        eprintln!("playable LIST FOLDER OUT [WORDS OF A TITLE]");
        std::process::exit(2);
    };
    let (folder, out) = (Path::new(folder), Path::new(out));
    let work = out.join("kept");
    std::fs::create_dir_all(out).expect("the folder of the pictures");
    std::fs::create_dir_all(&work).expect("a folder to work in");
    let list = std::fs::read_to_string(list).expect("the list of the games");
    let games: Vec<Vec<&str>> = list
        .lines()
        .filter(|line| !line.trim().is_empty() && words.iter().all(|word| line.to_lowercase().contains(&word.to_lowercase())))
        .map(|line| line.split('\t').collect())
        .collect();
    let report = Mutex::new(std::fs::File::create(out.join("report.tsv")).expect("the report"));
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
            scope.spawn(|| {
                while let Some(game) = games.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (title, path) = (game[0], game.get(1).copied().unwrap_or_default());
                    let file = folder.join(path.rsplit('/').next().unwrap_or(path));
                    let line = match play(title, &file, game.get(2).copied().unwrap_or_default(), out, &work) {
                        Ok(r) => format!("{title}\t{}\t{}\t{}", r.verdict, r.listens, r.keys),
                        Err(e) => format!("{title}\tfailed\t\t{e}"),
                    };
                    println!("{line}");
                    let _ = writeln!(report.lock().unwrap(), "{line}");
                }
            });
        }
    });
}
