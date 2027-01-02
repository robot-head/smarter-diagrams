//! Fit a diagram to a known content rectangle. Separate generation from
//! selection so different seeds compete on one scale, including on resize.
use super::*;
use crate::render::EXPORT_PADDING;
mod reading;

/// Available content area in CSS pixels, after controls, padding and borders.
/// Leaving this unset retains the traditional 450 px high reference frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    pub width: f64,
    pub height: f64,
}

impl Viewport {
    pub(super) fn safe_span(room: f64) -> f64 {
        room - 2. * (room * 0.04).min(12.)
    }

    pub(crate) fn validate(self) -> Result<(), Error> {
        if [self.width, self.height]
            .iter()
            .any(|v| !v.is_finite() || *v < 1.)
        {
            return Err(Error::Layout(
                "viewport dimensions must be finite and at least one pixel".into(),
            ));
        }
        Ok(())
    }

    /// Inverse fit scales. Keep a twelve-pixel gutter when trimming print
    /// margins. A very small screen can spend up to four percent per side.
    /// If even the original margin is smaller, retain it in full.
    pub(super) fn extents(self, frame: Rect) -> (f64, f64) {
        let axis = |span: f64, space: f64, padding: f64| {
            let available = Self::safe_span(space);
            (span / space).min((span - padding).max(0.) / available)
        };
        (
            axis(frame.w, self.width, EXPORT_PADDING.0),
            axis(frame.h, self.height, EXPORT_PADDING.1),
        )
    }

    /// The centered screen viewBox and uniform zoom, given the original SVG
    /// export bounds. Never enlarge the content or discard painted geometry.
    pub fn fit(self, frame: Rect) -> Result<(Rect, f64), Error> {
        self.validate()?;
        if ![frame.x, frame.y, frame.w, frame.h]
            .into_iter()
            .all(f64::is_finite)
            || frame.w < EXPORT_PADDING.0
            || frame.h < EXPORT_PADDING.1
        {
            return Err(Error::Layout("invalid SVG export frame".into()));
        }
        let (w, h) = self.extents(frame);
        let scale = 1. / w.max(h).max(1.);
        Ok((
            Rect::new(
                frame.x,
                frame.y,
                frame.w.min(self.width / scale),
                frame.h.min(self.height / scale),
            ),
            scale,
        ))
    }
}

impl LayoutOptions {
    pub(crate) fn aspect(&self) -> f64 {
        self.viewport
            .map_or(self.target_aspect_ratio, |v| v.width / v.height)
    }

    fn reference(&self) -> Self {
        Self {
            viewport: None,
            target_aspect_ratio: self.aspect(),
            ..self.clone()
        }
    }
}

// Keep scoring cheap on resize. All terms except frame are independent
// of the new rectangle. The viewport is a camera, not a source edit.
#[derive(Clone, Debug)]
struct Choice {
    layout: Layout,
    frame: Rect,
    work: LayoutEnergy,
    export_captions: f64,
    defects: [usize; 5],
    bends: usize,
    captions: [usize; 3],
    gaps: usize,
    lines: usize,
    balance: f64,
}

impl Choice {
    fn new(scene: &SceneGraph, o: &LayoutOptions, mut l: Layout) -> Self {
        // An edit's one-time movement cost must not make an unchanged
        // drawing look expensive to keep on every subsequent resize.
        l.stability = StabilityMetrics::default();
        let (work, paths) = energy::measured(scene, o, &l);
        let captions = crate::labels::caption_defects(&l);
        let gaps = l.labels.iter().filter(|p| p.knockout).count();
        let lines = l.labels.iter().map(|p| p.text.lines().count()).sum();
        let inward = l
            .labels
            .iter()
            .filter(|p| parallel::inward(scene, &l, p).is_some())
            .count();
        let defects = [
            paths.crossings,
            paths.overlaps,
            paths.elbows,
            micro_jogs(o, &l),
            inward,
        ];
        let frame = crate::render::bounds(scene, &l);
        let export_captions = if gaps == 0 {
            work.captions
        } else {
            energy::caption_work(scene, &o.reference(), &l)
        };
        // Retain the optical part of the frame term when rescoring the
        // same ink against another viewport. Exports do not include it.
        let balance = work.frame - energy::frame_cost(o, l.reading_size(), frame);
        Self {
            layout: l,
            frame,
            work,
            export_captions,
            defects,
            bends: paths.bends,
            captions,
            gaps,
            lines,
            balance,
        }
    }

