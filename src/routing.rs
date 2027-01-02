//! Direction-state A* on an orthogonal visibility lattice and conservative channel nudging.
use crate::collections::{OrderedMap, OrderedSet, StableSort};
use crate::{
    Error,
    layout::*,
    model::*,
    spatial::{self, Indexed, RectIndex},
};
use std::{cmp::Ordering, collections::BinaryHeap};

pub(crate) mod groups;

#[derive(Clone, Copy)]
struct Queue {
    f: f64,
    priority: f64,
    g: f64,
    point: Point,
    state: usize,
}
impl Queue {
    fn new(f: f64, g: f64, point: Point, state: usize) -> Self {
        // Quantize once at insertion. The exact score is still needed for
        // pruning. Keeping the key as a float avoids integer saturation for
        // large costs and preserves ordering outside the near-tie range.
        let priority = if f.abs() <= 1e9 {
            let rounded = (f * 1e6).round();
            if rounded == 0. { 0. } else { rounded / 1e6 }
        } else {
            f
        };
        Self {
            f,
            priority,
            g,
            point,
            state,
        }
    }
}
impl PartialEq for Queue {
    fn eq(&self, b: &Self) -> bool {
        self.cmp(b) == Ordering::Equal
    }
}
impl Eq for Queue {}
impl PartialOrd for Queue {
    fn partial_cmp(&self, b: &Self) -> Option<Ordering> {
        Some(self.cmp(b))
    }
}
impl Ord for Queue {
    fn cmp(&self, b: &Self) -> Ordering {
        b.priority
            .total_cmp(&self.priority)
            .then_with(|| self.g.total_cmp(&b.g))
            // Preserve the tie order across the origin. Float bit patterns
            // reverse the ordering of negative coordinates.
            .then_with(|| b.point.x.total_cmp(&self.point.x))
            .then_with(|| b.point.y.total_cmp(&self.point.y))
            .then_with(|| (b.state % 4).cmp(&(self.state % 4)))
            .then_with(|| b.state.cmp(&self.state))
    }
}
fn stub_pairs(l: &Layout, e: &Edge) -> Vec<(Point, Point)> {
    [port_key(e, true), port_key(e, false)]
        .into_iter()
        .filter_map(|k| l.ports.get(&k).map(|p| (p.point, p.stub)))
        .collect()
}
fn endpoint_obstacles(scene: &SceneGraph, l: &Layout, e: &Edge, margin: f64) -> Vec<Rect> {
    let src_anc = ancestors(scene, &e.source.node);
    let dst_anc = ancestors(scene, &e.target.node);
    let mut out = Vec::new();
    for id in [&e.source.node, &e.target.node] {
        // Ancestor containers (e.g. C in C -> C.child) enclose the other endpoint
        // and must never be treated as solid interior boxes.
        if !src_anc.contains(id) && !dst_anc.contains(id) {
            let r = l.nodes[id].inflate(margin);
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}
fn strict_lca(scene: &SceneGraph, a: &str, b: &str) -> Option<String> {
    let na = parent_ids(scene, a).count();
    let nb = parent_ids(scene, b).count();
    // Align the two paths by depth. The first shared parent is
    // the innermost enclosure both endpoints have in common.
    parent_ids(scene, a)
        .skip(na.saturating_sub(nb))
        .zip(parent_ids(scene, b).skip(nb.saturating_sub(na)))
        .find_map(|(x, y)| (x == y).then(|| x.to_owned()))
}
fn carve_rect_for_stubs(rect: Rect, stubs: &[(Point, Point)], margin: f64) -> Vec<Rect> {
    let mut pieces = vec![rect];
    let aperture = margin.max(8.);
    for &(p, s) in stubs {
        let mut next = Vec::new();
        for r in pieces {
            if !r.blocks(p, s) && !r.contains(p) && !r.contains(s) {
                next.push(r);
                continue;
            }
            if (p.x - s.x).abs() < 1e-6 {
                let cut_l = p.x - aperture;
                let cut_r = p.x + aperture;
                if cut_l > r.left() + 1. {
                    let w = cut_l - r.left();
                    next.push(Rect::new(r.left() + w / 2., r.y, w, r.h));
                }
                if r.right() > cut_r + 1. {
                    let w = r.right() - cut_r;
                    next.push(Rect::new(cut_r + w / 2., r.y, w, r.h));
                }
            } else {
                let cut_t = p.y - aperture;
                let cut_b = p.y + aperture;
                if cut_t > r.top() + 1. {
                    let h = cut_t - r.top();
                    next.push(Rect::new(r.x, r.top() + h / 2., r.w, h));
                }
                if r.bottom() > cut_b + 1. {
                    let h = r.bottom() - cut_b;
                    next.push(Rect::new(r.x, cut_b + h / 2., r.w, h));
                }
            }
        }
        pieces = next;
    }
    pieces
        .into_iter()
        .filter(|r| {
            r.w > 1.
                && r.h > 1.
                && !stubs
                    .iter()
                    .any(|&(p, s)| r.blocks(p, s) || r.contains(p) || r.contains(s))
        })
        .collect()
}
pub fn obstacles(scene: &SceneGraph, l: &Layout, e: &Edge, margin: f64) -> Vec<Rect> {
    obstacles_in(scene, l, e, margin, None)
}

// Search needs every obstacle. For an existing path, only the boxes
// within its inflated envelope can invalidate a segment.
fn obstacles_in(
    scene: &SceneGraph,
    l: &Layout,
    e: &Edge,
    margin: f64,
    near: Option<(&RectIndex, Rect)>,
) -> Vec<Rect> {
    let mut exclude = ancestors(scene, &e.source.node);
    exclude.extend(ancestors(scene, &e.target.node));
    let stubs = stub_pairs(l, e);
    let mut bodies = Vec::new();
    let mut bands = Vec::new();
    let mut visit = |n: &Node| {
        let r = l.nodes[&n.id];
        let excluded = n.id == e.source.node || n.id == e.target.node || exclude.contains(&n.id);
        if !excluded {
            bodies.push(r.inflate(margin));
        } else if let Some(header) = container_header_rect_with_ports(n, r, &l.ports) {
            bands.extend(carve_rect_for_stubs(
                header.inflate(margin / 2.),
                &stubs,
                margin,
            ));
        }
        if let Some(title) = sql_table_title_rect(n, r) {
            if excluded {
                bands.extend(carve_rect_for_stubs(
                    title.inflate(margin / 2.),
                    &stubs,
                    margin,
                ));
            } else {
                bands.push(title.inflate(margin));
            }
        }
    };
    if let Some((index, bounds)) = near {
        for entry in index.hits(bounds.inflate(margin + 1e-6)) {
            visit(&scene.nodes[entry.id]);
        }
    } else {
        for n in &scene.nodes {
            visit(n);
        }
    }
    bodies.extend(bands);
    if let Some(lca) = strict_lca(scene, &e.source.node, &e.target.node)
        && let Some(c_rect) = l.nodes.get(&lca).copied()
    {
        let mut inner = c_rect.inflate(-margin);
        if inner.w > 2. && inner.h > 2. {
            let mut min_x = inner.left();
            let mut max_x = inner.right();
            let mut min_y = inner.top();
            let mut max_y = inner.bottom();
            for &(p, s) in &stubs {
                for pt in [p, s] {
                    min_x = min_x.min(pt.x);
                    max_x = max_x.max(pt.x);
                    min_y = min_y.min(pt.y);
                    max_y = max_y.max(pt.y);
                }
            }
            inner = Rect::new(
                (min_x + max_x) / 2.,
                (min_y + max_y) / 2.,
                max_x - min_x,
                max_y - min_y,
            );
            let wall_t = margin.max(8.);
            let outer = inner.inflate(wall_t);
            let walls = [
                Rect::new(
                    outer.x,
                    (outer.top() + inner.top()) / 2.,
                    outer.w,
                    inner.top() - outer.top(),
                ),
                Rect::new(
                    outer.x,
                    (inner.bottom() + outer.bottom()) / 2.,
                    outer.w,
                    outer.bottom() - inner.bottom(),
                ),
                Rect::new(
                    (outer.left() + inner.left()) / 2.,
                    outer.y,
                    inner.left() - outer.left(),
                    outer.h,
                ),
                Rect::new(
                    (inner.right() + outer.right()) / 2.,
                    outer.y,
                    outer.right() - inner.right(),
                    outer.h,
                ),
            ];
            for w in walls {
                if !stubs
                    .iter()
                    .any(|&(p, s)| w.blocks(p, s) || w.contains(p) || w.contains(s))
                {
                    bodies.push(w);
                }
            }
        }
    }
    bodies
}
/// Opposite elbows can form a false four-way junction without any
/// positive-length overlap or proper crossing. A deliberate fork at a
/// shared port has one arm in common, so only count opposite quadrants.
pub(crate) fn touching_elbows(a: &[Point], b: &[Point]) -> bool {
    for p in a.windows(3) {
        let mid = p[1];
        for q in b.windows(3) {
            if mid.manhattan_distance(q[1]) < 1e-6
                && (p[0].x + p[2].x - 2. * mid.x) * (q[0].x + q[2].x - 2. * mid.x) < 0.
                && (p[0].y + p[2].y - 2. * mid.y) * (q[0].y + q[2].y - 2. * mid.y) < 0.
            {
                return true;
            }
        }
    }
    false
}

pub(crate) fn route_crossings_and_overlaps(
    scene: &SceneGraph,
    l: &Layout,
) -> (usize, usize, OrderedSet<String>, Vec<Point>) {
    let coalesced_routes: Vec<(&str, Vec<Point>)> = scene
        .edges
        .iter()
        .filter_map(|e| {
            l.routes
                .get(&e.id)
                .map(|r| (e.id.as_str(), coalesced(&r.points)))
        })
        .collect();
    let mut crossings = 0;
    let mut overlaps = 0;
    let mut crossed = OrderedSet::new();
    let mut cross_pts = Vec::new();
    for (i, (id_a, a)) in coalesced_routes.iter().enumerate() {
        for (id_b, b) in &coalesced_routes[i + 1..] {
            let mut pair_conflict = false;
            for p in a.windows(2) {
                for q in b.windows(2) {
                    if proper_crossing(p[0], p[1], q[0], q[1]) {
                        crossings += 1;
                        pair_conflict = true;
                        let pt = if (p[0].y - p[1].y).abs() < 1e-6 {
                            Point::new(q[0].x, p[0].y)
                        } else {
                            Point::new(p[0].x, q[0].y)
                        };
                        cross_pts.push(pt);
                    } else if unwanted_overlap(scene, l, id_a, id_b, p, q) > 1e-6 {
                        overlaps += 1;
                        pair_conflict = true;
                        let pt = Point::new((p[0].x + p[1].x) / 2., (p[0].y + p[1].y) / 2.);
                        cross_pts.push(pt);
                    }
                }
            }
            if pair_conflict {
                crossed.insert((*id_a).to_string());
                crossed.insert((*id_b).to_string());
            }
        }
    }
    (crossings, overlaps, crossed, cross_pts)
}
fn is_perimeter_wrap(l: &Layout, e: &Edge, r: &Route) -> bool {
    let c = coalesced(&r.points);
    if c.len() < 8 {
        return false;
    }
    let a = &l.ports[&port_key(e, true)];
    let b = &l.ports[&port_key(e, false)];
    let direct_manhattan = a.point.manhattan_distance(b.point);
    polyline_length(&r.points) > 2.8 * direct_manhattan.max(120.) + 180.
}
fn perimeter_wrap_count(scene: &SceneGraph, l: &Layout) -> usize {
    scene
        .edges
        .iter()
        .filter(|e| {
            l.routes
                .get(&e.id)
                .is_some_and(|r| is_perimeter_wrap(l, e, r))
        })
        .count()
}
fn polyline_length(points: &[Point]) -> f64 {
    points.windows(2).map(|p| p[0].distance(p[1])).sum()
}
fn route_total_length(routes: &OrderedMap<String, Route>) -> f64 {
    routes.values().map(|r| polyline_length(&r.points)).sum()
}

/// The initial pass can reuse a route and tries harder before reporting
/// an infeasible edge. A failed reroute can keep the existing drawing.
enum RoutingPass<'a> {
    Initial(Option<&'a Layout>),
    Trial,
}

fn route_single_edge(
    scene: &SceneGraph,
    o: &LayoutOptions,
    pass: RoutingPass<'_>,
    l: &Layout,
    e: &Edge,
    history: &CongestionHistory,
) -> Result<(Route, bool), Error> {
    let a = l.ports[&port_key(e, true)].clone();
    let b = l.ports[&port_key(e, false)].clone();
    let annotations = effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref());
    if let RoutingPass::Initial(Some(old)) = pass
        && old.ports.get(&a.key) == Some(&a)
        && old.ports.get(&b.key) == Some(&b)
        && annotations.is_empty()
        && let Some(r) = old.routes.get(&e.id)
        && route_is_valid(scene, l, e, r, o.margin)
        && {
            let (cur_cnt, cur_sev) = route_proximity_penalty(l, &e.id, &r.points, o.lane_spacing);
            let (old_cnt, old_sev) = route_proximity_penalty(old, &e.id, &r.points, o.lane_spacing);
            cur_cnt <= old_cnt && cur_sev <= old_sev + 1e-3
        }
    {
        return Ok((r.clone(), true));
    }
    let base_obs = obstacles(scene, l, e, o.margin);
    let mut obs = base_obs.clone();
    // Interior route cannot re-enter non-ancestor endpoint boxes after their mandatory stub.
    for ep_box in endpoint_obstacles(scene, l, e, o.margin) {
        if !obs.contains(&ep_box) {
            obs.push(ep_box);
        }
    }
    // Future mandatory shafts are congestion costs, not hard obstacles:
    // explicit geometry may require a crossing, but must stay feasible.
    let mut congestion = std::borrow::Cow::Borrowed(l);
    let mut unrouted_ports = OrderedSet::new();
    let can_share =
        e.source.port.is_some() || e.target.port.is_some() || e.id.starts_with("summary:");
    for other in &scene.edges {
        if other.id == e.id {
            continue;
        }
        if !l.routes.contains_key(&other.id) {
            unrouted_ports.insert(port_key(other, true));
            unrouted_ports.insert(port_key(other, false));
        } else if can_share {
            // A* starts beyond the mandatory stub. A branch can leave a
            // shared port along the existing exit, then turn on a new lane.
            // Keep every subsequent run in the congestion calculation.
            let same = |key: &str| key == a.key || key == b.key;
            let from = same(&port_key(other, true));
            let to = same(&port_key(other, false));
            if from != to {
                let route = congestion.to_mut().routes.get_mut(&other.id).unwrap();
                let runs = coalesced(&route.points);
                if runs.len() >= 2 {
                    let start = usize::from(from);
                    route.points = runs[start..runs.len() - usize::from(to)].to_vec();
                }
            }
        }
    }
    for key in &unrouted_ports {
        if key == &a.key || key == &b.key {
            continue;
        }
        if let Some(p) = l.ports.get(key) {
            congestion.to_mut().routes.insert(
                format!("@reserved-port:{key}"),
                Route {
                    edge: key.clone(),
                    points: vec![p.point, p.stub],
                },
            );
        }
    }
    let channel = annotations
        .iter()
        .find(|a| a.name == "route")
        .and_then(|a| a.attrs.get("channel_x"))
        .and_then(|v| number(&v.text))
        .map(|n| n * o.grid);
    if channel.is_some_and(|x| !x.is_finite()) {
        return Err(Error::Layout(
            "route channel exceeds finite coordinate range".into(),
        ));
    }
    let (nx, ny) = a.side.normal();
    let distance = (b.point.x - a.point.x) * nx + (b.point.y - a.point.y) * ny;
    let max_stub_span = a.point.distance(a.stub) + b.point.distance(b.stub);
    let tight_straight = channel.is_none()
        && !annotations.iter().any(|a| a.name == "route")
        && dir(a.side) == opposite(dir(b.side))
        && distance >= 8. - 1e-6
        && ((b.point.x - a.point.x) * ny - (b.point.y - a.point.y) * nx).abs() < 1e-6
        && distance < max_stub_span - 1e-6
        && !base_obs.iter().any(|r| r.blocks(a.point, b.point));
    // A facing pair has a continuous, balanced corridor. Visibility-grid
    // tie breaking must not move its elbow between unrelated lattice lines.
    let balanced = if channel.is_none()
        && !annotations.iter().any(|a| a.name == "route")
        && dir(a.side) == opposite(dir(b.side))
        && distance >= max_stub_span - 1e-6
    {
        let points = balanced_points(&a, &b);
        let proposed = Route {
            edge: e.id.clone(),
            points,
        };
        route_is_valid(scene, l, e, &proposed, o.margin)
            .then(|| proposed.points[1..proposed.points.len() - 1].to_vec())
    } else {
        None
    };
    let clear_balanced = balanced.as_ref().filter(|points| {
        let balanced_segs = build_existing_segments(&congestion, 1.0, history);
        points.windows(2).enumerate().all(|(idx, p)| {
            let nd = if (p[0].y - p[1].y).abs() < 1e-6 {
                if p[1].x >= p[0].x { 0 } else { 2 }
            } else if p[1].y >= p[0].y {
                1
            } else {
                3
            };
            let prev = if idx > 0 { Some(points[idx - 1]) } else { None };
            let prev_d = if let Some(pr) = prev {
                if (pr.y - p[0].y).abs() < 1e-6 {
                    if p[0].x >= pr.x { 0 } else { 2 }
                } else if p[0].y >= pr.y {
                    1
                } else {
                    3
                }
            } else {
                dir(a.side)
            };
            let step_ctx = StepCostCtx {
                start: a.stub,
                target: b.stub,
                segs: &balanced_segs,
                hotspots: &history.hotspots,
                min_lane_spacing: o.lane_spacing.max(0.0),
                pref_lane_spacing: o.lane_spacing.max(12.0),
            };
            step_route_cost(p[0], p[1], prev_d, nd, prev, &step_ctx) < 1e-6
        })
    });
    let route_inner = if tight_straight {
        Vec::new()
    } else if let Some(points) = clear_balanced {
        points.clone()
    } else if let Some(x) = channel {
        let p = Point::new(x, a.stub.y);
        let q = Point::new(x, b.stub.y);
        if obs
            .iter()
            .any(|r| r.contains(p) || r.contains(q) || r.blocks(p, q))
        {
            return Err(Error::Layout(format!(
                "locked route channel for {} is obstructed",
                e.id
            )));
        }
        let channel_direction = if q.y >= p.y { 1 } else { 3 };
        let mut one = search_with_history(
            a.stub,
            p,
            dir(a.side),
            channel_direction,
            &obs,
            &congestion,
            o,
            history,
            None,
        )?;
        let two = search_with_history(
            q,
            b.stub,
            channel_direction,
            opposite(dir(b.side)),
            &obs,
            &congestion,
            o,
            history,
            None,
        )?;
        one.push(q);
        one.extend(two.into_iter().skip(1));
        one
    } else {
        let endpoint_bounds = endpoint_obstacles(scene, l, e, 0.)
            .into_iter()
            .reduce(Rect::union);
        search_with_history(
            a.stub,
            b.stub,
            dir(a.side),
            opposite(dir(b.side)),
            &obs,
            &congestion,
            o,
            history,
            endpoint_bounds,
        )
        .or_else(|error| balanced.clone().ok_or(error))?
    };
    let mut points = vec![a.point];
    points.extend(route_inner);
    points.push(b.point);
    dedup_points(&mut points);
    if let Some(annotation) = annotations.iter().find(|a| a.name == "route")
        && let (Some(index), Some(lane)) = (
            value(&annotation.attrs, "segment"),
            value(&annotation.attrs, "lane"),
        )
    {
        let index = index as usize;
        if index == 0 || index >= points.len().saturating_sub(2) || !(lane * o.grid).is_finite() {
            return Err(Error::Layout(
                "only internal route segments can be nudged".into(),
            ));
        }
        let horizontal = (points[index].y - points[index + 1].y).abs() < 1e-6;
        for point in &mut points[index..=index + 1] {
            if horizontal {
                point.y = lane * o.grid;
            } else {
                point.x = lane * o.grid;
            }
        }
        let valid_stub = |port: &PortPlacement, tip: Point| {
            let (nx, ny) = port.side.normal();
            let dx = tip.x - port.point.x;
            let dy = tip.y - port.point.y;
            dx * nx + dy * ny >= o.margin - 1e-6 && (dx * ny - dy * nx).abs() < 1e-6
        };
        if !valid_stub(&a, points[1])
            || !valid_stub(&b, points[points.len() - 2])
            || points.windows(2).enumerate().any(|(i, p)| {
                let diagonal = (p[0].x - p[1].x).abs() > 1e-6 && (p[0].y - p[1].y).abs() > 1e-6;
                diagonal
                    || if i == 0 || i + 2 == points.len() {
                        base_obs.iter().any(|r| r.blocks(p[0], p[1]))
                    } else {
                        obs.iter().any(|r| r.blocks(p[0], p[1]))
                    }
            })
        {
            return Err(Error::Layout(
                "route nudge violates an obstacle or mandatory port stub".into(),
            ));
        }
    }
    // Keep explicit port stub points even when collinear, so geometry consumers can inspect them.
    let mut route = Route {
        edge: e.id.clone(),
        points,
    };
    if !route_is_valid(scene, l, e, &route, o.margin)
        && let Some(points) = balanced
    {
        let mut pts = [vec![a.point], points, vec![b.point]].concat();
        dedup_points(&mut pts);
        if route_conflict_counts(scene, l, &e.id, &pts).1 == 0 {
            route.points = pts;
        }
    }
    if !route_is_valid(scene, l, e, &route, o.margin)
        && !annotations.iter().any(|a| a.name == "route")
    {
        // Congestion costs can favor a direction-state walk that revisits
        // a vertex. Keep the simple geometry contract before aesthetics.
        let retry = |obstacles: &[Rect], routed: &Layout| {
            let points = search(
                a.stub,
                b.stub,
                dir(a.side),
                opposite(dir(b.side)),
                obstacles,
                routed,
                o,
            )
            .ok()?;
            let mut candidate = Route {
                edge: e.id.clone(),
                points: [vec![a.point], points, vec![b.point]].concat(),
            };
            dedup_points(&mut candidate.points);
            route_is_valid(scene, l, e, &candidate, o.margin).then_some(candidate)
        };
        let mut clear = l.clone();
        clear.routes.clear();
        if let Some(candidate) = retry(&obs, &clear) {
            return Ok((candidate, false));
        }
        if matches!(pass, RoutingPass::Initial(_)) {
            // The shortest clear path may share a run with an earlier
            // edge. Restore congestion, but forbid cutting across our
            // own exit or arrow. Leave each tip on the boundary so the
            // edge can turn there or continue straight.
            for port in [&a, &b] {
                let mut stub = spatial::span(port.point, port.stub);
                if stub.w == 0. {
                    stub.w = 2. * o.margin.max(1.);
                } else {
                    stub.h = 2. * o.margin.max(1.);
                }
                obs.push(stub);
            }
            if let Some(candidate) = retry(&obs, &congestion) {
                return Ok((candidate, false));
            }
        }
    }
    if !route_is_valid(scene, l, e, &route, o.margin) {
        return Err(Error::Layout(format!(
            "route {} cannot preserve its attachments and clearance",
            e.id
        )));
    }
    Ok((route, false))
}
#[allow(clippy::too_many_arguments)]
fn route_pair_crossings(
    scene: &SceneGraph,
    l: &Layout,
    id_a: &str,
    id_b: &str,
    a_pts: &[Point],
    b_pts: &[Point],
    vicinity_centers: &[Point],
    radius: f64,
) -> (usize, usize, usize) {
    let ca = coalesced(a_pts);
    let cb = coalesced(b_pts);
    let mut total_cross = 0;
    let mut stub_cross = 0;
    let mut total_ovlp = 0;
    let count_against = |edge_id: &str,
                         pts: &[Point],
                         total_cross: &mut usize,
                         stub_cross: &mut usize,
                         total_ovlp: &mut usize| {
        for (other_id, other) in &l.routes {
            if other_id == id_a
                || other_id == id_b
                || other_id == edge_id
                || other_id.starts_with("@reserved-")
            {
                continue;
            }
            let co = coalesced(&other.points);
            for p in pts.windows(2) {
                for q in co.windows(2) {
                    if proper_crossing(p[0], p[1], q[0], q[1]) {
                        *total_cross += 1;
                        let pt = if (p[0].y - p[1].y).abs() < 1e-6 {
                            Point::new(q[0].x, p[0].y)
                        } else {
                            Point::new(p[0].x, q[0].y)
                        };
                        if vicinity_centers.iter().any(|c| pt.distance(*c) <= radius) {
                            *stub_cross += 1;
                        }
                    } else if unwanted_overlap(scene, l, edge_id, other_id, p, q) > 1e-6 {
                        *total_ovlp += 1;
                    }
                }
            }
        }
    };
    for p in ca.windows(2) {
        for q in cb.windows(2) {
            if proper_crossing(p[0], p[1], q[0], q[1]) {
                total_cross += 1;
                let pt = if (p[0].y - p[1].y).abs() < 1e-6 {
                    Point::new(q[0].x, p[0].y)
                } else {
                    Point::new(p[0].x, q[0].y)
                };
                if vicinity_centers.iter().any(|c| pt.distance(*c) <= radius) {
                    stub_cross += 1;
                }
            } else if unwanted_overlap(scene, l, id_a, id_b, p, q) > 1e-6 {
                total_ovlp += 1;
            }
        }
    }
    count_against(
        id_a,
        &ca,
        &mut total_cross,
        &mut stub_cross,
        &mut total_ovlp,
    );
    count_against(
        id_b,
        &cb,
        &mut total_cross,
        &mut stub_cross,
        &mut total_ovlp,
    );
    (stub_cross, total_cross, total_ovlp)
}
fn caption_anchors_ok(l: &Layout, edge_id: &str, pts: &[Point]) -> bool {
    let c = coalesced(pts);
    if c.len() < 2 {
        return false;
    }
    for lbl in l.labels.iter().filter(|lbl| lbl.feature == edge_id) {
        let mut best = f64::INFINITY;
        for seg in c.windows(2) {
            let dist = if (seg[0].y - seg[1].y).abs() < 1e-6 {
                let cx = lbl
                    .anchor
                    .x
                    .clamp(seg[0].x.min(seg[1].x), seg[0].x.max(seg[1].x));
                lbl.anchor.distance(Point::new(cx, seg[0].y))
            } else {
                let cy = lbl
                    .anchor
                    .y
                    .clamp(seg[0].y.min(seg[1].y), seg[0].y.max(seg[1].y));
                lbl.anchor.distance(Point::new(seg[0].x, cy))
            };
            best = best.min(dist);
        }
        if best > 160. {
            return false;
        }
    }
    true
}
/// Port-swap trials (each reroutes the pair twice) allowed per `route_all` on
/// graphs with more than 12 edges.
const SWAP_TRIAL_BUDGET: usize = 12;
fn swap_edge_ports(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) -> usize {
    let radius = 4. * o.stub;
    let swappable_endpoint = |ep: &Endpoint| -> bool {
        ep.port.is_none()
            && matches!(
                ep.constraint,
                PortConstraint::Free | PortConstraint::FixedSide { .. }
            )
    };
    let has_fixed_route_or_label = |e: &Edge| -> bool {
        effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref())
            .iter()
            .any(|a| {
                a.name == "route"
                    || (a.name == "label"
                        && (a.attrs.contains_key("x") || a.attrs.contains_key("y")))
            })
    };
    // Index the slots once. Slides and adjacent swaps stay on one
    // face. A swap across faces is only accepted as a final repair.
    #[derive(Clone)]
    struct Slot {
        key: String,
        owner: Option<(usize, bool)>,
    }
    let mut faces = vec![[const { Vec::new() }; 4]; scene.nodes.len()];
    let mut add = |i: usize, key: String, owner| {
        if let Some(p) = l.ports.get(&key) {
            let face = match p.side {
                Side::E => 0,
                Side::W => 1,
                Side::S => 2,
                Side::N => 3,
            };
            faces[i][face].push(Slot { key, owner });
        }
    };
    for (i, n) in scene.nodes.iter().enumerate() {
        for p in n.ports.values() {
            add(i, format!("{}#{}", n.id, p.id), None);
        }
    }
    for (ei, e) in scene.edges.iter().enumerate() {
        let free = !has_fixed_route_or_label(e);
        for (source, ep) in [(true, &e.source), (false, &e.target)] {
            if let Some(i) = scene.index(&ep.node) {
                add(
                    i,
                    port_key(e, source),
                    (free && swappable_endpoint(ep)).then_some((ei, source)),
                );
            }
        }
    }
    for slots in faces.iter_mut().flatten() {
        slots.stable_sort_by(|a, b| a.key.cmp(&b.key));
        // Shared and named ports stay fixed even when every contributing
        // endpoint would be free to move in isolation.
        slots.dedup_by(|a, b| {
            if a.key != b.key {
                return false;
            }
            b.owner = None;
            true
        });
    }
    // At most 4 sweeps; each accepts the first improving swap/slide and restarts.
    let small = scene.edges.len() <= 12;
    let mut trials_left: usize = if small { usize::MAX } else { SWAP_TRIAL_BUDGET };
    let mut tabu = Vec::new();
    let mut total_swaps = 0;
    for _sweep in 0..4 {
        let mut improved = false;
        let (cur_g_cross, cur_g_ovlp, cur_crossed, _) = route_crossings_and_overlaps(scene, l);
        if cur_g_cross == 0 && cur_g_ovlp == 0 {
            break;
        }
        let cur_g_len = route_total_length(&l.routes);
        // Edges worth moving: crossed/overlapping, wrapped (3+ bends) or long detours.
        let involved: Vec<bool> = scene
            .edges
            .iter()
            .map(|e| {
                cur_crossed.contains(&e.id)
                    || l.routes.get(&e.id).is_some_and(|r| {
                        let c = coalesced(&r.points);
                        if c.len() < 2 {
                            return false;
                        }
                        let direct = c[0].manhattan_distance(c[c.len() - 1]);
                        let len: f64 = c.windows(2).map(|p| p[0].distance(p[1])).sum();
                        c.len() >= 5 || (direct >= 48. && len > 2.8 * direct)
                    })
            })
            .collect();
        if !involved.contains(&true) {
            break;
        }
        for (node, body) in faces.iter_mut().zip(&scene.nodes) {
            // A crossing between two links incident on the same body
            // can be removed by exchanging which side they approach.
            // Only consider the two free ends of an isolated crossing.
            let mut across = Vec::new();
            if cur_g_cross == 1 && cur_g_ovlp == 0 && !body.container && body.ports.is_empty() {
                for slot in node.iter().flatten() {
                    if let Some((i, src)) = slot.owner {
                        let edge = &scene.edges[i];
                        let ep = if src { &edge.source } else { &edge.target };
                        if ep.constraint == PortConstraint::Free
                            && cur_crossed.contains(&edge.id)
                            && !edge.id.starts_with("summary:")
                        {
                            across.push(slot.clone());
                        }
                    }
                }
                // More arrows than faces means a dedicated fan has to
                // stack its attachments. Keep the order chosen for the
                // whole fan when trying an exchange across a corner.
                let stacked_fan = node.iter().flatten().count() > node.len()
                    && [false, true].into_iter().any(|out| {
                        node.iter()
                            .flatten()
                            .all(|slot| slot.owner.is_some_and(|(_, src)| src == out))
                    });
                if stacked_fan
                    || across.len() != 2
                    || l.ports[&across[0].key].side == l.ports[&across[1].key].side
                {
                    across.clear();
                }
            }
            for slots in node.iter_mut().chain([&mut across]) {
                if slots.len() < 2
                    || !slots
                        .iter()
                        .any(|s| s.owner.is_some_and(|(i, _)| involved[i]))
                {
                    continue;
                }
                let coord = |s: &Slot| {
                    let port = &l.ports[&s.key];
                    match port.side {
                        Side::N | Side::S => port.point.x,
                        Side::E | Side::W => port.point.y,
                    }
                };
                slots.stable_sort_by(|a, b| coord(a).total_cmp(&coord(b)).then(a.key.cmp(&b.key)));
                for idx in 0..slots.len().saturating_sub(1) {
                    let (Some((ei1, src1)), Some((ei2, src2))) =
                        (slots[idx].owner, slots[idx + 1].owner)
                    else {
                        continue;
                    };
                    if ei1 == ei2 || (!involved[ei1] && !involved[ei2]) {
                        continue;
                    }
                    let e1 = &scene.edges[ei1];
                    let e2 = &scene.edges[ei2];
                    let key1 = &slots[idx].key;
                    let key2 = &slots[idx + 1].key;
                    let p1 = l.ports[key1].clone();
                    let p2 = l.ports[key2].clone();
                    let vicinity = [p1.point, p2.point];
                    let (old_stub_c, old_tot_c, old_ovlp) = route_pair_crossings(
                        scene,
                        l,
                        &e1.id,
                        &e2.id,
                        &l.routes[&e1.id].points,
                        &l.routes[&e2.id].points,
                        &vicinity,
                        radius,
                    );
                    let wrapped_pair = coalesced(&l.routes[&e1.id].points).len() >= 5
                        || coalesced(&l.routes[&e2.id].points).len() >= 5;
                    if old_stub_c == 0 && old_tot_c == 0 && !wrapped_pair {
                        continue;
                    }
                    // Larger graphs: never retry a pair that already failed and
                    // bound the total number of (4-search) swap trials.
                    let pair_id = ((ei1, src1), (ei2, src2));
                    if !small && tabu.contains(&pair_id) {
                        continue;
                    }
                    if trials_left == 0 {
                        return total_swaps;
                    }
                    trials_left -= 1;
                    let old_pair_len = cur_g_len;
                    let mut best_trial: Option<(Layout, usize, usize, usize, usize, f64)> = None;
                    for &(first_e, second_e) in &[(e1, e2), (e2, e1)] {
                        let mut trial = l.clone();
                        if let Some(slot1) = trial.ports.get_mut(key1) {
                            slot1.side = p2.side;
                            slot1.point = p2.point;
                            slot1.stub = p2.stub;
                        }
                        if let Some(slot2) = trial.ports.get_mut(key2) {
                            slot2.side = p1.side;
                            slot2.point = p1.point;
                            slot2.stub = p1.stub;
                        }
                        trial.routes.remove(&e1.id);
                        trial.routes.remove(&e2.id);
                        let Ok((r_first, _)) = route_single_edge(
                            scene,
                            o,
                            RoutingPass::Trial,
                            &trial,
                            first_e,
                            &CongestionHistory::default(),
                        ) else {
                            continue;
                        };
                        trial.routes.insert(first_e.id.clone(), r_first);
                        let Ok((r_second, _)) = route_single_edge(
                            scene,
                            o,
                            RoutingPass::Trial,
                            &trial,
                            second_e,
                            &CongestionHistory::default(),
                        ) else {
                            continue;
                        };
                        trial.routes.insert(second_e.id.clone(), r_second);
                        let r1 = &trial.routes[&e1.id];
                        let r2 = &trial.routes[&e2.id];
                        if !route_is_valid(scene, &trial, e1, r1, o.margin)
                            || !route_is_valid(scene, &trial, e2, r2, o.margin)
                            || !caption_anchors_ok(&trial, &e1.id, &r1.points)
                            || !caption_anchors_ok(&trial, &e2.id, &r2.points)
                        {
                            continue;
                        }
                        // If swapping freed an earlier wrap or bottleneck, let crossed edges reroute too.
                        let cand_len_0 = route_total_length(&trial.routes);
                        if (cur_g_cross > 0 || cur_g_ovlp > 0)
                            && scene.edges.len() <= 12
                            && cur_crossed.len() <= 10
                            && (wrapped_pair || cand_len_0 < old_pair_len - 16.)
                        {
                            let mut cascade = trial.clone();
                            let follow_edges: Vec<&Edge> = scene
                                .edges
                                .iter()
                                .filter(|ce| {
                                    ce.id != e1.id
                                        && ce.id != e2.id
                                        && cur_crossed.contains(&ce.id)
                                        && !has_fixed_route_or_label(ce)
                                })
                                .collect();
                            if !follow_edges.is_empty() {
                                for ce in &follow_edges {
                                    cascade.routes.remove(&ce.id);
                                }
                                let mut cok = true;
                                for ce in &follow_edges {
                                    if let Ok((cr, _)) = route_single_edge(
                                        scene,
                                        o,
                                        RoutingPass::Trial,
                                        &cascade,
                                        ce,
                                        &CongestionHistory::default(),
                                    ) && route_is_valid(scene, &cascade, ce, &cr, o.margin)
                                        && caption_anchors_ok(&cascade, &ce.id, &cr.points)
                                    {
                                        cascade.routes.insert(ce.id.clone(), cr);
                                    } else {
                                        cok = false;
                                        break;
                                    }
                                }
                                if cok {
                                    trial = cascade;
                                }
                            }
                        }
                        let (new_stub_c, new_tot_c, new_ovlp) = route_pair_crossings(
                            scene,
                            &trial,
                            &e1.id,
                            &e2.id,
                            &trial.routes[&e1.id].points,
                            &trial.routes[&e2.id].points,
                            &vicinity,
                            radius,
                        );
                        let (g_cross, g_ovlp, _, _) = route_crossings_and_overlaps(scene, &trial);
                        let g_len = route_total_length(&trial.routes);
                        let g_better = g_ovlp < cur_g_ovlp
                            || (g_ovlp == cur_g_ovlp
                                && (g_cross < cur_g_cross
                                    || (g_cross == cur_g_cross
                                        && ((new_stub_c < old_stub_c && new_tot_c <= old_tot_c)
                                            || g_len < cur_g_len - 16.))));
                        let stub_better = new_ovlp <= old_ovlp
                            && g_ovlp <= cur_g_ovlp
                            && g_cross <= cur_g_cross
                            && new_stub_c < old_stub_c
                            && new_tot_c < old_tot_c;
                        let wrap_ok =
                            perimeter_wrap_count(scene, &trial) <= perimeter_wrap_count(scene, l);
                        if (g_better || stub_better)
                            && wrap_ok
                            && (p1.side == p2.side
                                || (g_cross == 0 && g_ovlp == 0 && g_len <= cur_g_len + 64.))
                            && best_trial
                                .as_ref()
                                .is_none_or(|(_, bgo, bgc, btc, bsc, blen)| {
                                    (g_ovlp, g_cross, new_tot_c, new_stub_c)
                                        < (*bgo, *bgc, *btc, *bsc)
                                        || ((g_ovlp, g_cross, new_tot_c, new_stub_c)
                                            == (*bgo, *bgc, *btc, *bsc)
                                            && g_len < *blen - 1e-6)
                                })
                        {
                            best_trial =
                                Some((trial, g_ovlp, g_cross, new_tot_c, new_stub_c, g_len));
                        }
                    }
                    if let Some((accepted, _, _, _, _, _)) = best_trial {
                        *l = accepted;
                        improved = true;
                        total_swaps += 1;
                        break;
                    }
                    if !small {
                        tabu.push(pair_id);
                    }
                }
                if improved {
                    break;
                }
                // Slide a crossed/wrapped port across swappable neighbors on the same face if needed.
                // `l` is unchanged since the sweep began, so the cached conflict state applies.
                if (cur_g_cross > 0 || cur_g_ovlp > 0)
                    && cur_crossed.len() <= 10
                    && scene.edges.len() <= 12
                    && slots.len() >= 3
                    && slots.len() <= 8
                {
                    let mut best_slide: Option<(Layout, usize, usize, f64)> = None;
                    for src_idx in 0..slots.len() {
                        let Some((ei_src, _)) = slots[src_idx].owner else {
                            continue;
                        };
                        let e_src = &scene.edges[ei_src];
                        let src_wrapped = coalesced(&l.routes[&e_src.id].points).len() >= 5;
                        if !cur_crossed.contains(&e_src.id) && !src_wrapped {
                            continue;
                        }
                        for dst_idx in 0..slots.len() {
                            if dst_idx == src_idx || src_idx.abs_diff(dst_idx) <= 1 {
                                continue;
                            }
                            let lo = src_idx.min(dst_idx);
                            let hi = src_idx.max(dst_idx);
                            if (lo..=hi).any(|k| slots[k].owner.is_none()) {
                                continue;
                            }
                            let orig_ports: Vec<PortPlacement> =
                                (lo..=hi).map(|k| l.ports[&slots[k].key].clone()).collect();
                            let mut trial = l.clone();
                            // Shift `src_idx` to `dst_idx` while keeping slot coordinates in order.
                            let mut shifted_keys: Vec<String> =
                                (lo..=hi).map(|k| slots[k].key.clone()).collect();
                            let rel_src = src_idx - lo;
                            let rel_dst = dst_idx - lo;
                            let moving = shifted_keys.remove(rel_src);
                            shifted_keys.insert(rel_dst, moving);
                            for (pos, key) in shifted_keys.iter().enumerate() {
                                if let Some(slot) = trial.ports.get_mut(key) {
                                    slot.point = orig_ports[pos].point;
                                    slot.stub = orig_ports[pos].stub;
                                }
                            }
                            let mut rip_eids: Vec<usize> = (lo..=hi)
                                .filter_map(|k| slots[k].owner.map(|(ei, _)| ei))
                                .collect();
                            for (ei, ce) in scene.edges.iter().enumerate() {
                                if (cur_crossed.contains(&ce.id)
                                    || coalesced(&l.routes[&ce.id].points).len() >= 5)
                                    && !has_fixed_route_or_label(ce)
                                    && !rip_eids.contains(&ei)
                                {
                                    rip_eids.push(ei);
                                }
                            }
                            for &ei in &rip_eids {
                                trial.routes.remove(&scene.edges[ei].id);
                            }
                            // Try routing `e_src` first as well as keeping existing first.
                            let mut cand_orders = vec![rip_eids.clone()];
                            let mut rev = rip_eids.clone();
                            rev.reverse();
                            cand_orders.push(rev);
                            for order_list in cand_orders {
                                let mut run = trial.clone();
                                let mut ok = true;
                                for &ei in &order_list {
                                    let ce = &scene.edges[ei];
                                    if let Ok((cr, _)) = route_single_edge(
                                        scene,
                                        o,
                                        RoutingPass::Trial,
                                        &run,
                                        ce,
                                        &CongestionHistory::default(),
                                    ) && route_is_valid(scene, &run, ce, &cr, o.margin)
                                        && caption_anchors_ok(&run, &ce.id, &cr.points)
                                    {
                                        run.routes.insert(ce.id.clone(), cr);
                                    } else {
                                        ok = false;
                                        break;
                                    }
                                }
                                if !ok {
                                    continue;
                                }
                                let (g_cross, g_ovlp, _, _) =
                                    route_crossings_and_overlaps(scene, &run);
                                let g_len = route_total_length(&run.routes);
                                let cur_wraps = perimeter_wrap_count(scene, l);
                                let run_wraps = perimeter_wrap_count(scene, &run);
                                if run_wraps <= cur_wraps
                                    && (g_ovlp < cur_g_ovlp
                                        || (g_ovlp == cur_g_ovlp
                                            && (g_cross < cur_g_cross
                                                || (g_cross == cur_g_cross
                                                    && g_len < cur_g_len - 32.))))
                                    && best_slide.as_ref().is_none_or(|(_, bo, bc, bl)| {
                                        (g_ovlp, g_cross) < (*bo, *bc)
                                            || ((g_ovlp, g_cross) == (*bo, *bc)
                                                && g_len < *bl - 1e-6)
                                    })
                                {
                                    best_slide = Some((run, g_ovlp, g_cross, g_len));
                                }
                            }
                        }
                    }
                    if let Some((accepted, _, _, _)) = best_slide {
                        *l = accepted;
                        improved = true;
                        break;
                    }
                }
            }
            if improved {
                break;
            }
        }
        if !improved {
            break;
        }
    }
    total_swaps
}
/// Measure a conflict between two coalesced straight runs. A named or
/// contracted port has one physical exit. Its branches necessarily share
/// the first run up to the earlier turn. A later overlap or a completely
/// coincident direct route still counts as a conflict.
pub(crate) fn unwanted_overlap(
    scene: &SceneGraph,
    l: &Layout,
    a_id: &str,
    b_id: &str,
    p: &[Point],
    q: &[Point],
) -> f64 {
    let length = collinear_overlap(p[0], p[1], q[0], q[1]);
    if length <= 1e-6 {
        return 0.;
    }
    let (Some(a), Some(b)) = (scene.edge(a_id), scene.edge(b_id)) else {
        return length;
    };
    let mut shared = false;
    for source in [true, false] {
        let key = port_key(a, source);
        if let Some(port) = l.ports.get(&key)
            && p.iter().any(|x| x.distance(port.point) < 1e-6)
            && q.iter().any(|x| x.distance(port.point) < 1e-6)
            && (key == port_key(b, true) || key == port_key(b, false))
        {
            if shared {
                return length;
            }
            shared = true;
        }
    }
    if shared { 0. } else { length }
}

