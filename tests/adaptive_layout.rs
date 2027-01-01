//! Verify visible improvements independently from the score that selected them.
mod common;
use smarter_diagrams::{
    Diagram, Document, Layout, LayoutOptions, compile, compile_with,
    edit::{Drag, TextPatch},
    layout::{self, CaptionWrap, Typography},
    model::Side,
    render,
};

const TRANSFER: &str = "\
Browser -> Ledger
Gateway -> Ledger: update metadata
Auth -> Ledger: input
Checkout -> Ledger
Ledger -> API: parse
API -> Worker: index
Worker -> Cache: read
Worker -> Events: apply
Worker -> Billing: input
Worker -> Search: notify
";

fn is_straight(d: &Diagram, edge: &str) -> bool {
    let pts = &d.layout.routes[edge].points;
    pts.iter().all(|p| (p.y - pts[0].y).abs() < 1e-6)
}

#[test]
fn middle_lanes_align_without_growing_the_hub_to_the_size_of_its_column() {
    let d = compile(TRANSFER).unwrap();
    let o = LayoutOptions::default();
    for edge in [
        "Gateway->Ledger",
        "Auth->Ledger",
        "Ledger->API",
        "API->Worker",
        "Worker->Events",
        "Worker->Billing",
    ] {
        assert!(is_straight(&d, edge), "{edge}");
    }
    for (hub, col, side) in [
        (
            "Ledger",
            ["Browser", "Gateway", "Auth", "Checkout"],
            Side::W,
        ),
        ("Worker", ["Cache", "Events", "Billing", "Search"], Side::E),
    ] {
        let r = d.layout.nodes[hub];
        assert!(r.h < d.layout.nodes[col[3]].y - d.layout.nodes[col[0]].y);
        let mut heights = Vec::new();
        for leaf in col {
            let key = if side == Side::W {
                format!("{leaf}->{hub}:target")
            } else {
                format!("{hub}->{leaf}:source")
            };
            let p = &d.layout.ports[&key];
            assert_eq!(p.side, side);
            assert!((r.top() + o.corner - 1e-6..=r.bottom() - o.corner + 1e-6).contains(&p.stub.y));
            heights.push(p.stub.y);
        }
        assert!(
            heights
                .windows(2)
                .all(|p| p[1] - p[0] >= o.port_spacing - 1e-6)
        );
    }
    assert_eq!(common::crossings(&d), 0);
    assert_eq!(d.energy(&o).unwrap().direction, 0.);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn a_fold_can_drop_the_middle_step_between_the_two_banks() {
    let o = LayoutOptions {
        target_aspect_ratio: 360. / 640.,
        ..Default::default()
    };
    let d = compile_with(TRANSFER, &o, None).unwrap();
    let l = &d.layout;
    let column = l.nodes["API"].x;
    assert!(l.nodes["Ledger"].bottom() < l.nodes["API"].top());
    assert!(l.nodes["API"].bottom() < l.nodes["Worker"].top());
    let mut sides = Vec::new();
    for id in ["Ledger->API", "API->Worker"] {
        let points = &l.routes[id].points;
        assert!(points.iter().all(|p| (p.x - column).abs() < 1e-6));
        let label = l.labels.iter().find(|p| p.feature == id).unwrap();
        assert!(!label.horizontal && !label.knockout && !label.callout);
        assert!((label.slide - 0.5).abs() < 1e-6);
        assert!((label.bounds.y - label.anchor.y).abs() < 1e-6);
        sides.push((label.bounds.x - column).signum());
    }
    assert_eq!(sides[0], sides[1]);
    let frame = render::bounds(&d.scene, l);
    let fit = (360. / frame.w).min(640. / frame.h);
    assert!(fit * l.typography.caption_size() > 11.);
    assert!(l.shape_search_states <= o.shape_budget);
    assert_eq!(common::crossings(&d), 0);
    let warm = compile_with(TRANSFER, &o, Some(l)).unwrap();
    assert_eq!(warm.layout.solved_nodes, 0);
    assert_eq!(d.to_svg(), warm.to_svg());
}

#[test]
fn a_small_width_change_lets_both_middle_inputs_land_vertically() {
    let source = "p0: Портал
p1: Запись
p2: Заявка 1
p3: Заявка 2 [shape: database]
p4: Заявка 3 [shape: database]
p5: Заявка 4 [shape: diamond]
p0 -> p1: ответ
p2 -> p0: да
p3 -> p0: да
p4 -> p0: уточнить адрес
p5 -> p0: одобрить счёт
";
    let d = compile(source).unwrap();
    let o = LayoutOptions::default();
    let hub = d.layout.nodes["p0"];
    // Neither port may move into a round corner to get a straight run.
    for src in ["p3", "p4"] {
        let route = &d.layout.routes[&format!("{src}->p0")];
        let x = route.points[0].x;
        assert!(route.points.iter().all(|p| (p.x - x).abs() < 1e-6));
        for r in [d.layout.nodes[src], hub] {
            assert!((r.left() + o.corner - 1e-6..=r.right() - o.corner + 1e-6).contains(&x));
        }
    }
    let label = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "p4->p0")
        .unwrap();
    assert_eq!(label.text, "уточнить адрес");
    assert!(!label.callout && !label.knockout);
    assert_eq!(common::crossings(&d), 0);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn a_short_vertical_arrow_can_keep_its_caption_beside_the_shaft() {
    let source = "p2: Файл 1
p7: Архив 3 [shape: database]
p4: Файл 2
p6: Файл 3
p0: Бюро
p5: Архив 2
p3: Архив 1 [shape: queue]
p1: Сервер [shape: cache]
p0 -> p2: создать запрос
p2 -> p3: обновить данные
p3 -> p1: получить документ
p0 -> p4: подтвердить заказ
p4 -> p5: ошибка
p5 -> p1: получить документ
p0 -> p6: да
p6 -> p7: отчёт
p7 -> p1: создать запрос
";
    let d = compile(source).unwrap();
    let caption = |key: &str| d.layout.labels.iter().find(|l| l.feature == key).unwrap();
    let short = caption("p2->p3");
    assert!(!short.horizontal && !short.knockout && !short.callout);
    assert_eq!(short.text, "обновить\nданные");
    assert_eq!(d.scene.edge("p2->p3").unwrap().label, "обновить данные");
    // Phrases that already fit on their arrows should stay on one line.
    for key in ["p0->p2", "p7->p1"] {
        assert_eq!(caption(key).text, "создать запрос");
    }
    let warm = compile_with(source, &LayoutOptions::default(), Some(&d.layout)).unwrap();
    assert_eq!(warm.to_svg(), d.to_svg());
}

#[test]
fn short_arrows_in_a_single_column_can_share_the_margin() {
    let d =
        compile("Client <-> Gateway: status / details\nGateway -> API: publish / ack\n").unwrap();
    assert_eq!(d.layout.labels.len(), 2);
    for p in &d.layout.labels {
        assert_eq!(p.text, d.scene.edge(&p.feature).unwrap().label);
        assert!(!p.horizontal && !p.knockout && !p.callout);
        assert!(p.bounds.right() < p.anchor.x);
    }
    assert_eq!(d.layout.typography, Typography::default());
}

#[test]
fn a_rejoined_caption_still_obeys_the_box_clearance_during_a_drag() {
    let source = "p0: Бюро
p1: Бюро 1
p2: Архив 2
p3: Сервер 3
p4: Клиент 4 [shape: cache]
p5: Файл 5
p6: Бюро 6
p7: Архив 7 [shape: cache]
p0 -> p1: отправить
p1 -> p2: получить данные
p2 -> p5: Заказ принят
p2 -> p7: Заказ принят
p0 -> p3: получить данные
p1 -> p6: получить данные
p2 -> p4: получить данные
";
    let mut doc = Document::new(source).unwrap();
    let start = doc.snapshot();
    let caption = |d: &Diagram| {
        d.layout
            .labels
            .iter()
            .find(|p| p.feature == "p0->p3")
            .unwrap()
            .clone()
    };
    let p = caption(&start);
    assert!(p.knockout && !p.horizontal);
    assert_eq!(p.text, "получить данные");
    let min_y = start.layout.nodes["p0"].bottom() + 8. + p.bounds.h * 0.5;
    let mut drag = doc.begin_drag().unwrap();
    let mut target = p.bounds.center();
    target.y = min_y - 0.25;
    assert!(drag.update_label(&p.feature, target).is_err());
    target.y = min_y + 0.25;
    drag.update_label(&p.feature, target).unwrap();
    drag.settle().unwrap();
    doc.commit_drag(&drag).unwrap();
    let reopened = compile(doc.source()).unwrap();
    assert!(caption(&reopened).bounds.center().distance(target) < 1e-6);
    assert_eq!(caption(&reopened).text, p.text);
}

#[test]
fn a_terminal_fan_can_use_two_columns_or_one_depending_on_page_shape() {
    for incoming in [false, true] {
        let s = ('a'..='g')
            .map(|leaf| {
                if incoming {
                    format!("{leaf} -> Hub: read\n")
                } else {
                    format!("Hub -> {leaf}: read\n")
                }
            })
            .collect::<String>();
        let draw = |aspect| {
            let o = LayoutOptions {
                target_aspect_ratio: aspect,
                ..Default::default()
            };
            let d = compile_with(&s, &o, None).unwrap();
            assert_eq!(d.energy(&o).unwrap().direction, 0.);
            assert_eq!(common::crossings(&d), 0);
            let cx = d.layout.nodes["Hub"].x;
            d.layout.nodes.values().filter(|p| p.x < cx).count()
        };
        assert!(matches!(draw(1.6), 3 | 4));
        assert_eq!(draw(0.6), if incoming { 7 } else { 0 });
    }
}

#[test]
fn group_departures_when_the_hub_has_an_incoming_path() {
    let mut s = "Queue -> Manager: remove\nManager -> Hub: apply\n".to_string();
    for leaf in 'a'..='f' {
        s.push_str(&format!("Hub -> {leaf}: read\n"));
    }
    let o = LayoutOptions::default();
    let d = compile(&s).unwrap();
    let e = d.energy(&o).unwrap();
    let limited = LayoutOptions {
        shape_budget: 1,
        ..o.clone()
    };
    let a = compile_with(&s, &limited, None).unwrap();
    assert!(a.energy(&o).unwrap().direction > e.direction);
    assert_eq!(e.direction, 0.);
    assert!(d.energy(&o).unwrap().total() < a.energy(&o).unwrap().total());
    assert_eq!(d.layout.ports["Manager->Hub:target"].side, Side::W);
    for leaf in 'a'..='f' {
        assert_eq!(d.layout.ports[&format!("Hub->{leaf}:source")].side, Side::E);
    }
    assert_eq!(common::crossings(&d), 0);
}

#[test]
fn a_wide_transfer_turns_at_the_boxes_and_keeps_both_banks_in_order() {
    let mut s = String::new();
    for i in 0..7 {
        s.push_str(&format!("Input{i} -> Source: verify account\n"));
    }
    s.push_str(
        "Source -> stage0: check inputs\nstage0 -> stage1: check inputs\nstage1 -> Sink: approve\n",
    );
    for i in 0..7 {
        s.push_str(&format!("Sink -> Dest{i}: assign worker\n"));
    }
    let d = compile(&s).unwrap();
    let n = &d.layout.nodes;
    assert!((n["stage0"].x - n["stage1"].x).abs() < 1e-6);
    assert!(n["stage0"].bottom() < n["stage1"].top());
    assert!(n["Source"].x < n["stage0"].x && n["stage1"].x < n["Sink"].x);
    assert!(is_straight(&d, "Source->stage0") && is_straight(&d, "stage1->Sink"));
    for i in 2..=4 {
        assert!(is_straight(&d, &format!("Input{i}->Source")));
        assert!(is_straight(&d, &format!("Sink->Dest{i}")));
    }
    for i in 1..7 {
        for bank in ["Input", "Dest"] {
            let a = n[&format!("{bank}{}", i - 1)];
            let b = n[&format!("{bank}{i}")];
            assert!(a.bottom() < b.top() && (a.x - b.x).abs() < 1e-6);
        }
    }
    let wide = LayoutOptions {
        target_aspect_ratio: 4.,
        ..Default::default()
    };
    let flat = compile_with(&s, &wide, None).unwrap();
    assert!(is_straight(&flat, "stage0->stage1"));
    assert_eq!(common::crossings(&d), 0);
    assert!(render::bounds(&d.scene, &d.layout).w < render::bounds(&flat.scene, &flat.layout).w);
}

#[test]
fn a_return_can_use_the_space_above_a_shorter_intermediate_step() {
    let d = compile(include_str!("fixtures/inside-return.diagram")).unwrap();
    let l = &d.layout;
    for edge in ["src->stage0", "stage0->hub", "hub->src"] {
        assert!(is_straight(&d, edge), "{edge}");
    }
    let back = &l.routes["hub->src"].points;
    assert!(back[0].y + LayoutOptions::default().margin <= l.nodes["stage0"].top());
    assert_eq!(l.ports["hub->src:source"].side, Side::W);
    assert_eq!(l.ports["hub->src:target"].side, Side::E);
    for i in 0..7 {
        assert_eq!(l.ports[&format!("in{i}->src:target")].side, Side::W);
    }
    for i in 0..8 {
        assert_eq!(l.ports[&format!("hub->dest{i}:source")].side, Side::E);
    }
    assert!(l.labels.iter().all(|p| !p.callout));
    assert_eq!(common::crossings(&d), 0);
    layout::validate(&d.scene, l, &LayoutOptions::default()).unwrap();
}

#[test]
fn reflow_can_clear_short_arrows_across_a_whole_workflow() {
    let d = compile(include_str!("fixtures/reflow-feedback.diagram")).unwrap();
    let l = &d.layout;
    // The scattered layout interrupted seven short runs. An ordered
    // layout has space for a continuous line beside every caption.
    assert_eq!(l.labels.len(), d.scene.edges.len());
    assert!(l.labels.iter().all(|p| !p.knockout && !p.callout));
    for p in &l.labels {
        let text = &d.scene.edge(&p.feature).unwrap().label;
        if text == "move to queue" {
            assert!(p.text.contains('\n'));
        }
        if text == "pay deposit" {
            assert_eq!(&p.text, text);
        }
    }
    assert!(is_straight(&d, "hub->src"));
    for i in 0..7 {
        assert!(l.nodes[&format!("in{i}")].right() < l.nodes["src"].left());
    }
    for i in 0..6 {
        assert!(l.nodes[&format!("dest{i}")].left() > l.nodes["hub"].right());
    }
    assert_eq!(common::crossings(&d), 0);
}

#[test]
fn the_return_lane_leaves_each_destination_caption_on_its_own_row() {
    let d = compile(include_str!("fixtures/dispatch-feedback.diagram")).unwrap();
    let l = &d.layout;
    assert_eq!(l.ports["hub->src:source"].side, Side::N);
    assert_eq!(l.ports["hub->src:target"].side, Side::N);
    for i in 0..10 {
        let to = format!("dest{i}");
        let edge = format!("hub->{to}");
        let p = l.labels.iter().find(|p| p.feature == edge).unwrap();
        assert_eq!(l.ports[&format!("{edge}:source")].side, Side::E);
        assert!(p.horizontal && !p.callout);
        assert!((p.anchor.y - l.ports[&format!("{edge}:target")].stub.y).abs() < 1e-6);
        assert!(p.anchor.x < l.nodes[&to].left());
    }
    assert_eq!(common::crossings(&d), 0);
    layout::validate(&d.scene, l, &LayoutOptions::default()).unwrap();
}

#[test]
fn a_single_pinned_hub_translates_the_whole_fan() {
    let source = "hub\nleaf1: Exchange [shape: queue]\nleaf2: Store [shape: decision]\n"
        .to_string()
        + &(0..8)
            .map(|i| format!("hub -> leaf{i}: verify account\n"))
            .collect::<String>();
    let a = compile(&source).unwrap();
    let pinned = source.replacen("hub\n", "hub @pin(grid: 28, 25)\n", 1);
    let d = compile(&pinned).unwrap();
    let center = d.layout.nodes["hub"].center();
    assert_eq!((center.x, center.y), (448., 400.));
    let old = a.layout.nodes["hub"];
    for (id, node) in &a.layout.nodes {
        let target = node.center().offset(center.x - old.x, center.y - old.y);
        assert!(d.layout.nodes[id].center().distance(target) < 1e-6);
    }
    let o = LayoutOptions::default();
    let warm = compile_with(&pinned, &o, Some(&d.layout)).unwrap();
    assert_eq!(warm.layout.solved_nodes, 0);
    assert_eq!(warm.to_svg(), d.to_svg());
    let delta = a.energy(&o).unwrap().total() - d.energy(&o).unwrap().total();
    assert!(delta.abs() < 1e-6);
    assert_eq!(common::crossings(&d), 0);
}

#[test]
fn explicit_endpoints_and_parallel_sends_are_not_direction_outliers() {
    for s in [
        "a.E -> b\na.S -> c\na.W -> d\na.N -> e\n",
        "a -> b.W\na -> c.S\na -> d.N\na -> e.E\n",
        "a -> b: action\na -> b: retry\na -> c: wait\na -> d: notify\n",
        "a -> b\na -> c\na -> d\nb -> a\nc -> a\nd -> a\n",
        "a { port one [side: E, pos: 2] }\na#one -> b: verify\na#one -> c: pass\na#one -> d: stop\n",
    ] {
        let d = compile(s).unwrap();
        assert_eq!(d.energy(&Default::default()).unwrap().direction, 0., "{s}");
    }
}

#[test]
fn wrapping_is_a_geometry_choice_and_keeps_the_source_caption() {
    let normal = LayoutOptions::default();
    let d = compile(TRANSFER).unwrap();
    let label = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "Gateway->Ledger")
        .unwrap();
    assert_eq!(label.text, "update\nmetadata");
    assert_eq!(
        d.scene.edge("Gateway->Ledger").unwrap().label,
        "update metadata"
    );
    assert!(d.layout.typography.enlarged);
    assert!(d.to_svg().contains("update metadata"));
    assert!(d.to_svg().contains("font-size:17px"));
    let wide = LayoutOptions {
        target_aspect_ratio: 3.8,
        ..Default::default()
    };
    let natural = compile_with(TRANSFER, &wide, None).unwrap();
    assert_eq!(natural.layout.typography, Typography::default());
    assert!(
        render::bounds(&d.scene, &d.layout).w < render::bounds(&natural.scene, &natural.layout).w
    );
    assert!(d.energy(&normal).unwrap().frame < natural.energy(&normal).unwrap().frame);
    let encoded = serde_json::to_string(&d.layout).unwrap();
    let mut decoded: Layout = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.typography, d.layout.typography);
    layout::validate(&d.scene, &decoded, &normal).unwrap();
    decoded.typography.wrap = CaptionWrap::Natural;
    assert!(layout::validate(&d.scene, &decoded, &normal).is_err());
    assert!(
        serde_json::to_value(&natural.layout)
            .unwrap()
            .get("typography")
            .is_none()
    );
}

