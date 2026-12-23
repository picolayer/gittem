//! Which version of an extension may run. A person trusts one exact content of its folder; gm
//! keeps a copy of it and runs that copy. A checkout's own version runs when it is the one trusted
//! last. Any other checkout gets the version merged on the default branch, when a person trusted
//! that one. So an agent can't change what runs by editing the folder, nor by putting back an
//! older version that asked for less approval.
//!
//! Like everything in gittem's data folder, another program running as the same user can write
//! these files: trust stops code from running unasked, not a program that forges the answer.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use super::manifest::{self, Manifest};
use super::permissions;
use super::version::{self, Version};
use super::{FOLDER, MANIFEST, Place};
use crate::sysdetect::now_ms;
use crate::text::{command_line, visible};

/// Versions remembered per extension, for the default branch to fall back to.
const KEEP: usize = 5;

/// A version a person trusted, and enough of it to say what a later one changes.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Trusted {
    pub hash: String,
    pub at: u64,
    pub manifest: String,
    /// The hash of each file.
    pub files: BTreeMap<String, String>,
}

type Store = BTreeMap<String, Vec<Trusted>>;

fn store_file(place: &Place) -> PathBuf {
    place.dir.join("trust.json")
}

fn load(place: &Place) -> Store {
    let text = std::fs::read_to_string(store_file(place)).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

fn save(place: &Place, s: &Store) -> Result<()> {
    crate::files::write_private(&store_file(place), &serde_json::to_vec(s)?).context("saving what is trusted")
}

/// Which copy of the repository a version came from.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum From {
    /// This checkout's files.
    Checkout,
    /// The default branch, as merged.
    Merged,
}

/// An extension: the versions there are, and what a person trusted.
pub struct Found {
    pub id: String,
    pub here: Option<Version>,
    pub merged: Option<Version>,
    /// Oldest first.
    pub trusted: Vec<Trusted>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// The version in front of you runs.
    Trusted,
    /// It differs from what was trusted.
    Changed,
    /// Nobody trusted any version.
    New,
    /// Its manifest has problems.
    Invalid,
}

impl Found {
    /// The version in front of you: the checkout's, else the merged one.
    pub fn version(&self) -> Option<&Version> {
        self.here.as_ref().or(self.merged.as_ref())
    }
    /// The version that runs from this checkout, if any does.
    pub fn runs(&self) -> Option<(&Version, &Manifest, From)> {
        let last = self.trusted.last()?;
        let here = self.here.as_ref().filter(|v| v.hash == last.hash).map(|v| (v, From::Checkout));
        let merged = || self.merged.as_ref().filter(|v| self.trusted.iter().any(|t| t.hash == v.hash));
        let (v, from) = here.or_else(|| merged().map(|v| (v, From::Merged)))?;
        Some((v, v.manifest.as_ref().ok()?, from))
    }
    pub fn state(&self) -> State {
        let Some(v) = self.version() else { return State::New };
        if v.manifest.is_err() {
            State::Invalid
        } else if self.runs().is_some_and(|(r, ..)| r.hash == v.hash) {
            State::Trusted
        } else if self.trusted.is_empty() {
            State::New
        } else {
            State::Changed
        }
    }
    /// What `v` changes against the version trusted last.
    pub fn changes(&self, v: &Version) -> Option<Changes> {
        self.trusted.last().filter(|t| t.hash != v.hash).map(|t| changes(t, v))
    }
}

/// Every extension of the checkout and of the default branch.
pub fn all(place: &Place) -> Result<Vec<Found>> {
    let mut here = version::working(&place.checkout)?;
    let merged: Arc<_> = version::merged(&place.main)?;
    let mut trusted = load(place);
    let mut ids: Vec<String> = here.keys().chain(merged.keys()).cloned().collect();
    ids.sort_unstable();
    ids.dedup();
    let found = ids.into_iter().map(|id| Found {
        here: here.remove(&id),
        merged: merged.get(&id).cloned(),
        trusted: trusted.remove(&id).unwrap_or_default(),
        id,
    });
    Ok(found.collect())
}

