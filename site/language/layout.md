# Layout constraints

The engine chooses a fresh topology-aware layout, then enforces separation, ownership, pins and relations. Add only the constraints that express your intent. Inconsistent hard constraints return diagnostics.

## Automatic presentation

The planner recognizes chains, branching trees, rectangular grids and rings. It chooses row lengths from the measured boxes and captions. When a pipeline turns, it favors a single connection at the turn and keeps parallel sends together. A fan places its endpoints in one column or in two groups on opposite sides of the hub. Split and join stages keep equivalent workers together and leave room for their captions. See the [compound examples](/examples#dispatch-and-collect).

For less regular graphs, a bounded search tries alternative orders and column counts. The final comparison considers routed bends, crossings, length, labels and fit at the requested aspect ratio. The default `LayoutOptions::shape_budget` is 4,096. Set it to zero to disable shape exploration. Small budgets can leave avoidable crossings. Repeated renders of the same source with the same options and no previous layout are deterministic.

Long node titles and connection captions wrap at measured word boundaries. Explicit newlines remain hard breaks, and the source labels and accessible descriptions retain their original text. Unconstrained fresh layouts can reserve additional whitespace when captions need room; hard constraints stay in force.

### Eight sequential transformations

```diagram guides
read: Read
validate: Validate
normalize: Normalize
enrich: Enrich
filter: Filter
aggregate: Aggregate
encode: Encode
store: Store
read -> validate -> normalize -> enrich -> filter -> aggregate -> encode -> store: data
```

### One event reaches five independent consumers

```diagram guides
bus: Event log [shape: queue]
c0: Consumer 1
c1: Consumer 2
c2: Consumer 3
c3: Consumer 4
c4: Consumer 5
bus -> c0: event
bus -> c1: event
bus -> c2: event
bus -> c3: event
bus -> c4: event
```

Try this example in the [Playground](/playground). Add `c5: Consumer 6` and `bus -> c5: event` on separate lines. At the default page shape, five consumers fit in one column. With six, the engine puts three on each side of the event log. Each arrow still points away from the log.

### Five producers converge at one sink

```diagram guides
p0: Producer 1
p1: Producer 2
p2: Producer 3
p3: Producer 4
p4: Producer 5
warehouse: Warehouse [shape: database]
p0 -> warehouse: upload
p1 -> warehouse: upload
p2 -> warehouse: upload
p3 -> warehouse: upload
p4 -> warehouse: upload
```

### Four arrivals and four departures

Follow the two middle rows into Ledger and out of Worker. The engine makes both boxes a little taller so those arrows run straight. Each “update metadata” caption fits on two lines without a line break in the source.

```diagram guides
Browser -> Ledger: update metadata
Gateway -> Ledger: accept
Auth -> Ledger: update metadata
Checkout -> Ledger: write
Ledger -> API: parse
API -> Worker: index
Worker -> Cache: update metadata
Worker -> Events: events
Worker -> Billing: apply
Worker -> Search: accept
```

### A request and its reply

Follow the arrowheads. The request goes to Service and the reply returns to Client. The engine places both captions together so each sits outside its own line. If a nearby branch or a fixed position leaves too little room, a caption can still sit in a gap.

```diagram guides
Client -> Service: request
Service -> Client: reply
```

### Three protocols share the same endpoints

```diagram guides
client: Client
server: Server
client -> server: HTTPS
client -> server: WebSocket
client -> server: telemetry
```

### A chain with shortcuts

The main sequence stays compact while sparse bypasses use outside channels with separate attachments. Denser bypass sets keep interior routing so the frame stays readable.

```diagram guides
read -> validate -> normalize -> enrich -> filter -> aggregate -> encode -> store: data
read -> filter: skip optional work
normalize -> store: cached result
```

### A branching hierarchy

A tree keeps sibling order and centers each fork between the outer branches. The planner compares horizontal and vertical orientations. A long run before the first fork can turn so the remaining levels fill the drawing area.

```diagram guides
root: Request
left: Regional processing
right: Global processing
root -> left: local
root -> right: global
left -> orders: write
left -> inventory: reserve
right -> audit: record
right -> metrics: measure
orders: Orders [shape: database]
inventory: Inventory [shape: database]
audit: Audit log [shape: queue]
metrics: Metrics [shape: database]
```

### A many-to-many dependency

All three services access all three stores. This graph cannot be drawn without a crossing. One connection goes around the perimeter, leaving a single crossing inside; a gap marks the crossing without implying a junction.

```diagram guides
a: Service A
b: Service B
c: Service C
x: Store X [shape: database]
y: Store Y [shape: database]
z: Store Z [shape: database]
a -> x: access
a -> y: access
a -> z: access
b -> x: access
b -> y: access
b -> z: access
c -> x: access
c -> y: access
c -> z: access
```

## Layout energy

A short connector can make the rest of a diagram harder to read. For example, changing its port might remove a bend but put the arrowhead next to a crossing. The engine compares **the whole drawing** when it considers these tradeoffs. Hard constraints still decide which drawings are feasible.

The [CLI](/guide/cli) exposes the breakdown as JSON.

```sh
smarter-diagrams tests/fixtures/5d96c045-dag.diagram --format energy
smarter-diagrams tests/fixtures/5d96c045-dag.diagram --format energy --no-explore-candidates
```

The report includes a `total` and eight weighted `components`. Lower is better when comparing the same diagram with the same weights, target size and prior layout.

| Component | What adds cost |
| --- | --- |
| `wire` | More connector length, measured in grid units |
| `bends` | More changes of direction |
| `detours` | Excess travel between nodes and very short interior segments |
| `direction` | Arrivals or departures scattered across different sides of a branch |
| `crossings` | Intersections, crowded crossings and misleading junctions |
| `captions` | Ambiguous attachment, long leaders or interruptions of a short line |
| `frame` | A larger SVG viewBox, including export margins, or smaller lettering at page fit |
| `movement` | Shifts, order reversals and changes in spacing after an edit |

The search tries different arrangements and port assignments within its budget. A final pass on eligible drawings closes empty strips in steps, checking clearance, labels and energy at each step. A smaller step can preserve familiar positions after an edit. The result is a local improvement. It carries no guarantee that every possible arrangement was considered.

For a group of connections, the engine can make a junction a little taller or wider so the middle arrows run straight. If a source or sink connects only to leaves, it can put one column on each side to use a wide page. On narrow pages a single column often reads better.

On unconstrained diagrams, the engine also tries a larger type size when it can fit the lettering inside every box. If width limits legibility, it can split a long caption across two lines and route the drawing again. A short arrow can also get a two-line caption beside the shaft when a single line would cover most of it. The source and accessible description keep the full phrase. An explicit line break stays where you put it.

The engine scores page fit against a 720 × 450 reference by default. For a known content box, supply `viewport` in [Rust](/guide/rust#configure-layout-and-preserve-the-mental-map) or [Wasm](/guide/wasm#core-exports), or use `--viewport 360x640` in the CLI. The width and height determine how large the lettering can appear. In [this phone example](/evidence/portrait-comparison.png), putting API between Ledger and Worker saves two bends. If only the proportions are known, set `target_aspect_ratio`. The exported SVG keeps its full margins.

Compare [the space around two identical messages](/evidence/reader-comparison.png), [three complete layouts](/evidence/adaptive-comparison.png) or [two close-ups](/evidence/attachment-comparison.png).

In Rust, use `diagram.energy(&options)?` with the options used to compile it. In [Wasm](/guide/wasm), call `JSON.parse(doc.energy_json())` on the document. A fresh layout has zero movement cost. Translating the whole drawing by the same amount is free too.

## Absolute pins

```diagram guides
api: API @pin(grid: 0, 0)
cache: Cache @pin(grid: 15, 0)
api.E -> cache.W
```

`grid` coordinates are integer grid units. Pins locate centroids. At the default grid the cache is centered at `(240 px, 0 px)`. Absolute pins keep unrelated infrastructure in its world coordinate frame during a drag.

Use `@pin(x: 15g)` or `@pin(y: 6g)` for an axis-only coordinate constraint. `PinExpr::AxisLock` exposes the corresponding typed edit, where `Axis::Row` locks y and `Axis::Col` locks x.

### Single-axis locks

Here the API and worker share `y = 0`, while the database is on `y = 8g`. Their x coordinates remain available to the solver.

```diagram guides
api: API @pin(y: 0g)
worker: Worker @pin(y: 0g)
db: Database @pin(y: 8g)
api -> worker -> db
```

## Relative anchors and size locks

```diagram guides
api: API @pin(grid: 0, 0)
cache: Cache @pin(x: api.E + 6g, y: api.y)
api -> cache
```

Relative expressions use scoped IDs, cardinal edges or center axes, and a grid offset. They remain equalities during compaction. See `PinExpr::Relative` in the Rust API for typed source editing.

A pin may lock just the width, just the height or both. For example, `lock: [w: 12g]` lets the height adapt to a new port. `PinNode::size_lock` takes a pair of positive integer grid dimensions. If children, ports or text need more room than a lock allows, compilation fails.

### Locked dimensions

The API box is locked to 192 × 80 pixels at the default grid; the database uses its automatically determined size.

```diagram guides
api: API @pin(grid: 0, 0, lock: [w: 12g, h: 5g])
db: Database @pin(grid: 20, 0)
api.E -> db.W
```

## Alignment and distribution

```diagram guides
api -> worker -> db
align row [api, worker, db]
distribute row [api, worker, db] [gap: 8g]
```

`align row` shares y; `align col` shares x. `distribute row` spaces along x and `distribute col` along y, honoring an optional grid gap. Membership is relational, so these operations do not reparent entities.

### Column alignment

The same services can share a column, with north/south ports keeping the flow vertical.

```diagram guides
api.S -> worker.N
worker.S -> db.N
align col [api, worker, db]
distribute col [api, worker, db] [gap: 4g]
```

## Layout blocks and variants

```diagram guides variants=compact
api -> db
@layout {
  api @pin(grid: 0, 0)
}
@layout(compact) {
  db @pin(grid: 0, 10)
}
```

Inline annotations apply first. The unnamed layout block can override them, and the selected named block can override those defaults. This precedence is independent of the order of the blocks. Select the named variant with `LayoutOptions { variant: Some("compact".into()), ..Default::default() }`.

The comparison tabs above use the same source: one with default options, and one with `variant: Some("compact")`. They share a frame and keep the zoom level when switching. Use **Show grid** to inspect coordinates and dimensions.

## Connectors and labels

The `NudgeRouteChannel` edit stores the segment index and lane coordinate in a route annotation. A locked lane must remain clear of obstacles. The `SlideLabel` edit stores an above/below/inline slot and a normalized arc value between 0 and 1.

A dot and short stem link a nearby caption to its line. On a long vertical run or in a bundle, the words can sit in a gap in that line. There must be enough visible shaft on both sides to identify it. A distant caption uses a leader. Port names stay with the port.

The editor stores the attachment independently of the text. After lane adjustments the compiler recomputes the attachment point and normalized arc fraction on the final route.

For a manual label, `@label(x: 12g, y: 8g)` sets its center in grid units. A number without the `g` suffix is in canvas pixels, so `@label(x: 12g, y: -32)` keeps the same vertical coordinate when you change the grid. A leader can connect the label to a more distant segment.

### A connector channel

A hand-authored `channel_x` fixes the vertical channel at `10g`; the editor's typed nudge stores an internal segment and its lane instead.

```diagram guides
api: API @pin(grid: 0, 0)
db: Database @pin(grid: 20, 8)
api.E -> db.W: request @route(channel_x: 10g)
```

### Label placement

This label is placed above the connection, halfway along its route.

```diagram guides
api: API @pin(grid: 0, 0)
db: Database @pin(grid: 20, 0)
api.E -> db.W: request @label(slot: above, slide: 0.5)
```

## Constraint failures

Two fixed boxes cannot occupy the same space. Exact ports need perimeter and corner clearance. A pinned child can enlarge an unlocked parent, but a locked parent cannot grow. When a new edit is infeasible, `Document` rejects the transaction and keeps the last good snapshot. See [troubleshooting](/reference/errors).

The configuration below is feasible because the fixed boxes have room between them. Pinning both at `(0, 0)` would be rejected; the compiler does not produce an overlapping “successful” diagram.

```diagram guides
left: Left service @pin(grid: 0, 0)
right: Right service @pin(grid: 20, 0)
left -> right
```

The following source is intentionally infeasible. This diagnostic is generated by the compiler during the documentation build.

```diagram expect-error
left: Left service @pin(grid: 0, 0)
right: Right service @pin(grid: 0, 0)
left -> right
```

### Manual caption positions

The Playground's label drag stores an exact pixel-coordinate center. `ResetLabel` or double-clicking the label removes the manual center so automatic placement can resume.

```diagram
api.E -> db.W: writes @label(x: 120, y: -76)
```
