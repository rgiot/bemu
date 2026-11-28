use std::collections::HashMap;
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::model::{Cache, Production, ProductionDetails};

/// The on-disk cache of the catalogue and the downloaded files.
pub struct Store {
    dir: PathBuf,
    cache_path: PathBuf,
    downloads_dir: PathBuf,
    cache: Cache,
}

impl Store {
    /// Open (or create) the store in `dir`.
    pub fn load_from(dir: &Path) -> Self {
        let downloads_dir = dir.join("downloads");
        let _ = std::fs::create_dir_all(&downloads_dir);
        let cache_path = dir.join("demozoo.json");
        let cache = std::fs::read_to_string(&cache_path)
            .ok()
            .and_then(|text| serde_json::from_str::<Cache>(&text).ok())
            .unwrap_or_default();
        Self { dir: dir.to_path_buf(), cache_path, downloads_dir, cache }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The folder downloaded files live in.
    pub fn downloads_dir(&self) -> &Path {
        &self.downloads_dir
    }

    /// When the catalogue was last fetched (unix seconds), if ever.
    pub fn fetched_at(&self) -> Option<u64> {
        self.cache.fetched_at
    }

    /// The age of the catalogue in seconds, if it was ever fetched.
    pub fn age_seconds(&self) -> Option<u64> {
        self.cache.age_seconds()
    }

    /// Persist the cache to `demozoo.json`.
    pub fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.cache).map_err(|e| e.to_string())?;
        let tmp = self.cache_path.with_extension("json.tmp");
        let mut file = File::create(&tmp).map_err(|e| e.to_string())?;
        file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.cache_path).map_err(|e| e.to_string())
    }

    pub fn productions(&self) -> &[Production] {
        &self.cache.productions
    }

    pub fn set_productions(&mut self, productions: Vec<Production>, fetched_at: u64) {
        self.cache.productions = productions;
        self.cache.fetched_at = Some(fetched_at);
    }

    pub fn details(&self) -> &HashMap<u64, ProductionDetails> {
        &self.cache.details
    }

    pub fn set_details(&mut self, id: u64, details: ProductionDetails) {
        self.cache.details.insert(id, details);
    }

    /// The path where a downloaded file is cached.
    pub fn download_path(&self, name: &str) -> PathBuf {
        self.downloads_dir.join(safe_name(name))
    }

    /// Whether a downloaded file is already cached on disk.
    pub fn has_download(&self, name: &str) -> bool {
        self.download_path(name).exists()
    }

    /// Write downloaded bytes to the cache (unless already there) and return the path.
    pub fn store_download(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let path = self.download_path(name);
        if !path.exists() {
            let mut file = File::create(&path).map_err(|e| e.to_string())?;
            file.write_all(bytes).map_err(|e| e.to_string())?;
        }
        Ok(path)
    }

    /// Read a previously downloaded file.
    pub fn read_download(&self, name: &str) -> Result<Vec<u8>, String> {
        std::fs::read(self.download_path(name)).map_err(|e| e.to_string())
    }
}

/// A filesystem-safe name for a download.
pub fn safe_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' || c == '/' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The default cache folder: `$BEMU_CONFIG_DIR/demozoo`, else the platform config dir.
pub fn default_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("BEMU_CONFIG_DIR") {
        return PathBuf::from(dir).join("demozoo");
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let dir = if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("bemu"))
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Application Support/bemu"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".config")))
            .map(|d| d.join("bemu"))
    };
    dir.map_or_else(PathBuf::new, |d| d.join("demozoo"))
}
