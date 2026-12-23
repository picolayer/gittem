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
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use crate::index::{Lang, Raw, RawSym, put_varint, unzigzag, zigzag};

/// Bump when symbol or occurrence extraction changes, so old packs are not reused.
pub const EXTRACT_VERSION: u32 = 8;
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

/// A repository's pack: where each parse is in its file. The parses stay on disk until a build
/// asks for one: in memory they would double what the index itself takes.
#[derive(Default)]
pub struct Pack {
    file: Option<File>,
    at: HashMap<Key, (u64, u32)>,
}

impl Pack {
    /// Reads where the parses are in a pack's file.
    fn open(path: &Path) -> anyhow::Result<Pack> {
        let mut f = File::open(path)?;
        let mut b = Vec::new();
        f.read_to_end(&mut b)?;
        Ok(Pack { at: entries(&b)?, file: Some(f) })
    }

    /// The bytes of one parse, for [`decode`].
    pub fn read(&self, key: &Key) -> Option<Vec<u8>> {
        let &(start, len) = self.at.get(key)?;
        let mut buf = vec![0; len as usize];
        read_at(self.file.as_ref()?, &mut buf, start).ok()?;
        Some(buf)
    }
}

#[cfg(unix)]
fn read_at(f: &File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, at)
}

#[cfg(windows)]
fn read_at(f: &File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        match std::os::windows::fs::FileExt::seek_read(f, &mut buf[done..], at + done as u64)? {
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            n => done += n,
        }
    }
    Ok(())
}

/// The pack's name: the origin remote normalized (`github.com/org/repo`), so worktrees and
/// teammates' clones agree; a repo without an origin falls back to its path.
pub fn repo_id(root: &Path) -> String {
    match crate::gitstate::origin(root) {
        Some(u) => normalize_remote(&u),
        None => root.to_string_lossy().into_owned(),
    }
}

