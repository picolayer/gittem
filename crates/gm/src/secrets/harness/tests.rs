//! The agents' settings files, in folders made for the test.

use super::*;

fn places(name: &str) -> Places {
    let home = std::env::temp_dir().join(format!("gm-harness-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    for d in [".claude", ".codex"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    Places { claude: home.join(".claude"), codex: home.join(".codex"), gittem: home.join(".gittem"), home }
}

fn yes(_: &Change) -> bool {
    true
}

/// Add to files with these texts, check what they hold, take it out again, and return the texts
/// in between.
fn there_and_back(name: &str, claude: &str, codex: &str) -> (String, String) {
    let at = places(name);
    let (c, x) = (at.claude.join("settings.json"), at.codex.join("config.toml"));
    std::fs::write(&c, claude).unwrap();
    std::fs::write(&x, codex).unwrap();
    assert!(add(&at, yes).iter().all(|(ok, _)| *ok), "{name}");
    let text = |p: &Path| std::fs::read_to_string(p).unwrap();
    let now = (text(&c), text(&x));
    let deny = jsonc::parse(&now.0).unwrap()["permissions"]["deny"].clone();
    for r in ["Read(~/.gittem/secrets/**)", "Edit(~/.gittem/secrets/**)"] {
        assert!(deny.as_array().unwrap().iter().any(|d| d == r), "{}", now.0);
    }
    // Again changes nothing.
    add(&at, |_| panic!("nothing is left to add"));
    assert_eq!(now, (text(&c), text(&x)));
    assert!(take_out(&at).iter().all(|(_, r)| r.is_ok()));
    assert_eq!((text(&c).as_str(), text(&x).as_str()), (claude, codex), "{name}");
    assert!(at.recorded().is_empty());
    std::fs::remove_dir_all(&at.home).unwrap();
    now
}

#[test]
fn comments_order_and_layout_stay() {
    let claude = r#"{
  // the model we agreed on
  "model": "opus",
  "permissions": {
    "allow": ["Bash(make *)"], /* builds */
    "deny": [
      "Read(./notes/**)" // mine
    ],
    "defaultMode": "plan"
  },
  "env": { "SHOP": "books" }
}
"#;
    let codex = "# how I like it\nmodel = \"x\"\n\n[tools]\nweb = true # yes\n";
    let (c, x) = there_and_back("layout", claude, codex);
    assert!(c.contains("// the model we agreed on") && c.contains("/* builds */") && c.contains("// mine"), "{c}");
    assert!(x.starts_with(codex) && x.contains("[shell_environment_policy]\nignore_default_excludes = false\n"), "{x}");
}

#[test]
fn every_shape_of_the_settings_goes_back_to_what_it_was() {
    let shapes = [
        "{}\n",
        "{\"model\":\"opus\"}",
        "{\n\t\"model\": \"opus\"\n}\n",
        "{\n  \"permissions\": {}\n}\n",
        "{\n  \"permissions\": { \"deny\": [] }\n}\n",
        "{\n  \"permissions\": { \"deny\": [\"WebFetch\"] }\n}\n",
        "{\n  \"permissions\": {\n    \"allow\": [\n      \"WebFetch\"\n    ]\n  }\n}\n",
    ];
    for (n, s) in shapes.iter().enumerate() {
        there_and_back(&format!("shape{n}"), s, "[shell_environment_policy]\ninherit = \"all\"\n");
    }
    // A comma after the last one stays valid too.
    let (c, _) = jsonc::add("{\"permissions\": {\"deny\": [\"A\",],},}", &DENY, &["B".into()]).unwrap();
    assert_eq!(jsonc::parse(&c).unwrap()["permissions"]["deny"], serde_json::json!(["A", "B"]));
}

#[test]
fn what_was_added_since_stays() {
    let at = places("since");
    let c = at.claude.join("settings.json");
    add(&at, yes);
    let mine = std::fs::read_to_string(&c).unwrap().replace("\"deny\": [", "\"deny\": [\n      \"WebSearch\",");
    std::fs::write(&c, mine).unwrap();
    take_out(&at);
    assert!(!at.codex.join("config.toml").exists(), "gm made it, and nothing else is in it");
    let v = jsonc::parse(&std::fs::read_to_string(&c).unwrap()).unwrap();
    assert_eq!(v, serde_json::json!({ "permissions": { "deny": ["WebSearch"] } }));
    std::fs::remove_dir_all(&at.home).unwrap();
}

#[test]
fn a_choice_a_link_and_a_broken_file_are_left_alone() {
    let at = places("left");
    let (c, x) = (at.claude.join("settings.json"), at.codex.join("config.toml"));
    for own in ["inherit = \"core\"", "ignore_default_excludes = true", "exclude = [\"AWS_*\"]"] {
        let text = format!("[shell_environment_policy]\n{own}\n");
        std::fs::write(&x, &text).unwrap();
        std::fs::write(&c, "{ \"model\": ").unwrap();
        let said = add(&at, |_| panic!("nothing to agree to"));
        assert!(!said[0].0 && said[0].1.contains("left as it is"), "{}", said[0].1);
        assert_eq!(std::fs::read_to_string(&x).unwrap(), text);
        assert_eq!(std::fs::read_to_string(&c).unwrap(), "{ \"model\": ");
    }
    // Not agreed to: nothing is written or remembered.
    std::fs::write(&c, "{}").unwrap();
    assert!(!add(&at, |_| false)[0].0);
    assert_eq!(std::fs::read_to_string(&c).unwrap(), "{}");
    assert!(at.recorded().is_empty());
    #[cfg(unix)]
    {
        let real = at.home.join("dotfiles.json");
        std::fs::write(&real, "{}").unwrap();
        std::fs::remove_file(&c).unwrap();
        std::os::unix::fs::symlink(&real, &c).unwrap();
        assert!(add(&at, yes)[0].1.contains("it is a link"));
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "{}");
    }
    // No agent here: no folder is made for one.
    std::fs::remove_dir_all(&at.claude).unwrap();
    std::fs::remove_dir_all(&at.codex).unwrap();
    assert!(add(&at, yes).is_empty() && !at.claude.exists());
    std::fs::remove_dir_all(&at.home).unwrap();
}

#[test]
fn a_store_outside_the_home_folder_is_named_from_the_root() {
    let mut at = places("root");
    at.gittem = PathBuf::from("/srv/gittem");
    assert_eq!(at.rules()[0], "Read(//srv/gittem/secrets/**)");
    std::fs::remove_dir_all(&at.home).unwrap();
}

#[test]
fn the_change_is_shown_as_a_diff() {
    assert_eq!(diff("a\nb\nc\nd\n", "a\nb\nx\nc\nd\n"), "      a\n      b\n    + x\n      c\n      d\n");
    assert_eq!(diff("", "x\n"), "    + x\n");
}
