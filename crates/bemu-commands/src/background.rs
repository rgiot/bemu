//! What a command gets from the network, had in the background: the window goes on meanwhile.
//!
//! A command asks for its files with [`prepared`]. On a [`crate::commands::CommandBus`] that works
//! in the background ([`crate::commands::CommandBus::in_background`]), one that has to be downloaded
//! ends the command there; a thread gets it, then the command runs again and finds it. Elsewhere
//! (a terminal, a test) the command waits for it. What a command does before its files are there it
//! does twice: they are asked for first.
#![allow(dead_code)] // (a build may have nothing to download)

use std::cell::{Cell, RefCell};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Mutex;

type Work<T> = Box<dyn FnOnce() -> Result<T, String> + Send>;

/// How what was asked for ended: what it is, and why it failed if it did.
pub(crate) type Ended = (String, Result<(), String>);

/// A command being run by a bus that works in the background.
#[derive(Default)]
pub(crate) struct Run {
    /// What the runs before this one asked for.
    pub ended: Vec<Ended>,
    /// What this one waits for: it is to be run again.
    pub awaited: Option<(String, Work<()>)>,
    /// What goes on after it.
    pub jobs: Vec<(String, Work<String>)>,
}

thread_local! {
    static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
    /// The network is not for this thread now, and whether it was wanted.
    static OFF_LINE: Cell<Option<bool>> = const { Cell::new(None) };
}

/// `run` with what a command it runs asks for left in the [`Run`].
pub(crate) fn during<T>(ended: Vec<Ended>, run: impl FnOnce() -> T) -> (T, Run) {
    RUN.set(Some(Run { ended, ..Run::default() }));
    let result = run();
    (result, RUN.take().unwrap_or_default())
}

/// To ask before the network is used: an error when the download is for the background.
pub(crate) fn may_download() -> Result<(), String> {
    OFF_LINE.with(|off_line| match off_line.get() {
        Some(_) => {
            off_line.set(Some(true));
            Err("it has to be downloaded".to_owned())
        }
        None => Ok(()),
    })
}

/// What `work` gives, `what` naming it; an error, and [`awaited`], when it is left to the background.
pub(crate) fn prepared<T>(what: &str, work: impl Fn() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let ended = RUN.with_borrow(|run| {
        let run = run.as_ref()?;
        Some(run.ended.iter().find(|(name, _)| name == what).map(|(_, end)| end.clone()))
    });
    match ended {
        None | Some(Some(Ok(()))) => work(),
        Some(Some(Err(e))) => Err(e),
        Some(None) => {
            OFF_LINE.set(Some(false));
            let result = work();
            if OFF_LINE.take() != Some(true) {
                return result;
            }
            RUN.with_borrow_mut(|run| {
                if let Some(run) = run {
                    run.awaited = Some((what.to_owned(), Box::new(move || work().map(drop))));
                }
            });
            Err(format!("{what}: being downloaded"))
        }
    }
}

/// The command running is to stop there: it runs again once what it asked for is there.
pub(crate) fn awaited() -> bool {
    RUN.with_borrow(|run| run.as_ref().is_some_and(|run| run.awaited.is_some()))
}

/// `work`, `what` naming it: its message, or none when it goes on in the background, its message
/// reported at its end.
pub(crate) fn job(what: &str, work: impl FnOnce() -> Result<String, String> + Send + 'static) -> Option<Result<String, String>> {
    let work = RUN.with_borrow_mut(|run| match run {
        Some(run) => {
            run.jobs.push((what.to_owned(), Box::new(work)));
            None
        }
        None => Some(work),
    })?;
    Some(work())
}

/// The end of a work of the background.
pub(crate) enum End {
    Prepared(Ended),
    Job(String, Result<String, String>),
}

/// The threads of a bus.
pub(crate) struct Background {
    ends: Receiver<End>,
    sender: Sender<End>,
}

impl Default for Background {
    fn default() -> Self {
        let (sender, ends) = std::sync::mpsc::channel();
        Self { ends, sender }
    }
}

impl Background {
    /// What ended since the last call.
    pub fn ended(&self) -> Vec<End> {
        self.ends.try_iter().collect()
    }

    pub fn prepare(&self, what: String, work: Work<()>) {
        self.start(move || End::Prepared((what, whole(work))));
    }

    pub fn work(&self, what: String, work: Work<String>) {
        self.start(move || End::Job(what, whole(work)));
    }

    fn start(&self, work: impl FnOnce() -> End + Send + 'static) {
        // one at a time: two of them may be for the same files
        static ONE: Mutex<()> = Mutex::new(());
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let _one = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let _ = sender.send(work());
        });
    }
}

/// Whatever happens in `work`, it ends.
fn whole<T>(work: Work<T>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("it stopped on an error of its own".to_owned()))
}
