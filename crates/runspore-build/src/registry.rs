//! A registry's index (spec/spore.md §6), and choosing versions from it (§3).

use std::collections::BTreeMap;
use std::path::Path;

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::manifest::{is_label, is_spore_name};
use crate::BuildError;

/// The format of a registry's `registry.json`.
pub const FORMAT: &str = "runspore.registry/0.1";
/// The format of an index entry.
pub const ENTRY_FORMAT: &str = "runspore.registry-entry/0.1";

/// The index entry of one version of a spore. Fields this version does not know are
/// ignored: an entry never changes, so an older `spore` must read a newer one's.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Entry {
    pub format: String,
    pub name: String,
    pub version: Version,
    pub artifact: Artifact,
    #[serde(default)]
    pub dependencies: Vec<Needs>,
    #[serde(default)]
    pub exports: Value,
    #[serde(default)]
    pub allows: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    /// Why it was withdrawn: no new resolution takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<String>,
}

/// Where the artifact is, and what it must be.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Artifact {
    /// `https`, or a path from the registry's top folder.
    pub url: String,
    /// `digest::file` of it.
    pub digest: String,
    pub bytes: u64,
}

/// A dependency of a published spore.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Needs {
    /// What the spore calls it.
    pub key: String,
    pub name: String,
    pub requirement: String,
    /// The registry's address.
    pub registry: String,
}

/// Reads every version of the spore `name` in the copy of a registry at `folder`; none
/// when it has no such spore.
pub fn versions(folder: &Path, name: &str) -> Result<Vec<Entry>, BuildError> {
    let refuse = |file: &Path, message: String| BuildError {
        code: "registry.invalid",
        file: file.to_path_buf(),
        message,
    };
    // The name becomes a path: only a whole spore name may.
    let Some(path) = name.strip_prefix('@').filter(|_| is_spore_name(name)) else {
        return Ok(Vec::new());
    };
    let spore = folder.join("spores").join(path);
    let files = match std::fs::read_dir(&spore) {
        Ok(files) => files,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(refuse(&spore, e.to_string())),
    };
    let mut entries = Vec::new();
    for file in files.flatten() {
        let path = file.path();
        let Some(version) = path
            .file_name()
            .and_then(|n| n.to_str()?.strip_suffix(".json"))
            .and_then(|v| Version::parse(v).ok())
        else {
            continue;
        };
        // A link could lead anywhere on this computer.
        if !file.file_type().is_ok_and(|t| t.is_file()) {
            return Err(refuse(&path, "it is not a regular file".into()));
        }
        let text = std::fs::read(&path).map_err(|e| refuse(&path, e.to_string()))?;
        let entry: Entry =
            serde_json::from_slice(&text).map_err(|e| refuse(&path, e.to_string()))?;
        entry
            .check(name, &version)
            .map_err(|why| refuse(&path, why))?;
        entries.push(entry);
    }
    entries.sort_by(|a, b| b.version.cmp(&a.version));
    Ok(entries)
}

impl Entry {
    /// Whether the entry is the one its path says, and can be used.
    fn check(&self, name: &str, version: &Version) -> Result<(), String> {
        if self.format != ENTRY_FORMAT {
            return Err(format!(
                "format {:?}; this spore reads {ENTRY_FORMAT}",
                self.format
            ));
        }
        if self.name != name || self.version != *version {
            return Err(format!(
                "it says it is {} {}, and its path {name} {version}",
                self.name, self.version
            ));
        }
        let hex = self.artifact.digest.strip_prefix("sha256:");
        let good =
            |h: &str| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !hex.is_some_and(good) {
            return Err(format!("{:?} is not a digest", self.artifact.digest));
        }
        for needs in &self.dependencies {
            VersionReq::parse(&needs.requirement)
                .map_err(|e| format!("the requirement {:?}: {e}", needs.requirement))?;
            let named = is_spore_name(&needs.name) && needs.name.starts_with('@');
            let keyed = is_spore_name(&needs.key) || is_label(&needs.key, 64);
            if !named || !keyed {
                return Err(format!("{:?} is not the name of a spore", needs.name));
            }
        }
        Ok(())
    }
}

