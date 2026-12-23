//! `gm node`: connect this machine to a hub, report presence and run jobs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{Request, header::AUTHORIZATION};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::protocol::{HubMsg, Metrics, NodeHello, NodeMsg};
use crate::sysdetect;

pub struct NodeArgs {
    pub hub: String,
    pub token: String,
    pub name: Option<String>,
    pub kind: Option<String>,
    pub workdir: Option<PathBuf>,
    pub labels: Vec<String>,
}

type Cancels = Arc<Mutex<HashMap<String, oneshot::Sender<()>>>>;

pub async fn run(args: NodeArgs) -> anyhow::Result<()> {
    crate::secrets::clear_stale_agent_marks();
    let hub = args.hub.trim_end_matches('/').to_string();
    let name = args.name.unwrap_or_else(|| sysdetect::slug(&sysdetect::host_name()));
    let workdir = match args.workdir {
        Some(p) => Some(p.canonicalize()?),
        None => None,
    };
    let mut sys = sysinfo::System::new()?;
    sys.refresh_memory();
    let hello = NodeHello {
        name: name.clone(),
        kind: args.kind.unwrap_or_else(sysdetect::guess_kind),
        hostname: sysdetect::host_name(),
        os: sysdetect::os_name(),
        arch: std::env::consts::ARCH.into(),
        cpus: std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1),
        mem_total_mb: sys.total_memory() / 1024 / 1024,
        tools: sysdetect::detect(sysdetect::TOOLS),
        agents: sysdetect::detect(sysdetect::AGENTS),
        workdir: workdir.as_ref().map(|p| p.display().to_string()),
        version: crate::VERSION.into(),
        labels: args.labels,
        caps: vec![crate::protocol::CAP_JOB_SECRETS.into()],
    };
    let request = connect_request(&hub, &args.token)?;
    let ctx = Ctx {
        hub_http: hub.clone(),
        token: args.token.clone(),
        workdir,
        data_dir: sysdetect::gittem_dir().join("node").join(&name),
        cancels: Arc::new(Mutex::new(HashMap::new())),
    };
    let ctx = Arc::new(ctx);

    let mut backoff = 1;
    loop {
        match session(request.clone(), &hello, ctx.clone()).await {
            Ok(()) => {
                println!("disconnected from hub, reconnecting…");
                backoff = 1;
            }
            Err(e) => println!("cannot reach hub at {hub}: {e} (retrying in {backoff}s)"),
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        // Short: a hub restart should not leave the node away for long.
        backoff = (backoff + 1).min(3);
    }
}

/// The request that opens the socket to the hub, with the token where no log of addresses has it.
fn connect_request(hub: &str, token: &str) -> anyhow::Result<Request<()>> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let ws = hub.replacen("http://", "ws://", 1).replacen("https://", "wss://", 1);
    let mut r = format!("{ws}/api/nodes/connect").into_client_request()?;
    r.headers_mut().insert(AUTHORIZATION, format!("Bearer {token}").parse()?);
    Ok(r)
}

struct Ctx {
    hub_http: String,
    token: String,
    workdir: Option<PathBuf>,
    /// Node data: `snapshots/<project-id>/` for projects synced from the hub.
    data_dir: PathBuf,
    cancels: Cancels,
}

