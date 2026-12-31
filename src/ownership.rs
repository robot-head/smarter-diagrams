//! Fresh placement treats ownership and independent components as whole units.
use crate::collections::{CollectTree, StableSort};
use crate::{layout::*, model::*};
use std::collections::BTreeSet;

/// Return container node indices sorted by descending ownership depth
/// (children strictly before parents regardless of declaration order),
/// breaking ties deterministically by scene index.
pub(crate) fn containers_postorder(scene: &SceneGraph) -> Vec<usize> {
    let n = scene.nodes.len();
    let mut depth = vec![0usize; n];
    for (i, d_slot) in depth.iter_mut().enumerate() {
        let mut d = 0usize;
        let mut cur = scene.nodes[i].parent.as_deref();
        let mut steps = 0usize;
        while let Some(p) = cur {
            if steps >= n {
                break;
            }
            d += 1;
            steps += 1;
            cur = scene.node(p).and_then(|node| node.parent.as_deref());
        }
        *d_slot = d;
    }
    let mut containers: Vec<usize> = (0..n).filter(|&i| scene.nodes[i].container).collect();
    containers.stable_sort_by_key(|&i| (std::cmp::Reverse(depth[i]), i));
    containers
}

/// One preorder slice per subtree. Keep links only at their two endpoints,
/// so the index stays linear even with deeply nested scopes. The extra
/// slot at scene.nodes.len() is the implicit root.
#[derive(Default, Clone)]
struct Scope {
    children: Vec<usize>,
    incident: Vec<usize>,
    span: std::ops::Range<usize>,
}

struct ScopeIndex {
    data: Vec<Scope>,
    order: Vec<usize>,
}

impl ScopeIndex {
    fn new(scene: &SceneGraph) -> Self {
        let root = scene.nodes.len();
        let mut data = vec![Scope::default(); root + 1];
        for (i, n) in scene.nodes.iter().enumerate() {
            let parent = n.parent.as_deref().and_then(|id| scene.index(id));
            data[parent.unwrap_or(root)].children.push(i);
        }
        for (i, edge) in scene.edges.iter().enumerate() {
            for name in [&edge.source.node, &edge.target.node] {
                if let Some(j) = scene.index(name) {
                    let edges = &mut data[j].incident;
                    if edges.last() != Some(&i) {
                        edges.push(i);
                    }
                }
            }
        }
        let mut order = Vec::with_capacity(root);
        let mut stack = vec![(root, false)];
        while let Some((i, leaving)) = stack.pop() {
            if leaving {
                data[i].span.end = order.len();
            } else {
                data[i].span.start = order.len();
                if i != root {
                    order.push(i);
                }
                stack.push((i, true));
                stack.extend(data[i].children.iter().rev().map(|&j| (j, false)));
            }
        }
        Self { data, order }
    }

    fn subtree(&self, i: usize) -> &[usize] {
        &self.order[self.data[i].span.clone()]
    }

    fn edges(&self, scene: &SceneGraph, owner: Option<usize>) -> Vec<usize> {
        let Some(i) = owner else {
            return (0..scene.edges.len()).collect();
        };
        self.incident(&[i])
    }

    fn incident(&self, roots: &[usize]) -> Vec<usize> {
        let mut edges = Vec::new();
        for &root in roots {
            for &j in self.subtree(root) {
                edges.extend_from_slice(&self.data[j].incident);
            }
        }
        // Preserve scene order and parallel links. Only a repeated index
        // (both endpoints in this subtree) is a duplicate.
        edges.stable_sort_by(Ord::cmp);
        edges.dedup();
        edges
    }
}

fn has_node_annotation(scene: &SceneGraph, idx: usize, o: &LayoutOptions, names: &[&str]) -> bool {
    let n = &scene.nodes[idx];
    effective_annotations(scene, &n.id, &n.annotations, o.variant.as_deref())
        .iter()
        .any(|a| names.iter().any(|k| a.name == *k))
}

fn should_skip_owner_pack(
    scene: &SceneGraph,
    index: &ScopeIndex,
    owner_idx: Option<usize>,
    o: &LayoutOptions,
) -> bool {
    let owner = &index.data[owner_idx.unwrap_or(scene.nodes.len())];
    if let Some(oi) = owner_idx
        && has_node_annotation(scene, oi, o, &["lock"])
    {
        return true;
    }
    let direct_children = &owner.children;
    if direct_children.is_empty() {
        return true;
    }
    let mut pinned_direct = 0usize;
    let mut has_relative_pin = false;
    for &ci in direct_children {
        let cn = &scene.nodes[ci];
        let anns = effective_annotations(scene, &cn.id, &cn.annotations, o.variant.as_deref());
        for a in anns {
            if a.name == "lock" {
                return true;
            }
            if a.name == "pin" {
                pinned_direct += 1;
                if a.attrs.contains_key("from")
                    || a.attrs
                        .get("x")
                        .or_else(|| a.attrs.get("y"))
                        .is_some_and(|v| v.text.contains('.'))
                {
                    has_relative_pin = true;
                }
            }
        }
    }
    if owner_idx.is_some() && (pinned_direct >= 2 || has_relative_pin) {
        return true;
    }
    if owner_idx.is_none() {
        let root_of_idx = |mut idx: usize| -> usize {
            while let Some(p) = scene.nodes[idx]
                .parent
                .as_deref()
                .and_then(|id| scene.index(id))
            {
                idx = p;
            }
            idx
        };
        for (ni, n) in scene.nodes.iter().enumerate() {
            if n.parent.is_none() {
                continue;
            }
            let my_root = root_of_idx(ni);
            for a in effective_annotations(scene, &n.id, &n.annotations, o.variant.as_deref()) {
                if a.name != "pin" {
                    continue;
                }
                for key in ["x", "y", "from"] {
                    if let Some(val) = a.attrs.get(key) {
                        for tok in val.text.split(|c: char| {
                            !c.is_alphanumeric() && c != '_' && c != '-' && c != '.'
                        }) {
                            let cand = tok.trim_end_matches('.');
                            if cand.is_empty() {
                                continue;
                            }
                            let mut probe = cand;
                            loop {
                                if let Some(ti) = scene.index(probe) {
                                    if root_of_idx(ti) != my_root {
                                        return true;
                                    }
                                    break;
                                }
                                let Some((prefix, _)) = probe.rsplit_once('.') else {
                                    break;
                                };
                                probe = prefix;
                            }
                        }
                    }
                }
            }
        }
    }
    for rel in &scene.relations {
        let mut in_sub = 0usize;
        let mut out_sub = 0usize;
        let mut in_direct = 0usize;
        for mid in &rel.members {
            if let Some(mi) = scene.index(mid) {
                if Some(mi) != owner_idx && owner.span.contains(&index.data[mi].span.start) {
                    in_sub += 1;
                } else {
                    out_sub += 1;
                }
                if direct_children.binary_search(&mi).is_ok() {
                    in_direct += 1;
                }
            }
        }
        if owner_idx.is_some() && in_sub >= 2 && out_sub >= 1 {
            return true;
        }
        if in_direct >= 2 && rel.distribute {
            return true;
        }
    }
    false
}

