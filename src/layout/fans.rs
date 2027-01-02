//! Optimize a whole face at once. Independent snaps can reverse two
//! neighboring ports or push the last port around a corner.
use super::*;

/// All departures share a source, or all arrivals share a destination.
/// The other endpoints may repeat when there are parallel connections.
pub(super) fn hub(scene: &SceneGraph) -> Option<&str> {
    let first = scene.edges.first()?;
    if scene
        .edges
        .iter()
        .all(|e| e.source.node == first.source.node)
    {
        Some(&first.source.node)
    } else if scene
        .edges
        .iter()
        .all(|e| e.target.node == first.target.node)
    {
        Some(&first.target.node)
    } else {
        None
    }
}

/// A single absolute hub pin fixes the translation, leaving the choice
/// of bank and all relative positions free. Keep every other kind of
/// constraint on the normal pinned layout path.
pub(super) fn pinned(
    scene: &SceneGraph,
    annotations: &[Vec<Annotation>],
    o: &LayoutOptions,
) -> Option<Layout> {
    if scene.edges.len() + 1 != scene.nodes.len()
        || scene.edges.len() < 3
        || !scene.relations.is_empty()
        || !scene.layout_rules.is_empty()
        || o.max_layer_width != 0
        || !typography::plain(scene)
        || scene.edges.iter().any(|e| {
            !e.annotations.is_empty()
                || e.source.constraint != PortConstraint::Free
                || e.target.constraint != PortConstraint::Free
        })
    {
        return None;
    }
    let mut pinned = annotations
        .iter()
        .enumerate()
        .filter(|(_, a)| !a.is_empty());
    let (i, rules) = pinned.next()?;
    let hub = &scene.nodes[i].id;
    if pinned.next().is_some()
        || rules.len() != 1
        || rules[0].name != "pin"
        || rules[0].attrs.contains_key("lock")
        || self::hub(scene)? != hub
    {
        return None;
    }
    let (x, y) = position_pins(scene, annotations, o).ok()?.pins[i];
    let center = Point::new(x?, y?);
    let mut free = scene.clone();
    free.nodes[i].annotations.clear();
    // A single hub pin fixes translation. Compare all of the same
    // viewport candidates and guard against losing fitted type before
    // translating the winning fan back to the authored position.
    let mut l = layout(&free, o, None).ok()?;
    let old = l.nodes[hub];
    crate::spatial::translate(&mut l, |_| Point::new(center.x - old.x, center.y - old.y));
    l.entity_keys
        .insert(format!("n:{hub}"), node_key(&scene.nodes[i]));
    validate(scene, &l, o).ok()?;
    Some(l)
}

/// A side constraint still permits sliding along the face. A named
/// port, fixed position or order must stay with the normal port solver.
pub(super) fn fixed_face(scene: &SceneGraph) -> bool {
    scene.edges.len() + 1 == scene.nodes.len()
        && scene.layout_rules.is_empty()
        && typography::plain(scene)
        && scene.nodes.iter().all(|n| n.annotations.is_empty())
        && scene.edges.iter().all(|e| {
            e.annotations.is_empty()
                && [&e.source, &e.target].iter().all(|p| {
                    matches!(
                        p.constraint,
                        PortConstraint::Free | PortConstraint::FixedSide { .. }
                    )
                })
        })
}

