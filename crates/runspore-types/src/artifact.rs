//! Workflow artifacts (`spec/artifact.md`): the manifest, its entry-path rules, and a
//! loaded artifact as the host keeps it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::canonical;
use crate::digest::Digest;

/// The manifest format of an artifact that links no shared action.
pub const FORMAT: &str = "runspore.artifact/0.1";
/// The manifest format of an artifact that does: its entries may carry `as`.
pub const FORMAT_0_2: &str = "runspore.artifact/0.2";
/// Where a workflow's folder in the artifact holds the files of the shared actions it
/// links: `.linked/<action>/<path in the action's folder>`.
pub const LINKED: &str = ".linked/";
/// The DOT dialects an artifact of this version is built from, oldest first.
pub const DIALECTS: [&str; 2] = ["runspore/0.2", "runspore/0.3"];
/// The dialect of a `runspore.workflow/0.2` package.
pub const DIALECT: &str = DIALECTS[0];
/// The dialect of a `runspore.workflow/0.3` package.
pub const DIALECT_0_3: &str = DIALECTS[1];

/// The canonical JSON a component's `manifest()` returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: String,
    pub dialect: String,
    pub name: String,
    /// The package digest; `blob(main)` returns the package bytes.
    pub main: Digest,
    /// Sorted by `path`, then owner. A file two owners name is an entry of each.
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub digest: Digest,
    pub kind: EntryKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<Owner>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub executable: bool,
    /// 0.2, on a linked action's `asset`: its path in the step files, the one it has in
    /// the action's own folder. Without it, `path`.
    #[serde(default, rename = "as", skip_serializing_if = "Option::is_none")]
    pub step_path: Option<String>,
}

impl Entry {
    /// Where a step that gets this file finds it, for a workflow whose files are under
    /// `prefix` in the artifact; `None` when the entry is not that workflow's.
    pub fn in_step_files(&self, prefix: &str) -> Option<&str> {
        let own = self.path.strip_prefix(prefix)?;
        match &self.step_path {
            None => Some(own),
            // Under another prefix it is a file of a child workflow of this one.
            Some(at) => own.starts_with(LINKED).then_some(at),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Source,
    Instructions,
    Asset,
}

impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Instructions => "instructions",
            Self::Asset => "asset",
        }
    }
}

/// The node an `instructions` entry belongs to, or the action an `asset` belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Owner {
    Node(String),
    Action(String),
}

/// A rejected artifact (`spec/artifact.md` §6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactError {
    pub code: &'static str,
    pub message: String,
}

impl ArtifactError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("artifact.invalid", message)
    }
}

impl fmt::Display for ArtifactError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ArtifactError {}

/// Entry-path rules (`spec/artifact.md` §3) for one path; uniqueness is the
/// manifest's to check.
pub fn check_path(path: &str) -> Result<(), ArtifactError> {
    let why = if path.is_empty() {
        Some("is empty")
    } else if path.starts_with('/') {
        Some("is absolute")
    } else if path.contains('\\') {
        Some("contains a backslash")
    } else if path.contains('\0') {
        Some("contains NUL")
    } else if path.split('/').any(str::is_empty) {
        Some("has an empty segment")
    } else if path.split('/').any(|s| s == "." || s == "..") {
        Some("has a `.` or `..` segment")
    } else {
        None
    };
    match why {
        Some(why) => Err(ArtifactError::new(
            "artifact.invalid-path",
            format!("entry path {path:?} {why}"),
        )),
        None => Ok(()),
    }
}

impl Manifest {
    /// Canonical JSON bytes, as `manifest()` returns them.
    pub fn encode(&self) -> Vec<u8> {
        canonical::encode(self).expect("a manifest is always in the canonical domain")
    }