/// `git@github.com:org/repo.git`, `https://user@github.com/org/repo` → `github.com/org/repo`.
pub fn normalize_remote(url: &str) -> String {
    let mut s = url.trim().trim_end_matches('/').trim_end_matches(".git").to_string();
    if let Some(i) = s.find("://") {
        s = s[i + 3..].to_string();
    } else if let Some((host, path)) = s.split_once(':')
        && !host.contains('/')
    {
        s = format!("{host}/{path}");
    }
    if let Some(i) = s.find('@')
        && !s[..i].contains('/')
    {
        s = s[i + 1..].to_string();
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

/// The repo's pack, opened once per process.
pub fn get(repo: &str) -> Arc<Pack> {
    if disabled() {
        return Default::default();
    }
    if let Some(l) = loaded().lock().unwrap().get(repo) {
        return l.pack.clone();
    }
    let t = Instant::now();
    let pack = Pack::open(&pack_file(repo)).unwrap_or_default();
    if !pack.at.is_empty() {
        tracing::info!("parse cache: {} parses for {repo} found in {} ms", pack.at.len(), t.elapsed().as_millis());
    }
    let pack = Arc::new(pack);
    loaded().lock().unwrap().entry(repo.to_string()).or_insert(Loaded { pack: pack.clone(), written_at: None });
    pack
}

/// Replace the repo's pack, in the background, with the parses `add` writes (those of the index
/// just built). Rewrites at most every few minutes unless `force` (a cold build).
pub fn put(repo: &str, force: bool, add: impl FnOnce(&mut Writer) -> std::io::Result<()> + Send + 'static) {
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
    }
    let repo = repo.to_string();
    std::thread::spawn(move || {
        let path = pack_file(&repo);
        match write(&path, add) {
            Ok(pack) => {
                if let Some(l) = loaded().lock().unwrap().get_mut(&repo) {
                    l.pack = Arc::new(pack);
                }
            }
            Err(e) => tracing::warn!("parse cache: writing {}: {e}", path.display()),
        }
    });
}

// --- encoding ---

/// Writes a pack's file, one parse at a time.
pub struct Writer {
    out: std::io::BufWriter<File>,
    /// How much is written.
    len: u64,
    at: HashMap<Key, (u64, u32)>,
    buf: Vec<u8>,
}

fn write(path: &Path, add: impl FnOnce(&mut Writer) -> std::io::Result<()>) -> std::io::Result<Pack> {
    crate::files::create_atomic(path, |f| {
        let mut w = Writer { out: std::io::BufWriter::new(f), len: HEADER, at: HashMap::new(), buf: Vec::new() };
        w.out.write_all(MAGIC)?;
        w.out.write_all(&EXTRACT_VERSION.to_le_bytes())?;
        w.out.write_all(&[0; 8])?;
        add(&mut w)?;
        // How many there are is known now: files with the same content share one.
        w.out.seek(SeekFrom::Start(HEADER - 8))?;
        w.out.write_all(&(w.at.len() as u64).to_le_bytes())?;
        Ok(Pack { file: Some(w.out.into_inner().map_err(|e| e.into_error())?), at: w.at })
    })
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// Each language's number in the cache: new ones go at the end.
const LANGS: [Lang; 12] = Lang::ALL;

/// Bytes before the first entry.
const HEADER: u64 = 16;
/// Bytes of an entry before its parse: its key and language.
const ENTRY_HEAD: usize = 33;

impl Writer {
    pub fn add(&mut self, key: &Key, lang: Lang, p: &Raw<'_>) -> std::io::Result<()> {
        if self.at.contains_key(key) {
            return Ok(());
        }
        let out = &mut self.buf;
        out.clear();
        out.extend_from_slice(key);
        out.push(LANGS.iter().position(|l| *l == lang).unwrap_or(0) as u8);
        encode(out, p);
        self.out.write_all(out)?;
        self.at.insert(*key, (self.len + ENTRY_HEAD as u64, (out.len() - ENTRY_HEAD) as u32));
        self.len += out.len() as u64;
        Ok(())
    }
}

fn encode(out: &mut Vec<u8>, p: &Raw<'_>) {
    put_varint(out, p.syms.len() as u64);
    for s in &p.syms {
        put_str(out, s.name);
        put_str(out, s.kind);
        put_varint(out, s.line.into());
        put_varint(out, s.end_line.into());
        match s.container {
            Some(c) => {
                out.push(1);
                put_str(out, c);
            }
            None => out.push(0),
        }
        put_str(out, s.sig);
        put_str(out, s.doc);
    }
    put_varint(out, p.names.len() as u64);
    for n in &p.names {
        put_str(out, n);
    }
    put_varint(out, p.occ.len() as u64);
    let mut prev = 0i64;
    for &(n, line, col) in &p.occ {
        put_varint(out, n.into());
        put_varint(out, zigzag(i64::from(line) - prev));
        prev = i64::from(line);
        put_varint(out, col.into());
    }
}

struct Rd<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Rd<'a> {
    fn bytes(&mut self, n: usize) -> anyhow::Result<&'a [u8]> {
        let end = self.i.checked_add(n).ok_or_else(|| anyhow::anyhow!("truncated"))?;
        let s = self.b.get(self.i..end).ok_or_else(|| anyhow::anyhow!("truncated"))?;
        self.i = end;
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
    fn str(&mut self) -> anyhow::Result<&'a str> {
        Ok(std::str::from_utf8(self.skip_str()?)?)
    }
    fn skip_str(&mut self) -> anyhow::Result<&'a [u8]> {
        let n = self.var()? as usize;
        self.bytes(n)
    }
    /// Passes over one parse, as `encode` writes it.
    fn skip_parse(&mut self) -> anyhow::Result<()> {
        for _ in 0..self.var()? {
            self.skip_str()?;
            self.skip_str()?;
            self.var()?;
            self.var()?;
            if self.bytes(1)?[0] == 1 {
                self.skip_str()?;
            }
            self.skip_str()?;
            self.skip_str()?;
        }
        for _ in 0..self.var()? {
            self.skip_str()?;
        }
        for _ in 0..self.var()? {
            self.var()?;
            self.var()?;
            self.var()?;
        }
        Ok(())
    }
}

