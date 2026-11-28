use std::collections::HashMap;

use scraper::{ElementRef, Html, Selector};

use crate::model::{Author, ExternalLink, Production, ProductionDetails, Screenshot};

const BASE: &str = "https://demozoo.org";

/// Join a possibly relative URL with demozoo's origin.
fn absolute(url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        url.to_owned()
    } else {
        format!("{BASE}{url}")
    }
}

/// The trimmed text content of an element.
fn text_of(element: &ElementRef) -> String {
    element.text().collect::<Vec<_>>().join("").trim().to_owned()
}

/// Parse a listing page: the productions on it and the highest page number (for pagination).
pub fn parse_listing(html: &str) -> (Vec<Production>, Option<u64>) {
    let document = Html::parse_document(html);
    let row = Selector::parse("table.table > tbody > tr").unwrap();
    let mut productions = Vec::new();
    for tr in document.select(&row) {
        let td = Selector::parse("td").unwrap();
        let mut cells = tr.select(&td);
        let thumb_cell = cells.next();
        let info_cell = cells.next();
        let author_cell = cells.next();
        let _date_cell = cells.next();

        let Some(info) = info_cell else { continue };
        let title_link = info.select(&Selector::parse("div > a").unwrap()).next();
        let Some(a) = title_link else { continue };
        let title = text_of(&a);
        let href = a.value().attr("href").unwrap_or("");
        let id: u64 = href
            .strip_prefix("/productions/")
            .and_then(|s| s.strip_suffix('/'))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if id == 0 {
            continue;
        }
        let meta = info
            .select(&Selector::parse("div.meta").unwrap())
            .next()
            .map(|m| text_of(&m))
            .unwrap_or_default();
        let (platforms, r#type) = split_meta(&meta);

        let authors = author_cell
            .map(|cell| {
                cell.select(&Selector::parse("a").unwrap())
                    .filter_map(|link| {
                        let name = text_of(&link);
                        let href = link.value().attr("href").unwrap_or("");
                        let kind = if href.starts_with("/groups/") {
                            "group"
                        } else if href.starts_with("/sceners/") {
                            "scener"
                        } else {
                            ""
                        };
                        if kind.is_empty() || name.is_empty() {
                            None
                        } else {
                            Some(Author { name, kind: kind.into() })
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let thumbnail = thumb_cell
            .and_then(|cell| {
                cell.select(&Selector::parse("img").unwrap())
                    .next()
                    .and_then(|img| img.value().attr("src").map(String::from))
            })
            .filter(|s| !s.is_empty())
            .map(|s| absolute(&s));

        let url = absolute(href);
        productions.push(Production {
            id,
            title,
            r#type,
            platforms,
            authors,
            date: None,
            thumbnail,
            url,
        });
    }

    let max_page = pagination_max_page(&document);
    (productions, max_page)
}

/// "Amstrad CPC - Demo" -> (["Amstrad CPC"], "Demo").
pub(crate) fn split_meta(meta: &str) -> (Vec<String>, String) {
    let mut parts = meta.split(" - ");
    let platforms_part = parts.next().unwrap_or("");
    let type_part = parts.next().unwrap_or("");
    let platforms: Vec<String> = platforms_part
        .split(',')
        .map(|p| p.trim().to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    (platforms, type_part.trim().to_owned())
}

/// The highest page number linked by the pagination, else None.
fn pagination_max_page(document: &Html) -> Option<u64> {
    let sel = Selector::parse("a[href]").unwrap();
    let mut max: Option<u64> = None;
    for a in document.select(&sel) {
        let href = a.value().attr("href").unwrap_or("");
        for token in href.split(['?', '&']) {
            if let Some(rest) = token.strip_prefix("page=") {
                if let Ok(n) = rest.parse::<u64>() {
                    max = Some(max.map_or(n, |m| m.max(n)));
                }
            }
        }
    }
    max
}

/// Parse a production page into details.
pub fn parse_production(html: &str, id: u64) -> ProductionDetails {
    let document = Html::parse_document(html);
    let title = document
        .select(&Selector::parse("div.production_title h2").unwrap())
        .next()
        .map(|h| text_of(&h))
        .unwrap_or_default();

    let platforms = platforms_of(&document);
    let r#type = types_of(&document);
    let date = date_of(&document);

    let mut authors = credits_authors(&document);
    if authors.is_empty() {
        authors = by_authors(&document);
    }

    let thumbnail = document
        .select(&Selector::parse("meta[property='og:image']").unwrap())
        .next()
        .and_then(|m| m.value().attr("content").map(String::from))
        .filter(|s| !s.is_empty())
        .map(|s| absolute(&s));

    let url = format!("{BASE}/productions/{id}/");
    let production = Production {
        id,
        title,
        r#type,
        platforms,
        authors,
        date,
        thumbnail,
        url,
    };

    let screenshot = screenshot_of(&document);
    let downloads = downloads_of(&document);
    let external_links = external_links_of(&document);

    ProductionDetails {
        production,
        screenshot,
        downloads,
        external_links,
    }
}

/// The platforms from the attributes list.
fn platforms_of(document: &Html) -> Vec<String> {
    let sel = Selector::parse("ul.attributes li a[href^='/platforms/']").unwrap();
    document
        .select(&sel)
        .map(|a| text_of(&a))
        .filter(|s| !s.is_empty())
        .collect()
}

/// The production type(s) from the production_types list.
fn types_of(document: &Html) -> String {
    let sel = Selector::parse("ul.production_types li.signpost a").unwrap();
    document
        .select(&sel)
        .map(|a| text_of(&a))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The release date from the attributes list.
fn date_of(document: &Html) -> Option<String> {
    let sel = Selector::parse("ul.attributes li").unwrap();
    for li in document.select(&sel) {
        let text = text_of(&li);
        if let Some(rest) = text.strip_prefix("Released ") {
            return Some(rest.trim().to_owned());
        }
    }
    None
}

/// The authors from the credits panel (`<li class="scener">` / `<li class="group">`).
fn credits_authors(document: &Html) -> Vec<Author> {
    let sel = Selector::parse("ul.credits li").unwrap();
    let mut out = Vec::new();
    for li in document.select(&sel) {
        let link = li.select(&Selector::parse("a").unwrap()).next();
        let Some(a) = link else { continue };
        let name = text_of(&a);
        if name.is_empty() {
            continue;
        }
        let kind = if a.value().attr("href").map_or(false, |h| h.starts_with("/groups/")) {
            "group"
        } else {
            "scener"
        };
        out.push(Author { name, kind: kind.into() });
    }
    out
}

/// The authors from the "by ..." links of the production title.
fn by_authors(document: &Html) -> Vec<Author> {
    let sel = Selector::parse("div.production_title h3 a").unwrap();
    document
        .select(&sel)
        .filter_map(|a| {
            let href = a.value().attr("href").unwrap_or("");
            let kind = if href.starts_with("/groups/") {
                "group"
            } else if href.starts_with("/sceners/") {
                "scener"
            } else {
                ""
            };
            if kind.is_empty() {
                None
            } else {
                Some(Author {
                    name: text_of(&a),
                    kind: kind.into(),
                })
            }
        })
        .collect()
}

/// The main screenshot from the carousel data / og:image fallback.
fn screenshot_of(document: &Html) -> Option<Screenshot> {
    let sel = Selector::parse("script#carousel-data").unwrap();
    let data = document.select(&sel).next().map(|s| s.inner_html());
    let mut standard_url: Option<String> = None;
    let mut original_url: Option<String> = None;
    if let Some(data) = data {
        for token in data.split('"') {
            let t = token.trim();
            if t.starts_with("https://media.demozoo.org/screens/s/") && standard_url.is_none() {
                standard_url = Some(t.to_owned());
            } else if t.starts_with("https://media.demozoo.org/screens/o/") && original_url.is_none() {
                original_url = Some(t.to_owned());
            }
        }
    }
    let standard_url = standard_url.or_else(|| {
        document
            .select(&Selector::parse("meta[property='og:image']").unwrap())
            .next()
            .and_then(|m| m.value().attr("content").map(String::from))
            .filter(|s| s.starts_with("https://media.demozoo.org/screens/s/"))
    });
    standard_url.map(|standard_url| Screenshot { standard_url, original_url })
}

/// The download links of the downloads panel.
fn downloads_of(document: &Html) -> Vec<crate::model::DownloadLink> {
    let sel = Selector::parse("div.downloads_panel .download_links li.download_link a").unwrap();
    document
        .select(&sel)
        .filter_map(|a| {
            let name = text_of(&a);
            let href = a.value().attr("href")?;
            if name.is_empty() || href.is_empty() {
                return None;
            }
            Some(crate::model::DownloadLink {
                name,
                url: absolute(href),
            })
        })
        .collect()
}

/// All production types present in the catalogue, for the kind filter.
pub fn types_of_catalogue(productions: &[Production]) -> Vec<String> {
    let mut types: Vec<String> = productions
        .iter()
        .map(|p| p.r#type.clone())
        .map(|t| (t, ()))
        .collect::<HashMap<_, ()>>()
        .into_keys()
        .collect();
    types.sort();
    types
}

/// External links from the "External links" panel.
fn external_links_of(document: &Html) -> Vec<ExternalLink> {
    let sel = Selector::parse("div.external_links li a").unwrap();
    document
        .select(&sel)
        .filter_map(|a| {
            let name = text_of(&a);
            let href = a.value().attr("href")?;
            if name.is_empty() || href.is_empty() {
                return None;
            }
            Some(ExternalLink {
                name,
                url: absolute(href),
            })
        })
        .collect()
}
