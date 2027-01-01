# `shared-action.unknown-effect`: Unknown effect

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.unknown-effect` reports:

```text
── Unknown effect ────────────────── shared-action.unknown-effect/action.json:3  shared-action.unknown-effect
"safe" is not an effect.

  3 │   "signature": {"effect": "safe"},
    │                           ^^^^^^

To fix: use "pure", "read-only", "idempotent" or "unsafe".
```

The fix changes:

```text
shared-action.unknown-effect/action.json:
  3 │-  "signature": {"effect": "safe"},
  3 │+  "signature": {"effect": "pure"},
```

The example folder is [`catalogue/examples/shared-action.unknown-effect`](../../crates/runspore-build/catalogue/examples/shared-action.unknown-effect).
