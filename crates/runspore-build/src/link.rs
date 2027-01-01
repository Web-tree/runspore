//! Linking shared actions (docs/design/c23 R1, R2): an action a workflow's settings name
//! with `use` is put into the package as if it had been written there, and its files are
//! sealed with the workflow's own, so neither the kernel nor a run ever looks one up.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use runspore_types::artifact::{EntryKind, LINKED};
use runspore_types::model::{KIND_WORKFLOW, OUTCOME_OK};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::diagnostic::{pointer, Arg, At, Diagnostic, Edit, Fix};
use crate::manifest::{ACTIONS_DIR, ACTION_FILE, MANIFEST_FILE};
use crate::near::closest;
use crate::{action, BuildError, Built, File, Machine, SPORE_DIR, WORKFLOWS_DIR};

/// The key that names a shared action.
pub const USE: &str = "use";
/// What may stand beside it: when a step runs, never what it does.
const BESIDE: [&str; 2] = ["retry", "priority"];

/// Where a check is in what it links.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stack {
    /// The actions whose workflows are being linked, outermost first: one met again is a
    /// cycle.
    running: Vec<PathBuf>,
    /// The spore root of the workflow or action the check began with: local spores are
    /// told apart by their path from there.
    base: Option<PathBuf>,
}

impl Stack {
    pub fn at(folder: &Path) -> Self {
        Self {
            running: Vec::new(),
            base: spore_root(folder),
        }
    }

    pub fn with(&self, action: PathBuf) -> Self {
        let mut deeper = self.clone();
        deeper.running.push(action);
        deeper
    }
}

/// A spore another one depends on, and what tells it from any other (spec/spore.md L1).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Located {
    /// Its spore root.
    pub root: PathBuf,
    pub source: String,
    pub name: String,
    pub version: String,
    /// Its files were unpacked from a spore artifact.
    pub unpacked: bool,
}

/// For a spore root, where each of its dependencies is, by the key its manifest has for
/// it: what an installation found. A dependency with a `path` needs no entry.
pub type Installed = BTreeMap<PathBuf, BTreeMap<String, Located>>;

/// What a person agreed a spore may do, by kind (spec/spore.md §7).
pub type Allowed = BTreeMap<String, Vec<String>>;

/// What a dependency's key leads to.
enum Dependency {
    Unknown,
    /// Only `[dev-dependencies]` has it, and what is checked is exported.
    OnlyDev,
    Missing,
    Here(Located),
}

/// Finds the dependency `key` of the spore in `root`.
fn dependency(root: &Path, key: &str, machine: &Machine, stack: &Stack) -> Dependency {
    let text = std::fs::read_to_string(root.join(MANIFEST_FILE)).unwrap_or_default();
    let manifest = crate::manifest::value(&text).unwrap_or_default();
    let within = |table: &str| manifest.get(table).and_then(|t| t.get(key)).cloned();
    let written = match (within("dependencies"), within("dev-dependencies")) {
        (Some(source), _) => source,
        (None, Some(_)) if machine.exporting => return Dependency::OnlyDev,
        (None, Some(source)) => source,
        (None, None) => return Dependency::Unknown,
    };
    let real = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let installed = machine.installed.get(root);
    let installed = installed.or_else(|| machine.installed.get(&real));
    if let Some(found) = installed.and_then(|d| d.get(key)) {
        return Dependency::Here(found.clone());
    }
    let Some(path) = written.get("path").and_then(Value::as_str) else {
        return Dependency::Missing;
    };
    let folder = root.join(path);
    let folder = folder.canonicalize().unwrap_or(folder);
    let Ok(text) = std::fs::read_to_string(folder.join(MANIFEST_FILE)) else {
        return Dependency::Missing;
    };
    let about = crate::manifest::value(&text).unwrap_or_default();
    let about = |field: &str| {
        let text = about.get("spore").and_then(|s| s.get(field)?.as_str());
        text.unwrap_or_default().to_string()
    };
    let base = stack.base.as_deref().unwrap_or(root);
    Dependency::Here(Located {
        source: format!("path+{}", from(base, &folder)),
        name: about("name"),
        version: about("version"),
        root: folder,
        unpacked: false,
    })
}

