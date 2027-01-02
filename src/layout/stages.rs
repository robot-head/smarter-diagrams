//! Dynamic programming over single-entry, single-exit workflow stages.
//! A stage owns its arms and exit. The next stage reuses that exit as
//! its entry, so every partial layout contains exactly one copy of a join.
use super::*;
use crate::labels::{self, text_height, text_width};

pub(super) fn eligible(scene: &SceneGraph) -> bool {
    scene.nodes.len() <= 32
        && typography::plain(scene)
        && scene.edges.iter().all(|e| {
            !e.kind.reversible()
                && e.source.constraint == PortConstraint::Free
                && e.target.constraint == PortConstraint::Free
        })
}

pub(super) struct Stage {
    pub(super) start: usize,
    pub(super) end: usize,
    // Scene edge indices. A single edge is one straight transfer.
    pub(super) arms: Vec<(usize, usize)>,
}

pub(super) fn decompose(scene: &SceneGraph) -> Option<Vec<Stage>> {
    let n = scene.nodes.len();
    let mut outgoing = vec![Vec::new(); n];
    let mut incoming = vec![0; n];
    let mut dest = Vec::new();
    for (i, e) in scene.edges.iter().enumerate() {
        let to = scene.index(&e.target.node)?;
        outgoing[scene.index(&e.source.node)?].push(i);
        incoming[to] += 1;
        dest.push(to);
    }
    let mut start = incoming.iter().position(|&d| d == 0)?;
    let mut visited = 1;
    let mut stages = Vec::new();
    while !outgoing[start].is_empty() {
        let edges = &outgoing[start];
        let mut arms = Vec::new();
        let mut end = None;
        for &edge in edges {
            let node = dest[edge];
            if incoming[node] != 1 {
                return None;
            }
            let last = if edges.len() == 1 {
                edge
            } else {
                let &[last] = outgoing[node].as_slice() else {
                    return None;
                };
                visited += 1;
                last
            };
            if end.replace(dest[last]).is_some_and(|id| id != dest[last]) {
                return None;
            }
            arms.push((edge, last));
        }
        let target = end?;
        visited += 1;
        if visited > n || incoming[target] != arms.len() {
            return None;
        }
        stages.push(Stage {
            start,
            end: target,
            arms,
        });
        start = target;
    }
    // A single split already has the dedicated fan solver. Composition
    // is useful when a choice has to fit its neighboring stages too.
    (visited == n && stages.len() > 1).then_some(stages)
}

#[derive(Clone)]
struct Plan {
    boxes: Vec<Rect>,
    sides: crate::topology::SideHints,
    bounds: Rect,
    down: bool,
    cost: f64,
}

impl Plan {
    fn put(&mut self, i: usize, pt: Point) {
        let r = &mut self.boxes[i];
        r.x = pt.x;
        r.y = pt.y;
        self.bounds = self.bounds.union(*r);
    }

