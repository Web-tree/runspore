//! The SWL `dot` fixtures (`conformance/swl/fixtures/dot`, SWL `spec/fixtures.md`)
//! against the build.
//!
//! A fixture gives a `workflow.dot` and a `settings.json` in SWL-DOT and either the
//! normalized definition they give or that they are rejected. This runner is the
//! adapter between SWL and the build: it writes the two files as a Runspore workflow
//! folder, builds it, and reads the definition back out of the package.
//! `conformance/swl/README.md` lists what the adapter translates.

use std::fs;
use std::path::{Path, PathBuf};

use runspore_build::{check, Machine};
use runspore_kernel::transition;
use runspore_types::canonical;
use runspore_types::digest;
use runspore_types::model::{event_kind, CODEC_VERSION, SEMANTICS_VERSION_0_2};
use runspore_types::reducer::{Envelope, Identity, Limits, TransitionRequest};
use serde_json::{json, Map, Value};

/// The profiles this build claims. A fixture runs when it needs only these.
const CLAIMED: &[&str] = &["core", "parallel"];

/// The dialect the runner writes into each fixture's graph: SWL-DOT has no dialect
/// line, and the build reads nothing without one.
const DIALECT: &str = "runspore/0.3";
const FORMAT: &str = "runspore.workflow/0.3";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/swl/fixtures/dot")
}

