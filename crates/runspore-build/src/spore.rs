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
use serde_json::{json, Value};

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

    /// Adds what the spore's own actions in a built workflow do, those of the workflows it
    /// carries included. Another spore's are asked about with that spore.
    fn add_workflow(&mut self, built: &Built) {
        let mut add = |at: Option<&String>, package: &Value| {
            let actions = package.get("actions").and_then(Value::as_object);
            for (id, action) in actions.into_iter().flatten() {
                if !built.foreign.contains(&(at.cloned(), id.clone())) {
                    self.add_action(action);
                }
            }
        };
        add(None, &built.package);
        let children = built.package.get("workflows").and_then(Value::as_object);
        for (name, child) in children.into_iter().flatten() {
            add(Some(name), child);
        }
    }

    /// Whether `agreed`, as a lock has it, covers all of this.
    pub fn within(&self, agreed: &crate::link::Allowed) -> bool {
        self.by_kind().iter().all(|(kind, items)| {
            let agreed = agreed.get(kind).map_or(&[][..], Vec::as_slice);
            // Any program was agreed to, so each one was.
            let any = kind == "programs" && agreed.iter().any(|a| a == ANY);
            any || items.iter().all(|item| agreed.contains(item))
        })
    }

    /// The lists that are not empty, by kind, as a lock has them.
    pub fn by_kind(&self) -> crate::link::Allowed {
        let value = serde_json::to_value(self).unwrap_or_default();
        serde_json::from_value(value).unwrap_or_default()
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
            allows.add_workflow(&built);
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
                allows.add_workflow(&built);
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
    let mut held = BTreeMap::new();
    // Another spore's files are its own release's, wherever it sits.
    for file in files.into_iter().filter(|file| !file.foreign) {
        if let Some(path) = inside(&root, &file.origin) {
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
            foreign: false,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_agreed_to_covers_less_and_not_more() {
        let wants = |programs: &[&str], folders: &[&str]| Allows {
            programs: programs.iter().map(|p| p.to_string()).collect(),
            folders: folders.iter().map(|f| f.to_string()).collect(),
            ..Allows::default()
        };
        let agreed = wants(&["git", "sh"], &["."]).by_kind();
        assert!(wants(&["sh"], &["."]).within(&agreed));
        assert!(wants(&[], &[]).within(&agreed));
        assert!(!wants(&["curl"], &[]).within(&agreed));
        assert!(!wants(&[ANY], &[]).within(&agreed));
        assert!(!wants(&[], &["/"]).within(&agreed));
        // Any program covers each, and no folder.
        let any = wants(&[ANY], &[]).by_kind();
        assert!(wants(&["curl", "sh", ANY], &[]).within(&any));
        assert!(!wants(&["sh"], &["."]).within(&any));
    }
}
