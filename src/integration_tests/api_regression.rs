//! The regression tests of the debug API: quick (no HTTP, no window), on machines that are always
//! the same, so that what a client of the API sees cannot change without being seen.
//!
//! - `api_surface_is_the_one_kept`: the API's description (OpenAPI: every route, parameter and
//!   field) is `tests/fixtures/api/openapi.json`. A route, a field or a type that changes shows
//!   there, in the diff of the pull request.
//! - `api_answers_are_the_ones_kept`: the requests of `tests/fixtures/api/scenario.http` are
//!   played, and every answer (status, headers, body) is `tests/fixtures/api/transcript.txt`.
//! - `api_scenario_calls_every_route`: a route with no request in the scenario fails the tests,
//!   so a new route comes with its own.
//! - `api_refuses_hostile_requests_without_breaking`: each documented example with its fields
//!   taken out, mistyped or out of range, and bodies that are not what is expected: never a
//!   panic, never a 500, a refusal that tells why, and a server that still answers.
//!
//! `cargo test api_` runs them, with the end to end test of the program (`tests/api_end_to_end.rs`).
//! When a change of the API is meant, `BEMU_BLESS=1 cargo test api_` writes the kept files again:
//! their diff is then what the change does to the clients, to read and to commit.

use std::path::PathBuf;

use serde_json::Value;

use crate::debug_server::{ApiRequest, ApiResponse, DebugServer, RecordKind, BASIC_BOOT_T_STATES};
use crate::motherboard::{Motherboard, MotherboardBuilder};

/// Values that are not the same from a run to the next, or from a release to the next (`bytes`:
/// the size of the past kept, which follows the format of the saved state).
const VARYING: &[&str] = &["fps", "version", "bytes"];

/// T-states the machine may run after a request to do what was asked (a step, a run to a
/// breakpoint), unless it pauses or ends a frame before: always as many, so the machine is always
/// the same.
const SETTLE: usize = 2 * crate::frame::FRAME_T_STATES;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/api")).join(name)
}

