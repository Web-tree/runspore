//! `spore validate` on a spore: its author manifest and the workflows it exports
//! (spec/spore.md §1).

mod common;

use common::Dir;
use serde_json::{json, Value};

const MANIFEST: &str = r#"format = "runspore.spore/0.1"

[spore]
name = "@acme/images"
version = "1.4.0"

[exports]
workflows = ["thumbnails"]
"#;

const DOT: &str = r#"digraph thumbnails {
  dialect="runspore/0.2"; start=done;
  done [kind=complete];
}
"#;

const SETTINGS: &str = r#"{"format": "runspore.workflow/0.2"}
"#;

/// A scratch directory holding a spore root at `root`, which exports one workflow.
fn spore(name: &str, root: &str, manifest: &str, settings: &str) -> Dir {
    let dir = Dir::new(name);
    let workflow = dir.file(root).join("workflows/thumbnails");
    std::fs::create_dir_all(&workflow).unwrap();
    std::fs::write(dir.file(root).join("spore.toml"), manifest).unwrap();
    std::fs::write(workflow.join("workflow.dot"), DOT).unwrap();
    std::fs::write(workflow.join("settings.json"), settings).unwrap();
    dir
}

fn found(out: &Value) -> Vec<(String, String)> {
    let list = out["diagnostics"].as_array().unwrap();
    let text = |v: &Value| v.as_str().unwrap().to_string();
    list.iter()
        .map(|d| (text(&d["code"]), text(&d["file"])))
        .collect()
}

