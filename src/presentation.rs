//! Exact, order-preserving placements for structures that lose information
//! when reduced to independently centered ranks. These are fresh seeds only.
//! The normal constraint, port, routing and label passes still run afterwards.
use crate::collections::StableSort;
use crate::{
    labels::{connection_text, text_height, text_width},
    layout::{
        Layout, LayoutOptions, Point, Rect, effective_annotations, is_record_shape, port_key,
    },
    model::{Axis, PortConstraint, SceneGraph, Side},
    topology::SideHints,
};
use std::collections::VecDeque;
mod compact;
mod pipeline;
pub(crate) use compact::SearchRound;

/// Only a few recognized shapes benefit from a second, fully routed
/// drawing. A pipeline carries its traversal order across projection.
#[derive(Clone, Default)]
pub(crate) enum Comparison {
    #[default]
    None,
    CoupledBranches,
    DeepTree,
    Pipeline(Box<pipeline::Pipeline>),
}

#[derive(Clone, Copy, PartialEq)]
enum StagePath {
    Auto,
    Across,
    Down,
}

#[derive(Clone)]
pub(crate) struct Placement {
    pub rects: Vec<Rect>,
    pub sides: Option<SideHints>,
    pub search_states: usize,
    pub branches: bool,
    pub comparison: Comparison,
}

pub(crate) struct Graph<'a> {
    sizes: &'a [Point],
    options: &'a LayoutOptions,
    spacing: f64,
    aligned_row: Option<Vec<usize>>,
    children: Vec<Vec<usize>>,
    parents: Vec<Vec<usize>>,
    edges: Vec<(usize, usize, Point)>,
}

pub(crate) fn eligible<'a>(
    scene: &SceneGraph,
    sizes: &'a [Point],
    options: &'a LayoutOptions,
    spacing: f64,
    positioned: bool,
) -> Option<Graph<'a>> {
    let n = sizes.len();
    if n < 3
        || options.max_layer_width != 0
        || scene.nodes.iter().any(|v| {
            v.container
                || v.parent.is_some()
                || !v.ports.is_empty()
                || is_record_shape(&v.shape)
                || effective_annotations(scene, &v.id, &v.annotations, options.variant.as_deref())
                    .iter()
                    .any(|a| a.name == "pin" && (!positioned || a.attrs.contains_key("lock")))
        })
        || scene.edges.iter().any(|e| {
            !matches!(e.source.constraint, PortConstraint::Free)
                || !matches!(e.target.constraint, PortConstraint::Free)
                || !effective_annotations(scene, &e.id, &e.annotations, options.variant.as_deref())
                    .is_empty()
        })
    {
        return None;
    }
    let aligned_row = match scene.relations.as_slice() {
        [] => None,
        [r] if r.axis == Axis::Row && !r.distribute && r.members.len() >= 3 && n <= 64 => Some(
            r.members
                .iter()
                .map(|id| scene.index(id))
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    };
    let mut edges = Vec::with_capacity(scene.edges.len());
    for e in &scene.edges {
        let a = scene.index(&e.source.node)?;
        let b = scene.index(&e.target.node)?;
        let text = connection_text(scene, e);
        let label = if text.is_empty() {
            Point::default()
        } else {
            Point::new(text_width(&text), text_height(&text))
        };
        edges.push((a, b, label));
    }
    let mut g = Graph::new(sizes, options, spacing, edges);
    g.aligned_row = aligned_row;
    Some(g)
}

/// For a shared port the hub has a single exit, including when a projected
/// step contracts an entire set of branches. Orient the rack of leaves on
/// that face. A single fixed leaf can also form the stem of such a fan.
pub(crate) fn port_fan(
    scene: &SceneGraph,
    sizes: &[Point],
    o: &LayoutOptions,
    spacing: f64,
    canonical: Option<&Layout>,
) -> Option<Placement> {
    let n = scene.nodes.len();
    if n < 3
        || (scene.edges.len() + 1 != n && scene.edges.len() != 2 * (n - 1))
        || !scene.relations.is_empty()
        || !scene.edges.iter().any(|e| {
            e.id.starts_with("summary:")
                || [&e.source, &e.target]
                    .iter()
                    .any(|p| p.port.is_some() || p.constraint.side().is_some())
        })
        || scene
            .nodes
            .iter()
            .any(|v| v.container || v.parent.is_some())
        || scene.edges.iter().any(|e| {
            !effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref()).is_empty()
        })
    {
        return None;
    }
    let first = &scene.edges[0];
    let hub = [&first.source, &first.target].into_iter().find(|p| {
        scene
            .edges
            .iter()
            .all(|e| (e.source.node == p.node) != (e.target.node == p.node))
    })?;
    let root = scene.index(&hub.node)?;
    if scene.edges.len() == 2 * (n - 1) {
        return paired_ports(scene, sizes, root, o, spacing);
    }
    let key = port_key(first, first.source.node == hub.node);
    let mut shared = true;
    let mut leaves = vec![false; n];
    let mut stem = None;
    let mut captions = Point::default();
    for e in &scene.edges {
        let out = e.source.node == hub.node;
        let leaf = if out { &e.target } else { &e.source };
        let i = scene.index(&leaf.node)?;
        if std::mem::replace(&mut leaves[i], true) {
            return None;
        }
        shared &= port_key(e, out) == key;
        if let Some(side) = leaf.constraint.side() {
            stem = Some((i, side));
        }
        let text = connection_text(scene, e);
        captions.x = captions.x.max(text_width(&text));
        captions.y = captions.y.max(text_height(&text));
    }
    let face = if shared {
        stem = None;
        hub.constraint
            .side()
            .or_else(|| canonical?.ports.get(&key).map(|p| p.side))
            .unwrap_or(if first.source.node == hub.node {
                Side::E
            } else {
                Side::W
            })
    } else if let PortConstraint::FixedSide { side } = hub.constraint
        && scene.edges.iter().all(|e| {
            let p = if e.source.node == hub.node {
                &e.source
            } else {
                &e.target
            };
            p.port.is_none() && p.constraint == PortConstraint::FixedSide { side }
        })
    {
        // All exits on one fixed face make a bank, even if they don't
        // share a named port. Check the opposite ends below.
        stem = None;
        side
    } else {
        // Only use a stem where every other end of the star is free.
        let (id, side) = stem?;
        if scene
            .edges
            .iter()
            .flat_map(|e| [&e.source, &e.target])
            .any(|p| {
                p.node != scene.nodes[id].id && (p.port.is_some() || p.constraint.side().is_some())
            })
        {
            return None;
        }
        side
    };
    let reverse = match face {
        Side::E => Side::W,
        Side::W => Side::E,
        Side::N => Side::S,
        Side::S => Side::N,
    };
    let mut sides = Vec::with_capacity(n - 1);
    for e in &scene.edges {
        let forward = (e.source.node == hub.node)
            != stem.is_some_and(|(i, _)| {
                e.source.node == scene.nodes[i].id || e.target.node == scene.nodes[i].id
            });
        let pair = if forward {
            (face, reverse)
        } else {
            (reverse, face)
        };
        if e.source.constraint.side().is_some_and(|s| s != pair.0)
            || e.target.constraint.side().is_some_and(|s| s != pair.1)
        {
            return None;
        }
        sides.push(Some(pair));
    }
    let horizontal = matches!(face, Side::E | Side::W);
    let along = |s: Point| if horizontal { s.x } else { s.y };
    let across = |s: Point| if horizontal { s.y } else { s.x };
    let length = sizes.iter().copied().map(along).fold(0., f64::max);
    let count = n - 1 - usize::from(stem.is_some());
    let pitch = if horizontal && count >= 3 && o.explore_candidates {
        let heights = sizes
            .iter()
            .zip(&leaves)
            .enumerate()
            .filter_map(|(i, (size, &leaf))| {
                (leaf && stem.is_none_or(|(id, _)| i != id)).then_some(size.y)
            });
        branch_pitch(o, heights, captions.y, spacing)
    } else {
        let width = sizes.iter().copied().map(across).fold(0., f64::max);
        width + (across(captions) + o.margin).max(4. * o.margin) * spacing
    };
    let port_run = crate::labels::port_caption_run(scene, hub, o, horizontal);
    let gap = (along(sizes[root]) + length) * 0.5
        + (port_run + branch_gap(o, count, along(captions))) * spacing;
    let (nx, ny) = face.normal();
    let mut rects = Vec::with_capacity(n);
    let mut row = 0;
    for (i, &size) in sizes.iter().enumerate() {
        let (d, t) = if i == root {
            (0., 0.)
        } else if stem.is_some_and(|(id, _)| id == i) {
            (-gap, 0.)
        } else {
            row += 1;
            (gap, (row as f64 - (count + 1) as f64 * 0.5) * pitch)
        };
        let (x, y) = if horizontal { (d * nx, t) } else { (t, d * ny) };
        rects.push(Rect::new(x, y, size.x, size.y));
    }
    Some(Placement {
        rects,
        sides: Some(sides),
        search_states: 1,
        branches: true,
        comparison: Comparison::None,
    })
}

