//! Give return traffic its own side of the path. A lane owns both ports
//! and its caption. Only complete, independently validated groups compete.
use super::*;
use Side::{E, N, S, W};

fn endpoint(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &mut Layout,
    e: &Edge,
    source: bool,
    side: Side,
    coord: f64,
) -> PortPlacement {
    let ep = if source { &e.source } else { &e.target };
    let r = l.nodes[&ep.node];
    let key = port_key(e, source);
    let t = coord
        - if matches!(side, N | S) {
            r.left()
        } else {
            r.top()
        };
    let p = PortPlacement::at(scene.node(&ep.node).unwrap(), r, side, t, &key, o);
    l.ports.insert(key, p.clone());
    p
}

// Put a reciprocal pair on distinct parallel tracks and turn the labels
// outward. The usable interval is the overlap of the two facing walls.
fn pair(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &mut Layout,
    a: &Edge,
    b: &Edge,
    flip: bool,
) -> bool {
    let from = l.nodes[&a.source.node];
    let to = l.nodes[&a.target.node];
    let across = (to.x - from.x).abs() - (from.w + to.w) * 0.5 >= 2. * o.stub;
    let (start, end, lo, hi) = if across {
        (
            E,
            W,
            from.top().max(to.top()),
            from.bottom().min(to.bottom()),
        )
    } else {
        (
            S,
            N,
            from.left().max(to.left()),
            from.right().min(to.right()),
        )
    };
    if hi - lo < o.corner * 2. + o.port_spacing {
        return false;
    }
    let direction = if across { to.x > from.x } else { to.y > from.y };
    for (i, e) in [a, b].iter().enumerate() {
        let (u, v) = if direction == (i == 0) {
            (start, end)
        } else {
            (end, start)
        };
        let side = if (i == 0) == flip { 1. } else { -1. };
        let offset = (lo + hi + side * o.port_spacing) * 0.5;
        let src = endpoint(scene, o, l, e, true, u, offset);
        let dst = endpoint(scene, o, l, e, false, v, offset);
        l.routes.get_mut(&e.id).unwrap().points = vec![src.point, src.stub, dst.stub, dst.point];
    }
    for (i, e) in [a, b].iter().enumerate() {
        let _ = labels::place_beside(l, e, if (i == 0) == flip { 1. } else { -1. }, None);
    }
    true
}

// A loop on one free face needs two turns. Budget both stubs, enough
// length for the anchor, and the outside half-plane for the words.
fn turn(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout, e: &Edge, side: Side) -> bool {
    let r = l.nodes[&e.source.node];
    let horizontal = matches!(side, N | S);
    let (center, span) = if horizontal { (r.x, r.w) } else { (r.y, r.h) };
    let half = (span * 0.5 - o.corner).min(0.32 * span);
    if half < (0.5 * o.port_spacing).max(16.) {
        return false;
    }
    let a = endpoint(scene, o, l, e, true, side, center - half);
    let b = endpoint(scene, o, l, e, false, side, center + half);
    let (dx, dy) = side.normal();
    let corner = |p: Point| p.offset(dx * o.lane_spacing, dy * o.lane_spacing);
    let (u, v) = (corner(a.stub), corner(b.stub));
    l.routes.get_mut(&e.id).unwrap().points = vec![a.point, a.stub, u, v, b.stub, b.point];
    if let Some(p) = l.labels.iter_mut().find(|p| p.feature == e.id) {
        p.anchor = Point::new((u.x + v.x) * 0.5, (u.y + v.y) * 0.5);
        p.horizontal = horizontal;
        p.bounds.x = p.anchor.x + dx * (6. + p.bounds.w * 0.5);
        p.bounds.y = p.anchor.y + dy * (6. + p.bounds.h * 0.5);
        p.knockout = false;
        p.callout = false;
        p.orthogonal_leader = false;
    }
    true
}