/// Every dependency of the spore root `root` that can be found, by its key.
pub(crate) fn dependencies(root: &Path, machine: &Machine) -> BTreeMap<String, Located> {
    let text = std::fs::read_to_string(root.join(MANIFEST_FILE)).unwrap_or_default();
    let manifest = crate::manifest::value(&text).unwrap_or_default();
    let keys = manifest.get("dependencies").and_then(Value::as_object);
    let stack = Stack::at(root);
    let found = keys.into_iter().flat_map(Map::keys).filter_map(|key| {
        match dependency(root, key, machine, &stack) {
            Dependency::Here(located) => Some((key.clone(), located)),
            _ => None,
        }
    });
    found.collect()
}

/// `to` as a path from the folder `base`, with `/` between its parts: `../images`.
pub fn from(base: &Path, to: &Path) -> String {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let (base, to) = (real(base), real(to));
    let shared = base.components().zip(to.components());
    let shared = shared.take_while(|(a, b)| a == b).count();
    let up = base.components().skip(shared).map(|_| "..".to_string());
    let down = to.components().skip(shared);
    let down = down.map(|c| c.as_os_str().to_string_lossy().into_owned());
    let parts: Vec<String> = up.chain(down).collect();
    match parts.is_empty() {
        true => ".".to_string(),
        false => parts.join("/"),
    }
}

/// A shared action, ready to link.
#[derive(Debug, Clone)]
pub struct Shared {
    /// The action as `settings.json` would hold it, without its `assets`.
    pub action: Value,
    pub outcomes: Vec<String>,
    /// The signature's `outputSchemas`, in package form.
    pub schemas: Map<String, Value>,
    /// The signature's `inputSchema` and `paramsSchema`, in package form.
    pub input_schema: Option<Value>,
    pub params_schema: Option<Value>,
    /// Its files, by their paths in the action's folder.
    pub files: Vec<File>,
    /// The workflow a `workflow` binding runs.
    pub workflow: Option<Built>,
}

/// The actions of a package that are another spore's: the workflow of the package's
/// `workflows` each is in, `None` for the package's own, and its ID there.
pub type Foreign = BTreeSet<(Option<String>, String)>;

/// `foreign` of a workflow, for a package that carries it as `name`.
pub(crate) fn inside(name: &str, foreign: Foreign) -> Foreign {
    let own = |(at, id): (Option<String>, String)| (at.or_else(|| Some(name.to_string())), id);
    foreign.into_iter().map(own).collect()
}

/// What a workflow folder links.
#[derive(Debug, Default)]
pub(crate) struct Links {
    /// Each linked action, by its ID in the settings.
    pub actions: BTreeMap<String, Linked>,
    /// What is wrong with the folder's `use`s.
    pub found: Vec<Diagnostic>,
    /// The IDs whose `use` names nothing that can be linked.
    pub broken: Vec<String>,
}

impl Links {
    /// The folder's own actions that are another spore's.
    pub fn foreign(&self) -> Foreign {
        let linked = self.actions.iter().filter(|(_, linked)| linked.of_another);
        linked.map(|(id, _)| (None, id.clone())).collect()
    }

    /// Refuses an action whose workflow would take the name of one of `children`, the
    /// folders in the root's `workflows/`: a package has one workflow by each name.
    pub fn keep_clear_of(&mut self, children: &[String]) {
        let taken = |linked: &Linked| {
            let mut names = linked.workflows.keys();
            names.find(|name| children.contains(name)).cloned()
        };
        let clashes: Vec<(String, String)> = (self.actions.iter())
            .filter_map(|(id, linked)| Some((id.clone(), taken(linked)?)))
            .collect();
        for (id, workflow) in clashes {
            self.actions.remove(&id);
            let at = pointer(&pointer("/actions", &id), USE);
            self.found.push(
                Diagnostic::new("use.name-clash", At::value(&at))
                    .arg("name", Arg::Input(at.clone()))
                    .arg("brought", Arg::computed(workflow)),
            );
            self.broken.push(id);
        }
    }
}

