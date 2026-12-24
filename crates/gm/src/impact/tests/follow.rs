//! A change that reaches its tests by more than a name: an import, a default export, a class, a
//! data file, a deleted module.

use super::*;

impl Repo {
    /// Commits what `files` say, writes `edit` over them, and returns what that selects.
    fn after(name: &str, files: &[(&str, &str)], edit: &[(&str, &str)]) -> (Repo, ImpactReport) {
        let r = Repo::new(name);
        for (p, s) in files {
            r.write(p, s);
        }
        r.commit("base");
        for (p, s) in edit {
            if *s == "gone" { std::fs::remove_file(r.0.join(p)).unwrap() } else { r.write(p, s) }
        }
        let rep = r.analyze(None, true);
        (r, rep)
    }
}

/// A changed import changes the functions that use its names, and what a barrel hands on.
#[test]
fn a_changed_import_changes_what_uses_it() {
    let checkout = |v: &str| {
        format!(
            "from shop.{v} import vat\nfrom shop.fees import fee\n\ndef total_due(n):\n    return vat(n)\n\ndef only_fee(n):\n    return fee(n)\n"
        )
    };
    let files = [
        ("shop/vat_v1.py", "def vat(n):\n    return n\n"),
        ("shop/vat_v2.py", "def vat(n):\n    return n * 2\n"),
        ("shop/fees.py", "def fee(n):\n    return n\n"),
        ("shop/checkout.py", &checkout("vat_v1")),
        ("shop/__init__.py", "from .vat_v1 import vat as charge\n"),
        (
            "tests/test_payment.py",
            "from shop.checkout import total_due\n\ndef test_a():\n    assert total_due(1) == 1\n",
        ),
        ("tests/test_fee.py", "from shop.checkout import only_fee\n\ndef test_a():\n    assert only_fee(1) == 1\n"),
        ("tests/test_charge.py", "from shop import charge\n\ndef test_a():\n    assert charge(1) == 1\n"),
        ("web/v1.ts", "export function vatOf(n: number) {\n  return n;\n}\n"),
        (
            "web/v2.ts",
            "export function vatOf(n: number) {\n  return n * 2;\n}\nexport function other() {\n  return 1;\n}\n",
        ),
        ("web/index.ts", "export * from \"./named\";\n"),
        ("web/named.ts", "export { vatOf } from \"./v1\";\n"),
        ("web/pay.test.ts", "import { vatOf } from \"./index\";\ntest(\"it\", () => vatOf(1));\n"),
        ("web/other.test.ts", "import { other } from \"./v2\";\ntest(\"it\", () => other());\n"),
    ];
    let (_r, rep) = Repo::after("import", &files, &[("shop/checkout.py", &checkout("vat_v2"))]);
    assert_eq!(rep.tests, ["tests/test_payment.py"], "{:?}", rep.reasons);
    let (_r, rep) = Repo::after("import-init", &files, &[("shop/__init__.py", "from .vat_v2 import vat as charge\n")]);
    assert_eq!(rep.tests, ["tests/test_charge.py"], "{:?}", rep.reasons);
    let (_r, rep) = Repo::after("import-barrel", &files, &[("web/named.ts", "export { vatOf } from \"./v2\";\n")]);
    assert_eq!(rep.tests, ["web/pay.test.ts"], "{:?}", rep.reasons);
    // Deleted while the code still uses the name.
    let without = checkout("vat_v1").replace("from shop.vat_v1 import vat\n", "");
    let (_r, rep) = Repo::after("import-gone", &files, &[("shop/checkout.py", &without)]);
    assert_eq!(rep.tests, ["tests/test_payment.py"], "{:?}", rep.reasons);
    // The same names on more lines, or in another order, is no change.
    let wrapped = checkout("vat_v1").replace("import vat\n", "import (\n    vat,\n)\n");
    let (_r, rep) = Repo::after("import-same", &files, &[("shop/checkout.py", &wrapped)]);
    assert!(rep.tests.is_empty(), "{:?}", rep.reasons);
}

