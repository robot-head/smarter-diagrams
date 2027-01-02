//! Fit captions to the export frame. Line breaks change how much room a
//! route needs, so compare fully routed drawings before choosing a wrap.
use super::*;
use crate::labels::{connection_text, node_title, text_width, wrap_text};

const ENLARGE_BELOW: f64 = 12.;
const REFLOW_BELOW: f64 = 10.5;

/// Candidate widths for a single soft break in an edge caption.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptionWrap {
    #[default]
    Natural,
    Long,
    Compact,
}

/// Layout-owned typography. Source labels and accessible descriptions always
/// retain the original wording, including any explicit line breaks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Typography {
    pub wrap: CaptionWrap,
    pub enlarged: bool,
    /// Half-pixel increments beyond the ordinary 16px caption. The same
    /// increment applies to titles. Zero preserves older serialized layouts.
    #[serde(default, skip_serializing_if = "zero")]
    pub extra_half_steps: u8,
    /// Captions left intact, either to limit a repair to the cramped
    /// phrases or because all occurrences fit on their final straight runs.
    #[serde(default, skip_serializing_if = "OrderedSet::is_empty")]
    pub single_line: OrderedSet<String>,
}

fn zero(value: &u8) -> bool {
    *value == 0
}

impl Typography {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn caption_size(&self) -> f64 {
        if self.enlarged {
            16. + 0.5 * f64::from(self.extra_half_steps)
        } else {
            15.
        }
    }

    pub(crate) fn extra_clearance(&self, frame: Rect) -> bool {
        // At less than half scale, pixel rounding can close the last
        // gap between a round stroke cap and the text above it.
        self.enlarged || frame.h.max(frame.w / PAGE_ASPECT) > 2. * PAGE_HEIGHT
    }

    pub(crate) fn connection_text(&self, scene: &SceneGraph, edge: &Edge) -> String {
        let text = connection_text(scene, edge);
        self.soft_break(edge, &text).unwrap_or(text)
    }

    fn soft_break(&self, edge: &Edge, text: &str) -> Option<String> {
        let width = match self.wrap {
            CaptionWrap::Natural => return None,
            CaptionWrap::Long => 128.,
            CaptionWrap::Compact => 96.,
        };
        if text != edge.label || text.contains('\n') || self.single_line.contains(text) {
            return None;
        }
        let span = text_width(text);
        if span <= width {
            return None;
        }
        if !text.contains(' ') {
            return break_identifier(text, span);
        }
        // Only introduce a single soft break. Preserve repeated spaces,
        // unbreakable words, manual formatting and generated badges.
        let wrapped = wrap_text(text, width);
        (wrapped.split('\n').count() == 2
            && wrapped.replace('\n', " ") == text
            && text_width(&wrapped) <= 0.8 * span)
            .then_some(wrapped)
    }

    pub(super) fn reflow(&self, scene: &SceneGraph) -> Option<SceneGraph> {
        if self.wrap == CaptionWrap::Natural {
            return None;
        }
        let mut working = None;
        for (i, edge) in scene.edges.iter().enumerate() {
            if let Some(text) = self.soft_break(edge, &connection_text(scene, edge)) {
                working.get_or_insert_with(|| scene.clone()).edges[i].label = text;
            }
        }
        working
    }
}

impl Layout {
    // Ordinary node titles are set one pixel larger than captions. On
    // an unlabelled graph they determine the size of the visible type.
    pub(super) fn reading_size(&self) -> f64 {
        self.typography.caption_size() + if self.labels.is_empty() { 1. } else { 0. }
    }
}

/// Keep names intact unless even the normal 180px line is too narrow.
/// At a field separator or a lower-to-upper case change the two spans
/// can concatenate exactly, with no inserted space or hyphen.
fn break_identifier(s: &str, width: f64) -> Option<String> {
    if !(180. < width && width <= 360.)
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.'))
    {
        return None;
    }
    let (i, _) = s
        .as_bytes()
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| {
            matches!(pair[0], b'_' | b'.') && pair[1].is_ascii_alphabetic()
                || pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase()
        })
        .map(|(i, _)| {
            let (a, b) = s.split_at(i + 1);
            (i + 1, text_width(a).max(text_width(b)))
        })
        .filter(|&(_, span)| span <= 180. && span <= 0.8 * width)
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    Some(format!("{}\n{}", &s[..i], &s[i..]))
}

