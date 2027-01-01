//! Linking shared actions (docs/design/c23 R1, R2): the package holds each as if it were
//! written in the settings, and its files are sealed with the workflow's.

use std::path::{Path, PathBuf};

use runspore_build::{check, Built, Checked, Machine};
use runspore_types::artifact::{EntryKind, Manifest, Owner, FORMAT, FORMAT_0_2};
use runspore_types::canonical;
use runspore_types::digest;
use runspore_types::model::{event_kind, CODEC_VERSION, SEMANTICS_VERSION_0_2};
use runspore_types::reducer::{Envelope, Identity, Limits, TransitionRequest};
use serde_json::{json, Value};

/// A spore in a scratch folder, removed on drop.
struct Spore(PathBuf);

impl Spore {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("spore-links-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let spore = Self(root);
        spore.write("spore.toml", "format = \"runspore.spore/0.1\"\n");
        spore
    }

    fn write(&self, path: &str, text: &str) -> &Self {
        let target = self.0.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, text).unwrap();
        self
    }

    fn action(&self, name: &str, signature: Value, binding: Value) -> &Self {
        let action = json!({"format": "runspore.action/0.1", "signature": signature,
                            "binding": binding});
        self.write(&format!("actions/{name}/action.json"), &action.to_string())
    }

    /// A workflow folder of one step, `work`, that runs the one action of `action`.
    fn workflow(&self, folder: &str, action: Value) -> &Self {
        self.workflow_with(folder, action, json!({}))
    }

    fn workflow_with(&self, folder: &str, action: Value, node: Value) -> &Self {
        let name = Path::new(folder).file_name().unwrap().to_str().unwrap();
        let mut node = node;
        node["action"] = json!("work");
        let dot = format!(
            "digraph {name} {{\n  dialect=\"runspore/0.2\"; start=work;\n  work -> done;\n  \
             done [kind=complete];\n}}\n"
        );
        let settings = json!({"format": "runspore.workflow/0.2", "actions": {"work": action},
                              "nodes": {"work": node}});
        self.write(&format!("{folder}/workflow.dot"), &dot);
        self.write(&format!("{folder}/settings.json"), &settings.to_string())
    }

    fn check(&self, folder: &str) -> Checked {
        check(&self.0.join(folder), &Machine::unchecked()).unwrap()
    }

    fn built(&self, folder: &str) -> Built {
        let checked = self.check(folder);
        let report = checked.report.short();
        checked.built.unwrap_or_else(|| panic!("{report}"))
    }
}

impl Drop for Spore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The kernel accepts the package: the build missed nothing it checks.
fn accepted(package: &Value) {
    let graph = canonical::to_vec(package).unwrap();
    let started = json!({"tenant": "default", "runId": "check", "input": {}});
    let request = TransitionRequest {
        identity: Identity {
            package_digest: digest::package(&graph),
            kernel_digest: "links".into(),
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
            payload: canonical::to_vec(&started).unwrap(),
        },
        frozen_limits: Limits::default(),
    };
    if let Err(failure) = runspore_kernel::transition(&request) {
        panic!("{}: {}", failure.code, failure.details);
    }
}

#[test]
fn a_linked_action_is_in_the_package_as_if_it_were_written_there() {
    let spore = Spore::new("as-written");
    let run = json!({"kind": "command", "argv": ["sh", "check.sh"], "timeoutMs": "5"});
    let signature = json!({"effect": "idempotent", "outcomes": ["ok"]});
    spore.action("lint", signature, run.clone());
    spore.workflow("workflows/linked", json!({"use": "lint"}));
    let mut written = run;
    written["effect"] = json!("idempotent");
    written["outcomes"] = json!(["ok"]);
    spore.workflow("workflows/written", written);
    let (linked, written) = (
        spore.built("workflows/linked"),
        spore.built("workflows/written"),
    );
    assert_eq!(linked.package["actions"], written.package["actions"]);
    assert_eq!(linked.package["nodes"], written.package["nodes"]);
    accepted(&linked.package);
}

