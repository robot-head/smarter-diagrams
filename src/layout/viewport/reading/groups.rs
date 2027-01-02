//! Try folding a row of containers onto two or more lines. Keep the
//! children in each group, and preserve the external leaf's attachment.
use super::*;
use Side::{N, S};

/// Avoid tracing a border as part of a return path. Perpendicular
/// crossings of a group boundary are both natural and necessary.
pub(super) fn follows_border(scene: &SceneGraph, l: &Layout) -> bool {
    scene
        .nodes
        .iter()
        .any(|node| node.container && follows(l, l.nodes[&node.id]))
}

fn follows(l: &Layout, r: Rect) -> bool {
    l.routes.values().any(|e| {
        e.points.windows(2).any(|p| {
            let b = crate::spatial::span(p[0], p[1]);
            if b.w > b.h {
                r.right().min(b.right()) - r.left().max(b.left()) > 8.
                    && (r.top() - b.y).abs().min((r.bottom() - b.y).abs()) < 5.
            } else {
                r.bottom().min(b.bottom()) - r.top().max(b.top()) > 8.
                    && (r.left() - b.x).abs().min((r.right() - b.x).abs()) < 5.
            }
        })
    })
}

// A boundary has no attached port unless the group itself is an
// endpoint. Clear a parallel run by moving only that boundary.
pub(super) fn clear_borders(scene: &SceneGraph, l: &mut Layout) {
    for n in &scene.nodes {
        if !n.container
            || scene
                .edges
                .iter()
                .any(|e| e.source.node == n.id || e.target.node == n.id)
        {
            continue;
        }
        let r = l.nodes[&n.id];
        if !follows(l, r) {
            continue;
        }
        for d in [8., -8., 12., -12.] {
            let b = r.inflate(d);
            if !follows(l, b) {
                l.nodes.insert(n.id.clone(), b);
                break;
            }
        }
    }
}

/// The editor pins every group wall on a drag. A folded group must
/// still satisfy the solver's padding inequalities after it is saved.
pub(super) fn contained(scene: &SceneGraph, l: &Layout, pad: f64) -> bool {
    scene.nodes.iter().all(|n| {
        let Some(p) = &n.parent else {
            return true;
        };
        let child = l.nodes[&n.id].inflate(pad);
        let outer = l.nodes[p].inflate(1e-6);
        outer.encloses(child) && child.top() >= outer.top() + header_height(scene.node(p).unwrap())
    })
}

/// Grow only the facing walls needed by children after routing.
pub(super) fn pad(scene: &SceneGraph, l: &mut Layout, o: &LayoutOptions) {
    for n in &scene.nodes {
        let Some(p) = &n.parent else {
            continue;
        };
        let mut child = l.nodes[&n.id].inflate(o.container_padding);
        let h = header_height(scene.node(p).unwrap());
        child.h += h;
        child.y -= h * 0.5;
        let old = l.nodes[p];
        if !old.encloses(child) {
            l.nodes.insert(p.clone(), old.union(child));
        }
    }
    for n in &scene.nodes {
        if !n.container {
            continue;
        }
        let b = l.nodes[&n.id];
        if let Some(head) = container_header_rect(n, b) {
            let mut dx = 0_f64;
            for e in l.routes.values() {
                for p in e.points.windows(2) {
                    if (p[0].x - p[1].x).abs() < 1e-5
                        && p[0].x > head.x
                        && p[0].y.min(p[1].y) < b.top()
                        && p[0].y.max(p[1].y) >= b.top()
                    {
                        dx = dx.max(head.right() + o.margin - p[0].x);
                    }
                }
            }
            if dx > 0. {
                l.nodes
                    .insert(n.id.clone(), Rect::new(b.x - dx * 0.5, b.y, b.w + dx, b.h));
            }
        }
    }
}

