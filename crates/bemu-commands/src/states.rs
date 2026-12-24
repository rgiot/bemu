//! The states kept under a name (File > Snapshot > Saved states): a snapshot and its picture each,
//! in the `states` folder of the configuration.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A state kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub name: String,
    pub snapshot: PathBuf,
    /// Its picture, if it has one.
    pub picture: Option<PathBuf>,
    pub kept: SystemTime,
}

/// The folder of the states.
pub fn folder() -> Option<PathBuf> {
    crate::session_store::config_dir().map(|dir| dir.join("states"))
}

/// `name` as a file can be named on any system.
fn file_name(name: &str) -> String {
    let name: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '-' } else { c })
        .take(80)
        .collect();
    let name = name.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_owned();
    if name.is_empty() { "State".to_owned() } else { name }
}

/// The states of `folder`, the latest first.
pub fn list(folder: &Path) -> Vec<State> {
    let mut states: Vec<State> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "sna"))
        .filter_map(|snapshot| {
            let picture = snapshot.with_extension("png");
            Some(State {
                name: snapshot.file_stem()?.to_string_lossy().into_owned(),
                kept: snapshot.metadata().and_then(|data| data.modified()).unwrap_or(SystemTime::UNIX_EPOCH),
                picture: picture.is_file().then_some(picture),
                snapshot,
            })
        })
        .collect();
    states.sort_by(|a, b| b.kept.cmp(&a.kept).then_with(|| a.name.cmp(&b.name)));
    states
}

/// Keep `sna` under `name`, or `name 2`... when it is taken: the file written.
pub fn keep(folder: &Path, name: &str, sna: &[u8]) -> Result<PathBuf, String> {
    let name = file_name(name);
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let file = (1..)
        .map(|n| if n == 1 { format!("{name}.sna") } else { format!("{name} {n}.sna") })
        .find(|file| !folder.join(file).exists())
        .unwrap_or_default();
    crate::session_store::write(folder, &file, sna)?;
    Ok(folder.join(file))
}

/// Delete the state kept under `name`, its picture with it.
pub fn delete(folder: &Path, name: &str) -> Result<(), String> {
    let state = list(folder)
        .into_iter()
        .find(|state| state.name == name.trim())
        .ok_or_else(|| format!("{name}: no such state"))?;
    if let Some(picture) = &state.picture {
        let _ = std::fs::remove_file(picture);
    }
    std::fs::remove_file(&state.snapshot).map_err(|e| format!("{}: {e}", state.snapshot.display()))
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_state_is_kept_listed_and_deleted() {
        let folder = std::env::temp_dir().join(format!("bemu-states-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        assert!(list(&folder).is_empty());
        let first = keep(&folder, "../Level 1", b"a").unwrap();
        assert_eq!(first.parent(), Some(&*folder));
        std::fs::write(first.with_extension("png"), b"p").unwrap();
        keep(&folder, "../Level 1", b"b").unwrap();
        let mut names: Vec<String> = list(&folder).into_iter().map(|state| state.name).collect();
        names.sort();
        assert_eq!(names, ["-Level 1", "-Level 1 2"]);
        delete(&folder, "-Level 1").unwrap();
        assert!(delete(&folder, "../Level 1").is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
