//! Deterministic ordering for native and WebAssembly layouts.
//!
//! The web editor instantiates dozens of comparisons. Compiling a full
//! stable sort per comparator (including inside BTreeMap::from_iter) takes
//! a substantial part of the download budget. Share the sort of indices
//! across comparators and insert tree entries in input order on Wasm.
use std::cmp::Ordering;

pub(crate) trait StableSort<T> {
    fn stable_sort_by(&mut self, compare: impl FnMut(&T, &T) -> Ordering);

    fn stable_sort_by_key<K: Ord>(&mut self, mut key: impl FnMut(&T) -> K) {
        self.stable_sort_by(|a, b| key(a).cmp(&key(b)));
    }
}

impl<T> StableSort<T> for [T] {
    #[cfg(not(target_arch = "wasm32"))]
    fn stable_sort_by(&mut self, compare: impl FnMut(&T, &T) -> Ordering) {
        self.sort_by(compare);
    }

    #[cfg(target_arch = "wasm32")]
    fn stable_sort_by(&mut self, mut compare: impl FnMut(&T, &T) -> Ordering) {
        indirect_sort(self, &mut compare);
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn indirect_sort<T>(items: &mut [T], compare: &mut dyn FnMut(&T, &T) -> Ordering) {
    if items.len() < 2 {
        return;
    }

    #[inline(never)]
    fn order(indices: &mut [usize], compare: &mut dyn FnMut(usize, usize) -> Ordering) {
        for (i, slot) in indices.iter_mut().enumerate() {
            *slot = i;
        }
        // Break ties by input position to preserve declaration order.
        indices.sort_unstable_by(|&a, &b| compare(a, b).then(a.cmp(&b)));
    }

    let mut local = [0; 16];
    let mut heap;
    let from = if items.len() <= local.len() {
        &mut local[..items.len()]
    } else {
        heap = vec![0; items.len()];
        &mut heap[..]
    };
    order(from, &mut |a, b| compare(&items[a], &items[b]));
    // Walk each permutation cycle once. Mark a destination as fixed
    // immediately after its requested element has reached it.
    for start in 0..items.len() {
        let mut i = start;
        while from[i] != start {
            let j = from[i];
            from[i] = i;
            items.swap(i, j);
            i = j;
        }
        from[i] = i;
    }
}

pub(crate) trait CollectTree: Iterator + Sized {
    fn collect_tree<C>(self) -> C
    where
        C: FromIterator<Self::Item> + Default + Extend<Self::Item>,
    {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.collect()
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut tree = C::default();
            tree.extend(self);
            tree
        }
    }
}
impl<I: Iterator> CollectTree for I {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_order_matches_native_including_ties_and_cycles() {
        let mut state = 7_u32;
        for n in (0..=140).chain([512, 10_000]) {
            let mut values: Vec<_> = (0..n)
                .map(|index| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state % 31, index.to_string())
                })
                .collect();
            let mut expected = values.clone();
            expected.sort_by_key(|p| p.0);
            indirect_sort(&mut values, &mut |a, b| a.0.cmp(&b.0));
            assert_eq!(values, expected);
            indirect_sort(&mut values, &mut |_, _| Ordering::Equal);
            assert_eq!(values, expected);
            indirect_sort(&mut values, &mut |a, b| b.cmp(a));
            expected.sort_by(|a, b| b.cmp(a));
            assert_eq!(values, expected);
        }
    }
}
