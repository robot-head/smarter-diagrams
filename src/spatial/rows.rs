//! Keep disconnected services on a common baseline and choose a left or
//! right reading direction for each unconstrained plane.
use super::*;

// Interchangeable reservations on the same face can be assigned in
// peer order after translating the planes. On vertical sides use the
// outward normal as the zero angle to distinguish incoming fans.
pub(super) fn order_fan_ports(planes: &mut [Stratum], cross: &[(&Edge, usize, usize)]) {
    let mut groups = OrderedMap::new();
    for &(e, a, b) in cross {
        for (source, i, j, end, other) in [
            (true, a, b, &e.source, &e.target),
            (false, b, a, &e.target, &e.source),
        ] {
            let PortConstraint::FixedSide { side } = end.constraint else {
                continue;
            };
            if end.port.is_some() {
                continue;
            }
            let here = planes[i].layout.nodes[&end.node];
            let peer = planes[j].layout.nodes[&other.node];
            let rank = if matches!(side, Side::N | Side::S) {
                peer.x
            } else {
                crate::math::atan2(peer.y - here.y, (peer.x - here.x) * side.normal().0)
            };
            groups
                .entry((i, &end.node, side, i < j))
                .or_insert_with(Vec::new)
                .push((rank, port_key(e, source)));
        }
    }
    for ((i, _, side, below), mut ends) in groups {
        if ends.len() < 2 {
            continue;
        }
        let ports = &mut planes[i].layout.ports;
        let Some(mut positions) = ends
            .iter()
            .map(|(_, k)| ports.get(k).cloned())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let at = |p: &PortPlacement| {
            if matches!(side, Side::N | Side::S) {
                p.stub.x
            } else {
                p.stub.y
            }
        };
        positions.stable_sort_by(|p, q| at(p).total_cmp(&at(q)));
        ends.stable_sort_by(|a, b| a.0.total_cmp(&b.0));
        if matches!((below, side), (true, Side::N) | (false, Side::S)) {
            let half = ends.len() / 2;
            ends[..half].reverse();
            ends[half..].reverse();
        }
        for ((_, key), mut placement) in ends.into_iter().zip(positions) {
            placement.key = key.clone();
            ports.insert(key, placement);
        }
    }
}

