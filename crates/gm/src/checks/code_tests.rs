//! Rules about the shape of code: the kinds of rule teams ask for, on Python and TypeScript, and a
//! repository's own `sgconfig.yml`.

use super::tests::{Repo, one};
use super::*;

const TIMEOUT: &str = "version: 1
checks:
  - id: requests-need-a-timeout
    kind: code
    language: python
    paths: 'src/**/*.py'
    message: '`$METHOD` waits for ever without a timeout'
    rule:
      pattern: requests.$METHOD($$$ARGS)
      not:
        has: { kind: argument_list, has: { kind: keyword_argument, regex: '^timeout' } }
    valid: 'requests.get(url, timeout=5)'
    invalid: ['requests.get(url)', 'requests.post(url, json={\"timeout\": 1})']
";

fn found(r: &CheckReport, id: &str) -> Vec<(String, usize)> {
    one(r, id).violations.iter().map(|v| (v.path.clone(), v.line.unwrap_or(0))).collect()
}

fn at(of: &[(&str, usize)]) -> Vec<(String, usize)> {
    of.iter().map(|(p, l)| (p.to_string(), *l)).collect()
}

#[test]
fn a_call_that_leaves_out_an_argument() {
    let r = Repo::new("code-timeout");
    r.write(".gittem/checks.yaml", TIMEOUT)
        .write("src/a.py", "import requests\n\nrequests.get(u, timeout=3)\nrequests.post(\n    u,\n    data=b,\n)\n")
        .write("src/b.py", "import requests\nrequests.get(u)  # gittem-allow: requests-need-a-timeout, a test server\n")
        .write("src/c.py", "# requests.get(u)\ns = 'requests.get(u)'\n")
        .write("tools/d.py", "requests.get(u)\n");
    let rep = r.run(Mode::Tree, None);
    let c = one(&rep, "requests-need-a-timeout");
    assert_eq!(found(&rep, "requests-need-a-timeout"), at(&[("src/a.py", 4)]));
    assert_eq!(c.violations[0].message, "`post` waits for ever without a timeout");
    assert_eq!(c.files_checked, 3);
    assert!(c.idle.is_empty(), "{:?}", c.idle);
}

#[test]
fn a_component_used_past_its_wrapper() {
    let r = Repo::new("code-dialog");
    r.write(
        ".gittem/checks.yaml",
        "version: 1
checks:
  - id: own-dialog
    kind: code
    language: typescript
    except: 'src/ui/dialog.tsx'
    rule:
      any:
        - pattern: <Dialog $$$P>$$$C</Dialog>
        - pattern: <Dialog $$$P />
",
    )
    .write("src/ui/dialog.tsx", "export const Own = () => <Dialog open>hi</Dialog>\n")
    .write(
        "src/page.tsx",
        "export const A = () => <OwnDialog open>hi</OwnDialog>\nexport const B = () => <Dialog open />\n",
    )
    .write("src/type.ts", "type Dialog = string\n");
    assert_eq!(found(&r.run(Mode::Tree, None), "own-dialog"), at(&[("src/page.tsx", 2)]));
}

#[test]
fn a_comparison_that_belongs_in_one_folder() {
    let r = Repo::new("code-role");
    r.write(
        ".gittem/checks.yaml",
        "version: 1
checks:
  - id: roles-in-auth
    kind: code
    language: [python, typescript]
    except: 'auth/**'
    rule:
      any:
        - pattern: $U.role == $R
        - pattern: $U.role != $R
        - pattern: $U.role === $R
",
    )
    .write("auth/a.py", "ok = user.role == 'admin'\n")
    .write("api/a.py", "if user.role == 'admin':\n    pass\nrole = user.role\n")
    .write("web/a.ts", "if (user.role === 'admin') go()\nconst r = user.role\n");
    let rep = r.run(Mode::Tree, None);
    assert!(rep.parse_errors.is_empty(), "{:?}", rep.parse_errors);
    assert_eq!(found(&rep, "roles-in-auth"), at(&[("api/a.py", 1), ("web/a.ts", 1)]));
}

#[test]
fn a_function_that_must_also_call_another() {
    let r = Repo::new("code-audit");
    r.write(
        ".gittem/checks.yaml",
        "version: 1
checks:
  - id: orders-are-audited
    kind: code
    language: python
    rule:
      kind: function_definition
      has: { pattern: orders.insert($$$A), stopBy: end }
      not: { has: { pattern: audit($$$A), stopBy: end } }
  - id: orders-are-audited-web
    kind: code
    language: typescript
    rule:
      kind: function_declaration
      has: { pattern: orders.insert($$$A), stopBy: end }
      not: { has: { pattern: audit($$$A), stopBy: end } }
",
    )
    .write(
        "a.py",
        "def good(o):\n    orders.insert(o)\n    audit(o)\n\ndef bad(o):\n    if o:\n        orders.insert(o)\n",
    )
    .write("a.ts", "function good(o) { orders.insert(o); audit(o) }\nfunction bad(o) { orders.insert(o) }\n");
    let rep = r.run(Mode::Tree, None);
    assert_eq!(found(&rep, "orders-are-audited"), at(&[("a.py", 5)]));
    assert_eq!(found(&rep, "orders-are-audited-web"), at(&[("a.ts", 2)]));
}

