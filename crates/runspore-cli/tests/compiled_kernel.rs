//! `spore` keeps the compiled kernel in `$SPORE_HOME/compiled/` (spec/host.md §1), and
//! a run does not depend on it.

mod common;

use std::path::{Path, PathBuf};

use common::{run, Dir};
use serde_json::json;

fn files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .map(|entry| entry.unwrap().path())
        .flat_map(|path| {
            if path.is_dir() {
                files(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

/// The kept kernels: Wasmtime puts its own notes beside them, with an extension.
fn kernels(home: &Path) -> Vec<PathBuf> {
    files(&home.join("compiled"))
        .into_iter()
        .filter(|path| path.extension().is_none())
        .collect()
}

fn completes(dir: &Dir, home: &Path) {
    let mut cmd = dir.cmd(&["--json", "run", "flow"]);
    cmd.env("SPORE_HOME", home);
    let out = run(cmd);
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
    assert_eq!(out.json()["status"], "completed");
}

fn dir() -> Dir {
    let dir = Dir::new("compiled-kernel");
    dir.folder(
        "flow",
        &json!({
            "format": "runspore.workflow/0.2", "name": "flow", "start": "done",
            "nodes": {"done": {"kind": "complete"}}
        }),
    );
    dir
}

#[test]
fn a_command_keeps_the_compiled_kernel_and_a_broken_one_is_compiled_again() {
    let dir = dir();
    let home = dir.file("home");
    completes(&dir, &home);
    let kept = kernels(&home);
    assert_eq!(kept.len(), 1, "{kept:?}");

    let good = std::fs::read(&kept[0]).unwrap();
    std::fs::write(&kept[0], &good[..good.len() / 2]).unwrap();
    completes(&dir, &home);
    assert_eq!(kernels(&home), kept);
    assert!(std::fs::read(&kept[0]).unwrap().len() > good.len() / 2);
}

/// The folder holds native code, and a repository can commit anything inside itself.
#[test]
fn a_home_inside_the_checkout_keeps_no_kernel() {
    for marker in [".git", ".spore", "spore.toml"] {
        let dir = dir();
        match marker {
            "spore.toml" => std::fs::write(dir.file(marker), "").unwrap(),
            folder => std::fs::create_dir_all(dir.file(folder)).unwrap(),
        }
        for home in [PathBuf::from("home"), dir.file("home"), dir.file(".spore")] {
            completes(&dir, &home);
            let kept = dir.path.join(&home).join("compiled");
            assert!(!kept.exists(), "{marker} {home:?}");
        }
    }
}

/// `spore` with no `SPORE_HOME`, for the user whose home folder is `user`.
fn completes_at_home(dir: &Dir, cwd: &Path, user: &Path) {
    let flow = dir.file("flow");
    let mut cmd = dir.cmd(&["--json", "run", flow.to_str().unwrap()]);
    cmd.current_dir(cwd)
        .env_remove("SPORE_HOME")
        .env("HOME", user);
    let out = run(cmd);
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
}

#[test]
fn the_default_home_keeps_the_kernel_unless_it_leads_into_the_checkout() {
    let dir = dir();
    let (user, checkout) = (dir.file("user"), dir.file("user/checkout"));
    std::fs::create_dir_all(checkout.join(".git")).unwrap();
    std::fs::create_dir_all(checkout.join("spore")).unwrap();

    std::os::unix::fs::symlink(checkout.join("spore"), user.join(".spore")).unwrap();
    completes_at_home(&dir, &checkout, &user);
    assert!(!checkout.join("spore/compiled").exists());

    std::fs::remove_file(user.join(".spore")).unwrap();
    std::fs::create_dir(user.join(".spore")).unwrap();
    for cwd in [&user, &checkout] {
        completes_at_home(&dir, cwd, &user);
        assert_eq!(kernels(&user.join(".spore")).len(), 1, "{cwd:?}");
        std::fs::remove_dir_all(user.join(".spore/compiled")).unwrap();
    }

    std::fs::create_dir(user.join(".git")).unwrap();
    completes_at_home(&dir, &user, &user);
    assert!(!user.join(".spore/compiled").exists());
}

#[test]
fn a_home_that_cannot_hold_the_kernel_does_not_stop_a_run() {
    let dir = dir();
    let home = dir.file("home");
    std::fs::write(&home, "a file, not a folder").unwrap();
    completes(&dir, &home);
}
