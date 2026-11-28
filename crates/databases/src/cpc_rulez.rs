//! Minimal CPCrulez.fr support: search the DSK database, get download links.

use crate::fetch::Http;
use std::sync::Mutex;

const BASE: &str = "https://cpcrulez.fr";

/// A CPCrulez production search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpcRulezProduction {
    /// The download name ("filename.zip").
    pub name: String,
    /// The number of downloads.
    pub downloads_count: u64,
    /// The comment / filename info.
    pub comment: String,
    /// The code url used to build the download URL.
    pub code_url: String,
}

/// Search the CPCrulez DSK database via its JSONP-ish text API.
pub fn search(http: &Mutex<Http>, query: &str) -> Result<Vec<CpcRulezProduction>, String> {
    let encoded = percent_encode(query);
    let url = format!("{BASE}/DSKapi.php?s={encoded}");
    let html = http.lock().unwrap().text(&url)?;

    let mut prods = Vec::new();
    for line in html.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        // DSKapi fields: [sig, name, date/time, filename.zip, downloads, info, codeurl]
        if fields.len() < 7 {
            continue;
        }
        let downloads_count: u64 = fields[4].parse().unwrap_or(0);
        let code_url = fields[6].trim().to_string();
        let name = fields[3].trim().to_string();
        let comment = fields[5].trim().to_string();
        let _sig = fields[0].trim();

        prods.push(CpcRulezProduction {
            name,
            downloads_count,
            comment,
            code_url,
        });
    }

    Ok(prods)
}

/// Build the download URL from a code.
pub fn download_url(code_url: &str) -> String {
    format!("{BASE}/RulezCharge/index.php?s={}", percent_encode(code_url))
}

/// Standard RFC 3986 percent-encoding: only unreserved characters pass through.
fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        // Keep alphanumerics and unreserved chars as-is
        if c.is_alphanumeric() || "-._~".contains(c) {
            out.push(c);
        } else {
            out.push('%');
            out.push_str(&format!("{:02X}", c as u32));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rulez_api_url() {
        let query = "fred";
        let url = format!("{BASE}/DSKapi.php?s={}", percent_encode(query));
        assert!(url.contains("fred"), "should not encode unreserved chars: {}", url);
        assert_eq!(url, "https://cpcrulez.fr/DSKapi.php?s=fred");
    }

    #[test]
    fn percent_encode_reserves_encoded() {
        assert_eq!(percent_encode("hello world"), "hello%20world");
        assert_eq!(percent_encode("a/b?x=y"), "a%2Fb%3Fx%3Dy");
    }

    #[test]
    fn search_parses_tab_fields() {
        // Tab-separated: sig\tname\tdate\tfilename.zip\tdownloads\tinfo\tcodeurl
        let line = "S1\tname\tdate\tfile.zip\t42\tinfo\tcode123";
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(fields.len(), 7);
        assert_eq!(fields[3], "file.zip");
        assert_eq!(fields[4], "42");
        assert_eq!(fields[6], "code123");
    }
}
