//! Whole-drawing energy, in the same units as the router.
//!
//! Hard geometric constraints remain feasibility checks. A finite gain in
//! one term never licenses violating a pin, visibility or clearance rule.
use super::*;

/// Maximum travel between centers before a route pays for a detour.
pub(super) const FREE_STRETCH: f64 = 1.6;

/// Weighted contributions to the work of drawing and reading one layout.
/// Compare solutions of the same graph with the same options and history.
/// A lower total is better. The sum has no physical units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct LayoutEnergy {
    /// Total connector length in grid units, including the port stubs.
    pub wire: f64,
    /// Right-angle changes of direction.
    pub bends: f64,
    /// Excess travel relative to center separation, and short zigzags.
    pub detours: f64,
    /// Isolated departures or arrivals on a different face of a branch.
    pub direction: f64,
    /// Proper crossings, clearance at each crossing and false junctions.
    pub crossings: f64,
    /// Distance to the owning connector, ambiguous placements and text gaps.
    pub captions: f64,
    /// Loss of readability at the target aspect ratio and the cost of poor fit.
    pub frame: f64,
    /// Translation-invariant displacement, order changes and relative distortion.
    pub movement: f64,
}

impl LayoutEnergy {
    /// Sum of the weighted terms. No further normalization is applied.
    pub fn total(&self) -> f64 {
        self.wire
            + self.bends
            + self.detours
            + self.direction
            + self.crossings
            + self.captions
            + self.frame
            + self.movement
    }

    /// Serialize the total alongside the breakdown used by the CLI and Wasm.
    pub fn report(self) -> impl Serialize {
        #[derive(Serialize)]
        struct Report {
            total: f64,
            components: LayoutEnergy,
        }
        Report {
            total: self.total(),
            components: self,
        }
    }
}

/// Measure a complete, feasible layout. Use the options that produced it.
/// The movement term uses [`Layout::stability`], relative to the previous
/// layout supplied to [`crate::compile_with`]. On a fresh layout it is zero.
pub fn energy(
    scene: &SceneGraph,
    layout: &Layout,
    options: &LayoutOptions,
) -> Result<LayoutEnergy, Error> {
    validate(scene, layout, options)?;
    let prior = &layout.stability;
    if [prior.squared_drift, prior.proximity_distortion]
        .iter()
        .any(|v| !v.is_finite() || *v < 0.)
    {
        return Err(Error::Layout("invalid stability metrics".into()));
    }
    let terms = evaluate(scene, options, layout);
    if !terms.total().is_finite() {
        return Err(Error::Layout("non-finite layout energy".into()));
    }
    Ok(terms)
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    FixedRoutes,
    Routing,
    Export,
}

// While searching for routes, allow space for another attachment on
// each side and estimate any missing captions. A route proposal need
// not have the type scale or outer margins of the finished drawing.
pub(crate) fn routing_cost(scene: &SceneGraph, o: &LayoutOptions, layout: &Layout) -> f64 {
    measure(scene, o, layout, Stage::Routing).0.total()
}

pub(super) fn evaluate(scene: &SceneGraph, o: &LayoutOptions, layout: &Layout) -> LayoutEnergy {
    measured(scene, o, layout).0
}

// Keep the unweighted counts from the same sweep. A new crossing may
// not buy legibility even when its configured price happens to be zero.
#[derive(Default, Clone, Copy, Debug)]
pub(super) struct RouteCounts {
    pub crossings: usize,
    pub overlaps: usize,
    pub elbows: usize,
    pub bends: usize,
}

pub(super) fn measured(
    scene: &SceneGraph,
    o: &LayoutOptions,
    layout: &Layout,
) -> (LayoutEnergy, RouteCounts) {
    measure(scene, o, layout, Stage::Export)
}

pub(super) fn caption_work(scene: &SceneGraph, o: &LayoutOptions, layout: &Layout) -> f64 {
    layout
        .labels
        .iter()
        .map(|p| caption_cost(scene, o, layout, p, Stage::Export))
        .sum()
}

pub(super) fn leader_cost(o: &LayoutOptions, label: &crate::labels::LabelPlacement) -> f64 {
    if label.callout {
        let gap = crate::labels::box_to_point_dist(label.bounds, label.anchor);
        (7. + gap / o.margin.max(1.)) * o.weights.pill
    } else {
        0.
    }
}

// Tracing a caption across an intervening line is at least as costly as
// tracing a crossing. Keep the existing penalty for high caption weights.
pub(super) fn interruption_cost(o: &LayoutOptions) -> f64 {
    o.weights.crossing.max(8. * o.weights.pill)
}

