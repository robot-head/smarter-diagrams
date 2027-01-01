//! Edge and port demand that is independent of the chosen ranks and fold.
//! Collect it once, before trying any candidate or changing the box sizes.
use super::*;

pub(super) struct Corridors<'a> {
    pub(super) links: Vec<Link<'a>>,
    // Both directions share a bundle. Preserve authored order within it.
    pairs: Vec<Vec<usize>>,
    named: Vec<bool>,
    slot: Vec<Option<f64>>,
    pub(super) has_named: bool,
    pub(super) has_parallel: bool,
}

pub(super) struct Link<'a> {
    edge: &'a Edge,
    pub(super) a: usize,
    pub(super) b: usize,
    pub(super) size: Point,
    pub(super) labeled: bool,
    // Measure every labeled bundle once per pass, in source order.
    pub(super) bundle_start: bool,
}

impl Link<'_> {
    fn pair(&self) -> (usize, usize) {
        (self.a.min(self.b), self.a.max(self.b))
    }

    fn faces(&self, scene: &SceneGraph, left: usize) -> bool {
        let (l, r, right) = if self.a == left {
            (&self.edge.source, &self.edge.target, self.b)
        } else {
            (&self.edge.target, &self.edge.source, self.a)
        };
        matches!(effective_ep_side(scene, l, left), None | Some(Side::E))
            && matches!(effective_ep_side(scene, r, right), None | Some(Side::W))
    }

    pub(super) fn named_width(&self, lanes: usize, o: &LayoutOptions) -> f64 {
        let text = if self.labeled { self.size.x + 16. } else { 0. };
        let tracks = (lanes + 1) as f64 * o.lane_spacing.max(12.);
        (tracks + text + 2. * o.stub + 2. * o.margin).min(220.)
    }
}

#[derive(Default, Clone)]
struct Demand {
    named: usize,
    fixed: [usize; 4],
    degree: usize,
    widest: f64,
}

impl<'a> Corridors<'a> {
    pub(super) fn new(scene: &'a SceneGraph, o: &LayoutOptions) -> Self {
        let mut links = Vec::with_capacity(scene.edges.len());
        let mut order = Vec::with_capacity(scene.edges.len());
        let mut nodes = vec![Demand::default(); scene.nodes.len()];
        for edge in &scene.edges {
            let (Some(a), Some(b)) = (
                scene.index(&edge.source.node),
                scene.index(&edge.target.node),
            ) else {
                continue;
            };
            let text = crate::labels::connection_text(scene, edge);
            let labeled = !text.trim().is_empty();
            let size = Point::new(
                crate::labels::text_width(&text),
                crate::labels::text_height(&text),
            );
            for (i, ep) in [(a, &edge.source), (b, &edge.target)] {
                let d = &mut nodes[i];
                if let Some(side) = fixed_pos_side(scene, ep, i) {
                    d.fixed[side_index(side)] += 1;
                }
                if ep.port.is_some() {
                    d.named += 1;
                }
                if a != b {
                    d.degree += 1;
                    if labeled {
                        d.widest = d.widest.max(size.x);
                    }
                }
            }
            // A loop contributes two fixed anchors but at most one named link.
            if a == b && edge.source.port.is_some() && edge.target.port.is_some() {
                nodes[a].named -= 1;
            }
            if a != b {
                order.push(links.len());
            }
            links.push(Link {
                edge,
                a,
                b,
                size,
                labeled,
                bundle_start: false,
            });
        }
        let named: Vec<_> = nodes
            .iter()
            .zip(&scene.nodes)
            .map(|(d, node)| d.named >= 3 && !is_record_shape(&node.shape))
            .collect();
        // A record-style face with four fixed slots needs room for every
        // incident track and the widest caption beside the record.
        let slot = nodes
            .iter()
            .map(|d| {
                d.fixed
                    .iter()
                    .any(|&c| c >= 4)
                    .then(|| (d.degree + 2) as f64 * o.lane_spacing.max(12.) + d.widest.min(140.))
            })
            .collect();
        let has_named = named.contains(&true);
        let mut has_parallel = false;
        // Single links need no lookup table. Only allocate an index for
        // pairs that share a corridor, preserving order within each pair.
        order.stable_sort_by_key(|&i| links[i].pair());
        let mut pairs = Vec::new();
        for ids in order.chunk_by(|&i, &j| links[i].pair() == links[j].pair()) {
            if ids.len() < 2 {
                continue;
            }
            pairs.push(ids.to_vec());
        }
        for ids in &pairs {
            if ids.iter().filter(|&&i| links[i].labeled).nth(1).is_some() {
                has_parallel = true;
                links[ids[0]].bundle_start = true;
            }
        }
        Self {
            links,
            pairs,
            named,
            slot,
            has_named,
            has_parallel,
        }
    }

    pub(super) fn named_pair(&self, a: usize, b: usize) -> bool {
        self.named[a] || self.named[b]
    }

    pub(super) fn slot_width(&self, a: usize, b: usize) -> Option<f64> {
        self.slot[b].or(self.slot[a])
    }

    fn bundle(&self, a: usize, b: usize) -> Option<&[usize]> {
        let key = (a.min(b), a.max(b));
        let idx = self
            .pairs
            .binary_search_by_key(&key, |ids| self.links[ids[0]].pair())
            .ok()?;
        Some(&self.pairs[idx])
    }

    pub(super) fn parallel(&self, a: usize, b: usize) -> bool {
        self.bundle(a, b).is_some()
    }

