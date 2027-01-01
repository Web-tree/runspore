# `shared-action.unknown-outcome`: Schema for an outcome there is not

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.unknown-outcome` reports:

```text
── Schema for an outcome there is not ── shared-action.unknown-outcome/action.json:3  shared-action.unknown-outcome
There is a schema for "done", and the action's outcomes are "ok".

  3 │   "signature": {"effect": "idempotent", "outputSchemas": {"done": {"type": "object"}}},
    │                                                           ^^^^^^

To fix: name one of its outcomes, or add this one to "outcomes".
```

The fix changes:

```text
shared-action.unknown-outcome/action.json:
  3 │-  "signature": {"effect": "idempotent", "outputSchemas": {"done": {"type": "object"}}},
  3 │+  "signature": {"effect": "idempotent", "outputSchemas": {"ok": {"type": "object"}}},
```

The example folder is [`catalogue/examples/shared-action.unknown-outcome`](../../crates/runspore-build/catalogue/examples/shared-action.unknown-outcome).