pub(crate) fn route_conflict_counts(
    scene: &SceneGraph,
    l: &Layout,
    edge_id: &str,
    pts: &[Point],
) -> (usize, usize) {
    let c = coalesced(pts);
    let mut cross = 0;
    let mut ovlp = 0;
    for (other_id, other) in &l.routes {
        if other_id == edge_id || other_id.starts_with("@reserved-") {
            continue;
        }
        let co = coalesced(&other.points);
        for p in c.windows(2) {
            for q in co.windows(2) {
                if proper_crossing(p[0], p[1], q[0], q[1]) {
                    cross += 1;
                } else if unwanted_overlap(scene, l, edge_id, other_id, p, q) > 1e-6 {
                    ovlp += 1;
                }
            }
        }
    }
    (cross, ovlp)
}
/// Returns `(transverse_gap, longitudinal_overlap)` when two orthogonal segments share
/// the same orientation and strictly overlap along their parallel axis.
pub(crate) fn parallel_segment_gap(
    a0: Point,
    a1: Point,
    b0: Point,
    b1: Point,
) -> Option<(f64, f64)> {
    let a_horiz = (a0.y - a1.y).abs() < 1e-6;
    let b_horiz = (b0.y - b1.y).abs() < 1e-6;
    if a_horiz != b_horiz {
        return None;
    }
    if a_horiz {
        let lo = a0.x.min(a1.x).max(b0.x.min(b1.x));
        let hi = a0.x.max(a1.x).min(b0.x.max(b1.x));
        let ov = hi - lo;
        (ov > 1e-6).then(|| ((a0.y - b0.y).abs(), ov))
    } else {
        let lo = a0.y.min(a1.y).max(b0.y.min(b1.y));
        let hi = a0.y.max(a1.y).min(b0.y.max(b1.y));
        let ov = hi - lo;
        (ov > 1e-6).then(|| ((a0.x - b0.x).abs(), ov))
    }
}
/// Counts parallel overlapping segment pairs closer than `min_spacing` and sums their
/// `(shortfall * clamped_overlap)` severity against existing routes in `l`.
pub(crate) fn route_proximity_penalty(
    l: &Layout,
    edge_id: &str,
    pts: &[Point],
    min_spacing: f64,
) -> (usize, f64) {
    if min_spacing <= 1e-6 {
        return (0, 0.0);
    }
    let c = coalesced(pts);
    let mut count = 0usize;
    let mut severity = 0.0f64;
    for (other_id, other) in &l.routes {
        if other_id == edge_id || other_id.starts_with("@reserved-") {
            continue;
        }
        let co = coalesced(&other.points);
        for p in c.windows(2) {
            for q in co.windows(2) {
                if let Some((gap, ov)) = parallel_segment_gap(p[0], p[1], q[0], q[1])
                    && gap > 1e-6
                    && gap < min_spacing - 1e-6
                {
                    count += 1;
                    severity += (min_spacing - gap) * ov.min(200.0);
                }
            }
        }
    }
    (count, severity)
}
fn batch_proximity_violations(
    routes: &OrderedMap<String, Route>,
    targets: &OrderedMap<String, Route>,
    min_spacing: f64,
) -> (usize, f64) {
    if min_spacing <= 1e-6 || targets.is_empty() {
        return (0, 0.0);
    }
    let all_ids: OrderedSet<&str> = routes
        .keys()
        .chain(targets.keys())
        .map(String::as_str)
        .filter(|id| !id.starts_with("@reserved-"))
        .collect();
    let all_coalesced: Vec<(&str, Vec<Point>)> = all_ids
        .into_iter()
        .filter_map(|id| {
            targets
                .get(id)
                .or_else(|| routes.get(id))
                .map(|r| (id, coalesced(&r.points)))
        })
        .collect();
    let mut count = 0usize;
    let mut severity = 0.0f64;
    for (i, (id_a, ca)) in all_coalesced.iter().enumerate() {
        let a_in = targets.contains_key(*id_a);
        for (id_b, cb) in &all_coalesced[i + 1..] {
            if !a_in && !targets.contains_key(*id_b) {
                continue;
            }
            for p in ca.windows(2) {
                for q in cb.windows(2) {
                    if let Some((gap, ov)) = parallel_segment_gap(p[0], p[1], q[0], q[1])
                        && gap > 1e-6
                        && gap < min_spacing - 1e-6
                    {
                        count += 1;
                        severity += (min_spacing - gap) * ov.min(200.0);
                    }
                }
            }
        }
    }
    (count, severity)
}

/// Two horizontal arrows can both carry inline text if their four free
/// ports share the extra clearance. Moving either arrow alone can push
/// its ports too close to the next slots on the same face.
pub(crate) fn separate_captions(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    label: &crate::labels::LabelPlacement,
) -> Option<Layout> {
    let e = scene.edge(&label.feature)?;
    let other = l.labels.iter().find(|p| {
        p.knockout
            && !p.callout
            && p.horizontal
            && p.feature != label.feature
            && scene
                .edge(&p.feature)
                .is_some_and(|f| e.source.node == f.source.node && e.target.node == f.target.node)
    })?;
    let distance = label.anchor.y - other.anchor.y;
    let gap = (label.bounds.h + other.bounds.h) * 0.5 + 2. * crate::labels::INLINE_CLEARANCE;
    if distance.abs() >= gap || distance.abs() < 1e-6 {
        return None;
    }
    let shift = (gap - distance.abs()) * 0.5 * distance.signum();
    let move_one = |layout: &Layout, id: &str, delta| {
        let pts = coalesced(&layout.routes[id].points);
        if pts.len() != 2 || (pts[0].y - pts[1].y).abs() > 1e-6 {
            return None;
        }
        shift_runs(
            scene,
            o,
            layout,
            true,
            delta,
            vec![(scene.edge(id)?, pts, vec![0])],
        )
    };
    let trial = move_one(l, &label.feature, shift)?;
    move_one(&trial, &other.feature, -shift)
}

pub(crate) enum CaptionBand {
    Same,
    BehindMark,
    Opposite,
    Inline { at: Point, reverse: bool },
}

/// A label can appear to belong to a neighboring return lane. Slide
/// parallel runs together, or move a free endpoint of the crowded
/// route. Reject any new overlap, crossing or tight pair.
pub(crate) fn open_caption_band(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    label: &crate::labels::LabelPlacement,
    horizontal: bool,
    band: CaptionBand,
) -> Option<Layout> {
    let (opposite, behind, inline) = match band {
        CaptionBand::Same => (false, false, None),
        CaptionBand::BehindMark => {
            if label.callout || !crate::labels::interrupted(l, label) {
                return None;
            }
            (true, true, None)
        }
        CaptionBand::Opposite => (true, false, None),
        CaptionBand::Inline { at, reverse } => (reverse, false, Some(at)),
    };
    let normal = |p: Point| if horizontal { p.y } else { p.x };
    let along = |p: Point| if horizontal { p.x } else { p.y };
    let anchor = inline.unwrap_or(label.anchor);
    let at = normal(anchor);
    let side = if inline.is_some() {
        1.
    } else {
        (normal(label.bounds.center()) - at).signum()
    };
    let dir = if opposite { -side } else { side };
    let (w, h) = if horizontal {
        (label.bounds.w, label.bounds.h)
    } else {
        (label.bounds.h, label.bounds.w)
    };
    // Behind an interrupted mark a single open lane can be enough.
    // The two full bands also let the words switch sides.
    let gap = if behind {
        o.lane_spacing.max(crate::labels::MARK_CLEARANCE)
    } else if inline.is_some() {
        h * 0.5 + o.margin
    } else {
        (h + 3. * o.margin).max(1.25 * h + 2. * o.margin)
    };
    let lo = along(anchor) - w * 0.5 - o.margin;
    let hi = along(anchor) + w * 0.5 + o.margin;
    let mut nearest = gap;
    let mut fixed = gap;
    let mut moves = Vec::new();
    for e in &scene.edges {
        if e.id == label.feature {
            continue;
        }
        let pts = coalesced(&l.routes[&e.id].points);
        let mut runs = Vec::new();
        for i in 0..pts.len().saturating_sub(1) {
            let (a, b) = (pts[i], pts[i + 1]);
            let d = (normal(a) - at) * dir;
            if (normal(b) - normal(a)).abs() < 1e-6
                && d > 0.
                && d < gap
                && along(a).max(along(b)) > lo
                && along(a).min(along(b)) < hi
            {
                if i == 0 || i + 2 == pts.len() {
                    fixed = fixed.min(d);
                } else {
                    runs.push(i);
                    nearest = nearest.min(d);
                }
            }
        }
        if !runs.is_empty() {
            moves.push((e, pts, runs));
        }
    }
    if !moves.is_empty() {
        let trial = shift_runs(scene, o, l, horizontal, dir * (gap - nearest), moves);
        if trial.is_some() || !behind {
            return trial;
        }
    }
    // If a neighboring attachment cannot move, try sliding the
    // caption's own shaft toward its words by half a lane.
    if ((behind && nearest.min(fixed) < crate::labels::MARK_CLEARANCE)
        || (fixed < gap && !opposite))
        && inline.is_none()
        && !label.feature.starts_with("summary:")
    {
        let e = scene.edge(&label.feature)?;
        let pts = coalesced(&l.routes[&e.id].points);
        let i = pts.windows(2).position(|p| {
            (normal(p[0]) - normal(p[1])).abs() < 1e-6
                && crate::spatial::span(p[0], p[1])
                    .inflate(1e-4)
                    .contains(label.anchor)
        })?;
        let distance = if behind {
            o.lane_spacing * 0.5
        } else {
            gap - fixed
        };
        return shift_runs(
            scene,
            o,
            l,
            horizontal,
            -dir * distance,
            vec![(e, pts, vec![i])],
        );
    }
    None
}

type LaneMove<'a> = (&'a Edge, Vec<Point>, Vec<usize>);

fn wall_offset(r: Rect, side: Side, p: Point) -> f64 {
    match side {
        Side::N | Side::S => p.x - r.left(),
        Side::E | Side::W => p.y - r.top(),
    }
}

/// Preserve the order of ports during channel shifts. Only a full
/// reroute may move to an occupied face or overtake a neighbor.
fn relocated_port(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    e: &Edge,
    (ep, old): (&Endpoint, &PortPlacement),
    (side, t): (Side, f64),
    reorder: bool,
) -> Option<PortPlacement> {
    let node = scene.node(&ep.node)?;
    // A free branch can still use an unoccupied face of a record.
    // Keep all named rows and their faces untouched.
    if node.container
        || node
            .ports
            .values()
            .any(|p| p.constraint.side().is_none_or(|s| s == side))
        || ep.port.is_some()
        || ep.constraint != PortConstraint::Free
        || e.source.node == e.target.node
    {
        return None;
    }
    let r = l.nodes[&ep.node];
    let span = if matches!(side, Side::N | Side::S) {
        r.w
    } else {
        r.h
    };
    if t < o.corner - 1e-6 || t > span - o.corner + 1e-6 {
        return None;
    }
    let port = PortPlacement::at(node, r, side, t, &old.key, o);
    for other in &scene.edges {
        if other.id == e.id {
            continue;
        }
        for (src, p) in [(true, &other.source), (false, &other.target)] {
            if p.node != node.id {
                continue;
            }
            // A paired reroute releases both edges before choosing new
            // slots. Validate their final pitch together once reattached.
            let Some(peer) = l.ports.get(&port_key(other, src)) else {
                continue;
            };
            let at = wall_offset(r, side, peer.point);
            if port.point.distance(peer.point) < o.port_spacing - 1e-6
                || (peer.side == side
                    && ((t - at).abs() < o.port_spacing - 1e-6
                        || (!reorder
                            && (old.side != side
                                || (t - at) * (wall_offset(r, side, old.point) - at) <= 0.))))
            {
                return None;
            }
        }
    }
    Some(port)
}

// Start in the middle and then try a pitch or two on either side.
// A shared face may already have a connector at the midpoint.
fn slots_for_face(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    e: &Edge,
    (ep, old): (&Endpoint, &PortPlacement),
    side: Side,
) -> [Option<PortPlacement>; 5] {
    let r = l.nodes[&ep.node];
    let mid = if matches!(side, Side::N | Side::S) {
        r.w
    } else {
        r.h
    } * 0.5;
    [0., -1., 1., -2., 2.].map(|k| {
        relocated_port(
            scene,
            o,
            l,
            e,
            (ep, old),
            (side, mid + k * o.port_spacing),
            true,
        )
    })
}

/// Releasing one connection can free a face for the next one. Limit
/// the number of rounds and use the updated geometry for each search.
pub(crate) fn reduce_crossings(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) {
    for _ in 0..2 {
        let Some(next) = reroute_crossed_edge(scene, o, l) else {
            break;
        };
        *l = next;
    }
}

/// A crossing can be trapped by both end stubs. On a finalist with
/// few crossings, try the center and flanking slots on opposite faces.
/// Free endpoints may change order because this reroutes the entire edge.
/// Cap both the added bends and the detour. When moving the last
/// crossing crowds a single caption, try reopening its lane.
fn reroute_crossed_edge(scene: &SceneGraph, o: &LayoutOptions, l: &Layout) -> Option<Layout> {
    use Side::*;
    let (1..=4, 0, crossed, _) = route_crossings_and_overlaps(scene, l) else {
        return None;
    };
    let mut best = routing_cost(scene, o, l);
    let mut winner = None;
    let mut reflows = 0;
    let threshold = o.minimum_jog() - 1e-6;
    for e in &scene.edges {
        if !crossed.contains(&e.id)
            || e.id.starts_with("summary:")
            || e.source.node == e.target.node
        {
            continue;
        }
        let slots = |source, side| {
            let ep = if source { &e.source } else { &e.target };
            let old = &l.ports[&port_key(e, source)];
            slots_for_face(scene, o, l, e, (ep, old), side)
        };
        let mut trial = l.clone();
        let old = trial.routes.remove(&e.id).unwrap();
        let limit = 1.5 * polyline_length(&old.points);
        let max_points = coalesced(&old.points).len() + 2;
        // A return between groups can run under (or above) both
        // endpoints. Try that outside lane if opposite faces fail.
        let grouped = scene.nodes.iter().any(|node| node.container);
        for (from, to) in [
            (S, N),
            (N, S),
            (E, W),
            (W, E),
            (S, S),
            (N, N),
            (E, E),
            (W, W),
        ] {
            if from == to && (!grouped || winner.is_some()) {
                break;
            }
            let target = slots(false, to);
            for a in slots(true, from).into_iter().flatten() {
                trial.ports.insert(a.key.clone(), a);
                for b in target.iter().flatten() {
                    trial.ports.insert(b.key.clone(), b.clone());
                    let Ok((route, _)) = route_single_edge(
                        scene,
                        o,
                        RoutingPass::Trial,
                        &trial,
                        e,
                        &CongestionHistory::default(),
                    ) else {
                        continue;
                    };
                    if polyline_length(&route.points) > limit
                        || coalesced(&route.points).len() > max_points
                        || crate::labels::interior_micro_jog_count(&route.points, threshold) > 0
                        || route_conflict_counts(scene, &trial, &e.id, &route.points) != (0, 0)
                    {
                        continue;
                    }
                    trial.routes.insert(e.id.clone(), route);
                    if let Ok(labels) = crate::labels::place(scene, o, &trial) {
                        trial.labels = labels;
                        let mut cost = routing_cost(scene, o, &trial);
                        let mut defects = crate::labels::caption_defects(&trial);
                        let mut candidate = &trial;
                        let mut expanded;
                        if defects == [0, 0, 1]
                            && cost < best
                            && reflows < 4
                            && !scene.nodes.iter().any(|n| n.container)
                        {
                            reflows += 1;
                            expanded = trial.clone();
                            crate::layout::fit_short_captions(scene, o, &mut expanded, true);
                            if let (0, 0, _, _) = route_crossings_and_overlaps(scene, &expanded) {
                                cost = routing_cost(scene, o, &expanded);
                                defects = crate::labels::caption_defects(&expanded);
                                candidate = &expanded;
                            }
                        }
                        if cost < best - 1e-6
                            && defects == [0; 3]
                            && crate::labels::placements_clear(scene, candidate)
                            && validate_geometry(scene, candidate, o).is_ok()
                        {
                            best = cost;
                            winner = Some(candidate.clone());
                        }
                    }
                    trial.routes.remove(&e.id);
                }
            }
        }
    }
    winner
}