/// Each node is a unit in exactly one parent scope and one connected
/// component of that scope. Reciprocal pairs are disjoint by construction.
#[derive(Clone, Default)]
struct UnitFlow {
    rank: Option<usize>,
    /// Sibling in a vertical feedback pair and the face toward that sibling.
    feedback: Option<(usize, Side)>,
    /// Position and length of a sequence of connected sibling containers.
    column: Option<(usize, usize)>,
    /// Sibling sharing a zone and whether this pipeline runs upwards.
    zone_reverse: Option<(usize, bool)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Packing {
    Normal,
    /// Honor the initial sibling order and allow a second caption row.
    Open,
    /// Try the other direction for disconnected, unconstrained pipelines.
    Reverse,
}

struct MacroFlow {
    packing: Packing,
    units: Vec<UnitFlow>,
    /// Overhead leaf bridge node index in 3-root (Container <-> Leaf <-> Container) arch.
    bridge_leaf: Option<usize>,
}

fn compute_macro_flow(scene: &SceneGraph, index: &ScopeIndex, owners: &[usize]) -> MacroFlow {
    let mut flow = MacroFlow {
        packing: Packing::Normal,
        units: vec![UnitFlow::default(); scene.nodes.len()],
        bridge_leaf: None,
    };
    for scope_owner in std::iter::once(None).chain(owners.iter().copied().map(Some)) {
        let units = &index.data[scope_owner.unwrap_or(scene.nodes.len())].children;
        if units.len() < 2 {
            continue;
        }
        let g = project(scene, units, &index.edges(scene, scope_owner));
        for (part, local) in split_projection(g) {
            let dag = ranking_graph(&local, &[], false);
            let ranks = crate::topology::coffman_graham(&dag, part.len().max(2));
            for (li, &ui) in part.iter().enumerate() {
                flow.units[units[ui]].rank = Some(ranks[li]);
            }
            let part_owners: Vec<usize> = part
                .iter()
                .enumerate()
                .filter(|(_, u)| scene.nodes[units[**u]].container)
                .map(|(at, _)| at)
                .collect();
            if part_owners.len() >= 3 {
                let mut columns = part_owners.clone();
                columns.stable_sort_by_key(|&i| ranks[i]);
                if columns.windows(2).all(|pair| {
                    ranks[pair[0]] < ranks[pair[1]]
                        && local.edges.iter().any(|e| {
                            e.source.node == local.nodes[pair[0]].id
                                && e.target.node == local.nodes[pair[1]].id
                        })
                }) {
                    for (col, &i) in columns.iter().enumerate() {
                        flow.units[units[part[i]]].column = Some((col, columns.len()));
                    }
                }
            }
            if part_owners.len() == 2 {
                let (a, b) = (part_owners[0], part_owners[1]);
                let fwd = local.edges.iter().any(|e| {
                    e.source.node == local.nodes[a].id && e.target.node == local.nodes[b].id
                });
                let rev = local.edges.iter().any(|e| {
                    e.source.node == local.nodes[b].id && e.target.node == local.nodes[a].id
                });
                let prefixes_clean =
                    (0..part.len())
                        .filter(|i| !part_owners.contains(i))
                        .all(|i| {
                            local
                                .edges
                                .iter()
                                .all(|e| e.target.node != local.nodes[i].id)
                        });
                if fwd && rev && prefixes_clean {
                    let (top, bottom) = (units[part[a]], units[part[b]]);
                    flow.units[top].feedback = Some((bottom, Side::S));
                    flow.units[bottom].feedback = Some((top, Side::N));
                }
            }
        }
        if scope_owner.is_none() && units.len() == 3 {
            let root_c = units.iter().filter(|&&i| scene.nodes[i].container).count();
            let root_l: Vec<usize> = units
                .iter()
                .copied()
                .filter(|&i| !scene.nodes[i].container)
                .collect();
            if root_c == 2 && root_l.len() == 1 {
                let lid = &scene.nodes[root_l[0]].id;
                if scene.edges.iter().any(|e| &e.target.node == lid)
                    && scene.edges.iter().any(|e| &e.source.node == lid)
                {
                    flow.bridge_leaf = Some(root_l[0]);
                }
            }
        }
    }
    flow
}

// Parallel pipelines sometimes reach a shared resource through endpoints
// outside its zone. In a pair of horizontal rows those endpoints end up
// between zone members, so no convex contour can exclude them. Face the
// member ends toward each other and keep the shared resource to one side.
fn face_zone_members(
    scene: &SceneGraph,
    index: &ScopeIndex,
    flow: &mut MacroFlow,
    o: &LayoutOptions,
) {
    if !o.explore_candidates || !scene.relations.is_empty() {
        return;
    }
    for zone in &scene.zones {
        let members: BTreeSet<_> = zone
            .members
            .iter()
            .filter_map(|id| scene.index(id))
            .collect_tree();
        for &hub in &members {
            let incident = &index.data[hub].incident;
            if incident.len() < 2 {
                continue;
            }
            for incoming in [true, false] {
                let mut peers = BTreeSet::new();
                for &ei in incident {
                    let e = &scene.edges[ei];
                    let (external, end) = if incoming {
                        (&e.target, &e.source)
                    } else {
                        (&e.source, &e.target)
                    };
                    if external.node != scene.nodes[hub].id
                        || end.constraint != PortConstraint::Free
                    {
                        continue;
                    }
                    let Some(peer) = scene.index(&end.node) else {
                        continue;
                    };
                    let Some(parent) = scene.nodes[peer]
                        .parent
                        .as_deref()
                        .and_then(|id| scene.index(id))
                    else {
                        continue;
                    };
                    let children = &index.data[parent].children;
                    if children.len() > 1
                        && !members.contains(&peer)
                        && !members.contains(&parent)
                        && !index.data[parent]
                            .span
                            .contains(&index.data[hub].span.start)
                        && flow.units[peer].rank
                            == Some(if incoming { children.len() - 1 } else { 0 })
                        && children.iter().any(|&i| {
                            members.contains(&i)
                                && flow.units[i].rank
                                    == Some(if incoming { 0 } else { children.len() - 1 })
                        })
                    {
                        peers.insert(parent);
                    }
                }
                if peers.len() != 2 {
                    continue;
                }
                let (upper, lower) = (*peers.first().unwrap(), *peers.last().unwrap());
                if scene.nodes[upper].parent != scene.nodes[lower].parent
                    || flow.units[upper].rank.is_none()
                    || flow.units[upper].rank != flow.units[lower].rank
                    || peers.iter().any(|&i| {
                        flow.units[i].zone_reverse.is_some()
                            || index.data[i].children.iter().any(|&j| {
                                scene.nodes[j].container || !scene.nodes[j].ports.is_empty()
                            })
                            || subtree_has_pin_or_lock(scene, index, i, o)
                            || has_node_annotation(scene, i, o, &["flow", "direction"])
                            || scene.nodes[i].attrs.contains_key("flow")
                            || scene.nodes[i].attrs.contains_key("direction")
                    })
                {
                    continue;
                }
                flow.units[upper].zone_reverse = Some((lower, incoming));
                flow.units[lower].zone_reverse = Some((upper, !incoming));
            }
        }
    }
}

fn pinned_grid_pos(scene: &SceneGraph, idx: usize, o: &LayoutOptions) -> Option<(f64, f64)> {
    for ann in effective_annotations(
        scene,
        &scene.nodes[idx].id,
        &scene.nodes[idx].annotations,
        o.variant.as_deref(),
    ) {
        if ann.name == "pin"
            && let Some(gv) = ann.attrs.get("grid")
            && let Some((gx, gy)) = crate::model::grid_pair(&gv.text)
        {
            return Some((gx * o.grid, gy * o.grid));
        }
    }
    None
}

fn subtree_has_pin_or_lock(
    scene: &SceneGraph,
    index: &ScopeIndex,
    owner_idx: usize,
    o: &LayoutOptions,
) -> bool {
    index
        .subtree(owner_idx)
        .iter()
        .any(|&d| has_node_annotation(scene, d, o, &["pin", "lock"]))
}

fn translate_subtree(index: &ScopeIndex, rects: &mut [Rect], root_idx: usize, dx: f64, dy: f64) {
    move_subtree(index, rects, root_idx, dx, dy, false);
}

fn move_subtree(
    index: &ScopeIndex,
    rects: &mut [Rect],
    root_idx: usize,
    dx: f64,
    dy: f64,
    reverse: bool,
) {
    if !reverse && dx.abs() < 1e-6 && dy.abs() < 1e-6 {
        return;
    }
    let center_x = rects[root_idx].x;
    for &i in index.subtree(root_idx) {
        let r = &mut rects[i];
        if reverse && i != root_idx {
            r.x = 2. * center_x - r.x;
        }
        r.x += dx;
        r.y += dy;
    }
}

pub(crate) fn pack(
    scene: &SceneGraph,
    rects: &mut [Rect],
    o: &LayoutOptions,
    spacing: f64,
    packing: Packing,
) {
    let owners = containers_postorder(scene);
    let index = ScopeIndex::new(scene);
    let mut macro_flow = compute_macro_flow(scene, &index, &owners);
    macro_flow.packing = packing;
    face_zone_members(scene, &index, &mut macro_flow, o);
    for &owner in &owners {
        let children = &index.data[owner].children;
        if children.is_empty() {
            macro_flow.units[owner].column = None;
            continue;
        }
        if should_skip_owner_pack(scene, &index, Some(owner), o) {
            macro_flow.units[owner].column = None;
            if !has_node_annotation(scene, owner, o, &["lock", "pin"]) {
                for &c in children {
                    if let Some((px, py)) = pinned_grid_pos(scene, c, o) {
                        rects[c].x = px;
                        rects[c].y = py;
                    }
                }
                let bounds = children
                    .iter()
                    .map(|&i| with_top_extra(&scene.nodes[i], rects[i]))
                    .reduce(Rect::union)
                    .unwrap();
                let header = header_height(&scene.nodes[owner]);
                rects[owner] = Rect::new(
                    bounds.x,
                    bounds.y - header / 2.,
                    (bounds.w + 2. * o.container_padding).max(title_width(&scene.nodes[owner])),
                    bounds.h + 2. * o.container_padding + header,
                );
            }
            continue;
        }
        let owner_pinned = has_node_annotation(scene, owner, o, &["pin"]);
        let orig_owner_center = (rects[owner].x, rects[owner].y);
        group(scene, rects, o, &index, Some(owner), &macro_flow, spacing);
        // Parent scopes are processed after their children. Retain the
        // column hint only if this scope actually formed one free column.
        if children.len() < 2
            || children.iter().any(|&i| {
                !scene.nodes[i].ports.is_empty() || (rects[i].x - rects[children[0]].x).abs() > 1e-5
            })
        {
            macro_flow.units[owner].column = None;
        }
        let bounds = children
            .iter()
            .map(|&i| with_top_extra(&scene.nodes[i], rects[i]))
            .reduce(Rect::union)
            .unwrap();
        let header = header_height(&scene.nodes[owner]);
        rects[owner] = Rect::new(
            bounds.x,
            bounds.y - header / 2.,
            (bounds.w + 2. * o.container_padding).max(title_width(&scene.nodes[owner])),
            bounds.h + 2. * o.container_padding + header,
        );
        if owner_pinned {
            let dx = orig_owner_center.0 - rects[owner].x;
            let dy = orig_owner_center.1 - rects[owner].y;
            translate_subtree(&index, rects, owner, dx, dy);
        }
    }
    let roots = &index.data[scene.nodes.len()].children;
    if roots.len() >= 2 && !should_skip_owner_pack(scene, &index, None, o) {
        let projected = project(scene, roots, &index.edges(scene, None));
        if !owners.is_empty() || crate::topology::weak_components(&projected).len() > 1 {
            group(scene, rects, o, &index, None, &macro_flow, spacing);
        }
        if !owners.is_empty() {
            align_container_columns(scene, rects, o, &index, &macro_flow);
            fold_row(scene, rects, o, &index, roots.clone(), &projected, spacing);
        }
    } else if !owners.is_empty() {
        align_container_columns(scene, rects, o, &index, &macro_flow);
    }
}

/// Keep whole scopes and their internal baselines intact when a single row
/// of connected components becomes too wide to read. Only fold a directed
/// path in its natural order, optionally closed by a single return edge.
fn fold_row(
    scene: &SceneGraph,
    rects: &mut [Rect],
    o: &LayoutOptions,
    index: &ScopeIndex,
    mut roots: Vec<usize>,
    graph: &SceneGraph,
    spacing: f64,
) {
    let n = roots.len();
    if n < 5
        || !o.explore_candidates
        || o.max_layer_width != 0
        || o.shape_budget == 0
        || !scene.relations.is_empty()
        || !(n - 1..=n).contains(&graph.edges.len())
        || scene.edges.iter().any(|e| {
            !matches!(e.source.constraint, PortConstraint::Free)
                || !matches!(e.target.constraint, PortConstraint::Free)
        })
        || scene
            .nodes
            .iter()
            .enumerate()
            .any(|(i, v)| !v.ports.is_empty() || has_node_annotation(scene, i, o, &["pin", "lock"]))
    {
        return;
    }
    roots.stable_sort_by(|&a, &b| rects[a].x.total_cmp(&rects[b].x));
    let mut successor = vec![None; n];
    for e in &graph.edges {
        let i = graph.node_index[&e.source.node];
        if successor[i].replace(e.target.node.as_str()).is_some() {
            return;
        }
    }
    let closed = graph.edges.len() == n;
    for (j, &r) in roots.iter().enumerate() {
        let next = roots.get(j + 1).or_else(|| closed.then_some(&roots[0]));
        if successor[graph.node_index[&scene.nodes[r].id]]
            != next.map(|&k| scene.nodes[k].id.as_str())
        {
            return;
        }
    }
    let bounds = roots
        .iter()
        .map(|&i| with_top_extra(&scene.nodes[i], rects[i]))
        .reduce(Rect::union)
        .unwrap();
    if bounds.w < 2. * o.target_aspect_ratio * bounds.h {
        return;
    }
    let mut dx = 0_f64;
    for w in roots.windows(2) {
        let (a, b) = (rects[w[0]], rects[w[1]]);
        if a.right() >= b.left() {
            return;
        }
        dx = dx.max(b.x - a.x);
    }
    // A small bridge between successive owners can sit halfway through
    // each turn, leaving a clear lane on the outside of the row.
    let stride = if closed == n.is_multiple_of(2)
        && roots
            .iter()
            .enumerate()
            .all(|(j, &i)| scene.nodes[i].container == j.is_multiple_of(2))
    {
        2
    } else {
        1
    };
    let blocks = n.div_ceil(stride);
    let dy = bounds.h + (4. * o.stub + 2. * o.margin) * spacing;
    let mut best = bounds.w / o.target_aspect_ratio;
    let mut rows = 1;
    for count in 2..=blocks.min(o.shape_budget) {
        if closed && count % 2 != 0 {
            continue;
        }
        let width = (blocks.div_ceil(count) * stride
            + usize::from(stride == 2 && closed && count > 2)) as f64
            * dx;
        let score = (width / o.target_aspect_ratio).max(count as f64 * dy);
        if score < best {
            best = score;
            rows = count;
        }
    }
    if rows == 1 {
        return;
    }
    // Preserve the measured runs, including each caption. In each
    // column, only the longest run across that gap sets the pitch.
    let outer = (blocks.div_ceil(rows) - 1) * stride;
    let mut xs = vec![0_f64; outer + 1];
    let mut shifts = Vec::with_capacity(rows);
    let span = |row: usize| {
        let first = (row * blocks).div_ceil(rows) * stride;
        let last = (((row + 1) * blocks).div_ceil(rows) - 1) * stride;
        let offset = (outer - (last - first)) / 2;
        (first, last, offset)
    };
    let mut top = bounds.top();
    for row in 0..rows {
        let (first, last, offset) = span(row);
        for j in first..last {
            let right = offset
                + if row % 2 == 0 {
                    j - first + 1
                } else {
                    last - j
                };
            xs[right] = xs[right].max(rects[roots[j + 1]].x - rects[roots[j]].x);
        }
        let band = roots[first..=last]
            .iter()
            .map(|&i| with_top_extra(&scene.nodes[i], rects[i]))
            .reduce(Rect::union)
            .unwrap();
        shifts.push(top - band.top());
        top += band.h + (dy - bounds.h);
    }
    for i in 1..=outer {
        xs[i] += xs[i - 1];
    }
    let x0 = rects[roots[0]].x;
    for row in 0..rows {
        let (first, last, offset) = span(row);
        let reverse = row % 2 != 0;
        for (j, &i) in roots[first..=last].iter().enumerate() {
            let col = offset + if reverse { last - first - j } else { j };
            // Reflect the child centers as a unit. Otherwise every
            // reversed handoff must go around its own group twice.
            move_subtree(
                index,
                rects,
                i,
                x0 + xs[col] - rects[i].x,
                shifts[row],
                reverse,
            );
        }
        if stride == 2 && last + 1 < n {
            let i = roots[last + 1];
            let next = (row + 1) % rows;
            let y = 0.5 * (shifts[row] + shifts[next]);
            let x = if !reverse {
                xs[outer] + dx
            } else if next == 0 && rows > 2 {
                -2. * dx
            } else {
                -dx
            };
            translate_subtree(index, rects, i, x0 + x - rects[i].x, y);
        }
    }
}

/// Group a dense set of node indices without allocating a tree (and in
/// particular without cloning the parent name for each node). Stable
/// ordering keeps both the prior key order and the authored order on ties.
pub(crate) fn column_groups<K: Ord>(
    mut ids: Vec<usize>,
    key: impl Fn(usize) -> K,
) -> Vec<Vec<usize>> {
    ids.stable_sort_by_key(|&i| key(i));
    ids.chunk_by(|&i, &j| key(i) == key(j))
        .map(<[_]>::to_vec)
        .collect()
}

/// Reorder independent siblings by the mean height of their incident
/// endpoints. Keep the span of each column and alternate the direction
/// so information propagates from both ends of the drawing.
pub(crate) fn sweep_columns(
    scene: &SceneGraph,
    rects: &mut [Rect],
    mut columns: Vec<Vec<usize>>,
    min_gap: f64,
    target: &dyn Fn(usize, &[Rect]) -> f64,
) {
    columns.retain(|c| c.len() >= 2);
    if columns.is_empty() {
        return;
    }
    // An internal edge fixes the order of the column. Check all disjoint
    // columns together instead of rescanning the edges for each one.
    let mut col = vec![usize::MAX; rects.len()];
    for (k, members) in columns.iter().enumerate() {
        for &i in members {
            col[i] = k;
        }
    }
    for e in &scene.edges {
        let k = col[scene.index(&e.source.node).unwrap()];
        if k != usize::MAX && k == col[scene.index(&e.target.node).unwrap()] {
            columns[k].clear();
        }
    }
    let mut current = Vec::new();
    let mut keyed = Vec::new();
    for _ in 0..4 {
        for children in &columns {
            if children.is_empty() {
                continue;
            }
            current.clone_from(children);
            current.stable_sort_by(|&a, &b| rects[a].y.total_cmp(&rects[b].y));
            let mut top = f64::INFINITY;
            let mut bottom = f64::NEG_INFINITY;
            let mut body = 0.;
            keyed.clear();
            for &i in &current {
                let node = &scene.nodes[i];
                top = top.min(with_top_extra(node, rects[i]).top());
                bottom = bottom.max(rects[i].bottom());
                body += rects[i].h + top_extra(node);
                keyed.push((target(i, rects), i));
            }
            let gap = ((bottom - top - body) / (children.len() - 1) as f64).max(min_gap);
            keyed.stable_sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut cursor = top;
            for &(_, i) in &keyed {
                let extra = top_extra(&scene.nodes[i]);
                rects[i].y = cursor + extra + rects[i].h * 0.5;
                cursor += extra + rects[i].h + gap;
            }
        }
        columns.reverse();
    }
}

fn align_container_columns(
    scene: &SceneGraph,
    rects: &mut [Rect],
    o: &LayoutOptions,
    index: &ScopeIndex,
    flow: &MacroFlow,
) {
    let rel_nodes: BTreeSet<&str> = scene
        .relations
        .iter()
        .flat_map(|r| r.members.iter().map(String::as_str))
        .collect_tree();
    let mut columns = Vec::new();
    for (oi, owner) in scene.nodes.iter().enumerate() {
        if !owner.container {
            continue;
        }
        if has_node_annotation(scene, oi, o, &["lock", "pin"]) {
            continue;
        }
        let children = &index.data[oi].children;
        if children.len() < 2
            || children.iter().any(|&i| {
                scene.nodes[i].container
                    || rel_nodes.contains(scene.nodes[i].id.as_str())
                    || has_node_annotation(scene, i, o, &["lock", "pin"])
            })
        {
            continue;
        }
        let r0 = rects[children[0]];
        if children
            .iter()
            .any(|&i| rects[i].left() >= r0.right() || rects[i].right() <= r0.left())
        {
            if flow.packing != Packing::Open
                && children.iter().all(|&i| scene.nodes[i].ports.is_empty())
            {
                columns.extend(column_groups(children.clone(), |i| {
                    (rects[i].x * 4.).round() as i64
                }));
            }
        } else {
            columns.push(children.clone());
        }
    }
    let roots = scene
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            (n.parent.is_none() && !n.container && !rel_nodes.contains(n.id.as_str())).then_some(i)
        })
        .collect();
    columns.extend(column_groups(roots, |i| (rects[i].x * 16.).round() as i64));
    let endpoint_y = |ep: &Endpoint, rects: &[Rect]| -> Option<f64> {
        let idx = scene.index(&ep.node)?;
        Some(crate::layout::peer_row(
            &scene.nodes[idx],
            rects[idx],
            ep,
            o.grid,
        ))
    };
    let horiz_ep = |ep: &Endpoint| !matches!(ep.constraint.side(), Some(Side::N) | Some(Side::S));
    sweep_columns(scene, rects, columns, 24., &|i, rects| {
        let id = &scene.nodes[i].id;
        let (mut sum, mut count) = (0., 0.);
        for &ei in &index.data[i].incident {
            let e = &scene.edges[ei];
            let ep = if &e.source.node == id {
                &e.target
            } else if &e.target.node == id {
                &e.source
            } else {
                continue;
            };
            if let Some(y) = endpoint_y(ep, rects) {
                sum += y;
                count += 1.;
            }
        }
        if count > 0. { sum / count } else { rects[i].y }
    });
    let flow_pairs: BTreeSet<(usize, usize)> = scene
        .flows
        .iter()
        .flat_map(|f| {
            f.steps.windows(2).filter_map(|w| {
                let a = w[0].split('#').next().unwrap_or(&w[0]);
                let b = w[1].split('#').next().unwrap_or(&w[1]);
                Some((scene.index(a)?, scene.index(b)?))
            })
        })
        .collect_tree();
    // Align single-node columns inside multi-column containers along declared flows, shared
    // zones, or external horizontal peers so primary spines stay straight without taller boxes.
    for _ in 0..2 {
        for (owner_idx, owner) in scene.nodes.iter().enumerate() {
            if !owner.container {
                continue;
            }
            let children = &index.data[owner_idx].children;
            if children.len() < 3
                || children.iter().any(|&i| {
                    scene.nodes[i].container || rel_nodes.contains(scene.nodes[i].id.as_str())
                })
            {
                continue;
            }
            let cols = column_groups(children.clone(), |i| (rects[i].x * 4.).round() as i64);
            if cols.len() < 2 || !cols.iter().any(|c| c.len() >= 2) {
                continue;
            }
            let min_top = children
                .iter()
                .map(|&i| with_top_extra(&scene.nodes[i], rects[i]).top())
                .fold(f64::INFINITY, f64::min);
            let max_bot = children
                .iter()
                .map(|&i| rects[i].bottom())
                .fold(f64::NEG_INFINITY, f64::max);
            let child_set: BTreeSet<&str> = children
                .iter()
                .map(|&i| scene.nodes[i].id.as_str())
                .collect_tree();
            let owner_rect = children
                .iter()
                .map(|&i| rects[i])
                .reduce(Rect::union)
                .unwrap_or_default();
            'column: for col in cols {
                if col.len() != 1 {
                    continue;
                }
                let u = col[0];
                let uid = scene.nodes[u].id.as_str();
                let mut internal = BTreeSet::new();
                for &ei in &index.data[u].incident {
                    let e = &scene.edges[ei];
                    let peer = if e.source.node == uid {
                        &e.target.node
                    } else {
                        &e.source.node
                    };
                    if peer != uid
                        && child_set.contains(peer.as_str())
                        && !internal.insert(peer.as_str())
                    {
                        continue 'column;
                    }
                }
                let lo = min_top + top_extra(&scene.nodes[u]) + rects[u].h / 2.;
                let hi = max_bot - rects[u].h / 2.;
                if lo > hi + 1e-6 {
                    continue;
                }
                let horiz_peer_ok = |peer_id: &str, y: f64| -> bool {
                    let Some(pi) = scene.index(peer_id) else {
                        return false;
                    };
                    let pr = rects[pi];
                    let x_sep = pr.left() - owner_rect.right() >= 2. * o.stub
                        || owner_rect.left() - pr.right() >= 2. * o.stub;
                    x_sep && y >= owner_rect.top() - 32. && y <= owner_rect.bottom() + 32.
                };
                let mut targets = Vec::new();
                let mut preferred = false;
                for &ei in &index.data[u].incident {
                    let e = &scene.edges[ei];
                    if e.source.node == uid && !child_set.contains(e.target.node.as_str()) {
                        if horiz_ep(&e.source)
                            && horiz_ep(&e.target)
                            && let Some(y) = endpoint_y(&e.target, rects)
                            && horiz_peer_ok(&e.target.node, y)
                        {
                            targets.push(y);
                        }
                    } else if e.target.node == uid && !child_set.contains(e.source.node.as_str()) {
                        if horiz_ep(&e.source)
                            && horiz_ep(&e.target)
                            && let Some(y) = endpoint_y(&e.source, rects)
                            && horiz_peer_ok(&e.source.node, y)
                        {
                            targets.push(y);
                        }
                    } else if e.source.node == uid
                        && child_set.contains(e.target.node.as_str())
                        && scene
                            .index(&e.target.node)
                            .is_some_and(|v| flow_pairs.contains(&(u, v)))
                        && let Some(y) = endpoint_y(&e.target, rects)
                    {
                        preferred = true;
                        targets.push(y);
                    } else if e.target.node == uid
                        && child_set.contains(e.source.node.as_str())
                        && scene
                            .index(&e.source.node)
                            .is_some_and(|v| flow_pairs.contains(&(v, u)))
                        && let Some(y) = endpoint_y(&e.source, rects)
                    {
                        preferred = true;
                        targets.push(y);
                    }
                }
                for z in &scene.zones {
                    if z.members.iter().any(|m| m == uid) {
                        for &peer in children {
                            if peer != u && z.members.iter().any(|m| m == &scene.nodes[peer].id) {
                                preferred = true;
                                targets.push(rects[peer].y);
                            }
                        }
                    }
                }
                // Keep a fork centered between its local branches unless an
                // explicit flow, a zone or a larger external fan takes priority.
                if !targets.is_empty()
                    && (preferred || internal.len() < 2 || targets.len() > internal.len())
                {
                    let avg = targets.iter().sum::<f64>() / targets.len() as f64;
                    rects[u].y = avg.clamp(lo, hi.max(lo));
                }
            }
        }
    }
    // Shift root containers vertically within a local window when doing so straightens
    // horizontal cross-container connections (including sql_table record slots).
    let mut roots: Vec<usize> = scene
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.parent.is_none() && n.container && !rel_nodes.contains(n.id.as_str()))
        .map(|(i, _)| i)
        .collect();
    roots.stable_sort_by(|&a, &b| rects[a].x.total_cmp(&rects[b].x));
    let root_of = |id: &str| -> Option<usize> {
        let mut cur = scene.index(id)?;
        while let Some(p) = scene.nodes[cur].parent.as_deref() {
            cur = scene.index(p)?;
        }
        Some(cur)
    };
    if roots.len() >= 2 {
        for pass in 0..2 {
            let order: Vec<usize> = if pass % 2 == 0 {
                roots.clone()
            } else {
                roots.iter().rev().copied().collect()
            };
            for r_idx in order {
                // Keep consecutive columns on their shared baseline. Long
                // feedback edges must pass around the intervening groups,
                // even if their two endpoints happen to share a row.
                if flow.units[r_idx].column.is_some() || flow.units[r_idx].zone_reverse.is_some() {
                    continue;
                }
                let mut deltas = Vec::new();
                let mut pair = None;
                let mut paired = false;
                for ei in index.edges(scene, Some(r_idx)) {
                    let e = &scene.edges[ei];
                    if !horiz_ep(&e.source) || !horiz_ep(&e.target) {
                        continue;
                    }
                    let (Some(ra), Some(rb)) = (root_of(&e.source.node), root_of(&e.target.node))
                    else {
                        continue;
                    };
                    if ra == rb {
                        continue;
                    }
                    let x_apart = rects[rb].left() - rects[ra].right() >= 2. * o.stub
                        || rects[ra].left() - rects[rb].right() >= 2. * o.stub;
                    if !x_apart {
                        continue;
                    }
                    let (Some(ya), Some(yb)) =
                        (endpoint_y(&e.source, rects), endpoint_y(&e.target, rects))
                    else {
                        continue;
                    };
                    let peer = if ra == r_idx { rb } else { ra };
                    if let Some((sibling, _)) = flow.units[peer].zone_reverse {
                        paired = pair == Some(sibling);
                        pair = Some(peer);
                    }
                    if ra == r_idx {
                        deltas.push(yb - ya);
                    } else if rb == r_idx {
                        deltas.push(ya - yb);
                    }
                }
                if deltas.is_empty() {
                    continue;
                }
                deltas.stable_sort_by(f64::total_cmp);
                let shift = if paired && deltas.len() == 2 {
                    (deltas[0] + deltas[1]) / 2.
                } else {
                    deltas[deltas.len() / 2]
                }
                .clamp(-96., 96.);
                if shift.abs() < 1. {
                    continue;
                }
                let moved = Rect::new(
                    rects[r_idx].x,
                    rects[r_idx].y + shift,
                    rects[r_idx].w,
                    rects[r_idx].h,
                );
                let collides = roots.iter().any(|&other| {
                    other != r_idx && moved.inflate(24.).intersects(rects[other].inflate(24.))
                });
                if !collides {
                    translate_subtree(index, rects, r_idx, 0., shift);
                }
            }
        }
    }
    // A single external entry can line up with the row it serves.
    // Isolated members of cross-boundary zones can use a clear row
    // beside their peers without moving anything across an owner.
    let roots = &index.data[scene.nodes.len()].children;
    for (i, leaf) in scene.nodes.iter().enumerate() {
        if leaf.container
            || leaf.parent.is_some()
            || !leaf.ports.is_empty()
            || rel_nodes.contains(leaf.id.as_str())
            || has_node_annotation(scene, i, o, &["pin", "lock"])
        {
            continue;
        }
        let mut x = rects[i].x;
        let y = match index.data[i].incident.as_slice() {
            [ei] => {
                let e = &scene.edges[*ei];
                if !horiz_ep(&e.source) || !horiz_ep(&e.target) {
                    continue;
                }
                let peer = if e.source.node == leaf.id {
                    &e.target
                } else {
                    &e.source
                };
                let Some(root) = root_of(&peer.node).filter(|&r| scene.nodes[r].container) else {
                    continue;
                };
                let Some(y) = endpoint_y(peer, rects) else {
                    continue;
                };
                if (Rect { y, ..rects[i] })
                    .inflate(2. * o.stub)
                    .intersects(rects[root])
                {
                    continue;
                }
                y
            }
            [] => {
                // Use the first row of the zone visible across the gap.
                let mut nearest = f64::INFINITY;
                let mut row = None;
                for zone in &scene.zones {
                    if !zone.members.contains(&leaf.id) {
                        continue;
                    }
                    for id in &zone.members {
                        if let Some(j) = scene.index(id)
                            && scene.nodes[j].parent.is_some()
                        {
                            let dx = (x - rects[j].x).abs();
                            if dx < nearest {
                                row = Some(rects[j].y);
                                nearest = dx;
                            }
                        }
                    }
                }
                let Some(y) = row else { continue };
                for &j in roots {
                    if j != i
                        && !index.data[j].incident.is_empty()
                        && (rects[j].x - x).abs() <= o.margin
                    {
                        x = rects[j].x;
                        break;
                    }
                }
                y
            }
            _ => continue,
        };
        let moved = with_top_extra(leaf, Rect { x, y, ..rects[i] });
        if !roots.iter().any(|&j| {
            j != i
                && moved
                    .inflate(2. * o.margin)
                    .intersects(with_top_extra(&scene.nodes[j], rects[j]))
        }) {
            rects[i].y = y;
            rects[i].x = x;
        }
    }
}
#[derive(Clone)]
struct BorderAnchor<'a> {
    unit_pos: usize,
    side: Side,
    outgoing: bool,
    explicit_side: bool,
    ext_key: &'a str,
    hint_pos: f64,
}

