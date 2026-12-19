//! Splits and gathers: the static rules P2–P15 of the SWL `parallel` profile
//! (`spec/kernel.md` §2, Splits and gathers), shared by the kernel, which refuses a
//! document that breaks one, and the build, which words each for the author.
//!
//! A split is a route to two or more nodes. Its gather is found from the shape of
//! the graph: the one shared node every path from a branch into the shared part of
//! the graph goes through first. [`find`] finds every split's gather and regions and
//! reads the gather's members typed; [`check`] applies the rules to what it found;
//! [`analyze`] does both and reports the first violation, as the kernel does.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::Value;

use crate::model::{ActionPolicy, Effect, Node, Route, Workflow, OUTCOME_UNMET};

/// What happens to the branches still running when a gather decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Losers {
    Stop,
    Wait,
}

/// One split of the document, as validation established it.
#[derive(Debug, Clone, PartialEq)]
pub struct Split {
    /// The node that holds the split route, and the outcome it routes.
    pub node_id: String,
    pub outcome: String,
    /// The branches, in route-array order; a branch is named after its first node.
    pub targets: Vec<String>,
    pub gather: String,
    /// The nodes of each branch, by branch name.
    pub regions: BTreeMap<String, BTreeSet<String>>,
    /// How many arrivals the gather needs: `"all"` is `targets.len()`, `"any"` is 1.
    pub need: u32,
    pub optional: BTreeSet<String>,
    pub losers: Losers,
    /// Whether the gather can miss its need, because enough branches can drop.
    pub can_miss: bool,
}

impl Split {
    pub fn branch_count(&self) -> u32 {
        u32::try_from(self.targets.len()).unwrap_or(u32::MAX)
    }

    /// The branch whose region holds `node_id`.
    pub fn region_of(&self, node_id: &str) -> Option<&str> {
        self.regions
            .iter()
            .find(|(_, region)| region.contains(node_id))
            .map(|(branch, _)| branch.as_str())
    }
}

/// A rule of the parallel profile the document breaks, with what breaks it. Its
/// `Display` is the kernel's wording; [`Violation::rule`] is the rule's number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Violation {
    /// P8: a route array with fewer than two targets.
    ShortArray { node: String, outcome: String },
    /// P2: a route array naming a node the document lacks.
    UnknownTargets { node: String, outcome: String },
    /// P8: a route array that is not ascending, or repeats a target.
    UnorderedArray { node: String, outcome: String },
    /// P2: no single node where every branch meets first.
    NoGather { node: String, outcome: String },
    /// P2: a branch target that is the gather itself.
    TargetIsGather {
        node: String,
        outcome: String,
        target: String,
    },
    /// P2: a branch with no path to the gather.
    NoPathToGather {
        node: String,
        outcome: String,
        target: String,
        gather: String,
    },
    /// P8: `need` that is not `"all"`, `"any"` or an integer from 1 to the branch count.
    BadNeed { gather: String, count: u32 },
    /// P8: `optional` that is not an array of unique branch names.
    BadOptional { gather: String },
    /// P8: `losers` that is not `"stop"` or `"wait"`.
    BadLosers { gather: String },
    /// P3: two regions of one split sharing a node.
    SharedNode {
        node: String,
        outcome: String,
        shared: String,
    },
    /// P4: a region node routing outside its region, to something other than its
    /// gather, a `fail` node or a `drop` node.
    RouteLeavesRegion {
        from: String,
        to: String,
        branch: String,
        gather: String,
    },
    /// P6: a `complete` node inside a region.
    CompleteInRegion { node: String, branch: String },
    /// P7: a region node with no path to its gather, a `fail` node or a `drop` node.
    NoWayOut { node: String, branch: String },
    /// P11: a mapping in a region reading a node of another region of the same split.
    ReadsOtherRegion { node: String, other: String },
    /// P5: a route into a region from anywhere but its split's own route.
    RouteIntoRegion {
        from: String,
        to: String,
        branch: String,
    },
    /// P5: a route into a gather from outside its regions.
    RouteIntoGather {
        from: String,
        gather: String,
        split: String,
    },
    /// P5: `start` inside a region.
    StartInRegion { start: String, branch: String },
    /// P5: `start` at a gather.
    StartIsGather { start: String },
    /// P8: an `unmet` route on a gather that cannot miss its need.
    UnmetCannotMiss { gather: String },
    /// P9: a terminal gather that can miss its need.
    TerminalCanMiss { gather: String },
    /// P9: a gather that can miss its need and has no `unmet` route.
    NoUnmetRoute { gather: String },
    /// P10: `optional` beside a `need` other than all.
    OptionalBelowAll { gather: String },
    /// P10: an `optional` name that is no branch of the split.
    OptionalNotBranch { gather: String, name: String },
    /// P10: a gather whose arrivals are all optional.
    AllOptional { gather: String },
    /// P12: two regions of one split waiting on the same signal name.
    SharedSignal {
        node: String,
        outcome: String,
        signal: String,
        /// The two waiting nodes, in the order of their branches.
        waiters: (String, String),
    },
    /// P13: `losers: "stop"` on a gather that can leave losers, with an `unsafe`
    /// activity in one of its regions.
    StopsUnsafe {
        gather: String,
        node: String,
        action: String,
    },
    /// P15: a node that is the gather of more than one split.
    TwoSplits {
        gather: String,
        /// The split nodes, in document order.
        splits: Vec<String>,
    },
    /// P15: a nested split whose gather lies outside its containing region.
    NestedGatherOutside {
        gather: String,
        node: String,
        branch: String,
    },
    /// P15: a nested split whose region leaves its containing region.
    NestedRegionOutside {
        node: String,
        split: String,
        branch: String,
    },
    /// P8: `need`, `optional` or `losers` on a node that is not a gather.
    MemberNotGather { node: String, member: String },
    /// P8: an `unmet` route on a node that is not a gather.
    UnmetNotGather { node: String },
    /// P11: `arrivals` read on a node that is not a gather.
    ArrivalsNotGather { node: String },
    /// P14: a route to a `drop` node from a node that is in no region.
    DropOutsideRegion { from: String, to: String },
    /// P14: `start` is a `drop` node, which only ends a branch and is never entered.
    DropStart { start: String },
}