#[test]
fn retry_and_priority_beside_use_are_the_workflow_s() {
    let spore = Spore::new("beside");
    let binding = json!({"kind": "command", "argv": ["true"], "priority": 1,
                         "retry": {"maxAttempts": 9}});
    spore.action("lint", json!({"effect": "pure"}), binding);
    spore.workflow(
        "workflows/own",
        json!({"use": "lint", "retry": {"maxAttempts": 2}}),
    );
    let action = spore.built("workflows/own").package["actions"]["work"].clone();
    assert_eq!(action["retry"], json!({"maxAttempts": 2}));
    assert_eq!(action["priority"], json!(1));
}

#[test]
fn its_files_are_sealed_and_keep_their_paths_in_the_step_files() {
    let spore = Spore::new("files");
    let binding = json!({"kind": "command", "argv": ["sh"], "assets": ["bin/check.sh"]});
    let signature = json!({"effect": "pure", "outputSchemas": {"ok": "schemas/ok.json"}});
    spore.action("lint", signature, binding);
    spore.write("actions/lint/bin/check.sh", "exit 0\n");
    spore.write("actions/lint/schemas/ok.json", "{\"type\": \"string\"}");
    spore.workflow("workflows/w", json!({"use": "lint"}));
    let sealed = spore.built("workflows/w").seal().unwrap();
    assert_eq!(sealed.manifest.format, FORMAT_0_2);
    let manifest = Manifest::decode(&sealed.manifest.encode()).unwrap();
    let paths: Vec<&str> = manifest.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            ".linked/lint/action.json",
            ".linked/lint/bin/check.sh",
            ".linked/lint/schemas/ok.json",
            "settings.json",
            "workflow.dot"
        ]
    );
    let asset = &manifest.entries[1];
    assert_eq!(
        (asset.kind, &asset.owner),
        (EntryKind::Asset, &Some(Owner::Action("work".into())))
    );
    assert_eq!(asset.in_step_files(""), Some("bin/check.sh"));
    assert_eq!(
        spore.built("workflows/w").seal().unwrap().bytes,
        sealed.bytes
    );

    // A workflow that links nothing is sealed as before.
    spore.workflow(
        "workflows/plain",
        json!({"kind": "command", "argv": ["sh"], "effect": "pure"}),
    );
    assert_eq!(
        spore
            .built("workflows/plain")
            .seal()
            .unwrap()
            .manifest
            .format,
        FORMAT
    );
}

#[test]
fn a_step_gets_the_signature_s_schema_and_may_only_narrow_it() {
    let spore = Spore::new("schemas");
    let promised = json!({"type": "integer", "minimum": 0});
    let signature = json!({"effect": "pure", "outputSchemas": {"ok": promised}});
    spore.action(
        "count",
        signature,
        json!({"kind": "command", "argv": ["true"]}),
    );
    spore.workflow("workflows/none", json!({"use": "count"}));
    let node = |folder: &str| spore.built(folder).package["nodes"]["work"].clone();
    assert_eq!(
        node("workflows/none")["outputSchemas"],
        json!({"ok": promised})
    );

    let schema = |s: Value| json!({"outputSchemas": {"ok": s}});
    let narrower = json!({"type": "integer", "minimum": 0, "maximum": 9});
    spore.workflow_with(
        "workflows/less",
        json!({"use": "count"}),
        schema(narrower.clone()),
    );
    assert_eq!(
        node("workflows/less")["outputSchemas"],
        json!({"ok": narrower})
    );

    spore.workflow_with(
        "workflows/more",
        json!({"use": "count"}),
        schema(json!({"type": "integer"})),
    );
    assert_eq!(
        spore.check("workflows/more").report.codes(),
        ["use.schema-wider"]
    );
}

