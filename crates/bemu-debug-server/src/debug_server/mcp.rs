//! The debug server as a Model Context Protocol server, for an assistant (Claude Code...) to
//! drive the debugger. Two transports of the protocol: the standard input and output of the
//! program the assistant starts (`--mcp`, [`serve`]: a message a line), and `POST /mcp` on the
//! debug server's port ("Streamable HTTP", every answer a plain JSON one: no stream is opened,
//! and a `GET` is refused). Both hand the message to the emulation thread as a request to `/mcp`.
//!
//! It is a thin layer: the tools are the monitor (VICE's commands, which do nearly everything)
//! and the routes of the HTTP API, called as a request of the API would be and their answers
//! given as text, or as a picture for a screenshot. Nothing is done here that the API does not
//! do.
//!
//! A JSON-RPC message comes as the body: a request is answered (200), a notification or a
//! response is taken (202, nothing said). The call of the monitor's tool that makes the machine
//! step is answered once it has stopped, as `POST /api/monitor` is.

use super::*;

/// The revisions of the protocol answered, the one proposed first: a client that asks for
/// another is told this one.
pub(super) const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// What `initialize` says of the server, for the assistant to know where to start.
const INSTRUCTIONS: &str = "bemu is an Amstrad CPC emulator with a debugger. `monitor` runs the commands of its \
machine-language monitor (VICE's): registers, memory, disassembly, steps, checkpoints, labels, an assembler, files; \
`help` lists them. `screenshot` shows the CPC's screen and `type_text` types on its keyboard. `api` calls any route \
of the HTTP debug API, which `api_doc` lists and describes. A machine left to run (`goto`) tells what it met at the \
head of the next `monitor` answer.";

/// How long the emulation is given to answer a message of the standard input (a step waits for
/// the machine to stop, two seconds at most).
#[cfg(not(target_arch = "wasm32"))]
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

/// The protocol on a pair of streams: each line of `input` is a message, given to the emulation
/// thread through `requests`; its answer, if it has one, is a line of `output`. Returns when
/// `input` ends, `output` is closed or the emulation is gone.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn serve(requests: &Sender<(ApiRequest, Sender<ApiResponse>)>, input: impl std::io::BufRead, mut output: impl std::io::Write) {
    for line in input.split(b'\n') {
        // (the end of the stream, not a line that is no text: that one is answered as wrong)
        let Ok(line) = line else {
            return;
        };
        let line = String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned();
        if line.trim().is_empty() {
            continue;
        }
        let (reply, answer) = mpsc::channel();
        let request = ApiRequest { method: "POST".to_owned(), path: "/mcp".to_owned(), query: Vec::new(), body: line.clone().into_bytes() };
        if requests.send((request, reply)).is_err() {
            return;
        }
        let body = match answer.recv_timeout(ANSWER_TIMEOUT) {
            Ok(response) => response.body,
            // (a request is owed an answer, whatever happened to the machine)
            Err(_) => match serde_json::from_str::<Value>(&line).ok().and_then(|message| message.get("id").cloned()) {
                Some(id) => refusal(id, (-32603, "the emulation did not answer".to_owned())).to_string().into_bytes(),
                None => Vec::new(),
            },
        };
        // (a notification has no answer; an answer is one line: JSON written without a new line)
        if !body.is_empty() && output.write_all(&body).and_then(|()| output.write_all(b"\n")).and_then(|()| output.flush()).is_err() {
            return;
        }
    }
}

const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const RESOURCE_NOT_FOUND: i64 = -32002;

/// A JSON-RPC error: its code, what is wrong.
type Refused = (i64, String);

