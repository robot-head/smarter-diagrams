//! Exercise the public layout, camera and document paths together.
use smarter_diagrams::{
    Diagram, Document, LayoutOptions, Viewport, compile, compile_with,
    edit::TextPatch,
    layout::{self, Rect},
    render,
    syntax::Span,
};

const JOIN: &str = include_str!("fixtures/viewport/join.diagram");
const PARALLEL: &str = include_str!("fixtures/viewport/parallel.diagram");
const NOTIFY: &str = include_str!("fixtures/viewport/notify.diagram");
const PATHS: &str = include_str!("fixtures/viewport/paths.diagram");
const RETURN: &str = include_str!("fixtures/viewport/return.diagram");
const HUB: &str = include_str!("fixtures/viewport/hub.diagram");
const TRANSFER: &str = include_str!("fixtures/viewport/transfer.diagram");
const SPLIT: &str = include_str!("fixtures/viewport/split.diagram");
const PHONE: Viewport = Viewport {
    width: 360.,
    height: 640.,
};
const DESKTOP: Viewport = Viewport {
    width: 1280.,
    height: 800.,
};

fn options(view: Viewport) -> LayoutOptions {
    LayoutOptions {
        viewport: Some(view),
        ..Default::default()
    }
}

fn fitted(d: &Diagram, view: Viewport) -> f64 {
    let frame = render::bounds(&d.scene, &d.layout);
    let (box_, scale) = view.fit(frame).unwrap();
    assert_eq!(box_.center(), frame.center());
    assert!(frame.encloses(box_));
    assert!(box_.w * scale <= view.width + 1e-6 && box_.h * scale <= view.height + 1e-6);
    // Check every caption, node and routed corner, independently of the score.
    for r in d
        .layout
        .nodes
        .values()
        .chain(d.layout.labels.iter().map(|p| &p.bounds))
    {
        assert!(box_.encloses(*r));
    }
    for p in d.layout.routes.values().flat_map(|r| &r.points) {
        assert!(box_.contains(*p));
    }
    scale * d.layout.typography.caption_size()
}

fn warm(source: &str, d: &Diagram, o: &LayoutOptions) {
    let next = compile_with(source, o, Some(&d.layout)).unwrap();
    assert_eq!(next.layout.solved_nodes, 0);
    assert_eq!(next.layout.reused_routes, d.layout.routes.len());
    assert_eq!(next.to_svg(), d.to_svg());
}

fn compare(source: &str, view: Viewport) -> Diagram {
    let o = options(view);
    let before = compile(source).unwrap();
    let after = compile_with(source, &o, None).unwrap();
    layout::validate(&after.scene, &after.layout, &o).unwrap();
    assert!(after.layout.shape_search_states <= o.shape_budget);
    assert_eq!(
        before.layout.nodes.keys().collect::<Vec<_>>(),
        after.layout.nodes.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        before.layout.routes.keys().collect::<Vec<_>>(),
        after.layout.routes.keys().collect::<Vec<_>>()
    );
    assert_eq!(before.layout.labels.len(), after.layout.labels.len());
    assert!(fitted(&after, view) + 1e-6 >= fitted(&before, view));
    for target in [
        &o,
        &LayoutOptions {
            target_aspect_ratio: view.width / view.height,
            ..Default::default()
        },
    ] {
        let a = before.energy(target).unwrap();
        let b = after.energy(target).unwrap();
        assert!(b.total() <= a.total() + 1e-6);
        assert!(b.crossings <= a.crossings && b.bends <= a.bends && b.direction <= a.direction);
    }
    warm(source, &after, &o);
    after
}

#[test]
fn trims_only_available_export_padding_and_keeps_the_scale_uniform() {
    let frame = Rect::new(-120., 50., 816., 514.);
    let (box_, scale) = PHONE.fit(frame).unwrap();
    assert!((scale - 336. / 720.).abs() < 1e-8);
    assert_eq!(box_.center(), frame.center());
    assert!((box_.w * scale - 360.).abs() < 1e-6);
    assert_eq!(box_.h, frame.h);
    assert_eq!(DESKTOP.fit(frame).unwrap(), (frame, 1.));
    let narrow = Viewport {
        width: 100.,
        height: 400.,
    };
    assert!((narrow.fit(frame).unwrap().1 - 92. / 720.).abs() < 1e-8);
    let giant = Rect::new(0., 0., 5000., 3000.);
    assert_eq!(narrow.fit(giant).unwrap().0, giant);
    assert!(PHONE.fit(Rect::new(0., 0., f64::NAN, 100.)).is_err());
}

