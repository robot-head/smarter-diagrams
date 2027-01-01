//! Reserve caption space between neighboring planes, then route the
//! dashed connections through their own captions.
use super::*;
use crate::labels::{self, LabelPlacement};

const CROSSING: f64 = 680.;

// Least-squares projection onto ordered centers with fixed separations.
// Subtract the cumulative widths to reduce to isotonic regression.
fn pack(row: &mut [LabelPlacement]) {
    row.stable_sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
    let mut blocks: Vec<(f64, usize)> = Vec::new();
    let mut left = 0.;
    for l in row.iter_mut() {
        let offset = left + l.bounds.w * 0.5;
        left += l.bounds.w + 20.;
        let mut sum = l.bounds.x - offset;
        let mut n = 1;
        while let Some(&(s, m)) = blocks.last() {
            if s / m as f64 <= sum / n as f64 {
                break;
            }
            blocks.pop();
            sum += s;
            n += m;
        }
        blocks.push((sum, n));
        l.bounds.x = offset;
    }
    let mut it = row.iter_mut();
    for (sum, n) in blocks {
        for l in it.by_ref().take(n) {
            l.bounds.x += sum / n as f64;
            l.anchor = l.bounds.center();
        }
    }
}

struct CaptionRows {
    rows: Vec<LabelPlacement>,
    outer: Vec<(LabelPlacement, f64)>,
    area: Rect,
    optional: bool,
}

impl CaptionRows {
    // Low bits choose the exterior side of each bypass. On large stacks
    // keep each bypass on the side nearer its endpoints.
    fn place(&self, assignment: Option<usize>) -> (Vec<LabelPlacement>, OrderedMap<String, bool>) {
        let mut labels = self.rows.clone();
        let mut area = self.area;
        let mut outside = OrderedMap::new();
        for (k, (mut label, mid)) in self.outer.iter().cloned().enumerate() {
            let right = assignment.map_or(mid >= area.x, |m| m & (1 << k) != 0);
            let margin = label.bounds.w / 2. + 22.;
            label.bounds.x = if right {
                area.right() + margin
            } else {
                area.left() - margin
            };
            label.anchor = label.bounds.center();
            outside.insert(label.feature.clone(), right);
            area = area.union(label.bounds);
            labels.push(label);
        }
        (labels, outside)
    }
}

fn caption_rows(
    drawing: &SceneGraph,
    layout: &Layout,
    surfaces: &[Surface],
    stack: &Stack,
    bypass: bool,
) -> CaptionRows {
    let mut outer = Vec::new();
    let mut rows = vec![Vec::new(); surfaces.len()];
    let mut candidates = Vec::new();
    for via in &stack.vias {
        let edge = drawing.edge(&via.edge).unwrap();
        let text = labels::connection_text(drawing, edge);
        let (a, b, top) = if via.source.y < via.target.y {
            (via.source, via.target, &via.source_layer)
        } else {
            (via.target, via.source, &via.target_layer)
        };
        let i = surfaces.iter().position(|s| &s.name == top).unwrap();
        let j = surfaces
            .iter()
            .rposition(|s| s.name == via.source_layer || s.name == via.target_layer)
            .unwrap();
        let y = (surfaces[i].frame.bottom() + surfaces[j].frame.top()) * 0.5;
        let down = via.source.y < via.target.y;
        let start = terminal_x(drawing, layout, edge, down, &LayoutOptions::default());
        let end = terminal_x(drawing, layout, edge, !down, &LayoutOptions::default());
        let x = start + (end - start) * (y - a.y) / (b.y - a.y);
        let slot = LabelPlacement {
            feature: edge.id.clone(),
            bounds: Rect::new(
                x,
                y,
                labels::text_width(&text) + 12.,
                labels::text_height(&text),
            ),
            text,
            anchor: a,
            knockout: true,
            callout: false,
            orthogonal_leader: false,
            horizontal: true,
            slide: 0.5,
        };
        if j > i + 1 {
            outer.push((slot, (a.x + b.x) / 2.));
        } else {
            candidates.push((i, a.x, b.x, slot));
        }
    }
    // Leave room for skipped planes first. Otherwise one link with
    // multiple inversions can go around the outside of the stack.
    let mut detour = None;
    if bypass && outer.is_empty() {
        for (ix, (i, a, b, l)) in candidates.iter().enumerate() {
            if *i != 0 && *i + 2 != surfaces.len() {
                continue;
            }
            let e = drawing.edge(&l.feature).unwrap();
            let (top, bottom) = if layout.nodes[&e.source.node].y < layout.nodes[&e.target.node].y {
                (&e.source, &e.target)
            } else {
                (&e.target, &e.source)
            };
            let faces_out = (*i == 0 && top.constraint.side() == Some(Side::N))
                || (*i + 2 == surfaces.len() && bottom.constraint.side() == Some(Side::S));
            // A group can round both corners in parallel. Do not single
            // out one member solely because it faces away from the gap.
            let alone = |end: &Endpoint| {
                !candidates.iter().any(|(_, _, _, other)| {
                    if l.feature == other.feature {
                        return false;
                    }
                    let edge = drawing.edge(&other.feature).unwrap();
                    [&edge.source, &edge.target]
                        .iter()
                        .any(|p| p.node == end.node && p.constraint == end.constraint)
                })
            };
            let fan = faces_out
                && ((top.constraint.side() == Some(Side::N) && !alone(top))
                    || (bottom.constraint.side() == Some(Side::S) && !alone(bottom)));
            let score = 2 * usize::from(faces_out && !fan)
                + candidates
                    .iter()
                    .filter(|(j, x, y, _)| i == j && (x - a) * (y - b) < -1.)
                    .count();
            if score >= 2 && detour.is_none_or(|(n, _)| score > n) {
                detour = Some((score, ix));
            }
        }
    }
    for (ix, (i, a, b, l)) in candidates.into_iter().enumerate() {
        if detour.is_some_and(|(_, k)| k == ix) {
            outer.push((l, if i == 0 { b } else { a }));
        } else {
            rows[i].push(l);
        }
    }
    rows.iter_mut().for_each(|r| pack(r));
    let labels: Vec<_> = rows.into_iter().flatten().collect();
    let area = surfaces
        .iter()
        .map(|s| s.frame)
        .chain(labels.iter().map(|l| l.bounds))
        .reduce(Rect::union)
        .unwrap();
    outer.stable_sort_by(|a, b| a.0.bounds.y.total_cmp(&b.0.bounds.y));
    CaptionRows {
        rows: labels,
        optional: detour.is_some(),
        outer,
        area,
    }
}