#[test]
fn a_line_inside_a_call_at_module_level_is_code() {
    let prices = |n: u32| {
        format!(
            "PRICES = dict()\nPRICES.update(\n    apple={n},\n    pear=2,\n)\n\ndef price_of(x):\n    return PRICES[x]\n"
        )
    };
    let test = "from shop.prices import price_of\n\ndef test_a():\n    assert price_of(\"apple\") == 1\n";
    let files = [("shop/prices.py", prices(1)), ("tests/test_shop.py", test.to_string())];
    let files: Vec<(&str, &str)> = files.iter().map(|(p, s)| (*p, s.as_str())).collect();
    let (_r, rep) = Repo::after("call", &files, &[("shop/prices.py", &prices(5))]);
    assert_eq!(rep.tests, ["tests/test_shop.py"], "{:?}", rep.reasons);
}

/// Names too common to follow alone: a method by its class, a function by its import. When
/// neither is there, the report says so.
#[test]
fn a_common_name_is_followed_by_its_owner() {
    let job = |n: u32| format!("class NightlyExport:\n    def run(self):\n        return {n}\n");
    let settings = |n: u32| format!("def get(key):\n    return {n}\n\ndef put(key):\n    return 0\n");
    let cn = |s: &str| format!("export function cn(a: string) {{\n  return a + \"{s}\";\n}}\n");
    let (job1, job2, set1, set2, cn1, cn2) = (job(1), job(2), settings(1), settings(2), cn(""), cn(" "));
    let files = [
        ("shop/nightly.py", job1.as_str()),
        ("shop/settings.py", &set1),
        ("web/lib/utils.ts", &cn1),
        ("web/lib/index.ts", "export * from \"./utils\";\n"),
        (
            "tests/test_jobs.py",
            "from shop.nightly import NightlyExport\n\ndef test_a():\n    assert NightlyExport().run() == 1\n",
        ),
        ("tests/test_import.py", "from shop.nightly import NightlyExport\n\ndef test_a():\n    assert NightlyExport\n"),
        ("tests/test_flags.py", "from shop import settings\n\ndef test_a():\n    assert settings.get(\"a\") == 1\n"),
        (
            "tests/test_flags2.py",
            "from shop.settings import get as read\n\ndef test_a():\n    assert read(\"a\") == 1\n",
        ),
        (
            "tests/test_dict.py",
            "import subprocess\nfrom shop.settings import put\n\ndef test_a():\n    subprocess.run([])\n    assert {}.get(\"a\") == put(1)\n",
        ),
        ("web/cn.test.ts", "import { cn } from \"./lib\";\ntest(\"it\", () => cn(\"a\"));\n"),
        ("web/no.test.ts", "test(\"it\", () => { const cn = 1; return cn; });\n"),
    ];
    let (_r, rep) = Repo::after("common-method", &files, &[("shop/nightly.py", &job2)]);
    assert_eq!(rep.tests, ["tests/test_jobs.py"], "{:?}", rep.reasons);
    assert!(rep.unfollowed.is_empty(), "{:?}", rep.unfollowed);
    let (_r, rep) = Repo::after("common-function", &files, &[("shop/settings.py", &set2)]);
    assert_eq!(rep.tests, ["tests/test_flags.py", "tests/test_flags2.py"], "{:?}", rep.reasons);
    let (_r, rep) = Repo::after("common-short", &files, &[("web/lib/utils.ts", &cn2)]);
    assert_eq!(rep.tests, ["web/cn.test.ts"], "{:?}", rep.reasons);

    // Made by a registry: nothing names the class where `run` is called.
    let files = [
        ("shop/nightly.py", job1.as_str()),
        (
            "tests/test_all.py",
            "from shop.registry import every_job\n\ndef test_a():\n    assert [j.run() for j in every_job()]\n",
        ),
    ];
    let (_r, rep) = Repo::after("common-lost", &files, &[("shop/nightly.py", &job2)]);
    assert!(rep.tests.is_empty(), "{:?}", rep.reasons);
    assert!(rep.unfollowed.len() == 1 && rep.unfollowed[0].starts_with("`NightlyExport.run`"), "{:?}", rep.unfollowed);
}

