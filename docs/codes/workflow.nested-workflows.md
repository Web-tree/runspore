# `workflow.nested-workflows`: Child workflow with children of its own

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate workflow.nested-workflows` reports:

```text
── Child workflow with children of its own ── workflow.nested-workflows/workflows/review/workflow.dot:1  workflow.nested-workflows
Child workflow "review" has a workflows/ folder of its own.

  1 │ digraph "review" {

To fix: move those folders to workflows/ of workflow "release": every child of the closure is there, and runs by its name from any of them.
```

The fix changes:

```text
workflow.nested-workflows/workflows/review/workflows: removed
workflow.nested-workflows/workflows/notify/settings.json:
  1 │+{
  2 │+  "format": "runspore.workflow/0.2",
  3 │+  "actions": {
  4 │+    "send": { "kind": "command", "argv": ["echo", "released"], "effect": "idempotent" }
  5 │+  },
  6 │+  "nodes": {
  7 │+    "send": { "action": "send" }
  8 │+  }
  9 │+}
workflow.nested-workflows/workflows/notify/workflow.dot:
  1 │+digraph "notify" {
  2 │+  dialect = "runspore/0.2";
  3 │+  start   = "send";
  4 │+
  5 │+  send [label="Tell the team"];
  6 │+  sent [kind="complete"];
  7 │+
  8 │+  send -> sent;
  9 │+}
```

The example folder is [`catalogue/examples/workflow.nested-workflows`](../../crates/runspore-build/catalogue/examples/workflow.nested-workflows).
