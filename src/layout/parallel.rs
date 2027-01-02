//! Reserve the two outer caption bands of a parallel pair together.
//! Moving either caption alone can put it nearer to the other arrow.
use super::*;

type Pair<'a> = [&'a Edge; 2];

// One sweep tests the existing rows and four half-pitch adjustments.
const STEPS: [usize; 5] = [0, 1, 2, 3, 4];
pub(super) const SWEEP: usize = STEPS.len();

pub(super) fn has_gap(scene: &SceneGraph, l: &Layout) -> bool {
    l.labels.iter().any(|p| {
        p.knockout
            && p.horizontal
            && scene
                .edge(&p.feature)
                .and_then(|e| pair(scene, l, e))
                .is_some()
    })
}

// A bidirectional pair still has two distinct physical lanes. A third
// connection between the same nodes needs its own placement strategy.
fn pair<'a>(scene: &'a SceneGraph, l: &Layout, e: &'a Edge) -> Option<Pair<'a>> {
    if e.source.node == e.target.node {
        return None;
    }
    let mut matches = scene.edges.iter().filter(|p| {
        p.id != e.id
            && ((p.source.node == e.source.node && p.target.node == e.target.node)
                || (p.source.node == e.target.node && p.target.node == e.source.node))
    });
    let f = matches.next()?;
    if matches.next().is_some() || !l.labels.iter().any(|p| p.feature == f.id) {
        return None;
    }
    let row = |edge: &Edge| {
        let line = crate::routing::coalesced(&l.routes.get(&edge.id)?.points);
        let [a, b] = line.as_slice() else { return None };
        ((a.y - b.y).abs() < 1e-6 && (a.x - b.x).abs() > 1e-6).then_some(a.y)
    };
    Some(if row(e)? < row(f)? { [e, f] } else { [f, e] })
}

// A label on the inner side of a two-lane bundle may be legible on its
// own, yet invite the reader to associate it with the other arrow.
pub(super) fn inward(
    scene: &SceneGraph,
    l: &Layout,
    p: &crate::labels::LabelPlacement,
) -> Option<f64> {
    if !p.horizontal {
        return None;
    }
    let [upper, _] = pair(scene, l, scene.edge(&p.feature)?)?;
    let side = if upper.id == p.feature { -1. } else { 1. };
    (p.knockout || p.callout || (p.bounds.y - p.anchor.y) * side <= 0.).then_some(side)
}

pub(super) fn hidden_fraction(
    scene: &SceneGraph,
    l: &Layout,
    label: &crate::labels::LabelPlacement,
    screen: bool,
) -> Option<f64> {
    let points = &l.routes.get(&label.feature)?.points;
    // The export heuristic considers paired lanes. On screen also
    // account for a short vertical run or a third parallel connection.
    if screen {
        if crate::routing::coalesced(points).len() != 2 {
            return None;
        }
    } else if label.horizontal {
        pair(scene, l, scene.edge(&label.feature)?)?;
    } else {
        return None;
    }
    let length = points.first()?.distance(*points.last()?);
    let bounds = crate::render::caption_bounds(label);
    let span = if label.horizontal { bounds.w } else { bounds.h };
    Some((span / length).min(1.))
}

struct Face<'a> {
    node: &'a Node,
    side: Side,
    slots: Vec<(String, f64)>,
    first: usize,
    reach: [f64; 2],
}

impl<'a> Face<'a> {
    fn new(
        scene: &'a SceneGraph,
        l: &Layout,
        pair: Pair<'_>,
        id: &str,
        o: &LayoutOptions,
    ) -> Option<Self> {
        let keys = pair.map(|e| port_key(e, e.source.node == id));
        let side = l.ports[&keys[0]].side;
        if !matches!(side, Side::E | Side::W) {
            return None;
        }
        let mut slots = Vec::new();
        let mut reach = [1.0_f64; 2];
        let node = scene.node(id)?;
        let body = l.nodes[id];
        for edge in &scene.edges {
            for (source, ep) in [(true, &edge.source), (false, &edge.target)] {
                if ep.node == id {
                    let key = port_key(edge, source);
                    let p = &l.ports[&key];
                    if p.side == side {
                        slots.push((key, p.stub.y));
                    } else if matches!(p.side, Side::N | Side::S)
                        && matches!(node.shape.as_str(), "diamond" | "decision")
                    {
                        // Stay on the part of the sloping edge that lies
                        // outside the north and south arrow shafts.
                        let i = usize::from(p.side == Side::S);
                        let dx = (p.point.x - body.x) * side.normal().0 + o.margin;
                        reach[i] = reach[i].min(1. - 2. * dx / body.w);
                    }
                }
            }
        }
        if reach.iter().any(|&f| f <= 0.) {
            return None;
        }
        slots.stable_sort_by(|a, b| a.1.total_cmp(&b.1));
        let first = slots
            .windows(2)
            .position(|s| s[0].0 == keys[0] && s[1].0 == keys[1])?;
        Some(Self {
            node,
            side,
            slots,
            first,
            reach,
        })
    }

