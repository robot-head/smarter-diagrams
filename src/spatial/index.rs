//! Read-only bounding volume hierarchy for the rectangle queries used in
//! placement, routing and validation. The final tests decide what counts
//! as a collision. A point or a segment touching a boundary is a hit here.
use crate::layout::Rect;

#[derive(Clone)]
pub(crate) struct Indexed {
    pub id: usize,
    pub bounds: Rect,
}

// Keep corners directly. Reconstructing a center and half-size at each
// level can round a boundary inwards and hide a contact at a leaf.
#[derive(Clone, Copy)]
struct Envelope {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
}

impl Envelope {
    fn new(r: Rect) -> Self {
        Self {
            left: r.left(),
            right: r.right(),
            top: r.top(),
            bottom: r.bottom(),
        }
    }

    fn touches(&self, other: &Self) -> bool {
        self.left <= other.right
            && self.right >= other.left
            && self.top <= other.bottom
            && self.bottom >= other.top
    }
}

pub(crate) struct RectIndex {
    items: Vec<Indexed>,
    nodes: Vec<Node>,
}

struct Node {
    bounds: Envelope,
    // Nodes are stored in preorder. A miss skips the entire subtree.
    after: usize,
    // Only leaves carry items.
    items: std::ops::Range<usize>,
}

impl RectIndex {
    pub(crate) fn bulk_load(mut items: Vec<Indexed>) -> Self {
        let mut nodes = Vec::new();
        if !items.is_empty() {
            Self::build(&mut nodes, &mut items, 0);
        }
        Self { items, nodes }
    }

    fn build(nodes: &mut Vec<Node>, items: &mut [Indexed], start: usize) {
        let mut bounds = Envelope::new(items[0].bounds);
        for entry in &items[1..] {
            let r = entry.bounds;
            bounds.left = bounds.left.min(r.left());
            bounds.right = bounds.right.max(r.right());
            bounds.top = bounds.top.min(r.top());
            bounds.bottom = bounds.bottom.max(r.bottom());
        }
        let here = nodes.len();
        nodes.push(Node {
            bounds,
            after: here + 1,
            items: 0..0,
        });
        if items.len() <= 8 {
            nodes[here].items = start..start + items.len();
        } else {
            // Split at the median on the widest axis. Depth is logarithmic
            // even when many labels coincide or share the same baseline.
            let mid = items.len() / 2;
            let x = bounds.right - bounds.left >= bounds.bottom - bounds.top;
            let key = |r: &Indexed| if x { r.bounds.x } else { r.bounds.y };
            let compare =
                |a: &Indexed, b: &Indexed| key(a).total_cmp(&key(b)).then(a.id.cmp(&b.id));
            #[cfg(not(target_arch = "wasm32"))]
            items.select_nth_unstable_by(mid, compare);
            // Reuse the browser's shared sort instead of linking a separate
            // selection algorithm. The id breaks ties at the median.
            #[cfg(target_arch = "wasm32")]
            crate::collections::StableSort::stable_sort_by(items, compare);
            let (a, b) = items.split_at_mut(mid);
            Self::build(nodes, a, start);
            Self::build(nodes, b, start + mid);
            nodes[here].after = nodes.len();
        }
    }

    pub(crate) fn hits(&self, area: Rect) -> impl Iterator<Item = &Indexed> {
        Hits {
            index: self,
            query: Envelope::new(area),
            next: 0,
            items: 0..0,
        }
    }
}

struct Hits<'a> {
    index: &'a RectIndex,
    query: Envelope,
    next: usize,
    items: std::ops::Range<usize>,
}

impl<'a> Iterator for Hits<'a> {
    type Item = &'a Indexed;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            for i in &mut self.items {
                let entry = &self.index.items[i];
                if self.query.touches(&Envelope::new(entry.bounds)) {
                    return Some(entry);
                }
            }
            let node = self.index.nodes.get(self.next)?;
            if self.query.touches(&node.bounds) {
                self.next += 1;
                self.items = node.items.clone();
            } else {
                self.next = node.after;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_match_a_closed_interval_scan_including_all_boundary_contacts() {
        let mut seed = 0x51de2bf3u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 16) % 61) as f64 - 30.
        };
        let mut rect = || Rect::new(random(), random(), random().abs(), random().abs());
        for n in [0, 1, 8, 9, 16, 31, 256, 1025] {
            let items: Vec<_> = (0..n)
                .map(|id| {
                    let mut bounds = rect();
                    match id % 5 {
                        0 => bounds = Rect::new(0., 0., 0., 0.),
                        1 => bounds.w = 0.,
                        2 => bounds.h = 0.,
                        3 => bounds.x += 1e9,
                        _ => {}
                    }
                    Indexed { id, bounds }
                })
                .collect();
            let tree = RectIndex::bulk_load(items.clone());
            let corners = items
                .iter()
                .map(|e| Rect::new(e.bounds.right(), e.bounds.top(), 0., 0.));
            for query in corners.chain((0..128).map(|_| rect())) {
                let want: Vec<_> = items
                    .iter()
                    .filter(|e| {
                        let b = e.bounds;
                        b.left().max(query.left()) <= b.right().min(query.right())
                            && b.top().max(query.top()) <= b.bottom().min(query.bottom())
                    })
                    .map(|e| e.id)
                    .collect();
                let mut got: Vec<_> = tree.hits(query).map(|e| e.id).collect();
                got.sort_unstable();
                assert_eq!(got, want, "{query:?}, {n} entries");
            }
        }
    }
}
