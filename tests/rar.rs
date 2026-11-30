//! RAR archives (a stored RAR 5 from libarchive's tests, BSD licence) are read like zips.

use amsrust::disc_image::archive_files;
use amsrust::open_media::archive_entries;

#[test]
fn a_rar_archive_gives_its_files() {
    let bytes = std::fs::read("tests/fixtures/stored.rar").unwrap();
    let files = archive_files(&bytes).unwrap();
    assert!(!files.is_empty());
    assert!(files.iter().all(|(path, _)| !path.starts_with('/') && !path.contains("..")));
    // nothing to open in it, but it is told as an archive and read without error
    assert!(archive_entries(&bytes).is_empty());
}
