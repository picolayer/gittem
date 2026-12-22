//! Context quality: how big, how effective and how current the instructions agents get are,
//! now and over time.
//!
//! Size is what each agent loads before it does anything (standing instructions at the repo root,
//! with what they import), in bytes and estimated tokens, plus what it can pull in on demand
//! (skills, commands, scoped files). Effectiveness has no direct measure, so several proxies:
//! the share of rules a check enforces (a check can't be ignored, prose can), rules broken in the
//! code now (by enforced checks), vague rules that tell an agent nothing it can act on, the same
//! rule repeated in several files (paid for on every session), stale and inconsistent findings,
//! and agents missing rules others get. A daily snapshot keeps the trend; the size trend before
//! the first snapshot comes from git history.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::git;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Roughly 4 bytes of English/markdown per token.
const BYTES_PER_TOKEN: f64 = 4.0;
/// Standing context above this many tokens starts to cost attention on every turn.
const TOKENS_GOOD: f64 = 3_000.0;
const TOKENS_BAD: f64 = 25_000.0;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Snapshot {
    pub day: String,
    pub at: u64,
    pub score: u32,
    /// Standing tokens of the agent that loads the most.
    pub tokens_max: u64,
    pub bytes_standing: u64,
    pub bytes_on_demand: u64,
    pub files: usize,
    pub rules: usize,
    pub enforced: usize,
    pub violations: usize,
    pub vague: usize,
    pub duplicate_bytes: u64,
    pub stale: usize,
    pub inconsistent: usize,
    pub coverage_gaps: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentSize {
    pub id: String,
    pub name: String,
    pub standing_bytes: u64,
    pub standing_tokens: u64,
    pub standing_files: Vec<(String, u64)>,
    pub on_demand_bytes: u64,
    pub on_demand_files: usize,
    pub scoped_bytes: u64,
    pub rules: usize,
    pub missing: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Part {
    pub key: &'static str,
    pub label: &'static str,
    pub score: u32,
    pub weight: u32,
    pub value: String,
    pub hint: String,
}

fn is_vague(text: &str) -> bool {
    let t = text.to_lowercase();
    // Something concrete to act on: code, a path, a command, a number, a name.
    let concrete = t.contains('`')
        || t.contains('/')
        || t.contains("()")
        || t.chars().any(|c| c.is_ascii_digit())
        || text
            .split_whitespace()
            .skip(1)
            .any(|w| w.chars().next().is_some_and(|c| c.is_uppercase()) && w.chars().skip(1).any(|c| c.is_uppercase()));
    if concrete {
        return false;
    }
    const VAGUE: &[&str] = &[
        "clean code",
        "best practice",
        "be careful",
        "good code",
        "high quality",
        "high-quality",
        "readable",
        "maintainable",
        "where possible",
        "where appropriate",
        "when appropriate",
        "as needed",
        "if necessary",
        "when necessary",
        "properly",
        "appropriate",
        "sensible",
        "reasonable",
        "keep it simple",
        "think carefully",
        "be thorough",
        "consistent with the codebase",
        "follow conventions",
        "follow the conventions",
        "follow existing patterns",
        "idiomatic",
        "elegant",
        "robust",
    ];
    VAGUE.iter().any(|v| t.contains(v)) && t.split_whitespace().count() < 25
}

fn clamp(x: f64) -> u32 {
    x.clamp(0.0, 100.0).round() as u32
}

/// Agents that actually have instructions in this repo, with their sizes.
fn agent_sizes(rules: &Value) -> Vec<AgentSize> {
    let files = rules["files"].as_array().cloned().unwrap_or_default();
    let pointers = rules["pointers"].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for a in rules["agents"].as_array().into_iter().flatten() {
        if a["has_instructions"].as_bool() != Some(true) {
            continue;
        }
        let id = a["id"].as_str().unwrap_or("").to_string();
        let reads = |f: &Value| f["agents"].as_array().is_some_and(|x| x.iter().any(|v| v == id.as_str()));
        let personal = |f: &Value| f["personal"].as_bool() == Some(true);
        let on_demand = |f: &Value| f["on_demand"].as_bool() == Some(true);
        let by_path = |f: &Value| f["path_scoped"].as_bool() == Some(true);
        // Standing at the root, following imports and pointers.
        let mut set: Vec<&Value> = files
            .iter()
            .filter(|f| reads(f) && !on_demand(f) && !personal(f) && f["scope"] == "" && !by_path(f))
            .collect();
        let mut i = 0;
        while i < set.len() {
            let from = set[i]["path"].clone();
            for p in pointers.iter().filter(|p| p["from"] == from) {
                if let Some(t) = files.iter().find(|f| f["path"] == p["to"])
                    && !set.iter().any(|f| f["path"] == t["path"])
                {
                    set.push(t);
                }
            }
            i += 1;
        }
        let in_set: HashSet<&str> = set.iter().filter_map(|f| f["path"].as_str()).collect();
        let standing_files: Vec<(String, u64)> = set
            .iter()
            .map(|f| (f["path"].as_str().unwrap_or("").to_string(), f["size"].as_u64().unwrap_or(0)))
            .collect();
        let standing_bytes: u64 = standing_files.iter().map(|(_, b)| b).sum();
        let od: Vec<&Value> = files.iter().filter(|f| reads(f) && on_demand(f)).collect();
        let scoped: u64 = files
            .iter()
            .filter(|f| {
                reads(f)
                    && !on_demand(f)
                    && !personal(f)
                    && (f["scope"] != "" || by_path(f))
                    && !in_set.contains(f["path"].as_str().unwrap_or(""))
            })
            .map(|f| f["size"].as_u64().unwrap_or(0))
            .sum();
        out.push(AgentSize {
            name: a["name"].as_str().unwrap_or(&id).to_string(),
            id,
            standing_tokens: (standing_bytes as f64 / BYTES_PER_TOKEN).round() as u64,
            standing_bytes,
            standing_files,
            on_demand_bytes: od.iter().map(|f| f["size"].as_u64().unwrap_or(0)).sum(),
            on_demand_files: od.len(),
            scoped_bytes: scoped,
            rules: a["rules"].as_u64().unwrap_or(0) as usize,
            missing: a["missing"].as_u64().unwrap_or(0) as usize,
        });
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.standing_bytes));
    out
}

/// Score and parts from the rules report and, when available, the whole-tree check run.
pub fn evaluate(rules: &Value, checks: Option<&Value>) -> (Snapshot, Vec<Part>, Vec<AgentSize>, Value) {
    let agents = agent_sizes(rules);
    let unified = rules["unified"].as_array().cloned().unwrap_or_default();
    let findings = rules["findings"].as_array().cloned().unwrap_or_default();
    let n_rules = unified.len();
    let enforced = rules["checks"]["enforced_rules"].as_u64().unwrap_or(0) as usize;
    let count = |k: &str| findings.iter().filter(|f| f["kind"] == k).count();
    let (stale, inconsistent) = (count("stale"), count("inconsistent"));
    let gaps = findings
        .iter()
        .filter(|f| matches!(f["kind"].as_str(), Some("missing" | "conflict" | "drift" | "broken_pointer")))
        .count();

    let vague: Vec<&Value> = unified.iter().filter(|u| is_vague(u["text"].as_str().unwrap_or(""))).collect();
    // The same rule written in several files: every copy after the first is paid for again.
    let mut dup_bytes = 0u64;
    let mut dups: Vec<(usize, &Value)> = Vec::new();
    for u in &unified {
        let files: HashSet<&str> =
            u["sources"].as_array().into_iter().flatten().filter_map(|s| s["path"].as_str()).collect();
        if files.len() > 1 {
            dup_bytes += (files.len() as u64 - 1) * u["text"].as_str().unwrap_or("").len() as u64;
            dups.push((files.len(), u));
        }
    }
    dups.sort_by_key(|(n, u)| (std::cmp::Reverse(*n), std::cmp::Reverse(u["text"].as_str().unwrap_or("").len())));

    let files = rules["files"].as_array().cloned().unwrap_or_default();
    let bytes_standing: u64 = files
        .iter()
        .filter(|f| f["on_demand"] != true && f["personal"] != true)
        .map(|f| f["size"].as_u64().unwrap_or(0))
        .sum();
    let bytes_on_demand: u64 =
        files.iter().filter(|f| f["on_demand"] == true).map(|f| f["size"].as_u64().unwrap_or(0)).sum();
    let tokens_max = agents.iter().map(|a| a.standing_tokens).max().unwrap_or(0);

    // Rules broken now: failing enforced checks over the whole tree.
    let (violations, failing): (usize, Vec<Value>) = match checks {
        Some(c) => {
            let res = c["checks"].as_array().cloned().unwrap_or_default();
            let failing: Vec<Value> = res.iter().filter(|r| r["status"] == "fail").map(|r| json!({ "id": r["id"], "description": r["description"], "source": r["source"], "severity": r["severity"], "violations": r["violation_count"] })).collect();
            (
                res.iter()
                    .filter(|r| r["status"] == "fail")
                    .map(|r| r["violation_count"].as_u64().unwrap_or(0) as usize)
                    .sum(),
                failing,
            )
        }
        None => (0, vec![]),
    };

    let t = tokens_max as f64;
    let size_score =
        if t <= TOKENS_GOOD { 100.0 } else { 100.0 * (1.0 - (t - TOKENS_GOOD) / (TOKENS_BAD - TOKENS_GOOD)) };
    let enf_ratio = if n_rules == 0 { 0.0 } else { enforced as f64 / n_rules as f64 };
    // Not every rule can be a check: a fifth enforced is already strong.
    let enf_score = 100.0 * (enf_ratio / 0.2).min(1.0);
    // Each stale item costs less as they pile up: 1 → 80, 4 → 50, 20 → 17.
    let fresh_score = 100.0 / (1.0 + (stale as f64 + 0.5 * inconsistent as f64) / 4.0);
    let act_score = if n_rules == 0 { 100.0 } else { 100.0 * (1.0 - 4.0 * vague.len() as f64 / n_rules as f64) };
    let dup_score =
        if bytes_standing == 0 { 100.0 } else { 100.0 * (1.0 - 5.0 * dup_bytes as f64 / bytes_standing as f64) };
    let used: Vec<&AgentSize> = agents.iter().collect();
    let cov_score = if used.len() <= 1 || n_rules == 0 {
        100.0
    } else {
        100.0 * used.iter().map(|a| 1.0 - (a.missing as f64 / n_rules.max(1) as f64).min(1.0)).sum::<f64>()
            / used.len() as f64
    };
    let viol_score = 100.0 - 2.0 * violations as f64;

    let fmt_k = |b: u64| if b >= 1024 { format!("{:.1} KB", b as f64 / 1024.0) } else { format!("{b} B") };
    let mut parts = vec![
        Part { key: "size", label: "Size", score: clamp(size_score), weight: 20, value: format!("{} tokens", tokens_max), hint: format!("Loaded before every task by the agent that loads the most. Under {} tokens is lean; past {} it crowds out the task.", TOKENS_GOOD as u64, TOKENS_BAD as u64) },
        Part { key: "freshness", label: "Freshness", score: clamp(fresh_score), weight: 20, value: format!("{stale} stale, {inconsistent} out of step"), hint: "Instructions naming files, commands and versions the repo no longer has mislead every agent that reads them.".into() },
        Part { key: "enforcement", label: "Enforced", score: clamp(enf_score), weight: 15, value: format!("{enforced} of {n_rules} rules"), hint: "A rule backed by a check holds even when an agent skims the prose.".into() },
        Part { key: "violations", label: "Followed", score: clamp(viol_score), weight: 15, value: if checks.is_some() { format!("{violations} violations now") } else { "no checks run yet".into() }, hint: "Enforced rules broken in the code right now: the instructions aren't landing.".into() },
        Part { key: "actionable", label: "Actionable", score: clamp(act_score), weight: 10, value: format!("{} vague", vague.len()), hint: "Rules like \"write clean code\" cost tokens and change nothing. Name the file, command or pattern.".into() },
        Part { key: "duplication", label: "No repeats", score: clamp(dup_score), weight: 10, value: format!("{} repeated", fmt_k(dup_bytes)), hint: "The same rule in several files is paid for twice and drifts apart. Keep one and point to it.".into() },
        Part { key: "coverage", label: "Coverage", score: clamp(cov_score), weight: 10, value: format!("{gaps} gaps between agents"), hint: "Every agent the team uses should get the same rules.".into() },
    ];
    // Parts with nothing to measure don't count.
    parts.retain(|p| {
        !(p.key == "violations" && checks.is_none())
            && !(n_rules == 0 && matches!(p.key, "enforcement" | "actionable" | "duplication" | "coverage" | "size"))
    });
    let wsum: u32 = parts.iter().map(|p| p.weight).sum();
    let score = (parts.iter().map(|p| p.score * p.weight).sum::<u32>() as f64 / wsum.max(1) as f64).round() as u32;

    let snap = Snapshot {
        day: day_of(crate::sysdetect::now_ms()),
        at: crate::sysdetect::now_ms(),
        score,
        tokens_max,
        bytes_standing,
        bytes_on_demand,
        files: files.len(),
        rules: n_rules,
        enforced,
        violations,
        vague: vague.len(),
        duplicate_bytes: dup_bytes,
        stale,
        inconsistent,
        coverage_gaps: gaps,
    };
    let detail = json!({
        "vague": vague.iter().take(30).map(|u| json!({ "text": u["text"], "sources": u["sources"] })).collect::<Vec<_>>(),
        "duplicates": dups.iter().take(30).map(|(n, u)| json!({ "text": u["text"], "copies": n, "sources": u["sources"] })).collect::<Vec<_>>(),
        "failing_checks": failing,
    });
    (snap, parts, agents, detail)
}

/// yyyy-mm-dd (UTC) of a ms timestamp.
pub fn day_of(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64;
    // Civil from days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

// ---------------------------------------------------------------------------------------------
// History

pub struct History {
    file: Option<PathBuf>,
    data: Mutex<BTreeMap<String, Vec<Snapshot>>>,
}

impl History {
    pub fn new(file: Option<PathBuf>) -> Self {
        let data = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        History { file, data: Mutex::new(data) }
    }

    /// Keep today's snapshot (the latest of the day wins).
    pub fn record(&self, project: &str, s: Snapshot) {
        let mut d = self.data.lock().unwrap();
        let v = d.entry(project.to_string()).or_default();
        match v.last_mut() {
            Some(last) if last.day == s.day => *last = s,
            _ => v.push(s),
        }
        if v.len() > 730 {
            v.remove(0);
        }
        if let (Some(f), Ok(t)) = (&self.file, serde_json::to_string(&*d)) {
            crate::files::save(f, t);
        }
    }

    pub fn get(&self, project: &str) -> Vec<Snapshot> {
        self.data.lock().unwrap().get(project).cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SizePoint {
    pub at: u64,
    pub commit: String,
    pub subject: String,
    /// Standing instructions at the root for the agent that loads the most.
    pub standing_bytes: u64,
    /// Every instruction file (scoped, skills and commands too).
    pub total_bytes: u64,
    pub files: usize,
}

/// Per project: the size trend, and the HEAD it was worked out at.
static SIZE_CACHE: Mutex<Option<HashMap<PathBuf, SizeTrend>>> = Mutex::new(None);

#[derive(Clone)]
struct SizeTrend {
    head: String,
    points: Vec<SizePoint>,
}
/// The agent instruction files after one commit: (path, blob) of each.
struct CommitFiles {
    sha: String,
    time: u64,
    subject: String,
    files: Vec<(String, String)>,
}

static SIZE_LOADING: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

const SPEC: &[&str] = &[
    ":(glob)**/CLAUDE.md",
    ":(glob)**/CLAUDE.local.md",
    ":(glob)**/AGENTS.md",
    ":(glob)**/GEMINI.md",
    ":(glob)**/.cursorrules",
    ":(glob)**/.windsurfrules",
    ":(glob)**/.clinerules",
    ":(glob)**/.clinerules/**",
    ":(glob)**/.roorules",
    ":(glob)**/.cursor/rules/**",
    ":(glob)**/.github/copilot-instructions.md",
    ":(glob)**/.github/instructions/**",
    ":(glob)**/.claude/rules/**",
    ":(glob)**/.claude/skills/**",
    ":(glob)**/.claude/commands/**",
    ":(glob)**/.windsurf/rules/**",
    ":(glob)**/.continue/rules/**",
    ":(glob)**/.roo/**",
    ":(glob)**/.junie/guidelines.md",
    ":(glob)**/CONVENTIONS.md",
];

/// The size trend, from cache. A stale or missing one is refreshed in the background; `None`
/// until the first computation finishes.
pub fn size_history_cached(root: &Path) -> (Option<Vec<SizePoint>>, bool) {
    let head = git::read(root, &["rev-parse", "HEAD"]).map(|s| s.trim().to_string()).unwrap_or_default();
    let cached = SIZE_CACHE.lock().unwrap().as_ref().and_then(|m| m.get(root).cloned());
    let fresh = cached.as_ref().is_some_and(|t| t.head == head);
    if !fresh {
        let start = SIZE_LOADING.lock().unwrap().get_or_insert_with(HashSet::new).insert(root.to_path_buf());
        if start {
            let root = root.to_path_buf();
            std::thread::spawn(move || {
                let t = std::time::Instant::now();
                let v = size_history(&root, &head, 80);
                tracing::info!(
                    "context size history for {}: {} points in {} ms",
                    root.display(),
                    v.len(),
                    t.elapsed().as_millis()
                );
                SIZE_CACHE
                    .lock()
                    .unwrap()
                    .get_or_insert_with(HashMap::new)
                    .insert(root.clone(), SizeTrend { head, points: v });
                SIZE_LOADING.lock().unwrap().get_or_insert_with(HashSet::new).remove(&root);
            });
        }
    }
    (cached.map(|t| t.points), !fresh)
}

/// The objects in the output of `git cat-file --batch`: `<sha> <type> <size>`, the content, a
/// newline. A missing object has only its first line.
fn batch_objects(out: &[u8]) -> Vec<(String, &[u8])> {
    let mut found = Vec::new();
    let mut rest = out;
    while let Some(eol) = rest.iter().position(|b| *b == b'\n') {
        let head = String::from_utf8_lossy(&rest[..eol]).to_string();
        rest = &rest[eol + 1..];
        let f: Vec<&str> = head.split(' ').collect();
        let [sha, _, size] = f[..] else { continue };
        let Some(size) = size.parse::<usize>().ok().filter(|n| *n <= rest.len()) else { continue };
        found.push((sha.to_string(), &rest[..size]));
        rest = rest.get(size + 1..).unwrap_or_default();
    }
    found
}

/// Instruction-file sizes after each commit that changed them (first-parent history, read-only):
/// one `git log --raw` replayed over a path → blob map, and one batch of blob sizes.
fn size_history(root: &Path, head: &str, points: usize) -> Vec<SizePoint> {
    let mut args = vec![
        "log",
        "--first-parent",
        "--reverse",
        "--diff-merges=first-parent",
        "--raw",
        "--no-abbrev",
        "--no-renames",
        "--format=C %H %ct %s",
        head,
        "--",
    ];
    args.extend(SPEC);
    let Some(log) = git::read(root, &args) else { return vec![] };
    // Replay: per commit, the instruction files and their blobs after it.
    let mut state: HashMap<String, String> = HashMap::new();
    let mut commits: Vec<CommitFiles> = Vec::new();
    let mut cur: Option<(String, u64, String)> = None;
    let flush =
        |cur: &mut Option<(String, u64, String)>, state: &HashMap<String, String>, commits: &mut Vec<CommitFiles>| {
            if let Some((sha, time, subject)) = cur.take() {
                let files = state.iter().map(|(p, b)| (p.clone(), b.clone())).collect();
                commits.push(CommitFiles { sha, time, subject, files });
            }
        };
    for l in log.lines() {
        if let Some(rest) = l.strip_prefix("C ") {
            flush(&mut cur, &state, &mut commits);
            let mut it = rest.splitn(3, ' ');
            cur = Some((
                it.next().unwrap_or("").to_string(),
                it.next().and_then(|x| x.parse().ok()).unwrap_or(0),
                it.next().unwrap_or("").to_string(),
            ));
        } else if let Some(raw) = l.strip_prefix(':') {
            // :<old mode> <new mode> <old sha> <new sha> <status>\t<path>
            let Some((meta, path)) = raw.split_once('\t') else { continue };
            let f: Vec<&str> = meta.split_whitespace().collect();
            if f.len() < 5 || crate::rules::classify_path(path).is_none() {
                continue;
            }
            if f[4].starts_with('D') {
                state.remove(path);
            } else {
                state.insert(path.to_string(), f[3].to_string());
            }
        }
    }
    flush(&mut cur, &state, &mut commits);
    if commits.is_empty() {
        return vec![];
    }
    // Thin evenly, always keeping the first and the newest.
    let n = commits.len();
    let step = (n as f64 / points.max(1) as f64).max(1.0);
    let mut idx: Vec<usize> = (0..).map(|k| (k as f64 * step) as usize).take_while(|&i| i < n).collect();
    if idx.last() != Some(&(n - 1)) {
        idx.push(n - 1);
    }
    // Blob sizes in one batch, and which files load only for some paths.
    let mut blobs: HashMap<&str, &str> = HashMap::new();
    for &i in &idx {
        for (p, b) in &commits[i].files {
            blobs.insert(b, p);
        }
    }
    let mut sizes: HashMap<String, (u64, bool)> = HashMap::new();
    if let Ok(mut child) = crate::git::read_command(root)
        .args(["cat-file", "--batch"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
    {
        use std::io::Write;
        let input: String = blobs.keys().map(|b| format!("{b}\n")).collect();
        let mut stdin = child.stdin.take();
        let writer = std::thread::spawn(move || {
            if let Some(s) = stdin.as_mut() {
                let _ = s.write_all(input.as_bytes());
            }
        });
        if let Ok(out) = child.wait_with_output() {
            for (sha, content) in batch_objects(&out.stdout) {
                let by_path = blobs
                    .get(sha.as_str())
                    .is_some_and(|p| crate::rules::path_scoped(p, &String::from_utf8_lossy(content)));
                sizes.insert(sha, (content.len() as u64, by_path));
            }
        }
        let _ = writer.join();
    }
    idx.into_iter()
        .map(|i| {
            let CommitFiles { sha, time: ct, subject, files } = &commits[i];
            let mut total = 0u64;
            let mut per_agent: HashMap<&str, u64> = HashMap::new();
            for (path, blob) in files {
                let (size, by_path) = sizes.get(blob).copied().unwrap_or_default();
                total += size;
                if let Some((readers, scope, on_demand, personal)) = crate::rules::classify_path(path)
                    && scope.is_empty()
                    && !on_demand
                    && !personal
                    && !by_path
                {
                    for r in readers {
                        *per_agent.entry(r).or_default() += size;
                    }
                }
            }
            SizePoint {
                at: ct * 1000,
                commit: sha.chars().take(10).collect(),
                subject: subject.chars().take(100).collect(),
                standing_bytes: per_agent.values().copied().max().unwrap_or(0),
                total_bytes: total,
                files: files.len(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vague_rules() {
        assert!(is_vague("Write clean code and follow best practices"));
        assert!(is_vague("Handle errors properly"));
        assert!(!is_vague("Run `make check` before committing"));
        assert!(!is_vague("Never edit files in src/generated/"));
        assert!(!is_vague("Use pnpm, not npm"));
    }

    #[test]
    fn reads_objects_and_skips_missing_ones() {
        let out = b"a1 blob 5\nx\ny z\nb2 missing\nc3 blob 0\n\nd4 blob 2\nok\n";
        let got = batch_objects(out);
        assert_eq!(got, [("a1".into(), &b"x\ny z"[..]), ("c3".into(), &b""[..]), ("d4".into(), &b"ok"[..])]);
    }

    /// A rule limited to paths isn't in every session, in the sizes now or in the trend.
    #[test]
    fn rules_limited_to_paths_are_not_standing() {
        let d = std::env::temp_dir().join(format!("gm-quality-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(d.join(".claude/rules")).unwrap();
        let style = "# Style\n- Use pnpm, not npm\n";
        let sql = "---\npaths:\n  - \"db/**\"\n---\n- Never edit applied migrations\n";
        std::fs::write(d.join(".claude/rules/style.md"), style).unwrap();
        std::fs::write(d.join(".claude/rules/sql.md"), sql).unwrap();
        for a in [&["init", "-q"][..], &["add", "-A"], &["commit", "-qm", "rules"]] {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(&d)
                .args(["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false"])
                .args(a)
                .status()
                .unwrap();
            assert!(ok.success());
        }
        let report = serde_json::to_value(crate::rules::scan(&d).unwrap()).unwrap();
        let claude = agent_sizes(&report).into_iter().find(|a| a.id == "claude").unwrap();
        assert_eq!((claude.standing_bytes, claude.scoped_bytes), (style.len() as u64, sql.len() as u64));
        let trend = size_history(&d, "HEAD", 10);
        assert_eq!(trend[0].standing_bytes, style.len() as u64);
        assert_eq!(trend[0].total_bytes, (style.len() + sql.len()) as u64);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn days() {
        assert_eq!(day_of(0), "1970-01-01");
        assert_eq!(day_of(1_797_382_803_012), "2026-12-16");
    }
}
