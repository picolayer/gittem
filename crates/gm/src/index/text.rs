//! The files' text, compressed. Source is over half of what an index holds, and a question reads
//! few files of it. LZ4 reads back at gigabytes a second, so even a scan of every file is slowed
//! by little.

use std::sync::Arc;

pub(super) enum Text {
    Plain(Arc<str>),
    /// LZ4, and the text's length.
    Packed(Box<[u8]>, u32),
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

impl Text {
    pub(super) fn new(s: Arc<str>) -> Text {
        if s.len() < MIN {
            return Text::Plain(s);
        }
        let packed = lz4_flex::block::compress(s.as_bytes());
        match u32::try_from(s.len()) {
            Ok(len) if packed.len() < s.len() / 4 * 3 => Text::Packed(packed.into(), len),
            _ => Text::Plain(s),
        }
    }

    pub(super) fn get(&self) -> Source {
        match self {
            Text::Plain(s) => Source::Shared(s.clone()),
            Text::Packed(b, len) => {
                let bytes = lz4_flex::block::decompress(b, *len as usize).expect("compressed above");
                Source::Read(String::from_utf8(bytes).expect("a text before it was compressed"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_reads_back_as_it_was() {
        let long = "def café(price):\n    return price * 2  # ×2\n".repeat(300);
        let noise: String =
            (0..4000u32).filter_map(|i| char::from_u32(i.wrapping_mul(2_654_435_761) % 0xD800)).collect();
        for s in ["", "x = 1\n", &long, &noise] {
            assert_eq!(&*Text::new(s.into()).get(), s);
        }
        assert!(matches!(Text::new(long.as_str().into()), Text::Packed(b, _) if b.len() < long.len() / 10));
    }
}