pub(super) fn lanes(s: &mut Search) {
    let (scene, o, base) = (s.scene, s.o, &s.base.layout);
    let groups = crate::topology::components(scene);
    if groups.len() == scene.nodes.len()
        && !scene.edges.iter().any(|e| e.source.node == e.target.node)
    {
        // Nested shortcuts are the forward analogue of return lanes.
        // The component order is topological. Requiring every consecutive
        // transfer makes the spine independent of declaration order.
        if s.left > 0 && scene.edges.len() >= groups.len() {
            let spine: Vec<_> = groups.into_iter().flatten().collect();
            if spine.windows(2).all(|p| {
                scene.edges.iter().any(|e| {
                    e.source.node == scene.nodes[p[0]].id && e.target.node == scene.nodes[p[1]].id
                })
            }) {
                folded(s, &spine, false);
            }
        }
        return;
    }
    let seed = s.best.as_ref().map_or(base, |c| &c.layout).clone();
    let mut left = o.polish_steps;
    for (i, e) in scene.edges.iter().enumerate() {
        let same = e.source.node == e.target.node;
        let other = scene.edges[..i]
            .iter()
            .find(|p| p.target.node == e.source.node && p.source.node == e.target.node);
        if !same && other.is_none() {
            continue;
        }
        for (j, face) in [N, S, E, W].into_iter().enumerate() {
            if left == 0 {
                break;
            }
            if !same && j > 1 {
                break;
            }
            left -= 1;
            let mut l = seed.clone();
            let changed = if same {
                turn(scene, o, &mut l, e, face)
            } else {
                pair(scene, o, &mut l, e, other.unwrap(), j == 1)
            };
            if !changed || validate_geometry(scene, &l, o).is_err() {
                continue;
            }
            labels::attach_edges(&mut l.labels, &l.routes);
            s.offer(l.clone());
            let width = o.width_limited(crate::render::bounds(scene, &l));
            if let Some(l) = spacing::tighten(scene, o, &l, width, width, true, false) {
                s.offer(l);
            }
        }
    }
    for group in groups {
        if group.len() >= 3 && s.left > 0 {
            fold(s, &group);
        }
    }
}

// Keep the longest run of successive transfers together. A two-column
// cycle reads down one side and back up the other. Chords within a column
// use its exterior, leaving the space between columns to cross-links.
// The other strongly connected components retain their coordinates.
fn fold(s: &mut Search, group: &[usize]) {
    let scene = s.scene;
    let n = group.len();
    let mut order = Vec::new();
    for e in &scene.edges {
        let a = scene.index(&e.source.node).unwrap();
        if group.contains(&a) {
            order.push(a);
            break;
        }
    }
    while order.len() < n {
        let last = &scene.nodes[*order.last().unwrap()].id;
        let candidate = scene
            .edges
            .iter()
            .filter(|e| &e.source.node == last)
            .filter_map(|e| scene.index(&e.target.node))
            .find(|j| group.contains(j) && !order.contains(j));
        let Some(j) = candidate else {
            return;
        };
        order.push(j);
    }
    folded(s, &order, true);
}

fn folded(s: &mut Search, order: &[usize], cycle: bool) {
    let (scene, o) = (s.scene, s.o);
    let n = order.len();
    let style = Typography {
        wrap: CaptionWrap::Compact,
        ..Default::default()
    };
    let mut boxes: Vec<_> = scene
        .nodes
        .iter()
        .map(|n| s.base.layout.nodes[&n.id])
        .collect();
    let center = order.iter().map(|&j| boxes[j]).reduce(Rect::union).unwrap();
    let split = n.div_ceil(2);
    for rotate in [0, 1, n / 2] {
        if !cycle && rotate != 0 {
            break;
        }
        let mut gx = [0_f64; 2];
        let mut gy = vec![0_f64; split];
        let at = |i: usize| order[(i + rotate) % n];
        let row = |i: usize| i.min(n - 1 - i);
        let col = |i: usize| usize::from(i >= split);
        for i in 0..n {
            let j = at(i);
            let r = &mut boxes[j];
            r.w = spacing::fitted(&scene.nodes[j], *r);
            gx[col(i)] = gx[col(i)].max(r.w);
            gy[row(i)] = gy[row(i)].max(r.h);
        }
        let mut turns = vec![None; scene.edges.len()];
        for (k, e) in scene.edges.iter().enumerate() {
            let position = |id: &str| (0..n).find(|&i| scene.nodes[at(i)].id == id);
            if let (Some(a), Some(b)) = (position(&e.source.node), position(&e.target.node)) {
                turns[k] = if a == b {
                    None
                } else if !cycle && col(a) != col(b) && row(a) > row(b) && b == a + 1 {
                    Some((E, S))
                } else if col(a) != col(b) {
                    Some(if a < b { (E, W) } else { (W, E) })
                } else if row(a).abs_diff(row(b)) == 1 {
                    Some(if row(a) < row(b) { (S, N) } else { (N, S) })
                } else if col(a) == 0 {
                    Some((W, W))
                } else {
                    Some((E, E))
                };
            }
        }
        for gutter in [
            if cycle { 88. } else { 132. },
            if cycle { 144. } else { 88. },
        ] {
            if s.left == 0 {
                return;
            }
            let pitch = 2. * o.stub + 32.;
            let mut y = center.y - 0.5 * (gy.iter().sum::<f64>() + pitch * (split - 1) as f64);
            let mut ys = Vec::new();
            for &h in &gy {
                ys.push(y + h * 0.5);
                y += h + pitch;
            }
            for i in 0..n {
                let r = &mut boxes[at(i)];
                r.y = ys[row(i)];
                r.x = center.x
                    + 0.5
                        * if col(i) == 0 {
                            -gutter - gx[1]
                        } else {
                            gutter + gx[0]
                        };
            }
            s.route(boxes.clone(), &turns, &style);
        }
    }
}
