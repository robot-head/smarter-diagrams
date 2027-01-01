//! A score is meaningful only for feasible alternatives to the same diagram.
mod common;
use smarter_diagrams::{
    Layout, LayoutEnergy, LayoutOptions, compile, compile_with,
    layout::{self, Point},
};

fn near(x: f64, y: f64) {
    assert!((x - y).abs() < 1e-6, "{x} != {y}");
}

#[test]
fn folding_an_unbalanced_tree_uses_the_requested_page_shape() {
    for source in [
        include_str!("fixtures/2ced0093-merge.diagram"),
        include_str!("fixtures/15b39110-tree.diagram"),
    ] {
        let wide = LayoutOptions::default();
        let tall = LayoutOptions {
            target_aspect_ratio: 0.6,
            ..wide.clone()
        };
        let a = compile_with(source, &wide, None).unwrap();
        let b = compile_with(source, &tall, None).unwrap();
        let page =
            |d: &smarter_diagrams::Diagram| smarter_diagrams::render::bounds(&d.scene, &d.layout);
        assert!(page(&a).w > page(&a).h && page(&b).h > page(&b).w);
        assert!(page(&a).h < page(&b).h * 0.75);
        for d in [&a, &b] {
            assert_eq!(common::crossings(d), 0);
            assert!(d.layout.labels.iter().all(|p| !p.callout));
        }
        let canonical = LayoutOptions {
            explore_candidates: false,
            ..wide.clone()
        };
        let reference = compile_with(source, &canonical, None).unwrap();
        assert!(a.energy(&wide).unwrap().total() <= reference.energy(&canonical).unwrap().total());
    }
}

#[test]
fn a_short_return_uses_the_last_two_columns_within_the_search_budget() {
    let source = include_str!("fixtures/4b5b9c34-parallel.diagram");
    // The six width trials for a seven-node pipeline use 132 states.
    // A single additional state permits the shared-column drawing.
    let draw = |shape_budget| {
        let o = LayoutOptions {
            shape_budget,
            ..Default::default()
        };
        let d = compile_with(source, &o, None).unwrap();
        assert_eq!(d.layout.shape_search_states, shape_budget);
        (d.energy(&o).unwrap(), d)
    };
    let (before, _) = draw(132);
    let (after, d) = draw(133);
    assert!(after.wire < before.wire * 0.7 && after.total() < before.total());
    let n = &d.layout.nodes;
    near(n["n1"].x, n["n4"].x);
    near(n["n4"].x, n["n5"].x);
    near(n["n2"].x, n["n6"].x);
    near(n["n5"].y, n["n6"].y);
    assert_eq!(d.layout.labels.len(), 7);
    assert_eq!(d.to_svg(), compile(source).unwrap().to_svg());
}

#[test]
fn aligned_pipeline_rows_can_turn_at_a_different_bundle() {
    let source = include_str!("fixtures/bd84449f-parallel.diagram");
    let d = compile(source).unwrap();
    let n = |i| d.layout.nodes[&format!("n{i}")];
    for [a, b, c] in [[0, 1, 2], [5, 4, 3], [6, 7, 8], [11, 10, 9]] {
        near(n(a).y, n(b).y);
        near(n(b).y, n(c).y);
        near(n(a).x, n(0).x);
        near(n(b).x, n(1).x);
        near(n(c).x, n(2).x);
    }
    near(d.energy(&Default::default()).unwrap().bends, 0.);
    assert_eq!(d.layout.labels.len(), 14);
    assert!(d.layout.labels.iter().all(|p| !p.callout));
    assert_eq!(common::crossings(&d), 0);

    // Traversal follows the path even when node declarations run backwards.
    let (mut nodes, edges): (Vec<_>, Vec<_>) = source.lines().partition(|l| !l.contains(" -> "));
    nodes.reverse();
    nodes.extend(edges);
    let reversed = compile(&nodes.join("\n")).unwrap();
    assert_eq!(d.layout.nodes, reversed.layout.nodes);
    assert_eq!(d.layout.routes, reversed.layout.routes);
    assert_eq!(d.layout.labels, reversed.layout.labels);
}

