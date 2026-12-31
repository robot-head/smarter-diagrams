# Views, Progressive Steps, Focus & Lenses

One canonical model backs every projection, progressive walkthrough, scenario slice and interactive lens.

## Views, steps and scenarios

- **`view <id>`** selects a subsystem. Use `--view <id>` to lay out its members on their own.
- **`step <id>`** includes every step up to and including the named step. Use `--step <id>` to keep the node positions from the complete drawing. The sequence shares a canvas that grows if a new route or caption would extend past the original frame.
- **`scenario <id>`** selects an independent set of members, such as the failover path. Use `--view` to reflow that set or `--step` to retain the original positions.

`include api -> *` follows every downstream path from `api`. Both `<->` and `--` allow travel in either direction. A standalone `include *` selects the whole graph. The focus lens uses the same direction rules.

When intermediate nodes are hidden, a summary arrow connects each reachable pair of visible endpoints that lacks a direct connection. It represents one shortest path, with declaration order breaking ties. Its endpoints preserve the original port constraints. Revealing an intermediate node restores its part of the path.

### Progressive disclosure walkthrough

Click **Next ▶** or pick a step tab below to reveal the architecture one layer at a time while every node stays anchored in place:

```diagram steps=core,edge,async,observability
client: "Web / Mobile Client" [shape: actor]
waf: "Edge CDN & WAF"
api: "Orders API"
cache: "Redis Session Cache" [shape: cache]
db: "Orders Primary" [shape: database]
replica: "Read Replica" [shape: database]
bus: "Event Bus" [shape: queue]
billing: "Billing Worker"
telemetry: "OTel Collector" [shape: database]

zone edge_tier "Edge Tier" around [waf] {
  tint: oklch(0.78 0.08 240 / 0.14)
}
zone async_tier "Async & Observability" around [bus, billing, telemetry] {
  tint: oklch(0.82 0.08 155 / 0.14)
}

client -> waf: "HTTPS"
waf -> api: "forwarded"
api -> cache: "session GET"
api -> db: "INSERT order"
db -> replica: "WAL stream"
api -> bus: "OrderPlaced" [style: marching-ants]
bus -> billing: "charge card"
api -> telemetry: "traces" [style: dashed]
billing -> telemetry: "metrics" [style: dashed]

align row [client, waf, api, db]

step core: "1. Core Request Path" {
  include client, api, db
}
step edge: "2. Edge WAF & Cache" {
  include waf, cache
}
step async: "3. Event Bus & Billing" {
  include bus, billing
}
step observability: "4. Metrics & Traces" {
  include telemetry, replica
}

scenario failover: "Read-Replica Failover" {
  include client -> waf -> api -> db -> replica
}
```

### CLI & animated step export

Render an individual step to SVG, PNG, or PDF with `--step <NAME>`, or export all declared `step` blocks sequentially into an animated GIF or APNG:

```sh
# Render step 2 while preserving the full diagram's coordinates
smarter-diagrams examples/progressive-architecture.diagram --step edge -o step2.svg

# Export all progressive steps as a looping animated GIF or APNG
smarter-diagrams examples/progressive-architecture.diagram --format gif --fps 1 -o walkthrough.gif
smarter-diagrams examples/progressive-architecture.diagram --format apng --fps 1 -o walkthrough.apng

# Project a standalone alternative scenario
smarter-diagrams examples/progressive-architecture.diagram --view failover -o failover.svg
```

### Library & Wasm APIs

```rust,no_run
use smarter_diagrams::{compile, views};

let src = std::fs::read_to_string("examples/progressive-architecture.diagram")?;
let d = compile(&src)?;

// Cumulative step in the shared frame
let step2_svg = views::step_svg(&d, "edge", None)?;

// Causal cone focus and semantic zoom
let cone = views::causal_cone(&d.scene, "api", 1, views::Direction::Both);
let focused = views::zoom(&d.scene, &d.layout, 1.0);
println!(
    "step SVG bytes={}, cone nodes={}, zoom level={}",
    step2_svg.len(),
    cone.len(),
    focused.nodes.len()
);
```

For custom grids or named layouts, pass the original options to `views::step_svg_with_options`. Use `views::step_diagram` to inspect the projected scene and geometry, or `views::step_frames` to render the sequence in one pass.

In JavaScript, `WasmDocument.steps_json()` lists declared views, steps and scenarios. `WasmDocument.step_svg(name, theme)` renders a selection using the document's layout options.

```rust,no_run
use smarter_diagrams::{compile, LayoutOptions, layout::Point, views};

let d = compile("a -> b -> c -> d\n")?;
let cone = views::causal_cone(&d.scene, "b", 1, views::Direction::Both);
let lens = views::Lens {
    center: d.layout.nodes["b"].center(),
    radius: 260.,
    strength: 0.7,
    kind: views::LensKind::Members(cone),
};
let lensed = views::fisheye(&d.scene, &d.layout, &[lens], &LayoutOptions::default())?;
let _ = (Point::new(0., 0.), &lensed);
```

See the standalone viewer documentation in [Live playground](/demo/) for interactive focus lenses and theme switching.