/// The tools: name, what it is for, the schema of its arguments, whether it only reads.
fn tools() -> Value {
    let tool = |name: &str, title: &str, description: &str, properties: Value, required: &[&str], reads: bool| {
        json!({
            "name": name,
            "title": title,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false },
            "annotations": { "title": title, "readOnlyHint": reads, "openWorldHint": false },
        })
    };
    json!([
        tool(
            "monitor",
            "Monitor commands",
            "Run lines of the machine-language monitor (the commands of VICE's, on the Z80 and the CPC) and get what \
             they print. Main commands: `registers` (`r pc = 4000, a = 1` sets), `mem c000 c0ff`, `disass 4000`, \
             `step [n]`, `next [n]`, `return`, `until <address>`, `goto [address]` (runs: the answer comes at once), \
             `break <address> [if <condition>]`, `watch store|load <address>`, `trace`, `delete <n>`, `> <address> \
             <bytes>`, `fill`, `hunt`, `a <address> <instructions>` (assembles), `load \"file\" 0 <address>`, \
             `attach \"file\"` and `autostart \"file\"` (a disc, a snapshot, a cartridge, a tape), `add_label`, \
             `show_labels`, `comment <address> <text>`, `backtrace`, `io crtc|ga|psg|fdc|asic`, `bank`, `cpuhistory`, `stopwatch`, `keybuf \
             <text>`, `reset`. `help` lists them all and `help <command>` describes one. Numbers are hexadecimal \
             (`+10` decimal, `%1010` binary); an address is also a label or a register (`.pc`, `.hl`). The lines \
             run in order until one runs the machine. A step is answered once made. After `goto`, call again with \
             no line to learn what the run met (the traces, the checkpoint that stopped it); the answer ends with \
             the prompt, and says when the machine still runs.",
            json!({ "lines": { "type": "string", "description": "The commands, one a line. Empty: only what the machine met since the last answer." } }),
            &[],
            false,
        ),
        tool(
            "screenshot",
            "Screenshot",
            "The CPC's screen as a PNG picture, in the shape a monitor gives it: the visible part (768x544), or the \
             whole raster with the borders and the blanking (1024x700). Each line of the CPC is two rows of the \
             picture; the positions told with it are in the CPC's own pixels and lines.",
            json!({
                "whole": { "type": "boolean", "description": "The whole raster instead of the visible picture (default false)." },
                "live": { "type": "boolean", "description": "The frame being drawn, up to the beam, instead of the last complete one (default: while the machine is paused)." },
            }),
            &[],
            true,
        ),
        tool(
            "state",
            "Machine state",
            "The state of the machine as JSON: the Z80's registers, the Gate Array, the CRTC, the sound chip, and \
             the emulator (paused or not, the model).",
            json!({}),
            &[],
            true,
        ),
        tool(
            "type_text",
            "Type on the CPC",
            "Type a text on the CPC's keyboard, a key at a time (it takes the machine some frames: the machine must \
             run). `\\r` or a new line is RETURN.",
            json!({ "text": { "type": "string", "description": "The characters to type." } }),
            &["text"],
            false,
        ),
        tool(
            "api",
            "Debug API request",
            "Call a route of the HTTP debug API (`api_doc` lists them): pause and resume (`POST /api/config` \
             `{\"paused\":true}`), RAM, breakpoints with counters, the beam and raster breakpoints, the BASIC program \
             and its debugger, the past of the machine (rewind, step back), the chips' states, a recording of the \
             sound or of a video (`/api/record`), keys and joystick switches held down \
             (`/api/keys`), the disc of a drive read back (`/api/disc`), and any command of the menus (`/api/command`: \
             the machine's model, its CRTC, the drives, the speed). The answer is the route's: JSON or text as it is, a picture as a \
             picture.",
            json!({
                "method": { "type": "string", "enum": ["GET", "POST", "DELETE"], "description": "Default GET." },
                "path": { "type": "string", "description": "The route, as /api/crtc." },
                "query": { "type": "object", "description": "The query's parameters, by name.", "additionalProperties": { "type": ["string", "number", "boolean"] } },
                "body": { "description": "The body: a text, or a JSON value sent as JSON.", "type": ["string", "object", "array"] },
            }),
            &["path"],
            false,
        ),
        tool(
            "api_doc",
            "Debug API documentation",
            "The routes of the HTTP debug API with what each is for, or one route in detail: its parameters, its \
             body, its answer, an example.",
            json!({ "endpoint": { "type": "string", "description": "A route (as /api/ram) to describe; none: the list." } }),
            &[],
            true,
        ),
    ])
}

/// The resources: what an assistant may read once instead of asking a tool.
const RESOURCES: &[(&str, &str, &str, &str)] = &[
    ("bemu://api/openapi.json", "openapi", "The HTTP debug API, described as OpenAPI", "application/json"),
    ("bemu://monitor/help", "monitor-help", "The commands of the monitor", "text/plain"),
];

/// A tool's answer: a text.
fn said(text: impl Into<String>, wrong: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }], "isError": wrong })
}

