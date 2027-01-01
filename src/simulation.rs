//! Fixed-step fluid queueing with bounded queues, delayed retries and counterfactual edge cuts.
use crate::{Error, model::*};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};

const FRAME: f64 = 1. / 60.;

/// Use the earliest retry first. The tuple representation keeps saved
/// simulation states compatible with the original sorted queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Retry(f64, NodeId, f64);

impl Ord for Retry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .0
            .total_cmp(&self.0)
            .then_with(|| other.1.cmp(&self.1))
            .then_with(|| other.2.total_cmp(&self.2))
    }
}
impl PartialOrd for Retry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl PartialEq for Retry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Retry {}

/// A service rate applies only over the interval that produced it. Move
/// that interval one frame forward to give every edge equal latency.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Output {
    start: f64,
    end: f64,
    rates: Vec<(NodeId, f64)>,
}

fn arguments<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    s.trim()
        .strip_prefix(name)?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')
}
fn scalar(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimTraits {
    pub rate: f64,
    pub workers: f64,
    pub service_rate: f64,
    pub queue_cap: f64,
    pub timeout: f64,
    pub retry_fraction: f64,
    pub retry_backoff: f64,
}
impl Default for SimTraits {
    fn default() -> Self {
        Self {
            rate: 0.,
            workers: 1.,
            service_rate: 100.,
            queue_cap: 1000.,
            timeout: 1.,
            retry_fraction: 0.,
            retry_backoff: 1.,
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueueState {
    pub queued: f64,
    pub arrival_rate: f64,
    pub throughput: f64,
    pub dropped: f64,
    pub saturation: f64,
    pub retry_rate: f64,
    pub processed: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Simulation {
    pub time: f64,
    pub nodes: BTreeMap<NodeId, QueueState>,
    pub traits: BTreeMap<NodeId, SimTraits>,
    pub severed: BTreeSet<EdgeId>,
    edges: Vec<(EdgeId, NodeId, NodeId)>,
    retries: BinaryHeap<Retry>,
    #[serde(default)]
    retry_pulses: Vec<(NodeId, f64, f64)>,
    #[serde(default)]
    in_flight: VecDeque<Output>,
}
impl Simulation {
    pub fn from_scene(scene: &SceneGraph) -> Result<Self, Error> {
        let mut traits = BTreeMap::new();
        for n in &scene.nodes {
            if n.container && !crate::layout::is_record_shape(&n.shape) {
                continue;
            }
            let mut t = SimTraits::default();
            if let Some(a) = n.annotations.iter().find(|a| a.name == "sim") {
                for (key, target) in [
                    ("rate", &mut t.rate),
                    ("workers", &mut t.workers),
                    ("queue_cap", &mut t.queue_cap),
                    ("timeout", &mut t.timeout),
                    ("retry_fraction", &mut t.retry_fraction),
                    ("retry_backoff", &mut t.retry_backoff),
                    ("service_rate", &mut t.service_rate),
                ] {
                    if let Some(v) = a.attrs.get(key) {
                        *target = scalar(&v.text)
                            .ok_or_else(|| Error::Layout(format!("invalid @sim {key}")))?;
                    }
                }
                if let Some(v) = a.attrs.get("service") {
                    if a.attrs.contains_key("service_rate") {
                        return Err(Error::Layout(
                            "specify either service or service_rate".into(),
                        ));
                    }
                    if let Some(args) = arguments(&v.text, "lognormal") {
                        let (mu, sigma) = args
                            .split_once(',')
                            .and_then(|(a, b)| scalar(a).zip(scalar(b).filter(|&s| s >= 0.)))
                            .ok_or_else(|| {
                                Error::Layout("lognormal requires mu and nonnegative sigma".into())
                            })?;
                        // Unit mean work divided by E[service time].
                        t.service_rate = crate::math::exp(-mu - sigma * sigma / 2.);
                        if t.service_rate == 0. {
                            return Err(Error::Layout("lognormal mean out of range".into()));
                        }
                    } else {
                        t.service_rate = scalar(&v.text)
                            .ok_or_else(|| Error::Layout("invalid service distribution".into()))?;
                    }
                }
                if let Some(v) = a.attrs.get("retry") {
                    let invalid =
                        || Error::Layout("expected exp_backoff(delay[, fraction])".into());
                    let args = arguments(&v.text, "exp_backoff").ok_or_else(invalid)?;
                    let (delay, fraction) = args.split_once(',').unwrap_or((args, "1"));
                    if a.attrs.contains_key("retry_backoff")
                        || a.attrs.contains_key("retry_fraction")
                    {
                        return Err(Error::Layout("conflicting retry settings".into()));
                    }
                    t.retry_backoff = scalar(delay).ok_or_else(invalid)?;
                    t.retry_fraction = scalar(fraction).ok_or_else(invalid)?;
                }
            }
            t.validate(&n.id)?;
            traits.insert(n.id.clone(), t);
        }
        let nodes = traits
            .keys()
            .map(|id| (id.clone(), QueueState::default()))
            .collect();
        let edges = scene
            .edges
            .iter()
            .filter(|e| traits.contains_key(&e.source.node) && traits.contains_key(&e.target.node))
            .map(|e| (e.id.clone(), e.source.node.clone(), e.target.node.clone()))
            .collect();
        Ok(Self {
            time: 0.,
            nodes,
            traits,
            severed: BTreeSet::new(),
            edges,
            retries: BinaryHeap::new(),
            retry_pulses: Vec::new(),
            in_flight: VecDeque::new(),
        })
    }
    pub fn set_rate(&mut self, node: &str, rate: f64) -> Result<(), Error> {
        if !rate.is_finite() || rate < 0. {
            return Err(Error::Edit(
                "ingress rate must be nonnegative and finite".into(),
            ));
        }
        self.traits
            .get_mut(node)
            .ok_or_else(|| Error::Edit("unknown simulation node".into()))?
            .rate = rate;
        Ok(())
    }
    pub fn sever(&mut self, edge: &str, severed: bool) -> Result<(), Error> {
        if !self.edges.iter().any(|(id, _, _)| id == edge) {
            return Err(Error::Edit("unknown simulation edge".into()));
        }
        if severed {
            self.severed.insert(edge.into());
        } else {
            self.severed.remove(edge);
        }
        Ok(())
    }
    pub fn tick(&mut self) -> Result<(), Error> {
        self.advance(FRAME)
    }
    pub fn advance(&mut self, seconds: f64) -> Result<(), Error> {
        if !seconds.is_finite() || !(0. ..=3600.).contains(&seconds) {
            return Err(Error::Edit(
                "simulation duration must be in [0,3600]".into(),
            ));
        }
        let steps = (seconds * 60.).ceil() as usize;
        if steps == 0 {
            return Ok(());
        }
        if self.nodes.len() != self.traits.len() || !self.time.is_finite() || self.time < 0. {
            return Err(Error::Edit("invalid simulation state".into()));
        }
        // Traits can also change through the public live controls.
        for (id, t) in &self.traits {
            t.validate(id)?;
            if !self.nodes.contains_key(id) {
                return Err(Error::Edit("missing simulation node".into()));
            }
        }
        let mut outgoing = BTreeMap::<NodeId, Vec<NodeId>>::new();
        for (edge, from, to) in &self.edges {
            if !self.nodes.contains_key(from) || !self.nodes.contains_key(to) {
                return Err(Error::Edit("invalid simulation edge endpoints".into()));
            }
            let destinations = outgoing.entry(from.clone()).or_default();
            if !self.severed.contains(edge) {
                destinations.push(to.clone());
            }
        }
        let dt = seconds / steps as f64;
        for _ in 0..steps {
            self.step(dt, &outgoing)?;
        }
        Ok(())
    }
    fn step(&mut self, dt: f64, outgoing: &BTreeMap<NodeId, Vec<NodeId>>) -> Result<(), Error> {
        let until = self.time + dt;
        if until <= self.time {
            return Err(Error::Edit("time step below simulation precision".into()));
        }
        let mut arrival: BTreeMap<_, f64> = self
            .traits
            .iter()
            .map(|(id, t)| (id.clone(), t.rate))
            .collect();
        let mut retry = BTreeMap::<String, f64>::new();
        while self
            .retries
            .peek()
            .is_some_and(|r| r.0 <= self.time + 1e-12)
        {
            let Retry(_, id, amount) = self.retries.pop().unwrap();
            // A tiny final substep must not turn a finite retry batch
            // into an unbounded rate.
            self.retry_pulses.push((id, amount, FRAME));
        }
        for (id, amount, remaining) in &mut self.retry_pulses {
            let rate = *amount / remaining.max(dt);
            *arrival.entry(id.clone()).or_default() += rate;
            *retry.entry(id.clone()).or_default() += rate;
            *amount = (*amount - rate * dt).max(0.);
            *remaining = (*remaining - dt).max(0.);
        }
        self.retry_pulses
            .retain(|(_, amount, remaining)| *amount > 0. && *remaining > 0.);
        // Integrate the overlap of [now, until) with previously produced
        // intervals. The old instantaneous rate * new dt shortcut duplicated
        // or lost work whenever consecutive advance() calls differed.
        while let Some(output) = self.in_flight.front_mut() {
            if output.start >= until {
                break;
            }
            let fraction = ((until.min(output.end) - output.start) / dt).clamp(0., 1.);
            for (id, rate) in &output.rates {
                if let Some(targets) = outgoing.get(id).filter(|v| !v.is_empty()) {
                    let share = rate * fraction / targets.len() as f64;
                    for to in targets {
                        *arrival.get_mut(to).unwrap() += share;
                    }
                }
            }
            if output.end > until {
                output.start = until;
                break;
            }
            self.in_flight.pop_front();
        }
        let mut rates = Vec::with_capacity(outgoing.len());
        for (id, state) in &mut self.nodes {
            let t = &self.traits[id];
            let rate = arrival[id];
            let capacity = t.workers * t.service_rate;
            let offered = rate * dt;
            let available = state.queued + offered;
            let served = (capacity * dt).min(available);
            let throughput = served / dt;
            let next = (available - served).max(0.);
            let dropped = (next - t.queue_cap).max(0.);
            if !available.is_finite()
                || !throughput.is_finite()
                || !(state.processed + served).is_finite()
                || !(state.dropped + dropped).is_finite()
            {
                return Err(Error::Edit(format!("non-finite queue state for {id}")));
            }
            if throughput > 0. && outgoing.contains_key(id) {
                rates.push((id.clone(), throughput));
            }
            state.queued = next.min(t.queue_cap);
            state.arrival_rate = rate;
            state.throughput = throughput;
            state.processed += served;
            state.dropped += dropped;
            state.saturation = state.queued / t.queue_cap;
            state.retry_rate = retry.get(id).copied().unwrap_or(0.);
            // A dropped arrival cannot time out in the buffer too. A
            // live reduction of the queue limit can also evict old work.
            let admitted = (offered - dropped).max(0.);
            let wait = if capacity == 0. {
                f64::INFINITY
            } else {
                state.queued / capacity
            };
            let probability = if wait > t.timeout {
                1. - crate::math::exp(-wait / t.timeout)
            } else {
                0.
            };
            let amount = (admitted * probability + dropped) * t.retry_fraction;
            if amount > 0. {
                self.retries
                    .push(Retry(self.time + t.retry_backoff, id.clone(), amount));
            }
        }
        if !rates.is_empty() {
            self.in_flight.push_back(Output {
                start: self.time + FRAME,
                end: until + FRAME,
                rates,
            });
        }
        self.time = until;
        Ok(())
    }
}

impl SimTraits {
    fn validate(&self, id: &str) -> Result<(), Error> {
        if [
            self.rate,
            self.workers,
            self.service_rate,
            self.queue_cap,
            self.timeout,
            self.retry_fraction,
            self.retry_backoff,
            self.workers * self.service_rate,
        ]
        .into_iter()
        .any(|x| !x.is_finite() || x < 0.)
            || self.queue_cap == 0.
            || self.timeout == 0.
            || self.retry_backoff == 0.
            || self.retry_fraction > 1.
        {
            return Err(Error::Layout(format!(
                "invalid simulation parameters for {id}"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    fn sim(source: &str) -> Result<Simulation, Error> {
        Simulation::from_scene(&crate::compile(source)?.scene)
    }

    #[test]
    fn deliveries_have_fixed_latency_across_unequal_steps_and_restore() {
        let mut s = sim("a @sim(rate: 60)\na -> b\na -> c\nb -> d\nc -> d\n").unwrap();
        s.advance(0.001).unwrap();
        s.set_rate("a", 0.).unwrap();
        s.advance(FRAME - 0.001).unwrap();
        assert!(s.nodes["b"].processed < 1e-10);
        s.advance(0.0003).unwrap();
        assert!((s.nodes["b"].processed - 0.009).abs() < 1e-10);
        let snapshot = serde_json::to_string(&s).unwrap();
        let mut s: Simulation = serde_json::from_str(&snapshot).unwrap();
        for dt in [0.0001, 0.008, 0.017, 0.02] {
            s.advance(dt).unwrap();
        }
        for (id, expected) in [("a", 0.06), ("b", 0.03), ("c", 0.03), ("d", 0.06)] {
            assert!((s.nodes[id].processed - expected).abs() < 1e-10, "{id}");
        }
        assert!(s.in_flight.is_empty());
    }

    #[test]
    fn a_cut_redistributes_the_incoming_flow_and_never_replays_it() {
        let mut s = sim("a @sim(rate: 60)\na -> b\na -> c\n").unwrap();
        s.tick().unwrap();
        s.sever("a->b", true).unwrap();
        s.tick().unwrap();
        assert_eq!(s.nodes["b"].processed, 0.);
        assert!((s.nodes["c"].processed - 1.).abs() < 1e-10);
        s.sever("a->b", false).unwrap();
        s.set_rate("a", 0.).unwrap();
        s.advance(1.).unwrap();
        assert!((s.nodes["b"].processed - 0.5).abs() < 1e-10);
        assert!((s.nodes["c"].processed - 1.5).abs() < 1e-10);
    }

    #[test]
    fn dropped_arrivals_are_not_retried_as_timed_out_arrivals_too() {
        let mut s =
            sim("a @sim(rate: 120, service_rate: 0, queue_cap: 1, retry: exp_backoff(1, 0.5))")
                .unwrap();
        s.advance(0.5).unwrap();
        let q = &s.nodes["a"];
        assert!((q.dropped - 59.).abs() < 1e-9);
        assert!((s.retries.iter().map(|r| r.2).sum::<f64>() - 30.).abs() < 1e-9);
        s.traits.get_mut("a").unwrap().retry_fraction = 0.;
        s.set_rate("a", 0.).unwrap();
        s.advance(2.).unwrap();
        assert!((s.nodes["a"].dropped - 89.).abs() < 1e-9);
        assert!(s.retries.is_empty());
    }

    #[test]
    fn simulation_traits_and_distributions_are_validated_without_skipping_tokens() {
        let s = sim("a @sim(service: lognormal(-1, 0.5))").unwrap();
        assert!((s.traits["a"].service_rate - 0.875_f64.exp()).abs() < 1e-9);
        for bad in [
            "service: lognormal(x, 0, 1)",
            "service: lognormal(0, -1)",
            "retry: bogus(2)",
            "retry: exp_backoff(x, 1)",
            "retry: exp_backoff(1, 0.3, 0.7)",
            "workers: 1e300, service_rate: 1e200",
            "workers: 2g",
        ] {
            assert!(sim(&format!("a @sim({bad})")).is_err(), "accepted {bad}");
        }
        let mut s = sim("a").unwrap();
        s.traits.get_mut("a").unwrap().queue_cap = 0.;
        assert!(s.tick().is_err());
        assert_eq!(s.time, 0.);
    }

    #[test]
    fn retry_pulses_preserve_mass_across_tiny_variable_steps() {
        let d = crate::compile("a @sim(service_rate: 1000000)\n").unwrap();
        let mut sim = Simulation::from_scene(&d.scene).unwrap();
        sim.retries.push(Retry(0., "a".into(), 1.));
        sim.advance(0.000001).unwrap();
        assert!((sim.nodes["a"].retry_rate - 60.).abs() < 1e-6);
        sim.advance(0.004).unwrap();
        assert!((sim.nodes["a"].retry_rate - 60.).abs() < 1e-6);
        sim.advance(1. / 60. - 0.004001).unwrap();
        assert!((sim.nodes["a"].processed - 1.).abs() < 1e-9);
        assert!(sim.retry_pulses.is_empty());
    }
}
