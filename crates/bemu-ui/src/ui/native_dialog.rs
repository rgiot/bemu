//! The system's own file dialogs (rfd: NSOpenPanel, the Windows common dialogs, the desktop portal
//! of Linux) for the commands that open or save a file or choose a folder. The dialog is modal:
//! the emulation waits for the answer. A Linux with neither a portal nor zenity has none, which rfd
//! answers as a cancel: bemu's own browser is asked instead.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use bemu_commands::commands::{ArgKind, ArgPrompt};

use super::files::{last_folder, remember_folder_of};

/// The answer to a dialog.
pub(super) enum Answer<T> {
    Chosen(T),
    Cancelled,
    /// The system has no dialog.
    Unavailable,
}

/// Nobody cancels a dialog this soon: it was not shown.
const TOO_SOON: Duration = Duration::from_millis(200);

/// What the dialog that `show` opens answers.
fn answer<T>(show: impl FnOnce() -> Option<T>) -> Answer<T> {
    let start = Instant::now();
    match show() {
        Some(chosen) => Answer::Chosen(chosen),
        None if start.elapsed() < TOO_SOON => Answer::Unavailable,
        None => Answer::Cancelled,
    }
}

/// What the user chose for `question`, of a file or a folder.
pub(super) fn ask(question: &ArgPrompt) -> Answer<PathBuf> {
    answer(|| show(question))
}

fn show(question: &ArgPrompt) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(question.title);
    if let Some(folder) = last_folder() {
        dialog = dialog.set_directory(folder);
    }
    let chosen = match question.kind {
        ArgKind::OpenFile(extensions) => {
            if !extensions.is_empty() {
                dialog = dialog.add_filter("Supported files", extensions);
            }
            dialog.pick_file()
        }
        ArgKind::SaveFile(extensions, name) => {
            if !extensions.is_empty() {
                dialog = dialog.add_filter("Supported files", extensions);
            }
            dialog.set_file_name(name).save_file()
        }
        ArgKind::Folder => dialog.pick_folder(),
        _ => None,
    }?;
    if question.kind == ArgKind::Folder {
        // the folder itself next time, as `pick_folder` and the egui browser keep it
        remember_folder_of(&chosen.join("file"));
    } else {
        remember_folder_of(&chosen);
    }
    Some(chosen)
}

/// Files of the host to open.
pub(super) fn pick_files(title: &str) -> Answer<Vec<PathBuf>> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if let Some(folder) = last_folder() {
        dialog = dialog.set_directory(folder);
    }
    let answer = answer(|| dialog.pick_files());
    if let Answer::Chosen(files) = &answer {
        if let Some(first) = files.first() {
            remember_folder_of(first);
        }
    }
    answer
}

/// A folder of the host.
pub(super) fn pick_folder(title: &str) -> Answer<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if let Some(folder) = last_folder() {
        dialog = dialog.set_directory(folder);
    }
    let answer = answer(|| dialog.pick_folder());
    if let Answer::Chosen(folder) = &answer {
        // the folder itself next time (`remember_folder_of` keeps a file's folder)
        remember_folder_of(&folder.join("file"));
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cancel_at_once_is_no_dialog() {
        assert!(matches!(answer(|| Some(1)), Answer::Chosen(1)));
        assert!(matches!(answer(|| None::<u8>), Answer::Unavailable));
        let slow = || {
            std::thread::sleep(TOO_SOON);
            None::<u8>
        };
        assert!(matches!(answer(slow), Answer::Cancelled));
    }
}
