//! Bounded alternatives for tangled graphs with no exact structural layout.
//! The discrete search only proposes orders. The main layout pass compares
//! real, obstacle-checked routes after port growth and hard projection.
use super::{Graph, Placement, Side, rank_centers};
use crate::collections::StableSort;
use crate::layout::Bundle;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchRound {
    Walk,
    Shuffle,
    Banks,
    Refine,
    Restart,
}

// Integer-only randomness with a fixed stream for each round. Keep the
// discrete search identical on native and WebAssembly targets.
fn next_random(state: &mut u32) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cell {
    x: i32,
    y: i32,
}

impl Cell {
    fn turn(self, b: Self, c: Self) -> i32 {
        (b.x - self.x) * (c.y - self.y) - (b.y - self.y) * (c.x - self.x)
    }

    fn crosses(self, b: Self, c: Self, d: Self) -> bool {
        self.turn(b, c) * self.turn(b, d) < 0 && c.turn(d, self) * c.turn(d, b) < 0
    }
}

#[derive(Clone)]
struct Order {
    cols: usize,
    rows: usize,
    // The first n slots map node indices to cells. Trailing slots hold
    // unused cells, so a swap can also move a node into empty space.
    cells: Vec<Cell>,
}

#[derive(Clone, Copy)]
struct Estimate<'a> {
    backbone: &'a [bool],
    repeated: &'a [bool],
    start: Option<usize>,
    repair: bool,
}

impl Estimate<'_> {
    fn crossing(self) -> i64 {
        if self.repair { 96 } else { 56 }
    }
}

impl Order {
    // Fixed permutations keep native and Wasm layouts reproducible.
    fn shuffled(cols: usize, path: &[usize], state: &mut u32) -> Self {
        let mut shuffled = path.to_vec();
        for i in (1..path.len()).rev() {
            shuffled.swap(i, next_random(state) as usize % (i + 1));
        }
        Self::snake(cols, &shuffled, false)
    }

    fn snake(cols: usize, path: &[usize], closed: bool) -> Self {
        Self::fill(cols, path, closed, false)
    }

    fn fill(cols: usize, path: &[usize], closed: bool, spiral: bool) -> Self {
        let rows = path.len().div_ceil(cols);
        let mut cells = vec![Cell { x: 0, y: 0 }; cols * rows];
        let mut next = 0;
        let mut put = |x: usize, y: usize| {
            cells[path.get(next).copied().unwrap_or(next)] = Cell {
                x: x as i32,
                y: y as i32,
            };
            next += 1;
        };
        // Follow the rim before moving inward, so nested shortcuts
        // between distant parts of a walk can leave on opposite sides.
        if spiral {
            let (mut left, mut right, mut top, mut bottom) = (0, cols, 0, rows);
            while left < right && top < bottom {
                for x in left..right {
                    put(x, top);
                }
                top += 1;
                if top == bottom {
                    break;
                }
                right -= 1;
                for y in top..bottom {
                    put(right, y);
                }
                if left == right {
                    break;
                }
                bottom -= 1;
                for x in (left..right).rev() {
                    put(x, bottom);
                }
                for y in (top..bottom).rev() {
                    put(left, y);
                }
                left += 1;
            }
            return Self { cols, rows, cells };
        }
        // Leave the first column for the return path of an even-row tour.
        let returning = closed && rows.is_multiple_of(2);
        for y in 0..rows {
            for i in usize::from(returning && y > 0)..cols {
                put(
                    if y % 2 == 0 {
                        i
                    } else {
                        cols - 1 - i + usize::from(returning)
                    },
                    y,
                );
            }
        }
        if returning {
            for y in (1..rows).rev() {
                put(0, y);
            }
        }
        Self { cols, rows, cells }
    }

