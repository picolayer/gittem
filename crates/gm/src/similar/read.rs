//! Reads a repository's issues and pull requests from GitHub and keeps their words on disk: all
//! that are open and what closed lately the first time, only what changed after that.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::words::{line, plain, terms};
use super::{Corpus, Doc, Kind, RECENT_DAYS};
use crate::forge::RepoRef;
use crate::github::{GitHub, Need};
use crate::sysdetect::now_ms;

/// At most this many of each, the latest updated: a hundred a request.
const OPEN_ISSUES: usize = 3000;
const CLOSED_ISSUES: usize = 1000;
const OPEN_PULLS: usize = 500;
const CLOSED_PULLS: usize = 500;
/// All are read again after this long: some are deleted or moved.
const FULL_MS: u64 = 30 * 86_400_000;
const DAY_MS: u64 = 86_400_000;

fn file(r: &RepoRef) -> PathBuf {
    crate::sysdetect::gittem_dir().join("cache/similar").join(format!("{}_{}_{}.json", r.host, r.owner, r.name))
}

/// What was last read of the project's repository, without asking GitHub.
pub fn kept(path: &Path) -> Option<Corpus> {
    let f = file(&crate::forge::detect(path)?);
    serde_json::from_slice(&std::fs::read(f).ok()?).ok()
}

/// Bring `old` up to date, or read all.
pub async fn read(path: &Path, old: Option<&Corpus>) -> Result<Corpus, String> {
    let gh = GitHub::open(path, "issues and pull requests to compare", Need::Bulk).await?;
    let now = now_ms();
    let new = match old.filter(|o| o.full_at + FULL_MS > now) {
        Some(o) => changed(&gh, o, now).await?,
        None => all(&gh, now).await?,
    };
    let (to, text) = (file(gh.repo()), serde_json::to_vec(&new).map_err(|e| e.to_string())?);
    // Private repositories' titles: for this user only.
    let _ = tokio::task::spawn_blocking(move || crate::files::save_private(&to, text)).await;
    Ok(new)
}

async fn all(gh: &GitHub, now: u64) -> Result<Corpus, String> {
    let since = now.saturating_sub(RECENT_DAYS * DAY_MS);
    let (oi, ci, op, cp) = tokio::try_join!(
        list(gh, Kind::Issue, "OPEN", 0, OPEN_ISSUES),
        list(gh, Kind::Issue, "CLOSED", since, CLOSED_ISSUES),
        list(gh, Kind::PullRequest, "OPEN", 0, OPEN_PULLS),
        list(gh, Kind::PullRequest, "[CLOSED, MERGED]", since, CLOSED_PULLS),
    )?;
    let nodes: Vec<(Kind, Value)> = oi.into_iter().chain(ci).chain(op).chain(cp).collect();
    let templates = templates(&nodes);
    let mut docs: Vec<Doc> = nodes.iter().map(|(k, v)| doc(*k, v, &templates)).collect();
    let mut seen = HashSet::new();
    docs.retain(|d| seen.insert(d.number));
    Ok(Corpus { read_at: now, full_at: now, docs, templates })
}

async fn changed(gh: &GitHub, old: &Corpus, now: u64) -> Result<Corpus, String> {
    // Some overlap: GitHub's lists lag behind.
    let since = old.read_at.saturating_sub(300_000);
    let (i, p) = tokio::try_join!(
        list(gh, Kind::Issue, "[OPEN, CLOSED]", since, CLOSED_ISSUES),
        list(gh, Kind::PullRequest, "[OPEN, CLOSED, MERGED]", since, CLOSED_PULLS),
    )?;
    let new: Vec<Doc> = i.iter().chain(&p).map(|(k, v)| doc(*k, v, &old.templates)).collect();
    let mut docs: HashMap<u64, Doc> = old.docs.iter().map(|d| (d.number, d.clone())).collect();
    docs.extend(new.into_iter().map(|d| (d.number, d)));
    let mut docs: Vec<Doc> = docs.into_values().filter(|d| d.recent(now)).collect();
    docs.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.number.cmp(&b.number)));
    Ok(Corpus { read_at: now, full_at: old.full_at, docs, templates: old.templates.clone() })
}

