//! Splits and gathers (0.3): `spec/kernel.md` §2, Splits and gathers, and the rules
//! P1–P15 of the SWL `parallel` profile.
//!
//! A split is a route to two or more nodes. Its gather is found from the shape of
//! the graph: the one shared node every path from a branch into the shared part of
//! the graph goes through first. [`analyze`] finds every split's gather and regions,
//! reads the gather's members typed, and reports the first rule the document breaks.

use std::collections::{BTreeMap, BTreeSet};

use runspore_types::model::{ActionPolicy, Effect, Node, Route, Workflow, OUTCOME_UNMET};
use serde_json::Value;

/// What happens to the branches still running when a gather decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Losers {
    Stop,
    Wait,
}

/// One split of the document, as validation established it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Split {
    /// The node that holds the split route, and the outcome it routes.
    pub(crate) node_id: String,
    pub(crate) outcome: String,
    /// The branches, in route-array order; a branch is named after its first node.
    pub(crate) targets: Vec<String>,
    pub(crate) gather: String,
    /// The nodes of each branch, by branch name.
    pub(crate) regions: BTreeMap<String, BTreeSet<String>>,
    /// How many arrivals the gather needs: `"all"` is `targets.len()`, `"any"` is 1.
    pub(crate) need: u32,
    pub(crate) optional: BTreeSet<String>,
    pub(crate) losers: Losers,
    /// Whether the gather can miss its need, because enough branches can drop.
    pub(crate) can_miss: bool,
}

impl Split {
    pub(crate) fn branch_count(&self) -> u32 {
        u32::try_from(self.targets.len()).unwrap_or(u32::MAX)
    }

    /// The branch whose region holds `node_id`.
    fn region_of(&self, node_id: &str) -> Option<&str> {
        self.regions
            .iter()
            .find(|(_, region)| region.contains(node_id))
            .map(|(branch, _)| branch.as_str())
    }
}

/// A rule of the parallel profile the document breaks: its number and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Violation {
    pub(crate) rule: u8,
    pub(crate) message: String,
}

