//! The online catalogues (Demozoo, Pouet, CPC Power, CPCRulez, NVG) for the app, as JSON: what
//! `jni_api` gives Kotlin. One HTTP client, one instance of each catalogue, created when first
//! used. Plain Rust (the calls block: the app calls them off its main thread); no lock is held
//! across a network call.
//!
//! Files and captcha images stay here under a token (see [`Catalogues::take`]), so that no
//! big payload goes through JSON.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use cpclib_amstrad_database::catalogue::{
    Captcha, Catalogue, Entry, Field, FieldKind, Link, Page, Query, Resolved, Sheet,
};
use cpclib_amstrad_database::net::Client;
use cpclib_amstrad_database::secrets::{self, Secret};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// How many results kept for Kotlin to take: the older go (a file nobody took).
const KEPT: usize = 6;

type Make = fn(Arc<Client>) -> Arc<dyn Catalogue>;

/// The catalogues, by the name Kotlin uses.
const NAMES: [(&str, Make); 5] = [
    ("demozoo", |c| Arc::new(cpclib_amstrad_database::demozoo_api::DemozooApi::new(c))),
    ("pouet", |c| Arc::new(cpclib_amstrad_database::pouet_api::PouetApi::new(c))),
    ("power", |c| Arc::new(cpclib_amstrad_database::power::CpcPower::new(c))),
    ("rulez", |c| Arc::new(cpclib_amstrad_database::rulez::CpcRulez::new(c))),
    ("nvg", |c| Arc::new(cpclib_amstrad_database::nvg::Nvg::new(c))),
];

#[derive(Default)]
pub struct Catalogues {
    client: OnceLock<Arc<Client>>,
    instances: Mutex<HashMap<&'static str, Arc<dyn Catalogue>>>,
    taken: Mutex<Taken>,
}

#[derive(Default)]
struct Taken {
    next: u64,
    /// In the order they were put.
    held: Vec<(u64, Vec<u8>)>,
}

/// The query as Kotlin sends it: `{"text": "...", "fields": {"kind": "demo"}}`.
#[derive(Deserialize, Default)]
struct QueryJson {
    #[serde(default)]
    text: String,
    #[serde(default)]
    fields: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct EntryJson<'a> {
    id: &'a str,
    title: &'a str,
    authors: &'a str,
    kind: &'a str,
    date: &'a str,
}

fn error(message: impl std::fmt::Display) -> String {
    json!({ "error": message.to_string() }).to_string()
}

fn field_json(field: &Field) -> Value {
    match &field.kind {
        FieldKind::Text => json!({ "key": field.key, "label": field.label, "kind": "text" }),
        FieldKind::Choice(choices) => json!({
            "key": field.key,
            "label": field.label,
            "kind": "choice",
            "choices": choices.iter().map(|(value, label)| json!({ "value": value, "label": label })).collect::<Vec<_>>(),
        }),
    }
}

fn page_json(page: &Page) -> Value {
    json!({
        "entries": page.entries.iter().map(|Entry { id, title, authors, kind, date }| {
            serde_json::to_value(EntryJson { id, title, authors, kind, date }).unwrap_or_default()
        }).collect::<Vec<_>>(),
        "number": page.number,
        "more": page.more,
        "total": page.total,
    })
}

fn sheet_json(sheet: &Sheet) -> Value {
    json!({
        "title": sheet.title,
        "authors": sheet.authors,
        "date": sheet.date,
        "kind": sheet.kind,
        "platforms": sheet.platforms,
        "description": sheet.description,
        "screenshot": sheet.screenshot,
        "links": sheet.links.iter().map(|l| json!({ "label": l.label, "url": l.url })).collect::<Vec<_>>(),
    })
}

impl Catalogues {
    /// The catalogue `name` (`demozoo`, `pouet`, `power`, `rulez`, `nvg`).
    fn get(&self, name: &str) -> Result<Arc<dyn Catalogue>, String> {
        let (key, make) = NAMES
            .iter()
            .find(|(key, _)| *key == name)
            .ok_or_else(|| format!("{name}: no such catalogue"))?;
        let client = self.client.get_or_init(Client::new).clone();
        let mut instances = self.instances.lock().unwrap_or_else(|e| e.into_inner());
        Ok(instances.entry(key).or_insert_with(|| make(client)).clone())
    }