#[derive(Default)]
struct BorderProjection<'a> {
    anchors: Vec<BorderAnchor<'a>>,
    // Same order as the local graph, including repeated links.
    internal: Vec<(usize, f64, f64)>,
    // Incoming and outgoing traffic across the boundary, before deduplication.
    external: Vec<(i32, i32)>,
}

fn opposite_side(s: Side) -> Side {
    match s {
        Side::N => Side::S,
        Side::S => Side::N,
        Side::E => Side::W,
        Side::W => Side::E,
    }
}

fn flow_is_vertical(scene: &SceneGraph, container_idx: Option<usize>, o: &LayoutOptions) -> bool {
    let Some(ci) = container_idx else {
        return false;
    };
    let n = &scene.nodes[ci];
    if n.attrs
        .get("flow")
        .or_else(|| n.attrs.get("direction"))
        .is_some_and(|v| matches!(v.text.as_str(), "TB" | "TD" | "BT" | "vertical"))
    {
        return true;
    }
    effective_annotations(scene, &n.id, &n.annotations, o.variant.as_deref())
        .iter()
        .any(|a| {
            matches!(a.name.as_str(), "flow" | "direction")
                && a.attrs
                    .get("dir")
                    .or_else(|| a.attrs.get("direction"))
                    .or_else(|| a.attrs.values().next())
                    .is_some_and(|v| matches!(v.text.as_str(), "TB" | "TD" | "BT" | "vertical"))
        })
}