/// Compare routed candidates in the same units as the router. A port stub
/// can subdivide a straight run at an intersection or in the middle of a
/// usable caption slot. Evaluate each complete run once.
fn measure(
    scene: &SceneGraph,
    o: &LayoutOptions,
    layout: &Layout,
    stage: Stage,
) -> (LayoutEnergy, RouteCounts) {
    let route_list: Vec<_> = scene
        .edges
        .iter()
        .filter_map(|e| {
            layout
                .routes
                .get(&e.id)
                .map(|r| (e, crate::routing::coalesced(&r.points)))
        })
        .collect();
    let (mut work, counts) = route_energy(scene, o, layout, &route_list);
    if !work.total().is_finite() {
        return (work, counts);
    }
    // Partial route sets are lower bounds during pair search. A missing
    // route might complete a balanced fan, so defer this term until then.
    if route_list.len() == scene.edges.len() {
        work.direction = fans::direction_cost(scene, layout, o);
    }
    for label in &layout.labels {
        work.captions += caption_cost(scene, o, layout, label, stage);
    }
    // Restoring an edge can displace an external zone title inwards.
    // In that case the partial frame is not a lower bound.
    if !layout.nodes.is_empty() && (stage != Stage::FixedRoutes || scene.zones.is_empty()) {
        let frame = if stage == Stage::Export {
            crate::render::bounds(scene, layout)
        } else {
            let mut ink = crate::render::ink_bounds(scene, layout);
            if stage == Stage::Routing && layout.labels.is_empty() {
                let mut boxes = Vec::new();
                work.captions += preview_captions(scene, o, layout, &route_list, &mut boxes);
                if let Some(reserved) = boxes.into_iter().reduce(Rect::union) {
                    ink = ink.union(reserved);
                }
            }
            if o.viewport.is_some() {
                crate::render::export_frame(ink)
            } else {
                ink.inflate(o.stub + o.margin)
            }
        };
        let size = if stage == Stage::Export {
            layout.reading_size()
        } else {
            layout.typography.caption_size()
        };
        work.frame = frame_cost(o, size, frame);
        if stage == Stage::Export && o.viewport.is_some() {
            // Use the position and spread of the actual visual mass as
            // a small preference among similarly compact drawings.
            work.frame += o.weights.bend * viewport::balance(layout, frame);
        }
    }
    work.movement = movement(o, &layout.stability);
    (work, counts)
}

pub(super) fn movement(o: &LayoutOptions, prior: &super::StabilityMetrics) -> f64 {
    o.weights.length * (prior.squared_drift / o.grid.powi(2) + prior.proximity_distortion)
        + o.weights.flip * prior.order_flips as f64
}

// Per-path work is also an admissible lower bound on the incremental
// cost of restoring an edge. Other paths keep their cost, and enlarging
// the frame or introducing captions and crossings cannot lower it.
pub(crate) fn path_energy(
    edge: &Edge,
    run: &[Point],
    o: &LayoutOptions,
    layout: &Layout,
) -> LayoutEnergy {
    let mut work = LayoutEnergy::default();
    let Some(first) = run.first() else {
        return LayoutEnergy {
            wire: f64::INFINITY,
            ..work
        };
    };
    let length: f64 = run.windows(2).map(|p| p[0].distance(p[1])).sum();
    let turns = run.len().saturating_sub(2);
    work.wire += length / o.grid * o.weights.length;
    work.bends += turns as f64 * o.weights.bend;
    if edge.source.node != edge.target.node {
        // Compare the full journey between node centers. Measuring
        // stretch between ports rewards reaching around the back of
        // a box because the denominator grows along with the detour.
        let a = layout.nodes[&edge.source.node].center();
        let b = layout.nodes[&edge.target.node].center();
        let travel =
            length + a.manhattan_distance(*first) + b.manhattan_distance(*run.last().unwrap());
        let direct = a.manhattan_distance(b).max(2. * o.stub);
        work.detours += (travel / direct - FREE_STRETCH).max(0.) * o.weights.bend * 4.;
    }
    for p in run.windows(4) {
        if p[1].distance(p[2]) < o.minimum_jog() - 1e-6 {
            work.detours += o.weights.bend * 4.;
        }
    }

    work
}

// Called with both movable routes, their ports and all captions removed.
// The remaining geometry stays fixed throughout the pair search.
pub(crate) fn fixed_energy(scene: &SceneGraph, o: &LayoutOptions, l: &Layout) -> f64 {
    debug_assert!(l.labels.is_empty());
    measure(scene, o, l, Stage::FixedRoutes).0.total()
}