/// Each peer talks to a pair of ordered ports on opposing faces of
/// one hub. Matching orders permit nested, crossing-free turns. Divide
/// the return paths above and below the column of matching peers.
fn paired_ports(
    scene: &SceneGraph,
    sizes: &[Point],
    root: usize,
    o: &LayoutOptions,
    spacing: f64,
) -> Option<Placement> {
    let mut offsets = vec![[None; 2]; sizes.len()];
    let mut sides = Vec::new();
    let mut pitch = 0_f64;
    let mut corridor = 0_f64;
    for e in &scene.edges {
        let (hub, peer) = if e.source.node == scene.nodes[root].id {
            (&e.source, &e.target)
        } else {
            (&e.target, &e.source)
        };
        let PortConstraint::FixedRatio { side, ratio } = hub.constraint else {
            return None;
        };
        if !matches!(side, Side::W | Side::E)
            || peer.port.is_some()
            || peer.constraint != PortConstraint::Free
        {
            return None;
        }
        let i = scene.index(&peer.node)?;
        offsets[i][usize::from(side == Side::E)] = Some(ratio);
        let peer_side = if side == Side::W { Side::E } else { Side::W };
        sides.push(Some(if e.source.node == scene.nodes[root].id {
            (side, peer_side)
        } else {
            (peer_side, side)
        }));
        let text = connection_text(scene, e);
        if side == Side::W {
            pitch = pitch.max(text_height(&text) + 2. * o.margin);
            corridor = corridor
                .max(text_width(&text) + crate::labels::port_caption_run(scene, hub, o, true));
        }
    }
    let mut rows = Vec::new();
    for (i, [left, right]) in offsets.into_iter().enumerate() {
        if i != root {
            rows.push((left?, right?, i));
        }
    }
    rows.stable_sort_by(|a, b| a.0.total_cmp(&b.0));
    if rows
        .windows(2)
        .any(|w| w[0].0 >= w[1].0 || w[0].1 >= w[1].1)
    {
        return None;
    }
    let mut rects: Vec<_> = sizes.iter().map(|s| Rect::new(0., 0., s.x, s.y)).collect();
    // Keep the peers in port order, opposite the west face. Leave room
    // for a separate bank of doglegs between the edge and port captions.
    let gap = corridor + rows.len() as f64 * o.lane_spacing.max(12.) + 2. * o.stub + 2. * o.margin;
    let right = -0.5 * sizes[root].x - gap * spacing;
    let mut next = 0.;
    for &(_, _, i) in &rows {
        rects[i].x = right - sizes[i].x * 0.5;
        rects[i].y = next + 0.5 * sizes[i].y;
        next += sizes[i].y.max(pitch) + 3. * o.margin * spacing;
    }
    let mid = (rects[rows.last()?.2].bottom() + rects[rows[0].2].top()) * 0.5;
    for &(slot, _, i) in &rows {
        rects[i].y -= mid;
        let alignment = (slot - 0.5) * sizes[root].y;
        if (rects[i].y - alignment).abs() <= o.stub {
            rects[i].y = alignment;
        }
    }
    Some(Placement {
        rects,
        sides: Some(sides),
        search_states: 1,
        branches: true,
        comparison: Comparison::None,
    })
}

/// A single tall decision only needs room beside its actual neighbors.
/// Use the largest adjacent pair to set one rhythm for the whole column.
pub(crate) fn branch_pitch(
    o: &LayoutOptions,
    heights: impl Iterator<Item = f64>,
    caption: f64,
    spacing: f64,
) -> f64 {
    let heights: Vec<_> = heights.collect();
    if !o.explore_candidates {
        let h = heights.into_iter().fold(0., f64::max);
        return h + (caption + o.margin).max(4. * o.margin) * spacing;
    }
    let h = heights
        .windows(2)
        .map(|p| (p[0] + p[1]) / 2.)
        .fold(0., f64::max);
    // An above-line caption can share the top half of its leaf's row.
    // Keep at least three margins between evenly spaced silhouettes.
    let shared = heights.into_iter().fold(f64::INFINITY, f64::min) / 2.;
    let gutter = (10. * o.margin - h).clamp(3. * o.margin, 4. * o.margin);
    h + (caption + o.margin - shared).max(gutter) * spacing
}

/// A fan needs one elbow per lane, followed by a single caption column.
pub(crate) fn branch_gap(o: &LayoutOptions, count: usize, caption: f64) -> f64 {
    let lanes = count.div_ceil(2) as f64 * o.lane_spacing.max(1.);
    // The straight run at the leaf already contains its end stub.
    let label = caption + 2. * crate::labels::CAPTION_PADDING + 3. * o.margin;
    let clear = o.stub + (4. * o.margin).max(3. * o.lane_spacing);
    o.stub + lanes + label.max(clear)
}

impl<'a> Graph<'a> {
    fn new(
        sizes: &'a [Point],
        options: &'a LayoutOptions,
        spacing: f64,
        edges: Vec<(usize, usize, Point)>,
    ) -> Self {
        let mut children = vec![Vec::new(); sizes.len()];
        let mut parents = vec![Vec::new(); sizes.len()];
        for &(a, b, _) in &edges {
            children[a].push(b);
            parents[b].push(a);
        }
        Self {
            sizes,
            options,
            spacing,
            aligned_row: None,
            children,
            parents,
            edges,
        }
    }

    /// Edges are stored in scene order. Only a terminal neighbor can
    /// move its facing port without disturbing a second connection.
    pub fn junction_and_leaf(&self, edge: usize) -> Option<(usize, usize)> {
        let (a, b, _) = self.edges[edge];
        let degree = |i: usize| self.children[i].len() + self.parents[i].len();
        match (degree(a), degree(b)) {
            (3.., 1) => Some((a, b)),
            (1, 3..) => Some((b, a)),
            _ => None,
        }
    }

    /// One entry, one exit and at least two splits and joins. Repeated
    /// arrows to the same neighbor count as a single branch.
    pub fn coupled_branches(&self) -> bool {
        [&self.parents, &self.children].iter().all(|links| {
            links.iter().filter(|v| v.is_empty()).count() == 1
                && links
                    .iter()
                    .filter(|v| v.windows(2).any(|p| p[0] != p[1]))
                    .nth(1)
                    .is_some()
        })
    }

    /// A saved gesture pins all centers. Reconstruct the routing hints for
    /// small edits to a recognized arrangement, keeping the saved centers.
    pub fn nearby(&self, scene: &SceneGraph, rects: &[Rect]) -> Option<Placement> {
        let seed = self.arrange(scene)?;
        let dx = rects[0].x - seed.rects[0].x;
        let dy = rects[0].y - seed.rects[0].y;
        let tolerance = self.options.stub + self.options.margin;
        seed.rects
            .iter()
            .zip(rects)
            .all(|(a, b)| a.center().offset(dx, dy).distance(b.center()) <= tolerance)
            .then_some(seed)
    }

    pub fn arrange(&self, scene: &SceneGraph) -> Option<Placement> {
        if let Some(row) = &self.aligned_row {
            return self.aligned_path(row);
        }
        let n = self.sizes.len();
        let m = self.edges.len();
        if m == 0 {
            let mut out = self.blank();
            self.place_singles(&mut out.rects, &(0..n).collect::<Vec<_>>(), None);
            return Some(out);
        }
        if m + 1 < n
            && let Some(rows) = self.independent_paths()
        {
            return Some(rows);
        }
        let groups = crate::topology::weak_components(scene);
        if groups.len() == 1 {
            return self.structured();
        }
        self.independent_groups(groups)
    }

    /// A separate process or legend should never turn a ring into a
    /// single long rank. Keep each recognized arrangement intact and
    /// restore the original edge indices before global port assignment.
    fn independent_groups(&self, mut groups: Vec<Vec<usize>>) -> Option<Placement> {
        let mut out = self.blank();
        let mut hints = vec![None; self.edges.len()];
        let mut singles = Vec::new();
        let mut at = vec![(0, 0); self.sizes.len()];
        let mut links = vec![Vec::new(); groups.len()];
        groups.stable_sort_by_key(|g| std::cmp::Reverse(g.len()));
        for (k, group) in groups.iter_mut().enumerate() {
            group.stable_sort_by(Ord::cmp);
            for (i, &node) in group.iter().enumerate() {
                at[node] = (k, i);
            }
        }
        for (i, &(a, _, _)) in self.edges.iter().enumerate() {
            links[at[a].0].push(i);
        }
        let gap = self.edge_gap(2. * self.options.stub);
        let mut bounds: Option<Rect> = None;
        let mut options = self.options.clone();
        for (group, links) in groups.iter().zip(links) {
            if links.is_empty() {
                singles.push(group[0]);
                continue;
            }
            if group.len() == 1 {
                return None;
            }
            let sizes: Vec<_> = group.iter().map(|&i| self.sizes[i]).collect();
            let edges = links
                .iter()
                .map(|&i| {
                    let (a, b, text) = self.edges[i];
                    (at[a].1, at[b].1, text)
                })
                .collect();
            let g = Graph::new(&sizes, &options, self.spacing, edges);
            let part = if group.len() == 3 && links.len() == 3 {
                g.ring().or_else(|| g.structured())
            } else if group.len() > 6 && links.len() + 1 == group.len() {
                g.structured().or_else(|| g.pipeline())
            } else {
                g.structured().or_else(|| g.independent_paths())
            }?;
            options.shape_budget = options.shape_budget.checked_sub(part.search_states)?;
            out.search_states += part.search_states;
            out.branches |= part.branches;
            if let Some(sides) = part.sides {
                for (&i, side) in links.iter().zip(sides) {
                    hints[i] = side;
                }
            }
            let block = part.rects.iter().copied().reduce(Rect::union)?;
            let (dx, dy) = if let Some(b) = bounds {
                let across = self.extent_cost(b.w + gap + block.w, b.h.max(block.h));
                let below = self.extent_cost(b.w.max(block.w), b.h + gap + block.h);
                if across < below {
                    (b.right() + gap - block.left(), b.y - block.y)
                } else {
                    (b.x - block.x, b.bottom() + gap - block.top())
                }
            } else {
                (0., 0.)
            };
            for (&i, mut r) in group.iter().zip(part.rects) {
                r.x += dx;
                r.y += dy;
                out.rects[i] = r;
                bounds = Some(bounds.map_or(r, |b| b.union(r)));
            }
        }
        out.sides = Some(hints);
        self.place_singles(&mut out.rects, &singles, bounds);
        Some(out)
    }