#[test]
fn the_scripts_of_a_page() {
    let r = Repo::new("code-page");
    r.write(
        ".gittem/checks.yaml",
        "version: 1\nchecks:\n  - id: no-log\n    kind: code\n    language: javascript\n    rule: { pattern: console.log($$$A) }\n",
    )
    .write("a.html", "<p>café console.log(0)</p>\n<!-- <script>console.log(1)</script> -->\n<script type=\"module\">\n  console.log(2)\n</script>\n<script lang=\"ts\">console.log(3)</script>\n");
    assert_eq!(found(&r.run(Mode::Tree, None), "no-log"), at(&[("a.html", 4)]));
}

#[test]
fn mistakes_in_a_rule_are_errors_with_a_line() {
    let of = |body: &str| {
        let c = parse(&format!("checks:\n  - id: x\n    kind: code\n{body}"));
        assert!(c.checks.is_empty());
        (c.errors[0].line, c.errors[0].message.clone())
    };
    assert!(of("    language: python\n").1.contains("needs `rule`"));
    assert!(of("    rule: { pattern: a }\n").1.contains("needs `language`"));
    let (line, m) = of("    language: cobol\n    rule: { pattern: a }\n");
    assert_eq!(line, Some(4));
    assert!(m.contains("`cobol` isn't a language"), "{m}");
    let (line, m) = of("    language: python\n    rule: { kind: no_such_node }\n");
    assert_eq!(line, Some(5));
    assert!(m.contains("no_such_node"), "{m}");
    assert!(of("    language: python\n    rule: { patern: a }\n").1.contains("in python"));
}

#[test]
fn known_violations_and_wrong_examples() {
    let r = Repo::new("code-known");
    r.write(".gittem/checks.yaml", TIMEOUT).write("src/a.py", "requests.get(u)\n");
    known::record(&r.0, "requests-need-a-timeout", false).unwrap();
    let c = one(&r.run(Mode::Tree, None), "requests-need-a-timeout");
    assert_eq!((c.status.as_str(), c.known), ("pass", Some(1)));
    r.write(
        ".gittem/checks.yaml",
        &TIMEOUT.replace("valid: 'requests.get(url, timeout=5)'", "valid: 'requests.get(url)'"),
    );
    assert_eq!(one(&r.run(Mode::Tree, None), "requests-need-a-timeout").status, "fail");
}

#[test]
fn the_rules_of_an_sgconfig() {
    let r = Repo::new("code-sg");
    r.write("sgconfig.yml", "ruleDirs: [rules]\nutilDirs: [utils]\nlanguageGlobs: { html: ['*.vue'] }\n")
        .write("utils/literal.yml", "id: is-literal\nlanguage: python\nrule: { any: [{ kind: string }, { kind: integer }] }\n")
        .write(
            "rules/py.yml",
            "id: no-print\nlanguage: Python\nseverity: error\nmessage: Don't print $A\nignores: ['scripts/*']\nrule:\n  pattern: print($A)\n---\nid: print-literal\nlanguage: python\nseverity: hint\nmessage: a literal\nfiles: ['app/*.py']\nrule:\n  pattern: print($A)\nconstraints:\n  A: { matches: is-literal }\n---\nid: off\nlanguage: python\nseverity: off\nrule: { pattern: eval($A) }\n",
        )
        .write("rules/deep/css.yml", "id: css\nlanguage: css\nrule: { kind: declaration }\n")
        .write("rules/bad.yml", "id: bad\nlanguage: python\nrule: { kind: nope }\n")
        .write("app/deep/a.py", "print('x')\nprint(y)\n# ast-grep-ignore: no-print\nprint(z)\n")
        .write("scripts/deep/b.py", "print(1)\n")
        .write(".hidden/c.py", "print(1)\n");
    let rep = r.run(Mode::Tree, None);
    assert!(rep.config_found);
    assert_eq!(found(&rep, "no-print"), at(&[("app/deep/a.py", 1), ("app/deep/a.py", 2)]));
    let c = one(&rep, "no-print");
    assert_eq!((c.def.severity.as_str(), c.def.source.as_deref()), ("error", Some("rules/py.yml")));
    assert_eq!(c.violations[0].message, "Don't print 'x'");
    assert_eq!(found(&rep, "print-literal"), at(&[("app/deep/a.py", 1)]));
    assert_eq!(one(&rep, "print-literal").def.severity, "warn");
    assert_eq!(one(&rep, "off").status, "disabled");
    assert!(rep.parse_errors.is_empty(), "{:?}", rep.parse_errors);
    assert!(rep.notes.iter().any(|n| n.starts_with("rules/bad.yml: not run here: ")), "{:?}", rep.notes);
    assert!(rep.notes.iter().any(|n| n.contains("css")), "{:?}", rep.notes);
    assert!(rep.notes.iter().any(|n| n.contains("languageGlobs")), "{:?}", rep.notes);
}