/// How many parses a pack's bytes hold; an error when they aren't a pack.
pub fn count(b: &[u8]) -> anyhow::Result<usize> {
    Ok(entries(b)?.len())
}

/// Where each parse is in a pack's bytes.
fn entries(b: &[u8]) -> anyhow::Result<HashMap<Key, (u64, u32)>> {
    let mut r = Rd { b, i: 0 };
    anyhow::ensure!(r.bytes(4)? == MAGIC, "not a parse pack");
    let ver = u32::from_le_bytes(r.bytes(4)?.try_into()?);
    anyhow::ensure!(ver == EXTRACT_VERSION, "parse pack version {ver}, want {EXTRACT_VERSION}");
    let n = u64::from_le_bytes(r.bytes(8)?.try_into()?);
    let mut at = HashMap::new();
    for _ in 0..n {
        let key: Key = r.bytes(32)?.try_into()?;
        r.bytes(1)?;
        let start = r.i;
        r.skip_parse()?;
        at.insert(key, (start as u64, (r.i - start) as u32));
    }
    Ok(at)
}

/// A parse as [`Pack::read`] gives it.
pub fn decode(b: &[u8]) -> anyhow::Result<Raw<'_>> {
    let mut r = Rd { b, i: 0 };
    let mut syms = Vec::new();
    for _ in 0..r.var()? {
        let (name, kind) = (r.str()?, r.str()?);
        let (line, end_line) = (r.var()? as u32, r.var()? as u32);
        let container = if r.bytes(1)?[0] == 1 { Some(r.str()?) } else { None };
        syms.push(RawSym { name, kind, line, end_line, container, sig: r.str()?, doc: r.str()? });
    }
    let mut names = Vec::new();
    for _ in 0..r.var()? {
        names.push(r.str()?);
    }
    let mut occ = Vec::new();
    let mut line = 0i64;
    for _ in 0..r.var()? {
        let n = r.var()? as u32;
        anyhow::ensure!((n as usize) < names.len(), "no such name");
        line += unzigzag(r.var()?);
        occ.push((n, line as u32, r.var()? as u32));
    }
    Ok(Raw { syms, names, occ })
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
        let d = std::env::temp_dir().join(format!("gm-pack-{}", uuid::Uuid::new_v4().simple()));
        let path = d.join("a.pack");
        let raw = Raw {
            syms: vec![RawSym {
                name: "a",
                kind: "function",
                line: 1,
                end_line: 3,
                container: Some("X"),
                sig: "fn a()",
                doc: "",
            }],
            names: vec!["a", "bb"],
            occ: vec![(0, 5, 2), (1, 2, 9), (0, 400, 1)],
        };
        let (one, two) = (key(Lang::Rust, b"fn a() {}"), key(Lang::Go, b"package x"));
        let empty = Raw { syms: vec![], names: vec![], occ: vec![] };
        let written = write(&path, |w| {
            w.add(&one, Lang::Rust, &raw)?;
            w.add(&two, Lang::Go, &empty)?;
            w.add(&one, Lang::Rust, &raw)
        })
        .unwrap();
        // The pack a process wrote and the one another reads say the same.
        let read = Pack::open(&path).unwrap();
        assert_eq!(read.at.len(), 2);
        assert_eq!(read.at, written.at);
        let b = read.read(&one).unwrap();
        let e = decode(&b).unwrap();
        assert_eq!(e.occ, raw.occ);
        assert_eq!((e.syms[0].container, e.syms[0].sig, e.names), (Some("X"), "fn a()", vec!["a", "bb"]));
        assert!(decode(&read.read(&two).unwrap()).unwrap().syms.is_empty());
        assert!(read.read(&key(Lang::C, b"")).is_none());
        assert!(decode(&b[..b.len() - 1]).is_err(), "cut short");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