#[test]
fn a_split_and_a_second_join_reuse_one_hub_and_clear_the_middle_caption() {
    let d = compare(JOIN, PHONE);
    let l = &d.layout;
    assert_eq!(l.nodes.len(), 10);
    assert_eq!(l.routes.len(), 12);
    assert!(fitted(&d, PHONE) > 11.);
    let spine = ["n0", "n1", "n4", "n6", "n8", "n9"];
    for pair in spine.windows(2) {
        let a = l.nodes[pair[0]];
        let b = l.nodes[pair[1]];
        assert!(b.top() > a.bottom() && (a.x - b.x).abs() < 1e-6);
    }
    let p = l.labels.iter().find(|p| p.feature == "n4->n6").unwrap();
    assert_eq!(p.text.replace('\n', " "), "update metadata");
    assert!(!p.callout && !p.knockout && !p.horizontal);
    assert!((p.anchor.x - l.nodes["n6"].x).abs() < 1e-6);
    assert!(p.anchor.y > l.nodes["n4"].bottom() && p.anchor.y < l.nodes["n6"].top());
    assert!(p.bounds.top() < p.anchor.y && p.bounds.bottom() > p.anchor.y);
    assert!(p.bounds.right() < p.anchor.x || p.bounds.left() > p.anchor.x);
    assert!(l.labels.iter().all(|p| !p.callout && !p.knockout));
}

#[test]
fn four_forks_can_keep_two_columns_even_with_several_interrupted_shafts() {
    let d = compare(include_str!("fixtures/viewport/four-forks.diagram"), PHONE);
    assert_eq!(d.layout.nodes.len(), 13);
    assert_eq!(d.layout.routes.len(), 16);
    assert!(fitted(&d, PHONE) > 9.5);
    assert!(d.layout.labels.iter().all(|p| !p.knockout && !p.callout));
}

#[test]
fn upright_boxes_need_enough_separation_after_exchanging_rows_and_columns() {
    let d = compare(include_str!("fixtures/viewport/nested.diagram"), PHONE);
    assert!(fitted(&d, PHONE) > 12.);
    assert_eq!(d.energy(&options(PHONE)).unwrap().bends, 0.);
    let l = &d.layout;
    for (left, right) in [("u0", "u7"), ("u1", "u6"), ("u2", "u5"), ("u3", "u4")] {
        let a = l.nodes[left];
        let b = l.nodes[right];
        assert_eq!(a.x, l.nodes["u0"].x);
        assert_eq!(b.x, l.nodes["u7"].x);
        assert_eq!(a.y, b.y);
        assert!(a.right() < b.left());
    }
    assert!(l.labels.iter().all(|p| !p.knockout && !p.callout));
}

#[test]
fn parallel_lanes_at_680_by_500_stay_distinct_and_readable() {
    let view = Viewport {
        width: 680.,
        height: 500.,
    };
    let d = compare(PARALLEL, view);
    assert!(fitted(&d, view) >= 13.5);
    let mut lanes: Vec<_> = d
        .layout
        .labels
        .iter()
        .filter(|l| l.feature.starts_with("n0->n1"))
        .collect();
    assert_eq!(lanes.len(), 3);
    lanes.sort_by(|a, b| a.anchor.y.total_cmp(&b.anchor.y));
    assert!(
        lanes
            .iter()
            .all(|p| !p.knockout && !p.callout && !p.text.contains('\n'))
    );
    assert!(
        lanes
            .windows(2)
            .all(|pair| pair[1].anchor.y - pair[0].anchor.y >= 16.)
    );
}

#[test]
fn repeated_captions_stay_on_opposite_sides_of_their_arrows() {
    let view = Viewport {
        width: 680.,
        height: 500.,
    };
    let d = compare(NOTIFY, view);
    let mut lanes: Vec<_> = d
        .layout
        .labels
        .iter()
        .filter(|p| p.text == "notify")
        .collect();
    assert_eq!(lanes.len(), 2);
    assert!(
        lanes
            .iter()
            .all(|p| !p.knockout && !p.callout && p.horizontal)
    );
    lanes.sort_by(|a, b| a.anchor.y.total_cmp(&b.anchor.y));
    assert!(lanes[0].bounds.bottom() < lanes[0].anchor.y);
    assert!(lanes[1].bounds.top() > lanes[1].anchor.y);
}