    /// A cheap surrogate for axis-aligned routing. Count blocked runs,
    /// avoid diagonal crossings and keep consecutive steps close. Long
    /// runs parallel to a row of nodes require two additional turns.
    fn link(&self, n: usize, i: usize, u: Cell, v: Cell, estimate: Estimate<'_>) -> i64 {
        if u == v {
            return 0;
        }
        let Estimate {
            backbone,
            repeated,
            repair,
            ..
        } = estimate;
        let dx = (u.x - v.x).abs();
        let dy = (u.y - v.y).abs();
        let mut cost = 10 * (dx + dy) + 4 * dx;
        // Repeated sends read best on adjacent horizontal tracks.
        // Stacking those captions beside a set of vertical arrows
        // leaves the inner tracks with no unambiguous label slot.
        if repeated[i] && (dy != 0 || dx != 1) {
            cost += 68;
        }
        if dx > 0 && dy > 0 {
            cost += 12;
        } else if dx + dy > 1
            && self.cells[..n].iter().any(|p| {
                *p != u
                    && *p != v
                    && p.x >= u.x.min(v.x)
                    && p.x <= u.x.max(v.x)
                    && p.y >= u.y.min(v.y)
                    && p.y <= u.y.max(v.y)
            })
        {
            // A blocked span on the perimeter can go around the row.
            // An interior span must compete with traffic on both sides.
            cost += if !repair {
                24
            } else if (dx == 0 && (u.x == 0 || u.x + 1 == self.cols as i32))
                || (dy == 0 && (u.y == 0 || u.y + 1 == self.rows as i32))
            {
                12
            } else {
                72
            };
        }
        if v.x < u.x {
            cost += 3;
        }
        if v.y < u.y {
            cost += 2;
        }
        i64::from(cost) * if !repair && backbone[i] { 2 } else { 1 }
    }

    fn entry(c: Cell) -> i64 {
        i64::from(14 * c.x + 24 * c.y)
    }

    fn cost(&self, g: &Graph<'_>, estimate: Estimate<'_>) -> i64 {
        let mut value = estimate.start.map_or(0, |i| Self::entry(self.cells[i]));
        for (i, &(a, b, _)) in g.edges.iter().enumerate() {
            if a == b {
                continue;
            }
            let (u, v) = (self.cells[a], self.cells[b]);
            value += self.link(g.sizes.len(), i, u, v, estimate);
            for &(c, d, _) in &g.edges[..i] {
                if u.crosses(v, self.cells[c], self.cells[d]) {
                    value += estimate.crossing();
                }
            }
        }
        value
    }

    /// A short threshold-accepting walk can escape swap-local minima.
    /// Start at half the cost of a crossing and cool quadratically. The
    /// geometric random multiplier occasionally permits a larger step.
    /// Only the best complete order is submitted for actual routing.
    fn refine(
        &mut self,
        g: &Graph<'_>,
        estimate: Estimate<'_>,
        mut best: i64,
        state: &mut u32,
        steps: usize,
        delta: &mut [i64],
    ) -> usize {
        let mut trial = self.clone();
        let mut score = best;
        let n = g.sizes.len();
        let mut dirty = true;
        let mut pruned = 0;
        for remaining in (1..=steps).rev() {
            let i = next_random(state) as usize % n;
            let mut j = next_random(state) as usize % (trial.cells.len() - 1);
            if j >= i {
                j += 1;
            }
            let heat = (estimate.crossing() as usize / 2) * remaining * remaining / (steps * steps);
            let threshold = heat as i64 * i64::from(next_random(state).leading_zeros());
            // Rejected moves leave every bound valid. Equality can
            // still be accepted here, unlike in strict descent.
            if j < n {
                if dirty {
                    trial.swap_bounds(g, estimate, delta);
                    dirty = false;
                }
                if delta[i * n + j] + delta[j * n + i] > threshold {
                    pruned += 1;
                    continue;
                }
            }
            trial.cells.swap(i, j);
            let cost = trial.cost(g, estimate);
            if cost <= score + threshold {
                dirty = true;
                score = cost;
                if cost < best {
                    best = cost;
                    self.cells.copy_from_slice(&trial.cells);
                }
            } else {
                trial.cells.swap(i, j);
            }
        }
        pruned
    }

