//! Tests of impact analysis end to end: test paths, diffs, and what a change selects in small
//! repositories.

use std::process::Command;

use super::*;

#[test]
fn test_paths() {
    for p in [
        "tests/test_api.py",
        "pkg/foo_test.go",
        "web/src/a.test.tsx",
        "src/__tests__/x.ts",
        "tests/conftest.py",
        "e2e/login.spec.ts",
    ] {
        assert!(is_test_path(p), "{p}");
    }
    for p in ["src/api.py", "tests/fixtures/data.json", "README.md", "src/testing_utils.rs"] {
        assert!(!is_test_path(p), "{p}");
    }
}

#[test]
fn diff_parsing() {
    let d = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -3,0 +4,2 @@\n+x\n+y\n@@ -10 +12 @@\n-a\n+b\n\
             diff --git a/new.py b/new.py\nnew file mode 100644\n--- /dev/null\n+++ b/new.py\n@@ -0,0 +1,3 @@\n+1\n\
             diff --git a/gone.go b/gone.go\ndeleted file mode 100644\n--- a/gone.go\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-x\n";
    let f = parse_diff(d);
    assert_eq!(f["src/a.rs"], ("modified".into(), vec![(4, 5), (12, 12)]));
    assert_eq!(f["new.py"].0, "added");
    assert_eq!(f["gone.go"].0, "deleted");
}

