//! The build of `spec/dot.md`: a workflow folder (`workflow.dot`, `settings.json` and
//! the files the settings name) to the package the kernel runs and the workflow
//! artifact that seals it with those files (`spec/artifact.md`).
//!
//! The build checks everything the kernel's own validation checks, and more, and
//! reports every problem at once as [`Diagnostic`]s: values only, worded by the
//! catalogue ([`catalogue`]) and shown by a [`Report`].
//!
//! Shared by the CLI and the host. It reads nothing outside the folder and needs no
//! Graphviz installation.

pub mod action;
pub mod catalogue;
mod checks;
mod closure;
mod component;
mod compose;
pub mod diagnostic;
mod dot;
pub mod edit;
pub mod fits;
pub mod link;
pub mod lock;
pub mod manifest;
mod near;
pub mod registry;
pub mod report;
pub mod runner;
pub mod settings;
pub mod spans;
pub mod spore;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use runspore_types::artifact::{self, EntryKind, Manifest, Owner};
use runspore_types::capabilities::HostCapabilities;
use runspore_types::{canonical, digest};
use serde_json::{Map, Value};

pub use closure::WORKFLOWS_DIR;
pub use component::encode as encode_artifact;
pub use compose::{compose, ARTIFACT_INTERFACE, MACHINE_INTERFACE};
pub use diagnostic::{Applicability, Diagnostic, Severity};
pub use dot::{dialects, Dialect, KINDS, KINDS_0_3};
pub use manifest::MANIFEST_FILE;
pub use report::Report;

pub const DOT_FILE: &str = "workflow.dot";
pub const SETTINGS_FILE: &str = "settings.json";
/// The project folder (spec/cli.md, Project folder), a project's spore root.
pub const SPORE_DIR: &str = ".spore";
/// The settings key naming the action spore runs when a run stops for a person.
pub const ON_INTERVENTION: &str = "onIntervention";

/// A folder the build cannot read at all, or an artifact it cannot seal.
/// `Display` gives `<file>: <message>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildError {
    pub code: &'static str,
    pub file: PathBuf,
    pub message: String,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file.display(), self.message)
    }
}

impl std::error::Error for BuildError {}

/// What a workflow argument names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// A workflow folder, given as the folder or its `workflow.dot`.
    Folder(PathBuf),
    /// Any other file: an artifact, or something `spore` does not read. The caller
    /// decides.
    Document(PathBuf),
}

/// Resolves a workflow argument: a folder, its `workflow.dot`, or another file.
/// Any other `.dot` file is refused, since a folder's file names are fixed.
pub fn entry(path: &Path) -> Result<Entry, BuildError> {
    if path.is_dir() {
        return Ok(Entry::Folder(path.to_path_buf()));
    }
    if path.file_name().is_some_and(|n| n == DOT_FILE) {
        let folder = path.parent().unwrap_or(Path::new(""));
        let folder = if folder.as_os_str().is_empty() {
            Path::new(".")
        } else {
            folder
        };
        return Ok(Entry::Folder(folder.to_path_buf()));
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dot"))
    {
        return Err(BuildError {
            code: "workflow.folder",
            file: path.to_path_buf(),
            message: format!(
                "a workflow's DOT file is named `{DOT_FILE}` inside its workflow folder"
            ),
        });
    }
    Ok(Entry::Document(path.to_path_buf()))
}

fn read_file(path: &Path) -> Result<String, BuildError> {
    std::fs::read_to_string(path).map_err(|e| BuildError {
        code: "workflow.folder",
        file: path.to_path_buf(),
        message: if e.kind() == std::io::ErrorKind::NotFound {
            "a workflow folder needs this file".to_string()
        } else {
            e.to_string()
        },
    })
}

/// The folder's own name, for the workflow name a report uses when the graph has none.
fn folder_name(folder: &Path) -> String {
    folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| {
            std::fs::canonicalize(folder)
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        })
        .unwrap_or_else(|| "workflow".to_string())
}

/// The workflow's name: the graph id of the folder's `workflow.dot`.
pub fn name(folder: &Path) -> Result<String, BuildError> {
    let dot_path = folder.join(DOT_FILE);
    let text = read_file(&dot_path)?;
    let mut found = diagnostic::Found::default();
    match dot::read(&text, &folder_name(folder), Dialect::NEWEST, &mut found) {
        dot::Read::Graph(graph) if is_name(&graph.name) => Ok(graph.name.clone()),
        _ => {
            let report = Report::new(
                folder.display().to_string(),
                folder_name(folder),
                text,
                String::new(),
                None,
                None,
                found.list,
            );
            let first = report.resolved().into_iter().next();
            Err(BuildError {
                code: "workflow.invalid",
                file: dot_path,
                message: first.map_or_else(String::new, |r| r.message),
            })
        }
    }
}

