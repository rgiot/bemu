//! A folder of the host's as a memory card: what its folders hold, and its paths.

use std::path::{Path, PathBuf};

/// A file or a folder of the card.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    /// Its size in bytes (0 for a folder).
    pub size: u32,
}

/// The name has one of these extensions (given in lower case, without their dot).
pub fn has_extension(name: &str, extensions: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extensions.iter().any(|e| extension.eq_ignore_ascii_case(e)))
}

/// Whether `part` names something in a folder, and only that: what a program gives cannot lead out
/// of the card (`..`, a separator, a drive of Windows).
pub fn is_name(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && !part.contains(['/', '\\', '\0'])
        && !(cfg!(windows) && part.contains(':'))
}

/// Give the file or folder `from` of a card the name `to`, which nothing else has: as FAT, and not
/// as the hosts that put a file in place of another.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    if from == to {
        return std::fs::metadata(from).map(drop);
    }
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to)
}

/// The parts of a path of the card. (`..` goes up, not above the card; what cannot be a name is
/// left out.)
pub fn components(path: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part if is_name(part) => parts.push(part.to_owned()),
            _ => {}
        }
    }
    parts
}

/// The host's path of a file or a folder of the card.
pub fn path_of(card: &Path, parts: &[String]) -> PathBuf {
    parts.iter().fold(card.to_owned(), |path, name| path.join(name))
}

/// The folders, then the files of a folder, each by name. What the host hides, and names that are
/// not Unicode, are left out.
pub fn list(folder: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            // (what a link leads to)
            let about = std::fs::metadata(entry.path()).ok()?;
            let folder = about.is_dir();
            let size = if folder { 0 } else { u32::try_from(about.len()).unwrap_or(u32::MAX) };
            (!name.starts_with('.')).then_some(Entry { name, folder, size })
        })
        .collect();
    entries.sort_by_key(|entry| (!entry.folder, entry.name.to_lowercase(), entry.name.clone()));
    entries
}
