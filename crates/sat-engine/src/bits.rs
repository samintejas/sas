//! A set of small numbers, one bit each, with as much room as it is given.

/// The set.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Bits(Box<[u64]>);

impl Bits {
    /// An empty set with room for `0..n`.
    pub(crate) fn new(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)].into())
    }

    /// Is `i` in it? (Never, past its room.)
    #[inline]
    pub(crate) fn has(&self, i: usize) -> bool {
        self.0.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
    }

    #[inline]
    pub(crate) fn add(&mut self, i: usize) {
        if let Some(w) = self.0.get_mut(i / 64) {
            *w |= 1 << (i % 64);
        }
    }

    #[inline]
    pub(crate) fn drop(&mut self, i: usize) {
        if let Some(w) = self.0.get_mut(i / 64) {
            *w &= !(1 << (i % 64));
        }
    }

    /// Makes it hold what `other`, with the same room, does.
    #[inline]
    pub(crate) fn set_to(&mut self, other: &Bits) {
        self.0.copy_from_slice(&other.0);
    }
}
