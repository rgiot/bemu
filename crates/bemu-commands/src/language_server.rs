//! cpclib-lsp, the CPC sources' language server, as the windows that show a source use it: what
//! each piece of the source is, its errors while it is typed, and what may be typed at a place of
//! it. The server is the user's own, the `cpclib-lsp` chosen or of the `PATH`, or the one
//! downloaded; without it the source is plain text.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

use serde_json::{json, Value};

/// The longest message read (a server gone wrong).
const LONGEST: usize = 64 << 20;

/// What the source is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Basm,
    Basic,
    Bndbuild,
    Csl,
}

impl Language {
    /// Its name in the protocol, and the address of a source with no file.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Basm => ("basm", "untitled:source.asm"),
            Self::Basic => ("locomotive-basic", "untitled:listing.bas"),
            Self::Bndbuild => ("bndbuild", "untitled:bndbuild.yml"),
            Self::Csl => ("csl", "untitled:script.csl"),
        }
    }
}

/// What a piece of the source is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Instruction,
    Directive,
    Macro,
    Register,
    Number,
    Text,
    Comment,
    Constant,
    Label,
    Operator,
    Other,
}

impl Kind {
    /// The name of a token's type in the server's legend.
    fn of(name: &str) -> Self {
        match name {
            "keyword" => Self::Instruction,
            "macro" => Self::Directive,
            "function" | "decorator" => Self::Macro,
            "variable" => Self::Register,
            "number" => Self::Number,
            "string" => Self::Text,
            "comment" => Self::Comment,
            "enumMember" => Self::Constant,
            "type" | "namespace" => Self::Label,
            "operator" => Self::Operator,
            _ => Self::Other,
        }
    }
}

/// A piece of a line, in bytes of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

/// What is wrong in a line, in bytes of it (`start == end`: at a place).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Problem {
    pub start: usize,
    pub end: usize,
    pub error: bool,
    pub message: String,
}

pub use crate::candidate::Candidate;

/// A rule of a bndbuild project: a target, as its template names it once expanded, and its lines in
/// the project as written, from 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub target: String,
    pub first: usize,
    pub last: usize,
}

/// What can be run from a line of a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// From 1.
    pub line: usize,
    pub target: String,
    /// One command of the rule, from 0 (`None`: the rule).
    pub command: Option<usize>,
}

/// A line and what was said of it: shown while the line is still that one.
#[derive(Clone, Debug, Default)]
struct Line {
    text: String,
    tokens: Vec<Token>,
}

/// Where a symbol is defined, or the file an include names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    /// `None`: in the source itself.
    pub file: Option<PathBuf>,
    /// From 1.
    pub line: usize,
}

/// A definition asked: the request's number, and the source with the symbol added that it is about,
/// if it is not the source itself: its address, its lines.
struct Defining {
    id: i64,
    place: Value,
    copy: Option<(String, usize)>,
    /// How many times it is asked again when nothing is found.
    again: u8,
}

/// The server at work on one source.
pub struct Server {
    child: Child,
    language: Language,
    to: Sender<Value>,
    from: Receiver<Value>,
    /// The types of the tokens, once the server is ready.
    legend: Option<Vec<Kind>>,
    /// The source as last given: its address, its text.
    source: Option<(String, String)>,
    version: i64,
    /// The text whose tokens are asked, and that request's number.
    asked: Option<(i64, String)>,
    /// The text changed since they were.
    again: bool,
    /// The answers in a row that had no tokens: the source was not read yet.
    unready: u8,
    id: i64,
    /// The request of candidates whose answer is waited for: the last one.
    completing: Option<i64>,
    candidates: Option<Vec<Candidate>>,
    /// The request of a definition whose answer is waited for, and the last answer.
    defining: Option<Defining>,
    defined: Option<Option<Definition>>,
    /// The request of the rules whose answer is waited for, and the text it is about.
    ruling: Option<(i64, String)>,
    rules: Option<(String, Vec<Rule>)>,
    /// The same of what can be run.
    running: Option<(i64, String)>,
    runs: Option<(String, Vec<Run>)>,
    /// The request of a new line's number, and the answer: the line, from 0, what starts it.
    numbering: Option<i64>,
    number: Option<(usize, String)>,
    lines: Vec<Line>,
    /// Each with the text of its line and its number, from 0.
    problems: Vec<(usize, String, Problem)>,
    /// Told apart from what was said before.
    pub changes: u64,
}

/// The program `name` of the `PATH`, in its folders only, never the current one; or where `cargo
/// install` puts it, which a program started from a desktop may not have in its `PATH`.
pub(crate) fn in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    std::env::split_paths(&path)
        .chain(home.map(|home| Path::new(&home).join(".cargo").join("bin")))
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        .find(|program| program.is_file())
}

/// Whether the server is the one downloaded, whatever this machine has (Tools > cpclib's tools).
static OWN: AtomicBool = AtomicBool::new(false);

pub fn use_own(own: bool) {
    OWN.store(own, Ordering::Relaxed);
}

pub fn is_own() -> bool {
    OWN.load(Ordering::Relaxed)
}

/// The server of this machine (see [`in_path`]), else the one downloaded; that one only when it is
/// the one wanted ([`use_own`]).
pub fn find() -> Option<PathBuf> {
    first(
        is_own(),
        || in_path("cpclib-lsp"),
        || crate::cpclib_tools::Tool::Lsp.downloaded(),
    )
}

