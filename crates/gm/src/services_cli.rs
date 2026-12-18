//! `gm services`: start, stop and follow this checkout's local services through the hub.

use anyhow::{Result, anyhow, bail};
use clap::Subcommand;
use serde_json::Value;

#[derive(Subcommand)]
pub enum Cmd {
    /// What this checkout declares and what is running (the default).
    List {
        #[arg(long)]
        json: bool,
    },
    /// Start services (and what they depend on). Without names: all of them.
    Start {
        names: Vec<String>,
    },
    /// Stop services (each with everything it started). Without names: all of them.
    Stop {
        names: Vec<String>,
    },
    Restart {
        names: Vec<String>,
    },
    /// A service's recent output. --follow keeps printing until Ctrl-C.
    Logs {
        name: String,
        #[arg(short, long)]
        follow: bool,
        /// How many recent lines.
        #[arg(short = 'n', long, default_value_t = 100)]
        lines: usize,
    },
}

struct Hub {
    url: String,
    token: String,
    path: String,
    http: reqwest::Client,
}

impl Hub {
    async fn call(&self, method: reqwest::Method, path: &str, extra: &str) -> Result<Value> {
        let url = format!("{}/api{path}?path={}{extra}", self.url, urlencode(&self.path));
        let r = self
            .http
            .request(method, url)
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|e| anyhow!("can't reach the hub at {}: {e}. Start it with `gm up`", self.url))?;
        let ok = r.status().is_success();
        let v: Value = r.json().await?;
        if !ok {
            bail!("{}", v["error"].as_str().unwrap_or("request failed"));
        }
        Ok(v)
    }
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub async fn run(hub: String, token: Option<String>, cmd: Option<Cmd>) -> Result<i32> {
    let token = match token {
        Some(t) => t,
        None => std::fs::read_to_string(crate::sysdetect::gittem_dir().join("hub.token"))
            .map(|t| t.trim().to_string())
            .map_err(|_| anyhow!("no hub token: run `gm up` (or pass --token / GITTEM_TOKEN)"))?,
    };
    let cwd = std::env::current_dir()?;
    let root = crate::up::git_root(&cwd).unwrap_or(cwd);
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(v) = crate::secrets::detect_agent().and_then(|a| reqwest::header::HeaderValue::from_str(&a).ok()) {
        headers.insert("x-gittem-agent", v);
    }
    let h = Hub {
        url: hub.trim_end_matches('/').to_string(),
        token,
        path: root.display().to_string(),
        http: reqwest::Client::builder().default_headers(headers).build()?,
    };
    let list = h.call(reqwest::Method::GET, "/local-services", "").await?;
    let names = |given: Vec<String>| -> Vec<String> {
        if !given.is_empty() {
            return given;
        }
        list["services"].as_array().into_iter().flatten().filter_map(|s| s["name"].as_str().map(String::from)).collect()
    };
    match cmd.unwrap_or(Cmd::List { json: false }) {
        Cmd::List { json } => {
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
                return Ok(0);
            }
            if let Some(e) = list["error"].as_str() {
                bail!("{e}");
            }
            let svcs = list["services"].as_array().cloned().unwrap_or_default();
            if svcs.is_empty() {
                println!("No services here. Declare them in .gittem/services.yaml (see docs/guide/local-services.md).");
            }
            for s in &svcs {
                println!("{}", line(s));
            }
            for s in list["elsewhere"].as_array().into_iter().flatten() {
                println!(
                    "  ({} is {} in {})",
                    s["name"].as_str().unwrap_or(""),
                    s["state"].as_str().unwrap_or(""),
                    s["checkout"].as_str().unwrap_or("")
                );
            }
        }
        Cmd::Start { names: n } => {
            let mut code = 0;
            for n in names(n) {
                match h.call(reqwest::Method::POST, &format!("/local-services/{}/start", urlencode(&n)), "").await {
                    Ok(s) => println!("{}", line(&serde_json::json!({ "name": n, "status": s, "def": {} }))),
                    Err(e) => {
                        eprintln!("{n}: {e}");
                        code = 1;
                    }
                }
            }
            return Ok(code);
        }
        Cmd::Stop { names: n } => {
            for n in names(n) {
                h.call(reqwest::Method::POST, &format!("/local-services/{}/stop", urlencode(&n)), "").await?;
                println!("{n}: stopped");
            }
        }
        Cmd::Restart { names: n } => {
            for n in names(n) {
                let s =
                    h.call(reqwest::Method::POST, &format!("/local-services/{}/restart", urlencode(&n)), "").await?;
                println!("{}", line(&serde_json::json!({ "name": n, "status": s, "def": {} })));
            }
        }
        Cmd::Logs { name, follow, lines } => {
            let path = format!("/local-services/{}/logs", urlencode(&name));
            let mut since = 0u64;
            let mut first = true;
            loop {
                let extra = if first { format!("&last={lines}") } else { format!("&since={since}&wait=25&last=3000") };
                let v = h.call(reqwest::Method::GET, &path, &extra).await?;
                for l in v["lines"].as_array().into_iter().flatten() {
                    let t = l["text"].as_str().unwrap_or("");
                    if l["stream"] == "system" {
                        println!("-- {t}");
                    } else {
                        println!("{t}");
                    }
                    since = since.max(l["seq"].as_u64().unwrap_or(0));
                }
                since = since.max(v["seq"].as_u64().unwrap_or(0));
                first = false;
                if !follow {
                    break;
                }
            }
        }
    }
    Ok(0)
}

fn line(s: &Value) -> String {
    let st = &s["status"];
    let state = st["state"].as_str().unwrap_or("stopped");
    let mut out = format!("{:<16} {:<9}", s["name"].as_str().unwrap_or(""), state);
    if let Some(p) = st["port"].as_u64() {
        out.push_str(&format!(" http://localhost:{p}"));
    }
    if let Some(stage) = st["stage"].as_str() {
        out.push_str(&format!("  {stage} secrets"));
    }
    if let Some(a) = st["agent"].as_str() {
        out.push_str(&format!("  started by {a}"));
    }
    if let Some(c) = st["exit_code"].as_i64().filter(|_| state == "failed" || state == "exited") {
        out.push_str(&format!("  exit {c}"));
    }
    out
}
