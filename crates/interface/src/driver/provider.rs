//! `provider scripted`: a model provider of the case's own, so a case can connect a Fiote and
//! hear it answer without a network or an account.
//!
//! A case whose head says `provider scripted` gets, before its program starts and for as long as
//! its process lives, a small HTTP server on 127.0.0.1 at a port the system picks. It speaks the
//! OpenAI-compatible API the model library calls for a custom endpoint: `GET …/models` and
//! `POST …/chat/completions`, streamed (server-sent events) or not. Its address, ending in `/v1/`,
//! is what `{provider}` stands for in the case's `type` steps.
//! `{ollama}` is the same server's base address for Ollama's native
//! `/api/tags` model list and newline-delimited `/api/chat` replies.
//! At `{ollama}install/` the first list is empty. Connecting again finds the model.
//!
//! **Models.** It lists two, with an identifier and a human name each ([`MODELS`]).
//!
//! The reserved identifier "rejected-id" returns a model error on inference.
//! At `{provider}repair/` the first advertised model refuses requests. At
//! `{provider}empty/` the catalog disappears on the next check.
//!
//! **Replies.** What it answers depends on the last user message of the request, ignoring case:
//! - "Which endpoint" reports the path and model the server actually received, so a case can
//!   switch accounts that offer the same model and check where the next turn went;
//! - "Check a long stream" sends a chunk every 45 seconds for 135 seconds, so the last
//!   event arrives after the two-minute inactivity limit;
//! - "Reach the reply limit" ends an incomplete answer with finish_reason "length";
//! - "Build a project card" and "Save the project card" exercise the desktop tool through
//!   the real provider protocol. Neither reply succeeds without the expected tool receipts;
//! - containing "fail once": an HTTP 500 the first time that text is asked, an ordinary reply
//!   after (the failed reply, then Ask again);
//! - else containing "fail": an HTTP 500, every time;
//! - containing "bring in NAME": "@NAME, over to you.", and " Take it slow." when the message
//!   also contains "slow" (one Fiote mentions another, whose reply is then slow);
//! - containing "slow": the ordinary reply and a long tail, streamed over about 8 seconds (working,
//!   Stop and the faces can be watched);
//! - otherwise: "MODEL answers “FIRST WORDS”." in a few chunks, MODEL the human name of the model
//!   the request asked for (so a case sees which model a request used) and FIRST WORDS the
//!   message's first five words without "@" (so the reply mentions nobody). Another Fiote's
//!   message arrives as "NAME wrote:\n…", so its first words start with "NAME wrote:".
//!
//! Each reply reports its token use. Nothing is read from or written to disk, and no credential is
//! asked for: an `Authorization` header is accepted and ignored.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::case::{Case, Step};

/// The models the provider lists: (identifier, human name).
pub const MODELS: [(&str, &str); 2] = [
    ("brisk-1", "Scripted Brisk"),
    ("careful-2", "Scripted Careful"),
];

/// What `{provider}` in a `type` step stands for.
pub const PLACEHOLDER: &str = "{provider}";

/// How long a slow reply takes to stream.
const SLOW: Duration = Duration::from_secs(8);

/// The most bytes a request's head or body may have.
const MAX_HEAD: usize = 64 * 1024;
const MAX_BODY: usize = 16 * 1024 * 1024;

/// The running provider; dropping it stops taking new connections.
pub struct Scripted {
    url: String,
    address: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl Scripted {
    /// Starts the provider on 127.0.0.1 at a free port.
    pub fn start() -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("the scripted provider cannot listen: {e}"))?;
        let address = listener
            .local_addr()
            .map_err(|e| format!("the scripted provider has no address: {e}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let failed_once: Arc<Mutex<HashSet<String>>> = Arc::default();
        let stopping = stop.clone();
        thread::Builder::new()
            .name("scripted-provider".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let failed_once = failed_once.clone();
                    let _ = thread::Builder::new()
                        .name("scripted-reply".into())
                        .spawn(move || {
                            let _ = serve(stream, &failed_once);
                        });
                }
            })
            .map_err(|e| format!("the scripted provider cannot start: {e}"))?;
        Ok(Self {
            url: format!("http://{address}/v1/"),
            address,
            stop,
        })
    }

    /// The endpoint a person would type: `http://127.0.0.1:PORT/v1/`.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Put the two endpoint formats into the case's typed addresses.
    pub fn fill(&self, case: &mut Case) {
        let local = format!("http://{}/", self.address);
        for line in &mut case.steps {
            if let Step::Type(text) = &mut line.step {
                *text = text
                    .replace(PLACEHOLDER, self.url())
                    .replace("{ollama}", &local);
            }
        }
    }
}

impl Drop for Scripted {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wakes the listener so it sees the stop.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(200));
    }
}

/// One request read: its method, path and body.
struct Request {
    method: String,
    path: String,
    body: Vec<u8>,
    replaced_key: bool,
}

