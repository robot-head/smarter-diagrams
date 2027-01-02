//! Spend the remaining space on legibility. Every proposal competes
//! against the *fitted* drawing, including its exports and attachments.
use super::*;
use crate::labels;
use spacing::Clearance;

mod branches;
mod feedback;
mod groups;
mod spacing;
mod turn;

const MAX_EXTRA_HALF_STEPS: u8 = 3;

// In two successive fan-outs one central face can occupy the entire
// ordering budget before the two banks get a turn. Share that same
// budget with the bank profiles, including on a later rotation.
pub(super) fn reserve(scene: &SceneGraph, o: &LayoutOptions) -> usize {
    if o.polish_steps == 0 || !stages::eligible(scene) {
        return 0;
    }
    let mut hubs = 0;
    let mut center = false;
    let (mut sources, mut sinks) = (0, 0);
    let (mut inputs, mut outputs) = (0, 0);
    for n in &scene.nodes {
        let from = scene.edges.iter().filter(|e| e.source.node == n.id).count();
        let to = scene.edges.iter().filter(|e| e.target.node == n.id).count();
        if from == 0 {
            sinks += 1;
            inputs = to;
        }
        if to == 0 {
            sources += 1;
            outputs = from;
        }
        if from + to >= 3 {
            hubs += 1;
        }
        if from + to + 3 == scene.nodes.len() {
            center = true;
        }
    }
    let profiles = if hubs == 1
        && inputs.max(outputs) == scene.edges.len()
        && scene.edges.len() >= scene.nodes.len()
    {
        4
    } else if hubs == 3 && center && (2..=3).contains(&(sources + sinks)) {
        // A direct exit at the shared face creates a second sink.
        15
    } else if hubs == 2
        && sources.min(sinks) >= 2
        && sources + sinks + 3 == scene.nodes.len()
        && scene.edges.len() == scene.nodes.len()
    {
        // Two banks of leaves, one relay and an outer return.
        8
    } else if (sources, sinks) == (1, 1)
        && (2..=4).contains(&outputs)
        && inputs + outputs + 2 == scene.nodes.len()
        && scene.edges.len() >= scene.nodes.len()
    {
        3 * outputs
    } else if o.aspect() <= 1.
        && 2 * scene.edges.len() + 1 >= 3 * scene.nodes.len()
        && (sources + sinks == 0
            || crate::topology::components(scene)
                .iter()
                .any(|g| g.len() > 1))
    {
        // A cycle with or without attached leaves can spend six
        // trials on folding before the axis exchange.
        20
    } else if o.aspect() <= 1. && 2 * scene.edges.len() > 3 * scene.nodes.len() {
        8
    } else {
        0
    };
    profiles
        .min(o.shape_budget / 16)
        .min(o.polish_steps.saturating_mul(2))
}

impl Choice {
    pub(super) fn beats(&self, o: &LayoutOptions, base: &Self) -> bool {
        let reference = o.reference();
        self.text(o) >= (base.text(o) * 1.01).min(9.01).max(base.text(o))
            && self.usable(o, base)
            && self.score(o) < base.score(o) - 1e-6
            && self.score(&reference) <= base.score(&reference) + 1e-6
            && self.work.captions <= base.work.captions + 1e-6
            && self.export_captions <= base.export_captions + 1e-6
            && self.work.total() - self.work.frame <= base.work.total() - base.work.frame + 1e-6
    }
}

struct Search<'a> {
    scene: &'a SceneGraph,
    o: &'a LayoutOptions,
    base: &'a Choice,
    best: Option<Choice>,
    rank: f64,
    shortest: Option<Choice>,
    left: usize,
}

fn crowded(l: &Layout, p: &labels::LabelPlacement) -> bool {
    l.labels
        .iter()
        .any(|q| q.feature != p.feature && labels::rectangle_sdf(p.bounds, q.bounds) < 10.)
}

