//! `spore.lock` (spec/spore.md §4) and the resolution of a project's local spores (§3):
//! every spore the project's manifest leads to, and the one text that records them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::link::{self, Allowed};
use crate::manifest::{self, Dependency, Manifest, MANIFEST_FILE};
use crate::BuildError;

pub const LOCK_FILE: &str = "spore.lock";
/// The lock's format of this version.
pub const FORMAT: &str = "runspore.lock/0.1";

/// What a project's dependencies resolved to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lock {
    pub format: String,
    /// Sorted by name, version, then source.
    #[serde(default, rename = "spore")]
    pub spores: Vec<Locked>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Locked {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    /// `registry+<address>`, or `path+<path from the spore root the lock is beside>`.
    pub source: String,
    #[serde(default)]
    pub digest: Option<String>,
    /// `<name>`, with ` <version>` when it has one, and ` (<source>)` when two entries
    /// would be named alike. Sorted.
    #[serde(default)]
    pub dependencies: Vec<String>,
    /// What a person agreed it may do; a local spore has none.
    #[serde(default)]
    pub allows: Option<Allowed>,
}

impl Locked {
    /// Whether it is the project's own code.
    pub fn is_local(&self) -> bool {
        self.source.starts_with("path+")
    }
}

/// Why a project does not resolve, or its lock does not read.
fn refuse(code: &'static str, file: &Path, message: String) -> BuildError {
    BuildError {
        code,
        file: file.to_path_buf(),
        message,
    }
}

impl Lock {
    /// Reads the lock in the spore root `root`; `None` when there is none.
    pub fn read(root: &Path) -> Result<Option<Self>, BuildError> {
        let path = root.join(LOCK_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(refuse("lock.unreadable", &path, e.to_string())),
        };
        let lock: Self = toml::from_str(&text).map_err(|e| {
            let why = e.message().trim().replace('\n', "; ");
            refuse(
                "lock.invalid",
                &path,
                format!("{why}. spore writes this file: restore it, or delete it and run `spore install`"),
            )
        })?;
        if lock.format != FORMAT {
            return Err(refuse(
                "lock.unknown-format",
                &path,
                format!("format {:?}; this spore reads {FORMAT}", lock.format),
            ));
        }
        Ok(Some(lock))
    }

    /// The file's text. The same graph always gives the same text.
    pub fn text(&self) -> String {
        let quote = |s: &str| serde_json::Value::from(s).to_string();
        let list = |items: &mut dyn Iterator<Item = &String>| {
            let items: Vec<String> = items.map(|i| quote(i)).collect();
            format!("[{}]", items.join(", "))
        };
        let mut out = format!(
            "# Written by spore. Do not edit.\nformat = {}\n",
            quote(FORMAT)
        );
        for spore in &self.spores {
            out.push_str(&format!("\n[[spore]]\nname = {}\n", quote(&spore.name)));
            if let Some(version) = &spore.version {
                out.push_str(&format!("version = {}\n", quote(version)));
            }
            out.push_str(&format!("source = {}\n", quote(&spore.source)));
            if let Some(digest) = &spore.digest {
                out.push_str(&format!("digest = {}\n", quote(digest)));
            }
            if !spore.dependencies.is_empty() {
                let names = list(&mut spore.dependencies.iter());
                out.push_str(&format!("dependencies = {names}\n"));
            }
            if let Some(allows) = &spore.allows {
                out.push_str("\n[spore.allows]\n");
                for (kind, items) in allows {
                    if !items.is_empty() {
                        out.push_str(&format!("{kind} = {}\n", list(&mut items.iter())));
                    }
                }
            }
        }
        out
    }
}

/// A spore of the graph, by its spore root.
#[derive(Debug)]
struct Node {
    locked: Locked,
    /// The spore roots its dependencies lead to.
    leads: BTreeSet<PathBuf>,
}