fn terminals(
    drawing: &SceneGraph,
    layout: &Layout,
    labels: &[LabelPlacement],
    outside: &OrderedMap<String, bool>,
    surfaces: &[Surface],
) -> Result<OrderedMap<String, PortPlacement>, Error> {
    let mut groups = OrderedMap::new();
    for l in labels {
        let e = drawing.edge(&l.feature).unwrap();
        for (s, ep) in [(true, &e.source), (false, &e.target)] {
            let key = port_key(e, s);
            if layout.ports.contains_key(&key) {
                continue;
            }
            // Named, ordered and exact ports have already been solved with
            // the local edges. Only anonymous flexible ends remain.
            if ep.port.is_some()
                || !matches!(
                    ep.constraint,
                    PortConstraint::Free | PortConstraint::FixedSide { .. }
                )
            {
                return Err(Error::Layout(format!("missing reserved port {key}")));
            }
            let r = layout.nodes[&ep.node];
            let side = ep.constraint.side().unwrap_or_else(|| {
                if let Some(&right) = outside.get(&l.feature) {
                    let open = layout.nodes.values().all(|p| {
                        (p.y - r.y).abs() >= p.h / 2. || if right { p.x <= r.x } else { p.x >= r.x }
                    });
                    if open {
                        return if right { Side::E } else { Side::W };
                    }
                    if r.y < l.bounds.y && surfaces.first().unwrap().frame.contains(r.center()) {
                        return Side::N;
                    }
                    if r.y > l.bounds.y && surfaces.last().unwrap().frame.contains(r.center()) {
                        return Side::S;
                    }
                }
                // A second node in front of a terminal in a single column
                // leaves an unobstructed side wall for the inter-plane link.
                if let Some(Surface { frame, .. }) =
                    surfaces.iter().find(|s| s.frame.contains(r.center()))
                {
                    let mut column = true;
                    let mut blocked = false;
                    for p in layout.nodes.values().filter(|p| frame.contains(p.center())) {
                        column &= (p.x - r.x).abs() < 1e-6;
                        blocked |= (l.bounds.y - r.y) * (p.y - r.y) > 0.;
                    }
                    if column && blocked {
                        return if l.bounds.x >= r.x { Side::E } else { Side::W };
                    }
                }
                if l.bounds.y > r.y {
                    Side::S
                } else if drawing.node(&ep.node).unwrap().shape == "sql_table" {
                    if l.bounds.x < r.x { Side::W } else { Side::E }
                } else {
                    Side::N
                }
            });
            let order = if matches!(side, Side::N | Side::S) {
                l.bounds.x
            } else {
                l.bounds.y
            };
            groups
                .entry((&ep.node, side))
                .or_insert_with(Vec::new)
                .push((key, order, ep, l.anchor));
        }
    }
    let mut result = OrderedMap::<String, PortPlacement>::new();
    let options = LayoutOptions::default();
    for ((id, side), mut ends) in groups {
        let n = drawing.node(id).unwrap();
        let r = layout.nodes[id];
        let length = if matches!(side, Side::N | Side::S) {
            r.w
        } else {
            r.h
        };
        ends.stable_sort_by(|a, b| a.1.total_cmp(&b.1));
        let occupied: Vec<_> = layout
            .ports
            .values()
            .filter(|p| r.inflate(2.).contains(p.point))
            .collect();
        let count = ends.len() as f64;
        let pitch = (length / count).min(26.);
        for (i, (key, _, ep, anchor)) in ends.into_iter().enumerate() {
            let at = length * 0.5 + (i as f64 - (count - 1.) * 0.5) * pitch;
            let mut selected = None;
            let mut best = f64::INFINITY;
            for face in [side, Side::E, Side::W, Side::S, Side::N] {
                if face != side && ep.constraint != PortConstraint::Free {
                    continue;
                }
                let len = if matches!(face, Side::N | Side::S) {
                    r.w
                } else {
                    r.h
                };
                let target = if face == side { at } else { len * 0.5 };
                let corner = options.corner.min(len / 2.);
                // Test the planned center first, then walk away from it
                // to avoid any caption or terminal already on this wall.
                'trial: for step in 0..=16 {
                    let toward = if matches!(face, Side::N | Side::S) {
                        anchor.x - r.x
                    } else {
                        anchor.y - r.y
                    };
                    let delta = -toward.signum()
                        * ((step + 1) / 2) as f64
                        * 8.
                        * if step % 2 == 0 { 1. } else { -1. };
                    let t = (target + delta).clamp(corner, len - corner);
                    let mut cost = if face == side { 0. } else { 80. } + (t - target).abs();
                    if cost >= best {
                        continue;
                    }
                    let q = PortPlacement::at(n, r, face, t, &key, &options);
                    if layout
                        .labels
                        .iter()
                        .any(|l| labels::segment_hits(q.point, q.stub, l.bounds.inflate(4.)))
                        || drawing.nodes.iter().any(|other| {
                            other.id != *id
                                && !other.container
                                && labels::segment_hits(
                                    q.point,
                                    q.stub,
                                    layout.nodes[&other.id].inflate(7.),
                                )
                        })
                        || surfaces
                            .iter()
                            .any(|s| labels::segment_hits(q.point, q.stub, s.heading.inflate(9.)))
                        || sql_table_title_rect(n, r)
                            .is_some_and(|h| labels::segment_hits(q.point, q.stub, h.inflate(7.)))
                    {
                        continue;
                    }
                    if drawing.nodes.iter().filter(|p| p.container).any(|p| {
                        container_header_rect_with_ports(p, layout.nodes[&p.id], &layout.ports)
                            .is_some_and(|h| labels::segment_hits(q.stub, anchor, h.inflate(10.)))
                    }) {
                        cost += 112.;
                    }
                    if layout.routes.values().any(|r| {
                        r.points
                            .windows(2)
                            .any(|seg| labels::segments_intersect(q.point, q.stub, seg[0], seg[1]))
                    }) {
                        cost += 200.;
                    }
                    for other in occupied.iter().copied().chain(result.values()) {
                        if q.side == other.side
                            && q.stub.distance(other.stub) < options.port_spacing - 1e-5
                        {
                            continue 'trial;
                        }
                        let d = q.point.distance(other.point);
                        cost += 12. * (14. - d).max(0.) + 90. * (9. - d).max(0.);
                    }
                    if cost < best {
                        selected = Some(q);
                        best = cost;
                    }
                    if best == 0. {
                        break;
                    }
                }
                if best == 0. {
                    break;
                }
            }
            let p = selected.ok_or_else(|| Error::Layout(format!("no clear slot for {key}")))?;
            result.insert(key, p);
        }
    }
    Ok(result)
}