fn endpoint_y_fraction(scene: &SceneGraph, rects: &[Rect], unit_idx: usize, node_id: &str) -> f64 {
    let Some(ni) = scene.index(node_id) else {
        return 0.5;
    };
    if ni == unit_idx {
        return 0.5;
    }
    let ur = rects[unit_idx];
    if ur.h <= 1.0 {
        return 0.5;
    }
    ((rects[ni].y - ur.top()) / ur.h).clamp(0.05, 0.95)
}

fn ancestor_pair_sharing_parent(
    scene: &SceneGraph,
    a_id: &str,
    b_id: &str,
) -> Option<(usize, usize, Option<usize>)> {
    let mut a_chain = Vec::new();
    let mut cur = Some(a_id);
    while let Some(id) = cur {
        let idx = scene.index(id)?;
        let parent = scene.nodes[idx]
            .parent
            .as_deref()
            .and_then(|p| scene.index(p));
        a_chain.push((idx, parent));
        cur = scene.nodes[idx].parent.as_deref();
    }
    let mut b_cur = Some(b_id);
    while let Some(id) = b_cur {
        let b_idx = scene.index(id)?;
        let b_parent = scene.nodes[b_idx]
            .parent
            .as_deref()
            .and_then(|p| scene.index(p));
        for &(a_idx, a_parent) in &a_chain {
            if a_parent == b_parent && a_idx != b_idx {
                return Some((a_idx, b_idx, a_parent));
            }
        }
        b_cur = scene.nodes[b_idx].parent.as_deref();
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn macro_border_side(
    scene: &SceneGraph,
    owner_idx: usize,
    internal_ep: &Endpoint,
    external_ep: &Endpoint,
    outgoing: bool,
    macro_flow: &MacroFlow,
    rects: &[Rect],
    o: &LayoutOptions,
) -> (Side, f64) {
    let ext_hint = if let Some(ext_i) = scene.index(&external_ep.node) {
        let r = rects[ext_i];
        if r.y.abs() > 1e-3 {
            (0.5 + (r.y - rects[owner_idx].y) / 600.0).clamp(0.05, 0.95)
        } else {
            (ext_i as f64 + 0.5) / scene.nodes.len().max(1) as f64
        }
    } else {
        0.5
    };
    if let Some(side) = internal_ep.constraint.side() {
        return (side, ext_hint);
    }
    if let Some(ext_side) = external_ep.constraint.side() {
        return (opposite_side(ext_side), ext_hint);
    }
    let owner_id = &scene.nodes[owner_idx].id;
    if let Some((a_anc, b_anc, shared_parent)) =
        ancestor_pair_sharing_parent(scene, owner_id, &external_ep.node)
    {
        if macro_flow.bridge_leaf == Some(b_anc) {
            return (Side::N, ext_hint);
        }
        if let Some((peer, side)) = macro_flow.units[a_anc].feedback
            && peer == b_anc
        {
            return (side, ext_hint);
        }
        let vertical_parent = flow_is_vertical(scene, shared_parent, o);
        if let (Some(rk_a), Some(rk_b)) =
            (macro_flow.units[a_anc].rank, macro_flow.units[b_anc].rank)
        {
            if rk_b < rk_a {
                return (if vertical_parent { Side::N } else { Side::W }, ext_hint);
            }
            if rk_b > rk_a {
                return (if vertical_parent { Side::S } else { Side::E }, ext_hint);
            }
            return if b_anc < a_anc {
                (Side::N, ext_hint)
            } else {
                (Side::S, ext_hint)
            };
        }
    }
    (if outgoing { Side::E } else { Side::W }, ext_hint)
}

fn project_border_info<'a>(
    scene: &'a SceneGraph,
    edges: &[usize],
    part_units: &[usize],
    rects: &[Rect],
    owner_idx: Option<usize>,
    macro_flow: &MacroFlow,
    o: &LayoutOptions,
) -> BorderProjection<'a> {
    let mut info = BorderProjection {
        external: vec![(0, 0); part_units.len()],
        ..Default::default()
    };
    let unit_for_node = |id: &str| -> Option<usize> {
        let mut i = scene.index(id)?;
        loop {
            if let Ok(pos) = part_units.binary_search(&i) {
                return Some(pos);
            }
            i = scene.index(scene.nodes[i].parent.as_deref()?)?;
        }
    };
    for &ei in edges {
        let edge = &scene.edges[ei];
        let su = unit_for_node(&edge.source.node);
        let tu = unit_for_node(&edge.target.node);
        let (pos, inside, outside, outgoing) = match (su, tu) {
            (Some(a), Some(b)) if a != b => {
                let sf = endpoint_y_fraction(scene, rects, part_units[a], &edge.source.node);
                let df = endpoint_y_fraction(scene, rects, part_units[b], &edge.target.node);
                info.internal.push((ei, sf, df));
                continue;
            }
            (Some(a), None) => {
                info.external[a].1 += 1;
                (a, &edge.source, &edge.target, true)
            }
            (None, Some(b)) => {
                info.external[b].0 += 1;
                (b, &edge.target, &edge.source, false)
            }
            _ => continue,
        };
        if let Some(owner) = owner_idx {
            let (side, hint_pos) = macro_border_side(
                scene, owner, inside, outside, outgoing, macro_flow, rects, o,
            );
            let ext_key = scene
                .node(&outside.node)
                .and_then(|n| n.parent.as_deref())
                .unwrap_or(&outside.node);
            info.anchors.push(BorderAnchor {
                unit_pos: pos,
                side,
                outgoing,
                explicit_side: inside.constraint.side().is_some(),
                ext_key,
                hint_pos,
            });
        }
    }
    // A bundle contributes one boundary preference in each direction.
    // Preserve explicit side constraints even if a free link came first.
    info.anchors.stable_sort_by(|a, b| {
        (a.unit_pos, a.side, a.ext_key, a.outgoing)
            .cmp(&(b.unit_pos, b.side, b.ext_key, b.outgoing))
    });
    info.anchors.dedup_by(|a, b| {
        let same = a.unit_pos == b.unit_pos
            && a.side == b.side
            && a.ext_key == b.ext_key
            && a.outgoing == b.outgoing;
        if same && a.explicit_side && !b.explicit_side {
            b.explicit_side = true;
            b.hint_pos = a.hint_pos;
        }
        same
    });
    info
}

/// Contracting a shortcut a→c with a path a→b→c would create a cycle
/// and lose the requirement that b stay between its endpoints. Search
/// from both endpoints as one block, ignoring the edges being contracted.
fn merge_creates_cycle(
    src: usize,
    dst: usize,
    active_edges: &[(usize, usize)],
    block_of: &[usize],
    num_blocks: usize,
) -> bool {
    let mut vis = vec![false; num_blocks];
    let mut stack = vec![src, dst];
    while let Some(cur) = stack.pop() {
        for &(u, v) in active_edges {
            let bu = block_of[u];
            let bv = block_of[v];
            if bu != cur || bu == bv || (bu == src && bv == dst) {
                continue;
            }
            if bv == src || bv == dst {
                return true;
            }
            if !vis[bv] {
                vis[bv] = true;
                stack.push(bv);
            }
        }
    }
    false
}

/// Forster (2005) constrained two-level barycentric block-merging sort for one rank.
fn forster_constrained_order(
    nodes_in_rank: &[usize],
    barycenters: &[(f64, usize)],
    constraints: &[(usize, usize)],
) -> Vec<usize> {
    let k = nodes_in_rank.len();
    if k <= 1 || constraints.is_empty() {
        let mut order = nodes_in_rank.to_vec();
        order.stable_sort_by(|&a, &b| barycenters[a].0.total_cmp(&barycenters[b].0));
        return order;
    }
    #[derive(Clone)]
    struct Block {
        members: Vec<usize>,
        sum_wb: f64,
        weight: usize,
        key: usize,
        alive: bool,
    }
    impl Block {
        fn avg(&self) -> f64 {
            self.sum_wb / self.weight.max(1) as f64
        }
    }
    let max_node = nodes_in_rank.iter().copied().max().unwrap_or(0);
    let mut in_rank = vec![false; max_node + 1];
    for &u in nodes_in_rank {
        in_rank[u] = true;
    }
    let mut active_constraints: Vec<(usize, usize)> = constraints
        .iter()
        .copied()
        .filter(|&(u, v)| u <= max_node && v <= max_node && u != v && in_rank[u] && in_rank[v])
        .collect();
    active_constraints.stable_sort_by(Ord::cmp);
    active_constraints.dedup();

    let mut block_of = vec![0usize; max_node + 1];
    let mut blocks = Vec::with_capacity(k);
    for (bi, &u) in nodes_in_rank.iter().enumerate() {
        let (b, w) = barycenters[u];
        let w = w.max(1);
        block_of[u] = bi;
        blocks.push(Block {
            members: vec![u],
            sum_wb: b * w as f64,
            weight: w,
            key: bi,
            alive: true,
        });
    }
    loop {
        let mut merge_pair: Option<(usize, usize)> = None;
        for &(u, v) in &active_constraints {
            let bu = block_of[u];
            let bv = block_of[v];
            if bu == bv || !blocks[bu].alive || !blocks[bv].alive {
                continue;
            }
            // Use the same total order here and in the final sort. A
            // tolerance tie could otherwise undo an explicit precedence.
            let violated = blocks[bu]
                .avg()
                .total_cmp(&blocks[bv].avg())
                .then(blocks[bu].key.cmp(&blocks[bv].key))
                .is_gt();
            if violated {
                if merge_creates_cycle(bu, bv, &active_constraints, &block_of, blocks.len()) {
                    continue;
                }
                merge_pair = Some((bu, bv));
                break;
            }
        }
        let Some((bu, bv)) = merge_pair else {
            break;
        };
        let bv_members = std::mem::take(&mut blocks[bv].members);
        for &m in &bv_members {
            block_of[m] = bu;
        }
        blocks[bu].members.extend(bv_members);
        blocks[bu].sum_wb += blocks[bv].sum_wb;
        blocks[bu].weight += blocks[bv].weight;
        blocks[bu].key = blocks[bu].key.min(blocks[bv].key);
        blocks[bv].alive = false;
    }
    let mut live: Vec<Block> = blocks.into_iter().filter(|b| b.alive).collect();
    live.stable_sort_by(|a, b| a.avg().total_cmp(&b.avg()).then(a.key.cmp(&b.key)));
    live.into_iter().flat_map(|b| b.members).collect()
}