impl Violation {
    /// The number of the rule broken: `parallel.p<rule>`.
    pub fn rule(&self) -> u8 {
        use Violation as V;
        match self {
            V::ShortArray { .. }
            | V::UnorderedArray { .. }
            | V::BadNeed { .. }
            | V::BadOptional { .. }
            | V::BadLosers { .. }
            | V::UnmetCannotMiss { .. }
            | V::MemberNotGather { .. }
            | V::UnmetNotGather { .. } => 8,
            V::UnknownTargets { .. }
            | V::NoGather { .. }
            | V::TargetIsGather { .. }
            | V::NoPathToGather { .. } => 2,
            V::SharedNode { .. } => 3,
            V::RouteLeavesRegion { .. } => 4,
            V::RouteIntoRegion { .. }
            | V::RouteIntoGather { .. }
            | V::StartInRegion { .. }
            | V::StartIsGather { .. } => 5,
            V::CompleteInRegion { .. } => 6,
            V::NoWayOut { .. } => 7,
            V::TerminalCanMiss { .. } | V::NoUnmetRoute { .. } => 9,
            V::OptionalBelowAll { .. } | V::OptionalNotBranch { .. } | V::AllOptional { .. } => 10,
            V::ReadsOtherRegion { .. } | V::ArrivalsNotGather { .. } => 11,
            V::SharedSignal { .. } => 12,
            V::StopsUnsafe { .. } => 13,
            V::DropOutsideRegion { .. } | V::DropStart { .. } => 14,
            V::TwoSplits { .. } | V::NestedGatherOutside { .. } | V::NestedRegionOutside { .. } => {
                15
            }
        }
    }
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use Violation as V;
        match self {
            V::ShortArray { node, outcome } => {
                write!(
                    f,
                    "a route array needs two or more targets: {node}.{outcome}"
                )
            }
            V::UnknownTargets { node, outcome } => {
                write!(f, "split with unknown targets: {node}.{outcome}")
            }
            V::UnorderedArray { node, outcome } => {
                write!(
                    f,
                    "split targets must be unique and ascending: {node}.{outcome}"
                )
            }
            V::NoGather { node, outcome } => {
                write!(f, "split has no single gather: {node}.{outcome}")
            }
            V::TargetIsGather {
                node,
                outcome,
                target,
            } => write!(
                f,
                "split target is its own gather: {node}.{outcome} -> {target}"
            ),
            V::NoPathToGather {
                node,
                outcome,
                target,
                ..
            } => write!(
                f,
                "branch has no path to the gather: {node}.{outcome} -> {target}"
            ),
            V::BadNeed { gather, count } => {
                write!(f, "need must be all, any or 1..{count}: {gather}")
            }
            V::BadOptional { gather } => {
                write!(
                    f,
                    "optional must be an array of unique branch names: {gather}"
                )
            }
            V::BadLosers { gather } => write!(f, "losers must be stop or wait: {gather}"),
            V::SharedNode {
                node,
                outcome,
                shared,
            } => write!(f, "regions share nodes: {node}.{outcome} ({shared})"),
            V::RouteLeavesRegion { from, to, .. } => {
                write!(f, "route leaves its region: {from} -> {to}")
            }
            V::CompleteInRegion { node, .. } => {
                write!(f, "complete node inside a region: {node}")
            }
            V::NoWayOut { node, .. } => write!(
                f,
                "region node cannot reach the gather, a fail node or a drop node: {node}"
            ),
            V::ReadsOtherRegion { node, other } => {
                write!(f, "mapping reads another region: {node} reads {other}")
            }
            V::RouteIntoRegion { from, to, .. } => {
                write!(f, "route into a region from outside: {from} -> {to}")
            }
            V::RouteIntoGather { from, gather, .. } => write!(
                f,
                "route into a gather from outside its regions: {from} -> {gather}"
            ),
            V::StartInRegion { start, .. } => write!(f, "start inside a region: {start}"),
            V::StartIsGather { start } => write!(f, "start is a gather: {start}"),
            V::UnmetCannotMiss { gather } => write!(
                f,
                "unmet route on a gather that cannot miss its need: {gather}"
            ),
            V::TerminalCanMiss { gather } => {
                write!(f, "terminal gather can miss its need: {gather}")
            }
            V::NoUnmetRoute { gather } => write!(
                f,
                "gather can miss its need and has no unmet route: {gather}"
            ),
            V::OptionalBelowAll { gather } => {
                write!(f, "optional beside a need below all: {gather}")
            }
            V::OptionalNotBranch { gather, name } => write!(
                f,
                "optional names no branch of the split: {gather} optional {name}"
            ),
            V::AllOptional { gather } => write!(f, "every arrival is optional: {gather}"),
            V::SharedSignal {
                node,
                outcome,
                signal,
                ..
            } => write!(f, "two regions wait on signal {signal}: {node}.{outcome}"),
            V::StopsUnsafe { node, .. } => write!(
                f,
                "losers stop with an activity that must not be repeated in a region: {node}"
            ),
            V::TwoSplits { gather, .. } => {
                write!(f, "node is the gather of more than one split: {gather}")
            }
            V::NestedGatherOutside { gather, .. } => write!(
                f,
                "nested gather outside the region that contains its split: {gather}"
            ),
            V::NestedRegionOutside { node, .. } => write!(
                f,
                "nested region leaves the region that contains its split: {node}"
            ),
            V::MemberNotGather { node, member } => write!(
                f,
                "gather member on a node that is not a gather: {node}.{member}"
            ),
            V::UnmetNotGather { node } => {
                write!(f, "unmet route on a node that is not a gather: {node}")
            }
            V::ArrivalsNotGather { node } => {
                write!(f, "arrivals read on a node that is not a gather: {node}")
            }
            V::DropOutsideRegion { from, to } => {
                write!(
                    f,
                    "route to a drop node from outside a region: {from} -> {to}"
                )
            }
            V::DropStart { start } => write!(f, "start is a drop node: {start}"),
        }
    }
}

