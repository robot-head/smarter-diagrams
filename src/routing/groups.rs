//! Finishing passes for freshly arranged groups with free routes.
use super::*;

struct Alternative {
    cost: f64,
    ends: [PortPlacement; 2],
    route: Route,
}

impl Alternative {
    fn attach(&self, draft: &mut Layout) {
        for p in &self.ends {
            draft.ports.insert(p.key.clone(), p.clone());
        }
        draft
            .routes
            .insert(self.route.edge.clone(), self.route.clone());
    }
}

// Both links are absent from the draft. Search each against the same
// fixed background. Keep the original ports and the nearest open slot
// to the center of each other free face. At most 2 * 4 * 4 route searches.
fn alternatives(
    scene: &SceneGraph,
    o: &LayoutOptions,
    original: &Layout,
    draft: &mut Layout,
    e: &Edge,
) -> Vec<Alternative> {
    use Side::*;
    let ends = |source| {
        let ep = if source { &e.source } else { &e.target };
        let old = &original.ports[&port_key(e, source)];
        let mut ports = vec![old.clone()];
        for side in [N, S, W, E] {
            if side == old.side {
                continue;
            }
            if let Some(p) = slots_for_face(scene, o, draft, e, (ep, old), side)
                .into_iter()
                .flatten()
                .next()
            {
                ports.push(p);
            }
        }
        ports
    };
    let threshold = (o.stub * 0.75).min(o.lane_spacing * 1.5) - 1e-6;
    let mut routes = Vec::new();
    let targets = ends(false);
    for a in ends(true) {
        draft.ports.insert(a.key.clone(), a.clone());
        for b in &targets {
            draft.ports.insert(b.key.clone(), b.clone());
            let Ok((route, _)) =
                route_single_edge(scene, o, None, draft, e, &CongestionHistory::default())
            else {
                continue;
            };
            let path = &route.points;
            if route_conflict_counts(scene, draft, &e.id, path) == (0, 0)
                && crate::labels::interior_micro_jog_count(path, threshold) == 0
                && route_geometry_valid(scene, draft, e, &route, o.margin)
            {
                let bends = coalesced(path).len().saturating_sub(2);
                let cost = polyline_length(path) / o.grid * o.weights.length
                    + bends as f64 * o.weights.bend;
                routes.push(Alternative {
                    cost,
                    ends: [a.clone(), b.clone()],
                    route,
                });
            }
        }
    }
    routes.stable_sort_by(|a, b| a.cost.total_cmp(&b.cost));
    routes
}

/// A return and its forward link can trap each other against a group
/// wall. Moving either alone would introduce a crossing. Try one such
/// pair, keeping the old drawing until a complete replacement is valid.
pub(crate) fn shorten_pair(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) {
    let owners = |e: &Edge| {
        let a = scene.node(&e.source.node)?.parent.as_deref();
        let b = scene.node(&e.target.node)?.parent.as_deref();
        (a != b
            && !e.id.starts_with("summary:")
            && e.source.port.is_none()
            && e.target.port.is_none()
            && e.source.constraint == PortConstraint::Free
            && e.target.constraint == PortConstraint::Free)
            .then_some((a, b))
    };
    let mut detours = scene.edges.iter().filter(|e| {
        if owners(e).is_none() {
            return false;
        }
        let path = &l.routes[&e.id].points;
        coalesced(path).len() >= 6
            && polyline_length(path) >= 1.6 * path[0].manhattan_distance(*path.last().unwrap())
    });
    let Some(edge) = detours.next() else {
        return;
    };
    let (a, b) = owners(edge).unwrap();
    // Two long detours around a common branch can also trap each
    // other, even if their other ends are in different groups.
    let peer = if a.is_some() && b.is_some() {
        scene.edges.iter().find(|f| owners(f) == Some((b, a)))
    } else {
        None
    };
    let Some(peer) = peer.or_else(|| detours.next()) else {
        return;
    };
    if route_crossings_and_overlaps(scene, l).0 > 0 {
        return;
    }
    let mut draft = l.clone();
    draft.labels.clear();
    let released = [edge, peer].map(|e| {
        draft.routes.remove(&e.id);
        [port_key(e, true), port_key(e, false)]
    });
    draft.ports = draft
        .ports
        .into_iter()
        .filter(|(key, _)| !released.iter().any(|ends| ends.contains(key)))
        .collect_tree();
    // Keep both searches independent, including their choice of slots.
    let fixed = draft.ports.clone();
    let first = alternatives(scene, o, l, &mut draft, edge);
    draft.ports = fixed;
    let second = alternatives(scene, o, l, &mut draft, peer);
    let mut best = geometry_score(scene, o, l);
    let mut best_path = f64::INFINITY;
    for a in first {
        for b in &second {
            // The inner list is sorted by length and bend cost. Once
            // an improvement is found, try only simpler pairs.
            if a.cost + b.cost >= best_path - 1e-6 {
                break;
            }
            a.attach(&mut draft);
            b.attach(&mut draft);
            if route_conflict_counts(scene, &draft, &peer.id, &b.route.points) != (0, 0)
                || validate_geometry(scene, &draft, o).is_err()
            {
                continue;
            }
            if let Ok(labels) = crate::labels::place(scene, o, &draft) {
                draft.labels = labels;
                let score = geometry_score(scene, o, &draft);
                if score < best - 1e-6
                    && crate::labels::caption_defects(&draft) == [0; 3]
                    && crate::labels::placements_clear(scene, &draft)
                {
                    best = score;
                    best_path = a.cost + b.cost;
                    *l = draft.clone();
                }
            }
        }
    }
}