/// Adds the workflows of `linked` to a package's. One name for two different workflows is
/// refused: one of them would run in place of the other.
pub(crate) fn join(packages: &mut Map<String, Value>, linked: &Linked) -> Result<(), BuildError> {
    for (name, package) in &linked.workflows {
        if packages.get(name).is_some_and(|there| there != package) {
            return Err(BuildError {
                code: "use.name-clash",
                file: PathBuf::from(WORKFLOWS_DIR).join(name),
                message: "two different linked workflows have this name; please report this".into(),
            });
        }
        packages.insert(name.clone(), package.clone());
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct Linked {
    pub shared: Shared,
    /// The workflows it adds to the package, by name, and their files by entry path.
    pub workflows: Map<String, Value>,
    pub workflow_files: Vec<File>,
    /// Which actions of those workflows are another spore's.
    pub foreign: Foreign,
    /// Whether the action itself is.
    of_another: bool,
    /// The name it is used by, which its files are sealed under.
    name: String,
}

impl Linked {
    /// The action's own files as entries of the workflow that links it: what a step gets
    /// keeps its path in the action's folder, the rest is kept as source.
    pub fn entries(&self, id: &str) -> Vec<File> {
        let sealed = self.shared.files.iter().map(|file| {
            let asset = file.kind == EntryKind::Asset;
            File {
                path: format!("{LINKED}{}/{}", self.name, file.path),
                owner: asset.then(|| runspore_types::artifact::Owner::Action(id.to_string())),
                step_path: asset.then(|| file.path.clone()),
                ..file.clone()
            }
        });
        sealed.collect()
    }
}

/// Whether an action of the settings names a shared one.
pub(crate) fn is_use(action: &Value) -> bool {
    action.get(USE).is_some()
}

/// The spore root `folder` is in: the nearest folder, itself included, that holds
/// `spore.toml`, or is a `.spore/`.
pub(crate) fn spore_root(folder: &Path) -> Option<PathBuf> {
    let folder = std::path::absolute(folder).ok()?;
    let root = folder
        .ancestors()
        .find(|d| d.join(MANIFEST_FILE).is_file() || d.file_name() == Some(SPORE_DIR.as_ref()));
    root.map(Path::to_path_buf)
}

/// The name a linked action's workflow has in the package (spec/spore.md R4): the
/// export, and what tells its spore and version from any other.
fn workflow_name(export: &str, source: &str, spore: &str, version: &str) -> String {
    format!("{export}.{}", short_hash(&[source, spore, version]))
}

/// The first 16 hex digits of the SHA-256 of `parts`, each ended by a NUL.
fn short_hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    let digest = hasher.finalize();
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The longest name of a workflow (kernel.md W02).
const NAME_MAX: usize = 128;

/// The name of a workflow that the linked workflow `name` runs: `<name>.<own>`, or, when
/// that is too long, its start and a hash of the whole.
fn nested_name(name: &str, own: &str) -> String {
    let whole = format!("{name}.{own}");
    if whole.len() <= NAME_MAX {
        return whole;
    }
    // Names are ASCII (spec/dot.md §3, Names and limits).
    format!("{}.{}", &whole[..100], short_hash(&[&whole]))
}

/// Finds and checks every shared action the settings `value` name, those of a workflow
/// folder or of a child in it. Both are in the spore root `spore`, the workflow's: a
/// child is part of its workflow, whatever files its folder holds.
pub(crate) fn links(
    spore: Option<&Path>,
    value: &Value,
    machine: &Machine,
    stack: &Stack,
) -> Result<Links, BuildError> {
    let mut links = Links::default();
    let actions = value.get("actions").and_then(Value::as_object);
    for (id, used) in actions.into_iter().flatten().filter(|(_, a)| is_use(a)) {
        let here = pointer("/actions", id);
        let before = links.found.len();
        beside(used, &here, &mut links.found);
        let linked = link(spore, used, &here, machine, stack, &mut links.found)?;
        match linked {
            Some(linked) if links.found.len() == before => {
                links.actions.insert(id.clone(), linked);
            }
            _ => links.broken.push(id.clone()),
        }
    }
    Ok(links)
}

/// Reports each key beside `use` that may not be there.
fn beside(used: &Value, here: &str, found: &mut Vec<Diagnostic>) {
    for key in used.as_object().into_iter().flat_map(Map::keys) {
        if key != USE && !BESIDE.contains(&key.as_str()) {
            let at = pointer(here, key);
            found.push(
                Diagnostic::new("use.other-key", At::key(&at))
                    .arg("key", Arg::Key(at.clone()))
                    .fix(Fix::review(vec![Edit::Remove { at: at.clone() }])),
            );
        }
    }
}

fn link(
    spore: Option<&Path>,
    used: &Value,
    here: &str,
    machine: &Machine,
    stack: &Stack,
    found: &mut Vec<Diagnostic>,
) -> Result<Option<Linked>, BuildError> {
    let at = pointer(here, USE);
    let named = |code: &'static str| {
        Diagnostic::new(code, At::value(&at)).arg("name", Arg::Input(at.clone()))
    };
    let Some(name) = used.get(USE).and_then(Value::as_str) else {
        found.push(named("use.not-a-name"));
        return Ok(None);
    };
    let Some(mut root) = spore.map(Path::to_path_buf) else {
        found.push(named("use.no-spore-root"));
        return Ok(None);
    };
    // `<dependency>/<action>`: the last `/` parts them (spec/spore.md R2).
    let (mut of, mut exporting) = (Located::default(), machine.exporting);
    let mut unpacked = machine.unpacked;
    let (dependency_key, name) = match name.rsplit_once('/') {
        Some((key, export)) => (Some(key), export),
        None => (None, name),
    };
    if let Some(key) = dependency_key {
        let located = match dependency(&root, key, machine, stack) {
            Dependency::Here(located) => located,
            Dependency::Unknown | Dependency::OnlyDev => {
                let d = named("use.unknown-dependency").arg("dependency", Arg::computed(key));
                found.push(d);
                return Ok(None);
            }
            Dependency::Missing => {
                found.push(named("use.missing-spore"));
                return Ok(None);
            }
        };
        let exports = exported(&located.root, ACTIONS_DIR);
        if !exports.iter().any(|e| e == name) {
            found.push(named("use.not-exported"));
            return Ok(None);
        }
        // What a spore gives others may not need what only its own development does.
        unpacked = located.unpacked;
        (root, of, exporting) = (located.root.clone(), located, true);
    }
    let machine = &Machine {
        exporting,
        unpacked,
        ..machine.clone()
    };
    let actions = root.join(ACTIONS_DIR);
    let target = actions.join(name);
    if !crate::manifest::is_label(name, 64) || !target.join(ACTION_FILE).is_file() {
        let known = actions_in(&actions);
        let near = closest(name, known.iter().map(String::as_str));
        let mut d = named("use.unknown-action");
        if let Some(near) = near {
            d = d.fix(Fix::review(vec![Edit::Set {
                at: at.clone(),
                value: json!(near),
            }]));
        }
        found.push(d);
        return Ok(None);
    }
    crate::action_stays_inside(&root, &target)?;
    let real = target.canonicalize().unwrap_or(target.clone());
    if stack.running.contains(&real) {
        found.push(named("use.cycle"));
        return Ok(None);
    }
    let checked = action::check_in(&target, machine, &stack.with(real))?;
    let Some(mut shared) = checked.shared else {
        // A circle is found at its far end; where it starts is where it is understood.
        // So is a spore that is not here, when nothing else is wrong.
        let codes = checked.report.codes();
        let circle = codes.iter().any(|code| code == "use.cycle");
        let missing = codes.iter().all(|code| code == "use.missing-spore");
        found.push(match (circle, missing) {
            (true, _) => named("use.cycle"),
            (_, true) => named("use.missing-spore"),
            _ => {
                let folder = stack.base.as_deref().unwrap_or(&root);
                let path = Arg::Code(from(folder, &target));
                named("use.broken-action").arg("path", path)
            }
        });
        return Ok(None);
    };
    for key in BESIDE {
        let Some(value) = used.get(key) else {
            continue;
        };
        // A workflow action is tried once and has no priority (kernel.md W17).
        if shared.workflow.is_some() {
            let key_at = pointer(here, key);
            found.push(
                Diagnostic::new("use.workflow-member", At::key(&key_at))
                    .arg("key", Arg::Key(key_at.clone()))
                    .arg("name", Arg::Input(at.clone()))
                    .fix(Fix::review(vec![Edit::Remove { at: key_at }])),
            );
            continue;
        }
        shared.action[key] = value.clone();
    }
    let (mut workflows, mut workflow_files) = (Map::new(), Vec::new());
    let mut foreign = Foreign::new();
    if let Some(mut built) = shared.workflow.take() {
        foreign = std::mem::take(&mut built.foreign);
        let name = workflow_name(name, &of.source, &of.name, &of.version);
        shared.action["workflow"] = json!(name);
        embed(built, &name, &mut workflows, &mut workflow_files);
        let carried = |(at, id): (Option<String>, String)| match at {
            Some(own) => (Some(nested_name(&name, &own)), id),
            None => (Some(name.clone()), id),
        };
        foreign = foreign.into_iter().map(carried).collect();
        // Two levels deeper than by itself: the package, its `workflows`.
        let room = crate::canonical::MAX_DEPTH - runspore_schema::ENTRY_DEPTH;
        if workflows
            .values()
            .any(|w| runspore_schema::nesting(w) > room)
        {
            found.push(named("use.too-deep"));
            return Ok(None);
        }
    }
    if dependency_key.is_some() {
        let files = shared.files.iter_mut().chain(&mut workflow_files);
        files.for_each(|file| file.foreign = true);
        // All that a dependency's action runs is that spore's to answer for, or its own
        // dependencies'.
        for (name, package) in &workflows {
            let ids = package.get("actions").and_then(Value::as_object);
            let ids = ids.into_iter().flat_map(Map::keys);
            foreign.extend(ids.map(|id| (Some(name.clone()), id.clone())));
        }
    }
    Ok(Some(Linked {
        shared,
        workflows,
        workflow_files,
        foreign,
        of_another: dependency_key.is_some(),
        // `+` is in no action's name, so a dependency's files never meet an own action's.
        name: match dependency_key {
            Some(key) => format!("+{key}/{name}"),
            None => name.to_string(),
        },
    }))
}

/// What the spore in `root` exports of `kind`: `workflows` or `actions`.
pub fn exported(root: &Path, kind: &str) -> Vec<String> {
    let text = std::fs::read_to_string(root.join(MANIFEST_FILE)).unwrap_or_default();
    let manifest = crate::manifest::value(&text).unwrap_or_default();
    let names = manifest
        .get("exports")
        .and_then(|e| e.get(kind)?.as_array());
    let names = names.into_iter().flatten().filter_map(Value::as_str);
    names.map(String::from).collect()
}

/// The actions a spore has, by folder name.
fn actions_in(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .filter(|e| e.path().join(ACTION_FILE).is_file())
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .collect();
    names.sort();
    names
}

/// Adds a built workflow to a package's `workflows` as `name`, and each workflow it runs
/// as `<name>.<its own name>`, with every reference between them renamed.
fn embed(built: Built, name: &str, workflows: &mut Map<String, Value>, files: &mut Vec<File>) {
    let mut package = built.package;
    let nested = match package.as_object_mut().and_then(|p| p.remove("workflows")) {
        Some(Value::Object(nested)) => nested,
        _ => Map::new(),
    };
    let under = |own: &str| nested_name(name, own);
    let rename = |package: &mut Value, to: &str| {
        package["name"] = json!(to);
        let actions = package.get_mut("actions").and_then(Value::as_object_mut);
        for action in actions.into_iter().flat_map(Map::values_mut) {
            if action.get("kind").and_then(Value::as_str) == Some(KIND_WORKFLOW) {
                if let Some(run) = action.get("workflow").and_then(Value::as_str) {
                    action["workflow"] = json!(under(run));
                }
            }
        }
    };
    for file in built.files {
        let child = nested.keys().find_map(|child| {
            let rest = file
                .path
                .strip_prefix(&format!("{WORKFLOWS_DIR}/{child}/")[..])?;
            Some((under(child), rest.to_string()))
        });
        let (owner, rest) = child.unwrap_or_else(|| (name.to_string(), file.path.clone()));
        files.push(File {
            path: format!("{WORKFLOWS_DIR}/{owner}/{rest}"),
            ..file
        });
    }
    for (child, mut inner) in nested {
        rename(&mut inner, &under(&child));
        workflows.insert(under(&child), inner);
    }
    rename(&mut package, name);
    workflows.insert(name.to_string(), package);
}

/// The settings with each linked action in place of its `use`, for the checks: they see
/// an action as if it were written there.
pub(crate) fn expand(value: &Value, links: &Links) -> Value {
    let mut value = value.clone();
    for (id, linked) in &links.actions {
        let mut action = linked.shared.action.clone();
        // Written out, so a message can quote them; the package takes `action` itself.
        action["outcomes"] = json!(linked.shared.outcomes);
        value["actions"][id] = action;
    }
    value
}

/// The outcomes a linked workflow ends with, as its package says.
pub(crate) fn endings(package: &Value) -> Vec<String> {
    match package.get("outcomes").and_then(Value::as_array) {
        Some(list) => list
            .iter()
            .filter_map(|o| o.as_str().map(String::from))
            .collect(),
        None => vec![OUTCOME_OK.to_string()],
    }
}