// Let the outside connections approach a hub from the empty half of
// its local plane. A short chain can put its peers beside the hub, or
// in a row behind it for side-facing exits. Project the local edges
// again and accept only a fully valid composition.
pub(super) fn open_fan(
    graph: &SceneGraph,
    layout: &mut Layout,
    options: &LayoutOptions,
    ends: &[(&Endpoint, String)],
    departures: &OrderedMap<String, (bool, bool)>,
) {
    if !options.explore_candidates
        || options.shape_budget == 0
        || !(2..=3).contains(&graph.nodes.len())
        || graph.edges.len() + 1 != graph.nodes.len()
        || ends.is_empty()
        || !graph.zones.is_empty()
        || !graph.layout_rules.is_empty()
        || !graph.relations.is_empty()
        || graph
            .nodes
            .iter()
            .any(|n| n.container || !n.annotations.is_empty())
        || graph.edges.iter().any(|e| !e.annotations.is_empty())
    {
        return;
    }
    let (first, key) = &ends[0];
    let PortConstraint::FixedSide { side } = first.constraint else {
        return;
    };
    let direction = departures[key];
    if direction.0 == direction.1
        || ends.iter().any(|(p, k)| {
            p.node != first.node || p.constraint != first.constraint || departures[k] != direction
        })
        || graph.nodes.iter().filter(|n| n.id != first.node).any(|n| {
            !graph.edges.iter().any(|e| {
                (e.source.node == first.node && e.target.node == n.id)
                    || (e.target.node == first.node && e.source.node == n.id)
            })
        })
    {
        return;
    }
    if ends.len() == 1
        && !graph.edges.iter().any(|e| {
            let p = if e.source.node == first.node {
                &e.source
            } else {
                &e.target
            };
            p.constraint.side() == Some(side)
        })
    {
        return;
    }
    let mut seed = Layout {
        nodes: layout.nodes.clone(),
        ..Layout::default()
    };
    let hub = seed.nodes.get_mut(&first.node).unwrap();
    hub.x = 0.;
    hub.y = 0.;
    // A fixed local connector can cut an otherwise clean group in two.
    // When a short expansion is enough, put the group in the open span
    // between that connector and the far corner.
    let mut slots = Vec::new();
    if graph.edges.len() == 1 {
        let e = &graph.edges[0];
        let stem = if e.source.node == first.node {
            &e.source
        } else {
            &e.target
        };
        let node = graph.node(&first.node).unwrap();
        if let PortConstraint::FixedRatio {
            side: locked,
            ratio,
        } = stem.constraint
            && side == locked
            && node.ports.len() == ends.len()
        {
            let along_x = matches!(side, Side::N | Side::S);
            let forward = along_x || direction.0;
            let len = if along_x { &mut hub.w } else { &mut hub.h };
            let fraction = if forward { 1. - ratio } else { ratio };
            let needed = (options.corner + ends.len() as f64 * options.port_spacing) / fraction;
            if needed <= *len * 2. {
                *len = len.max(needed);
                let anchor = ratio * *len;
                let step = if forward {
                    options.port_spacing
                } else {
                    -options.port_spacing
                };
                for (idx, id) in node.ports.keys().enumerate() {
                    let key = format!("{}#{id}", node.id);
                    slots.push(PortPlacement::at(
                        node,
                        *hub,
                        side,
                        anchor + step * (idx + 1) as f64,
                        &key,
                        options,
                    ));
                }
            }
        }
    }
    let hub = *hub;
    let peers: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| n.id != first.node)
        .map(|n| &n.id)
        .collect();
    let span = graph
        .edges
        .iter()
        .map(|e| crate::labels::text_width(&crate::labels::wrap_text(&e.label, 180.)))
        .fold(0., f64::max);
    let gap = span + 5. * options.grid;
    let h = peers.iter().map(|id| seed.nodes[*id].h).fold(0., f64::max);
    for (i, &id) in peers.iter().enumerate() {
        let p = seed.nodes.get_mut(id).unwrap();
        let toward = if i == 0 { -1. } else { 1. };
        if matches!(side, Side::N | Side::S) {
            p.x = toward * ((hub.w + p.w) * 0.5 + gap);
            p.y = 0.;
        } else {
            p.x = if peers.len() > 1 {
                toward * (hub.w * 0.5 + gap)
            } else {
                0.
            };
            p.y = if direction.0 { -1. } else { 1. } * ((hub.h + h) * 0.5 + gap);
        }
    }
    if let Ok(mut candidate) = project_geometry(graph, &seed, options) {
        for p in slots {
            candidate.ports.insert(p.key.clone(), p);
        }
        if validate(graph, &candidate, options).is_err() {
            return;
        }
        candidate.solved_nodes = graph.nodes.len();
        candidate.shape_search_states = layout.shape_search_states;
        *layout = candidate;
    }
}

