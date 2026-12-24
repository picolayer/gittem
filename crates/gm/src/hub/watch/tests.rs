//! The watcher against a real repository: everything that happens outside the hub shows up in it,
//! long before the lists are read again anyway.

use super::*;
use crate::hub::state::Hub;

struct World {
    dir: PathBuf,
    hub: SharedHub,
}

impl World {
    fn new() -> World {
        let dir = std::env::temp_dir().join(format!("gm-watch-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("shop")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let shop = dir.join("shop");
        git(&shop, &["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(shop.join("src")).unwrap();
        std::fs::create_dir_all(shop.join(".gittem")).unwrap();
        // The tools of whoever runs the tests aren't what is tested.
        std::fs::write(shop.join(".gittem/project.yaml"), "diagnostics: off\n").unwrap();
        std::fs::write(shop.join(".gitignore"), "*.log\nout/\n").unwrap();
        for f in ["cart.py", "till.py"] {
            std::fs::write(shop.join("src").join(f), "a = 1\n").unwrap();
        }
        git(&shop, &["add", "-A"]);
        git(&shop, &["commit", "-qm", "init"]);
        git(&shop, &["worktree", "add", "-q", "-b", "feat", "../feat"]);
        let hub = Hub::new("t".into(), "tok".into(), None);
        hub.add_project(shop.to_str().unwrap(), Some("shop".into()), true).unwrap();
        spawn(hub.clone());
        World { dir, hub }
    }

    fn feat(&self) -> Option<Worktree> {
        let p = self.dir.join("feat").to_string_lossy().to_string();
        self.hub.worktrees("shop").into_iter().find(|w| w.path == p)
    }

    /// Wait until the hub knows that `feat` is as `want` says.
    fn shows(&self, what: &str, want: impl Fn(&Worktree) -> bool) {
        let t = Instant::now();
        loop {
            let w = self.feat();
            if w.as_ref().is_some_and(&want) {
                return;
            }
            assert!(t.elapsed() < Duration::from_secs(25), "{what} doesn't show up: {w:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.hub.projects.write().unwrap().clear();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let id = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
    let o = std::process::Command::new("git").arg("-C").arg(dir).args(id).args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn lists(w: &Worktree, status: &str, path: &str) -> bool {
    w.files.iter().any(|f| f.status == status && f.path == path)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_happens_outside_the_hub_shows_up_in_it() {
    let w = World::new();
    let feat = w.dir.join("feat");
    w.shows("the worktree", |f| f.branch.as_deref() == Some("feat") && f.changed == 0);

    std::fs::write(feat.join("src/cart.py"), "a = 2\n").unwrap();
    w.shows("an edit", |f| lists(f, "modified", "src/cart.py"));
    std::fs::write(feat.join("src/new.py"), "b = 1\n").unwrap();
    w.shows("a new file", |f| lists(f, "untracked", "src/new.py"));
    std::fs::remove_file(feat.join("src/till.py")).unwrap();
    w.shows("a deletion", |f| lists(f, "deleted", "src/till.py"));

    // A tracked file in a folder most projects ignore.
    std::fs::create_dir_all(feat.join("build")).unwrap();
    std::fs::write(feat.join("build/pack.py"), "c = 1\n").unwrap();
    git(&feat, &["add", "-A"]);
    w.shows("staging", |f| f.staged == 4 && lists(f, "added", "build/pack.py"));
    git(&feat, &["commit", "-qm", "second"]);
    w.shows("a commit", |f| f.changed == 0 && f.ahead == 1 && f.head_subject == "second" && f.committed.len() == 4);
    std::fs::write(feat.join("build/pack.py"), "c = 2\n").unwrap();
    w.shows("an edit in build/", |f| lists(f, "modified", "build/pack.py"));
    git(&feat, &["checkout", "-q", "build/pack.py"]);
    w.shows("an edit taken back", |f| f.changed == 0);

    std::fs::write(feat.join("src/notes.log"), "x\n").unwrap();
    std::fs::write(feat.join("src/notes.txt"), "x\n").unwrap();
    w.shows("a new file beside an ignored one", |f| f.untracked == 1 && lists(f, "untracked", "src/notes.txt"));
    std::fs::write(feat.join(".gitignore"), "*.txt\n").unwrap();
    w.shows("other ignore rules", |f| lists(f, "untracked", "src/notes.log") && f.untracked == 1);
    git(&feat, &["checkout", "-q", ".gitignore"]);
    w.shows("the old ignore rules", |f| lists(f, "untracked", "src/notes.txt") && f.changed == 1);
    std::fs::remove_file(feat.join("src/notes.txt")).unwrap();

    git(&w.dir.join("shop"), &["commit", "-q", "--allow-empty", "-m", "base moved"]);
    w.shows("a base that moved", |f| f.behind == 1 && f.ahead == 1);
    git(&feat, &["rebase", "-q", "main"]);
    w.shows("a rebase", |f| f.behind == 0 && f.ahead == 1 && f.changed == 0);
    git(&feat, &["switch", "-qc", "other"]);
    w.shows("a branch switch", |f| f.branch.as_deref() == Some("other") && f.ahead == 1);
    git(&feat, &["reset", "-q", "--hard", "main"]);
    w.shows("a reset", |f| f.ahead == 0 && f.head_subject == "base moved");
    git(&feat, &["branch", "-m", "renamed"]);
    w.shows("a branch renamed", |f| f.branch.as_deref() == Some("renamed"));

    // The answers behind it are kept, and right.
    assert_eq!(&*gitstate::status(&feat).unwrap(), "");
    std::fs::write(feat.join("src/cart.py"), "a = 3\n").unwrap();
    assert_eq!(&*gitstate::status(&feat).unwrap(), " M src/cart.py\0", "whoever asks right after a write");

    // Here and not in a test of its own: a process has the marks of one watcher (`gitstate`).
    settings_are_announced(&w, &feat);

    git(&w.dir.join("shop"), &["worktree", "remove", "--force", "../feat"]);
    let t = Instant::now();
    while w.feat().is_some() {
        assert!(t.elapsed() < Duration::from_secs(25), "a removed worktree stays");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Services, extensions and the rest are read from the checkout when a page asks: it has to hear
/// that they changed. "Trusted" stayed on the page about code nobody had looked at.
fn settings_are_announced(w: &World, feat: &Path) {
    let mut events = w.hub.events.subscribe();
    let mut heard = |what: &str| {
        let t = Instant::now();
        loop {
            match events.try_recv() {
                Ok(e) if e.name == "settings" => return assert_eq!(e.data["project"], "shop"),
                Ok(_) => {}
                Err(_) => {
                    assert!(t.elapsed() < Duration::from_secs(25), "{what} isn't announced");
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    };
    let folder = w.dir.join("shop/.gittem/extensions/bookshop.stock");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("main.py"), "a = 1\n").unwrap();
    heard("an extension");
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(folder.join("main.py"), "a = 2\n").unwrap();
    heard("an edit to an extension");
    std::thread::sleep(Duration::from_millis(500));
    std::fs::write(feat.join("gittem.toml"), "[services.api]\nrun = \"serve\"\n").unwrap();
    heard("a worktree's settings");
}