    /// Keep `bytes` for [`Self::take`]; the token.
    fn keep(&self, bytes: Vec<u8>) -> u64 {
        let mut taken = self.taken.lock().unwrap_or_else(|e| e.into_inner());
        taken.next += 1;
        let token = taken.next;
        taken.held.push((token, bytes));
        if taken.held.len() > KEPT {
            taken.held.remove(0);
        }
        token
    }

    /// What was kept under `token`, once.
    pub fn take(&self, token: u64) -> Option<Vec<u8>> {
        let mut taken = self.taken.lock().unwrap_or_else(|e| e.into_inner());
        let at = taken.held.iter().position(|(t, _)| *t == token)?;
        Some(taken.held.remove(at).1)
    }

    /// The form of the catalogue: its name, its fields, the secret it needs (and whether it is set).
    pub fn fields(&self, catalogue: &str) -> String {
        let catalogue = match self.get(catalogue) {
            Ok(c) => c,
            Err(e) => return error(e),
        };
        let secret = catalogue.secret().map(|need| {
            json!({
                "name": need.name,
                "what": need.what,
                "help_url": need.help_url,
                "set": secrets::get(need.name).is_some(),
            })
        });
        json!({
            "name": catalogue.name(),
            "fields": catalogue.fields().iter().map(field_json).collect::<Vec<_>>(),
            "secret": secret,
        })
        .to_string()
    }

    /// Page `page` (from 0) of what `query_json` finds: a JSON page, or `{"error": ..}` (an error
    /// starting with `needs-key:` asks for the API key: see [`Self::set_secret`]).
    pub fn search(&self, catalogue: &str, query_json: &str, page: usize) -> String {
        let query: QueryJson = match serde_json::from_str(query_json) {
            Ok(q) => q,
            Err(e) => return error(format!("query: {e}")),
        };
        let query = Query { text: query.text, fields: query.fields };
        match self.get(catalogue).and_then(|c| c.search(&query, page)) {
            Ok(page) => page_json(&page).to_string(),
            Err(e) => error(e),
        }
    }

    /// The sheet of production `id`, as JSON.
    pub fn sheet(&self, catalogue: &str, id: &str) -> String {
        match self.get(catalogue).and_then(|c| c.sheet(id)) {
            Ok(sheet) => sheet_json(&sheet).to_string(),
            Err(e) => error(e),
        }
    }

    /// What a [`Resolved`] is for Kotlin: the bytes wait under a token.
    fn resolved(&self, resolved: Result<Resolved, String>) -> String {
        match resolved {
            Ok(Resolved::File { name, bytes }) => {
                json!({ "type": "file", "name": name, "token": self.keep(bytes) }).to_string()
            }
            Ok(Resolved::Captcha(Captcha { image, state })) => {
                json!({ "type": "captcha", "state": state, "token": self.keep(image) }).to_string()
            }
            Ok(Resolved::Page { url }) => json!({ "type": "page", "url": url }).to_string(),
            Err(e) => error(e),
        }
    }

    /// What following the link gives: `{"type":"file","name","token"}`, `{"type":"captcha",
    /// "state","token"}` (the token is the image), `{"type":"page","url"}` or `{"error"}`.
    pub fn resolve(&self, catalogue: &str, label: &str, url: &str) -> String {
        let link = Link { label: label.to_owned(), url: url.to_owned() };
        let resolved = self.get(catalogue).and_then(|c| c.resolve(&link));
        self.resolved(resolved)
    }

    /// The answer of the user to a captcha (`state` from [`Self::resolve`]): as [`Self::resolve`].
    pub fn answer(&self, catalogue: &str, state: &str, answer: &str) -> String {
        // the answer only needs the state, not the image
        let captcha = Captcha { image: Vec::new(), state: state.to_owned() };
        let resolved = self.get(catalogue).and_then(|c| c.answer(&captcha, answer));
        self.resolved(resolved)
    }

    /// A picture (a screenshot).
    pub fn image(&self, catalogue: &str, url: &str) -> Result<Vec<u8>, String> {
        self.get(catalogue)?.image(url)
    }