fn route_energy(
    scene: &SceneGraph,
    o: &LayoutOptions,
    layout: &Layout,
    route_list: &[(&Edge, Vec<Point>)],
) -> (LayoutEnergy, RouteCounts) {
    let mut work = LayoutEnergy::default();
    let mut counts = RouteCounts::default();
    for (i, (edge, run)) in route_list.iter().enumerate() {
        counts.bends += run.len().saturating_sub(2);
        let path = path_energy(edge, run, o, layout);
        work.wire += path.wire;
        work.bends += path.bends;
        work.detours += path.detours;
        for (other_edge, other) in &route_list[i + 1..] {
            // Opposite elbows read as a junction. Charge the same high
            // price as shared ink, including in fully constrained drawings.
            let ambiguous = o.weights.crossing.max(2000.) * 50.;
            if crate::routing::touching_elbows(run, other) {
                counts.elbows += 1;
                work.crossings += ambiguous;
            }
            for p in run.windows(2) {
                for q in other.windows(2) {
                    if crate::routing::proper_crossing(p[0], p[1], q[0], q[1]) {
                        counts.crossings += 1;
                        work.crossings += o.weights.crossing;
                        // A gap needs visible shaft on all four arms. Charge
                        // the worst shortfall once per crossing. Squaring it
                        // makes a tiny loss of clearance cheap, but strongly
                        // discourages a break right at an elbow or arrow.
                        let pt = if (p[0].y - p[1].y).abs() < 1e-6 {
                            Point::new(q[0].x, p[0].y)
                        } else {
                            Point::new(p[0].x, q[0].y)
                        };
                        let clearance = o.stub.max(2. * o.lane_spacing);
                        let nearest = p
                            .iter()
                            .chain(q)
                            .map(|end| end.manhattan_distance(pt))
                            .fold(clearance, f64::min);
                        work.crossings += o.weights.crossing * (1. - nearest / clearance).powi(2);
                    }
                    if crate::routing::unwanted_overlap(
                        scene,
                        layout,
                        &edge.id,
                        &other_edge.id,
                        p,
                        q,
                    ) > 1e-6
                    {
                        // A shared shaft obscures which transition goes where.
                        counts.overlaps += 1;
                        work.crossings += ambiguous;
                    }
                }
            }
        }
    }
    (work, counts)
}

// Measure the gap from the edge of the text box, so a wide caption
// directly beside a line has the same cost as a short one.
fn caption_cost(
    scene: &SceneGraph,
    o: &LayoutOptions,
    layout: &Layout,
    label: &crate::labels::LabelPlacement,
    stage: Stage,
) -> f64 {
    let mut cost = 0.;
    let r = label.bounds;
    if crate::labels::interrupted(layout, label) {
        cost += interruption_cost(o);
    }
    if let Some(route) = layout.routes.get(&label.feature) {
        cost += o.weights.centeredness * (2. * label.slide - 1.).abs();
        if label.knockout {
            // A gap with visible line on both ends identifies the route
            // directly. An interruption on a short stub costs a full pill.
            cost += if crate::labels::roomy_gap(route, label) {
                // Charge for the obscured run only once the diagram is
                // complete. During routing the text can still move outside.
                let fraction = if stage == Stage::Export {
                    parallel::hidden_fraction(scene, layout, label, o.viewport.is_some())
                } else {
                    None
                };
                o.weights.pill * fraction.unwrap_or(1. / 40.)
            } else {
                o.weights.pill
            };
        } else if !label.callout {
            let gap = crate::labels::box_to_point_dist(r, label.anchor);
            cost += o.weights.centeredness * gap / 6.;
        }
    }
    if label.callout {
        cost += leader_cost(o, label);
    } else if crate::labels::detached(layout, label) {
        cost += 2. * o.weights.pill;
    }
    cost
}

