//! What this build of bemu is called. Most are of a commit between two releases: they are named
//! by it, never by the version the next release will have, which the manifests already say. Only
//! a build of a commit with the tag of a version (`v1.0.0`) has that name too.

use std::ffi::CStr;

/// The commit it was built from, whole; empty when nothing tells (sources without their history).
pub const COMMIT: &str = env!("BEMU_VERSION_COMMIT");

/// The tag of the version this commit is, else empty.
pub const TAG: &str = env!("BEMU_VERSION_TAG");

/// Its name: the tag if there is one, else the start of the commit.
pub const NAME: &str = env!("BEMU_VERSION_NAME");

/// The page of the commit on GitHub, empty with [`COMMIT`].
pub const URL: &str = env!("BEMU_VERSION_URL");

/// On one line: the name, and the page of the commit.
pub const LONG: &str = env!("BEMU_VERSION_LONG");

/// [`NAME`] for C.
pub const NAME_C: &CStr = match CStr::from_bytes_with_nul(concat!(env!("BEMU_VERSION_NAME"), "\0").as_bytes()) {
    Ok(name) => name,
    Err(_) => panic!("no zero in a name"),
};

/// The commit in short, as GitHub writes it.
pub fn short() -> &'static str {
    COMMIT.get(..8).unwrap_or("unknown")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_named_only_with_its_tag() {
        if TAG.is_empty() {
            assert!(!LONG.contains(env!("CARGO_PKG_VERSION")), "{LONG}");
            assert!(COMMIT.is_empty() || COMMIT.starts_with(NAME), "{NAME}");
        } else {
            assert_eq!((NAME, TAG), (TAG, concat!("v", env!("CARGO_PKG_VERSION"))));
        }
        assert_eq!(NAME_C.to_str(), Ok(NAME));
        assert!(LONG.ends_with(&format!("({URL})")) || URL.is_empty());
        assert_eq!(URL.is_empty(), COMMIT.is_empty());
    }
}
