mod common;
use common::crossings;
use layout::{LayoutOptions, Point};
use smarter_diagrams::{Document, compile, edit, layout, render};

#[test]
fn a_mesh_cannot_route_across_its_own_arrow_stub() {
    // A first path through this mesh crossed its own approach to u11.
    // Ignoring congestion instead gave it a shaft already in use. A valid
    // first path is needed even to start comparing alternative placements.
    let source = include_str!("fixtures/mesh-stubs.diagram");
    for explore_candidates in [false, true] {
        let o = LayoutOptions {
            explore_candidates,
            ..LayoutOptions::default()
        };
        let d = smarter_diagrams::compile_with(source, &o, None).unwrap();
        layout::validate(&d.scene, &d.layout, &o).unwrap();
        assert_eq!(d.layout.routes.len(), 20);
        assert_eq!(d.layout.labels.len(), 14);
        let path = &d.layout.routes["u0->u11"].points;
        assert_eq!(path[0], d.layout.ports["u0->u11:source"].point);
        assert_eq!(path.last(), Some(&d.layout.ports["u0->u11:target"].point));
        if explore_candidates {
            assert!(crossings(&d) <= 1);
            assert!(d.layout.labels.iter().all(|label| !label.callout));
        }
    }
}

#[test]
fn shared_tasks_stay_between_their_two_dispatchers() {
    let d = compile(include_str!("fixtures/shared-stages.diagram")).unwrap();
    assert_eq!(crossings(&d), 0);
    let nodes = &d.layout.nodes;
    for edge in &d.scene.edges {
        assert!(nodes[&edge.source.node].right() < nodes[&edge.target.node].left());
    }
    for (first, task, second) in [("u1", "u4", "u3"), ("u3", "u6", "u2")] {
        assert!((nodes[first].x - nodes[second].x).abs() < 1e-6);
        let a = nodes[first].y;
        let b = nodes[second].y;
        assert!((a.min(b)..=a.max(b)).contains(&nodes[task].y));
    }
    // The wide diamond above the last link used to block the cut at
    // its caption anchor. Leave room for "needs review" beside the line.
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    let bounds = render::bounds(&d.scene, &d.layout);
    assert!(bounds.w < 1480., "{bounds:?}");
    layout::validate(&d.scene, &d.layout, &LayoutOptions::default()).unwrap();
}

#[test]
fn adjacent_ports_on_a_diamond_keep_their_pitch_on_the_slope() {
    let d = compile(
        "n0: Browser [shape: diamond]; n1: Gateway; n2: Auth [shape: diamond]\n\
         n3: Checkout [shape: cache]; n4: Ledger [shape: database]; n5: API [shape: database]\n\
         n6: Worker [shape: queue]; n7: Cache; n8: Events; n9: Billing; n10: Search [shape: diamond]\n\
         n0 -> n1: read; n1 -> n2: update metadata; n2 -> n3: read; n3 -> n4: input\n\
         n4 -> n5: accept; n5 -> n6: accept; n6 -> n7: update metadata; n7 -> n8: retry\n\
         n8 -> n9: audit; n9 -> n10: write; n2 -> n3: update metadata; n7 -> n8: apply\n\
         n1 -> n2; n0 -> n1: notify; n0 -> n1: write; n5 -> n6: events"
    ).unwrap();
    let ports = &d.layout.ports;
    for input in ["n1->n2:target", "n1->n2~1:target"] {
        for output in ["n2->n3:source", "n2->n3~1:source"] {
            let gap = ports[input].point.distance(ports[output].point);
            assert!(gap >= LayoutOptions::default().port_spacing - 1e-5, "{gap}");
        }
    }
    assert_eq!(crossings(&d), 0);
    assert!(d.layout.routes.values().all(|r| straight(&r.points)));
}

fn mesh_source() -> String {
    let mut source = "a: Service A\nb: Service B\nc: Service C\nx: Store X [shape: database]\ny: Store Y [shape: database]\nz: Store Z [shape: database]\n".to_owned();
    for a in ["a", "b", "c"] {
        for b in ["x", "y", "z"] {
            source.push_str(&format!("{a} -> {b}: access\n"));
        }
    }
    source
}

#[test]
fn scoped_cycle_keeps_turns_away_from_horizontal_handoffs() {
    use smarter_diagrams::model::Side;
    let mut source = String::new();
    for i in 0..8 {
        source.push_str(&format!("g{i}: Group {} {{ item: Receive }}\n", i + 1));
    }
    for i in 0..8 {
        source.push_str(&format!("g{i}.item -> g{}.item: handoff\n", (i + 1) % 8));
    }
    let d = compile(&source).unwrap();
    assert_eq!(crossings(&d), 0);
    assert_eq!(d.layout.labels.len(), 8);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    for (i, node) in (0..8).map(|i| (i, d.layout.nodes[&format!("g{i}.item")])) {
        let incoming = &d.layout.ports[&format!("g{}.item->g{i}.item:target", (i + 7) % 8)];
        let outgoing = &d.layout.ports[&format!("g{i}.item->g{}.item:source", (i + 1) % 8)];
        assert!(matches!(
            (incoming.side, outgoing.side),
            (Side::W, Side::E) | (Side::E, Side::W)
        ));
        assert!((incoming.point.y - node.y).abs() < 0.01);
        assert!((outgoing.point.y - node.y).abs() < 0.01);
    }
    assert!(d.layout.nodes["g0"].bottom() < d.layout.nodes["g7"].top());
}

#[test]
fn alternating_bridges_follow_their_row_through_each_scope() {
    for closed in [false, true] {
        let mut source = String::new();
        for i in 0..8 {
            source.push_str(&format!(
                "g{i}: Group {} {{\n read: Receive\n check: Verify\n save: Record\n read -> check: next\n check -> save: next\n}}\n",i+1));
            if closed || i < 7 {
                source.push_str(&format!("b{i}: Event bus {} [shape: queue]\n", i + 1));
            }
        }
        for i in 0..if closed { 8 } else { 7 } {
            source.push_str(&format!(
                "g{i}.save -> b{i}: handoff\nb{i} -> g{}.read: event\n",
                (i + 1) % 8
            ));
        }
        let d = compile(&source).unwrap();
        assert_eq!(crossings(&d), 0);
        assert_eq!(d.layout.labels.len(), d.scene.edges.len());
        assert!(d.layout.labels.iter().all(|l| !l.callout));
        let frame = d
            .layout
            .nodes
            .values()
            .copied()
            .reduce(layout::Rect::union)
            .unwrap();
        assert!(frame.w / frame.h < 3.5, "{frame:?}");
        let mut reversed = 0;
        for i in 0..8 {
            let read = d.layout.nodes[&format!("g{i}.read")];
            let check = d.layout.nodes[&format!("g{i}.check")];
            let save = d.layout.nodes[&format!("g{i}.save")];
            assert!((read.x - check.x) * (check.x - save.x) > 0.);
            reversed += usize::from(save.x < read.x);
        }
        assert!(reversed > 0 && reversed < 8);
    }
}

