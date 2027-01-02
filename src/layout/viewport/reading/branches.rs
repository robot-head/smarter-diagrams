//! Preserve a vertical continuation. Short alternatives can share rows
//! or occupy a bank on either side of a branch point.
use super::*;
use Side::{E, N, S, W};

type Link = (usize, usize);
struct Graph {
    links: Vec<Link>,
    near: Vec<Vec<Link>>,
    boxes: Vec<Rect>,
    text: Vec<Rect>,
    style: Typography,
}

pub(super) fn pack(search: &mut Search) {
    let scene = search.scene;
    let n = scene.nodes.len();
    let Ok(sizes) = intrinsic_sizes(scene, search.o) else {
        return;
    };
    let style = Typography {
        wrap: CaptionWrap::Compact,
        ..Default::default()
    };
    let mut g = Graph {
        links: vec![],
        near: vec![vec![]; n],
        boxes: vec![],
        text: vec![],
        style,
    };
    for (node, size) in scene.nodes.iter().zip(sizes) {
        let mut r = Rect::new(0., 0., size.x, size.y);
        r.w = spacing::fitted(node, r);
        g.boxes.push(r);
    }
    let mut parallel = false;
    for (i, e) in scene.edges.iter().enumerate() {
        let a = scene.index(&e.source.node).unwrap();
        let b = scene.index(&e.target.node).unwrap();
        if a == b {
            return;
        }
        parallel |= g.near[a].iter().any(|&(k, _)| k == b);
        g.near[a].push((b, i));
        g.near[b].push((a, i));
        g.links.push((a, b));
        let label = g.style.connection_text(scene, e);
        let extent = if label.is_empty() {
            Rect::default()
        } else {
            Rect::new(
                0.,
                0.,
                labels::text_width(&label) + 16.,
                labels::text_height(&label),
            )
        };
        g.text.push(extent);
    }
    let old = |i: usize| search.base.layout.nodes[&scene.nodes[i].id];
    for peers in &mut g.near {
        peers.stable_sort_by(|&(a, _), &(b, _)| {
            old(a)
                .y
                .total_cmp(&old(b).y)
                .then_with(|| old(a).x.total_cmp(&old(b).x))
        });
    }
    if parallel {
        g.bundles(search);
        return;
    }
    if let Some(parts) = stages::decompose(scene)
        && parts.iter().any(|p| p.arms.len() == 2)
        && parts.iter().all(|p| p.arms.len() <= 2)
    {
        g.forks(search, &parts);
        return;
    }
    g.hubs(search);
    if search.left > 0 && g.links.len() >= n {
        g.tiers(search);
    }
    if search.o.width_limited(search.base.frame)
        && g.near.iter().all(|v| v.len() <= 6)
        && let Some(tree) = Tree::new(&g, false).or_else(|| Tree::new(&g, true))
    {
        tree.draw(search, &g);
    }
}

impl Graph {
    // Parallel pairs need a common row with one rail on either side
    // of its center. The two outside half-planes belong to their words.
    fn bundles(&self, s: &mut Search) {
        let Some(hub) = self.near.iter().position(|v| v.len() == self.links.len()) else {
            return;
        };
        let mut rows = Vec::new();
        for &(k, _) in &self.near[hub] {
            if self.near[k].len() > 2 {
                return;
            }
            if rows.last() != Some(&k) {
                rows.push(k);
            }
        }
        if rows.len() + 1 != self.boxes.len() {
            return;
        }
        let mut hints = vec![None; self.links.len()];
        let mut tracks = vec![0.; self.links.len()];
        for (pad, gap) in [(18., 16.), (6., 24.), (24., 28.), (40., 34.)] {
            if s.left == 0 {
                return;
            }
            let mut boxes = self.boxes.clone();
            let mut y = 0_f64;
            let mut reach = 0_f64;
            for &k in &rows {
                let r = &mut boxes[k];
                let mut half_height = 0.5 * r.h;
                let twin = self.near[k].len() == 2;
                let half = s.o.port_spacing * 0.5 + 2.;
                for (i, &(_, e)) in self.near[k].iter().enumerate() {
                    let offset = if twin {
                        if i == 0 { -half } else { half }
                    } else {
                        0.
                    };
                    if twin {
                        half_height = half_height.max(self.text[e].h + half + 8.);
                    }
                    reach = reach.max(r.w * 0.5 + (self.text[e].w + pad).max(s.o.stub * 2. + 20.));
                    hints[e] = Some(if self.links[e].0 == hub {
                        (E, W)
                    } else {
                        (W, E)
                    });
                    tracks[e] = offset;
                }
                y += half_height;
                r.y = y;
                for &(_, e) in &self.near[k] {
                    tracks[e] += y;
                }
                y += half_height + gap;
            }
            let r = &mut boxes[hub];
            r.h = r.h.max(y - gap - 12.);
            let sloped = matches!(s.scene.nodes[hub].shape.as_str(), "diamond" | "decision");
            r.w = r.w.max(r.h / if sloped { 4.2 } else { 6.5 });
            r.x = -reach - 0.5 * r.w;
            r.y = 0.5 * (y - gap);
            s.left -= 1;
            if let Some(l) = self.align(s, &boxes, &hints, Some(&tracks)) {
                s.label(l, &self.style);
            }
        }
    }