/// Secondary preferences may only decide a close race. Keep these
/// separate from the public score so the before and after energies
/// remain directly comparable, including on rotation.
fn rank(scene: &SceneGraph, o: &LayoutOptions, c: &Choice) -> f64 {
    let l = &c.layout;
    let work = c.score(o);
    let mut longest = 0_f64;
    for r in l.routes.values() {
        longest = longest.max(r.points.windows(2).map(|p| p[0].distance(p[1])).sum());
    }
    let mut risk = 0.;
    // At small scales the top ellipse and lower corners of a cylinder
    // leave less space for a legible title than its outer box suggests.
    if c.text(o) < 9.
        && scene
            .nodes
            .iter()
            .any(|n| n.shape == "database" && l.nodes[&n.id].h < 56.)
    {
        risk += 0.1;
    }
    for p in &l.labels {
        let reach = labels::box_to_point_dist(p.bounds, p.anchor) + 4.;
        if l.routes.values().any(|r| {
            r.edge != p.feature
                && r.points.windows(2).any(|q| {
                    labels::rectangle_sdf(p.bounds, crate::spatial::span(q[0], q[1])) < reach
                })
        }) {
            risk += 1.;
        }
    }
    // Match the pair of nonempty answers, never the declaration order.
    if let Some(parts) = stages::decompose(scene) {
        let mut turns = Vec::new();
        for stage in parts {
            if let &[(a, _), (b, _)] = stage.arms.as_slice() {
                let mut e = &scene.edges[a];
                let mut f = &scene.edges[b];
                if e.label > f.label {
                    std::mem::swap(&mut e, &mut f);
                }
                if e.label.is_empty() || e.label == f.label {
                    continue;
                }
                let pair = (&e.label, &f.label);
                let sides = (
                    l.ports[&port_key(e, true)].side,
                    l.ports[&port_key(f, true)].side,
                );
                if turns.iter().any(|&(p, t)| p == pair && t != sides) {
                    risk += 2.;
                }
                turns.push((pair, sides));
            }
        }
    }
    let band = (work * 0.015).min(o.weights.bend * 0.25);
    let difficulty =
        longest / (c.frame.w + c.frame.h) + risk * 0.35 + if c.text(o) < 9. { 0.5 } else { 0. };
    work + band * difficulty / (1. + difficulty)
}

