//! Parse results kept on disk, keyed by file content.
//!
//! A cold index (hub start, a new worktree, a new machine) used to run tree-sitter on every
//! file. Parses are now stored in a pack per repository, keyed by the blake3 hash of the
//! file's content and language, so a cold index only reads and hashes files and re-parses
//! the ones that changed. The pack is named after the repository's origin (not its path), so
//! every worktree of a repo shares one pack, and a teammate's hub can serve theirs.
//!
//! Format (little-endian, varints for counts and positions):
//!   "GMPC" u32 version u64 entries
//!   entry: key[32] lang:u8 nsyms (name kind line end_line has_container [container] sig doc)*
//!          nnames (name)* nocc (name line_delta col)*

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use crate::index::Lang;

/// Bump when symbol or occurrence extraction changes, so old packs are not reused.
pub const EXTRACT_VERSION: u32 = 5;
const MAGIC: &[u8; 4] = b"GMPC";

pub type Key = [u8; 32];

pub fn key(lang: Lang, content: &[u8]) -> Key {
    let mut h = blake3::Hasher::new();
    h.update(&EXTRACT_VERSION.to_le_bytes());
    h.update(lang.name().as_bytes());
    h.update(&[0]);
    h.update(content);
    *h.finalize().as_bytes()
}

/// A symbol without its path and id (both depend on where the file is, not what it holds).
#[derive(Clone)]
pub struct SymRec {
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub end_line: u32,
    pub container: Option<String>,
    /// Declaration header (empty: none) and first line of its doc comment (empty: none).
    pub sig: String,
    pub doc: String,
}

pub struct Entry {
    pub lang: Lang,
    pub syms: Vec<SymRec>,
    pub names: Vec<String>,
    pub occ: Vec<(u32, u32, u32)>,
}

pub type Pack = HashMap<Key, Arc<Entry>>;

/// The pack's name: the origin remote normalized (`github.com/org/repo`), so worktrees and
/// teammates' clones agree; a repo without an origin falls back to its path.
pub fn repo_id(root: &Path) -> String {
    let url = std::process::Command::new(crate::sysdetect::git())
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["-c", "core.fsmonitor=false", "-C"])
        .arg(root)
        .args(["remote", "get-url", "origin"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    match url {
        Some(u) => normalize_remote(&u),
        None => root.to_string_lossy().into_owned(),
    }
}

/// `git@github.com:org/repo.git`, `https://user@github.com/org/repo` → `github.com/org/repo`.
pub fn normalize_remote(url: &str) -> String {
    let mut s = url.trim().trim_end_matches('/').trim_end_matches(".git").to_string();
    if let Some(i) = s.find("://") {
        s = s[i + 3..].to_string();
    } else if let Some((host, path)) = s.split_once(':') {
        if !host.contains('/') {
            s = format!("{host}/{path}");
        }
    }
    if let Some(i) = s.find('@') {
        if !s[..i].contains('/') {
            s = s[i + 1..].to_string();
        }
    }
    s.to_ascii_lowercase()
}

/// Off in unit tests (they must not write to ~/.gittem) and with `GITTEM_PARSE_CACHE=0`.
fn disabled() -> bool {
    cfg!(test) || std::env::var("GITTEM_PARSE_CACHE").is_ok_and(|v| v == "0")
}

pub fn pack_file(repo: &str) -> PathBuf {
    let h = blake3::hash(repo.as_bytes()).to_hex();
    crate::sysdetect::gittem_dir().join("cache").join("parse").join(format!("{}.pack", &h[..20]))
}

struct Loaded {
    pack: Arc<Pack>,
    written_at: Option<Instant>,
}

fn loaded() -> &'static Mutex<HashMap<String, Loaded>> {
    static L: OnceLock<Mutex<HashMap<String, Loaded>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// The repo's pack, read from disk once per process.
pub fn get(repo: &str) -> Arc<Pack> {
    if disabled() {
        return Default::default();
    }
    if let Some(l) = loaded().lock().unwrap().get(repo) {
        return l.pack.clone();
    }
    let t = Instant::now();
    let pack = std::fs::read(pack_file(repo)).ok().and_then(|b| decode(&b).ok()).unwrap_or_default();
    if !pack.is_empty() {
        tracing::info!("parse cache: {} parses for {repo} read in {} ms", pack.len(), t.elapsed().as_millis());
    }
    let pack = Arc::new(pack);
    loaded().lock().unwrap().entry(repo.to_string()).or_insert(Loaded { pack: pack.clone(), written_at: None });
    pack
}

/// Replace the repo's pack with `entries` (the parses of the index just built) and write it in
/// the background. Rewrites at most every few minutes unless `force` (a cold build).
pub fn put(repo: &str, entries: Pack, force: bool) {
    if disabled() {
        return;
    }
    {
        let mut l = loaded().lock().unwrap();
        let cur = l.entry(repo.to_string()).or_insert(Loaded { pack: Default::default(), written_at: None });
        if !force && cur.written_at.is_some_and(|w| w.elapsed().as_secs() < 300) {
            return;
        }
        cur.written_at = Some(Instant::now());
        cur.pack = Arc::new(entries);
    }
    let repo = repo.to_string();
    std::thread::spawn(move || {
        let pack = loaded().lock().unwrap().get(&repo).map(|l| l.pack.clone());
        if let Some(pack) = pack {
            let path = pack_file(&repo);
            if let Err(e) = write_atomic(&path, &encode(&pack)) {
                tracing::warn!("parse cache: writing {}: {e}", path.display());
            }
        }
    });
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::File::create(&tmp)?.write_all(bytes)?;
    std::fs::rename(&tmp, path)
}

// --- encoding ---

fn put_var(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_var(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

const LANGS: [Lang; 7] =
    [Lang::Rust, Lang::Python, Lang::TypeScript, Lang::Tsx, Lang::JavaScript, Lang::Go, Lang::CSharp];

pub fn encode(pack: &Pack) -> Vec<u8> {
    let mut out = Vec::with_capacity(pack.len() * 2048);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&EXTRACT_VERSION.to_le_bytes());
    out.extend_from_slice(&(pack.len() as u64).to_le_bytes());
    for (k, e) in pack {
        out.extend_from_slice(k);
        out.push(LANGS.iter().position(|l| *l == e.lang).unwrap_or(0) as u8);
        put_var(&mut out, e.syms.len() as u64);
        for s in &e.syms {
            put_str(&mut out, &s.name);
            put_str(&mut out, &s.kind);
            put_var(&mut out, s.line as u64);
            put_var(&mut out, s.end_line as u64);
            match &s.container {
                Some(c) => {
                    out.push(1);
                    put_str(&mut out, c);
                }
                None => out.push(0),
            }
            put_str(&mut out, &s.sig);
            put_str(&mut out, &s.doc);
        }
        put_var(&mut out, e.names.len() as u64);
        for n in &e.names {
            put_str(&mut out, n);
        }
        put_var(&mut out, e.occ.len() as u64);
        let mut prev = 0i64;
        for &(n, line, col) in &e.occ {
            put_var(&mut out, n as u64);
            let d = line as i64 - prev;
            put_var(&mut out, ((d << 1) ^ (d >> 63)) as u64);
            prev = line as i64;
            put_var(&mut out, col as u64);
        }
    }
    out
}

struct Rd<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Rd<'a> {
    fn bytes(&mut self, n: usize) -> anyhow::Result<&'a [u8]> {
        let s = self.b.get(self.i..self.i + n).ok_or_else(|| anyhow::anyhow!("truncated"))?;
        self.i += n;
        Ok(s)
    }
    fn var(&mut self) -> anyhow::Result<u64> {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let b = *self.b.get(self.i).ok_or_else(|| anyhow::anyhow!("truncated"))?;
            self.i += 1;
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
            anyhow::ensure!(shift < 64, "bad varint");
        }
    }
    fn str(&mut self) -> anyhow::Result<String> {
        let n = self.var()? as usize;
        Ok(std::str::from_utf8(self.bytes(n)?)?.to_string())
    }
}