/// A bank of inputs and a bank of outputs each have a reading direction.
/// A source or sink with no through-flow can also use two facing columns.
/// Count neighbors, excluding parallel sends, self-loops and fixed choices.
pub(super) fn direction_cost(scene: &SceneGraph, l: &Layout, o: &LayoutOptions) -> f64 {
    if scene.edges.len() < 3 || o.weights.backward == 0. {
        return 0.;
    }
    let mut groups = vec![[Vec::new(), Vec::new()]; scene.nodes.len()];
    for e in &scene.edges {
        if !e.kind.reversible() && e.source.node != e.target.node {
            groups[scene.index(&e.source.node).unwrap()][0].push(e);
            groups[scene.index(&e.target.node).unwrap()][1].push(e);
        }
    }
    let mut cost = 0.;
    for pair in &groups {
        'roles: for (role, edges) in pair.iter().enumerate() {
            if edges.len() < 3 {
                continue;
            }
            let mut counts = [0usize; 4];
            let mut facing = true;
            let mut continuation = None;
            for e in edges {
                let (here, there) = if role == 0 {
                    (&e.source, &e.target)
                } else {
                    (&e.target, &e.source)
                };
                if [here, there]
                    .iter()
                    .any(|p| p.port.is_some() || p.constraint != PortConstraint::Free)
                {
                    continue 'roles;
                }
                // Only compare interchangeable arms of a fork. Each peer
                // is either a leaf or one step from the same other hub.
                // A mesh, a parallel send or a feedback loop is different.
                let peer = &groups[scene.index(&there.node).unwrap()];
                if peer[1 - role].len() != 1 || peer[role].len() > 1 {
                    continue 'roles;
                }
                let next = peer[role].first().map(|e| {
                    if role == 0 {
                        &e.target.node
                    } else {
                        &e.source.node
                    }
                });
                if next == Some(&here.node) || continuation.replace(next).is_some_and(|v| v != next)
                {
                    continue 'roles;
                }
                let Some(p) = l.ports.get(&port_key(e, role == 0)) else {
                    continue 'roles;
                };
                let side = side_index(p.side);
                counts[side] += 1;
                facing &= l
                    .ports
                    .get(&port_key(e, role != 0))
                    .is_some_and(|q| side_index(q.side) == (side + 2) % 4);
            }
            let other = pair[1 - role].len();
            let outliers = edges.len() - *counts.iter().max().unwrap();
            if outliers == 0 {
                continue;
            }
            if other == 0
                && continuation == Some(None)
                && facing
                && (0..2).any(|i| {
                    counts[i] + counts[i + 2] == edges.len()
                        && counts[i].abs_diff(counts[i + 2]) <= 1
                })
            {
                continue;
            }
            // A split along a continuing path interrupts the reading
            // direction more than a group with no preceding/following step.
            cost += outliers as f64 * o.weights.backward * if other == 0 { 0.5 } else { 1. };
        }
    }
    cost
}

/// A change of reading direction should buy a noticeable increase in
/// page scale. At equal scale, prefer fewer outliers or fewer corners.
pub(super) fn prefer(scene: &SceneGraph, o: &LayoutOptions, out: &Layout, trial: &Layout) -> bool {
    let best = energy::evaluate(scene, o, out);
    let work = energy::evaluate(scene, o, trial);
    let extent = |l: &Layout| o.page_extent(crate::render::bounds(scene, l));
    let (a, b) = (extent(out), extent(trial));
    let (before, after) = (
        drawing_defects(scene, o, out),
        drawing_defects(scene, o, trial),
    );
    (b < a * 0.94
        || (work.direction < best.direction || work.bends < best.bends) && b <= a + 1e-6
        || after[2] < before[2])
        && work.total() < best.total() - 1e-6
        // On a narrow page a row of leaves may force type below a
        // quarter scale. Allow a nested turn per branch only for a
        // large gain in fit and a lower total cost.
        && (work.bends <= best.bends
            || (scene.edges.len() >= scene.nodes.len() && large_fit_gain(a, b)))
        && work.detours <= best.detours + 1e-6
        && after.into_iter().zip(before).all(|(a, b)| a <= b)
        && crate::labels::placements_clear(scene, trial)
        && validate_geometry(scene, trial, o).is_ok()
}

struct Lane {
    key: String,
    y: f64,
    peer_x: f64,
    target: f64,
    facing: bool,
}