    // Give like answers the same exit side even if the source listed
    // them in different orders. No special vocabulary is required.
    fn forks(&self, s: &mut Search, stages: &[stages::Stage]) {
        for gap in [48_f64, 64., 88.] {
            for side in [W, E] {
                for main in [0, 1] {
                    let mut boxes = self.boxes.clone();
                    let mut hints = vec![Some((S, N)); self.links.len()];
                    let mut y = 0.;
                    for p in stages {
                        let (a, b) = (p.start, p.end);
                        let r = boxes[a];
                        let t = boxes[b];
                        y += r.h * 0.5;
                        if p.arms.len() == 1 {
                            y += gap.max(self.text[p.arms[0].0].h + 18.);
                        } else {
                            let label = |i: usize| &s.scene.edges[p.arms[i].0].label;
                            let through = main ^ usize::from(label(0) > label(1));
                            let (f, g) = p.arms[through];
                            let (u, v) = p.arms[1 - through];
                            let (j, k) = (self.links[f].1, self.links[u].1);
                            let h = boxes[j].h.max(boxes[k].h);
                            y += gap.max(self.text[f].h.max(self.text[u].h) + 18.) + 0.5 * h;
                            boxes[j].y = y;
                            boxes[k].y = y;
                            let extra = self.text[u].w.max(self.text[v].w) * 0.5;
                            boxes[k].x = side.normal().0
                                * (0.5 * (r.w.max(t.w).max(boxes[j].w) + boxes[k].w)
                                    + gap.max(extra + 12.));
                            hints[u] = Some((side, N));
                            hints[v] = Some((S, side));
                            y += h * 0.5 + gap.max(self.text[g].h.max(self.text[v].h) + 18.);
                        }
                        y += t.h * 0.5;
                        boxes[b].y = y;
                    }
                    s.route(boxes, &hints, &self.style);
                }
            }
        }
    }

    // Fold successive split/join stages around their common hub. The
    // second bank returns down the page on the same side. Each row owns
    // both captions, and a direct exit may sit between the two banks.
    fn relay(&self, s: &mut Search, hubs: &[usize]) {
        let Some(&center) = hubs
            .iter()
            .find(|&&j| self.near[j].len() + 3 == self.boxes.len())
        else {
            return;
        };
        let mut groups = [Vec::new(), Vec::new()];
        let mut exit = None;
        let mut hints = vec![None; self.links.len()];
        for &(j, e) in &self.near[center] {
            let from = self.links[e].0 == center;
            let hint = Some(if from { (W, E) } else { (E, W) });
            hints[e] = hint;
            if self.near[j].len() == 1 && exit.is_none() {
                exit = Some(j);
                continue;
            }
            if self.near[j].len() != 2 {
                return;
            }
            let &(k, f) = self.near[j].iter().find(|p| p.0 != center).unwrap();
            if !hubs.contains(&k) || (self.links[f].0 == j) != from {
                return;
            }
            hints[f] = hint;
            groups[usize::from(from)].push((j, k, e, f));
        }
        if groups.iter().any(|g| g.len() < 2) || hints.contains(&None) {
            return;
        }
        for (pad, gap) in [(12., 22.), (24., 24.), (6., 18.), (48., 36.), (40., 20.)] {
            let mut boxes = self.boxes.clone();
            let mut y = 0.;
            let mut reach = 0_f64;
            for (i, group) in groups.iter().enumerate() {
                if i == 1
                    && let Some(k) = exit
                {
                    boxes[k].y = y + 0.5 * boxes[k].h;
                    y += boxes[k].h + gap;
                }
                let start = y;
                let hub = group[0].1;
                let mut edge = 0_f64;
                for &(j, k, e, f) in group {
                    if k != hub {
                        return;
                    }
                    let r = boxes[j];
                    boxes[j].y = y + 0.5 * r.h;
                    y += r.h + gap;
                    let span =
                        |p: usize| 0.5 * r.w + (self.text[p].w + pad).max(2. * s.o.stub + 24.);
                    reach = reach.max(span(e));
                    edge = edge.max(span(f));
                }
                let r = &mut boxes[hub];
                r.x = -edge - 0.5 * r.w;
                r.y = (start + y - gap) * 0.5;
                r.h = r.h.max((y - start - gap - 10.).min(3.75 * r.w));
                if matches!(s.scene.nodes[hub].shape.as_str(), "decision" | "diamond") {
                    r.w = r.w.max(r.h / 2.8);
                    r.x = -edge - 0.5 * r.w;
                }
            }
            let span = y - gap;
            for fraction in [0.72, 0.9, 0.56] {
                if s.left == 0 {
                    return;
                }
                s.left -= 1;
                let r = &mut boxes[center];
                r.h = (span * fraction).max(self.boxes[center].h);
                r.w = self.boxes[center].w.max(
                    if matches!(s.scene.nodes[center].shape.as_str(), "diamond" | "decision") {
                        r.h / 3.5
                    } else {
                        r.h * 0.22
                    },
                );
                r.x = reach + r.w * 0.5;
                r.y = span * 0.5;
                if let Some(l) = self.align(s, &boxes, &hints, None) {
                    s.label(l, &self.style);
                }
            }
        }
    }