/// Where programs are looked up, which native functions exist, and what the host
/// offers, when the build checks what a run will need.
#[derive(Debug, Clone)]
pub struct Machine {
    pub programs: Programs,
    /// The native functions the host registered; `None` does not check them.
    pub functions: Option<Vec<String>>,
    /// The host's capability set (spec/host.md §2, The handshake); `None` does not
    /// check actions against it.
    pub host: Option<HostCapabilities>,
    /// The folder was unpacked from a spore artifact, which holds only the files its
    /// exports name: no folder a path merely passes through, and no local spore.
    pub unpacked: bool,
    /// What is checked is an export, which may not need a dev-dependency.
    pub exporting: bool,
    /// Where installed dependencies are.
    pub installed: link::Installed,
}

#[derive(Debug, Clone)]
pub enum Programs {
    /// Look programs up on this `PATH`.
    Path(OsString),
    /// These names exist; for tests and examples.
    Known(Vec<String>),
    /// Do not look.
    Unchecked,
}

impl Machine {
    /// This machine: its `PATH`, and no native functions (as the `spore` binary).
    pub fn here() -> Self {
        Self {
            programs: Programs::Path(std::env::var_os("PATH").unwrap_or_default()),
            functions: Some(Vec::new()),
            host: None,
            unpacked: false,
            exporting: false,
            installed: link::Installed::new(),
        }
    }

    /// This machine, checking actions against what `host` offers.
    pub fn offering(self, host: HostCapabilities) -> Self {
        Self {
            host: Some(host),
            ..self
        }
    }

    /// Checks nothing about the machine.
    pub fn unchecked() -> Self {
        Self {
            programs: Programs::Unchecked,
            functions: None,
            host: None,
            unpacked: false,
            exporting: false,
            installed: link::Installed::new(),
        }
    }

    /// The machine the catalogue's examples assume: the programs they name exist, and
    /// the host offers what `spore` does.
    pub fn examples() -> Self {
        Self {
            programs: Programs::Known(EXAMPLE_PROGRAMS.iter().map(|p| p.to_string()).collect()),
            functions: Some(Vec::new()),
            host: Some(HostCapabilities::of(["command", "native"])),
            unpacked: false,
            exporting: false,
            installed: link::Installed::new(),
        }
    }

    /// This machine, for an export.
    pub fn exporting(self) -> Self {
        Self {
            exporting: true,
            ..self
        }
    }

    /// For a folder [`spore::unpack`] wrote: checks nothing about the machine, and does
    /// not look for what an artifact leaves out.
    pub fn unpacked() -> Self {
        Self {
            unpacked: true,
            ..Self::unchecked()
        }
    }
}

/// The programs the catalogue's examples may run without a warning.
pub const EXAMPLE_PROGRAMS: [&str; 6] = ["aws", "pg_dump", "make", "true", "echo", "sh"];

/// One file of the folder that goes into the artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// Folder-relative, with `.` and `..` resolved by name.
    pub path: String,
    pub kind: EntryKind,
    pub owner: Option<Owner>,
    pub executable: bool,
    pub bytes: Vec<u8>,
    /// A linked action's file: its path in the step files (spec/artifact.md §2, `as`).
    pub step_path: Option<String>,
    /// The file itself, by the path that names it: what a spore artifact holds.
    pub origin: PathBuf,
    /// It is a file of another spore, which a dependency led to.
    pub foreign: bool,
}

/// What a build produces: the package and the files sealed beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    /// The package, a JSON value ready for the kernel's validation.
    pub package: Value,
    /// `workflow.dot`, `settings.json` and every file the settings name, by path.
    pub files: Vec<File>,
    /// The dialect `workflow.dot` was written in, recorded in the artifact.
    pub dialect: Dialect,
    /// The actions that are another spore's.
    pub foreign: link::Foreign,
    folder: PathBuf,
}

/// A sealed workflow artifact (spec/artifact.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    /// The component file.
    pub bytes: Vec<u8>,
    pub manifest: Manifest,
    /// Canonical package bytes; their digest is `manifest.main`.
    pub package: Vec<u8>,
}