#[test]
fn a_branch_that_ends_early_stays_in_the_dispatch_column() {
    let d = compile(include_str!("fixtures/early-exit.diagram")).unwrap();
    let l = &d.layout;
    let exit = l.nodes["p14"];
    assert!(l.nodes["p2"].right() < exit.left());
    assert!(exit.right() < l.nodes["p1"].left());
    for peer in ["p9", "p10", "p11", "p12", "p13"] {
        assert!((l.nodes[peer].x - exit.x).abs() < 1e-6);
        assert!(l.nodes[peer].bottom() < exit.top());
    }
    for i in 9..=14 {
        assert_eq!(l.ports[&format!("p2->p{i}:source")].side, Side::E);
    }
    assert_eq!(common::crossings(&d), 0);
}

#[test]
fn a_late_input_reaches_the_split_without_breaking_the_two_banks() {
    let d = compile(include_str!("fixtures/late-input.diagram")).unwrap();
    let l = &d.layout;
    assert!(is_straight(&d, "p4->p0") && is_straight(&d, "p5->p0"));
    assert!(is_straight(&d, "p2->p1"));
    assert_eq!(l.ports["p12->p1:target"].side, Side::N);
    assert!(l.nodes["p12"].bottom() < l.nodes["p1"].top());
    assert!(l.labels.iter().all(|p| !p.callout));
    let caption = l.labels.iter().find(|p| p.feature == "p4->p0").unwrap();
    assert_eq!(caption.text, "prepare index");
    assert!(caption.bounds.left() > l.nodes["p4"].right());
    assert!(caption.bounds.right() < l.nodes["p0"].left());
    assert_eq!(common::crossings(&d), 0);
    let e = d.energy(&Default::default()).unwrap();
    assert_eq!((e.direction, e.detours), (0., 0.));
}

