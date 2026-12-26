//! Type-aware references from the project's own language servers: tsserver (ships with
//! TypeScript), `ty server` (Python), rust-analyzer and gopls. Name matching can't tell two `save`s
//! apart or follow an alias; the compiler's own index can.
//!
//! A server starts on the first question about a worktree and language, stays resident (a later
//! question costs milliseconds), and stops after `IDLE` without questions. Servers read the
//! worktree from disk, so an agent's unsaved-by-git edits are what they see.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use super::helpers::Who;
use super::state::SharedHub;

const IDLE: Duration = Duration::from_secs(10 * 60);
const MAX_SERVERS: usize = 3;

#[derive(Debug, Clone, Serialize)]
pub struct Loc {
    pub path: String,
    pub line: usize,
    pub col: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    /// ok | loading (the server is still reading the project: ask again) | unsupported | error
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    pub refs: Vec<Loc>,
    pub ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    TsServer,
    Ty,
    RustAnalyzer,
    Gopls,
}

impl Kind {
    fn for_path(p: &str) -> Option<Kind> {
        let ext = p.rsplit('.').next()?;
        Some(match ext {
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Kind::TsServer,
            "py" | "pyi" => Kind::Ty,
            "rs" => Kind::RustAnalyzer,
            "go" => Kind::Gopls,
            _ => return None,
        })
    }
    fn name(self) -> &'static str {
        match self {
            Kind::TsServer => "tsserver",
            Kind::Ty => "ty",
            Kind::RustAnalyzer => "rust-analyzer",
            Kind::Gopls => "gopls",
        }
    }
    /// The folder whose project the server loads, for a file.
    fn unit_marker(self) -> &'static [&'static str] {
        match self {
            Kind::TsServer => &["node_modules/typescript/lib/tsserver.js"],
            Kind::Ty => &["pyproject.toml", "setup.py", "setup.cfg"],
            Kind::RustAnalyzer => &["Cargo.toml"],
            Kind::Gopls => &["go.work", "go.mod"],
        }
    }
}

struct Server {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Option<Value>>,
    seq: u64,
    kind: Kind,
    opened: std::collections::HashSet<PathBuf>,
}

/// A server ends with the last use of it, whether it was stopped, failed to start, or was given up
/// while it started or answered.
impl Drop for Server {
    fn drop(&mut self) {
        super::helpers::stop(&mut self.child);
    }
}

struct Slot {
    server: Mutex<Option<Server>>,
    /// Set while starting (initialize can take a while on a big project).
    ready: Mutex<bool>,
    last_used: Mutex<Instant>,
    failed: Mutex<Option<String>>,
    /// Its process, from the start on; 0 before. `server` is locked while it answers.
    pid: AtomicU32,
}

#[derive(Default)]
pub struct Servers {
    slots: Mutex<HashMap<(PathBuf, PathBuf), Arc<Slot>>>,
}

impl Servers {
    /// Whether any language server is running or starting.
    pub fn running(&self) -> bool {
        !self.slots.lock().unwrap().is_empty()
    }

    fn record_pids(&self) {
        let pids: Vec<String> = self
            .slots
            .lock()
            .unwrap()
            .values()
            .filter_map(|s| s.server.lock().ok()?.as_ref().map(|x| x.child.id().to_string()))
            .collect();
        let _ = std::fs::write(super::diag::pid_file_named("language-servers"), pids.join("\n"));
    }

    pub fn stop_all(&self) {
        for (_, s) in self.slots.lock().unwrap().drain() {
            drop(s.server.lock().unwrap().take());
        }
    }

    /// Stop the servers nobody has asked for a while.
    pub fn stop_idle(&self) {
        self.stop_where(|s| s.last_used.lock().unwrap().elapsed() > IDLE);
    }

    /// Whether it was one of these, and stopped.
    pub fn stop_pid(&self, pid: u32) -> bool {
        // A server answering a question now holds its lock: it stays until the next look.
        self.stop_where(|s| s.server.try_lock().is_ok_and(|x| x.as_ref().is_some_and(|x| x.child.id() == pid)))
    }