/// An action that runs a workflow, which uses another shared action and has a child of
/// its own: all of it is in the package, every name resolves, and the kernel takes it.
#[test]
fn a_linked_workflow_brings_everything_it_runs() {
    let spore = Spore::new("workflow");
    spore.action(
        "lint",
        json!({"effect": "pure"}),
        json!({"kind": "command", "argv": ["sh"], "assets": ["rules.txt"]}),
    );
    spore.write("actions/lint/rules.txt", "none\n");
    spore.action(
        "review",
        json!({"effect": "idempotent"}),
        json!({"kind": "workflow"}),
    );
    spore.workflow(
        "actions/review",
        json!({"kind": "workflow", "workflow": "inner",
                                            "effect": "idempotent"}),
    );
    spore.workflow("actions/review/workflows/inner", json!({"use": "lint"}));
    spore.workflow("workflows/release", json!({"use": "review"}));
    let built = spore.built("workflows/release");
    accepted(&built.package);
    let workflows = built.package["workflows"].as_object().unwrap();
    let names: Vec<&String> = workflows.keys().collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names[0].starts_with("review.") && *names[1] == format!("{}.inner", names[0]));
    assert_eq!(
        built.package["actions"]["work"]["workflow"],
        json!(names[0])
    );
    assert_eq!(
        workflows[names[0]]["actions"]["work"]["workflow"],
        json!(names[1])
    );
    assert_eq!(workflows[names[1]]["name"], json!(names[1]));

    let sealed = built.seal().unwrap();
    let rules = sealed
        .manifest
        .entries
        .iter()
        .find(|e| e.path.ends_with("rules.txt"))
        .unwrap();
    assert_eq!(
        rules.path,
        format!("workflows/{}/.linked/lint/rules.txt", names[1])
    );
    assert_eq!(
        rules.in_step_files(&format!("workflows/{}/", names[1])),
        Some("rules.txt")
    );
    assert_eq!(rules.in_step_files(""), None);
}

#[test]
fn an_unsafe_action_in_a_linked_workflow_counts_for_who_runs_it() {
    let spore = Spore::new("unsafe");
    spore.action(
        "push",
        json!({"effect": "unsafe"}),
        json!({"kind": "command", "argv": ["true"]}),
    );
    spore.action(
        "ship",
        json!({"effect": "pure"}),
        json!({"kind": "workflow"}),
    );
    spore.workflow("actions/ship", json!({"use": "push"}));
    let found = runspore_build::action::check(&spore.0.join("actions/ship"), &Machine::unchecked());
    assert_eq!(
        found.unwrap().report.codes(),
        ["shared-action.weaker-effect"]
    );
}

/// What is wrong inside a linked action's fit is shown at the `use`, without a fix that
/// would edit a file that is not this one.
#[test]
fn a_problem_with_a_linked_action_points_at_its_use() {
    let spore = Spore::new("place");
    let signature = json!({"effect": "pure", "outcomes": ["ok", "red"]});
    spore.action(
        "lint",
        signature,
        json!({"kind": "command", "argv": ["true"]}),
    );
    spore.workflow("workflows/w", json!({"use": "lint"}));
    let report = spore.check("workflows/w").report;
    assert_eq!(
        report.codes(),
        ["dot.missing-outcome-arrow"],
        "{}",
        report.short()
    );
    assert!(!report.short().contains("spore.broken-message"));
    assert!(report.text("").contains("\"red\""), "{}", report.text(""));
}

#[test]
fn a_linked_workflow_takes_no_retry_or_priority() {
    let spore = Spore::new("member");
    spore.action(
        "ship",
        json!({"effect": "pure"}),
        json!({"kind": "workflow"}),
    );
    let run = json!({"kind": "command", "argv": ["true"], "effect": "pure"});
    spore.workflow("actions/ship", run);
    for beside in [json!({"retry": {"maxAttempts": 2}}), json!({"priority": 3})] {
        let mut used = beside;
        used["use"] = json!("ship");
        spore.workflow("workflows/w", used);
        assert_eq!(
            spore.check("workflows/w").report.codes(),
            ["use.workflow-member"]
        );
    }
}