fn project(scene: &SceneGraph, units: &[usize], edges: &[usize]) -> SceneGraph {
    let mut graph = SceneGraph {
        nodes: units
            .iter()
            .map(|&i| {
                let mut n = scene.nodes[i].clone();
                n.parent = None;
                n.container = false;
                n.ports.clear();
                n.annotations.clear();
                n
            })
            .collect(),
        ..Default::default()
    };
    graph.reindex();
    let root_for = |id: &str| -> Option<usize> {
        let mut i = scene.index(id)?;
        loop {
            if let Some(&unit) = graph.node_index.get(&scene.nodes[i].id) {
                return Some(unit);
            }
            i = scene.nodes[i]
                .parent
                .as_deref()
                .and_then(|p| scene.index(p))?;
        }
    };
    for &ei in edges {
        let edge = &scene.edges[ei];
        let (Some(a), Some(b)) = (root_for(&edge.source.node), root_for(&edge.target.node)) else {
            continue;
        };
        if a == b {
            continue;
        }
        let mut e = edge.clone();
        for (endpoint, index) in [(&mut e.source, a), (&mut e.target, b)] {
            endpoint.node = graph.nodes[index].id.clone();
            endpoint.port = None;
            endpoint.constraint = PortConstraint::Free;
            endpoint.raw_constraint = PortConstraint::Free;
        }
        e.annotations.clear();
        graph.edges.push(e);
    }
    graph
}

/// Distribute each projected edge once. Moving nodes in scene order also
/// keeps each component's unit indices sorted, regardless of traversal.
fn split_projection(graph: SceneGraph) -> Vec<(Vec<usize>, SceneGraph)> {
    let parts = crate::topology::weak_components(&graph);
    if parts.len() <= 1 {
        return if graph.nodes.is_empty() {
            Vec::new()
        } else {
            vec![((0..graph.nodes.len()).collect(), graph)]
        };
    }
    let mut owner = vec![0; graph.nodes.len()];
    let mut result = Vec::with_capacity(parts.len());
    for (i, members) in parts.into_iter().enumerate() {
        for &u in &members {
            owner[u] = i;
        }
        result.push((Vec::with_capacity(members.len()), SceneGraph::default()));
    }
    for (i, node) in graph.nodes.into_iter().enumerate() {
        let (members, local) = &mut result[owner[i]];
        members.push(i);
        local.nodes.push(node);
    }
    for edge in graph.edges {
        let i = owner[graph.node_index[&edge.source.node]];
        result[i].1.edges.push(edge);
    }
    for (_, local) in &mut result {
        local.reindex();
    }
    result
}

fn build_forster_constraints(
    scene: &SceneGraph,
    units: &[usize],
    part: &[usize],
    ranks: &[usize],
    rects: &[Rect],
    o: &LayoutOptions,
) -> Vec<(usize, usize)> {
    let mut constraints = Vec::new();
    let pinned: Vec<(usize, f64, usize)> = part
        .iter()
        .enumerate()
        .filter_map(|(li, &ui)| {
            let gi = units[ui];
            has_node_annotation(scene, gi, o, &["pin", "lock"]).then_some((
                ranks[li],
                rects[gi].y,
                li,
            ))
        })
        .collect();
    for a in 0..pinned.len() {
        for b in (a + 1)..pinned.len() {
            if pinned[a].0 != pinned[b].0 {
                continue;
            }
            if pinned[a].1 < pinned[b].1 - 1e-6 {
                constraints.push((pinned[a].2, pinned[b].2));
            } else if pinned[b].1 < pinned[a].1 - 1e-6 {
                constraints.push((pinned[b].2, pinned[a].2));
            }
        }
    }
    let pos_of_id =
        |id: &str| -> Option<usize> { part.iter().position(|&ui| scene.nodes[units[ui]].id == id) };
    for rel in &scene.relations {
        if rel.distribute && rel.axis == Axis::Col {
            let mapped: Vec<usize> = rel.members.iter().filter_map(|m| pos_of_id(m)).collect();
            for w in mapped.windows(2) {
                if ranks[w[0]] == ranks[w[1]] && w[0] != w[1] {
                    constraints.push((w[0], w[1]));
                }
            }
        }
    }
    constraints
}

/// An adjacent exchange changes only pairs with one endpoint in each
/// of these two slots. Equal targets, including shared ports, do not cross.
fn exchange_improves(a: &[f64], b: &[f64]) -> bool {
    let mut before = 0;
    let mut after = 0;
    for &x in a {
        for &y in b {
            before += usize::from(y + 1e-6 < x);
            after += usize::from(x + 1e-6 < y);
        }
    }
    after < before
}

fn run_forster_sweeps(
    local: &SceneGraph,
    ranks: &[usize],
    border: &BorderProjection,
    constraints: &[(usize, usize)],
) -> Vec<Vec<usize>> {
    // A longest path in the ranking DAG visits every rank. The boundary
    // pass can move loose ends but only toward the ends of this path.
    let levels = ranks.iter().max().copied().map_or(0, |last| last + 1);
    let mut order_in_rank = vec![Vec::new(); levels];
    for (li, &rk) in ranks.iter().enumerate() {
        order_in_rank[rk].push(li);
    }
    debug_assert!(order_in_rank.iter().all(|rank| !rank.is_empty()));
    if order_in_rank.iter().all(|rank| rank.len() < 2) {
        return order_in_rank;
    }
    let n = local.nodes.len();
    let mut incident = vec![Vec::new(); n];
    let mut anchors = vec![Vec::new(); n];
    for a in &border.anchors {
        anchors[a.unit_pos].push(a);
    }
    debug_assert_eq!(local.edges.len(), border.internal.len());
    for (e, &(_, sf, df)) in local.edges.iter().zip(&border.internal) {
        let u = local.node_index[&e.source.node];
        let v = local.node_index[&e.target.node];
        if ranks[u] != ranks[v] {
            incident[u].push((v, sf, df));
            incident[v].push((u, df, sf));
        }
    }

    let min_rk = 0;
    let max_rk = levels - 1;
    let sweeps = if levels >= 2 { 8 } else { 1 };
    // Only the rank just re-ordered can change a peer's normalized slot.
    let mut slot_norm = vec![0.; local.nodes.len()];
    let update_slots = |list: &[usize], slots: &mut [f64]| {
        for (pos, &i) in list.iter().enumerate() {
            slots[i] = (pos as f64 + 0.5) / list.len() as f64;
        }
    };
    for list in &order_in_rank {
        update_slots(list, &mut slot_norm);
    }

    let mut barycenters = vec![(0., 1); n];
    let mut adj_targets = vec![Vec::new(); n];
    let mut changed = false;
    for sweep in 0..sweeps {
        for index in 0..levels {
            let rk = if sweep % 2 == 0 {
                index
            } else {
                levels - 1 - index
            };
            let cur_list = &order_in_rank[rk];
            if cur_list.len() <= 1 {
                continue;
            }
            let prefer_left = sweep % 2 == 0 && rk > min_rk;
            let prefer_right = sweep % 2 == 1 && rk < max_rk;
            for &u in cur_list {
                let mut sum_dir = 0.0;
                let mut w_dir = 0usize;
                let mut sum_all = 0.0;
                let mut w_all = 0usize;
                let targets = &mut adj_targets[u];
                targets.clear();
                for &(other, self_f, other_f) in &incident[u] {
                    let other_pos =
                        slot_norm[other] + (other_f - 0.5) * 0.35 - (self_f - 0.5) * 0.25;
                    let on_pref =
                        (prefer_left && ranks[other] < rk) || (prefer_right && ranks[other] > rk);
                    if on_pref {
                        sum_dir += other_pos;
                        w_dir += 1;
                        targets.push(other_pos);
                    }
                    sum_all += other_pos;
                    w_all += 1;
                    if !prefer_left && !prefer_right {
                        targets.push(other_pos);
                    }
                }
                for &a in &anchors[u] {
                    let (anchor_pos, w_a) = match a.side {
                        Side::N => (-0.35, 2usize),
                        Side::S => (1.35, 2usize),
                        Side::W | Side::E => (a.hint_pos, 1usize),
                    };
                    let on_boundary = matches!(a.side, Side::N | Side::S)
                        || (a.side == Side::W && rk == min_rk)
                        || (a.side == Side::E && rk == max_rk);
                    if on_boundary || levels == 1 {
                        sum_dir += anchor_pos * w_a as f64;
                        w_dir += w_a;
                        targets.push(anchor_pos);
                    }
                    sum_all += anchor_pos * w_a as f64;
                    w_all += w_a;
                }
                barycenters[u] = if w_dir > 0 {
                    (sum_dir / w_dir as f64, w_dir)
                } else if w_all > 0 {
                    (sum_all / w_all as f64, w_all)
                } else {
                    (slot_norm[u], 1)
                };
            }

            let mut ordered = forster_constrained_order(cur_list, &barycenters, constraints);

            // Constrained adjacent-exchange pass to remove remaining local two-level inversions.
            let mut improved = true;
            let mut iters = 0usize;
            while improved && iters < ordered.len() * 2 {
                improved = false;
                iters += 1;
                for p in 0..(ordered.len().saturating_sub(1)) {
                    let a = ordered[p];
                    let b = ordered[p + 1];
                    // Only the relative order of a and b changes. A
                    // transitive dependency would put a third node between
                    // them in any feasible order.
                    if !constraints.contains(&(a, b))
                        && exchange_improves(&adj_targets[a], &adj_targets[b])
                    {
                        ordered.swap(p, p + 1);
                        improved = true;
                    }
                }
            }
            if &ordered != cur_list {
                changed = true;
                update_slots(&ordered, &mut slot_norm);
                order_in_rank[rk] = ordered;
            }
        }
        if sweep % 2 == 1 {
            if !changed {
                break;
            }
            changed = false;
        }
    }
    order_in_rank
}

/// Break feedback edges *only* inside strongly connected components.
/// Use the same total order for the macro flow and the individual layout,
/// with extra boundary traffic available when placing the latter.
fn ranking_graph(local: &SceneGraph, external: &[(i32, i32)], containers: bool) -> SceneGraph {
    let n = local.nodes.len();
    let mut component = vec![0; n];
    for (id, members) in crate::topology::components(local).iter().enumerate() {
        for &i in members {
            component[i] = id;
        }
    }
    let mut incoming = vec![false; n];
    // In a chain of reciprocal links, start with the unit receiving
    // the fewest transfers. Net flow alone favors a busy middle unit.
    let mut arrivals = vec![0i32; n];
    let mut balance = vec![0i32; n];
    for e in &local.edges {
        let u = local.node_index[&e.source.node];
        let v = local.node_index[&e.target.node];
        // An edge leaving a strongly connected component should not
        // promote its tail to the head of the cycle. Only relations
        // inside the component vote on its orientation.
        if component[u] == component[v] {
            arrivals[v] += 1;
            balance[u] += 1;
            balance[v] -= 1;
        } else {
            incoming[v] = true;
        }
    }
    let priority = |i: usize| {
        let (enter, leave) = external.get(i).copied().unwrap_or_default();
        (
            incoming[i] || containers && enter > 0,
            if containers {
                enter - leave
            } else {
                i32::from(enter > 0)
            },
            -arrivals[i],
            balance[i],
            std::cmp::Reverse(i),
        )
    };
    let mut dag = local.clone();
    dag.edges.retain(|e| {
        let u = local.node_index[&e.source.node];
        let v = local.node_index[&e.target.node];
        component[u] != component[v] || priority(u) > priority(v)
    });
    dag
}

fn apply_boundary_slack_alignment(
    ranking_graph: &SceneGraph,
    ranks: &mut [usize],
    border: &BorderProjection,
) {
    let max_rk = ranks.iter().copied().max().unwrap_or(0);
    if max_rk == 0 {
        return;
    }
    let n = ranks.len();
    let mut in_deg = vec![0usize; n];
    let mut out_deg = vec![0usize; n];
    for e in &ranking_graph.edges {
        let (Some(u), Some(v)) = (
            ranking_graph.index(&e.source.node),
            ranking_graph.index(&e.target.node),
        ) else {
            continue;
        };
        if u != v {
            out_deg[u] += 1;
            in_deg[v] += 1;
        }
    }
    let mut has_w = vec![false; n];
    let mut has_e = vec![false; n];
    for a in &border.anchors {
        if a.unit_pos < n {
            match a.side {
                Side::W => has_w[a.unit_pos] = true,
                Side::E => has_e[a.unit_pos] = true,
                _ => {}
            }
        }
    }
    for i in 0..n {
        if out_deg[i] == 0 && has_e[i] && !has_w[i] && ranks[i] < max_rk {
            ranks[i] = max_rk;
        } else if in_deg[i] == 0 && has_w[i] && !has_e[i] && ranks[i] > 0 {
            ranks[i] = 0;
        }
    }
}

