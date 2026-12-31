//! Independent stratum planes and stable union layouts for branch comparison.
use crate::collections::{CollectTree, StableSort};
use crate::math::sin;
use crate::{Error, layout::*, model::*, views};
use rstar::{AABB, RTree, RTreeObject};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// One rectangle index for placement, routing and validation. The tree
// only rejects distant candidates. Final tests retain the solver's exact
// tolerances for contact with a wall or a parallel segment.
#[derive(Clone)]
pub(crate) struct Indexed {
    pub id: usize,
    pub bounds: Rect,
}
impl RTreeObject for Indexed {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        envelope(self.bounds)
    }
}
pub(crate) fn envelope(r: Rect) -> AABB<[f64; 2]> {
    AABB::from_corners([r.left(), r.top()], [r.right(), r.bottom()])
}

pub(crate) type RectIndex = RTree<Indexed>;
pub(crate) fn node_index(scene: &SceneGraph, layout: &Layout) -> RectIndex {
    index_nodes(scene, |id| layout.nodes[&scene.nodes[id].id])
}

pub(crate) fn index_nodes(scene: &SceneGraph, rect_at: impl Fn(usize) -> Rect) -> RectIndex {
    RectIndex::bulk_load(
        scene
            .nodes
            .iter()
            .enumerate()
            .map(|(id, node)| {
                let rect = rect_at(id);
                // A table title sits outside its body. A locked container may
                // also have a tall title band. Include both in broad-phase queries.
                let mut bounds = with_top_extra(node, rect);
                if let Some(header) = container_header_rect(node, rect) {
                    bounds = bounds.union(header);
                }
                Indexed { id, bounds }
            })
            .collect(),
    )
}

