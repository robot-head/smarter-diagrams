# Performance measurements

I ran the benchmarks on January 1, 2027 on a shared x86-64 Linux host with an AMD EPYC 9V74, Rust 1.101.0, Node 24.22.1 and Chromium 156.0.8078.79. The build uses locked dependencies, wasm-bindgen 0.2.130 and the Wasm profile with optimization level `z`, LTO, one codegen unit and aborting panics. Timings describe these fixtures on this machine at revision `b29760e`. The size measurements include the subsequent routing and layout changes.

## Native compiler

Each run of `cargo bench --locked --bench pipeline` measures one initial compile with no prior geometry and the median of nine incremental operations. The table shows the median of five runs for each column. Initial timings exclude process startup. The chain update adds a comment and reuses semantic geometry. Reparse timings replace one identifier in the lossless syntax tree.

| Case | Nodes | Initial compile (ms) | Incremental median (ms) | CST reparse median (ms) |
| --- | ---: | ---: | ---: | ---: |
| chain | 10 | 5.099 | 0.052 | 0.002 |
| chain | 30 | 3.015 | 0.172 | 0.003 |
| chain | 100 | 8.283 | 0.682 | 0.028 |
| chain | 500 | 60.258 | 4.452 | 0.040 |
| container-local | 550 | 32.197 | 5.508 | n/a |
| document-local | 550 | 35.580 | 1.577 | n/a |

The 550-node fixture contains a compound container with nine leaf nodes and an unrelated 540-node chain. Changing `Short` to `A longer service` expands a child while keeping the reserved container bounds feasible. `container-local` passes the full new text to `compile_with`. The `document-local` case applies a versioned source patch to `Document`, reusing both the lowered topology and independent layout query. The benchmark asserts that no more than ten nodes are solved and unrelated world coordinates remain unchanged. Undo occurs outside the timed document patch.

The [CSV file](benchmarks.csv) contains the same medians at millisecond precision to three decimal places.

## Browser Wasm

Build both bundles, serve the repository on port 8765, install the locked browser tooling with `npm ci`, then run `node scripts/browser-benchmark.cjs`. The browser calls `WasmDocument.replace_source` on the same 550-node fixture. Each run starts a fresh browser and allows 30 warmup edits for Wasm tiering. The median for a run uses the next nine edits. Undo occurs outside the timer. Wasm download, module instantiation and SVG serialization are excluded.

The median initial compile across the five runs was **210.6 ms**. The median of the five warm edit results was **3.5 ms**, with individual run medians from 3.4 to 13.4 ms. The [browser report](browser-benchmark.json) includes all 45 timed edits.

The [synthetic ring benchmark](nmts-synthetic.json) measures larger, nested inputs. Run `npm run bench:nmts` to time the CLI and check the emitted node and edge counts for 24 to 2,560 entities. These runs include process startup and SVG output.

## Bundle budget

`scripts/build-wasm.sh core` and `scripts/build-wasm.sh runtime` produce separate wasm-bindgen bundles. `node scripts/measure-wasm.cjs` compresses the generated Wasm with Node's Brotli quality 11 and checks the core against a 450,000-byte limit. JavaScript glue is not included in the Wasm limit.

| Bundle | Raw bytes | Brotli bytes | Brotli KiB |
| --- | ---: | ---: | ---: |
| core | 1,474,136 | 448,515 | 438.0 |
| runtime | 1,830,017 | 526,588 | 514.2 |

The runtime extension is loaded on demand for simulation and advanced tools. Native raster/PDF export and Tree-sitter dependencies are optional and absent from the browser core. See the [raw measurements](wasm-size.json).

## Reading the targets

On this 550-node fixture the native document patch took 1.577 ms at the median. The warm browser edit median met the 4 ms local-update target in three of five runs. A cold browser compile and a fresh native layout of the full fixture both exceed the 16 ms frame budget. The time to reparse one identifier in each chain was below 1 ms.

Local reuse requires unchanged container bounds and independence from crossing-boundary edges/constraints. Container expansion, ownership changes, mixed-scope relations and other structural changes can trigger a global solve. The plain leaf-label lowering fast path rejects lexical/structural changes and checks against full-lowering regressions. Cyclic placement and label optimization retain feasible incumbents at explicit search budgets. General quadratic projection uses dense active linear systems, so these timings do not imply asymptotically optimal VPSC or exact global layout optimality after bounded search.
