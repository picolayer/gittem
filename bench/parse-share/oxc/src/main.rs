use oxc_allocator::Allocator;
use oxc_linter::*;
use oxc_parser::{ParseOptions, Source};
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use std::{
    path::Path,
    sync::Arc,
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
    let mut ext = ExternalPluginStore::default();
    let cfg = ConfigStoreBuilder::default().build(&mut ext).unwrap();
    let linter = Linter::new(LintOptions::default(), ConfigStore::new(cfg, Default::default(), ext), None);
    let z = Duration::ZERO;
    let (mut parse, mut sem, mut lint, mut n) = (z, z, z, 0);
    let mut al = Allocator::default();
    for (p, s) in &files {
        al.reset();
        let path = Path::new(p);
        let Ok(st) = SourceType::from_path(path) else { continue };
        let t = Instant::now();
        let r = Source::from_str(s, st, &al)
            .parse_with_options(ParseOptions { build_module_record: true, ..Default::default() });
        parse += t.elapsed();
        if !r.diagnostics.is_empty() {
            continue;
        }
        let t = Instant::now();
        let semantic = SemanticBuilder::new_linter().build(&r.program).semantic;
        let rec = Arc::new(ModuleRecord::new(path, r.module_record.as_ref().unwrap(), &semantic));
        sem += t.elapsed();
        let t = Instant::now();
        n += linter.run(path, vec![ContextSubHost::new(semantic, rec, 0, ContextSubHostOptions::default())], &al).len();
        lint += t.elapsed();
    }
    println!(
        "{} files {mb:.0} MB (one thread): parse {parse:?}, scopes and names {sem:?}, rules {lint:?}; findings {n}",
        files.len()
    );
}