/// Anchor the middle rows to their opposite ports. Sweep outwards from
/// these anchors, moving the remaining ports only as far as necessary.
/// The room left at the corners sets the minimum new height.
fn align(
    lanes: &mut [Lane],
    hub: Rect,
    cap: f64,
    single_bank: bool,
    o: &LayoutOptions,
) -> Option<f64> {
    let n = lanes.len();
    if n < 2
        || lanes
            .iter()
            .any(|p| !p.facing || (p.peer_x - lanes[0].peer_x).abs() > 1e-5)
    {
        return None;
    }
    // The order of the opposite ports is what matters, even when two
    // lanes share a neighbor or carry traffic in opposite directions.
    if lanes
        .windows(2)
        .any(|p| p[1].target - p[0].target < o.port_spacing - 1e-6)
    {
        return None;
    }
    // A small group may use the space made by a larger opposite face.
    // Limit the visual weight of a hub even when it has many neighbors.
    let m = n / 2;
    // A single column has no transfers competing for space above or
    // below the hub. Let its middle lanes reach a little farther when
    // fitting to a screen. Only use the height the anchors actually need.
    let limit = if single_bank && n >= 4 && o.viewport.is_some() {
        2. * hub.h
    } else {
        aligned_face_limit(hub.h, n, o)
    }
    .min(cap);
    // Row i needs i slots above it and n-i-1 below. Since the targets
    // are at least one pitch apart, the feasible rows form one interval.
    let reach = limit * 0.5 - o.corner;
    let first =
        (0..n).find(|&i| lanes[i].target >= hub.y - reach + i as f64 * o.port_spacing - 1e-6)?;
    let last = (first..n).rfind(|&i| {
        lanes[i].target <= hub.y + reach - (n - 1 - i) as f64 * o.port_spacing + 1e-6
    })?;
    if first >= last
        || first > (n - 1) / 2
        || last < m
        || lanes[first..=last]
            .iter()
            .all(|p| (p.y - p.target).abs() < 1e-6)
    {
        return None;
    }
    for p in &mut lanes[first..=last] {
        p.y = p.target;
    }
    let gap = (o.port_spacing + o.margin / m as f64)
        .min((reach + lanes[first].y - hub.y) / first.max(1) as f64)
        .min((reach + hub.y - lanes[last].y) / (n - 1 - last).max(1) as f64)
        .max(o.port_spacing);
    for i in (0..first).rev() {
        lanes[i].y = lanes[i].y.min(lanes[i + 1].y - gap);
    }
    for i in last + 1..n {
        lanes[i].y = lanes[i].y.max(lanes[i - 1].y + gap);
    }
    let h = 2. * (o.corner + (hub.y - lanes[0].y).max(lanes[n - 1].y - hub.y));
    Some(h.max(hub.h))
}

/// Two tall junctions can sometimes carry a return on their inner faces.
/// Clear every intervening box, leaving the forward path on the centerline.
fn inside_return(scene: &SceneGraph, o: &LayoutOptions, out: &Layout) -> Option<Layout> {
    if scene.edges.len() != scene.nodes.len() {
        return None;
    }
    for e in &scene.edges {
        let (s, t) = (port_key(e, true), port_key(e, false));
        if out.ports[&s].side != Side::N
            || out.ports[&t].side != Side::N
            || e.source.constraint != PortConstraint::Free
            || e.target.constraint != PortConstraint::Free
        {
            continue;
        }
        let a = out.nodes[&e.source.node];
        let b = out.nodes[&e.target.node];
        if a.x <= b.x || (a.y - b.y).abs() > 1e-6 {
            continue;
        }
        let y = out
            .nodes
            .values()
            .filter(|r| b.x < r.x && r.x < a.x)
            .map(|r| r.top())
            .fold(a.y - o.port_spacing, f64::min)
            - 2. * o.margin;
        if y < a.top().max(b.top()) + o.corner {
            continue;
        }
        let mut trial = out.clone();
        for (id, key, r, side) in [
            (&e.source.node, s, a, Side::W),
            (&e.target.node, t, b, Side::E),
        ] {
            let port = PortPlacement::at(scene.node(id)?, r, side, y - r.top(), &key, o);
            trial.ports.insert(key, port);
        }
        return Some(trial);
    }
    None
}

