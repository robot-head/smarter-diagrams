//! Regressions found by comparing the language, fresh compilation and live edits.
use smarter_diagrams::{
    Document, LayoutOptions, compile, compile_with, edit::TextPatch, syntax::Span,
};

#[test]
fn explicit_and_inferred_children_use_their_own_shape_hints() {
    let d = compile(
        "database { worker; UI -> worker; KAFKA -> UI; actor_DB -> UI; user [shape: cache] }",
    )
    .unwrap();
    for (id, shape) in [
        ("worker", "rect"),
        ("UI", "rect"),
        ("KAFKA", "queue"),
        ("actor_DB", "database"),
        ("user", "cache"),
    ] {
        assert_eq!(
            d.scene.node(&format!("database.{id}")).unwrap().shape,
            shape
        );
    }
}

#[test]
fn translating_a_face_with_unused_ports_preserves_order_and_wire_length() {
    // A disconnected port used to pull toward the page origin. Moving
    // both boxes across it made the connected line cut across both slots.
    for (side, from, dx, dy) in [
        ("N", "E", 20, 0),
        ("S", "E", 20, 0),
        ("E", "S", 0, 20),
        ("W", "S", 0, 20),
    ] {
        let mut reference = None;
        for origin in [-40, 0, 12] {
            let x = origin + dx;
            let y = origin + dy;
            let drawing = compile(&format!(
                "a @pin(grid: {origin}, {origin})\nb @pin(grid: {x}, {y}) {{\n  port spare [side: {side}]\n  port unused [side: {side}]\n}}\na.{from} -> b.{side}\n"
            ))
            .unwrap();
            let offset = |id: &str| {
                let port = &drawing.layout.ports[id];
                let rect = drawing.layout.nodes["b"];
                if dx != 0 {
                    port.point.x - rect.x
                } else {
                    port.point.y - rect.y
                }
            };
            let local = offset("a->b:target");
            assert!(
                local < offset("b#spare").min(offset("b#unused")),
                "{side} at {origin}"
            );
            let wire = drawing.energy(&LayoutOptions::default()).unwrap().wire;
            let first = *reference.get_or_insert(wire);
            assert!((wire - first).abs() < 1e-6, "{side} at {origin}");
        }
    }
}

#[test]
fn unused_names_line_up_with_their_own_markers_on_all_four_faces() {
    for side in ["N", "S", "E", "W", ""] {
        let face = if side.is_empty() {
            String::new()
        } else {
            format!(" [side: {side}]")
        };
        let d = compile(&format!(
            "api {{ port spare1{face}; port spare2{face}; port spare3{face} }}"
        ))
        .unwrap();
        assert_eq!(d.layout.labels.len(), 3);
        for label in &d.layout.labels {
            let port = &d.layout.ports[&label.feature];
            let (nx, ny) = port.side.normal();
            let dx = label.bounds.x - port.point.x;
            let dy = label.bounds.y - port.point.y;
            assert!(!label.callout && !label.knockout);
            assert!((dx * ny - dy * nx).abs() < 1., "{side} {label:?}");
            assert!(dx * nx + dy * ny > 0.);
            assert!(label.anchor.distance(port.point) < 1e-6);
        }
    }
}

#[test]
fn optional_room_for_names_can_yield_to_pins() {
    let draw = |distance| {
        compile(&format!(
            "a: Gateway @pin(grid: 0,0)
b: \"Event API\" [shape: cache] @pin(grid: -{distance},0) {{
  port spare1 [side: N]
  port spare2 [side: N]
  port spare3 [side: N]
}}
b.N -> a.W: read"
        ))
        .unwrap()
    };
    let roomy = draw(32);
    let tight = draw(11);
    assert!(tight.layout.nodes["b"].w < roomy.layout.nodes["b"].w);
    assert_eq!(
        tight.layout.nodes["b"].x,
        -11. * LayoutOptions::default().grid
    );
    for drawing in [roomy, tight] {
        assert_eq!(drawing.layout.labels.len(), 4);
        assert_eq!(drawing.layout.routes.len(), 1);
        drawing.energy(&LayoutOptions::default()).unwrap();
    }
}

#[test]
fn a_rounding_tie_keeps_the_same_elbow_after_translation() {
    // Either end of the run can take the last turn at the same cost.
    // The fractional width of the node exposes a tiny sum difference.
    let path = |base| {
        let x = base - 36;
        let d = compile(&format!(
            "a: Gateway @pin(grid: {base},{base})
b: Dispatch @pin(grid: {x},{base}) {{
  port spare1 [side: N]
  port spare2 [side: N]
  port spare3 [side: N]
}}
b.N -> a.W: close"
        ))
        .unwrap();
        let center = d.layout.nodes["b"];
        d.layout.routes["b->a"]
            .points
            .iter()
            .map(|p| p.offset(-center.x, -center.y))
            .collect::<Vec<_>>()
    };
    let left = path(-72);
    let right = path(72);
    assert_eq!(left.len(), right.len());
    for (p, q) in left.iter().zip(right) {
        assert!(p.distance(q) < 1e-6, "{p:?} vs {q:?}");
    }
}

#[test]
fn numbered_flow_badges_clear_the_highlighted_stroke() {
    for (from, to, axis) in [("S", "N", "col"), ("E", "W", "row")] {
        let d = compile(&format!(
            "client.{from} -> api.{to}: HTTPS\napi.{from} -> worker.{to}: jobs\nworker.{from} -> db.{to}: writes\nflow request {{ client -> api -> worker -> db }}\nalign {axis} [client,api,worker,db]\ndistribute {axis} [client,api,worker,db] [gap: 12g]"
        ))
        .unwrap();
        let mut steps = 0;
        for label in &d.layout.labels {
            if !d.layout.routes.contains_key(&label.feature) {
                continue;
            }
            let b = label.bounds;
            let gap = if label.horizontal {
                (b.y - label.anchor.y).abs() - b.h / 2.
            } else {
                (b.x - label.anchor.x).abs() - b.w / 2.
            };
            assert!(gap >= 10. - 1e-6, "{axis} {label:?}");
            steps += 1;
        }
        assert_eq!(steps, 3);
    }
}

#[test]
fn incremental_titles_match_a_fresh_parse_at_statement_boundaries() {
    for source in [
        "a: Title",
        "b -> a\r\na: Title",
        "a: Title; a -> b",
        "a: Title # note\r\nb: Later\r\na -> b\r\n",
        "group { a: Title\n b\n a -> b }",
    ] {
        let mut doc = Document::new(source).unwrap();
        let mut at = source.find("Title").unwrap() + "Title".len();
        for extra in ["X", " 東京", " ", "2"] {
            doc.patch(doc.revision(), &[TextPatch::insert(at, extra)])
                .unwrap();
            at += extra.len();
            let d = doc.snapshot();
            let parse = smarter_diagrams::syntax::parse(doc.source());
            assert_eq!(d.parse.green, parse.green, "{source}");
            let fresh = smarter_diagrams::model::lower(&parse);
            assert_eq!(
                serde_json::to_value(&d.scene).unwrap(),
                serde_json::to_value(&fresh).unwrap(),
                "{source}"
            );
            smarter_diagrams::layout::validate(&d.scene, &d.layout, doc.options()).unwrap();
        }
    }
}