pub(super) fn plain(scene: &SceneGraph) -> bool {
    scene.flows.is_empty()
        && scene.strata.is_empty()
        && scene.zones.is_empty()
        && scene.nodes.iter().all(|n| {
            !n.container
                && n.parent.is_none()
                && n.ports.is_empty()
                && !is_record_shape(&n.shape)
                && !crate::shapes::circular(&n.shape)
                && !crate::highlight::has_code_blocks(&n.label)
        })
        && scene.edges.iter().all(|e| !e.attrs.contains_key("summary"))
}

/// Width needed to keep a title inside the silhouette, including the
/// sloping walls at both the first and the last baseline.
pub(super) fn needed_width(n: &Node, h: f64, size: f64) -> f64 {
    let text = node_title(n);
    let height = 20. * text.split('\n').count() as f64 + 4.;
    if height > h {
        return f64::INFINITY;
    }
    let width = text_width(&text) * (size + 1.) / 15. + 4.;
    match n.shape.as_str() {
        "diamond" | "decision" => width / (1. - height / h),
        "cache" => width + 10. * (1. + height / h),
        shape => width + crate::shapes::title_gutter(shape),
    }
}

/// Spend only the available padding. Check every caption and title so the
/// whole diagram can use one type scale, including the sloped silhouettes.
pub(super) fn room_for_type(scene: &SceneGraph, l: &Layout) -> bool {
    let steps = l.typography.extra_half_steps;
    let size = 16. + 0.5 * f64::from(steps);
    steps <= 3
        && plain(scene)
        && l.labels
            .iter()
            .all(|p| text_width(&p.text) * size / 15. + 4. <= p.bounds.w + 1e-6)
        && scene.nodes.iter().all(|n| {
            let r = l.nodes[&n.id];
            needed_width(n, r.h, size) <= r.w + 1e-6
        })
}

// A prior viewport layout may also be the starting point for a drag.
// Back off in half steps if the text or its available space has changed.
pub(super) fn retain_type(scene: &SceneGraph, l: &mut Layout) {
    let steps = l.typography.extra_half_steps;
    while l.typography.enlarged && !room_for_type(scene, l) {
        if l.typography.extra_half_steps == 0 {
            l.typography.enlarged = false;
            break;
        }
        l.typography.extra_half_steps -= 1;
    }
    if steps != l.typography.extra_half_steps && steps > 0 {
        let size = l.typography.caption_size();
        for p in &mut l.labels {
            p.bounds.w = p.bounds.w.min(crate::labels::caption_width(
                scene, &p.feature, &p.text, size,
            ));
        }
    }
}

pub(super) fn fit(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) -> (f64, bool) {
    let frame = crate::render::bounds(scene, l);
    let scale = o.page_scale(frame);
    let size = if l.labels.is_empty() { 16. } else { 15. };
    l.typography.enlarged = size * scale < ENLARGE_BELOW && room_for_type(scene, l);
    (l.reading_size() * scale, o.width_limited(frame))
}

fn short_gap(l: &Layout, p: &crate::labels::LabelPlacement) -> bool {
    p.knockout
        && !p.horizontal
        && l.routes
            .get(&p.feature)
            .is_some_and(|r| !crate::labels::roomy_gap(r, p))
}

fn needs_repair(l: &Layout) -> bool {
    l.labels
        .iter()
        .any(|p| p.callout || crate::labels::interrupted(l, p))
}

