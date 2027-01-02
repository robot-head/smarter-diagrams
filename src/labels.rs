//! Spatially indexed label candidates, bounded exact conflict selection and safe SDF polish.
use crate::collections::{OrderedMap, OrderedSet, StableSort};
use crate::math::{cos, sin};
use crate::spatial::{Indexed, RectIndex};
use crate::{
    Error,
    layout::*,
    model::*,
    solver::{self, Dual},
};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabelPlacement {
    pub feature: String,
    pub text: String,
    pub bounds: Rect,
    pub anchor: Point,
    pub knockout: bool,
    pub callout: bool,
    /// Use an orthogonal leader for a retained interactive caption.
    #[serde(default)]
    pub orthogonal_leader: bool,
    pub horizontal: bool,
    pub slide: f64,
}
#[derive(Clone)]
struct Candidate {
    label: LabelPlacement,
    cost: f64,
}

pub(crate) const INLINE_CLEARANCE: f64 = 3.;
// Dot radius (2.7), half the adjacent stroke and a pixel between.
pub(crate) const MARK_CLEARANCE: f64 = 5.;

fn clearance(label: &LabelPlacement) -> Rect {
    label.bounds.inflate(if label.knockout && !label.callout {
        INLINE_CLEARANCE
    } else {
        2.
    })
}
// The painted background extends four pixels past the measured caption.
// Keep it clear of box borders, including when a drag retains a badge.
fn node_clearance(label: &LabelPlacement, scene: &SceneGraph) -> Rect {
    if (label.knockout && !label.callout)
        || scene.flows.iter().any(|f| f.edges.contains(&label.feature))
    {
        label.bounds.inflate(8.)
    } else {
        clearance(label)
    }
}
pub(crate) fn box_to_point_dist(b: Rect, p: Point) -> f64 {
    let dx = (b.left() - p.x).max(p.x - b.right()).max(0.);
    let dy = (b.top() - p.y).max(p.y - b.bottom()).max(0.);
    dx.hypot(dy)
}
/// Split a record or UML class row (`name: Type` or `+method(x: T): R`)
/// into its left identifier/signature and right type annotation.
pub(crate) fn split_record_row(raw: &str) -> (&str, Option<&str>) {
    let mut depth = 0i32;
    for (idx, ch) in raw.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = (depth - 1).max(0),
            ':' if depth == 0 => {
                let left = raw[..idx].trim();
                let right = raw[idx + 1..].trim();
                if !right.is_empty() {
                    return (left, Some(right));
                }
            }
            _ => {}
        }
    }
    (raw.trim(), None)
}
/// Approximate painted title box of a leaf node (centred in its silhouette).
fn node_title_rect(node: &Node, r: Rect) -> Rect {
    if let Some(code) = crate::highlight::measure(&node.label, &node.shape) {
        if code.title.is_empty() {
            return Rect::new(r.x, r.top() + code.outer_y, 0., 0.);
        }
        return Rect::new(
            r.x + crate::shapes::title_gutter(&node.shape) / 2.,
            r.top() + code.outer_y + code.title_h / 2.,
            (text_width(&code.title) * 16. / 15.).min(r.w),
            code.title_h.min(r.h),
        );
    }
    let title = node_title(node);
    if crate::layout::is_class_shape(&node.shape) {
        let header_h = crate::layout::class_header_height(node);
        let stereo_off = if node
            .attrs
            .get("stereotype")
            .is_some_and(|v| !crate::model::unquote(v.text.trim()).trim().is_empty())
        {
            8.
        } else {
            0.
        };
        return Rect::new(
            r.x,
            r.top() + header_h / 2. + stereo_off,
            (text_width(&title) * 16. / 15.).min(r.w),
            text_height(&title).min(header_h),
        );
    }
    Rect::new(
        r.x + crate::shapes::title_gutter(&node.shape) / 2.,
        r.y,
        (text_width(&title) * 16. / 15.).min(r.w),
        text_height(&title).min(r.h),
    )
}
pub(crate) fn toward_caption(label: &LabelPlacement, extra_clearance: bool) -> Point {
    // The visible words are inset in the clearance box. Stop short of
    // their ink, including when the attachment moves during a drag.
    let mut r = label.bounds;
    if label.callout {
        r = r.inflate(2.);
    } else if label.horizontal && extra_clearance {
        r.h += 4.;
    } else if !label.horizontal {
        r.w -= 2. * (CAPTION_PADDING - if extra_clearance { 5. } else { 3. });
    }
    let dx = label.anchor.x - r.x;
    let dy = label.anchor.y - r.y;
    let t = (r.w / 2. / dx.abs().max(1e-9))
        .min(r.h / 2. / dy.abs().max(1e-9))
        .min(1.);
    Point::new(r.x + dx * t, r.y + dy * t)
}
/// The leader's endpoint span. Use [`leader_path`] for its rendered segments.
pub fn leader(label: &LabelPlacement) -> Option<(Point, Point)> {
    let mut buf = [Point::default(); 3];
    let path = leader_vertices(label, &mut buf);
    Some((*path.first()?, *path.last()?))
}
/// Actual leader vertices; collision checks and SVG emission share this path.
pub fn leader_path(label: &LabelPlacement) -> Vec<Point> {
    let mut points = [Point::default(); 3];
    leader_vertices(label, &mut points).to_vec()
}

// A leader has at most one bend. Keep the candidate paths on the stack
// while testing hundreds of possible positions for one label.
fn leader_vertices<'a>(label: &LabelPlacement, path: &'a mut [Point; 3]) -> &'a [Point] {
    if !label.callout {
        return &[];
    }
    path[0] = label.anchor;
    if !label.orthogonal_leader {
        path[1] = toward_caption(label, false);
        return &path[..2];
    }
    let r = label.bounds.inflate(2.);
    let a = label.anchor;
    if r.contains(a) {
        return &[];
    }
    // Strict interior tests: an anchor lying exactly on an inflated face must
    // never route its bend through the caption body.
    let in_x = a.x > r.left() + 1e-3 && a.x < r.right() - 1e-3;
    let in_y = a.y > r.top() + 1e-3 && a.y < r.bottom() - 1e-3;
    let face_y = if a.y < r.y { r.top() } else { r.bottom() };
    let face_x = if a.x < r.x { r.left() } else { r.right() };
    let body = label.bounds.inflate(-1.);
    let clips = |p: Point, q: Point| p.distance(q) > 1e-9 && segment_hits(p, q, body);
    let mut attempt = |bend: Option<Point>, end: Point| {
        let mut n = 1;
        for next in bend.into_iter().chain([end]) {
            if path[n - 1].distance(next) >= 1e-7 {
                path[n] = next;
                n += 1;
            }
        }
        // Both the painted elbow and the measured chord must clear the ink.
        if n == 3 && (r.contains(path[1]) || clips(a, path[1]) || clips(path[1], path[2])) {
            return None;
        }
        if n > 1 && clips(a, path[n - 1]) {
            return None;
        }
        Some(n)
    };
    let chosen = if in_x && !in_y {
        // Clean vertical stem onto the facing horizontal face.
        let x = if r.w > 8. {
            a.x.clamp(r.left() + 4., r.right() - 4.)
        } else {
            r.x
        };
        attempt(None, Point::new(x, face_y))
    } else if in_y && !in_x {
        // Clean horizontal stem onto the facing vertical face.
        let y = if r.h > 8. {
            a.y.clamp(r.top() + 4., r.bottom() - 4.)
        } else {
            r.y
        };
        attempt(None, Point::new(face_x, y))
    } else {
        // A corner may allow either elbow. Preserve the preferred order.
        [label.horizontal, !label.horizontal]
            .into_iter()
            .find_map(|horizontal| {
                if horizontal {
                    attempt(Some(Point::new(a.x, r.y)), Point::new(face_x, r.y))
                } else {
                    attempt(Some(Point::new(r.x, a.y)), Point::new(r.x, face_y))
                }
            })
    };
    if let Some(n) = chosen {
        return &path[..n];
    }
    // Fall back to the boundary along the ray to the caption center.
    path[1] = toward_caption(label, false);
    &path[..2]
}
/// Every segment that may paint or be measured for a callout: the rendered
/// leader path plus its first-to-last chord, which browser checks also test.
fn leader_spans(path: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    path.windows(2)
        .map(|p| (p[0], p[1]))
        .chain((path.len() > 2).then(|| (path[0], path[path.len() - 1])))
}
pub(crate) fn segment_hits(a: Point, b: Point, r: Rect) -> bool {
    let mut lo: f64 = 0.;
    let mut hi: f64 = 1.;
    for (start, delta, min, max) in [
        (a.x, b.x - a.x, r.left() + 1e-6, r.right() - 1e-6),
        (a.y, b.y - a.y, r.top() + 1e-6, r.bottom() - 1e-6),
    ] {
        if delta.abs() < 1e-9 {
            if start < min || start > max {
                return false;
            }
        } else {
            let x = (min - start) / delta;
            let y = (max - start) / delta;
            lo = lo.max(x.min(y));
            hi = hi.min(x.max(y));
        }
    }
    lo <= hi
}
pub(crate) fn segments_intersect(a: Point, b: Point, c: Point, d: Point) -> bool {
    let cross =
        |o: Point, u: Point, v: Point| (u.x - o.x) * (v.y - o.y) - (u.y - o.y) * (v.x - o.x);
    if a.x.max(b.x) + 1e-6 < c.x.min(d.x)
        || c.x.max(d.x) + 1e-6 < a.x.min(b.x)
        || a.y.max(b.y) + 1e-6 < c.y.min(d.y)
        || c.y.max(d.y) + 1e-6 < a.y.min(b.y)
    {
        return false;
    }
    let d1 = cross(a, b, c);
    let d2 = cross(a, b, d);
    let d3 = cross(c, d, a);
    let d4 = cross(c, d, b);
    ((d1 <= 1e-6 && d2 >= -1e-6) || (d1 >= -1e-6 && d2 <= 1e-6))
        && ((d3 <= 1e-6 && d4 >= -1e-6) || (d3 >= -1e-6 && d4 <= 1e-6))
}
fn footprint(label: &LabelPlacement) -> Rect {
    footprint_for_path(
        clearance(label),
        leader_vertices(label, &mut [Point::default(); 3]),
    )
}
fn footprint_for_path(r: Rect, path: &[Point]) -> Rect {
    path.iter()
        .fold(r, |r, p| r.union(Rect::new(p.x, p.y, 2., 2.)))
}
fn conflict(a: &LabelPlacement, b: &LabelPlacement) -> bool {
    if clearance(a).intersects(clearance(b)) {
        return true;
    }
    if !a.callout && !b.callout {
        return false;
    }
    let mut a_path = [Point::default(); 3];
    let mut b_path = [Point::default(); 3];
    let pa = leader_vertices(a, &mut a_path);
    let pb = leader_vertices(b, &mut b_path);
    if leader_spans(pa).any(|(p, q)| segment_hits(p, q, clearance(b)))
        || leader_spans(pb).any(|(p, q)| segment_hits(p, q, clearance(a)))
    {
        return true;
    }
    // Chords only need to clear text. Two painted leaders must not cross.
    a.anchor.distance(b.anchor) > 1e-3
        && pa.windows(2).any(|p| {
            pb.windows(2)
                .any(|q| segments_intersect(p[0], p[1], q[0], q[1]))
        })
}
// The candidate list may be much larger than the diagram. Build the
// geometry indexes once, then apply the exact predicates only to hits.
// Index complete routes so a bent line still incurs just one penalty.
struct CaptionIndex<'a> {
    bodies: RectIndex,
    headers: Vec<Option<Rect>>,
    ports: RectIndex,
    routes: Vec<&'a Route>,
    wires: RectIndex,
}

fn path_bounds(points: &[Point]) -> Rect {
    points
        .windows(2)
        .map(|p| crate::spatial::span(p[0], p[1]))
        .reduce(Rect::union)
        .unwrap_or_default()
}

impl<'a> CaptionIndex<'a> {
    fn new(scene: &SceneGraph, l: &'a Layout) -> Self {
        let mut headers = Vec::with_capacity(scene.nodes.len());
        let bodies = RectIndex::bulk_load(
            scene
                .nodes
                .iter()
                .enumerate()
                .map(|(id, n)| {
                    let bounds = l.nodes[&n.id];
                    headers.push(container_header_rect_with_ports(n, bounds, &l.ports));
                    Indexed { id, bounds }
                })
                .collect(),
        );
        let ports = RectIndex::bulk_load(
            l.ports
                .values()
                .enumerate()
                .map(|(id, p)| Indexed {
                    id,
                    // A reservation for a link to another layer has no local
                    // route yet. Keep its approach free as far as the stub.
                    bounds: if p.key.contains("#@") {
                        crate::spatial::span(p.point, p.stub)
                    } else {
                        Rect::new(p.point.x, p.point.y, 0., 0.)
                    },
                })
                .collect(),
        );
        let routes: Vec<_> = l.routes.values().collect();
        let wires = RectIndex::bulk_load(
            routes
                .iter()
                .enumerate()
                .map(|(id, route)| Indexed {
                    id,
                    bounds: path_bounds(&route.points),
                })
                .collect(),
        );
        Self {
            bodies,
            headers,
            ports,
            routes,
            wires,
        }
    }

    fn nearby(&self, r: Rect) -> impl Iterator<Item = &'a Route> + '_ {
        self.wires
            .hits(r.inflate(2e-6))
            .map(|hit| self.routes[hit.id])
    }

    fn clear_of_routes(&self, r: Rect, port_box: f64, covered: Option<&str>) -> bool {
        if port_box > 0.
            && self
                .ports
                .hits(r.inflate(port_box * 0.5))
                .any(|p| r.intersects(p.bounds.inflate(port_box * 0.5)))
        {
            return false;
        }
        for route in self.nearby(r) {
            if covered == Some(route.edge.as_str()) {
                continue;
            }
            if route.points.windows(2).any(|s| r.blocks(s[0], s[1])) {
                return false;
            }
        }

        true
    }

    fn intervening(&self, feature: &str, path: &[Point]) -> usize {
        self.nearby(path_bounds(path))
            .filter(|route| intervenes(route, feature, path))
            .count()
    }
}

/// Reuse the same hard checks for retained, saved and freshly chosen
/// captions. In particular, a clear body alone says nothing about a
/// leader passing through an unrelated shape.
pub(crate) fn placements_clear(scene: &SceneGraph, layout: &Layout) -> bool {
    if layout.labels.is_empty() {
        return true;
    }
    let index = CaptionIndex::new(scene, layout);
    for (i, label) in layout.labels.iter().enumerate() {
        let (ignore, crossed) = feature_scopes(scene, &label.feature);
        if !clear_in_scope(label, (&ignore, &crossed), scene, &index, 0.)
            || layout.labels[i + 1..]
                .iter()
                .any(|other| conflict(label, other))
        {
            return false;
        }
    }
    true
}

/// Search the longest straight run from its midpoint toward either end.
/// Move the attachment mark with the lettering. A clear rectangle alone
/// is insufficient when the far side is closer to another arrow.
pub(crate) fn beside_run(
    scene: &SceneGraph,
    l: &Layout,
    p: &LabelPlacement,
    outward: Option<f64>,
) -> Option<LabelPlacement> {
    let route = &l.routes.get(&p.feature)?.points;
    let points = crate::routing::coalesced(route);
    let length = |s: &[Point]| s[0].distance(s[1]);
    let run = points
        .windows(2)
        .max_by(|a, b| length(a).total_cmp(&length(b)))?;
    let (a, b) = (run[0], run[1]);
    let horizontal = (a.y - b.y).abs() < 1e-6;
    if !horizontal && (a.x - b.x).abs() > 1e-6 {
        return None;
    }
    let node = l.nodes[&scene.edge(&p.feature)?.source.node];
    let positive = if horizontal {
        a.y > node.y + 1e-6
    } else {
        a.x > node.x + 1e-6
    };
    let side = outward.unwrap_or(if positive { 1. } else { -1. });
    let mut candidate = p.clone();
    candidate.callout = false;
    candidate.knockout = false;
    candidate.orthogonal_leader = false;
    candidate.horizontal = horizontal;
    let index = CaptionIndex::new(scene, l);
    let (ignore, crossed) = feature_scopes(scene, &p.feature);
    let shift = 6. + 0.5 * if horizontal { p.bounds.h } else { p.bounds.w };
    let span = length(run);
    let steps = (span * 0.25).ceil().clamp(1., 48.) as usize;
    for j in 0..steps {
        let d = 0.5 * j as f64 / steps as f64;
        // Allow for the rounded corners, the dot and the arrow head.
        if d > 0.4 || span * (0.5 - d) < 12. {
            break;
        }
        for t in [0.5 - d, 0.5 + d] {
            let mark = Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            candidate.anchor = mark;
            for sign in [side, -side] {
                candidate.bounds.x = mark.x + if horizontal { 0. } else { sign * shift };
                candidate.bounds.y = mark.y + if horizontal { sign * shift } else { 0. };
                if !detached(l, &candidate)
                    && !interrupted(l, &candidate)
                    && clear_in_scope(&candidate, (&ignore, &crossed), scene, &index, 0.)
                    && !l
                        .labels
                        .iter()
                        .any(|q| q.feature != p.feature && conflict(&candidate, q))
                {
                    attach(&mut candidate, route);
                    return Some(candidate);
                }
                if outward.is_some() {
                    break;
                }
            }
            if j == 0 {
                break;
            }
        }
    }
    None
}

