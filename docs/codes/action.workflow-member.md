# `action.workflow-member`: Key a workflow action takes from its child

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate action.workflow-member` reports:

```text
── Key a workflow action takes from its child ── action.workflow-member/settings.json:6  action.workflow-member
Action "review" runs a workflow, so it has only "kind", "workflow" and "effect"; it cannot have "outcomes".

  5 │     "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent",
  6 │       "outcomes": ["approved", "withdrawn"] }
    │       ^^^^^^^^^^

To fix: remove it.
Why: a workflow action ends as its child workflow ends, with the child's outcomes and output, and is tried once.
```

The fix changes:

```text
action.workflow-member/settings.json:
  5 │-    "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent",
  6 │-      "outcomes": ["approved", "withdrawn"] }
  5 │+    "review": { "kind": "workflow", "workflow": "review", "effect": "idempotent" }
```

The example folder is [`catalogue/examples/action.workflow-member`](../../crates/runspore-build/catalogue/examples/action.workflow-member).
