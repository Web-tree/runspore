//! The workflow document and its validation: `spec/kernel.md` section 2.

use std::collections::{BTreeMap, BTreeSet};

use runspore_types::canonical;
use runspore_types::model::{
    code, workflow_action, ActionPolicy, Effect, Node, Workflow, WorkflowLimits, MAX_NODES,
    OUTCOME_EXHAUSTED, OUTCOME_FAILED, OUTCOME_OK, OUTCOME_UNMET, WORKFLOW_FORMATS,
    WORKFLOW_FORMAT_0_2,
};
use runspore_types::reducer::Failure;
use serde::Deserialize;
use serde_json::Value;

use crate::mapping::Dialect;
use crate::{failure, mapping, pattern};

const MAX_VISITS_PER_NODE: u32 = 1_000;
const MAX_ACTIVATIONS: u32 = 10_000;
const MAX_ATTEMPTS: u32 = 100;

/// A workflow that passed validation, with the policy the kernel reads from each action.
pub(crate) struct Graph {
    workflow: Workflow,
    policies: BTreeMap<String, ActionPolicy>,
}

impl Graph {
    /// Decodes a canonical workflow document and applies rules W01–W17 in order, W17
    /// after W06 since W07–W13 read the contracts it derives. Within W10, a 0.2
    /// document's mappings may use `from` and `default`; W12 admits `loopLimits` only
    /// in a 0.2 document, and W14, W15 and W17 apply only to one.
    pub(crate) fn load(bytes: &[u8]) -> Result<Self, Failure> {
        let workflow: Workflow = canonical::decode(bytes).map_err(|error| {
            failure::invalid(
                code::WORKFLOW_INVALID,
                format!("workflow document: {error}"),
            )
        })?;
        let policies = validate(&workflow, None)?;
        Ok(Self { workflow, policies })
    }

    pub(crate) fn start(&self) -> &str {
        &self.workflow.start
    }

    pub(crate) fn limits(&self) -> &WorkflowLimits {
        &self.workflow.limits
    }

    /// A node with its ID as the graph spells it, so both outlive the caller's borrow.
    pub(crate) fn node(&self, id: &str) -> Option<(&str, &Node)> {
        self.workflow
            .nodes
            .get_key_value(id)
            .map(|(id, node)| (id.as_str(), node))
    }

    pub(crate) fn policy(&self, action: &str) -> Option<&ActionPolicy> {
        self.policies.get(action)
    }

    /// Whether a step that gives up with no `failed` route is stuck (a 0.2 document)
    /// rather than ending the run (0.1).
    pub(crate) fn parks_stuck_steps(&self) -> bool {
        is_0_2(&self.workflow)
    }

    /// The schema the run's output must fit when it ends with `outcome`, if any.
    pub(crate) fn ending_schema(&self, outcome: &str) -> Option<&Value> {
        self.workflow.output_schemas.as_ref()?.get(outcome)
    }

    /// Whether `exhausted` is reserved, so no signal takes it (a 0.2 document).
    pub(crate) fn reserves_exhausted(&self) -> bool {
        is_0_2(&self.workflow)
    }
}

fn is_0_2(workflow: &Workflow) -> bool {
    workflow.format == WORKFLOW_FORMAT_0_2
}

fn violation(rule: &str, details: impl AsRef<str>) -> Failure {
    failure::invalid(
        code::WORKFLOW_INVALID,
        format!("{rule}: {}", details.as_ref()),
    )
}

