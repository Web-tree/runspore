//! Workflow actions (spec/dot.md §2 and §4, kernel.md W17): a step whose action is a
//! child workflow in `workflows/` of the root's folder, the closure the package and
//! the artifact carry, the build's rules for them, and the SWL subworkflows fixtures
//! `subworkflows-w*` and `subworkflows-valid-*` rewritten into Runspore folders.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use runspore_build::{check, Checked, Machine};
use runspore_types::artifact::{EntryKind, Owner};
use serde_json::{json, Map, Value};

/// A folder tree in a fresh temporary directory, removed when dropped.
struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "runspore-workflow-actions-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn folder(&self, path: &str, dot: &str, settings: &Value) {
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{path}/")
        };
        self.file(&format!("{prefix}workflow.dot"), dot);
        self.file(
            &format!("{prefix}settings.json"),
            &serde_json::to_string_pretty(settings).unwrap(),
        );
    }

    fn check(&self) -> Checked {
        let mut checked = check(&self.0, &Machine::examples()).unwrap();
        checked.report.set_folder("release");
        checked
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const RELEASE: &str = r#"digraph "release" {
  dialect = "runspore/0.2";
  start   = "build";

  build   [label="Build"];
  review  [label="Review"];
  publish [kind="complete"];
  abandon [kind="fail"];

  build -> review;
  review -> publish [on="approved"];
  review -> abandon [on="withdrawn"];
}
"#;

fn release_settings() -> Value {
    json!({
        "format": "runspore.workflow/0.2",
        "actions": {
            "build": {"kind": "command", "argv": ["make"], "effect": "idempotent"},
            "review": {"kind": "workflow", "workflow": "review", "effect": "idempotent"}
        },
        "nodes": {
            "build": {"action": "build"},
            "review": {"action": "review", "input": {"pr": {"$get": ["nodes", "build", "output", "pr"]}}},
            "abandon": {"error": {"code": "release.withdrawn", "message": "withdrawn"}}
        }
    })
}

/// `review` tells `notify`, waits for a review and ends `approved` or `withdrawn`.
const REVIEW: &str = r#"digraph "review" {
  dialect = "runspore/0.2";
  start   = "post";

  post      [label="Ask"];
  wait      [kind="await-signal"];
  approved  [kind="complete", outcome="approved"];
  withdrawn [kind="complete", outcome="withdrawn"];

  post -> wait;
  wait -> approved  [on="approved"];
  wait -> withdrawn [on="withdrawn"];
}
"#;

fn review_settings() -> Value {
    json!({
        "format": "runspore.workflow/0.2",
        "outcomes": ["approved", "withdrawn"],
        "actions": {"post": {"kind": "workflow", "workflow": "notify", "effect": "idempotent"}},
        "nodes": {
            "post": {"action": "post", "instructions": "instructions/post.md"},
            "wait": {"signal": "review"}
        }
    })
}

const NOTIFY: &str = r#"digraph "notify" {
  dialect = "runspore/0.2";
  start   = "send";

  send [label="Send"];
  sent [kind="complete"];

  send -> sent;
}
"#;

fn notify_settings(effect: &str) -> Value {
    json!({
        "format": "runspore.workflow/0.2",
        "actions": {"send": {"kind": "command", "argv": ["echo", "hi"], "effect": effect}},
        "nodes": {"send": {"action": "send"}}
    })
}

/// `release`, which runs `review`, which runs `notify`.
fn closure() -> Tree {
    let tree = Tree::new();
    tree.folder("", RELEASE, &release_settings());
    tree.folder("workflows/review", REVIEW, &review_settings());
    tree.file(
        "workflows/review/instructions/post.md",
        "Ask for a review.\n",
    );
    tree.folder("workflows/notify", NOTIFY, &notify_settings("idempotent"));
    tree
}

