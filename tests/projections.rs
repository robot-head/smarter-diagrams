//! Projection must preserve the connections a reader can follow in the source.
use smarter_diagrams::{
    compile, layout,
    model::{self, EdgeKind},
    syntax,
    views::{self, Direction},
};
use std::collections::BTreeSet;

#[test]
fn every_shipped_example_and_its_named_views_compile() {
    let opts = Default::default();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "diagram") {
            continue;
        }
        count += 1;
        let d = compile(&std::fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|e| panic!("{} {e}", path.display()));
        for v in &d.scene.views {
            let result = if v.kind == model::ViewKind::View {
                views::project(&d.scene, &v.id).and_then(|s| layout::layout(&s, &opts, None))
            } else {
                views::step_diagram(&d, &v.id, &opts).map(|step| step.layout)
            };
            result.unwrap_or_else(|e| panic!("{} / {} {e}", path.display(), v.id));
        }
    }
    assert!(count > 0);
}

#[test]
fn playback_uses_the_projected_path_and_only_numbers_completed_steps() {
    let d = compile(
        "a -> hop -> b; b -> c: store; c -> d
        flow f { a -> hop -> b -> c -> d }
        step path { include a, b, c, d }",
    )
    .unwrap();
    let step = views::step_diagram(&d, "path", &Default::default()).unwrap();
    let flow = &step.scene.flows[0];
    assert_eq!(flow.steps, ["a", "b", "c", "d"]);
    assert_eq!(flow.edges, ["summary:a->b", "b->c", "c->d"]);
    let frame =
        |i| smarter_diagrams::render::flow_frame_svg(&step.scene, &step.layout, "f", i).unwrap();
    let first = frame(0);
    let last = frame(2);
    assert!(first.contains("1 · via hop"));
    assert!(first.contains(">store<"));
    assert!(!first.contains("2 · store"));
    assert!(!first.contains("data-label=\"c-&gt;d\""));
    assert!(last.contains("2 · store"));
    assert!(last.contains("data-label=\"c-&gt;d\""));
    assert_eq!(
        first.split("viewBox=\"").nth(1).unwrap().split('"').next(),
        last.split("viewBox=\"").nth(1).unwrap().split('"').next()
    );
}

#[test]
fn identifiers_select_one_flow_and_one_view_unambiguously() {
    assert!(compile("a -> b; flow f { a -> b }; flow f { a -> b }").is_err());
    assert!(compile("a; view v { include a }; step v { include a }").is_err());
}

