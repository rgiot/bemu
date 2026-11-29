//! Demozoo.org catalogue client for Amstrad CPC / Amstrad Plus productions.
//!
//! It fetches the platform listing pages (36 = CPC, 61 = Plus) once, keeps them in a local
//! cache, and only hits the server again when the cache is stale or the user refreshs.
//! Production details (screenshot, download links) and the files themselves are fetched on
//! demand and cached too, so a running session almost never talks to the server.

pub mod cache;
pub mod catalogue;
pub mod demozoo_api;
pub mod follow;
pub mod net;
pub mod pouet_api;
pub mod power;
pub mod rulez;
pub mod secrets;
pub mod cpc_power;
pub mod cpc_rulez;
pub mod fetch;
pub mod model;
pub mod parse;
pub mod pouet;

pub use cache::{default_dir, Store};
pub use cpc_power::{CpcPowerListing, CpcPowerProduction};
pub use cpc_rulez::{CpcRulezProduction, download_url, search as search_cpcrulez};
pub use model::{Author, DownloadLink, ExternalLink, Production, ProductionDetails, Screenshot};
pub use pouet::{fetch_platform, PLATFORM_CPC, PLATFORM_PLUS};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use fetch::Http;
use parse::{parse_listing, parse_production, types_of_catalogue};

/// How long a catalogue is trusted before it is refetched (24 hours).
const CATALOGUE_TTL_SECONDS: u64 = 24 * 60 * 60;

/// Demozoo: a catalogue, a cache, a polite HTTP client.
pub struct Demozoo {
    http: Mutex<Http>,
    store: Store,
}

impl Demozoo {
    /// Open the store in `dir` (the emulator's configuration folder is a good choice).
    pub fn open(dir: &PathBuf) -> Self {
        Self {
            http: Mutex::new(Http::new()),
            store: Store::load_from(dir),
        }
    }

    /// The default store folder (`$BEMU_CONFIG_DIR/demozoo` or the platform config dir).
    pub fn default() -> Self {
        Self::open(&cache::default_dir())
    }

    /// The folder downloaded files live in.
    pub fn download_dir(&self) -> PathBuf {
        self.store.downloads_dir().to_path_buf()
    }

    /// The catalogue: fetched from demozoo once, then served from the cache. `force` ignores the
    /// cache and talks to the server.
    pub fn catalogue(&mut self, force: bool) -> Result<&[Production], String> {
        let stale = force || self.store.fetched_at().is_none()
            || self.store.age_seconds().map_or(true, |age| age > CATALOGUE_TTL_SECONDS);
        if !stale && !self.store.productions().is_empty() {
            return Ok(self.store.productions());
        }
        let mut productions = self.fetch_all_platforms()?;
        let now = now_seconds();
        // stable order: newest first, then title
        productions.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.title.cmp(&b.title)));
        self.store.set_productions(productions.clone(), now);
        self.store.save().ok();
        Ok(self.store.productions())
    }

    /// The production types known to the catalogue (for the kind filter).
    pub fn kinds(&self) -> Vec<String> {
        types_of_catalogue(self.store.productions())
    }

    /// Search the catalogue by title (substring, case-insensitive) and/or kind.
    pub fn search(&self, query: &str, kind: Option<&str>) -> Vec<&Production> {
        let q = query.to_lowercase();
        self.store.productions().iter().filter(move |p| {
            let title = p.title.to_lowercase().contains(&q);
            let kind = kind.map_or(true, |k| p.r#type.eq_ignore_ascii_case(k));
            title && kind
        }).collect()
    }

    /// The details of a production (screenshot + downloads), fetched on demand and cached.
    pub fn details(&mut self, id: u64) -> Result<ProductionDetails, String> {
        if let Some(details) = self.store.details().get(&id) {
            return Ok(details.clone());
        }
        let url = format!("https://demozoo.org/productions/{id}/");
        let mut http = self.http.lock().unwrap();
        let html = http.text(&url)?;
        let details = parse_production(&html, id);
        self.store.set_details(id, details.clone());
        self.store.save().ok();
        Ok(details)
    }

    /// Download a file (only if not already cached) and return its local path.
    pub fn download(&self, link: &crate::model::DownloadLink) -> Result<PathBuf, String> {
        let name = derive_filename(&link.name, &link.url);
        let path = self.store.download_path(&name);
        if path.exists() {
            return Ok(path);
        }
        let mut http = self.http.lock().unwrap();
        let (_final_url, bytes) = http.get(&link.url)?;
        self.store.store_download(&name, &bytes)
    }

    /// Fetch a cpc-power.com production's downloads (captcha handling is inside).
    pub fn cpc_production(&mut self, id: u64) -> Result<CpcPowerProduction, String> {
        cpc_power::fetch_dumps(&self.http, id)
    }

    /// Resolve a demozoo download link that points to cpc-power.com or cpcrulez.fr
    /// through their own APIs, and return a real DownloadLink (or the original if neither).
    pub fn resolve_download(&self, link: &crate::model::DownloadLink) -> crate::model::DownloadLink {
        let url = link.url.as_str();
        if url.contains("cpc-power.com") {
            if let Some(num_str) = url.split("num=").nth(1).and_then(|s| s.split('&').next()) {
                if let Ok(id) = num_str.parse::<u64>() {
                    if let Ok(dumps) = cpc_power::fetch_dumps(&self.http, id) {
                        if let Some(dl) = dumps.downloads.first() {
                            return dl.clone();
                        }
                    }
                }
            }
        }
        // cpcrulez: search for the production by name, get its code_url, build the download link.
        if url.contains("cpcrulez.fr") || url.contains("cpcrulez.com") {
            let query = url
                .rsplit('/')
                .next()
                .unwrap_or("")
                .trim_end_matches(".htm")
                .replace('_', " ");
            if let Ok(prods) = cpc_rulez::search(&self.http, &query) {
                if let Some(prod) = prods.first() {
                    return crate::model::DownloadLink {
                        name: prod.name.clone(),
                        url: cpc_rulez::download_url(&prod.code_url),
                    };
                }
            }
        }
        link.clone()
    }

    /// Fetch the bytes of a URL (a screenshot), without caching them to disk.
    pub fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut http = self.http.lock().unwrap();
        let (_final_url, bytes) = http.get(url)?;
        Ok(bytes)
    }

    /// Store raw bytes in the download cache (e.g. a disc extracted from a zip), return its path.
    pub fn store_download_bytes(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        self.store.store_download(name, bytes)
    }

    /// Every page of both platforms, one request per page, rate-limited.
    fn fetch_all_platforms(&mut self) -> Result<Vec<Production>, String> {
        let mut all = Vec::new();
        for platform in [crate::model::PLATFORM_CPC, crate::model::PLATFORM_PLUS] {
            let mut page = 1u64;
            loop {
                let url = format!("https://demozoo.org/productions/?platform={platform}&page={page}");
                let mut http = self.http.lock().unwrap();
                let html = http.text(&url)?;
                drop(http);
                let (productions, max_page) = parse_listing(&html);
                if productions.is_empty() {
                    break;
                }
                all.extend(productions);
                let last = max_page.unwrap_or(page);
                if page >= last {
                    break;
                }
                page += 1;
            }
        }
        // de-duplicate (a production on both platforms appears twice)
        let mut seen = HashMap::new();
        all.retain(|p| seen.insert(p.id, ()).is_none());
        Ok(all)
    }
}

