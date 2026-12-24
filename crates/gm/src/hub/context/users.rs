//! Which files use a symbol, as far as the index can tell without a type checker: an import says
//! that a file uses a module's function, and for a method, which other classes have one of that
//! name decides what a file's import is worth.

use std::sync::LazyLock;

use regex::Regex;

use super::Touched;
use crate::index::{CodeIndex, Reference};

/// Who uses a symbol: files that import its file, then, for a method (called through instances,
/// so imports say nothing), files that use the name.
pub(super) struct Users {
    pub(super) name: String,
    pub(super) method: bool,
    pub(super) linked: Vec<String>,
    pub(super) by_name: Vec<String>,
    /// Files use the name, and which definition they mean can't be told.
    pub(super) unsettled: bool,
}

pub(super) fn users_of(idx: &CodeIndex, rel: &str, t: &Touched) -> Option<Users> {
    let i = idx.symbol_at(rel, &t.name, t.container.as_deref()).or_else(|| idx.symbol_at(rel, &t.name, None))?;
    let s = idx.sym(i);
    let method = s.container.is_some() && matches!(s.kind, "method" | "function" | "property");
    let (refs, _, _) = idx.references(i, 500, method);
    let mut u = Users { name: s.qualified(), method, linked: vec![], by_name: vec![], unsettled: false };
    // Another class's method of the name, which a file may mean instead.
    let family = idx.family_of(rel);
    let others = method
        && idx.defined_named(&t.name).into_iter().any(|o| {
            let o = idx.sym(o);
            o.container.is_some() && o.container != s.container && idx.family_of(o.path) == family
        });
    let class_in: Vec<&str> = match s.container.filter(|_| others) {
        // `Outer.Inner`: the inner name.
        Some(c) => idx.files_using(c.rsplit(['.', ':']).next().unwrap_or(c)).into_iter().map(|(p, _)| p).collect(),
        None => vec![],
    };
    for of_file in refs.chunk_by(|a, b| a.path == b.path) {
        let path = &of_file[0].path;
        if path == rel || own_name(&t.name, method, of_file) {
            continue;
        }
        if others && !class_in.contains(&path.as_str()) {
            u.unsettled = true;
            continue;
        }
        // Only an import says a file uses this symbol; where imports aren't resolved, a use is a
        // name match.
        let bucket = if of_file[0].linked == Some(true) { &mut u.linked } else { &mut u.by_name };
        if !bucket.contains(path) {
            bucket.push(path.clone());
        }
    }
    u.by_name.retain(|f| !u.linked.contains(f));
    // Some are known: that others may exist doesn't take those back.
    u.unsettled &= u.linked.is_empty() && u.by_name.is_empty();
    Some(u)
}

/// Whether every use of the name in a file is a variable, a parameter or a key of its own.
fn own_name(name: &str, method: bool, uses: &[Reference]) -> bool {
    static BEFORE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:\.|::|->|&\.)\s*$|\b(?:import|from|use|require|include)\b").unwrap());
    let n = regex::escape(name);
    // Given a value (`x = 1`, `x: int = 1`, `for x in`, `let x`), or a parameter.
    let Ok(bound) = Regex::new(&format!(
        r"(?:^|[\s(,;]){n}\s*(?::[^=,)]*)?(?::?=[^=>]|:?=$)|\b(?:for|let|const|var|mut|as)\s+{n}\b|\b(?:def|fn|func|function|lambda)\b[^)]*[(,\s]{n}\b"
    )) else {
        return false;
    };
    let reached = |r: &Reference| {
        r.snippet.match_indices(name).any(|(i, _)| BEFORE.is_match(&r.snippet[..i]))
            // `const { refetch } = plants()`
            || method && r.snippet.contains('{') && r.snippet.contains('}')
    };
    let is_bound = |r: &Reference| {
        // A name alone on its line is one of an import's or a call's.
        r.snippet.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_')) != name && bound.is_match(&r.snippet)
    };
    !uses.iter().any(reached) && uses.iter().any(is_bound)
}

#[cfg(test)]
mod tests {
    use super::super::search::used_by;
    use super::*;

    #[test]
    fn a_method_is_used_by_files_that_know_its_class() {
        let t = std::env::temp_dir().join(format!("gm-ctxusers-{}", uuid::Uuid::new_v4().simple()));
        let w = |p: &str, s: &str| {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), s).unwrap();
        };
        w("api/__init__.py", "");
        w(
            "api/plants.py",
            "class Plant:\n    def water_log(self):\n        return []\n\n    def prune(self):\n        return 1\n\n\nclass Bed:\n    def water_log(self):\n        return ['bed']\n\n\ndef sow(x):\n    return x\n",
        );
        w(
            "api/report.py",
            "from api.plants import Bed\n\n\ndef summary(bed: Bed):\n    return bed.water_log()\n\n\ndef local_only():\n    water_log = []\n    water_log.append(1)\n    return water_log\n",
        );
        w(
            "tests/test_plants.py",
            "from api.plants import Bed\n\n\ndef test_log():\n    assert Bed().water_log() == ['bed']\n",
        );
        w(
            "api/own.py",
            "from api.plants import Bed\n\n\ndef count(b: Bed):\n    water_log = 1\n    sow = 2\n    return water_log + sow\n",
        );
        w("api/farm.py", "from api.plants import sow\n\n\ndef run(p):\n    p.prune()\n    return sow(1)\n");
        let idx = CodeIndex::build(&t).unwrap();
        let sym =
            |name: &str, class: Option<&str>| idx.sym(idx.symbol_at("api/plants.py", name, class).unwrap()).to_symbol();
        let bed = used_by(&idx, &sym("water_log", Some("Bed"))).0;
        assert_eq!(bed, "; used in 2 other files that import it: `api/report.py`, `tests/test_plants.py`");
        assert_eq!(used_by(&idx, &sym("water_log", Some("Plant"))).0, "", "nothing is known to use it");
        // One class has it, so a file that imports its module and calls it means that one.
        assert_eq!(
            used_by(&idx, &sym("prune", Some("Plant"))).0,
            "; used in 1 other file that imports it: `api/farm.py`"
        );
        assert_eq!(used_by(&idx, &sym("sow", None)).0, "; used in 1 other file that imports it: `api/farm.py`");
        std::fs::remove_dir_all(&t).unwrap();
    }
}