/// A framework's method stands for its class, and a generic type is found without its parameters.
#[test]
fn a_method_react_calls_changes_its_component() {
    let app = |n: u32| {
        format!(
            "class App extends React.Component {{\n  helper() {{\n    return {n};\n  }}\n  render() {{\n    return this.helper();\n  }}\n}}\n\nexport default App;\n"
        )
    };
    let slow = |n: u32| {
        format!(
            "pub struct Slow<S> {{\n    s: S,\n}}\n\nimpl<S> Slow<S> {{\n    pub fn get(&self) -> u32 {{\n        {n}\n    }}\n}}\n"
        )
    };
    let (a1, a2, s1, s2) = (app(1), app(2), slow(1), slow(2));
    let files = [
        ("web/App.tsx", a1.as_str()),
        ("web/index.tsx", "import Main from \"./App\";\nexport const Shop = memo(Main);\n"),
        ("web/shop.test.tsx", "import { Shop } from \"./index\";\nit(\"s\", () => Shop);\n"),
        ("Cargo.toml", "[package]\nname = \"slow\"\nversion = \"0.1.0\"\n"),
        ("src/lib.rs", "pub mod slow;\n"),
        ("src/slow.rs", &s1),
        ("tests/reads.rs", "use slow::slow::Slow;\n\nfn read(s: &Slow<u32>) -> u32 {\n    s.get()\n}\n"),
        ("tests/other.rs", "fn read(m: &std::collections::HashMap<u32, u32>) {\n    m.get(&1);\n}\n"),
    ];
    let (_r, rep) = Repo::after("react", &files, &[("web/App.tsx", &a2)]);
    assert_eq!(rep.tests, ["web/shop.test.tsx"], "{:?}", rep.reasons);
    let (_r, rep) = Repo::after("generic", &files, &[("src/slow.rs", &s2)]);
    assert_eq!(rep.tests, ["tests/reads.rs"], "{:?}", rep.reasons);
}

/// A changed test is that test's: a decorator over several lines, or a name it shares with others.
#[test]
fn a_changed_test_reaches_no_other_that_shares_its_names() {
    let test = |n: u32| {
        format!(
            "import pytest\n\ndef build_order():\n    return {n}\n\n@pytest.mark.parametrize(\n    \"n\",\n    [\n        {n},\n    ],\n)\ndef test_a(n):\n    assert n\n"
        )
    };
    let (t1, t2) = (test(1), test(2));
    let files = [
        ("tests/test_a.py", t1.as_str()),
        ("tests/test_b.py", "def test_b(x):\n    assert x.build_order()\n"),
        ("tests/test_c.py", "from tests.test_a import build_order\n\ndef test_c():\n    assert build_order()\n"),
    ];
    let (_r, rep) = Repo::after("own-test", &files, &[("tests/test_a.py", &t2)]);
    assert_eq!(rep.tests, ["tests/test_a.py", "tests/test_c.py"], "{:?}", rep.reasons);
}