pub(super) fn connect(
    drawing: &mut SceneGraph,
    layout: &mut Layout,
    surfaces: &mut [Surface],
    stack: &Stack,
) -> Result<(), Error> {
    if stack.vias.is_empty() {
        return Ok(());
    }
    let mut west = OrderedMap::new();
    for via in &stack.vias {
        let e = drawing
            .edges
            .iter_mut()
            .find(|e| e.id == via.edge)
            .ok_or_else(|| Error::Layout("unknown via".into()))?;
        e.attrs.insert(
            "style".into(),
            Value {
                text: "dashed".into(),
                ..Default::default()
            },
        );
        e.label = via_caption(e);
        // The leftmost track of a fan must clear the title before
        // the other planes and their exterior labels are routed.
        let source = via.source.y > via.target.y;
        let ep = if source { &e.source } else { &e.target };
        if ep.port.is_none()
            && matches!(ep.constraint, PortConstraint::FixedSide { side: Side::W })
            && let Some(port) = layout.ports.get(&port_key(e, source))
        {
            let (count, x) = west.entry(ep.node.clone()).or_insert((0usize, port.stub.x));
            *count += 1;
            *x = x.min(port.stub.x);
        }
    }
    for (node, (count, x)) in west {
        if count > 1
            && let Some(s) = surfaces
                .iter_mut()
                .find(|s| s.frame.contains(layout.nodes[&node].center()))
        {
            let shift = (s.heading.right() + TRACK * (count + 1) as f64 - x).max(0.);
            s.heading.x -= shift;
            s.frame.x -= shift * 0.5;
            s.frame.w += shift;
        }
    }
    let rows = caption_rows(drawing, layout, surfaces, stack, true);
    // Hold exterior choices fixed when testing the opposite routing
    // order. Only revisit the winning assignment on a small stack.
    let n = rows.outer.len();
    if n > 4 || stack.vias.len() > 36 || drawing.nodes.len() > 64 {
        let (captions, outside) = rows.place(None);
        return route_vias(drawing, layout, surfaces, captions, &outside, false).map(|_| ());
    }
    let trials = 1usize << n;
    let solve = |mask: usize, reverse: bool| {
        let mut next = layout.clone();
        let (captions, outside) = if mask == trials {
            caption_rows(drawing, layout, surfaces, stack, false).place(None)
        } else {
            rows.place(Some(mask))
        };
        let cost = route_vias(drawing, &mut next, surfaces, captions, &outside, reverse)?;
        Ok((next, cost, mask))
    };
    let mut best = f64::INFINITY;
    let mut chosen = Err(Error::Layout("no feasible exterior via placement".into()));
    for mask in 0..trials + usize::from(rows.optional) {
        match solve(mask, false) {
            Ok((next, cost, index)) if cost.work < best => {
                best = cost.work;
                chosen = Ok((next, cost, index));
            }
            Err(e) if chosen.is_err() => chosen = Err(e),
            _ => {}
        }
    }
    let (mut next, cost, mask) = chosen?;
    if cost.intersections > 0
        && stack.vias.len() > 1
        && let Ok((alt, price, _)) = solve(mask, true)
        && price.intersections < cost.intersections
        && price.work < cost.work
        && !price.sharp
    {
        next = alt;
    }
    *layout = next;
    Ok(())
}