#[test]
fn long_pipelines_use_the_viewport_without_losing_the_reading_order() {
    let source = (1..112)
        .map(|i| format!("s{i} -> s{}\n", i + 1))
        .collect::<String>();
    let d = compile(&source).unwrap();
    let b = smarter_diagrams::render::bounds(&d.scene, &d.layout);
    assert!((1.1..=2.2).contains(&(b.w / b.h)), "{b:?}");
    for edge in &d.scene.edges {
        let route = &d.layout.routes[&edge.id].points;
        let first = route.first().unwrap();
        assert!(
            route.iter().all(|p| (p.x - first.x).abs() < 1e-5)
                || route.iter().all(|p| (p.y - first.y).abs() < 1e-5)
        );
    }
}

#[test]
fn progressive_frames_keep_nondefault_grid_and_port_lengths() {
    let opts = LayoutOptions {
        grid: 12.,
        stub: 20.,
        variant: Some("tall".into()),
        ..Default::default()
    };
    let source = "a -> hidden -> b\n@layout(tall) {\n a @pin(grid:0,0)\n hidden @pin(grid:0,10)\n b @pin(grid:0,20)\n}\nstep first { include a,b }\nstep full { include * }\n";
    let doc = Document::with_options(source, opts).unwrap();
    let d = doc.snapshot();
    let frames = smarter_diagrams::views::step_frames(&d, doc.options(), None).unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(
        frames[0],
        smarter_diagrams::views::step_svg_with_options(&d, "first", doc.options(), None).unwrap()
    );
    let step = smarter_diagrams::views::step_diagram(&d, "first", doc.options()).unwrap();
    assert_eq!(step.layout.nodes["b"].y, 240.);
    assert!(
        step.layout
            .ports
            .values()
            .all(|p| (p.stub.distance(p.point) - 20.).abs() < 1e-6)
    );
}

#[cfg(feature = "verification")]
#[test]
fn continuous_verification_keeps_each_zone_and_ignores_absent_edges() {
    use smarter_diagrams::{document::VerificationPolicy, formal::*};
    let source = "a -> b\nzone left around [a] { invariant first: count(role == Leader) <= 0 }\nzone right around [b] { invariant second: count(role == Leader) <= 0 }\n";
    let mut doc = Document::new(source).unwrap();
    let mut policy = VerificationPolicy {
        zone: "left".into(),
        horizon: 2,
        system: TransitionSystem {
            initial: vec![0],
            states: vec![
                State {
                    name: "idle".into(),
                    variables: Default::default(),
                },
                State {
                    name: "active".into(),
                    variables: [
                        ("a.role".into(), "Leader".into()),
                        ("b.role".into(), "Leader".into()),
                    ]
                    .into(),
                },
            ],
            transitions: vec![Transition {
                from: 0,
                to: 1,
                event: "promote".into(),
                edge: Some("missing".into()),
            }],
        },
    };
    let checks = doc.verify_continuously(policy.clone()).unwrap();
    assert!(matches!(
        checks[0].result,
        CheckResult::SafeThrough { horizon: 2 }
    ));
    policy.zone = "right".into();
    policy.system.transitions[0].edge = Some("a->b".into());
    let checks = doc.verify_continuously(policy.clone()).unwrap();
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[0].invariant, "first");
    assert_eq!(checks[1].invariant, "second");
    assert!(matches!(checks[1].result, CheckResult::Violation(_)));
    policy.horizon = 13;
    assert!(doc.verify_continuously(policy.clone()).is_err());
    assert!(matches!(
        doc.verification_results()[1].result,
        CheckResult::Violation(_)
    ));
    policy.horizon = 0;
    let checks = doc.verify_continuously(policy).unwrap();
    assert_eq!(checks.len(), 2);
    assert!(matches!(
        checks[1].result,
        CheckResult::SafeThrough { horizon: 0 }
    ));
}

#[test]
fn dragging_and_editing_a_variant_leave_the_default_coordinates_untouched() {
    use smarter_diagrams::{
        edit::{DiagramEditOp, Drag, PinExpr, Placement},
        layout::Point,
    };
    let src = "a @pin(grid: 0,0, lock: [w: 9g])\nb @pin(grid: 30,0)\na -> b: read\n@layout   (poster) { b @pin(grid: 22,5) }\n";
    let options = LayoutOptions {
        variant: Some("poster".into()),
        ..Default::default()
    };
    let defaults = compile(src).unwrap();
    let mut doc = Document::with_options(src, options.clone()).unwrap();
    let mut drag = doc.begin_drag().unwrap();
    let point = Point::new(370.25, 95.125);
    drag.update(&[Drag {
        node: "b".into(),
        position: point,
    }])
    .unwrap();
    assert_eq!(drag.snapshot().layout.nodes["b"].center(), point);
    doc.commit_drag(&drag).unwrap();
    assert_eq!(
        compile_with(doc.source(), &options, None)
            .unwrap()
            .layout
            .nodes["b"]
            .center(),
        point
    );
    doc.edit(
        doc.revision(),
        &[DiagramEditOp::PinNode {
            node: "a".into(),
            pin: PinExpr::AbsoluteGrid { x: 2, y: 4 },
            size_lock: None,
        }],
        Placement::Auto,
    )
    .unwrap();
    assert_eq!(
        doc.snapshot().layout.nodes["a"].center(),
        Point::new(32., 64.)
    );
    assert_eq!(doc.snapshot().layout.nodes["a"].w, 144.);
    let mut drag = doc.begin_drag().unwrap();
    let caption = Point::new(201., -70.);
    drag.update_label("a->b", caption).unwrap();
    doc.commit_drag(&drag).unwrap();
    let reopened = compile_with(doc.source(), &options, None).unwrap();
    assert_eq!(reopened.layout.labels[0].bounds.center(), caption);
    assert_eq!(compile(doc.source()).unwrap().to_svg(), defaults.to_svg());
    assert_eq!(doc.source().matches("@layout").count(), 1);
    assert!(doc.undo());
    assert!(doc.redo());
    assert_eq!(doc.snapshot().layout.labels[0].bounds.center(), caption);
}

#[test]
fn drag_creates_the_selected_layout_and_preserves_inherited_axes_and_comments() {
    use smarter_diagrams::edit::Drag;
    let src = "a: Start @pin(x: 2g) # anchor\r\nb: End\r\na -> b\r\n";
    let options = LayoutOptions {
        variant: Some("print".into()),
        ..Default::default()
    };
    let mut doc = Document::with_options(src, options.clone()).unwrap();
    let original = doc.snapshot().layout.nodes["a"];
    let p = doc.snapshot().layout.nodes["b"].center().offset(4., 5.);
    let mut drag = doc.begin_drag().unwrap();
    drag.update(&[Drag {
        node: "b".into(),
        position: p,
    }])
    .unwrap();
    doc.commit_drag(&drag).unwrap();
    assert!(doc.source().starts_with(src));
    assert!(doc.source().contains("@layout(print) {\r\n"));
    let reopened = compile_with(doc.source(), &options, None).unwrap();
    assert_eq!(reopened.layout.nodes["a"], original);
    assert_eq!(reopened.layout.nodes["b"].center(), p);
    assert_eq!(
        compile(doc.source()).unwrap().to_svg(),
        compile(src).unwrap().to_svg()
    );
}

