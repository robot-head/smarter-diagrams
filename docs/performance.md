# Performance measurements

I ran the benchmarks on January 1, 2027 on a shared x86-64 Linux host with an AMD EPYC 9V74, Rust 1.101.0, Node 24.22.1 and Chromium 156.0.8078.79. The build uses locked dependencies, wasm-bindgen 0.2.130 and the Wasm profile with optimization level `z`, LTO, one codegen unit and aborting panics. The native compiler and browser edit timings below describe revision `34319c2`. I updated the [viewport measurements](viewport-layout.md#reproducing-the-comparison) and bundle sizes on January 2 to include the mobile reading pass. The browser packaging toolchain is described [below](#bundle-budget).

## Cost of fitting on a phone

For the [409 small-text cases](verification.md#mobile-readability), I timed a fresh native release solve at 360 × 640 with the previous viewport solver (`70a0cc9`) and the revised solver. The median thread CPU time rose from 264 to 412 ms. The 95th percentile rose from 3.29 to 3.47 seconds. The full set took 11.7% more CPU time. The median change measured separately for each source was +61 ms.

I timed `compile_with` with no previous geometry, excluded SVG rendering, and alternated which revision ran first. Both revisions used the same search budget and energy weights. The 409 cases were selected because their previous fitted lettering was below 9 px. The [broader comparison](viewport-layout.md#time-to-solve-and-resize) covers ordinary and viewport layouts, including easier cases and larger screens.

## Native compiler

Each run of `cargo bench --locked --bench pipeline` measures one initial compile with no prior geometry and the median of nine incremental operations. The table shows the median of five runs for each column. Initial timings exclude process startup. The chain update adds a comment and reuses semantic geometry. Reparse timings replace one identifier in the lossless syntax tree.

| Case | Nodes | Initial compile (ms) | Incremental median (ms) | CST reparse median (ms) |
| --- | ---: | ---: | ---: | ---: |
| chain | 10 | 1.681 | 0.057 | 0.002 |
| chain | 30 | 2.651 | 0.246 | 0.003 |
| chain | 100 | 9.463 | 0.807 | 0.017 |
| chain | 500 | 68.960 | 6.100 | 0.084 |
| container-local | 550 | 48.248 | 7.316 | n/a |
| document-local | 550 | 46.361 | 1.970 | n/a |

The 550-node fixture contains a compound container with nine leaf nodes and an unrelated 540-node chain. Changing `Short` to `A longer service` expands a child while keeping the reserved container bounds feasible. `container-local` passes the full new text to `compile_with`. The `document-local` case applies a versioned source patch to `Document`, reusing both the lowered topology and independent layout query. The benchmark asserts that no more than ten nodes are solved and unrelated world coordinates remain unchanged. Undo occurs outside the timed document patch.

The [CSV file](benchmarks.csv) contains the same medians at millisecond precision to three decimal places.

## Browser Wasm

Build both bundles, serve the repository on port 8765, install the locked browser tooling with `npm ci`, then run `node scripts/browser-benchmark.cjs`. The browser calls `WasmDocument.replace_source` on the same 550-node fixture. Each run starts a fresh browser and allows 30 warmup edits for Wasm tiering. The median for a run uses the next nine edits. Undo occurs outside the timer. Wasm download, module instantiation and SVG serialization are excluded.

The median initial compile across the five runs was **265.4 ms**. The median of the five warm edit results was **3.6 ms**, with individual run medians from 3.2 to 7.0 ms. The [browser report](browser-benchmark.json) includes all 45 timed edits.

The [synthetic ring benchmark](nmts-synthetic.json) measures larger, nested inputs. Run `npm run bench:nmts` to time the CLI and check the emitted node and edge counts for 24 to 2,560 entities. These runs include process startup and SVG output.

## Bundle budget

Run `npm ci` and `scripts/build-wasm.sh --install-toolchain` before `scripts/build-wasm.sh core` and `scripts/build-wasm.sh runtime`. The two bundles use wasm-bindgen 0.2.130 and Binaryen 134.0.0. The [build script](../scripts/build-wasm.sh) folds repeated instructions and removes unused code. Browser packaging uses a pinned Rust nightly with `-Zlocation-detail=none` to omit source locations from panic messages. Native builds and compiler diagnostics still use stable Rust with source locations. Single-threaded Wasm builds use the [Talc allocator](../src/wasm.rs). `node scripts/measure-wasm.cjs` compresses the generated Wasm with Node's Brotli quality 11 and checks the core against a 450,000-byte limit. JavaScript glue is not included in the Wasm limit.

| Bundle | Raw bytes | Brotli bytes | Brotli KiB |
| --- | ---: | ---: | ---: |
| core | 1,364,687 | 449,603 | 439.1 |
| runtime | 1,681,910 | 527,481 | 515.1 |

The core has 397 bytes of headroom in this build. The browser uses [sorted vectors and a shared stable sort](../src/collections.rs). Sorting each level of the rectangle index takes O(n log² n) time over the whole build. The native index uses median selection and builds in O(n log n). Both break ties by identifier. The [browser comparison](audit.md#keeping-both-arrows-visible) checks the resulting drawings and scores.

Browser options, drags and edits share a [JSON reader](../src/json.rs). Building one temporary JSON tree per input saves shipping a streaming parser for each type. The reader rejects duplicate keys in typed inputs. JSON palettes still keep the last value for a repeated key.

The runtime extension is loaded on demand for simulation and advanced tools. Native raster/PDF export and Tree-sitter dependencies are optional and absent from the browser core. See the [raw measurements](wasm-size.json).

## Reading the targets

On this 550-node fixture the native document patch took 1.970 ms at the median. The median warm browser edit took less than 4 ms in three runs. One run landed at 4.0 ms and the slowest at 7.0 ms. A cold browser compile and a fresh native layout of the full fixture both exceed the 16 ms frame budget. The time to reparse one identifier in each chain was below 1 ms.

Local reuse requires unchanged container bounds and independence from crossing-boundary edges/constraints. Container expansion, ownership changes, mixed-scope relations and other structural changes can trigger a global solve. The plain leaf-label lowering fast path rejects lexical/structural changes and checks against full-lowering regressions. Cyclic placement and label optimization retain feasible incumbents at explicit search budgets. General quadratic projection uses dense active linear systems, so these timings do not imply asymptotically optimal VPSC or exact global layout optimality after bounded search.
