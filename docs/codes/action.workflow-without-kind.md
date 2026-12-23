# `action.workflow-without-kind`: Child workflow on an action of another kind

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate action.workflow-without-kind` reports:

```text
── Child workflow on an action of another kind ── action.workflow-without-kind/settings.json:5  action.workflow-without-kind
Action "build" names a child workflow with "workflow", but its kind is "command", so it would not run it.

  4 │     "build": { "kind": "command", "argv": ["make"], "effect": "idempotent",
  5 │       "workflow": "build-steps" }
    │       ^^^^^^^^^^

To fix: remove it, or make the kind "workflow" to run the child workflow.
Why: only an action of kind "workflow" runs a child workflow; on any other kind "workflow" would be ignored.
```

The fix changes:

```text
action.workflow-without-kind/settings.json:
  4 │-    "build": { "kind": "command", "argv": ["make"], "effect": "idempotent",
  5 │-      "workflow": "build-steps" }
  4 │+    "build": { "kind": "command", "argv": ["make"], "effect": "idempotent" }
```

The example folder is [`catalogue/examples/action.workflow-without-kind`](../../crates/runspore-build/catalogue/examples/action.workflow-without-kind).