/// `now` is the content of the kept file `name`, or the file is written again (`BEMU_BLESS`).
fn assert_kept(name: &str, now: &str) {
    let path = fixture(name);
    if std::env::var_os("BEMU_BLESS").is_some() {
        std::fs::write(&path, now).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        return;
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    if kept == now {
        return;
    }
    // where they first part, and the whole of the new one beside for a real diff
    let (kept_lines, now_lines): (Vec<_>, Vec<_>) = (kept.lines().collect(), now.lines().collect());
    let same_start = kept_lines.iter().zip(&now_lines).take_while(|(a, b)| a == b).count();
    let excerpt = |lines: &[&str]| {
        let around = same_start.saturating_sub(3)..(same_start + 4).min(lines.len());
        around.map(|at| format!("  {} {}", if at == same_start { '>' } else { ' ' }, lines[at])).collect::<Vec<_>>().join("\n")
    };
    let differing = match kept_lines.len() == now_lines.len() {
        true => format!("{} lines differ", kept_lines.iter().zip(&now_lines).filter(|(a, b)| a != b).count()),
        false => format!("{} lines kept, {} now", kept_lines.len(), now_lines.len()),
    };
    let new = std::env::temp_dir().join(format!("bemu-api-{name}"));
    let _ = std::fs::write(&new, now);
    // (in a transcript: the request whose answer it is)
    let request = now_lines[..(same_start + 1).min(now_lines.len())].iter().rev().find_map(|line| line.strip_prefix(">>> "));
    panic!(
        "the API is not as {} keeps it ({differing}), first at line {}{}:\n  kept:\n{}\n  now:\n{}\n\
         The whole of it now: {} (git diff --no-index the two).\n\
         If the change is meant, BEMU_BLESS=1 cargo test api_ keeps it: commit the file, its diff is what the clients see change.",
        path.display(),
        same_start + 1,
        request.map(|request| format!(", in the answer to `{request}`")).unwrap_or_default(),
        excerpt(&kept_lines),
        excerpt(&now_lines),
        new.display(),
    );
}

/// `value` with what varies taken out, at any depth.
fn steady(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                if VARYING.contains(&key.as_str()) {
                    *value = Value::String("<varies>".to_owned());
                } else {
                    steady(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(steady),
        // (the answers of the MCP: JSON in a text)
        Value::String(text) => {
            if let Some((before, after)) = text.split_once("\"fps\":") {
                let rest = after.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
                *text = format!("{before}\"fps\":0.0{rest}");
            }
        }
        _ => {}
    }
}

/// An answer as the transcript keeps it: its status, its headers, its body (JSON laid out, a
/// picture by its size, bytes by their number).
fn told(response: &ApiResponse) -> String {
    let mut text = format!("{} {}\n", response.status, response.content_type);
    for (name, value) in &response.headers {
        text.push_str(&format!("{name}: {value}\n"));
    }
    match response.content_type {
        "application/json" => match serde_json::from_slice::<Value>(&response.body) {
            Ok(mut body) => {
                steady(&mut body);
                text.push_str(&serde_json::to_string_pretty(&body).unwrap());
            }
            Err(e) => text.push_str(&format!("not JSON ({e}): {}", String::from_utf8_lossy(&response.body))),
        },
        "image/png" => match image::load_from_memory(&response.body) {
            Ok(picture) => {
                let (width, height) = picture.to_rgb8().dimensions();
                text.push_str(&format!("a picture of {width}x{height}"));
            }
            Err(e) => text.push_str(&format!("not a picture: {e}")),
        },
        kind if kind.starts_with("text/") => text.push_str(String::from_utf8_lossy(&response.body).trim_end()),
        _ => text.push_str(&format!("{} bytes", response.body.len())),
    }
    text.push('\n');
    text
}

/// The machines of the scenario and their debugger: with every command, form and host a
/// frontend gives it, the host doing nothing of what is handed to it.
struct Stage {
    server: DebugServer,
    motherboard: Motherboard,
    monitor: crate::monitor::ExactMonitor,
}

impl Stage {
    fn new(motherboard: Motherboard) -> Self {
        let mut server = crate::commands::debugger();
        server.host_records(&RecordKind::ALL);
        server.host_takes_commands(|id| id.starts_with("speed-"));
        Self { server, motherboard, monitor: Default::default() }
    }

    /// No ROM, the RAM as it is at power on, paused on its first instruction.
    fn bare() -> Self {
        let mut stage = Self::new(MotherboardBuilder::default().disable_lower_rom().disable_upper_rom().build());
        stage.server.pause();
        stage.settle(1);
        stage
    }

    /// A 6128 at BASIC's prompt, its last frame drawn, paused.
    fn booted() -> Self {
        let mut stage = Self::new(MotherboardBuilder::default().build());
        while stage.motherboard.t_state_counter().value() < BASIC_BOOT_T_STATES {
            stage.settle(1);
        }
        stage.server.pause();
        stage.settle(1);
        stage
    }

    fn ask(&mut self, method: &str, path: &str, query: &str, body: &[u8]) -> ApiResponse {
        let query = query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                (name.to_owned(), value.to_owned())
            })
            .collect();
        let request = ApiRequest { method: method.to_owned(), path: path.to_owned(), query, body: body.to_vec() };
        let response = self.server.handle_with(&request, &mut self.motherboard, Some(&self.monitor));
        // what the host was handed is not done here
        self.server.take_host_commands();
        self.server.set_recording(&[]);
        response
    }

    /// [`Self::ask`], then [`Self::settle`]; `Err`: the server panicked, and why.
    fn asked(&mut self, method: &str, path: &str, query: &str, body: &[u8]) -> Result<ApiResponse, String> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let response = self.ask(method, path, query, body);
            self.settle(1);
            response
        }))
        .map_err(|panic| panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|why| (*why).to_owned())).unwrap_or_default())
    }

    /// The machine does what the request asked, as a frontend's loop has it do: a turn of the
    /// debugger (a step back is made there), then the machine run until it pauses or ends a
    /// frame, for [`SETTLE`] T-states at most; `turns` times.
    fn settle(&mut self, turns: usize) {
        for _ in 0..turns {
            crate::frame::turn(&mut self.server, &mut self.motherboard, &mut self.monitor);
            if self.server.paused() {
                break;
            }
            if let Some(frame) = crate::frame::run_frame(&mut self.motherboard, &mut self.monitor, Some(&mut self.server), None, SETTLE) {
                self.server.set_frame(&frame);
            }
        }
        crate::frame::turn(&mut self.server, &mut self.motherboard, &mut self.monitor);
    }
}

