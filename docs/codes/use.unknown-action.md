# `use.unknown-action`: Unknown shared action

<!-- Generated from crates/runspore-build/catalogue; `cargo test -p runspore-build --test catalogue -- --ignored bless` rewrites it. -->

A problem: the workflow does not build, and nothing runs.

## Example

`spore validate use.unknown-action` reports:

```text
── Unknown shared action ── use.unknown-action/settings.json:3  use.unknown-action
There is no shared action "lnit" in this spore.

  3 │   "actions": {"lint": {"use": "lnit"}},
    │                               ^^^^^^

To fix: name a folder of actions/ that holds an action.json, or create it.
```

The fix changes:

```text
use.unknown-action/settings.json:
  3 │-  "actions": {"lint": {"use": "lnit"}},
  3 │+  "actions": {"lint": {"use": "lint"}},
```

The example folder is [`catalogue/examples/use.unknown-action`](../../crates/runspore-build/catalogue/examples/use.unknown-action).