// Use the midpoint of the whole visible edge. The two explicit port
// stubs are part of the same straight run. Keep a little more space
// to the next line than the six pixels to the caption's own shaft.
pub(crate) fn place_beside(l: &mut Layout, edge: &Edge, side: f64, column: Option<f64>) -> bool {
    let Some(p) = l.labels.iter_mut().find(|p| p.feature == edge.id) else {
        return true;
    };
    let points = crate::routing::coalesced(&l.routes[&edge.id].points);
    let [a, b] = points.as_slice() else {
        return false;
    };
    p.anchor = Point::new((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
    p.horizontal = (a.y - b.y).abs() < 1e-6;
    p.slide = 0.5;
    if let Some(x) = column {
        if !p.horizontal || (b.x - a.x).abs() < 1e-6 {
            return false;
        }
        p.slide = (x - a.x) / (b.x - a.x);
        if !(0.0..=1.0).contains(&p.slide) {
            return false;
        }
        p.anchor.x = x;
    }
    p.bounds.x = p.anchor.x;
    p.bounds.y = p.anchor.y;
    if p.horizontal {
        p.bounds.y += side * (p.bounds.h * 0.5 + 6.);
    } else {
        p.bounds.x += side * (p.bounds.w * 0.5 + 6.);
    }
    p.callout = false;
    p.orthogonal_leader = false;
    p.knockout = false;
    let keep = p.bounds.inflate(8.);
    l.routes
        .values()
        .all(|r| r.edge == edge.id || !r.points.windows(2).any(|s| keep.blocks(s[0], s[1])))
}

/// Store the true arc fraction, including when a pointer frame retained
/// the previous caption or a final lane adjustment moved its segment.
fn attach(label: &mut LabelPlacement, points: &[Point]) {
    let mut total = 0.;
    let mut best = f64::INFINITY;
    let mut offset = 0.;
    let target = label.anchor;
    for pair in points.windows(2) {
        let [a, b] = [pair[0], pair[1]];
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let length = a.distance(b);
        if length < 1e-9 {
            continue;
        }
        let t = (((target.x - a.x) * dx + (target.y - a.y) * dy) / (length * length)).clamp(0., 1.);
        let point = a.offset(t * dx, t * dy);
        let distance = point.distance(target);
        if distance < best {
            best = distance;
            offset = total + t * length;
            label.anchor = point;
        }
        total += length;
    }
    if total > 0. {
        label.slide = (offset / total).clamp(0., 1.);
    }
}
pub(crate) fn attach_edges(labels: &mut [LabelPlacement], routes: &OrderedMap<String, Route>) {
    for label in labels {
        if let Some(route) = routes.get(&label.feature) {
            attach(label, &route.points);
        }
    }
}
fn feature_scopes<'a>(scene: &'a SceneGraph, feature: &str) -> (Vec<&'a str>, Vec<&'a str>) {
    let Some(edge) = scene.edge(feature) else {
        let node = feature.rsplit_once('#').map_or(feature, |(node, _)| node);
        return (parent_ids(scene, node).collect(), Vec::new());
    };
    // The common containers are exactly the shared suffix of the two
    // parent chains. Everything below that suffix is a crossed boundary.
    let mut a: Vec<_> = parent_ids(scene, &edge.source.node).collect();
    let mut b: Vec<_> = parent_ids(scene, &edge.target.node).collect();
    let mut common = Vec::new();
    while let (Some(&u), Some(&v)) = (a.last(), b.last()) {
        if u != v {
            break;
        }
        common.push(u);
        a.pop();
        b.pop();
    }
    a.extend(b);
    a.retain(|&id| id != edge.source.node && id != edge.target.node);
    (common, a)
}
pub(crate) const CAPTION_PADDING: f64 = 8.;
pub(crate) fn caption_width(scene: &SceneGraph, id: &str, text: &str, size: f64) -> f64 {
    // A spare name has no line behind it or inline background to pad.
    // text_width already measures the ink conservatively.
    if scene.strata.is_empty() && unused_port(scene, id) {
        return text_width(text);
    }
    let scale = if scene.node(id).is_some() {
        16. / 15.
    } else {
        1.
    };
    let w = text_width(text);
    let ordinary = w * scale + 2. * CAPTION_PADDING;
    if size > 16. {
        ordinary.max(w * size / 15. + 4.)
    } else {
        ordinary
    }
}
#[derive(Clone)]
struct Feature<'a> {
    id: String,
    width: f64,
    text: String,
    route: Vec<Point>,
    ignore: Vec<&'a str>,
    crossed: Vec<&'a str>,
    slot: Option<String>,
    slide: Option<f64>,
    position: Option<Point>,
}
pub fn place(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
) -> Result<Vec<LabelPlacement>, Error> {
    place_inner(scene, o, l, None, false)
}
pub(crate) fn place_with_fallback(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
) -> Result<Vec<LabelPlacement>, Error> {
    place_inner(scene, o, l, None, true)
}
pub(crate) fn place_with_prior(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    prior: Option<&Layout>,
) -> Result<Vec<LabelPlacement>, Error> {
    match place_inner(scene, o, l, prior, false) {
        Ok(labels) => Ok(labels),
        Err(_) if prior.is_some() => place_inner(scene, o, l, prior, true),
        Err(err) => Err(err),
    }
}
fn prune_feature_candidates(valid: Vec<Candidate>) -> Vec<Candidate> {
    const MAX_PRUNED: usize = 28;
    if valid.len() <= MAX_PRUNED {
        return valid;
    }
    let mut non_callouts: Vec<Candidate> = Vec::new();
    let mut callouts: Vec<Candidate> = Vec::new();

    // 1. Up to 16 non-callout Tier 1/Tier 2 candidates across distinct quadrants / segment positions.
    for c in valid.iter().filter(|c| !c.label.callout) {
        let dx = c.label.bounds.center().x - c.label.anchor.x;
        let dy = c.label.bounds.center().y - c.label.anchor.y;
        let quad = (dx >= 0., dy >= 0.);
        let slide_bucket = (c.label.slide * 4.).round() as i32;
        let too_close = non_callouts.iter().any(|k| {
            let k_dx = k.label.bounds.center().x - k.label.anchor.x;
            let k_dy = k.label.bounds.center().y - k.label.anchor.y;
            let k_quad = (k_dx >= 0., k_dy >= 0.);
            let k_slide = (k.label.slide * 4.).round() as i32;
            (k.label.knockout == c.label.knockout && k_quad == quad && k_slide == slide_bucket)
                || k.label.bounds.center().distance(c.label.bounds.center()) < 12.
        });
        if !too_close {
            non_callouts.push(c.clone());
            if non_callouts.len() >= 16 {
                break;
            }
        }
    }
    if non_callouts.len() < 16 {
        for c in valid.iter().filter(|c| !c.label.callout) {
            if non_callouts.len() >= 16 {
                break;
            }
            if !non_callouts
                .iter()
                .any(|k| k.label.bounds == c.label.bounds)
            {
                non_callouts.push(c.clone());
            }
        }
    }

    // 2. Up to 12 callout candidates across distinct directions.
    let mut seen_sectors = OrderedSet::new();
    for c in valid.iter().filter(|c| c.label.callout) {
        let dx = c.label.bounds.center().x - c.label.anchor.x;
        let dy = c.label.bounds.center().y - c.label.anchor.y;
        let angle = crate::math::atan2(dy, dx);
        let sector =
            (((angle / std::f64::consts::TAU).rem_euclid(1.0) * 12.0).round() as usize) % 12;
        if seen_sectors.insert(sector) {
            callouts.push(c.clone());
            if callouts.len() >= 12 {
                break;
            }
        }
    }
    if callouts.len() < 12 {
        for c in valid.iter().filter(|c| c.label.callout) {
            if callouts.len() >= 12 {
                break;
            }
            if !callouts.iter().any(|k| k.label.bounds == c.label.bounds) {
                callouts.push(c.clone());
            }
        }
    }

    let mut result = non_callouts;
    result.extend(callouts);
    if result.len() < MAX_PRUNED {
        for c in valid {
            if result.len() >= MAX_PRUNED {
                break;
            }
            if !result.iter().any(|k| k.label.bounds == c.label.bounds) {
                result.push(c);
            }
        }
    }
    result.stable_sort_by(|a, b| a.cost.total_cmp(&b.cost));
    result
}
/// Leave this much shaft beyond a named port's stub before forking.
/// A branch caption can then occupy its own distinct straight run.
pub(crate) fn port_caption_run(
    scene: &SceneGraph,
    end: &Endpoint,
    o: &LayoutOptions,
    horizontal: bool,
) -> f64 {
    if let Some(id) = &end.port
        && let Some(node) = scene.node(&end.node)
        && let Some(port) = node.ports.get(id)
        && needs_port_label(scene, node, port)
    {
        let size = if horizontal {
            text_width(&port.label)
        } else {
            text_height(&port.label)
        };
        return size + 2. * o.margin;
    }
    0.
}

fn needs_port_label(scene: &SceneGraph, node: &Node, port: &Port) -> bool {
    if port.label.is_empty() {
        return false;
    }
    if crate::layout::is_record_shape(&node.shape)
        && matches!(port.constraint, PortConstraint::FixedPos { .. })
    {
        return false;
    }
    // Suppress a duplicate caption only while every use repeats it.
    // A projected view can remove the last such use.
    let mut used = false;
    for edge in &scene.edges {
        if uses_port(edge, &node.id, &port.id) {
            if edge.label.trim() != port.label.trim() {
                return true;
            }
            used = true;
        }
    }
    !used
}

// The drag API writes canvas coordinates in pixels. Explicit grid units
// scale with the drawing just like pins, and each axis has its own unit.
pub(crate) fn manual_center(ann: Option<&Annotation>, grid: f64) -> Result<Option<Point>, Error> {
    let Some(a) = ann.filter(|a| a.attrs.contains_key("x") || a.attrs.contains_key("y")) else {
        return Ok(None);
    };
    let coordinate = |key: &str| {
        a.attrs
            .get(key)
            .and_then(|v| {
                let n = number(&v.text)?;
                Some(if v.text.trim_end().ends_with('g') {
                    n * grid
                } else {
                    n
                })
            })
            .filter(|v| v.is_finite())
            .ok_or_else(|| Error::Layout("manual labels require finite x and y".into()))
    };
    Ok(Some(Point::new(coordinate("x")?, coordinate("y")?)))
}

pub(crate) fn captions_match(scene: &SceneGraph, l: &Layout, o: &LayoutOptions) -> bool {
    for label in &l.labels {
        if (caption_width(
            scene,
            &label.feature,
            &label.text,
            l.typography.caption_size(),
        ) - label.bounds.w)
            .abs()
            > 1e-5
            || (text_height(&label.text) - label.bounds.h).abs() > 1e-5
            || !(0. ..=1.).contains(&label.slide)
            || l.routes.get(&label.feature).is_some_and(|route| {
                crate::render::at_arc(&route.points, label.slide).distance(label.anchor) > 1e-5
            })
        {
            return false;
        }
    }
    // Consume each feature at most once. Extra, duplicated and missing
    // captions all invalidate cached geometry.
    let mut remaining: Vec<_> = l
        .labels
        .iter()
        .map(|p| (p.feature.as_str(), Some(p)))
        .collect();
    remaining.stable_sort_by_key(|p| p.0);
    let mut matches = |name: &str, text: &str, center: Option<Point>| {
        remaining
            .binary_search_by(|p| p.0.cmp(name))
            .is_ok_and(|i| {
                remaining[i].1.take().is_some_and(|p| {
                    p.text == text && center.is_none_or(|c| p.bounds.center().distance(c) <= 1e-5)
                })
            })
    };
    for e in &scene.edges {
        let text = l.typography.connection_text(scene, e);
        if text.is_empty() {
            continue;
        }
        let anns = effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref());
        let Ok(center) = manual_center(anns.iter().find(|a| a.name == "label"), o.grid) else {
            return false;
        };
        if !matches(&e.id, &text, center) {
            return false;
        }
    }
    for n in &scene.nodes {
        if n.shape == "sql_table" && !matches(&n.id, &node_title(n), None) {
            return false;
        }
        for port in n.ports.values() {
            if needs_port_label(scene, n, port)
                && !matches(&format!("{}#{}", n.id, port.id), &port.label, None)
            {
                return false;
            }
        }
    }
    remaining.iter().all(|(_, text)| text.is_none())
}

