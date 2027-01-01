//! `spore.toml`, the author manifest (spec/spore.md §1 and §2): its types, the JSON
//! Schema generated from them, and its checks, which report every problem at once as
//! the checks of a workflow folder do.
//!
//! The TOML becomes a JSON value and the place of each part of it in the text, the
//! form the reports already show `settings.json` in.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use schemars::JsonSchema;
use semver::{Version, VersionReq};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use toml::de::{DeTable, DeValue};
use toml::Spanned;

use crate::diagnostic::{pointer, Arg, At, Diagnostic, Edit, Fix, Found, TextEdit};
use crate::near::closest;
use crate::spans::{Lines, Span, Spans};

/// The author manifest's file name, in the spore root.
pub const MANIFEST_FILE: &str = "spore.toml";
/// The manifest format of this version.
pub const FORMAT: &str = "runspore.spore/0.1";
/// Where the schema is published.
pub const SCHEMA_ADDRESS: &str =
    "https://raw.githubusercontent.com/Web-tree/runspore/main/spec/spore.schema.json";
/// The folder of a spore's actions, each `actions/<name>/`.
pub const ACTIONS_DIR: &str = "actions";
/// The file that makes a folder an action folder.
pub const ACTION_FILE: &str = "action.json";

/// What a spore is, what it exports and what it needs; or, without `[spore]`, what a
/// project needs.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
#[schemars(title = "Runspore author manifest (spore.toml)")]
pub struct Manifest {
    /// The manifest format: `runspore.spore/0.1`.
    pub format: String,
    /// What this spore is. A project that only consumes spores leaves it out.
    #[serde(default)]
    pub spore: Option<About>,
    /// What others may use of it.
    #[serde(default)]
    pub exports: Exports,
    /// What the exports need, by the name this spore uses for each.
    #[serde(default)]
    pub dependencies: BTreeMap<String, Dependency>,
    /// What only workflows and actions that are not exported need.
    #[serde(default)]
    pub dev_dependencies: BTreeMap<String, Dependency>,
    /// Registries by alias: each the `https` address of a Git repository.
    #[serde(default)]
    pub registries: BTreeMap<String, String>,
    /// Worker settings, in a repository that is only a spore.
    #[serde(default)]
    pub worker: Option<Worker>,
}

/// What a spore is.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct About {
    /// `@publisher/name`, or `name` for a spore that is never published.
    pub name: String,
    /// A SemVer version, needed to publish.
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
}

/// What others may use: folder names, which are also the public names.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Exports {
    /// Each a folder `workflows/<name>/`.
    #[serde(default)]
    pub workflows: Vec<String>,
    /// Each a folder `actions/<name>/`.
    #[serde(default)]
    pub actions: Vec<String>,
}

/// Where a dependency comes from: a version requirement, or a table.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Dependency {
    /// A requirement on the official registry, such as `1.2`.
    Requirement(String),
    Source(Source),
}

/// A dependency written as a table.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// The spore's own name, when the key is an alias.
    #[serde(default)]
    pub spore: Option<String>,
    /// A version requirement, as Cargo writes one.
    #[serde(default)]
    pub version: Option<String>,
    /// An alias of `[registries]`; the official registry without one.
    #[serde(default)]
    pub registry: Option<String>,
    /// The folder of a local spore, from this manifest's folder.
    #[serde(default)]
    pub path: Option<String>,
}

/// `.spore/settings.json`'s worker settings (spec/cli.md, Project folder).
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Worker {
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub slots: Option<u64>,
    #[serde(default)]
    pub disk_floor_mb: Option<u64>,
}

/// The schema as the file `spec/spore.schema.json` holds it.
pub fn schema_text() -> String {
    static SCHEMA: OnceLock<String> = OnceLock::new();
    SCHEMA
        .get_or_init(|| {
            let mut schema = schemars::schema_for!(Manifest).to_value();
            schema["$id"] = json!(SCHEMA_ADDRESS);
            schema["properties"]["format"]["const"] = json!(FORMAT);
            let mut text = serde_json::to_string_pretty(&schema).expect("a schema serializes");
            text.push('\n');
            text
        })
        .clone()
}