    /// Stop the server of a folder, unless it is answering.
    pub fn stop_unit(&self, root: &Path, unit: &Path) {
        let slot = self.slots.lock().unwrap().get(&(root.to_path_buf(), unit.to_path_buf())).cloned();
        if let Some(slot) = slot {
            self.stop_where(|s| std::ptr::eq(s, &*slot) && s.server.try_lock().is_ok_and(|x| x.is_some()));
        }
    }

    fn stop_where(&self, stop: impl Fn(&Slot) -> bool) -> bool {
        let gone: Vec<Arc<Slot>> = self.slots.lock().unwrap().extract_if(|_, s| stop(s)).map(|(_, s)| s).collect();
        if gone.is_empty() {
            return false;
        }
        drop(gone);
        self.record_pids();
        true
    }

    pub fn helpers(&self) -> Vec<super::helpers::Helper> {
        let slots = self.slots.lock().unwrap();
        let of = |((root, unit), s): (&(PathBuf, PathBuf), &Arc<Slot>)| {
            let pid = Some(s.pid.load(Relaxed)).filter(|p| *p > 0)?;
            let who = Who::Server(root.clone(), unit.clone());
            // Starting, or answering a question.
            let busy = s.server.try_lock().map_or(true, |x| x.is_none());
            Some(super::helpers::Helper { pid, who, idle: s.last_used.lock().unwrap().elapsed(), busy })
        };
        slots.iter().filter_map(of).collect()
    }
}

/// Folder holding `marker`, walking up from `file`'s folder to `root`.
fn unit_of(root: &Path, file: &Path, kind: Kind) -> Option<PathBuf> {
    let mut dir = file.parent()?.to_path_buf();
    loop {
        if kind.unit_marker().iter().any(|m| dir.join(m).exists()) {
            // rust-analyzer: the outermost Cargo.toml (the workspace) under the root.
            if kind == Kind::RustAnalyzer {
                let mut top = dir.clone();
                let mut d = dir.clone();
                while d.pop() && d.starts_with(root) {
                    if d.join("Cargo.toml").exists() {
                        top = d.clone();
                    }
                }
                return Some(top);
            }
            // gopls: a go.work above the module covers it and its sibling modules.
            if kind == Kind::Gopls {
                let mut d = dir.clone();
                while d.pop() && d.starts_with(root) {
                    if d.join("go.work").exists() {
                        return Some(d);
                    }
                }
            }
            return Some(dir);
        }
        if dir == root || !dir.pop() || !dir.starts_with(root) {
            return None;
        }
    }
}

fn locate_bin(root: &Path, unit: &Path, kind: Kind) -> Option<(PathBuf, Vec<String>)> {
    match kind {
        Kind::TsServer => {
            let js = unit.join("node_modules/typescript/lib/tsserver.js");
            js.exists().then(|| {
                (
                    PathBuf::from("node"),
                    vec![
                        "--max-old-space-size=8192".into(),
                        js.to_string_lossy().into(),
                        "--disableAutomaticTypingAcquisition".into(),
                    ],
                )
            })
        }
        Kind::Ty => {
            let rel = unit.strip_prefix(root).ok()?.to_string_lossy().to_string();
            crate::toolchain::locate(root, &rel, "ty").map(|b| (b, vec!["server".into()]))
        }
        Kind::RustAnalyzer => {
            let rel = unit.strip_prefix(root).ok()?.to_string_lossy().to_string();
            crate::toolchain::locate(root, &rel, "rust-analyzer")
                .or_else(|| dirs_home().map(|h| h.join(".cargo/bin/rust-analyzer")).filter(|p| p.exists()))
                .map(|b| (b, vec![]))
        }
        Kind::Gopls => {
            let rel = unit.strip_prefix(root).ok()?.to_string_lossy().to_string();
            // `go install golang.org/x/tools/gopls@latest` puts it in GOBIN, else GOPATH/bin.
            let go_bins = [
                std::env::var_os("GOBIN").map(PathBuf::from),
                std::env::var_os("GOPATH").map(|p| PathBuf::from(p).join("bin")),
                dirs_home().map(|h| h.join("go/bin")),
            ];
            crate::toolchain::locate(root, &rel, "gopls")
                .or_else(|| go_bins.into_iter().flatten().map(|d| d.join("gopls")).find(|p| p.is_file()))
                .map(|b| (b, vec![]))
        }
    }
}

fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn uri(p: &Path) -> String {
    let s = p.to_string_lossy();
    let mut out = String::from("file://");
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn from_uri(u: &str) -> PathBuf {
    let s = u.strip_prefix("file://").unwrap_or(u);
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    PathBuf::from(String::from_utf8_lossy(&out).to_string())
}

/// Frames (`Content-Length: n` + body) from a server's stdout, as JSON.
fn reader(stdout: impl Read + Send + 'static) -> Receiver<Option<Value>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut r = BufReader::new(stdout);
        loop {
            let mut len = None;
            loop {
                let mut line = String::new();
                match r.read_line(&mut line) {
                    Ok(0) | Err(_) => {
                        let _ = tx.send(None);
                        return;
                    }
                    Ok(_) => {}
                }
                let l = line.trim();
                if l.is_empty() {
                    if len.is_some() {
                        break;
                    }
                    continue;
                }
                if let Some(v) = l.strip_prefix("Content-Length:").or_else(|| l.strip_prefix("content-length:")) {
                    len = v.trim().parse::<usize>().ok();
                }
            }
            let mut buf = vec![0u8; len.unwrap_or(0)];
            if r.read_exact(&mut buf).is_err() {
                let _ = tx.send(None);
                return;
            }
            if let Ok(v) = serde_json::from_slice::<Value>(&buf)
                && tx.send(Some(v)).is_err()
            {
                return;
            }
        }
    });
    rx
}

impl Server {
    fn start(root: &Path, unit: &Path, kind: Kind, pid: &AtomicU32) -> Result<Server, String> {
        let (bin, args) = locate_bin(root, unit, kind)
            .ok_or_else(|| format!("{} isn't installed for {}", kind.name(), unit.display()))?;
        let mut child = Command::new(&bin)
            .env("PATH", crate::toolchain::path_env())
            .args(&args)
            .current_dir(unit)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", bin.display()))?;
        super::helpers::end_first(child.id());
        pid.store(child.id(), Relaxed);
        let stdin = child.stdin.take().unwrap();
        let rx = reader(child.stdout.take().unwrap());
        let mut s = Server { child, stdin, rx, seq: 0, kind, opened: Default::default() };
        if kind != Kind::TsServer {
            let init = json!({
                "processId": std::process::id(),
                "rootUri": uri(unit),
                "workspaceFolders": [{ "uri": uri(unit), "name": unit.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() }],
                "capabilities": { "textDocument": { "references": {}, "rename": { "prepareSupport": false } }, "workspace": { "workspaceFolders": true, "configuration": true, "workspaceEdit": { "documentChanges": true }, "didChangeWatchedFiles": { "dynamicRegistration": false } } },
            });
            s.lsp_request("initialize", init, Duration::from_secs(300))?;
            s.lsp_notify("initialized", json!({}));
        }
        Ok(s)
    }

    fn write(&mut self, v: &Value) {
        let b = serde_json::to_vec(v).unwrap_or_default();
        let _ = match self.kind {
            // tsserver takes one request per line; it answers with Content-Length frames.
            Kind::TsServer => self.stdin.write_all(&b).and_then(|_| self.stdin.write_all(b"\n")),
            _ => self
                .stdin
                .write_all(format!("Content-Length: {}\r\n\r\n", b.len()).as_bytes())
                .and_then(|_| self.stdin.write_all(&b)),
        };
        let _ = self.stdin.flush();
    }