#[test]
fn a_rust_constructor_reaches_the_crates_that_call_it() {
    let cart = |n: u32| {
        format!(
            "pub struct Cart {{\n    pub n: u32,\n}}\n\nimpl Cart {{\n    pub fn new() -> Self {{\n        Cart {{ n: {n} }}\n    }}\n}}\n"
        )
    };
    let tax = |n: u32| {
        format!(
            "pub struct Tax(pub u32);\n\nimpl From<u32> for Tax {{\n    fn from(a: u32) -> Self {{\n        Tax(a + {n})\n    }}\n}}\n"
        )
    };
    let toml = |n: &str| format!("[package]\nname = \"{n}\"\nversion = \"0.1.0\"\n");
    let (c1, c2, t1, t2) = (cart(0), cart(1), tax(0), tax(1));
    let (core, app, mail, till) = (toml("shop-core"), toml("shop-app"), toml("shop-mail"), toml("shop-till"));
    let files = [
        ("Cargo.toml", "[workspace]\nmembers = [\"core\", \"app\", \"mail\", \"till\"]\n"),
        ("core/Cargo.toml", core.as_str()),
        ("core/src/lib.rs", "pub mod cart;\npub mod tax;\n"),
        ("core/src/cart.rs", &c1),
        ("core/src/tax.rs", &t1),
        ("app/Cargo.toml", &app),
        ("app/src/lib.rs", "use shop_core::cart::Cart;\n\npub fn empty() -> Cart {\n    Cart::new()\n}\n"),
        ("mail/Cargo.toml", &mail),
        ("mail/src/lib.rs", "use shop_core::cart::Cart;\n\npub fn list(_c: &Cart) -> Vec<u32> {\n    Vec::new()\n}\n"),
        ("till/Cargo.toml", &till),
        ("till/src/lib.rs", "use shop_core::tax::Tax;\n\npub fn owed(n: u32) -> Tax {\n    n.into()\n}\n"),
    ];
    let (_r, rep) = Repo::after("rust-new", &files, &[("core/src/cart.rs", &c2)]);
    assert_eq!(rep.commands, ["cargo test -p shop-app", "cargo test -p shop-core"], "{:?}", rep.impacted);
    let (_r, rep) = Repo::after("rust-from", &files, &[("core/src/tax.rs", &t2)]);
    assert_eq!(rep.commands, ["cargo test -p shop-core", "cargo test -p shop-till"], "{:?}", rep.impacted);
}

/// The importer names a default export as it likes, and so does a barrel.
#[test]
fn a_default_export_is_followed_under_the_importers_name() {
    let slug = |how: &str| format!("export default function slugOf(s: string) {{\n  return s.{how}();\n}}\n");
    let button = |n: u32| format!("const Button = () => {{\n  return {n};\n}};\n\nexport default Button;\n");
    let (s1, s2, b1, b2) = (slug("toLowerCase"), slug("toUpperCase"), button(1), button(2));
    let files = [
        ("src/lib/slug.ts", s1.as_str()),
        ("src/links.test.ts", "import slugify from \"./lib/slug\";\nit(\"lowers\", () => slugify(\"A\"));\n"),
        (
            "src/title.ts",
            "import toSlug from \"@/lib/slug\";\nexport const title = (s: string) => toSlug(s);\nexport const plain = () => 1;\n",
        ),
        ("src/title.test.ts", "import { title } from \"./title\";\nit(\"t\", () => title(\"A\"));\n"),
        ("src/plain.test.ts", "import { plain } from \"./title\";\nit(\"t\", () => plain());\n"),
        ("src/ui/Button.tsx", &b1),
        ("src/ui/index.ts", "export { default as PrimaryButton } from \"./Button\";\n"),
        ("src/page.test.tsx", "import { PrimaryButton } from \"./ui\";\nit(\"b\", () => PrimaryButton());\n"),
        ("src/ui/Big.tsx", "import Base from \"./Button\";\n\nexport default memo(Base);\n"),
        ("src/wide.test.tsx", "import Wide from \"./ui/Big\";\nit(\"b\", () => Wide());\n"),
    ];
    let (_r, rep) = Repo::after("default", &files, &[("src/lib/slug.ts", &s2)]);
    assert_eq!(rep.tests, ["src/links.test.ts", "src/title.test.ts"], "{:?}", rep.reasons);
    let (_r, rep) = Repo::after("default-barrel", &files, &[("src/ui/Button.tsx", &b2)]);
    assert_eq!(rep.tests, ["src/page.test.tsx", "src/wide.test.tsx"], "{:?}", rep.reasons);
}