fn place_inner(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    prior: Option<&Layout>,
    allow_remote_fallback: bool,
) -> Result<Vec<LabelPlacement>, Error> {
    let travel = prior
        .map(|p| {
            l.nodes
                .iter()
                .filter_map(|(id, r)| p.nodes.get(id).map(|old| r.center().distance(old.center())))
                .fold(0., f64::max)
        })
        .unwrap_or(0.);
    let mut features = Vec::new();
    for e in &scene.edges {
        let text = l.typography.connection_text(scene, e);
        if text.is_empty() {
            continue;
        }
        let (ignore, crossed) = feature_scopes(scene, &e.id);
        let anns = effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref());
        let ann = anns.iter().find(|a| a.name == "label");
        features.push(Feature {
            width: caption_width(scene, &e.id, &text, l.typography.caption_size()),
            id: e.id.clone(),
            text,
            route: crate::routing::coalesced(&l.routes[&e.id].points),
            ignore,
            crossed,
            slot: ann
                .and_then(|a| a.attrs.get("slot"))
                .map(|v| v.text.clone()),
            slide: ann.and_then(|a| value(&a.attrs, "slide")),
            position: manual_center(ann, o.grid)?,
        });
    }
    for node in &scene.nodes {
        if node.shape == "sql_table" {
            let r = l.nodes[&node.id];
            let ignore = parent_ids(scene, &node.id).collect();
            features.push(Feature {
                width: caption_width(scene, &node.id, &node_title(node), 15.),
                id: node.id.clone(),
                text: node_title(node),
                route: vec![
                    Point::new(r.left(), r.top()),
                    Point::new(r.right(), r.top()),
                ],
                ignore,
                crossed: Vec::new(),
                slot: Some("above".into()),
                slide: None,
                position: None,
            });
        }
        for port in node.ports.values() {
            if !needs_port_label(scene, node, port) {
                continue;
            }
            let key = format!("{}#{}", node.id, port.id);
            if let Some(p) = l.ports.get(&key) {
                let ignore = parent_ids(scene, &node.id).collect();
                features.push(Feature {
                    width: caption_width(scene, &key, &port.label, 15.),
                    id: key,
                    text: port.label.clone(),
                    route: vec![p.point, p.stub],
                    ignore,
                    crossed: Vec::new(),
                    slot: None,
                    slide: None,
                    position: None,
                });
            }
        }
    }
    for f in &features {
        if f.slide
            .is_some_and(|t| !t.is_finite() || !(0. ..=1.).contains(&t))
            || f.slot
                .as_ref()
                .is_some_and(|s| !matches!(s.as_str(), "above" | "below" | "inline"))
        {
            return Err(Error::Layout("invalid label slot or arc slide".into()));
        }
    }
    let mut all = Vec::new();
    let mut by_feature = Vec::new();
    let bottom = l
        .nodes
        .values()
        .map(|r| r.bottom())
        .chain(l.routes.values().flat_map(|r| r.points.iter().map(|p| p.y)))
        .reduce(f64::max)
        .unwrap_or(0.)
        + 64.;
    let extent = l
        .nodes
        .values()
        .copied()
        .chain(
            l.routes
                .values()
                .flat_map(|r| r.points.iter().map(|p| Rect::new(p.x, p.y, 0., 0.))),
        )
        .reduce(Rect::union)
        .unwrap_or_default();
    let obstacles = CaptionIndex::new(scene, l);
    // Most pointer frames only move anchors. Keep the complete previous
    // caption solution when it is still valid instead of searching again.
    if let Some(prior) =
        prior.filter(|_| travel < 32. && features.iter().all(|f| scene.edge(&f.id).is_some()))
    {
        let mut kept = Vec::new();
        for f in &features {
            if f.slot.is_some() || f.slide.is_some() {
                break;
            }
            let Some(old) = prior
                .labels
                .iter()
                .find(|l| l.feature == f.id && l.text == f.text)
            else {
                break;
            };
            let mut label = old.clone();
            if let Some(position) = f.position {
                label.bounds.x = position.x;
                label.bounds.y = position.y;
            }
            let mut found = false;
            let target = if f.position.is_some() {
                label.bounds.center()
            } else {
                old.anchor
            };
            let mut anchors = f
                .route
                .windows(2)
                .filter_map(|segment| {
                    let dx = segment[1].x - segment[0].x;
                    let dy = segment[1].y - segment[0].y;
                    if dx * dx + dy * dy < 1e-12 {
                        return None;
                    }
                    let t = (((target.x - segment[0].x) * dx + (target.y - segment[0].y) * dy)
                        / (dx * dx + dy * dy))
                        .clamp(0., 1.);
                    Some(Point::new(segment[0].x + t * dx, segment[0].y + t * dy))
                })
                .collect::<Vec<_>>();
            anchors.stable_sort_by(|a, b| a.distance(target).total_cmp(&b.distance(target)));
            for anchor in anchors {
                let mut next = label.clone();
                next.anchor = anchor;
                let edge_gap = box_to_point_dist(next.bounds, anchor);
                if f.position.is_some() && !old.callout && edge_gap < 32. {
                    let overlaps_route = next.bounds.inflate(2.).contains(anchor);
                    next.callout = false;
                    next.orthogonal_leader = false;
                    next.knockout = overlaps_route && old.knockout;
                } else if !old.callout && edge_gap < 32. {
                    // Preserve clean flush/knockout mode while label remains < 32px from route.
                } else {
                    next.callout = true;
                    next.knockout = false;
                    next.orthogonal_leader = true;
                }
                if f.position.is_none() && next.anchor.distance(next.bounds.center()) > 256. {
                    continue;
                }
                for horizontal in [next.horizontal, !next.horizontal] {
                    next.horizontal = horizontal;
                    let retained = o.viewport.is_some()
                        && prior.routes.get(&f.id) == l.routes.get(&f.id)
                        && retains_port_clearance(&next, old, f, &obstacles);
                    if valid_with_port_box(
                        &next,
                        f,
                        scene,
                        &obstacles,
                        if retained { 0. } else { 8. },
                    ) && kept.iter().all(|other| !conflict(&next, other))
                    {
                        kept.push(next.clone());
                        found = true;
                        break;
                    }
                }
                if !found && !next.callout {
                    next.callout = true;
                    next.knockout = false;
                    next.orthogonal_leader = true;
                    for horizontal in [next.horizontal, !next.horizontal] {
                        next.horizontal = horizontal;
                        if valid(&next, f, scene, &obstacles)
                            && kept.iter().all(|other| !conflict(&next, other))
                        {
                            kept.push(next.clone());
                            found = true;
                            break;
                        }
                    }
                }
                if found {
                    break;
                }
            }
            if !found {
                break;
            }
        }
        if kept.len() == features.len() {
            kept.stable_sort_by(|a, b| a.feature.cmp(&b.feature));
            attach_edges(&mut kept, &l.routes);
            return Ok(kept);
        }
    }
    let mut fallback_y = bottom;
    let span = core_x_span(l);
    for f in &features {
        // Two parallel captions can use the outer bands. With an
        // interior lane, prefer a column of gaps on the actual shafts.
        let owner = scene.edge(&f.id);
        let parallel = owner.map_or(0, |edge| {
            scene
                .edges
                .iter()
                .filter(|other| {
                    other.id != edge.id
                        && ((other.source.node == edge.source.node
                            && other.target.node == edge.target.node)
                            || (other.source.node == edge.target.node
                                && other.target.node == edge.source.node))
                })
                .take(2)
                .count()
        });
        let shares_corridor = parallel > 0
            || owner.is_some_and(|_| {
                l.routes.iter().any(|(oid, oroute)| {
                    oid != &f.id
                        && f.route.windows(2).any(|a| {
                            let a_horiz = (a[0].y - a[1].y).abs() < 1e-6;
                            oroute.points.windows(2).any(|b| {
                                let b_horiz = (b[0].y - b[1].y).abs() < 1e-6;
                                if a_horiz && b_horiz {
                                    (a[0].y - b[0].y).abs() <= 28.
                                        && a[0].x.min(a[1].x) < b[0].x.max(b[1].x) - 16.
                                        && b[0].x.min(b[1].x) < a[0].x.max(a[1].x) - 16.
                                } else if !a_horiz && !b_horiz {
                                    (a[0].x - b[0].x).abs() <= 28.
                                        && a[0].y.min(a[1].y) < b[0].y.max(b[1].y) - 16.
                                        && b[0].y.min(b[1].y) < a[0].y.max(a[1].y) - 16.
                                } else {
                                    false
                                }
                            })
                        })
                })
            });
        let prefer_inset = parallel == 2 && f.route.len() == 2;
        let mut candidates = generate(f, o, l, scene, span, prefer_inset);
        if prior.is_none()
            && f.position.is_none()
            && f.slot.is_none()
            && f.slide.is_none()
            && let Some(candidate) = fan_caption(f, scene, l)
        {
            candidates.push(candidate);
        }
        // Facing horizontal ports with a vertical Z-elbow use one stable caption
        // rail above the pair when the leader path is unobstructed. Straight
        // horizontal connectors keep their tight on-segment placement instead.
        if f.position.is_none()
            && f.slot.is_none()
            && f.slide.is_none()
            && let Some(edge) = scene.edge(&f.id)
            && crate::render::flow_caption(scene, edge).is_some()
        {
            let a = &l.ports[&port_key(edge, true)];
            let b = &l.ports[&port_key(edge, false)];
            if matches!((a.side, b.side), (Side::E, Side::W) | (Side::W, Side::E))
                && (a.point.y - b.point.y).abs() > 4.
            {
                let points = &f.route;
                let total: f64 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
                let mut remaining = total / 2.;
                let mut anchor = points[0];
                for pair in points.windows(2) {
                    let length = pair[0].distance(pair[1]);
                    if remaining <= length && length > 1e-9 {
                        let t = remaining / length;
                        anchor = Point::new(
                            pair[0].x + t * (pair[1].x - pair[0].x),
                            pair[0].y + t * (pair[1].y - pair[0].y),
                        );
                        break;
                    }
                    remaining -= length;
                }
                let h = text_height(&f.text);
                let rail_label = LabelPlacement {
                    feature: f.id.clone(),
                    text: f.text.clone(),
                    bounds: Rect::new(
                        (a.stub.x + b.stub.x) / 2.,
                        l.nodes[&edge.source.node]
                            .top()
                            .min(l.nodes[&edge.target.node].top())
                            - h / 2.
                            - 24.,
                        f.width,
                        h,
                    ),
                    anchor,
                    knockout: false,
                    callout: true,
                    orthogonal_leader: false,
                    horizontal: true,
                    slide: 0.5,
                };
                let rail_leader = leader_path(&rail_label);
                let crosses_foreign_route = rail_leader.windows(2).any(|lp| {
                    l.routes.iter().any(|(oid, oroute)| {
                        oid != &f.id
                            && oroute
                                .points
                                .windows(2)
                                .any(|rp| segments_intersect(lp[0], lp[1], rp[0], rp[1]))
                    })
                });
                let punches_container = rail_leader.windows(2).any(|lp| {
                    scene.nodes.iter().any(|n| {
                        n.container && {
                            let r = l.nodes[&n.id];
                            r.contains(lp[0]) != r.contains(lp[1])
                        }
                    })
                });
                let dist = rail_label.anchor.distance(rail_label.bounds.center());
                if dist <= 160. && !crosses_foreign_route && !punches_container {
                    candidates.push(Candidate {
                        label: rail_label,
                        cost: 180. + 4. * dist + if dist > 96. { 40. } else { 0. },
                    });
                }
            }
        }

        if f.position.is_none()
            && f.slot.is_none()
            && f.slide.is_none()
            && let Some(old) = prior.and_then(|p| {
                p.labels
                    .iter()
                    .find(|label| label.feature == f.id && label.text == f.text)
            })
            && scene.edge(&f.id).is_some()
        {
            let minimum = candidates
                .iter()
                .map(|c| c.cost)
                .reduce(f64::min)
                .unwrap_or(0.);
            for c in &mut candidates {
                c.cost = (c.cost - minimum).max(0.)
                    + 4. * c.label.bounds.center().distance(old.bounds.center())
                    + if (c.label.callout, c.label.knockout, c.label.horizontal)
                        != (old.callout, old.knockout, old.horizontal)
                    {
                        128.
                    } else {
                        0.
                    };
            }
            if let Some(anchor) = f
                .route
                .windows(2)
                .filter(|p| p[0].distance(p[1]) > 1e-7)
                .map(|p| {
                    let dx = p[1].x - p[0].x;
                    let dy = p[1].y - p[0].y;
                    let t = (((old.anchor.x - p[0].x) * dx + (old.anchor.y - p[0].y) * dy)
                        / (dx * dx + dy * dy))
                        .clamp(0., 1.);
                    Point::new(p[0].x + t * dx, p[0].y + t * dy)
                })
                .min_by(|a, b| a.distance(old.anchor).total_cmp(&b.distance(old.anchor)))
            {
                // A still-clear caption need not move just because its nearest
                // route segment or attachment changes. Try anchors on every
                // segment; the normal leader/body checks decide feasibility.
                for segment in f.route.windows(2) {
                    let dx = segment[1].x - segment[0].x;
                    let dy = segment[1].y - segment[0].y;
                    if dx * dx + dy * dy < 1e-12 {
                        continue;
                    }
                    let t = (((old.bounds.x - segment[0].x) * dx
                        + (old.bounds.y - segment[0].y) * dy)
                        / (dx * dx + dy * dy))
                        .clamp(0., 1.);
                    let mut fixed = old.clone();
                    fixed.anchor = Point::new(segment[0].x + t * dx, segment[0].y + t * dy);
                    fixed.callout =
                        old.callout || box_to_point_dist(fixed.bounds, fixed.anchor) >= 32.;
                    fixed.orthogonal_leader = fixed.callout;
                    fixed.knockout = old.knockout && !fixed.callout;
                    let distance = fixed.anchor.distance(fixed.bounds.center());
                    if distance < 512. {
                        for step in [0., (distance - 184.).clamp(0., 16.)] {
                            let mut tethered = fixed.clone();
                            let t = step / distance.max(1.);
                            tethered.bounds.x += (fixed.anchor.x - fixed.bounds.x) * t;
                            tethered.bounds.y += (fixed.anchor.y - fixed.bounds.y) * t;
                            let excess =
                                (tethered.anchor.distance(tethered.bounds.center()) - 120.).max(0.);
                            let mut alternate = tethered.clone();
                            alternate.horizontal = !alternate.horizontal;
                            candidates.push(Candidate {
                                cost: 4. * step + excess * excess / 32. + 1.,
                                label: alternate,
                            });
                            candidates.push(Candidate {
                                cost: 4. * step + excess * excess / 32.,
                                label: tethered,
                            });
                        }
                    }
                }
                let mut label = old.clone();
                label.bounds.x += anchor.x - old.anchor.x;
                label.bounds.y += anchor.y - old.anchor.y;
                label.anchor = anchor;
                let mut offsets = Vec::new();
                for x in [-32., -16., -8., 0., 8., 16., 32.] {
                    for y in [-32., -16., -8., 0., 8., 16., 32.] {
                        offsets.push(Point::new(x, y));
                    }
                }
                for offset in offsets {
                    let mut nearby = label.clone();
                    nearby.bounds.x += offset.x;
                    nearby.bounds.y += offset.y;
                    let edge_gap = box_to_point_dist(nearby.bounds, anchor);
                    if offset.distance(Point::default()) > 0. && (old.callout || edge_gap >= 32.) {
                        nearby.callout = true;
                        nearby.orthogonal_leader = true;
                        nearby.knockout = false;
                    }
                    let dist_cost = 4. * nearby.bounds.center().distance(old.bounds.center());
                    if nearby.orthogonal_leader {
                        let mut alternate = nearby.clone();
                        alternate.horizontal = !alternate.horizontal;
                        candidates.push(Candidate {
                            cost: dist_cost + 1.,
                            label: alternate,
                        });
                    }
                    candidates.push(Candidate {
                        cost: dist_cost,
                        label: nearby,
                    });
                }
            }
        }
        if let Some(position) = f.position {
            candidates.clear();
            for segment in f.route.windows(2) {
                let dx = segment[1].x - segment[0].x;
                let dy = segment[1].y - segment[0].y;
                if dx * dx + dy * dy < 1e-12 {
                    continue;
                }
                let t = (((position.x - segment[0].x) * dx + (position.y - segment[0].y) * dy)
                    / (dx * dx + dy * dy))
                    .clamp(0., 1.);
                let bounds = Rect::new(position.x, position.y, f.width, text_height(&f.text));
                let anchor = Point::new(segment[0].x + t * dx, segment[0].y + t * dy);
                let edge_gap = box_to_point_dist(bounds, anchor);
                if bounds.inflate(2.).contains(anchor) {
                    candidates.push(Candidate {
                        cost: 0.,
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: true,
                            callout: false,
                            orthogonal_leader: false,
                            horizontal: dx.abs() > dy.abs(),
                            slide: 0.5,
                        },
                    });
                } else if edge_gap < 32. {
                    // Manual drags / @label positions staying < 32px from the route remain clean non-callouts.
                    candidates.push(Candidate {
                        cost: 1. + edge_gap,
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: false,
                            callout: false,
                            orthogonal_leader: false,
                            horizontal: dx.abs() > dy.abs(),
                            slide: 0.5,
                        },
                    });
                }
                for horizontal in [true, false] {
                    candidates.push(Candidate {
                        cost: 40. + edge_gap,
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: false,
                            callout: true,
                            orthogonal_leader: true,
                            horizontal,
                            slide: 0.5,
                        },
                    });
                }
            }
        }
        let crossed_penalty =
            |c: &Candidate| candidate_penalty(c, f, scene, l, &obstacles, prior.is_none());
        let is_valid_candidate =
            |c: &Candidate| candidate_valid(c, f, scene, l, &obstacles, prior.is_none(), (8., 4.));
        let mut valid_cands = Vec::new();
        for mut c in candidates {
            if is_valid_candidate(&c) {
                c.cost += crossed_penalty(&c);
                valid_cands.push(c);
            }
        }
        let is_port = f.id.contains('#') && scene.edge(&f.id).is_none();
        let core_left = extent.left();
        let core_right = extent.right();
        if !is_port
            && (valid_cands.len() < 6 || shares_corridor)
            && f.position.is_none()
            && f.slot.is_none()
            && f.slide.is_none()
        {
            for mut c in nearby_callouts(f, &obstacles) {
                if is_valid_candidate(&c) {
                    c.cost += crossed_penalty(&c)
                        + horizontal_overhang_penalty(c.label.bounds, core_left, core_right);
                    valid_cands.push(c);
                }
            }
        }
        if f.position.is_none()
            && f.slot.as_deref() != Some("inline")
            && (valid_cands.is_empty()
                || (valid_cands.len() < 2 && f.slot.is_none() && f.slide.is_none()))
        {
            for (radii, port_box, leader_node_pad) in [
                (&[28., 44., 64., 88., 112., 136., 152., 159.][..], 8., 4.),
                (&[28., 44., 64., 88., 112., 136., 152., 159.][..], 2., 0.),
            ] {
                for mut c in dense_callout_ring(f, scene, radii) {
                    if candidate_valid(
                        &c,
                        f,
                        scene,
                        l,
                        &obstacles,
                        prior.is_none(),
                        (port_box, leader_node_pad),
                    ) {
                        c.cost += crossed_penalty(&c)
                            + horizontal_overhang_penalty(c.label.bounds, core_left, core_right);
                        valid_cands.push(c);
                    }
                }
                if !valid_cands.is_empty() {
                    break;
                }
            }
        }
        // Snug pockets: captions that exactly fill the free band between
        // neighbouring routes and node faces near any segment of the route.
        if f.position.is_none() && f.slot.as_deref() != Some("inline") && valid_cands.len() < 2 {
            for mut c in pocket_candidates(f, scene, l) {
                if is_valid_candidate(&c) {
                    c.cost += crossed_penalty(&c)
                        + horizontal_overhang_penalty(c.label.bounds, core_left, core_right);
                    valid_cands.push(c);
                }
            }
        }
        if allow_remote_fallback && f.position.is_none() && valid_cands.len() < 2 {
            // Deterministic outer-perimeter margin slots on all four sides,
            // each tethered by a straight leader to a segment midpoint.
            let w = f.width;
            let h = text_height(&f.text);
            let anchors: Vec<Point> = f
                .route
                .windows(2)
                .filter(|p| p[0].distance(p[1]) > 1e-6)
                .map(|p| Point::new((p[0].x + p[1].x) / 2., (p[0].y + p[1].y) / 2.))
                .collect();
            let mut slots = Vec::new();
            for k in 0..4 {
                let step = k as f64 * (h + 20.);
                let top = extent.top() - 48. - h / 2. - step;
                let bottom = fallback_y.max(extent.bottom() + 48.) + h / 2. + step;
                let left = extent.left() - 64. - w / 2. - k as f64 * (w + 24.);
                let right = extent.right() + 64. + w / 2. + k as f64 * (w + 24.);
                for &anchor in &anchors {
                    slots.push(Rect::new(anchor.x, top, w, h));
                    slots.push(Rect::new(anchor.x, bottom, w, h));
                    slots.push(Rect::new(left, anchor.y, w, h));
                    slots.push(Rect::new(right, anchor.y, w, h));
                }
                for i in 0..=8 {
                    let x = extent.left() + extent.w * i as f64 / 8.;
                    let y = extent.top() + extent.h * i as f64 / 8.;
                    slots.extend([
                        Rect::new(x, top, w, h),
                        Rect::new(x, bottom, w, h),
                        Rect::new(left, y, w, h),
                        Rect::new(right, y, w, h),
                    ]);
                }
            }
            let mut best: Option<Candidate> = None;
            for bounds in slots {
                for &anchor in &anchors {
                    let dist = bounds.center().distance(anchor);
                    let c = Candidate {
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: false,
                            callout: true,
                            orthogonal_leader: false,
                            horizontal: true,
                            slide: 0.5,
                        },
                        cost: 10000.
                            + o.weights.pill
                            + 4. * dist
                            + horizontal_overhang_penalty(bounds, core_left, core_right),
                    };
                    if best.as_ref().is_some_and(|b| b.cost <= c.cost) {
                        continue;
                    }
                    if is_valid_candidate(&c) {
                        best = Some(c);
                    }
                }
            }
            if best.is_none() {
                // If all outer leaders cross a node, try a clean close-proximity or
                // inline pill fallback on the edge's route segments.
                for seg in f.route.windows(2) {
                    let (a, b) = (seg[0], seg[1]);
                    let horizontal = (a.y - b.y).abs() < 1e-6;
                    for t in [0.5, 0.35, 0.65, 0.2, 0.8, 0.1, 0.9] {
                        let anchor = Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
                        for (knockout, side) in [(true, 0.), (false, -1.), (false, 1.)] {
                            let offset = if side == 0. {
                                0.
                            } else if horizontal {
                                h / 2. + 4.
                            } else {
                                w / 2. + 4.
                            };
                            let center = if horizontal {
                                anchor.offset(0., side * offset)
                            } else {
                                anchor.offset(side * offset, 0.)
                            };
                            let bounds = Rect::new(center.x, center.y, w, h);
                            let c = Candidate {
                                label: LabelPlacement {
                                    feature: f.id.clone(),
                                    text: f.text.clone(),
                                    bounds,
                                    anchor,
                                    knockout,
                                    callout: false,
                                    orthogonal_leader: false,
                                    horizontal,
                                    slide: t,
                                },
                                cost: 12000.
                                    + if knockout {
                                        o.weights.pill
                                    } else {
                                        horizontal_overhang_penalty(bounds, core_left, core_right)
                                    },
                            };
                            if is_valid_candidate(&c) {
                                best = Some(c);
                                break;
                            }
                        }
                        if best.is_some() {
                            break;
                        }
                    }
                    if best.is_some() {
                        break;
                    }
                }
            }
            fallback_y += h + 20.;
            if let Some(mut c) = best {
                c.cost += crossed_penalty(&c);
                valid_cands.push(c);
            }
        }
        if valid_cands.is_empty() {
            return Err(Error::Layout(format!(
                "no feasible label position for {}",
                f.id
            )));
        }
        if f.position.is_none()
            && f.slot.is_none()
            && f.slide.is_none()
            && let Some(prior) = prior
            && let Some(old) = prior.labels.iter().find(|label| label.feature == f.id)
        {
            let travel = l
                .nodes
                .iter()
                .filter_map(|(id, r)| {
                    prior
                        .nodes
                        .get(id)
                        .map(|old| r.center().distance(old.center()))
                })
                .fold(0., f64::max);
            let radius = (2. * travel + 8.).max(24.);
            if valid_cands
                .iter()
                .any(|c| c.label.bounds.center().distance(old.bounds.center()) <= radius)
            {
                for c in &mut valid_cands {
                    let distance = c.label.bounds.center().distance(old.bounds.center());
                    if distance > radius {
                        c.cost += 1_000_000. + distance * distance;
                    }
                }
            }
        }
        // Normalize candidate costs so every cost >= 0.0 and B&B pruning is admissible.
        let min_cost = valid_cands
            .iter()
            .map(|c| c.cost)
            .reduce(f64::min)
            .unwrap_or(0.);
        if min_cost < 0. {
            for c in &mut valid_cands {
                c.cost -= min_cost;
            }
        }
        for c in &mut valid_cands {
            c.cost = c.cost.max(0.);
        }
        valid_cands.stable_sort_by(|a, b| a.cost.total_cmp(&b.cost));
        // Prune to at most 28 diverse candidates per feature to keep conflict graph O(C^2) bounded.
        let pruned = prune_feature_candidates(valid_cands);
        let mut ids = Vec::with_capacity(pruned.len());
        for c in pruned {
            ids.push(all.len());
            all.push(c);
        }
        by_feature.push(ids);
    }
    let finish = |selected: Vec<usize>, all: &[Candidate]| {
        let mut labels: Vec<_> = selected.into_iter().map(|i| all[i].label.clone()).collect();
        labels.stable_sort_by(|a, b| a.feature.cmp(&b.feature));
        polish(&mut labels, scene, l, o, &obstacles);
        attach_edges(&mut labels, &l.routes);
        for (i, a) in labels.iter().enumerate() {
            if labels[i + 1..]
                .iter()
                .any(|b| a.bounds.intersects(b.bounds))
            {
                return Err(Error::Layout("label optimizer returned an overlap".into()));
            }
        }
        Ok(labels)
    };
    // Each feature's first choice minimizes its own cost. If these
    // choices coexist, no component search can improve the sum.
    // Keep the pairwise shortcut bounded on large drawings.
    if by_feature.len() <= 64 {
        let first: Vec<_> = by_feature.iter().map(|ids| ids[0]).collect();
        if first.iter().enumerate().all(|(i, &a)| {
            first[..i]
                .iter()
                .all(|&b| !conflict(&all[a].label, &all[b].label))
        }) {
            return finish(first, &all);
        }
    }
    let index = RectIndex::bulk_load(
        all.iter()
            .enumerate()
            .map(|(id, c)| Indexed {
                id,
                bounds: footprint(&c.label),
            })
            .collect(),
    );
    // The conflict predicate is symmetric. Visit each candidate pair
    // once, then block both directions in the search.
    let mut conflicts = vec![Vec::new(); all.len()];
    let mut owner = vec![0; all.len()];
    for (i, ids) in by_feature.iter().enumerate() {
        for &id in ids {
            owner[id] = i;
        }
    }
    let mut neighbors = vec![OrderedSet::new(); features.len()];
    for (i, c) in all.iter().enumerate() {
        for hit in index.hits(footprint(&c.label)) {
            if i < hit.id && owner[i] != owner[hit.id] && conflict(&c.label, &all[hit.id].label) {
                conflicts[i].push(hit.id);
                conflicts[hit.id].push(i);
                neighbors[owner[i]].insert(owner[hit.id]);
                neighbors[owner[hit.id]].insert(owner[i]);
            }
        }
    }
    let mut seen = vec![false; features.len()];
    let mut selected = Vec::new();
    let mut unresolved = Vec::new();
    let mut blocked = vec![0; all.len()];
    for root in 0..features.len() {
        if seen[root] {
            continue;
        }
        let mut component = Vec::new();
        let mut stack = vec![root];
        seen[root] = true;
        while let Some(i) = stack.pop() {
            component.push(i);
            for &j in &neighbors[i] {
                if !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        component.stable_sort_by_key(|i| by_feature[*i].len());
        let solution = select_component(
            &component,
            &by_feature,
            &all,
            &conflicts,
            &mut blocked,
            3_500,
        );
        if solution.len() == component.len() {
            selected.extend(solution);
        } else {
            unresolved.push(component);
        }
    }
    // A new leader may reach across the original component boundary.
    // Reserve the successful components first, and check *all* options
    // against earlier repairs before expanding another component.
    for component in unresolved {
        for &fi in &component {
            by_feature[fi].retain(|&id| {
                selected
                    .iter()
                    .all(|&sel| !conflict(&all[id].label, &all[sel].label))
            });
        }
        let solution = retry_component(
            &component,
            &features,
            scene,
            l,
            &obstacles,
            prior.is_none(),
            &selected,
            &mut by_feature,
            &mut all,
        );
        if solution.len() != component.len() {
            return Err(Error::Layout(
                "no feasible label position for complete caption assignment".into(),
            ));
        }
        selected.extend(solution);
    }
    finish(selected, &all)
}
// A branch caption belongs on the horizontal segment at the independent
// leaf. This also applies to one stage of a larger split/join pipeline.
fn fan_caption(f: &Feature, scene: &SceneGraph, l: &Layout) -> Option<Candidate> {
    let edge = scene.edge(&f.id)?;
    let column = |out: bool| {
        let (hub, leaf) = if out {
            (&edge.source.node, &edge.target.node)
        } else {
            (&edge.target.node, &edge.source.node)
        };
        let face = l.ports.get(&port_key(edge, out))?.side;
        let mut other = false;
        let mut left = f64::NEG_INFINITY;
        let mut right = f64::INFINITY;
        for e in &scene.edges {
            let (end, peer) = if out {
                (&e.source.node, &e.target.node)
            } else {
                (&e.target.node, &e.source.node)
            };
            if end != hub || l.ports.get(&port_key(e, out))?.side != face {
                continue;
            }
            let exit = l.ports.get(&port_key(e, !out))?;
            if (l.nodes[peer].x - l.nodes[leaf].x).abs() > 1e-4
                || !matches!(exit.side, Side::E | Side::W)
            {
                return None;
            }
            // Intersect the final straight runs. Nested turns land on
            // different tracks, but their captions can share one axis.
            let points = &l.routes.get(&e.id)?.points;
            let start = exit.point;
            let mut x = start.x;
            for i in 1..points.len() {
                let p = points[if out { points.len() - 1 - i } else { i }];
                if (p.y - start.y).abs() > 0.01 {
                    break;
                }
                x = p.x;
            }
            left = left.max(x.min(start.x));
            right = right.min(x.max(start.x));
            other |= peer != leaf;
        }
        (other && left < right).then_some(((left + right) * 0.5, face))
    };
    let outgoing = column(true);
    let incoming = column(false);
    let fan_out = outgoing.is_some();
    let record_bundle = edge.target.port.is_some()
        && scene.edges.len() > 1
        && scene
            .edges
            .iter()
            .all(|e| e.source.node == edge.source.node && e.target.node == edge.target.node);
    if fan_out == incoming.is_some() && !record_bundle {
        return None;
    }
    let axis = outgoing.or(incoming);
    let leaf = if fan_out {
        &edge.target.node
    } else {
        &edge.source.node
    };
    let body = l.nodes[leaf];
    let branch_y = if record_bundle {
        l.ports[&port_key(edge, true)].point.y
    } else {
        body.y
    };
    let w = f.width;
    let h = text_height(&f.text);
    for (segment, pair) in f.route.windows(2).enumerate() {
        if (pair[0].y - branch_y).abs() > 0.01 || (pair[1].y - branch_y).abs() > 0.01 {
            continue;
        }
        let left = pair[0].x.min(pair[1].x) + w / 2. + 8.;
        let right = pair[0].x.max(pair[1].x) - w / 2. - 8.;
        if left > right {
            continue;
        }
        let x = if let Some((x, _)) = axis {
            x
        } else if l.ports[&port_key(edge, !fan_out)].side == Side::W {
            body.left() - w / 2. - 20.
        } else {
            body.right() + w / 2. + 20.
        };
        let anchor = Point::new(x.clamp(left, right), branch_y);
        // For branches leaving the lower face keep text outside the U.
        let side = if matches!(axis, Some((_, Side::S))) {
            1.
        } else {
            -1.
        };
        return Some(Candidate {
            // Keep a column aligned across the small clearance penalty
            // from a neighboring turn. Hard clearance still applies.
            cost: -8.,
            label: LabelPlacement {
                feature: f.id.clone(),
                text: f.text.clone(),
                bounds: Rect::new(anchor.x, anchor.y + side * (h / 2. + 6.), w, h),
                anchor,
                knockout: false,
                callout: false,
                orthogonal_leader: false,
                horizontal: true,
                slide: (f
                    .route
                    .windows(2)
                    .take(segment)
                    .map(|p| p[0].distance(p[1]))
                    .sum::<f64>()
                    + pair[0].distance(anchor))
                    / f.route
                        .windows(2)
                        .map(|p| p[0].distance(p[1]))
                        .sum::<f64>()
                        .max(1.),
            },
        });
    }
    None
}
fn core_x_span(l: &Layout) -> (f64, f64) {
    let mut left = f64::INFINITY;
    let mut right = f64::NEG_INFINITY;
    for r in l.nodes.values() {
        left = left.min(r.left());
        right = right.max(r.right());
    }
    for route in l.routes.values() {
        for p in &route.points {
            left = left.min(p.x);
            right = right.max(p.x);
        }
    }
    if left.is_finite() {
        (left, right)
    } else {
        (0., 0.)
    }
}
fn horizontal_overhang_penalty(bounds: Rect, core_left: f64, core_right: f64) -> f64 {
    let left_over = (core_left - 16. - bounds.left()).max(0.);
    let right_over = (bounds.right() - (core_right + 16.)).max(0.);
    0.8 * (left_over + right_over)
}
pub(crate) fn roomy_run(length: f64, along: f64, nearest_end: f64) -> bool {
    length >= along * 1.65 && nearest_end >= along / 2. + 28.
}

/// A bend or a tip can leave little of a shaft visible beside a caption.
/// Ignore artificial subdivisions at port stubs when measuring the run.
pub(crate) fn roomy_gap(route: &Route, label: &LabelPlacement) -> bool {
    let r = label.bounds;
    let along = if label.horizontal { r.w } else { r.h };
    crate::routing::coalesced(&route.points)
        .windows(2)
        .any(|p| {
            let (u, v) = (label.anchor.distance(p[0]), label.anchor.distance(p[1]));
            let len = p[0].distance(p[1]);
            u + v <= len + 1e-5 && roomy_run(len, along, u.min(v))
        })
}

fn generate(
    f: &Feature,
    o: &LayoutOptions,
    l: &Layout,
    scene: &SceneGraph,
    (core_left, core_right): (f64, f64),
    prefer_inset: bool,
) -> Vec<Candidate> {
    let w = f.width;
    let h = text_height(&f.text);
    let is_port = f.id.contains('#') && scene.edge(&f.id).is_none();
    let lengths: Vec<_> = f.route.windows(2).map(|p| p[0].distance(p[1])).collect();
    let total = lengths.iter().sum::<f64>().max(1.);
    let longest = lengths.iter().copied().fold(0., f64::max);
    let mut arc = 0.;
    let mut out = Vec::new();
    let edge = scene.edge(&f.id);
    let edge_kind = edge.map(|e| e.kind);
    let badge = scene.flows.iter().any(|flow| flow.edges.contains(&f.id));
    let seg_count = f.route.len().saturating_sub(1);
    if !is_port {
        for (i, pair) in f.route.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let len = lengths[i];
            let horizontal = (a.y - b.y).abs() < 1e-6;
            let along = if horizontal { w } else { h };
            // A column narrower than the caption has room in the margin.
            // Preserve the whole phrase alongside a short arrow instead
            // of charging the full price of extending a horizontal row.
            let overhang = if !horizontal
                && seg_count == 1
                && core_right - core_left < w
                && !roomy_run(len, h, len * 0.5)
            {
                0.5
            } else {
                1.
            };
            // A long vertical run can carry its own caption. Preserve
            // horizontal return labels and keep text off short turns.
            let vertical =
                !horizontal && seg_count > 1 && len >= 2. * (h + 2. * o.stub) && len >= longest;
            if len < 1e-6 {
                arc += len;
                continue;
            }
            // A requested inline slide can land at a port or under the
            // arrowhead. Clamp to a safe position on this run first.
            let margin = if f.slot.as_deref() == Some("inline") {
                16.
            } else {
                4.
            };
            let low = ((along / 2. + margin) / len).min(0.5);
            let high = 1. - low;
            let clamped_samples = if let Some(t) = f.slide {
                vec![((t * total - arc) / len).clamp(low, high)]
            } else {
                let mut s = Vec::new();
                for cand in [
                    0.5,
                    0.35_f64.clamp(low, high),
                    0.65_f64.clamp(low, high),
                    0.25_f64.clamp(low, high),
                    0.75_f64.clamp(low, high),
                    0.15_f64.clamp(low, high),
                    0.85_f64.clamp(low, high),
                    low,
                    high,
                ] {
                    if s.iter().all(|prev: &f64| (*prev - cand).abs() >= 1e-4) {
                        s.push(cand);
                    }
                }
                s
            };
            let over_bend = horizontal && len < w + 8. && len >= w * 0.5 + 8. && seg_count > 1;
            let tier1_samples = if f.slide.is_none() && (len >= 48. || over_bend) {
                let mut s = Vec::new();
                // A short run can still support a caption on the outside
                // of a turn. Keep the attachment on this run, clear of
                // the rounded corner and outside the adjacent shaft.
                if over_bend {
                    if i > 0 {
                        s.push(4. / len);
                    }
                    if i + 1 < seg_count {
                        s.push(1. - 4. / len);
                    }
                }
                // Ports on sloping silhouettes and endpoints deep inside
                // groups can shift the midpoint of the usable gap away
                // from the arc midpoint and every regular sample.
                if horizontal && let Some(edge) = edge {
                    let (left, right) = (a.x.min(b.x), a.x.max(b.x));
                    let (mut lo, mut hi) = (left, right);
                    for id in f
                        .crossed
                        .iter()
                        .copied()
                        .chain([edge.source.node.as_str(), edge.target.node.as_str()])
                    {
                        let r = l.nodes[id];
                        if r.top() <= a.y && a.y <= r.bottom() {
                            if r.left() <= left {
                                lo = lo.max(r.right());
                            }
                            if r.right() >= right {
                                hi = hi.min(r.left());
                            }
                        }
                    }
                    if hi - lo >= w + 4. - 1e-6 && (lo + hi - left - right).abs() > 1e-6 {
                        s.push(((lo + hi) * 0.5 - a.x) / (b.x - a.x));
                    }
                }
                for cand in [0.5, 0.35, 0.65, 0.25, 0.75]
                    .into_iter()
                    .chain(clamped_samples.iter().copied())
                {
                    if s.iter().all(|prev: &f64| (*prev - cand).abs() >= 1e-4) {
                        s.push(cand);
                    }
                }
                s
            } else {
                clamped_samples.clone()
            };
            let has_start_arrow = i == 0 && edge_kind == Some(EdgeKind::Bidirectional);
            let has_end_arrow =
                i + 1 == seg_count && edge_kind.is_some_and(|k| k != EdgeKind::Undirected);
            let pill_start_margin = if has_start_arrow { 16. } else { 12. };
            let pill_end_margin = if has_end_arrow { 16. } else { 12. };
            let explicit_inline = f.slot.as_deref() == Some("inline");
            for (side, extra) in [-1., 1., 0.].into_iter().flat_map(|side| {
                [0., 4., 8., 16., 26.]
                    .into_iter()
                    .filter(move |extra| side != 0. || *extra == 0.)
                    .map(move |extra| (side, extra))
            }) {
                if let Some(slot) = &f.slot
                    && ((slot == "above" && side != -1.)
                        || (slot == "below" && side != 1.)
                        || (slot == "inline" && side != 0.))
                {
                    continue;
                }
                let samples = if side == 0. {
                    &clamped_samples
                } else {
                    &tier1_samples
                };
                for &t in samples {
                    let anchor = Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
                    let mut tight_pill = false;
                    if side == 0. && !explicit_inline {
                        // RFC-001 Tier 2 centered inline pill: require enough segment length and
                        // clearance from arrowheads, stubs, and bends.
                        let roomy = len >= along + 24.
                            && t * len >= along / 2. + pill_start_margin - 1e-6
                            && (1. - t) * len >= along / 2. + pill_end_margin - 1e-6;
                        if !roomy {
                            // Short segments may still carry a compact pill (6px margins,
                            // arrowheads keep 12px) at a small premium over roomy pills; it
                            // only wins where adjacent Tier 1 slots are blocked, and still
                            // outranks every Tier 3 callout.
                            let pill_margin = 6.;
                            let start = if has_start_arrow { 12. } else { pill_margin };
                            let end = if has_end_arrow { 12. } else { pill_margin };
                            if len < along + 2. * pill_margin
                                || t * len < along / 2. + start - 1e-6
                                || (1. - t) * len < along / 2. + end - 1e-6
                            {
                                continue;
                            }
                            tight_pill = true;
                        }
                    }
                    let offset = if horizontal {
                        h / 2. + 6. + extra
                    } else {
                        w / 2. + 6. + extra
                    };
                    let center = if horizontal {
                        anchor.offset(0., side * offset)
                    } else {
                        anchor.offset(side * offset, 0.)
                    };
                    let bounds = Rect::new(center.x, center.y, w, h);
                    let mut centered = (2. * (arc + len * t) / total - 1.).abs();
                    // The halfway point of a long return can land right on
                    // its bend. For a roomy adjacent caption give the whole
                    // route twice the weight of the individual straight run.
                    // Inline gaps and authored positions retain their arc cost.
                    if side != 0.
                        && f.slide.is_none()
                        && f.position.is_none()
                        && seg_count > 1
                        && len >= 2. * (w.max(h) + o.stub)
                    {
                        centered = (centered + (t - 0.5).abs()) / 1.5;
                    }
                    let slide_cost = f
                        .slide
                        .map(|target| 1000. * ((arc + len * t) / total - target).abs());
                    let cost = if side == 0. {
                        // On a long run between bends, the gap itself can
                        // identify the connection. Keep enough shaft visible
                        // on both sides of the words to read the direction.
                        let along_route = (prefer_inset || vertical)
                            && !badge
                            && edge.is_some()
                            && f.slot.is_none()
                            && f.slide.is_none()
                            && f.position.is_none()
                            && roomy_run(len, along, t.min(1. - t) * len);
                        slide_cost.unwrap_or(0.)
                            + if along_route {
                                o.weights.pill / 40.
                            } else {
                                o.weights.pill
                            }
                            + o.weights.centeredness * centered
                            + if tight_pill { 10. } else { 0. }
                    } else {
                        // A label far above a short stub looks like a subtitle
                        // of the nearest node. Prefer the long run around the
                        // corner, even when that uses an outside margin.
                        let unsupported = (1. - len / along.max(1.)).max(0.);
                        // The flow badge adds 4px on each side. Prefer a
                        // visible gap to the highlighted stroke and keep
                        // the tight slot available in constrained drawings.
                        let spacing_cost = if badge && extra == 0. {
                            16.
                        } else {
                            // Beyond a line of text, adjacent captions look
                            // detached even when a margin slot is available.
                            extra * 1.25 + if extra > 12. { 16. } else { 0. }
                        };
                        slide_cost.unwrap_or(4.)
                            + spacing_cost
                            + o.weights.centeredness * centered
                            + if side > 0. { 1. } else { 0. }
                            + if f.position.is_none() {
                                overhang
                                    * horizontal_overhang_penalty(bounds, core_left, core_right)
                                    + unsupported * extra * 5.
                            } else {
                                0.
                            }
                    };
                    out.push(Candidate {
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: side == 0.,
                            callout: false,
                            orthogonal_leader: false,
                            horizontal,
                            slide: (arc + len * t) / total,
                        },
                        cost,
                    });
                }
            }
            arc += len;
        }
    }
    // Restrict port captions primarily to 4 tight Imhof corner quadrants (4..14px
    // outside port along face normal, inside owning container), adding outward
    // normal stagger and short Tier 3 callouts when tightly stacked port routes
    // block every adjacent offset.
    if is_port && f.route.len() == 2 {
        let wall = f.route[0];
        let anchor = f.route[1];
        let dx_axis = anchor.x - wall.x;
        let dy_axis = anchor.y - wall.y;
        let nx = if dx_axis.abs() > 1e-6 {
            dx_axis.signum()
        } else {
            0.
        };
        let ny = if dy_axis.abs() > 1e-6 {
            dy_axis.signum()
        } else {
            0.
        };
        let owner_pen = |b: Rect| {
            let escapes = f
                .ignore
                .iter()
                .filter(|id| {
                    scene.node(id).is_some_and(|n| n.container)
                        && !l.nodes[**id].inflate(-2.).encloses(b)
                })
                .count();
            escapes as f64 * 500.
        };
        // Leave the stub open for a connection on another layer. A
        // genuinely unused port has just a ring. Center its caption on
        // the ring, spreading along the face if its neighbors need room.
        let unused = scene.strata.is_empty() && unused_port(scene, &f.id);
        for (origin, origin_cost, normal_extras) in [
            (wall, 0., &[0., 20., 40., 68., 100., 136.][..]),
            (anchor, 14., &[0., 24., 52., 84.][..]),
        ] {
            for &n_extra in normal_extras {
                let along_steps: &[f64] = if origin_cost == 0. && n_extra == 0. {
                    &[0., 16., 32., 48., 72., 96., 120.]
                } else if n_extra <= 40. {
                    &[0., 16., 32., 48.]
                } else {
                    &[0., 24.]
                };
                for &along in along_steps {
                    for gap in [6., 8., 10., 12., 14.] {
                        for (dx, dy, qcost) in
                            [(1., -1., 0.), (-1., -1., 1.), (1., 1., 2.), (-1., 1., 3.)]
                        {
                            let inward = (nx != 0. && dx * nx < 0.) || (ny != 0. && dy * ny < 0.);
                            if inward && (origin_cost > 0. || n_extra > 0.) {
                                continue;
                            }
                            let x_gap = if nx != 0. { gap + n_extra } else { 6. + along };
                            let y_gap = if ny != 0. { gap + n_extra } else { 6. + along };
                            let (x_gap, y_gap) = if unused && !inward {
                                if nx == 0. {
                                    (along - w / 2., y_gap)
                                } else {
                                    (x_gap, along - h / 2.)
                                }
                            } else {
                                (x_gap, y_gap)
                            };
                            let bounds = Rect::new(
                                origin.x + dx * (w / 2. + x_gap),
                                origin.y + dy * (h / 2. + y_gap),
                                w,
                                h,
                            );
                            if (n_extra > 0. || along > 16.)
                                && bounds.center().distance(anchor) > 158.
                            {
                                continue;
                            }
                            let inward_penalty = if !inward {
                                0.
                            } else if unused {
                                96.
                            } else {
                                24.
                            };
                            out.push(Candidate {
                                label: LabelPlacement {
                                    feature: f.id.clone(),
                                    text: f.text.clone(),
                                    bounds,
                                    anchor: if unused { wall } else { anchor },
                                    knockout: false,
                                    callout: false,
                                    orthogonal_leader: false,
                                    horizontal: true,
                                    slide: 0.5,
                                },
                                cost: origin_cost
                                    + inward_penalty
                                    + qcost
                                    + (gap - 6.).abs() * 0.5
                                    + n_extra * 0.45
                                    + along * 0.6
                                    + owner_pen(bounds),
                            });
                        }
                    }
                }
            }
        }
        // Fallback Tier 3 short callout candidates only if all non-callout slots collide.
        for radius in [36., 56., 80., 104., 128., 156.] {
            for k in 0..12 {
                let angle = (k as f64) * std::f64::consts::TAU / 12.;
                let dx = cos(angle);
                let dy = sin(angle);
                let bounds = Rect::new(anchor.x + dx * radius, anchor.y + dy * radius, w, h);
                let dist = bounds.center().distance(anchor);
                if dist > 160. {
                    continue;
                }
                for (orthogonal, extra_cost) in [(false, 0.), (true, 2.)] {
                    out.push(Candidate {
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: false,
                            callout: true,
                            orthogonal_leader: orthogonal,
                            horizontal: dx.abs() >= dy.abs(),
                            slide: 0.5,
                        },
                        cost: 240.
                            + extra_cost
                            + 4. * dist
                            + if dist > 96. { 40. } else { 0. }
                            + owner_pen(bounds),
                    });
                }
            }
        }
        return out;
    }
    // Tier 3 (180 + 4.0 * dist): short callout leader <= 160px, preferring <= 96px.
    let tier3_start = out.len();
    if f.slot.as_deref() != Some("inline") {
        for arc in [0.5, 0.35, 0.65] {
            let anchor = crate::render::at_arc(&f.route, arc);
            if !is_port && is_vertical_at_arc(&f.route, arc) {
                push_vertical_edge_callouts(f, anchor, (w, h), arc, 180., false, &mut out);
            }
            for radius in [28., 36., 44., 56., 80., 96., 128., 160.] {
                for (dx, dy) in [(0., -1.), (0., 1.), (-1., 0.), (1., 0.)] {
                    if let Some(slot) = f.slot.as_deref()
                        && ((slot == "above" && dy >= 0.) || (slot == "below" && dy <= 0.))
                    {
                        continue;
                    }
                    let bounds = Rect::new(anchor.x + dx * radius, anchor.y + dy * radius, w, h);
                    let dist = bounds.center().distance(anchor);
                    if dist > 160. + 1e-6 {
                        continue;
                    }
                    out.push(Candidate {
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: false,
                            callout: true,
                            orthogonal_leader: false,
                            horizontal: true,
                            slide: arc,
                        },
                        cost: 180.
                            + 4. * dist
                            + if dist > 96. { 40. } else { 0. }
                            + (arc - 0.5).abs() * 12.,
                    });
                }
            }
        }
    }
    if f.position.is_none() {
        for c in &mut out[tier3_start..] {
            c.cost += horizontal_overhang_penalty(c.label.bounds, core_left, core_right);
        }
    }
    out
}
pub(crate) fn is_vertical_at_arc(route: &[Point], arc: f64) -> bool {
    if route.len() < 2 {
        return false;
    }
    let total: f64 = route.windows(2).map(|p| p[0].distance(p[1])).sum();
    if total < 1e-6 {
        return false;
    }
    let target = arc.clamp(0., 1.) * total;
    let mut seen = 0.;
    for pair in route.windows(2) {
        let len = pair[0].distance(pair[1]);
        if seen + len + 1e-6 >= target {
            return (pair[0].y - pair[1].y).abs() > (pair[0].x - pair[1].x).abs();
        }
        seen += len;
    }
    let last = &route[route.len() - 2..];
    (last[0].y - last[1].y).abs() > (last[0].x - last[1].x).abs()
}
fn push_vertical_edge_callouts(
    f: &Feature,
    anchor: Point,
    (w, h): (f64, f64),
    arc: f64,
    base_cost: f64,
    with_ortho_variants: bool,
    out: &mut Vec<Candidate>,
) {
    let variants: &[(bool, f64)] = if with_ortho_variants {
        &[(false, 0.), (true, 2.)]
    } else {
        &[(false, 0.)]
    };
    for side in [-1., 1.] {
        for gap in [8., 14., 22., 32.] {
            for dy_off in [0., -16., 16.] {
                if let Some(slot) = f.slot.as_deref()
                    && ((slot == "above" && dy_off >= 0.) || (slot == "below" && dy_off <= 0.))
                {
                    continue;
                }
                let bounds = Rect::new(anchor.x + side * (w * 0.5 + gap), anchor.y + dy_off, w, h);
                let dist = bounds.center().distance(anchor);
                if dist > 160. + 1e-6 {
                    continue;
                }
                for &(orthogonal_leader, extra_cost) in variants {
                    out.push(Candidate {
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: false,
                            callout: true,
                            orthogonal_leader,
                            horizontal: true,
                            slide: arc,
                        },
                        cost: base_cost
                            + extra_cost
                            + 4. * dist
                            + if dist > 96. { 40. } else { 0. }
                            + (arc - 0.5).abs() * 12.,
                    });
                }
            }
        }
    }
}
// A tightly packed parallel bundle may need a diagonal, local leader. Only
// search this larger neighborhood when ordinary automatic slots are all blocked.
fn nearby_callouts(f: &Feature, index: &CaptionIndex<'_>) -> Vec<Candidate> {
    let w = f.width;
    let h = text_height(&f.text);
    let mut out = Vec::new();
    for arc in [0.15, 0.35, 0.5, 0.65, 0.85] {
        let anchor = crate::render::at_arc(&f.route, arc);
        // Offsets are measured from the caption's half extent, so `gap` is the
        // clear distance between the anchor and the nearest caption face.
        for gap in [
            6., 14., 20., 24., 28., 34., 40., 44., 64., 68., 84., 96., 116., 128., 148.,
        ] {
            for (dx, dy) in [
                (0.0_f64, -1.),
                (1., -1.),
                (1., 0.),
                (1., 1.),
                (0., 1.),
                (-1., 1.),
                (-1., 0.),
                (-1., -1.),
            ] {
                let bounds = Rect::new(
                    anchor.x + dx * (w * 0.5 + gap),
                    anchor.y + dy * (h * 0.5 + gap),
                    w,
                    h,
                );
                // Both directions share the same non-inline body and
                // the usual eight-unit port clearance. Avoid allocating
                // either candidate if that rectangle is blocked.
                if !index.clear_of_routes(bounds.inflate(2.), 8., None) {
                    continue;
                }
                let dist = bounds.center().distance(anchor);
                if dist > 160. + 1e-6 {
                    continue;
                }
                let edge_gap = box_to_point_dist(bounds, anchor);
                // A diagonal sample can leave the anchor at a crossing far
                // from the words. When this becomes an adjacent caption,
                // attach it directly under its center on the same run.
                if edge_gap <= 14.
                    && let Some(horizontal) = f.route.windows(2).find_map(|seg| {
                        let (a, b) = (seg[0], seg[1]);
                        let horizontal = (a.y - b.y).abs() < 1e-6;
                        let (u, v, offset, t, low, high) = if horizontal {
                            (
                                a.x,
                                b.x,
                                anchor.y - a.y,
                                anchor.x,
                                bounds.left(),
                                bounds.right(),
                            )
                        } else if (a.x - b.x).abs() < 1e-6 {
                            (
                                a.y,
                                b.y,
                                anchor.x - a.x,
                                anchor.y,
                                bounds.top(),
                                bounds.bottom(),
                            )
                        } else {
                            return None;
                        };
                        let (start, end) = (u.min(v), u.max(v));
                        (offset.abs() < 1e-3
                            && t >= start - 1e-3
                            && t <= end + 1e-3
                            && low >= start - 8.
                            && high <= end + 8.)
                            .then_some(horizontal)
                    })
                {
                    let anchor = if horizontal {
                        Point::new(bounds.x, anchor.y)
                    } else {
                        Point::new(anchor.x, bounds.y)
                    };
                    out.push(Candidate {
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: false,
                            callout: false,
                            orthogonal_leader: false,
                            horizontal,
                            slide: arc,
                        },
                        cost: 40. + 2. * edge_gap + (arc - 0.5).abs() * 12.,
                    });
                    continue;
                }
                if gap < 16. {
                    continue;
                }
                for horizontal in [false, true] {
                    out.push(Candidate {
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: false,
                            callout: true,
                            orthogonal_leader: true,
                            horizontal,
                            slide: arc,
                        },
                        cost: 180.
                            + 4. * dist
                            + if dist > 96. { 40. } else { 0. }
                            + (arc - 0.5).abs() * 12.,
                    });
                }
            }
        }
    }
    out
}
fn intervenes(route: &Route, feature: &str, path: &[Point]) -> bool {
    route.edge != feature
        && path.windows(2).any(|p| {
            route
                .points
                .windows(2)
                .any(|q| segments_intersect(p[0], p[1], q[0], q[1]))
        })
}