    fn preserves(&self, scene: &SceneGraph, base: &Self) -> bool {
        if self.work.crossings > base.work.crossings + 1e-6
            || self.work.detours > base.work.detours + 1e-6
            || self.work.direction > base.work.direction + 1e-6
            || self.bends > base.bends
            || self.gaps > base.gaps
            || self.captions.iter().zip(base.captions).any(|(a, b)| *a > b)
            || self.defects.iter().zip(base.defects).any(|(a, b)| *a > b)
            || self.layout.labels.len() != base.layout.labels.len()
            || (parallel::has_gap(scene, &self.layout) && !parallel::has_gap(scene, &base.layout))
        {
            return false;
        }
        // Do not trade a bad attachment on one arrow for a new one on
        // another. In particular, totals alone miss this on repeated text.
        if self.captions != [0; 3] {
            for p in &self.layout.labels {
                let problem = |l: &Layout, p: &crate::labels::LabelPlacement| {
                    [
                        crate::labels::interrupted(l, p),
                        p.callout,
                        crate::labels::detached(l, p),
                    ]
                };
                let flags = problem(&self.layout, p);
                if flags.contains(&true)
                    && !base.layout.labels.iter().any(|old| {
                        old.feature == p.feature
                            && flags
                                .into_iter()
                                .zip(problem(&base.layout, old))
                                .all(|(a, b)| !a || b)
                    })
                {
                    return false;
                }
            }
        }
        true
    }

    fn score(&self, o: &LayoutOptions) -> f64 {
        let mut work = self.work;
        work.frame = energy::frame_cost(o, self.layout.reading_size(), self.frame);
        if o.viewport.is_some() {
            work.frame += self.balance;
        } else {
            work.captions = self.export_captions;
        }
        work.total()
    }

    fn text(&self, o: &LayoutOptions) -> f64 {
        o.page_scale(self.frame) * self.layout.reading_size()
    }

    fn admissible(&self, o: &LayoutOptions, base: &Self) -> bool {
        let reference = o.reference();
        self.usable(o, base)
            && self.score(o) <= base.score(o) + 1e-6
            && self.score(&reference) <= base.score(&reference) + 1e-6
    }

    fn usable(&self, o: &LayoutOptions, base: &Self) -> bool {
        // Embedders that display the complete print viewBox should see
        // at least the original type size too.
        if let Some(v) = o.viewport {
            let full = |c: &Self| {
                c.layout.reading_size() * (v.width / c.frame.w).min(v.height / c.frame.h).min(1.)
            };
            if full(self) + 1e-6 < full(base) {
                return false;
            }
        }
        // A new line break must earn its space. Without this check a
        // wide diagram can fold every phrase to save a few units of wire
        // while its *height* still dictates precisely the same zoom.
        let extra_break =
            self.lines > base.lines && self.captions == base.captions && self.gaps == base.gaps;
        let min_gain = if extra_break { 0.35 } else { 0. };
        self.text(o) + 1e-6 >= base.text(o) + min_gain
    }
}

// Spread the mass of actual boxes across the two halves of each axis.
// Linear interpolation across the middle avoids a discontinuity at a
// quadrant boundary. Empty padding and long shafts carry no weight.
pub(super) fn balance(l: &Layout, b: Rect) -> f64 {
    let (mut x, mut y, mut xy, mut sum) = (0., 0., 0., 0.);
    for r in l.nodes.values().chain(l.labels.iter().map(|p| &p.bounds)) {
        let u = (r.x - b.x) / (b.w - EXPORT_PADDING.0).max(1.);
        let v = (r.y - b.y) / (b.h - EXPORT_PADDING.1).max(1.);
        let mass = (r.w * r.h).sqrt();
        x += u * mass;
        y += v * mass;
        xy += u * v * mass;
        sum += mass;
    }
    (x * x + y * y + xy * xy) / sum.max(1.).powi(2)
}

/// Layouts for one immutable scene only. Never put them in a diagram's
/// serialized layout or its undo stack.
#[derive(Clone, Debug, Default)]
pub(crate) struct Candidates {
    entries: Vec<Choice>,
    // Index refined drawings separately so they never displace the
    // starting arrangement for a later rotation.
    reading: Vec<(usize, bool, Option<usize>)>,
    states: usize,
    active: usize,
    explored: u8,
}

pub(super) fn eligible(scene: &SceneGraph, o: &LayoutOptions) -> bool {
    o.explore_candidates
        && o.shape_budget > 0
        && o.max_layer_width == 0
        && (3..=64).contains(&scene.nodes.len())
        && (1..=128).contains(&scene.edges.len())
        && scene.relations.is_empty()
        && scene.layout_rules.is_empty()
        && scene.strata.is_empty()
        && scene.nodes.iter().all(|n| n.annotations.is_empty())
        && scene.edges.iter().all(|e| e.annotations.is_empty())
}

