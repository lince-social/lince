//! A compressed bitmap over 32-bit stable element ids (M2.R4, D04.3).
//!
//! The ids are split by their high 16 bits; each group holds its low halves as a sorted array
//! while it has at most 4,096 of them and as 1,024 words of bits above that, the layout of a
//! Roaring bitmap. A group is an array exactly when it has at most 4,096 ids, so two bitmaps of
//! the same set are equal field by field.

use crate::digest::{Content, ContentHasher};

/// The most ids a group keeps as an array.
const ARRAY_MAX: usize = 4096;

/// A set of 32-bit element ids.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Bitmap {
    /// High halves, ascending, one per group.
    keys: Vec<u16>,
    groups: Vec<Group>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum Group {
    /// Sorted low halves, at most [`ARRAY_MAX`].
    Array(Vec<u16>),
    /// One bit per low half, more than [`ARRAY_MAX`] set.
    Bits(Box<[u64; 1024]>),
}

impl Group {
    fn len(&self) -> usize {
        match self {
            Group::Array(values) => values.len(),
            Group::Bits(words) => words.iter().map(|w| w.count_ones() as usize).sum(),
        }
    }

    fn contains(&self, low: u16) -> bool {
        match self {
            Group::Array(values) => values.binary_search(&low).is_ok(),
            Group::Bits(words) => (words[usize::from(low >> 6)] >> (low & 63)) & 1 == 1,
        }
    }

    fn insert(&mut self, low: u16) -> bool {
        match self {
            Group::Array(values) => match values.binary_search(&low) {
                Ok(_) => false,
                Err(at) => {
                    values.insert(at, low);
                    if values.len() > ARRAY_MAX {
                        let mut words = Box::new([0u64; 1024]);
                        for v in values.iter() {
                            words[usize::from(v >> 6)] |= 1 << (v & 63);
                        }
                        *self = Group::Bits(words);
                    }
                    true
                }
            },
            Group::Bits(words) => {
                let word = &mut words[usize::from(low >> 6)];
                let bit = 1u64 << (low & 63);
                let fresh = *word & bit == 0;
                *word |= bit;
                fresh
            }
        }
    }

    fn remove(&mut self, low: u16) -> bool {
        match self {
            Group::Array(values) => match values.binary_search(&low) {
                Ok(at) => {
                    values.remove(at);
                    true
                }
                Err(_) => false,
            },
            Group::Bits(words) => {
                let word = &mut words[usize::from(low >> 6)];
                let bit = 1u64 << (low & 63);
                if *word & bit == 0 {
                    return false;
                }
                *word &= !bit;
                if self.len() <= ARRAY_MAX {
                    let values = self.iter().collect();
                    *self = Group::Array(values);
                }
                true
            }
        }
    }

    fn iter(&self) -> Box<dyn Iterator<Item = u16> + '_> {
        match self {
            Group::Array(values) => Box::new(values.iter().copied()),
            Group::Bits(words) => Box::new((0u32..1024).flat_map(move |w| {
                let word = words[w as usize];
                (0u32..64)
                    .filter(move |b| (word >> b) & 1 == 1)
                    .map(move |b| (w * 64 + b) as u16)
            })),
        }
    }
}

impl Bitmap {
    pub fn new() -> Bitmap {
        Bitmap::default()
    }

    fn split(id: u32) -> (u16, u16) {
        ((id >> 16) as u16, id as u16)
    }

    pub fn contains(&self, id: u32) -> bool {
        let (high, low) = Bitmap::split(id);
        match self.keys.binary_search(&high) {
            Ok(at) => self.groups[at].contains(low),
            Err(_) => false,
        }
    }

    /// Adds `id`; `false` when it was there already.
    pub fn insert(&mut self, id: u32) -> bool {
        let (high, low) = Bitmap::split(id);
        match self.keys.binary_search(&high) {
            Ok(at) => self.groups[at].insert(low),
            Err(at) => {
                self.keys.insert(at, high);
                self.groups.insert(at, Group::Array(vec![low]));
                true
            }
        }
    }

    /// Takes `id` out; `false` when it was not there.
    pub fn remove(&mut self, id: u32) -> bool {
        let (high, low) = Bitmap::split(id);
        let Ok(at) = self.keys.binary_search(&high) else {
            return false;
        };
        let removed = self.groups[at].remove(low);
        if self.groups[at].len() == 0 {
            self.keys.remove(at);
            self.groups.remove(at);
        }
        removed
    }

    pub fn len(&self) -> usize {
        self.groups.iter().map(Group::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The ids in ascending order.
    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.keys
            .iter()
            .zip(&self.groups)
            .flat_map(|(&key, group)| {
                let high = u32::from(key) << 16;
                group.iter().map(move |low| high | u32::from(low))
            })
    }

    /// Adds every id of `other`.
    pub fn union_with(&mut self, other: &Bitmap) {
        for id in other.iter() {
            self.insert(id);
        }
    }
}

impl FromIterator<u32> for Bitmap {
    fn from_iter<I: IntoIterator<Item = u32>>(ids: I) -> Bitmap {
        let mut bitmap = Bitmap::new();
        bitmap.extend(ids);
        bitmap
    }
}

impl Extend<u32> for Bitmap {
    fn extend<I: IntoIterator<Item = u32>>(&mut self, ids: I) {
        for id in ids {
            self.insert(id);
        }
    }
}

impl Content for Bitmap {
    /// The ids in order, whatever the layout of their groups.
    fn feed(&self, hasher: &mut ContentHasher) {
        hasher.u64(self.len() as u64);
        for id in self.iter() {
            hasher.u32(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dense_group_turns_into_bits_and_back() {
        let mut bitmap: Bitmap = (0..5_000).collect();
        assert_eq!(bitmap.len(), 5_000);
        assert!(matches!(bitmap.groups[0], Group::Bits(_)));
        for id in 0..1_000 {
            assert!(bitmap.remove(id));
        }
        assert!(matches!(bitmap.groups[0], Group::Array(_)));
        assert_eq!(bitmap, (1_000..5_000).collect::<Bitmap>());
        assert_eq!(bitmap.iter().next(), Some(1_000));
    }

    #[test]
    fn ids_across_groups_iterate_in_order() {
        let ids = [7u32, 70_000, 3, 1 << 31, 65_536];
        let bitmap: Bitmap = ids.into_iter().collect();
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        assert_eq!(bitmap.iter().collect::<Vec<_>>(), sorted);
        assert!(bitmap.contains(70_000));
        assert!(!bitmap.contains(70_001));
    }

    #[test]
    fn equal_sets_have_one_digest() {
        let mut a: Bitmap = (0..10).collect();
        a.insert(100_000);
        let b: Bitmap = [100_000u32, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0]
            .into_iter()
            .collect();
        assert_eq!(a.digest(), b.digest());
        assert_eq!(a, b);
    }
}