impl Search<'_> {
    fn offer(&mut self, mut trial: Layout) {
        // The width of a caption includes eight units of padding at
        // both ends. On a vertical run use some of that padding to
        // bring the words closer, while keeping a distinct stem.
        for p in &mut trial.labels {
            if p.knockout || p.callout {
                continue;
            }
            if p.horizontal {
                let dy = p.bounds.y - p.anchor.y;
                let gap = dy.abs() - p.bounds.h * 0.5;
                if (5.0..=8.).contains(&gap) && (p.bounds.x - p.anchor.x).abs() < 1e-5 {
                    p.bounds.y = p.anchor.y + (p.bounds.h * 0.5 + 5.) * dy.signum();
                }
                continue;
            }
            let dx = p.bounds.x - p.anchor.x;
            let gap = dx.abs() - p.bounds.w * 0.5;
            if (4.0..=8.).contains(&gap) && (p.bounds.y - p.anchor.y).abs() < 1e-5 {
                p.bounds.x = p.anchor.x + (p.bounds.w * 0.5 + 4.) * dx.signum();
            }
        }
        let Self { scene, o, base, .. } = *self;
        let mut adjusted = false;
        for p in &mut trial.labels {
            if p.knockout || p.callout {
                continue;
            }
            if let Some(r) = trial.routes.get(&p.feature) {
                let tip = *r.points.last().unwrap();
                let d = p.anchor.distance(tip);
                if (8. ..16.).contains(&d) {
                    let (dx, dy) = (
                        (p.anchor.x - tip.x) * (16. / d - 1.),
                        (p.anchor.y - tip.y) * (16. / d - 1.),
                    );
                    p.anchor = p.anchor.offset(dx, dy);
                    p.bounds.x += dx;
                    p.bounds.y += dy;
                    adjusted = true;
                }
            }
        }
        if adjusted {
            labels::attach_edges(&mut trial.labels, &trial.routes);
        }
        if groups::follows_border(scene, &trial) {
            groups::clear_borders(scene, &mut trial);
            if groups::follows_border(scene, &trial) {
                return;
            }
        }
        if !groups::contained(scene, &trial, o.container_padding) {
            groups::pad(scene, &mut trial, o);
            if groups::follows_border(scene, &trial)
                || !groups::contained(scene, &trial, o.container_padding)
            {
                return;
            }
        }
        trial.typography.enlarged = true;
        trial.typography.extra_half_steps = MAX_EXTRA_HALF_STEPS;
        typography::retain_type(scene, &mut trial);
        if validate(scene, &trial, o).is_err() {
            return;
        }
        let choice = Choice::new(scene, o, trial);
        if !choice.beats(o, base) || !choice.preserves(scene, base) {
            return;
        }
        for p in &choice.layout.labels {
            if p.knockout {
                if !base
                    .layout
                    .labels
                    .iter()
                    .any(|q| q.knockout && p.feature == q.feature)
                {
                    return;
                }
            } else if let Some(e) = scene.edge(&p.feature) {
                // Reserve the arrowhead, the dot and a sliver of daylight.
                let points = &choice.layout.routes[&e.id].points;
                if p.anchor.distance(*points.last().unwrap()) < 16. - 1e-6
                    || e.kind.reversible() && p.anchor.distance(points[0]) < 16. - 1e-6
                {
                    return;
                }
            }
        }
        let score = rank(scene, o, &choice);
        let work = |c: &Choice| c.work.total() - c.work.frame;
        if choice.bends < base.bends
            && self
                .shortest
                .as_ref()
                .is_none_or(|b| work(&choice) < work(b) - 1e-6)
        {
            self.shortest = Some(choice.clone());
        }
        if score < self.rank - 1e-6 {
            self.rank = score;
            self.best = Some(choice);
        }
    }

    // Capture the extra room a larger face needs before testing it.
    // Keep a stem's near end fixed, including on an upward arrow.
    fn type_trials(&mut self, l: &Layout) {
        for steps in (l.typography.extra_half_steps.saturating_add(1)..=MAX_EXTRA_HALF_STEPS).rev()
        {
            let mut trial = l.clone();
            trial.typography.enlarged = true;
            trial.typography.extra_half_steps = steps;
            let size = trial.typography.caption_size();
            for p in &mut trial.labels {
                let width = labels::caption_width(self.scene, &p.feature, &p.text, size);
                if !p.horizontal && !p.callout && !p.knockout {
                    p.bounds.x += (width - p.bounds.w) * 0.5 * (p.bounds.x - p.anchor.x).signum();
                }
                p.bounds.w = width;
            }
            if typography::room_for_type(self.scene, &trial)
                || spacing::grow(self.scene, self.o, &mut trial)
            {
                self.offer(trial);
            }
        }
    }

    fn route(&mut self, boxes: Vec<Rect>, hints: &crate::topology::SideHints, style: &Typography) {
        if self.left == 0 {
            return;
        }
        self.left -= 1;
        let (scene, o) = (self.scene, self.o);
        let Some(mut l) = stages::route(scene, o, boxes, hints) else {
            return;
        };
        if groups::follows_border(scene, &l) {
            groups::clear_borders(scene, &mut l);
        }
        if scene.nodes.iter().any(|n| n.container) {
            groups::pad(scene, &mut l, o);
        }
        self.label(l, style);
    }

    fn label(&mut self, mut l: Layout, style: &Typography) {
        let (scene, o) = (self.scene, self.o);
        l.typography = style.clone();
        if let Ok(placed) = labels::place(scene, o, &l) {
            l.labels = placed;
            repair_captions(scene, o, &mut l);
            // A common column can leave captions far from the center on
            // tapered shapes. Compare it with individual shaft midpoints.
            if l.labels.iter().any(|p| (p.slide - 0.5).abs() > 0.1) {
                let mut centered = l.clone();
                let mut changed = false;
                for p in &mut centered.labels {
                    if p.callout || p.knockout || (p.slide - 0.5).abs() < 0.02 {
                        continue;
                    }
                    let points = &centered.routes[&p.feature].points;
                    if crate::routing::coalesced(points).len() != 2 {
                        continue;
                    }
                    let sign = if p.horizontal {
                        p.bounds.y - p.anchor.y
                    } else {
                        p.bounds.x - p.anchor.x
                    };
                    if let Some(q) = labels::beside_run(scene, &l, p, Some(sign.signum()))
                        && (q.slide - 0.5).abs() < (p.slide - 0.5).abs()
                    {
                        *p = q;
                        changed = true;
                    }
                }
                if changed {
                    self.offer(centered);
                }
            }
            if scene.edges.len() >= scene.nodes.len()
                && self.base.bends > 0
                && l.routes
                    .values()
                    .any(|r| crate::routing::coalesced(&r.points).len() >= 4)
            {
                self.respace(&l, (false, true), Clearance::OpenReturns);
            }
            self.offer(l);
        }
    }

    // Width and height are coupled. Reducing one can release a whole
    // column of constraints on the other. Try both orders and check the
    // attachment again after moving the supporting run.
    fn respace(&mut self, l: &Layout, profile: (bool, bool), mode: Clearance) {
        let (scene, o) = (self.scene, self.o);
        let mut assess = |mut t: Layout| {
            self.offer(t.clone());
            if repair_captions(scene, o, &mut t) {
                self.offer(t);
            }
        };
        for first in [true, false] {
            if let Some(q) = spacing::compact(scene, o, l, first, false, profile, mode) {
                let both = spacing::compact(scene, o, &q, !first, false, profile, mode);
                assess(q);
                if let Some(both) = both {
                    assess(both);
                }
            }
        }
    }

    fn space(&mut self, input: &Layout, width: bool, resize: bool) {
        let (scene, o) = (self.scene, self.o);
        let mut seen = Vec::new();
        for (aligned, loose) in [(true, true), (true, false), (false, false), (false, true)]
            .into_iter()
            .take(o.polish_steps)
        {
            if let Some(mut trial) =
                spacing::tighten(scene, o, input, width, resize, aligned, loose)
            {
                // Two policies can collapse to the same constraints.
                // Only compare layouts from this input and axis.
                if seen.iter().any(|prev: &Layout| {
                    prev.nodes == trial.nodes
                        && prev.routes == trial.routes
                        && prev.ports == trial.ports
                        && prev.labels == trial.labels
                }) {
                    continue;
                }
                seen.push(trial.clone());
                self.offer(trial.clone());
                if let Ok(placed) = labels::place(scene, o, &trial) {
                    trial.labels = placed;
                    repair_captions(scene, o, &mut trial);
                    self.offer(trial);
                }
            }
        }
    }
}

