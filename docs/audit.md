# Layout and correctness audit

A drawing should let someone follow an arrow from its source to its destination, read the right caption on the way and see the larger structure without tracing every edge. The first pass at the engine often succeeded at keeping rectangles apart while failing that reading test.

![Before and after drawings of a state graph, a scoped workflow and a grid](layout-comparison.png)

## What changed after looking at the drawings

I started from revision `9fe3988`, generated diagrams with fixed random seeds and inspected the rendered SVGs in Chromium. For each problem I tried to identify what a reader might follow incorrectly. I changed the general rule, rendered the same sources again and checked new seeds. I also looked at cases where the revised drawing used more space or more bends. The [generator](../scripts/layout-sample-cases.cjs) contains the seeds. The IDs below are filenames in its review set.

| Example | What made the first drawing hard to read | Result of the next passes |
| --- | --- | --- |
| `93bacd15-grid` | Staggered rows hid the grid. Even adjacent cells needed turns. | The grid has three columns and four rows. All 18 bends disappear and total connector length falls from 3,468 to 970 px. |
| `28098c74-state` | Eight crossings and four caption leaders competed for space in the middle. | The route from Checkout to Ledger and API gives the eye a straight line to follow. No crossings or leaders remain. The drawing has 16 bends, down from 49. |
| `8ab4ffe5-scoped` | A 1,941 × 256 strip forced the reader to zoom out to see all three groups. | The groups occupy 1,024 × 467. Three extra bends remove a crossing and make the captions larger at page width. |
| `1d47b158-fans` | Ten destinations stacked in a single column made it hard to see both ends on screen. | Five destinations fit on each side of the source. The two middle arrows run straight. |
| `5c134da6-spider` | In a compact arrangement around the hub, “update metadata” looked close to a neighboring connection. | Putting incoming arrows on the left and outgoing arrows on the right costs some extra line length. The two incoming arrows run straight and each output caption lines up with the others. |
| `9cb86f33-tree` | The drawing was compact, but the position of each parent gave little indication of the span of its children. | Parents sit over their own branches, with API 9 and API 10 in declaration order. The tree uses 152 px of extra width and takes two more bends. |
| `145f81bd-dag` | Crossing lines obscured a dense group of shortcuts. | Crossings fall from ten to five and the leader disappears. This remains the hardest drawing to read in the set. |

A late pass used a separate mix of service diagrams with feedback and varying caption lengths. Some captions cleared every collision check yet still looked attached to a nearby vertical line. Measuring distances from the letters, then adjusting the available space and checking each caption again, caught these cases. Another pass checked whether a reply could take a free attachment on the facing side of a node. In one example this reduced a five-turn return to two turns.

I then generated 120 hubs with different terminal shapes, text widths and numbers of branches. Centering each label independently left a visibly uneven column of repeated captions. Now the engine centers them on the span their straight segments have in common, subject to clearance. The [regression](../tests/audit.rs) uses a wider middle worker and a shorter caption. It also checks that two incoming lines stay straight when the opposite side has four to eight branches.

## Which line owns a caption?

![Three examples of short marks and inline captions linking words to arrows](label-comparison.png)

Look at the requests and replies in the second row. Their captions used to float between lines, and the nearest line could be the wrong one. The revised [renderer](../src/render.rs) puts the caption **in** the line when enough shaft remains visible on both sides. Beside a line, a short stem and a dot mark the attachment. The stem points toward the text. It stays short even when a long label spans several words. Closely spaced vertical lines can stagger their captions. In the editor, pointing to a label or focusing its connection highlights the complete path.

On touchscreens, tap a label to trace its connection while panning or zooming. Tap again or tap the background to clear it. In the focused canvas, Shift + Left or Right steps through labeled connections and Escape clears the highlight. In a numbered flow, the selected badge keeps the accent color while the other badges switch to a neutral background. This state stays out of exported diagrams.

I also generated 320 cases with pinned crossings, repeated edges, cycles, fans, manual moves and authored positions. Among the 772 captions beside lines in this check, no unrelated line was more than a pixel closer to the caption box than its own line. The same distance check on the larger review set still flags “retry” in `1c1a65ea-mixer`. The mark and the visible letters disambiguate it at reading size. Distance to a padded rectangle is a useful warning, but following the rendered path remains part of the review.

