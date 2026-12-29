//! A workflow's endings (spec/dot.md §4, kernel.md W16): `outcomes` and
//! `outputSchemas` in `settings.json`, `outcome` on a complete step in `workflow.dot`,
//! the build's rules S2–S6 of the SWL subworkflows profile, and the package they give.

use std::path::{Path, PathBuf};

use runspore_build::{check, Checked, Machine};
use serde_json::{json, Map, Value};

/// A workflow folder in a fresh temporary directory, removed when dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(dot: &str, settings: &Value) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "runspore-endings-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("workflow.dot"), dot).unwrap();
        std::fs::write(
            dir.join("settings.json"),
            serde_json::to_string_pretty(settings).unwrap(),
        )
        .unwrap();
        Self(dir)
    }

    fn file(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn check(&self) -> Checked {
        check(&self.0, &Machine::examples()).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `review` waits for a review and ends `approved` or `withdrawn`.
const REVIEW: &str = r#"digraph "review" {
  dialect = "runspore/0.2";
  start   = "wait";

  wait      [kind="await-signal"];
  approved  [kind="complete", outcome="approved"];
  withdrawn [kind="complete", outcome="withdrawn"];

  wait -> approved  [on="approved"];
  wait -> withdrawn [on="withdrawn"];
}
"#;

fn review_settings() -> Value {
    json!({
        "format": "runspore.workflow/0.2",
        "outcomes": ["approved", "withdrawn"],
        "outputSchemas": {"approved": "schemas/approved.json"},
        "nodes": {
            "wait": {"signal": "review"},
            "approved": {"output": {"reviewer": {"$get": ["from", "output", "reviewer"]}}}
        }
    })
}

#[test]
fn the_package_carries_the_endings() {
    let folder = Folder::new(REVIEW, &review_settings());
    folder.file(
        "schemas/approved.json",
        r##"{"type": "object", "required": ["reviewer"], "properties": {"reviewer": {"$ref": "#/$defs/name"}}, "$defs": {"name": {"type": "string"}}}"##,
    );
    let checked = folder.check();
    let built = checked
        .built
        .unwrap_or_else(|| panic!("not built: {}", checked.report.short()));
    let package = built.package;
    assert_eq!(package["outcomes"], json!(["approved", "withdrawn"]));
    // The schema file is read and its `$ref`s inlined, as a step's are.
    assert_eq!(
        package["outputSchemas"],
        json!({"approved": {"type": "object", "required": ["reviewer"],
                            "properties": {"reviewer": {"type": "string"}}}})
    );
    assert_eq!(package["nodes"]["approved"]["outcome"], json!("approved"));
    assert_eq!(package["nodes"]["withdrawn"]["outcome"], json!("withdrawn"));
    assert_eq!(package["nodes"]["wait"].get("outcome"), None);
}

/// 0.3: a gather can be a named ending. `outcome` on the gather goes into the package
/// beside its gather members, and the kernel accepts the package.
#[test]
fn a_gather_can_be_a_named_ending() {
    let dot = r#"digraph "two-reviews" {
  dialect = "runspore/0.3";
  start   = "ask";

  ask      [kind="await-signal"];
  first    [kind="await-signal"];
  second   [kind="await-signal"];
  approved [kind="complete", outcome="approved", need="all"];

  ask -> {first second};
  {first second} -> approved;
}
"#;
    let settings = json!({
        "format": "runspore.workflow/0.3",
        "outcomes": ["approved"],
        "nodes": {
            "ask": {"signal": "go"},
            "first": {"signal": "first"},
            "second": {"signal": "second"}
        }
    });
    let checked = Folder::new(dot, &settings).check();
    let built = checked
        .built
        .unwrap_or_else(|| panic!("not built: {}", checked.report.short()));
    let package = built.package;
    assert_eq!(package["outcomes"], json!(["approved"]));
    assert_eq!(
        package["nodes"]["ask"]["outcomes"],
        json!({"ok": ["first", "second"]})
    );
    assert_eq!(package["nodes"]["approved"]["outcome"], json!("approved"));
    assert_eq!(package["nodes"]["approved"]["need"], json!("all"));
}

