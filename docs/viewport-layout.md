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

### Reading one connection

Tap or click a caption to pin its line and endpoint outlines. On a focused canvas, use **Shift + ← / →** to choose the previous or next labeled connection. Press **Enter** to frame the line and **Escape** to return. The [line reader](../web/connection-reader.js) matches the edge ID, so two arrows with the same words remain distinct. It displays the original caption at 18 CSS px and endpoint names at 16 px. Repeated endpoint names include their source identifiers.

**Zoom to line** aims for 12 px while keeping both complete endpoint shapes and the whole route visible. A long return can limit the gain. **Show whole line** can also bring clipped endpoints back into view. The reader uses empty space below the drawing when it fits and otherwise sits below the viewport. **Back to diagram** restores the previous zoom and pan. If the viewport changes while a line is framed, the reader keeps both ends in view. Returning to a fitted diagram uses the new dimensions.

In [this example](../tests/fixtures/viewport/repeated.diagram), four connections say “flush cache”. The editor leaves 348 × 547 CSS px for the drawing in a 390 × 844 window. A vertical arrangement and a taller Checks box let the engine remove 15 bends. Native fitted text grows from 3.91 to 8.09 px. The browser finds enough clearance for 9.25 px. Selecting the line from Checks to Topic 1 highlights that arrow and both shapes. Zooming keeps the selected connection visible, even if parts of other branches leave the frame.

![The same 25 connections before and after fitting, then a close view of Checks to Topic 1. Layout energy drops from 21,485 to 3,591. The reader shows “flush cache” at 18 px.](mobile-comparison.png)

### What the browser can change

The responsive viewer and fitted embed can enlarge plain SVG type when the smallest text would be below 9 px. The viewer measures lettering in the browser and tests each proposed size against nearby words, outlines, symbols, arrowheads, stems and curved paths. A generated inline caption has an explicit cutout in its own line. Only the exposed parts of that line count.

**Fit** always shows the entire drawing. If a tight label keeps the common size below 9 px, the viewer tries a second size up to 10% larger for titles and captions with room to spare. Each text block must still clear its neighbours. When a larger caption approaches another line, the viewer looks for a small shift that keeps the caption closer to its own attachment mark. The mark stays on its original line. The public layout energy and downloaded SVG use the engine's native lettering.

The browser caps enlargement at 36%. It skips the adjustment on drawings with more than 160 text blocks or 128 routes, on text with existing transforms, and on diagrams with flow paths, planes or zones. For plain left-to-right ASCII it can use individual glyph measurements. For other scripts it keeps the more conservative SVG bounds. The opening camera has its own limit of 256 text blocks. Above that limit the initial zoom uses the usual floor.

On a coarse pointer the initial zoom starts at the larger of Fit and 55%. The camera first measures lettering at Fit. If the enlarged words still need more room, it keeps that lettering and zooms only as far as needed for reading. When the native font already meets the target, the camera can zoom back out to show more of the drawing. On a panning view it may also trim up to six pixels of blank margin on each side. It keeps fully visible features and up to six pixels of their edge clearance. When a caption is cut off at the right or bottom, the camera can shift by up to 16 px to show the entire phrase. It uses only spare space and leaves six pixels clear at both ends. It can add at most 16 px to the total pan range and cannot introduce a new scrolling axis. These are checks against the same geometry at the original opening zoom. The starting view can still require panning. Nine pixels is a comparison threshold. A reader may still need larger type.

In a narrow Playground window, **Expand** hides the editing controls and gives their space to the drawing. The viewer measures the new frame and keeps the same nodes, routes, selection and manual zoom. This temporary resize skips the solver. While expanded, a swipe pans the drawing even if **Move nodes** was enabled. If the selected connection's reader is below the screen, the hint row shows its caption and a **Line details** shortcut. Use it to reach the full text without changing the scale or layout. If that scroll hides an endpoint, **Show whole line** can bring the diagram back at the same scale. Choose **Back to editor** to restore the controls. **Escape** first dismisses a selected connection and then returns to the editor. An embedded Playground keeps the size given to it by its host.

## Comparing the work