/// A request of the scenario: `METHOD /path?query body`.
fn request_of(line: &str) -> (&str, &str, &str, Vec<u8>) {
    let (method, rest) = line.split_once(' ').unwrap_or((line, ""));
    let (target, body) = rest.split_once(' ').unwrap_or((rest, ""));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let body = match body.strip_prefix("@file:") {
        // a file of tests/fixtures
        Some(file) => std::fs::read(fixture("..").join(file)).unwrap_or_else(|e| panic!("{file}: {e}")),
        // JSON as it is; a text of several lines, as the monitor's and BASIC's are, with \n
        None if body.starts_with('{') => body.as_bytes().to_vec(),
        None => body.replace("\\n", "\n").into_bytes(),
    };
    (method, path, query, body)
}

/// The scenario played: its transcript, and the routes it called.
fn played(scenario: &str) -> (String, Vec<(String, String)>) {
    let mut stage = Stage::bare();
    let mut transcript = String::new();
    let mut called = Vec::new();
    for line in scenario.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if line.starts_with('#') {
            transcript.push_str(&format!("\n{line}\n"));
        } else if line == "@bare" {
            stage = Stage::bare();
        } else if line == "@booted" {
            stage = Stage::booted();
        } else if let Some(turns) = line.strip_prefix("@turns ") {
            stage.settle(turns.parse().expect("@turns N"));
        } else {
            let (method, path, query, body) = request_of(line);
            assert!(matches!(method, "GET" | "POST" | "DELETE") && path.starts_with('/'), "the scenario's line is no request: {line}");
            let response = stage.asked(method, path, query, &body).unwrap_or_else(|why| panic!("the server panicked at `{line}` of the scenario: {why}"));
            transcript.push_str(&format!("\n>>> {line}\n{}", told(&response)));
            called.push((method.to_owned(), path.to_owned()));
        }
    }
    (transcript, called)
}

fn scenario() -> String {
    std::fs::read_to_string(fixture("scenario.http")).expect("tests/fixtures/api/scenario.http")
}

#[test]
fn api_surface_is_the_one_kept() {
    let mut stage = Stage::bare();
    let response = stage.ask("GET", "/api/doc", "format=openapi", b"");
    assert_eq!(response.status, 200);
    let mut api: Value = serde_json::from_slice(&response.body).unwrap();
    steady(&mut api);
    assert_kept("openapi.json", &format!("{}\n", serde_json::to_string_pretty(&api).unwrap()));
}

#[test]
fn api_answers_are_the_ones_kept() {
    let (transcript, _) = played(&scenario());
    assert_kept("transcript.txt", &transcript);
    // (played twice, it is the same: nothing of the transcript depends on the run)
    assert_eq!(played(&scenario()).0, transcript, "the scenario does not play the same twice");
}

#[test]
fn api_scenario_calls_every_route() {
    // (a stream: its test is the end to end one)
    const NOT_PLAYED: &[(&str, &str)] = &[("GET", "/api/events")];
    let (_, called) = played(&scenario());
    let mut stage = Stage::bare();
    let index: Value = serde_json::from_slice(&stage.ask("GET", "/api/doc", "", b"").body).unwrap();
    let mut missing = Vec::new();
    for endpoint in index["endpoints"].as_array().unwrap() {
        let path = endpoint["path"].as_str().unwrap();
        for method in endpoint["methods"].as_array().unwrap().iter().filter_map(Value::as_str) {
            let is_called = called.iter().any(|(m, p)| m == method && p == path);
            if !is_called && !NOT_PLAYED.contains(&(method, path)) {
                missing.push(format!("{method} {path}"));
            }
        }
    }
    assert!(missing.is_empty(), "routes with no request in tests/fixtures/api/scenario.http: {missing:?}");
}

/// What a field's value is replaced by.
fn wrong_values() -> Vec<Value> {
    use serde_json::json;
    vec![
        Value::Null,
        json!(true),
        json!(-1),
        json!(1.5),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(""),
        json!("zzz-no-such"),
        json!("0xfffffffff"),
        json!("\u{0}\u{1f}\u{e9}\u{1f600}"),
        json!([]),
        json!([1, "a", null]),
        json!({}),
        json!({ "a": { "b": [] } }),
    ]
}

