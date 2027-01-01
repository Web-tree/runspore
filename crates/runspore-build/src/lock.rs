//! `spore.lock` (spec/spore.md §4) and the resolution of a project's local spores (§3):
//! every spore the project's manifest leads to, and the one text that records them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use semver::{Version, VersionReq};
use serde::Deserialize;

use crate::link::{self, Allowed};
use crate::manifest::{self, Dependency, Manifest, Source, MANIFEST_FILE};
use crate::registry::{Chosen, Entry, Needs, Wanted};
use crate::spore::OFFICIAL_REGISTRY;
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

/// A local spore of the graph, or the project itself.
#[derive(Debug, Clone)]
pub struct Local {
    locked: Locked,
    /// The spore roots its dependencies lead to.
    leads: BTreeSet<PathBuf>,
    /// What it needs from a registry, by the key it has for each.
    pub needs: BTreeMap<String, Wanted>,
}

/// The project and every local spore it leads to, by spore root.
#[derive(Debug, Clone)]
pub struct Locals {
    pub root: PathBuf,
    pub spores: BTreeMap<PathBuf, Local>,
}

/// Finds the local spores of the project whose spore root is `root`: each one its
/// manifest leads to, by any number of steps.
pub fn locals(root: &Path) -> Result<Locals, BuildError> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut spores = BTreeMap::new();
    if root.join(MANIFEST_FILE).is_file() {
        visit(&root, &root, &mut vec![root.clone()], &mut spores)?;
    }
    Ok(Locals { root, spores })
}

/// What the spore unpacked in `root` needs. It was checked when it was installed, and
/// holds no local spore.
pub fn locals_unpacked(root: &Path) -> Result<Local, BuildError> {
    let file = root.join(MANIFEST_FILE);
    let read = manifest::read(&crate::read_file(&file)?, root, true);
    let Some(manifest) = read.manifest else {
        return Err(refuse(
            "resolve.broken-manifest",
            &file,
            "it has problems".into(),
        ));
    };
    let needs = manifest
        .dependencies
        .iter()
        .filter_map(|(key, dependency)| {
            let wanted = published(&manifest, key, dependency, "")?;
            Some((key.clone(), wanted))
        });
    Ok(Local {
        locked: Locked::default(),
        leads: BTreeSet::new(),
        needs: needs.collect(),
    })
}

/// What `dependency` needs from a registry: nothing when it has no version.
fn published(manifest: &Manifest, key: &str, dependency: &Dependency, by: &str) -> Option<Wanted> {
    let source = match dependency {
        Dependency::Source(source) => source.clone(),
        Dependency::Requirement(version) => Source {
            version: Some(version.clone()),
            ..Source::default()
        },
    };
    let registry = source.registry.as_ref();
    let registry = registry.and_then(|alias| manifest.registries.get(alias));
    Some(Wanted {
        origin: (
            registry.map_or(OFFICIAL_REGISTRY.to_string(), String::clone),
            source.spore.unwrap_or_else(|| key.to_string()),
        ),
        requirement: source.version?,
        by: by.to_string(),
    })
}

impl Locals {
    /// All that is needed from registries, the project's own first.
    pub fn wanted(&self) -> Vec<Wanted> {
        let first = self.spores.get(&self.root).into_iter();
        let rest = self.spores.iter().filter(|(root, _)| **root != self.root);
        let all = first.chain(rest.map(|(_, local)| local));
        all.flat_map(|local| local.needs.values().cloned())
            .collect()
    }

    /// The lock of these and of `taken`, what was chosen from registries.
    pub fn lock(&self, taken: &[Locked]) -> Lock {
        let locals = self.spores.iter().filter(|(root, _)| **root != self.root);
        let mut count: BTreeMap<String, usize> = BTreeMap::new();
        let all = locals.clone().map(|(_, local)| &local.locked).chain(taken);
        for spore in all {
            *count.entry(spore.title()).or_default() += 1;
        }
        // Chosen spores name each other by title; two alike need their source too.
        let exact = |spore: &Locked| match count[&spore.title()] > 1 {
            true => format!("{} ({})", spore.title(), spore.source),
            false => spore.title(),
        };
        let mut spores: Vec<Locked> = locals
            .map(|(_, local)| {
                let leads = local.leads.iter().filter(|to| **to != self.root);
                let leads = leads.filter_map(|to| Some(exact(&self.spores.get(to)?.locked)));
                let needs = local.needs.values();
                let needs = needs.filter_map(|wanted| Some(exact(serving(taken, wanted)?)));
                let mut names: Vec<String> = leads.chain(needs).collect();
                names.sort();
                names.dedup();
                Locked {
                    dependencies: names,
                    ..local.locked.clone()
                }
            })
            .collect();
        for spore in taken {
            let mut spore = spore.clone();
            for name in &mut spore.dependencies {
                // `<title> (<source>)` as it was given; the source only when it tells.
                let title = name.split(" (").next().unwrap_or_default().to_string();
                if count.get(&title).copied().unwrap_or_default() <= 1 {
                    *name = title;
                }
            }
            spores.push(spore);
        }
        spores.sort();
        spores.dedup();
        Lock {
            format: FORMAT.to_string(),
            spores,
        }
    }
}