#[test]
fn the_schema_markers_read_what_a_linked_action_promises() {
    let spore = Spore::new("markers");
    let promised = json!({"type": "integer"});
    let signature = json!({"effect": "pure", "outputSchemas": {"ok": promised}});
    spore.action(
        "count",
        signature,
        json!({"kind": "command", "argv": ["true"]}),
    );
    let params = json!({"params": {"schemas": {"$outputSchemas": {}}}});
    spore.workflow_with("workflows/w", json!({"use": "count"}), params);
    let node = spore.built("workflows/w").package["nodes"]["work"].clone();
    assert_eq!(
        node["params"]["schemas"],
        json!({"$literal": {"ok": promised}})
    );
}

#[test]
fn a_linked_workflow_s_own_schemas_are_what_its_action_promises() {
    let spore = Spore::new("endings");
    spore.action(
        "count",
        json!({"effect": "pure"}),
        json!({"kind": "workflow"}),
    );
    let run = json!({"kind": "command", "argv": ["true"], "effect": "pure"});
    spore.workflow("actions/count", run.clone());
    let promised = json!({"type": "integer", "minimum": 0});
    let settings = json!({"format": "runspore.workflow/0.2", "actions": {"work": run},
                          "nodes": {"work": {"action": "work"}, "done": {"output": {"$literal": 1}}},
                          "outputSchemas": {"ok": promised}});
    spore.write("actions/count/settings.json", &settings.to_string());
    spore.workflow("workflows/w", json!({"use": "count"}));
    let built = spore.built("workflows/w");
    accepted(&built.package);
    assert_eq!(
        built.package["nodes"]["work"]["outputSchemas"],
        json!({"ok": promised})
    );
    let wider = json!({"outputSchemas": {"ok": {"type": "integer"}}});
    spore.workflow_with("workflows/w", json!({"use": "count"}), wider);
    assert_eq!(
        spore.check("workflows/w").report.codes(),
        ["use.schema-wider"]
    );
}

#[test]
fn instructions_and_a_linked_asset_cannot_need_one_path_as_file_and_folder() {
    for (instructions, asset) in [("notes", "notes/rules.txt"), ("notes/how.md", "notes")] {
        let spore = Spore::new(&format!("clash-{}", asset.len()));
        let binding = json!({"kind": "command", "argv": ["true"], "assets": [asset]});
        spore.action("lint", json!({"effect": "pure"}), binding);
        spore.write(&format!("actions/lint/{asset}"), "rules");
        let node = json!({"instructions": instructions});
        spore.workflow_with("workflows/w", json!({"use": "lint"}), node);
        spore.write(&format!("workflows/w/{instructions}"), "how");
        let codes = spore.check("workflows/w").report.codes();
        assert_eq!(codes, ["use.file-clash"], "{instructions} and {asset}");
    }
}

#[test]
fn a_retry_wait_written_beside_use_is_held_to_what_the_kernel_holds() {
    let spore = Spore::new("wait");
    spore.action(
        "lint",
        json!({"effect": "pure"}),
        json!({"kind": "command", "argv": ["true"]}),
    );
    let retry = json!({"maxAttempts": 2, "backoffMs": "9223372036854775808"});
    spore.workflow("workflows/w", json!({"use": "lint", "retry": retry}));
    assert_eq!(
        spore.check("workflows/w").report.codes(),
        ["settings.too-large"]
    );
}

/// `unmet` is an outcome like any other until dialect 0.3, which keeps it for itself.
#[test]
fn a_linked_action_s_outcomes_are_held_to_the_workflow_s_dialect() {
    let spore = Spore::new("dialect");
    let signature = json!({"effect": "pure", "outcomes": ["ok", "unmet"]});
    spore.action(
        "lint",
        signature,
        json!({"kind": "command", "argv": ["true"]}),
    );
    let dot = "digraph w {\n  dialect=\"runspore/0.3\"; start=work;\n  work -> done;\n  done [kind=complete];\n}\n";
    spore.write("workflows/w/workflow.dot", dot);
    let settings = json!({"format": "runspore.workflow/0.3", "actions": {"work": {"use": "lint"}},
                          "nodes": {"work": {"action": "work"}}});
    spore.write("workflows/w/settings.json", &settings.to_string());
    let report = spore.check("workflows/w").report;
    assert_eq!(
        report.codes(),
        ["action.reserved-outcome"],
        "{}",
        report.short()
    );
}