#[test]
fn python_resolver_change_selects_csharp_tests() {
    let t = std::env::temp_dir().join(format!("gm-xlang-{}", uuid::Uuid::new_v4()));
    let w = |p: &str, s: &str| {
        let p = t.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    };
    let schema = |body: &str| {
        format!(
            "import strawberry\n\n@strawberry.type\nclass Wells:\n    @strawberry.field\n    def pressure_reading(self) -> int:\n        return 0\n\n@strawberry.type\nclass Query:\n    @strawberry.field\n    def well_pressure(self, well_id: int) -> int:\n        {body}\n\n    @strawberry.field\n    def other_thing(self) -> int:\n        return 2\n"
        )
    };
    w("api/schema.py", &schema("return 1"));
    w("mobile/Ops/WellPressure.graphql", "query wellPressure($id: Int!) {\n  wellPressure(wellId: $id)\n}\n");
    w("mobile/Ops/OtherThing.graphql", "query otherThing { otherThing }\n");
    w("mobile/App/App.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n");
    w(
        "mobile/App/PressureService.cs",
        "namespace App;\npublic class PressureService\n{\n    public async Task<int> ReadPressure(IClient client)\n    {\n        var r = await client.WellPressure.ExecuteAsync(1);\n        return r.Data.WellPressure;\n    }\n}\n",
    );
    w(
        "mobile/App/OtherService.cs",
        "namespace App;\npublic class OtherService\n{\n    public Task Load(IClient c) => c.OtherThing.ExecuteAsync();\n}\n",
    );
    w(
        "mobile/UnitTests/UnitTests.csproj",
        "<Project Sdk=\"Microsoft.NET.Sdk\"><ItemGroup><PackageReference Include=\"Microsoft.NET.Test.Sdk\" /></ItemGroup></Project>\n",
    );
    w(
        "mobile/UnitTests/PressureServiceTests.cs",
        "namespace UnitTests;\npublic class PressureServiceTests\n{\n    public void ReadsPressure() { var s = new PressureService(); }\n}\n",
    );
    w(
        "mobile/UnitTests/OtherServiceTests.cs",
        "namespace UnitTests;\npublic class OtherServiceTests\n{\n    public void Loads() { var s = new OtherService(); }\n}\n",
    );
    let g = |args: &[&str]| {
        assert!(Command::new(crate::sysdetect::git()).arg("-C").arg(&t).args(args).output().unwrap().status.success())
    };
    g(&["init", "-q", "-b", "main"]);
    g(&["add", "-A"]);
    g(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "base"]);
    w("api/schema.py", &schema("return 1 + 0"));
    let idx = CodeIndex::build(&t).unwrap();
    let r = analyze(
        &t,
        &idx,
        &Request {
            base: None,
            configured_base: None,
            rev: None,
            depth: 3,
            sources_only: false,
            mentions: false,
            exact_base: false,
            tree_index: false,
        },
    )
    .unwrap();
    let to: Vec<&str> = r.contract_links.iter().map(|l| l.to.as_str()).collect();
    assert!(to.contains(&"mobile/App/PressureService.cs"), "{to:?}");
    assert!(!to.iter().any(|p| p.contains("Other")), "{to:?}");
    assert!(r.tests.contains(&"mobile/UnitTests/PressureServiceTests.cs".to_string()), "{:?}", r.tests);
    assert!(!r.tests.contains(&"mobile/UnitTests/OtherServiceTests.cs".to_string()), "{:?}", r.tests);
    assert!(r.uncovered.is_empty());
    assert_eq!(
        r.commands,
        vec!["dotnet test mobile/UnitTests/UnitTests.csproj --filter 'FullyQualifiedName~PressureServiceTests'"]
    );
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn conftest_stands_for_the_tests_using_its_fixtures() {
    let t = std::env::temp_dir().join(format!("gm-conftest-{}", uuid::Uuid::new_v4()));
    let w = |p: &str, s: &str| {
        let p = t.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    };
    w("src/lib/pricing.py", "def compute_total(items):\n    return sum(items)\n\ndef log_setup():\n    return 1\n");
    w(
        "testing/conftest.py",
        "import pytest\nfrom lib.pricing import compute_total, log_setup\n\n@pytest.fixture\ndef total():\n    return compute_total([1])\n\n@pytest.fixture\ndef doubled(total):\n    return total * 2\n\n@pytest.fixture\ndef unrelated():\n    return 3\n\ndef pytest_configure(config):\n    log_setup()\n",
    );
    w("testing/test_total.py", "def test_total(total):\n    assert total == 1\n");
    w("testing/test_doubled.py", "def test_doubled(doubled):\n    assert doubled == 2\n");
    w("testing/test_unrelated.py", "def test_unrelated(unrelated):\n    assert unrelated == 3\n");
    let g = |args: &[&str]| {
        assert!(Command::new(crate::sysdetect::git()).arg("-C").arg(&t).args(args).output().unwrap().status.success())
    };
    g(&["init", "-q", "-b", "main"]);
    g(&["add", "-A"]);
    g(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "base"]);
    let req = Request {
        base: None,
        configured_base: None,
        rev: None,
        depth: 3,
        sources_only: false,
        mentions: false,
        exact_base: false,
        tree_index: false,
    };

    // The conftest uses the changed function in a fixture: the tests using that fixture, and
    // the fixture built on it, not the whole folder.
    w("src/lib/pricing.py", "def compute_total(items):\n    return sum(items) * 1\n\ndef log_setup():\n    return 1\n");
    let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
    assert_eq!(r.runnable_tests(&t), vec!["testing/test_doubled.py", "testing/test_total.py"]);
    assert!(r.full_suite.is_none(), "{:?}", r.full_suite);

    // A hook uses it: every test under testing/, which is all of them, and the report says so.
    w("src/lib/pricing.py", "def compute_total(items):\n    return sum(items)\n\ndef log_setup():\n    return 2\n");
    let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
    assert_eq!(r.runnable_tests(&t), vec!["testing/"]);
    assert!(
        r.full_suite.as_deref().is_some_and(|w| w.contains("pytest_configure") && w.contains("every test")),
        "{:?}",
        r.full_suite
    );

    // A change to one fixture in the conftest itself: the tests using it.
    g(&["checkout", "-q", "--", "."]);
    let c = std::fs::read_to_string(t.join("testing/conftest.py")).unwrap().replace("return 3", "return 4");
    w("testing/conftest.py", &c);
    let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
    assert_eq!(r.runnable_tests(&t), vec!["testing/test_unrelated.py"]);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn impact_follows_users_to_tests() {
    let t = std::env::temp_dir().join(format!("gm-impact-{}", uuid::Uuid::new_v4()));
    let w = |p: &str, s: &str| {
        let p = t.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    };
    w("lib/pricing.py", "def compute_total(items):\n    return sum(items)\n\ndef unrelated_helper():\n    return 1\n");
    w("lib/cart.py", "from lib.pricing import compute_total\n\ndef checkout_cart(c):\n    return compute_total(c)\n");
    w(
        "tests/test_cart.py",
        "from lib.cart import checkout_cart\n\ndef test_checkout():\n    assert checkout_cart([1]) == 1\n",
    );
    w(
        "tests/test_other.py",
        "from lib.pricing import unrelated_helper\n\ndef test_other():\n    assert unrelated_helper() == 1\n",
    );
    let g = |args: &[&str]| {
        assert!(Command::new(crate::sysdetect::git()).arg("-C").arg(&t).args(args).output().unwrap().status.success())
    };
    g(&["init", "-q", "-b", "main"]);
    g(&["add", "-A"]);
    g(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "base"]);
    w(
        "lib/pricing.py",
        "def compute_total(items):\n    return sum(items) * 1\n\ndef unrelated_helper():\n    return 1\n",
    );
    let idx = CodeIndex::build(&t).unwrap();
    let r = analyze(
        &t,
        &idx,
        &Request {
            base: None,
            configured_base: None,
            rev: None,
            depth: 3,
            sources_only: false,
            mentions: false,
            exact_base: false,
            tree_index: false,
        },
    )
    .unwrap();
    assert_eq!(r.changed.len(), 1);
    assert_eq!(r.changed[0].symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["compute_total"]);
    assert!(r.tests.contains(&"tests/test_cart.py".to_string()), "{:?}", r.tests);
    assert!(!r.tests.contains(&"tests/test_other.py".to_string()), "{:?}", r.tests);
    assert_eq!(r.commands, vec!["pytest tests/test_cart.py"]);
    assert!(r.full_suite.is_none());
    assert_eq!(
        r.test_command(&t, Some("python -m pytest -q {tests}")).as_deref(),
        Some("python -m pytest -q tests/test_cart.py")
    );
    assert_eq!(
        r.test_command(&t, None).as_deref(),
        Some("rc=0; pytest tests/test_cart.py || { r=$?; [ $r -eq 5 ] || [ $rc -ne 0 ] || rc=$r; }; exit $rc")
    );

    let req = Request {
        base: None,
        configured_base: None,
        rev: None,
        depth: 3,
        sources_only: false,
        mentions: false,
        exact_base: false,
        tree_index: false,
    };
    // A new conftest.py stands for its directory.
    w("tests/conftest.py", "import pytest\n");
    let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
    assert_eq!(r.runnable_tests(&t), vec!["tests/"]);
    g(&["add", "-A"]);
    g(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "conftest"]);

    // Dependencies changed: the whole suite, with the runner's own defaults.
    w("uv.lock", "version = 1\n");
    let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
    assert!(r.full_suite.as_deref().unwrap().contains("uv.lock"));
    assert_eq!(r.test_command(&t, Some("python -m pytest -q {tests}")).as_deref(), Some("python -m pytest -q"));

    // Back to the base: nothing to run.
    g(&["checkout", "-q", "--", "."]);
    g(&["clean", "-qfd"]);
    let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
    assert_eq!(r.test_command(&t, Some("pytest {tests}")), None);
    assert_eq!(r.test_command(&t, None), None);
    let _ = std::fs::remove_dir_all(&t);
}

