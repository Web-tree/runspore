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