type Nodes = BTreeMap<String, Node>;

fn is_end(nodes: &Nodes, id: &str) -> bool {
    matches!(nodes.get(id), Some(Node::Fail { .. } | Node::Drop))
}

fn is_drop(nodes: &Nodes, id: &str) -> bool {
    matches!(nodes.get(id), Some(Node::Drop))
}

fn routes(node: &Node) -> impl Iterator<Item = (&String, &Route)> {
    node.outcomes().into_iter().flat_map(|routes| routes.iter())
}

fn targets(node: &Node) -> impl Iterator<Item = &String> {
    routes(node).flat_map(|(_, route)| route.targets().iter())
}

/// The nodes reachable from `from` (inclusive) along routes, never entering a
/// blocked node. Unknown IDs are ignored.
fn reach(nodes: &Nodes, from: &str, blocked: &[&str]) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![from.to_string()];
    while let Some(id) = stack.pop() {
        if seen.contains(&id) || blocked.contains(&id.as_str()) {
            continue;
        }
        let Some(node) = nodes.get(&id) else {
            continue;
        };
        for target in targets(node) {
            stack.push(target.clone());
        }
        seen.insert(id);
    }
    seen
}

/// `reach`, leaving out `fail` and `drop` nodes.
fn reach_region(nodes: &Nodes, from: &str, blocked: &[&str]) -> BTreeSet<String> {
    let mut reached = reach(nodes, from, blocked);
    reached.retain(|id| !is_end(nodes, id));
    reached
}