    fn hubs(&self, s: &mut Search) {
        let mut hubs = Vec::new();
        for (i, list) in self.near.iter().enumerate() {
            if list.len() >= 3 {
                hubs.push(i);
            }
        }
        if hubs.len() == 3 {
            self.relay(s, &hubs);
        }
        if !(1..=2).contains(&hubs.len()) {
            return;
        }
        let output = |i: usize| {
            self.near[i]
                .iter()
                .filter(|(_, e)| self.links[*e].0 == i)
                .count()
        };
        if hubs.len() == 2 && output(hubs[0]) < output(hubs[1]) {
            hubs.reverse();
        }
        let a = hubs[0];
        let b = *hubs.last().unwrap();
        let mut rows = [vec![], vec![]];
        let mut chain = Vec::new();
        let mut feedback = None;
        let mut tails = [None, None];
        // Match each split arm to the same row at the join, even
        // when only some of those arms have an intermediate step.
        let mut middle = vec![None; self.boxes.len()];
        let mut links = 0;
        if a != b {
            for (j, list) in self.near.iter().enumerate() {
                let Some(&(_, e)) = list.iter().find(|p| p.0 == a) else {
                    continue;
                };
                let next = |j: usize, prev| {
                    let list = &self.near[j];
                    if list.len() != 2 {
                        return None;
                    }
                    list.iter().copied().find(|p| p.0 != prev)
                };
                let Some((k, f)) = next(j, a) else {
                    continue;
                };
                let finish = if k == b {
                    (j, f)
                } else if let Some((dest, g)) = next(k, j)
                    && dest == b
                {
                    links += 1;
                    middle[j] = Some((k, f));
                    middle[k] = Some((j, f));
                    (k, g)
                } else {
                    continue;
                };
                rows[0].push((j, e));
                rows[1].push(finish);
            }
        }
        let paired = rows[0].len() >= 2;
        if paired {
            if rows[0].len() + links + 2 > self.boxes.len() {
                return;
            }
            let leaves = |hub: usize| {
                self.near[hub]
                    .iter()
                    .copied()
                    .filter(|p| self.near[p.0].len() == 1)
            };
            if hubs.iter().any(|&h| leaves(h).count() > 1) {
                // A row can terminate on just one side. Reserve the same
                // height at the opposite face without creating a port.
                for &h in &hubs {
                    for leaf in leaves(h) {
                        rows[0].push(leaf);
                        rows[1].push(leaf);
                    }
                }
            } else {
                for (k, &h) in hubs.iter().enumerate() {
                    tails[k] = leaves(h).next();
                }
            }
            if rows[0].len() + links + 2 + tails.iter().flatten().count() != self.boxes.len() {
                return;
            }
        } else {
            rows = [vec![], vec![]];
            if a != b {
                // Two successive hubs can use the same column of leaves.
                // Follow their connecting chain in flow order.
                if output(a) > output(b) {
                    hubs.reverse();
                }
            }
            let root = hubs[0];
            let mut prev = root;
            // A direct return from the second hub takes the outer
            // face. Leave the central shaft for the multi-step transfer.
            if hubs.len() == 2
                && self.near[root]
                    .iter()
                    .any(|&(j, _)| j != hubs[1] && self.near[j].len() > 1)
            {
                feedback = self.near[root].iter().find(|p| p.0 == hubs[1]).map(|p| p.1);
            }
            let mut next = self.near[root]
                .iter()
                .filter(|p| Some(p.1) != feedback && self.near[p.0].len() > 1);
            if let Some(&(mut j, first)) = next.next() {
                if next.next().is_some() {
                    return;
                }
                let mut e = first;
                loop {
                    chain.push((j, e));
                    if self.near[j].len() != 2 {
                        break;
                    }
                    if chain.len() > self.boxes.len() {
                        return;
                    }
                    let &(k, link) = self.near[j].iter().find(|p| p.0 != prev).unwrap();
                    prev = j;
                    j = k;
                    e = link;
                }
            }
            if a != b && chain.last().map(|p| p.0) != Some(hubs[1]) {
                return;
            }
            for (k, &hub) in hubs.iter().enumerate() {
                for &(j, e) in &self.near[hub] {
                    if self.near[j].len() == 1 {
                        let side = if chain.is_empty() {
                            usize::from(self.links[e].0 == hub)
                        } else {
                            k
                        };
                        rows[side].push((j, e));
                    }
                }
            }
            if 1 + chain.len() + rows[0].len() + rows[1].len() != self.boxes.len() {
                return;
            }
            if chain.is_empty() && (rows[0].is_empty() || rows[1].is_empty()) {
                let mut leaves = std::mem::take(&mut rows[0]);
                leaves.append(&mut rows[1]);
                rows[1] = leaves.split_off(leaves.len() / 2);
                rows[0] = leaves;
            }
        }
        let root = hubs[0];
        let end = *hubs.last().unwrap();
        let stub = 2. * s.o.stub;
        let link_gap = stub + if feedback.is_some() { 52. } else { 20. };
        let spacing = [(0., 22.), (16., 28.), (-10., 18.), (32., 24.)];
        for (index, (pad, dy)) in spacing.into_iter().enumerate() {
            // Leave the single-column profiles a trial at every spacing.
            // A direct return leaves only the two tallest profiles.
            let remaining = spacing.len() - index - 1;
            let reserve = remaining * if feedback.is_some() { 2 } else { 4 };
            for (aspect, full, room) in [
                (3.7, false, false),
                (2.5, false, false),
                (4.1, false, false),
                (4.7, false, false),
                (5.0, true, false),
                (5., true, true),
            ] {
                // A pair of successive hubs can stack their leaves on both
                // sides. Keep the transfer in the middle and reserve space
                // on the right for a direct return between the hubs.
                let split = full && !chain.is_empty() && root != end && s.left > reserve;
                if room && links == 0 && !split {
                    continue;
                }
                if feedback.is_some() && aspect < 4.
                    || full
                        && (!(4..=14).contains(&rows[0].len().max(rows[1].len()))
                            || !chain.is_empty() && !split)
                {
                    continue;
                }
                let dy = if room {
                    dy + 16.
                } else if full {
                    14.
                } else if feedback.is_some() && aspect > 4.5 {
                    10.
                } else {
                    dy
                };
                if s.left == 0 {
                    return;
                }
                let mut hints = vec![None; self.links.len()];
                let mut boxes = self.boxes.clone();
                let mut offset = 0.;
                let mut height = 0_f64;
                for (k, group) in rows.iter().enumerate() {
                    if group.is_empty() {
                        continue;
                    }
                    let hub = if k == 0 { root } else { end };
                    let right = paired && k == 0
                        || !paired && chain.is_empty() && k == 1
                        || !chain.is_empty() && root == end;
                    let dir = if right { 1. } else { -1. };
                    let mut reach: f64 = 0.;
                    let mut y = 0.;
                    for (row, &(j, e)) in group.iter().enumerate() {
                        let r = boxes[j];
                        if paired && self.links[e].0 != hub && self.links[e].1 != hub {
                            y += r.h + dy;
                            continue;
                        }
                        reach = reach.max(r.w * 0.5 + (self.text[e].w + pad).max(stub + 16.));
                        let height = if paired && let Some((neighbor, f)) = middle[j] {
                            let next = boxes[neighbor];
                            let inner =
                                (self.text[f].w + if room { 32. } else { 20. }).max(stub + 20.);
                            let dx = 0.25 * (r.w + next.w) + 0.5 * inner;
                            boxes[j].x = -dir * dx;
                            reach =
                                reach.max(dx + r.w * 0.5 + (self.text[e].w + pad).max(stub + 16.));
                            hints[f] = Some(if (self.links[f].0 == j) == right {
                                (E, W)
                            } else {
                                (W, E)
                            });
                            r.h.max(next.h)
                        } else {
                            r.h
                        };
                        // Pair alternate leaves. With a return, try leaving
                        // the two rows nearest the transfer on the left.
                        let across = split
                            && row % 2 == 1
                            && (feedback.is_none()
                                || room
                                || if k == 0 {
                                    row + 2 < group.len()
                                } else {
                                    row >= 3
                                });
                        if across {
                            let prev = group[row - 1].0;
                            let span = height.max(boxes[prev].h);
                            y += span - boxes[prev].h;
                            boxes[prev].y = y - dy - 0.5 * span;
                            boxes[j].y = boxes[prev].y;
                        } else {
                            boxes[j].y = y + 0.5 * height;
                            y += height + dy;
                        }
                        let right = right || across;
                        if !paired {
                            boxes[j].x = if right { 1. } else { -1. };
                        }
                        hints[e] = Some(if (self.links[e].0 == hub) == right {
                            (E, W)
                        } else {
                            (W, E)
                        });
                    }
                    y -= dy;
                    if root != end {
                        height = 0.;
                    }
                    let proportion =
                        if matches!(s.scene.nodes[hub].shape.as_str(), "decision" | "diamond") {
                            3.5_f64.min(aspect)
                        } else {
                            aspect
                        };
                    height = height
                        .max((y - 10.).min(proportion * boxes[hub].w))
                        .max(2. * s.o.corner + (group.len() - 1) as f64 * s.o.port_spacing);
                    if full || feedback.is_some() && aspect > 4. {
                        height = height.max(y - 16.);
                        let cap = if matches!(
                            s.scene.nodes[hub].shape.as_str(),
                            "diamond" | "decision"
                        ) {
                            if full { 4.2 } else { 3.2 }
                        } else if full {
                            6.5
                        } else {
                            4.
                        };
                        boxes[hub].w = boxes[hub].w.max(height / cap);
                    }
                    boxes[hub].h = boxes[hub].h.max(height);
                    if matches!(s.scene.nodes[hub].shape.as_str(), "decision" | "diamond") && paired
                    {
                        boxes[hub].w = boxes[hub].w.max(height / if full { 4.2 } else { 2.9 });
                    }
                    boxes[hub].y = offset;
                    if paired {
                        boxes[hub].x = -dir * (reach + 0.5 * boxes[hub].w);
                    }
                    for &(j, e) in group {
                        if self.links[e].0 != hub && self.links[e].1 != hub {
                            continue;
                        }
                        boxes[j].y += offset - y * 0.5;
                        if !paired {
                            boxes[j].x *= reach + 0.5 * boxes[hub].w;
                        }
                    }
                    if let Some((j, e)) = tails[k] {
                        boxes[j].x = boxes[hub].x;
                        boxes[j].y = -dir * ((boxes[hub].h + boxes[j].h) * 0.5 + stub + 48.);
                        hints[e] = Some(if (self.links[e].0 == hub) == right {
                            (N, S)
                        } else {
                            (S, N)
                        });
                    }
                    if !chain.is_empty() && root != end && k == 0 && !split {
                        let other = &rows[1];
                        let h = other.iter().map(|p| boxes[p.0].h + dy).sum::<f64>();
                        offset = 0.5 * (h + y) + dy;
                    }
                }
                if let Some(&(_, e)) = chain.first() {
                    let down = self.links[e].0 == root;
                    let sign = if down { 1. } else { -1. };
                    let mut y = 0.5 * boxes[root].h;
                    if root != end {
                        let min_span = chain
                            .iter()
                            .map(|&(j, _)| boxes[j].h + link_gap)
                            .sum::<f64>()
                            + y
                            - 0.5 * boxes[end].h;
                        let shift = offset.max(min_span) - offset;
                        boxes[end].y = offset + shift;
                        for &(j, _) in &rows[1] {
                            boxes[j].y += shift;
                        }
                    }
                    let mut prev = root;
                    for &(j, e) in &chain {
                        y += link_gap + boxes[j].h * 0.5;
                        if j != end {
                            boxes[j].y = sign * y;
                        }
                        hints[e] = Some(if (self.links[e].0 == prev) == down {
                            (S, N)
                        } else {
                            (N, S)
                        });
                        prev = j;
                        y += boxes[j].h * 0.5;
                    }
                }
                if let Some(back) = feedback {
                    hints[back] = Some((E, E));
                }
                s.left -= 1;
                if let Some(l) = self.align(s, &boxes, &hints, None) {
                    s.label(l, &self.style);
                }
            }
        }
    }