fn group(
    scene: &SceneGraph,
    rects: &mut [Rect],
    o: &LayoutOptions,
    index: &ScopeIndex,
    owner_idx: Option<usize>,
    macro_flow: &MacroFlow,
    spacing: f64,
) {
    let units = &index.data[owner_idx.unwrap_or(scene.nodes.len())].children;
    let edges = index.edges(scene, owner_idx);
    let graph = project(scene, units, &edges);
    let mut bottom = 0.;
    let mut parts = split_projection(graph);
    if parts.len() > 1 {
        let mut sizes: Vec<_> = units.iter().map(|&i| index.subtree(i).len()).collect();
        // Components are disjoint. Cache each total in its first slot.
        for (part, _) in &parts {
            sizes[part[0]] = part.iter().map(|&i| sizes[i]).sum();
        }
        parts.stable_sort_by_key(|(part, _)| std::cmp::Reverse(sizes[part[0]]));
    }
    // Couple a root component to the first earlier component which
    // shares a row with it. Store one index instead of all member pairs.
    let mut same_row: Vec<_> = (0..parts.len()).collect();
    if owner_idx.is_none() && parts.len() > 1 && !scene.relations.is_empty() {
        let mut part_of = vec![0; scene.nodes.len()];
        for (i, (part, _)) in parts.iter().enumerate() {
            for &u in part {
                for &j in index.subtree(units[u]) {
                    part_of[j] = i;
                }
            }
        }
        for rel in &scene.relations {
            if rel.axis == Axis::Row {
                let row = rel
                    .members
                    .iter()
                    .filter_map(|m| scene.index(m).map(|i| part_of[i]));
                if let Some(first) = row.clone().min() {
                    for i in row {
                        same_row[i] = same_row[i].min(first);
                    }
                }
            }
        }
    }
    let mut tops = vec![0.; parts.len()];
    let mut right = f64::NEG_INFINITY;
    for (number, (part, local)) in parts.into_iter().enumerate() {
        let part_units: Vec<usize> = part.iter().map(|&i| units[i]).collect();
        let incident;
        let part_edges = if part.len() == units.len() {
            &edges
        } else {
            incident = index.incident(&part_units);
            &incident
        };
        let border = project_border_info(
            scene,
            part_edges,
            &part_units,
            rects,
            owner_idx,
            macro_flow,
            o,
        );
        let mut boxes: Vec<_> = part.iter().map(|&i| rects[units[i]]).collect();
        let has_containers = part_units.iter().any(|&u| scene.nodes[u].container);
        let ranking_graph = ranking_graph(&local, &border.external, has_containers);
        let mut ranks = crate::topology::coffman_graham(&ranking_graph, part.len().max(2));
        apply_boundary_slack_alignment(&ranking_graph, &mut ranks, &border);
        let mut forster_constraints =
            build_forster_constraints(scene, units, &part, &ranks, rects, o);
        for (i, &unit) in part_units.iter().enumerate() {
            if let Some((other, _)) = macro_flow.units[unit].zone_reverse
                && unit < other
                && let Some(j) = part_units.iter().position(|&v| v == other)
                && ranks[i] == ranks[j]
            {
                forster_constraints.push((i, j));
            }
        }
        let order_in_rank = run_forster_sweeps(&local, &ranks, &border, &forster_constraints);

        let levels = order_in_rank.len();
        let mut widths = vec![0f64; levels];
        let mut rank_has_container = vec![false; levels];
        let mut column_ranks = vec![false; levels];
        let mut zone_ranks = vec![false; levels];
        for (i, r) in boxes.iter().enumerate() {
            let rank = ranks[i];
            widths[rank] = widths[rank].max(r.w);
            rank_has_container[rank] |= scene.nodes[part_units[i]].container;
            column_ranks[rank] |= macro_flow.units[part_units[i]].column.is_some();
            zone_ranks[rank] |= macro_flow.units[part_units[i]].zone_reverse.is_some();
        }
        let links: Vec<_> = local
            .edges
            .iter()
            .map(|e| {
                let (u, v) = (
                    local.node_index[&e.source.node],
                    local.node_index[&e.target.node],
                );
                if ranks[u] <= ranks[v] { (u, v) } else { (v, u) }
            })
            .collect();
        // Count each unordered bundle once. Reversing an edge does not
        // change the channel pitch or the preferred neighbor of a column.
        let mut pairs: Vec<_> = links.iter().map(|&(a, b)| (a.min(b), a.max(b))).collect();
        pairs.stable_sort_by_key(|&p| p);
        let mut has_parallel_or_loop = false;
        let mut preferred = vec![(0, None); boxes.len()];
        for bundle in pairs.chunk_by(|a, b| a == b) {
            let (u, v) = bundle[0];
            has_parallel_or_loop |= u == v || bundle.len() > 1;
            if bundle.len() < 2 || ranks[u].abs_diff(ranks[v]) != 1 {
                continue;
            }
            for (i, peer) in [(u, v), (v, u)] {
                let (count, best) = &mut preferred[i];
                if bundle.len() > *count {
                    *count = bundle.len();
                    *best = Some(peer);
                } else if bundle.len() == *count {
                    *best = None;
                }
            }
        }
        let mut caption_width = 0f64;
        let mut caption_height = 0f64;
        // Measure each caption once. Adjacent edges determine their own
        // corridor, using longer spans only where no adjacent edge exists.
        let mut required = vec![(0f64, 0f64); levels];
        for (&(ei, _, _), &(u, v)) in border.internal.iter().zip(&links) {
            let e = &scene.edges[ei];
            let text = crate::labels::connection_text(scene, e);
            // Keep a recognizable dashed segment on each side of a
            // contracted path, even when the label sits on the shaft.
            let w = crate::labels::text_width(&text)
                + if e.attrs.contains_key("summary") {
                    3. * o.stub
                } else {
                    0.
                };
            caption_width = caption_width.max(w);
            caption_height = caption_height.max(crate::labels::text_height(&text));
            let (a, b) = (ranks[u], ranks[v]);
            if a == b {
                continue;
            }
            if b == a + 1 {
                let inset = if rank_has_container[a]
                    && rank_has_container[b]
                    && scene.flows.iter().any(|f| f.edges.contains(&e.id))
                {
                    // Opaque flow badges can span both group walls. Use
                    // the padded interiors, retaining the six additional
                    // pixels of node clearance on each side of the badge.
                    2. * (o.container_padding - 6.).max(0.)
                } else if rank_has_container[a] != rank_has_container[b]
                    && scene.flows.iter().any(|f| f.edges.contains(&e.id))
                {
                    // With only one wall, leave room for the whole badge
                    // outside it, including both ends of its painted box.
                    -24.
                } else if !rank_has_container[a] && !rank_has_container[b] && !has_parallel_or_loop
                {
                    (widths[a] - boxes[u].w).max(0.) / 2. + (widths[b] - boxes[v].w).max(0.) / 2.
                } else {
                    0.
                };
                required[a].0 = required[a].0.max((w - inset).max(1.));
            } else {
                for (_, span) in &mut required[a..b] {
                    *span = span.max(w);
                }
            }
        }
        let mut xs = vec![0.; levels];
        let mut x = 0.;
        // A busy fork needs room between sibling rows for the
        // straight-through lanes and a caption on each side.
        // Keep individual transfers here even when a bundled boundary
        // anchor gives them the same ordering preference.
        let busy = !has_containers
            && levels >= 2
            && border.external.iter().map(|&(a, b)| a + b).sum::<i32>() > part.len() as i32
            && part_units.iter().all(|&i| scene.nodes[i].ports.is_empty());
        let open = busy && macro_flow.packing == Packing::Open;
        let mut y_gap = caption_height + 40.;
        if open {
            y_gap *= 2.;
        }
        if busy {
            y_gap += 2. * (o.stub + o.margin) + o.lane_spacing;
        }
        let y_gap = y_gap * spacing;
        for (rank, &width) in widths.iter().enumerate() {
            if rank > 0 {
                let pr = rank - 1;
                let last_width = widths[pr];
                let left_c = rank_has_container[pr];
                let right_c = rank_has_container[rank];
                let (direct, span) = required[pr];
                let span_w = if direct > 0. { direct } else { span };
                let pair_gap = if !left_c && !right_c {
                    if has_parallel_or_loop {
                        (span_w + 2. * o.stub + 20.).max(80.) * spacing
                    } else if owner_idx.is_some_and(|i| macro_flow.units[i].feedback.is_some()) {
                        // Reciprocal links between stacked peers have to
                        // turn between the interior caption and a stub.
                        (span_w + 2. * o.stub + 2. * o.margin).max(56.) * spacing
                    } else {
                        ((span_w + 20.).max(56.) + if open { o.stub } else { 0. }) * spacing
                    }
                } else {
                    // Captions need an uninterrupted band between the
                    // walls. Interior padding is for the crossing shaft,
                    // and cannot count toward the exterior text width.
                    if column_ranks[pr] && column_ranks[rank] {
                        (span_w + 2. * o.stub + 4. * o.margin).max(64.) * spacing
                    } else {
                        let min_gap = if left_c && right_c { 42. } else { 58. };
                        (span_w + 2. * o.margin + 4.).max(min_gap) * spacing
                    }
                };
                // Leave room for the curved end of the contour and
                // the title between the two vertical runs.
                let pair_gap = if zone_ranks[pr] || zone_ranks[rank] {
                    pair_gap.max(7. * o.stub * spacing)
                } else {
                    pair_gap
                };
                x += (last_width + width) / 2. + pair_gap;
            } else {
                x += width / 2.;
            }
            xs[rank] = x;
        }
        let mut rows = vec![0f64; levels];
        let mut max_col_h = 0f64;
        for (rk, rank_order) in order_in_rank.iter().enumerate() {
            let mut y = 0.;
            for &i in rank_order {
                boxes[i].x = xs[rk];
                let extra = top_extra(&scene.nodes[part_units[i]]);
                boxes[i].y = y + extra + boxes[i].h / 2.;
                y += extra + boxes[i].h + y_gap;
            }
            rows[rk] = (y - y_gap).max(0.);
            max_col_h = max_col_h.max(rows[rk]);
        }
        for (i, r) in boxes.iter_mut().enumerate() {
            r.y += (max_col_h - rows[ranks[i]]) / 2.;
        }
        for (i, (_, best)) in preferred.into_iter().enumerate() {
            if order_in_rank[ranks[i]].len() == 1
                && let Some(peer) = best
            {
                boxes[i].y = boxes[peer].y;
            }
        }
        let mut component_gap = 36. * spacing;
        // Short-chain and wide-DAG orientation applies to leaf bodies inside root containers.
        if part.iter().all(|&unit| !scene.nodes[units[unit]].container) {
            crate::topology::readable_concept(&local, &mut boxes, o, true);
            let root_count = index.data[scene.nodes.len()].children.len();
            let owner_id = scene.nodes[units[part[0]]]
                .parent
                .as_deref()
                .filter(|p| scene.node(p).is_some_and(|owner| owner.parent.is_none()));
            let is_dag = ranking_graph.edges.len() == local.edges.len();
            let cur_bounds = boxes
                .iter()
                .copied()
                .reduce(Rect::union)
                .unwrap_or_default();
            let is_leaf_bridge_topology = root_count == 3 && {
                let root_containers = scene
                    .nodes
                    .iter()
                    .filter(|n| n.parent.is_none() && n.container)
                    .count();
                let root_leaves: Vec<&str> = scene
                    .nodes
                    .iter()
                    .filter(|n| n.parent.is_none() && !n.container)
                    .map(|n| n.id.as_str())
                    .collect();
                root_containers == 2
                    && root_leaves.len() == 1
                    && scene.edges.iter().any(|e| e.target.node == root_leaves[0])
                    && scene.edges.iter().any(|e| e.source.node == root_leaves[0])
            };
            // Avoid multiplying the entire inner pipeline width across
            // successive regions. Score columns using the measured nodes.
            let column = owner_idx.and_then(|i| macro_flow.units[i].column);
            // A caption too wide for either side of the column will sit
            // on the line. Leave a visible shaft beyond its background
            // on both sides, including the arrowhead at the bottom.
            let hgap = 36. * spacing;
            let row_width = |boxes: &[Rect], row: &[usize]| {
                row.iter().map(|&i| boxes[i].w).sum::<f64>()
                    + hgap * row.len().saturating_sub(1) as f64
            };
            // With a split or join the widest row can span several nodes.
            // A caption beside a single central shaft can use all that space.
            let span = order_in_rank
                .iter()
                .map(|row| row_width(&boxes, row))
                .fold(0., f64::max);
            let half = span / 2. + o.container_padding;
            let needs_inline =
                caption_width + 2. * crate::labels::CAPTION_PADDING + o.margin + 6. > half;
            let reserve = if needs_inline { 40. } else { 28. };
            let vertical_pitch = (caption_height + reserve).max(52.) * spacing;
            let stack_extent =
                boxes.iter().map(|r| r.h).sum::<f64>() + (part.len() - 1) as f64 * vertical_pitch;
            let free_pipeline = is_dag
                && widths.len() == part.len()
                && part.len() >= 2
                && local.edges.len() + 1 == part.len()
                && forster_constraints.is_empty()
                && part_units.iter().all(|&i| scene.nodes[i].ports.is_empty())
                && part_edges.iter().all(|&ei| {
                    let e = &scene.edges[ei];
                    [&e.source, &e.target].iter().all(|ep| {
                        !local.node_index.contains_key(&ep.node)
                            || matches!(ep.constraint, PortConstraint::Free)
                    })
                });
            // Folding a short relay with two branches on the same
            // boundary closes the through lane between those branches.
            let same_side = part.len() == 2
                && units.len() == 2
                && border.anchors.len() >= 2
                && border
                    .anchors
                    .iter()
                    .all(|a| a.side == border.anchors[0].side);
            let make_column = o.explore_candidates
                && !same_side
                && free_pipeline
                && column.is_some_and(|(_, count)| {
                    cur_bounds.w * count as f64 / o.target_aspect_ratio
                        > stack_extent + 2. * o.container_padding
                });
            let zone_reverse = owner_idx
                .filter(|_| free_pipeline && part.len() == units.len())
                .and_then(|i| {
                    macro_flow.units[i]
                        .zone_reverse
                        .map(|(_, reversed)| reversed)
                });
            let should_stack_ranks = owner_id.is_some()
                && is_dag
                && (make_column
                    || zone_reverse.is_some()
                    || (widths.len() >= 3 && cur_bounds.w > 760.)
                    || (is_leaf_bridge_topology && widths.len() >= 2 && cur_bounds.w > 360.)
                    || (root_count >= 4
                        && (3..=4).contains(&part.len())
                        && local.edges.len() + 1 == part.len()
                        && cur_bounds.w > 560.));
            let ns_ports = border
                .anchors
                .iter()
                .filter(|a| matches!(a.side, Side::N | Side::S))
                .count();
            let ew_ports = border
                .anchors
                .iter()
                .filter(|a| matches!(a.side, Side::E | Side::W))
                .count();
            let n_in_s_out = border
                .anchors
                .iter()
                .filter(|a| (!a.outgoing && a.side == Side::N) || (a.outgoing && a.side == Side::S))
                .count();
            let s_in_n_out = border
                .anchors
                .iter()
                .filter(|a| (!a.outgoing && a.side == Side::S) || (a.outgoing && a.side == Side::N))
                .count();
            let has_n = border.anchors.iter().any(|a| a.side == Side::N);
            let has_s = border.anchors.iter().any(|a| a.side == Side::S);
            let has_in_n_out_s = border
                .anchors
                .iter()
                .any(|a| !a.outgoing && a.side == Side::N)
                && border
                    .anchors
                    .iter()
                    .any(|a| a.outgoing && a.side == Side::S);
            let has_in_s_out_n = border
                .anchors
                .iter()
                .any(|a| !a.outgoing && a.side == Side::S)
                && border
                    .anchors
                    .iter()
                    .any(|a| a.outgoing && a.side == Side::N);
            let explicit_ns_ports = border
                .anchors
                .iter()
                .filter(|a| matches!(a.side, Side::N | Side::S) && a.explicit_side)
                .count();
            let port_prefers_tb = owner_idx.is_some()
                && o.explore_candidates
                && widths.len() >= 2
                && ns_ports > ew_ports
                && ((has_in_n_out_s || has_in_s_out_n)
                    || (has_n && has_s && ew_ports == 0)
                    || (explicit_ns_ports > 0 && ew_ports == 0))
                && forster_constraints.is_empty()
                && !owner_idx.is_some_and(|oi| has_node_annotation(scene, oi, o, &["flow"]));
            if (owner_id.is_some() && should_stack_ranks) || port_prefers_tb {
                // If this container only transmits out of its final rank into a non-container
                // bridge between root platforms, place that exit rank at the top so the dish/port
                // faces the upper bridge directly without crossing internal stages.
                let max_rk = levels - 1;
                let mut ext_in_any = false;
                let mut ext_out_max_only = false;
                if root_count == 3
                    && let Some(oid) = owner_id
                {
                    for &ei in &edges {
                        let e = &scene.edges[ei];
                        let s_in = has_ancestor(scene, &e.source.node, oid);
                        let t_in = has_ancestor(scene, &e.target.node, oid);
                        if !s_in && t_in {
                            ext_in_any = true;
                        } else if s_in
                            && !t_in
                            && let Some(u) = local.index(&e.source.node)
                        {
                            let bridge_target = scene
                                .node(&e.target.node)
                                .is_some_and(|tn| tn.parent.is_none() && !tn.container);
                            if ranks[u] == max_rk && bridge_target {
                                ext_out_max_only = true;
                            } else {
                                ext_in_any = true;
                            }
                        }
                    }
                }
                let reverse_tb = (ext_out_max_only && !ext_in_any)
                    || (make_column && column.is_some_and(|(col, _)| col % 2 == 1))
                    || (port_prefers_tb && s_in_n_out > n_in_s_out);
                let reverse_tb = zone_reverse.unwrap_or(
                    reverse_tb
                        ^ (macro_flow.packing == Packing::Reverse
                            && free_pipeline
                            && units.len() > part.len()
                            && !port_prefers_tb),
                );
                let vgap = vertical_pitch
                    + if zone_reverse.is_some() {
                        o.stub * spacing
                    } else {
                        0.
                    };
                if free_pipeline {
                    // A disconnected component should read as a new group.
                    component_gap = vgap + o.stub * spacing;
                }
                let mut cursor_y = 0.;
                for i in 0..levels {
                    let row_nodes = &order_in_rank[if reverse_tb { levels - 1 - i } else { i }];
                    let row_extra = row_nodes
                        .iter()
                        .map(|&idx| top_extra(&scene.nodes[units[part[idx]]]))
                        .fold(0., f64::max);
                    let row_h = row_nodes.iter().map(|&idx| boxes[idx].h).fold(0., f64::max);
                    let row_w = row_width(&boxes, row_nodes);
                    let mut cursor_x = -row_w / 2.;
                    for &idx in row_nodes {
                        boxes[idx].x = cursor_x + boxes[idx].w / 2.;
                        boxes[idx].y = cursor_y + row_extra + row_h / 2.;
                        cursor_x += boxes[idx].w + hgap;
                    }
                    cursor_y += row_extra + row_h + vgap;
                }
            }
        }
        // Two regions with reciprocal feedback should read as peer rows,
        // rather than one very long pipeline through both owners.
        let owners: Vec<_> = part
            .iter()
            .enumerate()
            .filter(|(_, unit)| scene.nodes[units[**unit]].container)
            .map(|(at, _)| at)
            .collect();
        let mut folded_owners = false;
        if owners.len() == 2 {
            let (a, b) = (owners[0], owners[1]);
            let forward = local
                .edges
                .iter()
                .any(|e| e.source.node == local.nodes[a].id && e.target.node == local.nodes[b].id);
            let reverse = local
                .edges
                .iter()
                .any(|e| e.source.node == local.nodes[b].id && e.target.node == local.nodes[a].id);
            let prefixes: Vec<_> = (0..part.len()).filter(|i| !owners.contains(i)).collect();
            if forward
                && reverse
                && prefixes.iter().all(|&i| {
                    local
                        .edges
                        .iter()
                        .all(|e| e.target.node != local.nodes[i].id)
                })
            {
                let prefix_width = prefixes.iter().map(|&i| boxes[i].w).fold(0., f64::max);
                let owner_width = boxes[a].w.max(boxes[b].w);
                boxes[a].x = prefix_width + (caption_width + 64.) * spacing + owner_width / 2.;
                boxes[b].x = boxes[a].x;
                boxes[a].y = boxes[a].h / 2.;
                boxes[b].y = boxes[a].h + (caption_height + 64.) * spacing + boxes[b].h / 2.;
                let mid = boxes[b].bottom() / 2.;
                let step = prefixes.iter().map(|&i| boxes[i].h).fold(0., f64::max)
                    + (caption_height + 32.) * spacing;
                for (row, &i) in prefixes.iter().enumerate() {
                    boxes[i].x = prefix_width / 2.;
                    boxes[i].y = mid + (row as f64 - (prefixes.len() - 1) as f64 / 2.) * step;
                }
                folded_owners = true;
            }
        }
        // Fold an overly wide 3-stage root bridge (Platform -> Link -> Platform) into a balanced
        // 2-column arch with the link centered overhead so the diagram fits standard viewports.
        let is_root_group = units
            .first()
            .is_some_and(|&u| scene.nodes[u].parent.is_none());
        if !folded_owners
            && is_root_group
            && !owners.is_empty()
            && ranking_graph.edges.len() == local.edges.len()
            && widths.len() == 3
            && order_in_rank.iter().all(|rank| rank.len() == 1)
        {
            let row_bounds = boxes
                .iter()
                .copied()
                .reduce(Rect::union)
                .unwrap_or_default();
            if row_bounds.w > 980. && row_bounds.w / row_bounds.h.max(1.) > 1.8 {
                let mut seq: Vec<usize> = (0..part.len()).collect();
                seq.stable_sort_by_key(|&i| ranks[i]);
                let (u0, u1, u2) = (seq[0], seq[1], seq[2]);
                if !scene.nodes[units[part[u1]]].container
                    && boxes[u1].h < boxes[u0].h * 0.85
                    && boxes[u1].h < boxes[u2].h * 0.85
                {
                    let center_gap = 72. * spacing;
                    let top_extra_1 = top_extra(&scene.nodes[units[part[u1]]]);
                    boxes[u0].x = boxes[u0].w / 2.;
                    boxes[u2].x = boxes[u0].w + center_gap + boxes[u2].w / 2.;
                    boxes[u1].x = (boxes[u0].right() + boxes[u2].left()) / 2.;
                    boxes[u1].y = top_extra_1 + boxes[u1].h / 2.;
                    let row_top = boxes[u1].bottom() + (caption_height + 36.).max(52.) * spacing;
                    boxes[u0].y =
                        row_top + top_extra(&scene.nodes[units[part[u0]]]) + boxes[u0].h / 2.;
                    boxes[u2].y =
                        row_top + top_extra(&scene.nodes[units[part[u2]]]) + boxes[u2].h / 2.;
                }
            }
        }
        let in_container = units
            .first()
            .is_some_and(|&u| scene.nodes[u].parent.is_some());
        let bounds = boxes
            .iter()
            .enumerate()
            .map(|(at, &r)| with_top_extra(&scene.nodes[units[part[at]]], r))
            .reduce(Rect::union)
            .unwrap();
        let ref_x = if in_container {
            bounds.x
        } else {
            bounds.left()
        };
        let mut base_x_shift = 0.0;
        let mut base_y_top = bottom;
        if same_row[number] != number {
            base_x_shift = right + 96. * spacing;
            base_y_top = tops[same_row[number]];
        }
        let mut pin_shift = (0.0, 0.0);
        if !in_container
            && let Some(p_at) = (0..part.len())
                .find(|&at| {
                    let gi = units[part[at]];
                    has_node_annotation(scene, gi, o, &["pin"])
                })
                .or_else(|| {
                    (0..part.len()).find(|&at| {
                        let gi = units[part[at]];
                        subtree_has_pin_or_lock(scene, index, gi, o)
                    })
                })
        {
            let gi = units[part[p_at]];
            let orig_r = rects[gi];
            let (pin_x, pin_y) = pinned_grid_pos(scene, gi, o).unwrap_or((orig_r.x, orig_r.y));
            let placed_x = boxes[p_at].x - ref_x + base_x_shift;
            let placed_y = boxes[p_at].y - bounds.top() + base_y_top;
            pin_shift = (pin_x - placed_x, pin_y - placed_y);
        }
        let mut placed_box: Option<Rect> = None;
        for (at, &unit) in part.iter().enumerate() {
            let i = units[unit];
            if !in_container && subtree_has_pin_or_lock(scene, index, i, o) {
                continue;
            }
            let dx = boxes[at].x - ref_x + base_x_shift + pin_shift.0 - rects[i].x;
            let dy = boxes[at].y - bounds.top() + base_y_top + pin_shift.1 - rects[i].y;
            translate_subtree(index, rects, i, dx, dy);
            rects[i].w = boxes[at].w;
            rects[i].h = boxes[at].h;
            let cur_r = with_top_extra(&scene.nodes[i], rects[i]);
            placed_box = Some(match placed_box {
                Some(b) => b.union(cur_r),
                None => cur_r,
            });
        }
        let part_rect =
            placed_box.unwrap_or(Rect::new(base_x_shift, base_y_top, bounds.w, bounds.h));
        tops[number] = part_rect.top();
        right = right.max(part_rect.right());
        bottom = bottom.max(
            part_rect.bottom()
                + if in_container {
                    component_gap
                } else {
                    96. * spacing
                },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Node, SceneGraph, SourceOrigin};

    fn test_node(id: &str, parent: Option<&str>, container: bool) -> Node {
        Node {
            id: id.into(),
            label: id.into(),
            parent: parent.map(str::to_owned),
            shape: "rect".into(),
            container,
            ports: Default::default(),
            attrs: Default::default(),
            annotations: Vec::new(),
            origin: SourceOrigin::default(),
            declaration_index: 0,
            explicit: true,
        }
    }

    #[test]
    fn containers_postorder_puts_children_before_parents_for_any_decl_order() {
        let mut scene = SceneGraph::default();
        // Child declared before parent, and deeper grandchild declared first.
        scene.nodes.push(test_node("p.c.gc", Some("p.c"), true)); // idx 0 (depth 2)
        scene.nodes.push(test_node("p", None, true)); // idx 1 (depth 0)
        scene.nodes.push(test_node("p.c", Some("p"), true)); // idx 2 (depth 1)
        scene.nodes.push(test_node("other", None, true)); // idx 3 (depth 0)
        scene.nodes.push(test_node("leaf", None, false));
        assert_eq!(containers_postorder(&scene), vec![0, 2, 1, 3]);
    }

    #[test]
    fn non_conflicting_annotations_and_single_pin_still_pack() {
        let src = "client -> prod.api: req @label(slot: above)\nprod {\n  api -> worker\n}\nclient @pin(grid: 0, 0)\n";
        let d = crate::compile(src).expect("should compile");
        let opts = LayoutOptions::default();
        assert!(!should_skip_owner_pack(
            &d.scene,
            &ScopeIndex::new(&d.scene),
            None,
            &opts
        ));
        let prod_idx = d.scene.index("prod").unwrap();
        assert!(!should_skip_owner_pack(
            &d.scene,
            &ScopeIndex::new(&d.scene),
            Some(prod_idx),
            &opts
        ));
        let prod = d.layout.nodes["prod"];
        let api = d.layout.nodes["prod.api"];
        let worker = d.layout.nodes["prod.worker"];
        assert!(
            api.x < worker.x,
            "client->prod.api->worker should pack L->R inside prod"
        );
        assert!(prod.left() <= api.left() && worker.right() <= prod.right());
    }

    #[test]
    fn selective_skip_only_when_cross_container_relation_pins_children() {
        let src = "a {\n  a1 -> a2\n}\nb {\n  b1 -> b2\n}\nalign row [a.a1, a.a2, b.b1]\n";
        let compiled = crate::compile(src).unwrap();
        let scene = compiled.scene;
        let opts = LayoutOptions::default();
        let a_idx = scene.index("a").unwrap();
        let b_idx = scene.index("b").unwrap();
        assert!(should_skip_owner_pack(
            &scene,
            &ScopeIndex::new(&scene),
            Some(a_idx),
            &opts
        ));
        assert!(!should_skip_owner_pack(
            &scene,
            &ScopeIndex::new(&scene),
            Some(b_idx),
            &opts
        ));
    }

    #[test]
    fn scope_index_keeps_parallel_and_cross_boundary_edges_once_in_source_order() {
        let scene = crate::compile(
            "other -> exit\nregion { inner { a -> b; a -> b }; c }\nregion.inner.a -> region.c\nother -> region.inner.b\nexit -> region.c",
        ).unwrap().scene;
        let index = ScopeIndex::new(&scene);
        let inner = scene.index("region.inner").unwrap();
        let outer = scene.index("region").unwrap();
        assert_eq!(index.subtree(outer).len(), 5);
        assert_eq!(index.edges(&scene, Some(inner)), [1, 2, 3, 4]);
        assert_eq!(index.edges(&scene, Some(outer)), [1, 2, 3, 4, 5]);
        assert_eq!(index.edges(&scene, None), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn split_projection_preserves_parallel_edges_and_scene_indices() {
        // Interleave declarations and edges from two groups and a singleton.
        let scene = crate::compile("a\nx\nb\ny\nz\na -> b: first\nx -> y\nb -> a\na -> b: last\n")
            .unwrap()
            .scene;
        let index = ScopeIndex::new(&scene);
        let roots = &index.data[scene.nodes.len()].children;
        let mut parts = split_projection(project(&scene, roots, &index.edges(&scene, None)));
        assert_eq!(parts.len(), 3);
        let (part, local) = &parts[0];
        assert_eq!(part, &[0, 2]);
        assert_eq!(local.index("b"), Some(1));
        assert_eq!(index.incident(part), [0, 2, 3]);
        for (edge, i) in local.edges.iter().zip([0, 2, 3]) {
            assert_eq!(edge.id, scene.edges[i].id);
        }
        assert_eq!(parts[1].0, [1, 3]);
        assert_eq!(parts[1].1.edges.len(), 1);
        assert_eq!(parts.pop().unwrap().0, [4]);
    }

    #[test]
    fn a_free_border_link_does_not_mask_an_explicit_peer() {
        for links in [
            "west.a -> east.c\nwest.a.E -> east.d",
            "west.a.E -> east.d\nwest.a -> east.c",
        ] {
            let scene = crate::compile(&format!("west {{ a }}\neast {{ c -> d }}\n{links}\n"))
                .unwrap()
                .scene;
            let index = ScopeIndex::new(&scene);
            let flow = compute_macro_flow(&scene, &index, &containers_postorder(&scene));
            let owner = scene.index("west").unwrap();
            let mut rects = vec![Rect::new(0., 0., 100., 50.); scene.nodes.len()];
            rects[scene.index("east.d").unwrap()].y = 120.;
            let border = project_border_info(
                &scene,
                &index.edges(&scene, Some(owner)),
                &index.data[owner].children,
                &rects,
                Some(owner),
                &flow,
                &LayoutOptions::default(),
            );
            assert_eq!(border.external, [(0, 2)]);
            assert_eq!(border.anchors.len(), 1);
            assert_eq!(border.anchors[0].side, Side::E);
            assert!(border.anchors[0].explicit_side);
            assert!((border.anchors[0].hint_pos - 0.7).abs() < 1e-6);
        }
    }

    #[test]
    fn project_border_anchors_preserve_cross_boundary_directions() {
        let src = "west {\n  ingress -> queue\n}\neast {\n  worker -> store\n}\nwest.queue -> east.worker\n";
        let compiled = crate::compile(src).unwrap();
        let scene = compiled.scene;
        let opts = LayoutOptions::default();
        let owners = containers_postorder(&scene);
        let index = ScopeIndex::new(&scene);
        let macro_flow = compute_macro_flow(&scene, &index, &owners);
        let rects = vec![Rect::new(0., 0., 100., 50.); scene.nodes.len()];

        let west_idx = scene.index("west").unwrap();
        let west_children: Vec<usize> = scene
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.parent.as_deref() == Some("west"))
            .map(|(i, _)| i)
            .collect();
        let west_border = project_border_info(
            &scene,
            &index.edges(&scene, Some(west_idx)),
            &west_children,
            &rects,
            Some(west_idx),
            &macro_flow,
            &opts,
        );
        assert_eq!(west_border.anchors.len(), 1);
        assert_eq!(west_border.anchors[0].side, Side::E);
        assert!(west_border.anchors[0].outgoing);

        let east_idx = scene.index("east").unwrap();
        let east_children: Vec<usize> = scene
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.parent.as_deref() == Some("east"))
            .map(|(i, _)| i)
            .collect();
        let east_border = project_border_info(
            &scene,
            &index.edges(&scene, Some(east_idx)),
            &east_children,
            &rects,
            Some(east_idx),
            &macro_flow,
            &opts,
        );
        assert_eq!(east_border.anchors.len(), 1);
        assert_eq!(east_border.anchors[0].side, Side::W);
        assert!(!east_border.anchors[0].outgoing);
    }

    #[test]
    fn every_four_node_dag_preserves_its_precedences() {
        // Every DAG has some topological order. Try all 24 and all 64
        // subsets of the forward edges in each order, including shortcuts.
        for a in 0..4 {
            for b in 0..4 {
                for c in 0..4 {
                    if a == b || a == c || b == c {
                        continue;
                    }
                    let d = 6 - a - b - c;
                    let possible = [(a, b), (a, c), (a, d), (b, c), (b, d), (c, d)];
                    for mask in 0..64 {
                        let edges: Vec<_> = possible
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| mask & (1 << i) != 0)
                            .map(|(_, &edge)| edge)
                            .collect();
                        for weights in [
                            [(0.5, 1); 4],
                            [(1., 1), (0., 2), (0.75, 1), (0.25, 3)],
                            [(1e-12, 1), (0., 1), (-1e-12, 2), (0., 2)],
                        ] {
                            let order = forster_constrained_order(&[0, 1, 2, 3], &weights, &edges);
                            let mut position = [usize::MAX; 4];
                            for (i, &u) in order.iter().enumerate() {
                                position[u] = i;
                            }
                            assert!(!position.contains(&usize::MAX));
                            for &(u, v) in &edges {
                                assert!(position[u] < position[v], "{edges:?} gave {order:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn adjacent_exchange_matches_full_inversion_count() {
        fn count(order: &[usize], lanes: &[Vec<f64>]) -> usize {
            let mut total = 0;
            for (i, &a) in order.iter().enumerate() {
                for &b in &order[i + 1..] {
                    for &first in &lanes[a] {
                        total += lanes[b]
                            .iter()
                            .filter(|&&other| other + 1e-6 < first)
                            .count();
                    }
                }
            }
            total
        }
        let mut seed = 145_u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        for _ in 0..256 {
            let mut order = [0, 1, 2, 3, 4];
            let lanes: Vec<Vec<_>> = order
                .iter()
                .map(|_| {
                    (0..next() % 7)
                        .map(|_| (next() % 9) as f64 + (next() % 3) as f64 * 1e-6)
                        .collect()
                })
                .collect();
            for i in 0..order.len() - 1 {
                let before = count(&order, &lanes);
                let changes = exchange_improves(&lanes[order[i]], &lanes[order[i + 1]]);
                order.swap(i, i + 1);
                assert_eq!(changes, count(&order, &lanes) < before);
            }
        }
    }

    #[test]
    fn merging_a_shortcut_cannot_skip_a_required_middle_node() {
        let nodes = [0, 1, 2];
        let barycenters = [(1., 1), (0., 1), (0.5, 1)];
        let ordered = forster_constrained_order(&nodes, &barycenters, &[(0, 1), (0, 2), (2, 1)]);
        assert_eq!(ordered, [0, 2, 1]);
    }

    #[test]
    fn forster_constrained_order_respects_precedence_and_minimizes_crossings() {
        // Nodes 0, 1, 2 in rank; unconstrained barycenters say [0: 0.9, 1: 0.2, 2: 0.8].
        // With constraint (0 < 1), 0 & 1 merge with weighted bary (0.9 + 0.2)/2 = 0.55 < 0.8,
        // so final order must keep 0 before 1, then 2 => [0, 1, 2].
        let nodes = vec![0usize, 1, 2];
        let barycenters = [(0.9, 1), (0.2, 1), (0.8, 1)];
        let ordered = forster_constrained_order(&nodes, &barycenters, &[(0, 1)]);
        assert_eq!(ordered, vec![0, 1, 2]);
        let pos_0 = ordered.iter().position(|&x| x == 0).unwrap();
        let pos_1 = ordered.iter().position(|&x| x == 1).unwrap();
        assert!(pos_0 < pos_1);
    }

    #[test]
    fn container_transposes_to_tb_when_ns_border_ports_predominate() {
        let src = "top\nbot\nbox_c {\n  s1 -> s2 -> s3\n}\ntop -> box_c.s1.N\nbox_c.s3.S -> bot\n";
        let compiled = crate::compile(src).unwrap();
        let scene = compiled.scene;
        let mut rects: Vec<Rect> = scene
            .nodes
            .iter()
            .map(|_| Rect::new(0., 0., 110., 48.))
            .collect();
        let opts_explore = LayoutOptions {
            explore_candidates: true,
            ..LayoutOptions::default()
        };
        pack(&scene, &mut rects, &opts_explore, 1.0, Packing::Normal);
        let s1 = rects[scene.index("box_c.s1").unwrap()];
        let s2 = rects[scene.index("box_c.s2").unwrap()];
        let s3 = rects[scene.index("box_c.s3").unwrap()];
        assert!(
            s1.y < s2.y && s2.y < s3.y && (s1.x - s2.x).abs() < 1e-3,
            "N/S border ports with explore_candidates should orient internal pipeline TB"
        );
    }
}
