# Delivery verification

The original documents are preserved in [requirements](requirements/). RFC-001 is the design brief. Some fragments use external references or partial declarations. The executable [architecture fixture](../examples/architecture.diagram) combines a complete scoped graph, explicit row ports, a shared zone, a flow, a view and a story.

## Reproducible checks

```sh
cargo fmt --check
cargo clippy --locked --all-features --all-targets -- -D warnings
cargo test --locked --all-features
cargo build --locked --all-features
cargo bench --locked --bench pipeline
npm ci
cargo install wasm-bindgen-cli --version 0.2.130 --locked
scripts/build-wasm.sh --install-toolchain
scripts/build-wasm.sh core
scripts/build-wasm.sh runtime
node scripts/measure-wasm.cjs
```

The native run passed 572 tests including doctests. The [energy tests](../tests/energy.rs) check the per-term costs, invariance under translation and subdivision, individual weight overrides and the effect of closing space. The [higher scores review](audit.md#reviewing-the-126-higher-scores) added checks for deep trees, aligned pipeline turns, search budgets, declaration order and caption clearance on a short vertical segment. [Independent checks](audit.md#checks-on-the-algorithms) cover optimization on small problems, projection, simulation and bounded verification.

The suite covers 2,100 generated malformed inputs, exact trivia retention, stale/invalid patches, geometry, cyclic cores, dependent active constraints, mental-map behavior, Unicode, finite-state counterexamples, fluid mass conservation, drift hydration, morphs and visible native-export glyphs. [GitHub CI](../.github/workflows/ci.yml) repeats formatting, Clippy, the all-feature suite, a raw Wasm build, the VS Code JavaScript syntax check and native benchmarks.

Browser checks require Chromium and Playwright (`npm ci`). `CHROMIUM_PATH` overrides `/usr/bin/chromium`. Build both Wasm bundles and serve the repository on loopback port 8765 before running the browser checks.

```sh
npm run test:browser
npm run bench:browser
```

The browser suite exercises Wasm rendering, the energy breakdown, pointer and touch edits, undo and redo, Unicode source replacement, theme changes, flow playback, simulation load and cuts, error recovery, [stacked layers](../scripts/stack-regression-test.cjs) at three tilt angles and branch morph endpoints. The touch checks cover the initial canvas position and the secondary toolbar. A tall pinned drawing checks the vertical pan hint before and after Fit. The fan fixtures sample rounded SVG paths every 4 px and check an 8 px gap between distinct links. When a via endpoint has its own reservation, the suite compares the painted tip with the coordinates exposed to the client. It also tests both source editors after errors and forces a GPU configuration failure to check SVG recovery. It records screenshots under `artifacts/`. Chromium used the SVG fallback for stacked layers on the Linux test machine. Hardware WebGPU rendering still needs a test on a physical GPU.

The [viewport tests](../scripts/viewport-test.cjs) use real Wasm layouts to check the rectangle available after padding and borders, rapid resizes, manual zoom, caption tracing, keyboard focus across redraws, responsive embeds and untrimmed SVG downloads. The [connection reader tests](../scripts/connection-reader-test.cjs) trace repeated captions through the live Wasm viewer with touch, mouse and keyboard, check full endpoint visibility after rotation and restore the exact camera when the viewport stays the same. They also verify mixed-script duplicate names, bidirectional and undirected connections, and removal of screen-only type adjustments from SVG exports. On a phone they check **Line details** and **Show whole line** when the reader sits below the expanded canvas. The [native comparison](viewport-layout.md#reproducing-the-comparison) also checks route reuse, energy at two scales, shared search budgets and switches when the viewport changes by a single pixel.

The [integration runner](../scripts/layout-binaries.cjs) uses Cargo's path for the current all-feature build. Set `SMARTER_DIAGRAMS_BIN` to test a specific CLI with PNG support. A newer core-only release build can otherwise mask a working exporter. Run the plugin checks with Hugo and Neovim on `PATH`.

```sh
npm run test:config
npm run test:licenses
npm run test:kroki
npm run test:neovim
npm run test:hugo
```

Neovim 0.13.0 ran headlessly against the real CLI. It received a PNG through its native image API and the language server initialized. The Hugo test checked static rendering, caching and a Wasm embed under a URL prefix. The Kroki test exercised SVG and PNG output, deflated requests, themes, story steps and diagnostics. The VS Code adapter passed syntax and configuration checks. Extension host behavior is unverified.

## Layout quality review

See the [layout audit](audit.md) for the generated examples, the changes they prompted and the limits of these checks.

### Mobile readability

Of 739 previously benchmarked diagrams, 409 had fitted type below 9 CSS px at 360 × 640 on `70a0cc9`. I reviewed all 409 side by side at that size. Every revised layout had larger native fitted type and lower energy both at phone size and in the same-aspect reference frame. Median type rose from 7.23 to 10.07 px and total phone energy fell from 3,011,633 to 903,461. Both Wasm bundles matched the native SVGs for all 409. A further 268 diagrams from new seeds included 159 below 9 px. All 159 improved on both measures.

Native type reached 9 px in 296 of the 409 diagrams. After the viewer measured the lettering, 371 reached it in Chromium touch emulation at 2× pixel density. **Fit** kept the full diagram visible in all 409. The [initial touch view](viewport-layout.md#what-the-browser-can-change) reached 9 px in all 409 with 29 needing more than one pixel of panning, down from 389. Partly or fully clipped edge captions fell from 888 to 17. The reader checks covered all 5,577 connections, including the 4,661 with captions. When selected, 4,651 captions reached 9 px along the line. The reader also displayed every caption at 18 px. The [same caption in three views](mobile-comparison.png) shows how this works for an arrow with a repeated label.

The full editor leaves a smaller area for the diagram. I tested all 409 sources at each window size in Chromium. **Expand** hides the editing tools and gives their space back to the same drawing. I checked that the shapes and arrows stayed unchanged and that closing the expanded view restored the previous opening.

| Window | Canvas | Fit ≥ 9 px | Expanded canvas | Expanded Fit ≥ 9 px | Panning on opening, editor → expanded |
| --- | --- | ---: | --- | ---: | ---: |
| 360 × 640 | 318 × 343 | 286 | 360 × 562 | 366 | 100 → 34 |
| 390 × 844 | 348 × 547 | 362 | 390 × 766 | 386 | 42 → 16 |

All openings reached 9 px at both window sizes. On the shorter phone, the editor initially cut off all or part of 163 edge captions across the sample, down from 1,501. Expanding reduced that count to 26. **Fit** showed every title and caption in both modes.

From expanded Fit, I selected all 5,577 connections at each size. The reader controls were reachable in all 11,154 trials. Opening the full reader scrolled part of a selected connection above the window in 255 trials. **Zoom to line** or **Show whole line** brought the complete connection and both endpoint shapes back each time. After framing, the smallest gap to a window edge was 8.13 px. Closing the reader restored the starting camera.

I also checked all 409 Fit views in Chromium with the system fallback, Inter, Noto Sans, Liberation Sans and Roboto. Between 371 and 385 diagrams reached 9 px, depending on the font selection. None of the 2,045 views clipped a caption or title. I rendered the text and geometry separately in black on white. No text pixel at grayscale 164 or darker overlapped a geometry pixel at 158 or darker. These thresholds detect contact between rendered marks. They cannot predict which of two nearby paths a reader will follow.

At the same 2× density on Linux, the viewer reached 9 px in **Fit** for 384 diagrams in WebKit 27.2 and 383 in Firefox 162.0.1. All 409 reached it on opening in both. These are browser tests using a coarse pointer. A different font, device scale or viewport can change the result. On the 268 additional diagrams, 244 reached 9 px in Chromium Fit and all 268 did on opening.

### Geometry and rendering

Layout checks compare required captions with actual emitted labels, detect coincident connector shafts and remote automatic captions, and check painted text, node silhouettes, arrowheads, leaders and viewport bounds in Chromium. The Wasm corpus also checks graph crossing minima, preserved record rows, scope titles, and exact drag release/reopen behavior. For the [126 higher scores](higher-energy-cases.md), I compared both Wasm bundles with native output with search on and off. The 504 renders matched the native SVGs exactly and each energy component agreed to within 0.000001. Geometry checks and subjective visual ratings are separate evidence.

```sh
npm run test:layout-preflight
npm run test:layout-audit -- --strict
npm run test:layout-explore -- --strict
npm run test:layout-samples -- --review-set --output artifacts/layout-samples-1000
npm run audit:energy -- --review-set
npm run test:layout-quality
npm run test:layout-review
```

The last command checks manually recorded beauty and clarity ratings against the SVG hashes from all five completed rounds. It rejects missing ratings, stale engine fingerprints and any score below 5. After discovery, every distinct source is recompiled in five confirmation passes and must match its inspected SVG byte for byte. Identical SVG bytes share one visual review. Each changed image needs its own review. Diagnostic controls remain unscored. The ratings apply to these examples at readable zoom. A whole-page thumbnail can still be too small to read.

The historical [baseline audit](layout-audit.json), [mixed-feature exploration](layout-exploration.json), and [current image review](layout-quality-review.json) preserve the findings and reproduction commands. Generated SVGs, sources, contact sheets and measurements are saved under `artifacts/layout-quality/final/` by the five-round command.

## Issue evidence

Each issue retains its acceptance criteria and links to the corresponding implementation and checks. Named regression tests live in [core.rs](../tests/core.rs) and [extensions.rs](../tests/extensions.rs). The machine-readable map is [github-plan.json](github-plan.json).

| Issue | Implementation | Verification |
| --- | --- | --- |
| [#1](https://github.com/robot-head/smarter-diagrams/issues/1) Bootstrap Rust crate, CI and specification fixtures | [`Cargo.toml`](../Cargo.toml), [`Cargo.lock`](../Cargo.lock), [`.github/workflows/ci.yml`](../.github/workflows/ci.yml), [`README.md`](../README.md), [`docs/requirements/`](../docs/requirements/) | `cargo fmt --check`; `cargo clippy --locked --all-features --all-targets -- -D warnings`; `cargo test --locked --all-features` |
| [#2](https://github.com/robot-head/smarter-diagrams/issues/2) Implement progressive DSL and lossless red-green CST | [`src/syntax.rs`](../src/syntax.rs), [`src/model.rs`](../src/model.rs) | `lossless_unicode_crlf_and_recovery`; `incremental_reparse_preserves_unaffected_green`; `typed_cst_endpoint_and_key_value_views`; `malformed_input_never_panics_and_roundtrips`; `incremental_leaf_lowering_matches_fresh_origins_and_structural_fallback` |
| [#3](https://github.com/robot-head/smarter-diagrams/issues/3) Lower scoped relational scenegraph with source origins | [`src/model.rs`](../src/model.rs) | `scoped_nodes_ports_and_overlays`; `scoped_relative_pin_and_anchored_layout_edge`; `virtual_named_ports_are_inferred_and_promoted_for_edits`; `incremental_leaf_lowering_matches_fresh_origins_and_structural_fallback` |
| [#4](https://github.com/robot-head/smarter-diagrams/issues/4) Implement atomic source-preserving structured edits | [`src/edit.rs`](../src/edit.rs) | `pin_patches_preserve_every_unrelated_byte`; `endpoint_port_lock_is_surgical`; `invalid_and_stale_patches_are_rejected`; `source_injection_is_rejected_by_typed_coordinate_edits` |
| [#5](https://github.com/robot-head/smarter-diagrams/issues/5) Synthesize semantic gestures and relax conflicting alignments | [`src/edit.rs`](../src/edit.rs) | `semantic_gesture_promotion_and_relaxation`; `breakaway_and_undo_are_atomic`; `multiselect_and_existing_layout_upsert` |
| [#6](https://github.com/robot-head/smarter-diagrams/issues/6) Add immutable document snapshots and undo/redo | [`src/document.rs`](../src/document.rs) | `breakaway_and_undo_are_atomic`; `verification_reruns_on_source_edits_and_undo`; `mcp_revision_checked_edits`; `incremental_leaf_lowering_matches_fresh_origins_and_structural_fallback` |
| [#7](https://github.com/robot-head/smarter-diagrams/issues/7) Assign five-tier ports and deterministic topology | [`src/topology.rs`](../src/topology.rs), [`src/layout.rs`](../src/layout.rs) | `all_port_tiers`; `port_order_is_clockwise_on_all_sides`; `bounded_cyclic_shape_search_is_feasible_and_deterministic`; `coffman_graham_bounds_dag_layer_width`; `dense_cyclic_graphs_remain_geometrically_valid` |
| [#8](https://github.com/robot-head/smarter-diagrams/issues/8) Implement separable VPSC and recursive containers | [`src/solver.rs`](../src/solver.rs), [`src/layout.rs`](../src/layout.rs) | `projection_and_forward_autodiff`; `transitive_active_constraints_can_be_released`; `hard_pins_and_relations`; `relative_pins_remain_equalities_after_compaction`; `nested_containment` |
| [#9](https://github.com/robot-head/smarter-diagrams/issues/9) Preserve mental map across incremental layouts | [`src/solver.rs`](../src/solver.rs), [`src/layout.rs`](../src/layout.rs) | `incremental_stability`; `rigid_translation_is_discounted_from_mental_map`; `elastic_order_can_relax_when_pins_require_it`; `dragging_one_node_keeps_unrelated_world_positions` |
| [#10](https://github.com/robot-head/smarter-diagrams/issues/10) Route obstacle-avoiding orthogonal connectors | [`src/routing.rs`](../src/routing.rs) | `ports_routes_loops_cycles_and_collision_free_labels`; `dense_cyclic_graphs_remain_geometrically_valid` |
| [#11](https://github.com/robot-head/smarter-diagrams/issues/11) Separate shared-channel connector tracks | [`src/routing.rs`](../src/routing.rs) | `channel_vpsc_separates_shared_tracks`; `incremental_stability` |
| [#12](https://github.com/robot-head/smarter-diagrams/issues/12) Place collision-free labels with discrete optimization | [`src/labels.rs`](../src/labels.rs) | `ports_routes_loops_cycles_and_collision_free_labels`; `complete_architecture_fixture_has_readable_local_callouts` |
| [#13](https://github.com/robot-head/smarter-diagrams/issues/13) Polish label slides and channels with smooth distances | [`src/solver.rs`](../src/solver.rs), [`src/labels.rs`](../src/labels.rs) | `projection_and_forward_autodiff`; `ports_routes_loops_cycles_and_collision_free_labels` |
| [#14](https://github.com/robot-head/smarter-diagrams/issues/14) Render SVG with zones, ports, semantic flows and safe labels | [`src/render.rs`](../src/render.rs), [`src/main.rs`](../src/main.rs), [`examples/architecture.diagram`](../examples/architecture.diagram) | `escaped_svg`; `complete_architecture_fixture_has_readable_local_callouts`; `optical_tints_and_trace_playback_frames` |
| [#15](https://github.com/robot-head/smarter-diagrams/issues/15) Deliver Wasm API, benchmarks and end-to-end validation | [`src/wasm.rs`](../src/wasm.rs), [`scripts/build-wasm.sh`](../scripts/build-wasm.sh), [`scripts/browser-test.cjs`](../scripts/browser-test.cjs), [`benches/pipeline.rs`](../benches/pipeline.rs), [`docs/performance.md`](../docs/performance.md) | `native all-feature suite`; `core and runtime wasm32 builds`; `browser interactions and exported Wasm API`; `native and browser benchmarks` |
| [#16](https://github.com/robot-head/smarter-diagrams/issues/16) Implement canonical views, semantic zoom and composable lenses | [`src/views.rs`](../src/views.rs) | `views_focus_story_and_zoom`; `lenses_intersect_and_fisheye_reprojects_collisions` |
| [#17](https://github.com/robot-head/smarter-diagrams/issues/17) Add cognitive notation defaults, attention cones and story saliency | [`src/render.rs`](../src/render.rs), [`src/views.rs`](../src/views.rs) | `views_focus_story_and_zoom`; `optical_tints_and_trace_playback_frames`; `complete_architecture_fixture_has_readable_local_callouts` |
| [#18](https://github.com/robot-head/smarter-diagrams/issues/18) Ship SVG/PDF/PNG exporter and editor previews | [`src/export.rs`](../src/export.rs), [`src/main.rs`](../src/main.rs), [`extensions/vscode/`](../extensions/vscode/), [`extensions/neovim/`](../extensions/neovim/), [`scripts/preview-server.cjs`](../scripts/preview-server.cjs) | `vector_and_raster_exports (including visible glyph pixels)`; `CLI SVG/PNG/PDF smoke checks`; `Neovim live preview against the real compiler`; `VS Code adapter syntax check` |
| [#19](https://github.com/robot-head/smarter-diagrams/issues/19) Expose aesthetic linter and grammar-constrained MCP server | [`src/lint.rs`](../src/lint.rs), [`src/mcp.rs`](../src/mcp.rs) | `mcp_revision_checked_edits`; `CLI MCP initialize/tools/list smoke checks` |
| [#20](https://github.com/robot-head/smarter-diagrams/issues/20) Integrate fluid queueing simulation and counterfactual controls | [`src/simulation.rs`](../src/simulation.rs), [`web/simulation-worker.js`](../web/simulation-worker.js), [`web/index.html`](../web/index.html) | `fluid_mass_is_conserved`; `queue_overload_retry_and_sever`; `browser worker load and edge-cut controls` |
| [#21](https://github.com/robot-head/smarter-diagrams/issues/21) Reconcile telemetry and code bindings as Phantom Drift | [`src/drift.rs`](../src/drift.rs) | `drift_differential_and_promotion`; `phantom_hydration_preserves_pins_and_marks_observed_edges`; `tree_sitter_symbols` |
| [#22](https://github.com/robot-head/smarter-diagrams/issues/22) Verify bounded safety invariants and choreograph counterexamples | [`src/formal.rs`](../src/formal.rs), [`src/document.rs`](../src/document.rs), [`src/wasm.rs`](../src/wasm.rs) | `bounded_sat_finds_exact_trace`; `zone_invariants_use_only_zone_members`; `verification_reruns_on_source_edits_and_undo` |
| [#23](https://github.com/robot-head/smarter-diagrams/issues/23) Project independently laid out strata into oblique 2.5D | [`src/spatial.rs`](../src/spatial.rs), [`web/stack-renderer.js`](../web/stack-renderer.js), [`web/advanced.html`](../web/advanced.html) | `stratigraphic_vias`, [stacked render tests](../scripts/stack-regression-test.cjs) and [SVG fallback](../scripts/visual-regression-test.cjs) |
| [#24](https://github.com/robot-head/smarter-diagrams/issues/24) Implement bitemporal Spatial Git union layout and branch morph | [`src/spatial.rs`](../src/spatial.rs), [`web/advanced.html`](../web/advanced.html) | `spatial_union_locks_infrastructure`; `branch_morph_interpolates_changed_geometry`; `browser branch morph endpoints` |
| [#25](https://github.com/robot-head/smarter-diagrams/issues/25) Meet Wasm size and hierarchical incremental scaling budgets | [`src/model.rs`](../src/model.rs), [`src/document.rs`](../src/document.rs), [`src/layout.rs`](../src/layout.rs), [`Cargo.toml`](../Cargo.toml), [`scripts/browser-benchmark.cjs`](../scripts/browser-benchmark.cjs), [`benches/pipeline.rs`](../benches/pipeline.rs), [`docs/performance.md`](../docs/performance.md) | `local_container_query_reuses_unrelated_geometry`; `cached_equal_size_labels_refresh_text`; `cache_is_sensitive_to_layout_options`; `550-node native and Wasm incremental benchmarks`; `Brotli core/runtime bundle measurements`; `incremental_leaf_lowering_matches_fresh_origins_and_structural_fallback` |

## Scope and algorithm limits

[Architecture notes](architecture.md) cover bounded one-hot macro placement, active-set and dual coordinate projection, A*, bounded label conflict search, forward autodiff and container query memoization. A bounded search keeps the best feasible candidate it finds. It cannot guarantee a global optimum. The engine checks geometry separately and reports infeasible pins and size locks.

Formal verification requires a caller-supplied finite transition system and supports horizons through 12. The caller defines the protocol semantics. Telemetry/eBPF collection and VLM transport are embedding-application responsibilities. Phantom Drift consumes observations and code symbols and exposes promotion/boundary enforcement APIs. Simulation is a conservative fluid approximation. Spatial Git validates the compiled snapshots and interpolates intermediate frames for display.

[Performance measurements](performance.md) report cold and warm timings separately. They describe specific fixtures on one shared machine. This release is source-installable and is not published on crates.io or editor marketplaces.