/// Translate whole runs, preserving bend order and the explicit
/// stubs. A group can be translated together to preserve its pitch.
fn shift_runs(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    horizontal: bool,
    shift: f64,
    mut moves: Vec<LaneMove<'_>>,
) -> Option<Layout> {
    let normal = |p: Point| if horizontal { p.y } else { p.x };
    if moves.is_empty() {
        return None;
    }
    let mut trial = l.clone();
    trial.labels.clear();
    for (e, pts, runs) in &mut moves {
        for &i in runs.iter() {
            for j in [i, i + 1] {
                if j == 0 || j + 1 == pts.len() {
                    let source = j == 0;
                    let ep = if source { &e.source } else { &e.target };
                    let key = port_key(e, source);
                    let old = &l.ports[&key];
                    let side = old.side;
                    let t = wall_offset(l.nodes[&ep.node], side, pts[j]) + shift;
                    let port = relocated_port(scene, o, l, e, (ep, old), (side, t), false)?;
                    pts[j] = port.point;
                    trial.ports.insert(key, port);
                    continue;
                }
                let end = if j == i { i - 1 } else { i + 2 };
                let old = normal(pts[j]) - normal(pts[end]);
                let after = old + shift;
                if old * after <= 0. || after.abs() + 1e-6 < o.stub.min(old.abs()) {
                    return None;
                }
                if horizontal {
                    pts[j].y += shift;
                } else {
                    pts[j].x += shift;
                }
            }
        }
        let (a, b) = (
            &trial.ports[&port_key(e, true)],
            &trial.ports[&port_key(e, false)],
        );
        trial.routes.get_mut(&e.id)?.points = restore_explicit_stubs(pts, a, b);
    }
    for (e, _, _) in moves {
        let before = &l.routes[&e.id].points;
        let after = &trial.routes[&e.id].points;
        let (cross, overlap) = route_conflict_counts(scene, &trial, &e.id, after);
        let (count, severity) = route_proximity_penalty(l, &e.id, before, o.lane_spacing);
        let (next, delta) = route_proximity_penalty(&trial, &e.id, after, o.lane_spacing);
        if overlap != 0
            || cross > route_conflict_counts(scene, l, &e.id, before).0
            || next > count
            || delta > severity + 1e-3
        {
            return None;
        }
    }
    Some(trial)
}

/// Move the final jog to the target stub. The runs before and after
/// the jog must point the same way so the move trades equal lengths
/// and preserves the turn count. Recheck both nearby lanes.
pub(crate) fn extend_return(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    edge: &Edge,
    horizontal: bool,
) -> Option<Layout> {
    let points = coalesced(&l.routes[&edge.id].points);
    let [.., a, b, c, d] = points.as_slice() else {
        return None;
    };
    let normal = |p: Point| if horizontal { p.y } else { p.x };
    let delta = normal(l.ports[&port_key(edge, false)].stub) - normal(*c);
    if (normal(*d) - normal(*c)) * delta <= 1e-6 || delta * (normal(*b) - normal(*a)) <= 1e-6 {
        return None;
    }
    let jog = points.len() - 3;
    shift_runs(
        scene,
        o,
        l,
        horizontal,
        delta,
        vec![(edge, points, vec![jog])],
    )
}

/// Insert an empty strip in an unconstrained layout. A cut through a
/// bundle moves all its tracks together, so their order is unchanged.
/// Explicit stubs belong to ports and are reconstructed after the cut.
pub(crate) fn stretch_band(
    scene: &SceneGraph,
    l: &Layout,
    x_axis: bool,
    cut: f64,
    extra: f64,
) -> Option<Layout> {
    let beyond = |p: Point| (if x_axis { p.x } else { p.y }) > cut;
    let move_point = |p: &mut Point| {
        if x_axis {
            p.x += extra;
        } else {
            p.y += extra;
        }
    };
    let mut trial = l.clone();
    trial.labels.clear();
    for node in trial.nodes.values_mut() {
        if beyond(node.center()) {
            if x_axis {
                node.x += extra;
            } else {
                node.y += extra;
            }
        }
    }
    for e in &scene.edges {
        let keys = [port_key(e, true), port_key(e, false)];
        for (key, ep) in keys.iter().zip([&e.source, &e.target]) {
            let port = trial.ports.get_mut(key)?;
            let base = &l.ports[key];
            if beyond(base.point) != beyond(l.nodes[&ep.node].center()) {
                return None;
            }
            if beyond(base.point) {
                port.point = base.point;
                port.stub = base.stub;
                move_point(&mut port.point);
                move_point(&mut port.stub);
            }
        }
        let route = trial.routes.get_mut(&e.id)?;
        let mut pts = coalesced(&route.points);
        for p in &mut pts {
            if beyond(*p) {
                move_point(p);
            }
        }
        route.points = restore_explicit_stubs(&pts, &trial.ports[&keys[0]], &trial.ports[&keys[1]]);
    }
    Some(trial)
}

/// Sum clearance deficits on both intersecting runs, in units of the
/// desired gap. Slide either the crossing line or the parallel line at
/// the far end of the short arm. Stubs always travel with their ports.
fn crossing_pressure(
    l: &Layout,
    id: &str,
    pts: &[Point],
    gap: f64,
) -> (f64, Vec<(usize, bool, f64)>) {
    let mut deficit = 0.;
    let mut choices = Vec::new();
    for (key, r) in &l.routes {
        if key == id {
            continue;
        }
        let other = coalesced(&r.points);
        for (i, p) in pts.windows(2).enumerate() {
            let horizontal = (p[0].y - p[1].y).abs() < 1e-6;
            let normal = |p: Point| if horizontal { p.y } else { p.x };
            let along = |p: Point| if horizontal { p.x } else { p.y };
            for q in other.windows(2) {
                if !proper_crossing(p[0], p[1], q[0], q[1]) {
                    continue;
                }
                for (j, end) in p.iter().enumerate() {
                    let d = along(*end) - along(q[0]);
                    deficit += (gap - d.abs()).max(0.);
                    if d.abs() < gap - 1e-6 {
                        if j == 0 && i > 0 {
                            choices.push((i - 1, !horizontal, d));
                        } else if j == 1 && i + 2 < pts.len() {
                            choices.push((i + 1, !horizontal, d));
                        }
                    }
                }
                for end in q {
                    let d = normal(p[0]) - normal(*end);
                    if d.abs() < gap - 1e-6 {
                        deficit += gap - d.abs();
                        choices.push((i, horizontal, d));
                    }
                }
            }
        }
    }
    (deficit / gap, choices)
}

/// A crossing near a bend or an arrowhead reads as a junction, even
/// with a break in the lower stroke. Try adjacent lanes on a finalist.
/// The cost and label checks run again with actual, shifted paths.
pub(crate) fn space_crossings(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) {
    let gap = o.stub.max(2. * o.lane_spacing);
    if gap <= 1e-6 {
        return;
    }
    let mut budget = 32;
    for e in &scene.edges {
        // Both ends of a short arm can be crowded. Re-evaluate the
        // geometry after accepting a move, within the shared trial limit.
        for _ in 0..2 {
            let pts = coalesced(&l.routes[&e.id].points);
            let (initial, choices) = crossing_pressure(l, &e.id, &pts, gap);
            if choices.is_empty() {
                break;
            }
            let mut best = initial;
            let base = routing_cost(scene, o, l);
            let before = crate::labels::caption_defects(l);
            let mut selected = None;
            'choice: for &(i, horizontal, d) in &choices {
                let at = if horizontal { pts[i].y } else { pts[i].x };
                let missing = gap - d.abs();
                // Prefer a local move. If adjacent tracks or a short caption
                // leave no room, open a strip exactly as wide as the deficit.
                for distance in [missing, gap, 2. * gap, 3. * gap, 0.] {
                    if distance >= gap && (i == 0 || i + 2 == pts.len()) {
                        continue;
                    }
                    if budget == 0 {
                        break 'choice;
                    }
                    budget -= 1;
                    let trial = if distance == 0. {
                        // The two sides of a crossing can both lack room.
                        // Open the higher strip first to keep the other cut
                        // at its original coordinate. Judge both moves together.
                        if d > 0.
                            && let Some(&(_, _, other)) =
                                choices.iter().find(|&&(j, _, v)| j == i && v < 0.)
                        {
                            stretch_band(scene, l, !horizontal, at - 0.5 * other, gap - other.abs())
                                .and_then(|opened| {
                                    stretch_band(scene, &opened, !horizontal, at - 0.5 * d, missing)
                                })
                        } else {
                            stretch_band(scene, l, !horizontal, at - 0.5 * d, missing)
                        }
                    } else {
                        shift_runs(
                            scene,
                            o,
                            l,
                            horizontal,
                            d.signum() * distance,
                            vec![(e, pts.clone(), vec![i])],
                        )
                    };
                    let Some(mut trial) = trial else {
                        continue;
                    };
                    let moved = coalesced(&trial.routes[&e.id].points);
                    let (cost, _) = crossing_pressure(&trial, &e.id, &moved, gap);
                    if cost >= best - 1e-6 || validate_geometry(scene, &trial, o).is_err() {
                        continue;
                    }
                    let Ok(labels) = crate::labels::place(scene, o, &trial) else {
                        continue;
                    };
                    trial.labels = labels;
                    let after = crate::labels::caption_defects(&trial);
                    if (0..3).all(|j| after[j] <= before[j])
                        && crate::labels::placements_clear(scene, &trial)
                        && routing_cost(scene, o, &trial)
                            <= base + (initial - cost) * o.weights.crossing * 0.2 + 1e-6
                    {
                        selected = Some(trial);
                        best = cost;
                        if best < 1e-6 {
                            break 'choice;
                        }
                    }
                }
            }
            let Some(trial) = selected else {
                break;
            };
            *l = trial;
            if budget == 0 {
                return;
            }
            if best < 1e-6 {
                break;
            }
        }
    }
}

/// Follow a port along its existing face. Slide only the first and last
/// runs, leaving every other lane in place. The caller checks clearances
/// and the new stubs before accepting the drawing.
pub(crate) fn slide_ports(
    scene: &SceneGraph,
    o: &LayoutOptions,
    base: &Layout,
    trial: &mut Layout,
) -> bool {
    for edge in &scene.edges {
        let keys = [port_key(edge, true), port_key(edge, false)];
        let [a, b] = keys.each_ref().map(|key| &trial.ports[key]);
        if a == &base.ports[&keys[0]] && b == &base.ports[&keys[1]] {
            continue;
        }
        let route = trial.routes.get_mut(&edge.id).unwrap();
        let mut run = coalesced(&route.points);
        if run.len() < 2 {
            return false;
        }
        let last = run.len() - 1;
        run[0] = a.point;
        run[last] = b.point;
        if last > 1 {
            for (i, p) in [(1, a), (last - 1, b)] {
                match p.side {
                    Side::E | Side::W => {
                        // A port moving towards a second horizontal run
                        // can leave a tiny step between the two turns.
                        // Move the second run just far enough to keep a
                        // legible turn. A full port pitch can put it on
                        // top of the next branch. Keep its endpoint fixed.
                        if last >= 4 {
                            let (j, k) = if i == 1 { (2, 3) } else { (last - 2, last - 3) };
                            let sign = (run[j].y - run[i].y).signum();
                            if (run[j].y - p.point.y) * sign < o.minimum_jog()
                                && (run[i].y - p.point.y).abs() > 1e-6
                            {
                                run[j].y = p.point.y + sign * o.minimum_jog();
                                run[k].y = run[j].y;
                            }
                        }
                        run[i].y = p.point.y;
                    }
                    Side::N | Side::S => run[i].x = p.point.x,
                }
            }
        }
        route.points = restore_explicit_stubs(&run, a, b);
    }
    true
}

fn restore_explicit_stubs(c: &[Point], a: &PortPlacement, b: &PortPlacement) -> Vec<Point> {
    if c.len() < 2 {
        return c.to_vec();
    }
    let mut out = Vec::with_capacity(c.len() + 2);
    out.push(c[0]);
    let (anx, any) = a.side.normal();
    let req_a = (a.stub.x - a.point.x) * anx + (a.stub.y - a.point.y) * any;
    if (c[1].x - c[0].x) * anx + (c[1].y - c[0].y) * any > req_a + 1e-6
        && c[0].distance(a.stub) > 1e-6
    {
        out.push(a.stub);
    }
    out.extend_from_slice(&c[1..c.len() - 1]);
    let (bnx, bny) = b.side.normal();
    let req_b = (b.stub.x - b.point.x) * bnx + (b.stub.y - b.point.y) * bny;
    let last = c.len() - 1;
    if (c[last - 1].x - c[last].x) * bnx + (c[last - 1].y - c[last].y) * bny > req_b + 1e-6
        && c[last].distance(b.stub) > 1e-6
    {
        out.push(b.stub);
    }
    out.push(c[last]);
    dedup_points(&mut out);
    out
}
/// Remove interior micro-jogs shorter than one grid unit (the `micro-jog` lint
/// threshold) and collapse redundant staircase detours. Handles staircase jogs
/// (both neighbors continue the same way) and narrow U-turns/doglegs (neighbors
/// point in opposite directions). Endpoints never move; a candidate is accepted
/// only if it removes bends, stays valid, and does not add crossings or overlaps
/// for this edge.
fn dejitter(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) {
    let threshold = o.grid.max(1.) - 1e-6;
    for e in &scene.edges {
        if effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref())
            .iter()
            .any(|a| a.name == "route")
        {
            continue;
        }
        let Some(a) = l.ports.get(&port_key(e, true)).cloned() else {
            continue;
        };
        let Some(b) = l.ports.get(&port_key(e, false)).cloned() else {
            continue;
        };
        let Some(route) = l.routes.get(&e.id) else {
            continue;
        };
        let orig_len = route.points.len();
        let passes = [
            // (cap, min_c_len, only_short, include_slides, min_removed, require_zero_ovlp, check_len)
            (orig_len + 2, 4usize, true, true, 1usize, false, false),
            (orig_len, 6usize, false, false, 2usize, true, true),
        ];
        for (
            cap,
            min_c_len,
            only_short,
            include_slides,
            min_removed,
            require_zero_ovlp,
            check_len,
        ) in passes
        {
            for _ in 0..cap {
                let current = &l.routes[&e.id].points;
                let c = coalesced(current);
                if c.len() < min_c_len {
                    break;
                }
                let indices: Vec<usize> = if only_short {
                    (1..c.len() - 2)
                        .filter(|&k| c[k].distance(c[k + 1]) < threshold)
                        .collect()
                } else {
                    (1..c.len() - 2).collect()
                };
                if indices.is_empty() {
                    break;
                }
                let cur_len = polyline_length(current);
                let (base_cross, base_ovlp) = route_conflict_counts(scene, l, &e.id, current);
                let (base_prox_cnt, base_prox_sev) =
                    route_proximity_penalty(l, &e.id, current, o.lane_spacing);
                let mut updated = None;
                for k in indices {
                    let prev_dx = c[k].x - c[k - 1].x;
                    let prev_dy = c[k].y - c[k - 1].y;
                    let next_dx = c[k + 2].x - c[k + 1].x;
                    let next_dy = c[k + 2].y - c[k + 1].y;
                    let dot = prev_dx * next_dx + prev_dy * next_dy;
                    if dot.abs() <= 1e-6 || (!include_slides && dot <= 0.) {
                        continue;
                    }
                    let jog_vertical = (c[k].x - c[k + 1].x).abs() < 1e-6;
                    // Move the listed vertices onto `v` across the jog (staircase
                    // alignment) or along it (sliding the jog onto a neighbor bend).
                    let shifted = |idxs: [usize; 2], v: f64, across: bool| -> Vec<Point> {
                        let mut cand = c.clone();
                        for i in idxs {
                            if jog_vertical == across {
                                cand[i].y = v;
                            } else {
                                cand[i].x = v;
                            }
                        }
                        cand
                    };
                    let mut trials = Vec::new();
                    let along = |p: Point| if jog_vertical { p.y } else { p.x };
                    let perp = |p: Point| if jog_vertical { p.x } else { p.y };
                    if dot > 0. {
                        // Staircase: align one neighboring run with the other.
                        if k + 2 < c.len() - 1 {
                            trials.push(shifted([k + 1, k + 2], along(c[k]), true));
                        }
                        if k > 1 {
                            trials.push(shifted([k - 1, k], along(c[k + 1]), true));
                        }
                    }
                    if include_slides {
                        // Staircase or U-turn: slide the jog itself onto the next or
                        // previous bend so two redundant bends collapse. `c[k]` and
                        // `c[k + 1]` are always interior; endpoints never move.
                        trials.push(shifted([k, k + 1], perp(c[k + 2]), false));
                        trials.push(shifted([k, k + 1], perp(c[k - 1]), false));
                    }
                    for cand in trials {
                        let simple = coalesced(&cand);
                        if simple.len() + min_removed > c.len()
                            || simple[0].distance(c[0]) > 1e-6
                            || simple[simple.len() - 1].distance(c[c.len() - 1]) > 1e-6
                        {
                            continue;
                        }
                        let pts = restore_explicit_stubs(&simple, &a, &b);
                        let cand_route = Route {
                            edge: e.id.clone(),
                            points: pts,
                        };
                        if check_len && polyline_length(&cand_route.points) > cur_len + 1e-6 {
                            continue;
                        }
                        if !route_is_valid(scene, l, e, &cand_route, o.margin) {
                            continue;
                        }
                        let (cross, ovlp) =
                            route_conflict_counts(scene, l, &e.id, &cand_route.points);
                        let ovlp_ok = if require_zero_ovlp {
                            ovlp == 0
                        } else {
                            ovlp <= base_ovlp
                        };
                        let (prox_cnt, prox_sev) =
                            route_proximity_penalty(l, &e.id, &cand_route.points, o.lane_spacing);
                        if cross <= base_cross
                            && ovlp_ok
                            && prox_cnt <= base_prox_cnt
                            && prox_sev <= base_prox_sev + 1e-3
                        {
                            updated = Some(cand_route);
                            break;
                        }
                    }
                    if updated.is_some() {
                        break;
                    }
                }
                if let Some(route) = updated {
                    l.routes.insert(e.id.clone(), route);
                } else {
                    break;
                }
            }
        }
    }
}
/// Compare each nearby segment pair once. Use the same coalescing and
/// overlap tolerance as the interactive single-route checks. Direct
/// routing additionally requires clear crossings and lane spacing.
pub(crate) fn separated_routes(
    scene: &SceneGraph,
    l: &Layout,
    direct_spacing: Option<f64>,
) -> bool {
    let mut segments = Vec::new();
    for (owner, route) in &l.routes {
        for p in coalesced(&route.points).windows(2) {
            segments.push((owner, p[0], p[1]));
        }
    }
    let entries: Vec<_> = segments
        .iter()
        .enumerate()
        .map(|(id, &(_, a, b))| Indexed {
            id,
            bounds: spatial::span(a, b),
        })
        .collect();
    let index = RectIndex::bulk_load(entries);
    let margin = direct_spacing.unwrap_or(0.) + 2e-6;
    for (i, &(owner, a, b)) in segments.iter().enumerate() {
        let query = spatial::span(a, b).inflate(margin);
        for item in index.hits(query).filter(|e| e.id > i) {
            let (other, c, d) = segments[item.id];
            if other != owner
                && (unwanted_overlap(scene, l, owner, other, &[a, b], &[c, d]) > 1e-6
                    || direct_spacing.is_some_and(|spacing| {
                        proper_crossing(a, b, c, d)
                            || parallel_segment_gap(a, b, c, d)
                                .is_some_and(|(gap, _)| gap < spacing)
                    }))
            {
                return false;
            }
        }
    }
    true
}

/// Keep the two bends of an offset facing pair midway between stubs.
/// When the stubs align they coalesce into a single midpoint.
fn balanced_points(a: &PortPlacement, b: &PortPlacement) -> Vec<Point> {
    let (nx, _) = a.side.normal();
    let mid = Point::new((a.stub.x + b.stub.x) / 2., (a.stub.y + b.stub.y) / 2.);
    let mut points = if nx.abs() > 0. {
        vec![
            a.point,
            a.stub,
            Point::new(mid.x, a.stub.y),
            Point::new(mid.x, b.stub.y),
            b.stub,
            b.point,
        ]
    } else {
        vec![
            a.point,
            a.stub,
            Point::new(a.stub.x, mid.y),
            Point::new(b.stub.x, mid.y),
            b.stub,
            b.point,
        ]
    };
    dedup_points(&mut points);
    points
}

/// A clear straight run, a single perpendicular turn, or a balanced
/// connection between facing ports attains the Manhattan lower bound
/// with the fewest bends for the given attachments.
/// Check them together before paying for a separate negotiation per edge.
fn direct_routes(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) -> bool {
    let index = spatial::node_index(scene, l);
    for e in &scene.edges {
        let a = &l.ports[&port_key(e, true)];
        let b = &l.ports[&port_key(e, false)];
        let (x, y) = a.side.normal();
        let dx = b.point.x - a.point.x;
        let dy = b.point.y - a.point.y;
        if effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref())
            .iter()
            .any(|ann| ann.name == "route")
        {
            return false;
        }
        let (u, v) = b.side.normal();
        let mut points = if x * u + y * v == 0. {
            // The intersection is unique. The same geometry check below
            // rejects elbows behind either mandatory stub or inside a box.
            let corner = if x == 0. {
                Point::new(a.stub.x, b.stub.y)
            } else {
                Point::new(b.stub.x, a.stub.y)
            };
            vec![a.point, a.stub, corner, b.stub, b.point]
        } else if dir(a.side) != opposite(dir(b.side)) || dx * x + dy * y < 8. - 1e-6 {
            return false;
        } else if is_tight_facing_pair(a, b) {
            vec![a.point, b.point]
        } else {
            let offset = (dx * y - dy * x).abs();
            // Let the full pass try to straighten very short steps.
            if offset > 1e-7 && offset < o.lane_spacing.max(12.) {
                return false;
            }
            balanced_points(a, b)
        };
        dedup_points(&mut points);
        let route = Route {
            edge: e.id.clone(),
            points,
        };
        if !route_geometry_valid_in(scene, l, e, &route, o.margin, Some(&index)) {
            return false;
        }
        l.routes.insert(e.id.clone(), route);
    }
    separated_routes(scene, l, Some(o.lane_spacing.max(12.)))
}

pub fn route_all(
    scene: &SceneGraph,
    o: &LayoutOptions,
    prior: Option<&Layout>,
    l: &mut Layout,
) -> Result<(), Error> {
    // Costs include current mandatory ports and routes accepted for this frame,
    // never an edge's old path or paths from a previous pointer position.
    l.routes.clear();
    l.reused_routes = 0;
    if prior.is_none() && scene.edges.len() >= 8 {
        if direct_routes(scene, o, l) {
            return Ok(());
        }
        l.routes.clear();
    }
    // Compute each routing key from a single pair of port lookups.
    // All edges between an unordered pair inherit its shortest span.
    let mut order = Vec::with_capacity(scene.edges.len());
    for (idx, e) in scene.edges.iter().enumerate() {
        let (Some(s), Some(t)) = (scene.index(&e.source.node), scene.index(&e.target.node)) else {
            return Err(Error::Layout(format!("unknown endpoint of {}", e.id)));
        };
        let a = &l.ports[&port_key(e, true)];
        let b = &l.ports[&port_key(e, false)];
        let anns = effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref());
        let has_route = anns.iter().any(|ann| ann.name == "route");
        let can_reuse = prior.is_some_and(|old| {
            old.ports.get(&a.key) == Some(a)
                && old.ports.get(&b.key) == Some(b)
                && anns.is_empty()
                && old
                    .routes
                    .get(&e.id)
                    .is_some_and(|r| route_is_valid(scene, l, e, r, o.margin))
        });
        let priority = if has_route || can_reuse { 0 } else { 1 };
        let bend_lb = (bend_lower_bound(a.stub, b.stub, dir(a.side), opposite(dir(b.side))) * 10.)
            .round() as i64;
        let span_q = (a.point.manhattan_distance(b.point) * 1000.).round() as i64;
        order.push((
            (s.min(t), s.max(t)),
            (priority, span_q, bend_lb, span_q, idx),
        ));
    }
    order.stable_sort_by_key(|p| p.0);
    for group in order.chunk_by_mut(|a, b| a.0 == b.0) {
        let shortest = group.iter().map(|(_, key)| key.3).min().unwrap();
        for (_, key) in group {
            key.1 = shortest;
        }
    }
    order.stable_sort_by_key(|p| p.1);
    let ordered_indices: Vec<usize> = order.into_iter().map(|(_, key)| key.4).collect();
    let pass1_history = CongestionHistory::default();
    for &idx in &ordered_indices {
        let e = &scene.edges[idx];
        let (route, reused) =
            route_single_edge(scene, o, RoutingPass::Initial(prior), l, e, &pass1_history)?;
        if reused {
            l.reused_routes += 1;
        }
        l.routes.insert(e.id.clone(), route);
    }
    // Up to 2 negotiated-congestion rip-up & reroute passes whenever Pass 1 has crossings or overlaps.
    let (mut best_cross, mut best_ovlp, mut crossed, mut cross_pts) =
        route_crossings_and_overlaps(scene, l);
    if best_cross > 0 || best_ovlp > 0 {
        let mut best_len = route_total_length(&l.routes);
        let mut history = CongestionHistory::default();
        for (pass_idx, mult) in [1.5_f64, 2.5_f64].into_iter().enumerate() {
            if (best_cross == 0 && best_ovlp == 0) || crossed.is_empty() {
                break;
            }
            let penalty = (mult - 1.0) * 0.5 * o.weights.crossing.max(2000.0);
            for eid in &crossed {
                history.edge_mult.insert(eid.clone(), mult);
            }
            for &pt in &cross_pts {
                history.hotspots.push((pt, penalty));
            }
            let mut trial = l.clone();
            let mut rip_indices: Vec<usize> = ordered_indices
                .iter()
                .copied()
                .filter(|&i| {
                    let e = &scene.edges[i];
                    let has_fixed =
                        effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref())
                            .iter()
                            .any(|a| a.name == "route");
                    if has_fixed {
                        return false;
                    }
                    crossed.contains(&e.id)
                        || (pass_idx == 1 && ordered_indices.len() <= 24)
                        || l.routes
                            .get(&e.id)
                            .is_some_and(|r| coalesced(&r.points).len() >= 5)
                })
                .collect();
            if rip_indices.is_empty() {
                break;
            }
            if pass_idx % 2 == 0 {
                rip_indices.reverse();
            } else {
                // Route formerly-crossed victims first so they can claim direct clear corridors.
                rip_indices.stable_sort_by_key(|&i| !crossed.contains(&scene.edges[i].id));
            }
            for &i in &rip_indices {
                trial.routes.remove(&scene.edges[i].id);
            }
            let mut ok = true;
            for &i in &rip_indices {
                let e = &scene.edges[i];
                match route_single_edge(scene, o, RoutingPass::Trial, &trial, e, &history) {
                    Ok((route, _)) => {
                        trial.routes.insert(e.id.clone(), route);
                    }
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && trial.routes.len() == scene.edges.len() {
                let (new_cross, new_ovlp, new_crossed, new_pts) =
                    route_crossings_and_overlaps(scene, &trial);
                let new_len = route_total_length(&trial.routes);
                if (new_ovlp, new_cross) < (best_ovlp, best_cross)
                    || ((new_ovlp, new_cross) == (best_ovlp, best_cross)
                        && new_len < best_len - 1e-6)
                {
                    best_ovlp = new_ovlp;
                    best_cross = new_cross;
                    best_len = new_len;
                    crossed = new_crossed;
                    cross_pts = new_pts;
                    l.routes = trial.routes;
                    l.reused_routes = 0;
                }
            }
        }
    }
    if prior.is_none() && o.weights.crossing <= 2500. {
        let mut local_o = o.clone();
        local_o.weights.crossing = o.weights.crossing.min(360.);
        let mut collapsed = false;
        for &idx in &ordered_indices {
            let e = &scene.edges[idx];
            if effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref())
                .iter()
                .any(|a| a.name == "route")
            {
                continue;
            }
            let Some(old_route) = l.routes.get(&e.id).cloned() else {
                continue;
            };
            if !is_perimeter_wrap(l, e, &old_route) {
                continue;
            }
            let c = coalesced(&old_route.points);
            let route_len = polyline_length(&old_route.points);
            let a = &l.ports[&port_key(e, true)];
            let b = &l.ports[&port_key(e, false)];
            let direct_manhattan = a.point.manhattan_distance(b.point);
            let (old_cross, _) = route_conflict_counts(scene, l, &e.id, &old_route.points);
            l.routes.remove(&e.id);
            let accepted = match route_single_edge(
                scene,
                &local_o,
                RoutingPass::Trial,
                l,
                e,
                &pass1_history,
            ) {
                Ok((cand, _)) => {
                    let (new_cross, new_ovlp) =
                        route_conflict_counts(scene, l, &e.id, &cand.points);
                    let new_len = polyline_length(&cand.points);
                    let cand_c = coalesced(&cand.points);
                    let allow_new_cross = new_cross <= old_cross
                        || old_cross > 0
                        || best_cross > 0
                        || collapsed
                        || route_len > 1050.;
                    let cross_ok = new_cross <= old_cross + 1
                        || (new_cross <= old_cross + 2
                            && new_len + 600. < route_len
                            && cand_c.len() + 4 <= c.len()
                            && new_len <= 1.8 * direct_manhattan.max(120.));
                    if route_is_valid(scene, l, e, &cand, o.margin)
                        && new_ovlp == 0
                        && allow_new_cross
                        && cross_ok
                        && cand_c.len() + 2 <= c.len()
                        && new_len + 320. < route_len
                    {
                        l.routes.insert(e.id.clone(), cand);
                        collapsed = true;
                        true
                    } else {
                        false
                    }
                }
                Err(_) => false,
            };
            if !accepted {
                l.routes.insert(e.id.clone(), old_route);
            }
        }
        if collapsed {
            (best_cross, best_ovlp, _, _) = route_crossings_and_overlaps(scene, l);
        }
    }
    if best_cross > 0 || best_ovlp > 0 {
        swap_edge_ports(scene, o, l);
    }
    if prior.is_none() && o.explore_candidates {
        improve_attachments(scene, o, l, None);
    }
    dejitter(scene, o, l);
    Ok(())
}

/// Place a node and all its ports at the new position. Only its incident
/// connections need rerouting. The caller checks the full drawing again.
pub(crate) fn shift_endpoint(
    scene: &SceneGraph,
    o: &LayoutOptions,
    base: &Layout,
    node: &str,
    dx: f64,
    dy: f64,
) -> Option<Layout> {
    let mut l = base.clone();
    l.labels.clear();
    let r = l.nodes.get_mut(node)?;
    r.x += dx;
    r.y += dy;
    for e in &scene.edges {
        for (source, ep) in [(true, &e.source), (false, &e.target)] {
            if ep.node == node {
                let p = l.ports.get_mut(&port_key(e, source))?;
                p.point = p.point.offset(dx, dy);
                p.stub = p.stub.offset(dx, dy);
                l.routes.remove(&e.id);
            }
        }
    }
    for e in &scene.edges {
        if !l.routes.contains_key(&e.id) {
            let (route, _) = route_single_edge(
                scene,
                o,
                RoutingPass::Trial,
                &l,
                e,
                &CongestionHistory::default(),
            )
            .ok()?;
            l.routes.insert(e.id.clone(), route);
        }
    }
    Some(l)
}