fn straight(points: &[Point]) -> bool {
    points.iter().all(|p| (p.x - points[0].x).abs() < 1e-6)
        || points.iter().all(|p| (p.y - points[0].y).abs() < 1e-6)
}

#[test]
fn unequal_order_paths_read_in_one_direction_and_share_a_centerline() {
    let d = compile(include_str!("fixtures/parallel-orders.diagram")).unwrap();
    let boxes = &d.layout.nodes;
    assert_eq!(crossings(&d), 0);
    for e in &d.scene.edges {
        assert!(boxes[&e.source.node].bottom() < boxes[&e.target.node].top());
    }
    for i in 1..4 {
        assert!(boxes[&format!("t{}", i - 1)].right() < boxes[&format!("t{i}")].left());
    }
    for id in ["request->choice", "t1->u1", "finish->notify"] {
        assert!(straight(&d.layout.routes[id].points), "{id}");
    }
    assert!(d.layout.labels.iter().all(|l| !l.callout));
}

#[test]
fn alternate_faces_clear_the_middle_region_without_routing_around_the_top_one() {
    let d = compile(include_str!("fixtures/regional-handoff.diagram")).unwrap();
    assert_eq!(crossings(&d), 0);
    let mut total = 0;
    for (id, r) in &d.layout.routes {
        let turns = r.points.windows(3).filter(|p| !straight(p)).count();
        assert!(turns <= 2, "{id} took {turns} turns");
        total += turns;
    }
    assert!(total <= 8, "{total}");
    assert!(d.layout.labels.iter().all(|l| !l.callout));
}

#[test]
fn feedback_between_services_preserves_the_request_path_and_local_captions() {
    let o = LayoutOptions::default();
    for source in [
        include_str!("fixtures/service-feedback.diagram"),
        include_str!("fixtures/service-status.diagram"),
        include_str!("fixtures/service-lookup.diagram"),
        include_str!("fixtures/service-log.diagram"),
    ] {
        let d = compile(source).unwrap();
        let boxes = &d.layout.nodes;
        assert!(boxes["ui"].right() < boxes["svc"].left());
        assert!(boxes["svc"].right() < boxes["data"].left());
        assert!(straight(&d.layout.routes["ui.token->svc.api"].points));
        assert_eq!(crossings(&d), 0, "{source}");
        assert!(d.layout.labels.iter().all(|l| !l.callout), "{source}");
        for (name, route) in &d.layout.routes {
            let bends: Vec<_> = route
                .points
                .windows(3)
                .filter(|p| !straight(p))
                .map(|p| p[1])
                .collect();
            for pair in bends.windows(2) {
                assert!(
                    pair[0].distance(pair[1]) >= 0.75 * o.stub - 1e-6,
                    "{name} {pair:?}"
                );
            }
        }
        layout::validate(&d.scene, &d.layout, &o).unwrap();
    }
}

#[test]
fn a_return_can_use_a_free_slot_beside_an_existing_exit() {
    let d = compile(include_str!("fixtures/service-return.diagram")).unwrap();
    let feedback = &d.layout.routes["data.users->svc.api"].points;
    let lookup = &d.layout.routes["svc.api->svc.users"].points;
    let turns = feedback.windows(3).filter(|p| !straight(p)).count();
    assert!(turns <= 2, "return takes {turns} turns: {feedback:?}");
    let gap = feedback.last().unwrap().distance(lookup[0]);
    assert!(gap >= LayoutOptions::default().port_spacing - 1e-6);
    assert_eq!(crossings(&d), 0);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
}

#[test]
fn a_wide_caption_on_a_terminal_run_sits_nearer_its_own_arrow() {
    let d = compile(include_str!("../examples/nmts-fragment.diagram")).unwrap();
    let label = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "leo_142.demod_ka->leo_142.isl_port")
        .unwrap();
    let other = &d.layout.routes["leo_142.demod_ka->leo_142.sat_node"].points;
    assert!(straight(other));
    let own_gap = (label.bounds.x - label.anchor.x).abs();
    let other_gap = (label.bounds.x - other[0].x).abs();
    assert!(!label.callout && own_gap + 8. < other_gap, "{label:?}");
    assert_eq!(crossings(&d), 0);
}

#[test]
fn the_large_cycle_connects_worker_to_gateway_directly() {
    let d = compile(include_str!("fixtures/quality/5eed1203-cycle.diagram")).unwrap();
    assert_eq!(crossings(&d), 0);
    assert!(straight(&d.layout.routes["n9->n10"].points));
    let label = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "n9->n10")
        .unwrap();
    assert!(!label.callout && (label.slide - 0.5).abs() < 0.02);
    // The old route took the long way around the cycle. Avoid trading a
    // shorter wire for a much taller canvas when laying out the new ring.
    let o = LayoutOptions::default();
    let energy = d.energy(&o).unwrap();
    assert!(energy.bends <= 8. * o.weights.bend, "{energy:?}");
    assert!(render::bounds(&d.scene, &d.layout).h <= 860.);
}

#[test]
fn a_long_return_centers_its_caption_on_the_open_run() {
    // Force a return with the halfway point of the path near the bend.
    // The unconstrained cycle above no longer needs this detour.
    let d = compile(
        "worker: Worker @pin(grid: 0,30)
service: Service @pin(grid: 30,0)
middle: Other @pin(grid: 0,0)
service.W -> middle.E: ack
middle.S -> worker.N: work
worker.W -> service.N: send",
    )
    .unwrap();
    let label = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "worker->service")
        .unwrap();
    assert!(!label.callout && label.horizontal);
    let run = d.layout.routes[&label.feature]
        .points
        .windows(2)
        .find(|p| p[0].distance(p[1]) > 400. && (p[0].y - p[1].y).abs() < 1e-6)
        .unwrap();
    // Channel polishing can shift the ends slightly after placement.
    let t = (label.anchor.x - run[0].x) / (run[1].x - run[0].x);
    assert!((t - 0.5).abs() < 0.02, "anchor fraction {t}");
    assert!(label.bounds.bottom() < label.anchor.y);
}

