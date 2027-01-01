//! The build's checks beyond the schema: what joins `workflow.dot` and
//! `settings.json`, every rule of the kernel's validation (kernel.md §2) worded by
//! the build itself, file references, mappings, and likely run-time mistakes. Then,
//! when nothing is wrong, the package.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use runspore_types::artifact::{self, EntryKind, Owner};
use runspore_types::capabilities::{Shortfall, COMPONENT};
use runspore_types::model::{
    ActionPolicy, Workflow, OUTCOME_EXHAUSTED, OUTCOME_FAILED, OUTCOME_OK, OUTCOME_UNMET,
};
use runspore_types::parallel::{self, Split, Violation};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::closure::Closure;
use crate::diagnostic::{
    pointer, Applicability, Arg, At, Diagnostic, Edit, Fix, Found, Phase, Severity,
};
use crate::dot::{arrow_text, Dialect, Graph};
use crate::fits::{fits, Fit};
use crate::link::{Links, USE};
use crate::near::closest;
use crate::runner;
use crate::settings::{self, Action, Broken, Kind, Output};
use crate::spans::{Odd, Spans};
use crate::{is_outcome, File, Machine, Programs, DOT_FILE, ON_INTERVENTION, SETTINGS_FILE};

/// The codes of what is wrong with a list of outcomes (`Checks::outcome_list`).
struct OutcomeCodes {
    /// The names spore keeps for itself in this list.
    reserved_names: &'static [&'static str],
    /// Whether the dialect's reserved outcomes count too (`unmet` from 0.3 on).
    follows_dialect: bool,
    empty: &'static str,
    reserved: &'static str,
    bad: &'static str,
    repeated: &'static str,
}

/// An action's `outcomes`: how a step can end.
const ACTION_OUTCOMES: OutcomeCodes = OutcomeCodes {
    reserved_names: &[OUTCOME_FAILED, OUTCOME_EXHAUSTED],
    follows_dialect: true,
    empty: "action.no-outcomes",
    reserved: "action.reserved-outcome",
    bad: "action.bad-outcome",
    repeated: "action.repeated-outcome",
};

/// The workflow's `outcomes`: how a run can end.
const WORKFLOW_OUTCOMES: OutcomeCodes = OutcomeCodes {
    reserved_names: &[OUTCOME_FAILED, OUTCOME_EXHAUSTED, OUTCOME_UNMET],
    follows_dialect: false,
    empty: "workflow.no-outcomes",
    reserved: "workflow.reserved-outcome",
    bad: "workflow.bad-outcome",
    repeated: "workflow.repeated-outcome",
};

/// The codes of a schema of an `outputSchemas` that is not one, and its level in the
/// package (`Checks::load_schema`).
struct SchemaCodes {
    not_json: &'static str,
    outside: &'static str,
    level: usize,
}

/// A step's `outputSchemas`.
const STEP_SCHEMAS: SchemaCodes = SchemaCodes {
    not_json: "schema.file-not-json",
    outside: "schema.outside-subset",
    level: runspore_schema::ROOT_LEVEL,
};

/// The workflow's `outputSchemas`: the package, `outputSchemas`, the schema.
const ENDING_SCHEMAS: SchemaCodes = SchemaCodes {
    not_json: "workflow.schema-file-not-json",
    outside: "workflow.schema-outside-subset",
    level: runspore_schema::ENDING_LEVEL,
};

/// The schemas of a shared action's signature, in package form.
#[derive(Debug, Clone, Default)]
pub(crate) struct SignatureSchemas {
    pub input: Option<Value>,
    pub params: Option<Value>,
    /// By outcome.
    pub output: Map<String, Value>,
}

/// A shared action's schemas, which a step carries (`action.json`).
const SIGNATURE_SCHEMAS: SchemaCodes = SchemaCodes {
    not_json: "shared-action.schema-not-json",
    outside: "shared-action.schema-outside-subset",
    level: runspore_schema::ROOT_LEVEL,
};

/// The build-only marker a node's input or params uses for a copy of its schemas.
const MARKER: &str = "$outputSchemas";
/// The build-only marker for the schema of a result-mode answer built from them.
const RESULT_MARKER: &str = "$resultSchema";
const MARKERS: [&str; 2] = [MARKER, RESULT_MARKER];
const GET: &str = "$get";
const LITERAL: &str = "$literal";
const DEFAULT: &str = "default";
/// An operator's name and the operands it takes: how many (`None` for any one value),
/// exactly (`true`) or at least, and their shape.
type Operator = (&'static str, Option<(usize, bool)>, &'static str);
/// The operators of kernel.md §4 beyond `$get` and `$literal`.
const OPERATORS: [Operator; 4] = [
    ("$if", Some((3, true)), "[cond, then, else]"),
    ("$uuid", Some((1, false)), "[part, ...]"),
    ("$json", None, "value"),
    ("$join", Some((2, true)), "[list, separator]"),
];
const ROOTS: [&str; 4] = ["input", "nodes", "run", "from"];
/// 0.3: a gather's mappings read `arrivals` too (kernel.md §4).
const ROOTS_0_3: [&str; 5] = ["input", "nodes", "run", "from", "arrivals"];
/// What a command's `result` block reads (spec/host.md §3, `command`).
const RESULT_ROOTS: [&str; 5] = ["stdout", "input", "params", "run", "step"];
/// What an action's own mappings read: its `argv`, and its probe's, watch's and
/// stop's (spec/host.md §3).
const ACTION_ROOTS: [&str; 4] = ["input", "params", "run", "step"];
/// What `onIntervention.params` reads: the run's context, without `from` (spec/host.md
/// §2, Telling a person).
const ON_INTERVENTION_ROOTS: [&str; 3] = ["input", "nodes", "run"];
/// An external action's `async.timeoutMs` when it gives none (spec/host.md §2).
const DEFAULT_TIMEOUT_MS: u64 = 3_600_000;
/// The tries a repeatable action gets when it sets no `retry.maxAttempts`, so a try
/// lost to a crash runs again on its own, as Temporal's default retry policy does.
const DEFAULT_MAX_ATTEMPTS: u32 = 3;
/// Characters a shell would treat specially: a command line holding one is not
/// split into words safely.
const SHELL: &[char] = &[
    '\'', '"', '$', '*', '?', '[', ']', '\\', '|', '&', ';', '<', '>', '(', ')', '`', '~', '{',
    '}', '#', '!',
];

pub(crate) struct Checks<'a> {
    pub folder: &'a Path,
    pub dot: &'a str,
    pub graph: Option<&'a Graph>,
    pub value: &'a Value,
    pub spans: &'a Spans,
    pub settings_text: &'a str,
    pub found: &'a mut Found,
    pub machine: &'a Machine,
    pub broken: Broken,
    /// The files the settings name, by manifest path and owner.
    pub files: RefCell<BTreeMap<(String, Option<Owner>), File>>,
    /// Each step's schemas in package form, once checked.
    schemas: BTreeMap<String, Map<String, Value>>,
    /// The workflow's input schema in package form, once checked.
    input_schema: Option<Value>,
    /// The outcomes a run may end with: `outcomes` as written, or `["ok"]` without
    /// it; `None` when the list has a problem already reported.
    endings: Option<Vec<String>>,
    /// The workflow's `outputSchemas` in package form, once checked.
    ending_schemas: Option<Map<String, Value>>,
    /// `nodes` keys that name no step, left out of every other check.
    strays: BTreeSet<String>,
    /// Steps whose settings are under a misspelt key, reported as such.
    misspelt: BTreeSet<String>,
    /// The child workflows of the root's folder, and what joins them.
    closure: &'a Closure,
    /// The child this folder is, by its folder's name; `None` for the root.
    here: Option<&'a str>,
    /// The shared actions this folder links; `value` holds each as if written there.
    links: &'a Links,
    /// 0.3: each gather's optional branches, from the `optional=true` arrows into it,
    /// once the splits are established.
    optional: BTreeMap<String, Vec<String>>,
}

