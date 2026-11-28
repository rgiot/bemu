//! Pouët.net production list fetcher for Amstrad CPC / Amstrad Plus platforms.
//!
//! Unlike demozoo, Pouet has no public API — we scrape the HTML tables at
//! `https://www.pouet.net/prodlist.php?platform[]=Amstrad%20CPC` (and the Plus
//! equivalent) once, cache the parsed productions, and serve from cache when
//! fresh.  Individual production details (downloads, screenshot) are fetched
//! on demand from `prod.php?which=ID`.

use crate::model::{Author, DownloadLink, ExternalLink, Production, ProductionDetails, Screenshot};
use std::sync::Mutex;

/// The Pouet platform strings.
pub const PLATFORM_CPC: &str = "Amstrad CPC";
pub const PLATFORM_PLUS: &str = "Amstrad Plus";

/// Fetch and parse the Pouet production list for a platform.
/// Returns the full list of productions (no pagination — Pouet shows all at once).
pub fn fetch_platform(http: &Mutex<crate::fetch::Http>, platform: &str) -> Result<Vec<Production>, String> {
    let url = format!(
        "https://www.pouet.net/prodlist.php?platform%5B%5D={}",
        percent_encode(platform)
    );
    let mut http = http.lock().unwrap();
    let html = http.text(&url)?;
    drop(http);
    Ok(parse_list(&html))
}

/// Parse the Pouet production list HTML into productions.
fn parse_list(html: &str) -> Vec<Production> {
    let mut out = Vec::new();
    let mut in_row = false;
    let mut row_lines: Vec<&str> = Vec::new();

    for line in html.lines() {
        let t = line.trim();
        if t.starts_with("<tr class='sortable'>") {
            continue; // header row
        }
        if t.starts_with("<tr>") {
            in_row = true;
            row_lines.clear();
        }
        if in_row {
            row_lines.push(line);
        }
        if t.starts_with("</tr>") && in_row {
            in_row = false;
            if let Some(prod) = parse_row(&row_lines) {
                out.push(prod);
            }
        }
    }
    out
}

fn parse_row(lines: &[&str]) -> Option<Production> {
    let mut id = 0u64;
    let mut title = String::new();
    let mut r#type = String::new();
    let mut date = String::new();
    let mut group_name = String::new();

    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim();

        // production link: <a href='prod.php?which=NNN'>Title</a>
        if t.contains("prod.php?which=") {
            if let Some(start) = t.find("prod.php?which=") {
                let after = &t[start + "prod.php?which=".len()..];
                let id_str: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                id = id_str.parse().unwrap_or(0);
            }
            if let Some(start) = t.find("'>") {
                let after = &t[start + 2..];
                let end = after.find("</a>").unwrap_or(after.len());
                title = html_unescape(&after[..end]);
            }
        }

        // type icon: <span class='typei type_XXX' title='XXX'>
        if t.contains("type_") {
            if let Some(start) = t.find("type_") {
                let after = &t[start + 5..];
                let type_name = after.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("");
                if !type_name.is_empty() {
                    r#type = type_name.to_string();
                }
            }
        }

        // group link: <a href='groups.php?which=NNN'>GroupName</a>
        if t.contains("groups.php?which=") {
            if let Some(start) = t.find("'>") {
                let after = &t[start + 2..];
                let end = after.find("</a>").unwrap_or(after.len());
                group_name = html_unescape(&after[..end]);
            }
        }

        // release date: <td class='date'>text</td>
        if t.contains("class='date'") {
            if let Some(start) = t.find("'>") {
                let after = &t[start + 2..];
                let end = after.find("</td>").unwrap_or(after.len());
                date = html_unescape(&after[..end]).trim().to_lowercase();
            }
        }

        i += 1;
    }

    if id == 0 || title.is_empty() {
        return None;
    }

    let mut authors = Vec::new();
    if !group_name.is_empty() {
        authors.push(Author {
            name: group_name,
            kind: "group".into(),
        });
    }

    Some(Production {
        id,
        title,
        r#type: if r#type.is_empty() { "unknown".into() } else { r#type },
        platforms: vec![],
        authors,
        date: Some(date),
        thumbnail: None,
        url: format!("https://www.pouet.net/prod.php?which={id}"),
    })
}