// Include every nearby parallel border. A connector that passes an
// owner on either end can otherwise move away from one and onto the other.
fn wall_span(
    scene: &SceneGraph,
    l: &Layout,
    a: Point,
    b: Point,
    o: &LayoutOptions,
    gap: f64,
) -> Option<(bool, f64, f64, f64)> {
    let h = (a.y - b.y).abs() < 1e-6;
    let (at, x, y) = if h { (a.y, a.x, b.x) } else { (a.x, a.y, b.y) };
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut closest = gap;
    let mut above = false;
    for n in scene.nodes.iter().filter(|n| n.container) {
        let r = l.nodes[&n.id];
        let (left, right, top, bottom) = if h {
            (r.left(), r.right(), r.top(), r.bottom())
        } else {
            (r.top(), r.bottom(), r.left(), r.right())
        };
        if x.max(y).min(right) - x.min(y).max(left) < o.stub {
            continue;
        }
        for wall in [top, bottom] {
            let d = (wall - at).abs();
            if d < 2. * gap {
                lo = lo.min(wall - at);
                hi = hi.max(wall - at);
                closest = closest.min(d);
                above |= h && wall == top && d < gap;
            }
        }
    }
    if closest >= gap - 1e-6 {
        return None;
    }
    // At the top, prefer the clear band above the owner's heading.
    Some((above || lo + hi >= 0., lo, hi, closest))
}

pub(crate) fn space_walls(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) {
    let gap = o.stub.min(2. * o.margin);
    let margin = gap.min(o.margin);
    let mut budget = 12;
    let threshold = (o.stub * 0.75).min(o.lane_spacing * 1.5) - 1e-6;
    // The first sweep can open a lane for a strand that was boxed in
    // by an outer return. Revisit tight gaps at the normal margin.
    for gap in [gap, margin] {
        for e in &scene.edges {
            let mut run = coalesced(&l.routes[&e.id].points);
            // Prefer moving a channel. For the smaller margin, a
            // free port can slide on its face as well. shift_runs
            // checks constraints, ordering, pitch and shape contact.
            let inset = usize::from(gap > margin || e.id.starts_with("summary:"));
            for i in inset..run.len().saturating_sub(1 + inset) {
                let (a, b) = (run[i], run[i + 1]);
                let h = (a.y - b.y).abs() < 1e-6;
                let mut limit = wall_span(scene, l, a, b, o, gap);
                // A shallow step next to a wall can leave the next
                // corner barely visible. Extend its short leg as well.
                if limit.is_none() && gap > margin {
                    for (p, q) in [(run[i - 1], a), (run[i + 2], b)] {
                        let delta = if h { p.y - q.y } else { p.x - q.x };
                        if delta.abs() < threshold {
                            limit = Some((delta >= 0., delta, delta, margin));
                        }
                    }
                }
                let Some((low, lo, hi, closest)) = limit else {
                    continue;
                };
                let offsets = if low {
                    [lo - gap, hi + gap]
                } else {
                    [hi + gap, lo - gap]
                };
                for shift in offsets {
                    if budget == 0 {
                        return;
                    }
                    budget -= 1;
                    let Some(mut trial) =
                        shift_runs(scene, o, l, h, shift, vec![(e, run.clone(), vec![i])])
                    else {
                        continue;
                    };
                    let points = &trial.routes[&e.id].points;
                    if crate::labels::interior_micro_jog_count(points, threshold) > 0 {
                        continue;
                    }
                    let next = coalesced(points);
                    if next.len() != run.len()
                        || wall_span(scene, &trial, next[i], next[i + 1], o, margin.max(closest))
                            .is_some()
                    {
                        continue;
                    }
                    if let Ok(labels) = crate::labels::place(scene, o, &trial) {
                        trial.labels = labels;
                        if crate::labels::caption_defects(&trial)
                            <= crate::labels::caption_defects(l)
                            && crate::labels::placements_clear(scene, &trial)
                            && geometry_score(scene, o, &trial)
                                <= geometry_score(scene, o, l) + o.weights.bend
                            && validate_geometry(scene, &trial, o).is_ok()
                        {
                            run = next;
                            *l = trial;
                            break;
                        }
                    }
                }
            }
        }
    }
}
