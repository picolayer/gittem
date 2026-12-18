//! Paths inside a repository, written the way git and the index write them: relative to the
//! root, with forward slashes on every platform.

use std::path::Path;

/// `p` relative to `root` (or `p` itself when it isn't under it).
pub fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// The folder a path is in; empty at the root.
pub fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

/// `rel` (which may use `.` and `..`) joined onto the folder `base`. Leaving the root stops at it.
pub fn normalize(base: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = if base.is_empty() { vec![] } else { base.split('/').collect() };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_relative_with_forward_slashes() {
        assert_eq!(rel(Path::new("/r"), Path::new("/r/src/a.rs")), "src/a.rs");
        assert_eq!(rel(Path::new("/r"), Path::new("/elsewhere/a.rs")), "/elsewhere/a.rs");
        assert_eq!(dir_of("src/lib/a.ts"), "src/lib");
        assert_eq!(dir_of("a.ts"), "");
        assert_eq!(normalize("src/lib", "../util/./b"), "src/util/b");
        assert_eq!(normalize("", "../../a"), "a");
    }
}
