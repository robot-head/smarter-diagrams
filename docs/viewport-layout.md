# Fitting a diagram to a viewport

Give the engine the size of the **usable rectangle** in CSS pixels. Two screens with the same proportions can need different drawings. A split that reads well on a large display may need a vertical stack, larger type or a different place for a long caption on a phone.

![Two forks share a ledger. Stacking them vertically in a 360 × 640 viewport increases fitted type from 6.1 to 11.2 px and lowers energy from 9,525 to 2,061.](viewport-comparison.png)

Both sides use the same camera. The arrows into the ledger meet the two branches below it at one shared box. The longer “update metadata” caption now fits alongside the middle arrow.

```sh
smarter-diagrams tests/fixtures/viewport/join.diagram --viewport 360x640 -o phone.svg
smarter-diagrams tests/fixtures/viewport/join.diagram --viewport 360x640 --format energy
```

The SVG keeps its original coordinate system, 48 units of padding on each side and 32 above and below. The CLI uses the viewport to choose geometry. It does not force the exported image to that pixel size. With no viewport, the engine uses the existing reference height of 450 and `target_aspect_ratio`, which defaults to 1.6.

## Measuring and fitting

In Rust, pass `LayoutOptions { viewport: Some(Viewport { width: 360., height: 640. }), ..Default::default() }`. Both dimensions must be finite and at least one pixel. Use `view.fit(render::bounds(&d.scene, &d.layout))?` to get a centered rectangle and a uniform zoom. The rectangle stores its **center** in `x` and `y`. For an SVG viewBox, use its left and top edges.

In a browser, measure a host with its own width and height. Remove padding, borders and space used by the controls. The [Playground](../web/diagram-viewport.js) measures the host independently of the SVG. The initial view has a minimum readable zoom and permits panning. **Fit** shows the whole drawing at up to 100%. Dragging and manual zoom keep their current camera until Fit is requested. The downloaded SVG always retains the print margins.

```js
const viewport = { width: 360, height: 640 };
const doc = WasmDocument.new_with_options(source, JSON.stringify({ viewport }));
try {
  let drawing = doc.svg();
  // At the end of a resize, ask whether the geometry changed.
  if (doc.set_viewport(960, 600)) drawing = doc.svg();
  const { total } = JSON.parse(doc.energy_json());
  console.log(drawing, total);
} finally {
  doc.free();
}
```

For a live embed, load `web/embed.js` and place `web/screen-fit.js` beside it. Use `<smarter-diagram fit style="height:60svh">` to opt in. Without `fit`, the element keeps its natural height.

### Fitted type

For each axis, let `s` be the allocated screen span, `b` the full SVG span and `p` its total print padding. The [screen camera](../web/screen-fit.js) and [Rust implementation](../src/layout/viewport.rs) use the same calculation.

```text
gutter = min(12, 0.04 × s)
extent = min(b / s, max(0, b − p) / (s − 2 × gutter))
zoom   = 1 / max(1, extent_x, extent_y)
type   = font_size × zoom
```

The camera spends only available print padding, retaining the full margin if it is already smaller than the gutter at the fitted scale. One zoom applies on both axes. This prevents stretched shapes or letters. The limiting text size is the caption size, or the node title size on an unlabeled diagram.

## Comparing the work