    fn lsp_notify(&mut self, method: &str, params: Value) {
        self.write(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn lsp_request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.seq += 1;
        let id = self.seq;
        self.write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let m = match self.rx.recv_timeout(left) {
                Ok(Some(m)) => m,
                Ok(None) | Err(RecvTimeoutError::Disconnected) => return Err(format!("{} stopped", self.kind.name())),
                Err(RecvTimeoutError::Timeout) => return Err("timeout".into()),
            };
            // A request from the server (configuration, progress, registrations): answer it.
            if let (Some(sid), Some(method)) = (m.get("id"), m.get("method").and_then(|x| x.as_str())) {
                let result = if method == "workspace/configuration" {
                    json!(m["params"]["items"].as_array().map(|a| vec![Value::Null; a.len()]).unwrap_or_default())
                } else {
                    Value::Null
                };
                self.write(&json!({ "jsonrpc": "2.0", "id": sid, "result": result }));
                continue;
            }
            if m.get("id").and_then(|x| x.as_u64()) == Some(id) {
                if let Some(e) = m.get("error") {
                    return Err(e["message"].as_str().unwrap_or("error").to_string());
                }
                return Ok(m["result"].clone());
            }
        }
    }

    fn ts_request(&mut self, command: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        self.seq += 1;
        let seq = self.seq;
        self.write(&json!({ "seq": seq, "type": "request", "command": command, "arguments": args }));
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let m = match self.rx.recv_timeout(left) {
                Ok(Some(m)) => m,
                Ok(None) | Err(RecvTimeoutError::Disconnected) => return Err("tsserver stopped".into()),
                Err(RecvTimeoutError::Timeout) => return Err("timeout".into()),
            };
            if m["type"] == "response" && m["request_seq"].as_u64() == Some(seq) {
                if m["success"] == false {
                    return Err(m["message"].as_str().unwrap_or("error").to_string());
                }
                return Ok(m["body"].clone());
            }
        }
    }

    /// References to the symbol at `line`/`col` (1-based; col in UTF-16 units) of `file`.
    fn references(
        &mut self,
        file: &Path,
        line: usize,
        col: usize,
        timeout: Duration,
    ) -> Result<Vec<(PathBuf, usize, usize, String)>, String> {
        match self.kind {
            Kind::TsServer => {
                let f = file.to_string_lossy().to_string();
                if self.opened.insert(file.to_path_buf()) {
                    self.write(&json!({ "seq": 0, "type": "request", "command": "open", "arguments": { "file": f } }));
                }
                let body = self.ts_request("references", json!({ "file": f, "line": line, "offset": col }), timeout)?;
                Ok(body["refs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|r| r["isDefinition"] != true)
                    .map(|r| {
                        (
                            PathBuf::from(r["file"].as_str().unwrap_or("")),
                            r["start"]["line"].as_u64().unwrap_or(0) as usize,
                            r["start"]["offset"].as_u64().unwrap_or(0) as usize,
                            r["lineText"].as_str().unwrap_or("").trim().to_string(),
                        )
                    })
                    .collect())
            }
            _ => {
                let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
                let lang = match self.kind {
                    Kind::Ty => "python",
                    Kind::Gopls => "go",
                    _ => "rust",
                };
                if self.opened.insert(file.to_path_buf()) {
                    self.lsp_notify(
                        "textDocument/didOpen",
                        json!({ "textDocument": { "uri": uri(file), "languageId": lang, "version": 1, "text": text } }),
                    );
                } else {
                    // The file may have changed on disk since: send its current text.
                    self.seq += 1;
                    let v = self.seq;
                    self.lsp_notify("textDocument/didChange", json!({ "textDocument": { "uri": uri(file), "version": v }, "contentChanges": [{ "text": text }] }));
                }
                let res = self.lsp_request("textDocument/references", json!({ "textDocument": { "uri": uri(file) }, "position": { "line": line - 1, "character": col - 1 }, "context": { "includeDeclaration": false } }), timeout)?;
                let mut cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
                Ok(res
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let p = from_uri(r["uri"].as_str().unwrap_or(""));
                        let l = r["range"]["start"]["line"].as_u64().unwrap_or(0) as usize + 1;
                        let c = r["range"]["start"]["character"].as_u64().unwrap_or(0) as usize + 1;
                        let lines = cache.entry(p.clone()).or_insert_with(|| {
                            std::fs::read_to_string(&p)
                                .map(|s| s.lines().map(String::from).collect())
                                .unwrap_or_default()
                        });
                        let t = lines.get(l - 1).map(|s| s.trim().to_string()).unwrap_or_default();
                        (p, l, c, t)
                    })
                    .collect())
            }
        }
    }
}