fn violation(rule: u8, message: impl Into<String>) -> Violation {
    Violation {
        rule,
        message: message.into(),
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

/// Every `$get` path in a mapping, outside `$literal`.
fn paths<'v>(value: &'v Value, out: &mut Vec<&'v [Value]>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| paths(item, out)),
        Value::Object(map) => {
            if map.len() == 1 && map.contains_key("$literal") {
                return;
            }
            match (map.len(), map.get("$get")) {
                (1, Some(Value::Array(steps))) => out.push(steps),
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

/// Finds every split's gather and regions and applies P2–P15. P1 does not arise: a
/// 0.3 document declares the profile by its format. The first violation is reported,
/// in the order the rules are listed.
pub(crate) fn analyze(
    workflow: &Workflow,
    policies: &BTreeMap<String, ActionPolicy>,
) -> Result<Vec<Split>, Violation> {
    let nodes = &workflow.nodes;
    let mut splits = Vec::new();

    for (source, node) in nodes {
        for (outcome, route) in routes(node) {
            let Route::Many(listed) = route else {
                continue;
            };
            let where_ = format!("{source}.{outcome}");
            if listed.len() < 2 {
                return Err(violation(
                    8,
                    format!("a route array needs two or more targets: {where_}"),
                ));
            }
            let targets: Vec<String> = listed
                .iter()
                .filter(|target| nodes.contains_key(*target))
                .cloned()
                .collect();
            if targets.len() != listed.len() {
                return Err(violation(
                    2,
                    format!("split with unknown targets: {where_}"),
                ));
            }
            let unique: BTreeSet<&String> = targets.iter().collect();
            let ascending = targets.windows(2).all(|pair| pair[0] < pair[1]);
            if unique.len() != targets.len() || !ascending {
                return Err(violation(
                    8,
                    format!("split targets must be unique and ascending: {where_}"),
                ));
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
                return Err(violation(
                    2,
                    format!("split has no single gather: {where_}"),
                ));
            };
            let gather = (*gather).clone();
            let mut regions = BTreeMap::new();
            for target in &targets {
                if *target == gather {
                    return Err(violation(
                        2,
                        format!("split target is its own gather: {where_} -> {target}"),
                    ));
                }
                if !reached[target].contains(&gather) {
                    return Err(violation(
                        2,
                        format!("branch has no path to the gather: {where_} -> {target}"),
                    ));
                }
                regions.insert(
                    target.clone(),
                    reach_region(nodes, target, &[source, &gather]),
                );
            }
            let count = u32::try_from(targets.len()).unwrap_or(u32::MAX);
            let members = nodes[&gather].gather_members();
            let need = match members.need {
                None => count,
                Some(Value::String(word)) if word == "all" => count,
                Some(Value::String(word)) if word == "any" => 1,
                Some(Value::Number(number)) => match number.as_u64() {
                    Some(n) if (1..=u64::from(count)).contains(&n) => n as u32,
                    _ => {
                        return Err(violation(
                            8,
                            format!("need must be all, any or 1..{count}: {gather}"),
                        ))
                    }
                },
                Some(_) => {
                    return Err(violation(
                        8,
                        format!("need must be all, any or 1..{count}: {gather}"),
                    ))
                }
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
                        return Err(violation(
                            8,
                            format!("optional must be an array of unique branch names: {gather}"),
                        ))
                    }
                }
            }
            let losers = match members.losers.and_then(Value::as_str) {
                None if members.losers.is_none() => Losers::Stop,
                Some("stop") => Losers::Stop,
                Some("wait") => Losers::Wait,
                _ => {
                    return Err(violation(
                        8,
                        format!("losers must be stop or wait: {gather}"),
                    ))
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

    // Nesting: the nodes of the splits nested inside a branch, and the innermost
    // split whose region holds a node.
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

    let gathers: BTreeSet<&str> = splits.iter().map(|split| split.gather.as_str()).collect();
    let in_any_region = |id: &str| splits.iter().any(|split| split.region_of(id).is_some());

    for split in &splits {
        let count = split.branch_count();
        let gather = &nodes[&split.gather];
        let where_ = format!("{}.{}", split.node_id, split.outcome);
        let can_leave_losers = split.need < count || split.can_miss;

        // P3: disjoint regions.
        for (i, a) in split.targets.iter().enumerate() {
            for b in &split.targets[i + 1..] {
                let shared: Vec<&String> =
                    split.regions[a].intersection(&split.regions[b]).collect();
                if let Some(first) = shared.first() {
                    return Err(violation(
                        3,
                        format!("regions share nodes: {where_} ({first})"),
                    ));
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
                        return Err(violation(
                            4,
                            format!("route leaves its region: {id} -> {target}"),
                        ));
                    }
                }
                if matches!(node, Node::Complete { .. }) {
                    return Err(violation(6, format!("complete node inside a region: {id}")));
                }
                // P7: a way out exists.
                let out = reach(nodes, id, &[&split.node_id]);
                if !out.iter().any(|x| *x == split.gather || is_end(nodes, x)) {
                    return Err(violation(
                        7,
                        format!(
                            "region node cannot reach the gather, a fail node or a drop node: {id}"
                        ),
                    ));
                }
                // P11: no reading across regions.
                let mut found = Vec::new();
                for mapping in mappings(node) {
                    paths(mapping, &mut found);
                }
                for path in &found {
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
                            return Err(violation(
                                11,
                                format!("mapping reads another region: {id} reads {other}"),
                            ));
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
                            return Err(violation(
                                5,
                                format!("route into a region from outside: {source} -> {target}"),
                            ));
                        }
                    }
                    if *target == split.gather && split.region_of(source).is_none() {
                        return Err(violation(
                            5,
                            format!("route into a gather from outside its regions: {source} -> {target}"),
                        ));
                    }
                }
            }
        }
        if split.region_of(&workflow.start).is_some() {
            return Err(violation(
                5,
                format!("start inside a region: {}", workflow.start),
            ));
        }
        if workflow.start == split.gather {
            return Err(violation(
                5,
                format!("start is a gather: {}", workflow.start),
            ));
        }
        // P8, P9: need and the unmet route.
        let routes_unmet = gather
            .outcomes()
            .is_some_and(|routes| routes.contains_key(OUTCOME_UNMET));
        if routes_unmet && !split.can_miss {
            return Err(violation(
                8,
                format!(
                    "unmet route on a gather that cannot miss its need: {}",
                    split.gather
                ),
            ));
        }
        if split.can_miss {
            if gather.outcomes().is_none() {
                return Err(violation(
                    9,
                    format!("terminal gather can miss its need: {}", split.gather),
                ));
            }
            if !routes_unmet {
                return Err(violation(
                    9,
                    format!(
                        "gather can miss its need and has no unmet route: {}",
                        split.gather
                    ),
                ));
            }
        }
        // P10: optional.
        if !split.optional.is_empty() {
            if split.need != count {
                return Err(violation(
                    10,
                    format!("optional beside a need below all: {}", split.gather),
                ));
            }
            if let Some(name) = split
                .optional
                .iter()
                .find(|name| !split.targets.contains(*name))
            {
                return Err(violation(
                    10,
                    format!(
                        "optional names no branch of the split: {} optional {name}",
                        split.gather
                    ),
                ));
            }
            if split
                .targets
                .iter()
                .all(|branch| split.optional.contains(branch))
            {
                return Err(violation(
                    10,
                    format!("every arrival is optional: {}", split.gather),
                ));
            }
        }
        // P12: one waiter per signal name across regions.
        let mut waiters: BTreeMap<&str, &str> = BTreeMap::new();
        for branch in &split.targets {
            for id in &split.regions[branch] {
                let Node::AwaitSignal { signal, .. } = &nodes[id] else {
                    continue;
                };
                match waiters.insert(signal, branch) {
                    Some(other) if other != branch => {
                        return Err(violation(
                            12,
                            format!("two regions wait on signal {signal}: {where_}"),
                        ));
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
                        return Err(violation(
                            13,
                            format!("losers stop with an activity that must not be repeated in a region: {id}"),
                        ));
                    }
                }
            }
        }
        // P15: one gather per split, and nesting stays inside.
        if splits
            .iter()
            .filter(|other| other.gather == split.gather)
            .count()
            > 1
        {
            return Err(violation(
                15,
                format!(
                    "node is the gather of more than one split: {}",
                    split.gather
                ),
            ));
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
            let outer = &outer.regions[branch];
            if !outer.contains(&split.gather) {
                return Err(violation(
                    15,
                    format!(
                        "nested gather outside the region that contains its split: {}",
                        split.gather
                    ),
                ));
            }
            for branch in &split.targets {
                if let Some(id) = split.regions[branch].iter().find(|id| !outer.contains(*id)) {
                    return Err(violation(
                        15,
                        format!("nested region leaves the region that contains its split: {id}"),
                    ));
                }
            }
        }
    }

    // P8 (members), P11 (arrivals), P14 (drop) on every node.
    for (id, node) in nodes {
        if !gathers.contains(id.as_str()) {
            if let Some(member) = node.gather_members().present().first() {
                return Err(violation(
                    8,
                    format!("gather member on a node that is not a gather: {id}.{member}"),
                ));
            }
            if node
                .outcomes()
                .is_some_and(|routes| routes.contains_key(OUTCOME_UNMET))
            {
                return Err(violation(
                    8,
                    format!("unmet route on a node that is not a gather: {id}"),
                ));
            }
            let mut found = Vec::new();
            for mapping in mappings(node) {
                paths(mapping, &mut found);
            }
            if found
                .iter()
                .any(|path| path.first().and_then(Value::as_str) == Some("arrivals"))
            {
                return Err(violation(
                    11,
                    format!("arrivals read on a node that is not a gather: {id}"),
                ));
            }
        }
        if !in_any_region(id) {
            if let Some(target) = targets(node).find(|target| is_drop(nodes, target)) {
                return Err(violation(
                    14,
                    format!("route to a drop node from outside a region: {id} -> {target}"),
                ));
            }
        }
    }

    Ok(splits)
}