#[test]
fn long_names_stay_within_the_kernel_s_limit() {
    let spore = Spore::new("names");
    let (action, child) = ("a".repeat(64), "c".repeat(64));
    spore.action(
        &action,
        json!({"effect": "pure"}),
        json!({"kind": "workflow"}),
    );
    let inner = json!({"kind": "workflow", "workflow": child, "effect": "pure"});
    spore.workflow(&format!("actions/{action}"), inner);
    let run = json!({"kind": "command", "argv": ["true"], "effect": "pure"});
    spore.workflow(&format!("actions/{action}/workflows/{child}"), run);
    spore.workflow("workflows/w", json!({"use": action}));
    let built = spore.built("workflows/w");
    accepted(&built.package);
    built.seal().unwrap();
}

/// Whatever a shared action and its use are, a build that succeeds gives a package the
/// kernel takes: the one rule the cases above are examples of.
#[test]
fn the_kernel_takes_every_package_a_build_with_links_gives() {
    let run = json!({"kind": "command", "argv": ["true"]});
    let mut built = 0;
    for (i, effect) in ["pure", "read-only", "idempotent", "unsafe"]
        .iter()
        .enumerate()
    {
        for (j, beside) in [
            json!({}),
            json!({"priority": -1000}),
            json!({"retry": {"maxAttempts": 1}}),
            json!({"retry": {"maxAttempts": 3, "backoffMs": "9223372036854775807"}}),
            json!({"retry": {"maxAttempts": 0}}),
            json!({"retry": {"backoffMs": "99999999999999999999"}}),
        ]
        .iter()
        .enumerate()
        {
            for depth in [0, 10, 12, 13, 14] {
                let mut schema = json!({"type": "integer"});
                for _ in 0..depth {
                    schema = json!({"type": "object", "properties": {"a": schema}});
                }
                let spore = Spore::new(&format!("every-{i}-{j}-{depth}"));
                let signature = json!({"effect": effect, "outputSchemas": {"ok": schema}});
                spore.action("lint", signature, run.clone());
                let mut used = beside.clone();
                used["use"] = json!("lint");
                spore.workflow("workflows/w/workflows/inner", used.clone());
                let child = json!({"kind": "workflow", "workflow": "inner", "effect": "unsafe"});
                spore.workflow("workflows/w", child);
                spore.workflow("workflows/alone", used);
                for folder in ["workflows/w", "workflows/alone"] {
                    if let Some(workflow) = spore.check(folder).built {
                        accepted(&workflow.package);
                        workflow.seal().unwrap();
                        built += 1;
                    }
                }
            }
        }
    }
    assert!(built > 100, "{built} built");
}

#[test]
fn what_a_command_maps_is_measured_where_it_lands() {
    let spore = Spore::new("mapping");
    for depth in 24..30 {
        let mut nested = json!([]);
        for _ in 1..depth {
            nested = json!([nested]);
        }
        let result = json!({"outcome": {"$literal": "ok"}, "output": {"$literal": nested}});
        let binding =
            json!({"kind": "command", "argv": ["true"], "output": "json", "result": result});
        spore.action("lint", json!({"effect": "pure"}), binding);
        spore.workflow("workflows/w", json!({"use": "lint"}));
        let checked = spore.check("workflows/w");
        match checked.built {
            Some(built) => drop(built.seal().unwrap()),
            None => assert!(!checked.report.codes().is_empty()),
        }
    }
}

