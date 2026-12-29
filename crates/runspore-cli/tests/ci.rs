use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

const JOBS: [&str; 5] = ["test", "crates", "install", "actionlint", "build"];

fn jobs(files: &[&str]) -> Vec<&'static str> {
    let mut child = Command::new("sh")
        .arg(repo().join("scripts/ci-changes.sh"))
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    for file in files {
        writeln!(child.stdin.as_mut().unwrap(), "{file}").unwrap();
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let out = String::from_utf8(out.stdout).unwrap();
    JOBS.into_iter()
        .filter(|job| out.lines().any(|l| l == format!("{job}=true")))
        .collect()
}

#[test]
fn each_kind_of_change_runs_the_jobs_that_check_it() {
    let rust = vec!["test", "crates", "install", "build"];
    let cases: &[(&[&str], Vec<&str>)] = &[
        (&["docs/research/callable-signature.md"], vec![]),
        (
            &["docs/adr/0001-x.md", "spec/cli.md", "CHANGELOG.md"],
            vec![],
        ),
        (&["AGENTS.md", "CONTEXT.md", "contracts/README.md"], vec![]),
        (
            &["renovate.json", ".agents/config/agile/config.json"],
            vec![],
        ),
        (&["conformance/js/run.mjs"], vec![]),
        (&["docs/codes/action.no-effect.md"], vec!["test"]),
        (
            &["docs/validation.md", "spec/settings.schema.json"],
            vec!["test"],
        ),
        (&["examples/hello/workflow.dot"], vec!["test"]),
        (&["conformance/traces/x.json"], vec!["test"]),
        (&["release-please-config.json"], vec!["test"]),
        (&["install.sh"], vec!["test", "install"]),
        (
            &["README.md", "spec/release.md", "LICENSE"],
            vec!["test", "install"],
        ),
        (&["scripts/check-pr-title.sh"], vec!["test"]),
        (&["scripts/stage-crates.sh"], vec!["test", "crates"]),
        (&[".gitignore"], vec!["crates"]),
        (&["crates/runspore-kernel/src/lib.rs"], rust.clone()),
        (&["crates/runspore-cli/README.md"], rust.clone()),
        (
            &["crates/runspore-build/catalogue/catalogue.toml"],
            rust.clone(),
        ),
        (&["Cargo.lock"], rust.clone()),
        (&["rust-toolchain.toml"], rust.clone()),
        (&["contracts/wit/machine/machine.wit"], rust.clone()),
        (&[".github/workflows/pr-title.yml"], vec!["actionlint"]),
        (&[".github/workflows/install-check.yml"], vec!["actionlint"]),
        (
            &[".github/workflows/release-please.yml"],
            vec!["actionlint", "build"],
        ),
        (
            &[".github/workflows/release.yml"],
            vec!["test", "actionlint", "build"],
        ),
        (&[".github/workflows/ci.yml"], JOBS.to_vec()),
        (&["scripts/ci-changes.sh"], JOBS.to_vec()),
        (&["something-new.toml"], rust.clone()),
        (&["docs/README.md", "something new/file.txt"], rust.clone()),
        (&[], vec![]),
    ];
    let mut failures = Vec::new();
    for (files, want) in cases {
        let got = jobs(files);
        if &got != want {
            failures.push(format!("{files:?}: want {want:?}, got {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn files_it_cannot_list_run_every_job() {
    let out = Command::new("sh")
        .arg(repo().join("scripts/ci-changes.sh"))
        .args(["0000000000000000000000000000000000000000", "HEAD"])
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let out = String::from_utf8(out.stdout).unwrap();
    for job in JOBS {
        assert!(out.lines().any(|l| l == format!("{job}=true")), "{out}");
    }
}

fn literals(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in source.lines() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find('"') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('"') else { break };
            found.push(after[..end].to_string());
            rest = &after[end + 1..];
        }
    }
    found
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn files_under(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).unwrap() {
            files_under(&entry.unwrap().path(), out);
        }
    } else {
        out.push(path.to_path_buf());
    }
}

/// Blind spot: a folder named by a bare word, such as `join("docs")`, is not caught.
#[test]
fn every_file_the_code_names_runs_the_tests() {
    let repo = repo();
    let mut sources = Vec::new();
    rust_files(&repo.join("crates"), &mut sources);
    let mut named = Vec::new();
    for source in sources {
        // This file names files in its cases, which it does not read.
        if source.components().any(|c| c.as_os_str() == "target") || source.ends_with(file!()) {
            continue;
        }
        for literal in literals(&std::fs::read_to_string(&source).unwrap()) {
            let mut path = literal.as_str();
            while let Some(rest) = path.strip_prefix("../").or(path.strip_prefix("./")) {
                path = rest;
            }
            let path = path.trim_end_matches('/');
            if path.is_empty()
                || path.starts_with(['/', '.', '~'])
                    && !path.starts_with(".github/")
                    && !path.starts_with(".release-please")
                || path.starts_with("crates/")
                || path.starts_with("target/")
                || path.contains(' ')
            {
                continue;
            }
            let at = repo.join(path);
            if (path.contains('/') && at.exists()) || (!path.contains('/') && at.is_file()) {
                files_under(&at, &mut named);
            }
        }
    }
    named.sort();
    named.dedup();
    assert!(
        named.iter().any(|f| f.ends_with("docs/validation.md")),
        "the scan finds no file it should: {named:?}"
    );
    let mut failures = Vec::new();
    for file in named {
        let file = file
            .strip_prefix(&repo)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        if !jobs(&[&file]).contains(&"test") {
            failures.push(file);
        }
    }
    assert!(
        failures.is_empty(),
        "the code reads these files, but scripts/ci-changes.sh does not run the tests when they change:\n{}",
        failures.join("\n")
    );
}

/// A release skips the `changes` job, and GitHub then skips every job after it whose
/// `if` has no status function, though `build` ran: 0.14.0 to 0.15.2 stayed drafts.
#[test]
fn a_release_runs_every_job_after_the_skipped_changes_job() {
    let text = std::fs::read_to_string(repo().join(".github/workflows/release.yml")).unwrap();
    let (_, jobs) = text.split_once("\njobs:\n").unwrap();
    let mut after = Vec::new();
    let mut job = "";
    let mut needs = false;
    for line in jobs.lines() {
        if line.starts_with("  ") && !line.starts_with("   ") && line.ends_with(':') {
            (job, needs) = (line.trim().trim_end_matches(':'), false);
        } else if line.starts_with("    needs:") {
            needs = true;
        } else if line.starts_with("    if:") && needs {
            after.push(job);
        }
    }
    assert_eq!(after, ["build", "archives", "publish", "crates"]);
    for job in after {
        let (_, body) = jobs.split_once(&format!("  {job}:\n")).unwrap();
        let (_, condition) = body.split_once("    if:").unwrap();
        let (condition, _) = condition
            .split_once("    runs-on:")
            .unwrap_or((condition, ""));
        assert!(
            condition.contains("always()") || condition.contains("!cancelled()"),
            "{job} is skipped on a release: {condition}"
        );
    }
}
