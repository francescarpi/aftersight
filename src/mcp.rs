//! MCP server over stdio (`aftersight mcp`): lets a coding agent ask for a review and wait
//! for it. Each agent starts its own; they all talk to the same app (see `ipc.rs`) and read
//! the review from the repository (see `handoff.rs`). Agents cannot mark files as reviewed.
//!
//! The protocol is JSON-RPC, one message per line; the little we need is written by hand.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::handoff::{Outcome, Review};
use crate::review_in::{self, ReviewIn};

/// Protocol versions we can speak, newest first (what we use is the same in all).
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// Clients drop calls that take too long, so a wait is cut short and asked for again.
const DEFAULT_WAIT: u64 = 50;
const MAX_WAIT: u64 = 3600;

const INSTRUCTIONS: &str = "AfterSight is the app where the user reviews uncommitted changes. After changing files in \
a git repository, and before suggesting a commit, call request_review and then wait_for_review, again and again while \
it says the review is pending. The user ends the review when they want, maybe before \
going through every file, and their comments, if any, come all together then: address \
them and call request_review again, which opens the app again. If there are none, suggest committing and pushing. \
If the user says they want to review in the terminal (or in the app's window), pass open: \"terminal\" (or \"window\") \
to request_review from then on; `aftersight review-in terminal` makes it their default for every agent.";

fn tools() -> Value {
    let path = json!({
        "type": "string",
        "description": "Absolute path of the repository or a folder in it. Default: the server's working folder."
    });
    json!([
        {
            "name": "request_review",
            "description": "Open the repository in AfterSight and tell the user its changes are ready to review. \
                            Call it when you finish changing files, then call wait_for_review.",
            "inputSchema": { "type": "object", "properties": {
                "path": path,
                "summary": { "type": "string", "description": "One sentence on what you changed, shown to the user." },
                "open": { "type": "string", "enum": ["window", "terminal"], "description":
                    "Where the user reviews: the app's window, or the terminal (they run `aftersight tui`, and you \
                     tell them to). Only when they said which; by default, the one they chose in AfterSight." }
            } }
        },
        {
            "name": "wait_for_review",
            "description": "Wait until the user ends the review, and get their comments if they left any, or their \
                            approval. Returns earlier, saying the review is pending, if it takes long: call it again then.",
            "inputSchema": { "type": "object", "properties": {
                "path": path,
                "timeout_seconds": { "type": "integer", "minimum": 0, "maximum": MAX_WAIT, "description": format!(
                    "How long to wait in this call (default {DEFAULT_WAIT}). Keep it under your client's limit for tool calls."
                ) }
            } }
        },
        {
            "name": "review_status",
            "description": "How the review is going, without waiting. Call it right before committing to check that \
                            everything is still reviewed.",
            "inputSchema": { "type": "object", "properties": { "path": path } },
            "annotations": { "readOnlyHint": true }
        }
    ])
}

/// Where replies go, shared by the calls in progress.
type Output = Arc<Mutex<dyn Write + Send>>;

/// Returns false if the client is gone.
fn write(output: &Output, message: Value) -> bool {
    let mut out = output.lock().unwrap_or_else(|e| e.into_inner());
    writeln!(out, "{message}").and_then(|_| out.flush()).is_ok()
}