fn first(
    own: bool,
    machine: impl FnOnce() -> Option<PathBuf>,
    downloaded: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    (!own).then(machine).flatten().or_else(downloaded)
}

impl Server {
    /// Start `program`; `wake` is called when it said something.
    pub fn start(program: &Path, language: Language, wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let mut command = Command::new(program);
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // no console
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn()?;
        let mut input = child.stdin.take().expect("piped");
        let output = child.stdout.take().expect("piped");
        let (to, messages) = channel::<Value>();
        // the pipes are waited for apart: a slow server holds nothing back here
        std::thread::spawn(move || {
            for message in messages {
                let message = message.to_string();
                let sent = write!(input, "Content-Length: {}\r\n\r\n{message}", message.len());
                if sent.and_then(|()| input.flush()).is_err() {
                    break;
                }
            }
        });
        let (said, from) = channel();
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            while let Some(message) = read(&mut output) {
                if said.send(message).is_err() {
                    return;
                }
                wake();
            }
            drop(said);
            wake();
        });
        let mut server = Self {
            child,
            language,
            to,
            from,
            legend: None,
            source: None,
            version: 0,
            asked: None,
            again: false,
            unready: 0,
            id: 0,
            completing: None,
            candidates: None,
            defining: None,
            defined: None,
            ruling: None,
            rules: None,
            running: None,
            runs: None,
            numbering: None,
            number: None,
            lines: Vec::new(),
            problems: Vec::new(),
            changes: 0,
        };
        server.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "clientInfo": { "name": "bemu" },
                "rootUri": null,
                "capabilities": {
                    "textDocument": {
                        "semanticTokens": {
                            "requests": { "full": true }, "tokenTypes": [], "tokenModifiers": [],
                            "formats": ["relative"],
                        },
                        "publishDiagnostics": {},
                        "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
                        "completion": { "completionItem": { "snippetSupport": true } },
                    },
                },
            }),
        );
        Ok(server)
    }

    /// The source is `text`, of `file` if it has one. `false`: the server is gone.
    pub fn update(&mut self, file: Option<&Path>, text: &str) -> bool {
        loop {
            match self.from.try_recv() {
                Ok(message) => self.take(&message),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
        if self.legend.is_none() {
            return true;
        }
        let (id, unsaved) = self.language.names();
        let same_file = |uri: &str| match file {
            Some(file) => uri == file_uri(file),
            None => uri == unsaved,
        };
        match &self.source {
            Some((uri, given)) if same_file(uri) => {
                if given == text {
                    return true;
                }
                let uri = uri.clone();
                self.version += 1;
                self.notify(
                    "textDocument/didChange",
                    json!({
                        "textDocument": { "uri": uri, "version": self.version },
                        "contentChanges": [{ "text": text }],
                    }),
                );
                self.source = Some((uri, text.to_owned()));
            }
            other => {
                if let Some((uri, _)) = other {
                    let params = json!({ "textDocument": { "uri": uri } });
                    self.notify("textDocument/didClose", params);
                    self.lines.clear();
                    self.problems.clear();
                    self.changes += 1;
                }
                let uri = file.map_or_else(|| unsaved.to_owned(), file_uri);
                self.version += 1;
                self.notify(
                    "textDocument/didOpen",
                    json!({ "textDocument": {
                        "uri": uri, "languageId": id, "version": self.version, "text": text,
                    }}),
                );
                self.source = Some((uri, text.to_owned()));
            }
        }
        self.ask();
        true
    }

    /// Ask what may be typed at `column` (in bytes) of line `number`, from 0, of the source as
    /// last given; [`Self::candidates`] has the answer. `false`: the server is not ready yet.
    pub fn complete(&mut self, number: usize, column: usize) -> bool {
        let Some(params) = self.place(number, column) else {
            return false;
        };
        self.candidates = None;
        self.completing = Some(self.request("textDocument/completion", params));
        true
    }

    /// Line `number`, from 0, was just begun in the source as last given: ask what starts it (the
    /// number of a line of BASIC). [`Self::line_start`] has the answer.
    pub fn line_begun(&mut self, number: usize) {
        let Some(mut params) = self.place(number, 0) else {
            return;
        };
        params["ch"] = json!("\n");
        params["options"] = json!({ "tabSize": 4, "insertSpaces": true });
        self.numbering = Some(self.request("textDocument/onTypeFormatting", params));
    }

    /// What the last of them found, once: the line, from 0, what is to be typed at its start.
    pub fn line_start(&mut self) -> Option<(usize, String)> {
        self.number.take()
    }

    /// What the last [`Self::complete`] found, once.
    pub fn candidates(&mut self) -> Option<Vec<Candidate>> {
        self.candidates.take()
    }

    /// Byte `column` of line `number`, from 0, of the source as last given, as a request says it.
    fn place(&self, number: usize, column: usize) -> Option<Value> {
        let (uri, text) = self.source.as_ref()?;
        let line = text.split('\n').nth(number).unwrap_or_default();
        let units = line.get(..column).unwrap_or(line).encode_utf16().count();
        Some(json!({
            "textDocument": { "uri": uri },
            "position": { "line": number, "character": units },
        }))
    }

    /// Ask where what is at byte `column` of line `number`, from 0, is defined: a symbol, the file of
    /// an include. [`Self::definition`] has the answer. `false`: the server is not ready yet.
    pub fn define_at(&mut self, number: usize, column: usize) -> bool {
        let Some(params) = self.place(number, column) else {
            return false;
        };
        // (no colours yet: the source may not be read)
        let again = if self.lines.is_empty() { UNREADY } else { 0 };
        self.ask_definition(params, None, again);
        true
    }

    fn ask_definition(&mut self, place: Value, copy: Option<(String, usize)>, again: u8) {
        self.defined = None;
        let id = self.request("textDocument/definition", place.clone());
        if let Some(Defining {
            copy: Some((before, _)),
            ..
        }) = self.defining.take()
        {
            if copy.as_ref().is_none_or(|(copy, _)| *copy != before) {
                self.notify(
                    "textDocument/didClose",
                    json!({ "textDocument": { "uri": before } }),
                );
            }
        }
        self.defining = Some(Defining {
            id,
            place,
            copy,
            again,
        });
    }

    /// As [`Self::define_at`] for a symbol by its name, as the source would see it. The protocol asks
    /// about a place: that of the name written at the end of a copy of the source, in no file.
    pub fn define(&mut self, symbol: &str) -> bool {
        let Some((uri, text)) = &self.source else {
            return false;
        };
        let folder = uri.rfind(['/', ':']).map_or("", |at| &uri[..=at]);
        let copy = format!("{folder}bemu-symbol.asm");
        let text = format!("{text}\n dw {symbol}\n");
        let lines = text.matches('\n').count() - 1;
        self.version += 1;
        let (language, _) = self.language.names();
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": {
                "uri": copy, "languageId": language, "version": self.version, "text": text,
            }}),
        );
        // (the last character: a local label is a part of its name)
        let column = " dw ".len() + symbol.encode_utf16().count().saturating_sub(1);
        let params = json!({
            "textDocument": { "uri": copy },
            "position": { "line": lines, "character": column },
        });
        self.ask_definition(params, Some((copy, lines)), UNREAD);
        true
    }

    /// What the last of them found, once (`Some(None)`: nothing).
    pub fn definition(&mut self) -> Option<Option<Definition>> {
        self.defined.take()
    }

    /// The rules of the project `text`, asked when it is the source as last given. `None`: they are
    /// not known (yet).
    pub fn rules(&mut self, text: &str) -> Option<&[Rule]> {
        let known = self.rules.as_ref().is_some_and(|(of, _)| of == text);
        let asked = self.ruling.as_ref().is_some_and(|(_, of)| of == text);
        if let Some((uri, _)) = self.source.clone().filter(|(_, given)| !known && !asked && given == text) {
            let id = self.request("textDocument/documentSymbol", json!({ "textDocument": { "uri": uri } }));
            self.ruling = Some((id, text.to_owned()));
        }
        self.rules.as_ref().filter(|_| known).map(|(_, rules)| rules.as_slice())
    }

    /// What can be run in the project, asked again when the source as last given changed: its rules, then
    /// their commands, each with its line in `now`, the text as it is.
    pub fn runs(&mut self, now: &str) -> Vec<Run> {
        if let Some((_, text)) = self.source.clone().filter(|_| !self.lines.is_empty()) {
            self.rules(&text);
        }
        self.ask_runs();
        let rules = self.rules.iter().flat_map(|(of, rules)| {
            let run = |rule: &Rule| Run {
                line: rule.first,
                target: rule.target.clone(),
                command: None,
            };
            rules.iter().map(move |rule| (of, run(rule)))
        });
        let commands = self
            .runs
            .iter()
            .flat_map(|(of, runs)| runs.iter().map(move |run| (of, run.clone())));
        // (the lines above and under what is typed are the same)
        let place = |(of, run): (&String, Run)| {
            Some(Run {
                line: crate::source_map::moved(of, now, run.line)?,
                ..run
            })
        };
        rules.chain(commands).filter_map(place).collect()
    }

    fn ask_runs(&mut self) {
        // (one request at a time; not before the source was read: nothing would be found)
        if self.running.is_none() && !self.lines.is_empty() {
            let known = self.runs.as_ref().map(|(of, _)| of);
            if let Some((uri, text)) = self
                .source
                .clone()
                .filter(|(_, given)| known != Some(given))
            {
                let id = self.request(
                    "textDocument/codeLens",
                    json!({ "textDocument": { "uri": uri } }),
                );
                self.running = Some((id, text));
            }
        }
    }

    /// The tokens of line `number`, from 0, which reads `text` now.
    pub fn tokens(&self, number: usize, text: &str) -> Vec<Token> {
        let Some(line) = self.lines.get(number) else { return Vec::new() };
        if line.text == text {
            return line.tokens.clone();
        }
        // the line being typed: what it had up to where it differs
        let same = line.text.bytes().zip(text.bytes()).take_while(|(a, b)| a == b).count();
        line.tokens.iter().filter(|token| token.end <= same).copied().collect()
    }

    /// What is wrong in line `number`, from 0, if it still reads `text`.
    pub fn problems<'a>(&'a self, number: usize, text: &'a str) -> impl Iterator<Item = &'a Problem> {
        self.problems
            .iter()
            .filter(move |(at, was, _)| *at == number && was == text)
            .map(|(_, _, problem)| problem)
    }

    /// The source is `now` and its tokens are yet to come: with lines added or removed, those
    /// below keep theirs.
    pub fn follow(&mut self, now: &str) {
        let now: Vec<&str> = now.split('\n').collect();
        let was = self.lines.len();
        if was == now.len() {
            return;
        }
        let top = self.lines.iter().zip(&now).take_while(|(a, b)| a.text == **b).count();
        if now.len() > was {
            let more = now.len() - was;
            let at = top.min(was);
            self.lines.splice(at..at, std::iter::repeat_n(Line::default(), more));
        } else {
            let end = (top + was - now.len()).min(was);
            self.lines.drain(top.min(end)..end);
        }
    }

    /// Ask what the pieces of the source are, one request at a time.
    fn ask(&mut self) {
        if self.asked.is_some() {
            self.again = true;
            return;
        }
        let Some((uri, text)) = self.source.clone() else { return };
        self.again = false;
        let id = self.request(
            "textDocument/semanticTokens/full",
            json!({ "textDocument": { "uri": uri } }),
        );
        self.asked = Some((id, text));
    }

    fn request(&mut self, method: &str, params: Value) -> i64 {
        self.id += 1;
        let message = json!({ "jsonrpc": "2.0", "id": self.id, "method": method, "params": params });
        // the server gone is seen by `update`
        let _ = self.to.send(message);
        self.id
    }

    fn notify(&self, method: &str, params: Value) {
        let _ = self.to.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn take(&mut self, message: &Value) {
        let id = message["id"].as_i64();
        match message["method"].as_str() {
            Some("textDocument/publishDiagnostics") => {
                let params = &message["params"];
                if let Some((uri, text)) = &self.source {
                    if params["uri"].as_str() == Some(uri) {
                        self.problems = problems(&params["diagnostics"], text);
                        self.changes += 1;
                    }
                }
            }
            // what it asks has no answer here, but one is waited for
            Some(_) if !message["id"].is_null() => {
                let _ = self.to.send(json!({ "jsonrpc": "2.0", "id": message["id"], "result": null }));
            }
            Some(_) => {}
            None if self.legend.is_none() => {
                let legend = &message["result"]["capabilities"]["semanticTokensProvider"]["legend"];
                let kinds = legend["tokenTypes"].as_array().map(Vec::as_slice).unwrap_or_default();
                let kinds = kinds.iter().map(|name| Kind::of(name.as_str().unwrap_or_default()));
                self.legend = Some(kinds.collect());
                self.notify("initialized", json!({}));
            }
            None if id.is_some() && id == self.completing => {
                self.completing = None;
                self.candidates = Some(candidates(&message["result"]));
            }
            None if id.is_some() && id == self.numbering => {
                self.numbering = None;
                let edit = &message["result"][0];
                let line = edit["range"]["start"]["line"].as_u64();
                let text = edit["newText"].as_str();
                self.number = line
                    .zip(text)
                    .map(|(line, text)| (line as usize, text.to_owned()));
            }
            None if id.is_some() && id == self.defining.as_ref().map(|asked| asked.id) => {
                let asked = self.defining.take().expect("asked");
                // (asked before the source was read, as the tokens may be)
                if message["result"].is_null() && asked.again > 0 {
                    self.ask_definition(asked.place, asked.copy, asked.again - 1);
                    return;
                }
                if let Some((copy, _)) = &asked.copy {
                    self.notify(
                        "textDocument/didClose",
                        json!({ "textDocument": { "uri": copy } }),
                    );
                }
                let own = self.source.as_ref().map_or("", |(uri, _)| uri);
                self.defined = Some(definition(&message["result"], own, asked.copy.as_ref()));
            }
            None if id.is_some() && id == self.ruling.as_ref().map(|(asked, _)| *asked) => {
                let (_, text) = self.ruling.take().expect("asked");
                self.rules = Some((text, rules(&message["result"])));
            }
            None if id.is_some() && id == self.running.as_ref().map(|(asked, _)| *asked) => {
                let (_, text) = self.running.take().expect("asked");
                self.runs = Some((text, runs(&message["result"])));
            }
            None => {
                if self.asked.as_ref().map(|(asked, _)| *asked) != id {
                    return;
                }
                let (_, text) = self.asked.take().expect("asked");
                // no answer: the server takes its messages side by side, and this one was asked
                // before the source was read. A source that does not change asks only here
                if message["result"].is_null() && self.unready < UNREADY {
                    self.unready += 1;
                    self.ask();
                    return;
                }
                self.unready = 0;
                let data: Vec<usize> = message["result"]["data"]
                    .as_array()
                    .map(|data| data.iter().filter_map(Value::as_u64).map(|n| n as usize).collect())
                    .unwrap_or_default();
                self.lines = lines(&data, &text, self.legend.as_deref().unwrap_or_default());
                self.changes += 1;
                if self.again {
                    self.ask();
                }
            }
        }
    }
}