#[test]
fn opposite_handoffs_clear_the_group_walls_without_wrapping_the_destination() {
    // Generated cases 1d47b158, 99c79dd8 and b617f560. Both directions
    // can require a new attachment to release the same occupied lane.
    for (start, end, result) in [(1, 9, 8), (2, 8, 7), (2, 9, 8)] {
        let source = format!(
            "n0: Browser
west: Ingress {{ n1: Gateway; n2: Auth; n3: Checkout; n1 -> n2 -> n3: pass }}
east: Storage {{ n4: Ledger; n5: API; n6: Worker; n4 -> n5 -> n6: call }}
out: Delivery {{ n7: Cache; n8: Events; n9: Billing; n7 -> n8 -> n9: send }}
n0 -> west.n1: start
west.n3 -> east.n4: fetch
west.n{start} -> out.n{end}: trigger
east.n4 -> out.n{result}: result
out.n9 -> west.n2: retry
"
        );
        let d = compile(&source).unwrap();
        assert_eq!(crossings(&d), 0);
        assert!(d.layout.labels.iter().all(|l| !l.callout));
        let o = LayoutOptions::default();
        for id in [
            format!("west.n{start}->out.n{end}"),
            "out.n9->west.n2".into(),
        ] {
            let points = &d.layout.routes[&id].points;
            let length: f64 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
            assert!(length < 1200., "{id} {length}");
            for p in points.windows(2) {
                let (a, b) = (p[0], p[1]);
                for group in ["west", "east", "out"] {
                    let r = d.layout.nodes[group];
                    let (overlap, gap) = if (a.y - b.y).abs() < 1e-6 {
                        (
                            a.x.max(b.x).min(r.right()) - a.x.min(b.x).max(r.left()),
                            ((a.y - r.y).abs() - r.h / 2.).abs(),
                        )
                    } else {
                        (
                            a.y.max(b.y).min(r.bottom()) - a.y.min(b.y).max(r.top()),
                            ((a.x - r.x).abs() - r.w / 2.).abs(),
                        )
                    };
                    assert!(
                        overlap < 2. * o.stub || gap >= o.margin - 1e-5,
                        "{id} {group} {gap}"
                    );
                }
            }
        }
        layout::validate(&d.scene, &d.layout, &o).unwrap();
    }
}

#[test]
fn record_rows_line_up_across_owners_without_losing_flow_endpoints() {
    let d = compile(include_str!("../examples/kube-operator.diagram")).unwrap();
    let flow = &d.scene.flows[0];
    assert_eq!(flow.steps.len(), 7);
    assert_eq!(flow.edges.len(), 6);
    assert_eq!(flow.edges[0], "kubectl->apiserver.cr#spec");
    assert_eq!(flow.edges[1], "apiserver.cr->operator.informer");
    for id in &flow.edges[..2] {
        assert!(straight(&d.layout.routes[id].points), "{id}");
    }
    assert!(
        d.layout
            .routes
            .contains_key("operator.reconciler->apiserver.cr#status")
    );
    assert_eq!(crossings(&d), 0);
    assert!(d.layout.labels.iter().all(|l| !l.callout));

    let d = compile(include_str!("../examples/tala-event-platform.diagram")).unwrap();
    let id = "compute.schema#status->compute.lake";
    assert!(straight(&d.layout.routes[id].points));
    let append = d.layout.labels.iter().find(|l| l.feature == id).unwrap();
    assert!(append.horizontal && !append.callout);
}

#[test]
fn opposite_transitions_keep_their_captions_outside_the_pair() {
    let d = compile(include_str!("../examples/order-statechart.diagram")).unwrap();
    let caption = |from: &str, to: &str| {
        let prefix = "order.checkout.fulfilling.billing";
        let id = format!("{prefix}.{from}->{prefix}.{to}");
        d.layout.labels.iter().find(|l| l.feature == id).unwrap()
    };
    let decline = caption("authorizing", "retrying");
    let retry = caption("retrying", "authorizing");
    assert!(decline.horizontal && retry.horizontal);
    assert!(!decline.callout && !retry.callout);
    assert!(decline.anchor.y > retry.anchor.y);
    assert!(decline.bounds.top() > decline.anchor.y);
    assert!(retry.bounds.bottom() < retry.anchor.y);
}

#[test]
fn mixed_components_preserve_the_cycle_and_the_short_row() {
    // Interleave node and edge declarations so the local index of a port
    // is different from its index in the projected scene.
    let source = "a: Receiver\nu4: Open case [shape: diamond]\nlegend: Legend\n\
        c: Issue token [shape: database]\nb: Schedule work\ncaption: Notes\n\
        u0 -> u1: check\na -> b: new item\nu1 -> u2: accept\nu2 -> u3: put\n\
        u3 -> u4: review\nb -> c: allow\nu4 -> u5: issue\nu5 -> u6\nu6 -> u0: retry";
    let d = compile(source).unwrap();
    assert_eq!(crossings(&d), 0);
    assert!(d.layout.routes.values().all(|r| straight(&r.points)));
    let p = &d.layout.nodes;
    assert!(p["a"].x < p["b"].x && p["b"].x < p["c"].x);
    assert!((p["a"].y - p["c"].y).abs() < 1e-6);
    let ring = (0..7)
        .map(|i| p[&format!("u{i}")])
        .reduce(layout::Rect::union)
        .unwrap();
    assert!(ring.h > 160. && ring.w < 1000., "{ring:?}");
    for key in ["a", "b", "c", "legend", "caption"] {
        assert!(!ring.intersects(p[key]));
    }
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    assert!(d.layout.shape_search_states <= LayoutOptions::default().shape_budget);
}