pub fn find(place: &Place, id: &str) -> Result<Found> {
    let mut all = all(place)?;
    match all.iter().position(|f| f.id == id) {
        Some(i) => Ok(all.swap_remove(i)),
        None if all.is_empty() => bail!("no extension `{id}`: this repository has none in {FOLDER}"),
        None => {
            bail!("no extension `{id}`; there are {}", all.iter().map(|f| f.id.as_str()).collect::<Vec<_>>().join(", "))
        }
    }
}

/// A version ready to run: its manifest, and the folder with gm's copy of it.
#[derive(Clone, Debug)]
pub struct Usable {
    pub id: String,
    pub hash: String,
    pub manifest: Manifest,
    pub from: From,
    pub dir: PathBuf,
}

fn copy_of(place: &Place, id: &str, hash: &str) -> PathBuf {
    place.dir.join(id).join(&hash[..16])
}

impl Found {
    /// What runs, unpacked; or why nothing does and what to do about it.
    pub fn usable(&self, place: &Place) -> Result<Usable> {
        let id = &self.id;
        let Some((v, m, from)) = self.runs() else {
            return Err(match self.state() {
                State::Invalid => anyhow!("{id} can't run: its manifest has problems (`gm ext validate {id}`)"),
                State::Changed => anyhow!(
                    "{id} changed since a person trusted it: a person has to look at the change and run `gm ext trust {id}`, or trust it on the Extensions page"
                ),
                _ => anyhow!(
                    "nobody has trusted {id} on this machine yet: a person has to run `gm ext trust {id}`, or trust it on the Extensions page"
                ),
            });
        };
        let dir = copy_of(place, id, &v.hash);
        v.unpack(&dir)?;
        Ok(Usable { id: id.clone(), hash: v.hash.clone(), manifest: m.clone(), from, dir })
    }
}

