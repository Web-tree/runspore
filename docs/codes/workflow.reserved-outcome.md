# `workflow.reserved-outcome`: Workflow outcome spore keeps for itself

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.reserved-outcome` reports:

```text
── Workflow outcome spore keeps for itself ── workflow.reserved-outcome/settings.json:3  workflow.reserved-outcome
Workflow "review" lists "failed" among the outcomes it ends with, an outcome spore keeps for itself.

  3 │   "outcomes": ["approved", "withdrawn", "failed"],
    │                                         ^^^^^^^^

To fix: remove it; a run that fails ends failed, with no outcome.
```

The fix changes:

```text
workflow.reserved-outcome/settings.json:
  3 │-  "outcomes": ["approved", "withdrawn", "failed"],
  3 │+  "outcomes": ["approved", "withdrawn"],
```

The example folder is [`catalogue/examples/workflow.reserved-outcome`](../../crates/runspore-build/catalogue/examples/workflow.reserved-outcome).