    // Two adjacent ranks between a source and a sink. Order the
    // leaves by their parents' barycenters so a shared child lands
    // between its feeds. Let a busy face span its own run of leaves.
    fn tiers(&self, s: &mut Search) {
        let n = self.boxes.len();
        let source = (0..n).find(|&j| self.links.iter().all(|&(_, b)| j != b));
        let sink = (0..n).find(|&j| self.links.iter().all(|&(a, _)| j != a));
        let (Some(start), Some(end)) = (source, sink) else {
            return;
        };
        let mut first: Vec<_> = self.near[start].iter().map(|p| p.0).collect();
        let mut last: Vec<_> = self.near[end].iter().map(|p| p.0).collect();
        if first.contains(&end)
            || !(2..=4).contains(&first.len())
            || first.len() + last.len() + 2 != n
            || first.iter().any(|j| last.contains(j))
            || self.links.iter().any(|&(a, b)| {
                !(a == start && first.contains(&b)
                    || b == end && last.contains(&a)
                    || first.contains(&a) && last.contains(&b))
            })
        {
            return;
        }
        let shared = last.iter().filter(|&&j| self.near[j].len() > 2).count();
        let hints = vec![Some((E, W)); self.links.len()];
        for _ in 0..first.len() {
            let parent = |&j: &usize| {
                let mut mean = 0_f64;
                let mut count = 0_f64;
                for &(k, _) in &self.near[j] {
                    if let Some(place) = first.iter().position(|&p| p == k) {
                        mean += place as f64;
                        count += 1.;
                    }
                }
                mean / count.max(1.)
            };
            last.stable_sort_by(|a, b| parent(a).total_cmp(&parent(b)));
            for pad in [12., -2., 30.] {
                if s.left == 0 {
                    return;
                }
                let mut boxes = self.boxes.clone();
                let mut y = 0.;
                for &j in &last {
                    let r = &mut boxes[j];
                    let edges = self.near[j].len() - 1;
                    if edges > 1 {
                        r.h = r.h.max(80. + 56. * (edges - 2) as f64);
                    }
                    r.y = y + r.h * 0.5;
                    y += r.h + if edges > 1 { 64. } else { 26. };
                }
                let mut tracks = vec![0.; self.links.len()];
                for &j in &last {
                    let mut parents = self.near[j].clone();
                    parents.stable_sort_by_key(|a| first.iter().position(|&k| a.0 == k));
                    for (i, &(k, e)) in parents.iter().enumerate() {
                        tracks[e] = boxes[j].y
                            + if k == end {
                                0.
                            } else {
                                (i as f64 - parents.len() as f64 * 0.5) * 56.
                            };
                    }
                }
                let mut prev = 0_f64;
                for (ix, &j) in first.iter().enumerate() {
                    let mut lo = f64::INFINITY;
                    let mut hi = 0_f64;
                    for &(k, e) in &self.near[j] {
                        if k != start {
                            lo = lo.min(tracks[e]);
                            hi = hi.max(tracks[e]);
                        }
                    }
                    let r = &mut boxes[j];
                    if !lo.is_finite() {
                        return;
                    }
                    if let Some(&k) = first.get(ix + 1) {
                        let later = self.near[k]
                            .iter()
                            .filter(|p| p.0 != start)
                            .map(|p| tracks[p.1])
                            .fold(f64::INFINITY, f64::min);
                        if later < hi {
                            hi = 0.5 * (later + hi) - 24.;
                        }
                    }
                    lo = lo.max(prev + 14.);
                    r.h = r.h.max((hi - lo + 28.).min(3.5 * r.w));
                    r.y = (0.5 * (lo + hi)).max(prev + 0.5 * r.h);
                    prev = r.bottom() + 20.;
                }
                for (j, span) in [(start, prev - 20.), (end, y - 26.)] {
                    let r = &mut boxes[j];
                    r.y = span * 0.5;
                    r.h = r.h.max(span - 6.);
                    let tapered = matches!(s.scene.nodes[j].shape.as_str(), "diamond" | "decision");
                    r.w = r.w.max(r.h / if tapered { 4. } else { 6.5 });
                }
                let mut lane = [0_f64; 3];
                for (i, &(a, b)) in self.links.iter().enumerate() {
                    let col = if a == start {
                        tracks[i] = boxes[b].y;
                        0
                    } else if b == end {
                        2
                    } else {
                        1
                    };
                    lane[col] = lane[col].max(
                        (self.text[i].w + pad + if col == 1 && shared > 2 { 36. } else { 0. })
                            .max(48.)
                            + 0.5 * (boxes[a].w + boxes[b].w),
                    );
                }
                for &j in &last {
                    boxes[j].x = lane[1];
                }
                boxes[start].x = -lane[0];
                boxes[end].x = lane[1] + lane[2];
                s.left -= 1;
                if let Some(l) = self.align(s, &boxes, &hints, Some(&tracks)) {
                    s.label(l, &self.style);
                }
            }
            first.rotate_left(1);
        }
    }