    /// Reads `manifest()` bytes: canonical JSON of the manifest shape, a format and
    /// dialect this version reads, and valid entry paths, each once per owner and
    /// naming one file, with owners where their kind needs one.
    pub fn decode(bytes: &[u8]) -> Result<Self, ArtifactError> {
        let manifest: Self = canonical::decode(bytes)
            .map_err(|e| ArtifactError::invalid(format!("manifest: {e}")))?;
        if manifest.format != FORMAT && manifest.format != FORMAT_0_2 {
            return Err(ArtifactError::new(
                "artifact.unsupported",
                format!(
                    "manifest format {:?}; this version reads {FORMAT} and {FORMAT_0_2}",
                    manifest.format
                ),
            ));
        }
        if !DIALECTS.contains(&manifest.dialect.as_str()) {
            return Err(ArtifactError::new(
                "artifact.unsupported",
                format!(
                    "dialect {:?}; this version reads {DIALECTS:?}",
                    manifest.dialect
                ),
            ));
        }
        let mut owned_paths = BTreeSet::new();
        let mut digests = BTreeMap::new();
        for entry in &manifest.entries {
            check_path(&entry.path)?;
            if let Some(step_path) = &entry.step_path {
                check_path(step_path)?;
                if entry.kind != EntryKind::Asset || manifest.format != FORMAT_0_2 {
                    return Err(ArtifactError::invalid(format!(
                        "entry {:?}: only an asset of a {FORMAT_0_2} manifest has `as`",
                        entry.path
                    )));
                }
            }
            if !owned_paths.insert((entry.path.as_str(), &entry.owner)) {
                return Err(ArtifactError::new(
                    "artifact.invalid-path",
                    format!("entry path {:?} appears twice for one owner", entry.path),
                ));
            }
            if *digests.entry(entry.path.as_str()).or_insert(&entry.digest) != &entry.digest {
                return Err(ArtifactError::new(
                    "artifact.invalid-path",
                    format!("entry path {:?} names two different files", entry.path),
                ));
            }
            let owned = matches!(
                (entry.kind, &entry.owner),
                (EntryKind::Source, None)
                    | (EntryKind::Instructions, Some(Owner::Node(_)))
                    | (EntryKind::Asset, Some(Owner::Action(_)))
            );
            if !owned {
                return Err(ArtifactError::invalid(format!(
                    "entry {:?}: a `{}` entry has the wrong owner",
                    entry.path,
                    entry.kind.as_str()
                )));
            }
        }
        Ok(manifest)
    }

    /// The first entry at `path`; every entry at one path holds the same file.
    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.path == path)
    }
}

/// A loaded workflow artifact: the file, its manifest, and the package it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    /// `digest::artifact` of `bytes`.
    pub digest: Digest,
    pub bytes: Vec<u8>,
    pub manifest: Manifest,
    /// Canonical package bytes; `digest::package` of them is `manifest.main`.
    pub package: Vec<u8>,
}

/// The manifest format of a spore artifact (spec/spore.md §5).
pub const SPORE_FORMAT: &str = "runspore.spore-artifact/0.1";

/// The manifest of a spore artifact: a whole spore, as its author wrote it, in one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SporeManifest {
    pub format: String,
    pub spore: SporeName,
    pub exports: SporeExports,
    /// Sorted by name.
    pub dependencies: Vec<SporeDependency>,
    /// Sorted by path, each path once.
    pub entries: Vec<SporeEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SporeName {
    pub name: String,
    pub version: String,
}

