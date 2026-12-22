use ruff_linter::{
    linter::{ParseSource, lint_only},
    settings::{LinterSettings, flags},
    source_kind::SourceKind,
};
use ruff_python_ast::PySourceType;
use std::{
    path::Path,
    time::{Duration, Instant},
};
fn main() {
    let root = std::env::args().nth(1).unwrap();
    let files: Vec<(String, String)> = std::io::stdin()
        .lines()
        .map(|l| l.unwrap())
        .filter_map(|p| {
            let s = std::fs::read_to_string(Path::new(&root).join(&p)).ok()?;
            Some((p, s))
        })
        .collect();
    let mb = files.iter().map(|f| f.1.len()).sum::<usize>() as f64 / 1e6;
    let set = LinterSettings::new(Path::new(&root));
    let z = Duration::ZERO;
    let (mut parse, mut full, mut pre, mut fmt, mut n1, mut n2, mut differ) = (z, z, z, z, 0, 0, 0);
    for (p, s) in &files {
        let k = SourceKind::Python { code: s.clone(), is_stub: false };
        let path = Path::new(&root).join(p);
        let t = Instant::now();
        let parsed = ruff_python_parser::parse_unchecked(
            s,
            ruff_python_parser::ParseOptions::from(PySourceType::Python)
                .with_target_version(set.resolve_target_version(&path).parser_version()),
        )
        .try_into_module()
        .unwrap();
        parse += t.elapsed();
        let t = Instant::now();
        let b = lint_only(
            &path,
            None,
            &set,
            flags::Noqa::Enabled,
            &k,
            PySourceType::Python,
            ParseSource::Precomputed(parsed),
        );
        pre += t.elapsed();
        let t = Instant::now();
        let a = lint_only(&path, None, &set, flags::Noqa::Enabled, &k, PySourceType::Python, ParseSource::None);
        full += t.elapsed();
        n1 += a.diagnostics.len();
        n2 += b.diagnostics.len();
        if a.diagnostics.len() != b.diagnostics.len() {
            differ += 1;
        }
        let t = Instant::now();
        let _ = ruff_python_formatter::format_module_source(s, Default::default());
        fmt += t.elapsed();
    }
    println!(
        "{} files {mb:.0} MB (one thread): parse {parse:?}, lint {full:?}, lint given the tree {pre:?}, format {fmt:?}; findings {n1} and {n2}, differing files {differ}",
        files.len()
    );
}