async fn session(request: Request<()>, hello: &NodeHello, ctx: Arc<Ctx>) -> anyhow::Result<()> {
    let (ws, _) = tokio_tungstenite::connect_async(request).await?;
    let (mut sink, mut stream) = ws.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<NodeMsg>();
    out_tx.send(NodeMsg::Hello(hello.clone()))?;

    let writer = tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            let Ok(t) = serde_json::to_string(&m) else { continue };
            if sink.send(Message::text(t)).await.is_err() {
                break;
            }
        }
    });

    let hb_tx = out_tx.clone();
    let data_dir = ctx.data_dir.clone();
    let heartbeat = tokio::spawn(async move {
        let Ok(mut sys) = sysinfo::System::new() else { return };
        let mut disk = (0u64, 0u64, 0u64);
        let mut tick = 0u32;
        // CPU is sampled every 2 s; a short moving average keeps the meter readable (and the
        // placement policy steady) while still following real load within a few seconds.
        let mut cpu: Option<f32> = None;
        loop {
            if tick.is_multiple_of(15) {
                // Disk stats every ~30 s: walking the gittem dir is not free.
                let d = data_dir.clone();
                if let Ok(v) = tokio::task::spawn_blocking(move || disk_stats(&d)).await {
                    disk = v;
                }
            }
            tick = tick.wrapping_add(1);
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let now = sys.global_cpu_usage();
            let smooth = cpu.map_or(now, |c| c * 0.6 + now * 0.4);
            cpu = Some(smooth);
            let m = Metrics {
                cpu_usage: smooth,
                mem_used_mb: sys.used_memory() / 1024 / 1024,
                load: sysinfo::System::load_average().map(|l| l.one).unwrap_or(0.0),
                disk_total_mb: disk.0,
                disk_used_mb: disk.1,
                gittem_used_mb: disk.2,
            };
            if hb_tx.send(NodeMsg::Heartbeat(m)).is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });

    while let Some(msg) = stream.next().await {
        let msg = msg?;
        let Message::Text(t) = msg else {
            if msg.is_close() {
                break;
            }
            continue;
        };
        match serde_json::from_str::<HubMsg>(t.as_str()) {
            Ok(HubMsg::Welcome { node_id }) => println!("connected to hub as `{node_id}`"),
            Ok(HubMsg::RunJob { job_id, command, sync, project, agent, stage, repo }) => {
                let (cancel_tx, cancel_rx) = oneshot::channel();
                ctx.cancels.lock().unwrap().insert(job_id.clone(), cancel_tx);
                let spec = JobSpec { command, sync, project, agent, stage, repo };
                tokio::spawn(run_job(ctx.clone(), out_tx.clone(), job_id, spec, cancel_rx));
            }
            Ok(HubMsg::CancelJob { job_id }) => {
                if let Some(tx) = ctx.cancels.lock().unwrap().remove(&job_id) {
                    let _ = tx.send(());
                }
            }
            Err(e) => eprintln!("bad message from hub: {e}"),
        }
    }
    heartbeat.abort();
    writer.abort();
    Ok(())
}

struct JobSpec {
    command: String,
    sync: bool,
    project: Option<String>,
    /// The agent that asked (None: a person).
    agent: Option<String>,
    /// Run with this stage's secrets.
    stage: Option<String>,
    repo: Option<String>,
}