The [energy calculation](architecture.md#layout-energy) measures wire length, bends, crossings, detours, direction, captions, frame and movement. On a measured screen, the frame term uses the extents above. It includes a small preference for balanced placement. Each box or caption contributes mass proportional to the square root of its area. The scorer uses the squared average horizontal and vertical offsets and their mixed moment, relative to the unpadded frame. Lengthening an empty line is an expensive way to fill space. For inline captions, covering more of a straight shaft costs more.

The solver retains the original arrangement. It compares **finished** candidates at the same screen dimensions and again using a 450 px high reference page with that screen's aspect. It checks both totals against the original. Extra wire can pay for clearer attachments, but a candidate may not add bends, crossings, shared runs, touching elbows, tiny jogs, inward-facing paired captions, detour cost or direction cost. A blocked or detached caption or a callout cannot migrate to another edge. The engine checks identities even when the words repeat.

A candidate must also preserve fitted text size with either the full print margins or the trimmed screen margins. If extra line breaks do not address an attachment problem, they have to buy at least 0.35 CSS px of type. The solver first minimizes viewport energy. In the final reading pass, a secondary preference for shorter worst-case routes, consistent answers and unambiguous captions can decide close calls. The ranking penalty stays below the smaller of 1.5% of the score and a quarter of the cost of a bend. When two captions face each other, the solver can try moving one to the opposite side of its line. Across these moves the rank can rise by at most 0.3% or 4% of a bend, whichever is smaller. The layout must still beat the entry to the reading pass on energy. Neither preference changes the reported energy formula. This is a bounded search. A difficult graph can still need zoom and pan.

## How the engine finds alternatives

1. **Keep a small set of arrangements.** Start with the ordinary drawing. Try the existing boxes with larger type or clearer captions. When needed, compare portrait, square and measured layouts. They share the diagram's shape budget. A dense graph can spend most of that budget on the original ordering. Even a few remaining steps can produce a different initial ordering. The engine sets aside up to four steps for axis exchange and caption wrapping. For a graph with competing branch or return arrangements it can also share up to one sixteenth of the ordering budget with the reading pass.
2. **Join stages at one shared node.** The [stage solver](../src/layout/stages.rs) recognizes a succession of transfers and split/join stages with one box per arm. It tries rightward and downward flow while keeping text upright. At a shared junction it compares reaches on all four sides and an estimate of bends and length for a common exit face. It keeps up to eight profiles and routes up to three finalists for each spacing. Port allocation, full routing, caption placement and validation happen before selection.
3. **Reuse good paths.** A narrow screen can benefit from exchanging rows and columns in a wide graph. The engine exchanges the implied port faces, keeps shapes upright and rebuilds all ports and routes. It checks the spacing again after growing a face for multiple arrows. Independent short paths can also share rows or columns. A transfer can place its inputs and outputs on the same side of a vertical chain, with space for the middle arrows to stay straight. The nested turns clear the widest box in the column. When a hub serves only a single column of neighbors, it can grow to reach more of the middle arrows. It uses only the height those arrows require.
4. **Spend slack on a specific label.** Move a caption and its attachment dot together along a straight portion of its route. Check the actual arc fraction and clearance to neighboring lines. If necessary, open space in the non-limiting dimension and place the labels again.
5. **Shorten the limiting axis.** Project the clearances of boxes, bends and captions onto that axis. Overlapping projections form bands that must move together. Contract the free intervals only as far as the other axis or 100% zoom allows. When several labels share a limiting strip, try a break in the phrases that block it. Unrelated captions keep their wording and layout.

In [this example](../tests/fixtures/viewport/nested.diagram), there are no bends to remove. Four columns of boxes already use straight routes. The solver tries two columns, keeping all eight titles upright. Longer vertical runs leave enough space for the horizontal “resume” labels and their dots. The fitted captions grow from 5.3 to 12.3 px. Energy falls from 10,127 to 522.

![A short, wide drawing and its two-column alternative in the same 360 × 640 viewport. Both have ten straight connections.](viewport-columns-comparison.png)

### The final reading pass

When native fitted type is below 9.5 px, the [reading pass](../src/layout/viewport/reading.rs) compares further proposals against the best fitted candidate. A replacement must lower screen energy, avoid increasing reference energy, keep work outside the frame and caption cost at or below their previous values, and pass the geometry and attachment checks. Below 9 px it must also gain 1% in type size or cross 9.01 px. It may never reduce type.

* The branch planner uses the number of columns needed by each subtree to choose a vertical continuation. Shared children, independent leaves and parallel transfers can occupy aligned rows. For [two hubs connected through an intermediate step](../tests/fixtures/viewport/twin-hubs.diagram), it can pair rows on both sides while leaving the space nearest the transfer open for a return. The planner accounts for title and caption widths, stubs and attachment marks before routing. Stacked groups keep their headers and child padding.
* The spacing solver projects nodes, straight runs and label rectangles onto one axis. If objects share a band and have spare clearance `g`, their translations obey `d[left] − d[right] ≤ g`. The shortest path between the two frame boundaries bounds the removable width. Averaging the placements from both ends avoids packing everything against one edge. A negative cycle rejects infeasible extra clearance. The second axis is then reconsidered.
* A reciprocal pair can have two tracks with the captions on the outside. A self-loop can try each free face. A strongly connected group can fold down one column and back up another, with space for return routes around the outside. Exchanging the axes of an existing drawing keeps the words upright and rechecks each lane. When two boxes are [diagonally separated](../tests/fixtures/viewport/diagonal.diagram), a single elbow can replace a staircase if its ports are free and it clears the other routes. If the turned layout wins but still fits below 9 px, the engine keeps the original orientation in contention when enlarging its lettering could reverse the decision.
* The engine tries native captions up to 17.5 units, with node titles one unit larger. It can selectively grow a face to fit the words. The optional serialized field `typography.extra_half_steps` counts half-unit increments above 16. Older layouts default to zero. In Rust, use `..Default::default()` in a `Typography` literal when you do not need to set all fields.

## Resizing and edits

The camera follows a resize immediately. After 120 ms without another resize, the viewer calls `Document::set_viewport` through Wasm. This call updates the options and returns whether a redraw is needed. The viewer retains a traced caption or a focused node at the previous screen position as far as the available scroll range permits.

The document caches alternatives for the current scene, with one exploration per portrait, near-square or landscape range. Each resize rescores them at the **exact** dimensions. When the current drawing is still eligible, the solver keeps it through small fluctuations. Below 0.35 px of text gain, a switch must save 1.5% of its energy plus a movement charge capped at one bend. The original quality checks still apply. For changes of one CSS pixel or less on each axis, a replacement also has to pass at the previous size. This avoids alternating between two layouts when a soft break barely earns its space. If neither layout qualifies on both sides, the engine can fall back to the original.

The cache belongs to the document, outside the serialized layout and the undo stack. Edits, undo and redo replace it. When an incremental edit keeps the current arrangement, that drawing becomes the baseline for the next resize. It may stay in place if a fresh layout would add a bend or raise energy. Resizing changes neither source nor revision. A stateless `compile_with` can also accept previous geometry, but repeated live resizes benefit from reusing one document.

Broad exploration is restricted to eligible diagrams with 3–64 nodes, up to 128 edges and no authored layout rules. Stage composition and axis exchange require at most 32 nodes, ordinary shapes and free ports. A fan with exactly one pinned hub can be fitted and then translated back to its pin. Groups, authored placements, explicit port faces and manual routes keep their normal constraints. The engine still validates the completed layout.

## Results on generated diagrams

The two generators below produced 370 distinct diagrams. Each pair compares the ordinary layout with a fresh viewport layout under the same camera. The table gives median fitted caption sizes in CSS pixels. The last three columns count diagrams. A lower score means viewport energy fell by more than 0.01.

| Content size | Median type before → after | Gained ≥0.5 px | Lower score | Below 9 px before → after |
| --- | ---: | ---: | ---: | ---: |
| 360 × 640 | 6.57 → 11.05 | 357 | 353 | 313 → 54 |
| 680 × 500 | 12.64 → 13.76 | 266 | 214 | 10 → 0 |
| 720 × 450 | 12.91 → 13.69 | 244 | 201 | 6 → 0 |
| 1280 × 800 | 16.00 → 16.00 | 152 | 20 | 0 → 0 |

Across all 1,480 pairs, neither energy score increased and fitted type never shrank. On a large screen the type can grow within existing boxes at the same score. This comparison uses the native font sizes, before browser measurement or zoom to a connection. A dense workflow can still require panning to read comfortably.

### Time to solve and resize

On a shared Linux host, the median native release solve rose from 10.8 ms to 59.5 ms. The 95th percentile rose from 0.94 s to 1.93 s. Dense graphs are expensive. The slowest fresh viewport solve took 5.08 s. The benchmarks ran concurrently with other checks, so these timings describe this run and can vary with load.

Rescoring cached layouts after a one-pixel resize took 3 µs at the median and 7 µs at the 95th percentile. One outlier took 36 ms without changing the layout. One of 1,480 trials switched layouts once and none switched back and forth. Those times exclude browser painting and the 120 ms debounce. Entering another range of aspect ratios for the first time can require more routing.

## Reproducing the comparison

```sh
node scripts/viewport-cases.cjs | cargo run --release --locked --example viewport-audit > viewport.jsonl
node scripts/viewport-cases.cjs --workflows | cargo run --release --locked --example viewport-audit > workflows.jsonl
```

The [generator](../scripts/viewport-cases.cjs) selects 226 distinct diagrams across 15 families from 16 fixed seeds. The second command uses a separate generator to produce 144 workflows across 12 families. It varies declaration order, repeated text and node shapes. The [audit](../examples/viewport-audit.rs) also accepts a JSON array of objects with `id` and `source` fields on standard input. It compares a default solve with a fresh viewport solve under the same shape budget. Both use the same fitted camera. It verifies both energies, type size, route reuse on replay and the state budget, then times a one-pixel resize. It also returns to the original width twice to check for oscillation. Each output line describes one diagram at one size. Times are in microseconds. A default timing is repeated across the four sizes for a given input.
