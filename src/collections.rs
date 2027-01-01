//! Deterministic ordering for native and WebAssembly layouts.
//!
//! Browser builds use sorted vectors to avoid generating the tree
//! maintenance code for every combination of key and value. Iteration
//! order and duplicate handling must match the native engine. Share the
//! sort of indices across comparators for the same reason.
use std::cmp::Ordering;

// Limit the storage change to the browser packages. Native Rust and
// standalone Wasm consumers keep their usual standard library types.
#[cfg(not(all(target_arch = "wasm32", feature = "wasm")))]
pub use std::collections::{BTreeMap as OrderedMap, BTreeSet as OrderedSet};
#[cfg(all(target_arch = "wasm32", feature = "wasm"))]
pub use vecset::{VecMap as OrderedMap, VecSet as OrderedSet};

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

    // Only the comparison and the actual swap depend on T. Keep the
    // scratch space and the permutation loop shared across element types.
    struct Slice<'a, T> {
        items: &'a mut [T],
        compare: &'a mut dyn FnMut(&T, &T) -> Ordering,
    }
    impl<T> Slots for Slice<'_, T> {
        fn compare(&mut self, a: usize, b: usize) -> Ordering {
            (self.compare)(&self.items[a], &self.items[b])
        }
        fn swap(&mut self, a: usize, b: usize) {
            self.items.swap(a, b);
        }
    }
    order(items.len(), &mut Slice { items, compare });
}

#[cfg(any(target_arch = "wasm32", test))]
trait Slots {
    fn compare(&mut self, a: usize, b: usize) -> Ordering;
    fn swap(&mut self, a: usize, b: usize);
}

#[cfg(any(target_arch = "wasm32", test))]
#[inline(never)]
fn order(len: usize, slots: &mut dyn Slots) {
    // Most port and caption lists fit here. Insertion sort avoids
    // allocating a permutation or moving elements that are already tied.
    if len <= 16 {
        for i in 1..len {
            let mut j = i;
            while j > 0 && slots.compare(j - 1, j).is_gt() {
                slots.swap(j - 1, j);
                j -= 1;
            }
        }
        return;
    }
    // Share one bottom-up merge sort across the entire browser bundle.
    // Buffer only the left run. Until it is exhausted the output cursor
    // stays strictly behind the next unread element of the right run.
    let mut buffer = vec![0; 2 * len];
    let (from, left) = buffer.split_at_mut(len);
    for (i, slot) in from.iter_mut().enumerate() {
        *slot = i;
    }
    let mut width = 1;
    while width < len {
        for run in from.chunks_mut(2 * width) {
            if run.len() <= width || !slots.compare(run[width - 1], run[width]).is_gt() {
                continue;
            }
            left[..width].copy_from_slice(&run[..width]);
            let (mut a, mut b) = (0, width);
            for i in 0..run.len() {
                if a == width {
                    break;
                }
                if b == run.len() || !slots.compare(left[a], run[b]).is_gt() {
                    run[i] = left[a];
                    a += 1;
                } else {
                    run[i] = run[b];
                    b += 1;
                }
            }
        }
        width *= 2;
    }
    // Walk each permutation cycle once. Mark a destination as fixed
    // immediately after its requested element has reached it.
    for start in 0..len {
        let mut i = start;
        while from[i] != start {
            let j = from[i];
            from[i] = i;
            slots.swap(i, j);
            i = j;
        }
        from[i] = i;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_order_matches_native_including_ties_and_cycles() {
        let mut state = 7_u32;
        for n in (0..=140).chain([255, 256, 257, 512, 1025, 10_000]) {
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