/// A workflow with no endings builds the package it always did: no `outcomes`, no
/// `outputSchemas`, no `outcome` on its complete step.
#[test]
fn a_workflow_without_endings_builds_as_before() {
    let dot = "digraph \"plain\" {\n  dialect = \"runspore/0.2\";\n  start   = \"build\";\n\n  build [label=\"Build\"];\n  done  [kind=\"complete\"];\n  bad   [kind=\"fail\"];\n\n  build -> done;\n  build -> bad [on=\"red\"];\n}\n";
    let settings = json!({
        "format": "runspore.workflow/0.2",
        "actions": {"build": {"kind": "command", "argv": ["make"], "effect": "idempotent",
                              "outcomes": ["ok", "red"]}},
        "nodes": {"build": {"action": "build"},
                  "bad": {"error": {"code": "build.red", "message": "red"}}}
    });
    let package = Folder::new(dot, &settings).check().built.unwrap().package;
    assert_eq!(package.get("outcomes"), None);
    assert_eq!(package.get("outputSchemas"), None);
    assert_eq!(package["nodes"]["done"], json!({"kind": "complete"}));
}

/// A workflow without `outcomes` may end at fail steps alone; one with no ending but
/// `ok` may still write it.
#[test]
fn ok_is_the_default_ending() {
    let dot = "digraph \"failing\" {\n  dialect = \"runspore/0.2\";\n  start   = \"bad\";\n\n  bad [kind=\"fail\"];\n}\n";
    let settings = json!({"format": "runspore.workflow/0.2",
                          "nodes": {"bad": {"error": {"code": "x", "message": "y"}}}});
    let checked = Folder::new(dot, &settings).check();
    assert!(
        checked.report.codes().is_empty(),
        "{}",
        checked.report.short()
    );

    let dot = "digraph \"one\" {\n  dialect = \"runspore/0.2\";\n  start   = \"done\";\n\n  done [kind=\"complete\", outcome=\"ok\"];\n}\n";
    let settings = json!({"format": "runspore.workflow/0.2"});
    let checked = Folder::new(dot, &settings).check();
    assert!(
        checked.report.codes().is_empty(),
        "{}",
        checked.report.short()
    );
    let other = dot.replace("outcome=\"ok\"", "outcome=\"done\"");
    let checked = Folder::new(&other, &settings).check();
    assert_eq!(checked.report.codes(), ["workflow.undeclared-outcome"]);
}

/// `outcome` is authoritative in `workflow.dot`, like `kind`: `settings.json` must not
/// give it, and an arrow does not take it.
#[test]
fn outcome_comes_from_workflow_dot_only() {
    let mut settings = review_settings();
    settings["outputSchemas"] = json!({"approved": {"type": "object"}});
    settings["nodes"]["withdrawn"] = json!({"outcome": "withdrawn"});
    let checked = Folder::new(REVIEW, &settings).check();
    assert_eq!(checked.report.codes(), ["node.from-dot"]);

    let arrow = REVIEW.replace(
        "wait -> withdrawn [on=\"withdrawn\"];",
        "wait -> withdrawn [on=\"withdrawn\", outcome=\"withdrawn\"];",
    );
    settings["nodes"]
        .as_object_mut()
        .unwrap()
        .remove("withdrawn");
    let checked = Folder::new(&arrow, &settings).check();
    assert_eq!(checked.report.codes(), ["dot.misplaced-attribute"]);

    let twice = REVIEW.replace(
        "approved  [kind=\"complete\", outcome=\"approved\"];",
        "approved  [kind=\"complete\", outcome=\"approved\"];\n  approved  [outcome=\"withdrawn\"];",
    );
    let checked = Folder::new(&twice, &settings).check();
    assert_eq!(checked.report.codes(), ["dot.repeated-attribute"]);
}