#[test]
fn a_nested_return_can_name_its_vertical_run() {
    let d = compile(include_str!("fixtures/nested-returns.diagram")).unwrap();
    let l = &d.layout;
    let label = l.labels.iter().find(|p| p.feature == "n9->n11").unwrap();
    assert!(label.knockout && !label.horizontal && !label.callout);
    assert_eq!(label.bounds.center(), label.anchor);
    assert!(label.bounds.top() > l.nodes["n9"].bottom());
    assert!(label.bounds.bottom() < l.nodes["n11"].top());
    let outer = &l.routes["n0->n11"].points;
    assert!(outer.windows(2).any(|s| {
        s[0].x < label.bounds.left()
            && s[1].x < label.bounds.left()
            && s[0].y < label.bounds.top()
            && s[1].y > label.bounds.bottom()
    }));
    assert_eq!(common::crossings(&d), 0);
}

#[test]
fn fixed_sides_still_allow_straight_landings_but_a_shared_port_stays_put() {
    let leaves = include_str!("fixtures/mixed-height-fan.diagram")
        .split_once('\n')
        .unwrap()
        .1;
    let sided = compile(&leaves.replace("hub -> dest", "hub.E -> dest")).unwrap();
    for e in &sided.scene.edges {
        assert_eq!(sided.layout.ports[&layout::port_key(e, true)].side, Side::E);
        assert_eq!(
            sided.layout.ports[&layout::port_key(e, false)].side,
            Side::W
        );
    }
    for middle in ["hub->dest2", "hub->dest3"] {
        assert!(is_straight(&sided, middle));
    }
    let named = compile(&format!(
        "hub {{ port send [side: E, pos: 2] }}\n{}",
        leaves.replace("hub ->", "hub#send ->")
    ))
    .unwrap();
    let l = &named.layout;
    let p = &l.ports["hub#send"];
    assert_eq!(p.side, Side::E);
    assert_eq!(
        p.point.y,
        l.nodes["hub"].top() + 2. * LayoutOptions::default().grid
    );
    assert!(l.routes.values().all(|r| r.points[0] == p.point));
    let gap = l.nodes["dest1"].y - l.nodes["dest0"].y;
    assert!(gap < l.nodes["dest2"].h + 3. * LayoutOptions::default().margin);
    layout::validate(&named.scene, l, &LayoutOptions::default()).unwrap();
}