    fn structured(&self) -> Option<Placement> {
        let n = self.sizes.len();
        let m = self.edges.len();
        if m + 1 == n
            && let Some(tree) = self.fan_columns(false).or_else(|| self.tree())
        {
            return Some(tree);
        }
        if n >= 5
            && m > n
            && m <= 2 * (n - 2)
            && let Some(mesh) = self.two_hubs()
        {
            return Some(mesh);
        }
        if m >= n
            && n >= 4
            && let Some(rows) = self.pipeline()
        {
            return Some(rows);
        }
        if m >= n
            && n >= 4
            && let Some(ring) = self.ring()
        {
            return Some(ring);
        }
        if m > n
            && n >= 6
            && let Some(grid) = self.grid()
        {
            return Some(grid);
        }
        self.stages(true).or_else(|| self.feedback_stages(false))
    }

    fn blank(&self) -> Placement {
        Placement {
            rects: self
                .sizes
                .iter()
                .map(|s| Rect::new(0., 0., s.x, s.y))
                .collect(),
            sides: None,
            search_states: 0,
            branches: false,
            comparison: Comparison::None,
        }
    }

    fn extent_cost(&self, w: f64, h: f64) -> f64 {
        // Minimize limiting viewport dimension, with area breaking near ties.
        let extent = if self.options.viewport.is_some() {
            self.options
                .page_extent(crate::render::export_frame(Rect::new(0., 0., w, h)))
        } else {
            (w / self.options.target_aspect_ratio).max(h)
        };
        extent + 0.06 * (w * h).sqrt()
    }

    fn place_singles(&self, rects: &mut [Rect], singles: &[usize], bounds: Option<Rect>) {
        let n = singles.len();
        let gap = (4. * self.options.margin).max(32.) * self.spacing;
        let w = singles.iter().map(|&i| rects[i].w).fold(0., f64::max) + gap;
        let h = singles.iter().map(|&i| rects[i].h).fold(0., f64::max) + gap;
        let mut best = f64::INFINITY;
        let mut cols = 1;
        let mut origin = Point::default();
        for k in 1..=n {
            let (x, y) = (k as f64 * w, n.div_ceil(k) as f64 * h);
            let mut consider = |cost: f64, cx: f64, cy: f64| {
                if cost < best {
                    best = cost;
                    cols = k;
                    origin = Point::new(cx - (x - w) * 0.5, cy - (y - h) * 0.5);
                }
            };
            if let Some(b) = bounds {
                // Keep a wider gutter between disconnected components.
                consider(
                    self.extent_cost(b.w + gap + x, b.h.max(y - gap)),
                    b.right() + 1.5 * gap + x * 0.5,
                    b.y,
                );
                consider(
                    self.extent_cost(b.w.max(x - gap), b.h + gap + y),
                    b.x,
                    b.bottom() + 1.5 * gap + y * 0.5,
                );
            } else {
                consider(self.extent_cost(x, y), (x - w) * 0.5, (y - h) * 0.5);
            }
        }
        for (i, &id) in singles.iter().enumerate() {
            let row_len = cols.min(n - i / cols * cols);
            rects[id].x = origin.x + ((i % cols) as f64 + (cols - row_len) as f64 * 0.5) * w;
            rects[id].y = origin.y + (i / cols) as f64 * h;
        }
    }

    /// Two hubs sharing at least three neighbors have a planar drawing
    /// with all neighbors in a single column, including private leaves.
    /// Only the hubs can have degree above two. Keep a single edge per
    /// face on the middle column so every arm can turn independently.
    fn two_hubs(&self) -> Option<Placement> {
        let n = self.sizes.len();
        let mut hubs = (0..n).filter(|&i| self.children[i].len() + self.parents[i].len() > 2);
        let (left, right) = (hubs.next()?, hubs.next()?);
        if hubs.next().is_some() {
            return None;
        }
        // If one hub dispatches and the other collects, read left to right
        // even when the collector was declared first.
        let (left, right) = if self.children[left].len() < self.children[right].len() {
            (right, left)
        } else {
            (left, right)
        };
        let mut mask = vec![0u8; n];
        let mut widths = [0_f64; 2];
        let mut label_h = 0_f64;
        for &(a, b, size) in &self.edges {
            let (hub, peer) = if a == left || a == right {
                (a, b)
            } else {
                (b, a)
            };
            if peer == left || peer == right || (hub != left && hub != right) {
                return None;
            }
            let wing = usize::from(hub == right);
            if mask[peer] & (1 << wing) != 0 {
                return None;
            }
            mask[peer] |= 1 << wing;
            widths[wing] = widths[wing].max(size.x);
            label_h = label_h.max(size.y);
        }
        // A source feeding the dispatcher (or a sink after the collector)
        // belongs on the trunk. Treat it as a separate stage when every
        // edge agrees on the direction of flow.
        if mask.iter().any(|&m| m == 1 || m == 2)
            && let Some(stages) = self.stages(true)
        {
            return Some(stages);
        }
        let mut out = self.blank();
        let neighbors: Vec<_> = (0..n).filter(|&i| i != left && i != right).collect();
        let o = self.options;
        let w = neighbors
            .iter()
            .map(|&i| self.sizes[i].x)
            .fold(0., f64::max);
        let rows = neighbors.len();
        let bundle = rows >= 6;
        let dx = |label: f64| {
            let gap = if bundle {
                branch_gap(o, rows, label)
            } else {
                (label + 4. * o.margin).max(4. * o.stub)
            };
            0.5 * w + gap * self.spacing
        };
        out.rects[left].x = -dx(widths[0]) - self.sizes[left].x * 0.5;
        out.rects[right].x = dx(widths[1]) + self.sizes[right].x * 0.5;

        // Grow each arm out from the middle, using the actual height of
        // each neighbor. Only the innermost turn has to clear both hubs.
        let middle = rows / 2;
        // When all connectors meet a horizontal face, no vertical
        // stubs occupy the spaces between adjacent siblings.
        let gap = if bundle {
            (2. * o.margin + o.lane_spacing).min(2. * o.stub)
        } else {
            2. * o.stub
        } * self.spacing;
        let caption = (label_h + 2. * o.margin) * self.spacing;
        let reach = if bundle {
            0.
        } else {
            self.sizes[left].y.max(self.sizes[right].y) * 0.5 + (o.stub + 4.) * self.spacing
        };
        for above in [true, false] {
            let mut distance = 0.;
            let mut half = if rows % 2 == 1 {
                self.sizes[neighbors[middle]].y * 0.5
            } else {
                -gap * 0.5
            };
            for k in 0..middle {
                let row = if above {
                    middle - 1 - k
                } else {
                    rows - middle + k
                };
                let r = &mut out.rects[neighbors[row]];
                let pitch = if k == 0 && rows % 2 == 0 {
                    caption * 0.5
                } else {
                    caption
                };
                distance = (distance + (half + gap + r.h * 0.5).max(pitch)).max(reach);
                r.y = if above { -distance } else { distance };
                half = r.h * 0.5;
            }
        }
        let side = |i, j: usize| {
            if i != left && i != right {
                if j == left { Side::W } else { Side::E }
            } else if !bundle && out.rects[j].y < -1e-6 {
                Side::N
            } else if !bundle && out.rects[j].y > 1e-6 {
                Side::S
            } else if i == left {
                Side::E
            } else {
                Side::W
            }
        };
        out.sides = Some(
            self.edges
                .iter()
                .map(|&(a, b, _)| Some((side(a, b), side(b, a))))
                .collect(),
        );
        out.branches = true;
        Some(out)
    }