/// Every `$get` path in a mapping, outside `$literal`. A `$get` may have a `default`
/// beside it (0.2 and later), which is a literal fallback, not a mapping.
fn paths<'v>(value: &'v Value, out: &mut Vec<&'v [Value]>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| paths(item, out)),
        Value::Object(map) => {
            if map.len() == 1 && map.contains_key("$literal") {
                return;
            }
            match map.get("$get") {
                Some(Value::Array(steps)) => out.push(steps),
                _ => map.values().for_each(|member| paths(member, out)),
            }
        }
        _ => {}
    }
}

/// The mappings a node evaluates when it is entered.
fn mappings(node: &Node) -> Vec<&Value> {
    match node {
        Node::Activity { input, params, .. } => {
            std::iter::once(input).chain(params.as_ref()).collect()
        }
        Node::Complete { output, .. } => vec![output],
        Node::AwaitSignal { .. } | Node::Fail { .. } | Node::Drop => Vec::new(),
    }
}

/// The `$get` paths of every mapping the node evaluates.
fn read_paths(node: &Node) -> Vec<&[Value]> {
    let mut found = Vec::new();
    for mapping in mappings(node) {
        paths(mapping, &mut found);
    }
    found
}

/// Finds every split: its gather and regions from the shape of the graph, and its
/// gather's members typed (P2, P8). Every split that cannot be established is
/// reported; with any, the rules of [`check`] are not worth applying.
pub fn find(workflow: &Workflow) -> Result<Vec<Split>, Vec<Violation>> {
    let nodes = &workflow.nodes;
    let mut splits = Vec::new();
    let mut broken = Vec::new();

    for (source, node) in nodes {
        for (outcome, route) in routes(node) {
            let Route::Many(listed) = route else {
                continue;
            };
            let at = || (source.clone(), outcome.clone());
            if listed.len() < 2 {
                let (node, outcome) = at();
                broken.push(Violation::ShortArray { node, outcome });
                continue;
            }
            let targets: Vec<String> = listed
                .iter()
                .filter(|target| nodes.contains_key(*target))
                .cloned()
                .collect();
            if targets.len() != listed.len() {
                let (node, outcome) = at();
                broken.push(Violation::UnknownTargets { node, outcome });
                continue;
            }
            let unique: BTreeSet<&String> = targets.iter().collect();
            let ascending = targets.windows(2).all(|pair| pair[0] < pair[1]);
            if unique.len() != targets.len() || !ascending {
                let (node, outcome) = at();
                broken.push(Violation::UnorderedArray { node, outcome });
                continue;
            }
            let reached: BTreeMap<&String, BTreeSet<String>> = targets
                .iter()
                .map(|target| (target, reach_region(nodes, target, &[source])))
                .collect();
            let shared: BTreeSet<&String> = nodes
                .keys()
                .filter(|id| reached.values().filter(|set| set.contains(*id)).count() >= 2)
                .collect();
            let candidates: Vec<&String> = shared
                .iter()
                .copied()
                .filter(|gather| {
                    targets.iter().all(|target| {
                        reach(nodes, target, &[source, gather])
                            .iter()
                            .all(|id| !shared.contains(id))
                    })
                })
                .collect();
            let [gather] = candidates.as_slice() else {
                let (node, outcome) = at();
                broken.push(Violation::NoGather { node, outcome });
                continue;
            };
            let gather = (*gather).clone();
            let mut regions = BTreeMap::new();
            let mut sound = true;
            for target in &targets {
                if *target == gather {
                    let (node, outcome) = at();
                    broken.push(Violation::TargetIsGather {
                        node,
                        outcome,
                        target: target.clone(),
                    });
                    sound = false;
                    break;
                }
                if !reached[target].contains(&gather) {
                    let (node, outcome) = at();
                    broken.push(Violation::NoPathToGather {
                        node,
                        outcome,
                        target: target.clone(),
                        gather: gather.clone(),
                    });
                    sound = false;
                    break;
                }
                regions.insert(
                    target.clone(),
                    reach_region(nodes, target, &[source, &gather]),
                );
            }
            if !sound {
                continue;
            }
            let count = u32::try_from(targets.len()).unwrap_or(u32::MAX);
            let members = nodes[&gather].gather_members();
            let need = match members.need {
                None => Some(count),
                Some(Value::String(word)) if word == "all" => Some(count),
                Some(Value::String(word)) if word == "any" => Some(1),
                Some(Value::Number(number)) => match number.as_u64() {
                    Some(n) if (1..=u64::from(count)).contains(&n) => Some(n as u32),
                    _ => None,
                },
                Some(_) => None,
            };
            let Some(need) = need else {
                broken.push(Violation::BadNeed { gather, count });
                continue;
            };
            let mut optional = BTreeSet::new();
            if let Some(listed) = members.optional {
                let names: Option<Vec<&str>> = listed
                    .as_array()
                    .map(|items| items.iter().map(Value::as_str).collect())
                    .unwrap_or(None);
                match names {
                    Some(names)
                        if names
                            .iter()
                            .all(|name| optional.insert((*name).to_string())) => {}
                    _ => {
                        broken.push(Violation::BadOptional { gather });
                        continue;
                    }
                }
            }
            let losers = match members.losers.and_then(Value::as_str) {
                None if members.losers.is_none() => Losers::Stop,
                Some("stop") => Losers::Stop,
                Some("wait") => Losers::Wait,
                _ => {
                    broken.push(Violation::BadLosers { gather });
                    continue;
                }
            };
            splits.push(Split {
                node_id: source.clone(),
                outcome: outcome.clone(),
                targets,
                gather,
                regions,
                need,
                optional,
                losers,
                can_miss: false,
            });
        }
    }
    if !broken.is_empty() {
        return Err(broken);
    }

    // Nesting: the nodes of the splits nested inside a branch, and whether a branch
    // can drop outside them.
    let nested_nodes = |split: &Split, branch: &str| -> BTreeSet<String> {
        splits
            .iter()
            .filter(|other| *other != split && split.regions[branch].contains(&other.node_id))
            .flat_map(|other| other.regions.values().flatten().cloned())
            .collect()
    };
    let can_drop = |split: &Split, branch: &str| -> bool {
        let inner = nested_nodes(split, branch);
        split.regions[branch]
            .iter()
            .filter(|id| !inner.contains(*id))
            .any(|id| targets(&nodes[id]).any(|target| is_drop(nodes, target)))
    };
    let can_miss: Vec<bool> = splits
        .iter()
        .map(|split| {
            let count = split.branch_count();
            let dropping: Vec<&String> = split
                .targets
                .iter()
                .filter(|branch| can_drop(split, branch))
                .collect();
            if split.need == count {
                dropping
                    .iter()
                    .any(|branch| !split.optional.contains(*branch))
            } else {
                dropping.len() > (count - split.need) as usize
            }
        })
        .collect();
    for (split, can_miss) in splits.iter_mut().zip(can_miss) {
        split.can_miss = can_miss;
    }
    Ok(splits)
}

