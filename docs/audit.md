# Layout and correctness audit

A drawing should let someone follow an arrow from its source to its destination, read the right caption on the way and see the larger structure without tracing every edge. The first pass at the engine often succeeded at keeping rectangles apart while failing that reading test.

![Before and after drawings of a state graph, a scoped workflow and a grid](layout-comparison.png)

## What changed after looking at the drawings

I started from revision `9fe3988`, generated diagrams with fixed random seeds and inspected the rendered SVGs in Chromium. For each problem I tried to identify what a reader might follow incorrectly. I changed the general rule, rendered the same sources again and checked new seeds. I also looked at cases where the revised drawing used more space or more bends. The [generator](../scripts/layout-sample-cases.cjs) contains the seeds. The IDs below are filenames in its review set.

| Example | What made the first drawing hard to read | Result of the next passes |
| --- | --- | --- |
| `93bacd15-grid` | Staggered rows hid the grid. Even adjacent cells needed turns. | The grid has three columns and four rows. All 18 bends disappear and total connector length falls from 3,468 to 970 px. |
| `28098c74-state` | Eight crossings and four caption leaders competed for space in the middle. | The route from Checkout to Ledger and API gives the eye a straight line to follow. No crossings or leaders remain. The drawing has 16 bends, down from 49. |
| `8ab4ffe5-scoped` | A 1,941 × 256 strip forced the reader to zoom out to see all three groups. | The groups occupy 1,040 × 467. Three extra bends remove a crossing and make the captions larger at page width. |
| `1d47b158-fans` | Ten destinations stacked in a single column made it hard to see both ends on screen. | Five destinations fit on each side of the source. The two middle arrows run straight. |
| `5c134da6-spider` | In a compact arrangement around the hub, “update metadata” looked close to a neighboring connection. | Putting incoming arrows on the left and outgoing arrows on the right costs some extra line length. The two incoming arrows run straight and each output caption lines up with the others. |
| `9cb86f33-tree` | The drawing was compact, but the position of each parent gave little indication of the span of its children. | Parents sit over their own branches, with API 9 and API 10 in declaration order. This example grows in both dimensions and takes two extra bends. |
| `145f81bd-dag` | Crossing lines obscured a dense group of shortcuts. | Crossings fall from ten to five and the leader disappears. This remains the hardest drawing to read in the set. |

A late pass used a separate mix of service diagrams with feedback and varying caption lengths. Some captions cleared every collision check yet still looked attached to a nearby vertical line. Measuring distances from the letters, then adjusting the available space and checking each caption again, caught these cases. Another pass checked whether a reply could take a free attachment on the facing side of a node. In one example this reduced a five-turn return to two turns.

I then generated 120 hubs with different terminal shapes, text widths and numbers of branches. Centering each label independently left a visibly uneven column of repeated captions. Now the engine centers them on the span their straight segments have in common, subject to clearance. The [regression](../tests/audit.rs) uses a wider middle worker and a shorter caption. It also checks that two incoming lines stay straight when the opposite side has four to eight branches.

## Measurements

The [1,000-case set](../scripts/layout-sample-cases.cjs) covers 834 distinct sources. Several seeds generate identical grids or other fixed structures. The first batch has 648 examples. I added 288 with fresh seeds and 64 from a [second generator](../scripts/layout-exploration-cases.cjs). I used the later examples to find further problems, so these results describe a regression set. They cannot estimate performance on a random population of user diagrams.

The comparison uses the 999 sources both compilers rendered. One source, [8d238769-mixer](../tests/fixtures/8d238769-mixer.diagram), originally panicked when the ends of a port interval differed by a rounding error. The repaired drawing retains all 19 arrows and 18 captions and has one crossing. Including it gives 31 crossings in 24 drawings. The other 976 drawings have no proper crossings.

| Measure on matching inputs | Original | Revised |
| --- | ---: | ---: |
| Diagrams with a proper crossing | 148 | 23 |
| Proper crossings | 494 | 30 |
| Bends | 10,972 | 8,567 |
| Total connector length in px | 3,185,895 | 2,180,317 |
| Captions needing a leader | 107 | 0 |
| Short interior runs between turns | 183 | 0 |
| Median ratio of longer to shorter side | 2.43 | 1.73 |
| 95th percentile of that ratio | 7.59 | 3.05 |

Crossings declined on 148 matching inputs and increased on none. Bends increased on 295, and 70 used both more bends and more line. The reader benefits when those turns separate crowded branches or bring a long row back into view. The tree above illustrates the cost.