#[test]
fn the_dispatcher_input_and_collector_output_stay_outside_the_worker_bank() {
    for tail in ["", "store -> report: show\n"] {
        let mut src =
            "store: Results [shape: database]\napi: API\nqueue: Work queue\napi -> queue: submit\n"
                .to_owned();
        for i in 0..5 {
            src.push_str(&format!("queue -> w{i}: dispatch\nw{i} -> store: result\n"));
        }
        let d = compile(&(src + tail)).unwrap();
        let p = &d.layout.nodes;
        assert!(p["api"].x < p["queue"].x && p["queue"].x < p["store"].x);
        assert!(straight(&d.layout.routes["api->queue"].points));
        if !tail.is_empty() {
            assert!(p["store"].x < p["report"].x);
            assert!(straight(&d.layout.routes["store->report"].points));
        }
        for i in 0..5 {
            let worker = p[&format!("w{i}")];
            assert!(worker.x > p["queue"].x && worker.x < p["store"].x);
        }
        assert_eq!(crossings(&d), 0);
    }
}

#[test]
fn reciprocal_arrows_stay_straight_between_asymmetric_faces() {
    let d = compile(include_str!("fixtures/ff392d79-state.diagram")).unwrap();
    for id in ["n10->n8", "n8->n10"] {
        assert!(straight(&d.layout.routes[id].points), "{id}");
    }
    assert_eq!(crossings(&d), 0);
}

#[test]
fn residual_search_keeps_the_captioned_return_clear_and_respects_the_budget() {
    let source = include_str!("fixtures/93bacd15-mixer.diagram");
    let d = compile(source).unwrap();
    assert_eq!(crossings(&d), 0);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    assert!(d.layout.shape_search_states <= LayoutOptions::default().shape_budget);
}

#[test]
fn loose_notes_do_not_split_a_connected_two_hub_mesh() {
    let mut source = String::from("note: Notes\nleft: Ingress\nright: Egress\n");
    let mut neighbors = Vec::new();
    for i in 0..7 {
        let node = format!("item{i}");
        source.push_str(&format!(
            "{node}: Store [shape: database]\nleft -> {node}: publish\n{node} -> right: read\n"
        ));
        neighbors.push(node);
    }
    source.push_str("extra: Additional information\n");
    let d = compile(&source).unwrap();
    let nodes = &d.layout.nodes;
    assert_eq!(nodes.len(), 11);
    assert_eq!(crossings(&d), 0);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    for pair in neighbors.windows(2) {
        let (a, b) = (nodes[&pair[0]], nodes[&pair[1]]);
        assert!((a.x - b.x).abs() < 1e-6 && a.bottom() < b.top());
    }
    let frame = neighbors
        .iter()
        .map(|id| nodes[id])
        .fold(nodes["left"].union(nodes["right"]), layout::Rect::union);
    for note in ["note", "extra"] {
        assert!(!nodes[note].intersects(frame.inflate(24.)));
    }
}

#[test]
fn a_caption_on_a_bent_link_does_not_need_a_leader_across_another_arrow() {
    let d = compile(include_str!("fixtures/2f9d847a-state.diagram")).unwrap();
    let validation = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "n11->n12")
        .unwrap();
    assert_eq!(validation.text, "validate access");
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    assert!(crossings(&d) <= 1);
    let frame = render::bounds(&d.scene, &d.layout);
    assert!(frame.w < 1000. && frame.h < 800., "{frame:?}");
}

#[test]
fn isolated_pair_does_not_stop_search_in_the_neighboring_mesh() {
    let d = compile(include_str!(
        "fixtures/quality/a11ce002-sparse-mesh.diagram"
    ))
    .unwrap();
    assert_eq!(d.layout.routes.len(), 11);
    assert_eq!(crossings(&d), 0);
    for route in d.layout.routes.values() {
        assert!(straight(&route.points), "{}", route.edge);
    }
    assert!(d.layout.labels.iter().all(|l| !l.callout));
}

#[test]
fn stacked_pipelines_have_room_for_the_arrow_under_an_inline_label() {
    let d = compile(
        r#"platform {
  agent: "network_agent\n(EK_SDN_AGENT)"
  mod: "platform_mod\n(EK_MODULATOR)"
  ant: "platform_ant\n(EK_ANTENNA)"
  router: "network_router\n(EK_NETWORK_NODE)"
  iface: "router_iface\n(EK_INTERFACE)"
  port: "router_port\n(EK_PORT)"
  agent -> mod: RK_CONTROLS
  mod -> ant: RK_SIGNAL_TRANSITS
  router -> iface: RK_TRAVERSES
  iface -> port: RK_TRAVERSES
}
"#,
    )
    .unwrap();
    let nodes = &d.layout.nodes;
    let gap = |a: &str, b: &str| nodes[b].top() - nodes[a].bottom();
    let mut widest = 0f64;
    let mut inset = 0;
    for e in &d.scene.edges {
        let label = d.layout.labels.iter().find(|l| l.feature == e.id).unwrap();
        let dy = gap(&e.source.node, &e.target.node);
        assert!(!label.callout && !label.horizontal);
        assert!(dy >= label.bounds.h + 40. - 1e-6, "{dy} for {}", e.id);
        widest = widest.max(dy);
        if label.knockout {
            inset += 1;
            assert!(label.bounds.top() - nodes[&e.source.node].bottom() >= 16. - 1e-6);
            assert!(nodes[&e.target.node].top() - label.bounds.bottom() >= 16. - 1e-6);
        }
    }
    assert!(inset > 0);
    assert!(gap("platform.ant", "platform.router") >= widest + 16. - 1e-6);
}

#[test]
fn pinned_bodies_leave_free_return_lanes_available_for_captions() {
    let d = compile(include_str!("fixtures/pinned-4.diagram")).unwrap();
    for i in 0..8 {
        let p = d.layout.nodes[&format!("n{i}")].center();
        assert_eq!(p.x, 384. * (i % 3) as f64);
        assert_eq!(p.y, 256. * (i / 3) as f64);
    }
    assert_eq!(crossings(&d), 0);
    let upper = &d.layout.routes["n6->n7"].points;
    let lower = &d.layout.routes["n0->n7"].points;
    assert!(upper.iter().all(|p| (p.y - upper[0].y).abs() < 1e-6));
    assert!(
        upper
            .iter()
            .all(|p| lower.iter().all(|q| p.distance(*q) >= 12. - 1e-6)),
        "the two incoming routes must remain separate: {upper:?}, {lower:?}"
    );
    let label = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "n6->n7")
        .unwrap();
    assert!(!label.callout && label.horizontal);
    assert!(
        (label.anchor.y - label.bounds.bottom() - 6.).abs() < 1e-6,
        "{label:?}"
    );
}