#[test]
fn a_column_grid_aligns_both_ends_to_existing_columns() {
    // A 2–3–2 path can start over the middle stage of its return.
    let d = compile(include_str!("fixtures/3f23eef7-parallel.diagram")).unwrap();
    let n = &d.layout.nodes;
    near(n["n0"].x, n["n3"].x);
    near(n["n0"].x, n["n6"].x);
    near(n["n4"].x, n["n5"].x);
    assert!(n["n4"].x < n["n0"].x && n["n0"].x < n["n1"].x);
    // For a 3–4 path, matching all the interior columns would leave
    // Worker hanging to the left of the start of the first row.
    let d = compile(include_str!("fixtures/3c7d0c84-parallel.diagram")).unwrap();
    let n = &d.layout.nodes;
    near(n["n0"].x, n["n6"].x);
    near(n["n5"].y, n["n6"].y);
    near(n["n2"].x, n["n3"].x);
}

#[test]
fn a_short_vertical_elbow_gets_room_for_its_own_caption() {
    let source = include_str!("fixtures/7164abcd-tier-07.diagram");
    let d = compile(source).unwrap();
    let o = LayoutOptions::default();
    let e = d.energy(&o).unwrap();
    assert!(e.bends <= 16. * o.weights.bend, "{e:?}");
    assert_eq!(common::crossings(&d), 0);
    assert_eq!(d.layout.labels.len(), 13);
    assert!(d.layout.labels.iter().all(|label| !label.callout));
    let p = d
        .layout
        .labels
        .iter()
        .find(|p| p.feature == "u2->u8")
        .unwrap();
    assert_eq!(p.text, "needs review");
    // Between the two neighboring exits the words need to sit well
    // below the turn to Workers and alongside the turn to Cold archive.
    let y = d.layout.routes["u2->u7"]
        .points
        .iter()
        .map(|p| p.y)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(p.bounds.top() - y > p.bounds.h);
    let nodes = &d.layout.nodes;
    assert!(nodes["u3"].top() - nodes["u2"].bottom() >= 2. * o.margin);
    assert_eq!(
        d.to_svg(),
        compile_with(source, &o, Some(&d.layout)).unwrap().to_svg()
    );
}

#[test]
fn rerouting_one_of_several_crossings_keeps_the_search_bounded() {
    let o = LayoutOptions::default();
    for (source, allowed) in [
        (include_str!("fixtures/1909abf4-mixer.diagram"), 1),
        (include_str!("fixtures/1e67e67d-mixer.diagram"), 1),
        (include_str!("fixtures/bc62418-mixer.diagram"), 0),
    ] {
        let d = compile(source).unwrap();
        let e = d.energy(&o).unwrap();
        assert!(d.layout.shape_search_states <= o.shape_budget);
        assert!(d.layout.labels.iter().all(|label| !label.callout));
        assert!(common::crossings(&d) <= allowed, "{e:?}");
        assert!(e.crossings <= allowed as f64 * o.weights.crossing + 1e-6);
    }
}

#[test]
fn compact_finalists_get_room_for_a_crossing_and_finish_within_budget() {
    let o = LayoutOptions::default();
    // The clearance penalty is quadratic. Allow 0.01 px on the shortest arm.
    let clearance = o.stub.max(2. * o.lane_spacing);
    let crossing_limit = o.weights.crossing * (1. + (0.01 / clearance).powi(2));
    for (source, turns, ceiling) in [
        // The closer crossing can be opened without the wide return.
        // The full SVG margins add 16.67 to this drawing’s frame cost.
        (include_str!("fixtures/a82438a2-dag.diagram"), 13., 4350.),
        // Pruned swaps leave enough work to straighten Events → Billing.
        (include_str!("fixtures/88e10aec-mixer.diagram"), 19., 5400.),
        // An additional shuffled start used to displace an 11-bend solution.
        (include_str!("fixtures/ff61d03c-state.diagram"), 11., 4400.),
        // A gap behind the dot is too narrow to move “update metadata”
        // to the right of Browser → Gateway. Try the full width as well.
        (include_str!("fixtures/fcd657a0-state.diagram"), 11., 4700.),
    ] {
        let d = compile(source).unwrap();
        let e = d.energy(&o).unwrap();
        assert!(d.layout.shape_search_states <= o.shape_budget);
        assert!(d.layout.labels.iter().all(|label| !label.callout));
        assert!(common::crossings(&d) <= 1);
        assert!(e.crossings <= crossing_limit, "{e:?}");
        assert!(
            e.bends <= turns * o.weights.bend && e.total() < ceiling,
            "{e:?}"
        );
    }
}