pub(super) fn fold(s: &mut Search) {
    let scene = s.scene;
    if scene.nodes.len() > 32
        || scene
            .nodes
            .iter()
            .any(|n| n.container && n.parent.is_some())
        || scene.edges.iter().any(|e| {
            e.source.constraint != PortConstraint::Free
                || e.target.constraint != PortConstraint::Free
        })
    {
        return;
    }
    let old = &s.base.layout;
    let mut groups = Vec::new();
    let mut leaves = Vec::new();
    let mut hints = vec![None; scene.edges.len()];
    // An edge that used to enter from the side may now arrive from
    // above. Grow the ports for this arrangement from intrinsic sizes.
    let Ok(sizes) = intrinsic_sizes(scene, s.o) else {
        return;
    };
    let initial: Vec<_> = scene
        .nodes
        .iter()
        .zip(sizes)
        .map(|(n, p)| {
            let mut r = old.nodes[&n.id];
            if !n.container {
                r.h = p.y;
            }
            r
        })
        .collect();
    let mut members = vec![Vec::new(); scene.nodes.len()];
    for (j, n) in scene.nodes.iter().enumerate() {
        if n.container {
            groups.push(j);
        } else if let Some(p) = &n.parent {
            members[scene.index(p).unwrap()].push(j);
        } else {
            let mut edges = scene
                .edges
                .iter()
                .enumerate()
                .filter(|(_, e)| e.source.node == n.id || e.target.node == n.id);
            let Some((k, e)) = edges.next() else {
                return;
            };
            if edges.next().is_some() {
                return;
            }
            let source = e.source.node == n.id;
            let id = if source {
                &e.target.node
            } else {
                &e.source.node
            };
            let child = scene.index(id).unwrap();
            let Some(p) = &scene.nodes[child].parent else {
                return;
            };
            leaves.push((j, child, scene.index(p).unwrap()));
            hints[k] = Some(if source { (S, N) } else { (N, S) });
        }
    }
    if groups.is_empty() {
        return;
    }
    groups.stable_sort_by(|&a, &b| initial[a].x.total_cmp(&initial[b].x));
    let mut step = 0_f64;
    let mut ends = 0_f64;
    for &j in &groups {
        let column = &mut members[j];
        column.stable_sort_by(|&a, &b| initial[a].y.total_cmp(&initial[b].y));
        if column.is_empty() {
            return;
        }
        for pair in column.windows(2) {
            let (a, b) = (initial[pair[0]], initial[pair[1]]);
            if (a.x - b.x).abs() > 1e-5 {
                return;
            }
            step = step.max(0.5 * (a.h + b.h) + 2. * s.o.stub + s.o.corner);
        }
        ends = ends.max(
            header_height(&scene.nodes[j])
                + initial[column[0]].h.max(initial[*column.last().unwrap()].h),
        );
    }
    let w = groups.iter().map(|&j| initial[j].w).fold(0., f64::max);
    let count = members.iter().map(Vec::len).max().unwrap();
    // Reserve the stubs and end caps while selecting paths. Restore
    // the full editor padding and title exclusions before placing captions.
    ends += 2. * s.o.stub + 10.;
    // Try a flush left, centered or flush right final row. The last
    // column can reverse to meet the previous stage at its lower end.

    for columns in [2, 1, 3] {
        if columns >= groups.len() && columns != 1 {
            continue;
        }
        let extra = (columns - groups.len() % columns) % columns;
        for (gap, extra_row) in [(68., 0.), (68., s.o.margin), (104., 0.), (104., s.o.margin)] {
            if columns == 1 && (gap != 68. || extra_row > 0.) {
                continue;
            }
            let pitch = step + extra_row;
            let h = ends + pitch * (count - 1) as f64;
            for end in [0.35, 0.5, 0., 1.] {
                if extra == 0 && end != 0. {
                    continue;
                }
                for flip in [false, true] {
                    if s.left == 0 {
                        return;
                    }
                    let mut boxes = initial.clone();
                    let mut hints = hints.clone();
                    for (i, &j) in groups.iter().enumerate() {
                        let col = (i % columns) as f64
                            + if i >= groups.len() - groups.len() % columns {
                                end * extra as f64
                            } else {
                                0.
                            };
                        let row = i / columns;
                        boxes[j].x = col * (w + gap);
                        boxes[j].h = h;
                        boxes[j].y = row as f64 * (h + 68.);
                        let center = header_height(&scene.nodes[j]) * 0.5;
                        for (b, &a) in members[j].iter().enumerate() {
                            let y = pitch * (b as f64 - (members[j].len() - 1) as f64 * 0.5);
                            boxes[a].x = boxes[j].x + initial[a].x - initial[j].x;
                            boxes[a].y = boxes[j].y
                                + center
                                + if flip && i + 1 == groups.len() { -y } else { y };
                        }
                    }
                    for &(j, child, p) in &leaves {
                        boxes[j].x = boxes[child].x;
                        boxes[j].y = boxes[p].top() - 60. - boxes[j].h * 0.5;
                    }
                    for (i, e) in scene.edges.iter().enumerate() {
                        let a = scene.index(&e.source.node).unwrap();
                        let b = scene.index(&e.target.node).unwrap();
                        if scene.nodes[a].parent == scene.nodes[b].parent
                            && boxes[a].x == boxes[b].x
                        {
                            hints[i] = Some(if boxes[a].y < boxes[b].y {
                                (S, N)
                            } else {
                                (N, S)
                            });
                        }
                    }
                    s.route(boxes, &hints, &old.typography);
                }
            }
        }
    }
}