#[test]
fn a_short_exit_clears_the_return_lane_of_the_last_branch() {
    for source in [
        include_str!("fixtures/quality/c0ffee01-branch-join.diagram"),
        include_str!("fixtures/quality/5eed1203-branch-join.diagram"),
        include_str!("fixtures/quality/a11ce002-branch-join.diagram"),
    ] {
        let d = compile(source).unwrap();
        let pts = &d.layout.routes["yes2->join2"].points;
        let turn = Point::new(pts.last().unwrap().x, pts[0].y);
        assert!(
            pts.iter()
                .all(|p| (p.x - turn.x).abs() < 1e-6 || (p.y - turn.y).abs() < 1e-6)
        );
        assert!(d.layout.nodes["exit"].top() > turn.y);
        assert_eq!(crossings(&d), 0);
    }
}

#[test]
fn a_caption_on_the_middle_branch_clears_the_neighboring_elbow() {
    let d = compile(include_str!("fixtures/5c134da6-tree.diagram")).unwrap();
    let label = d
        .layout
        .labels
        .iter()
        .find(|p| p.feature == "n0->n5")
        .unwrap();
    assert!(!label.callout);
    let elbow = &d.layout.routes["n0->n2"].points;
    assert!(
        elbow
            .windows(2)
            .all(|p| !label.bounds.inflate(16.).blocks(p[0], p[1]))
    );
    assert_eq!(crossings(&d), 0);
}

#[test]
fn a_bypass_can_change_both_free_attachments_together() {
    let d = compile(include_str!("fixtures/8ab4ffe5-mixer.diagram")).unwrap();
    assert_eq!(crossings(&d), 0);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    // Route Gateway to Ledger around the adjacent Billing diamond.
    // Circling the whole graph also avoids the crossing but obscures the link.
    let p = &d.layout.routes["n1->n4"].points;
    let length = p.windows(2).map(|s| s[0].distance(s[1])).sum::<f64>();
    assert!(length <= 2. * p[0].manhattan_distance(*p.last().unwrap()));
}

#[test]
fn a_free_attachment_reuses_the_lane_left_after_a_port_swap() {
    let d = compile(include_str!("fixtures/quality/5eed1203-dag.diagram")).unwrap();
    let pts = &d.layout.routes["n2->n3"].points;
    assert!(pts.iter().all(|p| (p.x - pts[0].x).abs() < 1e-6));
    assert_eq!(crossings(&d), 0);
}

#[test]
fn a_return_lane_leaves_a_caption_closer_to_its_own_line() {
    let d = compile(include_str!(
        "fixtures/quality/5eed1203-sparse-mesh.diagram"
    ))
    .unwrap();
    let caption = d
        .layout
        .labels
        .iter()
        .find(|p| p.feature == "a2->b0")
        .unwrap();
    let own = (caption.bounds.y - caption.anchor.y).abs();
    let upper = d.layout.routes["a0->b2"]
        .points
        .iter()
        .map(|p| p.y)
        .fold(f64::INFINITY, f64::min);
    assert!(caption.bounds.y - upper > own + 5.);
    assert!(!caption.callout);
}

#[test]
fn sibling_captions_stay_inside_the_platform_they_describe() {
    let d = compile(include_str!("../examples/nmts-fragment.diagram")).unwrap();
    for p in &d.layout.labels {
        for platform in ["leo_142", "gs_arlington"] {
            if let Some((a, b)) = p.feature.split_once("->")
                && a.starts_with(platform)
                && b.starts_with(platform)
            {
                assert!(d.layout.nodes[platform].encloses(p.bounds), "{}", p.feature);
            }
        }
    }
}

#[test]
fn private_destinations_do_not_break_a_two_hub_mesh() {
    let d = compile(
        "a: Dispatcher\nb: Index [shape: diamond]\n\
        w1: Search\nw2: Database [shape: database]\nw3: Workers\n\
        w4: Jobs\nw5: Audit\nw6: Reports\n\
        a -> w1: new\nw1 -> b: done\na -> w2: send\n\
        a -> w3: new\nb -> w3: retry\na -> w4: send\n\
        b -> w4: ack\nb -> w5: new\nw6 -> a: retry\nw6 -> b: done",
    )
    .unwrap();
    assert_eq!(crossings(&d), 0);
    let nodes = &d.layout.nodes;
    for i in 1..=6 {
        let x = nodes[&format!("w{i}")].x;
        assert!((x - nodes["w1"].x).abs() < 1e-5);
        assert!((x - nodes["a"].x) * (x - nodes["b"].x) < 0.);
    }
    assert_eq!(d.layout.labels.len(), 10);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
}

#[test]
fn wheel_spokes_run_in_order_even_when_the_rim_reverses_direction() {
    for count in [4, 5, 6, 7, 8, 9, 10, 17, 18, 22, 23] {
        let mut source = String::new();
        for i in (0..count).rev() {
            let shape = ["cache", "rect", "queue", "database", "diamond"][i % 5];
            source.push_str(&format!("p{i}: Input queue {i} [shape: {shape}]\n"));
        }
        source.push_str("hub: Store [shape: queue]\n");
        for i in 0..count {
            let j = (i + 1) % count;
            let (a, b) = if i % 3 == 1 { (j, i) } else { (i, j) };
            source.push_str(&format!("p{a} -> p{b}: new\n"));
        }
        for i in (0..count).rev() {
            source.push_str(&if i % 2 == 0 {
                format!("p{i} -> hub: validate access\n")
            } else {
                format!("hub -> p{i}: send\n")
            });
        }
        let d = compile(&source).unwrap();
        let nodes = &d.layout.nodes;
        let (top, hub, bottom) = (nodes["p0"], nodes["hub"], nodes[&format!("p{}", count / 2)]);
        assert!(top.y < hub.y && hub.y < bottom.y, "{count}");
        assert!(
            (top.x - hub.x).abs().max((bottom.x - hub.x).abs()) < 1e-5,
            "{count}"
        );
        assert_eq!(crossings(&d), 0, "{count}");
        assert_eq!(d.layout.labels.len(), 2 * count);
        assert!(d.layout.labels.iter().all(|l| !l.callout), "{count}");
    }
}