#[test]
fn a_transfer_between_forks_can_take_the_turn_itself() {
    let source = include_str!("fixtures/paired-forks.diagram");
    let o = LayoutOptions::default();
    let canonical = LayoutOptions {
        explore_candidates: false,
        ..o.clone()
    };
    let reference = compile_with(source, &canonical, None).unwrap();
    let d = compile(source).unwrap();
    let e = d.energy(&o).unwrap();
    assert!(e.total() <= reference.energy(&canonical).unwrap().total() + 1e-6);
    assert!(e.bends <= 5. * o.weights.bend, "{e:?}");
    assert_eq!(common::crossings(&d), 0);
    assert_eq!(d.layout.routes.len(), 8);
    assert_eq!(d.layout.labels.len(), 7);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    assert!(d.layout.shape_search_states <= o.shape_budget);
}

#[test]
fn a_short_offset_between_branches_can_be_straightened() {
    let d = compile(include_str!("fixtures/adjacent-branches.diagram")).unwrap();
    assert_eq!(common::crossings(&d), 0);
    let label = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "u2->u5")
        .unwrap();
    assert_eq!(label.text, "needs review");
    assert!(label.knockout && !label.callout);
    let points = &d.layout.routes[&label.feature].points;
    for p in points {
        near(p.y, label.anchor.y);
    }
    let o = LayoutOptions::default();
    assert!(d.energy(&o).unwrap().bends <= o.weights.bend * 16.);
}

#[test]
fn two_full_port_faces_can_still_share_a_straight_track() {
    let d = compile(include_str!("fixtures/bdae19a3-mixer.diagram")).unwrap();
    let path = &d.layout.routes["n12->n8"].points;
    assert!(path.iter().all(|p| (p.y - path[0].y).abs() < 1e-6));
    assert!(common::crossings(&d) <= 1);
    let label = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "n12->n8")
        .unwrap();
    assert!(!label.callout && label.text == "read");
    near(label.anchor.y, path[0].y);
    assert!(d.energy(&LayoutOptions::default()).is_ok());
}

#[test]
fn closing_space_keeps_the_ends_of_captions_away_from_adjacent_elbows() {
    let d = compile(
        "a: Input [shape: queue]\nb: Storage [shape: database]\n\
         a <-> b: publish\na -> a: publish\nb -> b: 使い方\nb -> a: subject",
    )
    .unwrap();
    assert_eq!(d.layout.labels.len(), 4);
    for label in &d.layout.labels {
        let guard = label.bounds.inflate(8.);
        for route in d.layout.routes.values().filter(|r| r.edge != label.feature) {
            assert!(
                route.points.windows(2).all(|p| !guard.blocks(p[0], p[1])),
                "{} too close to {}",
                label.feature,
                route.edge
            );
        }
    }
}

#[test]
fn finishing_two_columns_removes_the_outer_notify_detour() {
    let source = include_str!("fixtures/5d96c045-dag.diagram");
    let o = LayoutOptions::default();
    let search_off = LayoutOptions {
        explore_candidates: false,
        ..o.clone()
    };
    let initial = compile_with(source, &search_off, None).unwrap();
    let before = initial.energy(&o).unwrap();
    let d = compile(source).unwrap();
    let after = d.energy(&o).unwrap();
    assert_eq!(d.layout.labels.len(), 8);
    assert!(d.layout.labels.iter().all(|label| !label.callout));
    assert!(d.layout.shape_search_states <= o.shape_budget);
    assert_eq!(common::crossings(&d), 0);
    near(after.bends + after.detours, 0.);
    assert!(after.wire < before.wire && after.total() < before.total());
}

