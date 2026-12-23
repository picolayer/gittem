//! The order generators run in: one that reads what another writes runs after it.

use serde::Serialize;

use super::{Files, Ready};

#[derive(Debug, Clone, Serialize)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    /// A file, or a pattern, that `from` writes and `to` reads.
    pub file: String,
}

fn ext(p: &str) -> &str {
    let file = p.rsplit('/').next().unwrap_or(p);
    file.rsplit_once('.').map_or("", |(_, e)| e).trim_matches(['*', '}'])
}

/// What `a` writes that `b` reads. Before the first run there are no files to go by: a name its
/// patterns allow stands for them.
fn link(files: &Files, a: &Ready, b: &Ready) -> Option<String> {
    if let Some((p, _)) = files.matching(&a.outputs).find(|(p, _)| b.reads(p)) {
        return Some(p.to_string());
    }
    if files.matching(&a.outputs).next().is_some() {
        return None;
    }
    a.g.outputs.iter().filter(|o| !o.starts_with('!')).find_map(|o| {
        let name = o.replace("**/", "").replace("**", "x").replace('*', "x");
        let below = b.g.inputs.iter().map(|i| format!("{name}/x.{}", ext(i)));
        std::iter::once(name.clone()).chain(below).find(|p| a.outputs.is_match(p) && b.reads(p)).map(|_| o.clone())
    })
}

/// The generators in the order to run them, with what links them; or the cycle, in words.
pub fn order(files: &Files, all: &[Ready]) -> Result<(Vec<usize>, Vec<Edge>), String> {
    let mut edges = Vec::new();
    for from in 0..all.len() {
        for to in (0..all.len()).filter(|t| *t != from) {
            if let Some(file) = link(files, &all[from], &all[to]) {
                edges.push(Edge { from, to, file });
            }
        }
    }
    let mut out: Vec<usize> = Vec::new();
    let mut left: Vec<usize> = (0..all.len()).collect();
    while !left.is_empty() {
        let free = left.iter().position(|i| !edges.iter().any(|e| e.to == *i && left.contains(&e.from)));
        match free {
            Some(at) => out.push(left.remove(at)),
            None => return Err(cycle(&left, &edges, all)),
        }
    }
    Ok((out, edges))
}

fn cycle(left: &[usize], edges: &[Edge], all: &[Ready]) -> String {
    // Every one left has another left before it: going back from any reaches one seen already.
    let mut path: Vec<&Edge> = Vec::new();
    let mut at = left[0];
    while let Some(e) = edges.iter().find(|e| e.to == at && left.contains(&e.from)) {
        if let Some(i) = path.iter().position(|p| p.to == at) {
            path.drain(..i);
            break;
        }
        path.push(e);
        at = e.from;
    }
    path.reverse();
    let says: Vec<String> = path
        .iter()
        .map(|e| format!("`{}` writes `{}`, which `{}` reads", all[e.from].g.name, e.file, all[e.to].g.name))
        .collect();
    format!(
        "generators wait for each other: {}. Take a file out of one's `inputs` in `{}`.",
        says.join("; "),
        super::CONFIG_FILE
    )
}