/// A wide neighbor can leave enough space for a shorter phrase on one
/// line. Keep the anchor and the gap to its shaft. A repeated caption
/// should look the same on every route.
fn rejoin(scene: &SceneGraph, o: &LayoutOptions, l: &mut Layout) {
    let mut phrases = Vec::new();
    for (i, p) in l.labels.iter().enumerate() {
        if p.text.contains('\n')
            && let Some(e) = scene.edge(&p.feature)
            && p.text != connection_text(scene, e)
        {
            phrases.push((&e.label, i));
        }
    }
    if phrases.is_empty() {
        return;
    }
    phrases.stable_sort_by_key(|&(text, _)| text);
    let mut trial = l.clone();
    for group in phrases.chunk_by(|a, b| a.0 == b.0) {
        let text = group[0].0;
        let width = text_width(text);
        let fits = group.iter().all(|&(_, i)| {
            let p = &l.labels[i];
            p.horizontal
                && !p.knockout
                && !p.callout
                && (p.anchor.x - p.bounds.x).abs() < 1e-6
                && crate::routing::coalesced(&l.routes[&p.feature].points)
                    .windows(2)
                    .any(|s| {
                        (s[0].y - p.anchor.y).abs() < 1e-6
                            && (s[1].y - p.anchor.y).abs() < 1e-6
                            && s[0].x.min(s[1].x) + width * 0.5 <= p.anchor.x
                            && s[0].x.max(s[1].x) - width * 0.5 >= p.anchor.x
                    })
        });
        if !fits {
            continue;
        }
        for &(_, i) in group {
            let p = &mut trial.labels[i];
            p.text.clone_from(text);
            let height = crate::labels::text_height(text);
            p.bounds.y += (p.anchor.y - p.bounds.y).signum() * (p.bounds.h - height) * 0.5;
            p.bounds.h = height;
            p.bounds.w = width + 2. * crate::labels::CAPTION_PADDING;
        }
        if crate::labels::placements_clear(scene, &trial)
            && (!trial.typography.enlarged || room_for_type(scene, &trial))
            && group.iter().all(|&(_, i)| {
                let p = &trial.labels[i];
                !crate::labels::interrupted(&trial, p) && !crate::labels::detached(&trial, p)
            })
        {
            trial.typography.single_line.insert(text.clone());
        } else {
            for &(_, i) in group {
                trial.labels[i] = l.labels[i].clone();
            }
        }
    }
    if !trial.typography.single_line.is_empty()
        && validate(scene, &trial, o).is_ok()
        && energy::evaluate(scene, o, &trial).total()
            <= energy::evaluate(scene, o, l).total() + 1e-6
    {
        let copy = trial.typography.reflow(scene);
        if copy.is_none() {
            trial.typography.wrap = CaptionWrap::Natural;
            trial.typography.single_line.clear();
        }
        trial.entity_keys = query_keys(copy.as_ref().unwrap_or(scene), o).0;
        *l = trial;
    }
}

/// Probe only the column that prevents the limiting dimension shrinking.
/// Removing text from the projection reveals every strip of straight wire
/// otherwise free to contract. All labels covering the chosen strip have
/// to move together, even when only one of them is at the outer edge.
pub(super) fn wrap_bottleneck(scene: &SceneGraph, o: &LayoutOptions, l: &Layout) -> Option<Layout> {
    let frame = crate::render::bounds(scene, l);
    if l.typography.wrap != CaptionWrap::Natural
        || !o.width_limited(frame)
        || o.page_scale(frame) >= 1.
    {
        return None;
    }
    let mut style = Typography {
        wrap: CaptionWrap::Compact,
        ..Default::default()
    };
    let wrapped = style.reflow(scene)?;
    let mut trial = l.clone();
    trial.labels.clear();
    let spaces = energy::cuts(scene, o, &trial, true, o.stub + o.margin * 0.5);
    let mut saving = 0.;
    let mut band = (0., 0.);
    for p in &l.labels {
        let Some(e) = wrapped.edge(&p.feature) else {
            continue;
        };
        if !e.label.contains('\n') || e.label == p.text {
            continue;
        }
        let width = text_width(&p.text) - text_width(&e.label);
        let (lo, hi) = (p.bounds.left(), p.bounds.right());
        let edge = frame.w / 2. - crate::render::EXPORT_PADDING.0 / 2.;
        if !p.horizontal
            && (lo <= frame.x - edge + o.margin || hi >= frame.x + edge - o.margin)
            && width > saving
        {
            saving = width;
            band = (lo, hi);
        }
        if p.horizontal {
            for &(x, span) in &spaces {
                let saved = width.min(hi.min(x + span) - lo.max(x));
                if saved > saving {
                    saving = saved;
                    band = (x, x + span);
                }
            }
        }
    }
    if saving < o.grid {
        return None;
    }
    for (e, folded) in scene.edges.iter().zip(&wrapped.edges) {
        if folded.label != e.label
            && !l
                .labels
                .iter()
                .any(|p| p.text == e.label && p.bounds.left() < band.1 && band.0 < p.bounds.right())
        {
            style.single_line.insert(e.label.clone());
        }
    }
    let measured = style.reflow(scene)?;
    trial.typography = style;
    trial.labels = crate::labels::place(scene, o, &trial).ok()?;
    trial.typography.enlarged = room_for_type(scene, &trial);
    viewport::repair_captions(scene, o, &mut trial);
    trial.entity_keys = query_keys(&measured, o).0;
    if let Some(tighter) = energy::compress(scene, o, &trial) {
        trial = tighter;
    }
    rejoin(scene, o, &mut trial);
    let gain = trial.reading_size() * o.page_scale(crate::render::bounds(scene, &trial))
        - l.reading_size() * o.page_scale(frame);
    (gain >= 0.35 && gaps(&trial) <= gaps(l)).then_some(trial)
}