#[test]
fn the_package_and_the_artifact_carry_the_closure() {
    let checked = closure().check();
    let built = checked
        .built
        .unwrap_or_else(|| panic!("not built: {}", checked.report.short()));
    let package = &built.package;
    // A workflow action stays as written: no retry is added to it.
    assert_eq!(
        package["actions"]["review"],
        json!({"kind": "workflow", "workflow": "review", "effect": "idempotent"})
    );
    let workflows = package["workflows"].as_object().unwrap();
    assert_eq!(
        workflows.keys().collect::<Vec<_>>(),
        ["notify", "review"],
        "every child of the closure, nested ones included, in the root's map"
    );
    assert_eq!(workflows["review"]["name"], json!("review"));
    assert_eq!(
        workflows["review"]["outcomes"],
        json!(["approved", "withdrawn"])
    );
    assert_eq!(workflows["review"].get("workflows"), None);
    assert_eq!(
        workflows["notify"]["actions"]["send"]["retry"],
        json!({"maxAttempts": 3}),
        "a child's package is built as any other"
    );

    // Each child's files are sealed under its folder, with the child's own owners: a
    // child run takes its step files from there.
    let sealed = built.seal().unwrap();
    let entries: Vec<(&str, EntryKind)> = sealed
        .manifest
        .entries
        .iter()
        .map(|e| (e.path.as_str(), e.kind))
        .collect();
    assert_eq!(
        entries,
        [
            ("settings.json", EntryKind::Source),
            ("workflow.dot", EntryKind::Source),
            ("workflows/notify/settings.json", EntryKind::Source),
            ("workflows/notify/workflow.dot", EntryKind::Source),
            (
                "workflows/review/instructions/post.md",
                EntryKind::Instructions
            ),
            ("workflows/review/settings.json", EntryKind::Source),
            ("workflows/review/workflow.dot", EntryKind::Source),
        ]
    );
    let owners: Vec<(&str, &Owner)> = sealed
        .manifest
        .entries
        .iter()
        .filter_map(|e| Some((e.path.as_str(), e.owner.as_ref()?)))
        .collect();
    assert_eq!(
        owners,
        [(
            "workflows/review/instructions/post.md",
            &Owner::Node("post".into())
        )],
        "the child's own step owns it"
    );
}

/// A child folder built by itself carries the siblings it runs, their files included:
/// each under its folder, with its own owners, as the root's build seals them.
#[test]
fn a_child_built_alone_seals_the_files_of_the_children_it_runs() {
    let tree = closure();
    let mut notify = notify_settings("idempotent");
    notify["nodes"]["send"]["instructions"] = json!("instructions/send.md");
    tree.folder("workflows/notify", NOTIFY, &notify);
    tree.file("workflows/notify/instructions/send.md", "Send it.\n");
    let checked = check(&tree.0.join("workflows/review"), &Machine::examples()).unwrap();
    let built = checked
        .built
        .unwrap_or_else(|| panic!("not built: {}", checked.report.short()));
    assert!(built.package["workflows"]["notify"].is_object());
    let sealed = built.seal().unwrap();
    let entries: Vec<(&str, EntryKind, Option<&Owner>)> = sealed
        .manifest
        .entries
        .iter()
        .map(|e| (e.path.as_str(), e.kind, e.owner.as_ref()))
        .collect();
    let send = Owner::Node("send".into());
    let post = Owner::Node("post".into());
    assert_eq!(
        entries,
        [
            ("instructions/post.md", EntryKind::Instructions, Some(&post)),
            ("settings.json", EntryKind::Source, None),
            ("workflow.dot", EntryKind::Source, None),
            (
                "workflows/notify/instructions/send.md",
                EntryKind::Instructions,
                Some(&send)
            ),
            ("workflows/notify/settings.json", EntryKind::Source, None),
            ("workflows/notify/workflow.dot", EntryKind::Source, None),
        ]
    );
}

/// The package digest covers every child: a change in one is another package.
#[test]
fn a_change_in_a_child_changes_the_package() {
    let tree = closure();
    let before = tree.check().built.unwrap().seal().unwrap().manifest.main;
    tree.folder("workflows/notify", NOTIFY, &notify_settings("pure"));
    let after = tree.check().built.unwrap().seal().unwrap().manifest.main;
    assert_ne!(before, after);
}

/// A problem in a child's file is reported at that file, under the root's folder.
#[test]
fn a_childs_problem_points_at_the_childs_file() {
    let tree = closure();
    let mut settings = notify_settings("idempotent");
    settings["actions"]["send"]["effect"] = json!("sometimes");
    tree.folder("workflows/notify", NOTIFY, &settings);
    let checked = tree.check();
    assert!(checked.built.is_none());
    assert_eq!(checked.report.codes(), ["action.unknown-effect"]);
    let short = checked.report.short();
    assert!(
        short.starts_with("release/workflows/notify/settings.json:"),
        "{short}"
    );
    let json = checked.report.json();
    assert_eq!(
        json["diagnostics"][0]["file"],
        json!("release/workflows/notify/settings.json")
    );
    assert_eq!(json["problems"], json!("1"));
    assert!(checked
        .report
        .text("x")
        .ends_with("1 problem in release. Nothing was run.\n"));
}

/// The routes of a step that runs a workflow are checked against the child's endings.
#[test]
fn the_routes_follow_the_childs_endings() {
    let tree = closure();
    let mut settings = review_settings();
    settings["outcomes"] = json!(["approved", "withdrawn", "expired"]);
    tree.folder("workflows/review", &REVIEW.replace(
        "  wait -> withdrawn [on=\"withdrawn\"];",
        "  wait -> withdrawn [on=\"withdrawn\"];\n  expired [kind=\"complete\", outcome=\"expired\"];\n  wait -> expired [on=\"expired\"];",
    ), &settings);
    assert_eq!(tree.check().report.codes(), ["dot.missing-child-arrow"]);
}