fn read_request(stream: &mut TcpStream) -> Result<Request, String> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    let end = loop {
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if buffer.len() > MAX_HEAD {
            return Err("request head too large".into());
        }
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("closed before a request".into());
        }
        buffer.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buffer[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split_whitespace();
    let method = first.next().unwrap_or_default().to_string();
    let path = first.next().unwrap_or_default().to_string();
    let (mut length, mut chunked) = (0usize, false);
    let mut replaced_key = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        if name == "content-length" {
            length = value.parse().map_err(|_| "bad content-length")?;
        } else if name == "authorization" {
            // Keep only whether this is the expected synthetic value.
            replaced_key = value == "Bearer replaced-in-fixture";
        } else if name == "transfer-encoding" && value.eq_ignore_ascii_case("chunked") {
            chunked = true;
        }
    }
    let mut body = buffer[end..].to_vec();
    if chunked {
        // Until the last chunk ("0\r\n\r\n"), then decoded.
        while !body.windows(5).any(|w| w == b"0\r\n\r\n") {
            if body.len() > MAX_BODY {
                return Err("request body too large".into());
            }
            let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body = unchunk(&body);
    } else {
        if length > MAX_BODY {
            return Err("request body too large".into());
        }
        while body.len() < length {
            let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(length);
    }
    Ok(Request {
        method,
        path,
        body,
        replaced_key,
    })
}

/// A chunked body's bytes.
fn unchunk(mut raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(at) = raw.windows(2).position(|w| w == b"\r\n") {
        let size = std::str::from_utf8(&raw[..at])
            .ok()
            .and_then(|s| usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16).ok())
            .unwrap_or(0);
        raw = &raw[at + 2..];
        if size == 0 || raw.len() < size {
            break;
        }
        out.extend_from_slice(&raw[..size]);
        raw = raw.get(size + 2..).unwrap_or_default();
    }
    out
}

fn respond(stream: &mut TcpStream, status: &str, body: &Value) -> std::io::Result<()> {
    let body = body.to_string();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

fn serve(mut stream: TcpStream, failed_once: &Mutex<HashSet<String>>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_nodelay(true)?;
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(reason) => {
            return respond(&mut stream, "400 Bad Request", &error(&reason));
        }
    };
    let path = request.path.split('?').next().unwrap_or_default();
    match (request.method.as_str(), path) {
        ("GET", "/install/api/tags")
            if failed_once
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(path.to_owned()) =>
        {
            respond(&mut stream, "200 OK", &json!({"models":[]}))
        }
        ("GET", "/api/tags" | "/install/api/tags") => respond(
            &mut stream,
            "200 OK",
            &json!({"models":[{"name":"workshop:local"}]}),
        ),
        ("POST", "/api/chat" | "/install/api/chat") => ollama(&mut stream, &request.body),
        ("POST", "/v1/keyed/chat/completions") if !request.replaced_key => respond(
            &mut stream,
            "401 Unauthorized",
            &error("The test message did not use the replacement key."),
        ),
        ("GET", "/v1/empty/models")
            if !failed_once
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(path.to_owned()) =>
        {
            respond(&mut stream, "200 OK", &json!({"object":"list","data":[]}))
        }
        ("GET", p) if p.ends_with("/models") => respond(&mut stream, "200 OK", &models()),
        ("POST", p) if p.ends_with("/chat/completions") => {
            let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
                return respond(
                    &mut stream,
                    "400 Bad Request",
                    &error("the request is not JSON"),
                );
            };
            chat(&mut stream, path, &body, failed_once)
        }
        _ => respond(
            &mut stream,
            "404 Not Found",
            &error("unknown scripted provider route"),
        ),
    }
}

fn error(message: &str) -> Value {
    json!({ "error": { "message": message, "type": "scripted_error" } })
}

fn models() -> Value {
    json!({
        "object": "list",
        "data": MODELS.iter().map(|(id, name)| json!({
            "id": id,
            "object": "model",
            "created": 0,
            "owned_by": "lince-driver",
            "name": name,
            "display_name": name,
        })).collect::<Vec<_>>(),
    })
}

/// The human name of a model identifier, else the identifier.
fn model_name(id: &str) -> &str {
    MODELS
        .iter()
        .find(|(m, _)| *m == id)
        .map_or(id, |(_, name)| *name)
}

