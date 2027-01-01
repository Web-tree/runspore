# `use.broken-action`: Shared action with problems

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.broken-action` reports:

```text
── Shared action with problems ── use.broken-action/settings.json:3  use.broken-action
The shared action "lint" has problems of its own.

  3 │   "actions": {"lint": {"use": "lint"}},
    │                               ^^^^^^

To fix: run   spore validate actions/lint   and correct what it reports.
```

The fix changes:

```text
use.broken-action/actions/lint/action.json:
  3 │-  "signature": {},
  3 │+  "signature": {"effect": "idempotent"},
```

The example folder is [`catalogue/examples/use.broken-action`](../../crates/runspore-build/catalogue/examples/use.broken-action).