#[test]
fn isolated_tall_shapes_do_not_set_the_pitch_for_every_row() {
    let d = compile(include_str!("fixtures/mixed-height-fan.diagram")).unwrap();
    let n = &d.layout.nodes;
    let pitch = n["dest1"].y - n["dest0"].y;
    let margin = LayoutOptions::default().margin;
    assert!(pitch < n["dest2"].h + 3. * margin);
    for i in 1..6 {
        let a = n[&format!("dest{}", i - 1)];
        let b = n[&format!("dest{i}")];
        assert!(a.bottom() + 3. * margin <= b.top() + 1e-6);
        assert!((b.y - a.y - pitch).abs() < 1e-6);
    }
    assert!(is_straight(&d, "hub->dest2") && is_straight(&d, "hub->dest3"));
}

#[test]
fn opposite_arrows_have_captions_outside_the_pair() {
    let d = compile(include_str!("fixtures/opposing-captions.diagram")).unwrap();
    let l = &d.layout;
    let label = |edge| l.labels.iter().find(|p| p.feature == edge).unwrap();
    let send = label("p12->p13");
    let confirm = label("p13->p12");
    for p in [send, confirm] {
        assert!(!p.callout && !p.horizontal);
        assert!(p.anchor.y > l.nodes["p12"].bottom());
        assert!(p.anchor.y < l.nodes["p13"].top());
    }
    assert!(send.bounds.right() < send.anchor.x);
    assert!(send.anchor.x < confirm.anchor.x);
    assert!(confirm.anchor.x < confirm.bounds.left());
    // A third line formerly entered at the bottom and crossed the mark
    // connecting "send notification" to the downward arrow.
    assert_eq!(l.ports["p1->p12:target"].side, Side::W);
    assert_eq!(common::crossings(&d), 0);
}

#[test]
fn a_long_reply_fits_between_the_two_boxes_without_a_crossing_leader() {
    let source = include_str!("fixtures/opposed-return.diagram");
    let d = compile(source).unwrap();
    let label = |id| d.layout.labels.iter().find(|p| p.feature == id).unwrap();
    let reply = label("n2->n1");
    let forward = label("n1->n2");
    assert_eq!(reply.text, "update\nmetadata");
    assert_eq!(forward.text, "audit");
    assert!(reply.bounds.right() < reply.anchor.x);
    assert!(reply.anchor.x < forward.anchor.x);
    assert!(forward.anchor.x < forward.bounds.left());
    assert!(d.layout.labels.iter().all(|p| !p.callout));
    assert_eq!(common::crossings(&d), 0);
    let warm = compile_with(source, &Default::default(), Some(&d.layout)).unwrap();
    assert_eq!(warm.to_svg(), d.to_svg());
}

#[test]
fn repeated_messages_use_the_outer_bands_of_two_intact_arrows() {
    let source = include_str!("fixtures/parallel-captions.diagram");
    let d = compile(source).unwrap();
    let o = LayoutOptions::default();
    let labels = &d.layout.labels;
    assert!(labels.iter().all(|p| !p.callout));
    let label = |edge| labels.iter().find(|p| p.feature == edge).unwrap();
    assert_eq!(label("hub->dest1").text, "move to queue");
    assert_eq!(label("hub->dest1~1").text, "move to queue");
    assert_eq!(label("hub->dest4").text, "synchronize\ndetails");
    for (top, bottom) in [
        ("hub->dest1", "hub->dest1~1"),
        ("hub->dest4", "hub->dest4~1"),
    ] {
        let (a, b) = (label(top), label(bottom));
        assert!(is_straight(&d, top) && is_straight(&d, bottom));
        assert!(!a.knockout && !b.knockout);
        assert!(a.bounds.bottom() + 6. <= a.anchor.y + 1e-6);
        assert!(b.anchor.y + 6. <= b.bounds.top() + 1e-6);
        assert!(a.anchor.y + o.port_spacing <= b.anchor.y + 1e-6);
        assert!((a.anchor.x - b.anchor.x).abs() < 1e-6);
        assert!((a.slide - 0.5).abs() < 1e-6 && (b.slide - 0.5).abs() < 1e-6);
    }
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.shape_search_states <= o.shape_budget);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
    assert_eq!(
        d.to_svg(),
        compile_with(source, &o, Some(&d.layout)).unwrap().to_svg()
    );
}