    fn extend(
        &self,
        scene: &SceneGraph,
        o: &LayoutOptions,
        stage: &Stage,
        down: bool,
        compact: bool,
    ) -> Self {
        // Work in along-flow and across-flow coordinates. Letters and
        // silhouettes stay upright when the *flow* turns at a junction.
        let along = |r: Rect| if down { r.h } else { r.w };
        let across = |r: Rect| if down { r.w } else { r.h };
        let round = |d: f64| (d / o.grid).ceil() * o.grid;
        let (exit, entry) = if down {
            (Side::S, Side::N)
        } else {
            (Side::E, Side::W)
        };
        let start = self.boxes[stage.start];
        let end = self.boxes[stage.end];
        let move_to = |x, y| {
            if down {
                start.center().offset(y, x)
            } else {
                start.center().offset(x, y)
            }
        };
        let mut next = self.clone();
        next.down = down;
        let count = stage.arms.len();
        let mut label = [0_f64; 2];
        let mut pitch = 0_f64;
        let mut depth = 0_f64;
        for &(first, last) in &stage.arms {
            for (j, id) in [first, last].into_iter().enumerate() {
                let text = &scene.edges[id].label;
                if !text.is_empty() {
                    label[j] = label[j].max(if down {
                        text_height(text)
                    } else {
                        text_width(text)
                    });
                }
            }
            let i = scene.index(&scene.edges[first].target.node).unwrap();
            pitch = pitch.max(across(self.boxes[i]));
            depth = depth.max(along(self.boxes[i]));
        }
        let stubs = 2. * o.stub;
        let gap = |i: usize| {
            let extra = if !down {
                label[i] + 4. * o.margin
            } else if count <= 2 {
                label[i] + 2. * o.margin
            } else if label[i] > 0. {
                // A middle arm shares the space beside its shaft with
                // the elbows of both neighbors. Leave a second option
                // with room to move its dot past the adjacent captions.
                2. * label[i] + stubs + 3. * o.margin + if compact { 0. } else { o.grid }
            } else {
                2. * stubs
            };
            extra.max(
                stubs
                    + if compact && count == 1 {
                        o.grid
                    } else {
                        2. * o.grid
                    },
            )
        };
        // Clear everything placed on the previous axis before entering
        // the next row, including a wide sibling upstream of the turn.
        let reach = if down {
            self.bounds.bottom() - start.y
        } else {
            self.bounds.right() - start.x
        };
        let x = round((along(start) / 2. + gap(0)).max(reach + stubs) + depth / 2.);
        let travel = if count == 1 {
            x
        } else {
            x + round((depth + along(end)) / 2. + gap(1))
        };
        let spacing = if down && count == 2 {
            2. * round(pitch.max(start.w) * 0.8 + o.margin)
        } else {
            round(pitch + stubs)
        };
        for (j, &(first, last)) in stage.arms.iter().enumerate() {
            let offset = (j as f64 - 0.5 * (count - 1) as f64) * spacing;
            next.sides[first] = Some((exit, entry));
            if first != last {
                let peer = scene.index(&scene.edges[first].target.node).unwrap();
                next.put(peer, move_to(x, offset));
                next.sides[last] = Some((exit, entry));
                // For a two-way fork use the open lateral faces. Each
                // branch can reach the next row with a single elbow.
                if count == 2 && (self.down == down || self.cost == 0.) {
                    let (a, b) = match (down, j == 0) {
                        (true, true) => (Side::W, Side::E),
                        (true, false) => (Side::E, Side::W),
                        (false, true) => (Side::N, Side::S),
                        (false, false) => (Side::S, Side::N),
                    };
                    next.sides[first] = Some((a, entry));
                    next.sides[last] = Some((b, entry));
                }
                if offset.abs() > 1e-6 {
                    next.cost += o.weights.bend * if count == 2 { 2. } else { 4. };
                }
            }
            next.cost += o.weights.length * (travel + 2. * offset.abs()) / o.grid;
        }
        next.put(stage.end, move_to(travel, 0.));
        next
    }

    // Two profiles are interchangeable only at the same exit face.
    // Compare their four reaches relative to the shared junction.
    fn dominates(&self, other: &Self, tip: usize) -> bool {
        if self.down != other.down || self.cost > other.cost {
            return false;
        }
        let a = self.boxes[tip];
        let b = other.boxes[tip];
        self.bounds.left() - a.x >= other.bounds.left() - b.x
            && self.bounds.top() - a.y >= other.bounds.top() - b.y
            && self.bounds.right() - a.x <= other.bounds.right() - b.x
            && self.bounds.bottom() - a.y <= other.bounds.bottom() - b.y
    }
}

pub(super) fn route(
    scene: &SceneGraph,
    o: &LayoutOptions,
    mut boxes: Vec<Rect>,
    sides: &crate::topology::SideHints,
) -> Option<Layout> {
    let req = choose_port_sides(scene, &boxes, &[], o, None, Some((sides, false)));
    let open = vec![false; boxes.len()];
    grow_port_perimeters(scene, &req, &mut boxes, &open, &open, o).ok()?;
    for (i, r) in boxes.iter().enumerate() {
        if boxes[..i].iter().enumerate().any(|(j, b)| {
            scene.nodes[i].parent == scene.nodes[j].parent
                && r.inflate(2. * o.margin).intersects(*b)
        }) {
            return None;
        }
    }
    let mut l = Layout {
        solved_nodes: boxes.len(),
        ..Layout::default()
    };
    let mut fixed = Vec::new();
    for (n, &r) in scene.nodes.iter().zip(&boxes) {
        l.nodes.insert(n.id.clone(), r);
        fixed.push((Some(r.x), Some(r.y)));
    }
    assign_ports(
        scene,
        o,
        &req,
        &boxes,
        &fixed,
        PortAlignment::Facing,
        &mut l,
    )
    .ok()?;
    crate::routing::route_all(scene, o, None, &mut l).ok()?;
    crate::routing::nudge_channels(scene, o, &mut l);
    l.cache_key = "entity-geometry-v1".into();
    Some(l)
}

