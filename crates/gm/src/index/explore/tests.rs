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

/// A throwaway repository with these files.
fn repo(files: &[(&str, String)]) -> std::path::PathBuf {
    let t = std::env::temp_dir().join(format!("gm-explore-{}", uuid::Uuid::new_v4()));
    for (path, text) in files {
        let p = t.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    t
}

fn ask(t: &std::path::Path, q: &str) -> Explored {
    let idx = CodeIndex::build(t).unwrap();
    idx.explore(q, &Options { limit: 10, budget: 0, tests: false })
}

fn rank(r: &Explored, path: &str) -> Option<usize> {
    r.files.iter().position(|f| f.path == path).map(|i| i + 1)
}

/// A 3,000-line schema whose resolvers each use a word of the question, far apart.
fn schema() -> String {
    let words = ["invoice", "emails", "retried", "partial", "batch", "queue", "failures", "report"];
    let mut s = String::from("import strawberry\n\n");
    for i in 0..600 {
        let w = if i % 75 == 30 { words[i / 75] } else { "record" };
        s += &format!(
            "def resolve_{w}_field_{i}(info, key):\n    \"\"\"Read the {w} rows for one key.\"\"\"\n    rows = load(\"{w}\", key)\n    return rows\n\n"
        );
    }
    s
}

#[test]
fn a_long_file_counts_for_its_best_part_not_for_words_spread_over_it() {
    let mut files = vec![
        ("api/schema.py".to_string(), schema()),
        (
            "jobs/mailer.py".to_string(),
            "def send_invoice_emails(batch):\n    \"\"\"Mail each invoice in the batch.\"\"\"\n    for item in batch:\n        deliver(item)\n".to_string(),
        ),
        (
            "jobs/outbox.py".to_string(),
            "def drain(queue):\n    \"\"\"Report failures; a failed message is retried from the queue.\"\"\"\n    return [m for m in queue if not m.sent]\n".to_string(),
        ),
    ];
    for i in 0..20 {
        files.push((format!("misc/m{i}.py"), format!("def helper_{i}(x):\n    return x + {i}\n")));
    }
    let files: Vec<(&str, String)> = files.iter().map(|(p, s)| (p.as_str(), s.clone())).collect();
    let t = repo(&files);
    let r = ask(&t, "Invoice emails that fail in a batch are not retried: report partial batch failures to the queue");
    assert!(rank(&r, "jobs/mailer.py").is_some_and(|k| k <= 2), "{:#?}", r.files);
    assert!(rank(&r, "api/schema.py").is_none_or(|k| k > 2), "{:#?}", r.files);
    // A question about one part of it still finds it.
    let r = ask(&t, "resolve_batch_field_330 reads the wrong batch rows");
    assert_eq!(r.files[0].path, "api/schema.py", "{:#?}", r.files);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_file_everything_uses_is_not_lifted_by_the_matches_next_to_it() {
    let mut files: Vec<(String, String)> = vec![(
        "core/models.py".into(),
        "class Record:\n    def save(self):\n        pass\n\nclass Account:\n    pass\n".into(),
    )];
    for i in 0..40 {
        let words = match i {
            3 => "refund the invoice twice when the card is declined",
            7 => "refund requests for a declined card",
            11 => "invoice refund totals",
            _ => "export rows",
        };
        files.push((
            format!("features/f{i}.py"),
            format!("from core.models import Record, Account\n\ndef handle_{i}(r: Record, a: Account):\n    \"\"\"{words}\"\"\"\n    r.save()\n"),
        ));
    }
    for i in 0..6 {
        files.push((
            format!("misc/card{i}.py"),
            format!("def card_{i}():\n    \"\"\"The card number.\"\"\"\n    return {i}\n"),
        ));
    }
    let files: Vec<(&str, String)> = files.iter().map(|(p, s)| (p.as_str(), s.clone())).collect();
    let t = repo(&files);
    let r = ask(&t, "A declined card refunds the invoice twice");
    assert!(rank(&r, "features/f3.py").is_some_and(|k| k <= 3), "{:#?}", r.files);
    assert!(rank(&r, "core/models.py").is_none_or(|k| k > 5), "{:#?}", r.files);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn says_when_nothing_stands_out() {
    let mut files: Vec<(String, String)> = (0..6)
        .map(|i| {
            (
                format!("steps/s{i}.py"),
                format!("def step_{i}(record):\n    \"\"\"Process the record.\"\"\"\n    return record\n"),
            )
        })
        .collect();
    files.push((
        "mail/send.py".into(),
        "def send_invoice_emails(batch):\n    \"\"\"Mail each invoice in the batch.\"\"\"\n    return batch\n".into(),
    ));
    let files: Vec<(&str, String)> = files.iter().map(|(p, s)| (p.as_str(), s.clone())).collect();
    let t = repo(&files);
    let r = ask(&t, "Processing a record is slow");
    assert_eq!(r.confidence.level, "low", "{:#?}", r);
    assert!(r.confidence.why.starts_with("nothing stands out"), "{}", r.confidence.why);
    let r = ask(&t, "`send_invoice_emails` mails an invoice twice");
    assert_eq!(r.files[0].path, "mail/send.py");
    assert_eq!(r.confidence.level, "high", "{:#?}", r.confidence);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_clear_best_match_keeps_the_list_in_its_app() {
    let mut files: Vec<(String, String)> = vec![
        ("web/package.json".into(), r#"{"name":"web","scripts":{"dev":"vite"}}"#.into()),
        (
            "web/src/UsersTable.tsx".into(),
            "export function UsersTable({ rows }) {\n  // The search text is the name; the email is only shown.\n  const searchText = (r) => r.name;\n  return rows.filter((r) => searchText(r));\n}\n".into(),
        ),
        ("web/src/table/search.ts".into(), "export function matchSearch(searchText: string, value: string) {\n  return value.includes(searchText);\n}\n".into()),
        ("web/src/Filters.tsx".into(), "export const Filters = () => {\n  // filter the table rows\n  return null;\n};\n".into()),
        ("mobile/Field.csproj".into(), "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n".into()),
    ];
    for name in ["Contacts", "Users", "Members", "Assignees"] {
        files.push((
            format!("mobile/ViewModels/{name}ViewModel.cs"),
            format!("public class {name}ViewModel\n{{\n    // Search users by name or email.\n    public string SearchText {{ get; set; }}\n    public string Email {{ get; set; }}\n}}\n"),
        ));
    }
    let files: Vec<(&str, String)> = files.iter().map(|(p, s)| (p.as_str(), s.clone())).collect();
    let t = repo(&files);
    let q = "The UsersTable search doesn't find a user by email: its search text is the name, not the email. Filter the table by either.";
    let r = ask(&t, q);
    assert_eq!(r.files[0].path, "web/src/UsersTable.tsx", "{:#?}", r.files);
    let last_web = r.files.iter().rposition(|f| f.path.starts_with("web/")).unwrap();
    let first_mobile = r.files.iter().position(|f| f.path.starts_with("mobile/")).unwrap_or(usize::MAX);
    assert!(last_web < first_mobile, "{:#?}", r.files);
    // Told that they are one app, it keeps them together.
    std::fs::create_dir_all(t.join(".gittem")).unwrap();
    std::fs::write(t.join(".gittem/project.yaml"), "explore:\n  apps: [client]\n").unwrap();
    let r = ask(&t, q);
    assert!(r.files.iter().take(4).any(|f| f.path.starts_with("mobile/")), "{:#?}", r.files);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn ranks_test_infrastructure_like_code_for_questions_about_test_runs() {
    let t = repo(&[
        (
            "conftest.py",
            "import pytest\n\n@pytest.fixture(autouse=True)\ndef local_database_only(monkeypatch):\n    \"\"\"Fail the session unless the database host is local.\"\"\"\n    return monkeypatch\n".into(),
        ),
        ("tests/test_orders.py", "def test_orders_database_host():\n    \"\"\"The database host of an order.\"\"\"\n    assert True\n".into()),
        ("tests/factories.py", "def make_order(host):\n    \"\"\"An order row for the test database.\"\"\"\n    return host\n".into()),
        ("app/db.py", "def connect(host):\n    \"\"\"Open the database at host.\"\"\"\n    return host\n".into()),
        ("app/orders.py", "def total(order):\n    return order.sum\n".into()),
    ]);
    let r = ask(
        &t,
        "Local test runs can write to a remote database: the session should fail unless the database host is local",
    );
    let conftest = rank(&r, "conftest.py").unwrap();
    assert!(conftest <= 2, "{:#?}", r.files);
    assert!(rank(&r, "tests/test_orders.py").is_none_or(|k| k > conftest), "{:#?}", r.files);
    // A question about the code itself keeps tests and their machinery after it.
    let r = ask(&t, "Connecting to a remote database host fails");
    assert_eq!(r.files[0].path, "app/db.py", "{:#?}", r.files);
    assert!(r.files.iter().find(|f| f.path == "conftest.py").is_some_and(|f| f.score < 0.5), "{:#?}", r.files);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn finds_the_code_of_a_deployable_and_of_a_route_the_question_names() {
    let t = repo(&[
        (
            "lambdas/send_invoices.py",
            "from lambdas.invoice_mail import mail_all\n\ndef handler(event, context):\n    return mail_all(event)\n".into(),
        ),
        (
            "lambdas/invoice_mail.py",
            "def mail_all(event):\n    \"\"\"Mail each one; a failed message is logged and dropped.\"\"\"\n    return [m for m in event]\n".into(),
        ),
        ("lambdas/reports.py", "def handler(event, context):\n    \"\"\"Build the reports.\"\"\"\n    return event\n".into()),
        ("billing/invoices.py", "def invoices_for(customer):\n    \"\"\"Invoices to send, and failed invoices to retry.\"\"\"\n    return []\n".into()),
        ("billing/retry.py", "def retry_failed(messages):\n    \"\"\"Retry each failed message instead of dropping it.\"\"\"\n    return messages\n".into()),
        (
            "api/Controllers/BillingController.cs",
            "[Route(\"[controller]\")]\npublic class BillingController : Controller\n{\n    [HttpGet(\"invoices/summary\")]\n    public IActionResult Summary()\n    {\n        return Ok();\n    }\n}\n".into(),
        ),
        (
            "api/Services/SummaryService.cs",
            "public class SummaryService\n{\n    // The billing service's invoice totals; a 500 when the billing store is down.\n    public string InvoiceTotals() { return \"\"; }\n}\n".into(),
        ),
    ]);
    let r = ask(&t, "The send invoices Lambda drops a failed message instead of retrying it");
    let handler = rank(&r, "lambdas/send_invoices.py").unwrap();
    assert!(handler <= 3, "{:#?}", r.files);
    assert!(r.files[handler - 1].why.iter().any(|w| w == "deploys as lambda send_invoices"), "{:#?}", r.files);
    assert!(rank(&r, "lambdas/invoice_mail.py").is_some_and(|k| k <= 3), "{:#?}", r.files);
    let r = ask(&t, "Billing GET /Billing/invoices/summary answers 500 instead of 503 when the billing store is down");
    assert_eq!(r.files[0].path, "api/Controllers/BillingController.cs", "{:#?}", r.files);
    assert!(r.files[0].why.iter().any(|w| w == "serves GET /billing/invoices/summary"), "{:?}", r.files[0].why);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_camel_case_field_finds_its_snake_case_resolver() {
    assert_eq!(snake_case("cartTotal").as_deref(), Some("cart_total"));
    assert_eq!(snake_case("userHTTPRoutes").as_deref(), Some("user_http_routes"));
    assert_eq!(snake_case("plain"), None);
    assert_eq!(snake_case("Already"), None);
}

#[test]
fn a_word_written_as_one_finds_code_that_writes_it_as_two() {
    let t = std::env::temp_dir().join(format!("gm-explore-compound-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(t.join("web/reports")).unwrap();
    std::fs::create_dir_all(t.join("server")).unwrap();
    std::fs::write(
        t.join("web/reports/localTime.ts"),
        "export function localTime(at: Date, zone: string): string {\n  return shiftClock(at, zone).toString();\n}\n",
    )
    .unwrap();
    std::fs::write(
        t.join("server/report_view.py"),
        "class ReportView:\n    def render(self, report):\n        return report.render_report()\n",
    )
    .unwrap();
    let idx = CodeIndex::build(&t).unwrap();
    let r = idx.explore("the report shows the wrong timezone", &Options { limit: 5, budget: 2000, tests: false });
    assert_eq!(r.files[0].path, "web/reports/localTime.ts", "{:#?}", r.files);
    std::fs::remove_dir_all(&t).ok();
}