Unused ports raised a different question. When a line and several spare ports shared a wall, moving the entire diagram across the page origin could pull the line across all the spare exits. The [port solver](../src/layout.rs) now orders those exits relative to the wall. I generated 96 pairs of translated drawings using seed `0x51de2bf3`, all four faces and one to three spare ports. After rounding to 0.0001 px the two copies of every drawing had the same relative route points and caption centers. All 193 spare names lined up with their own markers to within 1 px. Moving the pinned boxes closer made 21 drawings fail when the extra width was mandatory. Making it optional kept all 95 previously feasible drawings valid. One pair of pinned boxes was too close even at minimum size. The [regressions](../tests/audit.rs) include the tight case.

## How much work does a drawing take?

![Three diagrams and their energy scores with candidate exploration off and on](energy-comparison.png)

Long paths, repeated turns, crossings, cramped captions and a large canvas all make a drawing harder to read. The [layout energy](architecture.md#layout-energy) expresses those costs in a common unit. Moving a previous drawing adds a cost during editing. The solver compares the **whole drawing** after a change. A shorter path can still lose if a caption becomes ambiguous, or if it forces another path through a crowded junction. A low score never grants permission to violate a pin or run through a box.

Try the first row of the figure with a local build.

```sh
cargo run --locked --release --bin smarter-diagrams -- tests/fixtures/5d96c045-dag.diagram --format energy --no-explore-candidates
cargo run --locked --release --bin smarter-diagrams -- tests/fixtures/5d96c045-dag.diagram --format energy
```

With exploration enabled, eight straight arrows replace a drawing with seven turns. At `34319c2` the score falls from 1,663.4 to 412.1. The figure above records the earlier evaluator, which used an estimate of the frame. The switch controls multiple search stages, so these results include the planner's choice of arrangement as well as the final tightening pass.

In [another example](../tests/fixtures/a90ab385-dag.diagram) the long return from Event journal 2 to API 7 can turn in two different places with the same length and number of bends. Once the routing lanes have settled, the solver can move “ack” onto a horizontal run even if the turn stays put. Here that brings the word in from the right margin, separates it from the other “ack” on the left and narrows the drawing by 29 px. The [test](../src/layout/energy.rs) replays the gap on the vertical line and compares the results at equal wire length and turn count.

To isolate the change in search, I scored drawings from revision `71a3002`, just before the energy work, and from `b2761c0` with the same evaluator. Across 1,000 inputs, 512 scores fell by more than 0.01 and the rest were unchanged within that tolerance. Across another 192 generated cases, 128 improved and the rest were unchanged.

I then tried eight new seeds. In [one drawing](../tests/fixtures/a82438a2-dag.diagram) the search discarded a shorter return because a crossing was close to an elbow. Giving both finalists the chance to open that gap reduced the width from 1,028 to 808 px while keeping 13 bends. In [another](../tests/fixtures/88e10aec-mixer.diagram) a dogleg from Events to Billing remained after the search stopped early. Spending the savings from skipped swaps on the last descent straightened that arrow and saved three turns overall. It took 4,086 of the 4,096 available states.

Across these 144 inputs, 71 scores fell and the other 73 stayed within tolerance of `71a3002`. Five drawings retained six crossings in total. There were no overlapping shafts, remote callouts or short interior jogs. `21430fad-split` shows a practical limit. Its eleven branches have distinct tracks, but fitting the whole diagram in a 730 × 450 px thumbnail shrinks the smallest text to 6.8 px. Use the editor’s initial zoom or enlarge the SVG to read it.

The separate five-round review includes a counterexample. In `E-13579bdf-dag`, the minimum distance from a crossing to the next bend or endpoint increased from 12.6 to 16 px. The larger frame raised the total from 16,030 to 16,064. The planner can prioritize clearance. The final descent only accepts improvements. Neither stage guarantees a global minimum.

### What if the search is switched off?

I ran both settings on the same compiler at `851dd2f` with the same weights. These inputs combine the 1,000-case review set, 192 stress cases, 144 fresh examples and two further batches of 144 workflows. The comparison includes 1,418 distinct sources. Repeated sources retain their original place in the count. The table shows how enabling search changes energy. Changes of 0.01 or less count as ties.

| Set | Less | Ties | More |
| --- | ---: | ---: | ---: |
| Main | 981 | 8 | 11 |
| Stress | 188 | 2 | 2 |
| Fresh | 143 | 0 | 1 |
| Flows | 286 | 2 | 0 |
| **1,624** | **1,598** | **12** | **14** |

In `63e84d1f-ingest` the inputs reach Ledger on three sides with search off. With search on, all four enter from the left and all four outputs from Worker leave to the right. Both arrangements have eight bends. The second one uses 813 px less line and scores 1,582.4 against 2,066.1.

I inspected the 14 higher scores in the [paired review](#reproduce-the-review). Four align independent components, five finish parallel pipelines in complete rows, three group inputs and outputs on opposite sides and two put parents above their children. These choices can cost space. In `3c7d0c84-parallel`, bringing Worker into the second row makes the drawing 205 px wider and reduces the fitted caption size from 14.3 to 12.6 px. In `5b939bfe-tree`, two extra turns make it easier to see which parent owns each leaf. The [comparison between releases](#fitting-branches-and-labels-to-the-page) below keeps search enabled on both sides.

The last 288 workflows exposed three issues during development.

- In [two linked forks](../tests/fixtures/paired-forks.diagram), centering Review in the space between the branches forced both groups to turn. Comparing an ordinary rank order with the structured arrangement allows Review to take the corner itself. This cut 12 turns to five and dropped the score from 1,890.3 to 1,079.3.
- In [a group of adjacent branches](../tests/fixtures/adjacent-branches.diagram) the arrow from Issue token to Open case made a 7 px detour under “needs review”. A small change to the position of a box gives the caption a straight line to sit on.
- In [a mesh](../tests/fixtures/mesh-stubs.diagram), the preferred route crossed its own arrow stub. A retry ignoring other routes overlapped an existing line. Protecting both end segments during a second retry found room for all 20 arrows and 14 captions. One crossing remains at the left of the diagram.

Between revision `f850eb0`, just before those fixes, and `b2761c0`, energy fell in 12 of the 287 previously feasible workflows. The rest were unchanged within tolerance. The mesh now renders too. The final 288 drawings contain 29 crossings in 22 diagrams, with no shared shafts, remote leaders, short interior jogs or painted collisions.

### Reviewing the 126 higher scores

At revision `b2761c0`, search reduced energy in 1,483 drawings, made little difference in 15 and raised it in 126. I inspected **all 126 pairs** side by side in Chromium. At page fit I looked for blank space, stranded boxes and changes of direction. At larger sizes I checked the harder turns and which line each caption appeared to describe. I marked 14 drawings for repair before changing the search. The same rules improved three other pipelines. The [case notes](higher-energy-cases.md) record the decision for each drawing.

| Structure | Revised | Kept |
| --- | ---: | ---: |
| Ingest | 0 | 60 |
| Hubs | 0 | 28 |
| Splits | 0 | 9 |
| Trees, merges | 4 | 2 |
| Forests | 0 | 4 |
| Pipelines | 12 | 6 |
| Branches | 1 | 0 |
| **All** | **17** | **109** |

In the first 97 drawings, the extra turns keep inputs and outputs easy to distinguish. The two broad trees already made each parent’s children easy to find. The forests kept the isolated Worker centered below two independent paths. In the six unchanged pipelines, shortening a row could leave the final box by itself.

![Before and after folding a tree, aligning parallel arrows and separating branches](folding-comparison.png)

[Open the full-size comparison](folding-comparison.png) to follow the captions. The left column shows the previous default and the right shows the revised default. Both use [search](architecture.md#layout-energy) with the same weights.

- In the [seven-level tree](../tests/fixtures/15b39110-tree.diagram), folding the path back through Ledger reduces the height by 350 px at the cost of longer lines. “Update metadata” now fits above the arrow to Search.
- In the [twelve-stage pipeline](../tests/fixtures/bd84449f-parallel.diagram), the extra column beside Browser used to be blank. Three stages per row put Gateway there. “Notify” and “events” flank the central “accept” arrow. In a [shorter pipeline](../tests/fixtures/4b5b9c34-parallel.diagram), ending the return under Gateway cuts the total length of the lines from 1,718 to 1,023 px.
- In the [linked branches](../tests/fixtures/7164abcd-tier-07.diagram), Build index used to take five arrows on its left. Two now enter from above and two from below. Giving “needs review” its own space costs 24 px of height compared with search off. Compared with the earlier default, the lines grow by 444 px in total, but eight turns disappear and energy falls from 6,092.7 to 3,400.7.

I ran the [full comparison](#reproduce-the-review) at `b2761c0` and `cb5a3b3` and matched each source by ID. All 1,624 SVGs with search off remained byte for byte identical. With search on, 45 changed, including the 17 here. I inspected the other 28 changes as well. All 45 used less energy and none added crossings. The 17 revised drawings also beat their scores with search off. The other 109 higher scores preserve the drawings I preferred.

I also checked 444 new sources. I used 128 seeds for merges, trees and parallel pipelines, then used the first five seeds for 60 more workflows with linked branches. Of the 38 changed drawings, 37 saved more than 0.01 and one saved 0.006. No score increased. These are results on the sampled diagrams. The bounded search can miss better arrangements.

## Fitting branches and labels to the page

[![Before and after diagrams showing straighter rows through a busy node, a balanced fan and a shorter return path](adaptive-comparison.png)](adaptive-comparison.png)

Select a comparison to see it at full size. In the first pair, follow the arrows from Gateway and Auth into Ledger. Each arrow used to turn twice to reach its port. A slightly taller Ledger takes both arrows horizontally. The same change at Worker removes another four. The [layout tests](../tests/adaptive_layout.rs) also exercise sloping sides, fixed connections and a pinned center.

The next two pairs need different rules for direction. Intake only sends reports. Splitting eight destinations into two ordered columns raises the fitted caption size from 7.5 to 12.5 px. In the [workflow with a return](../tests/fixtures/inside-return.diagram), keeping the users on the left and the destinations on the right exposes the path through Team. The arrow back to Source now runs just above Team. A rigid set of columns left too little room in workflows with an [early exit](../tests/fixtures/early-exit.diagram).

[![Close-ups showing the return to Gateway and two separate labels on parallel arrows into Review 2](attachment-comparison.png)](attachment-comparison.png)

In the first close-up, “Update metadata” sat beside Checkout. A dotted leader traced it back to the arrow from Auth to Gateway. Giving the [reply](../tests/fixtures/opposed-return.diagram) the left lane makes its attachment clear. In the [second example](../tests/fixtures/parallel-captions.diagram), both arrows have the same text. Moving them slightly farther apart makes room for each caption in its own line.

I rendered each source with the defaults at `e035e5e` and `851dd2f`. I scored **both** finished layouts with the same eight terms and weights, including direction. To validate the earlier layout at its original glyph widths I used the evaluator at `c9c918a`. The new version uses the same formula on the new boxes. A tie means a difference of at most 0.01.

| Cases | Distinct sources | Bends | Crossings | Larger / smaller captions | Lower / tied / higher energy |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2,000 fresh | 1,863 | 24,971 → 20,972 | 65 → 25 | 1,363 / 0 | 1,212 / 788 / 0 |
| 1,624 archived | 1,418 | 14,168 → 12,265 | 75 → 75 | 774 / 0 | 589 / 1,035 / 0 |
| Earlier 126, included in the archive | 126 | 1,667 → 955 | 0 → 0 | 86 / 0 | 95 / 31 / 0 |
| 80 additional Cyrillic examples | 80 | 1,105 → 991 | 0 → 0 | 78 / 1 | 80 / 0 / 0 |
| 128 two-way workflows | 128 | 92 → 92 | 0 → 0 | 16 / 0 | 26 / 102 / 0 |
| All cases, counting each source once | 3,463 | 38,326 → 32,310 | 140 → 100 | 2,231 / 1 | 1,804 / 1,659 / 0 |

Fitted size is the SVG caption font size times the scale needed to fit the viewBox within 720 × 450 px, capped at native scale. The caption columns count drawings with labels. Across distinct sources, the number of drawings with fitted captions below 9 px fell from 828 to 471. Of those 471, all but one gained larger type. The exception has ten arrows sharing one named port. Dense drawings can still need zoom. Both versions drew all 35,448 captions. The earlier layouts used 83 dotted leaders to connect distant captions to their lines. In the new layouts every caption sits on its line or beside it.

I compared random samples in Chromium during development, revisited all 126 earlier cases, checked every increase in bends and examined the largest increases in line length. One fresh drawing, `99d47b57-forks-153`, gained two turns. Grouping the accounts and orders on opposite sides shortened the total line by 532 px and raised the fitted size from 9.0 to 9.8 px. Order 3 still takes a long route. The final 376 cases included new workflows, constrained diagrams and six new seeds for the [sample generator](../scripts/layout-sample-cases.cjs). In that group crossings fell from 14 to four and 278 drawings gained larger captions.

In a [feedback workflow](../tests/fixtures/reflow-feedback.diagram), seven captions used to interrupt short arrows. Reflowing a few phrases made room for all seven users on one side and six destinations on the other. The return arrow now runs straight over Store. The fitted captions grow from 8.3 to 9.1 px.

The extra Cyrillic cases exposed a cost of estimating every Cyrillic letter as a full-width character. With more accurate widths, 18 drawings still have type below 9 px, down from 48. In `8bfec976-forks-25`, putting the third client between the archive and server cuts 939 px of line but reduces the caption size from 10.6 to 9.9 px. In two other cases, eight extra turns in each drawing keep the middle rows apart.

In a narrow column, “request / reply” used to interrupt a short two-way arrow. My first repair split the phrase before the slash. A better candidate uses the margin and keeps the phrase together beside the arrow. I inspected all 39 changed pairs in this batch. Across 757 captions the number of inline gaps fell from 69 to 22. In the wider `738bc581-duplex-126`, wrapping the repeated “accept / reject” instead gives the entire diagram 10.6 px type at page fit, up from 8.3 px.

I replayed all 3,463 distinct inputs with both CLI builds. All 6,926 drawings matched the saved SVGs after removing trailing whitespace. I opened the editor in Chromium and compared its Wasm output with the native engine on all 3,463 sources and 114 more examples. All 3,577 SVGs matched byte for byte. Each of the eight costs and the total agreed to within 0.000001. I also checked the 28 hand-written examples. Eight changed, including larger text in [conditional stages](../examples/conditional-stages.diagram) and [dispatch and collect](../examples/dispatch-collect.diagram). All 28 kept their routes.

I also compared PNG and PDF exports of ten examples. The [multilingual workflow](../tests/fixtures/multilingual-branches.diagram) exposed a font that the PDF writer could display but could not subset. In that case it now draws the letters as vector outlines. Text extraction still worked on the other nine PDFs. With each PDF rendered at 72 dpi, every dark mark in either version had a corresponding mark within two pixels in the other.

The separate [visual review](layout-quality-review.json) covers 220 distinct drawings. I compared all 139 changed pairs and checked the crowded paths at larger scale. I retained the earlier assessments for the 81 identical SVGs. These are visual judgments at readable zoom. Neither the samples nor the energy function establish a universal preference.

### Editing a branch and repeating an arrow

The editor exposed a problem that fresh renders missed. Adding a sixth consumer left it stranded below the other five. At `52d9391` the editor recomputes the rows around the event log and puts three consumers on each side. I tried the [regression](../tests/adaptive_layout.rs) and 48 generated additions and deletions with seed `0x2091b26c`. In all 49 edits, the hub stayed in place and the relative centers agreed with a fresh render to within 0.02 px. Undo and redo reproduced both SVGs exactly.

I compared all 49 pairs visually against `efc818d`. At page fit, 38 drawings gained larger captions, eight stayed the same and three lost between 0.2 and 0.6 px. Each of those three had lost a seventh input. In two, all six remaining inputs now feed one side. In the [third](../tests/fixtures/incoming-edit.diagram), two even groups of three replace an uneven split and the middle captions move off the elbows.

I also compared 34 drawings with parallel arrows. Two narrower caption widths could spend most of the search budget on routes the solver would ultimately discard. Bounding the work on already clear captions preserved all 34 SVGs. The [dispatch example](../tests/fixtures/parallel-dispatch.diagram) went from 4,047 states to 1,033. A second example, `474c9806-parallel-21`, went from 3,680 to 774.

## Keeping both arrows visible

[![Two messages from Dispatch to Review 2, and a ten-branch junction, before and after fitting the arrows and captions](reader-comparison.png)](reader-comparison.png)

In the [first drawing](../tests/fixtures/parallel-captions.diagram), find the two messages from Dispatch to Review 2. Both say “move to queue”. The gap behind each caption covered about three quarters of the distance between the boxes. With a little more height at Dispatch, both arrows run all the way across. The upper caption sits above its line and the lower one sits below. The label marks on the left also get shorter. At the same page size, the drawing keeps its 11.5 px lettering and loses all five gaps.

In the [second drawing](../tests/fixtures/parallel-arrivals.diagram), look for the two messages arriving from Approve 2. Reading them used to mean finding two long paths in a bundle of turns. Placing the branches around Dispatch lets both messages come straight in from the right. At 720 × 450, the text grows from 4.6 to 11.8 px and the drawing needs 12 bends instead of 27.

[![A phone layout with Ledger, API and Worker aligned in a column. The two links that join them are straight, with both captions on the right](portrait-comparison.png)](portrait-comparison.png)

Follow “parse” down from Ledger, then “index” down to Worker. The [fold](../tests/adaptive_layout.rs) used an extra column just for API. Moving it between the other two boxes saves two turns and raises the fitted text from 8.5 to 11.3 px on a 360 × 640 screen. The solver can keep the original arrangement if a box, a port or a caption would get in the way.

### Comparing the finished drawings

I used the same source and options at `c9d7915` and `34319c2`. Both layouts were scored with the [new energy function](architecture.md#layout-energy). The frame term now uses the export bounds, including the padding, and the selected font size. A routing estimate still helps search through partial layouts. Only a finished drawing has enough information to measure what a reader sees.

I measured fitted text from the SVG viewBox at 720 × 450 or, for the portrait cases, 360 × 640, without enlarging drawings that already fit. For drawings without captions I measured the title size. These measurements use the actual display dimensions. The energy function normalizes the page height to 450 px and keeps the requested aspect ratio. I count differences up to 0.02 px in fitted text and 0.01 units in energy as ties.

The 5,543 source and option combinations cover 5,085 distinct inputs. I used these cases to improve the solver, so the counts describe this test set. A straight pair means two labeled horizontal arrows between the same boxes, including messages traveling in opposite directions. Each label that masks part of a line counts as one gap. The number of straight pairs can change when a route moves to a different face of a box.

| Group | Drawings | Bends | Gaps on pairs | Larger text | Lower energy |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original review and stress sets | 3,463 | 32,310 → 32,244 | 67 → 9 | 67 | 146 |
| Additional generated diagrams | 706 | 8,548 → 8,515 | 59 → 8 | 43 | 92 |
| Junctions with repeated messages | 240 | 1,529 → 1,485 | 301 → 0 | 15 | 160 |
| Replies, languages and search limits | 240 | 3,299 → 3,305 | 348 → 44 | 21 | 155 |
| Crowded junctions and returns | 96 | 1,616 → 1,755 | 90 → 3 | 25 | 50 |
| Chains between two junctions on a phone | 120 | 1,832 → 1,576 | 0 → 0 | 120 | 120 |
| Other portrait layouts | 458 | 7,354 → 6,963 | 20 → 0 | 236 | 251 |
| Five rounds of visual review | 220 | 1,380 → 1,380 | 4 → 1 | 3 | 6 |
| All configurations | 5,543 | 57,868 → 57,223 | 889 → 65 | 530 | 980 |

Energy fell in 980 drawings and tied in the other 4,563. Both versions kept all 59,119 captions. Crossings fell from 202 to 201 and the number of captions with distant leaders fell from 57 to 26. In two drawings the fitted size decreased by less than 0.012 px. Both lost two gaps and kept the same number of bends.

I checked the 26 drawings that gained bends. In 25 the fitted text grew. In the [other one](../tests/fixtures/crowded-reply.diagram), look between Ledger and Events. The new route takes one extra turn and clears the short mark that links “validate access” to its line.

Of 398 straight pairs in 240 generated junctions, 258 had an interruption in one or both lines. The revised layouts have 403 straight pairs, all uninterrupted. The diagrams have the same 2,033 captions. In a second set of 240 diagrams with replies, several scripts, larger junctions, portrait layouts and varied search budgets, 37 of 344 pairs still have a gap. Some of those captions sit between closely spaced branches where the adjacent line would obstruct an outside label.

I also followed the links from the first junction through the middle steps to the second junction in 120 generated phone diagrams. Of the 362 links, 122 already ran straight across. The other 240 each lost a bend and now run straight down. The median fitted size rose from 6.04 to 7.61 px. In 92 drawings it remains below 9 px, so the reader may still need to zoom.

I repeated the earlier phone trial on 200 wide drawings at 360 × 640. With the portrait option, median fitted text rose from 6.89 to 7.08 px. Nine drawings had been smaller in portrait than when scaling the original wide layout to phone width. Eight now match that baseline within 0.01 px, and one is slightly larger.

In a [junction with ten branches](../tests/fixtures/portrait-replies.diagram), keeping the boxes in a wide row takes only 11 bends. At phone width it leaves 3.31 px lettering. Stacking the destinations to the right of Dispatch takes 22 bends and leaves 8.08 px lettering. Find the arrows to and from Exchange 5. Both meet the middle of the stack without a bend, with “move to queue” above the pair and “report status” below it.

Of the [126 earlier counterexamples](higher-energy-cases.md), only `bdae19a3-parallel` changed layout. “Handoff” moved above the upper of three arrows between Auth and Checkout. “Read” and “write” still sit in gaps. All three lines stay straight. In the [220-image review](layout-quality-review.json), six layouts changed. I compared those and the 100 small differences from rounding text coordinates in Chromium. Another 114 rasterizations matched exactly. Five more runs matched the reviewed SVG hashes.

I reconstructed the frame cost from the exported SVG dimensions and font size in every case. All 5,543 agreed within the rounding of the viewBox to two decimals. Recompiling with the preceding layout reused all 65,093 routes and reproduced every SVG. On those same inputs the browser core in Chromium 156 produced byte-for-byte identical SVGs to the native build. Every reported energy component and total matched within 0.000001.

I also checked the rendered text in Chromium at native size and at page fit. In 35 drawings, the browser's text bounds came close to an edge or to the end of a label mark. I rendered the letters separately at three times the resolution and measured the visible ink for all 510 captions in those drawings. The smallest clearance inside a caption box was about 2.17 px in diagram coordinates.

### Where a local improvement went wrong

Wrapping a phrase can shorten the arrow under it. In [one review case](../tests/fixtures/wrapped-acknowledgments.diagram) the solver rejected a promising wrap because it temporarily hid more of the arrow behind “ack”. The solver now saves that choice and tries moving both labels outside. That restored the earlier fitted sizes of 9.75 and 9.98 px in [two drawings](../tests/fixtures/wrapped-pair.diagram) and removed a gap in each.

A [phone example](../tests/fixtures/portrait-arrivals.diagram) caught a problem with that retry. Clearing the pair saved two turns but left four gaps elsewhere, and the better wrap never got a chance. The retry now has to keep the total gap count from rising. The diagram keeps 8.44 px lettering and ten uninterrupted arrows. The tempting alternative had 7.40 px lettering.

The order of these trials matters. Trying to clear one pair early used up search states in a [ten-way junction](../tests/fixtures/junction-route-budget.diagram). The drawing lost nearly 3 px of fitted text and gained two bends. Saving one alternative for the end leaves the ordinary search intact. The winning drawing has 11.43 px lettering, 16 bends and one inline gap on the vertical arrow above Assign 7.

Where moving a caption outside would crowd another path, an inline gap can still be clearer. Fixed labels and endpoints can also rule out a move. The solver's searches are bounded, so a lower score does not establish a global minimum.

A higher search budget can change which candidates the solver tries. I reran 40 of the junctions above with the default limit of 4,096 states. Compared with the smaller limits in the same build, gaps on pairs fell from 25 to six. Energy fell in 18 drawings and rose in two. In one, the two paths from Review 1 to Dispatch took a detour. The other had two uninterrupted pairs at either limit, with larger type at 256 states. Both examples also scored higher at the larger limit in the earlier engine. Comparing the **two engines at the same default limit**, 31 of the 40 improved and nine tied.

## Following connections between layers

![Stacked views with a long bypass and several arrows into one queue](stack-comparison.png)

In the first pair, trace the dashed route from Search through Session store to Host A. Reversing the order of the middle layer lets the eye follow four separate chains. The long bypass has room on the outside. In the second pair, Billing and Accounts both make a read request. The two arrowheads used to coincide and one caption disappeared. The revised drawing separates all three tips at Queue.

I generated 56 small examples and 80 with up to five layers, including long operation names, links that skip a layer, return arrows and fixed port sides. I rendered each straight on and at tilts of 0.4 and approximately π/4 radians. Comparing the same 408 views to revision `9fe3988` gave these results.

| Measure | Original | Revised |
| --- | ---: | ---: |
| Missing captions among 2,787 links between layers | 40 | 0 |
| Views with painted collisions or clipping | 254 | 0 |
| Endpoints within 6 px of a preceding endpoint on a link between layers | 812 | 0 |
| Estimated intersections involving a link between layers | 2,738 | 525 |
| Views with at least one such intersection | 353 | 163 |
| Bends on links between layers | 4,116 | 7,030 |
| Combined length of these paths in px | 1,245,733 | 1,330,858 |

For each link between layers I checked both ends against previously drawn links between layers, counting each crowded tip once. I estimated path lengths and intersections from the SVG, approximating each rounded corner with three straight segments. The count excludes endpoints and follows centerlines across dashes and masked text. It can differ from the number of visible crossings. Intersections decreased in 332 views and increased in nine. The [nested bypasses](../tests/fixtures/stack-nested.diagram) illustrate the benefit of testing a second routing order. The outside route to Host A takes more space but clears the inner one. Fixed ports can leave a tangle near an endpoint even when every caption has room.

A close-up of [three requests at Fleet dispatcher](../tests/fixtures/stack-corners.diagram) caught a problem that counting intersections missed. The dashed lines for “reindex” and “retry if the request times out” ran less than half a pixel apart at the turn. Shifting both bends of each path gives them separate tracks. The [browser test](../scripts/stack-regression-test.cjs) checks the rounded paths and the [native tests](../src/spatial/vias.rs) check the straight segments. A repeated **named** port still represents a shared attachment. The tests for separation use independent slots.

## Measurements for ordinary diagrams

The [1,000-case set](../scripts/layout-sample-cases.cjs) covers 834 distinct sources. Several seeds generate identical grids or other fixed structures. The first batch has 648 examples. I added 288 with fresh seeds and 64 from a [second generator](../scripts/layout-exploration-cases.cjs). I used the later examples to find further problems, so these results describe a regression set. They cannot estimate performance on a random population of user diagrams.

The comparison uses the 999 sources that both `9fe3988` and the compiler used for the [earlier review](higher-energy-cases.md) rendered. One source, [8d238769-mixer](../tests/fixtures/8d238769-mixer.diagram), originally panicked when the ends of a port interval differed by a rounding error. The repaired drawing retains all 19 arrows and 18 captions and has one crossing. Including it gives 31 crossings in 24 drawings. The other 976 drawings have no proper crossings.

| Measure on matching inputs | Original | Revised |
| --- | ---: | ---: |
| Diagrams with a proper crossing | 148 | 23 |
| Proper crossings | 494 | 30 |
| Bends | 10,972 | 8,505 |
| Total connector length in px | 3,185,895 | 2,119,297 |
| Captions needing a leader | 107 | 0 |
| Short interior runs between turns | 183 | 0 |
| Median ratio of longer to shorter side | 2.43 | 1.71 |
| 95th percentile of that ratio | 7.58 | 3.03 |

Crossings declined on 148 matching inputs and increased on none. Bends increased on 292, and 64 used both more bends and more line. The reader benefits when those turns separate crowded branches or bring a long row back into view. The tree `9cb86f33-tree` illustrates the cost.

The [measurements](../scripts/layout-audit-metrics.cjs) merge consecutive straight segments before counting intersections. A proper crossing passes through the interior of both strokes. A shared shaft, a pair of elbows meeting like a junction and two branches leaving a common named port are separate cases. A short run measures less than 12 px between two turns. Length is the sum of the distances between route points, rounded per diagram. The aspect ratios use the rounded width and height of the SVG viewBox. The measurement uses centerlines before corner rounding and excludes box outlines.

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

To compare search settings and examine the eight cost terms, run `npm run audit:energy`. This quick sample generates 54 pairs. Open `artifacts/layout-energy/index.html` in a current browser. The HTML file includes the drawings, sources and matching review notes and works offline. The adjacent `results.json` contains the measurements. Use the arrow keys to move between examples. Select a drawing to inspect at its original size. The full run and a custom sample use the following commands.

```sh
npm run audit:energy -- --review-set
npm run audit:energy -- --seeds 0x5d96c045,0x63e84d1f --output artifacts/custom-energy
```

The [case generator](../scripts/layout-energy-cases.cjs) records the seeds for the full review, including `0x7164abcd` and `0x917dc0de` for the additional workflows. For the separate check of 444 drawings, seed `i` was `(0xa0b0724d + i * 0x9e3779b9) mod 2^32` for `i` from 1 to 128. I used the `merge`, `tree` and `parallel` families from the sample generator and the `tier` family from `workflows`. A [review note](layout-energy-notes.json) appears only when the SHA-256 of the two exact SVGs separated by a zero byte still matches the inspected pair.

Open `artifacts/layout-samples-1000/index.html` to see the gallery and the source files. To repeat the additional 144 cases, use the eight seeds below. For another batch, choose distinct nonzero 32-bit seeds and a separate directory.

```sh
npm run test:layout-samples -- --seeds 0xc4788dfd,0x95f2184e,0xf07ed4da,0xa82438a2,0x13290f11,0x284994f5,0x21430fad,0x88e10aec --output artifacts/new-examples
```

The five-round review has a separate baseline and exploration set. I inspected all 220 distinct images in that review and a selection of the larger generated set. I checked the structure at page fit and inspected difficult captions and crossings at readable zoom. The [recorded critiques](layout-quality-review.json) refer to individual SVG hashes. If a hash changes, inspect the actual drawing before updating its review. The confirmation passes establish repeatability. They do not supply aesthetic judgments.

Text measurements depend on font availability. Large graphs can still require pan and zoom. The [verification notes](verification.md) list the browser and integration checks, including which platforms still need hardware testing.