#[test]
fn two_captions_slide_together_to_clear_a_neighboring_translation() {
    let source = include_str!("fixtures/multilingual-pairs.diagram");
    let d = compile(source).unwrap();
    let o = LayoutOptions::default();
    let label = |id| d.layout.labels.iter().find(|p| p.feature == id).unwrap();
    let (a, b) = (label("hub->dest8"), label("hub->dest8~1"));
    let next = label("hub->dest9");

    // Centering on these shafts would run the lower caption into
    // the Arabic caption. The two attachment points should move as one.
    assert!(is_straight(&d, &a.feature) && is_straight(&d, &b.feature));
    assert!(a.slide < 0.5 && (a.anchor.x - b.anchor.x).abs() < 1e-6);
    assert!(a.bounds.bottom() < a.anchor.y && b.bounds.top() > b.anchor.y);
    assert!(b.bounds.right() + 6. <= next.bounds.left() + 1e-6);
    assert!(d.layout.labels.iter().all(|p| !p.knockout && !p.callout));
    let frame = render::bounds(&d.scene, &d.layout);
    assert!(d.layout.typography.caption_size() * (720. / frame.w).min(450. / frame.h) >= 8.6);
    assert_eq!(common::crossings(&d), 0);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn two_pairs_can_clear_their_labels_with_the_last_few_search_states() {
    let d = compile(include_str!("fixtures/two-parallel-pairs.diagram")).unwrap();
    let o = LayoutOptions::default();
    for edge in ["hub->dest1", "hub->dest1~1", "hub->dest7", "hub->dest7~1"] {
        let p = d.layout.labels.iter().find(|p| p.feature == edge).unwrap();
        assert!(is_straight(&d, edge));
        assert!(!p.knockout && !p.callout, "{edge}");
    }
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.shape_search_states <= o.shape_budget);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn a_final_reflow_leaves_time_to_separate_an_opposing_pair() {
    let source = include_str!("fixtures/last-reply.diagram");
    let o = LayoutOptions::default();
    let d = compile_with(source, &o, None).unwrap();
    let label = |id| d.layout.labels.iter().find(|p| p.feature == id).unwrap();
    let (reply, send) = (label("dest7->hub"), label("hub->dest7"));
    for p in [reply, send] {
        assert!(!p.knockout && !p.callout && p.horizontal);
        assert!(is_straight(&d, &p.feature));
    }
    assert!(reply.bounds.bottom() < reply.anchor.y);
    assert!(reply.anchor.y < send.anchor.y);
    assert!(send.anchor.y < send.bounds.top());
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.shape_search_states <= o.shape_budget);
    assert_eq!(
        d.to_svg(),
        compile_with(source, &o, Some(&d.layout)).unwrap().to_svg()
    );
}

#[test]
fn repeated_arrivals_can_use_both_sides_of_the_page() {
    // The first order for this fan is free of crossings but needs
    // 27 turns and makes the fitted captions smaller than 5 px.
    let source = include_str!("fixtures/parallel-arrivals.diagram");
    let o = LayoutOptions::default();
    let d = compile(source).unwrap();
    let frame = render::bounds(&d.scene, &d.layout);
    let fit = (720. / frame.w).min(450. / frame.h);
    assert!(fit * d.layout.typography.caption_size() > 11.);
    assert!(d.energy(&o).unwrap().bends <= 14. * o.weights.bend);
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.labels.iter().all(|p| !p.callout));
    for feature in ["dest1->hub", "dest1->hub~1", "dest7->hub", "dest7->hub~1"] {
        let label = d
            .layout
            .labels
            .iter()
            .find(|p| p.feature == feature)
            .unwrap();
        assert!(is_straight(&d, feature) && !label.knockout, "{feature}");
    }
    assert!(d.layout.shape_search_states <= o.shape_budget);
    assert_eq!(
        d.to_svg(),
        compile_with(source, &o, Some(&d.layout)).unwrap().to_svg()
    );
}

#[test]
fn four_repeated_arrivals_leave_room_beside_the_vertical_arrows() {
    let d = compile(include_str!("fixtures/crowded-arrivals.diagram")).unwrap();
    let o = LayoutOptions::default();
    let frame = render::bounds(&d.scene, &d.layout);
    let fit = (720. / frame.w).min(450. / frame.h);
    assert!(fit * d.layout.typography.caption_size() >= 9.);
    assert!(d.energy(&o).unwrap().bends <= 14. * o.weights.bend);
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.labels.iter().all(|p| !p.callout));
    assert!(d.layout.labels.iter().filter(|p| p.knockout).count() <= 1);
    assert!(d.layout.shape_search_states <= o.shape_budget);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn a_row_of_replies_can_fold_into_a_column_on_a_phone() {
    let source = include_str!("fixtures/portrait-replies.diagram");
    let o = LayoutOptions {
        target_aspect_ratio: 360. / 640.,
        ..Default::default()
    };
    let d = compile_with(source, &o, None).unwrap();
    let frame = render::bounds(&d.scene, &d.layout);
    // The wide order needed fewer turns but left 3.31 px type.
    let fit = (360. / frame.w).min(640. / frame.h);
    assert!(fit * d.layout.typography.caption_size() >= 8.);
    for edge in ["dest4->hub", "hub->dest4"] {
        let p = d.layout.labels.iter().find(|p| p.feature == edge).unwrap();
        assert!(is_straight(&d, edge));
        assert!(p.horizontal && !p.knockout && !p.callout);
    }
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.shape_search_states <= o.shape_budget);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
    assert_eq!(
        d.to_svg(),
        compile_with(source, &o, Some(&d.layout)).unwrap().to_svg()
    );
}