/// A parallel line can turn just before the center of a long caption.
/// Test the strip between the text and its shaft, ignoring contacts
/// confined to the outer padding at the ends of a line of text.
fn separates(label: &LabelPlacement, a: Point, b: Point) -> bool {
    let r = label.bounds;
    let (start, end, lo, hi, anchor, center, p, q) = if label.horizontal {
        (a.x, b.x, r.left(), r.right(), label.anchor.y, r.y, a.y, b.y)
    } else {
        (a.y, b.y, r.top(), r.bottom(), label.anchor.x, r.x, a.x, b.x)
    };
    (p - q).abs() < 1e-6
        && p > anchor.min(center) + 1e-6
        && p < anchor.max(center) - 1e-6
        && start.min(end) < hi - 6.
        && start.max(end) > lo + 6.
}

/// An intervening connector can touch the mark itself or separate the
/// words from their line outside the center of a long caption.
pub(crate) fn blocks_mark(r: &Route, label: &LabelPlacement) -> bool {
    if label.knockout || r.edge == label.feature {
        return false;
    }
    if label.callout {
        return intervenes(r, &label.feature, &leader_path(label));
    }
    // Include the side of the dot facing away from the words.
    let mark = Rect::new(label.anchor.x, label.anchor.y, 0., 0.).inflate(MARK_CLEARANCE);
    intervenes(r, &label.feature, &[label.anchor, label.bounds.center()])
        || r.points
            .windows(2)
            .any(|p| mark.blocks(p[0], p[1]) || separates(label, p[0], p[1]))
}