impl Candidates {
    pub(super) fn solve(&mut self, scene: &SceneGraph, o: &LayoutOptions) -> Result<Layout, Error> {
        if !eligible(scene, o) {
            return solve(scene, o, None);
        }
        let original = LayoutOptions {
            viewport: None,
            shape_budget: o.shape_budget - reading::reserve(scene, o),
            ..o.clone()
        };
        let Ok(base) = solve(scene, &original, None) else {
            return solve(scene, o, None);
        };
        self.prepare(scene, o, &base);
        self.active = self.readable(scene, o);
        Ok(self.output(scene, o))
    }

    pub(crate) fn resize(
        &mut self,
        scene: &SceneGraph,
        o: &LayoutOptions,
        current: &Layout,
        previous: Option<Viewport>,
    ) -> Option<Layout> {
        if !eligible(scene, o) {
            return None;
        }
        self.prepare(scene, o, current);
        let index = self.readable(scene, o);
        if index == self.active {
            return None;
        }
        let old = &self.entries[self.active];
        let next = &self.entries[index];
        let base = &self.entries[0];
        let keep = old.admissible(o, base);
        // A single pixel can put a soft break on opposite sides of
        // the minimum gain. Switch only to an arrangement valid on
        // both sides of that boundary. If neither fits, the original
        // drawing is always admissible at both sizes.
        if let (Some(prev), Some(now)) = (previous, o.viewport)
            && (prev.width - now.width).abs() <= 1.
            && (prev.height - now.height).abs() <= 1.
            && !next.admissible(
                &LayoutOptions {
                    viewport: previous,
                    ..o.clone()
                },
                base,
            )
        {
            if keep {
                return None;
            }
            self.active = 0;
            return Some(self.output(scene, o));
        }
        // Hysteresis at a breakpoint. Charge the existing translation-
        // independent movement term for a change, bounded by one bend.
        // A substantial gain in reading size can always cross the band.
        if keep && next.text(o) - old.text(o) < 0.35 {
            let movement = stability(scene, &old.layout, &next.layout);
            let toll = energy::movement(o, &movement).min(o.weights.bend);
            if old.score(o) - next.score(o) < 0.015 * old.score(o) + toll {
                return None;
            }
        }
        self.active = index;
        Some(self.output(scene, o))
    }

    fn offer(&mut self, scene: &SceneGraph, o: &LayoutOptions, trial: Layout) {
        // A fold with a good routing can be disqualified by just one
        // label. Try fixing that run before applying the hard guards.
        if o.polish_steps > 0 && typography::plain(scene) {
            let mut fixed = trial.clone();
            if repair_captions(scene, o, &mut fixed) {
                self.consider(scene, o, fixed);
            }
        }
        self.consider(scene, o, trial);
    }

    fn consider(&mut self, scene: &SceneGraph, o: &LayoutOptions, mut trial: Layout) {
        // A seed measured for a different aspect can have conservative
        // type even after all the lettering fits in the new geometry.
        trial.typography.enlarged = typography::room_for_type(scene, &trial);
        if validate(scene, &trial, o).is_err() {
            return;
        }
        let choice = Choice::new(scene, o, trial);
        if choice.preserves(scene, &self.entries[0])
            && !self.entries.iter().any(|x| {
                x.frame == choice.frame
                    && x.work == choice.work
                    && x.export_captions == choice.export_captions
                    && x.lines == choice.lines
                    && x.balance == choice.balance
                    && x.layout.reading_size() == choice.layout.reading_size()
            })
        {
            self.entries.push(choice);
        }
    }