/// The spore of `taken` that serves `wanted`: of those that match, the highest version.
pub fn serving<'a>(taken: &'a [Locked], wanted: &Wanted) -> Option<&'a Locked> {
    let requirement = VersionReq::parse(&wanted.requirement).ok()?;
    let source = format!("registry+{}", wanted.origin.0);
    let version = |spore: &Locked| Version::parse(spore.version.as_ref()?).ok();
    taken
        .iter()
        .filter(|spore| spore.name == wanted.origin.1 && spore.source == source)
        .filter(|spore| version(spore).is_some_and(|v| requirement.matches(&v)))
        .max_by_key(|spore| version(spore))
}

/// Versions chosen from registries for `wanted`, as the lock has them. Each need is served
/// by the highest version chosen that matches, so one chosen before a higher joined it may
/// serve nobody: it is left out. What a person agreed to is added once it is asked.
pub fn taken(chosen: &Chosen, wanted: &[Wanted]) -> Vec<Locked> {
    let plain: Vec<Locked> = chosen
        .values()
        .zip(chosen.keys())
        .map(|(entry, ((registry, _), _))| Locked {
            name: entry.name.clone(),
            version: Some(entry.version.to_string()),
            source: format!("registry+{registry}"),
            digest: Some(entry.artifact.digest.clone()),
            ..Locked::default()
        })
        .collect();
    let named = |needs: &Needs, by: &Entry| {
        let wanted = Wanted {
            origin: (needs.registry.clone(), needs.name.clone()),
            requirement: needs.requirement.clone(),
            by: by.name.clone(),
        };
        let found = serving(&plain, &wanted)?;
        Some(format!("{} ({})", found.title(), found.source))
    };
    let mut taken = plain.clone();
    for (spore, entry) in taken.iter_mut().zip(chosen.values()) {
        let names = entry.dependencies.iter();
        spore.dependencies = names.filter_map(|needs| named(needs, entry)).collect();
        spore.dependencies.sort();
        spore.dependencies.dedup();
    }
    let mut led = BTreeSet::new();
    let mut next: Vec<String> = (wanted.iter())
        .filter_map(|wanted| serving(&plain, wanted))
        .map(|spore| format!("{} ({})", spore.title(), spore.source))
        .collect();
    while let Some(name) = next.pop() {
        let of = |spore: &&Locked| format!("{} ({})", spore.title(), spore.source) == name;
        if let Some(spore) = taken.iter().find(of) {
            if led.insert(name.clone()) {
                next.extend(spore.dependencies.iter().cloned());
            }
        }
    }
    taken.retain(|spore| led.contains(&format!("{} ({})", spore.title(), spore.source)));
    taken
}

impl Locked {
    /// `<name> <version>`, or the name of a spore with no version.
    pub fn title(&self) -> String {
        match &self.version {
            Some(version) => format!("{} {version}", self.name),
            None => self.name.clone(),
        }
    }
}

impl Lock {
    /// The spores that come from registries.
    pub fn taken(&self) -> Vec<Locked> {
        let taken = self.spores.iter().filter(|spore| !spore.is_local());
        taken.cloned().collect()
    }

    /// Whether what it took from registries still is all that `locals` need, and no more:
    /// then nothing has to be chosen.
    pub fn covers(&self, locals: &Locals) -> bool {
        let taken = self.taken();
        let mut reached = BTreeSet::new();
        let mut next = Vec::new();
        for wanted in locals.wanted() {
            match serving(&taken, &wanted) {
                Some(spore) => next.push(spore),
                None => return false,
            }
        }
        while let Some(spore) = next.pop() {
            if !reached.insert((&spore.name, &spore.version, &spore.source)) {
                continue;
            }
            for name in &spore.dependencies {
                let mut found = taken.iter().filter(|s| {
                    s.title() == *name || format!("{} ({})", s.title(), s.source) == *name
                });
                match found.next() {
                    Some(spore) => next.push(spore),
                    None => return false,
                }
            }
        }
        reached.len() == taken.len()
    }
}

