//! The files of the user written whole: a full disk or a crash in the middle of a save leaves the
//! file as it was, not half of the new one.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// Write `bytes` beside `path`, then rename: `path` has all of them or is as it was. A link is
/// followed, the permissions of a file there already are kept, and one that cannot be written to is
/// refused as `std::fs::write` does.
pub fn write_whole(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let (path, bytes) = (path.as_ref(), bytes.as_ref());
    let there = std::fs::canonicalize(path).ok();
    let target = there.as_deref().unwrap_or(path);
    let permissions = match std::fs::metadata(target) {
        Ok(metadata) if metadata.is_file() => {
            std::fs::OpenOptions::new().write(true).open(target)?;
            Some(metadata.permissions())
        }
        // (a pipe, a terminal: nothing to keep, nothing to rename; a folder: its error)
        Ok(_) => return std::fs::write(target, bytes),
        // a link to a file not made yet
        Err(_) if std::fs::symlink_metadata(target).is_ok() => return std::fs::write(target, bytes),
        Err(_) => None,
    };
    let partial = partial_name(target);
    let written = std::fs::write(&partial, bytes).and_then(|()| match &permissions {
        Some(permissions) => std::fs::set_permissions(&partial, permissions.clone()),
        None => Ok(()),
    });
    let done = written.and_then(|()| std::fs::rename(&partial, target));
    if let Err(error) = done {
        let _ = std::fs::remove_file(&partial);
        // a folder where no file can be made, but whose file can be written
        if permissions.is_some() && error.kind() == io::ErrorKind::PermissionDenied {
            return std::fs::write(target, bytes);
        }
        return Err(error);
    }
    Ok(())
}

/// A name beside `path` that no other bemu writes to.
fn partial_name(path: &Path) -> PathBuf {
    let mut name: OsString = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.partial", std::process::id()));
    path.with_file_name(name)
}

/// `spec` (a file, or `archive.zip#entry`) with the file's whole path, when the file is there: it is
/// found again whatever the folder bemu runs in. As it is else.
pub fn full(spec: &str) -> String {
    let ends = std::iter::once(spec.len()).chain(spec.rmatch_indices('#').map(|(at, _)| at));
    for end in ends {
        let (file, entry) = spec.split_at(end);
        if !file.is_empty() && std::path::Path::new(file).exists() {
            return match std::path::absolute(file) {
                Ok(file) => format!("{}{entry}", file.display()),
                Err(_) => spec.to_owned(),
            };
        }
    }
    spec.to_owned()
}

/// Whether `spec`, as [`full`] gives it, says where its file is: a bare name is a file that was
/// never on the disk, or one of a folder nobody knows.
pub fn is_placed(spec: &str) -> bool {
    std::path::Path::new(spec).is_absolute()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_written_whole_or_left_as_it_was() {
        let folder = std::env::temp_dir().join(format!("bemu_file_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.dsk");
        write_whole(&file, b"one").unwrap();
        write_whole(&file, b"two").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");

        // where the partial file cannot be made, the file is not touched
        let blocked = partial_name(&file);
        std::fs::create_dir(&blocked).unwrap();
        assert!(write_whole(&file, b"three").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        std::fs::remove_dir(&blocked).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let link = folder.join("link.dsk");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
            write_whole(&link, b"four").unwrap();
            assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink(), "the link stays one");
            assert_eq!(std::fs::read(&file).unwrap(), b"four");
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o640);
        }
        assert!(std::fs::read_dir(&folder).unwrap().all(|entry| {
            !entry.unwrap().file_name().to_string_lossy().ends_with(".partial")
        }));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

#[cfg(test)]
mod full_test {
    /// A relative name is made whole when its file is there, an archive's entry kept.
    #[test]
    fn a_file_that_is_there_has_its_whole_path() {
        // (the tests run in the crate's folder)
        let here = std::env::current_dir().unwrap();
        let toml = here.join("Cargo.toml").display().to_string();
        assert_eq!(super::full("Cargo.toml"), toml);
        assert_eq!(super::full("Cargo.toml#3/demo.dsk"), format!("{toml}#3/demo.dsk"));
        assert_eq!(super::full("Cargo.toml#a#b"), format!("{toml}#a#b"));
        assert_eq!(super::full(&toml), toml);
        assert_eq!(super::full("no such.dsk"), "no such.dsk");
        assert!(super::is_placed(&toml) && !super::is_placed("no such.dsk"));
    }
}