fn gaps(l: &Layout) -> usize {
    l.labels.iter().filter(|p| p.knockout).count()
}

fn prefer(
    scene: &SceneGraph,
    o: &LayoutOptions,
    best: &Layout,
    trial: &Layout,
    marginal: bool,
    focused: bool,
) -> bool {
    let cost = energy::evaluate(scene, o, best);
    let work = energy::evaluate(scene, o, trial);
    // For a marginal size gain, require a clearer attachment. Breaking
    // words throughout the diagram to clear one short inline gap is
    // worthwhile only if the new arrangement also removes turns.
    if marginal
        && crate::labels::caption_defects(trial) >= crate::labels::caption_defects(best)
        && (!focused && work.bends >= cost.bends
            || gaps(trial) >= gaps(best)
            || trial.labels.iter().any(|p| short_gap(trial, p)))
    {
        return false;
    }
    // On an interrupted pair allow both captions to slide along their
    // lines. Don't pay for more lost ink just to save a bend on the
    // first wrap. A tighter wrap may clear both lines.
    let mut slack = 0.5 * o.weights.pill;
    if parallel::has_gap(scene, trial) {
        slack = slack.min(2. * o.weights.centeredness);
    }
    // A shorter distance between endpoints can increase relative
    // stretch. The savings on captions must cover the entire detour.
    let paid =
        work.detours + work.captions < cost.detours + cost.captions && gaps(trial) <= gaps(best);
    let route_ok = if work.bends <= cost.bends {
        work.detours <= cost.detours + 1e-6
            || (paid
                && crate::labels::caption_defects(trial)[0]
                    < crate::labels::caption_defects(best)[0])
    } else {
        // A long, narrow page can fit another fold. Require a large
        // improvement at export size and keep all the original gaps
        // and defects as upper bounds.
        let extent = |l: &Layout| o.page_extent(crate::render::bounds(scene, l));
        paid && large_fit_gain(extent(best), extent(trial))
    };
    route_ok
        && work.direction <= cost.direction
        && work.captions <= cost.captions + slack
        && (work.bends < cost.bends
            || gaps(trial) <= gaps(best)
            || crate::labels::caption_defects(trial) < crate::labels::caption_defects(best))
        && work.total() < cost.total() - 1e-6
        && drawing_defects(scene, o, trial)
            .into_iter()
            .zip(drawing_defects(scene, o, best))
            .all(|(a, b)| a <= b)
}

