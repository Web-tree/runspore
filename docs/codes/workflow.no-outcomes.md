# `workflow.no-outcomes`: Workflow with an empty "outcomes"

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.no-outcomes` reports:

```text
── Workflow with an empty "outcomes" ── workflow.no-outcomes/settings.json:3  workflow.no-outcomes
Workflow "release" lists no outcomes in "outcomes", so a run of it has no way to end.

  2 │   "format": "runspore.workflow/0.2",
  3 │   "outcomes": [],
    │   ^^^^^^^^^^

To fix: remove the empty list, so the workflow ends with "ok", or list the outcomes its complete steps end with.
```

The fix changes:

```text
workflow.no-outcomes/settings.json:
  3 │-  "outcomes": [],
```

The example folder is [`catalogue/examples/workflow.no-outcomes`](../../crates/runspore-build/catalogue/examples/workflow.no-outcomes).