pub fn decode(b: &[u8]) -> anyhow::Result<Pack> {
    let mut r = Rd { b, i: 0 };
    anyhow::ensure!(r.bytes(4)? == MAGIC, "not a parse pack");
    let ver = u32::from_le_bytes(r.bytes(4)?.try_into()?);
    anyhow::ensure!(ver == EXTRACT_VERSION, "parse pack version {ver}, want {EXTRACT_VERSION}");
    let n = u64::from_le_bytes(r.bytes(8)?.try_into()?) as usize;
    let mut pack = HashMap::with_capacity(n);
    for _ in 0..n {
        let key: Key = r.bytes(32)?.try_into()?;
        let lang = *LANGS.get(r.bytes(1)?[0] as usize).ok_or_else(|| anyhow::anyhow!("bad lang"))?;
        let ns = r.var()? as usize;
        let mut syms = Vec::with_capacity(ns);
        for _ in 0..ns {
            let name = r.str()?;
            let kind = r.str()?;
            let line = r.var()? as u32;
            let end_line = r.var()? as u32;
            let container = if r.bytes(1)?[0] == 1 { Some(r.str()?) } else { None };
            let sig = r.str()?;
            let doc = r.str()?;
            syms.push(SymRec { name, kind, line, end_line, container, sig, doc });
        }
        let nn = r.var()? as usize;
        let mut names = Vec::with_capacity(nn);
        for _ in 0..nn {
            names.push(r.str()?);
        }
        let no = r.var()? as usize;
        let mut occ = Vec::with_capacity(no);
        let mut prev = 0i64;
        for _ in 0..no {
            let name = r.var()? as u32;
            let z = r.var()? as i64;
            let line = prev + ((z >> 1) ^ -(z & 1));
            prev = line;
            let col = r.var()? as u32;
            occ.push((name, line as u32, col));
        }
        pack.insert(key, Arc::new(Entry { lang, syms, names, occ }));
    }
    Ok(pack)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes_normalize_to_one_id() {
        for u in [
            "git@github.com:Org/Repo.git",
            "https://github.com/org/repo",
            "https://user@github.com/org/repo.git/",
            "ssh://git@github.com/org/repo.git",
        ] {
            assert_eq!(normalize_remote(u), "github.com/org/repo", "{u}");
        }
    }

    #[test]
    fn pack_round_trips() {
        let mut p = Pack::new();
        p.insert(
            key(Lang::Rust, b"fn a() {}"),
            Arc::new(Entry {
                lang: Lang::Rust,
                syms: vec![SymRec {
                    name: "a".into(),
                    kind: "function".into(),
                    line: 1,
                    end_line: 3,
                    container: Some("X".into()),
                    sig: "fn a()".into(),
                    doc: String::new(),
                }],
                names: vec!["a".into(), "bb".into()],
                occ: vec![(0, 5, 2), (1, 2, 9), (0, 400, 1)],
            }),
        );
        let d = decode(&encode(&p)).unwrap();
        let e = d.values().next().unwrap();
        assert_eq!(e.occ, vec![(0, 5, 2), (1, 2, 9), (0, 400, 1)]);
        assert_eq!(e.syms[0].container.as_deref(), Some("X"));
        assert_eq!(e.names, vec!["a", "bb"]);
    }
}
