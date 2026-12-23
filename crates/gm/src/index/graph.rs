//! Views of the dependency graph: the repo map for an agent new to the code, the folder-level
//! module graph, and the file graph.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::{CodeIndex, Graph, GraphEdge, GraphNode, ModuleGraph, ModuleNode, is_test_path};

impl CodeIndex {
    /// A map of the code for an agent new to it: the most-used files under `dir`, each with its
    /// most-used symbols' signatures, until `budget` bytes. Like a table of contents, ranked by
    /// how much the rest of the code depends on each file and symbol.
    pub fn repo_map(&self, dir: &str, budget: usize, tests: bool) -> String {
        let dir = dir.trim_matches('/');
        let mut files: Vec<usize> = (0..self.files.len())
            .filter(|&i| {
                let p = &self.files[i].path;
                (dir.is_empty() || p.starts_with(dir) && p[dir.len()..].starts_with('/')) && (tests || !is_test_path(p))
            })
            .collect();
        let total_files = files.len();
        // Where imports resolve, how many files import each file; elsewhere the name-based count.
        let imports = self.imports();
        let mut imported_by = vec![0usize; self.files.len()];
        for set in imports.iter().flatten() {
            for &t in set {
                imported_by[t] += 1;
            }
        }
        let used_by =
            |i: usize| if imports.get(i).is_some_and(|x| x.is_some()) { imported_by[i] } else { self.files[i].fan_in };
        files.sort_by_key(|&i| (std::cmp::Reverse(used_by(i)), self.files[i].path.clone()));
        let mut out = String::new();
        let mut shown = 0;
        for &fi in &files {
            let f = &self.files[fi];
            let mut syms: Vec<usize> = f
                .symbols
                .clone()
                .filter(|&s| !matches!(self.sym(s).kind, "const" | "property" | "event" | "module"))
                .collect();
            if syms.is_empty() {
                continue;
            }
            // Top-level declarations and the most-referenced members, in file order.
            syms.sort_by_key(|&s| std::cmp::Reverse(self.links.ref_counts[s]));
            syms.truncate(12);
            // A member is shown under its type.
            let containers: Vec<usize> = syms
                .iter()
                .filter_map(|&s| self.sym(s).container)
                .filter_map(|c| f.symbols.clone().find(|&t| self.sym(t).name == c && self.sym(t).container.is_none()))
                .collect();
            for c in containers {
                if !syms.contains(&c) {
                    syms.push(c);
                }
            }
            syms.sort_by_key(|&s| self.sym(s).line);
            let mut block = format!("{} ({} lines, used by {} files)\n", f.path, f.lines, used_by(fi));
            let hidden = f.symbols.len().saturating_sub(syms.len());
            for s in syms {
                let s = self.sym(s);
                let indent = if s.container.is_some() { "    " } else { "  " };
                let head = s.sig.map(str::to_string).unwrap_or_else(|| format!("{} {}", s.kind, s.name));
                block.push_str(&format!("{indent}{}: {head}\n", s.line));
            }
            if hidden > 0 {
                block.push_str(&format!("  … {hidden} more symbols\n"));
            }
            if out.len() + block.len() > budget {
                if shown == 0 {
                    out.push_str(
                        &block[..block.char_indices().map(|(i, _)| i).take_while(|&i| i <= budget).last().unwrap_or(0)],
                    );
                }
                break;
            }
            out.push_str(&block);
            shown += 1;
        }
        if shown < total_files {
            out.push_str(&format!(
                "… {} more files under {}; pass a folder to see one part\n",
                total_files - shown,
                if dir.is_empty() { "the repo" } else { dir }
            ));
        }
        out
    }

