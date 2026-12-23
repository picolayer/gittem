//! The files' text. Source is over half of what an index holds, and a question reads few files of
//! it, so it is kept compressed: LZ4 reads back at gigabytes a second, and keeping it as it is made
//! no question faster. When gittem may take little on this machine (`hub/memory.rs`), the
//! compressed text is in a file. The text read back is the same.

use std::fs::File;
use std::io::Write;
use std::sync::{Arc, RwLock};

/// Where the compressed texts are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Keep {
    Disk,
    Memory,
}

/// Bytes a set of texts takes in memory.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sizes {
    pub now: usize,
    /// With all of it in memory.
    pub all: usize,
}

enum Held {
    /// Not worth compressing: always in memory.
    Plain(Arc<str>),
    /// LZ4.
    Packed(Box<[u8]>),
    /// LZ4, in a file nobody else can open: where it starts.
    Stored(Arc<File>, u64),
}

pub(super) struct Text {
    held: RwLock<Held>,
    /// Bytes as text and compressed; 0 compressed: it is `Plain`.
    len: u32,
    packed: u32,
}

/// A text read back: shared, or decompressed for this reader.
pub enum Source {
    Shared(Arc<str>),
    Read(String),
}

impl std::ops::Deref for Source {
    type Target = str;
    fn deref(&self) -> &str {
        match self {
            Source::Shared(s) => s,
            Source::Read(s) => s,
        }
    }
}

impl Default for Source {
    fn default() -> Source {
        Source::Read(String::new())
    }
}

/// Shorter texts aren't worth compressing.
const MIN: usize = 512;

fn unpack(b: &[u8], len: u32) -> String {
    let bytes = lz4_flex::block::decompress(b, len as usize).expect("compressed by `Text::new`");
    String::from_utf8(bytes).expect("a text before it was compressed")
}

impl Text {
    pub(super) fn new(s: Arc<str>) -> Text {
        // Files over 8 MB aren't indexed.
        let len = u32::try_from(s.len()).expect("a file over 4 GB");
        if s.len() >= MIN {
            let b = lz4_flex::block::compress(s.as_bytes());
            if b.len() < s.len() / 4 * 3 {
                return Text { packed: b.len() as u32, len, held: RwLock::new(Held::Packed(b.into())) };
            }
        }
        Text { held: RwLock::new(Held::Plain(s)), len, packed: 0 }
    }

    pub(super) fn get(&self) -> Source {
        match &*self.held.read().unwrap() {
            Held::Plain(s) => Source::Shared(s.clone()),
            Held::Packed(b) => Source::Read(unpack(b, self.len)),
            Held::Stored(f, at) => Source::Read(unpack(&self.stored(f, *at), self.len)),
        }
    }

    fn stored(&self, f: &File, at: u64) -> Box<[u8]> {
        let mut b = vec![0; self.packed as usize];
        // An empty text instead would be a wrong answer.
        crate::files::read_at(f, &mut b, at).expect("reading the texts gittem moved to disk");
        b.into()
    }

    fn keep(&self) -> Keep {
        match &*self.held.read().unwrap() {
            Held::Plain(_) | Held::Packed(_) => Keep::Memory,
            Held::Stored(..) => Keep::Disk,
        }
    }

    pub(super) fn sizes(&self) -> Sizes {
        let all = if self.packed == 0 { self.len } else { self.packed } as usize;
        Sizes { now: if self.keep() == Keep::Disk { 0 } else { all }, all }
    }

    fn hold(&self, h: Held) {
        *self.held.write().unwrap() = h;
    }

    /// The compressed bytes, wherever they are; none of a text that isn't compressed.
    fn packed(&self) -> Box<[u8]> {
        match &*self.held.read().unwrap() {
            Held::Plain(_) => Box::default(),
            Held::Packed(b) => b.clone(),
            Held::Stored(f, at) => self.stored(f, *at),
        }
    }
}

/// Texts not kept as asked are only moved to disk once there is this much of them: each move
/// makes a file, and an edit changes a few texts at a time.
const WORTH_A_FILE: usize = 4 * 1024 * 1024;

/// Keeps `texts` there from now on. Readers wait for the text being moved at most. An error
/// (a full disk) leaves the rest as they were.
pub(super) fn keep_all<'a>(texts: impl Iterator<Item = &'a Text>, how: Keep) -> std::io::Result<()> {
    let texts: Vec<&Text> = texts.filter(|t| t.packed > 0 && t.keep() != how).collect();
    match how {
        Keep::Memory => {
            for t in texts {
                let b = t.packed();
                t.hold(Held::Packed(b));
            }
        }
        Keep::Disk => {
            if texts.iter().map(|t| t.packed as usize).sum::<usize>() < WORTH_A_FILE {
                return Ok(());
            }
            let file = Arc::new(crate::files::unnamed(&crate::sysdetect::gittem_dir().join("cache").join("text"))?);
            let mut out = std::io::BufWriter::with_capacity(1 << 20, &*file);
            let mut at = 0u64;
            let mut places = Vec::with_capacity(texts.len());
            for t in &texts {
                out.write_all(&t.packed())?;
                places.push(at);
                at += u64::from(t.packed);
            }
            out.flush()?;
            drop(out);
            for (t, at) in texts.iter().zip(places) {
                t.hold(Held::Stored(file.clone(), at));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_reads_back_as_it_was_however_it_is_kept() {
        let long = "def café(price):\n    return price * 2  # ×2\n".repeat(300);
        let noise: String =
            (0..4000u32).filter_map(|i| char::from_u32(i.wrapping_mul(2_654_435_761) % 0xD800)).collect();
        // Enough of it for a file.
        let mut all: Vec<String> = vec![String::new(), "x = 1\n".into(), long.clone(), noise];
        all.extend((0..60).map(|n| (0..40_000).map(|i| format!("v{} = {}\n", i * n, i ^ n)).collect()));
        let texts: Vec<Text> = all.iter().map(|s| Text::new(s.as_str().into())).collect();
        assert!(texts[2].packed > 0 && (texts[2].packed as usize) < long.len() / 10);
        let sum = || texts.iter().map(Text::sizes).map(|s| s.now).sum::<usize>();
        let in_memory = sum();
        use Keep::*;
        for how in [Memory, Disk, Memory, Disk, Disk, Memory] {
            keep_all(texts.iter(), how).unwrap();
            for (t, s) in texts.iter().zip(&all) {
                assert_eq!(&*t.get(), s.as_str(), "{how:?}");
                assert!(t.packed == 0 || t.keep() == how);
            }
            match how {
                Memory => assert_eq!(sum(), in_memory),
                Disk => assert!(sum() < 20_000, "{}", sum()),
            }
        }
        // A few texts aren't worth a file of their own.
        keep_all(texts[2..3].iter(), Disk).unwrap();
        assert_eq!(texts[2].keep(), Memory);
    }
}