fn load(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A scratch folder holding one fixture as a workflow folder.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, dot: &str, settings: &Value) -> Self {
        let dir =
            std::env::temp_dir().join(format!("runspore-swl-dot-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a scratch folder");
        fs::write(dir.join("workflow.dot"), dot).expect("workflow.dot");
        fs::write(
            dir.join("settings.json"),
            serde_json::to_string_pretty(settings).expect("settings"),
        )
        .expect("settings.json");
        Self(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The fixture's graph with the dialect line the build needs, inserted after the
/// opening brace. A source without a brace is left alone, and the build reports it.
fn with_dialect(source: &str) -> String {
    match source.find('{') {
        Some(at) => format!(
            "{}{{\n  dialect = {};{}",
            &source[..at],
            Value::String(DIALECT.into()),
            &source[at + 1..]
        ),
        None => source.to_string(),
    }
}

/// The fixture's settings as Runspore settings: `format` added, `requires` dropped
/// (the format says which profiles run), and each action given the kind `external`
/// and no `inputSchema`, which Runspore's settings do not have. Everything else is
/// kept as written, so a settings file the standard rejects is rejected here too.
fn settings(fixture: &Value) -> Value {
    let mut out = fixture["settings"].as_object().cloned().unwrap_or_default();
    out.remove("requires");
    out.insert("format".into(), json!(FORMAT));
    if let Some(Value::Object(actions)) = out.get_mut("actions") {
        for action in actions.values_mut() {
            if let Value::Object(action) = action {
                action.entry("kind").or_insert(json!("external"));
                action.remove("inputSchema");
            }
        }
    }
    Value::Object(out)
}

/// The package read back as the definition the fixture expects: `language` and
/// `requires` restored, `outcomes` as `routes`, and what Runspore adds on its own
/// taken out again: each action's kind, the default retry, and `format`.
fn definition(package: &Value, fixture: &Value) -> Value {
    let mut out = Map::new();
    out.insert("language".into(), json!("swl"));
    for key in ["name", "start"] {
        out.insert(key.into(), package[key].clone());
    }
    if let Some(requires) = fixture["settings"].get("requires") {
        out.insert("requires".into(), requires.clone());
    }
    let expected_actions = fixture["expect"]["definition"]["actions"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut actions = Map::new();
    for (id, action) in package["actions"].as_object().into_iter().flatten() {
        let mut action = action.as_object().cloned().unwrap_or_default();
        action.remove("kind");
        action.remove("retry");
        // Runspore's settings do not carry an action's inputSchema (see `settings`).
        if let Some(schema) = expected_actions.get(id).and_then(|a| a.get("inputSchema")) {
            action.insert("inputSchema".into(), schema.clone());
        }
        actions.insert(id.clone(), Value::Object(action));
    }
    out.insert("actions".into(), Value::Object(actions));
    let mut nodes = Map::new();
    for (id, node) in package["nodes"].as_object().into_iter().flatten() {
        let mut node = node.as_object().cloned().unwrap_or_default();
        if let Some(outcomes) = node.remove("outcomes") {
            node.insert("routes".into(), outcomes);
        }
        nodes.insert(id.clone(), Value::Object(node));
    }
    out.insert("nodes".into(), Value::Object(nodes));
    Value::Object(out)
}

/// Whether the kernel accepts the package: a package the build produced and the
/// kernel refuses is a check the build missed.
fn kernel_accepts(package: &Value) -> Result<(), String> {
    let graph = canonical::to_vec(package).map_err(|e| e.to_string())?;
    let request = TransitionRequest {
        identity: Identity {
            package_digest: digest::package(&graph),
            kernel_digest: "swl-dot-fixtures".into(),
            semantics_version: SEMANTICS_VERSION_0_2.into(),
            codec_version: CODEC_VERSION.into(),
        },
        graph,
        snapshot: None,
        input_event: Envelope {
            event_id: "e1".into(),
            sequence: 1,
            accepted_at_ms: 1_000,
            kind: event_kind::RUN_STARTED.into(),
            payload: canonical::to_vec(
                &json!({"tenant": "default", "runId": "check", "input": {}}),
            )
            .expect("payload is canonical"),
        },
        frozen_limits: Limits::default(),
    };
    transition(&request)
        .map(|_| ())
        .map_err(|failure| format!("{}: {}", failure.code, failure.details))
}

fn claims(fixture: &Value) -> bool {
    fixture["profiles"].as_array().is_some_and(|profiles| {
        profiles
            .iter()
            .all(|p| CLAIMED.contains(&p.as_str().unwrap_or("")))
    })
}

/// One test, so the report is printed once and read as a whole.
#[test]
fn every_dot_fixture_passes() {
    let mut paths: Vec<PathBuf> = fs::read_dir(fixtures())
        .expect("the dot fixtures")
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    assert!(paths.len() >= 17, "{} dot fixtures", paths.len());
    let mut failed = Vec::new();
    let mut skipped = Vec::new();
    let mut passed = 0;
    for path in &paths {
        let fixture = load(path);
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !claims(&fixture) {
            skipped.push(name);
            continue;
        }
        let source = fixture["source"].as_str().expect("source");
        let folder = Folder::new(&name, &with_dialect(source), &settings(&fixture));
        let checked = check(&folder.0, &Machine::unchecked()).expect("the folder reads");
        let rejected = fixture["expect"]["rejected"].as_bool().unwrap_or(false);
        match (&checked.built, rejected) {
            (Some(_), true) => failed.push((name, "built, and the standard rejects it".into())),
            (None, false) => failed.push((
                name,
                format!("rejected:\n{}", checked.report.short().trim_end()),
            )),
            (None, true) => passed += 1,
            (Some(built), false) => {
                if let Err(why) = kernel_accepts(&built.package) {
                    failed.push((name, format!("the kernel refuses the package: {why}")));
                    continue;
                }
                let got = definition(&built.package, &fixture);
                let want = &fixture["expect"]["definition"];
                if got == *want {
                    passed += 1;
                } else {
                    failed.push((
                        name,
                        format!(
                            "the definition differs:\n--- expected\n{}\n--- got\n{}",
                            serde_json::to_string_pretty(want).unwrap_or_default(),
                            serde_json::to_string_pretty(&got).unwrap_or_default()
                        ),
                    ));
                }
            }
        }
    }
    let mut report = format!(
        "SWL dot fixtures: {passed} passed, {} failed, {} skipped\n",
        failed.len(),
        skipped.len()
    );
    for (name, why) in &failed {
        report.push_str(&format!("\nFAILED {name}: {why}\n"));
    }
    for name in &skipped {
        report.push_str(&format!(
            "skipped {name}: needs a profile this build does not claim\n"
        ));
    }
    println!("{report}");
    assert!(failed.is_empty(), "{report}");
    assert!(passed >= 17, "{report}");
}
