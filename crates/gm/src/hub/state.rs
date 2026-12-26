//! In-memory hub state: nodes, jobs, logs, and the event bus.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, mpsc};

use super::projects::Project;
use crate::protocol::{HubMsg, Metrics, NodeHello};
use crate::sysdetect::{now_ms, slug};

const MAX_LOG_LINES: usize = 5000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub status: String,
    pub hostname: String,
    pub os: String,
    pub arch: String,
    pub cpus: u32,
    pub mem_total_mb: u64,
    pub cpu_usage: f32,
    pub mem_used_mb: u64,
    pub load: f64,
    pub disk_total_mb: u64,
    pub disk_used_mb: u64,
    pub gittem_used_mb: u64,
    /// Gittem's own processes: percent of the machine's CPU, and memory. None: not reported (yet).
    #[serde(default)]
    pub gittem_cpu: Option<f32>,
    #[serde(default)]
    pub gittem_mem_mb: Option<u64>,
    pub tools: Vec<String>,
    pub agents: Vec<String>,
    pub workdir: Option<String>,
    pub version: String,
    pub connected_at: u64,
    pub last_seen: u64,
    pub running_jobs: usize,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub caps: Vec<String>,
    /// Recent heartbeats, oldest first (one every 2 s, last ~3 min): CPU and memory in percent,
    /// for the sparklines on node cards.
    #[serde(default)]
    pub cpu_history: Vec<f32>,
    #[serde(default)]
    pub mem_history: Vec<f32>,
    /// The hub runs on this machine. It reports it, also when no `gm node` runs there.
    #[serde(default)]
    pub hub: bool,
    /// Takes jobs: a `gm node` is connected.
    #[serde(default)]
    pub runs_jobs: bool,
}

impl NodeView {
    /// A machine that just connected. One that was away for a moment keeps its usage graph.
    fn of(id: String, hello: NodeHello, old: Option<&NodeView>, now: u64) -> NodeView {
        let recent = old.filter(|o| now.saturating_sub(o.last_seen) < 60_000);
        let (cpu_history, mem_history) =
            recent.map(|n| (n.cpu_history.clone(), n.mem_history.clone())).unwrap_or_default();
        NodeView {
            id,
            name: hello.name,
            kind: hello.kind,
            status: "online".into(),
            hostname: hello.hostname,
            os: hello.os,
            arch: hello.arch,
            cpus: hello.cpus,
            mem_total_mb: hello.mem_total_mb,
            cpu_usage: 0.0,
            mem_used_mb: 0,
            load: 0.0,
            disk_total_mb: 0,
            disk_used_mb: 0,
            gittem_used_mb: 0,
            gittem_cpu: None,
            gittem_mem_mb: None,
            tools: hello.tools,
            agents: hello.agents,
            workdir: hello.workdir,
            version: hello.version,
            connected_at: now,
            last_seen: now,
            running_jobs: 0,
            labels: hello.labels,
            caps: hello.caps,
            cpu_history,
            mem_history,
            hub: false,
            runs_jobs: false,
        }
    }
}

/// Heartbeats kept per node for the usage sparklines.
const USAGE_HISTORY: usize = 90;