// ---------------------------------------------------------------------------
// The SWL subworkflows fixtures, rewritten into Runspore folders
// ---------------------------------------------------------------------------

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/swl/fixtures/definition")
}

/// The `workflow.dot` and `settings.json` of an SWL definition. Topology, kinds and
/// each node's `outcome` go to DOT, where they are authoritative; everything else to
/// the settings. An SWL action, which names no implementation, becomes a command.
fn folder_of(definition: &Value) -> Folder {
    let name = definition["name"].as_str().unwrap();
    let mut dot = format!(
        "digraph \"{name}\" {{\n  dialect = \"runspore/0.2\";\n  start   = \"{}\";\n\n",
        definition["start"].as_str().unwrap()
    );
    let mut arrows = String::new();
    let mut nodes = Map::new();
    for (id, node) in definition["nodes"].as_object().unwrap() {
        let mut attrs = vec![format!("kind=\"{}\"", node["kind"].as_str().unwrap())];
        if let Some(outcome) = node.get("outcome").and_then(Value::as_str) {
            attrs.push(format!("outcome=\"{outcome}\""));
        }
        dot += &format!("  {id} [{}];\n", attrs.join(", "));
        for (on, to) in node
            .get("routes")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            arrows += &format!("  {id} -> {} [on=\"{on}\"];\n", to.as_str().unwrap());
        }
        let mut fields = node.as_object().unwrap().clone();
        for key in ["kind", "outcome", "routes"] {
            fields.remove(key);
        }
        if !fields.is_empty() {
            nodes.insert(id.clone(), Value::Object(fields));
        }
    }
    dot += &format!("\n{arrows}}}\n");

    let mut settings = Map::new();
    settings.insert("format".into(), json!("runspore.workflow/0.2"));
    for key in ["inputSchema", "outcomes", "outputSchemas"] {
        if let Some(value) = definition.get(key) {
            settings.insert(key.into(), value.clone());
        }
    }
    let mut actions = Map::new();
    for (id, action) in definition["actions"].as_object().into_iter().flatten() {
        let mut action = action.as_object().unwrap().clone();
        action.insert("kind".into(), json!("command"));
        action.insert("argv".into(), json!(["make", id]));
        actions.insert(id.clone(), Value::Object(action));
    }
    settings.insert("actions".into(), Value::Object(actions));
    settings.insert("nodes".into(), Value::Object(nodes));
    Folder::new(&dot, &Value::Object(settings))
}

/// Each fixture's child definition gives the fixture's verdict, by the build's code
/// for the rule. S1 has no Runspore counterpart: its child is valid.
#[test]
fn the_swl_subworkflows_fixtures_give_their_verdicts() {
    let cases = [
        ("subworkflows-s1-without-profile", None),
        (
            "subworkflows-s2-reserved-outcome",
            Some("workflow.reserved-outcome"),
        ),
        (
            "subworkflows-s3-undeclared-outcome",
            Some("workflow.undeclared-outcome"),
        ),
        (
            "subworkflows-s4-unreached-outcome",
            Some("workflow.unended-outcome"),
        ),
        (
            "subworkflows-s5-schema-for-undeclared",
            Some("workflow.schema-unknown-outcome"),
        ),
        (
            "subworkflows-s6-outcome-on-activity",
            Some("dot.outcome-not-complete"),
        ),
    ];
    for (fixture, code) in cases {
        let text = std::fs::read_to_string(fixtures().join(format!("{fixture}.json"))).unwrap();
        let fixture_json: Value = serde_json::from_str(&text).unwrap();
        let expected = &fixture_json["expect"]["errors"];
        assert_eq!(expected.as_array().map(Vec::len), Some(1), "{fixture}");
        let child = &fixture_json["definition"]["workflows"]["review"];
        let checked = folder_of(child).check();
        match code {
            Some(code) => assert_eq!(
                checked.report.codes(),
                [code.to_string()],
                "{fixture}: {}",
                checked.report.short()
            ),
            None => assert!(
                checked.built.is_some(),
                "{fixture}: {}",
                checked.report.short()
            ),
        }
    }
}
