//! The archives bemu downloads the first time they are asked for (SymbOS, FutureOS, impDOS, WinAPE's pokes), from their authors'
//! sites, and what is taken out of them.

#[cfg(any(feature = "os-symbos", feature = "os-futureos", feature = "poke-games"))]
use std::io::Cursor;
use std::io::Read;
use std::path::Path;

/// The file at `url`, from `cache` (its name the URL's last part), downloaded there if it is not
/// yet.
pub(crate) fn fetch(url: &str, cache: &Path) -> Result<Vec<u8>, String> {
    let name = url.rsplit('/').next().unwrap_or(url);
    let path = cache.join(name);
    if let Ok(bytes) = std::fs::read(&path) {
        return Ok(bytes);
    }
    crate::background::may_download()?;
    let bytes = download(url)?;
    std::fs::create_dir_all(cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    // an interrupted download is not taken for the file
    bemu_base::file::write_whole(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(bytes)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn download(url: &str) -> Result<Vec<u8>, String> {
    // (a server that says nothing more is not waited for; no file is as big)
    let (silence, most) = (std::time::Duration::from_secs(30), 256 << 20);
    let agent = ureq::AgentBuilder::new().timeout_connect(silence).timeout_read(silence).build();
    let response = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(most + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{url}: {e}"))?;
    if bytes.len() as u64 > most {
        return Err(format!("{url}: too big"));
    }
    Ok(bytes)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn download(url: &str) -> Result<Vec<u8>, String> {
    Err(format!("{url}: a page cannot download it"))
}

/// The file `name` of the zip `archive`.
#[cfg(feature = "os-symbos")]
pub(crate) fn entry(archive: &[u8], name: &str) -> Result<Vec<u8>, String> {
    entry_named(archive, name, |entry| entry == name)
}

/// The first file of the zip `archive` whose name is one `wanted`, which `what` describes.
#[cfg(any(feature = "os-symbos", feature = "os-futureos", feature = "poke-games"))]
pub(crate) fn entry_named(archive: &[u8], what: &str, wanted: impl Fn(&str) -> bool) -> Result<Vec<u8>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|e| e.to_string())?;
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).map_err(|e| e.to_string())?;
        if wanted(file.name()) {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(|e| format!("{what}: {e}"))?;
            return Ok(bytes);
        }
    }
    Err(format!("{what}: not in the archive"))
}

/// The files of the zip `archive` in `root`, those already there kept: how many were written.
#[cfg(any(feature = "os-symbos", feature = "os-futureos"))]
pub(crate) fn extract(archive: &[u8], root: &Path) -> Result<usize, String> {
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
