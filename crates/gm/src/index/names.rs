//! Every identifier and symbol name of a repository, stored once: files, symbols and
//! occurrences hold a name's number instead of a copy of it.
//!
//! An index shares its table with the next one, which only adds the names it hasn't seen: a
//! number stays valid for every parse either of them holds.

/// Marks a free slot, and "no name" where a name is optional.
pub(super) const NONE: u32 = u32::MAX;

#[derive(Clone, Default)]
pub(super) struct Names {
    /// All names, one after another; name `i` ends at `ends[i]`.
    text: String,
    ends: Vec<u32>,
    /// Hash table of name numbers (open addressing, a power of two long, at most 3/4 full).
    slots: Vec<u32>,
}

fn hash(s: &str) -> usize {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    // The table takes the low bits, which depend on the last bytes alone without this.
    (h ^ (h >> 32)) as usize
}

impl Names {
    pub(super) fn len(&self) -> usize {
        self.ends.len()
    }

    pub(super) fn get(&self, id: u32) -> &str {
        let i = id as usize;
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.text[start..self.ends[i] as usize]
    }

    /// The slot holding `s`, or the free one where it belongs.
    fn slot(&self, s: &str) -> usize {
        let mask = self.slots.len() - 1;
        let mut i = hash(s) & mask;
        while self.slots[i] != NONE && self.get(self.slots[i]) != s {
            i = (i + 1) & mask;
        }
        i
    }

    pub(super) fn find(&self, s: &str) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        Some(self.slots[self.slot(s)]).filter(|&id| id != NONE)
    }

    /// The number of `s`, added when it's new.
    pub(super) fn add(&mut self, s: &str) -> u32 {
        if (self.ends.len() + 1) * 4 > self.slots.len() * 3 {
            self.grow();
        }
        let at = self.slot(s);
        if self.slots[at] == NONE {
            self.text.push_str(s);
            self.slots[at] = self.ends.len() as u32;
            self.ends.push(u32::try_from(self.text.len()).expect("over 4 GB of distinct names"));
        }
        self.slots[at]
    }

    fn grow(&mut self) {
        let size = (self.slots.len() * 2).max(1024);
        self.slots = vec![NONE; size];
        for id in 0..self.ends.len() as u32 {
            let at = self.slot(self.get(id));
            self.slots[at] = id;
        }
    }

    pub(super) fn shrink(&mut self) {
        self.text.shrink_to_fit();
        self.ends.shrink_to_fit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_keeps_its_number() {
        let mut n = Names::default();
        assert_eq!(n.find("cart"), None);
        let ids: Vec<u32> = (0..5000).map(|i| n.add(&format!("name{i}"))).collect();
        assert_eq!(n.add("name17"), ids[17]);
        assert_eq!(n.len(), 5000);
        assert!((0..5000).all(|i| n.find(&format!("name{i}")) == Some(ids[i]) && n.get(ids[i]) == format!("name{i}")));
        assert_eq!(n.find("name5000"), None);
        let empty = n.add("");
        assert_eq!((n.get(empty), n.find("")), ("", Some(empty)));
    }
}
