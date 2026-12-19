# `workflow.unended-outcome`: Workflow outcome no complete step ends with

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.unended-outcome` reports:

```text
── Workflow outcome no complete step ends with ── workflow.unended-outcome/settings.json:3  workflow.unended-outcome
Workflow "review" lists the outcome "expired", but no complete step ends with it.

  3 │   "outcomes": ["approved", "withdrawn", "expired"],
    │                                         ^^^^^^^^^

To fix: remove it, or give a complete step outcome="expired" in workflow.dot.
Why: a caller has to route every outcome a workflow lists, so each must be one a run can end with.
```

The fix changes:

```text
workflow.unended-outcome/settings.json:
  3 │-  "outcomes": ["approved", "withdrawn", "expired"],
  3 │+  "outcomes": ["approved", "withdrawn"],
```

The example folder is [`catalogue/examples/workflow.unended-outcome`](../../crates/runspore-build/catalogue/examples/workflow.unended-outcome).