    /// Preserve a single reading direction for ordinary fans. Once the
    /// sibling column exceeds the viewing height at normal reading size,
    /// put a second bank of leaves on the far side of the same hub.
    /// The initial estimate uses the largest leaf and caption. On a
    /// borderline page, allow the other choice to compete after routing.
    fn fan_columns(&self, alternate: bool) -> Option<Placement> {
        let n = self.sizes.len();
        let count = n - 1;
        if self.edges.len() < count || count < 5 {
            return None;
        }
        let o = self.options;
        // The one-column alternative can have a second arrow on a row,
        // including a reply. Count rows and physical lanes separately.
        let repeated = self.edges.len() > count;
        let hub = (0..n).find(|&i| {
            if repeated {
                self.edges.iter().all(|&(a, b, _)| (a == i) != (b == i))
            } else {
                self.children[i].len() == count || self.parents[i].len() == count
            }
        })?;
        if !(0..n).all(|i| {
            i == hub || (1..=2).contains(&(self.parents[i].len() + self.children[i].len()))
        }) {
            return None;
        }
        let leaves: Vec<_> = (0..n).filter(|&i| i != hub).collect();
        let w = leaves.iter().map(|&i| self.sizes[i].x).fold(0., f64::max);
        let h = leaves.iter().map(|&i| self.sizes[i].y).fold(0., f64::max);
        let label_w = self.edges.iter().map(|e| e.2.x).fold(0., f64::max);
        let label_h = self.edges.iter().map(|e| e.2.y).fold(0., f64::max);
        let step = branch_pitch(
            o,
            leaves.iter().map(|&i| self.sizes[i].y),
            label_h,
            self.spacing,
        );
        let tall = h + step * (count - 1) as f64;
        let rows = count.div_ceil(2);
        let across = w + branch_gap(o, rows, label_w) * self.spacing;
        let split = count > 8
            && tall >= 640.
            && self.extent_cost(
                self.sizes[hub].x + 2. * across,
                h + step * (rows - 1) as f64,
            ) < self.extent_cost(
                self.sizes[hub].x + w + branch_gap(o, count, label_w) * self.spacing,
                tall,
            );
        if !split && !alternate {
            return None;
        }
        let two_columns = !repeated && split != alternate;
        let rows = if two_columns { rows } else { count };
        let lanes = if repeated { self.edges.len() } else { rows };
        let gap = branch_gap(o, lanes, label_w) * self.spacing;
        let step = if repeated {
            step.max(2. * label_h + o.port_spacing + 4. * o.margin)
        } else {
            step
        };
        let mut out = self.blank();
        out.search_states = usize::from(alternate);
        let dx = (self.sizes[hub].x + w) * 0.5 + gap;
        for (bank, group) in leaves.chunks(rows).enumerate() {
            let left = if two_columns {
                bank == 0
            } else {
                self.parents[hub].len() == self.edges.len()
            };
            for (row, &i) in group.iter().enumerate() {
                out.rects[i].x = if left { -dx } else { dx };
                out.rects[i].y = (row as f64 - (group.len() - 1) as f64 * 0.5) * step;
            }
        }
        out.sides = Some(
            self.edges
                .iter()
                .map(|&(a, b, _)| {
                    Some(if out.rects[a].x < out.rects[b].x {
                        (Side::E, Side::W)
                    } else {
                        (Side::W, Side::E)
                    })
                })
                .collect(),
        );
        out.branches = true;
        Some(out)
    }

    /// A pipeline moving along the perimeter of a rectangle has one
    /// straight connection per edge, including the return to the first
    /// node. Balance opposite sides and try both ways to place an odd step.
    fn ring(&self) -> Option<Placement> {
        let n = self.sizes.len();
        // With a common hub the remaining nodes may form a path or a
        // cycle. Missing spokes and an open rim leave channels unused,
        // so the same order still separates the routes. A hub of degree
        // four or more is unique since rim vertices have degree <= 3.
        let degree = |i: usize| self.children[i].len() + self.parents[i].len();
        let mut hub = n;
        let mut start = 0;
        let mut open = false;
        if n >= 5 && self.edges.len() >= n + 2 && self.edges.iter().all(|&(a, b, _)| a != b) {
            hub = (0..n).find(|&i| degree(i) >= 4)?;
            // With only one or two excess links, the compact pass can
            // often straighten every branch by moving the junction.
            if degree(hub) < 6 && degree(hub) < n - 1 && n <= 13 {
                return None;
            }
            let mut used = vec![false; n];
            for &i in self.children[hub].iter().chain(&self.parents[hub]) {
                if std::mem::replace(&mut used[i], true) {
                    return None;
                }
            }
            open = self.edges.len() - degree(hub) == n - 2;
            start = if open {
                (0..n).find(|&i| i != hub && degree(i) == 1 + usize::from(used[i]))?
            } else {
                self.edges
                    .iter()
                    .find(|&&(a, b, _)| a != hub && b != hub)?
                    .0
            };
        }
        // Alternating sources and sinks (e.g. two frontends each using
        // both backends) also form a perimeter. A mixture of through
        // nodes and splits belongs to the stage planner instead.
        let mut order = Vec::with_capacity(n);
        let mut next = vec![None; n];
        let mut alternating = None;
        let (mut prev, mut i) = (n, start);
        for _ in 0..n - usize::from(hub != n) {
            if i == n || next[i].is_some() {
                return None;
            }
            let mut neighbors = self.children[i]
                .iter()
                .chain(&self.parents[i])
                .copied()
                .filter(|&j| j != i && j != hub);
            let (a, b) = (neighbors.next()?, neighbors.next().unwrap_or(n));
            if neighbors.next().is_some() || a == b || (b == n && !open) {
                return None;
            }
            let turn = self.children[i].contains(&a) == self.children[i].contains(&b);
            if hub == n && *alternating.get_or_insert(turn) != turn {
                return None;
            }
            let j = if a == prev { b } else { a };
            order.push(i);
            next[i] = Some(j);
            (prev, i) = (i, j);
        }
        let end = if open { n } else { start };
        if i != end {
            return None;
        }
        if hub != n {
            // Put actual spokes on the center axes. The missing arc of
            // an open rim can land anywhere without changing its order.
            let len = order.len();
            if degree(hub) < len {
                let offset = (0..len).min_by_key(|&k| {
                    let empty = |i| {
                        let j: usize = order[(k + i) % len];
                        usize::from(
                            !self.children[j].contains(&hub) && !self.parents[j].contains(&hub),
                        )
                    };
                    2 * (empty(0) + empty(len / 2)) + empty(len / 4) + empty(len * 3 / 4)
                })?;
                order.rotate_left(offset);
            }
            return Some(self.wheel(&order, hub));
        }
        let mut required = vec![Point::default(); n];
        for &(a, b, label) in &self.edges {
            if a == b {
                continue;
            }
            let from = if next[a] == Some(b) { a } else { b };
            required[from] = Point::new(
                (self.sizes[a].x + self.sizes[b].x) * 0.5 + self.edge_gap(label.x),
                (self.sizes[a].y + self.sizes[b].y) * 0.5 + self.edge_gap(label.y),
            );
        }
        let max_size = self.sizes.iter().fold(Point::default(), |m, s| {
            Point::new(m.x.max(s.x), m.y.max(s.y))
        });
        if n == 3 {
            // One empty corner is enough to turn the return connector.
            let (a, b, c) = (order[0], order[1], order[2]);
            let mut out = self.blank();
            out.rects[b].x = required[a].x.max(required[c].x);
            out.rects[c].x = out.rects[b].x;
            out.rects[c].y = required[b].y.max(required[c].y);
            let mut hints = self.facing(&out.rects);
            hints[self.edges.iter().position(|&(from, _, _)| from == c)?] =
                Some((Side::W, Side::S));
            out.sides = Some(hints);
            return Some(out);
        }
        let mut states = 0;
        let mut best = None;
        for horizontal in 2..=n - 2 {
            if n.is_multiple_of(2) && horizontal % 2 == 1 {
                continue;
            }
            if states >= self.options.shape_budget {
                break;
            }
            states += 1;
            let vertical = n - horizontal;
            let lengths = [
                horizontal.div_ceil(2),
                vertical.div_ceil(2),
                horizontal / 2,
                vertical / 2,
            ];
            let mut sides: [Vec<f64>; 4] = Default::default();
            let mut start = 0;
            for (j, &count) in lengths.iter().enumerate() {
                for &node in &order[start..start + count] {
                    let step = required[node];
                    sides[j].push(if j % 2 == 0 { step.x } else { step.y });
                }
                start += count;
            }
            let w = match_sides(&mut sides, 0, max_size.x + self.edge_gap(0.));
            let h = match_sides(&mut sides, 1, max_size.y + self.edge_gap(0.));
            let score = self.extent_cost(w + max_size.x, h + max_size.y);
            if best.as_ref().is_none_or(|&(cost, _)| score < cost) {
                best = Some((score, sides));
            }
        }
        let (_, sides) = best?;
        let mut out = self.blank();
        let mut cursor = Point::default();
        let mut path = order.into_iter();
        for (i, steps) in sides.iter().enumerate() {
            for &step in steps {
                let r = &mut out.rects[path.next()?];
                r.x = cursor.x;
                r.y = cursor.y;
                match i {
                    0 => cursor.x += step,
                    1 => cursor.y += step,
                    2 => cursor.x -= step,
                    _ => cursor.y -= step,
                }
            }
        }
        out.search_states = states;
        let mut hints = self.facing(&out.rects);
        let h: f64 = sides[1].iter().sum();
        for (index, &(a, b, _)) in self.edges.iter().enumerate() {
            if a == b {
                let r = out.rects[a];
                let exterior = if r.y.abs() < 1e-5 {
                    Side::N
                } else if (r.y - h).abs() < 1e-5 {
                    Side::S
                } else if r.x.abs() < 1e-5 {
                    Side::W
                } else {
                    Side::E
                };
                hints[index] = Some((exterior, exterior));
            }
        }
        out.sides = Some(hints);
        Some(out)
    }