// Given independently sorted wall slots and caption centers, estimate
// horizontal travel by clamping the projected anchors to the frame.
// In addition to that travel, moving out one lane
// adds two horizontal and two vertical runs of one pitch each.
//
// The difference in total length between k+1 left tracks and k left
// tracks is twice the expression below. It increases with k since both
// lists are sorted. Stop at the first nonnegative marginal cost.
fn left_tracks(frame: Rect, pairs: impl ExactSizeIterator<Item = (f64, f64)>) -> usize {
    let n = pairs.len();
    for (k, (stub, anchor)) in pairs.enumerate() {
        let x = anchor.clamp(frame.left(), frame.right());
        let balance = (2 * k + 1) as f64 - n as f64;
        if stub + x - 2. * frame.x + 2. * TRACK * balance >= 0. {
            return k;
        }
    }
    n
}

// Only anonymous reservations on a wall facing away from the caption
// can exchange slots here. Each reservation stays on its original face.
fn split_fan(
    layout: &mut Layout,
    ends: &mut [(PortPlacement, &LabelPlacement)],
    frame: Rect,
) -> usize {
    let mut slots: Vec<_> = ends.iter().map(|(p, _)| (p.point, p.stub)).collect();
    slots.stable_sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    let pairs = slots
        .iter()
        .zip(ends.iter())
        .map(|((_, stub), (_, caption))| (stub.x, caption.anchor.x));
    let left = left_tracks(frame, pairs);
    // On each side the edge nearer the corner uses the inner track.
    slots[..left].reverse();
    slots[left..].reverse();
    for ((port, _), (point, stub)) in ends.iter_mut().zip(slots) {
        port.point = point;
        port.stub = stub;
        layout.ports.insert(port.key.clone(), port.clone());
    }
    left
}

fn point_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let square = dx * dx + dy * dy;
    if square < 1e-12 {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / square).clamp(0., 1.);
    p.distance(a.offset(t * dx, t * dy))
}

// A group leaving the same fixed wall can turn as a nested set.
// Carry them first to parallel tracks, then spread out across the
// caption gap. A blocked track still uses the ordinary visibility search.
fn fan_tracks(
    drawing: &SceneGraph,
    layout: &mut Layout,
    surfaces: &[Surface],
    labels: &[LabelPlacement],
    outside: &OrderedMap<String, bool>,
) -> OrderedMap<String, Vec<Point>> {
    let mut groups = OrderedMap::new();
    for l in labels {
        if outside.contains_key(&l.feature) {
            continue;
        }
        let e = drawing.edge(&l.feature).unwrap();
        for (s, ep) in [(true, &e.source), (false, &e.target)] {
            let PortConstraint::FixedSide { side } = ep.constraint else {
                continue;
            };
            if ep.port.is_some() {
                continue;
            }
            let port = &layout.ports[&port_key(e, s)];
            let below = l.bounds.y > port.point.y;
            groups
                .entry((&ep.node, side, below))
                .or_insert_with(Vec::new)
                .push((port.clone(), l));
        }
    }
    let mut result = OrderedMap::new();
    for ((node, side, below), mut ends) in groups {
        let n = ends.len();
        if n < 2 {
            continue;
        }
        ends.stable_sort_by(|a, b| a.1.bounds.x.total_cmp(&b.1.bounds.x));
        let r = layout.nodes[node];
        let Some(s) = surfaces.iter().find(|s| s.frame.contains(r.center())) else {
            continue;
        };
        let f = s.frame;
        let sy = if below { 1. } else { -1. };
        // Turn outside the frame when a diagonal could clip the heading.
        // Leave straight runs beside the tallest caption in this group
        // so the tracks of shorter neighbors clear its text.
        let launch = if below {
            f.bottom() - TRACK
        } else {
            f.top() - TRACK
        };
        let h = ends.iter().map(|(_, l)| l.bounds.h).fold(0., f64::max);
        let facing = matches!((below, side), (true, Side::S) | (false, Side::N));
        // Keep the direct, shorter fan if the departures are easy to
        // tell apart and none has to bend around the frame heading.
        if facing
            && ends
                .iter()
                .all(|(p, l)| !labels::segment_hits(p.stub, l.anchor, s.heading.inflate(9.)))
            && ends.windows(2).all(|pair| {
                let (a, b) = (pair[0].0.stub, pair[1].0.stub);
                point_to_segment(a, b, pair[1].1.anchor) >= STAGGER
                    && point_to_segment(b, a, pair[0].1.anchor) >= STAGGER
            })
        {
            continue;
        }
        let left = if !facing && matches!(side, Side::N | Side::S) {
            split_fan(layout, &mut ends, f)
        } else {
            0
        };
        for (j, (p, l)) in ends.into_iter().enumerate() {
            let mut pts = vec![p.point, p.stub];
            let lane = match side {
                Side::E => p.stub.x + TRACK * (j + 1) as f64,
                Side::W => p.stub.x - TRACK * (n - j) as f64,
                _ if facing => p.stub.x,
                _ => {
                    let (lane, k) = if j < left {
                        let k = (left - j) as f64;
                        (f.left() - k * TRACK, k)
                    } else {
                        let k = (j - left + 1) as f64;
                        (f.right() + k * TRACK, k)
                    };
                    let y = if below {
                        f.top() - k * TRACK
                    } else {
                        f.bottom() + k * TRACK
                    };
                    pts.push(Point::new(p.stub.x, y));
                    pts.push(Point::new(lane, y));
                    lane
                }
            };
            if matches!(side, Side::W | Side::E) {
                pts.push(Point::new(lane, p.stub.y));
            }
            // Along a shallow diagonal even a full track of horizontal
            // spacing can project to less than a pixel. Stagger both
            // bends, with the first lane on the inside of each turn.
            let k = if l.anchor.x < lane { j } else { n - j - 1 };
            let gate = l.anchor.y - sy * (h / 2. + TRACK);
            let step = STAGGER.min((gate - launch).abs() / (n - 1) as f64);
            pts.push(Point::new(lane, launch + sy * step * k as f64));
            pts.push(Point::new(
                l.anchor.x,
                gate - sy * step * (n - k - 1) as f64,
            ));
            pts.push(l.anchor);
            result.insert(p.key.clone(), pts);
        }
    }
    result
}