/// Rules are checked in order; within a rule, nodes and actions are visited in
/// ascending byte order of their IDs, which is the iteration order of the maps.
/// `root` is the document whose `workflows` holds `workflow`, for an entry of it: its
/// workflow actions take their contracts from the root's entries.
fn validate(
    workflow: &Workflow,
    root: Option<&Workflow>,
) -> Result<BTreeMap<String, ActionPolicy>, Failure> {
    let nodes = &workflow.nodes;

    if !WORKFLOW_FORMATS.contains(&workflow.format.as_str()) {
        return Err(violation(
            "W01",
            format!(
                "format {:?} is not one of {WORKFLOW_FORMATS:?}",
                workflow.format
            ),
        ));
    }

    if workflow.format != WORKFLOW_FORMAT_0_2 {
        if workflow.input_schema.is_some() {
            return Err(violation(
                "W01",
                format!("inputSchema needs format {WORKFLOW_FORMAT_0_2:?}"),
            ));
        }
        if workflow.on_intervention.is_some() {
            return Err(violation(
                "W01",
                format!("onIntervention needs format {WORKFLOW_FORMAT_0_2:?}"),
            ));
        }
        if workflow.outcomes.is_some() {
            return Err(violation(
                "W01",
                format!("outcomes needs format {WORKFLOW_FORMAT_0_2:?}"),
            ));
        }
        if workflow.output_schemas.is_some() {
            return Err(violation(
                "W01",
                format!("outputSchemas needs format {WORKFLOW_FORMAT_0_2:?}"),
            ));
        }
        if workflow.workflows.is_some() {
            return Err(violation(
                "W01",
                format!("workflows needs format {WORKFLOW_FORMAT_0_2:?}"),
            ));
        }
        if let Some(id) = nodes
            .keys()
            .find(|id| written_outcome(&nodes[*id]).is_some())
        {
            return Err(violation(
                "W01",
                format!("node {id:?}: outcome needs format {WORKFLOW_FORMAT_0_2:?}"),
            ));
        }
        if let Some(id) = nodes
            .keys()
            .find(|id| output_schemas(&nodes[*id]).is_some())
        {
            return Err(violation(
                "W01",
                format!("node {id:?}: outputSchemas needs format {WORKFLOW_FORMAT_0_2:?}"),
            ));
        }
        if let Some(id) = nodes.keys().find(|id| {
            matches!(
                &nodes[*id],
                Node::Activity {
                    params: Some(_),
                    ..
                }
            )
        }) {
            return Err(violation(
                "W01",
                format!("node {id:?}: params needs format {WORKFLOW_FORMAT_0_2:?}"),
            ));
        }
    }

    if !pattern::is_name(&workflow.name) {
        return Err(violation("W02", "name must match [A-Za-z0-9_.-]{1,128}"));
    }

    if nodes.is_empty() || nodes.len() > MAX_NODES {
        return Err(violation("W03", format!("1 to {MAX_NODES} nodes required")));
    }
    if let Some(id) = nodes.keys().find(|id| !pattern::is_id(id)) {
        return Err(violation(
            "W03",
            format!("node ID {id:?} must match [A-Za-z0-9_-]{{1,64}}"),
        ));
    }

    if let Some(id) = workflow.actions.keys().find(|id| !pattern::is_id(id)) {
        return Err(violation(
            "W04",
            format!("action ID {id:?} must match [A-Za-z0-9_-]{{1,64}}"),
        ));
    }

    if !nodes.contains_key(&workflow.start) {
        return Err(violation(
            "W05",
            format!("start {:?} names no node", workflow.start),
        ));
    }

    let limits = &workflow.limits;
    if !(1..=MAX_VISITS_PER_NODE).contains(&limits.max_visits_per_node) {
        return Err(violation(
            "W06",
            format!("maxVisitsPerNode must be in 1..={MAX_VISITS_PER_NODE}"),
        ));
    }
    if !(1..=MAX_ACTIVATIONS).contains(&limits.max_activations) {
        return Err(violation(
            "W06",
            format!("maxActivations must be in 1..={MAX_ACTIVATIONS}"),
        ));
    }

    let v0_2 = is_0_2(workflow);
    if v0_2 && root.is_none() {
        closure(workflow)?;
    }

    let children = root.unwrap_or(workflow).workflows.as_ref();
    let mut policies = BTreeMap::new();
    for (id, action) in &workflow.actions {
        policies.insert(id.clone(), action_policy(id, action, v0_2, children)?);
    }

    // In a 0.2 document, a node routes `exhausted` only when it has loop limits.
    let may_route_exhausted = |node: &Node| v0_2 && node.loop_limits().is_some();

    for (id, node) in nodes {
        if let Node::Activity {
            action, outcomes, ..
        } = node
        {
            let Some(policy) = policies.get(action) else {
                return Err(violation(
                    "W08",
                    format!("node {id:?}: action {action:?} is not defined"),
                ));
            };
            if let Some(outcome) = policy
                .outcomes
                .iter()
                .find(|outcome| !outcomes.contains_key(*outcome))
            {
                return Err(violation(
                    "W08",
                    format!("node {id:?} does not route outcome {outcome:?}"),
                ));
            }
            if let Some(extra) = outcomes.keys().find(|key| {
                *key != OUTCOME_FAILED
                    && !(*key == OUTCOME_EXHAUSTED && may_route_exhausted(node))
                    && !policy.outcomes.contains(key)
            }) {
                return Err(violation(
                    "W08",
                    format!("node {id:?} routes {extra:?}, which its action does not declare"),
                ));
            }
            targets_exist("W08", id, outcomes, workflow)?;
        }
    }

    for (id, node) in nodes {
        if let Node::AwaitSignal {
            signal, outcomes, ..
        } = node
        {
            if !pattern::is_signal(signal) {
                return Err(violation(
                    "W09",
                    format!("node {id:?}: signal must match [A-Za-z0-9_.-]{{1,64}}"),
                ));
            }
            if outcomes.is_empty() {
                return Err(violation("W09", format!("node {id:?} routes no outcome")));
            }
            if let Some(key) = outcomes.keys().find(|key| !pattern::is_outcome(key)) {
                return Err(violation(
                    "W09",
                    format!("node {id:?}: outcome {key:?} must match [a-z0-9][a-z0-9-]{{0,63}}"),
                ));
            }
            if v0_2 && outcomes.contains_key(OUTCOME_EXHAUSTED) && !may_route_exhausted(node) {
                return Err(violation(
                    "W09",
                    format!("node {id:?} routes {OUTCOME_EXHAUSTED:?} but has no loopLimits"),
                ));
            }
            targets_exist("W09", id, outcomes, workflow)?;
        }
    }

    let dialect = dialect(workflow);
    for (id, node) in nodes {
        let checked = match node {
            Node::Activity { input, params, .. } => mapping::check_dialect(input, dialect)
                .and_then(|()| match params {
                    Some(params) => mapping::check_dialect(params, dialect)
                        .map_err(|reason| format!("params: {reason}")),
                    None => Ok(()),
                }),
            Node::Complete { output, .. } => mapping::check_dialect(output, dialect),
            Node::AwaitSignal { .. } | Node::Fail { .. } => Ok(()),
        };
        if let Err(reason) = checked {
            return Err(violation("W10", format!("node {id:?}: {reason}")));
        }
    }

    for (id, node) in nodes {
        if let Node::Fail { error } = node {
            if !pattern::is_error_code(&error.code) {
                return Err(violation(
                    "W11",
                    format!("node {id:?}: error.code must match [a-z0-9][a-z0-9.-]{{0,63}}"),
                ));
            }
            if error.node_id.is_some() {
                return Err(violation(
                    "W11",
                    format!("node {id:?}: error.nodeId must be null"),
                ));
            }
        }
    }

    for (id, node) in nodes {
        loop_limits(id, node, workflow, v0_2)?;
    }

    output_schemas_fit(workflow, &policies)?;

    if v0_2 {
        reachability(workflow)?;
    }

    endings(workflow)?;

    Ok(policies)
}