/// What the monitor answered, as its tool gives it: what was printed, what was wrong, then the
/// prompt (where the machine is) or that the machine runs.
pub(super) fn monitor_said(answer: &MonitorAnswer) -> Value {
    let mut text = answer.output.clone();
    if let Some(error) = &answer.error {
        text.push_str(&format!("error: {error}\n"));
    }
    text.push_str(&answer.prompt);
    if answer.running {
        text.push_str("(the machine runs: call again with no line for what it meets)");
    }
    said(text, answer.error.is_some())
}

/// The answer to the request `id`.
pub(super) fn answered(id: &Value, result: Value) -> ApiResponse {
    ApiResponse::json(200, json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn refusal(id: Value, (code, message): Refused) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Base64, as the pictures of the protocol are written.
fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().fold(0u32, |word, byte| word << 8 | u32::from(*byte)) << (8 * (3 - chunk.len()));
        for digit in 0..4 {
            match digit <= chunk.len() {
                true => text.push(DIGITS[(word >> (18 - 6 * digit) & 63) as usize] as char),
                false => text.push('='),
            }
        }
    }
    text
}

/// An answer of the API as a tool's: its JSON or its text as it is, a picture as one (with the
/// headers that place the beam in it), anything else by its size alone.
fn api_said(response: ApiResponse) -> Value {
    let wrong = response.status >= 400;
    let kind = response.content_type.split(';').next().unwrap_or_default().trim();
    if kind.starts_with("image/") {
        let about: Vec<String> = response.headers.iter().map(|(name, value)| format!("{name}: {value}")).collect();
        let mut content = vec![json!({ "type": "image", "data": base64(&response.body), "mimeType": kind })];
        if !about.is_empty() {
            content.push(json!({ "type": "text", "text": about.join("\n") }));
        }
        return json!({ "content": content, "isError": wrong });
    }
    if kind == "application/json" || kind.starts_with("text/") {
        return said(String::from_utf8_lossy(&response.body), wrong);
    }
    said(format!("{} bytes of {kind} (not shown: the HTTP API gives them)", response.body.len()), wrong)
}

/// The types `value` names (`"$ref": "#/components/schemas/Name"`), added to `named`.
fn types_named(value: &Value, named: &mut Vec<String>) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                match (name.as_str(), value.as_str().and_then(|to| to.strip_prefix("#/components/schemas/"))) {
                    ("$ref", Some(named_type)) if !named.iter().any(|known| known == named_type) => named.push(named_type.to_owned()),
                    _ => types_named(value, named),
                }
            }
        }
        Value::Array(values) => values.iter().for_each(|value| types_named(value, named)),
        _ => {}
    }
}

/// A route as `GET /api/doc?endpoint=` describes it, with only the types it names, and those
/// they name: a tenth of the answer, for a reader that pays for every word.
fn with_its_types(mut described: Value) -> Value {
    let all = described["components"]["schemas"].take();
    let mut named = Vec::new();
    types_named(&described, &mut named);
    let mut kept = serde_json::Map::new();
    let mut next = 0;
    while let Some(name) = named.get(next).cloned() {
        next += 1;
        if let Some(schema) = all.get(&name) {
            types_named(schema, &mut named);
            kept.insert(name, schema.clone());
        }
    }
    described["components"]["schemas"] = Value::Object(kept);
    described
}

/// A value of a query: a text as it is, a number or a switch as the API writes them.
fn query_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(on) => u8::from(*on).to_string(),
        other => other.to_string(),
    }
}

impl DebugServer {
    /// `POST /mcp`: a JSON-RPC message of the Model Context Protocol (see the module).
    pub(super) fn mcp_request(
        &mut self,
        request: &ApiRequest,
        motherboard: &mut Motherboard,
        monitor: Option<&dyn AnyMonitor>,
    ) -> ApiResponse {
        self.mcp_stepping = None;
        if request.method != "POST" {
            // (no stream of the server's own messages: it has none to send)
            let mut response = ApiResponse::json(405, json!({ "error": "method not allowed", "allow": ["POST"] }));
            response.headers.push(("Allow".to_owned(), "POST".to_owned()));
            return response;
        }
        let taken = ApiResponse { status: 202, content_type: "application/json", body: Vec::new(), headers: Vec::new() };
        match serde_json::from_slice::<Value>(&request.body) {
            Err(error) => ApiResponse::json(400, refusal(Value::Null, (-32700, format!("not JSON: {error}")))),
            // (the batches of the protocol's earlier revisions)
            Ok(Value::Array(batch)) if !batch.is_empty() => {
                let answers: Vec<Value> = batch.iter().filter_map(|message| self.mcp_message(message, motherboard, monitor)).collect();
                self.mcp_stepping = None;
                if answers.is_empty() { taken } else { ApiResponse::json(200, Value::Array(answers)) }
            }
            Ok(message) => match self.mcp_message(&message, motherboard, monitor) {
                Some(answer) => ApiResponse::json(200, answer),
                None => taken,
            },
        }
    }