/// The latest updated of a kind, back to `since` (ms) and at most `most`.
async fn list(gh: &GitHub, kind: Kind, states: &str, since: u64, most: usize) -> Result<Vec<(Kind, Value)>, String> {
    let (field, mut own) = match kind {
        Kind::Issue => ("issues", "duplicateOf { number }"),
        Kind::PullRequest => {
            ("pullRequests", "isDraft headRefName closingIssuesReferences(first: 5) { nodes { number } }")
        }
    };
    let mut out: Vec<(Kind, Value)> = Vec::new();
    let mut after = Value::Null;
    while out.len() < most {
        let query = format!(
            "query($o: String!, $n: String!, $c: String) {{ repository(owner: $o, name: $n) {{ list: {field}(states: {states}, \
             first: 100, after: $c, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ pageInfo {{ hasNextPage endCursor }} \
             nodes {{ number title body url state createdAt updatedAt closedAt author {{ __typename login }} {own} }} }} }} }}"
        );
        let vars = json!({ "o": gh.repo().owner, "n": gh.repo().name, "c": after });
        let v = gh.graphql(&query, &vars).await?;
        let page = &v["data"]["repository"]["list"];
        let Some(nodes) = page["nodes"].as_array() else {
            let why = v["errors"][0]["message"].as_str().unwrap_or("no answer").to_string();
            // An older GitHub Enterprise doesn't know it.
            if why.contains("duplicateOf") && !own.is_empty() {
                own = "";
                continue;
            }
            return Err(format!("GitHub: {why}"));
        };
        let n = nodes.len();
        out.extend(nodes.iter().filter(|x| time(&x["updatedAt"]) >= since).map(|x| (kind, x.clone())));
        let past = nodes.last().is_none_or(|x| time(&x["updatedAt"]) < since);
        if past || n == 0 || page["pageInfo"]["hasNextPage"] != true {
            break;
        }
        after = page["pageInfo"]["endCursor"].clone();
    }
    Ok(out)
}

fn time(v: &Value) -> u64 {
    v.as_str().and_then(crate::resources::created_ms).unwrap_or(0)
}

/// The lines one in a hundred bodies has, and three at least.
fn templates(nodes: &[(Kind, Value)]) -> HashSet<u32> {
    let mut n: HashMap<u32, usize> = HashMap::new();
    for (_, v) in nodes {
        let own: HashSet<u32> = plain(v["body"].as_str().unwrap_or("")).lines().filter_map(line).collect();
        own.into_iter().for_each(|l| *n.entry(l).or_default() += 1);
    }
    let least = (nodes.len() / 100).max(3);
    n.into_iter().filter(|x| x.1 >= least).map(|x| x.0).collect()
}

pub(super) fn doc(kind: Kind, v: &Value, templates: &HashSet<u32>) -> Doc {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let number = |v: &Value| v["number"].as_u64();
    let closing = v["closingIssuesReferences"]["nodes"].as_array().into_iter().flatten().filter_map(number);
    let state = if v["isDraft"] == true && v["state"] == "OPEN" { "draft".into() } else { s("state").to_lowercase() };
    let title = s("title");
    Doc {
        kind,
        number: number(v).unwrap_or(0),
        url: s("url"),
        author: v["author"]["login"].as_str().unwrap_or("ghost").to_string(),
        state,
        created_at: time(&v["createdAt"]),
        updated_at: time(&v["updatedAt"]),
        closed_at: v["closedAt"].as_str().and_then(crate::resources::created_ms),
        branch: v["headRefName"].as_str().map(String::from),
        about: number(&v["duplicateOf"]).into_iter().chain(closing).collect(),
        bot: v["author"]["__typename"] == "Bot",
        title_terms: terms(&title, None).0,
        body_terms: terms(v["body"].as_str().unwrap_or(""), Some(templates)).0,
        title,
    }
}
