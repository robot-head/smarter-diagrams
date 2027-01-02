//! One-axis compaction of the actual ink. Each object translates by d[i].
//! A clearance between a and b permits d[a] - d[b] <= spare. The old
//! drawing is feasible unless we request extra room for a return run
//! or caption. In that case a negative cycle rejects the request. With the left
//! and right frame edges as two extra objects, the shortest path between
//! them gives the maximum removable width. Average the two extremal
//! feasible placements to avoid flushing everything to one edge.
use super::*;

const NODE: usize = 0;
const WIRE: usize = 1;
const LABEL: usize = 2;

struct Band {
    kind: usize,
    owner: usize,
    span: Rect,
    left: usize,
    right: usize,
}

#[derive(Default)]
struct Limits {
    count: usize,
    bands: Vec<Band>,
    arcs: Vec<(usize, usize, f64)>,
}

impl Limits {
    fn variable(&mut self) -> usize {
        self.count += 1;
        self.count - 1
    }

    fn pin(&mut self, a: usize, b: usize) {
        self.arcs.push((a, b, 0.));
        self.arcs.push((b, a, 0.));
    }

    fn gap(&mut self, a: usize, b: usize, slack: f64) {
        if a != b {
            self.arcs.push((a, b, slack.max(0.)));
        }
    }

    fn rigid(&mut self, kind: usize, owner: usize, span: Rect, var: usize) {
        self.bands.push(Band {
            kind,
            owner,
            span,
            left: var,
            right: var,
        });
    }