pub(crate) fn span(a: Point, b: Point) -> Rect {
    Rect::new(
        (a.x + b.x) / 2.,
        (a.y + b.y) / 2.,
        (a.x - b.x).abs(),
        (a.y - b.y).abs(),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stratum {
    pub id: String,
    pub layout: Layout,
    pub index: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Via {
    pub edge: EdgeId,
    pub source: Point,
    pub target: Point,
    pub source_layer: String,
    pub target_layer: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stack {
    pub planes: Vec<Stratum>,
    pub vias: Vec<Via>,
    pub theta: f64,
}
const GUTTER: f64 = 112.;
const EMPTY_GUTTER: f64 = 44.;
const TRACK: f64 = 12.;
const STAGGER: f64 = 9.;

fn plane_frame(graph: &SceneGraph, layout: &Layout) -> Rect {
    if layout.nodes.is_empty() {
        return Rect::new(0., 0., 208., 56.);
    }
    let mut frame = crate::render::bounds(graph, layout);
    for node in &graph.nodes {
        if let Some(title) = sql_table_title_rect(node, layout.nodes[&node.id]) {
            frame = frame.union(title.inflate(32.));
        }
    }
    frame
}

fn via_offset(ep: &Endpoint, node: &Node, r: Rect, options: &LayoutOptions) -> Option<(f64, f64)> {
    let horizontal = matches!(ep.constraint.side()?, Side::N | Side::S);
    let length = if horizontal { r.w } else { r.h };
    let t = match ep.constraint {
        PortConstraint::FixedPos { offset_grid, .. } if horizontal => offset_grid * options.grid,
        PortConstraint::FixedPos { offset_grid, .. } => {
            record_slot_offset(node, offset_grid, options.grid)
        }
        PortConstraint::FixedRatio { ratio, .. } => ratio * length,
        _ => return None,
    };
    Some((t, length))
}

fn via_caption(edge: &Edge) -> String {
    if edge.label.is_empty() {
        edge.attrs
            .get("relation")
            .map(|v| v.text.replace('_', " "))
            .unwrap_or_else(|| "cross-plane".into())
    } else {
        edge.label.clone()
    }
}

mod rows;
fn translate(layout: &mut Layout, delta: impl Fn(&str) -> Point) {
    layout.cache_key.clear();
    for (id, r) in &mut layout.nodes {
        let d = delta(id);
        r.x += d.x;
        r.y += d.y;
    }
    for (id, p) in &mut layout.ports {
        let d = delta(id);
        p.point = p.point.offset(d.x, d.y);
        p.stub = p.stub.offset(d.x, d.y);
    }
    for (id, route) in &mut layout.routes {
        let d = delta(id);
        for p in &mut route.points {
            *p = p.offset(d.x, d.y);
        }
    }
    for label in &mut layout.labels {
        let d = delta(&label.feature);
        label.bounds.x += d.x;
        label.bounds.y += d.y;
        label.anchor = label.anchor.offset(d.x, d.y);
    }
    for (id, points) in &mut layout.zones {
        let d = delta(id);
        for point in points {
            *point = point.offset(d.x, d.y);
        }
    }
}

// Align the expected contact points of constrained vias. For a lateral
// port, the stem outside the node defines the free alignment position.
fn terminal_x(
    scene: &SceneGraph,
    layout: &Layout,
    edge: &Edge,
    source: bool,
    options: &LayoutOptions,
) -> f64 {
    if let Some(p) = layout.ports.get(&port_key(edge, source)) {
        return p.stub.x;
    }
    let ep = if source { &edge.source } else { &edge.target };
    let r = layout.nodes[&ep.node];
    match ep.constraint.side() {
        Some(Side::E) => r.right() + options.stub,
        Some(Side::W) => r.left() - options.stub,
        Some(_) => via_offset(ep, scene.node(&ep.node).unwrap(), r, options)
            .map_or(r.x, |(t, _)| r.left() + t),
        None => r.x,
    }
}

/// Lay out each declared layer independently. A child without an
/// explicit stratum stays with its parent, defaulting to the first layer.
pub fn strata(scene: &SceneGraph, options: &LayoutOptions, theta: f64) -> Result<Stack, Error> {
    if !theta.is_finite() || !(0. ..=std::f64::consts::FRAC_PI_4).contains(&theta) {
        return Err(Error::Layout("stratum tilt must be in [0, pi/4]".into()));
    }
    if !scene.diagnostics.is_empty() {
        return Err(Error::Diagnostics(scene.diagnostics.clone()));
    }
    // Filtering out cross-plane edges must not hide malformed endpoints
    // or cycles through parents on different planes.
    validate_model(scene, options)?;
    let names = if scene.strata.is_empty() {
        vec!["default".into()]
    } else {
        scene.strata.clone()
    };
    for (i, name) in names.iter().enumerate() {
        if name.is_empty() || names[..i].contains(name) {
            return Err(Error::Layout(format!(
                "invalid or duplicate stratum {name}"
            )));
        }
    }
    let mut membership = Vec::with_capacity(scene.nodes.len());
    let mut keep = vec![BTreeSet::new(); names.len()];
    for node in &scene.nodes {
        let mut owner = node;
        while !owner.attrs.contains_key("stratum")
            && let Some(parent) = owner.parent.as_deref().and_then(|id| scene.node(id))
        {
            owner = parent;
        }
        let name = owner
            .attrs
            .get("stratum")
            .map_or(names[0].as_str(), |v| v.text.trim_matches('"'));
        let plane = names
            .iter()
            .position(|s| s == name)
            .ok_or_else(|| Error::Layout(format!("unknown stratum {name}")))?;
        keep[plane].insert(node.id.clone());
        membership.push(plane);
    }
    let mut cross = Vec::new();
    let mut departures = BTreeMap::<String, (bool, bool)>::new();
    let mut reserves = vec![Vec::new(); names.len()];
    let mut local = vec![false; scene.nodes.len()];
    let mut sides = vec![[0usize; 2]; scene.nodes.len()];
    for e in &scene.edges {
        let u = scene.index(&e.source.node).unwrap();
        let v = scene.index(&e.target.node).unwrap();
        let (a, b) = (membership[u], membership[v]);
        if a == b {
            local[u] = true;
            local[v] = true;
            continue;
        }
        cross.push((e, a, b));
        for (source, index, ep) in [(true, u, &e.source), (false, v, &e.target)] {
            let key = port_key(e, source);
            if ep.port.is_none() && !matches!(ep.constraint, PortConstraint::Free) {
                reserves[membership[index]].push((ep, key.clone()));
            }
            let flags = departures.entry(key).or_default();
            if (a < b) == source {
                flags.0 = true;
            } else {
                flags.1 = true;
            }
            if let Some(side @ (Side::E | Side::W)) = ep.constraint.side()
                && ep.port.is_none()
            {
                sides[index][usize::from(side == Side::E)] += 1;
            }
        }
    }
    let mut intrinsic = intrinsic_sizes(scene, options)?;
    // On a short wall the local layout can occupy the middle slots.
    // Leave room on both sides of that run for fixed-side vias before
    // partitioning. Named ports are already present in the local solve.
    for (i, [left, right]) in sides.into_iter().enumerate() {
        let count = left.max(right);
        if count == 0 || !local[i] {
            continue;
        }
        let node = &scene.nodes[i];
        if !node.container
            && !is_record_shape(&node.shape)
            && !is_compact_pseudostate(node)
            && !effective_annotations(
                scene,
                &node.id,
                &node.annotations,
                options.variant.as_deref(),
            )
            .iter()
            .any(|a| a.name == "pin")
        {
            let height =
                2. * options.corner + (count + 1) as f64 * options.port_spacing + options.margin;
            intrinsic[i].y = intrinsic[i].y.max(height);
        }
    }
    let mut plane_options = options.clone();
    plane_options.target_aspect_ratio *= names.len().min(4) as f64;
    let mut parts = Vec::with_capacity(names.len());
    let mut alternatives = Vec::new();
    let mut aliases = Vec::new();
    let mut pinned = Vec::with_capacity(names.len());
    let mut planes = Vec::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        let mut graph = views::filter_exact(scene, &keep[i]);
        // Captions measure the step number in the complete request.
        // A plane is one piece of the same drawing, so crossing a layer
        // must not restart its numbering.
        graph.flows.clone_from(&scene.flows);
        for node in &mut graph.nodes {
            if node.parent.as_ref().is_some_and(|p| !keep[i].contains(p)) {
                node.parent = None;
            }
        }
        // Exact offsets and clockwise orders must be solved with local
        // edges. Removing the other endpoint from this plane must not
        // release the slot. Keep a label-free reservation until the
        // per-plane transformations finish.
        // Sharing a short wall with a local edge, or sending multiple
        // links from a common hub, also needs a joint assignment. A lone
        // side choice can follow its caption after projection instead.
        let mut demand = BTreeMap::new();
        for (ep, _) in &reserves[i] {
            *demand
                .entry((ep.node.as_str(), ep.constraint.side()))
                .or_insert(0usize) += 1;
        }
        for e in &graph.edges {
            for ep in [&e.source, &e.target] {
                if matches!(ep.constraint.side(), Some(Side::E | Side::W))
                    || (graph.nodes.len() <= 3
                        && reserves[i].iter().all(|(p, _)| {
                            p.node == ep.node && p.constraint.side() == ep.constraint.side()
                        }))
                {
                    *demand
                        .entry((ep.node.as_str(), ep.constraint.side()))
                        .or_insert(0usize) += 1;
                }
            }
        }
        let demand: Vec<_> = reserves[i]
            .iter()
            .map(|(ep, _)| demand[&(ep.node.as_str(), ep.constraint.side())])
            .collect();
        for ((ep, key), count) in reserves[i].iter().zip(demand) {
            if matches!(ep.constraint, PortConstraint::FixedSide { .. }) && count < 2 {
                continue;
            }
            let index = graph.index(&ep.node).unwrap();
            let n = &mut graph.nodes[index];
            let mut id = format!("@{key}");
            while n.ports.contains_key(&id) {
                id.push('_');
            }
            aliases.push((i, format!("{}#{id}", n.id), key));
            n.ports.insert(
                id.clone(),
                Port {
                    id,
                    explicit: false,
                    label: String::new(),
                    constraint: ep.constraint.clone(),
                    origin: ep.span,
                },
            );
        }
        let sizes: Vec<_> = graph
            .nodes
            .iter()
            .map(|n| intrinsic[scene.index(&n.id).unwrap()])
            .collect();
        let packed = if cross.is_empty() {
            None
        } else {
            rows::pack_components(&graph, &plane_options, &sizes)
        };
        let mut layout = if let Some((layout, components)) = packed {
            alternatives.push(None);
            parts.push(components);
            layout
        } else {
            let mut layout = layout_plane(&graph, &plane_options, &sizes)?;
            rows::open_fan(&graph, &mut layout, options, &reserves[i], &departures);
            let variant = if cross.is_empty() {
                None
            } else {
                rows::variants(&graph, &mut layout, options, &sizes)
            };
            alternatives.push(variant);
            parts.push(rows::Components::default());
            layout
        };
        // Leave the approach to a named port open on the side where its
        // peers live. Keep the original position if another mark blocks it.
        for j in 0..layout.labels.len() {
            let label = &layout.labels[j];
            if label.callout {
                continue;
            }
            let Some(port) = layout.ports.get(&label.feature) else {
                continue;
            };
            let Some(&(below, above)) = departures.get(&label.feature) else {
                continue;
            };
            let original = label.bounds.y;
            if below == above
                || !matches!(port.side, Side::W | Side::E)
                || below != (original > port.point.y)
            {
                continue;
            }
            layout.labels[j].bounds.y = 2. * port.point.y - original;
            if !crate::labels::placements_clear(&graph, &layout) {
                layout.labels[j].bounds.y = original;
            }
        }
        pinned.push(graph.nodes.iter().any(|n| {
            effective_annotations(&graph, &n.id, &n.annotations, options.variant.as_deref())
                .iter()
                .any(|a| a.name == "pin")
        }));
        planes.push(Stratum {
            id: name.clone(),
            layout,
            index: i,
        });
    }
    // Uniform rows of isolated nodes can use the same adjacent-exchange pass.
    let free: Vec<_> = planes
        .iter()
        .zip(&alternatives)
        .map(|(p, v)| {
            let l = &p.layout;
            v.is_some()
                && l.ports.is_empty()
                && l.routes.is_empty()
                && l.labels.is_empty()
                && l.nodes.len() <= 8
                && l.nodes.values().all(|r| r.y == 0.)
        })
        .collect();
    rows::orient(&mut planes, alternatives, &cross);
    for i in 0..planes.len() {
        if free[i] {
            parts[i] = rows::Components::singletons(&planes[i].layout);
        }
    }
    rows::order_components(&mut planes, &parts, &cross);
    for (i, alias, key) in aliases {
        let ports = &mut planes[i].layout.ports;
        let mut port = ports
            .remove(&alias)
            .ok_or_else(|| Error::Layout(format!("missing reserved terminal {key}")))?;
        port.key = key.clone();
        ports.insert(key.clone(), port);
    }
    // Move each free plane as a rigid unit. Re-solving from individually
    // pulled coordinates distorts internal routes and branch columns.
    let mut deltas = vec![Vec::new(); planes.len()];
    // Weighted least squares on horizontal displacement. Give neighboring
    // planes the most influence because longer links use outside lanes.
    for &(e, a, b) in &cross {
        let d = terminal_x(scene, &planes[b].layout, e, false, options)
            - terminal_x(scene, &planes[a].layout, e, true, options);
        let w = 1. / (a.abs_diff(b) as f64).powi(4);
        deltas[a].push((b, d, w));
        deltas[b].push((a, -d, w));
    }
    // Gauss-Seidel updates stop at subpixel convergence. The sweep cap
    // also bounds work for weakly connected stacks of many planes.
    let mut offsets = vec![0.; planes.len()];
    for _ in 0..64 {
        let mut change = 0_f64;
        for (i, peers) in deltas.iter().enumerate() {
            if !pinned[i] && !peers.is_empty() {
                let mean = peers
                    .iter()
                    .map(|&(other, d, w)| (offsets[other] + d) * w)
                    .sum::<f64>()
                    / peers.iter().map(|p| p.2).sum::<f64>();
                change = change.max((mean - offsets[i]).abs());
                offsets[i] = mean;
            }
        }
        if change < 0.001 {
            break;
        }
    }
    let mut gaps: Vec<_> = planes
        .windows(2)
        .map(|p| {
            if p.iter().any(|p| p.layout.nodes.is_empty()) {
                EMPTY_GUTTER
            } else {
                GUTTER
            }
        })
        .collect();
    let mut tallest = vec![0_f64; gaps.len()];
    for &(e, a, b) in &cross {
        if a.abs_diff(b) == 1 {
            let text = crate::render::flow_caption(scene, e).unwrap_or_else(|| via_caption(e));
            let h = crate::labels::text_height(&crate::labels::wrap_text(&text, 180.));
            let i = a.min(b);
            tallest[i] = tallest[i].max(h);
            gaps[i] = gaps[i].max(h + 72.);
        }
    }
    // A long row needs clearance for fan-out before reaching the
    // caption band. Count incident links in each neighboring gap.
    let mut fans = BTreeMap::new();
    let mut walls = BTreeMap::new();
    for &(edge, a, b) in &cross {
        if a.abs_diff(b) != 1 {
            continue;
        }
        for ep in [&edge.source, &edge.target] {
            let gap = a.min(b);
            // A fan rounding the same wall needs one staggered turn per
            // path. Keep the whole turn band clear of the tallest caption.
            if let PortConstraint::FixedSide { side } = ep.constraint
                && ep.port.is_none()
            {
                let n = walls.entry((&ep.node, side, gap)).or_insert(0usize);
                let band = 2. * TRACK + *n as f64 * STAGGER + 2.;
                gaps[gap] = gaps[gap].max(tallest[gap] + 2. * band);
                *n += 1;
            }
            let degree = fans.entry((&ep.node, gap)).or_insert(0usize);
            *degree += 1;
            if *degree >= 5 {
                gaps[gap] = gaps[gap].max(32. * (*degree).min(16) as f64 + 16.);
            }
        }
    }
    let mut previous = 0.;
    let mut first = 0.;
    for (idx, plane) in planes.iter_mut().enumerate() {
        let graph = views::filter_exact(scene, &keep[idx]);
        let frame = plane_frame(&graph, &plane.layout);
        let dy = if idx == 0 {
            first = frame.y;
            0.
        } else {
            previous + gaps[idx - 1] - frame.top()
        };
        previous = frame.bottom() + dy;
        let dx = offsets[idx] + (frame.y + dy - first) * sin(theta);
        translate(&mut plane.layout, |_| Point::new(dx, dy));
    }
    rows::order_fan_ports(&mut planes, &cross);
    let mut vias = Vec::with_capacity(cross.len());
    for (e, a, b) in cross {
        for (ep, i) in [(&e.source, a), (&e.target, b)] {
            let node = scene.node(&ep.node).unwrap();
            let rect = planes[i].layout.nodes[&ep.node];
            if let Some((t, len)) = via_offset(ep, node, rect, options) {
                let corner = options.corner.min(len / 4.);
                if t < corner - 1e-5 || t > len - corner + 1e-5 {
                    return Err(Error::Layout(format!(
                        "via port outside the available face of {}",
                        node.id
                    )));
                }
            }
        }
        vias.push(Via {
            edge: e.id.clone(),
            source: planes[a].layout.nodes[&e.source.node].center(),
            target: planes[b].layout.nodes[&e.target.node].center(),
            source_layer: names[a].clone(),
            target_layer: names[b].clone(),
        });
    }
    Ok(Stack {
        planes,
        vias,
        theta,
    })
}

#[cfg(feature = "wasm-runtime")]
mod vias;

#[cfg(feature = "wasm-runtime")]
struct Surface {
    name: String,
    frame: Rect,
    heading: Rect,
}

#[cfg(feature = "wasm-runtime")]
fn compose(scene: &SceneGraph, stack: &Stack) -> Result<(SceneGraph, Layout, Vec<Surface>), Error> {
    let mut layout = Layout::default();
    let mut drawing = scene.clone();
    let mut surfaces: Vec<Surface> = Vec::new();
    for plane in &stack.planes {
        layout.nodes.extend(plane.layout.nodes.clone());
        layout.ports.extend(plane.layout.ports.clone());
        layout.routes.extend(plane.layout.routes.clone());
        layout.labels.extend(plane.layout.labels.clone());
        // A zone may span several planes. Let the renderer fit it to the
        // complete, translated membership instead of the last plane's subset.
        let keep = plane.layout.nodes.keys().cloned().collect();
        let mut frame = plane_frame(&views::filter_exact(scene, &keep), &plane.layout);
        if plane.layout.nodes.is_empty()
            && let Some(last) = surfaces.last()
        {
            frame.y = last.frame.bottom() + EMPTY_GUTTER + frame.h * 0.5;
            frame.x = (frame.y - surfaces[0].frame.y) * sin(stack.theta);
        }
        // The heading uses 12px type, while text_width measures at 15px.
        // Reserve a clear approach to the leftmost west-facing port.
        let width = crate::labels::text_width(&format!("Stratum: {}", plane.id)) * 12. / 15.;
        let left = frame.left() - (width + LayoutOptions::default().stub - 22.).max(0.);
        frame = Rect::new(
            (left + frame.right()) * 0.5,
            frame.y,
            frame.right() - left,
            frame.h,
        );
        let heading = Rect::new(
            frame.left() + 8. + width / 2.,
            frame.top() + 12.,
            width,
            24.,
        );
        surfaces.push(Surface {
            name: plane.id.clone(),
            frame,
            heading,
        });
    }
    vias::connect(&mut drawing, &mut layout, &mut surfaces, stack)?;
    Ok((drawing, layout, surfaces))
}

/// Presentation keeps the core renderer's silhouettes, directions, and labels
/// in both the SVG fallback and the WebGPU fill/text composition.
#[cfg(feature = "wasm-runtime")]
pub(crate) fn presentation(
    scene: &SceneGraph,
    mut stack: Stack,
) -> Result<serde_json::Value, Error> {
    let (drawing, mut layout, surfaces) = compose(scene, &stack)?;
    let mut svg = crate::render::svg(&drawing, &layout);
    let mut backdrops = String::new();
    let mut bounds = crate::render::bounds(&drawing, &layout);
    for Surface {
        name,
        frame: r,
        heading,
    } in &surfaces
    {
        use std::fmt::Write;
        bounds = bounds.union(r.inflate(4.));
        let _ = write!(
            backdrops,
            "<rect data-plane-background=\"{}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"12\" fill=\"var(--sd-plane,#edf3fa)\" fill-opacity=\"0.45\" stroke=\"var(--sd-muted,#73869b)\"/><text data-plane-label=\"{}\" x=\"{}\" y=\"{}\" style=\"font-size:12px;font-weight:600\">Stratum: {}</text>",
            crate::render::escape(name),
            r.left(),
            r.top(),
            r.w,
            r.h,
            crate::render::escape(name),
            heading.left(),
            r.top() + 16.,
            crate::render::escape(name)
        );
    }
    svg = svg.replacen("</style>", &format!("</style>{backdrops}"), 1);
    let accessible = svg
        .split("aria-labelledby=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    let rest = &svg[svg.find('>').unwrap() + 1..];
    svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" width=\"{}\" height=\"{}\" role=\"img\" aria-labelledby=\"{accessible}\">{rest}",
        bounds.left(),
        bounds.top(),
        bounds.w,
        bounds.h,
        bounds.w,
        bounds.h
    );
    // The final corner choices can permute anonymous slots on the
    // same wall. Report the same reservations as the painted drawing.
    for plane in &mut stack.planes {
        for (key, slot) in &mut plane.layout.ports {
            if let Some(port) = layout.ports.remove(key) {
                *slot = port;
            }
        }
    }
    let mut result = serde_json::to_value(stack).map_err(|e| Error::Layout(e.to_string()))?;
    result["svg"] = serde_json::json!(svg);
    result["description"] = serde_json::json!(crate::render::description(&drawing));
    Ok(result)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Unchanged,
    Added,
    Removed,
    Modified,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpatialDiff {
    pub base_scene: SceneGraph,
    pub base_layout: Layout,
    pub union: SceneGraph,
    pub layout: Layout,
    pub changes: BTreeMap<NodeId, Change>,
    pub edge_changes: BTreeMap<EdgeId, Change>,
}
pub fn compare(
    base: &SceneGraph,
    proposal: &SceneGraph,
    base_layout: &Layout,
    options: &LayoutOptions,
) -> Result<SpatialDiff, Error> {
    let mut union = proposal.clone();
    let mut changes = BTreeMap::new();
    for n in &base.nodes {
        if let Some(head) = proposal.node(&n.id) {
            let equal = n.label == head.label
                && n.shape == head.shape
                && n.parent == head.parent
                && attrs_equal(&n.attrs, &head.attrs)
                && annotations_equal(&n.annotations, &head.annotations)
                && n.ports.len() == head.ports.len()
                && n.ports.iter().all(|(id, p)| {
                    head.ports
                        .get(id)
                        .is_some_and(|q| p.label == q.label && p.constraint == q.constraint)
                });
            changes.insert(
                n.id.clone(),
                if equal {
                    Change::Unchanged
                } else {
                    Change::Modified
                },
            );
        } else {
            changes.insert(n.id.clone(), Change::Removed);
            union.nodes.push(n.clone());
        }
    }
    for n in &proposal.nodes {
        changes.entry(n.id.clone()).or_insert(Change::Added);
    }
    let mut edge_changes = BTreeMap::new();
    for e in &base.edges {
        if let Some(head) = proposal.edge(&e.id) {
            edge_changes.insert(
                e.id.clone(),
                if e.label == head.label {
                    Change::Unchanged
                } else {
                    Change::Modified
                },
            );
        } else {
            edge_changes.insert(e.id.clone(), Change::Removed);
            union.edges.push(e.clone());
        }
    }
    for e in &proposal.edges {
        edge_changes.entry(e.id.clone()).or_insert(Change::Added);
    }
    // Lock unobstructed unchanged nodes to base_layout, while softening colliding or
    // structurally coupled unpinned nodes so added neighbors push cleanly without infeasibility.
    let mut defer_pin = BTreeSet::new();
    let changed_ancestors: BTreeSet<String> = union
        .nodes
        .iter()
        .filter(|n| changes.get(&n.id) != Some(&Change::Unchanged))
        .flat_map(|n| ancestors(&union, &n.id))
        .chain(
            base.nodes
                .iter()
                .filter(|n| changes.get(&n.id) != Some(&Change::Unchanged))
                .flat_map(|n| ancestors(base, &n.id)),
        )
        .collect();
    defer_pin.extend(changed_ancestors.iter().cloned());

    // Only new or changed constraints can conflict with the old pins.
    // Compare the borrowed peer lists in declaration order.
    fn signature(r: &Relation) -> (usize, &[NodeId], bool, Option<u64>) {
        (
            r.axis as usize,
            &r.members,
            r.distribute,
            r.gap_grid.map(f64::to_bits),
        )
    }
    let mut base_rels: Vec<_> = base.relations.iter().map(signature).collect();
    base_rels.stable_sort_by(Ord::cmp);
    for r in &proposal.relations {
        if base_rels.binary_search(&signature(r)).is_err() {
            defer_pin.extend(r.members.iter().cloned());
        }
    }

    // Check explicit pinned additions/modifications and estimated node sizes overlapping base rects.
    let mut obstacle_boxes: Vec<(String, Rect)> = Vec::new();
    for n in &union.nodes {
        let ch = changes[&n.id];
        if ch == Change::Unchanged {
            continue;
        }
        if let Some(pin_pt) = explicit_numeric_pin(n, options.grid) {
            let approx = base_layout
                .nodes
                .get(&n.id)
                .copied()
                .unwrap_or(Rect::new(pin_pt.x, pin_pt.y, 120., 60.));
            obstacle_boxes.push((
                n.id.clone(),
                Rect::new(pin_pt.x, pin_pt.y, approx.w, approx.h),
            ));
        } else if ch == Change::Modified
            && let Some(r) = base_layout.nodes.get(&n.id)
        {
            obstacle_boxes.push((n.id.clone(), r.inflate(options.margin)));
        }
    }
    for n in &union.nodes {
        if changes[&n.id] == Change::Unchanged
            && !has_pin_annotation(n)
            && let Some(r) = base_layout.nodes.get(&n.id)
        {
            let padded = r.inflate(options.margin);
            if obstacle_boxes
                .iter()
                .any(|(other, box_r)| *other != n.id && rects_overlap(padded, *box_r))
            {
                defer_pin.insert(n.id.clone());
            }
        }
    }

    // Tier 1: pin all safe unchanged unpinned nodes; Tier 2: also relax 1-hop neighbors of changes;
    // Tier 3: relax all synthetic pins on unpinned unchanged nodes (keeping explicit pins intact).
    let mut one_hop_neighbors = defer_pin.clone();
    for e in &union.edges {
        if changes.get(&e.source.node) != Some(&Change::Unchanged) {
            one_hop_neighbors.insert(e.target.node.clone());
        }
        if changes.get(&e.target.node) != Some(&Change::Unchanged) {
            one_hop_neighbors.insert(e.source.node.clone());
        }
    }
    for n in &union.nodes {
        if let Some(p) = &n.parent
            && (changed_ancestors.contains(p) || changes.get(p) != Some(&Change::Unchanged))
        {
            one_hop_neighbors.insert(n.id.clone());
        }
    }
    let all_unpinned_unchanged: BTreeSet<String> = union
        .nodes
        .iter()
        .filter(|n| changes[&n.id] == Change::Unchanged && !has_pin_annotation(n))
        .map(|n| n.id.clone())
        .collect();

    let mut chosen = None;
    let mut last_err = None;
    // Try the exact prior boxes first. A union can temporarily double
    // the number of ports on an unchanged node. Let it grow only when
    // those ports genuinely cannot fit on the original face.
    for (relaxed, keep_size) in [
        (&defer_pin, true),
        (&defer_pin, false),
        (&one_hop_neighbors, false),
        (&all_unpinned_unchanged, false),
    ] {
        let mut attempt = union.clone();
        for n in &mut attempt.nodes {
            if changes[&n.id] == Change::Unchanged
                && !has_pin_annotation(n)
                && !relaxed.contains(&n.id)
                && let Some(r) = base_layout.nodes.get(&n.id)
            {
                let mut attrs: BTreeMap<_, _> = [
                    (
                        "x".into(),
                        Value {
                            text: format!("{}g", r.x / options.grid),
                            ..Default::default()
                        },
                    ),
                    (
                        "y".into(),
                        Value {
                            text: format!("{}g", r.y / options.grid),
                            ..Default::default()
                        },
                    ),
                ]
                .into_iter()
                .collect_tree();
                if keep_size && !n.container {
                    attrs.insert(
                        "lock".into(),
                        Value {
                            text: format!(
                                "[w: {}g, h: {}g]",
                                r.w / options.grid,
                                r.h / options.grid
                            ),
                            ..Default::default()
                        },
                    );
                }
                n.annotations.push(Annotation {
                    name: "pin".into(),
                    attrs,
                    ..Default::default()
                });
            }
        }
        match crate::layout::layout(&attempt, options, Some(base_layout)) {
            Ok(layout) => {
                chosen = Some((attempt, layout));
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }
    let (union, layout) = match chosen {
        Some(pair) => pair,
        None => return Err(last_err.expect("at least one attempt ran")),
    };
    Ok(SpatialDiff {
        base_scene: base.clone(),
        base_layout: base_layout.clone(),
        union,
        layout,
        changes,
        edge_changes,
    })
}

fn has_pin_annotation(node: &Node) -> bool {
    node.annotations.iter().any(|a| a.name == "pin")
}

fn explicit_numeric_pin(node: &Node, grid: f64) -> Option<Point> {
    let pin = node.annotations.iter().find(|a| a.name == "pin")?;
    if let Some(v) = pin.attrs.get("grid") {
        let mut parts = v.text.split(',').filter_map(|s| parse_pin_scalar(s, grid));
        if let (Some(x), Some(y)) = (parts.next(), parts.next()) {
            return Some(Point::new(x, y));
        }
    }
    let x = pin
        .attrs
        .get("x")
        .and_then(|v| parse_pin_scalar(&v.text, grid))?;
    let y = pin
        .attrs
        .get("y")
        .and_then(|v| parse_pin_scalar(&v.text, grid))?;
    Some(Point::new(x, y))
}

fn parse_pin_scalar(raw: &str, grid: f64) -> Option<f64> {
    let t = raw.trim();
    if let Some(px) = t.strip_suffix("px") {
        px.trim().parse::<f64>().ok()
    } else if let Some(g) = t.strip_suffix('g') {
        g.trim().parse::<f64>().ok().map(|v| v * grid)
    } else {
        t.parse::<f64>().ok().map(|v| v * grid)
    }
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MorphFrame {
    pub nodes: BTreeMap<NodeId, Rect>,
    pub opacity: BTreeMap<NodeId, f64>,
    pub metrics: BTreeMap<String, f64>,
}
pub fn morph(
    diff: &SpatialDiff,
    tau: f64,
    base_metrics: &BTreeMap<String, f64>,
    proposal_metrics: &BTreeMap<String, f64>,
) -> Result<MorphFrame, Error> {
    if !tau.is_finite() || !(0. ..=1.).contains(&tau) {
        return Err(Error::Edit("branch morph tau must be in [0,1]".into()));
    }
    let opacity = diff
        .changes
        .iter()
        .map(|(id, c)| {
            (
                id.clone(),
                match c {
                    Change::Added => tau,
                    Change::Removed => 1. - tau,
                    _ => 1.,
                },
            )
        })
        .collect();
    let keys: BTreeSet<_> = base_metrics
        .keys()
        .chain(proposal_metrics.keys())
        .cloned()
        .collect();
    let metrics = keys
        .into_iter()
        .map(|k| {
            let a = base_metrics.get(&k).copied().unwrap_or(0.);
            let b = proposal_metrics.get(&k).copied().unwrap_or(0.);
            (k, a + (b - a) * tau)
        })
        .collect();
    Ok(MorphFrame {
        nodes: diff
            .layout
            .nodes
            .iter()
            .map(|(id, to)| {
                let from = diff.base_layout.nodes.get(id).copied().unwrap_or(*to);
                (
                    id.clone(),
                    Rect::new(
                        from.x + (to.x - from.x) * tau,
                        from.y + (to.y - from.y) * tau,
                        from.w + (to.w - from.w) * tau,
                        from.h + (to.h - from.h) * tau,
                    ),
                )
            })
            .collect(),
        opacity,
        metrics,
    })
}
pub fn diff_svg(diff: &SpatialDiff, tau: f64) -> Result<String, Error> {
    let frame = morph(diff, tau, &BTreeMap::new(), &BTreeMap::new())?;
    let mut scene = diff.union.clone();
    let mut layout = diff.layout.clone();
    layout.nodes = frame.nodes.clone();
    if tau < 0.5 {
        for n in &mut scene.nodes {
            if let Some(old) = diff.base_scene.node(&n.id) {
                *n = old.clone();
            }
        }
        for e in &mut scene.edges {
            if let Some(old) = diff.base_scene.edge(&e.id) {
                *e = old.clone();
            }
        }
        // Record titles and named ports can exist in only one snapshot. They
        // must follow the chosen shape instead of leaking out of the union.
        layout.labels.retain(|label| {
            scene.node(&label.feature).is_none()
                || diff.changes.get(&label.feature) == Some(&Change::Added)
        });
        for label in &diff.base_layout.labels {
            if scene.node(&label.feature).is_some() {
                let mut label = label.clone();
                let from = diff.base_layout.nodes[&label.feature];
                let to = layout.nodes[&label.feature];
                label.bounds.x += to.x - from.x;
                label.bounds.y += to.y - from.y;
                layout.labels.push(label);
            }
        }
        layout.ports = layout
            .ports
            .into_iter()
            .filter(|(key, _)| {
                key.rsplit_once('#')
                    .is_none_or(|(node, _)| diff.changes.get(node) == Some(&Change::Added))
            })
            .collect_tree();
        for (key, port) in &diff.base_layout.ports {
            if let Some((node, _)) = key.rsplit_once('#') {
                let mut port = port.clone();
                let from = diff.base_layout.nodes[node];
                let to = layout.nodes[node];
                let horizontal = matches!(port.side, Side::E | Side::W);
                let offset = if horizontal {
                    (port.point.y - from.top()) / from.h * to.h
                } else {
                    (port.point.x - from.left()) / from.w * to.w
                };
                port.point = crate::shapes::attachment(
                    &scene.node(node).unwrap().shape,
                    to,
                    port.side,
                    offset,
                );
                layout.ports.insert(key.clone(), port);
            }
        }
    }
    let interpolate =
        |a: Point, b: Point| Point::new(a.x + (b.x - a.x) * tau, a.y + (b.y - a.y) * tau);
    for (key, p) in &mut layout.ports {
        if tau < 0.5 && key.contains('#') {
            continue;
        }
        if let Some(old) = diff.base_layout.ports.get(key) {
            p.point = interpolate(old.point, p.point);
            p.stub = interpolate(old.stub, p.stub);
        }
    }
    for (id, route) in &mut layout.routes {
        if let Some(old) = diff.base_layout.routes.get(id) {
            if tau == 0. {
                route.points = old.points.clone();
            } else if tau < 1. {
                let count = old.points.len().max(route.points.len());
                let target = route.points.clone();
                route.points = (0..count)
                    .map(|i| {
                        let t = i as f64 / (count - 1) as f64;
                        interpolate(
                            crate::render::at_arc(&old.points, t),
                            crate::render::at_arc(&target, t),
                        )
                    })
                    .collect();
            }
        }
    }
    for label in &mut layout.labels {
        if tau < 0.5 && scene.node(&label.feature).is_some() {
            continue;
        }
        if let Some(old) = diff
            .base_layout
            .labels
            .iter()
            .find(|p| p.feature == label.feature)
        {
            let a = old.bounds;
            let b = label.bounds;
            label.bounds = Rect::new(
                a.x + (b.x - a.x) * tau,
                a.y + (b.y - a.y) * tau,
                a.w + (b.w - a.w) * tau,
                a.h + (b.h - a.h) * tau,
            );
            if tau < 0.5 {
                label.text = old.text.clone();
            }
        }
    }
    // Interpolated rectangles and discrete shape changes still need exact
    // attachment points. Retarget modified endpoints to the current outline.
    for edge in &scene.edges {
        for (source, endpoint) in [(true, &edge.source), (false, &edge.target)] {
            if diff.changes.get(&endpoint.node) != Some(&Change::Modified) {
                continue;
            }
            let key = crate::layout::port_key(edge, source);
            if let Some(port) = layout.ports.get_mut(&key) {
                let node = scene.node(&endpoint.node).unwrap();
                port.point =
                    crate::shapes::ray_attachment(&node.shape, layout.nodes[&node.id], port.point);
                if let Some(route) = layout.routes.get_mut(&edge.id) {
                    let index = if source { 0 } else { route.points.len() - 1 };
                    route.points[index] = port.point;
                }
            }
        }
    }
    let mut svg = crate::render::svg_with_decorations(
        &scene,
        &layout,
        |id| match diff.edge_changes.get(id) {
            Some(Change::Added) => tau > 0.,
            Some(Change::Removed) => tau < 1.,
            _ => true,
        },
        |node, rect| {
            let Some(change) = diff.changes.get(&node.id) else {
                return String::new();
            };
            let color = match change {
                Change::Unchanged => return String::new(),
                Change::Added => "var(--sd-added,#29966f)",
                Change::Removed => "var(--sd-removed,#c58b22)",
                Change::Modified => "var(--sd-modified,#6276bd)",
            };
            let outline = crate::shapes::outline(&node.shape, rect);
            let dash = if *change == Change::Removed {
                " stroke-dasharray=\"4 3\""
            } else {
                ""
            };
            let hatch = if *change == Change::Removed {
                format!(
                    "<path data-change-hatch=\"true\" d=\"{outline}\" fill=\"url(#removed-hatch)\"/>"
                )
            } else {
                String::new()
            };
            let mark = match change {
                Change::Added => "+",
                Change::Removed => "−",
                Change::Modified => "~",
                _ => "",
            };
            let badge = format!(
                "<g data-change-badge=\"true\"><circle cx=\"{}\" cy=\"{}\" r=\"9\" fill=\"var(--sd-bg,#ffffff)\" stroke=\"{color}\"/><text x=\"{}\" y=\"{}\" text-anchor=\"middle\" dominant-baseline=\"central\" style=\"font-weight:700;font-size:13px;fill:var(--sd-fg,#233347)\">{mark}</text></g>",
                rect.right() + 8.,
                rect.top() - 8.,
                rect.right() + 8.,
                rect.top() - 8.
            );
            format!(
                "<g data-change=\"{}\" data-change-kind=\"{change:?}\"><title>{change:?}: {}</title><path data-change-outline=\"true\" d=\"{outline}\" fill=\"{color}\" fill-opacity=\"0.12\" stroke=\"{color}\" stroke-width=\"2.5\"{dash}/>{hatch}{badge}</g>",
                crate::render::escape(&node.id),
                crate::render::escape(&node.label)
            )
        },
    );
    if diff
        .changes
        .values()
        .any(|change| *change == Change::Removed)
    {
        svg = svg.replacen("</style>", "</style><style>.removed-node text{paint-order:stroke;stroke:var(--sd-bg,#fff7e6);stroke-width:3;stroke-linejoin:round}</style><defs><pattern id=\"removed-hatch\" width=\"8\" height=\"8\" patternUnits=\"userSpaceOnUse\"><path d=\"M 0 8 L 8 0\" stroke=\"var(--sd-removed,#c58b22)\" stroke-width=\"1\"/></pattern></defs>", 1);
    }
    for (id, change) in &diff.changes {
        let opacity = frame.opacity[id];
        if *change != Change::Unchanged {
            for tag in ["data-label", "data-owner-node"] {
                svg = svg.replace(
                    &format!("{tag}=\"{}\"", crate::render::escape(id)),
                    &format!(
                        "opacity=\"{opacity}\" {tag}=\"{}\"",
                        crate::render::escape(id)
                    ),
                );
            }
            let class = if *change == Change::Removed {
                " class=\"removed-node\""
            } else {
                ""
            };
            svg = svg.replace(
                &format!("<g data-node=\"{}\"", crate::render::escape(id)),
                &format!(
                    "<g opacity=\"{opacity}\"{class} data-node=\"{}\"",
                    crate::render::escape(id)
                ),
            );
        }
    }
    for (id, change) in &diff.edge_changes {
        let opacity = match change {
            Change::Added => tau,
            Change::Removed => 1. - tau,
            _ => 1.,
        };
        for tag in ["data-edge", "data-label"] {
            svg = svg.replace(
                &format!("{tag}=\"{}\"", crate::render::escape(id)),
                &format!(
                    "opacity=\"{opacity}\" {tag}=\"{}\"",
                    crate::render::escape(id)
                ),
            );
        }
    }

    for key in layout.ports.keys() {
        let opacity = if let Some((node, _)) = key.rsplit_once('#') {
            frame.opacity.get(node).copied().unwrap_or(1.)
        } else {
            let edge = key
                .strip_suffix(":source")
                .or_else(|| key.strip_suffix(":target"))
                .unwrap_or(key);
            match diff.edge_changes.get(edge) {
                Some(Change::Added) => tau,
                Some(Change::Removed) => 1. - tau,
                _ => 1.,
            }
        };
        for tag in ["data-port", "data-label"] {
            svg = svg.replace(
                &format!("{tag}=\"{}\"", crate::render::escape(key)),
                &format!(
                    "opacity=\"{opacity}\" {tag}=\"{}\"",
                    crate::render::escape(key)
                ),
            );
        }
    }
    if tau == 0. || tau == 1. {
        let keep = frame
            .opacity
            .iter()
            .filter(|(_, opacity)| **opacity > 0.)
            .map(|(id, _)| id.clone())
            .collect();
        let mut visible = views::filter_exact(&scene, &keep);
        visible
            .edges
            .retain(|edge| match diff.edge_changes.get(&edge.id) {
                Some(Change::Added) => tau > 0.,
                Some(Change::Removed) => tau < 1.,
                _ => true,
            });
        if let (Some(start), Some(end)) = (svg.find("<desc id=\""), svg.find("</desc>")) {
            let start = start + svg[start..].find('>').unwrap() + 1;
            svg.replace_range(
                start..end,
                &crate::render::escape(&crate::render::description(&visible)),
            );
        }
    }
    let bounds = crate::render::bounds(&scene, &layout);
    let legend = format!(
        "<g data-diff-legend=\"true\" aria-label=\"Changes: added, removed, modified\"><text x=\"{}\" y=\"{}\" style=\"font-size:13px\">+ Added · − Removed · ~ Modified</text></g>",
        bounds.left() + 12.,
        bounds.bottom() + 20.
    );
    svg = svg.replace("</svg>", &format!("{legend}</svg>"));
    let root_end = svg.find('>').unwrap();
    let rest = &svg[root_end + 1..];
    let accessible = svg
        .split("aria-labelledby=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" width=\"{}\" height=\"{}\" role=\"img\" aria-labelledby=\"{accessible}\">{rest}",
        bounds.left(),
        bounds.top(),
        bounds.w,
        bounds.h + 36.,
        bounds.w,
        bounds.h + 36.
    );
    Ok(crate::render::namespace_svg(svg))
}

fn attrs_equal(a: &Attributes, b: &Attributes) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(k, v)| b.get(k).is_some_and(|w| v.text == w.text))
}
fn annotations_equal(a: &[Annotation], b: &[Annotation]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.name == b.name && attrs_equal(&a.attrs, &b.attrs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_slots_on_two_layers_share_the_same_clockwise_order() {
        let layout = |a: &str, b: &str| {
            let src = format!(
                "strata [clients, data]\na [stratum: clients]\nb [stratum: clients]\nc [stratum: data]\na.S{a} -> b: local\na.S{b} -> c: remote"
            );
            let scene = crate::model::lower(&crate::syntax::parse(&src));
            strata(&scene, &LayoutOptions::default(), 0.4)
        };
        let stack = layout("(order: 1)", "(order: 2)").unwrap();
        let plane = &stack.planes[0].layout;
        let first = plane.ports["a->b:source"].point;
        let second = plane.ports["a->c:source"].point;
        assert!(first.x - second.x >= LayoutOptions::default().port_spacing - 1e-6);
        assert_eq!(first.y, second.y);
        assert_eq!(plane.ports.len(), 3);
        assert_eq!(plane.labels.len(), 1);
        assert!(layout("(pos: 2)", "(pos: 2)").is_err());
        assert!(layout("@0.5", "@0.5").is_err());

        let two_remote = "strata [clients, data]\na [stratum: clients]\nb [stratum: data]\nc [stratum: data]\na.S(pos: 2) -> b\na.S(pos: 2) -> c";
        let scene = crate::model::lower(&crate::syntax::parse(two_remote));
        assert!(strata(&scene, &LayoutOptions::default(), 0.).is_err());
    }

    #[test]
    fn fixed_side_fans_reserve_space_for_local_connections_and_order_peers() {
        let opts = LayoutOptions::default();
        for (face, side) in [
            ("N", Side::N),
            ("E", Side::E),
            ("S", Side::S),
            ("W", Side::W),
        ] {
            for count in [2, 6, 12] {
                let mut text = format!(
                    "strata [dispatch, workers]\nhub [stratum: dispatch]\nhub.{face}@0.5 -> log: record\n"
                );
                for i in 0..count {
                    text.push_str(&format!("s{i} [stratum: workers]\n"));
                    if i % 3 == 0 {
                        text.push_str(&format!("s{i} -> hub.{face}: reply\n"));
                    } else {
                        text.push_str(&format!("hub.{face} -> s{i}: run\n"));
                    }
                }
                let scene = crate::model::lower(&crate::syntax::parse(&text));
                let stack = strata(&scene, &opts, 0.4).unwrap();
                let plane = &stack.planes[0].layout;
                let local = &plane.ports["hub->log:source"];
                let along = |p: Point| {
                    if matches!(side, Side::W | Side::E) {
                        p.y
                    } else {
                        p.x
                    }
                };
                assert!((along(local.point) - along(plane.nodes["hub"].center())).abs() < 1e-5);
                let mut occupied = vec![along(local.point)];
                for edge in scene.edges.iter().skip(1) {
                    let p = &plane.ports[&port_key(edge, edge.source.node == "hub")];
                    assert_eq!(p.side, side);
                    let at = along(p.point);
                    assert!(
                        occupied
                            .iter()
                            .all(|x| (x - at).abs() >= opts.port_spacing - 1e-5)
                    );
                    occupied.push(at);
                }
                if side == Side::S {
                    assert!(occupied[1..].windows(2).all(|w| w[0] < w[1]));
                }
                assert_eq!(stack.vias.len(), count);
                #[cfg(feature = "wasm-runtime")]
                presentation(&scene, stack).unwrap();
            }
        }
    }

    #[test]
    fn independent_regions_keep_their_children_and_local_attachments_together() {
        let scene = crate::model::lower(&crate::syntax::parse(include_str!(
            "../tests/fixtures/stack-regions.diagram"
        )));
        let opts = LayoutOptions::default();
        let stack = strata(&scene, &opts, 0.4).unwrap();
        let clients = &stack.planes[0].layout.nodes;
        assert!(clients["app0"].x < clients["app2"].x && clients["app2"].x < clients["app1"].x);
        let gateway = &stack.planes[1].layout;
        let [west, east] = ["region0", "region1"].map(|id| gateway.nodes[id]);
        assert!(west.right() < east.left());
        for id in ["region0", "region1"] {
            let nodes = &gateway.nodes;
            for child in ["api", "auth", "journal"] {
                assert!(nodes[id].encloses(nodes[&format!("{id}.{child}")]));
            }
        }
        let jobs = &stack.planes[2].layout.nodes;
        assert!(jobs.values().all(|r| (r.y - jobs["b0"].y).abs() < 1e-6));
        for plane in &stack.planes {
            let ids = plane.layout.nodes.keys().cloned().collect();
            let graph = views::filter_exact(&scene, &ids);
            validate(&graph, &plane.layout, &opts).unwrap();
        }
    }

    #[test]
    fn cross_plane_ports_contribute_to_intrinsic_size_before_layout() {
        let draw = |pin: &str| {
            let text = format!(
                "strata [app, data]\na [stratum: app] {pin}\nb [stratum: data]\na.S(pos: 10) -> b.W(pos: 7): store"
            );
            let scene = crate::model::lower(&crate::syntax::parse(&text));
            strata(&scene, &LayoutOptions::default(), 0.)
        };
        let stack = draw("").unwrap();
        assert!(stack.planes[0].layout.nodes["a"].w >= 172.);
        assert!(stack.planes[1].layout.nodes["b"].h >= 124.);
        assert!(draw("@pin(lock: [w: 6g])").is_err());
        assert!(draw("@pin(lock: [w: 12g])").is_ok());
    }

    #[test]
    fn via_coupling_translates_pinned_and_free_rows_without_deforming_them() {
        let scene = crate::model::lower(&crate::syntax::parse(
            "strata [ui, services]\nform @pin(grid: 0, 0)\nsubmit @pin(grid: 24, 0)\napi [stratum: services]\nqueue [stratum: services]\nform -> submit: post\napi -> queue: accept\nsubmit -> queue: dispatch\n",
        ));
        let options = LayoutOptions::default();
        let flat = strata(&scene, &options, 0.).unwrap();
        let tilted = strata(&scene, &options, 0.4).unwrap();
        assert_eq!(flat.planes[0].layout.nodes, tilted.planes[0].layout.nodes);
        assert_eq!(flat.planes[0].layout.nodes["submit"].x, 24. * options.grid);
        let a = &flat.planes[1].layout;
        let b = &tilted.planes[1].layout;
        assert!((a.nodes["queue"].x - 24. * options.grid).abs() < 1e-5);
        let dx = b.nodes["api"].x - a.nodes["api"].x;
        assert!(dx > 0.);
        for id in ["api", "queue"] {
            assert!((a.nodes[id].x + dx - b.nodes[id].x).abs() < 1e-5);
            assert_eq!(a.nodes[id].y, b.nodes[id].y);
        }
        for (id, r) in &a.routes {
            assert_eq!(r.points.len(), b.routes[id].points.len());
            for (p, q) in r.points.iter().zip(&b.routes[id].points) {
                assert!(p.offset(dx, 0.).distance(*q) < 1e-5);
            }
        }
    }

    #[test]
    fn strata_stacks_by_actual_plane_heights_and_couples_via_x() {
        let source = "\
strata [app, hardware]
stack [stratum: app] {
  top @pin(grid: 0, 0)
  mid @pin(grid: 0, 12)
  bot @pin(grid: 0, 24)
  top -> mid -> bot
}
bridge [stratum: app] @pin(grid: 24, 0)
host [stratum: hardware]
bridge -> host [relation: runs_on]
";
        let diag = crate::compile(source).unwrap();
        let stack = strata(&diag.scene, &LayoutOptions::default(), 0.).unwrap();
        assert_eq!(stack.planes.len(), 2);
        let p0_max = stack.planes[0]
            .layout
            .nodes
            .values()
            .map(|r| r.bottom())
            .fold(f64::NEG_INFINITY, f64::max);
        let p1_min = stack.planes[1].layout.nodes["host"].top();
        assert!(
            p1_min >= p0_max + 159.9,
            "tall plane 0 (bottom={p0_max}) must not overlap plane 1 (top={p1_min})"
        );
        // `bridge` sits at x = 14g = 224 in plane 0; coupled `host` should move toward positive x.
        assert!(
            stack.planes[1].layout.nodes["host"].x > 50.,
            "cross-stratum via X endpoint coupling should pull unpinned host toward bridge: got {}",
            stack.planes[1].layout.nodes["host"].x
        );
    }

    #[test]
    fn compare_relaxes_colliding_unchanged_node_without_infeasibility() {
        let options = LayoutOptions::default();
        let base = crate::compile("a -> b\nfar @pin(grid: 40, 0)\n").unwrap();
        let a_pos = base.layout.nodes["a"];
        let gx = (a_pos.x / options.grid).round() as i64;
        let gy = (a_pos.y / options.grid).round() as i64;
        // `proposal` explicitly pins a new node `added` directly over `a`'s old position.
        let prop_src =
            format!("a -> b\nfar @pin(grid: 40, 0)\nadded @pin(grid: {gx}, {gy})\na -> added\n");
        let proposal = crate::model::lower(&crate::syntax::parse(&prop_src));
        let diff = compare(&base.scene, &proposal, &base.layout, &options).unwrap();
        assert!(crate::layout::validate(&diff.union, &diff.layout, &options).is_ok());
        // Distant unobstructed node keeps exact coordinate while colliding `a` yields cleanly.
        assert_eq!(diff.layout.nodes["far"].x, base.layout.nodes["far"].x);
        assert!(!rects_overlap(
            diff.layout.nodes["a"],
            diff.layout.nodes["added"]
        ));
    }
}

#[cfg(all(test, feature = "wasm-runtime"))]
mod presentation_tests {
    #[test]
    fn stack_presentation_preserves_directions_labels_and_plane_names() {
        let d=crate::compile("strata [app, hardware]\napi [stratum: app]\nworker [stratum: app]\nhost [stratum: hardware]\napi -> worker: RPC\napi -> host [relation: runs_on]\nworker -> host [relation: runs_on]\n").unwrap();
        let stack = super::strata(&d.scene, &Default::default(), 0.4).unwrap();
        let result = super::presentation(&d.scene, stack).unwrap();
        let svg = result["svg"].as_str().unwrap();
        assert_eq!(svg.matches("data-arrowhead=\"end\"").count(), 3);
        assert!(svg.contains("RPC") && svg.contains("runs on"));
        assert!(svg.contains("Stratum: app") && svg.contains("Stratum: hardware"));
        assert!(svg.contains("stroke-dasharray=\"6 4\""));
    }
}