    /// Center the hub between two opposing columns of spokes. Each
    /// column follows the cycle in order, so its spokes can be routed
    /// without intersections. Keep the top and bottom spokes vertical.
    fn wheel(&self, order: &[usize], hub: usize) -> Placement {
        let mut out = self.blank();
        let mid = order.len() / 2;
        let gaps = (order.len().div_ceil(2) - 2).max(2);
        // Work in fractions of the column height. Reserve space for
        // neighbors, even across the missing link in an open rim.
        out.rects[order[0]].y = -1.;
        out.rects[order[mid]].y = 1.;
        let mut dy = (0.5
            * (self.sizes[order[0]].y.max(self.sizes[order[mid]].y) + self.sizes[hub].y))
            + self.edge_gap(0.);
        for (column, sign) in [(&order[1..mid], 1.), (&order[mid + 1..], -1.)] {
            for (k, &i) in column.iter().enumerate() {
                out.rects[i].x = sign;
                if column.len() > 1 {
                    out.rects[i].y = sign * (2. * k as f64 / (column.len() - 1) as f64 - 1.);
                }
                if k > 0 {
                    let height = (self.sizes[i].y + self.sizes[column[k - 1]].y) * 0.5;
                    dy = dy.max((height + self.edge_gap(0.)) * (column.len() - 1) as f64 * 0.5);
                }
            }
        }
        let face = |i: usize, j: usize| {
            let (r, t) = (out.rects[i], out.rects[j]);
            // A single side neighbor joins the top and bottom at elbows.
            if r.x == t.x || (r.x != 0. && r.y != t.y && i != hub && j != hub) {
                if r.y < t.y { Side::S } else { Side::N }
            } else if r.x < t.x {
                Side::E
            } else {
                Side::W
            }
        };
        let mut dx = 0_f64;
        let mut hints = Vec::with_capacity(self.edges.len());
        for &(a, b, label) in &self.edges {
            let (u, v) = (out.rects[a], out.rects[b]);
            if u.x != v.x {
                let gap = if a == hub || b == hub {
                    branch_gap(self.options, gaps + 1, label.x) * self.spacing
                } else {
                    self.edge_gap(label.x)
                };
                dx = dx.max(0.5 * (u.w + v.w) + gap);
            } else {
                dy = dy.max((0.5 * (u.h + v.h) + self.edge_gap(label.y)) / (u.y - v.y).abs());
            }
            hints.push(Some((face(a, b), face(b, a))));
        }
        for r in &mut out.rects {
            r.x *= dx;
            r.y *= dy;
        }
        out.sides = Some(hints);
        // Route the spokes together so that all turns stay close to
        // the hub and leave a clear caption column beside the rim.
        out.branches = order.len() >= 6;
        out
    }

    /// Recognize a directed Cartesian product of two paths. The outside
    /// paths have just one predecessor. Each interior cell must be the
    /// unique common successor of its two neighbors, and all edges must
    /// be accounted for. A shortcut or diagonal invalidates this placement.
    fn grid(&self) -> Option<Placement> {
        let n = self.sizes.len();
        if self
            .parents
            .iter()
            .chain(&self.children)
            .any(|a| a.len() > 2)
        {
            return None;
        }
        let root = self.parents.iter().position(Vec::is_empty)?;
        let &[first, second] = self.children[root].as_slice() else {
            return None;
        };
        let boundary = |mut p: usize| {
            let mut chain = vec![root];
            while self.parents[p].len() == 1 {
                chain.push(p);
                let Some(&child) = self.children[p]
                    .iter()
                    .find(|&&i| self.parents[i].len() == 1)
                else {
                    break;
                };
                p = child;
            }
            chain
        };
        let (mut top, mut left) = (boundary(first), boundary(second));
        if top.len() < left.len() {
            std::mem::swap(&mut top, &mut left);
        }
        let (cols, rows) = (top.len(), left.len());
        if rows < 2 || cols.checked_mul(rows)? != n || self.edges.len() != 2 * n - cols - rows {
            return None;
        }
        let mut cell = vec![usize::MAX; n];
        let mut nodes = vec![root; n];
        for k in 0..n {
            let (row, col) = (k / cols, k % cols);
            let v = if row == 0 {
                top[col]
            } else if col == 0 {
                left[row]
            } else {
                let above = &self.children[nodes[k - cols]];
                let mut shared = self.children[nodes[k - 1]]
                    .iter()
                    .filter(|v| above.contains(v));
                let v = *shared.next()?;
                if shared.next().is_some() {
                    return None;
                }
                v
            };
            if cell[v] != usize::MAX {
                return None;
            }
            cell[v] = k;
            nodes[k] = v;
        }
        for &(a, b, _) in &self.edges {
            let (p, q) = (cell[a], cell[b]);
            if !(q == p + cols || (q == p + 1 && q / cols == p / cols)) {
                return None;
            }
        }
        // The longer path need not be the horizontal one. Price both
        // orientations in pixels, including the actual edge text on each
        // axis. On a close tie retain the left-to-right reading order.
        let place = |transpose: bool| {
            let coordinates = |k: usize| {
                let (x, y) = (k % cols, k / cols);
                if transpose { (y, x) } else { (x, y) }
            };
            let (nx, ny) = coordinates(n - 1);
            let mut widths = vec![0_f64; nx + 1];
            let mut heights = vec![0_f64; ny + 1];
            for (i, &k) in cell.iter().enumerate() {
                let (x, y) = coordinates(k);
                widths[x] = widths[x].max(self.sizes[i].x);
                heights[y] = heights[y].max(self.sizes[i].y);
            }
            let mut dx = vec![0_f64; nx];
            let mut dy = vec![0_f64; ny];
            for &(a, b, text) in &self.edges {
                let (x, y) = coordinates(cell[a]);
                if x != coordinates(cell[b]).0 {
                    dx[x] = dx[x].max(self.edge_gap(text.x));
                } else {
                    dy[y] = dy[y].max(self.edge_gap(text.y));
                }
            }
            let xs = rank_centers(&widths, &dx);
            let ys = rank_centers(&heights, &dy);
            let cost = self.extent_cost(
                xs[nx] + (widths[0] + widths[nx]) * 0.5,
                ys[ny] + (heights[0] + heights[ny]) * 0.5,
            );
            let mut out = self.blank();
            for (i, r) in out.rects.iter_mut().enumerate() {
                let (x, y) = coordinates(cell[i]);
                r.x = xs[x];
                r.y = ys[y];
            }
            (cost, out)
        };
        let (a, across) = place(false);
        let (b, down) = place(true);
        let mut out = if b * 1.05 < a { down } else { across };
        out.sides = Some(self.facing(&out.rects));
        Some(out)
    }

    fn edge_gap(&self, label: f64) -> f64 {
        let o = self.options;
        ((2. * o.stub + 2. * o.margin)
            .max(label + 4. * o.margin)
            .max(56.))
            * self.spacing
    }

    fn facing(&self, rects: &[Rect]) -> SideHints {
        self.edges
            .iter()
            .map(|&(a, b, _)| {
                let (u, v) = (rects[a], rects[b]);
                Some(if (u.y - v.y).abs() < 1e-6 {
                    if u.x < v.x {
                        (Side::E, Side::W)
                    } else {
                        (Side::W, Side::E)
                    }
                } else if u.y < v.y {
                    (Side::S, Side::N)
                } else {
                    (Side::N, Side::S)
                })
            })
            .collect()
    }

    /// A return arrow need not scatter the workers on either side.
    /// Verify both banks and the entire forward path before giving
    /// feedback its own lane above the branches.
    fn feedback_stages(&self, transfer_only: bool) -> Option<Placement> {
        let mut returns = Vec::new();
        for (i, &(collector, dispatcher, _)) in self.edges.iter().enumerate() {
            let workers = &self.children[dispatcher];
            let parallel = workers.len() >= 2
                && self.parents[collector].len() == workers.len()
                && workers.iter().all(|&worker| {
                    self.parents[worker] == [dispatcher] && self.children[worker] == [collector]
                });
            let transfer = self.edges.len() == self.sizes.len()
                && workers.len() == 1
                && self.parents[collector].len() == 1
                && self.parents[dispatcher].len() >= 3
                && self.children[collector].len() >= 3
                && self.parents[dispatcher]
                    .iter()
                    .all(|&j| j == collector || self.parents[j].is_empty())
                && self.children[collector]
                    .iter()
                    .all(|&j| j == dispatcher || self.children[j].is_empty());
            if collector != dispatcher && (if transfer_only { transfer } else { parallel }) {
                returns.push(i);
            }
        }
        if returns.is_empty() {
            return None;
        }
        let mut forward = Graph {
            aligned_row: None,
            sizes: self.sizes,
            options: self.options,
            spacing: self.spacing,
            children: self.children.clone(),
            parents: self.parents.clone(),
            edges: Vec::with_capacity(self.edges.len() - returns.len()),
        };
        for (i, &(a, b, label)) in self.edges.iter().enumerate() {
            if returns.binary_search(&i).is_ok() {
                forward.children[a].retain(|&j| j != b);
                forward.parents[b].retain(|&j| j != a);
            } else {
                forward.edges.push((a, b, label));
            }
        }
        let mut out = if transfer_only {
            forward
                .branch_stages(StagePath::Down)
                .or_else(|| forward.stages(false))?
        } else {
            forward.stages(false)?
        };
        let hints = out.sides.as_mut()?;
        for i in returns {
            hints.insert(i, Some((Side::N, Side::N)));
        }
        Some(out)
    }

    // Two consecutive parallel stages can still have an unambiguous
    // branch order. A task shared by two dispatchers must sit between
    // their private tasks. Follow each such path from one end. Require
    // the intervals on the opposite bank to be nonoverlapping in this
    // order, so a cycle or a pair of interleaved returns falls back.
    fn order_branches(&self, left: &mut [usize], right: &mut [usize]) -> Option<()> {
        let n = self.sizes.len();
        let mut neighbors = vec![Vec::new(); n];
        for &child in right.iter() {
            match self.parents[child].as_slice() {
                [_] => {}
                &[a, b] if a != b => {
                    neighbors[a].push(b);
                    neighbors[b].push(a);
                }
                _ => return None,
            }
        }
        let mut rank = vec![usize::MAX; n];
        let mut k = 0;
        let starts = left.to_vec();
        for start in starts {
            if rank[start] != usize::MAX || neighbors[start].len() > 1 {
                continue;
            }
            let mut i = start;
            loop {
                left[k] = i;
                rank[i] = k;
                k += 1;
                let Some(&j) = neighbors[i].iter().find(|&&j| rank[j] == usize::MAX) else {
                    break;
                };
                i = j;
            }
        }
        if k < left.len() {
            return None;
        }
        let span = |&i: &usize| {
            let p = &self.parents[i];
            let a = rank[p[0]];
            let b = rank[*p.last().unwrap()];
            (a.min(b), a.max(b))
        };
        right.stable_sort_by_key(span);
        right
            .windows(2)
            .all(|pair| span(&pair[0]).1 <= span(&pair[1]).0)
            .then_some(())
    }

