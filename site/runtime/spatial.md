# Strata and Spatial Git

The [live spatial tools](/demo/advanced.html) demonstrate independent planes and branch comparison. Both features operate on the same scoped IDs used by ordinary compilation.

## Independent strata

```diagram
strata [app, hardware]
api [stratum: app]
worker [stratum: app]
host [stratum: hardware]
api -> worker: RPC
api -> host [relation: runs_on]
worker -> host [relation: runs_on]
```

Each node belongs to one layer. A child inherits its parent's layer unless it names another one. Unassigned roots go on the first layer. Declare each layer once, before or after the nodes. Unknown names and duplicate declarations produce errors. Empty layers keep their place in the stack.

`spatial::strata(scene, options, theta)` lays out each plane independently. It measures the ports for links that will leave the plane before choosing node sizes. Free rows may reverse their reading order to untangle links between layers. The arrows still point from the declared source to the declared target. Tilt ranges from zero to `π/4` radians. Changing it shifts the planes horizontally and leaves the shapes and type upright.

The browser draws links between layers as dashed arrows. Each line passes through its own caption. A link that skips a layer can go around the outside of the stack. Numbered flows continue across layers.

Arrows on the same side of a node spread out into separate tracks. Wide fans stagger their turns to keep neighboring lines visible at shallow angles. The router can exchange anonymous slots on the same side. Naming a port keeps the attachment fixed, so two arrows using the same named port still meet at that point. The [stack examples](/reference/audit#following-connections-between-layers) show the tradeoff between separation and path length.

The browser tries WebGPU for fills and keeps the outlines, arrows and type in SVG. If the adapter or submission fails, SVG also supplies the fills. The tilt control works in both modes.

The two source editors update independently. If a source is invalid, the affected panel retains the last drawing it could render. The status above the panels identifies the failed operation.

Ordinary `compile` renders the canonical 2D graph. Call `strata` explicitly when you want the independent-plane presentation.

## Compare two source snapshots

```rust
use smarter_diagrams::{compile, model, syntax, spatial, LayoutOptions};
let base = compile("client -> api\napi -> db\n")?;
let proposal = model::lower(&syntax::parse("client -> api\napi -> db\napi -> worker\n"));
let diff = spatial::compare(&base.scene, &proposal, &base.layout, &LayoutOptions::default())?;
let svg = spatial::diff_svg(&diff, 1.0)?;
```

Qualified IDs match entities across snapshots. The union retains removed and added entities, locks unchanged infrastructure to the base layout, and classifies nodes/edges as unchanged, added, removed or modified. Removed entities use amber hatching and a **−** badge; additions use green and **+**. Modified entities carry **~**. The exported SVG includes the same legend, and unchanged nodes keep their base coordinates throughout the morph.

`morph(diff, tau, base_metrics, proposal_metrics)` interpolates geometry, opacity and caller-supplied simulation metrics for `tau` in `[0, 1]`. `0` is the base endpoint and `1` the proposal endpoint. `diff_svg` renders an animation frame.

Intermediate morph frames are display interpolation. The canonical source snapshots receive hard geometry validation; interpolated frames are not independently constrained layouts. This is an embeddable comparison API and browser viewer, not a GitHub App that automatically comments on pull requests.