    /// Keep the secret `name` (the Demozoo API key); the reason it could not.
    pub fn set_secret(&self, name: &str, value: &str) -> Result<(), String> {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(format!("{name}: not a secret name"));
        }
        secrets::set(name, &Secret::new(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpclib_amstrad_database::catalogue::SecretNeed;

    struct Fake;

    impl Catalogue for Fake {
        fn name(&self) -> &'static str {
            "Fake"
        }
        fn fields(&self) -> Vec<Field> {
            vec![Field { key: "kind", label: "Kind", kind: FieldKind::Choice(vec![("", "All"), ("demo", "Demo")]) }]
        }
        fn secret(&self) -> Option<SecretNeed> {
            Some(SecretNeed { name: "fake-test-secret", what: "a key", help_url: "https://example.org" })
        }
        fn search(&self, query: &Query, page: usize) -> Result<Page, String> {
            if query.text == "key" {
                return Err("needs-key: please".into());
            }
            Ok(Page {
                entries: vec![Entry {
                    id: "1".into(),
                    title: format!("{}/{}", query.text, query.field("kind")),
                    ..Entry::default()
                }],
                number: page,
                more: true,
                total: Some(9),
            })
        }
        fn sheet(&self, id: &str) -> Result<Sheet, String> {
            Ok(Sheet { title: id.into(), links: vec![Link { label: "a".into(), url: "u".into() }], ..Sheet::default() })
        }
        fn resolve(&self, link: &Link) -> Result<Resolved, String> {
            Ok(match link.url.as_str() {
                "file" => Resolved::File { name: "x.dsk".into(), bytes: vec![1, 2, 3] },
                "captcha" => Resolved::Captcha(Captcha { image: vec![9], state: "S".into() }),
                url => Resolved::Page { url: url.into() },
            })
        }
        fn answer(&self, captcha: &Captcha, answer: &str) -> Result<Resolved, String> {
            assert_eq!(captcha.state, "S");
            Ok(Resolved::File { name: answer.into(), bytes: vec![4] })
        }
        fn image(&self, _: &str) -> Result<Vec<u8>, String> {
            Ok(vec![7])
        }
    }

    fn catalogues() -> Catalogues {
        let c = Catalogues::default();
        c.instances.lock().unwrap().insert("demozoo", Arc::new(Fake));
        c
    }

    fn parse(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn the_form_the_pages_and_the_sheets_are_json() {
        let c = catalogues();
        let form = parse(&c.fields("demozoo"));
        assert_eq!(form["fields"][0]["choices"][1]["value"], "demo");
        assert_eq!(form["secret"]["name"], "fake-test-secret");
        let page = parse(&c.search("demozoo", r#"{"text":"a","fields":{"kind":"demo"}}"#, 2));
        assert_eq!(page["entries"][0]["title"], "a/demo");
        assert_eq!((page["number"].as_u64(), page["more"].as_bool(), page["total"].as_u64()), (Some(2), Some(true), Some(9)));
        assert!(parse(&c.search("demozoo", r#"{"text":"key"}"#, 0))["error"].as_str().unwrap().starts_with("needs-key:"));
        assert!(parse(&c.search("demozoo", "nonsense", 0))["error"].is_string());
        assert!(parse(&c.search("nowhere", "{}", 0))["error"].is_string());
        assert_eq!(parse(&c.sheet("demozoo", "7"))["links"][0]["url"], "u");
    }

    #[test]
    fn files_and_captchas_wait_under_a_token() {
        let c = catalogues();
        let file = parse(&c.resolve("demozoo", "l", "file"));
        assert_eq!((file["type"].as_str(), file["name"].as_str()), (Some("file"), Some("x.dsk")));
        let token = file["token"].as_u64().unwrap();
        assert_eq!(c.take(token), Some(vec![1, 2, 3]));
        assert_eq!(c.take(token), None, "once");
        let captcha = parse(&c.resolve("demozoo", "l", "captcha"));
        assert_eq!(captcha["state"], "S");
        assert_eq!(c.take(captcha["token"].as_u64().unwrap()), Some(vec![9]));
        let answered = parse(&c.answer("demozoo", "S", "abc"));
        assert_eq!(answered["name"], "abc");
        assert_eq!(parse(&c.resolve("demozoo", "l", "http://x"))["type"], "page");
        assert_eq!(c.image("demozoo", "u"), Ok(vec![7]));
        // the oldest go
        let first = parse(&c.resolve("demozoo", "l", "file"))["token"].as_u64().unwrap();
        for _ in 0..KEPT {
            c.resolve("demozoo", "l", "file");
        }
        assert_eq!(c.take(first), None);
    }

    #[test]
    fn secret_names_are_checked() {
        assert!(Catalogues::default().set_secret("../x", "v").is_err());
    }
}