    // Rank each busy face by its *other* endpoint. Match the row whenever
    // possible, leaving space for every remaining port and nesting the
    // turns of the outermost spokes nearest the hub.
    fn align(
        &self,
        s: &Search,
        boxes: &[Rect],
        hints: &crate::topology::SideHints,
        tracks: Option<&[f64]>,
    ) -> Option<Layout> {
        let o = s.o;
        let mut l = Layout {
            solved_nodes: boxes.len(),
            ..Layout::default()
        };
        for (n, &r) in s.scene.nodes.iter().zip(boxes) {
            l.nodes.insert(n.id.clone(), r);
        }
        for (i, e) in s.scene.edges.iter().enumerate() {
            let (a, b) = self.links[i];
            let (start, finish) = hints[i]?;
            let mut lane = None;
            let mut pts = Vec::new();
            for (source, j, k, side) in [(true, a, b, start), (false, b, a, finish)] {
                let r = boxes[j];
                let mut offset = r.w * 0.5;
                if matches!(side, E | W) {
                    let target = tracks.map_or(boxes[k].y, |t| t[i]);
                    let mut before = 0;
                    let mut after = 0;
                    for &(other, link) in &self.near[j] {
                        if link == i {
                            continue;
                        }
                        let pair = hints[link]?;
                        let face = if self.links[link].0 == j {
                            pair.0
                        } else {
                            pair.1
                        };
                        if face == side {
                            if tracks.map_or(boxes[other].y, |t| t[link]) < target {
                                before += 1;
                            } else {
                                after += 1;
                            }
                        }
                    }
                    offset = r.h * 0.5;
                    if start == finish {
                        let inset = o.corner.max(r.h * 0.28);
                        offset = if target > r.y { r.h - inset } else { inset };
                        lane =
                            Some(boxes[a].right().max(boxes[b].right()) + o.stub + o.lane_spacing);
                    } else if before + after > 0 || tracks.is_some() {
                        let low = o.corner + before as f64 * o.port_spacing;
                        let high = r.h - o.corner - after as f64 * o.port_spacing;
                        if low > high {
                            return None;
                        }
                        let want = target - r.top();
                        offset = want.clamp(low, high);
                        let jog = o.minimum_jog() + 2.;
                        let gap = offset - want;
                        if gap.abs() > 1e-6 {
                            if gap.abs() < jog {
                                offset = want + jog * gap.signum();
                            }
                            let setback = o.stub
                                + o.lane_spacing
                                + before.min(after) as f64 * (o.lane_spacing + 4.);
                            lane = Some(if tracks.is_some() && source && gap < 0. {
                                boxes
                                    .iter()
                                    .filter(|b| b.x == boxes[k].x)
                                    .map(|b| b.left())
                                    .fold(f64::INFINITY, f64::min)
                                    - setback
                            } else if tracks.is_some() && source {
                                boxes
                                    .iter()
                                    .filter(|b| b.x == r.x)
                                    .map(|b| b.right())
                                    .fold(f64::NEG_INFINITY, f64::max)
                                    + setback
                            } else {
                                r.x + side.normal().0 * (0.5 * r.w + setback)
                            });
                        }
                    }
                }
                let key = port_key(e, source);
                let port = PortPlacement::at(&s.scene.nodes[j], r, side, offset, &key, o);
                if source {
                    pts.push(port.point);
                    pts.push(port.stub);
                } else {
                    if matches!(side, E | W)
                        && (pts[1].y - port.stub.y).abs() > 1e-6
                        && lane.is_none()
                    {
                        lane = Some((pts[1].x + port.stub.x) * 0.5);
                    }
                    if let Some(x) = lane {
                        pts.push(Point::new(x, pts[1].y));
                        pts.push(Point::new(x, port.stub.y));
                    }
                    pts.push(port.stub);
                    pts.push(port.point);
                }
                l.ports.insert(key, port);
            }
            l.routes.insert(
                e.id.clone(),
                Route {
                    edge: e.id.clone(),
                    points: pts,
                },
            );
        }
        validate_geometry(s.scene, &l, o).ok()?;
        Some(l)
    }
}