/// Whether `s` is lower-case letters, digits and inner hyphens, at most `max` long.
pub fn is_label(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
        && !s.ends_with('-')
}

/// The longest publisher and spore name (M2); GitHub's own limit on a login.
const NAME_MAX: usize = 39;
/// The longest export name (M2).
const EXPORT_MAX: usize = 64;

/// Whether `s` is `@publisher/name`, or `name` alone.
pub fn is_spore_name(s: &str) -> bool {
    match s.strip_prefix('@') {
        Some(rest) => rest
            .split_once('/')
            .is_some_and(|(p, n)| is_label(p, NAME_MAX) && is_label(n, NAME_MAX)),
        None => is_label(s, NAME_MAX),
    }
}

/// Whether `address` is the `https` address of a repository: a host, an optional port
/// and a path. Credentials, a query and a fragment have no place in a committed file.
pub fn is_registry(address: &str) -> bool {
    let Some((authority, path)) = address
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    let label = |l: &str| {
        !l.is_empty()
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    host.split('.').all(label)
        && port.is_none_or(|p| p.parse::<u16>().is_ok_and(|p| p > 0))
        && !path.trim_matches('/').is_empty()
        && !path.contains(|c: char| c.is_whitespace() || c.is_control() || "?#\\".contains(c))
}

/// The manifest `text` as JSON, unchecked, for what needs one part of it: what its
/// tables hold is the caller's to look at. The error is the TOML parser's.
pub fn value(text: &str) -> Result<Value, String> {
    let table = DeTable::parse(text).map_err(|e| e.message().trim().to_string())?;
    let (mut spans, mut dates) = (Spans::default(), BTreeSet::new());
    Ok(object(table.get_ref(), "", &mut spans, &mut dates))
}

/// A manifest as read: its value, where each part is, and what is wrong with it.
pub(crate) struct Read {
    pub value: Option<Value>,
    pub spans: Option<Spans>,
    pub found: Found,
    /// The manifest, when nothing in it is wrong.
    pub manifest: Option<Manifest>,
}

/// Reads and checks `text`, the manifest of the spore root `root`.
pub(crate) fn read(text: &str, root: &Path, unpacked: bool) -> Read {
    let mut found = Found::default();
    let table = match DeTable::parse(text) {
        Ok(table) => table,
        Err(e) => {
            let (line, col) = Lines::new(text).position(e.span().map_or(0, |s| s.start));
            found.push(
                Diagnostic::new("manifest.not-toml", At::settings_text(line, col, 1))
                    .arg("why", Arg::Code(e.message().trim().replace('\n', "; "))),
            );
            return Read {
                value: None,
                spans: None,
                found,
                manifest: None,
            };
        }
    };
    let mut spans = Spans::default();
    let mut dates = BTreeSet::new();
    let value = object(table.get_ref(), "", &mut spans, &mut dates);
    let first_line = text.lines().next().unwrap_or_default().len();
    spans.insert(
        "",
        Span {
            key: None,
            value: 0..first_line,
        },
    );
    let mut check = Check {
        text,
        root,
        value: &value,
        spans: &spans,
        dates: &dates,
        unpacked,
        found,
    };
    check.manifest();
    let found = check.found;
    let manifest = found
        .list
        .is_empty()
        .then(|| serde_json::from_value(value.clone()).ok())
        .flatten();
    Read {
        value: Some(value),
        spans: Some(spans),
        found,
        manifest,
    }
}

/// A table as JSON. TOML's dates and times become strings, which they are not: `dates`
/// keeps where they are.
fn object(table: &DeTable<'_>, at: &str, spans: &mut Spans, dates: &mut BTreeSet<String>) -> Value {
    let mut map = Map::new();
    for (key, value) in table.iter() {
        let child = pointer(at, key.get_ref());
        spans.insert(
            &child,
            Span {
                key: Some(key.span()),
                value: value.span(),
            },
        );
        map.insert(
            key.get_ref().to_string(),
            json_of(value, &child, spans, dates),
        );
    }
    Value::Object(map)
}

fn json_of(
    value: &Spanned<DeValue<'_>>,
    at: &str,
    spans: &mut Spans,
    dates: &mut BTreeSet<String>,
) -> Value {
    match value.get_ref() {
        DeValue::String(s) => json!(s.as_ref()),
        DeValue::Integer(n) => match i64::from_str_radix(n.as_str(), n.radix()) {
            Ok(n) => json!(n),
            // Too large for what spore reads, and still a number.
            Err(_) => json!(n.as_str().parse::<f64>().unwrap_or(f64::MAX)),
        },
        DeValue::Float(f) => json!(f.as_str().parse::<f64>().unwrap_or_default()),
        DeValue::Boolean(b) => json!(b),
        DeValue::Datetime(d) => {
            dates.insert(at.to_string());
            json!(d.to_string())
        }
        DeValue::Array(items) => Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let child = pointer(at, &i.to_string());
                    spans.insert(
                        &child,
                        Span {
                            key: None,
                            value: item.span(),
                        },
                    );
                    json_of(item, &child, spans, dates)
                })
                .collect(),
        ),
        DeValue::Table(table) => object(table, at, spans, dates),
    }
}