#[derive(Default)]
struct ViaCost {
    work: f64,
    intersections: usize,
    sharp: bool,
}

impl ViaCost {
    // Keep turns and intersections in the same units as line length.
    // The charge per segment includes a constant per edge in every trial.
    fn add(&mut self, path: &[Point], ink: &[(Point, Point)]) {
        self.sharp |= path.windows(3).any(|p| {
            let (a, b, c) = (p[0], p[1], p[2]);
            let dot = (a.x - b.x) * (c.x - b.x) + (a.y - b.y) * (c.y - b.y);
            dot > std::f64::consts::FRAC_1_SQRT_2 * a.distance(b) * b.distance(c)
        });
        for seg in path.windows(2) {
            self.work += seg[0].distance(seg[1]) + 24.;
            for &(u, v) in ink {
                if labels::segments_intersect(seg[0], seg[1], u, v) {
                    self.work += CROSSING;
                    self.intersections += 1;
                }
            }
        }
    }
}

fn route_vias(
    drawing: &SceneGraph,
    layout: &mut Layout,
    surfaces: &[Surface],
    mut captions: Vec<LabelPlacement>,
    outside: &OrderedMap<String, bool>,
    reverse: bool,
) -> Result<ViaCost, Error> {
    let mut cost = ViaCost::default();

    layout
        .ports
        .extend(terminals(drawing, layout, &captions, outside, surfaces)?);
    let fans = fan_tracks(drawing, layout, surfaces, &captions, outside);
    let mut obstacles: Vec<_> = surfaces.iter().map(|s| s.heading.inflate(9.)).collect();
    obstacles.extend(layout.labels.iter().map(|l| l.bounds.inflate(4.)));
    for n in &drawing.nodes {
        let r = layout.nodes[&n.id];
        if !n.container || is_record_shape(&n.shape) {
            obstacles.push(r.inflate(7.));
        } else if let Some(h) = container_header_rect_with_ports(n, r, &layout.ports) {
            obstacles.push(h.inflate(7.));
        }
        if let Some(h) = sql_table_title_rect(n, r) {
            obstacles.push(h.inflate(7.));
        }
    }
    // A shaft can graze the base of a head even when it misses the
    // node. Keep the full tip and base clear, unless another attachment
    // is already fixed inside that margin.
    for e in &drawing.edges {
        if e.kind == EdgeKind::Undirected {
            continue;
        }
        for source in [false, true] {
            if source && e.kind != EdgeKind::Bidirectional {
                continue;
            }
            let p = &layout.ports[&port_key(e, source)];
            let (nx, ny) = p.side.normal();
            let center = p.point.offset(nx * 7., ny * 7.);
            let rect = Rect::new(center.x, center.y, 14., 14.);
            if !layout.ports.values().any(|other| rect.contains(other.stub)) {
                obstacles.push(rect);
            }
        }
    }
    let mut ink = Vec::new();
    for r in layout.routes.values() {
        let points = crate::routing::coalesced(&r.points);
        ink.extend(points.windows(2).map(|p| (p[0], p[1])));
    }
    let solid = ink.len();
    let mut lanes = OrderedMap::new();
    let start = obstacles.len();
    obstacles.extend(captions.iter().map(|c| c.bounds.inflate(10.)));
    for i in 0..captions.len() {
        let k = if reverse { captions.len() - 1 - i } else { i };
        let l = &mut captions[k];
        let e = drawing.edge(&l.feature).unwrap();
        // Each caption is an obstacle for every path except its own.
        let own = obstacles.swap_remove(start + k);
        let mut leg = |source| {
            let port = &layout.ports[&port_key(e, source)];
            if let Some(points) = fans.get(&port.key)
                && points[1..].windows(2).all(|pair| {
                    !obstacles
                        .iter()
                        .any(|r| labels::segment_hits(pair[0], pair[1], *r))
                })
            {
                return Ok(points.clone());
            }
            let mut gate = l.anchor;
            if outside.contains_key(&l.feature) {
                if let Some(points) =
                    along_frame(port, l.anchor, surfaces, &mut lanes, &obstacles, &ink)
                {
                    return Ok(points);
                }
                // A blocked approach must still enter the label from its
                // own side, leaving a short vertical run above or below it.
                gate.y += (port.point.y - gate.y).signum() * (l.bounds.h * 0.5 + 28.);
            }
            let mut points = vec![port.point];
            points.extend(clear_route(port, gate, &obstacles, &ink, solid, reverse)?);
            if gate != l.anchor {
                points.push(l.anchor);
            }
            Ok::<_, Error>(points)
        };
        let mut points = leg(true)?;
        let end = leg(false)?;
        let length = |ps: &[Point]| ps.windows(2).map(|p| p[0].distance(p[1])).sum::<f64>();
        let before = length(&points);
        l.slide = before / (before + length(&end));
        points.extend(end.into_iter().rev().skip(1));
        cost.add(&points, &ink);
        ink.extend(points.windows(2).map(|p| (p[0], p[1])));
        layout.routes.insert(
            e.id.clone(),
            Route {
                edge: e.id.clone(),
                points,
            },
        );
        obstacles.push(own);
        let last = obstacles.len() - 1;
        obstacles.swap(start + k, last);
    }
    layout.labels.extend(captions);
    Ok(cost)
}

