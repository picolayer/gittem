//! One file's parse, packed: symbols as fixed-size records over one string, and identifier
//! occurrences as varints, grouped by name. An index of a large repository holds millions of
//! occurrences and hundreds of thousands of symbols, so what one takes is what the hub takes.

use std::collections::HashMap;

use serde::{Serialize, Serializer};

use super::names::{NONE, Names};
use super::text::{Source, Text};
use super::{FileParse, Lang, Symbol, explore};

/// One file as the index holds it. Kept between reindexes and reused while the file is unchanged.
pub struct Parsed {
    pub path: String,
    pub lang: Lang,
    /// How many lines the file has.
    pub lines: u32,
    pub(super) size: u64,
    pub(super) mtime_ns: i128,
    pub(super) text: Text,
    pub(super) syms: Symbols,
    pub(super) uses: Uses,
    /// Content key in the parse cache.
    pub(super) key: crate::parse_cache::Key,
    /// Search terms, made on the first full-text search and kept while the file is unchanged.
    pub(super) terms: explore::TermsCell,
}

impl Parsed {
    /// The file's text when it was indexed. Decompressed each time: keep it while reading a file.
    pub fn text(&self) -> Source {
        self.text.get()
    }
}

/// A symbol's id: `s` and 12 hex digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SymId(u64);

impl SymId {
    pub(super) fn parse(s: &str) -> Option<SymId> {
        let hex = s.strip_prefix('s').filter(|h| h.len() == 12)?;
        let lower = hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        lower.then(|| u64::from_str_radix(hex, 16).ok().map(SymId)).flatten()
    }
}

impl std::fmt::Display for SymId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "s{:012x}", self.0)
    }
}

impl std::fmt::Debug for SymId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self}")
    }
}

impl Serialize for SymId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// Gives the symbols of the file `path` their ids, in file order: the same path, container, name
/// and kind (plus an ordinal for duplicates) give the same id.
pub(super) struct Ids<'a> {
    path: &'a str,
    seen: HashMap<String, usize>,
}

impl<'a> Ids<'a> {
    pub(super) fn of(path: &'a str) -> Ids<'a> {
        Ids { path, seen: HashMap::new() }
    }

    pub(super) fn next(&mut self, container: Option<&str>, name: &str, kind: &str) -> SymId {
        let key = format!("{}\0{}\0{name}\0{kind}", self.path, container.unwrap_or(""));
        let mut h = blake3::Hasher::new();
        h.update(key.as_bytes());
        let n = self.seen.entry(key).or_default();
        h.update(format!("\0{n}").as_bytes());
        *n += 1;
        let mut first = [0u8; 8];
        first[2..].copy_from_slice(&h.finalize().as_bytes()[..6]);
        SymId(u64::from_be_bytes(first))
    }
}

/// A symbol in the index: what [`Symbol`] holds, borrowed from it.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Sym<'a> {
    pub id: SymId,
    pub name: &'a str,
    pub kind: &'a str,
    pub lang: &'static str,
    pub path: &'a str,
    pub line: usize,
    pub end_line: usize,
    pub container: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sig: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc: Option<&'a str>,
}

impl Sym<'_> {
    /// `Container.name`, or the name.
    pub fn qualified(&self) -> String {
        super::qualified(self.container, self.name)
    }

    pub fn to_symbol(self) -> Symbol {
        Symbol {
            id: self.id.to_string(),
            name: self.name.to_string(),
            kind: self.kind.to_string(),
            lang: self.lang.to_string(),
            path: self.path.to_string(),
            line: self.line,
            end_line: self.end_line,
            container: self.container.map(str::to_string),
            sig: self.sig.map(str::to_string),
            doc: self.doc.map(str::to_string),
        }
    }
}

/// A symbol before it is packed, from tree-sitter or from the parse cache. An empty `sig` or
/// `doc` is none.
pub(crate) struct RawSym<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub line: u32,
    pub end_line: u32,
    pub container: Option<&'a str>,
    pub sig: &'a str,
    pub doc: &'a str,
}

/// A file's parse before it is packed: its symbols, its distinct identifiers, and (index of the
/// identifier, line, column) occurrences.
pub(crate) struct Raw<'a> {
    pub syms: Vec<RawSym<'a>>,
    pub names: Vec<&'a str>,
    pub occ: Vec<(u32, u32, u32)>,
}

impl<'a> From<&'a FileParse> for Raw<'a> {
    fn from(p: &'a FileParse) -> Raw<'a> {
        let sym = |s: &'a Symbol| RawSym {
            name: &s.name,
            kind: &s.kind,
            line: s.line as u32,
            end_line: s.end_line as u32,
            container: s.container.as_deref(),
            sig: s.sig.as_deref().unwrap_or(""),
            doc: s.doc.as_deref().unwrap_or(""),
        };
        Raw {
            syms: p.syms.iter().map(sym).collect(),
            names: p.names.iter().map(String::as_str).collect(),
            occ: p.occ.clone(),
        }
    }
}

