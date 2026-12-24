//! Tests of notes end to end: anchors, and notes written, then followed as the code changes.

use super::*;
use crate::index::CodeIndex;

fn repo(files: &[(&str, &str)]) -> PathBuf {
    let t = std::env::temp_dir().join(format!("gm-notes-{}", uuid::Uuid::new_v4()));
    for (p, c) in files {
        let f = t.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, c).unwrap();
    }
    t
}

fn commit(t: &Path) {
    for args in
        [&["init", "-q"][..], &["add", "."], &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"]]
    {
        crate::git::run(t, args).unwrap();
    }
}

const SRC: &str = "class Batcher:\n    def flush(self, items):\n        \"\"\"Send what's queued.\"\"\"\n        for i in range(3):\n            if self.send(items):\n                return True\n        return False\n\n\ndef helper(x):\n    return x + 1\n";

#[test]
fn anchors_round_trip() {
    for s in [".", "src/app/", "src/app/x.py", "src/x.py#Batcher.flush", "src/x.py#Batcher.flush > for[0] > if[1]"] {
        assert_eq!(Anchor::parse(s).render(), s);
    }
    assert_eq!(Anchor::parse("src/x.py#A.b").symbol_name(), Some(("b", Some("A"))));
}

#[test]
fn notes_follow_the_code() {
    let t = repo(&[("src/batch.py", SRC)]);
    let idx = CodeIndex::build(&t).unwrap();
    let mut rs = Resolver::new(&t, &idx);
    // A block anchor from a line, and a note on the method.
    let a = anchor_from(&mut rs, "src/batch.py:5").unwrap();
    assert_eq!(a.render(), "src/batch.py#Batcher.flush > for[0] > if[0]");
    let block = add(&mut rs, &a, "decision", None, "3 retries match the firmware's backoff.", false, None).unwrap();
    let m = add(
        &mut rs,
        &Anchor::parse("src/batch.py#Batcher.flush"),
        "gotcha",
        None,
        "Must stay idempotent: SQS retries it.",
        false,
        None,
    )
    .unwrap();
    let h = add(&mut rs, &Anchor::parse("src/batch.py#helper"), "concept", None, "Adds one.", false, None).unwrap();
    let (notes, errors) = load(&t);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(notes.len(), 3);
    drop(rs);

    let state = |src: &str, n: &Note| {
        let idx = CodeIndex::build(&t).unwrap();
        let mut rs = Resolver::new(&t, &idx);
        rs.overrides.insert("src/batch.py".into(), src.to_string());
        rs.resolve(n)
    };
    // Comments, docstrings and whitespace don't count.
    let cosmetic = SRC
        .replace("\"\"\"Send what's queued.\"\"\"", "\"\"\"Send everything queued, in order.\"\"\"  # docs")
        .replace("return x + 1", "return  x+1  # plus one");
    assert_eq!(state(&cosmetic, &m).state, State::Current);
    assert_eq!(state(&cosmetic, &h).state, State::Current);
    assert_eq!(state(&cosmetic, &block).state, State::Current);
    // A change to the body needs a look.
    let edited = SRC.replace("return True", "return self.ack(items)");
    assert_eq!(state(&edited, &m).state, State::Changed);
    assert_eq!(state(&edited, &block).state, State::Changed);
    assert_eq!(state(&edited, &h).state, State::Current);
    // Renamed in place, same code: followed.
    let renamed = SRC.replace("def helper(x)", "def plus_one(x)");
    let r = state(&renamed, &h);
    assert_eq!((r.state, r.moved_to.as_deref()), (State::Moved, Some("src/batch.py#plus_one")));
    // A loop added before the block's loop: the block is found where it went.
    let shifted = SRC.replace(
        "        for i in range(3):",
        "        for x in items:\n            x.prepare()\n        for i in range(3):",
    );
    let r = state(&shifted, &block);
    assert_eq!((r.state, r.moved_to.as_deref()), (State::Moved, Some("src/batch.py#Batcher.flush > for[1] > if[0]")));
    // Deleted: orphaned.
    let gone = SRC.replace("def helper(x):\n    return x + 1\n", "");
    assert_eq!(state(&gone, &h).state, State::Orphaned);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_namesake_is_not_the_same_symbol() {
    let t = repo(&[
        ("a.py", "def load(path):\n    with open(path) as f:\n        return json.load(f)\n"),
        ("b.py", "def unrelated():\n    pass\n"),
    ]);
    let idx = CodeIndex::build(&t).unwrap();
    let mut rs = Resolver::new(&t, &idx);
    let n = add(&mut rs, &Anchor::parse("a.py#load"), "gotcha", None, "Paths are relative to the repo.", false, None)
        .unwrap();
    drop(rs);
    // load moves to b.py unchanged: followed. A different `load` in b.py: not followed.
    std::fs::write(t.join("a.py"), "").unwrap();
    std::fs::write(t.join("b.py"), "def load(path):\n    with open(path) as f:\n        return json.load(f)\n")
        .unwrap();
    let idx = CodeIndex::build(&t).unwrap();
    let r = Resolver::new(&t, &idx).resolve(&n);
    assert_eq!((r.state, r.moved_to.as_deref()), (State::Moved, Some("b.py#load")));
    std::fs::write(t.join("b.py"), "def load(name, registry, fallback=None):\n    for k, v in registry.items():\n        if k == name:\n            return v\n    return fallback\n").unwrap();
    let idx = CodeIndex::build(&t).unwrap();
    assert_eq!(Resolver::new(&t, &idx).resolve(&n).state, State::Orphaned);
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn a_block_follows_its_function_to_a_new_name() {
    const FARE: &str = "def base_fare(zones):\n    total = 0\n    for z in zones:\n        total += z.price * z.weight\n        z.seen = True\n    return total\n\n\ndef other(zones):\n    return len(zones)\n";
    let t = repo(&[("src/fare.py", FARE)]);
    commit(&t);
    let idx = CodeIndex::build(&t).unwrap();
    let mut rs = Resolver::new(&t, &idx);
    let a = Anchor::parse("src/fare.py#base_fare > for[0]");
    let note = add(&mut rs, &a, "gotcha", None, "The order of these two matters.", false, None).unwrap();
    let state = |src: &str| {
        let mut rs = Resolver::new(&t, &idx);
        rs.overrides.insert("src/fare.py".into(), src.to_string());
        let r = rs.resolve(&note);
        (r.state, r.moved_to)
    };
    let to = |s: &str| Some(s.to_string());
    let renamed = FARE.replace("base_fare", "zone_fare");
    assert_eq!(state(&renamed), (State::Moved, to("src/fare.py#zone_fare > for[0]")));
    let edited = renamed.replace("        z.seen = True\n", "        z.seen = False\n");
    assert_eq!(state(&edited), (State::Changed, to("src/fare.py#zone_fare > for[0]")));
    // Taken out into a function of its own.
    let out =
        "def base_fare(zones):\n    return add_up(zones)\n\n\n".to_string() + &FARE.replace("base_fare", "add_up");
    assert_eq!(state(&out), (State::Moved, to("src/fare.py#add_up > for[0]")));
    // Two functions with it are no answer, and neither is one with something else.
    let two = renamed.clone() + "\n\n" + &FARE.replace("base_fare", "night_fare").replace("other", "more");
    assert_eq!(state(&two), (State::Orphaned, None));
    let gone = "def other(zones):\n    for z in zones:\n        print(z)\n";
    assert_eq!(state(gone), (State::Orphaned, None));
}

#[test]
fn a_block_does_not_follow_to_a_copy_that_was_there_before() {
    let copy = |name: &str| format!("def {name}(xs):\n    for x in xs:\n        x.send()\n        x.done = True\n\n\n");
    let both = copy("red") + &copy("blue");
    let t = repo(&[("src/a.py", &both)]);
    commit(&t);
    let idx = CodeIndex::build(&t).unwrap();
    let mut rs = Resolver::new(&t, &idx);
    let note = add(&mut rs, &Anchor::parse("src/a.py#red > for[0]"), "gotcha", None, "Why.", false, None).unwrap();
    let mut rs = Resolver::new(&t, &idx);
    rs.overrides.insert("src/a.py".into(), copy("blue"));
    assert_eq!(rs.resolve(&note).state, State::Orphaned);
    let mut rs = Resolver::new(&t, &idx);
    rs.overrides.insert("src/a.py".into(), copy("blue") + &copy("green"));
    assert_eq!(rs.resolve(&note).moved_to.as_deref(), Some("src/a.py#green > for[0]"));
}
