//! Where a block went when its function no longer has it, or no longer has its name.

use std::path::Path;

use super::Resolver;
use crate::index::{Lang, Symbol, enclosing};
use crate::notes::print::{Print, Tsx, blocks_in, parse, short};
use crate::notes::{Note, Step};

/// A block found in another function of the file: the function, the steps to it, its lines.
pub(super) struct Found {
    pub qual: String,
    pub steps: Vec<Step>,
    pub print: Print,
    pub first: usize,
    pub last: usize,
    pub exact: bool,
}

fn code(s: &Symbol) -> bool {
    matches!(s.kind.as_str(), "function" | "method" | "constructor")
}

impl Resolver<'_> {
    /// The one function of `file` that holds the note's block and didn't when the note was
    /// written: a function new since, with the same code or close to it, else an older one with
    /// the same code. One that had it all along has a copy, which the note wasn't about; several
    /// are no answer.
    pub(super) fn block_elsewhere(&mut self, note: &Note, file: &str, qual: &str, steps: &[Step]) -> Option<Found> {
        let (fp, sk) = (note.front.fingerprint.clone()?, note.front.sketch.clone());
        let kind = steps.last()?.kind.clone();
        let old = self.at_note(note, note.anchor().file()?);
        let known = |q: &str| old.as_ref().is_some_and(|t| t.sym(q).is_some());
        let had = |q: &str| {
            let holds = |t: &Tsx| {
                let n = t.node(t.sym(q)?)?;
                let same = |b: &_| short(tree_sitter::Node::kind(b)) == kind && t.print(*b, false).fingerprint == fp;
                Some(blocks_in(n, None).iter().any(same))
            };
            old.as_ref().and_then(holds).unwrap_or(false)
        };
        let syms: Vec<Symbol> = self.tsx(file)?.syms.iter().filter(|s| code(s)).cloned().collect();
        let mut found = Vec::new();
        for s in &syms {
            let q = s.qualified();
            if q == qual || had(&q) {
                continue;
            }
            let Some((steps, print, first, last, exact)) = self.find_block(file, &q, steps, Some(&fp), sk.as_deref())
            else {
                continue;
            };
            // A block of a nested function is that one's, not the outer's.
            if (exact || !known(&q)) && enclosing(&syms, first).is_some_and(|e| e.qualified() == q) {
                found.push((!known(&q), Found { qual: q, steps, print, first, last, exact }));
            }
        }
        // The same code before code that is close, and a new function before an old one.
        for (new, exact) in [(true, true), (false, true), (true, false)] {
            let mut of: Vec<usize> =
                (0..found.len()).filter(|i| (found[*i].0, found[*i].1.exact) == (new, exact)).collect();
            if of.len() == 1 {
                return Some(found.swap_remove(of.remove(0)).1);
            }
            if !of.is_empty() {
                return None;
            }
        }
        None
    }

    /// The file as it was at the commit the note was written on.
    fn at_note(&self, note: &Note, path: &str) -> Option<Tsx> {
        let at = note.front.at.as_deref()?;
        let lang = Lang::from_path(Path::new(path))?;
        let spec = format!("{at}:./{path}");
        let o = crate::git::read_command(self.root).args(["cat-file", "blob", &spec]).output().ok()?;
        o.status.success().then(|| parse(lang, path, String::from_utf8_lossy(&o.stdout).into_owned()))?
    }
}
