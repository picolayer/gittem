//! What connects the files of an index: which files use each name, and which files depend on
//! which. Flat arrays, built in one pass over the packed parses.

use super::names::Names;
use super::parsed::{Varints, put_varint};
use super::{FileEntry, STOP_NAMES};

/// Lists by number, end to end: list `i` is `items[starts[i]..starts[i + 1]]`.
pub(super) struct Lists<T> {
    starts: Vec<u32>,
    items: Vec<T>,
}

impl<T> Lists<T> {
    pub(super) fn of(&self, i: usize) -> &[T] {
        &self.items[self.starts[i] as usize..self.starts[i + 1] as usize]
    }

    pub(super) fn total(&self) -> usize {
        self.items.len()
    }
}

impl<T: Copy + Default> Lists<T> {
    /// Lists of the `(list, item)` pairs, each in the order the pairs have (a counting sort).
    fn collect(n: usize, pairs: impl Iterator<Item = (u32, T)> + Clone) -> Lists<T> {
        let mut starts = vec![0u32; n + 1];
        for (i, _) in pairs.clone() {
            starts[i as usize + 1] += 1;
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut at = starts.clone();
        let mut items = vec![T::default(); starts[n] as usize];
        for (i, x) in pairs {
            let a = &mut at[i as usize];
            items[*a as usize] = x;
            *a += 1;
        }
        Lists { starts, items }
    }
}

/// Name → the files using it, with how many times.
pub(super) struct Postings {
    ends: Vec<u32>,
    /// Per name, as varints: files (each as the steps from the last) and counts.
    runs: Vec<u8>,
}

impl Postings {
    fn build(files: &[FileEntry], names: usize) -> Postings {
        let len = |v: u32| (32 - (v | 1).leading_zeros()).div_ceil(7);
        // How long each name's run gets, then the runs, each where it belongs.
        let mut ends = vec![0u32; names];
        let mut last = vec![0u32; names];
        for (f, file) in files.iter().enumerate() {
            for (n, c) in file.uses.counts() {
                let n = n as usize;
                ends[n] += len(f as u32 - last[n]) + len(c);
                last[n] = f as u32;
            }
        }
        let mut at = Vec::with_capacity(names);
        let mut sum = 0u32;
        for e in &mut ends {
            at.push(sum);
            sum = sum.checked_add(*e).expect("over 4 GB of postings");
            *e = sum;
        }
        last.fill(0);
        let mut runs = vec![0u8; sum as usize];
        let mut buf = Vec::with_capacity(10);
        for (f, file) in files.iter().enumerate() {
            for (n, c) in file.uses.counts() {
                let n = n as usize;
                buf.clear();
                put_varint(&mut buf, u64::from(f as u32 - last[n]));
                put_varint(&mut buf, u64::from(c));
                runs[at[n] as usize..][..buf.len()].copy_from_slice(&buf);
                at[n] += buf.len() as u32;
                last[n] = f as u32;
            }
        }
        Postings { ends, runs }
    }

    /// The files using a name, in order, with how many times each does.
    pub(super) fn of(&self, name: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let i = name as usize;
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        let mut v = Varints(&self.runs[start..self.ends[i] as usize]);
        let mut file = 0;
        std::iter::from_fn(move || {
            file += v.next()? as u32;
            Some((file, v.next()? as u32))
        })
    }

    /// Whether any file uses the name.
    pub(super) fn has(&self, name: u32) -> bool {
        let i = name as usize;
        self.ends[i] > if i == 0 { 0 } else { self.ends[i - 1] }
    }
}

/// The links between an index's files.
pub(super) struct Links {
    pub(super) uses: Postings,
    /// file → (file defining symbols it uses, how many uses), by file.
    pub(super) edges: Lists<(u32, u32)>,
    /// file → files that use a symbol it defines, ascending.
    pub(super) rdeps: Lists<u32>,
    /// Per symbol, the uses of its name, its definition left out.
    pub(super) ref_counts: Vec<u32>,
}

impl Links {
    /// The links, and per symbol how many symbols share its name.
    pub(super) fn build(files: &[FileEntry], names: &Names) -> (Links, Vec<u32>) {
        let uses = Postings::build(files, names.len());
        // The files defining each name, once each.
        let mut defs: Vec<(u32, u32)> = Vec::new();
        let mut symbols = vec![0u32; names.len()];
        for (f, file) in files.iter().enumerate() {
            for n in file.syms.names() {
                symbols[n as usize] += 1;
                defs.push((n, f as u32));
            }
        }
        defs.sort_unstable();
        defs.dedup();
        let defs = Lists::collect(names.len(), defs.iter().copied());
        // A name that links files: long enough, not a generic word, defined in one to three files.
        let links: Vec<bool> = (0..names.len())
            .map(|n| {
                let name = names.get(n as u32);
                (1..=3).contains(&defs.of(n).len()) && name.len() >= 3 && !STOP_NAMES.contains(&name)
            })
            .collect();
        let mut total = vec![0u32; names.len()];
        let (mut starts, mut items) = (vec![0u32], Vec::new());
        let mut weight = vec![0u32; files.len()];
        let mut to: Vec<u32> = Vec::new();
        for (f, file) in files.iter().enumerate() {
            for (n, c) in file.uses.counts() {
                total[n as usize] += c;
                if !links[n as usize] {
                    continue;
                }
                for &d in defs.of(n as usize) {
                    if d as usize != f && files[d as usize].lang.family() == file.lang.family() {
                        if weight[d as usize] == 0 {
                            to.push(d);
                        }
                        weight[d as usize] += c;
                    }
                }
            }
            to.sort_unstable();
            items.extend(to.drain(..).map(|d| (d, std::mem::take(&mut weight[d as usize]))));
            starts.push(items.len() as u32);
        }
        items.shrink_to_fit();
        let edges = Lists { starts, items };
        let back = (0..files.len()).flat_map(|f| edges.of(f).iter().map(move |&(d, _)| (d, f as u32)));
        let rdeps = Lists::collect(files.len(), back);
        let per_symbol = |of: &[u32], less: u32| -> Vec<u32> {
            files.iter().flat_map(|f| f.syms.names()).map(|n| of[n as usize].saturating_sub(less)).collect()
        };
        (Links { ref_counts: per_symbol(&total, 1), uses, edges, rdeps }, per_symbol(&symbols, 0))
    }
}
