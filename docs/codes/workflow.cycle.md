# `workflow.cycle`: Workflow that runs itself

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.cycle` reports:

```text
── Workflow that runs itself ── workflow.cycle/workflows/review/settings.json:5  workflow.cycle
Action "post" of workflow "review" runs workflow "release", which leads back to workflow "review".

  5 │     "post": { "kind": "workflow", "workflow": "release", "effect": "idempotent" }
    │                                               ^^^^^^^^^

To fix: break the circle: a workflow cannot run itself, directly or through other workflows.
Why: a run of a workflow that runs itself would never end.
```

The fix changes:

```text
workflow.cycle/workflows/review/settings.json:
  5 │-    "post": { "kind": "workflow", "workflow": "release", "effect": "idempotent" }
  5 │+    "post": { "kind": "command", "argv": ["sh", "post-review.sh"], "effect": "idempotent" }
```

The example folder is [`catalogue/examples/workflow.cycle`](../../crates/runspore-build/catalogue/examples/workflow.cycle).
