//! `memory` in `resources.yaml`: how much of this machine's memory the hub may take.

use std::path::Path;

const MB: u64 = 1024 * 1024;
const GB: u64 = 1024 * MB;
/// Less than this, a hub can't do its work.
const LEAST: u64 = 256 * MB;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowance {
    /// As written: `auto`, `2 GB`, `10%`.
    pub setting: String,
    pub bytes: u64,
}

impl Allowance {
    /// An eighth of the machine's memory, 512 MB at least and 1 GB at most.
    pub fn auto(total: u64) -> Allowance {
        Allowance { setting: "auto".into(), bytes: (total / 8).clamp(512 * MB, GB) }
    }

    /// `auto`, a size (`2 GB`, `800MB`) or a part of the machine's memory (`10%`).
    pub fn parse(s: &str, total: u64) -> Result<Allowance, String> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("auto") {
            return Ok(Allowance::auto(total));
        }
        let wrong = || format!("memory: `{s}` isn't `auto`, a size like `2 GB`, or a part like `10%`");
        let split = s.find(|c: char| !c.is_ascii_digit() && c != '.').ok_or_else(wrong)?;
        let n: f64 = s[..split].parse().map_err(|_| wrong())?;
        let unit = match s[split..].trim().to_ascii_lowercase().as_str() {
            "%" if n <= 100.0 => total as f64 / 100.0,
            "mb" | "mib" | "m" => MB as f64,
            "gb" | "gib" | "g" => GB as f64,
            _ => return Err(wrong()),
        };
        let bytes = (n * unit) as u64;
        if bytes < LEAST {
            return Err(format!(
                "memory: `{s}` is {} MB here, and gittem needs {} MB at least",
                bytes / MB,
                LEAST / MB
            ));
        }
        if bytes > total {
            return Err(format!("memory: `{s}` is more than this machine has ({} MB)", total / MB));
        }
        Ok(Allowance { setting: s.into(), bytes })
    }
}

/// Writes the setting to the machine's resources file, and leaves the rest of it as it is.
pub fn set_memory(dir: &Path, setting: &str) -> Result<(), String> {
    let file = dir.join(super::FILE);
    let old = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", super::FILE)),
    };
    // A file with an error in it is the person's to fix first.
    super::load_config(dir)?;
    let line = format!("memory: {setting}");
    let mut found = false;
    let mut lines: Vec<&str> = old.lines().collect();
    for l in &mut lines {
        if l.starts_with("memory:") {
            *l = &line;
            found = true;
        }
    }
    if !found {
        lines.push(&line);
    }
    let new = lines.join("\n") + "\n";
    let cfg: super::Config = serde_yaml_ng::from_str(&new).map_err(|e| format!("{}: {e}", super::FILE))?;
    if cfg.memory.as_deref() != Some(setting) {
        return Err(format!("{}: can't add `{line}`: add it by hand", super::FILE));
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    crate::files::write_keeping_mode(&file, new.as_bytes()).map_err(|e| format!("{}: {e}", super::FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sizes_and_parts() {
        let of = |s: &str| Allowance::parse(s, 32 * GB).map(|a| a.bytes / MB);
        assert_eq!(of("auto"), Ok(1024));
        assert_eq!(of("2 GB"), Ok(2048));
        assert_eq!(of("1.5gb"), Ok(1536));
        assert_eq!(of("800MB"), Ok(800));
        assert_eq!(of("10%"), Ok(3276));
        for bad in ["", "2", "lots", "GB", "-1 GB", "1.2.3 GB", "2 TB", "120%", "100 MB", "0%", "64 GB"] {
            assert!(of(bad).is_err(), "{bad}");
        }
        assert_eq!(Allowance::auto(8 * GB).bytes, GB);
        assert_eq!(Allowance::auto(2 * GB).bytes, 512 * MB);
    }

    #[test]
    fn sets_it_and_leaves_the_rest_of_the_file() {
        let d = std::env::temp_dir().join(format!("gm-allow-{}", uuid::Uuid::new_v4().simple()));
        let read = || std::fs::read_to_string(d.join(crate::resources::FILE)).unwrap();
        set_memory(&d, "2 GB").unwrap();
        assert_eq!(read(), "memory: 2 GB\n");
        let mine = "# mine\nidle_minutes: 5 # short\nmemory: 2 GB\nresources:\n  docker:\n    manage: never\n";
        std::fs::write(d.join(crate::resources::FILE), mine).unwrap();
        set_memory(&d, "10%").unwrap();
        assert_eq!(read(), mine.replace("2 GB", "10%"));
        // One it can't read stays as it is.
        std::fs::write(d.join(crate::resources::FILE), "nonsense: 1\n").unwrap();
        assert!(set_memory(&d, "auto").is_err());
        assert_eq!(read(), "nonsense: 1\n");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