/// Files changed on disk, by an agent, an editor or an edit: every server running for their
/// checkout re-reads them. A server keeps the text it read first for files it hasn't opened
/// until it's told; an open one is closed, so it's read from disk again on the next question.
pub fn files_changed(hub: &SharedHub, paths: &[PathBuf]) {
    if !hub.lsp.running() {
        return;
    }
    let slots: Vec<(PathBuf, Arc<Slot>)> =
        hub.lsp.slots.lock().unwrap().iter().map(|((_, unit), s)| (unit.clone(), s.clone())).collect();
    for (unit, slot) in slots {
        let mine: Vec<PathBuf> = paths.iter().filter(|p| p.starts_with(&unit)).cloned().collect();
        if mine.is_empty() {
            continue;
        }
        if let Some(srv) = slot.server.lock().unwrap().as_mut() {
            srv.disk_changed(&mine);
        }
    }
}

impl Server {
    fn disk_changed(&mut self, paths: &[PathBuf]) {
        if self.kind == Kind::TsServer {
            // tsserver watches the files it hasn't opened itself.
            for p in paths {
                if self.opened.remove(p) {
                    self.write(&json!({ "seq": 0, "type": "request", "command": "close", "arguments": { "file": p.to_string_lossy() } }));
                }
            }
            return;
        }
        let mut changes = Vec::new();
        for p in paths {
            if self.opened.remove(p) {
                self.lsp_notify("textDocument/didClose", json!({ "textDocument": { "uri": uri(p) } }));
            }
            // 2 changed, 3 deleted.
            changes.push(json!({ "uri": uri(p), "type": if p.exists() { 2 } else { 3 } }));
        }
        self.lsp_notify("workspace/didChangeWatchedFiles", json!({ "changes": changes }));
    }

    /// Send the file's text as it is on disk (it may have changed since the server read it).
    fn sync(&mut self, file: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
        let lang = match self.kind {
            Kind::Ty => "python",
            Kind::Gopls => "go",
            _ => "rust",
        };
        if self.opened.insert(file.to_path_buf()) {
            self.lsp_notify(
                "textDocument/didOpen",
                json!({ "textDocument": { "uri": uri(file), "languageId": lang, "version": 1, "text": text } }),
            );
        } else {
            self.seq += 1;
            let v = self.seq;
            self.lsp_notify(
                "textDocument/didChange",
                json!({ "textDocument": { "uri": uri(file), "version": v }, "contentChanges": [{ "text": text }] }),
            );
        }
        Ok(())
    }