/// Trust exactly the version with this hash, which the person was shown.
pub fn trust(place: &Place, id: &str, hash: &str) -> Result<()> {
    let f = find(place, id)?;
    let v = [&f.here, &f.merged].into_iter().flatten().find(|v| v.hash == hash);
    let v = v.ok_or_else(|| anyhow!("{id} changed while you were looking at it: look again"))?;
    if let Err(p) = &v.manifest {
        bail!("{id} can't be trusted, its manifest has problems: {}", p[0]);
    }
    let t = Trusted {
        hash: v.hash.clone(),
        at: now_ms(),
        manifest: v.files.get(MANIFEST).map(|f| String::from_utf8_lossy(&f.bytes).into_owned()).unwrap_or_default(),
        files: v.files.iter().map(|(p, f)| (p.clone(), file_hash(f))).collect(),
    };
    v.unpack(&copy_of(place, id, hash))?;
    let mut s = load(place);
    let list = s.entry(id.to_string()).or_default();
    list.retain(|t| t.hash != hash);
    list.push(t);
    list.drain(..list.len().saturating_sub(KEEP));
    let kept: Vec<PathBuf> = list.iter().map(|t| copy_of(place, id, &t.hash)).collect();
    save(place, &s)?;
    // Copies of versions that can't run any more, with what their builds made.
    for e in std::fs::read_dir(place.dir.join(id)).into_iter().flatten().flatten() {
        let old = e.file_name().to_str().is_some_and(|n| n.len() == 16 && n.bytes().all(|b| b.is_ascii_hexdigit()));
        if old && !kept.contains(&e.path()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
    Ok(())
}

/// Take trust back: no version of it runs. False when none was trusted.
pub fn untrust(place: &Place, id: &str) -> Result<bool> {
    let mut s = load(place);
    let had = s.remove(id).is_some();
    if had {
        save(place, &s)?;
        super::log::write(place, &super::log::Entry::new("you".into(), id, "", "untrust", "ok"));
    }
    Ok(had)
}

/// The hooks of every version that runs, with its extension's id.
pub fn hooks(place: &Place) -> Vec<(String, manifest::Hook)> {
    // Asked for on every event: most repositories never trusted one.
    if !place.dir.join("trust.json").exists() {
        return Vec::new();
    }
    let all = all(place).unwrap_or_default();
    let of = |f: &Found| {
        let hooks = f.runs().map(|(_, m, _)| m.surfaces.hooks.clone()).unwrap_or_default();
        hooks.into_iter().map(|h| (f.id.clone(), h)).collect::<Vec<_>>()
    };
    all.iter().flat_map(of).collect()
}

/// Whether this version may still run, for one that is running.
pub fn is_trusted(place: &Place, id: &str, hash: &str) -> bool {
    load(place).get(id).is_some_and(|l| l.iter().any(|t| t.hash == hash))
}

fn file_hash(f: &version::File) -> String {
    let mode = if f.executable { "x" } else { "-" };
    format!("{mode}{}", &blake3::hash(&f.bytes).to_hex()[..32])
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Change {
    pub what: String,
    pub before: String,
    pub after: String,
}

/// What a version changes against the trusted one: what it may do first, then its files.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Changes {
    pub manifest: Vec<Change>,
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

fn changes(t: &Trusted, v: &Version) -> Changes {
    let mut out = Changes::default();
    let now: BTreeMap<&String, String> = v.files.iter().map(|(p, f)| (p, file_hash(f))).collect();
    for (p, h) in &now {
        match t.files.get(*p) {
            None => out.added.push(p.to_string()),
            Some(old) if old != h => out.changed.push(p.to_string()),
            _ => {}
        }
    }
    out.removed = t.files.keys().filter(|p| !now.contains_key(p)).cloned().collect();
    if let (Ok(old), Ok(new)) = (manifest::parse(&t.manifest), &v.manifest) {
        let pairs = facts(&old).into_iter().zip(facts(new));
        out.manifest = pairs
            .filter(|((_, a), (_, b))| a != b)
            .map(|((what, before), (_, after))| Change { what: what.into(), before, after })
            .collect();
    }
    out
}

/// A command of the manifest, on one line and with its arguments told apart.
pub fn shown(command: &[String]) -> String {
    visible(&command_line(command))
}

/// What a person decides on, one line each: the same lines for every manifest, so two compare.
fn facts(m: &Manifest) -> Vec<(&'static str, String)> {
    let or_none = |s: String| if s.is_empty() { "none".to_string() } else { s };
    let build: Vec<String> = m.runtime.build.iter().map(|c| shown(c)).collect();
    let hooks: Vec<String> = m.surfaces.hooks.iter().map(|h| format!("{} calls {}", h.on, h.tool)).collect();
    let approval: Vec<&str> = m.agent.approval.keys().map(String::as_str).collect();
    let mut out = vec![("runs", shown(&m.runtime.command)), ("builds with", or_none(build.join("; ")))];
    out.extend(permissions::describe(m).into_iter().map(|p| (p.kind, p.asks)));
    out.push(("hooks", or_none(hooks.join("; "))));
    out.push(("needs approval", or_none(approval.join(", "))));
    out
}

impl Changes {
    pub fn render(&self) -> String {
        let mut s = String::new();
        for c in &self.manifest {
            s.push_str(&format!("  {}: {}  ->  {}\n", c.what, c.before, c.after));
        }
        for (what, files) in [("added", &self.added), ("changed", &self.changed), ("removed", &self.removed)] {
            // All of them: the one that matters could be the last.
            if !files.is_empty() {
                s.push_str(&format!("  files {what}: {}\n", files.join(", ")));
            }
        }
        s
    }
}

/// What trusting a manifest lets it do, for the person asked.
pub fn summary(m: &Manifest) -> String {
    let mut s = String::new();
    let facts = facts(m);
    for (what, v) in facts.iter().filter(|(w, v)| matches!(*w, "runs" | "builds with" | "hooks") && v != "none") {
        s.push_str(&format!("  {what}: {v}\n"));
    }
    s.push_str(&permissions::render(m));
    let approval: Vec<&str> = m.agent.approval.keys().map(String::as_str).collect();
    s.push_str(&match approval.as_slice() {
        [] => "  Agents can call all of its tools without asking.\n".to_string(),
        l => format!("  Agents wait for a person's yes to call: {}\n", l.join(", ")),
    });
    s
}