fn push_sample(h: &mut Vec<f32>, v: f32) {
    if h.len() >= USAGE_HISTORY {
        h.drain(..h.len() + 1 - USAGE_HISTORY);
    }
    h.push((v.clamp(0.0, 100.0) * 10.0).round() / 10.0);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobView {
    pub id: String,
    pub command: String,
    pub node_id: String,
    pub node_name: String,
    pub placement: String,
    pub placement_reason: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub sync: bool,
    pub log_lines: usize,
    /// Project the job runs in (None on hubs without projects).
    pub project: Option<String>,
    pub project_name: Option<String>,
    /// The agent that asked for it (None: a person, from the GUI or CLI).
    #[serde(default)]
    pub agent: Option<String>,
    /// Secrets stage the command runs with, if any.
    #[serde(default)]
    pub stage: Option<String>,
    /// For an affected-tests job: what the change selected.
    #[serde(skip_serializing_if = "Option::is_none", skip_deserializing)]
    pub selection: Option<crate::impact::Selection>,
}

/// Who a job is for and with which secrets.
#[derive(Debug, Clone, Default)]
pub struct JobWho {
    /// The agent that asked (None: a person).
    pub agent: Option<String>,
    pub stage: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogLine {
    pub seq: usize,
    pub stream: String,
    pub text: String,
    pub ts: u64,
}

pub struct NodeEntry {
    pub view: NodeView,
    pub tx: Option<mpsc::UnboundedSender<HubMsg>>,
    /// Increments on each connection so a stale socket can't mark a newer one offline.
    pub conn: u64,
}

pub struct JobEntry {
    pub view: JobView,
    pub logs: Vec<LogLine>,
    pub seq: usize,
}

#[derive(Serialize, Deserialize, Default)]
struct SavedState {
    nodes: Vec<NodeView>,
    jobs: Vec<SavedJob>,
}

#[derive(Serialize, Deserialize)]
struct SavedJob {
    view: JobView,
    logs: Vec<LogLine>,
}

#[derive(Default)]
pub struct State {
    pub nodes: HashMap<String, NodeEntry>,
    pub jobs: HashMap<String, JobEntry>,
    pub job_order: Vec<String>,
    conn_counter: u64,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub name: &'static str,
    pub data: Value,
}

pub struct Hub {
    pub name: String,
    pub token: String,
    pub started_at: u64,
    pub state: Mutex<State>,
    pub projects: RwLock<Vec<Arc<Project>>>,
    /// Set by `--repo`; otherwise the first project is the default.
    pub default_project: RwLock<Option<String>>,
    pub projects_file: Option<PathBuf>,
    pub events: broadcast::Sender<Event>,
    /// Content-addressed manifests for incremental node sync.
    pub sync: crate::sync::SyncCache,
    /// Dependency inventories and registry facts per project.
    pub deps: super::deps::DepsCache,
    /// Live component galleries (one Vite per app), stopped with the hub.
    pub previews: super::design::Previews,
    /// Pull requests, CI runs, issues and boards from each project's forge (GitHub), cached.
    pub forge: crate::forge::ForgeCache,
    /// The project's issues and pull requests, to find those like a text.
    pub similar: super::similar::Similar,
    /// Worktrees per project, kept current by the watcher.
    pub worktrees: Mutex<HashMap<String, Vec<super::worktrees::Worktree>>>,
    /// Predicted conflicts between in-flight work, per project.
    pub conflicts: Mutex<HashMap<String, Arc<super::conflicts::ConflictReport>>>,
    /// Agents' watches and the events that woke them.
    pub watches: super::watches::Watches,
    /// Daily context-quality snapshots per project.
    pub context_history: super::context_quality::History,
    /// Teammates' hubs, the shared board, messages and leases.
    pub team: super::team::Team,
    /// Build outputs and tool caches, shared with teammates.
    pub cache: super::cache::Cache,
    pub diag: super::diag::Diags,
    pub lsp: super::lsp::Servers,
    /// Room in memory for the two above.
    pub room: super::helpers::Room,
    pub cov: super::cov::Cov,
    /// Local services (`gittem.toml`) this hub started.
    pub procs: super::procs::Procs,
    /// Agents a person started in worktrees from the GUI.
    pub agents: super::agents::Agents,
    /// What agents are told at each moment of their sessions, and the ledger of it.
    pub context: super::context::Engine,
    /// What agents did outside their repositories, with how to undo it.
    pub effects: crate::effects::Store,
    /// What this machine runs for agents (a container engine and the like), and who uses it.
    pub resources: crate::resources::Manager,
    /// What needs the person, and what they did about it.
    pub inbox: super::inbox::Inbox,
    /// What agents and people report about gittem, and which kinds of context help.
    pub feedback: super::feedback::Feedback,
    /// Keys for agents elsewhere that read code over MCP.
    pub keys: super::keys::Keys,
    /// Events that call an extension's tool.
    pub hooks: super::ext_hooks::Hooks,
    /// The extensions that run.
    pub extensions: crate::ext::Pool,
    /// Whether anyone looks, for work only worth doing then.
    pub usage: super::usage::Usage,
    /// Keeps the hub to the memory it may take.
    pub memory: Arc<super::memory::Memory>,
}

pub type SharedHub = Arc<Hub>;

impl Hub {
    pub fn new(name: String, token: String, projects_file: Option<PathBuf>) -> SharedHub {
        let (events, _) = broadcast::channel(4096);
        Arc::new(Hub {
            name,
            token,
            started_at: now_ms(),
            state: Mutex::new(State::default()),
            projects: RwLock::new(Vec::new()),
            default_project: RwLock::new(None),
            events,
            sync: Default::default(),
            deps: Default::default(),
            previews: Default::default(),
            forge: crate::forge::ForgeCache::new(),
            similar: Default::default(),
            worktrees: Default::default(),
            conflicts: Default::default(),
            watches: super::watches::Watches::new(projects_file.as_ref().map(|p| p.with_file_name("hub-watches.json"))),
            context_history: super::context_quality::History::new(
                projects_file.as_ref().map(|p| p.with_file_name("hub-context-history.json")),
            ),
            team: super::team::Team::load(),
            cache: super::cache::Cache::new(),
            diag: Default::default(),
            lsp: Default::default(),
            room: Default::default(),
            cov: Default::default(),
            procs: Default::default(),
            agents: Default::default(),
            context: Default::default(),
            hooks: Default::default(),
            extensions: Default::default(),
            usage: Default::default(),
            memory: Default::default(),
            effects: crate::effects::Store::open(projects_file.as_ref().map(|p| p.with_file_name("hub-effects.json"))),
            inbox: super::inbox::Inbox::open(projects_file.as_ref().map(|p| p.with_file_name("hub-inbox.json"))),
            keys: super::keys::Keys::open(projects_file.as_ref().map(|p| p.with_file_name("hub-mcp-keys.json"))),
            feedback: super::feedback::Feedback::open(
                projects_file.as_ref().map(|p| p.with_file_name("hub-feedback.json")),
            ),
            resources: crate::resources::Manager::open(
                projects_file
                    .as_ref()
                    .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
                    .unwrap_or_else(crate::sysdetect::gittem_dir),
            ),
            projects_file,
        })
    }

    /// Where nodes and recent jobs are kept between hub restarts (next to hub-projects.json).
    fn state_file(&self) -> Option<PathBuf> {
        self.projects_file.as_ref().map(|p| p.with_file_name("hub-state.json"))
    }

    /// Restore known nodes (offline until they reconnect, which takes a few seconds) and recent
    /// jobs with their logs, so a hub restart doesn't empty the GUI.
    pub fn load_state(&self) {
        let Some(path) = self.state_file() else { return };
        let Ok(text) = std::fs::read_to_string(&path) else { return };
        let Ok(saved) = serde_json::from_str::<SavedState>(&text) else { return };
        let mut st = self.state.lock().unwrap();
        for mut v in saved.nodes {
            v.status = "offline".into();
            v.running_jobs = 0;
            v.runs_jobs = false;
            st.nodes.entry(v.id.clone()).or_insert(NodeEntry { view: v, tx: None, conn: 0 });
        }
        for mut j in saved.jobs {
            if matches!(j.view.status.as_str(), "running" | "queued") {
                // The hub went away mid-run: its result never arrived.
                j.view.status = "failed".into();
                j.view.finished_at = j.view.finished_at.or(Some(now_ms()));
                let seq = j.logs.len();
                j.logs.push(LogLine {
                    seq,
                    stream: "system".into(),
                    text: "hub restarted; the job's result was lost".into(),
                    ts: now_ms(),
                });
            }
            j.view.log_lines = j.logs.len();
            let id = j.view.id.clone();
            if !st.jobs.contains_key(&id) {
                st.job_order.push(id.clone());
                let seq = j.logs.len();
                st.jobs.insert(id, JobEntry { view: j.view, logs: j.logs, seq });
            }
        }
    }

    /// Save nodes and the last jobs (called on connects, disconnects and finished jobs, not on heartbeats).
    pub fn save_state(&self) {
        const KEEP_JOBS: usize = 100;
        const KEEP_LINES: usize = 500;
        let Some(path) = self.state_file() else { return };
        let saved = {
            let st = self.state.lock().unwrap();
            SavedState {
                nodes: st.nodes.values().map(|n| n.view.clone()).collect(),
                jobs: st
                    .job_order
                    .iter()
                    .rev()
                    .take(KEEP_JOBS)
                    .rev()
                    .filter_map(|id| st.jobs.get(id))
                    .map(|j| SavedJob {
                        view: j.view.clone(),
                        logs: j.logs[j.logs.len().saturating_sub(KEEP_LINES)..].to_vec(),
                    })
                    .collect(),
            }
        };
        match serde_json::to_string(&saved) {
            Ok(text) => crate::files::save(&path, text),
            Err(e) => tracing::warn!("couldn't save the hub's state: {e}"),
        }
    }

    // ---- worktrees ----

    pub fn worktrees(&self, project: &str) -> Vec<super::worktrees::Worktree> {
        let mut v = self.worktrees.lock().unwrap().get(project).cloned().unwrap_or_default();
        // Main checkout first, then what was touched most recently.
        v.sort_by_key(|w| (!w.main, std::cmp::Reverse(w.last_activity.unwrap_or(w.head_time))));
        v
    }

    pub fn has_worktree(&self, project: &str, path: &std::path::Path) -> bool {
        let p = path.to_string_lossy();
        self.worktrees.lock().unwrap().get(project).is_some_and(|v| v.iter().any(|w| w.path == p))
    }

    pub fn conflicts_for(&self, project: &str) -> Option<Arc<super::conflicts::ConflictReport>> {
        self.conflicts.lock().unwrap().get(project).cloned()
    }

    pub fn set_conflicts(&self, project: &str, rep: super::conflicts::ConflictReport) {
        let summary = serde_json::json!({
            "project": project,
            "work": rep.work.len(),
            "overlaps": rep.overlaps.len(),
            "high": rep.overlaps.iter().filter(|o| o.risk == "high").count(),
            "base_conflicts": rep.work.iter().filter(|w| !w.base_conflicts.is_empty()).count(),
        });
        self.conflicts.lock().unwrap().insert(project.to_string(), Arc::new(rep));
        self.emit("conflicts", &summary);
    }

    pub fn upsert_worktree(&self, project: &str, w: super::worktrees::Worktree) {
        let new = {
            let mut all = self.worktrees.lock().unwrap();
            let v = all.entry(project.to_string()).or_default();
            match v.iter_mut().find(|x| x.path == w.path) {
                Some(x) => {
                    *x = w.clone();
                    false
                }
                None => {
                    v.push(w.clone());
                    true
                }
            }
        };
        if new {
            self.hooks.worktree_seen(project, &w, self.started_at);
        }
        self.emit("worktree", &serde_json::json!({ "project": project, "worktree": w }));
    }

    pub fn retain_worktrees(&self, project: &str, keep: &std::collections::HashSet<PathBuf>) {
        let removed: Vec<String> = {
            let mut all = self.worktrees.lock().unwrap();
            let Some(v) = all.get_mut(project) else { return };
            let gone = v.iter().filter(|w| !keep.contains(&PathBuf::from(&w.path))).map(|w| w.path.clone()).collect();
            v.retain(|w| keep.contains(&PathBuf::from(&w.path)));
            gone
        };
        for path in removed {
            self.hooks.worktree_gone(project, &path);
            self.emit("worktree_removed", &serde_json::json!({ "project": project, "path": path }));
        }
    }

    /// Re-attach pull requests (they change on GitHub, not on disk); announce rows whose PR changed.
    pub fn relink_prs(&self, project: &str, pulls: &[crate::forge::ChangeRequest]) {
        let changed: Vec<super::worktrees::Worktree> = {
            let mut all = self.worktrees.lock().unwrap();
            let Some(v) = all.get_mut(project) else { return };
            let before: Vec<Option<(u64, String, String)>> =
                v.iter().map(|w| w.pr.as_ref().map(|p| (p.number, p.state.clone(), p.checks.clone()))).collect();
            super::worktrees::link_prs(v, pulls);
            v.iter()
                .zip(before)
                .filter(|(w, b)| w.pr.as_ref().map(|p| (p.number, p.state.clone(), p.checks.clone())) != *b)
                .map(|(w, _)| w.clone())
                .collect()
        };
        for w in changed {
            self.emit("worktree", &serde_json::json!({ "project": project, "worktree": w }));
        }
    }

    /// Worktrees whose last write is older than `window` stop being active (no git needed).
    pub fn sweep_active(&self, window: u64) {
        let now = now_ms();
        let mut changed = Vec::new();
        {
            let mut all = self.worktrees.lock().unwrap();
            for (project, v) in all.iter_mut() {
                for w in v.iter_mut() {
                    let active = w.last_activity.is_some_and(|t| now.saturating_sub(t) < window);
                    if active != w.active {
                        w.active = active;
                        changed.push((project.clone(), w.clone()));
                    }
                }
            }
        }
        for (project, w) in changed {
            self.emit("worktree", &serde_json::json!({ "project": project, "worktree": w }));
        }
    }

    pub fn emit<T: Serialize>(&self, name: &'static str, data: &T) {
        let _ = self.events.send(Event { name, data: serde_json::to_value(data).unwrap_or(Value::Null) });
    }

    // ---- nodes ----

    pub fn node_connected(&self, mut hello: NodeHello, tx: mpsc::UnboundedSender<HubMsg>) -> (String, u64) {
        let now = now_ms();
        let mut st = self.state.lock().unwrap();
        // Two nodes on one machine (say, one per checkout) share a hostname: tell them apart by
        // their working folder instead of letting each connection replace the other.
        let mut id = slug(&hello.name);
        let clash =
            |st: &State, id: &str| st.nodes.get(id).is_some_and(|n| n.tx.is_some() && n.view.workdir != hello.workdir);
        if (clash(&st, &id)
            || st.nodes.get(&id).is_some_and(|n| {
                n.view.workdir.is_some() && n.view.workdir != hello.workdir && hello.workdir.is_some()
            }))
            && let Some(dir) = hello
                .workdir
                .as_deref()
                .and_then(|w| std::path::Path::new(w).file_name())
                .map(|f| f.to_string_lossy().to_string())
        {
            id = slug(&format!("{}-{dir}", hello.name));
            hello.name = format!("{} · {dir}", hello.name);
        }
        st.conn_counter += 1;
        let conn = st.conn_counter;
        let running = st.jobs.values().filter(|j| j.view.node_id == id && j.view.status == "running").count();
        let old = st.nodes.get(&id).map(|n| &n.view);
        let hub = old.is_some_and(|n| n.hub && n.hostname == hello.hostname);
        let view =
            NodeView { hub, runs_jobs: true, running_jobs: running, ..NodeView::of(id.clone(), hello, old, now) };
        st.nodes.insert(id.clone(), NodeEntry { view: view.clone(), tx: Some(tx), conn });
        drop(st);
        self.emit("node", &view);
        self.save_state();
        (id, conn)
    }

    /// A sample of the machine the hub runs on. A `gm node` connected under the machine's name
    /// (the default) reports it instead, and takes its jobs.
    pub fn own_machine(&self, hello: &NodeHello, m: Metrics) {
        let id = slug(&hello.name);
        let mut st = self.state.lock().unwrap();
        let old = st.nodes.get(&id);
        if old.is_some_and(|n| n.tx.is_some()) {
            return;
        }
        let known = old.is_some_and(|n| n.view.hub && n.view.status == "online" && !n.view.runs_jobs);
        if !known {
            let old = old.map(|n| &n.view);
            // The folder a node there worked in tells nodes with the same name apart.
            let workdir = old.and_then(|n| n.workdir.clone());
            let view = NodeView { hub: true, workdir, ..NodeView::of(id.clone(), hello.clone(), old, now_ms()) };
            let conn = st.nodes.get(&id).map_or(0, |n| n.conn);
            st.nodes.insert(id.clone(), NodeEntry { view, tx: None, conn });
        }
        drop(st);
        self.node_heartbeat(&id, m);
        if !known {
            self.save_state();
        }
    }

    /// Forget a node that is offline. One that connects again is back.
    pub fn remove_node(&self, id: &str) -> Result<NodeView, String> {
        let mut st = self.state.lock().unwrap();
        let n = st.nodes.get(id).ok_or_else(|| format!("unknown node `{id}`"))?;
        if n.view.status == "online" {
            return Err(format!("node `{}` is online: stop its gm node first", n.view.name));
        }
        let view = st.nodes.remove(id).unwrap().view;
        drop(st);
        self.emit("node_removed", &serde_json::json!({ "id": id }));
        self.save_state();
        Ok(view)
    }

    pub fn node_heartbeat(&self, id: &str, m: Metrics) {
        let mut st = self.state.lock().unwrap();
        if let Some(n) = st.nodes.get_mut(id) {
            n.view.cpu_usage = m.cpu_usage;
            n.view.mem_used_mb = m.mem_used_mb;
            push_sample(&mut n.view.cpu_history, m.cpu_usage);
            let mem_pct = m.mem_used_mb as f32 * 100.0 / n.view.mem_total_mb.max(1) as f32;
            push_sample(&mut n.view.mem_history, mem_pct);
            n.view.load = m.load;
            n.view.disk_total_mb = m.disk_total_mb;
            n.view.disk_used_mb = m.disk_used_mb;
            n.view.gittem_used_mb = m.gittem_used_mb;
            n.view.gittem_cpu = m.gittem_cpu.map(|c| (c * 100.0).round() / 100.0);
            n.view.gittem_mem_mb = m.gittem_mem_mb;
            n.view.last_seen = now_ms();
            let v = n.view.clone();
            drop(st);
            self.emit("node", &v);
        }
    }

    pub fn node_disconnected(&self, id: &str, conn: u64) {
        let mut st = self.state.lock().unwrap();
        let Some(n) = st.nodes.get_mut(id) else { return };
        if n.conn != conn {
            return; // a newer connection replaced this one
        }
        n.tx = None;
        n.view.status = "offline".into();
        n.view.runs_jobs = false;
        n.view.running_jobs = 0;
        let v = n.view.clone();
        let orphaned: Vec<String> = st
            .jobs
            .values()
            .filter(|j| j.view.node_id == id && matches!(j.view.status.as_str(), "running" | "queued"))
            .map(|j| j.view.id.clone())
            .collect();
        drop(st);
        self.emit("node", &v);
        self.save_state();
        for job_id in orphaned {
            self.job_log(&job_id, "system", "node went offline; job marked failed");
            self.job_finished(&job_id, None, false);
        }
    }

    pub fn nodes(&self) -> Vec<NodeView> {
        let st = self.state.lock().unwrap();
        let mut v: Vec<NodeView> = st.nodes.values().map(|n| n.view.clone()).collect();
        v.sort_by(|a, b| (a.status != "online", &a.name).cmp(&(b.status != "online", &b.name)));
        v
    }

    // ---- placement ----

    /// Pick a node for `command` following the default placement policy:
    /// always-on owned machines first, then cloud, laptops last. Among equals, a node whose
    /// workdir is the project's checkout wins (no snapshot sync needed).
    pub fn place(&self, command: &str, checkout: Option<&str>, secrets: bool) -> Result<(String, String), String> {
        let st = self.state.lock().unwrap();
        let first = command.split_whitespace().next().unwrap_or("");
        let needed = match first {
            "python" | "python3" | "pip" | "pytest" => Some("python3"),
            "cargo" | "rustc" | "node" | "pnpm" | "npm" | "bun" | "uv" | "go" | "docker" | "git" => Some(first),
            _ => None,
        };
        let mut cands: Vec<&NodeView> = st
            .nodes
            .values()
            .filter(|n| n.tx.is_some())
            .map(|n| &n.view)
            .filter(|n| needed.map(|t| n.tools.iter().any(|x| x == t)).unwrap_or(true))
            // Repo snapshots carry no .git, so git commands need a real checkout of the project.
            .filter(|n| {
                needed != Some("git")
                    || checkout.map(|c| n.workdir.as_deref() == Some(c)).unwrap_or(n.workdir.is_some())
            })
            // An agent's job or one with secrets needs a node that applies the rules to it.
            .filter(|n| !secrets || n.caps.iter().any(|c| c == crate::protocol::CAP_JOB_SECRETS))
            .collect();
        if cands.is_empty() {
            if secrets {
                return Err(
                    "no online node can apply agent rules or secrets to jobs: restart a node with the current gm"
                        .into(),
                );
            }
            return Err(match needed {
                Some("git") if checkout.is_some() => {
                    "git needs a checkout of this project: no online node runs with --workdir set to it".into()
                }
                Some(t) => format!("no online node has `{t}`"),
                None => "no nodes online".into(),
            });
        }
        let has_checkout = |n: &NodeView| checkout.is_some() && n.workdir.as_deref() == checkout;
        let rank = |k: &str| match k {
            "desktop" | "server" => 0,
            "cloud" => 1,
            _ => 2,
        };
        cands.sort_by(|a, b| {
            (rank(&a.kind), !has_checkout(a), a.running_jobs, (a.cpu_usage * 10.0) as i64).cmp(&(
                rank(&b.kind),
                !has_checkout(b),
                b.running_jobs,
                (b.cpu_usage * 10.0) as i64,
            ))
        });
        let n = cands[0];
        let why_kind = match rank(&n.kind) {
            0 => "always-on machine you own (preferred)",
            1 => "cloud node (no idle owned machine)",
            _ => "laptop (no other node available)",
        };
        let busy = if n.running_jobs == 0 { "idle".to_string() } else { format!("{} jobs running", n.running_jobs) };
        let tool = needed.map(|t| format!(", has `{t}`")).unwrap_or_default();
        let co = if has_checkout(n) { ", has a checkout" } else { "" };
        Ok((n.id.clone(), format!("auto: {} is {why_kind}, {busy}{tool}{co}", n.name)))
    }

    // ---- jobs ----

    pub fn create_job(
        &self,
        command: String,
        node: &str,
        sync: Option<bool>,
        project: Option<&str>,
        selection: Option<crate::impact::Selection>,
        who: JobWho,
    ) -> Result<JobView, String> {
        let project = match self.project(project) {
            Ok(p) => Some(p),
            Err(super::projects::ProjectError::NoProjects) if project.is_none() => None,
            Err(e) => return Err(e.to_string()),
        };
        let checkout = project.as_ref().map(|p| p.path.display().to_string());
        let (node_id, placement, reason) = if node == "auto" || node.is_empty() {
            let (id, reason) = self.place(&command, checkout.as_deref(), who.agent.is_some() || who.stage.is_some())?;
            (id, "auto", reason)
        } else {
            (node.to_string(), "manual", "manual: chosen by user".to_string())
        };
        let mut st = self.state.lock().unwrap();
        let entry = st.nodes.get_mut(&node_id).ok_or_else(|| format!("unknown node `{node_id}`"))?;
        let tx = entry.tx.clone().ok_or_else(|| match entry.view.hub && entry.view.status == "online" {
            true => format!("`{}` runs the hub and takes no jobs: start `gm node` on it", entry.view.name),
            false => format!("node `{}` is offline", entry.view.name),
        })?;
        // An older node would run an agent's job as a person's: refuse rather than guess.
        if (who.agent.is_some() || who.stage.is_some())
            && !entry.view.caps.iter().any(|c| c == crate::protocol::CAP_JOB_SECRETS)
        {
            return Err(format!(
                "node `{}` runs an older gm that can't apply agent rules or secrets to jobs: restart it with the current gm",
                entry.view.name
            ));
        }
        // Run in the node's checkout only if it is this project's checkout; otherwise sync a snapshot.
        let in_checkout = match &checkout {
            Some(c) => entry.view.workdir.as_deref() == Some(c.as_str()),
            None => entry.view.workdir.is_some(),
        };
        let sync = !in_checkout || sync.unwrap_or(false);
        entry.view.running_jobs += 1;
        let node_view = entry.view.clone();
        let job = JobView {
            id: format!("job-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
            command: command.clone(),
            node_id: node_id.clone(),
            node_name: node_view.name.clone(),
            placement: placement.into(),
            placement_reason: reason,
            status: "queued".into(),
            exit_code: None,
            created_at: now_ms(),
            started_at: None,
            finished_at: None,
            sync,
            log_lines: 0,
            project: project.as_ref().map(|p| p.id.clone()),
            project_name: project.as_ref().map(|p| p.name.clone()),
            agent: who.agent,
            stage: who.stage,
            selection,
        };
        st.jobs.insert(job.id.clone(), JobEntry { view: job.clone(), logs: Vec::new(), seq: 0 });
        st.job_order.push(job.id.clone());
        drop(st);
        let repo = project.as_ref().map(|p| crate::parse_cache::repo_id(&p.path));
        let _ = tx.send(HubMsg::RunJob {
            job_id: job.id.clone(),
            command,
            sync,
            project: job.project.clone(),
            agent: job.agent.clone(),
            stage: job.stage.clone(),
            repo,
        });
        self.emit("job", &job);
        self.emit("node", &node_view);
        self.job_log(&job.id, "system", &format!("{} → {}", job.placement_reason, job.node_name));
        Ok(job)
    }

    pub fn job_started(&self, job_id: &str) {
        let mut st = self.state.lock().unwrap();
        if let Some(j) = st.jobs.get_mut(job_id) {
            j.view.status = "running".into();
            j.view.started_at = Some(now_ms());
            let v = j.view.clone();
            drop(st);
            self.emit("job", &v);
        }
    }

    pub fn job_log(&self, job_id: &str, stream: &str, text: &str) {
        let mut st = self.state.lock().unwrap();
        let Some(j) = st.jobs.get_mut(job_id) else { return };
        j.seq += 1;
        let line = LogLine { seq: j.seq, stream: stream.into(), text: text.into(), ts: now_ms() };
        j.logs.push(line.clone());
        if j.logs.len() > MAX_LOG_LINES {
            let excess = j.logs.len() - MAX_LOG_LINES;
            j.logs.drain(..excess);
        }
        j.view.log_lines = j.seq;
        drop(st);
        self.emit("job_log", &serde_json::json!({ "job_id": job_id, "line": line }));
    }

    pub fn job_finished(&self, job_id: &str, exit_code: Option<i32>, cancelled: bool) {
        let mut st = self.state.lock().unwrap();
        let Some(j) = st.jobs.get_mut(job_id) else { return };
        if matches!(j.view.status.as_str(), "succeeded" | "failed" | "cancelled") {
            return;
        }
        j.view.status = if cancelled {
            "cancelled"
        } else if exit_code == Some(0) {
            "succeeded"
        } else {
            "failed"
        }
        .into();
        j.view.exit_code = exit_code;
        j.view.finished_at = Some(now_ms());
        let v = j.view.clone();
        let node = st.nodes.get_mut(&v.node_id).map(|n| {
            n.view.running_jobs = n.view.running_jobs.saturating_sub(1);
            n.view.clone()
        });
        drop(st);
        self.emit("job", &v);
        super::watches::job_finished(self, &v);
        if let Some(n) = node {
            self.emit("node", &n);
        }
        self.save_state();
    }

    pub fn cancel_job(&self, job_id: &str) -> Option<JobView> {
        let st = self.state.lock().unwrap();
        let j = st.jobs.get(job_id)?;
        let v = j.view.clone();
        if let Some(tx) = st.nodes.get(&v.node_id).and_then(|n| n.tx.clone()) {
            let _ = tx.send(HubMsg::CancelJob { job_id: job_id.into() });
        }
        Some(v)
    }

    pub fn jobs(&self) -> Vec<JobView> {
        let st = self.state.lock().unwrap();
        st.job_order.iter().rev().filter_map(|id| st.jobs.get(id).map(|j| j.view.clone())).collect()
    }

    pub fn job(&self, id: &str) -> Option<(JobView, Vec<LogLine>)> {
        let st = self.state.lock().unwrap();
        st.jobs.get(id).map(|j| (j.view.clone(), j.logs.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(gittem_mem_mb: u64) -> Metrics {
        Metrics {
            cpu_usage: 20.0,
            mem_used_mb: 512,
            load: 1.0,
            disk_total_mb: 10,
            disk_used_mb: 5,
            gittem_used_mb: 1,
            gittem_cpu: Some(0.456),
            gittem_mem_mb: Some(gittem_mem_mb),
        }
    }

    #[test]
    fn the_hubs_own_machine_is_a_node_without_jobs() {
        let hub = Hub::new("t".into(), "t".into(), None);
        let hello = crate::machine::hello("studio".into(), Some("desktop".into()), None, Vec::new());
        let one = |hub: &Hub| {
            let v = hub.nodes();
            assert_eq!(v.len(), 1);
            v.into_iter().next().unwrap()
        };
        hub.own_machine(&hello, metrics(300));
        hub.own_machine(&hello, metrics(301));
        let n = one(&hub);
        assert!(n.hub && !n.runs_jobs && n.status == "online" && n.cpu_history.len() == 2);
        assert_eq!((n.gittem_mem_mb, n.gittem_cpu), (Some(301), Some(0.46)));
        assert!(hub.place("ls", None, false).is_err());
        let run = |hub: &Hub| hub.create_job("ls".into(), "studio", None, None, None, JobWho::default());
        assert!(run(&hub).unwrap_err().contains("start `gm node`"));
        assert!(hub.remove_node("studio").unwrap_err().contains("online"));

        // A node on the same machine takes over, and the hub's own samples stop counting.
        let (tx, _rx) = mpsc::unbounded_channel();
        let (id, conn) = hub.node_connected(hello.clone(), tx);
        hub.own_machine(&hello, metrics(999));
        let n = one(&hub);
        assert!(id == "studio" && n.hub && n.runs_jobs && n.gittem_mem_mb.is_none() && n.cpu_history.len() == 2);
        assert!(run(&hub).is_ok());
        hub.node_disconnected(&id, conn);
        assert_eq!(one(&hub).status, "offline");
        hub.own_machine(&hello, metrics(302));
        let n = one(&hub);
        assert!(n.status == "online" && !n.runs_jobs && n.gittem_mem_mb == Some(302));
    }

    #[test]
    fn a_node_that_is_gone_can_be_removed() {
        let hub = Hub::new("t".into(), "t".into(), None);
        let (tx, _rx) = mpsc::unbounded_channel();
        let hello = crate::machine::hello("old-box".into(), Some("server".into()), None, Vec::new());
        let (id, conn) = hub.node_connected(hello, tx);
        assert!(hub.remove_node(&id).is_err());
        hub.node_disconnected(&id, conn);
        assert_eq!(hub.remove_node(&id).unwrap().name, "old-box");
        assert!(hub.nodes().is_empty() && hub.remove_node(&id).unwrap_err().contains("unknown"));
    }
}