pub(super) fn layout_with_fit(
    scene: &SceneGraph,
    o: &LayoutOptions,
    previous: Option<&Layout>,
) -> Result<Layout, Error> {
    let solve = |s: &SceneGraph, options: &LayoutOptions| {
        layout_pass(s, options, previous, 1., Packing::Normal, Sizing::Minimum)
    };
    let enabled = o.explore_candidates && o.shape_budget > 0 && o.max_layer_width == 0;
    // A change to the set of leaves invalidates the whole port assignment.
    // Rebuild the rows about the original junction, including when an edit
    // connects a previously isolated leaf. Keep authored placements fixed.
    if let Some(prior) = previous
        && enabled
        && prior.routes.len() != scene.edges.len()
        && (3..32).contains(&scene.edges.len())
        && scene.edges.len() + 1 == scene.nodes.len()
        && let Some(hub) = fans::hub(scene)
        && let Some(old) = prior.nodes.get(hub)
        && scene.relations.is_empty()
        && scene.layout_rules.is_empty()
        && plain(scene)
        && scene.nodes.iter().all(|n| {
            n.annotations.is_empty()
                && scene
                    .edges
                    .iter()
                    .any(|e| e.source.node == n.id || e.target.node == n.id)
        })
        && scene.edges.iter().all(|e| {
            !e.kind.reversible()
                && e.annotations.is_empty()
                && e.source.constraint == PortConstraint::Free
                && e.target.constraint == PortConstraint::Free
        })
        && let Ok(mut trial) = automatic(scene, o)
    {
        translate_to(&mut trial, hub, old.center());
        trial.stability = stability(scene, prior, &trial);
        if validate(scene, &trial, o).is_ok() {
            return Ok(trial);
        }
    }
    // During a drag keep the line breaks used to measure the existing
    // drawing. The cache keys record those same measured dimensions.
    if let Some(prior) = previous.filter(|p| enabled && !p.typography.is_default())
        && plain(scene)
    {
        let copy = prior.typography.reflow(scene);
        if let Ok(mut l) = solve(copy.as_ref().unwrap_or(scene), o) {
            l.typography = if copy.is_some() {
                prior.typography.clone()
            } else {
                Typography::default()
            };
            l.typography.enlarged = prior.typography.enlarged;
            l.typography.extra_half_steps = prior.typography.extra_half_steps;
            retain_type(scene, &mut l);
            if copy.is_none() || crate::labels::captions_match(scene, &l, o) {
                return Ok(l);
            }
        }
    }
    if !enabled
        || previous.is_some()
        || scene.edges.is_empty()
        || !scene.relations.is_empty()
        || scene.nodes.iter().any(|n| !n.annotations.is_empty())
        || scene.edges.iter().any(|e| !e.annotations.is_empty())
    {
        return solve(scene, o);
    }
    if !plain(scene) {
        // A responsive group may use different port rows on a folded
        // line. Restore them only for an exact, validated set of pins.
        if o.viewport.is_some()
            && !scene.layout_rules.is_empty()
            && scene.nodes.iter().any(|n| n.container)
            && scene.nodes.iter().all(|n| n.ports.is_empty())
            && scene.strata.is_empty()
            && scene.zones.is_empty()
            && scene.flows.is_empty()
            && let Some(saved) = reopen(scene, o)
        {
            return Ok(saved);
        }
        return solve(scene, o);
    }
    if scene.edges.iter().any(|e| {
        e.source.constraint != PortConstraint::Free || e.target.constraint != PortConstraint::Free
    }) {
        let mut l = solve(scene, o)?;
        if fans::fixed_face(scene) {
            fit(scene, o, &mut l);
        }
        return Ok(l);
    }
    if scene.layout_rules.is_empty() {
        automatic(scene, o)
    } else if let Some(saved) = reopen(scene, o) {
        Ok(saved)
    } else {
        solve(scene, o)
    }
}

fn translate_to(l: &mut Layout, id: &str, center: Point) {
    let origin = l.nodes[id];
    let delta = Point::new(center.x - origin.x, center.y - origin.y);
    let key = std::mem::take(&mut l.cache_key);
    crate::spatial::translate(l, |_| delta);
    l.cache_key = key;
}

fn small(scene: &SceneGraph) -> bool {
    scene.nodes.len() <= 32 && scene.edges.len() <= 2 * scene.nodes.len()
}