/// Answer messages from `input` until it ends. `open` shows a repository in the app.
pub fn serve(
    input: impl BufRead,
    output: impl Write + Send + 'static,
    open: impl Fn(&Path) -> Result<(), String> + Send + Sync + 'static,
) {
    let output: Output = Arc::new(Mutex::new(output));
    let open = Arc::new(open);
    // Tool calls in progress, by request id, to cancel them.
    let calls: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>> = Arc::default();
    let mut threads = Vec::new();

    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            write(&output, error(&Value::Null, -32700, "invalid JSON"));
            continue;
        };
        let (id, params) = (message["id"].clone(), message["params"].clone());
        let Some(method) = message["method"].as_str() else { continue };
        if id.is_null() {
            if method == "notifications/cancelled"
                && let Some(cancel) = calls.lock().unwrap().get(&params["requestId"].to_string())
            {
                cancel.store(true, Ordering::Relaxed);
            }
            continue;
        }
        let reply = match method {
            "initialize" => {
                let asked = params["protocolVersion"].as_str().unwrap_or_default();
                let version = VERSIONS.into_iter().find(|v| *v == asked).unwrap_or(VERSIONS[0]);
                json!({ "jsonrpc": "2.0", "id": id, "result": {
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "aftersight", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": INSTRUCTIONS
                } })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": tools() } }),
            "tools/call" => {
                // On its own thread: a wait must not block pings or its own cancellation.
                let cancel = Arc::new(AtomicBool::new(false));
                calls.lock().unwrap().insert(id.to_string(), cancel.clone());
                let (output, open, calls) = (output.clone(), open.clone(), calls.clone());
                threads.retain(|t: &std::thread::JoinHandle<()>| !t.is_finished());
                threads.push(std::thread::spawn(move || {
                    call(&id, &params, &cancel, &output, &*open);
                    calls.lock().unwrap().remove(&id.to_string());
                }));
                continue;
            }
            _ => error(&id, -32601, &format!("unknown method: {method}")),
        };
        write(&output, reply);
    }

    for cancel in calls.lock().unwrap().values() {
        cancel.store(true, Ordering::Relaxed);
    }
    for t in threads {
        let _ = t.join();
    }
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn call(
    id: &Value,
    params: &Value,
    cancel: &AtomicBool,
    output: &Output,
    open: &dyn Fn(&Path) -> Result<(), String>,
) {
    let args = &params["arguments"];
    let path = args["path"].as_str().map_or_else(|| PathBuf::from("."), PathBuf::from);
    let cancelled = || cancel.load(Ordering::Relaxed);
    // Comments count as delivered only once the reply is written.
    let mut to_confirm = None;

    let result = match params["name"].as_str().unwrap_or_default() {
        "request_review" => match &args["open"] {
            Value::Null => Ok(ReviewIn::load()),
            v => v.as_str().and_then(ReviewIn::parse).ok_or(format!("open must be \"window\" or \"terminal\", not {v}")),
        }
        .and_then(|place| request_review(&path, args["summary"].as_str().unwrap_or_default(), place, open)),
        "wait_for_review" => Review::of(&path).and_then(|review| {
            let secs = args["timeout_seconds"].as_u64().unwrap_or(DEFAULT_WAIT).min(MAX_WAIT);
            let token = &params["_meta"]["progressToken"];
            let status = review.wait(Some(Duration::from_secs(secs)), cancelled, |s| {
                if !token.is_null() {
                    write(output, json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": {
                        "progressToken": token, "progress": s.reviewed(), "total": s.files.len()
                    } }));
                }
            })?;
            let mut text = status.message();
            if status.outcome() == Outcome::Pending {
                text += "\n\nThe review is still pending: call wait_for_review again.";
            }
            to_confirm = Some((review, status));
            Ok(text)
        }),
        "review_status" => Review::of(&path).and_then(|r| r.status()).map(|s| match s.outcome() {
            Outcome::ChangesRequested => "The user ended the review, with comments: call wait_for_review to get them.".to_owned(),
            _ => s.message(),
        }),
        name => {
            write(output, error(id, -32602, &format!("unknown tool: {name}")));
            return;
        }
    };
    if cancelled() {
        return; // the client no longer expects a reply
    }
    let (text, is_error) = match result {
        Ok(text) => (text, false),
        Err(e) => (e, true),
    };
    let written = write(output, json!({ "jsonrpc": "2.0", "id": id, "result": {
        "content": [{ "type": "text", "text": text }], "isError": is_error
    } }));
    if let Some((review, status)) = to_confirm.filter(|_| written) {
        review.delivered(&status);
    }
}