pub(super) fn refine(
    scene: &SceneGraph,
    o: &LayoutOptions,
    base: &Choice,
    used: &mut usize,
) -> Option<Choice> {
    if !scene.zones.is_empty()
        || !scene.flows.is_empty()
        || scene.nodes.iter().any(|n| !n.ports.is_empty())
    {
        return None;
    }
    let limit = o
        .shape_budget
        .saturating_sub(*used)
        .min(o.polish_steps.saturating_mul(2));
    let mut search = Search {
        scene,
        o,
        base,
        best: None,
        rank: f64::INFINITY,
        shortest: None,
        left: limit,
    };
    let wide = o.width_limited(base.frame);
    search.offer(base.layout.clone());
    search.space(&base.layout, wide, false);
    if wide && typography::plain(scene) && o.polish_steps > 1 {
        search.space(&base.layout, wide, true);
    }
    let mut unturned = None;
    if scene.nodes.len() <= 32
        && typography::plain(scene)
        && scene.edges.iter().all(|e| {
            e.source.constraint == PortConstraint::Free
                && e.target.constraint == PortConstraint::Free
        })
    {
        if limit > 0 {
            branches::pack(&mut search);
        }
        feedback::lanes(&mut search);
        if scene.edges.len() >= scene.nodes.len() {
            unturned = turn::try_turn(&mut search);
        }
    } else if wide && limit > 0 && scene.nodes.iter().any(|n| n.container) {
        groups::fold(&mut search);
    }
    *used += limit - search.left;
    let short = search.shortest.take().filter(|c| {
        search
            .best
            .as_ref()
            .is_none_or(|b| (c.score(o) - b.score(o)).abs() > 1e-5)
    });
    if let Some(winner) = search.best.as_ref()
        && winner.bends < base.bends
    {
        let here = o.width_limited(winner.frame);
        let layout = winner.layout.clone();
        search.space(&layout, here, false);
        if o.polish_steps > 1 {
            search.space(&layout, !here, false);
        }
    }
    if let Some(c) = short
        && o.polish_steps > 1
    {
        search.space(&c.layout, o.width_limited(c.frame), false);
        search.space(&c.layout, !o.width_limited(c.frame), false);
    }
    if base.text(o) < 9. && o.polish_steps > 1 {
        // Try shortening a return lane and its direct span together.
        for mode in [
            Clearance::Free,
            Clearance::KeepStretch,
            Clearance::GuardFarSide,
        ] {
            if mode == Clearance::GuardFarSide
                && search.best.as_ref().is_some_and(|b| b.text(o) >= 9.)
            {
                continue;
            }
            let reserve = mode == Clearance::KeepStretch;
            if reserve && base.gaps == 0 && base.work.detours == 0. {
                continue;
            }
            for (aligned, loose) in [(true, true), (true, false), (false, false), (false, true)]
                .into_iter()
                .take(o.polish_steps)
            {
                for trim in [false, true] {
                    if trim && (!wide || !typography::plain(scene)) {
                        break;
                    }
                    let Some(a) = spacing::compact(
                        scene,
                        o,
                        &base.layout,
                        wide,
                        trim,
                        (aligned, loose),
                        mode,
                    ) else {
                        continue;
                    };
                    if let Some(both) =
                        spacing::compact(scene, o, &a, !wide, false, (aligned, loose), mode)
                    {
                        search.offer(both);
                    }
                    if mode != Clearance::Free {
                        search.offer(a);
                    }
                }
            }
        }
    }
    if typography::plain(scene) && o.polish_steps > 1 {
        let start = search.best.as_ref().unwrap_or(base);
        if start.text(o) < 9.5 {
            search.type_trials(&start.layout.clone());
        }
        // A small lead after a turn can vanish when the other drawing
        // gets the same chance to enlarge its lettering. Only revisit
        // it when its current footprint leaves room to win.
        if let Some(c) = unturned
            && let Some(winner) = &search.best
            && winner.text(o) < 9.
        {
            let steps = MAX_EXTRA_HALF_STEPS.saturating_sub(c.layout.typography.extra_half_steps);
            if c.text(o) + o.page_scale(c.frame) * 0.5 * f64::from(steps) > winner.text(o) {
                search.type_trials(&c.layout);
            }
        }
    }
    if let Some(winner) = &search.best
        && winner.text(o) < 9.
        && typography::plain(scene)
    {
        let mut trial = winner.layout.clone();
        if spacing::cylinders(scene, o, &mut trial) {
            search.offer(trial);
        }
        spacing::title_room(&mut search);
    }
    // A pair of captions facing each other can read as one sentence,
    // especially on repeated branches. Move the words and their dot to
    // the free side of the run. Keep the change only after rescoring.
    if let Some(winner) = &search.best
        && winner.text(o) < 9.5
        && o.polish_steps > 1
    {
        // Bound the tie allowance for the whole pass, even when
        // several pairs can move in the same drawing.
        let cap = search.rank + (search.rank * 0.003).min(o.weights.bend * 0.04);
        for i in 0..winner.layout.labels.len() {
            let current = &search.best.as_ref()?.layout;
            let p = &current.labels[i];
            if p.callout || p.knockout || !crowded(current, p) {
                continue;
            }
            let mut trial = current.clone();
            let side = if p.horizontal {
                p.bounds.y - p.anchor.y
            } else {
                p.bounds.x - p.anchor.x
            };
            if let Some(q) = labels::beside_run(scene, &trial, p, Some(-side.signum()))
                && !crowded(&trial, &q)
            {
                trial.labels[i] = q;
                // Within the usual tie band prefer two clear phrases.
                search.rank =
                    (search.rank + (search.rank * 0.003).min(o.weights.bend * 0.04)).min(cap);
                search.offer(trial);
                search.rank = rank(scene, o, search.best.as_ref()?);
            }
        }
    }
    let mut choice = search.best?;
    let l = &mut choice.layout;
    l.cache_key = "entity-geometry-v1".into();
    let copy = l.typography.reflow(scene);
    l.entity_keys = query_keys(copy.as_ref().unwrap_or(scene), o).0;
    Some(choice)
}
