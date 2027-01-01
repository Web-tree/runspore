# `shared-action.weaker-effect`: Effect weaker than the workflow's

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.weaker-effect` reports:

```text
── Effect weaker than the workflow's ── shared-action.weaker-effect/action.json:3  shared-action.weaker-effect
The effect is "idempotent", and the workflow's action "push" is unsafe.

  3 │   "signature": {"effect": "idempotent"},
    │                           ^^^^^^^^^^^^

To fix: make the effect "unsafe".
```

The fix changes:

```text
shared-action.weaker-effect/action.json:
  3 │-  "signature": {"effect": "idempotent"},
  3 │+  "signature": {"effect": "unsafe"},
shared-action.weaker-effect/workflow.dot:
  1 │-digraph review {
  2 │-  dialect="runspore/0.2"; start=push;
  3 │-  push -> done;
  4 │-  done [kind=complete];
  5 │-}
```

The example folder is [`catalogue/examples/shared-action.weaker-effect`](../../crates/runspore-build/catalogue/examples/shared-action.weaker-effect).
