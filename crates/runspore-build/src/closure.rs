//! The closure of a workflow folder: the child workflows in `workflows/` of the root's
//! folder, which its workflow actions and theirs run (spec/dot.md §2, kernel.md W17).
//! Each folder is checked on its own; what joins them is worked out here first, from
//! a light reading of every folder, so each folder's checks can report it in place.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use runspore_types::model::{KIND_WORKFLOW, OUTCOME_EXHAUSTED, OUTCOME_FAILED, OUTCOME_OK};
use serde_json::Value;

use crate::diagnostic::Found;
use crate::link::{self, Links};
use crate::{dot, is_outcome, DOT_FILE, SETTINGS_FILE};

/// The folder of a root workflow's children.
pub const WORKFLOWS_DIR: &str = "workflows";

/// Which folder of the closure: the root, or a child by its folder's name.
pub(crate) type Def = Option<String>;

/// What a folder's checks need to know of the closure.
#[derive(Debug, Default)]
pub(crate) struct Closure {
    /// The root's workflow name: its graph's, else its folder's.
    pub root: String,
    /// Each child, by its folder's name.
    pub children: BTreeMap<String, Child>,
    /// The workflow actions that lead back to a workflow that runs them, by folder and
    /// action ID: one for each cycle, the arrow that closes it.
    pub cycles: BTreeSet<(Def, String)>,
    /// For each child whose closure holds an action that is `unsafe`: the workflow
    /// that holds it and its ID.
    pub unsafe_in: BTreeMap<String, (String, String)>,
    /// Children no workflow action of the closure runs; empty while a workflow action
    /// names no workflow, which is likely one of them misspelt.
    pub unused: BTreeSet<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Child {
    /// The outcomes it ends with, `["ok"]` when it lists none; `None` when the list it
    /// writes has a problem its own report shows.
    pub outcomes: Option<Vec<String>>,
    /// Whether it has a `workflows/` folder of its own.
    pub nested: bool,
}

/// What a folder holds, as far as the closure is concerned.
#[derive(Debug, Default)]
struct Summary {
    name: Option<String>,
    outcomes: Option<Vec<String>>,
    /// Each workflow action: its ID and the workflow it names.
    calls: Vec<(String, String)>,
    /// The first action, by ID, whose effect is `unsafe`.
    held: Option<String>,
}

/// The child folders of `root`, by name, sorted.
pub(crate) fn children(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root.join(WORKFLOWS_DIR)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .collect();
    names.sort();
    names
}

/// The root folder and the child's name, when `folder` is a child folder of a root,
/// `<root>/workflows/<name>`, whose root holds a workflow.
pub(crate) fn root_of(folder: &Path) -> Option<(PathBuf, String)> {
    let folder = std::path::absolute(folder).ok()?;
    let name = folder.file_name()?.to_str()?.to_string();
    let parent = folder.parent()?;
    if parent.file_name()? != WORKFLOWS_DIR {
        return None;
    }
    let root = parent.parent()?;
    let holds = |dir: &Path| dir.join(DOT_FILE).is_file() && dir.join(SETTINGS_FILE).is_file();
    (holds(root) && holds(&folder)).then(|| (root.to_path_buf(), name))
}

/// The children a built package's workflow actions name.
pub(crate) fn calls(package: &Value) -> Vec<String> {
    let actions = package.get("actions").and_then(Value::as_object);
    actions
        .into_iter()
        .flatten()
        .filter(|(_, a)| a.get("kind").and_then(Value::as_str) == Some(KIND_WORKFLOW))
        .filter_map(|(_, a)| a.get("workflow").and_then(Value::as_str).map(String::from))
        .collect()
}

/// The folder of the child `name` of `root`.
pub(crate) fn child_folder(root: &Path, name: &str) -> PathBuf {
    root.join(WORKFLOWS_DIR).join(name)
}

/// What a folder's files say, read without checking them.
fn summary(folder: &Path, links: Option<&Links>) -> Summary {
    let mut summary = Summary::default();
    if let Ok(text) = std::fs::read_to_string(folder.join(DOT_FILE)) {
        let mut scratch = Found::default();
        if let dot::Read::Graph(graph) = dot::read(&text, "", dot::Dialect::NEWEST, &mut scratch) {
            summary.name = Some(graph.name.clone()).filter(|n| !n.is_empty());
        }
    }
    let settings: Value = std::fs::read_to_string(folder.join(SETTINGS_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let linked = |id: &str| links.is_some_and(|l| l.actions.contains_key(id));
    let settings = match links {
        Some(links) => link::expand(&settings, links),
        None => settings,
    };
    summary.outcomes = match settings.get("outcomes") {
        None => Some(vec![OUTCOME_OK.to_string()]),
        Some(Value::Array(list)) => {
            let names: Option<Vec<String>> =
                list.iter().map(|o| o.as_str().map(String::from)).collect();
            names.filter(|names| {
                let unique: BTreeSet<&String> = names.iter().collect();
                !names.is_empty()
                    && unique.len() == names.len()
                    && names
                        .iter()
                        .all(|n| is_outcome(n) && n != OUTCOME_FAILED && n != OUTCOME_EXHAUSTED)
            })
        }
        Some(_) => None,
    };
    for (id, action) in settings
        .get("actions")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if action.get("kind").and_then(Value::as_str) == Some(KIND_WORKFLOW) && !linked(id) {
            if let Some(name) = action.get("workflow").and_then(Value::as_str) {
                summary.calls.push((id.clone(), name.to_string()));
            }
        }
        if summary.held.is_none() && action.get("effect").and_then(Value::as_str) == Some("unsafe")
        {
            summary.held = Some(id.clone());
        }
    }
    summary
}

impl Closure {
    /// Reads the root folder and each of its children, with what each links.
    pub(crate) fn read(root: &Path, root_folder_name: &str, links: &BTreeMap<Def, Links>) -> Self {
        let root_summary = summary(root, links.get(&None));
        let names = children(root);
        let summaries: BTreeMap<String, Summary> = names
            .iter()
            .map(|name| {
                let links = links.get(&Some(name.clone()));
                (name.clone(), summary(&child_folder(root, name), links))
            })
            .collect();
        let mut closure = Closure {
            root: root_summary
                .name
                .clone()
                .unwrap_or_else(|| root_folder_name.to_string()),
            ..Closure::default()
        };
        for (name, summary) in &summaries {
            closure.children.insert(
                name.clone(),
                Child {
                    outcomes: summary.outcomes.clone(),
                    nested: child_folder(root, name).join(WORKFLOWS_DIR).is_dir(),
                },
            );
        }
        let defs: BTreeMap<Def, &Summary> = std::iter::once((None, &root_summary))
            .chain(summaries.iter().map(|(n, s)| (Some(n.clone()), s)))
            .collect();
        // The folders a folder's workflow actions run, with the action's ID.
        let calls = |def: &Def| -> Vec<(String, Def)> {
            defs[def]
                .calls
                .iter()
                .filter_map(|(id, name)| closure.resolve(name).map(|to| (id.clone(), to)))
                .collect()
        };

        // Cycles: walk from the root, then from each child it does not reach; an action
        // that leads to a folder on the walk's path closes a cycle.
        let mut cycles = BTreeSet::new();
        let mut unused = BTreeSet::new();
        let mut visited: BTreeSet<Def> = BTreeSet::new();
        let starts: Vec<Def> = std::iter::once(None)
            .chain(names.iter().cloned().map(Some))
            .collect();
        for start in starts {
            if visited.contains(&start) {
                continue;
            }
            let mut path: Vec<Def> = Vec::new();
            walk(&start, &calls, &mut visited, &mut path, &mut cycles);
            if start.is_none() {
                unused = names
                    .iter()
                    .filter(|n| !visited.contains(&Some((*n).clone())))
                    .cloned()
                    .collect();
            }
        }

        // An `unsafe` action anywhere a child reaches.
        let mut unsafe_in = BTreeMap::new();
        for name in &names {
            let mut seen = BTreeSet::new();
            let mut frontier: Vec<Def> = vec![Some(name.clone())];
            while let Some(def) = frontier.pop() {
                if !seen.insert(def.clone()) {
                    continue;
                }
                if let Some(held) = &defs[&def].held {
                    let holder = def.clone().unwrap_or_else(|| closure.root.clone());
                    unsafe_in.insert(name.clone(), (holder, held.clone()));
                    break;
                }
                frontier.extend(calls(&def).into_iter().map(|(_, to)| to));
            }
        }
        let misspelt = defs
            .values()
            .flat_map(|s| &s.calls)
            .any(|(_, name)| closure.resolve(name).is_none());
        closure.cycles = cycles;
        if !misspelt {
            closure.unused = unused;
        }
        closure.unsafe_in = unsafe_in;
        closure
    }

    /// The folder a workflow action's `workflow` names: a child, else the root by its
    /// name; `None` for a name that is neither.
    pub(crate) fn resolve(&self, name: &str) -> Option<Def> {
        if self.children.contains_key(name) {
            Some(Some(name.to_string()))
        } else {
            (name == self.root).then_some(None)
        }
    }
}

fn walk(
    def: &Def,
    calls: &dyn Fn(&Def) -> Vec<(String, Def)>,
    visited: &mut BTreeSet<Def>,
    path: &mut Vec<Def>,
    cycles: &mut BTreeSet<(Def, String)>,
) {
    visited.insert(def.clone());
    path.push(def.clone());
    for (id, to) in calls(def) {
        if path.contains(&to) {
            cycles.insert((def.clone(), id));
        } else if !visited.contains(&to) {
            walk(&to, calls, visited, path, cycles);
        }
    }
    path.pop();
}