// Root either at the sole source or at the sole sink. A tree and its
// reverse use the same contour algorithm, with reading direction reversed.
struct Tree {
    children: Vec<Vec<usize>>,
    root: usize,
    reverse: bool,
}

impl Tree {
    fn new(g: &Graph, reverse: bool) -> Option<Self> {
        let n = g.boxes.len();
        if g.links.len() + 1 != n {
            return None;
        }
        let mut parent = vec![None; n];
        let mut children = vec![Vec::new(); n];
        for &(a, b) in &g.links {
            let (a, b) = if reverse { (b, a) } else { (a, b) };
            if parent[b].replace(a).is_some() {
                return None;
            }
            children[a].push(b);
        }
        let root = parent.iter().position(Option::is_none)?;
        let mut size = vec![1; n];
        for j in 0..n {
            let mut cur = j;
            while let Some(p) = parent[cur] {
                size[p] += 1;
                if size[p] > n {
                    return None;
                }
                cur = p;
            }
        }
        // Horton–Strahler order gives the number of columns needed
        // when one child continues vertically and the others can share
        // a side. A chain above a fork inherits the fork's width.
        let mut order: Vec<_> = (0..n).collect();
        order.stable_sort_by_key(|&j| size[j]);
        let mut widths = vec![1; n];
        for j in order {
            let list = &mut children[j];
            list.stable_sort_by_key(|&k| std::cmp::Reverse((widths[k], size[k])));
            if let Some(&first) = list.first() {
                widths[j] = widths[first]
                    + usize::from(list.get(1).is_some_and(|&k| widths[k] == widths[first]));
            }
        }
        Some(Self {
            root,
            children,
            reverse,
        })
    }