/// Data is followed through the code that names it; data nothing names is said to be so.
#[test]
fn a_changed_data_file_reaches_what_reads_it() {
    let files = [
        ("tests/data/orders.json", "[1, 2]\n"),
        (
            "tests/test_loader.py",
            "import json, os\n\nDATA = os.path.join(os.path.dirname(__file__), \"data\")\n\ndef test_a():\n    assert json.load(open(os.path.join(DATA, \"orders.json\"))) == [1, 2]\n",
        ),
        ("shop/data/rates.json", "{}\n"),
        (
            "shop/tax.py",
            "import json\nfrom pathlib import Path\n\ndef rate_of(x):\n    return json.loads((Path(__file__).parent / \"data\" / \"rates.json\").read_text())[x]\n\ndef plain():\n    return 1\n",
        ),
        ("tests/test_rate.py", "from shop.tax import rate_of\n\ndef test_a():\n    assert rate_of(\"a\")\n"),
        ("tests/test_plain.py", "from shop.tax import plain\n\ndef test_a():\n    assert plain()\n"),
        ("web/plans.json", "{}\n"),
        (
            "web/plans.ts",
            "import plans from \"./plans.json\";\nexport const cheapest = () => plans.basic;\nexport const version = () => 1;\n",
        ),
        ("web/cheap.test.ts", "import { cheapest } from \"./plans\";\nit(\"c\", () => cheapest());\n"),
        ("web/version.test.ts", "import { version } from \"./plans\";\nit(\"c\", () => version());\n"),
        ("other/plans.json", "{}\n"),
        ("shop/data/be.json", "{}\n"),
        ("README.md", "hi\n"),
    ];
    let change = |p: &str| Repo::after("data", &files, &[(p, "[3]\n")]).1;
    for (p, test) in [
        ("tests/data/orders.json", "tests/test_loader.py"),
        ("shop/data/rates.json", "tests/test_rate.py"),
        ("web/plans.json", "web/cheap.test.ts"),
    ] {
        let rep = change(p);
        assert_eq!(rep.tests, [test], "{p}: {:?}", rep.reasons);
        assert!(rep.unfollowed.is_empty(), "{:?}", rep.unfollowed);
    }
    for p in ["shop/data/be.json", "other/plans.json"] {
        let rep = change(p);
        assert!(rep.tests.is_empty(), "{p}: {:?}", rep.reasons);
        assert_eq!(rep.unfollowed, [format!("`{p}` (no code names this file)")]);
    }
    assert!(change("README.md").unfollowed.is_empty());
}

/// What still imports a deleted module breaks, and so does what gets its names from there.
#[test]
fn a_deleted_module_reaches_what_still_imports_it() {
    let files = [
        ("shop/old_vat.py", "def vat(n):\n    return n\n"),
        ("shop/checkout.py", "from shop.old_vat import vat\n\ndef total_due(n):\n    return vat(n)\n"),
        ("tests/test_payment.py", "from shop.checkout import total_due\n\ndef test_a():\n    assert total_due(1)\n"),
        ("tests/test_direct.py", "from shop import old_vat\n\ndef test_a():\n    assert old_vat.vat(1)\n"),
        ("tests/test_other.py", "def test_a():\n    assert \"old_vat\"\n"),
        ("tests/api/conftest.py", "import pytest\n\n@pytest.fixture\ndef client():\n    return 1\n"),
        ("tests/api/test_client.py", "def test_a(client):\n    assert client\n"),
        ("tests/api/test_none.py", "def test_a():\n    assert 1\n"),
        ("web/slug.ts", "export const slugOf = () => 1;\n"),
        ("web/slug.test.ts", "import { slugOf } from \"./slug\";\nit(\"s\", () => slugOf());\n"),
    ];
    let gone = |p: &str| Repo::after("deleted", &files, &[(p, "gone")]).1;
    let rep = gone("shop/old_vat.py");
    assert_eq!(rep.tests, ["tests/test_direct.py", "tests/test_payment.py"], "{:?}", rep.reasons);
    let rep = gone("tests/api/conftest.py");
    assert_eq!(rep.tests, ["tests/api/test_client.py"], "{:?}", rep.reasons);
    let rep = gone("web/slug.ts");
    assert_eq!(rep.tests, ["web/slug.test.ts"], "{:?}", rep.reasons);
    // A folder took its place, with the same names.
    let edit = [("web/slug.ts", "gone"), ("web/slug/index.ts", "export const slugOf = () => 1;\n")];
    let (_r, rep) = Repo::after("moved", &files, &edit);
    assert!(rep.reasons["web/slug.test.ts"].starts_with("web/slug/index.ts:slugOf"), "{:?}", rep.reasons);
}

