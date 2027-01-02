//! Exchange the axes of an existing orthogonal drawing, preserving the
//! paths, port order and crossings. The words remain horizontal, so resize
//! the boxes around the actual text and the new projection of each port.
use super::*;
use Side::{E, N, S, W};

fn transpose(
    scene: &SceneGraph,
    o: &LayoutOptions,
    old: &Layout,
    x: f64,
    y: f64,
    diagonal: bool,
) -> Option<Layout> {
    let map = |p: Point| Point::new(p.y * x, p.x * y);
    let mut l = old.clone();
    l.labels.clear();
    let sizes = intrinsic_sizes(scene, o).ok()?;
    for (n, size) in scene.nodes.iter().zip(sizes) {
        let r = l.nodes.get_mut(&n.id)?;
        let center = map(r.center());
        r.x = center.x;
        r.y = center.y;
        r.h = if diagonal {
            size.y.max(2. * (o.corner + o.port_spacing))
        } else {
            size.y
        };
        r.w = spacing::fitted(n, Rect::new(0., 0., size.x, size.y));
    }
    for e in &scene.edges {
        for (source, ep) in [(true, &e.source), (false, &e.target)] {
            let r = l.nodes.get_mut(&ep.node)?;
            let p = l.ports.get_mut(&port_key(e, source))?;
            p.point = map(p.point);
            p.side = match p.side {
                N => W,
                S => E,
                E => S,
                W => N,
            };
            if matches!(p.side, N | S) {
                r.w = r.w.max(2. * ((p.point.x - r.x).abs() + o.corner));
            } else {
                r.h = r.h.max(2. * ((p.point.y - r.y).abs() + o.corner));
            }
        }
    }
    for e in &scene.edges {
        let run = crate::routing::coalesced(&old.routes[&e.id].points);
        if run.len() < 2 {
            return None;
        }
        let mut points: Vec<_> = run.iter().copied().map(map).collect();
        for (source, ep) in [(true, &e.source), (false, &e.target)] {
            let key = port_key(e, source);
            let p = l.ports.get_mut(&key)?;
            let r = l.nodes[&ep.node];
            let t = if matches!(p.side, N | S) {
                p.point.x - r.left()
            } else {
                p.point.y - r.top()
            };
            *p = PortPlacement::at(scene.node(&ep.node)?, r, p.side, t, &key, o);
        }
        let a = &l.ports[&port_key(e, true)];
        let b = &l.ports[&port_key(e, false)];
        crate::routing::extend_terminals(&mut points, a, b);
        points[0] = a.point;
        *points.last_mut()? = b.point;
        points.insert(1, a.stub);
        points.insert(points.len() - 1, b.stub);
        l.routes.get_mut(&e.id)?.points = points;
    }
    if validate_geometry(scene, &l, o).is_err() {
        // A lane between two bends can meet its old row but intersect a
        // new, wider title. Project it onto the free interval between
        // all silhouettes it passes, retaining both terminal directions.
        for r in l.routes.values_mut() {
            let p = &mut r.points;
            for i in 2..p.len().saturating_sub(3) {
                let a = p[i];
                let b = p[i + 1];
                if (a.x - b.x).abs() > 1e-6 {
                    continue;
                }
                let mut lo = f64::NEG_INFINITY;
                let mut hi = f64::INFINITY;
                for t in l.nodes.values() {
                    if t.top() - 8. > a.y.max(b.y) || t.bottom() + 8. < a.y.min(b.y) {
                        continue;
                    }
                    if t.x < a.x {
                        lo = lo.max(t.right() + o.stub);
                    } else {
                        hi = hi.min(t.left() - o.stub);
                    }
                }
                if lo > hi {
                    return None;
                }
                let adjust = a.x.clamp(lo, hi);
                p[i].x = adjust;
                p[i + 1].x = adjust;
            }
            p.dedup_by(|p, q| p.distance(*q) < 1e-7);
        }
        validate_geometry(scene, &l, o).ok()?;
    }
    if diagonal && !shorten(scene, o, &mut l) {
        return None;
    }
    Some(l)
}