/// How many times tokens are asked again before the server is taken to have none.
const UNREADY: u8 = 200;

/// How many times the definition of a name is: nothing else tells that the copy it is in was read.
const UNREAD: u8 = 5;

impl Drop for Server {
    fn drop(&mut self) {
        // it writes nothing of the source: no farewell to wait for
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn file_uri(file: &Path) -> String {
    use std::fmt::Write;
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_owned());
    let mut uri = String::from("file://");
    let path = file.to_string_lossy().replace('\\', "/");
    if !path.starts_with('/') {
        uri.push('/');
    }
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~:".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri
}

/// The file whose address is `uri` (`None`: it is no file).
fn uri_file(uri: &str) -> Option<PathBuf> {
    let path = uri.strip_prefix("file://")?;
    let (mut bytes, mut left) = (Vec::new(), path.as_bytes());
    while let Some((&byte, after)) = left.split_first() {
        let hex = after
            .get(..2)
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        let (byte, after) = match hex {
            Some(escaped) if byte == b'%' => (escaped, &after[2..]),
            _ => (byte, after),
        };
        bytes.push(byte);
        left = after;
    }
    let path = String::from_utf8(bytes).ok()?;
    // (`/C:/...` on Windows)
    let path = if cfg!(windows) {
        path.trim_start_matches('/')
    } else {
        &path
    };
    Some(path.into())
}

/// The definition a server answers, one or several, `own` being the source, or its `copy`.
fn definition(result: &Value, own: &str, copy: Option<&(String, usize)>) -> Option<Definition> {
    let one = result
        .as_array()
        .map_or(Some(result), |several| several.first())?;
    let (uri, range) = match one["targetUri"].as_str() {
        Some(uri) => (uri, &one["targetSelectionRange"]),
        None => (one["uri"].as_str()?, &one["range"]),
    };
    let line = range["start"]["line"].as_u64()? as usize;
    let in_copy = copy.filter(|(copy, _)| copy == uri);
    // (the line added is not one of the source)
    if in_copy.is_some_and(|(_, lines)| line >= *lines) {
        return None;
    }
    let file = if in_copy.is_some() || uri == own {
        None
    } else {
        Some(uri_file(uri)?)
    };
    Some(Definition {
        file,
        line: line + 1,
    })
}

/// The next message (`None`: no more, or not one).
fn read(output: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut header = String::new();
        if output.read_line(&mut header).ok()? == 0 {
            return None;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().ok();
            }
        }
    }
    let mut body = vec![0; length.filter(|length| *length <= LONGEST)?];
    output.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