pub(super) fn variants(
    graph: &SceneGraph,
    layout: &mut Layout,
    options: &LayoutOptions,
    sizes: &[Point],
) -> Option<Layout> {
    if graph.nodes.len() < 2
        || !graph.zones.is_empty()
        || !graph.layout_rules.is_empty()
        || !graph.relations.is_empty()
        || graph
            .nodes
            .iter()
            .any(|n| n.container || !n.annotations.is_empty() || !n.ports.is_empty())
        || graph.edges.iter().any(|e| {
            !e.annotations.is_empty()
                || [&e.source, &e.target].iter().any(|ep| {
                    !matches!(
                        ep.constraint,
                        PortConstraint::Free
                            | PortConstraint::FixedSide {
                                side: Side::N | Side::S
                            }
                    )
                })
        })
    {
        return None;
    }
    // Preserve a short pipeline's row if the 2D compiler chose a
    // vertical alternative that would occupy the connection faces.
    if graph.nodes.len() <= 8
        && graph.edges.len() + 1 == graph.nodes.len()
        && options.explore_candidates
    {
        let horizontal = |l: &Layout| {
            l.nodes
                .values()
                .all(|r| (r.y - l.nodes[&graph.nodes[0].id].y).abs() < 1e-6)
        };
        if !horizontal(layout) {
            let canonical = LayoutOptions {
                explore_candidates: false,
                ..options.clone()
            };
            if let Ok(row) = layout_plane(graph, &canonical, sizes)
                && horizontal(&row)
                && row
                    .routes
                    .values()
                    .all(|r| crate::routing::coalesced(&r.points).len() == 2)
            {
                *layout = row;
            }
        }
    }
    // Independent singletons often belong to the ranks directly above
    // and below. A square grid hides some terminals behind other nodes.
    if graph.edges.is_empty()
        && graph.nodes.len() <= 16
        && layout.labels.is_empty()
        && layout.ports.is_empty()
    {
        let mut row = layout.clone();
        let step = row.nodes.values().map(|r| r.w).fold(0., f64::max) + options.grid * 3.;
        for (i, node) in graph.nodes.iter().enumerate() {
            let r = row.nodes.get_mut(&node.id).unwrap();
            r.x = step * (i as f64 - (graph.nodes.len() - 1) as f64 * 0.5);
            r.y = 0.;
        }
        if validate(graph, &row, options).is_ok() {
            *layout = row;
        }
    }
    // Mirror geometry, never text or edge direction. Validation rejects
    // asymmetric silhouettes or labels that need a different attachment.
    let mut other = layout.clone();
    for r in other.nodes.values_mut() {
        r.x = -r.x;
    }
    for p in other.ports.values_mut() {
        p.side = match p.side {
            Side::W => Side::E,
            Side::E => Side::W,
            s => s,
        };
        p.point.x = -p.point.x;
        p.stub.x = -p.stub.x;
    }
    for r in other.routes.values_mut() {
        for p in &mut r.points {
            p.x = -p.x;
        }
    }
    for l in &mut other.labels {
        l.bounds.x = -l.bounds.x;
        l.anchor.x = -l.anchor.x;
    }
    validate(graph, &other, options).ok().map(|_| other)
}

// For neighboring planes, each pair of vias crosses if their endpoint
// order is inverted. Flipping exactly one of the two planes toggles that
// cost. Dynamic programming finds the cheapest sequence of valid layouts.
// Ties prefer fewer reflections, then the authored top-to-bottom order.
pub(super) fn orient(
    planes: &mut [Stratum],
    mut alternatives: Vec<Option<Layout>>,
    links: &[(&Edge, usize, usize)],
) {
    let mut pairs = vec![Vec::new(); planes.len()];
    for &(edge, a, b) in links {
        if a.abs_diff(b) != 1 {
            continue;
        }
        let x = planes[a].layout.nodes[&edge.source.node].x;
        let y = planes[b].layout.nodes[&edge.target.node].x;
        pairs[a.max(b)].push(if a < b { (x, y) } else { (y, x) });
    }
    let mut parents = vec![[0; 2]; planes.len()];
    let mut scores = [(0usize, 0usize, 0usize); 2];
    for (i, links) in pairs.iter().enumerate() {
        let mut loss = [0; 2];
        for (k, &(x, y)) in links.iter().enumerate() {
            for &(a, b) in &links[..k] {
                if (x - a).abs() > 1e-6 && (y - b).abs() > 1e-6 {
                    loss[usize::from((x < a) == (y < b))] += 1;
                }
            }
        }
        scores = std::array::from_fn(|flip| {
            if flip == 1 && alternatives[i].is_none() {
                return (usize::MAX, 0, 0);
            }
            let (best, prior) = (0..2)
                .map(|p| {
                    let (cost, count, priority) = scores[p];
                    (
                        (
                            cost.saturating_add(loss[p ^ flip]),
                            count + flip,
                            priority + flip * (planes.len() - i),
                        ),
                        p,
                    )
                })
                .min()
                .unwrap();
            parents[i][flip] = prior;
            best
        });
    }
    let mut flip = usize::from(scores[1] < scores[0]);
    for i in (0..planes.len()).rev() {
        if flip == 1 {
            planes[i].layout = alternatives[i].take().unwrap();
        }
        flip = parents[i][flip];
    }
}