/// What a value must be.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Texts,
    Table,
    Whole,
}

impl Kind {
    fn words(self) -> &'static str {
        match self {
            Kind::Text => "a string",
            Kind::Texts => "a list of strings",
            Kind::Table => "a table",
            Kind::Whole => "a whole number",
        }
    }

    fn holds(self, v: &Value) -> bool {
        match self {
            Kind::Text => v.is_string(),
            Kind::Texts => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            Kind::Table => v.is_object(),
            Kind::Whole => v.is_u64(),
        }
    }
}

const TOP: [(&str, Kind); 7] = [
    ("format", Kind::Text),
    ("spore", Kind::Table),
    ("exports", Kind::Table),
    ("dependencies", Kind::Table),
    ("dev-dependencies", Kind::Table),
    ("registries", Kind::Table),
    ("worker", Kind::Table),
];
const ABOUT: [(&str, Kind); 6] = [
    ("name", Kind::Text),
    ("version", Kind::Text),
    ("description", Kind::Text),
    ("license", Kind::Text),
    ("repository", Kind::Text),
    ("keywords", Kind::Texts),
];
const EXPORTS: [(&str, Kind); 2] = [("workflows", Kind::Texts), ("actions", Kind::Texts)];
const SOURCE: [(&str, Kind); 4] = [
    ("spore", Kind::Text),
    ("version", Kind::Text),
    ("registry", Kind::Text),
    ("path", Kind::Text),
];
const WORKER: [(&str, Kind); 2] = [("slots", Kind::Whole), ("diskFloorMb", Kind::Whole)];

struct Check<'a> {
    text: &'a str,
    root: &'a Path,
    value: &'a Value,
    spans: &'a Spans,
    /// The values that are TOML dates or times, not strings.
    dates: &'a BTreeSet<String>,
    /// Whether `root` was unpacked from a spore artifact, which holds no local spore.
    unpacked: bool,
    found: Found,
}