    /// The answer to a message, if it is a request.
    fn mcp_message(&mut self, message: &Value, motherboard: &mut Motherboard, monitor: Option<&dyn AnyMonitor>) -> Option<Value> {
        let id = message.get("id").filter(|id| !id.is_null()).cloned();
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            // a response (to nothing that was asked) is taken; anything else is no message
            let response = message.get("result").or_else(|| message.get("error")).is_some();
            return (!response).then(|| refusal(id.unwrap_or(Value::Null), (-32600, "not a JSON-RPC message".to_owned())));
        };
        // (a notification: `notifications/initialized`, a cancellation... nothing is answered)
        let id = id?;
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => Ok(self.mcp_initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => {
                self.set_tool_call(true);
                let answer = self.mcp_call(&id, &params, motherboard, monitor);
                self.set_tool_call(false);
                answer
            }
            "resources/list" => Ok(json!({
                "resources": RESOURCES
                    .iter()
                    .map(|(uri, name, description, kind)| json!({ "uri": uri, "name": name, "description": description, "mimeType": kind }))
                    .collect::<Vec<_>>()
            })),
            "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
            "resources/read" => self.mcp_read(&params, motherboard),
            _ => Err((METHOD_NOT_FOUND, format!("{method}: no such method"))),
        };
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(refused) => refusal(id, refused),
        })
    }

    fn mcp_initialize(&self, params: &Value) -> Value {
        // the client's revision if it is one answered, else the one proposed
        let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
        let version = VERSIONS.iter().find(|version| **version == asked).unwrap_or(&VERSIONS[0]);
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": {}, "resources": {} },
            "serverInfo": { "name": "bemu", "title": "bemu, the Amstrad CPC emulator", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        })
    }

    /// `tools/call`: the tool's answer (what it could not do is one, marked wrong).
    fn mcp_call(&mut self, id: &Value, params: &Value, motherboard: &mut Motherboard, monitor: Option<&dyn AnyMonitor>) -> Result<Value, Refused> {
        let name = params.get("name").and_then(Value::as_str).ok_or((INVALID_PARAMS, "name: the tool to call".to_owned()))?;
        let none = json!({});
        let given = params.get("arguments").filter(|given| !given.is_null()).unwrap_or(&none);
        let text = |name: &str| given.get(name).and_then(Value::as_str);
        let switch = |name: &str| given.get(name).and_then(Value::as_bool);
        let mut ask = |method: &str, path: &str, query: Vec<(String, String)>, body: Vec<u8>| {
            let request = ApiRequest { method: method.to_owned(), path: path.to_owned(), query, body };
            api_said(self.handle_with(&request, motherboard, monitor))
        };
        Ok(match name {
            "monitor" => {
                // (a list of lines is taken too: a line that is silently not run would read as done)
                let lines = match given.get("lines") {
                    None | Some(Value::Null) => String::new(),
                    Some(Value::String(lines)) => lines.clone(),
                    Some(Value::Array(lines)) if lines.iter().all(Value::is_string) => {
                        lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")
                    }
                    Some(_) => return Err((INVALID_PARAMS, "lines: a text, one command a line".to_owned())),
                };
                let answer = self.monitor_asked(&lines, motherboard);
                // (a call is whole: the instructions of an `a` it left open end with it)
                self.monitor_end_assembling();
                // a step is answered once made (see `poll_with`)
                if self.monitor_resumed() && answer.error.is_none() {
                    self.mcp_stepping = Some((id.clone(), answer.output.clone()));
                }
                monitor_said(&answer)
            }
            "screenshot" => {
                // (each line twice: the picture is to be looked at, not measured)
                let (crop, live) = (!switch("whole").unwrap_or(false), switch("live").unwrap_or(self.paused));
                api_said(self.screenshot_of(crop, live, true, true, monitor).unwrap_or_else(ApiError::response))
            }
            "state" => ask("GET", "/api/state", Vec::new(), Vec::new()),
            "type_text" => {
                let typed = text("text").ok_or((INVALID_PARAMS, "text: the characters to type".to_owned()))?;
                ask("POST", "/api/keytype", Vec::new(), json!({ "text": typed.replace('\n', "\r") }).to_string().into_bytes())
            }
            "api_doc" => match text("endpoint") {
                None => ask("GET", "/api/doc", Vec::new(), Vec::new()),
                // (with the types it names alone: the route's own answer has them all)
                Some(endpoint) => match api_doc::endpoint(endpoint) {
                    Some(described) => said(with_its_types(described).to_string(), false),
                    None => said(format!("no endpoint \"{endpoint}\" (without one, the list)"), true),
                },
            },
            "api" => {
                let path = text("path").ok_or((INVALID_PARAMS, "path: the route, as /api/crtc".to_owned()))?;
                if matches!(path, "/mcp" | "/api/events" | "/api/quit") {
                    return Ok(said(format!("{path}: not through this tool"), true));
                }
                let query = given.get("query").and_then(Value::as_object);
                let query = query.into_iter().flatten().map(|(name, value)| (name.clone(), query_value(value))).collect();
                let body = match given.get("body") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(Value::String(body)) => body.clone().into_bytes(),
                    Some(body) => body.to_string().into_bytes(),
                };
                ask(&text("method").unwrap_or("GET").to_ascii_uppercase(), path, query, body)
            }
            _ => return Err((INVALID_PARAMS, format!("{name}: no such tool"))),
        })
    }

    /// `resources/read`.
    fn mcp_read(&mut self, params: &Value, _motherboard: &mut Motherboard) -> Result<Value, Refused> {
        let uri = params.get("uri").and_then(Value::as_str).ok_or((INVALID_PARAMS, "uri: the resource to read".to_owned()))?;
        let (_, _, _, kind) = RESOURCES.iter().find(|(known, ..)| *known == uri).ok_or((RESOURCE_NOT_FOUND, format!("{uri}: no such resource")))?;
        let text = match uri {
            "bemu://api/openapi.json" => api_doc::openapi().to_string(),
            // (not a line given to the monitor: it may be taking instructions, or recording)
            _ => self.monitor_help_text(),
        };
        Ok(json!({ "contents": [{ "uri": uri, "mimeType": kind, "text": text }] }))
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use bemu_core::motherboard::MotherboardBuilder;

    fn machine() -> (DebugServer, Motherboard) {
        let motherboard = MotherboardBuilder::default().disable_lower_rom().disable_upper_rom().build();
        let mut server = DebugServer::with_requests(mpsc::channel().1);
        server.pause();
        (server, motherboard)
    }

    /// A message sent, and the body of the answer.
    fn sent(server: &mut DebugServer, motherboard: &mut Motherboard, message: Value) -> (u16, Value) {
        let request = ApiRequest { method: "POST".into(), path: "/mcp".into(), query: Vec::new(), body: message.to_string().into_bytes() };
        let response = server.handle(&request, motherboard);
        (response.status, serde_json::from_slice(&response.body).unwrap_or(Value::Null))
    }

    /// A tool called: its answer's first text, and whether it is marked wrong.
    fn called(server: &mut DebugServer, motherboard: &mut Motherboard, name: &str, arguments: Value) -> (String, bool) {
        let message = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": arguments } });
        let (status, answer) = sent(server, motherboard, message);
        assert_eq!((status, &answer["id"]), (200, &json!(7)), "{answer}");
        let result = &answer["result"];
        let text = result["content"].as_array().unwrap().iter().find_map(|item| item["text"].as_str()).unwrap_or_default();
        (text.to_owned(), result["isError"].as_bool().unwrap())
    }

    #[test]
    fn base64_pads_what_is_not_three_bytes() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(&[0xfb, 0xff, 0xfe, 0x00]), "+//+AA==");
    }

    #[test]
    fn the_session_opens_and_lists_its_tools() {
        let (mut server, mut mb) = machine();
        let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } } });
        let (status, answer) = sent(&mut server, &mut mb, hello);
        assert_eq!((status, &answer["jsonrpc"], &answer["id"]), (200, &json!("2.0"), &json!(1)));
        let result = &answer["result"];
        assert_eq!((&result["protocolVersion"], &result["serverInfo"]["name"]), (&json!("2025-03-26"), &json!("bemu")));
        assert!(result["capabilities"]["tools"].is_object() && result["capabilities"]["resources"].is_object());
        // a revision that is not answered: the one proposed
        let (_, answer) = sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": "a", "method": "initialize", "params": { "protocolVersion": "2099-01-01" } }));
        assert_eq!((&answer["result"]["protocolVersion"], &answer["id"]), (&json!(VERSIONS[0]), &json!("a")));
        // a notification is taken, nothing said; so is a response
        assert_eq!(sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })), (202, Value::Null));
        assert_eq!(sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": 4, "result": {} })), (202, Value::Null));
        assert_eq!(sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).1["result"], json!({}));

        let (_, answer) = sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }));
        let tools = answer["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|tool| tool["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["monitor", "screenshot", "state", "type_text", "api", "api_doc"]);
        for tool in tools {
            assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
            assert!(tool["description"].as_str().is_some_and(|text| text.len() > 40), "{tool}");
        }
    }

    #[test]
    fn what_is_not_understood_is_refused_as_json_rpc_does() {
        let (mut server, mut mb) = machine();
        let (status, answer) = sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": 1, "method": "prompts/get" }));
        assert_eq!((status, &answer["error"]["code"], &answer["id"]), (200, &json!(METHOD_NOT_FOUND), &json!(1)));
        let (_, answer) = sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "nosuch" } }));
        assert_eq!(answer["error"]["code"], INVALID_PARAMS);
        let (_, answer) = sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": { "uri": "bemu://nothing" } }));
        assert_eq!(answer["error"]["code"], RESOURCE_NOT_FOUND);
        assert_eq!(sent(&mut server, &mut mb, json!({ "id": 1 })).1["error"]["code"], -32600);
        // what is not JSON, and another method than POST
        let mut request = ApiRequest { method: "POST".into(), path: "/mcp".into(), query: Vec::new(), body: b"{".to_vec() };
        let response = server.handle(&request, &mut mb);
        assert_eq!((response.status, serde_json::from_slice::<Value>(&response.body).unwrap()["error"]["code"].clone()), (400, json!(-32700)));
        request.method = "GET".into();
        let response = server.handle(&request, &mut mb);
        assert_eq!((response.status, &response.headers[..]), (405, &[("Allow".to_owned(), "POST".to_owned())][..]));
        // a batch: the requests answered in order, the notifications not
        let batch = json!([
            { "jsonrpc": "2.0", "id": 1, "method": "ping" },
            { "jsonrpc": "2.0", "method": "notifications/initialized" },
            { "jsonrpc": "2.0", "id": 2, "method": "ping" },
        ]);
        let (_, answer) = sent(&mut server, &mut mb, batch);
        assert_eq!(answer.as_array().unwrap().iter().map(|answer| answer["id"].clone()).collect::<Vec<_>>(), [json!(1), json!(2)]);
    }

    #[test]
    fn the_tools_are_the_monitor_and_the_api() {
        let (mut server, mut mb) = machine();
        let (text, wrong) = called(&mut server, &mut mb, "monitor", json!({ "lines": "> 4000 3e 07 00\nr pc = 4000\nm 4000 4001" }));
        assert!(!wrong && text.starts_with("0x4000  3e 07 ") && text.ends_with("(PC=0x4000) "), "{text}");
        let (text, wrong) = called(&mut server, &mut mb, "monitor", json!({ "lines": ["> 4002 c9", "m 4002 4002"] }));
        assert!(text.contains("0x4002  c9") && !wrong, "{text}");
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "monitor", "arguments": { "lines": 3 } } });
        assert_eq!(sent(&mut server, &mut mb, message).1["error"]["code"], json!(-32602));
        let (text, wrong) = called(&mut server, &mut mb, "monitor", json!({ "lines": "nosuch" }));
        assert!(wrong && text.starts_with("error: nosuch: no such command"), "{text}");
        // the machine's state, and a route by its path: the API's answers as they are
        let (text, wrong) = called(&mut server, &mut mb, "state", json!({}));
        let state: Value = serde_json::from_str(&text).unwrap();
        assert!(!wrong && state["z80"].is_object() && state["emu"]["cpc_model"] == "6128", "{text}");
        let (text, wrong) = called(&mut server, &mut mb, "api", json!({ "path": "/api/ram", "query": { "addr": "4000", "len": 2 } }));
        assert!(!wrong, "{text}");
        let (text, wrong) = called(&mut server, &mut mb, "api", json!({ "method": "post", "path": "/api/z80", "body": { "A": 18 } }));
        assert!(!wrong, "{text}");
        assert_eq!(mb.a(), 18);
        let (text, wrong) = called(&mut server, &mut mb, "api", json!({ "path": "/api/nothing" }));
        assert!(wrong && text.contains("not found"), "{text}");
        assert!(called(&mut server, &mut mb, "api", json!({ "path": "/mcp" })).1);
        // the documentation: the list, a route
        let (text, _) = called(&mut server, &mut mb, "api_doc", json!({}));
        assert!(text.contains("/api/screenshot"), "{text}");
        let (text, wrong) = called(&mut server, &mut mb, "api_doc", json!({ "endpoint": "/api/ram" }));
        assert!(!wrong && text.contains("addr"), "{text}");
        // (the types the route names, not all those of the API)
        let described: Value = serde_json::from_str(&text).unwrap();
        let types = described["components"]["schemas"].as_object().unwrap();
        assert!(types.contains_key("WriteRam") && !types.contains_key("Crtc") && text.len() < 12_000, "{} {:?}", text.len(), types.keys().collect::<Vec<_>>());
        assert!(called(&mut server, &mut mb, "api_doc", json!({ "endpoint": "/api/nothing" })).1);
        // typing: the keys wait for the machine to run
        let (_, wrong) = called(&mut server, &mut mb, "type_text", json!({ "text": "run\n" }));
        assert!(!wrong);
        assert_eq!(server.typing.len(), 4);
        let (_, answer) = sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "type_text" } }));
        assert_eq!(answer["error"]["code"], INVALID_PARAMS);
        // no monitor is given here: the picture is said to be missing, not made up
        let (text, wrong) = called(&mut server, &mut mb, "screenshot", json!({}));
        assert!(wrong && text.contains("no frame"), "{text}");
    }

    #[test]
    fn the_screenshot_has_the_shape_of_the_screen() {
        let (mut server, mut mb) = machine();
        let mut frame = image::RgbImage::new(768, 272);
        frame.put_pixel(5, 3, image::Rgb([1, 2, 3]));
        server.last_frame = Some(frame);
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "screenshot" } });
        let (_, answer) = sent(&mut server, &mut mb, message);
        let content = &answer["result"]["content"];
        assert_eq!((&content[0]["type"], &content[0]["mimeType"], &answer["result"]["isError"]), (&json!("image"), &json!("image/png"), &json!(false)));
        // (base64 read back with the digits it was written with)
        let digits = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut bytes = Vec::new();
        for quad in content[0]["data"].as_str().unwrap().as_bytes().chunks(4) {
            let word = quad.iter().fold(0u32, |word, digit| word << 6 | digits.find(*digit as char).unwrap_or(0) as u32);
            let kept = 3 - quad.iter().filter(|digit| **digit == b'=').count();
            bytes.extend_from_slice(&word.to_be_bytes()[1..1 + kept]);
        }
        let picture = image::load_from_memory(&bytes).unwrap().to_rgb8();
        // each line of the raster twice; the route itself keeps a row a line
        assert_eq!(picture.dimensions(), (768, 544));
        assert_eq!((picture.get_pixel(5, 6).0, picture.get_pixel(5, 7).0, picture.get_pixel(5, 8).0), ([1, 2, 3], [1, 2, 3], [0, 0, 0]));
        assert!(content[1]["text"].as_str().unwrap().contains("X-Crop-H: 272"), "{content}");
        let request = ApiRequest { method: "GET".into(), path: "/api/screenshot".into(), query: Vec::new(), body: Vec::new() };
        let route = image::load_from_memory(&server.handle(&request, &mut mb).body).unwrap().to_rgb8();
        assert_eq!(route.dimensions(), (768, 272));
    }

    #[test]
    fn a_picture_is_given_as_one() {
        let png = ApiResponse { status: 200, content_type: "image/png", body: vec![1, 2, 3], headers: vec![("X-Beam".to_owned(), "1,2".to_owned())] };
        assert_eq!(
            api_said(png),
            json!({ "content": [{ "type": "image", "data": "AQID", "mimeType": "image/png" }, { "type": "text", "text": "X-Beam: 1,2" }], "isError": false })
        );
        let file = ApiResponse { status: 200, content_type: "application/octet-stream", body: vec![0; 10], headers: Vec::new() };
        assert_eq!(api_said(file)["content"][0]["text"], "10 bytes of application/octet-stream (not shown: the HTTP API gives them)");
    }

    #[test]
    fn the_resources_are_read() {
        let (mut server, mut mb) = machine();
        let (_, answer) = sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/list" }));
        let listed: Vec<&str> = answer["result"]["resources"].as_array().unwrap().iter().map(|resource| resource["uri"].as_str().unwrap()).collect();
        assert_eq!(listed, ["bemu://api/openapi.json", "bemu://monitor/help"]);
        for uri in listed {
            let (_, answer) = sent(&mut server, &mut mb, json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": { "uri": uri } }));
            let content = &answer["result"]["contents"][0];
            assert!(content["uri"] == uri && content["text"].as_str().is_some_and(|text| text.len() > 500), "{answer}");
        }
    }

    #[test]
    fn the_streams_carry_a_message_a_line() {
        let (requests, received) = mpsc::channel();
        let mut server = DebugServer::with_requests(received);
        let mut mb = MotherboardBuilder::default().disable_lower_rom().disable_upper_rom().build();
        server.pause();
        let input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"monitor","arguments":{"lines":"> 4000 1\nm 4000 4000"}}}"#,
            "\nnot json\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#,
        );
        let pump = std::thread::spawn(move || {
            let mut output = Vec::new();
            serve(&requests, input.as_bytes(), &mut output);
            String::from_utf8(output).unwrap()
        });
        while !pump.is_finished() {
            server.poll_with(&mut mb, None);
            std::thread::sleep(Duration::from_millis(1));
        }
        let output = pump.join().unwrap();
        let answers: Vec<Value> = output.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        // one line an answer, in order; the notification and the empty line have none
        assert_eq!(answers.len(), 4, "{output}");
        assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!((&answers[1]["id"], answers[1]["result"]["content"][0]["text"].as_str().map(|text| text.starts_with("0x4000  01"))), (&json!(2), Some(true)));
        assert_eq!((&answers[2]["id"], &answers[2]["error"]["code"]), (&Value::Null, &json!(-32700)));
        assert_eq!(answers[3], json!({ "jsonrpc": "2.0", "id": 3, "result": {} }));
        assert_eq!(mb.read_byte(0x4000), 1);
    }

    #[test]
    fn a_step_is_answered_once_made() {
        let (requests, received) = mpsc::channel();
        let mut server = DebugServer::with_requests(received);
        let mut mb = MotherboardBuilder::default().disable_lower_rom().disable_upper_rom().build();
        server.pause();
        let call = |lines: &str| {
            let message = json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": "monitor", "arguments": { "lines": lines } } });
            let (reply, answer) = mpsc::channel();
            let request = ApiRequest { method: "POST".into(), path: "/mcp".into(), query: Vec::new(), body: message.to_string().into_bytes() };
            requests.send((request, reply)).unwrap();
            answer
        };
        let text = |answer: &mpsc::Receiver<ApiResponse>| {
            let response = answer.try_recv().ok()?;
            let answer: Value = serde_json::from_slice(&response.body).unwrap();
            assert_eq!(answer["id"], 9);
            Some(answer["result"]["content"][0]["text"].as_str().unwrap().to_owned())
        };
        // what does not run the machine is answered at once
        let answer = call("> 4000 3e 07 00\nr pc = 4000");
        server.poll_with(&mut mb, None);
        assert_eq!(text(&answer).as_deref(), Some("(PC=0x4000) "));
        // a step: nothing until it is made, then where the machine is
        let answer = call("z");
        server.poll_with(&mut mb, None);
        assert_eq!(text(&answer), None);
        mb.execute_next_opcode_no_video();
        server.after_instruction(&mut mb);
        server.poll_with(&mut mb, None);
        let told = text(&answer).unwrap();
        assert!(told.starts_with("0x4002  00 ") && told.ends_with("\n(PC=0x4002) "), "{told}");
        // a run is answered at once, as one
        let answer = call("g");
        server.poll_with(&mut mb, None);
        assert!(text(&answer).unwrap().ends_with("(the machine runs: call again with no line for what it meets)"));
    }
}