/// The text of the last user message of a chat request: a string, or its text parts.
fn last_user_text(body: &Value) -> String {
    let Some(message) = body["messages"]
        .as_array()
        .and_then(|all| all.iter().rev().find(|m| m["role"] == "user"))
    else {
        return String::new();
    };
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// What the provider does for one request.
#[derive(Debug, PartialEq)]
enum Answer {
    Fail,
    /// The reply's chunks and the pause after each.
    Reply(Vec<String>, Duration),
    /// One ordinary OpenAI-compatible tool call.
    Workspace(&'static str, Value),
}

/// The shopping list hides a note while keeping it editable. The packing
/// list reproduces a model appending "copy" to the saved name and retrying
/// after a rejected add. The next turn can recover.
fn editable_list(body: &Value, said: &str) -> Answer {
    let repeat_list = !said.contains("only the changed words");
    let Some(messages) = body["messages"].as_array() else {
        return Answer::Fail;
    };
    let Some(last) = messages.last() else {
        return Answer::Fail;
    };
    if last["role"] == "user" {
        let id = if said.contains("shopping list") && said.contains("plums") {
            // The prior turn can end in a save. A plain rename should
            // still start with just the workspace and receipt tools.
            if body["tools"].as_array().is_none_or(|tools| {
                !tools
                    .iter()
                    .any(|t| t["function"]["name"] == "lince_workspace")
                    || tools
                        .iter()
                        .any(|t| t["function"]["name"] == "lince_read_record")
            }) {
                return Answer::Fail;
            }
            "read_groceries"
        } else if said.contains("shopping list") {
            "read_shopping"
        } else if said.contains("save the packing list") {
            "read_changes"
        } else if said.contains("saved packing list") {
            "read_again"
        } else {
            "read_canvas"
        };
        return Answer::Workspace(id, json!({"op":"inspect"}));
    }
    let response: Value =
        serde_json::from_str(last["content"].as_str().unwrap_or("")).unwrap_or_default();
    let result = &response["result"];
    let revision = &result["revision"];
    let call = last["tool_call_id"].as_str().unwrap_or_default();
    if response["ok"] == false {
        let error = response["error"].as_str().unwrap_or_default();
        let Some(assistant) = messages.iter().rev().nth(1) else {
            return Answer::Fail;
        };
        let previous = &assistant["tool_calls"][0]["function"]["arguments"];
        let Ok(request) = serde_json::from_str::<Value>(previous.as_str().unwrap_or("")) else {
            return Answer::Fail;
        };
        return match call {
            "wrong_name" if error.contains(r#""Road trip""#) => {
                Answer::Workspace("repeat_name", request)
            }
            "resend_list" if error.contains("edited_since_write") => {
                let retry = &response["if_only_wording_was_requested"];
                if retry
                    != &json!({"op":"edit","revision":request["revision"],"pieces":[
                        {"id":"second","text":"Plums"},{"id":"second_button","text":"Hide fruit"}
                    ]})
                {
                    return Answer::Fail;
                }
                if !repeat_list {
                    return Answer::Workspace("update_fruit", retry.clone());
                }
                // Replay the local model's next call. It repeated both
                // requested changes, its original note and an unchanged
                // button, despite the correction on the canvas.
                let mut again = request;
                again["pieces"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"id":"first_button","text":"Toggle item 1"}));
                Answer::Workspace("update_fruit", again)
            }
            _ => Answer::Fail,
        };
    }
    if response["ok"] != true || !revision.is_string() {
        return Answer::Fail;
    }
    let pieces = result["pieces"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    match call {
        "read_shopping" if pieces.is_empty() => Answer::Workspace(
            "make_shopping",
            json!({"op":"edit","revision":revision,"pieces":[
                {"kind":"note","id":"first","text":"Milk","button":"Toggle item 1"},
                {"kind":"note","id":"second","text":"Apples","button":"Toggle item 2"}
            ]}),
        ),
        "make_shopping" if result["on_canvas"] == "2 editable notes · 2 toggle buttons" => {
            if said.contains("save it as pantry") {
                let mut save = result["if_save_requested"]["fields"].clone();
                save["name"] = "Pantry".into();
                return Answer::Workspace("save_shopping", save);
            }
            Answer::Reply(vec!["Your shopping list is ready.".into()], Duration::ZERO)
        }
        "save_shopping" if result["name"] == "Pantry" && result["count"] == 4 => {
            Answer::Reply(vec!["Your shopping list is ready.".into()], Duration::ZERO)
        }
        // A model inspected again but still sent the original contents of
        // both notes. The next edit must succeed at this same revision.
        "read_groceries"
            if pieces.iter().any(|p| {
                p["id"] == "first" && p["text"] == "Oat milk" && p["edited_since_write"] == true
            }) =>
        {
            Answer::Workspace(
                "resend_list",
                json!({"op":"edit","revision":revision,"pieces":[
                    {"id":"second","text":"Plums"},{"id":"second_button","text":"Hide fruit"},
                    {"id":"first","text":"Milk"}
                ]}),
            )
        }
        // A verified revision ends locally. A model asked to describe its
        // previous draft could repeat words the person has since changed.
        "update_fruit" => Answer::Fail,
        "read_canvas" if pieces.is_empty() => Answer::Workspace(
            "make_list",
            json!({"op":"edit","revision":revision,"pieces":[
                {"kind":"text","id":"title","text":"Road trip"},
                {"kind":"note","id":"first","text":"Passports"},
                {"kind":"note","id":"second","text":"Chargers"}
            ]}),
        ),
        "make_list" if result["on_canvas"] == "2 editable notes · 1 fixed label" => {
            Answer::Reply(vec!["Both packing notes are ready.".into()], Duration::ZERO)
        }
        "read_changes"
            if pieces.len() == 3
                && pieces
                    .iter()
                    .any(|p| p["id"] == "second" && p["text"] == "Chargers and adapters") =>
        {
            let mut save = result["if_save_requested"]["fields"].clone();
            if save != json!({"op":"save","group":pieces[0]["group"],"revision":revision}) {
                return Answer::Fail;
            }
            save["name"] = json!("Road trip");
            Answer::Workspace("save_list", save)
        }
        "save_list" if result["count"] == 3 && result["name"] == "Road trip" => Answer::Workspace(
            "wrong_name",
            json!({"op":"add","name":"Road trip copy","revision":revision}),
        ),
        "read_again" if pieces.len() == 3 => Answer::Workspace(
            "copy_list",
            // Local models sometimes repeat the exact source group on add.
            json!({"op":"add","name":"Road trip","revision":revision,"group":pieces[0]["group"]}),
        ),
        "copy_list" if result["verified"] == true && pieces.len() == 6 => {
            Answer::Reply(vec!["Road trip was copied.".into()], Duration::ZERO)
        }
        _ => Answer::Fail,
    }
}

/// The two turns of fiote-workspace.case. Read the revision back from the
/// desktop on every call, including after the person changes the note.
fn project_card(body: &Value, copy: bool) -> Answer {
    let say = |text: &str| Answer::Reply(vec![text.to_owned()], Duration::ZERO);
    let offered = body["tools"].as_array().is_some_and(|tools| {
        tools.iter().any(|t| {
            let function = &t["function"];
            let fields = &function["parameters"]["properties"];
            function["name"] == "lince_workspace"
                && fields["op"]["type"] == "string"
                && fields["pieces"]["type"] == "array"
        })
    });
    if !offered {
        return say("The workspace tool is unavailable.");
    }
    let Some(last) = body["messages"].as_array().and_then(|m| m.last()) else {
        return Answer::Fail;
    };
    if last["role"] == "user" {
        if copy {
            // Replay a local model's first two attempts to save after a
            // person typed into the card. Neither may replace the edit.
            return Answer::Workspace(
                "missing_group",
                json!({"op":"save","name":"Project plan","revision":"before-typing"}),
            );
        }
        return Answer::Workspace("inspect_canvas", json!({"op":"inspect"}));
    }
    let response: Value =
        serde_json::from_str(last["content"].as_str().unwrap_or("")).unwrap_or(Value::Null);
    let result = &response["result"];
    let call = last["tool_call_id"].as_str();
    if copy && last["role"] == "tool" && response["ok"] == false {
        let why = response["error"].as_str().unwrap_or_default();
        match call {
            Some("missing_group") if why.starts_with("Nothing was saved.") => {
                return Answer::Workspace(
                    "old_revision",
                    json!({"op":"save","name":"Project plan","group":"sketch","revision":"before-typing"}),
                );
            }
            Some("old_revision") if why == engine::canvas::WorkspaceCall::CHANGED => {
                return Answer::Workspace("inspect_card", json!({"op":"inspect"}));
            }
            _ => {}
        }
    }
    if last["role"] != "tool" || response["ok"] != true || !result["revision"].is_string() {
        return say("Workspace access or the change was refused.");
    }
    let revision = &result["revision"];
    let pieces = result["pieces"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if call.is_none() && body["model"] != "workshop:local" {
        return Answer::Fail;
    }
    if call.is_none() && last_user_text(body).starts_with("Make a travel card") {
        // A local model used each label's visible words instead of its id.
        // Require both links in the desktop's readback before reporting success.
        if pieces.is_empty() {
            return Answer::Workspace(
                "travel",
                json!({"op":"edit","revision":revision,"pieces":[
                    {"id":"note","kind":"note","text":"Lisbon"},
                    {"id":"flight","kind":"square","text":"Flight","target":"Gate 12"},
                    {"id":"gate12","kind":"text","text":"Gate 12"},
                    {"id":"hotel","kind":"square","text":"Hotel","target":"Room 4"},
                    {"id":"room4","kind":"text","text":"Room 4"}
                ]}),
            );
        }
        if result["verified"] == true
            && pieces.len() == 5
            && pieces[0]["group"].is_string()
            && pieces.iter().all(|p| p["group"] == pieces[0]["group"])
            && pieces
                .iter()
                .any(|p| p["id"] == "flight" && p["target"] == "gate12")
            && pieces
                .iter()
                .any(|p| p["id"] == "hotel" && p["target"] == "room4")
        {
            return say("Your travel card is ready.");
        }
        return Answer::Fail;
    }
    match call {
        // A real model supplied linked pieces without any coordinates or
        // group. Exercise the desktop's layout and use the returned group.
        // Ollama sends the tool result without a call ID.
        Some("inspect_canvas") | None if !copy && pieces.is_empty() => Answer::Workspace(
            "make_card",
            json!({"op":"edit","revision":revision,"pieces":[
                {"id":"heading","kind":"text","text":"Project plan","tone":"paper","width":280},
                {"id":"memo","kind":"note","text":"Review this week's priorities"},
                {"id":"toggle","kind":"square","text":"Toggle details","target":"detail","width":160},
                {"id":"detail","kind":"text","text":"Next review on Friday","tone":"paper","width":280}
            ]}),
        ),
        Some("make_card") | None
            if result["verified"] == true
                && result["reply_guidance"].is_string()
                && pieces.len() == 4
                && pieces[0]["group"].is_string()
                && pieces.iter().all(|p| {
                    p["group"] == pieces[0]["group"]
                        && p["fiote_can_edit"] == true
                        && p["user_can_type"] == (p["id"] == "memo")
                }) =>
        {
            say("Your project card is ready.")
        }
        Some("inspect_card")
            if copy
                && pieces
                    .iter()
                    .any(|p| p["id"] == "memo" && p["text"] == "Call Nora on Monday") =>
        {
            Answer::Workspace(
                "save_card",
                json!({
                    "op":"save","group":pieces[0]["group"],"name":"Project plan","request_id":"save_card","revision":revision
                }),
            )
        }
        Some("save_card")
            if result["count"] == 4
                && result["name"] == "Project plan"
                && result["if_copy_requested"]
                    == json!({"op":"add","name":"Project plan","revision":revision}) =>
        {
            Answer::Workspace("add_card", result["if_copy_requested"].clone())
        }
        Some("add_card") if result["verified"] == true && pieces.len() == 8 => {
            say("Saved Project plan and added a copy.")
        }
        _ => say("The desktop returned an unexpected result."),
    }
}

/// Drive the real workspace tool, including the malformed first call and
/// the identical retry a local model can send after a successful placement.
fn demeter_placement(body: &Value, undo: bool) -> Answer {
    let Some(messages) = body["messages"].as_array() else {
        return Answer::Fail;
    };
    let Some(last) = messages.last() else {
        return Answer::Fail;
    };
    let inspect = || Answer::Workspace("inspect", json!({"op":"inspect"}));
    if last["role"] == "user" {
        if undo {
            return inspect();
        }
        return Answer::Workspace(
            "invalid",
            json!({"op":"inspect","name":"private-name","pieces":[{"id":"private-id"}]}),
        );
    }
    let response: Value =
        serde_json::from_str(last["content"].as_str().unwrap_or_default()).unwrap_or_default();
    if response["ok"] != true {
        let error = response["error"].as_str().unwrap_or_default();
        if !undo
            && error.contains("name, pieces")
            && error.contains(r#"{"op":"inspect"}"#)
            && !response.to_string().contains("private-")
        {
            return inspect();
        }
        return Answer::Fail;
    }
    let result = &response["result"];
    let revision = &result["revision"];
    if undo {
        if result["verified"] == true && result["status"] == "Edit undone" {
            return Answer::Reply(vec!["Removed Demeter.".into()], Duration::ZERO);
        }
        let receipt = &result["receipts"][0]["id"];
        if receipt.is_string() && revision.is_string() {
            return Answer::Workspace(
                "undo",
                json!({"op":"undo","receipt":receipt,"revision":revision}),
            );
        }
    } else if result["placed"]["name"] == "Demeter Castle"
        && result["placed"]["side"] == "right"
        && result["verified"] == true
    {
        if result["replayed"] == true && result["placement_current"] == true {
            return Answer::Reply(vec!["Placed Demeter once.".into()], Duration::ZERO);
        }
        if let Some(previous) = messages.iter().rev().nth(1) {
            let call = &previous["tool_calls"][0]["function"]["arguments"];
            if call["op"] == "place" {
                return Answer::Workspace("retry", call.clone());
            }
        }
    } else if result["receipts"] == json!([]) && revision.is_string() {
        return Answer::Workspace(
            "place",
            json!({"op":"place","name":"Demeter","revision":revision}),
        );
    }
    Answer::Fail
}

/// Exercise the local model protocol separately from the compatible one.
/// A native tool call carries structured arguments and may have no ID.
fn ollama(stream: &mut TcpStream, bytes: &[u8]) -> std::io::Result<()> {
    let body = serde_json::from_slice::<Value>(bytes).unwrap_or_default();
    let model = &body["model"];
    if model != "workshop:local" {
        return respond(stream, "400 Bad Request", &error("Unexpected local model"));
    }
    let request = last_user_text(&body);
    let workspace = if request.starts_with("Build a project card")
        || request.starts_with("Make a travel card")
    {
        Some(project_card(&body, false))
    } else if request.starts_with("Put on the right of this Fiote") {
        Some(demeter_placement(&body, false))
    } else if request.starts_with("Undo just the placement") {
        Some(demeter_placement(&body, true))
    } else {
        None
    };
    let message = if request == "Our project is Orion. What is our project called?" {
        if !body["tools"].is_null() && !body["tools"].as_array().is_some_and(Vec::is_empty) {
            return respond(stream, "400 Bad Request", &error("Chat only offered tools"));
        }
        json!({"role":"assistant","content":"The project is Orion."})
    } else if let Some(answer) = workspace {
        match answer {
            Answer::Workspace(_, request) => {
                json!({"role":"assistant","content":"","tool_calls":[{"function":{
                    "name":"lince_workspace","arguments":request
                }}]})
            }
            Answer::Reply(chunks, _) => json!({"role":"assistant","content":chunks.concat()}),
            Answer::Fail => {
                return respond(stream, "400 Bad Request", &error("Missing conversation"));
            }
        }
    } else {
        json!({"role":"assistant","content":"The local model answered."})
    };
    let mut end = json!({"model":model,"done":true,"done_reason":"stop","prompt_eval_count":20,"eval_count":5});
    if body["stream"] != true {
        end["message"] = message;
        return respond(stream, "200 OK", &end);
    }
    let part = json!({"model":model,"done":false,"message":message});
    end["message"] = json!({"role":"assistant","content":""});
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n{part}\n{end}\n"
    )?;
    stream.flush()
}

/// The reply rules (the module's doc), for the last user message `said` and model `model`.
fn answer(said: &str, model: &str, failed_once: &Mutex<HashSet<String>>) -> Answer {
    // ASCII lowercase keeps every byte where it was, so an index in `lower` is one in `said`.
    let lower = said.to_ascii_lowercase();
    if lower.contains("fail once") {
        let mut seen = failed_once.lock().unwrap_or_else(|e| e.into_inner());
        if seen.insert(said.to_string()) {
            return Answer::Fail;
        }
    } else if lower.contains("fail") {
        return Answer::Fail;
    }
    if let Some(at) = lower.find("bring in ") {
        let name: String = said[at + "bring in ".len()..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if !name.is_empty() {
            let mut text = format!("@{name}, over to you.");
            if lower.contains("slow") {
                text.push_str(" Take it slow.");
            }
            return Answer::Reply(words(&text, 3), Duration::from_millis(80));
        }
    }
    let first: Vec<&str> = said.split_whitespace().take(5).collect();
    let quoted = first.join(" ").replace('@', "");
    let reply = format!("{} answers “{quoted}”.", model_name(model));
    if lower.contains("slow") {
        let tail = " Slowly, one piece at a time, so that whoever watches sees it being written.";
        let chunks = words(&format!("{reply}{tail}"), 16);
        let pause = SLOW / chunks.len().max(1) as u32;
        Answer::Reply(chunks, pause)
    } else {
        Answer::Reply(words(&reply, 4), Duration::from_millis(80))
    }
}

/// `text` in `pieces` chunks (fewer when it has fewer words), split between words; joined,
/// they are `text`.
fn words(text: &str, pieces: usize) -> Vec<String> {
    let all: Vec<&str> = text.split_inclusive(' ').collect();
    let n = pieces.clamp(1, all.len().max(1));
    (0..n)
        .map(|i| all[i * all.len() / n..(i + 1) * all.len() / n].concat())
        .collect()
}

fn chat(
    stream: &mut TcpStream,
    path: &str,
    body: &Value,
    failed_once: &Mutex<HashSet<String>>,
) -> std::io::Result<()> {
    let model = body["model"].as_str().unwrap_or("scripted").to_string();
    let repair = path == "/v1/repair/chat/completions";
    if model == "rejected-id" || (repair && model == "brisk-1") {
        return respond(
            stream,
            "400 Bad Request",
            &error("Unknown model rejected-id."),
        );
    }
    let said = last_user_text(body);
    let lower = said.to_ascii_lowercase();
    let truncated = lower == "reach the reply limit";
    let response = if repair
        && body["messages"].as_array().is_none_or(|messages| {
            messages
                .iter()
                .filter(|message| message["role"] == "user")
                .count()
                != 1
        }) {
        Answer::Fail
    } else if truncated {
        Answer::Reply(vec!["Partial answer".into()], Duration::ZERO)
    } else if lower == "check a long stream" {
        Answer::Reply(
            vec![
                "Started.".into(),
                " Continuing.".into(),
                " Finished.".into(),
            ],
            Duration::from_secs(45),
        )
    } else if lower.contains("which endpoint") {
        let base = path.trim_end_matches("chat/completions");
        Answer::Reply(
            vec![format!("Received at {base} with {model}.")],
            Duration::ZERO,
        )
    } else if lower.contains("build a project card") {
        project_card(body, false)
    } else if lower.contains("save the project card") {
        project_card(body, true)
    } else if lower.contains("packing list") || lower.contains("shopping list") {
        editable_list(body, &lower)
    } else {
        answer(&said, &model, failed_once)
    };
    let (chunks, pause, call) = match response {
        Answer::Fail => {
            return respond(
                stream,
                "500 Internal Server Error",
                &error("The scripted provider failed on purpose."),
            );
        }
        Answer::Reply(chunks, pause) => (chunks, pause, None),
        Answer::Workspace(id, request) => {
            let arguments = request.to_string();
            let mut call = json!({"id":id,"type":"function",
                "function":{"name":"lince_workspace","arguments":arguments}});
            if body["stream"] == true {
                call["index"] = json!(0);
            }
            (vec![arguments], Duration::ZERO, Some(call))
        }
    };
    let finish = if truncated {
        "length"
    } else if call.is_some() {
        "tool_calls"
    } else {
        "stop"
    };
    let message = |text: &str| match &call {
        Some(call) => json!({"role":"assistant","tool_calls":[call]}),
        None => json!({"role":"assistant","content":text}),
    };
    let text = chunks.concat();
    let prompt_tokens = (body.to_string().len() / 4).max(1);
    let completion_tokens = text.split_whitespace().count().max(1);
    let usage = json!({
        "prompt_tokens": prompt_tokens,
        "completion_tokens": completion_tokens,
        "total_tokens": prompt_tokens + completion_tokens,
    });
    if body["stream"] != true {
        return respond(
            stream,
            "200 OK",
            &json!({
                "id": "chatcmpl-scripted",
                "object": "chat.completion",
                "created": 0,
                "model": model,
                "choices": [{
                    "index": 0,
                    "message": message(&text),
                    "finish_reason": finish,
                }],
                "usage": usage,
            }),
        );
    }
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
    )?;
    stream.flush()?;
    let event = |stream: &mut TcpStream, data: &Value| -> std::io::Result<()> {
        write!(stream, "data: {data}\n\n")?;
        stream.flush()
    };
    for (i, piece) in chunks.iter().enumerate() {
        let delta = if i == 0 {
            message(piece)
        } else {
            json!({ "content": piece })
        };
        // A write that fails is a reply stopped by the other side: it ends here.
        event(
            &mut *stream,
            &json!({
                "id": "chatcmpl-scripted",
                "object": "chat.completion.chunk",
                "created": 0,
                "model": model,
                "choices": [{ "index": 0, "delta": delta, "finish_reason": null }],
            }),
        )?;
        thread::sleep(pause);
    }
    event(
        &mut *stream,
        &json!({
            "id": "chatcmpl-scripted",
            "object": "chat.completion.chunk",
            "created": 0,
            "model": model,
            "choices": [{ "index": 0, "delta": {}, "finish_reason": finish }],
            "usage": usage,
        }),
    )?;
    write!(stream, "data: [DONE]\n\n")?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An independent Cell read and a request over HTTP after each reopen.
    #[tokio::test]
    async fn fiote_reopens_the_saved_model_and_recovers_after_a_provider_rejection() {
        use cell::{FioteRequest as Request, FioteService, fiote::Host};
        let server = Scripted::start().unwrap();
        let root = tempfile::tempdir().unwrap();
        let engine = Arc::new(engine::Engine::open_memory().await.unwrap());
        let open = || Host::open(engine.clone(), root.path().join("fiote"));
        let mut host = open().await.unwrap();
        host.handle(Request::Directory).await.unwrap();
        let threads = || Request::ThreadList {
            query: Default::default(),
        };
        let row = host
            .handle(threads())
            .await
            .unwrap()
            .thread_list
            .unwrap()
            .rows
            .remove(0);
        let record = row.source.unwrap();
        let connected = host
            .handle(Request::Connect {
                record: record.clone(),
                provider: "openai".into(),
                auth_method: "none".into(),
                endpoint: server.url().into(),
                api_key: None,
            })
            .await
            .unwrap();
        assert_eq!(connected.settings.model, "brisk-1");
        let mut settings = connected.settings;
        for (model, expected) in [
            ("rejected-id", None),
            ("careful-2", Some("Scripted Careful answers")),
        ] {
            settings.model = model.into();
            let saved = host
                .handle(Request::Configure {
                    record: record.clone(),
                    settings: settings.clone(),
                    api_key: None,
                })
                .await
                .unwrap();
            assert!(saved.saved.as_deref().unwrap().starts_with("Saved"));
            drop(host);
            host = open().await.unwrap();
            let inspect = || Request::InspectThread {
                thread: row.thread.clone(),
            };
            let stored = host.handle(inspect()).await.unwrap();
            assert_eq!(stored.settings.model, model);
            assert_eq!(stored.settings.endpoint, server.url());
            if expected.is_none() {
                host.send(&row.thread, "Check the saved model")
                    .await
                    .unwrap()
                    .unwrap();
            } else {
                host.handle(Request::AskAgain {
                    thread: row.thread.clone(),
                    fiote: record.clone(),
                })
                .await
                .unwrap();
            }
            tokio::time::timeout(Duration::from_secs(15), async {
                while !host.handle(inspect()).await.unwrap().running.is_empty() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .unwrap();
            let result = host
                .handle(threads())
                .await
                .unwrap()
                .thread_list
                .unwrap()
                .rows
                .remove(0);
            let failure = result
                .participants
                .iter()
                .find(|p| p.id == record)
                .and_then(|p| p.failure.as_ref());
            if let Some(answer) = expected {
                assert!(
                    failure.is_none() && result.preview.contains(answer),
                    "{result:?}"
                );
            } else {
                assert_eq!(json!(failure)["repair"], "choose-model", "{result:?}");
            }
        }
    }

    /// One request to the provider at `url`, and all it answered.
    fn exchange(url: &str, request: &str) -> String {
        let address = url
            .trim_start_matches("http://")
            .trim_end_matches("/v1/")
            .to_string();
        let mut stream = TcpStream::connect(address).expect("the provider listens");
        stream.write_all(request.as_bytes()).expect("sent");
        let mut out = String::new();
        stream.read_to_string(&mut out).expect("an answer");
        out
    }

    #[test]
    fn it_lists_two_models_with_human_names() {
        let p = Scripted::start().expect("it starts");
        assert!(p.url().starts_with("http://127.0.0.1:") && p.url().ends_with("/v1/"));
        let out = exchange(
            p.url(),
            "GET /v1/models HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer \r\n\r\n",
        );
        assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");
        let body: Value = serde_json::from_str(out.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        let ids: Vec<&str> = body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["brisk-1", "careful-2"]);
        assert_eq!(body["data"][1]["name"], "Scripted Careful");
    }

    #[test]
    fn it_streams_a_reply_naming_the_model_and_the_first_words() {
        let p = Scripted::start().expect("it starts");
        let body = json!({"model":"careful-2","stream":true,"messages":[
            {"role":"system","content":"You are Design."},
            {"role":"user","content":"Where does adding a contact get confusing?"}]})
        .to_string();
        let out = exchange(
            p.url(),
            &format!(
                "POST /v1/chat/completions HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(out.contains("text/event-stream"), "{out}");
        let mut text = String::new();
        for line in out.lines().filter_map(|l| l.strip_prefix("data: ")) {
            if line == "[DONE]" {
                continue;
            }
            let v: Value = serde_json::from_str(line).unwrap();
            if let Some(c) = v["choices"][0]["delta"]["content"].as_str() {
                text.push_str(c);
            }
        }
        assert_eq!(
            text,
            "Scripted Careful answers “Where does adding a contact”."
        );
        assert!(out.trim_end().ends_with("data: [DONE]"));
    }

    #[test]
    fn the_rules_fail_bring_in_slow_and_quote_without_mentions() {
        let seen = Mutex::default();
        assert_eq!(answer("This will fail", "brisk-1", &seen), Answer::Fail);
        assert_eq!(answer("This will fail", "brisk-1", &seen), Answer::Fail);
        assert_eq!(answer("Should FAIL once.", "brisk-1", &seen), Answer::Fail);
        let Answer::Reply(again, _) = answer("Should FAIL once.", "brisk-1", &seen) else {
            panic!("asked again, it answers");
        };
        assert_eq!(
            again.concat(),
            "Scripted Brisk answers “Should FAIL once.”."
        );
        let Answer::Reply(chunks, _) = answer("Bring in Research, slowly.", "careful-2", &seen)
        else {
            panic!("a mention");
        };
        assert_eq!(chunks.concat(), "@Research, over to you. Take it slow.");
        let Answer::Reply(chunks, pause) =
            answer("@Research, over to you. Take it slow.", "brisk-1", &seen)
        else {
            panic!("a slow reply");
        };
        let text = chunks.concat();
        assert!(text.starts_with("Scripted Brisk answers “Research, over to you. Take”."));
        assert!(!text.contains('@'));
        assert!(chunks.len() >= 12, "{chunks:?}");
        let total = pause * chunks.len() as u32;
        assert!(total > Duration::from_secs(7) && total <= SLOW, "{total:?}");
        let Answer::Reply(chunks, _) = answer("Hi", "unknown-model", &seen) else {
            panic!("a reply");
        };
        assert_eq!(chunks.concat(), "unknown-model answers “Hi”.");
    }

    #[test]
    fn a_case_types_the_endpoint_where_it_says_provider() {
        let p = Scripted::start().expect("it starts");
        let mut case = super::super::case::parse(
            "p.case",
            "provider scripted\ntype \"{provider}\"\ntype \"plain\"\n",
        )
        .expect("the case reads");
        p.fill(&mut case);
        assert_eq!(case.steps[0].step, Step::Type(p.url().to_string()));
        assert_eq!(case.steps[1].step, Step::Type("plain".into()));
    }
}
