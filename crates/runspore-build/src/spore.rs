//! A whole spore (spec/spore.md §5): checked with everything it exports, sealed into one
//! file as its author wrote it, and read back; and what it may do on a computer, worked
//! out from its bindings (§7).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use runspore_types::artifact::{
    SporeArtifact, SporeDependency, SporeEntry, SporeExports, SporeManifest, SporeName,
    SPORE_FORMAT,
};
use runspore_types::digest;
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::link::Located;
use crate::manifest::{Dependency, Manifest, Source, ACTIONS_DIR, MANIFEST_FILE};
use crate::{
    action, check, check_manifest_on, encode_artifact, BuildError, Built, File, Machine, Report,
    Severity, WORKFLOWS_DIR,
};

/// The address of the official registry, where a dependency that names none comes from.
pub const OFFICIAL_REGISTRY: &str = "https://github.com/Web-tree/runspore-registry";

/// What a program name given only at run time is listed as.
pub const ANY: &str = "*";

/// What a spore may do on the computer of whoever installs it. Each list is sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Allows {
    /// Programs it runs, each an `argv[0]`; [`ANY`] for one chosen at run time.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub programs: BTreeSet<String>,
    /// What its step runners are granted.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub sockets: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub folders: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub write_folders: BTreeSet<String>,
    /// The labels of its `external` actions; empty for one any actor may claim.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub actors: BTreeSet<String>,
}

impl Allows {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Adds what the actions of a package do, those of the workflows it carries included.
    fn add_package(&mut self, package: &Value) {
        for action in values(package.get("actions")) {
            self.add_action(action);
        }
        for child in values(package.get("workflows")) {
            self.add_package(child);
        }
    }

    fn add_action(&mut self, action: &Value) {
        let programs = ["probe", "watch", "stop"].map(|p| format!("/async/{p}/command/argv"));
        let argvs = std::iter::once("/argv").chain(programs.iter().map(String::as_str));
        for argv in argvs.filter_map(|at| action.pointer(at)) {
            let program = argv.get(0).and_then(Value::as_str).unwrap_or(ANY);
            self.programs.insert(program.to_string());
        }
        let granted = |kind: &str| {
            let list = action.pointer(&format!("/grants/{kind}"));
            let list = list.and_then(Value::as_array).into_iter().flatten();
            let names = list.filter_map(|v| v.as_str().map(String::from));
            names.collect::<Vec<_>>()
        };
        self.programs.extend(granted("programs"));
        self.sockets.extend(granted("sockets"));
        self.folders.extend(granted("folders"));
        self.write_folders.extend(granted("writeFolders"));
        if action.get("kind").and_then(Value::as_str) == Some("external") {
            let actor = action.get("actor").and_then(Value::as_str);
            self.actors.insert(actor.unwrap_or_default().to_string());
        }
    }
}

fn values(object: Option<&Value>) -> impl Iterator<Item = &Value> {
    let object = object.and_then(Value::as_object);
    object.into_iter().flat_map(Map::values)
}

/// A spore with nothing wrong in it.
#[derive(Debug)]
pub struct Spore {
    pub manifest: Manifest,
    /// Each exported workflow.
    pub workflows: BTreeMap<String, Built>,
    /// Each exported action's signature, its schemas in package form.
    pub signatures: BTreeMap<String, Value>,
    pub allows: Allows,
    /// Every file of the spore an export is read from, and `spore.toml`, by path from the
    /// spore root.
    files: BTreeMap<String, File>,
}

/// Where the dependencies of the spore in `folder` are, by the key its manifest has for
/// each: every one that can be found.
pub fn dependencies(folder: &Path, machine: &Machine) -> BTreeMap<String, Located> {
    let Some(file) = crate::manifest_in(folder) else {
        return BTreeMap::new();
    };
    let root = folder.join(file.parent().unwrap_or(Path::new("")));
    crate::link::dependencies(&root, machine)
}

/// What checking a spore with its exports gives.
#[derive(Debug)]
pub struct CheckedSpore {
    /// The manifest's report, with each export's below it.
    pub report: Report,
    pub spore: Option<Spore>,
}