async fn run_job(
    ctx: Arc<Ctx>,
    out: mpsc::UnboundedSender<NodeMsg>,
    job_id: String,
    spec: JobSpec,
    cancel: oneshot::Receiver<()>,
) {
    let JobSpec { command, sync, project, agent, stage, repo } = spec;
    let log = |stream: &str, text: String| {
        let _ = out.send(NodeMsg::JobLog { job_id: job_id.clone(), stream: stream.into(), text });
    };
    let _ = out.send(NodeMsg::JobStarted { job_id: job_id.clone() });
    println!("job {job_id}: {command}");

    let cwd = if sync || ctx.workdir.is_none() {
        let what = project.as_deref().map(|p| format!("`{p}`")).unwrap_or_else(|| "repo".into());
        log("system", format!("syncing {what} snapshot from hub…"));
        match fetch_snapshot(&ctx, project.as_deref()).await {
            Ok((dir, line)) => {
                log("system", format!("snapshot ready: {line} in {}", dir.display()));
                dir
            }
            Err(e) => {
                log("system", format!("snapshot failed: {e}"));
                let _ = out.send(NodeMsg::JobDone { job_id: job_id.clone(), exit_code: Some(1), cancelled: false });
                ctx.cancels.lock().unwrap().remove(&job_id);
                return;
            }
        }
    } else {
        ctx.workdir.clone().unwrap()
    };

    // With a stage, gm run starts the command with that stage's secrets (and, for an agent,
    // applies the agent rules). The log is kept, and agents can read it: values never go in.
    let mut cmd = match &stage {
        Some(st) => {
            let gm = std::env::current_exe().unwrap_or_else(|_| "gm".into());
            let mut c = Command::new(gm);
            c.args(["run", "--redact", "--stage", st, "--", "sh", "-c", &command]);
            c
        }
        None => {
            let mut c = Command::new("sh");
            c.arg("-c").arg(&command);
            c
        }
    };
    let cache = if stage.is_none() {
        let dir = cwd.clone();
        tokio::task::spawn_blocking(move || crate::build_cache::env(&dir)).await.unwrap_or_default()
    } else {
        Default::default()
    };
    cmd.current_dir(&cwd)
        .envs(&cache)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GITTEM_JOB_ID", &job_id)
        .env(crate::secrets::KEPT_OUTPUT, "1")
        .kill_on_drop(true);
    if let Some(r) = &repo {
        // Snapshots have no git remote: name the repo whose secrets store to use.
        cmd.env("GITTEM_SECRETS_REPO", r);
    }
    if let Some(a) = &agent {
        cmd.env("GITTEM_AGENT", a);
    }
    // Its own process group, so cancelling stops everything the command started.
    #[cfg(unix)]
    cmd.process_group(0);
    let spawned = cmd.spawn();
    // The job's process is marked as an agent's, so gm run anywhere below it applies agent
    // rules even if the command clears GITTEM_AGENT from its environment.
    let marker = match (&agent, &spawned) {
        (Some(a), Ok(c)) => c.id().and_then(|pid| crate::secrets::mark_agent_process(pid, a)),
        _ => None,
    };
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            log("system", format!("failed to start: {e}"));
            let _ = out.send(NodeMsg::JobDone { job_id: job_id.clone(), exit_code: Some(127), cancelled: false });
            return;
        }
    };
    let pump = |r: Box<dyn tokio::io::AsyncRead + Unpin + Send>, stream: &'static str| {
        let out = out.clone();
        let job_id = job_id.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(r).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = out.send(NodeMsg::JobLog { job_id: job_id.clone(), stream: stream.into(), text: line });
            }
        })
    };
    let a = pump(Box::new(child.stdout.take().unwrap()), "stdout");
    let b = pump(Box::new(child.stderr.take().unwrap()), "stderr");

    let group = child.id();
    let (exit_code, cancelled) = tokio::select! {
        status = child.wait() => (status.ok().and_then(|s| s.code()), false),
        _ = cancel => {
            stop_group(group).await;
            let _ = child.kill().await;
            (None, true)
        }
    };
    // Anything the command left running in the background goes with the job (long-running
    // processes belong in gm services); otherwise it would hold the output pipes open.
    stop_group(group).await;
    let drain = async {
        let _ = a.await;
        let _ = b.await;
    };
    let _ = tokio::time::timeout(Duration::from_secs(3), drain).await;
    let _ = tokio::task::spawn_blocking(move || crate::build_cache::count(&cache)).await;
    if let Some(m) = marker {
        let _ = std::fs::remove_file(m);
    }
    ctx.cancels.lock().unwrap().remove(&job_id);
    let _ = out.send(NodeMsg::JobDone { job_id, exit_code, cancelled });
}

/// Stop a job's process group: SIGTERM, then SIGKILL for whatever is left after 5 s.
pub(crate) async fn stop_group(pgid: Option<u32>) {
    #[cfg(unix)]
    if let Some(g) = pgid.and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 1) {
        // SAFETY: kill(2) on our own job's process group; no memory is involved.
        let alive = || unsafe { libc::kill(-g, 0) } == 0;
        if !alive() {
            return;
        }
        unsafe { libc::kill(-g, libc::SIGTERM) };
        for _ in 0..50 {
            if !alive() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        unsafe { libc::kill(-g, libc::SIGKILL) };
    }
    #[cfg(not(unix))]
    let _ = pgid;
}