// With room between both rows and columns, one elbow can replace a
// staircase. Leave by the nearer corner, then enter the facing wall
// one port pitch off center. Keep the middle slot for a straight line.
// Each substitution must leave the next free to keep its original path.
fn shorten(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) -> bool {
    let mut changed = false;
    for e in &scene.edges {
        if crate::routing::coalesced(&l.routes[&e.id].points).len() < 4 {
            continue;
        }
        let (a, b) = (l.nodes[&e.source.node], l.nodes[&e.target.node]);
        if (a.x - b.x).abs() <= 0.5 * (a.w + b.w) + o.stub
            || (a.y - b.y).abs() <= 0.5 * (a.h + b.h) + o.stub
        {
            continue;
        }
        let (u, v) = (port_key(e, true), port_key(e, false));
        let (out, enter) = if a.y < b.y {
            (S, -o.port_spacing)
        } else {
            (N, o.port_spacing)
        };
        let (side, offset) = if a.x < b.x {
            (W, a.w - o.corner)
        } else {
            (E, o.corner)
        };
        let p = PortPlacement::at(scene.node(&e.source.node).unwrap(), a, out, offset, &u, o);
        let q = PortPlacement::at(
            scene.node(&e.target.node).unwrap(),
            b,
            side,
            b.h * 0.5 + enter,
            &v,
            o,
        );
        let path = vec![
            p.point,
            p.stub,
            Point::new(p.stub.x, q.stub.y),
            q.stub,
            q.point,
        ];
        let (cross, overlap) = crate::routing::route_conflict_counts(scene, l, &e.id, &path);
        if cross > 0 || overlap > 0 {
            continue;
        }
        let mut trial = l.clone();
        trial.ports.insert(u, p);
        trial.ports.insert(v, q);
        trial.routes.get_mut(&e.id).unwrap().points = path;
        if validate_geometry(scene, &trial, o).is_ok() {
            *l = trial;
            changed = true;
        }
    }
    changed
}

/// Return the previous orientation when a turn beats it, so it can
/// still compete after trying larger text on the new geometry.
pub(super) fn try_turn(s: &mut Search) -> Option<Choice> {
    let base = s.base;
    if base.frame.w <= 1.25 * base.frame.h
        || s.o.aspect() > 1.
        || s.best.as_ref().is_some_and(|b| b.text(s.o) >= 9.)
    {
        return None;
    }
    // Keep the incumbent score as the cutoff while comparing turns.
    let original = s.best.take();
    let style = Typography {
        wrap: CaptionWrap::Compact,
        ..Default::default()
    };
    // Face widths, lane clearance and port spacing respond differently
    // to a turn. Start at the usual ratio of title width to line height,
    // then try wider ranks, shorter columns and a more open spine.
    for (across, down, diagonal) in [
        (1.6, 0.9, false),
        (1.65, 0.72, false),
        (1.8, 0.85, false),
        (2., 1., false),
        (2.2, 0.83, false),
        (1.8, 0.55, false),
        (1.6, 1.38, false),
        (1.85, 1.21, false),
        (1.45, 1.05, false),
        (1.32, 1.26, false),
        (1.1, 1.3, false),
        // Try freeing the vertical tracks between diagonally
        // separated boxes before spending the last states on pitch.
        (3., 0.65, true),
        (1.95, 1.05, false),
        (2.05, 1.32, false),
        (2.45, 0.7, false),
        // Extra space across the columns can let an outside lane pass
        // several long titles. Compact again once the words have sides.
        (3., 0.65, false),
    ] {
        if diagonal && s.best.as_ref().is_some_and(|c| c.text(s.o) >= 9.) {
            continue;
        }
        if s.left == 0 {
            break;
        }
        s.left -= 1;
        if let Some(mut l) = transpose(s.scene, s.o, &base.layout, across, down, diagonal) {
            l.typography = style.clone();
            if let Ok(placed) = labels::place(s.scene, s.o, &l) {
                l.labels = placed;
                repair_captions(s.scene, s.o, &mut l);
                s.offer(l.clone());
                s.respace(&l, (true, true), Clearance::Free);
                s.respace(&l, (false, false), Clearance::Free);
                s.respace(&l, (false, true), Clearance::OpenCaptions);
                s.respace(&l, (false, false), Clearance::GuardFarSide);
                if diagonal {
                    for (a, b) in [(true, false), (false, true), (false, false), (true, true)] {
                        s.respace(&l, (a, b), Clearance::OpenReturns);
                    }
                }
            }
        }
    }
    if s.best.is_some() {
        original
    } else {
        s.best = original;
        None
    }
}