/// The byte of `line` at `units` UTF-16 units, as the protocol counts.
fn byte_at(line: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, c) in line.char_indices() {
        if seen >= units {
            return at;
        }
        seen += c.len_utf16();
    }
    line.len()
}

/// The lines of `text` with their tokens: five numbers each, its place from the one before.
fn lines(data: &[usize], text: &str, legend: &[Kind]) -> Vec<Line> {
    let mut lines: Vec<Line> =
        text.split('\n').map(|text| Line { text: text.to_owned(), tokens: Vec::new() }).collect();
    let (mut number, mut unit) = (0usize, 0usize);
    for token in data.chunks_exact(5) {
        if token[0] > 0 {
            number = number.saturating_add(token[0]);
            unit = 0;
        }
        unit = unit.saturating_add(token[1]);
        let Some(line) = lines.get_mut(number) else { break };
        let start = byte_at(&line.text, unit);
        let end = byte_at(&line.text, unit.saturating_add(token[2]));
        let kind = legend.get(token[3]).copied().unwrap_or(Kind::Other);
        // in order, one after the other
        if start < end && line.tokens.last().is_none_or(|last| last.end <= start) {
            line.tokens.push(Token { start, end, kind });
        }
    }
    lines
}

/// The errors and warnings (not the advice), a line at a time.
fn problems(diagnostics: &Value, text: &str) -> Vec<(usize, String, Problem)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut problems = Vec::new();
    for diagnostic in diagnostics.as_array().into_iter().flatten() {
        let severity = diagnostic["severity"].as_u64().unwrap_or(1);
        if severity > 2 {
            continue;
        }
        let place = |end: &str| {
            let place = &diagnostic["range"][end];
            let number = |name: &str| place[name].as_u64().unwrap_or(0) as usize;
            (number("line"), number("character"))
        };
        let ((first, from), (last, to)) = (place("start"), place("end"));
        let Some(line) = lines.get(first) else { continue };
        let start = byte_at(line, from);
        let end = if last > first { line.len() } else { byte_at(line, to).max(start) };
        problems.push((
            first,
            (*line).to_owned(),
            Problem {
                start,
                end,
                error: severity == 1,
                message: message(diagnostic["message"].as_str().unwrap_or_default()),
            },
        ));
    }
    problems
}