impl<'a> Check<'a> {
    fn get(&self, at: &str) -> Option<&'a Value> {
        self.value.pointer(at)
    }

    fn text_at(&self, at: &str) -> Option<&'a str> {
        let text = self.get(at)?.as_str()?;
        (!self.dates.contains(at)).then_some(text)
    }

    /// Whether the value at `at`, or an item of the list there, is a date or a time.
    fn dated(&self, at: &str) -> bool {
        let inside = format!("{at}/");
        self.dates.contains(at) || self.dates.iter().any(|d| d.starts_with(&inside))
    }

    /// The keys of the table at `at`, none when it is absent or not a table.
    fn keys(&self, at: &str) -> Vec<&'a String> {
        let table = self.get(at).and_then(Value::as_object);
        table.into_iter().flat_map(Map::keys).collect()
    }

    /// The strings of the list at `at`, each with its pointer.
    fn list(&self, at: &str) -> Vec<(String, &'a str)> {
        let items = self.get(at).and_then(Value::as_array);
        items
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, v)| Some((pointer(at, &i.to_string()), v.as_str()?)))
            .collect()
    }

    /// An edit that puts `new` where the key at `at` is.
    fn rename(&self, at: &str, new: &str) -> Option<Edit> {
        let key = self.spans.get(at)?.key.clone()?;
        let lines = Lines::new(self.text);
        let ((line, col), (end_line, end_col)) =
            (lines.position(key.start), lines.position(key.end));
        Some(Edit::SettingsText(TextEdit {
            line,
            col,
            end_line,
            end_col,
            text: new.to_string(),
        }))
    }

    /// Checks the keys of the table at `at` and the type of each.
    fn table(&mut self, at: &str, fields: &[(&str, Kind)]) {
        let keys = self.keys(at);
        for key in &keys {
            let child = pointer(at, key);
            let Some((_, kind)) = fields.iter().find(|(name, _)| name == key) else {
                let absent = fields.iter().map(|(n, _)| *n).filter(|n| {
                    let taken: &[&String] = &keys;
                    !taken.iter().any(|k| k == n)
                });
                let near = closest(key, absent).map(str::to_string);
                let fix = near.and_then(|n| Some((self.rename(&child, &n)?, n)));
                self.found.push(match fix {
                    Some((edit, near)) => Diagnostic::new("manifest.typo-key", At::key(&child))
                        .arg("key", Arg::Key(child.clone()))
                        .fix(Fix::review(vec![edit]).arg("closest", Arg::computed(near))),
                    None => Diagnostic::new("manifest.unknown-key", At::key(&child))
                        .arg("key", Arg::Key(child.clone()))
                        .arg(
                            "allowed",
                            Arg::computed(fields.iter().map(|(n, _)| *n).collect::<Vec<_>>()),
                        ),
                });
                continue;
            };
            self.kind(&child, *kind);
        }
    }

    /// Whether the value at `at` is of `kind`; reports it when it is not.
    fn kind(&mut self, at: &str, kind: Kind) -> bool {
        let Some(value) = self.get(at) else {
            return false;
        };
        let dated = matches!(kind, Kind::Text | Kind::Texts) && self.dated(at);
        if kind.holds(value) && !dated {
            return true;
        }
        self.wrong_type(at, kind.words());
        false
    }

    fn wrong_type(&mut self, at: &str, expected: &str) {
        self.found.push(
            Diagnostic::new("manifest.wrong-type", At::value(at))
                .arg("value", Arg::Input(at.to_string()))
                .arg("expected", Arg::Code(expected.to_string())),
        );
    }

    fn manifest(&mut self) {
        self.table("", &TOP);
        match self.get("/format") {
            None if !self.found.list.iter().any(|d| renames(d, "format")) => {
                self.found
                    .push(
                        Diagnostic::new("manifest.no-format", At::value("")).fix(Fix::safe(vec![
                            Edit::SettingsText(TextEdit {
                                line: 1,
                                col: 1,
                                end_line: 1,
                                end_col: 1,
                                text: format!("format = \"{FORMAT}\"\n"),
                            }),
                        ])),
                    );
            }
            Some(Value::String(format)) if format != FORMAT => self.found.push(
                Diagnostic::new("manifest.unknown-format", At::value("/format"))
                    .arg("format", Arg::Input("/format".into())),
            ),
            _ => {}
        }
        self.about();
        self.exports();
        self.registries();
        for table in ["/dependencies", "/dev-dependencies"] {
            for key in self.keys(table) {
                self.dependency(table, key);
            }
        }
        for key in self.keys("/dev-dependencies") {
            if self.get(&pointer("/dependencies", key)).is_some() {
                let at = pointer("/dev-dependencies", key);
                self.found.push(
                    Diagnostic::new("manifest.dependency-twice", At::key(&at))
                        .arg("dependency", Arg::Key(at.clone())),
                );
            }
        }
        self.worker();
        if self.root.join(crate::SPORE_DIR).is_dir() {
            self.found
                .push(Diagnostic::new("manifest.two-roots", At::value("")));
        }
    }

    fn about(&mut self) {
        if self.get("/spore").is_none() {
            let exported = ["/exports/workflows", "/exports/actions"]
                .iter()
                .any(|at| !self.list(at).is_empty());
            let misspelt = self.found.list.iter().any(|d| renames(d, "spore"));
            if exported && !misspelt {
                self.found
                    .push(Diagnostic::new("manifest.no-spore", At::key("/exports")));
            }
            return;
        }
        self.table("/spore", &ABOUT);
        match self.text_at("/spore/name") {
            Some(name) => {
                if !is_spore_name(name) {
                    self.bad_name("/spore/name");
                }
            }
            None if self.get("/spore/name").is_none()
                && self.get("/spore").is_some_and(Value::is_object)
                && !self.found.list.iter().any(|d| renames(d, "name")) =>
            {
                self.found
                    .push(Diagnostic::new("manifest.no-name", At::key("/spore")));
            }
            None => {}
        }
        if let Some(version) = self.text_at("/spore/version") {
            if Version::parse(version).is_err() {
                self.found.push(
                    Diagnostic::new("manifest.bad-version", At::value("/spore/version"))
                        .arg("version", Arg::Input("/spore/version".into())),
                );
            }
        }
    }

    fn bad_name(&mut self, at: &str) {
        self.found.push(
            Diagnostic::new("manifest.bad-name", At::value(at))
                .arg("name", Arg::Input(at.to_string())),
        );
    }

    fn exports(&mut self) {
        self.table("/exports", &EXPORTS);
        for (kind, file) in [
            (crate::WORKFLOWS_DIR, crate::DOT_FILE),
            (ACTIONS_DIR, ACTION_FILE),
        ] {
            let mut seen = BTreeSet::new();
            for (at, name) in self.list(&pointer("/exports", kind)) {
                let name_arg = || Arg::Input(at.clone());
                if !is_label(name, EXPORT_MAX) {
                    self.found.push(
                        Diagnostic::new("manifest.bad-export", At::value(&at))
                            .arg("name", name_arg()),
                    );
                    continue;
                }
                if !seen.insert(name) {
                    self.found.push(
                        Diagnostic::new("manifest.export-twice", At::value(&at))
                            .arg("name", name_arg()),
                    );
                    continue;
                }
                let folder = self.root.join(kind).join(name);
                if !folder.join(file).is_file() {
                    self.found.push(
                        Diagnostic::new("manifest.no-such-export", At::value(&at))
                            .arg("name", name_arg())
                            .arg("path", Arg::Code(format!("{kind}/{name}/{file}"))),
                    );
                } else if kind == crate::WORKFLOWS_DIR {
                    if let Ok(graph) = crate::name(&folder) {
                        if graph != name {
                            self.found.push(
                                Diagnostic::new("manifest.export-name", At::value(&at))
                                    .arg("name", name_arg())
                                    .arg("graph", Arg::computed(graph)),
                            );
                        }
                    }
                }
            }
        }
    }

    fn registries(&mut self) {
        for alias in self.keys("/registries") {
            let at = pointer("/registries", alias);
            if !self.kind(&at, Kind::Text) {
                continue;
            }
            let address = self.text_at(&at).unwrap_or_default();
            if !is_registry(address) {
                self.found.push(
                    Diagnostic::new("manifest.bad-registry", At::value(&at))
                        .arg("address", Arg::Input(at.clone())),
                );
            }
        }
    }

    fn dependency(&mut self, table: &str, key: &str) {
        let at = pointer(table, key);
        let Some(value) = self.get(&at) else { return };
        let (name, name_at) = match value {
            Value::String(_) if !self.dates.contains(&at) => {
                self.requirement(&at);
                (key, None)
            }
            Value::Object(source) => {
                self.table(&at, &SOURCE);
                let has = |field: &str| source.contains_key(field);
                let dependency = || Arg::Key(at.clone());
                if has("version") {
                    self.requirement(&pointer(&at, "version"));
                }
                if !has("version") && !has("path") {
                    self.found.push(
                        Diagnostic::new("manifest.no-source", At::key(&at))
                            .arg("dependency", dependency()),
                    );
                }
                if let Some(alias) = source.get("registry").and_then(Value::as_str) {
                    let registry = pointer(&at, "registry");
                    if self.get(&pointer("/registries", alias)).is_none() {
                        self.found.push(
                            Diagnostic::new("manifest.unknown-registry", At::value(&registry))
                                .arg("registry", Arg::Input(registry.clone())),
                        );
                    }
                }
                if let Some(path) = source.get("path").and_then(Value::as_str) {
                    let place = pointer(&at, "path");
                    if !self.unpacked && !self.root.join(path).join(MANIFEST_FILE).is_file() {
                        self.found.push(
                            Diagnostic::new("manifest.no-such-spore", At::value(&place))
                                .arg("path", Arg::Input(place.clone())),
                        );
                    }
                }
                match source.get("spore") {
                    Some(name) => (name.as_str().unwrap_or(key), Some(pointer(&at, "spore"))),
                    None => (key, None),
                }
            }
            _ => {
                self.wrong_type(&at, "a version requirement or a table");
                return;
            }
        };
        // An alias is a bare name; a key with no `spore` is the spore's own name.
        if let Some(spore) = name_at {
            if !is_spore_name(name) {
                self.bad_name(&spore);
            }
        }
        if !is_spore_name(key) {
            self.found.push(
                Diagnostic::new("manifest.bad-dependency", At::key(&at))
                    .arg("dependency", Arg::Key(at.clone())),
            );
        }
        let published = match value {
            Value::Object(source) => !source.contains_key("path"),
            _ => true,
        };
        if published && is_spore_name(name) && !name.starts_with('@') {
            self.found.push(
                Diagnostic::new("manifest.no-publisher", At::key(&at))
                    .arg("dependency", Arg::Key(at.clone())),
            );
        }
    }

    fn requirement(&mut self, at: &str) {
        if let Some(requirement) = self.text_at(at) {
            if VersionReq::parse(requirement).is_err() {
                self.found.push(
                    Diagnostic::new("manifest.bad-requirement", At::value(at))
                        .arg("requirement", Arg::Input(at.to_string())),
                );
            }
        }
    }

    fn worker(&mut self) {
        if self.get("/worker").is_none() {
            return;
        }
        if self.root.file_name().is_some_and(|n| n == crate::SPORE_DIR) {
            self.found.push(
                Diagnostic::new("manifest.worker-in-project", At::key("/worker"))
                    .arg("key", Arg::Key("/worker".into())),
            );
            return;
        }
        self.table("/worker", &WORKER);
        if self.get("/worker/slots") == Some(&json!(0)) {
            self.wrong_type("/worker/slots", "a whole number from 1");
        }
    }
}

