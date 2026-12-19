# `action.unknown-workflow`: Workflow action naming no child workflow

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate action.unknown-workflow` reports:

```text
── Workflow action naming no child workflow ── action.unknown-workflow/settings.json:5  action.unknown-workflow
Action "review" runs workflow "reveiw", but workflows/ of the root workflow's folder has no folder "reveiw".

  5 │     "review": { "kind": "workflow", "workflow": "reveiw", "effect": "idempotent" }
    │                                                 ^^^^^^^^

To fix: name a folder of workflows/, or add a child workflow named "reveiw" there, in a folder of that name with its own workflow.dot and settings.json.
```

The fix changes:

```text
action.unknown-workflow/settings.json:
  5 │-    "review": { "kind": "workflow", "workflow": "reveiw", "effect": "idempotent" }
  5 │+    "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent" }
```

The example folder is [`catalogue/examples/action.unknown-workflow`](../../crates/runspore-build/catalogue/examples/action.unknown-workflow).
