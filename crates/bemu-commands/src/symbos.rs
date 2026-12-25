//! SymbOS 4.0 (Prodatron / SymbiosiS, <http://www.symbos.org>): its ROMs are embedded
//! (`inner://symbos-a`...), its installation on a mass storage is not. The installation (the
//! system's files, then its applications, graphics and music) is downloaded from symbos.de the
//! first time it is asked for, kept in bemu's folder, and copied into the folder of the mass
//! storage: an M4's SD card, an Albireo's USB key.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

/// The ROMs are those of the preview of 4 March 2025 ("4.0 (improved)"), the first that reads a disc
/// on an Albireo; the release's, of 31 January, only looks for a mouse there.
///
/// The slots of the ROMs: A (a background ROM) where the firmware initialises it (1-15), B, C and D
/// where it finds them by their names.
pub const ROMS: [(u8, &str); 4] = [
    (2, "inner://symbos-a"),
    (3, "inner://symbos-b"),
    (4, "inner://symbos-c"),
    (8, "inner://symbos-d"),
];

/// The name of the embedded cartridge for the CPC Plus: no file has it.
pub const CARTRIDGE: &str = "symbos-plus.cpr";

/// The CPC release: its `SymbOS-CPC40-MassStorage.zip` is the system's installation on a mass
/// storage (`SYM`, `SYMBOS.BIN`, `SYMBOS.INI`, `symbos/`).
pub const RELEASE_URL: &str = "http://www.symbos.de/download/20250131-V40/symbos-cpc40.zip";
/// Its applications, graphics, music... for a mass storage (`symbos/APPS`...).
pub const COMPLETION_URL: &str =
    "http://www.symbos.de/download/20250131-V40/SymbOS-40-MassStorageCompletion.zip";
/// The archive of the release that holds the mass storage installation.
const MASS_STORAGE_ZIP: &str = "SymbOS-CPC40-MassStorage.zip";

/// Where the downloads are kept: `downloads` in bemu's folder.
pub fn cache_dir() -> Option<PathBuf> {
    crate::session_store::config_dir().map(|dir| dir.join("downloads"))
}

/// The set-ups of Machine > ROMs > SymbOS: the hardware SymbOS is started with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetUp {
    /// A floppy disc in drive A.
    Disc,
    /// An M4 and its SD card.
    M4,
    /// An X-MASS, and an Albireo for its USB mouse if `mouse`.
    XMass { mouse: bool },
    /// An Albireo for its USB key, and one for its USB mouse if `mouse`.
    Albireo { mouse: bool },
}

impl SetUp {
    /// The one the command `id` is for.
    pub fn of(id: &str) -> Option<Self> {
        Some(match id {
            "symbos-disc" => Self::Disc,
            "symbos-m4" => Self::M4,
            "symbos-xmass" => Self::XMass { mouse: false },
            "symbos-xmass-mouse" => Self::XMass { mouse: true },
            "symbos-albireo" => Self::Albireo { mouse: false },
            "symbos-albireos" => Self::Albireo { mouse: true },
            _ => return None,
        })
    }
}

/// Where the discs of the set-ups are: `symbos` in bemu's folder.
pub fn home() -> Option<PathBuf> {
    crate::session_store::config_dir().map(|dir| dir.join("symbos"))
}

/// The folder of `home` SymbOS is installed in, its archives downloaded the first time.
pub fn card(home: &Path) -> Result<PathBuf, String> {
    let card = home.join("card");
    if !installed(&card) {
        install(&card, &home.with_file_name("downloads"))?;
    }
    Ok(card)
}

/// The floppy disc of `home`: the release's, of 1200K, "for emulators, Gotek, HXC".
pub fn floppy(home: &Path) -> Result<PathBuf, String> {
    let floppy = home.join("symbos.dsk");
    if !floppy.is_file() {
        let release = fetch(RELEASE_URL, &home.with_file_name("downloads"))?;
        let disc = entry(&release, "SymbOS-CPC40-BootHybrid-1200K.dsk")?;
        std::fs::create_dir_all(home)
            .and_then(|()| std::fs::write(&floppy, disc))
            .map_err(|e| format!("{}: {e}", floppy.display()))?;
    }
    Ok(floppy)
}

/// The image of a disc of `home`, for an X-MASS or a USB key, made from [`card`] the first time.
pub fn disc(home: &Path, sectors: u32) -> Result<PathBuf, String> {
    let disc = home.join("disc.img");
    if !disc.is_file() {
        bemu_media::volume::image_of_folder(&disc, &card(home)?, sectors)?;
    }
    Ok(disc)
}