/// The commands the server offers to run in a terminal: a rule's target, the project's file, the command's
/// number. (Its rules are not read there: a loop of a template has only its first.)
fn runs(lenses: &Value) -> Vec<Run> {
    let run = |lens: &Value| {
        let command = &lens["command"];
        let args = command["arguments"].as_array()?;
        if command["command"] != "cpclib.runTaskInTerminal" {
            return None;
        }
        Some(Run {
            line: lens["range"]["start"]["line"].as_u64()? as usize + 1,
            target: args.first()?.as_str()?.to_owned(),
            command: Some(args.get(2)?.as_u64()? as usize),
        })
    };
    lenses
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(run)
        .collect()
}

/// The targets among the symbols of a project (the others: its variables).
fn rules(result: &Value) -> Vec<Rule> {
    const FILE: u64 = 1;
    let rule = |symbol: &Value| {
        let line = |end: &str| Some(symbol["range"][end]["line"].as_u64()? as usize + 1);
        let (first, last) = (line("start")?, line("end")?);
        Some(Rule { target: symbol["name"].as_str()?.to_owned(), first, last: last.max(first) })
    };
    let symbols = result.as_array().map(Vec::as_slice).unwrap_or_default();
    symbols.iter().filter(|symbol| symbol["kind"].as_u64() == Some(FILE)).filter_map(rule).collect()
}