    fn prepare(&mut self, scene: &SceneGraph, o: &LayoutOptions, base: &Layout) {
        if self.entries.is_empty() {
            self.states = base.shape_search_states;
            self.entries.push(Choice::new(scene, o, base.clone()));
            // Try better use of the current boxes before paying for
            // another ordering. A repair can win even at full scale.
            self.offer(scene, o, base.clone());
        }
        // A fully readable, unobstructed drawing needs no additional
        // ordering search. Do not mark a shape as explored yet, since a
        // smaller viewport with this same aspect may still need to fold.
        let original = &self.entries[0];
        let pairs = scene.nodes.len().pow(2).clamp(64, 512);
        let busy = original.layout.shape_search_states >= pairs && original.bends >= 8;
        let full = o.page_scale(original.frame) >= 1.;
        let wide = original.frame.w > 1.8 * original.frame.h;
        let interrupted = original.gaps > 1;
        if full
            && ((busy && !wide)
                || (original.defects == [0; 5]
                    && original.captions == [0; 3]
                    && original.gaps == 0))
        {
            return;
        }
        // Cache a bounded number of distinct arrangements, not an SVG
        // per pixel width. All are rescored for the exact current size.
        let group = if o.aspect() < 0.85 {
            1
        } else if o.aspect() < 1.4 {
            2
        } else {
            4
        };
        if self.explored & group != 0 {
            return;
        }
        let first_view = self.explored == 0;
        self.explored |= group;
        let b = self.entries[0].frame;
        let budget = o.shape_budget - reading::reserve(scene, o);
        // The best few joint profiles in a landscape box can all be
        // horizontal. Visit the other frontier on the first rotation.
        let free = stages::eligible(scene);
        if self.states < o.shape_budget && free && scene.edges.len() >= scene.nodes.len() {
            let mut used = self.states;
            stages::compose(scene, o, &mut used, |trial| self.offer(scene, o, trial));
            self.states = used;
        }
        // A wide cyclic graph can fold badly if asked to fit the narrowest
        // possible column. Give a less extreme fold the first attempt.
        let expensive = self.states >= pairs;
        let intermediate = scene.edges.len() >= scene.nodes.len()
            && b.w > 1.35 * o.aspect() * b.h
            && (expensive || o.aspect() >= 1.);
        let first = if intermediate { 0.75 } else { 9. / 16. };
        // Reserve enough states for the same ordering (and one reflow)
        // at a new shape. A budget based on node count alone can cut
        // off a promising fold of a parallel bundle halfway through.
        let limit = self.entries[0]
            .layout
            .shape_search_states
            .max(pairs)
            .saturating_mul(2)
            .saturating_add(2);
        // Reserve up to four states for axis exchanges and a caption
        // wrap. Unspent ordering states can fund additional spacings.
        let ordering_budget = budget.saturating_sub(4);
        for aspect in [Some(first), Some(1.), None] {
            if self.states >= ordering_budget {
                break;
            }
            // Avoid repeating a dense ordering at every aspect. Even
            // the last few states can buy a different initial ordering.
            if busy {
                let measured = !full
                    && (o.aspect() >= 1.4 && !o.width_limited(b)
                        || wide && interrupted && o.aspect() >= 1.);
                let column = wide || o.aspect() < 0.85 && b.w > 1.4 * b.h;
                // At intermediate widths a series of forks can still
                // fold into two columns. Try the short square ordering
                // as well when labels interrupt several of the shafts.
                let probe = match aspect {
                    None => measured,
                    Some(1.) => !column && !measured || !wide && interrupted,
                    _ => column && !measured,
                };
                if !first_view || !probe {
                    continue;
                }
            } else if aspect.is_some() && !first_view {
                continue;
            } else if aspect.is_none() && first_view && expensive && self.best(o) != 0 {
                break;
            }
            self.states += 1;
            let mut probe = o.clone();
            if let Some(ratio) = aspect {
                probe.viewport = None;
                probe.target_aspect_ratio = ratio;
            }
            probe.shape_budget = limit.min(ordering_budget - self.states);
            if busy
                && aspect != Some(first)
                && (interrupted && aspect.is_some() || (0.85..2.).contains(&o.aspect()))
            {
                probe.shape_budget = probe.shape_budget.min(4 * pairs);
            }
            let Ok(l) = solve(scene, &probe, None) else {
                // The nested search cannot return its counter on error.
                self.states += probe.shape_budget;
                continue;
            };
            self.states += l.shape_search_states;
            self.offer(scene, o, l);
        }
        if free && o.width_limited(b) && self.entries[self.best(o)].text(o) < 9.5 {
            // Start with short runs. Wide silhouettes and captions on
            // opposing sides of a column can require more room on both
            // axes. Reserve the final state for a local caption break.
            let pitches = [
                (1.5, 0.625),
                (1.75, 0.625),
                (2., 0.625),
                (1.875, 0.875),
                (2.125, 0.875),
                (2.375, 0.875),
            ];
            for pitch in pitches {
                if self.states >= budget.saturating_sub(1) {
                    break;
                }
                self.states += 1;
                if let Some(trial) = stages::transpose(scene, o, &self.entries[0].layout, pitch) {
                    self.offer(scene, o, trial);
                }
            }
        }
        if o.polish_steps > 0 && typography::plain(scene) {
            let best = self.best(o);
            if let Some(trial) = energy::compress(scene, o, &self.entries[best].layout) {
                self.offer(scene, o, trial);
            }
            let best = self.best(o);
            if let Some(trial) = open_space(scene, o, &self.entries[best].layout) {
                self.offer(scene, o, trial);
            }
            let best = self.best(o);
            if self.states < budget
                && let Some(trial) =
                    typography::wrap_bottleneck(scene, o, &self.entries[best].layout)
            {
                self.states += 1;
                self.offer(scene, o, trial);
            }
        }
    }

