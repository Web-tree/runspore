# `dot.arrow-crosses-branch`: Arrow that crosses a branch

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate dot.arrow-crosses-branch` reports:

```text
── Arrow that crosses a branch ── dot.arrow-crosses-branch/workflow.dot:11  dot.arrow-crosses-branch
The arrow lint -> build [on="warn"]; in workflow.dot crosses into or out of the branch that starts at "lint", and branches run on their own until they meet.

 11 │   lint -> build [on="warn"];
    │   ^^^^^^^^^^^^^

To fix: keep each branch's arrows inside it; its last arrow goes to the step where the branches meet, to a "fail" step or to a "drop" step.
```

The fix changes:

```text
dot.arrow-crosses-branch/workflow.dot:
 11 │-  lint -> build [on="warn"];
 11 │+  lint -> done [on="warn"];
```

The example folder is [`catalogue/examples/dot.arrow-crosses-branch`](../../crates/runspore-build/catalogue/examples/dot.arrow-crosses-branch).