/// Opposite exits can compete for a lane with a through connection.
/// Try three tracks across the common face interval, putting the through
/// connection between the exits when they leave in opposite directions.
/// Only small, freely attached finalists reach this pass.
pub(crate) fn separate_facing_turns(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
) -> Option<Layout> {
    if scene.edges.iter().any(|e| e.id.starts_with("summary:")) {
        return None;
    }
    let short = |run: &[Point]| run.len() >= 5 && run[1].distance(run[2]) <= o.grid + 1e-6;
    let offset = |run: &[Point]| run.len() == 4 && run[1].distance(run[2]) <= 2. * o.port_spacing;
    if !l.routes.values().any(|r| {
        let p = coalesced(&r.points);
        offset(&p)
            || short(&p)
            || p.len() >= 5 && p[p.len() - 2].distance(p[p.len() - 3]) <= o.grid + 1e-6
    }) {
        return None;
    }
    for e in &scene.edges {
        let ka = port_key(e, true);
        let kb = port_key(e, false);
        let (pa, pb) = (&l.ports[&ka], &l.ports[&kb]);
        let path = coalesced(&l.routes[&e.id].points);
        let center = offset(&path);
        if dir(pa.side) != opposite(dir(pb.side)) || (!center && path.len() != 2) {
            continue;
        }
        let ew = matches!(pa.side, Side::E | Side::W);
        let axis = |p: Point| if ew { p.y } else { p.x };
        let a = l.nodes[&e.source.node];
        let b = l.nodes[&e.target.node];
        let start = |r: Rect| if ew { r.top() } else { r.left() };
        let end = |r: Rect| if ew { r.bottom() } else { r.right() };
        let lo = start(a).max(start(b)) + o.corner;
        let hi = end(a).min(end(b)) - o.corner;
        // Either port alone may be blocked by a corner or another
        // attachment. Try the nearest common track from each end.
        if center && lo <= hi {
            for pos in [axis(pa.stub), axis(pb.stub)] {
                let y = pos.clamp(lo, hi);
                let (Some(from), Some(to)) = (
                    relocated_port(
                        scene,
                        o,
                        l,
                        e,
                        (&e.source, pa),
                        (pa.side, y - start(a)),
                        false,
                    ),
                    relocated_port(
                        scene,
                        o,
                        l,
                        e,
                        (&e.target, pb),
                        (pb.side, y - start(b)),
                        false,
                    ),
                ) else {
                    continue;
                };
                let points = balanced_points(&from, &to);
                if route_conflict_counts(scene, l, &e.id, &points) != (0, 0)
                    || route_proximity_penalty(l, &e.id, &points, o.lane_spacing).0 > 0
                {
                    continue;
                }
                let mut trial = l.clone();
                trial.ports.insert(ka, from);
                trial.ports.insert(kb, to);
                trial.routes.get_mut(&e.id)?.points = points;
                return Some(trial);
            }
        }
        let other = |id: &str, side: Side| {
            let mut found = None;
            for f in &scene.edges {
                if f.id == e.id {
                    continue;
                }
                for (src, end) in [(true, &f.source), (false, &f.target)] {
                    if end.node != id {
                        continue;
                    }
                    let key = port_key(f, src);
                    if l.ports[&key].side != side {
                        continue;
                    }
                    if found.is_some() {
                        return None;
                    }
                    let mut run = coalesced(&l.routes[&f.id].points);
                    if !src {
                        run.reverse();
                    }
                    found = Some((key, f, short(&run)));
                }
            }
            found
        };
        let (Some((ta, u, a_short)), Some((tb, v, b_short))) = (
            other(&e.source.node, pa.side),
            other(&e.target.node, pb.side),
        ) else {
            continue;
        };
        if u.id == v.id || !(center || a_short || b_short) {
            continue;
        }
        let first = axis(l.ports[&ta].stub);
        let second = axis(l.ports[&tb].stub);
        if center {
            if (first - axis(pa.stub)) * (second - axis(pb.stub)) >= 0. {
                continue;
            }
        } else if (first - second).abs() >= o.lane_spacing {
            continue;
        }
        let pitch = o.port_spacing.max(o.lane_spacing);
        if hi - lo < 2. * pitch - 1e-6 {
            continue;
        }
        let mid = (lo + hi) * 0.5;
        let step = (first - axis(pa.stub)).signum() * pitch;
        let (through, left, right) = if center {
            (mid, mid + step, mid - step)
        } else {
            (mid - step, mid, mid + step)
        };
        let mut trial = l.clone();
        for (id, r, side, key, t, branch) in [
            (&e.source.node, a, pa.side, ka, ta, left),
            (&e.target.node, b, pb.side, kb, tb, right),
        ] {
            let node = scene.node(id)?;
            for (k, pos) in [(key, through), (t, branch)] {
                let p = PortPlacement::at(node, r, side, pos - start(r), &k, o);
                trial.ports.insert(k, p);
            }
        }
        for f in [e, u, v] {
            trial.routes.remove(&f.id);
        }
        for f in [e, u, v] {
            let (route, _) = route_single_edge(
                scene,
                o,
                RoutingPass::Trial,
                &trial,
                f,
                &CongestionHistory::default(),
            )
            .ok()?;
            trial.routes.insert(f.id.clone(), route);
        }
        let (cross, overlap, _, _) = route_crossings_and_overlaps(scene, &trial);
        if overlap > 0 || cross > route_crossings_and_overlaps(scene, l).0 {
            return None;
        }
        let turns = |drawing: &Layout| {
            [e, u, v]
                .iter()
                .map(|f| coalesced(&drawing.routes[&f.id].points).len())
                .sum::<usize>()
        };
        if turns(&trial) >= turns(l) {
            return None;
        }
        for f in [e, u, v] {
            if polyline_length(&trial.routes[&f.id].points)
                > 1.5 * polyline_length(&l.routes[&f.id].points)
            {
                return None;
            }
            let penalty = |drawing: &Layout| {
                route_proximity_penalty(
                    drawing,
                    &f.id,
                    &drawing.routes[&f.id].points,
                    o.lane_spacing,
                )
            };
            let (before, severity) = penalty(l);
            let (after, next) = penalty(&trial);
            if after > before || next > severity + 1e-3 {
                return None;
            }
        }
        return Some(trial);
    }
    None
}

/// Try vacant faces on difficult connectors. During initial routing only
/// cross-group links qualify. For the winning small, unconstrained graph we
/// also have a complete drawing to score, including its caption placements.
pub(crate) fn improve_attachments(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &mut Layout,
    mut finalist: Option<f64>,
) {
    let mut budget = 12;
    let threshold = o.minimum_jog() - 1e-6;
    for e in &scene.edges {
        let (Some(a), Some(b)) = (scene.node(&e.source.node), scene.node(&e.target.node)) else {
            continue;
        };
        if a.id == b.id
            || e.id.starts_with("summary:")
            || !effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref()).is_empty()
        {
            continue;
        }
        // Moving the far end of a cross-group link can release a shorter
        // exit at its source. Revisit that exit once, within the same budget.
        let mut revisit = false;
        for pass in 0..3 {
            if pass == 2 && !revisit {
                break;
            }
            let source = pass != 1;
            let (ep, node) = if source {
                (&e.source, a)
            } else {
                (&e.target, b)
            };
            if node.container
                || (finalist.is_none() && !node.ports.is_empty())
                || ep.port.is_some()
                || ep.constraint != PortConstraint::Free
            {
                continue;
            }
            let key = port_key(e, source);
            let r = l.nodes[&node.id];
            let peer = l.nodes[if source { &b.id } else { &a.id }];
            let original = l.ports[&key].clone();
            let arrow =
                e.kind == EdgeKind::Bidirectional || (!source && e.kind != EdgeKind::Undirected);
            let mut path = coalesced(&l.routes[&e.id].points);
            if !source {
                path.reverse();
            }
            let (nx, ny) = original.side.normal();
            let wraps = path.len() >= 6 && (path[3].x - r.x) * nx + (path[3].y - r.y) * ny < 0.;
            // Fixed centers can still have free ports. If the first two
            // bends turn back past the box, try leaving on another face.
            if finalist.is_none()
                && a.parent == b.parent
                && !(wraps
                    && effective_annotations(
                        scene,
                        &node.id,
                        &node.annotations,
                        o.variant.as_deref(),
                    )
                    .iter()
                    .any(|a| a.name == "pin"))
            {
                continue;
            }
            let (mut best_cross, _) = route_conflict_counts(scene, l, &e.id, &path);
            let mut jogs = crate::labels::interior_micro_jog_count(&path, threshold);
            let leader = l.labels.iter().any(|lb| lb.feature == e.id && lb.callout);
            // The crowded caption may have no other side to use. Try
            // moving the connector between its mark and its words.
            let blocks_mark = finalist.is_some()
                && l.labels
                    .iter()
                    .any(|p| crate::labels::blocks_mark(&l.routes[&e.id], p));
            let change_side = best_cross > 0
                || blocks_mark
                || wraps
                || pass == 2
                || (finalist.is_some() && (jogs > 0 || leader));
            // A port swap or change of face can free a track after the
            // initial alignment pass. Match the next parallel run if the
            // port can slide to it without overtaking another attachment.
            let straighten = path.len() >= 4
                && (path.len() == 4
                    || (finalist.is_some() && path[1].distance(path[2]) <= o.stub + 1e-6))
                && (path[3].x - path[2].x) * nx + (path[3].y - path[2].y) * ny > 0.;
            if !change_side && !straighten {
                continue;
            }
            let mut best_port = original.clone();
            let mut best = l.routes.remove(&e.id).unwrap();
            let mut best_points = path.len();
            let mut best_length = polyline_length(&best.points);
            for side in [Side::N, Side::E, Side::S, Side::W] {
                let slide = side == original.side;
                let span = if matches!(side, Side::N | Side::S) {
                    r.w
                } else {
                    r.h
                };
                let t = if slide && straighten {
                    wall_offset(r, side, path[2])
                } else if !slide
                    && change_side
                    // An outer return can leave directly along a clear lane.
                    // Keep its arrow approaching from the facing side.
                    && (finalist.is_none() || (wraps && (!arrow || best_cross > 0)) || !is_wrong_way_side(r, peer, side))
                {
                    span * 0.5
                } else {
                    continue;
                };
                if budget == 0 {
                    break;
                }
                let Some(port) = relocated_port(scene, o, l, e, (ep, &original), (side, t), false)
                else {
                    continue;
                };
                budget -= 1;
                l.ports.insert(key.clone(), port.clone());
                let Ok((trial, _)) = route_single_edge(
                    scene,
                    o,
                    RoutingPass::Trial,
                    l,
                    e,
                    &CongestionHistory::default(),
                ) else {
                    continue;
                };
                let (cross, overlaps) = route_conflict_counts(scene, l, &e.id, &trial.points);
                let points = coalesced(&trial.points).len();
                let length = polyline_length(&trial.points);
                let kinks = crate::labels::interior_micro_jog_count(&trial.points, threshold);
                if overlaps != 0
                    || (finalist.is_some()
                        && arrow
                        && !slide
                        && is_wrong_way_side(r, peer, side)
                        && cross >= best_cross)
                    || (slide && points >= best_points)
                    || cross > best_cross
                    || kinks > jogs
                    || points > best_points + 2
                    || length > 1.5 * best_length
                    || !route_geometry_valid(scene, l, e, &trial, o.margin)
                {
                    continue;
                }
                if let Some(score) = &mut finalist {
                    let proximity =
                        |r: &Route| route_proximity_penalty(l, &e.id, &r.points, o.lane_spacing);
                    let (before, severity) = proximity(&best);
                    let (after, next) = proximity(&trial);
                    if after > before || next > severity + 1e-3 {
                        continue;
                    }
                    l.routes.insert(e.id.clone(), trial);
                    let placed = crate::labels::place(scene, o, l);
                    let old = std::mem::take(&mut l.labels);
                    let candidate = match placed {
                        Ok(labels) => {
                            l.labels = labels;
                            routing_cost(scene, o, l)
                        }
                        Err(_) => f64::INFINITY,
                    };
                    let trial = l.routes.remove(&e.id).unwrap();
                    if candidate >= *score - 1e-6
                        || l.labels.iter().filter(|x| x.callout).count()
                            > old.iter().filter(|x| x.callout).count()
                    {
                        l.labels = old;
                        continue;
                    }
                    *score = candidate;
                    best = trial;
                } else {
                    let simpler = points < best_points && length < best_length;
                    let untangled = cross < best_cross
                        && (points as f64 - best_points as f64) * o.weights.bend
                            + (length - best_length) / o.grid * o.weights.length
                            < (best_cross - cross) as f64 * o.weights.crossing;
                    if !simpler && !untangled {
                        continue;
                    }
                    best = trial;
                }
                best_port = port;
                (best_cross, best_points, best_length, jogs) = (cross, points, length, kinks);
            }
            revisit = !source
                && finalist.is_none()
                && a.parent != b.parent
                && best_port.side != original.side
                && best_points >= 6;
            l.ports.insert(key, best_port);
            l.routes.insert(e.id.clone(), best);
            if budget == 0 {
                return;
            }
        }
    }
}
fn is_tight_facing_pair(a: &PortPlacement, b: &PortPlacement) -> bool {
    let (nx, ny) = a.side.normal();
    let dist = (b.point.x - a.point.x) * nx + (b.point.y - a.point.y) * ny;
    let perp = ((b.point.x - a.point.x) * ny - (b.point.y - a.point.y) * nx).abs();
    let max_span = a.point.distance(a.stub) + b.point.distance(b.stub);
    dir(a.side) == opposite(dir(b.side))
        && perp < 1e-6
        && dist >= 8. - 1e-6
        && dist < max_span - 1e-6
}
/// Reused and newly computed paths obey the same geometry contract.
pub(crate) fn route_is_valid(
    scene: &SceneGraph,
    l: &Layout,
    e: &Edge,
    route: &Route,
    margin: f64,
) -> bool {
    route_geometry_valid(scene, l, e, route, margin)
        && route_conflict_counts(scene, l, &e.id, &route.points).1 == 0
}
fn route_geometry_valid(
    scene: &SceneGraph,
    l: &Layout,
    e: &Edge,
    route: &Route,
    margin: f64,
) -> bool {
    route_geometry_valid_in(scene, l, e, route, margin, None)
}

pub(crate) fn route_geometry_valid_in(
    scene: &SceneGraph,
    l: &Layout,
    e: &Edge,
    route: &Route,
    margin: f64,
    index: Option<&RectIndex>,
) -> bool {
    let points = &route.points;
    let Some(a) = l.ports.get(&port_key(e, true)) else {
        return false;
    };
    let Some(b) = l.ports.get(&port_key(e, false)) else {
        return false;
    };
    if points.len() < 2
        || points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite())
        || points[0].distance(a.point) > 1e-6
        || points.last().unwrap().distance(b.point) > 1e-6
    {
        return false;
    }
    let simple = coalesced(points);
    if simple.len() < 2 {
        return false;
    }
    let tight_straight = simple.len() == 2 && is_tight_facing_pair(a, b);
    for (port, neighbor) in [(a, simple[1]), (b, simple[simple.len() - 2])] {
        let (nx, ny) = port.side.normal();
        let dx = neighbor.x - port.point.x;
        let dy = neighbor.y - port.point.y;
        let required = if tight_straight {
            8.
        } else {
            (port.stub.x - port.point.x) * nx + (port.stub.y - port.point.y) * ny
        };
        if (dx * ny - dy * nx).abs() > 1e-6 || dx * nx + dy * ny < required - 1e-6 {
            return false;
        }
    }
    let near = index.map(|index| {
        let bounds = points[1..]
            .iter()
            .fold(spatial::span(points[0], points[0]), |rect, &p| {
                rect.union(spatial::span(p, p))
            });
        (index, bounds)
    });
    let obs = obstacles_in(scene, l, e, margin, near);
    let endpoints = endpoint_obstacles(scene, l, e, margin);
    for (i, p) in points.windows(2).enumerate() {
        if p[0].distance(p[1]) < 1e-7
            || (p[0].x - p[1].x).abs() > 1e-6 && (p[0].y - p[1].y).abs() > 1e-6
            || obs.iter().any(|r| r.blocks(p[0], p[1]))
            || i > 0 && i + 2 < points.len() && endpoints.iter().any(|r| r.blocks(p[0], p[1]))
        {
            return false;
        }
    }
    for p in simple.windows(3) {
        if (p[1].x - p[0].x) * (p[2].x - p[1].x) + (p[1].y - p[0].y) * (p[2].y - p[1].y) < -1e-6 {
            return false;
        }
    }
    for (i, p) in simple.windows(2).enumerate() {
        for (j, q) in simple.windows(2).enumerate().skip(i + 2) {
            if i == 0
                && j + 2 == simple.len()
                && e.source.node == e.target.node
                && simple[0].distance(*simple.last().unwrap()) < 1e-6
            {
                continue;
            }
            let horizontal = (p[0].y - p[1].y).abs() < 1e-6;
            let other_horizontal = (q[0].y - q[1].y).abs() < 1e-6;
            if horizontal == other_horizontal {
                if collinear_overlap(p[0], p[1], q[0], q[1]) > 1e-6 {
                    return false;
                }
            } else {
                let (h, v) = if horizontal { (p, q) } else { (q, p) };
                if v[0].x >= h[0].x.min(h[1].x) - 1e-6
                    && v[0].x <= h[0].x.max(h[1].x) + 1e-6
                    && h[0].y >= v[0].y.min(v[1].y) - 1e-6
                    && h[0].y <= v[0].y.max(v[1].y) + 1e-6
                {
                    return false;
                }
            }
        }
    }
    true
}
fn dir(s: Side) -> usize {
    match s {
        Side::E => 0,
        Side::S => 1,
        Side::W => 2,
        Side::N => 3,
    }
}
fn opposite(d: usize) -> usize {
    (d + 2) % 4
}
fn turns(a: usize, b: usize) -> f64 {
    let d = a.abs_diff(b);
    d.min(4 - d) as f64
}
/// Obstacle-free lower bound including the compulsory final stub direction.
pub fn bend_lower_bound(p: Point, t: Point, incoming: usize, arrival: usize) -> f64 {
    let dx = t.x - p.x;
    let dy = t.y - p.y;
    let h = if dx >= 0. { 0 } else { 2 };
    let v = if dy >= 0. { 1 } else { 3 };
    if dx.abs() < 1e-6 && dy.abs() < 1e-6 {
        turns(incoming, arrival)
    } else if dx.abs() < 1e-6 {
        turns(incoming, v) + turns(v, arrival)
    } else if dy.abs() < 1e-6 {
        turns(incoming, h) + turns(h, arrival)
    } else {
        (turns(incoming, h) + 1. + turns(v, arrival))
            .min(turns(incoming, v) + 1. + turns(h, arrival))
    }
}
#[derive(Default)]
struct CongestionHistory {
    edge_mult: OrderedMap<String, f64>,
    hotspots: Vec<(Point, f64)>,
}
struct ExistingSegment {
    a: Point,
    b: Point,
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
    horiz: bool,
    cross_weight: f64,
}
fn build_existing_segments(
    routed: &Layout,
    base_cross: f64,
    history: &CongestionHistory,
) -> Vec<ExistingSegment> {
    let mut segs = Vec::new();
    for (id, r) in &routed.routes {
        let pts = coalesced(&r.points);
        if pts.len() < 2 {
            continue;
        }
        let mult = if id.starts_with("@reserved-") {
            1.0
        } else {
            history.edge_mult.get(id).copied().unwrap_or(1.0)
        };
        let cross_weight = base_cross * mult;
        for pair in pts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.distance(b) < 1e-7 {
                continue;
            }
            let horiz = (a.y - b.y).abs() < 1e-6;
            segs.push(ExistingSegment {
                a,
                b,
                x_min: a.x.min(b.x),
                x_max: a.x.max(b.x),
                y_min: a.y.min(b.y),
                y_max: a.y.max(b.y),
                horiz,
                cross_weight,
            });
        }
    }
    segs
}
struct StepCostCtx<'a> {
    start: Point,
    target: Point,
    segs: &'a [ExistingSegment],
    hotspots: &'a [(Point, f64)],
    min_lane_spacing: f64,
    pref_lane_spacing: f64,
}
fn step_route_cost(
    u: Point,
    v: Point,
    d: usize,
    nd: usize,
    prev_pt: Option<Point>,
    ctx: &StepCostCtx<'_>,
) -> f64 {
    step_route_cost_over(u, v, d, nd, prev_pt, ctx, ctx.segs.iter())
}
/// `step_route_cost` over a pre-filtered, order-preserving subset of `ctx.segs`.
fn step_route_cost_over<'s>(
    u: Point,
    v: Point,
    d: usize,
    nd: usize,
    prev_pt: Option<Point>,
    ctx: &StepCostCtx<'_>,
    segs: impl Iterator<Item = &'s ExistingSegment>,
) -> f64 {
    let &StepCostCtx {
        start,
        target,
        hotspots,
        min_lane_spacing,
        pref_lane_spacing,
        ..
    } = ctx;
    // Most steps only share a row or column with a segment end.
    // Test those axes before computing any Euclidean distances.
    let at_end = |p: Point| {
        (p.x - v.x).abs() < 1e-6
            && (p.y - v.y).abs() < 1e-6
            && p.distance(v) < 1e-6
            && v.distance(target) > 1e-6
    };
    let interior = |p: Point| p.distance(start) > 1e-6 && p.distance(target) > 1e-6;
    let u_horiz = nd == 0 || nd == 2;
    let vx_min = u.x.min(v.x);
    let vx_max = u.x.max(v.x);
    let vy_min = u.y.min(v.y);
    let vy_max = u.y.max(v.y);
    let prox_band = pref_lane_spacing.max(min_lane_spacing);
    let mut cost = 0.0;
    for seg in segs {
        let band_x = if u_horiz == seg.horiz && !u_horiz && prox_band > 1e-6 {
            prox_band - 1e-6
        } else {
            1e-6
        };
        let band_y = if u_horiz == seg.horiz && u_horiz && prox_band > 1e-6 {
            prox_band - 1e-6
        } else {
            1e-6
        };
        if vx_max < seg.x_min - band_x
            || vx_min > seg.x_max + band_x
            || vy_max < seg.y_min - band_y
            || vy_min > seg.y_max + band_y
        {
            continue;
        }
        if u_horiz == seg.horiz {
            if collinear_overlap(u, v, seg.a, seg.b) > 1e-6 {
                // Keep prohibitive overlap cost invariant under lattice subdivision.
                let already = prev_pt
                    .is_some_and(|pr| d == nd && collinear_overlap(pr, u, seg.a, seg.b) > 1e-6);
                if !already {
                    cost += 1e6;
                }
            } else if (at_end(seg.a) && interior(seg.a)) || (at_end(seg.b) && interior(seg.b)) {
                cost += 1e6;
            } else if let Some((gap, ov)) = parallel_segment_gap(u, v, seg.a, seg.b)
                && gap > 1e-6
                && gap < prox_band - 1e-6
            {
                let already = prev_pt.is_some_and(|pr| {
                    d == nd
                        && parallel_segment_gap(pr, u, seg.a, seg.b)
                            .is_some_and(|(pg, _)| (pg - gap).abs() < 1e-6)
                });
                if gap < min_lane_spacing - 1e-6 {
                    if !already {
                        cost +=
                            650.0 + 450.0 * (min_lane_spacing - gap) / min_lane_spacing.max(1.0);
                    }
                    cost += 0.25 * ov;
                } else if gap < pref_lane_spacing - 1e-6 {
                    if !already {
                        cost += 80.0
                            + 120.0 * (pref_lane_spacing - gap)
                                / (pref_lane_spacing - min_lane_spacing).max(1.0);
                    }
                    cost += 0.05 * ov;
                }
            }
            continue;
        }
        if proper_crossing(u, v, seg.a, seg.b) {
            cost += seg.cross_weight;
            continue;
        }
        let u_in_open = if seg.horiz {
            (u.y - seg.a.y).abs() < 1e-6 && u.x > seg.x_min + 1e-6 && u.x < seg.x_max - 1e-6
        } else {
            (u.x - seg.a.x).abs() < 1e-6 && u.y > seg.y_min + 1e-6 && u.y < seg.y_max - 1e-6
        };
        if u_in_open && d == nd {
            cost += seg.cross_weight;
            continue;
        }
        for pt in [seg.a, seg.b] {
            let pt_in_uv_open = if u_horiz {
                (pt.y - u.y).abs() < 1e-6 && pt.x > vx_min + 1e-6 && pt.x < vx_max - 1e-6
            } else {
                (pt.x - u.x).abs() < 1e-6 && pt.y > vy_min + 1e-6 && pt.y < vy_max - 1e-6
            };
            if (pt_in_uv_open || at_end(pt)) && interior(pt) {
                cost += 1e6;
                break;
            }
        }
    }
    for &(hp, penalty) in hotspots {
        if hp.x >= vx_min - 1e-6
            && hp.x <= vx_max + 1e-6
            && hp.y >= vy_min - 1e-6
            && hp.y <= vy_max + 1e-6
        {
            cost += penalty;
        }
    }
    cost
}
fn exit_cross_cost(target: Point, d: usize, arrival: usize, segs: &[ExistingSegment]) -> f64 {
    if d != arrival {
        return 0.0;
    }
    let arr_horiz = arrival == 0 || arrival == 2;
    let mut cost = 0.0;
    for seg in segs {
        if seg.horiz == arr_horiz {
            continue;
        }
        let t_in_open = if seg.horiz {
            (target.y - seg.a.y).abs() < 1e-6
                && target.x > seg.x_min + 1e-6
                && target.x < seg.x_max - 1e-6
        } else {
            (target.x - seg.a.x).abs() < 1e-6
                && target.y > seg.y_min + 1e-6
                && target.y < seg.y_max - 1e-6
        };
        if t_in_open {
            cost += seg.cross_weight;
        }
    }
    cost
}
/// Sort lattice tracks and merge values within 1e-3, always keeping the exact
/// `pinned` coordinates (the search's start and target) as representatives.
fn dedup_tracks(values: &mut Vec<f64>, pinned: [f64; 2]) {
    values.extend(pinned);
    values.stable_sort_by(f64::total_cmp);
    let is_pinned = |v: f64| pinned.iter().any(|p| p.to_bits() == v.to_bits());
    let mut out: Vec<f64> = Vec::with_capacity(values.len());
    for &v in values.iter() {
        if let Some(last) = out.last_mut()
            && v - *last < 1e-3
        {
            if v.to_bits() == last.to_bits() {
                continue;
            }
            match (is_pinned(*last), is_pinned(v)) {
                (false, true) => *last = v,
                (true, true) => out.push(v),
                _ => {}
            }
            continue;
        }
        out.push(v);
    }
    *values = out;
}
fn add_midline_tracks(obstacles: &[Rect], tol: f64, xs: &mut Vec<f64>, ys: &mut Vec<f64>) {
    let mut by_left: Vec<usize> = (0..obstacles.len()).collect();
    by_left.stable_sort_by(|&a, &b| obstacles[a].left().total_cmp(&obstacles[b].left()));
    for ia in 0..by_left.len() {
        let a = obstacles[by_left[ia]];
        for ib in (ia + 1)..by_left.len() {
            let b = obstacles[by_left[ib]];
            if b.left() <= a.right() + 1.0 {
                continue;
            }
            let y_lo = a.top().max(b.top());
            let y_hi = a.bottom().min(b.bottom());
            if y_hi > y_lo - tol {
                let band_lo = y_lo.min(y_hi);
                let band_hi = y_lo.max(y_hi);
                let blocked = (0..ib).any(|ic| {
                    let c = obstacles[by_left[ic]];
                    c.right() > a.right() + 1e-6
                        && c.left() < b.left() - 1e-6
                        && c.top() <= band_lo + 1e-6
                        && c.bottom() >= band_hi - 1e-6
                });
                if !blocked {
                    xs.push((a.right() + b.left()) / 2.);
                }
            }
            if b.top() <= a.top() + 1e-6 && b.bottom() >= a.bottom() - 1e-6 {
                break;
            }
        }
    }
    let mut by_top: Vec<usize> = (0..obstacles.len()).collect();
    by_top.stable_sort_by(|&a, &b| obstacles[a].top().total_cmp(&obstacles[b].top()));
    for ia in 0..by_top.len() {
        let a = obstacles[by_top[ia]];
        for ib in (ia + 1)..by_top.len() {
            let b = obstacles[by_top[ib]];
            if b.top() <= a.bottom() + 1.0 {
                continue;
            }
            let x_lo = a.left().max(b.left());
            let x_hi = a.right().min(b.right());
            if x_hi > x_lo - tol {
                let band_lo = x_lo.min(x_hi);
                let band_hi = x_lo.max(x_hi);
                let blocked = (0..ib).any(|ic| {
                    let c = obstacles[by_top[ic]];
                    c.bottom() > a.bottom() + 1e-6
                        && c.top() < b.top() - 1e-6
                        && c.left() <= band_lo + 1e-6
                        && c.right() >= band_hi - 1e-6
                });
                if !blocked {
                    ys.push((a.bottom() + b.top()) / 2.);
                }
            }
            if b.left() <= a.left() + 1e-6 && b.right() >= a.right() - 1e-6 {
                break;
            }
        }
    }
}
/// Mark the open interior of each obstacle directly in the sorted lattice.
/// A step is blocked when its *open* span overlaps that interior, including
/// steps that straddle an obstacle with no track through its center.
fn blocked_tracks(xs: &[f64], ys: &[f64], obstacles: &[Rect]) -> Vec<u8> {
    let (nx, ny) = (xs.len(), ys.len());
    let mut blocked = vec![0; nx * ny];
    for r in obstacles {
        let x0 = xs.partition_point(|&x| x <= r.left() + 1e-6);
        let x1 = xs.partition_point(|&x| x < r.right() - 1e-6);
        let y0 = ys.partition_point(|&y| y <= r.top() + 1e-6);
        let y1 = ys.partition_point(|&y| y < r.bottom() - 1e-6);
        for y in y0..y1 {
            for x in x0.saturating_sub(1)..x1.min(nx.saturating_sub(1)) {
                let i = y * nx + x;
                blocked[i] |= 1 << 0;
                blocked[i + 1] |= 1 << 2;
            }
        }
        for y in y0.saturating_sub(1)..y1.min(ny.saturating_sub(1)) {
            for x in x0..x1 {
                let i = y * nx + x;
                blocked[i] |= 1 << 1;
                blocked[i + nx] |= 1 << 3;
            }
        }
    }
    blocked
}