#[test]
fn wide_neighbors_leave_room_for_a_three_line_spoke_caption() {
    let source = "n4: Support 4 [shape: queue]; n3: Log 3 [shape: circle]\n\
        n0: Guest 0 [shape: queue]; n6: Process 6 [shape: queue]\n\
        n7: Worker 7 [shape: diamond]; n2: Worker 2 [shape: database]\n\
        n1: Guest 1; n5: Support 5\n\
        n7 -> n6: call; n3 -> n0: ok; n5 -> n6: validate access\n\
        n2 -> n3: validate access; n5 -> n4: backup data; n1 -> n2: validate access\n\
        n0 -> n5: call; n0 -> n2: validate organization access; n7 -> n1: ok\n\
        n4 -> n3: backup data; n1 -> n0: new; n6 -> n0: process\n\
        n0 -> n4: backup data; n0 -> n7: process";
    let d = compile(source).unwrap();
    assert_eq!(crossings(&d), 0);
    assert!(straight(&d.layout.routes["n0->n2"].points));
    let label = d
        .layout
        .labels
        .iter()
        .find(|p| p.feature == "n0->n2")
        .unwrap();
    assert_eq!(label.text.lines().count(), 3);
    assert!(label.horizontal && !label.callout);
    let distance = (label.bounds.y - label.anchor.y).abs() - label.bounds.h * 0.5;
    assert!(distance <= LayoutOptions::default().margin);
}

#[test]
fn two_hubs_share_a_column_with_one_elbow_or_a_consistent_direction() {
    use smarter_diagrams::model::Side;
    for count in 3..=12 {
        let mut source = String::from("z: Collector\na: Dispatcher\n");
        for i in 0..count {
            source.push_str(&format!("b{i}: Worker {i}\n"));
        }
        for i in (0..count).rev() {
            source.push_str(&format!("b{i} -> z: reply\na -> b{i}: request\n"));
        }
        let d = compile(&source).unwrap();
        let nodes = &d.layout.nodes;
        assert_eq!(crossings(&d), 0);
        assert_eq!(d.layout.labels.len(), 2 * count);
        assert!(d.layout.labels.iter().all(|l| !l.callout));
        for i in 0..count {
            let b = nodes[&format!("b{i}")];
            assert!(nodes["a"].x < b.x && b.x < nodes["z"].x);
            assert!((b.x - nodes["b0"].x).abs() < 1e-6);
        }
        if count >= 6 {
            for (id, port) in &d.layout.ports {
                assert_eq!(
                    port.side,
                    if id.ends_with(":source") {
                        Side::E
                    } else {
                        Side::W
                    },
                    "{count}: {id}"
                );
            }
            continue;
        }
        for r in d.layout.routes.values() {
            let first = r.points[0];
            let last = *r.points.last().unwrap();
            assert!(
                r.points
                    .iter()
                    .all(|p| (p.x - first.x).abs() < 1e-6 || (p.y - last.y).abs() < 1e-6)
                    || r.points
                        .iter()
                        .all(|p| (p.y - first.y).abs() < 1e-6 || (p.x - last.x).abs() < 1e-6),
                "{count}: {r:?}"
            );
        }
    }
}

#[test]
fn ordered_port_pairs_share_a_column_and_return_on_nested_tracks() {
    for count in [4usize, 5, 8] {
        let steps = (2 * count + 1) as f64;
        let mut source = String::from("log: Event log [shape: queue] {\n");
        for i in (0..count).rev() {
            source.push_str(&format!(
                "port in{i}: input {i} [side: W, ratio: {}]\nport ack{i}: ack {i} [side: E, ratio: {}]\n",
                (i+1) as f64 / steps, (i+1+count) as f64 / steps
            ));
        }
        source.push_str("}\n");
        for i in (0..count).step_by(2).chain((1..count).step_by(2)) {
            let name = if i == 0 {
                "Regional publisher service"
            } else {
                "Client"
            };
            source.push_str(&format!(
                "p{i}: {name} {i}\np{i} -> log#in{i}: publish {i}\nlog#ack{i} -> p{i}: accepted {i}\n"
            ));
        }
        let d = compile(&source).unwrap();
        let l = &d.layout;
        assert_eq!(crossings(&d), 0);
        assert!(!l.labels.iter().any(|p| p.callout));
        assert_eq!(l.labels.len(), 4 * count);
        let log = l.nodes["log"];
        let mut last_bottom = f64::NEG_INFINITY;
        let mut rails = Vec::new();
        for i in 0..count {
            let p = l.nodes[&format!("p{i}")];
            assert!(log.left() - p.right() >= 180.);
            assert!(p.top() > last_bottom);
            last_bottom = p.bottom();
            let route = &l.routes[&format!("log#ack{i}->p{i}")];
            let rail = route
                .points
                .windows(2)
                .find(|w| w[0].x > log.right() && w[1].x < p.left())
                .unwrap();
            assert_eq!(rail[0].y, rail[1].y);
            rails.push(rail[0].y);
            for (slot, rank) in [("in", i + 1), ("ack", i + 1 + count)] {
                let port = &l.ports[&format!("log#{slot}{i}")];
                assert!((port.point.y - log.top() - log.h * rank as f64 / steps).abs() < 1e-6);
            }
        }
        let (upper, lower) = rails.split_at(count.div_ceil(2));
        assert!(upper[0] < log.top().min(l.nodes["p0"].top()));
        assert!(*lower.last().unwrap() > log.bottom().max(last_bottom));
        for group in [upper, lower] {
            assert!(group.windows(2).all(|w| w[0] > w[1]));
        }
    }
}

#[test]
fn alternating_two_by_two_has_four_straight_sides() {
    let d = compile("a: Frontend A\nb: Frontend B\nc: Backend C\nd: Backend D\na -> c: primary\na -> d: fallback\nb -> c: fallback\nb -> d: primary\n").unwrap();
    assert_eq!(crossings(&d), 0);
    assert_eq!(d.layout.labels.len(), 4);
    for route in d.layout.routes.values() {
        assert!(straight(&route.points));
    }
    for label in &d.layout.labels {
        assert_eq!(label.horizontal, label.text == "primary");
    }
    let split = compile("a -> b -> d\na -> c -> d\n").unwrap();
    let n = &split.layout.nodes;
    assert!((n["b"].x - n["c"].x).abs() < 1e-6);
    assert!(n["a"].x < n["b"].x && n["b"].x < n["d"].x);
}

