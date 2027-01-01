# `use.cycle`: Shared actions in a circle

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.cycle` reports:

```text
── Shared actions in a circle ── use.cycle/settings.json:3  use.cycle
"lint" runs a workflow that leads back to a shared action already running.

  3 │   "actions": {"lint": {"use": "lint"}},
    │                               ^^^^^^

To fix: take the action that closes the circle out of that workflow; spore validate on the action's own folder shows where it is.
```

The fix changes:

```text
use.cycle/actions/lint/settings.json:
  3 │-  "actions": {"lint": {"use": "lint"}},
  3 │+  "actions": {"lint": {"kind": "command", "argv": ["make", "lint"], "effect": "idempotent"}},
```

The example folder is [`catalogue/examples/use.cycle`](../../crates/runspore-build/catalogue/examples/use.cycle).
