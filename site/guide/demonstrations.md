---
aside: false
---

# Domain demonstrations

Three end-to-end demonstrations pair declarative `.diagram` models with runnable Rust programs in [`examples/`](https://github.com/robot-head/smarter-diagrams/tree/main/examples):

1. **Kubernetes operator reconciliation loop** — custom resource `#spec`/`#status` record ports, informer/workqueue/reconciler feedback, queue overload simulation, and bounded SAT verification of finalizer cleanup.
2. **Outernet Council NMTS fragment** — lowering [`nmts.v1.Fragment`](https://github.com/outernetcouncil/nmts) entities (`EK_*`) and relationships (`RK_*`) into nested platforms, logical/physical strata, and temporospatial contact-window diffs.
3. **Grafana service graph and OTLP drift** — converting Tempo `traces_service_graph_request_*` RED span metrics into an annotated topology and reconciling live OpenTelemetry spans to surface undeclared calls.

## 1. Kubernetes operator reconciliation loop

[Open in the editor](/demo/?example=kube-operator) · [Download `kube-operator.diagram`](/examples/kube-operator.diagram)

Kubernetes controllers act as level-triggered feedback loops rather than linear request pipelines. `PostgresCluster CR` declares separate `#spec` and `#status` record ports on `kube-apiserver`; `ListWatch Informer` populates `Indexer Cache` and enqueues keys into `RateLimitingQueue`; `Reconciler` reads cached state without hitting `etcd`, patches owned `StatefulSet & Svc` resources via server-side apply, and requeues transient `409 Conflict` errors with exponential backoff.

Switch between **Canonical graph**, **View: control_loop**, and **View: owned_resources** below:

```diagram views=control_loop,owned_resources
kubectl: "kubectl / GitOps" [shape: actor] @sim(rate: 45, service_rate: 160)

apiserver: "kube-apiserver" {
  sts: "StatefulSet & Svc"
  cr: "PostgresCluster CR" [shape: class, stereotype: "CustomResource", methods: "+reconcile(ctx: Context): Result"] {
    port spec: ClusterSpec [side: W, pos: 1]
    port status: ClusterStatus [side: E, pos: 2]
  }
  etcd: "etcd Quorum" [shape: database] @sim(service_rate: 180)
  sts -> etcd: "store"
  cr -> etcd: "RAFT"
}

operator: "Operator Controller" {
  informer: "ListWatch Informer" @sim(service_rate: 150, queue_cap: 160)
  workqueue: "RateLimitingQueue" [shape: queue] @sim(service_rate: 95, queue_cap: 140)
  cache: "Indexer Cache" [shape: cache]
  reconciler: "Reconciler" @sim(service_rate: 65, queue_cap: 90, retry: exp_backoff(0.4, 0.25))

  informer -> workqueue: "key"
  informer -> cache: "sync"
  workqueue -> reconciler: "pop"
  cache -> reconciler: "get"
  reconciler -> workqueue: "requeue"
}

kubectl -> apiserver.cr#spec: "apply"
apiserver.cr -> operator.informer: "watch"
operator.reconciler -> apiserver.cr#status: "status"
operator.reconciler -> apiserver.sts: "SSA patch"

zone rbac "Controller RBAC scope" around [apiserver.sts, apiserver.cr] {
  padding: 1.15g
  tint: oklch(0.79 0.08 175 / 0.16)
}
view control_loop {
  include apiserver.cr -> operator.informer -> operator.workqueue -> operator.reconciler -> apiserver.cr
}
view owned_resources {
  include kubectl -> apiserver.cr -> operator.informer -> operator.workqueue -> operator.reconciler -> apiserver.sts -> apiserver.etcd
}
flow converge "Converged reconciliation" {
  kubectl -> apiserver.cr#spec
  apiserver.cr -> operator.informer -> operator.workqueue -> operator.reconciler -> apiserver.sts -> apiserver.etcd
}
```

### Simulate workqueue bursts and check finalizer invariants

[`examples/kube_operator_reconcile.rs`](https://github.com/robot-head/smarter-diagrams/blob/main/examples/kube_operator_reconcile.rs) compiles `kube-operator.diagram`, projects `control_loop`, drives a watch-storm burst through `Simulation`, and verifies through horizon 12 that a PVC is never orphaned while the finalizer remains attached:

```rust
use std::collections::BTreeMap;
use smarter_diagrams::{
    compile,
    formal::{self, CheckResult, Invariant, State, Transition, TransitionSystem},
    simulation::Simulation,
};

let source = std::fs::read_to_string("examples/kube-operator.diagram")?;
let diagram = compile(&source)?;

let mut sim = Simulation::from_scene(&diagram.scene)?;
sim.set_rate("operator.informer", 220.0)?;
for _ in 0..80 {
    sim.tick()?;
}
assert!(sim.nodes["operator.workqueue"].queued > 0.0);

let model = TransitionSystem {
    states: vec![
        State {
            name: "Ready".into(),
            variables: BTreeMap::from([("volume_state".into(), "bound".into())]),
        },
        State {
            name: "DeletedCleanly".into(),
            variables: BTreeMap::from([("volume_state".into(), "reclaimed".into())]),
        },
    ],
    initial: vec![0],
    transitions: vec![Transition {
        from: 0,
        to: 1,
        event: "detach_pvc_and_clear_finalizer".into(),
        edge: None,
    }],
};
let no_orphan_pvc = Invariant::Never {
    variable: "volume_state".into(),
    value: "orphaned".into(),
};
assert!(matches!(
    formal::check(&model, &no_orphan_pvc, 12)?,
    CheckResult::SafeThrough { horizon: 12 }
));
```

Run the full example (pass an optional output directory to write both SVGs):

```sh
cargo run --locked --all-features --example kube_operator_reconcile
```

## 2. Outernet Council NMTS fragment

[Open in the editor](/demo/?example=nmts-fragment) · [Download `nmts-fragment.diagram`](/examples/nmts-fragment.diagram)

The [Outernet Council Network Modeling for Temporospatial Systems (NMTS)](https://github.com/outernetcouncil/nmts) protobuf schema (`nmts.v1.Fragment`) models terrestrial, submarine, aviation, and orbital networks as typed `Entity` vertices (`EK_PLATFORM`, `EK_NETWORK_NODE`, `EK_MODULATOR`, `EK_ANTENNA`, `EK_PHYSICAL_MEDIUM_LINK`, `EK_SDN_AGENT`, `EK_PORT`) connected by typed `Relationship` edges (`RK_CONTAINS`, `RK_TRAVERSES`, `RK_SIGNAL_TRANSITS`, `RK_CONTROLS`).

Mapping `RK_CONTAINS` into scoped containers and separating `logical` packet entities from `physical` RF/optical hardware produces a multi-stratum model where `rf_chain` isolates the 29.5 GHz Ka-band carrier path and `logical_bearer` collapses the physical RF chain into a single `via` summary hop between `Gateway Router` and `Onboard Switch`:

```diagram views=rf_chain,logical_bearer
strata [logical, physical]

gs_arlington: "GS Arlington (EK_PLATFORM)" {
  sdn_gs: "Spacetime SDN\n(EK_SDN_AGENT)" [stratum: logical]
  gs_node: "Gateway Router\n(EK_NETWORK_NODE)" [stratum: logical]
  mod_ka: "DVB-S2X Mod\n(EK_MODULATOR)" [stratum: physical]
  ant_gs: "4.5m Ka Dish\n(EK_ANTENNA)" [stratum: physical]

  sdn_gs -> mod_ka: "RK_CONTROLS"
  gs_node -> mod_ka: "RK_TRAVERSES"
  mod_ka -> ant_gs: "RK_SIGNAL_TRANSITS"
}

ka_uplink: "Ka Uplink 29.5 GHz\n(EK_PHYSICAL_MEDIUM_LINK)" [shape: queue, stratum: physical]

leo_142: "LEO-142 Sat (EK_PLATFORM)" {
  ant_sat: "Phased Array\n(EK_ANTENNA)" [stratum: physical]
  demod_ka: "Ka Demod\n(EK_DEMODULATOR)" [stratum: physical]
  sat_node: "Onboard Switch\n(EK_NETWORK_NODE)" [stratum: logical]
  isl_port: "Optical ISL0\n(EK_PORT)" [stratum: physical]

  ant_sat -> demod_ka: "RK_SIGNAL_TRANSITS"
  demod_ka -> sat_node: "RK_TRAVERSES"
  demod_ka -> isl_port: "RK_SIGNAL_TRANSITS"
}

gs_arlington.ant_gs -> ka_uplink: "RK_SIGNAL_TRANSITS"
ka_uplink -> leo_142.ant_sat: "RK_SIGNAL_TRANSITS"

zone contact_window "Contact window T+120s..540s" around [ka_uplink] {
  padding: 1.4g
  tint: oklch(0.80 0.09 205 / 0.18)
}
view rf_chain {
  include gs_arlington.mod_ka -> gs_arlington.ant_gs -> ka_uplink -> leo_142.ant_sat -> leo_142.demod_ka
}
view logical_bearer {
  include gs_arlington.gs_node
  include leo_142.sat_node
}
```

### Lower `nmts.v1.Fragment` JSON and diff orbital handoffs

[`examples/nmts_fragment.rs`](https://github.com/robot-head/smarter-diagrams/blob/main/examples/nmts_fragment.rs) parses an `nmts.v1.Fragment` payload, emits `.diagram` declarations, computes independent `logical` and `physical` planes with cross-stratum vias through `spatial::strata`, and renders a Spatial Git beam-handoff SVG (`T+120s` vs. `T+545s` LEO handoff) via `spatial::compare` and `spatial::diff_svg`:

```rust
use smarter_diagrams::{LayoutOptions, compile, spatial};

let window_a = compile(
    "strata [logical, physical]\n\
     gs_router: \"Gateway Router\" [stratum: logical]\n\
     ant_gs: \"4.5m Ka Dish\" [stratum: physical]\n\
     leo_142: \"LEO-142 Array\" [stratum: physical]\n\
     gs_router -> ant_gs: \"RK_TRAVERSES\"\n\
     ant_gs -> leo_142: \"RK_SIGNAL_TRANSITS\"\n",
)?;
let stack = spatial::strata(&window_a.scene, &LayoutOptions::default(), 0.35)?;
assert_eq!(stack.planes.len(), 2);

let window_b = compile(
    "strata [logical, physical]\n\
     gs_router: \"Gateway Router\" [stratum: logical]\n\
     ant_gs: \"4.5m Ka Dish\" [stratum: physical]\n\
     leo_143: \"LEO-143 Array\" [stratum: physical]\n\
     gs_router -> ant_gs: \"RK_TRAVERSES\"\n\
     ant_gs -> leo_143: \"RK_SIGNAL_TRANSITS\"\n",
)?;
let handoff = spatial::compare(&window_a.scene, &window_b.scene, &window_a.layout, &LayoutOptions::default())?;
let handoff_svg = spatial::diff_svg(&handoff, 1.0)?;
assert!(handoff_svg.contains("<svg"));
```

Run the NMTS fragment pipeline:

```sh
cargo run --locked --all-features --example nmts_fragment
```

### Synthetic rings in the current compiler

Run `npm run bench:nmts` to generate seven rings, compile each with both settings and count the nodes and edges in each SVG. Every platform contains eight entities. The planner can fold the ring across several rows. Following a long path in the output still requires zooming, even when the complete drawing fits a conventional screen shape.

These are Linux x86-64 release builds from January 1, 2027. Each time covers a fresh CLI process from diagram source through SVG output. The benchmark records conversion from NMTS separately. It takes the median of three runs through 160 entities, then one run for each larger case. The per-process timeout was 180 seconds. See the [measurements](/evidence/nmts-synthetic.json) and [test environment](/reference/performance).

| Entities | Connections | Default (ms) | `--no-explore-candidates` (ms) | Default SVG size in px |
| ---: | ---: | ---: | ---: | ---: |
| 24 | 18 | 8.45 | 10.44 | 2,581 × 1,848 |
| 64 | 48 | 16.27 | 23.88 | 4,639 × 1,848 |
| 160 | 120 | 37.83 | 78.88 | 6,558 × 3,712 |
| 320 | 240 | 74.32 | 346.08 | 8,776 × 5,576 |
| 640 | 480 | 192.90 | 675.43 | 12,103 × 7,440 |
| 1,280 | 960 | 427.49 | 3,181.94 | 16,538 × 11,168 |
| 2,560 | 1,920 | 1,056.94 | 12,797.90 | 23,192 × 14,896 |

### Historical comparison with `nmtscli export dot | dot -Tsvg`

The Windows x64 run on November 14, 2026 used an earlier layout engine and a 35-second timeout per stage. The [benchmark](https://github.com/robot-head/smarter-diagrams/blob/main/scripts/benchmark-nmts.cjs) timed `nmtscli export dot` and Graphviz `dot 16.1.1` separately on real fragments and synthetic rings. The chart, table and two Ethernet drawings below are from that run. Differences in hardware, builds and timeout settings limit comparisons with the Linux results.

![Log-log chart comparing nmtscli Prolog export, Graphviz dot -Tsvg, and smarter-diagrams layout and SVG render wall-clock time across 7 to 2560 NMTS entities](/figures/nmts-benchmark-chart.svg)

*Wall-clock time (ms) vs. NMTS entity count (log–log). Squares mark real `nmts/v1/examples` fragments; circles mark synthetic multi-platform fragments; × marks a 35 s timeout.*

| Fragment | Entities / Edges | `nmtscli` (Prolog) | `dot -Tsvg` | `nmtscli + dot` total | `smarter-diagrams` (default) | `smarter-diagrams` (`--no-explore-candidates`) | Canvas (`dot` vs `smarter-diagrams`) |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `nmts/v1/examples/internal_fabric` | 7 / 6 | 12.91 ms | 377.06 ms | 389.97 ms | 14.05 ms | 13.94 ms | `638×574` vs `1223×480` |
| `nmts/v1/examples/ethernet` | 17 / 18 | 16.86 ms | 375.70 ms | 392.56 ms | 174.42 ms | 168.65 ms | `1952×574` vs `2492×904` |
| `nmts/v1/examples/satellite_mef` | 45 / 26 | 101.09 ms | 352.06 ms | 453.15 ms | 47.76 ms | 47.53 ms | `6275×850` (7.4:1) vs `2112×2122` (1.0:1) |
| Synthetic (3 platforms) | 24 / 18 | 24.15 ms | 365.27 ms | 389.42 ms | 21.33 ms | 21.12 ms | `1941×1037` vs `3094×833` |
| Synthetic (8 platforms) | 64 / 48 | 116.41 ms | 363.37 ms | 479.78 ms | 68.67 ms | 68.01 ms | `5111×2297` vs `8419×833` (10.1:1) |
| Synthetic (20 platforms) | 160 / 120 | 1,144.30 ms | 383.39 ms | 1,527.69 ms | 288.11 ms | 287.68 ms | `10720×5321` vs `21198×833` (25.5:1) |
| Synthetic (40 platforms) | 320 / 240 | 8,489.49 ms | 421.20 ms | 8,910.69 ms | 1,035.55 ms | 1,043.01 ms | `9258×10361` vs `42496×833` (51.1:1) |
| Synthetic (80 platforms) | 640 / 480 | >35,000 ms timeout | — | blocked | 4,018.16 ms | 3,896.58 ms | `nmtscli` timed out; `85093×833` (102:1) |
| Synthetic (160 platforms) | 1,280 / 960 | — | — | blocked | 15,838.47 ms | 16,086.27 ms | `170287×833` (205:1 panorama) |
| Synthetic (320 platforms) | 2,560 / 1,920 | — | — | blocked | >35,000 ms timeout | >35,000 ms timeout | Both modes exceeded 35 s |

In this run, `dot -Tsvg` took 360–421 ms on the synthetic rings through 320 entities. The export stage reached 8.49 seconds at 320 entities and timed out at 640. The earlier `smarter-diagrams` engine kept containment relationships nested. It placed independent platforms in one row, which produced a 205∶1 panorama at 1,280 entities. Both settings exceeded the time limit at 2,560 entities.

#### Ethernet fragment with 17 entities and 18 edges

The drawings use the same `nmts/v1/examples/ethernet` inputs. Zoom in to compare the containment boundaries and queue connections.

**1. `nmtscli export dot | dot -Tsvg`** took 392.6 ms and produced a 1,952 × 574 px drawing. It represents `RK_CONTAINS` with arrows and leaves the internals of `sw1` and `sw2` outside any enclosing box.

![Graphviz dot render of NMTS ethernet example](/figures/nmts-mid-graphviz.svg)

**2. `smarter-diagrams`** took 174.4 ms and produced a 2,492 × 904 px drawing. It uses `RK_CONTAINS` to nest entities and routes orthogonal links between `sw1`, `sw2` and the logical link queues.

![smarter-diagrams render of NMTS ethernet example](/figures/nmts-mid-smarter.svg)

## 3. Grafana service graph and OTLP trace drift

[Open in the editor](/demo/?example=grafana-service-graph) · [Download `grafana-service-graph.diagram`](/examples/grafana-service-graph.diagram)

Grafana Tempo and Grafana Alloy's `servicegraph` connector pair client and server spans into Prometheus series (`traces_service_graph_request_total`, `traces_service_graph_request_failed_total`, `traces_service_graph_request_server_seconds_sum`, and `connection_type="database" | "messaging_system" | "virtual_node"`). Lowering those RED metrics into `.diagram` source attaches `@bind(otel: "service.name=...")` and `@sim(...)` capacities to every node while highlighting error-budget burn zones.

Switch between **Canonical graph** and **View: slo_hotpath** below:

```diagram views=slo_hotpath
ingress: "ingress-nginx" @sim(rate: 240, service_rate: 420) @bind(otel: "service.name=ingress-nginx")
frontend: "shop-frontend" @sim(service_rate: 300, queue_cap: 220) @bind(otel: "service.name=shop-frontend")
catalog: "catalog-api" @sim(service_rate: 240, queue_cap: 160) @bind(otel: "service.name=catalog-api")
checkout: "checkout-api" @sim(service_rate: 95, queue_cap: 120, retry: exp_backoff(0.3, 0.2)) @bind(otel: "service.name=checkout-api")
redis: "redis-cart" [shape: cache] @sim(service_rate: 520) @bind(otel: "service.name=redis-cart")
orders_db: "postgres-orders" [shape: database] @sim(service_rate: 150) @bind(otel: "service.name=postgres-orders")
kafka: "kafka-orders" [shape: queue] @sim(service_rate: 200, queue_cap: 240) @bind(otel: "service.name=kafka-orders")
payments: "payment-gw\n(virtual)" @sim(service_rate: 55, queue_cap: 80) @bind(otel: "service.name=payment-gw")

ingress -> frontend: "240 rps"
frontend -> catalog: "165 rps"
frontend -> checkout: "1.9% err"
catalog -> redis: "1ms"
checkout -> orders_db: "14ms"
checkout -> kafka: "60 rps"
checkout -> payments: "p95 184ms"

zone slo_burn "SLO error budget burn" around [payments] {
  padding: 1.15g
  tint: oklch(0.76 0.12 35 / 0.16)
}
view slo_hotpath {
  include ingress -> frontend -> checkout -> payments
  include checkout -> orders_db
}
flow tail_latency "p95 checkout trace" {
  ingress -> frontend -> checkout -> payments
}
```

### Reconcile live OTLP spans against the declared service graph

[`examples/grafana_service_graph.rs`](https://github.com/robot-head/smarter-diagrams/blob/main/examples/grafana_service_graph.rs) generates the service graph from Tempo RED edge metrics, reconciles live OTLP `SpanRecord` traces via `drift::observed_from_spans` and `drift::reconcile`, renders phantom undeclared calls (`checkout-api -> redis-cart`) with `drift::hydrate`, and synthesizes a lossless `TextPatch` via `drift::promote`:

```rust
use smarter_diagrams::{
    LayoutOptions, compile,
    drift::{self, SpanRecord},
};

let source = std::fs::read_to_string("examples/grafana-service-graph.diagram")?;
let diagram = compile(&source)?;

let spans = [
    SpanRecord {
        trace_id: "4bf92f3577b34da6".into(),
        span_id: "03".into(),
        parent_span_id: None,
        service: "checkout-api".into(),
    },
    SpanRecord {
        trace_id: "4bf92f3577b34da6".into(),
        span_id: "04".into(),
        parent_span_id: Some("03".into()),
        service: "redis-cart".into(),
    },
];
let observed = drift::observed_from_spans(&diagram.scene, &spans);
let report = drift::reconcile(&diagram.scene, &observed, None);
assert_eq!(report.phantom.len(), 1);

let hydrated = drift::hydrate(&source, &observed, &LayoutOptions::default(), &diagram.layout)?;
assert!(hydrated.to_svg().contains("data-drift"));
let patch = drift::promote(&source, &report.phantom[0])?;
assert!(patch.insert_text.contains("checkout -> redis"));
```

Run the Grafana Tempo + OTLP drift demonstration:

```sh
cargo run --locked --all-features --example grafana_service_graph
```