struct SymRec {
    id: SymId,
    /// Numbers in `Names`; `container` is `NONE` at the top level.
    name: u32,
    kind: u32,
    container: u32,
    line: u32,
    end_line: u32,
    /// Where its declaration and its doc line end in `Symbols::text`. The declaration starts
    /// where the previous symbol's doc line ends.
    sig_end: u32,
    doc_end: u32,
}

pub(super) struct Symbols {
    recs: Box<[SymRec]>,
    /// Declarations and doc lines, one after another.
    text: Box<str>,
}

impl Symbols {
    pub(super) fn len(&self) -> usize {
        self.recs.len()
    }

    /// Each symbol's name number.
    pub(super) fn names(&self) -> impl Iterator<Item = u32> + '_ {
        self.recs.iter().map(|r| r.name)
    }

    pub(super) fn id(&self, i: usize) -> SymId {
        self.recs[i].id
    }

    fn get<'a>(&'a self, i: usize, names: &'a Names, path: &'a str, lang: Lang) -> Sym<'a> {
        let r = &self.recs[i];
        let start = if i == 0 { 0 } else { self.recs[i - 1].doc_end as usize };
        let (sig, doc) = (&self.text[start..r.sig_end as usize], &self.text[r.sig_end as usize..r.doc_end as usize]);
        Sym {
            id: r.id,
            name: names.get(r.name),
            kind: names.get(r.kind),
            lang: lang.name(),
            path,
            line: r.line as usize,
            end_line: r.end_line as usize,
            container: (r.container != NONE).then(|| names.get(r.container)),
            sig: Some(sig).filter(|s| !s.is_empty()),
            doc: Some(doc).filter(|s| !s.is_empty()),
        }
    }
}

/// Where each identifier occurs in a file.
pub(super) struct Uses {
    /// The identifiers' numbers in `Names`, ascending.
    names: Box<[u32]>,
    /// Where each identifier's run ends in `runs`.
    ends: Box<[u32]>,
    /// Per identifier, as varints: how often it occurs, then for each occurrence, in the order
    /// the syntax tree has them, the lines since the last one (zigzag) and the column.
    runs: Box<[u8]>,
}

impl Uses {
    fn run(&self, k: usize) -> &[u8] {
        let start = if k == 0 { 0 } else { self.ends[k - 1] as usize };
        &self.runs[start..self.ends[k] as usize]
    }

    /// Every identifier and how often it occurs.
    pub(super) fn counts(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        (0..self.names.len()).map(|k| (self.names[k], Varints(self.run(k)).next().unwrap_or(0) as u32))
    }

    /// The (line, column) places of an identifier, both 1-based.
    pub(super) fn of(&self, name: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let mut v = Varints(self.names.binary_search(&name).map_or(&[][..], |k| self.run(k)));
        let n = v.next().unwrap_or(0);
        let mut line = 0i64;
        (0..n).map_while(move |_| {
            line += unzigzag(v.next()?);
            Some((line as u32, v.next()? as u32))
        })
    }
}

/// Adds a varint: seven bits a byte, the lowest first.
pub(crate) fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

pub(crate) fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

pub(crate) fn unzigzag(v: u64) -> i64 {
    (v >> 1) as i64 ^ -((v & 1) as i64)
}

/// Reads the varints of a slice this program wrote.
#[derive(Clone)]
pub(super) struct Varints<'a>(pub(super) &'a [u8]);

impl Iterator for Varints<'_> {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        let (mut v, mut shift) = (0, 0);
        for (i, &b) in self.0.iter().enumerate() {
            v |= u64::from(b & 0x7f) << shift;
            if b < 0x80 {
                self.0 = &self.0[i + 1..];
                return Some(v);
            }
            shift += 7;
        }
        None
    }
}

/// Packs a file's parse. `names` is shared by the threads parsing, so it is held once, for all of
/// the file's names.
pub(super) fn pack(raw: &Raw<'_>, path: &str, names: &std::sync::Mutex<Names>) -> (Symbols, Uses) {
    let mut ids = Ids::of(path);
    let mut text = String::with_capacity(raw.syms.iter().map(|s| s.sig.len() + s.doc.len()).sum());
    let mut recs: Vec<SymRec> = Vec::with_capacity(raw.syms.len());
    for s in &raw.syms {
        text.push_str(s.sig);
        let sig_end = text.len() as u32;
        text.push_str(s.doc);
        recs.push(SymRec {
            id: ids.next(s.container, s.name, s.kind),
            name: NONE,
            kind: NONE,
            container: NONE,
            line: s.line,
            end_line: s.end_line,
            sig_end,
            doc_end: text.len() as u32,
        });
    }
    let used: Vec<u32> = {
        let mut names = names.lock().unwrap_or_else(|e| e.into_inner());
        for (r, s) in recs.iter_mut().zip(&raw.syms) {
            r.name = names.add(s.name);
            r.kind = names.add(s.kind);
            r.container = s.container.map_or(NONE, |c| names.add(c));
        }
        raw.names.iter().map(|n| names.add(n)).collect()
    };
    (Symbols { recs: recs.into(), text: text.into() }, pack_uses(&used, &raw.occ))
}