impl Built {
    /// Seals the package and the files into a workflow artifact. The same folder
    /// always gives the same bytes.
    pub fn seal(&self) -> Result<Sealed, BuildError> {
        let package = canonical::to_vec(&self.package).map_err(|e| BuildError {
            code: e.code(),
            file: self.folder.clone(),
            message: e.to_string(),
        })?;
        let manifest = Manifest {
            format: match self.files.iter().any(|f| f.step_path.is_some()) {
                true => artifact::FORMAT_0_2.to_string(),
                false => artifact::FORMAT.to_string(),
            },
            dialect: self.dialect.text().to_string(),
            name: self.package["name"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            main: digest::package(&package),
            entries: self
                .files
                .iter()
                .map(|f| artifact::Entry {
                    path: f.path.clone(),
                    digest: digest::blob(&f.bytes),
                    kind: f.kind,
                    owner: f.owner.clone(),
                    executable: f.executable,
                    step_path: f.step_path.clone(),
                })
                .collect(),
        };
        let mut blobs: Vec<(String, &[u8])> = vec![(manifest.main.clone(), &package)];
        for (entry, file) in manifest.entries.iter().zip(&self.files) {
            if !blobs.iter().any(|(d, _)| *d == entry.digest) {
                blobs.push((entry.digest.clone(), &file.bytes));
            }
        }
        let bytes = encode_artifact(&manifest.encode(), &blobs).map_err(|message| BuildError {
            code: "artifact.encode",
            file: self.folder.clone(),
            message,
        })?;
        Ok(Sealed {
            bytes,
            manifest,
            package,
        })
    }
}

/// The author manifest of the spore root `folder` is or holds: `spore.toml`, or a
/// project's `.spore/spore.toml`. None in a workflow folder, and where there is none.
pub fn manifest_in(folder: &Path) -> Option<PathBuf> {
    if folder.join(DOT_FILE).is_file() {
        return None;
    }
    [
        PathBuf::from(MANIFEST_FILE),
        Path::new(SPORE_DIR).join(MANIFEST_FILE),
    ]
    .into_iter()
    .find(|file| folder.join(file).is_file())
}

/// Whether `folder` is an action folder: it holds `action.json`. One with a `workflow`
/// binding is a workflow folder too.
pub fn is_action(folder: &Path) -> bool {
    folder.join(manifest::ACTION_FILE).is_file()
}

/// What checking an author manifest gives.
#[derive(Debug)]
pub struct CheckedManifest {
    /// The manifest's own problems; the caller adds the reports of what it exports.
    pub report: Report,
    /// The manifest, when nothing in it is wrong.
    pub manifest: Option<manifest::Manifest>,
    /// The spore root, inside the folder that was checked: empty, or `.spore`.
    pub root: PathBuf,
    /// The exported workflows whose folders are there.
    pub workflows: Vec<String>,
    /// The exported actions whose folders are there.
    pub actions: Vec<String>,
}

/// Refuses `path` when it is there and, its symbolic links resolved, is not inside
/// `folder`.
fn stays_inside(folder: &Path, path: &Path) -> Result<(), BuildError> {
    if path.symlink_metadata().is_err() {
        return Ok(());
    }
    let inside = match (folder.canonicalize(), path.canonicalize()) {
        (Ok(folder), Ok(target)) => target.starts_with(folder),
        _ => false,
    };
    if inside {
        return Ok(());
    }
    Err(BuildError {
        code: "manifest.outside",
        file: path.to_path_buf(),
        message: "a symbolic link leads out of the spore's folder; put the file itself here"
            .to_string(),
    })
}

/// [`stays_inside`] for every file a workflow folder is always read from, its child
/// workflows' included. The files its settings name are held to the same rule by the
/// build (spec/dot.md §4).
fn workflow_stays_inside(folder: &Path, workflow: &Path) -> Result<(), BuildError> {
    let children = closure::children(workflow).into_iter();
    let children = children.map(|name| closure::child_folder(workflow, &name));
    for dir in std::iter::once(workflow.to_path_buf()).chain(children) {
        for file in [DOT_FILE, SETTINGS_FILE] {
            stays_inside(folder, &dir.join(file))?;
        }
    }
    Ok(())
}

/// [`stays_inside`] for every file an action folder is always read from: with a
/// `workflow` binding, a workflow's too.
pub(crate) fn action_stays_inside(folder: &Path, action: &Path) -> Result<(), BuildError> {
    stays_inside(folder, &action.join(manifest::ACTION_FILE))?;
    workflow_stays_inside(folder, action)
}

/// Checks the author manifest `folder` holds (spec/spore.md §1 and §2); `None` when it
/// holds none. The folders the manifest exports are not checked, only that they are
/// there.
///
/// A spore is often someone else's, and a report quotes the lines it is about. So a
/// manifest, or a file an exported workflow is read from, that a symbolic link leads out
/// of `folder` is an error before anything of it is read into a report.
pub fn check_manifest(folder: &Path) -> Option<Result<CheckedManifest, BuildError>> {
    check_manifest_on(folder, false)
}

/// [`check_manifest`], of a folder that was unpacked from a spore artifact or not.
pub(crate) fn check_manifest_on(
    folder: &Path,
    unpacked: bool,
) -> Option<Result<CheckedManifest, BuildError>> {
    let file = manifest_in(folder)?;
    let root = file.parent().unwrap_or(Path::new("")).to_path_buf();
    Some(read_manifest(folder, &file, root, unpacked))
}

fn read_manifest(
    folder: &Path,
    file: &Path,
    root: PathBuf,
    unpacked: bool,
) -> Result<CheckedManifest, BuildError> {
    // The rule is the spore root's, however the spore was named; a project's `.spore` is
    // itself inside the project.
    let spore = folder.join(&root);
    stays_inside(folder, &spore)?;
    stays_inside(&spore, &folder.join(file))?;
    let text = read_file(&folder.join(file))?;
    let absolute = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
    let read = manifest::read(&text, &absolute.join(&root), unpacked);
    let names = |at: &str| -> Vec<String> {
        let list = read.value.as_ref().and_then(|v| v.pointer(at)?.as_array());
        let names = list.into_iter().flatten().filter_map(|v| v.as_str());
        let mut names: Vec<String> = names.map(String::from).collect();
        names.sort();
        names.dedup();
        names
    };
    let there = |kind: &str, file: &str| -> Vec<String> {
        let exports = folder.join(&root).join(kind);
        let mut names = names(&format!("/exports/{kind}"));
        names.retain(|n| manifest::is_label(n, 64) && exports.join(n).join(file).is_file());
        names
    };
    let workflows = there(WORKFLOWS_DIR, DOT_FILE);
    let actions = there(manifest::ACTIONS_DIR, manifest::ACTION_FILE);
    let name = read
        .value
        .as_ref()
        .and_then(|v| v.pointer("/spore/name")?.as_str().map(String::from))
        .unwrap_or_else(|| folder_name(folder));
    let report = Report::new(
        folder.display().to_string(),
        name,
        String::new(),
        text,
        read.value,
        read.spans,
        read.found.list,
    )
    .of_file(file.display().to_string());
    for name in &workflows {
        workflow_stays_inside(&spore, &spore.join(WORKFLOWS_DIR).join(name))?;
    }
    for name in &actions {
        action_stays_inside(&spore, &spore.join(manifest::ACTIONS_DIR).join(name))?;
    }
    Ok(CheckedManifest {
        report,
        manifest: read.manifest,
        root,
        workflows,
        actions,
    })
}

/// Whether the file has any execute bit, as git records it.
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

/// What checking a folder gives: every diagnostic, and the build when no problem
/// stopped it.
#[derive(Debug)]
pub struct Checked {
    pub report: Report,
    pub built: Option<Built>,
    /// The package the folder would give, problems and all, with `format` as the
    /// settings give it; `None` when either file cannot be read as a whole. For tests
    /// that show the kernel refuses what the build reports.
    pub draft: Option<Value>,
}

/// Checks the folder and builds it when nothing is wrong. Only a folder that cannot be
/// read at all (a missing `workflow.dot` or `settings.json`) is an error; everything
/// else is in the report.
///
/// Each child workflow in `workflows/` of the folder is checked as a folder of its
/// own, in the root's context, and its report is a child of the root's. The package
/// carries every child under `workflows`, and the artifact seals each child's files
/// under `workflows/<name>/` (spec/dot.md §1 and §5, spec/artifact.md §2).
///
/// A child folder checked by itself (`<root>/workflows/<name>`, inside a root folder)
/// is checked in its root's closure, so it may run the other children, and its package
/// carries the children it reaches, as the child run's package does.
pub fn check(folder: &Path, machine: &Machine) -> Result<Checked, BuildError> {
    check_in(folder, machine, &link::Stack::at(folder))
}

/// What the root folder and each of its children link.
fn links_of(
    root: &Path,
    machine: &Machine,
    stack: &link::Stack,
) -> Result<BTreeMap<closure::Def, link::Links>, BuildError> {
    let spore = link::spore_root(root);
    let children = closure::children(root).into_iter().map(Some);
    let mut links = BTreeMap::new();
    for def in std::iter::once(None).chain(children) {
        let folder = match &def {
            None => root.to_path_buf(),
            Some(name) => closure::child_folder(root, name),
        };
        let settings = std::fs::read_to_string(folder.join(SETTINGS_FILE)).unwrap_or_default();
        // Settings that are not JSON link nothing; the folder's own check says so.
        let value: Value = serde_json::from_str(&settings).unwrap_or_default();
        let mut own = link::links(spore.as_deref(), &value, machine, stack)?;
        own.keep_clear_of(&closure::children(root));
        links.insert(def, own);
    }
    Ok(links)
}

/// [`check`], while the actions of `stack` are being linked.
pub(crate) fn check_in(
    folder: &Path,
    machine: &Machine,
    stack: &link::Stack,
) -> Result<Checked, BuildError> {
    if let Some((root, name)) = closure::root_of(folder) {
        return check_child(&root, &name, machine, stack);
    }
    let links = links_of(folder, machine, stack)?;
    let closure = closure::Closure::read(folder, &folder_name(folder), &links);
    let mut root = check_folder(folder, machine, &closure, None, &links[&None])?;
    let mut packages = Map::new();
    let mut drafts = Map::new();
    let mut files: BTreeMap<(String, Option<Owner>), File> = BTreeMap::new();
    let mut every_child_built = true;
    let mut foreign = link::Foreign::new();
    for name in closure.children.keys() {
        let child_folder = closure::child_folder(folder, name);
        let own = &links[&Some(name.clone())];
        let child = check_folder(&child_folder, machine, &closure, Some(name), own)?;
        let within = format!("{}/{name}", closure::WORKFLOWS_DIR);
        root.report.add_child(&within, child.report);
        if let Some(mut draft) = child.draft {
            // A child's own children are not read: the draft says they are there.
            if closure.children[name].nested {
                draft["workflows"] = Value::Object(Map::new());
            }
            drafts.insert(name.clone(), draft);
        }
        match child.built {
            Some(built) => {
                foreign.extend(link::inside(name, built.foreign));
                packages.insert(name.clone(), built.package);
                // The child's files, under its folder, each with the child's own owner:
                // a child run takes the files of its own steps and actions from there.
                for file in built.files {
                    let path = format!("{within}/{}", file.path);
                    files
                        .entry((path.clone(), file.owner.clone()))
                        .or_insert(File { path, ..file });
                }
            }
            None => every_child_built = false,
        }
    }
    // The workflows linked actions run join the children, whichever folder links them.
    for linked in links.values().flat_map(|l| l.actions.values()) {
        foreign.extend(linked.foreign.iter().cloned());
        link::join(&mut packages, linked)?;
        link::join(&mut drafts, linked)?;
        for file in &linked.workflow_files {
            let key = (file.path.clone(), file.owner.clone());
            files.entry(key).or_insert_with(|| file.clone());
        }
    }
    if !packages.is_empty() || !closure.children.is_empty() {
        if let Some(draft) = &mut root.draft {
            draft["workflows"] = Value::Object(drafts);
        }
        if !every_child_built {
            root.built = None;
        }
        if let Some(built) = &mut root.built {
            built.package["workflows"] = Value::Object(packages);
            built.foreign.extend(foreign);
            // A file the root names itself is its entry already.
            let own: BTreeSet<String> = built
                .files
                .iter()
                .filter(|f| f.owner.is_none())
                .map(|f| f.path.clone())
                .collect();
            built
                .files
                .extend(files.into_values().filter(|f| !own.contains(&f.path)));
            // By path, then owner (spec/artifact.md §2), as the root's own are.
            built
                .files
                .sort_by(|a, b| (&a.path, &a.owner).cmp(&(&b.path, &b.owner)));
        }
    }
    Ok(root)
}

/// Checks the child `name` of `root` alone: its own report, and its package with the
/// children it reaches under `workflows`; no package when one of those does not build.
fn check_child(
    root: &Path,
    name: &str,
    machine: &Machine,
    stack: &link::Stack,
) -> Result<Checked, BuildError> {
    let links = links_of(root, machine, stack)?;
    let closure = closure::Closure::read(root, &folder_name(root), &links);
    let mut checked = check_folder(
        &closure::child_folder(root, name),
        machine,
        &closure,
        Some(name),
        &links[&Some(name.to_string())],
    )?;
    let Some(built) = &checked.built else {
        return Ok(checked);
    };
    let mut packages = Map::new();
    let mut files = Vec::new();
    let mut every_one_built = true;
    let mut frontier = closure::calls(&built.package);
    let mut reached = vec![name.to_string()];
    while let Some(next) = frontier.pop() {
        if packages.contains_key(&next) || next == name || !closure.children.contains_key(&next) {
            continue;
        }
        let folder = closure::child_folder(root, &next);
        let own = &links[&Some(next.clone())];
        let sibling = check_folder(&folder, machine, &closure, Some(&next), own)?;
        reached.push(next.clone());
        // Its problems are the child's too: the child does not build without it. It
        // is shown beside the child's own folder, at `../<name>`.
        checked
            .report
            .add_child(&format!("../{next}"), sibling.report);
        match sibling.built {
            Some(sibling) => {
                frontier.extend(closure::calls(&sibling.package));
                // Its files under its folder with its own owners, as the root's build
                // seals them, so a child run of it gets its step files.
                let within = format!("{}/{next}", closure::WORKFLOWS_DIR);
                files.extend(sibling.files.into_iter().map(|file| File {
                    path: format!("{within}/{}", file.path),
                    ..file
                }));
                packages.insert(next, sibling.package);
            }
            None => {
                every_one_built = false;
                packages.insert(next, Value::Null);
            }
        }
    }
    if !every_one_built {
        checked.built = None;
        return Ok(checked);
    }
    for linked in reached
        .into_iter()
        .filter_map(|name| links.get(&Some(name)))
        .flat_map(|l| l.actions.values())
    {
        link::join(&mut packages, linked)?;
        files.extend(linked.workflow_files.iter().cloned());
    }
    if let (Some(built), false) = (&mut checked.built, packages.is_empty()) {
        built.package["workflows"] = Value::Object(packages);
        built.files.extend(files);
        // By path, then owner (spec/artifact.md §2).
        built
            .files
            .sort_by(|a, b| (&a.path, &a.owner).cmp(&(&b.path, &b.owner)));
        built
            .files
            .dedup_by(|a, b| (&a.path, &a.owner) == (&b.path, &b.owner));
    }
    Ok(checked)
}

/// Checks one folder of the closure: the root (`here` is `None`), or the child `here`.
fn check_folder(
    folder: &Path,
    machine: &Machine,
    closure: &closure::Closure,
    here: Option<&str>,
    links: &link::Links,
) -> Result<Checked, BuildError> {
    let dot_path = folder.join(DOT_FILE);
    let settings_path = folder.join(SETTINGS_FILE);
    let dot_text = read_file(&dot_path)?;
    let settings_text = read_file(&settings_path)?;
    let own_name = folder_name(folder);
    let mut found = diagnostic::Found::default();
    found.phase(diagnostic::Phase::Dot);
    // The checks and the report see each linked action as if it were written here.
    let parsed: Result<Value, serde_json::Error> = serde_json::from_str(&settings_text);
    let parsed = parsed.map(|value| link::expand(&value, links));
    // A fix for a missing or unknown dialect writes the one the settings' format
    // names, else the newest.
    let preferred = parsed
        .as_ref()
        .ok()
        .and_then(|v| v.get("format"))
        .and_then(Value::as_str)
        .and_then(Dialect::for_format)
        .unwrap_or(Dialect::NEWEST);
    let read = dot::read(&dot_text, &own_name, preferred, &mut found);
    let spans = parsed
        .as_ref()
        .ok()
        .map(|_| spans::Spans::scan(&settings_text, canonical::MAX_DEPTH));
    let graph = match &read {
        dot::Read::Graph(graph) => Some(&**graph),
        _ => None,
    };
    let workflow = graph.map_or(own_name, |g| g.name.clone());
    let mut built = None;
    let mut draft = None;
    let mut files = BTreeMap::new();
    if !matches!(read, dot::Read::Stop) {
        match &parsed {
            Err(e) => {
                found.phase(diagnostic::Phase::Settings);
                let (line, col) = json_error_spot(&settings_text, e);
                found.push(diagnostic::Diagnostic::new(
                    "settings.not-json",
                    diagnostic::At::settings_text(line, col, 1),
                ));
            }
            Ok(value) => {
                let spans = spans.as_ref().expect("scanned with the parse");
                let mut checks = checks::Checks::new(
                    folder,
                    &dot_text,
                    graph,
                    value,
                    spans,
                    &settings_text,
                    &mut found,
                    machine,
                    closure,
                    here,
                    links,
                );
                checks.run();
                let package = graph.map(|g| checks.package(g));
                draft = package.clone().map(|mut p| {
                    if let Some(format) = value.get("format").filter(|f| f.is_string()) {
                        p["format"] = format.clone();
                    }
                    p
                });
                files = checks.files.into_inner();
                let problems = found.list.iter().any(|d| {
                    catalogue::catalogue()
                        .get(d.code)
                        .is_none_or(|e| e.severity == Severity::Problem)
                });
                if let (false, Some(package)) = (problems, package) {
                    built = Some(package);
                }
            }
        }
    }
    let dialect = graph.map_or(preferred, |g| g.dialect);
    let built = built.map(|package| {
        for (name, path, text) in [
            (DOT_FILE, &dot_path, &dot_text),
            (SETTINGS_FILE, &settings_path, &settings_text),
        ] {
            let file = File {
                path: name.to_string(),
                kind: EntryKind::Source,
                owner: None,
                executable: executable(path),
                bytes: text.clone().into_bytes(),
                step_path: None,
                origin: path.clone(),
                foreign: false,
            };
            files.insert((name.to_string(), None), file);
        }
        Built {
            package,
            files: std::mem::take(&mut files).into_values().collect(),
            dialect,
            foreign: links.foreign(),
            folder: folder.to_path_buf(),
        }
    });
    let report = Report::new(
        folder.display().to_string(),
        workflow,
        dot_text,
        settings_text,
        parsed.ok(),
        spans,
        found.list,
    );
    Ok(Checked {
        report,
        built,
        draft,
    })
}

/// Where a JSON parse error is, as a line of the text and a column in characters: an
/// error at the end of the file is placed at the end of its last line.
fn json_error_spot(text: &str, e: &serde_json::Error) -> (usize, usize) {
    let lines = spans::Lines::new(text);
    let count = lines.count().max(1);
    if e.line() > count || e.line() == 0 {
        return (count, lines.line(count).chars().count() + 1);
    }
    let line = lines.line(e.line());
    let byte = e.column().saturating_sub(1).min(line.len());
    let byte = (0..=byte)
        .rev()
        .find(|b| line.is_char_boundary(*b))
        .unwrap_or(0);
    (e.line(), line[..byte].chars().count() + 1)
}

/// Builds the folder into its package and the files it declares, without looking at
/// the machine. A folder with problems is `workflow.invalid`, with one line per
/// problem.
pub fn build(folder: &Path) -> Result<Built, BuildError> {
    let checked = check(folder, &Machine::unchecked())?;
    checked.built.ok_or_else(|| BuildError {
        code: "workflow.invalid",
        file: folder.to_path_buf(),
        message: checked.report.short().trim_end().to_string(),
    })
}

/// `name`: W02 of spec/kernel.md.
pub(crate) fn is_name(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Node IDs: W03 of spec/kernel.md.
pub(crate) fn is_node_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Outcomes: `[a-z0-9][a-z0-9-]{0,63}`.
pub(crate) fn is_outcome(s: &str) -> bool {
    let lower = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (1..=64).contains(&s.len())
        && s.bytes().next().is_some_and(lower)
        && s.bytes().all(|b| lower(b) || b == b'-')
}

// ---------------------------------------------------------------------------
// The catalogue's examples, and the help page of each code
// ---------------------------------------------------------------------------

/// Every file under `catalogue/examples/` and `catalogue/fixed/`, by path.
pub mod examples {
    include!(concat!(env!("OUT_DIR"), "/catalogue_files.rs"));

    /// The files of one example or fixed folder (`examples/<name>` or
    /// `fixed/<code>`), by their path inside it.
    pub fn folder(prefix: &str) -> Vec<(&'static str, &'static [u8])> {
        let prefix = format!("{prefix}/");
        FILES
            .iter()
            .filter_map(|(path, bytes)| path.strip_prefix(prefix.as_str()).map(|p| (p, *bytes)))
            .collect()
    }
}

/// A folder written to a temporary directory, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str, files: &[(&str, &[u8])]) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("spore-explain-{}-{n}", std::process::id()));
        let dir = root.join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&dir)?;
        for (path, bytes) in files {
            let target = dir.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(target, bytes)?;
        }
        Ok(Self(root))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A file of a fixed folder (`catalogue/fixed/<code>/`) listing the paths, folders or
/// files, one per line, that the fix removes from the example.
pub const REMOVED: &str = ".removed";

/// A code's example, checked: the example's name, its report, the block of the code
/// itself, and the fix as a diff between the example and its fixed folder.
pub struct Example {
    pub name: String,
    pub report: Report,
    pub block: String,
    pub diff: String,
}

/// The report of an example folder, a workflow's or a spore's, on the examples'
/// machine.
pub fn example_report(folder: &Path) -> Option<Report> {
    if is_action(folder) {
        let checked = action::check(folder, &Machine::examples()).ok()?;
        return Some(checked.report);
    }
    match check_manifest(folder) {
        Some(checked) => checked.ok().map(|c| c.report),
        None => check(folder, &Machine::examples()).ok().map(|c| c.report),
    }
}

/// Checks the example of `code` as `spore validate <example>` would show it; `None`
/// for a code with no example.
pub fn example(code: &str) -> Option<Example> {
    let entry = catalogue::catalogue().get(code)?;
    let name = entry.example.clone()?;
    let wrong = examples::folder(&format!("examples/{name}"));
    let scratch = Scratch::new(&name, &wrong).ok()?;
    let mut report = example_report(&scratch.0.join(&name))?;
    report.set_folder(name.clone());
    let block = report.block_of(code).unwrap_or_default();
    let fixed = examples::folder(&format!("fixed/{code}"));
    let mut diff = String::new();
    for (path, after) in &fixed {
        if *path == REMOVED {
            for removed in String::from_utf8_lossy(after).lines() {
                diff.push_str(&format!("{name}/{removed}: removed\n"));
            }
            continue;
        }
        let before = wrong
            .iter()
            .find(|(p, _)| p == path)
            .map_or(&b""[..], |(_, b)| *b);
        if before == *after {
            continue;
        }
        let (before, after) = (
            String::from_utf8_lossy(before),
            String::from_utf8_lossy(after),
        );
        diff.push_str(&format!("{name}/{path}:\n"));
        diff.push_str(&edit::line_diff(&before, &after));
    }
    Some(Example {
        name,
        report,
        block,
        diff,
    })
}

/// What an entry's severity means, for its help page.
fn severity(entry: &catalogue::Entry) -> &'static str {
    match entry.severity {
        Severity::Problem
            if entry.code.starts_with("manifest.") || entry.code.starts_with("shared-action.") =>
        {
            "A problem: the spore does not build, and nothing runs."
        }
        Severity::Problem => "A problem: the workflow does not build, and nothing runs.",
        Severity::Warning => {
            "A warning: the workflow still builds and runs; `spore validate --strict` fails on it."
        }
    }
}