/// Adds the spore in `at` and what it leads to. `path` is how the project leads here,
/// `at` its last.
fn visit(
    base: &Path,
    at: &Path,
    path: &mut Vec<PathBuf>,
    nodes: &mut BTreeMap<PathBuf, Local>,
) -> Result<(), BuildError> {
    let file = at.join(MANIFEST_FILE);
    let manifest = read(at)?;
    let about = manifest.spore.as_ref();
    let folder = at.file_name().map(|n| n.to_string_lossy().into_owned());
    let mut node = Local {
        locked: Locked {
            // A spore that gives itself no name has its folder's.
            name: about.map_or_else(|| folder.unwrap_or_default(), |a| a.name.clone()),
            version: about.and_then(|a| a.version.clone()),
            source: format!("path+{}", link::from(base, at)),
            ..Locked::default()
        },
        leads: BTreeSet::new(),
        needs: BTreeMap::new(),
    };
    let by = match at == base {
        true => "the project".to_string(),
        false => node.locked.title(),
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
            if let Some(wanted) = published(&manifest, key, dependency, &by) {
                node.needs.insert(key.clone(), wanted);
            }
            continue;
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
            Ok(locals(&self.0)?.lock(&[]))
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

    fn entry(name: &str, version: &str, needs: &[(&str, &str)]) -> Entry {
        let needs = needs.iter().map(|(name, requirement)| {
            serde_json::json!({"key": name, "name": name, "requirement": requirement, "registry": "r"})
        });
        serde_json::from_value(serde_json::json!({
            "format": "f", "name": name, "version": version,
            "artifact": {"url": "x", "digest": format!("sha256:{version}"), "bytes": 1},
            "dependencies": needs.collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    /// The lock of a project that needs published spores, and when it still is enough.
    #[test]
    fn published_spores_are_locked_with_what_they_need() {
        let registry = "[registries]\nr = \"https://example.com/r\"\n";
        let project = |version: &str| {
            format!(
                "[dependencies]\n\"@a/images\" = {{ version = \"{version}\", registry = \"r\" }}\nlocal = {{ path = \"local\" }}\n{registry}"
            )
        };
        let local = format!("[dependencies]\nt = {{ spore = \"@a/text\", version = \"1\", registry = \"r\" }}\n{registry}");
        let folder = Folder::new("published", &[("", &project("1")), ("local", &local)]);
        let found = locals(&folder.0).unwrap();
        let wanted = found.wanted();
        assert_eq!(wanted[0].by, "the project");
        assert_eq!(wanted[1].by, "local");
        let origin = |name: &str| ("https://example.com/r".to_string(), name.to_string());
        let mut images = entry("@a/images", "1.4.0", &[("@a/text", "^1.2")]);
        images.dependencies[0].registry = "https://example.com/r".into();
        let text = entry("@a/text", "1.2.3", &[]);
        let chosen = Chosen::from([
            ((origin("@a/images"), images.version.clone()), images),
            ((origin("@a/text"), text.version.clone()), text),
        ]);
        let lock = found.lock(&taken(&chosen, &wanted));
        let named: Vec<(String, &[String])> = (lock.spores.iter())
            .map(|s| (s.title(), s.dependencies.as_slice()))
            .collect();
        let text_only = ["@a/text 1.2.3".to_string()];
        assert_eq!(
            named,
            [
                ("@a/images 1.4.0".to_string(), &text_only[..]),
                ("@a/text 1.2.3".to_string(), &[][..]),
                ("local".to_string(), &text_only[..]),
            ]
        );
        std::fs::write(folder.0.join(LOCK_FILE), lock.text()).unwrap();
        let lock = Lock::read(&folder.0).unwrap().unwrap();
        assert!(lock.covers(&found));
        // Another requirement, or a dependency taken out, and it is not enough or too much.
        folder.write("", &project("2"));
        assert!(!lock.covers(&locals(&folder.0).unwrap()));
        folder.write("", registry);
        assert!(!lock.covers(&locals(&folder.0).unwrap()));
    }

    /// A lock that was just written is enough, whatever was kept while it was chosen.
    #[test]
    fn a_version_that_serves_nobody_is_not_locked() {
        let registry = "[registries]\nr = \"https://example.com/r\"\n";
        let needs = format!("[dependencies]\n\"@a/a\" = {{ version = \"1\", registry = \"r\" }}\n\"@a/b\" = {{ version = \"1\", registry = \"r\" }}\n{registry}");
        let folder = Folder::new("orphan", &[("", &needs)]);
        let found = locals(&folder.0).unwrap();
        let of = |name: &str, version: &str, needs: &[(&str, &str)]| {
            let mut entry = entry(name, version, needs);
            for needs in &mut entry.dependencies {
                needs.registry = "https://example.com/r".into();
            }
            entry
        };
        let index = [
            of("@a/a", "1.0.0", &[("@a/x", "*")]),
            of("@a/b", "1.0.0", &[("@a/x", "2")]),
            of("@a/x", "2.0.0", &[]),
            of("@a/x", "1.0.0", &[]),
        ];
        let kept = [(
            ("https://example.com/r".to_string(), "@a/x".to_string()),
            Version::new(1, 0, 0),
        )];
        let chosen = crate::registry::choose(&found.wanted(), &kept, &mut |origin| {
            Ok(index
                .iter()
                .filter(|e| e.name == origin.1)
                .cloned()
                .collect())
        });
        let lock = found.lock(&taken(&chosen.unwrap(), &found.wanted()));
        let titles: Vec<String> = lock.spores.iter().map(Locked::title).collect();
        assert_eq!(titles, ["@a/a 1.0.0", "@a/b 1.0.0", "@a/x 2.0.0"]);
        assert!(lock.covers(&found));
    }
}