#[test]
fn api_refuses_hostile_requests_without_breaking() {
    let mut requests: Vec<(&str, &str, String, Vec<u8>)> = Vec::new();
    for (method, path, query, body) in DebugServer::api_examples() {
        // (it ends the scenario: the server would refuse nothing after it)
        if path == "/api/quit" {
            continue;
        }
        // bodies that are not what any route expects
        for whole in [&b""[..], b"null", b"[]", b"{", b"{}", b"\"zzz\"", b"12", b"\xff\xfe\x00", b"{\"a\":{\"a\":{\"a\":{}}}}"] {
            requests.push((method, path, query.to_owned(), whole.to_vec()));
        }
        // each field of the example taken out, then given every wrong value, and a field too many
        if let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(body) {
            for name in fields.keys() {
                let mut without = fields.clone();
                without.remove(name);
                requests.push((method, path, query.to_owned(), Value::Object(without).to_string().into_bytes()));
                for wrong in wrong_values() {
                    let mut with = fields.clone();
                    with.insert(name.clone(), wrong);
                    requests.push((method, path, query.to_owned(), Value::Object(with).to_string().into_bytes()));
                }
            }
            let mut more = fields.clone();
            more.insert("zzz_no_such".to_owned(), Value::Bool(true));
            requests.push((method, path, query.to_owned(), Value::Object(more).to_string().into_bytes()));
        }
        // each parameter of the query the same way
        let pairs: Vec<(&str, &str)> = query.split('&').filter(|pair| !pair.is_empty()).map(|pair| pair.split_once('=').unwrap_or((pair, ""))).collect();
        for (at, _) in pairs.iter().enumerate() {
            for wrong in ["", "zzz", "-1", "1.5", "99999999999999999999", "0xfffffffff", "%00", "a,b,,c", "B99:zzzz"] {
                let query: Vec<String> = pairs.iter().enumerate().map(|(i, (name, value))| format!("{name}={}", if i == at { wrong } else { value })).collect();
                requests.push((method, path, query.join("&"), body.as_bytes().to_vec()));
            }
        }
        requests.push((method, path, format!("{query}&zzz_no_such=1"), body.as_bytes().to_vec()));
    }
    assert!(requests.len() > 500, "{}", requests.len());

    // (a server that panics at everything is told by its first requests)
    const PANICS_TOLD: usize = 8;
    let mut wrong = Vec::new();
    for booted in [false, true] {
        let mut stage = if booted { Stage::booted() } else { Stage::bare() };
        let mut panics = 0;
        for (method, path, query, body) in &requests {
            let shown = || format!("{method} {path}?{query} {}", String::from_utf8_lossy(body));
            let asked = stage.asked(method, path, query, body);
            // (paused again whatever was asked: the machine left running would run two frames
            // at each of the requests that follow)
            stage.server.pause();
            match asked {
                Err(why) => {
                    wrong.push(format!("a panic ({why}): {}", shown()));
                    panics += 1;
                    if panics == PANICS_TOLD {
                        wrong.push(format!("(and the requests after it not tried, {})", if booted { "at BASIC's prompt" } else { "with no ROM" }));
                        break;
                    }
                    // (the server may be half way through something: a new one)
                    stage = if booted { Stage::booted() } else { Stage::bare() };
                }
                Ok(response) => {
                    let refusal_tells_why = || serde_json::from_slice::<Value>(&response.body).is_ok_and(|body| body["error"].as_str().is_some_and(|why| !why.is_empty()));
                    match response.status {
                        200 | 202 => {}
                        400 | 404 | 405 | 409 | 503 if refusal_tells_why() => {}
                        status => wrong.push(format!("{status} {}: {}", String::from_utf8_lossy(&response.body), shown())),
                    }
                }
            }
        }
        // after all of it the server still answers
        assert_eq!(stage.ask("GET", "/api/ping", "", b"").status, 200);
        assert_eq!(stage.ask("GET", "/api/state", "", b"").status, 200);
    }
    wrong.dedup();
    assert!(wrong.is_empty(), "{} hostile requests were not refused as they should:\n{}", wrong.len(), wrong.join("\n"));
}