    /// One fork and one join with independent paths between them.
    /// Keep the author's branch order even when paths have different
    /// numbers of steps. Kahn's pass has already ruled out cycles.
    fn parallel_paths(&self, rank: &[usize], layers: &[Vec<usize>]) -> Option<Placement> {
        let fork = self.children.iter().position(|v| v.len() > 1)?;
        let join = self.parents.iter().position(|v| v.len() > 1)?;
        let arms = &self.children[fork];
        let count = arms.len();
        let n = self.sizes.len();
        // One source and sink, all other in- and out-degrees one
        // except for the fork's outputs and the join's inputs.
        if rank[join] <= rank[fork] + 2
            || self.parents[join].len() != count
            || self.edges.len() != n + count - 2
            || self.parents.iter().filter(|v| v.is_empty()).count() != 1
            || self.children.iter().filter(|v| v.is_empty()).count() != 1
            || arms.contains(&join)
        {
            return None;
        }
        let mut lane = vec![count; n];
        let mut depths = vec![0; count];
        for (k, &first) in arms.iter().enumerate() {
            let mut i = first;
            while i != join {
                lane[i] = k;
                depths[k] += 1;
                i = *self.children[i].first()?;
            }
        }
        let o = self.options;
        let draw = |vertical: bool| {
            let axes = |p: Point| if vertical { (p.y, p.x) } else { (p.x, p.y) };
            let mut breadth = vec![0_f64; count + 1];
            let mut length = vec![0_f64; layers.len()];
            let mut gaps = vec![0_f64; layers.len()];
            let mut cross_gap = 32_f64;
            for (i, &p) in self.sizes.iter().enumerate() {
                let (l, w) = axes(p);
                length[rank[i]] = length[rank[i]].max(l);
                breadth[lane[i]] = breadth[lane[i]].max(w);
            }
            for &(a, b, label) in &self.edges {
                let (l, w) = axes(label);
                let r = if b == join { rank[b] - 1 } else { rank[a] };
                let gap = if a == fork || b == join {
                    branch_gap(o, count, l) * self.spacing
                } else {
                    self.edge_gap(l)
                };
                gaps[r] = gaps[r].max(gap);
                if lane[a] != count || lane[b] != count {
                    cross_gap = cross_gap.max(if vertical {
                        3. * o.margin + w * 0.25
                    } else {
                        w + o.margin
                    });
                    let k = lane[a].min(lane[b]);
                    breadth[k] = breadth[k].max(w + o.margin);
                }
            }
            let main = rank_centers(&length, &gaps);
            let widths = &breadth[..count];
            let mut across = rank_centers(widths, &vec![cross_gap * self.spacing; count]);
            let mid = (across[count / 2] + across[(count - 1) / 2]) * 0.5;
            across.push(mid);
            let mut out = self.blank();
            for (i, r) in out.rects.iter_mut().enumerate() {
                let k = lane[i];
                let mut d = main[rank[i]];
                if k != count {
                    // A short path sits midway between its two junctions.
                    let last = rank[fork] + depths[k];
                    d += (main[rank[join] - 1] - main[last]) * 0.5;
                }
                if vertical {
                    r.y = d;
                    r.x = across[k];
                } else {
                    r.x = d;
                    r.y = across[k];
                }
            }
            let b = out.rects.iter().copied().reduce(Rect::union).unwrap();
            let hint = if vertical {
                (Side::S, Side::N)
            } else {
                (Side::E, Side::W)
            };
            out.sides = Some(vec![Some(hint); self.edges.len()]);
            out.branches = true;
            (self.extent_cost(b.w, b.h), out)
        };
        let (h, left) = draw(false);
        let (v, down) = draw(true);
        Some(if h < v { left } else { down })
    }

    /// For a pure star compare the other number of columns. Along a
    /// through path, collect all arrivals or departures on one face.
    pub fn grouped_arms(&self, scattered: bool, wide: bool) -> Option<Placement> {
        if (self.edges.len() + 1 == self.sizes.len() || wide)
            && let Some(star) = self.fan_columns(true)
        {
            return Some(star);
        }
        let mut p = if self.edges.len() == self.sizes.len()
            && let Some(cyclic) = self.feedback_stages(true)
        {
            cyclic
        } else if (wide || scattered)
            && self.edges.len() + 1 == self.sizes.len()
            && self.parents.iter().any(|v| v.len() > 1)
            && self.children.iter().any(|v| v.len() > 1)
            && let Some(transfer) = self.branch_stages(StagePath::Down)
        {
            transfer
        } else if scattered {
            self.branch_stages(StagePath::Across)?
        } else {
            return None;
        };
        p.search_states = 1;
        Some(p)
    }

    fn stages(&self, allow_fold: bool) -> Option<Placement> {
        if !self.parents.iter().any(|p| p.len() > 1) || !self.children.iter().any(|p| p.len() > 1) {
            return None;
        }
        self.branch_stages(if allow_fold {
            StagePath::Auto
        } else {
            StagePath::Across
        })
    }