/// Where one spore's versions come from: a registry's address and the spore's name.
pub type Origin = (String, String);

/// What something needs: a version of a spore, and who asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub origin: Origin,
    pub requirement: String,
    /// Who asks, for an error: `the project`, or `@acme/images 1.4.0`.
    pub by: String,
}

/// Versions chosen, each by its origin. Two of one origin are on different tracks.
pub type Chosen = BTreeMap<(Origin, Version), Entry>;

/// How many choices are tried before giving up: far more than any real graph needs, and
/// few enough that one made to be hard ends.
const TRIED: usize = 100_000;

/// Chooses versions for all of `wanted` and what they need in turn (spec/spore.md §3).
/// `kept` are the versions the lock holds, taken while they serve; `versions` reads an
/// origin's entries, newest first.
pub fn choose(
    wanted: &[Wanted],
    kept: &[(Origin, Version)],
    versions: &mut dyn FnMut(&Origin) -> Result<Vec<Entry>, BuildError>,
) -> Result<Chosen, BuildError> {
    let mut search = Search {
        kept,
        versions,
        read: BTreeMap::new(),
        tried: 0,
        conflict: None,
    };
    let mut waiting: Vec<Wanted> = wanted.to_vec();
    waiting.reverse();
    match search.solve(waiting, Chosen::new(), &mut Vec::new())? {
        Some(chosen) => Ok(chosen),
        None => Err(search.why()),
    }
}

/// Whether two versions are on one track: `^` of the lower admits the higher.
pub fn same_track(a: &Version, b: &Version) -> bool {
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    let low = Version::new(low.major, low.minor, low.patch);
    let high = Version::new(high.major, high.minor, high.patch);
    VersionReq::parse(&format!("^{low}")).is_ok_and(|caret| caret.matches(&high))
}

struct Search<'a> {
    kept: &'a [(Origin, Version)],
    versions: &'a mut dyn FnMut(&Origin) -> Result<Vec<Entry>, BuildError>,
    read: BTreeMap<Origin, Vec<Entry>>,
    tried: usize,
    /// The first requirement that could not be met, and the others on its spore then.
    conflict: Option<(Wanted, Vec<Wanted>)>,
}