/// A throwaway git repository for one test.
struct Repo(std::path::PathBuf);

impl Repo {
    fn new(name: &str) -> Repo {
        let t = std::env::temp_dir().join(format!("gm-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        let r = Repo(t);
        r.git(&["init", "-q", "-b", "main"]);
        r
    }
    fn write(&self, p: &str, s: &str) {
        let p = self.0.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }
    fn git(&self, args: &[&str]) -> String {
        let o = Command::new(crate::sysdetect::git()).arg("-C").arg(&self.0).args(args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }
    fn commit(&self, msg: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", msg]);
        self.git(&["rev-parse", "HEAD"])
    }
    fn analyze(&self, rev: Option<&str>, mentions: bool) -> ImpactReport {
        let idx = CodeIndex::build(&self.0).unwrap();
        let req = Request {
            base: None,
            configured_base: None,
            rev,
            depth: 2,
            sources_only: false,
            mentions,
            exact_base: false,
            tree_index: true,
        };
        analyze(&self.0, &idx, &req).unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `rev` of a commit that isn't checked out reads that commit's tree: its hunks land on its own
/// symbols even when the checkout has moved the lines.
#[test]
fn rev_reads_the_commits_own_tree() {
    let r = Repo::new("rev");
    let lib = |a: &str| format!("def alpha():\n    return {a}\n\ndef beta():\n    return 2\n");
    r.write("lib/m.py", &lib("1"));
    r.write("tests/test_alpha.py", "from lib.m import alpha\n\ndef test_alpha():\n    assert alpha()\n");
    r.write("tests/test_beta.py", "from lib.m import beta\n\ndef test_beta():\n    assert beta()\n");
    r.commit("base");
    r.write("lib/m.py", &lib("10"));
    let target = r.commit("change alpha");
    // Later work moves every line of the file down.
    r.write("lib/m.py", &format!("{}{}", "\n".repeat(30), lib("10")));
    r.commit("move");
    let rep = r.analyze(Some(&target), false);
    assert_eq!(rep.changed[0].symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["alpha"]);
    assert_eq!(rep.tests, vec!["tests/test_alpha.py"]);
    assert!(rep.graph.contains("own tree") && rep.tree.as_deref() == Some(target.as_str()), "{}", rep.graph);
    // The checkout itself: its own index.
    let rep = r.analyze(Some("HEAD"), false);
    assert!(rep.graph.starts_with("the checkout"), "{}", rep.graph);
}