#[test]
fn projected_stars_follow_already_visible_nodes_and_keep_port_labels() {
    let d = compile(
        "a -> b -> c -> d\nx\nview chain { include b; include a -> * }\nview all { include * }\n",
    )
    .unwrap();
    let chain = smarter_diagrams::views::project(&d.scene, "chain").unwrap();
    assert_eq!(chain.nodes.len(), 4);
    assert!(chain.node("d").is_some());
    assert!(chain.node("x").is_none());
    assert_eq!(
        smarter_diagrams::views::project(&d.scene, "all")
            .unwrap()
            .nodes
            .len(),
        5
    );
    let d = compile("a { port input [side: W] }\nb\na -> b\nstep one { include a }").unwrap();
    let step = smarter_diagrams::views::step_diagram(&d, "one", &Default::default()).unwrap();
    assert!(step.layout.labels.iter().any(|l| l.feature == "a#input"));
    assert!(step.layout.routes.is_empty());
    assert_eq!(step.layout.ports.len(), 1);
    let d =
        compile("a { port input [side: W] }\nb -> a#input: input\nstep one { include a }").unwrap();
    assert!(!d.layout.labels.iter().any(|l| l.feature == "a#input"));
    let step = smarter_diagrams::views::step_diagram(&d, "one", &Default::default()).unwrap();
    assert!(step.layout.labels.iter().any(|l| l.feature == "a#input"));
    let d = compile("a; b; c; distribute row [a,b,c][gap: 5g]\nstep one { include a; include c }")
        .unwrap();
    let step = smarter_diagrams::views::step_diagram(&d, "one", &Default::default()).unwrap();
    assert_eq!(step.layout.nodes["c"], d.layout.nodes["c"]);
    assert!(step.scene.relations.is_empty());
}

#[test]
fn repeated_zone_names_and_invariant_names_are_diagnostics() {
    assert!(compile("a; b; zone z around [a]; zone z around [b]").is_err());
    assert!(compile("a; zone z around [a] { invariant safe: count(role == A) <= 1; invariant safe: count(role == A) <= 2 }").is_err());
}

#[test]
fn independent_pin_axes_and_scoped_chains_resolve_before_placement() {
    let d = compile("a @pin(x: b.x + 15g, y: 0)\nb @pin(x: 0, y: a.y + 8g)\n").unwrap();
    assert_eq!((d.layout.nodes["a"].x, d.layout.nodes["b"].y), (240., 128.));
    let d = compile(
        "group { a @pin(x: b.E + 8g, y: 0); b @pin(x: c.E + 8g, y: a.y); c @pin(grid: 0,0) }",
    )
    .unwrap();
    for (child, base) in [("group.a", "group.b"), ("group.b", "group.c")] {
        assert!((d.layout.nodes[child].x - d.layout.nodes[base].right() - 128.).abs() < 1e-6);
    }
    assert!(compile("a @pin(x: b.x + 1g)\nb @pin(x: a.x - 1g)").is_err());
}

#[test]
fn adjacent_attribute_lists_are_whitespace_invariant() {
    let s = "a; b; distribute row [a,b][gap: 10g]\nzone z around [a,b][padding: 2g]\n";
    let tight = compile(s).unwrap();
    let spaced = compile(&s.replace("][", "] [")).unwrap();
    assert_eq!(tight.to_svg(), spaced.to_svg());
    assert_eq!(tight.scene.zones[0].attrs["padding"].text, "2g");
    assert!((tight.layout.nodes["b"].left() - tight.layout.nodes["a"].right() - 160.).abs() < 1e-6);
}

#[test]
fn malformed_constraints_fail_atomically_instead_of_becoming_defaults() {
    let mut doc = Document::new("a -> b\n").unwrap();
    for line in [
        "a @pin(grid: 3,bad,4)",
        "a @pin(grid: 1gg,2)",
        "a @pin(lock: [height: 10g])",
        "a @pin(lock: [w: 10g, w: 20g])",
        "a @pin(lock: 12g)",
        "a @pin(x:)",
        "a @pin(x: 1g, x: 2g)",
        "a @pin(grid: 1,2,x:3g)",
        "a @pin(grid: 1,2) @pin(y: 4g)",
        "a @pin(wrong: 3g)",
        "a [shape: rect, shape: queue]",
        "a -> b: send @label(slide: oops)",
        "a -> b: send @route(channel_x: oops)",
        "a -> b: send @route(segment: 1.2, lane: 5g)",
        "a -> b: send @route(segment: 1e100, lane: 5g)",
        "a -> b: send @route(lane: 5g)",
        "align diagonal [a,b]",
        "align row [a,a]",
        "distribute col [a,b] [gap: oops]",
        "distribute col [a,b] [gap: -3g]",
        "a { port slot [ratio: 0.5] }",
        "a { port slot [side: W, ratio: 0.5, pos: 1] }",
    ] {
        let patch = TextPatch::replace(doc.source(), Span::new(0, 0), format!("{line}\n"));
        assert!(doc.patch(doc.revision(), &[patch]).is_err(), "{line}");
        assert_eq!(doc.revision(), 0);
        assert_eq!(doc.source(), "a -> b\n");
    }
}

#[test]
fn annotations_do_not_hide_attributes_or_change_edge_identity() {
    let left = "a: Start @pin(grid: 0,0,lock: [w: 10g]) [shape: cache]
        b @pin(grid: 25,0)
        a -> b @label(slide: 0.5) [label: send]";
    let right = "a: Start [shape: cache] @pin(grid: 0,0,lock: [w: 10g])
        b @pin(grid: 25,0)
        a -> b [label: send] @label(slide: 0.5)";
    assert_eq!(
        compile(left).unwrap().to_svg(),
        compile(right).unwrap().to_svg()
    );
}

#[test]
fn manual_label_units_survive_edits_reopening_and_cache_repair() {
    use smarter_diagrams::{
        edit::{DiagramEditOp, Placement},
        layout::{self, Point},
    };
    let src = "a @pin(grid: 0,0)\nb @pin(grid: 20,0)\na.E -> b.W: request @label(x: 10g, y: -25)\n@layout (poster) { (a -> b) @label(x: 10g, y: -3g) }\n";
    for grid in [12., 16., 24.] {
        for variant in [None, Some("poster".to_owned())] {
            let y = if variant.is_some() { -3. * grid } else { -25. };
            let o = LayoutOptions {
                grid,
                variant,
                ..Default::default()
            };
            let mut doc = Document::with_options(src, o.clone()).unwrap();
            let d = doc.snapshot();
            let expected = Point::new(10. * grid, y);
            assert_eq!(d.layout.labels[0].bounds.center(), expected);
            let mut stale = d.layout.clone();
            stale.labels[0].bounds.x += 4.;
            assert!(layout::validate(&d.scene, &stale, &o).is_err());
            let fixed = layout::layout(&d.scene, &o, Some(&stale)).unwrap();
            assert_eq!(fixed.labels[0].bounds.center(), expected);
            let position = Point::new(expected.x + 2.75, -43.5);
            doc.edit(
                0,
                &[DiagramEditOp::MoveLabel {
                    edge: "a->b".into(),
                    position,
                }],
                Placement::Auto,
            )
            .unwrap();
            let reopened = compile_with(doc.source(), &o, None).unwrap();
            assert_eq!(reopened.layout.labels[0].bounds.center(), position);
            assert_eq!(doc.snapshot().layout.labels[0].bounds.center(), position);
        }
    }
    assert!(compile("a -> b @label(x: 1e308g, y: 0)").is_err());
}

