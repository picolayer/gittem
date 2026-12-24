//! What the GUI shows from files outside the checkouts, where no file events come from: the logs
//! of who used secrets and extensions, trust, and the person's own settings. Commands write them
//! with or without a hub. Looking at a few files' times once a second costs less than watching
//! folders that aren't there yet, or that the hub writes to itself.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::json;

use super::state::SharedHub;

/// When a file was written and how long it is; None while it isn't there.
type Stamp = Option<(SystemTime, u64)>;

#[derive(Default)]
struct Files(HashMap<PathBuf, Stamp>);

impl Files {
    /// Whether the file changed since the last look at it. The first look says no.
    fn changed(&mut self, file: &Path) -> bool {
        let now = file.metadata().ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        self.0.insert(file.to_path_buf(), now).is_some_and(|before| before != now)
    }
}

/// Call about once a second, off the async threads.
#[derive(Default)]
pub struct Outside {
    files: Files,
    /// Project → where gm keeps its secrets' log, and its extensions' log and trust.
    folders: HashMap<String, (PathBuf, Option<PathBuf>)>,
}

impl Outside {
    pub fn look(&mut self, hub: &SharedHub) {
        let projects = hub.projects();
        self.folders.retain(|id, _| projects.iter().any(|p| p.id == *id));
        for p in projects {
            let (secrets, extensions) = self.folders.entry(p.id.clone()).or_insert_with(|| {
                (crate::secrets::dir(&p.path), crate::ext::Place::of(&p.path).ok().map(|place| place.dir))
            });
            if self.files.changed(&secrets.join("audit.jsonl")) {
                hub.emit("secrets", &json!({ "project": p.id }));
            }
            let mut moved = false;
            for file in ["audit.jsonl", "trust.json"] {
                moved |= extensions.as_ref().is_some_and(|d| self.files.changed(&d.join(file)));
            }
            if moved {
                super::api::extensions::changed(hub);
            }
        }
        if self.files.changed(&crate::config::user_file(&crate::sysdetect::gittem_dir())) {
            hub.emit("settings", &json!({ "project": null }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_appears_grows_or_goes_has_changed() {
        let d = std::env::temp_dir().join(format!("gm-outside-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("audit.jsonl");
        let mut files = Files::default();
        assert!(!files.changed(&f), "nothing to compare with yet");
        assert!(!files.changed(&f));
        std::fs::write(&f, "one\n").unwrap();
        assert!(files.changed(&f));
        assert!(!files.changed(&f));
        std::fs::write(&f, "one\ntwo\n").unwrap();
        assert!(files.changed(&f));
        std::fs::remove_dir_all(&d).unwrap();
        assert!(files.changed(&f) && !files.changed(&f));
    }
}