/// Only fresh, coordinated bundles enter this pass. Rebuild every
/// attachment on a resized box, including the unchanged opposite face.
pub(super) fn straighten(scene: &SceneGraph, o: &LayoutOptions, out: &mut Layout) {
    if !(5..=64).contains(&scene.nodes.len())
        || scene.edges.len() > 128
        || out.shape_search_states >= o.shape_budget
    {
        return;
    }
    if let Some(trial) = inside_return(scene, o, out) {
        try_bundle(scene, o, out, trial, None);
        if out.shape_search_states >= o.shape_budget {
            return;
        }
    }
    let mut faces = vec![];
    faces.resize_with(scene.nodes.len(), || [Vec::new(), Vec::new()]);
    let mut fixed = vec![false; scene.nodes.len()];
    let mut returns = vec![None; scene.nodes.len()];
    for edge in &scene.edges {
        for outgoing in [true, false] {
            let (here, there) = if outgoing {
                (&edge.source, &edge.target)
            } else {
                (&edge.target, &edge.source)
            };
            let i = scene.index(&here.node).unwrap();
            let key = port_key(edge, outgoing);
            let port = &out.ports[&key];
            let peer = &out.ports[&port_key(edge, !outgoing)];
            if matches!(
                (port.side, peer.side),
                (Side::N, Side::N) | (Side::N, Side::S) | (Side::S, Side::N)
            ) && returns[i].is_none()
                && !edge.kind.reversible()
                && here.node != there.node
                && here.port.is_none()
            {
                // A return over both hubs pays twice for every pixel
                // above the higher center. Reserve its stub and clearance
                // before choosing how many middle lanes we can align.
                let a = out.nodes[&here.node];
                let b = out.nodes[&there.node];
                let cap = if port.side == peer.side {
                    let spare =
                        (energy::FREE_STRETCH - 1.) * a.center().manhattan_distance(b.center());
                    spare + 2. * (a.y - a.y.min(b.y) - o.stub - o.margin)
                } else {
                    2. * ((a.y - b.y).abs() - 2. * o.stub - o.margin) - b.h
                };
                returns[i] = Some((key, cap.max(a.h)));
                continue;
            }
            if !matches!(port.side, Side::E | Side::W)
                || edge.kind.reversible()
                || here.node == there.node
                || here.port.is_some()
            {
                fixed[i] = true;
                continue;
            }
            faces[i][usize::from(port.side == Side::E)].push(Lane {
                key,
                y: port.stub.y,
                peer_x: out.nodes[&there.node].x,
                target: peer.stub.y,
                facing: matches!(
                    (port.side, peer.side),
                    (Side::E, Side::W) | (Side::W, Side::E)
                ),
            });
        }
    }
    let mut change = None;
    for (i, mut sides) in faces.into_iter().enumerate() {
        let node = &scene.nodes[i];
        if fixed[i] || crate::shapes::circular(&node.shape) {
            continue;
        }
        let mut r = out.nodes[&node.id];
        let mut moved = false;
        // Process the larger face first so a pair on either side can
        // take advantage of the space it created.
        if sides[0].len() < sides[1].len() {
            sides.swap(0, 1);
        }
        for lanes in &mut sides {
            lanes.stable_sort_by(|a, b| a.y.total_cmp(&b.y));
        }
        // In a free star, asymmetric leaf shapes sometimes move the
        // projected center a few pixels off the middle of the two rows.
        // A through path or a return edge must keep its original axis.
        let count = sides[0].len();
        if count == scene.edges.len() && count >= 4 && count.is_multiple_of(2) {
            let mid = (sides[0][count / 2 - 1].target + sides[0][count / 2].target) / 2.;
            if (r.y - mid).abs() <= o.margin {
                r.y = mid;
            }
        }
        let hub = r;
        let cap = returns[i].as_ref().map_or(f64::INFINITY, |p| p.1);
        for lanes in &mut sides {
            let available = if lanes.len() <= 3 { r } else { hub };
            if let Some(height) = align(lanes, available, cap, count == scene.edges.len(), o) {
                r.h = r.h.max(height);
                moved = true;
            }
        }
        if !moved {
            continue;
        }
        // When one face aligns the entire star, its targets must stay
        // fixed. Sliding a two-port leaf toward the old hub at the same
        // time would swap their rows, leaving two tiny doglegs. Prefer
        // the hub regardless of where it appears in the source.
        let whole_star = count == scene.edges.len();
        if whole_star {
            change = None;
        }
        let trial = change.get_or_insert_with(|| out.clone());
        trial.nodes.insert(node.id.clone(), r);
        if let Some((key, _)) = &returns[i] {
            let p = trial.ports.get_mut(key).unwrap();
            *p = PortPlacement::at(node, r, p.side, p.stub.x - r.left(), key, o);
        }
        for lane in sides.into_iter().flatten() {
            let port = trial.ports.get_mut(&lane.key).unwrap();
            *port = PortPlacement::at(node, r, port.side, lane.y - r.top(), &lane.key, o);
        }
        if whole_star {
            break;
        }
    }
    if let Some(trial) = change {
        try_bundle(scene, o, out, trial, None);
    }
}

