# `shared-action.misplaced`: Key in the wrong part

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the spore does not build, and nothing runs.

## Example

`spore validate shared-action.misplaced` reports:

```text
── Key in the wrong part ── shared-action.misplaced/action.json:4  shared-action.misplaced
"effect" is part of what callers rely on, not of how the action runs.

  4 │   "binding": {"kind": "command", "argv": ["make", "lint"], "effect": "idempotent"}
    │                                                            ^^^^^^^^

To fix: move it from "binding" to "signature".
```

The fix changes:

```text
shared-action.misplaced/action.json:
  3 │-  "signature": {},
  4 │-  "binding": {"kind": "command", "argv": ["make", "lint"], "effect": "idempotent"}
  3 │+  "signature": {"effect": "idempotent"},
  4 │+  "binding": {"kind": "command", "argv": ["make", "lint"]}
```

The example folder is [`catalogue/examples/shared-action.misplaced`](../../crates/runspore-build/catalogue/examples/shared-action.misplaced).