    // Keep the ordering of ports. A caption needs space up to the next
    // branch, but it may extend beyond the corner of a box.
    fn interval(&self, l: &Layout, o: &LayoutOptions, gaps: [f64; 2], growth: f64) -> (f64, f64) {
        let extent = |count: usize, gap: f64| {
            0.5 * o.port_spacing
                + if count == 0 {
                    0.
                } else {
                    gap + (count - 1) as f64 * o.port_spacing
                }
        };
        let r = l.nodes[&self.node.id];
        let half = r.h * 0.5 + growth * (r.h / 2.).min(3. * o.port_spacing);
        let [above, below] = self.reach.map(|f| (half * f).min(half - o.corner));
        (
            r.y - above + extent(self.first, gaps[0]),
            r.y + below - extent(self.slots.len() - self.first - 2, gaps[1]),
        )
    }

    fn spread(&mut self, l: &mut Layout, o: &LayoutOptions, center: f64, gaps: [f64; 2]) -> bool {
        let i = self.first;
        let pitch = o.port_spacing;
        self.slots[i].1 = center - pitch * 0.5;
        self.slots[i + 1].1 = center + pitch * 0.5;
        for j in (0..i).rev() {
            self.slots[j].1 = self.slots[j]
                .1
                .min(self.slots[j + 1].1 - if j + 1 == i { gaps[0] } else { pitch });
        }
        for j in i + 2..self.slots.len() {
            self.slots[j].1 = self.slots[j]
                .1
                .max(self.slots[j - 1].1 + if j == i + 2 { gaps[1] } else { pitch });
        }
        let r = l.nodes.get_mut(&self.node.id).unwrap();
        let up = r.y - self.slots[0].1;
        let down = self.slots.last().unwrap().1 - r.y;
        let height = 2.
            * (o.corner + up.max(down))
                .max(up / self.reach[0])
                .max(down / self.reach[1]);
        if height > r.h + r.h.min(6. * pitch) + 1e-6 {
            return false;
        }
        r.h = r.h.max(height);
        for (key, y) in &self.slots {
            let p = PortPlacement::at(self.node, *r, self.side, y - r.top(), key, o);
            l.ports.insert(key.clone(), p);
        }
        true
    }
}

// A taller hub can leave a short vertical arrow with no room for its
// caption. Slide its free endpoint along the existing track. Keep the
// other rows fixed and check the actual frame before accepting the move.
fn extend_approaches(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    faces: &[Face; 2],
    dy: f64,
) -> Option<Layout> {
    let mut trial = l.clone();
    let mut moved = Vec::new();
    for face in faces {
        let id = &face.node.id;
        for e in &scene.edges {
            let source = e.source.node == *id;
            if !source && e.target.node != *id {
                continue;
            }
            let other = if source {
                &e.target.node
            } else {
                &e.source.node
            };
            let side = l.ports[&port_key(e, source)].side;
            if matches!(side, Side::N | Side::S)
                && !moved.contains(&other)
                && crate::routing::coalesced(&l.routes[&e.id].points).len() == 2
            {
                trial = crate::routing::shift_endpoint(
                    scene,
                    o,
                    &trial,
                    other,
                    0.,
                    dy * side.normal().1,
                )?;
                moved.push(other);
            }
        }
    }
    (!moved.is_empty()).then_some(trial)
}

