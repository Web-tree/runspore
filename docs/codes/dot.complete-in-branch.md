# `dot.complete-in-branch`: Step that completes the run inside a branch

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.complete-in-branch` reports:

```text
── Step that completes the run inside a branch ── dot.complete-in-branch/workflow.dot:7  dot.complete-in-branch
Step "early" completes the run inside the branch that starts at "lint", while other branches may still be running.

  7 │   early [kind="complete"];
    │   ^^^^^

To fix: lead the branch to the step where the branches meet, and complete the run after it; to end just this branch, use a "drop" step.
```

The fix changes:

```text
dot.complete-in-branch/workflow.dot:
  7 │-  early [kind="complete"];
  8 │-
  9 │-  build -> {lint test};
 10 │-  lint -> done;
 11 │-  lint -> early [on="warn"];
  7 │+
  8 │+  build -> {lint test};
  9 │+  lint -> done;
 10 │+  lint -> done [on="warn"];
```

The example folder is [`catalogue/examples/dot.complete-in-branch`](../../crates/runspore-build/catalogue/examples/dot.complete-in-branch).
