//! What the compile caches did: hits, misses, time saved, and space on disk.
//!
//! ccache keeps its own counts on disk. sccache's live in its server and go when it stops, so
//! gittem adds them to a file of its own whenever it looks: after a command it ran with the cache
//! on, and when someone asks.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Tool;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Counts {
    pub hits: u64,
    pub misses: u64,
    /// Compile time the hits would have taken, from the average miss, less reading them. An
    /// estimate: the crates that hit aren't the ones that missed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_ms: Option<u64>,
}

/// One server's counters, as `sccache --show-stats` gives them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Raw {
    pub hits: u64,
    pub misses: u64,
    pub compile_ms: u64,
    pub read_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Which server `last` came from: when its socket was made.
    server: u64,
    last: Raw,
    total: Raw,
}

impl Kept {
    /// Add what a server counted since it was last read; all of it when it's a new one.
    pub fn add(&mut self, server: u64, now: Raw) {
        let before = if server == self.server && now.hits >= self.last.hits && now.misses >= self.last.misses {
            self.last
        } else {
            Raw::default()
        };
        self.total.hits += now.hits - before.hits;
        self.total.misses += now.misses - before.misses;
        self.total.compile_ms += now.compile_ms.saturating_sub(before.compile_ms);
        self.total.read_ms += now.read_ms.saturating_sub(before.read_ms);
        self.server = server;
        self.last = now;
    }

    pub fn counts(&self) -> Counts {
        let t = self.total;
        let saved = (t.misses > 0).then(|| (t.hits * t.compile_ms / t.misses).saturating_sub(t.read_ms));
        Counts { hits: t.hits, misses: t.misses, saved_ms: saved }
    }
}

pub fn parse_sccache(text: &str) -> Option<(Raw, Vec<PathBuf>)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let s = v.get("stats")?;
    let sum =
        |k: &str| -> u64 { s[k]["counts"].as_object().into_iter().flatten().filter_map(|(_, n)| n.as_u64()).sum() };
    let ms = |k: &str| s[k]["secs"].as_u64().unwrap_or(0) * 1000 + s[k]["nanos"].as_u64().unwrap_or(0) / 1_000_000;
    let raw = Raw {
        hits: sum("cache_hits"),
        misses: sum("cache_misses"),
        compile_ms: ms("compiler_write_duration"),
        read_ms: ms("cache_read_hit_duration"),
    };
    let roots = v["basedirs"].as_array().into_iter().flatten().filter_map(|b| b.as_str());
    // Some versions give them with a slash at the end.
    Some((raw, roots.map(|b| PathBuf::from(b.trim_end_matches('/'))).collect()))
}

/// Counts and bytes from `ccache --print-stats`: a name and a number a line.
pub fn parse_ccache(text: &str) -> (Counts, u64) {
    let get = |name: &str| {
        text.lines()
            .find_map(|l| {
                l.split_once('\t').filter(|(k, _)| *k == name).and_then(|(_, n)| n.trim().parse::<u64>().ok())
            })
            .unwrap_or(0)
    };
    let hits = get("direct_cache_hit") + get("preprocessed_cache_hit");
    (Counts { hits, misses: get("cache_miss"), saved_ms: None }, get("cache_size_kibibyte") * 1024)
}

fn output(bin: &Path, args: &[&str], env: &[(&str, &Path)]) -> Option<String> {
    let o = Command::new(bin)
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Read a running sccache server's counters into the kept ones. Doesn't start one. The checkouts
/// the server knows.
pub fn sample(dir: &Path) -> Option<Vec<PathBuf>> {
    let bin = Tool::Sccache.bin().filter(|_| super::serving(dir))?;
    let socket = super::socket(dir);
    let args = ["--show-stats", "--stats-format", "json"];
    let text = output(&bin, &args, &[("SCCACHE_SERVER_UDS", &socket), ("SCCACHE_DIR", dir)])?;
    let (raw, roots) = parse_sccache(&text)?;
    let made = std::fs::metadata(&socket)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    let mut kept = kept(dir);
    kept.add(made, raw);
    let _ = crate::files::write_atomic(&file(dir), &serde_json::to_vec(&kept).unwrap_or_default());
    Some(roots)
}

fn file(dir: &Path) -> PathBuf {
    // Beside the cache: sccache takes every file in its folder for an entry.
    dir.with_extension("counts.json")
}

fn kept(dir: &Path) -> Kept {
    std::fs::read(file(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Counts and bytes on disk of one of gittem's caches.
pub fn read(tool: Tool, dir: &Path) -> (Counts, u64) {
    if !dir.is_dir() {
        return Default::default();
    }
    match tool {
        Tool::Sccache => {
            let _ = sample(dir);
            (kept(dir).counts(), size(dir))
        }
        Tool::Ccache => tool
            .bin()
            .and_then(|b| output(&b, &["--print-stats"], &[("CCACHE_DIR", dir)]))
            .map(|t| parse_ccache(&t))
            .unwrap_or_default(),
    }
}

fn size(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => size(&e.path()),
            Ok(m) if m.is_file() => m.len(),
            _ => 0,
        })
        .sum()
}
