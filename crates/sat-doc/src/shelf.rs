//! A map of large things.

use std::{fmt, ops::Index, sync::Arc};

use im::{OrdMap, ordmap};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An [`OrdMap`] whose values are kept behind a pointer. The map's nodes hold
/// 64 entries by value and are copied whole on a change, so with large
/// values a change copies much, and needs a lot of stack to do it.
#[derive(Clone)]
pub struct Shelf<K, V>(OrdMap<K, Arc<V>>);

impl<K: Ord + Clone, V: Clone> Shelf<K, V> {
    /// An empty one.
    pub fn new() -> Self {
        Shelf(OrdMap::new())
    }

    /// How many are in it.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Is there nothing in it?
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The value at `k`.
    pub fn get(&self, k: &K) -> Option<&V> {
        self.0.get(k).map(|v| &**v)
    }

    /// The value at `k`, to change.
    pub fn get_mut(&mut self, k: &K) -> Option<&mut V> {
        self.0.get_mut(k).map(Arc::make_mut)
    }

    /// Is there a value at `k`?
    pub fn contains_key(&self, k: &K) -> bool {
        self.0.contains_key(k)
    }

    /// Puts `v` at `k`; what was there.
    pub fn insert(&mut self, k: K, v: V) -> Option<V> {
        self.0.insert(k, Arc::new(v)).map(Arc::unwrap_or_clone)
    }

    /// Takes out the value at `k`.
    pub fn remove(&mut self, k: &K) -> Option<V> {
        self.0.remove(k).map(Arc::unwrap_or_clone)
    }

    /// The keys, in order.
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &K> {
        self.0.keys()
    }

    /// The values, in the order of their keys.
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.values().map(|v| &**v)
    }

    /// Keys and values, in order.
    pub fn iter(&self) -> Iter<'_, K, V> {
        Iter(self.0.iter())
    }

    /// Changes every value `pick` says yes to.
    pub fn update_where(&mut self, mut pick: impl FnMut(&V) -> bool, mut change: impl FnMut(&mut V)) {
        let keys: Vec<K> = self.iter().filter(|(_, v)| pick(v)).map(|(k, _)| k.clone()).collect();
        for k in keys {
            change(self.get_mut(&k).expect("listed"));
        }
    }
}

impl<K: Ord, V: PartialEq> PartialEq for Shelf<K, V> {
    fn eq(&self, o: &Self) -> bool {
        self.0 == o.0
    }
}

impl<K: Ord + Clone, V: Clone> Default for Shelf<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Ord + Clone + fmt::Debug, V: fmt::Debug> fmt::Debug for Shelf<K, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl<K: Ord + Clone, V: Clone> Index<&K> for Shelf<K, V> {
    type Output = V;

    fn index(&self, k: &K) -> &V {
        &self.0[k]
    }
}

/// See [`Shelf::iter`].
pub struct Iter<'a, K, V>(ordmap::Iter<'a, K, Arc<V>>);

impl<'a, K: Ord, V> Iterator for Iter<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|(k, v)| (k, &**v))
    }
}

impl<'a, K: Ord + Clone, V: Clone> IntoIterator for &'a Shelf<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Iter<'a, K, V>;

    fn into_iter(self) -> Iter<'a, K, V> {
        self.iter()
    }
}

impl<K: Ord + Clone, V: Clone> FromIterator<(K, V)> for Shelf<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(i: I) -> Self {
        Shelf(i.into_iter().map(|(k, v)| (k, Arc::new(v))).collect())
    }
}

impl<K: Ord + Clone + Serialize, V: Clone + Serialize> Serialize for Shelf<K, V> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self)
    }
}

impl<'de, K: Ord + Clone + Deserialize<'de>, V: Clone + Deserialize<'de>> Deserialize<'de> for Shelf<K, V> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(OrdMap::<K, V>::deserialize(d)?.into_iter().collect())
    }
}
