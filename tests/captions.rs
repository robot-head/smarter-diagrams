//! Reading a caption should identify one connection, even with repeated text.
use smarter_diagrams::{compile, render::at_arc};

#[test]
fn adjacent_captions_attach_to_their_own_arrows_only() {
    let diagram = compile("hub -> a: event\nhub -> b: event\nhub -> c: event\n").unwrap();
    let svg = diagram.to_svg();
    assert_eq!(svg.matches("class=\"label-anchor\"").count(), 3);
    for label in &diagram.layout.labels {
        let route = &diagram.layout.routes[&label.feature];
        assert!(!label.callout && !label.knockout, "{label:?}");
        assert!(at_arc(&route.points, label.slide).distance(label.anchor) < 1e-5);
        let group = svg
            .split_once(&format!(
                "data-label=\"{}\"",
                label.feature.replace('>', "&gt;")
            ))
            .unwrap()
            .1
            .split_once("</g>")
            .unwrap()
            .0;
        assert!(group.contains(&format!(
            r#"class="label-stem" d="M {:.2} {:.2} L "#,
            label.anchor.x, label.anchor.y
        )));
    }
}

#[test]
fn parallel_arrows_leave_room_for_the_words_on_the_interior_tracks() {
    for source in [
        "a: Front @pin(grid: 0,0)\nb: API @pin(grid: 0,16)\na -> b: request\na ==> b: request\na -> b: request\nb -> a: results\nb -> a: results\n",
        "a: Front @pin(grid: 0,0)\nb: API @pin(grid: 26,0)\na -> b: request\na ==> b: request\na -> b: request\nb -> a: results\nb -> a: results\n",
    ] {
        let d = compile(source).unwrap();
        assert_eq!(d.layout.labels.len(), 5);
        for label in &d.layout.labels {
            assert!(label.knockout && !label.callout, "{label:?}");
            assert!(label.bounds.contains(label.anchor));
            for route in d.layout.routes.values().filter(|r| r.edge != label.feature) {
                assert!(
                    route
                        .points
                        .windows(2)
                        .all(|p| !label.bounds.inflate(2.).blocks(p[0], p[1]))
                );
            }
        }
        assert!(!d.to_svg().contains("class=\"label-stem\""));
    }
}

#[test]
fn an_explicit_inline_slot_near_a_port_stays_inline() {
    for slide in [0., 0.08, 0.98, 1.] {
        let d=compile(&format!("job @pin(grid: 0,0)\nfinish @pin(grid: 37,0)\njob <-> finish: replay @label(slot: inline, slide: {slide})\n")).unwrap();
        let l = &d.layout.labels[0];
        assert!(l.knockout && !l.callout, "{l:?}");
        assert!(l.bounds.left() > d.layout.nodes["job"].right() + 12.);
        assert!(l.bounds.right() < d.layout.nodes["finish"].left() - 12.);
        assert_eq!(l.slide < 0.5, slide < 0.5);
    }
}

#[test]
fn a_repeat_loop_does_not_cross_the_others_attachment() {
    let d=compile("a: Input [shape: diamond]\nb: Storage [shape: rect]\nb <-> b: retry\na ==> b: retry\na -> b: ask again\nb ==> b: ask again\na -> b: reject job\n").unwrap();
    let mut loops = 0;
    for label in &d.layout.labels {
        if !label.feature.starts_with("b->b") {
            continue;
        }
        loops += 1;
        assert!(!label.callout);
        let area = label.bounds.union(smarter_diagrams::layout::Rect::new(
            label.anchor.x,
            label.anchor.y,
            6.,
            6.,
        ));
        for route in d.layout.routes.values().filter(|r| r.edge != label.feature) {
            assert!(
                route.points.windows(2).all(|p| !area.blocks(p[0], p[1])),
                "{label:?} {route:?}"
            );
        }
    }
    assert_eq!(loops, 2);
}