/// Checks the spore in `folder`, a spore root or a project, and everything it exports;
/// `None` when there is no author manifest.
pub fn check_spore(folder: &Path, machine: &Machine) -> Option<Result<CheckedSpore, BuildError>> {
    Some(
        check_manifest_on(folder, machine.unpacked)?
            .and_then(|checked| exports(folder, checked, machine)),
    )
}

fn exports(
    folder: &Path,
    checked: crate::CheckedManifest,
    machine: &Machine,
) -> Result<CheckedSpore, BuildError> {
    let root = folder.join(&checked.root);
    let machine = &machine.clone().exporting();
    let mut report = checked.report;
    let (mut workflows, mut signatures) = (BTreeMap::new(), BTreeMap::new());
    let (mut allows, mut files) = (Allows::default(), Vec::new());
    for name in &checked.workflows {
        let within = checked.root.join(WORKFLOWS_DIR).join(name);
        let export = check(&folder.join(&within), machine)?;
        report.add_child(&within.display().to_string(), export.report);
        if let Some(built) = export.built {
            allows.add_package(&built.package);
            files.extend(built.files.iter().cloned());
            workflows.insert(name.clone(), built);
        }
    }
    for name in &checked.actions {
        let within = checked.root.join(ACTIONS_DIR).join(name);
        let export = action::check(&folder.join(&within), machine)?;
        report.add_child(&within.display().to_string(), export.report);
        if let Some(shared) = export.shared {
            signatures.insert(name.clone(), signature(&shared));
            allows.add_action(&shared.action);
            files.extend(shared.files);
            if let Some(built) = shared.workflow {
                allows.add_package(&built.package);
                files.extend(built.files);
            }
        }
    }
    let manifest = checked.manifest.filter(|_| report.problems() == 0);
    let Some(manifest) = manifest else {
        return Ok(CheckedSpore {
            report,
            spore: None,
        });
    };
    let sources = manifest.dependencies.values().filter_map(|d| match d {
        Dependency::Source(source) => source.path.as_ref(),
        Dependency::Requirement(_) => None,
    });
    let locals: Vec<PathBuf> = sources.map(|path| real(&root.join(path))).collect();
    let mut held = BTreeMap::new();
    for file in files {
        // A local spore's files are its own release's, wherever it sits.
        let local = locals.iter().any(|l| inside(l, &file.origin).is_some());
        if let (Some(path), false) = (inside(&root, &file.origin), local) {
            held.insert(path, file);
        }
    }
    let path = root.join(MANIFEST_FILE);
    held.insert(
        MANIFEST_FILE.to_string(),
        File {
            path: MANIFEST_FILE.to_string(),
            kind: crate::EntryKind::Source,
            owner: None,
            executable: false,
            bytes: crate::read_file(&path)?.into_bytes(),
            step_path: None,
            origin: path,
        },
    );
    Ok(CheckedSpore {
        report,
        spore: Some(Spore {
            manifest,
            workflows,
            signatures,
            allows,
            files: held,
        }),
    })
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// `path` from `root`, with `/` between its parts, both as they are written: a file
/// reached through a link inside the spore keeps the path its author gave it.
fn inside(root: &Path, path: &Path) -> Option<String> {
    let absolute = |p: &Path| std::path::absolute(p).ok();
    let path = absolute(path)?;
    let parts = path.strip_prefix(absolute(root)?).ok()?.components();
    let parts: Option<Vec<&str>> = parts.map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

/// An action's signature as a registry keeps it: every field, its schemas in package form.
fn signature(shared: &crate::link::Shared) -> Value {
    let mut signature = json!({"effect": shared.action["effect"], "outcomes": shared.outcomes});
    let mut put = |field: &str, schema: Option<Value>| {
        if let Some(schema) = schema {
            signature[field] = schema;
        }
    };
    put("inputSchema", shared.input_schema.clone());
    put("paramsSchema", shared.params_schema.clone());
    let schemas = &shared.schemas;
    let schemas = (!schemas.is_empty()).then(|| Value::Object(schemas.clone()));
    put("outputSchemas", schemas);
    signature
}

/// A sealed spore artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedSpore {
    pub bytes: Vec<u8>,
    pub manifest: SporeManifest,
}

impl SealedSpore {
    /// `<name>-<version>.spore.wasm`, without the publisher.
    pub fn file_name(&self) -> String {
        let SporeName { name, version } = &self.manifest.spore;
        let name = name.rsplit('/').next().unwrap_or(name);
        format!("{name}-{version}.spore.wasm")
    }
}

impl Spore {
    /// Seals the spore into one file. The same files always give the same bytes.
    pub fn seal(&self, folder: &Path) -> Result<SealedSpore, BuildError> {
        let refuse = |code, message: String| BuildError {
            code,
            file: folder.join(MANIFEST_FILE),
            message,
        };
        let about = self.manifest.spore.as_ref();
        let (Some(name), Some(version)) = (
            about.map(|a| a.name.clone()),
            about.and_then(|a| a.version.clone()),
        ) else {
            return Err(refuse(
                "manifest.not-a-release",
                "a spore is built into one file under its name and version: give both in [spore]"
                    .into(),
            ));
        };
        let mut dependencies = Vec::new();
        for (key, dependency) in &self.manifest.dependencies {
            let source = match dependency {
                Dependency::Requirement(version) => Source {
                    version: Some(version.clone()),
                    ..Source::default()
                },
                Dependency::Source(source) => source.clone(),
            };
            let Some(requirement) = source.version else {
                return Err(refuse(
                    "publish.path-dependency",
                    format!(
                        "{key:?} is only a path, which means nothing elsewhere: publish it, and add its version"
                    ),
                ));
            };
            let registries = &self.manifest.registries;
            let registry = source.registry.and_then(|alias| registries.get(&alias));
            dependencies.push(SporeDependency {
                key: key.clone(),
                name: source.spore.unwrap_or_else(|| key.clone()),
                requirement,
                registry: registry.map_or(OFFICIAL_REGISTRY.to_string(), String::clone),
            });
        }
        let sorted = |names: &[String]| {
            let mut names = names.to_vec();
            names.sort();
            names
        };
        let manifest = SporeManifest {
            format: SPORE_FORMAT.to_string(),
            spore: SporeName { name, version },
            exports: SporeExports {
                workflows: sorted(&self.manifest.exports.workflows),
                actions: sorted(&self.manifest.exports.actions),
            },
            dependencies,
            entries: self
                .files
                .iter()
                .map(|(path, file)| SporeEntry {
                    path: path.clone(),
                    digest: digest::blob(&file.bytes),
                    executable: file.executable,
                })
                .collect(),
        };
        let mut blobs: BTreeMap<String, &[u8]> = BTreeMap::new();
        for (entry, file) in manifest.entries.iter().zip(self.files.values()) {
            blobs.insert(entry.digest.clone(), &file.bytes);
        }
        let blobs: Vec<(String, &[u8])> = blobs.into_iter().collect();
        let bytes = encode_artifact(&manifest.encode(), &blobs)
            .map_err(|message| refuse("artifact.encode", message))?;
        Ok(SealedSpore { bytes, manifest })
    }
}

/// Writes every file of a spore artifact into `folder`, which must not exist yet.
pub fn unpack(artifact: &SporeArtifact, folder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(folder.parent().unwrap_or(Path::new("")))?;
    std::fs::create_dir(folder)?;
    for entry in &artifact.manifest.entries {
        // The manifest's paths were checked when it was read: none leads out.
        let target: PathBuf = folder.join(&entry.path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, &artifact.files[&entry.path])?;
        if entry.executable {
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(())
}

/// Whether any diagnostic of `report` stops a build.
pub fn stops(report: &Report, strict: bool) -> bool {
    let any = |severity| report.every().iter().any(|(_, r)| r.severity == severity);
    any(Severity::Problem) || (strict && any(Severity::Warning))
}
