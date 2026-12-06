//! The system's own file dialogs (rfd: NSOpenPanel, the Windows common dialogs, the desktop portal
//! of Linux) for the commands that open or save a file or choose a folder. The dialog is modal:
//! the emulation waits for the answer.

use std::path::PathBuf;

use bemu_commands::commands::{ArgKind, ArgPrompt};

use super::files::{last_folder, remember_folder_of};

/// What the user chose for `question` (`None`: they cancelled, or it is no file question).
pub(super) fn ask(question: &ArgPrompt) -> Option<PathBuf> {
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
    remember_folder_of(&chosen);
    Some(chosen)
}
