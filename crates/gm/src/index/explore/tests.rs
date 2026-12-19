//! Tests of `explore`: small repositories built for each behaviour, and the questions that
//! should find their files.

use super::*;

#[test]
fn asides_are_demos_examples_and_benchmarks() {
    assert!(
        is_aside_path("demo/people/profile.tsx")
            && is_aside_path("examples/misc/plot.py")
            && is_aside_path("benches/sync.rs")
            && is_aside_path("src/Button.stories.tsx")
    );
    assert!(
        !is_aside_path("src/diff/index.js") && !is_aside_path("examples.py") && !is_aside_path("src/sample_weight.py")
    );
}

#[test]
fn finds_the_file_for_an_issue() {
    let t = std::env::temp_dir().join(format!("gm-explore-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    std::fs::create_dir_all(t.join("app/db")).unwrap();
    std::fs::create_dir_all(t.join("app/web")).unwrap();
    std::fs::create_dir_all(t.join("tests")).unwrap();
    std::fs::write(
        t.join("app/db/query.py"),
        "class QuerySet:\n    def bulk_create(self, objs, batch_size=None):\n        \"\"\"Insert many rows at once.\"\"\"\n        return self._batched_insert(objs, batch_size)\n",
    )
    .unwrap();
    std::fs::write(
        t.join("app/web/views.py"),
        "from app.db.query import QuerySet\n\ndef index(request):\n    return render(request, 'index.html')\n",
    )
    .unwrap();
    std::fs::write(t.join("app/web/forms.py"), "class Form:\n    def clean(self):\n        return self.cleaned_data\n")
        .unwrap();
    std::fs::write(t.join("tests/test_query.py"), "from app.db.query import QuerySet\n\ndef test_bulk_create_batch_size():\n    QuerySet().bulk_create([], batch_size=2)\n").unwrap();
    let idx = CodeIndex::build(&t).unwrap();
    let r = idx.explore(
        "bulk_create ignores the batch size when inserting rows",
        &Options { limit: 5, budget: 2000, tests: false },
    );
    assert_eq!(r.files[0].path, "app/db/query.py", "{:#?}", r.files);
    assert_eq!(r.files[0].symbols[0].name, "bulk_create");
    assert!(r.code.contains("def bulk_create"), "{}", r.code);
    let test_rank = r.files.iter().position(|f| f.path == "tests/test_query.py");
    assert!(test_rank.is_none_or(|k| k > 0));
    // A path from a traceback on another machine still finds the file.
    let r = idx.explore(
        "Crash in /home/x/venv/lib/site-packages/app/db/query.py line 4",
        &Options { limit: 3, budget: 0, tests: false },
    );
    assert_eq!(r.files[0].path, "app/db/query.py");
    assert!(r.files[0].why.iter().any(|w| w.starts_with("named:")), "{:?}", r.files[0].why);
    let _ = std::fs::remove_dir_all(&t);
}