// A horizontal lane belongs to one edge of one plane. Approaches from
// the outer edge nest outwards. Approaches between planes nest inwards,
// stopping before they reach the frame. A blocked lane falls back to A*.
fn along_frame(
    port: &PortPlacement,
    anchor: Point,
    surfaces: &[Surface],
    lanes: &mut OrderedMap<(usize, Side), f64>,
    obstacles: &[Rect],
    ink: &[(Point, Point)],
) -> Option<Vec<Point>> {
    let upper = port.point.y < anchor.y;
    let i = surfaces.iter().position(|s| s.frame.contains(port.point))?;
    let frame = surfaces[i].frame;
    let lane = lanes.entry((i, port.side)).or_default();
    let margin = if (port.side == Side::N) == upper {
        20. + *lane
    } else {
        22. - *lane
    };
    let y = match port.side {
        Side::N => frame.top() - margin,
        Side::S => frame.bottom() + margin,
        _ => port.point.y,
    };
    let mut points = vec![port.point];
    if y != port.point.y {
        points.push(Point::new(port.point.x, y));
    }
    points.extend([Point::new(anchor.x, y), anchor]);
    let separated = |p: &[Point]| !ink.iter().any(|&(a, b)| follows(p[0], p[1], a, b));
    let (dx, dy) = port.side.normal();
    let forward = (points[1].x - port.point.x) * dx + (points[1].y - port.point.y) * dy;
    if margin >= 8.
        && forward >= 16.
        && (upper && y < anchor.y - 22. || !upper && y > anchor.y + 22.)
        && points.windows(2).all(|p| {
            separated(p)
                && !obstacles
                    .iter()
                    .any(|r| labels::segment_hits(p[0], p[1], *r) && !r.contains(port.point))
        })
    {
        if y != port.point.y {
            *lane += 12.;
        }
        return Some(points);
    }
    if !matches!(port.side, Side::W | Side::E) {
        return None;
    }
    // A second box on the same row blocks the lateral exit. Take the
    // outward lane from the end of the mandatory stub instead.
    let around = if upper { Side::N } else { Side::S };
    let lane = lanes.entry((i, around)).or_default();
    let y = if upper {
        frame.top() - 20. - *lane
    } else {
        frame.bottom() + 20. + *lane
    };
    let path = [
        port.stub,
        Point::new(port.stub.x, y),
        Point::new(anchor.x, y),
        anchor,
    ];
    if path.windows(2).any(|p| {
        !separated(p)
            || obstacles
                .iter()
                .any(|r| labels::segment_hits(p[0], p[1], *r))
    }) {
        return None;
    }
    *lane += 12.;
    points.truncate(1);
    points.extend(path);
    Some(points)
}

// Check long nearly parallel runs in the local coordinates of the first
// segment. A diagonal can follow a wall even when the lines never meet.
fn follows(a: Point, b: Point, u: Point, v: Point) -> bool {
    if a.x.max(b.x) + 4.5 < u.x.min(v.x)
        || u.x.max(v.x) + 4.5 < a.x.min(b.x)
        || a.y.max(b.y) + 4.5 < u.y.min(v.y)
        || u.y.max(v.y) + 4.5 < a.y.min(b.y)
    {
        return false;
    }
    let len = a.distance(b);
    let span = u.distance(v);
    if len < 8. || span < 8. {
        return false;
    }
    let dx = (b.x - a.x) / len;
    let dy = (b.y - a.y) / len;
    if (dx * (v.y - u.y) - dy * (v.x - u.x)).abs() > 0.12 * span {
        return false;
    }
    let local = |q: Point| {
        Point::new(
            (q.x - a.x) * dx + (q.y - a.y) * dy,
            (q.y - a.y) * dx - (q.x - a.x) * dy,
        )
    };
    let (u, v) = (local(u), local(v));
    if u.x.max(v.x).min(len) - u.x.min(v.x).max(0.) < 6. {
        return false;
    }
    labels::segment_hits(u, v, Rect::new(len * 0.5, 0., len, 9.))
}

