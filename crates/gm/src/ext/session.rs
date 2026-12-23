//! One running extension: a subprocess that speaks MCP over stdio. Every request has a deadline,
//! and when the process ends, everything waiting for it is told at once.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};

/// The longest message read from an extension. Beyond it, the process is stopped.
const MAX_MESSAGE: usize = 16 << 20;
/// Lines of its stderr kept, to say why it stopped.
const KEEP_NOTES: usize = 40;
const HELLO: Duration = Duration::from_secs(20);
/// How long an extension may take to answer a ping after a call timed out.
const PING: Duration = Duration::from_secs(5);

/// How to start a process.
#[derive(Clone, Debug)]
pub struct Launch {
    pub command: Vec<String>,
    pub dir: PathBuf,
    /// The whole environment: nothing else is passed on.
    pub env: Vec<(String, std::ffi::OsString)>,
    /// Who `gm` commands it starts are run by.
    pub agent: String,
}

impl Launch {
    pub fn process(&self) -> tokio::process::Command {
        let mut c = tokio::process::Command::new(&self.command[0]);
        c.args(&self.command[1..]).current_dir(&self.dir).env_clear().envs(self.env.iter().map(|(k, v)| (k, v)));
        #[cfg(unix)]
        c.process_group(0);
        c
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The extension answered with an error.
    Answer(String),
    Timeout(Duration),
    /// The process ended. Why, as far as it said.
    Ended(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Answer(e) => write!(f, "{e}"),
            Failure::Timeout(d) => write!(f, "no answer within {} s", d.as_secs()),
            Failure::Ended(e) => write!(f, "the extension stopped: {e}"),
        }
    }
}

type Waiting = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>>;
type Notes = Arc<Mutex<VecDeque<String>>>;

pub struct Session {
    out: mpsc::UnboundedSender<String>,
    /// None once the process ended.
    waiting: Waiting,
    next: AtomicU64,
    ended: watch::Receiver<Option<String>>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
    pub pid: Option<u32>,
    /// Its tools, as `tools/list` gave them when it started.
    pub tools: Vec<Value>,
}

/// The last thing a process said on stderr, for a message about it.
fn last_words(notes: &Notes) -> String {
    let n = notes.lock().unwrap();
    let said: Vec<&str> = n.iter().rev().take(3).map(String::as_str).collect();
    said.into_iter().rev().collect::<Vec<_>>().join(" | ")
}

fn note(notes: &Notes, line: &str) {
    let mut n = notes.lock().unwrap();
    if n.len() >= KEEP_NOTES {
        n.pop_front();
    }
    n.push_back(line.chars().take(400).collect());
}

/// The next line, without reading more than `MAX_MESSAGE` of it.
async fn line(r: &mut (impl AsyncBufRead + Unpin)) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        let part = r.fill_buf().await?;
        if part.is_empty() {
            return Ok((!buf.is_empty()).then(|| String::from_utf8_lossy(&buf).into_owned()));
        }
        let (take, done) = match part.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (part.len(), false),
        };
        buf.extend_from_slice(&part[..take]);
        r.consume(take);
        if done {
            return Ok(Some(String::from_utf8_lossy(&buf).trim_end().to_string()));
        }
        if buf.len() > MAX_MESSAGE {
            return Err(std::io::Error::other("sent a message larger than 16 MB"));
        }
    }
}

impl Session {
    /// Start the process and shake hands: `initialize`, then its tools.
    pub async fn start(launch: &Launch) -> Result<Session, Failure> {
        let mut child = launch
            .process()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Failure::Ended(format!("couldn't start `{}`: {e}", launch.command.join(" "))))?;
        let pid = child.id();
        // What it runs is no person, whatever it asks gm for (`gm ext trust`, `gm secrets get`).
        let mark = pid.and_then(|p| crate::secrets::mark_agent_process(p, &launch.agent));
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        let notes: Notes = Default::default();
        let (out, mut lines) = mpsc::unbounded_channel::<String>();
        let (stop, mut stopped) = oneshot::channel::<()>();
        let (end, ended) = watch::channel(None);
        let mut stdin = child.stdin.take().expect("piped");
        let mut stdout = BufReader::new(child.stdout.take().expect("piped"));
        let mut stderr = BufReader::new(child.stderr.take().expect("piped"));