#[test]
fn a_weight_override_preserves_the_other_terms() {
    let o = LayoutOptions::default();
    let changed: LayoutOptions = serde_json::from_str(r#"{"weights":{"length":3.0}}"#).unwrap();
    let d = compile("a @pin(grid:0,0)\nb @pin(grid:30,10)\na.E -> b.W: cost").unwrap();
    let before = d.energy(&o).unwrap();
    let after = d.energy(&changed).unwrap();
    assert!(before.wire > 0. && before.bends > 0. && before.captions > 0.);
    near(after.wire, 2. * before.wire);
    near(after.bends, before.bends);
    near(after.captions, before.captions);
    let bad: LayoutOptions = serde_json::from_str(r#"{"weights":{"length":-1}}"#).unwrap();
    assert!(d.energy(&bad).is_err());
}

#[test]
fn empty_canvas_costs_nothing_and_invalid_input_has_no_score() {
    let o = LayoutOptions::default();
    assert_eq!(
        compile("").unwrap().energy(&o).unwrap(),
        LayoutEnergy::default()
    );
    let mut pinned = compile("a @pin(grid: 4,0)").unwrap();
    pinned.layout.nodes.get_mut("a").unwrap().x -= o.grid;
    assert!(pinned.energy(&o).is_err());
    let mut d = compile("a -> b: request").unwrap();
    for value in [f64::INFINITY, f64::NAN, -1.] {
        d.layout.stability.squared_drift = value;
        assert!(d.energy(&o).is_err());
    }
    d.layout.stability.squared_drift = 0.;
    d.layout.labels.clear();
    assert!(d.energy(&o).is_err());
}

#[test]
fn straight_run_and_crossing_are_independent_of_route_subdivision() {
    let o = LayoutOptions::default();
    let mut d=compile("a @pin(grid: 0,0)\nb @pin(grid: 32,0)\nc @pin(grid: 16,-18)\nd @pin(grid: 16,18)\na.E@0.5 -> b.W@0.5\nc.S@0.5 -> d.N@0.5").unwrap();
    // Make a known direct cross even if the router found a way around it.
    let mut wire = 0.;
    for r in d.layout.routes.values_mut() {
        let p = &mut r.points;
        let end = p.len();
        wire += p[0].distance(p[end - 1]) / o.grid * o.weights.length;
        p.drain(2..end - 2);
    }
    let cost = d.energy(&o).unwrap();
    near(cost.wire, wire);
    near(cost.bends, 0.);
    near(cost.detours, 0.);
    near(cost.crossings, o.weights.crossing);
    near(cost.total(), wire + o.weights.crossing + cost.frame);
    for route in d.layout.routes.values_mut() {
        route.points.insert(2, Point::new(16. * o.grid, 0.));
    }
    assert_eq!(common::crossings(&d), 1);
    assert_eq!(cost, d.energy(&o).unwrap());

    // The painted break needs space even on the approach to a crossing.
    // Turn half a clearance before it, keeping the subdivision point.
    let x = 16. * o.grid;
    let end = x - o.stub * 0.5;
    let r = d.layout.routes.get_mut("a->b").unwrap();
    r.points.splice(
        2..2,
        [
            Point::new(end - 48., 0.),
            Point::new(end - 48., -40.),
            Point::new(end, -40.),
            Point::new(end, 0.),
        ],
    );
    assert_eq!(common::crossings(&d), 1);
    near(d.energy(&o).unwrap().crossings, 1.25 * o.weights.crossing);

    let mut inline =
        compile("a @pin(grid:0,0)\nb @pin(grid:32,0)\na -> b: retry @label(slot:inline)").unwrap();
    let cost = inline.energy(&o).unwrap();
    let caption = &inline.layout.labels[0];
    assert!(caption.knockout && !caption.callout);
    let r = inline.layout.routes.get_mut(&caption.feature).unwrap();
    let i = r.points.partition_point(|p| p.x < caption.anchor.x - 1.);
    r.points.insert(i, caption.anchor.offset(-1., 0.));
    assert_eq!(cost, inline.energy(&o).unwrap());
}

#[test]
fn parallel_arrows_charge_for_the_full_svg_mask() {
    let o = LayoutOptions::default();
    let d = compile(
        "a @pin(grid: 0, 0)\nb @pin(grid: 32, 0)\n\
         a.E -> b.W: keep @label(slot: inline, slide: 0.5)\n\
         a.E -> b.W: send @label(slot: inline, slide: 0.5)\n",
    )
    .unwrap();
    let svg = d.to_svg();
    let mut cost = 0.;
    assert_eq!(d.layout.labels.len(), 2);
    for p in &d.layout.labels {
        assert!(p.horizontal && p.knockout && !p.callout);
        let points = &d.layout.routes[&p.feature].points;
        let length = points[0].distance(*points.last().unwrap());
        let width = p.bounds.w + 8.;
        assert!(svg.contains(&format!(
            r#"width="{width:.2}" height="{:.2}" rx="5" fill="black""#,
            p.bounds.h + 8.
        )));
        cost += o.weights.pill * width / length;
    }
    near(d.energy(&o).unwrap().captions, cost);
}

#[test]
fn whole_drawing_translation_is_free_but_stretching_and_flips_cost_work() {
    let o = LayoutOptions::default();
    let draw = |ax, ay, bx, prior: Option<&Layout>| {
        compile_with(
            &format!("a @pin(grid: {ax},{ay})\nb @pin(grid: {bx},{ay})\na -> b: request\n"),
            &o,
            prior,
        )
        .unwrap()
    };
    let original = draw(0, 0, 30, None);
    let a = original.energy(&o).unwrap();
    let rigid = draw(-7, 3, 23, Some(&original.layout));
    let b = rigid.energy(&o).unwrap();
    near(a.total(), b.total());
    near(b.movement, 0.);
    let stretched = draw(0, 0, 34, Some(&original.layout)).energy(&o).unwrap();
    near(stretched.wire - a.wire, 4. * o.weights.length);
    // Removing the mean motion leaves two displacements of two grid units.
    near(
        stretched.movement,
        o.weights.length * (8. + (4_f64 / 30.).powi(2)),
    );
    assert!(stretched.total() > b.total());
    let flipped = draw(30, 0, 0, Some(&original.layout));
    assert_eq!(flipped.layout.stability.order_flips, 1);
    assert!(flipped.energy(&o).unwrap().movement >= o.weights.flip);
    let cached = draw(30, 0, 0, Some(&flipped.layout));
    near(cached.energy(&o).unwrap().movement, 0.);
}

#[test]
fn moving_coincident_centers_together_introduces_no_distortion() {
    let d = compile("parent { child }").unwrap();
    let mut old = d.layout.clone();
    for r in old.nodes.values_mut() {
        r.x = 0.;
        r.y = 0.;
    }
    let mut moved = old.clone();
    for r in moved.nodes.values_mut() {
        r.x = 16.;
        r.y = 8.;
    }
    near(
        layout::stability(&d.scene, &old, &moved).proximity_distortion,
        0.,
    );
}

#[test]
fn detours_and_remote_captions_increase_their_own_components() {
    let o = LayoutOptions::default();
    let mut d = compile("a @pin(grid:0,0)\nb @pin(grid:30,0)\na.E -> b.W").unwrap();
    let before = d.energy(&o).unwrap();
    let path = &mut d.layout.routes.get_mut("a->b").unwrap().points;
    let (left, right) = (path[1], path[path.len() - 2]);
    path.splice(
        2..path.len() - 2,
        [left.offset(0., 240.), right.offset(0., 240.)],
    );
    let after = d.energy(&o).unwrap();
    near(after.bends - before.bends, 4. * o.weights.bend);
    near(after.wire - before.wire, 480. / o.grid * o.weights.length);
    assert!(after.detours > before.detours && after.total() > before.total());

    let labeled = |y| {
        compile(&format!(
            "a @pin(grid:0,0)\nb @pin(grid:30,0)\na.E -> b.W: cost @label(x: 15g, y: {y})"
        ))
        .unwrap()
    };
    let local = labeled(-24);
    let remote = labeled(-96);
    assert!(!local.layout.labels[0].callout && remote.layout.labels[0].callout);
    let (a, b) = (local.energy(&o).unwrap(), remote.energy(&o).unwrap());
    near(a.wire, b.wire);
    assert!(b.captions > a.captions && b.total() > a.total());
}

#[test]
fn moving_a_port_around_the_back_cannot_disguise_extra_travel() {
    let o = LayoutOptions::default();
    let bypass = |side| {
        let source = format!("a @pin(grid:0,0)\nb @pin(grid:24,0)\na.E@0.5 -> b.{side}@0.5");
        let mut d = compile(&source).unwrap();
        let p = &mut d.layout.routes.get_mut("a->b").unwrap().points;
        let (a, b) = (p[1], p[p.len() - 2]);
        p.splice(2..p.len() - 2, [a.offset(0., -192.), b.offset(0., -192.)]);
        d.energy(&o).unwrap()
    };
    let (near, far) = (bypass("W"), bypass("E"));
    assert!(near.detours > 0.);
    assert_eq!(near.bends, far.bends);
    assert!(far.wire > near.wire && far.detours > near.detours);
}

#[test]
fn a_false_junction_costs_more_than_a_crossing_and_is_still_measurable() {
    let o = LayoutOptions::default();
    let mut d = compile(
        "a @pin(grid:-20,0)\nb @pin(grid:0,-16)\nc @pin(grid:20,0)\nd @pin(grid:0,16)\na.E@0.5 -> b.S@0.5\nc.W@0.5 -> d.N@0.5",
    ).unwrap();
    for route in d.layout.routes.values_mut() {
        let p = &mut route.points;
        p.splice(2..p.len() - 2, [Point::new(0., 0.)]);
    }
    assert!(
        smarter_diagrams::lint::lint(&d)
            .iter()
            .any(|f| f.code == "touching-elbows")
    );
    let cost = d.energy(&o).unwrap();
    assert!(cost.total().is_finite() && cost.crossings > o.weights.crossing);
}