impl Default for Demozoo {
    fn default() -> Self {
        Self::default()
    }
}

/// Derive a proper filename for a download: use the anchor text if it looks like a
/// filename (has a known extension), otherwise fall back to the URL path's basename.
pub fn derive_filename(anchor_name: &str, url: &str) -> String {
    let url_name = url
        .split('/')
        .last()
        .and_then(|seg| seg.split('?').next())
        .unwrap_or(url);
    let url_name = percent_decode(url_name);

    // If the anchor name itself looks like a filename (has a known extension), use it.
    let anchor_ext = anchor_name.split('.').last().unwrap_or("");
    let anchor_known = matches!(
        anchor_ext.to_ascii_lowercase().as_str(),
        "dsk" | "zip" | "gz" | "hfe" | "sna" | "cpr" | "tap" | "tzx" | "wav" | "7z"
    );
    if anchor_known && !anchor_name.is_empty() {
        return cache::safe_name(anchor_name);
    }

    // Otherwise, if the URL has a known extension, use the URL basename.
    let url_ext = url_name.split('.').last().unwrap_or("");
    let url_known = matches!(
        url_ext.to_ascii_lowercase().as_str(),
        "dsk" | "zip" | "gz" | "hfe" | "sna" | "cpr" | "tap" | "tzx" | "wav" | "7z"
    );
    if url_known {
        return cache::safe_name(&url_name);
    }

    // Fallback: use the URL basename anyway.
    cache::safe_name(&url_name)
}

/// Percent-decode a URL segment (best effort).
pub fn percent_decode(s: &str) -> String {
    let mut out = String::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = bytes[i + 1];
            let lo = bytes[i + 2];
            if let (Some(h), Some(l)) = (from_hex(hi), from_hex(lo)) {
                out.push((h << 4 | l) as char);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn from_hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn now_seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defends_against_bad_meta() {
        assert_eq!(
            parse::split_meta("Amstrad CPC, Amstrad Plus - Intro"),
            (vec!["Amstrad CPC".into(), "Amstrad Plus".into()], "Intro".into())
        );
        assert_eq!(parse::split_meta("Amstrad CPC - Game"), (vec!["Amstrad CPC".into()], "Game".into()));
    }

    #[test]
    fn derive_filename_uses_url_basename_when_anchor_is_not_a_filename() {
        // anchor name is "Download (scene.org)" — not a filename → use URL basename
        assert_eq!(
            derive_filename("Download (scene.org)", "https://files.scene.org/get/parties/2021/revision21/oldskool-demo/crtc_final.zip"),
            "crtc_final.zip"
        );
    }

    #[test]
    fn derive_filename_uses_anchor_when_it_has_known_extension() {
        assert_eq!(
            derive_filename("demo.dsk", "https://demozoo.org/some/path/demo.dsk"),
            "demo.dsk"
        );
    }

    #[test]
    fn derive_filename_uses_url_basename_when_anchor_is_download() {
        assert_eq!(
            derive_filename("Download", "https://demozoo.org/some/path/file.zip"),
            "file.zip"
        );
    }

    #[test]
    fn derive_filename_uses_url_basename_when_anchor_is_empty() {
        assert_eq!(
            derive_filename("", "https://demozoo.org/some/path/file.zip"),
            "file.zip"
        );
    }

    #[test]
    fn derive_filename_cleans_special_characters() {
        // safe_name keeps only alphanumerics, '.', '-', '_', '/' and replaces the rest with '_'
        assert_eq!(
            derive_filename("My Demo v1.0 (fixed).zip", "https://demozoo.org/some/path"),
            "My_Demo_v1.0__fixed_.zip"
        );
    }

    #[test]
    fn derive_filename_url_without_extension_falls_back_to_anchor() {
        // URL has no known extension; anchor has .dsk → use anchor
        assert_eq!(
            derive_filename("production.dsk", "https://demozoo.org/some/path/production"),
            "production.dsk"
        );
    }
}