The [measurements](../scripts/layout-audit-metrics.cjs) merge consecutive straight segments before counting intersections. A proper crossing passes through the interior of both strokes. A shared shaft, a pair of elbows meeting like a junction and two branches leaving a common named port are separate cases. A short run measures less than 12 px between two turns. Length is the sum of the distances between route points, rounded per diagram. The comparison includes neither the box outlines nor the curves that round off the corners.

Of the 24 drawings with crossings, 22 have a nonplanar graph even after dropping directions, loops and duplicate edges. I checked this with NetworkX on the endpoints of the emitted routes. For the two planar cases, `63e84d1f-state` and `ff392d79-dag`, each drawing retains a crossing. Sending a short connection around the perimeter would make it harder to follow. The search can miss a better arrangement, including one with no crossings.

## Checks on the algorithms

A pleasing picture can hide a dropped edge or an incorrect constraint. The checks below test those mechanisms separately. The [architecture guide](architecture.md) describes how the passes fit together.

- **Ranking and ordering.** The rank objective charges each edge's weight times its span, with at least one rank between adjacent vertices of the acyclic graph. A [regression](../src/topology.rs) compares the objective with enumeration over all 1,024 subsets of the ten possible forward edges on five ordered vertices. A second check compares transitive reduction with an independent reachability calculation. The tests cover the ranking subproblem. The choice of a feedback edge or of a two-dimensional drawing is still heuristic.
- **Constraints.** [Projection](../src/solver.rs) minimizes displacement subject to the supplied constraints. Combining equal variables can put several bounds on the same pair. Keeping the strongest bound prevents a weaker duplicate from silently admitting overlap. Small independent solutions and known optima check equalities, anchored variables, redundant rows and the sign of active multipliers. A change that joins components must propagate across the whole newly connected system.
- **Placement and routing.** The planner recognizes structures such as trees, rings, grids and splits before trying more general arrangements. A finite budget bounds the compact search. The [router](../src/routing.rs) checks visibility, terminal directions, reversals and bend costs. Seeded comparisons with Dijkstra check the A* route cost on the same visibility graph. An individually shortest path can still conflict with a neighboring arrow. The engine checks the completed drawing again after rerouting.
- **Labels.** The [candidate search](../src/labels.rs) accounts for node outlines, nearby lines and other captions. The cost of polishing a label includes clearance from strokes. A slide value describes distance along the final route. Reusing a fraction from an earlier route can move a caption to a different segment after editing. [Tests](../tests/audit.rs) check membership, clearance, preserved manual positions, cache repair and undo.
- **Projection into a view.** Directed reachability respects port and direction constraints. Contracting a hidden junction keeps the visible endpoints of the original path. [Tests](../tests/projections.rs) cover reversible paths, shared endpoints, focus, named views and the order of playback steps.
- **Simulation.** A lognormal service duration with log-space parameters μ and σ has mean exp(μ + σ²/2). Its reciprocal is the mean service capacity per worker. The [fluid model](../src/simulation.rs) tracks amounts over time intervals so a smaller step cannot duplicate an in-flight delivery. Tests change the step size, restore a snapshot, cut a route and check that drops and retries are counted once.
- **Bounded verification.** The [checker](../src/formal.rs) includes the initial state and tests successive reachable frontiers up to the requested horizon. Truth-table comparisons test satisfiability on small formulas. Budget exhaustion reports an error. A bounded pass says nothing about later steps.

## Reproduce the review

Install the [build prerequisites](verification.md), including Chromium and the Node dependencies. Run these commands from the repository root.

```sh
cargo test --locked --all-features
npm run test:layout-samples -- --review-set --output artifacts/layout-samples-1000
npm run test:layout-quality
npm run test:layout-review
```

Open `artifacts/layout-samples-1000/index.html` to see the gallery and the source files. For a new batch, choose distinct nonzero 32-bit seeds and a separate directory.

```sh
npm run test:layout-samples -- --seeds 0x413d25ab,0x942bbc09 --output artifacts/new-examples
```

The five-round review has a separate baseline and exploration set. I inspected all 220 distinct images in that review and a selection of the larger generated set. I checked the structure at page fit and inspected difficult captions and crossings at readable zoom. The [recorded critiques](layout-quality-review.json) refer to individual SVG hashes. If a hash changes, inspect the actual drawing before updating its review. The confirmation passes establish repeatability. They do not supply aesthetic judgments.

Text measurements depend on font availability. Large graphs can still require pan and zoom. The [verification notes](verification.md) list the browser and integration checks, including which platforms still need hardware testing.