    /// Keep nodes from parallel branches in the same column. Only
    /// admit adjacent layers if their branch order can be verified.
    fn branch_stages(&self, path: StagePath) -> Option<Placement> {
        let allow_fold = path == StagePath::Auto;
        let n = self.sizes.len();
        let mut waiting: Vec<_> = self.parents.iter().map(Vec::len).collect();
        let mut ready: Vec<_> = (0..n).filter(|&i| waiting[i] == 0).collect();
        let mut rank = vec![usize::MAX; n];
        let mut groups = Vec::new();
        while !ready.is_empty() {
            let mut column = std::mem::take(&mut ready);
            column.stable_sort_by(Ord::cmp);
            for &i in &column {
                rank[i] = groups.len();
                for &j in &self.children[i] {
                    waiting[j] -= 1;
                    if waiting[j] == 0 {
                        ready.push(j);
                    }
                }
            }
            groups.push(column);
        }
        if rank.contains(&usize::MAX) || groups.len() < 3 {
            return None;
        }
        if allow_fold && let Some(p) = self.parallel_paths(&rank, &groups) {
            return Some(p);
        }
        // One source joining a later split can be placed directly above
        // that split. Keep the other inputs together at the beginning.
        let mut side_feed = None;
        let split = groups.len() - 2;
        if path == StagePath::Across
            && self.edges.len() + 1 == n
            && split >= 3
            && groups[0].len() >= 3
            && groups[split + 1].len() >= 2
            && groups[1..=split].iter().all(|v| v.len() == 1)
            && self.parents[groups[split][0]].len() == 2
            && let Some(&leaf) = groups[0]
                .iter()
                .find(|&&i| self.children[i] == groups[split])
        {
            groups[0].retain(|&i| i != leaf);
            rank[leaf] = split - 1;
            side_feed = Some(leaf);
        }
        if self.edges.iter().any(|&(a, b, _)| rank[a] + 1 != rank[b]) {
            return None;
        }
        if groups.iter().filter(|g| g.len() > 1).count() > 2 {
            return None;
        }
        let adjacent = groups
            .windows(2)
            .position(|g| g[0].len() > 1 && g[1].len() > 1);
        // One branch can end at a notification while all its siblings
        // continue to a common collector.
        let early_exit = path == StagePath::Across
            && groups[split + 1].len() == 1
            && groups[split].len() >= 3
            && groups[split - 1].len() == 1
            && groups[split].iter().any(|&i| self.children[i].is_empty());
        for (i, &k) in rank.iter().enumerate() {
            if side_feed == Some(i) {
                continue;
            }
            if k > 0 && adjacent != Some(k - 1) {
                let expected = groups[k - 1].len() + usize::from(side_feed.is_some() && k == split)
                    - usize::from(early_exit && k == split + 1);
                if self.parents[i].len() != expected {
                    return None;
                }
            }
            if k + 1 < groups.len()
                && adjacent != Some(k)
                && !(early_exit && k == split && self.children[i].is_empty())
                && self.children[i].len() != groups[k + 1].len()
            {
                return None;
            }
        }
        if let Some(k) = adjacent {
            let (left, right) = groups.split_at_mut(k + 1);
            self.order_branches(&mut left[k], &mut right[0])?;
        }
        let o = self.options;
        let count = groups.len();
        // A vertical run needs two or more intermediate steps between
        // the collector and dispatcher, with all branches outside.
        let transfer = groups[0].len() >= 2 && groups[count - 1].len() >= 2;
        // In portrait the input and output columns can share a side.
        // Keep the intervening chain on a single vertical axis, including
        // both junctions. Each bank still reads in declaration order.
        let stacked =
            transfer && allow_fold && count >= 4 && o.viewport.is_some() && o.aspect() < 1.4;
        if path == StagePath::Down && (!transfer || count < 6) {
            return None;
        }
        let mut widths = vec![0_f64; count];
        let mut heights = vec![0_f64; count];
        let mut gaps = vec![0_f64; count];
        let mut captions = vec![0_f64; n];
        let compact = stacked || transfer && path == StagePath::Across && side_feed.is_none();
        for (k, group) in groups.iter().enumerate() {
            for &i in group {
                widths[k] = widths[k].max(self.sizes[i].x);
            }
        }
        for &(a, b, label) in &self.edges {
            let k = rank[a];
            let branches = groups[k].len().max(groups[k + 1].len());
            let gap = if (early_exit || compact && (k == 0 || k == split))
                && groups[k].len().min(groups[k + 1].len()) == 1
                && branches > 1
            {
                // The outermost row uses the first turn next to the hub.
                // Reserve the actual span of each leaf plus its own label
                // and turns. The widest body and longest text can differ.
                let (leaf, bank) = if groups[k].len() == branches {
                    (a, k)
                } else {
                    (b, k + 1)
                };
                let i = groups[bank].iter().position(|&id| id == leaf)?;
                let lane = (i + 1).min(branches - i) as f64 * o.lane_spacing.max(1.);
                let slack = (widths[bank] - self.sizes[leaf].x) * 0.5;
                let run = label.x + 2. * crate::labels::CAPTION_PADDING + o.margin;
                (o.stub + lane + run.max(2. * o.stub + o.margin)) * self.spacing - slack
            } else if branches > 1 {
                branch_gap(o, branches, label.x) * self.spacing
            } else if compact {
                self.edge_gap((label.x - 1.5 * o.margin).max(0.))
            } else {
                self.edge_gap(label.x)
            };
            gaps[k] = gaps[k].max(gap);
            captions[a] = captions[a].max(label.y);
            captions[b] = captions[b].max(label.y);
        }
        let mut out = self.blank();
        out.branches = true;
        let mut fold_reserve = 0.;
        for (k, group) in groups.iter().enumerate() {
            // Space the neighboring silhouettes and captions. A four-line
            // label should not set the spacing of every single-line row.
            let pitch = group.iter().map(|&i| captions[i]).fold(0., f64::max);
            let line = if allow_fold && !stacked {
                pitch.min(text_height(""))
            } else {
                0.
            };
            let mut bottom = 0.;
            for (row, &i) in group.iter().enumerate() {
                if row > 0 {
                    let prev = group[row - 1];
                    let half = self.sizes[prev].y.min(self.sizes[i].y) * 0.5;
                    let cap = captions[i].max(captions[prev]);
                    let gap = ((cap - half).max(line) + o.margin).max(3. * o.margin) * self.spacing;
                    // Leave room for both approaches when estimating the
                    // cost of a fold. Only pack the chosen bank tightly.
                    if transfer {
                        let full = (pitch + o.margin).max(3. * o.margin) * self.spacing;
                        fold_reserve += full - gap;
                    }
                    bottom += gap;
                }
                out.rects[i].y = bottom + self.sizes[i].y * 0.5;
                bottom += self.sizes[i].y;
            }
            // Put the middle row on the trunk, or center the gutter for
            // an even number of branches.
            let mid = group.len() / 2;
            let origin = if group.len().is_multiple_of(2) {
                (out.rects[group[mid - 1]].bottom() + out.rects[group[mid]].top()) * 0.5
            } else {
                out.rects[group[mid]].y
            };
            heights[k] = 2. * origin.max(bottom - origin);
            for &i in group {
                out.rects[i].y -= origin;
            }
        }
        if let Some(k) = adjacent {
            for &i in &groups[k] {
                let mut lo = out.rects[*self.children[i].first()?].y;
                let mut hi = lo;
                for &j in &self.children[i] {
                    lo = lo.min(out.rects[j].y);
                    hi = hi.max(out.rects[j].y);
                }
                out.rects[i].y = (lo + hi) * 0.5;
            }
        }
        if let Some(leaf) = side_feed {
            widths[split] = widths[split].max(self.sizes[leaf].x);
        }
        if side_feed.is_some() || stacked {
            for (k, count) in [(1, groups[0].len()), (split, groups[split + 1].len())] {
                let span = crate::layout::busy_face_length(count, o);
                let face = if stacked {
                    crate::layout::aligned_face_limit(span, count, o)
                } else {
                    span + o.port_spacing
                };
                heights[k] = heights[k].max(face);
            }
        }
        let xs = rank_centers(&widths, &gaps);
        if path == StagePath::Down || side_feed.is_some() || stacked {
            // Turn at the transfer boxes themselves, preserving the two
            // outer banks. A later input puts the first junction at the
            // top of the stack and enters the last junction from above.
            let first = if side_feed.is_some() || stacked { 1 } else { 2 };
            let last = if stacked { split } else { split - 1 };
            let width = widths[first..=last].iter().copied().fold(0., f64::max);
            let center = xs[first] + (width - widths[first]) * 0.5;
            let shift = center - xs[last] + (width - widths[last]) * 0.5;
            for &(a, _, label) in &self.edges {
                if (first..last).contains(&rank[a]) {
                    gaps[rank[a]] = self.edge_gap(label.y);
                }
            }
            let mut ys = rank_centers(&heights[first..=last], &gaps[first..=last]);
            if stacked {
                let gap = (heights[0] + heights[count - 1]) * 0.5 + o.stub * 2.;
                // Share spare height between transfers, leaving both
                // junctions room to grow towards their middle lanes.
                let spare = (gap - ys[last - first]).max(0.) / (last - first) as f64;
                for (i, y) in ys.iter_mut().enumerate() {
                    *y += spare * i as f64;
                }
            }
            if let Some(leaf) = side_feed {
                let feed = self.edges.iter().find(|e| e.0 == leaf)?.2;
                ys[last - first] = ys[last - first]
                    .max((self.sizes[leaf].y + heights[split]) * 0.5 + self.edge_gap(feed.y));
            }
            for (i, r) in out.rects.iter_mut().enumerate() {
                if Some(i) == side_feed {
                    r.x = xs[split] + shift;
                    r.y = 0.;
                    continue;
                }
                let k = rank[i];
                r.x = if k < first {
                    xs[k]
                } else if stacked && k > last {
                    center - (xs[k] - xs[last]) - (width - widths[last]) * 0.5
                } else if k > last {
                    xs[k] + shift
                } else {
                    center
                };
                r.y += ys[k.clamp(first, last) - first];
            }
            out.sides = Some(
                self.edges
                    .iter()
                    .map(|&(a, _, _)| {
                        Some(
                            if Some(a) == side_feed || (first..last).contains(&rank[a]) {
                                (Side::S, Side::N)
                            } else if stacked && rank[a] == last {
                                (Side::W, Side::E)
                            } else {
                                (Side::E, Side::W)
                            },
                        )
                    })
                    .collect(),
            );
            return Some(out);
        }
        for (i, r) in out.rects.iter_mut().enumerate() {
            r.x = xs[rank[i]];
        }
        let span = xs[count - 1] + (widths[0] + widths[count - 1]) * 0.5;
        let mut best = self.extent_cost(span, heights.iter().copied().fold(0., f64::max));
        let mut fold = None;
        let mut suffix = heights.clone();
        for i in (0..count - 1).rev() {
            suffix[i] = suffix[i].max(suffix[i + 1]);
        }
        let mut top = heights[0];
        // If a single transfer node separates two long runs, let it turn
        // from the top row into the bottom. Never split a group in half.
        let fold_end = if allow_fold {
            count.saturating_sub(2)
        } else {
            0
        };
        for k in 2..fold_end {
            top = top.max(heights[k - 1]);
            if groups[k].len() != 1 {
                continue;
            }
            let bottom = suffix[k + 1];
            let clearance = heights[k] + 2. * (o.stub + 2. * o.margin) * self.spacing;
            let width = widths[k] * 0.5
                + (xs[k] + widths[0] * 0.5).max(xs[count - 1] - xs[k] + widths[count - 1] * 0.5);
            let cost = self.extent_cost(width, top + clearance + bottom + fold_reserve) * 1.1;
            if cost < best {
                best = cost;
                fold = Some((k, -(top + clearance) * 0.5, (bottom + clearance) * 0.5));
            }
        }
        if let Some((k, above, below)) = fold {
            for (i, r) in out.rects.iter_mut().enumerate() {
                if rank[i] < k {
                    r.y += above;
                } else if rank[i] > k {
                    r.y += below;
                    r.x = 2. * xs[k] - r.x;
                }
            }
        }
        out.sides = Some(
            self.edges
                .iter()
                .map(|&(a, b, _)| {
                    Some(match fold {
                        Some((k, _, _)) if rank[b] == k => (Side::E, Side::N),
                        Some((k, _, _)) if rank[a] == k => (Side::S, Side::E),
                        Some((k, _, _)) if rank[a] > k => (Side::W, Side::E),
                        _ => (Side::E, Side::W),
                    })
                })
                .collect(),
        );
        Some(out)
    }