/// Whether `root` already holds SymbOS: its system and its applications.
pub fn installed(root: &Path) -> bool {
    root.join("SYMBOS.BIN").is_file() && root.join("symbos").join("APPS").is_dir()
}

/// Install SymbOS in the folder `root` of a mass storage, its archives taken from `cache` (each
/// downloaded there the first time). The files already there are kept (SymbOS's settings, the
/// user's): the number of files written.
pub fn install(root: &Path, cache: &Path) -> Result<usize, String> {
    let release = fetch(RELEASE_URL, cache)?;
    let mass_storage = entry(&release, MASS_STORAGE_ZIP)?;
    let mut written = extract(&mass_storage, root)?;
    written += extract(&fetch(COMPLETION_URL, cache)?, root)?;
    Ok(written)
}

/// The file at `url`, from `cache` (its name the URL's last part), downloaded there if it is not
/// yet.
fn fetch(url: &str, cache: &Path) -> Result<Vec<u8>, String> {
    let name = url.rsplit('/').next().unwrap_or(url);
    let path = cache.join(name);
    if let Ok(bytes) = std::fs::read(&path) {
        return Ok(bytes);
    }
    let bytes = download(url)?;
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    // written whole, then renamed: an interrupted download is not taken for the file
    let partial = cache.join(format!("{name}.part"));
    std::fs::write(&partial, &bytes).map_err(|e| format!("{}: {e}", partial.display()))?;
    std::fs::rename(&partial, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(bytes)
}

#[cfg(not(target_arch = "wasm32"))]
fn download(url: &str) -> Result<Vec<u8>, String> {
    let response = ureq::get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{url}: {e}"))?;
    Ok(bytes)
}

#[cfg(target_arch = "wasm32")]
fn download(url: &str) -> Result<Vec<u8>, String> {
    Err(format!("{url}: a page cannot download SymbOS's installation"))
}

/// The file `name` of the zip `archive`.
fn entry(archive: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|e| e.to_string())?;
    let mut file = zip.by_name(name).map_err(|e| format!("{name}: {e}"))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| format!("{name}: {e}"))?;
    Ok(bytes)
}

/// The files of the zip `archive` in `root`, those already there kept: how many were written.
fn extract(archive: &[u8], root: &Path) -> Result<usize, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|e| e.to_string())?;
    let mut written = 0;
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(|e| e.to_string())?;
        // a name that would leave `root` (`..`, an absolute path) is not followed
        let Some(relative) = file.enclosed_name() else {
            continue;
        };
        let path = root.join(relative);
        if file.is_dir() {
            std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            continue;
        }
        if path.exists() {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod test {
    use super::*;
    use std::io::Write;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in files {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bemu_symbos_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// From the archives in the cache (nothing downloaded): the release's mass storage
    /// installation and the applications, in the folder, what was there kept.
    #[test]
    fn the_installation_comes_from_the_cached_archives() {
        let (cache, root) = (temp("cache"), temp("root"));
        std::fs::create_dir_all(&cache).unwrap();
        let mass_storage = zip_of(&[("SYMBOS.BIN", b"system"), ("SYMBOS.INI", b"defaults")]);
        std::fs::write(
            cache.join("symbos-cpc40.zip"),
            zip_of(&[(MASS_STORAGE_ZIP, &mass_storage), ("#readme.txt", b"")]),
        )
        .unwrap();
        std::fs::write(
            cache.join("SymbOS-40-MassStorageCompletion.zip"),
            zip_of(&[("symbos/APPS/calc.exe", b"app"), ("../outside", b"no")]),
        )
        .unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("SYMBOS.INI"), b"the user's").unwrap();
        assert!(!installed(&root));
        assert_eq!(install(&root, &cache), Ok(2));
        assert!(installed(&root));
        assert_eq!(std::fs::read(root.join("SYMBOS.BIN")).unwrap(), b"system");
        assert_eq!(std::fs::read(root.join("SYMBOS.INI")).unwrap(), b"the user's");
        assert_eq!(std::fs::read(root.join("symbos/APPS/calc.exe")).unwrap(), b"app");
        assert!(!root.parent().unwrap().join("outside").exists());
        // again: nothing to write
        assert_eq!(install(&root, &cache), Ok(0));
        let _ = (std::fs::remove_dir_all(&cache), std::fs::remove_dir_all(&root));
    }
}