    fn draw(&self, s: &mut Search, g: &Graph) {
        let mut seen = Vec::new();
        for (width, x) in [(3, 1), (2, 0), (2, 1), (3, 0), (3, 2), (4, 1), (4, 2)] {
            for variant in 0..8 {
                if s.left == 0 {
                    return;
                }
                let mut grid = Grid {
                    variant,
                    next: [0; 4],
                    pos: vec![(0, 0); self.children.len()],
                    children: &self.children,
                };
                if grid.place(self.root, x, 0, (0, width - 1)).is_none() {
                    continue;
                }
                // Ignore empty outer columns and equivalent translations.
                let left = grid.pos.iter().map(|p| p.0).min().unwrap();
                if left > 0 {
                    for p in &mut grid.pos {
                        p.0 -= left;
                    }
                }
                if seen.iter().any(|p| p == &grid.pos) {
                    continue;
                }
                let two_ends = g.text.iter().any(|r| r.w > 100.)
                    && s.scene.edges.iter().any(|e| e.kind.reversible());
                for (gap, full) in [(48., false), (64., false), (92., false), (84., true)] {
                    if full && !two_ends {
                        continue;
                    }
                    let (boxes, hints) = grid.measure(g, width, self.reverse, gap, full);
                    s.route(boxes, &hints, &g.style);
                    if s.left == 0 {
                        return;
                    }
                }
                seen.push(grid.pos);
            }
        }
    }
}

struct Grid<'a> {
    children: &'a [Vec<usize>],
    pos: Vec<Link>,
    next: [usize; 4],
    variant: usize,
}