    fn tree(&self) -> Option<Placement> {
        let n = self.sizes.len();
        let reversed = if self.parents.iter().all(|p| p.len() <= 1) {
            false
        } else if self.children.iter().all(|p| p.len() <= 1) {
            true
        } else {
            return None;
        };
        let (parents, children) = if reversed {
            (&self.children, &self.parents)
        } else {
            (&self.parents, &self.children)
        };
        let root = parents.iter().position(Vec::is_empty)?;
        // Leave pipelines and one-hop fans to their folding / bus strategies.
        if children[root].len() == n - 1 || children.iter().all(|c| c.len() <= 1) {
            return None;
        }
        let mut depth = vec![0; n];
        let mut order = vec![root];
        let mut next = 0;
        while next < order.len() {
            let i = order[next];
            next += 1;
            for &j in &children[i] {
                depth[j] = depth[i] + 1;
                order.push(j);
            }
        }
        // A detached cycle also has n-1 edges and exactly one root.
        if order.len() != n {
            return None;
        }
        // A single short spur on a long pipeline is more compact in
        // the rank planner, which can turn at an unbranched edge.
        if n >= 7 && depth[order[n - 1]] + 2 == n {
            return None;
        }
        // Center the largest subtree so a deep, wide branch can use
        // the space below both of its smaller siblings. Keep all other
        // siblings in order and assign the outer ports in this same order.
        let mut balanced;
        let children = if self.options.viewport.is_some() {
            balanced = children.clone();
            let mut mass = vec![1usize; n];
            for &i in order.iter().rev() {
                let kids = &mut balanced[i];
                mass[i] += kids.iter().map(|&k| mass[k]).sum::<usize>();
                if kids.len() >= 3 {
                    let mid = kids.len() / 2;
                    if let Some((index, &large)) =
                        kids.iter().enumerate().max_by_key(|&(_, &k)| mass[k])
                        && mass[large] > mass[kids[mid]]
                    {
                        kids.remove(index);
                        kids.insert(mid, large);
                    }
                }
            }
            &balanced
        } else {
            children
        };
        let tree = Tree {
            g: self,
            children,
            order,
            depth,
            reversed,
        };
        let (down, cost_y) = tree.place(true);
        let (mut down, cost_y) = tree.fold_stem(down, cost_y);
        let (across, cost_x) = tree.place(false);
        Some(if cost_y <= cost_x * 1.12 {
            // Five ranks are the minimum at which the general rank
            // planner can turn a long branch back across the page.
            if tree.depth[tree.order[n - 1]] >= 4 {
                down.comparison = Comparison::DeepTree;
            }
            down
        } else {
            across
        })
    }
}

/// Equalize opposite spans, aligning corresponding nodes whenever possible.
fn match_sides(sides: &mut [Vec<f64>; 4], axis: usize, minimum: f64) -> f64 {
    let (first, second) = sides.split_at_mut(2);
    let (a, b) = (&mut first[axis], &mut second[axis]);
    if a.len() == b.len() {
        for (x, y) in a.iter_mut().zip(b.iter_mut().rev()) {
            *x = x.max(*y);
            *y = *x;
        }
    }
    let size = minimum.max(a.iter().sum()).max(b.iter().sum());
    for steps in [a, b] {
        let padding = (size - steps.iter().sum::<f64>()) / steps.len() as f64;
        for step in steps {
            *step += padding;
        }
    }
    size
}

fn rank_centers(spans: &[f64], gaps: &[f64]) -> Vec<f64> {
    let mut centers = vec![0.; spans.len()];
    for k in 1..spans.len() {
        centers[k] = centers[k - 1] + (spans[k] + spans[k - 1]) * 0.5 + gaps[k - 1];
    }
    centers
}

struct Tree<'a> {
    g: &'a Graph<'a>,
    children: &'a [Vec<usize>],
    order: Vec<usize>,
    depth: Vec<usize>,
    reversed: bool,
}

impl Tree<'_> {
    /// A long single-file approach to a fork can dominate the height of
    /// a shallow tree. Run that prefix across the top (a suffix across
    /// the bottom for a merge), leaving the final vertical approach and
    /// the entire ordering of the branches intact.
    fn fold_stem(&self, mut down: Placement, cost: f64) -> (Placement, f64) {
        let count = self
            .order
            .iter()
            .take_while(|&&i| self.children[i].len() == 1)
            .count();
        if count < 2 {
            return (down, cost);
        }
        let mut gaps = vec![0.; count];
        for &(a, b, label) in &self.g.edges {
            let rank = self.depth[a].min(self.depth[b]);
            if rank + 1 < count {
                gaps[rank] = self.g.edge_gap(label.x);
            }
        }
        let mut rects = down.rects.clone();
        let pivot = self.order[count - 1];
        let height = self.order[..count]
            .iter()
            .map(|&i| rects[i].h)
            .fold(0., f64::max);
        let sign = if self.reversed { 1. } else { -1. };
        rects[pivot].y += sign * (height - rects[pivot].h) * 0.5;
        for i in (0..count - 1).rev() {
            let next = rects[self.order[i + 1]];
            let r = &mut rects[self.order[i]];
            r.y = next.y;
            r.x = next.x + sign * ((r.w + next.w) * 0.5 + gaps[i]);
        }
        let bounds = rects.iter().copied().reduce(Rect::union).unwrap();
        let adjusted = self.g.extent_cost(bounds.w, bounds.h);
        if adjusted >= cost * 0.92 {
            return (down, cost);
        }
        down.rects = rects;
        for (side, &(a, b, _)) in down.sides.as_mut().unwrap().iter_mut().zip(&self.g.edges) {
            if self.depth[a].max(self.depth[b]) < count {
                *side = Some((Side::E, Side::W));
            }
        }
        (down, adjusted)
    }

    /// Merge the occupied left and right contours at *each* shared depth.
    /// A child subtree translates rigidly. Subtrees can share empty space
    /// below a shallow branch without interleaving their leaves.
    fn place(&self, down: bool) -> (Placement, f64) {
        let g = self.g;
        let n = g.sizes.len();
        let levels = self.depth.iter().max().unwrap() + 1;
        let o = g.options;
        let cross = |size: Point| if down { size.x } else { size.y };
        let along = |size: Point| if down { size.y } else { size.x };
        let mut spans = vec![0_f64; levels];
        let mut gaps = vec![(2. * o.stub + 2. * o.margin).max(56.); levels];
        for (i, &size) in g.sizes.iter().enumerate() {
            spans[self.depth[i]] = spans[self.depth[i]].max(along(size));
        }
        for &(a, b, label) in &g.edges {
            let rank = self.depth[a].min(self.depth[b]);
            gaps[rank] = gaps[rank].max(along(label) + 2. * o.stub + 2. * o.margin);
        }
        for gap in &mut gaps {
            *gap *= g.spacing;
        }
        let rank_center = rank_centers(&spans, &gaps);
        // The two outer branches can turn directly towards their children
        // if their centers are at least one stub beyond the parent's sides.
        let gap = (2. * o.stub + o.margin).max(4. * o.margin).max(32.) * g.spacing;
        let mut offsets = vec![0.; n];
        let mut contours: Vec<VecDeque<(f64, f64)>> = vec![VecDeque::new(); n];
        for &i in self.order.iter().rev() {
            let kids = &self.children[i];
            let half = cross(g.sizes[i]) * 0.5;
            if let &[child] = kids.as_slice() {
                // Reuse the profile of a long unbranched run in constant time.
                let mut profile = std::mem::take(&mut contours[child]);
                profile.push_front((-half, half));
                contours[i] = profile;
                continue;
            }
            let mut occupied: Vec<(f64, f64)> = Vec::new();
            for &child in kids {
                let profile = std::mem::take(&mut contours[child]);
                let mut shift = occupied
                    .iter()
                    .zip(&profile)
                    .map(|(&(_, right), &(left, _))| right + gap - left)
                    .fold(0., f64::max);
                if kids.len() == 2 && !occupied.is_empty() {
                    let elbow_span = (half + o.stub + o.margin * 0.5) * 2.;
                    if elbow_span - shift <= gap {
                        shift = shift.max(elbow_span);
                    }
                }
                offsets[child] = shift;
                for (k, (l, r)) in profile.into_iter().enumerate() {
                    if let Some(slot) = occupied.get_mut(k) {
                        slot.1 = r + shift;
                    } else {
                        occupied.push((l + shift, r + shift));
                    }
                }
            }
            let mid = kids.last().map_or(0., |&last| offsets[last] * 0.5);
            for &child in kids {
                offsets[child] -= mid;
            }
            // Include the connecting segment in the contour. A neighboring
            // node can otherwise put its margin across the last elbow.
            let reach = if mid >= half + o.stub { mid } else { half };
            let mut contour = VecDeque::with_capacity(1 + occupied.len());
            contour.push_back((-reach, reach));
            contour.extend(occupied.into_iter().map(|(l, r)| (l - mid, r - mid)));
            contours[i] = contour;
        }

        let mut out = g.blank();
        for &i in &self.order {
            let u = offsets[i];
            let v = rank_center[self.depth[i]] * if self.reversed { -1. } else { 1. };
            (out.rects[i].x, out.rects[i].y) = if down { (u, v) } else { (v, u) };
            for &j in &self.children[i] {
                offsets[j] += u;
            }
        }
        let bounds = out.rects.iter().copied().reduce(Rect::union).unwrap();
        let cost = g.extent_cost(bounds.w, bounds.h);
        let (front, back, left, right) = match (down, self.reversed) {
            (true, false) => (Side::S, Side::N, Side::W, Side::E),
            (true, true) => (Side::N, Side::S, Side::W, Side::E),
            (false, false) => (Side::E, Side::W, Side::N, Side::S),
            (false, true) => (Side::W, Side::E, Side::N, Side::S),
        };
        out.sides = Some(
            g.edges
                .iter()
                .map(|&(a, b, _)| {
                    let (p, c) = if self.reversed { (b, a) } else { (a, b) };
                    let dx = offsets[c] - offsets[p];
                    let threshold = cross(g.sizes[p]) * 0.5 + o.stub;
                    let side = if dx <= -threshold && self.children[p].first() == Some(&c) {
                        left
                    } else if dx >= threshold && self.children[p].last() == Some(&c) {
                        right
                    } else {
                        front
                    };
                    Some(if self.reversed {
                        (back, side)
                    } else {
                        (side, back)
                    })
                })
                .collect(),
        );
        (out, cost)
    }
}