/// The help page of a code, as `spore explain <code>` prints it.
pub fn explain(code: &str) -> Option<String> {
    let entry = catalogue::catalogue().get(code)?;
    let mut out = format!(
        "{}: {} ({})\n\n{}\n",
        entry.code,
        entry.title,
        entry.severity.as_str(),
        severity(entry)
    );
    if let Some(explanation) = &entry.explanation {
        out.push_str(&format!("\n{}\n", explanation.trim()));
    }
    match example(code) {
        Some(ex) => {
            out.push_str(&format!(
                "\nFor example, `spore validate {}` reports:\n\n{}",
                ex.name, ex.block
            ));
            if !ex.diff.is_empty() {
                out.push_str(&format!("\nThe fix changes:\n\n{}", ex.diff));
            }
        }
        None => out.push_str(&format!("\n{}\nTo fix: {}\n", entry.message, entry.fix)),
    }
    Some(out)
}

/// The help page of a code as Markdown, for `docs/codes/<code>.md`.
pub fn page(code: &str) -> Option<String> {
    let entry = catalogue::catalogue().get(code)?;
    let mut out = format!(
        "# `{}`: {}\n\n<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->\n\n{}\n",
        entry.code,
        entry.title,
        severity(entry)
    );
    if let Some(explanation) = &entry.explanation {
        out.push_str(&format!("\n{}\n", explanation.trim()));
    }
    match example(code) {
        Some(ex) => {
            out.push_str(&format!(
                "\n## Example\n\n`spore validate {}` reports:\n\n```text\n{}```\n",
                ex.name, ex.block
            ));
            if !ex.diff.is_empty() {
                out.push_str(&format!("\nThe fix changes:\n\n```text\n{}```\n", ex.diff));
            }
            out.push_str(&format!(
                "\nThe example folder is [`catalogue/examples/{0}`](../../crates/runspore-build/catalogue/examples/{0}).\n",
                ex.name
            ));
        }
        None => out.push_str(&format!("\n{}\n\nTo fix: {}\n", entry.message, entry.fix)),
    }
    Some(out)
}

/// The index of every code's page, for `docs/codes/README.md`.
pub fn index() -> String {
    let mut out = String::from(
        "# Validation codes\n\n<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->\n\nEvery problem and warning `spore validate` can report, with its help page. `spore explain <code>` prints the same page. The [validation guide](../validation.md) walks through one workflow, broken and fixed.\n\n| Code | Severity | Title |\n| --- | --- | --- |\n",
    );
    let mut entries: Vec<&catalogue::Entry> = catalogue::catalogue().entries.iter().collect();
    entries.sort_by(|a, b| a.code.cmp(&b.code));
    for e in entries {
        out.push_str(&format!(
            "| [`{0}`]({0}.md) | {1} | {2} |\n",
            e.code,
            e.severity.as_str(),
            e.title.replace('|', "\\|")
        ));
    }
    out
}