#[test]
fn independent_paths_share_columns_without_losing_the_isolated_node() {
    let d = compare(PATHS, PHONE);
    assert!(fitted(&d, PHONE) > 13.);
    let nodes = &d.layout.nodes;
    for ids in [
        ["n0", "n1", "n2"],
        ["n3", "n4", "n5"],
        ["n6", "n7", "n8"],
        ["n9", "n10", "n11"],
    ] {
        for pair in ids.windows(2) {
            let (a, b) = (nodes[pair[0]], nodes[pair[1]]);
            assert!(a.bottom() < b.top() && (a.x - b.x).abs() < 1e-6);
        }
    }
    assert!(nodes["n0"].right() < nodes["n3"].left());
    assert!(nodes["n2"].bottom() < nodes["n6"].top());
    assert!(nodes["n8"].bottom() < nodes["n12"].top());
}

#[test]
fn long_return_arrows_get_an_unbroken_run_and_an_exact_arc_fraction() {
    let d = compare(RETURN, PHONE);
    assert!(fitted(&d, PHONE) > 9.);
    for name in ["n3->n7", "n5->n6"] {
        let l = &d.layout;
        let p = l.labels.iter().find(|p| p.feature == name).unwrap();
        assert!(!p.horizontal && !p.callout && !p.knockout);
        let route = &l.routes[name].points;
        assert!(render::at_arc(route, p.slide).distance(p.anchor) < 1e-6);
    }
}

#[test]
fn turning_a_hub_preserves_upright_nodes_and_readable_gaps() {
    let d = compare(HUB, PHONE);
    assert!(fitted(&d, PHONE) > 11.);
    let nodes = &d.layout.nodes;
    for (n, a) in nodes {
        for (m, b) in nodes {
            if m != n {
                assert!(!a.inflate(2. * options(PHONE).margin).intersects(*b));
            }
        }
    }
    assert!(nodes["n3"].bottom() < nodes["n0"].top());
    assert!(nodes["n0"].bottom() < nodes["n6"].top());
}

#[test]
fn a_named_port_in_a_container_keeps_its_authored_face_and_ratio() {
    let source = "team: Team {\n  api: Gateway {\n    port requests [side: E, ratio: 0.5]\n  }\n  worker: Worker\n  api#requests -> worker: send\n}\nclient -> team.api: receive\n";
    let mut doc = Document::with_options(source, options(DESKTOP)).unwrap();
    for size in [PHONE, DESKTOP] {
        doc.set_viewport(size).unwrap();
        let d = doc.snapshot();
        let e = d
            .scene
            .edges
            .iter()
            .find(|e| e.source.port.is_some())
            .unwrap();
        let a = d.layout.nodes[&e.source.node];
        let port = &d.layout.ports[&layout::port_key(e, true)];
        assert_eq!(port.side, smarter_diagrams::model::Side::E);
        assert!((port.point.y - a.y).abs() < 1e-6);
        assert!(d.layout.nodes["team"].encloses(a));
        layout::validate(&d.scene, &d.layout, doc.options()).unwrap();
        warm(source, &d, doc.options());
    }
}

#[test]
fn a_pinned_fan_uses_the_same_energy_guards_and_retains_its_hub() {
    let source = include_str!("fixtures/viewport/pinned.diagram");
    let before = compile(source).unwrap();
    for view in [
        PHONE,
        Viewport {
            width: 640.,
            height: 640.,
        },
        DESKTOP,
    ] {
        let drawing = compare(source, view);
        let hub = drawing.layout.nodes["hub"];
        assert_eq!((hub.x, hub.y), (448., 400.));
        if view == PHONE {
            assert!(fitted(&drawing, view) > fitted(&before, view) + 3.);
        }
    }
}

#[test]
fn a_single_bank_can_grow_at_the_pin_without_taking_more_turns() {
    let d = compare(include_str!("fixtures/viewport/pinned-bank.diagram"), PHONE);
    let hub = d.layout.nodes["hub"];
    assert_eq!((hub.x, hub.y), (448., 400.));
    assert!(fitted(&d, PHONE) > 10.);
    for i in 0..8 {
        assert!(d.layout.nodes[&format!("dest{i}")].left() > hub.right());
    }
}