    /// Ok(Ok(edits per file)), or Ok(Err(why the server won't rename it)); Err when the server
    /// failed.
    fn rename(
        &mut self,
        file: &Path,
        line: usize,
        col: usize,
        new_name: &str,
        timeout: Duration,
    ) -> Result<Result<FileEdits, String>, String> {
        if self.kind == Kind::TsServer {
            let f = file.to_string_lossy().to_string();
            if self.opened.insert(file.to_path_buf()) {
                self.write(&json!({ "seq": 0, "type": "request", "command": "open", "arguments": { "file": f } }));
            } else {
                self.write(&json!({ "seq": 0, "type": "request", "command": "reload", "arguments": { "file": f, "tmpfile": f } }));
            }
            let body = self.ts_request(
                "rename",
                json!({ "file": f, "line": line, "offset": col, "findInComments": false, "findInStrings": false }),
                timeout,
            )?;
            if body["info"]["canRename"] == false {
                return Ok(Err(body["info"]["localizedErrorMessage"]
                    .as_str()
                    .unwrap_or("tsserver can't rename this")
                    .to_string()));
            }
            let mut out = Vec::new();
            for g in body["locs"].as_array().into_iter().flatten() {
                let edits = g["locs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|l| TextEdit {
                        line: l["start"]["line"].as_u64().unwrap_or(0) as usize,
                        col: l["start"]["offset"].as_u64().unwrap_or(0) as usize,
                        end_line: l["end"]["line"].as_u64().unwrap_or(0) as usize,
                        end_col: l["end"]["offset"].as_u64().unwrap_or(0) as usize,
                        text: format!(
                            "{}{new_name}{}",
                            l["prefixText"].as_str().unwrap_or(""),
                            l["suffixText"].as_str().unwrap_or("")
                        ),
                    })
                    .collect();
                out.push((PathBuf::from(g["file"].as_str().unwrap_or("")), edits));
            }
            return Ok(Ok(out));
        }
        self.sync(file)?;
        let res = match self.lsp_request("textDocument/rename", json!({ "textDocument": { "uri": uri(file) }, "position": { "line": line - 1, "character": col - 1 }, "newName": new_name }), timeout) {
            Ok(r) => r,
            Err(e) if e == "timeout" => return Err(e),
            // An error answer is the server declining (not a symbol, a library's): say so.
            Err(e) if !e.ends_with("stopped") => return Ok(Err(e)),
            Err(e) => return Err(e),
        };
        if res.is_null() {
            return Ok(Err("the language server found nothing to rename there".into()));
        }
        let conv = |e: &Value| TextEdit {
            line: e["range"]["start"]["line"].as_u64().unwrap_or(0) as usize + 1,
            col: e["range"]["start"]["character"].as_u64().unwrap_or(0) as usize + 1,
            end_line: e["range"]["end"]["line"].as_u64().unwrap_or(0) as usize + 1,
            end_col: e["range"]["end"]["character"].as_u64().unwrap_or(0) as usize + 1,
            text: e["newText"].as_str().unwrap_or("").to_string(),
        };
        let mut out: FileEdits = Vec::new();
        if let Some(dc) = res["documentChanges"].as_array() {
            for d in dc {
                if d.get("kind").is_some() {
                    return Ok(Err("the rename would also create, rename or delete files: do that one by hand".into()));
                }
                out.push((
                    from_uri(d["textDocument"]["uri"].as_str().unwrap_or("")),
                    d["edits"].as_array().into_iter().flatten().map(conv).collect(),
                ));
            }
        } else if let Some(ch) = res["changes"].as_object() {
            for (u, es) in ch {
                out.push((from_uri(u), es.as_array().into_iter().flatten().map(conv).collect()));
            }
        }
        Ok(Ok(out))
    }
}

/// The column (1-based, UTF-16) of `name` as a whole word on `line` of `file`.
fn column_of(file: &Path, line: usize, name: &str) -> Option<usize> {
    let text = std::fs::read_to_string(file).ok()?;
    let l = text.lines().nth(line.checked_sub(1)?)?;
    let mut from = 0;
    while let Some(i) = l[from..].find(name) {
        let a = from + i;
        let b = a + name.len();
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        if l[..a].chars().next_back().is_none_or(|c| !word(c)) && l[b..].chars().next().is_none_or(|c| !word(c)) {
            return Some(l[..a].encode_utf16().count() + 1);
        }
        from = b;
    }
    None
}