The [energy calculation](architecture.md#layout-energy) measures wire length, bends, crossings, detours, direction, captions, frame and movement. On a measured screen, the frame term uses the extents above. It includes a small preference for balanced placement. Each box or caption contributes mass proportional to the square root of its area. The scorer uses the squared average horizontal and vertical offsets and their mixed moment, relative to the unpadded frame. Lengthening an empty line is an expensive way to fill space. For inline captions, covering more of a straight shaft costs more.

The solver retains the original arrangement. It compares **finished** candidates at the same screen dimensions and again using a 450 px high reference page with that screen's aspect. It checks both totals against the original. Extra wire can pay for clearer attachments, but a candidate may not add bends, crossings, shared runs, touching elbows, tiny jogs, inward-facing paired captions, detour cost or direction cost. A blocked or detached caption or a callout cannot migrate to another edge. The engine checks identities even when the words repeat.

A candidate must also preserve fitted text size with either the full print margins or the trimmed screen margins. If extra line breaks do not address an attachment problem, they have to buy at least 0.35 CSS px of type. Among the survivors, the lowest viewport energy wins. Larger text and better balance break ties. This is a bounded search. A difficult graph can still need zoom and pan.

## How the engine finds alternatives

1. **Keep a small set of arrangements.** Start with the ordinary drawing. Try the existing boxes with larger type or clearer captions. When needed, compare portrait, square and measured layouts. They share the diagram's shape budget. A dense graph can spend most of that budget on the original ordering. Even a few remaining steps can produce a different initial ordering. The engine sets aside up to four steps for axis exchange and caption wrapping.
2. **Join stages at one shared node.** The [stage solver](../src/layout/stages.rs) recognizes a succession of transfers and split/join stages with one box per arm. It tries rightward and downward flow while keeping text upright. At a shared junction it compares reaches on all four sides and an estimate of bends and length for a common exit face. It keeps up to eight profiles and routes up to three finalists for each spacing. Port allocation, full routing, caption placement and validation happen before selection.
3. **Reuse good paths.** A narrow screen can benefit from exchanging rows and columns in a wide graph. The engine exchanges the implied port faces, keeps shapes upright and rebuilds all ports and routes. It checks the spacing again after growing a face for multiple arrows. Independent short paths can also share rows or columns. A transfer can place its inputs and outputs on the same side of a vertical chain, with space for the middle arrows to stay straight. The nested turns clear the widest box in the column. When a hub serves only a single column of neighbors, it can grow to reach more of the middle arrows. It uses only the height those arrows require.
4. **Spend slack on a specific label.** Move a caption and its attachment dot together along a straight portion of its route. Check the actual arc fraction and clearance to neighboring lines. If necessary, open space in the non-limiting dimension and place the labels again.
5. **Shorten the limiting axis.** Project the clearances of boxes, bends and captions onto that axis. Overlapping projections form bands that must move together. Contract the free intervals only as far as the other axis or 100% zoom allows. When several labels share a limiting strip, try a break in the phrases that block it. Unrelated captions keep their wording and layout.

In [this example](../tests/fixtures/viewport/nested.diagram), there are no bends to remove. Four columns of boxes already use straight routes. The solver tries two columns, keeping all eight titles upright. Longer vertical runs leave enough space for the horizontal “resume” labels and their dots. The fitted captions grow from 5.3 to 12.3 px. Energy falls from 10,127 to 522.

![A short, wide drawing and its two-column alternative in the same 360 × 640 viewport. Both have ten straight connections.](viewport-columns-comparison.png)

## Resizing and edits

The camera follows a resize immediately. After 120 ms without another resize, the viewer calls `Document::set_viewport` through Wasm. This call updates the options and returns whether a redraw is needed. The viewer retains a traced caption or a focused node at the previous screen position as far as the available scroll range permits.

The document caches alternatives for the current scene, with one exploration per portrait, near-square or landscape range. Each resize rescores them at the **exact** dimensions. When the current drawing is still eligible, the solver keeps it through small fluctuations. Below 0.35 px of text gain, a switch must save 1.5% of its energy plus a movement charge capped at one bend. A change that would violate the original quality gates cannot use this tolerance.

The cache belongs to the document, outside the serialized layout and the undo stack. Edits, undo and redo replace it. When an incremental edit keeps the current arrangement, that drawing becomes the baseline for the next resize. It may stay in place if a fresh layout would add a bend or raise energy. Resizing changes neither source nor revision. A stateless `compile_with` can also accept previous geometry, but repeated live resizes benefit from reusing one document.

Broad exploration is restricted to eligible diagrams with 3–64 nodes, up to 128 edges and no authored layout rules. Stage composition and axis exchange require at most 32 nodes, ordinary shapes and free ports. A fan with exactly one pinned hub can be fitted and then translated back to its pin. Groups, authored placements, explicit port faces and manual routes keep their normal constraints. The engine still validates the completed layout.

## Results on generated diagrams

The two generators below produced 370 distinct diagrams. Each pair compares the ordinary layout with a fresh viewport layout under the same camera. The table gives median fitted caption sizes in CSS pixels. The last three columns count diagrams. A lower score means viewport energy fell by more than 0.01.

| Content size | Median type before → after | Gained ≥0.5 px | Lower score | Below 9 px before → after |
| --- | ---: | ---: | ---: | ---: |
| 360 × 640 | 6.57 → 8.82 | 262 | 301 | 313 → 195 |
| 680 × 500 | 12.64 → 13.74 | 253 | 207 | 10 → 7 |
| 720 × 450 | 12.91 → 13.69 | 235 | 195 | 6 → 6 |
| 1280 × 800 | 16.00 → 16.00 | 152 | 20 | 0 → 0 |

Across all 1,480 pairs, neither energy score increased and fitted type never shrank. On a large screen the type can grow within existing boxes at the same score. On a phone the median projected area rose from 27.2% to 43.7%. That measurement includes whitespace between features and excludes the export margins. A dense workflow can still require panning to read comfortably.

### Time to solve and resize

On a shared Linux host, the median native release solve rose from 19.3 ms to 80.7 ms. The 95th percentile rose from 1.30 s to 2.48 s. Dense graphs are expensive. The slowest fresh viewport solve took 8.96 s. Both generators ran concurrently with other checks, so these timings describe this run and can vary with load.

Rescoring cached layouts after a one-pixel resize took 3 µs at the median and 7 µs at the 95th percentile. One of 1,480 trials switched layouts once and none switched back and forth. Those times exclude browser painting and the 120 ms debounce. Entering another range of aspect ratios for the first time can require more routing.

## Reproducing the comparison

```sh
node scripts/viewport-cases.cjs | cargo run --release --locked --example viewport-audit > viewport.jsonl
node scripts/viewport-cases.cjs --workflows | cargo run --release --locked --example viewport-audit > workflows.jsonl
```

The [generator](../scripts/viewport-cases.cjs) selects 226 distinct diagrams across 15 families from 16 fixed seeds. The second command uses a separate generator to produce 144 workflows across 12 families. It varies declaration order, repeated text and node shapes. The [audit](../examples/viewport-audit.rs) also accepts a JSON array of objects with `id` and `source` fields on standard input. It compares a default solve with a fresh viewport solve under the same shape budget. Both use the same fitted camera. It verifies both energies, type size, route reuse on replay and the state budget, then times a one-pixel resize. It also returns to the original width twice to check for oscillation. Each output line describes one diagram at one size. Times are in microseconds. A default timing is repeated across the four sizes for a given input.