/// A label can clear every line and still appear to belong to the wrong
/// connector. Trace the visual association back to its attachment point.
pub(crate) fn interrupted(l: &Layout, label: &LabelPlacement) -> bool {
    if label.knockout || !l.routes.contains_key(&label.feature) {
        return false;
    }
    if label.callout {
        let leader = leader_path(label);
        l.routes
            .values()
            .any(|r| intervenes(r, &label.feature, &leader))
    } else {
        l.routes.values().any(|r| blocks_mark(r, label))
    }
}

// A caption between parallel lines should sit visibly closer to its
// own. With wide text on a vertical shaft the right and left edges
// of the lettering can be much closer to the midpoint than the box.
pub(crate) fn far_side(anchor: Point, center: Point) -> [Point; 2] {
    let dx = center.x - anchor.x;
    let dy = center.y - anchor.y;
    let ratio: f64 = if dx.abs() > dy.abs() { 1.4 } else { 1.2 };
    let scale = ratio.max(1. + 5. / dx.hypot(dy).max(1.));
    [center, center.offset(scale * dx, scale * dy)]
}

// The clearance envelope is deliberately generous. For an adjacent
// caption beside a vertical stroke, compare gaps using a typical painted
// width. Keep the full conservative bounds for every collision check.
fn text_gap(label: &LabelPlacement) -> Option<(Rect, f64)> {
    if label.horizontal {
        return None;
    }
    let r = label.bounds;
    let ink = Rect::new(
        r.x,
        r.y,
        ((r.w - 2. * CAPTION_PADDING) * 0.76).max(1.),
        (r.h - 4.).max(1.),
    );
    Some((ink, box_to_point_dist(ink, label.anchor)))
}

fn ambiguous(l: &Layout, label: &LabelPlacement) -> bool {
    let probe = far_side(label.anchor, label.bounds.center());
    let near = text_gap(label);
    l.routes.values().any(|r| {
        r.edge != label.feature
            && (intervenes(r, &label.feature, &probe)
                || near.is_some_and(|(ink, gap)| {
                    r.points.windows(2).any(|p| {
                        let run = crate::spatial::span(p[0], p[1]);
                        run.intersects(ink.inflate(gap + 5.)) && rectangle_sdf(ink, run) < gap + 5.
                    })
                }))
    })
}

/// A label can lose its association when it sits too far from the
/// connector or midway between two parallel lines.
pub(crate) fn detached(l: &Layout, label: &LabelPlacement) -> bool {
    !label.callout
        && !label.knockout
        && l.routes.contains_key(&label.feature)
        && (box_to_point_dist(label.bounds, label.anchor) > 18. + 1e-6 || ambiguous(l, label))
}

/// Compare in order of severity. A leader is preferable to a caption
/// attached across some other wire, even if both have clear text boxes.
pub(crate) fn caption_defects(l: &Layout) -> [usize; 3] {
    let mut counts = [0; 3];
    for label in &l.labels {
        counts[0] += interrupted(l, label) as usize;
        counts[1] += label.callout as usize;
        counts[2] += detached(l, label) as usize;
    }
    counts
}

fn candidate_penalty(
    c: &Candidate,
    f: &Feature,
    scene: &SceneGraph,
    l: &Layout,
    index: &CaptionIndex<'_>,
    prior_none: bool,
) -> f64 {
    // A cross-group route may have a long horizontal run inside its
    // destination. A caption entirely on that run reads locally too.
    let is_edge = l.routes.contains_key(&f.id);
    let mut pen = if f.crossed.iter().any(|id| {
        let wall = l.nodes[*id];
        wall.intersects(c.label.bounds)
            && (!c.label.horizontal
                || !wall.contains(c.label.anchor)
                || !wall.inflate(-6.).encloses(c.label.bounds))
    }) {
        48.
    } else {
        0.
    };
    if f.position.is_none() && !f.ignore.is_empty() {
        // Use the same painted clearance on both sides of a box. A
        // compact plain caption can fit where a flow badge cannot.
        let painted = node_clearance(&c.label, scene);
        for id in &f.ignore {
            if scene.node(id).is_some_and(|n| n.container) {
                let wall = l.nodes[*id];
                if !wall.encloses(painted) {
                    pen += 500.;
                } else if is_edge && !wall.inflate(-4.).encloses(c.label.bounds) {
                    pen += 10.;
                }
            }
        }
    }
    if f.position.is_none() && (c.label.callout || (!c.label.knockout && is_edge)) {
        let tether = [c.label.anchor, c.label.bounds.center()];
        let mut path_storage = [Point::default(); 3];
        let path: &[Point] = if c.label.callout {
            leader_vertices(&c.label, &mut path_storage)
        } else {
            &tether
        };
        pen += index.intervening(&f.id, path) as f64 * 600.;
        if !c.label.callout {
            // Prefer the outside band or an inset on the correct shaft.
            let [anchor, center] = tether;
            if index.intervening(&f.id, &far_side(anchor, center)) != 0 {
                pen += 84.;
            }
            // Text centered between two boxes can suggest a link between
            // them even though its shaft runs entirely outside both. Give
            // that caption room on the other side of the shaft.
            let r = c.label.bounds;
            let slot = if c.label.horizontal {
                Rect::new(r.x, r.y, r.w + 48., 0.)
            } else {
                Rect::new(r.x, r.y, 0., r.h + 48.)
            };
            if index
                .bodies
                .hits(slot)
                .filter(|hit| {
                    let b = hit.bounds;
                    !scene.nodes[hit.id].container
                        && if c.label.horizontal {
                            (b.y - anchor.y).abs() > b.h * 0.5
                        } else {
                            (b.x - anchor.x).abs() > b.w * 0.5
                        }
                })
                .nth(1)
                .is_some()
            {
                pen += 16. + if c.label.horizontal { r.h } else { r.w };
            }
            // Sliding along a shaft is cheap. Keep text away from the
            // other arm of a crossing so the association stays clear.
            let ink = text_gap(&c.label);
            let band = r.inflate(ink.map_or(18., |(_, gap)| (gap + 10.).max(18.)));
            let mut near: f64 = 0.;
            for route in index.nearby(band).filter(|r| r.edge != f.id) {
                for p in route.points.windows(2) {
                    if separates(&c.label, p[0], p[1]) {
                        near = 600.;
                    } else if segment_hits(p[0], p[1], band) {
                        let parallel = ((p[0].y - p[1].y).abs() < 1e-6) == c.label.horizontal;
                        if let Some((ink, gap)) = ink {
                            let other = rectangle_sdf(ink, crate::spatial::span(p[0], p[1]));
                            near = near.max(((gap + 10. - other) * 8.).clamp(0., 128.));
                        }
                        if segment_hits(p[0], p[1], r.inflate(18.)) {
                            near = near.max(if parallel { 3. } else { 10. });
                        }
                    }
                }
            }
            pen += near;
        }
        if c.label.callout {
            let container_punches = index
                .bodies
                .hits(path_bounds(path).inflate(2e-6))
                .filter(|hit| {
                    scene.nodes[hit.id].container && {
                        let r = hit.bounds;
                        path.windows(2)
                            .any(|lp| r.contains(lp[0]) != r.contains(lp[1]))
                    }
                })
                .count();
            pen += container_punches as f64 * 240.;
            if prior_none {
                let leader_len: f64 = path.windows(2).map(|p| p[0].distance(p[1])).sum();
                pen += 0.8 * leader_len;
            }
        }
    }
    pen
}
fn candidate_valid(
    c: &Candidate,
    f: &Feature,
    scene: &SceneGraph,
    l: &Layout,
    index: &CaptionIndex<'_>,
    prior_none: bool,
    (port_box, leader_node_pad): (f64, f64),
) -> bool {
    let stable_leader = prior_none
        || !leader_spans(leader_vertices(&c.label, &mut [Point::default(); 3])).any(|(p, q)| {
            scene.nodes.iter().any(|n| {
                !f.ignore.contains(&n.id.as_str())
                    && !f.crossed.contains(&n.id.as_str())
                    && segment_hits(p, q, l.nodes[&n.id].inflate(leader_node_pad))
            })
        });
    stable_leader && valid_with_port_box(&c.label, f, scene, index, port_box)
}
fn dense_callout_ring(f: &Feature, scene: &SceneGraph, radii: &[f64]) -> Vec<Candidate> {
    let w = f.width;
    let h = text_height(&f.text);
    let is_port = f.id.contains('#') && scene.edge(&f.id).is_none();
    let mut out = Vec::new();
    let anchors: Vec<(f64, Point)> = if is_port && f.route.len() == 2 {
        vec![(0.5, f.route[1])]
    } else {
        [0.5, 0.35, 0.65, 0.2, 0.8]
            .into_iter()
            .map(|arc| (arc, crate::render::at_arc(&f.route, arc)))
            .collect()
    };
    for (arc, anchor) in anchors {
        if !is_port && is_vertical_at_arc(&f.route, arc) {
            push_vertical_edge_callouts(f, anchor, (w, h), arc, 200., true, &mut out);
        }
        for &radius in radii {
            for k in 0..12 {
                let angle = (k as f64) * std::f64::consts::TAU / 12.;
                let dx = cos(angle);
                let dy = sin(angle);
                let bounds = Rect::new(anchor.x + dx * radius, anchor.y + dy * radius, w, h);
                let dist = bounds.center().distance(anchor);
                if dist > 160. {
                    continue;
                }
                for (orthogonal, extra_cost) in [(false, 0.), (true, 2.)] {
                    out.push(Candidate {
                        label: LabelPlacement {
                            feature: f.id.clone(),
                            text: f.text.clone(),
                            bounds,
                            anchor,
                            knockout: false,
                            callout: true,
                            orthogonal_leader: orthogonal,
                            horizontal: dx.abs() >= dy.abs(),
                            slide: arc,
                        },
                        cost: 200.
                            + extra_cost
                            + 4. * dist
                            + if dist > 96. { 40. } else { 0. }
                            + (arc - 0.5).abs() * 12.,
                    });
                }
            }
        }
    }
    out
}
/// Snug local pockets around every route segment: caption centres snapped so
/// the caption clearance just touches nearby route segments, node faces and
/// port boxes. Dense cyclic layouts often leave exactly one caption-high band
/// between two parallel routes, which fixed-radius rings step over.
fn pocket_candidates(f: &Feature, scene: &SceneGraph, l: &Layout) -> Vec<Candidate> {
    const REACH: f64 = 156.;
    const KEEP: usize = 24;
    let w = f.width;
    let h = text_height(&f.text);
    let lengths: Vec<f64> = f.route.windows(2).map(|p| p[0].distance(p[1])).collect();
    let total = lengths.iter().sum::<f64>().max(1e-9);
    let mut anchors: Vec<(f64, Point)> = Vec::new();
    let mut arc = 0.;
    for (i, p) in f.route.windows(2).enumerate() {
        let len = lengths[i];
        if len > 1e-6 {
            for t in [0.5, 0.25, 0.75] {
                anchors.push((
                    (arc + len * t) / total,
                    Point::new(
                        p[0].x + (p[1].x - p[0].x) * t,
                        p[0].y + (p[1].y - p[0].y) * t,
                    ),
                ));
            }
        }
        arc += len;
    }
    let solid: Vec<Rect> = scene
        .nodes
        .iter()
        .filter(|n| !n.container)
        .map(|n| l.nodes[&n.id])
        .collect();
    let segments: Vec<(Point, Point)> = l
        .routes
        .values()
        .flat_map(|r| r.points.windows(2).map(|p| (p[0], p[1])))
        .collect();
    let mut out = Vec::new();
    for (slide, anchor) in anchors {
        let region = Rect::new(anchor.x, anchor.y, 2. * REACH + 2. * w, 2. * REACH + 2. * h);
        let near_solid: Vec<Rect> = solid
            .iter()
            .copied()
            .filter(|r| region.intersects(*r))
            .collect();
        let near_segments: Vec<(Point, Point)> = segments
            .iter()
            .copied()
            .filter(|&(a, b)| segment_hits(a, b, region))
            .collect();
        let mut xs = vec![anchor.x, anchor.x - w / 2. - 8., anchor.x + w / 2. + 8.];
        let mut ys = vec![anchor.y, anchor.y - h / 2. - 8., anchor.y + h / 2. + 8.];
        let mut raw_xs = vec![anchor.x];
        let mut raw_ys = vec![anchor.y];
        let add_x = |x: f64, xs: &mut Vec<f64>| {
            xs.push(x - w / 2. - 2.);
            xs.push(x + w / 2. + 2.);
        };
        let add_y = |y: f64, ys: &mut Vec<f64>| {
            ys.push(y - h / 2. - 2.);
            ys.push(y + h / 2. + 2.);
        };
        for r in &near_solid {
            add_x(r.left(), &mut xs);
            add_x(r.right(), &mut xs);
            add_y(r.top(), &mut ys);
            add_y(r.bottom(), &mut ys);
            raw_xs.push(r.left());
            raw_xs.push(r.right());
            raw_ys.push(r.top());
            raw_ys.push(r.bottom());
        }
        for &(a, b) in &near_segments {
            if (a.x - b.x).abs() < 1e-6 {
                add_x(a.x, &mut xs);
                raw_xs.push(a.x);
            }
            if (a.y - b.y).abs() < 1e-6 {
                add_y(a.y, &mut ys);
                raw_ys.push(a.y);
            }
        }
        for p in l.ports.values() {
            if region.contains(p.point) {
                add_x(p.point.x - 4., &mut xs);
                add_x(p.point.x + 4., &mut xs);
                add_y(p.point.y - 4., &mut ys);
                add_y(p.point.y + 4., &mut ys);
                raw_xs.push(p.point.x);
                raw_ys.push(p.point.y);
            }
        }
        raw_xs.stable_sort_by(|a, b| a.total_cmp(b));
        raw_xs.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        for pair in raw_xs.windows(2) {
            let mid = (pair[0] + pair[1]) / 2.;
            if (mid - anchor.x).abs() <= REACH {
                xs.push(mid);
            }
        }
        for &ox in &raw_xs {
            let mid = (anchor.x + ox) / 2.;
            if (mid - anchor.x).abs() <= REACH {
                xs.push(mid);
            }
        }
        raw_ys.stable_sort_by(|a, b| a.total_cmp(b));
        raw_ys.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        for pair in raw_ys.windows(2) {
            let mid = (pair[0] + pair[1]) / 2.;
            if (mid - anchor.y).abs() <= REACH {
                ys.push(mid);
            }
        }
        for &oy in &raw_ys {
            let mid = (anchor.y + oy) / 2.;
            if (mid - anchor.y).abs() <= REACH {
                ys.push(mid);
            }
        }
        let nearest = |values: &mut Vec<f64>, centre: f64| {
            values.retain(|v| (v - centre).abs() <= REACH);
            values.stable_sort_by(|a, b| (a - centre).abs().total_cmp(&(b - centre).abs()));
            let mut kept: Vec<f64> = Vec::new();
            for &v in values.iter() {
                if kept.iter().all(|k| (k - v).abs() > 0.25) {
                    kept.push(v);
                }
                if kept.len() == KEEP {
                    break;
                }
            }
            *values = kept;
        };
        nearest(&mut xs, anchor.x);
        nearest(&mut ys, anchor.y);
        for &y in &ys {
            if let Some(slot) = f.slot.as_deref()
                && ((slot == "above" && y >= anchor.y) || (slot == "below" && y <= anchor.y))
            {
                continue;
            }
            for &x in &xs {
                let bounds = Rect::new(x, y, w, h);
                let dist = bounds.center().distance(anchor);
                let r = bounds.inflate(2.);
                if dist > REACH
                    || r.contains(anchor)
                    || near_solid.iter().any(|n| r.intersects(*n))
                    || near_segments.iter().any(|&(a, b)| r.blocks(a, b))
                {
                    continue;
                }
                let gap = box_to_point_dist(bounds, anchor);
                let label = LabelPlacement {
                    feature: f.id.clone(),
                    text: f.text.clone(),
                    bounds,
                    anchor,
                    knockout: false,
                    callout: false,
                    orthogonal_leader: false,
                    horizontal: (anchor.y - y).abs() < 1e-6,
                    slide,
                };
                if gap <= 14. {
                    out.push(Candidate {
                        label,
                        cost: 60. + 2. * gap + (slide - 0.5).abs() * 12.,
                    });
                    continue;
                }
                for (orthogonal_leader, extra) in [(true, 0.), (false, 2.)] {
                    let mut label = label.clone();
                    label.callout = true;
                    label.orthogonal_leader = orthogonal_leader;
                    out.push(Candidate {
                        label,
                        cost: 200.
                            + extra
                            + 4. * dist
                            + if dist > 96. { 40. } else { 0. }
                            + (slide - 0.5).abs() * 12.,
                    });
                }
            }
        }
    }
    out
}
const RETRY_PER_FEATURE: usize = 32;
const RETRY_BUDGET: usize = 2_500;
#[allow(clippy::too_many_arguments)]
fn retry_component(
    component: &[usize],
    features: &[Feature],
    scene: &SceneGraph,
    l: &Layout,
    obstacles: &CaptionIndex<'_>,
    prior_none: bool,
    already_selected: &[usize],
    by_feature: &mut [Vec<usize>],
    all: &mut Vec<Candidate>,
) -> Vec<usize> {
    let (core_left, core_right) = core_x_span(l);
    let attempts: [(&[f64], f64, f64); 2] = [
        (&[36., 56., 80., 96., 120., 144., 158.], 8., 4.),
        (&[28., 44., 64., 88., 112., 136., 152., 159.], 2., 0.),
    ];
    for (radii, port_box, leader_node_pad) in attempts {
        for &fi in component {
            let f = &features[fi];
            if f.position.is_some() {
                continue;
            }
            // Validate ring candidates cheapest-first and keep at most
            // RETRY_PER_FEATURE obstacle-free additions per feature.
            let mut ring = dense_callout_ring(f, scene, radii);
            ring.stable_sort_by(|a, b| a.cost.total_cmp(&b.cost));
            let mut added = 0usize;
            for mut c in ring {
                if added >= RETRY_PER_FEATURE {
                    break;
                }
                if candidate_valid(
                    &c,
                    f,
                    scene,
                    l,
                    obstacles,
                    prior_none,
                    (port_box, leader_node_pad),
                ) && already_selected
                    .iter()
                    .all(|&sel| !conflict(&all[sel].label, &c.label))
                {
                    c.cost += candidate_penalty(&c, f, scene, l, obstacles, prior_none)
                        + horizontal_overhang_penalty(c.label.bounds, core_left, core_right);
                    by_feature[fi].push(all.len());
                    all.push(c);
                    added += 1;
                }
            }
            let min_cost = by_feature[fi]
                .iter()
                .map(|id| all[*id].cost)
                .reduce(f64::min)
                .unwrap_or(0.);
            if min_cost < 0. {
                for &id in &by_feature[fi] {
                    all[id].cost -= min_cost;
                }
            }
            for &id in &by_feature[fi] {
                if all[id].cost < 0. {
                    all[id].cost = 0.;
                }
            }
            by_feature[fi].stable_sort_by(|a, b| all[*a].cost.total_cmp(&all[*b].cost));
        }
        let mut comp_entries = Vec::new();
        for &fi in component {
            for &id in &by_feature[fi] {
                comp_entries.push(Indexed {
                    id,
                    bounds: footprint(&all[id].label),
                });
            }
        }
        let mut owner = OrderedMap::new();
        for &fi in component {
            for &id in &by_feature[fi] {
                owner.insert(id, fi);
            }
        }
        let comp_index = RectIndex::bulk_load(comp_entries);
        let mut local_conflicts = vec![Vec::new(); all.len()];
        for &fi in component {
            for &id in &by_feature[fi] {
                let fp = footprint(&all[id].label);
                for hit in comp_index.hits(fp) {
                    if owner.get(&hit.id) != Some(&fi)
                        && conflict(&all[id].label, &all[hit.id].label)
                    {
                        local_conflicts[id].push(hit.id);
                    }
                }
            }
        }
        let mut sorted = component.to_vec();
        sorted.stable_sort_by_key(|fi| by_feature[*fi].len());
        let sol = select_component(
            &sorted,
            by_feature,
            all,
            &local_conflicts,
            &mut vec![0; all.len()],
            RETRY_BUDGET,
        );
        if sol.len() == component.len() {
            return sol;
        }
    }
    Vec::new()
}
// A short run in a fitted drawing can have less than the default
// six units between its port and the padded caption rectangle. Sliding
// the words along that run may keep the very same clearance. Check the
// square around each port separately, including unchanged neighbours.
fn retains_port_clearance(
    label: &LabelPlacement,
    old: &LabelPlacement,
    f: &Feature,
    index: &CaptionIndex<'_>,
) -> bool {
    if old.callout || old.knockout || label.callout || label.knockout {
        return false;
    }
    let now = clearance(label);
    index.ports.hits(now.inflate(4.)).all(|port| {
        let b = port.bounds;
        if !now.intersects(b.inflate(4.)) {
            return true;
        }
        let tip = b.center();
        let gap = |r: Rect| ((r.x - tip.x).abs() - r.w / 2.).max((r.y - tip.y).abs() - r.h / 2.);
        b.w == 0.
            && b.h == 0.
            && (Some(&tip) == f.route.first() || Some(&tip) == f.route.last())
            // A tight self-loop can enclose its own label even more
            // closely. Keep it fixed while a different label moves.
            && (label.bounds == old.bounds || gap(label.bounds) + 1e-6 >= gap(old.bounds).max(4.))
    })
}