/// Names, each list sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SporeExports {
    pub workflows: Vec<String>,
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SporeDependency {
    /// What the spore calls it.
    pub key: String,
    /// The spore's own name.
    pub name: String,
    pub requirement: String,
    /// The registry's address.
    pub registry: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SporeEntry {
    /// From the spore root.
    pub path: String,
    pub digest: Digest,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub executable: bool,
}

impl SporeManifest {
    /// Canonical JSON bytes, as `manifest()` returns them.
    pub fn encode(&self) -> Vec<u8> {
        canonical::encode(self).expect("a manifest is always in the canonical domain")
    }

    /// Reads `manifest()` bytes: canonical JSON of this shape and format, with valid
    /// paths, each once.
    pub fn decode(bytes: &[u8]) -> Result<Self, ArtifactError> {
        // The format first: a workflow artifact has another shape.
        #[derive(Deserialize)]
        struct Head {
            format: String,
        }
        let head: Head = serde_json::from_slice(bytes)
            .map_err(|e| ArtifactError::invalid(format!("manifest: {e}")))?;
        if head.format != SPORE_FORMAT {
            return Err(ArtifactError::new(
                "artifact.unsupported",
                format!(
                    "manifest format {:?}; a spore artifact has {SPORE_FORMAT}",
                    head.format
                ),
            ));
        }
        let manifest: Self = canonical::decode(bytes)
            .map_err(|e| ArtifactError::invalid(format!("manifest: {e}")))?;
        let mut seen = BTreeSet::new();
        for entry in &manifest.entries {
            check_path(&entry.path)?;
            if !seen.insert(&entry.path) {
                return Err(ArtifactError::new(
                    "artifact.invalid-path",
                    format!("entry path {:?} appears twice", entry.path),
                ));
            }
        }
        // A file where another entry needs a folder could not be unpacked.
        for path in &seen {
            let above = path.match_indices('/').map(|(i, _)| path[..i].to_string());
            if let Some(file) = above.into_iter().find(|folder| seen.contains(folder)) {
                return Err(ArtifactError::new(
                    "artifact.invalid-path",
                    format!("entry path {file:?} is a file and a folder"),
                ));
            }
        }
        Ok(manifest)
    }
}

/// A loaded spore artifact: every file checked against its digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SporeArtifact {
    /// `digest::file` of the artifact file.
    pub digest: Digest,
    pub manifest: SporeManifest,
    /// Each entry's bytes, by path.
    pub files: BTreeMap<String, Vec<u8>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(entries: Vec<Entry>) -> Manifest {
        Manifest {
            format: FORMAT.into(),
            dialect: DIALECT.into(),
            name: "w".into(),
            main: "sha256:00".into(),
            entries,
        }
    }

    fn source(path: &str) -> Entry {
        Entry {
            path: path.into(),
            digest: "sha256:00".into(),
            kind: EntryKind::Source,
            owner: None,
            executable: false,
            step_path: None,
        }
    }

    #[test]
    fn round_trips_through_canonical_bytes() {
        let mut m = manifest(vec![source("settings.json"), source("workflow.dot")]);
        m.entries.push(Entry {
            path: "x/run.sh".into(),
            digest: "sha256:01".into(),
            kind: EntryKind::Asset,
            owner: Some(Owner::Action("a".into())),
            executable: true,
            step_path: None,
        });
        let bytes = m.encode();
        assert!(String::from_utf8_lossy(&bytes).contains(r#""owner":{"action":"a"}"#));
        assert_eq!(Manifest::decode(&bytes), Ok(m));
    }

    #[test]
    fn rejects_unsafe_and_repeated_paths() {
        for bad in [
            "",
            "/etc/passwd",
            "a\\b",
            "a//b",
            "./a",
            "a/../b",
            "..",
            "a/",
        ] {
            let bytes = manifest(vec![source(bad)]).encode();
            assert_eq!(
                Manifest::decode(&bytes).unwrap_err().code,
                "artifact.invalid-path",
                "{bad:?}"
            );
        }
        let bytes = manifest(vec![source("a"), source("a")]).encode();
        assert_eq!(
            Manifest::decode(&bytes).unwrap_err().code,
            "artifact.invalid-path"
        );
    }

    #[test]
    fn one_file_may_have_several_owners_but_one_digest() {
        let owned = |node: &str, digest: &str| Entry {
            path: "shared.md".into(),
            digest: digest.into(),
            kind: EntryKind::Instructions,
            owner: Some(Owner::Node(node.into())),
            executable: false,
            step_path: None,
        };
        let shared = manifest(vec![owned("a", "sha256:00"), owned("b", "sha256:00")]);
        assert!(Manifest::decode(&shared.encode()).is_ok());
        let split = manifest(vec![owned("a", "sha256:00"), owned("b", "sha256:01")]);
        assert_eq!(
            Manifest::decode(&split.encode()).unwrap_err().code,
            "artifact.invalid-path"
        );
    }

    #[test]
    fn rejects_other_formats_and_dialects() {
        let mut m = manifest(vec![]);
        m.dialect = "runspore/0.1".into();
        assert_eq!(
            Manifest::decode(&m.encode()).unwrap_err().code,
            "artifact.unsupported"
        );
        let mut m = manifest(vec![]);
        m.format = "runspore.artifact/9".into();
        assert_eq!(
            Manifest::decode(&m.encode()).unwrap_err().code,
            "artifact.unsupported"
        );
        assert_eq!(
            Manifest::decode(b"{}").unwrap_err().code,
            "artifact.invalid"
        );
    }

    #[test]
    fn a_linked_asset_says_where_its_step_finds_it() {
        let asset = Entry {
            path: "workflows/c/.linked/lint/run.sh".into(),
            digest: "sha256:00".into(),
            kind: EntryKind::Asset,
            owner: Some(Owner::Action("lint".into())),
            executable: true,
            step_path: Some("run.sh".into()),
        };
        assert_eq!(asset.in_step_files("workflows/c/"), Some("run.sh"));
        assert_eq!(asset.in_step_files("workflows/d/"), None);
        assert_eq!(asset.in_step_files(""), None, "a child's, not the root's");
        let mut m = manifest(vec![asset.clone()]);
        let code = |m: &Manifest| Manifest::decode(&m.encode()).map_err(|e| e.code);
        assert_eq!(code(&m), Err("artifact.invalid"), "0.1 has no `as`");
        m.format = FORMAT_0_2.into();
        assert_eq!(code(&m), Ok(m.clone()));
        m.entries[0].step_path = Some("../run.sh".into());
        assert_eq!(code(&m), Err("artifact.invalid-path"));
        let mut of_source = source("a");
        of_source.step_path = Some("b".into());
        m.entries = vec![of_source];
        assert_eq!(code(&m), Err("artifact.invalid"));
    }

    #[test]
    fn owners_match_kinds() {
        let mut entry = source("i.md");
        entry.kind = EntryKind::Instructions;
        let bytes = manifest(vec![entry.clone()]).encode();
        assert_eq!(
            Manifest::decode(&bytes).unwrap_err().code,
            "artifact.invalid"
        );
        entry.owner = Some(Owner::Node("n".into()));
        assert!(Manifest::decode(&manifest(vec![entry]).encode()).is_ok());
    }
}
