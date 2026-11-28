use std::collections::HashMap;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// The demozoo platforms bemu collects.
pub const PLATFORM_CPC: u64 = 36;
pub const PLATFORM_PLUS: u64 = 61;

/// One author of a production (a scener or a group).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub name: String,
    /// `scener` or `group`.
    pub kind: String,
}

impl Author {
    pub fn scener(name: impl Into<String>) -> Self {
        Self { name: name.into(), kind: "scener".into() }
    }
    pub fn group(name: impl Into<String>) -> Self {
        Self { name: name.into(), kind: "group".into() }
    }
}

/// A production as listed on a platform page (no download links, small screenshot).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Production {
    pub id: u64,
    pub title: String,
    /// The production type ("Demo", "Game", "Intro"...).
    pub r#type: String,
    /// The platforms it runs on ("Amstrad CPC", "Amstrad Plus"...).
    pub platforms: Vec<String>,
    pub authors: Vec<Author>,
    /// "Nov 2026" style release date.
    pub date: Option<String>,
    /// The thumbnail's URL, if any.
    pub thumbnail: Option<String>,
    /// https://demozoo.org/productions/<id>/
    pub url: String,
}

/// A screenshot of a production.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Screenshot {
    pub standard_url: String,
    pub original_url: Option<String>,
}

/// A downloadable file of a production.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DownloadLink {
    /// What the link says ("Download (site)").
    pub name: String,
    pub url: String,
}

/// An external link (Pouët, YouTube, cpc-power, etc.).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExternalLink {
    pub name: String,
    pub url: String,
}

/// The full details of a production (fetched on demand, cached).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProductionDetails {
    pub production: Production,
    pub screenshot: Option<Screenshot>,
    pub downloads: Vec<DownloadLink>,
    pub external_links: Vec<ExternalLink>,
}

/// The on-disk cache: the catalogue plus the details fetched so far.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cache {
    /// When the catalogue was last fetched (unix seconds).
    pub fetched_at: Option<u64>,
    pub productions: Vec<Production>,
    /// Details keyed by production id.
    pub details: HashMap<u64, ProductionDetails>,
}

impl Cache {
    pub fn age_seconds(&self) -> Option<u64> {
        self.fetched_at.and_then(|at| {
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()
                .map(|now| now.as_secs().saturating_sub(at))
        })
    }
}