fn request_review(
    path: &Path,
    summary: &str,
    place: ReviewIn,
    open: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<String, String> {
    let review = Review::of(path)?;
    let status = review.status()?;
    if status.outcome() == Outcome::NothingToReview {
        return Ok(status.message());
    }
    if status.outcome() == Outcome::Approved {
        // Nothing to look at: do not open a window only to close it.
        review.delivered(&status);
        return Ok(status.message());
    }
    if status.outcome() == Outcome::ChangesRequested {
        // They ended a review while no agent was waiting: that comes first.
        return Ok("The user already has comments on these changes: call wait_for_review to get them.".into());
    }
    review.request(Some(summary))?;
    let opened = match place {
        // The agent cannot open the user's terminal: the user does, or it is open already.
        ReviewIn::Terminal => format!(
            "The user reviews in the terminal: ask them to run `{}` in a terminal of their own (if it is already \
             open on this repository, your request shows up there by itself).",
            review_in::tui_command(review.root())
        ),
        ReviewIn::Window => match open(review.root()) {
            Ok(()) => "The repository is open in AfterSight.".to_owned(),
            Err(e) => format!("AfterSight could not be opened ({e}): ask the user to open the repository there."),
        },
    };
    Ok(format!(
        "{opened} {} of {} changed files are reviewed. Tell the user the changes are ready to review, then call \
         wait_for_review.",
        status.reviewed(),
        status.files.len()
    ))
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, PipeReader, PipeWriter};

    use super::*;
    use crate::git;
    use crate::handoff::{Comment, Handoff};
    use crate::review::Reviews;
    use crate::testutil::TempRepo;

    /// A client connected to a server on another thread.
    struct Client {
        to: PipeWriter,
        from: std::io::Lines<BufReader<PipeReader>>,
    }

    impl Client {
        fn new() -> Self {
            let (input, to) = std::io::pipe().unwrap();
            let (from, output) = std::io::pipe().unwrap();
            std::thread::spawn(move || serve(BufReader::new(input), output, |_| Ok(())));
            Client { to, from: BufReader::new(from).lines() }
        }

        fn send(&mut self, message: Value) {
            writeln!(self.to, "{message}").unwrap();
        }

        fn read(&mut self) -> Value {
            serde_json::from_str(&self.from.next().unwrap().unwrap()).unwrap()
        }

        fn call(&mut self, name: &str, args: Value) -> String {
            self.send(json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": name, "arguments": args } }));
            let reply = self.read();
            assert_eq!(reply["id"], 7);
            reply["result"]["content"][0]["text"].as_str().unwrap().to_owned()
        }
    }

    #[test]
    fn handshake_and_errors() {
        let mut c = Client::new();
        c.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }));
        assert_eq!(c.read()["result"]["protocolVersion"], "2025-06-18");
        c.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        c.send(json!({ "jsonrpc": "2.0", "id": "x", "method": "tools/list" }));
        let reply = c.read();
        assert_eq!(reply["id"], "x");
        assert_eq!(reply["result"]["tools"].as_array().unwrap().len(), 3);
        c.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "nope" }));
        assert_eq!(c.read()["error"]["code"], -32601);
        writeln!(c.to, "not json").unwrap();
        assert_eq!(c.read()["error"]["code"], -32700);
    }

    #[test]
    fn a_whole_review() {
        let repo = TempRepo::new();
        repo.write("a.txt", "a\n");
        repo.commit_all("init");
        let path = json!({ "path": repo.path() });
        let mut c = Client::new();
        assert!(c.call("request_review", path.clone()).contains("nothing to review"));

        repo.write("a.txt", "b\n");
        assert!(c.call("request_review", json!({ "path": repo.path(), "summary": "Changed a" })).contains("0 of 1"));
        let git_dir = git::git_dir(&repo.root()).unwrap();
        let mut window = Handoff::load(Some(git_dir.clone()));
        assert_eq!(window.request.as_deref(), Some("Changed a"));
        let wait = json!({ "path": repo.path(), "timeout_seconds": 0 });
        assert!(c.call("wait_for_review", wait.clone()).contains("call wait_for_review again"));

        window.set_draft(Comment { path: "a.txt".into(), text: "Use c".into(), lines: None }).unwrap();
        window.send().unwrap();
        assert!(c.call("review_status", path.clone()).contains("call wait_for_review"), "status does not consume them");
        assert!(c.call("request_review", path.clone()).contains("already has comments"), "nor does asking again");
        assert!(c.call("wait_for_review", wait.clone()).contains("Use c"));

        repo.write("a.txt", "c\n");
        let snapshot = git::snapshot(&repo.root()).unwrap();
        Reviews::load(Some(git_dir)).set(&snapshot.files[0], true);
        assert!(c.call("wait_for_review", wait.clone()).contains("has not ended the review"));
        window.approve(&snapshot.files).unwrap();
        assert!(c.call("wait_for_review", wait).contains("Suggest committing"));
    }

    #[test]
    fn requests_for_the_terminal_do_not_open_the_window() {
        let repo = TempRepo::new();
        repo.write("a.txt", "a\n");
        let opened = std::cell::Cell::new(false);
        let open = |_: &Path| {
            opened.set(true);
            Ok(())
        };
        let text = request_review(repo.path(), "Did a", ReviewIn::Terminal, &open).unwrap();
        assert!(!opened.get());
        assert!(text.contains(" tui ") && text.contains("call wait_for_review"), "{text}");
        let window = Handoff::load(Some(git::git_dir(&repo.root()).unwrap()));
        assert_eq!(window.request.as_deref(), Some("Did a"), "the request is there for the terminal to see");

        let text = request_review(repo.path(), "Did a", ReviewIn::Window, &open).unwrap();
        assert!(opened.get());
        assert!(text.contains("open in AfterSight"), "{text}");

        let mut c = Client::new();
        let reply = c.call("request_review", json!({ "path": repo.path(), "open": "tv" }));
        assert!(reply.contains("open must be"), "{reply}");
    }

    #[test]
    fn a_wait_can_be_cancelled_and_does_not_block() {
        let repo = TempRepo::new();
        repo.write("a.txt", "a\n");
        let mut c = Client::new();
        c.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "wait_for_review", "arguments": { "path": repo.path(), "timeout_seconds": 600 } } }));
        c.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }));
        assert_eq!(c.read()["id"], 2, "answered during the wait");
        c.send(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1 } }));
        drop(c.to);
        assert!(c.from.next().is_none(), "no reply to the cancelled call, and the server ends");
    }
}