#[derive(Default)]
pub(super) struct Components {
    widths: Vec<f64>,
    member: OrderedMap<String, usize>,
}
impl Components {
    fn add(&mut self, width: f64, part: &Layout) {
        let group = self.widths.len();
        self.widths.push(width);
        for k in part
            .nodes
            .keys()
            .chain(part.ports.keys())
            .chain(part.routes.keys())
            .chain(part.labels.iter().map(|l| &l.feature))
        {
            self.member.insert(k.clone(), group);
        }
    }
    pub(super) fn singletons(layout: &Layout) -> Self {
        let mut groups = Self::default();
        let mut order: Vec<_> = layout.nodes.iter().collect();
        order.stable_sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
        let step = order[1].1.x - order[0].1.x;
        for (k, _) in order {
            groups.member.insert(k.clone(), groups.widths.len());
            groups.widths.push(step);
        }
        groups
    }
}

// Adjacent exchanges on a row of independent components. Only the
// relative order of this pair changes. Each exchange strictly decreases
// the total number of inversions with neighboring rows.
pub(super) fn order_components(
    planes: &mut [Stratum],
    parts: &[Components],
    links: &[(&Edge, usize, usize)],
) {
    let mut orders: Vec<Vec<usize>> = parts
        .iter()
        .map(|p| (0..p.widths.len()).collect())
        .collect();
    for i in (0..planes.len()).chain((0..planes.len()).rev()) {
        let groups = &parts[i];
        let order = &mut orders[i];
        if order.len() < 2 {
            continue;
        }
        let mut peers = OrderedMap::new();
        for &(e, a, b) in links {
            if a.abs_diff(b) != 1 {
                continue;
            }
            let (id, other, peer) = if a == i {
                (&e.source.node, b, &e.target.node)
            } else if b == i {
                (&e.target.node, a, &e.source.node)
            } else {
                continue;
            };
            peers
                .entry(groups.member[id])
                .or_insert_with(Vec::new)
                .push((other, planes[other].layout.nodes[peer].x));
        }
        let mut dx = vec![0.; order.len()];
        loop {
            let mut moved = false;
            for j in 1..order.len() {
                let (a, b) = (&order[j - 1], &order[j]);
                let mut balance = 0_isize;
                for &(p, x) in peers.get(a).into_iter().flatten() {
                    for &(q, y) in peers.get(b).into_iter().flatten() {
                        if p == q {
                            balance += if x > y {
                                1
                            } else if x < y {
                                -1
                            } else {
                                0
                            };
                        }
                    }
                }
                if balance > 0 {
                    dx[*a] += groups.widths[*b];
                    dx[*b] -= groups.widths[*a];
                    order.swap(j - 1, j);
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        translate(&mut planes[i].layout, |key| {
            Point::new(dx[groups.member[key]], 0.)
        });
    }
}

// Strip packing for a small number of independent components. All
// descendants move with their owner, including SQL titles and named ports.
pub(super) fn pack_components(
    graph: &SceneGraph,
    options: &LayoutOptions,
    sizes: &[Point],
) -> Option<(Layout, Components)> {
    if !(2..=32).contains(&graph.nodes.len())
        || !graph.zones.is_empty()
        || !graph.layout_rules.is_empty()
        || !graph.relations.is_empty()
        || graph.nodes.iter().any(|n| !n.annotations.is_empty())
        || graph.edges.iter().any(|e| !e.annotations.is_empty())
        || graph.edges.is_empty()
            && !graph
                .nodes
                .iter()
                .any(|n| n.container || !n.ports.is_empty())
    {
        return None;
    }
    let mut groups = crate::topology::weak_components(graph);
    for (idx, node) in graph.nodes.iter().enumerate() {
        if let Some(owner) = node.parent.as_deref().and_then(|id| graph.index(id)) {
            let a = groups.iter().position(|g| g.contains(&owner))?;
            let b = groups.iter().position(|g| g.contains(&idx))?;
            if a != b {
                let other = groups.remove(a.max(b));
                groups[a.min(b)].extend(other);
            }
        }
    }
    if !(2..=8).contains(&groups.len()) {
        return None;
    }
    let mut parts = Components::default();
    let mut row = Layout::default();
    let mut x = 0.;
    for group in groups {
        let ids = group
            .into_iter()
            .map(|i| graph.nodes[i].id.clone())
            .collect();
        let mut sub = views::filter_exact(graph, &ids);
        sub.flows.clone_from(&graph.flows);
        let dims: Vec<_> = sub
            .nodes
            .iter()
            .map(|n| sizes[graph.index(&n.id).unwrap()])
            .collect();
        let mut part = layout_plane(&sub, options, &dims).ok()?;
        let frame = plane_frame(&sub, &part);
        translate(&mut part, |_| Point::new(x - frame.left(), -frame.y));
        parts.add(frame.w + options.grid * 2., &part);
        x += frame.w + options.grid * 2.;
        row.nodes.extend(part.nodes);
        row.ports.extend(part.ports);
        row.labels.extend(part.labels);
        row.routes.extend(part.routes);
        row.diagnostics.extend(part.diagnostics);
        row.shape_search_states += part.shape_search_states;
        row.solved_nodes += part.solved_nodes;
    }
    translate(&mut row, |_| Point::new(-x * 0.5 + options.grid, 0.));
    validate(graph, &row, options).ok().map(|_| (row, parts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constrained_row_orientations_match_exhaustive_search() {
        // Every layer has three distinct x positions. Alternate the
        // direction of the via to exercise both endpoint orderings.
        let permutations = [[2, 1, 0], [0, 2, 1], [1, 2, 0]];
        let mut text = String::new();
        for (i, row) in permutations.iter().enumerate() {
            for (j, k) in row.iter().enumerate() {
                let mut a = format!("p{i}{j}");
                let mut b = format!("p{}{k}", i + 1);
                if j % 2 == 1 {
                    std::mem::swap(&mut a, &mut b);
                }
                text.push_str(&format!("{a} -> {b}\n"));
            }
        }
        let scene = crate::model::lower(&crate::syntax::parse(&text));
        assert_eq!(scene.edges.len(), 9);
        let layer = |node: &str| usize::from(node.as_bytes()[1] - b'0');
        let links: Vec<_> = scene
            .edges
            .iter()
            .map(|e| (e, layer(&e.source.node), layer(&e.target.node)))
            .collect();
        let layer_layout = |i: usize, flip: bool| {
            let mut layout = Layout::default();
            for j in 0..3 {
                let x = if flip { -(j as f64) } else { j as f64 };
                layout
                    .nodes
                    .insert(format!("p{i}{j}"), Rect::new(x, 0., 1., 1.));
            }
            layout
        };
        let score = |mask: u32| {
            let mut inversions = 0;
            for (i, perm) in permutations.iter().enumerate() {
                let project = |level: usize, j: usize| {
                    if mask & (1u32 << level) == 0 {
                        j
                    } else {
                        2 - j
                    }
                };
                for a in 0..3 {
                    for b in a + 1..3 {
                        let top = project(i, a) < project(i, b);
                        let bottom = project(i + 1, perm[a]) < project(i + 1, perm[b]);
                        inversions += usize::from(top != bottom);
                    }
                }
            }
            (inversions, mask.count_ones())
        };
        for locked in 0..16u32 {
            let mut planes: Vec<_> = (0usize..4)
                .map(|index| Stratum {
                    id: index.to_string(),
                    index,
                    layout: layer_layout(index, false),
                })
                .collect();
            let choices = (0usize..4)
                .map(|i| (locked & (1 << i) == 0).then(|| layer_layout(i, true)))
                .collect();
            orient(&mut planes, choices, &links);
            let mut chosen = 0u32;
            for (i, p) in planes.iter().enumerate() {
                if p.layout.nodes[&format!("p{i}1")].x < 0. {
                    chosen |= 1 << i;
                }
            }
            assert_eq!(chosen & locked, 0);
            assert_eq!(
                score(chosen),
                (0..16)
                    .filter(|m| m & locked == 0)
                    .map(score)
                    .min()
                    .unwrap()
            );
        }
    }
}