#[test]
fn a_nearly_spent_budget_can_still_buy_a_portrait_ordering() {
    let d = compare(
        include_str!("fixtures/viewport/short-budget.diagram"),
        PHONE,
    );
    assert!(fitted(&d, PHONE) > 9.);
}

#[test]
fn wide_split_keeps_single_lines_when_wrapping_cannot_improve_zoom() {
    let view = Viewport {
        width: 720.,
        height: 450.,
    };
    let d = compare(SPLIT, view);
    assert!(d.layout.labels.iter().all(|p| !p.text.contains('\n')));
    let portrait = compare(SPLIT, PHONE);
    assert!(fitted(&portrait, PHONE) > fitted(&d, PHONE) + 0.5);
}

#[test]
fn two_banks_leave_room_for_the_middle_arrows_to_run_straight() {
    let source = include_str!("fixtures/viewport/banks.diagram");
    let d = compare(source, PHONE);
    assert!(fitted(&d, PHONE) > 7.5);
    let l = &d.layout;
    let chain = ["src", "stage0", "stage1", "stage2", "hub"].map(|id| l.nodes[id]);
    for pair in chain.windows(2) {
        assert!((pair[0].x - pair[1].x).abs() < 1e-6);
        assert!(pair[0].bottom() < pair[1].top());
    }
    assert!(l.nodes["in4"].bottom() < l.nodes["dest0"].top());
    for i in 3..=6 {
        let path = &l.routes[&format!("hub->dest{i}")].points;
        assert!(path.iter().all(|p| (p.y - path[0].y).abs() < 1e-6));
    }
}

#[test]
fn an_outer_arrow_clears_a_wider_box_two_steps_up_the_column() {
    let d = compare(include_str!("fixtures/viewport/archive.diagram"), PHONE);
    assert!(fitted(&d, PHONE) > 7.);
    let wide = d.layout.nodes["p3"];
    let hub = d.layout.nodes["p1"];
    assert!(wide.w > hub.w && (wide.x - hub.x).abs() < 1e-6);
    let path = &d.layout.routes["p1->p14"].points;
    let turn = path
        .windows(2)
        .find(|p| (p[0].y - p[1].y).abs() > 1e-6)
        .unwrap();
    assert!(turn[0].x + LayoutOptions::default().margin <= wide.left());
}

#[test]
fn extending_a_junction_can_shorten_the_drawing_overall() {
    let d = compare(include_str!("fixtures/viewport/dispatch.diagram"), PHONE);
    assert!(fitted(&d, PHONE) > 8.5);
    for i in 2..=4 {
        let path = &d.layout.routes[&format!("in{i}->src")].points;
        assert!(path.iter().all(|p| (p.y - path[0].y).abs() < 1e-6));
    }
}

#[test]
fn fixed_aspect_different_areas_change_the_cost_of_the_same_drawing() {
    let a = options(PHONE);
    let large = Viewport {
        width: 720.,
        height: 1280.,
    };
    let d = compare(TRANSFER, PHONE);
    let small_cost = d.energy(&a).unwrap();
    let large_cost = d.energy(&options(large)).unwrap();
    assert!(small_cost.frame > large_cost.frame);
    assert!(
        (small_cost.total() - small_cost.frame - large_cost.total() + large_cost.frame).abs()
            < 1e-6
    );
    assert!(fitted(&d, PHONE) > 12.);
    // An explicitly sized screen also works through the stateless incremental API.
    let wide = compile_with(TRANSFER, &options(DESKTOP), Some(&d.layout)).unwrap();
    assert!(fitted(&wide, DESKTOP) >= fitted(&d, DESKTOP));
    warm(TRANSFER, &wide, &options(DESKTOP));
}

#[test]
fn resizing_keeps_history_snapshots_and_small_changes_stable() {
    let mut doc = Document::with_options(JOIN, options(DESKTOP)).unwrap();
    let wide = doc.snapshot();
    let original = wide.to_svg();
    assert!(doc.set_viewport(PHONE).unwrap());
    assert_eq!(wide.to_svg(), original);
    let narrow = doc.snapshot();
    assert!(fitted(&narrow, PHONE) > fitted(&wide, PHONE) + 4.);
    assert_eq!(doc.revision(), 0);
    assert!(!doc.undo() && !doc.redo());
    for width in [360., 361., 359., 361., 360.] {
        assert!(!doc.set_viewport(Viewport { width, ..PHONE }).unwrap());
        assert_eq!(doc.snapshot().to_svg(), narrow.to_svg());
        warm(JOIN, &doc.snapshot(), doc.options());
    }
    let offset = JOIN.find("Browser").unwrap();
    doc.patch(
        0,
        &[TextPatch::replace(
            JOIN,
            Span::new(offset, offset + 7),
            "Client",
        )],
    )
    .unwrap();
    assert!(doc.snapshot().to_svg().contains("Client"));
    assert_eq!(doc.revision(), 1);
    doc.set_viewport(DESKTOP).unwrap();
    assert_eq!(doc.revision(), 1);
    assert!(doc.snapshot().to_svg().contains("Client"));
    assert!(doc.undo());
    assert_eq!(doc.snapshot().to_svg(), narrow.to_svg());
    assert!(doc.redo());
    assert!(doc.source().contains("Client"));
    assert!(!doc.redo());
}