/// A gesture records centers, dimensions and the moved caption. Replay
/// the automatic port rows and line breaks when every center is fixed.
/// Check all authored constraints before reusing even an exact match.
fn reopen(scene: &SceneGraph, o: &LayoutOptions) -> Option<Layout> {
    if !small(scene)
        || scene
            .layout_rules
            .iter()
            .flat_map(|r| &r.annotations)
            .any(|a| !matches!(a.name.as_str(), "label" | "pin"))
    {
        return None;
    }
    let annotations: Vec<_> = scene
        .nodes
        .iter()
        .map(|n| effective_annotations(scene, &n.id, &n.annotations, o.variant.as_deref()))
        .collect();
    let pins = position_pins(scene, &annotations, o).ok()?.pins;
    if pins.iter().any(|(x, y)| x.is_none() || y.is_none()) {
        return None;
    }
    let mut free = scene.clone();
    free.layout_rules.clear();
    // Recreate the same measured layout, including any composed fork
    // or focused wrap. Clearing the rules above terminates the replay.
    let mut seed = super::layout(&free, o, None).ok()?;
    let copy = seed.typography.reflow(scene);
    let measured = copy.as_ref().unwrap_or(scene);
    translate_to(
        &mut seed,
        &scene.nodes[0].id,
        Point::new(pins[0].0?, pins[0].1?),
    );
    let mut l = if validate_geometry(scene, &seed, o).is_ok() {
        seed.labels = crate::labels::place_with_prior(scene, o, &seed, Some(&seed)).ok()?;
        (seed.entity_keys, seed.cache_config) = query_keys(measured, o);
        seed
    } else {
        if seed.typography.is_default() {
            return None;
        }
        // Recompute ports when the saved centers include a node move.
        let mut l = layout_pass(
            measured,
            o,
            Some(&seed),
            1.,
            Packing::Normal,
            Sizing::Minimum,
        )
        .ok()?;
        l.typography = seed.typography;
        l.stability = StabilityMetrics::default();
        l.shape_search_states += seed.shape_search_states;
        if l.shape_search_states > o.shape_budget {
            return None;
        }
        l
    };
    retain_type(scene, &mut l);
    validate(scene, &l, o).ok()?;
    Some(l)
}

fn automatic(scene: &SceneGraph, o: &LayoutOptions) -> Result<Layout, Error> {
    let mut retry = None;
    let mut best = fit_captions(scene, o, &mut retry)?;
    fans::align_fold(scene, o, &mut best);
    parallel::uncover(scene, o, &mut best, o.shape_budget);
    // A different wrap can hide more of a shorter shaft. Retry that
    // wrap only after the ordinary search, using the remaining budget.
    // Spending even one state earlier can change the final routing pass.
    if let Some(mut trial) = retry
        && best.shape_search_states < o.shape_budget
    {
        let size = |l: &Layout| l.reading_size() * o.page_scale(crate::render::bounds(scene, l));
        trial.shape_search_states = best.shape_search_states;
        parallel::uncover(scene, o, &mut trial, o.shape_budget);
        best.shape_search_states = trial.shape_search_states;
        if size(&trial) > size(&best)
            && gaps(&trial) <= gaps(&best)
            && prefer(scene, o, &best, &trial, false, false)
            && validate(scene, &trial, o).is_ok()
        {
            trial.cache_config = best.cache_config;
            return Ok(*trial);
        }
    }
    Ok(best)
}