#[test]
fn a_flow_honors_ports_sides_and_direction() {
    let d = compile(
        "a.E#one -> b.W#red: request
        a.E#two -> b.W#blue: reply
        flow plan { a#two -> b#blue }",
    )
    .unwrap();
    assert_eq!(d.scene.flows[0].edges, [d.scene.edges[1].id.clone()]);
    assert!(
        d.layout
            .labels
            .iter()
            .any(|l| l.feature == d.scene.edges[1].id && l.text.contains("1 · reply"))
    );
    let d = compile("a.E -> b.W; a.S -> b.N; flow plan { a.S -> b }").unwrap();
    assert_eq!(d.scene.flows[0].edges, [d.scene.edges[1].id.clone()]);
    assert!(compile("a.E#one -> b; flow plan { a#two -> b }").is_err());
    assert!(compile("a -> b; flow plan { b -> a }").is_err());
    let d = compile("a.E#one <-> b.W#two; flow plan { b#two -> a#one }").unwrap();
    assert_eq!(d.scene.flows[0].steps, ["b", "a"]);
    assert_eq!(d.scene.flows[0].edges, [d.scene.edges[0].id.clone()]);
    let s = model::lower(&syntax::parse("a; flow bad { a -> missing }"));
    assert!(s.node("missing").is_none());
    assert!(!s.diagnostics.is_empty());
}

#[test]
fn stars_and_focus_use_the_same_reachability_as_the_arrows() {
    let d = compile(
        "start -> a; b <-> a; c -- b; c ==> end; spare
        view down { include a -> * }",
    )
    .unwrap();
    let keep = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
    let v = views::project(&d.scene, "down").unwrap();
    assert_eq!(
        v.nodes
            .iter()
            .map(|n| n.id.clone())
            .collect::<BTreeSet<_>>(),
        keep(&["a", "b", "c", "end"])
    );
    assert_eq!(
        views::causal_cone(&d.scene, "a", 2, Direction::Forward),
        keep(&["a", "b", "c"])
    );
    assert_eq!(
        views::causal_cone(&d.scene, "c", 3, Direction::Backward),
        keep(&["a", "b", "c", "start"])
    );
    assert_eq!(
        views::causal_cone(&d.scene, "a", 1, Direction::Both),
        keep(&["a", "b", "start"])
    );
}

#[test]
fn contracted_paths_keep_their_outside_endpoints() {
    let d = compile(
        "a.E#out -> middle.W; middle.E -> c.W#input
        step first { include a, c }",
    )
    .unwrap();
    let step = views::step_diagram(&d, "first", &Default::default()).unwrap();
    assert_eq!(step.scene.edges.len(), 1);
    let e = &step.scene.edges[0];
    assert_eq!(e.source.port.as_deref(), Some("out"));
    assert_eq!(e.target.port.as_deref(), Some("input"));
    assert_eq!(e.source.span, d.scene.edges[0].source.span);
    assert_eq!(e.target.span, d.scene.edges[1].target.span);
    assert_eq!(e.label, "via middle");
    assert_eq!(e.kind, EdgeKind::Directed);
    layout::validate(&step.scene, &step.layout, &Default::default()).unwrap();
}

#[test]
fn hiding_a_junction_preserves_the_physical_exit_and_canonical_centers() {
    for port in ["a", "a.E", "a.E@0.5", "a.E#events"] {
        let d = compile(&format!(
            "{port} -> middle
            middle -> b; middle -> c; middle -> d; middle -> e; middle -> f; middle -> g
            step first {{ include a, b, c, d, e, f, g }}
            step last {{ include middle }}"
        ))
        .unwrap();
        let projected = views::step_diagram(&d, "first", &Default::default()).unwrap();
        let anchor = layout::port_key(&d.scene.edges[0], true);
        assert_eq!(projected.layout.ports.len(), 7, "{port}");
        assert_eq!(projected.scene.edges.len(), 6);
        for e in &projected.scene.edges {
            assert_eq!(layout::port_key(e, true), anchor);
            assert_eq!(e.label, "via middle");
            assert_eq!(
                projected.layout.routes[&e.id].points[0],
                projected.layout.ports[&anchor].point
            );
        }
        for (id, bounds) in &projected.layout.nodes {
            assert_eq!(bounds, &d.layout.nodes[id]);
        }
        assert!(projected.layout.labels.iter().all(|label| !label.callout));
        layout::validate(&projected.scene, &projected.layout, &Default::default()).unwrap();
        let final_step = views::step_diagram(&d, "last", &Default::default()).unwrap();
        assert_eq!(final_step.layout.routes, d.layout.routes);
    }
}

#[test]
fn a_reversible_path_contracts_to_one_connection_and_stops_at_visible_nodes() {
    for (source, kind) in [
        ("a -- middle -- b", EdgeKind::Undirected),
        ("a <-> middle <-> b", EdgeKind::Bidirectional),
        ("b -- middle <-> a", EdgeKind::Bidirectional),
        ("a -> middle <-> b", EdgeKind::Directed),
        ("a <-> middle ==> b", EdgeKind::Directed),
    ] {
        let d = compile(&format!("{source}; b -> c; view path {{ include a,b,c }}")).unwrap();
        let v = views::project(&d.scene, "path").unwrap();
        assert_eq!(v.edges.len(), 2, "{source}");
        let e = v
            .edges
            .iter()
            .find(|e| e.attrs.contains_key("summary"))
            .unwrap();
        assert_eq!(e.kind, kind, "{source}");
        assert_eq!((&*e.source.node, &*e.target.node), ("a", "b"));
    }
    let d = compile("a -- b; a -- hidden -- b; view pair { include a, b }").unwrap();
    assert_eq!(views::project(&d.scene, "pair").unwrap().edges.len(), 1);
    let d = compile("a -> x -> b; b -> y -> a; view pair { include a, b }").unwrap();
    let v = views::project(&d.scene, "pair").unwrap();
    assert_eq!(v.edges.len(), 2);
    assert!(v.edges.iter().all(|e| e.kind == EdgeKind::Directed));
}
