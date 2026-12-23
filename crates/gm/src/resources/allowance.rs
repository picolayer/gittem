//! `memory` under `[hub]` in a person's `gittem.toml`: how much of this machine's memory the hub may take.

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

/// Writes the setting to the person's file, and leaves the rest of it as it is.
pub fn set_memory(dir: &Path, setting: &str) -> Result<(), String> {
    // A file with an error in it is the person's to fix first.
    super::load_config(dir)?;
    crate::config::edit_user(dir, |doc| {
        let hub = doc.entry("hub").or_insert_with(toml_edit::table);
        let mut new = toml_edit::Value::from(setting);
        if let Some(old) = hub.get("memory").and_then(|m| m.as_value()) {
            *new.decor_mut() = old.decor().clone();
        }
        hub["memory"] = toml_edit::Item::Value(new);
    })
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
        let read = || std::fs::read_to_string(d.join(crate::config::FILE)).unwrap();
        set_memory(&d, "2 GB").unwrap();
        assert_eq!(read(), "[hub]\nmemory = \"2 GB\"\n");
        let mine = "# mine\n[hub]\nmemory = \"2 GB\" # small\n\n[resources]\nidle_minutes = 5\n\n[resources.docker]\nmanage = \"never\"\n";
        std::fs::write(d.join(crate::config::FILE), mine).unwrap();
        set_memory(&d, "10%").unwrap();
        assert_eq!(read(), mine.replace("2 GB", "10%"));
        // One it can't read stays as it is.
        std::fs::write(d.join(crate::config::FILE), "[hub]\nnonsense = 1\n").unwrap();
        assert!(set_memory(&d, "auto").is_err());
        assert_eq!(read(), "[hub]\nnonsense = 1\n");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
