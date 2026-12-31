//! Finite-state safety checking via one-hot bounded SAT unrolling (horizons 0 through 12).
use crate::Error;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub name: String,
    pub variables: BTreeMap<String, String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transition {
    pub from: usize,
    pub to: usize,
    pub event: String,
    pub edge: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransitionSystem {
    pub states: Vec<State>,
    pub initial: Vec<usize>,
    pub transitions: Vec<Transition>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Counterexample {
    pub states: Vec<State>,
    pub events: Vec<String>,
    pub edges: Vec<Option<String>>,
    pub horizon: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CheckResult {
    SafeThrough { horizon: usize },
    Violation(Counterexample),
}
impl CheckResult {
    /// A bounded result caption suitable for verification badges in a host UI.
    pub fn label(&self) -> String {
        match self {
            Self::SafeThrough { horizon } => format!("Safe ≤ {horizon} steps"),
            Self::Violation(trace) => format!("Violation at step {}", trace.horizon),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Invariant {
    Equals {
        variable: String,
        value: String,
    },
    CountAtMost {
        suffix: String,
        value: String,
        count: usize,
    },
    Never {
        variable: String,
        value: String,
    },
}
impl Invariant {
    pub fn holds(&self, state: &State) -> bool {
        match self {
            Self::Equals { variable, value } => state.variables.get(variable) == Some(value),
            Self::Never { variable, value } => state.variables.get(variable) != Some(value),
            Self::CountAtMost {
                suffix,
                value,
                count,
            } => {
                state
                    .variables
                    .iter()
                    .filter(|(k, v)| {
                        (k.as_str() == suffix
                            || k.strip_suffix(suffix.as_str()).is_some_and(|prefix| {
                                prefix.ends_with('.') || suffix.starts_with('.')
                            }))
                            && *v == value
                    })
                    .count()
                    <= *count
            }
        }
    }
}
/// CNF literals use signed, one-based variable IDs; deterministic unit-propagating DPLL.
pub fn satisfy(variables: usize, clauses: &[Vec<i32>]) -> Result<Option<Vec<bool>>, Error> {
    satisfy_budget(variables, clauses, 2_000_000)
}
pub(crate) fn satisfy_bounded(
    variables: usize,
    clauses: &[Vec<i32>],
    search_budget: usize,
) -> Result<Option<Vec<bool>>, Error> {
    satisfy_budget(variables, clauses, search_budget)
}
fn satisfy_budget(
    variables: usize,
    clauses: &[Vec<i32>],
    search_budget: usize,
) -> Result<Option<Vec<bool>>, Error> {
    if clauses
        .iter()
        .flatten()
        .any(|v| *v == 0 || v.unsigned_abs() as usize > variables)
    {
        return Err(Error::Edit("invalid SAT literal".into()));
    }
    // Each decision stores the trail length at which its negative
    // alternative can be tried. Unit assignments and failed alternatives
    // are undone in place, with no recursion or per-branch model copies.
    let mut assignment = vec![0_i8; variables];
    let mut trail: Vec<usize> = Vec::new();
    let mut decisions: Vec<(usize, usize)> = Vec::new();
    let mut budget = search_budget;
    loop {
        if budget == 0 {
            return Err(Error::Layout(
                "bounded SAT search budget exhausted; result unknown".into(),
            ));
        }
        budget -= 1;
        let choice = 'propagate: loop {
            let mut changed = false;
            let mut choice = None;
            'clause: for clause in clauses {
                let mut unit = 0;
                let mut unknown = 0;
                for &literal in clause {
                    let i = literal.unsigned_abs() as usize - 1;
                    let value = assignment[i];
                    if value == 0 {
                        if unknown == 0 {
                            unit = literal;
                        }
                        unknown += 1;
                    } else if (value > 0) == (literal > 0) {
                        continue 'clause;
                    }
                }
                if unknown == 0 {
                    break 'propagate None;
                }
                let i = unit.unsigned_abs() as usize - 1;
                if unknown == 1 {
                    assignment[i] = if unit > 0 { 1 } else { -1 };
                    trail.push(i);
                    changed = true;
                } else if choice.is_none() {
                    choice = Some(i);
                }
            }
            if !changed {
                if choice.is_none() {
                    return Ok(Some(assignment.into_iter().map(|v| v > 0).collect()));
                }
                break choice;
            }
        };
        if let Some(i) = choice {
            decisions.push((i, trail.len()));
            assignment[i] = 1;
            trail.push(i);
        } else if let Some((i, mark)) = decisions.pop() {
            for j in trail.drain(mark..) {
                assignment[j] = 0;
            }
            assignment[i] = -1;
            trail.push(i);
        } else {
            // The last allowed visit can still prove unsatisfiability.
            return Ok(None);
        }
    }
}
pub fn check(
    system: &TransitionSystem,
    invariant: &Invariant,
    horizon: usize,
) -> Result<CheckResult, Error> {
    let n = system.states.len();
    if horizon > 12
        || n == 0
        || n > 512
        || system.initial.is_empty()
        || system.initial.iter().any(|i| *i >= n)
        || system.transitions.iter().any(|t| t.from >= n || t.to >= n)
    {
        return Err(Error::Edit(
            "finite model requires 1..512 states, valid transitions and horizon <=12".into(),
        ));
    }
    // A state outside the exact reachable frontier cannot be part of
    // a counterexample. Build frontiers once, including horizon zero.
    let bad: Vec<_> = system
        .states
        .iter()
        .map(|state| !invariant.holds(state))
        .collect();
    let mut next = vec![Vec::new(); n];
    for tr in &system.transitions {
        next[tr.from].push(tr.to);
    }
    let mut live = vec![vec![false; n]; horizon + 1];
    for &i in &system.initial {
        live[0][i] = true;
    }
    for k in 0..=horizon {
        if k > 0 {
            for (i, successors) in next.iter().enumerate() {
                if live[k - 1][i] {
                    for &j in successors {
                        live[k][j] = true;
                    }
                }
            }
        }
        if !live[k]
            .iter()
            .zip(&bad)
            .any(|(&reachable, &unsafe_state)| reachable && unsafe_state)
        {
            continue;
        }
        // Backward prune to states that can complete a shortest violating
        // trace. Each remaining layer must choose exactly one state.
        for (entry, &violates) in live[k].iter_mut().zip(&bad) {
            *entry &= violates;
        }
        for t in (0..k).rev() {
            for (i, successors) in next.iter().enumerate() {
                live[t][i] = live[t][i] && successors.iter().any(|&j| live[t + 1][j]);
            }
        }
        let var = |t: usize, i: usize| (t * n + i + 1) as i32;
        let mut clauses = Vec::new();
        let mut variables = (k + 1) * n;
        for (t, layer) in live.iter().take(k + 1).enumerate() {
            let choices: Vec<_> = (0..n).filter(|&i| layer[i]).map(|i| var(t, i)).collect();
            // Sequential at-most-one encoding. The running prefix marks
            // whether an earlier state was selected, using O(n) clauses
            // per layer instead of all n(n-1)/2 pair exclusions.
            let mut prefix: Option<i32> = None;
            for (j, &choice) in choices.iter().enumerate() {
                if let Some(p) = prefix {
                    clauses.push(vec![-choice, -p]);
                }
                if j + 1 < choices.len() {
                    variables += 1;
                    let flag = variables as i32;
                    clauses.push(vec![-choice, flag]);
                    if let Some(p) = prefix {
                        clauses.push(vec![-p, flag]);
                    }
                    prefix = Some(flag);
                }
            }
            clauses.push(choices);
            if t < k {
                for (i, successors) in next.iter().enumerate().filter(|(i, _)| layer[*i]) {
                    let mut clause = vec![-var(t, i)];
                    clause.extend(
                        successors
                            .iter()
                            .filter(|&&j| live[t + 1][j])
                            .map(|&j| var(t + 1, j)),
                    );
                    clauses.push(clause);
                }
            }
        }
        let solution = satisfy(variables, &clauses)?
            .ok_or_else(|| Error::Layout("inconsistent counterexample constraints".into()))?;
        let ids: Vec<_> = (0..=k)
            .map(|t| (0..n).find(|&i| live[t][i] && solution[t * n + i]).unwrap())
            .collect();
        let mut events = Vec::new();
        let mut edges = Vec::new();
        for pair in ids.windows(2) {
            let transition = system
                .transitions
                .iter()
                .find(|t| t.from == pair[0] && t.to == pair[1])
                .unwrap();
            events.push(transition.event.clone());
            edges.push(transition.edge.clone());
        }
        return Ok(CheckResult::Violation(Counterexample {
            states: ids.into_iter().map(|i| system.states[i].clone()).collect(),
            events,
            edges,
            horizon: k,
        }));
    }
    Ok(CheckResult::SafeThrough { horizon })
}
/// Parse the RFC's count(role == Leader) <= 1 form into a finite-state predicate.
pub fn parse_invariant(text: &str) -> Result<Invariant, Error> {
    let text = text.trim();
    let Some(rest) = text
        .strip_prefix("count")
        .and_then(|s| s.trim_start().strip_prefix('('))
    else {
        return Err(Error::Edit(
            "expected count(variable == value) <= integer".into(),
        ));
    };
    let (predicate, limit) = rest
        .split_once(')')
        .and_then(|(test, rest)| {
            rest.trim_start()
                .strip_prefix("<=")
                .map(|limit| (test, limit))
        })
        .ok_or_else(|| Error::Edit("invalid count invariant".into()))?;
    let (variable, value) = predicate
        .split_once("==")
        .ok_or_else(|| Error::Edit("invalid equality predicate".into()))?;
    let variable = variable.trim();
    let value = value.trim();
    if variable
        .split('.')
        .any(|part| part.is_empty() || !part.chars().all(|c| c == '_' || c.is_alphanumeric()))
        || value.is_empty()
        || value.contains("==")
    {
        return Err(Error::Edit("invalid count predicate".into()));
    }
    let count = limit
        .trim()
        .parse()
        .map_err(|_| Error::Edit("invalid invariant count".into()))?;
    Ok(Invariant::CountAtMost {
        suffix: variable.into(),
        value: value.into(),
        count,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedCheck {
    pub invariant: String,
    pub result: CheckResult,
}
/// Check the invariants attached to a zone, restricting state variables to its member nodes.
pub fn check_zone(
    scene: &crate::model::SceneGraph,
    zone: &str,
    system: &TransitionSystem,
    horizon: usize,
) -> Result<Vec<NamedCheck>, Error> {
    let zone = scene
        .zones
        .iter()
        .find(|z| z.id == zone)
        .ok_or_else(|| Error::Edit("unknown verification zone".into()))?;
    let mut model = system.clone();
    for state in &mut model.states {
        state.variables.retain(|key, _| {
            !key.contains('.')
                || zone
                    .members
                    .iter()
                    .any(|id| key.starts_with(&(id.clone() + ".")))
        });
    }
    let mut out = Vec::new();
    for (key, value) in &zone.attrs {
        if let Some(name) = key.strip_prefix("invariant:") {
            let invariant = parse_invariant(&value.text)?;
            out.push(NamedCheck {
                invariant: name.into(),
                result: check(&model, &invariant, horizon)?,
            });
        }
    }
    Ok(out)
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceFrame {
    pub state: State,
    pub event: Option<String>,
    pub active_edge: Option<String>,
    pub step: usize,
}
pub fn trace_frame(trace: &Counterexample, step: usize) -> Option<TraceFrame> {
    Some(TraceFrame {
        state: trace.states.get(step)?.clone(),
        event: step
            .checked_sub(1)
            .and_then(|i| trace.events.get(i))
            .cloned(),
        active_edge: step
            .checked_sub(1)
            .and_then(|i| trace.edges.get(i))
            .cloned()
            .flatten(),
        step,
    })
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    #[test]
    fn exhaustion_is_unknown_and_never_an_unsatisfiability_proof() {
        let error = satisfy_budget(2, &[vec![1, 2]], 0).unwrap_err();
        assert!(error.to_string().contains("result unknown"));
        assert!(
            satisfy_budget(1, &[vec![1], vec![-1]], 1)
                .unwrap()
                .is_none()
        );
        let branches = [vec![1, 2], vec![1, -2], vec![-1, 2], vec![-1, -2]];
        assert!(satisfy_budget(2, &branches, 2).is_err());
        assert!(satisfy_budget(2, &branches, 3).unwrap().is_none());
    }

    fn random(seed: &mut u32, size: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed as usize % size
    }

    #[test]
    fn dpll_matches_exhaustive_truth_tables_including_empty_and_repeated_clauses() {
        let mut seed = 0x48bf_214d;
        for n in 1..=6 {
            for _ in 0..200 {
                let mut clauses = Vec::new();
                for _ in 0..random(&mut seed, 15) {
                    let mut clause = Vec::new();
                    for _ in 0..random(&mut seed, 6) {
                        let id = random(&mut seed, n) as i32 + 1;
                        clause.push(if random(&mut seed, 2) == 1 { id } else { -id });
                    }
                    clauses.push(clause);
                }
                let valid = |bits: &[bool]| {
                    clauses.iter().all(|clause| {
                        clause
                            .iter()
                            .any(|&v| bits[v.unsigned_abs() as usize - 1] == (v > 0))
                    })
                };
                let exists = (0..1 << n)
                    .any(|k| valid(&(0..n).map(|i| k & (1 << i) != 0).collect::<Vec<_>>()));
                let model = satisfy(n, &clauses).unwrap();
                assert_eq!(model.is_some(), exists, "{clauses:?}");
                if let Some(model) = model {
                    assert!(valid(&model), "{clauses:?} {model:?}");
                }
            }
        }
        assert_eq!(satisfy(0, &[]).unwrap(), Some(vec![]));
        assert!(satisfy(0, &[vec![]]).unwrap().is_none());
        assert!(satisfy(1, &[vec![0]]).is_err());
        assert!(satisfy(1, &[vec![i32::MIN]]).is_err());
    }

    #[test]
    fn bounded_counterexamples_match_breadth_first_shortest_paths() {
        use std::collections::VecDeque;
        let mut seed = 0xa3fb_12ca;
        let inv = Invariant::Never {
            variable: "flag".into(),
            value: "bad".into(),
        };
        for n in (1..=17).cycle().take(250).chain([512]) {
            let bad = random(&mut seed, n);
            let horizon = random(&mut seed, 13);
            let system = TransitionSystem {
                states: (0..n)
                    .map(|i| State {
                        name: i.to_string(),
                        variables: BTreeMap::from([(
                            "flag".into(),
                            if i == bad { "bad" } else { "ok" }.into(),
                        )]),
                    })
                    .collect(),
                initial: vec![random(&mut seed, n), random(&mut seed, n)],
                transitions: (0..random(&mut seed, n * 5))
                    .map(|i| Transition {
                        from: random(&mut seed, n),
                        to: random(&mut seed, n),
                        event: i.to_string(),
                        edge: Some(format!("e{i}")),
                    })
                    .collect(),
            };
            let mut queue = VecDeque::from_iter(system.initial.iter().map(|&i| (i, 0)));
            let mut seen = vec![false; n];
            let mut shortest = None;
            while let Some((i, steps)) = queue.pop_front() {
                if i == bad {
                    shortest = Some(steps);
                    break;
                }
                if !seen[i] && steps < horizon {
                    seen[i] = true;
                    queue.extend(
                        system
                            .transitions
                            .iter()
                            .filter(|tr| tr.from == i)
                            .map(|tr| (tr.to, steps + 1)),
                    );
                }
            }
            match check(&system, &inv, horizon).unwrap() {
                CheckResult::SafeThrough { horizon: checked } => {
                    assert_eq!(checked, horizon);
                    assert_eq!(shortest, None);
                }
                CheckResult::Violation(trace) => {
                    assert_eq!(shortest, Some(trace.horizon));
                    assert_eq!(trace.states.len(), trace.horizon + 1);
                    assert_eq!(trace.events.len(), trace.horizon);
                    assert_eq!(trace.edges.len(), trace.horizon);
                    let ids: Vec<_> = trace
                        .states
                        .iter()
                        .map(|s| s.name.parse::<usize>().unwrap())
                        .collect();
                    assert!(system.initial.contains(&ids[0]));
                    assert_eq!(ids.last(), Some(&bad));
                    for (t, pair) in ids.windows(2).enumerate() {
                        let tr = &system.transitions[trace.events[t].parse::<usize>().unwrap()];
                        assert_eq!(pair, [tr.from, tr.to]);
                        assert_eq!(trace.edges[t], tr.edge);
                    }
                }
            }
        }
    }

    #[test]
    fn counts_match_complete_variable_segments() {
        let state = State {
            name: "s".into(),
            variables: BTreeMap::from([
                ("a.role".into(), "Leader".into()),
                ("b.controlrole".into(), "Leader".into()),
            ]),
        };
        assert!(
            parse_invariant("count ( role == Leader ) <= 1")
                .unwrap()
                .holds(&state)
        );
        assert!(
            !parse_invariant("count(role==Leader)<=0")
                .unwrap()
                .holds(&state)
        );
        for bad in [
            "count(==X)<=1",
            "count(role==)<=2",
            "count(role==A==B)<=2",
            "count(role == A) <= -1",
            "count(a..role == A) <= 1",
        ] {
            assert!(parse_invariant(bad).is_err(), "accepted {bad}");
        }
    }
}