// Some topology candidates have routes but no captions yet. Price their
// reserved space until the full label solve supplies boxes and leaders.
fn preview_captions(
    scene: &SceneGraph,
    o: &LayoutOptions,
    layout: &Layout,
    route_list: &[(&Edge, Vec<Point>)],
    placed_labels: &mut Vec<Rect>,
) -> f64 {
    let mut estimated_callouts = 0usize;
    for (e, points) in route_list {
        let text = crate::labels::connection_text(scene, e);
        if text.trim().is_empty() {
            continue;
        }
        let tw = crate::labels::text_width(&text) + 16.;
        let th = crate::labels::text_height(&text) + 4.;
        let mut found = None;
        for seg in points.windows(2) {
            let len = seg[0].distance(seg[1]);
            let mid = Point::new((seg[0].x + seg[1].x) * 0.5, (seg[0].y + seg[1].y) * 0.5);
            let horiz = (seg[0].y - seg[1].y).abs() < 1e-6;
            let req = if horiz { tw } else { th };
            if len < req.min(24.) {
                continue;
            }
            let offsets = if horiz {
                [
                    Point::new(mid.x, mid.y - th * 0.5 - 4.),
                    Point::new(mid.x, mid.y + th * 0.5 + 4.),
                ]
            } else {
                [
                    Point::new(mid.x + tw * 0.5 + 6., mid.y),
                    Point::new(mid.x - tw * 0.5 - 6., mid.y),
                ]
            };
            for c in offsets {
                let cand = Rect::new(c.x, c.y, tw, th);
                let hits_node = layout
                    .nodes
                    .values()
                    .any(|nr| nr.inflate(2.).intersects(cand));
                let hits_lbl = placed_labels.iter().any(|lr| lr.intersects(cand));
                if !hits_node
                    && !hits_lbl
                    && !route_list
                        .iter()
                        .any(|(_, run)| run.windows(2).any(|line| cand.blocks(line[0], line[1])))
                {
                    found = Some(cand);
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        if let Some(b) = found {
            placed_labels.push(b);
        } else {
            estimated_callouts += 1;
        }
    }

    4. * o.weights.pill * estimated_callouts as f64
}

pub(super) fn frame_cost(o: &LayoutOptions, size: f64, frame: Rect) -> f64 {
    let (bw, bh) = (frame.w, frame.h);
    // Use the measured screen, or 30 nominal lines of text at the
    // requested aspect ratio for unconstrained exports.
    let vh = super::PAGE_HEIGHT;
    let vw = vh * o.target_aspect_ratio;
    let extent = if let Some(v) = o.viewport {
        let (x, y) = v.extents(frame);
        x.max(y)
    } else {
        (bw / vw).max(bh / vh)
    };
    // The worse axis sets the zoom. Rewarding a particular bounding-box
    // ratio directly can make adding empty space reduce the score.
    let shrink = (extent - 1.).max(0.);
    let text = size / extent.max(1.);
    // Huber loss for critical readability. Below 8 px the additional
    // cost per pixel is bounded, even on very large diagrams.
    let deficit = (9. - text).max(0.);
    let critical = if deficit <= 1. {
        deficit * deficit
    } else {
        2. * deficit - 1.
    };
    o.weights.length * (bw + bh) / o.grid
        + 120. * extent
        + 180. * shrink
        + 80. * (10.5 - text).max(0.).powi(2)
        + 1100. * critical
}

/// Project rigid features on each axis. A free interval between their
/// projections can only contain straight wire. Closing a portion of it
/// shortens every traversing line without changing the embedding.
pub(super) fn cuts(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    horizontal: bool,
    padding: f64,
) -> Vec<(f64, f64)> {
    let mut occupied = Vec::new();
    let mut keep = |r: Rect| {
        occupied.push(if horizontal {
            (r.left(), r.right())
        } else {
            (r.top(), r.bottom())
        })
    };
    let room = o.stub * 2.;
    let guard = o.lane_spacing.max(o.corner);
    for node in &scene.nodes {
        keep(with_top_extra(node, l.nodes[&node.id]).inflate(padding));
    }
    // Keep the pitch chosen for a distributed row or column. Collapsing
    // every gap equally still satisfies the equations but can consume the
    // space reserved for moving a member out of the group. Free space
    // outside the group and on the other axis can still contract.
    for relation in &scene.relations {
        if relation.distribute
            && (relation.axis == Axis::Row) == horizontal
            && let Some(span) = relation
                .members
                .iter()
                .map(|id| l.nodes[id])
                .reduce(Rect::union)
        {
            keep(span);
        }
    }
    // Artificial midpoints on a straight shaft can slide with the
    // caption. Only changes of direction must keep a rigid clearance.
    for route in l.routes.values() {
        for p in crate::routing::coalesced(&route.points) {
            keep(Rect::new(p.x, p.y, 2. * guard, 2. * guard));
        }
    }
    for label in &l.labels {
        if !label.callout && l.routes.contains_key(&label.feature) {
            // Keep enough track for the words as well as the line. The
            // enlarged node projections already reserve two stubs per end.
            // Let the caption use one of those stubs, leaving the other
            // clear for the arrowhead or for a subsequent small drag.
            if label.horizontal == horizontal {
                let r = label.bounds;
                keep(Rect::new(
                    r.x,
                    r.y,
                    (r.w - room).max(0.),
                    (r.h - room).max(0.),
                ));
            }
            continue;
        }
        let pt = label.anchor;
        keep(
            label
                .bounds
                .union(Rect::new(pt.x, pt.y, 0., 0.))
                .inflate(guard),
        );
    }
    occupied.stable_sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = -f64::INFINITY;
    let mut cuts = Vec::new();
    for (lo, hi) in occupied {
        if end.is_finite() && lo - end >= (o.grid * 0.5).max(1e-5) - 1e-6 {
            cuts.push((end, lo - end));
        }
        end = end.max(hi);
    }
    cuts
}

/// Shrink empty strips on one axis. Inside a strip, interpolate
/// displacement so a caption moves with the exact point it names.
fn close_gaps(
    l: &mut Layout,
    cuts: &[(f64, f64)],
    horizontal: bool,
    unit: f64,
    fraction: f64,
) -> bool {
    let shrink = |gap: f64| ((gap * fraction / unit + 1e-8).floor() * unit).min(gap);
    if !cuts.iter().any(|&(_, gap)| shrink(gap) > 0.) {
        return false;
    }
    let shift = |coord: &mut f64| {
        let mut delta = 0.;
        for &(at, gap) in cuts {
            if at >= *coord {
                break;
            }
            delta += shrink(gap) * ((*coord - at) / gap).min(1.);
        }
        *coord -= delta;
    };
    let move_pt = |p: &mut Point| shift(if horizontal { &mut p.x } else { &mut p.y });
    for r in l.nodes.values_mut() {
        shift(if horizontal { &mut r.x } else { &mut r.y });
    }
    for slot in l.ports.values_mut() {
        move_pt(&mut slot.point);
        move_pt(&mut slot.stub);
    }
    for p in l.routes.values_mut().flat_map(|r| &mut r.points) {
        move_pt(p);
    }
    for label in &mut l.labels {
        let p = label.anchor;
        move_pt(&mut label.anchor);
        label.bounds.x += label.anchor.x - p.x;
        label.bounds.y += label.anchor.y - p.y;
    }
    crate::labels::attach_edges(&mut l.labels, &l.routes);
    true
}

// A collision-free contraction can still tuck the end of a wide caption
// against an unrelated elbow. Reserve the six-pixel attachment gap plus
// two pixels of separation, including on the far side of an inline gap.
fn preserves_clearance(layout: &Layout) -> bool {
    layout.labels.iter().all(|label| {
        let keep = label.bounds.inflate(8.);
        layout.routes.values().all(|r| {
            r.edge == label.feature || !r.points.windows(2).any(|p| keep.blocks(p[0], p[1]))
        })
    })
}

// Extending an approach at one edge of the page can use slack on the
// other side of the junction. Prefer the gap farthest from the new
// labels. Leave at least a full stub on each side of the cut.
pub(super) fn reclaim_height(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &mut Layout,
    y: f64,
    amount: f64,
) {
    let distance = |&(at, gap): &(f64, f64)| (at + gap * 0.5 - y).abs();
    let Some(gap) = cuts(scene, o, l, false, o.stub)
        .into_iter()
        .max_by(|a, b| distance(a).total_cmp(&distance(b)))
    else {
        return;
    };
    let step = amount.min(gap.1);
    close_gaps(l, &[gap], false, step, step / gap.1);
    if !crate::labels::placements_clear(scene, l)
        && let Ok(labels) = crate::labels::place_with_prior(scene, o, l, Some(l))
    {
        l.labels = labels;
    }
}

// Keep both kinds of edit within the same visibility constraints.
pub(super) fn improves(
    scene: &SceneGraph,
    trial: &Layout,
    work: LayoutEnergy,
    cost: &LayoutEnergy,
    defects: [usize; 3],
) -> bool {
    work.detours <= cost.detours + 1e-6 && cheaper_and_clear(scene, trial, work, cost, defects)
}

pub(super) fn cheaper_and_clear(
    scene: &SceneGraph,
    trial: &Layout,
    work: LayoutEnergy,
    cost: &LayoutEnergy,
    defects: [usize; 3],
) -> bool {
    work.total() < cost.total() - 1e-6
        && work.crossings <= cost.crossings
        && crate::labels::caption_defects(trial)
            .into_iter()
            .zip(defects)
            .all(|(a, b)| a <= b)
        && crate::labels::placements_clear(scene, trial)
}

/// Bounded coordinate descent with backtracking. Keep the original
/// drawing whenever a change would cost more than the work it saves.
pub(super) fn relax(
    scene: &SceneGraph,
    o: &LayoutOptions,
    prior: Option<&Layout>,
    out: &mut Layout,
) {
    let mut best = None;
    for horizontal in [true, false] {
        let gaps = cuts(scene, o, out, horizontal, 2. * o.stub);
        if gaps.is_empty() {
            continue;
        }
        let cost = best.get_or_insert_with(|| evaluate(scene, o, out));
        let mut winner = None;
        let defects = crate::labels::caption_defects(out);
        for step in 0..o.polish_steps.min(4) {
            let mut trial = out.clone();
            if !close_gaps(
                &mut trial,
                &gaps,
                horizontal,
                o.grid * 0.5,
                1. / (1 << step) as f64,
            ) {
                break;
            }
            if !preserves_clearance(&trial) {
                continue;
            }
            if let Some(prior) = prior {
                trial.stability = stability(scene, prior, &trial);
            }
            let work = evaluate(scene, o, &trial);
            if work.captions <= cost.captions + o.weights.pill * 0.2
                && improves(scene, &trial, work, cost, defects)
                && validate_geometry(scene, &trial, o).is_ok()
                && crate::labels::captions_match(scene, &trial, o)
            {
                winner = Some(trial);
                *cost = work;
                // The largest feasible contraction usually wins on a fresh
                // layout. Motion after an edit can favor an intermediate step.
                if prior.is_none() {
                    break;
                }
            }
        }
        if let Some(trial) = winner {
            *out = trial;
        }
    }
    if prior.is_none() {
        improve_returns(scene, o, out, best);
    }
}

/// Use the *limiting* dimension for one last coordinated contraction.
/// Each strip crosses all columns or rows, so tied extrema move together.
/// Try smaller steps before giving up on a strip with a tight caption.
pub(super) fn compress(scene: &SceneGraph, o: &LayoutOptions, l: &Layout) -> Option<Layout> {
    let before = crate::render::bounds(scene, l);
    if o.page_scale(before) >= 1. {
        return None;
    }
    let axis = o.width_limited(before);
    let gaps = cuts(scene, o, l, axis, o.stub + o.margin * 0.5);
    if gaps.is_empty() {
        return None;
    }
    // Once the opposite axis (or 100% zoom) becomes limiting there
    // is no benefit to spending more of the inter-group whitespace.
    let view = o.viewport?;
    let (width, height) = view.extents(before);
    let (span, room, pad, other) = if axis {
        (
            before.w,
            view.width,
            crate::render::EXPORT_PADDING.0,
            height,
        )
    } else {
        (
            before.h,
            view.height,
            crate::render::EXPORT_PADDING.1,
            width,
        )
    };
    let inverse = other.max(1.);
    let safe = Viewport::safe_span(room);
    let target = (room * inverse).max(pad + safe * inverse);
    let useful = (span - target).max(0.);
    let available = gaps.iter().map(|g| g.1).sum::<f64>();
    let fraction = (useful / available).min(1.);
    let cost = evaluate(scene, o, l);
    let defects = crate::labels::caption_defects(l);
    for step in 0..o.polish_steps.min(3) {
        let mut trial = l.clone();
        if !close_gaps(
            &mut trial,
            &gaps,
            axis,
            o.grid * 0.25,
            fraction / (1 << step) as f64,
        ) {
            break;
        }
        if !preserves_clearance(&trial) || validate(scene, &trial, o).is_err() {
            continue;
        }
        let frame = crate::render::bounds(scene, &trial);
        if o.page_extent(frame) < o.page_extent(before) - 1e-6
            && improves(scene, &trial, evaluate(scene, o, &trial), &cost, defects)
        {
            return Some(trial);
        }
    }
    None
}

// Below the readability threshold, deep trees can put a full stub at
// each end of a vertical link and let a side caption share that space.
// Keep all ranks aligned, and leave the extra room if any label needs it.
pub(super) fn tighten_ranks(scene: &SceneGraph, o: &LayoutOptions, out: &mut Layout) {
    let frame = crate::render::bounds(scene, out);
    let (w, h) = o.page_axes(frame);
    if h <= w || out.reading_size() * o.page_scale(frame) >= 9. {
        return;
    }
    let cost = evaluate(scene, o, out);
    let defects = crate::labels::caption_defects(out);
    for margin in [o.margin / 4., o.margin].into_iter().take(o.polish_steps) {
        let gaps = cuts(scene, o, out, false, o.stub + margin);
        let mut trial = out.clone();
        if close_gaps(&mut trial, &gaps, false, o.grid * 0.25, 1.)
            && preserves_clearance(&trial)
            && improves(scene, &trial, evaluate(scene, o, &trial), &cost, defects)
            && validate_geometry(scene, &trial, o).is_ok()
            && crate::labels::captions_match(scene, &trial, o)
        {
            *out = trial;
            break;
        }
    }
}

// A return can turn on either end of a clear lane at identical wire and
// bend cost. Check the caption and fitted frame after routing and packing.
// Restrict this to fresh drawings to preserve the user's mental map on edits.
fn improve_returns(
    scene: &SceneGraph,
    o: &LayoutOptions,
    out: &mut Layout,
    mut best: Option<LayoutEnergy>,
) {
    let mut budget = 3;
    for edge in &scene.edges {
        if budget == 0 {
            break;
        }
        if !out
            .labels
            .iter()
            .any(|l| l.feature == edge.id && l.knockout && !l.horizontal && !l.callout)
        {
            continue;
        }
        let Some(shifted) = crate::routing::extend_return(scene, o, out, edge, false) else {
            continue;
        };
        // Lane polishing can change which caption slots are available.
        // Compare a fresh placement on the existing path once, before
        // accepting any of the proposed lane changes.
        let current = (budget == 3).then(|| out.clone());
        budget -= 1;
        let cost = best.get_or_insert_with(|| evaluate(scene, o, out));
        // An end-to-midpoint slide saves one centeredness weight. Require
        // more to change a finished drawing, then keep the cheaper trial.
        let threshold = cost.total() - o.weights.centeredness;
        for mut trial in [current, Some(shifted)].into_iter().flatten() {
            trial.labels.clear();
            if validate_geometry(scene, &trial, o).is_err() {
                continue;
            }
            let Ok(labels) = crate::labels::place(scene, o, &trial) else {
                continue;
            };
            trial.labels = labels;
            crate::labels::polish_channels(scene, o, &mut trial);
            let work = evaluate(scene, o, &trial);
            if work.total() < threshold - 1e-6
                && preserves_clearance(&trial)
                && improves(
                    scene,
                    &trial,
                    work,
                    cost,
                    crate::labels::caption_defects(out),
                )
            {
                *cost = work;
                *out = trial;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile;

    #[test]
    fn finished_frame_cost_uses_the_svg_view_box() {
        let o = LayoutOptions::default();
        for source in [
            "start @pin(grid: 0,0)\nfinish @pin(grid: 100,0)\nstart -> finish",
            "start -> finish: deliver",
            "a -> b: send\nb -> c: reply\nflow request { a -> b -> c }",
            "a -> b: save\nzone accounting_and_record_keeping around [a,b] {}",
            include_str!("../../tests/fixtures/parallel-captions.diagram"),
        ] {
            let d = compile(source).unwrap();
            let svg = d.to_svg();
            let frame = crate::render::bounds(&d.scene, &d.layout);
            let view = format!(
                r#"viewBox="{:.2} {:.2} {:.2} {:.2}""#,
                frame.left(),
                frame.top(),
                frame.w,
                frame.h
            );
            assert!(svg.contains(&view), "{view}");
            // Use the actual text run. A title-only drawing has a different
            // base size, and a fitted layout can override the default CSS.
            let (class, base) = if d.layout.labels.is_empty() {
                ("node-title", 16.)
            } else {
                ("connection-label", 15.)
            };
            let run = svg
                .split_once(&format!(r#"<text class="{class}""#))
                .unwrap()
                .1;
            let size = run
                .strip_prefix(r#" style="font-size:"#)
                .map(|s| s.split_once("px").unwrap().0.parse::<f64>().unwrap())
                .unwrap_or(base);
            let work = d.energy(&o).unwrap();
            assert_eq!(work.frame, frame_cost(&o, size, frame));
        }
    }

    #[test]
    fn a_return_can_save_frame_space_without_shortening_its_wire() {
        let o = LayoutOptions::default();
        let d = compile(include_str!("../../tests/fixtures/a90ab385-dag.diagram")).unwrap();
        let id = "n2->n7";
        let mut trial = d.layout.clone();
        let caption = trial.labels.iter_mut().find(|l| l.feature == id).unwrap();
        assert!(caption.horizontal && !caption.callout);
        // Replay the previous feasible choice, a gap on the right-hand
        // vertical run. Keep every other caption and all geometry fixed.
        let run = crate::routing::coalesced(&trial.routes[id].points);
        let vertical = run
            .windows(2)
            .find(|p| (p[1].y - p[0].y).abs() > 200.)
            .unwrap();
        caption.horizontal = false;
        caption.knockout = true;
        // Leave a stub and a margin between the text and the bend.
        caption.anchor = vertical[1].offset(0., -(o.stub + o.margin + caption.bounds.h / 2.));
        caption.bounds.x = caption.anchor.x;
        caption.bounds.y = caption.anchor.y;
        crate::labels::attach_edges(&mut trial.labels, &trial.routes);
        assert!(crate::labels::placements_clear(&d.scene, &trial));
        let before = energy(&d.scene, &trial, &o).unwrap();

        improve_returns(&d.scene, &o, &mut trial, None);
        let after = energy(&d.scene, &trial, &o).unwrap();
        assert!(
            trial
                .labels
                .iter()
                .any(|l| l.feature == id && l.horizontal && !l.callout)
        );
        assert!((before.wire - after.wire).abs() < 1e-6);
        assert_eq!(before.bends, after.bends);
        assert!(after.total() < before.total() && after.frame < before.frame);
    }

    #[test]
    fn straight_shaft_subdivision_does_not_change_the_available_space() {
        let o = LayoutOptions::default();
        let d = compile("a @pin(grid: 0,0)\nb @pin(grid: 50,0)\na.E -> b.W: fetch").unwrap();
        let mut split = d.layout.clone();
        let p = &mut split.routes.get_mut("a->b").unwrap().points;
        let a = p[1];
        let end = p.len() - 2;
        let b = p[end];
        p.splice(
            2..end,
            (1..32).map(|i| a.offset((b.x - a.x) * i as f64 / 32., 0.)),
        );
        let gaps = cuts(&d.scene, &o, &d.layout, true, 2. * o.stub);
        assert!(!gaps.is_empty());
        assert_eq!(gaps, cuts(&d.scene, &o, &split, true, 2. * o.stub));
    }

    #[test]
    fn descent_removes_slack_and_respects_the_cost_of_moving_a_previous_drawing() {
        let o = LayoutOptions::default();
        // Give the free scene the same deliberately wide starting geometry
        // in both trials. The original pins remain hard in the first scene.
        let pinned = compile("a @pin(grid: 0,0)\nb @pin(grid: 50,0)\na.E -> b.W: fetch").unwrap();
        let scene = compile("a.E -> b.W: fetch").unwrap().scene;
        let start = &pinned.layout;
        let mut locked = start.clone();
        relax(&pinned.scene, &o, None, &mut locked);
        assert_eq!(locked.nodes, start.nodes);
        let initial = energy(&scene, start, &o).unwrap();
        let mut fresh = start.clone();
        relax(&scene, &o, None, &mut fresh);
        let compact = energy(&scene, &fresh, &o).unwrap();
        assert!(compact.total() < initial.total());
        assert!(compact.wire < initial.wire && compact.frame < initial.frame);
        assert_eq!(compact.movement, 0.);

        let mut edited = start.clone();
        relax(&scene, &o, Some(start), &mut edited);
        let stable = energy(&scene, &edited, &o).unwrap();
        assert!(stable.total() <= initial.total());
        assert!(stable.wire > compact.wire);
        fresh.stability = stability(&scene, start, &fresh);
        assert!(stable.total() < energy(&scene, &fresh, &o).unwrap().total());
    }

    #[test]
    fn group_pair_bound_does_not_count_estimated_labels_or_change_fixed_costs() {
        let o = LayoutOptions::default();
        let d = compile(
            "a { b -> c: send }\nx { y -> z: store }\na.c -> x.y: dispatch\nx.z -> a.b: retry",
        )
        .unwrap();
        let mut fixed = d.layout.clone();
        fixed.labels.clear();
        let mut restored = 0.;
        for e in &d.scene.edges[2..] {
            let path = fixed.routes.remove(&e.id).unwrap();
            for source in [true, false] {
                fixed.ports.remove(&port_key(e, source));
            }
            let run = crate::routing::coalesced(&path.points);
            restored += path_energy(e, &run, &o, &fixed).total();
        }
        let partial = fixed_energy(&d.scene, &o, &fixed);
        let full = d.energy(&o).unwrap();
        assert!(partial > 0. && restored > 0. && full.captions > 0.);
        assert!(partial + restored <= full.total() - full.captions + 1e-6);
    }
}
