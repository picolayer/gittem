//! Reading, writing and moving settings files.

use super::*;
use crate::config::cli::{migrate, migrate_user};

struct Tmp(PathBuf);

impl Tmp {
    fn new(name: &str, files: &[(&str, &str)]) -> Tmp {
        let d = std::env::temp_dir().join(format!("gm-config-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        let t = Tmp(d);
        files.iter().for_each(|(p, text)| t.write(p, text));
        t
    }
    fn write(&self, p: &str, text: &str) {
        let p = self.0.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn a_section_comes_from_either_place_and_else_from_its_old_file() {
    let t =
        Tmp::new("places", &[(".gittem/licenses.yaml", "allow: [MIT]\n"), (".gittem/project.yaml", "deps:\n  a: 1\n")]);
    let licenses = || section(&t.0, None, Section::Licenses);
    assert_eq!(licenses().unwrap().unwrap(), "allow: [MIT]\n");
    t.write(NESTED, "[docs]\nfiles = ['a.md']\n");
    // The new file doesn't say: the old one still counts.
    assert_eq!(licenses().unwrap().unwrap(), "allow: [MIT]\n");
    assert!(section(&t.0, None, Section::Docs).unwrap().unwrap().contains("docs:\n- a.md"));
    t.write(NESTED, "[licenses]\nallow = ['ISC']\n");
    assert!(licenses().unwrap().unwrap().contains("ISC"));
    assert!(project(&t.0, "deps").contains("a: 1"));
    // Two files can disagree about what agents may do.
    t.write(FILE, "");
    assert!(licenses().unwrap_err().contains("keep one"));
}

#[test]
fn a_mistake_in_the_file_is_never_no_settings() {
    let t = Tmp::new(
        "broken",
        &[(FILE, "name = \"x\"\n[secrets]\nstages = [\n"), (".gittem/secrets.yaml", "stages: [dev]\n")],
    );
    let e = section(&t.0, None, Section::Secrets).unwrap_err();
    assert!(e.starts_with("gittem.toml: line "), "{e}");
    assert!(crate::secrets::load_policy(&t.0, false).is_err());
    assert!(crate::quarantine::at(&t.0, "HEAD").is_ok(), "nothing is committed here");
    let c = crate::checks::load(&t.0);
    assert!(c.found && c.errors[0].line.is_some());
}

#[test]
fn switches_and_unknown_sections() {
    let t = Tmp::new(
        "switch",
        &[(FILE, "diagnostics = \"off\" # slow\ncoverge = \"track\"\n[verify]\ncoverage = \"track\"\n")],
    );
    assert!(switch(&t.0, "diagnostics", "off"));
    assert!(!switch(&t.0, "coverage", "track"), "in a table it's something else");
    let u = unread(&t.0);
    assert_eq!(u.len(), 1);
    assert!(u[0].contains("`coverge`") && u[0].contains("did you mean `coverage`?"), "{u:?}");
}

#[test]
fn ci_is_read_by_three_owners() {
    let t = Tmp::new(
        "ci",
        &[(FILE, "[ci]\nverified_skips = [\"main\"]\ntrusted_keys = [\"ab12 laptop\"]\n[[ci.allow]]\nrule = \"x\"\n")],
    );
    let ci = section(&t.0, None, Section::Ci).unwrap().unwrap();
    assert!(ci.contains("verified_skips") && !ci.contains("allow") && !ci.contains("trusted_keys"), "{ci}");
    assert_eq!(section(&t.0, None, Section::Keys).unwrap().unwrap(), "ab12 laptop");
    // Exceptions alone say nothing about skipping.
    t.write(FILE, "[[ci.allow]]\nrule = \"x\"\n");
    assert_eq!(section(&t.0, None, Section::Ci).unwrap(), None);
}

#[test]
fn old_files_move_with_their_comments() {
    let t = Tmp::new(
        "migrate",
        &[
            (
                PROJECT,
                "version: 1\nname: shop\n# Where work lands.\nbranches:\n  default: develop # not main\ntools:\n  python:\n    lint: off\nrelease:\n  files:\n    # The binary's version.\n    - path: Cargo.toml\n      kind: cargo\n    # The app's.\n    - path: app/package.json\nci:\n  allow:\n    - rule: x\n      reason: \"it's fine\"\n",
            ),
            (
                ".gittem/checks.yaml",
                "# House rules.\nversion: 1\nbase: origin/develop\nchecks:\n  # Logs go through the logger.\n  - id: no-log\n    description: No console.log\n    kind: forbid_pattern\n    pattern: 'console\\.log\\('\n    paths: src/**\n    # Scripts may.\n    except: [scripts/**]\n  - id: together\n    description: Both\n    kind: change_together\n    when: { any: 'db/*.sql' }\n    require: docs/db.md\n",
            ),
            (".gittem/ci.yaml", "verified_skips: [develop]\n"),
            (".gittem/verified-keys", "# Laptops\nab12  one\n"),
            (".gittem/quarantine.yaml", "tests:\n  - test: a::b\n    owner: maya\n    since: 2026-01-02\n"),
            (
                ".gittem/services.yaml",
                "services:\n  api:\n    run: |\n      cd api\n      ./serve\n    env: { PORT: '80' }\n",
            ),
            (".gittem/docs.yaml", "docs: [ARCH.md]\n"),
        ],
    );
    let dry = migrate(&t.0, false, true).unwrap().unwrap();
    assert!(!t.0.join(FILE).exists() && t.0.join(PROJECT).exists(), "a dry run changes nothing");
    let before = crate::checks::load(&t.0);
    let m = migrate(&t.0, false, false).unwrap().unwrap();
    assert_eq!(m.text, dry.text);
    let s = &m.text;
    for part in [
        "# Where work lands.\n[branches]\ndefault = \"develop\" # not main\nchecks_base = \"origin/develop\"\n",
        "[tools.python]\nlint = \"off\"\n",
        "# The binary's version.\n[[release.files]]\npath = \"Cargo.toml\"\n",
        "# The app's.\n[[release.files]]\n",
        "# Logs go through the logger.\n[[checks]]\nid = \"no-log\"\n",
        "pattern = 'console\\.log\\('\n",
        "# Scripts may.\nexcept = [\"scripts/**\"]\n",
        "when = { any = \"db/*.sql\" }\n",
        "# Laptops\ntrusted_keys = [\"ab12  one\"]\n",
        "since = \"2026-01-02\"\n",
        "run = '''\ncd api\n./serve\n'''\n",
        "files = [\"ARCH.md\"]\n",
        "# House rules.\n",
    ] {
        assert!(s.contains(part), "{part}\n--- not in\n{s}");
    }
    assert!(!s.contains("version = 1"));
    assert!(!t.0.join(PROJECT).exists() && !t.0.join(".gittem/checks.yaml").exists());
    let after = crate::checks::load(&t.0);
    assert!(after.errors.is_empty(), "{:?}\n{s}", after.errors);
    assert!(after.path == FILE && after.base == before.base);
    let ids = |c: &crate::checks::Config| c.checks.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&after), ids(&before));
    assert!(unread(&t.0).is_empty());
    assert!(migrate(&t.0, false, false).unwrap().is_none(), "nothing is left to move");
}

#[test]
fn a_person_s_old_files_move_when_a_setting_is_saved() {
    let t = Tmp::new(
        "user",
        &[
            ("resources.yaml", "# Mine.\nidle_minutes: 10\nmemory: 1GB\nresources:\n  docker:\n    idle_minutes: 5\n"),
            ("build-cache.yaml", "sccache: true\nsize: 20GB\n"),
        ],
    );
    assert!(migrate_user(&t.0, true).unwrap().is_some());
    edit_user(&t.0, |d| d["hub"]["memory"] = toml_edit::value("2GB")).unwrap();
    assert!(!t.0.join("resources.yaml").exists() && !t.0.join("build-cache.yaml").exists());
    let s = std::fs::read_to_string(user_file(&t.0)).unwrap();
    assert!(s.contains("memory = \"2GB\"") && s.contains("# Mine.") && s.contains("[resources.docker]"), "{s}");
    let y = user(&t.0, Section::Resources).unwrap().unwrap();
    let v: Value = yaml(&y).unwrap();
    assert_eq!(v["idle_minutes"], Value::from(10));
    assert_eq!(v["resources"]["docker"]["idle_minutes"], Value::from(5));
    assert!(user(&t.0, Section::BuildCache).unwrap().unwrap().contains("20GB"));
}

#[test]
fn an_entry_goes_after_the_others_of_its_list() {
    let s = "name = \"x\"\n\n[[checks]]\nid = \"a\"\n[checks.when]\nany = \"x\"\n\n# Ours.\n[docs]\nfiles = []\n";
    let new = with_entry(s, "checks", "[[checks]]\nid = \"b\"\n");
    assert_eq!(
        new,
        "name = \"x\"\n\n[[checks]]\nid = \"a\"\n[checks.when]\nany = \"x\"\n\n[[checks]]\nid = \"b\"\n\n# Ours.\n[docs]\nfiles = []\n"
    );
    assert_eq!(with_entry("", "checks", "[[checks]]\n"), "[[checks]]\n");
}

#[test]
fn strings_are_quoted_so_that_they_read_back() {
    for s in [
        "plain",
        "it's",
        "a\\b",
        "say \"hi\"",
        "it's \"both\" \\",
        "two\nlines",
        "\nfirst",
        "tab\t",
        "'''\n",
        "ends'\n'",
    ] {
        let t: toml::Table = format!("a = {}", quoted(s)).parse().unwrap_or_else(|e| panic!("{s:?}: {e}"));
        assert_eq!(t["a"].as_str(), Some(s));
    }
}