/// A child workflow is part of its workflow, and so of its spore, whatever its folder
/// holds: one name never leads to two actions in one package.
#[test]
fn a_child_uses_the_actions_of_its_workflow_s_spore() {
    let spore = Spore::new("child-spore");
    for (folder, argv) in [("", "ours"), ("workflows/w/workflows/inner/", "theirs")] {
        let action = json!({"format": "runspore.action/0.1", "signature": {"effect": "pure"},
                            "binding": {"kind": "workflow"}});
        spore.write(
            &format!("{folder}actions/lint/action.json"),
            &action.to_string(),
        );
        let run = json!({"kind": "command", "argv": [argv], "effect": "pure"});
        spore.workflow(&format!("{folder}actions/lint"), run);
    }
    spore.write(
        "workflows/w/workflows/inner/spore.toml",
        "format = \"runspore.spore/0.1\"\n",
    );
    spore.workflow("workflows/w/workflows/inner", json!({"use": "lint"}));
    let dot = "digraph w {\n  dialect=\"runspore/0.2\"; start=a;\n  a -> b -> done;\n  done [kind=complete];\n}\n";
    spore.write("workflows/w/workflow.dot", dot);
    let inner = json!({"kind": "workflow", "workflow": "inner", "effect": "pure"});
    let settings = json!({"format": "runspore.workflow/0.2",
                          "actions": {"a": {"use": "lint"}, "b": inner},
                          "nodes": {"a": {"action": "a"}, "b": {"action": "b"}}});
    spore.write("workflows/w/settings.json", &settings.to_string());
    let package = spore.built("workflows/w").package;
    accepted(&package);
    let workflows = package["workflows"].as_object().unwrap();
    assert_eq!(workflows.len(), 2, "{:?}", workflows.keys());
    assert_eq!(
        package["actions"]["a"]["workflow"],
        workflows["inner"]["actions"]["work"]["workflow"]
    );
    assert!(!package.to_string().contains("theirs"));
}

impl Spore {
    /// A spore in `folder` of this one, which exports the actions of `exports`.
    fn local(&self, folder: &str, name: &str, exports: &[&str], more: &str) -> &Self {
        let manifest = format!(
            "format = \"runspore.spore/0.1\"\n[spore]\nname = \"{name}\"\n[exports]\nactions = {exports:?}\n{more}"
        );
        self.write(&format!("{folder}/spore.toml"), &manifest)
    }

    fn in_folder(&self, folder: &str, name: &str, signature: Value, binding: Value) -> &Self {
        let action = json!({"format": "runspore.action/0.1", "signature": signature,
                            "binding": binding});
        self.write(
            &format!("{folder}/actions/{name}/action.json"),
            &action.to_string(),
        )
    }

    fn depends(&self, lines: &str) -> &Self {
        self.write(
            "spore.toml",
            &format!("format = \"runspore.spore/0.1\"\n{lines}"),
        )
    }
}

#[test]
fn an_action_of_a_local_spore_links_when_it_is_exported_and_depended_on() {
    let spore = Spore::new("local");
    let pure = json!({"effect": "pure"});
    spore.local("checks", "checks", &["lint"], "");
    spore.in_folder(
        "checks",
        "lint",
        pure.clone(),
        json!({"kind": "command", "argv": ["sh"], "assets": ["run.sh"]}),
    );
    spore.write("checks/actions/lint/run.sh", "theirs");
    spore.in_folder(
        "checks",
        "private",
        pure.clone(),
        json!({"kind": "command", "argv": ["true"]}),
    );
    // Its own action of the same name, with a file of the same name.
    spore.action(
        "lint",
        pure,
        json!({"kind": "command", "argv": ["sh"], "assets": ["run.sh"]}),
    );
    spore.write("actions/lint/run.sh", "ours");
    spore.workflow("workflows/w", json!({"use": "checks/lint"}));
    let codes = |spore: &Spore| spore.check("workflows/w").report.codes();
    assert_eq!(codes(&spore), ["use.unknown-dependency"]);

    spore.depends("[dependencies]\nchecks = { path = \"checks\" }\n");
    let sealed = spore.built("workflows/w").seal().unwrap();
    let entry = |path: &str| {
        sealed
            .manifest
            .entries
            .iter()
            .find(|e| e.path == path)
            .cloned()
    };
    let script = entry(".linked/+checks/lint/run.sh").unwrap();
    assert_eq!(script.in_step_files(""), Some("run.sh"));
    assert_eq!(script.digest, digest::blob(b"theirs"));
    assert_eq!(entry(".linked/lint/run.sh"), None);

    spore.workflow("workflows/w", json!({"use": "checks/private"}));
    assert_eq!(codes(&spore), ["use.not-exported"]);
    spore.depends("[dependencies]\nchecks = \"1.0\"\n");
    assert_eq!(codes(&spore), ["use.missing-spore"]);
}