/// Brings the node's copy of a project up to date with the hub, sending only what changed.
/// Returns the directory and a one-line description for the job log.
async fn fetch_snapshot(ctx: &Ctx, project: Option<&str>) -> anyhow::Result<(PathBuf, String)> {
    let (url, dir) = match project {
        Some(p) => {
            let safe = crate::sysdetect::slug(p);
            anyhow::ensure!(!safe.is_empty(), "bad project id `{p}`");
            (format!("{}/api/repo/sync?project={safe}", ctx.hub_http), ctx.data_dir.join("snapshots").join(safe))
        }
        None => (format!("{}/api/repo/sync", ctx.hub_http), ctx.data_dir.join("snapshot")),
    };
    let state_path = dir.with_extension("sync.json");
    let (d, sp) = (dir.clone(), state_path.clone());
    let (mut state, req) = tokio::task::spawn_blocking(move || {
        let st = crate::sync::NodeState::load(&sp);
        let req = st.request(&d, false);
        (st, req)
    })
    .await?;
    let client = reqwest::Client::new();
    let mut resp = client.post(&url).bearer_auth(&ctx.token).json(&req).send().await?;
    if resp.status() == reqwest::StatusCode::CONFLICT {
        // The hub restarted and forgot our base: tell it everything we have instead.
        let full = crate::sync::SyncRequest {
            base: None,
            have: Some(state.files.iter().map(|(p, (h, _, _))| (p.clone(), h.clone())).collect()),
            dirty: req.dirty,
        };
        resp = client.post(&url).bearer_auth(&ctx.token).json(&full).send().await?;
    }
    let bytes = resp.error_for_status()?.bytes().await?;
    let len = bytes.len();
    let d = dir.clone();
    let applied = tokio::task::spawn_blocking(move || -> anyhow::Result<crate::sync::Applied> {
        // Build outputs (e.g. target/) are untracked, so they stay between jobs.
        let a = crate::sync::apply_archive(&d, &bytes, &mut state)?;
        state.save(&state_path)?;
        Ok(a)
    })
    .await??;
    let size =
        if len < 1_000_000 { format!("{:.1} KB", len as f64 / 1e3) } else { format!("{:.1} MB", len as f64 / 1e6) };
    let line = format!(
        "{} {} written, {} deleted of {} files ({size}, manifest {})",
        if applied.full { "full sync:" } else { "incremental sync:" },
        applied.written,
        applied.deleted,
        applied.total,
        applied.manifest
    );
    Ok((dir, line))
}

/// (disk total MB, disk used MB, gittem data MB) for the disk holding `dir`.
fn disk_stats(dir: &std::path::Path) -> (u64, u64, u64) {
    let _ = std::fs::create_dir_all(dir);
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let mut total = 0;
    let mut used = 0;
    if let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() {
        let best =
            disks.iter().filter(|d| dir.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len());
        if let Some(d) = best {
            total = d.total_space() / 1024 / 1024;
            used = (d.total_space() - d.available_space()) / 1024 / 1024;
        }
    }
    let mut ours = 0u64;
    for e in walk_files(&dir) {
        ours += e;
    }
    (total, used, ours / 1024 / 1024)
}

fn walk_files(dir: &std::path::Path) -> Vec<u64> {
    let mut sizes = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                sizes.push(m.len());
            }
        }
    }
    sizes
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_token_isnt_in_the_address() {
        let r = super::connect_request("https://hub.example:7420", "hub-token").unwrap();
        assert_eq!(r.uri(), "wss://hub.example:7420/api/nodes/connect");
        assert_eq!(r.headers()["authorization"], "Bearer hub-token");
        assert!(r.headers().contains_key("sec-websocket-key"));
    }
}
