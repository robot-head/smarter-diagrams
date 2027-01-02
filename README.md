# Smarter Diagrams

A Rust library for diagrams authored in text, with a lossless Rowan syntax tree, source-preserving canvas edits, deterministic orthogonal layout, and native/Wasm integrations.

[Documentation](https://robot-head.github.io/smarter-diagrams/) · [Live playground](https://robot-head.github.io/smarter-diagrams/playground.html) · [Rust API](https://robot-head.github.io/smarter-diagrams/api/smarter_diagrams/index.html)

```text
client -> gateway: HTTPS
gateway -> auth: JWT
auth -> postgres: SQL
```

![Generated architecture example](docs/example.svg)

## Use the library

The source is available on GitHub; this version is not published to crates.io.

```toml
[dependencies]
smarter-diagrams = { git = "https://github.com/robot-head/smarter-diagrams", branch = "main" }
```

```rust
let diagram = smarter_diagrams::compile("client -> gateway: HTTPS\n")?;
std::fs::write("diagram.svg", diagram.to_svg())?;
```

For incremental work, keep a `Document` or pass a prior `Layout` to `compile_with`. Document edits are version checked, compiled atomically, and recorded as one undo step. Failed edits leave the current snapshot unchanged.

```rust
use smarter_diagrams::{Document, edit::{DiagramEditOp, PinExpr, Placement}};

let mut doc = Document::new("client\ngateway\n")?;
doc.edit(doc.revision(), &[
    DiagramEditOp::PinNode {
        node: "gateway".into(),
        pin: PinExpr::AbsoluteGrid { x: 16, y: 0 },
        size_lock: None,
    }
], Placement::Auto)?;
assert!(doc.source().contains("@pin(grid: 16, 0)"));
assert!(doc.undo());
```

## Progressive notation

Ports support free attachment, fixed sides, clockwise order, proportional offsets, and named grid slots. A grid unit is 16 px; pins locate node **centroids**.

```text
prod: Production {
  gateway.E -> broker.W@0.25: publish
  worker.S(order: 1) -> postgres#id: write
  postgres: Ledger [shape: sql_table] {
    port id: uuid [side: W, pos: 1]
  }
}
kms: Key service
zone pci "PCI scope" around [prod.postgres, kms] {
  padding: 1.5g
  tint: oklch(0.72 0.14 35 / 0.12)
}
@layout {
  kms @pin(grid: 32, 8)
}
```

Containers own their children. Zones, alignments, distributions and flows reference entities without reparenting them. Qualified IDs and lexical scope resolve references. Named grid slots must be declared; a side-qualified named port such as `broker.E#orders` is inferred. Edge chains and `->`, `<->`, `--`, `==>` are supported.

`view name { include gateway -> auth -> * }` projects a canonical model. `@layout(name)` selects an alternate layout through `LayoutOptions::variant`. See [the complete example](examples/architecture.diagram) and [architecture notes](docs/architecture.md).

The [layout audit](docs/audit.md) explains the tradeoffs in the drawings and how to reproduce the 1,000 generated examples. Run `npm run test:layout-samples` for a smaller gallery with sources, SVGs and Chromium contact sheets.

## Why the engine chooses a layout

The engine compares the work of drawing and reading the entire diagram. It tries to shorten connectors and remove bends while keeping captions easy to trace, avoiding crossings and preserving familiar positions after edits. Pins and clearance rules remain hard constraints. The [energy breakdown](docs/architecture.md#layout-energy) explains the bounded search and its limits.

Give the engine the available width and height with `--viewport 360x640` or `LayoutOptions.viewport`. It can [stack two forks at their shared junction](docs/viewport-comparison.png), put a short chain in [one column on a phone](docs/portrait-comparison.png) or move [two labels outside a pair of arrows](docs/reader-comparison.png). The [viewport guide](docs/viewport-layout.md) explains how the engine compares fitted type and energy, what it caches on resize and how to reproduce the comparisons.

In the Playground, choose **Fit** to see the whole drawing. On a phone, **Expand** gives the diagram the space normally used by the editor. Tap a caption to [highlight its line and both ends](docs/mobile-comparison.png), then use **Zoom to line** where available. If the reader falls below the expanded canvas, choose **Line details**. With the canvas focused, **Shift + ← / →** steps through captions, **Enter** frames the connection and **Escape** returns. Browser text adjustments leave the downloaded SVG and its energy score unchanged.

When only the proportions are known, set `target_aspect_ratio` in Rust or Wasm. Without a viewport, exports retain the usual reference frame. See [three complete layouts](docs/audit.md#fitting-branches-and-labels-to-the-page) and [two close-ups of label placement](docs/attachment-comparison.png).

For a [seven-node example](tests/fixtures/5d96c045-dag.diagram), compare the same source with and without candidate exploration. The default search finds a placement with eight straight connections.

```sh
smarter-diagrams tests/fixtures/5d96c045-dag.diagram --format energy --no-explore-candidates
smarter-diagrams tests/fixtures/5d96c045-dag.diagram --format energy
```

Open **Layout energy** below the Playground canvas to see which terms contribute most to the current score. In Rust, call `diagram.energy(&options)?` with the options used to compile it. In the browser, `JSON.parse(doc.energy_json())` reads a `WasmDocument` without changing its undo history.

For a side-by-side comparison, run `npm run audit:energy` and open `artifacts/layout-energy/index.html`. The [full review](docs/audit.md#reproduce-the-review) covers 1,624 pairs, including cases where keeping the branches in order costs extra bends.

## CLI and editors

```sh
cargo install --path . --features export
smarter-diagrams examples/architecture.diagram -o architecture.svg
smarter-diagrams tests/fixtures/viewport/join.diagram --viewport 360x640 -o phone.svg
smarter-diagrams examples/architecture.diagram --format png -o architecture.png
smarter-diagrams examples/architecture.diagram --format pdf -o architecture.pdf
smarter-diagrams examples/architecture.diagram --view request_only --format check
smarter-diagrams mcp
```

Input defaults to stdin. Formats include `svg`, `json`, `energy`, `check` and `lint`. The optional `export` feature adds `png`, `pdf`, `gif` and `apng`. `edit --operations JSON` accepts the typed edit algebra and emits the resulting source. The MCP stdio server exposes open, render, revision-checked edit and lint tools with explicit JSON schemas.

The [VS Code adapter](extensions/vscode) provides a live visual preview, diagnostics and atomic structured edits. Configure `smarterDiagrams.binary` after installing the CLI. The [Neovim adapter](extensions/neovim) opens a loopback browser preview and refreshes it as the buffer changes:

```lua
vim.opt.runtimepath:append('/path/to/smarter-diagrams/extensions/neovim')
require('smarter_diagrams').setup({ binary = 'smarter-diagrams' })
-- :DiagramPreview
```

Neovim 0.11+ and Node are required for that preview transport.

For static publishing in [Hugo](https://gohugo.io/), the [Hugo codeblock plugin](extensions/hugo) renders ```` ```diagram ```` and ```` ```smarter-diagrams ```` fences either as zero-JS build-time SVGs (`node extensions/hugo/scripts/prerender.mjs`) or in-browser via WebAssembly.

### Domain demonstrations

Three runnable Rust examples pair `.diagram` models with simulation, SAT safety checking, temporospatial strata, and OpenTelemetry trace reconciliation:

```sh
cargo run --locked --all-features --example kube_operator_reconcile
cargo run --locked --all-features --example nmts_fragment
cargo run --locked --all-features --example grafana_service_graph
```

## Wasm and executable extensions

```sh
cargo install wasm-bindgen-cli --version 0.2.130 --locked
npm ci
scripts/build-wasm.sh --install-toolchain
scripts/build-wasm.sh core
scripts/build-wasm.sh runtime
python3 -m http.server 8765 --bind 127.0.0.1
# Open http://127.0.0.1:8765/web/
```

The core bundle provides rendering, layout JSON, typed edits, document snapshots, undo/redo, canvas gestures and causal focus. The runtime bundle is loaded separately for queue simulation, bounded verification, strata and Spatial Git. The browser examples include a 60 Hz simulation worker, load control, connector cuts, a WebGPU stratum renderer with flat SVG typography, and a branch morph viewer.

Rust modules expose:

| Module | Capability |
| --- | --- |
| `syntax`, `model` | Lossless CST, typed views, scoped relational IR and source origins |
| `edit`, `document` | Atomic patches, semantic gestures, revisions and undo/redo |
| `topology`, `solver`, `routing`, `labels` | Bounded cyclic search, VPSC, orthogonal routes, labels and autodiff polish |
| `views` | Canonical projections, intersecting lenses, fisheye compaction, C1 zoom and attention cones |
| `simulation` | Fluid queues, bounded capacity, workers, delayed retries and edge cuts |
| `drift` | OTLP parent/child edges, code bindings, phantom hydration, promotion and CI boundary checks |
| `formal` | Finite-state SAT checking through horizon 12 and counterexample frames |
| `spatial` | Independent strata and stable branch union/morph layouts |
| `lint`, `mcp` | Heuristic findings, a caller-supplied visual critic and MCP tools |

Optional features are `export`, `code-bindings` (Tree-sitter Rust symbols), `verification` (continuous document checking), `wasm`, and `wasm-runtime`. External telemetry and VLM transport are supplied by the embedding application; the library itself makes no network calls.

## Validation and limits

```sh
cargo fmt --check
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo test --locked --all-features
cargo bench --bench pipeline
npm ci
node scripts/browser-test.cjs
node scripts/browser-benchmark.cjs
node scripts/measure-wasm.cjs
```

[Performance measurements](docs/performance.md) distinguish cold layout from incremental queries. Search and polish have explicit budgets; a bounded search retains a feasible incumbent. Geometrically inconsistent pins/size locks produce diagnostics. Intermediate Spatial Git animation frames interpolate geometry; canonical compiled layouts receive hard geometry validation.

The implementation uses its own bounded macro-placement search, active-set/dual projection, forward autodiff and query memoization. It does not depend on domus, ELK, Rose or Salsa. [RFC-001](docs/requirements/RFC-001.txt) is the supplied architectural blueprint; [the issue map](docs/github-plan.json) records implementation and validation evidence.