fn search(
    start: Point,
    target: Point,
    incoming: usize,
    arrival: usize,
    obstacles: &[Rect],
    routed: &Layout,
    o: &LayoutOptions,
) -> Result<Vec<Point>, Error> {
    search_with_history(
        start,
        target,
        incoming,
        arrival,
        obstacles,
        routed,
        o,
        &CongestionHistory::default(),
        None,
    )
}
fn outside_corridor_len(p: Point, v: Point, corr: (f64, f64, f64, f64)) -> f64 {
    let (cl, cr, ct, cb) = corr;
    if (p.y - v.y).abs() < 1e-9 {
        let len = (p.x - v.x).abs();
        if p.y < ct - 1e-9 || p.y > cb + 1e-9 {
            return len;
        }
        let sx0 = p.x.min(v.x);
        let sx1 = p.x.max(v.x);
        let inside = (sx1.min(cr) - sx0.max(cl)).max(0.);
        (len - inside).max(0.)
    } else {
        let len = (p.y - v.y).abs();
        if p.x < cl - 1e-9 || p.x > cr + 1e-9 {
            return len;
        }
        let sy0 = p.y.min(v.y);
        let sy1 = p.y.max(v.y);
        let inside = (sy1.min(cb) - sy0.max(ct)).max(0.);
        (len - inside).max(0.)
    }
}
/// Relax the current drawing to an undirected lattice. Reaching the
/// target costs at least one crossing for each occupied vertex left,
/// ignoring turns, length, congestion multipliers and clearance.
/// Leaving a wire transversely costs at least the base crossing price.
/// Turning onto it, arriving along it or touching a bend incurs the
/// overlap penalty. The two stubs may themselves touch other routes.
/// Skipping off-grid wires can only reduce this lower bound.
fn crossing_depth(
    xs: &[f64],
    ys: &[f64],
    blocked: &[u8],
    segments: &[ExistingSegment],
    start: usize,
    target: usize,
) -> Vec<u8> {
    let nx = xs.len();
    let n = blocked.len();
    // Reserve the last two values for undiscovered vertices, with or
    // without a wire. Clamping a long distance retains a lower bound.
    let mut depth = vec![254u8; n];
    if [xs, ys]
        .iter()
        .any(|tracks| tracks.windows(2).any(|t| t[1] - t[0] <= 2e-6))
    {
        depth.fill(0);
        return depth;
    }
    for seg in segments {
        let (fixed, run, a, b, lo, hi) = if seg.horiz {
            (ys, xs, seg.a.y, seg.b.y, seg.x_min, seg.x_max)
        } else {
            (xs, ys, seg.a.x, seg.b.x, seg.y_min, seg.y_max)
        };
        if (a - b).abs() > 1e-8 || hi - lo < 2e-6 {
            continue;
        }
        let c = fixed.partition_point(|&x| x < a - 1e-8);
        if c >= fixed.len() || (fixed[c] - a).abs() > 1e-8 {
            continue;
        }
        let lo_i = run.partition_point(|&x| x < lo - 1e-8);
        let hi_i = run.partition_point(|&x| x <= hi + 1e-8);
        for (j, &x) in run.iter().enumerate().take(hi_i).skip(lo_i) {
            if (x > lo + 1e-6 && x < hi - 1e-6) || (x - lo).abs() < 1e-8 || (x - hi).abs() < 1e-8 {
                let i = if seg.horiz { c * nx + j } else { j * nx + c };
                depth[i] = 255;
            }
        }
    }
    depth[start] = 254;
    depth[target] = 0;
    let mut queue = std::collections::VecDeque::new();
    queue.push_back(target);
    while let Some(i) = queue.pop_front() {
        let cost = depth[i];
        // Every step into j in the reverse graph costs the same, so
        // the first visit comes from a neighbor of minimum depth.
        let mut visit = |j| {
            if depth[j] == 254 {
                depth[j] = cost;
                queue.push_front(j);
            } else if depth[j] == 255 {
                depth[j] = (cost + 1).min(253);
                queue.push_back(j);
            }
        };
        let wall = blocked[i];
        let x = i % nx;
        if x + 1 < nx && wall & 1 == 0 {
            visit(i + 1);
        }
        if i + nx < n && wall & 2 == 0 {
            visit(i + nx);
        }
        if x > 0 && wall & 4 == 0 {
            visit(i - 1);
        }
        if i >= nx && wall & 8 == 0 {
            visit(i - nx);
        }
    }
    depth
}

#[allow(clippy::too_many_arguments)]
fn search_with_history(
    start: Point,
    target: Point,
    incoming: usize,
    arrival: usize,
    obstacles: &[Rect],
    routed: &Layout,
    o: &LayoutOptions,
    history: &CongestionHistory,
    endpoint_bounds: Option<Rect>,
) -> Result<Vec<Point>, Error> {
    shortest_path::<true>(
        start,
        target,
        incoming,
        arrival,
        obstacles,
        routed,
        o,
        history,
        endpoint_bounds,
    )
    .map(|(points, _)| points)
}

// With estimates disabled, the same graph and step costs give a
// uniform-cost search. Compare objective values, since paths can tie.
#[allow(clippy::too_many_arguments)]
fn shortest_path<const ASTAR: bool>(
    start: Point,
    target: Point,
    incoming: usize,
    arrival: usize,
    obstacles: &[Rect],
    routed: &Layout,
    o: &LayoutOptions,
    history: &CongestionHistory,
    endpoint_bounds: Option<Rect>,
) -> Result<(Vec<Point>, f64), Error> {
    if obstacles
        .iter()
        .any(|r| r.contains(start) || r.contains(target))
    {
        return Err(Error::Layout(
            "a port stub lies inside an obstacle; increase node separation".into(),
        ));
    }
    let base_cross = o.weights.crossing;
    let segs = build_existing_segments(routed, base_cross, history);
    let min_lane_spacing = o.lane_spacing.max(0.0);
    let pref_lane_spacing = o.lane_spacing.max(12.0);
    let corridor_bounds = (!segs.is_empty() && o.weights.crossing <= 2500.).then(|| {
        let mut min_x = start.x.min(target.x);
        let mut max_x = start.x.max(target.x);
        let mut min_y = start.y.min(target.y);
        let mut max_y = start.y.max(target.y);
        if let Some(ep) = endpoint_bounds {
            min_x = min_x.min(ep.left());
            max_x = max_x.max(ep.right());
            min_y = min_y.min(ep.top());
            max_y = max_y.max(ep.bottom());
        }
        (min_x - 72., max_x + 72., min_y - 72., max_y + 72.)
    });
    // A clear straight segment with no crossing/overlap/T-junction attains the lower bound.
    let straight_dir = if (start.y - target.y).abs() < 1e-7 {
        Some(if target.x >= start.x { 0 } else { 2 })
    } else if (start.x - target.x).abs() < 1e-7 {
        Some(if target.y >= start.y { 1 } else { 3 })
    } else {
        None
    };
    if ASTAR
        && let Some(sd) = straight_dir
        && sd == incoming
        && sd == arrival
        && !obstacles.iter().any(|r| r.blocks(start, target))
        && step_route_cost(
            start,
            target,
            incoming,
            sd,
            None,
            &StepCostCtx {
                start,
                target,
                segs: &segs,
                hotspots: &history.hotspots,
                min_lane_spacing,
                pref_lane_spacing,
            },
        ) < 1e-6
        && exit_cross_cost(target, sd, arrival, &segs) < 1e-6
    {
        return Ok((
            vec![start, target],
            start.manhattan_distance(target) / o.grid * o.weights.length,
        ));
    }
    let mut xs = vec![start.x, target.x];
    let mut ys = vec![start.y, target.y];
    for r in obstacles {
        xs.extend([r.left(), r.right()]);
        ys.extend([r.top(), r.bottom()]);
    }
    add_midline_tracks(obstacles, 2. * o.margin, &mut xs, &mut ys);
    let gap = o.lane_spacing.max(12.);
    let lane_gap = o.lane_spacing.max(12.);
    for p in [start, target] {
        if routed
            .routes
            .iter()
            .any(|(id, r)| !id.starts_with("@reserved-") && r.points.contains(&p))
        {
            xs.extend([p.x - gap, p.x + gap]);
            ys.extend([p.y - gap, p.y + gap]);
        }
    }
    // Bound distant port/route tracks to the relevant search corridor once the
    // lattice would otherwise be large (20+ node DAGs in unoptimized builds).
    let box_pad = (8. * o.stub).max(160.);
    let search_x_min = start.x.min(target.x) - box_pad;
    let search_x_max = start.x.max(target.x) + box_pad;
    let search_y_min = start.y.min(target.y) - box_pad;
    let search_y_max = start.y.max(target.y) + box_pad;
    let dense = obstacles.len() > 14 || routed.routes.len() > 12;
    let outside = |p: &Point| {
        p.x < search_x_min || p.x > search_x_max || p.y < search_y_min || p.y > search_y_max
    };
    for port in routed.ports.values() {
        let p = port.stub;
        if dense && outside(&p) {
            continue;
        }
        xs.extend([p.x - gap, p.x, p.x + gap]);
        ys.extend([p.y - gap, p.y, p.y + gap]);
    }
    let mut route_xs = Vec::new();
    let mut route_ys = Vec::new();
    for (id, route) in &routed.routes {
        if id.starts_with("@reserved-port:")
            && let Some(p) = route.points.last()
        {
            if dense && outside(p) {
                continue;
            }
            xs.extend([p.x - gap, p.x, p.x + gap]);
            ys.extend([p.y - gap, p.y, p.y + gap]);
        } else if !id.starts_with("@reserved-") {
            let cpts = coalesced(&route.points);
            for pair in cpts.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if dense
                    && (a.x.max(b.x) < search_x_min
                        || a.x.min(b.x) > search_x_max
                        || a.y.max(b.y) < search_y_min
                        || a.y.min(b.y) > search_y_max)
                {
                    continue;
                }
                if (a.y - b.y).abs() < 1e-6 {
                    ys.extend([a.y - lane_gap, a.y, a.y + lane_gap]);
                    route_ys.push(a.y);
                } else {
                    xs.extend([a.x - lane_gap, a.x, a.x + lane_gap]);
                    route_xs.push(a.x);
                }
            }
        }
    }
    let add_route_midpoints = |coords: &mut Vec<f64>, out: &mut Vec<f64>| {
        if coords.len() < 2 {
            return;
        }
        coords.stable_sort_by(f64::total_cmp);
        coords.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        let lo = (2. * min_lane_spacing - 1e-6).max(2.0);
        let hi = 2. * lane_gap - 1e-6;
        if lo <= hi {
            for w in coords.windows(2) {
                let d = w[1] - w[0];
                if d >= lo && d <= hi {
                    out.push((w[0] + w[1]) * 0.5);
                }
            }
        }
    };
    add_route_midpoints(&mut route_xs, &mut xs);
    add_route_midpoints(&mut route_ys, &mut ys);
    if let Some(min) = xs.iter().copied().reduce(f64::min) {
        xs.push(min - o.stub);
    }
    if let Some(max) = xs.iter().copied().reduce(f64::max) {
        xs.push(max + o.stub);
    }
    if let Some(min) = ys.iter().copied().reduce(f64::min) {
        ys.push(min - o.stub);
    }
    if let Some(max) = ys.iter().copied().reduce(f64::max) {
        ys.push(max + o.stub);
    }
    dedup_tracks(&mut xs, [start.x, target.x]);
    dedup_tracks(&mut ys, [start.y, target.y]);
    let nx = xs.len();
    let ny = ys.len();
    // Index existing segments by the rows and columns a move can touch.
    let prox_band = pref_lane_spacing.max(min_lane_spacing);
    let row_segs: Vec<Vec<usize>> = ys
        .iter()
        .map(|&y| {
            (0..segs.len())
                .filter(|&k| {
                    if segs[k].horiz && prox_band > 1e-6 {
                        (y - segs[k].a.y).abs() < prox_band - 1e-6
                    } else {
                        y >= segs[k].y_min - 1e-6 && y <= segs[k].y_max + 1e-6
                    }
                })
                .collect()
        })
        .collect();
    let col_segs: Vec<Vec<usize>> = xs
        .iter()
        .map(|&x| {
            (0..segs.len())
                .filter(|&k| {
                    if !segs[k].horiz && prox_band > 1e-6 {
                        (x - segs[k].a.x).abs() < prox_band - 1e-6
                    } else {
                        x >= segs[k].x_min - 1e-6 && x <= segs[k].x_max + 1e-6
                    }
                })
                .collect()
        })
        .collect();
    let step_ctx = StepCostCtx {
        start,
        target,
        segs: &segs,
        hotspots: &history.hotspots,
        min_lane_spacing,
        pref_lane_spacing,
    };
    let point = |i: usize| Point::new(xs[i % nx], ys[i / nx]);
    let edge_blocked = blocked_tracks(&xs, &ys, obstacles);
    let nearest = |values: &[f64], target: f64| {
        values
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (**a - target).abs().total_cmp(&(**b - target).abs()))
            .map(|(i, _)| i)
            .ok_or_else(|| Error::Layout("empty routing lattice".into()))
    };
    let si = nearest(&ys, start.y)? * nx + nearest(&xs, start.x)?;
    let ti = nearest(&ys, target.y)? * nx + nearest(&xs, target.x)?;
    // Flooding the full lattice is wasteful when the first few bends
    // give a clear path. Delay it until a search expands enough states
    // to justify the cost. Earlier queue entries retain valid bounds.
    let mut depth = Vec::new();
    let mut expansions = 0;
    let mut open = BinaryHeap::new();
    let mut distance = vec![f64::INFINITY; nx * ny * 4];
    let mut parent = vec![usize::MAX; distance.len()];
    let s = si * 4 + incoming;
    let sp = point(si);
    distance[s] = 0.;
    open.push(Queue::new(0., 0., sp, s));
    let dx_st = target.x - start.x;
    let dy_st = target.y - start.y;
    let backward_dir = [dx_st < -1e-6, dy_st < -1e-6, -dx_st < -1e-6, -dy_st < -1e-6];
    let mut finish = None;
    let mut best = f64::INFINITY;
    while let Some(q) = open.pop() {
        if q.g > distance[q.state] + 1e-8 {
            continue;
        }
        if q.f >= best + 2e-6 {
            break;
        }
        if q.f >= best {
            continue;
        }
        let i = q.state / 4;
        let d = q.state % 4;
        let p = q.point;
        if i == ti {
            if d == opposite(arrival) {
                continue;
            }
            let total =
                q.g + turns(d, arrival) * o.weights.bend + exit_cross_cost(p, d, arrival, &segs);
            // Match the relaxation tolerance below so roundoff alone
            // cannot move an elbow to the opposite end of a long run.
            if total + 1e-8 < best {
                best = total;
                finish = Some(q.state);
            }
            continue;
        }
        expansions += 1;
        if ASTAR && expansions == 128 + nx * ny / 64 && base_cross > 0. && !segs.is_empty() {
            depth = crossing_depth(&xs, &ys, &edge_blocked, &segs, si, ti);
        }
        let x = i % nx;
        let y = i / nx;
        let was_backward = backward_dir[d];
        let neighbors = [
            (x + 1 < nx, i + 1, 0),
            (y + 1 < ny, i + nx, 1),
            (x > 0, i.saturating_sub(1), 2),
            (y > 0, i.saturating_sub(nx), 3),
        ];
        for (valid, j, nd) in neighbors {
            if !valid || nd == opposite(d) {
                continue;
            }
            if edge_blocked[i] & (1 << nd) != 0 {
                continue;
            }
            let v = point(j);
            let mut cost =
                p.manhattan_distance(v) / o.grid * o.weights.length + turns(d, nd) * o.weights.bend;
            if !was_backward && backward_dir[nd] {
                cost += o.weights.backward;
            }
            // All remaining terms are nonnegative. Avoid scanning segments
            // when this direction state already has a cheaper arrival.
            let state = j * 4 + nd;
            if q.g + cost + 1e-8 >= distance[state] {
                continue;
            }
            let horizontal_step = nd == 0 || nd == 2;
            let lane_segs = if horizontal_step {
                &row_segs[y]
            } else {
                &col_segs[x]
            };
            if !lane_segs.is_empty() || !history.hotspots.is_empty() {
                let prev_pt = if parent[q.state] != usize::MAX {
                    Some(point(parent[q.state] / 4))
                } else {
                    None
                };
                cost += step_route_cost_over(
                    p,
                    v,
                    d,
                    nd,
                    prev_pt,
                    &step_ctx,
                    lane_segs.iter().map(|&k| &segs[k]),
                );
            }
            if let Some(corr) = corridor_bounds {
                let outside_px = outside_corridor_len(p, v, corr);
                if outside_px > 0. {
                    cost += 14.0 * (outside_px / o.grid.max(1.));
                }
            }
            let g = q.g + cost;
            if g + 1e-8 < distance[state] {
                let heuristic = v.manhattan_distance(target) / o.grid * o.weights.length
                    + bend_lower_bound(v, target, nd, arrival) * o.weights.bend;
                // After a prohibitive overlap an extra step *along* that
                // segment may be free. The first contact alone covers
                // the bound up to the full 1e6 penalty.
                let remaining = depth.get(j).copied().unwrap_or_default();
                let barrier = (f64::from(remaining) * base_cross).min((1e6 - g).max(0.));
                let f = if ASTAR { g + (heuristic + barrier) } else { g };
                if f >= best {
                    continue;
                }
                distance[state] = g;
                parent[state] = q.state;
                open.push(Queue::new(f, g, v, state));
            }
        }
    }
    let Some(mut state) = finish else {
        return Err(Error::Layout(
            "no obstacle-free orthogonal route exists".into(),
        ));
    };
    let mut points = Vec::new();
    loop {
        points.push(point(state / 4));
        if state == s {
            break;
        }
        state = parent[state];
        if state == usize::MAX {
            return Err(Error::Layout("broken A* predecessor chain".into()));
        }
    }
    points.reverse();
    simplify(&mut points);
    Ok((points, best))
}
pub fn proper_crossing(a: Point, b: Point, c: Point, d: Point) -> bool {
    let h = (a.y - b.y).abs() < 1e-6;
    let v = (c.x - d.x).abs() < 1e-6;
    if h && v {
        c.x > a.x.min(b.x) + 1e-6
            && c.x < a.x.max(b.x) - 1e-6
            && a.y > c.y.min(d.y) + 1e-6
            && a.y < c.y.max(d.y) - 1e-6
    } else if (a.x - b.x).abs() < 1e-6 && (c.y - d.y).abs() < 1e-6 {
        proper_crossing(c, d, a, b)
    } else {
        false
    }
}
pub fn collinear_overlap(a: Point, b: Point, c: Point, d: Point) -> f64 {
    if (a.y - b.y).abs() < 1e-6 && (c.y - d.y).abs() < 1e-6 && (a.y - c.y).abs() < 1e-6 {
        (a.x.max(b.x).min(c.x.max(d.x)) - a.x.min(b.x).max(c.x.min(d.x))).max(0.)
    } else if (a.x - b.x).abs() < 1e-6 && (c.x - d.x).abs() < 1e-6 && (a.x - c.x).abs() < 1e-6 {
        (a.y.max(b.y).min(c.y.max(d.y)) - a.y.min(b.y).max(c.y.min(d.y))).max(0.)
    } else {
        0.
    }
}
fn dedup_points(p: &mut Vec<Point>) {
    p.dedup_by(|a, b| a.distance(*b) < 1e-7);
}
/// A drawing/label view of a route. The public route keeps its mandatory stub
/// vertices; consumers that measure straight runs need their full length.
pub(crate) fn coalesced(points: &[Point]) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::new();
    for &point in points {
        if out.last().is_some_and(|p| p.distance(point) < 1e-7) {
            continue;
        }
        while out.len() >= 2 {
            let a = out[out.len() - 2];
            let b = out[out.len() - 1];
            let straight = ((a.x - b.x).abs() < 1e-6
                && (b.x - point.x).abs() < 1e-6
                && (b.y - a.y) * (point.y - b.y) >= 0.)
                || ((a.y - b.y).abs() < 1e-6
                    && (b.y - point.y).abs() < 1e-6
                    && (b.x - a.x) * (point.x - b.x) >= 0.);
            if !straight {
                break;
            }
            out.pop();
        }
        out.push(point);
    }
    out
}
fn simplify(p: &mut Vec<Point>) {
    dedup_points(p);
    let mut i = 1;
    while i + 1 < p.len() {
        let (a, b, c) = (p[i - 1], p[i], p[i + 1]);
        if ((a.x - b.x).abs() < 1e-6 && (b.x - c.x).abs() < 1e-6)
            || ((a.y - b.y).abs() < 1e-6 && (b.y - c.y).abs() < 1e-6)
        {
            p.remove(i);
        } else {
            i += 1;
        }
    }
}
/// Route all branches of a split or join as an ordered bundle. The outermost
/// branches turn nearest the hub. A folded stage can also include a single
/// right-angle transfer or a reversed row. Commit only a complete valid set.
pub(crate) fn coordinate_fan(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) -> bool {
    if scene.nodes.len() < 3 || scene.edges.is_empty() {
        return false;
    }
    // Group by physical face. Incoming and outgoing arrows can share
    // one named port and must leave room for one another at the turn.

    let n = scene.nodes.len();
    let index = |id: &str, side| 4 * scene.index(id).unwrap() + side_index(side);
    let mut peers = vec![Vec::new(); 4 * n];
    let paired = scene.edges.len() == 2 * (n - 1)
        && scene.edges.iter().all(|e| {
            matches!(e.source.constraint, PortConstraint::FixedRatio { .. })
                || matches!(e.target.constraint, PortConstraint::FixedRatio { .. })
        });
    let mut rail_pitch: f64 = 2. * o.stub;
    let mut labels_width = [0_f64; 2];
    let mut trunk = vec![0_f64; n];
    let mut turn_gap = 2. * o.stub;
    let mut extent = [f64::NEG_INFINITY; 2];
    let frame = l.nodes.values().copied().reduce(Rect::union).unwrap();
    for e in &scene.edges {
        let a = &l.ports[&port_key(e, true)];
        let b = &l.ports[&port_key(e, false)];
        // Clear the whole central column, including the wider of the
        // two bodies and any text on their vertical link. Moving one
        // nested turn later would spoil the order of the branches.
        if matches!((a.side, b.side), (Side::N, Side::S) | (Side::S, Side::N))
            && (a.point.x - b.point.x).abs() < 1e-6
        {
            let mut width = crate::labels::text_width(&crate::labels::connection_text(scene, e))
                .max(l.nodes[&e.source.node].w)
                .max(l.nodes[&e.target.node].w);
            // In a stack, one turn can pass several transfers before
            // reaching its row. A wider step farther up the same column
            // must clear the entire set of nested lanes.
            if o.viewport.is_some() {
                for r in l.nodes.values() {
                    if (r.x - a.point.x).abs() < 1e-6 {
                        width = width.max(r.w);
                    }
                }
            }
            for ep in [&e.source, &e.target] {
                let extra = &mut trunk[scene.index(&ep.node).unwrap()];
                let half = (width - l.nodes[&ep.node].w) * 0.5;
                *extra = extra.max(half + 2. * o.margin - o.stub);
            }
        }
        if paired {
            let (port, end) = if e.source.constraint.side().is_some() {
                (a, &e.source)
            } else {
                (b, &e.target)
            };
            if port.side == Side::E {
                rail_pitch = rail_pitch.max(
                    crate::labels::text_height(&crate::labels::connection_text(scene, e))
                        + 2. * o.margin,
                );
            }
            let width = &mut labels_width[usize::from(port.side == Side::E)];
            *width = width.max(crate::labels::port_caption_run(scene, end, o, true));
        }
        if a.side == b.side && matches!(a.side, Side::E | Side::W) {
            // Base all nested turns on the outside of the widest body.
            // A narrow outer peer must clear every wider inner neighbor.
            let dir = a.side.normal().0;
            let edge = &mut extent[usize::from(dir > 0.)];
            *edge = edge.max(dir * a.stub.x).max(dir * b.stub.x);
            turn_gap = turn_gap.max(
                crate::labels::text_width(&crate::labels::connection_text(scene, e))
                    + 2. * o.margin,
            );
            for ep in [&e.source, &e.target] {
                turn_gap = turn_gap.max(crate::labels::port_caption_run(scene, ep, o, true));
            }
        }
        if a.side == Side::N && b.side == Side::N {
            continue;
        }
        peers[index(&e.source.node, a.side)].push(&e.target.node);
        peers[index(&e.target.node, b.side)].push(&e.source.node);
    }
    let mut routes = OrderedMap::new();
    for e in &scene.edges {
        let a = &l.ports[&port_key(e, true)];
        let b = &l.ports[&port_key(e, false)];
        let mut points = vec![a.point, a.stub];
        match (a.side, b.side) {
            (Side::E, Side::W) | (Side::W, Side::E) | (Side::S, Side::N) | (Side::N, Side::S) => {
                let from = &peers[index(&e.source.node, a.side)];
                let to = &peers[index(&e.target.node, b.side)];
                // The end of a spoke at the corner of a cycle may
                // share its face with one rim edge. Nest turns in
                // the order of the busier face at the hub.
                if from.len().min(to.len()) > 2 {
                    return false;
                }
                let horizontal = matches!(a.side, Side::E | Side::W);
                let source_hub = if horizontal && from.len().max(to.len()) <= 2 {
                    // The rim can have two ports at a corner, while a
                    // partially connected hub sometimes has just one on
                    // this face. Count links on all four faces to tell.
                    let degree = |node: &str| {
                        let k = scene.index(node).unwrap() * 4;
                        peers[k..k + 4].iter().map(Vec::len).sum::<usize>()
                    };
                    (degree(&e.source.node) >= 4, from.len())
                        > (degree(&e.target.node) >= 4, to.len())
                } else {
                    from.len() > to.len()
                };
                let coordinate = |p: Point| if horizontal { p.y } else { p.x };
                if paired && horizontal && from.len().max(to.len()) == n - 1 {
                    let (hub, leaf, group) = if from.len() > 1 {
                        (a, &e.target.node, from)
                    } else {
                        (b, &e.source.node, to)
                    };
                    let row = group
                        .iter()
                        .filter(|&&peer| l.nodes[peer].y < l.nodes[leaf].y)
                        .count();
                    let opposite = group.len().saturating_sub(1 + row);
                    if hub.side == Side::E {
                        // The first and last peer use the innermost returns.
                        // Each successive turn encloses the previous one on
                        // all three sides, including the labels on the hub.
                        let rank = row.min(opposite) as f64;
                        let offset = (rank + 1.) * o.lane_spacing.max(16.);
                        let y = if row <= opposite {
                            frame.top() - (rank + 1.) * rail_pitch
                        } else {
                            frame.bottom() + (rank + 1.) * rail_pitch
                        };
                        let x = |p: &PortPlacement| {
                            if p.side == Side::E {
                                frame.right() + o.stub + labels_width[1] + offset
                            } else {
                                frame.left() - o.stub - offset
                            }
                        };
                        points.extend([
                            Point::new(x(a), a.stub.y),
                            Point::new(x(a), y),
                            Point::new(x(b), y),
                            Point::new(x(b), b.stub.y),
                        ]);
                    } else if (a.stub.y - b.stub.y).abs() > 1e-6 {
                        let rank = if l.nodes[leaf].y < hub.point.y {
                            row
                        } else {
                            opposite
                        };
                        let x = hub.stub.x
                            - labels_width[0]
                            - (rank + 1) as f64 * o.lane_spacing.max(12.);
                        points.extend([Point::new(x, a.stub.y), Point::new(x, b.stub.y)]);
                    }
                } else if (coordinate(a.stub) - coordinate(b.stub)).abs() > 1e-6 {
                    let (hub, leaf, port, group) = if source_hub {
                        (&e.source.node, &e.target.node, a, from)
                    } else {
                        (&e.target.node, &e.source.node, b, to)
                    };
                    let center = |id: &String| {
                        let r = l.nodes[id];
                        if horizontal { r.y } else { r.x }
                    };
                    // A missing spoke can put the median leaf opposite an
                    // off-center hub port. Nest by actual turn direction.
                    // Using the centers gives that turn zero offset rank,
                    // cutting across the rest of its own bundle.
                    let far = if source_hub { b } else { a };
                    let dy = coordinate(far.stub) - coordinate(port.stub);
                    let at = center(leaf);
                    let rank = group
                        .iter()
                        .filter(|&&peer| {
                            let delta = center(peer) - at;
                            delta * dy > 0. && delta.abs() > 1e-6
                        })
                        .count();
                    // On a double row, the outer arrow must turn first.
                    // Give the inner one a separate track even though both
                    // have the same leaf center and may be oppositely directed.
                    let rank = rank
                        + usize::from(
                            (coordinate(far.stub) - at) * dy < 0.
                                && group.iter().filter(|&&p| p == leaf).nth(1).is_some(),
                        );
                    let end = if source_hub { &e.source } else { &e.target };
                    let clearance = if horizontal {
                        trunk[scene.index(hub).unwrap()]
                    } else {
                        0.
                    };
                    let offset = (rank + 1) as f64 * o.lane_spacing.max(1.)
                        + crate::labels::port_caption_run(scene, end, o, horizontal).max(clearance);
                    let (nx, ny) = port.side.normal();
                    let lane = if horizontal {
                        port.stub.x + nx * offset
                    } else {
                        port.stub.y + ny * offset
                    };
                    let turn = |p: Point| {
                        if horizontal {
                            Point::new(lane, p.y)
                        } else {
                            Point::new(p.x, lane)
                        }
                    };
                    points.push(turn(a.stub));
                    points.push(turn(b.stub));
                }
            }
            (Side::E | Side::W, Side::N | Side::S) => points.push(Point::new(b.stub.x, a.stub.y)),
            (Side::N | Side::S, Side::E | Side::W) => points.push(Point::new(a.stub.x, b.stub.y)),
            (Side::E, Side::E) | (Side::W, Side::W) => {
                let mut rank = 0;
                for (hub, leaf) in [
                    (&e.source.node, &e.target.node),
                    (&e.target.node, &e.source.node),
                ] {
                    let y = l.nodes[hub].y;
                    let dy = l.nodes[leaf].y - y;
                    rank += peers[index(hub, a.side)]
                        .iter()
                        .filter(|&&id| {
                            let peer = l.nodes[id].y - y;
                            peer * dy > 0. && peer.abs() < dy.abs() - 1e-6
                        })
                        .count();
                }
                let s = a.side.normal().0;
                let x = s
                    * (extent[usize::from(s > 0.)]
                        + turn_gap
                        + rank as f64 * o.lane_spacing.max(16.));
                points.push(Point::new(x, a.stub.y));
                points.push(Point::new(x, b.stub.y));
            }
            (Side::N, Side::N) if a.stub.x > b.stub.x => {
                let y = l
                    .nodes
                    .values()
                    .filter(|r| r.right() >= b.stub.x && r.left() <= a.stub.x)
                    .map(|r| r.top() - o.stub - o.margin)
                    .fold(a.stub.y.min(b.stub.y), f64::min);
                points.push(Point::new(a.stub.x, y));
                points.push(Point::new(b.stub.x, y));
            }
            _ => return false,
        }
        points.extend([b.stub, b.point]);
        let mut route = Route {
            edge: e.id.clone(),
            points,
        };
        route.points.dedup_by(|a, b| a.distance(*b) < 1e-7);
        if !route_geometry_valid(scene, l, e, &route, o.margin) {
            return false;
        }
        routes.insert(e.id.clone(), route);
    }
    let values: Vec<_> = routes
        .values()
        .map(|r| (&r.edge, coalesced(&r.points)))
        .collect();
    for (i, (id_a, a)) in values.iter().enumerate() {
        for (id_b, b) in &values[i + 1..] {
            for p in a.windows(2) {
                for q in b.windows(2) {
                    if proper_crossing(p[0], p[1], q[0], q[1])
                        || unwanted_overlap(scene, l, id_a, id_b, p, q) > 1e-6
                    {
                        return false;
                    }
                }
            }
        }
    }
    l.routes.extend(routes);
    true
}
/// Give a return edge or planar four-node dependency an unmistakable outer rail.
pub(crate) fn coordinate_outer_routes(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &mut Layout,
) -> bool {
    let mut candidates = OrderedMap::new();
    let top = l
        .nodes
        .values()
        .map(|r| r.top())
        .fold(f64::INFINITY, f64::min)
        - 72.;
    let bottom = l
        .nodes
        .values()
        .map(|r| r.bottom())
        .fold(f64::NEG_INFINITY, f64::max)
        + 72.;
    let left = l
        .nodes
        .values()
        .map(|r| r.left())
        .fold(f64::INFINITY, f64::min)
        - 48.;
    let outer = scene.nodes.len() == 4
        && scene.edges.len() == 4
        && scene.edges.iter().any(|e| {
            l.ports[&port_key(e, true)].side == Side::W
                && l.ports[&port_key(e, false)].side == Side::S
        });
    for (i, e) in scene.edges.iter().enumerate() {
        let a = &l.ports[&port_key(e, true)];
        let b = &l.ports[&port_key(e, false)];
        let points = if a.side == Side::N
            && b.side == Side::N
            && scene.edges[..i].iter().any(|other| {
                other.source.node == e.target.node && other.target.node == e.source.node
            }) {
            vec![
                a.point,
                a.stub,
                Point::new(a.stub.x, top),
                Point::new(b.stub.x, top),
                b.stub,
                b.point,
            ]
        } else if outer && a.side == Side::W && b.side == Side::S {
            vec![
                a.point,
                a.stub,
                Point::new(left, a.stub.y),
                Point::new(left, bottom),
                Point::new(b.stub.x, bottom),
                b.stub,
                b.point,
            ]
        } else if outer && a.side == Side::E && b.side == Side::W {
            let x = (a.stub.x + b.stub.x) / 2.;
            vec![
                a.point,
                a.stub,
                Point::new(x, a.stub.y),
                Point::new(x, b.stub.y),
                b.stub,
                b.point,
            ]
        } else {
            continue;
        };
        let mut route = Route {
            edge: e.id.clone(),
            points,
        };
        route.points.dedup_by(|a, b| a.distance(*b) < 1e-7);
        if !route_geometry_valid(scene, l, e, &route, o.margin) {
            return false;
        }
        candidates.insert(e.id.clone(), route);
    }
    if candidates.is_empty() {
        return false;
    }
    let routes: Vec<_> = scene
        .edges
        .iter()
        .map(|e| candidates.get(&e.id).unwrap_or(&l.routes[&e.id]))
        .collect();
    for (i, a) in routes.iter().enumerate() {
        for b in &routes[i + 1..] {
            for p in a.points.windows(2) {
                for q in b.points.windows(2) {
                    if proper_crossing(p[0], p[1], q[0], q[1])
                        || collinear_overlap(p[0], p[1], q[0], q[1]) > 1e-6
                    {
                        return false;
                    }
                }
            }
        }
    }
    let before_targets: OrderedMap<String, Route> = candidates
        .keys()
        .filter_map(|id| l.routes.get(id).map(|r| (id.clone(), r.clone())))
        .collect();
    let before_prox = batch_proximity_violations(&l.routes, &before_targets, o.lane_spacing);
    let after_prox = batch_proximity_violations(&l.routes, &candidates, o.lane_spacing);
    if after_prox.0 > before_prox.0 || after_prox.1 > before_prox.1 + 1e-3 {
        return false;
    }
    l.routes.extend(candidates);
    true
}
pub fn nudge_channels(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) {
    // Sequential WueOrtho (2025) passes: nudge vertical interior tracks first,
    // write updated X coordinates into routes, then recompute horizontal interior
    // tracks from the updated routes before nudging Y.
    nudge_channels_axis(scene, o, l, false);
    nudge_channels_axis(scene, o, l, true);
    // Lane separation shifts interior runs and can leave sub-grid staircase or
    // U-turn jogs behind; straighten them once lanes are final.
    dejitter(scene, o, l);
}
/// Inserting one lane at a new position reverses precisely the pairs
/// between it and the lanes it passes. Walk outwards in both directions,
/// then undo the walk. Equal improvements keep the first (from, to) in
/// declaration order just as a full rescore of every insertion would.
fn improve_lane_order<T>(
    group: &mut [T],
    cost: impl Fn(&T, &T) -> i32,
    valid: impl Fn(&[T]) -> bool,
) {
    fn move_to<T>(group: &mut [T], from: usize, to: usize) {
        if from < to {
            group[from..=to].rotate_left(1);
        } else if to < from {
            group[to..=from].rotate_right(1);
        }
    }
    let n = group.len();
    for _ in 0..2 * n {
        let mut best = (0, 0, 0);
        for from in 0..n {
            for end in [0, n - 1] {
                let mut i = from;
                let mut delta = 0;
                while i != end {
                    let j = if i < end { i + 1 } else { i - 1 };
                    let a = &group[i.min(j)];
                    let b = &group[i.max(j)];
                    delta += cost(b, a) - cost(a, b);
                    group.swap(i, j);
                    let candidate = (delta, from, j);
                    if candidate < best && valid(group) {
                        best = candidate;
                    }
                    i = j;
                }
                move_to(group, end, from);
            }
        }
        if best.0 == 0 {
            break;
        }
        move_to(group, best.1, best.2);
    }
}

