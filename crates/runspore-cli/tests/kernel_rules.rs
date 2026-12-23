//! Every rule of the kernel's validation (spec/kernel.md §2, W01–W17) has a broken
//! folder: the kernel refuses the package the folder would give, by that rule, and
//! `spore validate` reports the build's own code instead, with no word of the
//! kernel's.

mod common;

use std::path::{Path, PathBuf};

use common::Dir;
use runspore_build::Machine;
use runspore_host::{validate_workflow, ActivityRegistry, EngineConfig, NativeRunner};
use runspore_kernel::NativeReducer;

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../runspore-build/catalogue/examples")
}

/// Each rule, and a catalogue example that breaks it with the code spore gives.
const RULES: [(&str, &str); 17] = [
    ("W01", "settings.wrong-format"),
    ("W02", "dot.bad-name"),
    ("W03", "dot.bad-step-name"),
    ("W04", "action.bad-name"),
    ("W05", "dot.unknown-start"),
    ("W06", "settings.too-large"),
    ("W07", "action.unknown-effect"),
    ("W08", "dot.missing-outcome-arrow"),
    ("W09", "dot.no-arrows"),
    ("W10", "mapping.unknown-operator"),
    ("W11", "node.bad-error-code"),
    ("W12", "node.limit-too-high"),
    ("W13", "node.schema-unknown-outcome"),
    ("W14", "dot.unreachable"),
    ("W15", "dot.no-way-out"),
    ("W16", "workflow.unended-outcome"),
    ("W17", "action.effect-weaker-than-child"),
];

/// Every other build code for a workflow's endings, and what the kernel or the host
/// refuses its package by.
const ENDINGS: [(&str, &str); 8] = [
    ("workflow.no-outcomes", "W16"),
    ("workflow.reserved-outcome", "W16"),
    ("workflow.bad-outcome", "W16"),
    ("workflow.repeated-outcome", "W16"),
    ("workflow.undeclared-outcome", "W16"),
    ("workflow.schema-unknown-outcome", "W16"),
    ("workflow.schema-file-not-json", "W16"),
    ("workflow.schema-outside-subset", "outputSchemas.approved:"),
];

/// The kernel's (and the host's) refusal of a package, as its own words.
fn kernel(package: &serde_json::Value) -> String {
    let bytes = runspore_types::canonical::to_vec(package).unwrap();
    let registry = ActivityRegistry::with_builtins(NativeRunner::new());
    let limits = EngineConfig::default().limits;
    match validate_workflow(&NativeReducer, &registry, limits, &bytes) {
        Ok(_) => String::new(),
        Err(e) => e.to_string(),
    }
}

#[test]
fn every_kernel_rule_is_the_builds_own_problem() {
    let dir = Dir::new("rules");
    for (rule, code) in RULES {
        let mut folder = examples().join(code);
        if rule == "W01" {
            // 0.1 is a format the kernel reads; one it does not know breaks W01.
            folder = dir.file(code);
            std::fs::create_dir_all(&folder).unwrap();
            for file in ["workflow.dot", "settings.json"] {
                let text = std::fs::read_to_string(examples().join(code).join(file)).unwrap();
                let text = text.replace("runspore.workflow/0.1", "runspore.workflow/9");
                std::fs::write(folder.join(file), text).unwrap();
            }
        }
        let mut checked = runspore_build::check(&folder, &Machine::examples()).unwrap();
        checked.report.set_folder(code);
        let draft = checked.draft.as_ref().expect("the folder reads");
        let refused = kernel(draft);
        assert!(
            // `W08 route.target: …`: the rule, then the SWL code.
            refused.contains(&format!("{rule} ")),
            "{rule}: the kernel does not refuse the package of {code} by it: {refused:?}"
        );
        let codes = checked.report.codes();
        assert!(codes.contains(&code.to_string()), "{rule}: {codes:?}");
        let text = checked.report.text("spore validate --short x");
        assert!(
            !text.contains(rule) && !text.contains("kernel"),
            "{rule}: the build's text shows the kernel's words:\n{text}"
        );
        let out = dir.run(&["--native-kernel", "validate", folder.to_str().unwrap()]);
        assert_eq!(out.code(), Some(2), "{rule}");
        assert!(
            out.stderr.contains(&format!("  {code}\n")),
            "{rule}: {}",
            out.stderr
        );
        assert!(!out.stderr.contains(&format!("{rule}:")), "{}", out.stderr);
    }
}

/// Every other build code for workflow actions and the closure, and the rule the
/// kernel refuses its package by.
const WORKFLOW_ACTIONS: [(&str, &str); 9] = [
    ("action.unknown-workflow", "W17"),
    ("action.workflow-member", "W17"),
    ("workflow.cycle", "W17"),
    ("node.params-for-workflow", "W17"),
    ("workflow.child-name-mismatch", "W17"),
    ("workflow.nested-workflows", "W17"),
    ("workflow.unused-child", "W17"),
    ("dot.missing-child-arrow", "W08"),
    ("dot.unknown-child-outcome", "W08"),
];

#[test]
fn every_workflow_action_code_is_a_package_the_kernel_refuses() {
    for (code, rule) in WORKFLOW_ACTIONS {
        let checked = runspore_build::check(&examples().join(code), &Machine::examples()).unwrap();
        assert!(
            checked.report.codes().contains(&code.to_string()),
            "{code}: {:?}",
            checked.report.codes()
        );
        let refused = kernel(checked.draft.as_ref().expect("the folder reads"));
        // `W17 subworkflows.w1: …`: the rule, then the SWL code.
        assert!(refused.contains(&format!("{rule} ")), "{code}: {refused:?}");
    }
}

#[test]
fn every_endings_code_is_a_package_the_kernel_refuses() {
    for (code, refusal) in ENDINGS {
        let checked = runspore_build::check(&examples().join(code), &Machine::examples()).unwrap();
        assert_eq!(checked.report.codes(), [code.to_string()]);
        let refused = kernel(checked.draft.as_ref().expect("the folder reads"));
        assert!(refused.contains(refusal), "{code}: {refused:?}");
    }
}
