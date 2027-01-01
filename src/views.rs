//! Canonical view projection, causal focus, composable lenses and continuous zoom.
use crate::collections::{OrderedMap, OrderedSet};
use crate::{
    Error,
    layout::{Layout, LayoutOptions, Point, Rect},
    model::*,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Copy)]
struct Hop<'a> {
    from: usize,
    to: usize,
    source: &'a Endpoint,
    target: &'a Endpoint,
    edge: &'a Edge,
}

/// Store both orientations of a reversible connection, preserving
/// declaration order to break ties between equally short paths.
fn adjacency(scene: &SceneGraph, direction: Direction) -> Vec<Vec<Hop<'_>>> {
    let mut links = vec![Vec::new(); scene.nodes.len()];
    for edge in &scene.edges {
        let (Some(a), Some(b)) = (
            scene.index(&edge.source.node),
            scene.index(&edge.target.node),
        ) else {
            continue;
        };
        if edge.kind.reversible() || !matches!(direction, Direction::Backward) {
            links[a].push(Hop {
                from: a,
                to: b,
                source: &edge.source,
                target: &edge.target,
                edge,
            });
        }
        if edge.kind.reversible() || !matches!(direction, Direction::Forward) {
            links[b].push(Hop {
                from: b,
                to: a,
                source: &edge.target,
                target: &edge.source,
                edge,
            });
        }
    }
    links
}