/// The candidates of an answer: a list, or one with more round it.
fn candidates(result: &Value) -> Vec<Candidate> {
    let items = result.as_array().or_else(|| result["items"].as_array());
    items
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let label = item["label"].as_str()?;
            let insert = item["textEdit"]["newText"].as_str().or_else(|| item["insertText"].as_str());
            let insert = insert.unwrap_or(label);
            let (insert, cursor) = match item["insertTextFormat"].as_u64() {
                Some(2) => snippet(insert),
                _ => (insert.to_owned(), insert.len()),
            };
            Some(Candidate {
                label: label.to_owned(),
                detail: item["detail"].as_str().unwrap_or_default().to_owned(),
                insert,
                cursor,
            })
        })
        .collect()
}

/// The text of a snippet, and where its first place to fill in is: `$1`, `${1}` or `${1:text}`
/// (its text is kept), else `$0`, else its end.
fn snippet(body: &str) -> (String, usize) {
    let mut text = String::new();
    let mut places: Vec<(u32, usize)> = Vec::new();
    // the ends of the `${1:` open
    let mut open = 0usize;
    let mut rest = body;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let digits = |text: &str| text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        match c {
            '\\' if after.starts_with(['$', '}', '\\']) => {
                text.push_str(&after[..1]);
                rest = &after[1..];
                continue;
            }
            '$' => {
                let braced = after.strip_prefix('{');
                let number = braced.unwrap_or(after);
                let length = digits(number);
                if let Ok(place) = number[..length].parse::<u32>() {
                    let end = &number[length..];
                    let end = match (braced, end.strip_prefix(':'), end.strip_prefix('}')) {
                        (None, ..) => Some(end),
                        (_, Some(end), _) => {
                            open += 1;
                            Some(end)
                        }
                        (_, _, end) => end,
                    };
                    if let Some(end) = end {
                        places.push((if place == 0 { u32::MAX } else { place }, text.len()));
                        rest = end;
                        continue;
                    }
                }
            }
            '}' if open > 0 => {
                open -= 1;
                rest = after;
                continue;
            }
            _ => {}
        }
        text.push(c);
        rest = after;
    }
    let cursor = places.into_iter().min_by_key(|(place, _)| *place).map_or(text.len(), |(_, at)| at);
    (text, cursor)
}