/// The `outcome` a `complete` node writes; `None` for one that writes none and any
/// other node.
fn written_outcome(node: &Node) -> Option<&str> {
    match node {
        Node::Complete { outcome, .. } => outcome.as_deref(),
        _ => None,
    }
}

/// W16: the workflow's `outcomes` are well formed, every `complete` node ends with a
/// declared outcome and every outcome `outcomes` names is some `complete` node's, and
/// `outputSchemas` holds an object for declared outcomes only. A 0.1 document has
/// none of these fields (W01), so it passes.
fn endings(workflow: &Workflow) -> Result<(), Failure> {
    let default = [OUTCOME_OK.to_string()];
    let declared: &[String] = match &workflow.outcomes {
        Some(outcomes) => outcomes,
        None => &default,
    };
    if declared.is_empty() {
        return Err(violation("W16", "outcomes is empty"));
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for outcome in declared {
        if !pattern::is_outcome(outcome) {
            return Err(violation(
                "W16",
                format!("outcome {outcome:?} must match [a-z0-9][a-z0-9-]{{0,63}}"),
            ));
        }
        if [OUTCOME_FAILED, OUTCOME_EXHAUSTED, OUTCOME_UNMET].contains(&outcome.as_str()) {
            return Err(violation("W16", format!("outcome {outcome:?} is reserved")));
        }
        if !seen.insert(outcome.clone()) {
            return Err(violation(
                "W16",
                format!("outcomes declares {outcome:?} twice"),
            ));
        }
    }
    let mut ended = BTreeSet::new();
    for (id, node) in &workflow.nodes {
        let Some(outcome) = node.ending() else {
            continue;
        };
        if !seen.contains(outcome) {
            return Err(violation(
                "W16",
                format!("node {id:?} ends with {outcome:?}, which outcomes does not declare"),
            ));
        }
        ended.insert(outcome);
    }
    // Only written outcomes must be reached: a workflow without `outcomes` may end
    // at `fail` nodes alone, as it always could.
    let written = workflow.outcomes.iter().flatten();
    if let Some(outcome) = written.into_iter().find(|o| !ended.contains(o.as_str())) {
        return Err(violation(
            "W16",
            format!("no complete node ends with {outcome:?}"),
        ));
    }
    if let Some(schemas) = &workflow.output_schemas {
        if schemas.is_empty() {
            return Err(violation("W16", "outputSchemas is empty"));
        }
        for (outcome, schema) in schemas {
            if !seen.contains(outcome) {
                return Err(violation(
                    "W16",
                    format!("outputSchemas names {outcome:?}, which outcomes does not declare"),
                ));
            }
            if !schema.is_object() {
                return Err(violation(
                    "W16",
                    format!("the schema of {outcome:?} is not an object"),
                ));
            }
        }
    }
    Ok(())
}

fn output_schemas(node: &Node) -> Option<&BTreeMap<String, Value>> {
    match node {
        Node::Activity { output_schemas, .. } | Node::AwaitSignal { output_schemas, .. } => {
            output_schemas.as_ref()
        }
        Node::Complete { .. } | Node::Fail { .. } => None,
    }
}

/// W13: each node's `outputSchemas` is non-empty, keyed by outcomes the node can
/// produce, and holds objects; await-signal nodes that wait for one signal declare
/// equal schemas for every outcome they share. The schemas' contents are the host's.
fn output_schemas_fit(
    workflow: &Workflow,
    policies: &BTreeMap<String, ActionPolicy>,
) -> Result<(), Failure> {
    let mut waiters: BTreeMap<&str, (&str, &BTreeMap<String, String>)> = BTreeMap::new();
    for (id, node) in &workflow.nodes {
        let schemas = output_schemas(node);
        for (outcome, schema) in schemas.into_iter().flatten() {
            let produced = match node {
                Node::Activity { action, .. } => policies
                    .get(action)
                    .is_some_and(|policy| policy.outcomes.contains(outcome)),
                Node::AwaitSignal { outcomes, .. } => outcomes.contains_key(outcome),
                Node::Complete { .. } | Node::Fail { .. } => false,
            };
            if !produced || outcome == OUTCOME_FAILED || outcome == OUTCOME_EXHAUSTED {
                return Err(violation(
                    "W13",
                    format!(
                        "node {id:?}: outputSchemas names {outcome:?}, which is not an outcome \
                         the node produces"
                    ),
                ));
            }
            if !schema.is_object() {
                return Err(violation(
                    "W13",
                    format!("node {id:?}: the schema of {outcome:?} is not an object"),
                ));
            }
        }
        if schemas.is_some_and(BTreeMap::is_empty) {
            return Err(violation(
                "W13",
                format!("node {id:?}: outputSchemas is empty"),
            ));
        }
        let Node::AwaitSignal {
            signal, outcomes, ..
        } = node
        else {
            continue;
        };
        let Some((other, other_outcomes)) = waiters.get(signal.as_str()) else {
            waiters.insert(signal, (id, outcomes));
            continue;
        };
        let theirs = output_schemas(&workflow.nodes[*other]);
        for outcome in outcomes.keys().filter(|o| other_outcomes.contains_key(*o)) {
            if schemas.and_then(|s| s.get(outcome)) != theirs.and_then(|s| s.get(outcome)) {
                return Err(violation(
                    "W13",
                    format!(
                        "nodes {other:?} and {id:?} wait for signal {signal:?} with different \
                         schemas for outcome {outcome:?}"
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Rule W12 for one node.
fn loop_limits(id: &str, node: &Node, workflow: &Workflow, v0_2: bool) -> Result<(), Failure> {
    // An end node cannot carry the field at all: it does not decode.
    let (Some(limits), Some(outcomes)) = (node.loop_limits(), node.outcomes()) else {
        return Ok(());
    };
    if !v0_2 {
        return Err(violation(
            "W12",
            format!("node {id:?}: loopLimits needs format {WORKFLOW_FORMAT_0_2:?}"),
        ));
    }
    if limits.is_empty() {
        return Err(violation(
            "W12",
            format!("node {id:?}: loopLimits is empty"),
        ));
    }
    let ceiling = workflow.limits.max_visits_per_node;
    for (outcome, limit) in limits {
        if outcome == OUTCOME_EXHAUSTED || !outcomes.contains_key(outcome) {
            return Err(violation(
                "W12",
                format!("node {id:?}: loopLimits names {outcome:?}, which the node does not route"),
            ));
        }
        if *limit == 0 || limit.saturating_add(1) > ceiling {
            return Err(violation(
                "W12",
                format!(
                    "node {id:?}: loop limit {limit} for {outcome:?} must be at least 1 and \
                     at most maxVisitsPerNode - 1 ({})",
                    ceiling.saturating_sub(1)
                ),
            ));
        }
    }
    if !outcomes.contains_key(OUTCOME_EXHAUSTED) {
        return Err(violation(
            "W12",
            format!("node {id:?} has loopLimits but routes no {OUTCOME_EXHAUSTED:?}"),
        ));
    }
    Ok(())
}

/// Rules W14 and W15: every node is reachable from `start`, and from every node some
/// path reaches a `complete` or `fail` node. Each reports the first node in byte order
/// that breaks it.
fn reachability(workflow: &Workflow) -> Result<(), Failure> {
    let nodes = &workflow.nodes;
    fn targets(node: &Node) -> Vec<&String> {
        node.outcomes()
            .map(|outcomes| outcomes.values().collect())
            .unwrap_or_default()
    }

    let mut reached = BTreeSet::from([workflow.start.as_str()]);
    let mut frontier = vec![workflow.start.as_str()];
    while let Some(id) = frontier.pop() {
        for target in nodes.get(id).map(targets).unwrap_or_default() {
            if reached.insert(target) {
                frontier.push(target);
            }
        }
    }
    if let Some(id) = nodes.keys().find(|id| !reached.contains(id.as_str())) {
        return Err(violation(
            "W14",
            format!(
                "node {id:?} is not reachable from start {:?}",
                workflow.start
            ),
        ));
    }

    // Walk the arrows backwards from the ends.
    let mut into: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (id, node) in nodes {
        for target in targets(node) {
            into.entry(target.as_str()).or_default().push(id.as_str());
        }
    }
    let mut ends: BTreeSet<&str> = nodes
        .iter()
        .filter(|(_, node)| node.outcomes().is_none())
        .map(|(id, _)| id.as_str())
        .collect();
    let mut frontier: Vec<&str> = ends.iter().copied().collect();
    while let Some(id) = frontier.pop() {
        for source in into.get(id).into_iter().flatten() {
            if ends.insert(source) {
                frontier.push(source);
            }
        }
    }
    if let Some(id) = nodes.keys().find(|id| !ends.contains(id.as_str())) {
        return Err(violation(
            "W15",
            format!("node {id:?} reaches no complete or fail node"),
        ));
    }
    Ok(())
}

/// The mapping dialect of a document whose format passed W01.
fn dialect(workflow: &Workflow) -> Dialect {
    if is_0_2(workflow) {
        Dialect::V0_2
    } else {
        Dialect::V0_1
    }
}

/// Rule W07 for one action. An effect this semantics version does not support is
/// reported as soon as the action parses, ahead of the action's other requirements.
/// A workflow action of a 0.2 document is not parsed: its contract is derived from
/// the entry of `children` it names (W17), with the effect it writes.
fn action_policy(
    id: &str,
    action: &serde_json::Value,
    v0_2: bool,
    children: Option<&BTreeMap<String, Workflow>>,
) -> Result<ActionPolicy, Failure> {
    let derived = match workflow_action(action).filter(|_| v0_2) {
        Some(name) => {
            let child = name.and_then(|name| children?.get(name)).ok_or_else(|| {
                violation("W17", format!("action {id:?} names no entry of workflows"))
            })?;
            let effect = action
                .get("effect")
                .ok_or_else(|| violation("W07", format!("action {id:?}: missing field `effect`")))
                .and_then(|effect| {
                    Effect::deserialize(effect)
                        .map_err(|error| violation("W07", format!("action {id:?}: {error}")))
                })?;
            Some(ActionPolicy::derived(child, effect))
        }
        None => None,
    };
    let policy = match derived {
        Some(policy) => policy,
        None => ActionPolicy::deserialize(action)
            .map_err(|error| violation("W07", format!("action {id:?}: {error}")))?,
    };
    if policy.effect == Effect::Reconcilable {
        return Err(failure::incompatible(
            code::WORKFLOW_UNSUPPORTED_EFFECT,
            format!("action {id:?}: effect reconcilable is not supported"),
        ));
    }
    if policy.outcomes.is_empty() {
        return Err(violation(
            "W07",
            format!("action {id:?} declares no outcome"),
        ));
    }
    let mut seen = BTreeSet::new();
    for outcome in &policy.outcomes {
        if !pattern::is_outcome(outcome) {
            return Err(violation(
                "W07",
                format!("action {id:?}: outcome {outcome:?} must match [a-z0-9][a-z0-9-]{{0,63}}"),
            ));
        }
        if outcome == OUTCOME_FAILED || (v0_2 && outcome == OUTCOME_EXHAUSTED) {
            return Err(violation(
                "W07",
                format!("action {id:?}: outcome {outcome:?} is reserved"),
            ));
        }
        if !seen.insert(outcome.as_str()) {
            return Err(violation(
                "W07",
                format!("action {id:?} declares outcome {outcome:?} twice"),
            ));
        }
    }
    if !(1..=MAX_ATTEMPTS).contains(&policy.retry.max_attempts) {
        return Err(violation(
            "W07",
            format!("action {id:?}: maxAttempts must be in 1..={MAX_ATTEMPTS}"),
        ));
    }
    Ok(policy)
}

/// The effect an action writes, as written.
fn effect_of(action: &Value) -> &str {
    action
        .get("effect")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// Whether an action's effect is the one whose attempts are never issued again.
fn never_repeated(action: &Value) -> bool {
    action
        .get("effect")
        .and_then(|effect| Effect::deserialize(effect).ok())
        == Some(Effect::Unsafe)
}

/// The members a workflow action may have: SWL subworkflows W2, with `kind` naming
/// the binding as every Runspore action does.
const WORKFLOW_ACTION_MEMBERS: [&str; 3] = ["kind", "workflow", "effect"];

/// Rule W17 (0.2), the workflow actions of the root document and the closure in its
/// `workflows` (the SWL subworkflows profile, its §5 rules W1 to W6), then each entry
/// validated as a workflow of its own with rules W01–W16 in the root's context. Each
/// part is checked across the root and every entry, in key order, before the next.
fn closure(root: &Workflow) -> Result<(), Failure> {
    let empty = BTreeMap::new();
    let entries = root.workflows.as_ref().unwrap_or(&empty);
    // The root first, then each entry; `None` names the root.
    let defs: Vec<(Option<&str>, &Workflow)> = std::iter::once((None, root))
        .chain(
            entries
                .iter()
                .map(|(key, entry)| (Some(key.as_str()), entry)),
        )
        .collect();
    let at = |def: Option<&str>, details: String| match def {
        None => details,
        Some(key) => format!("workflows {key:?}: {details}"),
    };
    // Every workflow action: where it is, its ID, the action, and the name it gives.
    // A 0.1 entry has none: it reads every action as a contract.
    let mut calls = Vec::new();
    for (def, workflow) in defs.iter().filter(|(_, w)| is_0_2(w)) {
        for (id, action) in &workflow.actions {
            if let Some(name) = workflow_action(action) {
                calls.push((*def, id.as_str(), action, name));
            }
        }
    }
    // The definition a name reaches: an entry, else the root by its name.
    let resolve = |name: &str| -> Option<Option<&str>> {
        if let Some((key, _)) = entries.get_key_value(name) {
            Some(Some(key.as_str()))
        } else {
            (name == root.name).then_some(None)
        }
    };

    // SWL W1: `workflow` names an entry (or the root, which SWL W4 refuses below).
    for (def, id, _, name) in &calls {
        if name.and_then(resolve).is_none() {
            return Err(violation(
                "W17",
                at(*def, format!("action {id:?} names no entry of workflows")),
            ));
        }
    }
    // SWL W2: nothing but the binding and the effect; the rest of the contract is
    // the child's.
    for (def, id, action, _) in &calls {
        let members = action.as_object().into_iter().flatten().map(|(k, _)| k);
        if let Some(member) = members
            .into_iter()
            .find(|k| !WORKFLOW_ACTION_MEMBERS.contains(&k.as_str()))
        {
            return Err(violation(
                "W17",
                at(
                    *def,
                    format!("workflow action {id:?} has {member:?}, which comes from its child"),
                ),
            ));
        }
    }
    // The definitions each definition names, in order.
    let named = |def: Option<&str>| -> Vec<Option<&str>> {
        calls
            .iter()
            .filter(|(d, ..)| *d == def)
            .filter_map(|(.., name)| name.and_then(resolve))
            .collect()
    };
    let workflow_of = |def: Option<&str>| match def {
        None => root,
        Some(key) => &entries[key],
    };
    // SWL W3: an action whose effect is not `Effect::Unsafe` may not reach one whose
    // effect is: the child could stop with work in flight that the caller would retry.
    for (def, id, action, name) in &calls {
        if never_repeated(action) {
            continue;
        }
        let mut seen = BTreeSet::new();
        let mut frontier: Vec<Option<&str>> = name.and_then(resolve).into_iter().collect();
        let mut held_at = None;
        while let Some(reached) = frontier.pop() {
            if !seen.insert(reached) {
                continue;
            }
            let held = workflow_of(reached)
                .actions
                .iter()
                .find(|(_, a)| never_repeated(a));
            if let Some((held_id, held)) = held {
                held_at = Some((reached, held_id, held));
                break;
            }
            frontier.extend(named(reached));
        }
        if let Some((reached, held_id, held)) = held_at {
            let holder = reached.unwrap_or(root.name.as_str());
            return Err(violation(
                "W17",
                at(
                    *def,
                    format!(
                        "workflow action {id:?} has effect {:?}, and reaches action \
                         {held_id:?} of {holder:?}, whose effect is {:?}",
                        effect_of(action),
                        effect_of(held)
                    ),
                ),
            ));
        }
    }
    // SWL W4: no definition reaches itself, the root included.
    for (def, _) in &defs {
        let mut seen = BTreeSet::new();
        let mut frontier = named(*def);
        while let Some(reached) = frontier.pop() {
            if reached == *def {
                let name = def.unwrap_or(root.name.as_str());
                return Err(violation(
                    "W17",
                    format!("{name:?} reaches itself through workflow actions"),
                ));
            }
            if seen.insert(reached) {
                frontier.extend(named(reached));
            }
        }
    }
    // SWL W5: a child takes only its input.
    for (def, workflow) in &defs {
        for (node_id, node) in &workflow.nodes {
            let Node::Activity {
                action,
                params: Some(_),
                ..
            } = node
            else {
                continue;
            };
            let called = workflow.actions.get(action).and_then(workflow_action);
            if called.is_some() && is_0_2(workflow) {
                return Err(violation(
                    "W17",
                    at(
                        *def,
                        format!("node {node_id:?} has params, and its action is a workflow action"),
                    ),
                ));
            }
        }
    }
    // SWL W6: entries keyed by name, one level deep, each one called.
    for (key, entry) in entries {
        if entry.name != *key {
            return Err(violation(
                "W17",
                format!("workflows {key:?} holds a workflow named {:?}", entry.name),
            ));
        }
        if entry.workflows.is_some() {
            return Err(violation(
                "W17",
                format!("workflows {key:?} has workflows of its own"),
            ));
        }
    }
    let mut reached = BTreeSet::new();
    let mut frontier = named(None);
    while let Some(def) = frontier.pop() {
        if reached.insert(def) {
            frontier.extend(named(def));
        }
    }
    if let Some(key) = entries
        .keys()
        .find(|k| !reached.contains(&Some(k.as_str())))
    {
        return Err(violation(
            "W17",
            format!("workflows {key:?} is named by no workflow action"),
        ));
    }

    for (key, entry) in entries {
        validate(entry, Some(root)).map_err(|mut failure| {
            failure.details = format!("workflows {key:?}: {}", failure.details);
            failure
        })?;
    }
    Ok(())
}

fn targets_exist(
    rule: &str,
    id: &str,
    outcomes: &BTreeMap<String, String>,
    workflow: &Workflow,
) -> Result<(), Failure> {
    match outcomes
        .iter()
        .find(|(_, target)| !workflow.nodes.contains_key(*target))
    {
        Some((outcome, target)) => Err(violation(
            rule,
            format!("node {id:?}: outcome {outcome:?} targets {target:?}, which names no node"),
        )),
        None => Ok(()),
    }
}
