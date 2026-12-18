//! Carry git's index over to a copy-on-write copy of a worktree.
//!
//! A copy keeps every file's size and modification time but gets new inode numbers and change
//! times. The index records both, so git would rehash every file on the first `git status` (about
//! 7 s on a 35k-file monorepo). For each entry whose size and modification time still match, this
//! writes the copy's inode, device, owner and change time into the entry, so the first status takes
//! as long as any other.
//!
//! Handles index versions 2, 3 and 4, SHA-1 and SHA-256 repositories. Drops the untracked cache and
//! fsmonitor extensions, which describe the original worktree. A split index is refused (the caller
//! then lets git refresh the index itself).

use std::os::unix::fs::MetadataExt;
use std::path::Path;

use anyhow::{Result, bail};

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn put(b: &mut [u8], i: usize, v: u32) {
    b[i..i + 4].copy_from_slice(&v.to_be_bytes());
}

/// v4 path prefix length: git's offset varint.
fn varint(b: &[u8], i: &mut usize) -> Option<usize> {
    let mut c = *b.get(*i)?;
    *i += 1;
    let mut v = (c & 0x7f) as usize;
    while c & 0x80 != 0 {
        c = *b.get(*i)?;
        *i += 1;
        v = ((v + 1) << 7) | (c & 0x7f) as usize;
    }
    Some(v)
}

pub struct Patched {
    pub entries: usize,
    pub updated: usize,
}

