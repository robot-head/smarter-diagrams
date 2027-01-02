//! Variable-length rows for a directed pipeline with parallel sends.
//! Breaking every k nodes can put a whole set of arrows on a turn even
//! when a nearby single edge is available.
use super::{Comparison, Graph, Placement, Point};
use crate::layout::{Bundle, Rect, aligned_caption_gap};

#[derive(Clone)]
pub(crate) struct Pipeline {
    order: Vec<usize>,
    sends: Vec<Bundle>,
    lines: Vec<std::ops::Range<usize>>,
}

impl Graph<'_> {
    /// An authored row that is itself a path is the reading order. Keep
    /// its side paths parallel to it, with a separate row on either side.
    /// Cross-links, forks or competing spans use the general planner.
    pub(super) fn aligned_path(&self, row: &[usize]) -> Option<Placement> {
        let n = self.sizes.len();
        let mut main = vec![false; n];
        for &i in row {
            main[i] = true;
        }
        let mut next = vec![None; n];
        let mut incoming = vec![false; n];
        let mut station = vec![None; n];
        let mut vertical = 0_f64;
        let margin = self.options.margin;
        for &(a, b, label) in &self.edges {
            if main[a] == main[b] {
                if incoming[b] || next[a].is_some() {
                    return None;
                }
                let dx = (self.sizes[a].x + self.sizes[b].x) * 0.5
                    + self.edge_gap(label.x + 2. * margin);
                next[a] = Some((b, dx));
                incoming[b] = true;
            } else {
                let (base, end) = if main[a] { (a, b) } else { (b, a) };
                station[end].replace(base).is_none().then_some(())?;
                vertical = vertical.max(label.y);
            }
        }
        let mut out = self.blank();
        if incoming[row[0]] {
            return None;
        }
        for pair in row.windows(2) {
            let (b, dx) = next[pair[0]]?;
            if b != pair[1] {
                return None;
            }
            out.rects[b].x = out.rects[pair[0]].x + dx;
        }
        let height = |inside| {
            (0..n)
                .filter(|&i| main[i] == inside)
                .map(|i| self.sizes[i].y)
                .fold(0., f64::max)
        };
        let dy = (height(true) + height(false)) * 0.5 + self.edge_gap(vertical + 5. * margin);
        let mut banks: [Vec<(f64, f64)>; 2] = Default::default();
        let mut count = row.len();
        for first in 0..n {
            if main[first] || incoming[first] {
                continue;
            }
            let mut last = first;
            count += 1;
            while let Some((i, dx)) = next[last] {
                if last != first && station[last].is_some() {
                    return None;
                }
                out.rects[i].x = out.rects[last].x + dx;
                last = i;
                count += 1;
            }
            // One link lines up vertically. Two to the same station
            // form a symmetric pair of elbows around that station.
            let base = station[first].or(station[last])?;
            let offset = match (station[first], station[last]) {
                (Some(a), Some(b)) if a == b => out.rects[last].x * 0.5,
                (Some(_), None) => 0.,
                (None, Some(_)) => out.rects[last].x,
                _ => return None,
            };
            let dx = out.rects[base].x - offset;
            let left = out.rects[first].left() + dx - 2. * margin;
            let right = out.rects[last].right() + dx + 2. * margin;
            let preferred = usize::from(first == last);
            let bank = [preferred, 1 - preferred]
                .into_iter()
                .find(|&k| banks[k].iter().all(|&(lo, hi)| lo >= right || hi <= left))?;
            banks[bank].push((left, right));
            let mut i = first;
            loop {
                out.rects[i].x += dx;
                out.rects[i].y = if bank == 0 { -dy } else { dy };
                let Some((j, _)) = next[i] else {
                    break;
                };
                i = j;
            }
        }
        if count != n {
            return None; // an off-row cycle
        }
        out.sides = Some(self.facing(&out.rects));
        Some(out)
    }

    /// Short independent processes read like rows of a table. Shared
    /// column widths let the eye compare corresponding stages. Long paths
    /// retain the general folding planner.
    pub(super) fn independent_paths(&self) -> Option<Placement> {
        if self
            .parents
            .iter()
            .chain(&self.children)
            .any(|v| v.len() > 1)
        {
            return None;
        }
        let mut singles = Vec::new();
        let mut paths = Vec::new();
        let mut visited = 0;
        for root in 0..self.sizes.len() {
            if !self.parents[root].is_empty() {
                continue;
            }
            let mut path = vec![root];
            let mut i = root;
            while let Some(&j) = self.children[i].first() {
                path.push(j);
                i = j;
            }
            visited += path.len();
            if path.len() == 1 {
                singles.push(root);
            } else {
                paths.push(path);
            }
        }
        let longest = paths.iter().map(Vec::len).max()?;
        if visited != self.sizes.len() || longest > 6 {
            return None;
        }
        let mut labels = vec![Point::default(); self.sizes.len()];
        for &(a, _, label) in &self.edges {
            labels[a] = label;
        }
        let gutter = (5. * self.options.margin).max(36.) * self.spacing;
        let mut best_cost = f64::INFINITY;
        let mut best = None;
        // Inside a mixed drawing a two- or three-stage process is a
        // single row. A fold here only saves local width and can make
        // the surrounding arrangement unnecessarily tall.
        let minimum = if paths.len() == 1 && singles.is_empty() {
            longest.min(3)
        } else {
            2
        };
        for columns in (minimum..=longest).rev() {
            let col = |k: usize| {
                if (k / columns).is_multiple_of(2) {
                    k % columns
                } else {
                    columns - 1 - k % columns
                }
            };
            let mut widths = vec![0_f64; columns];
            let mut gaps = vec![0_f64; columns];
            for path in &paths {
                for (k, &i) in path.iter().enumerate() {
                    let c = col(k);
                    widths[c] = widths[c].max(self.sizes[i].x);
                    let next = col(k + 1);
                    if next != c && k + 1 < path.len() {
                        let j = c.min(next);
                        gaps[j] = gaps[j].max(self.edge_gap(labels[i].x));
                    }
                }
            }
            let xs = super::rank_centers(&widths, &gaps);
            let mut top = 0.;
            let mut out = self.blank();
            let mut turns = 0;
            for path in &paths {
                for (r, row) in path.chunks(columns).enumerate() {
                    let h = row.iter().map(|&i| self.sizes[i].y).fold(0., f64::max);
                    for (k, &i) in row.iter().enumerate() {
                        out.rects[i].x = xs[col(r * columns + k)];
                        out.rects[i].y = top + h * 0.5;
                    }
                    top += h;
                    if (r + 1) * columns < path.len() {
                        turns += 1;
                        top += self.edge_gap(labels[*row.last()?].y + self.options.margin);
                    }
                }
                top += if columns < longest {
                    2. * gutter
                } else {
                    gutter
                };
            }
            let width = xs[columns - 1] + (widths[0] + widths[columns - 1]) * 0.5;
            let step = singles.iter().map(|&i| self.sizes[i].x).fold(0., f64::max) + gutter;
            let per_row = (((width + gutter) / step).floor() as usize).max(1);
            for row in singles.chunks(per_row) {
                let h = row.iter().map(|&i| self.sizes[i].y).fold(0., f64::max);
                for (k, &i) in row.iter().enumerate() {
                    out.rects[i].x = (width - widths[0]) * 0.5
                        + (k as f64 - (row.len() - 1) as f64 * 0.5) * step;
                    out.rects[i].y = top + h * 0.5;
                }
                top += h + gutter;
            }
            let cost = self.extent_cost(width, top - gutter) + turns as f64 * gutter;
            if cost < best_cost {
                best_cost = cost;
                out.sides = Some(self.facing(&out.rects));
                best = Some(out);
            }
        }
        // Keep short independent workflows intact in a portrait window.
        // Stack them in columns, sharing the same row centers so repeated
        // junctions align. The extra gutter separates the last stage of
        // one workflow from the first stage of the next.
        if self.options.viewport.is_some() && paths.len() > 1 && self.sizes.len() <= 64 {
            let mut depths = vec![0_f64; longest];
            let mut gaps = vec![0_f64; longest];
            let mut width = 0_f64;
            for path in &paths {
                for (rank, &i) in path.iter().enumerate() {
                    depths[rank] = depths[rank].max(self.sizes[i].y);
                    gaps[rank] = gaps[rank].max(self.edge_gap(labels[i].y));
                    width = width
                        .max(self.sizes[i].x)
                        .max(labels[i].x + 2. * self.options.margin);
                }
            }
            let ys = super::rank_centers(&depths, &gaps);
            let height = ys[longest - 1] + (depths[0] + depths[longest - 1]) * 0.5;
            for cols in 1..=paths.len() {
                let mut out = self.blank();
                for (r, row) in paths.chunks(cols).enumerate() {
                    for (c, path) in row.iter().enumerate() {
                        for (k, &i) in path.iter().enumerate() {
                            out.rects[i].x =
                                (c as f64 - (row.len() - 1) as f64 / 2.) * (width + gutter);
                            out.rects[i].y = r as f64 * (height + 2. * gutter) + ys[k];
                        }
                    }
                }
                let bounds = paths
                    .iter()
                    .flatten()
                    .map(|&i| out.rects[i])
                    .reduce(Rect::union)?;
                if !singles.is_empty() {
                    self.place_singles(&mut out.rects, &singles, Some(bounds));
                }
                let b = out.rects.iter().copied().reduce(Rect::union)?;
                let cost = self.extent_cost(b.w, b.h);
                if cost < best_cost {
                    best_cost = cost;
                    out.sides = Some(self.facing(&out.rects));
                    best = Some(out);
                }
            }
        }
        best
    }

    pub(super) fn pipeline(&self) -> Option<Placement> {
        let n = self.sizes.len();
        let mut order = Vec::with_capacity(n);
        let mut i = self.parents.iter().position(Vec::is_empty)?;
        loop {
            order.push(i);
            let Some(&next) = self.children[i].first() else {
                break;
            };
            if self.children[i].iter().any(|&j| j != next)
                || self.parents[next].iter().any(|&j| j != i)
            {
                return None;
            }
            i = next;
        }
        if order.len() != n {
            return None;
        }

        // Estimate post-projection body heights, including the space
        // reserved for captions between facing horizontal tracks.
        let o = self.options;
        let mut heights: Vec<_> = self.sizes.iter().map(|s| s.y).collect();
        let mut bundles = vec![Bundle::default(); n];
        for &(a, _, label) in &self.edges {
            bundles[a].push(label);
        }
        let mut prefix = vec![0.; n];
        for (k, pair) in order.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let count = self.children[a].len();
            if count > 1 && bundles[a].size.y > 0. {
                let h = bundles[a].span(false, o);
                heights[a] = heights[a].max(h);
                heights[b] = heights[b].max(h);
            }
            let gap = self
                .edge_gap(bundles[a].size.x + 3. * o.margin)
                .max(aligned_caption_gap(bundles[a].size.x, o) * self.spacing);
            prefix[k + 1] = prefix[k] + (self.sizes[a].x + self.sizes[b].x) * 0.5 + gap;
        }
        // Solve line breaking for several physical widths. The last line
        // can finish early. Allow turning at a repeated edge if necessary.
        let step = prefix[n - 1] / (n - 1) as f64;
        let per_width = n.checked_mul(n - 1)? / 2 + 1;
        let trials = (o.shape_budget / per_width).min(n - 1);
        if trials < 2 {
            return None;
        }
        let ideal =
            (n as f64 * o.aspect() * (heights.iter().sum::<f64>() / n as f64 + self.edge_gap(0.))
                / step)
                .sqrt();
        let first = (ideal.round() as usize)
            .saturating_sub(trials / 2)
            .max(1)
            .min(n - trials);
        let mut best = None;
        let mut best_cost = f64::INFINITY;
        let mut examined = 0;
        for slots in first..first + trials {
            let target = step * slots as f64;
            let mut cost = vec![f64::INFINITY; n + 1];
            let mut prev = vec![0; n + 1];
            cost[0] = 0.;
            for end in 2..=n {
                // A final singleton can be much cheaper than turning a
                // multi-arrow bundle onto a vertical face.
                for start in 0..end - 1 + usize::from(end == n) {
                    examined += 1;
                    let slack = (target - (prefix[end - 1] - prefix[start])) / step;
                    let extra = self.children[order[end - 1]].len().saturating_sub(1) as f64;
                    // Two vertical arrows can put their text on opposite
                    // sides. Extra arrows need space between shafts.
                    let trial = cost[start]
                        + 0.25
                        + 0.85 * extra.powi(2)
                        + if end - start == 1 { 0.4 } else { 0. }
                        + slack.powi(2) * if slack > 0. && end == n { 0.35 } else { 1. };
                    if trial < cost[end] {
                        cost[end] = trial;
                        prev[end] = start;
                    }
                }
            }
            let mut lines = Vec::new();
            let mut end = n;
            while end > 0 {
                let start = prev[end];
                lines.push(start..end);
                end = start;
            }
            // A turn carrying several arrows widens both its endpoints.
            // Recompute horizontal distances before aligning row ends.
            let mut sizes = self.sizes.to_vec();
            let mut centers = prefix.clone();
            for line in &lines {
                if line.end == n {
                    continue;
                }
                let (a, b) = (order[line.end - 1], order[line.end]);
                let count = self.children[a].len();
                if count > 1 && bundles[a].size.y > 0. {
                    let w = bundles[a].span(true, o);
                    sizes[a].x = sizes[a].x.max(w);
                    sizes[b].x = sizes[b].x.max(w);
                }
            }
            let mut growth = 0.;
            for (k, &i) in order.iter().enumerate() {
                let extra = sizes[i].x - self.sizes[i].x;
                centers[k] += growth + extra * 0.5;
                growth += extra;
            }
            let span = lines
                .iter()
                .map(|line| centers[line.end - 1] - centers[line.start])
                .fold(0_f64, f64::max);
            let mut out = self.blank();
            let mut y = 0.;
            let mut penalty = 0.;
            let mut left = 0_f64;
            let mut right = 0_f64;
            for (row, line) in lines.iter().rev().enumerate() {
                let h = order[line.clone()]
                    .iter()
                    .map(|&i| heights[i])
                    .fold(0., f64::max);
                let start = centers[line.start];
                let natural = centers[line.end - 1] - start;
                let stretch = if line.end == n { 1. } else { span / natural };
                for k in line.clone() {
                    let r = &mut out.rects[order[k]];
                    r.w = sizes[order[k]].x;
                    let x = (centers[k] - start) * stretch;
                    r.x = if row.is_multiple_of(2) { x } else { span - x };
                    r.y = y + h * 0.5;
                    left = left.min(r.left());
                    right = right.max(r.right());
                }
                y += h;
                penalty += (span - natural) * 0.1;
                if line.end < n {
                    let last = order[line.end - 1];
                    y += self.edge_gap(bundles[last].size.y + 3. * o.margin);
                    let extra = self.children[last].len().saturating_sub(1) as f64;
                    penalty += 0.35 * step * extra.powi(2);
                }
            }
            let total = self.extent_cost(right - left, y) + penalty;
            if total < best_cost {
                best_cost = total;
                best = Some((out, lines));
            }
        }
        let (mut out, mut lines) = best?;
        out.sides = Some(self.facing(&out.rects));
        out.search_states = examined;
        if lines.len() > 1 && n >= 2 * lines.len() && examined < o.shape_budget {
            lines.reverse(); // backtracking collected the last row first
            out.comparison = Comparison::Pipeline(Box::new(Pipeline {
                order,
                sends: bundles,
                lines,
            }));
        }
        Some(out)
    }

    /// Reuse the selected number of rows. Try the original breaks first,
    /// then distribute the nodes evenly, putting spare nodes on early rows.
    /// In both cases a turn stays in its column. A short return no longer
    /// has to span every column in the longest row.
    pub fn column_grid(&self, pipeline: &Pipeline, balance: bool) -> Option<Placement> {
        let Pipeline {
            order,
            sends,
            lines,
        } = pipeline;
        let n = order.len();
        let rows = lines.len();
        let even = |row: usize| n / rows + usize::from(row < n % rows);
        if balance
            && lines
                .iter()
                .enumerate()
                .all(|(r, line)| line.len() == even(r))
        {
            return None; // same grid
        }

        // A longer second row can extend to the left of the first node.
        // Start in the middle of the possible range of column indices.
        let mut col = n;
        let mut cells = Vec::with_capacity(n);
        for (row, line) in lines.iter().enumerate() {
            let len = if balance { even(row) } else { line.len() };
            if len < 2 {
                return None;
            }
            for k in 0..len {
                if k != 0 {
                    col = if row.is_multiple_of(2) {
                        col + 1
                    } else {
                        col - 1
                    };
                }
                cells.push((row, col));
            }
        }
        // Avoid creating a new column for just the last box. Even a
        // shorter drawing looks unbalanced with that empty corner.
        if !cells[..n - 1].iter().any(|&(_, c)| c == col) {
            return None;
        }
        // Port growth happens before constraint projection. Reserve it
        // now so fitting a pair of arrows doesn't shift one box out of line.
        let mut sizes = self.sizes.to_vec();
        let o = self.options;
        for (nodes, pair) in order.windows(2).zip(cells.windows(2)) {
            let send = sends[nodes[0]];
            if send.count > 1 && send.size.y > 0. {
                let turn = pair[0].1 == pair[1].1;
                let span = send.span(turn, o);
                for &i in nodes {
                    if turn {
                        sizes[i].x = sizes[i].x.max(span);
                    } else {
                        sizes[i].y = sizes[i].y.max(span);
                    }
                }
            }
        }

        // Maximize the *required center distance* over the rows using
        // each gap. The widest nodes and longest text can be on different
        // rows. Adding those maxima would count space twice.
        let mut heights = vec![0_f64; rows];
        let mut xs = vec![0_f64; 2 * n];
        let mut dy = vec![0_f64; rows];
        for (&i, &(r, _)) in order.iter().zip(&cells) {
            heights[r] = heights[r].max(sizes[i].y);
        }
        for (nodes, pair) in order.windows(2).zip(cells.windows(2)) {
            let (a, b) = (nodes[0], nodes[1]);
            let (r, c) = pair[0];
            let next = pair[1].1;
            let send = sends[a];
            if c == next {
                dy[r] = self.edge_gap(send.size.y + o.margin);
            } else {
                let mut gap = self.edge_gap(send.size.x);
                if send.labeled >= 2 {
                    gap = gap.max(aligned_caption_gap(send.size.x, o) * self.spacing);
                }
                let step = (sizes[a].x + sizes[b].x) * 0.5 + gap;
                xs[c.max(next)] = xs[c.max(next)].max(step);
            }
        }
        for c in 1..xs.len() {
            xs[c] += xs[c - 1];
        }
        let ys = super::rank_centers(&heights, &dy);
        let mut out = self.blank();
        for (&i, (row, col)) in order.iter().zip(cells) {
            out.rects[i].x = xs[col];
            out.rects[i].y = ys[row];
        }
        out.search_states = 1;
        out.sides = Some(self.facing(&out.rects));
        Some(out)
    }
}