/// Fetch the details of a single Pouet production by its ID.
/// Returns production details (screenshot, downloads, external links).
pub fn fetch_production(http: &Mutex<crate::fetch::Http>, id: u64) -> Result<ProductionDetails, String> {
    let url = format!("https://www.pouet.net/prod.php?which={}", id);
    let html = http.lock().unwrap().text(&url)?;

    // Parse title from the page header
    let title = html
        .find("<title>")
        .and_then(|title_start| {
            html[title_start + 7..].find("</title>").map(|title_end| {
                html_unescape(&html[title_start + 7..title_start + 7 + title_end])
            })
        })
        .unwrap_or_else(|| format!("production {id}"));

    // Parse screenshot (og:image meta tag)
    let mut screenshot: Option<Screenshot> = None;
    if let Some(start) = html.find("og:image") {
        let mut search_from = start + "og:image".len();
        while let Some(meta_start) = html[search_from..].find("content=") {
            let abs_start = search_from + meta_start;
            let after = &html[abs_start + "content=".len()..];
            if let Some(eq_rel) = after.find('"') {
                let eq = eq_rel + 1;
                if let Some(end_rel) = after[eq..].find('"') {
                    let end_abs = eq + end_rel;
                    let img_url = &after[eq..end_abs];
                    screenshot = Some(Screenshot {
                        standard_url: img_url.to_owned(),
                        original_url: None,
                    });
                    break;
                }
            }
            search_from = abs_start + 1;
        }
    }

    // Parse external links (YouTube, Pouët, cpc-power, etc.)
    let mut external_links = Vec::new();
    for pattern in &["youtube.com", "youtu.be", "cpc-power.com", "demozoo.org", "cpclib-mcp"] {
        if let Some(pos) = html.find(pattern) {
            let section = &html[pos..];
            if let Some(a_start) = section.find("<a ") {
                let a_section = &section[a_start..];
                if let Some(a_end) = a_section.find(">") {
                    let link_text = &a_section[..a_end];
                    if let Some(href_start) = link_text.find("href=") {
                        let after = &link_text[href_start + "href=".len()..];
                        let href_end = after.find('"').ok_or("unclosed href")?;
                        let href = &after[..href_end];
                        if href.contains(pattern) {
                            let text_section = &after[href_end + 1..];
                            let text_end = text_section.find("</a>").unwrap_or(text_section.len());
                            let text = html_unescape(&text_section[..text_end]);
                            if !text.is_empty() {
                                external_links.push(ExternalLink {
                                    name: text,
                                    url: href.to_owned(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    // Parse downloads: look for download links in the table
    let mut downloads = Vec::new();
    let lower = html.to_lowercase();
    if lower.contains("download") {
        let mut i = 0;
        while let Some(a_pos) = lower[i..].find("<a ") {
            let abs_pos = i + a_pos;
            let a_section = &html[abs_pos..];
            let a_end = a_section.find(">").unwrap_or(a_section.len());
            let a_text_section = &a_section[..a_end];
            let text = html_unescape(a_text_section);
            if text.to_lowercase().contains("download") || text.to_lowercase().contains("get") {
                if let Some(href_start) = a_section.find("href=") {
                    let after = &a_section[href_start + "href=".len()..];
                    let href_end = after.find('"').ok_or("unclosed href")?;
                    let href = &after[..href_end];
                    downloads.push(DownloadLink {
                        name: text,
                        url: href.to_owned(),
                    });
                }
            }
            i = abs_pos + 1;
        }
    }

    Ok(ProductionDetails {
        production: Production {
            id,
            title,
            r#type: String::new(),
            platforms: vec![],
            authors: Vec::new(),
            date: None,
            thumbnail: None,
            url: format!("https://www.pouet.net/prod.php?which={}", id),
        },
        screenshot,
        downloads,
        external_links,
    })
}

fn html_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() || "-._~".contains(c) {
            out.push(c);
        } else {
            out.push('%');
            out.push_str(&format!("{:02X}", c as u32));
        }
    }
    out
}

/// The default store folder is shared with demozoo.
pub fn default_dir() -> std::path::PathBuf {
    crate::cache::default_dir()
}
