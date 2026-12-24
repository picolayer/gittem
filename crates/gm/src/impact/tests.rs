//! Tests of impact analysis end to end: test paths, diffs, and what a change selects in small
//! repositories.

mod follow;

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
        "polls/tests.py",
    ] {
        assert!(is_test_path(p) && crate::index::is_test_path(p), "{p}");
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
    assert_eq!(f["src/a.rs"].status, "modified");
    assert_eq!(f["src/a.rs"].ranges, vec![(4, 5), (12, 12)]);
    assert_eq!(f["src/a.rs"].old, vec![(10, 10)]);
    assert!(f["src/a.rs"].deleted_at.is_empty());
    assert_eq!(f["new.py"].status, "added");
    assert_eq!(f["gone.go"].status, "deleted");
    let f = parse_diff("diff --git a/b.py b/b.py\n--- a/b.py\n+++ b/b.py\n@@ -7,3 +6,0 @@\n-x\n-y\n-z\n");
    assert_eq!(f["b.py"].deleted_at, vec![6]);
    assert_eq!(f["b.py"].old, vec![(7, 9)]);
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
            "import strawberry\n\n@strawberry.type\nclass Orders:\n    @strawberry.field\n    def total_amount(self) -> int:\n        return 0\n\n@strawberry.type\nclass Query:\n    @strawberry.field\n    def order_total(self, order_id: int) -> int:\n        {body}\n\n    @strawberry.field\n    def other_order(self) -> int:\n        return 2\n"
        )
    };
    w("api/schema.py", &schema("return 1"));
    w("mobile/Shop/OrderTotal.graphql", "query orderTotal($id: Int!) {\n  orderTotal(orderId: $id)\n}\n");
    w("mobile/Shop/OtherOrder.graphql", "query otherOrder { otherOrder }\n");
    w("mobile/App/App.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n");
    w(
        "mobile/App/TotalService.cs",
        "namespace App;\npublic class TotalService\n{\n    public async Task<int> ReadTotal(IClient client)\n    {\n        var r = await client.OrderTotal.ExecuteAsync(1);\n        return r.Data.OrderTotal;\n    }\n}\n",
    );
    w(
        "mobile/App/OtherService.cs",
        "namespace App;\npublic class OtherService\n{\n    public Task Load(IClient c) => c.OtherOrder.ExecuteAsync();\n}\n",
    );
    w(
        "mobile/UnitTests/UnitTests.csproj",
        "<Project Sdk=\"Microsoft.NET.Sdk\"><ItemGroup><PackageReference Include=\"Microsoft.NET.Test.Sdk\" /></ItemGroup></Project>\n",
    );
    w(
        "mobile/UnitTests/TotalServiceTests.cs",
        "namespace UnitTests;\npublic class TotalServiceTests\n{\n    public void ReadsTotal() { var s = new TotalService(); }\n}\n",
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
    assert!(to.contains(&"mobile/App/TotalService.cs"), "{to:?}");
    assert!(!to.iter().any(|p| p.contains("Other")), "{to:?}");
    assert!(r.tests.contains(&"mobile/UnitTests/TotalServiceTests.cs".to_string()), "{:?}", r.tests);
    assert!(!r.tests.contains(&"mobile/UnitTests/OtherServiceTests.cs".to_string()), "{:?}", r.tests);
    assert!(r.uncovered.is_empty());
    assert_eq!(
        r.commands,
        vec!["dotnet test mobile/UnitTests/UnitTests.csproj --filter 'FullyQualifiedName~TotalServiceTests'"]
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

fn request<'a>() -> Request<'a> {
    Request {
        base: None,
        configured_base: None,
        rev: None,
        depth: 2,
        sources_only: false,
        mentions: true,
        exact_base: false,
        tree_index: true,
    }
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
        let req = Request { rev, mentions, ..request() };
        analyze(&self.0, &idx, &req).unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A big schema module with many resolvers, a test helper holding the queries, and a test per
/// query: a change inside one resolver selects that resolver's test, not every test of the module.
#[test]
fn a_change_inside_one_resolver_selects_its_tests_only() {
    let r = Repo::new("symbols");
    let resolver = |name: &str, body: &str| {
        format!(
            "    @strawberry.field\n    def {name}(self, item_id: int) -> int:\n        \"\"\"The {name}.\"\"\"\n        {body}\n\n"
        )
    };
    let schema = |a: &str| {
        format!(
            "import strawberry\n\nfrom api.access import check_access\n\n\n@strawberry.type\nclass Query:\n{}{}{}{}\n\nschema = strawberry.Schema(query=Query)\n",
            resolver("order_status", a),
            resolver("order_history", "return check_access(2)"),
            resolver("billing_total", "return 3"),
            resolver("order_refund", "return 4"),
        )
    };
    r.write("api/access.py", "def check_access(x):\n    return x\n");
    r.write("api/schema.py", &schema("return check_access(1)"));
    r.write(
        "tests/graphql/operations.py",
        "from pathlib import Path\n\n\ndef load_operation(name):\n    return (Path(__file__).parents[2] / \"web\" / \"src\" / name).read_text()\n\n\nORDER_STATUS_QUERY = \"\"\"\nquery OrderStatus($id: Int!) {\n  orderStatus(itemId: $id)\n}\n\"\"\"\n\nBILLING_TOTAL_QUERY = \"\"\"\nquery BillingTotal($id: Int!) {\n  billingTotal(itemId: $id)\n}\n\"\"\"\n\nORDER_REFUND_QUERY = load_operation(\"OrderRefund.graphql\")\n",
    );
    r.write(
        "tests/graphql/client.py",
        "from api.schema import schema\n\ndef run_query(q):\n    return schema.execute_sync(q)\n",
    );
    r.write(
        "tests/graphql/test_order_status.py",
        "from tests.graphql.client import run_query\nfrom tests.graphql.operations import ORDER_STATUS_QUERY\n\ndef test_status():\n    assert run_query(ORDER_STATUS_QUERY)\n\ndef test_shape():\n    assert True\n",
    );
    r.write(
        "tests/graphql/test_billing.py",
        "from tests.graphql.client import run_query\nfrom tests.graphql.operations import BILLING_TOTAL_QUERY\n\ndef test_total():\n    assert run_query(BILLING_TOTAL_QUERY)\n",
    );
    r.write(
        "tests/graphql/test_order_refund.py",
        "from tests.graphql.client import run_query\nfrom tests.graphql.operations import ORDER_REFUND_QUERY\n\ndef test_refund():\n    assert run_query(ORDER_REFUND_QUERY)\n",
    );
    r.write("web/src/OrderRefund.graphql", "query OrderRefund($id: Int!) {\n  orderRefund(itemId: $id)\n}\n");
    r.write("tests/test_schema_loads.py", "from api.schema import schema\n\ndef test_loads():\n    assert schema\n");
    r.write("web/src/Billing.graphql", "query BillingTotal($id: Int!) {\n  billingTotal(itemId: $id)\n}\n");
    r.write("web/src/Order.graphql", "query OrderStatus($id: Int!) {\n  orderStatus(itemId: $id)\n}\n");
    r.commit("base");

    // One line inside one resolver, and its docstring.
    r.write("api/schema.py", &schema("return check_access(1) + 0").replace("The order_status.", "The order's status."));
    let rep = r.analyze(None, true);
    assert_eq!(rep.changed[0].symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["order_status"]);
    assert_eq!(rep.tests, vec!["tests/graphql/test_order_status.py"], "{:?}", rep.reasons);
    assert_eq!(
        rep.reasons["tests/graphql/test_order_status.py"],
        "api/schema.py (graphql:orderStatus (embedded OrderStatus)) → tests/graphql/operations.py:ORDER_STATUS_QUERY → tests/graphql/test_order_status.py"
    );
    let to: Vec<&str> = rep.contract_links.iter().map(|l| l.to.as_str()).collect();
    assert_eq!(
        to,
        vec!["tests/graphql/operations.py", "web/src/Order.graphql"],
        "only the changed operation's consumers"
    );
    assert_eq!(rep.infrastructure, vec!["tests/graphql/operations.py"], "a helper is never handed to pytest");
    assert_eq!(rep.commands, vec!["pytest tests/graphql/test_order_status.py"]);
    assert_eq!(rep.shortlist.commands, vec!["pytest tests/graphql/test_order_status.py::test_status"]);
    assert_eq!((rep.estimate.files, rep.estimate.suite_files), (1, 4));

    // A helper that loads the operation's document by its file name consumes it.
    r.git(&["checkout", "-q", "--", "."]);
    r.write("api/schema.py", &schema("return check_access(1)").replace("return 4", "return 5"));
    let rep = r.analyze(None, true);
    assert_eq!(rep.tests, vec!["tests/graphql/test_order_refund.py"], "{:?}", rep.reasons);
    assert_eq!(
        rep.reasons["tests/graphql/test_order_refund.py"],
        "api/schema.py (graphql:orderRefund (operation OrderRefund)) → web/src/OrderRefund.graphql → tests/graphql/operations.py (loads it):ORDER_REFUND_QUERY → tests/graphql/test_order_refund.py"
    );

    // A comment-only change touches no code.
    r.git(&["checkout", "-q", "--", "."]);
    r.write(
        "api/schema.py",
        &schema("# checked\n        return check_access(1)").replace("from api.access", "# access\nfrom api.access"),
    );
    let rep = r.analyze(None, true);
    assert!(rep.tests.is_empty(), "{:?} {:?}", rep.reasons, rep.changed);

    // Module-level code runs on import: every user of the module.
    r.git(&["checkout", "-q", "--", "."]);
    r.write("api/schema.py", &format!("{}print('loaded')\n", schema("return check_access(1)")));
    let rep = r.analyze(None, true);
    assert!(rep.tests.contains(&"tests/test_schema_loads.py".to_string()), "{:?}", rep.tests);

    // A helper the resolvers call: the resolvers calling it, and their operations' tests.
    r.git(&["checkout", "-q", "--", "."]);
    r.write("api/access.py", "def check_access(x):\n    return x * 1\n");
    let rep = r.analyze(None, true);
    assert_eq!(rep.tests, vec!["tests/graphql/test_order_status.py"], "{:?}", rep.reasons);
}

/// A conftest hook that uses a name the conftest defines itself isn't reached by another file's
/// definition of that name; one that uses changed code is, and the reason names how.
#[test]
fn full_suite_only_when_the_change_reaches_a_hook() {
    let r = Repo::new("hook");
    r.write("lib/order.py", "def sort_key(x):\n    return x\n");
    r.write(
        "scripts/split.py",
        "from lib.order import sort_key\n\ndef _group_of(item):\n    return sort_key(item)\n\nGROUPS = [_group_of(i) for i in range(3)]\n",
    );
    r.write(
        "conftest.py",
        "def _group_of(item):\n    return item\n\ndef pytest_collection_modifyitems(items):\n    items.sort(key=_group_of)\n",
    );
    r.write("tests/test_a.py", "def test_a():\n    assert True\n");
    r.write("tests/test_b.py", "from lib.order import sort_key\n\ndef test_b():\n    assert sort_key(1) == 1\n");
    r.commit("base");
    r.write("lib/order.py", "def sort_key(x):\n    return x or 0\n");
    let rep = r.analyze(None, false);
    assert!(rep.full_suite.is_none(), "{:?}", rep.full_suite);
    assert_eq!(rep.tests, vec!["tests/test_b.py"]);

    // The hook itself uses the changed function: the whole suite, and why.
    r.write(
        "conftest.py",
        "from lib.order import sort_key\n\ndef pytest_collection_modifyitems(items):\n    items.sort(key=sort_key)\n",
    );
    r.commit("hook uses it");
    r.write("lib/order.py", "def sort_key(x):\n    return x or 1\n");
    let rep = r.analyze(None, false);
    let why = rep.full_suite.unwrap_or_default();
    assert!(why.contains("pytest_collection_modifyitems") && why.contains("lib/order.py:sort_key"), "{why}");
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

/// A JS package whose test script is one vitest command runs just the selected files; any other
/// script runs whole, and says why. Vendored files need no suite of their own.
#[test]
fn js_tests_are_narrowed_and_vendored_files_left_out() {
    let r = Repo::new("js");
    r.write("pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
    r.write("web/package.json", "{\"name\":\"web\",\"scripts\":{\"test\":\"vitest\"}}\n");
    r.write("web/src/price.ts", "export function totalPrice(a: number) {\n  return a;\n}\n");
    r.write(
        "web/src/price.test.ts",
        "import { totalPrice } from './price';\ntest('total', () => expect(totalPrice(1)).toBe(1));\n",
    );
    r.write("web/src/other.test.ts", "test('other', () => expect(1).toBe(1));\n");
    r.write("app/package.json", "{\"name\":\"app\",\"scripts\":{\"test\":\"turbo run test\"}}\n");
    r.write(
        "app/src/use.ts",
        "import { totalPrice } from '../../web/src/price';\nexport const shown = () => totalPrice(2);\n",
    );
    r.write("app/src/use.test.ts", "import { shown } from './use';\ntest('shown', () => expect(shown()).toBe(2));\n");
    r.write("ios/Kit.xcframework/ios-arm64/Kit.framework/Headers/Kit.h", "int kit(void);\n");
    r.commit("base");
    r.write("web/src/price.ts", "export function totalPrice(a: number) {\n  return a * 1;\n}\n");
    r.write("ios/Kit.xcframework/ios-arm64/Kit.framework/Headers/Kit.h", "int kit(int);\n");
    let rep = r.analyze(None, false);
    assert!(
        rep.commands.contains(&"pnpm --filter web test src/price.test.ts --run --passWithNoTests".to_string()),
        "{:?}",
        rep.commands
    );
    let app = rep.plan.iter().find(|p| p.command == "pnpm --filter app test").expect("app runs whole");
    assert!(
        app.why.contains("isn't one vitest or jest command") && app.why.contains("app/src/use.test.ts"),
        "{}",
        app.why
    );
    assert!(rep.uncovered.is_empty(), "{:?}", rep.uncovered);
    assert_eq!(rep.vendored, vec!["ios/Kit.xcframework/ios-arm64/Kit.framework/Headers/Kit.h"]);

    // The project's own command for a package.
    r.write(".gittem/project.yaml", "test:\n  commands:\n    app: pnpm --filter app exec vitest run {tests}\n");
    let rep = r.analyze(None, false);
    assert!(
        rep.commands.contains(&"pnpm --filter app exec vitest run src/use.test.ts".to_string()),
        "{:?}",
        rep.commands
    );
}

/// A test that runs a changed script by path is selected; one that names it in a comment isn't.
#[test]
fn mentions_in_comments_select_nothing() {
    let r = Repo::new("mentions");
    r.write("scripts/rollup_daily.py", "def main():\n    return 1\n\nif __name__ == \"__main__\":\n    main()\n");
    r.write(
        "tests/test_cli.py",
        "import subprocess\n\ndef test_runs():\n    subprocess.run([\"python\", \"scripts/rollup_daily.py\"])\n",
    );
    r.write(
        "tests/test_notes.py",
        "# Like scripts/rollup_daily.py, but by hand.\ndef test_notes():\n    assert True\n",
    );
    r.commit("base");
    r.write("scripts/rollup_daily.py", "def main():\n    return 2\n\nif __name__ == \"__main__\":\n    main()\n");
    let rep = r.analyze(None, true);
    assert_eq!(rep.tests, vec!["tests/test_cli.py"], "{:?}", rep.reasons);
}

/// In a consumer of a changed operation, only the code that uses it carries the change on.
#[test]
fn a_consumer_carries_only_the_code_that_uses_the_operation() {
    let r = Repo::new("consumer");
    let schema = |a: &str| {
        format!(
            "import strawberry\n\n\n@strawberry.type\nclass Query:\n    @strawberry.field\n    def order_status(self) -> int:\n        return {a}\n\n    @strawberry.field\n    def billing_total(self) -> int:\n        return 2\n"
        )
    };
    r.write("api/schema.py", &schema("1"));
    r.write("web/src/Order.graphql", "query OrderStatus {\n  orderStatus\n}\n");
    r.write(
        "web/src/order.ts",
        "import {\n  OrderStatusDocument,\n} from \"./gql\";\n\nexport function loadOrder() {\n  return run(OrderStatusDocument);\n}\n\nexport function orderLabel() {\n  return \"order\";\n}\n",
    );
    r.write("web/src/load.test.ts", "import { loadOrder } from \"./order\";\ntest(\"load\", () => loadOrder());\n");
    r.write("web/src/label.test.ts", "import { orderLabel } from \"./order\";\ntest(\"label\", () => orderLabel());\n");
    r.commit("base");
    r.write("api/schema.py", &schema("10"));
    let rep = r.analyze(None, false);
    assert_eq!(rep.tests, vec!["web/src/load.test.ts"], "{:?}", rep.reasons);
    assert_eq!(
        rep.reasons["web/src/load.test.ts"],
        "api/schema.py (graphql:orderStatus (uses OrderStatus from web/src/Order.graphql)) → web/src/order.ts:loadOrder → web/src/load.test.ts"
    );
}

/// A method nothing calls by name is a framework's hook: changing it changes its class for every
/// user of the class.
#[test]
fn a_changed_hook_method_reaches_its_class_users() {
    let r = Repo::new("hook-method");
    let support = |body: &str| {
        format!(
            "from http.server import BaseHTTPRequestHandler\n\n\nclass FakeApi(BaseHTTPRequestHandler):\n    def do_GET(self):\n        {body}\n"
        )
    };
    r.write("tests/support/fake_api.py", &support("self.send_response(200)"));
    r.write(
        "tests/test_client.py",
        "from tests.support.fake_api import FakeApi\n\ndef test_client():\n    assert FakeApi\n",
    );
    r.write("tests/test_other.py", "def test_other():\n    assert True\n");
    r.commit("base");
    r.write("tests/support/fake_api.py", &support("self.send_response(503)"));
    let rep = r.analyze(None, false);
    assert_eq!(rep.tests, vec!["tests/test_client.py"], "{:?}", rep.reasons);
    assert_eq!(rep.reasons["tests/test_client.py"], "tests/support/fake_api.py:FakeApi → tests/test_client.py");

    // Which of its methods the base class calls can't be told: one that nobody here calls counts.
    // Without a base, it is a helper nobody uses yet, and reaches nothing.
    let helper =
        |n: u32| format!("{}\n    def arrange_outage(self):\n        return {n}\n", support("self.send_response(200)"));
    r.write("tests/support/fake_api.py", &helper(503));
    r.commit("helper");
    r.write("tests/support/fake_api.py", &helper(504));
    assert_eq!(r.analyze(None, false).tests, vec!["tests/test_client.py"]);
    let plain = |n: u32| helper(n).replace("(BaseHTTPRequestHandler)", "");
    r.write("tests/support/fake_api.py", &plain(503));
    r.commit("no base");
    r.write("tests/support/fake_api.py", &plain(504));
    assert!(r.analyze(None, false).tests.is_empty());
}

/// A method reaches the tests of the classes that inherit it, through other classes too.
#[test]
fn an_inherited_method_reaches_the_subclasses_tests() {
    let r = Repo::new("inherited");
    let py = |text: &str| {
        format!(
            "class Shape:\n    def area(self):\n        return 0.0\n\n    def describe(self):\n        return f\"{text} {{self.area()}}\"\n"
        )
    };
    let ts = |text: &str| format!("export class Panel {{\n  caption(): string {{\n    return \"{text}\";\n  }}\n}}\n");
    r.write("app/base.py", &py("area"));
    r.write("app/shapes.py", "from app.base import Shape\n\nclass Square(Shape):\n    side = 1\n");
    r.write("app/tiles.py", "from app.shapes import Square\n\nclass Tile(Square):\n    colour = 1\n");
    r.write(
        "tests/test_geometry.py",
        "from app.tiles import Tile\n\ndef test_text():\n    assert Tile().describe() == \"area 0.0\"\n",
    );
    r.write(
        "tests/test_people.py",
        "from app.people import Person\n\ndef test_person():\n    assert Person().describe()\n",
    );
    r.write("web/panel.ts", &ts("a"));
    r.write("web/side.ts", "import { Panel } from \"./panel\";\nexport class SideBar extends Panel {}\n");
    r.write(
        "web/layout.test.ts",
        "import { SideBar } from \"./side\";\ntest(\"it\", () => new SideBar().caption());\n",
    );
    r.commit("base");
    r.write("app/base.py", &py("an area of"));
    r.write("web/panel.ts", &ts("b"));
    let rep = r.analyze(None, false);
    assert_eq!(rep.tests, vec!["tests/test_geometry.py", "web/layout.test.ts"], "{:?}", rep.reasons);
}

/// A function imported under another name is followed by that name, and by the name a barrel
/// hands it on as.
#[test]
fn an_aliased_import_carries_the_change_on() {
    let r = Repo::new("aliased");
    r.write("app/widgets.py", "def make_widget(name):\n    return 1\n");
    r.write(
        "app/factory.py",
        "from app.widgets import (\n    make_widget as build,\n)\n\ndef default_widget():\n    return build(\"default\")\n\ndef other_thing():\n    return 2\n",
    );
    r.write(
        "tests/test_defaults.py",
        "from app.factory import default_widget\n\ndef test_default():\n    assert default_widget()\n",
    );
    r.write(
        "tests/test_others.py",
        "from app.factory import other_thing\n\ndef test_other():\n    assert other_thing()\n",
    );
    r.write("web/widget.ts", "export function makeWidget() {\n  return 1;\n}\n");
    r.write("web/index.ts", "export { makeWidget as buildWidget } from \"./widget\";\n");
    r.write("web/page.test.ts", "import { buildWidget } from \"./index\";\ntest(\"it\", () => buildWidget());\n");
    r.commit("base");
    r.write("app/widgets.py", "def make_widget(name):\n    return 3\n");
    r.write("web/widget.ts", "export function makeWidget() {\n  return 3;\n}\n");
    let rep = r.analyze(None, false);
    assert_eq!(rep.tests, vec!["tests/test_defaults.py", "web/page.test.ts"], "{:?}", rep.reasons);
}

/// Django keeps an app's tests in `<app>/tests.py`.
#[test]
fn a_django_apps_tests_are_selected() {
    let r = Repo::new("django");
    r.write("polls/models.py", "def is_recent(days):\n    return days <= 1\n");
    r.write(
        "polls/tests.py",
        "from django.test import TestCase\nfrom .models import is_recent\n\nclass QuestionTests(TestCase):\n    def test_recent(self):\n        self.assertTrue(is_recent(1))\n",
    );
    r.commit("base");
    r.write("polls/models.py", "def is_recent(days):\n    return days < 1\n");
    let rep = r.analyze(None, false);
    assert_eq!(rep.tests, vec!["polls/tests.py"], "{:?}", rep.reasons);
}

/// A Rust package's tests live in its code: a change to it runs the package's tests.
#[test]
fn a_rust_change_runs_its_packages_tests() {
    let r = Repo::new("cargo");
    r.write("Cargo.toml", "[package]\nname = \"pricing\"\nversion = \"0.1.0\"\nedition = \"2024\"\n");
    r.write("src/lib.rs", "pub fn total(a: u32) -> u32 {\n    a\n}\n");
    r.commit("base");
    r.write("src/lib.rs", "pub fn total(a: u32) -> u32 {\n    a + 0\n}\n");
    let rep = r.analyze(None, false);
    assert!(rep.tests.is_empty());
    assert_eq!(rep.test_command(&r.0, None).as_deref(), Some("cargo test -p pricing"));
}

/// A Go change tests its own package, the packages that use it and the ones that import it, not
/// the whole module; a nested module's tests run inside it.
#[test]
fn a_go_change_tests_the_packages_it_reaches() {
    let r = Repo::new("go");
    r.write("go.mod", "module example.invalid/shop // the shop\n\ngo 1.24\n");
    r.write("price/price.go", "package price\n\nfunc RoundUp(a int) int {\n\treturn a\n}\n");
    r.write("price/price_test.go", "package price\n\nimport \"testing\"\n\nfunc TestX(t *testing.T) {}\n");
    r.write(
        "cart/cart.go",
        "package cart\n\nimport \"example.invalid/shop/price\"\n\nfunc Total() int {\n\treturn price.RoundUp(1)\n}\n",
    );
    r.write("audit/audit.go", "package audit\n\nimport _ \"example.invalid/shop/price\"\n\nfunc Log() {}\n");
    r.write("mail/mail.go", "package mail\n\nfunc Send() {}\n");
    r.write("tools/go.mod", "module example.invalid/tools\n");
    r.write("tools/gen/gen.go", "package gen\n\nfunc Emit() {}\n");
    r.commit("base");
    r.write("price/price.go", "package price\n\nfunc RoundUp(a int) int {\n\treturn a + 1\n}\n");
    let rep = r.analyze(None, false);
    assert_eq!(rep.commands, vec!["go test ./audit ./cart ./price"], "{:?}", rep.plan);
    assert!(rep.plan[0].why.contains("`audit` (imports `price`)"), "{}", rep.plan[0].why);

    r.commit("next");
    r.write("mail/testdata/hello.txt", "hi\n");
    r.write("tools/gen/gen.go", "package gen\n\nfunc Emit() { println() }\n");
    r.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let rep = r.analyze(None, false);
    assert_eq!(rep.commands, vec!["go test ./mail", "go test -C tools ./gen"], "{:?}", rep.plan);
}

/// Two services built from Dockerfiles and a library one of them imports: a change to the library
/// ships in the service that uses it, and a change to the other's Dockerfile in that one; tests
/// ship in nothing.
#[test]
fn lists_the_deployables_a_change_ships_in() {
    let r = Repo::new("deploys");
    r.write("services/orders/Dockerfile", "FROM python:3.13\nCOPY . /app\nCMD [\"python\", \"app.py\"]\n");
    r.write(
        "services/orders/app.py",
        "from shared.pricing import order_total\n\n\ndef handle(items):\n    return order_total(items)\n",
    );
    r.write("services/mailer/Dockerfile", "FROM python:3.13\nCMD [\"python\", \"main.py\"]\n");
    r.write("services/mailer/main.py", "def send(to):\n    return to\n");
    r.write("shared/__init__.py", "");
    r.write("shared/pricing.py", "def order_total(items):\n    return sum(items)\n");
    r.write(
        "tests/test_pricing.py",
        "from shared.pricing import order_total\n\n\ndef test_total():\n    assert order_total([1]) == 1\n",
    );
    r.commit("base");

    r.write("shared/pricing.py", "def order_total(items):\n    return sum(items) + 0\n");
    r.write("services/mailer/Dockerfile", "FROM python:3.14\nCMD [\"python\", \"main.py\"]\n");
    r.write(
        "tests/test_pricing.py",
        "from shared.pricing import order_total\n\n\ndef test_total():\n    assert order_total([2]) == 2\n",
    );
    let d = {
        let idx = CodeIndex::build(&r.0).unwrap();
        let req = Request {
            base: Some("HEAD"),
            configured_base: None,
            rev: None,
            depth: 2,
            sources_only: false,
            mentions: false,
            exact_base: true,
            tree_index: true,
        };
        deploys::of(&r.0, &idx, &analyze(&r.0, &idx, &req).unwrap())
    };
    let got: Vec<(&str, &str)> = d.iter().map(|x| (x.root.as_str(), x.why.as_str())).collect();
    assert_eq!(got, [("services/mailer", "changed"), ("services/orders", "uses")], "{d:?}");
    assert_eq!(d[0].files, ["services/mailer/Dockerfile"]);
    assert_eq!(d[1].files, ["services/orders/app.py \u{2190} shared/pricing.py"]);
    let text = deploys::render(&d);
    assert!(text.starts_with("The change ships in 2 deployables:"), "{text}");
}

/// A deployable ships the local packages its build includes, even when no call reaches them by
/// name: a .NET project reference, a workspace package.
#[test]
fn a_deployable_ships_the_local_packages_it_builds_in() {
    let r = Repo::new("deploys-build");
    r.write(
        "Server/Server.csproj",
        "<Project Sdk=\"Microsoft.NET.Sdk.Web\">\n  <ItemGroup>\n    <ProjectReference Include=\"..\\Core\\Core.csproj\" />\n  </ItemGroup>\n</Project>\n",
    );
    r.write(
        "Server/Program.cs",
        "namespace Server;\npublic static class Program {\n    public static void Main() { }\n}\n",
    );
    r.write("Core/Core.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\">\n</Project>\n");
    r.write("Core/Hashing.cs", "namespace Core;\npublic static class Hashing {\n    public static int Digest(string s) { return s.Length; }\n}\n");
    r.write("apps/shop/Dockerfile", "FROM node:24\n");
    r.write("apps/shop/package.json", "{\"name\": \"shop\", \"dependencies\": {\"@acme/ui\": \"workspace:*\"}}\n");
    r.write("apps/shop/index.ts", "export const shop = 1\n");
    r.write("apps/blog/Dockerfile", "FROM node:24\n");
    r.write("apps/blog/package.json", "{\"name\": \"blog\"}\n");
    r.write("apps/blog/index.ts", "export const blog = 1\n");
    r.write("packages/ui/package.json", "{\"name\": \"@acme/ui\"}\n");
    r.write("packages/ui/button.ts", "export function button(label: string) {\n  return label\n}\n");
    r.commit("base");
    r.write("Core/Hashing.cs", "namespace Core;\npublic static class Hashing {\n    public static int Digest(string s) { return s.Length + 1; }\n}\n");
    r.write("packages/ui/button.ts", "export function button(label: string) {\n  return label.trim()\n}\n");
    let idx = CodeIndex::build(&r.0).unwrap();
    let req = Request {
        base: Some("HEAD"),
        configured_base: None,
        rev: None,
        depth: 2,
        sources_only: false,
        mentions: false,
        exact_base: true,
        tree_index: true,
    };
    let d = deploys::of(&r.0, &idx, &analyze(&r.0, &idx, &req).unwrap());
    let got: Vec<(&str, &str)> = d.iter().map(|x| (x.root.as_str(), x.why.as_str())).collect();
    assert_eq!(got, [("Server", "includes"), ("apps/shop", "includes")], "{d:?}");
    assert_eq!(d[0].files, ["Core/Hashing.cs (in Core)"]);
    assert_eq!(d[1].files, ["packages/ui/button.ts (in packages/ui)"]);
}

/// What a module's `__getattr__` answers is module-level code: whoever takes a name from the
/// module is reached, by the module's variables too, and through the package that hands them on.
#[test]
fn a_module_getattr_reaches_the_users_of_the_modules_names() {
    let r = Repo::new("getattr");
    let globals = |old: &str| {
        format!(
            "from shop.local import Proxy\n\nbasket = Proxy(\"basket\")\n\n\ndef __getattr__(name):\n    if name == \"{old}\":\n        return basket\n    raise AttributeError(name)\n"
        )
    };
    r.write("shop/local.py", "class Proxy:\n    pass\n");
    r.write("shop/globals.py", &globals("cart"));
    r.write("shop/__init__.py", "from .globals import basket as basket\n");
    r.write("tests/test_basket.py", "from shop import basket\n\ndef test_basket():\n    assert basket\n");
    r.write("tests/test_local.py", "from shop.local import Proxy\n\ndef test_local():\n    assert Proxy()\n");
    r.commit("base");
    r.write("shop/globals.py", &globals("trolley"));
    assert_eq!(r.analyze(None, false).tests, vec!["tests/test_basket.py"]);
}

/// A method that a base class calls stands for its class, wherever on the way the change meets it;
/// a function that defines another one changes with it.
#[test]
fn unnamed_methods_and_nested_functions_carry_the_change_on() {
    let r = Repo::new("unnamed");
    let rates = |n: u32| format!("def surcharge(day):\n    return {n}\n");
    let wrap = |n: u32| {
        format!(
            "def rounded(prices):\n    class Rounded(dict):\n        def __getitem__(self, key):\n            return round(super().__getitem__(key), {n})\n\n    return Rounded(prices)\n"
        )
    };
    r.write("shop/rates.py", &rates(1));
    r.write("shop/wrap.py", &wrap(1));
    r.write(
        "shop/app.py",
        "from shop.rates import surcharge\nfrom vendor import Base\n\n\nclass Till(Base):\n    def on_payment(self, day):\n        super().on_payment(day)\n        self.total += surcharge(day)\n",
    );
    r.write("tests/test_till.py", "from shop.app import Till\n\ndef test_till():\n    assert Till().pay(3)\n");
    r.write("tests/test_wrap.py", "from shop.wrap import rounded\n\ndef test_wrap():\n    assert rounded({})\n");
    r.commit("base");
    r.write("shop/rates.py", &rates(2));
    assert_eq!(r.analyze(None, false).tests, vec!["tests/test_till.py"]);
    r.write("shop/rates.py", &rates(1));
    r.write("shop/wrap.py", &wrap(2));
    assert_eq!(r.analyze(None, false).tests, vec!["tests/test_wrap.py"]);
}

/// A change is followed on while few tests are reached; past that the report says what is left out.
#[test]
fn a_change_is_followed_as_far_as_few_tests_go() {
    let r = Repo::new("further");
    let core = |n: u32| format!("def settle_order(order):\n    return {n}\n");
    r.write("shop/m0.py", &core(1));
    for i in 1..=4 {
        let (p, f) = (i - 1, |i: u32| if i == 0 { "settle_order".to_string() } else { format!("layer_{i}_order") });
        r.write(
            &format!("shop/m{i}.py"),
            &format!("from shop.m{p} import {0}\n\ndef {1}(order):\n    return {0}(order)\n", f(p), f(i)),
        );
    }
    let test = |i: usize| {
        let text = "from shop.m4 import layer_4_order\n\ndef test_order():\n    assert layer_4_order(1)\n";
        r.write(&format!("tests/test_order_{i}.py"), text);
    };
    test(0);
    r.commit("base");
    r.write("shop/m0.py", &core(2));
    let idx = || CodeIndex::build(&r.0).unwrap();
    let req = Request { depth: 0, ..request() };
    let rep = analyze(&r.0, &idx(), &req).unwrap();
    assert_eq!((rep.tests.len(), rep.depth, rep.further), (1, 5, None));

    (1..60).for_each(test);
    r.write("shop/m0.py", &core(1));
    r.commit("many");
    r.write("shop/m0.py", &core(2));
    let rep = analyze(&r.0, &idx(), &req).unwrap();
    assert_eq!((rep.tests.len(), rep.further), (0, Some(Further { tests: 60, depth: 5 })));
    let rep = analyze(&r.0, &idx(), &Request { depth: 5, ..request() }).unwrap();
    assert_eq!((rep.tests.len(), rep.further), (60, None));
}

/// Code that nothing names isn't code without tests: the report says it couldn't tell.
#[test]
fn a_hook_nothing_names_is_said_not_to_be_followed() {
    let r = Repo::new("silent");
    let hook = |n: u32| format!("def pytest_collection_order(items):\n    return items[:{n}]\n");
    r.write("plugin/ordering.py", &hook(1));
    r.write("tests/test_other.py", "def test_other():\n    assert True\n");
    r.commit("base");
    r.write("plugin/ordering.py", &hook(2));
    let rep = r.analyze(None, true);
    assert_eq!(rep.tests.len(), 0);
    assert!(rep.unfollowed_note().unwrap().contains("plugin/ordering.py"), "{:?}", rep.unfollowed);
}