#[test]
fn later_parallel_captions_are_independently_editable() {
    use smarter_diagrams::{
        edit::{DiagramEditOp, LabelSlot, Placement},
        layout::Point,
    };
    let src = "a @pin(grid: 0,0)\nb @pin(grid: 25,0)\na -> b: one\na -> b: two\n";
    let mut doc = Document::new(src).unwrap();
    let edge = "a->b~1".to_owned();
    let position = Point::new(195., 125.);
    doc.edit(
        0,
        &[DiagramEditOp::MoveLabel {
            edge: edge.clone(),
            position,
        }],
        Placement::Auto,
    )
    .unwrap();
    let d = compile(doc.source()).unwrap();
    assert_eq!(d.scene.layout_rules[0].target, edge);
    assert_eq!(
        d.layout
            .labels
            .iter()
            .find(|l| l.feature == edge)
            .unwrap()
            .bounds
            .center(),
        position
    );
    assert!(
        d.layout
            .labels
            .iter()
            .find(|l| l.feature == "a->b")
            .unwrap()
            .bounds
            .y
            < 50.
    );
    doc.edit(
        1,
        &[DiagramEditOp::SlideLabel {
            edge: edge.clone(),
            slot: LabelSlot::Below,
            t_arc: 0.5,
        }],
        Placement::Auto,
    )
    .unwrap();
    let reopened = compile(doc.source()).unwrap();
    let rule = &reopened.scene.layout_rules[0];
    assert_eq!(rule.target, edge);
    assert!(!rule.annotations[0].attrs.contains_key("x"));
    assert!(
        reopened
            .layout
            .labels
            .iter()
            .find(|l| l.feature == edge)
            .unwrap()
            .bounds
            .y
            < 80.
    );
    assert!(doc.undo());
    assert_eq!(doc.snapshot().to_svg(), d.to_svg());
}

#[test]
fn selected_variant_overrides_the_default_in_both_source_orders() {
    let options = LayoutOptions {
        variant: Some("poster".into()),
        ..Default::default()
    };
    let named = "@layout(poster) { a @pin(grid: 12, 8) }";
    let default = "@layout { a @pin(grid: 4, 2) }";
    for blocks in [[named, default], [default, named]] {
        let src = format!("a @pin(grid: 0, 0)\n{}\n{}\n", blocks[0], blocks[1]);
        assert_eq!(compile(&src).unwrap().layout.nodes["a"].x, 64.);
        let d = compile_with(&src, &options, None).unwrap();
        assert_eq!((d.layout.nodes["a"].x, d.layout.nodes["a"].y), (192., 128.));
    }
}

#[test]
fn authored_labels_and_circular_markers_match_painted_geometry() {
    let src = r#"checkout [label: "Checkout"] {
        review [label: "Review Order"]
        paid: Captured [label: "old name"]
        review -> paid [label: "approve"]
    }"#;
    let d = compile(src).unwrap();
    assert_eq!(
        d.scene.node("checkout.review").unwrap().label,
        "Review Order"
    );
    assert_eq!(d.scene.node("checkout.paid").unwrap().label, "Captured");
    assert_eq!(d.scene.edges[0].label, "approve");
    assert!(d.to_svg().contains(">Review Order</text>"));
    for shape in ["initial", "final", "history", "deep_history"] {
        let plain = compile(&format!("marker [shape: {shape}]\nmarker -> next")).unwrap();
        let r = plain.layout.nodes["marker"];
        assert_eq!((r.w, r.h), (36., 36.));
        for (side, x, y) in [("N", 0, -20), ("E", 20, 0), ("S", 0, 20), ("W", -20, 0)] {
            let src = format!(
                "marker [shape: {shape}] @pin(grid: 0,0, lock: [w: 5g])\nnext @pin(grid: {x},{y})\nmarker.{side}@0.25 -> next\n"
            );
            let d = compile(&src).unwrap();
            let body = d.layout.nodes["marker"];
            let port =
                &d.layout.ports[&smarter_diagrams::layout::port_key(&d.scene.edges[0], true)];
            assert_eq!((body.w, body.h), (80., 80.));
            assert!((body.center().distance(port.point) - 40.).abs() < 1e-6);
        }
    }
    assert!(compile("m [shape: initial] @pin(lock: [w: 3g,h: 6g])").is_err());
}

fn assert_straight(d: &smarter_diagrams::Diagram) {
    for route in d.layout.routes.values() {
        let first = route.points.first().unwrap();
        let last = route.points.last().unwrap();
        let length = route
            .points
            .windows(2)
            .map(|p| p[0].distance(p[1]))
            .sum::<f64>();
        assert!((length - first.distance(*last)).abs() < 1e-5, "{route:?}");
    }
}

#[test]
fn cached_caption_must_fit_the_text_attach_to_its_route_and_clear_other_nodes() {
    use smarter_diagrams::layout;
    let opts = LayoutOptions::default();
    let d =
        compile("a @pin(grid: 0,0)\nb @pin(grid: 24,0)\nc @pin(grid: 12,8)\na -> b: send").unwrap();
    for case in 0..4 {
        let mut bad = d.layout.clone();
        let caption = &mut bad.labels[0];
        match case {
            0 => caption.anchor.y += 10.,
            1 => caption.bounds.w = 1.,
            2 => caption.slide = 2.,
            _ => {
                caption.bounds.x = d.layout.nodes["c"].x;
                caption.bounds.y = d.layout.nodes["c"].y + 120.;
                caption.callout = true;
                caption.knockout = false;
            }
        }
        assert!(
            layout::validate(&d.scene, &bad, &opts).is_err(),
            "case {case}"
        );
        let repaired = layout::layout(&d.scene, &opts, Some(&bad)).unwrap();
        assert_eq!(repaired.labels, d.layout.labels);
    }
}

#[test]
fn numbered_request_badges_fit_without_leaders_or_knockout_collisions() {
    let d = compile(include_str!("../examples/simulation.diagram")).unwrap();
    assert_straight(&d);
    assert_eq!(d.layout.labels.len(), 3);
    for label in &d.layout.labels {
        assert!(!label.callout);
        assert!(
            d.layout
                .nodes
                .values()
                .all(|r| !r.intersects(label.bounds.inflate(8.)))
        );
    }
}

#[test]
fn independent_chains_can_fold_inside_and_outside_an_owner() {
    let mut source = String::from("service { a -> b -> c -> d -> e -> f -> g -> h -> i }\n");
    for n in 1..42 {
        source.push_str(&format!("s{} -> s{n}\n", n - 1));
    }
    let d = compile(&source).unwrap();
    assert_straight(&d);
    for owned in [false, true] {
        let mut bodies = d
            .scene
            .nodes
            .iter()
            .filter(|n| !n.container && n.parent.is_some() == owned)
            .map(|n| d.layout.nodes[&n.id]);
        let first = bodies.next().unwrap();
        assert!(bodies.any(|r| (first.y - r.y).abs() > 0.1), "owned={owned}");
    }
}

#[test]
fn a_shared_named_exit_can_split_without_accepting_unrelated_overlaps() {
    use smarter_diagrams::{layout, lint::lint};
    for side in ["E", "N", "W", "S"] {
        let mut source = String::new();
        for n in 0..9 {
            let shared = format!("hub.{side}#events");
            let leaf = format!("peer{n}");
            let (a, b) = if n % 2 == 0 {
                (&shared, &leaf)
            } else {
                (&leaf, &shared)
            };
            source.push_str(&format!("{a} -> {b}: event {n}\n"));
        }
        let d = compile(&source).unwrap();
        let reach = &d.layout.ports["hub#events"];
        let (nx, ny) = reach.side.normal();
        assert_eq!(d.layout.ports.len(), 10);
        for e in &d.scene.edges {
            let from = e.source.node == "hub";
            let other = &d.layout.ports[&layout::port_key(e, !from)];
            let (dx, dy) = other.side.normal();
            assert_eq!((dx, dy), (-nx, -ny));
            assert!(
                (other.point.x - reach.point.x) * nx + (other.point.y - reach.point.y) * ny > 0.
            );
        }
        assert!(
            lint(&d)
                .iter()
                .all(|f| f.code != "collinear-overlap" && f.code != "crossing")
        );
        layout::validate(&d.scene, &d.layout, &Default::default()).unwrap();
    }
    // Duplicated ports still need separate channels between their exits.
    let d = compile("a.E#data -> b.W#input: first\na.E#data -> b.W#input: second").unwrap();
    let mut layout = d.layout.clone();
    let first = &d.scene.edges[0].id;
    let second = &d.scene.edges[1].id;
    layout.routes.get_mut(second).unwrap().points = layout.routes[first].points.clone();
    assert!(layout::validate(&d.scene, &layout, &Default::default()).is_err());
    assert!(compile("a.E@0.5 -> b; a.E@0.5 -> c").is_err());
}

