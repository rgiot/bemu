use std::env;
use std::fs;

use zip::ZipArchive;

// The `databases` crate is a dependency of `amsrust`, available as an external crate.
use databases::Demozoo;

#[test]
#[ignore = "requires network access to demozoo.org and files.scene.org"]
fn can_robots_take_control_download_and_zip_contents() {
    // Use a temporary directory for the Demozoo cache to avoid polluting user cache.
    let temp_dir = env::temp_dir().join("bemu_demozoo_test");
    fs::create_dir_all(&temp_dir).unwrap();

    let mut demozoo = Demozoo::open(&temp_dir);

    // Fetch the catalogue from demozoo.org (force refetch to get latest data).
    let productions = demozoo.catalogue(true).unwrap();
    let production = productions
        .iter()
        .find(|p| p.title == "Can Robots Take Control ?")
        .expect("production 'Can Robots Take Control ?' not found in demozoo catalogue");

    let production_id = production.id;

    // Get the production's details (screenshot, downloads, external links).
    let details = demozoo.details(production_id).unwrap();

    // Verify the expected download link exists.
    let expected_url = "https://files.scene.org/get/parties/2021/revision21/oldskool-demo/crtc_final.zip";
    let link = details
        .downloads
        .iter()
        .find(|d| d.url == expected_url)
        .expect(&format!(
            "expected download link '{}' not found in production {} downloads: {:?}",
            expected_url, production_id,
            details
                .downloads
                .iter()
                .map(|d| &d.url)
                .collect::<Vec<_>>()
        ));

    // Download the file and verify the filename ends with .zip.
    let path = demozoo.download(link).unwrap();
    assert!(
        path.to_string_lossy().ends_with(".zip"),
        "downloaded filename should end with .zip, got: {}",
        path.display()
    );

    // Verify the zip archive contains the expected DSK file inside the `revision` folder.
    let bytes = fs::read(&path).unwrap();
    let archive = ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();

    // Check that the DSK file exists within the `revision` folder.
    let dsk_found = archive.file_names().any(|name| {
        name == "revision/crtc_double_sided_revision_final_version.dsk"
            || name == "revision\\crtc_double_sided_revision_final_version.dsk"
    });
    assert!(
        dsk_found,
        "expected 'revision/crtc_double_sided_revision_final_version.dsk' in zip archive; actual files: {:?}",
        archive.file_names().collect::<Vec<_>>()
    );
}
