//! `spore completions <shell>` (spec/cli.md §Commands): a completion script for each
//! shell, printed without a database, and an unknown shell refused as a usage error.

mod common;

use std::process::Command;

use common::Dir;

#[test]
fn each_shell_gets_a_script_naming_the_commands() {
    let dir = Dir::new("completions");
    for shell in ["bash", "zsh", "fish", "elvish", "powershell"] {
        let out = dir.run(&["completions", shell]);
        assert_eq!(out.code(), Some(0), "{shell}: {}", out.stderr);
        for word in ["spore", "continue", "capabilities", "db"] {
            assert!(out.stdout.contains(word), "{shell} script lacks {word}");
        }
    }
    assert!(
        !dir.file("runspore.db").exists(),
        "completions opened a database"
    );
}

#[test]
fn the_bash_script_parses() {
    let dir = Dir::new("completions-bash");
    let script = dir.file("spore.bash");
    std::fs::write(&script, dir.run(&["completions", "bash"]).stdout).unwrap();
    let Ok(out) = Command::new("bash").arg("-n").arg(&script).output() else {
        return; // no bash on this machine
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn json_carries_the_script() {
    let dir = Dir::new("completions-json");
    let out = dir.run(&["--json", "completions", "zsh"]);
    assert_eq!(out.code(), Some(0));
    let json = out.json();
    assert_eq!(json["shell"], "zsh");
    assert!(json["script"].as_str().unwrap().contains("#compdef spore"));
}

#[test]
fn an_unknown_shell_is_a_usage_error() {
    let dir = Dir::new("completions-unknown");
    assert_eq!(dir.run(&["completions", "tcsh"]).code(), Some(2));
}