/// Applies P3–P15 to the splits [`find`] established, in the order the rules are
/// listed, and reports every violation. `policies` gives each action's effect (P13).
pub fn check(
    workflow: &Workflow,
    splits: &[Split],
    policies: &BTreeMap<String, ActionPolicy>,
) -> Vec<Violation> {
    use Violation as V;
    let nodes = &workflow.nodes;
    let mut broken = Vec::new();
    let gathers: BTreeSet<&str> = splits.iter().map(|split| split.gather.as_str()).collect();
    let in_any_region = |id: &str| splits.iter().any(|split| split.region_of(id).is_some());

    for split in splits {
        let count = split.branch_count();
        let gather = &nodes[&split.gather];
        let at = || (split.node_id.clone(), split.outcome.clone());
        let can_leave_losers = split.need < count || split.can_miss;

        // P3: disjoint regions.
        for (i, a) in split.targets.iter().enumerate() {
            for b in &split.targets[i + 1..] {
                if let Some(first) = split.regions[a].intersection(&split.regions[b]).next() {
                    let (node, outcome) = at();
                    broken.push(V::SharedNode {
                        node,
                        outcome,
                        shared: first.clone(),
                    });
                }
            }
        }
        for branch in &split.targets {
            let region = &split.regions[branch];
            for id in region {
                let node = &nodes[id];
                // P4: a region node stays in its region, or goes to the gather, a fail
                // node or a drop node.
                for target in targets(node) {
                    if !region.contains(target) && *target != split.gather && !is_end(nodes, target)
                    {
                        broken.push(V::RouteLeavesRegion {
                            from: id.clone(),
                            to: target.clone(),
                            branch: branch.clone(),
                            gather: split.gather.clone(),
                        });
                    }
                }
                if matches!(node, Node::Complete { .. }) {
                    broken.push(V::CompleteInRegion {
                        node: id.clone(),
                        branch: branch.clone(),
                    });
                }
                // P7: a way out exists.
                let out = reach(nodes, id, &[&split.node_id]);
                if !out.iter().any(|x| *x == split.gather || is_end(nodes, x)) {
                    broken.push(V::NoWayOut {
                        node: id.clone(),
                        branch: branch.clone(),
                    });
                }
                // P11: no reading across regions. `nodes` alone is every node's record,
                // another region's among them.
                for path in read_paths(node) {
                    if let [root] = path {
                        if root.as_str() == Some("nodes") {
                            if let Some(other) = split.targets.iter().find(|t| *t != branch) {
                                broken.push(V::ReadsOtherRegion {
                                    node: id.clone(),
                                    other: other.clone(),
                                });
                            }
                        }
                        continue;
                    }
                    let [root, other, ..] = path else {
                        continue;
                    };
                    if root.as_str() != Some("nodes") {
                        continue;
                    }
                    let Some(other) = other.as_str() else {
                        continue;
                    };
                    if let Some(theirs) = split.region_of(other) {
                        if theirs != branch {
                            broken.push(V::ReadsOtherRegion {
                                node: id.clone(),
                                other: other.to_string(),
                            });
                        }
                    }
                }
            }
        }
        // P5: the only ways in are the split (into a region) and the regions (into the
        // gather).
        for (source, node) in nodes {
            for (outcome, route) in routes(node) {
                for target in route.targets() {
                    if let Some(branch) = split.region_of(target) {
                        let from_split = *source == split.node_id
                            && *outcome == split.outcome
                            && target == branch;
                        if !split.regions[branch].contains(source) && !from_split {
                            broken.push(V::RouteIntoRegion {
                                from: source.clone(),
                                to: target.clone(),
                                branch: branch.to_string(),
                            });
                        }
                    }
                    if *target == split.gather && split.region_of(source).is_none() {
                        broken.push(V::RouteIntoGather {
                            from: source.clone(),
                            gather: split.gather.clone(),
                            split: split.node_id.clone(),
                        });
                    }
                }
            }
        }
        if let Some(branch) = split.region_of(&workflow.start) {
            broken.push(V::StartInRegion {
                start: workflow.start.clone(),
                branch: branch.to_string(),
            });
        }
        if workflow.start == split.gather {
            broken.push(V::StartIsGather {
                start: workflow.start.clone(),
            });
        }
        // P8, P9: need and the unmet route.
        let routes_unmet = gather
            .outcomes()
            .is_some_and(|routes| routes.contains_key(OUTCOME_UNMET));
        if routes_unmet && !split.can_miss {
            broken.push(V::UnmetCannotMiss {
                gather: split.gather.clone(),
            });
        }
        if split.can_miss {
            if gather.outcomes().is_none() {
                broken.push(V::TerminalCanMiss {
                    gather: split.gather.clone(),
                });
            } else if !routes_unmet {
                broken.push(V::NoUnmetRoute {
                    gather: split.gather.clone(),
                });
            }
        }
        // P10: optional.
        if !split.optional.is_empty() {
            if split.need != count {
                broken.push(V::OptionalBelowAll {
                    gather: split.gather.clone(),
                });
            }
            if let Some(name) = split
                .optional
                .iter()
                .find(|name| !split.targets.contains(*name))
            {
                broken.push(V::OptionalNotBranch {
                    gather: split.gather.clone(),
                    name: name.clone(),
                });
            }
            if split
                .targets
                .iter()
                .all(|branch| split.optional.contains(branch))
            {
                broken.push(V::AllOptional {
                    gather: split.gather.clone(),
                });
            }
        }
        // P12: one waiter per signal name across regions.
        let mut waiters: BTreeMap<&str, (&str, &str)> = BTreeMap::new();
        for branch in &split.targets {
            for id in &split.regions[branch] {
                let Node::AwaitSignal { signal, .. } = &nodes[id] else {
                    continue;
                };
                match waiters.insert(signal, (branch, id)) {
                    Some((other, first)) if other != branch => {
                        let (node, outcome) = at();
                        broken.push(V::SharedSignal {
                            node,
                            outcome,
                            signal: signal.clone(),
                            waiters: (first.to_string(), id.clone()),
                        });
                    }
                    _ => {}
                }
            }
        }
        // P13: stopping losers must be safe to abandon.
        if split.losers == Losers::Stop && can_leave_losers {
            for branch in &split.targets {
                for id in &split.regions[branch] {
                    let Node::Activity { action, .. } = &nodes[id] else {
                        continue;
                    };
                    if policies.get(action).map(|policy| policy.effect) == Some(Effect::Unsafe) {
                        broken.push(V::StopsUnsafe {
                            gather: split.gather.clone(),
                            node: id.clone(),
                            action: action.clone(),
                        });
                    }
                }
            }
        }
        // P15: one gather per split, and nesting stays inside.
        let sharing: Vec<String> = splits
            .iter()
            .filter(|other| other.gather == split.gather)
            .map(|other| other.node_id.clone())
            .collect();
        if sharing.len() > 1 && sharing[0] == split.node_id {
            broken.push(V::TwoSplits {
                gather: split.gather.clone(),
                splits: sharing,
            });
        }
        let parent = splits
            .iter()
            .filter(|other| *other != split)
            .filter_map(|other| {
                other
                    .region_of(&split.node_id)
                    .map(|branch| (other, branch))
            })
            .min_by_key(|(other, branch)| other.regions[*branch].len());
        if let Some((outer, branch)) = parent {
            let region = &outer.regions[branch];
            if !region.contains(&split.gather) {
                broken.push(V::NestedGatherOutside {
                    gather: split.gather.clone(),
                    node: split.node_id.clone(),
                    branch: branch.to_string(),
                });
            }
            for inner in &split.targets {
                if let Some(id) = split.regions[inner].iter().find(|id| !region.contains(*id)) {
                    broken.push(V::NestedRegionOutside {
                        node: id.clone(),
                        split: split.node_id.clone(),
                        branch: branch.to_string(),
                    });
                }
            }
        }
    }

    // P14: a run never starts at a drop node, which ends a branch and is not entered.
    if is_drop(nodes, &workflow.start) {
        broken.push(V::DropStart {
            start: workflow.start.clone(),
        });
    }
    // P8 (members), P11 (arrivals), P14 (drop) on every node.
    for (id, node) in nodes {
        if !gathers.contains(id.as_str()) {
            if let Some(member) = node.gather_members().present().first() {
                broken.push(V::MemberNotGather {
                    node: id.clone(),
                    member: (*member).to_string(),
                });
            }
            if node
                .outcomes()
                .is_some_and(|routes| routes.contains_key(OUTCOME_UNMET))
            {
                broken.push(V::UnmetNotGather { node: id.clone() });
            }
            if read_paths(node)
                .iter()
                .any(|path| path.first().and_then(Value::as_str) == Some("arrivals"))
            {
                broken.push(V::ArrivalsNotGather { node: id.clone() });
            }
        }
        if !in_any_region(id) {
            if let Some(target) = targets(node).find(|target| is_drop(nodes, target)) {
                broken.push(V::DropOutsideRegion {
                    from: id.clone(),
                    to: target.clone(),
                });
            }
        }
    }
    broken
}

/// Finds every split and applies the rules, reporting the first violation in the
/// order the rules are listed: what the kernel refuses a document for. P1 does not
/// arise, since a 0.3 document declares the profile by its format.
pub fn analyze(
    workflow: &Workflow,
    policies: &BTreeMap<String, ActionPolicy>,
) -> Result<Vec<Split>, Violation> {
    let splits = find(workflow).map_err(|broken| broken[0].clone())?;
    match check(workflow, &splits, policies).into_iter().next() {
        Some(first) => Err(first),
        None => Ok(splits),
    }
}