#[test]
fn a_spore_validates_by_its_folder_its_manifest_or_its_project() {
    let dir = spore("spore-valid", "images", MANIFEST, SETTINGS);
    for entry in ["images", "images/spore.toml"] {
        let out = dir.run(&["--json", "validate", entry]);
        assert_eq!(
            (out.code(), out.json()["valid"].clone()),
            (Some(0), json!(true)),
            "{entry}: {}{}",
            out.stdout,
            out.stderr
        );
    }
    let dir = spore("spore-project", "app/.spore", MANIFEST, SETTINGS);
    let out = dir.run(&["--json", "validate", "app"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
}

#[test]
fn problems_of_the_manifest_and_of_an_exported_workflow_come_together() {
    let manifest = MANIFEST.replace("1.4.0", "1.4");
    let settings = r#"{"format": "runspore.workflow/0.2", "limitz": {}}"#;
    let dir = spore("spore-problems", "app/.spore", &manifest, settings);
    let out = dir.run(&["--json", "validate", "app"]);
    assert_eq!(out.code(), Some(2));
    assert_eq!(
        found(&out.json()),
        [
            (
                "manifest.bad-version".to_string(),
                "app/.spore/spore.toml".to_string()
            ),
            (
                "settings.typo-key".to_string(),
                "app/.spore/workflows/thumbnails/settings.json".to_string()
            ),
        ]
    );
}

#[test]
fn fix_writes_the_safe_fixes_of_the_manifest_and_of_its_workflows() {
    let manifest = MANIFEST.replace("format = \"runspore.spore/0.1\"\n\n", "");
    let dir = spore("spore-fix", "images", &manifest, "{}\n");
    let out = dir.run(&["--json", "validate", "--fix", "images"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    let read = |path: &str| std::fs::read_to_string(dir.file(path)).unwrap();
    assert!(read("images/spore.toml").starts_with("format = \"runspore.spore/0.1\"\n"));
    let settings = read("images/workflows/thumbnails/settings.json");
    assert!(settings.contains("runspore.workflow/0.2"), "{settings}");
}

/// A spore is often someone else's, and a report quotes the lines it is about: a file
/// that a link leads out of the folder is refused, and nothing of it is shown.
#[test]
fn a_link_out_of_the_spore_is_refused_and_its_target_is_never_shown() {
    use std::os::unix::fs::symlink;
    const SECRET: &str = "TOKEN=hunter2";
    let refused = |dir: &Dir, entry: &str| {
        for args in [vec!["validate", entry], vec!["validate", "--fix", entry]] {
            let out = dir.run(&args);
            assert_eq!(out.code(), Some(2), "{}{}", out.stdout, out.stderr);
            assert!(out.stderr.contains("manifest.outside"), "{}", out.stderr);
            assert!(!format!("{}{}", out.stdout, out.stderr).contains("hunter2"));
        }
        let secret = std::fs::read_to_string(dir.file("secret")).unwrap();
        assert_eq!(secret, SECRET, "the target was written");
    };
    for linked in [
        "spore.toml",
        "workflows/thumbnails/workflow.dot",
        "workflows/thumbnails/settings.json",
    ] {
        let name = format!("spore-link-{}", linked.replace(['/', '.'], "-"));
        let dir = spore(&name, "images", MANIFEST, SETTINGS);
        std::fs::write(dir.file("secret"), SECRET).unwrap();
        let file = dir.file("images").join(linked);
        std::fs::remove_file(&file).unwrap();
        symlink(dir.file("secret"), &file).unwrap();
        refused(&dir, "images");
    }
    // A linked folder leads out just as well.
    let dir = spore("spore-link-folder", "images", MANIFEST, SETTINGS);
    std::fs::write(dir.file("secret"), SECRET).unwrap();
    let folder = dir.file("images/workflows/thumbnails");
    std::fs::rename(&folder, dir.file("elsewhere")).unwrap();
    std::fs::write(dir.file("elsewhere/settings.json"), SECRET).unwrap();
    symlink(dir.file("elsewhere"), &folder).unwrap();
    refused(&dir, "images");
    // Inside the project is not inside the spore, whichever of them is named.
    let dir = spore("spore-link-project", "app/.spore", MANIFEST, SETTINGS);
    std::fs::write(dir.file("secret"), SECRET).unwrap();
    std::fs::write(dir.file("app/config"), SECRET).unwrap();
    let file = dir.file("app/.spore/workflows/thumbnails/settings.json");
    std::fs::remove_file(&file).unwrap();
    symlink(dir.file("app/config"), &file).unwrap();
    refused(&dir, "app");
    refused(&dir, "app/.spore");
    // The project folder itself may not lead out of the project.
    let dir = spore("spore-link-root", "other", MANIFEST, SETTINGS);
    std::fs::write(dir.file("secret"), SECRET).unwrap();
    std::fs::create_dir(dir.file("app")).unwrap();
    symlink(dir.file("other"), dir.file("app/.spore")).unwrap();
    refused(&dir, "app");
    // A link that stays inside is fine.
    let dir = spore("spore-link-inside", "images", MANIFEST, SETTINGS);
    let file = dir.file("images/workflows/thumbnails/settings.json");
    std::fs::rename(&file, dir.file("images/shared.json")).unwrap();
    symlink(dir.file("images/shared.json"), &file).unwrap();
    let out = dir.run(&["validate", "images"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
}

#[test]
fn an_exported_action_is_checked_with_its_spore_and_by_itself() {
    let manifest = MANIFEST.replace("[\"thumbnails\"]", "[\"thumbnails\"]\nactions = [\"lint\"]");
    let dir = spore("spore-action", "images", &manifest, SETTINGS);
    let folder = dir.file("images/actions/lint");
    std::fs::create_dir_all(&folder).unwrap();
    let write = |effect: &str| {
        let text = format!(
            r#"{{"format": "runspore.action/0.1", "signature": {{"effect": "{effect}"}},
"binding": {{"kind": "command", "argv": ["sh", "-c", "true"]}}}}"#
        );
        std::fs::write(folder.join("action.json"), text).unwrap();
    };
    write("pure");
    for entry in ["images", "images/actions/lint"] {
        let out = dir.run(&["--json", "validate", entry]);
        assert_eq!(out.code(), Some(0), "{entry}: {}{}", out.stdout, out.stderr);
    }
    // A mistake in the signature is shown where it is in action.json.
    write("prue");
    let out = dir.run(&["--json", "validate", "images"]);
    assert_eq!(out.code(), Some(2));
    let json = out.json();
    assert_eq!(
        found(&json),
        [(
            "action.unknown-effect".to_string(),
            "images/actions/lint/action.json".to_string()
        )]
    );
    assert_eq!(json["diagnostics"][0]["path"], "/signature/effect");
}

#[test]
fn an_action_s_link_out_of_its_folder_is_refused_too() {
    let manifest = MANIFEST.replace("workflows = [\"thumbnails\"]", "actions = [\"lint\"]");
    let dir = spore("spore-link-action", "images", &manifest, SETTINGS);
    std::fs::write(dir.file("secret"), "TOKEN=hunter2").unwrap();
    let folder = dir.file("images/actions/lint");
    std::fs::create_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(dir.file("secret"), folder.join("action.json")).unwrap();
    for entry in ["images", "images/actions/lint"] {
        let out = dir.run(&["validate", entry]);
        assert_eq!(out.code(), Some(2), "{}{}", out.stdout, out.stderr);
        assert!(out.stderr.contains("manifest.outside"), "{}", out.stderr);
        assert!(!out.stderr.contains("hunter2"), "{}", out.stderr);
    }
}

/// A spore with everything in it: two workflows and two actions, files, schemas, and a
/// file nothing names.
fn full(name: &str) -> Dir {
    let manifest = MANIFEST.replace(
        "[\"thumbnails\"]",
        "[\"thumbnails\", \"nightly\"]\nactions = [\"shrink\", \"ask\"]\n\n[dependencies]\n\"@acme/text\" = \"1.2\"",
    );
    let dir = spore(name, "images", &manifest, SETTINGS);
    let write = |path: &str, text: &str| {
        let target = dir.file("images").join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, text).unwrap();
    };
    write(
        "workflows/nightly/workflow.dot",
        "digraph nightly {\n  dialect=\"runspore/0.2\"; start=work;\n  work -> done;\n  done [kind=complete];\n}\n",
    );
    write(
        "workflows/nightly/settings.json",
        r#"{"format": "runspore.workflow/0.2", "actions": {"work": {"use": "private"}},
            "nodes": {"work": {"action": "work"}}}"#,
    );
    let action = |signature: &str, binding: &str| {
        format!(
            r#"{{"format": "runspore.action/0.1", "signature": {signature}, "binding": {binding}}}"#
        )
    };
    write(
        "actions/private/action.json",
        &action(
            r#"{"effect": "pure"}"#,
            r#"{"kind": "command", "argv": ["sh", "-c", "true"]}"#,
        ),
    );
    write(
        "actions/shrink/action.json",
        &action(
            r#"{"effect": "pure", "inputSchema": "in.json"}"#,
            r#"{"kind": "command", "argv": [{"$get": ["input", "tool"]}], "assets": ["rules.txt"]}"#,
        ),
    );
    write(
        "actions/shrink/in.json",
        r#"{"type": "object", "properties": {"tool": {"type": "string"}}, "required": ["tool"]}"#,
    );
    write("actions/shrink/rules.txt", "half\n");
    write(
        "actions/ask/action.json",
        &action(
            r#"{"effect": "unsafe"}"#,
            r#"{"kind": "external", "actor": "editor"}"#,
        ),
    );
    write("notes.txt", "nothing names this\n");
    dir
}

#[test]
fn a_spore_builds_into_one_file_that_says_what_it_is() {
    let dir = full("spore-build");
    let out = dir.run(&["--json", "build", "images"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    let built = out.json();
    assert_eq!(built["artifact"], "images-1.4.0.spore.wasm");
    let bytes = std::fs::read(dir.file("images-1.4.0.spore.wasm")).unwrap();
    assert_eq!(built["digest"], runspore_types::digest::file(&bytes));

    let out = dir.run(&["--json", "inspect", "images-1.4.0.spore.wasm"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    let seen = out.json();
    let manifest = &seen["manifest"];
    assert_eq!(
        manifest["spore"],
        json!({"name": "@acme/images", "version": "1.4.0"})
    );
    assert_eq!(
        manifest["exports"],
        json!({"workflows": ["nightly", "thumbnails"], "actions": ["ask", "shrink"]})
    );
    assert_eq!(
        manifest["dependencies"],
        json!([{"key": "@acme/text", "name": "@acme/text", "requirement": "1.2",
                "registry": "https://github.com/Web-tree/runspore-registry"}])
    );
    let entries = manifest["entries"].as_array().unwrap().iter();
    let paths: Vec<&str> = entries.map(|e| e["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        [
            "actions/ask/action.json",
            // Not exported, and a workflow uses it.
            "actions/private/action.json",
            "actions/shrink/action.json",
            "actions/shrink/in.json",
            "actions/shrink/rules.txt",
            "spore.toml",
            "workflows/nightly/settings.json",
            "workflows/nightly/workflow.dot",
            "workflows/thumbnails/settings.json",
            "workflows/thumbnails/workflow.dot",
        ]
    );
    // What it may do is worked out again from what the file holds.
    assert_eq!(
        seen["allows"],
        json!({"programs": ["*", "sh"], "actors": ["editor"]})
    );
    assert_eq!(seen["allows"], built["allows"]);
    assert_eq!(
        seen["signatures"]["shrink"]["inputSchema"]["required"],
        json!(["tool"])
    );
    assert_eq!(
        seen["signatures"]["ask"],
        json!({"effect": "unsafe", "outcomes": ["ok"]})
    );
}

#[test]
fn the_same_spore_builds_to_the_same_bytes_wherever_it_is() {
    let (one, two) = (full("spore-same-1"), full("spore-same-2"));
    std::fs::write(two.file("images/notes.txt"), "another text").unwrap();
    for dir in [&one, &two] {
        let out = dir.run(&["build", "images", "-o", "out.wasm"]);
        assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    }
    let read = |dir: &Dir| std::fs::read(dir.file("out.wasm")).unwrap();
    assert!(read(&one) == read(&two));
}

#[test]
fn what_cannot_be_built_into_one_file_is_refused_and_nothing_is_written() {
    let code = |dir: &Dir, args: &[&str]| {
        let out = dir.run(&[&["--json", "build"], args].concat());
        assert_eq!(out.code(), Some(2), "{}{}", out.stdout, out.stderr);
        out.json()["error"]["code"].clone()
    };
    let dir = spore(
        "spore-no-version",
        "images",
        &MANIFEST.replace("version = \"1.4.0\"\n", ""),
        SETTINGS,
    );
    assert_eq!(code(&dir, &["images"]), "manifest.not-a-release");
    let local = format!("{MANIFEST}\n[dependencies]\nlocal = {{ path = \"other\" }}\n");
    let dir = spore("spore-path", "images", &local, SETTINGS);
    std::fs::create_dir(dir.file("images/other")).unwrap();
    std::fs::write(
        dir.file("images/other/spore.toml"),
        "format = \"runspore.spore/0.1\"\n",
    )
    .unwrap();
    assert_eq!(code(&dir, &["images"]), "publish.path-dependency");
    let dir = spore("spore-composed", "images", MANIFEST, SETTINGS);
    assert_eq!(
        code(&dir, &["images", "--composed"]),
        "build.composed-spore"
    );
    let dir = spore("spore-broken", "images", MANIFEST, "{}");
    let out = dir.run(&["build", "images"]);
    assert_eq!(out.code(), Some(2));
    let left: Vec<_> = std::fs::read_dir(&dir.path).unwrap().flatten().collect();
    assert!(left
        .iter()
        .all(|e| !e.file_name().to_string_lossy().ends_with(".wasm")));
}

#[test]
fn a_spore_artifact_is_not_a_workflow() {
    let dir = full("spore-start");
    dir.run(&["build", "images", "-o", "out.wasm"]);
    let out = dir.run(&["--json", "start", "out.wasm"]);
    assert_eq!(out.code(), Some(2));
    let error = out.json()["error"].clone();
    assert_eq!(error["code"], "workflow.spore-artifact");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("nightly, thumbnails"),
        "{error}"
    );
}

/// A spore that exports the one action `run`, whose folder holds `files`.
fn one_action(name: &str, binding: &str, files: &[(&str, &[u8])]) -> Dir {
    let manifest = MANIFEST.replace("workflows = [\"thumbnails\"]", "actions = [\"run\"]");
    let dir = spore(name, "images", &manifest, SETTINGS);
    let folder = dir.file("images/actions/run");
    let text = format!(
        r#"{{"format": "runspore.action/0.1", "signature": {{"effect": "idempotent"}}, "binding": {binding}}}"#
    );
    for (path, bytes) in files
        .iter()
        .copied()
        .chain([("action.json", text.as_bytes())])
    {
        let target = folder.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, bytes).unwrap();
    }
    dir
}

/// An artifact leaves out the local spores and the empty folders its author had, and is
/// still whole.
#[test]
fn a_built_spore_can_be_read_without_what_its_author_had() {
    let binding = r#"{"kind": "command", "argv": ["sh"], "assets": ["unused/../rules.txt"]}"#;
    let dir = one_action("spore-portable", binding, &[("rules.txt", b"half\n")]);
    std::fs::create_dir(dir.file("images/actions/run/unused")).unwrap();
    for local in ["text", "fixtures"] {
        std::fs::create_dir(dir.file("images").join(local)).unwrap();
        let manifest = "format = \"runspore.spore/0.1\"\n";
        std::fs::write(dir.file("images").join(local).join("spore.toml"), manifest).unwrap();
    }
    let path = dir.file("images/spore.toml");
    let manifest = std::fs::read_to_string(&path).unwrap()
        + "\n[dependencies]\n\"@acme/text\" = { path = \"text\", version = \"1.2\" }\n"
        + "\n[dev-dependencies]\nfixtures = { path = \"fixtures\" }\n";
    std::fs::write(&path, manifest).unwrap();
    let out = dir.run(&["--json", "build", "images", "-o", "out.wasm"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    std::fs::remove_dir_all(dir.file("images")).unwrap();
    let out = dir.run(&["--json", "inspect", "out.wasm"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    assert_eq!(out.json()["allows"], json!({"programs": ["sh"]}));
}

/// Every export is opened and tried as `start` would before the file is written: a step
/// runner by itself, and one in the workflow behind an action.
#[test]
fn a_spore_s_step_runners_are_tried_wherever_they_are() {
    let runner: &[u8] = include_bytes!(
        "../../runspore-build/catalogue/examples/component.grant-unsupported/runner.wasm"
    );
    let component =
        r#"{"kind": "component", "module": "runner.wasm", "grants": {"programs": ["git"]}}"#;
    let direct = one_action("spore-runner", component, &[("runner.wasm", runner)]);
    let dot = b"digraph run {\n  dialect=\"runspore/0.2\"; start=work;\n  work -> done;\n  done [kind=complete];\n}\n";
    let settings =
        br#"{"format": "runspore.workflow/0.2", "actions": {"work": {"kind": "component",
        "module": "runner.wasm", "effect": "idempotent", "grants": {"programs": ["git"]}}},
        "nodes": {"work": {"action": "work"}}}"#;
    let files: [(&str, &[u8]); 3] = [
        ("runner.wasm", runner),
        ("workflow.dot", dot),
        ("settings.json", settings),
    ];
    let behind = one_action("spore-runner-flow", r#"{"kind": "workflow"}"#, &files);
    for dir in [direct, behind] {
        let out = dir.run(&["--json", "build", "images", "-o", "out.wasm"]);
        assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
        assert_eq!(out.json()["allows"], json!({"programs": ["git"]}));
    }
}

/// A spore that uses an action of a local spore, through an action of its own too, is
/// built without it and without what that one uses in turn, and is still tried whole;
/// what the others do is not told by looking at this one alone.
#[test]
fn a_spore_that_uses_another_is_built_and_inspected_without_it() {
    let manifest = MANIFEST.replace("[\"thumbnails\"]", "[\"thumbnails\"]\nactions = [\"day\"]")
        + "\n[dependencies]\n\"@acme/checks\" = { path = \"checks\", version = \"1.2\" }\n";
    let uses = |action: &str| {
        format!(
            r#"{{"format": "runspore.workflow/0.2", "actions": {{"work": {{"use": "{action}"}}}},
            "nodes": {{"work": {{"action": "work"}}}}}}"#
        )
    };
    // Only through its own action does the workflow need the other spore.
    let dir = spore("spore-uses", "images", &manifest, &uses("day"));
    let dot = |name: &str| {
        format!("digraph {name} {{\n  dialect=\"runspore/0.2\"; start=work;\n  work -> done;\n  done [kind=complete];\n}}\n")
    };
    let write = |path: &str, text: &str| {
        let target = dir.file("images").join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, text).unwrap();
    };
    let action = |binding: &str| {
        format!(
            r#"{{"format": "runspore.action/0.1", "signature": {{"effect": "pure"}}, "binding": {binding}}}"#
        )
    };
    write("workflows/thumbnails/workflow.dot", &dot("thumbnails"));
    write(
        "actions/day/action.json",
        &action(r#"{"kind": "workflow"}"#),
    );
    write("actions/day/workflow.dot", &dot("day"));
    write("actions/day/settings.json", &uses("@acme/checks/lint"));
    let other = |name: &str, more: &str| {
        format!("format = \"runspore.spore/0.1\"\n[spore]\nname = \"{name}\"\n[exports]\nactions = [\"lint\"]\n{more}")
    };
    let needs = "[dependencies]\nrules = { path = \"../rules\" }\n";
    write("checks/spore.toml", &other("@acme/checks", needs));
    write(
        "checks/actions/lint/action.json",
        &action(r#"{"kind": "workflow"}"#),
    );
    write("checks/actions/lint/workflow.dot", &dot("lint"));
    write("checks/actions/lint/settings.json", &uses("rules/lint"));
    write("rules/spore.toml", &other("rules", ""));
    write(
        "rules/actions/lint/action.json",
        &action(r#"{"kind": "command", "argv": ["sh"], "assets": ["all.txt"]}"#),
    );
    write("rules/actions/lint/all.txt", "none");
    // An action of its own beside them: only what it does is this spore's to ask for.
    let manifest = manifest.replace("[\"day\"]", "[\"day\", \"own\"]");
    write("spore.toml", &manifest);
    write(
        "actions/own/action.json",
        &action(r#"{"kind": "command", "argv": ["git"]}"#),
    );
    let out = dir.run(&["--json", "build", "images", "-o", "out.wasm"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    assert_eq!(out.json()["allows"], json!({"programs": ["git"]}));

    let seen = dir.run(&["--json", "inspect", "out.wasm"]);
    assert_eq!(seen.code(), Some(0), "{}{}", seen.stdout, seen.stderr);
    let seen = seen.json();
    assert_eq!(seen["missing"], json!(["@acme/checks 1.2"]));
    assert_eq!(seen["allows"], Value::Null);
    let entries = seen["manifest"]["entries"].as_array().unwrap().iter();
    let paths: Vec<&str> = entries.map(|e| e["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        [
            "actions/day/action.json",
            "actions/day/settings.json",
            "actions/day/workflow.dot",
            "actions/own/action.json",
            "spore.toml",
            "workflows/thumbnails/settings.json",
            "workflows/thumbnails/workflow.dot",
        ]
    );
}