    fn solve(&mut self, loose: bool, restore: bool, cross_gap: f64) -> Option<Vec<f64>> {
        // Bound both the pair enumeration and the shortest-path passes.
        if self.bands.len() > 320 {
            return None;
        }
        let gaps = if loose {
            [[36., 22., 12.], [22., 16., 8.], [12., 8., 12.]]
        } else {
            [[24., 16., 8.], [16., 12., 6.], [8., 6., 8.]]
        };
        let frame = self.bands.iter().map(|b| b.span).reduce(Rect::union)?;
        for (i, a) in self.bands.iter().enumerate() {
            let r = a.span;
            self.arcs
                .push((0, a.left, (r.left() - frame.left()).max(0.)));
            self.arcs
                .push((a.right, 1, (frame.right() - r.right()).max(0.)));
            for b in &self.bands[..i] {
                if a.kind != NODE && b.kind != NODE && a.owner == b.owner {
                    continue;
                }
                let gap = gaps[a.kind][b.kind];
                let t = b.span;
                if r.top() - t.bottom() >= gap || t.top() - r.bottom() >= gap {
                    continue;
                }
                if restore && a.kind == WIRE && b.kind == WIRE && r.intersects(t) {
                    // Moving a crossing along a shaft may erase its
                    // visible arms. Preserve the same four clearances
                    // that enter the route energy, two on each axis.
                    let (run, cut) = if r.w > t.w { (a, b) } else { (b, a) };
                    let u = cut.span.x - run.span.left();
                    let v = run.span.right() - cut.span.x;
                    if u > 1e-6 && v > 1e-6 && cut.span.h > 1e-6 {
                        self.arcs.push((run.left, cut.left, u - cross_gap));
                        self.arcs.push((cut.right, run.right, v - cross_gap));
                    }
                    continue;
                }
                let (l, h) = if r.x < t.x { (a, b) } else { (b, a) };
                let distance = h.span.left() - l.span.right();
                if distance > 1e-6 && l.right != h.left {
                    let room = if restore && (l.kind, h.kind) == (LABEL, LABEL) {
                        distance - 14.
                    } else if restore && matches!((l.kind, h.kind), (WIRE, LABEL) | (LABEL, WIRE)) {
                        distance - 18.
                    } else {
                        (distance - gap).max(0.)
                    };
                    self.arcs.push((l.right, h.left, room));
                }
            }
        }
        let mut left = vec![f64::INFINITY; self.count];
        let mut right = left.clone();
        left[0] = 0.;
        right[1] = 0.;
        for _ in 1..self.count {
            let mut changed = false;
            for &(a, b, c) in &self.arcs {
                if left[a] + c < left[b] {
                    left[b] = left[a] + c;
                    changed = true;
                }
                if right[b] + c < right[a] {
                    right[a] = right[b] + c;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        if self
            .arcs
            .iter()
            .any(|&(a, b, c)| left[a] + c + 1e-6 < left[b])
        {
            return None;
        }
        for (r, l) in right.iter_mut().zip(left) {
            *r = (*r - l) * 0.5;
        }
        Some(right)
    }
}

/// Use the same conservative advance and sloped-face checks as rendering.
/// Leave existing titles, corner clearances and vertical ports intact.
pub(super) fn fitted(node: &Node, r: Rect) -> f64 {
    let title = labels::node_title(node);
    let w = labels::text_width(&title);
    let lines = title.split('\n').count() as f64;
    let h = 20. * lines + 4.;
    let ink = w * 17. / 15. + 10.;
    let needed = match node.shape.as_str() {
        "diamond" | "decision" => {
            let slope = labels::text_height(&title) * 16. / 15.;
            ((w * 16. / 15. + 16.) / (1. - slope / r.h))
                .max(ink / (1. - h / r.h))
                .max(108.)
        }
        "cache" => ink + 10. * (1. + h / r.h),
        shape => ink + crate::shapes::title_gutter(shape),
    };
    r.w.min(4. * (needed.max(76.) / 4.).ceil())
}

fn trim(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) {
    for n in &scene.nodes {
        let r = l.nodes.get_mut(&n.id).unwrap();
        let mut width = fitted(n, *r);
        for e in &scene.edges {
            for (source, endpoint) in [(true, &e.source), (false, &e.target)] {
                if endpoint.node == n.id {
                    let port = &l.ports[&port_key(e, source)];
                    if matches!(port.side, Side::N | Side::S) {
                        width = width.max(2. * ((port.point.x - r.x).abs() + o.corner + 2.));
                    }
                }
            }
        }
        r.w = r.w.min(width);
    }
    reattach(scene, o, l, false);
}

// Spend only the missing width on titles. The larger face may change
// the endpoint on a slope, but the straight approach stays on its lane.
pub(super) fn grow(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) -> bool {
    let size = l.typography.caption_size();
    for n in &scene.nodes {
        let r = l.nodes.get_mut(&n.id).unwrap();
        let needed = typography::needed_width(n, r.h, size);
        if needed > r.w + 16. {
            return false;
        }
        if needed > r.w + 1e-6 {
            r.w = needed.ceil() + 1.;
        }
    }
    reattach(scene, o, l, true);
    labels::attach_edges(&mut l.labels, &l.routes);
    true
}

// A cylinder loses the space under its cap and at the lower corners.
// Reclaim the lost line height when the viewport still needs larger
// text. Side ports keep their original ordinate.
pub(super) fn cylinders(scene: &SceneGraph, o: &LayoutOptions, trial: &mut Layout) -> bool {
    let mut changed = false;
    for n in &scene.nodes {
        if n.shape != "database" {
            continue;
        }
        let r = trial.nodes.get_mut(&n.id).unwrap();
        let h = 3. * crate::shapes::CYLINDER_RY + labels::text_height(&labels::node_title(n)) + 8.;
        if h > r.h && h <= r.h + 12. {
            r.h = h;
            changed = true;
        }
    }
    if changed {
        reattach(scene, o, trial, true);
        labels::attach_edges(&mut trial.labels, &trial.routes);
    }
    changed
}

// Reserve a little extra room for responsive type on a face whose
// title already fills it. Keep the lateral frame fixed. Moving only
// one face at a time lets another short port rule out its own change.
// A tight title can cap the screen size of *all* text in the diagram.
// Expand only its face, staying inside the current frame. Recheck ports,
// route clearance and energy before trying another independent face.
pub(super) fn title_room(s: &mut Search) {
    let (scene, o) = (s.scene, s.o);
    for n in scene.nodes.iter().take(o.polish_steps) {
        let Some(c) = &s.best else {
            return;
        };
        let size = c.text(o);
        if size >= 9. {
            return;
        }
        let r = c.layout.nodes[&n.id];
        let aimed = (9.25 / size).min(1.24) * c.layout.typography.caption_size();
        let wanted = typography::needed_width(n, r.h, aimed).ceil() + 4.;
        let available = 2. * (r.x - c.frame.left()).min(c.frame.right() - r.x) - EXPORT_PADDING.0;
        let w = (r.w + 14.).min(wanted).min(available);
        if w < r.w + 1. {
            continue;
        }
        let mut trial = c.layout.clone();
        trial.nodes.get_mut(&n.id).unwrap().w = w;
        reattach(scene, o, &mut trial, true);
        labels::attach_edges(&mut trial.labels, &trial.routes);
        s.offer(trial);
    }
}

fn reattach(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout, growing: bool) {
    for e in &scene.edges {
        for (source, ep) in [(true, &e.source), (false, &e.target)] {
            let key = port_key(e, source);
            let p = l.ports.get_mut(&key).unwrap();
            let r = l.nodes[&ep.node];
            let t = if matches!(p.side, Side::N | Side::S) {
                p.point.x - r.left()
            } else {
                p.point.y - r.top()
            };
            let old = p.stub;
            *p = PortPlacement::at(scene.node(&ep.node).unwrap(), r, p.side, t, &key, o);
            let pts = &mut l.routes.get_mut(&e.id).unwrap().points;
            let ix = if source { 0 } else { pts.len() - 1 };
            pts[ix] = p.point;
            let stub = if source { 1 } else { pts.len() - 2 };
            if growing && pts[stub].distance(old) < 1e-6 {
                pts[stub] = p.stub;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Clearance {
    Free,
    GuardFarSide,
    KeepStretch,
    OpenReturns,
    OpenCaptions,
}

pub(super) fn tighten(
    scene: &SceneGraph,
    o: &LayoutOptions,
    input: &Layout,
    width: bool,
    resize: bool,
    aligned: bool,
    loose: bool,
) -> Option<Layout> {
    compact(
        scene,
        o,
        input,
        width,
        resize,
        (aligned, loose),
        Clearance::Free,
    )
}

pub(super) fn compact(
    scene: &SceneGraph,
    o: &LayoutOptions,
    input: &Layout,
    width: bool,
    resize: bool,
    (aligned, loose): (bool, bool),
    mode: Clearance,
) -> Option<Layout> {
    let reserve = !matches!(mode, Clearance::Free | Clearance::GuardFarSide);
    let mut trial = input.clone();
    if resize {
        trim(scene, o, &mut trial);
    }
    // Work in coordinates where x always denotes the limiting dimension.
    let point = |p: Point| if width { p } else { Point::new(p.y, p.x) };
    let rect = |r: Rect| {
        if width {
            r
        } else {
            Rect::new(r.y, r.x, r.h, r.w)
        }
    };
    let mut limits = Limits {
        count: 2 + scene.nodes.len(),
        ..Limits::default()
    };
    for (i, n) in scene.nodes.iter().enumerate() {
        let r = rect(trial.nodes[&n.id]);
        if let Some(parent) = &n.parent {
            limits.pin(i + 2, scene.index(parent)? + 2);
        }
        if aligned {
            for j in 0..i {
                if (limits.bands[j].span.x - r.x).abs() < 1e-5 {
                    limits.pin(i + 2, j + 2);
                    break;
                }
            }
        }
        limits.rigid(NODE, i, r, i + 2);
    }
    let mut slots = Vec::new();
    let mut labels = vec![0; trial.labels.len()];
    for (k, e) in scene.edges.iter().enumerate() {
        let points = &mut trial.routes.get_mut(&e.id)?.points;
        *points = crate::routing::coalesced(points);
        if points.len() < 2 {
            return None;
        }
        let mut from = 2 + scene.index(&e.source.node)?;
        if reserve && e.source.node != e.target.node {
            // Compressing the direct span may make a return route
            // disproportionately long. Budget its current excess travel
            // before allowing the endpoints to move closer.
            let a = trial.nodes[&e.source.node].center();
            let b = trial.nodes[&e.target.node].center();
            let direct = a.manhattan_distance(b);
            let travel = a.manhattan_distance(points[0])
                + b.manhattan_distance(*points.last()?)
                + points.windows(2).map(|p| p[0].distance(p[1])).sum::<f64>();
            let needed = (travel - direct) / (energy::FREE_STRETCH - 1.);
            let to = 2 + scene.index(&e.target.node)?;
            let (low, high) = if point(a).x < point(b).x {
                (from, to)
            } else {
                (to, from)
            };
            let slack = direct - needed;
            if matches!(mode, Clearance::OpenCaptions | Clearance::OpenReturns)
                && slack < 0.
                && (point(a).x - point(b).x).abs() > 1.
            {
                limits.arcs.push((low, high, slack - 1.));
            } else {
                limits.gap(low, high, slack);
            }
        }
        slots.push(from);
        for j in 1..points.len() {
            let first = j == 1;
            let last = j + 1 == points.len();
            let to = if last {
                2 + scene.index(&e.target.node)?
            } else {
                limits.variable()
            };
            slots.push(to);
            let a = point(points[j - 1]);
            let b = point(points[j]);
            let span = crate::spatial::span(a, b);
            let cross = span.w < 1e-6;
            let (left, right) = if a.x < b.x { (from, to) } else { (to, from) };
            if cross {
                limits.pin(from, to);
            } else {
                let run = if first && last {
                    if loose { 64. } else { 48. }
                } else if first || last {
                    o.stub + if loose { 16. } else { 12. }
                } else if loose {
                    26.
                } else {
                    22.
                };
                limits.gap(left, right, span.w - run);
            }
            limits.bands.push(Band {
                kind: WIRE,
                owner: k,
                span,
                left,
                right,
            });
            for (i, p) in trial.labels.iter().enumerate() {
                if p.feature != e.id || labels[i] != 0 || cross == (p.horizontal == width) {
                    continue;
                }
                let anchor = point(p.anchor);
                if !span.inflate(1e-4).contains(anchor) {
                    continue;
                }
                let r = rect(p.bounds);
                let z = if cross {
                    left
                } else {
                    if reserve && p.knockout && first && last {
                        limits.pin(left, right);
                    }
                    let var = limits.variable();
                    let inset = if p.knockout {
                        r.w / 2. + 16.
                    } else {
                        (r.w / 2. - if loose { 4. } else { 12. }).max(17.)
                    };
                    limits.gap(left, var, anchor.x - span.left() - inset);
                    limits.gap(var, right, span.right() - anchor.x - inset);
                    var
                };
                // A competing line just beyond the words can look like
                // their attachment. Keep the same open interval the
                // caption scorer tests on the far side of the anchor.
                let r = if mode == Clearance::GuardFarSide && cross && !p.knockout && !p.callout {
                    let [a, b] = labels::far_side(p.anchor, p.bounds.center());
                    r.union(rect(crate::spatial::span(a, b)))
                } else {
                    r
                };
                limits.rigid(LABEL, k, r, z);
                if !p.knockout {
                    limits.rigid(LABEL, k, Rect::new(anchor.x, anchor.y, 10., 10.), z);
                }
                labels[i] = z;
            }
            from = to;
        }
    }
    let mut shifts = limits.solve(
        loose,
        mode == Clearance::OpenCaptions,
        o.stub.max(2. * o.lane_spacing),
    )?;
    let delta = |i: usize| point(Point::new(shifts[i], 0.));
    let translate = |p: &mut Point, d: Point| *p = p.offset(d.x, d.y);
    for (i, n) in scene.nodes.iter().enumerate() {
        let r = trial.nodes.get_mut(&n.id)?;
        let d = delta(i + 2);
        r.x += d.x;
        r.y += d.y;
    }
    let mut slots = slots.into_iter();
    for e in &scene.edges {
        let p = &mut trial.routes.get_mut(&e.id)?.points;
        for q in &mut *p {
            translate(q, delta(slots.next()?));
        }
        for (source, ep) in [(true, &e.source), (false, &e.target)] {
            let d = delta(2 + scene.index(&ep.node)?);
            let port = trial.ports.get_mut(&port_key(e, source))?;
            translate(&mut port.point, d);
            translate(&mut port.stub, d);
            let i = if source { 1 } else { p.len() - 1 };
            if p[i].distance(port.stub) > 1e-6 && p[i - 1].distance(port.stub) > 1e-6 {
                p.insert(i, port.stub);
            }
        }
    }
    for (p, &v) in trial.labels.iter_mut().zip(&labels) {
        if v == 0 {
            return None;
        }
        let d = delta(v);
        p.bounds.x += d.x;
        p.bounds.y += d.y;
        translate(&mut p.anchor, d);
    }
    crate::labels::attach_edges(&mut trial.labels, &trial.routes);
    // The width is now optimal for this arrangement. Slide each mobile
    // caption toward the arc midpoint within its residual feasible range.
    // The anchor travels with the words, including on reversed segments.
    for (p, v) in trial.labels.iter_mut().zip(labels) {
        if p.horizontal != width || p.callout {
            continue;
        }
        let path = &trial.routes[&p.feature].points;
        let mid = point(crate::render::at_arc(path, 0.5));
        let anchor = point(p.anchor);
        if (mid.y - anchor.y).abs() > 1e-5 {
            continue;
        }
        let mut d = shifts[v] + mid.x - anchor.x;
        for &(a, b, c) in &limits.arcs {
            if v == a {
                d = d.min(shifts[b] + c);
            }
            if v == b {
                d = d.max(shifts[a] - c);
            }
        }
        let movement = point(Point::new(d - shifts[v], 0.));
        p.bounds.x += movement.x;
        p.bounds.y += movement.y;
        translate(&mut p.anchor, movement);
        shifts[v] = d;
    }
    crate::labels::attach_edges(&mut trial.labels, &trial.routes);
    Some(trial)
}
