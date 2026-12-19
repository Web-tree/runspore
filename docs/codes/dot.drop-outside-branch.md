# `dot.drop-outside-branch`: Drop step outside a branch

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.drop-outside-branch` reports:

```text
── Drop step outside a branch ── dot.drop-outside-branch/workflow.dot:10  dot.drop-outside-branch
The arrow build -> skip [on="warn"]; in workflow.dot ends at the "drop" step "skip" from a step that is in no branch, and a "drop" step only ends a branch.

 10 │   build -> skip [on="warn"];
    │   ^^^^^^^^^^^^^

To fix: draw it to a "complete" or "fail" step, which ends the run.
```

The fix changes:

```text
dot.drop-outside-branch/workflow.dot:
  7 │-  skip  [kind="drop"];
  7 │+  skip  [kind="complete"];
```

The example folder is [`catalogue/examples/dot.drop-outside-branch`](../../crates/runspore-build/catalogue/examples/dot.drop-outside-branch).