fn nudge_channels_axis(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &mut Layout,
    target_horizontal: bool,
) {
    use crate::collections::{OrderedMap, OrderedSet};
    #[derive(Clone, Copy)]
    struct Segment<'a> {
        edge: &'a str,
        index: usize,
        coord: f64,
        start: f64,
        end: f64,
        legs: [(f64, i8); 2],
        fixed: bool,
        low_stub: f64,
        high_stub: f64,
    }
    #[derive(Clone, Copy)]
    struct BarrierSegment<'a> {
        edge: &'a str,
        group: usize,
        coord: f64,
        start: f64,
        end: f64,
    }
    let pair_cost = |a: &Segment, b: &Segment| -> i32 {
        let mut cost = 0;
        for (pos, side) in a.legs {
            if side > 0 && pos >= b.start - 1e-6 && pos <= b.end + 1e-6 {
                cost += 2;
            }
        }
        for (pos, side) in b.legs {
            if side < 0 && pos >= a.start - 1e-6 && pos <= a.end + 1e-6 {
                cost += 2;
            }
        }
        let a_bias = a.legs[0].1 as i32 + a.legs[1].1 as i32;
        let b_bias = b.legs[0].1 as i32 + b.legs[1].1 as i32;
        if a_bias > b_bias {
            cost += 1;
        }
        cost
    };
    let mut raw_segments: Vec<Segment> = Vec::new();
    let mut ext_segments: Vec<BarrierSegment> = Vec::new();
    let min_interior_len = o.margin.min(8.);
    for e in &scene.edges {
        let Some(r) = l.routes.get(&e.id) else {
            continue;
        };
        let locked = effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref())
            .iter()
            .any(|a| a.name == "route");
        let a_port = l.ports.get(&port_key(e, true));
        let b_port = l.ports.get(&port_key(e, false));
        let seg_count = r.points.len().saturating_sub(1);
        for i in 0..seg_count {
            let (a, b) = (r.points[i], r.points[i + 1]);
            let horizontal = (a.y - b.y).abs() < 1e-6;
            if horizontal != target_horizontal {
                continue;
            }
            let coord = if horizontal { a.y } else { a.x };
            let (start, end) = if horizontal {
                (a.x.min(b.x), a.x.max(b.x))
            } else {
                (a.y.min(b.y), a.y.max(b.y))
            };
            if i == 0 || i + 1 >= seg_count || end - start < min_interior_len {
                if end - start > 1e-6 {
                    ext_segments.push(BarrierSegment {
                        edge: &e.id,
                        group: usize::MAX,
                        coord,
                        start,
                        end,
                    });
                }
                continue;
            }
            let before = r.points[i - 1];
            let after = r.points[i + 2];
            let leg = |pt: Point, other: Point| -> (f64, i8) {
                let (pos, delta) = if horizontal {
                    (pt.x, other.y - pt.y)
                } else {
                    (pt.y, other.x - pt.x)
                };
                let side = if delta.abs() <= 1e-6 {
                    0
                } else if delta > 0. {
                    1
                } else {
                    -1
                };
                (pos, side)
            };
            let legs = [leg(a, before), leg(b, after)];
            let fixed = locked || legs[0].1 == 0 || legs[1].1 == 0;
            let mut low_stub = f64::NEG_INFINITY;
            let mut high_stub = f64::INFINITY;
            if !fixed {
                if i == 1
                    && legs[0].1 != 0
                    && let Some(port) = a_port
                {
                    let (nx, ny) = port.side.normal();
                    let n = if horizontal { ny } else { nx };
                    let s_coord = if horizontal { port.stub.y } else { port.stub.x };
                    if n > 0. {
                        low_stub = low_stub.max(s_coord);
                    } else if n < 0. {
                        high_stub = high_stub.min(s_coord);
                    }
                }
                if i + 2 == r.points.len() - 1
                    && legs[1].1 != 0
                    && let Some(port) = b_port
                {
                    let (nx, ny) = port.side.normal();
                    let n = if horizontal { ny } else { nx };
                    let s_coord = if horizontal { port.stub.y } else { port.stub.x };
                    if n > 0. {
                        low_stub = low_stub.max(s_coord);
                    } else if n < 0. {
                        high_stub = high_stub.min(s_coord);
                    }
                }
            }
            raw_segments.push(Segment {
                edge: &e.id,
                index: i,
                coord,
                start,
                end,
                legs,
                fixed,
                low_stub,
                high_stub,
            });
        }
    }
    raw_segments.stable_sort_by(|a, b| {
        a.coord
            .total_cmp(&b.coord)
            .then_with(|| a.start.total_cmp(&b.start))
            .then_with(|| a.edge.cmp(b.edge))
            .then_with(|| a.index.cmp(&b.index))
    });
    let valid_fixed_order = |items: &[Segment]| -> bool {
        let mut last_fixed = f64::NEG_INFINITY;
        for s in items {
            if s.fixed {
                if s.coord < last_fixed - 1e-6 {
                    return false;
                }
                last_fixed = s.coord;
            }
        }
        true
    };
    let edge_conflicts = |l: &Layout, targets: &OrderedMap<String, Route>| -> (usize, usize) {
        let mut cross = 0;
        let mut ovlp = 0;
        let all_coalesced: Vec<(&str, Vec<Point>)> = scene
            .edges
            .iter()
            .filter_map(|e| {
                targets
                    .get(&e.id)
                    .or_else(|| l.routes.get(&e.id))
                    .map(|r| (e.id.as_str(), coalesced(&r.points)))
            })
            .collect();
        for &(id_a, ref ca) in &all_coalesced {
            if !targets.contains_key(id_a) {
                continue;
            }
            for &(id_b, ref cb) in &all_coalesced {
                if id_a == id_b || (id_b < id_a && targets.contains_key(id_b)) {
                    continue;
                }
                for p in ca.windows(2) {
                    for q in cb.windows(2) {
                        if proper_crossing(p[0], p[1], q[0], q[1]) {
                            cross += 1;
                        } else if unwanted_overlap(scene, l, id_a, id_b, p, q) > 1e-6 {
                            ovlp += 1;
                        }
                    }
                }
            }
        }
        (cross, ovlp)
    };
    let preferred_spacing = o.lane_spacing.max(12.);
    let mut membership = vec![usize::MAX; raw_segments.len()];
    let mut groups: Vec<Vec<Segment>> = Vec::new();
    for seed in 0..raw_segments.len() {
        if membership[seed] != usize::MAX {
            continue;
        }
        membership[seed] = groups.len();
        let mut stack = vec![seed];
        let mut component = Vec::new();
        while let Some(cur) = stack.pop() {
            let seg = &raw_segments[cur];
            component.push(*seg);
            for (nxt, other) in raw_segments.iter().enumerate() {
                if membership[nxt] == usize::MAX
                    && other.edge != seg.edge
                    && (other.coord - seg.coord).abs() < preferred_spacing - 1e-6
                    // Two elbows that meet at the same endpoint look like
                    // a junction even though their overlap has zero length.
                    && seg.start <= other.end + 1e-6
                    && other.start <= seg.end + 1e-6
                {
                    membership[nxt] = groups.len();
                    stack.push(nxt);
                }
            }
        }
        component.stable_sort_by(|a, b| {
            a.coord
                .total_cmp(&b.coord)
                .then_with(|| a.start.total_cmp(&b.start))
                .then_with(|| a.edge.cmp(b.edge))
                .then_with(|| a.index.cmp(&b.index))
        });
        groups.push(component);
    }
    let all_barriers: Vec<BarrierSegment> = raw_segments
        .iter()
        .zip(membership)
        .map(|(s, group)| BarrierSegment {
            edge: s.edge,
            group,
            coord: s.coord,
            start: s.start,
            end: s.end,
        })
        .chain(ext_segments.iter().copied())
        .collect();
    for (group_id, mut group) in groups.into_iter().enumerate() {
        if group.iter().all(|s| s.fixed) {
            continue;
        }
        if group.len() < 2 {
            let solo = &group[0];
            let near_ext = ext_segments.iter().any(|b| {
                b.edge != solo.edge
                    && solo.start < b.end - 1e-6
                    && b.start < solo.end - 1e-6
                    && (b.coord - solo.coord).abs() < preferred_spacing - 1e-6
            });
            if !near_ext {
                continue;
            }
        }
        {
            let mut seen = OrderedSet::new();
            if !group.iter().all(|s| seen.insert(s.edge)) {
                continue;
            }
        }
        if group.len() >= 2 {
            group.stable_sort_by(|a, b| {
                let ab = a.legs[0].1 as i32 + a.legs[1].1 as i32;
                let bb = b.legs[0].1 as i32 + b.legs[1].1 as i32;
                ab.cmp(&bb)
                    .then_with(|| a.coord.total_cmp(&b.coord))
                    .then_with(|| a.edge.cmp(b.edge))
            });
            if !valid_fixed_order(&group) {
                let mut fixed_segs: Vec<Segment> =
                    group.iter().filter(|s| s.fixed).copied().collect();
                fixed_segs
                    .stable_sort_by(|a, b| a.coord.total_cmp(&b.coord).then(a.edge.cmp(b.edge)));
                let mut fi = 0;
                for s in &mut group {
                    if s.fixed {
                        *s = fixed_segs[fi];
                        fi += 1;
                    }
                }
            }
            if group.len() <= 24 {
                improve_lane_order(&mut group, pair_cost, valid_fixed_order);
            }
        }
        let mut base_bounds: Vec<(f64, f64)> = Vec::with_capacity(group.len());
        let mut bounds_ok = true;
        for s in &group {
            if s.fixed {
                base_bounds.push((s.coord, s.coord));
                continue;
            }
            let e = scene.edge(s.edge).unwrap();
            let mut obs = obstacles(scene, l, e, o.margin);
            obs.extend(endpoint_obstacles(scene, l, e, o.margin));
            let mut low = (s.coord - 256.).max(s.low_stub);
            let mut high = (s.coord + 256.).min(s.high_stub);
            for r in obs {
                let along = if target_horizontal {
                    (r.left(), r.right())
                } else {
                    (r.top(), r.bottom())
                };
                if along.0 >= s.end - 1e-6 || along.1 <= s.start + 1e-6 {
                    continue;
                }
                let normal = if target_horizontal {
                    (r.top(), r.bottom())
                } else {
                    (r.left(), r.right())
                };
                if normal.1 <= s.coord + 1e-6 {
                    low = low.max(normal.1);
                }
                if normal.0 >= s.coord - 1e-6 {
                    high = high.min(normal.0);
                }
            }
            if low > high {
                bounds_ok = false;
                break;
            }
            base_bounds.push((low, high));
        }
        if !bounds_ok {
            continue;
        }
        let desired: Vec<f64> = group.iter().map(|s| s.coord).collect();
        let weights = vec![1.; group.len()];
        let before_targets: OrderedMap<String, Route> = group
            .iter()
            .map(|s| (s.edge.to_owned(), l.routes[s.edge].clone()))
            .collect();
        let (before_cross, before_ovlp) = edge_conflicts(l, &before_targets);
        let before_prox = batch_proximity_violations(&l.routes, &before_targets, o.lane_spacing);
        let spacing_trials = if o.lane_spacing < preferred_spacing - 1e-6 {
            vec![preferred_spacing, o.lane_spacing]
        } else {
            vec![preferred_spacing]
        };
        let mut committed = false;
        for spacing in spacing_trials {
            let mut constraints = Vec::new();
            let mut trial_bounds_ok = true;
            for (i, s) in group.iter().enumerate() {
                if i > 0 && !(group[i - 1].fixed && s.fixed) {
                    constraints.push(crate::solver::Constraint::separation(i - 1, i, spacing));
                }
                if s.fixed {
                    constraints.push(crate::solver::Constraint::fixed(i, s.coord));
                } else {
                    let (mut low, mut high) = base_bounds[i];
                    if spacing > 1e-6 {
                        for b in &all_barriers {
                            if b.edge == s.edge
                                || b.group == group_id
                                || b.start >= s.end - 1e-6
                                || s.start >= b.end - 1e-6
                            {
                                continue;
                            }
                            let d = s.coord - b.coord;
                            if d.abs() < spacing - 1e-6 {
                                let push_pos = b.coord + spacing;
                                let push_neg = b.coord - spacing;
                                let prefer_neg = d < -1e-6
                                    || (d.abs() <= 1e-6 && (s.legs[0].1 + s.legs[1].1) < 0);
                                if prefer_neg {
                                    if push_neg >= low - 1e-6 {
                                        high = high.min(push_neg);
                                    } else if push_pos <= high + 1e-6 {
                                        low = low.max(push_pos);
                                    } else {
                                        high = high.min(push_neg);
                                    }
                                } else if push_pos <= high + 1e-6 {
                                    low = low.max(push_pos);
                                } else if push_neg >= low - 1e-6 {
                                    high = high.min(push_neg);
                                } else {
                                    low = low.max(push_pos);
                                }
                            } else if d > 0. {
                                low = low.max(b.coord + spacing);
                            } else {
                                high = high.min(b.coord - spacing);
                            }
                        }
                    }
                    if low > high + 1e-6 {
                        trial_bounds_ok = false;
                        break;
                    }
                    constraints.push(crate::solver::Constraint {
                        coefficients: vec![(i, 1.)],
                        rhs: low,
                        equality: false,
                    });
                    constraints.push(crate::solver::Constraint {
                        coefficients: vec![(i, -1.)],
                        rhs: -high,
                        equality: false,
                    });
                }
            }
            if !trial_bounds_ok {
                continue;
            }
            let Ok(lanes) = crate::solver::project(&desired, &weights, &constraints) else {
                continue;
            };
            let mut candidates = OrderedMap::new();
            for (s, lane) in group.iter().zip(lanes) {
                let route = candidates
                    .entry(s.edge.to_owned())
                    .or_insert_with(|| l.routes[s.edge].clone());
                for p in &mut route.points[s.index..=s.index + 1] {
                    if target_horizontal {
                        p.y = lane;
                    } else {
                        p.x = lane;
                    }
                }
            }
            let mut valid = true;
            for (id, r) in &candidates {
                let e = scene.edge(id).unwrap();
                if !route_geometry_valid(scene, l, e, r, o.margin) {
                    valid = false;
                    break;
                }
                let external = obstacles(scene, l, e, o.margin);
                let mut internal = external.clone();
                internal.extend(endpoint_obstacles(scene, l, e, o.margin));
                for (i, p) in r.points.windows(2).enumerate() {
                    if (p[0].x - p[1].x).abs() > 1e-6 && (p[0].y - p[1].y).abs() > 1e-6 {
                        valid = false;
                        break;
                    }
                    let obs = if i == 0 || i + 2 == r.points.len() {
                        &external
                    } else {
                        &internal
                    };
                    if obs.iter().any(|ob| ob.blocks(p[0], p[1])) {
                        valid = false;
                        break;
                    }
                }
                if !valid {
                    break;
                }
                let a = &l.ports[&port_key(e, true)];
                let b = &l.ports[&port_key(e, false)];
                for (port, tip) in [(a, r.points[1]), (b, r.points[r.points.len() - 2])] {
                    let (nx, ny) = port.side.normal();
                    let dx = tip.x - port.point.x;
                    let dy = tip.y - port.point.y;
                    if dx * nx + dy * ny < o.margin - 1e-6 || (dx * ny - dy * nx).abs() > 1e-6 {
                        valid = false;
                    }
                }
                if !valid {
                    break;
                }
            }
            if valid {
                let (after_cross, after_ovlp) = edge_conflicts(l, &candidates);
                let after_prox = batch_proximity_violations(&l.routes, &candidates, o.lane_spacing);
                if after_cross > before_cross
                    || after_ovlp > before_ovlp
                    || (after_ovlp == before_ovlp
                        && (after_prox.0 > before_prox.0 || after_prox.1 > before_prox.1 + 1e-3))
                {
                    valid = false;
                }
            }
            if valid && before_ovlp == 0 {
                let creates_micro_jog = candidates.iter().any(|(id, cand_r)| {
                    crate::labels::interior_micro_jog_count(&cand_r.points, 12.0 - 1e-6)
                        > crate::labels::interior_micro_jog_count(&l.routes[id].points, 12.0 - 1e-6)
                });
                if creates_micro_jog {
                    valid = false;
                }
            }
            if valid {
                l.routes.extend(candidates);
                committed = true;
                break;
            }
        }
        if !committed {
            l.diagnostics.push(
                "A shared channel could not be separated without breaking port/obstacle clearance"
                    .into(),
            );
        }
    }
}

#[cfg(test)]
mod ordering_tests {
    use super::*;