#[test]
fn a_junction_and_a_two_arrow_neighbor_do_not_swap_their_rows() {
    let source = include_str!("fixtures/portrait-double-input.diagram");
    let o = LayoutOptions {
        target_aspect_ratio: 360. / 640.,
        ..Default::default()
    };
    let d = compile_with(source, &o, None).unwrap();
    let frame = render::bounds(&d.scene, &d.layout);
    // Moving both ends to the other's old position left a five-pixel
    // jog on the second line and disqualified the narrow layout.
    let fit = (360. / frame.w).min(640. / frame.h);
    assert!(fit * d.layout.typography.caption_size() > 6.);
    for id in ["dest6->hub", "dest6->hub~1"] {
        assert!(is_straight(&d, id));
        let label = d.layout.labels.iter().find(|p| p.feature == id).unwrap();
        assert!(label.horizontal && !label.callout && !label.knockout);
    }
    assert_eq!(common::crossings(&d), 0);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn the_order_of_the_ports_follows_the_projected_rows() {
    let source = include_str!("fixtures/portrait-port-order.diagram");
    let o = LayoutOptions {
        target_aspect_ratio: 360. / 640.,
        ..Default::default()
    };
    let d = compile_with(source, &o, None).unwrap();
    let frame = render::bounds(&d.scene, &d.layout);
    // An extra return at Approve 8 changes the spacing next to Verify 7.
    // Keeping the initial port order forced a 2.67 px landscape fallback.
    let fit = (360. / frame.w).min(640. / frame.h);
    assert!(fit * d.layout.typography.caption_size() > 7.5);
    let mut rows = Vec::new();
    for edge in &d.scene.edges {
        let points = &d.layout.routes[&edge.id].points;
        let (a, b) = (points.first().unwrap().y, points.last().unwrap().y);
        rows.push(if edge.source.node == "hub" {
            (a, b)
        } else {
            (b, a)
        });
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(rows.windows(2).all(|w| w[0].1 < w[1].1));
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.shape_search_states <= o.shape_budget);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn fewer_bends_must_not_shrink_a_crowded_junction_on_a_phone() {
    // Three columns remove 18 bends but reduce the fitted size from
    // 6.35 to 5.16 px and place five captions in the middle of lines.
    let o = LayoutOptions {
        target_aspect_ratio: 360. / 640.,
        ..Default::default()
    };
    let source = include_str!("fixtures/portrait-junction.diagram");
    let d = compile_with(source, &o, None).unwrap();
    let frame = render::bounds(&d.scene, &d.layout);
    let scale = (360. / frame.w).min(640. / frame.h).min(1.);
    assert!(scale * d.layout.typography.caption_size() >= 6.3);
    assert!(d.layout.labels.iter().filter(|p| p.knockout).count() <= 1);
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.shape_search_states <= o.shape_budget);
}

#[test]
fn a_return_can_use_another_fold_when_the_page_would_be_unreadable() {
    let source = include_str!("fixtures/return-stem.diagram");
    let o = LayoutOptions {
        target_aspect_ratio: 360. / 640.,
        ..Default::default()
    };
    let d = compile_with(source, &o, None).unwrap();
    let frame = render::bounds(&d.scene, &d.layout);
    // The wide version needed 17 bends but left 4.47 px lettering.
    let fit = (360. / frame.w).min(640. / frame.h);
    assert!(fit * d.layout.typography.caption_size() >= 7.9);
    assert!(d.energy(&o).unwrap().bends <= 21. * o.weights.bend);
    assert!(d.layout.labels.iter().filter(|p| p.knockout).count() <= 4);
    let id = "src->stage0";
    let label = d.layout.labels.iter().find(|p| p.feature == id).unwrap();
    let points = &d.layout.routes[id].points;
    assert!(!label.callout);
    if label.knockout {
        let keep = label.bounds.inflate(4. + o.stub);
        assert!(!keep.contains(points[0]) && !keep.contains(*points.last().unwrap()));
    }
    for route in d.layout.routes.values().filter(|r| r.edge != id) {
        let area = label.bounds.inflate(5.);
        assert!(route.points.windows(2).all(|s| !area.blocks(s[0], s[1])));
    }
    assert_eq!(common::crossings(&d), 0);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn a_caption_needs_a_clear_path_to_its_shaft_and_room_behind_its_dot() {
    for (source, feature, o) in [
        // On a shorter search the caption sits beside the line. It
        // still needs to clear the returning arrow.
        (
            include_str!("fixtures/return-stem.diagram"),
            "src->stage0",
            LayoutOptions {
                target_aspect_ratio: 360. / 640.,
                shape_budget: 640,
                ..Default::default()
            },
        ),
        // The neighboring return can move away from the dot.
        (
            include_str!("fixtures/return-dot.diagram"),
            "stage0->hub",
            LayoutOptions {
                target_aspect_ratio: 360. / 640.,
                ..Default::default()
            },
        ),
        // Two neighbors are pinned against their stubs. Only the
        // labeled shaft has enough room to move.
        (
            include_str!("fixtures/crowded-attachment.diagram"),
            "dest2->hub",
            LayoutOptions {
                shape_budget: 3072,
                ..Default::default()
            },
        ),
        // A third arrow turns between the label and its line.
        (
            include_str!("fixtures/crowded-reply.diagram"),
            "n8->n4",
            LayoutOptions::default(),
        ),
    ] {
        let d = compile_with(source, &o, None).unwrap();
        let p = d
            .layout
            .labels
            .iter()
            .find(|p| p.feature == feature)
            .unwrap();
        assert!(!p.knockout && !p.callout, "{feature}");
        let clear = layout::Rect::new(p.anchor.x, p.anchor.y, 10., 10.).union(p.bounds);
        for r in d.layout.routes.values().filter(|r| r.edge != feature) {
            assert!(
                r.points.windows(2).all(|s| !clear.blocks(s[0], s[1])),
                "{feature} blocked by {}",
                r.edge
            );
        }
        assert_eq!(common::crossings(&d), 0);
        assert!(d.layout.shape_search_states <= o.shape_budget);
    }
}

#[test]
fn an_intermediate_wrap_must_not_hide_the_clearer_portrait_solution() {
    let source = include_str!("fixtures/portrait-arrivals.diagram");
    let o = LayoutOptions {
        target_aspect_ratio: 360. / 640.,
        ..Default::default()
    };
    let d = compile_with(source, &o, None).unwrap();
    let frame = render::bounds(&d.scene, &d.layout);
    let fit = (360. / frame.w).min(640. / frame.h);
    // The intermediate wrap saves two bends, but has four broken
    // shafts and reduces fitted text from 8.44 px to 7.40 px.
    assert!(fit * d.layout.typography.caption_size() >= 8.4);
    assert!(d.layout.labels.iter().all(|p| !p.knockout && !p.callout));
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.shape_search_states <= o.shape_budget);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn a_narrower_wrap_can_move_both_captions_outside_before_it_is_scored() {
    let o = LayoutOptions::default();
    for (source, first, second, minimum) in [
        (
            include_str!("fixtures/wrapped-acknowledgments.diagram"),
            "n9->n10",
            "n9->n10~1",
            9.7,
        ),
        (
            include_str!("fixtures/wrapped-pair.diagram"),
            "n5->n8",
            "n5->n8~1",
            9.95,
        ),
    ] {
        let d = compile(source).unwrap();
        let frame = render::bounds(&d.scene, &d.layout);
        let fit = (720. / frame.w).min(450. / frame.h);
        // Rejecting the wrap before placing the two captions leaves
        // these at 8.67 and 9.40 px respectively.
        assert!(fit * d.layout.typography.caption_size() >= minimum);
        let label = |id| d.layout.labels.iter().find(|p| p.feature == id).unwrap();
        let (a, b) = (label(first), label(second));
        assert!(is_straight(&d, first) && is_straight(&d, second));
        assert!(!a.knockout && !b.knockout && !a.callout && !b.callout);
        assert!((a.anchor.x - b.anchor.x).abs() < 1e-6);
        assert!(a.bounds.bottom() < a.anchor.y && b.bounds.top() > b.anchor.y);
        assert_eq!(common::crossings(&d), 0);
        assert!(d.energy(&o).unwrap().bends <= 7. * o.weights.bend);
        assert!(d.layout.shape_search_states <= o.shape_budget);
        layout::validate(&d.scene, &d.layout, &o).unwrap();
    }
}

#[test]
fn retrying_a_pair_preserves_the_full_search_for_a_better_wrap() {
    // An early repair can win at the first width. Even a losing
    // repair can consume a state needed by the next routing pass.
    // The ten-way junction fell from 11.43 to 8.44 px that way.
    let options = LayoutOptions::default();
    for (source, min_px, bends, gaps) in [
        (
            include_str!("fixtures/junction-label-wrap.diagram"),
            12.5,
            8.,
            0,
        ),
        (
            include_str!("fixtures/junction-route-budget.diagram"),
            11.4,
            16.,
            1,
        ),
        (
            include_str!("fixtures/junction-sloped-port.diagram"),
            11.88,
            4.,
            0,
        ),
    ] {
        let d = compile(source).unwrap();
        let frame = render::bounds(&d.scene, &d.layout);
        let fit = (720. / frame.w).min(450. / frame.h).min(1.);
        let px = fit * d.layout.typography.caption_size();
        assert!(px >= min_px, "fitted size {px} below {min_px}");
        assert!(d.energy(&options).unwrap().bends <= bends * options.weights.bend);
        assert!(d.layout.labels.iter().filter(|p| p.knockout).count() <= gaps);
        assert!(d.layout.labels.iter().all(|p| !p.callout));
        assert_eq!(common::crossings(&d), 0);
        assert!(d.layout.shape_search_states <= options.shape_budget);
        layout::validate(&d.scene, &d.layout, &options).unwrap();
    }
}

#[test]
fn clearing_two_pairs_can_reuse_height_from_another_row() {
    let d = compile(include_str!("fixtures/parallel-rows.diagram")).unwrap();
    let o = LayoutOptions::default();
    let frame = render::bounds(&d.scene, &d.layout);
    let fit = (720. / frame.w).min(450. / frame.h);
    assert!(fit * d.layout.typography.caption_size() >= 12.54);
    for feature in ["dest1->hub", "dest1->hub~1", "dest4->hub", "dest4->hub~1"] {
        let label = d
            .layout
            .labels
            .iter()
            .find(|p| p.feature == feature)
            .unwrap();
        assert!(is_straight(&d, feature));
        assert!(!label.knockout && !label.callout, "{feature}");
    }
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.shape_search_states <= o.shape_budget);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn a_saved_label_keeps_its_port_row_even_without_a_font_change() {
    let mut doc = Document::new(include_str!("fixtures/parallel-drag.diagram")).unwrap();
    let before = doc.snapshot();
    assert_eq!(before.layout.typography, Typography::default());
    let p = before
        .layout
        .labels
        .iter()
        .find(|p| p.feature == "hub->dest1")
        .unwrap();
    let target = p.bounds.center().offset(-0.25, 0.);
    let mut drag = doc.begin_drag().unwrap();
    drag.update_label(&p.feature, target).unwrap();
    drag.settle().unwrap();
    doc.commit_drag(&drag).unwrap();
    let saved = doc.snapshot().to_svg();
    let opened = compile(doc.source()).unwrap();
    let label = opened
        .layout
        .labels
        .iter()
        .find(|q| q.feature == p.feature)
        .unwrap();
    assert!(label.bounds.center().distance(target) < 1e-6);
    assert_eq!(saved, opened.to_svg());
    assert!(doc.undo());
    assert_eq!(before.to_svg(), doc.snapshot().to_svg());
    assert!(doc.redo());
    assert_eq!(saved, doc.snapshot().to_svg());
}

#[test]
fn a_deep_tree_can_straighten_without_shrinking_its_text() {
    let d = compile(include_str!("fixtures/deep-branches.diagram")).unwrap();
    let o = LayoutOptions::default();
    let frame = render::bounds(&d.scene, &d.layout);
    let fit = (720. / frame.w).min(450. / frame.h);
    assert!(fit * d.layout.typography.caption_size() >= 10.55);
    assert!(d.energy(&o).unwrap().bends <= 4. * o.weights.bend);
    assert!(d.layout.labels.iter().all(|p| !p.knockout && !p.callout));
    assert_eq!(common::crossings(&d), 0);
    assert!(d.layout.shape_search_states <= o.shape_budget);
}

#[test]
fn a_narrow_page_can_benefit_from_less_than_half_a_pixel_of_type() {
    let o = LayoutOptions {
        target_aspect_ratio: 360. / 640.,
        ..Default::default()
    };
    let source = include_str!("fixtures/portrait-transfer.diagram");
    let d = compile_with(source, &o, None).unwrap();
    let frame = render::bounds(&d.scene, &d.layout);
    let fit = (360. / frame.w).min(640. / frame.h);
    assert!(fit * d.layout.typography.caption_size() >= 5.);
    assert!(d.layout.labels.iter().all(|p| !p.callout && !p.knockout));
    for p in &d.layout.labels {
        assert_eq!(
            p.text.replace('\n', " "),
            d.scene.edge(&p.feature).unwrap().label
        );
    }
    assert!(d.layout.shape_search_states <= o.shape_budget);
    assert_eq!(common::crossings(&d), 0);
}

#[test]
fn authored_inline_slots_on_parallel_arrows_are_preserved() {
    let source = "a @pin(grid: 0,0)\nb @pin(grid: 24,0)\na -> b: dispatch @label(slot:inline)\na -> b: retry @label(slot:inline)";
    let d = compile(source).unwrap();
    assert_eq!(d.layout.labels.len(), 2);
    assert!(d.layout.labels.iter().all(|p| p.knockout && !p.callout));
    assert_eq!(d.layout.nodes["a"].x, 0.);
    assert_eq!(d.layout.nodes["b"].x, 24. * layout::GRID);
    layout::validate(&d.scene, &d.layout, &Default::default()).unwrap();
}

#[test]
fn identifier_breaks_preserve_spelling_through_drag_and_reopen() {
    let source = include_str!("fixtures/identifier-transfer.diagram");
    let mut doc = Document::new(source).unwrap();
    let d = doc.snapshot();
    let svg = d.to_svg();
    let label = |d: &Diagram, edge: &str| {
        d.layout
            .labels
            .iter()
            .find(|p| p.feature == edge)
            .unwrap()
            .clone()
    };
    for (edge, wrapped) in [
        ("hub->dest3", "resubmission.\nrequest.authorised"),
        ("stage0->stage1", "VerifyRequestHas\nBeenSuccessful"),
    ] {
        let original = &d.scene.edge(edge).unwrap().label;
        assert_eq!(label(&d, edge).text, wrapped);
        assert_eq!(wrapped.replace('\n', ""), *original);
        assert!(svg.contains(original));
    }
    assert_eq!(doc.source(), source);
    let old = label(&d, "hub->dest3");
    let target = old.bounds.center().offset(-0.25, 0.);
    let mut gesture = doc.begin_drag().unwrap();
    gesture.update_label(&old.feature, target).unwrap();
    gesture.settle().unwrap();
    doc.commit_drag(&gesture).unwrap();
    let saved = compile(doc.source()).unwrap();
    let new = label(&saved, &old.feature);
    assert!(new.bounds.center().distance(target) < 1e-6);
    assert_eq!(old.text, new.text);
    assert_eq!(saved.layout.typography, d.layout.typography);
    let warm = compile_with(doc.source(), doc.options(), Some(&saved.layout)).unwrap();
    assert_eq!(warm.to_svg(), saved.to_svg());
}

#[test]
fn reflow_of_already_clear_parallel_captions_bounds_the_search() {
    // Two narrower widths used to consume nearly all 4096 states, only to
    // return to the initial breaks. Keep every parallel edge and its label.
    let d = compile(include_str!("fixtures/parallel-dispatch.diagram")).unwrap();
    assert_eq!(d.layout.routes.len(), 13);
    assert_eq!(d.layout.labels.len(), 13);
    assert!(d.layout.labels.iter().all(|p| !p.callout));
    let o = LayoutOptions::default();
    assert!(d.layout.shape_search_states < o.shape_budget / 2);
    layout::validate(&d.scene, &d.layout, &o).unwrap();
}

#[test]
fn adding_a_terminal_rebalances_the_fan_around_the_same_hub() {
    let five = "bus: Event log [shape: queue]\n".to_owned()
        + &(0..5)
            .map(|i| format!("c{i}: Consumer {}\nbus -> c{i}: event\n", i + 1))
            .collect::<String>();
    for separate_steps in [false, true] {
        let mut doc = Document::new(&five).unwrap();
        let insert = |doc: &mut Document, s: &str| {
            doc.patch(doc.revision(), &[TextPatch::insert(doc.source().len(), s)])
                .unwrap();
        };
        if separate_steps {
            insert(&mut doc, "c5: Consumer 6\n");
        }
        let before = doc.snapshot();
        insert(
            &mut doc,
            if separate_steps {
                "bus -> c5: event\n"
            } else {
                "c5: Consumer 6\nbus -> c5: event\n"
            },
        );
        let after = doc.snapshot();
        let fresh = compile(doc.source()).unwrap();
        let center = after.layout.nodes["bus"].center();
        assert_eq!(center, before.layout.nodes["bus"].center());
        let origin = fresh.layout.nodes["bus"].center();
        for (id, r) in &after.layout.nodes {
            let expected = fresh.layout.nodes[id]
                .center()
                .offset(center.x - origin.x, center.y - origin.y);
            assert!(r.center().distance(expected) < 1e-6, "{id}: {r:?}");
        }
        assert_eq!(
            after
                .layout
                .nodes
                .values()
                .filter(|r| r.x < center.x)
                .count(),
            3
        );
        assert_eq!(common::crossings(&after), 0);
        assert!(after.layout.stability.squared_drift > 0.);
        let warm = compile_with(doc.source(), doc.options(), Some(&after.layout)).unwrap();
        assert_eq!(warm.layout.reused_routes, 6);
        assert_eq!(warm.to_svg(), after.to_svg());
        assert!(doc.undo());
        assert_eq!(doc.snapshot().to_svg(), before.to_svg());
        assert!(doc.redo());
        assert_eq!(doc.snapshot().to_svg(), after.to_svg());
    }
}

#[test]
fn removing_an_input_restores_the_middle_rows_without_moving_the_log() {
    let six = include_str!("fixtures/incoming-edit.diagram");
    let seven = compile(&format!("{six}c6: Gateway\nc6 -> bus: commit\n")).unwrap();
    let o = LayoutOptions::default();
    let edited = compile_with(six, &o, Some(&seven.layout)).unwrap();
    let center = edited.layout.nodes["bus"].center();
    assert_eq!(center, seven.layout.nodes["bus"].center());
    assert_eq!(edited.layout.labels.len(), 6);
    for (i, side) in [Side::W, Side::W, Side::W, Side::E, Side::E, Side::E]
        .into_iter()
        .enumerate()
    {
        let port = &edited.layout.ports[&format!("c{i}->bus:target")];
        assert_eq!(port.side, side);
    }
    for edge in ["c1->bus", "c4->bus"] {
        assert!(is_straight(&edited, edge));
    }
    assert_eq!(common::crossings(&edited), 0);
    layout::validate(&edited.scene, &edited.layout, &o).unwrap();
}

#[test]
fn the_layout_budget_and_authored_text_take_precedence() {
    for shape_budget in [0, 1, 2, 3, 4, 8] {
        let o = LayoutOptions {
            shape_budget,
            ..Default::default()
        };
        let d = compile_with(TRANSFER, &o, None).unwrap();
        assert!(d.layout.shape_search_states <= shape_budget);
        if shape_budget == 0 {
            assert_eq!(d.layout.typography, Typography::default());
        }
        layout::validate(&d.scene, &d.layout, &o).unwrap();
    }
    let off = LayoutOptions {
        explore_candidates: false,
        ..Default::default()
    };
    assert_eq!(
        compile_with(TRANSFER, &off, None)
            .unwrap()
            .layout
            .typography,
        Typography::default()
    );
    let d = compile(&TRANSFER.replace("update metadata", "\"update\\nmetadata\"")).unwrap();
    let expected = &d.scene.edge("Gateway->Ledger").unwrap().label;
    let p = d
        .layout
        .labels
        .iter()
        .find(|l| l.feature == "Gateway->Ledger")
        .unwrap();
    assert_eq!(p.text, *expected);
    assert!(expected.contains('\n'));
}

#[test]
fn warm_compiles_and_canvas_edits_keep_the_chosen_breaks() {
    let mut doc = Document::new(TRANSFER).unwrap();
    let start = doc.snapshot();
    let warm = compile_with(TRANSFER, doc.options(), Some(&start.layout)).unwrap();
    assert_eq!(warm.layout.solved_nodes, 0);
    assert_eq!(warm.layout.reused_routes, start.scene.edges.len());
    assert_eq!(warm.to_svg(), start.to_svg());
    let caption = |d: &Diagram| {
        d.layout
            .labels
            .iter()
            .find(|l| l.feature == "Gateway->Ledger")
            .unwrap()
            .clone()
    };
    let old = caption(&start);
    let mut gesture = doc.begin_drag().unwrap();
    let target = old.bounds.center().offset(-2., -1.);
    gesture.update_label(&old.feature, target).unwrap();
    gesture.settle().unwrap();
    doc.commit_drag(&gesture).unwrap();
    let d = doc.snapshot();
    assert_eq!(d.layout.routes, start.layout.routes);
    assert_eq!(caption(&d).text, old.text);
    assert_eq!(caption(&d).bounds.center(), target);
    assert!(doc.source().contains("update metadata"));
    let reopened = compile(doc.source()).unwrap_or_else(|e| panic!("{e}\n{}", doc.source()));
    assert!(caption(&reopened).bounds.center().distance(target) < 1e-6);
    assert_eq!(caption(&reopened).text, old.text);
    let mut drag = doc.begin_drag().unwrap();
    let p = d.layout.nodes["Search"].center().offset(8., 4.);
    drag.update(&[Drag {
        node: "Search".to_string(),
        position: p,
    }])
    .unwrap();
    drag.settle().unwrap();
    let d = drag.snapshot();
    assert_eq!(caption(&d).text, old.text);
    assert!(d.layout.nodes["Search"].center().distance(p) < 1e-6);
    doc.commit_drag(&drag).unwrap();
    let reopened = compile(doc.source()).unwrap();
    assert!(reopened.layout.nodes["Search"].center().distance(p) < 1e-6);
    assert_eq!(caption(&reopened).text, old.text);
}
