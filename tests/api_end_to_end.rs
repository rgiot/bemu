//! The debug API end to end: the program itself started without a window (`bemu --mcp`), and
//! talked to as a client does, over HTTP and over its standard streams. What the tests of the
//! API inside the program (`src/integration_tests/api_regression.rs`) cannot see is seen here:
//! the listener, who may call it, the stream of events, the host that records and follows the
//! speed, the way the program ends.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// How long the program is given to do one thing (a debug build on a busy machine is slow).
const PATIENCE: Duration = Duration::from_secs(90);

/// The program running: stopped when the test ends, however it ends.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Running {
    /// The program has ended by itself: how.
    fn ended(&mut self) -> std::process::ExitStatus {
        let since = Instant::now();
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(since.elapsed() < PATIENCE, "the program does not end");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn bemu(arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bemu"));
    command.args(arguments).stderr(Stdio::null());
    command
}

/// A request to the program's server: the status and the whole answer (its head too). `None`:
/// nobody listens.
fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Option<(u16, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(20))).ok()?;
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    stream.write_all(format!("{request}\r\n{body}").as_bytes()).ok()?;
    // (a stream of events never ends: what came in the time given is the answer)
    let mut answer = Vec::new();
    let mut part = [0u8; 4096];
    while let Ok(read) = stream.read(&mut part) {
        if read == 0 {
            break;
        }
        answer.extend_from_slice(&part[..read]);
        if answer.len() > 4 << 20 || path == "/api/events" {
            break;
        }
    }
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let status = answer.split_whitespace().nth(1)?.parse().ok()?;
    Some((status, answer))
}

/// The JSON of an answer of [`http`].
fn body(answer: &str) -> Value {
    let body = answer.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    serde_json::from_str(body).unwrap_or_else(|e| panic!("not JSON ({e}): {answer}"))
}

#[test]
fn api_end_to_end_over_http() {
    // a port that is free now
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let folder = std::env::temp_dir().join(format!("bemu_api_end_to_end_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let mut program = Running(bemu(&["--mcp", "--port", &port.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap());
    let get = |path: &str| http(port, "GET", path, &[], "");
    let post = |path: &str, body: &str| http(port, "POST", path, &[("Content-Type", "application/json")], body).expect("an answer");

    let since = Instant::now();
    while get("/api/ping").is_none_or(|(status, _)| status != 200) {
        assert!(program.0.try_wait().unwrap().is_none(), "the program ended before it listened");
        assert!(since.elapsed() < PATIENCE, "the program does not listen");
        std::thread::sleep(Duration::from_millis(100));
    }
    // the documentation is the API's own
    let (status, doc) = get("/api/doc?format=openapi").unwrap();
    assert!(status == 200 && doc.contains("/api/record") && doc.contains("/api/command"), "{status}");

    // who may call: this computer's programs, not a page of another site; and the protocol's rules
    let initialize = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }).to_string();
    let (status, answer) = post("/mcp", &initialize);
    assert_eq!((status, &body(&answer)["result"]["serverInfo"]["name"]), (200, &json!("bemu")));
    let foreign = [("Content-Type", "application/json"), ("Origin", "http://example.com")];
    assert_eq!(http(port, "POST", "/mcp", &foreign, &initialize).unwrap().0, 403);
    assert_eq!(http(port, "POST", "/api/config", &foreign, r#"{"paused":true}"#).unwrap().0, 403);
    let other_revision = [("Content-Type", "application/json"), ("MCP-Protocol-Version", "1999-01-01")];
    assert_eq!(http(port, "POST", "/mcp", &other_revision, &initialize).unwrap().0, 400);
    assert_eq!(get("/mcp").unwrap().0, 405);

    // the events are a stream
    let (status, events) = get("/api/events").unwrap();
    assert!(status == 200 && events.to_lowercase().contains("text/event-stream"), "{events}");

    // the host without a window: it records at the API's word, and follows the speed
    let wav = folder.join("sound.wav");
    let (status, answer) = post("/api/record", &json!({ "kind": "wav", "on": true, "path": wav }).to_string());
    assert_eq!((status, &body(&answer)["recording"][0]["pending"]), (200, &json!(true)), "{answer}");
    let (status, answer) = post("/api/command", r#"{"id":"speed-max"}"#);
    assert_eq!((status, &body(&answer)["results"][0]["handed"]), (200, &json!(true)), "{answer}");
    let recorded = |what: &str| {
        let since = Instant::now();
        loop {
            let state = body(&get("/api/record").unwrap().1);
            if state.to_string().contains(what) {
                return state;
            }
            assert!(since.elapsed() < PATIENCE, "{what} never came: {state}");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    assert_eq!(recorded(r#""pending":false"#)["recording"][0]["kind"], json!("wav"));
    assert_eq!(post("/api/record", r#"{"kind":"wav","on":false}"#).0, 200);
    let state = recorded("sound saved");
    assert_eq!(state["recording"], json!([]), "{state}");
    let sound = std::fs::read(&wav).unwrap();
    assert!(sound.starts_with(b"RIFF") && sound.len() > 44, "{} bytes", sound.len());

    // a machine set in one request, read back in the next
    let (status, answer) = post("/api/machine", r#"{"model":"cpc464","crtc":"1","reset":"hard"}"#);
    assert_eq!((status, &body(&answer)["model"]), (200, &json!("cpc464")), "{answer}");
    assert_eq!(body(&get("/api/state").unwrap().1)["emu"]["cpc_model"], json!("464"));

    // asked to leave, the program ends well
    assert_eq!(post("/api/quit", "").0, 200);
    assert!(program.ended().success());
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn api_end_to_end_over_the_standard_streams() {
    let mut program = Running(bemu(&["--mcp"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
    let mut input = program.0.stdin.take().unwrap();
    let output = program.0.stdout.take().unwrap();
    // (read on a thread: a program that says nothing must not hang the test)
    let (lines, read) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let mut ask = |message: Value| {
        writeln!(input, "{message}").unwrap();
        input.flush().unwrap();
        let line = read.recv_timeout(PATIENCE).expect("an answer on the standard output");
        // the standard output carries the protocol's messages and nothing else
        let answer: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("not a message ({e}): {line}"));
        assert_eq!((&answer["jsonrpc"], &answer["id"]), (&json!("2.0"), &message["id"]), "{line}");
        answer
    };
    let call = |id: u32, name: &str, arguments: Value| json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } });

    let answer = ask(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }));
    assert_eq!(answer["result"]["protocolVersion"], json!("2025-06-18"));
    let tools = ask(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let names: Vec<_> = tools["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap().to_owned()).collect();
    assert_eq!(names, ["monitor", "screenshot", "state", "type_text", "api", "api_doc"]);
    // a step is answered once made
    let answer = ask(call(3, "monitor", json!({ "lines": "z\nr" })));
    let text = answer["result"]["content"][0]["text"].as_str().unwrap();
    assert!(answer["result"]["isError"] == json!(false) && text.starts_with(".C:") && text.contains("AF:"), "{answer}");
    let picture = ask(call(4, "screenshot", json!({})));
    assert_eq!((&picture["result"]["content"][0]["type"], &picture["result"]["content"][0]["mimeType"]), (&json!("image"), &json!("image/png")));
    let state = ask(call(5, "api", json!({ "method": "GET", "path": "/api/machine" })));
    assert!(state["result"]["content"][0]["text"].as_str().unwrap().contains("cpc6128"), "{state}");

    // the input closed, the program ends well
    drop(ask);
    drop(input);
    assert!(program.ended().success());
}