#[test]
fn changing_a_group_entry_can_free_a_shorter_exit() {
    let d = compile(include_str!("fixtures/24699ebb-scoped.diagram")).unwrap();
    let edge = d.scene.edges.iter().find(|e| e.label == "trigger").unwrap();
    let link = &d.layout.routes[&edge.id].points;
    // The east-facing inlet on Events leaves a clear lane around Storage.
    // Gateway should no longer double back around the Ingress title.
    assert!(link.iter().all(|p| p.x >= link[0].x - 1e-6), "{link:?}");
    assert!(link[1].x > link[0].x);
    smarter_diagrams::layout::validate(&d.scene, &d.layout, &Default::default()).unwrap();
}

#[test]
fn touching_port_domains_do_not_invert_a_floating_point_interval() {
    // The overlapping faces in this generated graph originally met at
    // -12 and -12.00000000000001, triggering an inverted clamp in Rust.
    let d = compile(include_str!("fixtures/8d238769-mixer.diagram")).unwrap();
    smarter_diagrams::layout::validate(&d.scene, &d.layout, &Default::default()).unwrap();
    assert_eq!(d.layout.routes.len(), 19);
    assert_eq!(d.layout.labels.len(), 18);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
}

#[test]
fn opening_a_caption_gap_cannot_block_another_connection() {
    // Widening the preferred gaps of the first candidate left a1 -> b4
    // unroutable, even though a solution with the normal clearance exists.
    let source = include_str!("fixtures/10255470-sparse-mesh.diagram");
    let d = compile(source).unwrap();
    smarter_diagrams::layout::validate(&d.scene, &d.layout, &Default::default()).unwrap();
    assert_eq!(d.layout.routes.len(), 15);
    assert!(d.layout.routes.contains_key("a1->b4"));
    assert!(d.layout.labels.iter().all(|l| !l.callout));
}

#[test]
fn dense_caption_offsets_describe_the_final_routes_after_polishing() {
    let source = include_str!("fixtures/quality/abc12345-dag.diagram");
    let d = compile(source).unwrap();
    let warm = compile_with(source, &LayoutOptions::default(), Some(&d.layout)).unwrap();
    for layout in [&d.layout, &warm.layout] {
        assert_eq!(layout.labels.len(), 16);
        for label in &layout.labels {
            let points = &layout.routes[&label.feature].points;
            assert!((0.0..=1.0).contains(&label.slide));
            let on_route = smarter_diagrams::render::at_arc(points, label.slide);
            assert!(on_route.distance(label.anchor) < 1e-5, "{label:?}");
        }
    }
}

#[test]
fn topology_and_compact_search_share_small_state_budgets() {
    let source = "a -> b -> c -> d -> e -> f -> g; a -> d; b -> f; c -> g; d -> b; g -> a";
    for shape_budget in [0, 1, 4, 17, 256, 4096] {
        let options = LayoutOptions {
            shape_budget,
            ..LayoutOptions::default()
        };
        let d = compile_with(source, &options, None).unwrap();
        assert!(d.layout.shape_search_states <= shape_budget);
        smarter_diagrams::layout::validate(&d.scene, &d.layout, &options).unwrap();
    }
}

#[test]
fn turns_respect_parallel_sends_and_leave_room_for_mixed_captions() {
    let source = "a -> b -> c -> d -> e -> f -> g -> h -> i -> j -> k -> l -> m: next
                  f [shape: diamond]; h [shape: cache]; j [shape: diamond]; k [shape: diamond]
                  f -> g: notify; f -> g
                  g -> h: check; e -> f: read; k -> l: input
                  l -> m: update metadata; l -> m: read";
    let d = compile(source).unwrap();
    assert_straight(&d);
    let layout = &d.layout;
    assert!(layout.labels.iter().all(|p| !p.callout));
    for (a, b) in [("e", "f"), ("f", "g"), ("g", "h"), ("k", "l"), ("l", "m")] {
        assert!((layout.nodes[a].y - layout.nodes[b].y).abs() < 1e-5);
    }
    let bounds = smarter_diagrams::render::bounds(&d.scene, layout);
    assert!(bounds.w < 1250. && bounds.h < 820., "{bounds:?}");
    assert!(layout.shape_search_states <= LayoutOptions::default().shape_budget);
    assert_eq!(d.to_svg(), compile(source).unwrap().to_svg());
}

