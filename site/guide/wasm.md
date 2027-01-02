# WebAssembly

The browser uses the same Rust compiler and structured editing APIs. It needs a static HTTP(S) server that serves `.wasm` as `application/wasm`; opening the HTML through `file://` is unsupported.

## Build both bundles

```sh
cargo install wasm-bindgen-cli --version 0.2.130 --locked
npm ci
scripts/build-wasm.sh --install-toolchain
scripts/build-wasm.sh core
scripts/build-wasm.sh runtime
python3 -m http.server 8765 --bind 127.0.0.1
```

Open `http://127.0.0.1:8765/web/`. The checked-in Cargo lockfile and wasm-bindgen CLI versions must match. Generated packages are build artifacts under `web/pkg` and `web/pkg-runtime`.

## Initialize and edit

```js
import init, { WasmDocument, render_svg } from './pkg/smarter_diagrams.js';
await init();

const document = new WasmDocument('client -> api: HTTPS\n');
document.replace_source(document.revision(), 'client -> api: JSON\n');
document.edit(document.revision(), JSON.stringify([
  { PinNode: { node: 'api', pin: { AbsoluteGrid: { x: 15, y: 0 } }, size_lock: null } }
]));
console.log(document.source(), document.svg());
document.undo();
document.free();
```

`revision()` is a JavaScript **BigInt**, because the Rust revision is `u64`. Pass it directly back to `edit` and `replace_source`; convert it to a string before JSON serialization. Call `free()` when a document is no longer needed.

## Core exports

| Export | Result |
| --- | --- |
| `render_svg(source)` | SVG string |
| `layout_json(source)` | JSON string containing geometry |
| `edit_source(source, operations_json)` | New source after a typed operation batch |
| `WasmDocument` | Stateful source, revision, SVG, edits and undo/redo |
| `document.energy_json()` | [Layout energy](/language/layout#layout-energy) for the current snapshot, including movement after an edit |

`WasmDocument` also exposes `focus_svg(node, hops)`, `steps_json()`, `step_svg(name, theme_or_base16)`, `svg_themed(theme_or_base16)`, `flows_json()` and `flow_frame_svg(id, step)`. Flow steps are zero-based. JSON payloads use the Rust types' Serde representation. Errors cross the boundary as JavaScript exceptions.

Measure the content area of a fixed host after subtracting controls, padding and borders. Pass its dimensions in CSS pixels to `new_with_options`. On resize, update the scale immediately. Once the size settles, call `doc.set_viewport(width, height)`. A return value of `true` means the routes or lettering changed and the viewer needs a new SVG. Resizing preserves the source revision and undo history. Use `target_aspect_ratio` if only the proportions are known.

Use `new_with_options` to override individual weights. This example doubles the cost of length. The other weights keep their defaults.

```js
const options = { viewport: { width: 360, height: 640 }, weights: { length: 3 } };
const doc = WasmDocument.new_with_options('client -> api: HTTPS\n', JSON.stringify(options));
try {
  const { total, components } = JSON.parse(doc.energy_json());
  console.log(total, components.wire, components.captions);
} finally {
  doc.free();
}
```

Use `document.set_theme("solarized-dark")` to keep a display palette across renders, focus, flow playback and new drag previews. It accepts a built-in name or Base16 text. Use `document.set_theme("auto")` to return to the source theme. A palette change leaves the revision and undo history intact. An invalid preset leaves the previous palette in place.

For a temporary reading view, keep the existing SVG mounted and rescale it to the new dimensions. On a phone the Playground does this when you choose **Expand**. **Back to editor** restores the controls. The document, undo history and layout energy stay intact.

For continuous dragging, call `const preview = document.begin_drag()`, `preview.update(drags_json)` and display `preview.svg()`. Commit with `document.commit_drag(preview)`, then `preview.free()`. Failed updates retain the last valid preview and prevent commit until a valid update succeeds. Dropping commits the displayed layout. `preview.settle()` validates without changing the image. The one-shot `document.drag(drags_json)` performs one update and commit. Pass positions in canvas pixels and apply any desired snapping before the update.

For direct caption editing, use `preview.update_label(edge_id, x, y)` with a pixel-coordinate center, then commit with `document.commit_drag(preview)`. `preview.reset_label(edge_id)` restores automatic placement. Both operations preserve node and route geometry and use the same cancellation/history rules. The Playground updates SVG objects in place and reuses valid caption solutions during node motion to avoid rebuilding the canvas each frame.

## Drop-in `<smarter-diagram>` embed plugin

`web/embed.js` registers a zero-dependency `<smarter-diagram>` Custom Element that lazy-initializes the core Wasm bundle once per page and renders inside an isolated shadow root:

```html
<script type="module" src="/demo/embed.js"></script>

<smarter-diagram theme="catppuccin-mocha" step="step2">
  client -> api: HTTPS
  api -> cache: Redis
  api -> db: SQL
  step step1 { include client -> api }
  step step2 { include api -> cache }
</smarter-diagram>

<!-- Or load an external .diagram file -->
<smarter-diagram src="/examples/architecture.diagram" theme="solarized-dark"></smarter-diagram>
```

Supported attributes include `src`, `theme` (built-in or Base16 YAML/JSON), `view`, `step`, `focus`, `hops`, `fit` and `wasm-url`.

For a responsive embed, give the host an independent height and add `fit`. Ship `screen-fit.js` beside `embed.js`. The default embed still grows to the height of the exported drawing.

```html
<smarter-diagram fit style="display:block;height:60svh">
  client -> api: HTTPS
  api -> db: SQL
</smarter-diagram>
```

## Lazy runtime exports

The separate runtime bundle adds `WasmSimulation`, `check_safety(model_json, invariant_json, horizon)`, `stack_json(source, theta)` and `branch_diff_svg(base, proposal, tau)`. It also enables document verification methods `verify(zone, system_json, horizon)` and `verification_results()`.

Import and initialize the runtime package only when needed. The demo's module worker ticks simulation at 60 Hz, keeping it off the authoring thread. Use [simulation](/runtime/simulation), [verification](/runtime/verification), and [spatial tools](/runtime/spatial) for data models and limits.

## Hosting

All assets use paths relative to their HTML or JavaScript modules, including worker imports. The GitHub Pages build publishes both bundles under this project's subdirectory. No server endpoint, API key or telemetry upload is needed for the playground. Browsers without a usable WebGPU device use SVG for the stratum geometry layer.