/// The name a server's size is remembered by: the same in each worktree of a repository.
fn like(root: &Path, unit: &Path, kind: Kind) -> String {
    let git = crate::git::read_trimmed(root, &["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let repo = git.unwrap_or_else(|| root.display().to_string());
    format!("{} {repo} {}", kind.name(), unit.strip_prefix(root).unwrap_or(unit).display())
}

/// A started server for `file`'s language and project, waiting up to `wait` for one that is
/// starting, and `f` run on it. Err: (status, the server's kind, detail), status `unsupported`,
/// `loading` or `error`. A server that fails is dropped, to be started again on the next question.
fn with_server<T>(
    hub: &SharedHub,
    root: &Path,
    file: &str,
    wait: Duration,
    f: impl FnOnce(&mut Server, &Path, Duration) -> Result<T, String>,
) -> Result<(Kind, T), (&'static str, Option<Kind>, String)> {
    let Some(kind) = Kind::for_path(file) else {
        return Err(("unsupported", None, "no language server for this language".into()));
    };
    let full = root.join(file);
    let Some(unit) = unit_of(root, &full, kind) else {
        return Err(("unsupported", Some(kind), format!("no {} project for {file}", kind.name())));
    };
    let who = Who::Server(root.to_path_buf(), unit.clone());
    let slot = {
        let mut slots = hub.lsp.slots.lock().unwrap();
        let key = (root.to_path_buf(), unit.clone());
        if !slots.contains_key(&key) {
            while slots.len() >= MAX_SERVERS {
                let oldest = slots.iter().min_by_key(|(_, s)| *s.last_used.lock().unwrap()).map(|(k, _)| k.clone());
                // One that is answering ends when it is done.
                oldest.and_then(|k| slots.remove(&k));
            }
            let slot = Arc::new(Slot {
                server: Mutex::new(None),
                ready: Mutex::new(false),
                last_used: Mutex::new(Instant::now()),
                failed: Mutex::new(None),
                pid: AtomicU32::new(0),
            });
            slots.insert(key.clone(), slot.clone());
            let (s2, root2, unit2, hub2) = (slot, root.to_path_buf(), unit, hub.clone());
            std::thread::spawn(move || {
                let who = Who::Server(root2.clone(), unit2.clone());
                hub2.room.take(&hub2, &who, &like(&root2, &unit2, kind), true, &|| false);
                let t = Instant::now();
                match Server::start(&root2, &unit2, kind, &s2.pid) {
                    Ok(srv) => {
                        tracing::info!(
                            "language server: {} started for {} in {} ms",
                            kind.name(),
                            unit2.display(),
                            t.elapsed().as_millis()
                        );
                        *s2.server.lock().unwrap() = Some(srv);
                        *s2.ready.lock().unwrap() = true;
                        hub2.lsp.record_pids();
                    }
                    Err(e) => *s2.failed.lock().unwrap() = Some(e),
                }
                hub2.room.done(&who, false);
            });
        }
        slots.get(&key).unwrap().clone()
    };
    *slot.last_used.lock().unwrap() = Instant::now();
    hub.room.used(&who);
    let deadline = Instant::now() + wait;
    while !*slot.ready.lock().unwrap() {
        if let Some(e) = slot.failed.lock().unwrap().clone() {
            hub.lsp.slots.lock().unwrap().retain(|_, s| !Arc::ptr_eq(s, &slot));
            return Err(("error", Some(kind), e));
        }
        if Instant::now() >= deadline {
            return Err(("loading", Some(kind), format!("{} is still reading the project", kind.name())));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // The first question also waits for the server to load the project; later ones are fast.
    let left = deadline.saturating_duration_since(Instant::now()).max(Duration::from_secs(2));
    let mut guard = slot.server.lock().unwrap();
    let Some(srv) = guard.as_mut() else { return Err(("error", Some(kind), "server stopped".into())) };
    match f(srv, &full, left) {
        Ok(v) => Ok((kind, v)),
        Err(e) if e == "timeout" => {
            Err(("loading", Some(kind), format!("{} is still loading the project", kind.name())))
        }
        Err(e) => {
            *guard = None;
            drop(guard);
            hub.lsp.slots.lock().unwrap().retain(|_, s| !Arc::ptr_eq(s, &slot));
            Err(("error", Some(kind), e))
        }
    }
}

/// `p` relative to the checkout, unless it's outside it or in a dependency (node_modules,
/// site-packages): those aren't the project's.
fn project_path(canon_root: &Path, p: PathBuf) -> Option<String> {
    let p = p.canonicalize().unwrap_or(p);
    let rel = p.strip_prefix(canon_root).ok()?.to_string_lossy().to_string();
    (!rel.split('/').any(|c| c == "node_modules" || c == ".venv" || c == "site-packages")).then_some(rel)
}

/// References to `name`, defined at `line` of `file` (relative to the checkout `root`), from the
/// language server for its language. Waits up to `wait` for a server that is starting.
pub fn references(hub: &SharedHub, root: &Path, file: &str, line: usize, name: &str, wait: Duration) -> Answer {
    let t0 = Instant::now();
    let done = |status: &str, server: Option<Kind>, refs: Vec<Loc>, detail: Option<String>| Answer {
        status: status.into(),
        server: server.map(|k| k.name().to_string()),
        refs,
        ms: t0.elapsed().as_millis() as u64,
        detail,
    };
    let Some(col) = column_of(&root.join(file), line, name) else {
        return done("error", Kind::for_path(file), vec![], Some(format!("`{name}` isn't on line {line} of {file}")));
    };
    match with_server(hub, root, file, wait, |srv, full, left| srv.references(full, line, col, left)) {
        Ok((kind, v)) => {
            let canon_root = root.canonicalize().unwrap_or(root.to_path_buf());
            let refs = v
                .into_iter()
                .filter_map(|(p, l, c, t)| {
                    project_path(&canon_root, p).map(|path| Loc { path, line: l, col: c, text: t })
                })
                .collect();
            done("ok", Some(kind), refs, None)
        }
        Err((status, kind, detail)) => done(status, kind, vec![], Some(detail)),
    }
}

/// The edits to make, per file.
type FileEdits = Vec<(PathBuf, Vec<TextEdit>)>;

/// One text change from a language server: 1-based lines, 1-based UTF-16 columns.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct TextEdit {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RenameAnswer {
    /// ok | loading | unsupported | error (the server refused: `detail` says why)
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// Per file (relative to the checkout), its edits.
    pub edits: Vec<(String, Vec<TextEdit>)>,
    pub ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The edits that rename `name`, defined at `line` of `file`, to `new_name`, everywhere the
/// language server finds it. Nothing is written.
pub fn rename(
    hub: &SharedHub,
    root: &Path,
    file: &str,
    line: usize,
    name: &str,
    new_name: &str,
    wait: Duration,
) -> RenameAnswer {
    let t0 = Instant::now();
    let done = |status: &str, server: Option<Kind>, edits: Vec<(String, Vec<TextEdit>)>, detail: Option<String>| {
        RenameAnswer {
            status: status.into(),
            server: server.map(|k| k.name().to_string()),
            edits,
            ms: t0.elapsed().as_millis() as u64,
            detail,
        }
    };
    let Some(col) = column_of(&root.join(file), line, name) else {
        return done("error", Kind::for_path(file), vec![], Some(format!("`{name}` isn't on line {line} of {file}")));
    };
    let new = new_name.to_string();
    match with_server(hub, root, file, wait, move |srv, full, left| srv.rename(full, line, col, &new, left)) {
        Ok((kind, Ok(v))) => {
            let canon_root = root.canonicalize().unwrap_or(root.to_path_buf());
            let mut edits: Vec<(String, Vec<TextEdit>)> = Vec::new();
            for (p, es) in v {
                let Some(rel) = project_path(&canon_root, p.clone()) else {
                    return done(
                        "error",
                        Some(kind),
                        vec![],
                        Some(format!("the rename would change `{}`, outside the project", p.display())),
                    );
                };
                edits.push((rel, es));
            }
            edits.sort_by(|a, b| a.0.cmp(&b.0));
            done("ok", Some(kind), edits, None)
        }
        Ok((kind, Err(refused))) => done("error", Some(kind), vec![], Some(refused)),
        Err((status, kind, detail)) => done(status, kind, vec![], Some(detail)),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_server_given_up_while_it_starts_ends() {
        let mut child = Command::new("sleep").arg("60").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (pid, stdin) = (child.id(), child.stdin.take().unwrap());
        let rx = reader(child.stdout.take().unwrap());
        // As when `initialize` fails, or its slot was given to another meanwhile.
        drop(Server { child, stdin, rx, seq: 0, kind: Kind::Ty, opened: Default::default() });
        let pid = i32::try_from(pid).unwrap();
        // SAFETY: signal 0 only asks whether the process is there.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "it still runs");
    }
}