    /// Bound the cost change of swapping two *occupied* cells. The set
    /// of blockers stays fixed. Price each endpoint at every new location
    /// with its neighbors fixed and give it credit for losing all its
    /// crossings. An edge joining the swapped nodes is credited twice and
    /// provisionally costs zero. Both choices underestimate the actual
    /// cost. Empty cells can unblock unrelated edges and need a full test.
    fn swap_bounds(&self, g: &Graph<'_>, estimate: Estimate<'_>, delta: &mut [i64]) {
        let n = g.sizes.len();
        delta.fill(0);
        if let Some(start) = estimate.start {
            for (j, &p) in self.cells[..n].iter().enumerate() {
                delta[start * n + j] = Self::entry(p) - Self::entry(self.cells[start]);
            }
        }
        let mut credit = vec![0; n];
        for (i, &(a, b, _)) in g.edges.iter().enumerate() {
            if a == b {
                continue;
            }
            let (u, v) = (self.cells[a], self.cells[b]);
            let old = self.link(n, i, u, v, estimate);
            credit[a] += old;
            credit[b] += old;
            for (j, &p) in self.cells[..n].iter().enumerate() {
                delta[a * n + j] += self.link(n, i, p, v, estimate);
                delta[b * n + j] += self.link(n, i, u, p, estimate);
            }
            for &(c, d, _) in &g.edges[..i] {
                if u.crosses(v, self.cells[c], self.cells[d]) {
                    for k in [a, b, c, d] {
                        credit[k] += estimate.crossing();
                    }
                }
            }
        }
        for (row, amount) in delta.chunks_exact_mut(n).zip(credit) {
            for d in row {
                *d -= amount;
            }
        }
    }
}