/// What a message says, without the drawing of the source basm puts round it.
fn message(text: &str) -> String {
    let title = text.lines().next().unwrap_or_default().trim();
    let title = title.strip_prefix("error: ").unwrap_or(title);
    let drawn = text.lines().skip(1).filter_map(|line| {
        let (_, said) = line.rsplit_once('^')?;
        Some(said.trim())
    });
    match drawn.last().filter(|said| !said.is_empty()) {
        Some(said) => format!("{title}: {said}"),
        None if text.contains("-->") => title.to_owned(),
        None => text.trim().to_owned(),
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn what_the_server_runs_is_read() {
        let lens = |line: usize, command: &str, arguments: Value| json!({ "range": { "start": { "line": line, "character": 0 } }, "command": { "title": "", "command": command, "arguments": arguments } });
        let read = runs(&json!([
            lens(0, "cpclib.showGraph", json!(["/a/bndbuild.yml"])),
            lens(
                2,
                "cpclib.runRuleInTerminal",
                json!(["a.bin", "/a/bndbuild.yml"])
            ),
            lens(
                4,
                "cpclib.runTaskInTerminal",
                json!(["a.bin", "/a/bndbuild.yml", 1])
            ),
        ]));
        assert_eq!(
            read,
            [Run {
                line: 5,
                target: "a.bin".into(),
                command: Some(1)
            }]
        );
        assert!(runs(&Value::Null).is_empty());
    }

    #[test]
    fn the_server_is_the_one_wanted() {
        let (machine, ours) = (Some(PathBuf::from("machine")), Some(PathBuf::from("ours")));
        let found = |own, machine: &Option<PathBuf>, ours: &Option<PathBuf>| {
            first(own, || machine.clone(), || ours.clone())
        };
        assert_eq!(found(false, &machine, &ours), machine);
        assert_eq!(found(false, &None, &ours), ours);
        assert_eq!(found(true, &machine, &ours), ours);
        // (to be downloaded: the machine's is not what was asked)
        assert_eq!(found(true, &machine, &None), None);
    }

    #[test]
    fn tokens_are_placed_in_their_lines() {
        let legend = [Kind::Instruction, Kind::Number];
        let text = "\tld é,5\nret";
        let lines = lines(&[0, 1, 2, 0, 0, 0, 5, 1, 1, 0, 1, 0, 3, 0, 0, 7, 0, 3, 0, 0], text, &legend);
        let tokens = [(1, 3, Kind::Instruction), (7, 8, Kind::Number)]
            .map(|(start, end, kind)| Token { start, end, kind });
        assert_eq!(lines[0].tokens, tokens, "é is two bytes, one unit");
        assert_eq!(lines[1].tokens.len(), 1);
    }

    /// The server answers nothing while it has not read the source: it is asked again, and
    /// not for ever.
    #[cfg(unix)]
    #[test]
    fn tokens_are_asked_again_until_the_source_is_read() {
        let mut server = Server::start(Path::new("true"), Language::Basic, || ()).unwrap();
        server.legend = Some(vec![Kind::Instruction]);
        server.source = Some(("untitled:a".into(), "CLS".into()));
        server.ask();
        let answer = |server: &mut Server, result: Value| {
            let id = server.asked.as_ref().expect("waiting").0;
            server.take(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        };
        answer(&mut server, Value::Null);
        answer(&mut server, json!({ "data": [0, 0, 3, 0, 0] }));
        assert_eq!(server.tokens(0, "CLS").len(), 1);
        assert!(server.asked.is_none());
        server.ask();
        for _ in 0..=UNREADY {
            answer(&mut server, Value::Null);
        }
        assert!(server.asked.is_none(), "given up");
    }

    #[test]
    fn a_message_says_what_is_wrong() {
        let drawn = "error: Syntax error\n  --> no file:6:7\n  |\n6 |     ld a,\n  |          ^ invalid LD: wrong source\n\n";
        assert_eq!(message(drawn), "Syntax error: invalid LD: wrong source");
        assert_eq!(message("&BB5A is TXT_OUTPUT"), "&BB5A is TXT_OUTPUT");
        let given = json!([
            { "message": "x", "severity": 1, "range": { "start": { "line": 1, "character": 2 }, "end": { "line": 2, "character": 0 } } },
            { "message": "hint", "severity": 4, "range": {} },
            { "message": "past the end", "range": { "start": { "line": 9, "character": 0 } } },
        ]);
        let found = problems(&given, "a\nbcde\nf");
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0, found[0].2.start, found[0].2.end), (1, 2, 4));
    }

    #[test]
    fn candidates_are_what_is_typed() {
        let read = |item: Value| candidates(&json!([item])).remove(0);
        let plain = read(json!({ "label": "ld", "detail": "Load" }));
        assert_eq!((plain.insert.as_str(), plain.cursor, plain.detail.as_str()), ("ld", 2, "Load"));
        let edit = read(json!({ "label": "x", "textEdit": { "newText": "$1", "range": {} } }));
        assert_eq!(edit.insert, "$1", "not a snippet");
        assert_eq!(candidates(&json!({ "items": [{ "label": "a" }, {}] })).len(), 1);
        assert_eq!(candidates(&Value::Null), []);
        for (body, text, cursor) in [
            ("{{ $0 }}", "{{  }}", 3),
            ("{% if $1 %}\n  $0\n{% endif %}", "{% if  %}\n  \n{% endif %}", 6),
            ("repeat ${1:count}\n\t$0\nrend", "repeat count\n\t\nrend", 7),
            ("${2:b} ${1}", "b ", 2),
            ("a \\$1 {x} $@", "a $1 {x} $@", 11),
            ("${1", "${1", 3),
        ] {
            assert_eq!(snippet(body), (text.to_owned(), cursor), "{body}");
        }
    }

    #[test]
    fn messages_are_read_one_by_one() {
        let mut two = &b"Content-Length: 2\r\n\r\n{}content-length: 7\r\nX: y\r\n\r\n{\"a\":1}"[..];
        assert_eq!(read(&mut two), Some(json!({})));
        assert_eq!(read(&mut two), Some(json!({ "a": 1 })));
        assert_eq!(read(&mut two), None);
        assert_eq!(read(&mut &b"Content-Length: 99999999999\r\n\r\n"[..]), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_has_its_address() {
        assert_eq!(
            file_uri(Path::new("/a b/é.asm")),
            "file:///a%20b/%C3%A9.asm"
        );
        assert_eq!(
            uri_file("file:///a%20b/%C3%A9.asm").as_deref(),
            Some(Path::new("/a b/é.asm"))
        );
        assert_eq!(uri_file("untitled:source.asm"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_definition_is_in_the_source_or_in_a_file() {
        let at = |uri: &str, line: usize| json!({ "uri": uri, "range": { "start": { "line": line, "character": 0 } } });
        let (own, copy) = (
            "file:///p/main.asm",
            ("file:///p/bemu-symbol.asm".to_owned(), 9),
        );
        let found = |result: &Value| {
            definition(result, own, Some(&copy)).map(|found| (found.file, found.line))
        };
        assert_eq!(found(&at(own, 4)), Some((None, 5)));
        assert_eq!(found(&at(&copy.0, 4)), Some((None, 5)));
        assert_eq!(found(&at(&copy.0, 9)), None, "the line added");
        assert_eq!(
            found(&json!([at("file:///p/lib.asm", 0)])),
            Some((Some("/p/lib.asm".into()), 1))
        );
        assert_eq!(found(&Value::Null), None);
        assert_eq!(found(&json!([])), None);
    }

    /// The server itself finds a label, a constant, a macro's file, by a place or by a name.
    #[test]
    #[ignore = "needs cpclib-lsp on the PATH"]
    fn the_server_finds_definitions() {
        let folder = std::env::temp_dir().join(format!("bemu-definitions-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("lib.asm"), "width equ 40\ndraw\n ret\n").unwrap();
        let file = folder.join("main.asm");
        let text = " org &4000\nstart\n call draw\n include \"lib.asm\"\n";
        std::fs::write(&file, text).unwrap();
        let (woken, wake) = channel();
        let mut server = Server::start(&find().expect("cpclib-lsp"), Language::Basm, move || {
            let _ = woken.send(());
        })
        .unwrap();
        let mut answer = |ask: &dyn Fn(&mut Server) -> bool| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            let mut asked = false;
            loop {
                assert!(server.update(Some(&file), text) && std::time::Instant::now() < end);
                asked = asked || ask(&mut server);
                if let Some(found) = server.definition() {
                    let name =
                        |file: PathBuf| file.file_name().unwrap().to_string_lossy().into_owned();
                    return found.map(|found| (found.file.map(name), found.line));
                }
                let _ = wake.recv_timeout(std::time::Duration::from_millis(100));
            }
        };
        let lib = |line| Some((Some("lib.asm".to_owned()), line));
        assert_eq!(answer(&|server| server.define_at(2, 8)), lib(2));
        assert_eq!(answer(&|server| server.define_at(3, 12)), lib(1));
        assert_eq!(
            answer(&|server| server.define_at(2, 2)),
            None,
            "an instruction"
        );
        assert_eq!(answer(&|server| server.define("draw")), lib(2));
        assert_eq!(answer(&|server| server.define("width")), lib(1));
        assert_eq!(answer(&|server| server.define("start")), Some((None, 2)));
        assert_eq!(answer(&|server| server.define("nowhere")), None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The server itself: `cpclib-lsp` on the `PATH`.
    #[test]
    #[ignore = "needs cpclib-lsp on the PATH"]
    fn the_server_reads_a_source() {
        let (woken, wake) = channel();
        let mut server = Server::start(&find().expect("cpclib-lsp"), Language::Basm, move || {
            let _ = woken.send(());
        })
        .unwrap();
        let until = |server: &mut Server, text: &str, done: &dyn Fn(&Server) -> bool| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !(server.update(None, text) && done(server)) {
                assert!(std::time::Instant::now() < end, "{text}");
                let _ = wake.recv_timeout(std::time::Duration::from_millis(100));
            }
        };
        until(&mut server, "\tld a,5\n", &|server| {
            let kinds: Vec<Kind> = server
                .tokens(0, "\tld a,5")
                .iter()
                .map(|t| t.kind)
                .collect();
            kinds
                == [
                    Kind::Instruction,
                    Kind::Register,
                    Kind::Operator,
                    Kind::Number,
                ]
        });
        until(&mut server, "\tld a,5\n\tld a,\n", &|server| {
            server.problems(1, "\tld a,").any(|problem| problem.error)
        });
        until(&mut server, "\tld a,5\n", &|server| server.problems.is_empty());
    }

    /// The rules a template makes are known by their names once made, at the lines that make them.
    #[test]
    #[ignore = "needs cpclib-lsp on the PATH"]
    fn the_rules_of_a_template_are_found() {
        let folder = std::env::temp_dir().join(format!("bemu-rules-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("more.yml"), "- tgt: more.bin\n  cmd: basm more.asm -o more.bin\n").unwrap();
        let file = folder.join("bndbuild.yml");
        let text = "{% set name = \"demo\" %}\n# the disc\n- tgt: {{name}}.dsk\n  dep: part1.bin part2.bin\n\n{% for n in [1, 2] %}\n- tgt: part{{n}}.bin\n  cmd: basm part{{n}}.asm -o part{{n}}.bin\n{% endfor %}\n\n{% include \"more.yml\" %}\n\n- tgt: clean\n  cmd: rm *.bin\n";
        let mut server = Server::start(&find().expect("cpclib-lsp"), Language::Bndbuild, || {}).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let rules = loop {
            assert!(server.update(Some(&file), text) && std::time::Instant::now() < end);
            match server.rules(text) {
                Some(rules) => break rules.to_vec(),
                None => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        };
        let runs = loop {
            assert!(server.update(Some(&file), text) && std::time::Instant::now() < end);
            match server.runs(text) {
                runs if runs.iter().any(|run| run.command.is_some()) => break runs,
                _ => std::thread::sleep(std::time::Duration::from_millis(20)),
            }
        };
        let _ = std::fs::remove_dir_all(&folder);
        let runs: Vec<_> = runs
            .iter()
            .map(|run| (run.line, run.target.as_str(), run.command))
            .collect();
        for run in [
            (3, "demo.dsk", None),
            (7, "part1.bin", None),
            (7, "part2.bin", None),
            (8, "part1.bin", Some(0)),
            (14, "clean", Some(0)),
        ] {
            assert!(runs.contains(&run), "{run:?}: {runs:?}");
        }
        assert!(runs.iter().all(|(line, ..)| *line > 1), "{runs:?}");
        let rules: Vec<_> = rules.iter().map(|rule| (rule.target.as_str(), rule.first, rule.last)).collect();
        assert_eq!(
            rules,
            [("demo.dsk", 3, 4), ("part1.bin", 7, 8), ("part2.bin", 7, 8), ("more.bin", 11, 11), ("clean", 13, 14)]
        );
    }
}