// ---------------------------------------------------------------------------
// The SWL subworkflows fixtures, rewritten into Runspore folders
// ---------------------------------------------------------------------------

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/swl/fixtures/definition")
}

/// The `workflow.dot` and `settings.json` of an SWL definition. Topology, kinds and
/// each node's `outcome` go to DOT, where they are authoritative; everything else to
/// the settings. An SWL action with `workflow` becomes a workflow action, every
/// member kept; one that names no implementation becomes a command.
fn write_definition(tree: &Tree, path: &str, definition: &Value) {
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
        if action.contains_key("workflow") {
            action.insert("kind".into(), json!("workflow"));
        } else {
            action.insert("kind".into(), json!("command"));
            action.insert("argv".into(), json!(["make", id]));
        }
        actions.insert(id.clone(), Value::Object(action));
    }
    settings.insert("actions".into(), Value::Object(actions));
    settings.insert("nodes".into(), Value::Object(nodes));
    tree.folder(path, &dot, &Value::Object(settings));
}

/// A definition and the closure in its `workflows`, as a root folder and one folder
/// per entry, keyed as the entry is. An entry's own `workflows` go inside its folder.
fn write_closure(tree: &Tree, path: &str, definition: &Value) {
    write_definition(tree, path, definition);
    let prefix = if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    };
    for (key, entry) in definition
        .get("workflows")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let child = format!("{prefix}workflows/{key}");
        write_closure(tree, &child, entry);
        if entry.get("workflows").is_some() {
            std::fs::create_dir_all(tree.0.join(&child).join("workflows")).unwrap();
        }
    }
}

/// Each fixture gives its verdict: the build's code for the rule it breaks, or a
/// build. Every SWL subworkflows rule W1–W6 has a Runspore counterpart.
#[test]
fn the_swl_subworkflows_fixtures_give_their_verdicts() {
    let cases = [
        ("subworkflows-valid-release", None),
        ("subworkflows-valid-shared-ending", None),
        ("subworkflows-valid-three-deep", None),
        ("subworkflows-valid-unsafe-child", None),
        (
            "subworkflows-route-incomplete-child-ending",
            Some("dot.missing-child-arrow"),
        ),
        (
            "subworkflows-w1-no-workflows-map",
            Some("action.unknown-workflow"),
        ),
        (
            "subworkflows-w1-unknown-workflow",
            Some("action.unknown-workflow"),
        ),
        (
            "subworkflows-w2-writes-outcomes",
            Some("action.workflow-member"),
        ),
        (
            "subworkflows-w2-writes-retry",
            Some("action.workflow-member"),
        ),
        (
            "subworkflows-w3-unsafe-two-deep",
            Some("action.effect-weaker-than-child"),
        ),
        (
            "subworkflows-w3-unsafe-workflow-action",
            Some("action.effect-weaker-than-child"),
        ),
        ("subworkflows-w4-calls-root", Some("workflow.cycle")),
        ("subworkflows-w4-through-another", Some("workflow.cycle")),
        ("subworkflows-w5-params", Some("node.params-for-workflow")),
        (
            "subworkflows-w6-key-differs",
            Some("workflow.child-name-mismatch"),
        ),
        (
            "subworkflows-w6-nested-workflows",
            Some("workflow.nested-workflows"),
        ),
        (
            "subworkflows-w6-unused-entry",
            Some("workflow.unused-child"),
        ),
    ];
    for (fixture, code) in cases {
        let text = std::fs::read_to_string(fixtures().join(format!("{fixture}.json"))).unwrap();
        let fixture_json: Value = serde_json::from_str(&text).unwrap();
        let tree = Tree::new();
        write_closure(&tree, "", &fixture_json["definition"]);
        let checked = tree.check();
        match code {
            Some(code) => {
                assert_eq!(
                    fixture_json["expect"]["errors"].as_array().map(Vec::len),
                    Some(1),
                    "{fixture}"
                );
                let codes: BTreeSet<String> = checked.report.codes().into_iter().collect();
                assert_eq!(
                    codes,
                    BTreeSet::from([code.to_string()]),
                    "{fixture}: {}",
                    checked.report.short()
                );
            }
            None => {
                assert_eq!(fixture_json["expect"]["valid"], json!(true), "{fixture}");
                assert!(
                    checked.built.is_some(),
                    "{fixture}: {}",
                    checked.report.short()
                );
            }
        }
    }
}