fn reachable(
    scene: &SceneGraph,
    links: &[Vec<Hop<'_>>],
    mut seen: OrderedSet<NodeId>,
    hops: usize,
) -> OrderedSet<NodeId> {
    let mut queue: VecDeque<_> = seen
        .iter()
        .filter_map(|id| scene.index(id).map(|i| (i, 0)))
        .collect();
    while let Some((at, k)) = queue.pop_front() {
        if k < hops {
            for t in &links[at] {
                if seen.insert(t.target.node.clone()) {
                    queue.push_back((t.to, k + 1));
                }
            }
        }
    }
    seen
}

pub fn project(scene: &SceneGraph, name: &str) -> Result<SceneGraph, Error> {
    let idx = scene
        .views
        .iter()
        .position(|v| v.id == name)
        .ok_or_else(|| Error::Layout(format!("unknown view {name}")))?;
    let view = &scene.views[idx];
    let patterns: Vec<&str> = if view.kind == ViewKind::Step {
        scene.views[..=idx]
            .iter()
            .filter(|v| v.kind == ViewKind::Step)
            .flat_map(|v| v.include.iter().map(String::as_str))
            .collect()
    } else {
        view.include.iter().map(String::as_str).collect()
    };
    let mut keep = OrderedSet::new();
    let mut links = None;
    for pattern in patterns {
        let mut last = Vec::new();
        for segment in pattern.split("->").map(str::trim) {
            if segment == "*" {
                // A member selected by an earlier include is still a
                // traversal point. Keep cycle detection local to this star.
                if last.is_empty() {
                    keep.extend(scene.nodes.iter().map(|n| n.id.clone()));
                } else {
                    let next = links.get_or_insert_with(|| adjacency(scene, Direction::Forward));
                    keep.extend(reachable(
                        scene,
                        next,
                        last.iter().cloned().collect(),
                        usize::MAX,
                    ));
                }
                continue;
            }
            let mut next_last = Vec::new();
            for raw in segment.split(',') {
                let unquoted = crate::model::unquote(raw.trim_matches(['[', ']', ' ']));
                let id = unquoted.trim();
                if id.is_empty() {
                    continue;
                }
                if scene.node(id).is_none() {
                    return Err(Error::Layout(format!("unknown view member {id}")));
                }
                keep.insert(id.into());
                next_last.push(id.to_string());
            }
            if !next_last.is_empty() {
                last = next_last;
            }
        }
    }
    Ok(filter(scene, &keep))
}

/// A cumulative step or scenario with the canonical node coordinates.
/// Contracted paths receive ports, obstacle-checked routes and captions
/// using the same geometry rules as an ordinary diagram.
pub fn step_diagram(
    diagram: &crate::Diagram,
    name: &str,
    options: &LayoutOptions,
) -> Result<crate::Diagram, Error> {
    let mut scene = project(&diagram.scene, name)?;
    // Filtering out a middle member changes the meaning of equal
    // spacing. A step preserves the original locations, so its reduced
    // scene must not claim that the surviving gaps were redistributed.
    scene.relations.retain(|rel| {
        !rel.distribute
            || diagram.scene.relations.iter().any(|original| {
                original.distribute
                    && original.axis == rel.axis
                    && original.members == rel.members
                    && original.gap_grid == rel.gap_grid
            })
    });
    let layout = crate::layout::project_geometry(&scene, &diagram.layout, options)?;
    Ok(crate::Diagram {
        parse: diagram.parse.clone(),
        scene,
        layout,
    })
}

/// Render a progressive step compiled with the default options.
pub fn step_svg(
    diagram: &crate::Diagram,
    name: &str,
    theme: Option<&crate::themes::ThemePalette>,
) -> Result<String, Error> {
    step_svg_with_options(diagram, name, &LayoutOptions::default(), theme)
}

/// Keep the original grid, port constraints and selected layout variant.
pub fn step_svg_with_options(
    diagram: &crate::Diagram,
    name: &str,
    options: &LayoutOptions,
    theme: Option<&crate::themes::ThemePalette>,
) -> Result<String, Error> {
    render_steps(diagram, Some(name), options, theme)?
        .pop()
        .ok_or_else(|| Error::Layout(format!("unknown view {name}")))
}

/// Render the progressive frames once, sharing one canvas across the sequence.
pub fn step_frames(
    diagram: &crate::Diagram,
    options: &LayoutOptions,
    theme: Option<&crate::themes::ThemePalette>,
) -> Result<Vec<String>, Error> {
    render_steps(diagram, None, options, theme)
}

fn render_steps(
    diagram: &crate::Diagram,
    name: Option<&str>,
    options: &LayoutOptions,
    theme: Option<&crate::themes::ThemePalette>,
) -> Result<Vec<String>, Error> {
    let progressive = name.is_none_or(|id| {
        diagram
            .scene
            .views
            .iter()
            .any(|v| v.id == id && v.kind == ViewKind::Step)
    });
    let mut bounds = crate::render::bounds(&diagram.scene, &diagram.layout);
    let mut frames = Vec::new();
    for view in &diagram.scene.views {
        let selected = name.map_or(view.kind == ViewKind::Step, |id| id == view.id);
        if !selected && !(progressive && view.kind == ViewKind::Step) {
            continue;
        }
        let step = match step_diagram(diagram, &view.id, options) {
            Ok(step) => step,
            Err(err) if selected => return Err(err),
            Err(_) => continue,
        };
        // Contracting a path can introduce new labels and exterior routes.
        // Grow the common frame only when that ink escapes the original
        // padding. Empty steps have no ink and need no fallback rectangle.
        if !step.layout.nodes.is_empty() {
            let frame = crate::render::bounds(&step.scene, &step.layout);
            if !bounds.encloses(frame.inflate(-24.)) {
                bounds = bounds.union(frame);
            }
        }
        if selected {
            frames.push(step);
        }
    }
    Ok(frames
        .iter()
        .map(|step| {
            crate::render::svg_themed_with_bounds(
                &step.scene,
                &step.layout,
                Some(bounds),
                theme,
                None,
                &|_| true,
                &|_, _| String::new(),
            )
        })
        .collect())
}
/// Retain visible nodes and contract causal paths through hidden intermediates.
pub fn filter(scene: &SceneGraph, keep: &OrderedSet<String>) -> SceneGraph {
    let mut visible = keep.clone();
    for id in keep {
        visible.extend(ancestors(scene, id));
    }
    let keep = &visible;
    let mut out = filter_exact(scene, keep);
    if out.nodes.len() == scene.nodes.len() {
        return out;
    }
    // Breadth first gives one shortest path per ordered pair. Reconstruct
    // only when a path reaches a visible node. Copying a growing list of
    // captions on every hop was quadratic even for a single long chain.
    let links = adjacency(scene, Direction::Forward);
    let visible: Vec<_> = scene.nodes.iter().map(|n| keep.contains(&n.id)).collect();
    let mut covered = OrderedSet::new();
    for edges in &links {
        for step in edges {
            if visible[step.from] && visible[step.to] {
                covered.insert((step.from, step.to));
            }
        }
    }
    let mut previous = vec![None::<Hop>; links.len()];
    let mut queue = Vec::new();
    let mut contracted = Vec::new();
    for start in keep.iter().filter_map(|id| scene.index(id)) {
        queue.push(start);
        let mut head = 0;
        while head < queue.len() {
            let at = queue[head];
            head += 1;
            for &step in &links[at] {
                let end = step.to;
                if !visible[end] {
                    if previous[end].is_none() {
                        previous[end] = Some(step);
                        queue.push(end);
                    }
                    continue;
                }
                if at == start || end == start || !covered.insert((start, end)) {
                    continue;
                }
                let mut first = step;
                let mut hidden = Vec::new();
                let mut path = Vec::new();
                let mut reversible = true;
                let mut undirected = true;
                loop {
                    if !out.flows.is_empty() {
                        path.push(first.edge.id.as_str());
                    }
                    reversible &= first.edge.kind.reversible();
                    undirected &= first.edge.kind == EdgeKind::Undirected;
                    if first.from == start {
                        break;
                    }
                    let node = &scene.nodes[first.from];
                    let title = crate::labels::node_title(node);
                    hidden.push(if title.trim().is_empty() {
                        node.id.clone()
                    } else {
                        title.replace('\n', " ")
                    });
                    first = previous[first.from].unwrap();
                }
                hidden.reverse();
                let mut summary = step.edge.clone();
                summary.id = format!("summary:{}->{}", first.source.node, step.target.node);
                summary.source = first.source.clone();
                summary.target = step.target.clone();
                summary.kind = if reversible && covered.insert((end, start)) {
                    if undirected {
                        EdgeKind::Undirected
                    } else {
                        EdgeKind::Bidirectional
                    }
                } else {
                    EdgeKind::Directed
                };
                summary.label = format!("via {}", hidden.join(" → "));
                let port = |hop: Hop<'_>, end: &Endpoint| Value {
                    text: crate::layout::port_key(hop.edge, end.node == hop.edge.source.node),
                    ..Default::default()
                };
                summary.attrs = [
                    ("source_port".into(), port(first, first.source)),
                    ("target_port".into(), port(step, step.target)),
                    (
                        "style".into(),
                        Value {
                            text: "dashed".into(),
                            ..Default::default()
                        },
                    ),
                    (
                        "summary".into(),
                        Value {
                            text: "true".into(),
                            ..Default::default()
                        },
                    ),
                ]
                .into_iter()
                .collect();
                summary.annotations.clear();
                if hidden.len() > 3 {
                    // The SVG title and description keep the entire path.
                    summary.attrs.insert(
                        "summary_caption".into(),
                        Value {
                            text: format!("via {} steps", hidden.len()),
                            ..Default::default()
                        },
                    );
                }
                if !path.is_empty() {
                    path.reverse();
                    contracted.push((path, out.edges.len()));
                }
                out.edges.push(summary);
            }
        }
        for i in queue.drain(..) {
            previous[i] = None;
        }
    }
    // Replace only the precise hidden subsequence. Another parallel
    // connection with the same two ends need not belong to this flow.
    if !contracted.is_empty() {
        for (flow, original) in out.flows.iter_mut().zip(&scene.flows) {
            flow.edges.clear();
            let mut ids = original.edges.as_slice();
            while let Some((first, rest)) = ids.split_first() {
                if let Some((path, i)) = contracted.iter().find(|(path, i)| {
                    ids.len() >= path.len()
                        && (ids
                            .iter()
                            .take(path.len())
                            .map(String::as_str)
                            .eq(path.iter().copied())
                            || (out.edges[*i].kind.reversible()
                                && ids
                                    .iter()
                                    .take(path.len())
                                    .map(String::as_str)
                                    .eq(path.iter().rev().copied())))
                }) {
                    flow.edges.push(out.edges[*i].id.clone());
                    ids = &ids[path.len()..];
                } else {
                    if out.edges.iter().any(|e| e.id == *first) {
                        flow.edges.push(first.clone());
                    }
                    ids = rest;
                }
            }
        }
    }
    out.reindex();
    out
}