/// Rewrite `index` (bytes of the original's index) for the worktree at `root`.
pub fn patch(index: &[u8], root: &Path, sha256: bool) -> Result<(Vec<u8>, Patched)> {
    let hl = if sha256 { 32 } else { 20 };
    if index.len() < 12 + hl || &index[..4] != b"DIRC" {
        bail!("not a git index");
    }
    let version = u32_at(index, 4);
    if !(2..=4).contains(&version) {
        bail!("index version {version}");
    }
    let count = u32_at(index, 8) as usize;
    let body_end = index.len() - hl;
    let mut out = index[..body_end].to_vec();
    let mut i = 12;
    let mut prev: Vec<u8> = Vec::new();
    let mut updated = 0;
    // (offset, path) of each entry to check against the disk.
    let mut entries: Vec<(usize, Vec<u8>)> = Vec::with_capacity(count);
    for _ in 0..count {
        let start = i;
        let flags_at = start + 40 + hl;
        if flags_at + 2 > body_end {
            bail!("index ends early");
        }
        let flags = u16::from_be_bytes([out[flags_at], out[flags_at + 1]]);
        let mut p = flags_at + 2;
        if flags & 0x4000 != 0 {
            p += 2;
        }
        let path: Vec<u8> = if version == 4 {
            let strip = varint(&out, &mut p).ok_or_else(|| anyhow::anyhow!("bad v4 path"))?;
            let end = out[p..body_end].iter().position(|&c| c == 0).ok_or_else(|| anyhow::anyhow!("bad path"))? + p;
            let keep = prev.len().saturating_sub(strip);
            let mut path = prev[..keep].to_vec();
            path.extend_from_slice(&out[p..end]);
            i = end + 1;
            path
        } else {
            let end = out[p..body_end].iter().position(|&c| c == 0).ok_or_else(|| anyhow::anyhow!("bad path"))? + p;
            let path = out[p..end].to_vec();
            // Entries are NUL-padded to a multiple of 8 bytes.
            let len = end - start;
            i = start + (len + 8) / 8 * 8;
            path
        };
        let mode = u32_at(&out, start + 24);
        if mode & 0o170000 != 0o160000 {
            entries.push((start, path.clone()));
        }
        prev = path;
    }
    // One lstat per file: on a few threads, since a big repository has tens of thousands.
    let stats: Vec<Option<std::fs::Metadata>> = {
        use std::os::unix::ffi::OsStrExt;
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
        let chunk = entries.len().div_ceil(threads).max(1);
        std::thread::scope(|sc| {
            let hs: Vec<_> = entries
                .chunks(chunk)
                .map(|c| {
                    sc.spawn(move || {
                        c.iter()
                            .map(|(_, p)| std::fs::symlink_metadata(root.join(std::ffi::OsStr::from_bytes(p))).ok())
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        })
    };
    for ((start, _), md) in entries.iter().zip(stats) {
        let (start, Some(md)) = (*start, md) else { continue };
        let same = md.size() as u32 == u32_at(&out, start + 36)
            && md.mtime() as u32 == u32_at(&out, start + 8)
            && md.mtime_nsec() as u32 == u32_at(&out, start + 12);
        if same {
            put(&mut out, start, md.ctime() as u32);
            put(&mut out, start + 4, md.ctime_nsec() as u32);
            put(&mut out, start + 16, md.dev() as u32);
            put(&mut out, start + 20, md.ino() as u32);
            put(&mut out, start + 28, md.uid());
            put(&mut out, start + 32, md.gid());
            updated += 1;
        }
    }
    // Extensions: keep what describes content (TREE, REUC, …), drop what describes the original
    // worktree's directories and watcher.
    let mut kept = out[..i].to_vec();
    let mut e = i;
    while e + 8 <= body_end {
        let sig = &out[e..e + 4];
        let len = u32_at(&out, e + 4) as usize;
        let next = e + 8 + len;
        if next > body_end {
            bail!("index extension runs past the end");
        }
        if sig == b"link" {
            bail!("split index");
        }
        if sig != b"UNTR" && sig != b"FSMN" {
            kept.extend_from_slice(&out[e..next]);
        }
        e = next;
    }
    let sum: Vec<u8> = if sha256 {
        use sha2::Digest;
        sha2::Sha256::digest(&kept).to_vec()
    } else {
        use sha1::Digest;
        sha1::Sha1::digest(&kept).to_vec()
    };
    kept.extend_from_slice(&sum);
    Ok((kept, Patched { entries: count, updated }))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::{Command, Stdio};

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new(crate::sysdetect::git())
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
            .args(args)
            .stderr(Stdio::null())
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}");
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    #[test]
    fn patched_index_matches_a_copy() {
        for version in ["2", "4"] {
            let base = std::env::temp_dir().join(format!("gm-gitindex-{}-{version}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let a = base.join("a");
            std::fs::create_dir_all(a.join("src/deep")).unwrap();
            git(&a, &["init", "-q"]);
            git(&a, &["config", "index.version", version]);
            // No detached `git maintenance` after the commit, writing into .git while it's copied.
            git(&a, &["config", "maintenance.auto", "false"]);
            for n in 0..50 {
                std::fs::write(a.join(format!("src/deep/file-{n}.txt")), format!("{n}")).unwrap();
            }
            std::fs::write(a.join("README"), "x").unwrap();
            git(&a, &["add", "."]);
            git(&a, &["commit", "-qm", "c"]);
            // Copy keeping times (cp -p), as a copy-on-write clone does.
            let b = base.join("b");
            let cp = Command::new("cp").arg("-Rp").arg(&a).arg(&b).output().unwrap();
            assert!(cp.status.success(), "cp -Rp: {}", String::from_utf8_lossy(&cp.stderr));
            let idx = std::fs::read(b.join(".git/index")).unwrap();
            let (out, p) = super::patch(&idx, &b, false).unwrap();
            assert_eq!(p.entries, 51);
            assert_eq!(p.updated, 51);
            std::fs::write(b.join(".git/index"), &out).unwrap();
            // git accepts it, and nothing looks changed.
            assert_eq!(git(&b, &["status", "--porcelain"]), "");
            git(&b, &["fsck", "--no-progress", "--cache"]);
            let _ = std::fs::remove_dir_all(&base);
        }
    }
}