fn fit_captions(
    scene: &SceneGraph,
    o: &LayoutOptions,
    retry: &mut Option<Box<Layout>>,
) -> Result<Layout, Error> {
    let mut best = layout_pass(scene, o, None, 1., Packing::Normal, Sizing::Automatic)?;
    let (mut size, wide) = fit(scene, o, &mut best);
    // On a small page even 0.4 px can be a large fraction of a letter.
    // Compare every wrap with the original, so an intermediate width
    // cannot rule out a better fit at the next width.
    let target = size + 0.4_f64.min(0.04 * size);
    if best.labels.is_empty() || !small(scene) {
        return Ok(best);
    }
    let cramped = best.labels.iter().any(|p| short_gap(&best, p));
    if !wide && !cramped && !needs_repair(&best) {
        return Ok(best);
    }
    // Once the normal page fit has been considered, try a short
    // vertical link again with only the problem phrases broken.
    // A parallel fan can turn a cheap placement into a lengthy search
    // for each narrower text width. When all captions are already clear,
    // give a reflow the initial search effort or one pass over node pairs.
    let limit = if scene.edges.len() >= scene.nodes.len()
        && fans::hub(scene).is_some()
        && !cramped
        && !needs_repair(&best)
    {
        best.shape_search_states.max(scene.nodes.len().pow(2))
    } else {
        o.shape_budget
    };
    // Reserve a sweep when a second search of equal length still fits
    // or when even one more round of swaps is too expensive. In between,
    // preserve the cooling schedule for the last full attempt.
    let n = scene.nodes.len();
    let swaps = n * n.saturating_sub(1) / 2;
    let mut retry_size = target;
    let mut last = None;
    for (wrap, focused) in [
        (CaptionWrap::Long, false),
        (CaptionWrap::Compact, false),
        (CaptionWrap::Compact, true),
    ] {
        if best.shape_search_states >= o.shape_budget {
            break;
        }
        if !focused && size >= REFLOW_BELOW && !needs_repair(&best) {
            continue;
        }
        let mut style = Typography {
            wrap,
            ..Default::default()
        };
        if focused {
            if !cramped || best.typography.wrap != CaptionWrap::Natural {
                break;
            }
            for e in &scene.edges {
                if style.soft_break(e, &connection_text(scene, e)).is_some()
                    && !best
                        .labels
                        .iter()
                        .any(|p| p.text == e.label && short_gap(&best, p))
                {
                    style.single_line.insert(e.label.clone());
                }
            }
        }
        let Some(copy) = style.reflow(scene) else {
            continue;
        };
        if !focused
            && last.as_ref().is_some_and(|s: &SceneGraph| {
                s.edges
                    .iter()
                    .zip(&copy.edges)
                    .all(|(a, b)| a.label == b.label)
            })
        {
            continue;
        }
        // Clearing an obstruction may need a different port and a
        // shorter caption together. Keep the existing arrangement in
        // contention before trying a new one measured at this width.
        for local in [true, false] {
            let mut available = o.shape_budget;
            let left = available.saturating_sub(best.shape_search_states);
            if (left < swaps || left >= best.shape_search_states + parallel::SWEEP)
                && parallel::has_gap(scene, &best)
            {
                available = available.saturating_sub(parallel::SWEEP);
            }
            if best.shape_search_states >= available {
                break;
            }
            let mut trial = if local {
                if !focused && !needs_repair(&best) {
                    continue;
                }
                best.shape_search_states += 1;
                let mut trial = best.clone();
                trial.typography = style.clone();
                let Ok(labels) = crate::labels::place(scene, o, &trial) else {
                    continue;
                };
                trial.labels = labels;
                let cost = routing_cost(scene, o, &trial);
                crate::routing::improve_attachments(scene, o, &mut trial, Some(cost));
                fit_short_captions(scene, o, &mut trial, true);
                trial.entity_keys = query_keys(&copy, o).0;
                trial
            } else {
                best.shape_search_states += 1;
                let options = LayoutOptions {
                    shape_budget: limit.min(available - best.shape_search_states),
                    ..o.clone()
                };
                let sizing = Sizing::Reflow {
                    direction_limit: fans::direction_cost(scene, &best, o),
                };
                let Ok(mut trial) = layout_pass(&copy, &options, None, 1., Packing::Normal, sizing)
                else {
                    // Failed solves do not return their counters.
                    best.shape_search_states = available;
                    break;
                };
                best.shape_search_states += trial.shape_search_states;
                trial.typography = style.clone();
                trial
            };
            let (new_size, _) = fit(scene, o, &mut trial);
            if new_size < size {
                continue;
            }
            if !prefer(scene, o, &best, &trial, new_size < target, focused) {
                // Keep only the best projected size. A provisional win
                // here could hide a clearer solution at the next width.
                if !local && !focused && new_size >= retry_size && parallel::has_gap(scene, &trial)
                {
                    retry_size = new_size;
                    *retry = Some(Box::new(trial));
                }
                continue;
            }
            if validate(scene, &trial, o).is_ok() {
                trial.cache_config = std::mem::take(&mut best.cache_config);
                trial.shape_search_states = best.shape_search_states;
                best = trial;
                size = new_size;
            }
        }
        last = Some(copy);
    }
    if best.typography.wrap != CaptionWrap::Natural {
        rejoin(scene, o, &mut best);
    }
    // Prefer a natural reflow to moving a second connection. If even
    // the best text layout needs a leader, try sharing the clearance.
    if let Some(mut trial) = best
        .labels
        .iter()
        .filter(|p| p.callout && p.horizontal)
        .find_map(|p| crate::routing::separate_captions(scene, o, &best, p))
        && let Ok(labels) = crate::labels::place(scene, o, &trial)
    {
        trial.labels = labels;
        let (new_size, _) = fit(scene, o, &mut trial);
        let defects = crate::labels::caption_defects(&best);
        if crate::labels::caption_defects(&trial)[1] < defects[1]
            && new_size >= size
            && energy::improves(
                scene,
                &trial,
                energy::evaluate(scene, o, &trial),
                &energy::evaluate(scene, o, &best),
                defects,
            )
            && validate(scene, &trial, o).is_ok()
        {
            best = trial;
        }
    }
    Ok(best)
}
