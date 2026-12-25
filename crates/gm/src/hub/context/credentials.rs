//! After an edit that puts a credential in a file: where, what it is, and where it belongs. The
//! value isn't repeated.

use std::path::Path;

use super::{Item, count};
use crate::credentials::{check, of_edit};

pub(super) fn added(root: &Path, files: &[String], items: &mut Vec<Item>) {
    let Some(base) = super::removed::start(root).or_else(|| crate::gitstate::head(root)) else { return };
    let found = of_edit(root, &base, files);
    if found.is_empty() {
        return;
    }
    let say = |f: &crate::credentials::Found| format!("{}:{}: {}", f.path, f.line.unwrap_or(1), check::message(f));
    let shown: Vec<String> = found.iter().take(3).map(say).collect();
    let more = if found.len() > 3 { format!("; and {} more", found.len() - 3) } else { String::new() };
    // By place and kind: the same credential is told once, a second one is news.
    let key: Vec<String> = found.iter().map(|f| format!("{}:{}", f.path, f.what)).collect();
    items.push(Item {
        key: format!("credentials:{}", key.join(",")),
        kind: "credential",
        text: format!("{} in the change: {}{more}. {}", count(found.len(), "credential"), shown.join("; "), check::FIX),
        reason: "found in the lines this branch adds; `gm check` fails on it".into(),
    });
}
