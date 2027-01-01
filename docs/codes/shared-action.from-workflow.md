# `shared-action.from-workflow`: Key that comes from the workflow

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.from-workflow` reports:

```text
── Key that comes from the workflow ── shared-action.from-workflow/action.json:3  shared-action.from-workflow
"outcomes" is not written for an action that runs the workflow in its folder.

  3 │   "signature": {"effect": "idempotent", "outcomes": ["ok"]},
    │                                         ^^^^^^^^^^

To fix: remove it; the workflow gives the action its outcomes and schemas.
```

The fix changes:

```text
shared-action.from-workflow/action.json:
  3 │-  "signature": {"effect": "idempotent", "outcomes": ["ok"]},
  3 │+  "signature": {"effect": "idempotent"},
shared-action.from-workflow/workflow.dot:
  1 │-digraph review {
  2 │-  dialect="runspore/0.2"; start=done;
  3 │-  done [kind=complete];
  4 │-}
```

The example folder is [`catalogue/examples/shared-action.from-workflow`](../../crates/runspore-build/catalogue/examples/shared-action.from-workflow).