impl<'a> Checks<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        folder: &'a Path,
        dot: &'a str,
        graph: Option<&'a Graph>,
        value: &'a Value,
        spans: &'a Spans,
        settings_text: &'a str,
        found: &'a mut Found,
        machine: &'a Machine,
        closure: &'a Closure,
        here: Option<&'a str>,
        links: &'a Links,
    ) -> Self {
        Self {
            folder,
            dot,
            graph,
            value,
            spans,
            settings_text,
            found,
            machine,
            broken: Broken::default(),
            files: RefCell::new(BTreeMap::new()),
            schemas: BTreeMap::new(),
            input_schema: None,
            endings: Some(vec![OUTCOME_OK.to_string()]),
            ending_schemas: None,
            strays: BTreeSet::new(),
            misspelt: BTreeSet::new(),
            closure,
            here,
            links,
            optional: BTreeMap::new(),
        }
    }

    /// Whether the dialect has splits (0.3).
    fn splits(&self) -> bool {
        self.graph.is_some_and(|g| g.dialect.splits())
    }

    /// The outcomes no action declares and no schema names: `failed`, `exhausted`
    /// and, with splits, `unmet`.
    fn reserved(&self, outcome: &str) -> bool {
        outcome == OUTCOME_FAILED
            || outcome == OUTCOME_EXHAUSTED
            || (self.splits() && outcome == OUTCOME_UNMET)
    }

    /// What a step's mappings may read.
    fn roots(&self) -> &'static [&'static str] {
        if self.splits() {
            &ROOTS_0_3
        } else {
            &ROOTS
        }
    }

    /// The format `settings.json` should name: its dialect's. Without a readable
    /// `workflow.dot`, the one it names when that is a format at all, else the newest.
    fn expected_format(&self) -> &'static str {
        match self.graph {
            Some(graph) => graph.dialect.format(),
            None => self
                .value
                .get("format")
                .and_then(Value::as_str)
                .and_then(Dialect::for_format)
                .unwrap_or(Dialect::NEWEST)
                .format(),
        }
    }

    fn push(&mut self, d: Diagnostic) {
        self.found.push(d);
    }

    /// How much deeper this folder's package sits in the root's: a child's is an entry
    /// of its `workflows`.
    fn depth(&self) -> usize {
        if self.here.is_some() {
            runspore_schema::ENTRY_DEPTH
        } else {
            0
        }
    }

    /// Every check, in order.
    pub fn run(&mut self) {
        let before = self.found.list.len();
        self.every_check();
        self.place_in_use(before);
    }

    /// Moves what was found inside a linked action, which is not in this file, to the
    /// `use` that names it, and drops the fixes that would edit it.
    fn place_in_use(&mut self, from: usize) {
        let inside = |at: &str| {
            let steps = crate::diagnostic::steps(at);
            let linked = steps.len() > 2
                && steps[0] == "actions"
                && self.links.actions.contains_key(&steps[1])
                && self.spans.get(at).is_none();
            linked.then(|| pointer(&pointer("/actions", &steps[1]), USE))
        };
        for d in &mut self.found.list[from..] {
            if let Some(used) = d.pointer().and_then(inside) {
                d.at = At::value(used);
            }
            d.fixes.retain(|fix| {
                !fix.edits.iter().any(|edit| match edit {
                    Edit::Set { at, .. }
                    | Edit::Remove { at }
                    | Edit::Rename { at, .. }
                    | Edit::Replace { at, .. } => inside(at).is_some(),
                    Edit::Dot(_) | Edit::SettingsText(_) => false,
                })
            });
        }
    }

    fn every_check(&mut self) {
        if let (Some(name), Some(graph)) = (self.here, self.graph) {
            self.child(name, graph);
        }
        self.found.phase(Phase::Join);
        if self.graph.is_some() {
            self.stray_steps();
        }
        self.found.phase(Phase::Settings);
        self.canonical();
        let mut pruned = self.value.clone();
        if let Some(nodes) = pruned.get_mut("nodes").and_then(Value::as_object_mut) {
            for stray in &self.strays {
                nodes.remove(stray);
            }
        }
        // A linked action has the shape of the one it stands for; only what may be
        // written beside `use` is this file's.
        if let Some(actions) = pruned.get_mut("actions").and_then(Value::as_object_mut) {
            let broken = self.links.broken.iter();
            for id in self.links.actions.keys().chain(broken) {
                let Some(used) = actions.get_mut(id) else {
                    continue;
                };
                let mut shape = json!({"kind": "native", "function": USE, "effect": "pure"});
                for key in ["retry", "priority"] {
                    if let Some(value) = used.get(key) {
                        shape[key] = value.clone();
                    }
                }
                *used = shape;
            }
        }
        for d in self.links.found.clone() {
            self.push(d);
        }
        let format = self.expected_format();
        settings::shape(&pruned, self.found, &mut self.broken, format);
        if !self.value.is_object() {
            return;
        }
        for id in &self.links.broken {
            self.broken.add(&pointer("/actions", id));
        }
        self.format_agrees();
        self.input_schema();
        self.workflow_outcomes();
        self.ending_schemas();
        for id in self.ids("actions") {
            self.action(&id);
        }
        self.on_intervention();
        self.found.phase(Phase::Join);
        if let Some(graph) = self.graph {
            for id in &graph.order {
                self.step(graph, id);
            }
            self.signal_schemas(graph);
            self.endings(graph);
        }
        self.found.phase(Phase::Graph);
        if let Some(graph) = self.graph {
            let routes_broken = self.found.list.iter().any(|d| {
                matches!(d.phase, Phase::Dot | Phase::Join) && severity(d) == Severity::Problem
            });
            if !routes_broken {
                self.reachability(graph);
                if graph.dialect.splits()
                    && !self
                        .found
                        .list
                        .iter()
                        .any(|d| severity(d) == Severity::Problem)
                {
                    self.parallel(graph);
                }
            }
        }
    }

    /// The settings' `format` is the one of the dialect of `workflow.dot`. Another
    /// known format is `settings.format-mismatch`; one that is no format at all was
    /// reported by the schema.
    fn format_agrees(&mut self) {
        let Some(graph) = self.graph else { return };
        let Some(format) = self.value.get("format").and_then(Value::as_str) else {
            return;
        };
        let expected = graph.dialect.format();
        if format != expected && Dialect::for_format(format).is_some() {
            self.push(
                Diagnostic::new("settings.format-mismatch", At::value("/format"))
                    .arg("format", Arg::Input("/format".to_string()))
                    .arg("dialect", Arg::computed(graph.dialect.text()))
                    .arg("expected", Arg::computed(expected))
                    .fix(Fix::safe(vec![Edit::Set {
                        at: "/format".to_string(),
                        value: json!(expected),
                    }])),
            );
        }
    }

    fn ids(&self, key: &str) -> Vec<String> {
        self.value
            .get(key)
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------------
    // Values JSON allows and the package does not
    // ------------------------------------------------------------------

    pub(crate) fn canonical(&mut self) {
        for odd in self.spans.odd.clone() {
            match odd {
                Odd::Duplicate(at, span) => {
                    let key = span.key.clone().unwrap_or(span.value.clone());
                    let lines = crate::spans::Lines::new(self.settings_text);
                    let (line, col) = lines.position(key.start);
                    let len = self.settings_text[key.clone()].chars().count();
                    self.broken.add(&at);
                    let mut d =
                        Diagnostic::new("settings.repeated-key", At::settings_text(line, col, len))
                            .arg("key", Arg::Key(at.clone()))
                            .arg("place", Arg::Place(parent(&at)));
                    // JSON keeps the last copy: removing the first changes nothing else.
                    if let Some(first) = self.spans.get(&at) {
                        let start = first.key.as_ref().map_or(first.value.start, |k| k.start);
                        let next = self
                            .spans
                            .children(&parent(&at))
                            .iter()
                            .filter_map(|c| self.spans.get(c))
                            .map(|c| c.key.as_ref().map_or(c.value.start, |k| k.start))
                            .chain([key.start])
                            .filter(|s| *s > first.value.end)
                            .min();
                        if let Some(next) = next {
                            let (line, col) = lines.position(start);
                            let (end_line, end_col) = lines.position(next);
                            d = d.fix(Fix::safe(vec![Edit::SettingsText(
                                crate::diagnostic::TextEdit {
                                    line,
                                    col,
                                    end_line,
                                    end_col,
                                    text: String::new(),
                                },
                            )]));
                        }
                    }
                    self.push(d);
                }
                Odd::NotInteger(at) => {
                    self.broken.add(&at);
                    let mut d = Diagnostic::new("settings.not-integer", At::value(&at))
                        .arg("value", Arg::Input(at.clone()))
                        .arg("place", Arg::Place(at.clone()));
                    if let Some(n) = self.value.pointer(&at).and_then(Value::as_f64) {
                        let rounded = json!(n.round() as i64);
                        d = d.fix(
                            Fix::review(vec![Edit::Set {
                                at: at.clone(),
                                value: rounded.clone(),
                            }])
                            .arg("rounded", Arg::Computed(rounded)),
                        );
                    }
                    self.push(d);
                }
                Odd::OutOfRange(at) => {
                    self.broken.add(&at);
                    self.push(
                        Diagnostic::new("settings.number-too-large", At::value(&at))
                            .arg("value", Arg::Input(at.clone()))
                            .arg("place", Arg::Place(at)),
                    );
                }
                Odd::TooDeep(at) => {
                    self.broken.add(&at);
                    // The member it is in, three levels down at most: the full path is
                    // as deep as the problem.
                    let steps = crate::diagnostic::steps(&at);
                    let place = steps
                        .iter()
                        .take(3)
                        .fold(String::new(), |p, s| pointer(&p, s));
                    self.push(
                        Diagnostic::new("settings.too-deep", At::value(&at))
                            .arg("place", Arg::Place(place)),
                    );
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // `nodes` against the DOT
    // ------------------------------------------------------------------

    /// A key under `nodes` that names no step: a field that belongs elsewhere, a
    /// step's name misspelt, or a step `workflow.dot` lacks.
    fn stray_steps(&mut self) {
        let Some(graph) = self.graph else { return };
        let Some(nodes) = self.value.get("nodes").and_then(Value::as_object) else {
            return;
        };
        let action_fields = settings::fields("Action");
        let step_fields = settings::fields("Step");
        let keys: Vec<&String> = nodes.keys().collect();
        let text_order = self.spans.children("/nodes").to_vec();
        for key in keys {
            if graph.nodes.contains_key(key) {
                continue;
            }
            let at = pointer("/nodes", key);
            self.strays.insert(key.clone());
            let previous_step = text_order
                .iter()
                .position(|p| *p == at)
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| text_order.get(i))
                .map(|p| crate::diagnostic::steps(p).pop().unwrap_or_default());
            let moved = nodes[key].clone();
            let d = if action_fields.contains(key) && !step_fields.contains(key) {
                // Wording differs by grammar: "outcomes belong", "effect is a key".
                let code = if key.ends_with('s') {
                    "settings.misplaced-key"
                } else {
                    "settings.misplaced-action-key"
                };
                // Into the action of the step written just above, else every action.
                let previous_action = previous_step
                    .as_ref()
                    .and_then(|s| nodes.get(s))
                    .and_then(|s| s.get("action"))
                    .and_then(Value::as_str)
                    .map(String::from);
                let mut targets: Vec<String> = previous_action.into_iter().collect();
                for id in self.ids("actions") {
                    if !targets.contains(&id) {
                        targets.push(id);
                    }
                }
                if targets.is_empty() {
                    targets.extend(
                        previous_step
                            .clone()
                            .or_else(|| graph.order.first().cloned()),
                    );
                }
                let fixes = targets.iter().map(|a| {
                    let target = pointer(&pointer("/actions", a), key);
                    Fix::choice(vec![
                        Edit::Remove { at: at.clone() },
                        Edit::Set {
                            at: target,
                            value: moved.clone(),
                        },
                    ])
                    .arg("target", Arg::Place(pointer("/actions", a)))
                    .arg("field", Arg::Code(key.clone()))
                });
                Diagnostic::new(code, At::key(&at))
                    .arg("key", Arg::Key(at.clone()))
                    .fixes(fixes)
            } else if step_fields.contains(key) {
                let mut targets: Vec<String> = previous_step.into_iter().collect();
                for id in &graph.order {
                    if !targets.contains(id) && nodes.contains_key(id) {
                        targets.push(id.clone());
                    }
                }
                if targets.is_empty() {
                    targets.extend(graph.order.first().cloned());
                }
                let fixes = targets.iter().map(|s| {
                    let target = pointer(&pointer("/nodes", s), key);
                    let edits = if nodes.contains_key(s) {
                        vec![
                            Edit::Remove { at: at.clone() },
                            Edit::Set {
                                at: target,
                                value: moved.clone(),
                            },
                        ]
                    } else {
                        // The step has no entry yet: this line becomes it.
                        let mut entry = Map::new();
                        entry.insert(key.clone(), moved.clone());
                        vec![Edit::Replace {
                            at: at.clone(),
                            key: s.clone(),
                            value: Value::Object(entry),
                        }]
                    };
                    Fix::choice(edits)
                        .arg("target", Arg::Place(pointer("/nodes", s)))
                        .arg("field", Arg::Code(key.clone()))
                });
                Diagnostic::new("settings.misplaced-step-key", At::key(&at))
                    .arg("key", Arg::Key(at.clone()))
                    .fixes(fixes)
            } else {
                let unnamed = graph
                    .order
                    .iter()
                    .map(String::as_str)
                    .filter(|s| !nodes.contains_key(*s));
                let near = closest(key, unnamed);
                if let Some(near) = near {
                    self.misspelt.insert(near.to_string());
                }
                match near {
                    Some(near) => Diagnostic::new("settings.step-typo", At::key(&at))
                        .arg("key", Arg::Key(at.clone()))
                        .fix(
                            Fix::review(vec![Edit::Rename {
                                at: at.clone(),
                                to: near.to_string(),
                            }])
                            .arg("closest", Arg::computed(near.to_string())),
                        ),
                    None => Diagnostic::new("settings.unknown-step", At::key(&at))
                        .arg("key", Arg::Key(at.clone()))
                        .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
                }
            };
            self.push(d);
        }
    }

    // ------------------------------------------------------------------
    // Actions
    // ------------------------------------------------------------------

    /// An action's outcomes, as the routes see them: `None` when they are broken.
    fn outcomes(&self, action: &str) -> Option<Vec<String>> {
        let at = pointer(&pointer("/actions", action), "outcomes");
        if self.broken.touches(&at) || self.broken.within(&pointer("/actions", action)) {
            return None;
        }
        let id = action;
        if let Some(linked) = self.links.actions.get(id) {
            return Some(linked.shared.outcomes.clone());
        }
        let action = self.value.get("actions")?.get(id)?;
        if is_workflow_action(action) {
            // An action that closes a cycle is reported as such, not by its routes.
            let def = self.here.map(String::from);
            if self.closure.cycles.contains(&(def, id.to_string())) {
                return None;
            }
            let child = action.get("workflow")?.as_str()?;
            return self.closure.children.get(child)?.outcomes.clone();
        }
        match action.get("outcomes") {
            None => Some(vec![OUTCOME_OK.to_string()]),
            Some(Value::Array(list)) => list.iter().map(|o| o.as_str().map(String::from)).collect(),
            Some(_) => None,
        }
    }

    /// A list of outcomes, an action's or the workflow's, with the codes of `codes`:
    /// not empty, none reserved or malformed or repeated. Whether the routes can use it.
    fn outcome_list(&mut self, codes: &OutcomeCodes, outcomes_at: &str, list: &[Value]) -> bool {
        // A list the routes cannot use: its arrows are not checked against it.
        let mut unusable = list.is_empty();
        if list.is_empty() {
            self.push(
                Diagnostic::new(codes.empty, At::key(outcomes_at)).fix(Fix::review(vec![
                    Edit::Remove {
                        at: outcomes_at.to_string(),
                    },
                ])),
            );
        }
        let mut seen = BTreeSet::new();
        for (i, outcome) in list.iter().enumerate() {
            let at = pointer(outcomes_at, &i.to_string());
            let Some(outcome) = outcome.as_str() else {
                continue;
            };
            if codes.reserved_names.contains(&outcome)
                || (codes.follows_dialect && self.reserved(outcome))
            {
                unusable = true;
                self.push(
                    Diagnostic::new(codes.reserved, At::value(&at))
                        .arg("outcome", Arg::Input(at.clone()))
                        .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
                );
            } else if !is_outcome(outcome) {
                let fixed: String = outcome
                    .to_lowercase()
                    .chars()
                    .map(|c| {
                        if c.is_ascii_lowercase() || c.is_ascii_digit() {
                            c
                        } else {
                            '-'
                        }
                    })
                    .collect::<String>()
                    .trim_matches('-')
                    .chars()
                    .take(64)
                    .collect();
                unusable = true;
                let mut d = Diagnostic::new(codes.bad, At::value(&at))
                    .arg("outcome", Arg::Input(at.clone()));
                if is_outcome(&fixed) {
                    d = d.fix(Fix::review(vec![Edit::Set {
                        at: at.clone(),
                        value: json!(fixed),
                    }]));
                }
                self.push(d);
            } else if !seen.insert(outcome) {
                self.push(
                    Diagnostic::new(codes.repeated, At::value(&at))
                        .arg("outcome", Arg::Input(at.clone()))
                        .fix(Fix::safe(vec![Edit::Remove { at: at.clone() }])),
                );
            }
        }
        if unusable {
            self.broken.add(outcomes_at);
        }
        !unusable
    }

    /// Each count of milliseconds of the action at `here` fits what the kernel holds.
    fn durations(&mut self, here: &str) {
        for (object, field) in [
            ("retry", "backoffMs"),
            ("retry", "maxBackoffMs"),
            ("async", "timeoutMs"),
            ("async", "leaseMs"),
        ] {
            let at = pointer(&pointer(here, object), field);
            let ms = self.value.pointer(&at).and_then(Value::as_str);
            let too_large = ms
                .and_then(|ms| ms.parse::<u64>().ok())
                .is_some_and(|ms| ms > i64::MAX as u64);
            if too_large && !self.broken.touches(&at) {
                let limit = json!(i64::MAX.to_string());
                self.push(
                    Diagnostic::new("settings.too-large", At::value(&at))
                        .arg("value", Arg::Input(at.clone()))
                        .arg("place", Arg::Place(at.clone()))
                        .fix(
                            Fix::review(vec![Edit::Set {
                                at: at.clone(),
                                value: limit.clone(),
                            }])
                            .arg("limit", Arg::Computed(limit)),
                        ),
                );
            }
        }
    }

    fn action(&mut self, id: &str) {
        let here = pointer("/actions", id);
        if self.broken.within(&here) {
            return;
        }
        let Some(raw) = self.value.pointer(&here).cloned() else {
            return;
        };
        if !raw.is_object() {
            return;
        }
        if !crate::is_node_id(id) {
            self.push(Diagnostic::new("action.bad-name", At::key(&here)));
        }
        if let Some(linked) = self.links.actions.get(id) {
            // Checked in its own folder, but for what depends on this one: the `retry`
            // written here, and the outcomes this workflow's dialect keeps for itself. Its
            // files join this workflow's.
            self.durations(&here);
            let outcomes: Vec<Value> = linked.shared.outcomes.iter().map(|o| json!(o)).collect();
            self.outcome_list(&ACTION_OUTCOMES, &pointer(&here, "outcomes"), &outcomes);
            // Its place in the package: the package, `actions`, the action.
            let level = 2 + self.depth() + runspore_schema::nesting(&linked.shared.action);
            if level > runspore_types::canonical::MAX_DEPTH {
                let at = pointer(&here, USE);
                self.push(
                    Diagnostic::new("use.too-deep", At::value(&at)).arg("name", Arg::Input(at)),
                );
            }
            let mut files = self.files.borrow_mut();
            for file in linked.entries(id) {
                files.insert((file.path.clone(), file.owner.clone()), file);
            }
            return;
        }
        if is_workflow_action(&raw) && !self.broken.touches(&pointer(&here, "kind")) {
            self.workflow_action(id, &raw);
            return;
        }
        let workflow_at = pointer(&here, "workflow");
        let kind_at = pointer(&here, "kind");
        if raw.get("workflow").is_some()
            && raw.get("kind").and_then(Value::as_str).is_some()
            && !self.broken.touches(&workflow_at)
            && !self.broken.touches(&kind_at)
        {
            self.broken.add(&workflow_at);
            self.push(
                Diagnostic::new("action.workflow-without-kind", At::key(&workflow_at))
                    .arg("kind", Arg::Input(kind_at.clone()))
                    .fix(Fix::review(vec![Edit::Remove { at: workflow_at }])),
            );
        }
        let outcomes_at = pointer(&here, "outcomes");
        if let (false, Some(Value::Array(list))) =
            (self.broken.touches(&outcomes_at), raw.get("outcomes"))
        {
            self.outcome_list(&ACTION_OUTCOMES, &outcomes_at, list);
        }
        if let Some(Value::Array(assets)) = raw.get("assets") {
            for i in 0..assets.len() {
                let at = pointer(&pointer(&here, "assets"), &i.to_string());
                if !self.broken.touches(&at) {
                    self.reference(&at, EntryKind::Asset, Some(Owner::Action(id.to_string())));
                }
            }
        }
        self.bundled_programs(id, &raw);
        self.runner(id, &raw);
        self.durations(&here);
        let argv_at = pointer(&here, "argv");
        let command = raw.get("kind").and_then(Value::as_str) == Some("command");
        if let (true, false, Some(Value::Array(argv))) =
            (command, self.broken.touches(&argv_at), raw.get("argv"))
        {
            self.program(id, argv);
            self.argv_mappings(&argv_at, argv, id);
        }
        for program in ["probe", "watch", "stop"] {
            let at = format!("{here}/async/{program}/command/argv");
            if let (false, Some(Value::Array(argv))) =
                (self.broken.touches(&at), self.value.pointer(&at))
            {
                self.argv_mappings(&at, &argv.clone(), id);
            }
        }
        self.capabilities(id, &raw);
        // The rest reads the action as the build's own type, once it has that shape.
        let Ok(action) = serde_json::from_value::<Action>(raw.clone()) else {
            return;
        };
        self.lease(id, &action);
        if matches!(action.kind, Kind::External | Kind::Component) {
            return;
        }
        if action.kind == Kind::Native {
            if let (Some(known), Some(function)) = (&self.machine.functions, &action.function) {
                if !known.contains(function) {
                    self.push(
                        Diagnostic::new(
                            "action.unknown-function",
                            At::value(pointer(&here, "function")),
                        )
                        .arg("function", Arg::Input(pointer(&here, "function"))),
                    );
                }
            }
            return;
        }
        let declared = action
            .outcomes
            .clone()
            .unwrap_or_else(|| vec![OUTCOME_OK.to_string()]);
        // Exit 0 reads the result from stdout in result mode and with a `result` block.
        let reads_result = action.output == Some(Output::Result) || action.result.is_some();
        let exits_at = pointer(&here, "exitOutcomes");
        for (code, outcome) in action.exit_outcomes.iter().flatten() {
            let at = pointer(&exits_at, code);
            if code.parse::<i32>().is_err() {
                self.push(
                    Diagnostic::new("command.bad-exit-code", At::key(&at))
                        .arg("exit", Arg::Key(at.clone())),
                );
            } else if code.parse::<i32>() == Ok(0) && reads_result {
                self.push(
                    Diagnostic::new("command.result-exit-zero", At::key(&at))
                        .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
                );
            } else if !declared.contains(outcome) {
                let mut with = declared.clone();
                with.push(outcome.clone());
                self.push(
                    Diagnostic::new("command.exit-outcome", At::value(&at))
                        .arg("exit", Arg::Key(at.clone()))
                        .arg("outcome", Arg::Input(at.clone()))
                        .fix(Fix::review(vec![Edit::Set {
                            at: pointer(&here, "outcomes"),
                            value: json!(with),
                        }])),
                );
            }
        }
        if let Some(result) = &action.result {
            let at = pointer(&here, "result");
            if action.output != Some(Output::Json) {
                self.push(
                    Diagnostic::new("command.result-not-json", At::key(&at)).fix(Fix::review(
                        vec![Edit::Set {
                            at: pointer(&here, "output"),
                            value: json!("json"),
                        }],
                    )),
                );
            }
            for field in ["outcome", "output"] {
                let field_at = pointer(&at, field);
                if let (Some(mapping), false) = (result.get(field), self.broken.touches(&field_at))
                {
                    self.mapping(&field_at, mapping, None, id, &RESULT_ROOTS);
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Workflow actions and the closure (kernel.md W17)
    // ------------------------------------------------------------------

    /// A workflow action: only `kind`, `workflow` and `effect`; a child of the root's
    /// `workflows/` that does not lead back to a workflow that runs it; and `unsafe`
    /// when the child, or a workflow it runs, holds an `unsafe` action.
    fn workflow_action(&mut self, id: &str, raw: &Value) {
        let here = pointer("/actions", id);
        for key in raw.as_object().into_iter().flatten().map(|(k, _)| k) {
            if matches!(key.as_str(), "kind" | "workflow" | "effect") {
                continue;
            }
            let at = pointer(&here, key);
            if self.broken.within(&at) {
                continue;
            }
            self.broken.add(&at);
            self.push(
                Diagnostic::new("action.workflow-member", At::key(&at))
                    .arg("key", Arg::Key(at.clone()))
                    .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
            );
        }
        let at = pointer(&here, "workflow");
        let Some(name) = raw.get("workflow").and_then(Value::as_str) else {
            return;
        };
        if self.broken.touches(&at) {
            return;
        }
        let Some(target) = self.closure.resolve(name) else {
            let children: Vec<&str> = self.closure.children.keys().map(String::as_str).collect();
            let near = closest(name, children.iter().copied());
            let mut order: Vec<&str> = near.into_iter().collect();
            order.extend(children.iter().copied().filter(|c| Some(*c) != near));
            let fixes = order.iter().map(|c| {
                let applicability = if Some(*c) == near {
                    Applicability::NeedsReview
                } else {
                    Applicability::NeedsChoice
                };
                Fix::new(
                    applicability,
                    vec![Edit::Set {
                        at: at.clone(),
                        value: json!(c),
                    }],
                )
            });
            self.push(
                Diagnostic::new("action.unknown-workflow", At::value(&at))
                    .arg("name", Arg::Input(at.clone()))
                    .fixes(fixes.collect::<Vec<_>>()),
            );
            return;
        };
        let def = self.here.map(String::from);
        if self.closure.cycles.contains(&(def, id.to_string())) {
            self.push(
                Diagnostic::new("workflow.cycle", At::value(&at))
                    .arg("name", Arg::Input(at.clone())),
            );
            return;
        }
        let effect_at = pointer(&here, "effect");
        let effect = raw.get("effect").and_then(Value::as_str);
        let held = target.and_then(|child| self.closure.unsafe_in.get(&child));
        if let (Some((holder, held)), Some(effect), false) =
            (held, effect, self.broken.touches(&effect_at))
        {
            if effect != "unsafe" {
                self.push(
                    Diagnostic::new("action.effect-weaker-than-child", At::value(&effect_at))
                        .arg("effect", Arg::Input(effect_at.clone()))
                        .arg("name", Arg::Input(at.clone()))
                        .arg("holder", Arg::computed(holder.clone()))
                        .arg("held", Arg::computed(held.clone()))
                        .fix(Fix::review(vec![Edit::Set {
                            at: effect_at.clone(),
                            value: json!("unsafe"),
                        }])),
                );
            }
        }
    }

    /// A step whose action is a workflow action takes no `params`: a child gets only
    /// its input.
    fn params_for_child(&mut self, id: &str, entry: &Value) {
        let at = pointer(&pointer("/nodes", id), "params");
        if entry.get("params").is_none() || self.broken.touches(&at) {
            return;
        }
        let child = entry
            .get("action")
            .and_then(Value::as_str)
            .and_then(|a| self.value.pointer(&pointer("/actions", a)))
            .is_some_and(is_workflow_action);
        if !child {
            return;
        }
        self.broken.add(&at);
        self.push(
            Diagnostic::new("node.params-for-workflow", At::key(&at))
                .arg(
                    "name",
                    Arg::Input(pointer(&pointer("/nodes", id), "action")),
                )
                .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
        );
    }

    /// What only a child's folder can be wrong in: its graph's name is not its
    /// folder's, it has children of its own, or no workflow action runs it.
    fn child(&mut self, name: &str, graph: &Graph) {
        self.found.phase(Phase::Dot);
        let head = graph
            .name_spot
            .map_or_else(|| At::dot_line(graph.head_line), |spot| spot.at());
        if graph.name != name {
            let mut d = Diagnostic::new("workflow.child-name-mismatch", head.clone())
                .arg("folder", Arg::computed(name.to_string()));
            if let Some(spot) = graph.name_spot {
                d = d.fix(Fix::review(vec![
                    spot.replace(Value::String(name.to_string()).to_string())
                ]));
            }
            self.push(d);
        }
        let child = self.closure.children.get(name);
        if child.is_some_and(|c| c.nested) {
            self.push(
                Diagnostic::new("workflow.nested-workflows", At::dot_line(graph.head_line))
                    .arg("root", Arg::computed(self.closure.root.clone())),
            );
        }
        if self.closure.unused.contains(name) {
            self.push(
                Diagnostic::new("workflow.unused-child", At::dot_line(graph.head_line))
                    .arg("root", Arg::computed(self.closure.root.clone()))
                    .arg("folder", Arg::computed(name.to_string())),
            );
        }
    }

    /// The action against what the host offers (spec/host.md §2, The handshake). Its
    /// kind, and which kinds take `async`, are the settings schema's to check: every kind
    /// it allows, `spore` runs, and runs async where the schema allows `async`.
    fn capabilities(&mut self, id: &str, raw: &Value) {
        let Some(host) = self.machine.host.clone() else {
            return;
        };
        let here = pointer("/actions", id);
        let async_at = pointer(&here, "async");
        if self.broken.touches(&async_at) || self.broken.touches(&pointer(&here, "kind")) {
            return;
        }
        for shortfall in host.shortfalls(raw) {
            let diagnostic = match shortfall {
                Shortfall::Kind { .. }
                | Shortfall::NotAsync { .. }
                | Shortfall::ChannelGone { .. } => continue,
                Shortfall::Component { program } => {
                    let at = pointer(&pointer(&async_at, program), COMPONENT);
                    Diagnostic::new("action.component-unsupported", At::key(&at))
                        .arg("program", Arg::Computed(json!(program)))
                }
                Shortfall::NoChannel { offered, .. } => {
                    let at = pointer(&async_at, "channels");
                    Diagnostic::new("action.no-result-channel", At::value(&at))
                        .arg("channels", Arg::Input(at.clone()))
                        .arg("offered", Arg::Computed(json!(offered)))
                        .fix(Fix::review(vec![Edit::Remove { at: at.clone() }]))
                }
            };
            self.push(diagnostic);
        }
    }

    /// An async action's holder renews within `leaseMs`, so it must be shorter than the
    /// deadline, `timeoutMs` (spec/host.md §2, Steps outside the worker).
    fn lease(&mut self, id: &str, action: &Action) {
        let Some(spec) = &action.asynchronous else {
            return;
        };
        let at = pointer(&pointer(&pointer("/actions", id), "async"), "leaseMs");
        let millis = |text: &Option<String>| text.as_deref().map(str::parse::<u64>);
        let timeout = match millis(&spec.timeout_ms) {
            None => DEFAULT_TIMEOUT_MS,
            Some(Ok(timeout)) => timeout,
            Some(Err(_)) => return,
        };
        let Some(Ok(lease)) = millis(&spec.lease_ms) else {
            return;
        };
        if lease < timeout || self.broken.touches(&at) {
            return;
        }
        self.push(
            Diagnostic::new("action.lease-too-long", At::value(&at))
                .arg("lease", Arg::Input(at.clone()))
                .arg("timeout", Arg::Computed(json!(timeout.to_string())))
                .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
        );
    }

    /// The mappings among the items of an `argv` at `at`, an action's own: their paths
    /// start with one of `ACTION_ROOTS`. A string item is a word as it is.
    fn argv_mappings(&mut self, at: &str, argv: &[Value], id: &str) {
        for (i, item) in argv.iter().enumerate() {
            if item.is_object() {
                self.mapping(&pointer(at, &i.to_string()), item, None, id, &ACTION_ROOTS);
            }
        }
    }

    /// `argv[0]` holding a whole command line, or a program this machine lacks. A
    /// mapping in `argv[0]` names its program only at dispatch.
    fn program(&mut self, id: &str, argv: &[Value]) {
        let Some(Value::String(program)) = argv.first() else {
            return;
        };
        let at = pointer(&pointer(&pointer("/actions", id), "argv"), "0");
        let exists = |p: &str| Path::new(p).exists() || self.folder.join(p).exists();
        if program.trim().contains(char::is_whitespace) && !exists(program) {
            let mut words: Vec<Value> = program.split_whitespace().map(|w| json!(w)).collect();
            words.extend(argv[1..].iter().cloned());
            let applicability = if program.contains(SHELL) {
                Applicability::NeedsReview
            } else {
                Applicability::Safe
            };
            self.push(
                Diagnostic::new("command.argv-spaces", At::value(&at))
                    .arg("item", Arg::Input(at.clone()))
                    .fix(Fix::new(
                        applicability,
                        vec![Edit::Set {
                            at: parent(&at),
                            value: json!(words),
                        }],
                    )),
            );
            return;
        }
        if program.contains('/') || program.is_empty() {
            return;
        }
        let found = match &self.machine.programs {
            Programs::Unchecked => true,
            Programs::Known(list) => list.iter().any(|p| p == program),
            Programs::Path(path) => std::env::split_paths(path).any(|dir| {
                use std::os::unix::fs::PermissionsExt;
                std::fs::metadata(dir.join(program))
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            }),
        };
        if !found {
            self.push(
                Diagnostic::new("command.program-not-found", At::value(&at))
                    .arg("program", Arg::Input(at.clone())),
            );
        }
    }

    /// An async probe, watch or stop named `./<path>` is a file of the folder, bundled
    /// as the action's asset (spec/dot.md §4). A bare name is looked up when it runs.
    fn bundled_programs(&mut self, id: &str, action: &Value) {
        let Some(Value::Object(spec)) = action.get("async") else {
            return;
        };
        for program in ["probe", "watch", "stop"] {
            let argv0 = spec
                .get(program)
                .and_then(|p| p.get("command"))
                .and_then(|c| c.get("argv"))
                .and_then(|a| a.get(0));
            if let Some(Value::String(argv0)) = argv0 {
                if let Some(path) = argv0.strip_prefix("./") {
                    let at = format!("/actions/{}/async/{program}/command/argv/0", escape(id));
                    self.reference_path(
                        &at,
                        path,
                        EntryKind::Asset,
                        Some(Owner::Action(id.to_string())),
                    );
                }
            }
        }
    }

    /// A `component` action's step runner and its `./` program grants, files of the
    /// folder sealed as the action's assets; the runner checked as the host loads it
    /// (spec/host.md §3, `component`).
    fn runner(&mut self, id: &str, action: &Value) {
        if action.get("kind").and_then(Value::as_str) != Some("component") {
            return;
        }
        let here = pointer("/actions", id);
        let owner = || Some(Owner::Action(id.to_string()));
        if let Some(Value::Array(programs)) = action.pointer("/grants/programs") {
            for (i, program) in programs.iter().enumerate() {
                let at = format!("{here}/grants/programs/{i}");
                if let (Some(path), false) = (
                    program.as_str().and_then(|p| p.strip_prefix("./")),
                    self.broken.touches(&at),
                ) {
                    self.reference_path(&at, path, EntryKind::Asset, owner());
                }
            }
        }
        let at = pointer(&here, "module");
        if self.broken.touches(&at) {
            return;
        }
        let Some(file) = self.reference(&at, EntryKind::Asset, owner()) else {
            return;
        };
        let Ok(bytes) = std::fs::read(&file) else {
            return;
        };
        let diagnostic = match runner::check(&bytes) {
            Ok(()) => return,
            Err(runner::Problem::Invalid(reason)) => {
                Diagnostic::new("component.invalid", At::value(&at))
                    .arg("module", Arg::Input(at.clone()))
                    .arg("reason", Arg::Computed(json!(reason)))
            }
            Err(runner::Problem::Import(import)) => {
                Diagnostic::new("component.import-unsupported", At::value(&at))
                    .arg("module", Arg::Input(at.clone()))
                    .arg("import", Arg::Computed(json!(import)))
            }
        };
        self.push(diagnostic);
    }

    /// The workflow's `onIntervention` (spec/host.md §2, Telling a person): an action
    /// `actions` defines and the worker runs itself, and params that map the run.
    fn on_intervention(&mut self) {
        let here = pointer("", ON_INTERVENTION);
        if self.broken.within(&here) {
            return;
        }
        let Some(hook) = self.value.get(ON_INTERVENTION).cloned() else {
            return;
        };
        let action_at = pointer(&here, "action");
        let action = hook
            .get("action")
            .and_then(Value::as_str)
            .filter(|_| !self.broken.touches(&action_at));
        if let Some(action) = action {
            match self.value.pointer(&pointer("/actions", action)) {
                None => {
                    let fixes = self.action_fixes(action, &action_at);
                    self.push(
                        Diagnostic::new("on-intervention.unknown-action", At::value(&action_at))
                            .arg("name", Arg::Input(action_at.clone()))
                            .fixes(fixes),
                    );
                }
                Some(def) if def.get("kind").and_then(Value::as_str) == Some("external") => {
                    self.push(
                        Diagnostic::new("on-intervention.external-action", At::value(&action_at))
                            .arg("name", Arg::Input(action_at.clone())),
                    );
                }
                Some(def) if is_workflow_action(def) => {
                    self.push(
                        Diagnostic::new("on-intervention.workflow-action", At::value(&action_at))
                            .arg("name", Arg::Input(action_at.clone())),
                    );
                }
                Some(_) => {}
            }
        }
        let params_at = pointer(&here, "params");
        if let Some(params) = hook.get("params") {
            if !self.broken.touches(&params_at) {
                self.mapping(&params_at, params, None, "", &ON_INTERVENTION_ROOTS);
            }
        }
    }

    /// Fixes naming another action at `at` for an action `actions` lacks: the closest
    /// name first, to review, then every other one, to choose from.
    fn action_fixes(&self, action: &str, at: &str) -> Vec<Fix> {
        let actions = self.ids("actions");
        let near = closest(action, actions.iter().map(String::as_str));
        let mut order: Vec<&str> = near.into_iter().collect();
        order.extend(
            actions
                .iter()
                .map(String::as_str)
                .filter(|a| Some(*a) != near),
        );
        order
            .iter()
            .map(|a| {
                let applicability = if Some(*a) == near {
                    Applicability::NeedsReview
                } else {
                    Applicability::NeedsChoice
                };
                Fix::new(
                    applicability,
                    vec![Edit::Set {
                        at: at.to_string(),
                        value: json!(a),
                    }],
                )
            })
            .collect()
    }

    // ------------------------------------------------------------------
    // Steps
    // ------------------------------------------------------------------

    fn step(&mut self, graph: &Graph, id: &str) {
        if graph.unsure.contains(id) {
            return;
        }
        let node = &graph.nodes[id];
        let here = pointer("/nodes", id);
        let kind = node.kind;
        let (allowed, required): (&[&str], Option<&str>) = match kind {
            "activity" => (
                &[
                    "action",
                    "input",
                    "params",
                    "instructions",
                    "outputSchemas",
                    "loopLimits",
                ],
                Some("action"),
            ),
            "await-signal" => (
                &["signal", "instructions", "outputSchemas", "loopLimits"],
                Some("signal"),
            ),
            "complete" => (&["output"], None),
            "fail" => (&["error"], Some("error")),
            _ => (&[], None),
        };
        let entry = self.value.pointer(&here).cloned();
        let Some(entry) = entry else {
            if let (Some(field), false) = (required, self.misspelt.contains(id)) {
                let d = Diagnostic::new("node.missing-field", node.spot_at().of_step(id))
                    .arg("kind", Arg::computed(kind.to_string()))
                    .arg("field", Arg::computed(field.to_string()))
                    .fixes(self.guess_field(id, field));
                self.push(d);
            }
            self.routes(graph, id, None);
            return;
        };
        if self.broken.within(&here) || !entry.is_object() {
            return;
        }
        for key in entry.as_object().into_iter().flat_map(|m| m.keys()) {
            let at = pointer(&here, key);
            if self.broken.within(&at) || allowed.contains(&key.as_str()) {
                continue;
            }
            self.broken.add(&at);
            self.push(
                Diagnostic::new("node.field-not-allowed", At::key(&at))
                    .arg("key", Arg::Key(at.clone()))
                    .arg("kind", Arg::computed(kind.to_string()))
                    .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
            );
        }
        if let Some(field) = required {
            let step_fields = settings::fields("Step");
            let misspelt = entry
                .as_object()
                .into_iter()
                .flat_map(|m| m.keys())
                .any(|k| {
                    !step_fields.contains(k)
                        && closest(k, step_fields.iter().map(String::as_str)) == Some(field)
                });
            if entry.get(field).is_none()
                && !misspelt
                && !self.broken.touches(&pointer(&here, field))
            {
                self.push(
                    Diagnostic::new("node.missing-field", At::key(&here))
                        .arg("kind", Arg::computed(kind.to_string()))
                        .arg("field", Arg::computed(field.to_string()))
                        .fixes(self.guess_field(id, field)),
                );
            }
        }
        if let Some(instructions) = entry.get("instructions") {
            let at = pointer(&here, "instructions");
            if allowed.contains(&"instructions")
                && !self.broken.touches(&at)
                && instructions.is_string()
            {
                self.reference(
                    &at,
                    EntryKind::Instructions,
                    Some(Owner::Node(id.to_string())),
                );
            }
        }
        self.routes(graph, id, Some(&entry));
        if allowed.contains(&"outputSchemas") {
            self.output_schemas(graph, id, &entry);
        }
        self.linked_step(id, &entry);
        self.params_for_child(id, &entry);
        for field in ["input", "params"] {
            if let Some(value) = entry.get(field) {
                let at = pointer(&here, field);
                if allowed.contains(&field) && !self.broken.touches(&at) {
                    self.mapping(&at, value, Some(field), id, self.roots());
                }
            }
        }
        if let Some(output) = entry.get("output") {
            let at = pointer(&here, "output");
            if allowed.contains(&"output") && !self.broken.touches(&at) {
                self.mapping(&at, output, None, id, self.roots());
            }
        }
        if kind == "activity" {
            self.argv_paths(id, &entry);
        }
    }

    /// The `$get` paths into `input` and `params` in the `argv` of step `id`'s action,
    /// and of its probe's, watch's and stop's, against what the step's own mappings give
    /// (spec/host.md §3): a path that surely names nothing there fails the step each time
    /// it starts.
    fn argv_paths(&mut self, id: &str, entry: &Value) {
        let Some(action) = entry.get("action").and_then(Value::as_str) else {
            return;
        };
        let here = pointer("/nodes", id);
        let action_at = pointer("/actions", action);
        let Some(raw) = self.value.pointer(&action_at) else {
            return;
        };
        let mut argvs = Vec::new();
        if raw.get("kind").and_then(Value::as_str) == Some("command") {
            argvs.push(pointer(&action_at, "argv"));
        }
        for program in ["probe", "watch", "stop"] {
            argvs.push(format!("{action_at}/async/{program}/command/argv"));
        }
        let mut gets = Vec::new();
        for at in argvs {
            if let (false, Some(Value::Array(argv))) =
                (self.broken.touches(&at), self.value.pointer(&at))
            {
                for (i, item) in argv.iter().enumerate() {
                    evaluated_gets(&pointer(&at, &i.to_string()), item, &mut gets);
                }
            }
        }
        for (get_at, path) in gets {
            let Some(field) = path.first().and_then(Value::as_str) else {
                continue;
            };
            // An absent `input` gives `null`, absent `params` `{}` (host.md §3).
            let given = match (field, entry.get(field)) {
                ("input" | "params", Some(given)) => given.clone(),
                ("input", None) => Value::Null,
                ("params", None) => json!({}),
                _ => continue,
            };
            let well_formed = path[1..]
                .iter()
                .all(|s| s.is_string() || s.as_u64().is_some());
            if !well_formed || self.broken.touches(&pointer(&here, field)) {
                continue;
            }
            let Some(i) = names_nothing(&given, &path[1..]) else {
                continue;
            };
            let path_at = pointer(&get_at, GET);
            let mut d = Diagnostic::new(
                "mapping.missing-path",
                At::value(pointer(&path_at, &(i + 1).to_string())),
            )
            .arg("path", Arg::Input(path_at))
            .arg("root", Arg::computed(field))
            .arg("step", Arg::Key(here.clone()));
            // A key the step's input lacks is most likely the run's own.
            let plain = |m: &Map<String, Value>| !m.keys().any(|k| k.starts_with('$'));
            let open = entry
                .get("input")
                .is_none_or(|input| input.as_object().is_some_and(plain));
            if let (0, "input", true, Some(key)) = (i, field, open, path[1].as_str()) {
                d = d.fix(Fix::review(vec![Edit::Set {
                    at: pointer(&pointer(&here, "input"), key),
                    value: json!({ GET: ["input", key] }),
                }]));
            }
            self.push(d);
        }
    }

    /// Fixes giving a step the field its kind needs.
    fn guess_field(&self, id: &str, field: &str) -> Vec<Fix> {
        let here = pointer("/nodes", id);
        let set = |value: Value| Edit::Set {
            at: pointer(&here, field),
            value,
        };
        match field {
            "action" => {
                let actions = self.ids("actions");
                let mut order: Vec<&str> = actions
                    .iter()
                    .map(String::as_str)
                    .filter(|a| *a == id)
                    .collect();
                order.extend(actions.iter().map(String::as_str).filter(|a| *a != id));
                order
                    .into_iter()
                    .map(|a| Fix::choice(vec![set(json!(a))]))
                    .collect()
            }
            "signal" => vec![Fix::review(vec![set(json!(id))])],
            _ => {
                let code: String = id
                    .to_lowercase()
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '.' {
                            c
                        } else {
                            '-'
                        }
                    })
                    .collect();
                let code = if code.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                    code
                } else {
                    format!("x{code}")
                };
                vec![Fix::review(vec![set(json!({"code": code, "message": id}))])]
            }
        }
    }

    /// Arrows against outcomes (kernel.md W08, W09, W12): every outcome a step can end
    /// with has an arrow, every arrow is for an outcome it can end with.
    fn routes(&mut self, graph: &Graph, id: &str, entry: Option<&Value>) {
        let node = &graph.nodes[id];
        let here = pointer("/nodes", id);
        let arrows: Vec<&crate::dot::Edge> = graph.edges.iter().filter(|e| e.from == id).collect();
        let limits_at = pointer(&here, "loopLimits");
        let has_limits = entry.is_some_and(|e| e.get("loopLimits").is_some());
        let limits_ok = has_limits && !self.broken.touches(&limits_at);
        match node.kind {
            "activity" => {
                let action = entry.and_then(|e| e.get("action")).and_then(Value::as_str);
                let action_at = pointer(&here, "action");
                let Some(action) = action.filter(|_| !self.broken.touches(&action_at)) else {
                    return;
                };
                if self.value.pointer(&pointer("/actions", action)).is_none() {
                    let fixes = self.action_fixes(action, &action_at);
                    self.push(
                        Diagnostic::new("node.unknown-action", At::value(&action_at))
                            .arg("name", Arg::Input(action_at.clone()))
                            .fixes(fixes),
                    );
                    return;
                }
                let Some(declared) = self.outcomes(action) else {
                    return;
                };
                let explicit = self
                    .value
                    .pointer(&pointer(&pointer("/actions", action), "outcomes"))
                    .is_some();
                let child_at = pointer(&pointer("/actions", action), "workflow");
                let child = self
                    .value
                    .pointer(&pointer("/actions", action))
                    .is_some_and(is_workflow_action)
                    && !self.links.actions.contains_key(action);
                for outcome in &declared {
                    if arrows.iter().any(|e| &e.on == outcome) {
                        continue;
                    }
                    let fixes = self.arrow_fixes(graph, id, outcome);
                    if child {
                        self.push(
                            Diagnostic::new("dot.missing-child-arrow", node.spot_at().of_step(id))
                                .arg("outcome", Arg::computed(outcome.clone()))
                                .arg("child", Arg::Input(child_at.clone()))
                                .fixes(fixes),
                        );
                        continue;
                    }
                    let code = if explicit {
                        "dot.missing-outcome-arrow"
                    } else {
                        "dot.missing-arrow"
                    };
                    let mut d = Diagnostic::new(code, node.spot_at().of_step(id))
                        .arg("outcome", Arg::computed(outcome.clone()))
                        .arg("action", Arg::Input(action_at.clone()))
                        .fixes(fixes);
                    if explicit {
                        d = d.arg(
                            "outcomes",
                            Arg::Input(pointer(&pointer("/actions", action), "outcomes")),
                        );
                    }
                    self.push(d);
                }
                for e in &arrows {
                    if e.on == OUTCOME_EXHAUSTED {
                        if !has_limits {
                            self.push(Diagnostic::new(
                                "dot.exhausted-arrow",
                                e.spot.at().of_step(id),
                            ));
                        }
                    } else if !self.reserved(&e.on) && !declared.contains(&e.on) && child {
                        self.push(
                            Diagnostic::new("dot.unknown-child-outcome", e.spot.at().of_step(id))
                                .arg("outcome", Arg::computed(e.on.clone()))
                                .arg("child", Arg::Input(child_at.clone()))
                                .arg("declared", Arg::computed(declared.clone())),
                        );
                    } else if !self.reserved(&e.on) && !declared.contains(&e.on) {
                        let mut with = declared.clone();
                        with.push(e.on.clone());
                        self.push(
                            Diagnostic::new("dot.undeclared-outcome", e.spot.at().of_step(id))
                                .arg("outcome", Arg::computed(e.on.clone()))
                                .arg("action", Arg::Input(action_at.clone()))
                                .arg("declared", Arg::computed(declared.clone()))
                                .fix(Fix::review(vec![Edit::Set {
                                    at: pointer(&pointer("/actions", action), "outcomes"),
                                    value: json!(with),
                                }])),
                        );
                    }
                }
            }
            "await-signal" => {
                if arrows.is_empty() {
                    let fixes = self.arrow_fixes(graph, id, "received");
                    self.push(
                        Diagnostic::new("dot.no-arrows", node.spot_at().of_step(id)).fixes(fixes),
                    );
                }
                for e in &arrows {
                    if e.on == OUTCOME_EXHAUSTED && !has_limits {
                        self.push(Diagnostic::new(
                            "dot.exhausted-arrow",
                            e.spot.at().of_step(id),
                        ));
                    }
                }
            }
            _ => return,
        }
        if !limits_ok {
            return;
        }
        let Some(limits) = entry
            .and_then(|e| e.get("loopLimits"))
            .and_then(Value::as_object)
        else {
            return;
        };
        let routed: BTreeSet<&str> = arrows.iter().map(|e| e.on.as_str()).collect();
        let max_visits = self
            .value
            .pointer("/limits/maxVisitsPerNode")
            .and_then(Value::as_u64)
            .unwrap_or(16);
        for (outcome, limit) in limits {
            let at = pointer(&limits_at, outcome);
            if outcome == OUTCOME_EXHAUSTED {
                self.push(
                    Diagnostic::new("node.limit-on-exhausted", At::key(&at))
                        .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
                );
            } else if !routed.contains(outcome.as_str()) {
                let candidates = routed
                    .iter()
                    .copied()
                    .filter(|o| *o != OUTCOME_EXHAUSTED && !limits.contains_key(*o));
                let near = closest(outcome, candidates.clone());
                let mut order: Vec<&str> = near.into_iter().collect();
                order.extend(candidates.filter(|o| Some(*o) != near));
                let fixes = order.iter().map(|o| {
                    Fix::choice(vec![Edit::Rename {
                        at: at.clone(),
                        to: o.to_string(),
                    }])
                });
                self.push(
                    Diagnostic::new("node.limit-unknown-outcome", At::key(&at))
                        .arg("outcome", Arg::Key(at.clone()))
                        .fixes(fixes),
                );
            } else if limit.as_u64().is_some_and(|l| l + 1 > max_visits) {
                let highest = max_visits.saturating_sub(1).max(1);
                self.push(
                    Diagnostic::new("node.limit-too-high", At::value(&at))
                        .arg("limit", Arg::Input(at.clone()))
                        .arg("outcome", Arg::Key(at.clone()))
                        .arg("max", Arg::computed(max_visits))
                        .fix(
                            Fix::review(vec![Edit::Set {
                                at: at.clone(),
                                value: json!(highest),
                            }])
                            .arg("highest", Arg::computed(highest)),
                        ),
                );
            }
        }
        if !routed.contains(OUTCOME_EXHAUSTED) {
            let node = &graph.nodes[id];
            let fixes = self.arrow_fixes(graph, id, OUTCOME_EXHAUSTED);
            self.push(
                Diagnostic::new("dot.no-exhausted-arrow", node.spot_at().of_step(id)).fixes(fixes),
            );
        }
    }

    /// Fixes drawing the arrow for `outcome` from `id` to each end (complete first).
    fn arrow_fixes(&self, graph: &Graph, id: &str, outcome: &str) -> Vec<Fix> {
        graph
            .arrow_targets(id)
            .into_iter()
            .map(|(to, declare)| {
                let line = arrow_text(id, &to, outcome);
                let mut lines: Vec<String> = declare.into_iter().collect();
                lines.push(line.clone());
                Fix::choice(vec![graph.add_lines(self.dot, &lines)]).arg("arrow", Arg::Code(line))
            })
            .collect()
    }

    /// A step's `outputSchemas` (kernel.md W13, schema.md): keyed by outcomes the step
    /// ends with, each a schema in the subset, from the file when it names one.
    fn output_schemas(&mut self, graph: &Graph, id: &str, entry: &Value) {
        let here = pointer("/nodes", id);
        let at = pointer(&here, "outputSchemas");
        let Some(Value::Object(schemas)) = entry.get("outputSchemas") else {
            return;
        };
        if self.broken.within(&at) {
            return;
        }
        let produced: Option<Vec<String>> = match graph.nodes[id].kind {
            "activity" => entry
                .get("action")
                .and_then(Value::as_str)
                .filter(|a| self.value.pointer(&pointer("/actions", a)).is_some())
                .and_then(|a| self.outcomes(a)),
            _ => Some(
                graph
                    .edges
                    .iter()
                    .filter(|e| e.from == id)
                    .map(|e| e.on.clone())
                    .collect(),
            ),
        };
        let mut packaged = Map::new();
        let mut sound = true;
        for (outcome, schema) in schemas {
            let at = pointer(&at, outcome);
            if self.broken.touches(&at) {
                sound = false;
                continue;
            }
            if self.reserved(outcome) {
                self.push(
                    Diagnostic::new("node.schema-reserved-outcome", At::key(&at))
                        .arg("outcome", Arg::Key(at.clone()))
                        .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
                );
                sound = false;
                continue;
            }
            if let Some(produced) = &produced {
                if !produced.contains(outcome) {
                    let candidates = produced
                        .iter()
                        .map(String::as_str)
                        .filter(|o| !self.reserved(o) && !schemas.contains_key(*o));
                    let near = closest(outcome, candidates.clone());
                    let mut order: Vec<&str> = near.into_iter().collect();
                    order.extend(candidates.filter(|o| Some(*o) != near));
                    let fixes = order.iter().map(|o| {
                        Fix::choice(vec![Edit::Rename {
                            at: at.clone(),
                            to: o.to_string(),
                        }])
                    });
                    self.push(
                        Diagnostic::new("node.schema-unknown-outcome", At::key(&at))
                            .arg("outcome", Arg::Key(at.clone()))
                            .fixes(fixes),
                    );
                    sound = false;
                    continue;
                }
            }
            match self.load_schema(&at, schema, &STEP_SCHEMAS) {
                Some(schema) => {
                    packaged.insert(outcome.clone(), schema);
                }
                None => sound = false,
            }
        }
        if sound {
            self.schemas.insert(id.to_string(), packaged);
        }
    }

    /// A step that runs a linked action: for each outcome the signature gives a schema,
    /// the step's own must fit it, and without one the step takes the signature's. Its
    /// instructions may not sit where one of the action's files does.
    fn linked_step(&mut self, id: &str, entry: &Value) {
        let action = entry.get("action").and_then(Value::as_str);
        let Some(linked) = action.and_then(|a| self.links.actions.get(a)) else {
            return;
        };
        let here = pointer("/nodes", id);
        let instructions = entry.get("instructions").and_then(Value::as_str);
        if let Some(path) = instructions.and_then(normalize) {
            // At one path, or one where the other needs a folder.
            let clash = |file: &str| {
                let under =
                    |a: &str, b: &str| a.strip_prefix(b).is_some_and(|r| r.starts_with('/'));
                file == path || under(file, &path) || under(&path, file)
            };
            let assets = linked
                .shared
                .files
                .iter()
                .filter(|f| f.kind == EntryKind::Asset);
            if assets.map(|f| f.path.as_str()).any(clash) {
                let at = pointer(&here, "instructions");
                self.push(
                    Diagnostic::new("use.file-clash", At::value(&at))
                        .arg("path", Arg::Input(at.clone()))
                        .arg("name", Arg::Input(pointer(&here, "action"))),
                );
            }
        }
        let schemas_at = pointer(&here, "outputSchemas");
        if self.broken.touches(&schemas_at) {
            return;
        }
        let mut own = match (self.schemas.get(id), entry.get("outputSchemas")) {
            (Some(own), _) => own.clone(),
            // Its own have problems, already reported.
            (None, Some(_)) => return,
            (None, None) => Map::new(),
        };
        for (outcome, promised) in &linked.shared.schemas {
            let Some(written) = own.get(outcome) else {
                // A workflow's schema may nest deeper than a step's place allows; the host
                // holds its run to it all the same (spec/host.md §2, Child runs).
                let level = runspore_schema::ROOT_LEVEL + self.depth();
                if runspore_schema::check(promised, level).is_ok() {
                    own.insert(outcome.clone(), promised.clone());
                } else if !is_workflow_action(&linked.shared.action) {
                    let action_at = pointer(&here, "action");
                    self.push(
                        Diagnostic::new("use.schema-too-deep", At::value(&action_at))
                            .arg("name", Arg::Input(action_at.clone()))
                            .arg("outcome", Arg::computed(outcome.clone())),
                    );
                }
                continue;
            };
            let at = pointer(&schemas_at, outcome);
            let wider = match fits(written, promised) {
                Fit::Yes => continue,
                Fit::No { value, error } => {
                    format!("{value} fits it, and the action's refuses it: {error}")
                }
                Fit::Unknown => "spore cannot tell that it does".to_string(),
            };
            self.push(
                Diagnostic::new("use.schema-wider", At::key(&at))
                    .arg("outcome", Arg::Key(at.clone()))
                    .arg("reason", Arg::Code(wider)),
            );
        }
        if !own.is_empty() {
            self.schemas.insert(id.to_string(), own);
        }
    }

    /// The schemas of a shared action's signature, with `declared` its outcomes: the
    /// value checked is `action.json`, not settings.
    /// Returns them in package form.
    pub(crate) fn signature_schemas(&mut self, declared: &[&str]) -> SignatureSchemas {
        let mut packaged = SignatureSchemas::default();
        self.found.phase(Phase::Settings);
        for field in ["inputSchema", "paramsSchema"] {
            let at = pointer("/signature", field);
            if self.broken.touches(&at) {
                continue;
            }
            if let Some(schema) = self.value.pointer(&at).cloned() {
                let schema = self.load_schema(&at, &schema, &SIGNATURE_SCHEMAS);
                match field {
                    "inputSchema" => packaged.input = schema,
                    _ => packaged.params = schema,
                }
            }
        }
        let schemas = self.value.pointer("/signature/outputSchemas");
        for (outcome, schema) in schemas.and_then(Value::as_object).into_iter().flatten() {
            let at = pointer("/signature/outputSchemas", outcome);
            if self.broken.touches(&at) {
                continue;
            }
            if declared.contains(&outcome.as_str()) {
                if let Some(schema) = self.load_schema(&at, schema, &SIGNATURE_SCHEMAS) {
                    packaged.output.insert(outcome.clone(), schema);
                }
            } else {
                self.push(
                    Diagnostic::new("shared-action.unknown-outcome", At::key(&at))
                        .arg("outcome", Arg::Key(at.clone()))
                        .arg("declared", Arg::computed(declared.to_vec())),
                );
            }
        }
        packaged
    }

    /// The schema at `at` of an `outputSchemas`, inline or from the file it names,
    /// inlined and checked against the subset at its level in the package; `None`,
    /// with the problem reported in `codes`, when it is not one.
    fn load_schema(&mut self, at: &str, schema: &Value, codes: &SchemaCodes) -> Option<Value> {
        let authored = match schema {
            Value::Object(_) => schema.clone(),
            Value::String(_) => {
                let target = self.reference(at, EntryKind::Source, None)?;
                let parsed = std::fs::read(&target)
                    .ok()
                    .and_then(|bytes| runspore_types::canonical::parse(&bytes).ok());
                match parsed {
                    Some(v) => v,
                    None => {
                        self.push(
                            Diagnostic::new(codes.not_json, At::value(at))
                                .arg("path", Arg::Input(at.to_string()))
                                .arg("outcome", Arg::Key(at.to_string())),
                        );
                        return None;
                    }
                }
            }
            _ => return None,
        };
        let checked = runspore_schema::inline(&authored).and_then(|schema| {
            runspore_schema::check(&schema, codes.level + self.depth()).map(|()| schema)
        });
        match checked {
            Ok(schema) => Some(schema),
            Err(e) => {
                let inner = format!("{at}{}", e.path);
                let spot = if schema.is_object() && self.spans.get(&inner).is_some() {
                    At::key(&inner)
                } else {
                    At::value(at)
                };
                self.push(
                    Diagnostic::new(codes.outside, spot)
                        .arg("outcome", Arg::Key(at.to_string()))
                        .arg(
                            "keyword",
                            Arg::computed(runspore_schema::shown(&e.path).to_string()),
                        )
                        .arg("reason", Arg::Code(e.message.clone())),
                );
                None
            }
        }
    }

    /// The workflow's `outcomes` (kernel.md W16): a list like an action's.
    fn workflow_outcomes(&mut self) {
        let at = "/outcomes";
        let Some(written) = self.value.get("outcomes") else {
            return;
        };
        self.endings = None;
        if self.broken.touches(at) {
            return;
        }
        let Value::Array(list) = written else {
            return;
        };
        if self.outcome_list(&WORKFLOW_OUTCOMES, at, list) {
            self.endings = list.iter().map(|o| o.as_str().map(String::from)).collect();
        }
    }

    /// The workflow's `outputSchemas` (kernel.md W16): keyed by outcomes the run can
    /// end with, each a schema in the subset, from the file when it names one.
    fn ending_schemas(&mut self) {
        let at = "/outputSchemas";
        let Some(Value::Object(schemas)) = self.value.get("outputSchemas").cloned() else {
            return;
        };
        if self.broken.within(at) {
            return;
        }
        let mut packaged = Map::new();
        let mut sound = true;
        for (outcome, schema) in &schemas {
            let at = pointer(at, outcome);
            if self.broken.touches(&at) {
                sound = false;
                continue;
            }
            if let Some(declared) = &self.endings {
                if !declared.contains(outcome) {
                    let candidates = declared
                        .iter()
                        .map(String::as_str)
                        .filter(|o| !schemas.contains_key(*o));
                    let near = closest(outcome, candidates.clone());
                    let mut order: Vec<&str> = near.into_iter().collect();
                    order.extend(candidates.filter(|o| Some(*o) != near));
                    let fixes = order.iter().map(|o| {
                        Fix::choice(vec![Edit::Rename {
                            at: at.clone(),
                            to: o.to_string(),
                        }])
                    });
                    let fixes: Vec<Fix> = fixes.collect();
                    self.push(
                        Diagnostic::new("workflow.schema-unknown-outcome", At::key(&at))
                            .arg("outcome", Arg::Key(at.clone()))
                            .fixes(fixes),
                    );
                    sound = false;
                    continue;
                }
            }
            match self.load_schema(&at, schema, &ENDING_SCHEMAS) {
                Some(schema) => {
                    packaged.insert(outcome.clone(), schema);
                }
                None => sound = false,
            }
        }
        if sound {
            self.ending_schemas = Some(packaged);
        }
    }

    /// Each complete step ends with an outcome the workflow lists, and each outcome
    /// `outcomes` lists is some complete step's (kernel.md W16).
    fn endings(&mut self, graph: &Graph) {
        let Some(declared) = self.endings.clone() else {
            return;
        };
        let mut ended = BTreeSet::new();
        let mut undeclared = false;
        for id in &graph.order {
            let node = &graph.nodes[id];
            if node.kind != "complete" || graph.unsure.contains(id) {
                continue;
            }
            let outcome = node
                .outcome
                .as_ref()
                .map_or(OUTCOME_OK, |(o, _)| o.as_str());
            ended.insert(outcome.to_string());
            if declared.iter().any(|d| d == outcome) {
                continue;
            }
            let spot = match &node.outcome {
                Some((_, spot)) => spot.at(),
                None => node.spot_at(),
            };
            undeclared = true;
            let mut d = Diagnostic::new("workflow.undeclared-outcome", spot.of_step(id))
                .arg("outcome", Arg::computed(outcome.to_string()))
                .arg("declared", Arg::computed(declared.clone()));
            if let Some((_, spot)) = &node.outcome {
                let near = closest(outcome, declared.iter().map(String::as_str));
                let mut order: Vec<&str> = near.into_iter().collect();
                order.extend(
                    declared
                        .iter()
                        .map(String::as_str)
                        .filter(|o| Some(*o) != near),
                );
                d = d.fixes(order.iter().map(|o| {
                    Fix::choice(vec![spot.replace(Value::String(o.to_string()).to_string())])
                }));
            }
            self.push(d);
        }
        // Only a written list must be reached: without one, a workflow may end at fail
        // steps alone. A step whose kind is unsure may be a complete step, and one
        // ending with an outcome the list lacks is likely the one it misses.
        if self.value.get("outcomes").is_none() || !graph.unsure.is_empty() || undeclared {
            return;
        }
        for (i, outcome) in declared.iter().enumerate() {
            if ended.contains(outcome) {
                continue;
            }
            let at = pointer("/outcomes", &i.to_string());
            self.push(
                Diagnostic::new("workflow.unended-outcome", At::value(&at))
                    .arg("outcome", Arg::Input(at.clone()))
                    .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
            );
        }
    }

    /// The workflow's `inputSchema` (schema.md §4): a schema in the subset at its place
    /// in the package, from the file when it names one, with a root of
    /// `"type": "object"`.
    fn input_schema(&mut self) {
        let at = "/inputSchema";
        let Some(schema) = self.value.get("inputSchema") else {
            return;
        };
        if self.broken.touches(at) {
            return;
        }
        let authored = match schema {
            Value::Object(_) => schema.clone(),
            Value::String(_) => {
                let Some(target) = self.reference(at, EntryKind::Source, None) else {
                    return;
                };
                let parsed = std::fs::read(&target)
                    .ok()
                    .and_then(|bytes| runspore_types::canonical::parse(&bytes).ok());
                match parsed {
                    Some(v) => v,
                    None => {
                        self.push(
                            Diagnostic::new("schema.input-file-not-json", At::value(at))
                                .arg("path", Arg::Input(at.to_string())),
                        );
                        return;
                    }
                }
            }
            _ => return,
        };
        let checked = runspore_schema::inline(&authored).and_then(|schema| {
            runspore_schema::check(&schema, runspore_schema::INPUT_LEVEL + self.depth())
                .map(|()| schema)
        });
        let checked = match checked {
            Ok(schema) => schema,
            Err(e) => {
                let inner = format!("{at}{}", e.path);
                let spot = if schema.is_object() && self.spans.get(&inner).is_some() {
                    At::key(&inner)
                } else {
                    At::value(at)
                };
                self.push(
                    Diagnostic::new("schema.input-outside-subset", spot)
                        .arg(
                            "keyword",
                            Arg::computed(runspore_schema::shown(&e.path).to_string()),
                        )
                        .arg("reason", Arg::Code(e.message.clone())),
                );
                return;
            }
        };
        if checked.get("type") != Some(&json!("object")) {
            // Inline, the fix sets the root's type; a schema file is the author's to edit.
            let typed = pointer(at, "type");
            let d = match schema {
                Value::Object(written) => {
                    let spot = match written.contains_key("type") {
                        true => At::value(&typed),
                        false => At::key(at),
                    };
                    Diagnostic::new("schema.input-not-object", spot).fix(Fix::review(vec![
                        Edit::Set {
                            at: typed,
                            value: json!("object"),
                        },
                    ]))
                }
                _ => Diagnostic::new("schema.input-not-object", At::value(at)),
            };
            self.push(d);
            return;
        }
        self.input_schema = Some(checked);
    }

    /// Await-signal steps that wait for one signal declare equal schemas (W13).
    fn signal_schemas(&mut self, graph: &Graph) {
        let mut first: BTreeMap<String, String> = BTreeMap::new();
        for id in graph.nodes.keys() {
            if graph.nodes[id].kind != "await-signal" {
                continue;
            }
            let here = pointer("/nodes", id);
            let Some(signal) = self
                .value
                .pointer(&pointer(&here, "signal"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let Some(other) = first.get(signal).cloned() else {
                first.insert(signal.to_string(), id.clone());
                continue;
            };
            // A step with no outputSchemas has none for any outcome; one whose schemas
            // have a problem already reported is not compared.
            let schemas_of = |step: &str| {
                let written = self
                    .value
                    .pointer(&pointer(&pointer("/nodes", step), "outputSchemas"))
                    .is_some();
                match written {
                    false => Some(Map::new()),
                    true => self.schemas.get(step).cloned(),
                }
            };
            let (Some(mine), Some(theirs)) = (schemas_of(id), schemas_of(&other)) else {
                continue;
            };
            let routes = |n: &str| -> BTreeSet<&str> {
                graph
                    .edges
                    .iter()
                    .filter(|e| e.from == n)
                    .map(|e| e.on.as_str())
                    .collect()
            };
            let shared: Vec<String> = routes(id)
                .intersection(&routes(&other))
                .map(|s| s.to_string())
                .collect();
            for outcome in shared {
                if mine.get(&outcome) == theirs.get(&outcome) {
                    continue;
                }
                let at = match mine.get(&outcome) {
                    Some(_) => pointer(&pointer(&here, "outputSchemas"), &outcome),
                    None => pointer(&here, "signal"),
                };
                self.push(
                    Diagnostic::new("node.signal-schemas-differ", At::key(&at))
                        .arg("other", Arg::computed(other.clone()))
                        .arg("signal", Arg::Input(pointer(&here, "signal")))
                        .arg("outcome", Arg::computed(outcome.clone())),
                );
            }
        }
    }

    /// Mappings (kernel.md §4, W10) whose paths start with one of `roots`, and in a
    /// step's input or params (`field`) the `$outputSchemas` and `$resultSchema`
    /// markers.
    fn mapping(&mut self, at: &str, value: &Value, field: Option<&str>, id: &str, roots: &[&str]) {
        let marker = match value {
            Value::Object(map) => MARKERS.into_iter().find(|m| map.contains_key(*m)),
            _ => None,
        };
        match value {
            Value::Object(map) if field.is_some() && marker.is_some() => {
                let (Some(field), Some(marker)) = (field, marker) else {
                    return;
                };
                let key = pointer(at, marker);
                let marker_args = |d: Diagnostic| {
                    d.arg("marker", Arg::Key(key.clone()))
                        .arg("field", Arg::computed(field.to_string()))
                };
                if map.len() != 1 || map[marker] != json!({}) {
                    self.push(
                        marker_args(Diagnostic::new("input.marker-shape", At::key(&key))).fix(
                            Fix::safe(vec![Edit::Set {
                                at: at.to_string(),
                                value: json!({ marker: {} }),
                            }]),
                        ),
                    );
                } else if !self.has_schemas(id) {
                    self.push(marker_args(Diagnostic::new(
                        "input.marker-no-schemas",
                        At::key(&key),
                    )));
                } else if let Some(copy) = self.copy(marker, id) {
                    // The copy takes the marker's place: its level, plus the copy's own.
                    let level = crate::diagnostic::steps(at).len() + 1;
                    let depth = level + runspore_schema::nesting(&copy);
                    if depth > runspore_types::canonical::MAX_DEPTH {
                        self.push(
                            marker_args(Diagnostic::new("input.marker-too-deep", At::key(&key)))
                                .arg("depth", Arg::computed(depth)),
                        );
                    }
                }
            }
            Value::Object(map) if map.contains_key(GET) => {
                for key in map.keys().filter(|k| *k != GET && *k != DEFAULT) {
                    let k = pointer(at, key);
                    self.push(
                        Diagnostic::new("mapping.get-extra-key", At::key(&k))
                            .arg("key", Arg::Key(k.clone()))
                            .fix(Fix::review(vec![Edit::Remove { at: k.clone() }])),
                    );
                }
                let path_at = pointer(at, GET);
                match &map[GET] {
                    Value::Array(path) if !path.is_empty() => {
                        let first = pointer(&path_at, "0");
                        match path[0].as_str() {
                            Some(root) if roots.contains(&root) => {}
                            other => {
                                let near = other.and_then(|r| closest(r, roots.iter().copied()));
                                let mut d = Diagnostic::new("mapping.path-root", At::value(&first))
                                    .arg("root", Arg::Input(first.clone()))
                                    .arg("roots", Arg::computed(roots.to_vec()));
                                if let Some(near) = near {
                                    d = d.fix(Fix::review(vec![Edit::Set {
                                        at: first.clone(),
                                        value: json!(near),
                                    }]));
                                }
                                self.push(d);
                            }
                        }
                        for (i, step) in path.iter().enumerate().skip(1) {
                            let ok = match step {
                                Value::String(_) => true,
                                Value::Number(n) => n.is_u64(),
                                _ => false,
                            };
                            if !ok {
                                let s = pointer(&path_at, &i.to_string());
                                self.push(
                                    Diagnostic::new("mapping.path-step", At::value(&s))
                                        .arg("value", Arg::Input(s.clone())),
                                );
                            }
                        }
                    }
                    _ => self.push(
                        Diagnostic::new("mapping.path-not-list", At::value(&path_at))
                            .arg("path", Arg::Input(path_at.clone()))
                            .arg("roots", Arg::computed(roots.to_vec())),
                    ),
                }
            }
            Value::Object(map) if map.contains_key(LITERAL) => {
                for key in map.keys().filter(|k| *k != LITERAL) {
                    let k = pointer(at, key);
                    self.push(
                        Diagnostic::new("mapping.literal-extra-key", At::key(&k))
                            .arg("key", Arg::Key(k.clone()))
                            .fix(Fix::review(vec![Edit::Remove { at: k.clone() }])),
                    );
                }
            }
            Value::Object(map) if map.keys().any(|k| operator(k).is_some()) => {
                let Some((name, operand)) = map.iter().find(|(k, _)| operator(k).is_some()) else {
                    return;
                };
                let op = pointer(at, name);
                for key in map.keys().filter(|k| *k != name) {
                    let k = pointer(at, key);
                    self.push(
                        Diagnostic::new("mapping.operator-extra-key", At::key(&k))
                            .arg("key", Arg::Key(k.clone()))
                            .arg("operator", Arg::Key(op.clone()))
                            .fix(Fix::review(vec![Edit::Remove { at: k.clone() }])),
                    );
                }
                let Some((_, count, shape)) = operator(name) else {
                    return;
                };
                let Some((count, exact)) = count else {
                    self.mapping(&op, operand, field, id, roots);
                    return;
                };
                match operand {
                    Value::Array(items)
                        if items.len() == count || (!exact && items.len() > count) =>
                    {
                        for (i, item) in items.iter().enumerate() {
                            self.mapping(&pointer(&op, &i.to_string()), item, field, id, roots);
                        }
                    }
                    _ => self.push(
                        Diagnostic::new("mapping.operator-shape", At::value(&op))
                            .arg("operator", Arg::Key(op.clone()))
                            .arg("operands", Arg::Input(op.clone()))
                            .arg("shape", Arg::Code(shape.to_string())),
                    ),
                }
            }
            Value::Object(map) => {
                for (key, member) in map {
                    let k = pointer(at, key);
                    if key.starts_with('$') {
                        let operators = [GET, LITERAL]
                            .into_iter()
                            .chain(OPERATORS.iter().map(|(name, ..)| *name))
                            .chain(MARKERS.into_iter().filter(|_| field.is_some()));
                        let mut d = Diagnostic::new("mapping.unknown-operator", At::key(&k))
                            .arg("key", Arg::Key(k.clone()));
                        if let Some(near) = closest(key, operators) {
                            d = d.fix(Fix::review(vec![Edit::Rename {
                                at: k.clone(),
                                to: near.to_string(),
                            }]));
                        }
                        self.push(d);
                    } else {
                        self.mapping(&k, member, field, id, roots);
                    }
                }
            }
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.mapping(&pointer(at, &i.to_string()), item, field, id, roots);
                }
            }
            _ => {}
        }
    }

    /// What a marker on step `id` is replaced with: a copy of its schemas, or the
    /// schema of a result-mode answer built from them.
    fn copy(&self, marker: &str, id: &str) -> Option<Value> {
        let schemas = self.schemas.get(id)?;
        if marker == MARKER {
            return Some(Value::Object(schemas.clone()));
        }
        let outcomes = self
            .value
            .pointer(&pointer(&pointer("/nodes", id), "action"))
            .and_then(Value::as_str)
            .and_then(|action| self.outcomes(action))
            .unwrap_or_else(|| schemas.keys().cloned().collect());
        Some(result_schema(&outcomes, schemas))
    }

    fn has_schemas(&self, id: &str) -> bool {
        // A linked action's are the step's too.
        if self.schemas.get(id).is_some_and(|s| !s.is_empty()) {
            return true;
        }
        self.value
            .pointer(&pointer(&pointer("/nodes", id), "outputSchemas"))
            .is_some_and(|s| s.as_object().is_some_and(|m| !m.is_empty()))
    }

    // ------------------------------------------------------------------
    // The whole graph
    // ------------------------------------------------------------------

    /// Kernel rules W14 and W15: every step is reached from the first, and every step
    /// reaches an end. A step that is not reached is reported once, as not reached.
    fn reachability(&mut self, graph: &Graph) {
        let Some((start, _)) = &graph.start else {
            return;
        };
        let targets = |id: &str| -> Vec<&str> {
            graph
                .edges
                .iter()
                .filter(|e| e.from == id)
                .map(|e| e.to.as_str())
                .collect()
        };
        let mut reached = BTreeSet::from([start.as_str()]);
        let mut frontier = vec![start.as_str()];
        while let Some(id) = frontier.pop() {
            for t in targets(id) {
                if reached.insert(t) {
                    frontier.push(t);
                }
            }
        }
        for id in &graph.order {
            if !reached.contains(id.as_str()) {
                self.push(
                    Diagnostic::new("dot.unreachable", graph.nodes[id].spot_at().of_step(id))
                        .arg("start", Arg::computed(start.clone())),
                );
            }
        }
        let mut ending: BTreeSet<&str> = graph
            .nodes
            .iter()
            .filter(|(_, n)| matches!(n.kind, "complete" | "fail" | "drop"))
            .map(|(id, _)| id.as_str())
            .collect();
        loop {
            let before = ending.len();
            for e in &graph.edges {
                if ending.contains(e.to.as_str()) {
                    ending.insert(e.from.as_str());
                }
            }
            if ending.len() == before {
                break;
            }
        }
        for id in &graph.order {
            if reached.contains(id.as_str()) && !ending.contains(id.as_str()) {
                self.push(Diagnostic::new(
                    "dot.no-way-out",
                    graph.nodes[id].spot_at().of_step(id),
                ));
            }
        }
    }

    // ------------------------------------------------------------------
    // File references
    // ------------------------------------------------------------------

    fn reference(&mut self, at: &str, kind: EntryKind, owner: Option<Owner>) -> Option<PathBuf> {
        let reference = self.value.pointer(at)?.as_str()?.to_string();
        self.reference_path(at, &reference, kind, owner)
    }

    /// A file reference: a relative path to a regular file that stays inside the folder
    /// once `..` and symbolic links are resolved (spec/dot.md §4). The file joins the
    /// artifact as an entry of `kind` with `owner`.
    fn reference_path(
        &mut self,
        at: &str,
        reference: &str,
        kind: EntryKind,
        owner: Option<Owner>,
    ) -> Option<PathBuf> {
        let refuse = |code: &'static str| {
            Diagnostic::new(code, At::value(at)).arg("path", Arg::Input(at.to_string()))
        };
        if reference.is_empty() {
            self.push(refuse("file.missing"));
            return None;
        }
        if Path::new(reference).is_absolute() {
            let inside = std::fs::canonicalize(self.folder).ok().and_then(|f| {
                Path::new(reference)
                    .strip_prefix(f)
                    .ok()
                    .map(Path::to_path_buf)
            });
            let mut d = refuse("file.absolute");
            if let Some(relative) = inside.and_then(|p| p.to_str().map(String::from)) {
                d = d.fix(Fix::safe(vec![self.set_reference(at, &relative)]));
            }
            self.push(d);
            return None;
        }
        if reference.contains('\\') {
            let fixed = reference.replace('\\', "/");
            let d = refuse("file.backslash").fix(Fix::safe(vec![self.set_reference(at, &fixed)]));
            self.push(d);
            return None;
        }
        let Some(entry_path) = normalize(reference) else {
            self.push(refuse("file.outside"));
            return None;
        };
        if entry_path == DOT_FILE || entry_path == SETTINGS_FILE {
            self.push(refuse("file.fixed-name"));
            return None;
        }
        if entry_path.starts_with(artifact::LINKED) {
            self.push(refuse("file.linked-folder"));
            return None;
        }
        // A child's folder is the child's: the root's own files live outside it.
        if self.here.is_none() {
            let child = self.closure.children.keys().find(|c| {
                entry_path.starts_with(&format!("{}/{c}/", crate::closure::WORKFLOWS_DIR))
            });
            if let Some(child) = child.cloned() {
                self.push(refuse("file.in-child-folder").arg("child", Arg::computed(child)));
                return None;
            }
        }
        let folder = std::fs::canonicalize(self.folder).ok()?;
        let target = std::fs::canonicalize(self.folder.join(reference));
        // An unpacked spore has no folder that only `..` leads back out of, and no links,
        // so there the path by name is the same file.
        let target = match self.machine.unpacked {
            true => target.or_else(|_| std::fs::canonicalize(self.folder.join(&entry_path))),
            false => target,
        };
        let Ok(target) = target else {
            let mut d = refuse("file.missing");
            let present = folder_files(&folder);
            if let Some(near) = closest(&entry_path, present.iter().map(String::as_str)) {
                d = d.fix(Fix::review(vec![self.set_reference(at, near)]));
            }
            self.push(d);
            return None;
        };
        if !target.starts_with(&folder) {
            self.push(refuse("file.outside"));
            return None;
        }
        if !target.is_file() {
            self.push(refuse("file.not-a-file"));
            return None;
        }
        let key = (entry_path, owner);
        let mut files = self.files.borrow_mut();
        if !files.contains_key(&key) {
            let bytes = std::fs::read(&target).ok()?;
            files.insert(
                key.clone(),
                File {
                    path: key.0.clone(),
                    kind,
                    owner: key.1.clone(),
                    executable: crate::executable(&target),
                    bytes,
                    step_path: None,
                    origin: self.folder.join(&key.0),
                    foreign: false,
                },
            );
        }
        Some(target)
    }

    fn set_reference(&self, at: &str, path: &str) -> Edit {
        let program = at.contains("/async/") || at.contains("/grants/programs/");
        let value = if program && !path.starts_with("./") {
            format!("./{path}")
        } else {
            path.to_string()
        };
        Edit::Set {
            at: at.to_string(),
            value: json!(value),
        }
    }

    // ------------------------------------------------------------------
    // Splits and gathers (0.3)
    // ------------------------------------------------------------------

    /// Splits and gathers (spec/dot.md §3, Splits; kernel.md §2, Splits and gathers).
    /// Each split's gather is found from the shape of the graph. The `optional=true`
    /// arrows from a branch into its gather name the branch in the gather's
    /// `optional`, and every arrow from one branch must agree. Then each rule of the
    /// kernel's P2–P15 is checked and worded for the author.
    fn parallel(&mut self, graph: &Graph) {
        let Some((workflow, _)) = self.workflow(graph) else {
            return;
        };
        let splits = match parallel::find(&workflow) {
            Ok(splits) => splits,
            Err(broken) => {
                for violation in &broken {
                    self.violation(graph, &[], violation);
                }
                return;
            }
        };
        let mut sound = true;
        for split in &splits {
            let mut optional = Vec::new();
            for branch in &split.targets {
                let region = &split.regions[branch];
                let into: Vec<&crate::dot::Edge> = graph
                    .edges
                    .iter()
                    .filter(|e| region.contains(&e.from) && e.to == split.gather)
                    .collect();
                let marked = into.iter().filter(|e| e.optional.is_some()).count();
                if marked == 0 {
                    continue;
                }
                if marked == into.len() {
                    optional.push(branch.clone());
                    continue;
                }
                sound = false;
                if let Some(plain) = into.iter().find(|e| e.optional.is_none()) {
                    self.push(
                        Diagnostic::new(
                            "dot.optional-disagrees",
                            plain.spot.at().of_step(&split.gather),
                        )
                        .arg("branch", Arg::computed(branch.clone()))
                        .arg(
                            "arrow",
                            Arg::Code(arrow_text(&plain.from, &plain.to, &plain.on)),
                        ),
                    );
                }
            }
            if !optional.is_empty() {
                self.optional.insert(split.gather.clone(), optional);
            }
        }
        for e in &graph.edges {
            let Some(spot) = e.optional else { continue };
            let into_gather = splits
                .iter()
                .any(|s| s.gather == e.to && s.region_of(&e.from).is_some());
            if !into_gather {
                sound = false;
                self.push(
                    Diagnostic::new("dot.not-a-gather", spot.at().of_step(&e.to))
                        .arg("attribute", Arg::Code("optional".to_string())),
                );
            }
        }
        if !sound {
            return;
        }
        let Some((workflow, policies)) = self.workflow(graph) else {
            return;
        };
        match parallel::find(&workflow) {
            Ok(splits) => {
                for violation in parallel::check(&workflow, &splits, &policies) {
                    self.violation(graph, &splits, &violation);
                }
            }
            Err(broken) => {
                for violation in &broken {
                    self.violation(graph, &[], violation);
                }
            }
        }
    }

    /// The package as the kernel reads it, with each action's policy; `None` when the
    /// package does not decode, which an earlier check has reported.
    fn workflow(&self, graph: &Graph) -> Option<(Workflow, BTreeMap<String, ActionPolicy>)> {
        let package = self.package(graph);
        let workflow = Workflow::deserialize(&package).ok()?;
        let policies = package
            .get("actions")?
            .as_object()?
            .iter()
            .filter_map(|(id, action)| {
                ActionPolicy::deserialize(action)
                    .ok()
                    .map(|policy| (id.clone(), policy))
            })
            .collect();
        Some((workflow, policies))
    }

    /// One rule of the kernel's P2–P15, worded with its place in `workflow.dot`.
    fn violation(&mut self, graph: &Graph, splits: &[Split], broken: &Violation) {
        use Violation as V;
        let node_at = |id: &str| graph.nodes[id].spot_at().of_step(id);
        let edge = |from: &str, to: &str| graph.edges.iter().find(|e| e.from == from && e.to == to);
        let edge_at = |from: &str, to: &str| {
            edge(from, to).map_or_else(|| node_at(from), |e| e.spot.at().of_step(from))
        };
        let arrow = |from: &str, to: &str| {
            let on = edge(from, to).map_or(OUTCOME_OK, |e| e.on.as_str());
            Arg::Code(arrow_text(from, to, on))
        };
        // The arrows of a split, drawn as one group: where the split is.
        let split_at = |node: &str, outcome: &str| {
            graph
                .edges
                .iter()
                .find(|e| e.from == node && e.on == outcome && e.split.is_some())
                .map_or_else(|| node_at(node), |e| e.spot.at().of_step(node))
        };
        let branches = |node: &str, outcome: &str| {
            let mut targets: Vec<String> = graph
                .edges
                .iter()
                .filter(|e| e.from == node && e.on == outcome)
                .map(|e| e.to.clone())
                .collect();
            targets.sort();
            targets.dedup();
            Arg::computed(targets)
        };
        let member_at = |id: &str, member: &str| {
            let node = &graph.nodes[id];
            let spot = match member {
                "need" => node.need.as_ref().map(|(_, s)| *s),
                "losers" => node.losers.as_ref().map(|(_, s)| *s),
                _ => None,
            };
            spot.map_or_else(|| node_at(id), |s| s.at().of_step(id))
        };
        let d = match broken {
            // The build writes route arrays and `optional` itself.
            V::ShortArray { .. }
            | V::UnknownTargets { .. }
            | V::UnorderedArray { .. }
            | V::BadOptional { .. }
            | V::BadLosers { .. }
            | V::OptionalNotBranch { .. } => return,
            V::BadNeed { gather, count } => {
                let need = graph.nodes[gather]
                    .need
                    .as_ref()
                    .map_or_else(String::new, |(v, _)| v.clone());
                let spot = graph.nodes[gather].need.as_ref().map(|(_, s)| *s);
                let mut d = Diagnostic::new("dot.need-too-high", member_at(gather, "need"))
                    .arg("need", Arg::computed(need))
                    .arg("count", Arg::computed(*count));
                if let Some(spot) = spot {
                    d = d.fix(Fix::review(vec![spot.replace("\"all\"")]));
                }
                d
            }
            V::NoGather { node, outcome }
            | V::TargetIsGather { node, outcome, .. }
            | V::NoPathToGather { node, outcome, .. }
            | V::SharedNode { node, outcome, .. } => {
                Diagnostic::new("dot.branches-never-meet", split_at(node, outcome))
                    .arg("branches", branches(node, outcome))
            }
            // A complete node in a branch has no way out by these rules, and is
            // reported as what it is.
            V::NoWayOut { node, .. } if graph.nodes[node].kind == "complete" => return,
            V::NoWayOut { node, .. } => Diagnostic::new("dot.no-way-out", node_at(node)),
            V::RouteLeavesRegion {
                from, to, branch, ..
            }
            | V::RouteIntoRegion { from, to, branch } => {
                Diagnostic::new("dot.arrow-crosses-branch", edge_at(from, to))
                    .arg("arrow", arrow(from, to))
                    .arg("branch", Arg::computed(branch.clone()))
            }
            // An arrow into the gather of another split that shares it is that
            // split's problem: one meeting step for two splits.
            V::RouteIntoGather { from, gather, .. }
                if splits
                    .iter()
                    .any(|s| s.gather == *gather && s.region_of(from).is_some()) =>
            {
                return
            }
            V::RouteIntoGather {
                from,
                gather,
                split,
            } => Diagnostic::new("dot.arrow-into-gather", edge_at(from, gather))
                .arg("arrow", arrow(from, gather))
                .arg("gather", Arg::computed(gather.clone()))
                .arg("split", Arg::computed(split.clone())),
            V::CompleteInRegion { node, branch } => {
                Diagnostic::new("dot.complete-in-branch", node_at(node))
                    .arg("branch", Arg::computed(branch.clone()))
            }
            V::ReadsOtherRegion { node, other } => {
                Diagnostic::new("mapping.other-branch", At::key(pointer("/nodes", node)))
                    .arg("other", Arg::computed(other.clone()))
            }
            V::StartInRegion { start, .. } | V::StartIsGather { start } => {
                let at = graph
                    .start
                    .as_ref()
                    .map_or_else(|| node_at(start), |(_, spot)| spot.at());
                Diagnostic::new("dot.start-in-branch", at)
                    .arg("start", Arg::computed(start.clone()))
            }
            V::UnmetCannotMiss { gather: node } | V::UnmetNotGather { node } => {
                let at = graph
                    .edges
                    .iter()
                    .find(|e| e.from == *node && e.on == OUTCOME_UNMET)
                    .map_or_else(|| node_at(node), |e| e.spot.at().of_step(node));
                Diagnostic::new("dot.unmet-arrow", at)
            }
            V::TerminalCanMiss { gather } => Diagnostic::new("dot.end-can-miss", node_at(gather)),
            V::NoUnmetRoute { gather } => Diagnostic::new("dot.gather-can-miss", node_at(gather))
                .fixes(self.arrow_fixes(graph, gather, OUTCOME_UNMET)),
            V::OptionalBelowAll { gather } => {
                let need = graph.nodes[gather]
                    .need
                    .as_ref()
                    .map_or_else(String::new, |(v, _)| v.clone());
                Diagnostic::new("dot.optional-with-need", member_at(gather, "need"))
                    .arg("need", Arg::computed(need))
            }
            V::AllOptional { gather } => Diagnostic::new("dot.all-optional", node_at(gather)),
            V::SharedSignal {
                signal, waiters, ..
            } => Diagnostic::new("dot.shared-signal", node_at(&waiters.1))
                .arg("other", Arg::computed(waiters.0.clone()))
                .arg("signal", Arg::computed(signal.clone())),
            V::StopsUnsafe {
                gather,
                node,
                action,
            } => {
                let line = format!("{} [losers=\"wait\"];", crate::dot::id_text(gather));
                Diagnostic::new("dot.losers-stop-unsafe", node_at(gather))
                    .arg("other", Arg::computed(node.clone()))
                    .arg("action_name", Arg::computed(action.clone()))
                    .fix(
                        Fix::review(vec![graph.add_lines(self.dot, std::slice::from_ref(&line))])
                            .arg("line", Arg::Code(line)),
                    )
            }
            V::TwoSplits { gather, splits } => {
                Diagnostic::new("dot.two-splits-one-gather", node_at(gather))
                    .arg("splits", Arg::computed(splits.clone()))
            }
            // A nested split whose gather or branches leave the branch that holds it:
            // its branches do not meet where they should.
            V::NestedGatherOutside { node, .. } | V::NestedRegionOutside { split: node, .. } => {
                let outcome = splits
                    .iter()
                    .find(|s| s.node_id == *node)
                    .map_or(OUTCOME_OK, |s| s.outcome.as_str());
                Diagnostic::new("dot.branches-never-meet", split_at(node, outcome))
                    .arg("branches", branches(node, outcome))
            }
            V::MemberNotGather { node, member } => {
                Diagnostic::new("dot.not-a-gather", member_at(node, member))
                    .arg("attribute", Arg::Code(member.clone()))
            }
            V::ArrivalsNotGather { node } => Diagnostic::new(
                "mapping.arrivals-not-gather",
                At::key(pointer("/nodes", node)),
            ),
            V::DropOutsideRegion { from, to } => {
                Diagnostic::new("dot.drop-outside-branch", edge_at(from, to))
                    .arg("arrow", arrow(from, to))
                    .arg("drop", Arg::computed(to.clone()))
            }
            V::DropStart { start } => {
                let at = graph
                    .start
                    .as_ref()
                    .map_or_else(|| node_at(start), |(_, spot)| spot.at());
                Diagnostic::new("dot.drop-start", at).arg("start", Arg::computed(start.clone()))
            }
        };
        // One arrow can break a rule twice over (leaving one branch, entering another).
        if self
            .found
            .list
            .iter()
            .any(|other| other.code == d.code && other.at == d.at)
        {
            return;
        }
        self.push(d);
    }

    // ------------------------------------------------------------------
    // The package
    // ------------------------------------------------------------------

    /// The package of spec/dot.md §5 step 6, for settings with no problems.
    pub fn package(&self, graph: &Graph) -> Value {
        let mut actions = self
            .value
            .get("actions")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (id, action) in &mut actions {
            if let Some(linked) = self.links.actions.get(id) {
                *action = linked.shared.action.clone();
            }
            let child = is_workflow_action(action);
            if let (Some(action), false) = (action.as_object_mut(), child) {
                action.remove("assets");
                default_retry(action);
            }
        }
        let nodes = self.value.get("nodes").and_then(Value::as_object);
        let mut package_nodes = Map::new();
        for (id, node) in &graph.nodes {
            let mut fields = nodes
                .and_then(|n| n.get(id))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            fields.remove("instructions");
            // As written when the build could not check them (a draft with problems).
            let authored = fields.remove("outputSchemas");
            let schemas = self.schemas.get(id);
            let copies = Copies {
                output: self.copy(MARKER, id),
                result: self.copy(RESULT_MARKER, id),
            };
            for field in ["input", "params"] {
                if let Some(value) = fields.get_mut(field) {
                    markers(value, &copies);
                }
            }
            match (schemas, authored) {
                (Some(schemas), _) => {
                    fields.insert("outputSchemas".into(), Value::Object(schemas.clone()));
                }
                (None, Some(authored)) => {
                    fields.insert("outputSchemas".into(), authored);
                }
                (None, None) => {}
            }
            fields.insert("kind".into(), Value::String(node.kind.into()));
            // `dot::read` sets it on complete steps only.
            if let Some((outcome, _)) = &node.outcome {
                fields.insert("outcome".into(), Value::String(outcome.clone()));
            }
            if matches!(node.kind, "activity" | "await-signal") {
                fields.insert("outcomes".into(), Value::Object(outcomes_of(graph, id)));
            }
            if let Some(need) = node.need_value() {
                fields.insert("need".into(), need);
            }
            if let Some(optional) = self.optional.get(id) {
                fields.insert("optional".into(), json!(optional));
            }
            if let Some((losers, _)) = &node.losers {
                fields.insert("losers".into(), Value::String(losers.clone()));
            }
            package_nodes.insert(id.clone(), Value::Object(fields));
        }
        let mut package = Map::new();
        package.insert(
            "format".into(),
            Value::String(graph.dialect.format().into()),
        );
        package.insert("name".into(), Value::String(graph.name.clone()));
        let start = graph
            .start
            .as_ref()
            .map(|(s, _)| s.clone())
            .unwrap_or_default();
        package.insert("start".into(), Value::String(start));
        if let Some(limits) = self.value.get("limits") {
            package.insert("limits".into(), limits.clone());
        }
        package.insert("actions".into(), Value::Object(actions));
        package.insert("nodes".into(), Value::Object(package_nodes));
        // As written when the build could not check it (a draft with problems).
        if let Some(schema) = self
            .input_schema
            .as_ref()
            .or_else(|| self.value.get("inputSchema"))
        {
            package.insert("inputSchema".into(), schema.clone());
        }
        if let Some(hook) = self.value.get(ON_INTERVENTION) {
            package.insert(ON_INTERVENTION.into(), hook.clone());
        }
        if let Some(outcomes) = self.value.get("outcomes") {
            package.insert("outcomes".into(), outcomes.clone());
        }
        // As written when the build could not check them (a draft with problems).
        if let Some(schemas) = self
            .ending_schemas
            .clone()
            .map(Value::Object)
            .or_else(|| self.value.get("outputSchemas").cloned())
        {
            package.insert("outputSchemas".into(), schemas);
        }
        Value::Object(package)
    }
}

/// Whether an action of `settings.json` runs a child workflow.
fn is_workflow_action(action: &Value) -> bool {
    action.get("kind").and_then(Value::as_str) == Some(runspore_types::model::KIND_WORKFLOW)
}

/// A step's `outcomes` for the package: each arrow's outcome to its target, and the
/// arrows of one group to the sorted array of their targets, a split (0.3).
fn outcomes_of(graph: &Graph, id: &str) -> Map<String, Value> {
    let mut outcomes: Map<String, Value> = Map::new();
    for e in graph.edges.iter().filter(|e| e.from == id) {
        if e.split.is_none() {
            outcomes.insert(e.on.clone(), Value::String(e.to.clone()));
            continue;
        }
        let targets = outcomes
            .entry(e.on.clone())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(list) = targets {
            list.push(Value::String(e.to.clone()));
            list.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
            list.dedup();
        }
    }
    outcomes
}

/// Gives an action whose effect is repeatable and that sets no `retry.maxAttempts`
/// [`DEFAULT_MAX_ATTEMPTS`] in the package (spec/dot.md §4). An `unsafe` action keeps
/// the kernel's one try.
fn default_retry(action: &mut Map<String, Value>) {
    let repeatable = matches!(
        action.get("effect").and_then(Value::as_str),
        Some("pure" | "read-only" | "idempotent")
    );
    if !repeatable {
        return;
    }
    let retry = action.entry("retry").or_insert_with(|| json!({}));
    if let Some(retry) = retry.as_object_mut() {
        retry
            .entry("maxAttempts")
            .or_insert_with(|| json!(DEFAULT_MAX_ATTEMPTS));
    }
}

/// The operator named `key` among [`OPERATORS`].
fn operator(key: &str) -> Option<Operator> {
    OPERATORS.into_iter().find(|(name, ..)| *name == key)
}

/// The `$get`s of the mapping at `at` that are evaluated whenever it is, each with its
/// pointer and path: not one under `$literal`, in a branch of `$if`, or with a
/// `default`.
fn evaluated_gets(at: &str, value: &Value, gets: &mut Vec<(String, Vec<Value>)>) {
    match value {
        Value::Object(map) if map.contains_key(GET) => {
            if let (1, Some(Value::Array(path))) = (map.len(), map.get(GET)) {
                gets.push((at.to_string(), path.clone()));
            }
        }
        Value::Object(map) if map.contains_key(LITERAL) => {}
        Value::Object(map) if map.contains_key("$if") => {
            let op = pointer(at, "$if");
            if let Some(cond) = map["$if"].get(0) {
                evaluated_gets(&pointer(&op, "0"), cond, gets);
            }
        }
        Value::Object(map) => {
            for (key, member) in map {
                if !key.starts_with('$') || operator(key).is_some() {
                    evaluated_gets(&pointer(at, key), member, gets);
                }
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                evaluated_gets(&pointer(at, &i.to_string()), item, gets);
            }
        }
        _ => {}
    }
}

/// Where a path into what `mapping` gives surely names nothing: the index of the first
/// step that finds nothing, or `None` when the path resolves or only the run can tell.
fn names_nothing(mapping: &Value, steps: &[Value]) -> Option<usize> {
    let mut value = mapping;
    let mut literal = false;
    for (i, step) in steps.iter().enumerate() {
        if let (false, Value::Object(map)) = (literal, value) {
            if let Some(inner) = map.get(LITERAL) {
                value = inner;
                literal = true;
            } else if map.keys().any(|k| k.starts_with('$')) {
                // `$uuid`, `$join` and `$json` give a string; the rest only the run knows.
                let text = ["$uuid", "$join", "$json"];
                return text.iter().any(|k| map.contains_key(*k)).then_some(i);
            }
        }
        let next = match (step, value) {
            (Value::String(key), Value::Object(map)) => map.get(key),
            (Value::Number(n), Value::Array(items)) => n
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|n| items.get(n)),
            _ => None,
        };
        match next {
            Some(next) => value = next,
            None => return Some(i),
        }
    }
    None
}

/// The schema of a result-mode answer (host.md §2) for a step that ends with
/// `outcomes`: an object `{"outcome", "output"}` whose outcome is one of `outcomes` and
/// whose output fits that outcome's schema, or anything when it has none. With several
/// outcomes the output is the `anyOf` of their schemas. The top level stays an object,
/// since model APIs refuse a top-level `anyOf`; the host checks the output against its
/// own outcome's schema after the answer.
fn result_schema(outcomes: &[String], schemas: &Map<String, Value>) -> Value {
    let mut outputs: Vec<Value> = outcomes
        .iter()
        .map(|outcome| schemas.get(outcome).cloned().unwrap_or_else(|| json!({})))
        .collect();
    let output = if outputs.len() == 1 {
        outputs.remove(0)
    } else {
        json!({ "anyOf": outputs })
    };
    json!({
        "type": "object",
        "properties": {
            "outcome": {"enum": outcomes},
            "output": output,
        },
        "required": ["outcome", "output"],
        "additionalProperties": false,
    })
}

/// What the markers of one step are replaced with, when it has schemas.
struct Copies {
    output: Option<Value>,
    result: Option<Value>,
}

/// Replaces each `{"$outputSchemas": {}}` and `{"$resultSchema": {}}` in an evaluated
/// position of a node's input or params with a `$literal` of its copy.
fn markers(value: &mut Value, copies: &Copies) {
    match value {
        Value::Object(map) if MARKERS.iter().any(|m| map.contains_key(*m)) => {
            let copy = if map.contains_key(MARKER) {
                &copies.output
            } else {
                &copies.result
            };
            if let Some(copy) = copy {
                *value = json!({ "$literal": copy.clone() });
            }
        }
        // The operands of `$if`, `$uuid`, `$json` and `$join` are evaluated.
        Value::Object(map) if map.len() == 1 && map.keys().any(|k| operator(k).is_some()) => {
            for operand in map.values_mut() {
                markers(operand, copies);
            }
        }
        // `$literal`, `$get` and any other operation: their contents are data.
        Value::Object(map) if map.keys().any(|k| k.starts_with('$')) => {}
        Value::Object(map) => {
            for item in map.values_mut() {
                markers(item, copies);
            }
        }
        Value::Array(items) => {
            for item in items {
                markers(item, copies);
            }
        }
        _ => {}
    }
}

fn severity(d: &Diagnostic) -> Severity {
    crate::catalogue::catalogue()
        .get(d.code)
        .map_or(Severity::Problem, |e| e.severity)
}

fn parent(at: &str) -> String {
    at.rfind('/').map_or(String::new(), |i| at[..i].to_string())
}

fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// The regular files under `folder`, relative, for a missing file's closest name.
fn folder_files(folder: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(folder.join(&dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let rel = dir.join(entry.file_name());
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(rel),
                Ok(t) if t.is_file() => {
                    if let Some(s) = rel.to_str() {
                        if s != DOT_FILE && s != SETTINGS_FILE {
                            out.push(s.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out.sort();
    out
}

/// A folder-relative reference with empty and `.` segments dropped and `..` resolved
/// by name; `None` when a `..` climbs above the folder.
fn normalize(reference: &str) -> Option<String> {
    let mut segments: Vec<&str> = Vec::new();
    for segment in reference.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            s => segments.push(s),
        }
    }
    let path = segments.join("/");
    artifact::check_path(&path).ok().map(|()| path)
}