fn separate(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    pair: Pair<'_>,
    dy: f64,
) -> Option<Layout> {
    let [a, b] = pair;
    let label = |e: &Edge| l.labels.iter().find(|p| p.feature == e.id);
    let top = label(a)?;
    let bottom = label(b)?;
    let mut faces = [
        Face::new(scene, l, pair, &a.source.node, o)?,
        Face::new(scene, l, pair, &a.target.node, o)?,
    ];
    // Six units to its own shaft and twice that to the next one.
    let gaps = [top, bottom].map(|p| (p.bounds.h + 18.).max(o.port_spacing));
    // On an isolated face, keep an already clear caption on its row.
    // A taller caption on the other side can then use the spare pitch.
    let isolated = faces.iter().all(|f| f.slots.len() == 2);
    let preferred = if isolated && !top.knockout {
        top.anchor.y + o.port_spacing * 0.5
    } else if isolated && !bottom.knockout {
        bottom.anchor.y - o.port_spacing * 0.5
    } else {
        (top.anchor.y + bottom.anchor.y) * 0.5
    };
    // Find the smallest enlargement for which the two ranges meet.
    let center_at = |growth| {
        let [(a, b), (c, d)] = faces.each_ref().map(|f| f.interval(l, o, gaps, growth));
        let (lo, hi) = (a.max(c), b.min(d));
        (lo <= hi).then(|| preferred.clamp(lo, hi))
    };
    let mut center = center_at(0.);
    if center.is_none() {
        let (mut lo, mut hi) = (0., 1.);
        center = center_at(hi);
        for _ in 0..12 {
            let mid = (lo + hi) * 0.5;
            if let Some(y) = center_at(mid) {
                hi = mid;
                center = Some(y);
            } else {
                lo = mid;
            }
        }
    }
    let center = center?;
    let expanded;
    let base = if dy > 0. {
        expanded = extend_approaches(scene, o, l, &faces, dy)?;
        &expanded
    } else {
        l
    };
    let mut trial = base.clone();
    for face in &mut faces {
        if !face.spread(&mut trial, o, center, gaps) {
            return None;
        }
        // A taller silhouette can also move the ports on the opposite
        // side and on the north and south faces. Keep their lane axes.
        let r = trial.nodes[&face.node.id];
        for edge in &scene.edges {
            for (source, ep) in [(true, &edge.source), (false, &edge.target)] {
                if ep.node != face.node.id {
                    continue;
                }
                let key = port_key(edge, source);
                let p = &base.ports[&key];
                if p.side == face.side {
                    continue;
                }
                let t = match p.side {
                    Side::E | Side::W => p.stub.y - r.top(),
                    Side::N | Side::S => p.stub.x - r.left(),
                };
                let p = PortPlacement::at(face.node, r, p.side, t, &key, o);
                trial.ports.insert(key, p);
            }
        }
    }
    trial.labels.clear();
    if !crate::routing::slide_ports(scene, o, base, &mut trial) {
        return None;
    }
    if validate_geometry(scene, &trial, o).is_err() {
        return None;
    }
    trial.labels = crate::labels::place_with_prior(scene, o, &trial, isolated.then_some(l)).ok()?;
    Some(trial)
}

fn position(l: &mut Layout, [a, b]: Pair<'_>) -> bool {
    // A diamond's sloping edge can leave two different shaft lengths.
    // Center both captions in the space shared by the two silhouettes.
    let p = l.nodes[&a.source.node];
    let q = l.nodes[&a.target.node];
    let x = (p.right().min(q.right()) + p.left().max(q.left())) * 0.5;
    let place = |l: &mut Layout, x| {
        crate::labels::place_beside(l, a, -1., Some(x))
            && crate::labels::place_beside(l, b, 1., Some(x))
    };
    if !place(l, x) {
        return false;
    }
    // A caption on an outer branch may extend into the middle of
    // this pair. Keep both captions on one column and slide them together
    // to the closest free position between the two silhouettes.
    let mut left = p.right().min(q.right());
    let mut right = p.left().max(q.left());
    for edge in [a, b] {
        let Some(label) = l.labels.iter().find(|p| p.feature == edge.id) else {
            return false;
        };
        let half = label.bounds.w * 0.5;
        for other in &l.labels {
            if other.feature == a.id || other.feature == b.id {
                continue;
            }
            let r = other.bounds.inflate(6.);
            if r.top() < label.bounds.bottom() && r.bottom() > label.bounds.top() {
                if r.x < x {
                    left = left.max(r.right() + half);
                } else {
                    right = right.min(r.left() - half);
                }
            }
        }
    }
    left <= right && (x >= left && x <= right || place(l, x.clamp(left, right)))
}

