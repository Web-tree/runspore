# `workflow.schema-unknown-outcome`: Schema for an outcome the workflow does not end with

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.schema-unknown-outcome` reports:

```text
── Schema for an outcome the workflow does not end with ── workflow.schema-unknown-outcome/settings.json:6  workflow.schema-unknown-outcome
Workflow "review" has an output schema for "expired", an outcome it does not list in "outcomes".

  5 │     "approved": { "type": "object" },
  6 │     "expired": { "type": "object" }
    │     ^^^^^^^^^

To fix: rename it to an outcome the workflow lists, or remove it.
```

The fix changes:

```text
workflow.schema-unknown-outcome/settings.json:
  6 │-    "expired": { "type": "object" }
  6 │+    "withdrawn": { "type": "object" }
```

The example folder is [`catalogue/examples/workflow.schema-unknown-outcome`](../../crates/runspore-build/catalogue/examples/workflow.schema-unknown-outcome).