impl Grid<'_> {
    fn place(&mut self, node: usize, x: usize, y: usize, (lo, hi): Link) -> Option<()> {
        let kids = &self.children[node];
        let y = y.max(self.next[x]);
        self.pos[node] = (x, y);
        self.next[x] = y + 1;
        if kids.is_empty() {
            return Some(());
        }
        if kids.len() > 1 && lo == hi {
            return None;
        }
        let main =
            if kids.len() > 1 && (4..6).contains(&self.variant) && self.children[kids[1]].len() > 1
            {
                1
            } else {
                0
            };
        let mut row = [y, y];
        // A continuing branch may have room on just one side. Account
        // for earlier siblings before choosing the side of a short leaf.
        if self.variant >= 6 {
            if x > lo {
                row[0] = y.max(self.next[x - 1]);
            }
            if x < hi {
                row[1] = y.max(self.next[x + 1]);
            }
        }
        for step in 0..kids.len() {
            let j = if self.variant % 2 == 1 {
                kids.len() - 1 - step
            } else {
                step
            };
            if j == main {
                continue;
            }
            let k = kids[j];
            let required = if self.children[k].len() >= 2 { 2 } else { 1 };
            let left = x - lo >= required;
            let right = hi - x >= required;
            if !left && !right {
                return None;
            }
            let first = row[0] < row[1] || (row[0] == row[1] && self.variant % 2 == 0);
            let d = usize::from(right && (!left || !first));
            let (col, a, b) = if d == 0 {
                (x - 1, lo, x - 1)
            } else {
                (x + 1, x + 1, hi)
            };
            self.place(k, col, row[d], (a, b))?;
            row[d] = *self.next[a..=b].iter().max()?;
        }
        // A continuing shaft may enter the open space between completed
        // branches. A second profile waits until both sides have finished.
        let start = if self.variant >= 6 {
            if self.children[kids[main]].len() > 1 {
                (y + 1).max(row[0].min(row[1]))
            } else {
                y + 1
            }
        } else if self.variant & 2 == 0 {
            row[0].max(row[1])
        } else {
            y + 1
        };
        self.place(kids[main], x, start, (lo, hi))
    }

    fn measure(
        &self,
        g: &Graph,
        width: usize,
        reverse: bool,
        gap: f64,
        full: bool,
    ) -> (Vec<Rect>, crate::topology::SideHints) {
        let mut boxes = g.boxes.clone();
        let mut cols = vec![0_f64; width];
        let mut rows = vec![0_f64; *self.next.iter().max().unwrap()];
        let mut hints = Vec::new();
        let mut gutter = vec![gap; width];
        for (r, &(x, y)) in boxes.iter().zip(&self.pos) {
            cols[x] = cols[x].max(r.w);
            rows[y] = rows[y].max(r.h);
        }
        let (down, up) = if reverse { (N, S) } else { (S, N) };
        for (i, &(a, b)) in g.links.iter().enumerate() {
            let (a, b) = if reverse { (b, a) } else { (a, b) };
            let (x, y) = self.pos[a];
            let (u, v) = self.pos[b];
            let (out, back) = if u > x { (E, W) } else { (W, E) };
            let (from, to) = if x == u {
                (down, up)
            } else if y == v {
                let k = x.min(u);
                gutter[k] = gutter[k].max(if full {
                    g.text[i].w + 20.
                } else {
                    g.text[i].w.min(gap + 36.)
                });
                (out, back)
            } else if self.children[a]
                .iter()
                .any(|&c| self.pos[c].1 == y && (self.pos[c].0 > x) == (u > x))
            {
                (down, back)
            } else {
                (out, up)
            };
            hints.push(Some(if reverse { (to, from) } else { (from, to) }));
        }
        let mut cursor = 0.;
        for (i, w) in cols.iter_mut().enumerate() {
            let p = cursor + *w * 0.5;
            cursor += *w + gutter[i];
            *w = p;
        }
        if gap < 64. {
            // Only the titles on a particular arrow define its pitch.
            for x in 1..width {
                let mut space = 0_f64;
                for (i, &(a, b)) in g.links.iter().enumerate() {
                    let (u, y) = self.pos[a];
                    let (v, z) = self.pos[b];
                    if u.abs_diff(v) == 1 && u.max(v) == x {
                        let corner = y.abs_diff(z) == 1
                            && matches!(hints[i], Some((S | N, E | W)) | Some((E | W, N | S)));
                        let shaft = if y == z || corner {
                            (g.text[i].w + 16.).max(gap)
                        } else {
                            gap
                        };
                        space = space.max(0.5 * (boxes[a].w + boxes[b].w) + shaft);
                    }
                }
                for (a, &(u, y)) in self.pos.iter().enumerate() {
                    if u == x - 1 {
                        for (b, &(v, z)) in self.pos.iter().enumerate() {
                            if v == x && y == z {
                                space = space.max(0.5 * (boxes[a].w + boxes[b].w) + gap);
                            }
                        }
                    }
                }
                if space > 0. {
                    cols[x] = cols[x - 1] + space;
                }
            }
        }
        cursor = 0.;
        for h in &mut rows {
            let p = cursor + *h * 0.5;
            cursor += *h
                + if gap < 64. {
                    48.
                } else if gap < 80. {
                    60.
                } else {
                    76.
                };
            *h = p;
        }
        for (r, &(x, y)) in boxes.iter_mut().zip(&self.pos) {
            r.x = cols[x];
            r.y = if reverse { -rows[y] } else { rows[y] };
        }
        (boxes, hints)
    }
}