    fn best(&self, o: &LayoutOptions) -> usize {
        let reference = o.reference();
        let base = &self.entries[0];
        let ceiling = base.score(&reference);
        let mut best = 0;
        for (i, trial) in self.entries.iter().enumerate().skip(1) {
            if self.reading.iter().any(|r| r.2 == Some(i))
                || !trial.usable(o, base)
                || trial.score(&reference) > ceiling + 1e-6
            {
                continue;
            }
            let current = &self.entries[best];
            let diff = trial.score(o) - current.score(o);
            if diff < -1e-6
                || (diff.abs() <= 1e-6
                    && (trial.text(o) > current.text(o) + 1e-6
                        || ((trial.text(o) - current.text(o)).abs() <= 1e-6
                            && trial.balance < current.balance)))
            {
                best = i;
            }
        }
        best
    }

    fn readable(&mut self, scene: &SceneGraph, o: &LayoutOptions) -> usize {
        let i = self.best(o);
        let base = &self.entries[i];
        if o.polish_steps == 0 || base.text(o) >= 9.5 {
            return i;
        }
        let wide = o.width_limited(base.frame);
        if let Some(&(_, _, index)) = self.reading.iter().find(|r| (r.0, r.1) == (i, wide)) {
            return index
                .filter(|&j| {
                    self.entries[j].beats(o, base) && self.entries[j].usable(o, &self.entries[0])
                })
                .unwrap_or(i);
        }
        let mut winner = None;
        if let Some(trial) = reading::refine(scene, o, base, &mut self.states)
            && trial.usable(o, &self.entries[0])
            && trial.preserves(scene, &self.entries[0])
        {
            winner = Some(self.entries.len());
            self.entries.push(trial);
        }
        self.reading.push((i, wide, winner));
        winner.unwrap_or(i)
    }

    fn output(&self, scene: &SceneGraph, o: &LayoutOptions) -> Layout {
        let mut out = self.entries[self.active].layout.clone();
        out.shape_search_states = self.states;
        out.cache_config = query_config(scene, o);
        out
    }
}

pub(super) fn repair_captions(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) -> bool {
    use crate::labels;
    if o.polish_steps == 0 {
        return false;
    }
    let mut changed = false;
    for i in 0..l.labels.len() {
        let p = &l.labels[i];
        let outward = parallel::inward(scene, l, p);
        if (p.callout
            || p.knockout
            || outward.is_some()
            || labels::detached(l, p)
            || labels::interrupted(l, p))
            && let Some(candidate) = labels::beside_run(scene, l, p, outward)
        {
            l.labels[i] = candidate;
            changed = true;
        }
    }
    changed
}

/// Spend spare height on a crowded vertical shaft, or spare width on a
/// horizontal one. Recompute captions after moving the whole band.
fn open_space(scene: &SceneGraph, o: &LayoutOptions, l: &Layout) -> Option<Layout> {
    use crate::labels;
    let count = |l: &Layout| {
        (
            labels::caption_defects(l),
            l.labels.iter().filter(|p| p.knockout).count(),
        )
    };
    let defects = count(l);
    if defects == ([0, 0, 0], 0) {
        return None;
    }
    let mut adjusted = l.clone();
    repair_captions(scene, o, &mut adjusted);
    if count(&adjusted) < defects {
        return Some(adjusted);
    }
    let frame = crate::render::bounds(scene, l);
    let horizontal = !o.width_limited(frame);
    let label = l.labels.iter().find(|p| {
        p.horizontal == horizontal
            && (p.callout || p.knockout || labels::detached(l, p) || labels::interrupted(l, p))
    })?;
    let cut = if horizontal {
        label.anchor.x
    } else {
        label.anchor.y
    };
    for amount in [o.grid, 2. * o.grid].into_iter().take(o.polish_steps) {
        let mut trial = crate::routing::stretch_band(scene, l, horizontal, cut, amount)?;
        let Ok(placed) = labels::place(scene, o, &trial) else {
            continue;
        };
        trial.labels = placed;
        repair_captions(scene, o, &mut trial);
        if count(&trial) < defects
            && o.page_scale(crate::render::bounds(scene, &trial)) >= o.page_scale(frame)
        {
            return Some(trial);
        }
    }
    None
}