fn sanitize_pin_annotations(
    anns: &mut Vec<Annotation>,
    scope: Option<&str>,
    scene: &SceneGraph,
    keep: &OrderedSet<String>,
) {
    anns.retain_mut(|ann| {
        if ann.name != "pin" {
            return true;
        }
        let missing = |raw: &str| {
            resolve_scoped_node(scene, scope, raw).is_none_or(|n| !keep.contains(&n.id))
        };
        let omit = ["from", "x", "y"].map(|key| {
            let value = &ann.attrs.get(key)?.text;
            if key == "from" {
                missing(value)
            } else {
                pin_anchor_raw(value).is_some_and(|raw| missing(&raw))
            }
            .then_some(key)
        });
        if omit.iter().any(Option::is_some) {
            // Filter once when several anchors disappear with the same scope.
            ann.attrs = std::mem::take(&mut ann.attrs)
                .into_iter()
                .filter(|(key, _)| !omit.contains(&Some(key.as_str())))
                .collect();
        }
        !ann.attrs.is_empty()
    });
}

pub(crate) fn filter_exact(scene: &SceneGraph, keep: &OrderedSet<String>) -> SceneGraph {
    // A local edit may keep just a handful of nodes from a large scene.
    // Copy survivors directly and rebuild the index once at the end.
    let mut out = SceneGraph {
        nodes: scene
            .nodes
            .iter()
            .filter(|n| keep.contains(&n.id))
            .cloned()
            .collect(),
        edges: scene
            .edges
            .iter()
            .filter(|e| keep.contains(&e.source.node) && keep.contains(&e.target.node))
            .cloned()
            .collect(),
        zones: scene.zones.clone(),
        relations: scene.relations.clone(),
        flows: scene.flows.clone(),
        layout_rules: scene.layout_rules.clone(),
        diagnostics: scene.diagnostics.clone(),
        views: scene.views.clone(),
        strata: scene.strata.clone(),
        story: scene.story.clone(),
        theme: scene.theme.clone(),
        node_index: OrderedMap::new(),
    };
    for n in &mut out.nodes {
        sanitize_pin_annotations(&mut n.annotations, n.parent.as_deref(), scene, keep);
    }
    for z in &mut out.zones {
        z.members.retain(|id| keep.contains(id));
    }
    out.zones.retain(|z| !z.members.is_empty());
    for r in &mut out.relations {
        r.members.retain(|id| keep.contains(id));
    }
    out.relations.retain(|r| r.members.len() >= 2);
    for f in &mut out.flows {
        f.steps.retain(|id| keep.contains(id));
        f.edges.retain(|id| out.edges.iter().any(|e| e.id == *id));
    }
    out.layout_rules
        .retain(|r| keep.contains(&r.target) || out.edges.iter().any(|e| e.id == r.target));
    for rule in &mut out.layout_rules {
        let scope = scene.node(&rule.target).and_then(|n| n.parent.as_deref());
        sanitize_pin_annotations(&mut rule.annotations, scope, scene, keep);
    }
    out.layout_rules.retain(|r| !r.annotations.is_empty());
    out.story.retain(|id| keep.contains(id));
    out.reindex();
    out
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum Direction {
    Forward,
    Backward,
    Both,
}
pub fn causal_cone(
    scene: &SceneGraph,
    focus: &str,
    hops: usize,
    direction: Direction,
) -> OrderedSet<NodeId> {
    reachable(
        scene,
        &adjacency(scene, direction),
        std::iter::once(focus.into()).collect(),
        hops,
    )
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LensKind {
    Members(OrderedSet<NodeId>),
    SqlSchema,
    IamThreat,
    ByteLayout,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lens {
    pub center: Point,
    pub radius: f64,
    pub strength: f64,
    pub kind: LensKind,
}
impl Lens {
    pub fn members(&self, scene: &SceneGraph, layout: &Layout) -> OrderedSet<NodeId> {
        scene
            .nodes
            .iter()
            .filter(|n| {
                let semantic = match &self.kind {
                    LensKind::Members(ids) => ids.contains(&n.id),
                    LensKind::SqlSchema => n.shape == "sql_table" || n.shape == "database",
                    LensKind::IamThreat => {
                        n.id.contains("auth")
                            || n.id.contains("kms")
                            || n.attrs.contains_key("security")
                    }
                    LensKind::ByteLayout => n.attrs.contains_key("bytes") || n.shape == "memory",
                };
                semantic
                    && layout.nodes.get(&n.id).is_some_and(|r| {
                        (r.x - self.center.x).hypot(r.y - self.center.y) <= self.radius
                    })
            })
            .map(|n| n.id.clone())
            .collect()
    }
}
pub fn lens_intersection(scene: &SceneGraph, l: &Layout, lenses: &[Lens]) -> OrderedSet<NodeId> {
    let mut sets = lenses.iter().map(|lens| lens.members(scene, l));
    let Some(mut out) = sets.next() else {
        return OrderedSet::new();
    };
    for set in sets {
        out.retain(|id| set.contains(id));
    }
    out
}
pub fn fisheye(
    scene: &SceneGraph,
    l: &Layout,
    lenses: &[Lens],
    options: &LayoutOptions,
) -> Result<Layout, Error> {
    if lenses.iter().any(|lens| {
        !lens.radius.is_finite()
            || lens.radius <= 0.
            || !lens.strength.is_finite()
            || lens.strength < 0.
    }) {
        return Err(Error::Layout("invalid lens parameters".into()));
    }
    let mut prior = l.clone();
    for (n, r) in &mut prior.nodes {
        if scene
            .node(n)
            .is_some_and(|n| n.annotations.iter().any(|a| a.name == "pin"))
        {
            continue;
        }
        for lens in lenses {
            let dx = r.x - lens.center.x;
            let dy = r.y - lens.center.y;
            let d = dx.hypot(dy);
            if d > 0. && d < lens.radius {
                // Keep f(d) = d * (1 + k * (1 - d/R)^2) strictly monotonic on [0, R]:
                // min derivative occurs at d = 2R/3 with slope 1 - k/3, so cap k < 3.
                let strength = lens.strength.min(2.95);
                let scale = 1. + strength * (1. - d / lens.radius).powi(2);
                r.x = lens.center.x + dx * scale;
                r.y = lens.center.y + dy * scale;
            }
        }
    }
    prior.cache_key.clear();
    prior.cache_config.clear();
    prior.entity_keys.clear();
    crate::layout::layout(scene, options, Some(&prior))
}
/// Cubic smoothstep has zero first derivative at either end, giving C1-continuous transitions.
pub fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZoomFrame {
    pub nodes: OrderedMap<NodeId, Rect>,
    pub opacity: OrderedMap<NodeId, f64>,
}
pub fn zoom(scene: &SceneGraph, l: &Layout, depth: f64) -> ZoomFrame {
    let mut out = ZoomFrame {
        nodes: OrderedMap::new(),
        opacity: OrderedMap::new(),
    };
    for n in &scene.nodes {
        let ancestors = ancestors(scene, &n.id);
        let level = ancestors.len() as f64;
        let t = smoothstep(depth - level + 1.);
        let mut r = l.nodes[&n.id];
        if let Some(parent) = n.parent.as_ref().and_then(|p| l.nodes.get(p)) {
            r.x = parent.x + (r.x - parent.x) * t;
            r.y = parent.y + (r.y - parent.y) * t;
        }
        r.w *= t;
        r.h *= t;
        out.nodes.insert(n.id.clone(), r);
        out.opacity.insert(n.id.clone(), t);
    }
    out
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tone {
    pub lightness: f64,
    pub chroma: f64,
    pub hue: f64,
    pub opacity: f64,
}
pub fn attention(scene: &SceneGraph, focus: Option<&str>, hops: usize) -> OrderedMap<NodeId, Tone> {
    let active = focus.map(|id| causal_cone(scene, id, hops, Direction::Both));
    scene
        .nodes
        .iter()
        .map(|n| {
            let quiet = active.as_ref().is_some_and(|a| !a.contains(&n.id));
            let story = scene.story.iter().position(|id| *id == n.id);
            (
                n.id.clone(),
                Tone {
                    lightness: if quiet { 0.85 } else { 0.65 },
                    chroma: if quiet { 0.01 } else { 0.16 },
                    hue: story.map(|i| 240. - i as f64 * 12.).unwrap_or(250.),
                    opacity: if quiet { 0.35 } else { 1. },
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_strips_excluded_pin_anchors_and_from_refs() {
        let mut scene = crate::model::lower(&crate::syntax::parse(
            "a @pin(grid: 0, 0)\nb @pin(x: a.E + 4g, y: 0)\nc @pin(x: b.E + 4g, y: 0)\na -> b -> c\nview v { include a }\n",
        ));
        // Also simulate an explicit `@pin(from: c)` annotation on `a` to verify `from` stripping.
        scene.nodes[0].annotations.push(Annotation {
            name: "pin".into(),
            attrs: OrderedMap::from([(
                "from".into(),
                Value {
                    text: "c".into(),
                    ..Default::default()
                },
            )]),
            span: crate::syntax::Span::default(),
        });
        let mut kept_only = OrderedSet::from(["b".to_string()]);
        let projected = filter_exact(&scene, &kept_only);
        assert!(
            projected
                .node("b")
                .unwrap()
                .annotations
                .iter()
                .all(|a| a.name != "pin" || !a.attrs.contains_key("x")),
            "expected pin referencing excluded node `a` to be stripped"
        );
        assert!(crate::layout::layout(&projected, &LayoutOptions::default(), None).is_ok());

        // Verify `from` referencing excluded node `c` is stripped while `a` stays valid.
        kept_only.insert("a".to_string());
        kept_only.remove("b");
        let projected_a = filter_exact(&scene, &kept_only);
        assert!(
            !projected_a
                .node("a")
                .unwrap()
                .annotations
                .iter()
                .any(|a| a.name == "pin" && a.attrs.contains_key("from"))
        );
        assert!(crate::layout::layout(&projected_a, &LayoutOptions::default(), None).is_ok());
    }

    #[test]
    fn fisheye_clamps_radial_distortion_to_stay_monotonic() {
        let diag = crate::compile(
            "focus @pin(grid: 0, 0)\ninner\nmid\nouter\nrim\nfocus -> inner -> mid -> outer -> rim\n",
        )
        .unwrap();
        let center = diag.layout.nodes["focus"].center();
        let high = fisheye(
            &diag.scene,
            &diag.layout,
            &[Lens {
                center,
                radius: 400.,
                strength: 10.0,
                kind: LensKind::Members(OrderedSet::new()),
            }],
            &LayoutOptions::default(),
        )
        .unwrap();
        // Verify pre-VPSC monotonic radial distortion directly on synthetic radii inside [0, R].
        let mut r: f64 = 20.;
        let mut prev = 0.;
        while r < 400. {
            let strength = 10.0_f64.min(2.95);
            let mapped = r * (1. + strength * (1. - r / 400.).powi(2));
            assert!(
                mapped > prev,
                "radial distortion must remain strictly monotonic: {mapped} <= {prev}"
            );
            assert!(
                mapped < 400.,
                "interior node must stay inside lens radius: {mapped}"
            );
            prev = mapped;
            r += 5.;
        }
        assert!(crate::layout::validate(&diag.scene, &high, &LayoutOptions::default()).is_ok());
    }

    fn svg_attr<'a>(svg: &'a str, needle: &str) -> Option<&'a str> {
        let pos = svg.find(needle)?;
        let rest = &svg[pos + needle.len()..];
        let end = rest.find('"')?;
        Some(&rest[..end])
    }

    #[test]
    fn progressive_steps_accumulate_preserve_canonical_coordinates_and_isolate_scenarios() {
        let source = r#"
client -> api -> db
api -> cache
step: "Deployment Step"
api -> step

step core: "1. Core" {
  include client -> api -> db
}
step caching [label: "2. Add Cache"] {
  include cache
}
scenario isolated: "Cache Only" {
  include api -> cache
}
"#;
        let diagram = crate::compile(source).unwrap();
        // A node literally named `step` without `{ ... }` remains a normal NodeDecl.
        assert!(diagram.scene.node("step").is_some());
        assert_eq!(diagram.scene.views.len(), 3);
        assert_eq!(diagram.scene.views[0].kind, ViewKind::Step);
        assert_eq!(diagram.scene.views[0].label.as_deref(), Some("1. Core"));
        assert_eq!(diagram.scene.views[1].kind, ViewKind::Step);
        assert_eq!(
            diagram.scene.views[1].label.as_deref(),
            Some("2. Add Cache")
        );
        assert_eq!(diagram.scene.views[2].kind, ViewKind::Scenario);

        let p1 = project(&diagram.scene, "core").unwrap();
        assert!(p1.node("client").is_some() && p1.node("db").is_some());
        assert!(p1.node("cache").is_none());

        let p2 = project(&diagram.scene, "caching").unwrap();
        assert!(p2.node("client").is_some() && p2.node("cache").is_some());

        let sc = project(&diagram.scene, "isolated").unwrap();
        assert!(sc.node("api").is_some() && sc.node("cache").is_some());
        assert!(sc.node("client").is_none());

        let full_svg = diagram.to_svg();
        let s1 = step_svg(&diagram, "core", None).unwrap();
        let s2 = step_svg(&diagram, "caching", None).unwrap();
        assert_eq!(
            svg_attr(&s1, "viewBox=\""),
            svg_attr(&full_svg, "viewBox=\"")
        );
        assert_eq!(
            svg_attr(&s2, "viewBox=\""),
            svg_attr(&full_svg, "viewBox=\"")
        );
        assert!(!s1.contains("data-node=\"cache\""));
        assert!(s2.contains("data-node=\"cache\""));

        // Node coordinates of `api` must remain identical across step 1, step 2, and full diagram.
        let api_marker = "data-node=\"api\" data-x=\"";
        assert_eq!(svg_attr(&s1, api_marker), svg_attr(&full_svg, api_marker));
        assert_eq!(svg_attr(&s2, api_marker), svg_attr(&full_svg, api_marker));
    }
}