    /// The dependency graph one folder level at a time: the folders and files directly inside
    /// `dir` (a lone subfolder is stepped into), the dependencies between them counted in
    /// file-to-file links, and the few outside folders `dir` talks to most.
    pub fn module_graph(&self, dir: &str, tests: bool) -> ModuleGraph {
        const MAX_NODES: usize = 120;
        const MAX_OUTSIDE: usize = 8;
        let keep: Vec<bool> = self.files.iter().map(|f| tests || !is_test_path(&f.path)).collect();
        let mut dir = dir.trim_matches('/').to_string();
        let prefix_of = |d: &str| if d.is_empty() { String::new() } else { format!("{d}/") };
        // Step through folders that only hold one folder.
        loop {
            let prefix = prefix_of(&dir);
            let mut children: BTreeSet<&str> = BTreeSet::new();
            let mut direct = false;
            for (i, f) in self.files.iter().enumerate() {
                if !keep[i] || !f.path.starts_with(&prefix) {
                    continue;
                }
                match f.path[prefix.len()..].split_once('/') {
                    Some((c, _)) => {
                        children.insert(c);
                    }
                    None => direct = true,
                }
                if direct || children.len() > 1 {
                    break;
                }
            }
            if direct || children.len() != 1 {
                break;
            }
            dir = format!("{}{}", prefix, children.into_iter().next().unwrap());
        }
        let prefix = prefix_of(&dir);
        let depth = if dir.is_empty() { 0 } else { dir.split('/').count() };

        // Each kept file's node: a child of `dir` (folder or file) or an outside folder.
        let mut ids: Vec<String> = Vec::new();
        let mut by_id: HashMap<String, usize> = HashMap::new();
        let mut node_of: Vec<Option<usize>> = vec![None; self.files.len()];
        let mut inside: Vec<bool> = Vec::new();
        for (i, f) in self.files.iter().enumerate() {
            if !keep[i] {
                continue;
            }
            let (id, is_in) = if let Some(rest) = f.path.strip_prefix(&prefix) {
                match rest.split_once('/') {
                    Some((c, _)) => (format!("{prefix}{c}"), true),
                    None => (f.path.clone(), true),
                }
            } else {
                let segs: Vec<&str> = f.path.split('/').collect();
                let n = depth.max(1).min(segs.len().saturating_sub(1)).max(1);
                (segs[..n].join("/"), false)
            };
            let n = *by_id.entry(id.clone()).or_insert_with(|| {
                ids.push(id);
                inside.push(is_in);
                ids.len() - 1
            });
            node_of[i] = Some(n);
        }
        let mut nodes: Vec<ModuleNode> = ids
            .iter()
            .enumerate()
            .map(|(n, id)| ModuleNode {
                id: id.clone(),
                kind: if !inside[n] {
                    "outside"
                } else if self.by_path.contains_key(id) {
                    "file"
                } else {
                    "dir"
                },
                lang: String::new(),
                files: 0,
                symbols: 0,
                uses: 0,
                used_by: 0,
                outside_uses: 0,
                outside_used_by: 0,
            })
            .collect();
        let mut langs: Vec<HashMap<&'static str, usize>> = vec![HashMap::new(); nodes.len()];
        for (i, f) in self.files.iter().enumerate() {
            if let Some(n) = node_of[i] {
                nodes[n].files += 1;
                nodes[n].symbols += f.symbols.len();
                *langs[n].entry(f.lang.name()).or_insert(0) += 1;
            }
        }
        for (n, l) in langs.into_iter().enumerate() {
            nodes[n].lang = l
                .into_iter()
                .max_by_key(|(k, c)| (*c, std::cmp::Reverse(*k)))
                .map(|(k, _)| k.to_string())
                .unwrap_or_default();
        }
        // File-to-file links between nodes; `a` uses `b`. Where imports resolve, only links an
        // import backs count: two apps both defining `Button` don't depend on each other.
        let imports = self.imports();
        let mut links: HashMap<(usize, usize), usize> = HashMap::new();
        for (a, b, _) in self.edges() {
            if imports[a].as_ref().is_some_and(|set| !set.contains(&b)) {
                continue;
            }
            let (Some(na), Some(nb)) = (node_of[a], node_of[b]) else { continue };
            if na == nb || (!inside[na] && !inside[nb]) {
                continue;
            }
            *links.entry((na, nb)).or_insert(0) += 1;
        }
        for (&(a, b), &c) in &links {
            if inside[a] && inside[b] {
                nodes[a].uses += c;
                nodes[b].used_by += c;
            } else if inside[a] {
                nodes[a].outside_uses += c;
                nodes[b].used_by += c;
            } else {
                nodes[b].outside_used_by += c;
                nodes[a].uses += c;
            }
        }
        // Keep the busiest children and outside folders.
        let mut inner: Vec<usize> = (0..nodes.len()).filter(|&n| inside[n]).collect();
        inner.sort_by_key(|&n| {
            let x = &nodes[n];
            (
                std::cmp::Reverse(x.uses + x.used_by + x.outside_uses + x.outside_used_by),
                std::cmp::Reverse(x.symbols),
                x.id.clone(),
            )
        });
        let hidden = inner.len().saturating_sub(MAX_NODES);
        inner.truncate(MAX_NODES);
        let mut outer: Vec<usize> =
            (0..nodes.len()).filter(|&n| !inside[n] && nodes[n].uses + nodes[n].used_by > 0).collect();
        outer.sort_by_key(|&n| std::cmp::Reverse(nodes[n].uses + nodes[n].used_by));
        outer.truncate(MAX_OUTSIDE);
        let shown: HashSet<usize> = inner.iter().chain(&outer).copied().collect();
        let mut edges: Vec<GraphEdge> = links
            .iter()
            .filter(|(k, _)| shown.contains(&k.0) && shown.contains(&k.1))
            .map(|(&(a, b), &c)| GraphEdge { source: ids[a].clone(), target: ids[b].clone(), weight: c })
            .collect();
        edges.sort_by(|x, y| y.weight.cmp(&x.weight).then_with(|| (&x.source, &x.target).cmp(&(&y.source, &y.target))));
        let mut out: Vec<ModuleNode> = Vec::new();
        for n in inner.into_iter().chain(outer) {
            out.push(nodes[n].clone());
        }
        let hidden_tests = if tests {
            0
        } else {
            self.files.iter().enumerate().filter(|(i, f)| !keep[*i] && f.path.starts_with(&prefix)).count()
        };
        ModuleGraph { dir, nodes: out, edges, hidden, hidden_tests }
    }

