//! Following a link to a file: the pages that stand in front of it (scene.org's file page, a
//! catalogue's own page) are crossed, a page with nothing to download is told as such.

use crate::catalogue::Resolved;
use crate::net::{safe_file_name, Client, Response};

/// The extensions of what the emulator opens (and of the archives that hold it).
pub const FILE_EXTENSIONS: &[&str] = &[
    "zip", "7z", "gz", "tgz", "dsk", "hfe", "cpr", "sna", "cdt", "tzx", "bin", "bas",
];

/// How many pages are crossed before giving up.
const MAX_PAGES: u8 = 3;

/// The file `url` gives, whatever stands in front of it.
pub fn follow(client: &Client, url: &str) -> Result<Resolved, String> {
    follow_depth(client, url, 0)
}

fn follow_depth(client: &Client, url: &str, depth: u8) -> Result<Resolved, String> {
    let url = rewrite(url);
    if let Some(resolved) = crate::power::page(client, &url)? {
        return Ok(resolved);
    }
    if let Some(resolved) = crate::rulez::page(client, &url)? {
        return Ok(resolved);
    }
    let response = client.get(&url)?;
    if !response.is_web_page() {
        return Ok(file_of(&response));
    }
    if depth >= MAX_PAGES {
        return Ok(Resolved::Page { url: response.url });
    }
    match file_link(&response) {
        Some(link) => follow_depth(client, &link, depth + 1),
        None => Ok(Resolved::Page { url: response.url }),
    }
}

/// The address of the file for a page that is known to stand in front of one.
pub fn rewrite(url: &str) -> String {
    // scene.org: `/view/<path>` is the page of the file, `/get/<path>` the file (on a mirror)
    if let Some(rest) = url.strip_prefix("https://files.scene.org/view/") {
        return format!("https://files.scene.org/get/{rest}");
    }
    if let Some(rest) = url.strip_prefix("http://files.scene.org/view/") {
        return format!("https://files.scene.org/get/{rest}");
    }
    url.to_owned()
}

/// The file an answer is: its name from the server, else from the address.
pub fn file_of(response: &Response) -> Resolved {
    let name = response
        .file_name
        .clone()
        .or_else(|| {
            let path = url::Url::parse(&response.url).ok()?.path().to_owned();
            let last = path.rsplit('/').next().unwrap_or_default().to_owned();
            (!last.is_empty()).then(|| crate::net::percent_decode(&last))
        })
        .unwrap_or_else(|| "download".to_owned());
    Resolved::File { name: safe_file_name(&name), bytes: response.body.clone() }
}

/// The link of a web page that leads to a file: the first whose address ends with a known
/// extension (queries ignored), made absolute.
pub fn file_link(response: &Response) -> Option<String> {
    let html = scraper::Html::parse_document(&response.text());
    let anchors = scraper::Selector::parse("a[href]").ok()?;
    let base = url::Url::parse(&response.url).ok()?;
    html.select(&anchors)
        .filter_map(|a| a.value().attr("href"))
        .filter_map(|href| base.join(href).ok())
        .filter(|link| matches!(link.scheme(), "http" | "https"))
        .find(|link| {
            let path = link.path().to_ascii_lowercase();
            FILE_EXTENSIONS.iter().any(|ext| path.ends_with(&format!(".{ext}")))
        })
        .map(|link| link.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str, html: &str) -> Response {
        Response {
            url: url.to_owned(),
            status: 200,
            content_type: "text/html".into(),
            file_name: None,
            body: html.as_bytes().to_vec(),
        }
    }

    #[test]
    fn scene_org_pages_become_files() {
        assert_eq!(
            rewrite("https://files.scene.org/view/parties/2020/x.zip"),
            "https://files.scene.org/get/parties/2020/x.zip"
        );
        assert_eq!(rewrite("https://example.org/a.dsk"), "https://example.org/a.dsk");
    }

    #[test]
    fn a_page_leads_to_its_first_file() {
        let response = page(
            "https://example.org/prods/1/",
            r#"<a href="/about">about</a><a href="dl/game.ZIP?x=1">get</a><a href="other.dsk">o</a>"#,
        );
        assert_eq!(file_link(&response).as_deref(), Some("https://example.org/prods/1/dl/game.ZIP?x=1"));
        assert_eq!(file_link(&page("https://e.org/", "<a href=/a>a</a>")), None);
    }

    #[test]
    fn a_file_has_the_name_the_server_gives_else_the_addresss() {
        let mut response = page("https://e.org/files/My%20Game.dsk?x=1", "");
        response.content_type = "application/octet-stream".into();
        response.body = b"MV - CPC".to_vec();
        assert!(matches!(file_of(&response), Resolved::File { name, .. } if name == "My Game.dsk"));
        response.file_name = Some("served.zip".into());
        assert!(matches!(file_of(&response), Resolved::File { name, .. } if name == "served.zip"));
    }
}