impl Search<'_> {
    fn entries(&mut self, origin: &Origin) -> Result<Vec<Entry>, BuildError> {
        if let Some(entries) = self.read.get(origin) {
            return Ok(entries.clone());
        }
        let entries = (self.versions)(origin)?;
        self.read.insert(origin.clone(), entries.clone());
        Ok(entries)
    }

    /// Meets what is `waiting`, last first, on top of `chosen`. `met` are the
    /// requirements met so far.
    fn solve(
        &mut self,
        mut waiting: Vec<Wanted>,
        chosen: Chosen,
        met: &mut Vec<Wanted>,
    ) -> Result<Option<Chosen>, BuildError> {
        let Some(next) = waiting.pop() else {
            return Ok(Some(chosen));
        };
        let requirement = VersionReq::parse(&next.requirement).map_err(|e| BuildError {
            code: "resolve.bad-requirement",
            file: next.by.clone().into(),
            message: format!("{} {:?}: {e}", next.origin.1, next.requirement),
        })?;
        let there = |chosen: &Chosen| {
            let same = chosen.keys().filter(|(origin, _)| *origin == next.origin);
            same.map(|(_, version)| version.clone()).collect::<Vec<_>>()
        };
        let taken = there(&chosen);
        met.push(next.clone());
        // One version already chosen serves before another is brought in.
        if taken.iter().any(|v| requirement.matches(v)) {
            let solved = self.solve(waiting, chosen, met)?;
            if solved.is_none() {
                met.pop();
            }
            return Ok(solved);
        }
        let mut entries = self.entries(&next.origin)?;
        let kept = |e: &Entry| {
            let kept = self.kept.iter();
            kept.clone()
                .any(|(o, v)| *o == next.origin && *v == e.version)
        };
        entries.retain(|e| requirement.matches(&e.version) && (e.withdrawn.is_none() || kept(e)));
        // The locked version first; the rest stay newest first.
        entries.sort_by_key(|e| !kept(e));
        for entry in entries {
            if taken.iter().any(|v| same_track(v, &entry.version)) {
                continue;
            }
            self.tried += 1;
            if self.tried > TRIED {
                return Err(BuildError {
                    code: "resolve.too-hard",
                    file: next.by.clone().into(),
                    message: format!("no choice of versions was found in {TRIED} tries"),
                });
            }
            let by = format!("{} {}", entry.name, entry.version);
            let mut deeper = waiting.clone();
            deeper.extend(entry.dependencies.iter().rev().map(|needs| Wanted {
                origin: (needs.registry.clone(), needs.name.clone()),
                requirement: needs.requirement.clone(),
                by: by.clone(),
            }));
            let mut with = chosen.clone();
            with.insert((next.origin.clone(), entry.version.clone()), entry);
            let depth = met.len();
            if let Some(solved) = self.solve(deeper, with, met)? {
                return Ok(Some(solved));
            }
            met.truncate(depth);
        }
        met.pop();
        if self.conflict.is_none() {
            let others = met.iter().filter(|m| m.origin == next.origin);
            self.conflict = Some((next.clone(), others.cloned().collect()));
        }
        Ok(None)
    }

    fn why(self) -> BuildError {
        let Some((wanted, others)) = self.conflict else {
            unreachable!("a search that fails has met a requirement it could not meet")
        };
        let says = |w: &Wanted| format!("{} needs {:?}", w.by, w.requirement);
        let all: Vec<String> = others.iter().chain([&wanted]).map(says).collect();
        if self.read.get(&wanted.origin).is_some_and(Vec::is_empty) {
            return BuildError {
                code: "resolve.not-found",
                file: wanted.origin.0.clone().into(),
                message: format!(
                    "this registry has no spore {}: {}",
                    wanted.origin.1,
                    says(&wanted)
                ),
            };
        }
        let versions = self.read.get(&wanted.origin).into_iter().flatten();
        let known: Vec<String> = versions
            .filter(|e| e.withdrawn.is_none())
            .map(|e| e.version.to_string())
            .take(10)
            .collect();
        BuildError {
            code: "resolve.conflict",
            file: wanted.origin.0.clone().into(),
            message: format!(
                "no version of {} serves all who ask for it: {}; it has {}",
                wanted.origin.1,
                all.join(", "),
                match known.is_empty() {
                    true => "none that can be taken".to_string(),
                    false => known.join(", "),
                }
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An index in memory: `name version` with what it needs, `name requirement`.
    struct Index(Vec<Entry>);

    impl Index {
        fn new(spores: &[(&str, &[&str])]) -> Self {
            let entry = |(spore, needs): &(&str, &[&str])| {
                let (name, version) = spore.split_once(' ').unwrap();
                let withdrawn = version.ends_with('!').then(|| "bad".to_string());
                let needs = needs.iter().map(|n| {
                    let (name, requirement) = n.split_once(' ').unwrap();
                    json!({"key": format!("@a/{name}"), "name": format!("@a/{name}"),
                           "requirement": requirement, "registry": "r"})
                });
                let entry = json!({
                    "format": ENTRY_FORMAT, "name": format!("@a/{name}"),
                    "version": version.trim_end_matches('!'), "withdrawn": withdrawn,
                    "artifact": {"url": "x", "digest": "sha256:0", "bytes": 1},
                    "dependencies": needs.collect::<Vec<_>>(),
                });
                serde_json::from_value(entry).unwrap()
            };
            Self(spores.iter().map(entry).collect())
        }

        fn choose(&self, wanted: &[&str], kept: &[&str]) -> Result<Vec<String>, BuildError> {
            let split = |s: &&str| {
                let (name, rest) = s.split_once(' ').unwrap();
                (("r".to_string(), format!("@a/{name}")), rest.to_string())
            };
            let wanted: Vec<Wanted> = wanted
                .iter()
                .map(split)
                .map(|(origin, requirement)| Wanted {
                    origin,
                    requirement,
                    by: "the project".into(),
                })
                .collect();
            let kept: Vec<_> = kept
                .iter()
                .map(split)
                .map(|(o, v)| (o, v.parse().unwrap()))
                .collect();
            let chosen = choose(&wanted, &kept, &mut |origin| {
                let mut found: Vec<Entry> = self
                    .0
                    .iter()
                    .filter(|e| e.name == origin.1)
                    .cloned()
                    .collect();
                found.sort_by(|a, b| b.version.cmp(&a.version));
                Ok(found)
            })?;
            let names = chosen
                .values()
                .map(|e| format!("{} {}", &e.name[3..], e.version));
            Ok(names.collect())
        }
    }

    #[test]
    fn the_newest_version_that_serves_everyone_is_taken_once() {
        let index = Index::new(&[
            ("text 1.0.0", &[]),
            ("text 1.2.0", &[]),
            ("text 1.3.0", &[]),
            ("text 2.0.0", &[]),
            ("images 1.0.0", &["text ^1, <1.3"]),
        ]);
        assert_eq!(index.choose(&["text 1"], &[]).unwrap(), ["text 1.3.0"]);
        // Whoever is asked first: the later requirement moves the choice down.
        for order in [["text 1", "images 1"], ["images 1", "text 1"]] {
            assert_eq!(
                index.choose(&order, &[]).unwrap(),
                ["images 1.0.0", "text 1.2.0"]
            );
        }
        // Another track may stand beside it.
        assert_eq!(
            index.choose(&["text 2", "images 1"], &[]).unwrap(),
            ["images 1.0.0", "text 1.2.0", "text 2.0.0"]
        );
    }

    #[test]
    fn below_one_the_minor_number_is_the_track() {
        let index = Index::new(&[("x 0.1.5", &[]), ("x 0.2.0", &[]), ("x 0.2.3", &[])]);
        assert_eq!(
            index.choose(&["x 0.1", "x 0.2"], &[]).unwrap(),
            ["x 0.1.5", "x 0.2.3"]
        );
        assert!(!same_track(
            &"0.1.5".parse().unwrap(),
            &"0.2.0".parse().unwrap()
        ));
        assert!(same_track(
            &"1.0.0".parse().unwrap(),
            &"1.9.0".parse().unwrap()
        ));
    }

    #[test]
    fn a_choice_that_leads_nowhere_is_taken_back() {
        // The newest `a` needs a `b` that nobody can have beside what the project asks.
        let index = Index::new(&[
            ("a 1.0.0", &["b 1.0"]),
            ("a 1.1.0", &["b =1.5.0"]),
            ("b 1.0.0", &[]),
            ("b 1.5.0", &[]),
        ]);
        assert_eq!(
            index.choose(&["a 1", "b <1.5"], &[]).unwrap(),
            ["a 1.0.0", "b 1.0.0"]
        );
        // So is one that needs a spore its registry does not have.
        let index = Index::new(&[("a 1.0.0", &[]), ("a 1.1.0", &["gone 1"])]);
        assert_eq!(index.choose(&["a 1"], &[]).unwrap(), ["a 1.0.0"]);
        let error = index.choose(&["a 1.1"], &[]).unwrap_err();
        assert_eq!(error.code, "resolve.not-found");
        assert!(
            error.message.contains("@a/gone: @a/a 1.1.0 needs"),
            "{error}"
        );
    }

    #[test]
    fn what_cannot_be_met_names_who_asks() {
        let index = Index::new(&[
            ("text 1.0.0", &[]),
            ("text 1.1.0", &[]),
            ("images 1.0.0", &["text =1.0.0"]),
        ]);
        let error = index.choose(&["text =1.1.0", "images 1"], &[]).unwrap_err();
        assert_eq!(error.code, "resolve.conflict");
        for part in [
            "@a/text",
            "the project needs \"=1.1.0\"",
            "@a/images 1.0.0 needs \"=1.0.0\"",
            "1.1.0, 1.0.0",
        ] {
            assert!(error.message.contains(part), "{part}: {error}");
        }
        assert_eq!(
            index.choose(&["text 3"], &[]).unwrap_err().code,
            "resolve.conflict"
        );
        assert_eq!(
            index.choose(&["other 1"], &[]).unwrap_err().code,
            "resolve.not-found"
        );
    }

    #[test]
    fn the_locked_version_stays_while_it_serves() {
        let index = Index::new(&[("x 1.0.0", &[]), ("x 1.1.0!", &[]), ("x 1.2.0", &[])]);
        assert_eq!(index.choose(&["x 1"], &["x 1.0.0"]).unwrap(), ["x 1.0.0"]);
        assert_eq!(index.choose(&["x 1.2"], &["x 1.0.0"]).unwrap(), ["x 1.2.0"]);
        // A withdrawn version is never chosen anew, and stays where it is locked.
        assert_eq!(index.choose(&["x <1.2"], &[]).unwrap(), ["x 1.0.0"]);
        assert_eq!(index.choose(&["x 1"], &["x 1.1.0"]).unwrap(), ["x 1.1.0"]);
    }

    #[test]
    fn a_pre_release_is_taken_only_when_asked_for() {
        let index = Index::new(&[("x 1.0.0", &[]), ("x 1.1.0-rc.1", &[])]);
        assert_eq!(index.choose(&["x 1"], &[]).unwrap(), ["x 1.0.0"]);
        assert_eq!(
            index.choose(&["x 1.1.0-rc.1"], &[]).unwrap(),
            ["x 1.1.0-rc.1"]
        );
    }

    /// Spores that need each other end: each is chosen once.
    #[test]
    fn a_circle_of_published_spores_ends() {
        let index = Index::new(&[("a 1.0.0", &["b 1"]), ("b 1.0.0", &["a 1"])]);
        assert_eq!(index.choose(&["a 1"], &[]).unwrap(), ["a 1.0.0", "b 1.0.0"]);
    }

    /// A graph made to be hard ends with an error and not with a stalled computer.
    #[test]
    fn a_graph_made_to_be_hard_ends() {
        let mut spores: Vec<(String, Vec<String>)> = Vec::new();
        for spore in 0..14 {
            for version in 0..8 {
                let needs = match spore {
                    13 => vec!["never =9.9.9".to_string()],
                    _ => vec![format!("s{} *", spore + 1)],
                };
                spores.push((format!("s{spore} 1.{version}.0"), needs));
            }
        }
        spores.push(("never 1.0.0".into(), vec![]));
        let needs: Vec<Vec<&str>> = spores
            .iter()
            .map(|(_, n)| n.iter().map(String::as_str).collect())
            .collect();
        let spores: Vec<(&str, &[&str])> = spores
            .iter()
            .zip(&needs)
            .map(|((s, _), n)| (s.as_str(), n.as_slice()))
            .collect();
        let started = std::time::Instant::now();
        let error = Index::new(&spores).choose(&["s0 1"], &[]).unwrap_err();
        assert!(
            ["resolve.too-hard", "resolve.conflict"].contains(&error.code),
            "{error}"
        );
        assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    }
}