#[test]
fn a_parallel_turn_can_use_both_outer_caption_bands() {
    // Reduced from sample 3986a15a. Waiting for the first single-link
    // turn stranded most of the pipeline in an excessively wide row.
    let d = compile("a: Browser [shape: cache]; b: Gateway; c: Auth; d: Checkout; e: Ledger; f: API; g: Worker; h: Cache
                     a -> b: retry; b -> c: update metadata; c -> d: update metadata; d -> e: audit
                     e -> f -> g; g -> h: notify; a -> b: apply; c -> d: notify; d -> e: audit; b -> c").unwrap();
    assert_straight(&d);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    let bounds = smarter_diagrams::render::bounds(&d.scene, &d.layout);
    assert!(bounds.w < 920. && bounds.h < 580., "{bounds:?}");
    let nodes = &d.layout.nodes;
    assert_eq!(nodes["c"].x, nodes["d"].x);
    assert!(nodes["c"].w < 160. && nodes["d"].w < 160.);
}

#[test]
fn consecutive_splits_preserve_peer_columns_at_a_turn() {
    let d = compile("a -> b: send; b -> c: fetch; b -> d: check; c -> e: update metadata; d -> e: write
        e -> f: audit; e -> g: update metadata; e -> h: accept; f -> i; g -> i: retry; h -> i: input; i -> j: done").unwrap();
    let r = &d.layout.nodes;
    assert!((r["c"].x - r["d"].x).abs() < 1e-5);
    assert!((r["f"].x - r["g"].x).abs() < 1e-5 && (r["f"].x - r["h"].x).abs() < 1e-5);
    assert!(r["a"].y < r["e"].y && r["e"].y < r["j"].y);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
}

#[test]
fn a_mixed_height_fan_centers_the_gap_and_keeps_the_opposite_branch_straight() {
    let d = compile(
        "hub; a; b; c [shape: diamond]; d; e; f
        a -> hub; b -> hub; c -> hub; d -> hub; e -> hub; f -> hub
        hub -> high; hub -> center; hub -> low",
    )
    .unwrap();
    let r = &d.layout.nodes;
    assert!((r["hub"].y - (r["c"].bottom() + r["d"].top()) * 0.5).abs() < 1e-5);
    assert!(
        d.layout.routes["hub->center"]
            .points
            .iter()
            .all(|p| (p.y - r["hub"].y).abs() < 1e-5)
    );
    assert!((r["a"].y - r["b"].y).abs() < (r["b"].y - r["c"].y).abs());
}

#[test]
fn owned_pipelines_align_their_handoffs() {
    let d = compile(
        "input -> first.a: start
        first { a -> b -> c: pass }
        middle { a -> b -> c: call }
        last { a -> b -> c: send }
        first.c -> middle.a: fetch; middle.c -> last.a: result; last.c -> first.b: retry",
    )
    .unwrap();
    let r = &d.layout.nodes;
    assert!(r["first"].right() < r["middle"].left());
    assert!(r["middle"].right() < r["last"].left());
    assert!((r["input"].y - r["first.a"].y).abs() < 1e-5);
    assert!((r["first.c"].y - r["middle.a"].y).abs() < 1e-5);
    assert!((r["middle.c"].y - r["last.a"].y).abs() < 1e-5);
    assert!(r["first.a"].y < r["first.c"].y && r["middle.a"].y > r["middle.c"].y);
    assert!(smarter_diagrams::render::bounds(&d.scene, &d.layout).w < 1150.);
}

#[test]
fn rings_and_cartesian_products_preserve_their_structure() {
    for n in 4..=13 {
        let mut src = "n0: Gateway [shape: queue]\nn1: Order [shape: diamond]\n".to_owned();
        for i in 0..n {
            src += &format!("n{i} -> n{}: check\n", (i + 1) % n);
        }
        let d = compile(&src).unwrap();
        assert_straight(&d);
        assert!(d.layout.labels.iter().all(|p| !p.callout));
        assert!(d.layout.shape_search_states > 0);
        assert_eq!(d.to_svg(), compile(&src).unwrap().to_svg());
    }
    for (rows, cols) in [(2, 3), (3, 4), (5, 2), (4, 4)] {
        let mut src = "n2: Account information [shape: database]\n".to_string();
        for i in (0..rows * cols).rev() {
            if i + cols < rows * cols {
                src += &format!("n{i} -> n{}: write\n", i + cols);
            }
            if (i + 1) % cols != 0 {
                src += &format!("n{i} -> n{}: next\n", i + 1);
            }
        }
        let d = compile(&src).unwrap();
        assert_straight(&d);
        assert_eq!(d.layout.nodes.len(), rows * cols);
    }
    // Disconnected cycles are not a single ring, nor a tree with one root.
    for suffix in ["c -> d -> e -> c", "c -> d", "c -> d -> e"] {
        compile(&format!("a -> b -> a\n{suffix}")).unwrap();
    }
}

#[test]
fn ladder_orientation_uses_caption_widths_and_the_requested_viewport() {
    let mut src = String::new();
    for i in 0..12 {
        src += &format!("n{i}: Service {i}\n");
        if i < 6 {
            src += &format!("n{i} -> n{}: send\n", i + 6);
        }
        if i % 6 != 5 {
            src += &format!("n{i} -> n{}: validate access\n", i + 1);
        }
    }
    let draw = |target_aspect_ratio| {
        let options = LayoutOptions {
            target_aspect_ratio,
            ..Default::default()
        };
        let d = compile_with(&src, &options, None).unwrap();
        assert_eq!(d.layout.labels.len(), 16);
        assert!(d.layout.labels.iter().all(|p| !p.callout));
        assert_straight(&d);
        d
    };
    let wide = draw(5.);
    let narrow = draw(1.6);
    let a = &wide.layout.nodes;
    let b = &narrow.layout.nodes;
    assert!(a["n0"].right() < a["n5"].left() && a["n0"].y == a["n5"].y);
    assert!(b["n0"].bottom() < b["n5"].top() && b["n0"].x == b["n5"].x);
    let frame =
        |d: &smarter_diagrams::Diagram| smarter_diagrams::render::bounds(&d.scene, &d.layout);
    assert!(frame(&narrow).w < frame(&wide).w * 0.6);
    assert!(frame(&wide).h < frame(&narrow).h * 0.6);
}

#[test]
fn deep_trees_center_each_fork_and_preserve_the_branch_order() {
    for reverse in [false, true] {
        let mut src = String::new();
        for i in 0..15 {
            src += &format!("n{i}: Service {i}\n");
            if i > 0 {
                let (mut a, mut b) = ((i - 1) / 2, i);
                if reverse {
                    std::mem::swap(&mut a, &mut b);
                }
                src += &format!("n{a} -> n{b}: delegate\n");
            }
        }
        let d = compile(&src).unwrap();
        let at = |i: usize| d.layout.nodes[&format!("n{i}")];
        let down = (at(1).y - at(2).y).abs() < 1e-5;
        let axis = |i| if down { at(i).x } else { at(i).y };
        for i in 0..7 {
            let (l, r) = (2 * i + 1, 2 * i + 2);
            assert!((axis(i) - (axis(l) + axis(r)) / 2.).abs() < 1e-5);
            assert!(axis(l) < axis(r));
        }
        assert!((7..14).all(|j| axis(j) < axis(j + 1)));
        assert!(d.layout.labels.iter().all(|p| !p.callout));
    }
}

#[test]
fn cached_equal_width_edits_recompute_port_caption_visibility() {
    let a = "a @pin(grid: 0,0)\nb @pin(grid: 24,0) { port ack [side: W] }\na -> b#ack: ack\n";
    let b = &a.replace(": ack", ": yes");
    let original = compile(a).unwrap();
    let changed = compile_with(b, &Default::default(), Some(&original.layout)).unwrap();
    let reverted = compile_with(a, &Default::default(), Some(&changed.layout)).unwrap();
    let caption =
        |d: &smarter_diagrams::Diagram| d.layout.labels.iter().any(|p| p.feature == "b#ack");
    assert!(!caption(&original));
    assert!(caption(&changed));
    assert!(!caption(&reverted));
}

#[test]
fn invalid_layout_objects_are_rejected_and_never_reused() {
    use smarter_diagrams::layout::{self, LayoutOptions};
    let src = "a @pin(grid: 0,0)\nb [shape: sql_table] @pin(grid: 20,0) { port id [side: W,pos: 3g] }\na -> b#id: find\n";
    let d = compile(src).unwrap();
    let options = LayoutOptions::default();
    for mutation in 0..13 {
        let mut bad = d.layout.clone();
        match mutation {
            0 => {
                bad.nodes.remove("b");
            }
            1 => {
                bad.ports.remove("b#id");
            }
            2 => {
                bad.labels[0].bounds.x = f64::NAN;
            }
            3 => {
                bad.routes.values_mut().next().unwrap().edge = "missing".into();
            }
            4 => {
                bad.ports.get_mut("b#id").unwrap().stub.y = f64::NAN;
            }
            5 => bad.labels.clear(),
            6 => bad.labels.push(bad.labels[0].clone()),
            7 => bad.ports.get_mut("b#id").unwrap().stub.x += 14.,
            8 => {
                bad.nodes.insert("ghost".to_owned(), bad.nodes["a"]);
            }
            9 => {
                let mut port = bad.ports["b#id"].clone();
                port.key = "b#ghost".into();
                bad.ports.insert(port.key.clone(), port);
            }
            10 => {
                bad.zones.insert("removed".into(), vec![]);
            }
            11 => {
                bad.labels[0].bounds = bad.nodes["a"];
            }
            _ => {
                bad.nodes.get_mut("a").unwrap().x += 100.;
            }
        }
        assert!(
            layout::validate(&d.scene, &bad, &options).is_err(),
            "mutation {mutation}"
        );
        let fixed = layout::layout(&d.scene, &options, Some(&bad)).unwrap();
        layout::validate(&d.scene, &fixed, &options).unwrap();
        assert_eq!(fixed.nodes, d.layout.nodes);
        assert_eq!(fixed.labels, d.layout.labels);
    }
}

#[test]
fn validation_rejects_bad_options_and_parent_cycles_before_walking_routes() {
    use smarter_diagrams::layout;
    let d = compile("a -> b\nc -> d").unwrap();
    let mut scene = d.scene.clone();
    scene.nodes[0].parent = Some("b".into());
    scene.nodes[1].parent = Some("a".into());
    let opts = LayoutOptions::default();
    assert!(layout::validate(&scene, &d.layout, &opts).is_err());
    let invalid = LayoutOptions {
        grid: f64::NAN,
        ..opts
    };
    assert!(layout::validate(&d.scene, &d.layout, &invalid).is_err());
}

#[test]
fn nondefault_zone_padding_is_shared_by_svg_contours_and_cache() {
    use smarter_diagrams::{layout, render};
    let opts = LayoutOptions {
        grid: 28.,
        ..Default::default()
    };
    let d = compile_with(
        "a @pin(grid:0,0)\nb @pin(grid:10,6)\nzone prod around [a,b] [padding: 3g]",
        &opts,
        None,
    )
    .unwrap();
    let zone = &d.scene.zones[0];
    let mesh = &d.layout.zones[&zone.id];
    let contours = render::zone_contours(&d.scene, &d.layout, zone);
    assert_eq!(contours[0], *mesh);
    let path = format!(
        "data-zone=\"prod\" d=\"M {:.2} {:.2} A {:.2} {:.2} ",
        mesh[0].x,
        mesh[0].y,
        mesh[0].distance(mesh[32]) / 2.,
        mesh[16].distance(mesh[48]) / 2.
    );
    assert!(d.to_svg().contains(&path), "{path}");
    for x in [mesh[1].x + 2., f64::NAN] {
        let mut invalid = d.layout.clone();
        invalid.zones.get_mut("prod").unwrap()[1].x = x;
        assert!(layout::validate(&d.scene, &invalid, &opts).is_err());
        let fixed = layout::layout(&d.scene, &opts, Some(&invalid)).unwrap();
        assert_eq!(fixed.zones, d.layout.zones);
    }
}

#[test]
fn growing_ports_leave_a_clear_channel_for_the_next_transition() {
    let source = "n0: Browser; n1: Gateway; n2: Auth; n3: Checkout [shape: queue]\n\
        n4: Ledger; n5: API [shape: database]; n6: Worker [shape: diamond]; n7: Cache\n\
        n0 -> n1: accept; n1 -> n2: apply; n2 -> n3; n3 -> n4; n4 -> n5: apply\n\
        n5 -> n6: write; n6 -> n7: notify; n7 -> n0: retry; n2 -> n5: accept\n\
        n6 -> n1: input; n4 -> n7: apply; n7 -> n5: events";
    let l = compile(source).unwrap().layout;
    let (ledger, api) = (l.nodes["n4"], l.nodes["n5"]);
    let caption = l.labels.iter().find(|p| p.feature == "n4->n5").unwrap();
    assert!(api.right() < caption.bounds.left());
    assert!(caption.bounds.right() < ledger.left());
    assert!(
        l.routes["n4->n5"]
            .points
            .iter()
            .all(|p| (p.y - ledger.y).abs() < 1e-6)
    );

    // The square arrangement can turn up or down. The default face
    // already fits two 16px-spaced ports. At 48px it must grow.
    for port_spacing in [LayoutOptions::default().port_spacing, 48.] {
        let square = LayoutOptions {
            target_aspect_ratio: 1.,
            port_spacing,
            ..Default::default()
        };
        let l = compile_with(source, &square, None).unwrap().layout;
        let (ledger, api) = (l.nodes["n4"], l.nodes["n5"]);
        let incoming = &l.ports["n7->n5:target"];
        let outgoing = &l.ports["n5->n6:source"];
        assert_eq!(incoming.side, smarter_diagrams::model::Side::W);
        assert_eq!(outgoing.side, incoming.side);
        assert!((outgoing.point.y - incoming.point.y).abs() >= port_spacing - 1e-6);
        assert!(api.h >= port_spacing + 2. * square.corner - 1e-6);
        if port_spacing == 48. {
            assert!(api.h > ledger.h);
        }
        let (upper, lower) = if ledger.y < api.y {
            (ledger, api)
        } else {
            (api, ledger)
        };
        let caption = l.labels.iter().find(|p| p.feature == "n4->n5").unwrap();
        assert!(!caption.knockout && !caption.callout);
        assert!(upper.bottom() < caption.bounds.top());
        assert!(caption.bounds.bottom() < lower.top());
        assert!(
            l.routes["n4->n5"]
                .points
                .iter()
                .all(|p| (p.x - ledger.x).abs() < 1e-6)
        );
    }
}

#[test]
fn a_return_caption_tracks_its_own_shaft_when_another_arrow_has_the_same_target() {
    let l = compile(include_str!("fixtures/1b0b71e1-dag.diagram"))
        .unwrap()
        .layout;
    let label = l.labels.iter().find(|l| l.feature == "n9->n10").unwrap();
    // Notify belongs to Billing -> Search. The shorter Events -> Search
    // arrow below is unlabeled and must not appear to carry that text.
    assert!(label.horizontal && !label.callout);
    assert!(label.bounds.bottom() < label.anchor.y);
    assert!(l.routes["n9->n10"].points.windows(2).any(|p| {
        (p[0].y - label.anchor.y).abs() < 1e-6
            && (p[1].y - label.anchor.y).abs() < 1e-6
            && (p[0].x - label.anchor.x) * (p[1].x - label.anchor.x) <= 0.
    }));
    assert!(
        l.routes["n8->n10"]
            .points
            .iter()
            .all(|p| p.y > label.anchor.y)
    );
}

#[test]
fn a_return_label_sits_beside_its_long_run() {
    let source = "n0: Browser [shape: cache]; n1: Gateway; n2: Auth; n3: Checkout\n\
        n4: Ledger [shape: cache]; n5: API [shape: queue]; n6: Worker; n7: Cache\n\
        n0 -> n1: events; n1 -> n2: input; n0 -> n3: read; n2 -> n4: check; n2 -> n5\n\
        n0 -> n6: events; n1 -> n7: write; n2 -> n1; n6 -> n1: retry; n6 -> n3: accept\n\
        n7 -> n0; n0 -> n7: check";
    let l = compile(source).unwrap().layout;
    let caption = l.labels.iter().find(|p| p.feature == "n0->n6").unwrap();
    assert!(!caption.callout && !caption.horizontal);
    assert!(caption.bounds.bottom() < l.nodes["n0"].top());
    assert!(caption.bounds.top() > l.nodes["n6"].bottom());
}

#[test]
fn hub_inputs_line_up_when_the_opposite_branches_have_grown_the_hub() {
    for outputs in 4..=8 {
        let mut source =
            "hub: Browser\ngw -> hub: events\nworker [shape: queue]\nworker -> hub: notify\n"
                .to_owned();
        for i in 0..outputs {
            source += &format!("hub -> n{i}: input\n");
        }
        let drawing = compile(&source).unwrap();
        for id in ["gw", "worker"] {
            let y = drawing.layout.nodes[id].y;
            let points = &drawing.layout.routes[&format!("{id}->hub")].points;
            assert!(
                points.iter().all(|p| (p.y - y).abs() < 1e-6),
                "{outputs}: {points:?}"
            );
        }
    }
}

#[test]
fn branch_captions_share_an_axis_across_staggered_turns() {
    let mut source = "api -> queue: submit\nqueue: Work queue [shape: queue]\nstore: Results [shape: database]\n".to_owned();
    for i in 0..5 {
        let suffix = if i == 2 { " East" } else { "" };
        let send = if i == 1 { "ready" } else { "dispatch" };
        source +=
            &format!("w{i}: Worker {i}{suffix}\nqueue -> w{i}: {send}\nw{i} -> store: result\n");
    }
    let drawing = compile(&source).unwrap();
    let l = &drawing.layout;
    for dispatch in [true, false] {
        let mut x = None;
        for i in 0..5 {
            let id = if dispatch {
                format!("queue->w{i}")
            } else {
                format!("w{i}->store")
            };
            let label = l.labels.iter().find(|p| p.feature == id).unwrap();
            let axis = *x.get_or_insert(label.bounds.x);
            assert!(
                (label.bounds.x - axis).abs() < 0.01,
                "{id}: {axis} vs {:?}",
                label.bounds
            );
            assert!(label.horizontal && !label.knockout && !label.callout);
            assert!((label.anchor.x - axis).abs() < 0.01);
            assert!((l.nodes[&format!("w{i}")].y - label.anchor.y).abs() < 0.01);
        }
    }
}

#[test]
fn a_long_trunk_can_turn_before_the_first_fork() {
    let src = "n0: Browser [shape: diamond]\nn1: Gateway [shape: diamond]\nn2: Auth [shape: database]\nn3: Checkout\nn4: Ledger\nn5: API\nn6: Worker [shape: cache]\nn7: Cache\n\
        n0 -> n1: retry\nn1 -> n2: notify\nn2 -> n3\nn2 -> n4: update metadata\nn3 -> n5: apply\nn4 -> n6: write\nn5 -> n7: update metadata";
    let drawing = compile(src).unwrap();
    let nodes = &drawing.layout.nodes;
    assert!(nodes["n0"].x < nodes["n1"].x);
    assert_eq!(nodes["n0"].y, nodes["n1"].y);
    assert_eq!(nodes["n1"].x, nodes["n2"].x);
    assert!(nodes["n1"].y < nodes["n2"].y);
    assert_eq!(nodes["n3"].y, nodes["n4"].y);
    assert!(nodes["n3"].x < nodes["n2"].x && nodes["n4"].x > nodes["n2"].x);
    assert!(drawing.layout.labels.iter().all(|p| !p.callout));
}

#[test]
fn validation_checks_clockwise_rank_spacing_and_corners_on_unused_ports() {
    use smarter_diagrams::layout;
    for side in ["N", "E", "S", "W"] {
        let d = compile(&format!(
            "a {{ port p [side: {side}, order: 1]; port q [side: {side}, order: 2] }}"
        ))
        .unwrap();
        for issue in ["spacing", "order", "attachment"] {
            let mut invalid = d.layout.clone();
            let a = invalid.ports["a#p"].clone();
            let b = invalid.ports["a#q"].clone();
            let p = invalid.ports.get_mut("a#p").unwrap();
            if issue == "attachment" {
                let rect = invalid.nodes["a"];
                // Still on the straight painted face, but inside the 12px corner margin.
                if side == "N" || side == "S" {
                    p.point.x = rect.left() + 10.;
                    p.stub.x = p.point.x;
                } else {
                    p.point.y = rect.top() + 10.;
                    p.stub.y = p.point.y;
                }
            } else {
                p.point = b.point;
                p.stub = b.stub;
                if issue == "order" {
                    let q = invalid.ports.get_mut("a#q").unwrap();
                    q.point = a.point;
                    q.stub = a.stub;
                }
            }
            let error = layout::validate(&d.scene, &invalid, &Default::default()).unwrap_err();
            assert!(error.to_string().contains(issue), "{side} {issue}: {error}");
        }
    }
}

#[test]
fn cached_nodes_still_obey_pins_relations_and_unused_ports() {
    use smarter_diagrams::layout;
    let options = LayoutOptions::default();
    for src in [
        "a @pin(grid: 0,0)",
        "a @pin(lock: [w: 10g])",
        "a @pin(x: b.E + 10g)\nb",
        "a; b; c; align col [a,b,c]",
        "a; b; c; distribute row [a,b,c]",
        "a; b; distribute row [a,b][gap: 4g]",
        "a { port id [side: N, pos: 3g] }",
    ] {
        let d = compile(src).unwrap();
        let mut bad = d.layout.clone();
        if let Some(port) = bad.ports.get_mut("a#id") {
            port.point.x += 1.;
            port.stub.x += 1.;
        } else if src.contains("lock") {
            bad.nodes.get_mut("a").unwrap().w += 1.;
        } else {
            bad.nodes.get_mut("a").unwrap().x += 1.;
        }
        assert!(layout::validate(&d.scene, &bad, &options).is_err(), "{src}");
        let fixed = layout::layout(&d.scene, &options, Some(&bad)).unwrap();
        assert_eq!(fixed.nodes, d.layout.nodes);
        assert_eq!(fixed.ports, d.layout.ports);
    }
}

#[test]
fn stacked_views_validate_the_complete_scene_before_filtering() {
    use smarter_diagrams::{model::lower, spatial::strata, syntax::parse};
    for source in [
        "strata []",
        "strata [app, app]",
        "strata [app data]",
        "strata [app] stray",
        "strata [app]\nstrata [data]",
        "strata [app, data]\na ->",
        "strata [app, data]\nroot {",
    ] {
        let scene = lower(&parse(source));
        assert!(compile(source).is_err(), "{source}");
        assert!(
            strata(&scene, &LayoutOptions::default(), 0.).is_err(),
            "{source}"
        );
    }
    let mut scene = lower(&parse("strata [app, data]\napi -> db\ndb [stratum: data]"));
    assert!(scene.diagnostics.is_empty());
    scene.edges[0].target.node = "gone".into();
    assert!(
        strata(&scene, &LayoutOptions::default(), 0.)
            .unwrap_err()
            .to_string()
            .contains("unknown endpoint")
    );
}

#[test]
fn a_nested_service_inherits_its_plane_unless_explicitly_moved() {
    use smarter_diagrams::{model::lower, spatial::strata, syntax::parse};
    let source = "strata [app, hardware]\nrack [stratum: hardware] {\n  host\n  disk\n  agent [stratum: app]\n  host -> disk\n  agent -> host\n}";
    let scene = lower(&parse(source));
    for angle in [0., std::f64::consts::FRAC_PI_4] {
        let stack = strata(&scene, &LayoutOptions::default(), angle).unwrap();
        let app = &stack.planes[0].layout;
        let hardware = &stack.planes[1].layout;
        assert!(app.nodes.contains_key("rack.agent"));
        assert_eq!(app.nodes.len(), 1);
        assert_eq!(hardware.nodes.len(), 3);
        assert!(hardware.nodes["rack"].contains(hardware.nodes["rack.host"].center()));
        assert_eq!(hardware.routes.len(), 1);
        assert_eq!(stack.vias.len(), 1);
        assert_eq!(stack.vias[0].source, app.nodes["rack.agent"].center());
        assert_eq!(stack.vias[0].target, hardware.nodes["rack.host"].center());
    }
}