/// A pair of facing ports can miss by less than one corner inset even
/// after sliding on both faces. Give the junction just enough reach for
/// the intervals to meet, then solve all its attachments together.
pub(super) fn reach_leaves(
    scene: &SceneGraph,
    graph: &crate::presentation::Graph<'_>,
    o: &LayoutOptions,
    out: &mut Layout,
) {
    let n = scene.nodes.len();
    if n > 32 || scene.edges.len() >= n || out.shape_search_states >= o.shape_budget {
        return;
    }
    let mut rects: Vec<_> = scene.nodes.iter().map(|node| out.nodes[&node.id]).collect();
    let mut sides = Vec::with_capacity(scene.edges.len());
    let mut changed = false;
    for (k, e) in scene.edges.iter().enumerate() {
        let a = out.ports[&port_key(e, true)].side;
        let b = out.ports[&port_key(e, false)].side;
        sides.push(Some((a, b)));
        let Some((i, j)) = graph.junction_and_leaf(k) else {
            continue;
        };
        if crate::shapes::circular(&scene.nodes[i].shape) {
            continue;
        }
        // Cap growth from the original size, independent of edge order.
        let r = out.nodes[&scene.nodes[i].id];
        let leaf = rects[j];
        let hub = &mut rects[i];
        let (span, limit, separation, peer_span) = match (a, b) {
            (Side::N, Side::S) | (Side::S, Side::N) => {
                (&mut hub.w, r.w, (r.x - leaf.x).abs(), leaf.w)
            }
            (Side::E, Side::W) | (Side::W, Side::E) => {
                (&mut hub.h, r.h, (r.y - leaf.y).abs(), leaf.h)
            }
            _ => continue,
        };
        let need = 2. * (separation + 2. * o.corner) - peer_span;
        if need > *span + 1e-6 && need <= limit + 2. * o.corner {
            *span = need;
            changed = true;
        }
    }
    if !changed {
        return;
    }
    let requests = choose_port_sides(scene, &rects, &[], o, None, Some((&sides, false)));
    let mut trial = out.clone();
    for (node, &r) in scene.nodes.iter().zip(&rects) {
        trial.nodes.insert(node.id.clone(), r);
    }
    if assign_ports(
        scene,
        o,
        &requests,
        &rects,
        &[(None, None); 32][..n],
        PortAlignment::Facing,
        &mut trial,
    )
    .is_ok()
    {
        try_bundle(scene, o, out, trial, None);
    } else {
        out.shape_search_states += 1;
    }
}