    #[test]
    fn lane_insertions_match_full_rescoring_with_fixed_tracks_and_ties() {
        let mut seed = 0x47852a4u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        for n in 0..=14 {
            for _ in 0..48 {
                let costs: Vec<_> = (0..n * n).map(|_| (next() % 5) as i32).collect();
                let fixed: Vec<_> = (0..n).map(|_| next() % 3 == 0).collect();
                let valid = |order: &[usize]| {
                    order
                        .iter()
                        .copied()
                        .filter(|&i| fixed[i])
                        .map(|i| i / 2)
                        .is_sorted()
                };
                let cost = |&a: &usize, &b: &usize| costs[a * n + b];
                let total = |order: &[usize]| {
                    let mut sum = 0;
                    for (i, a) in order.iter().enumerate() {
                        for b in &order[i + 1..] {
                            sum += cost(a, b);
                        }
                    }
                    sum
                };
                let mut actual: Vec<usize> = (0..n).collect();
                let mut expected = actual.clone();
                improve_lane_order(&mut actual, cost, valid);
                for _ in 0..2 * n {
                    let mut best = total(&expected);
                    let mut winner = None;
                    for from in 0..n {
                        for to in 0..n {
                            let mut trial = expected.clone();
                            let moved = trial.remove(from);
                            trial.insert(to, moved);
                            let score = total(&trial);
                            if score < best && valid(&trial) {
                                best = score;
                                winner = Some(trial);
                            }
                        }
                    }
                    let Some(improved) = winner else { break };
                    expected = improved;
                }
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    fn reverse_crossing_bound_observes_gaps_obstacles_and_stub_exemptions() {
        let xs = [0., 16., 32., 48., 64.];
        let ys = [0., 16., 32., 48.];
        let mut l = Layout::default();
        for (x, end) in [(16., 48.), (48., 32.)] {
            let edge = format!("column-{x}");
            l.routes.insert(
                edge.clone(),
                Route {
                    edge,
                    points: vec![Point::new(x, 0.), Point::new(x, end)],
                },
            );
        }
        let segs = build_existing_segments(&l, 2000., &CongestionHistory::default());
        let bound = |from, to, walls: &[Rect]| {
            crossing_depth(&xs, &ys, &blocked_tracks(&xs, &ys, walls), &segs, from, to)[from]
        };
        // The first wire spans the full grid. The second has a gap in
        // the bottom row, which the box closes off in the next search.
        assert_eq!(bound(5, 9, &[]), 1);
        assert_eq!(bound(5, 9, &[Rect::new(48., 48., 16., 16.)]), 2);
        assert_eq!(bound(6, 9, &[]), 0);
        assert_eq!(bound(5, 6, &[]), 0);
    }

    #[test]
    fn astar_cost_matches_dijkstra_on_seeded_visibility_lattices() {
        let mut state = 0x71254au32;
        let mut roll = |n: u32| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state % n
        };
        for case in 0..256 {
            let mut o = LayoutOptions::default();
            o.weights.crossing =
                [0., 100., 1200., 2000., 3500., 5000., 1e5, 1.1e6][roll(8) as usize];
            o.weights.length = [0., 1.5, 2.25, 0.1][roll(4) as usize];
            o.weights.bend = [0., 18., 120., 320.][roll(4) as usize];
            o.weights.backward = [0., 50., 80., 160.][roll(4) as usize];
            o.lane_spacing = [8., 11., 12., 16.][roll(4) as usize];
            let mut obstacles = vec![];
            let mut l = Layout::default();
            let mut h = CongestionHistory::default();
            let point = |x: u32, y: u32| Point::new((x as f64 - 4.) * 16., (y as f64 - 4.) * 16.);
            let start = point(roll(4), roll(9));
            let mut target = point(roll(4) + 5, roll(9));
            if case % 5 == 0 {
                target.y = start.y
                    + [
                        0.,
                        0.0000003,
                        0.00000101,
                        0.000000999,
                        0.00001,
                        0.0001,
                        0.0009,
                        0.00101,
                    ][roll(8) as usize];
            }
            let incoming = roll(4) as usize;
            let arrival = roll(4) as usize;
            for _ in 0..roll(5) {
                let p = point(roll(9), roll(9));
                let r = Rect::new(
                    p.x,
                    p.y,
                    16. * (1 + roll(4)) as f64,
                    16. * (1 + roll(4)) as f64,
                );
                if !r.contains(start) && !r.contains(target) {
                    obstacles.push(r);
                }
            }
            for k in 0..(2 + roll(8)) {
                let a = point(roll(9), roll(9));
                let b = point(roll(9), roll(9));
                let c = if roll(2) == 0 {
                    Point::new(a.x, b.y)
                } else {
                    Point::new(b.x, a.y)
                };
                let edge = format!("e{k}");
                let mut points = vec![a, c, b];
                if roll(3) == 1 {
                    points.pop();
                }
                if roll(3) == 2 {
                    points.remove(0);
                }
                if roll(4) == 3 {
                    h.hotspots.push((c, 500.));
                    h.edge_mult.insert(edge.clone(), 2.5);
                }
                if case % 7 == 0 {
                    let shift = [0., 1e-9, -1e-8, 1e-6, -1e-7, 0.0004][roll(6) as usize];
                    for p in &mut points {
                        p.x += shift;
                    }
                }
                l.routes.insert(edge.clone(), Route { edge, points });
            }
            let a = shortest_path::<true>(
                start, target, incoming, arrival, &obstacles, &l, &o, &h, None,
            );
            let b = shortest_path::<false>(
                start, target, incoming, arrival, &obstacles, &l, &o, &h, None,
            );
            match (a, b) {
                (Ok((_, estimated)), Ok((_, reference))) => assert!(
                    (estimated - reference).abs() < 1e-5,
                    "case {case}: {estimated} vs {reference}"
                ),
                (Err(_), Err(_)) => {}
                pair => panic!("reachability mismatch in case {case}: {pair:?}"),
            }
        }
    }

    #[test]
    fn blocked_steps_match_open_rectangle_predicate_in_both_directions() {
        let xs = [-24., -6., -3., 0., 9., 10., 16., 60.];
        let ys = [-16., -5., 0., 2., 5., 12., 16., 60.];
        let n = xs.len();
        // Include obstacles between adjacent tracks, aligned boundaries,
        // partially outside the lattice, and subpixel offsets at tolerance.
        for x in [-100., -24., -6., -0.5e-6, 0., 3., 4. + 1.1e-6, 16., 99.] {
            for y in [-45., -5., 0., 2., 4., 7., 16., 60., 80.] {
                for (w, h) in [(0.2, 1.), (12., 10.), (180., 6.), (8., 110.)] {
                    let rs = [Rect::new(x, y, w, h), Rect::new(13., 8., 2., 7.)];
                    let mask = blocked_tracks(&xs, &ys, &rs);
                    for (row, &py) in ys.iter().enumerate() {
                        for (col, &px) in xs.iter().enumerate() {
                            let a = Point::new(px, py);
                            let i = row * n + col;
                            let check = |b, d, other| {
                                let blocked = rs.iter().any(|r| r.blocks(a, b));
                                assert_eq!(mask[i] & (1_u8 << d) != 0, blocked);
                                assert_eq!(mask[other] & (1_u8 << opposite(d)) != 0, blocked);
                            };
                            if col + 1 < n {
                                check(Point::new(xs[col + 1], py), 0, i + 1);
                            }
                            if row + 1 < ys.len() {
                                check(Point::new(px, ys[row + 1]), 1, i + n);
                            }
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn equality_and_heap_order_agree_for_every_tie_break() {
        let entries = [
            Queue::new(0., 1., Point::new(0., 0.), 1),
            Queue::new(0., 2., Point::new(0., 0.), 1),
            Queue::new(-0., 1., Point::new(0., 0.), 1),
            Queue::new(f64::NAN, 1., Point::new(4., 8.), 2),
        ];
        for a in entries {
            for b in entries {
                assert_eq!(a == b, a.cmp(&b) == Ordering::Equal);
            }
        }
    }
    #[test]
    fn tied_states_keep_their_spatial_order_across_the_origin() {
        let entry = |x, y| Queue::new(12., 3., Point::new(x, y), 2);
        for c in [-5., -1., 1.] {
            assert!(entry(c, c) > entry(c + 2., c));
            assert!(entry(c, c) > entry(c, c + 2.));
        }
    }
    #[test]
    fn equal_f_ties_prefer_larger_g_deterministically() {
        let mut heap = BinaryHeap::new();
        let shallow = Queue::new(100., 20., Point::new(10., 20.), 1);
        let deep = Queue::new(100. + 2e-7, 80., Point::new(30., 40.), 2);
        heap.push(shallow);
        heap.push(deep);
        assert_eq!(heap.pop().unwrap().state, 2);
        assert_eq!(heap.pop().unwrap().state, 1);
    }
}

#[cfg(test)]
mod stage2_routing_tests {
    use super::*;
    #[test]
    fn opposing_turns_can_share_a_gap_without_a_short_staircase() {
        let o = LayoutOptions::default();
        // A rectangular perimeter confines the diagonals to the same
        // corridor, like the two pairs in sample 8ab4ffe5.
        let scene = crate::model::lower(&crate::syntax::parse(
            "a -> b; a -> d; c -> b; c -> d; a -> c; b -> d",
        ));
        let mut l = Layout::default();
        for (id, x, y) in [
            ("a", 0., 0.),
            ("b", 352., 0.),
            ("c", 0., 136.),
            ("d", 352., 136.),
        ] {
            l.nodes.insert(id.into(), Rect::new(x, y, 112., 56.));
        }
        for (i, e) in scene.edges.iter().enumerate() {
            for (src, ep, side) in [(true, &e.source, Side::E), (false, &e.target, Side::W)] {
                let side = if i < 4 {
                    side
                } else if src {
                    Side::S
                } else {
                    Side::N
                };
                let t = if i >= 4 {
                    56.
                } else if i == 3 || (ep.node == "a" || ep.node == "b") && i > 0 {
                    37.
                } else {
                    19.
                };
                let key = port_key(e, src);
                let port = PortPlacement::at(
                    scene.node(&ep.node).unwrap(),
                    l.nodes[&ep.node],
                    side,
                    t,
                    &key,
                    &o,
                );
                l.ports.insert(key, port);
            }
            let a = &l.ports[&port_key(e, true)];
            let b = &l.ports[&port_key(e, false)];
            let mut pts = vec![a.point];
            if i == 1 {
                pts.extend([Point::new(176., 9.), Point::new(176., 127.)]);
            } else if i == 2 {
                pts.extend([
                    Point::new(160., 127.),
                    Point::new(160., 21.),
                    Point::new(192., 21.),
                    Point::new(192., 9.),
                ]);
            }
            pts.push(b.point);
            l.routes.insert(
                e.id.clone(),
                Route {
                    edge: e.id.clone(),
                    points: restore_explicit_stubs(&pts, a, b),
                },
            );
        }
        crate::layout::validate(&scene, &l, &o).unwrap();
        let trial = separate_facing_turns(&scene, &o, &l).unwrap();
        crate::layout::validate(&scene, &trial, &o).unwrap();
        assert_eq!(route_crossings_and_overlaps(&scene, &trial).0, 1);
        assert!(
            trial
                .routes
                .values()
                .all(|r| coalesced(&r.points).len() <= 4)
        );
        assert!(routing_cost(&scene, &o, &trial) < routing_cost(&scene, &o, &l));
    }

    #[test]
    fn opposite_elbows_are_not_clear_just_because_no_arms_overlap() {
        let p = Point::new;
        let a = [p(0., 10.), p(10., 10.), p(10., 0.)];
        let b = [p(20., 10.), p(10., 10.), p(10., 20.)];
        assert!(touching_elbows(&a, &b));
        assert!(touching_elbows(&b, &a));
        // A shared stem and an elbow just beyond the corner are different.
        assert!(!touching_elbows(&a, &[a[0], a[1], b[2]]));
        assert!(!touching_elbows(&a, &b.map(|v| v.offset(0., 0.5))));
    }

    #[test]
    fn crossings_leave_room_for_the_break_and_the_arrowhead() {
        // A pair of crossings beside a gateway, then a retry whose arrow
        // and a second turn at the other end both need room.
        let o = LayoutOptions::default();
        for (source, max_crossings, max_bends) in [
            (
                include_str!("../tests/fixtures/quality/deadbeef-dag.diagram"),
                2,
                24,
            ),
            (
                include_str!("../tests/fixtures/quality/a11ce002-dag.diagram"),
                4,
                28,
            ),
            (
                include_str!("../tests/fixtures/13579bdf-dag.diagram"),
                4,
                24,
            ),
            (
                include_str!("../tests/fixtures/ff61d03c-state.diagram"),
                1,
                12,
            ),
        ] {
            let d = crate::compile(source).unwrap();
            validate(&d.scene, &d.layout, &o).unwrap();
            let (crossings, overlaps, _, _) = route_crossings_and_overlaps(&d.scene, &d.layout);
            assert!(crossings <= max_crossings);
            assert_eq!(overlaps, 0);
            assert_eq!(crate::labels::caption_defects(&d.layout), [0; 3]);
            let mut bends = 0;
            for (id, route) in &d.layout.routes {
                let path = coalesced(&route.points);
                bends += path.len() - 2;
                let (cost, _) = crossing_pressure(&d.layout, id, &path, o.stub);
                assert!(cost < 1e-5, "crowded crossing on {id}: {path:?}");
            }
            assert!(bends <= max_bends, "too many detours: {bends}");
        }
    }

    #[test]
    fn split_step_crossing_detects_crossings_over_subdivided_routes() {
        let o = LayoutOptions::default();
        let mut routed = Layout::default();
        routed.routes.insert(
            "existing".into(),
            Route {
                edge: "existing".into(),
                points: vec![
                    Point::new(-100., 0.),
                    Point::new(-20., 0.),
                    Point::new(0., 0.),
                    Point::new(20., 0.),
                    Point::new(100., 0.),
                ],
            },
        );
        let segs = build_existing_segments(
            &routed,
            o.weights.crossing.max(2000.0),
            &CongestionHistory::default(),
        );
        // Existing route coalesces into a single horizontal span [-100, 100].
        assert_eq!(segs.len(), 1);
        // Step arrives at u=(0, 0) from North (d=1) and exits South (nd=1): must charge >= 2000.0!
        let cross_cost = step_route_cost(
            Point::new(0., 0.),
            Point::new(0., 40.),
            1,
            1,
            Some(Point::new(0., -40.)),
            &StepCostCtx {
                start: Point::new(0., -40.),
                target: Point::new(0., 40.),
                segs: &segs,
                hotspots: &[],
                min_lane_spacing: o.lane_spacing,
                pref_lane_spacing: o.lane_spacing.max(12.0),
            },
        );
        assert!(cross_cost >= 2000.0);
        // Same step turning onto existing segment overlaps: must charge 1e6 once (subdivision invariant).
        let overlap_ctx = StepCostCtx {
            start: Point::new(0., -40.),
            target: Point::new(100., 0.),
            segs: &segs,
            hotspots: &[],
            min_lane_spacing: o.lane_spacing,
            pref_lane_spacing: o.lane_spacing.max(12.0),
        };
        let first_ovlp = step_route_cost(
            Point::new(0., 0.),
            Point::new(20., 0.),
            1,
            0,
            Some(Point::new(0., -40.)),
            &overlap_ctx,
        );
        let cont_ovlp = step_route_cost(
            Point::new(20., 0.),
            Point::new(40., 0.),
            0,
            0,
            Some(Point::new(0., 0.)),
            &overlap_ctx,
        );
        assert!((first_ovlp - 1e6).abs() < 1e-6);
        assert!(cont_ovlp < 1e-6);
    }
    #[test]
    fn compound_container_parent_to_child_and_intra_container_barriers() {
        let d = crate::compile(
            "c {\n  label: \"Container\"\n  a: Child A\n  b: Child B\n  a -> b: internal\n}\nc -> c.a: parent_to_child\n",
        )
        .unwrap();
        let c_rect = d.layout.nodes["c"];
        let internal = coalesced(&d.layout.routes["c.a->c.b"].points);
        for p in &internal[1..internal.len() - 1] {
            assert!(
                p.x >= c_rect.left() - 1e-6
                    && p.x <= c_rect.right() + 1e-6
                    && p.y >= c_rect.top() - 1e-6
                    && p.y <= c_rect.bottom() + 1e-6,
                "intra-container point escaped LCA container: {p:?} vs {c_rect:?}"
            );
        }
        assert!(d.layout.routes.contains_key("c->c.a"));
        crate::layout::validate(&d.scene, &d.layout, &LayoutOptions::default()).unwrap();
    }
    #[test]
    fn incident_crossing_can_swap_two_free_faces_but_not_a_fixed_one() {
        let o = LayoutOptions::default();
        let mut scene = crate::model::lower(&crate::syntax::parse("a -> hub\nb -> hub\n"));
        let mut l = Layout::default();
        for (id, x, y) in [("a", -240., 0.), ("b", 0., -224.), ("hub", 0., 0.)] {
            l.nodes.insert(id.into(), Rect::new(x, y, 112., 48.));
        }
        for (i, e) in scene.edges.iter().enumerate() {
            let (from, to, turns) = if i == 0 {
                (Side::E, Side::N, [(-112., 0.), (-112., -96.), (0., -96.)])
            } else {
                (Side::S, Side::W, [(0., -128.), (-88., -128.), (-88., 0.)])
            };
            for (src, ep, side) in [(true, &e.source, from), (false, &e.target, to)] {
                let key = port_key(e, src);
                let r = l.nodes[&ep.node];
                let t = if matches!(side, Side::E | Side::W) {
                    r.h / 2.
                } else {
                    r.w / 2.
                };
                let p = PortPlacement::at(scene.node(&ep.node).unwrap(), r, side, t, &key, &o);
                l.ports.insert(key, p);
            }
            let (p, q) = (&l.ports[&port_key(e, true)], &l.ports[&port_key(e, false)]);
            let mut points = vec![p.point, p.stub];
            points.extend(turns.map(|(x, y)| Point::new(x, y)));
            points.extend([q.stub, q.point]);
            l.routes.insert(
                e.id.clone(),
                Route {
                    edge: e.id.clone(),
                    points,
                },
            );
        }
        assert_eq!(route_crossings_and_overlaps(&scene, &l).0, 1);
        scene.edges[0].target.constraint = PortConstraint::FixedSide { side: Side::N };
        assert_eq!(swap_edge_ports(&scene, &o, &mut l), 0);
        scene.edges[0].target.constraint = PortConstraint::Free;
        assert_eq!(swap_edge_ports(&scene, &o, &mut l), 1);
        assert_eq!(route_crossings_and_overlaps(&scene, &l).0, 0);
        assert_eq!(l.ports["a->hub:target"].side, Side::W);
        assert_eq!(l.ports["b->hub:target"].side, Side::N);
        for r in l.routes.values() {
            assert_eq!(coalesced(&r.points).len(), 2);
        }
    }

    #[test]
    fn tight_facing_ports_at_16px_gap_connect_directly() {
        let o = LayoutOptions::default();
        let scene = crate::model::lower(&crate::syntax::parse("a.E -> b.W\n"));
        let mut l = Layout::default();
        // Node centers separated so gap = 16px (a.right = -8, b.left = +8).
        l.nodes.insert("a".into(), Rect::new(-64., 0., 112., 48.));
        l.nodes.insert("b".into(), Rect::new(64., 0., 112., 48.));
        let e = &scene.edges[0];
        l.ports.insert(
            port_key(e, true),
            PortPlacement {
                key: port_key(e, true),
                side: Side::E,
                point: Point::new(-8., 0.),
                stub: Point::new(8., 0.),
            },
        );
        l.ports.insert(
            port_key(e, false),
            PortPlacement {
                key: port_key(e, false),
                side: Side::W,
                point: Point::new(8., 0.),
                stub: Point::new(-8., 0.),
            },
        );
        route_all(&scene, &o, None, &mut l).unwrap();
        let pts = &l.routes[&e.id].points;
        assert_eq!(pts.len(), 2);
        assert_eq!(pts[0], Point::new(-8., 0.));
        assert_eq!(pts[1], Point::new(8., 0.));
        crate::layout::validate(&scene, &l, &o).unwrap();
    }
    #[test]
    fn sequential_epsilon_bucketed_nudge_locks_side_zero_stub_channels() {
        let o = LayoutOptions::default();
        let scene = crate::model::lower(&crate::syntax::parse("a.E -> b.W\nc.E -> d.W\n"));
        let mut l = Layout::default();
        l.nodes.insert("a".into(), Rect::new(-200., 0., 112., 48.));
        l.nodes.insert("b".into(), Rect::new(200., 0., 112., 48.));
        l.nodes
            .insert("c".into(), Rect::new(-200., 120., 112., 48.));
        l.nodes.insert("d".into(), Rect::new(200., 120., 112., 48.));
        let e0 = &scene.edges[0];
        let e1 = &scene.edges[1];
        // e0 runs straight collinear out of a.E at y=0 (side == 0).
        // e1 enters the same y=0.25 channel (within 0.5px epsilon bucket) via perpendicular legs.
        l.ports.insert(
            port_key(e0, true),
            PortPlacement {
                key: port_key(e0, true),
                side: Side::E,
                point: Point::new(-144., 0.),
                stub: Point::new(-128., 0.),
            },
        );
        l.ports.insert(
            port_key(e0, false),
            PortPlacement {
                key: port_key(e0, false),
                side: Side::W,
                point: Point::new(144., 0.),
                stub: Point::new(128., 0.),
            },
        );
        l.ports.insert(
            port_key(e1, true),
            PortPlacement {
                key: port_key(e1, true),
                side: Side::E,
                point: Point::new(-144., 120.),
                stub: Point::new(-128., 120.),
            },
        );
        l.ports.insert(
            port_key(e1, false),
            PortPlacement {
                key: port_key(e1, false),
                side: Side::W,
                point: Point::new(144., 120.),
                stub: Point::new(128., 120.),
            },
        );
        l.routes.insert(
            e0.id.clone(),
            Route {
                edge: e0.id.clone(),
                points: vec![
                    Point::new(-144., 0.),
                    Point::new(-128., 0.),
                    Point::new(128., 0.),
                    Point::new(144., 0.),
                ],
            },
        );
        l.routes.insert(
            e1.id.clone(),
            Route {
                edge: e1.id.clone(),
                points: vec![
                    Point::new(-144., 120.),
                    Point::new(-128., 120.),
                    Point::new(-80., 120.),
                    Point::new(-80., 0.25),
                    Point::new(80., 0.25),
                    Point::new(80., 120.),
                    Point::new(128., 120.),
                    Point::new(144., 120.),
                ],
            },
        );
        nudge_channels(&scene, &o, &mut l);
        assert!(l.diagnostics.is_empty(), "{:?}", l.diagnostics);
        assert!((l.routes[&e0.id].points[1].y - 0.).abs() < 1e-6);
        assert!((l.routes[&e1.id].points[3].y - 0.).abs() >= 12. - 1e-6);
        crate::layout::validate(&scene, &l, &o).unwrap();
    }
    #[test]
    fn dejitter_straightens_sub_12px_z_jog_when_clear() {
        let o = LayoutOptions::default();
        let scene = crate::model::lower(&crate::syntax::parse("a.E -> b.W\n"));
        let mut l = Layout::default();
        l.nodes.insert("a".into(), Rect::new(-120., 0., 80., 48.));
        l.nodes.insert("b".into(), Rect::new(120., 40., 80., 48.));
        let e = &scene.edges[0];
        l.ports.insert(
            port_key(e, true),
            PortPlacement {
                key: port_key(e, true),
                side: Side::E,
                point: Point::new(-80., 0.),
                stub: Point::new(-64., 0.),
            },
        );
        l.ports.insert(
            port_key(e, false),
            PortPlacement {
                key: port_key(e, false),
                side: Side::W,
                point: Point::new(80., 40.),
                stub: Point::new(64., 40.),
            },
        );
        // Interior 6px Z-jog from (-40, 0) to (-40, 6) before running to (20, 6) -> (20, 40).
        l.routes.insert(
            e.id.clone(),
            Route {
                edge: e.id.clone(),
                points: vec![
                    Point::new(-80., 0.),
                    Point::new(-64., 0.),
                    Point::new(-40., 0.),
                    Point::new(-40., 6.),
                    Point::new(20., 6.),
                    Point::new(20., 40.),
                    Point::new(64., 40.),
                    Point::new(80., 40.),
                ],
            },
        );
        dejitter(&scene, &o, &mut l);
        let c = coalesced(&l.routes[&e.id].points);
        assert!(
            c.windows(2)
                .enumerate()
                .all(|(k, p)| k == 0 || k + 2 == c.len() || p[0].distance(p[1]) >= o.grid - 1e-6),
            "Z-jog should be removed: {c:?}"
        );
        crate::layout::validate(&scene, &l, &o).unwrap();
    }

    #[test]
    fn dejitter_collapses_narrow_uturn_dogleg() {
        let o = LayoutOptions::default();
        let scene = crate::model::lower(&crate::syntax::parse("a.E -> b.W\n"));
        let mut l = Layout::default();
        l.nodes.insert("a".into(), Rect::new(-120., 0., 80., 48.));
        l.nodes.insert("b".into(), Rect::new(120., 40., 80., 48.));
        let e = &scene.edges[0];
        l.ports.insert(
            port_key(e, true),
            PortPlacement {
                key: port_key(e, true),
                side: Side::E,
                point: Point::new(-80., 0.),
                stub: Point::new(-64., 0.),
            },
        );
        l.ports.insert(
            port_key(e, false),
            PortPlacement {
                key: port_key(e, false),
                side: Side::W,
                point: Point::new(80., 40.),
                stub: Point::new(64., 40.),
            },
        );
        // Narrow 8px U-turn: East to (40, 0), North by 8px to (40, 8), West to (20, 8),
        // South/East to (20, 40) -> (64, 40) -> (80, 40).
        l.routes.insert(
            e.id.clone(),
            Route {
                edge: e.id.clone(),
                points: vec![
                    Point::new(-80., 0.),
                    Point::new(-64., 0.),
                    Point::new(-20., 0.),
                    Point::new(40., 0.),
                    Point::new(40., 8.),
                    Point::new(20., 8.),
                    Point::new(20., 40.),
                    Point::new(64., 40.),
                    Point::new(80., 40.),
                ],
            },
        );
        dejitter(&scene, &o, &mut l);
        let c = coalesced(&l.routes[&e.id].points);
        assert!(
            c.windows(2)
                .enumerate()
                .all(|(k, p)| k == 0 || k + 2 == c.len() || p[0].distance(p[1]) >= o.grid - 1e-6),
            "U-turn jog should be removed: {c:?}"
        );
        assert!(
            c.len() <= 6,
            "Narrow U-turn should collapse redundant bends: {c:?}"
        );
        crate::layout::validate(&scene, &l, &o).unwrap();
    }

    #[test]
    fn search_with_history_uses_12px_stub_offset_and_nudge_guard_blocks_sub_12px_jogs() {
        let o = LayoutOptions::default();
        let scene = crate::model::lower(&crate::syntax::parse("a.E -> b.W\nc.S -> d.W\nblk\n"));
        let mut l = Layout::default();
        l.nodes.insert("a".into(), Rect::new(-200., 0., 80., 48.));
        l.nodes.insert("b".into(), Rect::new(200., 60., 80., 48.));
        l.nodes.insert("c".into(), Rect::new(-100., -40., 80., 48.));
        l.nodes.insert("d".into(), Rect::new(200., -40., 80., 48.));
        l.nodes
            .insert("blk".into(), Rect::new(-20., 48., 160., 48.));
        let e_ab = &scene.edges[0];
        let e_cd = &scene.edges[1];
        l.ports.insert(
            port_key(e_ab, true),
            PortPlacement {
                key: port_key(e_ab, true),
                side: Side::E,
                point: Point::new(-160., 0.),
                stub: Point::new(-144., 0.),
            },
        );
        l.ports.insert(
            port_key(e_ab, false),
            PortPlacement {
                key: port_key(e_ab, false),
                side: Side::W,
                point: Point::new(160., 60.),
                stub: Point::new(144., 60.),
            },
        );
        l.ports.insert(
            port_key(e_cd, true),
            PortPlacement {
                key: port_key(e_cd, true),
                side: Side::S,
                point: Point::new(-100., -16.),
                stub: Point::new(-100., 0.),
            },
        );
        l.ports.insert(
            port_key(e_cd, false),
            PortPlacement {
                key: port_key(e_cd, false),
                side: Side::W,
                point: Point::new(160., -40.),
                stub: Point::new(144., -40.),
            },
        );
        // Existing route c->d stays at y <= 0 and holds stub (-100, 0), forcing a->b onto
        // an offset track around (-100, 0) while blk blocks y >= 16.
        l.routes.insert(
            e_cd.id.clone(),
            Route {
                edge: e_cd.id.clone(),
                points: vec![
                    Point::new(-100., -16.),
                    Point::new(-100., 0.),
                    Point::new(-40., 0.),
                    Point::new(-40., -40.),
                    Point::new(144., -40.),
                    Point::new(160., -40.),
                ],
            },
        );
        let obs = obstacles(&scene, &l, e_ab, o.margin);
        let inner = search_with_history(
            Point::new(-144., 0.),
            Point::new(144., 60.),
            dir(Side::E),
            opposite(dir(Side::W)),
            &obs,
            &l,
            &o,
            &CongestionHistory::default(),
            None,
        )
        .unwrap();
        let mut pts = vec![Point::new(-160., 0.)];
        pts.extend(inner);
        pts.push(Point::new(160., 60.));
        dedup_points(&mut pts);
        l.routes.insert(
            e_ab.id.clone(),
            Route {
                edge: e_ab.id.clone(),
                points: pts,
            },
        );
        nudge_channels(&scene, &o, &mut l);
        dejitter(&scene, &o, &mut l);
        assert_eq!(
            crate::labels::interior_micro_jog_count(&l.routes[&e_ab.id].points, 12.0 - 1e-6),
            0,
            "expected 0 <12px interior micro-jogs after 12px stub gap + nudge + dejitter: {:?}",
            l.routes[&e_ab.id].points
        );
        assert_eq!(route_crossings_and_overlaps(&scene, &l).0, 0);
        assert_eq!(route_crossings_and_overlaps(&scene, &l).1, 0);
        crate::layout::validate(&scene, &l, &o).unwrap();

        // Now verify nudge_channels rejects a spacing nudge that would shrink a 13.75px leg < 12px
        // when before_ovlp == 0 (0.25px epsilon-bucketed non-overlapping lanes).
        let scene2 = crate::model::lower(&crate::syntax::parse("a.E -> b.W\nc.E -> d.W\n"));
        let mut l2 = Layout::default();
        l2.nodes.insert("a".into(), Rect::new(-200., 0., 112., 48.));
        l2.nodes.insert("b".into(), Rect::new(200., 0., 112., 48.));
        l2.nodes
            .insert("c".into(), Rect::new(-200., 120., 112., 48.));
        l2.nodes
            .insert("d".into(), Rect::new(200., 120., 112., 48.));
        let e0 = &scene2.edges[0];
        let e1 = &scene2.edges[1];
        for (edge, y) in [(e0, 0.), (e1, 120.)] {
            l2.ports.insert(
                port_key(edge, true),
                PortPlacement {
                    key: port_key(edge, true),
                    side: Side::E,
                    point: Point::new(-144., y),
                    stub: Point::new(-128., y),
                },
            );
            l2.ports.insert(
                port_key(edge, false),
                PortPlacement {
                    key: port_key(edge, false),
                    side: Side::W,
                    point: Point::new(144., y),
                    stub: Point::new(128., y),
                },
            );
        }
        l2.routes.insert(
            e0.id.clone(),
            Route {
                edge: e0.id.clone(),
                points: vec![
                    Point::new(-144., 0.),
                    Point::new(-128., 0.),
                    Point::new(128., 0.),
                    Point::new(144., 0.),
                ],
            },
        );
        l2.routes.insert(
            e1.id.clone(),
            Route {
                edge: e1.id.clone(),
                points: vec![
                    Point::new(-144., 120.),
                    Point::new(-128., 120.),
                    Point::new(-100., 120.),
                    Point::new(-100., 14.),
                    Point::new(-80., 14.),
                    Point::new(-80., 0.25),
                    Point::new(80., 0.25),
                    Point::new(80., 14.),
                    Point::new(100., 14.),
                    Point::new(100., 120.),
                    Point::new(128., 120.),
                    Point::new(144., 120.),
                ],
            },
        );
        assert_eq!(
            crate::labels::interior_micro_jog_count(&l2.routes[&e1.id].points, 12.0 - 1e-6),
            0
        );
        nudge_channels_axis(&scene2, &o, &mut l2, true);
        assert!(
            (l2.routes[&e1.id].points[5].y - 0.25).abs() < 1e-6,
            "nudge_channels_axis must reject nudge that creates a <12px micro-jog: {:?}",
            l2.routes[&e1.id].points
        );
        assert_eq!(
            crate::labels::interior_micro_jog_count(&l2.routes[&e1.id].points, 12.0 - 1e-6),
            0
        );
        l2.diagnostics.clear();
        nudge_channels(&scene2, &o, &mut l2);
        assert_eq!(
            crate::labels::interior_micro_jog_count(&l2.routes[&e1.id].points, 12.0 - 1e-6),
            0,
            "nudge_channels + dejitter must preserve 0 <12px micro-jogs: {:?}",
            l2.routes[&e1.id].points
        );
        assert_eq!(route_crossings_and_overlaps(&scene2, &l2).1, 0);
        crate::layout::validate(&scene2, &l2, &o).unwrap();
    }

    #[test]
    fn dejitter_collapses_redundant_four_bend_and_multi_step_staircases() {
        let o = LayoutOptions::default();
        // 4-bend (>= 16px per step) staircase where one collapse option crosses a peer edge
        // and the other collapses cleanly to 2 bends with 0 crossings and equal wire length.
        let scene = crate::model::lower(&crate::syntax::parse("a.E -> b.W\nc.S -> d.W\n"));
        let mut l = Layout::default();
        l.nodes.insert("a".into(), Rect::new(-160., 0., 80., 48.));
        l.nodes.insert("b".into(), Rect::new(160., 80., 80., 48.));
        l.nodes.insert("c".into(), Rect::new(0., -100., 40., 40.));
        l.nodes.insert("d".into(), Rect::new(120., 16., 40., 40.));
        let e_ab = &scene.edges[0];
        let e_cd = &scene.edges[1];
        l.ports.insert(
            port_key(e_ab, true),
            PortPlacement {
                key: port_key(e_ab, true),
                side: Side::E,
                point: Point::new(-120., 0.),
                stub: Point::new(-104., 0.),
            },
        );
        l.ports.insert(
            port_key(e_ab, false),
            PortPlacement {
                key: port_key(e_ab, false),
                side: Side::W,
                point: Point::new(120., 80.),
                stub: Point::new(104., 80.),
            },
        );
        l.ports.insert(
            port_key(e_cd, true),
            PortPlacement {
                key: port_key(e_cd, true),
                side: Side::S,
                point: Point::new(0., -80.),
                stub: Point::new(0., -64.),
            },
        );
        l.ports.insert(
            port_key(e_cd, false),
            PortPlacement {
                key: port_key(e_cd, false),
                side: Side::W,
                point: Point::new(100., 16.),
                stub: Point::new(84., 16.),
            },
        );
        l.routes.insert(
            e_cd.id.clone(),
            Route {
                edge: e_cd.id.clone(),
                points: vec![
                    Point::new(0., -80.),
                    Point::new(0., -64.),
                    Point::new(0., 16.),
                    Point::new(84., 16.),
                    Point::new(100., 16.),
                ],
            },
        );
        l.routes.insert(
            e_ab.id.clone(),
            Route {
                edge: e_ab.id.clone(),
                points: vec![
                    Point::new(-120., 0.),
                    Point::new(-104., 0.),
                    Point::new(-40., 0.),
                    Point::new(-40., 32.),
                    Point::new(40., 32.),
                    Point::new(40., 80.),
                    Point::new(104., 80.),
                    Point::new(120., 80.),
                ],
            },
        );
        let before_len = polyline_length(&l.routes[&e_ab.id].points);
        let (base_cross, base_ovlp) =
            route_conflict_counts(&scene, &l, &e_ab.id, &l.routes[&e_ab.id].points);
        assert_eq!(base_cross, 0);
        assert_eq!(base_ovlp, 0);

        dejitter(&scene, &o, &mut l);
        let c = coalesced(&l.routes[&e_ab.id].points);
        assert_eq!(
            c.len(),
            4,
            "4-bend staircase should collapse to 2-bend path: {c:?}"
        );
        assert!(polyline_length(&l.routes[&e_ab.id].points) <= before_len + 1e-6);
        let (cross, ovlp) = route_conflict_counts(&scene, &l, &e_ab.id, &l.routes[&e_ab.id].points);
        assert!(cross <= base_cross);
        assert_eq!(ovlp, 0);
        crate::layout::validate(&scene, &l, &o).unwrap();

        // 6-bend (len == 8) multi-step staircase collapses greedily all the way to 2 bends.
        let scene_multi = crate::model::lower(&crate::syntax::parse("a.E -> b.W\n"));
        let mut l_multi = Layout::default();
        l_multi
            .nodes
            .insert("a".into(), Rect::new(-160., 0., 80., 48.));
        l_multi
            .nodes
            .insert("b".into(), Rect::new(160., 96., 80., 48.));
        let e = &scene_multi.edges[0];
        l_multi.ports.insert(
            port_key(e, true),
            PortPlacement {
                key: port_key(e, true),
                side: Side::E,
                point: Point::new(-120., 0.),
                stub: Point::new(-104., 0.),
            },
        );
        l_multi.ports.insert(
            port_key(e, false),
            PortPlacement {
                key: port_key(e, false),
                side: Side::W,
                point: Point::new(120., 96.),
                stub: Point::new(104., 96.),
            },
        );
        l_multi.routes.insert(
            e.id.clone(),
            Route {
                edge: e.id.clone(),
                points: vec![
                    Point::new(-120., 0.),
                    Point::new(-104., 0.),
                    Point::new(-60., 0.),
                    Point::new(-60., 32.),
                    Point::new(0., 32.),
                    Point::new(0., 64.),
                    Point::new(60., 64.),
                    Point::new(60., 96.),
                    Point::new(104., 96.),
                    Point::new(120., 96.),
                ],
            },
        );
        let multi_before_len = polyline_length(&l_multi.routes[&e.id].points);
        dejitter(&scene_multi, &o, &mut l_multi);
        let c_multi = coalesced(&l_multi.routes[&e.id].points);
        assert_eq!(
            c_multi.len(),
            4,
            "multi-step staircase should collapse greedily to 2 bends: {c_multi:?}"
        );
        assert!(polyline_length(&l_multi.routes[&e.id].points) <= multi_before_len + 1e-6);
        crate::layout::validate(&scene_multi, &l_multi, &o).unwrap();
    }

    #[test]
    fn dense_24_node_30_edge_dag_routes_under_budget() {
        let mut d = String::new();
        // 4 ranks of 6 nodes each
        for r in 0..4 {
            for c in 0..6 {
                let id = format!("n_{r}_{c}");
                d.push_str(&format!("{id}: \"Node {r}-{c}\" [shape: rect]\n"));
            }
        }
        // 30 forward edges across ranks
        let mut edge_count = 0;
        'outer: for r in 0..3 {
            for c in 0..6 {
                let u = format!("n_{r}_{c}");
                let v = format!("n_{}_{c}", r + 1);
                d.push_str(&format!("{u} -> {v}\n"));
                edge_count += 1;
                if edge_count == 30 {
                    break 'outer;
                }
                if c + 1 < 6 {
                    let v2 = format!("n_{}_{}", r + 1, c + 1);
                    d.push_str(&format!("{u} -> {v2}\n"));
                    edge_count += 1;
                    if edge_count == 30 {
                        break 'outer;
                    }
                }
            }
        }
        assert_eq!(edge_count, 30);
        let scene = crate::model::lower(&crate::syntax::parse(&d));
        let o = LayoutOptions::default();
        let mut l = Layout::default();
        for (i, node) in scene.nodes.iter().enumerate() {
            let r = (i / 6) as f64;
            let c = (i % 6) as f64;
            l.nodes
                .insert(node.id.clone(), Rect::new(c * 160., r * 120., 100., 50.));
        }
        let mut edges_by_node: OrderedMap<(String, bool), Vec<String>> = OrderedMap::new();
        for e in &scene.edges {
            edges_by_node
                .entry((e.source.node.clone(), true))
                .or_default()
                .push(e.id.clone());
            edges_by_node
                .entry((e.target.node.clone(), false))
                .or_default()
                .push(e.id.clone());
        }
        for e in &scene.edges {
            let src_rect = &l.nodes[&e.source.node];
            let tgt_rect = &l.nodes[&e.target.node];
            let src_group = &edges_by_node[&(e.source.node.clone(), true)];
            let tgt_group = &edges_by_node[&(e.target.node.clone(), false)];
            let src_idx = src_group.iter().position(|id| id == &e.id).unwrap();
            let tgt_idx = tgt_group.iter().position(|id| id == &e.id).unwrap();
            let src_x = src_rect.left()
                + (src_idx as f64 + 1.) / (src_group.len() as f64 + 1.) * src_rect.w;
            let tgt_x = tgt_rect.left()
                + (tgt_idx as f64 + 1.) / (tgt_group.len() as f64 + 1.) * tgt_rect.w;
            l.ports.insert(
                port_key(e, true),
                PortPlacement {
                    key: port_key(e, true),
                    side: Side::S,
                    point: Point::new(src_x, src_rect.bottom()),
                    stub: Point::new(src_x, src_rect.bottom() + o.stub),
                },
            );
            l.ports.insert(
                port_key(e, false),
                PortPlacement {
                    key: port_key(e, false),
                    side: Side::N,
                    point: Point::new(tgt_x, tgt_rect.top()),
                    stub: Point::new(tgt_x, tgt_rect.top() - o.stub),
                },
            );
        }
        let start = std::time::Instant::now();
        route_all(&scene, &o, None, &mut l).unwrap();
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "Dense 24-node / 30-edge DAG routing took {:?}, expected < 500ms",
            elapsed
        );
        assert_eq!(l.routes.len(), 30);
    }
}

/// Follow outward-moving ports by moving the whole perpendicular run.
/// Shifting only one vertex would create a diagonal or a tiny reversal.
pub(crate) fn extend_terminals(points: &mut [Point], a: &PortPlacement, b: &PortPlacement) {
    if points.len() < 4 {
        return;
    }
    let last = points.len() - 1;
    for (port, turn, next) in [(a, 1, 2), (b, last - 1, last - 2)] {
        let (nx, ny) = port.side.normal();
        if nx != 0. && (points[turn].x - port.stub.x) * nx < 0. {
            points[turn].x = port.stub.x;
            points[next].x = port.stub.x;
        } else if ny != 0. && (points[turn].y - port.stub.y) * ny < 0. {
            points[turn].y = port.stub.y;
            points[next].y = port.stub.y;
        }
    }
}

/// Preserve a detour's corridor while moving only its terminal legs. Revalidate
/// the entire path, and bound its excess length so detours cannot grow forever.
pub(crate) fn retain_detour(
    scene: &SceneGraph,
    l: &Layout,
    edge: &Edge,
    prior: &Layout,
    margin: f64,
) -> Option<Route> {
    let old = prior.routes.get(&edge.id)?;
    let fresh = l.routes.get(&edge.id)?;
    let mut points = coalesced(&old.points);
    if points.len() <= 4 && coalesced(&fresh.points).len() <= 4 {
        return None;
    }
    if points.len() < 4 {
        return None;
    }
    let a = l.ports.get(&port_key(edge, true))?;
    let b = l.ports.get(&port_key(edge, false))?;
    if prior.ports.get(&a.key)?.side != a.side || prior.ports.get(&b.key)?.side != b.side {
        return None;
    }
    let last = points.len() - 1;
    if (points[0].y - points[1].y).abs() < 1e-6 {
        points[1].y = a.point.y;
    } else {
        points[1].x = a.point.x;
    }
    if (points[last].y - points[last - 1].y).abs() < 1e-6 {
        points[last - 1].y = b.point.y;
    } else {
        points[last - 1].x = b.point.x;
    }
    extend_terminals(&mut points, a, b);
    // Tight corridors next to moving bodies must follow their clearance
    // boundary, rather than become invalid on alternating subpixel frames.
    for node in &scene.nodes {
        let (Some(old), Some(new)) = (prior.nodes.get(&node.id), l.nodes.get(&node.id)) else {
            continue;
        };
        if old == new || old.center().distance(new.center()) > 16. {
            continue;
        }
        let old = old.inflate(margin);
        let new = new.inflate(margin);
        for i in 1..last - 1 {
            let (p, q) = (points[i], points[i + 1]);
            if (p.y - q.y).abs() < 1e-6 && p.x.max(q.x) > new.left() && p.x.min(q.x) < new.right() {
                let y = if p.y <= old.top() + 1e-6 && p.y > new.top() {
                    Some(new.top())
                } else if p.y >= old.bottom() - 1e-6 && p.y < new.bottom() {
                    Some(new.bottom())
                } else {
                    None
                };
                if let Some(y) = y {
                    points[i].y = y;
                    points[i + 1].y = y;
                }
            } else if (p.x - q.x).abs() < 1e-6
                && p.y.max(q.y) > new.top()
                && p.y.min(q.y) < new.bottom()
            {
                let x = if p.x <= old.left() + 1e-6 && p.x > new.left() {
                    Some(new.left())
                } else if p.x >= old.right() - 1e-6 && p.x < new.right() {
                    Some(new.right())
                } else {
                    None
                };
                if let Some(x) = x {
                    points[i].x = x;
                    points[i + 1].x = x;
                }
            }
        }
    }
    points[0] = a.point;
    points[last] = b.point;
    points.insert(1, a.stub);
    points.insert(points.len() - 1, b.stub);
    dedup_points(&mut points);
    let route = Route {
        edge: edge.id.clone(),
        points,
    };
    let length = |r: &Route| {
        r.points
            .windows(2)
            .map(|p| p[0].distance(p[1]))
            .sum::<f64>()
    };
    let (ret_cross, ret_ovlp) = route_conflict_counts(scene, l, &edge.id, &route.points);
    let (fresh_cross, fresh_ovlp) = route_conflict_counts(scene, l, &edge.id, &fresh.points);
    let (ret_prox_cnt, ret_prox_sev) = route_proximity_penalty(l, &edge.id, &route.points, margin);
    let (fresh_prox_cnt, fresh_prox_sev) =
        route_proximity_penalty(l, &edge.id, &fresh.points, margin);
    let (prior_prox_cnt, prior_prox_sev) =
        route_proximity_penalty(prior, &edge.id, &old.points, margin);
    let max_prox_cnt = fresh_prox_cnt.max(prior_prox_cnt);
    let max_prox_sev = fresh_prox_sev.max(prior_prox_sev);
    (length(&route) <= length(fresh) * 1.25 + 32.
        && route_is_valid(scene, l, edge, &route, margin)
        && ret_ovlp <= fresh_ovlp
        && ret_cross <= fresh_cross
        && (ret_prox_cnt < max_prox_cnt
            || (ret_prox_cnt == max_prox_cnt && ret_prox_sev <= max_prox_sev + 1e-3)))
        .then_some(route)
}

#[cfg(test)]
mod detour_tests {
    use super::*;

    #[test]
    fn a_missing_spoke_keeps_the_turns_nested_on_both_sides_of_a_hub() {
        for (n, closed, spokes) in [
            (12, false, vec![0, 1, 2, 5, 8, 10, 11]),
            (18, true, (0..18).filter(|&i| i != 2 && i != 11).collect()),
        ] {
            let mut src = String::from("hub: Worker [shape: queue]\n");
            for i in 0..n {
                if closed || i + 1 < n {
                    src.push_str(&format!("p{i} -> p{}: next\n", (i + 1) % n));
                }
            }
            for i in spokes {
                src.push_str(&format!("p{i} -> hub: validate access\n"));
            }
            let diagram = crate::compile(&src).unwrap();
            let (scene, mut l) = (&diagram.scene, diagram.layout);
            assert_eq!(l.labels.len(), scene.edges.len());
            assert_eq!(crate::labels::caption_defects(&l), [0; 3]);
            assert!(l.routes.values().all(|r| coalesced(&r.points).len() <= 4));
            // Reconstruct directly from port positions. A fallback to one
            // route at a time can hide incorrect ordering of the turns.
            l.routes.clear();
            assert!(coordinate_fan(scene, &LayoutOptions::default(), &mut l));
            let (cross, overlap, _, _) = route_crossings_and_overlaps(scene, &l);
            assert_eq!((cross, overlap), (0, 0));
        }
    }

    #[test]
    fn direct_elbows_obey_orientation_stubs_and_obstacles() {
        for (connection, obstacle, direct) in [
            ("a.E -> b.N", "", true),
            ("a.S -> b.W", "", true),
            ("a.E -> b.W", "", true),
            ("a.S -> b.N", "", true),
            ("a.E -> b.W", "wall @pin(grid: 14,8)", false),
            ("a.W -> b.N", "", false),
            ("a.E -> b.S", "", false),
            ("a.E -> b.N", "wall @pin(grid: 14,0)", false),
        ] {
            let d = crate::compile(&format!(
                "a @pin(grid: 0,0)\nb @pin(grid: 28,16)\n{connection}\n{obstacle}\n"
            ))
            .unwrap();
            let mut l = d.layout.clone();
            l.routes.clear();
            assert_eq!(
                direct_routes(&d.scene, &LayoutOptions::default(), &mut l),
                direct,
                "{connection} {obstacle}"
            );
            if direct {
                let e = &d.scene.edges[0];
                let route = &l.routes[&e.id];
                let runs = coalesced(&route.points);
                let facing = matches!(connection, "a.E -> b.W" | "a.S -> b.N");
                assert_eq!(runs.len(), if facing { 4 } else { 3 });
                assert_eq!(
                    polyline_length(&runs),
                    runs[0].manhattan_distance(*runs.last().unwrap())
                );
                for from in [true, false] {
                    assert!(route.points.contains(&l.ports[&port_key(e, from)].stub));
                }
            }
        }
    }

    fn path(l: &Layout, e: &Edge, y: f64) -> Route {
        let a = &l.ports[&port_key(e, true)];
        let b = &l.ports[&port_key(e, false)];
        Route {
            edge: e.id.clone(),
            points: vec![
                a.point,
                a.stub,
                Point::new(a.stub.x, y),
                Point::new(b.stub.x, y),
                b.stub,
                b.point,
            ],
        }
    }
    #[test]
    fn equal_cost_obstacle_detours_do_not_oscillate_but_obstructions_and_excess_do_release() {
        let d = crate::compile(
            "a @pin(grid: 0,0)\nb @pin(grid: 20,0)\nblock @pin(grid: 10,0)\na.E -> b.W\n",
        )
        .unwrap();
        let e = &d.scene.edges[0];
        let mut prior = d.layout.clone();
        prior.routes.insert(e.id.clone(), path(&prior, e, -64.));
        assert!(route_is_valid(
            &d.scene,
            &prior,
            e,
            &prior.routes[&e.id],
            8.
        ));
        for i in 0..100 {
            let mut next = d.layout.clone();
            let delta = if i % 2 == 0 { 0.1 } else { -0.1 };
            next.nodes.get_mut("a").unwrap().y += delta;
            next.nodes.get_mut("a").unwrap().x += delta;
            next.nodes.get_mut("b").unwrap().x -= delta;
            let port = next.ports.get_mut(&port_key(e, true)).unwrap();
            port.point.y += delta;
            port.stub.y += delta;
            port.point.x += delta;
            port.stub.x += delta;
            let port = next.ports.get_mut(&port_key(e, false)).unwrap();
            port.point.x -= delta;
            port.stub.x -= delta;
            next.routes.insert(
                e.id.clone(),
                path(&next, e, if i % 2 == 0 { 64. } else { -64. }),
            );
            let kept = retain_detour(&d.scene, &next, e, &prior, 8.).unwrap();
            assert!(kept.points.iter().any(|p| p.y == -64.));
            assert!(!kept.points.iter().any(|p| p.y == 64.));
            assert!(
                coalesced(&kept.points).len() <= 6,
                "retention must not accumulate bends"
            );
            next.routes.insert(e.id.clone(), kept);
            prior = next;
        }
        let mut blocked = d.layout.clone();
        blocked.nodes.get_mut("block").unwrap().y = -64.;
        blocked.routes.insert(e.id.clone(), path(&blocked, e, 64.));
        assert!(retain_detour(&d.scene, &blocked, e, &prior, 8.).is_none());
        prior.routes.insert(e.id.clone(), path(&prior, e, -1000.));
        assert!(retain_detour(&d.scene, &d.layout, e, &prior, 8.).is_none());
    }

    #[test]
    fn sparse_mesh_5eed1203_avoids_perimeter_wraps_and_overlaps() {
        let src = include_str!("../tests/fixtures/quality/5eed1203-sparse-mesh.diagram");
        let d = crate::compile(src).unwrap();
        let (_, ovlp, _, _) = route_crossings_and_overlaps(&d.scene, &d.layout);
        assert_eq!(ovlp, 0, "expected 0 collinear overlaps");
        let max_detour = d
            .layout
            .routes
            .values()
            .filter_map(|r| {
                let c = coalesced(&r.points);
                if c.len() < 2 {
                    return None;
                }
                let direct = c[0].manhattan_distance(c[c.len() - 1]);
                (direct > 1e-6).then(|| polyline_length(&c) / direct)
            })
            .fold(0.0f64, f64::max);
        assert!(
            max_detour < 3.5,
            "expected max coalesced route-to-port-Manhattan detour < 3.5, got {max_detour:.2}"
        );
        let mesh_jogs: Vec<_> = crate::lint::lint(&d)
            .into_iter()
            .filter(|f| f.code == "micro-jog")
            .collect();
        assert!(
            mesh_jogs.len() <= 3,
            "expected minimal micro-jog findings on 5eed1203-sparse-mesh, got {mesh_jogs:?}"
        );
        crate::layout::validate(&d.scene, &d.layout, &LayoutOptions::default()).unwrap();
    }

    #[test]
    fn dag_5eed1203_eliminates_staircase_micro_jog_and_overlaps() {
        let src = include_str!("../tests/fixtures/quality/5eed1203-dag.diagram");
        let d = crate::compile(src).unwrap();
        let (_, ovlp, _, _) = route_crossings_and_overlaps(&d.scene, &d.layout);
        assert_eq!(ovlp, 0, "expected 0 collinear overlaps");
        assert_eq!(
            crate::labels::interior_micro_jog_count(&d.layout.routes["n4->n6"].points, 12.0 - 1e-6),
            0,
            "expected n4->n6 staircase micro-jog eliminated: {:?}",
            d.layout.routes["n4->n6"].points
        );
        let dag_jogs: Vec<_> = crate::lint::lint(&d)
            .into_iter()
            .filter(|f| f.code == "micro-jog")
            .collect();
        assert!(
            dag_jogs.len() <= 1,
            "expected at most 1 irreducible micro-jog finding on 5eed1203-dag, got {dag_jogs:?}"
        );
        crate::layout::validate(&d.scene, &d.layout, &LayoutOptions::default()).unwrap();
    }

    #[test]
    fn obstacles_include_foreign_sql_table_title_and_shifted_container_header() {
        let margin = 8.;
        // Foreign sql_table title above body must be inflated by `margin`.
        let scene = crate::routing::lower(&crate::syntax::parse(
            "tbl [shape: sql_table, label: \"Users Table\"]\na -> b\n",
        ));
        let mut l = Layout::default();
        l.nodes
            .insert("tbl".into(), Rect::new(200., 200., 140., 80.));
        l.nodes.insert("a".into(), Rect::new(40., 130., 40., 30.));
        l.nodes.insert("b".into(), Rect::new(360., 130., 40., 30.));
        let e = scene.edge("a->b").unwrap();
        let obs = obstacles(&scene, &l, e, margin);
        let title_rect =
            crate::layout::sql_table_title_rect(scene.node("tbl").unwrap(), l.nodes["tbl"])
                .expect("expected sql_table_title_rect");
        let expected_inflated = title_rect.inflate(margin);
        assert!(
            obs.iter().any(|r| {
                (r.x - expected_inflated.x).abs() < 1e-6
                    && (r.y - expected_inflated.y).abs() < 1e-6
                    && (r.w - expected_inflated.w).abs() < 1e-6
                    && (r.h - expected_inflated.h).abs() < 1e-6
            }),
            "expected inflated foreign sql_table title in obstacles: {expected_inflated:?} vs {obs:?}"
        );

        // Container with North port shifts header via container_header_rect_with_ports.
        let cscene = crate::routing::lower(&crate::syntax::parse(
            "grp: \"Header\" {\n  inner\n}\next -> grp.N\n",
        ));
        let mut cl = Layout::default();
        let gr = Rect::new(200., 200., 320., 180.);
        cl.nodes.insert("grp".into(), gr);
        cl.nodes
            .insert("grp.inner".into(), Rect::new(200., 230., 80., 40.));
        cl.nodes.insert("ext".into(), Rect::new(90., 40., 60., 30.));
        let grp_node = cscene.node("grp").unwrap();
        let base_hdr = crate::layout::container_header_rect(grp_node, gr).unwrap();
        cl.ports.insert(
            "ext->grp:source".into(),
            PortPlacement {
                point: Point::new(base_hdr.x, 55.),
                stub: Point::new(base_hdr.x, 71.),
                side: Side::S,
                key: "ext->grp:source".into(),
            },
        );
        cl.ports.insert(
            "ext->grp:target".into(),
            PortPlacement {
                point: Point::new(base_hdr.x, gr.top()),
                stub: Point::new(base_hdr.x, gr.top() - 16.),
                side: Side::N,
                key: "ext->grp:target".into(),
            },
        );
        let ce = cscene.edge("ext->grp").unwrap();
        let cobs = obstacles(&cscene, &cl, ce, margin);
        let shifted_hdr =
            crate::layout::container_header_rect_with_ports(grp_node, gr, &cl.ports).unwrap();
        assert!(shifted_hdr.left() >= base_hdr.x + 12. - 1e-6);
        assert!(
            cobs.iter().any(|r| {
                r.left() >= shifted_hdr.left() - margin / 2. - 1e-6
                    && r.right() <= shifted_hdr.right() + margin / 2. + 1e-6
                    && (r.y - shifted_hdr.y).abs() < 1e-6
            }),
            "expected shifted container header in obstacles: shifted={shifted_hdr:?}, obs={cobs:?}"
        );
    }

    #[test]
    fn step_route_cost_parallel_proximity_is_subdivision_invariant_and_midpoint_clear() {
        let o = LayoutOptions::default();
        let mut routed = Layout::default();
        routed.routes.insert(
            "existing".into(),
            Route {
                edge: "existing".into(),
                points: vec![Point::new(0., 0.), Point::new(100., 0.)],
            },
        );
        let segs =
            build_existing_segments(&routed, o.weights.crossing, &CongestionHistory::default());
        let hotspots = Vec::new();
        let start = Point::new(-20., 4.);
        let target = Point::new(120., 4.);
        let ctx = StepCostCtx {
            start,
            target,
            segs: &segs,
            hotspots: &hotspots,
            min_lane_spacing: o.lane_spacing,
            pref_lane_spacing: o.lane_spacing.max(12.),
        };
        let whole = step_route_cost(Point::new(0., 4.), Point::new(100., 4.), 0, 0, None, &ctx);
        let part1 = step_route_cost(Point::new(0., 4.), Point::new(40., 4.), 0, 0, None, &ctx);
        let part2 = step_route_cost(
            Point::new(40., 4.),
            Point::new(100., 4.),
            0,
            0,
            Some(Point::new(0., 4.)),
            &ctx,
        );
        assert!(
            whole > 500.,
            "expected substantial proximity penalty at 4px gap, got {whole}"
        );
        assert!(
            (whole - (part1 + part2)).abs() < 1e-6,
            "subdivided parallel proximity penalty drifted: whole={whole} vs sum={}",
            part1 + part2
        );

        // Two existing routes 16px apart create a 16px corridor where midpoint y = 8.0 is >= 8px clear of both.
        let mut corridor = Layout::default();
        corridor.routes.insert(
            "top".into(),
            Route {
                edge: "top".into(),
                points: vec![Point::new(20., 0.), Point::new(100., 0.)],
            },
        );
        corridor.routes.insert(
            "bot".into(),
            Route {
                edge: "bot".into(),
                points: vec![Point::new(20., 16.), Point::new(100., 16.)],
            },
        );
        let path = search(
            Point::new(0., 0.),
            Point::new(120., 16.),
            0,
            0,
            &[],
            &corridor,
            &o,
        )
        .unwrap();
        let (cnt, _) = route_proximity_penalty(&corridor, "new", &path, o.lane_spacing);
        assert_eq!(
            cnt, 0,
            "expected search to use clear 8px midline inside 16px corridor, got {path:?}"
        );
    }

    #[test]
    fn nudge_channels_separates_near_parallel_pairs_and_solo_near_terminal_barriers() {
        let scene = crate::routing::lower(&crate::syntax::parse("a -> b\nc -> d\ne -> f\n"));
        let mut l = Layout::default();
        l.nodes.insert("a".into(), Rect::new(0., 0., 40., 40.));
        l.nodes.insert("b".into(), Rect::new(240., 0., 40., 40.));
        l.nodes.insert("c".into(), Rect::new(0., 120., 40., 40.));
        l.nodes.insert("d".into(), Rect::new(240., 120., 40., 40.));
        l.nodes.insert("e".into(), Rect::new(0., 220., 40., 40.));
        l.nodes.insert("f".into(), Rect::new(240., 220., 40., 40.));
        let add_ports = |l: &mut Layout, edge: &str, p0: Point, p1: Point| {
            l.ports.insert(
                format!("{edge}:source"),
                PortPlacement {
                    point: p0,
                    stub: Point::new(p0.x + 16., p0.y),
                    side: Side::E,
                    key: format!("{edge}:source"),
                },
            );
            l.ports.insert(
                format!("{edge}:target"),
                PortPlacement {
                    point: p1,
                    stub: Point::new(p1.x - 16., p1.y),
                    side: Side::W,
                    key: format!("{edge}:target"),
                },
            );
        };
        add_ports(&mut l, "a->b", Point::new(20., 0.), Point::new(220., 0.));
        add_ports(
            &mut l,
            "c->d",
            Point::new(20., 120.),
            Point::new(220., 120.),
        );
        add_ports(
            &mut l,
            "e->f",
            Point::new(20., 220.),
            Point::new(220., 220.),
        );
        // Pair 1 (`a->b` and `c->d`): parallel interior segments at y=58 and y=62 (4px apart > 0.5px).
        l.routes.insert(
            "a->b".into(),
            Route {
                edge: "a->b".into(),
                points: vec![
                    Point::new(20., 0.),
                    Point::new(50., 0.),
                    Point::new(50., 58.),
                    Point::new(190., 58.),
                    Point::new(190., 0.),
                    Point::new(220., 0.),
                ],
            },
        );
        l.routes.insert(
            "c->d".into(),
            Route {
                edge: "c->d".into(),
                points: vec![
                    Point::new(20., 120.),
                    Point::new(60., 120.),
                    Point::new(60., 62.),
                    Point::new(180., 62.),
                    Point::new(180., 120.),
                    Point::new(220., 120.),
                ],
            },
        );
        // Pair 1 (`a->b` and `c->d`): parallel interior segments at y=58 and y=62 (4px apart > 0.5px).
        let o = LayoutOptions::default();
        nudge_channels(&scene, &o, &mut l);
        let y_ab = l.routes["a->b"].points[2].y;
        let y_cd = l.routes["c->d"].points[2].y;
        assert!(
            (y_ab - y_cd).abs() >= o.lane_spacing - 1e-4,
            "expected 4px-apart parallel channels to separate >= {}, got y_ab={y_ab}, y_cd={y_cd}",
            o.lane_spacing
        );

        // Now test solo movable channel 4px from a terminal/fixed route.
        let scene2 = crate::routing::lower(&crate::syntax::parse("a -> b\ne -> f\n"));
        let mut l2 = Layout::default();
        l2.nodes.insert("a".into(), Rect::new(0., 0., 40., 40.));
        l2.nodes.insert("b".into(), Rect::new(240., 0., 40., 40.));
        l2.nodes.insert("e".into(), Rect::new(0., 220., 40., 40.));
        l2.nodes.insert("f".into(), Rect::new(240., 220., 40., 40.));
        add_ports(&mut l2, "a->b", Point::new(20., 0.), Point::new(220., 0.));
        add_ports(
            &mut l2,
            "e->f",
            Point::new(20., 220.),
            Point::new(220., 220.),
        );
        l2.routes.insert(
            "a->b".into(),
            Route {
                edge: "a->b".into(),
                points: vec![
                    Point::new(20., 0.),
                    Point::new(50., 0.),
                    Point::new(50., 216.),
                    Point::new(190., 216.),
                    Point::new(190., 0.),
                    Point::new(220., 0.),
                ],
            },
        );
        l2.routes.insert(
            "e->f".into(),
            Route {
                edge: "e->f".into(),
                points: vec![Point::new(20., 220.), Point::new(220., 220.)],
            },
        );
        nudge_channels(&scene2, &o, &mut l2);
        let y_ab2 = l2.routes["a->b"].points[2].y;
        assert!(
            (220. - y_ab2).abs() >= o.lane_spacing - 1e-4,
            "expected solo movable channel near fixed terminal segment to push away >= {}, got y={y_ab2}",
            o.lane_spacing
        );
    }

    #[test]
    fn dejitter_refuses_to_push_bend_into_parallel_proximity() {
        let scene = crate::routing::lower(&crate::syntax::parse("a -> b\nc -> d\n"));
        let mut l = Layout::default();
        l.nodes.insert("a".into(), Rect::new(0., 0., 40., 40.));
        l.nodes.insert("b".into(), Rect::new(240., 6., 40., 40.));
        l.nodes.insert("c".into(), Rect::new(0., 104., 40., 40.));
        l.nodes.insert("d".into(), Rect::new(240., 104., 40., 40.));
        l.ports.insert(
            "a->b:source".into(),
            PortPlacement {
                point: Point::new(20., 0.),
                stub: Point::new(36., 0.),
                side: Side::E,
                key: "a->b:source".into(),
            },
        );
        l.ports.insert(
            "a->b:target".into(),
            PortPlacement {
                point: Point::new(220., 6.),
                stub: Point::new(204., 6.),
                side: Side::W,
                key: "a->b:target".into(),
            },
        );
        l.ports.insert(
            "c->d:source".into(),
            PortPlacement {
                point: Point::new(20., 104.),
                stub: Point::new(36., 104.),
                side: Side::E,
                key: "c->d:source".into(),
            },
        );
        l.ports.insert(
            "c->d:target".into(),
            PortPlacement {
                point: Point::new(220., 104.),
                stub: Point::new(204., 104.),
                side: Side::W,
                key: "c->d:target".into(),
            },
        );
        // `c->d` runs along y=104 via intermediate bridge at y=4 over x=[90, 150], strictly between
        // `a->b`'s x=80 and x=160 legs so `a->b` starts with 0 proximity violations.
        l.routes.insert(
            "c->d".into(),
            Route {
                edge: "c->d".into(),
                points: vec![
                    Point::new(20., 104.),
                    Point::new(90., 104.),
                    Point::new(90., 4.),
                    Point::new(150., 4.),
                    Point::new(150., 104.),
                    Point::new(220., 104.),
                ],
            },
        );
        // `a->b` has a clear detour at y = -30 (distance >= 32 from y=2) and a 6px port step.
        // Without the proximity guard, dejitter flattens `(20,0)->(80,0)->(80,-30)->(160,-30)->(160,6)->(220,6)`
        // onto `y=0` or `y=6` directly 2px/4px from `c->d`'s `y=2` segment.
        let orig_ab = Route {
            edge: "a->b".into(),
            points: vec![
                Point::new(20., 0.),
                Point::new(80., 0.),
                Point::new(80., -30.),
                Point::new(160., -30.),
                Point::new(160., 6.),
                Point::new(220., 6.),
            ],
        };
        l.routes.insert("a->b".into(), orig_ab.clone());
        let o = LayoutOptions {
            lane_spacing: 8.,
            ..Default::default()
        };
        let (before_cnt, _) = route_proximity_penalty(&l, "a->b", &orig_ab.points, o.lane_spacing);
        assert_eq!(before_cnt, 0);
        let mut l_no_guard = l.clone();
        let mut o_no_guard = o.clone();
        o_no_guard.lane_spacing = 0.;
        dejitter(&scene, &o_no_guard, &mut l_no_guard);
        assert!(
            coalesced(&l_no_guard.routes["a->b"].points).len() < coalesced(&orig_ab.points).len(),
            "expected dejitter without proximity guard to collapse the detour: {:?}",
            l_no_guard.routes["a->b"].points
        );
        dejitter(&scene, &o, &mut l);
        let (after_cnt, _) =
            route_proximity_penalty(&l, "a->b", &l.routes["a->b"].points, o.lane_spacing);
        assert_eq!(
            after_cnt, 0,
            "dejitter introduced a <8px parallel proximity violation: {:?}",
            l.routes["a->b"].points
        );
    }

    #[test]
    fn quality_corpus_eliminates_parallel_proximity_violations() {
        let o = LayoutOptions::default();
        for (name, src) in [
            (
                "10-many-named-ports",
                include_str!("../tests/fixtures/quality/10-many-named-ports.diagram"),
            ),
            (
                "a11ce002-parallel",
                include_str!("../tests/fixtures/quality/a11ce002-parallel.diagram"),
            ),
            (
                "5eed1203-sparse-mesh",
                include_str!("../tests/fixtures/quality/5eed1203-sparse-mesh.diagram"),
            ),
            (
                "abc12345-dag",
                include_str!("../tests/fixtures/quality/abc12345-dag.diagram"),
            ),
        ] {
            let d = crate::compile(src).unwrap();
            let (_, ovlp, _, _) = route_crossings_and_overlaps(&d.scene, &d.layout);
            assert_eq!(ovlp, 0, "{name}: expected 0 overlaps");
            let edges: Vec<&String> = d.layout.routes.keys().collect();
            for i in 0..edges.len() {
                let p1 = &d.layout.routes[edges[i]].points;
                for j in (i + 1)..edges.len() {
                    let p2 = &d.layout.routes[edges[j]].points;
                    for s1 in p1.windows(2) {
                        for s2 in p2.windows(2) {
                            if let Some((gap, ov)) =
                                parallel_segment_gap(s1[0], s1[1], s2[0], s2[1])
                            {
                                assert!(
                                    gap >= o.lane_spacing - 1e-4,
                                    "{name}: {} and {} came within {gap:.2}px (< {}) over {ov:.1}px",
                                    edges[i],
                                    edges[j],
                                    o.lane_spacing
                                );
                            }
                        }
                    }
                }
            }
            crate::layout::validate(&d.scene, &d.layout, &o).unwrap();
        }
    }
}