/// Each spore owns its dependencies: one sees neither the project's nor what another has,
/// and what it exports may not need what only its own development does.
#[test]
fn a_local_spore_sees_its_own_dependencies_only() {
    let spore = Spore::new("own");
    let (pure, run) = (
        json!({"effect": "pure"}),
        json!({"kind": "command", "argv": ["true"]}),
    );
    spore.depends("[dependencies]\nouter = { path = \"outer\" }\ninner = { path = \"inner\" }\n");
    spore.local("inner", "inner", &["work"], "");
    spore.in_folder("inner", "work", pure.clone(), run);
    spore.in_folder("outer", "day", pure, json!({"kind": "workflow"}));
    spore.workflow("outer/actions/day", json!({"use": "inner/work"}));
    spore.workflow("workflows/w", json!({"use": "outer/day"}));
    let codes = || spore.check("workflows/w").report.codes();
    spore.local("outer", "outer", &["day"], "");
    assert_eq!(codes(), ["use.broken-action"]);
    let inner = "inner = { path = \"../inner\" }\n";
    spore.local(
        "outer",
        "outer",
        &["day"],
        &format!("[dev-dependencies]\n{inner}"),
    );
    assert_eq!(codes(), ["use.broken-action"]);
    spore.local(
        "outer",
        "outer",
        &["day"],
        &format!("[dependencies]\n{inner}"),
    );
    accepted(&spore.built("workflows/w").package);
}

/// Two spores that give themselves one name, each with an action that runs a workflow.
#[test]
fn workflows_of_two_spores_of_one_name_never_clash() {
    let spore = Spore::new("twins");
    spore.depends("[dependencies]\none = { path = \"one\" }\ntwo = { path = \"two\" }\n");
    for (folder, argv) in [("one", "first"), ("two", "second")] {
        spore.local(folder, "twin", &["work"], "");
        spore.in_folder(
            folder,
            "work",
            json!({"effect": "pure"}),
            json!({"kind": "workflow"}),
        );
        let run = json!({"kind": "command", "argv": [argv], "effect": "pure"});
        spore.workflow(&format!("{folder}/actions/work"), run);
    }
    let dot = "digraph w {\n  dialect=\"runspore/0.2\"; start=a;\n  a -> b -> done;\n  done [kind=complete];\n}\n";
    spore.write("workflows/w/workflow.dot", dot);
    let settings = json!({"format": "runspore.workflow/0.2",
                          "actions": {"a": {"use": "one/work"}, "b": {"use": "two/work"}},
                          "nodes": {"a": {"action": "a"}, "b": {"action": "b"}}});
    spore.write("workflows/w/settings.json", &settings.to_string());
    let package = spore.built("workflows/w").package;
    accepted(&package);
    let program = |step: &str| {
        let workflow = package["actions"][step]["workflow"].as_str().unwrap();
        package["workflows"][workflow]["actions"]["work"]["argv"][0].clone()
    };
    assert_eq!(
        (program("a"), program("b")),
        (json!("first"), json!("second"))
    );
}