/// Resolves the project whose spore root is `root`: each local spore its manifest leads
/// to, by any number of steps. A dependency from a registry is refused here.
pub fn resolve(root: &Path) -> Result<Lock, BuildError> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut nodes: BTreeMap<PathBuf, Node> = BTreeMap::new();
    visit(&root, &root, &mut vec![root.clone()], &mut nodes)?;
    nodes.remove(&root);
    let named = |node: &Node| match &node.locked.version {
        Some(version) => format!("{} {version}", node.locked.name),
        None => node.locked.name.clone(),
    };
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for node in nodes.values() {
        *count.entry(named(node)).or_default() += 1;
    }
    let mut spores = Vec::new();
    for node in nodes.values() {
        let mut locked = node.locked.clone();
        locked.dependencies = node
            .leads
            .iter()
            .filter_map(|to| nodes.get(to))
            .map(|to| match named(to) {
                name if count[&name] > 1 => format!("{name} ({})", to.locked.source),
                name => name,
            })
            .collect();
        locked.dependencies.sort();
        spores.push(locked);
    }
    spores.sort();
    Ok(Lock {
        format: FORMAT.to_string(),
        spores,
    })
}

/// Adds the spore in `at` and what it leads to. `path` is how the project leads here,
/// `at` its last.
fn visit(
    base: &Path,
    at: &Path,
    path: &mut Vec<PathBuf>,
    nodes: &mut BTreeMap<PathBuf, Node>,
) -> Result<(), BuildError> {
    let file = at.join(MANIFEST_FILE);
    let manifest = read(at)?;
    let about = manifest.spore.as_ref();
    let folder = at.file_name().map(|n| n.to_string_lossy().into_owned());
    let mut node = Node {
        locked: Locked {
            // A spore that gives itself no name has its folder's.
            name: about.map_or_else(|| folder.unwrap_or_default(), |a| a.name.clone()),
            version: about.and_then(|a| a.version.clone()),
            source: format!("path+{}", link::from(base, at)),
            ..Locked::default()
        },
        leads: BTreeSet::new(),
    };
    for (key, dependency) in manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
    {
        let local = match dependency {
            Dependency::Source(source) => source.path.as_ref(),
            Dependency::Requirement(_) => None,
        };
        let Some(local) = local else {
            return Err(refuse(
                "resolve.needs-registry",
                &file,
                format!("{key:?} comes from a registry, which this spore cannot install from yet; give it a path"),
            ));
        };
        let to = at.join(local);
        let to = to
            .canonicalize()
            .ok()
            .filter(|to| to.join(MANIFEST_FILE).is_file());
        let Some(to) = to else {
            return Err(refuse(
                "resolve.missing-path",
                &file,
                format!("{key:?} is at {local:?}, and no {MANIFEST_FILE} is there"),
            ));
        };
        if let Some(i) = path.iter().position(|p| *p == to) {
            let round = path[i..].iter().chain([&to]);
            let round: Vec<String> = round.map(|p| link::from(base, p)).collect();
            return Err(refuse(
                "resolve.cycle",
                &file,
                format!(
                    "spores depend on each other in a circle: {}",
                    round.join(" -> ")
                ),
            ));
        }
        node.leads.insert(to.clone());
        if !nodes.contains_key(&to) {
            path.push(to.clone());
            visit(base, &to, path, nodes)?;
            path.pop();
        }
    }
    nodes.insert(at.to_path_buf(), node);
    Ok(())
}