fn valid(
    label: &LabelPlacement,
    f: &Feature,
    scene: &SceneGraph,
    index: &CaptionIndex<'_>,
) -> bool {
    valid_with_port_box(label, f, scene, index, 8.)
}
fn valid_with_port_box(
    label: &LabelPlacement,
    f: &Feature,
    scene: &SceneGraph,
    index: &CaptionIndex<'_>,
    port_box: f64,
) -> bool {
    clear_in_scope(label, (&f.ignore, &f.crossed), scene, index, port_box)
}
fn clear_in_scope(
    label: &LabelPlacement,
    (ignore, crossed): (&[&str], &[&str]),
    scene: &SceneGraph,
    index: &CaptionIndex<'_>,
    port_box: f64,
) -> bool {
    let r = clearance(label);
    let covered = (label.knockout && !label.callout).then_some(label.feature.as_str());
    if !index.clear_of_routes(r, port_box, covered) {
        return false;
    }
    // Many positions fail the box checks above. For the rest, reuse
    // the same vertices for collision checks and spatial queries.
    let mut buf = [Point::default(); 3];
    let path = leader_vertices(label, &mut buf);
    let body = label.bounds.inflate(-0.5);
    if leader_spans(path).any(|(p, q)| p.distance(q) > 1e-9 && segment_hits(p, q, body)) {
        return false;
    }
    let any_hits = |rect: Rect| leader_spans(path).any(|(p, q)| segment_hits(p, q, rect));
    let path_hits = |rect: Rect| path.windows(2).any(|p| segment_hits(p[0], p[1], rect));
    let node_bounds = node_clearance(label, scene);
    for hit in index
        .bodies
        .hits(footprint_for_path(r, path).union(node_bounds))
    {
        let n = &scene.nodes[hit.id];
        if ignore.contains(&n.id.as_str()) {
            if n.id != label.feature
                && let Some(header) = index.headers[hit.id]
                && (node_bounds.intersects(header) || any_hits(header))
            {
                return false;
            }
        } else if crossed.contains(&n.id.as_str()) {
            let opaque_inline_pill = !label.callout
                && (label.knockout || scene.flows.iter().any(|f| f.edges.contains(&label.feature)));
            if !opaque_inline_pill
                && node_bounds.intersects(hit.bounds)
                && !hit.bounds.inflate(-6.).encloses(node_bounds)
            {
                return false;
            }
            if let Some(header) = index.headers[hit.id]
                && (node_bounds.intersects(header) || any_hits(header))
            {
                return false;
            }
        } else if node_bounds.intersects(hit.bounds)
            || path_hits(hit.bounds)
            || (!n.container && path.len() > 1 && any_hits(node_title_rect(n, hit.bounds)))
        {
            return false;
        }
    }
    true
}
fn select_component(
    component: &[usize],
    by_feature: &[Vec<usize>],
    all: &[Candidate],
    adj: &[Vec<usize>],
    blocked: &mut [u32],
    budget: usize,
) -> Vec<usize> {
    if let [f] = component {
        return by_feature[*f].first().copied().into_iter().collect();
    }
    let sum_min_cost: f64 = component
        .iter()
        .filter_map(|&f| by_feature[f].first().map(|&id| all[id].cost))
        .sum();

    // Initial MRV greedy solution.
    let mut greedy = Vec::new();
    let mut remaining: Vec<usize> = component.to_vec();
    while !remaining.is_empty() {
        let mut min_count = usize::MAX;
        let mut best_idx = 0;
        for (idx, &f) in remaining.iter().enumerate() {
            let count = by_feature[f].iter().filter(|&&id| blocked[id] == 0).count();
            if count < min_count {
                min_count = count;
                best_idx = idx;
            }
        }
        if min_count == 0 {
            break;
        }
        let f = remaining.remove(best_idx);
        if let Some(&id) = by_feature[f].iter().find(|&&id| blocked[id] == 0) {
            greedy.push(id);
            for &other in &adj[id] {
                blocked[other] += 1;
            }
        } else {
            break;
        }
    }
    for &id in &greedy {
        for &other in &adj[id] {
            blocked[other] = 0;
        }
    }
    if greedy.len() == component.len() {
        let greedy_cost: f64 = greedy.iter().map(|&i| all[i].cost).sum();
        if greedy_cost <= sum_min_cost + 1e-6 {
            return greedy;
        }
    }
    struct Search<'a> {
        by_feature: &'a [Vec<usize>],
        all: &'a [Candidate],
        adj: &'a [Vec<usize>],
        blocked: &'a mut [u32],
        best: Vec<usize>,
        cost: f64,
        budget: usize,
        root_lower_bound: f64,
    }
    impl Search<'_> {
        fn visit(&mut self, remaining: &[usize], cost: f64, chosen: &mut Vec<usize>) {
            if self.budget == 0 || self.cost <= self.root_lower_bound + 1e-6 {
                return;
            }
            self.budget -= 1;
            if remaining.is_empty() {
                if cost < self.cost {
                    self.best = chosen.clone();
                    self.cost = cost;
                }
                return;
            }
            // Recompute the most constrained feature after every choice.
            // A cheap early caption must not strand a later feature or leave
            // a partial greedy assignment as the search's final result.
            let mut selected = 0;
            let mut min_count = usize::MAX;
            let mut lower = 0.;
            for (at, &feature) in remaining.iter().enumerate() {
                let mut count = 0usize;
                let mut cheapest = f64::INFINITY;
                for &id in &self.by_feature[feature] {
                    if self.blocked[id] == 0 {
                        if count == 0 {
                            cheapest = self.all[id].cost;
                        }
                        count += 1;
                    }
                }
                if count == 0 {
                    return;
                }
                lower += cheapest;
                if count < min_count {
                    min_count = count;
                    selected = at;
                }
            }
            if cost + lower >= self.cost {
                return;
            }
            let target_feature = remaining[selected];
            let choices: Vec<usize> = self.by_feature[target_feature]
                .iter()
                .copied()
                .filter(|&id| self.blocked[id] == 0)
                .collect();
            let mut next = Vec::with_capacity(remaining.len() - 1);
            for (at, &f) in remaining.iter().enumerate() {
                if at != selected {
                    next.push(f);
                }
            }
            for id in choices {
                if cost + self.all[id].cost >= self.cost {
                    break;
                }
                chosen.push(id);
                for &other in &self.adj[id] {
                    self.blocked[other] += 1;
                }
                self.visit(&next, cost + self.all[id].cost, chosen);
                for &other in &self.adj[id] {
                    self.blocked[other] -= 1;
                }
                chosen.pop();
            }
        }
    }
    let cost = if greedy.len() == component.len() {
        greedy.iter().map(|&i| all[i].cost).sum()
    } else {
        f64::INFINITY
    };
    let mut search = Search {
        by_feature,
        all,
        adj,
        blocked,
        best: if greedy.len() == component.len() {
            greedy
        } else {
            Vec::new()
        },
        cost,
        budget,
        root_lower_bound: sum_min_cost,
    };
    search.visit(component, 0., &mut Vec::new());
    search.best
}
/// Respect hard breaks, then minimize line count and the squared widths of
/// those lines. At equal count the total advance is fixed, so the secondary
/// objective minimizes variance. This keeps suffixes with a neighboring word.
/// Only examine words that fit on one line, plus single unbreakable tokens.
pub(crate) fn wrap_text(text: &str, width: f64) -> String {
    if text_width(text) <= width {
        return text.to_owned();
    }
    let mut result = String::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            result.push('\n');
        }
        if text_width(line) <= width {
            result.push_str(line);
            continue;
        }
        let words: Vec<_> = line.split_whitespace().collect();
        let widths: Vec<_> = words.iter().map(|w| text_width(w)).collect();
        let space = text_width(" ");
        let mut best = vec![(0usize, 0., 0usize); words.len() + 1];
        for start in (0..words.len()).rev() {
            best[start].0 = usize::MAX;
            let mut span = 0.;
            for end in start..words.len() {
                span += widths[end];
                if end > start && span > width + 1e-6 {
                    break;
                }
                let (lines, cost, _) = best[end + 1];
                let next = (lines + 1, cost + span * span);
                if next < (best[start].0, best[start].1) {
                    best[start] = (next.0, next.1, end + 1);
                }
                span += space;
            }
        }
        let mut start = 0;
        while start < words.len() {
            let end = best[start].2;
            if start > 0 {
                result.push('\n');
            }
            result.push_str(&words[start..end].join(" "));
            start = end;
        }
    }
    result
}
pub(crate) fn node_title(node: &Node) -> String {
    if matches!(node.shape.as_str(), "initial" | "final") {
        return String::new();
    }
    if matches!(node.shape.as_str(), "history" | "deep_history")
        && (node.label.is_empty()
            || node.label == node.id
            || node.id.rsplit('.').next().is_some_and(|s| s == node.label))
    {
        return if node.shape == "history" { "H" } else { "H*" }.into();
    }
    if crate::highlight::has_code_blocks(&node.label) {
        return crate::highlight::extract_title(&node.label);
    }
    if node.container {
        node.label.clone()
    } else {
        wrap_text(&node.label, 180.)
    }
}
pub(crate) fn connection_text(scene: &SceneGraph, edge: &Edge) -> String {
    let badge = crate::render::flow_caption(scene, edge);
    wrap_text(badge.as_deref().unwrap_or_else(|| edge.caption()), 180.)
}
pub fn text_height(text: &str) -> f64 {
    text.split('\n').count() as f64 * 18. + 6.
}
pub fn text_width(text: &str) -> f64 {
    text.split('\n')
        .map(|line| {
            line.chars()
                .map(|c| match c {
                    'W' | '@' | '%' => 13.,
                    'M' => 12.5,
                    'm' => 12.,
                    'w' => 11.,
                    'i' | 'l' | 'j' | 'f' | 't' | 'r' => 5.5,
                    'I' => 6.,
                    '.' | ',' | ':' | ';' | '!' | '\'' | ' ' => 4.5,
                    '=' | '+' | '^' | '~' | '<' | '>' => 11.5,
                    // At 15–16px most Cyrillic letters have a similar
                    // advance to Latin ones. A full-width fallback leaves
                    // a visible gap between side captions and their stems.
                    'Ж' | 'Щ' | 'Ш' | 'Ю' => 17.5,
                    'Ы' | 'М' | 'Ф' | 'Ъ' | 'щ' | 'ш' | 'ж' => 14.5,
                    'А'..='Я' | 'Ё' | 'ф' | 'ю' | 'ы' => 12.5,
                    'м' | 'д' | 'ъ' | 'ц' => 11.,
                    'а'..='я' | 'ё' => 9.5,
                    c if c.is_ascii() => 10.,
                    _ => 16.,
                })
                .sum::<f64>()
                * 15.
                / 13.
        })
        .fold(0., f64::max)
}
/// Exact signed distance between axis-aligned rectangles (negative under overlap).
pub fn rectangle_sdf(a: Rect, b: Rect) -> f64 {
    let dx = (a.x - b.x).abs() - (a.w + b.w) / 2.;
    let dy = (a.y - b.y).abs() - (a.h + b.h) / 2.;
    dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.)
}
// Each clearance penalty depends only on the relative displacement of
// two centers. Differentiate the smoothed rectangle distance once in
// (dx, dy), then scatter equal and opposite forces into the two active
// coordinates. Work per contact is independent of the number of labels.
fn contact(a: Rect, b: Rect, target: f64) -> (f64, Point) {
    let smooth_abs = |v: f64| (v * v + 1e-6).sqrt();
    let (x, y) = (a.x - b.x, a.y - b.y);
    let (ax, ay) = (smooth_abs(x), smooth_abs(y));
    let (dx, dy) = (ax - (a.w + b.w) * 0.5, ay - (a.h + b.h) * 0.5);
    let (px, sx) = solver::softplus(dx, 2.);
    let (py, sy) = solver::softplus(dy, 2.);
    let outside = (px * px + py * py + 1e-8).sqrt();
    let delta = dx - dy;
    let arc = smooth_abs(delta);
    let m = (dx + dy + arc) * 0.5;
    let (pm, sm) = solver::softplus(m, 2.);
    let distance = outside + (m - pm);
    let (p, s) = solver::softplus(target - distance, 2.);
    let k = -2. * p * s;
    let gx = (px * sx / outside + (1. - sm) * 0.5 * (1. + delta / arc)) * x / ax;
    let gy = (py * sy / outside + (1. - sm) * 0.5 * (1. - delta / arc)) * y / ay;
    (p * p, Point::new(k * gx, k * gy))
}