/// A good wide routing can be a useful portrait seed even for a graph
/// without a clean decomposition. Exchange the ranks and the port faces.
/// Only centers move. Rebuild the ports and routes on upright shapes.
pub(super) fn transpose(
    scene: &SceneGraph,
    o: &LayoutOptions,
    l: &Layout,
    (across, along): (f64, f64),
) -> Option<Layout> {
    let mut boxes = Vec::new();
    for n in &scene.nodes {
        let r = l.nodes[&n.id];
        boxes.push(Rect::new(r.y * across, r.x * along, r.w, r.h));
    }
    let mut sides = Vec::new();
    for edge in &scene.edges {
        let flip = |source| match l.ports[&port_key(edge, source)].side {
            Side::N => Side::W,
            Side::E => Side::S,
            Side::S => Side::E,
            Side::W => Side::N,
        };
        sides.push(Some((flip(true), flip(false))));
    }
    let mut trial = route(scene, o, boxes, &sides)?;
    let style = Typography {
        wrap: CaptionWrap::Compact,
        ..Default::default()
    };
    if let Some(copy) = style.reflow(scene) {
        trial.entity_keys = query_keys(&copy, o).0;
        trial.typography = style;
    } else {
        trial.entity_keys = query_keys(scene, o).0;
    }
    trial.labels = labels::place(scene, o, &trial).ok()?;
    Some(trial)
}

/// Retain a bounded frontier at every junction, then send the most
/// promising profiles through the actual port, route and caption solvers.
pub(super) fn compose(
    scene: &SceneGraph,
    o: &LayoutOptions,
    used: &mut usize,
    mut emit: impl FnMut(Layout),
) {
    let Some(stages) = decompose(scene) else {
        return;
    };
    let Ok(sizes) = intrinsic_sizes(scene, o) else {
        return;
    };
    let boxes: Vec<_> = sizes.iter().map(|p| Rect::new(0., 0., p.x, p.y)).collect();
    let Some(start) = stages.first() else { return };
    let seed = Plan {
        bounds: boxes[start.start],
        boxes,
        sides: vec![None; scene.edges.len()],
        down: false,
        cost: 0.,
    };
    let style = Typography {
        wrap: CaptionWrap::Compact,
        ..Typography::default()
    };
    let wrapped = style.reflow(scene);
    let measured = wrapped.as_ref().unwrap_or(scene);
    for compact in [true, false] {
        let mut plans = vec![seed.clone()];
        for stage in &stages {
            let mut next: Vec<Plan> = Vec::new();
            for current in &plans {
                for down in [true, false] {
                    if *used >= o.shape_budget {
                        return;
                    }
                    *used += 1;
                    let p = current.extend(measured, o, stage, down, compact);
                    if next.iter().any(|q| q.dominates(&p, stage.end)) {
                        continue;
                    }
                    next.retain(|q| !p.dominates(q, stage.end));
                    next.push(p);
                }
            }
            let rank = |p: &Plan| {
                p.cost + energy::frame_cost(o, 16., crate::render::export_frame(p.bounds))
            };
            next.stable_sort_by(|a, b| rank(a).total_cmp(&rank(b)));
            next.truncate(8);
            plans = next;
        }
        for p in plans.into_iter().take(3) {
            if *used >= o.shape_budget {
                return;
            }
            *used += 1;
            let Some(mut l) = route(scene, o, p.boxes, &p.sides) else {
                continue;
            };
            for small in [false, true] {
                if small && wrapped.is_none() {
                    continue;
                }
                if *used >= o.shape_budget {
                    return;
                }
                *used += 1;
                l.typography = if small {
                    style.clone()
                } else {
                    Typography::default()
                };
                l.labels.clear();
                let Ok(placed) = labels::place(scene, o, &l) else {
                    continue;
                };
                l.labels = placed;
                l.typography.enlarged = typography::room_for_type(scene, &l);
                viewport::repair_captions(scene, o, &mut l);
                if labels::caption_defects(&l) != [0, 0, 0] {
                    continue;
                }
                l.entity_keys = query_keys(if small { measured } else { scene }, o).0;
                emit(l.clone());
            }
        }
    }
}