#[test]
fn a_short_connection_keeps_its_label_at_the_same_offset_as_long_ones() {
    let d = compile("api: API\nqueue: Jobs\nworker: Worker\ndb: Database\napi -> queue: enqueue\nqueue -> worker: consume\nworker -> db: persist\nworker -> queue: retry\n").unwrap();
    assert_eq!(d.layout.labels.len(), 4);
    for label in &d.layout.labels {
        assert!(!label.callout && label.horizontal);
        assert!(
            (label.bounds.y - label.anchor.y).abs() <= 18.001,
            "{label:?}"
        );
    }
}

#[test]
fn reciprocal_group_links_leave_the_internal_paths_clear() {
    let d = compile(r#"
client: Client
left: West { api: API; queue: Work queue [shape: queue]; worker: Worker; api -> queue -> worker: jobs }
right: East { api: API; queue: Work queue [shape: queue]; worker: Worker; api -> queue -> worker: jobs }
client -> left.api: validate organization access
client -> right.api: ack
left.worker -> right.queue: read through
right.worker -> left.queue: read through
"#).unwrap();
    assert_eq!(crossings(&d), 0);
    for (id, route) in &d.layout.routes {
        if id.contains(".api->") || id.contains(".queue->") {
            assert!(straight(&route.points), "{id}");
        }
    }
    let returns: Vec<_> = d
        .layout
        .labels
        .iter()
        .filter(|l| l.text == "read through")
        .collect();
    assert_eq!(returns.len(), 2);
    assert!(returns.iter().all(|l| l.horizontal && !l.callout));
    assert!((returns[0].bounds.y - returns[1].bounds.y).abs() > 100.);
}

#[test]
fn nonplanar_mesh_uses_only_one_crossing_and_keeps_it_after_a_drag() {
    let source = mesh_source();
    let mut doc = Document::new(&source).unwrap();
    let before = doc.snapshot();
    assert_eq!(
        crossings(&before),
        1,
        "K3,3 needs one crossing, not a bundle"
    );
    assert_eq!(before.layout.labels.len(), 9);
    assert!(
        before
            .layout
            .nodes
            .values()
            .all(|r| r.w < 200. && r.h < 140.)
    );
    let body = before.layout.nodes["c"];
    let mut drag = doc.begin_drag().unwrap();
    drag.update(&[edit::Drag {
        node: "c".into(),
        position: Point::new(body.x, body.y + 4.),
    }])
    .unwrap();
    doc.commit_drag(&drag).unwrap();
    for d in [
        drag.snapshot(),
        std::sync::Arc::new(compile(doc.source()).unwrap()),
    ] {
        assert_eq!(crossings(&d), 1);
        for (id, old) in &before.layout.nodes {
            let now = d.layout.nodes[id];
            assert!((now.x - old.x).abs() < 0.01);
            assert!((now.y - old.y - if id == "c" { 4. } else { 0. }).abs() < 0.01);
            assert!(
                (now.w - old.w).abs() < 0.01 && (now.h - old.h).abs() < 0.01,
                "{id}: {old:?} -> {now:?}"
            );
        }
        layout::validate(&d.scene, &d.layout, &LayoutOptions::default()).unwrap();
    }
}

#[test]
fn trees_keep_depths_subtrees_and_captions_in_order() {
    let source = "root -> left: choose left\nroot -> right: choose right\nleft -> a: first\nleft -> b: second\nright -> c: third\nright -> d: fourth\na -> e: next\n";
    let d = compile(source).unwrap();
    let nodes = &d.layout.nodes;
    assert!((nodes["left"].y - nodes["right"].y).abs() < 0.01);
    for pair in [
        ["root", "left"],
        ["root", "right"],
        ["left", "a"],
        ["left", "b"],
        ["right", "c"],
        ["right", "d"],
        ["a", "e"],
    ] {
        assert!(nodes[pair[0]].bottom() < nodes[pair[1]].top());
    }
    assert!(
        nodes["a"].x < nodes["b"].x && nodes["b"].x < nodes["c"].x && nodes["c"].x < nodes["d"].x
    );
    assert_eq!(crossings(&d), 0);
    assert!(d.layout.labels.iter().all(|l| !l.callout));
    let explicit = compile(&format!("{source}align row [root,left,right,a,b,c,d,e]\n")).unwrap();
    let y = explicit.layout.nodes["root"].y;
    assert!(
        explicit
            .layout
            .nodes
            .values()
            .all(|r| (r.y - y).abs() < 0.01),
        "explicit layout wins over presentation"
    );
}

#[test]
fn main_chains_with_shortcuts_and_parallel_sends_fit_a_compact_frame() {
    for extra in [
        "s0 -> s6: fast\ns1 -> s7: shortcut\n",
        "s0 -> s7: fast\ns0 -> s7: retry\ns6 -> s7: again\n",
    ] {
        let source = format!("s0 -> s1 -> s2 -> s3 -> s4 -> s5 -> s6 -> s7: data\n{extra}");
        let d = compile(&source).unwrap();
        let bounds = render::bounds(&d.scene, &d.layout);
        assert!(
            bounds.w < 1200. && bounds.h < 850.,
            "compact frame: {bounds:?}"
        );
        assert!(
            d.layout
                .nodes
                .values()
                .any(|r| r.y > d.layout.nodes["s0"].y + 20.)
        );
        assert_eq!(d.to_svg(), compile(&source).unwrap().to_svg());
        layout::validate(&d.scene, &d.layout, &LayoutOptions::default()).unwrap();
    }
}

#[test]
fn redundant_port_caption_is_suppressed_without_removing_port_identity() {
    let source = "producer: Publisher @pin(grid: 0,0)\nbroker: Event log [shape: queue] @pin(grid: 24,0) {\n port input [side: W,ratio: 0.25]\n port ack [side: W,ratio: 0.75]\n}\nproducer.E -> broker#input: publish\nbroker#ack -> producer.E: ack\n";
    let d = compile(source).unwrap();
    assert!(!d.layout.labels.iter().any(|l| l.feature == "broker#ack"));
    assert!(d.layout.labels.iter().any(|l| l.feature == "broker#input"));
    assert!(d.layout.ports.contains_key("broker#ack"));
    assert_eq!(d.layout.nodes["producer"].h, 56.);
    for route in d.layout.routes.values() {
        let y = route.points[0].y;
        assert!(route.points.iter().all(|p| (p.y - y).abs() < 1e-6));
    }
    for (name, side) in [("publish", -1.), ("ack", 1.)] {
        let caption = d.layout.labels.iter().find(|l| l.text == name).unwrap();
        assert!((caption.bounds.y - caption.anchor.y) * side > 0.);
    }
    let locked = compile(&source.replacen("grid: 0,0", "grid: 0,0, lock: [h: 3g]", 1)).unwrap();
    assert_eq!(locked.layout.nodes["producer"].h, 48.);
    for port in ["broker#input", "broker#ack"] {
        assert_eq!(d.layout.ports[port].point, locked.layout.ports[port].point);
    }
    assert!(d.to_svg().contains("data-port=\"broker#ack\""));
    assert!(render::description(&d.scene).contains("ack"));
    let distinct = compile(&source.replace("producer.E: ack", "producer.E: receipt")).unwrap();
    assert!(
        distinct
            .layout
            .labels
            .iter()
            .any(|l| l.feature == "broker#ack")
    );
}

#[test]
fn scope_crossing_text_fits_the_window_between_the_outlines() {
    for edge in ["client -> prod.api", "prod.api -> client"] {
        let d = compile(&format!(
            "client: Browser\nprod: Production {{ api: API; db: Database; api -> db: query }}\n{edge}: HTTPS\n"
        )).unwrap();
        let label = d.layout.labels.iter().find(|l| l.text == "HTTPS").unwrap();
        assert!((label.anchor.y - label.bounds.y).abs() < 19., "{label:?}");
        for id in ["client", "prod"] {
            assert!(!d.layout.nodes[id].intersects(label.bounds), "{label:?}");
        }
    }
}

#[test]
fn compound_presentations_keep_body_sizes_and_other_nodes_fixed_after_reopening() {
    for source in [
        "root -> a: first\nroot -> b: second\nroot -> c: third\na -> d: next\n",
        "s0 -> s1 -> s2 -> s3 -> s4 -> s5 -> s6 -> s7: data\ns0 -> s7: shortcut\ns0 -> s6: skip\ns0 -> s5: jump\n",
    ] {
        let mut doc = Document::new(source).unwrap();
        let before = doc.snapshot();
        let node = &before.scene.nodes[0].id;
        let body = before.layout.nodes[node];
        let mut drag = doc.begin_drag().unwrap();
        drag.update(&[edit::Drag {
            node: node.clone(),
            position: Point::new(body.x, body.y + 4.),
        }])
        .unwrap();
        doc.commit_drag(&drag).unwrap();
        for d in [
            drag.snapshot(),
            std::sync::Arc::new(compile(doc.source()).unwrap()),
        ] {
            for (id, old) in &before.layout.nodes {
                let now = d.layout.nodes[id];
                assert!(
                    (now.x - old.x).abs() < 0.01
                        && (now.y - old.y - if id == node { 4. } else { 0. }).abs() < 0.01
                );
                assert!(
                    (now.w - old.w).abs() < 0.01 && (now.h - old.h).abs() < 0.01,
                    "{id}: {old:?} -> {now:?}"
                );
            }
            layout::validate(&d.scene, &d.layout, &LayoutOptions::default()).unwrap();
        }
    }
}

#[test]
fn trust_title_stays_at_its_boundary_instead_of_above_an_unrelated_client() {
    let d=compile("client: Browser\napi: API\ndb: Ledger\nkms: Key service\nclient -> api: HTTPS\napi -> db: SQL\napi -> kms: key\nzone secure \"Trusted boundary\" around [api,db,kms] { padding: 1.5g }\n").unwrap();
    let top = render::zone_contours(&d.scene, &d.layout, &d.scene.zones[0])
        .into_iter()
        .flatten()
        .map(|p| p.y)
        .fold(f64::INFINITY, f64::min);
    let svg = d.to_svg();
    let surface = svg.split("data-zone-title-surface=").nth(1).unwrap();
    let y: f64 = surface
        .split(" y=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(top - y < 64., "title must remain beside its own boundary");
}

#[test]
fn replacing_all_nodes_in_an_editor_uses_the_same_fresh_presentation() {
    let mut doc = Document::new("old_client -> old_server\n").unwrap();
    let source = mesh_source();
    doc.patch(
        doc.revision(),
        &[edit::TextPatch::replace(
            doc.source(),
            smarter_diagrams::syntax::Span::new(0, doc.source().len()),
            &source,
        )],
    )
    .unwrap();
    assert_eq!(crossings(&doc.snapshot()), 1);
    assert_eq!(doc.snapshot().to_svg(), compile(&source).unwrap().to_svg());
}

#[test]
fn shortcut_backbones_are_recognized_independently_of_node_declaration_order() {
    let d=compile("s7\ns2\ns5\ns0\ns3\ns1\ns6\ns4\ns0 -> s1 -> s2 -> s3 -> s4 -> s5 -> s6 -> s7: data\ns0 -> s6: skip\ns1 -> s7: cache\n").unwrap();
    let b = render::bounds(&d.scene, &d.layout);
    assert!(b.w < 1200. && b.h < 850.);
    assert!(
        d.layout
            .nodes
            .values()
            .any(|r| r.y > d.layout.nodes["s0"].y + 20.)
    );
    layout::validate(&d.scene, &d.layout, &LayoutOptions::default()).unwrap();
}

#[test]
fn folded_shortcuts_use_outside_channels_without_crossing_the_main_sequence() {
    let source = "read -> validate -> normalize -> enrich -> filter -> aggregate -> encode -> store: data\nread -> filter: skip optional work\nnormalize -> store: cached result\n";
    let mut doc = Document::new(source).unwrap();
    let before = doc.snapshot();
    assert_eq!(crossings(&before), 0);
    let body = before.layout.nodes["read"];
    let mut drag = doc.begin_drag().unwrap();
    for dx in [0.1, -0.1, 1., -1., 4.] {
        drag.update(&[edit::Drag {
            node: "read".into(),
            position: Point::new(body.x + dx, body.y + 4.),
        }])
        .unwrap();
        assert_eq!(crossings(&drag.snapshot()), 0);
    }
    doc.commit_drag(&drag).unwrap();
    let reopened = compile(doc.source()).unwrap();
    assert_eq!(crossings(&reopened), 0);
    assert!((reopened.layout.nodes["read"].x - body.x - 4.).abs() < 0.01);
}
