use smarter_diagrams::{Diagram, layout::Point, routing};

// Count the runs independently of the layout score. Stubs and subdivisions
// in the middle of a straight line are not ends of a visible stroke.
fn runs(points: &[Point]) -> Vec<(Point, Point)> {
    let mut segments: Vec<(Point, Point)> = Vec::new();
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a.distance(b) < 1e-7 {
            continue;
        }
        if let Some((prev, end)) = segments.last_mut()
            && ((prev.x - end.x).abs() < 1e-6) == ((a.x - b.x).abs() < 1e-6)
        {
            *end = b;
            continue;
        }
        segments.push((a, b));
    }
    segments
}

/// These fixtures also require disjoint shafts, even at common nodes.
#[track_caller]
pub fn crossings(diagram: &Diagram) -> usize {
    let routes: Vec<_> = diagram
        .layout
        .routes
        .iter()
        .map(|(id, r)| (id, runs(&r.points)))
        .collect();
    let mut count = 0;
    for (i, (id, route)) in routes.iter().enumerate() {
        for (peer, other) in &routes[i + 1..] {
            for &(a, b) in route {
                for &(c, d) in other {
                    count += usize::from(routing::proper_crossing(a, b, c, d));
                    assert!(
                        routing::collinear_overlap(a, b, c, d) < 1e-6,
                        "coincident {id} / {peer}"
                    );
                }
            }
        }
    }
    count
}