impl Graph<'_> {
    /// A deterministic directed walk supplies an initial linear order. If
    /// the walk stalls, continue with a neighbor of the visited subgraph.
    /// Finish each component before starting the next. A detached pair
    /// should not disable layout search in the connected part.
    fn walk(&self) -> Vec<usize> {
        let n = self.sizes.len();
        let mut seen = vec![false; n];
        let mut path = Vec::with_capacity(n);
        let mut current = (0..n).find(|&i| self.parents[i].is_empty()).unwrap_or(0);
        loop {
            seen[current] = true;
            path.push(current);
            let next = path.iter().rev().find_map(|&i| {
                self.children[i]
                    .iter()
                    .chain(&self.parents[i])
                    .find(|&&j| !seen[j])
            });
            let Some(j) = next.copied().or_else(|| seen.iter().position(|&v| !v)) else {
                break;
            };
            current = j;
        }
        path
    }

    pub(crate) fn compact(
        &self,
        budget: usize,
        round: SearchRound,
        other_states: usize,
    ) -> (Vec<Placement>, usize) {
        let n = self.sizes.len();
        let repair = round != SearchRound::Walk;
        let short = round == SearchRound::Restart;
        let refine = short || round == SearchRound::Refine;
        if !(5..=24).contains(&n) || self.edges.len() < n || self.edges.len() > 3 * n || budget < 4
        {
            return (Vec::new(), 0);
        }
        if repair && (n > 13 || self.edges.len() > 22 || budget < n * (n - 1) / 2) {
            return (Vec::new(), 0);
        }
        let path = self.walk();
        let closed = self.children[*path.last().unwrap()].contains(&path[0]);
        let repeated: Vec<_> = self
            .edges
            .iter()
            .map(|&(a, b, _)| {
                self.children[a]
                    .iter()
                    .filter(|&&c| c == b)
                    .nth(1)
                    .is_some()
            })
            .collect();
        let reciprocal: Vec<_> = self
            .edges
            .iter()
            .enumerate()
            .map(|(i, &(a, b, _))| repeated[i] || self.children[b].contains(&a))
            .collect();
        let sequence = path.windows(2).all(|p| self.children[p[0]].contains(&p[1]));
        let backbone: Vec<_> = self
            .edges
            .iter()
            .map(|&(a, b, _)| {
                sequence
                    && (path.windows(2).any(|p| p == [a, b])
                        || (closed && a == path[n - 1] && b == path[0]))
            })
            .collect();
        let size_x = self.sizes.iter().map(|s| s.x).sum::<f64>() / n as f64 + 112.;
        let size_y = self.sizes.iter().map(|s| s.y).sum::<f64>() / n as f64 + 88.;
        let extent =
            |cols: usize| self.extent_cost(cols as f64 * size_x, n.div_ceil(cols) as f64 * size_y);
        let mut shapes: Vec<_> = (2..=n.div_ceil(2)).collect();
        shapes.stable_sort_by(|&a, &b| extent(a).total_cmp(&extent(b)));
        shapes.truncate(3.min(budget));
        if round == SearchRound::Banks {
            // Leave one column for each side of a busy junction.
            shapes.fill(3);
        }
        let mut used = 0;
        // Schedule descents from the selected plan. States already
        // spent on other plans reduce the actual budget, but pruning can
        // recover them without cutting every descent short.
        let limit = budget.saturating_add(other_states).min(4096);
        let mut results = Vec::new();
        // A walk gives a strong order for a chain, but a poor one when
        // adjacent entries are connected only through a much earlier node.
        // Vary both the linear order and the number of columns. Keep the
        // budget shared so no single local descent can exhaust it.
        let restart = n <= 15
            && self.edges.len() >= n + 3
            && limit >= n * n * 4
            && (!sequence || repeated.contains(&true) || n > 10);
        if restart && n > 13 {
            shapes.truncate(2);
        }
        let mut starts = Vec::new();
        let mut state = 0x243f6a88_u32;
        let steps = if short { 8 * n * n / 5 } else { 2 * n * n };
        let pivot = round == SearchRound::Refine && !sequence && budget >= steps;
        if repair {
            // Spend unused swap evaluations on the remaining crossings.
            // Change both the initial positions and the surrogate. Repeating
            // the previous descent would lead to the same local minimum.
            // If pruning leaves room for a final round, cool faster and
            // draw a fresh stream of swaps after the seventh shuffle.
            let attempts = if short {
                7
            } else if refine {
                // Drawing another starting permutation would advance the
                // random stream of every descent. Use recovered steps to
                // cool the last walk, keeping the original set of starts.
                budget.div_ceil(steps).min(6)
            } else {
                (limit / steps).clamp(1, 6)
            };
            // A walk that backtracks can sandwich two hubs between
            // unrelated branches. Rotate it and visit one node at a time
            // before trying the less structured permutations.
            if pivot {
                let mut order = path.clone();
                order.rotate_left(n / 2);
                starts.push(Order::snake(shapes[1], &order, closed));
            }
            for i in 0..attempts {
                let cols = shapes[i % shapes.len()];
                starts.push(if round == SearchRound::Refine && i == 0 && sequence {
                    Order::fill(cols, &path, false, true)
                } else {
                    Order::shuffled(cols, &path, &mut state)
                });
            }
        } else {
            starts.extend(shapes.iter().map(|&cols| Order::snake(cols, &path, closed)));
            if restart {
                // A declaration order can group peers in a way that a depth
                // first traversal of a multi-source graph cannot recover.
                if !sequence && n <= 13 && path.iter().copied().ne(0..n) {
                    starts.push(Order::snake(shapes[0], &(0..n).collect::<Vec<_>>(), false));
                }
                let mut rotated = path.clone();
                rotated.rotate_left(n / 2);
                starts.push(Order::snake(
                    shapes[usize::from(!sequence)],
                    &rotated,
                    closed,
                ));
                if n <= 13 {
                    // Fixed permutations keep native, Wasm and successive
                    // builds reproducible. Try a wide and a compact grid.
                    let mut state = 0x9e3779b9_u32;
                    let wide = if sequence {
                        shapes[1]
                    } else {
                        *shapes.iter().max().unwrap()
                    };
                    for (i, cols) in [wide, shapes[0]].into_iter().enumerate() {
                        // With a declaration order to explore as well, spend
                        // the budget on deeper descents for larger grids.
                        if i == 1 && !sequence && n > 10 {
                            break;
                        }
                        let mut prior = state;
                        starts.push(Order::shuffled(cols, &path, &mut state));
                        if i == 1 && repeated.contains(&true) && cols != wide {
                            // A bundle spanning a turn can be much shorter on the wider grid.
                            starts.push(Order::shuffled(wide, &path, &mut prior));
                        }
                    }
                }
            }
        }
        let estimate = Estimate {
            backbone: &backbone,
            repeated: &reciprocal,
            start: self.parents[path[0]].is_empty().then_some(path[0]),
            repair,
        };
        let mut delta = vec![0; n * n];
        let mut pruned = 0;
        let attempts = starts.len();
        for (number, mut order) in starts.into_iter().enumerate() {
            let alt = repair || number >= shapes.len();
            // Earlier rounds keep a fixed schedule. Spend their savings
            // first, then recycle each restart's savings for the next.
            let limit = if short { limit + pruned } else { limit };
            if used >= limit || used - pruned >= budget || (alt && limit - used < n * (n - 1) / 2) {
                break;
            }
            let by_node = pivot && number == 0;
            let weights = if by_node {
                Estimate {
                    repair: false,
                    ..estimate
                }
            } else if alt {
                estimate
            } else {
                Estimate {
                    repeated: &repeated,
                    ..estimate
                }
            };
            let cost = |o: &Order| o.cost(self, weights);
            let mut score = cost(&order);
            let cutoff = if refine {
                (used + steps).min(limit)
            } else if alt {
                used + (limit - used) / (attempts - number)
            } else {
                limit * (number + 1) / attempts
            };
            // Only earlier, proven savings can fund more evaluations.
            let cutoff = cutoff.min(budget.saturating_add(pruned));
            used += 1;
            if short || (refine && !by_node && !(sequence && number == 0)) {
                pruned += order.refine(self, weights, score, &mut state, cutoff - used, &mut delta);
                used = cutoff;
                results.push(order);
                continue;
            }
            // Preserve a clear reading sequence as a separate alternative
            // when the compact order would trade it for fewer crossings.
            if !repair && number == 0 && sequence {
                results.push(order.clone());
            }
            let mut offset = 0;
            while used < cutoff {
                let before = score;
                order.swap_bounds(self, weights, &mut delta);
                let mut swap = None;
                'swaps: for step in 0..n {
                    let i = (offset + step) % n;
                    let first = if by_node { 0 } else { i + 1 };
                    for j in first..order.cells.len() {
                        if used >= cutoff {
                            break 'swaps;
                        }
                        if j == i {
                            continue;
                        }
                        used += 1;
                        if j < n && before + delta[i * n + j] + delta[j * n + i] >= score {
                            pruned += 1;
                            continue;
                        }
                        order.cells.swap(i, j);
                        let trial = cost(&order);
                        order.cells.swap(i, j);
                        if trial < score {
                            score = trial;
                            swap = Some((i, j));
                            // With only the residual budget, prefer several
                            // improving swaps to one exhaustive descent step.
                            if repair && !by_node {
                                break 'swaps;
                            }
                        }
                    }
                    if by_node && swap.is_some() {
                        offset = (i + 1) % n;
                        break;
                    }
                }
                let Some((a, b)) = swap else {
                    break;
                };
                order.cells.swap(a, b);
            }
            results.push(order);
        }
        // Swaps can place the entry at the bottom right. Reflect whole
        // axes together with all empty cells, preserving adjacency and
        // crossings while putting the entry in the upper left quadrant.
        if self.parents[path[0]].is_empty() {
            for order in &mut results {
                let entry = order.cells[path[0]];
                let (right, bottom) = (order.cols as i32 - 1, order.rows as i32 - 1);
                for p in &mut order.cells {
                    if entry.y * 2 > bottom {
                        p.y = bottom - p.y;
                    }
                    if entry.x * 2 > right {
                        p.x = right - p.x;
                    }
                }
            }
        }
        results.stable_sort_by_key(|o| o.cost(self, estimate) + (extent(o.cols) * 0.25) as i64);
        results.dedup_by(|a, b| a.cells[..n] == b.cells[..n]);
        // Only a compact grid (at most 24 nodes) reaches this point.
        // Allocate a slot for each repeated pair once per round. The
        // authored track order and caption sizes are the same in every
        // finalist, even when the two directions exchange faces.
        let mut bundles = Vec::<(usize, usize, Bundle)>::new();
        if reciprocal.contains(&true) {
            let mut slots = vec![usize::MAX; n * n];
            for (&(a, b, label), &shared) in self.edges.iter().zip(&reciprocal) {
                if !shared || a == b {
                    continue;
                }
                let slot = &mut slots[a.min(b) * n + a.max(b)];
                if *slot == usize::MAX {
                    *slot = bundles.len();
                    bundles.push((a, b, Bundle::default()));
                }
                bundles[*slot].2.push(label);
            }
        }
        let placements = results
            .into_iter()
            // A direct-line estimate can rank a clean orthogonal order
            // last. Compare all small-graph finalists on real routes.
            .take(if self.edges.len() <= 22 {
                attempts + usize::from(sequence)
            } else {
                3
            })
            .map(|o| self.place_order(o, used - pruned, &bundles))
            .collect();
        (placements, pruned)
    }

    fn place_order(
        &self,
        order: Order,
        used: usize,
        bundles: &[(usize, usize, Bundle)],
    ) -> Placement {
        let mut out = self.blank();
        let cells = &order.cells[..self.sizes.len()];
        let mut widths = vec![0_f64; order.cols];
        let mut heights = vec![0_f64; order.rows];
        let mut x_gaps = vec![self.edge_gap(0.).max(5. * self.options.stub); order.cols];
        let mut y_gaps = vec![self.edge_gap(0.).max(4. * self.options.stub); order.rows];
        for (s, c) in self.sizes.iter().zip(cells) {
            widths[c.x as usize] = widths[c.x as usize].max(s.x);
            heights[c.y as usize] = heights[c.y as usize].max(s.y);
        }
        // Adjacent parallel or reciprocal sends can enlarge either face.
        // Preserve a full caption gap on the perpendicular run, too.
        for &(a, b, bundle) in bundles {
            if bundle.size.y == 0. {
                continue;
            }
            let (u, v) = (cells[a], cells[b]);
            if u.x == v.x && (u.y - v.y).abs() == 1 {
                let w = &mut widths[u.x as usize];
                *w = w.max(bundle.span(true, self.options));
            }
            if u.y == v.y && (u.x - v.x).abs() == 1 {
                let h = &mut heights[u.y as usize];
                *h = h.max(bundle.span(false, self.options));
                let gap = &mut x_gaps[u.x.min(v.x) as usize];
                *gap = gap.max(
                    (bundle.size.x + 2. * self.options.stub + 2. * self.options.margin)
                        * self.spacing,
                );
            }
        }
        let mut hints = Vec::new();
        for &(a, b, label) in &self.edges {
            let (u, v) = (cells[a], cells[b]);
            let dx = v.x - u.x;
            let dy = v.y - u.y;
            let x = u.x.min(v.x) as usize;
            let y = u.y.min(v.y) as usize;
            if dx.abs() == 1 {
                x_gaps[x] = x_gaps[x].max(self.edge_gap(label.x));
            }
            if dy.abs() == 1 {
                y_gaps[y] = y_gaps[y].max(self.edge_gap(label.y + 2. * self.options.margin));
            }
            let horizontal = if dx > 0 {
                (Side::E, Side::W)
            } else {
                (Side::W, Side::E)
            };
            let vertical = if dy > 0 {
                (Side::S, Side::N)
            } else {
                (Side::N, Side::S)
            };
            let hint = if dx.abs() + dy.abs() == 1 {
                Some(if dx != 0 { horizontal } else { vertical })
            } else if dy == 0
                && dx.abs() > 1
                && (y == 0 || y + 1 == order.rows)
                && cells
                    .iter()
                    .any(|p| p.y == u.y && u.x.min(v.x) < p.x && p.x < u.x.max(v.x))
            {
                // A blocked run along the rim can leave and enter through
                // the outside faces, with only two right-angle bends.
                let side = if y == 0 { Side::N } else { Side::S };
                Some((side, side))
            } else if dx == 0
                && dy.abs() > 1
                && (x == 0 || x + 1 == order.cols)
                && cells
                    .iter()
                    .any(|p| p.x == u.x && u.y.min(v.y) < p.y && p.y < u.y.max(v.y))
            {
                let side = if x == 0 { Side::W } else { Side::E };
                Some((side, side))
            } else if dx != 0 && dy != 0 && dx.abs() + dy.abs() <= 3 {
                // Use an empty corner for a direct L, leaving incident
                // routes on the occupied axis free to go straight.
                if !cells.contains(&Cell { x: v.x, y: u.y }) {
                    Some((horizontal.0, vertical.1))
                } else if !cells.contains(&Cell { x: u.x, y: v.y }) {
                    Some((vertical.0, horizontal.1))
                } else {
                    None
                }
            } else {
                None
            };
            hints.push(hint);
        }
        let xs = rank_centers(&widths, &x_gaps);
        let ys = rank_centers(&heights, &y_gaps);
        for (r, c) in out.rects.iter_mut().zip(cells) {
            r.x = xs[c.x as usize];
            r.y = ys[c.y as usize];
        }
        out.sides = Some(hints);
        out.search_states = used;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutOptions, Point};

    #[test]
    fn shortcuts_and_reciprocal_links_fit_without_crossings_or_long_returns() {
        let options = LayoutOptions::default();
        for source in [
            include_str!("../../tests/fixtures/quality/abc12345-dag.diagram"),
            include_str!("../../tests/fixtures/7b2da86a-mixer.diagram"),
        ] {
            let d = crate::compile(source).unwrap();
            let l = &d.layout;
            assert!(l.shape_search_states <= options.shape_budget);
            let (crossings, overlaps, _, _) =
                crate::routing::route_crossings_and_overlaps(&d.scene, l);
            assert_eq!((crossings, overlaps), (0, 0));
            assert_eq!(crate::labels::caption_defects(l), [0; 3]);
            for r in l.routes.values() {
                let length: f64 = r.points.windows(2).map(|w| w[0].distance(w[1])).sum();
                let span = r.points[0].manhattan_distance(*r.points.last().unwrap());
                assert!(
                    length <= 2. * span,
                    "{} takes {length} to travel {span}",
                    r.edge
                );
            }
        }
    }

    #[test]
    fn spiral_visits_each_cell_once_including_narrow_final_rings() {
        for n in 5usize..=24 {
            let path: Vec<_> = (0..n).rev().collect();
            for cols in 2..=n.div_ceil(2) {
                let order = Order::fill(cols, &path, false, true);
                let mut visited = vec![false; order.cols * order.rows];
                let mut last: Option<Cell> = None;
                for i in path.iter().copied().chain(n..order.cells.len()) {
                    let p = order.cells[i];
                    assert!((0..cols as i32).contains(&p.x));
                    assert!((0..order.rows as i32).contains(&p.y));
                    let index = p.y as usize * cols + p.x as usize;
                    assert!(!visited[index]);
                    visited[index] = true;
                    if let Some(prev) = last {
                        assert_eq!((prev.x - p.x).abs() + (prev.y - p.y).abs(), 1);
                    }
                    last = Some(p);
                }
                assert!(visited.iter().all(|&v| v));
            }
        }
    }

    #[test]
    fn each_search_round_obeys_the_remaining_budget_after_pruning() {
        let options = LayoutOptions::default();
        for n in [5, 9, 13, 14, 24] {
            let sizes = vec![Point::new(112., 48.); n];
            let edges = (0..n)
                .chain(0..n / 2)
                .enumerate()
                .map(|(i, a)| (a, (a + if i < n { 1 } else { 3 }) % n, Point::default()))
                .collect();
            let g = Graph::new(&sizes, &options, 1., edges);
            let swaps = n * (n - 1) / 2;
            for budget in [
                0,
                3,
                4,
                swaps - 1,
                swaps,
                swaps + 1,
                4 * n * n,
                4096,
                usize::MAX,
            ] {
                for round in [
                    SearchRound::Walk,
                    SearchRound::Shuffle,
                    SearchRound::Banks,
                    SearchRound::Refine,
                    SearchRound::Restart,
                ] {
                    let (candidates, _) = g.compact(budget, round, 0);
                    let work = candidates.first().map_or(0, |c| c.search_states);
                    assert!(work <= budget.min(4096));
                    if n <= 13 && budget >= swaps {
                        assert!(work > 0);
                    }
                    assert!(candidates.iter().all(|c| c.search_states == work));
                }
                for other in [1, 2 * n * n, usize::MAX] {
                    for round in [SearchRound::Walk, SearchRound::Refine] {
                        let (candidates, _) = g.compact(budget, round, other);
                        assert!(
                            candidates
                                .iter()
                                .all(|c| c.search_states <= budget.min(4096))
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn threshold_pruning_keeps_the_same_walk_and_random_stream() {
        let options = LayoutOptions::default();
        let mut state = 0x67d34ee1;
        let mut skipped = 0;
        for n in 5..=13 {
            let sizes = vec![Point::new(112., 48.); n];
            let path: Vec<_> = (0..n).collect();
            let mut node = || next_random(&mut state) as usize % n;
            let edges = (0..2 * n)
                .map(|_| (node(), node(), Point::default()))
                .collect();
            let g = Graph::new(&sizes, &options, 1., edges);
            let flags: Vec<_> = (0..2 * n).map(|i| i % 3 == 0).collect();
            let weights = Estimate {
                backbone: &flags,
                repeated: &flags,
                start: Some(0),
                repair: true,
            };
            for cols in 2..=5 {
                let mut trial = Order::shuffled(cols, &path, &mut state);
                let mut expected = trial.clone();
                let mut actual = trial.clone();
                let mut value = trial.cost(&g, weights);
                let mut best = value;
                let mut reference = state;
                let steps = 2 * n * n;
                skipped += actual.refine(&g, weights, best, &mut state, steps, &mut vec![0; n * n]);
                for left in (1..=steps).rev() {
                    let i = next_random(&mut reference) as usize % n;
                    let j = next_random(&mut reference) as usize % (trial.cells.len() - 1);
                    let j = j + usize::from(j >= i);
                    trial.cells.swap(i, j);
                    let cost = trial.cost(&g, weights);
                    let heat = (48 * left * left / (steps * steps)) as i64;
                    if cost <= value + heat * i64::from(next_random(&mut reference).leading_zeros())
                    {
                        value = cost;
                        if value < best {
                            best = value;
                            expected = trial.clone();
                        }
                    } else {
                        trial.cells.swap(i, j);
                    }
                }
                assert_eq!(reference, state);
                assert_eq!(actual.cells, expected.cells);
            }
        }
        assert!(skipped > 0);
    }

    #[test]
    fn occupied_cell_swap_bounds_never_overestimate_the_change() {
        let options = LayoutOptions::default();
        let mut seed = 0x31415926u32;
        for n in (5..=14).chain([24]) {
            let sizes = vec![Point::new(80., 48.); n];
            let path: Vec<_> = (0..n).collect();
            for case in 0..8 {
                let mut next = || {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 8) as usize % n
                };
                // Include directed bundles, reciprocal edges and self loops.
                let mut edges = vec![(0, 1, Point::default()); 2];
                edges.push((1, 0, Point::default()));
                edges.extend((0..n + case).map(|_| (next(), next(), Point::default())));
                let g = Graph::new(&sizes, &options, 1., edges);
                let mut order = Order::shuffled(2 + case % (n / 2), &path, &mut seed);
                let backbone: Vec<_> = g.edges.iter().map(|&(a, b, _)| a < b).collect();
                let repeated: Vec<_> = g.edges.iter().map(|&(a, _, _)| a % 3 == 0).collect();
                for repair in [false, true] {
                    let estimate = Estimate {
                        backbone: &backbone,
                        repeated: &repeated,
                        start: (case % 2 == 0).then_some(case % n),
                        repair,
                    };
                    let before = order.cost(&g, estimate);
                    let mut delta = vec![0; n * n];
                    order.swap_bounds(&g, estimate, &mut delta);
                    for i in 0..n {
                        for j in i + 1..n {
                            order.cells.swap(i, j);
                            let after = order.cost(&g, estimate);
                            order.cells.swap(i, j);
                            assert!(
                                before + delta[i * n + j] + delta[j * n + i] <= after,
                                "n={n} case={case} repair={repair} swap=({i},{j})"
                            );
                        }
                    }
                }
            }
        }
    }
}