/// The manifest of the spore root `root`, which must have no problem.
fn read(root: &Path) -> Result<Manifest, BuildError> {
    let file = root.join(MANIFEST_FILE);
    let text = crate::read_file(&file)?;
    // A path that leads nowhere is the resolution's to tell, with where it was met.
    let read = manifest::read(&text, root, true);
    read.manifest.ok_or_else(|| {
        let codes: BTreeSet<&str> = read.found.list.iter().map(|d| d.code).collect();
        let codes: Vec<&str> = codes.into_iter().collect();
        refuse(
            "resolve.broken-manifest",
            &file,
            format!(
                "it has problems ({}): run `spore validate` on it",
                codes.join(", ")
            ),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        /// Spores by their path, each with the body of its manifest.
        fn new(name: &str, spores: &[(&str, &str)]) -> Self {
            let root =
                std::env::temp_dir().join(format!("spore-lock-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let folder = Self(root);
            spores
                .iter()
                .for_each(|(path, body)| folder.write(path, body));
            folder
        }

        fn write(&self, path: &str, body: &str) {
            let dir = self.0.join(path);
            std::fs::create_dir_all(&dir).unwrap();
            let text = format!("format = \"{}\"\n{body}", manifest::FORMAT);
            std::fs::write(dir.join(MANIFEST_FILE), text).unwrap();
        }

        fn resolve(&self) -> Result<Lock, BuildError> {
            resolve(&self.0)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn needs(paths: &[&str]) -> String {
        let lines = paths.iter().enumerate();
        let lines = lines.map(|(i, p)| format!("d{i} = {{ path = \"{p}\" }}\n"));
        format!("[dependencies]\n{}", lines.collect::<String>())
    }

    #[test]
    fn direct_and_transitive_paths_are_locked_once_each_and_in_order() {
        let images = format!(
            "[spore]\nname = \"@acme/images\"\nversion = \"1.4.0\"\n{}",
            needs(&["../text"])
        );
        let spores = [
            ("", needs(&["spores/images", "spores/text"])),
            ("spores/images", images),
            ("spores/text", String::new()),
        ];
        let spores: Vec<(&str, &str)> = spores.iter().map(|(p, b)| (*p, b.as_str())).collect();
        let folder = Folder::new("direct", &spores);
        let lock = folder.resolve().unwrap();
        let text = lock.text();
        assert_eq!(
            text,
            r#"# Written by spore. Do not edit.
format = "runspore.lock/0.1"

[[spore]]
name = "@acme/images"
version = "1.4.0"
source = "path+spores/images"
dependencies = ["text"]

[[spore]]
name = "text"
source = "path+spores/text"
"#
        );
        // Resolving again changes nothing, and what was written reads back.
        assert_eq!(folder.resolve().unwrap().text(), text);
        std::fs::write(folder.0.join(LOCK_FILE), &text).unwrap();
        assert_eq!(Lock::read(&folder.0).unwrap(), Some(lock));
    }

    #[test]
    fn two_spores_named_alike_are_told_apart_by_their_source() {
        let folder = Folder::new(
            "alike",
            &[
                ("", &needs(&["user"])),
                ("user", &needs(&["a/lib", "b/lib"])),
                ("user/a/lib", ""),
                ("user/b/lib", ""),
            ],
        );
        let lock = folder.resolve().unwrap();
        let user = lock.spores.iter().find(|s| s.name == "user").unwrap();
        assert_eq!(
            user.dependencies,
            ["lib (path+user/a/lib)", "lib (path+user/b/lib)"]
        );
    }

    #[test]
    fn what_does_not_resolve_says_what_and_where() {
        let code = |folder: &Folder| folder.resolve().unwrap_err();
        let gone = Folder::new("gone", &[("", &needs(&["a"])), ("a", &needs(&["../gone"]))]);
        let error = code(&gone);
        assert_eq!(error.code, "resolve.missing-path");
        assert!(error.file.ends_with("a/spore.toml"), "{error}");

        let round = [
            ("", needs(&["a"])),
            ("a", needs(&["../b"])),
            ("b", needs(&["../a"])),
        ];
        let round: Vec<(&str, &str)> = round.iter().map(|(p, b)| (*p, b.as_str())).collect();
        let error = code(&Folder::new("round", &round));
        assert_eq!(error.code, "resolve.cycle");
        assert!(error.message.ends_with("a -> b -> a"), "{error}");

        let itself = Folder::new("itself", &[("", &needs(&["."]))]);
        assert_eq!(code(&itself).code, "resolve.cycle");
        let broken = Folder::new("broken", &[("", &needs(&["a"])), ("a", "nonsense = 1\n")]);
        assert_eq!(code(&broken).code, "resolve.broken-manifest");
        let published = Folder::new("published", &[("", "[dependencies]\n\"@a/b\" = \"1\"\n")]);
        assert_eq!(code(&published).code, "resolve.needs-registry");
    }

    #[test]
    fn a_lock_spore_did_not_write_is_refused() {
        let folder = Folder::new("bad", &[("", "")]);
        assert_eq!(Lock::read(&folder.0).unwrap(), None);
        for (text, code) in [
            ("format = ", "lock.invalid"),
            (
                "format = \"runspore.lock/0.1\"\nextra = 1\n",
                "lock.invalid",
            ),
            ("format = \"runspore.lock/9\"\n", "lock.unknown-format"),
        ] {
            std::fs::write(folder.0.join(LOCK_FILE), text).unwrap();
            assert_eq!(Lock::read(&folder.0).unwrap_err().code, code, "{text}");
        }
    }
}
