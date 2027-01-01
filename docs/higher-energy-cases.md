# Case notes for the 126 higher scores

These are the [visual review](audit.md#reviewing-the-126-higher-scores) notes for the 126 distinct inputs where enabling search raised energy at revision `b2761c0`. In each pair I traced the arrows at page fit and checked the harder captions at a larger size. To see a revised drawing, run the [full review](audit.md#reproduce-the-review) at `cb5a3b3` and search the gallery for its ID. Run the same command at `b2761c0` for the earlier pair.

## The 14 drawings marked for repair

The two numbers after each ID give the energy with search on, before and after the change. Each revised drawing also scored below its version with search off.

### Merges

- `2ced0093-merge` (868.0 → 620.5) The two pairs of inputs were squeezed into the ends of a narrow column. The revised drawing puts “validate access” above its arrow and keeps the two arrivals at Browser distinct. Two bends disappear.
- `3f23eef7-merge` (1,330.9 → 1,080.3) The diagonal chain left most of the top right and bottom left empty. A horizontal fold gives “handoff” a straight path to Ledger. Ledger’s “read” still runs around Billing, but its arrowhead enters Auth from the side, separate from Billing’s downward arrow.

### Trees that folded

- `15b39110-tree` (2,117.6 → 1,337.7) Seven levels made the words tiny and left two corners empty at page fit. Following Gateway across to Checkout, then Ledger back to Worker, uses the page more evenly. “Update metadata” is now on a long horizontal run.
- `588e4fb-tree` (1,004.1 → 626.4) The words “update metadata” were tucked alongside a narrow vertical run from Gateway. The fold gives them the top row and keeps the two leaves branching off API clearly separated.

### Pipelines with new spacing

- `4b5b9c34-parallel` (435.8 → 371.8) The return from Checkout stretched across a blank column. Moving Ledger under Gateway brings “notify” back to a short central arrow. Worker finishes directly below Checkout.
- `fca6647c-parallel` (395.9 → 341.2) The three return arrows dwarfed the short pair below. They now share the same column spacing as API and Worker. Each caption has its own visible attachment.
- `bd84449f-parallel` (725.5 → 628.7) “Update metadata” stretched almost across the whole diagram. Four rows of three bring Gateway back into the middle. At the turn below API, “notify” and “events” flank the central “accept” path.
- `1d47b158-parallel` (525.6 → 466.4) The old return pushed “validate access” past the left margin of Ledger. Both labeled pairs now run horizontally through Ledger, leaving room near the API turn.
- `7b49826a-parallel` (422.3 → 369.8) The “accept” and “audit” pair originally spanned the entire width. Both now fit between the last two columns while API and Worker stay on one row.
- `95f2184e-parallel` (429.0 → 385.7) “Write” and “retry” used to run across a whole extra column. Shifting the two short rows right aligns the lower boxes and keeps the Gateway pair readable.
- `3f23eef7-parallel` (502.9 → 455.3) The long “notify” arrow left most of the top row blank. Starting Browser over Checkout keeps that first step short and lets the three paths from Auth return in parallel. The bottom row ends at Worker.
- `a596453a-parallel` (485.6 → 466.1) Cache drifted right of Browser and the middle columns shifted too. All four columns now line up. A little extra line length is worthwhile here.
- `3986a15a-parallel` (407.4 → 381.4) Gateway, Ledger and Cache were slightly staggered. They now share a centerline, with the two “audit” labels on opposite sides of the pair and the shorter height preserved.

### Linked branches

- `7164abcd-tier-07` (6,092.7 → 3,400.7) The original five arrivals on one side of Build index crowded both outside paths. Two now enter from above, two from below and one straight across. One extra line of space compared with search off separates Review from Issue token and keeps “needs review” beside the turn to Cold archive.

## Three more changes from the same rules

These pipelines were already readable. I checked that the tighter column spacing preserved the features that worked.

- `524d644e-parallel` (763.4 → 621.2) Billing was already on the last row. Moving Checkout onto the first row shortens the three Gateway arrows and preserves that ending. The two labels by the Worker turn sit on opposite sides.
- `d57c1210-parallel` (476.8 → 381.5) The earlier layout kept the boxes together, but “check” and the “accept” and “notify” pair were long. Moving Auth to the top shortens all three and keeps the three paths from API horizontal.
- `28098c74-parallel` (413.5 → 386.7) A subtle shift straightens the columns. Worker is directly below Gateway, and API is directly below Auth. The two short links between them still have separate labels.

## The 109 drawings kept as they were

These notes compare search off with search on. I kept the higher cost where the drawing made it easier to match words to lines or follow a group of related arrows. Each of these SVGs stayed byte for byte identical.

### Four inputs and four outputs

- `63e84d1f-ingest` Browser and Auth both send “update metadata”. The two labels sit over separate inlets, and the matching output to Cache lines up with Browser. This is worth the extra bends.
- `fcd657a0-ingest` The unlabeled top inlet stays apart from Gateway’s “accept”. The lower “retry” from Checkout and “input” into Search both have room above their own runs.
- `b617f560-ingest` The two “validate access” arrows approach Ledger in adjacent rows. Both arrive from the left, which makes it easier to distinguish their sources.
- `15b39110-ingest` The top “accept” label sits level with Browser. The long “update metadata” has a full horizontal run to Search.
- `ea77f423-ingest` Two copies of “validate access” leave Worker. The unlabeled line between them terminates at Events and keeps the two labeled lines distinct.
- `1d8d8a7a-ingest` The “check” arrow into Events ends horizontally in the same row as the word. It is easy to follow past “validate access” above it.
- `5521f303-ingest` “Write” and “validate access” mirror each other on the two lower rows. Both groups use the same order and spacing.
- `3f23eef7-ingest` “Accept” and “validate access” alternate on the four outgoing lines. A column of captions exposes the pattern immediately.
- `fca6647c-ingest` The top “input” and “validate access” captions line up with Browser and Cache. The unlabeled Events arrow ends horizontally, away from the upper bend.
- `88e10aec-ingest` The repeated “update metadata” labels at Gateway and Checkout have a short “retry” between them. Incoming tips are distinct.
- `c4788dfd-ingest` The “update metadata” lines to Events and Search sit in different rows with the unlabeled Billing line between. There is no upward hook into Events.
- `284994f5-ingest` “Retry” and “check” occupy the middle lanes into Ledger. The longer upper and lower captions fit without pushing the labels out of line.
- `d1d91f02-ingest` Gateway’s “read” and Auth’s “check” both run right. Even the unlabeled Events connection gets a separate exit from Worker.
- `c405ae4c-ingest` “Handoff” leads directly to Events, between the two copies of “validate access”. No need to trace a bend below the destination.
- `21430fad-ingest` The short “accept”, “audit” and “notify” labels form a column above the longer “validate access” entry. The straight center remains easy to follow.
- `a82438a2-ingest` “Update metadata” at the upper left and lower right stays on the long part of each path. All four tips at Ledger remain visible.
- `1b0b71e1-ingest` Putting “update metadata” level with Gateway makes it clear which row owns the long text. Shorter actions form a tighter group beside the destinations.
- `99c79dd8-ingest` “Apply” occurs on three outputs. Keeping the words in a column makes the longer exception, “update metadata” to Billing, easy to spot.
- `7b49826a-ingest` “Input” from Browser and Auth frames the “handoff” inlet. “Validate access” reads across to Events without a turn at the tip.
- `5c134da6-ingest` The top and bottom inlets bend close to Ledger. That leaves room for Gateway’s long “validate access” and Auth’s short “notify” to line up.
- `24699ebb-ingest` “Retry” at Cache and Events is clear on two neighboring rows. One does not have to read back down a vertical return to identify the second destination.
- `8d238769-ingest` The “check” arrows on both sides line up with Auth and Billing. There is enough space on the upper right run for “update metadata”.
- `bd84449f-ingest` “Events” appears on both top runs. The two words and their markers sit in the source and destination rows, away from the central flow.
- `3986a15a-ingest` Both “write” labels sit in the second row, one near Gateway and one leading directly to Events. The empty upper inlet is easy to follow too.
- `7cf9a4cd-ingest` The two “retry” labels flank the central path on the same row. The extra width on the left serves the longer “validate access” caption above.
- `1e67e67d-ingest` Checkout’s “update metadata” has its own clear bottom lane. The blank Auth connection stays separate on entering Ledger.
- `559daa73-ingest` The “events” label belongs to Billing. With the exits in rows it is clearly one level below the unlabeled arrow to Events.
- `d8e3fa75-ingest` The two lower “retry” arrows from Worker have their own destinations and marks. The third “retry” is on the opposite side, beside Auth.
- `650ebdd-ingest` “Notify”, “handoff” and “validate access” align above the three lower output paths. The larger right-hand gap fits the bottom caption.
- `94a637b9-ingest` The upper input “accept” and the exit “accept” to Billing stay on their own lines. “Apply” finishes horizontally at Events.
- `28098c74-ingest` The two bottom “accept” captions balance each other. The Billing run has room for “update metadata” without shifting its neighbors.
- `ff392d79-ingest` “Validate access” appears twice at the lower left and “apply” twice at the right. Consistent arrival directions make all four labels easy to assign.
- `19be0cdb-ingest` “Events” on the top output leads to Cache. Leaving Events one row lower with its own “apply” arrow prevents the label from reading as a continuation of the box name.
- `93bacd15-ingest` The two “events” inlets and the two “check” outputs use the same second and fourth rows. The longer top caption leaves the order intact.
- `1d47b158-ingest` The Events line carries “update metadata” all the way to the box on one horizontal run. That makes it easier to tell apart from the short path above.
- `3c7d0c84-ingest` The two upper inputs are unlabeled. Their arrowheads both face right, just above the labeled pair from Auth and Checkout.
- `5d96c045-ingest` Worker sends only two labeled messages, “read” and “notify”. The two empty outer paths surround this pair evenly.
- `1006d2a6-ingest` “Apply” repeats on adjacent output lanes to Events and Billing. They have the same length and orientation, with a distinct arrowhead on each.
- `2ced0093-ingest` The unlabeled Events output sits between “validate access” and “check”. Ledger’s four arrivals mirror the spacing of Worker’s exits.
- `a70d7d2a-ingest` “Handoff” changes row between the two groups. A clear marker beside Auth and another beside Events make the two occurrences easy to distinguish.
- `f07ed4da-ingest` The “handoff” pair to Events and Billing has even vertical spacing. Both arrows meet the boxes from the left.
- `4790d23e-ingest` Two “handoff” paths come from Auth and Checkout. The third leads to Events. Putting all three captions beside their own rows makes the repetition manageable.
- `763bb16a-ingest` The lower pair of labels, “events” and “read”, is repeated in the same order on both sides of the central path. The even row spacing highlights this.
- `99d1a5c5-ingest` The two “retry” outputs align below the “events” arrow. All three finish horizontally, leaving clear separation from the upper “read”.
- `8ab4ffe5-ingest` The “apply” labels on both lower outputs line up with Billing and Search. The input “apply” stays close to Checkout.
- `3b303233-ingest` The unlabeled bottom runs frame a compact center. The short “audit” and “input” labels line up with the two outermost boxes on top.
- `f5185d4f-ingest` “Check” leads to both Cache and Search. The four exits start on one side of Worker, so the repeated labels are easy to trace to opposite ends of the list.
- `1c1a65ea-ingest` “Notify” at Cache and Events is easier to read in two neighboring rows. The blank line to Billing separates them from “accept”.
- `ea8fa3cb-ingest` The two “audit” labels have their own marks between their source boxes and Ledger. Both remain clear at page fit.
- `7d893bd-ingest` “Events” belongs to Billing, just below “audit” to Events. Separate horizontal tips remove the temptation to follow the label up into the wrong box.
- `524d644e-ingest` The mirrored empty paths at the top leave space for the two labeled “events” inputs below. Both tips at Ledger point the same way.
- `551de03c-ingest` The “input” arrow from Browser and “handoff” into Cache have short horizontal runs beside the boxes. The middle remains a straight read from Ledger to Worker.
- `13290f11-ingest` The “notify” pair to Ledger stays together. The third “notify” on the right ends directly at Events and is separated from “write” to Billing.
- `38383995-ingest` “Apply” from Gateway and Checkout is separated by “write” on the Auth line. The order of the four tips matches the input rows.
- `588e4fb-ingest` An unlabeled path on each side of the top row frames the repeated pattern. “Accept” into Events runs level with its destination.
- `f9a61041-ingest` “Audit” leaves Browser and appears again beside Billing and Search. The two lower uses are on adjacent lines with separate endpoints.
- `c127dcea-ingest` “Write” to Cache and Events appears twice at the top. Both markers sit just before the destinations, with “audit” and “notify” below.
- `3ed3e96-ingest` The two sides begin with “write” and “audit” in the same order. Lining them up makes that symmetry visible.
- `95f2184e-ingest` Three exits carry “input”. Keeping all exits parallel makes “audit” to Billing stand out as the one exception.
- `60399db2-ingest` The wide spacing is unnecessary for these short verbs. All four inlets have their own label positions and the two unlabeled outlets are still distinct.

### Hubs

- `1e67e67d-spider` In the compact layout, the upper exits rise from Browser in a tight cluster. Giving the right side to outputs makes both “handoff” arrows easy to trace to Events and Billing.
- `93bacd15-spider` Six inputs compete for space around Browser. The verticals at the bottom disappear from view as an obstacle when each input ends on the left face instead.
- `38383995-spider` The symmetric four-by-four fan gives both “check” and “read” their own approach. The arrows into Auth and Ledger no longer turn at their tips.
- `c4788dfd-spider` “Update metadata” and “events” have more space beside API and Worker. The central staggered entries into Browser remain distinct at the smaller size.
- `a70d7d2a-spider` The “notify” and “write” inputs used to meet a tangle of vertical paths. They now approach Browser side by side, and “read” to Cache continues straight.
- `c127dcea-spider` “Check” into the cylinder and “check” out to Ledger have separate, horizontal endpoints. The long “update metadata” line finishes cleanly at Auth.
- `f9a61041-spider` This version uses more width, but “validate access” has its own row beside Worker and “update metadata” fits level with API. The central “retry” remains straight.
- `88e10aec-spider` The paths from API and Worker no longer approach through the gap between them. Their “handoff” and “apply” labels line up with the source boxes.
- `f5185d4f-spider` Following “check” to Auth used to mean tracing a loop around Ledger. The line now goes straight into Auth above the Ledger path.
- `60399db2-spider` Checkout’s “update metadata” has its own horizontal run. It no longer hangs underneath the turn from Browser.
- `7cf9a4cd-spider` “Update metadata” sits on the straight path into Browser and then on the straight path to Ledger. The longer “validate access” labels have separate lines above them.
- `3986a15a-spider` “Validate access” and “audit” were squeezed between Checkout and Cache. They now have a separate lane from each box into the left face of Browser.
- `21430fad-spider` The connection to Auth used to circle Checkout. It now terminates on the same face as the five other outputs, with the two “read” labels easy to locate.
- `63e84d1f-spider` The extra width shortens the mark connecting “validate access” to the API line. The two “audit” messages leave from the same face of Browser.
- `99c79dd8-spider` The two diamonds at the upper left each have a horizontal exit. This moves “check” out of the gap above Ledger and puts “events” level with Gateway.
- `d1d91f02-spider` The connections to the central diamond are spread along its sloping sides. “Notify” sits with Checkout, away from the blank Worker line, and “validate access” fits beside API.
- `2ced0093-spider` The Gateway path used to wrap around Checkout. Giving it the top inlet puts its “apply” label back beside Gateway, clear of Checkout’s “handoff”.
- `3ed3e96-spider` The Auth path goes directly to the top inlet. It no longer encircles the Ledger queue, which has its own “check” arrow.
- `763bb16a-spider` Moving “handoff” to Gateway’s own row removes a loop around Checkout. “Update metadata” gets a direct run into Worker on the opposite side.
- `28098c74-spider` At the upper right the route into Auth used to wind around the Checkout diamond. Both now have separate approaches from the left.
- `d8e3fa75-spider` The long “update metadata” and “validate access” labels sit on neighboring exits. The upper “handoff” no longer wraps around Checkout.
- `1b0b71e1-spider` “Read” belongs to the Checkout connection. Keeping that line above Ledger removes a loop that almost framed the Ledger box.
- `5d96c045-spider` Two adjacent “validate access” inlets run side by side, and “apply” to Checkout no longer loops around the Cache queue.
- `bd84449f-spider` The top route to Gateway avoids the outside of Checkout. Both “write” arrows now point right, on opposite sides of the central “audit” line.
- `94a637b9-spider` Here the arrangement runs down the page. “Update metadata” sits in the central vertical line between “retry” and “write”. The downward exit to Worker stays obvious.
- `7d893bd-spider` The arrow to Checkout stays above Ledger. With search off it loops around Ledger, making the “accept” and “audit” labels harder to separate.
- `19be0cdb-spider` Ledger and API get straight, well-separated entrances. “Check” and “audit” no longer crowd one another immediately before Browser.
- `7b49826a-spider` The cost difference is tiny. Removing the loops around Checkout and Ledger on opposite sides makes both sets of six paths easier to read.

### Splits

- `99c79dd8-split` The six branches run in order between Browser and Cache. “Handoff” and “validate access” reach Checkout and Ledger on their own rows, with no change of reading direction.
- `4790d23e-split` The words “input” and “update metadata” occupy the top row through Gateway. Two separate “audit” arrows come into Cache from Auth and Checkout.
- `d5b519ae-split` The upper line has enough room for “update metadata” before Gateway. On the right, “retry” and “check” can be followed straight into the two middle inputs at Cache.
- `5d96c045-split` The three “accept” labels are easy to place, with two at the left and one on the way to Cache. The six inputs on Cache are visible together.
- `1e67e67d-split` The page loses 210 px in height without using more width. All six branches stay in order and the central pair reaches the sloped edge of Cache separately.
- `bdae19a3-split` The “audit” and “check” paths at Checkout are level with the box. The two longer “validate access” labels have room on the paths above and below.
- `284994f5-split` The diamond at Browser has six distinct rightward exits. The lower “accept” and “update metadata” paths run along the same row through Worker.
- `15b39110-split` The queue and diamond have room for six paths each. Checkout and Ledger keep their separate middle tracks from Browser all the way to Cache.
- `588e4fb-split` The middle path through Ledger remains straight. The other six branches meet the sloping sides of Events in order. At page size the two matching “audit” labels are easier to read.

### Trees

- `5b939bfe-tree` The parent above each group makes the subtrees clear. There is room beside the right branch for all three lines of “validate organization access”.
- `c405ae4c-tree` Browser sits over its five children. “Validate access” and “handoff” are easy to follow straight down the branch under Auth.

### Forests

- `5d96c045-forest` Centering the isolated Worker balances two straight rows. “Update metadata” and “validate access” have their own long spans.
- `284994f5-forest` The two cylinders at the right line up. Worker is clearly a separate diamond below the paths, with more even margins on both sides.
- `7cf9a4cd-forest` The short verbs along the two paths have breathing room and the unconnected Worker is centered below them. All four links are straight.
- `b617f560-forest` The Worker queue is visually separate below the two rows. “Check” and “accept” stay well clear of Gateway. The energy difference is less than one point.

### Parallel arrows

- `1e67e67d-parallel` The two arrows from API to Worker are long, but Reports fits on the final row alongside Policy. Making the diagram narrower would cost an extra row for that one node.
- `3c7d0c84-parallel` The wide top “read” line buys two full rows. Both ends line up. The cheaper alternative with search disabled left Worker alone on a third row.
- `b617f560-parallel` The last row accommodates Billing without separating it from Events. The four paths out of Worker have clear shafts and the two “events” labels sit beside different destinations.
- `bdae19a3-parallel` Keeping “handoff”, “read” and “write” in a single vertical stack of inline captions makes the three parallel paths easy to follow, even at the cost of a longer run.
- `1b0b71e1-parallel` Policy and Reports share the last row with the rest of the path. The three returns out of Events leave enough space for the labels, and both edges of the diagram line up.
- `d5b519ae-parallel` Two rows suffice and the last “retry” stays beside Events. The earlier search-off arrangement put Events on a row of its own.