/// jest and Playwright take a path for a pattern, in which `[slug]` is one letter.
#[test]
fn jest_is_given_paths_not_patterns() {
    let test = "app/(shop)/[slug]/title.test.js";
    let files = [
        ("package.json", "{\"name\": \"web\", \"scripts\": {\"test\": \"jest\"}}\n"),
        ("app/title.js", "export function titleOf(a) {\n  return a;\n}\n"),
        (test, "import { titleOf } from \"../../title\";\nit(\"t\", () => titleOf(1));\n"),
    ];
    let (r, rep) =
        Repo::after("jest", &files, &[("app/title.js", "export function titleOf(a) {\n  return a + 1;\n}\n")]);
    assert_eq!(
        rep.commands,
        ["npm --prefix . test -- --runTestsByPath 'app/(shop)/[slug]/title.test.js' --passWithNoTests"]
    );
    let escaped = r"npx jest 'app/\(shop\)/\[slug\]/title.test.js'";
    assert_eq!(rep.test_command(&r.0, Some("npx jest {tests}")).as_deref(), Some(escaped));
    let plain = "npx vitest run 'app/(shop)/[slug]/title.test.js'";
    assert_eq!(rep.test_command(&r.0, Some("npx vitest run {tests}")).as_deref(), Some(plain));
    r.write("gittem.toml", "[test.commands]\n\".\" = \"npx playwright test {tests}\"\n");
    let rep = r.analyze(None, true);
    assert_eq!(rep.commands, [r"npx playwright test 'app/\(shop\)/\[slug\]/title.test.js'"]);
}

/// A builder that a function returns: its users never name the builder's class. And a test that
/// only loads the changed code is counted, not selected.
#[test]
fn a_method_is_followed_to_who_gets_the_object_from_a_function() {
    let builder = |n: u32| {
        format!(
            "export class OrderBuilder {{\n  constructor(private x: number) {{}}\n  settle() {{\n    return this.x + {n};\n  }}\n}}\n"
        )
    };
    let files = [
        ("package.json", "{\"name\": \"@shop/orders\"}"),
        ("packages/orders/package.json", "{\"name\": \"@shop/orders\"}"),
        (
            "packages/orders/index.ts",
            "export * from './builder.js';\nexport * from './desk.js';\nexport * from './tax.js';\n",
        ),
        ("packages/orders/builder.ts", &builder(1)),
        ("packages/orders/tax.ts", "export function taxOf(n: number) {\n  return n;\n}\n"),
        (
            "packages/orders/desk.ts",
            "import { OrderBuilder } from './builder.js';\n\nexport class Desk {\n  static openOrder(x: number) {\n    return new OrderBuilder(x);\n  }\n}\n",
        ),
        (
            "e2e/desk.spec.ts",
            "import { Desk } from '@shop/orders';\ntest('it', () => {\n  Desk.openOrder(1).settle();\n});\n",
        ),
        (
            "e2e/bank.spec.ts",
            "import { taxOf } from '@shop/orders';\ntest('it', () => {\n  bank.settle(taxOf(1));\n});\n",
        ),
        ("e2e/alone.spec.ts", "test('it', () => {\n  bank.settle(2);\n});\n"),
    ];
    let (_r, rep) = Repo::after("maker", &files, &[("packages/orders/builder.ts", &builder(2))]);
    assert_eq!(rep.tests, ["e2e/desk.spec.ts"], "{:?}", rep.reasons);
    assert_eq!(rep.loaded, 1);
    assert!(rep.loaded_note().unwrap().starts_with("1 more test file"));
}
