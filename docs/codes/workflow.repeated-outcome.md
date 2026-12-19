# `workflow.repeated-outcome`: Workflow outcome listed twice

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.repeated-outcome` reports:

```text
── Workflow outcome listed twice ── workflow.repeated-outcome/settings.json:3  workflow.repeated-outcome
Workflow "review" lists the outcome "approved" twice.

  3 │   "outcomes": ["approved", "withdrawn", "approved"],
    │                                         ^^^^^^^^^^

To fix: remove the second one.
```

The fix changes:

```text
workflow.repeated-outcome/settings.json:
  3 │-  "outcomes": ["approved", "withdrawn", "approved"],
  3 │+  "outcomes": ["approved", "withdrawn"],
```

The example folder is [`catalogue/examples/workflow.repeated-outcome`](../../crates/runspore-build/catalogue/examples/workflow.repeated-outcome).