    /// (from, to, uses): "from" uses symbols defined in "to". In file order.
    pub(super) fn edges(&self) -> impl Iterator<Item = (usize, usize, u32)> {
        (0..self.files.len()).flat_map(|f| self.links.edges.of(f).iter().map(move |&(to, n)| (f, to as usize, n)))
    }

    pub fn graph(&self, max_nodes: usize) -> Graph {
        let mut ranked: Vec<usize> =
            (0..self.files.len()).filter(|&i| self.files[i].fan_in + self.files[i].fan_out > 0).collect();
        ranked.sort_by_key(|&i| std::cmp::Reverse(self.files[i].fan_in * 2 + self.files[i].fan_out));
        ranked.truncate(max_nodes);
        let keep: HashSet<usize> = ranked.iter().copied().collect();
        let nodes = ranked
            .iter()
            .map(|&i| {
                let f = &self.files[i];
                GraphNode { id: f.path.clone(), lang: f.lang.name().into(), symbols: f.symbols.len(), fan_in: f.fan_in }
            })
            .collect();
        let edges = self
            .edges()
            .filter(|(a, b, _)| keep.contains(a) && keep.contains(b))
            .map(|(a, b, w)| GraphEdge {
                source: self.files[a].path.clone(),
                target: self.files[b].path.clone(),
                weight: w as usize,
            })
            .collect();
        Graph { nodes, edges }
    }

    /// Who imports `path`, where its language's imports resolve: the files that import it
    /// directly, then, for each package `__init__.py` or `index` file among those, the files that
    /// import it through that one. `None` where imports don't resolve.
    pub fn importers(&self, path: &str) -> Option<Importers<'_>> {
        let f = self.file_index(path)?;
        let imports = self.imports();
        imports.get(f)?.as_ref()?;
        let of = |t: usize| -> Vec<usize> {
            (0..imports.len()).filter(|&g| g != t && imports[g].as_ref().is_some_and(|set| set.contains(&t))).collect()
        };
        let direct = of(f);
        let mut through = Vec::new();
        for &b in &direct {
            let name = self.files[b].path.rsplit('/').next().unwrap_or("");
            if name != "__init__.py" && !name.starts_with("index.") {
                continue;
            }
            let via: Vec<&str> = of(b)
                .into_iter()
                .filter(|g| *g != f && !direct.contains(g))
                .map(|g| self.files[g].path.as_str())
                .collect();
            if !via.is_empty() {
                through.push((self.files[b].path.as_str(), via));
            }
        }
        Some(Importers { direct: direct.into_iter().map(|g| self.files[g].path.as_str()).collect(), through })
    }
}

/// Who imports a file: see [`CodeIndex::importers`].
#[derive(Debug, Default)]
pub struct Importers<'a> {
    pub direct: Vec<&'a str>,
    /// A package file that imports it, and the files that import that package file instead.
    pub through: Vec<(&'a str, Vec<&'a str>)>,
}