fn interrupted<'a>(scene: &'a SceneGraph, l: &Layout) -> Vec<Pair<'a>> {
    let mut pending: Vec<Pair<'_>> = Vec::new();
    if scene.edges.len() > 128 {
        return pending;
    }
    for label in l
        .labels
        .iter()
        .filter(|p| p.horizontal && (p.knockout || p.callout || crate::labels::detached(l, p)))
    {
        if let Some(e) = scene.edge(&label.feature)
            && let Some(edges) = pair(scene, l, e)
            && !pending.iter().any(|p| p[0].id == edges[0].id)
        {
            pending.push(edges);
        }
    }
    pending
}

pub(super) fn uncover(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout, limit: usize) {
    if l.shape_search_states >= limit {
        return;
    }
    let mut pending = interrupted(scene, l);
    let gaps = |l: &Layout| l.labels.iter().filter(|p| p.knockout).count();
    let mut placed = Vec::new();
    // Try the smallest adjustment on *both* sides first. When a side
    // succeeds, the taller common box can make its opposite feasible
    // without any more movement. Keep the labels already placed outside.
    while !pending.is_empty() {
        let before = crate::render::bounds(scene, l);
        let scale = o.page_scale(before);
        let mut cost = energy::evaluate(scene, o, l);
        let mut defects = crate::labels::caption_defects(l);
        let mut max_gaps = gaps(l);
        let mut winner = None;
        // When there isn't room for a full sweep, start at half a
        // port pitch. This can clear the caption even in a single try
        // without taking states away from the earlier routing search.
        let steps = if limit - l.shape_search_states < 4 * pending.len() {
            [1, 2, 0, 3, 4]
        } else {
            STEPS
        };
        'search: for step in steps {
            let dy = step as f64 * o.port_spacing * 0.5;
            for (i, &edges) in pending.iter().enumerate() {
                if l.shape_search_states >= limit {
                    break 'search;
                }
                l.shape_search_states += 1;
                let Some(mut trial) = separate(scene, o, l, edges, dy) else {
                    continue;
                };
                if dy > 0. && o.polish_steps > 0 && {
                    let frame = crate::render::bounds(scene, &trial);
                    if o.viewport.is_some() {
                        o.page_scale(frame) < scale
                    } else {
                        frame.h > PAGE_HEIGHT / scale
                    }
                } {
                    let y = trial.ports[&port_key(edges[0], true)].point.y;
                    energy::reclaim_height(scene, o, &mut trial, y, dy);
                }
                if !position(&mut trial, edges) || !placed.iter().all(|&p| position(&mut trial, p))
                {
                    continue;
                }
                let count = gaps(&trial);
                let next = crate::labels::caption_defects(&trial);
                let covered = l
                    .labels
                    .iter()
                    .any(|p| p.knockout && edges.iter().any(|e| p.feature == e.id));
                if count > max_gaps
                    || (covered && count >= gaps(l))
                    || (!covered && next >= defects)
                {
                    continue;
                }
                let after = crate::render::bounds(scene, &trial);
                // A sloping silhouette can move an extremum by a fraction
                // of a pixel. Protect text fit to a browser layout unit.
                if (after.w - before.w) * scale > 1.
                    || l.reading_size() * (scale - o.page_scale(after)) > 1. / 64.
                {
                    continue;
                }
                let work = energy::evaluate(scene, o, &trial);
                // Closing a row can shorten the route and the direct
                // distance equally, increasing their ratio. Only trade
                // that extra stretch for a clearer caption if the wire
                // savings alone cover its entire cost.
                if work.bends <= cost.bends
                    && (work.detours <= cost.detours + 1e-6
                        || (work.captions < cost.captions
                            && work.detours + work.wire <= cost.detours + cost.wire))
                    && energy::cheaper_and_clear(scene, &trial, work, &cost, defects)
                    && validate(scene, &trial, o).is_ok()
                {
                    winner = Some((i, trial));
                    // Opening the final pair can leave a nearby vertical
                    // caption in the middle of two lines. Keep the current
                    // solution while trying a little more clearance.
                    if pending.len() > 1 || next == [0; 3] {
                        break 'search;
                    }
                    (cost, defects, max_gaps) = (work, next, count);
                }
            }
        }
        let Some((i, mut trial)) = winner else { break };
        trial.shape_search_states = l.shape_search_states;
        *l = trial;
        placed.push(pending.remove(i));
    }
}