        // Its own task: an extension that doesn't read its stdin blocks this, and nobody else.
        let writer = tokio::spawn(async move {
            while let Some(l) = lines.recv().await {
                if stdin.write_all(l.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });
        let said = notes.clone();
        let errors = tokio::spawn(async move {
            while let Ok(Some(l)) = line(&mut stderr).await {
                note(&said, &l);
            }
        });
        let (w, said, reply) = (waiting.clone(), notes.clone(), out.downgrade());
        let reader = tokio::spawn(async move {
            loop {
                match line(&mut stdout).await {
                    Ok(Some(l)) => match serde_json::from_str::<Value>(&l) {
                        Ok(v) if v.is_object() => receive(&w, reply.upgrade(), &v),
                        // Something printed to stdout by mistake: not a message.
                        _ if !l.trim().is_empty() => note(&said, &l),
                        _ => {}
                    },
                    Ok(None) => return,
                    Err(e) => return note(&said, &e.to_string()),
                }
            }
        });
        let w = waiting.clone();
        tokio::spawn(async move {
            let mut reader = reader;
            // stdout closed means it is over, also when the process lingers.
            let asked = tokio::select! {
                _ = child.wait() => false,
                _ = &mut reader => false,
                _ = &mut stopped => true,
            };
            if asked {
                // MCP's way to stop: close stdin, and give it a moment.
                writer.abort();
                let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            }
            // And whatever it started that is still there.
            crate::node::stop_group(pid).await;
            let status = child.wait().await.ok();
            let _ = tokio::time::timeout(Duration::from_millis(500), errors).await;
            writer.abort();
            reader.abort();
            if let Some(m) = mark {
                let _ = std::fs::remove_file(m);
            }
            let how = match status.and_then(|s| s.code()) {
                _ if asked => "it was stopped".to_string(),
                Some(c) => format!("exit code {c}"),
                None => "killed by a signal".into(),
            };
            let words = last_words(&notes);
            let why = if words.is_empty() { how } else { format!("{how}; it last said: {words}") };
            let _ = end.send(Some(why));
            // Dropping the senders wakes everyone who waits.
            w.lock().unwrap().take();
        });

        let mut s = Session {
            out,
            waiting,
            next: AtomicU64::new(1),
            ended,
            stop: Mutex::new(Some(stop)),
            pid,
            tools: Vec::new(),
        };
        let hello = json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "gittem", "version": crate::VERSION },
        });
        s.request("initialize", hello, HELLO).await?;
        s.notify("notifications/initialized", json!({}));
        let mut cursor = Value::Null;
        // Pages, up to a number no real extension has.
        for _ in 0..50 {
            let params = if cursor.is_null() { json!({}) } else { json!({ "cursor": cursor }) };
            let page = s.request("tools/list", params, HELLO).await?;
            s.tools.extend(page["tools"].as_array().cloned().unwrap_or_default());
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        Ok(s)
    }

    fn notify(&self, method: &str, params: Value) {
        let _ = self.out.send(format!("{}\n", json!({ "jsonrpc": "2.0", "method": method, "params": params })));
    }

    pub fn is_alive(&self) -> bool {
        self.waiting.lock().unwrap().is_some()
    }

    /// Why the process ended, once it has.
    async fn why(&self) -> String {
        let mut e = self.ended.clone();
        match tokio::time::timeout(Duration::from_secs(1), e.wait_for(Option::is_some)).await {
            Ok(Ok(w)) => w.clone().unwrap_or_default(),
            _ => "no reason given".into(),
        }
    }

    pub async fn request(&self, method: &str, params: Value, within: Duration) -> Result<Value, Failure> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        let open = self.waiting.lock().unwrap().as_mut().map(|w| w.insert(id, tx)).is_some();
        if !open {
            return Err(Failure::Ended(self.why().await));
        }
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let _ = self.out.send(format!("{msg}\n"));
        match tokio::time::timeout(within, rx).await {
            Ok(Ok(Ok(v))) => Ok(v),
            Ok(Ok(Err(e))) => Err(Failure::Answer(e)),
            Ok(Err(_)) => Err(Failure::Ended(self.why().await)),
            Err(_) => {
                if let Some(w) = self.waiting.lock().unwrap().as_mut() {
                    w.remove(&id);
                }
                self.notify("notifications/cancelled", json!({ "requestId": id, "reason": "timed out" }));
                Err(Failure::Timeout(within))
            }
        }
    }

    /// After a call timed out: whether the process still answers anything. One that doesn't is
    /// stopped, so the next call gets a new one.
    pub async fn check(&self) {
        if matches!(self.request("ping", json!({}), PING).await, Err(Failure::Timeout(_))) {
            self.stop();
        }
    }

    /// Ask it to end, and make sure it does. Returns at once.
    pub fn stop(&self) {
        if let Some(s) = self.stop.lock().unwrap().take() {
            let _ = s.send(());
        }
    }

    /// `stop`, and wait until it's gone.
    pub async fn stopped(&self) {
        self.stop();
        let mut e = self.ended.clone();
        let _ = tokio::time::timeout(Duration::from_secs(10), e.wait_for(Option::is_some)).await;
    }
}

/// A message from the extension: an answer to one of ours, or a request of its own.
fn receive(waiting: &Waiting, reply: Option<mpsc::UnboundedSender<String>>, v: &Value) {
    if let Some(method) = v["method"].as_str() {
        // It may ping. Anything else it asks for (sampling, roots) isn't offered. A notification
        // has no id and needs no answer.
        let (Some(id), Some(reply)) = (v.get("id"), reply) else { return };
        let answer = match method {
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            _ => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("gittem doesn't offer {method}") } })
            }
        };
        let _ = reply.send(format!("{answer}\n"));
        return;
    }
    let Some(tx) = v["id"].as_u64().and_then(|id| waiting.lock().unwrap().as_mut()?.remove(&id)) else { return };
    let r = match v.get("error").filter(|e| !e.is_null()) {
        Some(e) => Err(e["message"].as_str().map_or_else(|| e.to_string(), str::to_string)),
        None => Ok(v["result"].clone()),
    };
    let _ = tx.send(r);
}