#[test]
fn dragging_a_composed_caption_preserves_its_anchor_and_soft_break_on_reopen() {
    let mut doc = Document::with_options(JOIN, options(PHONE)).unwrap();
    let old = doc.snapshot();
    let feature = "n4->n6";
    let label = |d: &Diagram| {
        d.layout
            .labels
            .iter()
            .find(|p| p.feature == feature)
            .unwrap()
            .clone()
    };
    let p = label(&old);
    assert!(p.text.contains('\n'));
    let point = p.bounds.center().offset(0., 4.);
    let mut drag = doc.begin_drag().unwrap();
    drag.update_label(feature, point).unwrap();
    doc.commit_drag(&drag).unwrap();
    let committed = doc.snapshot();
    assert_eq!(committed.layout.nodes, old.layout.nodes);
    assert_eq!(committed.layout.routes, old.layout.routes);
    let saved = compile_with(doc.source(), doc.options(), None).unwrap();
    let q = label(&saved);
    assert_eq!(saved.layout.nodes, committed.layout.nodes);
    assert_eq!(saved.layout.routes, committed.layout.routes);
    assert_eq!(q.text, p.text);
    assert!(q.bounds.center().distance(point) < 1e-6);
    assert!(q.anchor.distance(label(&committed).anchor) < 1e-6);
    assert!(doc.undo());
    assert_eq!(doc.snapshot().to_svg(), old.to_svg());
    assert!(doc.redo());
    assert_eq!(doc.snapshot().to_svg(), committed.to_svg());
}

#[test]
fn invalid_dimensions_are_transactional_and_legacy_json_has_no_viewport() {
    let mut doc = Document::new("a -> b\n").unwrap();
    let old = doc.snapshot();
    let defaults = serde_json::to_value(doc.options()).unwrap();
    assert!(defaults.get("viewport").is_none());
    let explicit: LayoutOptions =
        serde_json::from_str(r#"{"viewport":{"width":360,"height":640}}"#).unwrap();
    assert_eq!(explicit.viewport, Some(PHONE));
    for invalid in [0., -1., f64::INFINITY, f64::NAN, 0.5] {
        let view = Viewport {
            width: invalid,
            ..PHONE
        };
        assert!(doc.set_viewport(view).is_err());
        assert!(
            compile_with(
                "a\n",
                &options(Viewport {
                    height: invalid,
                    ..PHONE
                }),
                None
            )
            .is_err()
        );
        assert_eq!(doc.options().viewport, None);
        assert!(std::sync::Arc::ptr_eq(&old, &doc.snapshot()));
        assert_eq!(doc.revision(), 0);
    }
}

#[test]
fn respects_a_shared_search_budget_and_leaves_manual_constraints_alone() {
    for budget in [0, 1, 4, 32, 128] {
        let o = LayoutOptions {
            shape_budget: budget,
            ..options(PHONE)
        };
        let d = compile_with(JOIN, &o, None).unwrap();
        assert!(d.layout.shape_search_states <= budget);
        warm(JOIN, &d, &o);
    }
    let pinned = JOIN.replace("n4: Ledger", "n4: Ledger @pin(grid: 12,8)");
    let mut doc = Document::with_options(&pinned, options(DESKTOP)).unwrap();
    let old = doc.snapshot().to_svg();
    assert!(!doc.set_viewport(PHONE).unwrap());
    let d = doc.snapshot();
    assert_eq!(d.to_svg(), old);
    assert_eq!(
        (d.layout.nodes["n4"].x, d.layout.nodes["n4"].y),
        (192., 128.)
    );
    warm(&pinned, &d, doc.options());
}