/// `used`: the number in `Names` of each identifier `occ` counts from 0.
fn pack_uses(used: &[u32], occ: &[(u32, u32, u32)]) -> Uses {
    // The occurrences of each identifier together, in their order (a counting sort).
    let mut starts = vec![0u32; used.len() + 1];
    for o in occ {
        starts[o.0 as usize + 1] += 1;
    }
    for i in 1..starts.len() {
        starts[i] += starts[i - 1];
    }
    let mut at = starts.clone();
    let mut grouped = vec![(0u32, 0u32); occ.len()];
    for &(n, line, col) in occ {
        let a = &mut at[n as usize];
        grouped[*a as usize] = (line, col);
        *a += 1;
    }
    let mut order: Vec<usize> = (0..used.len()).filter(|&n| starts[n] < starts[n + 1]).collect();
    order.sort_unstable_by_key(|&n| used[n]);
    let (mut names, mut ends) = (Vec::with_capacity(order.len()), Vec::with_capacity(order.len()));
    let mut runs = Vec::with_capacity(occ.len() * 2 + order.len() * 2);
    for n in order {
        let places = &grouped[starts[n] as usize..starts[n + 1] as usize];
        put_varint(&mut runs, places.len() as u64);
        let mut last = 0i64;
        for &(line, col) in places {
            put_varint(&mut runs, zigzag(i64::from(line) - last));
            put_varint(&mut runs, u64::from(col));
            last = i64::from(line);
        }
        names.push(used[n]);
        ends.push(runs.len() as u32);
    }
    Uses { names: names.into(), ends: ends.into(), runs: runs.into() }
}

impl Parsed {
    pub(super) fn sym<'a>(&'a self, i: usize, names: &'a Names) -> Sym<'a> {
        self.syms.get(i, names, &self.path, self.lang)
    }

    /// This parse as the parse cache writes it. Identifiers are in the order of their numbers.
    pub(super) fn raw<'a>(&'a self, names: &'a Names) -> Raw<'a> {
        let syms = (0..self.syms.len())
            .map(|i| self.sym(i, names))
            .map(|s| RawSym {
                name: s.name,
                kind: s.kind,
                line: s.line as u32,
                end_line: s.end_line as u32,
                container: s.container,
                sig: s.sig.unwrap_or(""),
                doc: s.doc.unwrap_or(""),
            })
            .collect();
        let mut occ = Vec::new();
        for (i, &n) in self.uses.names.iter().enumerate() {
            occ.extend(self.uses.of(n).map(|(line, col)| (i as u32, line, col)));
        }
        Raw { syms, names: self.uses.names.iter().map(|&n| names.get(n)).collect(), occ }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packed_parse_reads_back() {
        let raw = Raw {
            syms: vec![
                RawSym {
                    name: "Cart",
                    kind: "class",
                    line: 1,
                    end_line: 9,
                    container: None,
                    sig: "class Cart",
                    doc: "",
                },
                RawSym {
                    name: "add",
                    kind: "method",
                    line: 3,
                    end_line: 4,
                    container: Some("Cart"),
                    sig: "",
                    doc: "Adds.",
                },
            ],
            names: vec!["never", "add", "Cart"],
            // A name's places aren't always in line order: the tree visits a macro's inside first.
            occ: vec![(2, 1, 7), (1, 3, 5), (1, 300_000, 200), (1, 2, 1), (2, 8, 1)],
        };
        let names = std::sync::Mutex::new(Names::default());
        names.lock().unwrap().add("something else");
        let (syms, uses) = pack(&raw, "shop/cart.py", &names);
        let names = names.into_inner().unwrap();
        let of = |n: &str| uses.of(names.find(n).unwrap()).collect::<Vec<_>>();
        assert_eq!(of("add"), [(3, 5), (300_000, 200), (2, 1)]);
        assert_eq!(of("Cart"), [(1, 7), (8, 1)]);
        assert!(of("never").is_empty());
        let mut counts: Vec<(&str, u32)> = uses.counts().map(|(n, c)| (names.get(n), c)).collect();
        counts.sort_unstable();
        assert_eq!(counts, [("Cart", 2), ("add", 3)]);
        let s = syms.get(1, &names, "shop/cart.py", Lang::Python);
        assert_eq!((s.qualified().as_str(), s.sig, s.doc, s.line), ("Cart.add", None, Some("Adds."), 3));
        assert_eq!(syms.get(0, &names, "", Lang::Python).sig, Some("class Cart"));
        assert_eq!(SymId::parse(&s.id.to_string()), Some(s.id));
        for bad in ["", "s12", "x0123456789ab", "s0123456789AB", "s0123456789abc"] {
            assert_eq!(SymId::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn zigzag_keeps_small_steps_small() {
        for v in [0, -1, 1, -64, 63, i64::from(u32::MAX), -i64::from(u32::MAX)] {
            assert_eq!(unzigzag(zigzag(v)), v);
        }
        assert!(zigzag(-3) < 0x80);
    }
}