    /// A labeled bundle needs extra clearance only when it actually
    /// traverses this corridor. Fixed outward ports use the perimeter.
    pub(super) fn parallel_width(
        &self,
        scene: &SceneGraph,
        rects: &[Rect],
        left: usize,
        right: usize,
        o: &LayoutOptions,
    ) -> Option<f64> {
        let ids = self.bundle(left, right)?;
        let mut bundle = Bundle::default();
        let mut free = true;
        let mut widest = 0_f64;
        let mut second = 0_f64;
        let mut labeled = 0;
        for &i in ids {
            let link = &self.links[i];
            if !link.faces(scene, left) {
                continue;
            }
            free &= link.edge.source.constraint == PortConstraint::Free
                && link.edge.target.constraint == PortConstraint::Free;
            bundle.push(link.size);
            if link.labeled {
                labeled += 1;
                second = second.max(widest.min(link.size.x));
                widest = widest.max(link.size.x);
            }
        }
        if labeled < 2 {
            return None;
        }
        let (rl, rr) = (rects[left], rects[right]);
        // Aligned rows with room for one track per caption need just
        // one caption width, even when the flow direction is reversed.
        if free && (rl.y - rr.y).abs() < 1e-6 && rl.h.min(rr.h) >= bundle.span(false, o) - 1e-6 {
            return Some(widest + 2. * o.stub + 2. * o.margin);
        }
        let pair_count = bundle.count;
        let face_inset = |idx: usize, r: Rect, side: Side| -> f64 {
            let corner = o.corner.min(r.h / 4.);
            let max_half = (r.h * 0.5 - corner).max(0.);
            let half_span =
                ((pair_count.saturating_sub(1)) as f64 * 0.5 * o.port_spacing).min(max_half);
            let mid = r.h * 0.5;
            let att_top = crate::shapes::attachment(
                &scene.nodes[idx].shape,
                r,
                side,
                (mid - half_span).clamp(0., r.h),
            );
            let att_bot = crate::shapes::attachment(
                &scene.nodes[idx].shape,
                r,
                side,
                (mid + half_span).clamp(0., r.h),
            );
            match side {
                Side::E => (r.right() - att_top.x).max(r.right() - att_bot.x).max(0.),
                Side::W => (att_top.x - r.left()).max(att_bot.x - r.left()).max(0.),
                _ => 0.,
            }
        };
        let shape_side_inset = face_inset(left, rl, Side::E) + face_inset(right, rr, Side::W);
        Some((widest + second + 2. * o.stub + 2. * o.margin + 48. + shape_side_inset).min(320.))
    }
    /// Once the columns are known, count horizontal tracks in each
    /// adjacent gap and translate whole columns to meet the demand.
    pub(super) fn widen(
        &self,
        scene: &SceneGraph,
        rects: &mut [Rect],
        o: &LayoutOptions,
        spacing: f64,
    ) {
        if rects.len() < 2
            || (!self.has_named && !self.has_parallel && self.slot.iter().all(Option::is_none))
        {
            return;
        }
        let mut xs: Vec<_> = rects.iter().map(|r| r.x).collect();
        xs.stable_sort_by(f64::total_cmp);
        xs.dedup_by(|a, b| (*a - *b).abs() < 1.);
        if xs.len() < 2 {
            return;
        }
        let columns: Vec<_> = rects
            .iter()
            .map(|r| {
                let i = xs.partition_point(|x| *x < r.x);
                if i > 0 && (i == xs.len() || r.x - xs[i - 1] <= xs[i] - r.x) {
                    i - 1
                } else {
                    i
                }
            })
            .collect();
        let mut lanes = vec![0_usize; xs.len() - 1];
        let mut extra = vec![0_f64; xs.len() - 1];
        let mut adjacent = Vec::new();
        for link in &self.links {
            let (a, b) = (link.a, link.b);
            let (ca, cb) = (columns[a], columns[b]);
            if ca.abs_diff(cb) != 1 {
                continue;
            }
            let (left, right) = if ca < cb { (a, b) } else { (b, a) };
            let faces = self.has_named && link.faces(scene, left);
            if faces {
                lanes[columns[left]] += 1;
            }
            adjacent.push((link, left, right, faces));
        }
        for (link, left, right, faces) in adjacent {
            let (a, b) = (link.a, link.b);
            let col = columns[left];
            let gap = rects[right].left() - rects[left].right();
            let mut needed = self.slot_width(a, b).unwrap_or(0.);
            if faces && self.named_pair(a, b) {
                needed = needed.max(link.named_width(lanes[col], o));
            }
            if link.bundle_start
                && let Some(w) = self.parallel_width(scene, rects, left, right, o)
            {
                needed = needed.max(w);
            }
            extra[col] = extra[col].max(needed * spacing - gap);
        }
        if extra.iter().all(|&d| d <= 1e-6) {
            return;
        }
        let mut shifts = vec![0.; xs.len()];
        for (col, w) in extra.into_iter().enumerate() {
            shifts[col + 1] = shifts[col] + w;
        }
        for (r, c) in rects.iter_mut().zip(columns) {
            r.x += shifts[c];
        }
    }
}

fn fixed_pos_side(scene: &SceneGraph, ep: &Endpoint, idx: usize) -> Option<Side> {
    let named = ep
        .port
        .as_ref()
        .and_then(|p| scene.nodes[idx].ports.get(p))
        .map(|p| &p.constraint);
    [Some(&ep.constraint), named]
        .into_iter()
        .flatten()
        .find_map(|c| match *c {
            PortConstraint::FixedPos { side, .. } => Some(side),
            _ => None,
        })
}