/// A* over visible corners of the inflated obstacles. The straight-line
/// heuristic is admissible because bend and intersection costs are nonnegative.
/// A clear straight segment can be accepted without building the graph.
fn clear_route(
    port: &PortPlacement,
    b: Point,
    obstacles: &[Rect],
    ink: &[(Point, Point)],
    solid: usize,
    retry: bool,
) -> Result<Vec<Point>, Error> {
    let a = port.stub;
    let (nx, ny) = port.side.normal();
    let clear = |p: Point, q: Point| {
        if p == a {
            if (q.x - p.x) * nx + (q.y - p.y) * ny < -0.6 * p.distance(q) {
                return false;
            }
        } else if labels::segments_intersect(port.point, a, p, q) {
            return false;
        }
        !obstacles.iter().any(|r| labels::segment_hits(p, q, *r))
    };
    let y_direction = (b.y - a.y).signum();
    let penalty = |a: Point, b: Point| {
        let mut cost = if a != port.stub && (b.y - a.y) * y_direction < -0.4 * a.distance(b) {
            90.
        } else {
            0.
        };
        for (i, &(u, v)) in ink.iter().enumerate() {
            if follows(a, b, u, v) {
                cost += if retry {
                    CROSSING + 275.
                } else if i < solid {
                    380.
                } else {
                    275.
                };
            } else if crate::labels::segments_intersect(a, b, u, v) {
                // Reversing priority is most useful when the new
                // follower can spend a few more bends to avoid a hit.
                cost += if retry {
                    CROSSING * 0.25
                } else if i < solid {
                    80.
                } else {
                    42.
                };
            }
        }
        cost
    };
    if clear(a, b) && penalty(a, b) == 0. {
        return Ok(vec![a, b]);
    }
    let mut points = vec![a, b];
    for offset in [-20., 20.] {
        points.push(a.offset(ny * offset, -nx * offset));
    }
    points.push(a.offset(nx * 24., ny * 24.));

    // The second set of corners lets neighboring vias turn on distinct
    // tracks even when their shortest detour uses the same obstacle.
    for r in obstacles.iter().flat_map(|r| [*r, r.inflate(12.)]) {
        points.extend([
            Point::new(r.left(), r.top()),
            Point::new(r.right(), r.top()),
            Point::new(r.right(), r.bottom()),
            Point::new(r.left(), r.bottom()),
        ]);
    }
    // Keep the two halves of an inline connection on opposite sides of
    // its caption. An overshoot here turns the text into a dead end.
    points.retain(|p| (p.y - b.y) * (b.y - a.y) <= 0.);
    // Points inside another inflated obstacle have no incident visibility
    // edges. Drop them before the search, retaining the two endpoints.
    points
        .retain(|&p| p == a || p == b || !obstacles.iter().any(|&r| labels::segment_hits(p, p, r)));
    let remaining: Vec<_> = points.iter().map(|p| p.distance(b)).collect();
    let mut distance = vec![f64::INFINITY; points.len()];
    let mut previous = vec![None; points.len()];
    let mut visited = vec![false; points.len()];
    distance[0] = 0.;
    for _ in 0..points.len() {
        let Some(i) = (0..points.len())
            .filter(|&i| !visited[i])
            .min_by(|&i, &j| (distance[i] + remaining[i]).total_cmp(&(distance[j] + remaining[j])))
        else {
            break;
        };
        if !distance[i].is_finite() {
            break;
        }
        if i == 1 {
            break;
        }
        visited[i] = true;
        for j in 0..points.len() {
            if visited[j] {
                continue;
            }
            let base = distance[i] + points[i].distance(points[j]);
            let turn = if j == 1 { 0. } else { 14. };
            // Penalties are nonnegative. Test the cheaper lower bound
            // before checking every obstacle and prior line.
            if base + turn >= distance[j]
                || base + turn + remaining[j] > distance[1] + 1e-6
                || !clear(points[i], points[j])
            {
                continue;
            }
            let next = base + penalty(points[i], points[j]) + turn;
            if next < distance[j] {
                distance[j] = next;
                previous[j] = Some(i);
            }
        }
    }
    if !distance[1].is_finite() {
        return Err(Error::Layout(
            "no clear via path between the attachment and caption".into(),
        ));
    }
    let mut route = vec![b];
    let mut i = 1;
    while let Some(parent) = previous[i] {
        route.push(points[parent]);
        i = parent;
    }
    route.reverse();
    Ok(route)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marginal_split_matches_every_corner_partition() {
        let frame = Rect::new(60., 0., 480., 120.);
        for n in 2..=14 {
            for offset in [-300., -30., 120., 300.] {
                let slots = (0..n).map(|i| 16. * i as f64 - 100.);
                let anchors = (0..n).map(|i| 48. * i as f64 + offset);
                let pairs = slots.zip(anchors);
                let left = left_tracks(frame, pairs.clone());
                // Directly measure every nested path in the rectilinear
                // estimate, omitting the vertical distance common to all.
                let length = |k: usize| {
                    pairs
                        .clone()
                        .enumerate()
                        .map(|(i, (slot, anchor))| {
                            let (x, level) = if i < k {
                                (frame.left(), k - i)
                            } else {
                                (frame.right(), i - k + 1)
                            };
                            let rise = level as f64 * TRACK;
                            let lane = if i < k { x - rise } else { x + rise };
                            let target = anchor.clamp(frame.left(), frame.right());
                            (slot - lane).abs() + 2. * rise + (target - lane).abs()
                        })
                        .sum::<f64>()
                };
                for k in 0..=n {
                    assert!(length(left) <= length(k) + 1e-8);
                }
            }
        }
    }

    #[test]
    fn fixed_fans_leave_the_heading_and_tallest_caption_clear() {
        // The first group used to braid around the heading. In the
        // second the last caption wraps to a second line next to a short
        // caption. A premature bend crossed the solid write path.
        for src in [
            include_str!("../../tests/fixtures/stack-arrivals.diagram"),
            include_str!("../../tests/fixtures/stack-corners.diagram"),
            include_str!("../../tests/fixtures/stack-heading.diagram"),
            include_str!("../../tests/fixtures/stack-facing.diagram"),
        ] {
            let scene = crate::model::lower(&crate::syntax::parse(src));
            for theta in [0., 0.4, std::f64::consts::FRAC_PI_4] {
                let stack = strata(&scene, &LayoutOptions::default(), theta).unwrap();
                let (_, layout, surfaces) = compose(&scene, &stack).unwrap();
                let mut tracks: Vec<(Point, Point)> = Vec::new();
                for r in layout.routes.values() {
                    for s in r.points.windows(2) {
                        assert!(
                            !tracks
                                .iter()
                                .any(|&(u, v)| labels::segments_intersect(s[0], s[1], u, v)),
                            "crossing at {} with tilt {theta}",
                            r.edge
                        );
                        assert!(!surfaces.iter().any(|p| labels::segment_hits(
                            s[0],
                            s[1],
                            p.heading.inflate(8.)
                        )));
                    }
                    tracks.extend(r.points.windows(2).map(|s| (s[0], s[1])));
                }
            }
        }
    }

    #[test]
    fn neighboring_fan_paths_stay_visibly_separate_even_on_shallow_approaches() {
        // The reindex and retry paths never crossed but shared almost
        // the same ink at the corner. The facing fan had a similar
        // pinch at the wall below the close and publish captions.
        for src in [
            include_str!("../../tests/fixtures/stack-corners.diagram"),
            include_str!("../../tests/fixtures/stack-facing.diagram"),
            include_str!("../../tests/fixtures/stack-heading.diagram"),
        ] {
            let scene = crate::model::lower(&crate::syntax::parse(src));
            for theta in [0., 0.4, std::f64::consts::FRAC_PI_4] {
                let stack = strata(&scene, &LayoutOptions::default(), theta).unwrap();
                let (_, layout, _) = compose(&scene, &stack).unwrap();
                for a in &stack.vias {
                    for b in &stack.vias {
                        if a.edge == b.edge {
                            continue;
                        }
                        for &p in &layout.routes[&a.edge].points {
                            for seg in layout.routes[&b.edge].points.windows(2) {
                                let gap = point_to_segment(p, seg[0], seg[1]);
                                assert!(
                                    gap >= 8.,
                                    "{} and {} only {gap} px apart at {theta}",
                                    a.edge,
                                    b.edge
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_second_routing_order_can_nest_two_long_bypasses() {
        let src = include_str!("../../tests/fixtures/stack-nested.diagram");
        let scene = crate::model::lower(&crate::syntax::parse(src));
        let stack = strata(&scene, &LayoutOptions::default(), 0.).unwrap();
        let (_, layout, _) = compose(&scene, &stack).unwrap();
        // Two outside links from the application row share Host A.
        // They should not cross one another or the two application edges.
        for id in ["m01->m30", "m00->m30"] {
            for (other, r) in &layout.routes {
                if id != other {
                    assert!(
                        !layout.routes[id].points.windows(2).any(|s| r
                            .points
                            .windows(2)
                            .any(|t| labels::segments_intersect(s[0], s[1], t[0], t[1]))),
                        "{id} crossed {other}"
                    );
                }
            }
        }
    }

    #[test]
    fn distinguish_closely_following_segments_from_crossings_and_clear_runs() {
        let a = Point::new(-35., 2.);
        let b = Point::new(34., 2.);
        let u = Point::new(-12., -1.);
        let v = Point::new(22., 0.);
        for (p, q) in [(a, b), (b, a)] {
            for (r, s) in [(u, v), (v, u)] {
                assert!(follows(p, q, r, s));
                assert!(follows(r, s, p, q));
                assert!(!follows(p, q, r.offset(0., 12.), s.offset(0., 12.)));
            }
            assert!(!follows(p, q, u, u.offset(0., 26.)));
            assert!(!follows(p, q, b, b.offset(20., 0.)));
        }
    }

    #[test]
    fn backwards_destination_does_not_double_back_over_the_tip() {
        let port = PortPlacement {
            point: Point::default(),
            stub: Point::new(0., 16.),
            side: Side::S,
            key: "target".into(),
        };
        let end = Point::new(0., -64.);
        let path = clear_route(&port, end, &[], &[], 0, false).unwrap();
        assert_eq!(path.first(), Some(&port.stub));
        assert_eq!(path.last(), Some(&end));
        assert!(path.len() > 2);
        assert!(path[1].x.abs() > 1.);
        assert!(
            path[1..]
                .windows(2)
                .all(|p| !labels::segments_intersect(port.point, port.stub, p[0], p[1]))
        );
    }

    #[test]
    fn caption_rows_preserve_order_and_minimize_squared_displacement() {
        let mut row = Vec::new();
        let mut targets = Vec::new();
        for (i, (target, w)) in [
            (15., 70.),
            (18., 20.),
            (200., 60.),
            (207., 110.),
            (325., 90.),
            (600., 100.),
        ]
        .into_iter()
        .enumerate()
        {
            row.push(LabelPlacement {
                feature: i.to_string(),
                text: String::new(),
                bounds: Rect::new(target, 12., w, 24.),
                anchor: Point::default(),
                knockout: true,
                callout: false,
                orthogonal_leader: false,
                horizontal: true,
                slide: 0.5,
            });
            targets.push(target);
        }
        pack(&mut row);
        // KKT conditions for consecutive separation inequalities. Each
        // prefix deficit is the multiplier for the next gap. Any gap
        // with slack must have zero multiplier.
        let mut deficit = 0.;
        for (i, l) in row.iter().enumerate() {
            assert_eq!(l.anchor, l.bounds.center());
            deficit += targets[i] - l.bounds.x;
            assert!(deficit >= -1e-8);
            if let Some(next) = row.get(i + 1) {
                let slack = next.bounds.left() - l.bounds.right() - 20.;
                assert!(slack >= -1e-8);
                assert!((slack * deficit).abs() < 1e-6);
            }
        }
        assert!(deficit.abs() < 1e-8);
    }
}