struct Slide<'a> {
    feature: &'a str,
    rect: Rect,
    x_axis: bool,
    obstacles: Vec<(Rect, f64)>,
}

impl Slide<'_> {
    fn component(&self, p: Point) -> f64 {
        if self.x_axis { p.x } else { p.y }
    }
}

fn displacements(
    slides: &[Slide<'_>],
    bounds: &[(f64, f64)],
    steps: usize,
    stiffness: f64,
    target: f64,
    radius: f64,
) -> Vec<f64> {
    let n = slides.len();
    // The neighborhood is fixed by the motion limits, for every trial
    // step of the line search. Preserve the original summation order.
    let mut pairs = vec![Vec::new(); n];
    for (i, a) in slides.iter().enumerate() {
        let region = a.rect.inflate(radius);
        for (j, b) in slides.iter().enumerate().skip(i + 1) {
            if a.feature != b.feature && region.intersects(b.rect) {
                pairs[i].push(j);
            }
        }
    }
    solver::lbfgs_eval(&vec![0.; n], bounds, steps, |vars| {
        let mut energy = Dual::constant(0., n);
        let mut rects = Vec::with_capacity(n);
        for (i, slide) in slides.iter().enumerate() {
            let mut r = slide.rect;
            if slide.x_axis {
                r.x += vars[i]
            } else {
                r.y += vars[i]
            }
            rects.push(r);
            energy.value += vars[i] * vars[i] * stiffness;
            energy.gradient[i] = 2. * vars[i] * stiffness;
        }
        for (i, slide) in slides.iter().enumerate() {
            for &(obs, gap) in &slide.obstacles {
                let (value, grad) = contact(rects[i], obs, gap);
                energy.value += value;
                energy.gradient[i] += slide.component(grad);
            }
            for &j in &pairs[i] {
                let (value, grad) = contact(rects[i], rects[j], target);
                energy.value += value;
                energy.gradient[i] += slide.component(grad);
                energy.gradient[j] -= slides[j].component(grad);
            }
        }
        energy
    })
}

#[cfg(test)]
fn smooth_sdf_dual(ax: &Dual, ay: &Dual, a: Rect, bx: &Dual, by: &Dual, b: Rect) -> Dual {
    let n = ax.gradient.len();
    let c = |v| Dual::constant(v, n);
    let abs = |z: Dual| z.square().add(&c(1e-6)).sqrt();
    let dx = abs(ax.sub(bx)).sub(&c((a.w + b.w) / 2.));
    let dy = abs(ay.sub(by)).sub(&c((a.h + b.h) / 2.));
    let px = dx.softplus(2.);
    let py = dy.softplus(2.);
    let outside = px.square().add(&py.square()).add(&c(1e-8)).sqrt();
    let max = dx.add(&dy).add(&abs(dx.sub(&dy))).scale(0.5);
    outside.add(&max.sub(&max.softplus(2.)))
}
fn segment_rect(a: Point, b: Point) -> Option<Rect> {
    if a.distance(b) < 1e-6 {
        return None;
    }
    Some(Rect::new(
        (a.x + b.x) / 2.,
        (a.y + b.y) / 2.,
        (a.x - b.x).abs().max(2.),
        (a.y - b.y).abs().max(2.),
    ))
}
// Compute titles and port geometry once for each polish pass. Container
// title placement can examine every north port on the drawing.
fn fixed_obstacles<'a>(
    scene: &'a SceneGraph,
    l: &'a Layout,
    shape_gap: f64,
    headers: Option<&[Option<Rect>]>,
) -> Vec<(&'a str, Rect, f64)> {
    let mut fixed = Vec::new();
    for (i, node) in scene.nodes.iter().enumerate() {
        let nr = l.nodes[&node.id];
        if node.container {
            let header = match headers {
                Some(all) => all[i],
                None => container_header_rect_with_ports(node, nr, &l.ports),
            };
            if let Some(hr) = header {
                fixed.push((node.id.as_str(), hr, 6.));
            }
        } else {
            fixed.push(("", nr, shape_gap));
            if let Some(title) = sql_table_title_rect(node, nr) {
                fixed.push((node.id.as_str(), title, shape_gap));
            }
        }
    }
    for (key, port) in &l.ports {
        fixed.push((key, Rect::new(port.point.x, port.point.y, 8., 8.), 6.));
    }
    fixed
}

fn nearby_obstacles(fixed: &[(&str, Rect, f64)], feature: &str, region: Rect) -> Vec<(Rect, f64)> {
    let mut nearby = Vec::new();
    for &(key, rect, target) in fixed {
        if region.intersects(rect) && key != feature {
            nearby.push((rect, target));
        }
    }
    nearby
}

fn polish(
    labels: &mut [LabelPlacement],
    scene: &SceneGraph,
    l: &Layout,
    o: &LayoutOptions,
    index: &CaptionIndex<'_>,
) {
    if labels.is_empty() || o.polish_steps == 0 {
        return;
    }
    let original = labels.to_vec();
    let n = labels.len();
    let manual: Vec<bool> = labels
        .iter()
        .map(|label| {
            scene.edge(&label.feature).is_some_and(|edge| {
                effective_annotations(scene, &edge.id, &edge.annotations, o.variant.as_deref())
                    .iter()
                    .any(|a| {
                        a.name == "label"
                            && (a.attrs.contains_key("x") || a.attrs.contains_key("y"))
                    })
            })
        })
        .collect();
    let bounds: Vec<_> = labels
        .iter()
        .enumerate()
        .map(|(i, a)| {
            if a.callout || manual[i] {
                (0., 0.)
            } else {
                (-6., 6.)
            }
        })
        .collect();
    let mut fixed = fixed_obstacles(scene, l, 6., Some(&index.headers));
    for (eid, route) in &l.routes {
        for pair in crate::routing::coalesced(&route.points).windows(2) {
            if let Some(rect) = segment_rect(pair[0], pair[1]) {
                fixed.push((eid, rect, 6.));
            }
        }
    }
    let slides: Vec<_> = original
        .iter()
        .map(|label| Slide {
            feature: &label.feature,
            rect: label.bounds,
            x_axis: label.horizontal,
            obstacles: nearby_obstacles(&fixed, &label.feature, label.bounds.inflate(28.)),
        })
        .collect();
    let result = displacements(&slides, &bounds, o.polish_steps, 0.1, 6., 28.);
    for i in 0..n {
        if manual[i] {
            continue;
        }
        let mut candidate = labels[i].clone();
        if candidate.horizontal {
            candidate.bounds.x += result[i];
        } else {
            candidate.bounds.y += result[i];
        }
        let (ignore, crossed) = feature_scopes(scene, &candidate.feature);
        let f = Feature {
            width: candidate.bounds.w,
            id: candidate.feature.clone(),
            text: candidate.text.clone(),
            route: Vec::new(),
            ignore,
            crossed,
            slot: None,
            slide: None,
            position: None,
        };
        if valid(&candidate, &f, scene, index)
            && labels
                .iter()
                .enumerate()
                .all(|(j, b)| i == j || !conflict(&candidate, b))
        {
            labels[i] = candidate;
        }
    }
}

pub(crate) fn interior_micro_jog_count(pts: &[Point], threshold: f64) -> usize {
    short_runs(pts, threshold).0
}

fn short_runs(pts: &[Point], threshold: f64) -> (usize, f64) {
    let mut count = 0;
    let mut shortest = threshold;
    for w in crate::routing::coalesced(pts).windows(4) {
        let len = w[1].distance(w[2]);
        if len < threshold {
            count += 1;
            shortest = shortest.min(len);
        }
    }
    (count, shortest)
}

/// Polish safe floating route lanes after discrete label selection. The line search is followed
/// by exact obstacle/label checks, so a smooth approximation never weakens hard geometry.
pub fn polish_channels(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) {
    if l.labels.is_empty() || o.polish_steps == 0 {
        return;
    }
    struct Lane<'a> {
        edge: &'a str,
        index: usize,
        horizontal: bool,
        rect: Rect,
        bound: f64,
    }
    let mut lanes = Vec::new();
    let mut groups = Vec::new();
    let mut leaders: Vec<_> = l
        .labels
        .iter()
        .filter(|lb| lb.callout)
        .map(|lb| lb.feature.as_str())
        .collect();
    leaders.stable_sort_by(Ord::cmp);
    for e in &scene.edges {
        if leaders.binary_search(&e.id.as_str()).is_ok() {
            continue;
        }
        if effective_annotations(scene, &e.id, &e.annotations, o.variant.as_deref())
            .iter()
            .any(|a| a.name == "route")
        {
            continue;
        }
        let route = &l.routes[&e.id];
        let start = lanes.len();
        for i in 2..route.points.len().saturating_sub(3) {
            let (a, b) = (route.points[i], route.points[i + 1]);
            let horizontal = (a.y - b.y).abs() < 1e-6;
            let prev = route.points[i - 1];
            let next = route.points[i + 2];
            if horizontal && ((prev.x - a.x).abs() > 1e-6 || (next.x - b.x).abs() > 1e-6)
                || !horizontal && ((prev.y - a.y).abs() > 1e-6 || (next.y - b.y).abs() > 1e-6)
            {
                continue;
            }
            let rect = Rect::new(
                (a.x + b.x) / 2.,
                (a.y + b.y) / 2.,
                (a.x - b.x).abs().max(1.),
                (a.y - b.y).abs().max(1.),
            );
            let mut bound = 8.0f64;
            for (other_id, other) in &l.routes {
                if other_id == &e.id {
                    continue;
                }
                for p in other.points.windows(2) {
                    let h = (p[0].y - p[1].y).abs() < 1e-6;
                    if h != horizontal {
                        continue;
                    }
                    let overlap = if horizontal {
                        a.x.max(b.x) > p[0].x.min(p[1].x) && a.x.min(b.x) < p[0].x.max(p[1].x)
                    } else {
                        a.y.max(b.y) > p[0].y.min(p[1].y) && a.y.min(b.y) < p[0].y.max(p[1].y)
                    };
                    if overlap {
                        let distance = if horizontal {
                            (a.y - p[0].y).abs()
                        } else {
                            (a.x - p[0].x).abs()
                        };
                        bound = bound.min(((distance - o.lane_spacing) / 2.).max(0.));
                    }
                }
            }
            lanes.push(Lane {
                edge: &e.id,
                index: i,
                horizontal,
                rect,
                bound,
            });
        }
        if start < lanes.len() {
            groups.push((e, start..lanes.len()));
        }
    }
    if lanes.is_empty() {
        return;
    }
    // Movable lanes are contiguous in each route. Walk their ranges
    // in route ID order to match the fixed segments and the order in
    // which accepted shifts constrain later routes.
    groups.stable_sort_by(|a, b| a.0.id.cmp(&b.0.id));
    let shape_target = (o.margin + 2.).max(6.);
    let lane_target = o.lane_spacing.max(12.);
    let mut fixed: Vec<_> = l
        .labels
        .iter()
        .map(|label| (label.feature.as_str(), label.bounds, 6.))
        .collect();
    fixed.extend(fixed_obstacles(scene, l, shape_target, None));
    let mut sorted = groups.iter().peekable();
    for (eid, route) in &l.routes {
        let mut moving = sorted
            .next_if(|(e, _)| e.id == *eid)
            .map_or(0..0, |(_, range)| range.clone());
        for (i, pair) in route.points.windows(2).enumerate() {
            if moving.start < moving.end && lanes[moving.start].index == i {
                moving.start += 1;
                continue;
            }
            if let Some(rect) = segment_rect(pair[0], pair[1]) {
                fixed.push((eid, rect, lane_target));
            }
        }
    }
    let slides: Vec<_> = lanes
        .iter()
        .map(|lane| Slide {
            feature: lane.edge,
            rect: lane.rect,
            x_axis: !lane.horizontal,
            obstacles: nearby_obstacles(&fixed, lane.edge, lane.rect.inflate(lane.bound + 28.)),
        })
        .collect();
    let bounds: Vec<_> = lanes.iter().map(|s| (-s.bound, s.bound)).collect();
    let result = displacements(
        &slides,
        &bounds,
        o.polish_steps,
        o.weights.symmetry,
        lane_target,
        28. + lane_target,
    );
    let threshold = o.grid.max(12.) - 1e-6;
    let mut candidate = l.clone();
    for (edge, idxs) in groups {
        let edge_id = edge.id.as_str();
        let orig_route = &l.routes[edge_id];
        let (before_count, shortest) = short_runs(&orig_route.points, threshold);
        let (before_crossings, _) =
            crate::routing::route_conflict_counts(scene, &candidate, edge_id, &orig_route.points);
        let (before_prox_cnt, before_prox_sev) = crate::routing::route_proximity_penalty(
            &candidate,
            edge_id,
            &orig_route.points,
            o.lane_spacing,
        );
        let mut accepted = None;
        for scale in [1.0, 0.5, 0.25] {
            let mut trial = orig_route.clone();
            for li in idxs.clone() {
                let lane = &lanes[li];
                let delta = result[li] * scale;
                for point in &mut trial.points[lane.index..=lane.index + 1] {
                    if lane.horizontal {
                        point.y += delta;
                    } else {
                        point.x += delta;
                    }
                }
            }
            let (prox_cnt, prox_sev) = crate::routing::route_proximity_penalty(
                &candidate,
                edge_id,
                &trial.points,
                o.lane_spacing,
            );
            // The count alone treats a 12 px elbow squeezed to 2 px as
            // unchanged when both are below the grid size.
            let (count, shortest_after) = short_runs(&trial.points, threshold);
            if count <= before_count
                && shortest_after + 1e-6 >= shortest
                && crate::routing::route_geometry_valid_in(
                    scene, &candidate, edge, &trial, o.margin, None,
                )
                && matches!(crate::routing::route_conflict_counts(scene, &candidate, edge_id, &trial.points), (crossings,0) if crossings <= before_crossings)
                && prox_cnt <= before_prox_cnt
                && prox_sev <= before_prox_sev + 1e-3
            {
                accepted = Some(trial);
                break;
            }
        }
        if let Some(trial) = accepted {
            candidate.routes.insert(edge_id.to_string(), trial);
        }
    }
    attach_edges(&mut candidate.labels, &candidate.routes);
    // Zones are populated after lane polish. Validate the actual geometry
    // and captions here without requiring those contours to exist yet.
    if crate::layout::validate_geometry(scene, &candidate, o).is_err()
        || !captions_match(scene, &candidate, o)
        || !placements_clear(scene, &candidate)
        || candidate
            .labels
            .iter()
            .zip(&l.labels)
            .any(|(new, old)| detached(&candidate, new) && !detached(l, old))
    {
        return;
    }
    *l = candidate;
}

