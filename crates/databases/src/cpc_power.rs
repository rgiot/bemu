//! Minimal cpc-power.com support: fetch the database listings, a production page, handle captcha,
//! extract download links.

use crate::fetch::Http;
use crate::model::DownloadLink;
use scraper::{Html, Selector};
use std::collections::HashMap;
use std::sync::Mutex;

const BASE: &str = "https://www.cpc-power.com";

/// A cpc-power production detail.
#[derive(Debug, Clone)]
pub struct CpcPowerProduction {
    pub title: String,
    pub downloads: Vec<DownloadLink>,
    pub captcha_url: Option<String>,
}

/// One production in a cpc-power database listing page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpcPowerListing {
    /// The cpc-power production number (the `num=` of the detail page).
    pub num: u64,
    pub title: String,
    pub category: String,
    pub year: String,
    pub url: String,
}

/// Fetch a database listing page, following the website's own search + pagination.
/// `query` is the free-text search (empty = everything), `page` is 1-based.
pub fn fetch_database(http: &Mutex<Http>, query: &str, page: u32) -> Result<(Vec<CpcPowerListing>, Option<u32>), String> {
    let mut url = format!("{BASE}/index.php?page=database&position={page}");
    if !query.is_empty() {
        url = format!("{BASE}/index.php?page=database&lemot={}", url_encode(query));
    }
    let html = http.lock().unwrap().text(&url)?;
    let (listings, last_page) = parse_database(&html, page)?;
    Ok((listings, last_page))
}

/// The last page of the current result set, or `Some(last_page)`.
fn parse_database(html: &str, _current_page: u32) -> Result<(Vec<CpcPowerListing>, Option<u32>), String> {
    let document = Html::parse_document(html);

    let mut listings = Vec::new();
    // each listing: <div class='listingcart'>
    let cart_sel = Selector::parse(".listingcart").unwrap();
    for cart in document.select(&cart_sel) {
        let mut num = 0u64;
        let mut title = String::new();

        // detail link: <a href="index.php?page=detail&amp;num=NUM" ...>
        let detail_sel = Selector::parse(".listingcart a[href*='page=detail']").unwrap();
        for a in cart.select(&detail_sel) {
            let href = a.value().attr("href").unwrap_or("");
            if let Some(s) = href.split("num=").nth(1).and_then(|s| s.split('&').next()) {
                if let Ok(n) = s.parse::<u64>() {
                    num = n;
                }
            }
            if title.is_empty() {
                title = a.text().collect::<String>().trim().to_string();
            }
        }

        if num > 0 && !title.is_empty() {
            let category_sel = Selector::parse(".listingcartcat a").unwrap();
            let category = cart
                .select(&category_sel)
                .next()
                .and_then(|a| a.value().attr("title"))
                .unwrap_or("")
                .to_string();

            let year_sel = Selector::parse(".listebdd").unwrap();
            let year = cart
                .select(&year_sel)
                .next()
                .map(|el| el.text().collect::<String>())
                .unwrap_or_default();

            listings.push(CpcPowerListing {
                num,
                title,
                category,
                year,
                url: format!("{BASE}/index.php?page=detail&num={num}"),
            });
        }
    }

    // last page: from the pagination links (.BarreNav)
    let last_page = last_page_number(&document);

    Ok((listings, last_page))
}

/// Last page number on the current database page (for pagination), if the template exposes it.
fn last_page_number(document: &Html) -> Option<u32> {
    // pagination: links with class like "BarrenavChiffre noeffect" and title="... Page N ..."
    let nav_sel = Selector::parse("a[href*='position=']").unwrap();
    let mut max = 0;
    for a in document.select(&nav_sel) {
        let href = a.value().attr("href").unwrap_or("");
        if let Some(pos) = href.split("position=").nth(1).and_then(|s| s.split('&').next()) {
            if let Ok(p) = pos.parse::<u32>() {
                if p > max { max = p; }
            }
        }
    }
    if max > 0 { Some(max) } else { Some(1) }
}

fn url_encode(s: &str) -> String {
    s.chars().map(|c| format!("%{:02X}", c as u32)).collect()
}

/// Fetch a cpc-power production page by ID.
pub fn fetch_production(http: &Mutex<Http>, id: u64) -> Result<CpcPowerProduction, String> {
    let url = format!("{BASE}/index.php?page=detail&num={id}");
    let html = http.lock().unwrap().text(&url)?;
    parse_production(&html)
}

/// Fetch the dumps page (often has more download links).
pub fn fetch_dumps(http: &Mutex<Http>, id: u64) -> Result<CpcPowerProduction, String> {
    let url = format!("{BASE}/index.php?page=detail&onglet=dumps&num={id}");
    let html = http.lock().unwrap().text(&url)?;
    parse_production(&html)
}

/// Parse a cpc-power production page.
fn parse_production(html: &str) -> Result<CpcPowerProduction, String> {
    let document = Html::parse_document(html);

    // Check for captcha
    let captcha_sel = Selector::parse("img[src*='captcha']").unwrap();
    let captcha_url = document
        .select(&captcha_sel)
        .next()
        .and_then(|img| img.value().attr("src"))
        .map(|s| {
            if s.starts_with("http") {
                s.to_string()
            } else {
                format!("{BASE}{s}")
            }
        });

    // Get title
    let title_sel = Selector::parse("h1, h2, .titre, .title").unwrap();
    let title = document
        .select(&title_sel)
        .next()
        .map(|el| el.text().collect::<String>().trim().to_string())
        .unwrap_or_default();

    // Extract download links from the page
    let downloads = extract_downloads(&document);

    Ok(CpcPowerProduction {
        title,
        downloads,
        captcha_url,
    })
}

/// Extract download links from a cpc-power page.
fn extract_downloads(document: &Html) -> Vec<DownloadLink> {
    let mut downloads = Vec::new();
    let mut seen = HashMap::new();

    // Look for download links in various places
    let link_sel = Selector::parse("a[href]").unwrap();
    for a in document.select(&link_sel) {
        let href = a.value().attr("href").unwrap_or("");
        let text = a.text().collect::<String>().trim().to_string();

        // cpc-power download links often contain 'telechargement' or 'download'
        if href.contains("telechargement") || href.contains("download") || href.contains(".zip") || href.contains(".dsk") || href.contains(".hfe") {
            let url = if href.starts_with("http") {
                href.to_string()
            } else {
                format!("{BASE}{href}")
            };

            let name = if text.is_empty() {
                url.split('/').last().unwrap_or("download").to_string()
            } else {
                text
            };

            if seen.insert(url.clone(), ()).is_none() {
                downloads.push(DownloadLink { name, url });
            }
        }
    }

    downloads
}

/// Submit captcha answer and retry fetch.
pub fn fetch_with_captcha(http: &Mutex<Http>, id: u64, captcha_answer: &str) -> Result<CpcPowerProduction, String> {
    // cpc-power uses a form POST for captcha validation
    // This is a simplified version - real implementation would need to handle the form
    let url = format!("{BASE}/index.php?page=detail&num={id}&captcha={captcha_answer}");
    let html = http.lock().unwrap().text(&url)?;
    parse_production(&html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cpc_power_url() {
        let id = 7744;
        let url = format!("{BASE}/index.php?page=detail&num={id}");
        assert!(url.contains("7744"));
    }
}