/// Whether `d` says a key is `name` misspelt, so `name` is not also missing.
fn renames(d: &Diagnostic, name: &str) -> bool {
    d.code == "manifest.typo-key"
        && d.fixes
            .iter()
            .flat_map(|f| &f.edits)
            .any(|e| matches!(e, Edit::SettingsText(t) if t.text == name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(text: &str) -> Vec<&'static str> {
        let read = read(text, Path::new("/nowhere"), false);
        read.found.list.iter().map(|d| d.code).collect()
    }

    #[test]
    fn a_full_manifest_reads_into_its_types() {
        let text = r#"
format = "runspore.spore/0.1"

[spore]
name = "@acme/images"
version = "1.4.0"
keywords = ["images"]

[dependencies]
"@acme/text" = "1.2"
shots = { spore = "@lee/screenshots", version = "0.3", registry = "team" }

[dev-dependencies]
"@acme/fixtures" = ">=2, <3"

[registries]
team = "https://github.com/acme/spores.git"

[worker]
slots = 2
"#;
        assert_eq!(codes(text), [""; 0]);
        let manifest = read(text, Path::new("/nowhere"), false).manifest.unwrap();
        assert_eq!(manifest.spore.unwrap().name, "@acme/images");
        assert_eq!(
            manifest.dependencies["@acme/text"],
            Dependency::Requirement("1.2".into())
        );
        assert!(matches!(&manifest.dependencies["shots"],
            Dependency::Source(s) if s.registry.as_deref() == Some("team")));
        assert_eq!(manifest.worker.unwrap().slots, Some(2));
    }

    #[test]
    fn a_project_that_only_consumes_needs_no_spore_table() {
        let text = "format = \"runspore.spore/0.1\"\n[dependencies]\n\"@acme/checks\" = \"0.2\"\n";
        assert_eq!(codes(text), [""; 0]);
    }

    #[test]
    fn every_problem_is_found_at_once_and_only_once() {
        let text = r#"
format = "runspore.spore/9"
[spore]
nmae = "x"
version = "1.4"
[dependencies]
"@acme/text" = "one"
plain = "1"
"@a/b" = { registry = "nope" }
"@a/c" = 3
"#;
        let mut got = codes(text);
        got.sort_unstable();
        assert_eq!(
            got,
            [
                "manifest.bad-requirement",
                "manifest.bad-version",
                "manifest.no-publisher",
                "manifest.no-source",
                "manifest.typo-key",
                "manifest.unknown-format",
                "manifest.unknown-registry",
                "manifest.wrong-type",
            ]
        );
    }

    #[test]
    fn a_date_or_a_large_number_is_not_a_string() {
        let head = format!("format = \"{FORMAT}\"\n");
        for body in [
            "[spore]\nname = \"demo\"\ndescription = 2027-01-01\n",
            "[spore]\nname = \"demo\"\nversion = 10:30:00\n",
            "[spore]\nname = \"demo\"\nkeywords = [\"a\", 2027-01-01]\n",
            "[dependencies]\n\"@a/b\" = 2027-01-01\n",
            "[spore]\nname = \"demo\"\ndescription = 9223372036854775808\n",
            "[worker]\nslots = 0xffffffffffffffffff\n",
            "[registries]\nteam = 2027-01-01T10:30:00Z\n",
        ] {
            assert_eq!(
                codes(&format!("{head}{body}")),
                ["manifest.wrong-type"],
                "{body}"
            );
        }
    }

    #[test]
    fn a_registry_address_names_a_host_and_a_repository() {
        for good in [
            "https://github.com/acme/spores.git",
            "https://git.example.com:8443/spores",
            "https://localhost/spores",
        ] {
            assert!(is_registry(good), "{good}");
        }
        for bad in [
            "https://#repo",
            "https:///repo",
            "https://github.com",
            "https://github.com/",
            "https://:443/repo",
            "https://host:port/repo",
            "https://-a.com/repo",
            "https://user:token@github.com/acme/spores",
            "https://github.com/acme/spores?ref=x",
            "http://github.com/acme/spores",
            "git@github.com:acme/spores.git",
            "https://github.com/acme spores",
        ] {
            assert!(!is_registry(bad), "{bad}");
        }
    }

    #[test]
    fn names_are_lower_case_labels() {
        for good in ["@acme/images", "images", "@a/b", "@web-tree/run-2"] {
            assert!(is_spore_name(good), "{good}");
        }
        for bad in [
            "",
            "@acme",
            "@acme/",
            "acme/images",
            "@Acme/x",
            "@a/b/c",
            "-a",
            "a-",
            "a_b",
        ] {
            assert!(!is_spore_name(bad), "{bad}");
        }
    }

    /// The hand-written checks and the published schema agree on shape.
    #[test]
    fn the_schema_and_the_checks_agree() {
        let schema: Value = serde_json::from_str(&schema_text()).unwrap();
        let validator = jsonschema::draft202012::new(&schema).unwrap();
        let shape = [
            "manifest.typo-key",
            "manifest.unknown-key",
            "manifest.wrong-type",
            "manifest.no-format",
            "manifest.unknown-format",
            "manifest.no-name",
        ];
        for body in [
            "",
            "[spore]\nname = \"a\"",
            "[spore]\nversion = \"1.0.0\"",
            "[spore]\nname = 1",
            "[exports]\nworkflows = \"a\"",
            "[dependencies]\na = { path = \"a\" }",
            "[dependencies]\na = { pth = \"a\" }",
            "[dependencies]\na = 1",
            "[registries]\na = 1",
            "[worker]\nslots = 0",
            "[worker]\nslots = 1",
            "extra = 1",
        ] {
            let text = format!("format = \"{FORMAT}\"\n{body}\n");
            let read = read(&text, Path::new("/nowhere"), false);
            let refused = read.found.list.iter().any(|d| shape.contains(&d.code));
            assert_eq!(
                validator.is_valid(read.value.as_ref().unwrap()),
                !refused,
                "{body}"
            );
        }
    }
}