#[cfg(test)]
mod tests {
    #[test]
    fn local_clearance_gradient_matches_four_independent_coordinates() {
        let a = Rect::new(10., -20., 86., 42.);
        for dx in [-1000., -80., -70., -0.001, 0., 0.05, 29., 70., 76., 120.] {
            for dy in [-102., -34., -16., -0.01, 0., 0.01, 28., 34., 80., 200.] {
                let b = Rect::new(a.x + dx, a.y + dy, 54., 26.);
                for gap in [0., 6., 12., 80.] {
                    let (value, g) = contact(a, b, gap);
                    let v = |x, i| Dual::variable(x, i, 4);
                    let d = smooth_sdf_dual(&v(a.x, 0), &v(a.y, 1), a, &v(b.x, 2), &v(b.y, 3), b);
                    let exact = Dual::constant(gap, 4).sub(&d).softplus(2.).square();
                    assert!((value - exact.value).abs() < 1e-9);
                    for (component, expected) in
                        [g.x, g.y, -g.x, -g.y].into_iter().zip(exact.gradient)
                    {
                        assert!(
                            (component - expected).abs() < 1e-9,
                            "{dx} {dy} {gap}: {component} vs {expected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn balanced_titles_keep_small_suffixes_and_explicit_breaks() {
        assert_eq!(
            super::wrap_text("Regional gateway 0", 180.),
            "Regional\ngateway 0"
        );
        assert_eq!(
            super::wrap_text("API\nOrganization membership service 8", 180.),
            "API\nOrganization\nmembership\nservice 8"
        );
        assert_eq!(super::wrap_text("a\n\nb\n", 180.), "a\n\nb\n");
        let word = "東".repeat(100);
        assert_eq!(super::wrap_text(&word, 180.), word);
    }
    use super::*;

    #[test]
    fn captions_at_a_crossing_slide_away_from_the_other_shaft() {
        let mut d = crate::compile("a @pin(grid: 0,8)\nb @pin(grid: 32,8)\nc @pin(grid: 17,0)\nd @pin(grid: 17,16)\na.E -> b.W: send\nd.N -> c.S: retry\n").unwrap();
        // Keep the two straight runs fixed so routing cannot take an
        // outside path to remove the crossing before caption placement.
        for route in d.layout.routes.values_mut() {
            let last = *route.points.last().unwrap();
            route.points = vec![route.points[0], last];
        }
        d.layout.labels.clear();
        let captions = place(&d.scene, &LayoutOptions::default(), &d.layout).unwrap();
        assert_eq!(captions.len(), 2);
        let crossing = Point::new(d.layout.nodes["c"].x, d.layout.nodes["a"].y);
        for c in captions {
            assert!(!c.callout && !c.knockout);
            assert!(!c.bounds.inflate(18.).contains(crossing));
            let (axis, middle, other) = if c.horizontal {
                (c.bounds.x, c.bounds.w, crossing.x)
            } else {
                (c.bounds.y, c.bounds.h, crossing.y)
            };
            assert!((axis - other).abs() >= middle / 2. + 18. - 1e-6, "{c:?}");
        }
    }

    #[test]
    fn another_arrow_can_pass_under_half_a_caption_and_miss_its_center() {
        for horizontal in [true, false] {
            let point = |x, y| {
                if horizontal {
                    Point::new(x, y)
                } else {
                    Point::new(y, x)
                }
            };
            let mut layout = Layout::default();
            let mut add = |id: &str, points| {
                layout.routes.insert(
                    id.into(),
                    Route {
                        edge: id.into(),
                        points,
                    },
                );
            };
            add("own", vec![point(-100., 0.), point(100., 0.)]);
            add(
                "other",
                vec![point(7., -40.), point(7., 12.), point(118., 12.)],
            );
            let label = LabelPlacement {
                feature: "own".into(),
                text: "update metadata".into(),
                bounds: if horizontal {
                    Rect::new(0., 26., 160., 24.)
                } else {
                    Rect::new(26., 0., 24., 160.)
                },
                anchor: point(0., 0.),
                knockout: false,
                callout: false,
                orthogonal_leader: false,
                horizontal,
                slide: 0.5,
            };
            assert!(interrupted(&layout, &label));
            // A perpendicular crossing alone does not change ownership.
            layout.routes.get_mut("other").unwrap().points = vec![point(7., -40.), point(7., 12.)];
            assert!(!interrupted(&layout, &label));
            // A parallel shaft behind the dot must clear its ink.
            for (gap, blocked) in [(3.5, true), (8., false)] {
                layout.routes.get_mut("other").unwrap().points =
                    vec![point(-40., -gap), point(40., -gap)];
                assert_eq!(interrupted(&layout, &label), blocked);
            }
        }
    }

    #[test]
    fn the_middle_caption_of_a_join_cannot_float_across_its_neighbor() {
        let source = "hub: Browser; gw; auth; checkout; ledger [shape: cache]; api [shape: cache]; worker\n\
            gw -> hub; auth -> hub: retry; checkout -> hub: update metadata\n\
            ledger -> hub: write; api -> hub; hub -> worker: events";
        let wide = LayoutOptions {
            target_aspect_ratio: 2.,
            ..Default::default()
        };
        // A wider page puts the inputs in a row instead of a column.
        // Exercise the same join and the same bad attachment on both axes.
        for (options, horizontal) in [(LayoutOptions::default(), true), (wide, false)] {
            let d = crate::compile_with(source, &options, None).unwrap();
            let l = &d.layout;
            let middle = l
                .labels
                .iter()
                .find(|p| p.feature == "checkout->hub")
                .unwrap();
            assert_eq!(middle.horizontal, horizontal);
            assert!(
                l.labels.iter().all(|p| !p.callout && !interrupted(l, p)),
                "{:?}",
                l.labels
            );
            let (checkout, hub) = (l.nodes["checkout"], l.nodes["hub"]);
            let r = middle.bounds;
            if horizontal {
                assert!(r.left() > checkout.right() && r.right() < hub.left());
            } else {
                assert!(r.top() > checkout.bottom() && r.bottom() < hub.top());
            }

            // Move the label just past the neighboring shaft nearest the hub.
            // Its mark or leader would have to cross that shaft.
            let mut misplaced = middle.clone();
            let neighbor = crate::routing::coalesced(&l.routes["auth->hub"].points);
            let [.., a, b] = neighbor.as_slice() else {
                panic!("missing auth route");
            };
            if horizontal {
                misplaced.anchor.x = (a.x + b.x) * 0.5;
                misplaced.bounds.x = misplaced.anchor.x;
                misplaced.bounds.y = b.y - r.h * 0.5 - 4.;
            } else {
                misplaced.anchor.y = (a.y + b.y) * 0.5;
                misplaced.bounds.x = b.x - r.w * 0.5 - 4.;
                misplaced.bounds.y = misplaced.anchor.y;
            }
            misplaced.knockout = false;
            for leader in [false, true] {
                misplaced.callout = leader;
                assert!(interrupted(l, &misplaced));
            }
        }
    }

    #[test]
    fn rfc001_tiers_keep_spacious_external_slots_and_use_inline_pills_in_dense_meshes() {
        // Spacious edge must choose flush external Tier 1 slot (`!knockout && !callout`).
        let spacious =
            crate::compile("a @pin(grid: 0, 0)\nb @pin(grid: 18, 0)\na.E -> b.W: payload\n")
                .unwrap();
        let lbl = spacious
            .layout
            .labels
            .iter()
            .find(|l| l.feature == "a->b")
            .unwrap();
        assert!(!lbl.knockout && !lbl.callout, "spacious edge got {lbl:?}");

        // Long horizontal segment where external top/bottom adjacent strips are blocked by
        // adjacent parallel lanes must pick Tier 2 centered inline pill (`knockout && !callout`),
        // outranking Tier 3 callout flagpoles (`>= 180`).
        let blocked = "\
a @pin(grid: 0, 0) {
 port p1 [side: E, pos: 1]
 port p2 [side: E, pos: 2.5]
 port p3 [side: E, pos: 4]
}
b @pin(grid: 24, 0) {
 port q1 [side: W, pos: 1]
 port q2 [side: W, pos: 2.5]
 port q3 [side: W, pos: 4]
}
a#p1 -> b#q1
a#p2 -> b#q2: crowded
a#p3 -> b#q3
";
        let dense = crate::compile(blocked).unwrap();
        let dlbl = dense
            .layout
            .labels
            .iter()
            .find(|l| l.feature == "a#p2->b#q2")
            .unwrap();
        assert!(
            dlbl.knockout && !dlbl.callout,
            "blocked corridor should prefer Tier 2 inline knockout pill over Tier 3 flagpole: got {dlbl:?}"
        );
    }

    #[test]
    fn manual_drag_within_32px_stays_non_callout_and_ports_stay_tight() {
        let d = crate::compile(
            "a @pin(grid: 0, 0)\nb @pin(grid: 20, 0)\na.E -> b.W: close\n@layout { (a.E -> b.W) @label(x: 160, y: 28) }\n",
        )
        .unwrap();
        let lbl = d
            .layout
            .labels
            .iter()
            .find(|l| l.feature == "a->b")
            .unwrap();
        assert!(
            !lbl.callout,
            "< 32px manual @label should not emit callout: {lbl:?}"
        );

        // Port caption distance must remain within 4..14px of port wall.
        let pd = crate::compile(
            "producer @pin(grid: 0, 0)\nbroker @pin(grid: 24, 0) {\n port ingress [side: W, ratio: 0.25]\n}\nproducer.E -> broker#ingress: publish\n",
        )
        .unwrap();
        let port = &pd.layout.ports["broker#ingress"];
        let plbl = pd
            .layout
            .labels
            .iter()
            .find(|l| l.feature == "broker#ingress")
            .unwrap();
        assert!(!plbl.callout);
        let gap_x = (port.point.x - plbl.bounds.right()).abs();
        assert!(
            (4. ..=14.1).contains(&gap_x),
            "port caption must stay 4..14px outside port along face normal, got {gap_x}"
        );
    }

    #[test]
    fn polish_excludes_self_edge_repulsion_while_keeping_valid_layout() {
        let diag = crate::compile(
            "box {\n a @pin(grid: 0, 0)\n b @pin(grid: 16, 0)\n a.E -> b.W: RPC\n}\n",
        )
        .unwrap();
        assert!(
            crate::layout::validate(&diag.scene, &diag.layout, &LayoutOptions::default()).is_ok()
        );
        assert!(diag.layout.labels.iter().all(|l| !l.callout));
    }

    #[test]
    fn stacked_ports_and_16px_record_lanes_assign_completely() {
        let records = crate::compile(include_str!(
            "../tests/fixtures/quality/09-many-record-slots.diagram"
        ))
        .unwrap();
        assert!(
            crate::layout::validate(&records.scene, &records.layout, &LayoutOptions::default())
                .is_ok()
        );
        assert!(
            records.layout.labels.iter().all(|l| !l.callout),
            "16px-pitched record slots must avoid callouts: {:?}",
            records.layout.labels
        );

        let duplex = crate::compile(include_str!(
            "../tests/fixtures/quality/10-many-named-ports.diagram"
        ))
        .unwrap();
        assert!(
            crate::layout::validate(&duplex.scene, &duplex.layout, &LayoutOptions::default())
                .is_ok()
        );
    }

    #[test]
    fn tall_callout_never_enters_bounds_or_chord() {
        let label = LabelPlacement {
            feature: "e".into(),
            text: "one\ntwo\nthree".into(),
            bounds: Rect::new(100., 100., 80., 60.),
            anchor: Point::new(100., 100. - 30. - 2.), // Anchor sitting right at the inflated top edge
            knockout: false,
            callout: true,
            orthogonal_leader: true,
            horizontal: false,
            slide: 0.5,
        };
        let path = leader_path(&label);
        assert!(!path.is_empty(), "leader path should be generated");
        let body = label.bounds.inflate(-0.5);
        for pair in path.windows(2) {
            assert!(
                !segment_hits(pair[0], pair[1], body),
                "leader segment {:?} hits body {:?}",
                pair,
                body
            );
        }
        let chord = (path[0], *path.last().unwrap());
        assert!(
            !segment_hits(chord.0, chord.1, body),
            "leader chord {:?} hits body {:?}",
            chord,
            body
        );

        // Diagonal corner placement
        let diag_label = LabelPlacement {
            feature: "e2".into(),
            text: "one\ntwo\nthree".into(),
            bounds: Rect::new(100., 100., 80., 60.),
            anchor: Point::new(100. + 40. + 16., 100. + 30. + 16.),
            knockout: false,
            callout: true,
            orthogonal_leader: true,
            horizontal: true,
            slide: 0.5,
        };
        let dpath = leader_path(&diag_label);
        for pair in dpath.windows(2) {
            assert!(!segment_hits(pair[0], pair[1], body));
        }
        let dchord = (dpath[0], *dpath.last().unwrap());
        assert!(!segment_hits(dchord.0, dchord.1, body));
    }

    #[test]
    fn test_10293847_cycle_feasible() {
        let src = r#"n0: "Worker 0" [shape: queue]
n1: "Event journal 1" [shape: queue]
n2: "Worker 2" [shape: diamond]
n3: "Regional gateway 3" [shape: cache]
n4: "Organization membership service 4" [shape: rect]
n5: "Organization membership service 5" [shape: rect]
n6: "Regional gateway 6" [shape: rect]
n7: "東京 API 7" [shape: queue]
n8: "東京 API 8" [shape: queue]
n0 -> n1: ack
n1 -> n2: read through
n2 -> n3: validate organization access
n3 -> n4: read through
n4 -> n5: send
n5 -> n6: retry
n6 -> n7: read through
n7 -> n8: ack
n8 -> n0: 
n5 -> n7: validate organization access
n4 -> n7: ack
n3 -> n5: send
n0 -> n6: ack
"#;
        let res = crate::compile(src);
        assert!(res.is_ok(), "compile failed: {:?}", res.err());
    }

    #[test]
    fn test_28_labeled_edge_dag_speed() {
        use std::time::Instant;
        let mut src = String::new();
        for i in 0..29 {
            src.push_str(&format!("n{i}: \"Node {i}\"\n"));
        }
        for i in 0..28 {
            src.push_str(&format!("n{i} -> n{}: \"label {i}\"\n", i + 1));
        }
        let diag = crate::compile(&src).unwrap();
        let o = LayoutOptions::default();

        let t0 = Instant::now();
        let labels = place(&diag.scene, &o, &diag.layout).unwrap();
        let elapsed = t0.elapsed();
        assert_eq!(labels.len(), 28);
        assert!(
            elapsed.as_millis() < 200,
            "place on 28-edge DAG took {:?}, expected < 200ms",
            elapsed
        );
    }

    #[test]
    fn polish_channels_preserves_micro_jog_counts_and_fuzz_dag_4_has_zero_lint_jogs() {
        let o = LayoutOptions::default();
        let threshold = o.grid.max(1.) - 1e-6;
        let no_polish = LayoutOptions {
            polish_steps: 0,
            ..o.clone()
        };
        let fixtures = [
            (
                "examples/ports.diagram",
                include_str!("../examples/ports.diagram"),
            ),
            (
                "examples/multi-slot-records.diagram",
                include_str!("../examples/multi-slot-records.diagram"),
            ),
            (
                "tests/fixtures/quality/09-many-record-slots.diagram",
                include_str!("../tests/fixtures/quality/09-many-record-slots.diagram"),
            ),
            (
                "tests/fixtures/quality/5eed1203-sparse-mesh.diagram",
                include_str!("../tests/fixtures/quality/5eed1203-sparse-mesh.diagram"),
            ),
        ];
        for (name, src) in fixtures {
            let pre = crate::compile_with(src, &no_polish, None).unwrap();
            let post = crate::compile(src).unwrap();
            let mut polished = pre.layout.clone();
            let mut lbls = pre.layout.labels.clone();
            polish(
                &mut lbls,
                &pre.scene,
                &pre.layout,
                &o,
                &CaptionIndex::new(&pre.scene, &pre.layout),
            );
            polished.labels = lbls;
            polish_channels(&pre.scene, &o, &mut polished);
            for (eid, post_route) in &post.layout.routes {
                let pre_count = pre
                    .layout
                    .routes
                    .get(eid)
                    .map_or(0, |r| interior_micro_jog_count(&r.points, threshold));
                let post_count = interior_micro_jog_count(&post_route.points, threshold);
                assert!(
                    post_count <= pre_count,
                    "{name} edge {eid}: post_polish ({post_count}) > pre_polish ({pre_count})"
                );
                let direct_count = polished
                    .routes
                    .get(eid)
                    .map_or(0, |r| interior_micro_jog_count(&r.points, threshold));
                assert!(
                    direct_count <= pre_count,
                    "{name} edge {eid}: direct polish_channels ({direct_count}) > pre_polish ({pre_count})"
                );
            }
        }

        // Exact `fuzz-dag-4` generated by `scripts/layout-audit.cjs:51-62` (seed `0x5eedc0de`).
        let fuzz_dag_4 = "\
n0: \"API 0\" [shape: cache]
n1: \"Worker 1\" [shape: rect]
n2: \"Event log 2\" [shape: queue]
n3: \"地域ゲートウェイ 3\" [shape: diamond]
n4: \"Cache 4\" [shape: cache]
n5: \"Validate request 5\" [shape: diamond]
n6: \"地域ゲートウェイ 6\" [shape: diamond]
n7: \"地域ゲートウェイ 7\" [shape: rect]
n0 -> n1: send
n1 -> n2: retry
n2 -> n3: retry
n3 -> n4: read through
n4 -> n5: read through
n5 -> n6: ack
n6 -> n7: read through
n1 -> n4: validate organization access
n1 -> n6: validate organization access
n1 -> n7: 
n4 -> n7: read through
n5 -> n7: validate organization access
";
        let d_fuzz = crate::compile(fuzz_dag_4).unwrap();
        let jog_findings: Vec<_> = crate::lint::lint(&d_fuzz)
            .into_iter()
            .filter(|f| f.code == "micro-jog")
            .collect();
        assert!(
            jog_findings.is_empty(),
            "expected 0 <12px micro-jog findings on fuzz-dag-4, got {jog_findings:?}"
        );
    }

    #[test]
    fn polish_channels_synthetic_guard_blocks_new_micro_jogs() {
        let src = "\
a @pin(grid: 0, 0)
b @pin(grid: 24, 0)
c @pin(grid: 0, 12)
d @pin(grid: 24, 12)
e @pin(grid: 0, 24)
f @pin(grid: 24, 24)
g @pin(grid: 0, 36)
h @pin(grid: 24, 36)
a.E -> b.W
c.E -> d.W
e.E -> f.W: push
g.E -> h.W: push
";
        let mut diag = crate::compile(src).unwrap();
        let o = LayoutOptions::default();
        let threshold = o.grid.max(1.) - 1e-6;
        let ab_pts = &diag.layout.routes["a->b"].points;
        let a_port = ab_pts[0];
        let b_port = *ab_pts.last().unwrap();
        let x0 = a_port.x;
        let x1 = b_port.x;
        let xm = ((x0 + 16.) + (x1 - 16.)) * 0.5;
        let y0 = a_port.y;
        // Guarded route: `16.0px` vertical and return steps (`0` micro-jogs); any downward shift
        // on `y0 - 32.` shrinks `|(y0 - 32.) - (y0 - 16.)| = 16.0` below `threshold`.
        diag.layout.routes.insert(
            "a->b".into(),
            Route {
                edge: "a->b".into(),
                points: vec![
                    Point::new(x0, y0),
                    Point::new(x0 + 16., y0),
                    Point::new(x0 + 16., y0 - 32.),
                    Point::new(xm, y0 - 32.),
                    Point::new(xm, y0 - 16.),
                    Point::new(x1 - 16., y0 - 16.),
                    Point::new(x1 - 16., y0),
                    Point::new(x1, y0),
                ],
            },
        );
        // Safe peer route: `32.0px` vertical step (`0` micro-jogs) that can move freely without
        // creating a `< 16px` segment.
        let cd_pts = &diag.layout.routes["c->d"].points;
        let c_port = cd_pts[0];
        let d_port = *cd_pts.last().unwrap();
        let cxm = ((c_port.x + 16.) + (d_port.x - 16.)) * 0.5;
        let cy0 = c_port.y;
        diag.layout.routes.insert(
            "c->d".into(),
            Route {
                edge: "c->d".into(),
                points: vec![
                    Point::new(c_port.x, cy0),
                    Point::new(c_port.x + 16., cy0),
                    Point::new(c_port.x + 16., cy0 - 32.),
                    Point::new(cxm, cy0 - 32.),
                    Point::new(cxm, cy0),
                    Point::new(d_port.x - 16., cy0),
                    Point::new(d_port.x, cy0),
                ],
            },
        );
        // Place the two foreign labels `6.5px` above each route's `i=2` lane so
        // `polish_channels` runs L-BFGS actively and pushes both lanes downward while passing hard
        // `6.0px` label clearance.
        let lbl_a = diag
            .layout
            .labels
            .iter_mut()
            .find(|l| l.feature == "e->f")
            .unwrap();
        lbl_a.bounds.x = (x0 + 16. + xm) * 0.5;
        lbl_a.bounds.y = y0 - 32. - 6.5 - lbl_a.bounds.h * 0.5;
        let lbl_c = diag
            .layout
            .labels
            .iter_mut()
            .find(|l| l.feature == "g->h")
            .unwrap();
        lbl_c.bounds.x = (c_port.x + 16. + cxm) * 0.5;
        lbl_c.bounds.y = cy0 - 32. - 6.5 - lbl_c.bounds.h * 0.5;
        assert!(crate::layout::validate(&diag.scene, &diag.layout, &o).is_ok());
        assert_eq!(
            interior_micro_jog_count(&diag.layout.routes["a->b"].points, threshold),
            0
        );
        // One step already fits exactly 12 px. A second polish must not
        // squeeze it further just because it is under the 16 px grid.
        let mut tight = diag.layout.clone();
        for p in &mut tight.routes.get_mut("a->b").unwrap().points[4..=5] {
            p.y -= 4.;
        }
        assert_eq!(
            short_runs(&tight.routes["a->b"].points, threshold),
            (1, 12.)
        );
        crate::layout::validate(&diag.scene, &tight, &o).unwrap();
        polish_channels(&diag.scene, &o, &mut tight);
        assert_eq!(
            interior_micro_jog_count(&tight.routes["a->b"].points, 12. - 1e-6),
            0
        );
        polish_channels(&diag.scene, &o, &mut diag.layout);
        let pts_ab = &diag.layout.routes["a->b"].points;
        assert_eq!(
            interior_micro_jog_count(pts_ab, threshold),
            0,
            "polish_channels introduced a <16px interior micro-jog: {pts_ab:?}"
        );
        assert!(
            (pts_ab[2].y - (y0 - 32.)).abs() < 1e-9,
            "expected guarded segment to hold exact 16px step instead of shrinking: {pts_ab:?}"
        );
        let pts_cd = &diag.layout.routes["c->d"].points;
        assert!(
            pts_cd[2].y > cy0 - 32. + 1e-3,
            "expected unguarded 32px peer lane to polish downward cleanly: {pts_cd:?}"
        );
        assert_eq!(interior_micro_jog_count(pts_cd, threshold), 0);
    }

    #[test]
    fn polish_channels_preserves_parallel_line_clearance() {
        let src = "\
a @pin(grid: 0, 0)
b @pin(grid: 24, 0)
c @pin(grid: 0, 4)
d @pin(grid: 24, 4)
e @pin(grid: 0, 24)
f @pin(grid: 24, 24)
a.E -> b.W
c.E -> d.W
e.E -> f.W: push
";
        let mut diag = crate::compile(src).unwrap();
        let o = LayoutOptions::default();
        let ab_pts = &diag.layout.routes["a->b"].points;
        let a_port = ab_pts[0];
        let b_port = *ab_pts.last().unwrap();
        // `c->d` routes straight along `y = cy0` (`a_port.y + 64`) and acts as a static peer barrier.
        let cd_pts = &diag.layout.routes["c->d"].points;
        let c_start = cd_pts[0];
        let c_end = *cd_pts.last().unwrap();
        let cy0 = c_start.y;
        // Place `a->b`'s movable lane at `cy0 - 10.0` (10px clear of `c->d`), pushed downward by
        // a foreign label sitting right above it.
        let x0 = a_port.x;
        let x1 = b_port.x;
        let lane_y = cy0 - 10.;
        diag.layout.routes.insert(
            "a->b".into(),
            Route {
                edge: "a->b".into(),
                points: vec![
                    Point::new(x0, a_port.y),
                    Point::new(x0 + 16., a_port.y),
                    Point::new(x0 + 16., lane_y),
                    Point::new(x1 - 16., lane_y),
                    Point::new(x1 - 16., b_port.y),
                    Point::new(x1, b_port.y),
                ],
            },
        );
        diag.layout.routes.insert(
            "c->d".into(),
            Route {
                edge: "c->d".into(),
                points: vec![c_start, c_end],
            },
        );
        let mut push_label = diag
            .layout
            .labels
            .iter()
            .find(|l| l.feature == "e->f")
            .cloned()
            .unwrap();
        push_label.bounds.x = (x0 + x1) * 0.5;
        push_label.bounds.y = lane_y - 4. - push_label.bounds.h * 0.5;
        diag.layout.labels.retain(|l| l.feature != "e->f");
        diag.layout.labels.push(push_label);
        assert!(crate::layout::validate(&diag.scene, &diag.layout, &o).is_ok());

        polish_channels(&diag.scene, &o, &mut diag.layout);
        let new_lane_y = diag.layout.routes["a->b"].points[2].y;
        assert!(
            (cy0 - new_lane_y).abs() >= o.lane_spacing - 1e-4,
            "polish_channels pushed lane too close to peer route: cy0={cy0}, new_lane_y={new_lane_y}"
        );
    }
}