/// At the turn of a folded chain the two horizontal runs can leave a
/// whole column occupied by just one step. Try dropping that step into
/// the gap between the rows. Both links must fit on the same vertical
/// line, without moving the banks or changing any other port.
pub(super) fn align_fold(scene: &SceneGraph, o: &LayoutOptions, out: &mut Layout) {
    if scene.nodes.len() > 32 || scene.edges.len() > 64 {
        return;
    }
    for node in &scene.nodes {
        if out.shape_search_states >= o.shape_budget {
            return;
        }
        let mut incoming = scene.edges.iter().filter(|e| e.target.node == node.id);
        let mut outgoing = scene.edges.iter().filter(|e| e.source.node == node.id);
        let (Some(a), Some(b)) = (incoming.next(), outgoing.next()) else {
            continue;
        };
        if incoming.next().is_some()
            || outgoing.next().is_some()
            || a.source.node == b.target.node
            || a.kind.reversible()
            || b.kind.reversible()
        {
            continue;
        }
        let outer = out.ports[&port_key(a, true)].side;
        let enter = out.ports[&port_key(a, false)].side;
        let leave = out.ports[&port_key(b, true)].side;
        if !matches!(outer, Side::E | Side::W)
            || out.ports[&port_key(b, false)].side != outer
            || !matches!((enter, leave), (Side::N, Side::S) | (Side::S, Side::N))
        {
            continue;
        }
        let start = out.nodes[&a.source.node];
        let end = out.nodes[&b.target.node];
        let lo = start.left().max(end.left()) + o.corner;
        let hi = start.right().min(end.right()) - o.corner;
        if lo > hi {
            continue;
        }
        let x = ((start.x + end.x) * 0.5).clamp(lo, hi);
        // Give the two straight runs equal room unless a branch needs
        // that space. The original row is still an option in that case.
        let y = (start.bottom().min(end.bottom()) + start.top().max(end.top())) * 0.5;
        let original = out.nodes[&node.id].y;
        for row in [y, original] {
            let mut trial = out.clone();
            let middle = trial.nodes.get_mut(&node.id).unwrap();
            middle.x = x;
            middle.y = row;
            for edge in [a, b] {
                for (source, ep, side) in
                    [(true, &edge.source, leave), (false, &edge.target, enter)]
                {
                    let key = port_key(edge, source);
                    let r = trial.nodes[&ep.node];
                    let p = PortPlacement::at(
                        scene.node(&ep.node).unwrap(),
                        r,
                        side,
                        x - r.left(),
                        &key,
                        o,
                    );
                    trial.ports.insert(key, p);
                }
            }
            if try_bundle(scene, o, out, trial, Some([a, b]))
                || (original - y).abs() < 1e-6
                || out.shape_search_states >= o.shape_budget
            {
                break;
            }
        }
    }
}

fn try_bundle(
    scene: &SceneGraph,
    o: &LayoutOptions,
    out: &mut Layout,
    mut trial: Layout,
    fold: Option<[&Edge; 2]>,
) -> bool {
    out.shape_search_states += 1;
    trial.shape_search_states = out.shape_search_states;
    trial.labels.clear();
    if !crate::routing::coordinate_fan(scene, o, &mut trial)
        || validate_geometry(scene, &trial, o).is_err()
    {
        return false;
    }
    let Ok(labels) = crate::labels::place(scene, o, &trial) else {
        return false;
    };
    trial.labels = labels;
    let cost = energy::evaluate(scene, o, out);
    let before = crate::render::bounds(scene, out);
    let improves = |trial: &Layout| {
        let work = energy::evaluate(scene, o, trial);
        let after = crate::render::bounds(scene, trial);
        let gaps = |l: &Layout| l.labels.iter().filter(|p| p.knockout).count();
        // On a measured screen the energy already prices both axes.
        // A slightly taller junction can straighten a whole bank. Final
        // selection also checks fitted type against the original drawing.
        work.bends < cost.bends
            && (fold.is_none() || gaps(trial) <= gaps(out) && validate(scene, trial, o).is_ok())
            && (o.viewport.is_some()
                || after.w <= before.w + 1e-5
                    && (after.h <= before.h + 1e-5
                        || fold.is_some() && o.page_scale(after) > o.page_scale(before)))
            && energy::improves(
                scene,
                trial,
                work,
                &cost,
                crate::labels::caption_defects(out),
            )
    };
    if let Some([a, b]) = fold {
        // Keep the two captions in reading order along one side of the
        // column, clear of the incoming and outgoing branches.
        let inner = -out.ports[&port_key(a, true)].side.normal().0;
        for side in [inner, -inner] {
            let mut centered = trial.clone();
            if crate::labels::place_beside(&mut centered, a, side, None)
                && crate::labels::place_beside(&mut centered, b, side, None)
                && improves(&centered)
            {
                *out = centered;
                return true;
            }
        }
    }
    if improves(&trial) {
        *out = trial;
        return true;
    }
    false
}
