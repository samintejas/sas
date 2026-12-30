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

/// The settings of a clip's live knobs a note plays at (see
/// [`crate::LiveKnob`]); none for a note that always plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Live([u64; 4]);

impl Live {
    /// Most settings there can be.
    pub const SETTINGS: usize = 256;

    /// It plays at any setting.
    pub fn is_none(&self) -> bool {
        self.0 == [0; 4]
    }

    /// Does it play at setting `i`?
    pub fn has(&self, i: usize) -> bool {
        self.0.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
    }

    /// Plays at setting `i` too.
    pub fn add(&mut self, i: usize) {
        if let Some(w) = self.0.get_mut(i / 64) {
            *w |= 1 << (i % 64);
        }
    }

    /// At how many settings it plays.
    pub fn count(&self) -> usize {
        self.0.iter().map(|w| w.count_ones() as usize).sum()
    }
}
